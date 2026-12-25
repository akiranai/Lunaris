use super::*;
use crate::config::{Config, State};
use crate::gate::PromptGate;
use crate::runner::FakeRunner;
use std::time::Duration;

const LIST: &[u8] = include_bytes!("../../tests/fixtures/snapper/list-basic.json");
const CONFIGS: &[u8] = br#"{"configs":[{"config":"root","subvolume":"/"}]}"#;

fn a(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

struct Rig {
    dir: tempfile::TempDir,
    store: SnapStore,
    gate: PromptGate,
}

fn rig() -> Rig {
    let gate = PromptGate::new();
    Rig { dir: tempfile::tempdir().unwrap(), store: SnapStore::new(gate.clone()), gate }
}

impl Rig {
    fn paths(&self) -> Paths {
        Paths::under(self.dir.path())
    }
    fn shared(&self, trouble: Option<&str>) -> Shared {
        Shared::new(self.paths(), Config::default(), State::default(), trouble.map(String::from))
    }
    fn log(&self) -> String {
        std::fs::read_to_string(actionlog::log_path(&self.paths())).unwrap_or_default()
    }
}

const LIST_PREFIX: &[&str] = &["/usr/bin/pkexec", "/usr/bin/snapper", "--jsonout", "-c", "root", "list"];
const DEL_PREFIX: &[&str] = &["/usr/bin/pkexec", "/usr/bin/snapper", "-c", "root", "delete"];
const NEW_PREFIX: &[&str] = &["/usr/bin/pkexec", "/usr/bin/snapper", "-c", "root", "create"];

fn runner() -> FakeRunner {
    FakeRunner::new().reply(&["snapper", "--jsonout", "list-configs"], 0, CONFIGS, b"").reply(LIST_PREFIX, 0, LIST, b"")
}

fn pkexec_calls(r: &FakeRunner) -> usize {
    r.calls().iter().filter(|c| c[0] == "/usr/bin/pkexec").count()
}

#[test]
fn configs_come_from_the_tool() {
    assert_eq!(configs(&runner()).unwrap(), vec!["root".to_string()]);
    let none = FakeRunner::new().reply(&["snapper"], 0, br#"{"configs":[]}"#, b"");
    assert!(configs(&none).is_err());
    let denied = FakeRunner::new().reply(&["snapper"], 1, b"", b"nope");
    assert!(configs(&denied).is_err());
    assert_eq!(configs(&crate::runner::Stuck).unwrap_err(), "The snapshot tool (snapper) did not answer in time.");
}

#[test]
fn load_asks_once_and_caches() {
    let r = rig();
    let run = runner();
    let v = load(&r.store, &r.paths(), &run, None).unwrap();
    assert_eq!((v.config.as_str(), v.snaps.len(), v.out_of_date), ("root", 10, false));
    assert_eq!(pkexec_calls(&run), 1);
    assert_eq!(cached(&r.store).unwrap().snaps.len(), 10, "switching pages never prompts");
    assert_eq!(pkexec_calls(&run), 1);
    assert!(load(&r.store, &r.paths(), &run, Some("etc")).is_err(), "unknown config refused before any prompt");
    assert_eq!(pkexec_calls(&run), 1);
}

#[test]
fn closed_prompt_leaves_cache_untouched() {
    let r = rig();
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    let closed = FakeRunner::new().reply(&["snapper", "--jsonout", "list-configs"], 0, CONFIGS, b"").reply(LIST_PREFIX, 126, b"", b"");
    assert_eq!(load(&r.store, &r.paths(), &closed, None).unwrap_err(), CLOSED);
    assert_eq!(cached(&r.store).unwrap().snaps.len(), 10);
    // A list that cannot be understood shows nothing new and changes nothing either.
    let weird = FakeRunner::new().reply(&["snapper", "--jsonout", "list-configs"], 0, CONFIGS, b"").reply(LIST_PREFIX, 0, b"<html>", b"");
    assert_eq!(load(&r.store, &r.paths(), &weird, None).unwrap_err(), NOT_UNDERSTOOD);
    assert_eq!(cached(&r.store).unwrap().snaps.len(), 10);
    assert_eq!(r.gate.busy(), None, "the gate is open again");
}

#[test]
fn a_list_that_fills_the_kept_room_is_said_to_be_too_long_not_misread() {
    let r = rig();
    let big = vec![b' '; LIST_KEEP as usize];
    let cut = FakeRunner::new().reply(&["snapper", "--jsonout", "list-configs"], 0, CONFIGS, b"").reply(LIST_PREFIX, 0, &big, b"");
    assert_eq!(load(&r.store, &r.paths(), &cut, None).unwrap_err(), "There are too many snapshots to show here.");
    assert!(cached(&r.store).is_none());
    assert_eq!(r.gate.busy(), None);
}

#[test]
fn refused_password_no_second_prompt() {
    let r = rig();
    let refused = FakeRunner::new().reply(&["snapper", "--jsonout", "list-configs"], 0, CONFIGS, b"").reply(LIST_PREFIX, 127, b"", b"");
    assert_eq!(load(&r.store, &r.paths(), &refused, None).unwrap_err(), NO_PASSWORD);
    assert_eq!(pkexec_calls(&refused), 1);
    assert!(cached(&r.store).is_none());
}

#[test]
fn gate_busy_refuses_load() {
    let r = rig();
    let _held = r.gate.try_begin(crate::gate::CLEANUP).unwrap();
    let run = runner();
    let e = load(&r.store, &r.paths(), &run, None).unwrap_err();
    assert!(e.contains("cleanup is running"), "{e}");
    assert_eq!(pkexec_calls(&run), 0, "no prompt was raised");
    r.gate.set_closing();
}

#[test]
fn closing_refuses_load() {
    let r = rig();
    r.gate.set_closing();
    let run = runner();
    assert_eq!(load(&r.store, &r.paths(), &run, None).unwrap_err(), crate::lifecycle::CLOSING);
    assert_eq!(pkexec_calls(&run), 0);
}

#[test]
fn preview_adds_the_partner_and_shows_the_exact_command() {
    let r = rig();
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    let p = delete_preview(&r.store, &r.shared(None), &[11, 14]).unwrap();
    let nums: Vec<u64> = p.rows.iter().map(|x| x.snap.number).collect();
    assert_eq!(nums, vec![10, 11, 14]);
    assert_eq!(p.rows[0].together_with, Some(11));
    assert_eq!(p.rows[2].together_with, None);
    assert_eq!(p.command, "/usr/bin/pkexec /usr/bin/snapper -c root delete -- 10 11 14");
    assert_eq!((p.prompts, p.leaves_none), (1, false));
}

#[test]
fn preview_refuses_locked_unknown_and_empty() {
    let r = rig();
    assert!(delete_preview(&r.store, &r.shared(None), &[1]).is_err(), "nothing loaded yet");
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    for bad in [vec![0], vec![2], vec![999], vec![]] {
        assert!(delete_preview(&r.store, &r.shared(None), &bad).is_err(), "{bad:?}");
    }
}

#[test]
fn settings_trouble_blocks_delete() {
    let r = rig();
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    let t = r.shared(Some(crate::config::SETTINGS_TROUBLE));
    assert_eq!(delete_preview(&r.store, &t, &[14]).unwrap_err(), crate::config::SETTINGS_TROUBLE);
    let p = delete_preview(&r.store, &r.shared(None), &[14]).unwrap();
    let run = runner();
    assert!(delete_confirm(&r.store, &t, &run, &p.token, false).is_err());
    assert_eq!(pkexec_calls(&run), 0);
    // The refusal did not use the token up.
    assert!(delete_confirm(&r.store, &r.shared(None), &runner().reply(DEL_PREFIX, 0, b"", b""), &p.token, false).is_ok());
}

#[test]
fn delete_runs_the_stored_command_updates_the_cache_and_logs() {
    let r = rig();
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    let sh = r.shared(None);
    let p = delete_preview(&r.store, &sh, &[10]).unwrap();
    let run = runner().reply(DEL_PREFIX, 0, b"", b"");
    let done = delete_confirm(&r.store, &sh, &run, &p.token, false).unwrap();
    assert_eq!(done.deleted, vec![10, 11]);
    assert!(done.listing.snaps.iter().all(|s| s.number != 10 && s.number != 11));
    assert_eq!(cached(&r.store).unwrap().snaps.len(), 8);
    let last = run.calls().pop().unwrap();
    assert_eq!(last, a(&["/usr/bin/pkexec", "/usr/bin/snapper", "-c", "root", "delete", "--", "10", "11"]));
    let log = r.log();
    assert!(log.contains("snapshot-delete") && log.contains("root: 10 11") && log.contains("\"ok\":true"), "{log}");
}

#[test]
fn token_single_use_and_expires() {
    let r = rig();
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    let sh = r.shared(None);
    let p = delete_preview(&r.store, &sh, &[14]).unwrap();
    let run = runner().reply(DEL_PREFIX, 0, b"", b"");
    delete_confirm(&r.store, &sh, &run, &p.token, false).unwrap();
    assert_eq!(delete_confirm(&r.store, &sh, &run, &p.token, false).unwrap_err(), EXPIRED);
    assert_eq!(delete_confirm(&r.store, &sh, &run, "nonsense", false).unwrap_err(), EXPIRED);
    // Expiry.
    let short = SnapStore::with_limits(Duration::from_millis(30), 4, r.gate.clone());
    load(&short, &r.paths(), &runner(), None).unwrap();
    let q = delete_preview(&short, &sh, &[12]).unwrap();
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(delete_confirm(&short, &sh, &run, &q.token, false).unwrap_err(), EXPIRED);
    // The cap drops the oldest preview.
    let capped = SnapStore::with_limits(Duration::from_secs(60), 1, r.gate.clone());
    load(&capped, &r.paths(), &runner(), None).unwrap();
    let first = delete_preview(&capped, &sh, &[12]).unwrap();
    let _second = delete_preview(&capped, &sh, &[14]).unwrap();
    assert_eq!(delete_confirm(&capped, &sh, &run, &first.token, false).unwrap_err(), EXPIRED);
}

#[test]
fn busy_gate_keeps_the_token() {
    let r = rig();
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    let sh = r.shared(None);
    let p = delete_preview(&r.store, &sh, &[14]).unwrap();
    let run = runner().reply(DEL_PREFIX, 0, b"", b"");
    let held = r.gate.try_begin(crate::gate::SCAN).unwrap();
    assert!(delete_confirm(&r.store, &sh, &run, &p.token, false).is_err());
    drop(held);
    assert!(delete_confirm(&r.store, &sh, &run, &p.token, false).is_ok(), "a refused start must not use up the preview");
}

#[test]
fn leaves_none_needs_the_extra_tick_end_to_end() {
    let r = rig();
    let only = br#"{"root":[{"number":0,"type":"single","cleanup":"","description":"current","active":false,"default":false},{"number":3,"type":"single","cleanup":"","description":"mine","date":"2026-12-01 10:00:00","active":false,"default":false}]}"#;
    let run = FakeRunner::new().reply(&["snapper", "--jsonout", "list-configs"], 0, CONFIGS, b"").reply(LIST_PREFIX, 0, only, b"").reply(DEL_PREFIX, 0, b"", b"");
    load(&r.store, &r.paths(), &run, None).unwrap();
    let sh = r.shared(None);
    let p = delete_preview(&r.store, &sh, &[3]).unwrap();
    assert!(p.leaves_none, "nothing else deletable remains");
    let e = delete_confirm(&r.store, &sh, &run, &p.token, false).unwrap_err();
    assert!(e.contains("extra box") && e.contains("you could go back to"), "{e}");
    assert_eq!(pkexec_calls(&run), 1, "only the load prompted");
    assert!(delete_confirm(&r.store, &sh, &run, &p.token, true).is_ok(), "the token survived the refusal");
}

#[test]
fn closed_or_refused_delete_changes_nothing_and_never_asks_twice() {
    for (status, expect) in [(126, CLOSED), (127, NO_PASSWORD)] {
        let r = rig();
        load(&r.store, &r.paths(), &runner(), None).unwrap();
        let sh = r.shared(None);
        let p = delete_preview(&r.store, &sh, &[14]).unwrap();
        let run = runner().reply(DEL_PREFIX, status, b"", b"");
        assert_eq!(delete_confirm(&r.store, &sh, &run, &p.token, false).unwrap_err(), expect);
        assert_eq!(run.calls().iter().filter(|c| c.contains(&"delete".to_string())).count(), 1);
        let c = cached(&r.store).unwrap();
        assert_eq!((c.snaps.len(), c.out_of_date), (10, false));
        assert!(r.log().contains("\"ok\":false"));
    }
}

#[test]
fn tool_failure_marks_the_list_out_of_date() {
    let r = rig();
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    let sh = r.shared(None);
    let p = delete_preview(&r.store, &sh, &[14, 16]).unwrap();
    let run = runner().reply(DEL_PREFIX, 1, b"", b"Deleting snapshot failed.\nmore");
    let e = delete_confirm(&r.store, &sh, &run, &p.token, false).unwrap_err();
    assert!(e.contains("Deleting snapshot failed.") && e.contains("Refresh") && !e.contains("more"), "{e}");
    assert!(cached(&r.store).unwrap().out_of_date);
}

#[test]
fn a_reloaded_list_that_no_longer_matches_refuses_the_old_plan() {
    let r = rig();
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    let sh = r.shared(None);
    let p = delete_preview(&r.store, &sh, &[14]).unwrap();
    let smaller = br#"{"root":[{"number":0,"type":"single","description":"current","active":false,"default":false},{"number":5,"type":"single","cleanup":"","description":"x","active":false,"default":false}]}"#;
    let run = FakeRunner::new().reply(&["snapper", "--jsonout", "list-configs"], 0, CONFIGS, b"").reply(LIST_PREFIX, 0, smaller, b"").reply(DEL_PREFIX, 0, b"", b"");
    load(&r.store, &r.paths(), &run, None).unwrap();
    assert!(delete_confirm(&r.store, &sh, &run, &p.token, false).is_err());
    assert!(!run.calls().iter().any(|c| c.contains(&"delete".to_string())));
}

#[test]
fn create_adds_the_row_and_logs() {
    let r = rig();
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    let run = runner().reply(NEW_PREFIX, 0, b"17\n", b"");
    let done = create(&r.store, &r.paths(), &run, "Before the big change 2").unwrap();
    assert_eq!(done.number, Some(17));
    let l = done.listing.unwrap();
    let n = l.snaps.iter().find(|s| s.number == 17).unwrap();
    assert_eq!((n.kind, n.kept, n.description.as_str()), ("manual", true, "Before the big change 2"));
    assert!(!l.out_of_date);
    assert_eq!(run.calls().pop().unwrap(), a(&["/usr/bin/pkexec", "/usr/bin/snapper", "-c", "root", "create", "--print-number", "--description", "Before the big change 2"]));
    let log = r.log();
    assert!(log.contains("snapshot-create") && log.contains("number 17") && log.contains("\"ok\":true"), "{log}");
}

#[test]
fn create_with_unreadable_number_marks_out_of_date_and_never_invents_one() {
    let r = rig();
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    let run = runner().reply(NEW_PREFIX, 0, b"done\n", b"");
    let done = create(&r.store, &r.paths(), &run, "x").unwrap();
    assert_eq!(done.number, None);
    let l = done.listing.unwrap();
    assert!(l.out_of_date && l.snaps.len() == 10);
    assert!(done.message.contains("Refresh"));
}

#[test]
fn create_refuses_bad_text_and_a_closed_prompt_and_logs_failures() {
    let r = rig();
    let run = runner().reply(NEW_PREFIX, 126, b"", b"");
    for bad in ["", "-x", "a;b", &"a".repeat(61)] {
        assert!(create(&r.store, &r.paths(), &run, bad).is_err(), "{bad:?}");
    }
    assert_eq!(pkexec_calls(&run), 0);
    assert_eq!(create(&r.store, &r.paths(), &run, "fine").unwrap_err(), CLOSED);
    assert_eq!(pkexec_calls(&run), 1);
    assert!(r.log().contains("\"ok\":false"));
}

#[test]
fn delete_and_create_are_logged() {
    let r = rig();
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    let sh = r.shared(None);
    let run = runner().reply(DEL_PREFIX, 0, b"", b"").reply(NEW_PREFIX, 0, b"20", b"");
    create(&r.store, &r.paths(), &run, "one").unwrap();
    let p = delete_preview(&r.store, &sh, &[14]).unwrap();
    delete_confirm(&r.store, &sh, &run, &p.token, false).unwrap();
    let kinds: Vec<String> = r.log().lines().map(|l| serde_json::from_str::<ActionEntry>(l).unwrap().action).collect();
    assert_eq!(kinds, vec!["snapshot-create", "snapshot-delete"]);
}

/// Wraps a fake runner and checks, inside every elevated call, that the snapshots action holds the gate.
struct GateRunner {
    inner: FakeRunner,
    gate: PromptGate,
    seen: std::sync::Mutex<Vec<Option<&'static str>>>,
}

impl crate::runner::Runner for GateRunner {
    fn run(&self, argv: &[String]) -> std::io::Result<crate::runner::Output> {
        self.inner.run(argv)
    }
    fn run_to_files(&self, argv: &[String], dir: &std::path::Path) -> std::io::Result<crate::runner::Output> {
        self.seen.lock().unwrap().push(self.gate.busy());
        self.inner.run_to_files(argv, dir)
    }
    fn stream(&self, argv: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
        self.inner.stream(argv)
    }
}

fn gate_runner(r: &Rig, inner: FakeRunner) -> GateRunner {
    GateRunner { inner, gate: r.gate.clone(), seen: Default::default() }
}

#[test]
fn the_gate_is_held_while_the_elevated_command_runs() {
    let r = rig();
    let run = gate_runner(&r, runner().reply(DEL_PREFIX, 0, b"", b"").reply(NEW_PREFIX, 0, b"30", b""));
    let sh = r.shared(None);
    load(&r.store, &r.paths(), &run, None).unwrap();
    let p = delete_preview(&r.store, &sh, &[14]).unwrap();
    assert_eq!(r.gate.busy(), None, "preview holds nothing");
    delete_confirm(&r.store, &sh, &run, &p.token, false).unwrap();
    create(&r.store, &r.paths(), &run, "gate test").unwrap();
    assert_eq!(*run.seen.lock().unwrap(), vec![Some(crate::gate::SNAPSHOTS); 3], "load, delete, create");
    assert_eq!(r.gate.busy(), None, "released afterwards");
}

#[test]
fn busy_gate_and_closing_refuse_create_without_a_prompt() {
    for closing in [false, true] {
        let r = rig();
        load(&r.store, &r.paths(), &runner(), None).unwrap();
        let run = runner().reply(NEW_PREFIX, 0, b"30", b"");
        let _held = (!closing).then(|| r.gate.try_begin(crate::gate::SCAN).unwrap());
        if closing {
            r.gate.set_closing();
        }
        let e = create(&r.store, &r.paths(), &run, "x").unwrap_err();
        assert_eq!(pkexec_calls(&run), 0, "{e}");
        assert!(e == crate::lifecycle::CLOSING || e.contains("whole-drive scan is running"), "{e}");
        assert!(r.log().contains("snapshot-create") && r.log().contains("Refused"));
    }
}

#[test]
fn busy_gate_and_closing_refuse_confirm_and_keep_the_token() {
    for closing in [false, true] {
        let r = rig();
        load(&r.store, &r.paths(), &runner(), None).unwrap();
        let sh = r.shared(None);
        let p = delete_preview(&r.store, &sh, &[14]).unwrap();
        let run = runner().reply(DEL_PREFIX, 0, b"", b"");
        let _held = (!closing).then(|| r.gate.try_begin(crate::gate::CLEANUP).unwrap());
        if closing {
            r.gate.set_closing();
        }
        assert!(delete_confirm(&r.store, &sh, &run, &p.token, false).is_err());
        assert!(!run.calls().iter().any(|c| c.contains(&"delete".to_string())));
        assert!(r.store.peek(&p.token).is_some(), "token not burned (closing: {closing})");
        assert!(r.log().contains("snapshot-delete") && r.log().contains("root: 14") && r.log().contains("Refused"));
    }
}

#[test]
fn leaves_none_is_worked_out_again_at_confirm() {
    let r = rig();
    let two = br#"{"root":[{"number":0,"type":"single","active":false,"default":false},{"number":3,"type":"single","cleanup":"","description":"a","active":false,"default":false},{"number":4,"type":"single","cleanup":"","description":"b","active":false,"default":false}]}"#;
    let one = br#"{"root":[{"number":0,"type":"single","active":false,"default":false},{"number":3,"type":"single","cleanup":"","description":"a","active":false,"default":false}]}"#;
    let load_with = |body: &'static [u8]| FakeRunner::new().reply(&["snapper", "--jsonout", "list-configs"], 0, CONFIGS, b"").reply(LIST_PREFIX, 0, body, b"").reply(DEL_PREFIX, 0, b"", b"");
    load(&r.store, &r.paths(), &load_with(two), None).unwrap();
    let sh = r.shared(None);
    let p = delete_preview(&r.store, &sh, &[3]).unwrap();
    assert!(!p.leaves_none);
    // 4 vanished meanwhile: deleting 3 now leaves nothing, so the tick is needed.
    let run = load_with(one);
    load(&r.store, &r.paths(), &run, None).unwrap();
    let e = delete_confirm(&r.store, &sh, &run, &p.token, false).unwrap_err();
    assert!(e.contains("extra box"), "{e}");
    assert!(!run.calls().iter().any(|c| c.contains(&"delete".to_string())));
    assert!(delete_confirm(&r.store, &sh, &run, &p.token, true).is_ok());
}

#[test]
fn locked_ones_do_not_count_as_something_left() {
    // Only the snapshot in use is left besides the ticked ones: the extra tick is needed.
    let r = rig();
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    let sh = r.shared(None);
    let all_deletable: Vec<u64> = cached(&r.store).unwrap().snaps.iter().filter(|s| s.number != 0 && !s.locked).map(|s| s.number).collect();
    let p = delete_preview(&r.store, &sh, &all_deletable).unwrap();
    assert!(p.leaves_none);
    let run = runner().reply(DEL_PREFIX, 0, b"", b"");
    assert!(delete_confirm(&r.store, &sh, &run, &p.token, false).is_err());
}

#[test]
fn unknown_in_use_turns_delete_off_in_the_backend() {
    let r = rig();
    let nokeys = br#"{"root":[{"number":0,"type":"single"},{"number":3,"type":"single","cleanup":"","description":"a"}]}"#;
    let run = FakeRunner::new().reply(&["snapper", "--jsonout", "list-configs"], 0, CONFIGS, b"").reply(LIST_PREFIX, 0, nokeys, b"");
    let v = load(&r.store, &r.paths(), &run, None).unwrap();
    assert_eq!(v.delete_off.as_deref(), Some(NO_IN_USE));
    assert_eq!(v.snaps.len(), 2, "the list is still shown");
    assert_eq!(delete_preview(&r.store, &r.shared(None), &[3]).unwrap_err(), NO_IN_USE);
    // A list that does say it keeps delete on.
    let v = load(&r.store, &r.paths(), &runner(), None).unwrap();
    assert_eq!(v.delete_off, None);
}

#[test]
fn out_of_date_list_refuses_preview_and_confirm() {
    let r = rig();
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    let sh = r.shared(None);
    let p = delete_preview(&r.store, &sh, &[14]).unwrap();
    create(&r.store, &r.paths(), &runner().reply(NEW_PREFIX, 0, b"oops", b""), "x").unwrap();
    assert!(cached(&r.store).unwrap().out_of_date);
    assert_eq!(delete_preview(&r.store, &sh, &[16]).unwrap_err(), STALE);
    let run = runner().reply(DEL_PREFIX, 0, b"", b"");
    assert_eq!(delete_confirm(&r.store, &sh, &run, &p.token, false).unwrap_err(), STALE);
    assert!(!run.calls().iter().any(|c| c.contains(&"delete".to_string())));
    // Refreshing clears it.
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    assert!(delete_preview(&r.store, &sh, &[16]).is_ok());
}

#[test]
fn refused_attempts_that_name_snapshots_are_logged() {
    let r = rig();
    load(&r.store, &r.paths(), &runner(), None).unwrap();
    let sh = r.shared(None);
    let p = delete_preview(&r.store, &sh, &[14]).unwrap();
    let t = r.shared(Some(crate::config::SETTINGS_TROUBLE));
    let run = runner();
    assert!(delete_confirm(&r.store, &t, &run, &p.token, false).is_err());
    assert!(create(&r.store, &r.paths(), &run, "bad;text").is_err());
    let entries: Vec<ActionEntry> = r.log().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().all(|e| !e.ok && e.message.starts_with("Refused.")));
    assert_eq!(entries[0].target, "root: 14");
    assert!(entries[1].target.contains("bad;text"));
}
