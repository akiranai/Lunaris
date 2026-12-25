//! Battery history (version 5, 6.3). For every accessory that reports a percentage (a mouse, a
//! headset, a phone; from any of the sources in `devbat`) and for a laptop's own battery, a compact charge log: a point when the level changed by 2 points or more, or every 30 minutes,
//! kept 90 days. From the log, pure functions find the charges (a rise of 20 points or more), the typical days
//! per charge, and when the level will reach 10 per cent at the pace of the last days (not for the laptop's own:
//! that one is counted in hours, see `sample::ownbattery`, and warned about by `lowbattery`). Advice uses the
//! projection once an evening (see `evening`); nothing here notifies or sounds.
//!
//! The sampler's tick only compares numbers in memory (`feed`); the file is written on a worker every ten
//! minutes when something changed, and at quit. The file is private (0600, tmp + rename), bounded (90 days, a
//! few thousand points a device, a handful of devices) and tolerates damage. A device that vanishes keeps its
//! log until its points age out, but is never projected.

use crate::sample::battery::{Battery, Kind};
use crate::sample::ownbattery::Own;
use crate::sample::Sample;
use crate::worker::{self, Flight};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

pub const FILE: &str = "battery-log.json";
pub const KEEP_S: i64 = 90 * 86_400;
/// A point is added when the level moved by at least this many points.
pub const STEP_PCT: u8 = 2;
/// ... or when the last point is this old.
pub const EVERY_S: i64 = 1800;
/// A rise of this many points or more is a charge.
pub const CHARGE_RISE: u8 = 20;
/// The level the projection aims at (the level at which the existing low-battery warning speaks too).
pub const LOW_PCT: u8 = 10;
const MAX_POINTS: usize = 6000;
const MAX_DEVICES: usize = 16;
const MAX_OWN: usize = 4;
/// Above what the largest log can be (about 2.3 MB): a longer file is not read, and its history would be lost.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// A device not seen for this long counts as gone: kept, not projected.
pub const GONE_AFTER_S: i64 = 3600;
/// Days per charge needs this many complete spans.
pub const MIN_SPANS: usize = 2;
/// A "full" discharge span starts at (or above) this level and ends at (or below) the second.
pub const SPAN_FROM_PCT: u8 = 90;
pub const SPAN_TO_PCT: u8 = 40;
/// A span with a hole longer than this (the device was not seen) is not counted: its drain is unknown.
pub const SPAN_MAX_GAP_S: i64 = 3 * 86_400;
/// The projection needs at least this many points, covering this long, and a drop of this many points.
pub const PROJ_MIN_POINTS: usize = 6;
pub const PROJ_MIN_SPAN_S: i64 = 12 * 3600;
pub const PROJ_MIN_DROP: u8 = 3;
/// The slope is taken over this long at most.
pub const PROJ_WINDOW_S: i64 = 7 * 86_400;
/// A slower drain than this (points a day) is "not draining measurably".
pub const PROJ_MIN_PER_DAY: f32 = 0.3;
/// A projection further away than this is not shown.
pub const PROJ_MAX_S: i64 = 120 * 86_400;
/// The evening card speaks after this local hour.
pub const EVENING_HOUR: i64 = 18;
/// A dip of this many points or fewer does not end a charge, and does not start one.
pub const CHARGE_DIP: u8 = 2;
/// One reading that differs from both neighbours by this many points or more is a glitch and is ignored.
pub const SPIKE_PCT: u8 = 15;
/// The dialog gets this many days of points, thinned to about `VIEW_POINTS`.
pub const VIEW_DAYS: i64 = 30;
pub const VIEW_POINTS: usize = 500;

/// One point: when, the level, and whether the device said it was charging.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pt(pub i64, pub u8, pub bool);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Device {
    /// The system's name for the battery (stable while the device stays paired), and the name shown.
    pub key: String,
    pub label: String,
    pub points: Vec<Pt>,
    /// When it was last read (the last point may be older).
    pub last_seen: i64,
    /// The cycle the evening card last spoke for, and when it first did.
    pub fired: Option<(i64, i64)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub devices: Vec<Device>,
    /// The laptop's own batteries, apart from the wireless devices: no evening card or projection can come from them,
    /// and an older version, which does not know this list, does not take them for a device.
    pub computer: Vec<Device>,
    /// Random, made once for this install: a device is known by a hash of its system name and this, so no
    /// hardware address (a Bluetooth device's name holds one) is ever written to a file, sent to the window or
    /// put in an Advice link.
    pub salt: String,
}

/// `dev-` and 12 hex digits.
pub fn is_opaque(key: &str) -> bool {
    key.len() == 16 && key.starts_with("dev-") && key[4..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random_salt() -> String {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut seed = [0u8; 16];
    let got = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut seed)).is_ok();
    let mut h = Sha256::new();
    h.update(seed);
    if !got {
        // No random device: the time and process are still different on every install.
        h.update(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()).to_le_bytes());
        h.update(std::process::id().to_le_bytes());
    }
    hex(&h.finalize()[..16])
}

fn clean_key(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':')).take(60).collect()
}

fn clean_label(s: &str) -> String {
    let c: String = s.chars().filter(|c| !c.is_control()).collect();
    c.trim().chars().take(64).collect()
}

impl Data {
    /// The opaque id of a device: `dev-` and 12 hex digits of a hash of the salt and the system's name.
    pub fn id_for(&self, name: &str) -> String {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(self.salt.as_bytes());
        h.update([0u8]);
        h.update(name.as_bytes());
        format!("dev-{}", hex(&h.finalize()[..6]))
    }

    /// Makes the salt when there is none; true when it did.
    pub fn ensure_salt(&mut self) -> bool {
        if self.salt.len() >= 16 {
            return false;
        }
        self.salt = random_salt();
        true
    }

    /// Old files were keyed by the system's own name: those keys become opaque ids (a log of two names that
    /// hash alike is not possible in practice; if keys collide the points are merged in time order).
    pub fn migrate_keys(&mut self) {
        self.ensure_salt();
        let old = std::mem::take(&mut self.devices);
        for mut d in old {
            if !is_opaque(&d.key) {
                d.key = self.id_for(&d.key);
            }
            match self.devices.iter_mut().find(|x| x.key == d.key) {
                Some(x) => {
                    x.points.append(&mut d.points);
                    x.last_seen = x.last_seen.max(d.last_seen);
                }
                None => self.devices.push(d),
            }
        }
    }

    /// One reading of one device by its system name (turned into the opaque id here; the name is not kept).
    pub fn observe_named(&mut self, now_s: i64, name: &str, label: &str, pct: u8, charging: bool) -> bool {
        self.ensure_salt();
        let key = self.id_for(name);
        self.observe(now_s, &key, label, pct, charging)
    }

    /// The same for one of the laptop's own batteries.
    pub fn observe_own(&mut self, now_s: i64, name: &str, label: &str, pct: u8, charging: bool) -> bool {
        self.ensure_salt();
        let key = self.id_for(name);
        note(&mut self.computer, now_s, &key, label, pct, charging)
    }

    /// Keeps what is sane and recent: points of the last 90 days, in order; at most `MAX_POINTS` a device and
    /// `MAX_DEVICES` devices (the most recently seen).
    pub fn tidy(&mut self, now_s: i64) {
        for (list, most) in [(&mut self.devices, MAX_DEVICES), (&mut self.computer, MAX_OWN)] {
            for d in list.iter_mut() {
                d.key = clean_key(&d.key);
                d.label = clean_label(&d.label);
                d.points.retain(|p| p.0 >= now_s - KEEP_S && p.1 <= 100);
                d.points.sort_by_key(|p| p.0);
                d.points.dedup_by_key(|p| p.0);
                let extra = d.points.len().saturating_sub(MAX_POINTS);
                d.points.drain(..extra);
            }
            list.retain(|d| !d.key.is_empty() && !d.points.is_empty());
            list.sort_by_key(|d| std::cmp::Reverse(d.last_seen.max(d.points.last().map_or(0, |p| p.0))));
            list.truncate(most);
            list.sort_by(|a, b| a.key.cmp(&b.key));
        }
    }

    /// One reading of one device. Returns true when it was written down (a new point).
    pub fn observe(&mut self, now_s: i64, key: &str, label: &str, pct: u8, charging: bool) -> bool {
        note(&mut self.devices, now_s, key, label, pct, charging)
    }
}

fn note(devices: &mut Vec<Device>, now_s: i64, key: &str, label: &str, pct: u8, charging: bool) -> bool {
    let key = clean_key(key);
    if key.is_empty() || pct > 100 {
        return false;
    }
    let at = match devices.iter().position(|d| d.key == key) {
        Some(i) => i,
        None => {
            devices.push(Device { key: key.clone(), ..Default::default() });
            devices.len() - 1
        }
    };
    let d = &mut devices[at];
    d.last_seen = now_s;
    let label = clean_label(label);
    if !label.is_empty() && d.label != label {
        d.label = label;
    }
    let write = match d.points.last() {
        None => true,
        // A clock that went back is not trusted: nothing is written until it catches up.
        Some(l) if now_s <= l.0 => false,
        Some(l) => l.1.abs_diff(pct) >= STEP_PCT || now_s - l.0 >= EVERY_S,
    };
    if write {
        d.points.push(Pt(now_s, pct, charging));
        let extra = d.points.len().saturating_sub(MAX_POINTS);
        d.points.drain(..extra);
    }
    write
}

// ---- charges and spans (pure) ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Charge {
    /// When the level left its low, when the rise stopped, and the levels at both ends.
    pub from_s: i64,
    pub to_s: i64,
    pub from_pct: u8,
    pub to_pct: u8,
}

/// Readings without lone glitches: a point that differs from the one before and the one after by
/// `SPIKE_PCT` points or more (a reading of 20 between two of 58) is dropped.
pub fn despike(points: &[Pt]) -> Vec<Pt> {
    (0..points.len())
        .filter(|&i| {
            if i == 0 || i + 1 == points.len() {
                return true;
            }
            let (a, b, c) = (points[i - 1].1, points[i].1, points[i + 1].1);
            !(b.abs_diff(a) >= SPIKE_PCT && b.abs_diff(c) >= SPIKE_PCT)
        })
        .map(|i| points[i])
        .collect()
}

/// The charges in a log (a rise of `CHARGE_RISE` points or more from the lowest level since the last charge,
/// up to the peak, where a dip of `CHARGE_DIP` points or fewer does not end it), and the index of the point where
/// the current discharge begins (the peak of the last charge, or the first point), in the despiked list.
pub fn charges(points: &[Pt]) -> (Vec<Charge>, usize) {
    charges_raw(&despike(points))
}

fn charges_raw(points: &[Pt]) -> (Vec<Charge>, usize) {
    let mut out = Vec::new();
    let mut start_idx = 0usize;
    let Some(first) = points.first() else { return (out, 0) };
    let (mut low_pct, mut low_t) = (first.1, first.0);
    let mut i = 1;
    while i < points.len() {
        let p = points[i];
        if p.1 < low_pct {
            (low_pct, low_t) = (p.1, p.0);
        } else if p.1 >= low_pct.saturating_add(CHARGE_RISE) {
            // In a charge: follow it to its peak; a small dip on the way does not end it.
            let (mut peak, mut end) = (i, i);
            while end + 1 < points.len() && points[end + 1].1.saturating_add(CHARGE_DIP) >= points[peak].1 {
                end += 1;
                if points[end].1 >= points[peak].1 {
                    peak = end;
                }
            }
            out.push(Charge { from_s: low_t, to_s: points[peak].0, from_pct: low_pct, to_pct: points[peak].1 });
            start_idx = peak;
            (low_pct, low_t) = (points[peak].1, points[peak].0);
            i = end;
        }
        i += 1;
    }
    (out, start_idx)
}

/// How many days a full charge lasted, for each complete span between two charges: it begins at (or above)
/// `SPAN_FROM_PCT` and ends at (or below) `SPAN_TO_PCT`, with no hole longer than `SPAN_MAX_GAP_S` in it.
pub fn full_spans_days(points: &[Pt]) -> Vec<f32> {
    let points = &despike(points)[..];
    let (cs, _) = charges_raw(points);
    let mut out = Vec::new();
    for w in cs.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a.to_pct < SPAN_FROM_PCT || b.from_pct > SPAN_TO_PCT {
            continue;
        }
        let inside: Vec<&Pt> = points.iter().filter(|p| p.0 >= a.to_s && p.0 <= b.from_s).collect();
        if inside.windows(2).any(|x| x[1].0 - x[0].0 > SPAN_MAX_GAP_S) {
            continue;
        }
        let days = (b.from_s - a.to_s) as f32 / 86_400.0;
        if days > 0.2 {
            out.push(days);
        }
    }
    out
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    (n > 0).then(|| if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 })
}

/// The typical days per charge: the median of the full spans, and how many there were. `None` with fewer than
/// `MIN_SPANS` spans.
pub fn days_per_charge(points: &[Pt]) -> (Option<f32>, usize) {
    let spans = full_spans_days(points);
    let n = spans.len();
    (if n >= MIN_SPANS { median(spans) } else { None }, n)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Projection {
    /// When the level should reach `LOW_PCT`, at the pace of the last days (never in the past).
    pub t_low_s: i64,
    /// The pace, in points a day.
    pub per_day: f32,
}

/// When the level will reach 10 per cent at the recent pace. `None` for a device that is gone or charging now,
/// and when the log is too thin: fewer than six points, under twelve hours of them, a drop under three points,
/// or no measurable drain.
pub fn project(points: &[Pt], now_s: i64, present: bool) -> Option<Projection> {
    if !present {
        return None;
    }
    let last = *points.last()?;
    if last.2 || now_s - last.0 > GONE_AFTER_S {
        return None;
    }
    let pts = despike(points);
    let (_, start) = charges_raw(&pts);
    let from = last.0 - PROJ_WINDOW_S;
    let seg: Vec<&Pt> = pts[start..].iter().filter(|p| p.0 >= from).collect();
    if seg.len() < PROJ_MIN_POINTS || seg[seg.len() - 1].0 - seg[0].0 < PROJ_MIN_SPAN_S || seg.iter().any(|p| p.2) {
        return None;
    }
    let top = seg.iter().map(|p| p.1).max()?;
    if top.saturating_sub(last.1) < PROJ_MIN_DROP {
        return None;
    }
    // Least squares: level against days.
    let n = seg.len() as f64;
    let t0 = seg[0].0;
    let xs: Vec<f64> = seg.iter().map(|p| (p.0 - t0) as f64 / 86_400.0).collect();
    let ys: Vec<f64> = seg.iter().map(|p| p.1 as f64).collect();
    let (mx, my) = (xs.iter().sum::<f64>() / n, ys.iter().sum::<f64>() / n);
    let sxx: f64 = xs.iter().map(|x| (x - mx).powi(2)).sum();
    if sxx <= 0.0 {
        return None;
    }
    let slope = xs.iter().zip(&ys).map(|(x, y)| (x - mx) * (y - my)).sum::<f64>() / sxx;
    let per_day = (-slope) as f32;
    if !per_day.is_finite() || per_day < PROJ_MIN_PER_DAY {
        return None;
    }
    let days_left = (last.1 as f32 - LOW_PCT as f32).max(0.0) / per_day;
    let t = last.0 + (days_left * 86_400.0) as i64;
    (t - now_s <= PROJ_MAX_S).then_some(Projection { t_low_s: t.max(now_s), per_day })
}

/// The cycle a log is in: when the current discharge began.
pub fn cycle_start(points: &[Pt]) -> i64 {
    let pts = despike(points);
    let (_, start) = charges_raw(&pts);
    pts.get(start).map_or(0, |p| p.0)
}

// ---- the evening card (pure) ----

/// A device that will probably be at 10 per cent before tomorrow noon, on an evening.
#[derive(Clone, Debug, PartialEq)]
pub struct Evening {
    pub key: String,
    pub label: String,
    pub level: u8,
    pub t_low_s: i64,
    pub per_day: f32,
    pub cycle_s: i64,
}

/// The first local noon after instant `t`, as wall-clock noon (also on a night the clocks change).
pub fn noon_after(t: i64, off: &dyn Fn(i64) -> i64) -> i64 {
    use crate::timeutil::{day_of, local_instant};
    local_instant(day_of(t, off) + 1, 12 * 3600, off)
}

/// A present device that is projected to reach 10 per cent and is still above it.
fn low_soon(d: &Device, now_s: i64) -> Option<Evening> {
    let present = now_s - d.last_seen <= GONE_AFTER_S;
    let last = d.points.last()?;
    let p = project(&d.points, now_s, present)?;
    (last.1 > LOW_PCT).then(|| Evening { key: d.key.clone(), label: d.label.clone(), level: last.1, t_low_s: p.t_low_s, per_day: p.per_day, cycle_s: cycle_start(&d.points) })
}

/// After 18:00 local, for each present device whose projection reaches 10 per cent before the next local noon
/// while it is still above 10. Pure: the clock and the zone are parameters.
pub fn evening_candidates(devices: &[Device], now_s: i64, off: &dyn Fn(i64) -> i64) -> Vec<Evening> {
    if crate::timeutil::hour_of(now_s, off) < EVENING_HOUR {
        return Vec::new();
    }
    let noon = noon_after(now_s, off);
    devices.iter().filter_map(|d| low_soon(d, now_s)).filter(|e| e.t_low_s <= noon).collect()
}

/// The cards to show now, and whether a device was marked as spoken for. A card is new only in the evening (the
/// test above) and only once for each charge; once it has spoken it stays until the next local noon after that
/// evening, or until the charge, whatever the hour and whatever the 18:00 test says now, for as long as the
/// device is still read, still draining and above 10 per cent.
pub fn evening_cards(devices: &mut [Device], now_s: i64, off: &dyn Fn(i64) -> i64) -> (Vec<Evening>, bool) {
    let fresh = evening_candidates(devices, now_s, off);
    let (mut out, mut marked) = (Vec::new(), false);
    for d in devices.iter_mut() {
        let Some(e) = low_soon(d, now_s) else { continue };
        match d.fired {
            Some((c, at)) if c == e.cycle_s => {
                if now_s >= at && now_s < noon_after(at, off) {
                    out.push(e);
                }
            }
            _ => {
                if let Some(n) = fresh.iter().find(|n| n.key == d.key) {
                    d.fired = Some((e.cycle_s, now_s));
                    marked = true;
                    out.push(n.clone());
                }
            }
        }
    }
    (out, marked)
}

/// "later tonight, around 23:30" or "tomorrow morning, around 8:15": when the level is expected to reach 10 per
/// cent, rounded to a quarter of an hour. Only the shapes an evening card can have (tonight, or before noon).
pub fn when_text(t_low_s: i64, now_s: i64, off: &dyn Fn(i64) -> i64) -> String {
    use crate::timeutil::day_of;
    let local = (t_low_s + off(t_low_s)).rem_euclid(86_400);
    let q = (local + 450) / 900 * 900;
    let clock = format!("{}:{:02}", (q / 3600) % 24, (q % 3600) / 60);
    if day_of(t_low_s, off) == day_of(now_s, off) { format!("later tonight, around {clock}") } else { format!("tomorrow morning, around {clock}") }
}

// ---- what the window asks for ----

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DeviceRow {
    pub key: String,
    pub label: String,
    /// Read within the last hour.
    pub present: bool,
    pub level: Option<u8>,
    /// "Low", "Normal"...: all that a device without a percentage says.
    pub level_word: Option<String>,
    pub kind: Kind,
    pub charging: bool,
    /// The system's word for what it does now; "" for one that only has a log left.
    pub status: String,
    pub last_seen: i64,
    /// There is a log to draw. Not for a device with only a word, or for an emergency supply.
    pub chart: bool,
    /// What else is known of the laptop's own battery, while it is there.
    pub own: Option<Own>,
}

pub fn rows(data: &Data, now_s: i64) -> Vec<DeviceRow> {
    let row = |d: &Device, kind, name: &str| DeviceRow { key: d.key.clone(), label: if d.label.is_empty() { name.into() } else { d.label.clone() }, present: now_s - d.last_seen <= GONE_AFTER_S, level: d.points.last().map(|p| p.1), level_word: None, kind, charging: d.points.last().is_some_and(|p| p.2), status: String::new(), last_seen: d.last_seen, chart: true, own: None };
    let own = data.computer.iter().map(|d| row(d, Kind::Computer, "Laptop battery"));
    own.chain(data.devices.iter().map(|d| row(d, Kind::Other, "Wireless device"))).collect()
}

/// Every battery there is now, in the order of `current`, then the devices that only have a log left.
pub fn rows_now(data: &Data, current: &[Battery], now_s: i64) -> Vec<DeviceRow> {
    let mut logged = rows(data, now_s);
    let mut out: Vec<DeviceRow> = current
        .iter()
        .map(|b| {
            let key = data.id_for(&b.name);
            let log = logged.iter().position(|r| r.key == key).map(|i| logged.remove(i));
            let last = if b.level_word.is_none() { log.as_ref().and_then(|r| r.level) } else { None };
            DeviceRow { key, label: b.label.clone(), present: true, level: b.percent.or(last), level_word: b.level_word.clone(), kind: b.kind, charging: b.status == "Charging", status: b.status.clone(), last_seen: now_s, chart: log.is_some(), own: b.own.clone() }
        })
        .collect();
    // What is left was not read this time, however recently it was.
    out.extend(logged.into_iter().map(|r| DeviceRow { present: false, ..r }));
    out
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct History {
    pub row: DeviceRow,
    /// The last 30 days, thinned: `[time, level, charging]`.
    pub points: Vec<Pt>,
    pub charges: Vec<Charge>,
    /// The typical days per charge (None with fewer than two complete spans) and how many spans there were.
    pub days_per_charge: Option<f32>,
    pub spans: usize,
    pub projection: Option<Projection>,
    pub since_s: i64,
}

fn thin(points: Vec<Pt>, max: usize) -> Vec<Pt> {
    if points.len() <= max {
        return points;
    }
    let k = points.len().div_ceil(max);
    let last = points.len() - 1;
    points.into_iter().enumerate().filter(|(i, _)| i % k == 0 || *i == last).map(|(_, p)| p).collect()
}

pub fn history(data: &Data, key: &str, now_s: i64) -> Option<History> {
    let (own, wireless) = (data.computer.iter().find(|d| d.key == key), data.devices.iter().find(|d| d.key == key));
    let d = own.or(wireless)?;
    let row = rows(data, now_s).into_iter().find(|r| r.key == key)?;
    let from = now_s - VIEW_DAYS * 86_400;
    let (cs, _) = charges(&d.points);
    let (dpc, spans) = days_per_charge(&d.points);
    Some(History {
        points: thin(d.points.iter().filter(|p| p.0 >= from).copied().collect(), VIEW_POINTS),
        charges: cs.into_iter().filter(|c| c.to_s >= from).collect(),
        days_per_charge: dpc,
        spans,
        projection: if own.is_some() { None } else { project(&d.points, now_s, row.present) },
        since_s: d.points.first().map_or(0, |p| p.0),
        row,
    })
}

// ---- the file ----

pub fn load(path: &std::path::Path, now_s: i64) -> Data {
    use std::io::Read;
    let Ok(f) = std::fs::File::open(path) else { return Data::default() };
    let mut buf = Vec::new();
    if f.take(MAX_FILE_BYTES).read_to_end(&mut buf).is_err() {
        return Data::default();
    }
    let mut d: Data = serde_json::from_slice(&buf).unwrap_or_default();
    d.migrate_keys();
    d.tidy(now_s);
    d
}

fn save(path: &std::path::Path, d: &Data) -> std::io::Result<()> {
    let body = serde_json::to_vec(d).map_err(std::io::Error::other)?;
    crate::history::ring::save_bytes(path, &body).map(|_| ())
}

// ---- the store ----

/// How often a changed log is written.
pub const WRITE_EVERY_S: i64 = 600;

pub struct BatteryLog {
    path: PathBuf,
    data: Mutex<Data>,
    dirty: AtomicBool,
    pace: Mutex<Option<i64>>,
    flight: Arc<AtomicBool>,
}

impl BatteryLog {
    pub fn open(path: PathBuf, now_s: i64) -> BatteryLog {
        let data = load(&path, now_s);
        // Nothing is written for a log that has never seen a device; an old file is written once (migration).
        let has_devices = !data.devices.is_empty() || !data.computer.is_empty();
        BatteryLog { path, data: Mutex::new(data), dirty: AtomicBool::new(has_devices), pace: Mutex::new(None), flight: Arc::new(AtomicBool::new(false)) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Data> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Every sampler reading: compares the accessories' and the laptop's levels with the last point of each (memory only).
    pub fn feed(&self, s: &Sample) {
        let now_s = s.t_ms.div_euclid(1000);
        let mut changed = false;
        {
            let mut g = self.lock();
            for b in s.batteries.iter().filter(|b| b.is_peripheral || b.own.is_some()) {
                let Some(pct) = b.percent else { continue };
                let charging = b.status.eq_ignore_ascii_case("charging");
                changed |= if b.is_peripheral { g.observe_named(now_s, &b.name, &b.label, pct, charging) } else { g.observe_own(now_s, &b.name, &b.label, pct, charging) };
            }
        }
        if changed {
            self.dirty.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub fn rows(&self, now_s: i64) -> Vec<DeviceRow> {
        rows(&self.lock(), now_s)
    }

    /// See `rows_now`.
    pub fn rows_now(&self, current: &[Battery], now_s: i64) -> Vec<DeviceRow> {
        let mut g = self.lock();
        // An id without the salt would be a plain hash of a hardware address.
        g.ensure_salt();
        rows_now(&g, current, now_s)
    }

    pub fn history(&self, key: &str, now_s: i64) -> Option<History> {
        history(&self.lock(), key, now_s)
    }

    /// The cards to show now (see `evening_cards`); the "spoken" marks are kept.
    pub fn evening(&self, now_s: i64) -> Vec<Evening> {
        let (out, marked) = evening_cards(&mut self.lock().devices, now_s, &crate::timeutil::local_offset_s);
        if marked {
            self.dirty.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        out
    }

    /// Called on every sampler tick: only decides. A changed log is written on one worker at most every ten minutes.
    pub fn tick(self: &Arc<Self>, now_s: i64, skip: impl Fn() -> bool) {
        if !self.dirty.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        {
            let mut p = self.pace.lock().unwrap_or_else(|e| e.into_inner());
            if !worker::every(&mut p, now_s, WRITE_EVERY_S) {
                return;
            }
        }
        if skip() {
            *self.pace.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return;
        }
        let Some(flight) = Flight::take(&self.flight) else { return };
        let me = self.clone();
        worker::spawn("battery-log", move || {
            let _flight = flight;
            me.flush(now_s);
        });
    }

    /// Writes the log if it changed (also at quit). The copy is made under the lock, the write is not.
    pub fn flush(&self, now_s: i64) {
        if !self.dirty.swap(false, std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        // Tidied in place too: old points and surplus devices do not wait for a restart to go.
        let copy = {
            let mut g = self.lock();
            g.tidy(now_s);
            g.clone()
        };
        if save(&self.path, &copy).is_err() {
            self.dirty.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    #[cfg(test)]
    fn wait_idle(&self) {
        for _ in 0..500 {
            if !self.flight.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the write never finished");
    }
}

#[cfg(test)]
mod tests;
