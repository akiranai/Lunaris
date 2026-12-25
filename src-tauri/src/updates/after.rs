//! The after-update check (spec 6.6). The first time the package log shows a newer upgrade than the one
//! Lunaris last noted, it records "before" (the failed services right then, and the programs that crashed
//! in the 24 hours before the update). Fifteen minutes after the first start-up that follows the update, it
//! looks again and keeps one result: what is failing now that was not failing before. The result becomes
//! one Advice card for three days; a quiet notice is raised only when a new failed service appeared.
//!
//! The logic is pure (`Memory`); `AfterUpdate` feeds it from the package log and the same readers the
//! log summary uses (no password), on the shared worker pattern.

use super::pacmanlog;
use crate::crashes::Crash;
use crate::hub::Shared;
use crate::runner::Runner;
use crate::worker::{self, Flight};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// The worker wakes at most this often (one cheap in-memory decision per wake).
pub const TICK_EVERY_S: i64 = 60;
/// The package log is looked at (size and time first, then its end) at most this often.
pub const LOG_EVERY_S: i64 = 600;
/// "After" is taken this long after the first start-up that follows the update.
pub const SETTLE_S: i64 = 900;
/// "Before" counts the crashes of this long before the update.
pub const WINDOW_S: i64 = 86_400;
/// The card disappears this long after the result was made.
pub const CARD_LIFE_S: i64 = 3 * 86_400;
/// Longest list kept in the state file.
const KEEP: usize = 50;

/// What was failing or crashing before the update.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Before {
    /// The failed services at that moment; `None` when Lunaris only noticed the update after a restart
    /// (the failed list then says nothing about "before").
    pub failed: Option<Vec<String>>,
    /// Programs that crashed in the day before the update.
    pub crashes: Vec<String>,
}

/// An update that is waiting for its check.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pending {
    /// The earliest update (seconds since 1970) that has not been checked yet.
    pub tx_s: i64,
    pub before: Before,
    /// When the first start-up after the update began, once Lunaris has seen one.
    pub boot_after_s: Option<i64>,
}

/// The one result: what is new since the update.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Done {
    pub tx_s: i64,
    pub done_s: i64,
    pub new_failed: Vec<String>,
    pub new_crashes: Vec<String>,
    /// False when the services could not be compared (Lunaris was not running when the update was made).
    pub failed_compared: bool,
}

/// What the check does next.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    /// Read "before" now. `restarted`: the PC has already started up since the update.
    TakeBefore { tx_s: i64, restarted: bool },
    /// Take "after", compare, and finish.
    RunAfter,
}

/// The saved memory of the check (these fields live in the state file).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    /// The time of the newest upgrade Lunaris has noted; 0 before the first look.
    pub noted: i64,
    pub pending: Option<Pending>,
    pub done: Option<Done>,
}

impl Memory {
    /// The package log was read: `upgrades` are the finished upgrade transactions in it, oldest first.
    pub fn observe_log(&mut self, upgrades: &[i64], boot_s: i64) -> Step {
        if self.noted == 0 {
            // The first look: what is already in the log is history, not an update to check. (1 means
            // "nothing yet", so the first upgrade after this is noticed.)
            self.noted = upgrades.last().copied().unwrap_or(1);
            return Step::Nothing;
        }
        let fresh: Vec<i64> = upgrades.iter().copied().filter(|t| *t > self.noted).collect();
        let (Some(first), Some(last)) = (fresh.first().copied(), fresh.last().copied()) else { return Step::Nothing };
        self.noted = last;
        // Another update before the check was made: the check stays with the earliest one.
        if self.pending.is_some() {
            return Step::Nothing;
        }
        Step::TakeBefore { tx_s: first, restarted: boot_s > first }
    }

    /// "Before" has been read for the update at `tx_s`.
    pub fn set_before(&mut self, tx_s: i64, before: Before) {
        if self.pending.is_none() {
            self.pending = Some(Pending { tx_s, before, boot_after_s: None });
        }
    }

    /// Looks for the first start-up after the update, and says when "after" is due.
    pub fn tick(&mut self, now_s: i64, boot_s: i64) -> Step {
        let Some(p) = self.pending.as_mut() else { return Step::Nothing };
        if p.boot_after_s.is_none() && boot_s > p.tx_s {
            p.boot_after_s = Some(boot_s);
        }
        match p.boot_after_s {
            Some(b) if now_s >= b + SETTLE_S => Step::RunAfter,
            _ => Step::Nothing,
        }
    }

    pub fn finish(&mut self, done: Done) {
        self.pending = None;
        self.done = Some(done);
    }

    pub fn from_state(st: &crate::config::State) -> Memory {
        Memory { noted: st.pkg_noted_tx, pending: st.after_pending.clone(), done: st.after_result.clone() }
    }

    pub fn write_to(&self, st: &mut crate::config::State) {
        st.pkg_noted_tx = self.noted;
        st.after_pending = self.pending.clone();
        st.after_result = self.done.clone();
    }
}

fn tidy(mut v: Vec<String>) -> Vec<String> {
    v.iter_mut().for_each(|s| *s = s.chars().filter(|c| !c.is_control()).take(100).collect());
    v.retain(|s| !s.is_empty());
    v.sort();
    v.dedup();
    v.truncate(KEEP);
    v
}

/// "Before": the failed services (when this is really before a restart) and the crashes of the day before.
pub fn before_from(tx_s: i64, restarted: bool, failed: &[String], crashes: &[Crash]) -> Before {
    Before {
        failed: (!restarted).then(|| tidy(failed.to_vec())),
        crashes: tidy(crashes.iter().filter(|c| c.time_s >= tx_s - WINDOW_S && c.time_s < tx_s).map(|c| c.program().to_string()).collect()),
    }
}

/// "After" against "before": what is failing or crashing now that was not before. Only crashes since the
/// update count.
pub fn compare(before: &Before, tx_s: i64, now_s: i64, failed: &[String], crashes: &[Crash]) -> Done {
    let failed_now = tidy(failed.to_vec());
    let compared = before.failed.is_some();
    let new_failed: Vec<String> = match &before.failed {
        Some(b) => failed_now.into_iter().filter(|f| !b.contains(f)).collect(),
        None => Vec::new(),
    };
    let programs = tidy(crashes.iter().filter(|c| c.time_s >= tx_s).map(|c| c.program().to_string()).collect());
    Done { tx_s, done_s: now_s, new_failed, new_crashes: programs.into_iter().filter(|p| !before.crashes.contains(p)).collect(), failed_compared: compared }
}

/// "8 December 2026" (UTC date) for the card.
pub fn long_date(t: i64) -> String {
    const M: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let iso = crate::report::date_text(t);
    let mut it = iso.split('-').map(|x| x.parse::<usize>().unwrap_or(1));
    let (y, m, d) = (it.next().unwrap_or(1970), it.next().unwrap_or(1), it.next().unwrap_or(1));
    format!("{d} {} {y}", M[m.clamp(1, 12) - 1])
}

/// A "before" and "after" snapshot pair that brackets the update: the earlier one taken at or before it, the
/// later one just after it. Read only from the list already in memory (never a fresh read).
pub fn bracketing_pair(snaps: &[crate::snapshots::SnapView], tx_s: i64) -> Option<(u64, u64, String)> {
    snaps
        .iter()
        .filter(|s| s.kind == "pre")
        .filter_map(|pre| {
            let post = snaps.iter().find(|q| Some(q.number) == pre.pair && q.kind == "post")?;
            let (a, b) = (pre.time_s?, post.time_s?);
            (a <= tx_s && b >= tx_s - 120 && b - a < 6 * 3600).then(|| (a, pre.number, post.number, pre.description.clone()))
        })
        .max_by_key(|x| x.0)
        .map(|(_, p, q, d)| (p, q, d))
}

// ---- the worker ----

/// The quiet notice for a new failed service: (title, body). Delivered by the alert hub, which keeps the mute.
pub fn notice_text(new_failed: &[String]) -> (String, String) {
    let title = match new_failed {
        [one] => format!("Worth a look after the update: {one} failed"),
        many => format!("Worth a look after the update: {} services failed", many.len()),
    };
    (title, "It was not failing before the update. The Problems page has the details.".to_string())
}

type NoticeFn = Arc<dyn Fn(&str, &str, i64) + Send + Sync>;
type BootFn = Arc<dyn Fn(i64) -> i64 + Send + Sync>;

#[derive(Default)]
struct Pace {
    last_tick: Option<i64>,
    last_log: Option<i64>,
    /// The package log's size and time when it was last read (nothing is read while it has not changed).
    stamp: Option<(u64, i64)>,
}

pub struct AfterUpdate {
    shared: Arc<Shared>,
    runner: Arc<dyn Runner>,
    log_path: PathBuf,
    boot_s: BootFn,
    notice: NoticeFn,
    gate_busy: Arc<dyn Fn() -> bool + Send + Sync>,
    pace: Mutex<Pace>,
    flight: Arc<AtomicBool>,
}

impl AfterUpdate {
    pub fn new(shared: Arc<Shared>, runner: Arc<dyn Runner>, log_path: PathBuf, boot_s: impl Fn(i64) -> i64 + Send + Sync + 'static, notice: impl Fn(&str, &str, i64) + Send + Sync + 'static) -> AfterUpdate {
        AfterUpdate { shared, runner, log_path, boot_s: Arc::new(boot_s), notice: Arc::new(notice), gate_busy: Arc::new(|| false), pace: Mutex::new(Pace::default()), flight: Arc::new(AtomicBool::new(false)) }
    }

    pub fn with_gate_busy(mut self, f: impl Fn() -> bool + Send + Sync + 'static) -> AfterUpdate {
        self.gate_busy = Arc::new(f);
        self
    }

    fn memory(&self) -> Memory {
        let st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        Memory::from_state(&st)
    }

    /// Runs `f` on the memory and saves it when it changed. The state lock is taken twice, each time briefly,
    /// and never held while `f` runs or while the file is written.
    fn with_memory<R>(&self, f: impl FnOnce(&mut Memory) -> R) -> R {
        let before = self.memory();
        let mut mem = before.clone();
        let out = f(&mut mem);
        if mem != before {
            {
                let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
                mem.write_to(&mut st);
            }
            self.shared.persist_state();
        }
        out
    }

    /// Called on every sampler tick: only decides (on the injected clock); the work runs on one worker.
    pub fn tick(self: &Arc<Self>, now_s: i64) {
        let (log_due, pending) = {
            let mut p = self.pace.lock().unwrap_or_else(|e| e.into_inner());
            if !worker::every(&mut p.last_tick, now_s, TICK_EVERY_S) {
                return;
            }
            // While a password window is open nothing runs; the log look keeps its turn.
            if (self.gate_busy)() {
                p.last_tick = None;
                return;
            }
            (worker::every(&mut p.last_log, now_s, LOG_EVERY_S), self.memory().pending.is_some())
        };
        if !log_due && !pending {
            return;
        }
        let Some(flight) = Flight::take(&self.flight) else { return };
        let me = self.clone();
        worker::spawn("after-update", move || {
            let _flight = flight;
            me.run(now_s, log_due);
        });
    }

    /// One pass (called on the worker).
    pub fn run(&self, now_s: i64, look_at_log: bool) {
        if look_at_log {
            self.look_at_log(now_s);
        }
        self.maybe_after(now_s);
    }

    fn look_at_log(&self, now_s: i64) {
        let stamp = pacmanlog::stamp_of(&self.log_path);
        {
            let p = self.pace.lock().unwrap_or_else(|e| e.into_inner());
            if stamp.is_some() && stamp == p.stamp {
                return;
            }
        }
        let Some(text) = pacmanlog::read_tail(&self.log_path, pacmanlog::SMALL_TAIL_BYTES) else { return };
        let upgrades = pacmanlog::parse_log(&text).upgrades;
        let boot = (self.boot_s)(now_s);
        // The new "noted" time and the "before" set are saved together, in one write, after both are known:
        // a quit or a failure in between leaves the old state, so the update is noticed again next time.
        let old = self.memory();
        let mut mem = old.clone();
        let step = mem.observe_log(&upgrades, boot);
        if let Step::TakeBefore { tx_s, restarted } = step {
            // The read runs on this worker, outside every lock.
            let failed: Vec<String> = crate::logs::failed_units(&*self.runner).into_iter().map(|u| u.name).collect();
            let crashes = crate::crashes::list_crashes(&*self.runner);
            mem.set_before(tx_s, before_from(tx_s, restarted, &failed, &crashes));
        }
        if mem != old {
            {
                let mut st = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
                mem.write_to(&mut st);
            }
            self.shared.persist_state();
        }
        self.pace.lock().unwrap_or_else(|e| e.into_inner()).stamp = stamp;
    }

    fn maybe_after(&self, now_s: i64) {
        let boot = (self.boot_s)(now_s);
        let step = self.with_memory(|m| m.tick(now_s, boot));
        if step != Step::RunAfter {
            return;
        }
        let Some(p) = self.memory().pending else { return };
        let failed: Vec<String> = crate::logs::failed_units(&*self.runner).into_iter().map(|u| u.name).collect();
        let crashes = crate::crashes::list_crashes(&*self.runner);
        let done = compare(&p.before, p.tx_s, now_s, &failed, &crashes);
        let new_failed = done.new_failed.clone();
        self.with_memory(|m| m.finish(done));
        if !new_failed.is_empty() {
            let (title, body) = notice_text(&new_failed);
            (self.notice)(&title, &body, now_s);
        }
    }

    #[cfg(test)]
    fn wait_idle(&self) {
        for _ in 0..500 {
            if !self.flight.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the check never finished");
    }
}

#[cfg(test)]
mod tests;
