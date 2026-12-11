use super::*;
use crate::history::{Point, METRICS};

const NOW: i64 = 1_800_000_000 - 1_800_000_000 % 86_400 + 12 * 3600; // noon, UTC
const DAY: i64 = 86_400;
const UTC: fn(i64) -> i64 = |_| 0;

/// A ten-minute point at `t` with the given readings: (load, temp) for the processor, optional graphics and drive.
fn point(t: i64, cpu: Option<(f32, f32)>, gpu: Option<(f32, f32)>, drive: Option<(f32, f32)>) -> Point {
    let mut v = [None; METRICS];
    if let Some((l, c)) = cpu {
        v[Metric::CpuLoad.index()] = Some((l, l));
        v[Metric::CpuTemp.index()] = Some((c, c));
    }
    if let Some((l, c)) = gpu {
        v[Metric::GpuLoad.index()] = Some((l, l));
        v[Metric::GpuTemp.index()] = Some((c, c));
    }
    if let Some((io, c)) = drive {
        v[Metric::DiskRead.index()] = Some((io, io));
        v[Metric::DiskWrite.index()] = Some((0.0, 0.0));
        v[Metric::DriveTemp.index()] = Some((c, c));
    }
    Point { t_s: t, v }
}

/// A whole day of points: `idle_n` idle processor points at `idle_c`, `load_n` loaded ones at `load_c`.
fn day_points(day_start: i64, idle_n: usize, idle_c: f32, load_n: usize, load_c: f32) -> Vec<Point> {
    let mut v = Vec::new();
    for i in 0..idle_n {
        v.push(point(day_start + i as i64 * 600, Some((3.0, idle_c)), None, None));
    }
    for i in 0..load_n {
        v.push(point(day_start + (idle_n + i) as i64 * 600, Some((80.0, load_c)), None, None));
    }
    v
}

fn day_fig(d: i64, idle: Option<f32>, load: Option<f32>) -> Day {
    Day { d, cpu: PartDay { idle: idle.map(|t| Fig { t, n: 20 }), load: load.map(|t| Fig { t, n: 20 }) }, ..Default::default() }
}

#[test]
fn a_day_gets_its_idle_and_load_medians_only_with_enough_points() {
    let start = (NOW / DAY - 3) * DAY;
    let mut pts = day_points(start, 20, 40.0, 5, 70.0);
    // an in-between reading (load 30) is used for neither
    pts.push(point(start + 30 * 600, Some((30.0, 99.0)), None, None));
    // the day after: too few idle points, enough load points
    pts.extend(day_points(start + DAY, 11, 41.0, 3, 72.0));
    // the first (cut) day of a ring that starts mid-day is left out: add a day that starts before the ring
    let days = days_from_points(&pts, NOW, &UTC);
    assert_eq!(days.len(), 2, "{days:?}");
    assert_eq!(days[0].d, NOW / DAY - 3);
    assert_eq!(days[0].cpu.idle, Some(Fig { t: 40.0, n: 20 }));
    assert_eq!(days[0].cpu.load, Some(Fig { t: 70.0, n: 5 }));
    assert_eq!(days[1].cpu.idle, None, "11 points is under two hours");
    assert_eq!(days[1].cpu.load, Some(Fig { t: 72.0, n: 3 }));
    assert_eq!(days[0].gpu, PartDay::default());
}

#[test]
fn today_and_the_cut_first_day_are_never_judged() {
    let first_day = (NOW / DAY - 2) * DAY;
    // the ring begins at noon of that day: the morning is missing
    let mut pts = day_points(first_day + 12 * 3600, 20, 40.0, 4, 70.0);
    pts.extend(day_points((NOW / DAY - 1) * DAY, 20, 41.0, 4, 71.0));
    pts.extend(day_points((NOW / DAY) * DAY, 20, 42.0, 4, 72.0)); // today
    let days = days_from_points(&pts, NOW, &UTC);
    assert_eq!(days.iter().map(|d| d.d).collect::<Vec<_>>(), vec![NOW / DAY - 1]);
    assert!(days_from_points(&[], NOW, &UTC).is_empty());
}

#[test]
fn the_drive_and_graphics_card_are_judged_by_their_own_busy_readings() {
    let start = (NOW / DAY - 2) * DAY;
    let mut pts = Vec::new();
    for i in 0..30 {
        let t = start + i * 600;
        pts.push(point(t, None, Some((1.0, 35.0)), Some((100.0, 30.0))));
    }
    for i in 30..34 {
        pts.push(point(start + i * 600, None, Some((95.0, 70.0)), Some((60.0 * 1_048_576.0, 48.0))));
    }
    let d = &days_from_points(&pts, NOW, &UTC)[0];
    assert_eq!((d.gpu.idle.unwrap().t, d.gpu.load.unwrap().t), (35.0, 70.0));
    assert_eq!((d.drive.idle.unwrap().t, d.drive.load.unwrap().t), (30.0, 48.0));
    assert_eq!(d.cpu, PartDay::default(), "no processor readings");
}

/// `n` days, ending the day before `today`, all with the same figures.
fn history(today: i64, n: i64, idle: f32, load: f32) -> Vec<Day> {
    (1..=n).map(|i| day_fig(today - i, Some(idle), Some(load))).collect()
}

#[test]
fn a_part_that_runs_six_degrees_warmer_than_three_weeks_ago_is_a_drift() {
    let today = NOW / DAY;
    let mut days = history(today, 35, 40.0, 70.0);
    for d in days.iter_mut().filter(|d| d.d >= today - 7) {
        d.cpu.idle = Some(Fig { t: 46.0, n: 20 });
        d.cpu.load = Some(Fig { t: 75.9, n: 20 });
    }
    let found = drifts(&days, today);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].part, found[0].kind, found[0].now, found[0].then), (Part::Cpu, Kind::Idle, 46.0, 40.0));
    // 5.9 degrees under load is under the line
    assert!(fact(&days, today).judged);
}

#[test]
fn nothing_is_said_before_fourteen_days_or_when_a_window_is_thin() {
    let today = NOW / DAY;
    let mut days = history(today, 13, 40.0, 70.0);
    for d in &mut days {
        d.cpu.idle = Some(Fig { t: 60.0, n: 20 });
    }
    assert!(drifts(&days, today).is_empty(), "13 days is not enough");
    assert!(!fact(&days, today).judged);
    // 35 days, but the earlier window (22 to 28 days ago) has only two days with a figure
    let mut thin = history(today, 35, 40.0, 70.0);
    for d in thin.iter_mut().filter(|d| d.d >= today - 7) {
        d.cpu.idle = Some(Fig { t: 60.0, n: 20 });
    }
    thin.retain(|d| !(today - 28..=today - 22).contains(&d.d) || d.d >= today - 23);
    assert!(drifts(&thin, today).is_empty());
    assert!(!fact(&thin, today).judged, "no verdict: the older comparison may speak");
    // a drive with only a few days of figures is not judged even when the processor is
    let mut mixed = history(today, 35, 40.0, 70.0);
    for d in mixed.iter_mut() {
        d.drive.idle = (d.d >= today - 5).then_some(Fig { t: 90.0, n: 20 });
        if d.d >= today - 7 {
            d.cpu.idle = Some(Fig { t: 47.0, n: 20 });
        }
    }
    let f = drifts(&mixed, today);
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].part, Part::Cpu);
}

#[test]
fn a_cooler_machine_or_a_small_rise_says_nothing_and_a_median_ignores_one_hot_day() {
    let today = NOW / DAY;
    let mut days = history(today, 35, 40.0, 70.0);
    for d in days.iter_mut().filter(|d| d.d >= today - 7) {
        d.cpu.idle = Some(Fig { t: 30.0, n: 20 });
    }
    assert!(drifts(&days, today).is_empty());
    let mut one = history(today, 35, 40.0, 70.0);
    one.iter_mut().find(|d| d.d == today - 1).unwrap().cpu.idle = Some(Fig { t: 90.0, n: 20 });
    assert!(drifts(&one, today).is_empty(), "one hot afternoon is not a drift");
}

#[test]
fn the_page_shows_figures_only_once_fourteen_days_are_known() {
    let today = NOW / DAY;
    let v = view(&history(today, 10, 41.0, 71.0), today);
    assert_eq!(v.parts.len(), 1);
    assert_eq!((v.parts[0].days, v.parts[0].typical.clone(), v.need_days), (10, None, 14));
    let v = view(&history(today, 20, 41.0, 71.0), today);
    assert_eq!(v.parts[0].typical, Some(Typical { idle: Some(41.0), load: Some(71.0) }));
    assert!(view(&[], today).parts.is_empty());
}

#[test]
fn the_words_name_the_part_both_figures_and_the_causes_without_choosing() {
    let t = drift_text(&[Drift { part: Part::Cpu, kind: Kind::Idle, now: 47.4, then: 40.0 }, Drift { part: Part::Gpu, kind: Kind::Load, now: 80.0, then: 72.0 }]).unwrap();
    for want in ["processor", "47 °C", "idle", "40 °C", "three weeks ago", "7 °C warmer", "graphics card under load", "dust", "fan", "room", "thermal paste", "cannot tell which"] {
        assert!(t.to_lowercase().contains(&want.to_lowercase()), "{want}: {t}");
    }
    assert!(drift_text(&[]).is_none());
}

#[test]
fn a_drift_adds_one_event_when_it_starts_not_every_day_and_again_after_it_ends() {
    let today = NOW / DAY;
    let mut data = Data { days: history(today, 35, 40.0, 70.0), ..Default::default() };
    assert!(merge(&mut data, vec![], NOW, &UTC).is_empty());
    for d in data.days.iter_mut().filter(|d| d.d >= today - 7) {
        d.cpu.idle = Some(Fig { t: 48.0, n: 20 });
    }
    let fresh = merge(&mut data, vec![], NOW, &UTC);
    assert_eq!(fresh.len(), 1);
    assert_eq!((fresh[0].t, fresh[0].part, fresh[0].kind), (NOW, Part::Cpu, Kind::Idle));
    assert!(merge(&mut data, vec![], NOW + 3600, &UTC).is_empty(), "already flagged");
    assert_eq!(data.events.len(), 1);
    // it clears, then comes back: a new event
    for d in data.days.iter_mut().filter(|d| d.d >= today - 7) {
        d.cpu.idle = Some(Fig { t: 40.0, n: 20 });
    }
    assert!(merge(&mut data, vec![], NOW + 7200, &UTC).is_empty());
    assert!(data.flagged.is_empty());
    for d in data.days.iter_mut().filter(|d| d.d >= today - 7) {
        d.cpu.idle = Some(Fig { t: 49.0, n: 20 });
    }
    assert_eq!(merge(&mut data, vec![], NOW + 9000, &UTC).len(), 1);
    assert_eq!(data.events.len(), 2);
}

#[test]
fn a_kept_day_is_never_replaced_and_a_year_is_the_most_kept() {
    let today = NOW / DAY;
    let mut data = Data { days: vec![day_fig(today - 1, Some(40.0), None), day_fig(today - 400, Some(40.0), None)], ..Default::default() };
    merge(&mut data, vec![day_fig(today - 1, Some(99.0), None), day_fig(today - 2, Some(41.0), None)], NOW, &UTC);
    assert_eq!(data.days.len(), 2, "the day over a year old is gone");
    assert_eq!(data.days.iter().find(|d| d.d == today - 1).unwrap().cpu.idle.unwrap().t, 40.0);
}

#[test]
fn the_file_is_private_bounded_and_survives_damage_and_old_shapes() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("s").join(FILE);
    let today = NOW / DAY;
    let tb = TempBase::open(f.clone(), NOW);
    let pts = day_points((today - 1) * DAY, 20, 40.0, 4, 70.0);
    assert!(tb.run(&pts, NOW, &UTC).is_empty());
    assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
    let again = TempBase::open(f.clone(), NOW);
    assert_eq!(again.lock().days.len(), 1);
    // nothing new: no rewrite needed (the file's time does not change)
    let before = std::fs::metadata(&f).unwrap().modified().unwrap();
    again.run(&pts, NOW, &UTC);
    assert_eq!(std::fs::metadata(&f).unwrap().modified().unwrap(), before);
    for bad in ["{ not json", "[]", "", "{\"days\": 5}", "{\"days\":[{\"d\":\"x\"}]}"] {
        std::fs::write(&f, bad).unwrap();
        assert!(load(&f, NOW).days.is_empty(), "{bad}");
    }
    std::fs::write(&f, "{\"days\":[{\"d\":1}],\"extra\":true}").unwrap();
    assert!(load(&f, NOW).days.is_empty(), "a day long ago is dropped, an unknown field is ignored");
    std::fs::write(&f, vec![b'x'; 2 * 1024 * 1024]).unwrap();
    assert!(load(&f, NOW).days.is_empty());
}

#[test]
fn the_pass_runs_on_a_worker_after_the_first_wait_every_six_hours_and_not_while_told_to_skip() {
    let dir = tempfile::tempdir().unwrap();
    let mut tb = TempBase::open(dir.path().join(FILE), NOW);
    tb.off = UTC;
    let tb = Arc::new(tb);
    let pts = || day_points((NOW / DAY - 1) * DAY, 20, 40.0, 4, 70.0);
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let c = calls.clone();
    let mk = move || {
        c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        pts()
    };
    tb.tick(mk.clone(), NOW, || false);
    tb.tick(mk.clone(), NOW + 100, || false);
    tb.wait_idle();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0, "wait three minutes after the start");
    tb.tick(mk.clone(), NOW + FIRST_CHECK_S, || true);
    tb.wait_idle();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0, "told to skip: nothing runs");
    tb.tick(mk.clone(), NOW + FIRST_CHECK_S + 1, || false);
    tb.wait_idle();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1, "the skipped turn was kept");
    assert_eq!(tb.lock().days.len(), 1);
    tb.tick(mk.clone(), NOW + FIRST_CHECK_S + 2 + CHECK_EVERY_S - 10, || false);
    tb.wait_idle();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    tb.tick(mk, NOW + FIRST_CHECK_S + 1 + CHECK_EVERY_S, || false);
    tb.wait_idle();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[test]
fn the_module_reads_no_command_and_holds_no_lock_while_writing() {
    let src = include_str!("mod.rs");
    let code = src.split("#[cfg(test)]\nmod tests;").next().unwrap();
    for banned in ["Runner", "Command::new", "notify", "AlertHub"] {
        assert!(!code.lines().filter(|l| !l.trim_start().starts_with("//")).any(|l| l.contains(banned)), "{banned}");
    }
    // `run` copies the data, works, writes, and only then takes the lock again to store the result.
    let run = code.split("pub fn run").nth(1).unwrap();
    assert!(run.find("save(&self.path").unwrap() < run.find("*self.lock() = copy").unwrap());
}

#[test]
fn under_load_is_a_narrow_band_so_a_half_busy_day_is_not_compared_with_a_flat_out_one() {
    let start = (NOW / DAY - 3) * DAY;
    let mut pts = Vec::new();
    // five points at 55 % (the old line was 50): not load. Five at 75 %: load.
    for i in 0..5 {
        pts.push(point(start + i * 600, Some((55.0, 60.0)), None, None));
    }
    for i in 5..10 {
        pts.push(point(start + i * 600, Some((75.0, 80.0)), None, None));
    }
    for i in 10..30 {
        pts.push(point(start + i * 600, Some((3.0, 40.0)), None, None));
    }
    let days = days_from_points(&pts, NOW, &UTC);
    assert_eq!(days[0].cpu.load, Some(Fig { t: 80.0, n: 5 }), "only the 75 % points count: {days:?}");
    assert_eq!((CPU_LOAD_FROM, GPU_LOAD_FROM), (70.0, 70.0));
}

#[test]
fn each_window_needs_five_days_for_the_idle_rule_and_for_the_load_rule() {
    let today = NOW / DAY;
    let make = |recent_days: i64, kind_idle: bool| {
        let mut days = history(today, 35, 40.0, 75.0);
        for d in days.iter_mut().filter(|d| d.d >= today - 7) {
            if kind_idle { d.cpu.idle = Some(Fig { t: 48.0, n: 20 }) } else { d.cpu.load = Some(Fig { t: 84.0, n: 20 }) }
        }
        // thin the recent window to `recent_days` days with a figure of that kind
        let mut kept = 0;
        for d in days.iter_mut().filter(|d| d.d >= today - 7) {
            kept += 1;
            if kept > recent_days {
                if kind_idle { d.cpu.idle = None } else { d.cpu.load = None }
            }
        }
        days
    };
    assert_eq!(drifts(&make(5, true), today).len(), 1, "five idle days in the recent window");
    assert!(drifts(&make(4, true), today).is_empty(), "four idle days say too little");
    assert_eq!(drifts(&make(5, false), today).len(), 1, "five load days");
    assert!(drifts(&make(4, false), today).is_empty(), "four load days");
    // the earlier window too
    let mut early = history(today, 35, 40.0, 75.0);
    for d in early.iter_mut() {
        if d.d >= today - 7 {
            d.cpu.idle = Some(Fig { t: 48.0, n: 20 });
        }
        if (today - 28..=today - 22).contains(&d.d) && d.d < today - 25 {
            d.cpu.idle = None;
        }
    }
    assert!(drifts(&early, today).is_empty(), "four earlier days");
}

#[test]
fn a_file_made_with_the_wide_load_band_loses_its_load_figures_but_keeps_idle() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(FILE);
    let today = NOW / DAY;
    let old = Data { days: vec![day_fig(today - 3, Some(41.0), Some(70.0)), day_fig(today - 2, None, Some(66.0))], rule: 0, ..Default::default() };
    std::fs::write(&f, serde_json::to_vec(&old).unwrap()).unwrap();
    let d = load(&f, NOW);
    assert_eq!(d.rule, RULE);
    assert_eq!(d.days.len(), 1, "a day that only had a load figure is gone");
    assert_eq!((d.days[0].cpu.idle, d.days[0].cpu.load), (Some(Fig { t: 41.0, n: 20 }), None));
}

#[test]
fn the_card_says_plainly_that_a_change_of_season_can_cause_it() {
    let b = crate::tempbase::Fact { judged: true, drifts: vec![Drift { part: Part::Cpu, kind: Kind::Idle, now: 48.0, then: 41.0 }] };
    let f = crate::advice::Facts { baseline: Some(&b), ..Default::default() };
    let c = crate::advice::rules::temp_trend(&f).unwrap();
    for w in ["false alarm", "season", "70 per cent", "five"] {
        assert!(c.why.contains(w), "{w}: {}", c.why);
    }
}

#[test]
fn fresh_data_carries_the_current_rule_so_load_figures_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(FILE);
    assert_eq!(load(&f, NOW).rule, RULE, "no file yet");
    std::fs::write(&f, "{ broken").unwrap();
    assert_eq!(load(&f, NOW).rule, RULE, "a damaged file starts fresh");
    std::fs::remove_file(&f).unwrap();
    let tb = TempBase::open(f.clone(), NOW);
    let start = (NOW / DAY - 3) * DAY;
    let pts = day_points(start, 20, 40.0, 5, 80.0);
    tb.run(&pts, NOW, &UTC);
    let saved = load(&f, NOW);
    assert_eq!(saved.rule, RULE);
    assert_eq!(saved.days[0].cpu.load, Some(Fig { t: 80.0, n: 5 }));
    let again = TempBase::open(f.clone(), NOW);
    assert_eq!(again.lock().days[0].cpu.load, Some(Fig { t: 80.0, n: 5 }), "a restart keeps the load figures");
}

#[test]
fn an_old_rule_file_is_dropped_once_written_and_not_dropped_again() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(FILE);
    let today = NOW / DAY;
    let old = Data { days: vec![day_fig(today - 3, Some(41.0), Some(70.0))], rule: 0, ..Default::default() };
    std::fs::write(&f, serde_json::to_vec(&old).unwrap()).unwrap();
    let _first = TempBase::open(f.clone(), NOW);
    let on_disk: Data = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    assert_eq!(on_disk.rule, RULE, "written at once");
    assert_eq!(on_disk.days[0].cpu.load, None);
    // a new load figure is then added under the new rule and survives the next start
    let mut d = on_disk;
    d.days[0].cpu.load = Some(Fig { t: 82.0, n: 6 });
    std::fs::write(&f, serde_json::to_vec(&d).unwrap()).unwrap();
    let second = TempBase::open(f.clone(), NOW);
    assert_eq!(second.lock().days[0].cpu.load, Some(Fig { t: 82.0, n: 6 }), "not dropped again");
}
