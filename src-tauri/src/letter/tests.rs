use super::months::days_from_civil;
use super::store::*;
use super::*;
use crate::tempbase::PartDay;

const UTC: fn(i64) -> i64 = |_| 0;
const NOW: i64 = 20_790 * 86_400 + 3600; // 3 December 2026

fn nov_day(d: u32) -> i64 {
    days_from_civil(2026, 11, d)
}

fn game(name: &str, key: &str, day: u32, hours: i64) -> Line {
    Line { key: key.into(), name: name.into(), start_s: nov_day(day) * 86_400 + 40_000, duration_s: hours * 3600, ..Default::default() }
}

fn temp_day(day: u32, cpu_load: Option<f32>, gpu_load: Option<f32>) -> Day {
    let fig = |t: Option<f32>| t.map(|t| Fig { t, n: 20 });
    Day { d: nov_day(day), cpu: PartDay { load: fig(cpu_load), idle: None }, gpu: PartDay { load: fig(gpu_load), idle: None }, drive: PartDay::default() }
}

fn ev(t: i64, kind: &str, title: &str) -> Event {
    Event { t, kind: kind.into(), title: title.into(), ..Default::default() }
}

fn full() -> Inputs {
    Inputs {
        lines: (1..=10).map(|d| game(if d % 2 == 0 { "Example Racer" } else { "Example Puzzle" }, if d % 2 == 0 { "steam:1" } else { "steam:2" }, d, 2)).chain([game("Example Adventure", "steam:3", 11, 1), game("Example Strategy", "steam:4", 12, 1), game("Other", "steam:5", 13, 1)]).collect(),
        days: vec![temp_day(3, Some(70.0), Some(60.0)), temp_day(9, Some(74.0), Some(81.5)), temp_day(20, Some(76.0), None)],
        free: vec![FreeDay { d: nov_day(1), free: 400_000_000_000 }, FreeDay { d: nov_day(15), free: 390_000_000_000 }, FreeDay { d: nov_day(29), free: 350_000_000_000 }],
        events: Some(vec![ev(nov_day(5) * 86_400, "updates", "Updated 3 packages"), ev(nov_day(6) * 86_400, "updates", "Updated 40 packages, installed 2 packages"), ev(nov_day(7) * 86_400, "crashes", "example crashed"), ev(nov_day(8) * 86_400, "apps", "New app: Example"), ev(nov_day(9) * 86_400, "power", "Back on after 9 h")]),
        updates: Some(2),
        alerts: Some(4),
        crashes: Some(1),
    }
}

fn letter(inp: &Inputs) -> Letter {
    match build(2026, 11, inp, &UTC, NOW) {
        Outcome::Letter(l) => *l,
        o => panic!("{o:?}"),
    }
}

#[test]
fn a_full_month_gives_every_line() {
    let l = letter(&full());
    assert_eq!((l.id.as_str(), l.year, l.month), ("2026-11", 2026, 11));
    assert_eq!(l.hours, Some(23.0));
    let top = l.top_games.unwrap();
    assert_eq!(top.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Example Racer", "Example Puzzle", "Example Adventure"], "three games, the most hours first, a tie by key");
    assert_eq!((top[0].hours, top[1].hours), (10.0, 10.0));
    let h = l.hottest.unwrap();
    assert_eq!((h.part.as_str(), h.when.as_str(), h.temp_c, h.day_start_s), ("graphics card", "under load", 81.5, nov_day(9) * 86_400));
    let d = l.drive.unwrap();
    assert_eq!((d.start_free_bytes, d.end_free_bytes), (400_000_000_000, 350_000_000_000));
    assert_eq!((l.updates, l.alerts, l.crashes), (Some(2), Some(4), Some(1)));
    let big: Vec<String> = l.biggest.unwrap().into_iter().map(|e| e.title).collect();
    assert_eq!(big, ["Updated 40 packages, installed 2 packages", "example crashed", "Updated 3 packages"], "off periods are not chosen; a big update outweighs a crash, a crash outweighs a small update");
    assert!(!l.incomplete);
    assert!(l.weeks.unwrap().iter().map(|w| w.hours).sum::<f32>() > 22.9);
}

#[test]
fn a_change_of_free_space_weighs_by_its_size_not_by_its_number() {
    let w = |title: &str| weight(&ev(0, "drive", title));
    let fell = |size: &str| w(&format!("Free space on the main drive fell by about {size}"));
    assert!(fell("1.18 TB") > fell("9 GB") && fell("9 GB") > fell("1.2 GB") && fell("63.3 GB") > fell("9.95 GB"));
    assert!(fell("5.10 GB") > fell("900 MB"));
    // Everything else is counted as before.
    assert_eq!(weight(&ev(0, "updates", "Updated 40 packages, installed 2 packages")) - weight(&ev(0, "updates", "Updated 3 packages")), 37);
    assert_eq!(weight(&ev(0, "crashes", "example crashed")), 70);
    assert_eq!((weight(&ev(0, "services", "Example session 1234 started failing")), weight(&ev(0, "services", "7 services started failing"))), (80, 87));
    assert_eq!(weight(&ev(0, "power", "Back on after 9 h")), 0);
}

#[test]
fn a_missing_source_is_left_out_and_never_zero() {
    let mut inp = full();
    inp.free.clear();
    inp.alerts = None;
    inp.events = None;
    inp.days.clear();
    let l = letter(&inp);
    assert!(l.drive.is_none() && l.alerts.is_none() && l.biggest.is_none() && l.hottest.is_none());
    assert_eq!(l.updates, Some(2));
    assert!(l.incomplete);
    assert!(INCOMPLETE.contains("Some figures were not kept for this month"));
    // Games that were not being kept yet (the log starts after the month) are unknown, not "0 hours".
    let mut late = full();
    late.lines = vec![Line { start_s: NOW, duration_s: 3600, key: "steam:1".into(), name: "Later".into(), ..Default::default() }];
    late.days = (1..=8).map(|d| temp_day(d, Some(60.0), None)).collect();
    let l = letter(&late);
    assert_eq!((l.hours, l.top_games.clone(), l.weeks.clone()), (None, None, None));
    assert!(l.incomplete);
    // A real month with no play, in a log that already existed, is a true zero.
    let mut idle = full();
    idle.lines = vec![Line { start_s: nov_day(1) * 86_400 - 5 * 86_400, duration_s: 3600, key: "steam:1".into(), name: "Old".into(), ..Default::default() }];
    idle.days = (1..=8).map(|d| temp_day(d, Some(60.0), None)).collect();
    let l = letter(&idle);
    assert_eq!(l.hours, Some(0.0));
    assert_eq!(l.top_games, Some(vec![]));
}

#[test]
fn under_seven_days_of_data_gives_no_letter() {
    let mut inp = Inputs { lines: (1..=6).map(|d| game("A", "steam:1", d, 1)).collect(), ..Default::default() };
    assert_eq!(build(2026, 11, &inp, &UTC, NOW), Outcome::NotEnough(6));
    // Several sources on the same day count once; sessions of another month do not count.
    inp.days = vec![temp_day(1, Some(60.0), None), temp_day(2, Some(60.0), None)];
    inp.lines.push(Line { start_s: days_from_civil(2026, 10, 30) * 86_400, duration_s: 3600, key: "steam:1".into(), name: "A".into(), ..Default::default() });
    assert_eq!(build(2026, 11, &inp, &UTC, NOW), Outcome::NotEnough(6));
    inp.free.push(FreeDay { d: nov_day(20), free: 1 });
    assert!(matches!(build(2026, 11, &inp, &UTC, NOW), Outcome::Letter(l) if l.data_days == 7));
    // a day with no figure at all does not count
    let blank = Inputs { days: (1..=9).map(|d| temp_day(d, None, None)).collect(), ..Default::default() };
    assert_eq!(build(2026, 11, &blank, &UTC, NOW), Outcome::NotEnough(0));
}

#[test]
fn drive_needs_two_different_days_and_the_hottest_day_ties_go_to_the_earlier() {
    let f = |d: u32, v: u64| FreeDay { d: nov_day(d), free: v };
    let (a, b) = (nov_day(1), nov_day(30));
    assert!(drive_change(&[f(5, 1)], a, b, &UTC).is_none());
    assert!(drive_change(&[f(5, 1), f(5, 2)], a, b, &UTC).is_none());
    assert!(drive_change(&[f(5, 1), FreeDay { d: nov_day(30) + 3, free: 2 }], a, b, &UTC).is_none(), "a reading from December is not November's");
    let d = drive_change(&[f(29, 9), f(2, 5), f(10, 7)], a, b, &UTC).unwrap();
    assert_eq!((d.start_free_bytes, d.end_free_bytes), (5, 9));
    assert!(drive_change(&[f(4, 5), f(29, 9)], a, b, &UTC).is_none(), "the first reading is not from the start of the month");
    assert!(drive_change(&[f(2, 5), f(27, 9)], a, b, &UTC).is_none(), "the last reading is not from the end of the month");
    assert!(drive_change(&[f(3, 5), f(28, 9)], a, b, &UTC).is_some(), "day 3 and day 28 are still the edges");
    // a letter whose readings are too far from the ends leaves the line out and says so
    let mut inp = full();
    inp.free = vec![f(10, 5), f(20, 9)];
    let l = letter(&inp);
    assert!(l.drive.is_none() && l.incomplete);
    let days = vec![temp_day(12, Some(80.0), None), temp_day(4, Some(80.0), None)];
    assert_eq!(hottest_day(&days, a, b, &UTC).unwrap().day_start_s, nov_day(4) * 86_400);
    assert!(hottest_day(&[], a, b, &UTC).is_none());
    // like with like: a hot idle figure does not beat a load figure
    let mixed = vec![Day { d: nov_day(2), cpu: PartDay { idle: Some(Fig { t: 90.0, n: 20 }), load: None }, ..Default::default() }, temp_day(5, None, Some(70.0))];
    let h = hottest_day(&mixed, a, b, &UTC).unwrap();
    assert_eq!((h.when.as_str(), h.part.as_str(), h.temp_c), ("under load", "graphics card", 70.0));
    // the idle figure is used only when there is no load figure
    let idle_only = Day { d: nov_day(2), cpu: PartDay { idle: Some(Fig { t: 45.0, n: 20 }), load: None }, ..Default::default() };
    let h = hottest_day(&[idle_only], a, b, &UTC).unwrap();
    assert_eq!((h.when.as_str(), h.part.as_str()), ("idle", "processor"));
}

#[test]
fn the_month_across_a_clock_change_counts_every_local_day() {
    let change = days_from_civil(2026, 10, 25) * 86_400 + 3600;
    let eu = move |t: i64| if t < change { 7200 } else { 3600 };
    // a session at 23:30 local on 31 October belongs to October, one at 00:30 on 1 November to November
    let (_, nov_start) = month_bounds(2026, 10, &eu);
    let late_oct = Line { key: "a".into(), name: "A".into(), start_s: nov_start - 1800, duration_s: 3600, ..Default::default() };
    let early_nov = Line { start_s: nov_start + 1800, ..late_oct.clone() };
    let mut inp = Inputs { lines: vec![late_oct, early_nov], ..Default::default() };
    inp.free = (1..=9).map(|d| FreeDay { d: days_from_civil(2026, 11, d), free: 1 }).collect();
    let Outcome::Letter(l) = build(2026, 11, &inp, &eu, NOW) else { panic!() };
    assert_eq!(l.hours, Some(1.0), "only the session after local midnight");
}

fn tmp() -> (tempfile::TempDir, Letters) {
    let d = tempfile::tempdir().unwrap();
    let l = Letters::new(d.path());
    (d, l)
}

#[test]
fn letters_are_saved_listed_opened_and_put_away() {
    let (dir, s) = tmp();
    assert!(s.list().is_empty());
    let nov = letter(&full());
    s.save(&nov).unwrap();
    let mut oct = nov.clone();
    (oct.id, oct.month) = ("2026-10".into(), 10);
    s.save(&oct).unwrap();
    let list = s.list();
    assert_eq!(list.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["2026-11", "2026-10"], "newest first");
    assert_eq!(list[0].name, "November");
    assert_eq!(card_of(&list).unwrap().id, "2026-11");
    s.dismiss("2026-11").unwrap();
    assert_eq!(card_of(&s.list()).unwrap().id, "2026-10", "put away for good for that month");
    s.mark_opened("2026-10").unwrap();
    assert!(card_of(&s.list()).is_none());
    assert_eq!(s.list().len(), 2, "put-away letters stay in the list");
    assert_eq!(s.load("2026-11").unwrap(), nov);
    // a letter is written once
    let mut other = nov.clone();
    other.hours = Some(99.0);
    s.save(&other).unwrap();
    assert_eq!(s.load("2026-11").unwrap().hours, Some(23.0));
    // private file
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(dir.path().join("letters/2026-11.json")).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn ids_are_checked_and_damaged_files_are_skipped() {
    let (dir, s) = tmp();
    assert!(s.load("../../etc/passwd").is_none());
    assert!(s.mark_opened("../x").is_err() && s.dismiss("2026-13").is_err());
    let mut l = letter(&full());
    s.save(&l).unwrap();
    std::fs::write(dir.path().join("letters/2026-09.json"), b"{ damaged").unwrap();
    std::fs::write(dir.path().join("letters/notes.json"), b"{}").unwrap();
    std::fs::write(dir.path().join("letters/2026-08.json"), serde_json::to_vec(&Letter { id: "2026-07".into(), month: 7, ..Default::default() }).unwrap()).unwrap();
    assert_eq!(s.list().iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["2026-11"], "damaged, foreign and mislabelled files are not listed");
    std::fs::write(dir.path().join("letters/seen.json"), b"nonsense").unwrap();
    assert_eq!(s.seen(), Seen::default());
    l.hours = None;
    assert!(s.list().len() == 1);
}

#[test]
fn a_month_that_was_tried_is_not_tried_again() {
    let (_d, s) = tmp();
    s.mark_tried("2026-11").unwrap();
    s.mark_tried("2026-11").unwrap();
    assert_eq!(s.seen().tried, ["2026-11"]);
    let have = s.ids();
    assert_eq!(month_to_build(NOW, &UTC, &have, &s.seen().tried), None);
}

#[test]
fn the_ledger_notes_one_reading_a_day_and_survives_a_restart() {
    let d = tempfile::tempdir().unwrap();
    let l = Ledger::open(d.path());
    let body = l.note(100, 5, 0).expect("the first reading of a day is kept");
    assert!(l.note(100, 6, 0).is_none(), "one a day");
    assert!(l.note(99, 6, 0).is_none(), "an earlier day (the clock went back) is not added");
    crate::history::ring::save_bytes(l.path(), &body).unwrap();
    let again = Ledger::open(d.path());
    assert_eq!(again.days(), vec![FreeDay { d: 100, free: 5 }]);
    assert!(again.note(100, 9, 0).is_none());
    assert!(again.note(101, 9, 0).is_some());
    assert_eq!(again.days().len(), 2);
}

#[test]
fn the_old_day_list_is_brought_over_once_and_left_as_it_was_also_after_going_back_and_forth() {
    let d = tempfile::tempdir().unwrap();
    let old = d.path().join(OLD_DAYS_FILE);
    let before = br#"{"days":[{"d":100,"free":500},{"d":101,"free":30}]}"#;
    std::fs::write(&old, before).unwrap();
    let l = Ledger::open(d.path());
    let body = l.note(102, 440, 50).unwrap();
    let brought = vec![FreeDay { d: 100, free: 450 }, FreeDay { d: 101, free: 0 }, FreeDay { d: 102, free: 440 }];
    assert_eq!(l.days(), brought);
    // Closed before it was written: the next run brings the untouched old list over again, from the start.
    let l = Ledger::open(d.path());
    assert_eq!(l.note(102, 440, 50).as_deref(), Some(body.as_slice()));
    crate::history::ring::save_bytes(l.path(), &body).unwrap();
    assert_eq!(std::fs::read(&old).unwrap(), before, "the old version still finds its own list");
    // The old version runs for a while and notes a day its own way; then this one again.
    std::fs::write(&old, br#"{"days":[{"d":100,"free":500},{"d":101,"free":30},{"d":103,"free":480}]}"#).unwrap();
    let again = Ledger::open(d.path());
    assert_eq!(again.days(), brought, "nothing is brought over twice");
    again.note(104, 430, 50).unwrap();
    assert_eq!(again.days()[..3], brought[..]);
    assert_eq!(again.days().len(), 4);
}

#[test]
fn the_module_never_notifies_or_plays_anything() {
    let dir = env!("CARGO_MANIFEST_DIR");
    for f in ["mod.rs", "store.rs", "months.rs"] {
        let src = std::fs::read_to_string(format!("{dir}/src/letter/{f}")).unwrap();
        let code: String = src.split("#[cfg(test)]").next().unwrap().lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
        for bad in ["notify", "sound", "tray", "Command::new", "emit("] {
            assert!(!code.contains(bad), "{f} mentions {bad}");
        }
    }
}

// ---- trying again after a failure ----

fn fail() -> std::io::Result<()> {
    Err(std::io::Error::other("disk full"))
}

fn december_3() -> i64 {
    NOW
}

#[test]
fn a_failed_save_is_retried_later_and_the_letter_comes() {
    let (_d, s) = tmp();
    let calls = std::cell::Cell::new(0);
    let inputs = |_, _| {
        calls.set(calls.get() + 1);
        full()
    };
    ensure(&s, december_3(), 1000, &UTC, inputs, |_| fail());
    assert_eq!(calls.get(), 1);
    assert!(s.ids().is_empty());
    assert!(s.seen().tried.is_empty(), "a failure never marks the month as tried");
    // later (after the wait) the save works
    ensure(&s, december_3(), 1000 + RETRY_AFTER_S, &UTC, inputs, |l| s.save(l));
    assert_eq!(calls.get(), 2);
    assert_eq!(s.ids(), ["2026-11"]);
    // done: nothing more is read
    ensure(&s, december_3(), 9999, &UTC, inputs, |l| s.save(l));
    assert_eq!(calls.get(), 2);
}

#[test]
fn the_wait_limits_the_retries_and_other_months_are_not_touched() {
    let (_d, s) = tmp();
    let calls = std::cell::Cell::new(0);
    let inputs = |_, _| {
        calls.set(calls.get() + 1);
        full()
    };
    ensure(&s, december_3(), 100, &UTC, inputs, |_| fail());
    for t in [101, 300, 100 + RETRY_AFTER_S - 1] {
        ensure(&s, december_3(), t, &UTC, inputs, |_| fail());
    }
    assert_eq!(calls.get(), 1, "no second try inside ten minutes");
    ensure(&s, december_3(), 100 + RETRY_AFTER_S, &UTC, inputs, |_| fail());
    assert_eq!(calls.get(), 2);
    assert!(s.may_try("2026-10", 101), "another month has no wait of its own");
    assert!(!s.may_try("2026-11", 101 + RETRY_AFTER_S), "the second failure started a new wait");
    // January asks for December's letter at once, whatever happened to November's
    let jan = days_from_civil(2027, 1, 2) * 86_400;
    ensure(&s, jan, 101, &UTC, inputs, |_| fail());
    assert_eq!(calls.get(), 3);
    // the monotonic clock going back does not lock a month out for good
    assert!(s.may_try("2026-11", 5));
}

#[test]
fn a_thin_month_is_done_once_and_a_failed_note_of_it_is_not() {
    let (_d, s) = tmp();
    let calls = std::cell::Cell::new(0);
    let thin = |_, _| {
        calls.set(calls.get() + 1);
        Inputs::default()
    };
    ensure(&s, december_3(), 1, &UTC, thin, |_| fail());
    assert!(s.seen().tried.is_empty(), "no data at all may be a store that could not be read: not final");
    ensure(&s, december_3(), 5000, &UTC, thin, |_| fail());
    assert_eq!(calls.get(), 2, "tried again after the waiting time");
    assert!(s.ids().is_empty());
}

#[test]
fn a_games_log_that_began_inside_the_month_says_from_when() {
    let l = letter(&full());
    assert_eq!(l.hours_since_s, None, "the log covers the whole month");
    let mut inp = full();
    inp.lines.retain(|g| g.start_s >= nov_day(10) * 86_400);
    let l = letter(&inp);
    assert_eq!(l.hours_since_s, Some(nov_day(10) * 86_400 + 40_000), "a partial first month is marked as partial");
}
