use super::*;
use crate::advice::{AutostartFact, BootFact, HistoryFact, LogFact, SnapFact};
use crate::apps::{App, Inventory, Origin};
use crate::health::DriveHealth;
use crate::sample::{disks::Drive, LockedView};

const NOW: i64 = 1_800_000_000;
const GB: u64 = 1_000_000_000;

fn drive(mount: &str, total: u64, used: u64) -> Drive {
    Drive { mount: mount.into(), device: "d".into(), fs: "ext4".into(), total_bytes: total, used_bytes: used, avail_bytes: total - used, model: None, temp_c: None, disk: None, disks: vec![] }
}

#[test]
fn a_drive_over_85_percent_fires_with_free_space_and_the_clean_up_total() {
    let d = [drive("/", 1000, 860)];
    let f = Facts { drives: Some(&d), cleanable: Some(3 * GB), ..Default::default() };
    let c = drive_full(&f).unwrap();
    assert_eq!((c.kind, c.page), ("drive_full", "cleanup"));
    assert!(c.text.contains("Main drive is 86% full") && c.text.contains("Clean up could free about 2.79 GB"), "{}", c.text);
}

#[test]
fn a_drive_at_85_percent_or_with_no_reading_is_silent() {
    let d = [drive("/", 1000, 850), drive("/mnt/x", 0, 0)];
    assert!(drive_full(&Facts { drives: Some(&d), ..Default::default() }).is_none());
    assert!(drive_full(&Facts::default()).is_none());
}

#[test]
fn cleanable_needs_more_than_5_gb() {
    let at = |n| cleanable(&Facts { cleanable: Some(n), ..Default::default() });
    assert!(at(5 * GB + 1).unwrap().text.contains("4.66 GB"));
    assert!(at(5 * GB).is_none());
    assert!(cleanable(&Facts::default()).is_none());
}

#[test]
fn a_verdict_worse_than_healthy_fires_with_the_reason() {
    let ok = DriveHealth { model: "Example SSD".into(), verdict: Verdict::Healthy, ..Default::default() };
    let bad = DriveHealth { model: "Example Disk".into(), verdict: Verdict::Replace, reason: "It reports bad sectors.".into(), ..Default::default() };
    let all = [ok.clone(), bad];
    let c = drive_verdict(&Facts { verdicts: Some(&all), ..Default::default() }).unwrap();
    assert!(c.text.contains("Example Disk") && c.text.contains("bad sectors"), "{}", c.text);
    assert_eq!(c.page, "drives");
    assert!(drive_verdict(&Facts { verdicts: Some(&[ok]), ..Default::default() }).is_none());
    assert!(drive_verdict(&Facts::default()).is_none());
}

/// A drive whose file system counted `total` failed checks, as the reader hands it over.
fn counted(id: &str, own: Verdict, total: u64, base: Option<(u64, bool)>) -> DriveHealth {
    use crate::health::fscount::{settle, FsCount, Remembered};
    let key = format!("key-{id}");
    let f = FsCount { parts: vec![(key.clone(), total)], checks: total, members: 1, command: Some("sudo btrfs scrub start -Br /".into()), ..Default::default() };
    let mut v = [DriveHealth { id: id.into(), model: format!("Example SSD {id}"), verdict: own, reason: "no warnings, no errors".into(), files: vec![f], ..Default::default() }];
    settle(&mut v, &base.map(|(base, checked)| (key, Remembered { base, checked, seen: base })).into_iter().collect());
    v[0].clone()
}

#[test]
fn failed_file_checks_give_a_card_with_one_command_until_the_drive_was_checked() {
    let at = |d: &[DriveHealth]| file_errors(&Facts { verdicts: Some(d), ..Default::default() });
    let c = at(&[counted("a", Verdict::Healthy, 158, None)]).unwrap();
    assert_eq!((c.kind, c.page, c.severity, c.can_hide_for_good), ("file_errors", "drives", 1, false));
    assert!(c.text.contains("Example SSD a") && c.text.contains("158 times"), "{}", c.text);
    assert_eq!(c.copy.as_deref(), Some("sudo btrfs scrub start -Br /"));
    // What it does and what comes after, in words.
    for want in ["only reads", "take a while", "uncorrectable", "the logs name the files", "I checked this drive"] {
        assert!(c.why.contains(want), "{want}: {}", c.why);
    }
    assert_eq!(c.covers, vec!["a".to_string()]);
    // Risen: worse, and no claim that the damage is new.
    let c = at(&[counted("a", Verdict::Healthy, 168, Some((158, true)))]).unwrap();
    assert_eq!(c.severity, 2);
    assert!(c.text.contains("went up by 10") && c.text.contains("met again") && c.text.contains("new ones"), "{}", c.text);
    // Checked at this count, nothing counted, nothing read: silent.
    assert!(at(&[counted("a", Verdict::Healthy, 158, Some((158, true)))]).is_none());
    assert!(at(&[counted("a", Verdict::Healthy, 0, None)]).is_none());
    assert!(file_errors(&Facts::default()).is_none());
    // The drive's own health keeps its own card, with its own words.
    let both = [counted("a", Verdict::Healthy, 158, None), DriveHealth { reason: "5 bad sectors found".into(), ..counted("b", Verdict::Watch, 0, None) }];
    let own = drive_verdict(&Facts { verdicts: Some(&both), ..Default::default() }).unwrap();
    assert_eq!(own.covers, vec!["b".to_string()]);
    assert!(!own.text.contains("damaged data"), "{}", own.text);
    assert!(drive_verdict(&Facts { verdicts: Some(&both[..1]), ..Default::default() }).is_none());
}

#[test]
fn a_volume_on_two_drives_and_two_volumes_make_one_card_with_the_worst_command() {
    let mut a = counted("a", Verdict::Healthy, 3, None);
    let b = DriveHealth { id: "b".into(), model: "Example SSD b".into(), ..a.clone() };
    let mut other = counted("c", Verdict::Healthy, 9, Some((1, true)));
    other.files[0].command = Some("sudo btrfs scrub start -Br /mnt/data".into());
    a.id = "a".into();
    let c = file_errors(&Facts { verdicts: Some(&[a, b, other]), ..Default::default() }).unwrap();
    assert_eq!(c.text.matches("3 times").count(), 1, "one volume, said once: {}", c.text);
    assert_eq!((c.severity, c.copy.as_deref()), (2, Some("sudo btrfs scrub start -Br /mnt/data")));
    assert_eq!(c.covers.len(), 3);
    // Only an ext4 of the running system: no command, and the words do not speak of one.
    let mut e = counted("e", Verdict::Healthy, 2, None);
    e.files[0].command = None;
    let c = file_errors(&Facts { verdicts: Some(&[e]), ..Default::default() }).unwrap();
    assert!(c.copy.is_none() && !c.why.contains("command"), "{}", c.why);
}

fn app(size: Option<u64>, last_used: LastUsed, known_since: i64, locked: bool) -> App {
    App { id: "pkg:example-editor".into(), name: "Example Editor".into(), entries: vec![], origin: Origin::System, package: None, flatpak_id: None, flatpak_install: None, size, last_used, known_since, basis: "seen".into(), locked: locked.then(|| "needed".to_string()), programs: vec![] }
}

fn unused(apps: Vec<App>) -> Option<Card> {
    let inv = Inventory { apps, read_at: NOW, notes: vec![], ..Default::default() };
    apps_unused(&Facts { inventory: Some(&inv), ..Default::default() }, NOW)
}

#[test]
fn an_unused_big_app_with_enough_knowledge_fires_with_the_filter() {
    let old = NOW - 100 * DAY;
    let c = unused(vec![app(Some(2 * GB), LastUsed::At(old), old - DAY, false), app(Some(GB), LastUsed::NotSeenSince(old), old, false)]).unwrap();
    assert!(c.text.starts_with("2 apps over 500 MB have not been used in 3 months, 2.79 GB"), "{}", c.text);
    assert_eq!((c.page, c.page_arg.as_deref()), ("apps", Some("unused")));
}

#[test]
fn the_unused_rule_needs_90_days_of_knowledge_and_the_threshold_sizes() {
    let old = NOW - 100 * DAY;
    // Known for only 89 days: no claim.
    assert!(unused(vec![app(Some(GB), LastUsed::At(old), NOW - 89 * DAY, false)]).is_none());
    assert!(unused(vec![app(Some(GB), LastUsed::NotSeenSince(NOW - 89 * DAY), NOW - 89 * DAY, false)]).is_none());
    // Used 89 days ago: recent.
    assert!(unused(vec![app(Some(GB), LastUsed::At(NOW - 89 * DAY), old, false)]).is_none());
    // Exactly 500 MB, unknown size, running, locked: no.
    assert!(unused(vec![app(Some(500_000_000), LastUsed::At(old), old, false)]).is_none());
    assert!(unused(vec![app(None, LastUsed::At(old), old, false)]).is_none());
    assert!(unused(vec![app(Some(GB), LastUsed::RunningNow, old, false)]).is_none());
    assert!(unused(vec![app(Some(GB), LastUsed::At(old), old, true)]).is_none());
    // Exactly 90 days of knowledge counts.
    assert!(unused(vec![app(Some(GB), LastUsed::NotSeenSince(NOW - 90 * DAY), NOW - 90 * DAY, false)]).is_some());
    assert!(apps_unused(&Facts::default(), NOW).is_none());
}

#[test]
fn logs_fire_on_over_50_repeats_or_a_failed_service() {
    let l = |n, failed: Vec<&str>| LogFact { repeated: Some(("example-daemon".into(), n)), failed: failed.into_iter().map(String::from).collect() };
    let c = log_errors(&Facts { log: Some(&l(51, vec![])), ..Default::default() }).unwrap();
    assert!(c.text.contains("example-daemon") && c.text.contains("51 times"), "{}", c.text);
    assert!(log_errors(&Facts { log: Some(&l(50, vec![])), ..Default::default() }).is_none());
    let c = log_errors(&Facts { log: Some(&l(3, vec!["example.service"])), ..Default::default() }).unwrap();
    assert!(c.text.contains("example.service") && !c.text.contains("times"), "{}", c.text);
    assert_eq!((c.page, c.page_arg.as_deref()), ("problems", Some("tab=logs")));
    assert!(log_errors(&Facts::default()).is_none());
}

#[test]
fn slow_start_is_over_30_seconds_and_names_the_slowest_item() {
    let b = |ms| BootFact { measured_ms: ms, slowest: Some(("example-sync".into(), 12_400)) };
    let c = slow_start(&Facts { boot: Some(&b(30_001)), ..Default::default() }).unwrap();
    assert!(c.text.contains("about 30 seconds") && c.text.contains("example-sync, at about 12 seconds"), "{}", c.text);
    assert!(slow_start(&Facts { boot: Some(&b(30_000)), ..Default::default() }).is_none());
    assert!(slow_start(&Facts::default()).is_none());
}

#[test]
fn a_failed_owner_service_fires_by_name() {
    let names = ["example-sync.service".to_string()];
    let c = service_failed(&Facts { failed_owner: Some(&names), ..Default::default() }).unwrap();
    assert!(c.text.contains("example-sync.service"));
    assert!(service_failed(&Facts { failed_owner: Some(&[]), ..Default::default() }).is_none());
    assert!(service_failed(&Facts::default()).is_none());
}

fn hist(f: impl FnOnce(&mut HistoryFact)) -> HistoryFact {
    let mut h = HistoryFact { cpu_level: Some(85.0), gpu_level: Some(80.0), ..Default::default() };
    f(&mut h);
    h
}

#[test]
fn heat_over_an_hour_fires_for_the_processor_and_the_graphics_card() {
    let h = hist(|h| { h.cpu_hours = 1.2; h.cpu_last_s = Some(NOW - 3600); });
    let c = hot_hour(&Facts { history: Some(&h), ..Default::default() }, NOW).unwrap();
    assert!(c.text.contains("processor") && c.text.contains("85 °C") && c.text.contains("today"), "{}", c.text);
    assert_eq!(c.page, "history");
    let h = hist(|h| h.gpu_hours = 2.0);
    assert!(hot_hour(&Facts { history: Some(&h), ..Default::default() }, NOW).unwrap().text.contains("graphics card"));
}

#[test]
fn heat_at_exactly_an_hour_a_switched_off_alert_or_no_history_is_silent() {
    let h = hist(|h| h.cpu_hours = 1.0);
    assert!(hot_hour(&Facts { history: Some(&h), ..Default::default() }, NOW).is_none());
    let h = hist(|h| { h.cpu_hours = 5.0; h.cpu_level = None; });
    assert!(hot_hour(&Facts { history: Some(&h), ..Default::default() }, NOW).is_none());
    assert!(hot_hour(&Facts::default(), NOW).is_none());
}

#[test]
fn memory_over_90_percent_for_over_an_hour() {
    let at = |x| memory_hour(&Facts { history: Some(&hist(|h| h.mem_hours = x)), ..Default::default() }, NOW);
    assert!(at(1.17).unwrap().text.contains("over 90% full"));
    assert!(at(1.0).is_none());
    assert!(memory_hour(&Facts::default(), NOW).is_none());
}

#[test]
fn the_temperature_trend_needs_8_degrees_and_3_days() {
    let at = |now: f32, then: f32, days: f32| {
        let h = hist(|h| { h.cpu_typical = Some(now); h.cpu_baseline = Some(then); h.covers_days = days; });
        temp_trend(&Facts { history: Some(&h), ..Default::default() })
    };
    let c = at(58.0, 50.0, 3.0).unwrap();
    assert!(c.text.contains("58 °C") && c.text.contains("50 °C") && c.text.contains("Dust or a fan may be the cause"), "{}", c.text);
    assert!(at(57.9, 50.0, 3.0).is_none());
    assert!(at(70.0, 50.0, 2.9).is_none());
    // No baseline yet: silent.
    let h = hist(|h| { h.cpu_typical = Some(90.0); h.covers_days = 6.0; });
    assert!(temp_trend(&Facts { history: Some(&h), ..Default::default() }).is_none());
    assert!(temp_trend(&Facts::default()).is_none());
}

#[test]
fn locked_sensors_fire_only_when_unlocking_can_help() {
    let at = |can: &[&str], cannot: &[&str]| {
        let view = |id: &&str, can_unlock| LockedView { id: id.to_string(), reason: "r".into(), can_unlock };
        let l: Vec<LockedView> = can.iter().map(|i| view(i, true)).chain(cannot.iter().map(|i| view(i, false))).collect();
        sensors_locked(&Facts { locked: Some(&l), ..Default::default() })
    };
    // Fans and voltages: only when a driver could show them.
    let c = at(&["fans", "board_volts"], &[]).unwrap();
    assert_eq!((c.page, c.page_arg.as_deref()), ("tools", Some("unlock")));
    assert_eq!(c.text, "The fan and voltage readings are locked on this computer.");
    assert!(c.why.contains("may show") && c.why.contains("password once"), "a try, not a promise: {}", c.why);
    assert_eq!(at(&["fans"], &["board_volts"]).unwrap().text, "The fan readings are locked on this computer.");
    assert!(at(&[], &["cpu_watts", "fans", "board_volts"]).is_none());
    // Processor power has its copy-only line whatever the driver: no password, and it stays.
    let c = at(&["cpu_watts"], &["fans"]).unwrap();
    assert_eq!(c.text, "The processor power readings are locked on this computer.");
    assert!(!c.why.contains("password") && c.why.contains("yourself"), "{}", c.why);
    assert_eq!(at(&["cpu_watts", "fans", "board_volts"], &[]).unwrap().text, "The fan, voltage and processor power readings are locked on this computer.");
    assert!(at(&[], &[]).is_none());
    assert!(sensors_locked(&Facts::default()).is_none());
}

#[test]
fn snapshots_over_50_or_over_50_gb() {
    let at = |count, bytes| snapshots(&Facts { snapshots: Some(&SnapFact { count, freeable_bytes: bytes }), ..Default::default() });
    assert!(at(51, 0).unwrap().text.contains("51 snapshots"));
    assert!(at(3, 50 * GB + 1).is_some());
    assert!(at(50, 50 * GB).is_none());
    assert!(snapshots(&Facts::default()).is_none());
}

#[test]
fn autostart_shows_the_line_when_there_is_one_and_only_the_sentence_otherwise() {
    let with = AutostartFact { line: Some("hl.exec_cmd(\"~/.local/bin/lunaris --hidden\")".into()) };
    let c = autostart(&Facts { autostart: Some(&with), ..Default::default() }).unwrap();
    assert_eq!(c.copy.as_deref(), with.line.as_deref());
    assert!(!c.text.contains("exec_cmd"), "the line goes in its own field, not the sentence");
    assert_eq!(c.page, "settings");
    let without = AutostartFact { line: None };
    let c = autostart(&Facts { autostart: Some(&without), ..Default::default() }).unwrap();
    assert!(c.copy.is_none() && c.text.contains("does not start Lunaris"));
    assert!(autostart(&Facts::default()).is_none());
}

#[test]
fn heat_opens_history_on_the_reading_that_was_hot() {
    let arg = |f: HistoryFact| hot_hour(&Facts { history: Some(&f), ..Default::default() }, NOW).unwrap().page_arg;
    assert_eq!(arg(hist(|h| h.gpu_hours = 2.0)).as_deref(), Some("metric=gpu_temp"));
    assert_eq!(arg(hist(|h| h.cpu_hours = 2.0)).as_deref(), Some("metric=cpu_temp"));
    assert_eq!(arg(hist(|h| { h.cpu_hours = 2.0; h.gpu_hours = 3.0; })).as_deref(), Some("metric=cpu_temp"));
}

#[test]
fn drive_and_verdict_cards_say_how_bad_they_are_and_what_they_cover() {
    let d = [drive("/", 1000, 960), drive("/mnt/x", 1000, 900), drive("/mnt/ok", 1000, 100)];
    let c = drive_full(&Facts { drives: Some(&d), ..Default::default() }).unwrap();
    assert_eq!(c.severity, 2);
    assert_eq!(c.covers, vec!["/".to_string(), "/mnt/x".to_string()]);
    assert!(c.text.contains("Main drive is 96% full") && c.text.contains("Drive 'x' is 90% full"), "{}", c.text);
    assert!(!c.can_hide_for_good && c.hide_days == 1);
    let d = [drive("/", 1000, 949)];
    assert_eq!(drive_full(&Facts { drives: Some(&d), ..Default::default() }).unwrap().severity, 1);
    let watch = DriveHealth { id: "a1".into(), model: "A".into(), verdict: Verdict::Watch, ..Default::default() };
    let replace = DriveHealth { id: "b2".into(), model: "B".into(), verdict: Verdict::Replace, ..Default::default() };
    let v = [watch.clone()];
    let c = drive_verdict(&Facts { verdicts: Some(&v), ..Default::default() }).unwrap();
    assert_eq!((c.severity, c.covers), (1, vec!["a1".to_string()]));
    let v = [watch, replace];
    let c = drive_verdict(&Facts { verdicts: Some(&v), ..Default::default() }).unwrap();
    assert_eq!((c.severity, c.covers), (2, vec!["b2".to_string(), "a1".to_string()]));
}

// ---- fans ----

use crate::advice::fanwatch::{FanFact, StoppedFan};

/// A fan that always turned and stands still while it is cool.
fn always(label: &str) -> StoppedFan {
    StoppedFan { id: format!("board/{label}"), label: label.into(), part: "the processor".into(), temp_c: 45.0, named: false, very_hot: false, at_top: false, long_rest: false, again: ("the processor", 92.0), hot: false, always: true, last_day: None }
}

fn fan_card(stopped: &[StoppedFan]) -> Card {
    fan_stopped(&Facts { fans: Some(&FanFact { stopped: stopped.to_vec(), loud: vec![] }), ..Default::default() }).unwrap()
}

#[test]
fn a_fan_that_always_turned_is_told_in_the_owners_words_with_a_way_to_end_it() {
    let c = fan_card(&[always("Case Fan 2")]);
    assert_eq!(c.text, "Case Fan 2 is not turning. It has turned every day until now. Nothing is too hot yet.");
    assert_eq!(c.why, "If you unplugged it, or it is meant to rest now, press \"It may rest\". If not, it may have come loose, be blocked or be worn out.");
    assert_eq!((c.kind, c.fans.len(), c.fans[0].name.as_str(), c.can_hide_for_good, c.hide_days), ("fan_stopped", 1, "Case Fan 2", false, 1));
    assert_eq!(c.fans[0].again, "the processor stays at 92 °C or more for a minute");
    // Dead since the PC was off, or since yesterday: until when it turned is said.
    let c = fan_card(&[StoppedFan { last_day: Some(20_811), ..always("Case Fan 2") }]);
    assert_eq!(c.text, "Case Fan 2 is not turning. It turned every day until 24 December 2026. Nothing is too hot yet.");
    // What is hot is named; what is not known is not said.
    let c = fan_card(&[StoppedFan { temp_c: 78.4, ..always("Case Fan 2") }]);
    assert_eq!(c.text, "Case Fan 2 is not turning. It has turned every day until now. The processor is at 78 °C.");
    let c = fan_card(&[StoppedFan { part: String::new(), temp_c: 0.0, ..always("Case Fan 2") }]);
    assert_eq!(c.text, "Case Fan 2 is not turning. It has turned every day until now.");
    // Several.
    let c = fan_card(&[always("Fan 1"), StoppedFan { last_day: Some(20_811), ..always("Fan 2") }]);
    assert_eq!(c.text, "Fan 1 and Fan 2 are not turning. They turned every day before. Nothing is too hot yet.");
    let c = fan_card(&[always("Fan 1"), always("Fan 2"), always("Fan 3"), always("Fan 4")]);
    assert_eq!(c.text, "Fan 1, Fan 2 and 2 more are not turning. They have turned every day until now. Nothing is too hot yet.");
    assert!(c.why.starts_with("If you unplugged them") && c.fans.len() == 4);
}

#[test]
fn the_words_of_a_fan_card_name_the_buttons_that_are_there_and_no_other() {
    let cool = |n: u8| always(&format!("Fan {n}"));
    let own = StoppedFan { named: true, hot: true, temp_c: 80.0, ..always("CPU Fan") };
    let buttons = |c: &Card| c.fans.iter().map(|f| f.button.clone()).collect::<Vec<_>>();
    // Each of them has one.
    let c = fan_card(&[cool(3)]);
    assert!(buttons(&c) == ["It may rest"] && c.why.contains("press \"It may rest\""), "{}", c.why);
    let c = fan_card(&[cool(3), cool(4)]);
    assert!(buttons(&c) == ["\"Fan 3\" may rest", "\"Fan 4\" may rest"] && c.why.contains("press \"may rest\" for each"), "{}", c.why);
    // The processor's fan is hot and has none: the other one is named, on the button too.
    let c = fan_card(&[own.clone(), cool(3)]);
    assert_eq!((c.text.as_str(), buttons(&c)), ("CPU Fan and Fan 3 are not turning. They have turned every day until now. The processor is at 80 °C.", vec!["\"Fan 3\" may rest".to_string()]));
    assert_eq!(c.why, "One of them probably cools the processor, so look at it soon. If you unplugged Fan 3, or it is meant to rest now, press \"may rest\" for it. A fan that has come loose, is blocked or is worn out can let a part overheat.");
    let c = fan_card(&[own.clone(), cool(3), cool(4)]);
    assert!(c.fans.len() == 2 && c.why.contains("If you unplugged Fan 3 or Fan 4, or one of them is meant to rest now, press \"may rest\" for it."), "{}", c.why);
    let c = fan_card(&[own.clone(), cool(3), cool(4), cool(5)]);
    assert!(c.fans.len() == 3 && c.why.contains("If you unplugged Fan 3, Fan 4 or Fan 5, or one"), "{}", c.why);
    // None has one: no word of it.
    let c = fan_card(std::slice::from_ref(&own));
    assert!(c.fans.is_empty() && !c.why.contains("rest") && !c.why.contains("unplugged"), "{}", c.why);
}

#[test]
fn the_processors_fan_makes_the_stronger_card_and_the_heat_a_stronger_one_still() {
    let cpu = StoppedFan { named: true, again: ("the processor", 70.0), ..always("CPU Fan") };
    let c = fan_card(std::slice::from_ref(&cpu));
    assert_eq!(c.text, "CPU Fan is not turning. It has turned every day until now. Nothing is too hot yet.");
    assert!(c.why.starts_with("It probably cools the processor, so look at it soon.") && c.fans[0].again.contains("70 °C"), "{}", c.why);
    let hot = |s: &StoppedFan| StoppedFan { hot: true, temp_c: 78.0, ..s.clone() };
    let top = StoppedFan { at_top: true, very_hot: true, temp_c: 95.0, ..hot(&cpu) };
    let strength = [vec![always("Fan 2")], vec![cpu.clone(), always("Fan 2")], vec![hot(&cpu)], vec![top.clone()]].map(|s| fan_card(&s).severity);
    assert_eq!(strength, [0, 1, 2, 3]);
    // "Not now" on one of them does not keep the next one back.
    for n in 0..3u8 {
        let mut h = super::super::hide::Hidden::default();
        h.hide("fan_stopped", false, 1000, n).unwrap();
        assert!(h.is_hidden("fan_stopped", 2000, n) && !h.is_hidden("fan_stopped", 2000, n + 1), "{n}");
    }
    // One that always turned is told in the heat with the same words, and without the button where it is told anyway.
    let c = fan_card(&[hot(&cpu)]);
    assert_eq!(c.text, "CPU Fan is not turning. It has turned every day until now. The processor is at 78 °C.");
    assert!(c.fans.is_empty() && !c.why.contains("It may rest") && c.why.contains("overheat"), "{}", c.why);
    // Beside one of which only the heat is known, each is spoken of once and only with what is true of it.
    let c = fan_card(&[StoppedFan { always: false, very_hot: true, temp_c: 88.0, ..hot(&always("Fan 3")) }, always("Fan 5")]);
    assert_eq!(c.text, "The fan \"Fan 3\" reads 0 while the processor is at 88 °C. Earlier it was turning. Fan 5 is not turning either.");
    assert_eq!(c.fans.len(), 2);
}

#[test]
fn a_stopped_fan_card_names_the_fan_the_part_and_the_heat_and_is_a_safety_kind() {
    let fact = FanFact { stopped: vec![StoppedFan { id: "board/fan2".into(), label: "CPU Fan".into(), part: "the processor".into(), temp_c: 78.4, named: true, very_hot: false, at_top: false, long_rest: false, again: ("the processor", 92.0), hot: true, always: false, last_day: None }], loud: vec![] };
    let c = fan_stopped(&Facts { fans: Some(&fact), ..Default::default() }).unwrap();
    assert_eq!((c.kind, c.page), ("fan_stopped", "overview"));
    assert!(c.text.contains("\"CPU Fan\" reads 0") && c.text.contains("the processor") && c.text.contains("78 °C"), "{}", c.text);
    assert!(c.why.contains("guess"));
    assert!(!c.can_hide_for_good && c.hide_days == 1, "a safety kind hides for a day only");
    let two = FanFact { stopped: vec![fact.stopped[0].clone(), StoppedFan { id: "board/fan3".into(), label: "Fan 3".into(), part: "Example Card".into(), temp_c: 72.0, named: false, very_hot: false, at_top: false, long_rest: false, again: ("the processor", 92.0), hot: true, always: false, last_day: None }], loud: vec![] };
    assert_eq!(fan_stopped(&Facts { fans: Some(&two), ..Default::default() }).unwrap().text, "The fan \"CPU Fan\" and 1 more read 0 while the processor is at 78 °C. Earlier they were turning.");
    assert!(c.fans.is_empty(), "the processor's own fan is never one that may stand still");
    let buttons = |stopped: &[&StoppedFan]| fan_stopped(&Facts { fans: Some(&FanFact { stopped: stopped.iter().map(|s| (*s).clone()).collect(), loud: vec![] }), ..Default::default() }).unwrap();
    let (three, six) = (two.stopped[1].clone(), StoppedFan { id: "board/fan6".into(), label: "Fan 6".into(), ..two.stopped[1].clone() });
    assert_eq!(buttons(&[&fact.stopped[0], &three, &six]).fans.iter().map(|f| (f.id.as_str(), f.name.as_str())).collect::<Vec<_>>(), [("board/fan3", "Fan 3"), ("board/fan6", "Fan 6")]);
    // Very hot: nothing is known about the fan but that it was turning, and at the top it is no time to hide it.
    let hot = StoppedFan { part: "the processor".into(), temp_c: 88.2, very_hot: true, ..three.clone() };
    let c = buttons(&[&hot]);
    assert_eq!((c.text.as_str(), c.fans.len(), c.severity), ("The fan \"Fan 3\" reads 0 while the processor is at 88 °C. Earlier it was turning.", 1, 2));
    let c = buttons(&[&StoppedFan { temp_c: 95.0, at_top: true, ..hot.clone() }]);
    assert_eq!((c.fans.len(), c.severity), (0, 3));
    let c = buttons(&[&hot, &six]);
    assert_eq!(c.text, "The fan \"Fan 3\" and 1 more read 0 while the processor is at 88 °C. Earlier they were turning.");
    // The button says when a fan left alone is spoken of again: at the heat this processor's sensor gives.
    let early = StoppedFan { again: ("the processor", 86.8), ..three.clone() };
    assert_eq!(buttons(&[&three, &early]).fans.iter().map(|f| f.again.as_str()).collect::<Vec<_>>(), ["the processor stays at 92 °C or more for a minute", "the processor stays at 87 °C or more for a minute"]);
    // A fan without a telling name: what is known is that it ran at this heat before, not what it sits next to.
    let other = FanFact { stopped: vec![two.stopped[1].clone()], loud: vec![] };
    let c = fan_stopped(&Facts { fans: Some(&other), ..Default::default() }).unwrap();
    assert_eq!(c.text, "The fan \"Fan 3\" reads 0 while Example Card is at 72 °C. Earlier it was turning at that heat.");
    // A quarter of an hour in the warmth is all that is known: said as that, with the button.
    let long = |s: &StoppedFan| StoppedFan { part: "the processor".into(), long_rest: true, ..s.clone() };
    let c = buttons(&[&long(&three)]);
    assert_eq!(c.text, "The fan \"Fan 3\" has stood still for 15 minutes or more in all, with the processor above 70 °C. Earlier it was turning.");
    assert_eq!(c.why, "Some fans rest on purpose until it gets warmer. If this one should be turning, check that it is plugged in. Lunaris does not know which part it cools.");
    assert_eq!((c.fans.len(), c.severity), (1, 2));
    let c = buttons(&[&long(&three), &long(&six)]);
    assert_eq!(c.text, "The fan \"Fan 3\" and 1 more have stood still for 15 minutes or more in all, with the processor above 70 °C. Earlier they were turning.");
    // Two fans, and not the same is known of both: only what is true of both is said.
    let warm = StoppedFan { part: "the processor".into(), ..three.clone() };
    assert!(buttons(&[&warm, &long(&six)]).text.ends_with(" read 0 while the processor is at 72 °C. Earlier they were turning."));
    // With the processor's sensor gone, nothing is guessed about the card and the processor's fan.
    assert!(!buttons(&[&StoppedFan { part: "Example Card".into(), ..fact.stopped[0].clone() }]).text.contains("next to"));
    // The processor's own fan does not rest on purpose, and has no button.
    let c = buttons(&[&long(&fact.stopped[0])]);
    assert!(c.text.contains("15 minutes") && !c.why.contains("on purpose") && c.fans.is_empty(), "{}", c.why);
}

#[test]
fn a_loud_fan_card_is_ordinary_and_hides_for_good() {
    let fact = FanFact { stopped: vec![], loud: vec!["Fan 2".into()] };
    let c = fan_loud(&Facts { fans: Some(&fact), ..Default::default() }).unwrap();
    assert_eq!(c.kind, "fan_loud");
    assert!(c.text.contains("\"Fan 2\"") && c.text.contains("ten minutes") && c.text.contains("cool"), "{}", c.text);
    assert!(c.can_hide_for_good && c.hide_days == 30);
}

#[test]
fn the_fan_rules_are_silent_without_a_tracker_or_without_anything_to_say() {
    assert!(fan_stopped(&Facts::default()).is_none() && fan_loud(&Facts::default()).is_none());
    let empty = FanFact::default();
    assert!(fan_stopped(&Facts { fans: Some(&empty), ..Default::default() }).is_none());
    assert!(fan_loud(&Facts { fans: Some(&empty), ..Default::default() }).is_none());
}

// ---- updates waiting (version 4) ----

fn upd(count: usize, community: usize, waiting_since: Option<i64>, last_update_s: Option<i64>) -> crate::updates::UpdateFact {
    crate::updates::UpdateFact { count, community, waiting_since, last_update_s, command: if community > 0 { "paru" } else { "sudo pacman -Syu" }.into() }
}

fn updates_card(u: &crate::updates::UpdateFact) -> Option<Card> {
    updates_waiting(&Facts { updates: Some(u), ..Default::default() }, NOW)
}

#[test]
fn updates_fire_only_after_fourteen_days_and_only_when_some_wait() {
    let d = 86_400;
    // Waiting since exactly 14 days: not yet. One second more: yes.
    assert!(updates_card(&upd(3, 0, Some(NOW - 14 * d), None)).is_none());
    assert!(updates_card(&upd(3, 0, Some(NOW - 14 * d - 1), None)).is_some());
    // The last system update decides when the wait itself is not known (a restart forgets it).
    assert!(updates_card(&upd(3, 0, None, Some(NOW - 14 * d))).is_none());
    assert!(updates_card(&upd(3, 0, None, Some(NOW - 14 * d - 1))).is_some());
    // Either one being old is enough; both recent is silent.
    assert!(updates_card(&upd(1, 0, Some(NOW - d), Some(NOW - 20 * d))).is_some());
    assert!(updates_card(&upd(1, 0, Some(NOW - 20 * d), Some(NOW - d))).is_some());
    assert!(updates_card(&upd(1, 0, Some(NOW - d), Some(NOW - 2 * d))).is_none());
    // Nothing waiting, nothing known, nothing to say.
    assert!(updates_card(&upd(0, 0, Some(NOW - 30 * d), Some(NOW - 30 * d))).is_none());
    assert!(updates_card(&upd(2, 0, None, None)).is_none());
    assert!(updates_waiting(&Facts::default(), NOW).is_none());
    // A time from the future (clock change) counts as unknown.
    assert!(updates_card(&upd(2, 0, Some(NOW + 5 * d), Some(NOW + 40 * d))).is_none());
}

#[test]
fn the_updates_card_says_the_numbers_plainly_and_offers_the_command_to_copy() {
    let d = 86_400;
    let c = updates_card(&upd(12, 0, Some(NOW - 16 * d), Some(NOW - 20 * d))).unwrap();
    assert_eq!((c.kind, c.page, c.button), ("updates_waiting", "apps", "Open Apps"));
    assert_eq!(c.text, "12 updates are waiting. They have been waiting for about 16 days. The last system update was 20 days ago.");
    assert_eq!(c.copy.as_deref(), Some("sudo pacman -Syu"));
    assert!(c.why.contains("never installs"));
    let one = updates_card(&upd(1, 1, None, Some(NOW - 15 * d))).unwrap();
    assert_eq!(one.text, "1 update is waiting. The last system update was 15 days ago.");
    assert_eq!(one.copy.as_deref(), Some("paru"), "community packages are updated with the helper");
    // An ordinary kind: it can be hidden for good, and it is not a safety card.
    assert!(c.can_hide_for_good && !crate::advice::hide::safety("updates_waiting"));
    assert_eq!(c.severity, 1);
}

#[test]
fn the_updates_card_is_in_the_list_and_can_be_hidden() {
    let u = upd(2, 0, Some(NOW - 30 * 86_400), None);
    let f = Facts { updates: Some(&u), ..Default::default() };
    let all = crate::advice::cards(&f, &crate::advice::hide::Hidden::default(), NOW);
    assert_eq!(all.iter().map(|c| c.kind).collect::<Vec<_>>(), ["updates_waiting"]);
    assert!(crate::advice::hide::known("updates_waiting"));
}

// ---- the after-update card ----

fn after_fact(new_failed: &[&str], new_crashes: &[&str], compared: bool, snapshot: Option<(u64, u64)>) -> crate::advice::AfterFact {
    crate::advice::AfterFact {
        done: crate::updates::after::Done { tx_s: 1_796_000_000, done_s: NOW - 3600, new_failed: new_failed.iter().map(|s| s.to_string()).collect(), new_crashes: new_crashes.iter().map(|s| s.to_string()).collect(), failed_compared: compared },
        snapshot: snapshot.map(|(a, b)| (a, b, "pacman -Syu".to_string())),
    }
}

fn after_card(a: &crate::advice::AfterFact, now: i64) -> Option<Card> {
    after_update(&Facts { after: Some(a), ..Default::default() }, now)
}

#[test]
fn nothing_new_says_so_with_the_date_and_expires_after_three_days() {
    let a = after_fact(&[], &[], true, None);
    let c = after_card(&a, NOW).unwrap();
    assert_eq!(c.kind, "after_update");
    assert_eq!(c.text, "Since the update on 30 November 2026: nothing new is failing.");
    assert!(c.extra.is_none() && c.can_hide_for_good);
    assert!(after_card(&a, NOW - 3600 + 3 * 86_400).is_some());
    assert!(after_card(&a, NOW - 3600 + 3 * 86_400 + 1).is_none(), "gone after three days");
    assert!(after_update(&Facts::default(), NOW).is_none());
}

#[test]
fn new_failures_and_crashes_are_listed_at_most_five_then_counted() {
    let a = after_fact(&["a.service"], &["firefox"], true, None);
    let t = after_card(&a, NOW).unwrap().text;
    assert!(t.contains("1 service is failing that was not failing before: a.service.") && t.contains("A program has crashed since: firefox."), "{t}");
    let many: Vec<String> = (1..=8).map(|i| format!("s{i}.service")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    let t = after_card(&after_fact(&refs, &[], true, None), NOW).unwrap().text;
    assert!(t.contains("8 services are failing") && t.contains("s5.service and 3 more") && !t.contains("s6.service"), "{t}");
    let t = after_card(&after_fact(&[], &["a", "b"], true, None), NOW).unwrap().text;
    assert!(t.contains("Programs have crashed since: a, b."), "{t}");
}

#[test]
fn services_that_could_not_be_compared_are_not_called_fine() {
    let t = after_card(&after_fact(&[], &[], false, None), NOW).unwrap().text;
    assert!(t.contains("nothing new is failing") && t.contains("were not compared"), "{t}");
}

#[test]
fn a_known_snapshot_pair_adds_a_second_line_with_its_own_button() {
    let c = after_card(&after_fact(&[], &[], true, Some((41, 42))), NOW).unwrap();
    let e = c.extra.unwrap();
    assert!(e.text.contains("number 41") && e.text.contains("number 42"), "{}", e.text);
    assert_eq!((e.page, e.button), ("snapshots", "Open Snapshots"));
}

fn snap(number: u64, kind: &'static str, time_s: i64, pair: Option<u64>) -> crate::snapshots::SnapView {
    crate::snapshots::SnapView { number, kind, label: kind.into(), time_s: Some(time_s), description: "pacman".into(), pair, kept: false, locked: false, used_bytes: None }
}

#[test]
fn only_a_pre_post_pair_around_the_update_counts() {
    use crate::updates::after::bracketing_pair;
    let tx = 1_796_000_000;
    let list = [snap(10, "pre", tx - 90, Some(11)), snap(11, "post", tx + 5, Some(10)), snap(20, "pre", tx + 5000, Some(21)), snap(21, "post", tx + 5100, Some(20)), snap(30, "single", tx - 10, None)];
    assert_eq!(bracketing_pair(&list, tx).map(|p| (p.0, p.1)), Some((10, 11)));
    assert_eq!(bracketing_pair(&list, tx + 20_000), None, "no pair around a much later moment");
    assert_eq!(bracketing_pair(&list[2..], tx), None, "a pair taken after the update does not bracket it");
    assert_eq!(bracketing_pair(&[], tx), None);
    // A pre without its post yet.
    assert_eq!(bracketing_pair(&[snap(10, "pre", tx - 90, Some(11))], tx), None);
}

#[test]
fn the_long_date_is_plain_words() {
    assert_eq!(crate::updates::after::long_date(1_796_000_000), "30 November 2026");
    assert_eq!(crate::updates::after::long_date(0), "1 January 1970");
}

// ---- the game recap card ----

fn game_fact(open: bool, gpu_limit: Option<f64>) -> crate::advice::GameFact {
    crate::advice::GameFact {
        key: String::new(),
        record: crate::games::Record { name: "Example Racer".into(), start_s: NOW - 7200, duration_s: 3600, gpu_avg: Some(70.0), gpu_peak: Some(86.0), ..Default::default() },
        cpu_limit: None,
        gpu_limit,
        open,
    }
}

#[test]
fn the_game_recap_is_numbers_and_judges_only_over_the_owners_level() {
    let g = game_fact(false, Some(95.0));
    let c = game_recap(&Facts { game: Some(&g), ..Default::default() }).unwrap();
    assert_eq!((c.kind, c.page, c.page_arg.as_deref()), ("game_recap", "games", None));
    assert!(c.text.starts_with("Example Racer was played for 1 h 00 min.") && !c.text.contains("above"), "{}", c.text);
    let g = game_fact(false, Some(80.0));
    let c = game_recap(&Facts { game: Some(&g), ..Default::default() }).unwrap();
    assert!(c.text.contains("The graphics card reached 86 °C, above its alert level of 80 °C."), "{}", c.text);
    assert!(c.can_hide_for_good, "an ordinary kind");
}

#[test]
fn nothing_is_shown_while_a_game_is_open_or_when_there_was_none() {
    let g = game_fact(true, None);
    assert!(game_recap(&Facts { game: Some(&g), ..Default::default() }).is_none());
    assert!(game_recap(&Facts::default()).is_none());
}

#[test]
fn a_game_running_hotter_names_the_part_both_figures_and_causes_without_picking_one() {
    use crate::games::summary::{HotFact, Hotter};
    let hot = HotFact { key: "steam:7".into(), name: "Example Racer".into(), hotter: Hotter { part: "graphics card", recent: 78.4, usual: 69.5, earlier: 8 }, others: 1 };
    let c = game_hotter(&Facts { game_hot: Some(&hot), ..Default::default() }).unwrap();
    assert_eq!((c.kind, c.page, c.page_arg.as_deref(), c.can_hide_for_good), ("game_hotter", "games", Some("game=steam:7"), true));
    for want in ["Example Racer", "graphics card", "78 °C", "last 3 sessions", "70 °C", "8 before", "One other game", "dust", "fan", "thermal paste", "cannot tell which"] {
        assert!(c.text.contains(want), "{want}: {}", c.text);
    }
    assert!(game_hotter(&Facts::default()).is_none());
}

#[test]
fn the_warmer_card_uses_the_learned_baseline_when_it_can_judge_and_the_old_comparison_otherwise() {
    use crate::tempbase::{Drift, Fact, Kind, Part};
    let old = HistoryFact { covers_days: 5.0, cpu_typical: Some(70.0), cpu_baseline: Some(50.0), ..Default::default() };
    // not judged yet: the older card speaks
    let c = temp_trend(&Facts { history: Some(&old), baseline: Some(&Fact { drifts: vec![], judged: false }), ..Default::default() }).unwrap();
    assert!(c.text.contains("first days Lunaris watched"), "{}", c.text);
    // judged, no drift: silence, even though the older comparison would speak (one card, one verdict)
    assert!(temp_trend(&Facts { history: Some(&old), baseline: Some(&Fact { drifts: vec![], judged: true }), ..Default::default() }).is_none());
    // judged with a drift: the new card, naming the part and both figures
    let b = Fact { drifts: vec![Drift { part: Part::Gpu, kind: Kind::Load, now: 80.0, then: 72.0 }], judged: true };
    let c = temp_trend(&Facts { history: Some(&old), baseline: Some(&b), ..Default::default() }).unwrap();
    assert_eq!((c.kind, c.page, c.page_arg.as_deref()), ("temp_trend", "history", Some("metric=gpu_temp")));
    assert!(c.text.contains("graphics card") && c.text.contains("80 °C") && c.text.contains("72 °C"), "{}", c.text);
    assert!(!c.text.contains("first days"), "no second voice");
}

#[test]
fn the_battery_card_names_the_device_the_level_the_pace_and_asks_for_a_charge_tonight() {
    use crate::batterylog::Evening;
    let now = crate::now_s();
    let e = vec![Evening { key: "hidpp_battery_0".into(), label: "Example Mouse".into(), level: 28, t_low_s: now + 3600, per_day: 31.4, cycle_s: now - 2 * 86_400 }, Evening { key: "x".into(), label: "Other".into(), level: 25, t_low_s: now + 3600, per_day: 30.0, cycle_s: 0 }];
    let c = battery_evening(&Facts { battery: Some(&e), ..Default::default() }).unwrap();
    assert_eq!((c.kind, c.page, c.page_arg.as_deref(), c.can_hide_for_good), ("battery_evening", "history", Some("battery=hidpp_battery_0"), true));
    for want in ["Example Mouse", "28%", "about 31 points a day", "probably", "10%", "charge tonight", "One more device"] {
        assert!(c.text.contains(want), "{want}: {}", c.text);
    }
    assert!(battery_evening(&Facts::default()).is_none());
    assert!(battery_evening(&Facts { battery: Some(&[]), ..Default::default() }).is_none());
}

// ---- a game that ran slower, and a program that keeps crashing (version 5, stage 3) ----

#[test]
fn a_slower_game_names_both_frame_rates_and_the_usual_causes_without_picking_one() {
    use crate::games::summary::{SlowFact, Slower};
    let s = SlowFact { key: "steam:7".into(), name: "Example Racer".into(), slower: Slower { last: 52.4, usual: 71.0, previous: 5, below_pct: 26.2 } };
    let c = game_slower(&Facts { game_slow: Some(&s), ..Default::default() }).unwrap();
    assert_eq!((c.kind, c.page, c.page_arg.as_deref(), c.can_hide_for_good), ("game_slower", "games", Some("game=steam:7"), true));
    for want in ["Example Racer", "52 frames per second", "usual 71", "5 sessions", "26% lower", "update", "heat", "cannot tell which"] {
        assert!(c.text.contains(want), "{want}: {}", c.text);
    }
    assert!(game_slower(&Facts::default()).is_none());
}

#[test]
fn a_program_that_crashed_three_times_today_makes_a_card_and_two_do_not() {
    let c = |p: &str| (p.to_string(), "SIGSEGV".to_string());
    let two = vec![c("example"), c("example"), c("other")];
    assert!(crash_loop(&Facts { crashes: Some(&two), ..Default::default() }).is_none());
    let three = vec![c("example"), c("other"), c("example"), c("example")];
    let card = crash_loop(&Facts { crashes: Some(&three), ..Default::default() }).unwrap();
    assert_eq!((card.kind, card.page, card.page_arg.as_deref()), ("crash_loop", "problems", Some("tab=logs")));
    assert!(card.text.starts_with("example has crashed 3 times today. It used memory that was not its own."), "{}", card.text);
    let unknown = vec![c("a program"), c("a program"), c("a program")];
    assert!(crash_loop(&Facts { crashes: Some(&unknown), ..Default::default() }).is_none(), "a crash with no program name says nothing useful");
    assert!(crash_loop(&Facts::default()).is_none());
}

#[test]
fn the_recap_links_to_the_key_the_games_page_knows_not_the_stored_one() {
    let mut g = game_fact(false, None);
    g.record.key = "title:example-racer".into();
    g.key = "steam:7".into();
    let c = game_recap(&Facts { game: Some(&g), ..Default::default() }).unwrap();
    assert_eq!(c.page_arg.as_deref(), Some("game=steam:7"));
}

// ---- Version 12: restart, settings files left by updates, firmware ----

#[test]
fn the_restart_card_is_stronger_when_something_may_already_not_work() {
    use crate::updates::restart::Need;
    assert!(restart_needed(&Facts::default()).is_none());
    let mild = Need { parts: vec!["systemd"], kernel_gone: false, driver_differs: false };
    let bad = Need { parts: vec!["the kernel"], kernel_gone: true, driver_differs: false };
    let c = restart_needed(&Facts { restart: Some(&mild), ..Facts::default() }).unwrap();
    assert_eq!((c.severity, c.hide_days, c.can_hide_for_good, c.page, c.page_arg.as_deref()), (1, 30, true, "apps", Some("updates")));
    let c2 = restart_needed(&Facts { restart: Some(&bad), ..Facts::default() }).unwrap();
    assert_eq!((c2.severity, c2.hide_days, c2.can_hide_for_good), (2, 1, false));
    // Hidden while mild: the stronger case is told at once.
    let mut hidden = super::super::hide::Hidden::default();
    hidden.hide("restart_needed", false, 0, c.severity).unwrap();
    assert!(super::super::cards(&Facts { restart: Some(&mild), ..Facts::default() }, &hidden, 60).is_empty());
    assert_eq!(super::super::cards(&Facts { restart: Some(&bad), ..Facts::default() }, &hidden, 60).len(), 1);
    assert_eq!(super::super::cards(&Facts { restart: Some(&mild), ..Facts::default() }, &hidden, 30 * 86_400).len(), 1);
}

#[test]
fn the_settings_files_and_firmware_cards_need_their_facts() {
    assert!(settings_files(&Facts::default()).is_none() && firmware_update(&Facts::default()).is_none());
    assert_eq!(settings_files(&Facts { settings_files: Some(11), ..Facts::default() }).unwrap().text, "11 settings files are waiting after updates.");
    assert!(settings_files(&Facts { settings_files: Some(2), ..Facts::default() }).unwrap().why.contains("or set yours aside"));
    assert_eq!(settings_files(&Facts { settings_files: Some(1), ..Facts::default() }).unwrap().text, "1 settings file is waiting after updates.");
    let one = ["Example SSD".to_string()];
    let c = firmware_update(&Facts { firmware: Some(&one), ..Facts::default() }).unwrap();
    assert_eq!((c.text.as_str(), c.hide_days), ("A firmware update is waiting for Example SSD.", 30));
    let two = ["Example SSD".to_string(), "Example board".into()];
    assert_eq!(firmware_update(&Facts { firmware: Some(&two), ..Facts::default() }).unwrap().text, "Firmware updates are waiting for Example SSD and 1 more.");
    assert!(firmware_update(&Facts { firmware: Some(&[]), ..Facts::default() }).is_none());
}

#[test]
fn the_reminder_to_check_the_files_says_when_the_last_one_was_and_leaves_damage_to_its_own_card() {
    use crate::scrub::{Brief, Due};
    let at = |last, d: &[DriveHealth]| files_check(&Facts { files_due: Some(&Due { id: "vol".into(), last }), verdicts: Some(d), ..Default::default() }, NOW);
    let c = at(Some(NOW - 35 * DAY - 100), &[]).unwrap();
    assert_eq!(c.text, "The files on your main drive were last checked for damage 35 days ago.");
    assert_eq!((c.kind, c.page, c.button, c.hide_days, c.can_hide_for_good), ("files_check", "drives", "Open Drives", 30, true));
    assert!(c.why.contains("asks for your password") && c.copy.is_none());
    assert!(at(None, &[]).unwrap().text.contains("does not know when all the files on your main drive were last checked"));
    assert!(files_check(&Facts::default(), NOW).is_none(), "nothing known, no card");
    // Damage that was not looked into: that card leads. Another drive's damage, or one the owner has checked, does not hide this.
    let vol = |mut d: DriveHealth, v: &str| {
        d.files[0].volume = Some(v.into());
        d
    };
    assert!(at(None, &[vol(counted("a", Verdict::Healthy, 158, None), "vol")]).is_none());
    assert!(at(None, &[vol(counted("a", Verdict::Healthy, 158, None), "other")]).is_some());
    assert!(at(None, &[vol(counted("a", Verdict::Healthy, 158, Some((158, true))), "vol")]).is_some());
    // The damage card points at the button when there is one, and names no file.
    let mut d = counted("a", Verdict::Healthy, 158, None);
    d.files[0].command = None;
    d.files[0].check = Some(Brief { can: true, ..Default::default() });
    let why = |d: &DriveHealth| file_errors(&Facts { verdicts: Some(std::slice::from_ref(d)), ..Default::default() }).unwrap().why;
    assert!(why(&d).contains("has a button that checks every file") && why(&d).contains("I checked this drive"), "{}", why(&d));
    d.files[0].check = Some(Brief { can: true, places: 5, ..Default::default() });
    assert!(why(&d).contains("names the damaged files"), "{}", why(&d));
}
