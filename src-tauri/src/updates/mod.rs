//! Updates at a glance (spec 6.5): how many package updates wait, how long since the last system
//! update, and the command to copy. Lunaris never installs anything: it runs `checkupdates` (a private
//! copy of the package database, no password) at most every six hours on a worker thread, and the
//! "Check now" button may also run `paru -Qua`. No other package-manager command is ever run here.

pub mod after;
pub mod news;
pub mod pacmanlog;

use crate::runner::Runner;
use crate::worker::{self, Flight};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// The background check runs at most this often.
pub const EVERY_S: i64 = 6 * 3600;
/// The first background check waits this long after start-up.
pub const FIRST_AFTER_S: i64 = 300;
/// Updates that have waited, or a last update that is older than this, are worth an Advice card.
pub const WAITED_DAYS: i64 = 14;
/// More rows than this are never kept (a damaged answer must not fill memory).
const MAX_ROWS: usize = 3000;

pub const COMMAND_REPO: &str = "sudo pacman -Syu";
/// The tool that lists waiting updates, by its full path: never found through a search path.
pub const CHECKUPDATES: &str = "/usr/bin/checkupdates";

/// What the owner sees when the check's own temporary database is stuck.
pub const LOCK_TEXT: &str = "The update check could not run. If this keeps happening, restart the PC or remove the check's leftover lock; details are in the action log.";

/// Whether `checkupdates` failed because its own database could not be updated or locked.
fn is_lock_trouble(why: &str) -> bool {
    let w = why.to_lowercase();
    w.contains("unable to update database") || w.contains("db.lck") || w.contains("unable to lock database")
}

pub const COMMAND_COMMUNITY: &str = "paru";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Repo,
    Community,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Update {
    pub name: String,
    pub old: String,
    pub new: String,
    pub kind: Kind,
}

fn name_ok(n: &str) -> bool {
    !n.is_empty() && n.len() <= 100 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"@._+-".contains(&b))
}

fn version_ok(v: &str) -> bool {
    !v.is_empty() && v.len() <= 100 && v.chars().all(|c| !c.is_control() && !c.is_whitespace())
}

/// `name old -> new` lines, one per update. Anything that does not have that shape is skipped.
pub fn parse_updates(text: &str, kind: Kind) -> Vec<Update> {
    let mut out: Vec<Update> = Vec::new();
    for line in text.lines() {
        let mut p = line.split_whitespace();
        let (Some(name), Some(old), Some("->"), Some(new), None) = (p.next(), p.next(), p.next(), p.next(), p.next()) else { continue };
        if !name_ok(name) || !version_ok(old) || !version_ok(new) || out.iter().any(|u| u.name == name) {
            continue;
        }
        out.push(Update { name: name.into(), old: old.into(), new: new.into(), kind });
        if out.len() >= MAX_ROWS {
            break;
        }
    }
    out
}

fn first_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).lines().find(|l| !l.trim().is_empty()).unwrap_or("").chars().filter(|c| !c.is_control()).take(140).collect::<String>().trim().to_string()
}

/// The repositories' waiting updates. Exit 2 means none; anything else that fails is "could not check".
pub fn run_checkupdates(runner: &dyn Runner) -> Result<Vec<Update>, String> {
    let argv: Vec<String> = vec![CHECKUPDATES.into()];
    match runner.run_c_locale(&argv) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err("the tool that checks for updates (checkupdates, from pacman-contrib) is not installed".into()),
        Err(e) => Err(format!("the check could not be started ({})", e.kind())),
        Ok(o) => match o.status {
            0 => Ok(parse_updates(&String::from_utf8_lossy(&o.stdout), Kind::Repo)),
            2 => Ok(Vec::new()),
            _ => {
                let why = String::from_utf8_lossy(&o.stderr).lines().filter(|l| !l.trim().is_empty()).take(3).collect::<Vec<_>>().join(" | ");
                let why: String = why.chars().filter(|c| !c.is_control()).take(300).collect();
                Err(if why.is_empty() { "the check failed (it may be offline)".into() } else { why })
            }
        },
    }
}

/// Community (AUR) updates through the helper's read-only query. Only "Check now" runs this.
pub fn run_paru(runner: &dyn Runner, paru: &Path) -> Result<Vec<Update>, String> {
    let argv: Vec<String> = vec![paru.to_string_lossy().into_owned(), "-Qua".into()];
    match runner.run_c_locale(&argv) {
        Err(e) => Err(format!("paru could not be run ({})", e.kind())),
        Ok(o) => match o.status {
            0 => Ok(parse_updates(&String::from_utf8_lossy(&o.stdout), Kind::Community)),
            // Like pacman, the query exits 1 when there is simply nothing to list.
            1 if o.stdout.iter().all(u8::is_ascii_whitespace) && o.stderr.iter().all(u8::is_ascii_whitespace) => Ok(Vec::new()),
            _ => {
                let why = first_line(&o.stderr);
                Err(if why.is_empty() { "the query failed".into() } else { why })
            }
        },
    }
}

// ---- the cache ----

#[derive(Default)]
struct Cache {
    /// When the repositories were last checked successfully.
    repo_at: Option<i64>,
    repo: Vec<Update>,
    /// The last "Check now" that included community packages.
    community_at: Option<i64>,
    community: Vec<Update>,
    /// Why the last repository check did not work (the older list, if any, stays).
    error: Option<String>,
    community_note: Option<String>,
    /// The first time updates were seen waiting, kept while some still wait.
    waiting_since: Option<i64>,
    last_update: Option<i64>,
    last_full_update: Option<i64>,
    /// When the package log was last read only to learn the last update (before any check ran).
    log_read_at: Option<i64>,
}

/// What the window shows.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View {
    pub checked_at: Option<i64>,
    pub updates: Vec<Update>,
    pub error: Option<String>,
    pub community_at: Option<i64>,
    pub community_note: Option<String>,
    /// Whole days since the last system update; `None` when the package log cannot say.
    pub days_since: Option<i64>,
    pub last_update_s: Option<i64>,
    pub command: String,
    /// Whether a paru query is possible on this machine (shows that "Check now" also covers community packages).
    pub paru: bool,
}

/// What Advice needs.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateFact {
    pub count: usize,
    /// How many of them are community packages (their command is the helper's, not pacman's).
    pub community: usize,
    pub waiting_since: Option<i64>,
    pub last_update_s: Option<i64>,
}

type DetailLog = Arc<dyn Fn(i64, &str) + Send + Sync>;

pub struct Updates {
    runner: Arc<dyn Runner>,
    log_path: PathBuf,
    paru_path: PathBuf,
    cache: Mutex<Cache>,
    pace: Mutex<Pace>,
    flight: Arc<AtomicBool>,
    gate_busy: Arc<dyn Fn() -> bool + Send + Sync>,
    /// When the running check began (for "has been running for N minutes").
    started: Mutex<Option<i64>>,
    /// Where the raw text of a failed check goes (the action log, scrubbed by whoever supplies this).
    detail_log: DetailLog,
}

/// When the next background check is due (all on the clock given by the caller).
#[derive(Default)]
struct Pace {
    first_seen: Option<i64>,
    last: Option<i64>,
}

impl Pace {
    /// Five minutes after the first tick, then every six hours. While a password window is open it says
    /// no and keeps the turn for later.
    fn due(&mut self, now_s: i64, gate_busy: bool) -> bool {
        let first = *self.first_seen.get_or_insert(now_s);
        if now_s >= first && now_s - first < FIRST_AFTER_S {
            return false;
        }
        if gate_busy {
            return false;
        }
        worker::every(&mut self.last, now_s, EVERY_S)
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Updates {
    pub fn new(runner: Arc<dyn Runner>, log_path: PathBuf, paru_path: PathBuf) -> Updates {
        Updates { runner, log_path, paru_path, cache: Mutex::new(Cache::default()), pace: Mutex::new(Pace::default()), flight: Arc::new(AtomicBool::new(false)), gate_busy: Arc::new(|| false), started: Mutex::new(None), detail_log: Arc::new(|_, _| {}) }
    }

    pub fn with_detail_log(mut self, f: impl Fn(i64, &str) + Send + Sync + 'static) -> Updates {
        self.detail_log = Arc::new(f);
        self
    }

    pub fn with_gate_busy(mut self, f: impl Fn() -> bool + Send + Sync + 'static) -> Updates {
        self.gate_busy = Arc::new(f);
        self
    }

    /// Called on every sampler tick: only decides. The check runs on a worker thread, one at a time.
    pub fn tick(self: &Arc<Self>, now_s: i64) {
        if !lock(&self.pace).due(now_s, (self.gate_busy)()) {
            return;
        }
        let Some(flight) = Flight::take(&self.flight) else { return };
        let me = self.clone();
        worker::spawn("updates-check", move || {
            let _flight = flight;
            me.check(now_s, false);
        });
    }

    /// "Check now": runs the check here (call from a worker), also the community query when it exists.
    /// Refused while a password window is open or another check is running.
    /// A check is running right now.
    pub fn is_checking(&self) -> bool {
        self.flight.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn check_now(&self, now_s: i64) -> Result<View, String> {
        if (self.gate_busy)() {
            return Err("A password window is open right now. Finish or close it first, then check again.".into());
        }
        let Some(_flight) = Flight::take(&self.flight) else {
            // Nothing is ever killed: say how long it has been going.
            let began = *lock(&self.started);
            return Err(match began {
                Some(t) if now_s >= t => {
                    let m = ((now_s - t) / 60).max(1);
                    format!("A check has been running for {m} minute{}.", if m == 1 { "" } else { "s" })
                }
                _ => "A check has just started. Give it a moment.".into(),
            });
        };
        self.check(now_s, true);
        Ok(self.view(now_s))
    }

    fn check(&self, now_s: i64, with_community: bool) {
        *lock(&self.started) = Some(now_s);
        let repo = run_checkupdates(&*self.runner).map_err(|why| {
            if is_lock_trouble(&why) {
                (self.detail_log)(now_s, &why);
                LOCK_TEXT.to_string()
            } else {
                why
            }
        });
        let community = (with_community && self.paru_path.exists()).then(|| run_paru(&*self.runner, &self.paru_path));
        *lock(&self.started) = None;
        let log = pacmanlog::read_tail(&self.log_path, pacmanlog::TAIL_BYTES).map(|t| pacmanlog::parse_log(&t));
        let mut c = lock(&self.cache);
        match repo {
            Ok(list) => {
                c.repo_at = Some(now_s);
                c.repo = list;
                c.error = None;
            }
            Err(why) => c.error = Some(why),
        }
        match community {
            Some(Ok(list)) => {
                c.community_at = Some(now_s);
                c.community = list;
                c.community_note = None;
            }
            Some(Err(why)) => c.community_note = Some(format!("Community packages could not be checked: {why}.")),
            None => {}
        }
        let waiting = c.repo.len() + c.community.len();
        if waiting == 0 && c.error.is_none() {
            c.waiting_since = None;
        } else if waiting > 0 && c.waiting_since.is_none() {
            c.waiting_since = c.repo_at.or(c.community_at);
        }
        if let Some(l) = log {
            c.last_update = l.last_upgrade;
            c.last_full_update = l.last_full_update;
        }
    }

    pub fn view(&self, now_s: i64) -> View {
        // Before any check has run, the last update still comes from the package log, the same source the news card
        // uses for "since your last full system update": the two boxes never disagree. At most every five minutes.
        let need_log = {
            let c = lock(&self.cache);
            c.last_full_update.is_none() && c.log_read_at.is_none_or(|t| now_s < t || now_s - t >= 300)
        };
        if need_log {
            let log = pacmanlog::read_tail(&self.log_path, pacmanlog::TAIL_BYTES).map(|t| pacmanlog::parse_log(&t));
            let mut c = lock(&self.cache);
            c.log_read_at = Some(now_s);
            if let Some(l) = log {
                c.last_update = l.last_upgrade;
                c.last_full_update = l.last_full_update;
            }
        }
        let c = lock(&self.cache);
        let mut updates = c.repo.clone();
        updates.extend(c.community.iter().cloned());
        let command = if c.community.is_empty() { COMMAND_REPO } else { COMMAND_COMMUNITY };
        View {
            checked_at: c.repo_at,
            updates,
            error: c.error.clone(),
            community_at: c.community_at,
            community_note: c.community_note.clone(),
            days_since: c.last_full_update.map(|t| (now_s - t).max(0) / 86_400),
            last_update_s: c.last_full_update,
            command: command.to_string(),
            paru: self.paru_path.exists(),
        }
    }

    /// The facts the "updates have waited" rule reads; `None` until a check has worked.
    pub fn fact(&self, _now_s: i64) -> Option<UpdateFact> {
        let c = lock(&self.cache);
        (c.repo_at.is_some() || c.community_at.is_some()).then(|| UpdateFact { count: c.repo.len() + c.community.len(), community: c.community.len(), waiting_since: c.waiting_since, last_update_s: c.last_full_update })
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
