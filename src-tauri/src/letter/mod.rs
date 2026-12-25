//! The monthly letter (version 6, design 5). When a calendar month (local time) is over, Lunaris writes one
//! short letter for it from what it already keeps: game sessions, the day figures of "What is normal", the
//! main drive's free space (read once a day into `letter-free.json`), the package log, the action log and the
//! "What changed?" notes. A figure whose source is missing, cut short or unreadable is left out of the letter
//! (`None`), never shown as zero, and the letter says some figures were not kept. A month with fewer than seven
//! days of data gets no letter. Letters are small files in `letters/` in the state folder (private, tmp + rename).
//!
//! Nothing here notifies, plays a sound or touches the tray: the window asks, and shows a quiet card.

pub mod gather;
pub mod months;
pub mod store;

use crate::changes::Event;
use crate::games::pergame::{week_parts, WeekHours};
use crate::games::summary::{canon_keys, Line};
use crate::tempbase::{Day, Fig, Part};
use serde::{Deserialize, Serialize};

pub use months::{id_of, month_bounds, month_of, month_to_build, parse_id, previous_month};

/// A month needs this many days with data before a letter is written.
pub const MIN_DAYS: usize = 7;
/// The letter names this many games and this many changes.
pub const TOP_GAMES: usize = 3;
pub const TOP_CHANGES: usize = 3;
/// The sentence the letter carries when something was left out.
pub const INCOMPLETE: &str = "Some figures were not kept for this month.";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TopGame {
    pub name: String,
    pub hours: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hottest {
    pub day_start_s: i64,
    /// "processor", "graphics card" or "hottest drive".
    pub part: String,
    /// "under load" or "idle".
    pub when: String,
    pub temp_c: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Drive {
    pub start_free_bytes: u64,
    pub end_free_bytes: u64,
    pub from_s: i64,
    pub to_s: i64,
}

/// One reading of the main drive's free space, once a day.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FreeDay {
    /// Local day number (days since 1970-01-01).
    pub d: i64,
    pub free: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Letter {
    /// "2026-11".
    pub id: String,
    pub year: i32,
    pub month: u32,
    pub built_s: i64,
    pub data_days: u32,
    pub hours: Option<f32>,
    /// When the games log began inside this month (its first session), so the hours cover only part of it.
    #[serde(default)]
    pub hours_since_s: Option<i64>,
    pub top_games: Option<Vec<TopGame>>,
    /// Hours per local week of the sessions of the month (weeks with play only).
    pub weeks: Option<Vec<WeekHours>>,
    pub hottest: Option<Hottest>,
    pub drive: Option<Drive>,
    pub updates: Option<u32>,
    pub alerts: Option<u32>,
    pub crashes: Option<u32>,
    pub biggest: Option<Vec<Event>>,
    /// True when any figure above is `None`.
    pub incomplete: bool,
}

/// What the month's sources gave. `None`: that source was missing, cut short or unreadable.
#[derive(Clone, Debug, Default)]
pub struct Inputs {
    pub lines: Vec<Line>,
    pub days: Vec<Day>,
    pub free: Vec<FreeDay>,
    /// Package runs and kept notes of the month, together (`None` unless both could be read for the whole month).
    pub events: Option<Vec<Event>>,
    pub updates: Option<u32>,
    pub alerts: Option<u32>,
    pub crashes: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Fewer than `MIN_DAYS` days of data (how many there were).
    NotEnough(usize),
    Letter(Box<Letter>),
}

/// How much a change weighs when choosing the three biggest: a base by kind and the first number in its
/// title (packages, apps or gigabytes), so "Updated 40 packages" outweighs "Updated 2 packages" and 1.18 TB outweighs
/// 9 GB.
pub fn weight(e: &Event) -> u32 {
    let base = match e.kind.as_str() {
        crate::changes::K_SERVICES => 80,
        crate::changes::K_CRASHES => 70,
        crate::changes::K_DRIVE => 60,
        crate::changes::K_UPDATES => 50,
        crate::changes::K_TEMP => 45,
        crate::changes::K_STARTUP => 30,
        crate::changes::K_APPS => 20,
        _ => 0,
    };
    let from = |s: &str, part: fn(char) -> bool| s.find(|c| !part(c)).unwrap_or(s.len());
    // A service is told by its own description, which may hold a number; only "6 services started failing" counts something.
    let named = e.kind == crate::changes::K_SERVICES && !e.title.starts_with(|c: char| c.is_ascii_digit());
    let rest = e.title.find(|c: char| c.is_ascii_digit()).filter(|_| !named).map_or("", |i| &e.title[i..]);
    let (number, after) = rest.split_at(from(rest, |c| c.is_ascii_digit() || c == '.'));
    let after = after.trim_start();
    let gigabytes = match &after[..from(after, |c| c.is_ascii_alphabetic())] {
        "TB" => 1024.0,
        "MB" => 1.0 / 1024.0,
        "KB" | "B" => 0.0,
        _ => 1.0,
    };
    // Not one number ("6.18.2"): what stands before its first dot.
    let n = number.parse::<f64>().ok().or_else(|| number.split('.').next()?.parse().ok()).unwrap_or(0.0);
    if base == 0 { 0 } else { base + (n * gigabytes).min(99.0) as u32 }
}

/// The three biggest of the month's changes (alerts, Lunaris's own actions, game sessions and off periods
/// are counted or shown elsewhere and are not chosen here), the heaviest first, a tie going to the later one.
pub fn biggest(events: &[Event]) -> Vec<Event> {
    let mut v: Vec<&Event> = events.iter().filter(|e| weight(e) > 0).collect();
    v.sort_by(|a, b| weight(b).cmp(&weight(a)).then(b.t.cmp(&a.t)).then_with(|| a.title.cmp(&b.title)));
    v.into_iter().take(TOP_CHANGES).cloned().collect()
}

fn fig_of(d: &Day, p: Part) -> Option<(Fig, &'static str)> {
    let pd = match p {
        Part::Cpu => &d.cpu,
        Part::Gpu => &d.gpu,
        Part::Drive => &d.drive,
    };
    pd.load.map(|f| (f, "under load")).or(pd.idle.map(|f| (f, "idle")))
}

/// The day and part whose usual (median) temperature was highest among the days of `[first_day, last_day]`.
/// Like is compared with like: the "under load" figures when any day has one, otherwise the idle figures (an
/// idle figure never competes with a load figure). Ties go to the earlier day. This is a daily median, not a peak.
pub fn hottest_day(days: &[Day], first_day: i64, last_day: i64, off: &dyn Fn(i64) -> i64) -> Option<Hottest> {
    let inside = || days.iter().filter(|d| d.d >= first_day && d.d <= last_day);
    let load = inside().any(|d| Part::ALL.iter().any(|p| fig_of(d, *p).is_some_and(|x| x.1 == "under load")));
    let want = if load { "under load" } else { "idle" };
    let mut best: Option<(f32, i64, Part)> = None;
    for d in inside() {
        for p in Part::ALL {
            if let Some((f, when)) = fig_of(d, p) {
                if when == want && f.t.is_finite() && best.is_none_or(|b| f.t > b.0 || (f.t == b.0 && d.d < b.1)) {
                    best = Some((f.t, d.d, p));
                }
            }
        }
    }
    best.map(|(t, d, p)| Hottest { day_start_s: crate::timeutil::day_start(d, off), part: p.name().into(), when: want.into(), temp_c: t })
}

/// How close to the month's ends the first and last free-space reading must be.
pub const DRIVE_EDGE_DAYS: i64 = 3;

/// Free space at the start and at the end of the month: the first reading must lie within the first three days
/// and the last within the last three, on different days; otherwise the line is left out.
pub fn drive_change(free: &[FreeDay], first_day: i64, last_day: i64, off: &dyn Fn(i64) -> i64) -> Option<Drive> {
    let mut v: Vec<FreeDay> = free.iter().copied().filter(|f| f.d >= first_day && f.d <= last_day).collect();
    v.sort_by_key(|f| f.d);
    let (a, b) = (v.first()?, v.last()?);
    (a.d != b.d && a.d < first_day + DRIVE_EDGE_DAYS && b.d > last_day - DRIVE_EDGE_DAYS).then(|| Drive { start_free_bytes: a.free, end_free_bytes: b.free, from_s: crate::timeutil::day_start(a.d, off), to_s: crate::timeutil::day_start(b.d, off) })
}

/// Builds the letter for month `(year, month)`.
pub fn build(year: i32, month: u32, inp: &Inputs, off: &dyn Fn(i64) -> i64, now_s: i64) -> Outcome {
    use crate::timeutil::day_of;
    let (from, to) = month_bounds(year, month, off);
    let (first_day, last_day) = (day_of(from, off), day_of(to - 1, off));
    let mine: Vec<&Line> = inp.lines.iter().filter(|l| l.start_s >= from && l.start_s < to).collect();
    let mut days: std::collections::BTreeSet<i64> = Default::default();
    days.extend(mine.iter().map(|l| day_of(l.start_s, off)));
    days.extend(inp.days.iter().filter(|d| d.d >= first_day && d.d <= last_day && Part::ALL.iter().any(|p| fig_of(d, *p).is_some())).map(|d| d.d));
    days.extend(inp.free.iter().filter(|f| f.d >= first_day && f.d <= last_day).map(|f| f.d));
    if days.len() < MIN_DAYS {
        return Outcome::NotEnough(days.len());
    }
    // The games log counts as kept for this month when it began before the month ended.
    let games_known = inp.lines.iter().any(|l| l.start_s < to);
    let (mut hours, mut top, mut weeks) = (None, None, None);
    if games_known {
        hours = Some(mine.iter().map(|l| l.duration_s.max(0)).sum::<i64>() as f32 / 3600.0);
        let keys = canon_keys(&inp.lines);
        let mut by: std::collections::BTreeMap<String, (i64, String, i64)> = Default::default();
        for (l, k) in inp.lines.iter().zip(keys) {
            if l.start_s >= from && l.start_s < to {
                let e = by.entry(k).or_insert((0, l.name.clone(), l.start_s));
                e.0 += l.duration_s.max(0);
                if l.start_s >= e.2 {
                    e.1 = l.name.clone();
                    e.2 = l.start_s;
                }
            }
        }
        let mut v: Vec<(String, i64, String)> = by.into_iter().map(|(k, (s, n, _))| (k, s, n)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        top = Some(v.into_iter().take(TOP_GAMES).map(|(_, s, n)| TopGame { name: n, hours: s as f32 / 3600.0 }).collect());
        weeks = Some(week_parts(&mine, off));
    }
    let hottest = hottest_day(&inp.days, first_day, last_day, off);
    let drive = drive_change(&inp.free, first_day, last_day, off);
    let big = inp.events.as_ref().map(|e| biggest(e));
    let hours_since_s = inp.lines.iter().map(|l| l.start_s).min().filter(|first| games_known && *first > from + 86_400);
    let mut l = Letter { id: id_of(year, month), year, month, built_s: now_s, data_days: days.len() as u32, hours, hours_since_s, top_games: top, weeks, hottest, drive, updates: inp.updates, alerts: inp.alerts, crashes: inp.crashes, biggest: big, incomplete: false };
    l.incomplete = l.hours.is_none() || l.hottest.is_none() || l.drive.is_none() || l.updates.is_none() || l.alerts.is_none() || l.crashes.is_none() || l.biggest.is_none();
    Outcome::Letter(Box::new(l))
}

/// Writes the letter that is due, if any: the month before the current one, when it has no letter and was not
/// judged too thin. A month is "done" only when its letter was saved or its data genuinely does not qualify
/// (under seven days); a failure never marks it done: it is tried again after `RETRY_AFTER_S`, in memory only.
/// `inputs` is called only when a try is made, so the stores are not copied at every visit. `save` is injected.
pub fn ensure(letters: &store::Letters, now_s: i64, mono_s: u64, off: &dyn Fn(i64) -> i64, inputs: impl FnOnce(i32, u32) -> Inputs, save: impl Fn(&Letter) -> std::io::Result<()>) {
    let Some((y, m)) = month_to_build(now_s, off, &letters.ids(), &letters.seen().tried) else { return };
    let id = id_of(y, m);
    if !letters.may_try(&id, mono_s) {
        return;
    }
    let done = match build(y, m, &inputs(y, m), off, now_s) {
        Outcome::Letter(l) => save(&l).is_ok(),
        // Some days, but under seven: the month genuinely does not qualify. No data at all may be a store that could
        // not be read (or was not loaded yet): that is not final, it is tried again after the waiting time.
        Outcome::NotEnough(0) => false,
        Outcome::NotEnough(_) => letters.mark_tried(&id).is_ok(),
    };
    if done {
        letters.note_done(&id);
    } else {
        letters.note_failed(&id, mono_s);
    }
}

#[cfg(test)]
mod tests;
