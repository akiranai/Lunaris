use super::*;
use crate::runner::{FakeRunner, Output, StreamHandle};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const REPO: &str = include_str!("../../tests/fixtures/pacman/checkupdates.txt");
const AUR: &str = include_str!("../../tests/fixtures/pacman/paru-qua.txt");
const NOW: i64 = 1_800_000_000;

fn fixture_paths(dir: &std::path::Path, with_paru: bool) -> (PathBuf, PathBuf) {
    let log = dir.join("pacman.log");
    std::fs::write(&log, include_str!("../../tests/fixtures/pacman/pacman-log.txt")).unwrap();
    // Any file that exists stands in for the helper: the tests only care that its own path is the one run.
    (log, if with_paru { PathBuf::from("/usr/bin/env") } else { dir.join("paru") })
}

fn runner(repo_status: i32, repo_out: &str, repo_err: &str, aur_status: i32, aur_out: &str) -> Arc<FakeRunner> {
    Arc::new(FakeRunner::new().reply(&["/usr/bin/checkupdates"], repo_status, repo_out.as_bytes(), repo_err.as_bytes()).reply(&["/usr/bin/env", "-Qua"], aur_status, aur_out.as_bytes(), b""))
}

#[test]
fn the_real_shape_is_parsed_into_name_old_new() {
    let v = parse_updates(REPO, Kind::Repo);
    assert_eq!(v.len(), 12);
    assert_eq!(v[0], Update { name: "android-tools".into(), old: "37.0.0.p1-1.1".into(), new: "37.0.1-1.1".into(), kind: Kind::Repo });
    let keyring = v.iter().find(|u| u.name == "archlinux-keyring").unwrap();
    assert_eq!((keyring.old.as_str(), keyring.new.as_str()), ("1:20260909-1", "1:20261204-1"), "epochs stay in the version");
    let aur = parse_updates(AUR, Kind::Community);
    assert_eq!(aur.len(), 6);
    assert!(aur.iter().all(|u| u.kind == Kind::Community));
    assert_eq!(aur.iter().find(|u| u.name == "ckb-next-git").unwrap().new, "latest-commit");
}

#[test]
fn lines_that_are_not_updates_are_skipped() {
    let text = "warning: something\nfoo 1-1 -> 1-2\nbar 1-1 => 1-2\nbaz 1-1 -> \n\nqux 1 -> 2 extra\n../evil 1 -> 2\nfoo 1-1 -> 1-3\nspace name 1 -> 2\nok_name 1:1 -> 1:2\n";
    let v = parse_updates(text, Kind::Repo);
    assert_eq!(v.iter().map(|u| u.name.as_str()).collect::<Vec<_>>(), ["foo", "ok_name"], "{v:?}");
    assert_eq!(v[0].new, "1-2", "a name is listed once");
}

#[test]
fn checkupdates_results_map_to_none_some_or_could_not_check() {
    assert_eq!(run_checkupdates(&*runner(0, REPO, "", 1, "")).unwrap().len(), 12);
    assert_eq!(run_checkupdates(&*runner(2, "", "", 1, "")).unwrap(), vec![], "exit 2 is simply none");
    let err = run_checkupdates(&*runner(1, "", "error: failed to synchronize all databases (could not resolve host)\n", 1, "")).unwrap_err();
    assert_eq!(err, "error: failed to synchronize all databases (could not resolve host)");
    assert!(run_checkupdates(&*runner(1, "", "", 1, "")).unwrap_err().contains("offline"));
    assert!(run_checkupdates(&FakeRunner::new()).unwrap_err().contains("not installed"), "a missing tool says so");
}

#[test]
fn paru_results_map_to_none_some_or_a_note() {
    assert_eq!(run_paru(&*runner(0, "", "", 0, AUR), Path::new("/usr/bin/env")).unwrap().len(), 6);
    assert_eq!(run_paru(&*runner(0, "", "", 1, ""), Path::new("/usr/bin/env")).unwrap(), vec![], "exit 1 with nothing printed is none");
    let f = FakeRunner::new().reply(&["/usr/bin/env", "-Qua"], 1, b"", b"error: could not reach the AUR\n");
    assert_eq!(run_paru(&f, Path::new("/usr/bin/env")).unwrap_err(), "error: could not reach the AUR");
}

/// A runner that records the environment of each call, to prove the C locale.
type Call = (Vec<String>, Vec<(String, String)>);
struct EnvRunner(Mutex<Vec<Call>>);
impl Runner for EnvRunner {
    fn run(&self, argv: &[String]) -> std::io::Result<Output> {
        self.run_env(argv, &[])
    }
    fn run_env(&self, argv: &[String], env: &[(&str, &str)]) -> std::io::Result<Output> {
        self.0.lock().unwrap().push((argv.to_vec(), env.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()));
        Ok(Output { status: 2, stdout: vec![], stderr: vec![] })
    }
    fn stream(&self, _: &[String]) -> std::io::Result<StreamHandle> {
        Err(std::io::Error::other("no"))
    }
}

#[test]
fn the_checks_run_in_the_c_locale_with_exactly_these_commands() {
    let r = EnvRunner(Mutex::new(vec![]));
    let _ = run_checkupdates(&r);
    let _ = run_paru(&r, Path::new("/opt/helper/paru"));
    let calls = r.0.lock().unwrap().clone();
    assert_eq!(calls[0].0, ["/usr/bin/checkupdates"]);
    assert_eq!(calls[1].0, ["/opt/helper/paru", "-Qua"], "the helper that was found is the helper that runs");
    assert!(calls.iter().all(|(_, env)| env == &[("LC_ALL".to_string(), "C".to_string())]));
}

// ---- pacing, on the injected clock ----

#[test]
fn the_first_check_is_five_minutes_after_the_first_tick_then_every_six_hours() {
    let mut p = Pace::default();
    assert!(!p.due(1000, false), "start-up");
    assert!(!p.due(1000 + 299, false));
    assert!(p.due(1000 + 300, false));
    assert!(!p.due(1000 + 301, false));
    assert!(!p.due(1000 + 300 + EVERY_S - 1, false));
    assert!(p.due(1000 + 300 + EVERY_S, false));
}

#[test]
fn an_open_password_window_postpones_the_check_without_using_up_its_turn() {
    let mut p = Pace::default();
    p.due(0, false);
    assert!(!p.due(400, true), "busy: not now");
    assert!(!p.due(4000, true));
    assert!(p.due(4001, false), "as soon as the gate is free the check is still due");
}

#[test]
fn the_tick_runs_a_check_on_a_worker_and_not_again_inside_six_hours() {
    let d = tempfile::tempdir().unwrap();
    let (log, paru) = fixture_paths(d.path(), true);
    let r = runner(0, REPO, "", 0, AUR);
    let u = Arc::new(Updates::new(r.clone(), log, paru));
    u.tick(NOW);
    u.tick(NOW + 299);
    u.wait_idle();
    assert!(r.calls().is_empty(), "nothing before five minutes");
    u.tick(NOW + 300);
    u.wait_idle();
    assert_eq!(r.calls(), vec![vec!["/usr/bin/checkupdates".to_string()]], "the background check never runs paru");
    u.tick(NOW + 3600);
    u.wait_idle();
    assert_eq!(r.calls().len(), 1, "once in six hours");
    let v = u.view(NOW + 400);
    assert_eq!((v.updates.len(), v.checked_at, v.command.as_str()), (12, Some(NOW + 300), "sudo pacman -Syu"));
    u.tick(NOW + 300 + EVERY_S);
    u.wait_idle();
    assert_eq!(r.calls().len(), 2);
}

#[test]
fn nothing_runs_while_a_password_window_is_open() {
    let d = tempfile::tempdir().unwrap();
    let (log, paru) = fixture_paths(d.path(), true);
    let r = runner(0, REPO, "", 0, AUR);
    let busy = Arc::new(AtomicBool::new(true));
    let b = busy.clone();
    let u = Arc::new(Updates::new(r.clone(), log, paru).with_gate_busy(move || b.load(Ordering::SeqCst)));
    u.tick(NOW);
    u.tick(NOW + 400);
    u.wait_idle();
    assert!(r.calls().is_empty());
    assert!(u.check_now(NOW + 500).unwrap_err().contains("password window"));
    assert!(r.calls().is_empty(), "Check now is refused too");
    busy.store(false, Ordering::SeqCst);
    u.tick(NOW + 600);
    u.wait_idle();
    assert_eq!(r.calls().len(), 1);
}

#[test]
fn a_check_that_is_still_running_makes_the_next_turn_skip() {
    struct Slow(Arc<AtomicUsize>);
    impl Runner for Slow {
        fn run(&self, _: &[String]) -> std::io::Result<Output> {
            self.0.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(250));
            Ok(Output { status: 2, stdout: vec![], stderr: vec![] })
        }
        fn stream(&self, _: &[String]) -> std::io::Result<StreamHandle> {
            Err(std::io::Error::other("no"))
        }
    }
    let n = Arc::new(AtomicUsize::new(0));
    let d = tempfile::tempdir().unwrap();
    let (log, paru) = fixture_paths(d.path(), false);
    let u = Arc::new(Updates::new(Arc::new(Slow(n.clone())), log, paru));
    u.tick(NOW);
    u.tick(NOW + 300); // starts
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(u.check_now(NOW + 301).unwrap_err(), "A check has been running for 1 minute.");
    assert_eq!(u.check_now(NOW + 300 + 125).unwrap_err(), "A check has been running for 2 minutes.");
    u.wait_idle();
    assert_eq!(n.load(Ordering::SeqCst), 1);
}

// ---- Check now, the cache, the words ----

#[test]
fn check_now_also_asks_paru_when_it_exists_and_marks_those_rows_community() {
    let d = tempfile::tempdir().unwrap();
    let (log, paru) = fixture_paths(d.path(), true);
    let r = runner(0, REPO, "", 0, AUR);
    let u = Updates::new(r.clone(), log, paru);
    let v = u.check_now(NOW).unwrap();
    assert_eq!(r.calls(), vec![vec!["/usr/bin/checkupdates".to_string()], vec!["/usr/bin/env".to_string(), "-Qua".to_string()]]);
    assert_eq!(v.updates.len(), 18);
    assert_eq!(v.updates.iter().filter(|x| x.kind == Kind::Community).count(), 6);
    assert_eq!(v.command, "paru", "community packages are updated with the helper");
    assert!(v.paru && v.community_at == Some(NOW));
}

#[test]
fn without_paru_check_now_runs_only_checkupdates() {
    let d = tempfile::tempdir().unwrap();
    let (log, paru) = fixture_paths(d.path(), false);
    let r = runner(0, REPO, "", 0, AUR);
    let v = Updates::new(r.clone(), log, paru).check_now(NOW).unwrap();
    assert_eq!(r.calls().len(), 1);
    assert!(!v.paru && v.updates.iter().all(|u| u.kind == Kind::Repo));
}

#[test]
fn only_read_only_commands_are_ever_run_and_nothing_elevated() {
    let d = tempfile::tempdir().unwrap();
    let (log, paru) = fixture_paths(d.path(), true);
    let r = runner(0, REPO, "", 0, AUR);
    let u = Arc::new(Updates::new(r.clone(), log, paru));
    u.tick(NOW);
    u.tick(NOW + 300);
    u.wait_idle();
    u.check_now(NOW + 400).unwrap();
    for c in r.calls() {
        assert!(c == ["/usr/bin/checkupdates"] || c == ["/usr/bin/env", "-Qua"], "unexpected command {c:?}");
    }
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/updates/mod.rs")).unwrap();
    let code = src.split("#[cfg(test)]").next().unwrap();
    for bad in ["pkexec", "\"-Syu\"", "\"-S\"", "\"-U\"", "\"-R\"", "\"-Sy\""] {
        assert!(!code.contains(bad), "{bad}");
    }
}

/// Answers `checkupdates` from a slot the test can change between checks.
struct Switch(Mutex<(i32, String, String)>);
impl Runner for Switch {
    fn run(&self, _: &[String]) -> std::io::Result<Output> {
        let g = self.0.lock().unwrap();
        Ok(Output { status: g.0, stdout: g.1.clone().into_bytes(), stderr: g.2.clone().into_bytes() })
    }
    fn stream(&self, _: &[String]) -> std::io::Result<StreamHandle> {
        Err(std::io::Error::other("no"))
    }
}

#[test]
fn a_failed_check_keeps_the_older_list_and_says_why() {
    let d = tempfile::tempdir().unwrap();
    let (log, paru) = fixture_paths(d.path(), false);
    let sw = Arc::new(Switch(Mutex::new((0, REPO.to_string(), String::new()))));
    let u = Updates::new(sw.clone(), log, paru);
    u.check_now(NOW).unwrap();
    *sw.0.lock().unwrap() = (1, String::new(), "error: offline\n".to_string());
    let v = u.check_now(NOW + 100).unwrap();
    assert_eq!((v.updates.len(), v.checked_at, v.error.as_deref()), (12, Some(NOW), Some("error: offline")), "the older list stays, with its own time");
    assert_eq!(u.fact(NOW + 100).unwrap().count, 12);
    *sw.0.lock().unwrap() = (2, String::new(), String::new());
    let v = u.check_now(NOW + 200).unwrap();
    assert_eq!((v.updates.len(), v.error), (0, None), "a good check clears the error");
    // Never a good check: no answer, no fact.
    let d2 = tempfile::tempdir().unwrap();
    let (l2, p2) = fixture_paths(d2.path(), false);
    let bad = Updates::new(Arc::new(Switch(Mutex::new((1, String::new(), "error: offline".into())))), l2, p2);
    assert_eq!(bad.check_now(NOW).unwrap().checked_at, None);
    assert!(bad.fact(NOW).is_none());
}

#[test]
fn days_since_the_last_system_update_come_from_the_package_log() {
    let d = tempfile::tempdir().unwrap();
    let (log, paru) = fixture_paths(d.path(), false);
    let u = Updates::new(runner(2, "", "", 1, ""), log, paru);
    let last = pacmanlog::parse_stamp("2026-11-29T01:18:34+0100").unwrap();
    let v = u.check_now(last + 10 * 86_400 + 5).unwrap();
    assert_eq!((v.days_since, v.last_update_s), (Some(10), Some(last)));
    assert!(v.updates.is_empty() && v.error.is_none());
}

#[test]
fn a_missing_package_log_is_unknown_not_an_error() {
    let d = tempfile::tempdir().unwrap();
    let u = Updates::new(runner(0, REPO, "", 1, ""), d.path().join("no-such.log"), d.path().join("paru"));
    let v = u.check_now(NOW).unwrap();
    assert_eq!((v.days_since, v.last_update_s), (None, None));
    assert_eq!(v.updates.len(), 12);
}

#[test]
fn waiting_since_is_kept_while_updates_wait_and_cleared_when_none_do() {
    let d = tempfile::tempdir().unwrap();
    let (log, paru) = fixture_paths(d.path(), false);
    let r = Arc::new(FakeRunner::new().reply(&["/usr/bin/checkupdates"], 0, b"foo 1-1 -> 1-2\n", b""));
    let u = Updates::new(r, log.clone(), paru.clone());
    u.check_now(1000).unwrap();
    u.check_now(5000).unwrap();
    assert_eq!(u.fact(5000).unwrap().waiting_since, Some(1000), "the first time they were seen waiting");
    // Now nothing waits.
    {
        let mut c = u.cache.lock().unwrap();
        c.repo.clear();
    }
    let none = Updates::new(Arc::new(FakeRunner::new().reply(&["/usr/bin/checkupdates"], 2, b"", b"")), log, paru);
    none.check_now(9000).unwrap();
    let f = none.fact(9000).unwrap();
    assert_eq!((f.count, f.waiting_since), (0, None));
}

#[test]
fn a_stuck_check_database_gets_the_plain_message_and_the_raw_error_goes_to_the_log() {
    let d = tempfile::tempdir().unwrap();
    let (log, paru) = fixture_paths(d.path(), false);
    let raw = "error: failed to init transaction (unable to lock database)\nerror: could not lock database: File exists\n";
    let logged: Arc<Mutex<Vec<String>>> = Arc::default();
    let l = logged.clone();
    let u = Updates::new(runner(1, "", raw, 1, ""), log, paru).with_detail_log(move |_, t| l.lock().unwrap().push(t.to_string()));
    let v = u.check_now(NOW).unwrap();
    assert_eq!(v.error.as_deref(), Some(LOCK_TEXT));
    assert_eq!(LOCK_TEXT, "The update check could not run. If this keeps happening, restart the PC or remove the check's leftover lock; details are in the action log.");
    assert_eq!(logged.lock().unwrap().len(), 1);
    assert!(logged.lock().unwrap()[0].contains("unable to lock database"));
    // The other wording named by the tool, and an ordinary failure that keeps its own words.
    let u = Updates::new(runner(1, "", "error: Unable to update database\n", 1, ""), d.path().join("x.log"), d.path().join("p"));
    assert_eq!(u.check_now(NOW).unwrap().error.as_deref(), Some(LOCK_TEXT));
    let u = Updates::new(runner(1, "", "error: could not resolve host\n", 1, ""), d.path().join("x.log"), d.path().join("p"));
    assert_eq!(u.check_now(NOW).unwrap().error.as_deref(), Some("error: could not resolve host"));
}
