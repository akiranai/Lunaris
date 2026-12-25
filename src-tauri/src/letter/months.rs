//! Calendar arithmetic for the letter: local months, their boundaries (also across a change of the clock) and
//! which month a letter is due for. All pure; the offset from UTC is passed in as a function.

use crate::timeutil::{day_of, day_start};

/// Days since 1970-01-01 of a calendar date (proleptic Gregorian).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The calendar date of a day number.
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The local month `(year, month)` that instant `t` falls in.
pub fn month_of(t: i64, off: &dyn Fn(i64) -> i64) -> (i32, u32) {
    let (y, m, _) = civil_from_days(day_of(t, off));
    (y as i32, m)
}

pub fn previous_month((y, m): (i32, u32)) -> (i32, u32) {
    if m == 1 { (y - 1, 12) } else { (y, m - 1) }
}

pub fn next_month((y, m): (i32, u32)) -> (i32, u32) {
    if m == 12 { (y + 1, 1) } else { (y, m + 1) }
}

/// `[start, end)` of a local month in UTC seconds: from the start of its first local day to the start of the
/// first day of the next month, so a month that holds a clock change is an hour longer or shorter, not wrong.
pub fn month_bounds(year: i32, month: u32, off: &dyn Fn(i64) -> i64) -> (i64, i64) {
    let (ny, nm) = next_month((year, month));
    (day_start(days_from_civil(i64::from(year), month, 1), off), day_start(days_from_civil(i64::from(ny), nm, 1), off))
}

/// "2026-11".
pub fn id_of(year: i32, month: u32) -> String {
    format!("{year:04}-{month:02}")
}

/// `(2026, 11)` from "2026-11"; anything else (a path, a longer text, month 13) is `None`.
pub fn parse_id(id: &str) -> Option<(i32, u32)> {
    let b = id.as_bytes();
    if b.len() != 7 || b[4] != b'-' || !b.iter().enumerate().all(|(i, c)| i == 4 || c.is_ascii_digit()) {
        return None;
    }
    let (y, m) = (id[..4].parse::<i32>().ok()?, id[5..].parse::<u32>().ok()?);
    ((1..=12).contains(&m) && y >= 2000).then_some((y, m))
}

pub const MONTH_NAMES: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// The month a letter is due for at `now_s`: the month before the current one, once, when it has no letter yet
/// and no earlier try (a month with too little data is tried once, not at every start). The first open in a new
/// month is the first time this answers for it.
pub fn month_to_build(now_s: i64, off: &dyn Fn(i64) -> i64, have: &[String], tried: &[String]) -> Option<(i32, u32)> {
    let prev = previous_month(month_of(now_s, off));
    let id = id_of(prev.0, prev.1);
    (!have.contains(&id) && !tried.contains(&id)).then_some(prev)
}

#[cfg(test)]
mod tests {
    use super::*;

    const UTC: fn(i64) -> i64 = |_| 0;

    #[test]
    fn civil_dates_round_trip_including_leap_days() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        for d in [-800, -1, 0, 59, 60, 365, 11_016, 11_017, 20_000, 20_500, 47_540] {
            let (y, m, dd) = civil_from_days(d);
            assert_eq!(days_from_civil(y, m, dd), d);
        }
        assert_eq!(civil_from_days(days_from_civil(2028, 2, 29)), (2028, 2, 29));
        assert_eq!(days_from_civil(2028, 3, 1) - days_from_civil(2028, 2, 1), 29);
        assert_eq!(days_from_civil(2027, 3, 1) - days_from_civil(2027, 2, 1), 28);
    }

    #[test]
    fn a_month_runs_from_its_first_local_midnight_to_the_next_months() {
        let (a, b) = month_bounds(2026, 11, &UTC);
        assert_eq!((b - a) / 86_400, 30);
        assert_eq!(month_of(a, &UTC), (2026, 11));
        assert_eq!(month_of(a - 1, &UTC), (2026, 10));
        assert_eq!(month_of(b - 1, &UTC), (2026, 11));
        assert_eq!(month_of(b, &UTC), (2026, 12));
        let (c, d) = month_bounds(2026, 12, &UTC);
        assert_eq!(c, b);
        assert_eq!((d - c) / 86_400, 31);
        assert_eq!(month_bounds(2026, 12, &UTC).1, month_bounds(2027, 1, &UTC).0, "the year turns");
        // east of Greenwich the month starts before midnight UTC
        let plus2 = |_: i64| 7200;
        assert_eq!(month_bounds(2026, 11, &plus2).0, a - 7200);
        assert_eq!(month_of(a - 7200, &plus2), (2026, 11));
        assert_eq!(month_of(a - 7201, &plus2), (2026, 10));
    }

    #[test]
    fn a_clock_change_makes_the_month_an_hour_longer_or_shorter_not_wrong() {
        // Clocks go back at the start of 25 October 2026 03:00 local (UTC+2 to UTC+1, change at 01:00 UTC).
        let change = days_from_civil(2026, 10, 25) * 86_400 + 3600;
        let eu = move |t: i64| if t < change { 7200 } else { 3600 };
        let (a, b) = month_bounds(2026, 10, &eu);
        assert_eq!(b - a, 31 * 86_400 + 3600, "October has one 25-hour day");
        assert_eq!(month_of(a, &eu), (2026, 10));
        assert_eq!(month_of(b, &eu), (2026, 11));
        assert_eq!(month_of(b - 1, &eu), (2026, 10), "the last second is still October");
        // Clocks go forward in March: a 23-hour day.
        let fwd = days_from_civil(2026, 3, 29) * 86_400 + 3600;
        let eu2 = move |t: i64| if t < fwd { 3600 } else { 7200 };
        let (c, d) = month_bounds(2026, 3, &eu2);
        assert_eq!(d - c, 31 * 86_400 - 3600);
        // a month with no change in a zone that never changes is plain
        let (e, f) = month_bounds(2026, 2, &UTC);
        assert_eq!((f - e) / 86_400, 28);
    }

    #[test]
    fn ids_parse_strictly() {
        assert_eq!(id_of(2026, 3), "2026-03");
        assert_eq!(parse_id("2026-11"), Some((2026, 11)));
        for bad in ["", "2026-13", "2026-00", "2026-1", "../etc", "2026/11", "2026-11.json", "20261-1", "1999-05", "+026-11", "2026-1a"] {
            assert_eq!(parse_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_letter_is_due_once_for_the_month_just_over() {
        let first_open_in_december = days_from_civil(2026, 12, 2) * 86_400 + 3600;
        assert_eq!(month_to_build(first_open_in_december, &UTC, &[], &[]), Some((2026, 11)));
        assert_eq!(month_to_build(first_open_in_december, &UTC, &["2026-11".into()], &[]), None, "already written");
        assert_eq!(month_to_build(first_open_in_december, &UTC, &[], &["2026-11".into()]), None, "tried: too little data, not again");
        assert_eq!(month_to_build(first_open_in_december, &UTC, &["2026-10".into()], &[]), Some((2026, 11)));
        let january = days_from_civil(2027, 1, 1) * 86_400;
        assert_eq!(month_to_build(january, &UTC, &[], &[]), Some((2026, 12)));
        // the last second of November is still November: the letter is for October then
        let end_nov = days_from_civil(2026, 12, 1) * 86_400 - 1;
        assert_eq!(month_to_build(end_nov, &UTC, &[], &[]), Some((2026, 10)));
    }
}
