//! The health report: a plain text summary built only from what Lunaris already holds (the
//! latest reading, the drive health list, a week of history, and the start-up and log notes
//! the window's pages left behind). It runs nothing, scans nothing and asks for no password.
//!
//! Preview then save: `preview` builds and scrubs the text and keeps it under a one-use token;
//! `save` takes only the token, opens the system's save dialog itself, and writes exactly the
//! kept text to the path the owner chose there (the window never sends a path or any text). Everything private goes through
//! `scrub` before the owner sees it.

mod files;
mod names;
mod private;
pub mod scrub;
mod spoken;
mod tidy;

use crate::actionlog::{self, ActionEntry};
use crate::advice::{BootFact, LogFact};
use crate::health::DriveHealth;
use crate::history::summary::WeekSummary;
use crate::history::{Metric, Point};
use crate::paths::Paths;
use crate::sample::Sample;
use crate::size::bytes as size;
use scrub::{scrub, ScrubCtx};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a preview stays good for saving.
pub const TOKEN_LIFE: Duration = Duration::from_secs(600);
/// The action-log entry's `action`.
pub const ACTION: &str = "report";
/// Said where the report would otherwise stay silent.
pub const NOT_MEASURED: &str = "not measured this session";
/// A report is a few kilobytes; one much bigger is a bug, never saved.
const MAX_BYTES: usize = 256 * 1024;

/// The week's highest readings (of each point's highest) per part.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Peaks {
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    pub drive: Option<f32>,
}

pub fn peaks(points: &[Point]) -> Peaks {
    let top = |m: Metric| points.iter().filter_map(|p| p.v[m.index()].map(|x| x.1)).filter(|v| v.is_finite()).reduce(f32::max);
    Peaks { cpu: top(Metric::CpuTemp), gpu: top(Metric::GpuTemp), drive: top(Metric::DriveTemp) }
}

/// Everything the report is made of; each part may be missing.
#[derive(Debug, Clone, Default)]
pub struct ReportInput {
    pub version: String,
    pub now_s: i64,
    pub sample: Option<Sample>,
    pub drives: Vec<DriveHealth>,
    pub peaks: Peaks,
    pub week: Option<WeekSummary>,
    /// The Startup page's measure, if the page was opened this session (and not long ago).
    pub boot: Option<BootFact>,
    /// The Logs page's day summary, if it was opened this session.
    pub log: Option<LogFact>,
    /// Recent crashes as (program, signal), if the Logs page was opened this session.
    pub crashes: Option<Vec<(String, String)>>,
    /// The waiting updates as last checked (None when the update tool is not available at all).
    pub updates: Option<crate::updates::View>,
}

// ---- the words ----

/// Civil date (UTC) from seconds since 1970 (the days-from-civil inverse).
pub fn date_text(t: i64) -> String {
    let z = t.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn kb_gb(kb: u64) -> String {
    format!("{:.1} GB", kb as f64 / 1_048_576.0)
}

fn deg(c: f32) -> String {
    format!("{c:.0} °C")
}

fn span(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, (secs % 86_400) / 3600, (secs % 3600) / 60);
    match (d, h) {
        (0, 0) => format!("{m} min"),
        (0, _) => format!("{h} h {m} min"),
        (_, 0) => format!("{d} d"),
        _ => format!("{d} d {h} h"),
    }
}

/// A name from outside (a drive, a service, a program, a package) as one plain line: control characters
/// (a line break in a file name, say) become spaces, so a name cannot add lines of its own to the report. Colours go.
fn flat(s: &str) -> String {
    scrub::one_line(s).0
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

const PART: [(Metric, &str); 3] = [(Metric::CpuTemp, "the processor"), (Metric::GpuTemp, "the graphics card"), (Metric::DriveTemp, "a drive")];

fn week_lines(w: &WeekSummary, out: &mut Vec<String>) {
    if !w.ready {
        out.push(format!("Not enough readings yet: about {} more hour{} needed.", w.ready_in_hours, if w.ready_in_hours == 1 { "" } else { "s" }));
        return;
    }
    if let Some(h) = &w.hottest {
        let name = PART.iter().find(|(m, _)| *m == h.metric).map_or("a part", |p| p.1);
        out.push(format!("Hottest moment: {} on {name}, on {}.", deg(h.value), date_text(h.at_s)));
    }
    if let Some(b) = &w.busiest_hour {
        out.push(format!("Busiest hour: the processor averaged {:.0}% load in the hour starting {} UTC.", b.load, hhmm(b.start_s, true)));
    }
    if let Some(p) = w.free_change_pct {
        let how = if p.abs() < 0.1 { "about the same".to_string() } else { format!("{} {}", w.free_change_bytes.map_or(format!("{:.1} points of the drive", p.abs()), |b| size(b.unsigned_abs())), if p > 0.0 { "more" } else { "less" }) };
        out.push(format!("Free space on the main drive: {how} than at the start of the week."));
    }
    out.push(format!("Alerts: {}{}.", w.alerts, if w.alerts_capped { " or more" } else { "" }));
    out.push(format!("The PC was on for about {:.0} hours.", w.hours_on));
}

fn hhmm(t: i64, with_date: bool) -> String {
    let s = t.rem_euclid(86_400);
    let clock = format!("{:02}:{:02}", s / 3600, (s % 3600) / 60);
    if with_date { format!("{} {clock}", date_text(t)) } else { clock }
}

/// How many waiting updates are listed by name; the rest are counted.
const UPDATES_LISTED: usize = 15;

fn updates_lines(u: Option<&crate::updates::View>, out: &mut Vec<String>) {
    let Some(v) = u else {
        out.push(format!("Updates: {NOT_MEASURED}."));
        return;
    };
    // Flatpak or community rows may have answered when the system check never did.
    let answered = v.checked_at.or(v.community_at).or_else(|| v.kinds.iter().find_map(|k| k.at));
    match (answered, &v.error) {
        (None, Some(why)) => out.push(format!("Updates could not be checked: {}.", flat(why))),
        (None, None) => out.push(format!("Updates: {NOT_MEASURED}.")),
        (Some(at), err) => {
            let n = v.updates.len() + v.shared_parts;
            use crate::updates::{Kind, State};
            let unchecked: Vec<&str> = v.kinds.iter().filter(|k| k.state != State::Fresh).map(|k| match k.kind {
                Kind::Repo => "system packages",
                Kind::Community => "community packages",
                Kind::Flatpak => "Flatpak apps",
            }).collect();
            out.push(match n {
                0 if unchecked.is_empty() && v.held.is_empty() => format!("No updates are waiting (checked {}).", date_text(at)),
                0 => format!("No updates were found in what was checked ({}).", date_text(at)),
                _ => format!("{} waiting (checked {}).", plural(n, "update", "updates"), date_text(at)),
            });
            if !unchecked.is_empty() {
                out.push(format!("Not checked: {}.", unchecked.join(", ")));
            }
            if !v.held.is_empty() {
                out.push(format!("Held back in pacman's settings, so not checked: {}.", flat(&v.held.join(", "))));
            }
            if v.shared_parts > 0 {
                out.push(format!("- Shared parts for apps: {}", v.shared_parts));
            }
            for x in v.updates.iter().take(UPDATES_LISTED) {
                out.push(match x.kind {
                    Kind::Flatpak => format!("- {} {} (Flatpak app)", flat(&x.name), flat(&x.new)).replace("  ", " "),
                    k => format!("- {} {} -> {}{}", flat(&x.name), flat(&x.old), flat(&x.new), if k == Kind::Community { " (community package)" } else { "" }),
                });
            }
            if v.updates.len() > UPDATES_LISTED {
                out.push(format!("- and {} more", v.updates.len() - UPDATES_LISTED));
            }
            match err {
                Some(why) if v.checked_at.is_some() => out.push(format!("The latest check did not work ({}), so this is the older list.", flat(why))),
                Some(why) => out.push(format!("System packages could not be checked: {}.", flat(why))),
                None => {}
            }
        }
    }
    out.push(match v.last_update_s {
        Some(t) => format!("Last system update: {} ({} days ago).", date_text(t), v.days_since.unwrap_or(0)),
        None => "Last system update: unknown.".to_string(),
    });
}

/// The report text, scrubbed. The scrubbing is the last step, over the whole text.
pub fn build(i: &ReportInput, ctx: &ScrubCtx) -> String {
    let mut o: Vec<String> = Vec::new();
    o.push("Lunaris health report".into());
    let up = i.sample.as_ref().map(|s| format!(" The PC had been on for {}.", span(s.uptime_secs))).unwrap_or_default();
    o.push(format!("Made with Lunaris {} on {} (UTC).{up}", i.version, date_text(i.now_s)));
    o.push("Left out on purpose: serial numbers, network addresses, the computer's name and your user name. Your home folder is written as ~.".into());

    o.push(String::new());
    o.push("COMPUTER".into());
    match &i.sample {
        None => o.push("No reading yet.".into()),
        Some(s) => {
            o.push(format!("Processor: {}", if s.cpu.model.trim().is_empty() { "not reported".to_string() } else { flat(s.cpu.model.trim()) }));
            if s.gpus.is_empty() {
                o.push("Graphics: none found".into());
            }
            for g in &s.gpus {
                let vram = g.vram_total_mb.map(|mb| format!(" ({:.1} GB video memory)", mb as f64 / 1024.0)).unwrap_or_default();
                o.push(format!("Graphics: {}{vram}{}", flat(&g.name), if g.asleep { ", asleep to save power" } else { "" }));
            }
            o.push(format!("Memory: {} in all, {} in use", kb_gb(s.mem.total_kb), kb_gb(s.mem.used_kb)));
            o.push(if s.mem.swap_total_kb == 0 { "Swap: none".into() } else { format!("Swap: {} of {} in use", kb_gb(s.mem.swap_used_kb), kb_gb(s.mem.swap_total_kb)) });
        }
    }

    o.push(String::new());
    o.push("DRIVES".into());
    if i.drives.is_empty() {
        o.push("Drive health was not read this session.".into());
    }
    for d in &i.drives {
        let mut bits = vec![d.verdict.words().to_string()];
        if let Some(w) = d.wear_pct {
            bits.push(format!("wear {w}%"));
        }
        if let Some(t) = d.temp_c {
            bits.push(format!("temperature {}", deg(t)));
        }
        let kind = if d.kind.is_empty() { String::new() } else { format!(" ({})", flat(&d.kind)) };
        o.push(format!("- {}{kind}: {}", if d.model.is_empty() { "A drive".to_string() } else { flat(&d.model) }, bits.join(", ")));
        if !d.reason.is_empty() {
            o.push(format!("  {}", flat(&d.reason)));
        }
        o.extend(d.files.iter().filter(|f| !f.line.is_empty()).map(|f| format!("  {}", f.plain_line())));
    }
    if let Some(s) = &i.sample {
        for d in s.drives.iter().filter(|d| d.mount == Path::new("/")) {
            o.push(format!("Main drive space: {} free of {}", size(d.avail_bytes), size(d.total_bytes)));
        }
    }

    o.push(String::new());
    o.push("TEMPERATURES".into());
    match &i.sample {
        None => o.push("No reading yet.".into()),
        Some(s) => {
            let mut now = Vec::new();
            if let Some(c) = s.cpu.temp_c {
                now.push(format!("processor {}", deg(c)));
            }
            for g in &s.gpus {
                if let Some(c) = g.temp_c {
                    now.push(format!("{} {}", flat(&g.name), deg(c)));
                }
            }
            for d in s.drives.iter().filter(|d| d.temp_c.is_some()) {
                now.push(format!("{} {}", flat(d.model.as_deref().unwrap_or("drive")), deg(d.temp_c.unwrap_or_default())));
            }
            o.push(if now.is_empty() { "Now: no temperatures are readable.".into() } else { format!("Now: {}", now.join("; ")) });
        }
    }
    let pk: Vec<String> = [("processor", i.peaks.cpu), ("graphics card", i.peaks.gpu), ("hottest drive", i.peaks.drive)].iter().filter_map(|(n, v)| v.map(|v| format!("{n} {}", deg(v)))).collect();
    o.push(if pk.is_empty() { "The week's peaks: no readings kept yet.".into() } else { format!("The week's peaks: {}", pk.join("; ")) });

    o.push(String::new());
    o.push("START-UP".into());
    o.push(match &i.boot {
        Some(b) => {
            let slow = b.slowest.as_ref().map(|(n, ms)| format!(" The slowest item was {}, about {:.0} seconds.", flat(n), *ms as f64 / 1000.0)).unwrap_or_default();
            format!("Start-up took about {:.0} seconds.{slow}", b.measured_ms as f64 / 1000.0)
        }
        None => format!("Start-up time: {NOT_MEASURED}."),
    });

    o.push(String::new());
    o.push("FAILED SERVICES AND CRASHES".into());
    match &i.log {
        Some(l) => {
            o.push(if l.failed.is_empty() { "Failed services today: none.".into() } else { format!("Failed services today: {}.", l.failed.iter().map(|f| flat(f)).collect::<Vec<_>>().join(", ")) });
            if let Some((src, n)) = &l.repeated {
                o.push(format!("Most repeated error today: from {}, {n} times.", flat(src)));
            }
        }
        None => o.push(format!("Failed services: {NOT_MEASURED}.")),
    }
    match &i.crashes {
        Some(c) if c.is_empty() => o.push("Recent crashes: none.".into()),
        Some(c) => {
            o.push(format!("Recent crashes: {}.", plural(c.len(), "program", "programs")));
            for (exe, sig) in c.iter().take(10) {
                // The signal comes first: the program path may be cut at the end of the line by the scrubber.
                o.push(format!("- {} in {}", flat(sig), flat(exe)));
            }
        }
        None => o.push(format!("Recent crashes: {NOT_MEASURED}.")),
    }

    o.push(String::new());
    o.push("WAITING UPDATES".into());
    updates_lines(i.updates.as_ref(), &mut o);

    o.push(String::new());
    o.push("THE WEEK".into());
    match &i.week {
        Some(w) => week_lines(w, &mut o),
        None => o.push("No history yet.".into()),
    }
    o.push(String::new());
    scrub(&o.join("\n"), ctx)
}

// ---- preview and save ----

struct Pending {
    token: String,
    text: String,
    at: Instant,
}

/// Holds the one report that was previewed, until it is saved, replaced or too old.
#[derive(Default)]
pub struct ReportStore {
    pending: Mutex<Option<Pending>>,
    dialog_open: AtomicBool,
}

const EXPIRED: &str = "That report has expired. Open the preview again.";

/// What the window shows in its preview.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Preview {
    pub token: String,
    pub text: String,
    pub suggested_name: String,
}

/// What a save did, in words the window can show (the folder written as `~`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Saved {
    /// False when the owner closed the save dialog: nothing was written and the preview stays good.
    pub saved: bool,
    pub path: String,
    pub bytes: usize,
    /// A plain extra line for the window (the dialog was cancelled, or the action log could not be written).
    pub note: Option<String>,
}

/// The system's "save as" dialog. The window never supplies a path: the backend asks the owner itself.
pub trait SaveDialog {
    /// Shows the dialog and waits for the answer. `None` when it was cancelled.
    fn choose(&self, suggested_name: &str) -> Option<PathBuf>;
}

fn token() -> Option<String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

pub fn suggested_name(now_s: i64) -> String {
    format!("lunaris-health-report-{}.txt", date_text(now_s))
}

impl ReportStore {
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Pending>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Keeps `text` under a fresh token (any earlier preview is dropped).
    pub fn keep(&self, text: String, now_s: i64) -> Result<Preview, String> {
        if text.len() > MAX_BYTES {
            return Err("The report came out far too large, so Lunaris did not offer it.".into());
        }
        let Some(t) = token() else { return Err("Lunaris could not make a safe request code, so it will not save anything.".into()) };
        *self.slot() = Some(Pending { token: t.clone(), text: text.clone(), at: Instant::now() });
        Ok(Preview { token: t, text, suggested_name: suggested_name(now_s) })
    }

    /// Checks the token without using it up, and keeps the text for the dialog's answer.
    fn peek(&self, tok: &str) -> Result<String, String> {
        match &*self.slot() {
            Some(p) if p.token == tok && p.at.elapsed() < TOKEN_LIFE => Ok(p.text.clone()),
            _ => Err(EXPIRED.into()),
        }
    }

    /// Takes the token (it is good once, even if the write then fails) and returns the kept text.
    fn take(&self, tok: &str) -> Result<String, String> {
        let p = self.slot().take();
        match p {
            Some(p) if p.token == tok && p.at.elapsed() < TOKEN_LIFE => Ok(p.text),
            _ => Err(EXPIRED.into()),
        }
    }

    /// Asks the owner where to save (through `dialog`), then writes the previewed text there. A cancelled
    /// dialog writes nothing and leaves the token usable; a chosen path uses the token up, even when the
    /// write then fails. One dialog at a time.
    pub fn save(&self, tok: &str, dialog: &dyn SaveDialog, paths: &Paths, ctx: &ScrubCtx, now_s: i64) -> Result<Saved, String> {
        self.peek(tok)?;
        if self.dialog_open.swap(true, Ordering::SeqCst) {
            return Err("The save window is already open.".into());
        }
        let chosen = {
            struct Open<'a>(&'a AtomicBool);
            impl Drop for Open<'_> {
                fn drop(&mut self) {
                    self.0.store(false, Ordering::SeqCst);
                }
            }
            let _open = Open(&self.dialog_open);
            dialog.choose(&suggested_name(now_s))
        };
        let Some(path) = chosen else {
            return Ok(Saved { saved: false, path: String::new(), bytes: 0, note: Some("Nothing was saved.".into()) });
        };
        let text = self.take(tok)?;
        let shown = scrub::scrub_keep_paths(&path.to_string_lossy(), ctx);
        let outcome = write_private(&path, &text);
        let entry = ActionEntry { time: now_s, action: ACTION.into(), target: shown.clone(), freed_bytes: 0, ok: outcome.is_ok(), message: match &outcome { Ok(()) => "Health report saved".into(), Err(e) => e.clone() } };
        let logged = actionlog::append(paths, &entry);
        outcome?;
        // The file is written; if only the log line failed, that is still a success, with a plain note.
        let note = logged.is_err().then(|| "Saved. (The action log could not be updated.)".to_string());
        Ok(Saved { saved: true, path: shown, bytes: text.len(), note })
    }
}

/// Why the report's text did not get into its file.
fn not_written(why: std::io::ErrorKind) -> String {
    match why {
        // On its own, so that "What changed" can tell it in full.
        std::io::ErrorKind::StorageFull => "There is no space left to save the report there.".into(),
        why => format!("The report could not be saved there: {why}"),
    }
}

/// Writes `text` to a new file (mode 0600) or over an existing regular file. Never follows a link in the
/// last part of the path, never writes through a folder, device or pipe, and decides only after opening,
/// so the file it checks is the file it writes.
pub fn write_private(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    if !path.is_absolute() || path.as_os_str().to_string_lossy().contains(['\0', '\n']) {
        return Err("Lunaris can only save to a full file path.".into());
    }
    if path.file_name().is_none() {
        return Err("Choose a file name to save to.".into());
    }
    let parent = path.parent().ok_or("Choose a file name to save to.")?;
    if !std::fs::metadata(parent).is_ok_and(|m| m.is_dir()) {
        return Err("That folder does not exist.".into());
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|e| match e.raw_os_error() {
            Some(libc::ELOOP) => "Lunaris will not save through a link. Choose a plain file.".to_string(),
            _ => format!("The report could not be saved there: {}", e.kind()),
        })?;
    let md = f.metadata().map_err(|_| "The report could not be saved there.".to_string())?;
    if !md.file_type().is_file() {
        return Err("That is not a plain file, so Lunaris did not write to it.".into());
    }
    // A file with more than one name may be someone else's: do not change it.
    if md.nlink() > 1 {
        return Err("That file has more than one name, so Lunaris did not write to it.".into());
    }
    f.set_len(0).map_err(|_| "The report could not be saved there.".to_string())?;
    f.write_all(text.as_bytes()).and_then(|()| f.sync_all()).map_err(|e| not_written(e.kind()))
}

#[cfg(test)]
mod tests;
