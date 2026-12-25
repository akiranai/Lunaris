//! What each fan did over the last weeks (version 13): per fan and local day, how long it was read, how long it
//! turned and how long it stood still. One question is answered from it: does this fan always turn? A fan that does
//! and stands still is spoken of whatever the heat (see `fanwatch`); of any other one only the heat rules speak.
//!
//! It always turns when it turned for most of an hour or more on at least seven days, and never stood still in the
//! thirty days up to the one it last turned on. That last day is the end, not today: a dead fan stays known as one
//! that always turned for as long as it is dead.
//!
//! Not counted as standing still: the first minutes after the start, after a wake-up and after the sensor's driver came
//! (some fans start late, some chips need a moment to read), and moments of `MOMENTS_S` in all: false readings, or a
//! worn fan that sticks before it dies. One that was told always counts. It counts once it is over: until then it may
//! be a dead fan. It is over when the fan has turned for some minutes, or for longer than it stood: a loose plug lets
//! a dead one turn now and then.
//!
//! A fan is known by its chip and number, its name, and the place its chip sits in, with the board's name. When one of
//! them is another one (a new board, two equal hubs that changed places, a driver that counts its fans anew), what was
//! learned is forgotten and learned again: it may be another fan. A chip without a place is not remembered.
//!
//! Memory only, but for one small private file, written by a worker (see `FanWatch::tick`). A file that cannot be read
//! is an empty one: a week later the fans are known again, and until then the heat rules speak as they always did.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const FILE: &str = "fan-days.json";
/// Days that count, up to the last one a fan turned on.
pub const KEEP_DAYS: i64 = 30;
/// A fan has to be seen turning on this many days ...
pub const NEED_DAYS: usize = 7;
/// ... each with this many seconds of readings.
pub const DAY_COUNTS_S: i64 = 3600;
/// Standing still for longer than this in all, in the days that count, is not "always turns". Of 400 made-up fans that
/// stuck for some seconds before they died, 394 were told with it and 274 with none allowed; of 400 that rest not one
/// more was. With three minutes some of those were.
pub const MOMENTS_S: i64 = 120;
/// How long a fan that always turns must stand still before that is said.
pub const STILL_S: i64 = 180;
/// The first minutes after the start, a wake-up or the sensor's coming say nothing about a fan that stands still.
pub const SETTLE_S: i64 = 300;
/// It turns again, and not only for as long as a loose plug holds. Made-up dead fans with a plug that held for one to
/// five minutes now and then were told on every day with this, and on one of fifty with a minute; those that rest got
/// no more cards.
const BACK_S: i64 = 300;
pub const MAX_FANS: usize = 64;
/// A day and a time that no real reading gets to.
const MAX_DAY: i64 = 1_000_000;
const MAX_S: i64 = 1_000_000_000;
/// The largest file there can be is about 150 KB.
const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// One local day a fan turned on (`d`: days since 1970), in seconds: read, turning, and a standing still that ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    pub d: i64,
    pub read: i64,
    pub turned: i64,
    pub still: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fan {
    pub label: String,
    pub place: String,
    pub days: Vec<Day>,
    /// The day it was last read on.
    pub read_on: i64,
    /// Seconds of a standing still that is not over, and how long it turned since that began.
    pub open: i64,
    pub turned_since: i64,
    /// When that began, as far as this session goes.
    #[serde(skip)]
    pub stood: Option<i64>,
    /// Until then a standing still says nothing.
    #[serde(skip)]
    pub settles: i64,
}

/// One reading of a fan that is believed.
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub t: i64,
    pub day: i64,
    /// Seconds since the reading before.
    pub step: i64,
    pub turning: bool,
    /// It has turned, or stood still, since then.
    pub since: i64,
}

impl Fan {
    /// It came into the readings, or was away from them for a while (the computer slept).
    pub fn arrived(&mut self, t: i64) {
        (self.stood, self.settles) = (None, t + SETTLE_S);
    }

    /// Takes one reading in. True when what is remembered is worth writing down.
    pub fn note(&mut self, r: Reading) -> bool {
        self.read_on = r.day;
        let step = r.step.max(0);
        if !r.turning {
            if let Some(day) = self.days.iter_mut().rfind(|x| x.d == r.day) {
                day.read += step;
            }
            let before = self.open;
            let stood = *self.stood.get_or_insert(r.since - before);
            if r.t >= self.settles {
                // Long enough to be told is long enough to count, the first minutes with it.
                self.open = if r.t - stood >= STILL_S { r.t - stood } else { before + step };
            }
            return before <= MOMENTS_S && self.open > MOMENTS_S;
        }
        let mut turned = step;
        if self.open > 0 || self.stood.is_some() {
            self.turned_since += step;
            if r.t - r.since < BACK_S && self.turned_since <= self.open {
                // It may be dead still, with a loose plug: this is no day it turned on.
                return false;
            }
            turned = std::mem::take(&mut self.turned_since);
        }
        self.stood = None;
        let was = std::mem::take(&mut self.open);
        let i = self.days.iter().rposition(|x| x.d == r.day).unwrap_or_else(|| {
            let i = self.days.partition_point(|x| x.d < r.day);
            self.days.insert(i, Day { d: r.day, ..Day::default() });
            i
        });
        let day = &mut self.days[i];
        (day.read, day.turned, day.still) = (day.read + turned, day.turned + turned, day.still + was);
        was > 0 || day.turned <= DAY_COUNTS_S + turned
    }

    /// The readings leave it out until it turns, and it has not: so far it has stood still for `stood` seconds, `step` more
    /// than when this was last said. A day that it rests from beginning to end is known from here, also before it was ever
    /// seen turning (most of those are empty connectors). True as for `note`.
    pub fn rests(&mut self, day: i64, step: i64, stood: i64) -> bool {
        self.read_on = day;
        let before = self.open;
        self.open += step.min(stood - SETTLE_S).max(0);
        before <= MOMENTS_S && self.open > MOMENTS_S
    }

    /// The last day it turned on. One that lies ahead is from a clock that was wrong.
    pub fn last_day(&self, today: i64) -> Option<i64> {
        self.days.iter().rev().find(|x| x.d <= today && x.turned > 0).map(|x| x.d)
    }

    /// It turned day after day and never stood still, up to the last day it turned on.
    pub fn always(&self, today: i64) -> bool {
        let Some(last) = self.last_day(today) else { return false };
        let days = || self.days.iter().filter(|x| (last - KEEP_DAYS + 1..=last).contains(&x.d));
        days().filter(|x| x.read >= DAY_COUNTS_S && x.turned * 2 > x.read).count() >= NEED_DAYS && days().map(|x| x.still).sum::<i64>() <= MOMENTS_S
    }

    /// It always turned, and has stood still for long enough as of `t`.
    pub fn stopped(&self, t: i64, today: i64) -> bool {
        t >= self.settles && self.stood.is_some_and(|s| t - s >= STILL_S) && self.always(today)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    /// By the fan's id: chip and number.
    pub fans: BTreeMap<String, Fan>,
    /// Where the fans sat that the owner said may rest, by id (which ones they are is in the state file).
    pub left_alone: BTreeMap<String, String>,
}

impl Data {
    /// Keeps what is recent and sane. Not done at the start: a fan that is there must have been read first.
    pub fn tidy(&mut self, today: i64) {
        for f in self.fans.values_mut() {
            let from = f.last_day(today).unwrap_or(today) - KEEP_DAYS;
            f.days.retain(|x| x.d > from);
            f.days.sort_by_key(|x| x.d);
            f.days.dedup_by_key(|x| x.d);
            f.days.truncate(KEEP_DAYS as usize + 2);
        }
        self.fans.retain(|_, f| f.read_on > today - KEEP_DAYS && (!f.days.is_empty() || f.open > 0));
        while self.fans.len() > MAX_FANS {
            let Some(oldest) = self.fans.iter().min_by_key(|(_, f)| f.read_on).map(|(id, _)| id.clone()) else { return };
            self.fans.remove(&oldest);
        }
    }
}

pub fn load(path: &std::path::Path) -> Data {
    use std::io::Read;
    let Ok(f) = std::fs::File::open(path) else { return Data::default() };
    let mut buf = Vec::new();
    if f.take(MAX_FILE_BYTES).read_to_end(&mut buf).is_err() {
        return Data::default();
    }
    let mut d: Data = serde_json::from_slice(&buf).unwrap_or_default();
    // A file changed by hand, or half a one: nothing in it may be more than there can be.
    let day = 0..=MAX_DAY;
    d.fans.retain(|_, f| day.contains(&f.read_on) && f.days.iter().all(|x| day.contains(&x.d)));
    for f in d.fans.values_mut() {
        f.days.iter_mut().flat_map(|x| [&mut x.read, &mut x.turned, &mut x.still]).chain([&mut f.open, &mut f.turned_since]).for_each(|s| *s = (*s).clamp(0, MAX_S));
    }
    d
}

pub fn save(path: &std::path::Path, d: &Data) -> std::io::Result<()> {
    let body = serde_json::to_vec(d).map_err(std::io::Error::other)?;
    crate::history::ring::save_bytes(path, &body).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A day's readings, one every 10 s from `t`: `(turning, seconds)` each. The fan has just come into the readings.
    fn day(f: &mut Fan, d: i64, spans: &[(bool, i64)]) -> i64 {
        let mut t = d * 86_400 + 36_000;
        f.arrived(t);
        for (turning, secs) in spans {
            t = go(f, t, *turning, *secs);
        }
        t
    }

    fn go(f: &mut Fan, from: i64, turning: bool, secs: i64) -> i64 {
        for n in 0..secs / 10 {
            f.note(Reading { t: from + n * 10, day: (from + n * 10).div_euclid(86_400), step: 10, turning, since: from });
        }
        from + secs
    }

    /// Turned two hours on each of the days `from..to`.
    fn steady(from: i64, to: i64) -> Fan {
        let mut f = Fan::default();
        (from..to).for_each(|d| _ = day(&mut f, d, &[(true, 7200)]));
        f
    }

    #[test]
    fn a_fan_always_turns_after_seven_days_of_an_hour_and_not_before() {
        assert!(!steady(100, 106).always(106) && steady(100, 107).always(107));
        // Days need not follow on each other, and one with less than an hour is none of the seven.
        let mut f = Fan::default();
        (0..6).for_each(|n| _ = day(&mut f, 100 + n * 4, &[(true, 7200)]));
        day(&mut f, 124, &[(true, 3500)]);
        assert!(!f.always(124));
        day(&mut f, 125, &[(true, 3700)]);
        assert!(f.always(125));
        // More than thirty days before the last one is too long ago.
        let mut f = steady(100, 107);
        day(&mut f, 131, &[(true, 60)]);
        assert!(!f.always(131));
        // An empty header that reads some speed now and then does not turn.
        let mut f = Fan::default();
        (100..110).for_each(|d| _ = day(&mut f, d, &[(true, 20), (false, 7200)]));
        assert!(!f.always(110));
    }

    #[test]
    fn one_that_rested_does_not_always_turn_for_thirty_days() {
        let mut f = steady(100, 110);
        day(&mut f, 110, &[(true, 3600), (false, 900), (true, 3600)]);
        assert!(!f.always(110));
        (111..140).for_each(|d| _ = day(&mut f, d, &[(true, 7200)]));
        assert!(!f.always(139), "the thirtieth day");
        day(&mut f, 140, &[(true, 7200)]);
        assert!(f.always(140));
    }

    #[test]
    fn moments_do_not_count_until_they_add_up() {
        // Worn: it sticks for half a minute, now and then.
        let mut f = steady(100, 107);
        for d in [107, 109, 110] {
            day(&mut f, d, &[(true, 3600), (false, 30), (true, 3600)]);
        }
        assert!(f.always(110), "{:?}", f.days);
        // And then dies.
        let t = day(&mut f, 111, &[(true, 3600), (false, 200)]);
        assert!(f.stopped(t, 111));
        // The same time and again is a fan that rests for short.
        for d in [112, 113] {
            day(&mut f, d, &[(true, 3600), (false, 30), (true, 3600)]);
        }
        assert!(!f.always(113));
    }

    #[test]
    fn the_first_minutes_say_nothing() {
        let mut f = Fan::default();
        // It starts four minutes late every day (a slow start, or the chip needs a moment).
        (100..110).for_each(|d| _ = day(&mut f, d, &[(false, 240), (true, 7200)]));
        assert!(f.always(110) && f.days.iter().all(|d| d.still == 0), "{:?}", f.days);
        // The same after a wake-up in the middle of the day.
        let t = day(&mut f, 110, &[(true, 3600)]) + 7200;
        f.arrived(t);
        let t = go(&mut f, t, false, 240);
        go(&mut f, t, true, 600);
        assert!(f.always(110));
        // Half an hour every morning is a fan that rests.
        let mut f = Fan::default();
        (100..110).for_each(|d| _ = day(&mut f, d, &[(false, 1800), (true, 7200)]));
        assert!(!f.always(110));
    }

    #[test]
    fn it_is_told_after_three_minutes_or_five_after_it_came_into_the_readings() {
        let mut f = steady(100, 107);
        let t = day(&mut f, 107, &[(true, 3600), (false, 170)]);
        assert!(!f.stopped(t, 107));
        let t = go(&mut f, t, false, 20);
        assert!(f.stopped(t, 107));
        // From the first reading on, also days later, and as long as it is dead.
        for d in [108, 109, 175] {
            let t = day(&mut f, d, &[(false, 290)]);
            assert!(!f.stopped(t, d), "{d}");
            let t = go(&mut f, t, false, 20);
            assert!(f.stopped(t, d) && f.always(d), "{d}");
        }
        assert_eq!(f.last_day(175), Some(107));
        // Told and over a moment later: that standing still counts too, and it is not told a second time.
        let mut g = steady(100, 107);
        let t = day(&mut g, 107, &[(false, 310)]);
        assert!(g.stopped(t, 107));
        go(&mut g, t, true, 600);
        assert!(!g.always(107), "{:?}", g.days);
        // It turns again: over, and it counts.
        day(&mut f, 176, &[(true, 400)]);
        assert!(!f.stopped(176 * 86_400 + 36_400, 176) && !f.always(176));
        assert!(f.days.last().unwrap().still > MOMENTS_S && f.open == 0);
    }

    #[test]
    fn a_dead_fan_that_twitches_stays_dead() {
        let mut f = steady(100, 107);
        let mut t = day(&mut f, 107, &[(true, 3600), (false, 900)]);
        for _ in 0..5 {
            t = go(&mut f, t, true, 20);
            t = go(&mut f, t, false, 600);
            assert!(f.stopped(t, 107));
        }
        // A plug that holds for some minutes is still a loose one.
        t = go(&mut f, t, true, 240);
        t = go(&mut f, t, false, 10);
        assert!(f.stopped(t, 107));
        t = go(&mut f, t, true, 320);
        assert!(!f.stopped(t, 107) && !f.always(107));
    }

    #[test]
    fn standing_still_while_the_readings_leave_it_out_counts() {
        let mut f = steady(100, 107);
        let left_out = |f: &mut Fan, d: i64, secs: i64| (0..=secs / 10).filter(|n| f.rests(d, 10, n * 10)).count();
        left_out(&mut f, 107, 300);
        assert_eq!((f.open, f.read_on), (0, 107), "the first minutes");
        assert_eq!(left_out(&mut f, 108, 7200), 1, "worth writing once");
        assert_eq!((f.open, f.last_day(108)), (6900, Some(106)));
        // It turns again on another day, from the start on.
        day(&mut f, 109, &[(true, 7200)]);
        assert!(!f.always(109) && f.open == 0);
        // Before it was ever seen turning.
        let mut f = Fan::default();
        left_out(&mut f, 99, 7200);
        (100..110).for_each(|d| _ = day(&mut f, d, &[(true, 7200)]));
        assert!(!f.always(109));
    }

    #[test]
    fn a_clock_that_was_wrong_accuses_no_fan() {
        // Set back by a year: the days that lie ahead say nothing.
        let mut f = steady(500, 510);
        assert!(!f.always(135));
        let t = day(&mut f, 135, &[(true, 60), (false, 900)]);
        assert!(!f.stopped(t, 135));
        // Set ahead by a year for an hour: known anew after seven days, never a wrong word before.
        let mut d = Data::default();
        d.fans.insert("a/fan1".into(), steady(100, 110));
        let f = d.fans.get_mut("a/fan1").unwrap();
        let t = day(f, 500, &[(true, 60), (false, 900)]);
        assert!(!f.stopped(t, 500));
        d.tidy(500);
        day(d.fans.get_mut("a/fan1").unwrap(), 111, &[(true, 3700)]);
        d.tidy(111);
        assert!(!d.fans["a/fan1"].always(111));
    }

    #[test]
    fn what_is_kept_is_bounded_and_fans_that_are_gone_are_dropped() {
        let mut d = Data::default();
        d.fans.insert("a/fan1".into(), steady(100, 300));
        d.fans.insert("a/fan2".into(), steady(100, 250));
        d.fans.insert("a/fan3".into(), Fan { read_on: 299, ..Fan::default() });
        // Dead for a long time, but still read: it stays known.
        let mut dead = steady(100, 200);
        day(&mut dead, 299, &[(false, 600)]);
        d.fans.insert("a/fan4".into(), dead);
        d.tidy(299);
        assert_eq!(d.fans.keys().collect::<Vec<_>>(), ["a/fan1", "a/fan4"]);
        assert!(d.fans.values().all(|f| f.days.len() == 30 && f.always(299)));
        for n in 0..200 {
            d.fans.insert(format!("b/fan{n}"), Fan { read_on: 280 + n % 20, ..steady(290, 299) });
        }
        d.tidy(299);
        assert_eq!(d.fans.len(), MAX_FANS);
        let dir = tempfile::tempdir().unwrap();
        save(&dir.path().join(FILE), &d).unwrap();
        assert!(std::fs::metadata(dir.path().join(FILE)).unwrap().len() < MAX_FILE_BYTES / 4);
    }

    #[test]
    fn the_file_is_private_and_comes_back_the_same_and_a_damaged_one_is_an_empty_one() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        assert_eq!(load(&path), Data::default(), "no file yet");
        let mut d = Data::default();
        let mut f = steady(100, 107);
        day(&mut f, 107, &[(true, 60), (false, 900)]);
        f.label = "Case Fan 2".into();
        d.fans.insert("board/fan2".into(), f);
        save(&path, &d).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let back = load(&path);
        assert_eq!(back.fans["board/fan2"], Fan { stood: None, settles: 0, ..d.fans["board/fan2"].clone() }, "all but what belongs to one session");
        let whole = std::fs::read(&path).unwrap();
        for bad in [&whole[..whole.len() / 2], b"", b"[]", b"null", b"\xff\xfe", br#"{"fans":{"a/fan1":7}}"#] {
            std::fs::write(&path, bad).unwrap();
            assert_eq!(load(&path), Data::default());
        }
        // Numbers no reading gives cannot make a fan one that always turns, nor stop the app.
        std::fs::write(&path, format!(r#"{{"fans":{{"a/fan1":{{"days":[{{"d":{},"read":1}}]}},"a/fan2":{{"read_on":106,"open":{},"days":[{{"d":100,"read":{},"turned":-5,"still":{}}}]}}}},"later":1}}"#, i64::MAX, i64::MAX, i64::MAX, i64::MAX)).unwrap();
        let mut odd = load(&path);
        assert_eq!(odd.fans.keys().collect::<Vec<_>>(), ["a/fan2"]);
        assert!(!odd.fans["a/fan2"].always(106));
        day(odd.fans.get_mut("a/fan2").unwrap(), 107, &[(false, 600), (true, 600)]);
        odd.tidy(107);
    }
}
