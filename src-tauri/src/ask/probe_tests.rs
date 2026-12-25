//! The per-version probe: the owner's text leaves only after the installed Claude Code version passed the probe.

use super::probe::{Own, Probed, Refusal, Standing, Test, ALLOWED_FILE, FILE, MAX_REFUSED_AGE_S};
use super::remember::Remembered;
use super::run::{AskOutcome, NEW_OWN, NOT_KEPT, PROBE_TEXT, SYSTEM_PROMPT, VERSION_CHANGED, VERSION_FAILED};
use super::*;
use crate::runner::{Output, RunOpts, Runner, StreamHandle};
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

const NOW: i64 = 1_796_860_800 + 18 * 3600;
const CLAUDE: &str = "/opt/example/bin/claude";
const INIT_CLEAN: &str = include_str!("../../tests/fixtures/claude/init-clean.jsonl");
const V1: &str = "0.0.0-example";
const V2: &str = "0.0.1-example";

fn maren() -> ScrubCtx {
    ScrubCtx::new(Path::new("/home/maren"), &["maren", "Maren"], &["lumen-desk"])
}

/// A clean stream from `version` answering one group, with `init` changed by `f`.
fn stream_from(version: &str, f: &dyn Fn(&mut serde_json::Value)) -> Vec<u8> {
    let mut init: serde_json::Value = serde_json::from_str(INIT_CLEAN.trim()).unwrap();
    init["claude_code_version"] = version.into();
    f(&mut init);
    let reply = serde_json::json!({"answers":[{"group":1,"verdict":"look","what":"A made-up service gave up.","impact":"Widgets wait.","steps":[],"sure":"medium"}]});
    let r = serde_json::json!({"type":"result","subtype":"success","is_error":false,"num_turns":1,"permission_denials":[],"result":reply.to_string(),"usage":{"input_tokens":1,"output_tokens":1,"server_tool_use":{"web_search_requests":0,"web_fetch_requests":0}},"modelUsage":{"example-model":{}}});
    format!("{init}\n{r}\n").into_bytes()
}

fn clean(version: &str) -> Vec<u8> {
    stream_from(version, &|_| {})
}

/// The six accepted built-in plug-ins, as Claude Code lists them.
fn six(init: &mut serde_json::Value) {
    init["plugins"] = run::BUILTIN_PLUGINS.iter().map(|n| serde_json::json!({"name": n, "path": "builtin", "source": format!("{n}@builtin")})).collect();
}

/// What the scripted Claude Code does: its `--version` line, its reply to the probe, its reply to anything else.
struct Script {
    version: std::sync::Mutex<Vec<u8>>,
    probe: Vec<u8>,
    probe_hangs: bool,
    /// The probe's exit status.
    probe_status: i32,
    /// Set the stop flag as soon as the probe has answered.
    stop_after_probe: bool,
    /// The version `--version` says once the probe has run (Claude Code updated itself in between).
    after_probe: Option<String>,
    owner: Vec<u8>,
    seen: std::sync::Mutex<Vec<(Vec<String>, Vec<u8>)>>,
}

impl Script {
    fn new(version: &str, probe: Vec<u8>, owner: Vec<u8>) -> Script {
        Script { version: std::sync::Mutex::new(format!("{version} (Claude Code)\n").into_bytes()), probe, probe_hangs: false, probe_status: 0, stop_after_probe: false, after_probe: None, owner, seen: Default::default() }
    }

    fn set_version(&self, v: &str) {
        *self.version.lock().unwrap() = format!("{v} (Claude Code)\n").into_bytes();
    }

    fn seen(&self) -> Vec<(Vec<String>, Vec<u8>)> {
        self.seen.lock().unwrap().clone()
    }

    /// What was given on standard input, call by call, named: "version", "probe" or the owner's text.
    fn kinds(&self) -> Vec<String> {
        self.seen()
            .into_iter()
            .map(|(argv, input)| match () {
                _ if argv.get(1).map(String::as_str) == Some("--version") => "version".to_string(),
                _ if input == PROBE_TEXT.as_bytes() => "probe".to_string(),
                _ => String::from_utf8(input).unwrap(),
            })
            .collect()
    }
}

impl Runner for Script {
    fn run(&self, _: &[String]) -> std::io::Result<Output> {
        panic!("only run_with is used")
    }
    fn stream(&self, _: &[String]) -> std::io::Result<StreamHandle> {
        panic!("only run_with is used")
    }
    fn run_with(&self, argv: &[String], opts: &RunOpts) -> std::io::Result<Output> {
        assert_eq!(argv[0], CLAUDE);
        assert!(opts.clear_env && opts.cwd.is_some());
        if opts.cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled"));
        }
        self.seen.lock().unwrap().push((argv.to_vec(), opts.stdin.to_vec()));
        if argv.get(1).map(String::as_str) == Some("--version") {
            assert!(opts.stdin.is_empty() && opts.timeout <= Duration::from_secs(10));
            return Ok(Output { status: 0, stdout: self.version.lock().unwrap().clone(), stderr: Vec::new() });
        }
        assert_eq!(argv, run::claude_argv(Path::new(CLAUDE)).as_slice(), "the probe and the question use the same fixed arguments");
        let probe = opts.stdin == PROBE_TEXT.as_bytes();
        if probe {
            if let Some(v) = &self.after_probe {
                self.set_version(v);
            }
        }
        if probe && self.probe_hangs {
            let start = std::time::Instant::now();
            loop {
                if opts.cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
                    return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled"));
                }
                if start.elapsed() >= opts.timeout {
                    return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "too long"));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        if probe && self.stop_after_probe {
            opts.cancel.unwrap().store(true, Ordering::SeqCst);
        }
        Ok(Output { status: if probe { self.probe_status } else { 0 }, stdout: if probe { self.probe.clone() } else { self.owner.clone() }, stderr: Vec::new() })
    }
}

struct Bench {
    d: tempfile::TempDir,
    room: PathBuf,
    rem: Remembered,
    probed: Probed,
    store: AskStore,
}

fn bench() -> Bench {
    let d = tempfile::tempdir().unwrap();
    let room = d.path().join("room");
    std::fs::create_dir(&room).unwrap();
    std::fs::set_permissions(&room, std::fs::Permissions::from_mode(0o700)).unwrap();
    let rem = Remembered::open(d.path().join(super::remember::FILE));
    let probed = Probed::open(d.path().join(FILE));
    Bench { d, room, rem, probed, store: AskStore::default() }
}

fn question() -> Question {
    let line = "frobnication queue stalled after 3 retries";
    let g = QGroup {
        key: "example-widgetd\u{1f}frobnication queue stalled".to_string(),
        finding_id: "u1".to_string(),
        title: String::new(),
        source: "example-widgetd".to_string(),
        norm: crate::logs::normalize(line),
        samples: vec![format!("{line} on lumen-desk for maren")],
        count: 2,
        timing: "twice today".to_string(),
    };
    Question { groups: vec![g], distro: Some("Example Linux".to_string()), kernel: Some("6.18.1-example-1".to_string()) }
}

/// Opens a preview and presses Send on it.
fn send(b: &Bench, r: &dyn Runner) -> (AskPreview, AskOutcome) {
    let (p, out, _) = send_seen(b, r);
    (p, out)
}

/// `send`, also giving the phases reported to the window, in order.
fn send_seen(b: &Bench, r: &dyn Runner) -> (AskPreview, AskOutcome, Vec<&'static str>) {
    let p = b.store.preview(question(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
    let room = b.room.clone();
    let phases = std::sync::Mutex::new(Vec::new());
    let out = ask_send_with(r, &b.store, &b.rem, &b.probed, Some(Path::new(CLAUDE)), &move || Ok(room.clone()), &p.token, p.version, None, &maren(), NOW, true, &|ph| phases.lock().unwrap().push(ph)).unwrap();
    (p, out, phases.into_inner().unwrap())
}

/// Presses "Allow and send" (`allow`) or Send again (None) on a preview already shown, at `now`.
fn press(b: &Bench, r: &dyn Runner, p: &AskPreview, allow: Option<&Own>, now: i64) -> Result<AskOutcome, String> {
    let room = b.room.clone();
    ask_send_with(r, &b.store, &b.rem, &b.probed, Some(Path::new(CLAUDE)), &move || Ok(room.clone()), &p.token, p.version, allow, &maren(), now, true, &|_| {})
}

/// The six and the named ones besides, all as Claude Code lists its own.
fn with_new(addons: &'static [&'static str]) -> impl Fn(&mut serde_json::Value) {
    move |i| {
        six(i);
        for n in addons {
            i["plugins"].as_array_mut().unwrap().push(serde_json::json!({"name": n, "path": "builtin", "source": format!("{n}@builtin")}));
        }
    }
}

fn own(addons: &[&str]) -> Own {
    Own { addons: addons.iter().map(|s| s.to_string()).collect() }
}

#[test]
fn a_passing_probe_is_remembered_and_then_the_owners_text_is_sent_once() {
    let b = bench();
    let r = Script::new(V1, stream_from(V1, &six), stream_from(V1, &six));
    let (p, out) = send(&b, &r);
    assert_eq!(out.state, "answered");
    assert_eq!(r.kinds(), vec!["version".to_string(), "probe".to_string(), "version".to_string(), p.text.clone()]);
    // The owner's bytes are exactly the preview's bytes.
    assert_eq!(r.seen()[3].1, p.text.as_bytes());
    assert!(b.probed.passed(V1, NOW));
    // The file: owner-only, the version and the time, nothing else.
    let path = b.d.path().join(FILE);
    let md = std::fs::symlink_metadata(&path).unwrap();
    assert!(md.file_type().is_file());
    assert_eq!(md.mode() & 0o777, 0o600);
    let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(doc, serde_json::json!({"version": V1, "checkedS": NOW}));
    // A new start reads it back.
    assert!(Probed::open(path).passed(V1, NOW));
}

#[test]
fn a_failing_probe_sends_nothing_of_the_owners_and_says_what_it_was() {
    let cases: Vec<(&str, Vec<u8>, Refusal)> = vec![
        ("started with a tool", stream_from(V1, &|i| i["tools"] = serde_json::json!(["Read"])), Refusal::Tool),
        ("started with a connector", stream_from(V1, &|i| i["mcp_servers"] = serde_json::json!([{"name":"x","status":"connected"}])), Refusal::Connector),
        ("started with a skill", stream_from(V1, &|i| i["skills"] = serde_json::json!(["x"])), Refusal::Skill),
        ("started with an add-on that is not Claude Code's own", stream_from(V1, &|i| i["plugins"] = serde_json::json!([{"name":"x","path":"/home/maren/x","source":"x@example"}])), Refusal::ForeignAddon),
        ("reported another version than the installed one", clean(V2), Refusal::OtherVersion),
        ("gave an answer Lunaris could not read", b"not json\n".to_vec(), Refusal::Unreadable),
    ];
    for (words, probe, why) in cases {
        let b = bench();
        let r = Script::new(V1, probe, clean(V1));
        let (p, out) = send(&b, &r);
        assert_eq!((out.state, out.message), ("not_sent", format!("In Lunaris's test, Claude Code {V1} {words}, so your text was not sent.")));
        let t = out.tested.unwrap();
        assert_eq!((t.claude.as_str(), t.at_s, t.earlier, t.own.is_empty()), (V1, NOW, false, true));
        assert_eq!(r.kinds(), vec!["version", "probe"], "{words}: only the version call and the probe ran");
        assert!(r.seen().iter().all(|(_, input)| input != p.text.as_bytes()), "{words}: the owner's text never left");
        assert!(!b.probed.passed(V1, NOW), "{words}");
        assert_eq!(b.probed.standing(V1, NOW), Standing::Refused { why, at_s: NOW });
        assert_eq!(b.rem.count(), 0, "{words}");
        // Its preview is spent: nothing waits for an answer.
        assert!(press(&b, &r, &p, None, NOW).is_err());
    }
}

#[test]
fn a_refused_test_is_remembered_for_a_day_and_try_again_forgets_it() {
    let tool = || stream_from(V1, &|i| i["tools"] = serde_json::json!(["Read"]));
    let b = bench();
    send(&b, &Script::new(V1, tool(), clean(V1)));
    // Pressing Send again spends no other test question, also after a restart of Lunaris; it says the same.
    let b = Bench { probed: Probed::open(b.d.path().join(FILE)), ..b };
    for now in [NOW, NOW + MAX_REFUSED_AGE_S] {
        let r = Script::new(V1, clean(V1), clean(V1));
        let p = b.store.preview(question(), Vec::new(), maren(), SYSTEM_PROMPT, now);
        let out = press(&b, &r, &p, None, now).unwrap();
        assert_eq!((out.state, out.message), ("not_sent", format!("In Lunaris's test, Claude Code {V1} started with a tool, so your text was not sent.")));
        assert!(out.tested.is_some_and(|t| t.earlier && t.at_s == NOW));
        assert_eq!(r.kinds(), vec!["version"]);
    }
    // "Try again" forgets it: the next Send tests, and the text goes once that passed.
    b.probed.forget_refused().unwrap();
    assert!(!b.d.path().join(FILE).exists());
    let r = Script::new(V1, clean(V1), clean(V1));
    let (p, out) = send(&b, &r);
    assert_eq!(out.state, "answered");
    assert_eq!(r.kinds(), vec!["version".to_string(), "probe".into(), "version".into(), p.text.clone()]);
    // It never takes a pass away.
    b.probed.forget_refused().unwrap();
    assert!(b.probed.passed(V1, NOW));
    // By itself: after a day, and at once for another version, or when it is dated in the future.
    for (version, at) in [(V1, NOW - MAX_REFUSED_AGE_S - 1), (V2, NOW), (V1, NOW + 60)] {
        let b = bench();
        b.probed.keep(Test { version: version.into(), at_s: at, own: Own::default(), refused: Some(Refusal::Tool) }).unwrap();
        let r = Script::new(V1, clean(V1), clean(V1));
        assert_eq!(send(&b, &r).1.state, "answered");
        assert_eq!(r.kinds()[1], "probe", "{version} {at}");
    }
}

#[test]
fn new_add_ons_of_claude_codes_own_are_asked_about_and_then_the_same_text_goes() {
    let new = || stream_from(V1, &with_new(&["cc-plugin-btw", "cc-plugin-buddy"]));
    let names = own(&["cc-plugin-btw", "cc-plugin-buddy"]);
    let b = bench();
    let r = Script::new(V1, new(), new());
    let (p, out) = send(&b, &r);
    assert_eq!((out.state, out.message.as_str()), ("new_own", NEW_OWN));
    let t = out.tested.unwrap();
    assert_eq!((&t.own, t.claude.as_str(), t.earlier), (&names, V1, false));
    assert_eq!(r.kinds(), vec!["version", "probe"], "nothing of the owner's was sent");
    assert!(b.probed.allowed().is_empty());
    // Until the answer: a plain Send, another choice of groups, an older version or other names send nothing.
    let fewer = own(&["cc-plugin-btw"]);
    let more = own(&["cc-plugin-btw", "cc-plugin-buddy", "cc-plugin-diff"]);
    assert_eq!(press(&b, &r, &p, None, NOW).err().as_deref(), Some(GONE));
    assert_eq!(b.store.reselect(&p.token, &[0], NOW).err().as_deref(), Some(GONE));
    for other in [&fewer, &more, &Own::default()] {
        assert_eq!(press(&b, &r, &p, Some(other), NOW).err().as_deref(), Some(GONE));
    }
    assert_eq!(press(&b, &r, &AskPreview { version: p.version + 1, ..p.clone() }, Some(&names), NOW).err().as_deref(), Some(CHANGED));
    // Nor can the names be given with a preview that was not held for them.
    let fresh = b.store.preview(question(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
    assert_eq!(press(&b, &r, &fresh, Some(&names), NOW).err().as_deref(), Some(GONE));
    assert_eq!(r.kinds().len(), 2, "none of these ran anything");
    assert!(b.probed.allowed().is_empty());
    // "Allow and send": the text shown before, byte for byte, once, and no other test question.
    let out = press(&b, &r, &p, Some(&names), NOW).unwrap();
    assert_eq!(out.state, "answered");
    assert_eq!(r.kinds()[2..], ["version".to_string(), "version".into(), p.text.clone()]);
    assert_eq!(b.probed.allowed(), names);
    // The exact names are written down, whatever the window shows.
    assert_eq!(std::fs::read_to_string(b.d.path().join(ALLOWED_FILE)).unwrap(), r#"{"addons":["cc-plugin-btw","cc-plugin-buddy"]}"#);
    assert_eq!(std::fs::metadata(b.d.path().join(ALLOWED_FILE)).unwrap().mode() & 0o777, 0o600);
    // A second press finds nothing to send.
    assert!(press(&b, &r, &p, Some(&names), NOW).is_err());
    assert_eq!(r.kinds().len(), 5);
    // Remembered by name: no question after a restart, nor for the next version with the same ones (tested first).
    let b = Bench { probed: Probed::open(b.d.path().join(FILE)), ..b };
    let (_, out) = send(&b, &r);
    assert_eq!(out.state, "answered");
    let v2 = stream_from(V2, &with_new(&["cc-plugin-buddy"]));
    let r2 = Script::new(V2, v2.clone(), v2);
    let (p2, out) = send(&b, &r2);
    assert_eq!(out.state, "answered");
    assert_eq!(r2.kinds(), vec!["version".to_string(), "probe".into(), "version".into(), p2.text.clone()]);
    // Another new one is asked about again, alone.
    b.probed.forget(V2).unwrap();
    let r3 = Script::new(V2, stream_from(V2, &with_new(&["cc-plugin-buddy", "cc-plugin-diff"])), clean(V2));
    assert_eq!(send(&b, &r3).1.tested.unwrap().own, own(&["cc-plugin-diff"]));
}

#[test]
fn taking_a_permission_back_asks_again_before_anything_is_sent() {
    let b = bench();
    let new = || stream_from(V1, &with_new(&["cc-plugin-btw", "cc-plugin-buddy"]));
    let r = Script::new(V1, new(), new());
    let (p, _) = send(&b, &r);
    press(&b, &r, &p, Some(&own(&["cc-plugin-btw", "cc-plugin-buddy"])), NOW).unwrap();
    assert!(b.probed.passed(V1, NOW));
    b.probed.stop_allowing("btw").unwrap();
    assert!(b.probed.passed(V1, NOW), "only the exact name counts");
    b.probed.stop_allowing("cc-plugin-btw").unwrap();
    assert!(!b.probed.passed(V1, NOW));
    // Also after a restart. The test is remembered, so no other test question is spent on it.
    let b = Bench { probed: Probed::open(b.d.path().join(FILE)), ..b };
    let r = Script::new(V1, new(), new());
    let (_, out) = send(&b, &r);
    assert_eq!(out.state, "new_own");
    let t = out.tested.unwrap();
    assert_eq!((t.own, t.earlier), (own(&["cc-plugin-btw"]), true));
    assert_eq!(r.kinds(), vec!["version"]);
    // "Try again" is possible here too.
    b.probed.forget_refused().unwrap();
    assert_eq!(b.probed.standing(V1, NOW), Standing::Unknown);
}

/// `inner`, with `f` done just before its call number `at` (from 0) is answered: something that happens meanwhile.
struct Meanwhile<'a> {
    inner: &'a Script,
    at: usize,
    f: &'a (dyn Fn() + Send + Sync),
}

impl Runner for Meanwhile<'_> {
    fn run(&self, argv: &[String]) -> std::io::Result<Output> {
        self.inner.run(argv)
    }
    fn stream(&self, argv: &[String]) -> std::io::Result<StreamHandle> {
        self.inner.stream(argv)
    }
    fn run_with(&self, argv: &[String], opts: &RunOpts) -> std::io::Result<Output> {
        if self.inner.seen().len() == self.at {
            (self.f)();
        }
        self.inner.run_with(argv, opts)
    }
}

#[test]
fn a_permission_taken_back_while_a_send_is_under_way_stops_it() {
    let new = || stream_from(V1, &with_new(&["cc-plugin-btw", "cc-plugin-buddy"]));
    let names = own(&["cc-plugin-btw", "cc-plugin-buddy"]);
    // A first Send: the version, the test question, the version again. A later one: the version, the version again.
    for (tested, at, ran) in [(false, 1, vec!["version", "probe"]), (false, 2, vec!["version", "probe", "version"]), (true, 0, vec!["version"]), (true, 1, vec!["version", "version"])] {
        let b = bench();
        b.probed.allow(&names).unwrap();
        if tested {
            b.probed.keep(Test { version: V1.into(), at_s: NOW - 60, own: names.clone(), refused: None }).unwrap();
        }
        let s = Script::new(V1, new(), new());
        let back = || b.probed.stop_allowing("cc-plugin-btw").unwrap();
        let (p, out, phases) = send_seen(&b, &Meanwhile { inner: &s, at, f: &back });
        assert_eq!((out.state, s.kinds()), ("new_own", ran.iter().map(|k| k.to_string()).collect()), "{tested} {at}: the text never left");
        assert!(!phases.contains(&run::PHASE_ASKING), "{tested} {at}");
        let t = out.tested.unwrap();
        assert_eq!((t.own, t.earlier, t.at_s), (own(&["cc-plugin-btw"]), tested, if tested { NOW - 60 } else { NOW }));
        // It is asked about like any new one, with the same text.
        assert_eq!(press(&b, &s, &p, Some(&own(&["cc-plugin-btw"])), NOW).unwrap().state, "answered");
    }
    // Also when the test was forgotten in the same moment, and when it could not be written down.
    let b = bench();
    b.probed.allow(&names).unwrap();
    b.probed.keep(Test { version: V1.into(), at_s: NOW, own: names.clone(), refused: None }).unwrap();
    let s = Script::new(V1, new(), new());
    let both = || {
        b.probed.stop_allowing("cc-plugin-btw").unwrap();
        b.probed.forget_refused().unwrap();
    };
    assert_eq!(send(&b, &Meanwhile { inner: &s, at: 1, f: &both }).1.state, "new_own");
    assert_eq!(s.kinds(), vec!["version", "version"]);
    // Taking back a name this version does not show stops nothing.
    let b = bench();
    b.probed.allow(&own(&["cc-plugin-btw", "cc-plugin-buddy", "cc-plugin-diff"])).unwrap();
    let s = Script::new(V1, new(), new());
    let other = || b.probed.stop_allowing("cc-plugin-diff").unwrap();
    assert_eq!(send(&b, &Meanwhile { inner: &s, at: 2, f: &other }).1.state, "answered");
}

#[test]
fn a_helper_lunaris_does_not_know_sends_nothing_whatever_was_allowed_before() {
    let helper = || stream_from(V1, &|i| i["agents"] = serde_json::json!(["Explore", "example-helper"]));
    let refused = format!("In Lunaris's test, Claude Code {V1} started with a helper Lunaris does not know, so your text was not sent. A newer Lunaris may know it.");
    let b = bench();
    let r = Script::new(V1, helper(), helper());
    let (p, out) = send(&b, &r);
    assert_eq!((out.state, out.message.as_str()), ("not_sent", refused.as_str()));
    assert!(out.tested.unwrap().own.is_empty(), "nothing to allow");
    assert_eq!(r.kinds(), vec!["version", "probe"]);
    assert!(press(&b, &r, &p, None, NOW).is_err());
    // The next Send says the same from memory.
    assert_eq!(send(&b, &r).1.message, refused);
    assert_eq!(r.kinds().len(), 3);
    // An earlier build of this version could allow helpers, and count a test on them. Neither counts now; what it
    // allowed of Claude Code's own add-ons still does.
    let b = bench();
    let put = |name: &str, body: String| {
        std::fs::write(b.d.path().join(name), body).unwrap();
        std::fs::set_permissions(b.d.path().join(name), std::fs::Permissions::from_mode(0o600)).unwrap();
    };
    put(ALLOWED_FILE, r#"{"addons":["cc-plugin-btw"],"helpers":["example-helper"]}"#.into());
    put(FILE, format!(r#"{{"version":"{V1}","checkedS":{NOW},"own":{{"addons":["cc-plugin-btw"],"helpers":["example-helper"]}}}}"#));
    let b = Bench { probed: Probed::open(b.d.path().join(FILE)), ..b };
    assert_eq!(serde_json::to_value(b.probed.allowed()).unwrap(), serde_json::json!({"addons":["cc-plugin-btw"]}));
    assert!(!b.probed.passed(V1, NOW));
    let r = Script::new(V1, helper(), helper());
    let (_, out) = send(&b, &r);
    assert_eq!((out.state, out.message.as_str()), ("not_sent", refused.as_str()));
    assert_eq!(r.kinds(), vec!["version", "probe"]);
    // Writing the list again leaves the helper out of the file.
    b.probed.allow(&own(&["cc-plugin-buddy"])).unwrap();
    assert!(!std::fs::read_to_string(b.d.path().join(ALLOWED_FILE)).unwrap().contains("helper"));
}

#[test]
fn a_question_left_open_is_closed_like_any_other_preview() {
    let new = || stream_from(V1, &with_new(&["cc-plugin-btw"]));
    let names = own(&["cc-plugin-btw"]);
    // "Not now", or the window closed.
    let b = bench();
    let r = Script::new(V1, new(), new());
    let (p, _) = send(&b, &r);
    b.store.close(&p.token);
    assert_eq!(press(&b, &r, &p, Some(&names), NOW).err().as_deref(), Some(GONE));
    // A stop that comes late: nothing is sent and nothing is allowed.
    let b = bench();
    let (p, _) = send(&b, &r);
    assert!(!b.store.cancel(&p.token));
    assert_eq!(press(&b, &r, &p, Some(&names), NOW).unwrap().state, "cancelled");
    assert!(b.probed.allowed().is_empty());
    // The ten minutes run from when the text was shown, not from the question.
    let b = bench();
    let (p, _) = send(&b, &r);
    assert_eq!(press(&b, &r, &p, Some(&names), NOW + 600).err().as_deref(), Some(GONE));
    // A Stop during the test ends it: no question is held.
    let b = bench();
    let mut s = Script::new(V1, new(), new());
    s.stop_after_probe = true;
    let (p, out) = send(&b, &s);
    assert_eq!(out.state, "cancelled");
    assert_eq!(press(&b, &s, &p, Some(&names), NOW).err().as_deref(), Some(GONE));
    // While another send runs, "Allow and send" waits its turn and stays possible.
    let b = bench();
    let (p, _) = send(&b, &r);
    let other = b.store.preview(question(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
    b.store.take_alone(&other.token, other.version, None, NOW).unwrap();
    assert_eq!(press(&b, &r, &p, Some(&names), NOW).err().as_deref(), Some(BUSY));
    b.store.finish(&other.token);
    assert_eq!(press(&b, &r, &p, Some(&names), NOW).unwrap().state, "answered");
}

#[test]
fn what_was_allowed_must_be_written_down_before_anything_is_sent() {
    let b = bench();
    let r = Script::new(V1, stream_from(V1, &with_new(&["cc-plugin-btw"])), clean(V1));
    let (p, _) = send(&b, &r);
    // Nothing can be put in place of a folder.
    std::fs::create_dir(b.d.path().join(ALLOWED_FILE)).unwrap();
    std::fs::write(b.d.path().join(ALLOWED_FILE).join("x"), "x").unwrap();
    let out = press(&b, &r, &p, Some(&own(&["cc-plugin-btw"])), NOW).unwrap();
    assert_eq!((out.state, out.message.as_str()), ("not_sent", NOT_KEPT));
    assert_eq!(r.kinds(), vec!["version", "probe"]);
    assert!(b.probed.allowed().is_empty());
}

#[test]
fn a_new_add_on_that_first_shows_with_the_answer_throws_it_away_and_is_asked_about_next_time() {
    let new = || stream_from(V1, &with_new(&["cc-plugin-btw"]));
    let b = bench();
    b.probed.remember(V1, NOW).unwrap();
    let r = Script::new(V1, new(), new());
    let (_, out) = send(&b, &r);
    assert_eq!(out.state, "unsafe");
    assert!(out.message.starts_with("Your text was sent, but Claude Code started with a new add-on of its own"), "{}", out.message);
    assert!(out.tested.is_none() && !b.probed.any());
    let (_, out) = send(&b, &r);
    assert_eq!(out.state, "new_own");
}

#[test]
fn only_a_private_plain_list_of_plain_names_is_believed() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(ALLOWED_FILE);
    let open = || Probed::open(d.path().join(FILE)).allowed();
    let write = |body: &str, mode: u32| {
        let _ = std::fs::remove_file(&path);
        std::fs::write(&path, body).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let good = r#"{"addons":["cc-plugin-btw"]}"#;
    write(good, 0o600);
    assert_eq!(open(), own(&["cc-plugin-btw"]));
    write(good, 0o644);
    assert!(open().is_empty(), "readable by others");
    let long: Vec<String> = (0..65).map(|i| format!("\"x{i}\"")).collect();
    for junk in ["not json", "[]", r#"{"addons":["a b"]}"#, r#"{"addons":["a","a"]}"#, r#"{"addons":["a"],"tools":["Bash"]}"#, r#"{"addons":"a"}"#, &format!(r#"{{"addons":[{}]}}"#, long.join(",")), &format!("{good}{}", " ".repeat(17_000))] {
        write(junk, 0o600);
        assert!(open().is_empty(), "{}", &junk[..junk.len().min(60)]);
    }
    let real = d.path().join("elsewhere.json");
    write(good, 0o600);
    std::fs::rename(&path, &real).unwrap();
    symlink(&real, &path).unwrap();
    assert!(open().is_empty(), "a link");
    // Allowing replaces the link and never writes through it. Odd names cannot get in.
    let p = Probed::open(d.path().join(FILE));
    assert!(p.allow(&own(&["a b"])).is_err() && p.allowed().is_empty());
    p.allow(&own(&["cc-plugin-diff"])).unwrap();
    assert_eq!(std::fs::read_to_string(&real).unwrap(), good);
    assert_eq!(open(), own(&["cc-plugin-diff"]));
}

#[test]
fn going_back_to_an_older_lunaris_and_forward_again_stays_safe() {
    // The file as every Lunaris before this one read it.
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct Before {
        version: String,
        checked_s: i64,
    }
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(FILE);
    let p = Probed::open(path.clone());
    let before = || serde_json::from_slice::<Before>(&std::fs::read(&path).unwrap()).ok().map(|b| (b.version, b.checked_s));
    // A pass with nothing new is the same file as ever; an old one is read as ever.
    p.remember(V1, NOW).unwrap();
    assert_eq!(before(), Some((V1.to_string(), NOW)));
    std::fs::write(&path, format!(r#"{{"version":"{V2}","checkedS":{NOW}}}"#)).unwrap();
    assert!(Probed::open(path.clone()).passed(V2, NOW));
    // A pass that rests on an allowed name, and a refused test, are no pass for the older one: it tests again first.
    p.allow(&own(&["cc-plugin-btw"])).unwrap();
    p.keep(Test { version: V1.into(), at_s: NOW, own: own(&["cc-plugin-btw"]), refused: None }).unwrap();
    assert!(p.passed(V1, NOW) && before().is_none());
    p.keep(Test { version: V1.into(), at_s: NOW, own: Own::default(), refused: Some(Refusal::Connector) }).unwrap();
    assert!(!p.passed(V1, NOW) && before().is_none());
}

#[test]
fn a_probe_that_cannot_answer_sends_nothing_either() {
    let signin = include_bytes!("../../tests/fixtures/claude/not-signed-in.jsonl").to_vec();
    let signin = String::from_utf8(signin).unwrap().replace("0.0.0-example", V1).into_bytes();
    let b = bench();
    let r = Script::new(V1, signin, clean(V1));
    let (_, out) = send(&b, &r);
    assert_eq!(out.state, "not_signed_in");
    assert_eq!(r.kinds(), vec!["version", "probe"]);
    // It says nothing about the version, so nothing is remembered: after signing in, the next Send tests.
    assert!(!b.probed.any() && !b.d.path().join(FILE).exists());
    // The same when a new add-on shows beside it.
    let mut lines: Vec<serde_json::Value> = include_str!("../../tests/fixtures/claude/not-signed-in.jsonl").lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    with_new(&["cc-plugin-btw"])(&mut lines[0]);
    let r = Script::new(V1, lines.iter().map(|l| format!("{l}\n")).collect::<String>().into_bytes(), clean(V1));
    assert_eq!(send(&b, &r).1.state, "not_signed_in");
    assert!(!b.probed.any());
    // An unreadable version: nothing but the version call.
    let b = bench();
    let r = Script::new(V1, clean(V1), clean(V1));
    r.set_version("not a version");
    let (_, out) = send(&b, &r);
    assert_eq!((out.state, out.message.as_str()), ("failed", VERSION_FAILED));
    assert_eq!(r.kinds(), vec!["version"]);
}

#[test]
fn the_same_version_is_not_probed_again_and_a_new_one_is() {
    let b = bench();
    let r = Script::new(V1, clean(V1), clean(V1));
    let (p1, first) = send(&b, &r);
    assert_eq!(first.state, "answered");
    let (p2, second) = send(&b, &r);
    assert_eq!(second.state, "answered");
    assert_eq!(r.kinds(), vec!["version".to_string(), "probe".into(), "version".into(), p1.text.clone(), "version".into(), "version".into(), p2.text.clone()], "no probe the second time");
    // Claude Code updated itself: the next Send probes again before the owner's text leaves.
    let r2 = Script::new(V2, clean(V2), clean(V2));
    let (p3, third) = send(&b, &r2);
    assert_eq!(third.state, "answered");
    assert_eq!(r2.kinds(), vec!["version".to_string(), "probe".into(), "version".into(), p3.text.clone()]);
    assert!(b.probed.passed(V2, NOW) && !b.probed.passed(V1, NOW));
    // And if the new version's probe fails, nothing of the owner's goes.
    let b = bench();
    b.probed.remember(V1, NOW).unwrap();
    let r3 = Script::new(V2, stream_from(V2, &|i| i["tools"] = serde_json::json!(["Bash"])), clean(V2));
    let (_, out) = send(&b, &r3);
    assert_eq!(out.state, "not_sent");
    assert_eq!(r3.kinds(), vec!["version", "probe"]);
}

#[test]
fn a_real_reply_that_fails_the_check_removes_the_stored_pass() {
    let b = bench();
    b.probed.remember(V1, NOW).unwrap();
    // The probe passed earlier, but this reply shows an eighth thing attached: discarded, and the pass goes.
    let r = Script::new(V1, clean(V1), stream_from(V1, &|i| i["mcp_servers"] = serde_json::json!([{"name":"x","status":"connected"}])));
    let (p, out) = send(&b, &r);
    assert_eq!(out.state, "unsafe");
    assert!(out.opinions.is_empty());
    assert_eq!(b.rem.count(), 0);
    assert_eq!(r.kinds(), vec!["version".to_string(), "version".into(), p.text.clone()]);
    assert!(!b.probed.any());
    assert!(!b.d.path().join(FILE).exists());
    // So the next Send probes again first.
    let r2 = Script::new(V1, clean(V1), clean(V1));
    let (p2, again) = send(&b, &r2);
    assert_eq!(again.state, "answered");
    assert_eq!(r2.kinds(), vec!["version".to_string(), "probe".into(), "version".into(), p2.text.clone()]);
}

#[test]
fn stopping_during_the_probe_sends_nothing() {
    let b = bench();
    let mut r = Script::new(V1, clean(V1), clean(V1));
    r.probe_hangs = true;
    let p = b.store.preview(question(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
    let room = b.room.clone();
    let out = std::thread::scope(|s| {
        let stopper = s.spawn(|| {
            // Stop once the probe is under way.
            while !r.kinds().iter().any(|k| k == "probe") {
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(b.store.cancel(&p.token));
        });
        let out = ask_send_with(&r, &b.store, &b.rem, &b.probed, Some(Path::new(CLAUDE)), &move || Ok(room.clone()), &p.token, p.version, None, &maren(), NOW, true, &|_| {}).unwrap();
        stopper.join().unwrap();
        out
    });
    assert_eq!(out.state, "cancelled");
    assert_eq!(r.kinds(), vec!["version", "probe"]);
    assert!(!b.probed.any());
    assert_eq!(b.rem.count(), 0);
}

#[test]
fn only_a_private_plain_file_of_ours_is_believed() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(FILE);
    let body = serde_json::json!({"version": V1, "checkedS": 1}).to_string();
    let write = |mode: u32| {
        let _ = std::fs::remove_file(&path);
        std::fs::write(&path, &body).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    write(0o600);
    assert!(Probed::open(path.clone()).passed(V1, 1));
    write(0o644);
    assert!(!Probed::open(path.clone()).any(), "readable by others");
    // A link to a good file.
    let real = d.path().join("elsewhere.json");
    std::fs::write(&real, &body).unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::remove_file(&path).unwrap();
    symlink(&real, &path).unwrap();
    assert!(!Probed::open(path.clone()).any(), "a link");
    std::fs::remove_file(&path).unwrap();
    for junk in [r#"{"version":"0.0.0-example"}"#, r#"{"version":"0.0.0-example","checkedS":1,"extra":true}"#, r#"{"version":"0.0.0 (Claude Code)","checkedS":1}"#, r#"{"version":"x","checkedS":1}"#, "not json"] {
        std::fs::write(&path, junk).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!Probed::open(path.clone()).any(), "{junk}");
    }
    // Writing replaces a link there (never written through) and keeps nothing but the version and the time.
    std::fs::remove_file(&path).unwrap();
    symlink(&real, &path).unwrap();
    let p = Probed::open(path.clone());
    p.remember(V2, 7).unwrap();
    assert!(std::fs::symlink_metadata(&path).unwrap().file_type().is_file());
    assert_eq!(std::fs::read_to_string(&real).unwrap(), body, "the link's target is untouched");
    assert!(p.remember("not a version", 8).is_err());
    assert!(p.passed(V2, 7) && !p.passed("", 7));
    // Forgetting another version leaves this one alone.
    p.forget(V1).unwrap();
    assert!(p.passed(V2, 7));
    p.forget(V2).unwrap();
    assert!(!p.any() && !path.exists());
}

#[test]
fn a_version_change_right_after_the_probe_sends_nothing() {
    let b = bench();
    let mut r = Script::new(V1, clean(V1), clean(V1));
    r.after_probe = Some(V2.to_string());
    let (p, out) = send(&b, &r);
    assert_eq!((out.state, out.message.as_str()), ("failed", VERSION_CHANGED));
    assert_eq!(r.kinds(), vec!["version", "probe", "version"], "the owner's text never ran");
    assert!(r.seen().iter().all(|(_, input)| input != p.text.as_bytes()));
    // The version that passed is remembered; the new one is not.
    assert!(b.probed.passed(V1, NOW) && !b.probed.passed(V2, NOW));
    // With a stored pass, a change between the two reads also sends nothing.
    let b = bench();
    b.probed.remember(V1, NOW).unwrap();
    struct Flip(Script, std::sync::atomic::AtomicUsize);
    impl Runner for Flip {
        fn run(&self, a: &[String]) -> std::io::Result<Output> {
            self.0.run(a)
        }
        fn stream(&self, a: &[String]) -> std::io::Result<StreamHandle> {
            self.0.stream(a)
        }
        fn run_with(&self, argv: &[String], opts: &RunOpts) -> std::io::Result<Output> {
            let out = self.0.run_with(argv, opts);
            if self.1.fetch_add(1, Ordering::SeqCst) == 0 {
                self.0.set_version(V2);
            }
            out
        }
    }
    let f = Flip(Script::new(V1, clean(V1), clean(V1)), Default::default());
    let (p, out) = send(&b, &f);
    assert_eq!(out.message, VERSION_CHANGED);
    assert_eq!(f.0.kinds(), vec!["version", "version"]);
    assert!(f.0.seen().iter().all(|(_, input)| input != p.text.as_bytes()));
}

#[test]
fn the_window_is_told_checking_exactly_when_the_probe_runs() {
    // No pass: checking, then asking.
    let b = bench();
    let r = Script::new(V1, clean(V1), clean(V1));
    let (_, out, phases) = send_seen(&b, &r);
    assert_eq!(out.state, "answered");
    assert_eq!(phases, vec![run::PHASE_CHECKING, run::PHASE_ASKING]);
    // A pass for this version: asking only.
    let r = Script::new(V1, clean(V1), clean(V1));
    let (_, _, phases) = send_seen(&b, &r);
    assert_eq!(phases, vec![run::PHASE_ASKING]);
    assert_eq!(r.kinds()[..2], ["version", "version"]);
    // Claude Code updated itself (a pass is stored, for another version): checking again.
    let r = Script::new(V2, clean(V2), clean(V2));
    let (_, _, phases) = send_seen(&b, &r);
    assert_eq!(phases, vec![run::PHASE_CHECKING, run::PHASE_ASKING]);
    // A failing probe: checking only, never asking.
    let b = bench();
    let r = Script::new(V1, stream_from(V1, &|i| i["tools"] = serde_json::json!(["Read"])), clean(V1));
    let (_, _, phases) = send_seen(&b, &r);
    assert_eq!(phases, vec![run::PHASE_CHECKING]);
    // An unreadable version: no phase at all.
    let b = bench();
    let r = Script::new(V1, clean(V1), clean(V1));
    r.set_version("odd");
    assert!(send_seen(&b, &r).2.is_empty());
}

#[test]
fn a_pass_counts_for_a_week_and_never_from_the_future() {
    use super::probe::MAX_PASS_AGE_S;
    let b = bench();
    b.probed.remember(V1, NOW).unwrap();
    assert!(b.probed.passed(V1, NOW) && b.probed.passed(V1, NOW + MAX_PASS_AGE_S));
    assert!(!b.probed.passed(V1, NOW + MAX_PASS_AGE_S + 1), "older than a week");
    assert!(!b.probed.passed(V1, NOW - 1), "dated in the future");
    // Read back from the file, the same.
    let again = Probed::open(b.d.path().join(FILE));
    assert!(again.passed(V1, NOW + 3600) && !again.passed(V1, NOW + MAX_PASS_AGE_S + 1) && !again.passed(V1, NOW - 1));
    // In a send: an old pass, or one from the future, means the probe runs first.
    for at in [NOW - MAX_PASS_AGE_S - 1, NOW + 60] {
        let b = bench();
        b.probed.remember(V1, at).unwrap();
        let r = Script::new(V1, clean(V1), clean(V1));
        let (p, out) = send(&b, &r);
        assert_eq!(out.state, "answered");
        assert_eq!(r.kinds(), vec!["version".to_string(), "probe".into(), "version".into(), p.text.clone()], "pass at {at}");
        assert!(b.probed.passed(V1, NOW), "renewed");
    }
}

#[test]
fn the_less_common_probe_paths_send_nothing_or_go_on_as_they_should() {
    // The probe times out: nothing of the owner's is sent.
    let b = bench();
    let mut r = Script::new(V1, clean(V1), clean(V1));
    r.probe_hangs = true;
    let pending = Pending { text: "Group 1 …".into(), keys: vec!["k".into()], cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)) };
    let out = run::ask_checked(&r, Some(Path::new(CLAUDE)), &b.room, &pending, &b.probed, NOW, Duration::from_millis(50), true, &|_| {});
    assert_eq!(out.state, "timed_out");
    assert_eq!(r.kinds(), vec!["version", "probe"]);
    assert!(!b.probed.any());
    // The probe exits non-zero with an otherwise clean answer: not a pass.
    let b = bench();
    let mut r = Script::new(V1, clean(V1), clean(V1));
    r.probe_status = 1;
    let (_, out) = send(&b, &r);
    assert_eq!(out.state, "failed");
    assert_eq!(r.kinds(), vec!["version", "probe"]);
    assert!(!b.probed.any());
    // Stop arrives between a passing probe and the second version read: nothing more runs.
    let b = bench();
    let mut r = Script::new(V1, clean(V1), clean(V1));
    r.stop_after_probe = true;
    let (_, out) = send(&b, &r);
    assert_eq!(out.state, "cancelled");
    assert_eq!(r.kinds(), vec!["version", "probe"]);
    // The pass cannot be written down: the send still goes ahead (the probe passed), and nothing is believed later.
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("file"), "x").unwrap();
    let b = Bench { probed: Probed::open(d.path().join("file").join(FILE)), ..bench() };
    let r = Script::new(V1, clean(V1), clean(V1));
    let (p, out) = send(&b, &r);
    assert_eq!(out.state, "answered");
    assert_eq!(r.kinds(), vec!["version".to_string(), "probe".into(), "version".into(), p.text.clone()]);
    assert!(!b.probed.any());
}

#[test]
fn a_refused_reply_says_the_text_was_sent_and_a_refused_probe_says_nothing_was() {
    assert!(run::message_for("unsafe").starts_with("Your text was sent, but"));
    assert!(run::message_for("unsafe").contains("Pressing Send again sends it again."));
    for nothing in [NEW_OWN, NOT_KEPT, VERSION_FAILED, VERSION_CHANGED] {
        assert!(nothing.contains("did not send anything") || nothing.contains("nothing was sent") || nothing.contains("your text was not sent"), "{nothing}");
    }
}
