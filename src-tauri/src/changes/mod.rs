//! "What changed?" (version 5, 6.4): the things that happened to the PC lately, in one list. Some can be read
//! at the time of asking (the package log, the action log, game sessions, the temperature drifts); the rest only
//! exist as a difference between two looks, so a worker looks every half hour and writes down what differs:
//! apps that appeared or went, start-up entries added, removed or switched, services that started failing,
//! crashes, drive free-space steps and the stretches when nothing was running (the PC was off). Those notes are
//! kept 90 days in `changes.json` (private, tmp + rename, bounded, tolerant of damage).
//!
//! Nothing here names a remote address or a host name: titles are built from program, package, unit and
//! drive-free-space facts only.

pub mod actions;
pub mod gather;
pub mod timeline;

use crate::history::{Metric, Point};
use crate::worker::{self, Flight};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

pub const FILE: &str = "changes.json";
pub const KEEP_S: i64 = 90 * 86_400;
pub const MAX_NOTES: usize = 1500;
/// The window never asks for more than this many days.
pub const MAX_WINDOW_DAYS: i64 = 30;
/// A free-space change of at least this many bytes within one local day is a step.
pub const DRIVE_STEP_BYTES: f64 = 5.0e9;
/// Readings further apart than this mean nothing was running.
pub const OFF_GAP_S: i64 = 30 * 60;
/// A day needs this many hourly readings before its free-space change is trusted.
const DRIVE_MIN_HOURS: usize = 6;
/// More changes than this at once are told as one line with names.
const GROUP_FROM: usize = 6;
const NAMES_SHOWN: usize = 6;
const MAX_APPS: usize = 4000;
const MAX_STARTUP: usize = 600;
const MAX_FAILED: usize = 200;
const MAX_INSTALLED: usize = 20_000;
/// A saved "new" or "gone" line is only called wrong when the package was installed at least this long before it.
const LONG_INSTALLED_S: i64 = 30 * 86_400;
pub const CHECK_EVERY_S: i64 = 1800;
pub const FIRST_CHECK_S: i64 = 300;

// Kinds, as the window knows them.
pub const K_UPDATES: &str = "updates";
pub const K_APPS: &str = "apps";
pub const K_STARTUP: &str = "startup";
pub const K_ACTIONS: &str = "actions";
pub const K_ALERTS: &str = "alerts";
pub const K_CRASHES: &str = "crashes";
pub const K_SERVICES: &str = "services";
pub const K_DRIVE: &str = "drive";
pub const K_TEMP: &str = "temperature";
pub const K_GAMES: &str = "games";
pub const K_POWER: &str = "power";

/// One thing that happened, as the window gets it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Event {
    pub t: i64,
    pub kind: String,
    pub title: String,
    pub detail: String,
    /// The page a click opens, and its argument.
    pub page: String,
    pub arg: Option<String>,
}

/// A written-down change: an event, and a key when the same fact can be seen again (a re-read of the History
/// ring finds the same off period): a note with a key that is already there is replaced, not added.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Note {
    pub key: String,
    pub ev: Event,
}

/// What the last look saw (`None`: not looked yet, so the first look only sets the baseline).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Snap {
    pub apps: Option<BTreeMap<String, String>>,
    pub startup: Option<BTreeMap<String, (String, bool)>>,
    pub failed: Option<Vec<String>>,
    /// Every installed package at that look (the app list holds only some of them).
    pub installed: Option<BTreeSet<String>>,
    /// Ids (or their beginnings, like `game:`) that could not be listed at that look: a drive was not there.
    pub away: BTreeSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub notes: Vec<Note>,
    pub snap: Snap,
    /// When the first look was made: earlier changes of the noted kinds are not known.
    pub started: i64,
}

fn cut(s: &str, n: usize) -> String {
    let c: String = s.chars().filter(|c| !c.is_control()).collect();
    c.trim().chars().take(n).collect()
}

impl Data {
    pub fn tidy(&mut self, now_s: i64) {
        self.notes.retain(|n| n.ev.t >= now_s - KEEP_S && !n.ev.kind.is_empty());
        self.notes.sort_by_key(|n| n.ev.t);
        let extra = self.notes.len().saturating_sub(MAX_NOTES);
        self.notes.drain(..extra);
        for n in &mut self.notes {
            n.key = cut(&n.key, 80);
            n.ev.title = cut(&n.ev.title, 160);
            n.ev.detail = cut(&n.ev.detail, 400);
        }
        if self.snap.apps.as_ref().is_some_and(|m| m.len() > MAX_APPS) {
            self.snap.apps = None;
        }
        if self.snap.startup.as_ref().is_some_and(|m| m.len() > MAX_STARTUP) {
            self.snap.startup = None;
        }
        if self.snap.failed.as_ref().is_some_and(|m| m.len() > MAX_FAILED) {
            self.snap.failed = None;
        }
        if self.snap.installed.as_ref().is_some_and(|m| m.len() > MAX_INSTALLED) {
            self.snap.installed = None;
        }
    }

    /// Drops saved "New app" and "App gone" lines about a package that the package log proves wrong: it is
    /// installed now, and was installed long before the line with no removal in between. (Older versions
    /// compared the app list, which holds only some packages.) Grouped lines and everything else stay.
    fn drop_false_package_lines(&mut self, installed: &BTreeSet<String>, others: &BTreeSet<String>, log: &str) {
        self.notes.retain(|n| {
            if n.ev.kind != K_APPS {
                return true;
            }
            let Some(name) = n.ev.title.strip_prefix("New app: ").or_else(|| n.ev.title.strip_prefix("App gone: ")) else { return true };
            if !installed.contains(name) || others.contains(name) {
                return true;
            }
            // The last time the log installed or removed it, up to the line's own time.
            let mut last: Option<(i64, bool)> = None;
            for line in log.lines() {
                let Some((stamp, rest)) = line.strip_prefix('[').and_then(|l| l.split_once("] [ALPM] ")) else { continue };
                let mut words = rest.split(' ');
                let (Some(what @ ("installed" | "removed")), Some(pkg)) = (words.next(), words.next()) else { continue };
                if let Some(t) = crate::updates::pacmanlog::parse_stamp(stamp).filter(|t| pkg == name && *t <= n.ev.t) {
                    last = Some((t, what == "installed"));
                }
            }
            !last.is_some_and(|(t, there)| there && n.ev.t - t >= LONG_INSTALLED_S)
        });
    }

    /// Adds a note; one with the same non-empty key is replaced.
    pub fn put(&mut self, n: Note) {
        if !n.key.is_empty() {
            if let Some(old) = self.notes.iter_mut().find(|o| o.key == n.key) {
                *old = n;
                return;
            }
        }
        self.notes.push(n);
    }
}

fn note(t: i64, kind: &str, title: String, detail: String, page: &str, key: String) -> Note {
    Note { key, ev: Event { t, kind: kind.into(), title, detail, page: page.into(), arg: None } }
}

/// "a, b, c and 4 more".
pub fn names_text(names: &[String]) -> String {
    let shown: Vec<&str> = names.iter().take(NAMES_SHOWN).map(String::as_str).collect();
    let mut s = shown.join(", ");
    if names.len() > NAMES_SHOWN {
        s.push_str(&format!(" and {} more", names.len() - NAMES_SHOWN));
    }
    s
}

// ---- differences (pure) ----

/// Apps that appeared or went between two looks (id to name). A package row (`pkg:<name>`) is in the list
/// only some of the time, so it is new only when the package was not installed at the last look (`had`), and
/// gone only when it is not installed now (`has`); when that is not known, nothing is said about it.
pub fn diff_apps(old: &BTreeMap<String, String>, new: &BTreeMap<String, String>, had: Option<&BTreeSet<String>>, has: Option<&BTreeSet<String>>, t: i64) -> Vec<Note> {
    let really = |id: &str, set: Option<&BTreeSet<String>>| id.strip_prefix("pkg:").is_none_or(|p| set.is_some_and(|s| !s.contains(p)));
    let added: Vec<String> = new.iter().filter(|(k, _)| !old.contains_key(*k) && really(k, had)).map(|(_, v)| cut(v, 60)).collect();
    let gone: Vec<String> = old.iter().filter(|(k, _)| !new.contains_key(*k) && really(k, has)).map(|(_, v)| cut(v, 60)).collect();
    let mut out = Vec::new();
    for (names, one, many) in [(added, "New app", "new apps"), (gone, "App gone", "apps gone")] {
        match names.len() {
            0 => {}
            n if n >= GROUP_FROM => out.push(note(t, K_APPS, format!("{n} {many}"), names_text(&names), "apps", String::new())),
            _ => out.extend(names.into_iter().map(|nm| note(t, K_APPS, format!("{one}: {nm}"), String::new(), "apps", String::new()))),
        }
    }
    out
}

/// Start-up entries added, removed, or switched on or off (id to label and whether it starts).
pub fn diff_startup(old: &BTreeMap<String, (String, bool)>, new: &BTreeMap<String, (String, bool)>, t: i64) -> Vec<Note> {
    let mut out = Vec::new();
    for (id, (label, on)) in new {
        let label = cut(label, 60);
        match old.get(id) {
            None => out.push(note(t, K_STARTUP, format!("Start-up entry added: {label}"), if *on { "It starts with the session.".into() } else { "It is switched off.".into() }, "startup", String::new())),
            Some((_, was)) if was != on => out.push(note(t, K_STARTUP, format!("{label} {} at start-up", if *on { "switched on" } else { "switched off" }), String::new(), "startup", String::new())),
            _ => {}
        }
    }
    for (id, (label, _)) in old {
        if !new.contains_key(id) {
            out.push(note(t, K_STARTUP, format!("Start-up entry removed: {}", cut(label, 60)), String::new(), "startup", String::new()));
        }
    }
    out
}

/// What systemd's unit files end with, and what they leave in a name that had another sign there.
const UNIT_KINDS: [&str; 11] = [".service", ".socket", ".timer", ".path", ".mount", ".automount", ".swap", ".target", ".scope", ".slice", ".device"];

/// "example-sync" for `example-sync.service`.
pub(crate) fn unit_label(name: &str) -> String {
    UNIT_KINDS.iter().find_map(|k| name.strip_suffix(k)).unwrap_or(name).replace("\\x2d", "-")
}

/// A service by its own description when it has one, else by its name.
fn service_name(unit: &str, described: &BTreeMap<String, String>) -> String {
    let d = described.get(unit).map_or("", |d| d.trim().trim_end_matches('.'));
    cut(&unit_label(if d.is_empty() { unit } else { d }), 80)
}

/// The page saved with these lines stays "logs", its name up to version 11: an older version put back still knows it,
/// and the window leads it to the page of today (the table in renderer/js/lib/route.js).
const LOGS_PAGE: &str = "logs";

/// Services that are failing now and were not at the last look (unit names; `described` has their descriptions).
pub fn diff_failed(old: &[String], new: &[String], described: &BTreeMap<String, String>, t: i64) -> Vec<Note> {
    let fresh: Vec<String> = new.iter().filter(|n| !old.contains(n)).map(|n| service_name(n, described)).collect();
    if fresh.len() >= GROUP_FROM {
        return vec![note(t, K_SERVICES, format!("{} services started failing", fresh.len()), names_text(&fresh), LOGS_PAGE, String::new())];
    }
    fresh.into_iter().map(|n| note(t, K_SERVICES, format!("{n} started failing"), "Lunaris noticed it at its next look; it may have failed a little earlier.".into(), LOGS_PAGE, String::new())).collect()
}

/// Stretches without a reading: `(last reading before, first reading after)`.
pub fn off_periods(points: &[Point]) -> Vec<(i64, i64)> {
    points.windows(2).filter(|w| w[1].t_s - w[0].t_s >= OFF_GAP_S).map(|w| (w[0].t_s, w[1].t_s)).collect()
}

/// How long a stretch was. Up to a week it is exact to the minute, so that it agrees with the two times next to it.
fn span_text(s: i64) -> String {
    let m = (s + 30) / 60;
    let days = |d: i64| format!("{d} day{}", if d == 1 { "" } else { "s" });
    let rest = |m: i64| if m >= 60 { format!("{} h {:02} min", m / 60, m % 60) } else { format!("{m} min") };
    match (m / 1440, m % 1440) {
        (0, r) => rest(r),
        (7.., _) => days((m + 720) / 1440),
        (d, 0) => days(d),
        (d, r) => format!("{} {}", days(d), rest(r)),
    }
}

/// "on Friday from about 0:50 to 8:00", "from about Tuesday 17:50 to Wednesday 18:40". The days are always named,
/// because the line is kept and read again on later days; from six days on the dates are there too.
fn stretch_text(a: i64, b: i64, off: &dyn Fn(i64) -> i64) -> String {
    use crate::letter::months::{civil_from_days, MONTH_NAMES};
    use crate::timeutil::day_of;
    // Day 0, 1 January 1970, was a Thursday.
    const DAYS: [&str; 7] = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];
    let (from, to) = (day_of(a, off), day_of(b, off));
    let clock = |t: i64| {
        let l = (t + off(t)).rem_euclid(86_400);
        format!("{}:{:02}", l / 3600, (l % 3600) / 60)
    };
    let name = |day: i64| {
        let n = DAYS[day.rem_euclid(7) as usize];
        let (_, m, d) = civil_from_days(day);
        if to - from < 6 { n.to_string() } else { format!("{n} {d} {}", MONTH_NAMES[m as usize - 1]) }
    };
    if from == to {
        return format!("on {} from about {} to {}", name(from), clock(a), clock(b));
    }
    format!("from about {} {} to {} {}", name(from), clock(a), name(to), clock(b))
}

fn off_note(a: i64, b: i64, off: &dyn Fn(i64) -> i64) -> Note {
    note(b, K_POWER, format!("Back on after {}", span_text(b - a)), format!("Nothing was running {}: the PC was off or asleep, or Lunaris was closed.", stretch_text(a, b, off)), "history", format!("off:{a}"))
}

/// Notes for the off periods in a set of readings.
pub fn off_notes(points: &[Point], off: &dyn Fn(i64) -> i64) -> Vec<Note> {
    off_periods(points).into_iter().map(|(a, b)| off_note(a, b, off)).collect()
}

/// Notes kept by a version that left out the days say them now: both times are in the note itself.
fn reword_off_notes(d: &mut Data, off: &dyn Fn(i64) -> i64) {
    for n in &mut d.notes {
        if let Some(a) = n.key.strip_prefix("off:").and_then(|a| a.parse::<i64>().ok()).filter(|a| *a < n.ev.t) {
            *n = off_note(a, n.ev.t, off);
        }
    }
}

/// Notes kept by a version that wrote a signal's code ("It stopped with SIGSEGV.") and unit names say it in words now.
fn reword_codes(d: &mut Data) {
    let units = |text: &str| -> String {
        let word = |w: &str| match w.strip_suffix(',') {
            Some(w) => format!("{},", unit_label(w)),
            None => unit_label(w),
        };
        text.split(' ').map(word).collect::<Vec<_>>().join(" ")
    };
    for ev in d.notes.iter_mut().map(|n| &mut n.ev) {
        match ev.kind.as_str() {
            K_CRASHES => {
                if let Some(signal) = ev.detail.strip_prefix("It stopped with ") {
                    ev.detail = crate::crashes::signal_sentence(signal.trim_end_matches('.'));
                }
            }
            K_SERVICES => {
                ev.title = units(&ev.title);
                ev.detail = units(&ev.detail);
            }
            _ => {}
        }
    }
}

/// Per local day, how much the main drive's used space changed (read from the readings, hour by hour); a day
/// that moved by at least 5 GB gets a note at the hour of its biggest move.
pub fn drive_notes(points: &[Point], total_bytes: Option<u64>, off: &dyn Fn(i64) -> i64) -> Vec<Note> {
    use crate::timeutil::day_of;
    let Some(total) = total_bytes.filter(|t| *t > 0) else { return Vec::new() };
    let mut hours: BTreeMap<i64, (f64, u32)> = BTreeMap::new();
    for p in points {
        if let Some((avg, _)) = p.v[Metric::MainDriveUsed.index()].filter(|x| x.0.is_finite()) {
            let e = hours.entry(p.t_s.div_euclid(3600)).or_insert((0.0, 0));
            e.0 += f64::from(avg);
            e.1 += 1;
        }
    }
    let series: Vec<(i64, f64)> = hours.into_iter().map(|(h, (s, n))| (h * 3600, s / f64::from(n) / 100.0 * total as f64)).collect();
    let mut by_day: BTreeMap<i64, Vec<(i64, f64)>> = BTreeMap::new();
    for (t, used) in series {
        by_day.entry(day_of(t, off)).or_default().push((t, used));
    }
    let mut out = Vec::new();
    for (day, s) in by_day {
        if s.len() < DRIVE_MIN_HOURS {
            continue;
        }
        let net = s[s.len() - 1].1 - s[0].1;
        if net.abs() < DRIVE_STEP_BYTES {
            continue;
        }
        // The hour with the biggest move in the direction of the net change.
        let at = s.windows(2).max_by(|a, b| ((a[1].1 - a[0].1) * net.signum()).total_cmp(&((b[1].1 - b[0].1) * net.signum()))).map_or(s[0].0, |w| w[1].0);
        let moved = crate::size::bytes(net.abs().round() as u64);
        let title = if net > 0.0 { format!("Free space on the main drive fell by about {moved}") } else { format!("Free space on the main drive grew by about {moved}") };
        out.push(note(at, K_DRIVE, title, "Measured within one day on the drive that holds the system.".into(), "storage", format!("drive:{day}")));
    }
    out
}

/// Notes for crashes (program names only).
pub fn crash_notes(crashes: &[crate::crashes::Crash]) -> Vec<Note> {
    crashes
        .iter()
        .map(|c| note(c.time_s, K_CRASHES, format!("{} crashed", cut(c.program(), 60)), crate::crashes::signal_sentence(&c.signal), LOGS_PAGE, format!("crash:{}", cut(&c.id, 60))))
        .collect()
}

// ---- what a look saw ----

#[derive(Clone, Debug, Default)]
pub struct Observed {
    pub apps: Option<BTreeMap<String, String>>,
    pub startup: Option<BTreeMap<String, (String, bool)>>,
    /// The names of the units that are failing, and what each says it is.
    pub failed: Option<Vec<String>>,
    pub described: BTreeMap<String, String>,
    /// The installed packages, from the same read as `apps`.
    pub installed: Option<BTreeSet<String>>,
    /// Ids (or their beginnings) that cannot be listed just now.
    pub away: BTreeSet<String>,
    /// The package log, read only once (to tidy lines saved before `installed` was kept).
    pub package_log: Option<PathBuf>,
    pub crashes: Vec<crate::crashes::Crash>,
    pub points: Vec<Point>,
    pub total_bytes: Option<u64>,
}

// ---- the store ----

pub struct ChangeLog {
    path: PathBuf,
    data: Mutex<Data>,
    pace: Mutex<Option<i64>>,
    flight: Arc<AtomicBool>,
    /// False when the file could not be read at the start (until a write puts a good file in its place).
    readable: AtomicBool,
}

pub fn load(path: &std::path::Path, now_s: i64) -> Data {
    load_checked(path, now_s).unwrap_or_default()
}

/// The kept notes; `None` when the file is there but cannot be read or understood (a file that is not there
/// yet is simply empty). The per-game page uses this so "could not read" is never shown as "nothing changed".
pub fn load_checked(path: &std::path::Path, now_s: i64) -> Option<Data> {
    use std::io::Read;
    let f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(Data::default()),
        Err(_) => return None,
    };
    let mut buf = Vec::new();
    f.take(4 * 1024 * 1024).read_to_end(&mut buf).ok()?;
    let mut d: Data = serde_json::from_slice(&buf).ok()?;
    d.tidy(now_s);
    Some(d)
}

impl ChangeLog {
    pub fn open(path: PathBuf, now_s: i64) -> ChangeLog {
        let mut loaded = load_checked(&path, now_s);
        let readable = AtomicBool::new(loaded.is_some());
        if let Some(d) = &mut loaded {
            reword_off_notes(d, &crate::timeutil::local_offset_s);
            reword_codes(d);
        }
        ChangeLog { path, data: Mutex::new(loaded.unwrap_or_default()), pace: Mutex::new(None), flight: Arc::new(AtomicBool::new(false)), readable }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Data> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The notes that fall in a window, and when the noting began (0: not yet).
    pub fn notes_between(&self, from: i64, to: i64) -> (Vec<Event>, i64) {
        let g = self.lock();
        (g.notes.iter().filter(|n| n.ev.t >= from && n.ev.t <= to).map(|n| n.ev.clone()).collect(), g.started)
    }

    /// Like `notes_between`, but `None` when the kept notes could not be read.
    pub fn notes_between_checked(&self, from: i64, to: i64) -> Option<Vec<Event>> {
        self.readable.load(std::sync::atomic::Ordering::SeqCst).then(|| self.notes_between(from, to).0)
    }

    /// Takes in one look: the differences from the last look become notes (the first look only sets the
    /// baseline for apps, start-up entries and failing services). Memory only; `flush` writes.
    pub fn absorb(&self, o: Observed, now_s: i64, off: &dyn Fn(i64) -> i64) {
        let mut g = self.lock();
        if g.started == 0 {
            g.started = now_s;
        }
        if let Some(new) = o.apps {
            let had = g.snap.installed.take();
            if let (None, Some(has), Some(log)) = (&had, &o.installed, &o.package_log) {
                if let Some(text) = crate::updates::pacmanlog::read_tail(log, crate::updates::pacmanlog::TAIL_BYTES) {
                    // Names that rows which are not packages carry, then or now: their lines may be about those.
                    let others = g.snap.apps.iter().flatten().chain(&new).filter(|(id, _)| !id.starts_with("pkg:")).map(|(_, v)| cut(v, 60)).collect();
                    g.drop_false_package_lines(has, &others, &text);
                }
            }
            // What cannot be listed now is kept as it was and not compared; what could not be listed last time
            // is not called new.
            let was_away = std::mem::replace(&mut g.snap.away, o.away);
            let in_set = |set: &BTreeSet<String>, id: &str| set.iter().any(|p| id.starts_with(p.as_str()));
            let mut new = new;
            new.retain(|id, _| !in_set(&g.snap.away, id));
            new.extend(g.snap.apps.iter().flatten().filter(|(id, _)| in_set(&g.snap.away, id)).map(|(k, v)| (k.clone(), v.clone())));
            if let Some(mut old) = g.snap.apps.take() {
                for (id, name) in new.iter().filter(|(id, _)| in_set(&was_away, id)) {
                    old.entry(id.clone()).or_insert_with(|| name.clone());
                }
                for n in diff_apps(&old, &new, had.as_ref(), o.installed.as_ref(), now_s) {
                    g.put(n);
                }
            }
            g.snap.apps = Some(new);
            g.snap.installed = o.installed;
        }
        if let Some(new) = o.startup {
            if let Some(old) = g.snap.startup.take() {
                for n in diff_startup(&old, &new, now_s) {
                    g.put(n);
                }
            }
            g.snap.startup = Some(new);
        }
        if let Some(new) = o.failed {
            if let Some(old) = g.snap.failed.take() {
                for n in diff_failed(&old, &new, &o.described, now_s) {
                    g.put(n);
                }
            }
            g.snap.failed = Some(new);
        }
        let derived = crash_notes(&o.crashes).into_iter().chain(off_notes(&o.points, off)).chain(drive_notes(&o.points, o.total_bytes, off));
        for n in derived {
            g.put(n);
        }
        g.tidy(now_s);
    }

    /// Writes the notes (a worker's job; the copy is made under the lock, the write is not).
    pub fn flush(&self) {
        let copy = self.lock().clone();
        if let Ok(body) = serde_json::to_vec(&copy) {
            if crate::history::ring::save_bytes(&self.path, &body).is_ok() {
                self.readable.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
    }

    /// Called on every sampler tick: only decides. The look runs on one worker, first after five minutes and
    /// then every half hour, never while `skip()` (a password window, a game session) says so.
    pub fn tick(self: &Arc<Self>, now_s: i64, skip: impl Fn() -> bool, observe: impl FnOnce() -> Observed + Send + 'static) {
        {
            let mut p = self.pace.lock().unwrap_or_else(|e| e.into_inner());
            if p.is_none() {
                *p = Some(now_s - CHECK_EVERY_S + FIRST_CHECK_S);
            }
            if !worker::every(&mut p, now_s, CHECK_EVERY_S) {
                return;
            }
        }
        if skip() {
            *self.pace.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return;
        }
        let Some(flight) = Flight::take(&self.flight) else { return };
        let me = self.clone();
        worker::spawn("changes", move || {
            let _flight = flight;
            let o = observe();
            me.absorb(o, now_s, &crate::timeutil::local_offset_s);
            me.flush();
        });
    }

    #[cfg(test)]
    fn wait_idle(&self) {
        for _ in 0..500 {
            if !self.flight.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the look never finished");
    }
}

#[cfg(test)]
mod tests;
