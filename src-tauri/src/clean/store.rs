//! What a preview measured, kept in the backend until the owner confirms. The
//! window sends back only the token and its ticks; every path, argument and
//! package name that is acted on comes from here.

use super::{ItemPreview, Tier};
use std::collections::HashMap;
use std::path::PathBuf;
use crate::gate::{self, GateGuard, GateRefusal, PromptGate};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TOKEN_LIFE: Duration = Duration::from_secs(600);
const MAX_PENDING: usize = 4;

#[derive(Clone, Debug)]
pub(crate) enum Act {
    Contents { roots: Vec<PathBuf> },
    /// The tool, the trash folders it empties one after the other, and what was in them when the list was made.
    Trash { tool: super::trashtool::Tool, shown: Arc<super::contents::Contents> },
    PkgCache,
    /// Names as measured, with their installed sizes.
    Orphans { names: Vec<(String, u64)> },
    /// Unused Flatpak parts, as Flatpak listed them.
    FlatpakParts { parts: Vec<crate::flatparts::Part> },
    Journal,
    /// Game folders (shader cache, Proton data) in Steam libraries, each held to its own library folder.
    Games { folders: Vec<GameFolder> },
}

#[derive(Clone, Debug)]
pub(crate) struct GameFolder {
    pub appid: String,
    pub folder: PathBuf,
    /// The `shadercache` or `compatdata` folder the game's folder sits in: removal may not reach outside it.
    pub base: PathBuf,
    pub manifest: Option<PathBuf>,
    /// Goes to the trash (Proton data), not removed for good (shader cache).
    pub to_trash: bool,
    /// The row says the game is no longer installed: refused if it is installed in any library at confirm.
    pub expect_removed: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Stored {
    pub id: String,
    pub label: String,
    pub tier: Tier,
    pub disabled: Option<String>,
    pub busy: &'static [&'static str],
    pub act: Act,
    /// The packages of the row: when the newest one was installed.
    pub installed_last: Option<i64>,
}

impl Stored {
    pub fn new(it: &ItemPreview, busy: &'static [&'static str]) -> Stored {
        Stored { id: it.id.clone(), label: it.label.clone(), tier: it.tier, disabled: None, busy, act: Act::Journal, installed_last: None }
    }
}

/// The places a clean-up looks at the machine itself, replaceable in tests.
#[derive(Clone)]
pub(crate) struct Hooks {
    pub proc_root: PathBuf,
    /// The top of the file system for what is read about Flatpak (its running apps, its locks, other accounts).
    pub root: PathBuf,
    pub trash: fn(&std::path::Path) -> Result<(), String>,
    pub scan_budget: Duration,
    /// Where the package records are, and which programs are running.
    pub packages: fn(&crate::paths::Paths) -> (crate::apps::Env, Vec<PathBuf>),
    /// Every trash folder that emptying the trash would empty.
    pub trashes: fn(&crate::paths::Paths) -> TrashPlaces,
    /// The parts of the drive that have snapshots.
    pub snapshots: fn(&dyn crate::runner::Runner, Option<&super::KnownSnapshots>) -> Option<Vec<super::held::Kept>>,
}

/// The trash folders that emptying the trash would empty.
#[derive(Clone, Debug)]
pub(crate) struct TrashPlaces {
    pub look: Vec<PathBuf>,
    /// Network and similar drives. They are not looked at: one that does not answer could be waited for without end.
    pub far: Vec<PathBuf>,
    /// The tops of drives that keep no owner for a file.
    pub no_owners: Vec<PathBuf>,
    /// The list of drives could not be read.
    pub unread: bool,
    /// Who empties the trash.
    pub me: u32,
}

impl Default for TrashPlaces {
    fn default() -> TrashPlaces {
        TrashPlaces { look: vec![], far: vec![], no_owners: vec![], unread: false, me: unsafe { libc::getuid() } }
    }
}

/// The owner's trash, and the ones the owner has on other drives. `mounts` is the text of `/proc/mounts`.
pub(crate) fn trash_places(mounts: Option<&str>, me: u32, own: PathBuf) -> TrashPlaces {
    let (look, far) = crate::scan::trash_tops(mounts.unwrap_or_default());
    let on_drives = look.iter().flat_map(|t| [t.join(format!(".Trash-{me}")), t.join(format!(".Trash/{me}"))]);
    // The system's own drive is always on the list, so an empty list was not really read.
    TrashPlaces { look: std::iter::once(own).chain(on_drives).collect(), far, no_owners: crate::scan::without_owners(mounts.unwrap_or_default()), unread: mounts.is_none_or(|m| m.trim().is_empty()), me }
}

#[cfg_attr(test, allow(dead_code))]
fn real_trashes(p: &crate::paths::Paths) -> TrashPlaces {
    let text = std::fs::read("/proc/mounts").ok().map(|b| String::from_utf8_lossy(&b).into_owned());
    trash_places(text.as_deref(), unsafe { libc::getuid() }, super::trash_dir(p))
}

/// Tests never read this computer's own packages: they put records in their made-up home folder.
#[cfg(test)]
pub(crate) fn test_packages(p: &crate::paths::Paths) -> (crate::apps::Env, Vec<PathBuf>) {
    let mut env = crate::apps::Env::real(p, Default::default(), 0, vec![]);
    env.pacman_db = p.home.join("package-records");
    env.self_exe = None;
    (env, vec![])
}

fn real_trash(p: &std::path::Path) -> Result<(), String> {
    use crate::trashcan::Trasher;
    crate::trashcan::RealTrasher.trash(p)
}

impl Default for Hooks {
    fn default() -> Hooks {
        #[cfg(not(test))]
        let (packages, trashes, snapshots) = (crate::apps::live_packages, real_trashes, super::held::kept);
        // Tests never look at this computer's own Flatpak.
        let root = PathBuf::from(if cfg!(test) { "/lunaris-test-nowhere" } else { "/" });
        #[cfg(test)]
        let (packages, trashes, snapshots) = (test_packages, |p: &crate::paths::Paths| TrashPlaces { look: vec![super::trash_dir(p)], ..Default::default() }, |_: &dyn crate::runner::Runner, _: Option<&super::KnownSnapshots>| Some(vec![]));
        Hooks { proc_root: PathBuf::from("/proc"), root, trash: real_trash, scan_budget: crate::gameleft::SCAN_BUDGET, packages, trashes, snapshots }
    }
}

struct Pending {
    at: Instant,
    items: Vec<Stored>,
}

/// Previews waiting for confirmation; a run takes the app's one prompt gate.
pub struct PreviewStore {
    life: Duration,
    cap: usize,
    pending: Mutex<HashMap<String, Pending>>,
    gate: PromptGate,
    leftovers: Arc<AtomicU64>,
    game_open: AtomicBool,
    snapshots: Mutex<Option<super::KnownSnapshots>>,
    hooks: Hooks,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 128 random bits from the system; no fallback to anything guessable.
fn token() -> Option<String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

impl PreviewStore {
    pub fn new(gate: PromptGate) -> PreviewStore {
        PreviewStore::with_limits(TOKEN_LIFE, MAX_PENDING, gate)
    }

    /// How long a token lives and how many previews are kept at once.
    pub fn with_limits(life: Duration, cap: usize, gate: PromptGate) -> PreviewStore {
        PreviewStore { life, cap: cap.max(1), pending: Mutex::default(), gate, leftovers: Arc::default(), game_open: AtomicBool::new(false), snapshots: Mutex::default(), hooks: Hooks::default() }
    }

    /// The latest measured size of the leftovers (for the Overview's line).
    pub fn leftovers_counter(&self) -> Arc<AtomicU64> {
        self.leftovers.clone()
    }

    /// A clean-up freed this much of what counts as safe to clear: the measured leftovers shrink by that (never below nothing).
    pub fn note_freed(&self, bytes: u64) {
        let _ = self.leftovers.try_update(std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed, |v| Some(v.saturating_sub(bytes)));
    }

    /// Whether a game session is open (set by the window's commands before they preview or run).
    pub fn set_game_open(&self, open: bool) {
        self.game_open.store(open, Ordering::Relaxed);
    }

    /// The list of snapshots the owner has loaded, if there is a fresh one (set like `set_game_open`).
    pub fn set_snapshots(&self, known: Option<super::KnownSnapshots>) {
        *lock(&self.snapshots) = known;
    }

    pub(crate) fn snapshots(&self) -> Option<super::KnownSnapshots> {
        lock(&self.snapshots).clone()
    }

    #[cfg(test)]
    pub(crate) fn with_hooks(mut self, h: Hooks) -> PreviewStore {
        self.hooks = h;
        self
    }

    pub(crate) fn hooks(&self) -> &Hooks {
        &self.hooks
    }

    pub fn game_open(&self) -> bool {
        self.game_open.load(Ordering::Relaxed)
    }

    pub(crate) fn put(&self, items: Vec<Stored>) -> Option<String> {
        let t = token()?;
        let mut g = lock(&self.pending);
        g.retain(|_, v| v.at.elapsed() < self.life);
        while g.len() >= self.cap {
            let Some(oldest) = g.iter().min_by_key(|(_, v)| v.at).map(|(k, _)| k.clone()) else { break };
            g.remove(&oldest);
        }
        g.insert(t.clone(), Pending { at: Instant::now(), items });
        Some(t)
    }

    /// Takes the token: it is good once, even if what follows fails.
    pub(crate) fn take(&self, token: &str) -> Option<Vec<Stored>> {
        let p = lock(&self.pending).remove(token)?;
        (p.at.elapsed() < self.life).then_some(p.items)
    }

    /// Looks without consuming (to describe a plan before it is confirmed).
    pub(crate) fn peek(&self, token: &str) -> Option<Vec<Stored>> {
        lock(&self.pending).get(token).filter(|p| p.at.elapsed() < self.life).map(|p| p.items.clone())
    }

    /// Starts a run unless the prompt gate is taken (another run, the whole-drive
    /// scan, ...) or Lunaris is closing.
    pub(crate) fn begin(&self) -> Result<GateGuard, String> {
        self.gate.try_begin(gate::CLEANUP).map_err(|r| match r {
            GateRefusal::Closing => crate::lifecycle::CLOSING.to_string(),
            GateRefusal::Busy(h) if h == gate::CLEANUP => "A cleanup is already running.".to_string(),
            GateRefusal::Busy(h) => gate::busy_text(h),
        })
    }
}
