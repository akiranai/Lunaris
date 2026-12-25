//! What was told in the last day, so that the same message (the same kind, thing and level) comes at most once a day,
//! also when Lunaris is started again or a drive with a loose cable comes back. Pure: the times come in.
//!
//! "Not good" about a full drive or memory is news again when it had been all right in between: memory that runs full for
//! the second time in an evening can cost someone their work.
//!
//! For what is still so and no news any more: a drive or the memory that is nearly full, a drive's own verdict. A crash,
//! errors that were counted, an update and an empty laptop battery are news each time, and heat has rules of its own
//! (`alerts::Engine`); they remember by themselves.

use crate::alerts::{Kind, Level};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DAY_S: i64 = 86_400;
/// How many things are remembered at most.
const MOST: usize = 200;
/// All right in between: readings with room again for this long in all, without one that was full, and this long after
/// "not good" was last told.
const ROOM_MS: i64 = 10 * 60_000;
const AGAIN_S: i64 = 45 * 60;
/// The count of it is saved in steps of this much.
const STEP_MS: i64 = 30_000;
/// The clock is set to the second all the time; only more than this is a clock that was changed.
const EXACT_S: i64 = 5;

/// The name a thing is remembered by: its kind and a hash made with this install's salt, so that the state file holds no
/// folder, serial number or drive's name.
pub fn key(kind: Kind, thing: &str, salt: &str) -> String {
    format!("{kind:?}:{}", crate::health::udisks::short_id(&format!("told:{kind:?}:{thing}"), "", salt))
}

/// Of one thing: when (seconds since 1970) it was last told as "worth a look" and as "not good" (0 = never), and for how
/// long it has had room again since "not good" was told.
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Once {
    at: [i64; 2],
    #[serde(skip_serializing_if = "is_zero")]
    room_ms: i64,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Told(BTreeMap<String, Once>);

impl Told {
    /// Whether it was told at this level within the last day and nothing new happened since. A time that lies ahead comes from a clock that was changed:
    /// how long ago it was is not known, so it does not count.
    pub fn lately(&self, key: &str, level: Level, now_s: i64) -> bool {
        let new = |o: &Once| level == Level::Alarm && o.room_ms >= ROOM_MS && now_s - o.at[1] >= AGAIN_S;
        self.0.get(key).is_some_and(|o| recent(o.at[level as usize], now_s) && !new(o))
    }

    /// A reading of a drive or the memory: whether it has room (`alerts::has_room`), and how long it has had that since the
    /// reading before. Only readings count: a drive that is away is not all right. Once it was all right that stays so
    /// until "not good" is told again. Gives whether this is to be saved.
    pub fn reading(&mut self, key: &str, room: Option<bool>, for_ms: i64, now_s: i64) -> bool {
        let Some(o) = self.0.get_mut(key).filter(|o| recent(o.at[1], now_s) && o.room_ms < ROOM_MS) else { return false };
        let before = o.room_ms;
        match room {
            Some(true) => o.room_ms += for_ms,
            Some(false) => o.room_ms = 0,
            None => {}
        }
        before / STEP_MS != o.room_ms / STEP_MS
    }

    /// The PC was started again, so its memory was empty.
    pub fn memory_was_emptied(&mut self) {
        let memory = format!("{:?}:", Kind::MemoryFull);
        self.0.iter_mut().filter(|(k, _)| k.starts_with(&memory)).for_each(|(_, o)| o.room_ms = ROOM_MS);
    }

    /// It was told now. "Not good" says "worth a look" as well.
    pub fn note(&mut self, key: &str, level: Level, now_s: i64) {
        let o = self.0.entry(key.into()).or_default();
        o.at[..=level as usize].fill(now_s);
        if level == Level::Alarm {
            o.room_ms = 0;
        }
        self.0.retain(|_, o| o.at.iter().any(|&t| recent(t, now_s)));
        while self.0.len() > MOST {
            let Some(oldest) = self.0.iter().min_by_key(|(_, o)| o.at[0].max(o.at[1])).map(|(k, _)| k.clone()) else { return };
            self.0.remove(&oldest);
        }
    }

    /// The clock was set back by this much: what was told stays as long ago as it was.
    pub fn shift(&mut self, by_s: i64) {
        self.0.values_mut().flat_map(|o| &mut o.at).filter(|t| **t > 0).for_each(|t| *t = t.saturating_add(by_s).max(1));
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

fn recent(t: i64, now_s: i64) -> bool {
    t > 0 && (-EXACT_S..DAY_S).contains(&(now_s - t))
}

/// The clock on the wall next to the time since the PC started, which nobody can change: together they show by how much
/// the clock was set back, also while Lunaris was closed. One that was set forward is left alone: a PC whose own clock
/// stands still while it is off gets the right time from the network after each start, and what was told is older then.
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clock {
    /// Which start of the PC this was (a salted hash).
    pub boot: String,
    pub wall_s: i64,
    pub up_s: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Moved {
    No,
    /// It was set back by this much (a number below zero).
    Back(i64),
    /// It was set back, and nothing says by how much.
    Unknown,
}

impl Clock {
    /// What happened to the clock from this moment to `now`.
    pub fn moved(&self, now: &Clock) -> Moved {
        let passed = now.wall_s.saturating_sub(self.wall_s);
        if self.up_s > 0 && !self.boot.is_empty() && self.boot == now.boot && now.up_s >= self.up_s {
            let by = passed.saturating_sub(now.up_s - self.up_s);
            return if by < -EXACT_S { Moved::Back(by) } else { Moved::No };
        }
        if passed < -EXACT_S { Moved::Unknown } else { Moved::No }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_796_400_000;

    #[test]
    fn the_same_thing_at_the_same_level_counts_for_a_day_and_worse_does_not_wait() {
        let mut t = Told::default();
        t.note("a", Level::Notice, T);
        assert!(t.lately("a", Level::Notice, T) && t.lately("a", Level::Notice, T + DAY_S - 1) && !t.lately("a", Level::Notice, T + DAY_S));
        assert!(!t.lately("a", Level::Alarm, T + 1), "worse is told at once");
        assert!(!t.lately("b", Level::Notice, T + 1));
        t.note("a", Level::Alarm, T + 3600);
        assert!(t.lately("a", Level::Notice, T + DAY_S + 3599), "not good, then worth a look: no news");
        // Never told is not "told in 1970".
        assert!(!Told::default().lately("a", Level::Notice, 5));
        let mut early = Told::default();
        early.note("a", Level::Notice, 5);
        assert!(!early.lately("a", Level::Alarm, 6));
    }

    #[test]
    fn not_good_is_news_again_after_ten_minutes_of_room_and_worth_a_look_is_not() {
        let told = || {
            let mut t = Told::default();
            t.note("a", Level::Alarm, T);
            t
        };
        let hour = T + 3600;
        let mut t = told();
        // Saved at every half minute, not at every reading.
        assert_eq!((1..=119).filter(|i| t.reading("a", Some(true), 5000, T + i * 5)).count(), 19);
        assert!(t.lately("a", Level::Alarm, hour), "five seconds are missing");
        // Between the level and its margin nothing changes; the ten minutes need not be in a row.
        t.reading("a", None, 5000, hour);
        assert!(t.lately("a", Level::Alarm, hour));
        assert!(t.reading("a", Some(true), 5000, hour));
        assert!(t.lately("a", Level::Alarm, T + 2699) && !t.lately("a", Level::Alarm, T + 2700));
        assert!(t.lately("a", Level::Notice, hour));
        // It fills up on the way to "not good": it was all right all the same.
        t.reading("a", Some(false), 5000, hour);
        assert!(!t.lately("a", Level::Alarm, hour));
        // Told: from the start.
        t.note("a", Level::Alarm, hour);
        assert!(t.lately("a", Level::Alarm, hour + 7200));
        // Full once in between: from the start as well, and that is saved.
        let mut t = told();
        t.reading("a", Some(true), 590_000, hour);
        assert!(t.reading("a", Some(false), 5000, hour));
        t.reading("a", Some(true), 590_000, hour);
        assert!(t.lately("a", Level::Alarm, hour));
        // Nothing to count where "not good" was not told.
        let mut t = Told::default();
        t.note("a", Level::Notice, T);
        assert!(!t.reading("a", Some(true), 700_000, T + 5) && !t.reading("b", Some(true), 700_000, T + 5));
        // A fresh start of the PC empties the memory, and no drive.
        let (m, d) = (key(Kind::MemoryFull, "Memory", "s"), key(Kind::DiskFull, "/", "s"));
        let mut t = Told::default();
        [&m, &d].into_iter().for_each(|k| t.note(k, Level::Alarm, T));
        t.memory_was_emptied();
        assert!(!t.lately(&m, Level::Alarm, hour) && t.lately(&d, Level::Alarm, hour));
    }

    #[test]
    fn it_is_bounded_forgets_what_is_old_and_a_time_ahead_silences_nothing() {
        let mut t = Told::default();
        for i in 0..500 {
            t.note(&format!("k{i}"), Level::Notice, T + i);
        }
        assert_eq!(t.0.len(), MOST);
        assert!(t.lately("k499", Level::Notice, T + 500) && !t.lately("k0", Level::Notice, T + 500), "the oldest go first");
        t.note("new", Level::Notice, T + 3 * DAY_S);
        assert_eq!(t.0.len(), 1);
        assert!(!t.lately("new", Level::Notice, T), "a clock that was set back");
        assert!(t.lately("new", Level::Notice, T + 3 * DAY_S - 2), "set to the second");
        // The clock was set back by a known time: it stays as long ago as it was.
        t.shift(-2 * DAY_S);
        assert!(t.lately("new", Level::Notice, T + 2 * DAY_S - 1) && !t.lately("new", Level::Notice, T + 2 * DAY_S));
    }

    #[test]
    fn the_clock_is_followed_on_the_same_start_of_the_pc_and_only_doubted_on_another() {
        let at = |boot: &str, wall_s, up_s| Clock { boot: boot.into(), wall_s, up_s };
        let was = at("one", T, 1000);
        assert_eq!(was.moved(&at("one", T + 60, 1060)), Moved::No);
        assert_eq!(was.moved(&at("one", T + 61, 1060)), Moved::No, "rounding");
        assert_eq!(was.moved(&at("one", T + 60 - 7200, 1060)), Moved::Back(-7200));
        assert_eq!(was.moved(&at("one", T + 60 + 7200, 1060)), Moved::No, "forward: it may have been behind before");
        // Set back by less than the time that passed: the clock alone shows nothing.
        assert_eq!(was.moved(&at("one", T + 3600, 1000 + 20 * 3600)), Moved::Back(-19 * 3600));
        assert_eq!(was.moved(&at("two", T + 3600, 30)), Moved::No);
        assert_eq!(was.moved(&at("two", T - 3600, 30)), Moved::Unknown);
        assert_eq!(was.moved(&at("two", T + 3600, 5000)), Moved::No, "another start that lasted longer already");
        // Nothing noted yet.
        assert_eq!(Clock::default().moved(&at("one", T, 5)), Moved::No);
        assert_eq!(at("", T, 0).moved(&at("", T + 5, 0)), Moved::No);
    }

    #[test]
    fn the_saved_name_says_nothing_and_differs_between_installs() {
        let k = key(Kind::DiskFull, "/run/media/maren/Holiday", "salt");
        assert!(k.starts_with("DiskFull:") && !k.contains("Holiday") && k.len() < 24);
        assert_ne!(k, key(Kind::DiskFull, "/run/media/maren/Holiday", "other"));
        assert_ne!(k, key(Kind::DiskFull, "/run/media/maren/Holidays", "salt"));
        let mut t = Told::default();
        t.note(&k, Level::Alarm, T);
        let text = serde_json::to_string(&t).unwrap();
        assert_eq!(text, format!("{{\"{k}\":{{\"at\":[{T},{T}]}}}}"));
        assert_eq!(serde_json::from_str::<Told>(&text).unwrap(), t);
    }
}
