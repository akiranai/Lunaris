//! "The week": download and upload totals per day, from the readings History already keeps.

use crate::history::{Metric, Point, DAY_SECS, WEEK_STEP};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NetDay {
    /// Local midnight that starts the day (seconds since 1970).
    pub start_s: i64,
    pub down_bytes: u64,
    pub up_bytes: u64,
    /// How many seconds of that day have readings. Less than the day means the computer was off or Lunaris was not running.
    pub covered_s: i64,
    /// How many seconds of the day had passed by `now` (a whole day, except today).
    pub elapsed_s: i64,
}

/// Seven days ending with the day of `now_s`. `off_s` is the local time's distance from UTC.
/// Each reading stands for one step at its average rate; a day without readings stays at zero with
/// `covered_s == 0`, so the window can show it as "no readings" and not as a quiet day.
pub fn week_days(points: &[Point], now_s: i64, off_s: i64) -> Vec<NetDay> {
    let today = now_s + off_s - (now_s + off_s).rem_euclid(DAY_SECS) - off_s;
    let mut days: Vec<NetDay> = (0..7)
        .map(|i| {
            let start = today - (6 - i) * DAY_SECS;
            NetDay { start_s: start, down_bytes: 0, up_bytes: 0, covered_s: 0, elapsed_s: (now_s - start).clamp(0, DAY_SECS) }
        })
        .collect();
    for p in points {
        let Some(d) = days.iter_mut().find(|d| p.t_s >= d.start_s && p.t_s < d.start_s + DAY_SECS) else { continue };
        let rate = |m: Metric| p.v[m.index()].map(|x| f64::from(x.0)).filter(|x| x.is_finite() && *x >= 0.0);
        let (down, up) = (rate(Metric::NetDown), rate(Metric::NetUp));
        if down.is_none() && up.is_none() {
            continue;
        }
        d.covered_s = (d.covered_s + WEEK_STEP).min(DAY_SECS);
        d.down_bytes += (down.unwrap_or(0.0) * WEEK_STEP as f64).round() as u64;
        d.up_bytes += (up.unwrap_or(0.0) * WEEK_STEP as f64).round() as u64;
    }
    days
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::METRICS;

    fn pt(t: i64, down: Option<f32>, up: Option<f32>) -> Point {
        let mut p = Point { t_s: t, v: [None; METRICS] };
        p.v[Metric::NetDown.index()] = down.map(|d| (d, d * 2.0));
        p.v[Metric::NetUp.index()] = up.map(|d| (d, d * 2.0));
        p
    }

    const NOW: i64 = 20_000 * DAY_SECS + 12 * 3600; // noon, UTC

    #[test]
    fn seven_days_ending_today_with_the_rate_times_the_step() {
        let today = 20_000 * DAY_SECS;
        let pts = vec![pt(today + 600, Some(1000.0), Some(10.0)), pt(today + 1200, Some(3000.0), None), pt(today - DAY_SECS + 60, Some(100.0), Some(100.0))];
        let d = week_days(&pts, NOW, 0);
        assert_eq!(d.len(), 7);
        assert_eq!(d[6].start_s, today);
        assert_eq!(d[6].down_bytes, 4000 * 600);
        assert_eq!(d[6].up_bytes, 10 * 600);
        assert_eq!(d[6].covered_s, 1200);
        assert_eq!(d[6].elapsed_s, 12 * 3600);
        assert_eq!(d[5].down_bytes, 100 * 600);
        assert_eq!(d[5].elapsed_s, DAY_SECS);
    }

    #[test]
    fn a_day_without_readings_is_not_a_quiet_day() {
        let d = week_days(&[], NOW, 0);
        assert!(d.iter().all(|x| x.covered_s == 0 && x.down_bytes == 0));
        // A point with neither reading adds no coverage either.
        let d = week_days(&[pt(NOW, None, None)], NOW, 0);
        assert!(d.iter().all(|x| x.covered_s == 0));
    }

    #[test]
    fn days_follow_the_local_midnight_and_old_points_are_ignored() {
        let off = 2 * 3600;
        let d = week_days(&[pt(NOW - 8 * DAY_SECS, Some(1.0), Some(1.0))], NOW, off);
        assert_eq!(d[6].start_s, 20_000 * DAY_SECS - off);
        assert!(d.iter().all(|x| x.down_bytes == 0));
        let edge = pt(20_000 * DAY_SECS - off - 60, Some(5.0), None);
        assert_eq!(week_days(&[edge], NOW, off)[5].down_bytes, 5 * 600);
    }
}
