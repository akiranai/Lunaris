//! The per-version probe: the owner's text leaves only after the installed Claude Code version passed the probe.

use super::probe::{Probed, FILE};
use super::remember::Remembered;
use super::run::{AskOutcome, PROBE_TEXT, PROBE_UNSAFE, SYSTEM_PROMPT, VERSION_CHANGED, VERSION_FAILED};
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
    let out = ask_send_with(r, &b.store, &b.rem, &b.probed, Some(Path::new(CLAUDE)), &move || Ok(room.clone()), &p.token, p.version, &maren(), NOW, true, &|ph| phases.lock().unwrap().push(ph)).unwrap();
    (p, out, phases.into_inner().unwrap())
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
fn a_failing_probe_sends_nothing_of_the_owners_and_remembers_nothing() {
    let extra = |i: &mut serde_json::Value| {
        six(i);
        i["plugins"].as_array_mut().unwrap().push(serde_json::json!({"name":"cc-plugin-extra","path":"builtin","source":"cc-plugin-extra@builtin"}));
    };
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("a seventh plug-in", stream_from(V1, &extra)),
        ("a renamed plug-in", stream_from(V1, &|i| { six(i); i["plugins"][0]["name"] = "cc-plugin-agents-mdx".into(); i["plugins"][0]["source"] = "cc-plugin-agents-mdx@builtin".into(); })),
        ("a tool", stream_from(V1, &|i| i["tools"] = serde_json::json!(["Read"]))),
        ("a connector", stream_from(V1, &|i| i["mcp_servers"] = serde_json::json!([{"name":"x","status":"connected"}]))),
        ("a skill", stream_from(V1, &|i| i["skills"] = serde_json::json!(["x"]))),
        ("another version in the stream", clean(V2)),
    ];
    for (name, probe) in cases {
        let b = bench();
        let r = Script::new(V1, probe, clean(V1));
        let (p, out) = send(&b, &r);
        assert_eq!((out.state, out.message.as_str()), ("not_sent", PROBE_UNSAFE), "{name}");
        assert_eq!(r.kinds(), vec!["version", "probe"], "{name}: only the version call and the probe ran");
        assert!(r.seen().iter().all(|(_, input)| input != p.text.as_bytes()), "{name}: the owner's text never left");
        assert!(!b.probed.passed(V1, NOW) && !b.probed.any(), "{name}");
        assert!(!b.d.path().join(FILE).exists(), "{name}");
        assert_eq!(b.rem.count(), 0, "{name}");
    }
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
        let out = ask_send_with(&r, &b.store, &b.rem, &b.probed, Some(Path::new(CLAUDE)), &move || Ok(room.clone()), &p.token, p.version, &maren(), NOW, true, &|_| {}).unwrap();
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
    for nothing in [PROBE_UNSAFE, VERSION_FAILED, VERSION_CHANGED] {
        assert!(nothing.contains("did not send anything") || nothing.contains("nothing was sent"), "{nothing}");
    }
}
