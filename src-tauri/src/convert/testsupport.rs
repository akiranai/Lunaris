//! Stand-ins for the tests: temp folders for drives, a fake drive service, a fake file-system view.
//! Nothing here touches a real device.

use super::fsview::{FsView, MountLine, RealFs};
use super::*;
use crate::gate::PromptGate;
use crate::health::selftest::BusError;
use crate::mounting::{BusctlMountBus, Fstab, MountBus};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::AtomicUsize;
use tempfile::TempDir;

pub const SALT: &str = "test-salt";
pub const BLOCKS: &str = "/org/freedesktop/UDisks2/block_devices/";

type FreeFn = Box<dyn FnMut(&Path) -> Option<u64> + Send>;

/// A file-system view that reads real temp folders but answers free space from a closure and mounts from a list.
/// What a test makes the folder listing do.
#[derive(Clone, Copy)]
pub enum Fault {
    /// The folder cannot be opened.
    Open,
    /// The listing stops with an error after this many entries.
    After(usize),
    /// The named entry looks like it is on another file system (a mount inside the folder).
    Foreign(&'static str),
    /// The named entry cannot be stat'ed and the listing does not say it is a regular file (could be a folder).
    BadStat(&'static str),
    /// The named entry cannot be stat'ed but the listing says it is a regular file.
    BadStatFile(&'static str),
}

type ListFault = Box<dyn Fn(&Path) -> Option<Fault> + Send>;

pub struct FakeFs {
    pub list_fault: Mutex<Option<ListFault>>,
    pub sync_fails: std::sync::atomic::AtomicBool,
    /// Runs when the file system is asked to sync (a test's way to act at the last step of the final check).
    pub on_sync: Mutex<Option<Box<dyn Fn() + Send>>>,
    /// Where the by-uuid link points (None: at /dev/sdb2, as it should).
    pub link_to: Mutex<Option<PathBuf>>,
    pub lines: Mutex<Vec<MountLine>>,
    pub free: Mutex<FreeFn>,
    pub devs: Mutex<HashMap<PathBuf, u64>>,
    /// The drives below a folder; one that is not listed is on a drive of its own.
    pub drives: Mutex<HashMap<PathBuf, Option<BTreeSet<String>>>>,
}

impl FakeFs {
    pub fn new() -> Arc<FakeFs> {
        Arc::new(FakeFs { list_fault: Mutex::new(None), sync_fails: std::sync::atomic::AtomicBool::new(false), on_sync: Mutex::new(None), link_to: Mutex::new(None), lines: Mutex::new(Vec::new()), free: Mutex::new(Box::new(|_| Some(10_u64 << 40))), devs: Mutex::new(HashMap::new()), drives: Mutex::new(HashMap::new()) })
    }

    pub fn set_free(&self, f: impl FnMut(&Path) -> Option<u64> + Send + 'static) {
        *self.free.lock().unwrap() = Box::new(f);
    }

    pub fn add_mount(&self, point: &Path, fstype: &str, source: &str, ro: bool) {
        self.lines.lock().unwrap().push(MountLine { point: point.to_path_buf(), source: source.into(), fstype: fstype.into(), read_only: ro });
    }
}

impl FsView for FakeFs {
    fn list(&self, dir: &Path) -> std::io::Result<super::fsview::Listing> {
        let fault = self.list_fault.lock().unwrap().as_ref().and_then(|f| f(dir));
        if matches!(fault, Some(Fault::Open)) {
            return Err(std::io::Error::from_raw_os_error(libc::EIO));
        }
        let mut l = RealFs.list(dir)?;
        if let Some(Fault::After(n)) = fault {
            l.ents.sort_by(|a, b| a.name.cmp(&b.name));
            l.ents.truncate(n);
            l.incomplete = true;
        }
        if let Some(Fault::BadStat(name) | Fault::BadStatFile(name)) = fault {
            if let Some(i) = l.ents.iter().position(|e| e.name == name) {
                let e = l.ents.remove(i);
                if matches!(fault, Some(Fault::BadStatFile(_))) { l.bad_files.push(e.name) } else { l.bad.push(e.name) }
            }
        }
        if let Some(Fault::Foreign(name)) = fault {
            for e in l.ents.iter_mut().filter(|e| e.name == name) {
                e.dev += 1;
            }
        }
        Ok(l)
    }
    fn resolve(&self, p: &Path) -> Option<PathBuf> {
        if p.starts_with("/dev/disk/by-uuid") {
            return Some(self.link_to.lock().unwrap().clone().unwrap_or_else(|| PathBuf::from("/dev/sdb2")));
        }
        Some(p.to_path_buf())
    }
    fn fs_id(&self, p: &Path) -> Option<String> {
        RealFs.fs_id(p)
    }
    fn sync(&self, p: &Path) -> std::io::Result<()> {
        if let Some(f) = self.on_sync.lock().unwrap().as_ref() {
            f();
        }
        if self.sync_fails.load(Ordering::SeqCst) {
            return Err(std::io::Error::from_raw_os_error(libc::EIO));
        }
        RealFs.sync(p)
    }
    fn free_bytes(&self, p: &Path) -> Option<u64> {
        (self.free.lock().unwrap())(p)
    }
    fn dev_of(&self, p: &Path) -> Option<u64> {
        let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let devs = self.devs.lock().unwrap();
        devs.iter().filter(|(k, _)| canon.starts_with(k)).max_by_key(|(k, _)| k.components().count()).map(|(_, v)| *v).or_else(|| RealFs.dev_of(p))
    }
    fn drives_of(&self, p: &Path) -> Option<BTreeSet<String>> {
        let g = self.drives.lock().unwrap();
        g.iter().find(|(k, _)| p.starts_with(k)).map_or_else(|| Some(BTreeSet::from(["nvme1n1".to_string()])), |(_, v)| v.clone())
    }
    fn mounts(&self) -> Vec<MountLine> {
        self.lines.lock().unwrap().clone()
    }
    fn owner_can_write(&self, p: &Path) -> bool {
        RealFs.owner_can_write(p)
    }
}

/// A fake drive service: the blocks can be changed by the test, a mount puts the block at a chosen folder.
pub struct FakeBus {
    pub blocks: Mutex<Vec<Block>>,
    pub mount_dirs: Mutex<HashMap<String, PathBuf>>,
    pub mount_error: Mutex<Option<BusError>>,
    pub mount_calls: AtomicUsize,
    pub down: Mutex<bool>,
}

impl MountBus for FakeBus {
    fn blocks(&self) -> Option<Vec<Block>> {
        if *self.down.lock().unwrap() {
            return None;
        }
        Some(self.blocks.lock().unwrap().clone())
    }
    fn fstab(&self) -> Fstab {
        Fstab::readable(BTreeSet::new())
    }
    fn mount(&self, object_path: &str) -> Result<String, BusError> {
        self.mount_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(e) = self.mount_error.lock().unwrap().take() {
            return Err(e);
        }
        let dir = self.mount_dirs.lock().unwrap().get(object_path).cloned().ok_or(BusError::Failed("no folder".into()))?;
        for b in self.blocks.lock().unwrap().iter_mut() {
            if b.path == object_path {
                b.mount_points = vec![dir.to_string_lossy().into_owned()];
            }
        }
        Ok(dir.to_string_lossy().into_owned())
    }
    fn unmount(&self, _object_path: &str) -> Result<(), BusError> {
        panic!("the conversion helper must never unmount anything");
    }
}

pub fn root_block() -> Block {
    Block {
        path: format!("{BLOCKS}nvme0n1p2"),
        device: "/dev/nvme0n1p2".into(),
        drive: Some("/org/freedesktop/UDisks2/drives/Main".into()),
        usage: "filesystem".into(),
        fs_type: "btrfs".into(),
        size_bytes: 2_000_000_000_000,
        has_filesystem: true,
        mount_points: vec!["/".into()],
        uuid: "root-uuid".into(),
        drive_model: "Main Disk".into(),
        drive_serial: "MAIN1".into(),
        part_number: 2,
        part_offset: 1 << 30,
        ..Block::default()
    }
}

/// The partition the tests convert: NTFS, second partition of a drive with a serial number.
pub fn ntfs_block() -> Block {
    Block {
        path: format!("{BLOCKS}sdb2"),
        device: "/dev/sdb2".into(),
        drive: Some("/org/freedesktop/UDisks2/drives/Disk_sdb".into()),
        usage: "filesystem".into(),
        fs_type: "ntfs".into(),
        label: "Games".into(),
        size_bytes: 1_000_000_000_000,
        has_filesystem: true,
        uuid: "AAAA1111BBBB2222".into(),
        drive_model: "Test SSD".into(),
        drive_serial: "SERIAL-ONE".into(),
        part_number: 2,
        part_offset: 1_048_576,
        part_uuid: "0b1c2d3e-02".into(),
        drives: BTreeSet::from(["sdb".to_string()]),
        direct: true,
        ..Block::default()
    }
}

pub fn write(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

pub fn write_bytes(p: &Path, len: usize, seed: u8) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let data: Vec<u8> = (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect();
    std::fs::write(p, data).unwrap();
}

/// A small tree: files of several sizes (one over a chunk), nested folders and an empty one.
pub fn make_tree(root: &Path) {
    write(&root.join("readme.txt"), "hello");
    write_bytes(&root.join("Games/big.bin"), 2_500_000, 7);
    write_bytes(&root.join("Games/Saves/one.sav"), 4096, 1);
    write(&root.join("Docs/a/b/c/deep.txt"), "deep");
    write(&root.join("Docs/\u{00e9}t\u{00e9} 2020.txt"), "unicode name");
    std::fs::create_dir_all(root.join("Empty")).unwrap();
}

/// Names, sizes and contents of everything under `root`, to prove nothing changed.
pub fn snapshot(root: &Path) -> Vec<(String, u64, i64, Vec<u8>)> {
    use std::os::unix::fs::MetadataExt;
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            let m = std::fs::symlink_metadata(&p).unwrap();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            if m.is_dir() {
                stack.push(p);
                out.push((format!("{rel}/"), 0, m.mtime(), Vec::new()));
            } else if m.is_file() {
                out.push((rel, m.len(), m.mtime(), std::fs::read(&p).unwrap()));
            } else {
                out.push((format!("{rel}@"), 0, 0, Vec::new()));
            }
        }
    }
    out.sort();
    out
}

/// A temp folder that is always removable: when it goes away, every folder in it is made writable again first
/// (a test that made something read-only and failed half way must not leave an undeletable tree behind).
pub struct Scratch(Option<TempDir>);

impl Scratch {
    pub fn path(&self) -> &Path {
        self.0.as_ref().expect("a live folder").path()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(d) = self.0.take() {
            make_writable(d.path());
            drop(d);
        }
    }
}

/// `chmod u+rwx` on every folder below (and including) `root`, never following a link. Errors are ignored.
pub fn make_writable(root: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        if !std::fs::symlink_metadata(&d).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let _ = std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755));
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            stack.push(e.path());
        }
    }
}

/// Makes folders read-only for a while and puts them back to 0o755 when it goes out of scope, a panic included.
pub struct ReadOnly(Vec<PathBuf>);

impl ReadOnly {
    pub fn new(paths: impl IntoIterator<Item = PathBuf>) -> ReadOnly {
        use std::os::unix::fs::PermissionsExt;
        let list: Vec<PathBuf> = paths.into_iter().collect();
        for p in &list {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o555)).unwrap();
        }
        ReadOnly(list)
    }

    /// Puts the folders back now (the guard still does it again, harmlessly, when dropped).
    pub fn restore(&self) {
        use std::os::unix::fs::PermissionsExt;
        for p in &self.0 {
            let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755));
        }
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        self.restore();
    }
}

const SHM: &str = "/dev/shm";

fn disk_base() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("convert-tests")
}

/// The run a test folder belongs to: `lunaris-conv-<pid>-x` in memory, `t-<pid>-x` on the disk. Memory is shared with
/// every other program, so only the long name counts there.
fn run_of(folder: &Path) -> Option<u32> {
    let prefix = if folder.parent() == Some(Path::new(SHM)) { "lunaris-conv-" } else { "t-" };
    folder.file_name()?.to_str()?.strip_prefix(prefix)?.split_once('-')?.0.parse().ok()
}

#[test]
fn only_the_tests_own_folders_are_cleaned_up() {
    assert_eq!(run_of(&Path::new(SHM).join("lunaris-conv-2026-ab")), Some(2026));
    assert_eq!(run_of(&disk_base().join("t-2026-ab")), Some(2026));
    for other in ["t-2026-ab", "lunaris-2026-ab", "lunaris-conv-ab"] {
        assert_eq!(run_of(&Path::new(SHM).join(other)), None, "{other}");
    }
    assert_eq!(run_of(&disk_base().join("lunaris-conv-2026-ab")), None);
}

/// A run that ends in the middle (a kill, a timeout, its output cut off) cannot remove its folders itself, and those
/// in /dev/shm are memory. So the first folder of a run starts a small helper that waits for the run to end, however it
/// ends (its input closes then), and removes this run's own folders. What even that missed is removed by the next run.
fn clean_up_when_the_run_ends() {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::process::CommandExt;
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let script = r#"trap '' INT TERM HUP; read -r _; for d in "$1"/lunaris-conv-"$3"-* "$2"/t-"$3"-*; do [ -d "$d" ] && chmod -R u+rwX "$d" && rm -rf "$d"; done"#;
        let me = std::process::id();
        let null = std::process::Stdio::null;
        // (A group of its own: a kill or Ctrl+C for the whole run does not reach it.)
        let helper = std::process::Command::new("sh").process_group(0).args(["-c", script, "sh", SHM]).arg(disk_base()).arg(me.to_string()).stdin(std::process::Stdio::piped()).stdout(null()).stderr(null()).spawn().expect("the clean-up helper");
        // Its input is held open until this process is gone, so it is never waited for.
        std::mem::forget(helper);
        let uid = unsafe { libc::geteuid() };
        for e in [PathBuf::from(SHM), disk_base()].iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten() {
            let dead = run_of(&e.path()).is_some_and(|pid| !Path::new("/proc").join(pid.to_string()).exists());
            if dead && std::fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_dir() && m.uid() == uid) {
                make_writable(&e.path());
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    });
}

fn scratch(base: &Path, kind: &str) -> Scratch {
    std::fs::create_dir_all(base).unwrap();
    clean_up_when_the_run_ends();
    Scratch(Some(tempfile::Builder::new().prefix(&format!("{kind}-{}-", std::process::id())).tempdir_in(base).unwrap()))
}

pub fn tmp_shm() -> Scratch {
    scratch(Path::new(SHM), "lunaris-conv")
}

/// A temp folder on the disk that holds the build (not under /tmp, which holding places refuse).
pub fn tmp_disk() -> Scratch {
    scratch(&disk_base(), "t")
}

const DIE: &str = "LUNARIS_TEST_DIE_WITH_FOLDERS";

/// Does nothing in a normal run; the test below starts it in a run of its own, which it ends the hard way.
#[test]
fn a_run_that_dies_with_folders() {
    if std::env::var_os(DIE).is_none() {
        return;
    }
    let (a, b) = (tmp_shm(), tmp_disk());
    make_tree(a.path());
    make_tree(b.path());
    let _guard = ReadOnly::new([a.path().join("Docs"), b.path().join("Docs")]);
    unsafe { libc::raise(libc::SIGKILL) };
}

#[test]
fn a_killed_run_leaves_no_folders_behind() {
    let mut run = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "convert::testsupport::a_run_that_dies_with_folders"]).env(DIE, "1").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let pid = run.id();
    assert!(!run.wait().unwrap().success(), "it was killed");
    let left = || [PathBuf::from(SHM), disk_base()].iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().filter(|e| run_of(&e.path()) == Some(pid)).count();
    let t = Instant::now();
    while left() > 0 {
        assert!(t.elapsed() < Duration::from_secs(20), "{} folders are still there", left());
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Everything a service test needs.
pub struct Rig {
    pub src: Scratch,
    pub place: Scratch,
    pub newfs: Scratch,
    pub state: Scratch,
    pub bus: Arc<FakeBus>,
    pub fs: Arc<FakeFs>,
    pub conv: Arc<Convert>,
    pub cx: Cx,
}

pub struct NoDialog;

impl FolderDialog for NoDialog {
    fn choose(&self) -> Option<PathBuf> {
        None
    }
}

pub struct PickDialog(pub PathBuf);

impl FolderDialog for PickDialog {
    fn choose(&self) -> Option<PathBuf> {
        Some(self.0.clone())
    }
}

impl Rig {
    pub fn new() -> Rig {
        let src = tmp_shm();
        let newfs = tmp_shm();
        let place = tmp_disk();
        let state = tmp_disk();
        let paths = Paths::under(state.path());
        let b = ntfs_block();
        let bus = Arc::new(FakeBus {
            blocks: Mutex::new(vec![root_block(), b.clone()]),
            mount_dirs: Mutex::new(HashMap::from([(b.path.clone(), src.path().to_path_buf())])),
            mount_error: Mutex::new(None),
            mount_calls: AtomicUsize::new(0),
            down: Mutex::new(false),
        });
        let fs = FakeFs::new();
        fs.add_mount(Path::new("/"), "btrfs", "/dev/nvme0n1p2", false);
        fs.add_mount(place.path(), "ext4", "/dev/nvme1n1p1", false);
        fs.add_mount(src.path(), "ntfs", "/dev/sdb2", false);
        let mounting = Arc::new(Mounting::new(PromptGate::new(), bus.clone() as Arc<dyn MountBus>, paths.clone(), SALT.into()));
        let _ = BusctlMountBus::new; // the real bus is never built here
        let conv = Convert::with_tuning(paths, SALT.into(), mounting, fs.clone(), Tuning { recheck_bytes: 0, reserve: 0, view_age: Duration::ZERO, test_any_mount: true });
        let cx = Cx { now_s: 1_800_000_000, home: place.path().to_path_buf(), protected: vec![place.path().join(".ollama")], uid: 1000, gid: 1000 };
        Rig { src, place, newfs, state, bus, fs, conv, cx }
    }

    /// Changes the fake drive service's idea of the source partition.
    pub fn edit_source(&self, f: impl FnOnce(&mut Block)) {
        let mut g = self.bus.blocks.lock().unwrap();
        f(g.iter_mut().find(|b| b.path.ends_with("sdb2")).unwrap());
    }

    pub fn id(&self) -> String {
        self.conv.candidates().rows[0].id.clone()
    }

    pub fn act(&self, name: &str) -> Result<String, String> {
        self.conv.act(name, "", &self.cx, &NoDialog)
    }

    pub fn act_arg(&self, name: &str, arg: &str) -> Result<String, String> {
        self.conv.act(name, arg, &self.cx, &NoDialog)
    }

    pub fn state(&self) -> String {
        self.conv.view(&self.cx).state.to_string()
    }

    /// Waits until no worker runs (and fails the test after a while).
    pub fn settle(&self) {
        let t = Instant::now();
        loop {
            if self.conv.st().run == Run::Idle {
                return;
            }
            assert!(t.elapsed() < Duration::from_secs(60), "the worker did not finish");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A new service over the same state file, as after a restart.
    pub fn restarted(&self) -> Arc<Convert> {
        let mounting = Arc::new(Mounting::new(PromptGate::new(), self.bus.clone() as Arc<dyn MountBus>, Paths::under(self.state.path()), SALT.into()));
        Convert::with_tuning(Paths::under(self.state.path()), SALT.into(), mounting, self.fs.clone(), Tuning { recheck_bytes: 0, reserve: 0, view_age: Duration::ZERO, test_any_mount: true })
    }
}
