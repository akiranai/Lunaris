//! When and how often a message came: bursts, "still happening", "rising", and the plain sentence for the card.

use crate::timeutil::day_of;
use serde::Serialize;

const GAP_US: i64 = 300_000_000;
const RECENT_US: i64 = 600_000_000;
const HOUR_US: i64 = 3_600_000_000;
const STARTUP_S: i64 = 300;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Burst {
    pub start_us: i64,
    pub end_us: i64,
    pub count: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Timing {
    pub first_us: i64,
    pub last_us: i64,
    pub count: u64,
    pub bursts: Vec<Burst>,
    pub recent: bool,
    pub rising: bool,
    pub after_startup: bool,
    /// Seconds from the last occurrence to now (negative when the clock moved back).
    pub last_age_s: i64,
}

/// New burst after a gap > 300 s. recent: last within 600 s. rising: ≥ 10 in the last hour and more than twice
/// the hour before. after_startup: any occurrence > 300 s after boot_s (an unknown boot time, 0 or less, counts
/// every occurrence as after start-up, so a start-up-only message is never lowered by guesswork).
pub fn timing(times_us: &[i64], now_s: i64, boot_s: i64) -> Timing {
    let mut t = times_us.to_vec();
    t.sort_unstable();
    let (Some(&first), Some(&last)) = (t.first(), t.last()) else {
        return Timing { first_us: 0, last_us: 0, count: 0, bursts: Vec::new(), recent: false, rising: false, after_startup: false, last_age_s: 0 };
    };
    let mut bursts: Vec<Burst> = Vec::new();
    for &x in &t {
        match bursts.last_mut() {
            Some(b) if x - b.end_us <= GAP_US => {
                b.end_us = x;
                b.count += 1;
            }
            _ => bursts.push(Burst { start_us: x, end_us: x, count: 1 }),
        }
    }
    let now_us = now_s.saturating_mul(1_000_000);
    let last_hour = t.iter().filter(|&&x| x > now_us - HOUR_US).count() as i64;
    let hour_before = t.iter().filter(|&&x| x > now_us - 2 * HOUR_US && x <= now_us - HOUR_US).count() as i64;
    let startup_us = (boot_s + STARTUP_S).saturating_mul(1_000_000);
    Timing {
        first_us: first,
        last_us: last,
        count: t.len() as u64,
        bursts,
        last_age_s: now_s - last.div_euclid(1_000_000),
        recent: now_us - last <= RECENT_US,
        rising: last_hour >= 10 && last_hour > 2 * hour_before,
        after_startup: boot_s <= 0 || t.iter().any(|&x| x > startup_us),
    }
}

fn word(n: usize) -> String {
    ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine"].get(n).map_or_else(|| n.to_string(), |w| w.to_string())
}

/// (year, month 1..=12, day) of a day number counted from 1970-01-01.
fn civil(days: i64) -> (i64, usize, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m as usize, d)
}

fn clock(us: i64, off: &dyn Fn(i64) -> i64) -> String {
    let s = us.div_euclid(1_000_000);
    let local = (s + off(s)).rem_euclid(86_400);
    format!("{:02}:{:02}", local / 3600, local % 3600 / 60)
}

fn date(us: i64, off: &dyn Fn(i64) -> i64) -> String {
    const MON: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let s = us.div_euclid(1_000_000);
    let (_, m, d) = civil(day_of(s, off));
    format!("{d} {}", MON[m - 1])
}

/// The plain timing sentence; "today" when every burst is on now's local day, else "since <d Mon>"; number words
/// one..nine, digits above. An item on another day carries its date.
pub fn timing_line(t: &Timing, now_s: i64, off: &dyn Fn(i64) -> i64) -> String {
    let (Some(first_burst), Some(last_burst)) = (t.bursts.first(), t.bursts.last()) else { return "Lunaris has no times for this message.".into() };
    let today = day_of(now_s, off);
    let is_today = |us: i64| day_of(us.div_euclid(1_000_000), off) == today;
    let same_day = |a: i64, z: i64| day_of(a.div_euclid(1_000_000), off) == day_of(z.div_euclid(1_000_000), off);
    // A time of today stands alone; one of another day carries its date.
    let dated = |us: i64| if is_today(us) { clock(us, off) } else { format!("{} {}", date(us, off), clock(us, off)) };
    let item = |b: &Burst| {
        let (a, z) = (clock(b.start_us, off), if same_day(b.start_us, b.end_us) { clock(b.end_us, off) } else { dated(b.end_us) });
        let span = if a == z { a } else { format!("{a}\u{2013}{z}") };
        if is_today(b.start_us) && is_today(b.end_us) {
            span
        } else {
            format!("{} {span}", date(b.start_us, off))
        }
    };
    if t.count == 1 {
        return if is_today(t.last_us) { format!("once, at {}", clock(t.last_us, off)) } else { format!("once, on {} at {}", date(t.last_us, off), clock(t.last_us, off)) };
    }
    let all_today = t.bursts.iter().all(|b| is_today(b.start_us) && is_today(b.end_us));
    let when = if all_today { "today".to_string() } else { format!("since {}", date(first_burst.start_us, off)) };
    let n = t.bursts.len();
    let shown: Vec<String> = t.bursts.iter().skip(n.saturating_sub(3)).map(item).collect();
    let head = if n > 3 { format!("{} bursts {when}; the last three: ", word(n)) } else { format!("{} burst{} {when}: ", word(n), if n == 1 { "" } else { "s" }) };
    let tail = if t.recent { format!("still happening (last at {})", dated(last_burst.end_us)) } else { format!("quiet since {}", dated(last_burst.end_us)) };
    format!("{head}{}; {tail}", shown.join(", "))
}
