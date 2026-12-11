//! What the backend remembers between button presses: the loaded list (in
//! memory only) and the delete plans waiting for a confirm. The window sends
//! back only a token; the numbers and the command line come from here.

use super::Snap;
use crate::gate::{self, GateGuard, GateRefusal, PromptGate};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const TOKEN_LIFE: Duration = Duration::from_secs(600);
const MAX_PENDING: usize = 4;

/// The list as loaded, with when and for which configuration.
#[derive(Clone, Debug)]
pub struct Listing {
    pub config: String,
    /// Every name the tool listed when this was loaded.
    pub configs: Vec<String>,
    pub loaded_at: i64,
    /// Set when something may have changed that the page cannot see (a number
    /// that could not be read, a delete that stopped half-way).
    pub out_of_date: bool,
    /// Whether the list said which snapshot is in use (a `default` or `active` key was there).
    /// When it did not, nothing can be told to be in use and deleting is off.
    pub in_use_known: bool,
    pub snaps: Vec<Snap>,
}

#[derive(Clone, Debug)]
pub(crate) struct DeletePlan {
    pub config: String,
    /// With pair partners, ascending.
    pub numbers: Vec<u64>,
    pub argv: Vec<String>,
}

struct Pending {
    at: Instant,
    plan: DeletePlan,
}

pub struct SnapStore {
    life: Duration,
    cap: usize,
    pending: Mutex<HashMap<String, Pending>>,
    cache: Mutex<Option<Listing>>,
    gate: PromptGate,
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

impl SnapStore {
    pub fn new(gate: PromptGate) -> SnapStore {
        SnapStore::with_limits(TOKEN_LIFE, MAX_PENDING, gate)
    }

    pub fn with_limits(life: Duration, cap: usize, gate: PromptGate) -> SnapStore {
        SnapStore { life, cap: cap.max(1), pending: Mutex::default(), cache: Mutex::default(), gate }
    }

    pub fn cached(&self) -> Option<Listing> {
        lock(&self.cache).clone()
    }

    pub(crate) fn set_cache(&self, l: Listing) {
        *lock(&self.cache) = Some(l);
    }

    pub(crate) fn update_cache(&self, f: impl FnOnce(&mut Listing)) {
        if let Some(l) = lock(&self.cache).as_mut() {
            f(l);
        }
    }

    pub(crate) fn put(&self, plan: DeletePlan) -> Option<String> {
        let t = token()?;
        let mut g = lock(&self.pending);
        g.retain(|_, v| v.at.elapsed() < self.life);
        while g.len() >= self.cap {
            let Some(oldest) = g.iter().min_by_key(|(_, v)| v.at).map(|(k, _)| k.clone()) else { break };
            g.remove(&oldest);
        }
        g.insert(t.clone(), Pending { at: Instant::now(), plan });
        Some(t)
    }

    /// Takes the token: it is good once, even if what follows fails.
    pub(crate) fn take(&self, token: &str) -> Option<DeletePlan> {
        let p = lock(&self.pending).remove(token)?;
        (p.at.elapsed() < self.life).then_some(p.plan)
    }

    pub(crate) fn peek(&self, token: &str) -> Option<DeletePlan> {
        lock(&self.pending).get(token).filter(|p| p.at.elapsed() < self.life).map(|p| p.plan.clone())
    }

    /// Takes the app's one prompt gate for a whole password-asking action.
    pub(crate) fn begin(&self) -> Result<GateGuard, String> {
        self.gate.try_begin(gate::SNAPSHOTS).map_err(|r| match r {
            GateRefusal::Closing => crate::lifecycle::CLOSING.to_string(),
            GateRefusal::Busy(h) if h == gate::SNAPSHOTS => "Another snapshot action is already waiting for a password.".to_string(),
            GateRefusal::Busy(h) => gate::busy_text(h),
        })
    }
}
