//! A week of readings. The sampler's tick folds each sample into the current
//! minute in memory (no disk, no new thread); every five minutes (and at quit)
//! two small ring files in the state folder are rewritten:
//! one-minute points for 24 hours and ten-minute points for 7 days.

pub mod ring;
pub mod summary;

use crate::sample::Sample;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
pub use summary::{Baseline, Summary};

pub const METRICS: usize = 15;
pub const HOUR_SECS: i64 = 3_600;
pub const DAY_SECS: i64 = 86_400;
pub const WEEK_SECS: i64 = 7 * DAY_SECS;
pub const DAY_STEP: i64 = 60;
pub const WEEK_STEP: i64 = 600;
pub const DAY_CAP: usize = (DAY_SECS / DAY_STEP) as usize;
pub const WEEK_CAP: usize = (WEEK_SECS / WEEK_STEP) as usize;
/// How often `tick` writes the files.
pub const WRITE_EVERY_S: i64 = 300;
pub const BASELINE_FILE: &str = "history-baseline.json";
/// A clock that jumps back by more than this makes the readings ahead of it be forgotten.
const CLOCK_BACK_S: i64 = 3600;
/// How long the quit flush waits for a batch still being written.
#[cfg(not(test))]
const FLUSH_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
#[cfg(test)]
const FLUSH_WAIT: std::time::Duration = std::time::Duration::from_millis(150);

pub const DAMAGED_NOTE: &str = "Lunaris could not read part of its saved history, so it set that file aside and started a new one.";

/// The order is the order of `Point::v` and of the window's list of readings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    CpuLoad,
    CpuTemp,
    GpuLoad,
    GpuTemp,
    GpuPower,
    MemUsed,
    SwapUsed,
    MainDriveUsed,
    DriveTemp,
    NetDown,
    NetUp,
    DiskRead,
    DiskWrite,
    /// Share of time (%) some program waited for memory, the kernel's 60-second average.
    MemSome,
    /// Share of time (%) every program was stuck waiting for memory, the 60-second average.
    MemFull,
}

impl Metric {
    pub const ALL: [Metric; METRICS] = [
        Metric::CpuLoad,
        Metric::CpuTemp,
        Metric::GpuLoad,
        Metric::GpuTemp,
        Metric::GpuPower,
        Metric::MemUsed,
        Metric::SwapUsed,
        Metric::MainDriveUsed,
        Metric::DriveTemp,
        Metric::NetDown,
        Metric::NetUp,
        Metric::DiskRead,
        Metric::DiskWrite,
        Metric::MemSome,
        Metric::MemFull,
    ];

    pub fn index(self) -> usize {
        self as usize
    }
}

/// One point: per reading, (average, highest) over the point's step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Point {
    #[serde(rename = "t")]
    pub t_s: i64,
    #[serde(deserialize_with = "de_v")]
    pub v: [Option<(f32, f32)>; METRICS],
}

/// Reads a point's readings. A file written by an older version holds fewer readings (13 before the
/// pressure series): the missing ones are absent, so old history still loads.
fn de_v<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[Option<(f32, f32)>; METRICS], D::Error> {
    let list = Vec::<Option<(f32, f32)>>::deserialize(d)?;
    if list.len() > METRICS {
        return Err(serde::de::Error::custom("too many readings in a point"));
    }
    let mut v = [None; METRICS];
    for (slot, x) in v.iter_mut().zip(list) {
        *slot = x;
    }
    Ok(v)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Span {
    /// The last hour, at the day's one-minute step (the memory dialog draws only this).
    Hour,
    Day,
    Week,
}

impl Span {
    pub fn parse(s: &str) -> Option<Span> {
        match s {
            "hour" => Some(Span::Hour),
            "day" => Some(Span::Day),
            "week" => Some(Span::Week),
            _ => None,
        }
    }

    pub fn step_s(self) -> i64 {
        match self {
            Span::Hour | Span::Day => DAY_STEP,
            Span::Week => WEEK_STEP,
        }
    }

    pub fn window_s(self) -> i64 {
        match self {
            Span::Hour => HOUR_SECS,
            Span::Day => DAY_SECS,
            Span::Week => WEEK_SECS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Gap {
    pub from_s: i64,
    pub to_s: i64,
}

/// Neighbouring points more than 2.5 steps apart are a gap: never a joined line.
pub fn gaps(points: &[Point], step_s: i64) -> Vec<Gap> {
    points.windows(2).filter(|w| (w[1].t_s - w[0].t_s) as f64 > step_s as f64 * 2.5).map(|w| Gap { from_s: w[0].t_s, to_s: w[1].t_s }).collect()
}

/// The readings of one sample, in `Metric` order. Missing or odd values are absent.
pub(crate) fn values(s: &Sample) -> [Option<f32>; METRICS] {
    let pct = |used: u64, total: u64| (total > 0).then(|| used as f32 * 100.0 / total as f32);
    let gpu = s.gpus.iter().find(|g| g.kind == crate::sample::gpu::GpuKind::Discrete).or_else(|| s.gpus.first());
    let hottest_drive = s.drives.iter().filter_map(|d| d.temp_c).reduce(f32::max);
    let main = s.drives.iter().find(|d| d.mount == Path::new("/"));
    let mut v = [None; METRICS];
    v[Metric::CpuLoad.index()] = Some(s.cpu.load_pct);
    v[Metric::CpuTemp.index()] = s.cpu.temp_c;
    v[Metric::GpuLoad.index()] = gpu.and_then(|g| g.load_pct);
    v[Metric::GpuTemp.index()] = gpu.and_then(|g| g.temp_c);
    v[Metric::GpuPower.index()] = gpu.and_then(|g| g.watts);
    v[Metric::MemUsed.index()] = pct(s.mem.used_kb, s.mem.total_kb);
    v[Metric::SwapUsed.index()] = pct(s.mem.swap_used_kb, s.mem.swap_total_kb);
    v[Metric::MainDriveUsed.index()] = main.and_then(|d| d.used_pct()).map(|p| p as f32);
    v[Metric::DriveTemp.index()] = hottest_drive;
    v[Metric::NetDown.index()] = Some(s.net.rx_bps as f32);
    v[Metric::NetUp.index()] = Some(s.net.tx_bps as f32);
    v[Metric::DiskRead.index()] = Some(s.io.read_bps as f32);
    v[Metric::DiskWrite.index()] = Some(s.io.write_bps as f32);
    v[Metric::MemSome.index()] = s.mem.pressure.map(|p| p.some_avg60);
    v[Metric::MemFull.index()] = s.mem.pressure.map(|p| p.full_avg60);
    for x in &mut v {
        if x.is_some_and(|f| !f.is_finite()) {
            *x = None;
        }
    }
    v
}

/// Running average and highest, per reading, over one step. `n` is what the parts of the average weigh together.
#[derive(Clone)]
struct Acc {
    t_s: i64,
    sum: [f64; METRICS],
    n: [f64; METRICS],
    max: [f32; METRICS],
}

impl Acc {
    fn new(t_s: i64) -> Acc {
        Acc { t_s, sum: [0.0; METRICS], n: [0.0; METRICS], max: [f32::MIN; METRICS] }
    }

    fn add(&mut self, i: usize, avg: f32, high: f32, weight: f64) {
        self.sum[i] += avg as f64 * weight;
        self.n[i] += weight;
        self.max[i] = self.max[i].max(high);
    }

    /// `secs`: for how long these readings stand.
    fn add_sample(&mut self, v: &[Option<f32>; METRICS], secs: f64) {
        for (i, x) in v.iter().enumerate() {
            if let Some(x) = x {
                self.add(i, *x, *x, secs);
            }
        }
    }

    /// A finished point counts once (average of averages, highest of highs).
    fn add_point(&mut self, p: &Point) {
        for (i, x) in p.v.iter().enumerate() {
            if let Some((a, h)) = x {
                self.add(i, *a, *h, 1.0);
            }
        }
    }

    fn point(&self) -> Option<Point> {
        let mut v = [None; METRICS];
        for (i, slot) in v.iter_mut().enumerate() {
            if self.n[i] > 0.0 {
                *slot = Some(((self.sum[i] / self.n[i]) as f32, self.max[i]));
            }
        }
        v.iter().any(Option::is_some).then_some(Point { t_s: self.t_s, v })
    }
}

/// Appends `p`, or merges it into the last point when they share a time
/// (a restart inside one step).
fn push_merge(v: &mut Vec<Point>, p: Point) {
    match v.last_mut() {
        Some(last) if last.t_s == p.t_s => {
            for (a, b) in last.v.iter_mut().zip(p.v.iter()) {
                *a = match (*a, *b) {
                    (Some(x), Some(y)) => Some(((x.0 + y.0) / 2.0, x.1.max(y.1))),
                    (x, None) => x,
                    (None, y) => y,
                };
            }
        }
        _ => v.push(p),
    }
}

fn trim(v: &mut Vec<Point>, newest_s: i64, window_s: i64, cap: usize) {
    let extra = v.len().saturating_sub(cap);
    let old = v.iter().take_while(|p| p.t_s < newest_s - window_s).count();
    v.drain(..extra.max(old));
}

struct Inner {
    day: Vec<Point>,
    week: Vec<Point>,
    /// The minute being filled.
    cur: Option<Acc>,
    /// The ten-minute point being filled from finished minutes.
    fold: Option<Acc>,
    /// When the last reading was.
    fed_ms: Option<i64>,
    last_write_s: i64,
    /// Time of the newest minute point that is in the day file.
    day_written_t: i64,
    /// Lines in the day file (it is appended to and compacted now and then).
    day_lines: usize,
    /// A new ten-minute point exists that the week file does not have.
    week_new: bool,
    /// The last write failed or the files are out of step: the next batch rewrites everything.
    retry: bool,
    baseline: Option<Baseline>,
    baseline_unsaved: bool,
}

/// What one batch puts on disk.
struct Batch {
    day: DayWrite,
    week: Option<Vec<Point>>,
    baseline: Option<Baseline>,
}

enum DayWrite {
    None,
    Append(Vec<Point>),
    Rewrite(Vec<Point>),
}

impl Inner {
    fn finish_minute(&mut self, acc: &Acc) {
        let Some(p) = acc.point() else { return };
        let bucket = p.t_s - p.t_s.rem_euclid(WEEK_STEP);
        if self.fold.as_ref().is_some_and(|f| f.t_s != bucket) {
            if let Some(done) = self.fold.take().and_then(|f| f.point()) {
                push_merge(&mut self.week, done);
                trim(&mut self.week, p.t_s, WEEK_SECS, WEEK_CAP);
                self.week_new = true;
                self.take_baseline();
            }
        }
        self.fold.get_or_insert_with(|| Acc::new(bucket)).add_point(&p);
        push_merge(&mut self.day, p);
        let newest = self.day.last().map_or(0, |l| l.t_s);
        trim(&mut self.day, newest, DAY_SECS, DAY_CAP);
    }

    /// The first three days of records, once there are that many (and only once).
    fn take_baseline(&mut self) {
        if self.baseline.is_none() {
            self.baseline = Baseline::take(&self.week);
            self.baseline_unsaved = self.baseline.is_some();
        }
    }

    /// Everything known for the day ring, including the minute being filled.
    fn day_points(&self) -> Vec<Point> {
        let mut out = self.day.clone();
        if let Some(p) = self.cur.as_ref().and_then(Acc::point) {
            push_merge(&mut out, p);
        }
        let newest = out.last().map_or(0, |l| l.t_s);
        trim(&mut out, newest, DAY_SECS, DAY_CAP);
        out
    }

    /// Everything known for the week ring, including the unfinished ten minutes.
    fn week_points(&self) -> Vec<Point> {
        let mut out = self.week.clone();
        let mut fold = self.fold.clone();
        if let Some(p) = self.cur.as_ref().and_then(Acc::point) {
            let bucket = p.t_s - p.t_s.rem_euclid(WEEK_STEP);
            if fold.as_ref().is_some_and(|f| f.t_s != bucket) {
                if let Some(done) = fold.take().and_then(|f| f.point()) {
                    push_merge(&mut out, done);
                }
            }
            fold.get_or_insert_with(|| Acc::new(bucket)).add_point(&p);
        }
        if let Some(p) = fold.and_then(|f| f.point()) {
            push_merge(&mut out, p);
        }
        let newest = out.last().map_or(0, |l| l.t_s);
        trim(&mut out, newest, WEEK_SECS, WEEK_CAP);
        out
    }

    /// The clock went back by more than an hour: forget everything after `minute`
    /// so the new readings follow on, and rewrite the files at the next batch.
    fn rewind(&mut self, minute: i64) {
        self.cur = None;
        self.fold = self.fold.take().filter(|f| f.t_s <= minute);
        self.day.retain(|p| p.t_s <= minute);
        self.week.retain(|p| p.t_s <= minute);
        self.retry = true;
    }

    /// What has to be written now, and the bookkeeping for it. `full` (at quit)
    /// includes the unfinished minute and ten minutes. None when there is nothing to do.
    fn take_batch(&mut self, full: bool) -> Option<Batch> {
        let day_all = if full { self.day_points() } else { self.day.clone() };
        let skip = day_all.iter().take_while(|p| p.t_s <= self.day_written_t).count();
        let fresh: Vec<Point> = day_all[skip..].to_vec();
        let rewrite = self.retry || self.day_lines + fresh.len() > 2 * DAY_CAP;
        let day = if rewrite {
            self.day_written_t = day_all.last().map_or(self.day_written_t, |p| p.t_s);
            self.day_lines = day_all.len();
            DayWrite::Rewrite(day_all)
        } else if fresh.is_empty() {
            DayWrite::None
        } else {
            self.day_written_t = fresh.last().map_or(self.day_written_t, |p| p.t_s);
            self.day_lines += fresh.len();
            DayWrite::Append(fresh)
        };
        let unfinished = full && (self.cur.is_some() || self.fold.is_some());
        let week = (self.week_new || self.retry || unfinished).then(|| if full { self.week_points() } else { self.week.clone() });
        let baseline = (self.baseline_unsaved || self.retry).then(|| self.baseline.clone()).flatten();
        if matches!(day, DayWrite::None) && week.is_none() && baseline.is_none() {
            return None;
        }
        self.week_new = false;
        self.retry = false;
        self.baseline_unsaved = false;
        Some(Batch { day, week, baseline })
    }
}

/// Holds the "a batch is being written" flag; letting go of it (also in a panic) frees the flag.
struct WriteFlag(Arc<AtomicBool>);

impl Drop for WriteFlag {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

pub struct History {
    dir: PathBuf,
    inner: Arc<Mutex<Inner>>,
    /// True while a batch is being written (by the worker thread or the quit flush).
    writing: Arc<AtomicBool>,
    bytes_written: Arc<AtomicU64>,
    note: Option<String>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Writes one batch. Err when any part failed (the caller asks for a full rewrite next time).
fn write_batch(dir: &Path, b: &Batch, bytes: &AtomicU64) -> bool {
    let mut ok = true;
    let mut add = |r: std::io::Result<usize>| match r {
        Ok(n) => {
            bytes.fetch_add(n as u64, Ordering::Relaxed);
        }
        Err(_) => ok = false,
    };
    match &b.day {
        DayWrite::None => {}
        DayWrite::Append(p) => add(ring::append(&dir.join(ring::DAY_FILE), p)),
        DayWrite::Rewrite(p) => add(ring::save(&dir.join(ring::DAY_FILE), p)),
    }
    if let Some(w) = &b.week {
        add(ring::save(&dir.join(ring::WEEK_FILE), w));
    }
    if let Some(bl) = &b.baseline {
        add(serde_json::to_vec(bl).map_err(std::io::Error::other).and_then(|v| ring::save_bytes(&dir.join(BASELINE_FILE), &v)));
    }
    ok
}

impl History {
    /// Reads the files (a file that cannot be read is set aside and a note says so).
    pub fn open(dir: &Path, now_s: i64) -> (History, Option<String>) {
        let day = ring::load(&dir.join(ring::DAY_FILE), now_s, DAY_SECS, DAY_CAP);
        let week = ring::load(&dir.join(ring::WEEK_FILE), now_s, WEEK_SECS, WEEK_CAP);
        let note = (day.damaged || week.damaged).then(|| DAMAGED_NOTE.to_string());
        let baseline = std::fs::read(dir.join(BASELINE_FILE)).ok().and_then(|b| serde_json::from_slice::<Baseline>(&b).ok()).filter(|b| b.is_sane(now_s));
        let inner = Inner {
            day_written_t: day.points.last().map_or(i64::MIN, |p| p.t_s),
            day_lines: day.points.len(),
            // Anything the load dropped (old points, a cut-off end) is compacted away now.
            retry: day.needs_rewrite || week.needs_rewrite,
            day: day.points,
            week: week.points,
            cur: None,
            fold: None,
            fed_ms: None,
            last_write_s: now_s,
            week_new: false,
            baseline,
            baseline_unsaved: false,
        };
        let h = History { dir: dir.to_path_buf(), inner: Arc::new(Mutex::new(inner)), writing: Arc::new(AtomicBool::new(false)), bytes_written: Arc::new(AtomicU64::new(0)), note: note.clone() };
        if lock(&h.inner).retry {
            // The compacting is the one write at open; it is small (a day ring and a week ring).
            h.flush(now_s);
        }
        (h, note)
    }

    /// The note about a file that was set aside, if any.
    pub fn note(&self) -> Option<String> {
        self.note.clone()
    }

    /// Folds one reading into the current minute. No disk access. A sample from
    /// shortly before the minute already under way is dropped; if the clock went
    /// back by more than an hour, what is ahead of it is forgotten instead.
    pub fn on_sample(&self, s: &Sample) {
        let t = s.t_ms.div_euclid(1000);
        let minute = t - t.rem_euclid(DAY_STEP);
        let v = values(s);
        let mut g = lock(&self.inner);
        let secs = crate::sampler::stands_for(&mut g.fed_ms, s.t_ms);
        let floor = g.cur.as_ref().map(|c| c.t_s).or_else(|| g.day.last().map(|p| p.t_s));
        if let Some(f) = floor {
            if f - minute > CLOCK_BACK_S {
                g.rewind(minute);
            } else if minute < f {
                return;
            }
        }
        if g.cur.as_ref().is_some_and(|c| c.t_s != minute) {
            if let Some(done) = g.cur.take() {
                g.finish_minute(&done);
            }
        }
        g.cur.get_or_insert_with(|| Acc::new(minute)).add_sample(&v, secs);
    }

    /// Called from the sampler's subscription. Every five minutes, if something
    /// changed, the points to write are copied under the lock and a short-lived
    /// worker thread writes them; the sampler never waits for the disk. If the
    /// previous batch is still being written this one is skipped (still dirty).
    /// True when a batch was handed to the worker.
    pub fn tick(&self, now_s: i64) -> bool {
        {
            let g = lock(&self.inner);
            if now_s - g.last_write_s < WRITE_EVERY_S && now_s >= g.last_write_s {
                return false;
            }
        }
        if self.writing.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return false;
        }
        let batch = {
            let mut g = lock(&self.inner);
            g.last_write_s = now_s;
            g.take_batch(false)
        };
        let Some(batch) = batch else {
            self.writing.store(false, Ordering::Release);
            return false;
        };
        let (dir, inner, writing, bytes) = (self.dir.clone(), self.inner.clone(), self.writing.clone(), self.bytes_written.clone());
        let job = move || {
            // Frees the flag when the job ends, even by a panic.
            let _free = WriteFlag(writing);
            if !write_batch(&dir, &batch, &bytes) {
                let mut g = lock(&inner);
                g.retry = true;
            }
        };
        if std::thread::Builder::new().name("history-write".into()).spawn(job).is_err() {
            // No thread: try again at the next batch.
            let mut g = lock(&self.inner);
            g.retry = true;
            self.writing.store(false, Ordering::Release);
            return false;
        }
        true
    }

    /// At quit: writes whatever is not on disk yet, on this thread. Waits at
    /// most about two seconds for a batch that is still being written, then gives up.
    pub fn flush(&self, now_s: i64) {
        let deadline = std::time::Instant::now() + FLUSH_WAIT;
        while self.writing.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
            if std::time::Instant::now() >= deadline {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let batch = {
            let mut g = lock(&self.inner);
            g.last_write_s = now_s;
            g.take_batch(true)
        };
        if let Some(batch) = batch {
            if !write_batch(&self.dir, &batch, &self.bytes_written) {
                let mut g = lock(&self.inner);
                g.retry = true;
            }
        }
        self.writing.store(false, Ordering::Release);
    }

    /// Every point of the span, the unwritten ones included.
    pub fn range(&self, span: Span) -> Vec<Point> {
        let g = lock(&self.inner);
        match span {
            Span::Hour | Span::Day => g.day_points(),
            Span::Week => g.week_points(),
        }
    }

    /// The typical temperatures of the first three days of records, once there are three days.
    pub fn baseline(&self) -> Option<Baseline> {
        lock(&self.inner).baseline.clone()
    }

    pub fn summary(&self, _now_s: i64) -> Summary {
        let (points, baseline) = {
            let g = lock(&self.inner);
            (g.week_points(), g.baseline.clone())
        };
        summary::summarize(&points, baseline.as_ref())
    }

    pub fn hours_above(&self, m: Metric, level: f32, since_s: i64) -> f32 {
        summary::hours_above(&self.range(Span::Week), m, level, since_s)
    }

    pub fn typical(&self, m: Metric, from_s: i64, to_s: i64) -> Option<f32> {
        summary::typical(&self.range(Span::Week), m, from_s, to_s)
    }

    pub fn covers_days(&self) -> f32 {
        summary::covers_days(&self.range(Span::Week))
    }
}

/// A small mark on the time axis: an alert that fired.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Mark {
    pub t_s: i64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryView {
    pub points: Vec<Point>,
    pub step_s: i64,
    pub gaps: Vec<Gap>,
    pub marks: Vec<Mark>,
    pub note: Option<String>,
}

/// How much of the end of the action log is read for marks.
const LOG_TAIL: u64 = 256 * 1024;

/// The alert lines of the action log from `since_s` on (newest 200 at most).
/// Only the last 256 KiB of the log is read, starting at its first whole line.
pub fn marks_since(paths: &crate::paths::Paths, since_s: i64) -> Vec<Mark> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(crate::actionlog::log_path(paths)) else { return Vec::new() };
    let len = f.metadata().map_or(0, |m| m.len());
    let start = len.saturating_sub(LOG_TAIL);
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(start)).is_err() || f.take(LOG_TAIL).read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    // Starting in the middle of the file, the first line is probably cut: skip it.
    let body = if start > 0 { text.split_once('\n').map_or("", |x| x.1) } else { &text };
    let mut out: Vec<Mark> = body
        .lines()
        .filter_map(|l| serde_json::from_str::<crate::actionlog::ActionEntry>(l).ok())
        .filter(|e| e.action == crate::actionlog::ALERT_ACTION && e.time >= since_s)
        .map(|e| Mark { t_s: e.time, text: e.message })
        .collect();
    let extra = out.len().saturating_sub(MARKS_CAP);
    out.drain(..extra);
    out
}

/// How many alert lines `marks_since` keeps at most; a count that reaches it may be larger.
pub const MARKS_CAP: usize = 200;

/// When Lunaris began to count free space as `df` does. Going back to an older version and updating again gives two
/// times; what was noted between them can be either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Since {
    pub first: i64,
    pub last: i64,
}

/// The week's points with the main drive's percentage counted one way. Up to `since` Lunaris counted what the file
/// system keeps back as free; those readings are brought over to the present way, so that a change across the switch is
/// a real one. The slot the switch fell into holds both ways and is left out; without a drive to go by, all of them are.
pub fn one_rule(mut points: Vec<Point>, since: Since, main: Option<&crate::sample::disks::Drive>) -> Vec<Point> {
    let scale = main.filter(|d| d.usable_bytes() > 0).map(|d| (d.total_bytes as f64 / d.usable_bytes() as f64) as f32);
    for p in points.iter_mut().filter(|p| p.t_s < since.last) {
        let v = &mut p.v[Metric::MainDriveUsed.index()];
        *v = scale.filter(|_| p.t_s + WEEK_STEP <= since.first).and_then(|k| v.map(|(avg, high)| ((avg * k).min(100.0), (high * k).min(100.0))));
    }
    points
}

/// The weekly card: the week's points, the alert lines of the action log, the main drive (`since`: see `one_rule`).
pub fn week_summary(h: &History, paths: &crate::paths::Paths, main: Option<&crate::sample::disks::Drive>, since: Since, now_s: i64) -> summary::WeekSummary {
    let alerts = marks_since(paths, now_s - WEEK_SECS).len();
    summary::week_summary(&one_rule(h.range(Span::Week), since, main), main.map(|d| d.usable_bytes()), alerts as u32, alerts >= MARKS_CAP)
}

/// How long a weekly card is kept before it is made again.
pub const WEEK_KEEP_S: i64 = 600;

/// The last weekly card. Making it copies a week of readings and reads the end of the action log, and the
/// Overview asks now and then, so the answer is kept for ten minutes, or until a new alert was written.
#[derive(Default)]
pub struct WeekCache {
    slot: Mutex<Option<(i64, u64, summary::WeekSummary)>>,
}

impl WeekCache {
    /// The kept card when it is younger than ten minutes and no alert came since (`alerts_seen` counts them);
    /// otherwise `make` runs (outside the lock) and its answer is kept.
    pub fn get(&self, now_s: i64, alerts_seen: u64, make: impl FnOnce() -> summary::WeekSummary) -> summary::WeekSummary {
        if let Some((at, seen, w)) = lock(&self.slot).as_ref() {
            if *seen == alerts_seen && now_s >= *at && now_s - *at < WEEK_KEEP_S {
                return w.clone();
            }
        }
        let w = make();
        *lock(&self.slot) = Some((now_s, alerts_seen, w.clone()));
        w
    }
}

pub fn view(h: &History, paths: &crate::paths::Paths, span: Span, now_s: i64) -> HistoryView {
    let mut points = h.range(span);
    if span == Span::Hour {
        points.retain(|p| p.t_s >= now_s - HOUR_SECS);
    }
    HistoryView { gaps: gaps(&points, span.step_s()), marks: marks_since(paths, now_s - span.window_s()), step_s: span.step_s(), points, note: h.note() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::*;

    #[test]
    fn the_hour_span_is_the_last_hour_of_the_day_ring_only() {
        assert_eq!(Span::parse("hour"), Some(Span::Hour));
        assert_eq!((Span::Hour.step_s(), Span::Hour.window_s()), (DAY_STEP, 3600));
        let d = tempfile::tempdir().unwrap();
        let now = 1_800_000_000;
        let h = open(&d, now - 7200);
        for i in 0..120 {
            h.on_sample(&sample(now - 7200 + i * 60, 10.0, None));
        }
        let paths = crate::paths::Paths::under(d.path());
        let day = view(&h, &paths, Span::Day, now);
        let hour = view(&h, &paths, Span::Hour, now);
        assert!(day.points.len() > hour.points.len(), "{} {}", day.points.len(), hour.points.len());
        assert!(!hour.points.is_empty() && hour.points.len() <= 61);
        assert!(hour.points.iter().all(|p| p.t_s >= now - 3600));
        assert_eq!(hour.step_s, 60);
    }

    use std::os::unix::fs::PermissionsExt;

    fn sample(t_s: i64, cpu: f32, temp: Option<f32>) -> Sample {
        Sample {
            t_ms: t_s * 1000,
            cpu: CpuView { load_pct: cpu, per_thread: vec![], temp_c: temp, freq_mhz: None, watts: None, model: String::new() },
            gpus: vec![],
            mem: MemView { total_kb: 1000, used_kb: 250, swap_total_kb: 0, swap_used_kb: 0, stick_temps_c: vec![], pressure: None, pressure_level: crate::sample::pressure::Level::None, swap_kind: crate::sample::swap::SwapKind::None },
            drives: vec![],
            unmounted: vec![],
            io: Rates { read_bps: 10, write_bps: 20 },
            net: Rates2 { rx_bps: 1, tx_bps: 2 },
            batteries: vec![],
            locked: vec![],
            fans: vec![],
            volts: vec![],
            uptime_secs: 0,
        }
    }

    fn open(d: &tempfile::TempDir, now: i64) -> History {
        History::open(d.path(), now).0
    }

    /// Waits for the worker thread of the last `tick` to finish.
    fn idle(h: &History) {
        while h.writing.load(Ordering::Acquire) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn written(h: &History) -> u64 {
        idle(h);
        h.bytes_written.load(Ordering::Relaxed)
    }

    #[test]
    fn the_weekly_card_is_kept_for_ten_minutes_and_made_again_after_a_new_alert() {
        let c = WeekCache::default();
        let made = std::cell::Cell::new(0);
        let mk = || {
            made.set(made.get() + 1);
            summary::WeekSummary { alerts: made.get(), ..Default::default() }
        };
        assert_eq!(c.get(1000, 0, mk).alerts, 1);
        assert_eq!(c.get(1000 + 599, 0, mk).alerts, 1, "kept");
        assert_eq!(c.get(1000 + 600, 0, mk).alerts, 2, "ten minutes: made again");
        assert_eq!(c.get(1000 + 700, 1, mk).alerts, 3, "a new alert was written");
        assert_eq!(c.get(500, 1, mk).alerts, 4, "a clock that went back is not trusted");
        assert_eq!(made.get(), 4);
    }

    #[test]
    fn metric_order_matches_the_point_layout() {
        for (i, m) in Metric::ALL.iter().enumerate() {
            assert_eq!(m.index(), i);
        }
        assert_eq!(serde_json::to_string(&Metric::MainDriveUsed).unwrap(), "\"main_drive_used\"");
    }

    #[test]
    fn a_sleeping_card_leaves_a_gap_and_its_neighbour_does_not_fill_it() {
        use crate::sample::gpu::{Gpu, GpuKind};
        let card = |kind, load, temp, asleep| Gpu { name: "Card".into(), kind, load_pct: load, temp_c: temp, watts: load, clock_mhz: None, vram_used_mb: None, vram_total_mb: None, volts: None, power_limit_w: None, asleep, missing: None };
        let mut s = sample(0, 5.0, Some(50.0));
        s.gpus = vec![card(GpuKind::Discrete, None, None, true), card(GpuKind::Integrated, Some(3.0), Some(44.0), false)];
        let v = values(&s);
        assert_eq!([Metric::GpuLoad, Metric::GpuTemp, Metric::GpuPower].map(|m| v[m.index()]), [None, None, None]);
    }

    #[test]
    fn a_minute_in_which_the_pace_changed_has_a_true_average() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 0);
        // Half a minute in sight at 10 %, a reading a second; then half a minute out of sight at 70 %, one every five.
        for t in (0..=30).chain((35..=60).step_by(5)) {
            h.on_sample(&sample(t, if t <= 30 { 10.0 } else { 70.0 }, None));
        }
        h.on_sample(&sample(125, 0.0, None));
        let p = h.range(Span::Day).remove(0);
        let (avg, high) = p.v[Metric::CpuLoad.index()].unwrap();
        assert_eq!((p.t_s, high), (0, 70.0));
        assert!((avg - 35.0).abs() < 0.1, "{avg}");
    }

    #[test]
    fn samples_fold_into_a_minute_with_average_and_highest() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 0);
        for (t, c) in [(600, 10.0), (610, 30.0), (620, 20.0)] {
            h.on_sample(&sample(t, c, Some(50.0)));
        }
        let day = h.range(Span::Day);
        assert_eq!(day.len(), 1);
        assert_eq!(day[0].t_s, 600);
        assert_eq!(day[0].v[Metric::CpuLoad.index()], Some((20.0, 30.0)));
        assert_eq!(day[0].v[Metric::MemUsed.index()], Some((25.0, 25.0)));
        assert_eq!(day[0].v[Metric::GpuLoad.index()], None);
        assert_eq!(day[0].v[Metric::SwapUsed.index()], None);
    }

    #[test]
    fn ten_minute_points_are_average_of_averages_and_highest_of_highs() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 0);
        // minutes 0..10 with load = minute number (two samples each: m and m+2).
        for m in 0..10 {
            h.on_sample(&sample(m * 60, m as f32, None));
            h.on_sample(&sample(m * 60 + 5, m as f32 + 2.0, None));
        }
        h.on_sample(&sample(600, 50.0, None));
        let week = h.range(Span::Week);
        assert_eq!(week.len(), 2);
        // minute averages are 1..10, highs 2..11
        assert_eq!(week[0].v[0], Some((5.5, 11.0)));
        assert_eq!(week[1].t_s, 600);
        assert_eq!(h.range(Span::Day).len(), 11);
    }

    #[test]
    fn day_ring_rolls_over_and_drops_the_oldest() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 0);
        let n = DAY_CAP as i64 + 100;
        for m in 0..n {
            h.on_sample(&sample(m * 60, 1.0, None));
        }
        let day = h.range(Span::Day);
        assert_eq!(day.len(), DAY_CAP);
        assert_eq!(day.last().unwrap().t_s, (n - 1) * 60);
        assert_eq!(day[0].t_s, 100 * 60);
    }

    #[test]
    fn week_ring_never_exceeds_its_size() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 0);
        for m in 0..(WEEK_CAP as i64 + 60) * 10 {
            h.on_sample(&sample(m * 60, 1.0, None));
        }
        assert!(h.range(Span::Week).len() <= WEEK_CAP);
        assert!(h.range(Span::Day).len() <= DAY_CAP);
        h.flush(1_000_000);
        for (f, cap) in [(ring::DAY_FILE, DAY_CAP), (ring::WEEK_FILE, WEEK_CAP)] {
            let lines = std::fs::read_to_string(d.path().join(f)).unwrap().lines().count();
            assert!(lines <= cap, "{f} has {lines}");
        }
    }

    #[test]
    fn a_batch_is_written_only_every_five_minutes() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 10_000);
        for i in 0..1000 {
            h.on_sample(&sample(10_000 + i, 5.0, None));
        }
        assert!(!h.tick(10_100));
        assert!(!d.path().join(ring::DAY_FILE).exists());
        assert!(h.tick(10_300));
        idle(&h);
        assert!(d.path().join(ring::DAY_FILE).exists());
        assert!(!h.tick(10_301));
        // nothing changed: the next batch time passes without a write
        assert!(!h.tick(10_700));
        h.on_sample(&sample(11_100, 5.0, None));
        h.on_sample(&sample(11_160, 5.0, None)); // finishes the minute before it
        assert!(!h.tick(10_800));
        assert!(h.tick(11_000));
        idle(&h);
    }

    #[test]
    fn a_panicking_writer_still_frees_the_flag() {
        let flag = Arc::new(AtomicBool::new(true));
        let f = flag.clone();
        let t = std::thread::spawn(move || {
            let _free = WriteFlag(f);
            panic!("the disk went away");
        });
        assert!(t.join().is_err());
        assert!(!flag.load(Ordering::Acquire));
    }

    #[test]
    fn a_batch_still_being_written_is_skipped_and_the_next_one_catches_up() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 0);
        h.on_sample(&sample(0, 1.0, None));
        h.on_sample(&sample(70, 1.0, None));
        h.writing.store(true, Ordering::Release); // the previous write has not finished
        assert!(!h.tick(400));
        assert!(!d.path().join(ring::DAY_FILE).exists());
        h.writing.store(false, Ordering::Release);
        assert!(h.tick(401));
        idle(&h);
        assert_eq!(std::fs::read_to_string(d.path().join(ring::DAY_FILE)).unwrap().lines().count(), 1);
    }

    #[test]
    fn the_quit_flush_does_not_wait_for_ever_behind_a_stuck_writer() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 0);
        h.on_sample(&sample(0, 1.0, None));
        h.writing.store(true, Ordering::Release);
        let start = std::time::Instant::now();
        h.flush(10);
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        assert!(!d.path().join(ring::DAY_FILE).exists());
        assert!(h.writing.load(Ordering::Acquire), "someone else's write is left alone");
    }

    #[test]
    fn a_failed_write_is_retried_in_full_at_the_next_batch() {
        let d = tempfile::tempdir().unwrap();
        let blocked = d.path().join("state");
        std::fs::write(&blocked, b"a file where the folder should be").unwrap();
        let h = open_at(&blocked, 0);
        for m in 0..12 {
            h.on_sample(&sample(m * 60, 5.0, Some(50.0)));
        }
        assert!(h.tick(400));
        idle(&h);
        assert!(lock(&h.inner).retry, "a failed write stays pending");
        std::fs::remove_file(&blocked).unwrap();
        h.on_sample(&sample(12 * 60, 5.0, Some(50.0)));
        h.on_sample(&sample(13 * 60, 5.0, Some(50.0)));
        assert!(h.tick(800));
        idle(&h);
        assert!(!lock(&h.inner).retry);
        let (h2, note) = History::open(&blocked, 1000);
        assert!(note.is_none());
        // everything from before the failure is there, in order, once
        let t: Vec<i64> = h2.range(Span::Day).iter().map(|p| p.t_s).collect();
        assert_eq!(t, (0..13).map(|m| m * 60).collect::<Vec<_>>());
        assert_eq!(h2.range(Span::Week).len(), h.range(Span::Week).len() - usize::from(h.range(Span::Week).last().unwrap().t_s != h2.range(Span::Week).last().unwrap().t_s));
    }

    fn open_at(dir: &Path, now: i64) -> History {
        History::open(dir, now).0
    }

    #[test]
    fn an_hour_of_readings_writes_little_and_reads_back_the_same() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 0);
        for t in 0..3600 {
            h.on_sample(&sample(t, (t % 50) as f32, Some(55.0)));
            if t % 60 == 59 {
                h.tick(t);
                idle(&h);
            }
        }
        // Appending minute points (about 60 lines) and rewriting the week file only when a ten-minute
        // point is new: a few tens of kilobytes, where rewriting both files every time came to ~100 KB.
        let w = written(&h);
        assert!(w < 40_000, "{w} bytes written in an hour");
        h.flush(3600);
        let (h2, _) = History::open(d.path(), 3600);
        assert_eq!(h2.range(Span::Day), h.range(Span::Day));
        assert_eq!(h2.range(Span::Week), h.range(Span::Week));
        assert_eq!(h.range(Span::Day).len(), 60);
        assert_eq!(h.range(Span::Week).len(), 6);
    }

    #[test]
    fn the_day_file_is_compacted_when_it_holds_twice_the_ring() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 0);
        let n = 2 * DAY_CAP as i64 + 200;
        for m in 0..n {
            h.on_sample(&sample(m * 60, 1.0, None));
            h.tick(m * 60);
            idle(&h);
            let lines = std::fs::read_to_string(d.path().join(ring::DAY_FILE)).map_or(0, |t| t.lines().count());
            assert!(lines <= 2 * DAY_CAP, "{lines} lines at minute {m}");
        }
        h.flush(n * 60);
        let (h2, _) = History::open(d.path(), n * 60);
        assert_eq!(h2.range(Span::Day), h.range(Span::Day));
        assert_eq!(h2.range(Span::Day).len(), DAY_CAP);
        // opening compacts what it dropped
        let lines = std::fs::read_to_string(d.path().join(ring::DAY_FILE)).unwrap().lines().count();
        assert_eq!(lines, DAY_CAP);
    }

    #[test]
    fn a_clock_more_than_an_hour_back_forgets_what_is_ahead_of_it() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 0);
        for m in 0..5 {
            h.on_sample(&sample(100_000 + m * 60, 10.0, None));
        }
        h.on_sample(&sample(100_000 - 7200, 20.0, None));
        h.on_sample(&sample(100_000 - 7200 + 70, 30.0, None));
        let day = h.range(Span::Day);
        assert_eq!(day.len(), 2);
        assert!(day.windows(2).all(|w| w[0].t_s < w[1].t_s));
        assert!(day[0].t_s <= 100_000 - 7200 + 60 && day[1].v[0] == Some((30.0, 30.0)));
        assert!(h.range(Span::Week).iter().all(|p| p.t_s <= 100_000 - 7200 + 600));
        h.flush(100_000);
        // the files were rewritten to match
        let (h2, _) = History::open(d.path(), 100_000 - 7000);
        assert_eq!(h2.range(Span::Day), day);
    }

    #[test]
    fn the_baseline_is_taken_once_after_three_days_and_survives_restarts_and_damage() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 0);
        let mut t = 0;
        // 2.5 days: no baseline yet
        while t < 2 * DAY_SECS + DAY_SECS / 2 {
            h.on_sample(&sample(t, 10.0, Some(50.0)));
            t += 60;
        }
        assert_eq!(h.baseline(), None);
        while t < 5 * DAY_SECS {
            h.on_sample(&sample(t, 10.0, Some(if t < 3 * DAY_SECS { 50.0 } else { 70.0 })));
            t += 60;
        }
        let b = h.baseline().unwrap();
        assert_eq!((b.cpu_temp, b.gpu_temp, b.from_s, b.to_s), (Some(50.0), None, 0, 3 * DAY_SECS));
        // later days do not change it; the comparison uses it
        for _ in 0..2000 {
            h.on_sample(&sample(t, 10.0, Some(70.0)));
            t += 60;
        }
        assert_eq!(h.baseline(), Some(b.clone()));
        let c = h.summary(t).comparison.unwrap();
        assert_eq!((c.before, c.now), (50.0, 70.0));
        h.flush(t);
        let path = d.path().join(BASELINE_FILE);
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let (h2, _) = History::open(d.path(), t);
        assert_eq!(h2.baseline(), Some(b));
        // a damaged file is ignored; no comparison until it is rebuilt
        std::fs::write(&path, b"{ not json").unwrap();
        let (h3, note) = History::open(d.path(), t);
        assert_eq!((h3.baseline(), note), (None, None));
        assert_eq!(h3.summary(t).comparison, None);
        for _ in 0..20 {
            h3.on_sample(&sample(t, 10.0, Some(60.0)));
            t += 600;
        }
        assert!(h3.baseline().is_some(), "rebuilt once three days are covered again");
    }

    #[test]
    fn flush_writes_the_rest_and_a_restart_reads_it_back() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 1000);
        for m in 0..25 {
            h.on_sample(&sample(1000 + m * 60, 40.0, Some(60.0)));
        }
        assert!(!d.path().join(ring::DAY_FILE).exists());
        h.flush(1000 + 25 * 60);
        let (h2, note) = History::open(d.path(), 1000 + 26 * 60);
        assert!(note.is_none());
        assert_eq!(h2.range(Span::Day), h.range(Span::Day));
        assert_eq!(h2.range(Span::Week), h.range(Span::Week));
        // a sample in the same minute as the last point merges instead of repeating the time
        h2.on_sample(&sample(1000 + 24 * 60 + 10, 60.0, Some(60.0)));
        let day = h2.range(Span::Day);
        assert_eq!(day.len(), 25);
        assert!(day.windows(2).all(|w| w[0].t_s < w[1].t_s));
    }

    #[test]
    fn a_damaged_file_is_set_aside_with_a_note_and_the_other_survives() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(ring::DAY_FILE), b"\xff\xfe broken").unwrap();
        let h = open(&d, 1000);
        h.on_sample(&sample(1000, 1.0, None));
        h.flush(2000);
        let (h2, note) = History::open(d.path(), 2000);
        assert!(note.is_none());
        assert_eq!(h2.range(Span::Day).len(), 1);
        assert!(d.path().join("history-day.jsonl.damaged").exists());
        // the note is given on the open that found it
        std::fs::write(d.path().join(ring::WEEK_FILE), b"nope\nnope\n").unwrap();
        let (h3, note) = History::open(d.path(), 2000);
        assert_eq!(note.as_deref(), Some(DAMAGED_NOTE));
        assert_eq!(h3.note(), note);
    }

    #[test]
    fn a_clock_that_goes_back_drops_those_samples() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 0);
        h.on_sample(&sample(6000, 10.0, None));
        h.on_sample(&sample(4200, 99.0, None));
        h.on_sample(&sample(6070, 20.0, None));
        h.on_sample(&sample(6010, 99.0, None)); // a minute back
        let day = h.range(Span::Day);
        assert_eq!(day.iter().map(|p| p.t_s).collect::<Vec<_>>(), vec![6000, 6060]);
        assert_eq!(day[0].v[0], Some((10.0, 10.0)));
    }

    #[test]
    fn two_days_asleep_is_a_gap_not_a_line() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 0);
        let mut t = 0;
        for _ in 0..30 {
            h.on_sample(&sample(t, 10.0, None));
            t += 600;
        }
        t += 2 * DAY_SECS;
        for _ in 0..30 {
            h.on_sample(&sample(t, 10.0, None));
            t += 600;
        }
        let week = h.range(Span::Week);
        let g = gaps(&week, WEEK_STEP);
        assert_eq!(g, vec![Gap { from_s: 29 * 600, to_s: 29 * 600 + 2 * DAY_SECS + 600 }]);
        // ordinary neighbours and a missed point or two are not gaps
        let p = |t| Point { t_s: t, v: [None; METRICS] };
        assert!(gaps(&[p(0), p(600), p(1500)], 600).is_empty());
        assert_eq!(gaps(&[p(0), p(1501)], 600).len(), 1);
        assert!(gaps(&[], 60).is_empty() && gaps(&[p(1)], 60).is_empty());
    }

    #[test]
    fn answers_for_advice_read_the_week() {
        let d = tempfile::tempdir().unwrap();
        let h = open(&d, 0);
        assert_eq!(h.covers_days(), 0.0);
        assert_eq!(h.typical(Metric::CpuTemp, 0, 10), None);
        for m in 0..(4 * 24 * 60) {
            h.on_sample(&sample(m * 60, 10.0, Some(if m < 60 { 90.0 } else { 50.0 })));
        }
        assert!(h.covers_days() > 3.9);
        assert!(h.hours_above(Metric::CpuTemp, 80.0, 0) > 0.9);
        assert_eq!(h.typical(Metric::CpuTemp, 0, 4 * DAY_SECS), Some(50.0));
        assert!(h.summary(0).comparison.is_some());
    }

    #[test]
    fn only_the_tail_of_a_big_action_log_is_read_for_marks() {
        let d = tempfile::tempdir().unwrap();
        let paths = crate::paths::Paths::under(d.path());
        let e = |time, action: &str, msg: &str| crate::actionlog::ActionEntry { time, action: action.into(), target: "x".into(), freed_bytes: 0, ok: true, message: msg.into() };
        crate::actionlog::append(&paths, &e(10, "alert", "very old")).unwrap();
        let filler = e(20, "trash", &"x".repeat(200));
        for _ in 0..3000 {
            crate::actionlog::append(&paths, &filler).unwrap();
        }
        crate::actionlog::append(&paths, &e(30, "alert", "recent")).unwrap();
        assert!(std::fs::metadata(crate::actionlog::log_path(&paths)).unwrap().len() > 2 * LOG_TAIL);
        assert_eq!(marks_since(&paths, 0), vec![Mark { t_s: 30, text: "recent".into() }]);
    }

    #[test]
    fn marks_come_from_alert_lines_of_the_action_log() {
        let d = tempfile::tempdir().unwrap();
        let paths = crate::paths::Paths::under(d.path());
        let e = |time, action: &str, msg: &str| crate::actionlog::ActionEntry { time, action: action.into(), target: "CpuHot".into(), freed_bytes: 0, ok: true, message: msg.into() };
        for x in [e(100, "alert", "too old"), e(5000, "trash", "not an alert"), e(6000, "alert", "Processor is hot")] {
            crate::actionlog::append(&paths, &x).unwrap();
        }
        let mut f = std::fs::OpenOptions::new().append(true).open(crate::actionlog::log_path(&paths)).unwrap();
        std::io::Write::write_all(&mut f, b"not json\n").unwrap();
        assert_eq!(marks_since(&paths, 1000), vec![Mark { t_s: 6000, text: "Processor is hot".into() }]);
        assert!(marks_since(&crate::paths::Paths::under(&d.path().join("none")), 0).is_empty());
    }
    #[test]
    fn the_weekly_card_counts_this_weeks_alert_lines_only() {
        let d = tempfile::tempdir().unwrap();
        let paths = crate::paths::Paths::under(d.path());
        let e = |time, action: &str| crate::actionlog::ActionEntry { time, action: action.into(), target: "CpuHot".into(), freed_bytes: 0, ok: true, message: "x".into() };
        let now = 10 * DAY_SECS;
        for x in [e(now - 9 * DAY_SECS, "alert"), e(now - 3 * DAY_SECS, "alert"), e(now - 60, "alert"), e(now - 60, "trash")] {
            crate::actionlog::append(&paths, &x).unwrap();
        }
        let pts: Vec<Point> = (0..300).map(|i| Point { t_s: now - 3 * DAY_SECS + i * WEEK_STEP, v: [None; METRICS] }).collect();
        ring::save(&d.path().join(ring::WEEK_FILE), &pts).unwrap();
        let h = open(&d, now);
        let w = week_summary(&h, &paths, None, Since::default(), now);
        assert!(w.ready);
        assert_eq!((w.alerts, w.alerts_capped), (2, false));
        let w = week_summary(&open(&tempfile::tempdir().unwrap(), now), &paths, None, Since::default(), now);
        assert!(!w.ready);
    }

    #[test]
    fn readings_from_before_the_free_space_counted_as_df_does_are_brought_over() {
        // An ext4 drive of 1000 units that keeps 50 back. 500 used was "50 %" and is 52.6 % now; nothing was written.
        let main = crate::sample::disks::Drive { mount: "/".into(), device: "sda1".into(), fs: "ext4".into(), total_bytes: 1000, used_bytes: 500, avail_bytes: 450, model: None, temp_c: None, disk: None, disks: vec![] };
        let since = 200 * WEEK_STEP + 120;
        let pts: Vec<Point> = (0..400).map(|i| {
            let mut v = [None; METRICS];
            let used = match i { 0..200 => 50.0, 200 => 51.0, _ => 500.0 * 100.0 / 950.0 };
            v[Metric::MainDriveUsed.index()] = Some((used, used));
            v[Metric::CpuLoad.index()] = Some((1.0, 1.0));
            Point { t_s: i * WEEK_STEP, v }
        }).collect();
        let raw = summary::week_summary(&pts, Some(950), 0, false);
        assert!(raw.free_change_pct.unwrap() < -2.0, "left alone, the week would claim that space was lost");
        let once = |t| Since { first: t, last: t };
        let fixed = one_rule(pts.clone(), once(since), Some(&main));
        let w = summary::week_summary(&fixed, Some(950), 0, false);
        assert!(w.free_change_pct.unwrap().abs() < 0.001 && w.free_change_bytes == Some(0), "{w:?}");
        assert_eq!(fixed[200].v[Metric::MainDriveUsed.index()], None, "the slot that holds both");
        assert_eq!((fixed[200].v[Metric::CpuLoad.index()], &fixed[201]), (Some((1.0, 1.0)), &pts[201]), "nothing else is touched");
        // No drive to go by: the old ones are left out, not guessed.
        let without = one_rule(pts.clone(), once(since), None);
        assert!(without[..201].iter().all(|p| p.v[Metric::MainDriveUsed.index()].is_none()) && without[201] == pts[201]);
        // Before any switch was noted nothing changes.
        assert_eq!(one_rule(pts.clone(), once(0), Some(&main)), pts);
        // The old version ran again after that, until slot 300: what lies between can be either way and is left out.
        let twice = one_rule(pts.clone(), Since { first: since, last: 300 * WEEK_STEP }, Some(&main));
        let used = |p: &Point| p.v[Metric::MainDriveUsed.index()];
        assert_eq!(twice[..200], fixed[..200], "the old readings are brought over once");
        assert!(twice[200..300].iter().all(|p| used(p).is_none()) && twice[300..] == pts[300..]);
    }

}
