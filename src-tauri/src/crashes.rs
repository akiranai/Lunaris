//! Program crashes, as recorded by systemd's `coredumpctl`.

use crate::config::State;
use crate::runner::Runner;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, PartialEq, Debug)]
pub struct Crash {
    /// "<time in microseconds>-<pid>": stable and unique.
    pub id: String,
    pub time_s: i64,
    /// Program path as recorded (may be empty when unknown).
    pub exe: String,
    /// Signal name, e.g. "SIGSEGV".
    pub signal: String,
}

/// The window gets the signal's words with the crash (`why`; none for a signal Lunaris has no words for).
impl Serialize for Crash {
    fn serialize<S: serde::Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut s = ser.serialize_struct("Crash", 5)?;
        s.serialize_field("id", &self.id)?;
        s.serialize_field("time_s", &self.time_s)?;
        s.serialize_field("exe", &self.exe)?;
        s.serialize_field("signal", &self.signal)?;
        s.serialize_field("why", &signal_words(&self.signal))?;
        s.end()
    }
}

impl Crash {
    /// Just the program's file name, for display.
    pub fn program(&self) -> &str {
        let n = self.exe.rsplit('/').next().unwrap_or("");
        if n.is_empty() {
            "a program"
        } else {
            n
        }
    }
}

#[derive(Deserialize)]
struct Row {
    time: i64,
    pid: i64,
    sig: Option<i64>,
    exe: Option<String>,
}

/// What a program was stopped with (the numbers are the ones of `signal(7)`), and what that means in plain words, as they
/// follow the program's name. The one list for "What changed" and for the Logs page.
const SIGNALS: [(i64, &str, &str); 14] = [
    (1, "SIGHUP", STOPPED),
    (2, "SIGINT", STOPPED),
    (3, "SIGQUIT", STOPPED),
    (4, "SIGILL", "crashed: it gave the processor an instruction that does not exist"),
    (5, "SIGTRAP", STOPPED_ITSELF),
    (6, "SIGABRT", STOPPED_ITSELF),
    (7, "SIGBUS", "crashed: a file or a piece of memory it was using could not be read"),
    (8, "SIGFPE", "crashed: a calculation had no answer, such as dividing by zero"),
    (9, "SIGKILL", STOPPED),
    (11, "SIGSEGV", "crashed: it used memory that was not its own"),
    (15, "SIGTERM", STOPPED),
    (24, "SIGXCPU", "was stopped by the system: it used more processor time than it may"),
    (25, "SIGXFSZ", "was stopped by the system: a file it wrote grew larger than it may"),
    (31, "SIGSYS", "was stopped by the system: it asked for something it may not do"),
];
const STOPPED: &str = "was stopped by another program";
/// An error the program found itself, or the service manager ending a service that no longer answers: the number does not
/// say which.
const STOPPED_ITSELF: &str = "stopped after an error";

pub(crate) fn signal_name(n: i64) -> String {
    SIGNALS.iter().find(|s| s.0 == n).map_or_else(|| format!("signal {n}"), |s| s.1.to_string())
}

/// "crashed: it used memory that was not its own", for a name `signal_name` gave. None when Lunaris has no words for it.
pub fn signal_words(name: &str) -> Option<&'static str> {
    // An older version wrote only five of the names and "signal 5" for the others.
    let number = name.strip_prefix("signal ").and_then(|n| n.parse::<i64>().ok());
    SIGNALS.iter().find(|s| s.1 == name || Some(s.0) == number).map(|s| s.2)
}

/// The same as a sentence about "it", for a line whose title already says that the program crashed. Empty when not known.
pub fn signal_sentence(name: &str) -> String {
    match signal_words(name) {
        Some(w) => match w.strip_prefix("crashed: ") {
            Some(why) => format!("{}{}.", why[..1].to_uppercase(), &why[1..]),
            None => format!("It {w}."),
        },
        None => String::new(),
    }
}

/// Every crash `coredumpctl` lists; empty when it is missing or fails.
pub fn list_crashes(runner: &dyn Runner) -> Vec<Crash> {
    list_crashes_checked(runner).unwrap_or_default()
}

/// The same, but `None` when `coredumpctl` is missing or fails. It also "fails" when it has no crash to list, and says so.
pub fn list_crashes_checked(runner: &dyn Runner) -> Option<Vec<Crash>> {
    let argv: Vec<String> = ["coredumpctl", "list", "--json=short", "--no-pager"].map(String::from).into();
    let out = runner.run_c_locale(&argv).ok()?;
    let Ok(rows) = serde_json::from_slice::<Vec<Row>>(&out.stdout) else { return String::from_utf8_lossy(&out.stderr).contains("No coredumps found").then(Vec::new) };
    let crash = |r: Row| Crash { id: format!("{}-{}", r.time, r.pid), time_s: r.time / 1_000_000, exe: r.exe.unwrap_or_default(), signal: r.sig.map(signal_name).unwrap_or_default() };
    Some(rows.into_iter().map(crash).collect())
}

/// Crashes after the install time that have not been announced yet.
pub fn new_crashes(all: &[Crash], state: &State) -> Vec<Crash> {
    let told: HashSet<&str> = state.announced_crashes.iter().map(String::as_str).collect();
    all.iter().filter(|c| c.time_s > state.installed_at.max(state.crashes_told_to) && !told.contains(c.id.as_str())).cloned().collect()
}

/// How many announced crashes are remembered by name. Of the others only the time of the newest is.
const REMEMBERED: usize = 2_000;
/// Up to 0.1.0 it was this many, whatever was still listed: crashes that were forgotten were told again every minute.
const REMEMBERED_BEFORE: usize = 200;

fn id_time_s(id: &str) -> i64 {
    id.split('-').next().and_then(|us| us.parse::<i64>().ok()).map_or(0, |us| us / 1_000_000)
}

/// Whether the version that saved this may have forgotten crashes that are still listed.
pub fn may_have_forgotten(state: &State) -> bool {
    state.announced_crashes.len() >= REMEMBERED_BEFORE
}

/// Up to when that version told everything: its last message (`last_told`), or the newest crash it remembers. A clock
/// that was ahead once says nothing about that.
pub fn told_before(state: &State, last_told: Option<i64>, now_s: i64) -> i64 {
    state.announced_crashes.iter().map(|id| id_time_s(id)).filter(|t| *t <= now_s).max().max(last_told).unwrap_or(0)
}

/// A crash dated in the future (the clock was ahead) counts as of when it was first seen (`before`: the last list). One
/// that was told before this start of Lunaris is an old one.
pub fn as_seen(all: Vec<Crash>, before: &[Crash], state: &State, now_s: i64) -> Vec<Crash> {
    let seen = |id: &str| before.iter().find(|c| c.id == id).map(|c| c.time_s);
    let first = |id: &str| if state.announced_crashes.iter().any(|t| t == id) { 0 } else { now_s };
    all.into_iter().map(|c| if c.time_s > now_s { Crash { time_s: seen(&c.id).unwrap_or_else(|| first(&c.id)).min(now_s), ..c } } else { c }).collect()
}

/// Remembers these as announced, listed or not (a list can be empty for a moment). Of a very long list the oldest are
/// forgotten: every crash up to the newest of them counts as announced, so none can come back as new, and so none is
/// forgotten that is newer than one still waiting to be told, or dated in the future. Whether anything changed.
pub fn remember(state: &mut State, told: &[Crash], waiting: &[Crash], now_s: i64) -> bool {
    let ids = &mut state.announced_crashes;
    ids.extend(told.iter().map(|c| c.id.clone()));
    let too_many = ids.len().saturating_sub(REMEMBERED);
    if too_many == 0 {
        return !told.is_empty();
    }
    ids.sort_by_key(|id| id_time_s(id));
    let up_to = waiting.iter().map(|c| c.time_s).fold(now_s, i64::min);
    let old = ids.iter().take(too_many).take_while(|id| id_time_s(id) < up_to).count();
    state.crashes_told_to = ids.drain(..old).map(|id| id_time_s(&id)).fold(state.crashes_told_to, i64::max);
    !told.is_empty() || old > 0
}

/// A program that keeps crashing is told at once, then after this long, then after twice as long each time, in seconds.
const AGAIN_S: i64 = 1800;
const AGAIN_AT_MOST_S: i64 = 4 * 3600;

/// Crashes of one program to tell of; `more` when it was told of a while ago and has gone on since.
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    pub program: String,
    pub times: usize,
    pub more: bool,
}

/// The programs told of lately, by a salted hash of each: when, and how long further crashes of theirs wait. Kept in the
/// state file, so that a program that keeps crashing is not told anew at every start of Lunaris.
#[derive(Clone, Default)]
pub struct Lately {
    told: BTreeMap<String, (i64, i64)>,
    salt: String,
}

/// How many of them are kept at most.
const KEPT: usize = 200;

impl Lately {
    /// Goes on from what `saved` gave when Lunaris was last open.
    pub fn after(told: BTreeMap<String, (i64, i64)>, salt: String) -> Lately {
        Lately { told, salt }
    }

    pub fn saved(&self) -> BTreeMap<String, (i64, i64)> {
        let mut newest: Vec<_> = self.told.iter().map(|(k, v)| (k.clone(), *v)).collect();
        newest.sort_by_key(|(_, (at, _))| std::cmp::Reverse(*at));
        newest.truncate(KEPT);
        newest.into_iter().collect()
    }

    fn name(&self, program: &str) -> String {
        crate::health::udisks::short_id(&format!("crash:{program}"), "", &self.salt)
    }

    /// Splits the new crashes into those to tell now, one entry per program, and those that wait (left out).
    pub fn due(&mut self, fresh: &[Crash], now_s: i64) -> Vec<Told> {
        let mut out: Vec<Told> = Vec::new();
        for c in fresh.iter().filter(|c| !self.waits(c.program(), now_s)) {
            match out.iter_mut().find(|t| t.program == c.program()) {
                Some(t) => t.times += 1,
                None => out.push(Told { program: c.program().into(), times: 1, more: self.told.contains_key(&self.name(c.program())) }),
            }
        }
        // A program that was quiet for its whole wait starts afresh.
        let names: HashSet<String> = out.iter().map(|t| self.name(&t.program)).collect();
        self.told.retain(|p, (at, wait)| (*at..at.saturating_add(*wait)).contains(&now_s) || names.contains(p));
        for name in names {
            let wait = self.told.get(&name).map_or(AGAIN_S, |(_, w)| w.saturating_mul(2).clamp(AGAIN_S, AGAIN_AT_MOST_S));
            self.told.insert(name, (now_s, wait));
        }
        out
    }

    /// Its crashes are kept for later. (A clock that was set back ends the wait.)
    fn waits(&self, program: &str, now_s: i64) -> bool {
        self.told.get(&self.name(program)).is_some_and(|(at, wait)| (*at..at.saturating_add((*wait).min(AGAIN_AT_MOST_S))).contains(&now_s))
    }
}

/// The title and text of the one message about them.
pub fn message(told: &[Told]) -> (String, String) {
    const UNKNOWN: &str = "a program";
    let more = |t: &Told| if t.more { " more" } else { "" };
    let title = match told {
        [t] if t.times == 1 => format!("A program crashed: {}", t.program),
        // These may be several programs, none of which has a name.
        [t] if t.program == UNKNOWN => format!("Programs crashed {}{} times", t.times, more(t)),
        [t] => format!("{} crashed {}{} times", t.program, t.times, more(t)),
        _ => format!("{} programs crashed", told.len()),
    };
    let details = "The Problems page has the details.";
    if let [t] = told {
        return (title, format!("{} {details}", if t.times == 1 { "It stopped unexpectedly." } else { "It keeps stopping unexpectedly." }));
    }
    let mut names: Vec<String> = told.iter().take(3).map(|t| if t.times == 1 { t.program.clone() } else { format!("{} ({}{} times)", t.program, t.times, more(t)) }).collect();
    if told.len() > names.len() {
        names.push(format!("{} more", told.len() - names.len()));
    }
    let last = names.pop().unwrap_or_default();
    (title, format!("{} and {last} stopped unexpectedly. {details}", names.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    const FIXTURE: &[u8] = include_bytes!("../tests/fixtures/coredumpctl-list.json");

    fn runner() -> FakeRunner {
        FakeRunner::new().reply(&["coredumpctl"], 0, FIXTURE, b"")
    }

    #[test]
    fn parses_coredumpctl_fixture() {
        let r = runner();
        let c = list_crashes(&r);
        assert_eq!(r.calls(), vec![vec!["coredumpctl", "list", "--json=short", "--no-pager"]]);
        assert_eq!(c.len(), 4);
        assert_eq!(c[0], Crash { id: "1796000000000000-1000".into(), time_s: 1_796_000_000, exe: "/usr/bin/example-daemon".into(), signal: "SIGABRT".into() });
        assert_eq!(c[2].signal, "SIGSEGV");
        assert_eq!(c[2].program(), "python3.14");
        assert_eq!(c[3].exe, "");
        assert_eq!(c[3].program(), "a program");
    }

    #[test]
    fn signals_are_told_in_plain_words_and_never_by_their_code() {
        assert_eq!(signal_words(&signal_name(11)), Some("crashed: it used memory that was not its own"));
        assert_eq!(signal_words(&signal_name(6)), Some("stopped after an error"), "the service manager ends a service that hangs with the same signal");
        assert_eq!(signal_words(&signal_name(9)), Some("was stopped by another program"));
        // The five an older version named, and the "signal 5" it wrote for the rest.
        assert_eq!([4, 6, 7, 8, 11].map(signal_name), ["SIGILL", "SIGABRT", "SIGBUS", "SIGFPE", "SIGSEGV"]);
        assert_eq!(signal_words("signal 5"), signal_words("SIGTRAP"));
        assert_eq!((signal_words("signal 40"), signal_words(""), signal_sentence("signal 40")), (None, None, String::new()));
        assert_eq!(signal_sentence("SIGSEGV"), "It used memory that was not its own.");
        assert_eq!(signal_sentence("SIGABRT"), "It stopped after an error.");
        assert_eq!(signal_sentence("SIGKILL"), "It was stopped by another program.");
        for (n, name, words) in SIGNALS {
            assert_eq!(signal_name(n), name);
            assert!(!words.contains("SIG") && !words.contains("signal"), "{words}");
            assert!(words.starts_with("crashed: ") || words.starts_with("stopped") || words.starts_with("was stopped by "), "{words}");
        }
    }

    #[test]
    fn the_window_gets_the_words_with_the_crash() {
        let c = Crash { id: "1-2".into(), time_s: 1, exe: "/usr/bin/example-app".into(), signal: "SIGSEGV".into() };
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(v, serde_json::json!({"id": "1-2", "time_s": 1, "exe": "/usr/bin/example-app", "signal": "SIGSEGV", "why": "crashed: it used memory that was not its own"}));
        assert_eq!(serde_json::to_value(Crash { signal: "signal 40".into(), ..c }).unwrap()["why"], serde_json::Value::Null);
    }

    #[test]
    fn failure_or_garbage_is_empty() {
        assert!(list_crashes(&FakeRunner::new()).is_empty());
        assert!(list_crashes(&FakeRunner::new().reply(&["coredumpctl"], 1, b"not json", b"")).is_empty());
        // Only "there are none" is known to be none.
        assert_eq!(list_crashes_checked(&FakeRunner::new()), None);
        assert_eq!(list_crashes_checked(&FakeRunner::new().reply(&["coredumpctl"], 1, b"", b"Failed to open the journal")), None);
        assert_eq!(list_crashes_checked(&FakeRunner::new().reply(&["coredumpctl"], 1, b"", b"No coredumps found.\n")), Some(vec![]));
    }

    #[test]
    fn old_and_announced_crashes_filtered() {
        let all = list_crashes(&runner());
        let st = State { installed_at: 1_796_000_000 + 86_400, announced_crashes: vec![all[2].id.clone()], ..State::default() };
        // c[0] and c[1] are not after installed_at (c[1] equals it); c[2] announced.
        let n = new_crashes(&all, &st);
        assert_eq!(n.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["1796300000000000-1010"]);
    }

    fn told(program: &str, times: usize, more: bool) -> Told {
        Told { program: program.into(), times, more }
    }

    #[test]
    fn the_message_names_one_program_and_counts_the_rest() {
        let m = |t: &[Told]| message(t);
        assert_eq!(m(&[told("Example game", 1, false)]), ("A program crashed: Example game".into(), "It stopped unexpectedly. The Problems page has the details.".into()));
        assert_eq!(m(&[told("Example game", 6, false)]), ("Example game crashed 6 times".into(), "It keeps stopping unexpectedly. The Problems page has the details.".into()));
        assert_eq!(m(&[told("Example game", 6, true)]).0, "Example game crashed 6 more times");
        assert_eq!(m(&[told("a program", 2, false)]).0, "Programs crashed 2 times");
        assert_eq!(m(&[told("one", 1, false), told("two", 4, true)]), ("2 programs crashed".into(), "one and two (4 more times) stopped unexpectedly. The Problems page has the details.".into()));
        let many: Vec<Told> = ["one", "two", "three", "four", "five"].iter().map(|p| told(p, 1, false)).collect();
        assert_eq!(m(&many), ("5 programs crashed".into(), "one, two, three and 2 more stopped unexpectedly. The Problems page has the details.".into()));
    }

    #[test]
    fn an_older_versions_state_says_up_to_when_all_was_told() {
        let ids = |n: i64| (1000..1000 + n).map(|t| format!("{}-7", t * 1_000_000)).collect::<Vec<_>>();
        assert!(!may_have_forgotten(&State { announced_crashes: ids(199), ..State::default() }));
        let mut st = State { announced_crashes: ids(200), ..State::default() };
        assert!(may_have_forgotten(&st));
        assert_eq!((told_before(&st, None, 9000), told_before(&st, Some(5000), 9000)), (1199, 5000));
        st.announced_crashes.push("99999000000-7".into());
        assert_eq!(told_before(&st, None, 9000), 1199);
    }

    #[test]
    fn only_the_oldest_of_a_very_long_list_are_forgotten_and_none_past_one_that_waits() {
        let crash = |t: i64| Crash { id: format!("{}-7", t * 1_000_000), time_s: t, exe: "/opt/x".into(), signal: String::new() };
        let long: Vec<Crash> = (1000..3500).map(crash).collect();
        let left = |waiting: &[Crash], now_s: i64| {
            let mut st = State::default();
            assert!(remember(&mut st, &long, waiting, now_s));
            (st.announced_crashes.len(), st.crashes_told_to)
        };
        assert_eq!(left(&[], 9000), (2000, 1499));
        assert_eq!(left(&[crash(1100)], 9000), (2400, 1099));
        assert_eq!(left(&[], 1200), (2300, 1199), "the rest is dated in the future");
        let mut st = State::default();
        assert!(remember(&mut st, &long[..5], &[], 9000) && !remember(&mut st, &[], &[], 9000));
    }

    #[test]
    fn a_clock_that_was_set_back_ends_the_wait() {
        let c = [Crash { id: "1-1".into(), time_s: 1, exe: "/opt/x".into(), signal: String::new() }];
        let mut l = Lately::default();
        assert_eq!(l.due(&c, 10_000).len(), 1);
        assert_eq!(l.due(&c, 10_060).len(), 0);
        assert_eq!(l.due(&c, 5_000).len(), 1);
    }
}
