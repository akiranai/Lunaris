use super::*;
use crate::runner::{FakeRunner, Runner};
use hide::Hidden;
use std::path::Path;
use std::sync::Arc;

const NOW: i64 = 1_800_000_000;

fn look(id: &str, text: &str, page: &str) -> Look {
    Look { id: id.into(), text: text.into(), page: page.into() }
}

fn nothing(cfg: &Config) -> Sources<'_> {
    Sources { sample: None, config: cfg, verdicts: vec![], apps: None, app_seen: Default::default(), history: None, snapshots: None, seen: None, cleanable: None, autostart_on: false, exe: None, home: "/home/me".into(), format: None, start_line: None, pressure_days: 0, swap_top: vec![], fans: None, alert_alarm: false, looks: vec![], updates: None, after: None, game: None }
}

fn full_drive(mount: &str, used: u64) -> crate::sample::disks::Drive {
    crate::sample::disks::Drive { mount: mount.into(), device: "d".into(), fs: "ext4".into(), total_bytes: 100, used_bytes: used, avail_bytes: 100 - used, model: None, temp_c: None, disk: None, disks: vec![] }
}

fn kinds(c: &[Card]) -> Vec<&'static str> {
    c.iter().map(|c| c.kind).collect()
}

#[test]
fn with_every_cache_empty_there_are_no_cards_and_no_command_is_run() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::default();
    let runner = Arc::new(FakeRunner::new());
    let reader = crate::health::Reader::new(runner.clone() as Arc<dyn Runner>, std::time::Duration::from_secs(1), "s".into());
    let (history, _) = History::open(dir.path(), NOW);
    let apps = AppsCache::default();
    let seen = Seen::default();
    let src = Sources { verdicts: reader.latest(), apps: Some(&apps), history: Some(&history), seen: Some(&seen), autostart_on: true, ..nothing(&cfg) };
    let g = gather(src, NOW);
    assert!(g.drives.is_none() && g.inventory.is_none() && g.history.is_none() && g.log.is_none() && g.boot.is_none() && g.failed_owner.is_none() && g.autostart.is_none() && g.snapshots.is_none() && g.verdicts.is_none() && g.cleanable.is_none());
    assert!(cards(&g.facts(), &Hidden::default(), NOW).is_empty());
    assert!(runner.calls().is_empty(), "gathering ran {:?}", runner.calls());
}

#[test]
fn cards_come_in_the_tables_order_and_hidden_kinds_are_left_out() {
    let d = [full_drive("/", 90)];
    let f = Facts { drives: Some(&d), cleanable: Some(6_000_000_000), ..Default::default() };
    let mut h = Hidden::default();
    assert_eq!(kinds(&cards(&f, &h, NOW)), vec!["drive_full", "cleanable"]);
    h.hide("cleanable", false, NOW, 1).unwrap();
    assert_eq!(kinds(&cards(&f, &h, NOW + 1)), vec!["drive_full"]);
    // 30 days later it is back.
    assert_eq!(kinds(&cards(&f, &h, NOW + hide::NOT_NOW_S)), vec!["drive_full", "cleanable"]);
}

#[test]
fn safety_cards_come_back_a_day_later_and_at_once_when_they_get_worse() {
    let mild = [full_drive("/", 90)];
    let bad = [full_drive("/", 95)];
    let mut h = Hidden::default();
    h.hide("drive_full", false, NOW, 1).unwrap();
    let at = |d: &[crate::sample::disks::Drive], now| kinds(&cards(&Facts { drives: Some(d), ..Default::default() }, &h, now));
    assert!(at(&mild, NOW + 3600).is_empty());
    assert_eq!(at(&bad, NOW + 3600), vec!["drive_full"], "95 % full is worse than 90 %");
    assert_eq!(at(&mild, NOW + 86_400), vec!["drive_full"]);
    // An alert that rises from notice to alarm shows again.
    let looks = [look("alert:CpuHot:cpu", "Processor is running hot (88 °C)", "overview")];
    let mut h = Hidden::default();
    h.hide("look_alert", false, NOW, 1).unwrap();
    let alarm = |a| kinds(&cards(&Facts { looks: &looks, alert_alarm: a, ..Default::default() }, &h, NOW + 5));
    assert!(alarm(false).is_empty());
    assert_eq!(alarm(true), vec!["look_alert"]);
    // A drive verdict that gets worse (watch to replace).
    let watch = [crate::health::DriveHealth { id: "a".into(), verdict: crate::health::Verdict::Watch, ..Default::default() }];
    let replace = [crate::health::DriveHealth { id: "a".into(), verdict: crate::health::Verdict::Replace, ..Default::default() }];
    let mut h = Hidden::default();
    h.hide("drive_verdict", false, NOW, 1).unwrap();
    let v = |d: &[crate::health::DriveHealth]| kinds(&cards(&Facts { verdicts: Some(d), ..Default::default() }, &h, NOW + 5));
    assert!(v(&watch).is_empty());
    assert_eq!(v(&replace), vec!["drive_verdict"]);
}

#[test]
fn older_looks_become_cards_and_do_not_repeat_what_a_visible_rule_already_says() {
    let looks = [look("alert:DiskFull:/", "Main drive is 91% full", "overview"), look("alert:DiskFull:/mnt/other", "Drive 'other' is 92% full", "overview"), look("drive:abc", "Example Disk: Replace", "drives"), look("drive:zzz", "Other Disk: Watch", "drives"), look("crash:1", "example crashed", "problems"), look("leftovers", "About 1.4 GB of leftovers", "cleanup"), look("odd:1", "Something else", "overview")];
    let none = cards(&Facts { looks: &looks, ..Default::default() }, &Hidden::default(), NOW);
    assert_eq!(kinds(&none), vec!["look_alert", "look_alert", "look_drive", "look_drive", "look_crash", "look_leftovers", "look_other"]);
    // A rule that names a drive and a verdict that names a drive drop just those items' lines.
    let d = [full_drive("/", 91)];
    let bad = [crate::health::DriveHealth { id: "abc".into(), model: "Example Disk".into(), verdict: crate::health::Verdict::Replace, ..Default::default() }];
    let f = Facts { looks: &looks, drives: Some(&d), verdicts: Some(&bad), cleanable: Some(6_000_000_000), ..Default::default() };
    let c = cards(&f, &Hidden::default(), NOW);
    let texts: Vec<&str> = c.iter().filter(|c| c.kind.starts_with("look_")).map(|c| c.text.as_str()).collect();
    assert_eq!(texts, vec!["Drive 'other' is 92% full", "Other Disk: Watch", "example crashed", "Something else"]);
    assert!(kinds(&c).contains(&"cleanable") && !kinds(&c).contains(&"look_leftovers"), "never the card and the look for the same thing");
}

#[test]
fn the_card_for_failed_file_checks_speaks_for_its_drives_look() {
    use crate::health::{fscount, DriveHealth, Verdict};
    let mut v = vec![DriveHealth { id: "abc".into(), verdict: Verdict::Healthy, files: vec![fscount::FsCount { parts: vec![("0123456789".into(), 7)], checks: 7, members: 1, ..Default::default() }], ..Default::default() }];
    fscount::settle(&mut v, &Default::default());
    let looks = [look("drive:abc", "Example Disk: keep an eye on it", "drives")];
    let c = cards(&Facts { looks: &looks, verdicts: Some(&v), ..Default::default() }, &Hidden::default(), NOW);
    assert_eq!(kinds(&c), vec!["file_errors"]);
}

#[test]
fn hiding_a_covering_card_never_makes_the_item_behind_it_vanish() {
    let looks = [look("alert:DiskFull:/", "Main drive is 91% full", "overview"), look("drive:abc", "Example Disk: Replace", "drives"), look("leftovers", "About 1.4 GB of leftovers", "cleanup")];
    let d = [full_drive("/", 91)];
    let bad = [crate::health::DriveHealth { id: "abc".into(), verdict: crate::health::Verdict::Replace, ..Default::default() }];
    let f = Facts { looks: &looks, drives: Some(&d), verdicts: Some(&bad), cleanable: Some(6_000_000_000), ..Default::default() };
    let mut h = Hidden::default();
    for k in ["drive_full", "drive_verdict", "cleanable"] {
        h.hide(k, false, NOW, 2).unwrap();
    }
    assert_eq!(kinds(&cards(&f, &h, NOW + 1)), vec!["look_alert", "look_drive", "look_leftovers"]);
}

#[test]
fn what_the_pages_saw_is_remembered_combined_and_goes_stale_after_an_hour() {
    let seen = Seen::default();
    let cfg = Config::default();
    let summary = crate::logs::Summary {
        crashes: vec![],
        failed: vec![
            crate::logs::FailedUnit { name: "example-sync.service".into(), scope: "user".into(), description: String::new(), past: None },
            crate::logs::FailedUnit { name: "example-other.service".into(), scope: "user".into(), description: String::new(), past: None },
        ],
        crashes_known: true,
        failed_unread: vec![], past_cut: false,
        groups: vec![],
        ignored: 0,
        truncated: false, since_us: None, left_out: None,
        readable: true,
        note: None,
    };
    let get = |now| gather(Sources { seen: Some(&seen), ..nothing(&cfg) }, now);
    // Only the day's summary counts.
    seen.note_logs(crate::logs::Range::LastHour, &summary, NOW);
    assert!(get(NOW).log.is_none());
    seen.note_logs(crate::logs::Range::Today, &summary, NOW);
    // Failed services are only "the owner's" once the Startup page says which are on.
    assert!(get(NOW).failed_owner.is_none());
    seen.inner.lock().unwrap().enabled_units = Stamped::new(vec!["example-sync.service".into(), "example-quiet.service".into()], NOW);
    let g = get(NOW + 3600);
    assert_eq!(g.failed_owner, Some(vec!["example-sync.service".to_string()]));
    assert_eq!(g.log.unwrap().failed.len(), 2);
    // An hour and a second later: treated as missing.
    let g = get(NOW + 3601);
    assert!(g.log.is_none() && g.failed_owner.is_none());
}

#[test]
fn an_old_boot_time_is_not_used() {
    let seen = Seen::default();
    let cfg = Config::default();
    seen.inner.lock().unwrap().boot = Stamped::new(BootFact { measured_ms: 40_000, slowest: None }, NOW);
    let boot = |now| gather(Sources { seen: Some(&seen), ..nothing(&cfg) }, now).boot;
    assert!(boot(NOW + 3600).is_some());
    assert!(boot(NOW + 3601).is_none());
    assert!(boot(NOW - 1).is_none(), "a note from the future is not trusted");
}

#[test]
fn the_autostart_card_needs_the_file_a_desktop_that_does_not_honour_it_and_a_fresh_reading() {
    let seen = Seen::default();
    let cfg = Config::default();
    seen.inner.lock().unwrap().honoured = Stamped::new(false, NOW);
    let fact = |on, exe: Option<&str>, fmt, now| gather(Sources { seen: Some(&seen), autostart_on: on, exe: exe.map(Into::into), format: fmt, ..nothing(&cfg) }, now).autostart;
    let line = fact(true, Some("/opt/example/lunaris"), Some(AutoFormat::Conf), NOW).unwrap().line;
    assert_eq!(line.as_deref(), Some("exec-once = /opt/example/lunaris --hidden"));
    // The format is not known: the sentence only, no line.
    assert_eq!(fact(true, Some("/opt/example/lunaris"), None, NOW).unwrap().line, None);
    assert!(fact(false, Some("/opt/example/lunaris"), Some(AutoFormat::Conf), NOW).is_none());
    assert!(fact(true, Some("/opt/example/lunaris"), Some(AutoFormat::Conf), NOW + 3601).is_none());
    seen.inner.lock().unwrap().honoured = Stamped::new(true, NOW);
    assert!(fact(true, Some("/opt/example/lunaris"), Some(AutoFormat::Conf), NOW).is_none());
    seen.inner.lock().unwrap().honoured = None;
    assert!(fact(true, Some("/opt/example/lunaris"), Some(AutoFormat::Conf), NOW).is_none());
}

#[test]
fn the_autostart_line_is_in_the_format_of_the_config_found() {
    let home = Path::new("/home/me");
    let line = |f, exe: &str| autostart_line(f, Path::new(exe), home);
    // Lua and the older format, a program under the home folder (shown the installed way).
    assert_eq!(line(AutoFormat::Lua, "/home/me/.local/bin/lunaris").unwrap(), r#"hl.exec_cmd("~/.local/bin/lunaris --hidden")"#);
    assert_eq!(line(AutoFormat::Conf, "/home/me/.local/bin/lunaris").unwrap(), "exec-once = ~/.local/bin/lunaris --hidden");
    // Outside the home folder, and the kernel's " (deleted)" suffix is cleaned off.
    assert_eq!(line(AutoFormat::Conf, "/usr/bin/lunaris (deleted)").unwrap(), "exec-once = /usr/bin/lunaris --hidden");
    assert_eq!(line(AutoFormat::Lua, "/usr/bin/lunaris (deleted)").unwrap(), r#"hl.exec_cmd("/usr/bin/lunaris --hidden")"#);
}

#[test]
fn a_path_with_spaces_or_quotes_is_quoted_for_the_shell_and_escaped_for_lua() {
    let home = Path::new("/home/me");
    // Spaces: single-quoted for the shell (the older format takes it as it is).
    assert_eq!(autostart_line(AutoFormat::Conf, Path::new("/opt/my apps/lunaris"), home).unwrap(), "exec-once = '/opt/my apps/lunaris' --hidden");
    // In Lua the shell word sits inside a double-quoted string, so a double quote or backslash is escaped.
    assert_eq!(autostart_line(AutoFormat::Lua, Path::new("/opt/my \"x\"/lunaris"), home).unwrap(), r#"hl.exec_cmd("'/opt/my \"x\"/lunaris' --hidden")"#);
    assert_eq!(autostart_line(AutoFormat::Lua, Path::new("/opt/a\\b/lunaris"), home).unwrap(), r#"hl.exec_cmd("'/opt/a\\b/lunaris' --hidden")"#);
    // A single quote in the path is closed, escaped and reopened.
    assert_eq!(autostart_line(AutoFormat::Conf, Path::new("/opt/it's/lunaris"), home).unwrap(), r#"exec-once = '/opt/it'\''s/lunaris' --hidden"#);
    // A home path with a space is written absolute (no `~` inside quotes).
    assert_eq!(autostart_line(AutoFormat::Conf, Path::new("/home/me/my apps/lunaris"), home).unwrap(), "exec-once = '/home/me/my apps/lunaris' --hidden");
    // A relative path or one with a line break gives no line at all.
    assert!(autostart_line(AutoFormat::Conf, Path::new("lunaris"), home).is_none());
    assert!(autostart_line(AutoFormat::Conf, Path::new("/opt/a\nb/lunaris"), home).is_none());
}

#[test]
fn the_clearable_total_follows_clean_ups_and_never_goes_below_nothing() {
    let store = crate::clean::PreviewStore::new(crate::gate::PromptGate::new());
    let c = store.leftovers_counter();
    c.store(8_000_000_000, std::sync::atomic::Ordering::Relaxed);
    store.note_freed(3_000_000_000);
    assert_eq!(c.load(std::sync::atomic::Ordering::Relaxed), 5_000_000_000);
    store.note_freed(9_000_000_000);
    assert_eq!(c.load(std::sync::atomic::Ordering::Relaxed), 0);
}

#[test]
fn history_facts_are_worked_out_once_per_five_minutes() {
    let dir = tempfile::tempdir().unwrap();
    let (history, _) = History::open(dir.path(), NOW);
    let cfg = Config::default();
    let seen = Seen::default();
    // An empty history gives no facts at all, and the answer is remembered for five minutes.
    assert!(gather(Sources { history: Some(&history), seen: Some(&seen), ..nothing(&cfg) }, NOW).history.is_none());
    assert!(seen.inner.lock().unwrap().history.is_some());
}

#[test]
fn the_hidden_list_has_labels_and_skips_expired_and_unknown() {
    let h = Hidden { until: [("cleanable".to_string(), NOW + 10), ("slow_start".to_string(), NOW - 1), ("alien".to_string(), i64::MAX)].into(), ..Default::default() };
    let v = hidden_list(&h, NOW);
    assert_eq!(v.len(), 1);
    assert_eq!((v[0].kind.as_str(), v[0].label.as_str()), ("cleanable", "Things Clean up can clear"));
}

#[test]
fn one_fan_can_be_left_alone_for_good_and_brought_back_while_the_others_stay_watched() {
    use fanwatch::{FanFact, StoppedFan};
    let stopped = |id: &str, label: &str| StoppedFan { id: id.into(), label: label.into(), part: "the processor".into(), temp_c: 80.0, named: false, very_hot: false, at_top: false, long_rest: false, again: ("the processor", 92.0), hot: true, always: false, last_day: None };
    let fact = FanFact { stopped: vec![stopped("nct6799/fan3", "Fan 3"), stopped("nct6799/fan6", "Fan 6")], loud: vec![] };
    let mut st = crate::config::State::default();
    leave_fan_alone(&mut st, "nct6799/fan3", Some("Fan 3".into())).unwrap();
    assert!(leave_fan_alone(&mut st, "nct6799/fan9", None).is_err(), "only a fan Lunaris knows");
    let left = fact.without(&st.fans_left_alone);
    let c = rules::fan_stopped(&Facts { fans: Some(&left), ..Default::default() }).unwrap();
    assert!(c.text.starts_with("The fan \"Fan 6\" reads 0") && c.fans.iter().map(|f| f.id.as_str()).eq(["nct6799/fan6"]), "{}", c.text);
    let rows = quiet_fans(&st);
    assert_eq!(rows.iter().map(|r| (r.kind.as_str(), r.label.as_str(), r.until)).collect::<Vec<_>>(), [("fan:nct6799/fan3", "The fan \"Fan 3\" standing still", i64::MAX)]);
    let dir = tempfile::tempdir().unwrap();
    let shared = crate::hub::Shared::new(crate::paths::Paths::under(dir.path()), crate::config::Config::default(), st, None);
    show_again(&shared, "fan:nct6799/fan3", 5);
    assert!(shared.state.lock().unwrap().fans_left_alone.is_empty());
    show_again(&shared, "fan:nothing", 5);
}


#[test]
fn fans_left_alone_under_an_id_that_held_for_one_start_do_not_pile_up() {
    let mut st = crate::config::State::default();
    let ids = |st: &crate::config::State| st.fans_left_alone.keys().cloned().collect::<Vec<_>>();
    for id in ["board/fan2", "hub@hwmon3~one 0005/fan1", "hub@hwmon4~one 0006/fan1"] {
        leave_fan_alone(&mut st, id, Some("Fan".into())).unwrap();
    }
    assert_eq!(ids(&st).len(), 3);
    leave_fan_alone(&mut st, "hub@hwmon3~two 0005/fan1", Some("Fan".into())).unwrap();
    assert_eq!(ids(&st), ["board/fan2", "hub@hwmon3~two 0005/fan1"]);
    leave_fan_alone(&mut st, "board/fan5", Some("Fan".into())).unwrap();
    assert_eq!(ids(&st).len(), 3);
}

#[test]
fn not_now_on_a_dead_fan_does_not_hide_the_next_one_that_dies() {
    use fanwatch::{FanFact, StoppedFan};
    let dead = |n: u8| StoppedFan { id: format!("board/fan{n}"), label: format!("Fan {n}"), part: "the processor".into(), temp_c: 45.0, named: false, very_hot: false, at_top: false, long_rest: false, again: ("the processor", 92.0), hot: false, always: true, last_day: None };
    let shown = |h: &Hidden, fans: &[u8], now: i64| cards(&Facts { fans: Some(&FanFact { stopped: fans.iter().map(|n| dead(*n)).collect(), loud: vec![] }), ..Default::default() }, h, now).into_iter().find(|c| c.kind == "fan_stopped");
    let card = shown(&Hidden::default(), &[2, 3], NOW).unwrap();
    assert_eq!(card.about, ["board/fan2", "board/fan3"]);
    let put_away = |about: Vec<String>| {
        let mut h = Hidden::default();
        h.hide("fan_stopped", false, NOW, card.severity).unwrap();
        h.spoke_of("fan_stopped", about);
        h
    };
    let h = put_away(card.about.clone());
    assert!(shown(&h, &[2, 3], NOW + 60).is_none() && shown(&h, &[3], NOW + 60).is_none());
    // Another one stops an hour later: the card is back, with all of them.
    assert_eq!(shown(&h, &[2, 3, 4], NOW + 3600).unwrap().about.len(), 3);
    assert!(shown(&h, &[4], NOW + 3600).is_some());
    // As the state file keeps it. What an older version saved says nothing of the fans, so that any of them is hidden.
    let mut st = crate::config::State::default();
    h.write_to(&mut st);
    let file = serde_json::to_value(&st).unwrap();
    let back: crate::config::State = serde_json::from_value(file.clone()).unwrap();
    assert_eq!(Hidden::from_state(&back), h);
    let mut old = file;
    old.as_object_mut().unwrap().remove("advice_hidden_about");
    let old = Hidden::from_state(&serde_json::from_value(old).unwrap());
    assert!(old.about.is_empty() && shown(&old, &[2, 3, 4], NOW + 3600).is_none() && shown(&old, &[4], NOW + 86_400).is_some());
    // Put away again, brought back, run out: nothing of it stays.
    let mut h = h;
    h.hide("fan_stopped", false, NOW, 0).unwrap();
    assert!(h.about.is_empty());
    let mut h = put_away(card.about.clone());
    assert!(h.prune(NOW + 86_400) && h.about.is_empty());
}


fn stale_app(id: &str) -> crate::apps::App {
    crate::apps::App { id: id.into(), name: "Example Editor".into(), entries: vec![], origin: crate::apps::Origin::System, package: None, flatpak_id: None, flatpak_install: None, size: Some(900_000_000), last_used: LastUsed::At(NOW - 200 * 86_400), known_since: 1, basis: "seen".into(), locked: None, programs: vec![] }
}

#[test]
fn a_day_old_app_list_counts_as_missing() {
    let cfg = Config::default();
    let apps = AppsCache::default();
    apps.set(Inventory { apps: vec![stale_app("pkg:a")], read_at: NOW - crate::apps::lastused::REFRESH_EVERY_S, ..Default::default() });
    assert!(gather(Sources { apps: Some(&apps), ..nothing(&cfg) }, NOW).inventory.is_some(), "exactly a day is still fine");
    assert!(gather(Sources { apps: Some(&apps), ..nothing(&cfg) }, NOW + 1).inventory.is_none());
    apps.set(Inventory { apps: vec![], read_at: NOW + 5, ..Default::default() });
    assert!(gather(Sources { apps: Some(&apps), ..nothing(&cfg) }, NOW).inventory.is_none(), "from the future");
}

#[test]
fn an_app_seen_after_the_list_was_read_counts_as_used() {
    let cfg = Config::default();
    let apps = AppsCache::default();
    let mut never = stale_app("pkg:b");
    never.last_used = LastUsed::NotSeenSince(5);
    apps.set(Inventory { apps: vec![stale_app("pkg:a"), never, stale_app("pkg:c")], read_at: NOW - 3600, ..Default::default() });
    let seen = [("pkg:a".to_string(), NOW - 600), ("pkg:b".to_string(), NOW - 600), ("pkg:c".to_string(), NOW - 300 * 86_400)].into();
    let g = gather(Sources { apps: Some(&apps), app_seen: seen, ..nothing(&cfg) }, NOW);
    let last: Vec<_> = g.inventory.unwrap().apps.iter().map(|a| a.last_used).collect();
    assert_eq!(last, vec![LastUsed::At(NOW - 600), LastUsed::At(NOW - 600), LastUsed::At(NOW - 200 * 86_400)], "an older note never lowers the time");
}

#[test]
fn the_report_only_gets_what_the_pages_left_this_session_and_not_stale_notes() {
    let seen = Seen::default();
    assert_eq!(seen.for_report(NOW), (None, None, None));
    let summary = crate::logs::Summary {
        crashes: vec![crate::crashes::Crash { id: "1-2".into(), time_s: NOW - 5, exe: "/home/me/Documents/tool/app".into(), signal: "SIGSEGV".into() }],
        failed: vec![],
        crashes_known: true,
        failed_unread: vec![], past_cut: false,
        groups: vec![],
        ignored: 0,
        truncated: false, since_us: None, left_out: None,
        readable: true,
        note: None,
    };
    seen.note_logs(crate::logs::Range::Today, &summary, NOW);
    let (boot, log, crashes) = seen.for_report(NOW + 60);
    assert!(boot.is_none() && log.is_some());
    assert_eq!(crashes, Some(vec![("app".to_string(), "SIGSEGV".to_string())]), "the program's file name only, not its folder");
    assert_eq!(seen.for_report(NOW + MAX_AGE_S + 1), (None, None, None));
    // A list that could not be read is "not measured" in the report, never "none".
    let unread = crate::logs::Summary { crashes: vec![], crashes_known: false, failed_unread: vec!["user"], ..summary };
    seen.note_logs(crate::logs::Range::Today, &unread, NOW + 90);
    assert_eq!(seen.for_report(NOW + 90), (None, None, None));
}

#[test]
fn the_sources_are_built_without_holding_the_state_lock() {
    // A guard that lives to the end of the `Sources { .. }` statement would freeze anything added after it
    // that asks the hub (the v3 freeze): the lock is taken in a block of its own, before.
    let src = include_str!("mod.rs");
    let start = src.find("let src = Sources {").expect("the Sources literal");
    let literal = &src[start..start + src[start..].find("};").unwrap()];
    assert!(!literal.contains(".lock()"), "no lock may be taken inside the Sources literal");
    assert!(src[..start].contains("let after = {"));
}

#[test]
fn the_start_line_card_shows_the_line_for_the_config_format_and_goes_when_found() {
    let seen = Seen::default();
    let cfg = Config::default();
    let miss = crate::startup::found::LineCheck { found: None, includes_unread: false };
    let hit = crate::startup::found::LineCheck { found: Some(crate::startup::found::Found { kind: "desktop", place: "~/.config/hypr/hyprland.lua".into() }), includes_unread: false };
    let card = |c: crate::startup::found::LineCheck, fmt| {
        let g = gather(Sources { seen: Some(&seen), start_line: Some(c), exe: Some("/home/me/.local/bin/lunaris".into()), format: fmt, ..nothing(&cfg) }, NOW);
        cards(&g.facts(), &Hidden::default(), NOW)
    };
    let c = card(miss.clone(), Some(AutoFormat::Lua));
    assert_eq!(kinds(&c), vec!["start_line"]);
    assert_eq!(c[0].copy.as_deref(), Some(r#"hl.exec_cmd("~/.local/bin/lunaris --hidden")"#));
    assert_eq!(c[0].page_arg.as_deref(), Some("at=start"));
    assert_eq!(card(miss.clone(), None)[0].copy, None, "no format known: the sentence only");
    assert!(card(hit, Some(AutoFormat::Lua)).is_empty(), "found: the card is gone");
    // Not looked yet: silent.
    assert!(cards(&gather(Sources { start_line: None, ..nothing(&cfg) }, NOW).facts(), &Hidden::default(), NOW).is_empty());
    // Hidden for good stays hidden; the older card wins when both would show.
    let mut h = Hidden::default();
    h.hide("start_line", true, NOW, 1).unwrap();
    let g = gather(Sources { start_line: Some(miss), ..nothing(&cfg) }, NOW);
    assert!(cards(&g.facts(), &h, NOW + 5).is_empty());
    let both = Facts { start_line: Some(&StartLineFact { line: None, includes_unread: false }), autostart: Some(&AutostartFact { line: None }), ..Default::default() };
    assert_eq!(kinds(&cards(&both, &Hidden::default(), NOW)), vec!["autostart"]);
}

#[test]
fn the_pressure_card_needs_three_days_and_names_the_programs() {
    let cfg = Config::default();
    let card = |days, top: &[&str]| {
        let g = gather(Sources { pressure_days: days, swap_top: top.iter().map(|s| s.to_string()).collect(), ..nothing(&cfg) }, NOW);
        cards(&g.facts(), &Hidden::default(), NOW)
    };
    assert!(card(2, &["Game"]).is_empty());
    let c = card(3, &["Game", "Firefox"]);
    assert_eq!(kinds(&c), vec!["memory_pressure"]);
    assert!(c[0].text.contains("3 of the last 7 days") && c[0].text.contains("Game, Firefox"));
    assert_eq!(c[0].page_arg.as_deref(), Some("metric=mem_full"));
    assert!(!card(5, &[])[0].text.contains("holding"), "no programs known: the sentence is left out");
}

#[test]
fn a_low_laptop_battery_does_not_pass_by_itself() {
    let looks = [look("alert:LaptopBattery:Laptop battery", "The laptop battery is at 12%", "overview")];
    let c = cards(&Facts { looks: &looks, ..Default::default() }, &Hidden::default(), NOW);
    assert_eq!((c[0].kind, c[0].why.as_str()), ("look_alert", "The computer switches off when it is empty. Plug in the charger."));
    let looks = [look("alert:LaptopBattery:Laptop battery on the charger", "The laptop battery is at 12%", "overview")];
    let c = cards(&Facts { looks: &looks, ..Default::default() }, &Hidden::default(), NOW);
    assert_eq!(c[0].why, "The computer switches off when it is empty. It is plugged in but not charging. The charger may be too weak.");
}
