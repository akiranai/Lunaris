//! Small helpers for local days (version 5, stage 2): "which day is this reading from" and "what time was it
//! locally". The offset is looked up per instant so a change of clock (summer time) is followed. Pure functions
//! take the offset function as a parameter, so tests need no time zone.

/// The local time zone's offset from UTC at instant `t`, in seconds.
pub fn local_offset_s(t: i64) -> i64 {
    let tt = t as libc::time_t;
    // SAFETY: `localtime_r` only reads `tt` and writes the struct we hand it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&tt, &mut tm) }.is_null() {
        return 0;
    }
    tm.tm_gmtoff
}

/// The local day number (days since 1970-01-01, local) of instant `t`.
pub fn day_of(t: i64, off: &dyn Fn(i64) -> i64) -> i64 {
    (t + off(t)).div_euclid(86_400)
}

/// The instant (UTC seconds) at which local day `day` starts, found from the offset at about that time.
pub fn day_start(day: i64, off: &dyn Fn(i64) -> i64) -> i64 {
    let guess = day * 86_400;
    let first = guess - off(guess);
    // Close to a clock change the first guess can be an hour out: look again at the result.
    guess - off(first)
}

/// The instant of wall-clock time `secs` (seconds after local midnight) on local day `day`: "noon" is 12:00 on
/// the clock even on a night the clocks changed (the offset is looked up at the instant itself, not assumed).
pub fn local_instant(day: i64, secs: i64, off: &dyn Fn(i64) -> i64) -> i64 {
    let guess = day * 86_400 + secs;
    let first = guess - off(guess);
    guess - off(first)
}

/// Local hour (0..24) of instant `t`.
pub fn hour_of(t: i64, off: &dyn Fn(i64) -> i64) -> i64 {
    (t + off(t)).rem_euclid(86_400) / 3600
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_follow_the_offset() {
        let plus2 = |_: i64| 7200;
        assert_eq!(day_of(0, &plus2), 0);
        assert_eq!(day_of(86_400 - 7200, &plus2), 1, "22:00 UTC is already the next day two hours east");
        assert_eq!(day_start(1, &plus2), 86_400 - 7200);
        assert_eq!(day_of(day_start(5, &plus2), &plus2), 5);
        assert_eq!(day_of(day_start(5, &plus2) - 1, &plus2), 4);
        assert_eq!(hour_of(0, &plus2), 2);
        let minus5 = |_: i64| -18_000;
        assert_eq!(day_of(0, &minus5), -1);
        assert_eq!(hour_of(0, &minus5), 19);
    }

    #[test]
    fn noon_is_wall_clock_noon_across_a_clock_change() {
        // Offset +1 h before the change, +2 h after it (clocks go forward at 02:00 on local day 11).
        let change = 11 * 86_400 + 3600; // 02:00 local on day 11 = 01:00 UTC
        let off = move |t: i64| if t < change { 3600 } else { 7200 };
        let noon = local_instant(11, 12 * 3600, &off);
        assert_eq!(hour_of(noon, &off), 12);
        assert_eq!((noon + off(noon)).rem_euclid(86_400), 12 * 3600);
        // an absolute 12 h after local midnight would have been 11:00 or 13:00 wall-clock
        assert_ne!(day_start(11, &off) + 12 * 3600, noon);
        assert_eq!(local_instant(3, 0, &|_| 7200), day_start(3, &|_| 7200));
    }

    #[test]
    fn the_real_offset_is_a_sane_number() {
        assert!(local_offset_s(1_800_000_000).abs() <= 14 * 3600);
    }
}
