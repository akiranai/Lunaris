//! Drive self-tests (spec 6.3). Starting or stopping a test goes through the drive service's own
//! methods, so the SYSTEM raises the password window (polkit); Lunaris adds no elevated command.
//!
//! The rules this file keeps:
//! - the shared password gate is taken before the call and held until the call returns;
//! - the call has no time limit from our side and is never cancelled: the owner answers or closes
//!   the window, and nothing here cuts off or abandons the call;
//! - a refusal ends with one plain line and no second try;
//! - progress and results are read without a password.
//!
//! All access to the drive service is behind `DriveBus`, with a fake for the tests.

use super::{udisks, DriveHealth};
use crate::actionlog::{self, ActionEntry};
use crate::gate::{self, GateRefusal, PromptGate};
use crate::paths::Paths;
use crate::runner::Runner;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// The `action` of a self-test line in the action log.
pub const ACTION: &str = "selftest";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestKind {
    Short,
    Long,
}

impl TestKind {
    pub fn parse(s: &str) -> Option<TestKind> {
        match s {
            "short" => Some(TestKind::Short),
            "long" => Some(TestKind::Long),
            _ => None,
        }
    }

    /// The word the drive service expects (the same for SATA and NVMe drives).
    pub fn dbus(self) -> &'static str {
        match self {
            TestKind::Short => "short",
            TestKind::Long => "extended",
        }
    }

    fn words(self) -> &'static str {
        match self {
            TestKind::Short => "short",
            TestKind::Long => "long",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Iface {
    Ata,
    Nvme,
}

impl Iface {
    pub fn name(self) -> &'static str {
        match self {
            Iface::Ata => udisks::ATA_IFACE,
            Iface::Nvme => udisks::NVME_IFACE,
        }
    }
}

/// One drive as the disk service lists it. The path holds the serial number, so it never leaves the backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub path: String,
    pub model: String,
    pub iface: Iface,
    /// The drive's interface has the self-test properties and the drive supports them.
    pub supported: bool,
}

// ---- the words ----

/// What each status word the drive service can give means, in plain words. `None` for a word not known.
pub fn status_words(code: &str) -> Option<&'static str> {
    Some(match code {
        "success" => "Passed. The drive found no problems.",
        "inprogress" => "Running now.",
        "aborted" => "Stopped before it finished.",
        "interrupted" => "Interrupted (the drive was reset) before it finished.",
        "fatal" => "Failed: the drive hit a serious error and could not finish.",
        "error_unknown" => "Failed: the drive found an error it does not describe.",
        "error_electrical" => "Failed: an electrical problem was found.",
        "error_servo" => "Failed: a problem with the drive's moving parts was found.",
        "error_read" => "Failed: some data on the drive could not be read.",
        "error_handling" => "Failed: the drive found damage in the way it handles data.",
        "unknown" => "No result is recorded yet.",
        _ => return None,
    })
}

/// Why a failed test failed, short, for the verdict's reason. `None` for a test that did not fail.
pub fn failure_reason(code: &str) -> Option<&'static str> {
    Some(match code {
        "fatal" => "the drive hit a serious error",
        "error_unknown" => "an error the drive does not describe",
        "error_electrical" => "an electrical problem",
        "error_servo" => "a problem with its moving parts",
        "error_read" => "some data could not be read",
        "error_handling" => "damage in how it handles data",
        _ => return None,
    })
}

/// A status word as plain text for a word Lunaris does not know: only safe characters, cut short.
fn safe_code(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').take(30).collect()
}

/// One drive's self-test as the window shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SelfTestState {
    /// The drive service's own word (`success`, `inprogress`, ...).
    pub status: String,
    pub words: String,
    pub running: bool,
    /// How far along a running test is, when the drive says.
    pub percent_done: Option<u8>,
    /// The last test ended in an error (not merely stopped).
    pub failed: bool,
}

impl SelfTestState {
    /// `remaining` is the drive service's percent remaining (-1 or missing when unknown).
    pub fn from_raw(status: &str, remaining: Option<i32>) -> SelfTestState {
        let running = status == "inprogress";
        let words = match status_words(status) {
            Some(w) => w.to_string(),
            None => format!("The drive gave an answer Lunaris does not know (\u{201c}{}\u{201d}).", safe_code(status)),
        };
        let percent_done = remaining.filter(|_| running).filter(|r| (0..=100).contains(r)).map(|r| (100 - r) as u8);
        SelfTestState { status: status.to_string(), words, running, percent_done, failed: failure_reason(status).is_some() }
    }
}

// ---- the drive service ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BusError {
    /// The system refused (not authorised, or the password window was closed).
    Refused,
    Failed(String),
}

/// Everything the self-test needs from the drive service.
pub trait DriveBus: Send + Sync {
    /// Every drive, read without a password. `None` when the service cannot be asked.
    fn targets(&self) -> Option<Vec<Target>>;
    /// One drive's self-test state, read without a password.
    fn read(&self, t: &Target) -> Option<SelfTestState>;
    /// Starts a test. The system may show its password window; this returns when the owner has
    /// answered (or closed it). It is never given a time limit.
    fn start(&self, t: &Target, kind: TestKind) -> Result<(), BusError>;
    /// Stops the running test (the system may ask for the password here too).
    fn abort(&self, t: &Target) -> Result<(), BusError>;
}

/// Said once when a drive that was being followed is no longer listed.
pub const GONE_TEXT: &str = "The drive is no longer connected; its test can no longer be followed.";

/// The real drive service, spoken to with `busctl`.
pub struct BusctlBus {
    runner: Arc<dyn Runner>,
    salt: String,
}

impl BusctlBus {
    pub fn new(runner: Arc<dyn Runner>, salt: String) -> BusctlBus {
        BusctlBus { runner, salt }
    }

    /// The call that may raise the system's password window. It asks the system to allow that, and gives
    /// the method call no time limit (`infinity`), so a window left open is never cut short from here.
    pub(crate) fn interactive(path: &str, iface: &str, method: &str, args: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = ["/usr/bin/busctl", "--system", "--timeout=infinity", "--allow-interactive-authorization=yes", "call", udisks::SERVICE, path, iface, method].iter().map(|s| s.to_string()).collect();
        v.extend(args.iter().map(|s| s.to_string()));
        v
    }

    fn call(&self, argv: &[String]) -> Result<(), BusError> {
        run_interactive(&*self.runner, argv).map(|_| ())
    }
}

/// Runs one call that may raise the system's password window and returns what it printed. Shared by the
/// self-test and by mounting, so both treat the prompt the same way: no time limit, no cancel, and a
/// "no" from the system (or a closed window) is `Refused`.
pub(crate) fn run_interactive(runner: &dyn Runner, argv: &[String]) -> Result<String, BusError> {
    match runner.run_c_locale(argv) {
        Ok(o) if o.status == 0 => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
        Ok(o) => Err(classify(&String::from_utf8_lossy(&o.stderr))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(BusError::Failed("The system's message tool (busctl) is not installed.".into())),
        Err(e) => Err(BusError::Failed(format!("the system's message tool could not be run ({})", e.kind()))),
    }
}

/// Words in the system's complaint that mean "you may not" (or "the owner said no") rather than "it broke".
fn classify(stderr: &str) -> BusError {
    let low = stderr.to_lowercase();
    const NO: [&str; 8] = ["not authorized", "notauthorized", "not authorised", "authorization", "authentication", "dismissed", "polkit", "declined"];
    if NO.iter().any(|w| low.contains(w)) || low.contains("cancel") || low.contains("permission denied") || low.contains("access denied") {
        return BusError::Refused;
    }
    let first = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("").chars().filter(|c| !c.is_control()).take(120).collect::<String>();
    BusError::Failed(first.trim().to_string())
}

impl DriveBus for BusctlBus {
    fn targets(&self) -> Option<Vec<Target>> {
        udisks::read_targets(&*self.runner, &self.salt)
    }

    fn read(&self, t: &Target) -> Option<SelfTestState> {
        udisks::read_selftest(&*self.runner, t)
    }

    fn start(&self, t: &Target, kind: TestKind) -> Result<(), BusError> {
        self.call(&Self::interactive(&t.path, t.iface.name(), "SmartSelftestStart", &["sa{sv}", kind.dbus(), "0"]))
    }

    fn abort(&self, t: &Target) -> Result<(), BusError> {
        self.call(&Self::interactive(&t.path, t.iface.name(), "SmartSelftestAbort", &["a{sv}", "0"]))
    }
}

// ---- starting, stopping, watching ----

/// What a start or stop came to, for the window.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Outcome {
    /// `started`, `stopped`, `refused`, `busy`, `closing`, `failed`, `unsupported`, `gone` or `running`.
    pub state: &'static str,
    pub text: String,
}

impl Outcome {
    pub(crate) fn new(state: &'static str, text: impl Into<String>) -> Outcome {
        Outcome { state, text: text.into() }
    }
}

pub const REFUSED_TEXT: &str = "The system did not accept the request, so nothing was changed. Lunaris will not ask again.";

/// One drive's progress, for the window's poll.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    pub id: String,
    pub state: SelfTestState,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Status {
    /// What holds the password gate right now, in words ("why the buttons are off").
    pub busy: Option<String>,
    pub drives: Vec<Row>,
}

/// A test that was running and no longer is.
#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub id: String,
    pub model: String,
    pub state: SelfTestState,
}

pub struct SelfTests {
    gate: PromptGate,
    bus: Arc<dyn DriveBus>,
    paths: Paths,
    /// Drives whose test is known to be running: id -> model. Never held across a call into the bus.
    running: Mutex<BTreeMap<String, String>>,
}

fn id_ok(id: &str) -> bool {
    id.len() == 10 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

impl SelfTests {
    pub fn new(gate: PromptGate, bus: Arc<dyn DriveBus>, paths: Paths) -> SelfTests {
        SelfTests { gate, bus, paths, running: Mutex::new(BTreeMap::new()) }
    }

    fn running(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, String>> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn log(&self, now_s: i64, model: &str, ok: bool, message: String) {
        let entry = ActionEntry { time: now_s, action: ACTION.into(), target: model.to_string(), freed_bytes: 0, ok, message };
        let _ = actionlog::append(&self.paths, &entry);
    }

    /// Starts a test. Order: the gate first (busy means no call of any kind is made), then the
    /// read-only look-up, then the one call, held in the gate until it returns.
    pub fn start(&self, id: &str, kind: TestKind, now_s: i64) -> Outcome {
        self.change(id, now_s, Some(kind))
    }

    /// Stops the running test.
    pub fn stop(&self, id: &str, now_s: i64) -> Outcome {
        self.change(id, now_s, None)
    }

    fn change(&self, id: &str, now_s: i64, start: Option<TestKind>) -> Outcome {
        if !id_ok(id) {
            return Outcome::new("gone", "That drive is not listed.");
        }
        let _held = match self.gate.try_begin(gate::SELFTEST) {
            Ok(g) => g,
            Err(GateRefusal::Busy(h)) => return Outcome::new("busy", gate::busy_text(h)),
            Err(GateRefusal::Closing) => return Outcome::new("closing", "Lunaris is closing, so nothing was started."),
        };
        let Some(targets) = self.bus.targets() else { return Outcome::new("failed", "The system's drive service did not answer, so nothing was changed.") };
        let Some(t) = targets.into_iter().find(|t| t.id == id) else { return Outcome::new("gone", "That drive is not listed any more.") };
        if !t.supported {
            return Outcome::new("unsupported", "This drive does not offer self-tests.");
        }
        let running_now = self.bus.read(&t).is_some_and(|s| s.running);
        match (start, running_now) {
            (Some(_), true) => {
                self.running().insert(t.id.clone(), t.model.clone());
                return Outcome::new("running", "A test is already running on this drive.");
            }
            (None, false) => {
                self.running().remove(&t.id);
                return Outcome::new("stopped", "No test is running on this drive.");
            }
            _ => {}
        }
        // The one call. The gate guard `_held` lives until this function returns.
        let result = match start {
            Some(kind) => self.bus.start(&t, kind),
            None => self.bus.abort(&t),
        };
        let what = start.map_or("stop".to_string(), |k| format!("{} test", k.words()));
        match result {
            Ok(()) => {
                match start {
                    Some(_) => self.running().insert(t.id.clone(), t.model.clone()),
                    None => self.running().remove(&t.id),
                };
                let text = match start {
                    Some(k) => format!("The {} test has started. The drive stays usable; it may be a little slower until the test ends.", k.words()),
                    None => "The test was asked to stop.".to_string(),
                };
                self.log(now_s, &t.model, true, if start.is_some() { format!("Started the {what}") } else { "Stopped the test".into() });
                Outcome::new(if start.is_some() { "started" } else { "stopped" }, text)
            }
            Err(BusError::Refused) => {
                self.log(now_s, &t.model, false, format!("Refused: the system did not accept the request to {}", if start.is_some() { format!("start the {what}") } else { "stop the test".into() }));
                Outcome::new("refused", REFUSED_TEXT)
            }
            Err(BusError::Failed(why)) => {
                self.log(now_s, &t.model, false, format!("Could not {}: {why}", if start.is_some() { format!("start the {what}") } else { "stop the test".into() }));
                let tail = if why.is_empty() { String::new() } else { format!(" ({why})") };
                Outcome::new("failed", format!("The drive did not {}{tail}.", if start.is_some() { "start the test" } else { "stop the test" }))
            }
        }
    }

    /// For the window's poll: whether the gate is held, and the state of every drive whose test is known
    /// to be running. Reads only; nothing is read at all when no test is known to be running.
    pub fn status(&self, now_s: i64) -> (Status, Vec<Finished>) {
        let busy = self.gate.busy().map(gate::busy_text);
        let known: Vec<(String, String)> = self.running().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let mut rows = Vec::new();
        let mut finished = Vec::new();
        let mut gone = Vec::new();
        if !known.is_empty() {
            // `None`: the service could not be asked, so nothing is learned about any drive.
            let targets = self.bus.targets();
            for (id, model) in known {
                let Some(list) = &targets else { continue };
                let Some(t) = list.iter().find(|t| t.id == id) else {
                    // A good listing without the drive: it was unplugged. Stop following it.
                    if self.running().remove(&id).is_some() {
                        gone.push(model);
                    }
                    continue;
                };
                let Some(state) = self.bus.read(t) else { continue };
                if !state.running {
                    // Only the call that takes the drive out of the list owns the result.
                    if self.running().remove(&id).is_some() {
                        finished.push(Finished { id: id.clone(), model, state: state.clone() });
                    }
                }
                rows.push(Row { id, state });
            }
        }
        for model in &gone {
            self.log(now_s, model, false, GONE_TEXT.to_string());
        }
        for f in &finished {
            self.log_result(now_s, f);
        }
        (Status { busy, drives: rows }, finished)
    }

    fn log_result(&self, now_s: i64, f: &Finished) {
        self.log(now_s, &f.model, !f.state.failed, format!("Result: {}", f.state.words));
    }

    /// A fresh health reading: learns which drives are testing, and notices a test that has just ended
    /// (once; it is written to the action log). The Drives page and the hourly job both call this.
    pub fn note_drives(&self, drives: &[DriveHealth], now_s: i64) -> Vec<Finished> {
        let mut finished = Vec::new();
        for d in drives {
            let Some(st) = &d.selftest else {
                // Its self-test information is gone: do not follow it any more.
                if self.running().remove(&d.id).is_some() {
                    self.log(now_s, &d.model, false, GONE_TEXT.to_string());
                }
                continue;
            };
            let was = {
                let mut r = self.running();
                if st.running {
                    r.insert(d.id.clone(), d.model.clone());
                    false
                } else {
                    r.remove(&d.id).is_some()
                }
            };
            if was {
                finished.push(Finished { id: d.id.clone(), model: d.model.clone(), state: st.clone() });
            }
        }
        for f in &finished {
            self.log_result(now_s, f);
        }
        finished
    }

    /// Whether a test is known to be running on any drive.
    pub fn any_running(&self) -> bool {
        !self.running().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const ID: &str = "00aabbccdd";

    fn target(supported: bool) -> Target {
        Target { id: ID.into(), path: "/org/freedesktop/UDisks2/drives/Test_Drive_X".into(), model: "Test SSD 1TB".into(), iface: Iface::Ata, supported }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Answer {
        Ok,
        Refuse,
        Break,
    }

    /// Records every call; answers as told; checks the gate is held while a change call runs.
    struct FakeBus {
        gate: PromptGate,
        targets: Mutex<Option<Vec<Target>>>,
        state: Mutex<SelfTestState>,
        /// When set, every `read` waits here, so two status calls can be made to overlap.
        barrier: Mutex<Option<Arc<std::sync::Barrier>>>,
        answer: Answer,
        calls: Mutex<Vec<String>>,
        starts: AtomicUsize,
        held_during_call: Mutex<Vec<bool>>,
    }

    impl FakeBus {
        fn new(gate: &PromptGate, supported: bool, status: &str) -> FakeBus {
            FakeBus { gate: gate.clone(), targets: Mutex::new(Some(vec![target(supported)])), barrier: Mutex::new(None), state: Mutex::new(SelfTestState::from_raw(status, Some(40))), answer: Answer::Ok, calls: Mutex::new(vec![]), starts: AtomicUsize::new(0), held_during_call: Mutex::new(vec![]) }
        }
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
        fn note(&self, c: &str) {
            self.calls.lock().unwrap().push(c.into());
        }
    }

    impl DriveBus for FakeBus {
        fn targets(&self) -> Option<Vec<Target>> {
            self.note("targets");
            self.targets.lock().unwrap().clone()
        }
        fn read(&self, _: &Target) -> Option<SelfTestState> {
            self.note("read");
            let b = self.barrier.lock().unwrap().clone();
            if let Some(b) = b {
                b.wait();
            }
            Some(self.state.lock().unwrap().clone())
        }
        fn start(&self, _: &Target, kind: TestKind) -> Result<(), BusError> {
            self.note(&format!("start {}", kind.dbus()));
            self.starts.fetch_add(1, Ordering::SeqCst);
            self.held_during_call.lock().unwrap().push(self.gate.busy() == Some(gate::SELFTEST) && self.gate.close_if_free() == Err(gate::SELFTEST));
            match self.answer {
                Answer::Ok => Ok(()),
                Answer::Refuse => Err(BusError::Refused),
                Answer::Break => Err(BusError::Failed("Input/output error".into())),
            }
        }
        fn abort(&self, _: &Target) -> Result<(), BusError> {
            self.note("abort");
            self.held_during_call.lock().unwrap().push(self.gate.busy() == Some(gate::SELFTEST) && self.gate.close_if_free() == Err(gate::SELFTEST));
            match self.answer {
                Answer::Ok => Ok(()),
                Answer::Refuse => Err(BusError::Refused),
                Answer::Break => Err(BusError::Failed("x".into())),
            }
        }
    }

    fn setup(supported: bool, status: &str, answer: Answer) -> (tempfile::TempDir, PromptGate, Arc<FakeBus>, SelfTests) {
        let d = tempfile::tempdir().unwrap();
        let gate = PromptGate::new();
        let mut bus = FakeBus::new(&gate, supported, status);
        bus.answer = answer;
        let bus = Arc::new(bus);
        let st = SelfTests::new(gate.clone(), bus.clone(), Paths::under(d.path()));
        (d, gate, bus, st)
    }

    fn log_lines(d: &tempfile::TempDir) -> Vec<ActionEntry> {
        std::fs::read_to_string(actionlog::log_path(&Paths::under(d.path()))).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    // ---- words ----

    #[test]
    fn every_status_word_has_plain_words() {
        let all = ["success", "inprogress", "aborted", "interrupted", "fatal", "error_unknown", "error_electrical", "error_servo", "error_read", "error_handling", "unknown"];
        for code in all {
            let w = status_words(code).unwrap_or_else(|| panic!("no words for {code}"));
            assert!(w.ends_with('.') && w.len() > 8, "{code}: {w}");
            assert!(!w.contains('_'), "{code}: no code names in the words: {w}");
        }
        assert_eq!(status_words("success"), Some("Passed. The drive found no problems."));
        assert!(status_words("inprogress").unwrap().contains("Running"));
        assert!(status_words("nonsense").is_none());
    }

    #[test]
    fn only_fatal_and_error_words_count_as_a_failure() {
        for code in ["fatal", "error_unknown", "error_electrical", "error_servo", "error_read", "error_handling"] {
            assert!(failure_reason(code).is_some(), "{code}");
            assert!(SelfTestState::from_raw(code, None).failed);
            assert!(SelfTestState::from_raw(code, None).words.starts_with("Failed"));
        }
        for code in ["success", "inprogress", "aborted", "interrupted", "unknown", "something_new"] {
            assert!(failure_reason(code).is_none(), "{code} is not a failure");
            assert!(!SelfTestState::from_raw(code, None).failed);
        }
    }

    #[test]
    fn an_unknown_word_is_shown_safely_and_is_not_a_failure() {
        let s = SelfTestState::from_raw("brand new<script>", None);
        assert!(!s.failed && !s.running);
        assert!(s.words.contains("brandnewscript") && !s.words.contains('<'), "{}", s.words);
    }

    #[test]
    fn percent_done_is_hundred_minus_remaining_and_only_while_running() {
        assert_eq!(SelfTestState::from_raw("inprogress", Some(90)).percent_done, Some(10));
        assert_eq!(SelfTestState::from_raw("inprogress", Some(0)).percent_done, Some(100));
        assert_eq!(SelfTestState::from_raw("inprogress", Some(-1)).percent_done, None);
        assert_eq!(SelfTestState::from_raw("inprogress", Some(101)).percent_done, None);
        assert_eq!(SelfTestState::from_raw("inprogress", None).percent_done, None);
        assert_eq!(SelfTestState::from_raw("success", Some(0)).percent_done, None);
        assert!(SelfTestState::from_raw("inprogress", Some(50)).running);
    }

    // ---- the gate, the call, the refusal ----

    #[test]
    fn a_busy_gate_means_no_call_of_any_kind_is_made() {
        let (_d, gate, bus, st) = setup(true, "success", Answer::Ok);
        let _other = gate.try_begin(gate::SCAN).unwrap();
        let o = st.start(ID, TestKind::Short, 100);
        assert_eq!(o.state, "busy");
        assert!(o.text.contains("whole-drive scan"), "{}", o.text);
        assert_eq!(st.stop(ID, 100).state, "busy");
        assert!(bus.calls().is_empty(), "nothing may be asked of the drive service: {:?}", bus.calls());
        assert!(st.status(100).0.busy.unwrap().contains("whole-drive scan"));
    }

    #[test]
    fn a_closing_app_starts_nothing() {
        let (_d, gate, bus, st) = setup(true, "success", Answer::Ok);
        gate.set_closing();
        assert_eq!(st.start(ID, TestKind::Long, 1).state, "closing");
        assert!(bus.calls().is_empty());
    }

    #[test]
    fn the_gate_is_held_while_the_call_runs_and_open_afterwards() {
        let (_d, gate, bus, st) = setup(true, "success", Answer::Ok);
        let o = st.start(ID, TestKind::Short, 1);
        assert_eq!(o.state, "started");
        assert!(o.text.contains("stays usable"), "{}", o.text);
        assert_eq!(*bus.held_during_call.lock().unwrap(), vec![true]);
        assert_eq!(gate.busy(), None, "released once the call returned");
        let calls = bus.calls();
        assert!(calls.contains(&"start short".to_string()));
        assert!(st.any_running());
        // The long test is the drive service's "extended".
        let (_d2, _g2, bus2, st2) = setup(true, "success", Answer::Ok);
        st2.start(ID, TestKind::Long, 1);
        assert!(bus2.calls().contains(&"start extended".to_string()));
    }

    #[test]
    fn a_refusal_ends_with_one_plain_line_and_no_second_call() {
        let (d, gate, bus, st) = setup(true, "success", Answer::Refuse);
        let o = st.start(ID, TestKind::Short, 5);
        assert_eq!(o.state, "refused");
        assert_eq!(o.text, REFUSED_TEXT);
        assert!(!o.text.contains('\n'));
        assert_eq!(bus.starts.load(Ordering::SeqCst), 1, "no retry");
        assert_eq!(gate.busy(), None);
        assert!(!st.any_running());
        let log = log_lines(&d);
        assert_eq!(log.len(), 1);
        assert!(!log[0].ok && log[0].message.starts_with("Refused"), "{:?}", log[0]);
        assert_eq!((log[0].action.as_str(), log[0].target.as_str()), (ACTION, "Test SSD 1TB"));
    }

    #[test]
    fn a_failed_call_is_reported_once_and_logged_without_a_retry() {
        let (d, _g, bus, st) = setup(true, "success", Answer::Break);
        let o = st.start(ID, TestKind::Short, 5);
        assert_eq!(o.state, "failed");
        assert!(o.text.contains("Input/output error"), "{}", o.text);
        assert_eq!(bus.starts.load(Ordering::SeqCst), 1);
        assert!(!log_lines(&d)[0].ok);
    }

    #[test]
    fn start_and_stop_are_action_logged() {
        let (d, _g, bus, st) = setup(true, "success", Answer::Ok);
        st.start(ID, TestKind::Long, 10);
        *bus.state.lock().unwrap() = SelfTestState::from_raw("inprogress", Some(70));
        let o = st.stop(ID, 20);
        assert_eq!(o.state, "stopped");
        assert!(bus.calls().contains(&"abort".to_string()));
        assert_eq!(*bus.held_during_call.lock().unwrap(), vec![true, true]);
        let log = log_lines(&d);
        assert_eq!(log.iter().map(|e| e.message.as_str()).collect::<Vec<_>>(), ["Started the long test", "Stopped the test"]);
        assert!(log.iter().all(|e| e.ok && e.time > 0));
    }

    #[test]
    fn a_drive_without_self_tests_and_a_vanished_drive_make_no_change_call() {
        let (_d, _g, bus, st) = setup(false, "success", Answer::Ok);
        assert_eq!(st.start(ID, TestKind::Short, 1).state, "unsupported");
        assert_eq!(st.start("ffffffffff", TestKind::Short, 1).state, "gone");
        assert_eq!(st.start("not-an-id", TestKind::Short, 1).state, "gone");
        assert_eq!(bus.starts.load(Ordering::SeqCst), 0);
        // The service cannot be asked at all.
        let gate = PromptGate::new();
        let b = FakeBus::new(&gate, true, "success");
        *b.targets.lock().unwrap() = None;
        let d = tempfile::tempdir().unwrap();
        let st = SelfTests::new(gate, Arc::new(b), Paths::under(d.path()));
        assert_eq!(st.start(ID, TestKind::Short, 1).state, "failed");
    }

    #[test]
    fn starting_while_a_test_runs_and_stopping_while_none_runs_ask_the_drive_for_nothing() {
        let (_d, _g, bus, st) = setup(true, "inprogress", Answer::Ok);
        assert_eq!(st.start(ID, TestKind::Short, 1).state, "running");
        assert_eq!(bus.starts.load(Ordering::SeqCst), 0);
        let (_d, _g, bus, st) = setup(true, "success", Answer::Ok);
        assert_eq!(st.stop(ID, 1).state, "stopped");
        assert!(!bus.calls().contains(&"abort".to_string()));
    }

    // ---- progress and results ----

    fn health(status: &str, remaining: Option<i32>) -> DriveHealth {
        DriveHealth { id: ID.into(), model: "Test SSD 1TB".into(), selftest: Some(SelfTestState::from_raw(status, remaining)), ..DriveHealth::default() }
    }

    #[test]
    fn nothing_is_read_while_no_test_is_known_to_run() {
        let (_d, _g, bus, st) = setup(true, "success", Answer::Ok);
        let (s, fin) = st.status(1);
        assert!(s.drives.is_empty() && fin.is_empty() && s.busy.is_none());
        assert!(bus.calls().is_empty());
    }

    #[test]
    fn a_drive_that_is_gone_from_a_good_listing_stops_being_followed_but_a_failed_listing_keeps_it() {
        let (d, _g, bus, st) = setup(true, "success", Answer::Ok);
        st.note_drives(&[health("inprogress", Some(60))], 1);
        // The listing itself failed: keep following, say nothing.
        let saved = bus.targets.lock().unwrap().take();
        let (s, fin) = st.status(2);
        assert!(st.any_running() && s.drives.is_empty() && fin.is_empty());
        assert!(log_lines(&d).is_empty());
        // The listing works and the drive is not in it (unplugged): dropped, one plain line.
        *bus.targets.lock().unwrap() = Some(vec![]);
        let (_, fin) = st.status(3);
        assert!(!st.any_running() && fin.is_empty());
        let log = log_lines(&d);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].message, "The drive is no longer connected; its test can no longer be followed.");
        assert!(!log[0].ok);
        // Nothing more is read afterwards.
        let calls = bus.calls().len();
        st.status(4);
        assert_eq!(bus.calls().len(), calls);
        drop(saved);
    }

    #[test]
    fn a_drive_whose_self_test_info_disappears_is_dropped_by_a_fresh_reading() {
        let (d, _g, _bus, st) = setup(true, "success", Answer::Ok);
        st.note_drives(&[health("inprogress", Some(60))], 1);
        let mut gone = health("inprogress", None);
        gone.selftest = None;
        assert!(st.note_drives(&[gone], 2).is_empty());
        assert!(!st.any_running());
        assert_eq!(log_lines(&d).len(), 1);
        // A drive missing from the whole list is also dropped by a reading that did succeed.
        st.note_drives(&[health("inprogress", Some(60))], 3);
        st.note_drives(&[], 4);
        assert!(st.any_running(), "an empty reading says nothing: it may have failed");
    }

    #[test]
    fn two_overlapping_status_calls_report_and_log_one_result() {
        let (d, _g, bus, st) = setup(true, "success", Answer::Ok);
        st.note_drives(&[health("inprogress", Some(60))], 1);
        *bus.state.lock().unwrap() = SelfTestState::from_raw("success", Some(0));
        *bus.barrier.lock().unwrap() = Some(Arc::new(std::sync::Barrier::new(2)));
        let (a, b) = std::thread::scope(|sc| {
            let x = sc.spawn(|| st.status(2));
            let y = sc.spawn(|| st.status(2));
            (x.join().unwrap(), y.join().unwrap())
        });
        assert_eq!(a.1.len() + b.1.len(), 1, "only one call owns the result");
        let log = log_lines(&d);
        assert_eq!(log.len(), 1, "{log:?}");
    }

    #[test]
    fn a_missing_message_tool_is_said_plainly() {
        let r = FakeRunner::new();
        match run_interactive(&r, &["/usr/bin/busctl".to_string()]) {
            Err(BusError::Failed(t)) => assert_eq!(t, "The system's message tool (busctl) is not installed."),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_running_test_is_followed_and_its_end_is_noticed_and_logged_once() {
        let (d, _g, bus, st) = setup(true, "success", Answer::Ok);
        st.note_drives(&[health("inprogress", Some(60))], 1);
        assert!(st.any_running());
        *bus.state.lock().unwrap() = SelfTestState::from_raw("inprogress", Some(60));
        let (s, fin) = st.status(2);
        assert_eq!((s.drives.len(), fin.len()), (1, 0));
        assert_eq!(s.drives[0].state.percent_done, Some(40));
        *bus.state.lock().unwrap() = SelfTestState::from_raw("error_read", Some(0));
        let (s, fin) = st.status(3);
        assert_eq!(fin.len(), 1);
        assert!(fin[0].state.failed && s.drives[0].state.failed);
        assert!(!st.any_running());
        // Not found twice, not logged twice.
        let (_, again) = st.status(4);
        assert!(again.is_empty());
        assert!(st.note_drives(&[health("error_read", None)], 5).is_empty());
        let log = log_lines(&d);
        assert_eq!(log.len(), 1);
        assert!(!log[0].ok && log[0].message.starts_with("Result: Failed"), "{:?}", log[0]);
    }

    #[test]
    fn the_hourly_read_notices_a_test_that_finished_while_nobody_looked() {
        let (d, _g, _bus, st) = setup(true, "success", Answer::Ok);
        assert!(st.note_drives(&[health("success", Some(0))], 1).is_empty(), "no test was known: nothing to report");
        st.note_drives(&[health("inprogress", Some(10))], 2);
        let fin = st.note_drives(&[health("success", Some(0))], 3);
        assert_eq!(fin.len(), 1);
        let log = log_lines(&d);
        assert!(log[0].ok && log[0].message.contains("Passed"), "{:?}", log[0]);
        // A drive without self-tests changes nothing.
        assert!(st.note_drives(&[DriveHealth { id: "x".into(), ..DriveHealth::default() }], 4).is_empty());
    }

    // ---- the real bus: what the commands look like ----

    #[test]
    fn the_real_calls_ask_the_system_to_prompt_and_set_no_time_limit() {
        let r = Arc::new(FakeRunner::new().reply(&["/usr/bin/busctl"], 0, b"", b""));
        let bus = BusctlBus::new(r.clone(), "salt".into());
        let t = target(true);
        bus.start(&t, TestKind::Long).unwrap();
        bus.abort(&t).unwrap();
        let calls = r.calls();
        assert_eq!(calls[0], ["/usr/bin/busctl", "--system", "--timeout=infinity", "--allow-interactive-authorization=yes", "call", "org.freedesktop.UDisks2", "/org/freedesktop/UDisks2/drives/Test_Drive_X", "org.freedesktop.UDisks2.Drive.Ata", "SmartSelftestStart", "sa{sv}", "extended", "0"]);
        assert_eq!(calls[1][8], "SmartSelftestAbort");
        assert_eq!(&calls[1][9..], ["a{sv}", "0"]);
        for c in &calls {
            assert!(!c.iter().any(|a| a == "pkexec" || a == "sudo"), "no elevated command: {c:?}");
        }
        // The NVMe drive's own interface is used for it.
        let n = Target { iface: Iface::Nvme, ..t };
        bus.start(&n, TestKind::Short).unwrap();
        assert_eq!(r.calls()[2][7], "org.freedesktop.UDisks2.NVMe.Controller");
    }

    #[test]
    fn the_systems_no_is_told_from_a_breakage() {
        let refused = |msg: &str| classify(msg) == BusError::Refused;
        assert!(refused("Call failed: Not authorized to perform operation"));
        assert!(refused("Call failed: Authentication is required to perform this operation"));
        assert!(refused("Call failed: The authentication dialog was dismissed"));
        assert!(refused("Call failed: org.freedesktop.PolicyKit1.Error.Cancelled: cancelled"));
        assert!(!refused("Call failed: Input/output error"));
        match classify("\n  Call failed: Device is busy\nmore") {
            BusError::Failed(m) => assert_eq!(m, "Call failed: Device is busy"),
            other => panic!("{other:?}"),
        }
        let r = Arc::new(FakeRunner::new().reply(&["/usr/bin/busctl"], 1, b"", b"Call failed: Not authorized to perform operation"));
        assert_eq!(BusctlBus::new(r, "s".into()).start(&target(true), TestKind::Short), Err(BusError::Refused));
        // No message tool at all.
        assert!(matches!(BusctlBus::new(Arc::new(FakeRunner::new()), "s".into()).abort(&target(true)), Err(BusError::Failed(_))));
    }

    /// The guard asked for in the brief: no time limit, no kill, no cancel anywhere in the self-test code.
    #[test]
    fn no_timeout_or_kill_path_exists_in_this_file() {
        let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/health/selftest.rs")).unwrap();
        let code = src.split("#[cfg(test)]").next().unwrap();
        for bad in ["kill", "SIGTERM", "SIGKILL", "wait_timeout", "recv_timeout", "park_timeout", "Instant::now", "thread::sleep", "pkexec", "sudo", "Command::new", "Duration"] {
            assert!(!code.contains(bad), "selftest.rs must not contain {bad:?}");
        }
        assert!(code.contains("--timeout=infinity"));
    }

    #[test]
    fn the_real_service_lists_its_drives_and_reads_progress() {
        let fx = |n: &str| std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/udisks").join(n)).unwrap();
        let head = ["/usr/bin/busctl", "--system", "--json=short", "--timeout=4", "--allow-interactive-authorization=no"];
        let mut managed = head.to_vec();
        managed.extend(["call", "org.freedesktop.UDisks2", "/org/freedesktop/UDisks2", "org.freedesktop.DBus.ObjectManager"]);
        let mut prop = head.to_vec();
        prop.extend(["get-property", "org.freedesktop.UDisks2"]);
        let r = Arc::new(FakeRunner::new().reply(&managed, 0, &fx("managed-selftest.json"), b"").reply(&prop, 0, &fx("selftest-property-running.txt"), b""));
        let bus = BusctlBus::new(r.clone(), "salt".into());
        let targets = bus.targets().unwrap();
        assert_eq!(targets.len(), 4);
        let sata = targets.iter().find(|t| t.model == "Samsung SSD 850 EVO 1TB").unwrap();
        assert_eq!((sata.iface, sata.supported), (Iface::Ata, true));
        let nvme = targets.iter().find(|t| t.model == "Samsung SSD 970 PRO 2TB").unwrap();
        assert_eq!((nvme.iface, nvme.supported), (Iface::Nvme, true));
        let usb = targets.iter().find(|t| t.model == "Portable USB Disk").unwrap();
        assert!(!usb.supported, "a drive that does not support SMART has no buttons");
        let json = serde_json::to_string(&targets.iter().map(|t| &t.id).collect::<Vec<_>>()).unwrap();
        assert!(!json.contains("SERIAL"), "{json}");
        let state = bus.read(sata).unwrap();
        assert_eq!((state.status.as_str(), state.running, state.percent_done), ("inprogress", true, Some(70)));
        // Reading never asks for a password.
        for c in r.calls() {
            assert!(c.iter().any(|a| a == "--allow-interactive-authorization=no"), "{c:?}");
        }
    }
}
