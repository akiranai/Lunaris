//! "Move to trash…" from the storage map. Two steps: `preview` checks the item
//! and hands back a short-lived token; `confirm` takes only that token, checks
//! everything again against the path stored with it, and moves the item to the
//! freedesktop trash. Nothing here ever deletes: on any error the item stays.

use crate::actionlog::{self, ActionEntry};
use crate::paths::Paths;
use crate::scan::models::{in_store, models_in, Models, CANNOT_TELL, HOLDS_MODELS, IS_MODEL};
use crate::scan::{contains_protected, holds_trash, is_in_trash, is_protected, parse_mounts, Entry, NodeKind, ScanState, Trashes};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const TOKEN_LIFE: Duration = Duration::from_secs(120);
const MAX_PENDING: usize = 16;
/// Most files one batch request may carry (the biggest list holds 200).
pub const MAX_BATCH: usize = 200;

/// What the checks need to know about the machine and the owner's settings.
pub struct Env {
    pub home: PathBuf,
    pub protected: Vec<PathBuf>,
    /// Every mount point on the system.
    pub mounts: Vec<PathBuf>,
}

impl Env {
    pub fn new(home: PathBuf, protected: Vec<PathBuf>, mounts_text: &str) -> Env {
        Env { home, protected, mounts: parse_mounts(mounts_text).into_iter().map(|m| m.point).collect() }
    }

    /// The trash folders, looked up now.
    pub fn trashes(&self) -> Trashes {
        Trashes::with_mounts(&self.home, &self.mounts)
    }
}

pub const ALREADY: &str = "This is already in the trash.";
pub const HOLDS_TRASH: &str = "This folder holds the trash, so Lunaris will not move it.";

/// The scan tree as the checks see it.
pub trait Tree {
    fn lookup(&self, path: &Path) -> Option<Entry>;
    fn forget(&self, path: &Path);
}

impl Tree for ScanState {
    fn lookup(&self, path: &Path) -> Option<Entry> {
        ScanState::lookup(self, path)
    }
    fn forget(&self, path: &Path) {
        ScanState::forget(self, path)
    }
}

/// The only thing that touches files.
pub trait Trasher {
    /// Looks at the real file system right before the move and returns the
    /// path to hand to `trash` (canonical parent + name), or why not.
    fn resolve(&self, path: &Path, kind: NodeKind, env: &Env) -> Result<PathBuf, String>;
    fn trash(&self, path: &Path) -> Result<(), String>;
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Preview {
    pub token: String,
    pub path: String,
    pub size: u64,
    pub files: u64,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Done {
    pub path: String,
    pub size: u64,
    /// Set when something worth saying happened after the move (the log write failed).
    pub note: Option<String>,
}

struct Pending {
    path: PathBuf,
    at: Instant,
}

struct PendingBatch {
    paths: Vec<PathBuf>,
    at: Instant,
}

#[derive(Default)]
pub struct Trashcan {
    pending: Mutex<HashMap<String, Pending>>,
    batches: Mutex<HashMap<String, PendingBatch>>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct BatchFile {
    /// For showing only (home as `~`).
    pub path: String,
    pub size: u64,
    /// What moving it gives back: its size, or nothing when it has another name elsewhere.
    pub frees: u64,
    pub shared: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct BatchPreview {
    pub token: String,
    pub files: Vec<BatchFile>,
    pub total_bytes: u64,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct BatchFailed {
    pub path: String,
    pub why: String,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct BatchDone {
    pub moved: u32,
    pub freed_bytes: u64,
    /// Names moved that freed nothing by themselves: another name for the file exists elsewhere.
    pub shared: Vec<String>,
    pub failed: Vec<BatchFailed>,
    pub note: Option<String>,
}

fn links_of(p: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(p).map_or(1, |m| if m.is_file() { m.nlink() } else { 1 })
}

fn refuse<T>(why: &str) -> Result<T, String> {
    Err(why.to_string())
}

/// No `..`, no `.`, no doubled or trailing slash: the text is exactly its components.
fn is_plain(p: &Path) -> bool {
    !p.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) && p.components().collect::<PathBuf>().as_os_str() == p.as_os_str()
}

/// Every reason to say no, in one place. Returns the tree's entry for `raw`.
pub fn check(raw: &str, env: &Env, tree: &dyn Tree) -> Result<Entry, String> {
    if raw.is_empty() {
        return refuse("Pick one folder or file first.");
    }
    let p = PathBuf::from(raw);
    if !p.is_absolute() {
        return refuse("Lunaris only moves items by their full path.");
    }
    if !is_plain(&p) {
        return refuse("That path is not in its plain form, so Lunaris will not move it.");
    }
    if p == env.home {
        return refuse("Lunaris will not move your whole home folder.");
    }
    if !p.starts_with(&env.home) {
        return refuse("That item is outside your home folder, so Lunaris will not move it.");
    }
    let trashes = env.trashes();
    if is_in_trash(&p, &trashes) {
        return refuse(ALREADY);
    }
    if holds_trash(&p, &trashes) {
        return refuse(HOLDS_TRASH);
    }
    if is_protected(&p, &env.protected) {
        return refuse("This folder is protected, so Lunaris will not move it.");
    }
    if contains_protected(&p, &env.protected) {
        return refuse("This folder contains a protected folder, so Lunaris will not move it.");
    }
    if env.mounts.iter().any(|m| m == &p) {
        return refuse("That is a separate drive, so Lunaris will not move it.");
    }
    if env.mounts.iter().any(|m| m.starts_with(&p)) {
        return refuse("This folder contains a separate drive, so Lunaris will not move it.");
    }
    let Some(e) = tree.lookup(&p) else {
        return refuse("That item is not in the current scan, so Lunaris will not move it.");
    };
    if e.bucket_count > 0 || e.path.as_os_str().is_empty() {
        return refuse("Pick one folder or file first.");
    }
    if e.protected {
        return refuse("This folder is protected, so Lunaris will not move it.");
    }
    if e.holds_protected {
        return refuse("This folder contains a protected folder, so Lunaris will not move it.");
    }
    if e.models || in_store(&p) {
        return refuse(if e.kind == NodeKind::Dir { HOLDS_MODELS } else { IS_MODEL });
    }
    if e.view_only {
        return refuse("This part of the drive is view-only in Lunaris.");
    }
    if e.snapshot_stub {
        return refuse("Snapshots are managed on their own page, not here.");
    }
    Ok(e)
}

/// The folder "Open in file manager" should show for `raw`: the folder itself,
/// or the folder holding a file. Only the home folder and items in the current
/// scan qualify, and nothing is ever opened that is not a folder.
pub fn folder_to_open(raw: &str, env: &Env, tree: &dyn Tree) -> Result<PathBuf, String> {
    folder_to_open_with(raw, env, tree, &real_folder)
}

/// A real folder on disk right now: not a link, not a file, not gone.
fn real_folder(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// `is_folder` re-checks the real file system (the scan may be old: the folder
/// could have been replaced by a link or a file since).
pub fn folder_to_open_with(raw: &str, env: &Env, tree: &dyn Tree, is_folder: &dyn Fn(&Path) -> bool) -> Result<PathBuf, String> {
    let p = PathBuf::from(raw);
    if raw.is_empty() || !p.is_absolute() || !is_plain(&p) {
        return refuse("Lunaris cannot open that place.");
    }
    if p == env.home {
        return Ok(p);
    }
    // A drive the owner has mounted (its own folder under /run/media, /media or /mnt): opening it shows
    // a folder and changes nothing, and it is the next thing to do after a "Mount" click.
    if env.mounts.contains(&p) && ["/run/media/", "/media/", "/mnt/"].iter().any(|d| p.starts_with(d)) && is_folder(&p) {
        return Ok(p);
    }
    let Some(e) = tree.lookup(&p) else {
        return refuse("That item is not in the current scan.");
    };
    if e.kind == NodeKind::Dir && is_folder(&p) {
        Ok(p)
    } else {
        p.parent().map(Path::to_path_buf).ok_or_else(|| "Lunaris cannot open that place.".to_string())
    }
}

fn token() -> Option<String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

impl Trashcan {
    /// A preview is waiting for its confirmation (the scan map must stay until it is used or expires).
    pub fn has_live_token(&self) -> bool {
        self.pending.lock().unwrap_or_else(|x| x.into_inner()).values().any(|v| v.at.elapsed() < TOKEN_LIFE)
            || self.batches.lock().unwrap_or_else(|x| x.into_inner()).values().any(|v| v.at.elapsed() < TOKEN_LIFE)
    }

    /// One request for a whole list of files. Each must be one of `known` (the lists the backend itself made)
    /// and pass the same checks as a single file; one token covers the list.
    pub fn preview_batch(&self, raw: &[String], known: &std::collections::HashSet<PathBuf>, env: &Env, tree: &dyn Tree) -> Result<BatchPreview, String> {
        if raw.is_empty() {
            return refuse("Tick at least one file first.");
        }
        if raw.len() > MAX_BATCH {
            return refuse("That is more files than Lunaris moves at once (200).");
        }
        let mut seen = std::collections::HashSet::new();
        let mut files = Vec::new();
        let mut paths = Vec::new();
        for r in raw {
            let p = PathBuf::from(r);
            if !seen.insert(p.clone()) {
                return refuse("The same file was ticked twice.");
            }
            if !known.contains(&p) {
                return refuse("One of those files is not in the lists, so Lunaris will not move it.");
            }
            let e = check(r, env, tree)?;
            let shared = links_of(&p) > 1;
            files.push(BatchFile { path: crate::paths::tilde(&p, &env.home), size: e.size, frees: if shared { 0 } else { e.size }, shared });
            paths.push(p);
        }
        let mut g = self.batches.lock().unwrap_or_else(|x| x.into_inner());
        g.retain(|_, v| v.at.elapsed() < TOKEN_LIFE);
        if g.len() >= MAX_PENDING {
            return refuse("Too many pending requests. Try again in a moment.");
        }
        let Some(t) = token() else {
            return refuse("Lunaris could not make a safe request code, so it will not move anything.");
        };
        g.insert(t.clone(), PendingBatch { paths, at: Instant::now() });
        let total_bytes = files.iter().map(|f| f.frees).sum();
        Ok(BatchPreview { token: t, files, total_bytes })
    }

    /// Drops a waiting request (the dialog was closed), so nothing stays pinned. Unknown tokens are fine.
    pub fn cancel(&self, tok: &str) {
        self.pending.lock().unwrap_or_else(|x| x.into_inner()).remove(tok);
        self.batches.lock().unwrap_or_else(|x| x.into_inner()).remove(tok);
    }

    /// Takes the token (good once) and moves every stored file through the same checks as a single one.
    pub fn confirm_batch(&self, tok: &str, env: &Env, tree: &dyn Tree, trasher: &dyn Trasher, paths: &Paths, now: i64) -> Result<BatchDone, String> {
        let pending = self.batches.lock().unwrap_or_else(|x| x.into_inner()).remove(tok);
        let Some(b) = pending.filter(|p| p.at.elapsed() < TOKEN_LIFE) else {
            return refuse("That request has expired. Choose the files again.");
        };
        let mut done = BatchDone { moved: 0, freed_bytes: 0, shared: vec![], failed: vec![], note: None };
        for p in &b.paths {
            let links = links_of(p);
            match move_checked(p, env, tree, trasher, paths, now) {
                Ok(d) => {
                    done.moved += 1;
                    if links > 1 {
                        done.shared.push(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                    } else {
                        done.freed_bytes += d.size;
                    }
                    if d.note.is_some() {
                        done.note = d.note;
                    }
                }
                Err(why) => done.failed.push(BatchFailed { path: crate::paths::tilde(p, &env.home), why }),
            }
        }
        Ok(done)
    }

    pub fn preview(&self, raw: &str, env: &Env, tree: &dyn Tree) -> Result<Preview, String> {
        let e = check(raw, env, tree)?;
        let mut g = self.pending.lock().unwrap_or_else(|x| x.into_inner());
        g.retain(|_, v| v.at.elapsed() < TOKEN_LIFE);
        if g.len() >= MAX_PENDING {
            return refuse("Too many pending requests. Try again in a moment.");
        }
        let Some(t) = token() else {
            return refuse("Lunaris could not make a safe request code, so it will not move anything.");
        };
        g.insert(t.clone(), Pending { path: e.path.clone(), at: Instant::now() });
        Ok(Preview { token: t, path: e.path.to_string_lossy().into_owned(), size: e.size, files: e.files })
    }

    /// Takes the token (it is good once, even if this then fails), checks the
    /// stored path again, moves it to the trash, updates the map, logs it.
    pub fn confirm(&self, tok: &str, env: &Env, tree: &dyn Tree, trasher: &dyn Trasher, paths: &Paths, now: i64) -> Result<Done, String> {
        let pending = self.pending.lock().unwrap_or_else(|x| x.into_inner()).remove(tok);
        let Some(p) = pending.filter(|p| p.at.elapsed() < TOKEN_LIFE) else {
            return refuse("That request has expired. Choose the item again.");
        };
        move_checked(&p.path, env, tree, trasher, paths, now)
    }
}

/// The single place that moves one checked item to the trash: checks everything again against the
/// tree, looks at the real file system, moves it, updates the map and writes the action log.
/// Both the Storage page's confirm and the duplicate finder's confirm end here.
pub fn move_checked(path: &Path, env: &Env, tree: &dyn Tree, trasher: &dyn Trasher, paths: &Paths, now: i64) -> Result<Done, String> {
    let target = path.to_string_lossy().into_owned();
    let log = |ok: bool, message: String| actionlog::append(paths, &ActionEntry { time: now, action: "trash".into(), target: target.clone(), freed_bytes: 0, ok, message });
    let refused = |m: String| {
        let logged = log(false, m.clone());
        Err(if logged.is_err() { format!("{m} The action log could not be written.") } else { m })
    };
    let e = match check(&path.to_string_lossy(), env, tree) {
        Ok(e) if e.path == path => e,
        Ok(_) => return refused("That item is no longer the one that was shown. Choose it again.".into()),
        Err(m) => return refused(m),
    };
    let real = match trasher.resolve(path, e.kind, env) {
        Ok(r) => r,
        Err(m) => return refused(m),
    };
    // A symlink is trashed as the link itself; never look through it.
    let kind_note = if e.kind == NodeKind::Symlink { " (a link)" } else { "" };
    let result = trasher.trash(&real);
    let (ok, message) = match &result {
        Ok(()) if e.size > 0 => (true, format!("Moved to the trash{kind_note}. {}", actionlog::moved_text(e.size))),
        Ok(()) => (true, format!("Moved to the trash{kind_note}")),
        Err(m) => (false, m.clone()),
    };
    let logged = log(ok, message);
    if let Err(m) = result {
        return Err(if logged.is_err() { format!("{m} The action log could not be written.") } else { m });
    }
    tree.forget(path);
    let note = logged.is_err().then(|| "The item was moved, but the action log could not be written.".to_string());
    Ok(Done { path: target.clone(), size: e.size, note })
}

/// The freedesktop trash through the `trash` crate.
pub struct RealTrasher;

fn data_home() -> Option<PathBuf> {
    match std::env::var_os("XDG_DATA_HOME") {
        Some(v) if !v.is_empty() && Path::new(&v).is_absolute() => Some(PathBuf::from(v)),
        _ => std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")),
    }
}

/// The mount point holding `path`: the longest mount that is a prefix of it.
pub fn mount_of(path: &Path, mounts: &[PathBuf]) -> Option<PathBuf> {
    mounts.iter().filter(|m| path.starts_with(m)).max_by_key(|m| m.components().count()).cloned()
}

/// True when moving `path` into the trash is a plain rename: same device and
/// the same mount (a bind mount shares the device id). Anything else would
/// make the trash library copy and then remove, which Lunaris does not want.
fn same_volume_as_trash(path: &Path, trash_base: &Path, mounts: &[PathBuf]) -> Result<bool, String> {
    use std::os::unix::fs::MetadataExt;
    let mut dir = trash_base.to_path_buf();
    while !dir.exists() {
        if !dir.pop() {
            return Err("Lunaris could not find your trash folder.".into());
        }
    }
    let dir = std::fs::canonicalize(&dir).map_err(|_| "Lunaris could not find your trash folder.".to_string())?;
    let a = std::fs::symlink_metadata(path).map_err(|_| "That item is no longer there.".to_string())?.dev();
    let b = std::fs::metadata(&dir).map_err(|e| e.to_string())?.dev();
    // The item's parent is canonical already; a link itself has no mount.
    let item_dir = path.parent().unwrap_or(path);
    Ok(a == b && mount_of(item_dir, mounts) == mount_of(&dir, mounts))
}

fn kind_matches(m: &std::fs::Metadata, kind: NodeKind) -> bool {
    let t = m.file_type();
    match kind {
        NodeKind::Dir => t.is_dir(),
        NodeKind::Symlink => t.is_symlink(),
        NodeKind::File => t.is_file(),
        NodeKind::Other => !t.is_dir() && !t.is_symlink() && !t.is_file(),
    }
}

/// The real-file-system checks done right before the move: no parent folder
/// was swapped for a link since the scan, the canonical place is still inside
/// home and still allowed, and the item is still the kind that was scanned.
pub fn resolve_real(path: &Path, kind: NodeKind, env: &Env) -> Result<PathBuf, String> {
    let gone = || "That item is no longer where the scan saw it. Scan again.".to_string();
    let (parent, name) = (path.parent().ok_or_else(gone)?, path.file_name().ok_or_else(gone)?);
    let canon_home = std::fs::canonicalize(&env.home).map_err(|_| gone())?;
    let canon_parent = std::fs::canonicalize(parent).map_err(|_| gone())?;
    let expected = canon_home.join(parent.strip_prefix(&env.home).map_err(|_| gone())?);
    if canon_parent != expected {
        return refuse("A folder on the way to that item has changed (it is now a link), so Lunaris will not move it. Scan again.");
    }
    let target = canon_parent.join(name);
    if target == canon_home || !target.starts_with(&canon_home) {
        return refuse("That item is outside your home folder, so Lunaris will not move it.");
    }
    // The target is canonical, so compare it with the canonical forms of the
    // protected folders and mounts as well (the home folder may itself be a link).
    let canonical = |list: &[PathBuf]| -> Vec<PathBuf> {
        list.iter().cloned().chain(list.iter().filter_map(|p| std::fs::canonicalize(p).ok())).collect()
    };
    let trashes = env.trashes();
    if is_in_trash(&target, &trashes) || is_in_trash(path, &trashes) {
        return refuse(ALREADY);
    }
    if holds_trash(&target, &trashes) {
        return refuse(HOLDS_TRASH);
    }
    let protected = canonical(&env.protected);
    let mounts = canonical(&env.mounts);
    if is_protected(&target, &protected) || is_protected(path, &protected) {
        return refuse("This folder is protected, so Lunaris will not move it.");
    }
    if contains_protected(&target, &protected) {
        return refuse("This folder contains a protected folder, so Lunaris will not move it.");
    }
    if mounts.iter().any(|m| m == &target || m.starts_with(&target)) {
        return refuse("That is a separate drive, or holds one, so Lunaris will not move it.");
    }
    let m = std::fs::symlink_metadata(&target).map_err(|_| gone())?;
    if !kind_matches(&m, kind) {
        return refuse("That item has changed since the scan (it is a different kind of thing now). Scan again.");
    }
    // The folder as it is now, not as the scan saw it: a model may have been downloaded since.
    match models_in(&target) {
        Models::None => {}
        Models::Some => return refuse(if m.is_dir() { HOLDS_MODELS } else { IS_MODEL }),
        Models::CannotTell => return refuse(CANNOT_TELL),
    }
    // What remains: a window of microseconds between this last look and the
    // move itself, in which a parent folder could still be swapped for a link.
    // The trash library only moves by path (there is no descriptor-based move),
    // so it cannot be closed; the checks above make it as small as they can.
    Ok(target)
}

/// A trash that is not there yet is made for its owner alone, as file managers do: the library goes by the system's
/// default, which on some systems lets a group write (and Lunaris does not empty a trash that others can change). What
/// is there already stays as it is, and if this does not work the library makes it.
fn make_private(trash: &Path) {
    use std::os::unix::fs::DirBuilderExt;
    for d in [trash.to_path_buf(), trash.join("files"), trash.join("info")] {
        let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(d);
    }
}

impl Trasher for RealTrasher {
    fn resolve(&self, path: &Path, kind: NodeKind, env: &Env) -> Result<PathBuf, String> {
        resolve_real(path, kind, env)
    }

    fn trash(&self, path: &Path) -> Result<(), String> {
        let base = data_home().ok_or("Lunaris could not find your trash folder.")?.join("Trash");
        let text = std::fs::read("/proc/mounts").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let mounts: Vec<PathBuf> = parse_mounts(&text).into_iter().map(|m| m.point).collect();
        if !same_volume_as_trash(path, &base, &mounts)? {
            return Err("That item is on a different volume than your trash, so Lunaris cannot move it safely. Nothing was changed.".into());
        }
        make_private(&base);
        trash::delete(path).map_err(|e| format!("Could not move it to the trash: {e}. Nothing was changed."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const HOME: &str = "/h/u";

    fn entry(path: &str, f: impl FnOnce(&mut Entry)) -> Entry {
        let mut e = Entry {
            name: "x".into(),
            path: PathBuf::from(path),
            kind: NodeKind::Dir,
            size: 4096,
            files: 3,
            mtime_s: 0,
            protected: false,
            holds_protected: false,
            models: false,
            unreadable: false,
            snapshot_stub: false,
            bucket_count: 0,
            view_only: false,
        };
        f(&mut e);
        e
    }

    #[test]
    fn a_new_trash_is_its_owners_alone_and_one_that_is_there_stays_as_it_is() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let trash = d.path().join("share/Trash");
        make_private(&trash);
        assert_eq!([trash.clone(), trash.join("files"), trash.join("info")].map(|p| mode(&p)), [0o700; 3]);
        std::fs::set_permissions(trash.join("files"), std::fs::Permissions::from_mode(0o750)).unwrap();
        std::fs::write(trash.join("files/a"), "a").unwrap();
        make_private(&trash);
        assert!(mode(&trash.join("files")) == 0o750 && trash.join("files/a").exists());
    }

    #[derive(Default)]
    struct FakeTree {
        entries: RefCell<Vec<Entry>>,
        forgotten: RefCell<Vec<PathBuf>>,
    }
    impl FakeTree {
        fn with(es: Vec<Entry>) -> FakeTree {
            FakeTree { entries: RefCell::new(es), forgotten: RefCell::default() }
        }
    }
    impl Tree for FakeTree {
        fn lookup(&self, p: &Path) -> Option<Entry> {
            self.entries.borrow().iter().find(|e| e.path == p).cloned()
        }
        fn forget(&self, p: &Path) {
            self.forgotten.borrow_mut().push(p.to_path_buf());
            self.entries.borrow_mut().retain(|e| e.path != p);
        }
    }

    struct FakeTrasher {
        calls: RefCell<Vec<PathBuf>>,
        fail: bool,
    }
    impl Trasher for FakeTrasher {
        fn resolve(&self, p: &Path, _: NodeKind, _: &Env) -> Result<PathBuf, String> {
            Ok(p.to_path_buf())
        }
        fn trash(&self, p: &Path) -> Result<(), String> {
            self.calls.borrow_mut().push(p.to_path_buf());
            if self.fail { Err("no trash here".into()) } else { Ok(()) }
        }
    }
    fn trasher(fail: bool) -> FakeTrasher {
        FakeTrasher { calls: RefCell::default(), fail }
    }

    fn env() -> Env {
        Env::new(
            PathBuf::from(HOME),
            vec![PathBuf::from("/h/u/.cache/huggingface")],
            "/dev/a / btrfs rw 0 0\n/dev/b /h/u/Games ext4 rw 0 0\nproc /proc proc rw 0 0\n",
        )
    }

    fn tree() -> FakeTree {
        FakeTree::with(vec![
            entry("/h/u/Videos", |_| {}),
            entry("/h/u/.cache", |e| e.holds_protected = true),
            entry("/h/u/.cache/huggingface", |e| e.protected = true),
            entry("/h/u/.cache/huggingface/m", |e| e.protected = true),
            entry("/h/u/Games", |_| {}),
            entry("/h/u/View", |e| e.view_only = true),
            entry("/h/u/Stub", |e| e.snapshot_stub = true),
            entry("/h/u/link", |e| e.kind = NodeKind::Symlink),
        ])
    }

    fn why(raw: &str) -> String {
        check(raw, &env(), &tree()).unwrap_err()
    }

    #[test]
    fn open_in_file_manager_only_opens_folders_from_the_scan() {
        let (e, t) = (env(), tree());
        assert_eq!(folder_to_open_with("/h/u/Videos", &e, &t, &|_| true).unwrap(), PathBuf::from("/h/u/Videos"));
        assert_eq!(folder_to_open_with("/h/u", &e, &t, &|_| true).unwrap(), PathBuf::from("/h/u"));
        let f = FakeTree::with(vec![entry("/h/u/a.txt", |e| e.kind = NodeKind::File)]);
        assert_eq!(folder_to_open_with("/h/u/a.txt", &e, &f, &|_| true).unwrap(), PathBuf::from("/h/u"));
        assert!(folder_to_open_with("/etc", &e, &t, &|_| true).is_err());
        // A mounted drive's own folder opens; other mount points and non-folders do not.
        let mut m = Env { home: e.home.clone(), protected: e.protected.clone(), mounts: vec![] };
        m.mounts = vec![PathBuf::from("/run/media/u/DATA"), PathBuf::from("/boot"), PathBuf::from("/mnt/x")];
        assert_eq!(folder_to_open_with("/run/media/u/DATA", &m, &t, &|_| true).unwrap(), PathBuf::from("/run/media/u/DATA"));
        assert_eq!(folder_to_open_with("/mnt/x", &m, &t, &|_| true).unwrap(), PathBuf::from("/mnt/x"));
        assert!(folder_to_open_with("/boot", &m, &t, &|_| true).is_err());
        assert!(folder_to_open_with("/run/media/u/OTHER", &m, &t, &|_| true).is_err());
        assert!(folder_to_open_with("/run/media/u/DATA", &m, &t, &|_| false).is_err());
        assert!(folder_to_open_with("", &e, &t, &|_| true).is_err());
        assert!(folder_to_open_with("/h/u/../../etc", &e, &t, &|_| true).is_err());
        assert!(folder_to_open_with("rel", &e, &t, &|_| true).is_err());
    }

    #[test]
    fn accepts_a_plain_folder_in_the_scan() {
        let e = check("/h/u/Videos", &env(), &tree()).unwrap();
        assert_eq!(e.size, 4096);
    }

    #[test]
    fn trash_refuses_empty_path_and_the_smaller_items_row() {
        assert_eq!(why(""), "Pick one folder or file first.");
        let t = FakeTree::with(vec![entry("", |e| e.bucket_count = 5)]);
        assert!(check("", &env(), &t).is_err());
        let t = FakeTree::with(vec![entry("/h/u/Videos", |e| e.bucket_count = 5)]);
        assert!(check("/h/u/Videos", &env(), &t).is_err());
    }

    #[test]
    fn trash_refuses_relative_and_dotdot_paths() {
        assert!(why("Videos").contains("full path"));
        assert!(why("h/u/Videos").contains("full path"));
        assert!(why("/h/u/Videos/../.cache/huggingface").contains("plain form"));
        assert!(why("/h/u/./Videos").contains("plain form"));
        assert!(why("/h/u/Videos/..").contains("plain form"));
        assert!(why("/h/u//Videos").contains("plain form"));
        assert!(why("/h/u/Videos/").contains("plain form"));
    }

    #[test]
    fn trash_refuses_protected() {
        assert!(why("/h/u/.cache/huggingface").contains("protected"));
        assert!(why("/h/u/.cache/huggingface/m").contains("protected"));
        // Even if the tree forgot to flag it.
        let t = FakeTree::with(vec![entry("/h/u/.cache/huggingface/x", |_| {})]);
        assert!(check("/h/u/.cache/huggingface/x", &env(), &t).is_err());
    }

    #[test]
    fn trash_refuses_what_is_already_in_a_trash_and_the_trash_itself() {
        let already = "This is already in the trash.";
        let all = ["/h/u/.local/share/Trash", "/h/u/.local/share/Trash/files/a", "/h/u/.local/share", "/h/u/Games/.Trash-1000/files/b", "/h/u/Games/.Trash/1000/files/c", "/h/u/Videos/.Trash-1000/d"];
        let t = FakeTree::with(all.iter().map(|p| entry(p, |_| {})).collect());
        for p in [all[0], all[1], all[3], all[4], all[5]] {
            assert_eq!(check(p, &env(), &t).unwrap_err(), already, "{p}");
        }
        assert_eq!(check(all[2], &env(), &t).unwrap_err(), "This folder holds the trash, so Lunaris will not move it.");
    }

    #[test]
    fn the_last_look_at_the_real_files_refuses_the_trash_too() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("real/u/.local/share/Trash/files")).unwrap();
        std::fs::write(root.join("real/u/.local/share/Trash/files/a"), b"x").unwrap();
        std::os::unix::fs::symlink(root.join("real"), root.join("homes")).unwrap();
        for home in [root.join("real/u"), root.join("homes/u")] {
            let env = Env { home: home.clone(), protected: vec![], mounts: vec![] };
            assert_eq!(resolve_real(&home.join(".local/share/Trash/files/a"), NodeKind::File, &env).unwrap_err(), "This is already in the trash.");
        }
    }

    #[test]
    fn a_model_file_and_a_folder_that_holds_one_are_refused_from_the_scan() {
        let t = FakeTree::with(vec![entry("/h/u/Videos", |e| e.models = true), entry("/h/u/Videos/m.gguf", |e| { e.models = true; e.kind = NodeKind::File; })]);
        assert_eq!(check("/h/u/Videos", &env(), &t).unwrap_err(), "This folder holds AI model files, so Lunaris will not move it.");
        assert_eq!(check("/h/u/Videos/m.gguf", &env(), &t).unwrap_err(), "This is an AI model file, so Lunaris will not move it.");
    }

    #[test]
    fn the_last_look_finds_models_the_scan_never_saw() {
        use crate::scan::models::{testing::model, MODEL_MIN};
        use std::os::unix::fs::PermissionsExt;
        let (_d, _root, env) = real_setup();
        let home = &env.home;
        std::fs::create_dir_all(home.join("work/deep/er")).unwrap();
        std::fs::create_dir_all(home.join("shut/in")).unwrap();
        assert!(resolve_real(&home.join("work"), NodeKind::Dir, &env).is_ok());
        // Downloaded after the scan, so the map knows nothing of it.
        let m = model(&home.join("work/deep/er/new.safetensors"), MODEL_MIN);
        assert_eq!(resolve_real(&home.join("work"), NodeKind::Dir, &env).unwrap_err(), "This folder holds AI model files, so Lunaris will not move it.");
        assert_eq!(resolve_real(&m, NodeKind::File, &env).unwrap_err(), "This is an AI model file, so Lunaris will not move it.");
        let small = model(&home.join("work/small.safetensors"), MODEL_MIN - 1);
        assert!(resolve_real(&small, NodeKind::File, &env).is_ok());
        std::fs::set_permissions(home.join("shut/in"), std::fs::Permissions::from_mode(0o000)).unwrap();
        let shut = resolve_real(&home.join("shut"), NodeKind::Dir, &env);
        std::fs::set_permissions(home.join("shut/in"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(shut.unwrap_err().contains("cannot tell"));
    }

    #[test]
    fn trash_refuses_a_folder_holding_a_protected_folder() {
        assert_eq!(why("/h/u/.cache"), "This folder contains a protected folder, so Lunaris will not move it.");
        // Same when the tree entry lacks the flag.
        let t = FakeTree::with(vec![entry("/h/u/.cache", |_| {})]);
        assert!(check("/h/u/.cache", &env(), &t).unwrap_err().contains("contains a protected folder"));
    }

    #[test]
    fn trash_refuses_outside_home_and_home_itself() {
        assert!(why("/h/u").contains("whole home folder"));
        assert!(why("/h/u/").contains("plain form"));
        assert!(why("/etc/passwd").contains("outside your home folder"));
        assert!(why("/h/user2/x").contains("outside your home folder"));
        assert!(why("/h").contains("outside your home folder"));
        assert!(why("/").contains("outside your home folder"));
    }

    #[test]
    fn trash_refuses_view_only_stubs_mount_points_and_unscanned_paths() {
        assert!(why("/h/u/View").contains("view-only"));
        assert!(why("/h/u/Stub").contains("Snapshots"));
        assert!(why("/h/u/Games").contains("separate drive"));
        assert!(why("/h/u/Nope").contains("not in the current scan"));
        let e2 = Env::new(PathBuf::from(HOME), vec![], "/dev/b /h/u/Games/disk ext4 rw 0 0\n");
        let t = FakeTree::with(vec![entry("/h/u/Games", |_| {})]);
        assert!(check("/h/u/Games", &e2, &t).unwrap_err().contains("contains a separate drive"));
    }

    #[test]
    fn trash_confirm_runs_the_checks_again_on_the_stored_path() {
        let tc = Trashcan::default();
        let t = tree();
        let p = tc.preview("/h/u/Videos", &env(), &t).unwrap();
        // The folder became protected between preview and confirm.
        let mut e2 = env();
        e2.protected.push(PathBuf::from("/h/u/Videos"));
        let tr = trasher(false);
        let dir = tempfile::tempdir().unwrap();
        let r = tc.confirm(&p.token, &e2, &t, &tr, &Paths::under(dir.path()), 5);
        assert!(r.unwrap_err().contains("protected"));
        assert!(tr.calls.borrow().is_empty());
        // And it vanished from the scan.
        let p = tc.preview("/h/u/Videos", &env(), &t).unwrap();
        t.entries.borrow_mut().clear();
        assert!(tc.confirm(&p.token, &env(), &t, &tr, &Paths::under(dir.path()), 5).unwrap_err().contains("not in the current scan"));
        assert!(tr.calls.borrow().is_empty());
    }

    fn big_tree(n: usize) -> (FakeTree, Vec<String>, std::collections::HashSet<PathBuf>) {
        let names: Vec<String> = (0..n).map(|i| format!("/h/u/Videos/f{i}")).collect();
        let t = FakeTree::with(names.iter().map(|p| entry(p, |e| e.kind = NodeKind::File)).collect());
        let known = names.iter().map(PathBuf::from).collect();
        (t, names, known)
    }

    #[test]
    fn a_batch_of_17_200_and_201_files_uses_one_token() {
        for (n, ok) in [(17usize, true), (200, true), (201, false)] {
            let tc = Trashcan::default();
            let (t, names, known) = big_tree(n);
            let r = tc.preview_batch(&names, &known, &env(), &t);
            assert_eq!(r.is_ok(), ok, "{n} files");
            if let Ok(pv) = r {
                assert_eq!(pv.files.len(), n);
                let tr = trasher(false);
                let dir = tempfile::tempdir().unwrap();
                let d = tc.confirm_batch(&pv.token, &env(), &t, &tr, &Paths::under(dir.path()), 5).unwrap();
                assert_eq!((d.moved as usize, d.failed.len(), tr.calls.borrow().len()), (n, 0, n));
                assert!(tc.confirm_batch(&pv.token, &env(), &t, &tr, &Paths::under(dir.path()), 5).is_err(), "single use");
            }
        }
    }

    #[test]
    fn a_batch_only_takes_files_from_the_lists_and_every_one_is_checked() {
        let tc = Trashcan::default();
        let (t, mut names, known) = big_tree(3);
        let mut other = known.clone();
        other.remove(Path::new("/h/u/Videos/f1"));
        assert!(tc.preview_batch(&names, &other, &env(), &t).unwrap_err().contains("not in the lists"));
        names.push("/h/u/Videos/f0".into());
        assert!(tc.preview_batch(&names, &known, &env(), &t).unwrap_err().contains("twice"));
        let mut e2 = env();
        e2.protected.push(PathBuf::from("/h/u/Videos"));
        assert!(tc.preview_batch(&names[..3], &known, &e2, &t).unwrap_err().contains("protected"));
        assert!(tc.preview_batch(&[], &known, &env(), &t).is_err());
        // Checked again at confirm: one became protected, the others still move.
        let pv = tc.preview_batch(&names[..3], &known, &env(), &t).unwrap();
        t.entries.borrow_mut().retain(|e| e.path != Path::new("/h/u/Videos/f1"));
        let tr = trasher(false);
        let dir = tempfile::tempdir().unwrap();
        let d = tc.confirm_batch(&pv.token, &env(), &t, &tr, &Paths::under(dir.path()), 5).unwrap();
        assert_eq!((d.moved, d.failed.len()), (2, 1));
        assert!(d.failed[0].path.starts_with("~/"), "no home path in the answer");
    }

    #[test]
    fn cancelling_a_batch_drops_the_token_so_a_retry_works_at_once() {
        let tc = Trashcan::default();
        let (t, names, known) = big_tree(5);
        let mut tokens = vec![];
        for _ in 0..MAX_PENDING {
            tokens.push(tc.preview_batch(&names, &known, &env(), &t).unwrap().token);
        }
        assert!(tc.preview_batch(&names, &known, &env(), &t).unwrap_err().contains("Too many"));
        assert!(tc.has_live_token());
        for k in &tokens {
            tc.cancel(k);
        }
        assert!(!tc.has_live_token(), "nothing stays pinned");
        let pv = tc.preview_batch(&names, &known, &env(), &t).unwrap();
        let tr = trasher(false);
        let dir = tempfile::tempdir().unwrap();
        assert!(tc.confirm_batch(&tokens[0], &env(), &t, &tr, &Paths::under(dir.path()), 5).is_err(), "a cancelled token is dead");
        assert_eq!(tc.confirm_batch(&pv.token, &env(), &t, &tr, &Paths::under(dir.path()), 5).unwrap().moved, 5);
    }

    #[test]
    fn a_batch_file_with_another_name_frees_nothing() {
        let (dir, root, env) = real_setup();
        let a = root.join("home/a.bin");
        let b = root.join("home/b.bin");
        std::fs::write(&a, vec![1u8; 100]).unwrap();
        std::fs::write(&b, vec![2u8; 100]).unwrap();
        std::fs::hard_link(&a, root.join("outside/elsewhere")).unwrap();
        let t = FakeTree::with(vec![entry(&a.to_string_lossy(), |e| { e.kind = NodeKind::File; e.size = 100 }), entry(&b.to_string_lossy(), |e| { e.kind = NodeKind::File; e.size = 100 })]);
        let known = [a.clone(), b.clone()].into_iter().collect();
        let tc = Trashcan::default();
        let pv = tc.preview_batch(&[a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned()], &known, &env, &t).unwrap();
        assert_eq!((pv.files[0].shared, pv.files[0].frees, pv.files[1].frees, pv.total_bytes), (true, 0, 100, 100));
        let d = tc.confirm_batch(&pv.token, &env, &t, &trasher(false), &Paths::under(dir.path()), 5).unwrap();
        assert_eq!((d.moved, d.freed_bytes, d.shared.as_slice()), (2, 100, &["a.bin".to_string()][..]));
    }

    #[test]
    fn token_single_use_unknown_and_expired() {
        let tc = Trashcan::default();
        let t = tree();
        let tr = trasher(false);
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path());
        let p = tc.preview("/h/u/Videos", &env(), &t).unwrap();
        assert_eq!(p.size, 4096);
        assert_eq!(p.files, 3);
        assert_eq!(p.path, "/h/u/Videos");
        assert!(tc.confirm("nope", &env(), &t, &tr, &paths, 5).unwrap_err().contains("expired"));
        let done = tc.confirm(&p.token, &env(), &t, &tr, &paths, 5).unwrap();
        assert_eq!(done.size, 4096);
        assert_eq!(*tr.calls.borrow(), vec![PathBuf::from("/h/u/Videos")]);
        assert_eq!(*t.forgotten.borrow(), vec![PathBuf::from("/h/u/Videos")]);
        assert!(tc.confirm(&p.token, &env(), &t, &tr, &paths, 6).is_err(), "second use");
        assert_eq!(tr.calls.borrow().len(), 1);
        // Expired: age the stored token by hand.
        t.entries.borrow_mut().push(entry("/h/u/Videos", |_| {}));
        let p = tc.preview("/h/u/Videos", &env(), &t).unwrap();
        tc.pending.lock().unwrap().get_mut(&p.token).unwrap().at = Instant::now().checked_sub(Duration::from_secs(121)).unwrap();
        assert!(tc.confirm(&p.token, &env(), &t, &tr, &paths, 7).unwrap_err().contains("expired"));
        assert_eq!(tr.calls.borrow().len(), 1);
    }

    #[test]
    fn failure_is_reported_logged_and_changes_nothing_else() {
        let tc = Trashcan::default();
        let t = tree();
        let tr = trasher(true);
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path());
        let p = tc.preview("/h/u/Videos", &env(), &t).unwrap();
        assert_eq!(tc.confirm(&p.token, &env(), &t, &tr, &paths, 5).unwrap_err(), "no trash here");
        assert!(t.forgotten.borrow().is_empty(), "the map keeps the item");
        let text = std::fs::read_to_string(actionlog::log_path(&paths)).unwrap();
        let e: ActionEntry = serde_json::from_str(text.lines().next().unwrap()).unwrap();
        assert_eq!((e.ok, e.freed_bytes, e.target.as_str()), (false, 0, "/h/u/Videos"));
    }

    #[test]
    fn success_is_logged() {
        let tc = Trashcan::default();
        let t = tree();
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path());
        let p = tc.preview("/h/u/Videos", &env(), &t).unwrap();
        tc.confirm(&p.token, &env(), &t, &trasher(false), &paths, 1234).unwrap();
        let text = std::fs::read_to_string(actionlog::log_path(&paths)).unwrap();
        let e: ActionEntry = serde_json::from_str(text.lines().next().unwrap()).unwrap();
        assert_eq!((e.time, e.action.as_str(), e.ok, e.freed_bytes), (1234, "trash", true, 0), "nothing is free yet");
        assert_eq!(e.message, "Moved to the trash. 4.00 KB moved. No space is freed until the trash is emptied.");
    }

    #[test]
    fn a_symlink_is_trashed_as_the_link() {
        let tc = Trashcan::default();
        let t = tree();
        let tr = trasher(false);
        let dir = tempfile::tempdir().unwrap();
        let p = tc.preview("/h/u/link", &env(), &t).unwrap();
        tc.confirm(&p.token, &env(), &t, &tr, &Paths::under(dir.path()), 1).unwrap();
        assert_eq!(*tr.calls.borrow(), vec![PathBuf::from("/h/u/link")]);
    }

    /// Real trash, but only inside a temp HOME and temp XDG_DATA_HOME.
    #[test]
    fn trash_moves_temp_file_and_logs() {
        static ENV: Mutex<()> = Mutex::new(());
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let data = home.join(".local/share");
        std::fs::create_dir_all(&data).unwrap();
        let (old_h, old_x) = (std::env::var_os("HOME"), std::env::var_os("XDG_DATA_HOME"));
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_DATA_HOME", &data);

        let victim = home.join("victim.txt");
        std::fs::write(&victim, b"hello").unwrap();
        let outside = dir.path().join("keep");
        std::fs::write(&outside, b"stay").unwrap();
        let link = home.join("thelink");
        std::os::unix::fs::symlink(&outside, &link).unwrap();

        let tree = FakeTree::with(vec![entry(victim.to_str().unwrap(), |e| e.kind = NodeKind::File), entry(link.to_str().unwrap(), |e| e.kind = NodeKind::Symlink)]);
        let env = Env { home: home.clone(), protected: vec![], mounts: vec![] };
        let paths = Paths::under(&home);
        let tc = Trashcan::default();
        let p1 = tc.preview(victim.to_str().unwrap(), &env, &tree).unwrap();
        let p2 = tc.preview(link.to_str().unwrap(), &env, &tree).unwrap();
        let r1 = tc.confirm(&p1.token, &env, &tree, &RealTrasher, &paths, 99);
        let r2 = tc.confirm(&p2.token, &env, &tree, &RealTrasher, &paths, 100);

        match old_h {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        }
        match old_x {
            Some(v) => std::env::set_var("XDG_DATA_HOME", v),
            None => std::env::remove_var("XDG_DATA_HOME"),
        }
        r1.unwrap();
        r2.unwrap();
        assert!(!victim.exists());
        assert!(std::fs::symlink_metadata(&link).is_err(), "the link itself moved");
        assert_eq!(std::fs::read(&outside).unwrap(), b"stay", "the link's target was never touched");
        assert_eq!(std::fs::read(data.join("Trash/files/victim.txt")).unwrap(), b"hello");
        assert!(std::fs::symlink_metadata(data.join("Trash/files/thelink")).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(actionlog::log_path(&paths)).unwrap().lines().count(), 2);
    }

    // ---- fix round 1 ----

    fn real_setup() -> (tempfile::TempDir, PathBuf, Env) {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".cache/huggingface")).unwrap();
        std::fs::create_dir_all(root.join("outside")).unwrap();
        let env = Env { home: home.clone(), protected: vec![home.join(".cache/huggingface")], mounts: vec![] };
        (dir, root, env)
    }

    #[test]
    fn swapped_parent_symlink_is_refused_and_target_untouched() {
        let (_d, root, env) = real_setup();
        let home = &env.home;
        // A scanned folder "work" is later replaced by a link to an outside folder.
        std::fs::write(root.join("outside/secret"), b"x").unwrap();
        std::os::unix::fs::symlink(root.join("outside"), home.join("work")).unwrap();
        let r = resolve_real(&home.join("work/secret"), NodeKind::File, &env);
        assert!(r.unwrap_err().contains("changed"));
        // ... and to a protected folder.
        std::fs::write(home.join(".cache/huggingface/model"), b"m").unwrap();
        std::os::unix::fs::symlink(home.join(".cache/huggingface"), home.join("link2")).unwrap();
        assert!(resolve_real(&home.join("link2/model"), NodeKind::File, &env).is_err());
        // Through confirm with the real resolver and a fake mover: nothing is moved, it is logged.
        let tree = FakeTree::with(vec![entry(home.join("work/secret").to_str().unwrap(), |e| e.kind = NodeKind::File)]);
        struct Spy(RefCell<u32>);
        impl Trasher for Spy {
            fn resolve(&self, p: &Path, k: NodeKind, e: &Env) -> Result<PathBuf, String> {
                resolve_real(p, k, e)
            }
            fn trash(&self, _: &Path) -> Result<(), String> {
                *self.0.borrow_mut() += 1;
                Ok(())
            }
        }
        let spy = Spy(RefCell::new(0));
        let tc = Trashcan::default();
        let p = tc.preview(home.join("work/secret").to_str().unwrap(), &env, &tree).unwrap();
        let paths = Paths::under(home);
        assert!(tc.confirm(&p.token, &env, &tree, &spy, &paths, 1).is_err());
        assert_eq!(*spy.0.borrow(), 0);
        assert_eq!(std::fs::read(root.join("outside/secret")).unwrap(), b"x");
        let line = std::fs::read_to_string(actionlog::log_path(&paths)).unwrap();
        assert!(line.contains("\"ok\":false"));
    }

    #[test]
    fn protected_folders_hold_when_home_is_itself_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("real/u/.cache/huggingface")).unwrap();
        std::fs::create_dir_all(root.join("real/u/mnt")).unwrap();
        std::os::unix::fs::symlink(root.join("real"), root.join("homes")).unwrap();
        let home = root.join("homes/u"); // reached through a link
        let env = Env { home: home.clone(), protected: vec![home.join(".cache/huggingface")], mounts: vec![home.join("mnt")] };
        assert!(resolve_real(&home.join(".cache/huggingface"), NodeKind::Dir, &env).unwrap_err().contains("protected"));
        assert!(resolve_real(&home.join(".cache"), NodeKind::Dir, &env).unwrap_err().contains("contains a protected"));
        assert!(resolve_real(&home.join("mnt"), NodeKind::Dir, &env).unwrap_err().contains("separate drive"));
    }

    #[test]
    fn resolve_returns_canonical_path_and_checks_kind() {
        let (_d, _root, env) = real_setup();
        let home = &env.home;
        std::fs::create_dir(home.join("d")).unwrap();
        std::fs::write(home.join("d/f"), b"1").unwrap();
        assert_eq!(resolve_real(&home.join("d/f"), NodeKind::File, &env).unwrap(), home.join("d/f"));
        assert!(resolve_real(&home.join("d/f"), NodeKind::Dir, &env).unwrap_err().contains("different kind"));
        assert!(resolve_real(&home.join("d"), NodeKind::File, &env).is_err());
        std::os::unix::fs::symlink(home.join("d"), home.join("l")).unwrap();
        assert!(resolve_real(&home.join("l"), NodeKind::Dir, &env).is_err(), "a link is not a folder");
        assert!(resolve_real(&home.join("l"), NodeKind::Symlink, &env).is_ok());
        assert!(resolve_real(&home.join("d/gone"), NodeKind::File, &env).unwrap_err().contains("no longer"));
        assert!(resolve_real(&home.join(".cache"), NodeKind::Dir, &env).unwrap_err().contains("contains a protected"));
    }

    #[test]
    fn refused_rechecks_are_logged_but_unknown_tokens_are_not() {
        let tc = Trashcan::default();
        let t = tree();
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path());
        let p = tc.preview("/h/u/Videos", &env(), &t).unwrap();
        t.entries.borrow_mut().clear();
        assert!(tc.confirm(&p.token, &env(), &t, &trasher(false), &paths, 1).is_err());
        let text = std::fs::read_to_string(actionlog::log_path(&paths)).unwrap();
        assert!(text.contains("\"ok\":false") && text.contains("/h/u/Videos"));
        let _ = std::fs::remove_file(actionlog::log_path(&paths));
        assert!(tc.confirm("nope", &env(), &t, &trasher(false), &paths, 2).is_err());
        assert!(!actionlog::log_path(&paths).exists());
    }

    #[test]
    fn log_write_failure_after_a_move_is_said_out_loud() {
        let tc = Trashcan::default();
        let t = tree();
        let dir = tempfile::tempdir().unwrap();
        // state_dir is a file, so the log cannot be created.
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, b"").unwrap();
        let mut paths = Paths::under(dir.path());
        paths.state_dir = blocker.join("state");
        let p = tc.preview("/h/u/Videos", &env(), &t).unwrap();
        let done = tc.confirm(&p.token, &env(), &t, &trasher(false), &paths, 1).unwrap();
        assert!(done.note.unwrap().contains("action log could not be written"));
    }

    #[test]
    fn mount_of_picks_the_longest_prefix_and_bind_mounts_differ() {
        let m = vec![PathBuf::from("/"), PathBuf::from("/home"), PathBuf::from("/home/u/bind")];
        assert_eq!(mount_of(Path::new("/home/u/x"), &m), Some(PathBuf::from("/home")));
        assert_eq!(mount_of(Path::new("/home/u/bind/y"), &m), Some(PathBuf::from("/home/u/bind")));
        assert_eq!(mount_of(Path::new("/etc"), &m), Some(PathBuf::from("/")));
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("a/sub")).unwrap();
        std::fs::write(root.join("a/sub/f"), b"1").unwrap();
        std::fs::create_dir_all(root.join("trash")).unwrap();
        // Same device, same mount: fine. Pretend a bind mount at root/a: refused.
        assert!(same_volume_as_trash(&root.join("a/sub/f"), &root.join("trash/Trash"), std::slice::from_ref(&root)).unwrap());
        assert!(!same_volume_as_trash(&root.join("a/sub/f"), &root.join("trash/Trash"), &[root.clone(), root.join("a")]).unwrap());
    }

    #[test]
    fn open_in_file_manager_rechecks_the_real_file_system() {
        let d = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(d.path()).unwrap();
        std::fs::create_dir(root.join("real")).unwrap();
        std::fs::write(root.join("file"), b"x").unwrap();
        std::os::unix::fs::symlink(root.join("real"), root.join("link")).unwrap();
        let e = Env::new(root.clone(), vec![], "");
        let t = FakeTree::with(["real", "file", "link", "gone"].iter().map(|n| entry(root.join(n).to_str().unwrap(), |_| {})).collect());
        let open = |n: &str| folder_to_open(root.join(n).to_str().unwrap(), &e, &t).unwrap();
        assert_eq!(open("real"), root.join("real"));
        assert_eq!(open("file"), root, "scan said folder, disk says file: the parent is opened");
        assert_eq!(open("link"), root, "a link is never opened as a folder");
        assert_eq!(open("gone"), root);
    }

    #[test]
    fn a_non_utf8_name_is_refused_cleanly() {
        use std::os::unix::ffi::OsStrExt;
        let bad = PathBuf::from(std::ffi::OsStr::from_bytes(b"/h/u/bad\xff\xfename"));
        let t = FakeTree::with(vec![entry("/h/u/ok", |_| {}), Entry { path: bad.clone(), ..entry("/h/u/ok", |_| {}) }]);
        let lossy = bad.to_string_lossy().into_owned();
        assert!(lossy.contains('\u{fffd}'));
        let tc = Trashcan::default();
        assert!(tc.preview(&lossy, &env(), &t).unwrap_err().contains("not in the current scan"));
        assert!(tc.pending.lock().unwrap().is_empty());
        assert!(folder_to_open_with(&lossy, &env(), &t, &|_| true).is_err());
    }
}
