use super::*;
use crate::config::{Config, State};
use crate::paths::Paths;
use crate::runner::{Output, StreamHandle};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

const T1: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

fn crash(time_s: i64, exe: &str) -> Crash {
    Crash { id: format!("{time_s}-1"), time_s, exe: exe.into(), signal: "SIGSEGV".into() }
}

fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

// ---- the pure logic ----

#[test]
fn the_first_look_only_notes_what_is_already_in_the_log() {
    let mut m = Memory::default();
    assert_eq!(m.observe_log(&[T1 - 10 * DAY, T1 - DAY], 0), Step::Nothing);
    assert_eq!(m.noted, T1 - DAY);
    assert!(m.pending.is_none(), "an old update is not checked");
    // A log without any upgrade: the first upgrade after that is noticed.
    let mut m = Memory::default();
    assert_eq!(m.observe_log(&[], 0), Step::Nothing);
    assert_eq!(m.observe_log(&[T1], 0), Step::TakeBefore { tx_s: T1, restarted: false });
}

#[test]
fn the_same_set_changes_nothing_and_a_new_upgrade_asks_for_before() {
    let mut m = Memory { noted: T1, ..Memory::default() };
    assert_eq!(m.observe_log(&[T1 - DAY, T1], T1 - 3600), Step::Nothing);
    assert_eq!(m.observe_log(&[], T1 - 3600), Step::Nothing);
    assert_eq!(m.observe_log(&[T1, T1 + 600], T1 - 3600), Step::TakeBefore { tx_s: T1 + 600, restarted: false });
    assert_eq!(m.noted, T1 + 600);
    // Noticed only after a restart: "before" cannot be the failed list.
    let mut m = Memory { noted: T1, ..Memory::default() };
    assert_eq!(m.observe_log(&[T1 + 100], T1 + 5000), Step::TakeBefore { tx_s: T1 + 100, restarted: true });
}

#[test]
fn an_update_without_a_restart_gives_no_card_however_long_it_waits() {
    let mut m = Memory { noted: T1, ..Memory::default() };
    m.set_before(T1 + 10, Before::default());
    let boot = T1 - 5 * DAY;
    for later in [60, 900, 3600, 3 * DAY] {
        assert_eq!(m.tick(T1 + 10 + later, boot), Step::Nothing, "{later}");
    }
    assert!(m.done.is_none() && m.pending.as_ref().unwrap().boot_after_s.is_none());
}

#[test]
fn after_is_taken_fifteen_minutes_after_the_first_start_up_following_the_update() {
    let mut m = Memory { noted: T1, ..Memory::default() };
    m.set_before(T1 + 10, Before::default());
    let boot = T1 + 4000;
    assert_eq!(m.tick(boot + 5, boot), Step::Nothing, "just started");
    assert_eq!(m.pending.as_ref().unwrap().boot_after_s, Some(boot));
    assert_eq!(m.tick(boot + SETTLE_S - 1, boot), Step::Nothing);
    // A later restart does not move the clock: it counts from the first one.
    assert_eq!(m.tick(boot + SETTLE_S, boot + 99_999), Step::RunAfter);
    assert_eq!(m.pending.as_ref().unwrap().boot_after_s, Some(boot));
    m.finish(Done { tx_s: T1 + 10, done_s: boot + SETTLE_S, ..Done::default() });
    assert!(m.pending.is_none() && m.done.is_some());
    assert_eq!(m.tick(boot + 5000, boot), Step::Nothing, "nothing pending, nothing to do");
    // A boot time that is not known never counts as a restart.
    let mut u = Memory::default();
    u.set_before(T1, Before::default());
    assert_eq!(u.tick(T1 + 10 * DAY, 0), Step::Nothing);
}

#[test]
fn two_updates_before_one_restart_make_one_check_against_the_earliest_before() {
    // Seen one after the other.
    let mut m = Memory { noted: T1 - DAY, ..Memory::default() };
    assert_eq!(m.observe_log(&[T1], T1 - 100), Step::TakeBefore { tx_s: T1, restarted: false });
    let first = Before { failed: Some(names(&["a.service"])), crashes: names(&["x"]) };
    m.set_before(T1, first.clone());
    assert_eq!(m.observe_log(&[T1, T1 + 3000], T1 - 100), Step::Nothing, "the second update asks for no new before");
    assert_eq!(m.noted, T1 + 3000);
    m.set_before(T1 + 3000, Before::default());
    assert_eq!(m.pending.as_ref().unwrap().before, first, "a late before never replaces the earliest");
    assert_eq!(m.pending.as_ref().unwrap().tx_s, T1);
    // Seen together: the earliest of the new ones.
    let mut m = Memory { noted: T1 - DAY, ..Memory::default() };
    assert_eq!(m.observe_log(&[T1, T1 + 3000], T1 - 100), Step::TakeBefore { tx_s: T1, restarted: false });
}

#[test]
fn what_is_new_is_what_is_failing_now_and_was_not_before() {
    let before = before_from(T1, false, &names(&["old.service"]), &[crash(T1 - 3600, "/usr/bin/oldcrash"), crash(T1 - 2 * DAY, "/usr/bin/toolong")]);
    assert_eq!(before.failed, Some(names(&["old.service"])));
    assert_eq!(before.crashes, names(&["oldcrash"]), "only the day before the update");
    // The same set: nothing new, and it says it compared.
    let same = compare(&before, T1, T1 + 5000, &names(&["old.service"]), &[crash(T1 - 3600, "/usr/bin/oldcrash")]);
    assert_eq!((same.new_failed.len(), same.new_crashes.len(), same.failed_compared), (0, 0, true));
    // A new service failed.
    let svc = compare(&before, T1, T1 + 5000, &names(&["old.service", "new.service"]), &[]);
    assert_eq!(svc.new_failed, names(&["new.service"]));
    // A new crash only: no failed service, so no notice will come from it.
    let cr = compare(&before, T1, T1 + 5000, &names(&["old.service"]), &[crash(T1 + 100, "/usr/bin/fresh"), crash(T1 + 200, "/usr/bin/fresh"), crash(T1 + 300, "/usr/bin/oldcrash")]);
    assert_eq!((cr.new_failed.len(), cr.new_crashes), (0, names(&["fresh"])), "a program that crashed before is not new, and one crash a program is enough");
    // A crash from before the update is not an after-crash.
    assert!(compare(&before, T1, T1 + 5000, &[], &[crash(T1 - 10, "/usr/bin/early")]).new_crashes.is_empty());
    // A service that was failing before and is fixed now is simply gone.
    assert!(compare(&before, T1, T1 + 5000, &[], &[]).new_failed.is_empty());
}

#[test]
fn a_long_list_is_kept_whole_up_to_the_state_file_bound() {
    let many: Vec<String> = (0..80).map(|i| format!("s{i:02}.service")).collect();
    let d = compare(&Before { failed: Some(vec![]), crashes: vec![] }, T1, T1, &many, &[]);
    assert_eq!(d.new_failed.len(), 50);
    assert_eq!(d.new_failed[0], "s00.service");
}

#[test]
fn an_update_noticed_after_a_restart_cannot_compare_services() {
    let before = before_from(T1, true, &names(&["whatever.service"]), &[]);
    assert_eq!(before.failed, None);
    let d = compare(&before, T1, T1 + 9000, &names(&["whatever.service"]), &[crash(T1 + 5, "/usr/bin/x")]);
    assert_eq!((d.failed_compared, d.new_failed.len(), d.new_crashes), (false, 0, names(&["x"])));
}

#[test]
fn the_notice_names_one_service_or_counts_several() {
    assert_eq!(notice_text(&names(&["a.service"])).0, "Worth a look after the update: a.service failed");
    assert_eq!(notice_text(&names(&["a.service", "b.service"])).0, "Worth a look after the update: 2 services failed");
    assert!(notice_text(&names(&["a.service"])).1.contains("Problems page"));
}

// ---- the worker, with a state file and a scripted system ----

/// The system as the check sees it: failed services (system scope) and the crash list.
struct Sys {
    failed: Mutex<Vec<String>>,
    crashes: Mutex<Vec<(i64, String)>>,
    calls: AtomicUsize,
    /// Makes reading the failed services panic (a stand-in for the app quitting at that moment).
    explode: std::sync::atomic::AtomicBool,
}

impl Sys {
    fn new() -> Arc<Sys> {
        Arc::new(Sys { failed: Mutex::new(vec![]), crashes: Mutex::new(vec![]), calls: AtomicUsize::new(0), explode: Default::default() })
    }
}

impl Runner for Sys {
    fn run(&self, argv: &[String]) -> std::io::Result<Output> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert!(!self.explode.load(Ordering::SeqCst), "boom");
        let json = match argv[0].as_str() {
            "systemctl" if argv.iter().any(|a| a == "--user") => "[]".to_string(),
            "systemctl" => serde_json::to_string(&self.failed.lock().unwrap().iter().map(|u| serde_json::json!({"unit": u, "description": ""})).collect::<Vec<_>>()).unwrap(),
            "coredumpctl" => serde_json::to_string(&self.crashes.lock().unwrap().iter().enumerate().map(|(i, (t, e))| serde_json::json!({"time": t * 1_000_000, "pid": 100 + i, "sig": 11, "exe": e})).collect::<Vec<_>>()).unwrap(),
            other => panic!("unexpected command {other}"),
        };
        Ok(Output { status: 0, stdout: json.into_bytes(), stderr: vec![] })
    }
    fn stream(&self, _: &[String]) -> std::io::Result<StreamHandle> {
        Err(std::io::Error::other("no"))
    }
}

struct Rig {
    _d: tempfile::TempDir,
    shared: Arc<Shared>,
    sys: Arc<Sys>,
    log: PathBuf,
    boot: Arc<AtomicI64>,
    notices: Arc<Mutex<Vec<(String, String, i64)>>>,
    after: Arc<AfterUpdate>,
    busy: Arc<std::sync::atomic::AtomicBool>,
}

fn stamp(t: i64) -> String {
    // The log's own format, written in UTC.
    let days = t.div_euclid(86_400);
    let (y, m, d) = civil(days);
    let s = t.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}+0000", s / 3600, (s % 3600) / 60, s % 60)
}

fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn upgrade_lines(t: i64) -> String {
    format!("[{s}] [ALPM] transaction started\n[{s}] [ALPM] upgraded foo (1 -> 2)\n[{s}] [ALPM] transaction completed\n", s = stamp(t))
}

fn rig(initial_upgrades: &[i64]) -> Rig {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::under(d.path());
    let shared = Arc::new(Shared::new(paths, Config::default(), State::default(), None));
    let log = d.path().join("pacman.log");
    std::fs::write(&log, initial_upgrades.iter().map(|t| upgrade_lines(*t)).collect::<String>()).unwrap();
    let sys = Sys::new();
    let boot = Arc::new(AtomicI64::new(T1 - 10 * DAY));
    let notices: Arc<Mutex<Vec<(String, String, i64)>>> = Arc::default();
    let busy = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (b, n, bz) = (boot.clone(), notices.clone(), busy.clone());
    let after = Arc::new(
        AfterUpdate::new(shared.clone(), sys.clone(), log.clone(), move |_| b.load(Ordering::SeqCst), move |t, body, now| n.lock().unwrap().push((t.into(), body.into(), now)))
            .with_gate_busy(move || bz.load(Ordering::SeqCst)),
    );
    Rig { _d: d, shared, sys, log, boot, notices, after, busy }
}

impl Rig {
    fn append_upgrade(&self, t: i64) {
        use std::io::Write;
        std::fs::OpenOptions::new().append(true).open(&self.log).unwrap().write_all(upgrade_lines(t).as_bytes()).unwrap();
    }
    fn go(&self, now: i64) {
        self.after.tick(now);
        self.after.wait_idle();
    }
    fn saved(&self) -> State {
        crate::config::load_state(&self.shared.paths)
    }
}

#[test]
fn a_full_round_nothing_new_failing_makes_a_result_and_no_notice() {
    let r = rig(&[T1 - 3 * DAY]);
    *r.sys.failed.lock().unwrap() = names(&["old.service"]);
    r.go(T1);
    assert_eq!(r.saved().pkg_noted_tx, T1 - 3 * DAY, "the first look only notes");
    assert!(r.saved().after_pending.is_none());
    // An update happens; the next look (10 minutes later) notices it and records "before".
    r.append_upgrade(T1 + 100);
    r.go(T1 + 300);
    assert!(r.saved().after_pending.is_none(), "the log is looked at only every ten minutes");
    r.go(T1 + 600);
    let p = r.saved().after_pending.unwrap();
    assert_eq!((p.tx_s, p.before.failed.clone(), p.boot_after_s), (T1 + 100, Some(names(&["old.service"])), None));
    assert_eq!(r.saved().pkg_noted_tx, T1 + 100);
    // No restart yet: ticks change nothing, however long.
    r.go(T1 + 660);
    r.go(T1 + 7200);
    assert!(r.saved().after_result.is_none());
    // Restart: the first start-up after the update.
    r.boot.store(T1 + 8000, Ordering::SeqCst);
    r.go(T1 + 8100);
    assert_eq!(r.saved().after_pending.unwrap().boot_after_s, Some(T1 + 8000));
    assert!(r.saved().after_result.is_none(), "not before fifteen minutes");
    r.go(T1 + 8000 + SETTLE_S);
    let done = r.saved().after_result.unwrap();
    assert_eq!((done.tx_s, done.failed_compared, done.new_failed, done.new_crashes), (T1 + 100, true, vec![], vec![]));
    assert!(r.saved().after_pending.is_none());
    assert!(r.notices.lock().unwrap().is_empty(), "nothing new is failing: no notice");
}

#[test]
fn a_new_failed_service_makes_one_quiet_notice_and_a_new_crash_alone_makes_none() {
    let r = rig(&[T1 - DAY]);
    r.go(T1);
    r.append_upgrade(T1 + 100);
    r.go(T1 + 600);
    r.boot.store(T1 + 1000, Ordering::SeqCst);
    r.go(T1 + 1100);
    // Only a crash is new.
    r.sys.crashes.lock().unwrap().push((T1 + 1200, "/usr/bin/fresh".into()));
    r.go(T1 + 1000 + SETTLE_S);
    assert_eq!(r.saved().after_result.unwrap().new_crashes, names(&["fresh"]));
    assert!(r.notices.lock().unwrap().is_empty());
    // A second update, a restart, and now a service has failed.
    r.append_upgrade(T1 + 5000);
    r.go(T1 + 5600);
    r.boot.store(T1 + 6000, Ordering::SeqCst);
    r.go(T1 + 6100);
    *r.sys.failed.lock().unwrap() = names(&["new.service"]);
    r.go(T1 + 6000 + SETTLE_S + 100);
    let done = r.saved().after_result.unwrap();
    assert_eq!((done.tx_s, done.new_failed), (T1 + 5000, names(&["new.service"])));
    let n = r.notices.lock().unwrap().clone();
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].0, "Worth a look after the update: new.service failed");
}

#[test]
fn the_log_is_not_read_again_while_it_has_not_changed_and_never_more_often_than_every_ten_minutes() {
    let r = rig(&[T1 - DAY]);
    r.go(T1);
    let calls = r.sys.calls.load(Ordering::SeqCst);
    assert_eq!(calls, 0, "no update, no reading of services or crashes");
    r.append_upgrade(T1 + 50);
    for t in [T1 + 60, T1 + 120, T1 + 540] {
        r.go(t);
        assert_eq!(r.sys.calls.load(Ordering::SeqCst), 0, "not before ten minutes ({t})");
    }
    r.go(T1 + 600);
    assert_eq!(r.sys.calls.load(Ordering::SeqCst), 3, "failed system, failed user, crash list: once");
    // Unchanged log: later looks read nothing and run nothing.
    r.go(T1 + 1200);
    r.go(T1 + 1800);
    assert_eq!(r.sys.calls.load(Ordering::SeqCst), 3);
}

#[test]
fn nothing_runs_while_a_password_window_is_open_and_the_turn_is_kept() {
    let r = rig(&[T1 - DAY]);
    r.busy.store(true, Ordering::SeqCst);
    r.go(T1);
    r.go(T1 + 700);
    assert_eq!(r.saved().pkg_noted_tx, 0, "the log was not even looked at");
    r.busy.store(false, Ordering::SeqCst);
    r.go(T1 + 701);
    assert_eq!(r.saved().pkg_noted_tx, T1 - DAY);
}

#[test]
fn a_restart_of_lunaris_in_between_keeps_the_check_going() {
    let r = rig(&[T1 - DAY]);
    r.go(T1);
    r.append_upgrade(T1 + 100);
    r.go(T1 + 600);
    // A new run of the app: a fresh worker over the same state file.
    let st = r.saved();
    let shared = Arc::new(Shared::new(r.shared.paths.clone(), Config::default(), st, None));
    let boot = Arc::new(AtomicI64::new(T1 + 3000));
    let b = boot.clone();
    let again = Arc::new(AfterUpdate::new(shared.clone(), r.sys.clone(), r.log.clone(), move |_| b.load(Ordering::SeqCst), |_, _, _| {}));
    again.tick(T1 + 3100);
    again.wait_idle();
    again.tick(T1 + 3000 + SETTLE_S + 100);
    again.wait_idle();
    let done = crate::config::load_state(&shared.paths).after_result.unwrap();
    assert_eq!(done.tx_s, T1 + 100);
    assert!(done.failed_compared, "the before was taken while the first run was up");
}

#[test]
fn an_update_noticed_only_after_the_restart_compares_crashes_and_says_services_were_not_compared() {
    let r = rig(&[T1 - DAY]);
    r.go(T1);
    r.append_upgrade(T1 + 100);
    r.boot.store(T1 + 500, Ordering::SeqCst); // the PC already restarted before the look
    r.go(T1 + 600);
    assert_eq!(r.saved().after_pending.unwrap().before.failed, None);
    r.go(T1 + 700);
    *r.sys.failed.lock().unwrap() = names(&["failing-before-anyway.service"]);
    r.go(T1 + 500 + SETTLE_S + 120);
    let done = r.saved().after_result.unwrap();
    assert!(!done.failed_compared && done.new_failed.is_empty());
    assert!(r.notices.lock().unwrap().is_empty(), "no notice for services that cannot be compared");
}

#[test]
fn a_quit_between_noting_and_taking_before_loses_nothing() {
    let r = rig(&[T1 - DAY]);
    r.go(T1);
    r.append_upgrade(T1 + 100);
    r.sys.explode.store(true, Ordering::SeqCst);
    let hit = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| r.after.run(T1 + 600, true)));
    assert!(hit.is_err(), "the read was cut short");
    let st = r.saved();
    assert_eq!(st.pkg_noted_tx, T1 - DAY, "the new time was not saved without its before");
    assert!(st.after_pending.is_none());
    // Next time round the update is noticed again, with its before.
    r.sys.explode.store(false, Ordering::SeqCst);
    r.after.run(T1 + 1300, true);
    let st = r.saved();
    assert_eq!((st.pkg_noted_tx, st.after_pending.map(|p| p.tx_s)), (T1 + 100, Some(T1 + 100)));
}
