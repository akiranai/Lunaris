//! What is normal for this machine (version 5, 6.2): per part, the typical temperature when the part is
//! idle and when it is under load, as a median per day, kept for a year in a small file. History's ring holds
//! only a week, so the days are worked out once a day from it (on a worker, never on the sampler thread) and
//! kept here. Advice compares the last seven days with the seven days that ended three weeks earlier.
//!
//! The parts are the ones History records: the processor, the graphics card History follows (the discrete one,
//! else the first) and the hottest drive. A reading belongs to "idle" or "load" by the part's own load over the
//! ten-minute point (see the constants); readings in between are not used, so a day's figure is not blurred.
//!
//! The file is written only by Lunaris (owner-only, tmp + rename, bounded) and tolerates damage and old formats:
//! a file that cannot be read is treated as empty.

use crate::history::{Metric, Point};
use crate::worker::{self, Flight};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

pub const FILE: &str = "temp-baseline.json";
/// Days kept.
pub const KEEP_DAYS: i64 = 365;
/// Drift events kept this long (they only feed the "What changed" timeline).
pub const DRIFT_KEEP_S: i64 = 90 * 86_400;
const MAX_DRIFTS: usize = 60;
const MAX_FILE_BYTES: u64 = 512 * 1024;

/// Processor load (ten-minute average, per cent): below this is idle, at or above the second is "under load".
/// "Under load" is a narrow band on purpose (70 per cent and up): a day of 55 per cent and a day of 100 per cent
/// differ by far more than the 6 degrees Advice looks for.
pub const CPU_IDLE_BELOW: f32 = 10.0;
pub const CPU_LOAD_FROM: f32 = 70.0;
/// Graphics load: the card is idle below 5 per cent and under load from 70.
pub const GPU_IDLE_BELOW: f32 = 5.0;
pub const GPU_LOAD_FROM: f32 = 70.0;
/// The drives have no load reading of their own; the whole computer's disk traffic (read plus write, bytes per
/// second) stands in: idle below 1 MB/s, busy from 20 MB/s.
pub const DISK_IDLE_BELOW: f32 = 1_048_576.0;
pub const DISK_LOAD_FROM: f32 = 20.0 * 1_048_576.0;
/// A day's idle figure needs two hours of ten-minute points, its load figure half an hour.
pub const MIN_IDLE_POINTS: usize = 12;
pub const MIN_LOAD_POINTS: usize = 3;
/// Nothing is said before this many days have figures.
pub const NEED_DAYS: usize = 14;
/// Each of the two windows (the last seven days, and the seven days that ended three weeks earlier) needs this many
/// days with a figure, for the idle rule and for the load rule alike: fewer say too little about "usual".
pub const MIN_WINDOW_DAYS: usize = 5;
/// The rise (degrees) from the earlier window to the recent one that Advice speaks of.
pub const DRIFT_C: f32 = 6.0;
const RECENT_DAYS: i64 = 7;
/// The earlier window is the recent one shifted back by this many days.
const SHIFT_DAYS: i64 = 21;
/// The "typical" figures on the History page use this many recent days.
const TYPICAL_DAYS: i64 = 28;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Cpu,
    Gpu,
    Drive,
}

impl Part {
    pub const ALL: [Part; 3] = [Part::Cpu, Part::Gpu, Part::Drive];

    pub fn id(self) -> &'static str {
        match self {
            Part::Cpu => "cpu",
            Part::Gpu => "gpu",
            Part::Drive => "drive",
        }
    }

    /// The words for the part in a sentence ("The processor ...").
    pub fn name(self) -> &'static str {
        match self {
            Part::Cpu => "processor",
            Part::Gpu => "graphics card",
            Part::Drive => "hottest drive",
        }
    }

    /// The History reading Advice and the page open for this part.
    pub fn metric_id(self) -> &'static str {
        match self {
            Part::Cpu => "cpu_temp",
            Part::Gpu => "gpu_temp",
            Part::Drive => "drive_temp",
        }
    }

    fn temp(self) -> Metric {
        match self {
            Part::Cpu => Metric::CpuTemp,
            Part::Gpu => Metric::GpuTemp,
            Part::Drive => Metric::DriveTemp,
        }
    }

    /// The part's busy reading of a point (its load, or the disk traffic for a drive).
    fn busy(self, p: &Point) -> Option<f32> {
        let avg = |m: Metric| p.v[m.index()].map(|x| x.0);
        match self {
            Part::Cpu => avg(Metric::CpuLoad),
            Part::Gpu => avg(Metric::GpuLoad),
            Part::Drive => match (avg(Metric::DiskRead), avg(Metric::DiskWrite)) {
                (Some(r), Some(w)) => Some(r + w),
                _ => None,
            },
        }
    }

    fn limits(self) -> (f32, f32) {
        match self {
            Part::Cpu => (CPU_IDLE_BELOW, CPU_LOAD_FROM),
            Part::Gpu => (GPU_IDLE_BELOW, GPU_LOAD_FROM),
            Part::Drive => (DISK_IDLE_BELOW, DISK_LOAD_FROM),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Idle,
    Load,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::Idle => "idle",
            Kind::Load => "under load",
        }
    }
}

/// One day's figure: the median temperature and how many ten-minute points it came from.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fig {
    pub t: f32,
    pub n: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PartDay {
    pub idle: Option<Fig>,
    pub load: Option<Fig>,
}

/// One local day (`d` is days since 1970, local) and its figures per part.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    pub d: i64,
    pub cpu: PartDay,
    pub gpu: PartDay,
    pub drive: PartDay,
}

impl Day {
    fn part(&self, p: Part) -> &PartDay {
        match p {
            Part::Cpu => &self.cpu,
            Part::Gpu => &self.gpu,
            Part::Drive => &self.drive,
        }
    }

    fn part_mut(&mut self, p: Part) -> &mut PartDay {
        match p {
            Part::Cpu => &mut self.cpu,
            Part::Gpu => &mut self.gpu,
            Part::Drive => &mut self.drive,
        }
    }

    fn fig(&self, p: Part, k: Kind) -> Option<Fig> {
        let d = self.part(p);
        match k {
            Kind::Idle => d.idle,
            Kind::Load => d.load,
        }
    }

    fn has_any(&self, p: Part) -> bool {
        self.fig(p, Kind::Idle).is_some() || self.fig(p, Kind::Load).is_some()
    }
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    v.retain(|x| x.is_finite());
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    Some(if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 })
}

/// The figures of every local day that is over and lies wholly inside the points (`points` are History's
/// ten-minute points, oldest first). The first day of the ring is only taken when the ring starts before it
/// does, so a day is never judged from half of it.
pub fn days_from_points(points: &[Point], now_s: i64, off: &dyn Fn(i64) -> i64) -> Vec<Day> {
    use crate::timeutil::{day_of, day_start};
    let Some(first_t) = points.first().map(|p| p.t_s) else { return Vec::new() };
    let today = day_of(now_s, off);
    let mut by_day: BTreeMap<i64, Vec<&Point>> = BTreeMap::new();
    for p in points {
        let d = day_of(p.t_s, off);
        if d < today {
            by_day.entry(d).or_default().push(p);
        }
    }
    by_day
        .into_iter()
        // History's ring begins at some moment: a day that starts before it is cut and is left out.
        .filter(|(d, _)| day_start(*d, off) + 600 >= first_t)
        .filter_map(|(d, pts)| {
            let mut day = Day { d, ..Default::default() };
            for part in Part::ALL {
                let (idle_below, load_from) = part.limits();
                let (mut idle, mut load) = (Vec::new(), Vec::new());
                for p in &pts {
                    let (Some(t), Some(b)) = (p.v[part.temp().index()].map(|x| x.0), part.busy(p)) else { continue };
                    if !t.is_finite() || !(-30.0..=150.0).contains(&t) {
                        continue;
                    }
                    if b < idle_below {
                        idle.push(t);
                    } else if b >= load_from {
                        load.push(t);
                    }
                }
                let pd = day.part_mut(part);
                if idle.len() >= MIN_IDLE_POINTS {
                    pd.idle = median(idle.clone()).map(|t| Fig { t, n: idle.len().min(u16::MAX as usize) as u16 });
                }
                if load.len() >= MIN_LOAD_POINTS {
                    pd.load = median(load.clone()).map(|t| Fig { t, n: load.len().min(u16::MAX as usize) as u16 });
                }
            }
            Part::ALL.iter().any(|p| day.has_any(*p)).then_some(day)
        })
        .collect()
}

/// A part that now runs warmer, idle or under load, than it did three weeks ago.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Drift {
    pub part: Part,
    pub kind: Kind,
    /// The median of the last seven days' figures, and of the seven days that ended three weeks earlier.
    pub now: f32,
    pub then: f32,
}

impl Drift {
    pub fn rise(&self) -> f32 {
        self.now - self.then
    }

    fn key(&self) -> String {
        format!("{}:{:?}", self.part.id(), self.kind)
    }
}

fn window(days: &[Day], p: Part, k: Kind, from: i64, to: i64) -> Vec<f32> {
    days.iter().filter(|d| d.d >= from && d.d <= to).filter_map(|d| d.fig(p, k).map(|f| f.t)).collect()
}

/// How many days have a figure for this part (idle or load).
pub fn days_known(days: &[Day], p: Part) -> usize {
    days.iter().filter(|d| d.has_any(p)).count()
}

/// Whether the comparison can be made at all for a part: at least `NEED_DAYS` days with figures, and
/// `MIN_WINDOW_DAYS` in each window, for idle or for load.
fn comparable(days: &[Day], p: Part, today: i64) -> bool {
    days_known(days, p) >= NEED_DAYS
        && [Kind::Idle, Kind::Load].iter().any(|k| {
            window(days, p, *k, today - RECENT_DAYS, today - 1).len() >= MIN_WINDOW_DAYS
                && window(days, p, *k, today - RECENT_DAYS - SHIFT_DAYS, today - 1 - SHIFT_DAYS).len() >= MIN_WINDOW_DAYS
        })
}

/// The drifts: for each part and kind, the last seven days (the days before `today`) against the seven days
/// that ended three weeks earlier. Only parts with `NEED_DAYS` days of figures and enough days in both windows.
pub fn drifts(days: &[Day], today: i64) -> Vec<Drift> {
    let mut out = Vec::new();
    for part in Part::ALL {
        if days_known(days, part) < NEED_DAYS {
            continue;
        }
        for kind in [Kind::Idle, Kind::Load] {
            let recent = window(days, part, kind, today - RECENT_DAYS, today - 1);
            let earlier = window(days, part, kind, today - RECENT_DAYS - SHIFT_DAYS, today - 1 - SHIFT_DAYS);
            if recent.len() < MIN_WINDOW_DAYS || earlier.len() < MIN_WINDOW_DAYS {
                continue;
            }
            let (Some(now), Some(then)) = (median(recent), median(earlier)) else { continue };
            if now - then >= DRIFT_C {
                out.push(Drift { part, kind, now, then });
            }
        }
    }
    out.sort_by(|a, b| b.rise().total_cmp(&a.rise()));
    out
}

/// A drift that was noticed: kept for the timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DriftEvent {
    pub t: i64,
    pub part: Part,
    pub kind: Kind,
    pub now: f32,
    pub then: f32,
}

/// What the file holds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub days: Vec<Day>,
    pub events: Vec<DriftEvent>,
    /// The part:kind pairs that were drifting at the last run (an event is added when one joins, not every day).
    pub flagged: Vec<String>,
    /// Which "under load" rule the day figures were made with (2: the narrow band). Older files hold load
    /// figures from a wider band, which are dropped when read: the idle figures and the days stay.
    pub rule: u32,
}

/// The rule of the current code.
pub const RULE: u32 = 2;

impl Data {
    fn tidy(&mut self, now_s: i64, off: &dyn Fn(i64) -> i64) {
        let today = crate::timeutil::day_of(now_s, off);
        self.days.retain(|d| d.d >= today - KEEP_DAYS && d.d <= today + 1);
        self.days.sort_by_key(|d| d.d);
        self.days.dedup_by_key(|d| d.d);
        for d in &mut self.days {
            for p in Part::ALL {
                let pd = d.part_mut(p);
                for f in [&mut pd.idle, &mut pd.load] {
                    if f.is_some_and(|x| !x.t.is_finite()) {
                        *f = None;
                    }
                }
            }
        }
        self.events.retain(|e| e.t >= now_s - DRIFT_KEEP_S);
        let extra = self.events.len().saturating_sub(MAX_DRIFTS);
        self.events.drain(..extra);
        self.flagged.truncate(8);
    }
}

pub fn load(path: &std::path::Path, now_s: i64) -> Data {
    load_checked(path, now_s).0
}

/// The data, and whether an old-rule file was upgraded in memory (so the caller writes it once).
pub fn load_checked(path: &std::path::Path, now_s: i64) -> (Data, bool) {
    use std::io::Read;
    // Fresh data is made with the current rule, so it is saved with it and never "upgraded" at the next start.
    let fresh = || Data { rule: RULE, ..Default::default() };
    let Ok(f) = std::fs::File::open(path) else { return (fresh(), false) };
    let mut buf = Vec::new();
    if f.take(MAX_FILE_BYTES).read_to_end(&mut buf).is_err() {
        return (fresh(), false);
    }
    let mut d: Data = serde_json::from_slice(&buf).unwrap_or_else(|_| fresh());
    let upgraded = d.rule < RULE;
    if upgraded {
        for day in &mut d.days {
            for p in Part::ALL {
                day.part_mut(p).load = None;
            }
        }
        d.days.retain(|day| Part::ALL.iter().any(|p| day.has_any(*p)));
        d.rule = RULE;
    }
    d.tidy(now_s, &crate::timeutil::local_offset_s);
    (d, upgraded)
}

fn save(path: &std::path::Path, d: &Data) -> std::io::Result<()> {
    let body = serde_json::to_vec(d).map_err(std::io::Error::other)?;
    crate::history::ring::save_bytes(path, &body).map(|_| ())
}

/// Adds `new` days (never replacing a day that is already kept), tidies, and works out which drifts are new.
/// Returns the new events. Pure apart from the offset function.
pub fn merge(data: &mut Data, new: Vec<Day>, now_s: i64, off: &dyn Fn(i64) -> i64) -> Vec<DriftEvent> {
    for d in new {
        if !data.days.iter().any(|x| x.d == d.d) {
            data.days.push(d);
        }
    }
    data.tidy(now_s, off);
    let today = crate::timeutil::day_of(now_s, off);
    let now_drifts = drifts(&data.days, today);
    let keys: Vec<String> = now_drifts.iter().map(Drift::key).collect();
    let fresh: Vec<DriftEvent> = now_drifts.iter().filter(|d| !data.flagged.contains(&d.key())).map(|d| DriftEvent { t: now_s, part: d.part, kind: d.kind, now: d.now, then: d.then }).collect();
    data.events.extend(fresh.iter().cloned());
    data.flagged = keys;
    data.tidy(now_s, off);
    fresh
}

// ---- what Advice and the History page read ----

/// What Advice knows: the drifts, and whether the comparison could be made at all (when it could, the older
/// "compared with the first three days" card stays silent).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fact {
    pub drifts: Vec<Drift>,
    pub judged: bool,
}

pub fn fact(days: &[Day], today: i64) -> Fact {
    Fact { drifts: drifts(days, today), judged: Part::ALL.iter().any(|p| comparable(days, *p, today)) }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Typical {
    pub idle: Option<f32>,
    pub load: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PartView {
    pub id: &'static str,
    pub label: &'static str,
    pub metric: &'static str,
    /// How many days have figures for this part.
    pub days: usize,
    /// The learned figures, once `NEED_DAYS` days are known.
    pub typical: Option<Typical>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View {
    pub need_days: usize,
    pub parts: Vec<PartView>,
}

pub fn view(days: &[Day], today: i64) -> View {
    let parts = Part::ALL
        .iter()
        .filter(|p| days_known(days, **p) > 0)
        .map(|p| {
            let n = days_known(days, *p);
            let fig = |k| median(window(days, *p, k, today - TYPICAL_DAYS, today - 1));
            PartView { id: p.id(), label: p.name(), metric: p.metric_id(), days: n, typical: (n >= NEED_DAYS).then(|| Typical { idle: fig(Kind::Idle), load: fig(Kind::Load) }) }
        })
        .collect();
    View { need_days: NEED_DAYS, parts }
}

// ---- the plain words ----

/// The one Advice sentence for the biggest drift, naming the part and both figures; more drifts get a second
/// sentence. The causes are listed in plain words and none is claimed.
pub fn drift_text(drifts: &[Drift]) -> Option<String> {
    let first = drifts.first()?;
    let mut t = format!(
        "The {} now runs at {:.0} °C when {}, against {:.0} °C three weeks ago ({:.0} °C warmer; the middle of the last seven days against the seven days that ended three weeks earlier).",
        first.part.name(),
        first.now,
        first.kind.word(),
        first.then,
        first.rise()
    );
    let more: Vec<String> = drifts[1..].iter().map(|d| format!("the {} {} ({:.0} °C against {:.0} °C)", d.part.name(), d.kind.word(), d.now, d.then)).collect();
    if !more.is_empty() {
        t.push_str(&format!(" The same goes for {}.", more.join(" and ")));
    }
    t.push_str(" Dust, a fan that has slowed down, a warmer room or old thermal paste can all cause this; Lunaris cannot tell which.");
    Some(t)
}

// ---- the store ----

/// How often the check for a finished day is made (it only finds something once a day).
pub const CHECK_EVERY_S: i64 = 6 * 3600;
/// The first check, after a start.
pub const FIRST_CHECK_S: i64 = 180;

pub struct TempBase {
    path: PathBuf,
    off: fn(i64) -> i64,
    data: Mutex<Data>,
    pace: Mutex<Option<i64>>,
    first: Mutex<Option<i64>>,
    flight: Arc<AtomicBool>,
}

impl TempBase {
    pub fn open(path: PathBuf, now_s: i64) -> TempBase {
        let (data, upgraded) = load_checked(&path, now_s);
        if upgraded {
            // The one-time drop of old load figures is written at once, so it is not repeated at the next start.
            let _ = save(&path, &data);
        }
        TempBase { off: crate::timeutil::local_offset_s, path, data: Mutex::new(data), pace: Mutex::new(None), first: Mutex::new(None), flight: Arc::new(AtomicBool::new(false)) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Data> {
        self.data.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn fact(&self, now_s: i64) -> Fact {
        let days = self.lock().days.clone();
        fact(&days, crate::timeutil::day_of(now_s, &crate::timeutil::local_offset_s))
    }

    pub fn view(&self, now_s: i64) -> View {
        let days = self.lock().days.clone();
        view(&days, crate::timeutil::day_of(now_s, &crate::timeutil::local_offset_s))
    }

    /// The kept days (a copy), for the monthly letter.
    pub fn days(&self) -> Vec<Day> {
        self.lock().days.clone()
    }

    /// The drifts that were noticed, for the timeline.
    pub fn events(&self) -> Vec<DriftEvent> {
        self.lock().events.clone()
    }

    /// Called on every sampler tick: only decides. The work runs on one worker, never while `skip()` (a
    /// password window, a game session) says so; the turn is then kept for the next tick.
    pub fn tick(self: &Arc<Self>, points: impl FnOnce() -> Vec<Point> + Send + 'static, now_s: i64, skip: impl Fn() -> bool) {
        {
            let mut first = self.first.lock().unwrap_or_else(|e| e.into_inner());
            let started = *first.get_or_insert(now_s);
            if now_s - started < FIRST_CHECK_S && now_s >= started {
                return;
            }
        }
        {
            let mut p = self.pace.lock().unwrap_or_else(|e| e.into_inner());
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
        worker::spawn("temp-baseline", move || {
            let _flight = flight;
            let off = me.off;
            me.run(&points(), now_s, &off);
        });
    }

    /// One pass (on the worker): new finished days from `points`, then the file when anything changed.
    pub fn run(&self, points: &[Point], now_s: i64, off: &dyn Fn(i64) -> i64) -> Vec<DriftEvent> {
        let new = days_from_points(points, now_s, off);
        // Worked out on a copy and written outside the lock: nothing else waits for the disk.
        let mut copy = self.lock().clone();
        let before = copy.clone();
        let fresh = merge(&mut copy, new, now_s, off);
        if copy != before {
            let _ = save(&self.path, &copy);
            *self.lock() = copy;
        }
        fresh
    }

    #[cfg(test)]
    fn wait_idle(&self) {
        for _ in 0..500 {
            if !self.flight.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the baseline pass never finished");
    }
}

#[cfg(test)]
mod tests;
