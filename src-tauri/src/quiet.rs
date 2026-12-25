//! Quiet hours: when only "not good" and news of a failing drive appear, without a sound, and the rest waits for one
//! short summary afterwards. Pure: the local clock comes in as an offset function (see `timeutil`).

use crate::alerts::{AlertEvent, Kind, Level};
use crate::messages::Shown;
use serde::{Deserialize, Deserializer, Serialize};

const FROM: &str = "23:00";
const TO: &str = "08:00";
/// How many titles the summary names.
const NAMED: usize = 3;

/// Off until the owner switches it on. A value that cannot be read is the default, so a damaged file is never
/// "always quiet".
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(default)]
pub struct Quiet {
    #[serde(deserialize_with = "crate::config::lenient")]
    pub enabled: bool,
    /// Local time, "HH:MM". The same as `to` means no quiet hours.
    #[serde(deserialize_with = "from_time")]
    pub from: String,
    #[serde(deserialize_with = "to_time")]
    pub to: String,
}

impl Default for Quiet {
    fn default() -> Self {
        Quiet { enabled: false, from: FROM.into(), to: TO.into() }
    }
}

/// Minutes after midnight of "HH:MM".
fn minute_of(s: &str) -> Option<i64> {
    let (h, m) = s.split_once(':')?;
    let two = |x: &str, under: i64| (x.len() == 2 && x.bytes().all(|b| b.is_ascii_digit())).then(|| x.parse::<i64>().ok()).flatten().filter(|n| *n < under);
    Some(two(h, 24)? * 60 + two(m, 60)?)
}

fn time<'de, D: Deserializer<'de>>(d: D, default: &str) -> Result<String, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(v.as_str().filter(|s| minute_of(s).is_some()).unwrap_or(default).to_string())
}

fn from_time<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    time(d, FROM)
}

fn to_time<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    time(d, TO)
}

impl Quiet {
    /// Whether `now_s` is in the quiet hours, by the clock on the wall.
    pub fn covers(&self, now_s: i64, off: &dyn Fn(i64) -> i64) -> bool {
        let (true, Some(from), Some(to)) = (self.enabled, minute_of(&self.from), minute_of(&self.to)) else { return false };
        let now = (now_s + off(now_s)).rem_euclid(86_400) / 60;
        if from <= to {
            (from..to).contains(&now)
        } else {
            now >= from || now < to
        }
    }
}

/// What appears during the quiet hours all the same.
pub fn comes_through(ev: &AlertEvent) -> bool {
    ev.level == Level::Alarm || ev.kind == Kind::Health
}

/// What waits for the summary: how many, and the first few titles. Kept however long it takes: what was held is
/// always summed up.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Debug, Default)]
#[serde(default)]
pub struct Waiting {
    pub count: u32,
    /// How many of them go by one of `titles`.
    pub named: u32,
    pub titles: Vec<String>,
}

impl Waiting {
    pub fn hold(&mut self, title: &str) {
        self.count = self.count.saturating_add(1);
        if self.titles.len() < NAMED && !self.titles.iter().any(|t| t == title) {
            self.titles.push(title.into());
        }
        if self.titles.iter().any(|t| t == title) {
            self.named = self.named.saturating_add(1);
        }
    }

    /// `summed` was told: what came since stays for the next one.
    pub fn told(&mut self, summed: &Waiting) {
        self.count = self.count.saturating_sub(summed.count);
        self.named = self.named.saturating_sub(summed.named);
        if self.count == 0 {
            *self = Waiting::default();
        }
    }

    /// The one summary; `None` when nothing waits.
    pub fn summary(&self) -> Option<(String, String)> {
        let n = self.count;
        if n == 0 {
            return None;
        }
        let title = format!("While it was quiet: {n} message{}", if n == 1 { "" } else { "s" });
        let mut body = self.titles.join("\n");
        if n > self.named {
            body.push_str(&format!("\nand {} more", n - self.named));
        }
        body.push_str(if n == 1 { "\nIt is also in History, under Messages." } else { "\nAll are in History, under Messages." });
        Some((title, body))
    }
}

/// News of a failing drive that has not appeared yet: what waits, and why. Kept on disk until it has appeared.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(default)]
pub struct DriveNews {
    /// The drive whose verdict this is, and how bad it was; empty for a file system's error counter.
    pub id: String,
    pub rank: u8,
    pub subject: String,
    pub title: String,
    pub body: String,
    pub alarm: bool,
    /// It waits for a game to end (a self-test's news; anything already tried waits too).
    pub after_game: bool,
    /// Why it was not shown at once.
    pub why: Shown,
    /// Its line is in the action log.
    pub logged: bool,
    /// Its sound was due, and played.
    pub heard: bool,
}

impl DriveNews {
    pub fn of(ev: &AlertEvent, why: Shown) -> DriveNews {
        DriveNews { subject: ev.subject.clone(), title: ev.title.clone(), body: ev.body.clone(), alarm: ev.level == Level::Alarm, rank: ev.value as u8, why, ..Default::default() }
    }

    pub fn event(&self) -> AlertEvent {
        let level = if self.alarm { Level::Alarm } else { Level::Notice };
        AlertEvent { kind: Kind::Health, level, subject: self.subject.clone(), value: f64::from(self.rank), title: self.title.clone(), body: self.body.clone() }
    }
}

/// How long to wait before a notification that failed is tried again: 1, 2, 4 minutes and so on, at most an hour.
/// In memory only, so a fresh start tries at once.
#[derive(Default)]
pub struct Backoff(std::collections::BTreeMap<String, (i64, i64)>);

impl Backoff {
    const FIRST_S: i64 = 60;
    const MOST_S: i64 = 3600;

    pub fn due(&self, what: &str, now_s: i64) -> bool {
        // A clock that was set back does not make the wait longer than it was.
        self.0.get(what).is_none_or(|&(next, wait)| now_s >= next || next - now_s > wait)
    }

    pub fn failed(&mut self, what: &str, now_s: i64) {
        let wait = self.0.get(what).map_or(Self::FIRST_S, |&(_, w)| (w * 2).min(Self::MOST_S));
        self.0.insert(what.into(), (now_s + wait, wait));
    }

    pub fn done(&mut self, what: &str) {
        self.0.remove(what);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;
    const UTC: fn(i64) -> i64 = |_| 0;

    fn on(from: &str, to: &str) -> Quiet {
        Quiet { enabled: true, from: from.into(), to: to.into() }
    }

    fn at(day: i64, h: i64, m: i64) -> i64 {
        day * DAY + h * 3600 + m * 60
    }

    #[test]
    fn the_hours_run_over_midnight_and_the_same_time_twice_means_none() {
        let q = on("23:00", "08:00");
        for (h, m, quiet) in [(22, 59, false), (23, 0, true), (0, 0, true), (7, 59, true), (8, 0, false), (15, 0, false)] {
            assert_eq!(q.covers(at(100, h, m), &UTC), quiet, "{h}:{m}");
        }
        let noon = on("12:00", "13:00");
        assert!(noon.covers(at(1, 12, 30), &UTC) && !noon.covers(at(1, 13, 0), &UTC) && !noon.covers(at(1, 0, 30), &UTC));
        assert!((0..24).all(|h| !on("08:00", "08:00").covers(at(1, h, 0), &UTC)));
        assert!(!Quiet { enabled: false, ..q.clone() }.covers(at(1, 0, 0), &UTC));
        // Two hours east: 22:00 UTC is midnight there.
        assert!(q.covers(at(1, 22, 0), &|_| 7200) && !q.covers(at(1, 6, 0), &|_| 7200));
    }

    #[test]
    fn the_nights_the_clocks_change_follow_the_clock_on_the_wall() {
        // Forward: at 01:00 UTC on day 10 the clock jumps from 02:00 to 03:00.
        let forward = |t: i64| if t < at(10, 1, 0) { 3600 } else { 7200 };
        let q = on("23:00", "02:30");
        assert!(q.covers(at(10, 0, 59), &forward), "01:59 on the clock");
        assert!(!q.covers(at(10, 1, 0), &forward), "03:00 on the clock: the end was skipped, and it is over");
        // Back: at 01:00 UTC the clock goes from 03:00 to 02:00, and 02:00 to 02:30 are quiet a second time.
        let back = |t: i64| if t < at(10, 1, 0) { 7200 } else { 3600 };
        assert!(q.covers(at(10, 0, 0), &back) && !q.covers(at(10, 0, 45), &back), "02:00, then 02:45");
        assert!(q.covers(at(10, 1, 0), &back) && !q.covers(at(10, 1, 30), &back), "02:00 again, over at 02:30");
    }

    #[test]
    fn a_broken_value_is_the_default_and_never_an_unreadable_config() {
        let read = |text: &str| serde_json::from_str::<crate::config::Config>(text).unwrap();
        assert_eq!(read("{}").quiet, Quiet::default());
        for broken in [r#"{"quiet":7}"#, r#"{"quiet":"always"}"#, r#"{"quiet":null}"#, r#"{"quiet":{"enabled":"yes","from":"25:00","to":8}}"#] {
            assert_eq!(read(broken).quiet, Quiet::default(), "{broken}");
        }
        let kept = read(r#"{"quiet":{"enabled":true,"from":"junk","to":"06:30"},"sounds_enabled":false}"#);
        assert_eq!(kept.quiet, on("23:00", "06:30"));
        assert!(!kept.sounds_enabled, "the rest of the file is read");
        for bad in ["8:00", "08:60", "24:00", "0800", "-1:00", "+8:00", ""] {
            assert_eq!(minute_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_summary_names_three_and_counts_all() {
        let mut held = Waiting::default();
        assert_eq!(held.summary(), None);
        held.hold("A");
        assert_eq!(held.summary().unwrap(), ("While it was quiet: 1 message".into(), "A\nIt is also in History, under Messages.".into()));
        for t in ["A", "B", "C", "D", "E"] {
            held.hold(t);
        }
        assert_eq!(held.summary().unwrap(), ("While it was quiet: 6 messages".into(), "A\nB\nC\nand 2 more\nAll are in History, under Messages.".into()));
        // One that came while the summary was on its way waits for the next.
        let summed = held.clone();
        held.hold("F");
        held.told(&summed);
        assert_eq!(held.count, 1);
        held.told(&held.clone());
        assert_eq!(held, Waiting::default());
    }
}
