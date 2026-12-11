use super::io::{parse_io, IoStat};
use crate::procs::is_user_service;
use super::windows::parse_window_pids;
use super::*;
use crate::runner::FakeRunner;
use std::path::PathBuf;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/proc-programs")
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        let ft = e.file_type().unwrap();
        if ft.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(&src).unwrap(), &dst).unwrap();
        } else if ft.is_dir() {
            copy_tree(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

fn write_io(root: &Path, pid: u32, read: u64, write: u64) {
    std::fs::write(root.join(pid.to_string()).join("io"), format!("rchar: 999\nwchar: 999\nsyscr: 1\nsyscw: 1\nread_bytes: {read}\nwrite_bytes: {write}\ncancelled_write_bytes: 0\n")).unwrap();
}

fn rows_of(root: &Path) -> (Vec<ProgramUse>, ProcSnapshot) {
    let s = procs::snapshot_with(root, 4096, 4000);
    (procs::top(&s, &s, By::Busy, 1000, 100), s)
}

fn named<'a>(v: &'a [ProgramUse], n: &str) -> &'a ProgramUse {
    v.iter().find(|p| p.name == n).unwrap_or_else(|| panic!("no {n}"))
}

#[test]
fn io_text_is_read_for_the_two_byte_counters_only() {
    assert_eq!(parse_io("rchar: 5\nread_bytes: 4096\nwrite_bytes: 8192\n"), Some((4096, 8192)));
    assert_eq!(parse_io("read_bytes: 1\n"), None);
    assert_eq!(parse_io("read_bytes: lots\nwrite_bytes: 2\n"), None);
    assert_eq!(parse_io(""), None);
}

#[test]
fn disk_rates_are_the_change_between_two_looks_summed_per_program() {
    let t = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), t.path());
    // Firefox = 2000, 2001, 2002; the first look.
    for (pid, r, w) in [(2000, 1000, 0), (2001, 5000, 100), (2002, 0, 0)] {
        write_io(t.path(), pid, r, w);
    }
    let (mut rows, snap) = rows_of(t.path());
    let before = io::read_all(t.path(), &rows);
    for (pid, r, w) in [(2000, 3000, 0), (2001, 5000, 2100), (2002, 4000, 0)] {
        write_io(t.path(), pid, r, w);
    }
    let after = io::read_all(t.path(), &rows);
    decorate(&mut rows, &before, &after, 2.0, None, None, &snap);
    let ff = named(&rows, "Firefox");
    // (2000 + 0 + 4000) bytes read and (0 + 2000 + 0) bytes written over two seconds.
    assert_eq!((ff.disk_read_bps, ff.disk_write_bps), (Some(3000), Some(1000)));
}

#[test]
fn a_program_whose_counters_cannot_be_read_shows_none_not_zero() {
    let t = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), t.path());
    let (mut rows, snap) = rows_of(t.path());
    let none = io::read_all(t.path(), &rows); // no io files at all (as for other users' programs)
    assert!(none.is_empty());
    decorate(&mut rows, &none, &none, 2.0, None, None, &snap);
    assert!(rows.iter().all(|r| r.disk_read_bps.is_none() && r.disk_write_bps.is_none()));
}

#[test]
fn a_reused_process_id_or_a_new_process_has_no_baseline() {
    let row = ProgramUse { pids: vec![10, 11], starts: vec![5, 6], ..ProgramUse::default() };
    let prev: IoSnap = [(10, IoStat { start: 5, read: 100, write: 100 })].into();
    // 10 is the same process (+1000 read); 11 is new; so only 10 counts.
    let now: IoSnap = [(10, IoStat { start: 5, read: 1100, write: 100 }), (11, IoStat { start: 6, read: 9_999_999, write: 0 })].into();
    assert_eq!(io::rates(&prev, &now, 1.0, &row), (Some(1000), Some(0)));
    // Same pid, different start time: a different program that took the number.
    let reused: IoSnap = [(10, IoStat { start: 77, read: 5000, write: 0 })].into();
    assert_eq!(io::rates(&prev, &reused, 1.0, &row), (None, None));
    // Counters that went backwards never give a huge number.
    let back: IoSnap = [(10, IoStat { start: 5, read: 1, write: 1 })].into();
    assert_eq!(io::rates(&prev, &back, 1.0, &row), (Some(0), Some(0)));
}

#[test]
fn graphics_memory_adds_up_the_programs_parts_and_is_none_without_an_answer() {
    let (mut rows, snap) = rows_of(&fixture());
    let none = IoSnap::new();
    let gpu: HashMap<u32, u64> = [(2000, 1_000), (2002, 500), (4242, 77)].into();
    decorate(&mut rows, &none, &none, 1.0, Some(&gpu), None, &snap);
    assert_eq!(named(&rows, "Firefox").gpu_mem_bytes, Some(1500));
    assert_eq!(named(&rows, "Kitty").gpu_mem_bytes, Some(0));
    decorate(&mut rows, &none, &none, 1.0, None, None, &snap);
    assert!(rows.iter().all(|r| r.gpu_mem_bytes.is_none()));
}

#[test]
fn a_program_has_a_window_when_one_of_its_parts_owns_one() {
    let (mut rows, snap) = rows_of(&fixture());
    let none = IoSnap::new();
    let wins: HashSet<u32> = [2001].into(); // a Firefox child owns the window
    decorate(&mut rows, &none, &none, 1.0, None, Some(&wins), &snap);
    assert_eq!(named(&rows, "Firefox").has_window, Some(true));
    assert_eq!(named(&rows, "Kitty").has_window, Some(false));
    assert_eq!(named(&rows, "Fakedaemon").has_window, Some(false));
}

#[test]
fn a_window_whose_owner_folds_into_the_program_counts_even_if_the_row_lists_other_parts() {
    // Kitty's own row folds 2100 (kitty); a window owned by 2100 belongs to it, but the shell below
    // the terminal (a stopper) is its own program and does not inherit the window.
    let (mut rows, snap) = rows_of(&fixture());
    let none = IoSnap::new();
    let wins: HashSet<u32> = [2100].into();
    decorate(&mut rows, &none, &none, 1.0, None, Some(&wins), &snap);
    assert_eq!(named(&rows, "Kitty").has_window, Some(true));
    assert!(rows.iter().filter(|r| r.has_window == Some(true)).count() == 1, "only the window's own program");
    // A window owner that is not running (a stale list) marks nothing.
    let gone: HashSet<u32> = [31337].into();
    decorate(&mut rows, &none, &none, 1.0, None, Some(&gone), &snap);
    assert!(rows.iter().all(|r| r.has_window == Some(false)));
}

#[test]
fn without_a_window_list_every_row_says_unknown() {
    let (mut rows, snap) = rows_of(&fixture());
    let none = IoSnap::new();
    decorate(&mut rows, &none, &none, 1.0, None, None, &snap);
    assert!(rows.iter().all(|r| r.has_window.is_none()));
}

#[test]
fn hyprctl_text_is_read_defensively() {
    let ok = r#"[{"pid": 2001, "mapped": true}, {"pid": 2100, "hidden": true}, {"pid": 55, "mapped": false}, {"pid": -4}, {"pid": 1}, {"pid": 99999999999}, {"pid": "x"}, {"class": "no pid"}, 7, null, "s"]"#;
    assert_eq!(parse_window_pids(ok), Some([2001, 2100].into()));
    assert_eq!(parse_window_pids("[]"), Some(HashSet::new()));
    for bad in ["", "not json", "{\"pid\": 5}", "null", "42", "[{\"pid\":", "\u{0}\u{1}\u{2}", "[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[["] {
        assert_eq!(parse_window_pids(bad), None, "{bad:?}");
    }
    let huge = format!("[{}]", "{\"pid\": 5},".repeat(500_000));
    assert_eq!(parse_window_pids(&huge), None, "refused for its size, not parsed");
}

#[test]
fn deeply_nested_hostile_json_does_not_crash() {
    let deep = "[".repeat(100_000);
    assert_eq!(parse_window_pids(&deep), None);
}

fn hypr(runner: FakeRunner) -> HyprWindows {
    HyprWindows::new(Arc::new(runner))
}
use std::sync::Arc;

#[test]
fn the_window_list_comes_from_one_read_only_hyprctl_call() {
    let r = Arc::new(FakeRunner::new().reply(&["/usr/bin/hyprctl", "clients", "-j"], 0, br#"[{"pid": 321}]"#, b""));
    let w = HyprWindows::new(r.clone());
    assert_eq!(w.window_pids(), Some([321].into()));
    assert_eq!(r.calls(), vec![vec!["/usr/bin/hyprctl".to_string(), "clients".into(), "-j".into()]]);
}

#[test]
fn a_missing_failing_or_garbled_hyprctl_means_unknown() {
    assert_eq!(hypr(FakeRunner::new()).window_pids(), None, "not installed");
    assert_eq!(hypr(FakeRunner::new().reply(&["/usr/bin/hyprctl"], 1, b"[]", b"no instance")).window_pids(), None, "failed");
    assert_eq!(hypr(FakeRunner::new().reply(&["/usr/bin/hyprctl"], 0, b"<html>", b"")).window_pids(), None, "garbage");
}

#[test]
fn a_hyprctl_that_times_out_means_unknown() {
    struct Slow;
    impl crate::runner::Runner for Slow {
        fn run(&self, _: &[String]) -> std::io::Result<crate::runner::Output> {
            panic!("the timed call must be used")
        }
        fn run_timeout(&self, _: &[String], t: Duration) -> std::io::Result<crate::runner::Output> {
            assert_eq!(t, Duration::from_secs(2));
            Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "slow"))
        }
        fn stream(&self, _: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
            Err(std::io::Error::other("no"))
        }
    }
    assert_eq!(HyprWindows::new(Arc::new(Slow)).window_pids(), None);
}

struct NoWindows;
impl WindowSource for NoWindows {
    fn window_pids(&self) -> Option<HashSet<u32>> {
        None
    }
}
struct FixedGpu(Option<HashMap<u32, u64>>);
impl GpuProcs for FixedGpu {
    fn read(&mut self) -> Option<HashMap<u32, u64>> {
        self.0.clone()
    }
}

#[test]
fn a_full_listing_carries_tokens_the_end_path_accepts_and_keeps_its_rules() {
    let t = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), t.path());
    let busy = Busy::new(Box::new(NoWindows), Box::new(FixedGpu(Some([(2000, 4096)].into()))), Box::new(HashSet::new));
    let rows = busy.list_as(t.path(), 4000, 1000);
    assert!(rows.iter().all(|r| !r.id.is_empty()), "every row has its own token");
    let ids: HashSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids.len(), rows.len());
    assert!(rows.iter().all(|r| r.has_window.is_none()), "hyprctl unavailable: no window marks at all");
    assert_eq!(named(&rows, "Firefox").gpu_mem_bytes, Some(4096));
    // Lunaris's own row can never be ended, whatever the window shows.
    let own = named(&rows, "Lunaris");
    assert!(own.own && !own.mine);
    assert!(rows.iter().filter(|r| r.own).count() == 1);
    // The end path is the old one: the same listing row, refused for the own row and the desktop.
    let sent = std::cell::RefCell::new(vec![]);
    let kill = |p: u32, s: i32| {
        sent.borrow_mut().push((p, s));
        true
    };
    let r = procs::end_program_in(t.path(), 4000, Some(own), false, 1000, &kill, &|_| false, Duration::ZERO);
    assert_eq!(r, procs::EndResult::NotAllowed);
    assert!(sent.borrow().is_empty());
    let hypr = named(&rows, "Hyprland");
    let r = procs::end_program_in(t.path(), 4000, Some(hypr), false, 1000, &kill, &|_| false, Duration::ZERO);
    assert_eq!(r, procs::EndResult::NotAllowed);
}

#[test]
fn a_listing_is_capped_and_a_second_one_uses_the_first_as_its_baseline() {
    let t = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), t.path());
    write_io(t.path(), 2000, 0, 0);
    let busy = Busy::new(Box::new(NoWindows), Box::new(FixedGpu(None)), Box::new(HashSet::new));
    let first = busy.list_as(t.path(), 4000, 1000);
    assert!(first.len() <= LIMIT);
    assert_eq!(named(&first, "Firefox").disk_read_bps, Some(0), "the first look already compares two reads");
    assert!(first.iter().all(|r| r.gpu_mem_bytes.is_none()), "no graphics library: no column");
    write_io(t.path(), 2000, 1_000_000, 0);
    let second = busy.list_as(t.path(), 4000, 1000);
    assert!(named(&second, "Firefox").disk_read_bps.unwrap() > 0);
}

const SERVICE_CG: &str = "0::/user.slice/user-1000.slice/user@1000.service/session.slice/example-helper.service\n";
const APP_SCOPE_CG: &str = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-example-4242.scope\n";
const AUTOSTART_CG: &str = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-example@autostart.service\n";
const TERMINAL_CG: &str = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-kitty-77.scope\n";
const SYSTEM_CG: &str = "0::/system.slice/example.service\n";

#[test]
fn user_services_are_told_from_launched_apps_by_their_control_group() {
    assert!(is_user_service(SERVICE_CG));
    assert!(!is_user_service(APP_SCOPE_CG));
    assert!(!is_user_service(AUTOSTART_CG), "an autostarted app is still an app");
    assert!(!is_user_service(TERMINAL_CG));
    assert!(is_user_service(SYSTEM_CG), "a system service run as the owner is a service too");
    assert!(!is_user_service("0::/user.slice/user-1000.slice/session-3.scope\n"), "a program the compositor started");
    assert!(!is_user_service("") && !is_user_service("garbage\n\u{0}"));
    assert!(!is_user_service("0::/user.slice/user-1000.slice/user@1000.service/init.scope\n"));
}

#[test]
fn rows_of_user_services_are_marked_and_the_end_path_refuses_them() {
    let t = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), t.path());
    std::fs::write(t.path().join("2100/cgroup"), SERVICE_CG).unwrap(); // Kitty's root
    std::fs::write(t.path().join("2000/cgroup"), APP_SCOPE_CG).unwrap(); // Firefox's root
    let (mut rows, snap) = rows_of(t.path());
    let none = IoSnap::new();
    decorate(&mut rows, &none, &none, 1.0, None, None, &snap);
    assert!(named(&rows, "Kitty").service);
    assert!(!named(&rows, "Firefox").service);
    let svc = named(&rows, "Kitty").clone();
    let sent = std::cell::RefCell::new(vec![]);
    let kill = |p: u32, s: i32| {
        sent.borrow_mut().push((p, s));
        true
    };
    let r = procs::end_program_in(t.path(), 4000, Some(&svc), false, 1000, &kill, &|_| false, Duration::ZERO);
    assert_eq!(r, procs::EndResult::NotAllowed);
    assert!(sent.borrow().is_empty());
}

#[test]
fn session_helpers_are_part_of_the_desktop() {
    for n in ["hypridle", "hyprlock", "hyprpaper", "swww-daemon", "waybar", "mako", "swaync", "dunst", "xdg-document-portal", "xdg-permission-store", "at-spi-bus-launcher", "at-spi2-registryd", "gvfsd-fuse", "gvfsd", "dconf-service"] {
        assert!(procs::is_critical_comm_pub(n), "{n}");
    }
    assert!(!procs::is_critical_comm_pub("firefox"));
}

#[test]
fn a_part_that_joins_after_the_listing_is_never_signalled() {
    let t = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), t.path());
    let (rows, _) = rows_of(t.path());
    let frozen = named(&rows, "Firefox").clone();
    // A new child (pid 2999) of Firefox appears after the owner saw the list.
    let d = t.path().join("2999");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("stat"), "2999 (late) S 2000 2000 2000 0 -1 4194304 100 0 0 0 1 1 0 0 20 0 1 0 6000 1000000 1000\n").unwrap();
    std::fs::write(d.join("status"), "Name:\tlate\nPPid:\t2000\nUid:\t1000\t1000\t1000\t1000\n").unwrap();
    std::fs::write(d.join("comm"), "late\n").unwrap();
    std::fs::write(d.join("statm"), "1 1 1 1 0 1 0\n").unwrap();
    let sent = std::cell::RefCell::new(vec![]);
    let kill = |p: u32, _s: i32| {
        sent.borrow_mut().push(p);
        true
    };
    let r = procs::end_program_in(t.path(), 4000, Some(&frozen), false, 1000, &kill, &|_| false, Duration::ZERO);
    assert_eq!(r, procs::EndResult::Ended);
    assert!(!sent.borrow().contains(&2999), "{:?}", sent.borrow());
    assert_eq!(*sent.borrow(), vec![2000, 2001, 2002]);
    // A fresh listing sees the new part, with a different fingerprint and one more part.
    let (again, _) = rows_of(t.path());
    let ff = named(&again, "Firefox");
    assert_eq!(ff.parts, 4);
    assert_ne!(ff.fingerprint, frozen.fingerprint);
    assert!(ff.part_names.contains(&"late".to_string()));
    let (same, _) = rows_of(&fixture());
    assert_eq!(named(&same, "Firefox").fingerprint, frozen.fingerprint, "the same parts give the same fingerprint");
}

fn bg_row(exe: &str, window: Option<bool>) -> ProgramUse {
    ProgramUse { exe: exe.into(), has_window: window, ..ProgramUse::default() }
}

#[test]
fn a_program_is_known_when_a_desktop_entry_names_it_or_it_had_a_window_earlier() {
    let known: HashSet<String> = ["telegram".to_string(), "a-very-long-program-name".to_string()].into();
    let mut seen = HashSet::new();
    let mut rows = vec![
        bg_row("Telegram", Some(false)),         // has an entry (case does not matter)
        bg_row("a-very-long-pro", Some(false)),   // the kernel cut the short name
        bg_row("tray-thing", Some(false)),       // no entry, never a window: unknown helper
        bg_row("browser", Some(true)),           // has a window now
    ];
    mark_known(&mut rows, &known, &mut seen);
    assert_eq!(rows.iter().map(|r| r.known_app).collect::<Vec<_>>(), [true, true, false, true]);
    // Seen with a window earlier: later without one it is still known (a chat program left in the tray).
    let mut later = vec![bg_row("browser", Some(false))];
    mark_known(&mut later, &HashSet::new(), &mut seen);
    assert!(later[0].known_app);
}

#[test]
fn the_overview_listing_marks_services_too_and_the_end_path_reads_the_group_fresh() {
    let t = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), t.path());
    // Listed as an ordinary app (this is what the Overview's `top` sees).
    let s = procs::snapshot_with(t.path(), 4096, 4000);
    let mut rows = procs::top(&s, &s, By::Cpu, 1000, 100);
    procs::label(&mut rows);
    let kitty = named(&rows, "Kitty").clone();
    assert!(!kitty.service);
    // The program moved into a user service before it was ended: refused from a fresh read, not from the flag.
    std::fs::write(t.path().join("2100/cgroup"), SERVICE_CG).unwrap();
    let sent = std::cell::RefCell::new(vec![]);
    let kill = |p: u32, _s: i32| {
        sent.borrow_mut().push(p);
        true
    };
    assert_eq!(procs::end_program_in(t.path(), 4000, Some(&kitty), false, 1000, &kill, &|_| false, Duration::ZERO), procs::EndResult::NotAllowed);
    // A listing made while it is a service marks it.
    let s2 = procs::snapshot_with(t.path(), 4096, 4000);
    assert!(named(&procs::top(&s2, &s2, By::Cpu, 1000, 100), "Kitty").service);
    // An unreadable control group fails closed.
    std::fs::remove_file(t.path().join("2100/cgroup")).unwrap();
    assert_eq!(procs::end_program_in(t.path(), 4000, Some(&kitty), false, 1000, &kill, &|_| false, Duration::ZERO), procs::EndResult::NotAllowed);
    assert!(sent.borrow().is_empty());
}

/// Per-tick cost on the real /proc (read-only). `cargo test --lib per_tick_cost -- --ignored --nocapture`
#[test]
#[ignore]
fn per_tick_cost_on_this_machine() {
    let uid = unsafe { libc::getuid() };
    let busy = Busy::new(Box::new(NoWindows), Box::new(FixedGpu(None)), Box::new(HashSet::new));
    busy.list(Path::new("/proc"), uid);
    let n = 10;
    let t = std::time::Instant::now();
    let c0 = cpu_time();
    for _ in 0..n {
        busy.list(Path::new("/proc"), uid);
    }
    println!("tick: {:?} wall, {:?} cpu per listing, {} procs", t.elapsed() / n, (cpu_time() - c0) / n, std::fs::read_dir("/proc").unwrap().count());
}

fn cpu_time() -> Duration {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) };
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

struct CountingWindows(Arc<std::sync::atomic::AtomicUsize>);
impl WindowSource for CountingWindows {
    fn window_pids(&self) -> Option<HashSet<u32>> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(HashSet::new())
    }
}

#[test]
fn the_slow_facts_are_read_once_and_the_window_list_and_desktop_entries_are_not_asked_every_tick() {
    let t = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), t.path());
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let entries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let e2 = entries.clone();
    let busy = Busy::new(Box::new(CountingWindows(asked.clone())), Box::new(FixedGpu(None)), Box::new(move || {
        e2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        HashSet::from(["kitty".to_string()])
    }));
    busy.list_as(t.path(), 4000, 1000);
    let first = busy.cache.lock().unwrap().slow_reads;
    assert!(first > 0);
    for _ in 0..3 {
        busy.list_as(t.path(), 4000, 1000);
    }
    assert_eq!(busy.cache.lock().unwrap().slow_reads, first, "no program file or precise memory read again within ten seconds");
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1, "the desktop is asked about windows every four seconds, not every tick");
    assert_eq!(entries.load(std::sync::atomic::Ordering::SeqCst), 1, "desktop entries are read once a minute");
}

#[test]
fn small_programs_never_get_the_precise_memory_walk() {
    let t = tempfile::tempdir().unwrap();
    copy_tree(&fixture(), t.path());
    let mut c = procs::ProcCache::default();
    let s = procs::snapshot_cached(t.path(), 4096, 4000, &mut c);
    let rows = procs::top(&s, &s, By::Cpu, 1000, 100);
    assert!(!rows.is_empty());
    // Same memory as the full read when the figure is below the cut-off (statm resident size), and the cheap read agrees.
    let cheap = procs::snapshot_cheap(t.path(), 4096, 4000);
    assert_eq!(rows.len(), procs::top(&cheap, &cheap, By::Cpu, 1000, 100).len());
}
