//! Quiet hours: when only "not good" and news of a failing drive appear, without a sound, and the rest waits for one
//! short summary afterwards. Pure: the local clock comes in as an offset function (see `timeutil`).

use crate::alerts::{AlertEvent, Kind, Level};
use crate::health::fscount::Rise;
use crate::messages::Shown;
use serde::{Deserialize, Deserializer, Serialize};

const FROM: &str = "23:00";
const TO: &str = "08:00";
/// How many titles the summary names.
const NAMED: usize = 3;
/// How many messages that came while a summary was on its way are kept for the next one.
const MOST_NEXT: usize = 500;
/// How many titles wait for a further summary because the first had no room for them. Those that come at most once a day
/// must be named to count as told, so they have more room than the others, which are in the list of messages anyway.
const MOST_REST: usize = 9;
const MOST_REST_DAILY: usize = 50;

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
    /// What those of them that come at most once a day are remembered by (see `told`), and their titles: told when the
    /// summary is.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<(String, Level, String)>,
    /// While a summary is on its way: what came since, for the next one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<Vec<Held>>,
    /// What the summary has no room to name: that is not told yet, and is in the next one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rest: Vec<Unnamed>,
    /// This is what an earlier summary did not name.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Debug, Default)]
#[serde(default)]
pub struct Unnamed {
    title: String,
    /// How many messages had this title, and what they are remembered by.
    times: u32,
    keys: Vec<(String, Level)>,
}

/// The title of one that waits, and what it is remembered by.
type Held = (String, Option<(String, Level)>);

impl Waiting {
    pub fn hold(&mut self, title: &str, key: Option<(String, Level)>) {
        if let Some(next) = &mut self.next {
            if next.len() < MOST_NEXT {
                next.push((title.into(), key));
            }
            return;
        }
        self.add(Unnamed { title: title.into(), times: 1, keys: key.into_iter().collect() });
    }

    fn add(&mut self, new: Unnamed) {
        self.count = self.count.saturating_add(new.times);
        if self.titles.len() < NAMED && !self.titles.contains(&new.title) {
            self.titles.push(new.title.clone());
        }
        if self.titles.contains(&new.title) {
            self.named = self.named.saturating_add(new.times);
            self.keys.extend(new.keys.into_iter().map(|(k, l)| (k, l, new.title.clone())));
        } else if let Some(same) = self.rest.iter_mut().find(|r| r.title == new.title) {
            same.times = same.times.saturating_add(new.times);
            same.keys.extend(new.keys);
        } else if self.rest.iter().filter(|r| r.keys.is_empty() == new.keys.is_empty()).count() < if new.keys.is_empty() { MOST_REST } else { MOST_REST_DAILY } {
            self.rest.push(new);
        }
    }

    /// Whether this is among what waits.
    pub fn has(&self, key: &str, level: Level) -> bool {
        let next = self.next.iter().flatten().filter_map(|h| h.1.as_ref());
        self.keys.iter().any(|k| k.0 == key && k.1 == level) || next.chain(self.rest.iter().flat_map(|r| &r.keys)).any(|k| k.0 == key && k.1 == level)
    }

    /// This was told by itself, so no summary has to.
    pub fn leave_out(&mut self, key: &str, level: Level) {
        if self.next.is_some() {
            return;
        }
        if let Some(i) = self.keys.iter().position(|k| k.0 == key && k.1 == level) {
            let (_, _, title) = self.keys.remove(i);
            (self.count, self.named) = (self.count.saturating_sub(1), self.named.saturating_sub(1));
            // Nothing else has this title: whatever is told once a day has a key.
            if !self.keys.iter().any(|k| k.2 == title) {
                self.titles.retain(|t| *t != title);
            }
        } else if let Some((r, i)) = self.rest.iter_mut().find_map(|r| r.keys.iter().position(|k| k.0 == key && k.1 == level).map(|i| (r, i))) {
            r.keys.remove(i);
            (r.times, self.count) = (r.times.saturating_sub(1), self.count.saturating_sub(1));
            self.rest.retain(|r| r.times > 0);
        }
        if self.count == 0 {
            *self = Waiting::default();
        }
    }

    /// What a summary made now would tell. From here on others wait for the next one, until `told` or `not_told`.
    pub fn sum(&mut self) -> Waiting {
        // Lunaris was closed before it knew what came of the last one.
        self.not_told();
        let now = self.clone();
        self.next = Some(Vec::new());
        now
    }

    /// The summary has appeared: what it did not name and what came since still wait. Gives what was told with it.
    pub fn told(&mut self) -> Vec<(String, Level)> {
        let done = std::mem::take(self);
        self.more = !done.rest.is_empty();
        done.rest.into_iter().for_each(|r| self.add(r));
        done.next.into_iter().flatten().for_each(|(title, key)| self.hold(&title, key));
        done.keys.into_iter().map(|(k, l, _)| (k, l)).collect()
    }

    /// The summary has not appeared: everything waits for the next try.
    pub fn not_told(&mut self) {
        self.next.take().into_iter().flatten().for_each(|(title, key)| self.hold(&title, key));
    }

    /// The summary; `None` when nothing waits.
    pub fn summary(&self) -> Option<(String, String)> {
        let n = self.count;
        if n == 0 {
            return None;
        }
        let title = format!("While it was quiet: {n} {}message{}", if self.more { "more " } else { "" }, if n == 1 { "" } else { "s" });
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
    /// The troubles of the drive it is news of (see `health::verdict::troubles`); empty in one of version 13.
    pub fresh: Vec<String>,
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
    /// Of a file system's error counter: what was counted, so that more of it is told in the same message; and when
    /// Lunaris saw the newest of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rise: Option<Rise>,
    pub at: i64,
}

impl DriveNews {
    pub fn of(ev: &AlertEvent, why: Shown) -> DriveNews {
        DriveNews { subject: ev.subject.clone(), title: ev.title.clone(), body: ev.body.clone(), alarm: ev.level == Level::Alarm, rank: ev.value as u8, why, ..Default::default() }
    }

    pub fn event(&self) -> AlertEvent {
        let level = if self.alarm { Level::Alarm } else { Level::Notice };
        AlertEvent { kind: Kind::Health, level, subject: self.subject.clone(), value: f64::from(self.rank), title: self.title.clone(), body: self.body.clone() }
    }

    /// Of a file system's error counter, which is never told over a game.
    pub fn counted(rise: Rise, why: Shown, now_s: i64) -> DriveNews {
        DriveNews { at: now_s, after_game: true, rise: Some(rise.clone()), ..DriveNews::of(&rise.event(), why) }
    }

    /// What a drive's verdict is remembered by once it was told: the drive with each trouble the verdict names. Another
    /// trouble of the same drive is another message, also at the same level.
    pub fn troubles(&self, salt: &str) -> Vec<String> {
        self.keys(&self.named(), salt)
    }

    /// The same for the troubles it is news of, without those that are over by now. `has`: what the drive has.
    pub fn news_of(&self, has: Option<&Vec<String>>, salt: &str) -> Vec<String> {
        let over = has.map_or_else(Vec::new, |h| crate::health::verdict::fresh(h, &self.fresh()));
        self.keys(&self.fresh().into_iter().filter(|t| !over.contains(t)).collect::<Vec<_>>(), salt)
    }

    /// The troubles it is news of; one of version 13 does not say, so all it names.
    pub fn fresh(&self) -> Vec<String> {
        if self.fresh.is_empty() { self.named() } else { self.fresh.clone() }
    }

    fn named(&self) -> Vec<String> {
        let reason = self.title.strip_prefix(&self.subject).and_then(|t| t.split_once(" \u{2014} ")).map_or(self.title.as_str(), |t| t.1);
        crate::health::verdict::troubles(reason)
    }

    fn keys(&self, troubles: &[String], salt: &str) -> Vec<String> {
        troubles.iter().map(|t| crate::told::key(Kind::Health, &format!("{}:{t}", self.id), salt)).collect()
    }

    /// What this news is about: a newer one about the same takes its place, or is told with it.
    pub fn about(&self) -> &str {
        match &self.rise {
            Some(r) => &r.key,
            None if self.id.is_empty() => &self.title,
            None => &self.id,
        }
    }

    /// Adds what the same counter has counted since: one message with both.
    fn add(&mut self, newer: DriveNews) {
        let (Some(old), Some(new)) = (self.rise.take(), newer.rise) else { return };
        let rise = old.with(&new);
        *self = DriveNews::counted(rise, if self.why == Shown::Yes { newer.why } else { self.why }, newer.at);
    }

    /// This has appeared and waits no more. What was added to it while it was on its way still does.
    pub fn gone_out(&self, waiting: &mut Vec<DriveNews>) {
        waiting.retain(|n| n != self);
        let Some(told) = &self.rise else { return };
        for n in waiting.iter_mut().filter(|n| n.about() == self.about()) {
            if let Some(all) = &n.rise {
                *n = DriveNews::counted(all.after(told), n.why, n.at);
            }
        }
    }

    /// Puts this among what waits. At most 20.
    pub fn join(mut self, waiting: &mut Vec<DriveNews>) {
        if let Some(same) = waiting.iter_mut().find(|n| self.rise.is_some() && n.rise.is_some() && n.about() == self.about()) {
            return same.add(self);
        }
        // What waited at the same level was not told: this is news of it too.
        for n in waiting.iter().filter(|n| !self.id.is_empty() && n.id == self.id && n.rank == self.rank) {
            let more: Vec<String> = n.fresh().into_iter().filter(|t| !self.fresh.contains(t)).collect();
            self.fresh.extend(more);
            // Nor does what did not wait for a game begin to.
            self.after_game &= n.after_game;
        }
        waiting.retain(|n| self.id.is_empty() || n.id != self.id);
        waiting.push(self);
        let extra = waiting.len().saturating_sub(20);
        waiting.drain(..extra);
    }
}

/// Up to version 12 every rise of a drive's counter that waited was a message of its own: they become one.
pub fn one_message_each(waiting: &mut Vec<DriveNews>) {
    const COUNTED: &str = ": its file system counted ";
    let count = |n: &DriveNews| if n.rise.is_none() && n.id.is_empty() { n.title.strip_prefix(&n.subject)?.strip_prefix(COUNTED)?.split(' ').next()?.parse::<u64>().ok() } else { None };
    // Only what says the same: another text is another trouble.
    let same = |n: &DriveNews| (n.subject.clone(), n.body.clone());
    let mut sums: std::collections::BTreeMap<(String, String), u64> = Default::default();
    for (n, c) in waiting.iter().filter_map(|n| Some((n, count(n)?))) {
        let sum = sums.entry(same(n)).or_default();
        *sum = sum.saturating_add(c);
    }
    // The newest stays, with all that was counted.
    let mut seen = std::collections::BTreeSet::new();
    let mut kept: Vec<DriveNews> = waiting.drain(..).rev().filter(|n| count(n).is_none() || seen.insert(same(n))).collect();
    kept.reverse();
    for n in &mut kept {
        if let (Some(own), Some(all)) = (count(n), sums.get(&same(n))) {
            if own != *all {
                (n.title, n.logged) = (format!("{}{COUNTED}{all} more errors", n.subject), false);
            }
        }
    }
    *waiting = kept;
}

/// The message after an update, until it has appeared: a game or a mute was in the way, or the desktop did not take it.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub why: Shown,
    /// When it was found.
    pub at: i64,
    /// Its line is in the action log, so it was tried.
    pub logged: bool,
}

/// How long after something happened its message says when that was.
const LATE_S: i64 = 300;

/// The end of a message that comes late. `what`: "This was", or what else happened then.
pub fn late(what: &str, at: i64, now_s: i64, off: &dyn Fn(i64) -> i64) -> String {
    if at > 0 && now_s - at > LATE_S { format!(" {what} {}.", crate::timeutil::when(at, now_s, off)) } else { String::new() }
}

/// How long to wait before a notification that failed is tried again: 1, 2, 4 minutes and so on, at most an hour.
/// In memory only, so a fresh start tries at once. When the desktop takes messages again, those that failed follow one a
/// minute, not all together.
#[derive(Clone, Default)]
pub struct Backoff {
    failed: std::collections::BTreeMap<String, Try>,
    /// When one that had failed before went out.
    last: Option<i64>,
}

#[derive(Clone, Copy)]
struct Try {
    at: i64,
    next: i64,
    wait: i64,
    heard: bool,
    /// What it was about is over: when it comes back it is new.
    over: bool,
}

impl Backoff {
    const FIRST_S: i64 = 60;
    const MOST_S: i64 = 3600;
    /// One that was not tried again for this long is over: what comes then is new.
    const OVER_S: i64 = 4 * 3600;

    /// Whether this message failed before, and what it is about still goes on.
    pub fn failed_before(&self, what: &str, now_s: i64) -> bool {
        self.failed.get(what).is_some_and(|t| !t.over && now_s - t.next < Self::OVER_S)
    }

    /// Whether this is the next try of one that failed, which is in the action log already; and if so, whether its sound
    /// was heard. When its time has passed for longer than it takes to have its turn, it was no longer so for a while:
    /// then it is written down, and heard, like any other.
    pub fn just_failed(&self, what: &str, now_s: i64) -> Option<bool> {
        self.failed.get(what).filter(|t| (0..t.wait + 600).contains(&(now_s - t.at))).map(|t| t.heard)
    }

    /// `again`: it failed before Lunaris was started, which only its caller knows.
    pub fn due(&self, what: &str, now_s: i64, again: bool) -> bool {
        // A clock that was set back does not make the wait longer than it was.
        let its_time = self.failed.get(what).is_none_or(|t| t.over || now_s >= t.next || t.next - now_s > t.wait);
        let its_turn = self.last.is_none_or(|t| !(0..60).contains(&(now_s - t)));
        its_time && (its_turn || !again && !self.failed_before(what, now_s))
    }

    pub fn failed(&mut self, what: &str, now_s: i64, heard: bool) {
        let before = self.failed.get(what).filter(|_| self.failed_before(what, now_s));
        let wait = before.map_or(Self::FIRST_S, |t| (t.wait * 2).min(Self::MOST_S));
        let heard = heard || self.just_failed(what, now_s) == Some(true);
        self.failed.retain(|_, t| now_s - t.next < Self::OVER_S);
        self.failed.insert(what.into(), Try { at: now_s, next: now_s + wait, wait, heard, over: false });
    }

    /// It has appeared, so the others need not wait longer either: each at its turn.
    pub fn done(&mut self, what: &str, now_s: i64, again: bool) {
        if self.failed.remove(what).is_some() || again {
            self.last = Some(now_s);
        }
        self.failed.values_mut().for_each(|t| t.next = t.next.min(now_s));
    }

    /// What these are about is over. When it comes back it need not wait for the next try, however long ago the last one
    /// was. (That one was written down and heard is still known, for what goes up and down.)
    pub fn over(&mut self, which: impl Fn(&str) -> bool) {
        self.failed.iter_mut().filter(|(what, _)| which(what)).for_each(|(_, t)| t.over = true);
    }

    /// Something new came to it, which was not tried yet.
    pub fn afresh(&mut self, what: &str) {
        self.failed.remove(what);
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
        held.hold("A", None);
        assert_eq!(held.summary().unwrap(), ("While it was quiet: 1 message".into(), "A\nIt is also in History, under Messages.".into()));
        for t in ["A", "B", "C", "D", "E"] {
            held.hold(t, None);
        }
        assert_eq!(held.summary().unwrap(), ("While it was quiet: 6 messages".into(), "A\nB\nC\nand 2 more\nAll are in History, under Messages.".into()));
    }

    #[test]
    fn what_comes_while_the_summary_is_on_its_way_is_named_in_the_next_one() {
        let start = || {
            let mut held = Waiting::default();
            ["A", "B", "C", "D"].into_iter().for_each(|t| held.hold(t, Some((t.to_lowercase(), Level::Notice))));
            let first = held.sum();
            assert_eq!(first.summary().unwrap().1, "A\nB\nC\nand 1 more\nAll are in History, under Messages.");
            // One of them has the title of one that is being told.
            ["E", "A", "A"].into_iter().for_each(|t| held.hold(t, Some((t.to_lowercase(), Level::Alarm))));
            assert!(held.has("a", Level::Notice) && held.has("e", Level::Alarm) && !held.has("e", Level::Notice));
            held
        };
        let mut held = start();
        assert_eq!(held.told().into_iter().map(|k| k.0).collect::<Vec<_>>(), ["a", "b", "c"], "what it called \"1 more\" is not told");
        assert_eq!(held.summary().unwrap(), ("While it was quiet: 4 more messages".into(), "D\nE\nA\nAll are in History, under Messages.".into()));
        assert!(held.has("d", Level::Notice));
        held.sum();
        assert_eq!(held.told().len(), 4);
        assert_eq!(held, Waiting::default());
        // It did not appear: all of them are in the next one. Closed in the middle: the same.
        let mut held = start();
        let saved = serde_json::to_string(&held).unwrap();
        held.not_told();
        assert_eq!(held.summary().unwrap(), ("While it was quiet: 7 messages".into(), "A\nB\nC\nand 2 more\nAll are in History, under Messages.".into()));
        assert_eq!(serde_json::from_str::<Waiting>(&saved).unwrap().sum(), held);
        // Version 12 reads what it knows of it.
        let v: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!((&v["count"], &v["named"], v["titles"].as_array().unwrap().len()), (&4.into(), &3.into(), 3));
        assert_eq!(serde_json::to_string(&Waiting::default()).unwrap(), r#"{"count":0,"named":0,"titles":[]}"#);
    }

    #[test]
    fn what_a_summary_cannot_name_waits_for_the_next_and_the_list_of_that_is_bounded() {
        // Twenty crashes that are in the list of messages anyway, and between them eight things that are told once a day.
        let mut held = Waiting::default();
        for i in 0..20 {
            held.hold(&format!("crash {i}"), None);
            held.hold(&format!("crash {i}"), None);
            if i % 2 == 0 && i < 16 {
                held.hold(&format!("drive {i}"), Some((format!("d{i}"), Level::Notice)));
            }
        }
        let (mut named, mut told, mut titles) = (Vec::new(), 0, Vec::new());
        while let Some((title, body)) = held.sum().summary() {
            named.extend(body.lines().filter(|l| l.starts_with("crash") || l.starts_with("drive")).map(String::from));
            told += held.told().len();
            titles.push(title);
        }
        assert_eq!((named.len(), told), (3 + 9 + 7, 8), "{named:?}");
        assert_eq!((titles[0].as_str(), titles.len()), ("While it was quiet: 48 messages", 7));
        assert_eq!(held.next.take(), Some(vec![]));
        held.more = false;
        assert_eq!(held, Waiting::default());
    }

    #[test]
    fn what_was_told_by_itself_is_not_in_the_summary() {
        let mut held = Waiting::default();
        for t in ["A", "B", "C", "D", "E"] {
            held.hold(t, Some((t.to_lowercase(), Level::Notice)));
        }
        held.hold("a crash", None);
        for k in ["b", "d", "nothing"] {
            held.leave_out(k, Level::Notice);
        }
        assert!(!held.has("b", Level::Notice) && !held.has("d", Level::Notice) && held.has("e", Level::Notice));
        assert_eq!(held.sum().summary().unwrap(), ("While it was quiet: 4 messages".into(), "A\nC\nand 2 more\nAll are in History, under Messages.".into()));
        assert_eq!(held.told().len(), 2);
        assert_eq!(held.summary().unwrap(), ("While it was quiet: 2 more messages".into(), "E\na crash\nAll are in History, under Messages.".into()));
        let mut one = Waiting { more: true, ..Waiting::default() };
        one.hold("A", Some(("a".into(), Level::Notice)));
        one.leave_out("a", Level::Notice);
        assert_eq!(one, Waiting::default());
    }

    #[test]
    fn what_is_over_need_not_wait_when_it_comes_back() {
        let mut b = Backoff::default();
        (0..8).for_each(|i| b.failed("a", 1000 + i, i == 0));
        b.failed("b", 1007, false);
        assert!(!b.due("a", 1100, false));
        b.over(|w| w == "a");
        assert!(b.due("a", 1100, false) && !b.failed_before("a", 1100) && !b.due("b", 1010, false));
        // Up and down: written down and heard is remembered, and the pauses start small again.
        assert_eq!(b.just_failed("a", 1100), Some(true));
        b.failed("a", 1100, false);
        assert_eq!((b.just_failed("a", 1101), b.failed_before("a", 1101)), (Some(true), true));
        assert!(!b.due("a", 1159, false) && b.due("a", 1160, false));
    }

    #[test]
    fn those_that_failed_follow_one_a_minute_once_one_has_appeared() {
        let mut b = Backoff::default();
        for w in ["a", "b", "c"] {
            assert!(b.due(w, 1000, false));
            b.failed(w, 1000, w == "a");
        }
        assert!(!b.due("a", 1059, false) && b.due("a", 1060, false) && b.due("new", 1000, false));
        (0..7).for_each(|i| b.failed("b", 1060 + i, false));
        assert!(!b.due("b", 4600, false), "an hour at most, and not less");
        assert_eq!((b.just_failed("a", 1060), b.just_failed("b", 1066), b.just_failed("new", 1060)), (Some(true), Some(false), None));
        // Hot, then not, and hot again an hour later: that is heard and written down like any other.
        assert_eq!((b.just_failed("a", 1000 + 659), b.just_failed("a", 1000 + 661)), (Some(true), None));
        b.done("a", 2000, false);
        assert!(!b.due("b", 2000, false) && !b.due("c", 2059, false) && !b.due("from before the start", 2030, true));
        assert!(b.due("new", 2000, false), "a message that did not fail does not wait for them");
        assert!(b.due("b", 2060, false) && b.due("c", 2060, false));
        b.done("b", 2060, false);
        assert!(!b.due("c", 2119, false) && b.due("c", 2120, false));
        // The clock was set back.
        assert!(b.due("c", 100, false));
        // Half a day later it is not the same message any more.
        assert!(b.failed_before("c", 2120 + 3600) && !b.failed_before("c", 2120 + 12 * 3600));
    }

    fn rise(key: &str, grown: u64) -> Rise {
        Rise { key: key.into(), owner: "Samsung SSD 970 PRO".into(), grown, checks: true, ..Default::default() }
    }

    #[test]
    fn news_of_one_counter_that_waits_is_one_message_with_all_that_was_counted() {
        let mut v = Vec::new();
        for i in 0..30 {
            DriveNews::counted(rise("a", 2), if i == 0 { Shown::Yes } else { Shown::Game }, 1000 + i).join(&mut v);
        }
        DriveNews::counted(rise("b", 1), Shown::Yes, 1100).join(&mut v);
        DriveNews { id: "d".into(), title: "verdict".into(), ..Default::default() }.join(&mut v);
        assert_eq!(v.iter().map(|n| (n.title.as_str(), n.at)).collect::<Vec<_>>(), [("Samsung SSD 970 PRO: its file system counted 60 more errors", 1029), ("Samsung SSD 970 PRO: its file system counted 1 more error", 1100), ("verdict", 0)]);
        // More came while it was on its way to the screen: only that is told next.
        let mut v = Vec::new();
        DriveNews::counted(rise("a", 5), Shown::Yes, 1).join(&mut v);
        let on_its_way = v[0].clone();
        DriveNews::counted(rise("a", 2), Shown::Yes, 2).join(&mut v);
        on_its_way.gone_out(&mut v);
        assert_eq!(v.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(), ["Samsung SSD 970 PRO: its file system counted 2 more errors"]);
        v[0].clone().gone_out(&mut v);
        assert!(v.is_empty());
        // A warning by itself is other news than errors that were counted: it is said as well.
        let mut v = Vec::new();
        DriveNews::counted(Rise { odd: true, ..rise("a", 0) }, Shown::Yes, 1).join(&mut v);
        assert_eq!(v[0].title, "Samsung SSD 970 PRO: the system wrote a warning during a check");
        DriveNews::counted(rise("a", 3), Shown::Yes, 2).join(&mut v);
        DriveNews::counted(rise("a", 1), Shown::Yes, 3).join(&mut v);
        assert_eq!((v.len(), v[0].title.as_str()), (1, "Samsung SSD 970 PRO: its file system counted 4 more errors"));
        assert_eq!(v[0].body, "The system wrote a warning during a check. Back up what matters. The Drives page says more.");
        // Damage that a check found is not lost behind errors that came later.
        let mut v = Vec::new();
        DriveNews::counted(Rise { places: 2, left: 2, own: true, ..rise("a", 5) }, Shown::Yes, 1).join(&mut v);
        let first = v[0].body.clone();
        DriveNews::counted(rise("a", 1), Shown::Yes, 2).join(&mut v);
        assert_eq!((v[0].title.as_str(), &v[0].body), ("Samsung SSD 970 PRO: its file system counted 6 more errors", &first));
        assert!(first.contains("found 2 damaged places") && first.contains("the file system's own records"), "{first}");
    }

    #[test]
    fn twenty_messages_that_version_12_kept_of_one_drive_become_one() {
        let old = |subject: &str, n: u64| DriveNews { subject: subject.into(), title: format!("{subject}: its file system counted {n} more error{}", if n == 1 { "" } else { "s" }), body: "The Drives page says more.".into(), logged: true, ..Default::default() };
        let mut v: Vec<DriveNews> = (1..=18).map(|n| old("Samsung SSD 970 PRO", n)).collect();
        v.push(old("Other drive", 4));
        v.push(DriveNews { body: "Reading or writing failed.".into(), ..old("Other drive", 2) });
        v.push(DriveNews { id: "d".into(), subject: "Other drive".into(), title: "Other drive: replace soon".into(), ..Default::default() });
        one_message_each(&mut v);
        assert_eq!(v.iter().map(|n| (n.title.as_str(), n.logged)).collect::<Vec<_>>(), [("Samsung SSD 970 PRO: its file system counted 171 more errors", false), ("Other drive: its file system counted 4 more errors", true), ("Other drive: its file system counted 2 more errors", true), ("Other drive: replace soon", false)]);
        let before = v.clone();
        one_message_each(&mut v);
        assert_eq!(v, before);
    }

    #[test]
    fn a_message_that_comes_late_says_when_it_was() {
        let t = 1_798_118_220;
        assert_eq!((late("This was", t, t + 300, &UTC), late("This was", 0, t, &UTC), late("This was", t + 900, t, &UTC)), (String::new(), String::new(), String::new()));
        assert_eq!(late("This was", t, t + 3600, &UTC), " This was at 13:17.");
        assert_eq!(late("The last one was", t, t + 86_400, &UTC), " The last one was on 24 December 2026 at 13:17.");
    }
}
