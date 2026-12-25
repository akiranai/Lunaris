//! The duplicate finder (version 4, Storage). The owner picks one folder in the system's own folder
//! dialog, opened from here: the window never supplies a path. Lunaris groups files by size, then by
//! the start of their content, then by the whole content, on one worker thread with progress and
//! Cancel. It never starts by itself. Removing extra copies goes through the same checks and the same
//! move-to-trash step as the Storage page (`trashcan::move_checked`), with a fresh look at the content
//! first and a hard guarantee that one copy of every group stays.

mod blocks;
mod find;
mod remove;
#[cfg(test)]
mod tests;

pub use find::{open_regular, Limits, MAX_FILES, MIN_SIZE};
pub use remove::{DupTree, RemoveDone, RemovePreview, Skipped};

use crate::paths::lossy_path;
pub use crate::paths::tilde;
use crate::scan::{is_in_trash, is_protected, OpenTimes, Trashes};
use find::{Found, Group, Progress};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// The system's folder dialog. The backend asks the owner itself, like the health report's save dialog.
pub trait FolderDialog {
    /// Shows the dialog and waits for the answer. `None` when it was cancelled.
    fn choose(&self) -> Option<PathBuf>;
}

/// The most groups handed to the window (the biggest wastes first).
pub const MAX_SHOWN: usize = 300;

pub const BUSY: &str = "A check is already running. Stop it or wait for it to finish.";
pub const NOT_INSIDE_HOME: &str = "Pick a folder inside your home folder.";
pub const PROTECTED: &str = "That folder is protected (it holds AI models), so Lunaris will not look through it.";
pub const IN_TRASH: &str = "That folder is in the trash, so Lunaris will not look through it.";
pub const NOT_A_FOLDER: &str = "Lunaris could not open that folder.";
pub const A_LINK: &str = "That is a link to a folder, not a folder. Pick the folder itself.";
pub const CAPPED: &str = "Lunaris stopped after 200,000 files. Pick a smaller folder to check the rest.";
pub const PAGE_CLOSED: &str = "The page was closed, so nothing was checked.";
pub const NOTHING: &str = "No identical files of 1 MB or more were found in that folder.";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Idle,
    Running,
    Done,
    Cancelled,
}

struct Inner {
    state: State,
    folder: PathBuf,
    /// What the findings came from, so a later check cannot be confused with this one.
    gen: u64,
    /// The findings by a stable number (largest waste first at the time they were made).
    groups: BTreeMap<usize, Group>,
    /// Which group holds a path: built once when a check finishes, kept in step by `forget_copy`.
    index: HashMap<PathBuf, usize>,
    capped: bool,
    unreadable: u64,
    pending: Option<remove::Pending>,
    /// Each check has its own counters and its own stop flag; an old worker can only touch its own.
    progress: Arc<Progress>,
    cancel: Arc<AtomicBool>,
}

pub struct DupeStore {
    inner: Mutex<Inner>,
    dialog_open: AtomicBool,
    /// How many times the path index was built (a test looks at it).
    index_builds: AtomicUsize,
}

impl Default for DupeStore {
    fn default() -> Self {
        DupeStore {
            inner: Mutex::new(Inner {
                state: State::Idle,
                folder: PathBuf::new(),
                gen: 0,
                groups: BTreeMap::new(),
                index: HashMap::new(),
                capped: false,
                unreadable: 0,
                pending: None,
                progress: Arc::new(Progress::default()),
                cancel: Arc::new(AtomicBool::new(false)),
            }),
            dialog_open: AtomicBool::new(false),
            index_builds: AtomicUsize::new(0),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// "idle", "running", "done" or "cancelled".
    pub state: &'static str,
    /// "looking", "start" or "whole" while running.
    pub phase: &'static str,
    pub folder: String,
    pub files_found: u64,
    pub files_checked: u64,
    pub bytes_hashed: u64,
    pub unreadable: u64,
    pub groups: u32,
    pub wasted_bytes: u64,
    /// `wasted_bytes` is the most it could be.
    pub at_most: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CopyView {
    pub name: String,
    pub folder: String,
    #[serde(serialize_with = "lossy_path")]
    pub path: PathBuf,
    pub mtime_s: i64,
    pub atime_s: i64,
    /// False where the drive does not note when files are opened: `atime_s` then says nothing.
    pub opened_known: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct GroupView {
    pub size: u64,
    pub wasted: u64,
    /// `wasted` is the most it could be: some of it is shared with something else, or that cannot be told.
    pub at_most: bool,
    pub copies: Vec<CopyView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Results {
    pub groups: Vec<GroupView>,
    pub total_groups: u32,
}

fn lock(m: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The folder the owner picked, made safe: a real folder (not a link), inside home, not protected.
/// Returns its path under `home` as the owner spells it.
pub fn validate_root(raw: &Path, home: &Path, protected: &[PathBuf]) -> Result<PathBuf, String> {
    if !raw.is_absolute() {
        return Err(NOT_A_FOLDER.into());
    }
    let md = std::fs::symlink_metadata(raw).map_err(|_| NOT_A_FOLDER.to_string())?;
    if md.file_type().is_symlink() {
        return Err(A_LINK.into());
    }
    if !md.is_dir() {
        return Err(NOT_A_FOLDER.into());
    }
    let canon = std::fs::canonicalize(raw).map_err(|_| NOT_A_FOLDER.to_string())?;
    let canon_home = std::fs::canonicalize(home).map_err(|_| NOT_INSIDE_HOME.to_string())?;
    if !canon.starts_with(&canon_home) {
        return Err(NOT_INSIDE_HOME.into());
    }
    let all: Vec<PathBuf> = protected.iter().cloned().chain(protected.iter().filter_map(|p| std::fs::canonicalize(p).ok())).collect();
    if is_protected(&canon, &all) || is_protected(raw, &all) || crate::scan::models::in_store(&canon) {
        return Err(PROTECTED.into());
    }
    // Back in the owner's own spelling of home (home may be reached through a link), so every path found
    // below compares equal to the home folder the other checks use.
    let rel = canon.strip_prefix(&canon_home).map_err(|_| NOT_INSIDE_HOME.to_string())?;
    Ok(home.join(rel))
}

/// This worker thread reads in the background: be last in line for the processor and the disk.
pub(crate) fn be_gentle() {
    // Best effort: a failure only means the thread keeps the normal priority.
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS, tid, 10);
        // ioprio_set(this thread, best-effort class, lowest level).
        libc::syscall(libc::SYS_ioprio_set, 1, 0, (2 << 13) | 7);
    }
}

impl DupeStore {
    fn state(&self) -> MutexGuard<'_, Inner> {
        lock(&self.inner)
    }

    pub fn running(&self) -> bool {
        self.state().state == State::Running
    }

    /// Opens the folder dialog (one at a time) and starts checking the folder chosen. A cancelled dialog
    /// changes nothing and is not an error. Never called by anything but the owner's click.
    pub fn pick_and_start(self: &Arc<Self>, dialog: &dyn FolderDialog, home: &Path, protected: Vec<PathBuf>, limits: Limits) -> Result<bool, String> {
        if self.running() {
            return Err(BUSY.into());
        }
        if self.dialog_open.swap(true, Ordering::SeqCst) {
            return Err("The folder window is already open.".into());
        }
        struct Open<'a>(&'a AtomicBool);
        impl Drop for Open<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let gen_before = self.state().gen;
        let chosen = {
            let _open = Open(&self.dialog_open);
            dialog.choose()
        };
        let Some(folder) = chosen else { return Ok(false) };
        // The page may have been left while the dialog was open: `clear` bumped the generation, and a check
        // started now would have no page, no progress and no Stop.
        if self.state().gen != gen_before {
            return Err(PAGE_CLOSED.into());
        }
        self.start(&folder, home, protected, limits)?;
        Ok(true)
    }

    /// Checks `folder` on a worker thread. The folder is validated again here, whoever asks.
    pub fn start(self: &Arc<Self>, folder: &Path, home: &Path, protected: Vec<PathBuf>, limits: Limits) -> Result<(), String> {
        let root = validate_root(folder, home, &protected)?;
        let trashes = Trashes::here(home);
        if is_in_trash(&root, &trashes) {
            return Err(IN_TRASH.into());
        }
        let (cancel, progress, gen) = {
            let mut g = self.state();
            if g.state == State::Running {
                return Err(BUSY.into());
            }
            g.state = State::Running;
            g.folder = root.clone();
            g.groups.clear();
            g.index.clear();
            g.capped = false;
            g.unreadable = 0;
            g.pending = None;
            g.gen += 1;
            g.cancel = Arc::new(AtomicBool::new(false));
            g.progress = Arc::new(Progress::default());
            (g.cancel.clone(), g.progress.clone(), g.gen)
        };
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("lunaris-dupes".into()).spawn(move || {
            be_gentle();
            let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| find::find(&root, &protected, &trashes, &limits, &cancel, &progress)));
            let mut g = me.state();
            if g.gen != gen {
                return;
            }
            match found {
                Ok(f) if !f.cancelled => {
                    me.install(&mut g, f);
                    g.state = State::Done;
                }
                _ => g.state = State::Cancelled,
            }
        });
        if spawned.is_err() {
            self.state().state = State::Idle;
            return Err("Lunaris could not start the check.".into());
        }
        Ok(())
    }

    /// Keeps the findings and builds the path index (the one place it is built).
    fn install(&self, g: &mut Inner, f: Found) {
        g.capped = f.capped;
        g.unreadable = f.unreadable;
        g.groups = f.groups.into_iter().enumerate().collect();
        g.index = g.groups.iter().flat_map(|(id, grp)| grp.copies.iter().map(move |c| (c.path.clone(), *id))).collect();
        self.index_builds.fetch_add(1, Ordering::Relaxed);
    }

    /// Stops a running check; its partial findings are thrown away.
    pub fn cancel(&self) {
        self.state().cancel.store(true, Ordering::SeqCst);
    }

    /// Cancels, forgets the findings and any waiting removal request (the page was left). The old worker keeps
    /// only its own counters, so a check started right after is not disturbed by it.
    pub fn clear(&self) {
        let mut g = self.state();
        let big = !g.groups.is_empty();
        g.cancel.store(true, Ordering::SeqCst);
        g.gen += 1;
        g.groups = BTreeMap::new();
        // A new map, not `clear()`: that would keep the table's memory.
        g.index = HashMap::new();
        g.capped = false;
        g.unreadable = 0;
        g.pending = None;
        g.folder = PathBuf::new();
        g.state = State::Idle;
        g.cancel = Arc::new(AtomicBool::new(false));
        g.progress = Arc::new(Progress::default());
        drop(g);
        if big {
            crate::memtrim::trim_later();
        }
    }

    /// The window has been hidden a while: cancels a running check and drops what it found. True when there
    /// was anything to drop.
    pub fn drop_everything(&self) -> bool {
        let had = {
            let g = self.state();
            g.state != State::Idle || !g.groups.is_empty()
        };
        if had {
            self.clear();
        }
        had
    }

    pub fn status(&self, home: &Path) -> Status {
        let g = self.state();
        let p = &g.progress;
        let (state, phase) = match g.state {
            State::Idle => ("idle", ""),
            State::Running => ("running", match p.phase.load(Ordering::Relaxed) {
                find::PHASE_WALK => "looking",
                find::PHASE_START => "start",
                _ => "whole",
            }),
            State::Done => ("done", ""),
            State::Cancelled => ("cancelled", ""),
        };
        let note = match g.state {
            State::Done if g.groups.is_empty() => Some(NOTHING.to_string()),
            State::Done if g.capped => Some(CAPPED.to_string()),
            State::Cancelled => Some("The check was stopped. Nothing was changed.".to_string()),
            _ => None,
        };
        let finished = g.state == State::Done;
        Status {
            state,
            phase,
            folder: if g.folder.as_os_str().is_empty() { String::new() } else { tilde(&g.folder, home) },
            files_found: p.found.load(Ordering::Relaxed),
            files_checked: p.checked.load(Ordering::Relaxed),
            bytes_hashed: p.bytes.load(Ordering::Relaxed),
            unreadable: if finished { g.unreadable } else { p.unreadable.load(Ordering::Relaxed) },
            groups: if finished { g.groups.len() as u32 } else { 0 },
            wasted_bytes: if finished { g.groups.values().map(Group::wasted).sum() } else { 0 },
            at_most: finished && g.groups.values().any(Group::at_most),
            note,
        }
    }

    pub fn results(&self, home: &Path) -> Results {
        self.results_with(home, &OpenTimes::here(home))
    }

    fn results_with(&self, home: &Path, opens: &OpenTimes) -> Results {
        let g = self.state();
        if g.state != State::Done {
            return Results { groups: vec![], total_groups: 0 };
        }
        let groups = g
            .groups
            .values()
            .take(MAX_SHOWN)
            .map(|grp| GroupView {
                size: grp.size,
                wasted: grp.wasted(),
                at_most: grp.at_most(),
                copies: grp
                    .copies
                    .iter()
                    .map(|c| CopyView {
                        name: c.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                        folder: c.path.parent().map(|p| tilde(p, home)).unwrap_or_default(),
                        path: c.path.clone(),
                        mtime_s: c.mtime_s,
                        atime_s: c.atime_s,
                        opened_known: opens.noted(&c.path),
                    })
                    .collect(),
            })
            .collect();
        Results { groups, total_groups: g.groups.len() as u32 }
    }

    /// The group number and the copy for a path of the current findings (one hash lookup).
    fn find_copy<'a>(g: &'a Inner, path: &Path) -> Option<(usize, &'a find::Copy)> {
        let id = *g.index.get(path)?;
        g.groups.get(&id)?.copies.iter().find(|c| c.path == path).map(|c| (id, c))
    }

    /// Forgets a copy that was moved to the trash; a group left with one copy is no longer a duplicate.
    fn forget_copy(&self, path: &Path) {
        let mut g = self.state();
        let Some(id) = g.index.remove(path) else { return };
        let Some(grp) = g.groups.get_mut(&id) else { return };
        grp.copies.retain(|c| c.path != path);
        if grp.copies.len() < 2 {
            if let Some(gone) = g.groups.remove(&id) {
                for c in gone.copies {
                    g.index.remove(&c.path);
                }
            }
        }
    }

    #[cfg(test)]
    fn wait_until_idle(&self) {
        let t = std::time::Instant::now();
        while self.running() {
            assert!(t.elapsed() < std::time::Duration::from_secs(20), "the check did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[cfg(test)]
    fn progress_handle(&self) -> Arc<Progress> {
        self.state().progress.clone()
    }

    /// Puts made-up findings in place as if a check had finished.
    #[cfg(test)]
    fn install_for_test(&self, f: Found) {
        let mut g = self.state();
        self.install(&mut g, f);
        g.state = State::Done;
    }
}
