//! Updates at a glance (spec 6.5): how many package updates wait, how long since the last system
//! update, and the command to copy. Lunaris never installs anything: at most every six hours, on a
//! worker thread, it runs `checkupdates` (a private copy of the package database, no password), asks
//! Flatpak what is newer in its app shops, and lists the community packages this PC has (`pacman -Qmq`,
//! local); the "Check now" button may also run `paru -Qua` or `yay -Qua`. No other package-manager
//! command is ever run here.

pub mod after;
pub mod firmware;
pub mod leftfiles;
pub mod news;
pub mod pacmanlog;
pub mod restart;

use crate::runner::{RunOpts, Runner, DEFAULT_MAX_OUTPUT};
use crate::worker::{self, Flight};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The background check runs at most this often.
pub const EVERY_S: i64 = 6 * 3600;
/// The first background check waits this long after start-up.
pub const FIRST_AFTER_S: i64 = 300;
/// Updates that have waited, or a last update that is older than this, are worth an Advice card.
pub const WAITED_DAYS: i64 = 14;
/// More rows than this are never kept (a damaged answer must not fill memory).
const MAX_ROWS: usize = 3000;
/// A check older than this no longer says that something is up to date.
pub const FRESH_S: i64 = 24 * 3600;
/// Longest wait for Flatpak's local lists, and for its app shops to answer.
const FLATPAK_LOCAL: Duration = Duration::from_secs(20);
const FLATPAK_SHOPS: Duration = Duration::from_secs(60);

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
pub const COMMAND_FLATPAK: &str = "flatpak update";

/// The command to copy for what waits: the helper's when community packages wait, pacman's for the
/// system's own, Flatpak's after it (or alone). With nothing waiting it is pacman's.
pub fn command_for(repo: bool, helper: Option<&str>, flatpak: bool) -> String {
    let system = helper.or(if repo || !flatpak { Some(COMMAND_REPO) } else { None });
    match (system, flatpak) {
        (Some(s), true) => format!("{s} && {COMMAND_FLATPAK}"),
        (Some(s), false) => s.to_string(),
        (None, _) => COMMAND_FLATPAK.to_string(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Repo,
    Community,
    Flatpak,
}

/// How much a kind's last check can be relied on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Fresh,
    /// Checked, but more than a day ago.
    Old,
    Never,
    /// The latest try did not work.
    Failed,
    /// Something of this kind was installed, removed or put back to an older version since the check.
    Changed,
    /// Community packages are here, but neither paru nor yay is.
    NoTool,
}

/// One kind of update this PC has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct KindView {
    pub kind: Kind,
    /// The last check that worked.
    pub at: Option<i64>,
    pub state: State,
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

/// Community (AUR) updates through the helper's (paru or yay) read-only query. Only "Check now" runs this.
pub fn run_paru(runner: &dyn Runner, paru: &Path) -> Result<Vec<Update>, String> {
    let argv: Vec<String> = vec![paru.to_string_lossy().into_owned(), "-Qua".into()];
    match runner.run_c_locale(&argv) {
        Err(e) => Err(format!("{} could not be run ({})", helper_name(paru), e.kind())),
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

fn helper_name(path: &Path) -> &'static str {
    if path.file_name().is_some_and(|n| n == "yay") {
        "yay"
    } else {
        "paru"
    }
}

/// The installed packages that come from outside the system's own repositories (a local look, nothing is
/// sent); `None` when that cannot be told.
fn foreign_names(runner: &dyn Runner) -> Option<HashSet<String>> {
    let o = runner.run_c_locale(&["/usr/bin/pacman".to_string(), "-Qmq".to_string()]).ok()?;
    match o.status {
        0 => Some(String::from_utf8_lossy(&o.stdout).split_whitespace().map(String::from).collect()),
        1 if o.stdout.is_empty() && o.stderr.is_empty() => Some(HashSet::new()),
        _ => None,
    }
}

/// What pacman's settings hold back (`IgnorePkg`, `IgnoreGroup`): the check tools leave these out without a
/// word. A plain name counts only when that package is installed (when that can be told).
fn held_back(runner: &dyn Runner, installed: Option<&HashMap<String, String>>) -> Vec<String> {
    let ask = |key: &str| runner.run_c_locale(&["/usr/bin/pacman-conf".to_string(), key.to_string()]).ok().filter(|o| o.status == 0).map(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().take(100).map(String::from).collect::<Vec<_>>()).unwrap_or_default();
    let mut out: Vec<String> = ask("IgnorePkg").into_iter().filter(|p| p.contains(['*', '?', '[']) || installed.is_none_or(|i| i.contains_key(p))).collect();
    out.extend(ask("IgnoreGroup").into_iter().map(|g| format!("group {g}")));
    out
}

// ---- Flatpak ----

/// What waits in Flatpak: apps by name, and how many shared parts (runtimes and the like).
#[derive(Debug, Default, PartialEq)]
pub struct Flat {
    pub apps: Vec<Update>,
    pub shared: usize,
    /// Their names, to tell how long each has waited.
    pub shared_ids: Vec<String>,
}

/// One Flatpak command with a time limit. A line starting "error:" is a failure even with exit 0.
fn flatpak_text(runner: &dyn Runner, args: &[&str], timeout: Duration) -> std::io::Result<String> {
    let argv: Vec<String> = std::iter::once("flatpak").chain(args.iter().copied()).map(String::from).collect();
    let env = [("LC_ALL", "C")];
    let opts = RunOpts { stdin: &[], cwd: None, env: &env, clear_env: false, timeout, cancel: None, max_output: DEFAULT_MAX_OUTPUT };
    let o = runner.run_with(&argv, &opts)?;
    if o.status != 0 || String::from_utf8_lossy(&o.stderr).lines().any(|l| l.starts_with("error:")) {
        return Err(std::io::Error::other("flatpak did not answer"));
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// `None`: no Flatpak, or no app shop set up. `Some(Err)`: it could not be checked.
pub fn check_flatpak(runner: &dyn Runner) -> Option<Result<Flat, ()>> {
    match flatpak_text(runner, &["remotes", "--columns=name"], FLATPAK_LOCAL) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => return Some(Err(())),
        Ok(t) if t.trim().is_empty() => return None,
        Ok(_) => {}
    }
    let answer = flatpak_text(runner, &["list", "--app", "--columns=application,name"], FLATPAK_LOCAL).and_then(|apps| {
        let waiting = flatpak_text(runner, &["remote-ls", "--updates", "--columns=application,version,origin"], FLATPAK_SHOPS)?;
        Ok(parse_flatpak(&waiting, &crate::apps::flatpak::parse(&apps)))
    });
    Some(answer.map_err(|_| ()))
}

/// Tab-separated `application, version (may be empty), origin`, one line per ref.
pub fn parse_flatpak(text: &str, installed: &[crate::apps::flatpak::FlatApp]) -> Flat {
    let mut out = Flat::default();
    let mut seen: Vec<&str> = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let [id, version, _origin] = f[..] else { continue };
        if !name_ok_id(id) {
            continue;
        }
        match installed.iter().find(|a| a.id == id) {
            Some(app) if !seen.contains(&id) && out.apps.len() < MAX_ROWS => {
                seen.push(id);
                let clean = |s: &str| s.chars().filter(|c| !c.is_control()).take(100).collect::<String>();
                out.apps.push(Update { name: clean(&app.name), old: String::new(), new: clean(version.trim()), kind: Kind::Flatpak });
            }
            Some(_) => {}
            None => {
                if out.shared < MAX_ROWS {
                    out.shared += 1;
                    out.shared_ids.push(id.to_string());
                }
            }
        }
    }
    out
}

fn name_ok_id(n: &str) -> bool {
    !n.is_empty() && n.len() <= 200 && n.contains('.') && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// The installed packages and their versions, from the folder names of the package database
/// (`name-version-release`); `None` when it cannot be read.
fn installed_versions(db: &Path) -> Option<HashMap<String, String>> {
    let mut out = HashMap::new();
    for e in std::fs::read_dir(db).ok()?.flatten() {
        let dir = e.file_name().to_string_lossy().into_owned();
        let Some((rest, rel)) = dir.rsplit_once('-') else { continue };
        let Some((name, ver)) = rest.rsplit_once('-') else { continue };
        out.insert(name.to_string(), format!("{ver}-{rel}"));
    }
    (!out.is_empty()).then_some(out)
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
    /// When each waiting update was first seen, so that taking turns never adds up to a long wait.
    first_seen: HashMap<(Kind, String), i64>,
    last_update: Option<i64>,
    last_full_update: Option<i64>,
    /// The package log's size and time when the list and the dates were last held against it.
    log_stamp: Option<(u64, i64)>,
    /// The community packages this PC has (`None`: not looked, or it could not be told).
    foreign: Option<HashSet<String>>,
    /// What pacman's settings hold back.
    held: Vec<String>,
    /// Downgrades the package log tells of.
    downgrades: Vec<(i64, String)>,
    /// Flatpak: whether this PC has it (with an app shop), what waits, and how the last try went.
    flatpak_here: bool,
    flatpak_at: Option<i64>,
    flatpak: Flat,
    flatpak_failed: bool,
    flatpak_changed: bool,
}

impl Cache {
    fn waiting(&self) -> usize {
        self.repo.len() + self.community.len() + self.flatpak.apps.len() + self.flatpak.shared
    }

    /// The waiting rows of one kind, by name.
    fn names(&self, kind: Kind) -> Vec<&String> {
        match kind {
            Kind::Repo => self.repo.iter().map(|u| &u.name).collect(),
            Kind::Community => self.community.iter().map(|u| &u.name).collect(),
            Kind::Flatpak => self.flatpak.apps.iter().map(|u| &u.name).chain(&self.flatpak.shared_ids).collect(),
        }
    }

    /// A kind was just checked: what no longer waits is forgotten, what is new is noted.
    fn note_seen(&mut self, kind: Kind, now_s: i64) {
        let names: HashSet<String> = self.names(kind).into_iter().cloned().collect();
        self.first_seen.retain(|(k, n), _| *k != kind || names.contains(n));
        for n in names {
            self.first_seen.entry((kind, n)).or_insert(now_s);
        }
    }

    /// The oldest first sighting among what waits now.
    fn waiting_since(&self) -> Option<i64> {
        [Kind::Repo, Kind::Community, Kind::Flatpak].into_iter().flat_map(|k| self.names(k).into_iter().filter_map(move |n| self.first_seen.get(&(k, n.clone())).copied())).min()
    }

    /// Whether the log shows a downgrade of this kind's packages after its check (when it cannot be told
    /// which kind a package is, both count).
    fn downgraded_since(&self, kind: Kind, at: Option<i64>) -> bool {
        kind != Kind::Flatpak && at.is_some_and(|at| self.downgrades.iter().any(|(t, name)| *t > at && self.foreign.as_ref().is_none_or(|f| f.contains(name) == (kind == Kind::Community))))
    }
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
    /// Whether a paru or yay query is possible on this machine ("Check now" then covers community packages).
    pub paru: bool,
    /// Which of the two it is.
    pub helper: Option<String>,
    /// Flatpak shared parts waiting (apps are rows of `updates`).
    pub shared_parts: usize,
    /// What pacman's settings hold back: never looked at.
    pub held: Vec<String>,
    /// Every kind this PC has, and how far its last check can be relied on.
    pub kinds: Vec<KindView>,
}

/// What Advice needs.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateFact {
    pub count: usize,
    /// How many of them are community packages (their command is the helper's, not pacman's).
    pub community: usize,
    pub waiting_since: Option<i64>,
    pub last_update_s: Option<i64>,
    /// The command to copy.
    pub command: String,
}

type DetailLog = Arc<dyn Fn(i64, &str) + Send + Sync>;

pub struct Updates {
    runner: Arc<dyn Runner>,
    log_path: PathBuf,
    paru_path: PathBuf,
    yay_path: Option<PathBuf>,
    /// Where Flatpak installs (to notice changes); `None`: Flatpak is not looked at.
    flatpak_dirs: Option<Vec<PathBuf>>,
    foreign_probe: bool,
    pacman_db: PathBuf,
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
        Updates { runner, log_path, paru_path, yay_path: None, flatpak_dirs: None, foreign_probe: false, pacman_db: PathBuf::new(), cache: Mutex::new(Cache::default()), pace: Mutex::new(Pace::default()), flight: Arc::new(AtomicBool::new(false)), gate_busy: Arc::new(|| false), started: Mutex::new(None), detail_log: Arc::new(|_, _| {}) }
    }

    pub fn with_yay(mut self, path: PathBuf) -> Updates {
        self.yay_path = Some(path);
        self
    }

    /// Looks at Flatpak too; `dirs` are its installation folders.
    pub fn with_flatpak(mut self, dirs: Vec<PathBuf>) -> Updates {
        self.flatpak_dirs = Some(dirs);
        self
    }

    /// Looks whether this PC has community packages at all.
    pub fn with_foreign_probe(mut self) -> Updates {
        self.foreign_probe = true;
        self
    }

    /// The package database folder, so that installed updates leave the list.
    pub fn with_pacman_db(mut self, db: PathBuf) -> Updates {
        self.pacman_db = db;
        self
    }

    /// The community helper that is here: paru first, else yay.
    fn helper(&self) -> Option<&Path> {
        [Some(&self.paru_path), self.yay_path.as_ref()].into_iter().flatten().map(PathBuf::as_path).find(|p| p.exists())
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
        let community = self.helper().filter(|_| with_community).map(|h| run_paru(&*self.runner, h));
        let flatpak = self.flatpak_dirs.is_some().then(|| check_flatpak(&*self.runner));
        let probe = self.foreign_probe.then(|| (foreign_names(&*self.runner), held_back(&*self.runner, installed_versions(&self.pacman_db).as_ref())));
        *lock(&self.started) = None;
        let log = pacmanlog::read_tail(&self.log_path, pacmanlog::TAIL_BYTES).map(|t| pacmanlog::parse_log(&t));
        let mut c = lock(&self.cache);
        let (repo_ok, community_ok) = (repo.is_ok(), matches!(community, Some(Ok(_))));
        let flatpak_ok = matches!(flatpak, Some(Some(Ok(_))));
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
        match flatpak {
            Some(Some(Ok(found))) => {
                c.flatpak_here = true;
                c.flatpak_at = Some(now_s);
                c.flatpak = found;
                c.flatpak_failed = false;
                c.flatpak_changed = false;
            }
            Some(Some(Err(()))) => {
                c.flatpak_here = true;
                c.flatpak_failed = true;
            }
            Some(None) => {
                (c.flatpak_here, c.flatpak_at, c.flatpak_failed, c.flatpak_changed) = (false, None, false, false);
                c.flatpak = Flat::default();
            }
            None => {}
        }
        if let Some((foreign, held)) = probe {
            if foreign.as_ref().is_some_and(HashSet::is_empty) {
                c.community.clear();
                c.community_note = None;
            }
            (c.foreign, c.held) = (foreign, held);
        }
        for (kind, ok) in [(Kind::Repo, repo_ok), (Kind::Community, community_ok), (Kind::Flatpak, flatpak_ok)] {
            if ok {
                c.note_seen(kind, now_s);
            }
        }
        if let Some(l) = log {
            c.last_update = l.last_upgrade;
            c.last_full_update = l.last_full_update;
        }
        // Something may have been installed while the check ran: the next look holds the list against the log.
        c.log_stamp = None;
    }

    /// Cheap: the package log's size and time, and Flatpak's change marks. Only when the log changed is it
    /// read again, and rows whose package is no longer at the listed old version leave the list.
    fn refresh(&self) {
        let stamp = pacmanlog::stamp_of(&self.log_path);
        if stamp != lock(&self.cache).log_stamp {
            let log = pacmanlog::read_tail(&self.log_path, pacmanlog::TAIL_BYTES).map(|t| pacmanlog::parse_log(&t));
            let installed = installed_versions(&self.pacman_db);
            let mut c = lock(&self.cache);
            c.log_stamp = stamp;
            if let Some(l) = log {
                c.last_update = l.last_upgrade;
                c.last_full_update = l.last_full_update;
                c.downgrades = l.downgrades;
            }
            if let Some(now) = installed {
                c.repo.retain(|u| now.get(&u.name) == Some(&u.old));
                c.community.retain(|u| now.get(&u.name) == Some(&u.old));
            }
        }
        // Flatpak touches `.changed` in its folder whenever it installs, updates or removes something.
        let changed = self.flatpak_dirs.iter().flatten().filter_map(|d| pacmanlog::stamp_of(&d.join(".changed"))).map(|(_, t)| t).max();
        let mut c = lock(&self.cache);
        if changed.is_some_and(|t| c.flatpak_at.is_some_and(|at| t > at)) {
            c.flatpak_at = None;
            c.flatpak = Flat::default();
            c.flatpak_changed = true;
        }
    }

    pub fn view(&self, now_s: i64) -> View {
        // The list and the last update follow the package log, the same source the news card uses for
        // "since your last full system update": the two boxes never disagree.
        self.refresh();
        let helper = self.helper().map(helper_name);
        let c = lock(&self.cache);
        let mut updates = c.repo.clone();
        updates.extend(c.community.iter().cloned());
        updates.extend(c.flatpak.apps.iter().cloned());
        let flatpak_waits = c.flatpak.apps.len() + c.flatpak.shared > 0;
        let command = command_for(!c.repo.is_empty(), helper.filter(|_| !c.community.is_empty()), flatpak_waits);
        let state = |kind: Kind, failed: bool, at: Option<i64>| match at {
            _ if failed => State::Failed,
            _ if c.downgraded_since(kind, at) => State::Changed,
            None => State::Never,
            Some(t) if now_s - t > FRESH_S => State::Old,
            Some(_) => State::Fresh,
        };
        let mut kinds = vec![KindView { kind: Kind::Repo, at: c.repo_at, state: state(Kind::Repo, c.error.is_some(), c.repo_at) }];
        if c.foreign.as_ref().map_or(helper.is_some(), |f| !f.is_empty()) {
            let s = if helper.is_none() { State::NoTool } else { state(Kind::Community, c.community_note.is_some(), c.community_at) };
            kinds.push(KindView { kind: Kind::Community, at: c.community_at, state: s });
        }
        if c.flatpak_here {
            let s = if c.flatpak_changed && !c.flatpak_failed { State::Changed } else { state(Kind::Flatpak, c.flatpak_failed, c.flatpak_at) };
            kinds.push(KindView { kind: Kind::Flatpak, at: c.flatpak_at, state: s });
        }
        View {
            checked_at: c.repo_at,
            updates,
            error: c.error.clone(),
            community_at: c.community_at,
            community_note: c.community_note.clone(),
            days_since: c.last_full_update.map(|t| crate::timeutil::days_ago(t, now_s, &crate::timeutil::local_offset_s)),
            last_update_s: c.last_full_update,
            command,
            paru: helper.is_some(),
            helper: helper.map(String::from),
            shared_parts: c.flatpak.shared,
            held: c.held.clone(),
            kinds,
        }
    }

    /// The facts the "updates have waited" rule reads; `None` until a check has worked.
    pub fn fact(&self, now_s: i64) -> Option<UpdateFact> {
        let command = self.view(now_s).command;
        let c = lock(&self.cache);
        (c.repo_at.is_some() || c.community_at.is_some() || c.flatpak_at.is_some()).then(|| UpdateFact { count: c.waiting(), community: c.community.len(), waiting_since: c.waiting_since(), last_update_s: c.last_full_update, command })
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
