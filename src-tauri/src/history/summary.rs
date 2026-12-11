//! The plain lines under the graph, and the questions Advice asks. Everything
//! here is a pure function of the points (the ten-minute ones, a week at most).

use super::{Metric, Point};
use serde::{Deserialize, Serialize};

const DAY_S: i64 = 86_400;
/// Ten-minute points; used to turn "points above a level" into hours.
const STEP_S: f32 = 600.0;
/// How much of a span the baseline needs before it is taken.
pub const BASELINE_DAYS: i64 = 3;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hottest {
    pub metric: Metric,
    pub value: f32,
    pub at_s: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Busiest {
    /// Start of the hour (seconds since 1970); the window shows it in local time.
    pub start_s: i64,
    pub load: f32,
}

/// The typical temperatures of the first three full days of records, kept in a
/// small file of its own because the week ring forgets them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Baseline {
    pub cpu_temp: Option<f32>,
    pub gpu_temp: Option<f32>,
    pub from_s: i64,
    pub to_s: i64,
}

impl Baseline {
    /// From the first three days of `points`, once they cover that long and have a temperature.
    pub fn take(points: &[Point]) -> Option<Baseline> {
        let first = points.first()?.t_s;
        let to = first + BASELINE_DAYS * DAY_S;
        if points.last()?.t_s < to - STEP_S as i64 {
            return None;
        }
        let (cpu_temp, gpu_temp) = (typical(points, Metric::CpuTemp, first, to - 1), typical(points, Metric::GpuTemp, first, to - 1));
        (cpu_temp.is_some() || gpu_temp.is_some()).then_some(Baseline { cpu_temp, gpu_temp, from_s: first, to_s: to })
    }

    pub fn is_sane(&self, now_s: i64) -> bool {
        let ok = |t: Option<f32>| t.is_none_or(f32::is_finite);
        ok(self.cpu_temp) && ok(self.gpu_temp) && self.from_s < self.to_s && self.to_s <= now_s
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Comparison {
    pub metric: Metric,
    /// Typical value over the last day.
    pub now: f32,
    /// Typical value over the first three days on record.
    pub before: f32,
    /// The days the baseline was taken from.
    pub from_s: i64,
    pub to_s: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Summary {
    pub days: f32,
    pub hottest: Option<Hottest>,
    pub busiest_hour: Option<Busiest>,
    pub comparison: Option<Comparison>,
}

pub fn median(mut v: Vec<f32>) -> Option<f32> {
    v.retain(|x| x.is_finite());
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let m = v.len() / 2;
    Some(if v.len() % 2 == 1 { v[m] } else { (v[m - 1] + v[m]) / 2.0 })
}

pub fn covers_days(points: &[Point]) -> f32 {
    match (points.first(), points.last()) {
        (Some(a), Some(b)) if points.len() > 1 => (b.t_s - a.t_s) as f32 / DAY_S as f32,
        _ => 0.0,
    }
}

pub fn typical(points: &[Point], m: Metric, from_s: i64, to_s: i64) -> Option<f32> {
    median(points.iter().filter(|p| p.t_s >= from_s && p.t_s <= to_s).filter_map(|p| p.v[m.index()].map(|x| x.0)).collect())
}

pub fn hours_above(points: &[Point], m: Metric, level: f32, since_s: i64) -> f32 {
    let n = points.iter().filter(|p| p.t_s >= since_s).filter(|p| p.v[m.index()].is_some_and(|x| x.0 > level)).count();
    n as f32 * STEP_S / 3600.0
}

/// How many of the last `days` days (counted back from `now_s`) had real memory pressure: some ten-minute
/// point whose average "everything stuck waiting" share was at least the pressure level for `real`
/// (so it lasted ten minutes, not a blip).
pub fn pressure_days(points: &[Point], now_s: i64, days: i64) -> u32 {
    let mut seen = std::collections::BTreeSet::new();
    for p in points.iter().filter(|p| p.t_s <= now_s && now_s - p.t_s < days * DAY_S) {
        if p.v[Metric::MemFull.index()].is_some_and(|x| x.0 >= crate::sample::pressure::REAL_FULL_PCT) {
            seen.insert((now_s - p.t_s) / DAY_S);
        }
    }
    seen.len() as u32
}

fn hottest(points: &[Point]) -> Option<Hottest> {
    let mut best: Option<Hottest> = None;
    for p in points {
        for m in [Metric::CpuTemp, Metric::GpuTemp, Metric::DriveTemp] {
            if let Some((_, high)) = p.v[m.index()] {
                if high.is_finite() && best.as_ref().is_none_or(|b| high > b.value) {
                    best = Some(Hottest { metric: m, value: high, at_s: p.t_s });
                }
            }
        }
    }
    best
}

/// The hour with the highest average processor load; an hour needs at least
/// three readings (half an hour) to count.
fn busiest_hour(points: &[Point]) -> Option<Busiest> {
    let mut hours: Vec<(i64, f32, u32)> = Vec::new();
    for p in points {
        let Some((load, _)) = p.v[Metric::CpuLoad.index()] else { continue };
        let start = p.t_s - p.t_s.rem_euclid(3600);
        match hours.last_mut() {
            Some(h) if h.0 == start => {
                h.1 += load;
                h.2 += 1;
            }
            _ => hours.push((start, load, 1)),
        }
    }
    hours.into_iter().filter(|h| h.2 >= 3).map(|h| Busiest { start_s: h.0, load: h.1 / h.2 as f32 }).reduce(|a, b| if b.load > a.load { b } else { a })
}

/// None until a baseline exists.
fn comparison(points: &[Point], baseline: Option<&Baseline>) -> Option<Comparison> {
    let b = baseline?;
    let last = points.last()?.t_s;
    [(Metric::CpuTemp, b.cpu_temp), (Metric::GpuTemp, b.gpu_temp)].into_iter().find_map(|(m, before)| {
        let before = before?;
        let now = typical(points, m, last - DAY_S, last)?;
        Some(Comparison { metric: m, now, before, from_s: b.from_s, to_s: b.to_s })
    })
}

pub fn summarize(points: &[Point], baseline: Option<&Baseline>) -> Summary {
    Summary { days: covers_days(points), hottest: hottest(points), busiest_hour: busiest_hour(points), comparison: comparison(points, baseline) }
}

/// A day of readings before the weekly summary says anything.
pub const WEEK_READY_S: i64 = DAY_S;

/// The Overview's weekly card. Without a day of readings only `ready_in_hours` is meant to be read.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct WeekSummary {
    pub ready: bool,
    /// Whole hours still to go (at least 1) while `ready` is false.
    pub ready_in_hours: u32,
    pub hottest: Option<Hottest>,
    pub busiest_hour: Option<Busiest>,
    /// How much the main drive's free space changed between the first and the last reading
    /// (negative: less free space), in percentage points of the drive.
    pub free_change_pct: Option<f32>,
    /// The same in bytes, when the drive's size is known.
    pub free_change_bytes: Option<i64>,
    /// Alert lines in the action log over the week.
    pub alerts: u32,
    /// The alert count hit the most lines that are read, so there may be more.
    pub alerts_capped: bool,
    /// Time the PC was on over the covered span, in hours; gaps are not counted.
    pub hours_on: f32,
    /// How many days the readings cover.
    pub days: f32,
}

/// Time covered by readings: each unbroken run counts from its first reading to its last plus one step.
/// Neighbours more than 2.5 steps apart end a run.
pub fn covered_secs(points: &[Point], step_s: i64) -> i64 {
    let mut total = 0;
    let mut run_start: Option<i64> = None;
    let mut prev = 0;
    for p in points {
        match run_start {
            Some(_) if (p.t_s - prev) as f64 <= step_s as f64 * 2.5 => {}
            Some(a) => {
                total += prev - a + step_s;
                run_start = Some(p.t_s);
            }
            None => run_start = Some(p.t_s),
        }
        prev = p.t_s;
    }
    if let Some(a) = run_start {
        total += prev - a + step_s;
    }
    total
}

fn free_change(points: &[Point], main_total_bytes: Option<u64>) -> (Option<f32>, Option<i64>) {
    let used = |p: &&Point| p.v[Metric::MainDriveUsed.index()].map(|x| x.0).filter(|x| x.is_finite());
    let (Some(first), Some(last)) = (points.iter().find_map(|p| used(&p)), points.iter().rev().find_map(|p| used(&p))) else { return (None, None) };
    let pct = first - last; // used went down: free space went up
    let bytes = main_total_bytes.map(|t| (f64::from(pct) / 100.0 * t as f64).round() as i64);
    (Some(pct), bytes)
}

/// Pure: the weekly card from the week's points, the drive's size, and the alert lines counted by the caller.
pub fn week_summary(points: &[Point], main_total_bytes: Option<u64>, alerts: u32, alerts_capped: bool) -> WeekSummary {
    let span = match (points.first(), points.last()) {
        (Some(a), Some(b)) => b.t_s - a.t_s,
        _ => 0,
    };
    // "A day of history" means a day of readings, not two readings a day apart.
    let covered = covered_secs(points, STEP_S as i64);
    if covered < WEEK_READY_S {
        let left = WEEK_READY_S - covered.max(0);
        return WeekSummary { ready: false, ready_in_hours: ((left + 3599) / 3600).max(1) as u32, days: covered.max(0) as f32 / DAY_S as f32, ..Default::default() };
    }
    let (free_change_pct, free_change_bytes) = free_change(points, main_total_bytes);
    WeekSummary {
        ready: true,
        ready_in_hours: 0,
        hottest: hottest(points),
        busiest_hour: busiest_hour(points),
        free_change_pct,
        free_change_bytes,
        alerts,
        alerts_capped,
        hours_on: covered_secs(points, STEP_S as i64) as f32 / 3600.0,
        days: span as f32 / DAY_S as f32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::METRICS;

    fn pt(t: i64, set: &[(Metric, f32, f32)]) -> Point {
        let mut p = Point { t_s: t, v: [None; METRICS] };
        for (m, a, h) in set {
            p.v[m.index()] = Some((*a, *h));
        }
        p
    }

    /// One point every ten minutes for `days` days, with a temperature that rises by `drift` per day.
    fn series(days: f32, base: f32, drift: f32) -> Vec<Point> {
        let n = (days * 144.0) as i64;
        (0..n).map(|i| pt(i * 600, &[(Metric::CpuTemp, base + drift * (i as f32 / 144.0), base + 10.0 + drift * (i as f32 / 144.0)), (Metric::CpuLoad, 10.0, 20.0)])).collect()
    }

    #[test]
    fn no_data_gives_nothing() {
        let s = summarize(&[], None);
        assert_eq!(s, Summary::default());
        assert_eq!(covers_days(&[]), 0.0);
        assert_eq!(typical(&[], Metric::CpuTemp, 0, 100), None);
        assert_eq!(hours_above(&[], Metric::CpuTemp, 80.0, 0), 0.0);
        assert_eq!(median(vec![]), None);
    }

    #[test]
    fn the_baseline_needs_three_days_and_the_comparison_needs_the_baseline() {
        let p = series(2.9, 50.0, 2.0);
        assert_eq!(Baseline::take(&p), None);
        assert_eq!(summarize(&p, None).comparison, None);
        let p = series(5.0, 50.0, 2.0);
        let b = Baseline::take(&p).unwrap();
        assert_eq!((b.from_s, b.to_s), (0, 3 * DAY_S));
        assert!(b.cpu_temp.unwrap() > 50.0 && b.cpu_temp.unwrap() < 54.0, "{b:?}");
        assert_eq!(b.gpu_temp, None);
        assert_eq!(summarize(&p, None).comparison, None);
        let c = summarize(&p, Some(&b)).comparison.unwrap();
        assert_eq!(c.metric, Metric::CpuTemp);
        assert!(c.now > 56.0 && c.now < 60.0, "{c:?}");
        assert_eq!((c.before, c.from_s), (b.cpu_temp.unwrap(), 0));
        // load readings alone make no baseline
        let loads: Vec<Point> = (0..500).map(|i| pt(i * 600, &[(Metric::CpuLoad, 1.0, 2.0)])).collect();
        assert_eq!(Baseline::take(&loads), None);
        assert!(!Baseline { cpu_temp: Some(f32::NAN), gpu_temp: None, from_s: 0, to_s: 5 }.is_sane(10));
        assert!(!Baseline { cpu_temp: None, gpu_temp: None, from_s: 0, to_s: 50 }.is_sane(10));
    }

    #[test]
    fn hottest_is_the_highest_of_the_highs_and_says_when() {
        let p = vec![
            pt(0, &[(Metric::CpuTemp, 50.0, 60.0)]),
            pt(600, &[(Metric::GpuTemp, 40.0, 83.0), (Metric::CpuTemp, 50.0, 70.0)]),
            pt(1200, &[(Metric::DriveTemp, 30.0, 45.0)]),
        ];
        assert_eq!(summarize(&p, None).hottest, Some(Hottest { metric: Metric::GpuTemp, value: 83.0, at_s: 600 }));
    }

    #[test]
    fn busiest_hour_needs_half_an_hour_of_readings() {
        let mut p: Vec<Point> = (0..6).map(|i| pt(3600 * 5 + i * 600, &[(Metric::CpuLoad, 20.0, 30.0)])).collect();
        p.extend((0..6).map(|i| pt(3600 * 9 + i * 600, &[(Metric::CpuLoad, 60.0, 90.0)])));
        // A very busy hour with only two readings does not count.
        p.extend((0..2).map(|i| pt(3600 * 12 + i * 600, &[(Metric::CpuLoad, 99.0, 99.0)])));
        assert_eq!(summarize(&p, None).busiest_hour, Some(Busiest { start_s: 3600 * 9, load: 60.0 }));
        assert_eq!(summarize(&p[..2], None).busiest_hour, None);
    }

    #[test]
    fn pressure_days_counts_days_with_a_sustained_stall_not_blips() {
        let now = 10 * DAY_S;
        let f = |ago: i64, avg: f32, high: f32| pt(now - ago, &[(Metric::MemFull, avg, high)]);
        let pts = vec![
            f(100, 6.0, 9.0),            // today: real
            f(200, 7.0, 9.0),            // today again: still one day
            f(DAY_S + 5, 5.0, 5.0),      // yesterday: exactly at the level
            f(2 * DAY_S + 5, 2.0, 80.0), // a blip: the average is low
            f(3 * DAY_S + 5, 50.0, 60.0),
            f(7 * DAY_S + 5, 50.0, 60.0), // older than the week
        ];
        assert_eq!(pressure_days(&pts, now, 7), 3);
        assert_eq!(pressure_days(&[], now, 7), 0);
        assert_eq!(pressure_days(&[pt(now - 5, &[(Metric::CpuLoad, 99.0, 99.0)])], now, 7), 0, "no pressure series: nothing");
    }

    #[test]
    fn hours_above_and_typical() {
        let p: Vec<Point> = (0..12).map(|i| pt(i * 600, &[(Metric::CpuTemp, if i < 6 { 90.0 } else { 50.0 }, 95.0)])).collect();
        assert!((hours_above(&p, Metric::CpuTemp, 80.0, 0) - 1.0).abs() < 1e-6);
        assert!((hours_above(&p, Metric::CpuTemp, 80.0, 3600) - 0.0).abs() < 1e-6);
        assert_eq!(typical(&p, Metric::CpuTemp, 0, 100_000), Some(70.0));
        assert_eq!(typical(&p, Metric::CpuTemp, 3600, 100_000), Some(50.0));
        assert_eq!(typical(&p, Metric::GpuTemp, 0, 100_000), None);
    }

    #[test]
    fn median_of_even_and_odd() {
        assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(vec![4.0, 1.0, 2.0, 3.0]), Some(2.5));
        assert_eq!(median(vec![f32::NAN, 5.0]), Some(5.0));
    }
    fn drive_pt(t: i64, used: f32) -> Point {
        pt(t, &[(Metric::MainDriveUsed, used, used), (Metric::CpuLoad, 10.0, 20.0)])
    }

    #[test]
    fn week_summary_of_nothing_and_of_less_than_a_day_says_how_long_to_wait() {
        let w = week_summary(&[], None, 0, false);
        assert!(!w.ready);
        assert_eq!(w.ready_in_hours, 24);
        // 10 hours of readings: 14 to go
        let p: Vec<Point> = (0..=60).map(|i| drive_pt(i * 600, 50.0)).collect();
        let w = week_summary(&p, Some(1000), 5, false);
        assert!(!w.ready);
        assert_eq!(w.ready_in_hours, 14);
        assert_eq!((w.alerts, w.hottest.clone(), w.hours_on), (0, None, 0.0));
        // a single point is the same as nothing
        assert_eq!(week_summary(&p[..1], None, 0, false).ready_in_hours, 24);
        // 23 h 59 min: still one hour to go, never "0 hours"
        let p: Vec<Point> = (0..=141).map(|i| drive_pt(i * 600, 50.0)).collect();
        let w = week_summary(&p, None, 0, false);
        assert!(!w.ready && w.ready_in_hours >= 1, "{w:?}");
        // Two readings 25 h apart cover ten minutes each, not a day.
        let two = [drive_pt(0, 50.0), drive_pt(25 * 3600, 50.0)];
        let w = week_summary(&two, None, 0, false);
        assert!(!w.ready && w.ready_in_hours >= 23, "{w:?}");
        // A day of unbroken readings is ready.
        let p: Vec<Point> = (0..=144).map(|i| drive_pt(i * 600, 50.0)).collect();
        assert!(week_summary(&p, None, 0, false).ready);
    }

    #[test]
    fn a_full_week_fills_every_line() {
        let n = 7 * 144;
        let p: Vec<Point> = (0..n)
            .map(|i| {
                let hour = (i / 6) % 24;
                let used = 60.0 - (i as f32 / n as f32) * 5.0; // 60 % down to about 55 %
                let load = if i / 6 == 100 { 80.0 } else { 10.0 };
                let temp = if i == 500 { 91.0 } else { 55.0 };
                let _ = hour;
                pt(i as i64 * 600, &[(Metric::MainDriveUsed, used, used), (Metric::CpuLoad, load, load + 5.0), (Metric::CpuTemp, temp, temp), (Metric::GpuTemp, 50.0, 60.0)])
            })
            .collect();
        let w = week_summary(&p, Some(2_000_000_000_000), 3, false);
        assert!(w.ready && w.ready_in_hours == 0);
        let h = w.hottest.unwrap();
        assert_eq!((h.metric, h.value, h.at_s), (Metric::CpuTemp, 91.0, 500 * 600));
        assert_eq!(w.busiest_hour.unwrap().start_s, 100 * 3600);
        let pct = w.free_change_pct.unwrap();
        assert!(pct > 4.9 && pct < 5.0, "{pct}");
        let b = w.free_change_bytes.unwrap();
        assert!(b > 98_000_000_000 && b < 100_000_000_000, "{b}");
        assert_eq!((w.alerts, w.alerts_capped), (3, false));
        assert!((w.hours_on - 168.0).abs() < 0.01, "{}", w.hours_on);
        assert!((w.days - 7.0).abs() < 0.01);
    }

    #[test]
    fn hours_on_leaves_gaps_out_and_free_space_may_shrink() {
        // Day one on (30 h gap) day two on, then a bit more: total about 26 h of readings over 3 days.
        let mut p: Vec<Point> = (0..144).map(|i| drive_pt(i * 600, 40.0)).collect();
        p.extend((0..72).map(|i| drive_pt(2 * 86_400 + 6 * 3600 + i * 600, 45.0)));
        p.extend((0..2).map(|i| drive_pt(4 * 86_400 + i * 600, 50.0)));
        let w = week_summary(&p, None, 0, true);
        assert!(w.ready && w.alerts_capped);
        assert!((w.hours_on - (24.0 + 12.0 + 20.0 / 60.0)).abs() < 0.01, "{}", w.hours_on);
        assert_eq!(w.free_change_pct, Some(-10.0));
        assert_eq!(w.free_change_bytes, None);
        assert_eq!(covered_secs(&[], 600), 0);
    }

    #[test]
    fn free_space_change_ignores_points_without_a_drive_reading() {
        let mut p: Vec<Point> = (0..200).map(|i| pt(i * 600, &[(Metric::CpuLoad, 1.0, 1.0)])).collect();
        p[3].v[Metric::MainDriveUsed.index()] = Some((70.0, 70.0));
        p[150].v[Metric::MainDriveUsed.index()] = Some((60.0, 60.0));
        let w = week_summary(&p, Some(1000), 0, false);
        assert_eq!((w.free_change_pct, w.free_change_bytes), (Some(10.0), Some(100)));
        for x in &mut p {
            x.v[Metric::MainDriveUsed.index()] = None;
        }
        let w = week_summary(&p, None, 0, false);
        assert!(w.ready);
        assert_eq!(w.free_change_pct, None);
    }

}
