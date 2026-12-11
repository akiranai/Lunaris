//! The alert rule engine: a pure state machine. It is fed readings with the
//! time they were taken and says which alerts have just fired. It reads no
//! clock and touches no files.

use crate::config::{AlertConfig, Threshold};
use crate::sample::Sample;
use serde::Serialize;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize)]
pub enum Kind {
    DiskFull,
    CpuHot,
    GpuHot,
    DriveHot,
    MemoryFull,
    Crash,
    /// A drive's health verdict got worse (raised by `health`, never by the engine).
    Health,
    /// A quiet "worth a look" after a package update (raised by the after-update check, never by the engine).
    AfterUpdate,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Debug, Serialize)]
pub enum Level {
    Notice,
    Alarm,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Metric {
    pub kind: Kind,
    pub subject: String,
    pub value: f64,
}

#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct AlertEvent {
    pub kind: Kind,
    pub level: Level,
    pub subject: String,
    pub value: f64,
    pub title: String,
    pub body: String,
}

#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct ActiveAlert {
    pub kind: Kind,
    pub level: Level,
    pub subject: String,
    pub value: f64,
}

fn percent(used: u64, total: u64) -> Option<f64> {
    (total > 0).then(|| used as f64 * 100.0 / total as f64)
}

/// The readings the engine watches, taken from one sample.
pub fn metrics(sample: &Sample) -> Vec<Metric> {
    let mut out = Vec::new();
    let mut push = |kind, subject: String, value: f64| out.push(Metric { kind, subject, value });
    for d in &sample.drives {
        let mount = d.mount.to_string_lossy().into_owned();
        if let Some(p) = percent(d.used_bytes, d.total_bytes) {
            push(Kind::DiskFull, mount, p);
        }
        if let Some(t) = d.temp_c {
            let subject = match &d.model {
                Some(m) => format!("{m} ({})", d.device),
                None => d.device.clone(),
            };
            push(Kind::DriveHot, subject, t as f64);
        }
    }
    if let Some(t) = sample.cpu.temp_c {
        push(Kind::CpuHot, "Processor".into(), t as f64);
    }
    let mut seen: Vec<&str> = Vec::new();
    for g in &sample.gpus {
        seen.push(&g.name);
        let n = seen.iter().filter(|x| **x == g.name).count();
        if let Some(t) = g.temp_c {
            let subject = if n == 1 { g.name.clone() } else { format!("{} #{n}", g.name) };
            push(Kind::GpuHot, subject, t as f64);
        }
    }
    if let Some(p) = percent(sample.mem.used_kb, sample.mem.total_kb) {
        push(Kind::MemoryFull, "Memory".into(), p);
    }
    out
}

fn threshold(kind: Kind, cfg: &AlertConfig) -> Option<&Threshold> {
    let t = match kind {
        Kind::DiskFull => &cfg.disk,
        Kind::CpuHot => &cfg.cpu_temp,
        Kind::GpuHot => &cfg.gpu_temp,
        Kind::DriveHot => &cfg.drive_temp,
        Kind::MemoryFull => &cfg.memory,
        Kind::Crash | Kind::Health | Kind::AfterUpdate => return None,
    };
    t.enabled.then_some(t)
}

/// How far below the notice level a reading must fall before it can fire again.
fn margin(kind: Kind) -> f64 {
    match kind {
        Kind::DiskFull | Kind::MemoryFull => 2.0,
        _ => 3.0,
    }
}

/// How a full-drive alert names the drive: "/" is the main drive, any other
/// mount is shown by its last folder name ("/mnt/games" -> "Drive 'games'").
pub fn disk_name(mount: &str) -> String {
    let trimmed = mount.trim_end_matches('/');
    if trimmed.is_empty() {
        return "Main drive".into();
    }
    match trimmed.rsplit('/').next().filter(|n| !n.is_empty()) {
        Some(last) => format!("Drive '{last}'"),
        None => "Main drive".into(),
    }
}

fn describe(kind: Kind, level: Level, subject: &str, value: f64) -> (String, String) {
    let v = value.round() as i64;
    let name = if kind == Kind::DiskFull { disk_name(subject) } else { subject.to_string() };
    let bad = level == Level::Alarm;
    match kind {
        Kind::DiskFull => (
            format!("{name} is {v}% full"),
            if bad { "There is almost no room left; free up some space soon." } else { "Space is getting short; consider clearing some files." }.into(),
        ),
        Kind::CpuHot => (
            format!("Processor is running hot — {v} °C"),
            if bad { "The processor is dangerously hot; close heavy programs and check the cooling." } else { "The processor is warmer than usual." }.into(),
        ),
        Kind::GpuHot => (
            format!("Graphics card is running hot — {v} °C"),
            if bad { "The graphics card is dangerously hot; stop heavy graphics work and check the cooling." } else { "The graphics card is warmer than usual." }.into(),
        ),
        Kind::DriveHot => (
            format!("{name} is running hot — {v} °C"),
            if bad { "This drive is dangerously hot; reduce disk activity and check the airflow." } else { "This drive is warmer than usual." }.into(),
        ),
        Kind::MemoryFull => (
            format!("Memory is nearly full — {v}%"),
            if bad { "Almost all memory is in use; close some programs to avoid slowdowns." } else { "Memory use is high; closing unused programs would help." }.into(),
        ),
        Kind::Crash => (format!("{subject} crashed"), "A program stopped unexpectedly.".into()),
        Kind::Health => (format!("{subject}: its health got worse"), "The Drives page has the numbers.".into()),
        Kind::AfterUpdate => (subject.to_string(), "It was not failing before the update. The Advice page has the details.".into()),
    }
}

/// A reading not seen for longer than this restarts its hold timers.
const SAMPLING_GAP_MS: i64 = 30_000;

struct Entry {
    kind: Kind,
    subject: String,
    value: f64,
    notice_since: Option<i64>,
    alarm_since: Option<i64>,
    /// Highest level announced since the reading last dropped back.
    fired: Option<Level>,
    /// Level the reading currently qualifies for (held long enough).
    reached: Option<Level>,
    last_seen: i64,
}

#[derive(Default)]
pub struct Engine {
    entries: Vec<Entry>,
}

impl Engine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn step(&mut self, now_ms: i64, m: &[Metric], cfg: &AlertConfig) -> Vec<AlertEvent> {
        // Forget disabled kinds and subjects that are no longer reported, silently.
        self.entries.retain(|e| threshold(e.kind, cfg).is_some() && m.iter().any(|x| x.kind == e.kind && x.subject == e.subject));

        let mut events = Vec::new();
        for x in m {
            let Some(t) = threshold(x.kind, cfg) else { continue };
            let idx = match self.entries.iter().position(|e| e.kind == x.kind && e.subject == x.subject) {
                Some(i) => i,
                None => {
                    self.entries.push(Entry { kind: x.kind, subject: x.subject.clone(), value: x.value, notice_since: None, alarm_since: None, fired: None, reached: None, last_seen: now_ms });
                    self.entries.len() - 1
                }
            };
            let e = &mut self.entries[idx];
            if now_ms - e.last_seen > SAMPLING_GAP_MS {
                // Sampling paused: the old timers prove nothing about the pause.
                e.notice_since = None;
                e.alarm_since = None;
            }
            e.last_seen = now_ms;
            e.value = x.value;
            e.notice_since = if x.value >= t.notice { e.notice_since.or(Some(now_ms)) } else { None };
            e.alarm_since = if x.value >= t.alarm { e.alarm_since.or(Some(now_ms)) } else { None };
            if x.value < t.notice - margin(x.kind) {
                e.fired = None;
            }
            let hold = (t.hold_secs as i64).saturating_mul(1000);
            let held = |since: Option<i64>| since.is_some_and(|s| now_ms - s >= hold);
            e.reached = if held(e.alarm_since) {
                Some(Level::Alarm)
            } else if held(e.notice_since) {
                Some(Level::Notice)
            } else {
                None
            };
            if e.reached > e.fired {
                let level = e.reached.unwrap_or(Level::Notice);
                e.fired = e.reached;
                let (title, body) = describe(x.kind, level, &x.subject, x.value);
                events.push(AlertEvent { kind: x.kind, level, subject: x.subject.clone(), value: x.value, title, body });
            }
        }
        events
    }

    /// Alerts whose condition currently holds, worst first.
    pub fn active(&self) -> Vec<ActiveAlert> {
        let mut v: Vec<ActiveAlert> = self
            .entries
            .iter()
            .filter_map(|e| e.reached.map(|level| ActiveAlert { kind: e.kind, level, subject: e.subject.clone(), value: e.value }))
            .collect();
        v.sort_by(|a, b| b.level.partial_cmp(&a.level).unwrap_or(std::cmp::Ordering::Equal));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::disks::Drive;
    use crate::sample::gpu::{Gpu, GpuKind};
    use crate::sample::{CpuView, LockedView, MemView, Rates, Rates2};

    fn cpu(v: f64) -> Metric {
        Metric { kind: Kind::CpuHot, subject: "Processor".into(), value: v }
    }
    fn disk(s: &str, v: f64) -> Metric {
        Metric { kind: Kind::DiskFull, subject: s.into(), value: v }
    }
    fn step(e: &mut Engine, secs: i64, m: &[Metric]) -> Vec<AlertEvent> {
        e.step(secs * 1000, m, &AlertConfig::default())
    }

    #[test]
    fn fires_notice_after_hold() {
        let mut e = Engine::new();
        assert!(step(&mut e, 0, &[cpu(86.0)]).is_empty());
        assert!(step(&mut e, 29, &[cpu(86.0)]).is_empty());
        let ev = step(&mut e, 30, &[cpu(86.0)]);
        assert_eq!(ev.len(), 1);
        assert_eq!((ev[0].kind, ev[0].level), (Kind::CpuHot, Level::Notice));
        assert_eq!(ev[0].title, "Processor is running hot — 86 °C");
        assert!(!ev[0].body.is_empty());
    }

    #[test]
    fn spike_shorter_than_hold_is_ignored() {
        let mut e = Engine::new();
        step(&mut e, 0, &[cpu(90.0)]);
        step(&mut e, 20, &[cpu(90.0)]);
        step(&mut e, 25, &[cpu(60.0)]);
        assert!(step(&mut e, 40, &[cpu(90.0)]).is_empty()); // hold restarts
        assert!(step(&mut e, 69, &[cpu(90.0)]).is_empty());
        assert_eq!(step(&mut e, 70, &[cpu(90.0)]).len(), 1);
    }

    #[test]
    fn fires_once_while_condition_persists() {
        let mut e = Engine::new();
        step(&mut e, 0, &[cpu(86.0)]);
        assert_eq!(step(&mut e, 30, &[cpu(86.0)]).len(), 1);
        for s in [31, 60, 600] {
            assert!(step(&mut e, s, &[cpu(86.0)]).is_empty());
        }
    }

    #[test]
    fn step_up_to_alarm_fires_once() {
        let mut e = Engine::new();
        step(&mut e, 0, &[cpu(86.0)]);
        assert_eq!(step(&mut e, 30, &[cpu(86.0)])[0].level, Level::Notice);
        assert!(step(&mut e, 40, &[cpu(96.0)]).is_empty()); // alarm not held yet
        let ev = step(&mut e, 70, &[cpu(96.0)]);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].level, Level::Alarm);
        assert!(step(&mut e, 100, &[cpu(96.0)]).is_empty());
        assert_eq!(e.active()[0].level, Level::Alarm);
    }

    #[test]
    fn rearm_needs_margin_below_notice() {
        let mut e = Engine::new();
        step(&mut e, 0, &[cpu(86.0)]);
        assert_eq!(step(&mut e, 30, &[cpu(86.0)]).len(), 1);
        step(&mut e, 40, &[cpu(84.0)]); // below notice but within margin
        step(&mut e, 50, &[cpu(86.0)]);
        assert!(step(&mut e, 90, &[cpu(86.0)]).is_empty());
        step(&mut e, 100, &[cpu(81.9)]); // below 85 - 3
        step(&mut e, 110, &[cpu(86.0)]);
        assert_eq!(step(&mut e, 140, &[cpu(86.0)]).len(), 1);
    }

    #[test]
    fn disk_fires_immediately() {
        let mut e = Engine::new();
        let ev = step(&mut e, 0, &[disk("/", 98.4)]);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].level, Level::Alarm);
        assert_eq!(ev[0].title, "Main drive is 98% full");
        let ev = step(&mut e, 1, &[disk("/", 98.4), disk("/data", 91.0)]);
        assert_eq!(ev[0].title, "Drive 'data' is 91% full");
    }

    #[test]
    fn disk_names_use_the_last_folder() {
        assert_eq!(disk_name("/"), "Main drive");
        assert_eq!(disk_name("/mnt/games"), "Drive 'games'");
        assert_eq!(disk_name("/run/media/me/My Disk/"), "Drive 'My Disk'");
        assert_eq!(disk_name(""), "Main drive");
    }

    #[test]
    fn two_drives_tracked_separately() {
        let mut e = Engine::new();
        assert_eq!(step(&mut e, 0, &[disk("/", 91.0), disk("/data", 50.0)]).len(), 1);
        let ev = step(&mut e, 1, &[disk("/", 91.0), disk("/data", 92.0)]);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].subject, "/data");
        assert_eq!(e.active().len(), 2);
    }

    #[test]
    fn disabled_kind_is_silent() {
        let mut e = Engine::new();
        let mut cfg = AlertConfig::default();
        assert_eq!(e.step(0, &[disk("/", 95.0)], &cfg).len(), 1);
        cfg.disk.enabled = false;
        assert!(e.step(1000, &[disk("/", 99.0)], &cfg).is_empty());
        assert!(e.active().is_empty());
        cfg.disk.enabled = true; // state was cleared, so it announces again
        assert_eq!(e.step(2000, &[disk("/", 99.0)], &cfg).len(), 1);
    }

    #[test]
    fn vanished_subject_cleared() {
        let mut e = Engine::new();
        assert_eq!(step(&mut e, 0, &[disk("/data", 95.0)]).len(), 1);
        assert!(step(&mut e, 1, &[]).is_empty());
        assert!(e.active().is_empty());
        assert_eq!(step(&mut e, 2, &[disk("/data", 95.0)]).len(), 1);
    }

    #[test]
    fn crash_metric_is_ignored() {
        let mut e = Engine::new();
        let m = Metric { kind: Kind::Crash, subject: "x".into(), value: 1.0 };
        assert!(step(&mut e, 0, &[m]).is_empty());
    }

    #[test]
    fn metrics_from_sample() {
        let drive = |mount: &str, used, temp: Option<f32>, model: Option<&str>| Drive {
            mount: mount.into(),
            device: "nvme0n1".into(),
            fs: "ext4".into(),
            total_bytes: 200,
            used_bytes: used,
            model: model.map(String::from),
            temp_c: temp,
            disk: None,
        };
        let gpu = |name: &str, t| Gpu { name: name.into(), kind: GpuKind::Discrete, load_pct: None, temp_c: t, watts: None, clock_mhz: None, vram_used_mb: None, vram_total_mb: None, volts: None, power_limit_w: None };
        let s = Sample {
            t_ms: 0,
            cpu: CpuView { load_pct: 0.0, per_thread: vec![], temp_c: Some(70.0), freq_mhz: None, watts: None, model: String::new() },
            gpus: vec![gpu("Card", Some(60.0)), gpu("NoSensor", None)],
            mem: MemView { total_kb: 1000, used_kb: 500, swap_total_kb: 0, swap_used_kb: 0, stick_temps_c: vec![], pressure: None, pressure_level: crate::sample::pressure::Level::None, swap_kind: crate::sample::swap::SwapKind::None },
            drives: vec![drive("/", 100, Some(40.0), Some("Fast SSD")), drive("/data", 50, None, None)],
            unmounted: vec![],
            io: Rates { read_bps: 0, write_bps: 0 },
            net: Rates2 { rx_bps: 0, tx_bps: 0 },
            batteries: vec![],
            locked: Vec::<LockedView>::new(),
            fans: vec![],
            volts: vec![],
            uptime_secs: 0,
        };
        let m = metrics(&s);
        let has = |k, sub: &str, v: f64| m.iter().any(|x| x.kind == k && x.subject == sub && (x.value - v).abs() < 1e-9);
        assert!(has(Kind::DiskFull, "/", 50.0) && has(Kind::DiskFull, "/data", 25.0));
        assert!(has(Kind::DriveHot, "Fast SSD (nvme0n1)", 40.0));
        assert!(has(Kind::CpuHot, "Processor", 70.0));
        assert!(has(Kind::GpuHot, "Card", 60.0));
        assert!(has(Kind::MemoryFull, "Memory", 50.0));
        assert_eq!(m.len(), 6);
    }

    fn sample_with(drives: Vec<Drive>, gpus: Vec<Gpu>) -> Sample {
        Sample {
            t_ms: 0,
            cpu: CpuView { load_pct: 0.0, per_thread: vec![], temp_c: None, freq_mhz: None, watts: None, model: String::new() },
            gpus,
            mem: MemView { total_kb: 0, used_kb: 0, swap_total_kb: 0, swap_used_kb: 0, stick_temps_c: vec![], pressure: None, pressure_level: crate::sample::pressure::Level::None, swap_kind: crate::sample::swap::SwapKind::None },
            drives,
            unmounted: vec![],
            io: Rates { read_bps: 0, write_bps: 0 },
            net: Rates2 { rx_bps: 0, tx_bps: 0 },
            batteries: vec![],
            locked: Vec::<LockedView>::new(),
            fans: vec![],
            volts: vec![],
            uptime_secs: 0,
        }
    }

    fn hot_drive(mount: &str, device: &str, t: f32) -> Drive {
        Drive { mount: mount.into(), device: device.into(), fs: "ext4".into(), total_bytes: 0, used_bytes: 0, model: Some("Same SSD".into()), temp_c: Some(t), disk: None }
    }

    fn gpu_at(t: f32) -> Gpu {
        Gpu { name: "Same Card".into(), kind: GpuKind::Discrete, load_pct: None, temp_c: Some(t), watts: None, clock_mhz: None, vram_used_mb: None, vram_total_mb: None, volts: None, power_limit_w: None }
    }

    #[test]
    fn two_identical_drives_tracked_separately() {
        let mut e = Engine::new();
        let s = sample_with(vec![hot_drive("/", "nvme0n1", 40.0), hot_drive("/data", "nvme1n1", 75.0)], vec![]);
        let m = metrics(&s);
        assert_ne!(m[0].subject, m[1].subject);
        assert!(step(&mut e, 0, &m).is_empty());
        let ev = step(&mut e, 30, &m);
        assert_eq!(ev.len(), 1);
        assert!(ev[0].subject.contains("nvme1n1"));
    }

    #[test]
    fn two_identical_gpus_tracked_separately() {
        let mut e = Engine::new();
        let s = sample_with(vec![], vec![gpu_at(50.0), gpu_at(85.0)]);
        let m = metrics(&s);
        assert_eq!((m[0].subject.as_str(), m[1].subject.as_str()), ("Same Card", "Same Card #2"));
        step(&mut e, 0, &m);
        let ev = step(&mut e, 30, &m);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].subject, "Same Card #2");
    }

    #[test]
    fn alarm_dip_below_alarm_and_back_does_not_refire() {
        let mut e = Engine::new();
        step(&mut e, 0, &[disk("/", 99.0)]);
        step(&mut e, 1, &[disk("/", 95.0)]);
        assert!(step(&mut e, 2, &[disk("/", 99.0)]).is_empty());
    }

    #[test]
    fn fires_after_hold_at_five_second_cadence() {
        let mut e = Engine::new();
        let mut fired = vec![];
        for i in 0..=7 {
            if !step(&mut e, i * 5, &[cpu(90.0)]).is_empty() {
                fired.push(i * 5);
            }
        }
        assert_eq!(fired, vec![30]);
    }

    #[test]
    fn jump_straight_to_alarm_fires_alarm_once() {
        let mut e = Engine::new();
        step(&mut e, 0, &[cpu(97.0)]);
        let ev = step(&mut e, 30, &[cpu(97.0)]);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].level, Level::Alarm);
        assert!(step(&mut e, 31, &[cpu(97.0)]).is_empty());
    }

    #[test]
    fn gap_in_samples_restarts_hold() {
        let mut e = Engine::new();
        step(&mut e, 0, &[cpu(90.0)]);
        assert!(step(&mut e, 120, &[cpu(90.0)]).is_empty());
        assert!(step(&mut e, 149, &[cpu(90.0)]).is_empty());
        assert_eq!(step(&mut e, 150, &[cpu(90.0)]).len(), 1);
    }
}
