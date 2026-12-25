//! "Ready to play?": a look at what could get in a game's way, in plain words. `check` is a pure
//! function over a `Snapshot` and gives an ordered list of findings, each with a page that deals with
//! it; an empty list is "All clear". `collect` builds the snapshot from the sampler's latest reading
//! and a short look at the processes. Nothing here changes anything, and nothing here can raise a
//! notification, play a sound or show a window (a test reads this source to keep it that way).

use crate::procs::{self, By, Names};
use crate::sample::pressure::Level;
use crate::sample::Sample;
use crate::size::bytes as size;
use serde::Serialize;
use std::path::Path;

/// A program holding at least this much memory (2 GiB) is worth naming.
pub const MEM_BIG_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// A program using at least this share of the whole processor is worth naming.
pub const CPU_BUSY_PCT: f32 = 15.0;
/// A part already at this temperature before the game starts is in its "hot" band (the Overview's `hot` tone).
pub const HOT_C: f32 = 70.0;
/// At most this many programs are named per kind.
pub const LIST_MAX: usize = 3;

/// Program names that are a game's own machinery or Lunaris itself, not "something in the way".
const NOT_IN_THE_WAY: &[&str] = &["Lunaris", "Steam", "Steamwebhelper", "Reaper", "Pressure-vessel-wrap", "Srt-bwrap", "Proton", "Wineserver", "Gamescope", "Gamemoded"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    HomeScan,
    DriveScan,
    Duplicates,
    UpdateCheck,
    /// A drive conversion is copying, checking or copying back (not paused). `pct` is how far it is, when known.
    Conversion { step: ConvStep, pct: Option<u8> },
}

/// Which part of a drive conversion is using the drives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvStep {
    Copy,
    Check,
    CopyBack,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DriveSpace {
    pub used_pct: f64,
    pub free_bytes: u64,
    /// The owner's "worth a look" level for drive space (% full); None when that alert is off.
    pub limit_pct: Option<f64>,
}

/// Everything the check looks at.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// Programs by memory (bytes), biggest first.
    pub top_mem: Vec<(String, u64)>,
    /// Programs by share of the whole processor (%), busiest first.
    pub top_cpu: Vec<(String, f32)>,
    pub pressure: Option<Level>,
    pub jobs: Vec<Job>,
    /// Build-runner services that are using the processor: (service name, share of the processor in %).
    pub runners: Vec<(String, f32)>,
    pub main_drive: Option<DriveSpace>,
    /// The hottest part: (its name, °C).
    pub hottest: Option<(String, f32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub kind: &'static str,
    pub text: String,
    pub page: &'static str,
    pub page_arg: Option<String>,
    /// A button the dialog may offer next to the link (`"pause_conversion"`), which runs an action that already exists.
    pub action: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Ready {
    pub findings: Vec<Finding>,
    pub checked_at_s: i64,
}

fn f(kind: &'static str, text: String, page: &'static str) -> Finding {
    Finding { kind, text, page, page_arg: None, action: None }
}

/// The findings, in the order of how much they matter for a game: memory pressure, Lunaris's own heavy
/// jobs, other background work, a nearly full drive, heat, then the biggest programs by processor and memory.
pub fn check(s: &Snapshot) -> Vec<Finding> {
    let mut out = Vec::new();
    if s.pressure == Some(Level::Real) {
        out.push(f("pressure", "Memory is under real pressure: programs are stuck waiting for it. Closing something big first would help.".into(), "overview"));
    }
    for j in &s.jobs {
        if let Job::Conversion { step, pct } = j {
            let what = match step {
                ConvStep::Copy => "copying your files",
                ConvStep::Check => "checking its copy of your files",
                ConvStep::CopyBack => "copying your files back",
            };
            let how_far = pct.map(|p| format!(" ({p}% done)")).unwrap_or_default();
            let mut x = f("job_convert", format!("A drive conversion is {what}{how_far}, which reads and writes a lot on the drives. Games may load slower until it is paused or finished."), "tools");
            x.page_arg = Some("convert".into());
            x.action = Some("pause_conversion");
            out.push(x);
            continue;
        }
        let (kind, text, page) = match j {
            Job::HomeScan => ("job_scan", "Lunaris is scanning your home folder, which reads a lot from the drive until it finishes.", "storage"),
            Job::DriveScan => ("job_scan", "Lunaris is scanning the whole drive, which reads a lot from it until it finishes.", "storage"),
            Job::Duplicates => ("job_dupes", "Lunaris is checking a folder for duplicate files, which reads a lot from the drive until it finishes.", "storage"),
            Job::UpdateCheck => ("job_updates", "Lunaris is checking for updates right now. It is short and light.", "apps"),
            Job::Conversion { .. } => continue,
        };
        out.push(f(kind, text.into(), page));
    }
    for (name, pct) in &s.runners {
        out.push(f("runner", format!("The build runner {name} is busy, using {pct:.0}% of the processor."), "startup"));
    }
    if let Some(d) = &s.main_drive {
        if d.limit_pct.is_some_and(|l| d.used_pct > l) {
            out.push(f("drive_full", format!("The main drive is {:.0}% full, with {} free. Games need room for updates and saves.", d.used_pct, size(d.free_bytes)), "cleanup"));
        }
    }
    if let Some((part, t)) = &s.hottest {
        if *t >= HOT_C {
            out.push(f("hot", format!("The {part} is already at {t:.0} °C before you start.", ), "overview"));
        }
    }
    for (name, pct) in s.top_cpu.iter().filter(|(_, p)| *p >= CPU_BUSY_PCT).take(LIST_MAX) {
        out.push(f("busy_program", format!("{name} is using {pct:.0}% of the processor."), "overview"));
    }
    for (name, bytes) in s.top_mem.iter().filter(|(_, b)| *b >= MEM_BIG_BYTES).take(LIST_MAX) {
        out.push(f("big_program", format!("{name} is holding {} of memory.", size(*bytes)), "overview"));
    }
    out
}

/// The findings as short plain lines for a game's recap ("When you started: …").
pub fn lines(findings: &[Finding]) -> Vec<String> {
    findings.iter().map(|x| x.text.clone()).collect()
}

/// The build-runner service a process runs in, from its cgroup text: the `….service` unit whose name holds
/// "runner", without its instance (`example-runner@a1.service` gives `example-runner`).
pub fn runner_unit_in_cgroup(text: &str) -> Option<String> {
    text.lines().flat_map(|l| l.split('/')).filter_map(|seg| seg.strip_suffix(".service")).map(|stem| stem.split('@').next().unwrap_or(stem)).find(|stem| stem.to_lowercase().contains("runner")).map(String::from)
}

/// The hottest part in a sample, with a plain name.
pub fn hottest_of(s: &Sample) -> Option<(String, f32)> {
    let mut best: Option<(String, f32)> = None;
    let mut see = |name: String, t: Option<f32>| {
        if let Some(t) = t.filter(|t| t.is_finite()) {
            if best.as_ref().is_none_or(|b| t > b.1) {
                best = Some((name, t));
            }
        }
    };
    see("processor".into(), s.cpu.temp_c);
    for g in &s.gpus {
        see(if g.kind == crate::sample::gpu::GpuKind::Discrete { "graphics card".into() } else { "built-in graphics".into() }, g.temp_c);
    }
    for d in &s.drives {
        see("drive".into(), d.temp_c);
    }
    best
}

/// Looks at the processes twice, `between` apart (one call that waits), and returns the busiest and biggest
/// programs plus the build runners that are using the processor. Reads the owner's processes only.
#[derive(Debug, Default)]
pub struct Programs {
    pub mem: Vec<(String, u64)>,
    pub cpu: Vec<(String, f32)>,
    pub runners: Vec<(String, f32)>,
}

/// Why the look is made. A game that is just starting is not in its own way; any other one may be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Starting {
    /// The owner asks, before a game.
    No,
    /// A game just opened its window, which belongs to this process (when the desktop says so). What is found is written down.
    Game(Option<u32>),
}

pub fn programs(root: &Path, my_uid: u32, names: &Names, starting: Starting, wait: &dyn Fn()) -> Programs {
    let before = names.snapshot(root);
    wait();
    let now = names.snapshot(root);
    let this = match starting {
        Starting::Game(Some(pid)) => now.root_of(pid),
        _ => None,
    };
    // The game that is starting, and what it runs in or with, are not in its way. A window that names no process may be any game's.
    let starts = |p: &procs::ProgramUse| match (this, p.key.parse()) {
        (Some(g), Ok(key)) => now.runs_with(key, g),
        _ => starting != Starting::No && (p.game || p.carries.iter().any(|c| c.game)),
    };
    let usable = |p: &procs::ProgramUse| !p.critical && !starts(p) && !NOT_IN_THE_WAY.contains(&p.name.as_str());
    // What is written down holds no name of a file.
    let name = |p: &procs::ProgramUse| p.kept_name.clone().filter(|_| starting != Starting::No).unwrap_or_else(|| p.name.clone());
    let by_cpu = names.top(&before, &now, By::Cpu, my_uid, 25);
    let by_mem = names.top(&before, &now, By::Memory, my_uid, 25);
    let mut runners: Vec<(String, f32)> = Vec::new();
    // A runner that is told as one is not told a second time as a busy program.
    let mut told: Vec<(String, String)> = Vec::new();
    for p in by_cpu.iter().filter(|p| p.cpu_pct >= 1.0) {
        let unit = p.pids.first().and_then(|pid| std::fs::read_to_string(root.join(pid.to_string()).join("cgroup")).ok()).and_then(|t| runner_unit_in_cgroup(&t));
        if let Some(u) = unit {
            told.push((p.key.clone(), u.clone()));
            match runners.iter_mut().find(|r| r.0 == u) {
                Some(r) => r.1 += p.cpu_pct,
                None => runners.push((u, p.cpu_pct)),
            }
        }
    }
    runners.retain(|r| r.1 >= 5.0);
    let is_told = |p: &procs::ProgramUse| told.iter().any(|t| t.0 == p.key && runners.iter().any(|r| r.0 == t.1));
    Programs { mem: by_mem.iter().filter(|p| usable(p)).map(|p| (name(p), p.mem_bytes)).collect(), cpu: by_cpu.iter().filter(|p| usable(p) && !is_told(p)).map(|p| (name(p), p.cpu_pct)).collect(), runners }
}

/// What the caller already knows without reading anything.
pub struct Known<'a> {
    pub sample: Option<&'a Sample>,
    pub drive_limit_pct: Option<f64>,
    pub jobs: Vec<Job>,
    pub starting: Starting,
}

pub fn collect(known: &Known, proc_root: &Path, my_uid: u32, names: &Names, wait: &dyn Fn()) -> Snapshot {
    let Programs { mem: top_mem, cpu: top_cpu, runners } = programs(proc_root, my_uid, names, known.starting, wait);
    let main_drive = known.sample.and_then(|s| s.drives.iter().find(|d| d.mount == Path::new("/"))).and_then(|d| Some(DriveSpace { used_pct: d.used_pct()?, free_bytes: d.avail_bytes, limit_pct: known.drive_limit_pct }));
    Snapshot { top_mem, top_cpu, pressure: known.sample.map(|s| s.mem.pressure_level), jobs: known.jobs.clone(), runners, main_drive, hottest: known.sample.and_then(hottest_of) }
}

#[cfg(test)]
mod tests;
