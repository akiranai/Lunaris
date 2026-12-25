//! What the helper needs to know about the machine's file systems, behind a trait so the tests can stand
//! temp folders in for drives: free space, which device a folder is on, the mount list, and whether the
//! owner may write somewhere. Also the rules for where a holding copy may go.

use crate::scan::is_protected;
use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub const GIB: u64 = 1 << 30;

/// What the copy needs: the data, a tenth more, and 5 GiB to spare.
pub fn needed_bytes(size: u64) -> u64 {
    size.saturating_add(size / 10).saturating_add(5 * GIB)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountLine {
    pub point: PathBuf,
    pub source: String,
    pub fstype: String,
    pub read_only: bool,
}

/// What a folder entry is, looked at without following links.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntKind {
    Dir,
    File(u64),
    Link,
    Special,
}

#[derive(Clone, Debug)]
pub struct Ent {
    pub name: std::ffi::OsString,
    pub kind: EntKind,
    /// The device number of the file system the entry is on (a folder with another one is a mount inside).
    pub dev: u64,
    /// The date, seconds and nanoseconds.
    pub mtime: (i64, i64),
    /// Where a link points (raw bytes); empty for anything else.
    pub target: Vec<u8>,
}

/// A folder listing: the entries, the names whose details could not be read, and whether the listing stopped on an error.
#[derive(Clone, Debug, Default)]
pub struct Listing {
    pub ents: Vec<Ent>,
    /// Entries whose details could not be read and that are NOT known to be regular files (could be folders):
    /// whatever is below them was never seen, so they block.
    pub bad: Vec<std::ffi::OsString>,
    /// Entries whose details could not be read but that the folder listing itself says are regular files.
    pub bad_files: Vec<std::ffi::OsString>,
    /// An error came up while listing: whatever follows it in the folder was never seen.
    pub incomplete: bool,
}

pub trait FsView: Send + Sync {
    /// The entries of one folder. `Err` when the folder cannot be opened at all.
    fn list(&self, dir: &Path) -> std::io::Result<Listing>;
    /// An id of the file system holding `p` (stays the same while it is the same file system).
    fn fs_id(&self, p: &Path) -> Option<String>;
    /// Where a path really points (links followed): used to check a by-uuid link against the device node.
    fn resolve(&self, p: &Path) -> Option<PathBuf>;
    /// Write everything of the file system holding `p` to the disk; an error means it may not be safe there.
    fn sync(&self, p: &Path) -> std::io::Result<()>;
    /// Space the owner can still use on the file system holding `p`.
    fn free_bytes(&self, p: &Path) -> Option<u64>;
    /// The device number of the file system holding `p` (`p` followed to its real place).
    fn dev_of(&self, p: &Path) -> Option<u64>;
    /// The real drives below the folder `p`, as the kernel names them; `None` when that cannot be told.
    fn drives_of(&self, p: &Path) -> Option<BTreeSet<String>>;
    /// Every mount of the running system.
    fn mounts(&self) -> Vec<MountLine>;
    /// May the owner create files in this folder?
    fn owner_can_write(&self, p: &Path) -> bool;
}

/// The real machine.
pub struct RealFs;

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|d| (b'0'..=b'7').contains(d)) {
            out.push((u32::from(b[i + 1] - b'0') * 64 + u32::from(b[i + 2] - b'0') * 8 + u32::from(b[i + 3] - b'0')) as u8);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `/proc/mounts` text to mount lines.
pub fn parse_mounts(text: &str) -> Vec<MountLine> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (src, point, fstype, opts) = (f.next()?, f.next()?, f.next()?, f.next().unwrap_or(""));
            Some(MountLine { point: PathBuf::from(unescape(point)), source: unescape(src), fstype: fstype.to_string(), read_only: opts.split(',').any(|o| o == "ro") })
        })
        .collect()
}

/// The mount holding `path`: the longest mount point that is a prefix of it.
pub fn mount_of<'a>(path: &Path, mounts: &'a [MountLine]) -> Option<&'a MountLine> {
    mounts.iter().filter(|m| path.starts_with(&m.point)).max_by_key(|m| m.point.components().count())
}

impl FsView for RealFs {
    fn list(&self, dir: &Path) -> std::io::Result<Listing> {
        let mut out = Listing::default();
        for e in std::fs::read_dir(dir)? {
            // std's listing ends after an error: nothing that follows it in the folder will be seen.
            let Ok(e) = e else {
                out.incomplete = true;
                break;
            };
            let name = e.file_name();
            let Ok(m) = std::fs::symlink_metadata(e.path()) else {
                // Only a positive "regular file" from the listing makes this a known unreadable file.
                if e.file_type().is_ok_and(|t| t.is_file()) {
                    out.bad_files.push(name);
                } else {
                    out.bad.push(name);
                }
                continue;
            };
            let ft = m.file_type();
            let kind = if ft.is_symlink() {
                EntKind::Link
            } else if ft.is_dir() {
                EntKind::Dir
            } else if ft.is_file() {
                EntKind::File(m.len())
            } else {
                EntKind::Special
            };
            let target = if kind == EntKind::Link { std::fs::read_link(e.path()).map(|t| std::os::unix::ffi::OsStrExt::as_bytes(t.as_os_str()).to_vec()).unwrap_or_default() } else { Vec::new() };
            out.ents.push(Ent { name, kind, dev: m.dev(), mtime: (m.mtime(), m.mtime_nsec()), target });
        }
        Ok(out)
    }

    fn resolve(&self, p: &Path) -> Option<PathBuf> {
        std::fs::canonicalize(p).ok()
    }

    fn fs_id(&self, p: &Path) -> Option<String> {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        // SAFETY: `c` is a valid C string and `st` a zeroed statfs the call fills in.
        if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
            return None;
        }
        // SAFETY: fsid_t is two plain integers; read as bytes.
        let b: [u8; std::mem::size_of::<libc::fsid_t>()] = unsafe { std::mem::transmute(st.f_fsid) };
        Some(b.iter().map(|x| format!("{x:02x}")).collect())
    }

    fn sync(&self, p: &Path) -> std::io::Result<()> {
        use std::os::fd::AsRawFd;
        let f = std::fs::File::open(p)?;
        // SAFETY: syncfs only needs a valid open descriptor.
        if unsafe { libc::syncfs(f.as_raw_fd()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    fn free_bytes(&self, p: &Path) -> Option<u64> {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: `c` is a valid C string and `st` a zeroed statvfs the call fills in.
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
            return None;
        }
        Some((st.f_bavail as u64).saturating_mul(st.f_frsize as u64))
    }

    fn dev_of(&self, p: &Path) -> Option<u64> {
        std::fs::metadata(p).ok().map(|m| m.dev())
    }

    fn drives_of(&self, p: &Path) -> Option<BTreeSet<String>> {
        crate::mounting::system::drives_of_folder(p, Path::new("/"))
    }

    fn mounts(&self) -> Vec<MountLine> {
        std::fs::read("/proc/mounts").map(|b| parse_mounts(&String::from_utf8_lossy(&b))).unwrap_or_default()
    }

    fn owner_can_write(&self, p: &Path) -> bool {
        use std::os::unix::ffi::OsStrExt;
        let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return false };
        // SAFETY: valid C string; access() only reads.
        unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
    }
}

// ---- where a holding copy may go ----

/// Linux formats that keep names, dates and sizes exactly: the only ones a holding copy may live on.
const HOLDING_FS: [&str; 8] = ["ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs", "bcachefs", "zfs"];
/// Memory-backed and network file systems (and anything that is not a plain disk).
const TEMPORARY_FS: [&str; 6] = ["tmpfs", "ramfs", "devtmpfs", "overlay", "squashfs", "efivarfs"];
/// Folders that are cleared by the system or live in memory.
const TEMP_TREES: [&str; 5] = ["/tmp", "/var/tmp", "/dev/shm", "/run/user", "/run/lock"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub text: String,
    /// How many bytes short it is, when that was the reason.
    pub short_by: Option<u64>,
}

fn no(text: &str) -> Refusal {
    Refusal { text: text.to_string(), short_by: None }
}

/// What a holding place was checked against.
pub struct PlaceCtx<'a> {
    pub fs: &'a dyn FsView,
    /// The device number (when it is mounted), mount folder and device file of the drive being converted.
    pub source_dev: Option<u64>,
    pub source_mount: Option<&'a Path>,
    pub source_device: &'a str,
    /// The real drives it is on (none known while it is not connected).
    pub source_drives: BTreeSet<String>,
    pub protected: &'a [PathBuf],
    pub need: u64,
}

/// A folder that may hold the copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The real folder (links resolved) in which `Lunaris holding` will be made.
    pub dir: PathBuf,
    pub mount_point: PathBuf,
    pub fstype: String,
    pub free: u64,
}

fn is_network(fstype: &str) -> bool {
    ["nfs", "cifs", "smb", "ceph", "gluster", "afs", "9p", "fuse.", "davfs", "sshfs", "lustre"].iter().any(|p| fstype.starts_with(p))
}

/// Every rule for a place to put the holding copy, in one function. The window never decides any of it.
pub fn validate_place(raw: &Path, cx: &PlaceCtx) -> Result<Place, Refusal> {
    if !raw.is_absolute() {
        return Err(no("Lunaris can only use a place named by its full path."));
    }
    let md = std::fs::symlink_metadata(raw).map_err(|_| no("Lunaris could not open that folder."))?;
    if md.file_type().is_symlink() {
        return Err(no("That is a link to a folder, not a folder. Pick the folder itself."));
    }
    if !md.is_dir() {
        return Err(no("Lunaris could not open that folder."));
    }
    let canon = std::fs::canonicalize(raw).map_err(|_| no("Lunaris could not open that folder."))?;
    let prot: Vec<PathBuf> = cx.protected.iter().cloned().chain(cx.protected.iter().filter_map(|p| std::fs::canonicalize(p).ok())).collect();
    if is_protected(&canon, &prot) || is_protected(raw, &prot) {
        return Err(no("That folder is protected (it holds AI models), so Lunaris will not put a copy there."));
    }
    let mounts = cx.fs.mounts();
    let Some(m) = mount_of(&canon, &mounts) else { return Err(no("Lunaris could not tell which drive that folder is on, so it will not use it.")) };
    let src_mount = cx.source_mount.map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
    let same_dev = cx.source_dev.is_some() && cx.fs.dev_of(&canon) == cx.source_dev;
    if same_dev || (!cx.source_device.is_empty() && m.source == cx.source_device) || src_mount.as_ref().is_some_and(|s| canon.starts_with(s)) {
        return Err(no("That place is on the drive being converted. Erasing the drive would erase the copy too."));
    }
    if TEMP_TREES.iter().any(|t| canon.starts_with(t)) || (canon.starts_with("/run") && !canon.starts_with("/run/media")) {
        return Err(no("That is a temporary place: the system clears it or it lives in memory. A copy kept there could disappear."));
    }
    if TEMPORARY_FS.contains(&m.fstype.as_str()) {
        return Err(no("That is a temporary place: it lives in memory. A copy kept there could disappear."));
    }
    if is_network(&m.fstype) {
        return Err(no("That is a network place. A copy kept there could vanish with the connection, so Lunaris will not use it."));
    }
    if !HOLDING_FS.contains(&m.fstype.as_str()) {
        return Err(no("That drive uses a Windows format (or one Lunaris does not know), which does not keep names and dates exactly. Pick a place on a Linux-format drive."));
    }
    match cx.fs.drives_of(&canon) {
        _ if cx.source_drives.is_empty() => return Err(no("Connect the drive you are converting first: Lunaris must see that the copy goes to another drive.")),
        None => return Err(no("Lunaris could not tell which drive that folder is on, so it will not use it.")),
        Some(d) if !d.is_disjoint(&cx.source_drives) => return Err(no("That place is on the same drive as the partition being converted. If that drive fails, the files and the copy are both gone. Pick a place on another drive.")),
        Some(_) => {}
    }
    let Some(free) = cx.fs.free_bytes(&canon) else { return Err(no("Lunaris could not read how much room is there, so it will not use it.")) };
    if free < cx.need {
        return Err(Refusal { text: format!("Not enough room there: it needs {} and {} is free.", gib(cx.need), gib(free)), short_by: Some(cx.need - free) });
    }
    if !cx.fs.owner_can_write(&canon) {
        return Err(no("You cannot write in that folder."));
    }
    Ok(Place { dir: canon, mount_point: m.point.clone(), fstype: m.fstype.clone(), free })
}

/// "12.3 GB" for sizes in the helper's own sentences, as the window writes them.
pub fn gib(b: u64) -> String {
    crate::size::bytes(b)
}

/// The name of the holding folder: the label (made safe as a folder name) and the date.
pub fn holding_name(label: &str, y: i64, m: u32, d: u32) -> String {
    let mut s: String = label
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') { c } else { '_' })
        .take(40)
        .collect();
    s = s.trim().trim_start_matches('.').to_string();
    if s.is_empty() {
        s = "drive".into();
    }
    format!("{s}-{y:04}-{m:02}-{d:02}")
}

/// Year, month, day of a day count since 1970-01-01 (civil calendar).
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `2026-12-10` for a moment in time (the owner's own clock).
pub fn date_text(now_s: i64) -> String {
    let off = crate::timeutil::local_offset_s(now_s);
    let (y, m, d) = civil_from_days((now_s + off).div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// The holding folder's name for a moment in time (the owner's own clock).
pub fn holding_name_at(label: &str, now_s: i64) -> String {
    let off = crate::timeutil::local_offset_s(now_s);
    let (y, m, d) = civil_from_days((now_s + off).div_euclid(86_400));
    holding_name(label, y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::testsupport::*;

    struct Rigged {
        fs: Arc<FakeFs>,
        src: Scratch,
        place: Scratch,
    }

    use std::sync::Arc;

    fn rigged() -> Rigged {
        let fs = FakeFs::new();
        let (src, place) = (tmp_shm(), tmp_disk());
        fs.add_mount(Path::new("/"), "btrfs", "/dev/nvme0n1p2", false);
        fs.add_mount(place.path(), "ext4", "/dev/nvme1n1p1", false);
        fs.add_mount(src.path(), "ntfs", "/dev/sdb2", false);
        fs.devs.lock().unwrap().insert(src.path().to_path_buf(), 77);
        Rigged { fs, src, place }
    }

    fn check(r: &Rigged, raw: &Path, protected: &[PathBuf], need: u64) -> Result<Place, Refusal> {
        let cx = PlaceCtx { fs: &*r.fs, source_dev: Some(77), source_mount: Some(r.src.path()), source_device: "/dev/sdb2", source_drives: set(&["sdb"]), protected, need };
        validate_place(raw, &cx)
    }

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn another_partition_of_the_same_drive_is_refused_and_so_is_a_place_on_a_drive_that_cannot_be_told() {
        let r = rigged();
        let on = |d: Option<BTreeSet<String>>| {
            r.fs.drives.lock().unwrap().insert(r.place.path().to_path_buf(), d);
            check(&r, r.place.path(), &[], 1000)
        };
        assert!(on(Some(set(&["nvme1n1"]))).is_ok());
        for same in [set(&["sdb"]), set(&["nvme1n1", "sdb"])] {
            let e = on(Some(same)).unwrap_err();
            assert!(e.text.contains("on the same drive as the partition being converted"), "{}", e.text);
        }
        assert!(on(None).unwrap_err().text.contains("could not tell which drive"));
        // Without the drive there is nothing to compare with.
        on(Some(set(&["nvme1n1"]))).unwrap();
        let cx = PlaceCtx { fs: &*r.fs, source_dev: None, source_mount: None, source_device: "", source_drives: BTreeSet::new(), protected: &[], need: 1 };
        assert!(validate_place(r.place.path(), &cx).unwrap_err().text.starts_with("Connect the drive you are converting first"));
    }

    #[test]
    fn a_folder_on_another_linux_drive_with_room_is_accepted() {
        let r = rigged();
        let p = check(&r, r.place.path(), &[], 1000).unwrap();
        assert_eq!(p.fstype, "ext4");
        assert_eq!(p.dir, std::fs::canonicalize(r.place.path()).unwrap());
    }

    #[test]
    fn the_drive_being_converted_is_refused_by_device_by_folder_and_by_device_file() {
        let r = rigged();
        let inside = r.src.path().join("sub");
        std::fs::create_dir(&inside).unwrap();
        for p in [r.src.path().to_path_buf(), inside] {
            let e = check(&r, &p, &[], 1).unwrap_err();
            assert!(e.text.contains("on the drive being converted") || e.text.contains("Windows format"), "{}", e.text);
        }
        // A Linux-format folder on the very same device (the partition's own device number) is refused too.
        let again = tmp_disk();
        r.fs.add_mount(again.path(), "ext4", "/dev/nvme2n1p1", false);
        r.fs.devs.lock().unwrap().insert(again.path().to_path_buf(), 77);
        assert!(check(&r, again.path(), &[], 1).unwrap_err().text.contains("on the drive being converted"));
        // And one whose mount line names the same device file.
        let third = tmp_disk();
        r.fs.add_mount(third.path(), "ext4", "/dev/sdb2", false);
        assert!(check(&r, third.path(), &[], 1).unwrap_err().text.contains("on the drive being converted"));
    }

    #[test]
    fn protected_folders_and_their_insides_are_refused() {
        let r = rigged();
        let models = r.place.path().join(".ollama");
        std::fs::create_dir_all(models.join("models")).unwrap();
        for p in [models.clone(), models.join("models")] {
            let e = check(&r, &p, std::slice::from_ref(&models), 1).unwrap_err();
            assert!(e.text.contains("protected"), "{}", e.text);
        }
        assert!(check(&r, r.place.path(), &[models], 1).is_ok(), "a folder that merely contains one is fine to use");
    }

    #[test]
    fn too_little_room_says_how_much_is_missing() {
        let r = rigged();
        r.fs.set_free(|_| Some(40 * GIB));
        let need = needed_bytes(100 * GIB);
        assert_eq!(need, 100 * GIB + 10 * GIB + 5 * GIB);
        let e = check(&r, r.place.path(), &[], need).unwrap_err();
        assert_eq!(e.short_by, Some(need - 40 * GIB));
        assert!(e.text.contains("Not enough room"), "{}", e.text);
        assert!(check(&r, r.place.path(), &[], 40 * GIB).is_ok(), "exactly enough is enough");
    }

    #[test]
    fn temporary_network_and_windows_format_places_are_refused() {
        let r = rigged();
        let shm = tmp_shm();
        for (fstype, want) in [("tmpfs", "temporary"), ("nfs4", "network"), ("cifs", "network"), ("fuse.sshfs", "network"), ("ntfs", "Windows format"), ("exfat", "Windows format"), ("vfat", "Windows format")] {
            let d = tmp_disk();
            r.fs.add_mount(d.path(), fstype, "/dev/x", false);
            let e = check(&r, d.path(), &[], 1).unwrap_err();
            assert!(e.text.contains(want), "{fstype}: {}", e.text);
        }
        // Folders the system clears, whatever drive they are on.
        let e = check(&r, shm.path(), &[], 1).unwrap_err();
        assert!(e.text.contains("temporary"), "{}", e.text);
        let e = check(&r, Path::new("/tmp"), &[], 1).unwrap_err();
        assert!(e.text.contains("temporary"), "{}", e.text);
    }

    #[test]
    fn links_files_relative_and_missing_paths_are_refused() {
        let r = rigged();
        let link = r.place.path().join("link");
        std::os::unix::fs::symlink(r.place.path(), &link).unwrap();
        assert!(check(&r, &link, &[], 1).unwrap_err().text.contains("link"));
        let file = r.place.path().join("f");
        std::fs::write(&file, "x").unwrap();
        assert!(check(&r, &file, &[], 1).is_err());
        assert!(check(&r, Path::new("relative/dir"), &[], 1).is_err());
        assert!(check(&r, &r.place.path().join("nope"), &[], 1).is_err());
        r.fs.set_free(|_| None);
        assert!(check(&r, r.place.path(), &[], 1).unwrap_err().text.contains("how much room"));
    }

    #[test]
    fn a_folder_the_owner_cannot_write_in_is_refused() {
        let r = rigged();
        let d = r.place.path().join("ro");
        std::fs::create_dir(&d).unwrap();
        let read_only = ReadOnly::new([d.clone()]);
        let e = check(&r, &d, &[], 1);
        read_only.restore();
        if std::fs::File::create(d.join("probe")).is_ok() && e.is_ok() {
            return; // running as root
        }
        assert!(e.unwrap_err().text.contains("cannot write"));
    }

    #[test]
    fn mount_lines_are_read_with_their_escapes_and_read_only_flag() {
        let m = parse_mounts("/dev/sdb2 /run/media/me/My\\040Games ntfs3 rw,nosuid 0 0\n/dev/sdc1 /mnt/usb vfat ro,relatime 0 0\nbroken\n");
        assert_eq!(m.len(), 2);
        assert_eq!((m[0].point.as_path(), m[0].fstype.as_str(), m[0].read_only), (Path::new("/run/media/me/My Games"), "ntfs3", false));
        assert!(m[1].read_only);
        assert_eq!(mount_of(Path::new("/run/media/me/My Games/x/y"), &m).unwrap().source, "/dev/sdb2");
        assert!(mount_of(Path::new("/elsewhere"), &m).is_none());
    }

    #[test]
    fn the_holding_folder_is_named_after_the_label_and_the_date() {
        assert_eq!(holding_name("Games", 2026, 12, 9), "Games-2026-12-09");
        assert_eq!(holding_name("My Games/../x", 2026, 1, 2), "My Games____x-2026-01-02");
        assert_eq!(holding_name("", 2026, 1, 2), "drive-2026-01-02");
        assert_eq!(holding_name("..hidden", 2026, 1, 2), "__hidden-2026-01-02", "no leading dot: the folder is not hidden");
        assert!(!holding_name("a/b", 2026, 1, 2).contains('/'));
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_797), (2026, 12, 10));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
    }

    #[test]
    fn sizes_in_sentences_are_the_windows_own() {
        assert_eq!(gib(2_500_000_000), "2.33 GB");
        assert_eq!(gib(1_000_204_886_016), "932 GB");
        assert_eq!(gib(500_000), "488 KB");
    }
}
