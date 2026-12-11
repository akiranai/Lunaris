//! One game's own page (version 6, design 4): hours per week for a year, the sessions, and a "since"
//! comparison of the newer sessions against the older ones. The comparison is a pure function of the
//! sessions; the list of changes "in between" is read by the caller (see `changes::timeline`) and handed
//! in, so a failed read can be told from an empty one. Nothing here says a change was the cause.

use super::summary::{median, sessions_of, Line};
use crate::changes::Event;
use serde::{Deserialize, Serialize};

/// Fewer sessions than this are not compared.
pub const MIN_SESSIONS: usize = 4;
/// With this many sessions or more the last five are compared with the five before them.
pub const FULL_GROUP: usize = 5;
/// The hottest temperature of the two groups differs "clearly" from this many degrees.
pub const TEMP_BY: f32 = 5.0;
/// The average frame rate differs "clearly" from this share (a tenth).
pub const FPS_BY: f32 = 0.10;
/// At most this many changes are listed.
pub const RELATED_CAP: usize = 12;
/// Weeks on the page's bar row.
pub const WEEKS: usize = 52;

/// What one group of sessions was like.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Group {
    pub sessions: u32,
    /// The median of each session's hottest temperature (processor or graphics card, peak), where measured.
    pub hottest_c: Option<f32>,
    /// The median of the sessions' average frame rates, where recorded.
    pub fps: Option<f32>,
    pub from_s: i64,
    pub to_s: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Since {
    NotEnough { sessions: u32 },
    Compared {
        older: Group,
        newer: Group,
        /// Newer minus older, degrees.
        temp_diff: Option<f32>,
        /// Newer against older, per cent (negative: slower).
        fps_change_pct: Option<f32>,
        different: bool,
    },
}

fn hottest(l: &Line) -> Option<f32> {
    match (l.cpu_peak, l.gpu_peak) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

fn group_of(v: &[&Line]) -> Group {
    Group {
        sessions: v.len() as u32,
        hottest_c: median(v.iter().filter_map(|l| hottest(l)).collect()),
        fps: median(v.iter().filter_map(|l| l.fps_avg).filter(|f| *f > 0.0).collect()),
        from_s: v.iter().map(|l| l.start_s).min().unwrap_or(0),
        to_s: v.iter().map(|l| l.end_s()).max().unwrap_or(0),
    }
}

/// The two groups' positions in the list of `n` sessions (oldest first): `(older, newer)` as ranges.
/// Ten or more: the last five against the five before. Four to nine: the older half against the newer half
/// (the middle one is left out when `n` is odd).
pub fn split(n: usize) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    if n < MIN_SESSIONS {
        return None;
    }
    if n >= 2 * FULL_GROUP {
        return Some((n - 2 * FULL_GROUP..n - FULL_GROUP, n - FULL_GROUP..n));
    }
    let half = n / 2;
    Some((0..half, n - half..n))
}

/// The comparison. `sessions` may come in any order.
pub fn compare(sessions: &[Line]) -> Since {
    let mut all: Vec<&Line> = sessions.iter().collect();
    all.sort_by_key(|l| l.start_s);
    let Some((o, n)) = split(all.len()) else { return Since::NotEnough { sessions: all.len() as u32 } };
    let (older, newer) = (group_of(&all[o]), group_of(&all[n]));
    let temp_diff = match (older.hottest_c, newer.hottest_c) {
        (Some(a), Some(b)) => Some(b - a),
        _ => None,
    };
    let fps_change_pct = match (older.fps, newer.fps) {
        (Some(a), Some(b)) if a > 0.0 => Some((b - a) / a * 100.0),
        _ => None,
    };
    // A small allowance, so 5.0 degrees written as 4.9999995 by the float maths still counts.
    let different = temp_diff.is_some_and(|d| d.abs() >= TEMP_BY - 1e-3) || fps_change_pct.is_some_and(|p| p.abs() >= FPS_BY * 100.0 - 1e-3);
    Since::Compared { older, newer, temp_diff, fps_change_pct, different }
}

/// The span the changes list covers: from the end of the older group to the start of the newer one.
pub fn between(since: &Since) -> Option<(i64, i64)> {
    match since {
        Since::Compared { older, newer, different: true, .. } if older.to_s <= newer.from_s => Some((older.to_s, newer.from_s)),
        _ => None,
    }
}

/// What the "might be related" part shows.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Related {
    /// The two groups are not clearly different (or the sessions overlap): nothing is listed.
    Hidden,
    /// The timeline could not be read: say so, never "nothing changed".
    Unreadable,
    Listed { events: Vec<Event>, more: bool },
}

/// `events` newest first (as the timeline sorts them), or `None` when a source could not be read.
pub fn related(since: &Since, read: impl FnOnce(i64, i64) -> Option<Vec<Event>>) -> Related {
    let Some((from, to)) = between(since) else { return Related::Hidden };
    match read(from, to) {
        None => Related::Unreadable,
        Some(mut events) => {
            let more = events.len() > RELATED_CAP;
            events.truncate(RELATED_CAP);
            Related::Listed { events, more }
        }
    }
}

/// One local week's hours: `start_s` is when its Monday begins.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WeekHours {
    pub start_s: i64,
    pub hours: f32,
}

/// Days since 1970-01-01 of the Monday of the local week that holds local day `day` (1 January 1970 was a Thursday).
pub fn monday_of(day: i64) -> i64 {
    day - (day + 3).rem_euclid(7)
}

/// Hours per local week, the last `WEEKS` weeks up to the one holding `now_s`, oldest first, zero weeks
/// included. A session counts in the week it started in.
pub fn weekly_hours(sessions: &[Line], now_s: i64, off: &dyn Fn(i64) -> i64) -> Vec<WeekHours> {
    use crate::timeutil::{day_of, day_start};
    let this = monday_of(day_of(now_s, off));
    let first = this - 7 * (WEEKS as i64 - 1);
    let mut secs = vec![0_i64; WEEKS];
    for l in sessions {
        let w = monday_of(day_of(l.start_s, off));
        if w >= first && w <= this {
            secs[((w - first) / 7) as usize] += l.duration_s.max(0);
        }
    }
    secs.into_iter().enumerate().map(|(i, s)| WeekHours { start_s: day_start(first + 7 * i as i64, off), hours: s as f32 / 3600.0 }).collect()
}

/// Hours per local week of some sessions, only the weeks with play, oldest first (a session counts in the
/// week it started in). The constellation joins games that share a week.
pub fn week_parts(sessions: &[&Line], off: &dyn Fn(i64) -> i64) -> Vec<WeekHours> {
    use crate::timeutil::{day_of, day_start};
    let mut by: std::collections::BTreeMap<i64, i64> = Default::default();
    for l in sessions {
        *by.entry(monday_of(day_of(l.start_s, off))).or_default() += l.duration_s.max(0);
    }
    by.into_iter().map(|(w, s)| WeekHours { start_s: day_start(w, off), hours: s as f32 / 3600.0 }).collect()
}

/// Everything the page shows for one game.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GamePage {
    pub key: String,
    pub name: String,
    pub weeks: Vec<WeekHours>,
    /// Newest first, at most 400.
    pub sessions: Vec<Line>,
    pub since: Since,
    pub related: Related,
}

pub fn build(lines: &[Line], key: &str, now_s: i64, off: &dyn Fn(i64) -> i64, read: impl FnOnce(i64, i64) -> Option<Vec<Event>>) -> GamePage {
    let sessions = sessions_of(lines, key);
    let since = compare(&sessions);
    GamePage {
        key: key.to_string(),
        name: sessions.first().map(|l| l.name.clone()).unwrap_or_default(),
        weeks: weekly_hours(&sessions, now_s, off),
        related: related(&since, read),
        since,
        sessions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;
    const T0: i64 = 1_800_000_000 - 1_800_000_000 % DAY;
    const UTC: fn(i64) -> i64 = |_| 0;

    fn line(i: i64, peak: f32, fps: Option<f32>) -> Line {
        Line { key: "steam:1".into(), name: "Example Racer".into(), start_s: T0 + i * DAY, duration_s: 3600, cpu_peak: Some(peak - 10.0), gpu_peak: Some(peak), fps_avg: fps, ..Default::default() }
    }

    fn series(peaks: &[f32]) -> Vec<Line> {
        peaks.iter().enumerate().map(|(i, p)| line(i as i64, *p, None)).collect()
    }

    #[test]
    fn fewer_than_four_sessions_are_not_compared() {
        assert_eq!(compare(&series(&[70.0, 71.0, 72.0])), Since::NotEnough { sessions: 3 });
        assert_eq!(compare(&[]), Since::NotEnough { sessions: 0 });
        assert!(matches!(compare(&series(&[70.0; 4])), Since::Compared { .. }));
    }

    #[test]
    fn the_groups_are_the_last_five_against_the_five_before_or_halves() {
        assert_eq!(split(3), None);
        assert_eq!(split(4), Some((0..2, 2..4)));
        assert_eq!(split(5), Some((0..2, 3..5)));
        assert_eq!(split(9), Some((0..4, 5..9)));
        assert_eq!(split(10), Some((0..5, 5..10)));
        assert_eq!(split(14), Some((4..9, 9..14)));
    }

    #[test]
    fn five_degrees_hotter_is_clearly_different_and_four_is_not() {
        // 12 sessions: the groups are sessions 2..7 and 7..12.
        let mut p = vec![60.0; 7];
        p.extend([65.0; 5]);
        let Since::Compared { older, newer, temp_diff, different, .. } = compare(&series(&p)) else { panic!() };
        assert_eq!((older.sessions, newer.sessions), (5, 5));
        assert_eq!(temp_diff, Some(5.0));
        assert!(different);
        let mut q = vec![60.0; 7];
        q.extend([64.0; 5]);
        let Since::Compared { different, .. } = compare(&series(&q)) else { panic!() };
        assert!(!different);
        // cooler by five counts as well
        let mut c = vec![70.0; 7];
        c.extend([65.0; 5]);
        assert!(matches!(compare(&series(&c)), Since::Compared { different: true, .. }));
    }

    #[test]
    fn the_median_ignores_one_odd_session() {
        let mut p = vec![60.0; 5];
        p.extend([60.0, 60.0, 99.0, 60.0, 60.0]);
        let Since::Compared { different, newer, .. } = compare(&series(&p)) else { panic!() };
        assert_eq!(newer.hottest_c, Some(60.0));
        assert!(!different);
    }

    #[test]
    fn ten_per_cent_in_frame_rate_is_clearly_different() {
        let mk = |old: f32, new: f32| -> Vec<Line> { (0..10).map(|i| line(i, 70.0, Some(if i < 5 { old } else { new }))).collect() };
        assert!(matches!(compare(&mk(100.0, 90.0)), Since::Compared { different: true, .. }));
        assert!(matches!(compare(&mk(100.0, 91.0)), Since::Compared { different: false, .. }));
        assert!(matches!(compare(&mk(100.0, 110.0)), Since::Compared { different: true, .. }));
        let Since::Compared { fps_change_pct, .. } = compare(&mk(100.0, 80.0)) else { panic!() };
        assert!((fps_change_pct.unwrap() + 20.0).abs() < 0.01);
    }

    #[test]
    fn missing_figures_are_not_zero() {
        let none: Vec<Line> = (0..6).map(|i| Line { cpu_peak: None, gpu_peak: None, ..line(i, 70.0, None) }).collect();
        let Since::Compared { temp_diff, fps_change_pct, different, .. } = compare(&none) else { panic!() };
        assert_eq!((temp_diff, fps_change_pct, different), (None, None, false));
        // frame rate in only one group: no comparison of it
        let one: Vec<Line> = (0..10).map(|i| line(i, 70.0, (i >= 5).then_some(50.0))).collect();
        let Since::Compared { fps_change_pct, .. } = compare(&one) else { panic!() };
        assert_eq!(fps_change_pct, None);
    }

    #[test]
    fn the_list_is_between_the_groups_capped_and_a_failed_read_is_said() {
        let mut p = vec![60.0; 5];
        p.extend([70.0; 5]);
        let s = compare(&series(&p));
        let (from, to) = between(&s).unwrap();
        assert_eq!(from, T0 + 4 * DAY + 3600, "the older group ended with its last session");
        assert_eq!(to, T0 + 5 * DAY, "the newer group began with its first");
        let ev = |t: i64| Event { t, kind: "apps".into(), title: format!("e{t}"), ..Default::default() };
        let many: Vec<Event> = (0..15).map(|i| ev(to - i)).collect();
        let Related::Listed { events, more } = related(&s, |f, t| {
            assert_eq!((f, t), (from, to));
            Some(many)
        }) else { panic!() };
        assert_eq!(events.len(), 12);
        assert!(more);
        assert_eq!(related(&s, |_, _| None), Related::Unreadable);
        assert_eq!(related(&s, |_, _| Some(vec![])), Related::Listed { events: vec![], more: false }, "a good read of nothing is nothing");
        // not different: nothing asked, nothing shown
        let same = compare(&series(&[60.0; 10]));
        assert_eq!(related(&same, |_, _| panic!("must not read")), Related::Hidden);
        assert_eq!(related(&compare(&series(&[60.0; 2])), |_, _| panic!("must not read")), Related::Hidden);
    }

    #[test]
    fn weeks_start_on_monday_and_count_by_start() {
        // 1970-01-01 was a Thursday: Monday of day 0 is day -3.
        assert_eq!(monday_of(0), -3);
        assert_eq!(monday_of(4), 4);
        assert_eq!(monday_of(10), 4);
        let now = T0 + 100 * DAY;
        let mon = monday_of(now / DAY);
        let l = |day: i64, h: i64| Line { start_s: day * DAY + 1000, duration_s: h * 3600, ..line(0, 70.0, None) };
        let v = weekly_hours(&[l(mon, 2), l(mon + 6, 1), l(mon - 1, 3), l(mon - 400, 9)], now, &UTC);
        assert_eq!(v.len(), WEEKS);
        assert_eq!(v[WEEKS - 1].hours, 3.0);
        assert_eq!(v[WEEKS - 2].hours, 3.0);
        assert_eq!(v[WEEKS - 1].start_s, mon * DAY);
        assert_eq!(v.iter().map(|w| w.hours).sum::<f32>(), 6.0, "the session a year back is left out");
    }

    #[test]
    fn weekly_hours_follow_local_midnight_across_a_clock_change_and_a_new_year() {
        use crate::letter::months::days_from_civil;
        // Clocks go back at 03:00 local on 25 Oct 2026 (a Sunday): UTC+2 before, UTC+1 after.
        let change = days_from_civil(2026, 10, 25) * DAY + 3600;
        let eu = move |t: i64| if t < change { 7200 } else { 3600 };
        let mon_26 = days_from_civil(2026, 10, 26);
        let mon_19 = mon_26 - 7;
        // 23:30 local on Sunday 25 Oct is still the week of the 19th; 00:30 local on Monday 26 Oct starts the next.
        let sun_late = mon_26 * DAY - 3600 - 1800;
        let mon_early = mon_26 * DAY - 3600 + 1800;
        let l = |start: i64| Line { start_s: start, duration_s: 3600, ..line(0, 70.0, None) };
        let now = mon_26 * DAY + 5 * DAY;
        let v = weekly_hours(&[l(sun_late), l(mon_early)], now, &eu);
        assert_eq!((v[WEEKS - 1].hours, v[WEEKS - 2].hours), (1.0, 1.0));
        assert_eq!(v[WEEKS - 1].start_s, mon_26 * DAY - 3600, "the new week begins at local midnight, after the change");
        assert_eq!(v[WEEKS - 2].start_s, mon_19 * DAY - 7200, "the old week began before it");
        // A week that holds 1 January belongs to the year it started in; 52 weeks still end at the current one.
        let new_year = days_from_civil(2027, 1, 1) * DAY + 3600;
        let w = weekly_hours(&[l(new_year - 86_400 * 2), l(new_year)], new_year + 86_400, &UTC);
        assert_eq!(w.len(), WEEKS);
        assert_eq!(w[WEEKS - 1].hours, 2.0, "Thursday 31 Dec and Friday 1 Jan share the week of Monday 28 Dec");
        assert_eq!(w[WEEKS - 1].start_s, days_from_civil(2026, 12, 28) * DAY);
    }

    #[test]
    fn week_parts_list_only_weeks_with_play() {
        let mon = monday_of(T0 / DAY);
        let l = |day: i64, h: i64| Line { start_s: day * DAY + 5, duration_s: h * 3600, ..line(0, 70.0, None) };
        let (a, b, c) = (l(mon, 1), l(mon + 6, 2), l(mon + 14, 1));
        let v = week_parts(&[&c, &a, &b], &UTC);
        assert_eq!(v, vec![WeekHours { start_s: mon * DAY, hours: 3.0 }, WeekHours { start_s: (mon + 14) * DAY, hours: 1.0 }]);
        assert!(week_parts(&[], &UTC).is_empty());
    }

    #[test]
    fn the_page_is_built_for_a_key_with_odd_characters() {
        let weird = "title:<img src=x onerror=alert(1)>";
        let lines: Vec<Line> = (0..6).map(|i| Line { key: weird.into(), name: "<b>Odd</b> name".into(), ..line(i, 70.0, None) }).collect();
        let page = build(&lines, weird, T0 + 10 * DAY, &UTC, |_, _| None);
        assert_eq!(page.sessions.len(), 6);
        assert_eq!(page.name, "<b>Odd</b> name", "handed over as plain text; the window uses textContent");
        assert_eq!(page.related, Related::Hidden);
        let none = build(&lines, "steam:nope", T0, &UTC, |_, _| None);
        assert!(none.sessions.is_empty() && none.name.is_empty());
        assert_eq!(none.since, Since::NotEnough { sessions: 0 });
    }
}
