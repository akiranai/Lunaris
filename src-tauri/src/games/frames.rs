//! Reading a finished MangoHud log (version 5, 7.1). MangoHud writes a CSV: a small header block (system
//! facts, optionally a version line first), then a line naming the columns (`fps,frametime,cpu_load,...,elapsed`),
//! then one row per sample. Only the columns `fps` and `frametime` matter here, found by their NAMES in that line,
//! so a different column order or extra columns do not matter.
//!
//! What was checked on this machine (the installed library, read only): the column names above and the file
//! names (`<program>_<YYYY-MM-DD_HH-MM-SS>.csv`, and `..._summary.csv` next to it). The unit of `frametime` could
//! not be read out of the library, so the reader works it out from the log itself: `frametime × fps` is about
//! 1 000 when the unit is milliseconds, about 1 000 000 for microseconds. A log with only one of the two columns
//! is read with that column alone.
//!
//! The file is streamed line by line (a line longer than `LINE_MAX` is dropped, a cut-off or garbled line is
//! skipped), at most `MAX_ROWS` rows are kept, so a multi-hour log cannot fill memory. Nothing here touches
//! a file that is not named by the caller.

use std::io::{BufRead, Read};

/// Rows kept at most: 1.5 million samples, which at one every 50 ms is about 20 hours of log (4 bytes each in
/// memory). The per-game file asks MangoHud to log for 4 hours (`LOG_SECONDS`), so that is the real limit.
pub const MAX_ROWS: usize = 1_500_000;
/// A line longer than this is garbage.
pub const LINE_MAX: usize = 8192;
/// How many lines are looked at to find the line that names the columns.
pub const HEADER_LINES: usize = 40;
/// Fewer rows than this give no statistics (too little to say anything).
pub const MIN_ROWS: usize = 60;

/// What a session's log came to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    pub fps_avg: f32,
    /// The "1 % low": the frame rate that corresponds to the 99th-percentile frame time.
    pub fps_low1: f32,
    pub frametime_ms_p99: f32,
    pub rows: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Ms,
    Us,
    Ns,
}

impl Unit {
    fn to_ms(self, v: f64) -> f64 {
        match self {
            Unit::Ms => v,
            Unit::Us => v / 1e3,
            Unit::Ns => v / 1e6,
        }
    }
}

/// Rows from one or several logs of one session.
#[derive(Default)]
pub struct Acc {
    /// Frame times in milliseconds.
    ft: Vec<f32>,
    /// True when some rows were left out for the cap.
    pub capped: bool,
}

impl Acc {
    pub fn rows(&self) -> usize {
        self.ft.len()
    }

    /// Reads one log from `r`. Never fails: whatever cannot be read is skipped.
    pub fn read(&mut self, r: impl Read) {
        let mut br = std::io::BufReader::with_capacity(64 * 1024, r);
        let mut line = Vec::with_capacity(256);
        let mut cols: Option<(Option<usize>, Option<usize>)> = None;
        let mut ncols = 0usize;
        let mut seen_header_lines = 0usize;
        let mut pending: Vec<(f64, f64)> = Vec::new();
        let mut unit: Option<Unit> = None;
        let mut fps_only: Vec<f32> = Vec::new();
        loop {
            line.clear();
            let n = match (&mut br).take(LINE_MAX as u64).read_until(b'\n', &mut line) {
                Ok(n) => n,
                Err(_) => break,
            };
            if n == 0 {
                break;
            }
            if line.last() != Some(&b'\n') && n == LINE_MAX {
                // A line that is not over within the limit: drop it up to its end.
                let mut sink = Vec::new();
                loop {
                    sink.clear();
                    match (&mut br).take(LINE_MAX as u64).read_until(b'\n', &mut sink) {
                        Ok(0) | Err(_) => break,
                        Ok(_) if sink.last() == Some(&b'\n') => break,
                        Ok(_) => {}
                    }
                }
                continue;
            }
            let text = String::from_utf8_lossy(&line);
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            let Some((fps_i, ft_i)) = cols else {
                seen_header_lines += 1;
                if seen_header_lines > HEADER_LINES {
                    break;
                }
                let names: Vec<&str> = text.split(',').map(str::trim).collect();
                let at = |n: &str| names.iter().position(|x| x.eq_ignore_ascii_case(n));
                let (f, t) = (at("fps"), at("frametime"));
                if f.is_some() || t.is_some() {
                    cols = Some((f, t));
                    ncols = names.iter().rposition(|n| !n.is_empty()).map_or(0, |i| i + 1);
                }
                continue;
            };
            let fields: Vec<&str> = text.split(',').collect();
            let num = |i: Option<usize>| i.and_then(|i| fields.get(i)).and_then(|s| s.trim().parse::<f64>().ok()).filter(|v| v.is_finite() && *v >= 0.0);
            let (fps, ft) = (num(fps_i), num(ft_i));
            // A cut-off last line has fewer fields than the header names: it is not used.
            if fps.is_none() && ft.is_none() || fields.len() < ncols {
                continue;
            }
            match (unit, ft) {
                (Some(u), Some(t)) => self.push(u.to_ms(t)),
                (None, Some(t)) if ft_i.is_some() && fps_i.is_none() => {
                    // frametime alone: milliseconds unless the magnitude says otherwise
                    pending.push((0.0, t));
                    if pending.len() >= 50 {
                        unit = Some(guess_alone(&pending));
                        for (_, t) in pending.drain(..) {
                            self.push(unit.unwrap().to_ms(t));
                        }
                    }
                }
                (None, Some(t)) => {
                    pending.push((fps.unwrap_or(0.0), t));
                    if pending.len() >= 50 {
                        unit = Some(guess_with_fps(&pending));
                        for (_, t) in pending.drain(..) {
                            self.push(unit.unwrap().to_ms(t));
                        }
                    }
                }
                (_, None) => {
                    if let Some(f) = fps.filter(|f| *f > 0.0 && *f < 10_000.0) {
                        if fps_only.len() < MAX_ROWS {
                            fps_only.push((1000.0 / f) as f32);
                        } else {
                            self.capped = true;
                        }
                    }
                }
            }
            if self.capped {
                break;
            }
        }
        // A short log may end before the unit was settled.
        if !pending.is_empty() {
            let u = if cols.is_some_and(|c| c.0.is_none()) { guess_alone(&pending) } else { guess_with_fps(&pending) };
            for (_, t) in pending.drain(..) {
                self.push(u.to_ms(t));
            }
        }
        // A log with no frame-time column: the frame rate column stands in for it.
        if self.ft.is_empty() {
            for v in fps_only {
                self.push(v as f64);
            }
        }
    }

    fn push(&mut self, ms: f64) {
        // A frame time under 0.05 ms or over 10 s is not a real frame.
        if !(0.05..=10_000.0).contains(&ms) {
            return;
        }
        if self.ft.len() >= MAX_ROWS {
            self.capped = true;
            return;
        }
        self.ft.push(ms as f32);
    }

    /// The numbers, or `None` when there are too few rows.
    pub fn stats(&mut self) -> Option<Stats> {
        let n = self.ft.len();
        if n < MIN_ROWS {
            return None;
        }
        let mean = self.ft.iter().map(|v| *v as f64).sum::<f64>() / n as f64;
        let idx = ((n as f64 * 0.99).ceil() as usize).clamp(1, n) - 1;
        let (_, p99, _) = self.ft.select_nth_unstable_by(idx, |a, b| a.total_cmp(b));
        let p99 = *p99;
        (mean > 0.0 && p99 > 0.0).then(|| Stats { fps_avg: (1000.0 / mean) as f32, fps_low1: 1000.0 / p99, frametime_ms_p99: p99, rows: n })
    }
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

/// Frame time with a frame rate beside it: the product tells the unit.
fn guess_with_fps(rows: &[(f64, f64)]) -> Unit {
    let mut prod: Vec<f64> = rows.iter().filter(|(f, t)| *f > 0.0 && *t > 0.0).map(|(f, t)| f * t).collect();
    if prod.is_empty() {
        return guess_alone(rows);
    }
    let m = median(&mut prod);
    if m > 3e7 { Unit::Ns } else if m > 3e4 { Unit::Us } else { Unit::Ms }
}

/// Frame time alone: a typical frame is a few milliseconds to a few dozen; thousands mean microseconds.
fn guess_alone(rows: &[(f64, f64)]) -> Unit {
    let mut t: Vec<f64> = rows.iter().map(|r| r.1).collect();
    if t.is_empty() {
        return Unit::Ms;
    }
    let m = median(&mut t);
    if m > 5e5 { Unit::Ns } else if m > 500.0 { Unit::Us } else { Unit::Ms }
}

/// Reads the files named, in order, into one set of numbers. A file that cannot be opened is skipped.
pub fn stats_of_files(paths: &[std::path::PathBuf]) -> Option<Stats> {
    let mut acc = Acc::default();
    for p in paths {
        if let Ok(f) = std::fs::File::open(p) {
            acc.read(f);
        }
        if acc.capped {
            break;
        }
    }
    acc.stats()
}

// ---- which files ----

/// MangoHud's own naming: `<program>_<YYYY-MM-DD_HH-MM-SS>.csv`, and the same with `_summary` before `.csv`.
/// Returns (is a log of this kind, is the summary one).
pub fn log_name(name: &str) -> Option<bool> {
    let stem = name.strip_suffix(".csv")?;
    let (stem, summary) = match stem.strip_suffix("_summary") {
        Some(s) => (s, true),
        None => (stem, false),
    };
    let b = stem.as_bytes();
    // The last 19 characters are `YYYY-MM-DD_HH-MM-SS`.
    if b.len() < 21 || b[b.len() - 20] != b'_' {
        return None;
    }
    let ts = &b[b.len() - 19..];
    let ok = ts.iter().enumerate().all(|(i, c)| match i {
        4 | 7 | 13 | 16 => *c == b'-',
        10 => *c == b'_',
        _ => c.is_ascii_digit(),
    });
    ok.then_some(summary)
}

/// Frame rate is measured for this long at most per session (MangoHud's `log_duration`), in seconds.
pub const LOG_SECONDS: i64 = 4 * 3600;
/// Milliseconds between two samples, as the per-game file asks (`log_interval`).
pub const LOG_INTERVAL_MS: i64 = 50;

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The moment a log began, read from the `YYYY-MM-DD_HH-MM-SS` in its file name (MangoHud writes local time;
/// `off` gives the zone's offset at an instant). `None` for a name that is not MangoHud's or a stamp that is
/// not a real date and time.
pub fn log_stamp(name: &str, off: &dyn Fn(i64) -> i64) -> Option<i64> {
    log_name(name)?;
    let stem = name.strip_suffix(".csv")?;
    let stem = stem.strip_suffix("_summary").unwrap_or(stem);
    let ts = stem.get(stem.len().checked_sub(19)?..)?;
    let num = |a: usize, z: usize| ts.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1970..=2200).contains(&y) || !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 59 {
        return None;
    }
    Some(crate::timeutil::local_instant(days_from_civil(y, mo, d), h * 3600 + mi * 60 + se, off))
}

/// A log found in a game's folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: std::path::PathBuf,
    pub mtime_s: i64,
    /// When the log began, from its name.
    pub stamp_s: i64,
}

fn mtime_s(m: &std::fs::Metadata) -> Option<i64> {
    m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

/// The logs (not the summaries) in `dir`: regular files only, never a link, named the way MangoHud names them.
pub fn list_logs(dir: &std::path::Path) -> Vec<Found> {
    list_logs_with(dir, &crate::timeutil::local_offset_s)
}

pub fn list_logs_with(dir: &std::path::Path, off: &dyn Fn(i64) -> i64) -> Vec<Found> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<Found> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            (log_name(&name) == Some(false)).then_some(())?;
            let stamp_s = log_stamp(&name, off)?;
            let m = std::fs::symlink_metadata(e.path()).ok().filter(|m| m.is_file())?;
            Some(Found { path: e.path(), mtime_s: mtime_s(&m)?, stamp_s })
        })
        .collect();
    v.sort_by(|a, b| a.stamp_s.cmp(&b.stamp_s).then_with(|| a.path.cmp(&b.path)));
    v.truncate(200);
    v
}

/// Removes a log and the summary file that sits next to it. Only a path that `list_logs` could have returned
/// (a MangoHud-named file directly inside `dir`) is touched.
pub fn delete_log(dir: &std::path::Path, found: &Found) {
    let ok = found.path.parent() == Some(dir) && found.path.file_name().and_then(|n| n.to_str()).is_some_and(|n| log_name(n) == Some(false));
    if !ok {
        return;
    }
    let remove = |p: &std::path::Path| {
        if std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file()) {
            let _ = std::fs::remove_file(p);
        }
    };
    remove(&found.path);
    if let Some(stem) = found.path.to_str().and_then(|s| s.strip_suffix(".csv")) {
        remove(std::path::Path::new(&format!("{stem}_summary.csv")));
    }
}

/// Logs older than this are swept whatever happened to them.
pub const SWEEP_AFTER_S: i64 = 7 * 86_400;

/// Removes every MangoHud-named file older than a week from the folders directly inside `root`.
pub fn sweep(root: &std::path::Path, now_s: i64) -> usize {
    let Ok(rd) = std::fs::read_dir(root) else { return 0 };
    let mut n = 0;
    for d in rd.flatten() {
        if !std::fs::symlink_metadata(d.path()).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let Ok(files) = std::fs::read_dir(d.path()) else { continue };
        for f in files.flatten() {
            let Some(name) = f.file_name().into_string().ok().filter(|n| log_name(n).is_some()) else { continue };
            let _ = name;
            let Some(m) = std::fs::symlink_metadata(f.path()).ok().filter(|m| m.is_file()) else { continue };
            if mtime_s(&m).is_some_and(|t| now_s - t > SWEEP_AFTER_S) && std::fs::remove_file(f.path()).is_ok() {
                n += 1;
            }
        }
    }
    n
}

/// For tests: the name MangoHud would give a log of `program` begun at `t`, read as UTC.
#[cfg(test)]
pub fn utc_log_name(program: &str, t: i64) -> String {
    let days = t.div_euclid(86_400);
    let rem = t.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{program}_{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}.csv", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
#[path = "frames_tests.rs"]
mod tests;
