//! "Try again" for a service that failed. The window gets the list and gives back only a name out of it; the service is
//! read again before the question and once more before the start, and only what is still failed and may be started is.
//! It is started, not restarted: for a failed service that is the same, but one that came up by itself in the meantime
//! is never stopped. The start does not wait; for a few seconds Lunaris then looks how it went and says that.

pub mod sets_off;
pub mod which;

use crate::actionlog::{self, ActionEntry};
use crate::elevate::{self, Outcome};
use crate::gate::{self, GateRefusal, PromptGate};
use crate::paths::Paths;
use crate::runner::{Output, Runner};
use serde::Serialize;
use sets_off::{How, Units};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use which::{Around, May, Unit};

pub const ACTION: &str = "service-start";
/// The line written before the work; the one that says how it went follows (see `changes::actions`).
pub const ASKED: &str = "Asked the system to start it again";

const TOKEN_LIFE: Duration = Duration::from_secs(120);
const MAX_PENDING: usize = 8;
const QUERY: Duration = Duration::from_secs(10);
pub const LOOK_EVERY: Duration = Duration::from_millis(500);
/// Eight seconds in all; one that stays up for five of them counts as running.
const LOOKS: u32 = 16;
const UP_LOOKS: u32 = 10;
const LINE_MAX: usize = 240;

const GONE: &str = "It is no longer on the list of failed services, so nothing was started.";
const CHANGED: &str = "Something about this service changed since the question, so nothing was started. Look again.";
const EXPIRED: &str = "That question has expired, so nothing was started. Press “Try again” once more.";
const BUSY: &str = "Lunaris is still starting another service. Wait a moment.";
/// Added when the system's mark was cleared and the start did not follow: the list of failed services has lost it then.
const STILL_OFF: &str = "The mark that held it back is cleared, but it is still off.";
const NOT_MET: &str = "The system did not start it, because a condition in its settings is not met right now.";
const BAD_NAME: &str = "That service has a name Lunaris will not hand to the system.";

/// What is read of a unit. Every one of these decides something in `which`, or in the watch after the start.
const PROPS: &str = "Id,Names,Description,LoadState,ActiveState,SubState,Result,Type,Transient,CanStart,RefuseManualStart,DefaultDependencies,Conflicts,ConflictedBy,Triggers,TriggeredBy,RequiredBy,WantedBy,UpheldBy,BoundBy,Requires,Requisite,BindsTo,Wants,Upholds,ConsistsOf,RequisiteOf,PropagatesStopTo,RemainAfterExit,OnFailure,OnSuccess,OnFailureJobMode,OnSuccessJobMode,OnSuccesJobMode,FailureAction,SuccessAction,StartLimitAction,JobTimeoutAction,StartLimitIntervalUSec,InvocationID,StateChangeTimestampMonotonic,ConditionTimestampMonotonic,ConditionResult,NRestarts,Job,ExecMainCode,ExecMainStatus,ExecStart,Listen";

/// The characters systemd allows in a unit's name, and an ending it knows. A name goes to `systemctl` as one argument
/// after `--`, never through a shell.
pub fn valid_name(n: &str) -> bool {
    n.len() <= 255
        && n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'_' | b'.' | b'\\' | b'@'))
        && !n.starts_with(['-', '.'])
        && n.rsplit_once('.').is_some_and(|(stem, kind)| !stem.is_empty() && matches!(kind, "service" | "socket" | "timer" | "path" | "mount" | "automount" | "swap" | "target" | "scope" | "slice" | "device"))
}

fn systemctl(system: bool, rest: &[&str], names: &[String]) -> Vec<String> {
    let head: &[&str] = if system { &["systemctl"] } else { &["systemctl", "--user"] };
    head.iter().chain(rest).map(|s| s.to_string()).chain(["--".to_string()]).chain(names.iter().cloned()).collect()
}

/// What the owner's own service manager is asked to do. The system's goes through `elevate`.
fn own_argv(what: Step, name: &str) -> Vec<String> {
    let rest: &[&str] = match what {
        Step::Reset => &["reset-failed"],
        Step::Start => &["--no-block", "start"],
    };
    systemctl(false, rest, &[name.to_string()])
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// The system refuses a start for a while after too many of them, until this is said.
    Reset,
    Start,
}

fn step_argv(system: bool, what: Step, name: &str) -> Result<Vec<String>, String> {
    if !system {
        return Ok(own_argv(what, name));
    }
    match what {
        Step::Reset => elevate::service_reset(name),
        Step::Start => elevate::service_start(name),
    }
    .map_err(|_| BAD_NAME.to_string())
}

/// Asks for every unit the manager knows. The only pattern that is ever handed over, and only to look.
const EVERY: &str = "*";

/// None when the system's answer could not be had, or does not have every unit that was asked for.
fn show(runner: &dyn Runner, system: bool, names: &[String]) -> Option<Vec<Unit>> {
    if names.is_empty() {
        return Some(vec![]);
    }
    let out = runner.run_c_timeout(&systemctl(system, &["show", "--all", "--no-pager", "-p", PROPS], names), QUERY).ok()?;
    let units = Unit::parse(&String::from_utf8_lossy(&out.stdout), system);
    names.iter().all(|n| n == EVERY || units.iter().any(|u| u.is(n))).then_some(units)
}

/// Every unit, and with them all that a start of these would set off: one that was not loaded brings names along that
/// the first answer does not have.
fn everything(runner: &dyn Runner, system: bool, names: &[String]) -> Option<Units> {
    let mut units = Units::default();
    let mut ask: Vec<String> = std::iter::once(EVERY.to_string()).chain(names.iter().cloned()).collect();
    for _ in 0..5 {
        units.add(show(runner, system, &ask)?);
        ask = names.iter().filter_map(|n| units.get(n)).flat_map(|u| sets_off::sets_off(&units, u).unseen).filter(|n| valid_name(n)).collect();
        ask.sort();
        ask.dedup();
        if ask.is_empty() {
            break;
        }
    }
    Some(units)
}

struct Facts {
    unit: Unit,
    may: May,
    note: Option<String>,
    goes_with: GoesWith,
}

/// What the question names besides the service: what comes along, what follows a good end, what follows a failure.
#[derive(Clone, Debug, Default, PartialEq)]
struct GoesWith([Vec<String>; 3]);

impl GoesWith {
    /// Whether everything here was there as well.
    fn within(&self, asked: &GoesWith) -> bool {
        self.0.iter().zip(&asked.0).all(|(now, then)| now.iter().all(|x| then.contains(x)))
    }
}

/// "Example mail (example-mail.service)": its words for itself can be anything, its name cannot.
fn full_name(u: &Unit) -> String {
    let (title, id) = (u.title(), u.get("Id"));
    if title == crate::changes::unit_label(id) { id.to_string() } else { format!("{title} ({id})") }
}

/// Everything about these units that decides whether they may be started. None when it could not be read.
fn facts(runner: &dyn Runner, root: &Path, system: bool, names: &[String]) -> Option<Vec<Facts>> {
    if names.is_empty() {
        return Some(vec![]);
    }
    let units = everything(runner, system, names)?;
    let online = crate::sample::net::has_default_route(root);
    let one = |n: &String| {
        let u = units.get(n)?;
        let sets = sets_off::sets_off(&units, u);
        let (behind, starters) = (units.of(u, &["Triggers"]), units.of(u, &["TriggeredBy"]));
        let around = Around {
            online,
            would_stop: sets.stops.iter().map(|x| full_name(x)).collect(),
            with: sets.starts.iter().filter(|x| !x.everyday).map(|x| x.unit.clone()).collect(),
            unseen: !sets.unseen.is_empty(),
        };
        // A group is not named: what it brings along is.
        let named = |how: How| sets.starts.iter().filter(|x| x.how == how && !x.unit.get("Id").ends_with(".target")).map(|x| full_name(x.unit)).collect();
        // One that comes along by itself is no reason to say that it is still missing.
        let starters: Vec<&Unit> = starters.into_iter().filter(|x| !sets.starts.iter().any(|s| s.how == How::Along && s.unit.is(x.get("Id")))).collect();
        Some(Facts { unit: u.clone(), may: which::may(u, &behind, &around), note: note(u, &behind, &starters), goes_with: GoesWith([How::Along, How::Then, How::Failed].map(named)) })
    };
    names.iter().map(one).collect()
}

/// What is worth knowing about why it stopped: "started too often" is not the same as failing, and one that sets off
/// another one often only stopped because of that one.
fn note(u: &Unit, behind: &[&Unit], starters: &[&Unit]) -> Option<String> {
    let failed = |x: &&&Unit| x.get("ActiveState") == "failed";
    let too_often = |x: &Unit| x.get("Result") == "start-limit-hit";
    if let Some(what) = which::watches(u.get("Id")) {
        let b = behind.iter().find(failed).or(behind.first())?;
        let t = b.title();
        return Some(if matches!(u.get("Result"), "unit-start-limit-hit" | "service-start-limit-hit") || (failed(&b) && too_often(b)) {
            format!("{what} and starts “{t}”. That one was started too often in a short time, so the system stopped both. If it happens again, this stops again too.")
        } else if failed(&b) {
            format!("{what} and starts “{t}”. That one has failed as well, so look at it first.")
        } else if u.get("Result") == "trigger-limit-hit" {
            format!("{what} and starts “{t}”. It was set off too often in a short time.")
        } else {
            format!("{what} and starts “{t}”.")
        });
    }
    let mut say = vec![];
    if too_often(u) {
        let ended_well = u.get("ExecMainCode") == "1" && u.get("ExecMainStatus") == "0";
        say.push(format!("It was started too often in a short time, so the system stopped trying.{}", if ended_well { " Its last run itself ended without an error." } else { "" }));
    }
    if let Some(s) = starters.iter().find(failed) {
        say.push(format!("What starts it by itself ({}) has failed too. Until that one is started again as well, it does not run by itself.", s.get("Id")));
    }
    (!say.is_empty()).then(|| say.join(" "))
}

/// One failed unit, for the list on the page.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    pub scope: &'static str,
    pub name: String,
    pub title: String,
    /// Lunaris cleared its mark and it was not started since: it is off, and only Lunaris still knows that it failed.
    pub cleared: bool,
    /// Whether "Try again" is there.
    pub offer: bool,
    /// Why it is not.
    pub why_not: Option<String>,
    pub note: Option<String>,
}

fn word(system: bool) -> &'static str {
    if system { "system" } else { "user" }
}

/// The question before the start.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Question {
    pub token: String,
    pub scope: &'static str,
    pub name: String,
    pub title: String,
    /// What can happen when it starts, if anything.
    pub warning: Option<String>,
    pub note: Option<String>,
    /// What else the system may start: along with it, after a run without an error, and after a failure.
    pub along: Vec<String>,
    pub then: Vec<String>,
    pub on_failure: Vec<String>,
    /// It was started too often a moment ago: that is cleared first.
    pub reset: bool,
    /// How often the password is asked.
    pub prompts: u8,
    pub commands: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Went {
    Running,
    Finished,
    FailedAgain,
    Starting,
    /// The system looked at its conditions and left it out.
    LeftOut,
    /// Not started: something it needs is missing or failed.
    Blocked,
    NotSeen,
    PromptClosed,
    NoPassword,
    Refused,
}

/// How it went, in words. `line` is the last useful line of its log when it failed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Answer {
    pub went: Went,
    pub text: String,
    pub line: Option<String>,
}

fn answer(went: Went, text: impl Into<String>) -> Answer {
    Answer { went, text: text.into(), line: None }
}

struct Pending {
    system: bool,
    name: String,
    may: May,
    goes_with: GoesWith,
    at: Instant,
}

/// A service whose mark Lunaris cleared. `run`: its last run then, so that one that ran since is told apart.
#[derive(Clone)]
struct Cleared {
    system: bool,
    name: String,
    run: String,
}

impl Cleared {
    fn is(&self, system: bool, name: &str) -> bool {
        self.system == system && self.name == name
    }
    /// Without its mark the system may put a unit out of its memory; read again, it has no last run at all.
    fn still_off(&self, u: &Unit) -> bool {
        u.get("LoadState") == "loaded" && u.get("ActiveState") == "inactive" && (u.get("InvocationID").is_empty() || u.get("InvocationID") == self.run)
    }
}

pub struct Again {
    gate: PromptGate,
    pending: Mutex<HashMap<String, Pending>>,
    /// One start at a time, the look afterwards included.
    going: Mutex<()>,
    cleared: Mutex<Vec<Cleared>>,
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

/// Microseconds since the PC started, on the clock systemd's own time stamps are of.
fn since_start_us() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: fills the struct it is given, which lives for the call.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1_000_000 + t.tv_nsec as u64 / 1000
}

impl Again {
    pub fn new(gate: PromptGate) -> Again {
        Again { gate, pending: Mutex::default(), going: Mutex::default(), cleared: Mutex::default() }
    }

    fn forget(&self, system: bool, name: &str) {
        lock(&self.cleared).retain(|c| !c.is(system, name));
    }

    /// What may be done about each unit that is failed now, or that Lunaris took off that list without getting it to
    /// start. A manager that does not answer has no rows here, so the page shows its services without a button.
    pub fn look(&self, runner: &dyn Runner, root: &Path) -> Vec<Row> {
        let one = |system: bool| -> Vec<Row> {
            let Some(failed) = crate::logs::failed_scope(runner, word(system)) else { return vec![] };
            let mut names: Vec<String> = failed.into_iter().map(|u| u.name).filter(|n| valid_name(n)).collect();
            let listed = names.len();
            names.iter().for_each(|n| self.forget(system, n));
            let cleared: Vec<Cleared> = lock(&self.cleared).iter().filter(|c| c.system == system).cloned().collect();
            names.extend(cleared.iter().map(|c| c.name.clone()));
            let row = |(i, (name, f)): (usize, (String, Facts))| {
                let mine = i.checked_sub(listed).map(|i| &cleared[i]);
                if mine.is_some_and(|c| !c.still_off(&f.unit)) {
                    self.forget(system, &name);
                    return None;
                }
                let why_not = if let May::No(why) = f.may { Some(why) } else { None };
                let note = [mine.map(|_| format!("It failed earlier. {STILL_OFF}")), f.note].into_iter().flatten().collect::<Vec<_>>().join(" ");
                Some(Row { scope: word(system), title: f.unit.title(), name, cleared: mine.is_some(), offer: why_not.is_none(), why_not, note: (!note.is_empty()).then_some(note) })
            };
            facts(runner, root, system, &names).map_or(vec![], |all| names.into_iter().zip(all).enumerate().filter_map(row).collect())
        };
        [true, false].into_iter().flat_map(one).collect()
    }

    /// The unit, if it is failed right now, or off since Lunaris cleared its mark, and may be started.
    fn check(&self, runner: &dyn Runner, root: &Path, system: bool, name: &str) -> Result<Facts, String> {
        if !valid_name(name) {
            return Err(GONE.into());
        }
        let listed = crate::logs::failed_scope(runner, word(system)).ok_or("The list of failed services could not be read, so nothing was started.")?.iter().any(|u| u.name == name);
        let mine = lock(&self.cleared).iter().find(|c| c.is(system, name)).cloned();
        if !listed && mine.is_none() {
            return Err(GONE.into());
        }
        let f = facts(runner, root, system, &[name.to_string()]).and_then(|mut v| v.pop()).ok_or("The system could not say what this service is, so nothing was started.")?;
        if !listed && !mine.is_some_and(|c| c.still_off(&f.unit)) {
            self.forget(system, name);
            return Err(GONE.into());
        }
        match &f.may {
            May::No(why) => Err(why.clone()),
            _ => Ok(f),
        }
    }

    pub fn ask(&self, scope: &str, name: &str, runner: &dyn Runner, root: &Path) -> Result<Question, String> {
        let system = match scope {
            "system" => true,
            "user" => false,
            _ => return Err(GONE.into()),
        };
        let f = self.check(runner, root, system, name)?;
        let reset = which::held_back(&f.unit, since_start_us());
        let steps: Vec<Step> = if reset { vec![Step::Reset, Step::Start] } else { vec![Step::Start] };
        let commands = steps.iter().map(|s| step_argv(system, *s, name).map(|a| a.join(" "))).collect::<Result<Vec<_>, _>>()?;
        let token = token().ok_or("Lunaris could not make a safe request code, so it will not start anything.")?;
        let mut g = lock(&self.pending);
        g.retain(|_, p| p.at.elapsed() < TOKEN_LIFE);
        if g.len() >= MAX_PENDING {
            return Err("Too many pending requests. Try again in a moment.".into());
        }
        g.insert(token.clone(), Pending { system, name: name.into(), may: f.may.clone(), goes_with: f.goes_with.clone(), at: Instant::now() });
        let GoesWith([along, then, on_failure]) = f.goes_with;
        Ok(Question {
            token,
            scope: word(system),
            name: name.into(),
            title: f.unit.title(),
            warning: if let May::Careful(w) = f.may { Some(w) } else { None },
            note: f.note,
            along,
            then,
            on_failure,
            reset,
            prompts: if system { commands.len() as u8 } else { 0 },
            commands,
        })
    }

    /// Takes the token (good once), looks at everything again, starts it and says how it went. Blocking: for a worker
    /// thread. `wait` pauses between two looks.
    pub fn start(&self, tok: &str, runner: &dyn Runner, root: &Path, p: &Paths, wait: &dyn Fn()) -> Result<Answer, String> {
        let asked = lock(&self.pending).remove(tok).filter(|p| p.at.elapsed() < TOKEN_LIFE).ok_or(EXPIRED)?;
        let _one = match self.going.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return Err(BUSY.into()),
        };
        let (system, name) = (asked.system, asked.name.as_str());
        // Held only for the commands that can show a password window: the look afterwards needs none.
        let guard = if system {
            Some(self.gate.try_begin(gate::SERVICE).map_err(|r| match r {
                GateRefusal::Closing => crate::lifecycle::CLOSING.to_string(),
                GateRefusal::Busy(h) => gate::busy_text(h),
            })?)
        } else {
            None
        };
        let f = self.check(runner, root, system, name)?;
        if f.may != asked.may || !f.goes_with.within(&asked.goes_with) {
            return Err(CHANGED.into());
        }
        let target = format!("{} ({name})", f.unit.title());
        let log = |ok: bool, message: &str| {
            let _ = actionlog::append(p, &ActionEntry { time: crate::now_s(), action: ACTION.into(), target: target.clone(), freed_bytes: 0, ok, message: message.into() });
        };
        let done = |a: Answer| {
            log(matches!(a.went, Went::Running | Went::Finished | Went::Starting), &a.text);
            Ok(a)
        };
        let run = |step: Step, cleared: bool| -> Result<(), Answer> { went_through(runner, system, &step_argv(system, step, name).map_err(|e| answer(Went::Refused, e))?, p, cleared) };
        let mut cleared = false;
        let mut before = f.unit;
        if which::held_back(&before, since_start_us()) {
            if let Err(a) = run(Step::Reset, false) {
                return done(a);
            }
            // From here on the list of failed services does not have it. Whatever comes next, it is not lost.
            cleared = true;
            self.forget(system, name);
            lock(&self.cleared).push(Cleared { system, name: name.into(), run: before.get("InvocationID").into() });
            // That alone changes its state, which must not pass for the start.
            before = show(runner, system, &[name.to_string()]).and_then(|mut v| v.pop()).unwrap_or(before);
        }
        let from_us = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as i64);
        if let Err(a) = run(Step::Start, cleared) {
            return done(a);
        }
        log(true, ASKED);
        drop(guard);
        let (went, again) = watch(runner, &before, name, wait);
        let a = match went {
            Went::Running if which::watches(name).is_some() => {
                let behind: Vec<String> = before.list("Triggers").filter(|n| valid_name(n)).map(String::from).collect();
                let failed = show(runner, system, &behind).unwrap_or_default().into_iter().find(|b| b.get("ActiveState") == "failed");
                answer(went, failed.map_or("It is on again.".into(), |b| format!("It is on again. What it starts, “{}”, is on the list of failed services.", b.title())))
            }
            Went::Running => answer(went, "It is running again."),
            Went::Finished => answer(went, "It did its work without an error."),
            Went::FailedAgain => Answer { line: last_line(runner, system, name, from_us), ..answer(went, if again { "It failed again, and the system keeps trying." } else { "It failed again." }) },
            Went::Starting => answer(went, "It is still starting. Look at this page again in a while."),
            Went::LeftOut => answer(went, still_off(NOT_MET, cleared)),
            Went::Blocked => Answer { line: last_line(runner, system, name, from_us), ..answer(went, still_off("The system could not start it, because something it needs is missing or has failed.", cleared)) },
            _ => answer(Went::NotSeen, "The system was asked to start it, but Lunaris could not see how that went."),
        };
        done(a)
    }
}

fn still_off(say: &str, cleared: bool) -> String {
    if cleared { format!("{say} {STILL_OFF}") } else { say.to_string() }
}

/// Runs one step; an answer means it did not go through. `cleared`: the step before this one took the mark away.
fn went_through(runner: &dyn Runner, system: bool, argv: &[String], p: &Paths, cleared: bool) -> Result<(), Answer> {
    let not = |why: &str| if cleared { format!("{why}, so it was not started. {STILL_OFF}") } else { format!("{why}, so nothing was started.") };
    let ran = if system { runner.run_to_files(argv, &p.state_dir.join("run")) } else { runner.run_c_timeout(argv, QUERY) };
    let refused = |o: &Output| {
        let said = String::from_utf8_lossy(&o.stderr);
        answer(Went::Refused, format!("{} {}", still_off("The system did not start it.", cleared), crate::apps::clean_text(&said, LINE_MAX)).trim())
    };
    match ran {
        Err(_) => Err(answer(Went::Refused, still_off("The command could not be started.", cleared))),
        Ok(o) if system => match elevate::outcome(&o) {
            Outcome::Done => Ok(()),
            Outcome::Cancelled => Err(answer(Went::PromptClosed, not("The password window was closed"))),
            Outcome::NoAgent => Err(answer(Went::NoPassword, not("The password was not accepted, or no password window could be shown"))),
            Outcome::Failed(..) => Err(refused(&o)),
        },
        Ok(o) if o.status == 0 => Ok(()),
        Ok(o) => Err(refused(&o)),
    }
}

/// Looks at the unit until it is clear how the start went, or the time is over. The second value: the system keeps
/// starting it again by itself.
fn watch(runner: &dyn Runner, before: &Unit, name: &str, wait: &dyn Fn()) -> (Went, bool) {
    let restarts = |u: &Unit| u.get("NRestarts").parse::<u32>().unwrap_or(0);
    let (mut up, mut last, mut tries) = (0, Went::NotSeen, None);
    let mut tried_again = false;
    // A unit the system has put out of its memory: it can have done its work, or never have started.
    let blank = |u: &Unit| u.get("InvocationID").is_empty() && matches!(u.get("StateChangeTimestampMonotonic"), "" | "0");
    for _ in 0..LOOKS {
        wait();
        let Some(u) = show(runner, before.system(), &[name.to_string()]).and_then(|mut v| v.pop()) else { continue };
        if !matches!(u.get("Job"), "" | "0") {
            (up, last) = (0, Went::Starting);
            continue;
        }
        // The count starts at nothing with a start by hand; a manager that keeps the old one is no sign of a failure.
        let first = *tries.get_or_insert(if restarts(&u) == restarts(before) { restarts(before) } else { 0 });
        if restarts(&u) > first {
            (up, tried_again, tries) = (0, true, Some(restarts(&u)));
        }
        let new = |key: &str| u.get(key) != before.get(key);
        let ran = new("InvocationID");
        match u.get("ActiveState") {
            // The system looked at its conditions and left it as it was, which for a failed one is "failed".
            "failed" | "inactive" if !ran && u.get("ConditionResult") == "no" && new("ConditionTimestampMonotonic") => return (Went::LeftOut, false),
            "failed" if ran || new("StateChangeTimestampMonotonic") => return (Went::FailedAgain, false),
            "inactive" if ran && u.get("Result") == "success" => return (Went::Finished, false),
            "inactive" if ran => return (Went::FailedAgain, false),
            "inactive" if blank(before) && blank(&u) => return (Went::NotSeen, false),
            "failed" | "inactive" => return (Went::Blocked, false),
            // It failed, and the system waits a moment before it tries once more.
            "activating" if u.get("SubState").starts_with("auto-restart") => (up, last, tried_again) = (0, Went::Starting, true),
            "active" if u.get("SubState") == "exited" => return (Went::Finished, false),
            "active" | "reloading" | "refreshing" => {
                (up, last) = (up + 1, Went::Running);
                if up >= UP_LOOKS {
                    return (last, false);
                }
            }
            _ => (up, last) = (0, Went::Starting),
        }
    }
    if tried_again { (Went::FailedAgain, true) } else { (last, false) }
}

/// The last line this unit wrote since the start; of the system's own lines about it only one that says why.
fn last_line(runner: &dyn Runner, system: bool, name: &str, from_us: i64) -> Option<String> {
    let head: &[&str] = if system { &["journalctl"] } else { &["journalctl", "--user"] };
    let since = format!("@{}", from_us / 1_000_000);
    let argv: Vec<String> = head.iter().chain(&["-u", name, "--since", &since, "-n", "80", "--output=json", "--no-pager", "-q"]).map(|s| s.to_string()).collect();
    let out = runner.run_c_timeout(&argv, QUERY).ok()?;
    let lines = crate::logs::parse_journal(&out.stdout, 2000);
    let useful = |own: bool| {
        lines.iter().rev().filter(|l| l.time_us >= from_us && (l.source == "systemd") != own).find_map(|l| {
            let text = crate::apps::clean_text(&l.message, LINE_MAX);
            let says_why = own || text.contains("exited, code=") || text.contains("Failed at step") || text.contains("timed out") || text.contains("Dependency failed");
            (says_why && text.chars().any(char::is_alphanumeric)).then_some(text)
        })
    };
    useful(true).or_else(|| useful(false))
}

#[cfg(test)]
mod tests;
