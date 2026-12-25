use super::*;
use crate::health::Verdict;
use crate::history::METRICS;
use crate::sample::disks::Drive;
use crate::sample::gpu::{Gpu, GpuKind};
use crate::sample::{CpuView, MemView, Rates, Rates2};
use std::os::unix::fs::PermissionsExt;

const NOW: i64 = 1_796_774_400; // 2026-12-09 00:00 UTC

fn ctx() -> ScrubCtx {
    ScrubCtx::new(Path::new("/home/jdoe"), &["jdoe"], &["starlight"])
}

fn sample() -> Sample {
    Sample {
        t_ms: NOW * 1000,
        cpu: CpuView { load_pct: 10.0, per_thread: vec![], temp_c: Some(54.0), freq_mhz: None, watts: None, model: "Example CPU 9000".into() },
        gpus: vec![Gpu { name: "Example Card".into(), kind: GpuKind::Discrete, load_pct: Some(5.0), temp_c: Some(39.0), watts: None, clock_mhz: None, vram_used_mb: None, vram_total_mb: Some(24576), volts: None, power_limit_w: None, asleep: false, missing: None }],
        mem: MemView { total_kb: 32_000_000, used_kb: 12_000_000, swap_total_kb: 8_000_000, swap_used_kb: 1_000_000, stick_temps_c: vec![], pressure: None, pressure_level: crate::sample::pressure::Level::None, swap_kind: crate::sample::swap::SwapKind::None },
        drives: vec![Drive { mount: "/".into(), device: "nvme0n1".into(), fs: "ext4".into(), total_bytes: 1_000_000_000_000, used_bytes: 400_000_000_000, avail_bytes: 550_000_000_000, model: Some("Example SSD".into()), temp_c: Some(42.0), disk: None, disks: vec![] }],
        unmounted: vec![],
        io: Rates { read_bps: 0, write_bps: 0 },
        net: Rates2 { rx_bps: 0, tx_bps: 0 },
        batteries: vec![],
        locked: vec![],
        fans: vec![],
        volts: vec![],
        uptime_secs: 3 * 86_400 + 4 * 3600,
    }
}

fn drive(model: &str, reason: &str) -> DriveHealth {
    DriveHealth { id: "abc123hash".into(), model: model.into(), device: "nvme0n1".into(), kind: "NVMe".into(), verdict: Verdict::Healthy, reason: reason.into(), wear_pct: Some(3), temp_c: Some(42.0), ..Default::default() }
}

fn full_input() -> ReportInput {
    let week = WeekSummary { ready: true, hottest: Some(crate::history::summary::Hottest { metric: Metric::CpuTemp, value: 81.0, at_s: NOW - 86_400 }), busiest_hour: Some(crate::history::summary::Busiest { start_s: NOW - 3 * 86_400 + 9 * 3600, load: 64.0 }), free_change_pct: Some(-3.4), free_change_bytes: Some(-68_000_000_000), alerts: 4, hours_on: 96.4, days: 6.9, ..Default::default() };
    ReportInput {
        version: "0.1.0".into(),
        now_s: NOW,
        sample: Some(sample()),
        drives: vec![drive("Example SSD", "")],
        peaks: Peaks { cpu: Some(81.0), gpu: Some(70.0), drive: Some(55.0) },
        week: Some(week),
        boot: Some(BootFact { measured_ms: 18_400, slowest: Some(("example-sync.service".into(), 6_000)) }),
        log: Some(LogFact { repeated: Some(("kernel".into(), 120)), failed: vec!["example.service".into()] }),
        crashes: Some(vec![("example-app".into(), "SIGSEGV".into())]),
        updates: None,
    }
}

fn view_with(n: usize) -> crate::updates::View {
    let updates = (0..n).map(|i| crate::updates::Update { name: format!("pkg{i}"), old: "1-1".into(), new: "1-2".into(), kind: if i == 0 { crate::updates::Kind::Community } else { crate::updates::Kind::Repo } }).collect();
    crate::updates::View { checked_at: Some(NOW - 3600), updates, error: None, community_at: None, community_note: None, days_since: Some(12), last_update_s: Some(NOW - 12 * 86_400), command: "paru".into(), paru: true, helper: Some("paru".into()), shared_parts: 0, held: vec![], kinds: vec![] }
}

#[test]
fn failed_file_checks_are_in_the_report_also_after_the_owner_checked_the_drive() {
    use crate::health::fscount::{settle, FsCount, Remembered};
    let mut d = [DriveHealth { files: vec![FsCount { parts: vec![("0123456789".into(), 158)], checks: 158, members: 1, ..Default::default() }], ..drive("Example SSD", "no warnings, no errors, 3 % of its rated life used") }];
    settle(&mut d, &[("0123456789".to_string(), Remembered { base: 158, checked: true, seen: 158 })].into());
    let t = build(&ReportInput { drives: d.to_vec(), ..full_input() }, &ctx());
    assert!(t.contains("- Example SSD (NVMe): healthy, wear 3%, temperature 42 °C\n  the drive itself reports nothing wrong, 3 % of its rated life used\n  This drive's file system has found damaged data 158 times since its counter started."), "{t}");
    assert!(!t.contains("no errors"), "{t}");
    // Two file systems on it: the page says which by its folder, the report that leaves this PC does not.
    let on = |key: &str, mount: &str| FsCount { parts: vec![(key.into(), 7)], checks: 7, members: 1, mount: Some(mount.into()), ..Default::default() };
    let mut d = [DriveHealth { files: vec![on("0123456789", "/mnt/private-folder"), on("1234567890", "/")], ..drive("Example SSD", "no warnings, no errors") }];
    settle(&mut d, &Default::default());
    assert!(d[0].files[0].line.contains(" in /mnt/private-folder has found"), "{}", d[0].files[0].line);
    let t = build(&ReportInput { drives: d.to_vec(), ..full_input() }, &ctx());
    assert_eq!(t.matches("  This drive's file system has found damaged data 7 times since its counter started.\n").count(), 2, "{t}");
    assert!(!t.contains("private-folder"), "{t}");
}

#[test]
fn waiting_updates_are_a_section_of_the_report() {
    let said = |u: Option<crate::updates::View>| build(&ReportInput { updates: u, ..full_input() }, &ctx());
    let t = said(Some(view_with(3)));
    assert!(t.contains("WAITING UPDATES\n3 updates waiting (checked 2026-12-08).\n- pkg0 1-1 -> 1-2 (community package)\n- pkg1 1-1 -> 1-2\n- pkg2 1-1 -> 1-2\n"), "{t}");
    assert!(t.contains("Last system update: 2026-11-27 (12 days ago)."), "{t}");
    let many = said(Some(view_with(40)));
    assert!(many.contains("- pkg14 ") && !many.contains("- pkg15 ") && many.contains("- and 25 more"), "{many}");
    assert!(said(None).contains("Updates: not measured this session."));
    let none = said(Some(crate::updates::View { updates: vec![], last_update_s: None, days_since: None, ..view_with(0) }));
    assert!(none.contains("No updates are waiting (checked 2026-12-08).") && none.contains("Last system update: unknown."), "{none}");
    let failed = said(Some(crate::updates::View { checked_at: None, error: Some("error: offline".into()), ..view_with(0) }));
    assert!(failed.contains("Updates could not be checked: error: offline."), "{failed}");
    let old = said(Some(crate::updates::View { error: Some("error: offline".into()), ..view_with(1) }));
    assert!(old.contains("so this is the older list"), "{old}");
}

#[test]
fn a_full_report_has_every_section_in_plain_words() {
    let t = build(&full_input(), &ctx());
    for want in [
        "Lunaris health report",
        "Made with Lunaris 0.1.0 on 2026-12-09 (UTC). The PC had been on for 3 d 4 h.",
        "Processor: Example CPU 9000",
        "Graphics: Example Card (24.0 GB video memory)",
        "Memory: 30.5 GB in all",
        "Swap:",
        "- Example SSD (NVMe): healthy, wear 3%, temperature 42 °C",
        "Main drive space: 512 GB free of 931 GB",
        "Now: processor 54 °C; Example Card 39 °C; Example SSD 42 °C",
        "The week's peaks: processor 81 °C; graphics card 70 °C; hottest drive 55 °C",
        "Start-up took about 18 seconds. The slowest item was example-sync.service, about 6 seconds.",
        "Failed services today: example.service.",
        "Most repeated error today: from kernel, 120 times.",
        "Recent crashes: 1 program.",
        "- SIGSEGV in example-app",
        "Hottest moment: 81 °C on the processor, on 2026-12-08.",
        "Free space on the main drive: 63.3 GB less than at the start of the week.",
        "Alerts: 4.",
        "The PC was on for about 96 hours.",
    ] {
        assert!(t.contains(want), "missing {want:?} in\n{t}");
    }
}

#[test]
fn what_was_not_measured_this_session_is_said_so_not_guessed() {
    let mut i = full_input();
    i.boot = None;
    i.log = None;
    i.crashes = None;
    i.drives = vec![];
    i.week = None;
    i.sample = None;
    let t = build(&i, &ctx());
    assert!(t.contains("Start-up time: not measured this session."), "{t}");
    assert!(t.contains("Failed services: not measured this session.") && t.contains("Recent crashes: not measured this session."), "{t}");
    assert!(t.contains("Drive health was not read this session.") && t.contains("No history yet.") && t.contains("No reading yet."), "{t}");
    let young = ReportInput { week: Some(WeekSummary { ready: false, ready_in_hours: 5, ..Default::default() }), ..full_input() };
    assert!(build(&young, &ctx()).contains("about 5 more hours needed"));
}

#[test]
fn hostile_inputs_never_reach_the_text() {
    let mut i = full_input();
    i.drives = vec![drive("Example SSD S/N: SN123456789 at 192.168.1.9", "Serial: ZZ99AA, owner jdoe on starlight, mac aa:bb:cc:dd:ee:ff")];
    i.log = Some(LogFact { repeated: Some(("sshd from 10.1.2.3 for jdoe".into(), 7)), failed: vec!["backup@jdoe.service".into(), "sync-starlight.service".into()] });
    i.crashes = Some(vec![("/home/jdoe/Documents/tax-return/app".into(), "SIGSEGV".into()), ("/home/jdoe/Downloads/secret.AppImage".into(), "SIGABRT".into())]);
    i.sample.as_mut().unwrap().cpu.model = "CPU on starlight (fe80::1ff:fe23:4567:890a)".into();
    i.sample.as_mut().unwrap().gpus[0].name = "Card of jdoe".into();
    let t = build(&i, &ctx());
    for bad in ["jdoe", "starlight", "SN123456789", "ZZ99AA", "192.168", "10.1.2.3", "aa:bb", "fe80", "tax-return", "secret.AppImage", "/home/"] {
        assert!(!t.contains(bad), "{bad:?} left in\n{t}");
    }
    assert!(t.contains("user") && t.contains("this-pc"));
    assert!(t.contains("~/Documents/…") && t.contains("~/Downloads/…"), "{t}");
}

#[test]
fn the_drive_id_hash_and_device_names_are_not_in_the_report() {
    let t = build(&full_input(), &ctx());
    assert!(!t.contains("abc123hash") && !t.contains("nvme0n1"), "{t}");
}

#[test]
fn peaks_are_the_highest_of_the_highs() {
    let mut a = Point { t_s: 0, v: [None; METRICS] };
    a.v[Metric::CpuTemp.index()] = Some((50.0, 60.0));
    let mut b = a.clone();
    b.t_s = 600;
    b.v[Metric::CpuTemp.index()] = Some((55.0, 83.0));
    b.v[Metric::DriveTemp.index()] = Some((40.0, 44.0));
    assert_eq!(peaks(&[a, b]), Peaks { cpu: Some(83.0), gpu: None, drive: Some(44.0) });
    assert_eq!(peaks(&[]), Peaks::default());
}

#[test]
fn the_date_is_right_around_the_edges() {
    assert_eq!(date_text(0), "1970-01-01");
    assert_eq!(date_text(951_782_400), "2000-02-29");
    assert_eq!(date_text(NOW), "2026-12-09");
    assert_eq!(date_text(NOW - 1), "2026-12-08");
    assert_eq!(date_text(1_709_164_800), "2024-02-29");
}

// ---- the store ----

fn paths_in(d: &Path) -> Paths {
    Paths::under(d)
}

/// A dialog that answers with a fixed path (or a cancel) and counts how often it was shown.
struct FakeDialog {
    answer: Option<PathBuf>,
    shown: std::sync::atomic::AtomicUsize,
    asked_name: Mutex<String>,
}

impl FakeDialog {
    fn path(p: &Path) -> FakeDialog {
        FakeDialog { answer: Some(p.to_path_buf()), shown: Default::default(), asked_name: Mutex::new(String::new()) }
    }
    fn cancel() -> FakeDialog {
        FakeDialog { answer: None, shown: Default::default(), asked_name: Mutex::new(String::new()) }
    }
    fn times(&self) -> usize {
        self.shown.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl SaveDialog for FakeDialog {
    fn choose(&self, name: &str) -> Option<PathBuf> {
        self.shown.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *self.asked_name.lock().unwrap() = name.into();
        self.answer.clone()
    }
}

#[test]
fn a_cancelled_dialog_saves_nothing_and_keeps_the_token_good() {
    let d = tempfile::tempdir().unwrap();
    let paths = paths_in(d.path());
    let store = ReportStore::default();
    let p = store.keep("text".into(), NOW).unwrap();
    let cancel = FakeDialog::cancel();
    let r = store.save(&p.token, &cancel, &paths, &ctx(), NOW).unwrap();
    assert!(!r.saved);
    assert_eq!(r.note.as_deref(), Some("Nothing was saved."));
    assert_eq!(*cancel.asked_name.lock().unwrap(), "lunaris-health-report-2026-12-09.txt");
    assert!(!actionlog::log_path(&paths).exists(), "nothing logged for a cancel");
    // The preview is still good: the owner can try again.
    let out = d.path().join("r.txt");
    let r = store.save(&p.token, &FakeDialog::path(&out), &paths, &ctx(), NOW).unwrap();
    assert!(r.saved);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "text");
}

#[test]
fn a_bad_token_never_opens_the_dialog() {
    let d = tempfile::tempdir().unwrap();
    let store = ReportStore::default();
    let dlg = FakeDialog::path(&d.path().join("r.txt"));
    assert!(store.save("nope", &dlg, &paths_in(d.path()), &ctx(), NOW).is_err());
    let p = store.keep("a".into(), NOW).unwrap();
    assert!(store.save("nope", &dlg, &paths_in(d.path()), &ctx(), NOW).is_err());
    assert_eq!(dlg.times(), 0);
    assert!(!d.path().join("r.txt").exists());
    // A wrong guess did not use up the real token.
    assert!(store.save(&p.token, &dlg, &paths_in(d.path()), &ctx(), NOW).unwrap().saved);
}

#[test]
fn the_action_log_failing_after_the_write_is_still_a_success_with_a_note() {
    let d = tempfile::tempdir().unwrap();
    // The log's folder cannot be made: a plain file stands where the folder should be.
    let blocked = d.path().join("state");
    std::fs::write(&blocked, "x").unwrap();
    let paths = paths_in(&blocked);
    let out = d.path().join("r.txt");
    let store = ReportStore::default();
    let p = store.keep("t".into(), NOW).unwrap();
    let r = store.save(&p.token, &FakeDialog::path(&out), &paths, &ctx(), NOW).unwrap();
    assert!(r.saved);
    assert_eq!(r.note.as_deref(), Some("Saved. (The action log could not be updated.)"));
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "t");
}

#[test]
fn a_token_saves_the_kept_text_once_and_logs_it() {
    let d = tempfile::tempdir().unwrap();
    let paths = paths_in(d.path());
    let out = d.path().join("report.txt");
    let store = ReportStore::default();
    let p = store.keep("the exact text\n".into(), NOW).unwrap();
    assert_eq!(p.suggested_name, "lunaris-health-report-2026-12-09.txt");
    let saved = store.save(&p.token, &FakeDialog::path(&out), &paths, &ctx(), NOW).unwrap();
    assert_eq!(saved.bytes, 15);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "the exact text\n");
    assert_eq!(std::fs::metadata(&out).unwrap().permissions().mode() & 0o777, 0o600);
    let log = std::fs::read_to_string(actionlog::log_path(&paths)).unwrap();
    assert!(log.contains("\"action\":\"report\"") && log.contains("\"ok\":true"), "{log}");
    // Single use.
    assert!(store.save(&p.token, &FakeDialog::path(&out), &paths, &ctx(), NOW).unwrap_err().contains("expired"));
}

#[test]
fn a_wrong_old_or_replaced_token_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    let paths = paths_in(d.path());
    let out = d.path().join("r.txt");
    let store = ReportStore::default();
    let first = store.keep("one".into(), NOW).unwrap();
    assert!(store.save("not-the-token", &FakeDialog::path(&out), &paths, &ctx(), NOW).is_err());
    assert!(!out.exists());
    // A wrong guess changes nothing: the real token is still good.
    assert!(store.save(&first.token, &FakeDialog::path(&d.path().join("nope/x/r.txt")), &paths, &ctx(), NOW).is_err(), "bad folder: the write fails and the token is used up");
    assert!(store.save(&first.token, &FakeDialog::path(&out), &paths, &ctx(), NOW).unwrap_err().contains("expired"));
    let a = store.keep("a".into(), NOW).unwrap();
    let b = store.keep("b".into(), NOW).unwrap();
    assert!(store.save(&a.token, &FakeDialog::path(&out), &paths, &ctx(), NOW).is_err(), "a newer preview replaces the older");
    let b2 = store.keep("b".into(), NOW).unwrap();
    assert_ne!(b.token, b2.token);
    // Expired: age it by hand.
    store.slot().as_mut().unwrap().at = Instant::now().checked_sub(TOKEN_LIFE + Duration::from_secs(1)).unwrap();
    assert!(store.save(&b2.token, &FakeDialog::path(&out), &paths, &ctx(), NOW).unwrap_err().contains("expired"));
    assert!(!out.exists());
}

#[test]
fn a_huge_report_is_not_offered() {
    assert!(ReportStore::default().keep("x".repeat(MAX_BYTES + 1), NOW).is_err());
}

#[test]
fn the_path_in_the_log_and_the_answer_hides_the_home_folder() {
    let d = tempfile::tempdir().unwrap();
    let paths = paths_in(d.path());
    let ctx = ScrubCtx::new(d.path(), &[], &[]);
    let out = d.path().join("r.txt");
    let store = ReportStore::default();
    let p = store.keep("t".into(), NOW).unwrap();
    let saved = store.save(&p.token, &FakeDialog::path(&out), &paths, &ctx, NOW).unwrap();
    assert_eq!(saved.path, "~/r.txt");
    assert!(std::fs::read_to_string(actionlog::log_path(&paths)).unwrap().contains("~/r.txt"));
}

// ---- the write ----

#[test]
fn a_new_file_is_private_and_an_existing_plain_file_is_overwritten() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("r.txt");
    write_private(&f, "one").unwrap();
    assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
    write_private(&f, "two, shorter").unwrap();
    write_private(&f, "3").unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "3", "no leftovers of the longer text");
}

#[test]
fn a_symlink_is_never_followed_even_to_a_plain_file() {
    let d = tempfile::tempdir().unwrap();
    let real = d.path().join("real.txt");
    std::fs::write(&real, "precious").unwrap();
    let link = d.path().join("link.txt");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(write_private(&link, "overwritten").unwrap_err().contains("link"));
    assert_eq!(std::fs::read_to_string(&real).unwrap(), "precious");
    // A dangling link is not created through either.
    let dangling = d.path().join("dangling.txt");
    std::os::unix::fs::symlink(d.path().join("not-there.txt"), &dangling).unwrap();
    assert!(write_private(&dangling, "x").is_err());
    assert!(!d.path().join("not-there.txt").exists());
}

#[test]
fn folders_pipes_relative_paths_and_missing_folders_are_refused() {
    let d = tempfile::tempdir().unwrap();
    assert!(write_private(d.path(), "x").is_err(), "a folder");
    assert!(write_private(Path::new("report.txt"), "x").unwrap_err().contains("full file path"));
    assert!(write_private(Path::new("../report.txt"), "x").is_err());
    assert!(write_private(&d.path().join("no/such/dir/r.txt"), "x").unwrap_err().contains("does not exist"));
    assert!(write_private(Path::new("/"), "x").is_err());
    let fifo = d.path().join("pipe");
    let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    // SAFETY: a valid NUL-terminated path in a temp folder.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    assert!(write_private(&fifo, "x").is_err(), "a pipe");
    assert!(write_private(&d.path().join("new\nline.txt"), "x").is_err());
}

#[test]
fn a_file_with_a_second_name_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("a.txt");
    std::fs::write(&a, "keep").unwrap();
    std::fs::hard_link(&a, d.path().join("b.txt")).unwrap();
    assert!(write_private(&a, "x").unwrap_err().contains("more than one name"));
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "keep");
}

#[test]
fn a_failed_write_is_logged_as_failed() {
    let d = tempfile::tempdir().unwrap();
    let paths = paths_in(d.path());
    let store = ReportStore::default();
    let p = store.keep("t".into(), NOW).unwrap();
    let err = store.save(&p.token, &FakeDialog::path(&d.path().join("missing/dir/r.txt")), &paths, &ctx(), NOW).unwrap_err();
    assert!(err.contains("does not exist"));
    assert!(std::fs::read_to_string(actionlog::log_path(&paths)).unwrap().contains("\"ok\":false"));
}

#[test]
fn control_characters_in_names_never_make_lines_of_their_own() {
    let mut i = full_input();
    i.crashes = Some(vec![("/usr/bin/evil\nrm -rf ~\r\n".into(), "SIG\tSEGV".into())]);
    i.log = Some(LogFact { repeated: Some(("src\nINJECTED".into(), 3)), failed: vec!["a\nb.service".into()] });
    i.drives = vec![drive("Model\nX", "why\nnot")];
    i.sample.as_mut().unwrap().gpus[0].name = "Card\nZ".into();
    let t = build(&i, &ctx());
    for bad in ["\nrm -rf", "\nINJECTED", "\nb.service", "\nX", "\nnot", "\nZ", "SIG\t"] {
        assert!(!t.contains(bad), "{bad:?} made its own line in\n{t}");
    }
    assert!(t.contains("evil rm -rf"), "{t}");
}

#[test]
fn the_new_scrub_rules_reach_the_report() {
    let mut i = full_input();
    i.log = Some(LogFact { repeated: Some(("ID_SERIAL=ABCD1234 from https://u:pw@host.example/x".into(), 2)), failed: vec!["sys-subsystem-net-devices-enx001122334455.device".into()] });
    let t = build(&i, &ctx());
    for bad in ["ABCD1234", "u:pw", "001122334455"] {
        assert!(!t.contains(bad), "{bad} left in\n{t}");
    }
}

#[test]
fn the_report_never_says_no_updates_wait_when_a_kind_was_not_looked_at() {
    use crate::updates::{Kind, KindView, State};
    let said = |u: crate::updates::View| build(&ReportInput { updates: Some(u), ..full_input() }, &ctx());
    let kinds = vec![KindView { kind: Kind::Repo, at: Some(NOW - 3600), state: State::Fresh }, KindView { kind: Kind::Community, at: None, state: State::Never }, KindView { kind: Kind::Flatpak, at: None, state: State::Failed }];
    let text = said(crate::updates::View { kinds, ..view_with(0) });
    assert!(text.contains("No updates were found in what was checked"), "{text}");
    assert!(text.contains("Not checked: community packages, Flatpak apps."), "{text}");
    let parts = said(crate::updates::View { shared_parts: 2, ..view_with(0) });
    assert!(parts.contains("2 updates waiting") && parts.contains("Shared parts for apps: 2"), "{parts}");
}

#[test]
fn the_report_lists_what_answered_even_when_the_system_check_never_did() {
    use crate::updates::{Kind, KindView, State};
    let kinds = vec![KindView { kind: Kind::Repo, at: None, state: State::Failed }, KindView { kind: Kind::Flatpak, at: Some(NOW - 60), state: State::Fresh }];
    let v = crate::updates::View { checked_at: None, error: Some("the tool is not installed".into()), updates: vec![crate::updates::Update { name: "Paint".into(), old: String::new(), new: "2.0".into(), kind: Kind::Flatpak }], held: vec!["mesa".into()], kinds, ..view_with(0) };
    let text = build(&ReportInput { updates: Some(v), ..full_input() }, &ctx());
    for want in ["1 update waiting", "- Paint 2.0 (Flatpak app)", "System packages could not be checked: the tool is not installed.", "Held back in pacman's settings, so not checked: mesa."] {
        assert!(text.contains(want), "{want}: {text}");
    }
}
