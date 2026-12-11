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
    Trash { argv: Vec<String>, dir: PathBuf },
    PkgCache,
    /// Names as measured, with their installed sizes.
    Orphans { names: Vec<(String, u64)> },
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
}

impl Stored {
    pub fn new(it: &ItemPreview, busy: &'static [&'static str]) -> Stored {
        Stored { id: it.id.clone(), label: it.label.clone(), tier: it.tier, disabled: None, busy, act: Act::Journal }
    }
}

/// The two places game removal touches the machine, replaceable in tests.
#[derive(Clone)]
pub(crate) struct Hooks {
    pub proc_root: PathBuf,
    pub trash: fn(&std::path::Path) -> Result<(), String>,
    pub scan_budget: Duration,
}

fn real_trash(p: &std::path::Path) -> Result<(), String> {
    use crate::trashcan::Trasher;
    crate::trashcan::RealTrasher.trash(p)
}

impl Default for Hooks {
    fn default() -> Hooks {
        Hooks { proc_root: PathBuf::from("/proc"), trash: real_trash, scan_budget: crate::gameleft::SCAN_BUDGET }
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
        PreviewStore { life, cap: cap.max(1), pending: Mutex::default(), gate, leftovers: Arc::default(), game_open: AtomicBool::new(false), hooks: Hooks::default() }
    }

    /// The latest measured size of the leftovers (for the Overview's line).
    pub fn leftovers_counter(&self) -> Arc<AtomicU64> {
        self.leftovers.clone()
    }

    /// A clean-up freed this much: the measured leftovers shrink by that (never below nothing).
    pub fn note_freed(&self, bytes: u64) {
        let _ = self.leftovers.try_update(std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed, |v| Some(v.saturating_sub(bytes)));
    }

    /// Whether a game session is open (set by the window's commands before they preview or run).
    pub fn set_game_open(&self, open: bool) {
        self.game_open.store(open, Ordering::Relaxed);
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
