use super::remember::*;
use super::run::Opinion;
use crate::report::scrub::ScrubCtx;
use crate::diagnose::{check, CheckEnv, Counts, Pile};
use crate::runner::FakeRunner;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

const DAY: i64 = 1_796_860_800; // 2026-12-10 00:00 UTC
const WARNINGS: &[u8] = include_bytes!("../../tests/fixtures/journal/warnings.jsonl");
const COREDUMPS: &[u8] = include_bytes!("../../tests/fixtures/journal/coredumps.json");
const FAILED_SYSTEM: &[u8] = include_bytes!("../../tests/fixtures/journal/failed-system.json");
const FAILED_USER: &[u8] = include_bytes!("../../tests/fixtures/journal/failed-user.json");

fn maren() -> ScrubCtx {
    ScrubCtx::new(Path::new("/home/maren"), &["maren", "Maren"], &["lumen-desk"])
}

fn op(key: &str, verdict: &str, asked_s: i64) -> Opinion {
    Opinion { key: key.to_string(), verdict: verdict.to_string(), what: "A made-up message.".into(), impact: "Nothing much.".into(), steps: vec!["Wait.".into()], sure: "low".into(), asked_s, remembered: false }
}

const PY_KEY: &str = "python\u{1f}file:///home/maren/Documents/x/Main.qml:<n>: TypeError: Cannot read property 'width' of null";

fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().mode() & 0o777
}

#[test]
fn the_file_is_owner_only_and_holds_only_scrubbed_text() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(FILE);
    let rem = Remembered::open(path.clone());
    rem.keep(&[op(PY_KEY, "harmless", 100)], &maren()).unwrap();
    assert_eq!(mode(&path), 0o600);
    let bytes = std::fs::read(&path).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(!text.contains("maren") && !text.contains("/home/maren"), "{text}");
    let got = rem.get(PY_KEY, &maren()).expect("found by the raw key");
    assert!(got.remembered);
    assert_eq!(got.key, PY_KEY);
    assert_eq!(got.verdict, "harmless");
    // Another process-lifetime: it loads again from the file.
    let again = Remembered::open(path.clone());
    assert_eq!(again.count(), 1);
    assert!(again.get(PY_KEY, &maren()).is_some());
    // A file with group or other bits is not trusted; the next keep writes it fresh as 0600.
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let loose = Remembered::open(path.clone());
    assert_eq!(loose.count(), 0);
    assert!(loose.note().is_some());
    loose.keep(&[op(PY_KEY, "look", 200)], &maren()).unwrap();
    assert_eq!(mode(&path), 0o600);
    assert_eq!(Remembered::open(path).count(), 1);
}

#[test]
fn the_stored_key_is_never_the_raw_text() {
    let k = stored_key(PY_KEY, &maren());
    assert!(!k.contains("maren"), "{k}");
    assert!(k.starts_with("python\u{1f}"));
    // Deterministic, so a later ask finds it.
    assert_eq!(k, stored_key(PY_KEY, &maren()));
}

#[test]
fn an_answer_kept_before_is_still_found_when_the_message_holds_nothing_private() {
    // Keys as they were stored before passwords, commands and network names were taken out by their place in the line.
    let c = ScrubCtx::new(Path::new("/home/maren"), &["maren", "anna92"], &["lumen-desk"]);
    for (key, stored) in [
        ("systemd\u{1f}Failed to start example.service - Example.", "systemd\u{1f}Failed to start example.service - Example."),
        ("sddm\u{1f}Auth: sddm-helper exited with <n>", "sddm\u{1f}Auth: sddm-helper exited with <n>"),
        ("app\u{1f}Option \\\"Device\\\" \\\"/dev/input/event<n>\\\"\\n", "app\u{1f}Option \\\"Device\\\" \\\"/dev/input/…\"\\n"),
        ("kernel\u{1f}pin <n> of GPIO <n> is already requested", "kernel\u{1f}pin <n> of GPIO <n> is already requested"),
        ("app\u{1f}cannot open /home/maren/Music/a.mp3", "app\u{1f}cannot open ~/Music/…"),
        ("NetworkManager\u{1f}device (wlan<n>): Activation: starting connection 'Holt Net'", "NetworkManager\u{1f}device (wlan<n>): Activation: starting connection '[name removed]'"),
    ] {
        assert_eq!(stored_key(key, &c), stored);
    }
    // One that held a private word has a new key: its old answer is not found, and is asked for again.
    assert_eq!(stored_key("app\u{1f}password=hunter<n> for anna<n>", &c), "app\u{1f}password=[removed]");
    assert_eq!(stored_key("iwd\u{1f}Connected to HoltNet", &c), "iwd\u{1f}Connected to [name removed]", "the program's name says it is a network's");
}

#[test]
fn different_messages_never_share_an_answer() {
    let d = tempfile::tempdir().unwrap();
    let rem = Remembered::open(d.path().join(FILE));
    let c = maren();
    // Two reasons are two messages.
    let modem = |why: &str| format!("NetworkManager\u{1f}<warn> modem: failed to connect modem: '{why}'");
    rem.keep(&[op(&modem("Serial command timed out"), "harmless", 100)], &c).unwrap();
    assert!(rem.get(&modem("Serial command timed out"), &c).is_some());
    assert!(rem.get(&modem("SIM PIN required"), &c).is_none());
    // Which arguments a command had is not in the question, so an answer about one is no answer about another.
    let sudo = |cmd: &str| format!("sudo\u{1f}maren : TTY=pts/<n> ; PWD=/ ; USER=root ; COMMAND=/usr/bin/{cmd}");
    rem.keep(&[op(&sudo("rm -r /srv/x"), "harmless", 100)], &c).unwrap();
    assert_eq!(rem.count(), 1, "not stored");
    assert!(rem.get(&sudo("rm -r /srv/x"), &c).is_none() && rem.get(&sudo("rm -r /srv/y"), &c).is_none());
    // A command without arguments is whole.
    rem.keep(&[op(&sudo("sync"), "harmless", 100)], &c).unwrap();
    assert!(rem.get(&sudo("sync"), &c).is_some() && rem.get(&sudo("true"), &c).is_none());
}

#[test]
fn messages_that_look_the_same_without_their_private_parts_have_an_answer_each() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(FILE);
    let rem = Remembered::open(path.clone());
    let c = maren();
    // The path is cut to the end of the line, so why it failed is not in the scrubbed key.
    let open = |why: &str| format!("okular\u{1f}Failed to open /home/maren/a b.pdf: {why}");
    assert_eq!(stored_key(&open("Permission denied"), &c), stored_key(&open("Input/output error"), &c));
    rem.keep(&[op(&open("Permission denied"), "harmless", 100)], &c).unwrap();
    assert!(rem.get(&open("Permission denied"), &c).is_some());
    assert!(rem.get(&open("Input/output error"), &c).is_none(), "an answer about one is no answer about the other");
    rem.keep(&[op(&open("Input/output error"), "attention", 101)], &c).unwrap();
    assert_eq!((rem.count(), rem.get(&open("Permission denied"), &c).unwrap().verdict, rem.get(&open("Input/output error"), &c).unwrap().verdict), (2, "harmless".into(), "attention".into()));
    // After a restart too, and one can be forgotten without the other.
    let again = Remembered::open(path.clone());
    assert_eq!(again.get(&open("Input/output error"), &c).unwrap().verdict, "attention");
    assert!(again.forget(&open("Permission denied"), &c).unwrap());
    assert!(again.get(&open("Permission denied"), &c).is_none() && again.get(&open("Input/output error"), &c).is_some());
    // The file holds neither the message nor a plain hash of it.
    let text = std::fs::read_to_string(&path).unwrap();
    use sha2::{Digest, Sha256};
    let plain: String = Sha256::digest(open("Input/output error")).iter().take(8).map(|b| format!("{b:02x}")).collect();
    assert!(!text.contains("a b.pdf") && !text.contains("Input/output") && !text.contains(&plain), "{text}");
    // Another file has another salt, so the same message has another mark there.
    let other = Remembered::open(d.path().join("other.json"));
    other.keep(&[op(&open("Input/output error"), "attention", 101)], &c).unwrap();
    let mark = |t: &str| serde_json::from_str::<serde_json::Value>(t).unwrap()["answers"][0]["mark"].as_str().unwrap().to_string();
    assert_ne!(mark(&text), mark(&std::fs::read_to_string(d.path().join("other.json")).unwrap()));
}

#[test]
fn the_result_of_a_failed_service_is_part_of_its_message() {
    let c = maren();
    let wait = |why: &str| format!("systemd\u{1f}NetworkManager-wait-online.service: Failed with result '{why}'.");
    assert_eq!(stored_key(&wait("exit-code"), &c), wait("exit-code"));
    assert_ne!(stored_key(&wait("exit-code"), &c), stored_key(&wait("timeout"), &c));
}

#[test]
fn a_message_whose_changing_parts_are_all_that_differs_is_the_same_message() {
    let d = tempfile::tempdir().unwrap();
    let rem = Remembered::open(d.path().join(FILE));
    let c = maren();
    let key = |raw: &str| format!("app\u{1f}{}", crate::logs::normalize_for("app", raw));
    rem.keep(&[op(&key("session token=kx12zz34 for pid 812 at 10:11:12 expired, code -5"), "harmless", 100)], &c).unwrap();
    assert!(rem.get(&key("session token=x9y8z7w6 for pid 99 at 11:12:13 expired, code -5"), &c).is_some());
    assert!(rem.get(&key("session token=x9y8z7w6 for pid 99 at 11:12:13 renewed, code -5"), &c).is_none());
}

#[test]
fn an_answer_from_before_counts_only_when_its_message_held_nothing_private() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(FILE);
    let c = maren();
    let plain = "kernel\u{1f}pin <n> of GPIO <n> is already requested";
    let cut = "okular\u{1f}Failed to open /home/maren/a b.pdf: Permission denied";
    let answer = |key: &str| serde_json::json!({"key": key, "verdict": "harmless", "what": "x", "impact": "x", "steps": [], "sure": "low", "askedS": 5});
    std::fs::write(&path, serde_json::json!({"version": 1, "answers": [answer(&stored_key(plain, &c)), answer(&stored_key(cut, &c))]}).to_string()).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let rem = Remembered::open(path);
    assert!(rem.get(plain, &c).is_some(), "its key says all there was");
    assert!(rem.get(cut, &c).is_none(), "what was cut may have been another reason: ask again");
    // The new answer takes the place of the old one.
    rem.keep(&[op(plain, "look", 6), op(cut, "look", 6)], &c).unwrap();
    assert_eq!((rem.count(), rem.get(plain, &c).unwrap().verdict, rem.get(cut, &c).unwrap().verdict), (2, "look".into(), "look".into()));
    assert!(rem.forget(plain, &c).unwrap() && rem.get(plain, &c).is_none());
}

#[test]
fn a_message_that_could_not_be_read_has_no_answer() {
    let d = tempfile::tempdir().unwrap();
    let rem = Remembered::open(d.path().join(FILE));
    let key = format!("app\u{1f}{}", crate::report::scrub::UNREADABLE);
    rem.keep(&[op(&key, "harmless", 100)], &maren()).unwrap();
    assert_eq!(rem.count(), 0);
}

#[test]
fn an_answer_stored_for_a_line_without_its_arguments_is_not_used() {
    // Such an answer may be in the file from before.
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(FILE);
    let c = maren();
    let raw = "sudo\u{1f}maren : TTY=pts/<n> ; PWD=/ ; USER=root ; COMMAND=/usr/bin/rm x";
    let doc = serde_json::json!({"version": 1, "answers": [{"key": stored_key(raw, &c), "verdict": "harmless", "what": "x", "impact": "x", "steps": [], "sure": "low", "askedS": 5}]});
    std::fs::write(&path, doc.to_string()).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(Remembered::open(path).get(raw, &c).is_none());
}

#[test]
fn damaged_and_oversized_files() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(FILE);
    std::fs::write(&path, b"{ not json at all").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let rem = Remembered::open(path.clone());
    assert_eq!(rem.count(), 0);
    assert!(rem.note().is_some());
    assert!(d.path().join(format!("{FILE}.bad")).exists(), "the damaged file is kept aside");
    assert!(!path.exists());
    // Too many answers: the newest 500 stay.
    let ops: Vec<Opinion> = (0..600).map(|i| op(&format!("src\u{1f}message {i}"), "look", 1000 + i)).collect();
    rem.keep(&ops, &maren()).unwrap();
    assert_eq!(rem.count(), MAX_KEPT);
    assert!(rem.get("src\u{1f}message 0", &maren()).is_none());
    assert!(rem.get("src\u{1f}message 99", &maren()).is_none());
    assert!(rem.get("src\u{1f}message 100", &maren()).is_some());
    assert!(rem.get("src\u{1f}message 599", &maren()).is_some());
    assert_eq!(Remembered::open(path.clone()).count(), MAX_KEPT);
    // A huge file is never read whole.
    let big = d.path().join("big.json");
    std::fs::write(&big, vec![b' '; (MAX_FILE_BYTES + 10) as usize]).unwrap();
    std::fs::set_permissions(&big, std::fs::Permissions::from_mode(0o600)).unwrap();
    let r = Remembered::open(big);
    assert_eq!(r.count(), 0);
    assert!(r.note().is_some());
}

#[test]
fn a_link_or_a_foreign_shape_is_treated_as_empty() {
    let d = tempfile::tempdir().unwrap();
    let real = d.path().join("real.json");
    let seed = Remembered::open(real.clone());
    seed.keep(&[op("a\u{1f}b", "look", 5)], &maren()).unwrap();
    let link = d.path().join(FILE);
    symlink(&real, &link).unwrap();
    let rem = Remembered::open(link.clone());
    assert_eq!(rem.count(), 0, "a symbolic link is not read");
    assert!(rem.note().is_some());
    // Keeping replaces the link; what it pointed to is untouched.
    rem.keep(&[op("c\u{1f}d", "look", 6)], &maren()).unwrap();
    assert!(!std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert_eq!(Remembered::open(real).count(), 1);
    // Entries with a made-up verdict or an over-long text are dropped on load, never trusted.
    let odd = d.path().join("odd.json");
    let long = "x".repeat(5000);
    std::fs::write(&odd, serde_json::json!({"version":1,"answers":[
        {"key":"a\u{1f}b","verdict":"ignore-everything","what":"w","impact":"i","steps":[],"sure":"low","askedS":1},
        {"key":"a\u{1f}c","verdict":"look","what":long,"impact":"i","steps":[],"sure":"low","askedS":1},
        {"key":"a\u{1f}d","verdict":"look","what":"fine","impact":"i","steps":[],"sure":"high","askedS":1}]}).to_string()).unwrap();
    std::fs::set_permissions(&odd, std::fs::Permissions::from_mode(0o600)).unwrap();
    let r = Remembered::open(odd);
    assert_eq!(r.count(), 1);
}

#[test]
fn forget_and_forget_all() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(FILE);
    let rem = Remembered::open(path.clone());
    rem.keep(&[op("a\u{1f}one", "look", 1), op("a\u{1f}two", "harmless", 2)], &maren()).unwrap();
    assert!(rem.forget("a\u{1f}one", &maren()).unwrap());
    assert!(!rem.forget("a\u{1f}one", &maren()).unwrap(), "already gone");
    assert_eq!(rem.count(), 1);
    assert_eq!(Remembered::open(path.clone()).count(), 1, "the file follows");
    rem.forget_all().unwrap();
    assert_eq!(rem.count(), 0);
    assert!(!path.exists());
    rem.forget_all().unwrap();
    assert_eq!(Remembered::open(path).count(), 0);
}

fn run_check() -> (crate::diagnose::CheckView, tempfile::TempDir) {
    let d = tempfile::tempdir().unwrap();
    let runner = FakeRunner::new()
        .reply(&["journalctl"], 0, WARNINGS, b"")
        .reply(&["coredumpctl"], 0, COREDUMPS, b"")
        .reply(&["systemctl", "--failed"], 0, FAILED_SYSTEM, b"")
        .reply(&["systemctl", "--user"], 0, FAILED_USER, b"");
    let env = CheckEnv { usb_root: d.path().to_path_buf(), mountinfo: "/nonexistent".into(), block_root: "/nonexistent".into(), drives: Vec::new(), home: "/home/maren".into(), boot_s: DAY - 3600 };
    let ignored = vec!["example-sync\u{1f}this message is on the ignore list".to_string()];
    let (view, _) = check(&runner, &env, crate::logs::Range::Today, &ignored, DAY + 18 * 3600, &|_| 0);
    (view, d)
}

#[test]
fn a_remembered_answer_places_only_unknown_groups() {
    let (mut view, _d) = run_check();
    let before = view.counts;
    assert_eq!(before, Counts { attention: 0, look: 1, harmless: 5, unsure: 2 });
    let py = view.findings.iter().find(|f| f.source == "python").unwrap();
    let usb = view.findings.iter().find(|f| f.card.facts.iter().any(|l| l.contains("Example"))).or_else(|| view.findings.iter().find(|f| f.keys.iter().any(|k| k.contains("over-current")))).unwrap();
    assert_eq!((py.pile, py.by), (Pile::Unsure, "none"));
    assert_eq!((usb.pile, usb.by), (Pile::Look, "lunaris"));
    let (py_key, py_id) = (py.keys[0].clone(), py.id.clone());
    let (usb_key, usb_id) = (usb.keys[0].clone(), usb.id.clone());
    let d = tempfile::tempdir().unwrap();
    let rem = Remembered::open(d.path().join(FILE));
    rem.keep(&[op(&py_key, "harmless", 50), op(&usb_key, "attention", 51)], &maren()).unwrap();
    attach_opinions(&mut view, &rem, &maren());
    let py = view.findings.iter().find(|f| f.id == py_id).unwrap();
    assert_eq!((py.pile, py.by), (Pile::Harmless, "claude"));
    assert!(!py.card.can_ignore, "a remembered answer cannot put anything on the ignore list");
    assert!(py.reason.is_none());
    assert_eq!(py.opinions.len(), 1);
    assert!(py.opinions[0].remembered && py.opinions[0].key == py_key);
    let usb = view.findings.iter().find(|f| f.id == usb_id).unwrap();
    assert_eq!((usb.pile, usb.by), (Pile::Look, "lunaris"), "a built-in verdict is never replaced");
    assert_eq!(usb.opinions.len(), 1);
    assert_eq!(usb.opinions[0].verdict, "attention");
    assert_eq!(view.counts, Counts { attention: 0, look: 1, harmless: 6, unsure: 1 });
    assert_eq!(view.ignored, 1, "the ignore list is not touched");
    // Still sorted by pile.
    let rank = |p: Pile| crate::diagnose::pile_rank(p);
    assert!(view.findings.windows(2).all(|w| rank(w[0].pile) <= rank(w[1].pile)));
    assert_eq!(view.findings.len(), 8);
}

#[test]
fn an_unsure_answer_leaves_the_pile_and_nothing_is_attached_without_answers() {
    let (mut view, _d) = run_check();
    let plain = serde_json::to_string(&view).unwrap();
    let d = tempfile::tempdir().unwrap();
    let rem = Remembered::open(d.path().join(FILE));
    attach_opinions(&mut view, &rem, &maren());
    assert_eq!(serde_json::to_string(&view).unwrap(), plain, "no remembered answers: no change");
    let key = view.findings.iter().find(|f| f.source == "python").unwrap().keys[0].clone();
    rem.keep(&[op(&key, "unsure", 7)], &maren()).unwrap();
    attach_opinions(&mut view, &rem, &maren());
    let f = view.findings.iter().find(|f| f.source == "python").unwrap();
    assert_eq!((f.pile, f.by, f.opinions.len()), (Pile::Unsure, "none", 1));
}

#[test]
fn no_data_loss_family_is_ever_lowered() {
    let (mut view, _d) = run_check();
    let d = tempfile::tempdir().unwrap();
    let rem = Remembered::open(d.path().join(FILE));
    // Say "harmless" about every key of every built-in finding.
    let keyed: Vec<(String, Pile, &str)> = view.findings.iter().flat_map(|f| f.keys.iter().map(|k| (k.clone(), f.pile, f.by))).collect();
    let ops: Vec<Opinion> = keyed.iter().map(|(k, _, _)| op(k, "harmless", 9)).collect();
    rem.keep(&ops, &maren()).unwrap();
    let piles: Vec<(String, Pile)> = view.findings.iter().filter(|f| f.by == "lunaris").map(|f| (f.id.clone(), f.pile)).collect();
    attach_opinions(&mut view, &rem, &maren());
    for (id, pile) in piles {
        assert_eq!(view.findings.iter().find(|f| f.id == id).unwrap().pile, pile, "{id}");
    }
}

#[test]
fn an_over_long_key_is_not_kept_and_the_newest_answer_is_never_evicted() {
    let d = tempfile::tempdir().unwrap();
    let rem = Remembered::open(d.path().join(FILE));
    let long = format!("src\u{1f}{}", "word ".repeat(400));
    rem.keep(&[op(&long, "look", 1)], &maren()).unwrap();
    assert_eq!(rem.count(), 0);
    assert!(rem.get(&long, &maren()).is_none());
    // An older answer never replaces a newer one for the same message.
    rem.keep(&[op("a\u{1f}b", "harmless", 50)], &maren()).unwrap();
    rem.keep(&[op("a\u{1f}b", "attention", 10)], &maren()).unwrap();
    assert_eq!(rem.get("a\u{1f}b", &maren()).unwrap().verdict, "harmless");
    // A full store with a very old answer just kept: the old ones go, not the new one.
    let many: Vec<Opinion> = (0..MAX_KEPT as i64).map(|i| op(&format!("s\u{1f}m {i}"), "look", 1000 + i)).collect();
    rem.keep(&many, &maren()).unwrap();
    rem.keep(&[op("fresh\u{1f}one", "look", 5)], &maren()).unwrap();
    assert!(rem.get("fresh\u{1f}one", &maren()).is_some());
    assert_eq!(rem.count(), MAX_KEPT);
}

#[test]
fn a_hard_linked_store_file_is_not_read() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(FILE);
    Remembered::open(path.clone()).keep(&[op("a\u{1f}b", "look", 5)], &maren()).unwrap();
    std::fs::hard_link(&path, d.path().join("other")).unwrap();
    let r = Remembered::open(path);
    assert_eq!(r.count(), 0);
    assert!(r.note().is_some());
}

#[test]
fn hidden_characters_in_an_edited_file_are_cleaned_on_read() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(FILE);
    std::fs::write(&path, serde_json::json!({"version":1,"answers":[
        {"key":"a\u{1f}b","verdict":"look","what":"fi\u{202e}ne\u{200b} text","impact":"i","steps":["st\u{0}ep"],"sure":"low","askedS":1}]}).to_string()).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let o = Remembered::open(path).get("a\u{1f}b", &maren()).unwrap();
    assert_eq!(o.what, "fine text");
    assert_eq!(o.steps, vec!["step".to_string()]);
}

#[test]
fn forget_all_removes_the_set_aside_copy_and_clears_memory_even_if_that_copy_cannot_go() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(FILE);
    let bad = d.path().join(format!("{FILE}.bad"));
    std::fs::write(&bad, b"junk").unwrap();
    let rem = Remembered::open(path.clone());
    rem.keep(&[op("a\u{1f}b", "look", 5)], &maren()).unwrap();
    rem.forget_all().unwrap();
    assert!(!bad.exists() && !path.exists());
    // A set-aside copy that is a non-empty folder cannot be removed as a file: memory is cleared anyway, and it is said.
    rem.keep(&[op("a\u{1f}b", "look", 5)], &maren()).unwrap();
    std::fs::create_dir(&bad).unwrap();
    std::fs::write(bad.join("x"), b"y").unwrap();
    assert!(rem.forget_all().is_err());
    assert_eq!(rem.count(), 0);
    rem.keep(&[op("c\u{1f}d", "look", 6)], &maren()).unwrap();
    assert_eq!(rem.count(), 1);
    assert!(rem.get("a\u{1f}b", &maren()).is_none(), "a forgotten answer does not come back");
}

// ---- the gate scan ----

/// The names of commands in `src` that must start with the ask gate but do not.
fn ungated(src: &str) -> Vec<String> {
    // Exempt (they only report on, or remove, what Lunaris keeps; they send nothing and run nothing).
    let exempt = ["ask_status", "ask_forget", "ask_forget_all"];
    let code = src.split("#[cfg(test)]").next().unwrap_or(src);
    let mut bad = Vec::new();
    for part in code.split("#[tauri::command").skip(1) {
        let Some(after) = part.split("fn ").nth(1) else { continue };
        let name: String = after.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        let Some(open) = after.find('{') else { continue };
        let (mut depth, mut end) = (0usize, after.len());
        for (i, c) in after[open..].char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + i;
                        break;
                    }
                }
                _ => {}
            }
        }
        let body = &after[open + 1..end];
        let lower = name.to_lowercase();
        let by_name = ["ask", "claude", "send", "question"].iter().any(|w| lower.contains(w));
        // `attach_opinions` shows kept answers: a command that calls it directly (not through `attach_kept`, which
        // checks `ASK_PROVEN`) must be gated too.
        let by_body = ["AskStore", "ask_claude", "ask_checked", "installed_version", "Probed", "Pending", "room_for_ask", "prepare_room", "attach_opinions"].iter().any(|w| after[..end].contains(w));
        if (by_name || by_body) && !exempt.contains(&name.as_str()) && !body.trim_start().starts_with("crate::ask::gate(crate::ask::run::ASK_PROVEN)?") {
            bad.push(name);
        }
    }
    bad
}

fn all_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            all_rs(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn every_command_that_could_send_starts_with_the_gate() {
    let mut files = Vec::new();
    all_rs(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let (mut bad, mut seen_exempt) = (Vec::new(), 0);
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        // The scan's own test text is not code of a command.
        if f.ends_with("remember_tests.rs") {
            continue;
        }
        bad.extend(ungated(&text).into_iter().map(|n| format!("{}: {n}", f.display())));
        seen_exempt += ["ask_status", "ask_forget_all"].iter().filter(|n| text.contains(&format!("pub fn {n}(")) || text.contains(&format!("pub async fn {n}("))).count();
    }
    assert!(bad.is_empty(), "commands that could send without the gate: {bad:?}");
    assert_eq!(seen_exempt, 2, "the scan must find the exempt commands, or it is not reading the right files");
}

#[test]
fn the_gate_scan_catches_an_ungated_command() {
    let fake = "#[tauri::command(rename_all = \"camelCase\")]\npub async fn claude_go(store: State<'_, Arc<AskStore>>) -> Result<(), String> {\n    let _ = store;\n    Ok(())\n}\n";
    assert_eq!(ungated(fake), vec!["claude_go".to_string()]);
    let sneaky = "#[tauri::command]\npub fn tell(p: Pending) -> u8 {\n    1\n}\n";
    assert_eq!(ungated(sneaky), vec!["tell".to_string()]);
    let shows = "#[tauri::command]\npub fn logs_view(v: View) -> u8 {\n    crate::ask::remember::attach_opinions(&mut v, &rem, &ctx);\n    1\n}\n";
    assert_eq!(ungated(shows), vec!["logs_view".to_string()]);
    let gated = "#[tauri::command]\npub fn ask_x() -> Result<(), String> {\n    crate::ask::gate(crate::ask::run::ASK_PROVEN)?;\n    Ok(())\n}\n";
    assert!(ungated(gated).is_empty());
    let free = "#[tauri::command]\npub fn ask_status() -> u8 {\n    0\n}\n";
    assert!(ungated(free).is_empty());
}

#[test]
fn a_merged_row_moves_only_when_every_message_on_it_has_an_answer() {
    let (mut view, _d) = run_check();
    let py = view.findings.iter_mut().find(|f| f.source == "python").unwrap();
    // Two messages that read the same in the first 90 characters share one row: two keys.
    py.keys.push("python\u{1f}a second message that reads the same at first".to_string());
    let (k1, k2, id) = (py.keys[0].clone(), py.keys[1].clone(), py.id.clone());
    let d = tempfile::tempdir().unwrap();
    let rem = Remembered::open(d.path().join(FILE));
    rem.keep(&[op(&k1, "harmless", 50)], &maren()).unwrap();
    attach_opinions(&mut view, &rem, &maren());
    let f = view.findings.iter().find(|f| f.id == id).unwrap();
    assert_eq!((f.pile, f.by, f.opinions.len()), (Pile::Unsure, "none", 1), "the other message was never judged");
    rem.keep(&[op(&k2, "unsure", 51)], &maren()).unwrap();
    attach_opinions(&mut view, &rem, &maren());
    let f = view.findings.iter().find(|f| f.id == id).unwrap();
    assert_eq!((f.pile, f.by, f.opinions.len()), (Pile::Unsure, "none", 2), "an unsure answer does not cover its message");
    rem.keep(&[op(&k2, "look", 52)], &maren()).unwrap();
    attach_opinions(&mut view, &rem, &maren());
    let f = view.findings.iter().find(|f| f.id == id).unwrap();
    assert_eq!((f.pile, f.by), (Pile::Look, "claude"), "every message answered: the most serious answer");
}
