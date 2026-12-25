use super::*;
use crate::runner::FakeRunner;
use super::facts::WithTimeout;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::{Duration, Instant};

const DAY: i64 = 1_796_860_800; // 2026-12-10 00:00 UTC
const WARNINGS: &[u8] = include_bytes!("../../tests/fixtures/journal/warnings.jsonl");
const COREDUMPS: &[u8] = include_bytes!("../../tests/fixtures/journal/coredumps.json");
const FAILED_SYSTEM: &[u8] = include_bytes!("../../tests/fixtures/journal/failed-system.json");
const FAILED_USER: &[u8] = include_bytes!("../../tests/fixtures/journal/failed-user.json");

fn off0(_: i64) -> i64 {
    0
}

fn put(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn two_bus_tree() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    put(r, "6-4/6-4:1.0/6-4-port2/over_current_count", "988\n");
    std::fs::create_dir_all(r.join("7-4/7-4:1.0/7-4-port2")).unwrap();
    symlink("../../../7-4/7-4:1.0/7-4-port2", r.join("6-4/6-4:1.0/6-4-port2/peer")).unwrap();
    put(r, "7-4/7-4:1.0/7-4-port2/over_current_count", "0\n");
    put(r, "6-4.1/product", "Example Webcam\n");
    put(r, "6-4.3/product", "Example USB-C Dock\n");
    d
}

fn env(usb: &Path, boot_s: i64) -> CheckEnv {
    CheckEnv { usb_root: usb.to_path_buf(), mountinfo: "/nonexistent".into(), block_root: "/nonexistent".into(), drives: Vec::new(), home: "/home/maren".into(), boot_s }
}

fn fake(journal: &[u8]) -> FakeRunner {
    FakeRunner::new()
        .reply(&["journalctl"], 0, journal, b"")
        .reply(&["coredumpctl"], 0, COREDUMPS, b"")
        .reply(&["systemctl", "--failed"], 0, FAILED_SYSTEM, b"")
        .reply(&["systemctl", "--user"], 0, FAILED_USER, b"")
}

fn ignore_list() -> Vec<String> {
    vec!["example-sync\u{1f}this message is on the ignore list".to_string()]
}

#[test]
fn the_fixture_check_sorts_into_piles() {
    let d = two_bus_tree();
    let runner = fake(WARNINGS);
    let now = DAY + 18 * 3600;
    let (view, findings) = check(&runner, &env(d.path(), DAY - 3600), Range::Today, &ignore_list(), now, &off0);
    let ids: Vec<(String, Pile)> = view.findings.iter().map(|f| (f.id.clone(), f.pile)).collect();
    assert_eq!(view.counts, Counts { attention: 0, look: 1, harmless: 5, unsure: 2 }, "{ids:?}");
    assert_eq!(view.ignored, 1);
    assert!(view.readable && !view.capped);
    assert_eq!(view.findings.len(), 8);
    assert_eq!(findings.len(), 8);
    // Sorted by pile, then newest first.
    let rank = |p: Pile| match p { Pile::Attention => 0, Pile::Look => 1, Pile::Harmless => 2, Pile::Unsure => 3 };
    assert!(view.findings.windows(2).all(|w| rank(w[0].pile) < rank(w[1].pile) || (w[0].pile == w[1].pile && w[0].last_us >= w[1].last_us)), "{ids:?}");
    // One finding for the whole firewall family, holding every group's key.
    let fw = view.findings.iter().find(|f| f.id == "firewall_block").expect("firewall finding");
    assert_eq!(fw.keys.len(), 2, "the IPv4 and the IPv6 group; the two MAC chains share one key");
    assert!(fw.keys.iter().all(|k| k.starts_with("kernel\u{1f}[UFW BLOCK]")));
    assert_eq!(fw.count, 8);
    assert_eq!(fw.pile, Pile::Harmless);
    assert!(fw.reason.is_some());
    assert_eq!(fw.by, "lunaris");
    let sched = view.findings.iter().find(|f| f.id == "sched_attrs").expect("sched finding");
    assert_eq!(sched.source, "several programs");
    assert_eq!(sched.count, 6);
    let unknown: Vec<&FindingView> = view.findings.iter().filter(|f| f.pile == Pile::Unsure).collect();
    assert_eq!(unknown.len(), 2);
    for u in &unknown {
        assert!(u.id.starts_with('u'), "{}", u.id);
        assert!(u.title_is_line && !u.title.starts_with("Not known"), "{}", u.title);
        assert_eq!(u.by, "none");
        assert!(u.reason.is_none());
    }
    // Only harmless findings carry a reason.
    assert!(view.findings.iter().all(|f| f.reason.is_some() == (f.pile == Pile::Harmless)));
    // The card of the USB finding reads the two-bus tree.
    let usb = view.findings.iter().find(|f| f.card.facts.iter().any(|l| l.contains("Example Webcam"))).expect("usb card with the occupant");
    assert_eq!(usb.pile, Pile::Look);
}

#[test]
fn the_view_serialises_with_plain_words() {
    let d = two_bus_tree();
    let (view, _) = check(&fake(WARNINGS), &env(d.path(), DAY - 3600), Range::Today, &ignore_list(), DAY + 18 * 3600, &off0);
    let j = serde_json::to_value(&view).unwrap();
    assert!(["attention", "look", "harmless", "unsure"].contains(&j["findings"][0]["pile"].as_str().unwrap()));
    assert!(j["counts"]["unsure"].is_number() && j["check_id"].is_number());
}

#[test]
fn a_check_never_waits_on_a_hung_tool() {
    let d = two_bus_tree();
    let slow = FakeRunner::new().hang(&["journalctl"]);
    let limited = WithTimeout { inner: &slow, limit: Duration::from_millis(100) };
    let start = Instant::now();
    let (view, findings) = check(&limited, &env(d.path(), DAY), Range::Today, &[], DAY + 3600, &off0);
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    assert_eq!(view.note.as_deref(), Some("The log could not be read just now."));
    assert!(view.findings.is_empty() && findings.is_empty());
}

#[test]
fn commands_run_only_for_the_families_that_need_them() {
    let d = two_bus_tree();
    let names = |r: &FakeRunner| r.calls().iter().map(|c| c[..c.len().min(2)].join(" ")).collect::<Vec<_>>();
    // A journal with only a firewall line: no program, service or drive family, so none of those commands run.
    let one = &WARNINGS[..WARNINGS.iter().position(|&b| b == b'\n').unwrap() + 1];
    let runner = fake(one);
    let _ = check(&runner, &env(d.path(), DAY - 3600), Range::Today, &[], DAY + 18 * 3600, &off0);
    assert_eq!(runner.calls().len(), 1, "{:?}", names(&runner));
    assert_eq!(runner.calls()[0][0], "journalctl");
}

/// Records the time limit each command was given, then answers like the fake.
struct Recorder {
    inner: FakeRunner,
    limits: std::sync::Mutex<Vec<(String, Duration)>>,
}

impl crate::runner::Runner for Recorder {
    fn run(&self, argv: &[String]) -> std::io::Result<crate::runner::Output> {
        self.inner.run(argv)
    }
    fn stream(&self, argv: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
        self.inner.stream(argv)
    }
    fn run_with(&self, argv: &[String], opts: &crate::runner::RunOpts) -> std::io::Result<crate::runner::Output> {
        self.limits.lock().unwrap().push((argv[0].clone(), opts.timeout));
        self.inner.run_with(argv, opts)
    }
}

#[test]
fn each_fact_command_gets_the_short_limit_and_the_journal_the_long_one() {
    let d = tempfile::tempdir().unwrap();
    // A service family (needs the crash and failed lists) alongside the journal read.
    let msg = "example-sync.service: Failed with result 'exit-code'.";
    let journal = format!("{{\"__CURSOR\":\"c1\",\"__REALTIME_TIMESTAMP\":\"{}\",\"PRIORITY\":\"4\",\"SYSLOG_IDENTIFIER\":\"systemd\",\"MESSAGE\":\"{msg}\"}}\n", (DAY + 100) * 1_000_000);
    let rec = Recorder { inner: fake(journal.as_bytes()), limits: Default::default() };
    let outer = WithTimeout { inner: &rec, limit: Duration::from_secs(20) };
    let (view, _) = check(&outer, &env(d.path(), DAY), Range::Today, &[], DAY + 200, &off0);
    let limits = rec.limits.lock().unwrap().clone();
    let of = |name: &str| limits.iter().filter(|(n, _)| n == name).map(|(_, t)| *t).collect::<Vec<_>>();
    assert_eq!(of("journalctl"), [Duration::from_secs(20)], "{view:?}");
    assert!(!of("coredumpctl").is_empty(), "the service family must have asked for the lists: {view:?}");
    {
        assert_eq!(of("coredumpctl"), [Duration::from_secs(5)]);
        assert_eq!(of("systemctl"), [Duration::from_secs(5), Duration::from_secs(5)]);
    }
    assert!(of("coredumpctl").iter().chain(of("systemctl").iter()).all(|t| *t <= Duration::from_secs(5)), "{limits:?}");
}

fn line(t_s: i64, msg: &str) -> String {
    format!("{{\"__CURSOR\":\"c{t_s}\",\"__REALTIME_TIMESTAMP\":\"{}\",\"PRIORITY\":\"4\",\"SYSLOG_IDENTIFIER\":\"kernel\",\"_TRANSPORT\":\"kernel\",\"MESSAGE\":\"{msg}\"}}\n", t_s * 1_000_000)
}

#[test]
fn boot_time_and_journal_times_share_one_base() {
    let boot = DAY + 3600;
    let d = tempfile::tempdir().unwrap();
    let msg = "ACPI Error: example method failed";
    // The same message early in this boot and again hours later: it is lifted to "worth a look".
    let late = format!("{}{}", line(boot + 5, msg), line(boot + 6 * 3600, msg));
    let (v, _) = check(&fake(late.as_bytes()), &env(d.path(), boot), Range::Today, &[], boot + 6 * 3600 + 30, &off0);
    assert_eq!(v.findings.len(), 1);
    assert_eq!(v.findings[0].pile, Pile::Look);
    // Late lines of an EARLIER boot do not count as "after start-up" of this one.
    let earlier = format!("{}{}", line(boot - 7200, msg), line(boot + 5, msg));
    let (v, _) = check(&fake(earlier.as_bytes()), &env(d.path(), boot), Range::Today, &[], boot + 6 * 3600, &off0);
    assert_eq!(v.findings[0].pile, Pile::Harmless, "{:?}", v.findings[0].card.timing);
    // An unknown boot time never lowers it.
    let (v, _) = check(&fake(earlier.as_bytes()), &env(d.path(), 0), Range::Today, &[], boot + 6 * 3600, &off0);
    assert_eq!(v.findings[0].pile, Pile::Look);
}

#[test]
fn an_unreadable_journal_says_so_and_finds_nothing() {
    let d = two_bus_tree();
    let r = FakeRunner::new().reply(&["journalctl"], 1, b"", b"Hint: You are currently not seeing messages from other users and the system.");
    let (v, f) = check(&r, &env(d.path(), DAY), Range::Today, &[], DAY + 10, &off0);
    assert!(!v.readable && v.findings.is_empty() && f.is_empty());
}

#[test]
fn the_store_serves_only_the_latest_check() {
    let s = CheckStore::default();
    let a = s.begin().expect("first");
    assert!(s.begin().is_none(), "a second check while one runs");
    let finding = |id: &str| Finding { id: id.into(), family: None, groups: Vec::new(), verdict: None };
    s.keep(a, vec![finding("u0"), finding("firewall_block")]);
    s.end();
    let got = s.findings(a, &["firewall_block".into(), "nope".into(), "u0".into()]).unwrap();
    assert_eq!(got.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["firewall_block", "u0"], "unknown ids are skipped");
    let b = s.begin().expect("after end");
    assert!(b > a);
    s.keep(b, vec![finding("u0")]);
    s.end();
    assert!(s.findings(a, &["u0".into()]).is_none(), "an old check's id");
    assert!(s.findings(b, &["u0".into()]).is_some());
    assert!(s.findings(99, &[]).is_none());
}

// ---- Kernel reports fold into one finding each; unknown rows show the message itself ----

const REPORTS: &[u8] = include_bytes!("../../tests/fixtures/journal/kernel-reports.jsonl");

fn report_check() -> CheckView {
    let d = tempfile::tempdir().unwrap();
    check(&fake(REPORTS), &env(d.path(), DAY), Range::Today, &[], DAY + 16 * 3600 + 1800, &off0).0
}

#[test]
fn an_out_of_memory_report_and_a_warning_trace_are_one_finding_each() {
    let view = report_check();
    let ids: Vec<(&str, Pile, &str)> = view.findings.iter().map(|f| (f.id.as_str(), f.pile, f.title.as_str())).collect();
    // One out-of-memory finding: it ran out of memory once, however long the report was.
    let oom: Vec<&FindingView> = view.findings.iter().filter(|f| f.id == "oom").collect();
    assert_eq!(oom.len(), 1, "{ids:?}");
    assert_eq!(oom[0].count, 1, "the dump lines and the repeat lines of the same report do not count: {ids:?}");
    assert!(oom[0].card.facts.iter().any(|l| l.contains("more lines")), "{:?}", oom[0].card.facts);
    assert!(oom[0].last_cursor.starts_with('k'), "Show in the log opens the report");
    // One kernel-warning finding that names the driver in plain words.
    let w: Vec<&FindingView> = view.findings.iter().filter(|f| f.id == "kernel_warning").collect();
    assert_eq!(w.len(), 1, "{ids:?}");
    assert_eq!(w[0].count, 1);
    assert_eq!(w[0].title, "The system's core reported an internal warning");
    let facts = w[0].card.facts.join("\n");
    assert!(facts.contains("nvidia-drm") && facts.contains("graphics driver") && facts.contains("__nv_drm_handle_flip_event"), "{facts}");
    assert_eq!(w[0].pile, Pile::Look);
    // A line that matches another family keeps it, even inside the burst.
    assert!(view.findings.iter().any(|f| f.id == "usb_overcurrent"), "{ids:?}");
    // Not sure: only the genuinely unknown lines, each titled with the message itself.
    let unsure: Vec<&FindingView> = view.findings.iter().filter(|f| f.pile == Pile::Unsure).collect();
    let titles: Vec<&str> = unsure.iter().map(|f| f.title.as_str()).collect();
    assert_eq!(unsure.len(), 4, "{titles:#?}");
    assert!(titles.contains(&"example_mod: frobnicator 3 lost its way"), "{titles:#?}");
    assert!(titles.contains(&"ucsi_acpi USBC000:00: unknown error 256"), "{titles:#?}");
    assert!(titles.contains(&"QVariant::load: unknown user type with name effects)."), "{titles:#?}");
    let theme = unsure.iter().find(|f| f.source == "example-app").expect("the theme line");
    assert!(theme.title.starts_with("Could not load the theme definition file") && theme.title.ends_with('…'), "{}", theme.title);
    assert!(theme.title.chars().count() <= 91, "{}", theme.title);
    for f in &unsure {
        assert!(f.title_is_line, "{}", f.title);
        assert!(!f.title.starts_with("Not known"), "{}", f.title);
        assert_eq!(f.card.title, f.title, "the card is titled with the message too");
        assert!(f.card.what.starts_with("Lunaris does not recognise this message"));
    }
    let mut distinct = titles.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), titles.len(), "{titles:#?}");
    // Nothing of either report is a row of its own, and there are no loose pieces.
    for body in ["Call Trace", "Hardware name", "Mem-Info", "lowmem_reserve", "Tainted", "RSP:", "<TASK>", "kthread", "cut here", "end trace", "pages RAM", "[ pid ]", "oom-kill"] {
        assert!(!titles.iter().any(|t| t.contains(body)), "{body} became a row: {titles:#?}");
    }
    assert!(!view.findings.iter().any(|f| f.id == super::fold::PIECES), "{ids:?}");
    assert_eq!(view.counts, Counts { attention: 0, look: 3, harmless: 0, unsure: 4 }, "{ids:?}");
    assert!(view.findings.iter().all(|f| f.title_is_line == (f.pile == Pile::Unsure)));
}

#[test]
fn identical_looking_unknown_rows_show_once_with_the_summed_count() {
    let view = report_check();
    let theme: Vec<&FindingView> = view.findings.iter().filter(|f| f.source == "example-app").collect();
    assert_eq!(theme.len(), 1, "two groups, one title: one row");
    assert_eq!(theme[0].count, 2);
    assert_eq!(theme[0].keys.len(), 2, "both groups stay on the row (for remembered answers)");
}

#[test]
fn trace_pieces_without_their_start_are_one_entry() {
    let d = tempfile::tempdir().unwrap();
    let mut j = String::new();
    // Newest first, as journalctl -r gives them; far apart from any header.
    for (t, m) in [(DAY + 7200, " kthread+0xfd/0x130"), (DAY + 7100, " </TASK>"), (DAY + 7000, "Call Trace:"), (DAY + 3700, " ? __pfx_kthread+0x10/0x10"), (DAY + 3600, "Hardware name: ACME Example Board/EX-1, BIOS 0000 01/01/2025")] {
        j.push_str(&line(t, m));
    }
    let (view, _) = check(&fake(j.as_bytes()), &env(d.path(), DAY), Range::Today, &[], DAY + 9000, &off0);
    assert_eq!(view.findings.len(), 1, "{:?}", view.findings.iter().map(|f| &f.title).collect::<Vec<_>>());
    let p = &view.findings[0];
    assert_eq!(p.id, super::fold::PIECES);
    assert_eq!(p.pile, Pile::Unsure);
    assert_eq!(p.count, 5);
    assert_eq!(p.title, "Pieces of a kernel report");
    assert!(!p.title_is_line);
    assert_eq!(p.card.title, "Pieces of a kernel report");
    assert_eq!(view.counts.unsure, 1);
}

#[test]
fn an_ignored_warning_takes_its_trace_with_it() {
    let d = tempfile::tempdir().unwrap();
    let header = "kernel\u{1f}".to_string() + &crate::logs::normalize_for("kernel", "WARNING: nvidia-drm/nvidia-drm-crtc.h:123 at __nv_drm_handle_flip_event+0x1a2/0x1f0 [nvidia_drm], CPU#3: kworker/u64:7/1234");
    let (view, _) = check(&fake(REPORTS), &env(d.path(), DAY), Range::Today, &[header], DAY + 16 * 3600 + 1800, &off0);
    assert!(!view.findings.iter().any(|f| f.id == "kernel_warning" || f.id == super::fold::PIECES), "{:?}", view.findings.iter().map(|f| &f.title).collect::<Vec<_>>());
    assert_eq!(view.counts.unsure, 4);
}

#[test]
fn a_folded_finding_asked_about_keeps_the_caps_and_the_scrubber() {
    let d = tempfile::tempdir().unwrap();
    let now = DAY + 16 * 3600 + 1800;
    let (_, findings) = check(&fake(REPORTS), &env(d.path(), DAY), Range::Today, &[], now, &off0);
    let checks = CheckStore::default();
    let id = checks.begin().unwrap();
    checks.keep(id, findings);
    checks.end();
    let asks = crate::ask::AskStore::default();
    let ctx = crate::report::scrub::ScrubCtx::new(Path::new("/home/maren"), &["maren"], &["lumen-desk"]);
    for fid in ["kernel_warning", "oom"] {
        let p = crate::commands_v7::preview_with(&checks, &asks, id, &[fid.to_string()], ctx.clone(), now, &off0, Some("Example Linux".into()), None).unwrap();
        assert!(p.parts.len() <= crate::ask::MAX_GROUPS, "{fid}: {}", p.parts.len());
        assert!(p.text.chars().count() <= crate::ask::MAX_CHARS, "{fid}");
        assert!(p.text.contains("Hardware name: ACME Example Board/EX-1"), "{fid}: the board model passes:\n{}", p.text);
        assert!(p.text.contains("Comm: "), "{fid}");
    }
}

// ---- Review fixes ----

fn lines_check(lines: &[(i64, &str)], ignored: &[String], now: i64) -> CheckView {
    let d = tempfile::tempdir().unwrap();
    // Newest first, as journalctl -r gives them; times in microseconds after DAY.
    let mut sorted: Vec<&(i64, &str)> = lines.iter().collect();
    sorted.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    let j: String = sorted
        .iter()
        .map(|(t, m)| format!("{{\"__CURSOR\":\"c{t}\",\"__REALTIME_TIMESTAMP\":\"{}\",\"PRIORITY\":\"4\",\"SYSLOG_IDENTIFIER\":\"kernel\",\"_TRANSPORT\":\"kernel\",\"MESSAGE\":{}}}\n", DAY * 1_000_000 + t, serde_json::to_string(m).unwrap()))
        .collect();
    check(&fake(j.as_bytes()), &env(d.path(), DAY - 3600), Range::Today, ignored, now, &off0).0
}

const BTRFS_WARN: &str = "WARNING: CPU: 3 PID: 1234 at fs/btrfs/transaction.c:2012 btrfs_commit_transaction+0x1a/0x50 [btrfs]";
const GPU_WARN: &str = "WARNING: nvidia-drm/nvidia-drm-crtc.h:123 at __nv_drm_handle_flip_event+0x1a2/0x1f0 [nvidia_drm], CPU#3: kworker/u64:7/1234";

fn titles(v: &CheckView) -> Vec<(String, Pile, String)> {
    v.findings.iter().map(|f| (f.id.clone(), f.pile, f.title.clone())).collect()
}

#[test]
fn a_data_loss_line_inside_a_trace_stays_its_own_finding_and_a_warn_message_its_own_row() {
    let v = lines_check(
        &[
            (0, "------------[ cut here ]------------"),
            (100, "BTRFS: Transaction aborted (error -5)"),
            (200, BTRFS_WARN),
            (300, "Call Trace:"),
            (400, "EXT4-fs error (device sda1): ext4_find_entry:1455: inode #2: comm example-app: reading directory lblock 0"),
            (500, " kthread+0xfd/0x130"),
            (600, "---[ end trace 0000000000000000 ]---"),
        ],
        &[],
        DAY + 600,
    );
    let t = titles(&v);
    let fs = v.findings.iter().find(|f| f.id == "fs_error").expect("the EXT4 line keeps its family");
    assert_eq!(fs.pile, Pile::Attention, "{t:?}");
    assert!(v.findings.iter().any(|f| f.pile == Pile::Unsure && f.title == "BTRFS: Transaction aborted (error -5)"), "{t:?}");
    assert_eq!(v.findings.iter().find(|f| f.id == "kernel_warning").map(|f| f.count), Some(1), "{t:?}");
    assert_eq!(v.findings.len(), 3, "{t:?}");
}

#[test]
fn a_warning_from_storage_code_never_settles_harmless_but_a_graphics_one_may() {
    // Each came once, over an hour before the check.
    let now = DAY + 3 * 3600;
    let fs = lines_check(&[(0, BTRFS_WARN), (100, "Call Trace:")], &[], now);
    let w = fs.findings.iter().find(|f| f.id == "kernel_warning").unwrap();
    assert_eq!(w.pile, Pile::Look);
    assert!(!w.card.can_ignore);
    assert!(w.card.facts.iter().any(|l| l.contains("btrfs")) && w.card.facts.iter().any(|l| l.contains("stores files")), "{:?}", w.card.facts);
    let gpu = lines_check(&[(0, GPU_WARN), (100, "Call Trace:")], &[], now);
    let w = gpu.findings.iter().find(|f| f.id == "kernel_warning").unwrap();
    assert_eq!(w.pile, Pile::Harmless);
    assert!(w.card.can_ignore);
}

#[test]
fn two_interleaved_reports_make_no_rows_of_their_bodies() {
    let v = lines_check(
        &[
            (0, "------------[ cut here ]------------"),
            (100, GPU_WARN),
            (200, "Call Trace:"),
            (300, "------------[ cut here ]------------"),
            (400, "WARNING: CPU: 0 PID: 42 at net/wireless/sme.c:1012 cfg80211_roamed+0x2b1/0x2d0 [cfg80211]"),
            (500, " kthread+0xfd/0x130"),
            (600, "---[ end trace 0000000000000000 ]---"),
            (700, " ret_from_fork+0x1c3/0x1f0"),
            (800, "---[ end trace 0000000000000000 ]---"),
        ],
        &[],
        DAY + 900,
    );
    let t = titles(&v);
    assert_eq!(v.findings.len(), 2, "{t:?}");
    let w = v.findings.iter().find(|f| f.id == "kernel_warning").unwrap();
    assert_eq!(w.count, 2, "two different warnings: two first lines, two keys");
    assert_eq!(w.keys.len(), 2);
    assert!(v.findings.iter().any(|f| f.id == super::fold::PIECES), "the tail after both ends is loose: {t:?}");
}

#[test]
fn ignoring_a_warning_counts_its_body_and_keeps_an_unrelated_line() {
    let header = "kernel\u{1f}".to_string() + &crate::logs::normalize_for("kernel", GPU_WARN);
    let lines = [(0, "------------[ cut here ]------------"), (100, GPU_WARN), (200, "Call Trace:"), (300, "example_mod: frobnicator 3 lost its way"), (400, " kthread+0xfd/0x130"), (500, "---[ end trace 0000000000000000 ]---")];
    let v = lines_check(&lines, &[header], DAY + 600);
    let t = titles(&v);
    assert_eq!(v.findings.len(), 1, "{t:?}");
    assert_eq!(v.findings[0].title, "example_mod: frobnicator 3 lost its way");
    assert_eq!(v.ignored, 5, "the first line and its four body lines are in the ignored total");
}

#[test]
fn two_warnings_in_one_function_at_different_lines_have_different_keys() {
    let a = "WARNING: CPU: 3 PID: 1 at drivers/example/x.c:100 x_func+0x1/0x2";
    let b = "WARNING: CPU: 3 PID: 1 at drivers/example/x.c:200 x_func+0x1/0x2";
    let v = lines_check(&[(0, a), (10_000_000, b)], &[], DAY + 60);
    let w = v.findings.iter().find(|f| f.id == "kernel_warning").unwrap();
    assert_eq!(w.keys.len(), 2, "{:?}", w.keys);
    let ignore_a = vec![format!("kernel\u{1f}{}", crate::logs::normalize_for("kernel", a))];
    let v = lines_check(&[(0, a), (10_000_000, b)], &ignore_a, DAY + 60);
    assert_eq!(v.findings.iter().find(|f| f.id == "kernel_warning").map(|f| f.count), Some(1), "ignoring one never hides the other");
}

#[test]
fn a_hung_task_is_worth_a_look_and_names_storage() {
    let v = lines_check(&[(0, "INFO: task example-app:4242 blocked for more than 122 seconds."), (100, "task:example-app     state:D stack:0     pid:4242  tgid:4242  ppid:1      flags:0x00004002"), (200, "Call Trace:")], &[], DAY + 3 * 3600);
    assert_eq!(v.findings.len(), 1, "{:?}", titles(&v));
    let h = &v.findings[0];
    assert_eq!((h.id.as_str(), h.pile, h.count), ("hung_task", Pile::Look, 1));
    assert!(h.card.what.contains("drive") || h.card.impact.contains("drive"), "{}", h.card.what);
}

#[test]
fn two_services_of_one_kind_that_failed_once_each_did_not_fail_twice() {
    let told = |units: [&str; 2]| {
        let lines: Vec<(i64, String)> = units.iter().enumerate().flat_map(|(i, u)| {
            let at = i as i64 * 60_000_000;
            [(at, format!("{u}: Main process exited, code=exited, status=1/FAILURE")), (at + 1, format!("{u}: Failed with result 'exit-code'.")), (at + 2, format!("Failed to start {u} - Example backup."))]
        }).collect();
        let data: String = lines.iter().map(|(t, m)| format!("{}\n", serde_json::json!({"__CURSOR": format!("c{t}"), "__REALTIME_TIMESTAMP": (DAY * 1_000_000 + t).to_string(), "PRIORITY": "4", "SYSLOG_IDENTIFIER": "systemd", "_TRANSPORT": "journal", "MESSAGE": m}))).collect();
        let r = FakeRunner::new().reply(&["journalctl"], 0, data.as_bytes(), b"").reply(&["coredumpctl"], 0, b"[]", b"").reply(&["systemctl"], 0, b"[]", b"");
        let (v, _) = super::check(&r, &env(Path::new("/nonexistent"), DAY - 3600), Range::ThisBoot, &[], DAY + 7200, &off0);
        let f = v.findings.iter().find(|f| f.id == "service_failed").unwrap();
        (f.pile, f.card.facts.iter().any(|l| l.contains("failed 2 times")))
    };
    assert_eq!(told(["backup@1.service", "backup@2.service"]), (Pile::Look, false));
    assert_eq!(told(["backup@1.service", "backup@1.service"]), (Pile::Attention, true));
}

#[test]
fn a_row_tells_the_gravest_of_its_lines() {
    let line = |t: i64, p: u8, m: &str| format!("{}\n", serde_json::json!({"__CURSOR": format!("c{t}"), "__REALTIME_TIMESTAMP": (DAY * 1_000_000 + t).to_string(), "PRIORITY": p.to_string(), "SYSLOG_IDENTIFIER": "example-app", "MESSAGE": m}));
    let data = [line(9, 4, "the example went well enough"), line(5, 4, "the example is odd 2"), line(4, 2, "the example is odd 1")].concat();
    let r = FakeRunner::new().reply(&["journalctl"], 0, data.as_bytes(), b"").reply(&["coredumpctl"], 0, b"[]", b"").reply(&["systemctl"], 0, b"[]", b"");
    let (v, _) = check(&r, &env(Path::new("/nonexistent"), DAY - 3600), Range::ThisBoot, &[], DAY + 7200, &off0);
    let mut told: Vec<(u64, u8)> = v.findings.iter().map(|f| (f.count, f.priority)).collect();
    told.sort_unstable();
    assert_eq!(told, [(1, 4), (2, 2)]);
}

// ---- a damaged file that was replaced since ----

const REPLACED: &str = " Another file is at that place now. If the old one was moved, or an old snapshot holds it, that copy is still damaged.";

/// A made-up mounted subvolume (a temp folder) with two files, on a made-up encrypted drive that stays in the computer.
struct Mounted {
    dir: tempfile::TempDir,
    mounts: String,
}

impl Mounted {
    fn new() -> Mounted {
        let dir = tempfile::tempdir().unwrap();
        for d in ["top/srv", "block/dm-0/dm", "block/dm-0/slaves/nvme0n1p2", "block/nvme0n1/nvme0n1p2"] {
            std::fs::create_dir_all(dir.path().join(d)).unwrap();
        }
        std::fs::write(dir.path().join("block/dm-0/dm/name"), "example-root\n").unwrap();
        for f in ["srv/a.bin", "srv/b.bin"] {
            std::fs::write(dir.path().join("top").join(f), "x").unwrap();
        }
        let mounts = format!("36 1 0:30 /@ {} rw - btrfs /dev/mapper/example-root rw,subvolid=256,subvol=/@\n", dir.path().join("top").display());
        Mounted { dir, mounts }
    }

    fn inode(&self, path: &str) -> u64 {
        std::os::unix::fs::MetadataExt::ino(&std::fs::symlink_metadata(self.dir.path().join("top").join(path)).unwrap())
    }

    /// For how many files the card says that another one is there now, from scrub lines (root, inode, path) at DAY. The
    /// finding needs attention whatever it says.
    fn told(&self, files: &[(u64, u64, &str)], range: Range, boot_s: i64) -> usize {
        std::fs::write(self.dir.path().join("mountinfo"), &self.mounts).unwrap();
        let j: String = files.iter().enumerate().map(|(i, (root, inode, path))| {
            let m = format!("BTRFS warning (device dm-0): scrub: checksum error at logical 4096 on dev /dev/mapper/example-root, physical 654321 root {root} inode {inode} offset 0 length 4096 links 1 (path: {path})");
            format!("{}\n", serde_json::json!({"__CURSOR": format!("c{i}"), "__REALTIME_TIMESTAMP": (DAY * 1_000_000 - i as i64).to_string(), "PRIORITY": "4", "SYSLOG_IDENTIFIER": "kernel", "_TRANSPORT": "kernel", "MESSAGE": m}))
        }).collect();
        let env = CheckEnv { usb_root: "/nonexistent".into(), mountinfo: self.dir.path().join("mountinfo"), block_root: self.dir.path().join("block"), drives: Vec::new(), home: "/home/maren".into(), boot_s };
        let (v, _) = check(&fake(j.as_bytes()), &env, range, &[], DAY + 7200, &off0);
        assert_eq!(v.findings.iter().map(|f| (f.id.as_str(), f.pile)).collect::<Vec<_>>(), [("fs_error", Pile::Attention)]);
        v.findings[0].card.facts.iter().filter(|l| l.contains(REPLACED)).count()
    }

    fn now(&self, files: &[(u64, u64, &str)]) -> usize {
        self.told(files, Range::ThisBoot, DAY - 3600)
    }
}

#[test]
fn a_damaged_file_that_was_replaced_since_says_so_and_still_needs_attention() {
    let m = Mounted::new();
    let (a, b) = (m.inode("srv/a.bin"), m.inode("srv/b.bin"));
    let was = a + b;
    assert_eq!(m.now(&[(1318, was, "srv/a.bin"), (256, was, "srv/a.bin")]), 1);
    // The same file is still there, or only a snapshot had it.
    assert_eq!(m.now(&[(1318, a, "srv/a.bin"), (256, a, "srv/a.bin")]), 0);
    assert_eq!(m.now(&[(1318, was, "srv/a.bin")]), 0);
    // Two files: each says it for itself.
    assert_eq!(m.now(&[(256, was, "srv/a.bin"), (256, b, "srv/b.bin")]), 1);
    // A file with two names, of which one still leads to it.
    assert_eq!(m.now(&[(256, b, "srv/a.bin"), (256, b, "srv/b.bin")]), 0);
}

#[test]
fn a_place_that_cannot_be_looked_at_says_nothing() {
    let mut m = Mounted::new();
    let was = m.inode("srv/a.bin") + 1000;
    symlink(m.dir.path().join("top/srv"), m.dir.path().join("top/link")).unwrap();
    symlink("a.bin", m.dir.path().join("top/srv/a-link")).unwrap();
    assert_eq!(m.now(&[(256, was, "srv/a.bin")]), 1);
    // Gone, a folder, through a link, a link, up and out.
    for path in ["srv/gone.bin", "srv", "link/a.bin", "srv/a-link", "srv/../srv/a.bin", "/srv/a.bin", "srv/a.bin/x"] {
        assert_eq!(m.now(&[(256, was, path)]), 0, "{path}");
    }
    // Something else is mounted over it, or over a folder above it.
    let alone = m.mounts.clone();
    for over in [m.dir.path().join("top"), m.dir.path().to_path_buf()] {
        m.mounts = format!("{alone}40 36 0:41 / {} rw - tmpfs tmpfs rw\n", over.display());
        assert_eq!(m.now(&[(256, was, "srv/a.bin")]), 0, "{}", over.display());
    }
    // Another file system on the way: `/proc` is one.
    m.mounts = "36 1 0:30 /@ / rw - btrfs /dev/mapper/example-root rw,subvolid=256,subvol=/@\n".into();
    assert_eq!(m.now(&[(256, was, "proc/version")]), 0);
}

#[test]
fn a_replaced_file_is_only_told_of_this_start_up_and_of_a_drive_that_stays() {
    let m = Mounted::new();
    let file = [(256, m.inode("srv/a.bin") + 1000, "srv/a.bin")];
    assert_eq!((m.told(&file, Range::Today, DAY - 60), m.told(&file, Range::ThisBoot, 0)), (1, 1));
    // The name `dm-0` can have been another drive's before this start-up.
    for (range, boot_s) in [(Range::PreviousBoot, DAY - 60), (Range::Today, DAY + 300), (Range::Today, 0)] {
        assert_eq!(m.told(&file, range, boot_s), 0, "{range:?} {boot_s}");
    }
    // On a USB drive it can be another one since: names are given again.
    let block = m.dir.path().join("block");
    std::fs::remove_dir_all(block.join("nvme0n1")).unwrap();
    let real = m.dir.path().join("devices/usb6/6-1/nvme0n1");
    std::fs::create_dir_all(real.join("nvme0n1p2")).unwrap();
    symlink(&real, block.join("nvme0n1")).unwrap();
    assert_eq!(m.now(&file), 0);
}

#[test]
fn a_busy_firewall_is_one_row_that_says_how_many_and_shows_no_address() {
    let mut lines: Vec<(i64, String)> = (0..1234).map(|i| (i * 1000, format!("[UFW BLOCK] IN=eno1 OUT= MAC=01:00:5e:00:00:fb:02:11:22:33:44:55:08:00 SRC=192.168.1.{} DST=224.0.0.251 LEN=72 PROTO=UDP", i % 200))).collect();
    lines.push((9_000_000, "filter_IN_public_REJECT: IN=eno1 OUT= MAC= SRC=192.168.1.20 DST=192.168.1.5 PROTO=TCP".into()));
    lines.push((9_100_000, "[UFW AUDIT] IN=eno1 OUT= MAC= SRC=192.168.1.20 DST=192.168.1.5 PROTO=TCP".into()));
    lines.push((9_200_000, "[UFW ALLOW] IN=eno1 OUT= MAC= SRC=192.168.1.20 DST=192.168.1.5 PROTO=TCP".into()));
    let lines: Vec<(i64, &str)> = lines.iter().map(|(t, m)| (*t, m.as_str())).collect();
    let v = lines_check(&lines, &[], DAY + 60);
    let fw = v.findings.iter().find(|f| f.id == "firewall_block").unwrap();
    assert_eq!((fw.title.as_str(), fw.card.title.as_str(), fw.count), ("The firewall blocked 1,235 connection attempts", "The firewall blocked 1,235 connection attempts", 1235));
    assert_eq!((fw.pile, fw.reason.as_deref()), (Pile::Harmless, Some("That is its job.")));
    // No address on the row or its card; "Show in the log" still opens the lines.
    assert!(fw.sample.is_empty() && fw.card.samples.is_empty());
    let said = serde_json::to_string(&fw.card).unwrap();
    assert!(!said.contains("192.168.") && !said.contains("SRC="), "{said}");
    assert!(fw.card.facts.iter().any(|l| l.contains("Show in the log")), "{:?}", fw.card.facts);
    // ufw notes three a minute and no more, so the number is what the log holds, not all there was.
    assert!(fw.card.facts.iter().any(|l| l.starts_with("There may have been more")), "{:?}", fw.card.facts);
    assert!(!fw.last_cursor.is_empty());
    // What it only wrote down, or let through, is not counted as blocked.
    assert_eq!(v.findings.iter().find(|f| f.id == "firewall_noted").map(|f| f.count), Some(1));
    assert_eq!(v.counts.unsure, 1);
    // What this computer itself was kept from is another matter, with a row of its own.
    let out = lines_check(&[(0, "[UFW BLOCK] IN=eno1 OUT= MAC= SRC=192.168.1.20 DST=192.168.1.5 PROTO=TCP"), (1000, "[UFW BLOCK] IN= OUT=eno1 SRC=192.168.1.5 DST=192.0.2.7 PROTO=TCP SPT=40000 DPT=443")], &[], DAY + 60);
    assert_eq!(out.findings.iter().map(|f| (f.id.as_str(), f.pile, f.count)).collect::<Vec<_>>(), [("firewall_out", Pile::Look, 1), ("firewall_block", Pile::Harmless, 1)]);
    let said = serde_json::to_string(&out.findings).unwrap();
    assert!(!said.contains("192.0.2.7") && !said.contains("SRC=192"), "no address there either: {said}");
    let one = lines_check(&[(0, "[UFW BLOCK] IN=eno1 OUT= MAC= SRC=192.168.1.20 DST=192.168.1.5 PROTO=TCP")], &[], DAY + 60);
    assert_eq!(one.findings[0].title, "The firewall blocked 1 connection attempt");
}

#[test]
fn what_belongs_to_a_finding_is_said_in_words_that_fit_it() {
    let gpu = lines_check(&[(0, "amdgpu 0000:03:00.0: amdgpu: [gfxhub] page fault (src_id:0 ring:24 vmid:4 pasid:32778)"), (100, "amdgpu 0000:03:00.0: amdgpu:   in page starting at address 0x0000800100200000 from client 0x1b (UTCL2)")], &[], DAY + 3 * 3600);
    assert_eq!(gpu.findings.len(), 1, "{:?}", titles(&gpu));
    let facts = &gpu.findings[0].card.facts;
    assert!(facts.iter().any(|l| l.contains("1 more line ") && !l.contains("chain of function calls")), "{facts:?}");
    let w = lines_check(&[(0, GPU_WARN), (100, "Call Trace:"), (200, " kthread+0xfd/0x130")], &[], DAY + 3 * 3600);
    assert!(w.findings[0].card.facts.iter().any(|l| l.contains("2 more lines (such as the list of programs")), "{:?}", w.findings[0].card.facts);
}
