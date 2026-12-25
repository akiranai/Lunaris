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

// ---- Flatpak, the second helper, what was and was not looked at, and the list after an update ----

const REMOTES: [&str; 3] = ["flatpak", "remotes", "--columns=name"];
const APPS: [&str; 4] = ["flatpak", "list", "--app", "--columns=application,name"];
const WAITING: [&str; 4] = ["flatpak", "remote-ls", "--updates", "--columns=application,version,origin"];
const FOREIGN: [&str; 2] = ["/usr/bin/pacman", "-Qmq"];
// A version may be empty, and one line per ref means the same name can come twice.
const FLAT: &str = "org.example.Paint\t2.0\texample-shop\norg.example.Paint\t2.0\texample-shop\norg.example.Notes\t\texample-shop\norg.example.Platform\t\texample-shop\norg.example.Platform\t\texample-shop\n";

fn flat_runner(status: i32, out: &str, err: &str) -> FakeRunner {
    FakeRunner::new()
        .reply(&["/usr/bin/checkupdates"], 2, b"", b"")
        .reply(&["/usr/bin/env", "-Qua"], 1, b"", b"")
        .reply(&REMOTES, 0, b"example-shop\n", b"")
        .reply(&APPS, 0, b"org.example.Paint\tPaint\norg.example.Notes\tNotes\n", b"")
        .reply(&WAITING, status, out.as_bytes(), err.as_bytes())
}

fn state_of(v: &View, kind: Kind) -> Option<State> {
    v.kinds.iter().find(|k| k.kind == kind).map(|k| k.state)
}

fn flat_updates(d: &std::path::Path, r: FakeRunner) -> Updates {
    let (log, paru) = fixture_paths(d, false);
    Updates::new(Arc::new(r), log, paru).with_flatpak(vec![d.join("flatpak")])
}

#[test]
fn flatpak_apps_are_named_and_the_rest_are_shared_parts() {
    let d = tempfile::tempdir().unwrap();
    let u = flat_updates(d.path(), flat_runner(0, FLAT, ""));
    let v = u.check_now(NOW).unwrap();
    let names: Vec<(&str, &str, Kind)> = v.updates.iter().map(|x| (x.name.as_str(), x.new.as_str(), x.kind)).collect();
    assert_eq!(names, [("Paint", "2.0", Kind::Flatpak), ("Notes", "", Kind::Flatpak)]);
    assert_eq!(v.shared_parts, 2);
    assert_eq!(state_of(&v, Kind::Flatpak), Some(State::Fresh));
    assert_eq!(v.command, "flatpak update", "only Flatpak waits");
    assert_eq!(u.fact(NOW).unwrap().count, 4);
    assert_eq!(command_for(true, None, true), "sudo pacman -Syu && flatpak update");
    assert_eq!(command_for(true, Some("yay"), true), "yay && flatpak update");
}

#[test]
fn a_flatpak_check_that_fails_is_could_not_be_checked_never_none() {
    // A plain failure, and the tool's way of exiting 0 while saying it could not load a shop's list.
    for r in [flat_runner(1, "", "error: Unable to load summary from remote example-shop\n"), flat_runner(0, "", "error: Unable to load summary from remote example-shop: No cached summary\n")] {
        let d = tempfile::tempdir().unwrap();
        let v = flat_updates(d.path(), r).check_now(NOW).unwrap();
        assert_eq!(state_of(&v, Kind::Flatpak), Some(State::Failed));
    }
}

#[test]
fn flatpak_is_only_a_kind_when_it_is_installed_and_has_a_shop() {
    let d = tempfile::tempdir().unwrap();
    let none = FakeRunner::new().reply(&["/usr/bin/checkupdates"], 2, b"", b"");
    let v = flat_updates(d.path(), none).check_now(NOW).unwrap();
    assert_eq!(state_of(&v, Kind::Flatpak), None, "not installed");
    let r = Arc::new(FakeRunner::new().reply(&["/usr/bin/checkupdates"], 2, b"", b"").reply(&REMOTES, 0, b"", b""));
    let (log, paru) = fixture_paths(d.path(), false);
    let v = Updates::new(r.clone(), log, paru).with_flatpak(vec![]).check_now(NOW).unwrap();
    assert_eq!(state_of(&v, Kind::Flatpak), None, "no shop set up");
    assert!(!r.calls().iter().any(|c| c.contains(&"remote-ls".to_string())), "and no shop is asked");
}

#[test]
fn yay_is_used_when_paru_is_absent() {
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("x.log");
    let yay = d.path().join("yay");
    std::fs::write(&yay, "").unwrap();
    let argv = yay.to_string_lossy().into_owned();
    let r = Arc::new(FakeRunner::new().reply(&["/usr/bin/checkupdates"], 2, b"", b"").reply(&[&argv, "-Qua"], 0, AUR.as_bytes(), b""));
    let u = Arc::new(Updates::new(r.clone(), log, d.path().join("paru")).with_yay(yay));
    u.tick(NOW);
    u.tick(NOW + 300);
    u.wait_idle();
    assert_eq!(r.calls().len(), 1, "the background check never runs the helper");
    assert_eq!(state_of(&u.view(NOW + 300), Kind::Community), Some(State::Never));
    let v = u.check_now(NOW + 400).unwrap();
    assert_eq!((v.updates.len(), v.command.as_str(), v.helper.as_deref()), (6, "yay", Some("yay")));
}

#[test]
fn what_was_not_looked_at_is_said_for_each_kind() {
    let d = tempfile::tempdir().unwrap();
    let (log, paru) = fixture_paths(d.path(), true);
    let r = Arc::new(flat_runner(0, "", "").reply(&FOREIGN, 0, b"example-aur\n", b""));
    let u = Arc::new(Updates::new(r, log, paru).with_flatpak(vec![]).with_foreign_probe());
    u.tick(NOW);
    u.tick(NOW + 300);
    u.wait_idle();
    let v = u.view(NOW + 400);
    assert_eq!(v.kinds.iter().map(|k| (k.kind, k.state)).collect::<Vec<_>>(), [(Kind::Repo, State::Fresh), (Kind::Community, State::Never), (Kind::Flatpak, State::Fresh)]);
    u.check_now(NOW + 500).unwrap();
    let v = u.view(NOW + 500 + FRESH_S + 1);
    assert!(v.kinds.iter().all(|k| k.state == State::Old), "{:?}", v.kinds);
}

#[test]
fn community_packages_are_a_kind_only_when_the_pc_has_some() {
    let d = tempfile::tempdir().unwrap();
    let (log, paru) = fixture_paths(d.path(), true);
    let none = FakeRunner::new().reply(&["/usr/bin/checkupdates"], 2, b"", b"").reply(&["/usr/bin/env", "-Qua"], 1, b"", b"").reply(&FOREIGN, 1, b"", b"");
    let v = Updates::new(Arc::new(none), log.clone(), paru).with_foreign_probe().check_now(NOW).unwrap();
    assert_eq!(state_of(&v, Kind::Community), None);
    let no_helper = FakeRunner::new().reply(&["/usr/bin/checkupdates"], 2, b"", b"").reply(&FOREIGN, 0, b"example-aur\n", b"");
    let v = Updates::new(Arc::new(no_helper), log, d.path().join("no-paru")).with_foreign_probe().check_now(NOW).unwrap();
    assert_eq!(state_of(&v, Kind::Community), Some(State::NoTool), "packages, but nothing to check them with");
}

fn add_installed(db: &std::path::Path, name: &str, version: &str) {
    std::fs::create_dir_all(db.join(format!("{name}-{version}"))).unwrap();
}

#[test]
fn after_an_update_the_list_and_the_last_update_are_read_again() {
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("pacman.log");
    std::fs::write(&log, "").unwrap();
    let paru = PathBuf::from("/usr/bin/env");
    let db = d.path().join("db");
    for (n, v) in [("repo-one", "1-1"), ("repo-two", "1-1"), ("aur-one", "1:1.0-1"), ("aur-two", "r5.abc-1")] {
        add_installed(&db, n, v);
    }
    let r = runner(0, "repo-one 1-1 -> 1-2\nrepo-two 1-1 -> 1-2\n", "", 0, "aur-one 1:1.0-1 -> 1:1.1-1\naur-two r5.abc-1 -> latest-commit\n");
    let u = Updates::new(r.clone(), log.clone(), paru).with_pacman_db(db.clone());
    assert_eq!(u.check_now(NOW).unwrap().updates.len(), 4);
    assert_eq!(u.view(NOW + 1).updates.len(), 4, "nothing happened");
    // The person updates two of them: the package database and the log change.
    std::fs::remove_dir(db.join("repo-one-1-1")).unwrap();
    add_installed(&db, "repo-one", "1-2");
    std::fs::remove_dir(db.join("aur-one-1:1.0-1")).unwrap();
    add_installed(&db, "aur-one", "1:1.1-1");
    std::fs::write(&log, "[2027-01-15T08:00:00+0000] [PACMAN] Running 'pacman -Syu'\n[2027-01-15T08:00:00+0000] [PACMAN] starting full system upgrade\n[2027-01-15T08:00:01+0000] [ALPM] transaction started\n[2027-01-15T08:00:02+0000] [ALPM] upgraded repo-one (1-1 -> 1-2)\n[2027-01-15T08:00:03+0000] [ALPM] transaction completed\n").unwrap();
    let t = pacmanlog::parse_stamp("2027-01-15T08:00:03+0000").unwrap();
    let v = u.view(t + 60);
    assert_eq!(v.updates.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["repo-two", "aur-two"]);
    assert_eq!((v.days_since, v.last_update_s), (Some(0), Some(t)));
    assert_eq!(u.fact(t + 60).unwrap().count, 2);
    assert_eq!(r.calls().len(), 2, "no command was run for this");
}

#[test]
fn a_flatpak_result_is_dropped_when_flatpak_changed_since() {
    let d = tempfile::tempdir().unwrap();
    let u = flat_updates(d.path(), flat_runner(0, FLAT, ""));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    u.check_now(now - 100).unwrap();
    std::fs::create_dir_all(d.path().join("flatpak")).unwrap();
    std::fs::write(d.path().join("flatpak/.changed"), "").unwrap();
    let v = u.view(now);
    assert_eq!((v.updates.len(), v.shared_parts, state_of(&v, Kind::Flatpak)), (0, 0, Some(State::Changed)));
}

#[test]
fn a_flatpak_answer_counts_even_when_the_system_check_never_worked() {
    let d = tempfile::tempdir().unwrap();
    let r = flat_runner(0, FLAT, "").reply(&["/usr/bin/checkupdates"], 1, b"", b"error: offline\n");
    let u = flat_updates(d.path(), r);
    let v = u.check_now(NOW).unwrap();
    assert_eq!(v.checked_at, None);
    assert_eq!(u.fact(NOW).map(|f| f.count), Some(4));
}

fn alpm(words: &str) -> String {
    format!("[2027-01-15T08:00:01+0000] [ALPM] transaction started\n[2027-01-15T08:00:02+0000] [ALPM] {words}\n[2027-01-15T08:00:03+0000] [ALPM] transaction completed\n")
}

#[test]
fn a_downgrade_after_the_check_marks_that_kind_as_changed() {
    // (the package, the kind the downgrade makes uncertain)
    for (pkg, kind) in [("repo-one", Kind::Repo), ("not-on-the-list", Kind::Repo), ("aur-one", Kind::Community)] {
        let d = tempfile::tempdir().unwrap();
        let log = d.path().join("pacman.log");
        std::fs::write(&log, "").unwrap();
        let db = d.path().join("db");
        add_installed(&db, "repo-one", "2-1");
        add_installed(&db, "aur-one", "1-1");
        let r = Arc::new(FakeRunner::new().reply(&["/usr/bin/checkupdates"], 0, b"repo-one 2-1 -> 3-1\n", b"").reply(&["/usr/bin/env", "-Qua"], 1, b"", b"").reply(&FOREIGN, 0, b"aur-one\n", b""));
        let u = Updates::new(r, log.clone(), PathBuf::from("/usr/bin/env")).with_pacman_db(db.clone()).with_foreign_probe();
        let t = pacmanlog::parse_stamp("2027-01-15T08:00:03+0000").unwrap();
        u.check_now(t - 600).unwrap();
        std::fs::write(&log, alpm(&format!("downgraded {pkg} (2-1 -> 1-9)"))).unwrap();
        let v = u.view(t + 60);
        assert_eq!(state_of(&v, kind), Some(State::Changed), "{pkg}");
        let other = if kind == Kind::Repo { Kind::Community } else { Kind::Repo };
        assert_eq!(state_of(&v, other), Some(State::Fresh), "{pkg}");
        // A check made after it is good again.
        assert_eq!(state_of(&u.check_now(t + 120).unwrap(), kind), Some(State::Fresh));
    }
}

#[test]
fn a_package_waits_from_the_first_time_it_was_seen_and_turns_do_not_add_up() {
    let d = tempfile::tempdir().unwrap();
    let (log, paru) = fixture_paths(d.path(), false);
    let sw = Arc::new(Switch(Mutex::new((0, "one 1 -> 2\n".into(), String::new()))));
    let u = Updates::new(sw.clone(), log, paru);
    let check = |list: &str, t: i64| {
        *sw.0.lock().unwrap() = (0, list.into(), String::new());
        u.check_now(t).unwrap();
        u.fact(t).unwrap().waiting_since
    };
    assert_eq!(check("one 1 -> 2\n", 1000), Some(1000));
    assert_eq!(check("one 1 -> 3\ntwo 1 -> 2\n", 2000), Some(1000), "a newer version of a waiting package is still that wait");
    assert_eq!(check("two 1 -> 2\n", 3000), Some(2000), "the oldest that still waits");
    assert_eq!(check("three 1 -> 2\n", 4000), Some(4000), "taking turns is not one long wait");
}

#[test]
fn held_back_packages_are_told_because_the_tools_leave_them_out() {
    let d = tempfile::tempdir().unwrap();
    let (log, paru) = fixture_paths(d.path(), false);
    let db = d.path().join("db");
    add_installed(&db, "mesa", "1-1");
    let r = FakeRunner::new().reply(&["/usr/bin/checkupdates"], 2, b"", b"").reply(&FOREIGN, 1, b"", b"").reply(&["/usr/bin/pacman-conf", "IgnorePkg"], 0, b"mesa\nnot-here\nlinux*\n", b"").reply(&["/usr/bin/pacman-conf", "IgnoreGroup"], 0, b"example\n", b"");
    let v = Updates::new(Arc::new(r), log, paru).with_foreign_probe().with_pacman_db(db).check_now(NOW).unwrap();
    assert_eq!(v.held, ["mesa", "linux*", "group example"]);
}
