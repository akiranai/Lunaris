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

extern "C" {
    fn tzset();
}

/// The same after looking whether the PC was moved to another time zone. The C library reads the zone once, at the first
/// question, and keeps to it for as long as the program runs; `tzset` makes it look at `/etc/localtime` again (and reads the
/// file only when it is another one). A change to summer time is in the zone already.
pub fn local_offset_now_s(t: i64) -> i64 {
    // SAFETY: takes nothing and gives nothing; the C library guards the zone with a lock of its own, which
    // `localtime_r` takes too.
    unsafe { tzset() };
    local_offset_s(t)
}

/// "at 14:17", or "on 24 December 2026 at 14:17" when that was another day than `now`.
pub fn when(t: i64, now: i64, off: &dyn Fn(i64) -> i64) -> String {
    let local = t + off(t);
    let clock = format!("at {:02}:{:02}", local.rem_euclid(86_400) / 3600, local.rem_euclid(3600) / 60);
    if day_of(t, off) == day_of(now, off) { clock } else { format!("on {} {clock}", crate::updates::after::long_date(local)) }
}

/// The local day number (days since 1970-01-01, local) of instant `t`.
pub fn day_of(t: i64, off: &dyn Fn(i64) -> i64) -> i64 {
    (t + off(t)).div_euclid(86_400)
}

/// How many days ago `then` was, by the calendar: 0 today, 1 yesterday. Every place that says it counts it this way.
pub fn days_ago(then: i64, now: i64, off: &dyn Fn(i64) -> i64) -> i64 {
    (day_of(now, off) - day_of(then, off)).max(0)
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
    fn a_moment_is_said_with_its_day_only_when_that_is_not_today() {
        let plus1 = |_: i64| 3600;
        // 24 December 2026, 14:17 one hour east.
        let t = 1_798_118_220;
        assert_eq!(when(t, t + 3600, &plus1), "at 14:17");
        assert_eq!(when(t, t + 12 * 3600, &plus1), "on 24 December 2026 at 14:17");
        assert_eq!(when(t, t + 12 * 3600, &|_| -5 * 3600), "at 08:17", "still the same day there");
    }

    /// In a process of its own: the time zone belongs to the whole program.
    #[test]
    fn another_time_zone_is_followed_without_a_restart() {
        const ME: &str = "LUNARIS_TEST_ZONE";
        if std::env::var_os(ME).is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "timeutil::tests::another_time_zone_is_followed_without_a_restart"]).env(ME, "1").output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
            return;
        }
        std::env::set_var("TZ", "AAA-2");
        assert_eq!(local_offset_now_s(1_800_000_000), 7200);
        std::env::set_var("TZ", "BBB+5");
        assert_eq!(local_offset_s(1_800_000_000), 7200, "what was read once stays: the cause");
        assert_eq!(local_offset_now_s(1_800_000_000), -18_000);
        assert_eq!(local_offset_s(1_800_000_000), -18_000, "and every other question follows");
        // Summer time, as a zone says it: an hour more from the last Sunday of March.
        std::env::set_var("TZ", "CCC-1DDD,M3.5.0,M10.5.0/3");
        assert_eq!((local_offset_now_s(1_797_000_000), local_offset_now_s(1_814_000_000)), (3600, 7200));
    }

    #[test]
    fn the_age_of_something_is_counted_in_days_of_the_calendar() {
        let off = |_| 3600;
        let evening = day_start(100, &off) + 23 * 3600;
        assert_eq!(days_ago(evening, evening + 60, &off), 0);
        assert_eq!(days_ago(evening, day_start(101, &off) + 3600, &off), 1, "yesterday, two hours ago");
        assert_eq!(days_ago(day_start(100, &off), day_start(104, &off) + 23 * 3600, &off), 4);
        assert_eq!(days_ago(evening, evening - 86_400, &off), 0, "a time ahead of the clock is not a negative age");
    }

    #[test]
    fn the_real_offset_is_a_sane_number() {
        assert!(local_offset_s(1_800_000_000).abs() <= 14 * 3600);
    }
}
