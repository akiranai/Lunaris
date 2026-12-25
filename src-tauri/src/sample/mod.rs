//! Readers for the machine's own sensors. Every reader takes `root`, the path
//! that stands for `/`, so tests can point it at a fixture tree. A missing or
//! unreadable file is never an error: that reading is simply absent.

pub mod battery;
pub mod board;
pub mod cards;
pub mod cpu;
pub mod disks;
pub mod fanheat;
pub mod gpu;
pub mod hwmon;
pub mod mem;
pub mod pressure;
pub mod swap;
pub mod net;
pub mod ownbattery;

use std::fs;
use std::path::Path;

/// File contents with surrounding whitespace removed; `None` if unreadable.
pub(crate) fn read_trim(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

pub(crate) fn read_u64(path: &Path) -> Option<u64> {
    read_trim(path)?.parse().ok()
}

use disks::{Drive, Unmounted};
use gpu::{Gpu, GpuSource};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize)]
pub struct CpuView {
    pub load_pct: f32,
    pub per_thread: Vec<f32>,
    pub temp_c: Option<f32>,
    pub freq_mhz: Option<f32>,
    pub watts: Option<f32>,
    pub model: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemView {
    pub total_kb: u64,
    pub used_kb: u64,
    pub swap_total_kb: u64,
    pub swap_used_kb: u64,
    pub stick_temps_c: Vec<f32>,
    /// The kernel's memory-pressure figures; None when this kernel does not give them.
    pub pressure: Option<pressure::Pressure>,
    /// What the figures above mean (none / some / real), from `pressure::level`.
    pub pressure_level: pressure::Level,
    pub swap_kind: swap::SwapKind,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Rates {
    pub read_bps: u64,
    pub write_bps: u64,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Rates2 {
    pub rx_bps: u64,
    pub tx_bps: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct LockedView {
    pub id: String,
    pub reason: String,
    /// "Unlock more sensors" may change it: a driver that could help and was not tried in vain, or a line to copy.
    pub can_unlock: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Sample {
    pub t_ms: i64,
    pub cpu: CpuView,
    pub gpus: Vec<Gpu>,
    pub mem: MemView,
    pub drives: Vec<Drive>,
    pub unmounted: Vec<Unmounted>,
    pub io: Rates,
    pub net: Rates2,
    pub batteries: Vec<battery::Battery>,
    pub locked: Vec<LockedView>,
    /// Fans that are turning (or read 0 now and were turning earlier), and voltages the board names; empty until the
    /// board's driver is loaded.
    pub fans: Vec<hwmon::Fan>,
    pub volts: Vec<hwmon::Volt>,
    pub uptime_secs: u64,
}

/// Counters seen at the previous sample, to turn totals into rates.
struct Previous {
    t_ms: i64,
    cpu: cpu::CpuTimes,
    io: disks::IoCounters,
    net: net::NetReading,
    energy_uj: Option<u64>,
}

/// Asked of a fan that reads 0 and has not turned since the start (its id, its name, the time in ms).
type Expected = Box<dyn Fn(&str, &str, i64) -> bool + Send>;

pub struct Collector {
    root: PathBuf,
    gpus: Vec<Box<dyn GpuSource>>,
    /// What UPower and HeadsetControl last said about connected devices (memory only; asked elsewhere).
    devices: Option<Arc<crate::devbat::Devices>>,
    /// Where the parts' own heat limits are kept.
    heat: Option<Arc<crate::heat::Book>>,
    /// The sensor drivers that were tried on this PC and showed nothing.
    tried: Box<dyn Fn() -> Vec<String> + Send>,
    expected: Expected,
    prev: Option<Previous>,
    /// The fastest each fan (by its id) has been seen since Lunaris started (for the Overview's fan bars).
    fan_max: std::collections::BTreeMap<String, u32>,
    /// The fans of the last sample: a graphics card that is left alone keeps its own.
    fans: Vec<hwmon::CardFan>,
    own_battery: ownbattery::Meter,
}

fn real_statvfs(path: &Path) -> Option<disks::Space> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid NUL-terminated path and `st` is a properly sized, writable statvfs.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let unit = st.f_frsize as u64;
    // `f_bavail`, not `f_bfree`: what the owner can use, as `df` shows it.
    Some(disks::Space { total: st.f_blocks as u64 * unit, used: (st.f_blocks as u64).saturating_sub(st.f_bfree as u64) * unit, avail: st.f_bavail as u64 * unit })
}

/// The processor package's energy counter and the value at which it wraps.
fn read_energy(root: &Path) -> Option<(u64, u64)> {
    let mut zones: Vec<PathBuf> = fs::read_dir(root.join("sys/class/powercap")).ok()?.flatten().map(|e| e.path()).collect();
    zones.sort();
    let readable = |z: &PathBuf| read_u64(&z.join("energy_uj"));
    let zone = zones
        .iter()
        .find(|z| read_trim(&z.join("name")).is_some_and(|n| n.starts_with("package")) && readable(z).is_some())
        .or_else(|| zones.iter().find(|z| readable(z).is_some()))?;
    Some((readable(zone)?, read_u64(&zone.join("max_energy_range_uj")).unwrap_or(u64::MAX)))
}

fn per_second(delta: u64, dt_ms: i64) -> u64 {
    if dt_ms <= 0 {
        0
    } else {
        (delta as u128 * 1000 / dt_ms as u128) as u64
    }
}

/// The clock on the wall (ms) and the time since the PC started (s), of the same moment: a PC that goes to sleep between
/// the two would look like one whose clock was set back (see `told::Clock`).
fn same_moment(mut up: impl FnMut() -> u64, mut wall: impl FnMut() -> i64) -> (i64, u64) {
    let mut before = up();
    for _ in 0..5 {
        let now = wall();
        let after = up();
        if after.saturating_sub(before) <= 1 {
            return (now, after);
        }
        before = after;
    }
    // It never came to rest: better nothing about the start than something wrong.
    (wall(), 0)
}

fn uptime(root: &Path) -> u64 {
    read_trim(&root.join("proc/uptime")).and_then(|u| u.split_whitespace().next()?.split('.').next()?.parse().ok()).unwrap_or(0)
}

impl Collector {
    /// Everything as it is now.
    pub fn collect_now(&mut self, wall: impl FnMut() -> i64) -> Sample {
        let (now_ms, uptime_secs) = same_moment(|| uptime(&self.root), wall);
        Sample { uptime_secs, ..self.collect(now_ms) }
    }

    pub fn new(root: PathBuf, gpus: Vec<Box<dyn GpuSource>>) -> Self {
        Self { root, gpus, devices: None, heat: None, tried: Box::new(Vec::new), expected: Box::new(|_, _, _| false), prev: None, fan_max: Default::default(), fans: Vec::new(), own_battery: Default::default() }
    }

    pub fn with_devices(mut self, devices: Arc<crate::devbat::Devices>) -> Self {
        self.devices = Some(devices);
        self
    }

    pub fn with_heat(mut self, heat: Arc<crate::heat::Book>) -> Self {
        self.heat = Some(heat);
        self
    }

    pub fn with_tried(mut self, tried: Box<dyn Fn() -> Vec<String> + Send>) -> Self {
        self.tried = tried;
        self
    }

    /// Which fans that have not turned since the start belong in the readings all the same (see `FanWatch::expects`).
    pub fn with_expected_fans(mut self, expected: Expected) -> Self {
        self.expected = expected;
        self
    }

    /// The real machine. `cards` says which graphics cards may be asked, here and in "Busy now".
    pub fn system(cards: Arc<cards::Cards>) -> Self {
        let root = PathBuf::from("/");
        Self::new(root.clone(), vec![Box::new(gpu::SystemCards::new(root, cards))])
    }

    pub fn collect(&mut self, now_ms: i64) -> Sample {
        let root = self.root.as_path();
        let times = cpu::read_cpu_times(root);
        let io_now = disks::read_io(root);
        let net_now = net::read_net(root);
        let energy = read_energy(root);

        let (mut load, mut per_thread, mut watts) = (0.0, vec![0.0; times.thread_count()], None);
        let (mut io, mut net) = (Rates { read_bps: 0, write_bps: 0 }, Rates2 { rx_bps: 0, tx_bps: 0 });
        if let Some(p) = &self.prev {
            let dt = now_ms - p.t_ms;
            (load, per_thread) = cpu::load_pct(&p.cpu, &times);
            io = Rates { read_bps: per_second(io_now.read_bytes.saturating_sub(p.io.read_bytes), dt), write_bps: per_second(io_now.write_bytes.saturating_sub(p.io.write_bytes), dt) };
            let moved = net_now.moved_since(&p.net);
            net = Rates2 { rx_bps: per_second(moved.rx, dt), tx_bps: per_second(moved.tx, dt) };
            if let (Some(before), Some((now, max)), true) = (p.energy_uj, energy, dt > 0) {
                let used = if now >= before { now - before } else { max.saturating_sub(before).saturating_add(now) };
                watts = Some((used as f64 / 1e6 / (dt as f64 / 1000.0)) as f32);
            }
        }

        let mut gpus: Vec<Gpu> = self.gpus.iter_mut().flat_map(|s| s.read_at(now_ms)).collect();
        gpus.sort_by_key(|g| g.kind); // stable: discrete first, order kept within a kind

        let m = mem::read_mem(root);
        let pr = pressure::read(root);
        let touch = |card: &str| self.gpus.iter().map(|s| s.touch(card)).find(|t| *t != cards::Touch::Ask).unwrap_or(cards::Touch::Ask);
        self.fans = hwmon::fans_with(root, &touch, &self.fans);
        let mut batteries = self.devices.as_ref().map_or_else(|| battery::batteries(root), |d| d.merged(now_ms.div_euclid(1000)));
        self.own_battery.fill(root, now_ms, &mut batteries);
        let (mut fans, volts) = (self.fans.iter().map(|(_, f)| f.clone()).collect::<Vec<_>>(), hwmon::volts(root));
        let locked = locked_from(root, &fans, volts.is_empty(), &self.tried);
        // A 0 from a fan that was never seen turning is an empty header, as a rule. Not from one that turned every day before.
        fans.retain(|f| f.rpm > 0 || self.fan_max.contains_key(&f.id) || !f.graphics && (self.expected)(&f.id, &f.label, now_ms));
        for f in &mut fans {
            let top = self.fan_max.entry(f.id.clone()).or_insert(0);
            *top = (*top).max(f.rpm);
            f.max_rpm = *top;
        }
        let mut sample = Sample {
            t_ms: now_ms,
            cpu: CpuView { load_pct: load, per_thread, temp_c: hwmon::cpu_temp_c(root), freq_mhz: cpu::cpu_freq_mhz(root), watts, model: cpu::cpu_model(root) },
            gpus,
            mem: MemView { total_kb: m.total_kb, used_kb: m.used_kb, swap_total_kb: m.swap_total_kb, swap_used_kb: m.swap_used_kb, stick_temps_c: hwmon::ram_temps_c(root), pressure: pr, pressure_level: pressure::level(pr.as_ref()), swap_kind: swap::kind_at(root) },
            drives: disks::mounted_drives(root, &real_statvfs),
            unmounted: disks::unmounted_disks(root),
            io,
            net,
            batteries,
            locked,
            fans,
            volts,
            uptime_secs: uptime(root),
        };
        // Which temperature each fan sits next to: a guess from its name, worded as such in the window.
        let temps = fanheat::temps_of(&sample);
        for f in &mut sample.fans {
            f.follows = fanheat::pair(&f.label, &temps);
        }
        if let Some(book) = &self.heat {
            book.learn(&sample, |name| self.gpus.iter().map(|s| s.heat(name)).find(|h| *h != Default::default()).unwrap_or_default(), |disk| disks::disk_limit(root, disk));
        }
        self.prev = Some(Previous { t_ms: now_ms, cpu: times, io: io_now, net: net_now, energy_uj: energy.map(|e| e.0) });
        sample
    }
}

/// The energy counter that the line in "Unlock more sensors" is about.
const ENERGY: &str = "sys/class/powercap/intel-rapl:0/energy_uj";

/// True when some powercap zone has an `energy_uj` this user may read.
fn energy_counter_readable(root: &Path) -> bool {
    let Ok(rd) = fs::read_dir(root.join("sys/class/powercap")) else { return false };
    rd.flatten().any(|e| fs::read_to_string(e.path().join("energy_uj")).is_ok())
}

/// Readings that are missing here and why: "cpu_watts", "fans" and "board_volts".
pub fn locked(root: &Path, tried: &dyn Fn() -> Vec<String>) -> Vec<LockedView> {
    locked_from(root, &hwmon::all_fans(root), hwmon::volts(root).is_empty(), tried)
}

/// Same, from the fan and voltage lists the caller already read (the sampler scans hwmon once per sample).
/// `fans`: also the ones that stand still.
fn locked_from(root: &Path, fans: &[hwmon::Fan], no_volts: bool, tried: &dyn Fn() -> Vec<String>) -> Vec<LockedView> {
    let mut out = Vec::new();
    let mut add = |id: &str, can_unlock: bool, reason: &str| out.push(LockedView { id: id.into(), reason: reason.into(), can_unlock });
    if !energy_counter_readable(root) {
        match root.join(ENERGY).exists() {
            true => add("cpu_watts", true, "Processor power use can only be read by an administrator on this computer."),
            false => add("cpu_watts", false, "This computer does not report the processor's power use."),
        }
    }
    // A graphics card's fan is not the board's: its driver has nothing to do with it.
    let no_board_fans = fans.iter().all(|f| f.graphics);
    let drivers = if no_board_fans || no_volts { board::could_help(root) } else { vec![] };
    let drivers = if drivers.is_empty() { drivers } else { board::not_in(drivers, &tried()) };
    if no_board_fans && !drivers.is_empty() {
        add("fans", true, "The board's fan speeds need a sensor driver that is not loaded.");
    } else if fans.is_empty() {
        add("fans", false, "This computer does not report fan speeds.");
    }
    if no_volts {
        match drivers.contains(&crate::elevate::BoardDriver::Nct6683) {
            true => add("board_volts", true, "The board's voltages need a sensor driver that is not loaded."),
            false => add("board_volts", false, "This computer does not name motherboard voltages."),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn ids(l: &[LockedView]) -> Vec<(&str, bool)> {
        l.iter().map(|l| (l.id.as_str(), l.can_unlock)).collect()
    }
    fn untried() -> Vec<String> {
        vec![]
    }

    #[test]
    fn minimal_root_gives_none_and_nothing_can_be_unlocked() {
        let root = fixture("sysroot-minimal");
        let l = locked(&root, &untried);
        assert_eq!(ids(&l), [("cpu_watts", false), ("fans", false), ("board_volts", false)]);
        assert_eq!(l[0].reason, "This computer does not report the processor's power use.");
        assert_eq!(l[1].reason, "This computer does not report fan speeds.");
        assert_eq!(hwmon::cpu_temp_c(&root), None);
        assert!(hwmon::ram_temps_c(&root).is_empty());
        assert_eq!(cpu::cpu_freq_mhz(&root), None);
        assert!(battery::batteries(&root).is_empty());
    }

    #[test]
    fn a_desktop_board_without_its_driver_can_be_unlocked_until_that_was_tried_in_vain() {
        let t = temp_copy("sysroot-desktop");
        put_board(t.path(), "3", "ASRock");
        assert_eq!(ids(&locked(t.path(), &untried)), [("cpu_watts", false), ("fans", true), ("board_volts", true)]);
        // The driver that names voltages was tried: the other one may still show fans.
        assert_eq!(ids(&locked(t.path(), &|| vec!["nct6683".into()]))[1..], [("fans", true), ("board_volts", false)]);
        assert_eq!(ids(&locked(t.path(), &|| vec!["nct6683".into(), "nct6775".into()]))[1..], [("fans", false), ("board_volts", false)]);
        // The driver for this maker names no voltages, so they are not promised.
        put_board(t.path(), "3", "ASUSTeK COMPUTER INC.");
        assert_eq!(ids(&locked(t.path(), &untried))[1..], [("fans", true), ("board_volts", false)]);
        // A laptop: nothing to offer.
        put_board(t.path(), "10", "ASUSTeK COMPUTER INC.");
        assert_eq!(ids(&locked(t.path(), &untried))[1..], [("fans", false), ("board_volts", false)]);
    }

    #[test]
    fn a_fan_that_stands_still_is_reported_and_a_graphics_cards_fan_is_not_the_boards() {
        let t = temp_copy("sysroot-desktop");
        put_board(t.path(), "3", "ASUSTeK COMPUTER INC.");
        put(t.path(), "sys/class/hwmon/hwmon9/fan1_input", "0\n"); // the graphics chip
        assert!(ids(&locked(t.path(), &untried)).contains(&("fans", true)));
        put_board(t.path(), "10", "Example Laptops");
        assert!(!ids(&locked(t.path(), &untried)).iter().any(|(id, _)| *id == "fans"), "one is reported, so it is not said that none is");
        put_board(t.path(), "3", "ASUSTeK COMPUTER INC.");
        put(t.path(), "sys/class/hwmon/hwmon5/fan1_input", "0\n");
        assert!(!ids(&locked(t.path(), &untried)).iter().any(|(id, _)| *id == "fans"), "it stands still, which is a reading");
    }

    #[test]
    fn readable_sensors_unlock_their_readings() {
        let t = temp_copy("sysroot-desktop");
        let has = |id: &str| locked(t.path(), &untried).iter().any(|l| l.id == id);
        put(t.path(), "sys/class/powercap/intel-rapl:0/energy_uj", "12345\n");
        assert!(!has("cpu_watts"));
        put(t.path(), "sys/class/hwmon/hwmon5/fan1_input", "900\n");
        assert!(!has("fans"));
        put(t.path(), "sys/class/hwmon/hwmon5/in0_input", "1200\n");
        assert!(has("board_volts"), "an unnamed voltage is not shown, so it does not unlock");
        put(t.path(), "sys/class/hwmon/hwmon9/in0_input", "1200\n"); // the graphics chip
        put(t.path(), "sys/class/hwmon/hwmon9/in0_label", "vddgfx\n");
        assert!(has("board_volts"), "a graphics chip's voltage is not the board's");
        put(t.path(), "sys/class/hwmon/hwmon5/in0_label", "Vcore\n");
        assert!(locked(t.path(), &untried).is_empty());
    }


    // ---- collector ----

    use super::gpu::{Gpu, GpuKind, GpuSource};

    fn card(name: &str, kind: GpuKind) -> Gpu {
        Gpu { name: name.into(), kind, load_pct: Some(1.0), temp_c: None, watts: None, clock_mhz: None, vram_used_mb: None, vram_total_mb: None, volts: None, power_limit_w: None, asleep: false, missing: None }
    }

    struct Scripted(Vec<Vec<Gpu>>);
    impl GpuSource for Scripted {
        fn read(&mut self) -> Vec<Gpu> {
            if self.0.len() > 1 { self.0.remove(0) } else { self.0.first().cloned().unwrap_or_default() }
        }
    }

    #[test]
    fn the_sample_carries_the_pressure_figures_the_level_and_the_swap_kind() {
        let t = temp_copy("sysroot-desktop");
        let s = Collector::new(t.path().to_path_buf(), vec![]).collect(10_000);
        assert_eq!(s.mem.pressure.map(|p| p.some_avg60), Some(0.12));
        assert_eq!(s.mem.pressure_level, pressure::Level::None);
        assert_eq!(s.mem.swap_kind, swap::SwapKind::Zram);
        // A kernel without the file: no figure, level none.
        std::fs::remove_file(t.path().join("proc/pressure/memory")).unwrap();
        let s = Collector::new(t.path().to_path_buf(), vec![]).collect(10_000);
        assert!(s.mem.pressure.is_none() && s.mem.pressure_level == pressure::Level::None);
    }

    #[test]
    fn a_sleep_in_the_middle_of_a_reading_is_not_a_clock_that_was_set_back() {
        use std::cell::Cell;
        // Eight hours of sleep before the clock is read, after it, and not at all.
        for asleep_at in [1, 2, 9] {
            let (t, step) = (Cell::new(1000i64), Cell::new(0));
            let pass = || {
                step.set(step.get() + 1);
                t.set(t.get() + if step.get() == asleep_at { 28_800 } else { 0 });
                t.get()
            };
            let (wall_ms, up) = same_moment(|| pass() as u64, || pass() * 1000 + 500);
            assert_eq!(wall_ms / 1000, up as i64, "asleep at step {asleep_at}");
        }
        // One that never comes to rest says nothing about the start, and hangs nothing.
        let n = Cell::new(0);
        assert_eq!(same_moment(|| { n.set(n.get() + 100); n.get() }, || 7), (7, 0));
        let t = temp_copy("sysroot-amd");
        let s = Collector::new(t.path().to_path_buf(), vec![]).collect_now(|| 10_000);
        assert_eq!((s.t_ms, s.uptime_secs), (10_000, 1000));
    }

    #[test]
    fn collector_first_sample_has_zero_rates_then_real_rates() {
        let t = temp_copy("sysroot-amd");
        put(t.path(), "sys/block/sda/size", "1000\n");
        put(t.path(), "proc/diskstats", "8 0 sda 1 0 100 0 1 0 200 0 0 0 0\n");
        let mut c = Collector::new(t.path().to_path_buf(), vec![]);
        let a = c.collect(10_000);
        assert_eq!((a.io.read_bps, a.io.write_bps, a.net.rx_bps, a.net.tx_bps), (0, 0, 0, 0));
        assert_eq!((a.cpu.load_pct, a.cpu.per_thread.clone()), (0.0, vec![0.0, 0.0]));
        assert_eq!((a.uptime_secs, a.mem.total_kb, a.mem.used_kb), (1000, 1000, 600));
        put(t.path(), "proc/diskstats", "8 0 sda 1 0 1100 0 1 0 2200 0 0 0 0\n"); // +1000 and +2000 sectors
        put(t.path(), "proc/net/dev", "Inter-|\n face |\n eth0: 3000 1 0 0 0 0 0 0 9000 1 0 0 0 0 0 0\n");
        put(t.path(), "proc/stat", "cpu  200 0 200 1000 0 0 0 0 0 0\ncpu0 100 0 100 500 0 0 0 0 0 0\ncpu1 100 0 100 500 0 0 0 0 0 0\n");
        let b = c.collect(12_000); // two seconds later
        assert_eq!((b.io.read_bps, b.io.write_bps), (256_000, 512_000));
        assert_eq!((b.net.rx_bps, b.net.tx_bps), (1000, 2000));
        assert!((b.cpu.load_pct - 50.0).abs() < 0.01, "{}", b.cpu.load_pct);
        assert_eq!(b.t_ms, 12_000);
    }

    #[test]
    fn fans_carry_their_fastest_speed_so_far_and_the_temperature_they_sit_next_to() {
        let t = temp_copy("sysroot-board");
        let mut c = Collector::new(t.path().to_path_buf(), vec![]);
        let a = c.collect(1000);
        let cpu_fan = a.fans.iter().find(|f| f.label == "CPU Fan").unwrap();
        assert_eq!((cpu_fan.rpm, cpu_fan.max_rpm), (1204, 1204));
        // The label says "CPU": it goes with the processor, if the processor has a temperature here.
        assert_eq!(cpu_fan.follows.as_ref().map(|f| f.kind), a.cpu.temp_c.map(|_| "processor"));
        put(t.path(), "sys/class/hwmon/hwmon3/fan1_input", "800\n");
        let b = c.collect(2000);
        let f = b.fans.iter().find(|f| f.label == "CPU Fan").unwrap();
        assert_eq!((f.rpm, f.max_rpm), (800, 1204), "the highest seen is kept");
        // It stops: it stays in the list with 0. The empty headers never were in it.
        put(t.path(), "sys/class/hwmon/hwmon3/fan1_input", "0\n");
        let c = c.collect(3000);
        assert_eq!(c.fans.iter().map(|f| f.rpm).collect::<Vec<_>>(), [0, 812, 640, 905]);
    }

    #[test]
    fn a_fan_that_stood_still_from_the_start_is_there_only_when_it_is_expected() {
        let t = temp_copy("sysroot-board");
        let zeros = |c: Collector| {
            let mut c = c;
            c.collect(0);
            c.collect(1000).fans.iter().filter(|f| f.rpm == 0).map(|f| (f.id.clone(), f.max_rpm)).collect::<Vec<_>>()
        };
        assert!(zeros(Collector::new(t.path().into(), vec![])).is_empty());
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = asked.clone();
        let c = Collector::new(t.path().into(), vec![]).with_expected_fans(Box::new(move |id, label, t_ms| {
            seen.lock().unwrap().push((id.to_string(), label.to_string(), t_ms));
            id.ends_with("/fan4")
        }));
        let got = zeros(c);
        assert!(got.len() == 1 && got[0].0.ends_with("/fan4") && got[0].1 == 0, "{got:?}");
        // Asked at each reading of the empty header, once of the one that is there from then on, never of a graphics card's fan.
        let asked = asked.lock().unwrap();
        let of = |n: &str| asked.iter().filter(|(id, _, _)| id.ends_with(n)).map(|a| a.2).collect::<Vec<_>>();
        assert_eq!((of("/fan3"), of("/fan4"), of("/fan1")), (vec![0, 1000], vec![0], vec![]));
    }

    #[test]
    fn two_chips_with_a_fan_1_each_keep_their_own_fastest_speed() {
        let t = temp_copy("sysroot-board");
        put(t.path(), "sys/class/hwmon/hwmon20/name", "examplehub\n");
        put(t.path(), "sys/class/hwmon/hwmon20/fan2_input", "2900\n");
        let s = Collector::new(t.path().to_path_buf(), vec![]).collect(1000);
        let twos: Vec<u32> = s.fans.iter().filter(|f| f.label == "Fan 2").map(|f| f.max_rpm).collect();
        assert_eq!(twos, [812, 2900]);
    }

    #[test]
    fn counters_going_backwards_give_zero_not_a_wrap() {
        let t = temp_copy("sysroot-amd");
        let mut c = Collector::new(t.path().to_path_buf(), vec![]);
        c.collect(0);
        put(t.path(), "proc/net/dev", "Inter-|\n face |\n eth0: 10 1 0 0 0 0 0 0 10 1 0 0 0 0 0 0\n");
        let s = c.collect(1000);
        assert_eq!((s.net.rx_bps, s.net.tx_bps), (0, 0));
    }

    #[test]
    fn gpu_source_that_starts_failing_drops_out_and_sample_continues() {
        let t = temp_copy("sysroot-amd");
        let src = Scripted(vec![vec![card("A", GpuKind::Discrete)], vec![]]);
        let mut c = Collector::new(t.path().to_path_buf(), vec![Box::new(src)]);
        assert_eq!(c.collect(0).gpus.len(), 1);
        let s = c.collect(1000);
        assert!(s.gpus.is_empty());
        assert_eq!(s.mem.total_kb, 1000);
    }

    #[test]
    fn discrete_listed_before_integrated() {
        let t = temp_copy("sysroot-amd");
        let a = Scripted(vec![vec![card("igpu", GpuKind::Integrated)]]);
        let b = Scripted(vec![vec![card("dgpu", GpuKind::Discrete)]]);
        let mut c = Collector::new(t.path().to_path_buf(), vec![Box::new(a), Box::new(b)]);
        let names: Vec<_> = c.collect(0).gpus.into_iter().map(|g| g.name).collect();
        assert_eq!(names, ["dgpu", "igpu"]);
    }

    #[test]
    fn cpu_watts_come_from_the_energy_counter_with_wraparound() {
        let t = temp_copy("sysroot-amd");
        let z = "sys/class/powercap/intel-rapl:0";
        put(t.path(), &format!("{z}/name"), "package-0\n");
        put(t.path(), &format!("{z}/max_energy_range_uj"), "1000000\n");
        put(t.path(), &format!("{z}/energy_uj"), "900000\n");
        let mut c = Collector::new(t.path().to_path_buf(), vec![]);
        let a = c.collect(0);
        assert_eq!(a.cpu.watts, None);
        assert!(!a.locked.iter().any(|l| l.id == "cpu_watts"));
        put(t.path(), &format!("{z}/energy_uj"), "100000\n"); // wrapped: 200000 uJ in 2 s
        assert_eq!(c.collect(2000).cpu.watts, Some(0.1));
    }

    #[test]
    fn unreadable_energy_is_reported_as_locked_with_a_reason() {
        let t = temp_copy("sysroot-amd");
        // A counter that is there and cannot be read (a folder in its place cannot be read either).
        fs::create_dir_all(t.path().join(ENERGY)).unwrap();
        let s = Collector::new(t.path().to_path_buf(), vec![]).collect(0);
        assert_eq!(s.cpu.watts, None);
        let l = s.locked.iter().find(|l| l.id == "cpu_watts").unwrap();
        assert!(l.can_unlock && l.reason.contains("administrator"));
    }

    #[test]
    fn unreadable_energy_counter_is_locked() {
        let t = temp_copy("sysroot-desktop");
        let f = t.path().join("sys/class/powercap/intel-rapl:0/energy_uj");
        fs::write(&f, "12345\n").unwrap();
        fs::set_permissions(&f, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read_to_string(&f).is_ok() {
            return; // running as root: permissions do not apply
        }
        assert!(ids(&locked(t.path(), &untried)).contains(&("cpu_watts", true)));
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    use std::fs;
    use std::path::{Path, PathBuf};

    pub fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
    }

    /// Copy a tree, keeping symlinks as symlinks.
    pub fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap().flatten() {
            let (src, dst) = (e.path(), to.join(e.file_name()));
            let ft = e.file_type().unwrap();
            if ft.is_symlink() {
                std::os::unix::fs::symlink(fs::read_link(&src).unwrap(), &dst).unwrap();
            } else if ft.is_dir() {
                copy_tree(&src, &dst);
            } else {
                fs::copy(&src, &dst).unwrap();
            }
        }
    }

    /// A writable copy of a fixture tree.
    pub fn temp_copy(name: &str) -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        copy_tree(&fixture(name), t.path());
        t
    }

    /// What the firmware says of the case and the board, and both sensor drivers on the drive for the running kernel.
    pub fn put_board(root: &Path, chassis: &str, vendor: &str) {
        put(root, "sys/class/dmi/id/chassis_type", &format!("{chassis}\n"));
        put(root, "sys/class/dmi/id/board_vendor", &format!("{vendor}\n"));
        put(root, "proc/sys/kernel/osrelease", "6.1.0-example\n");
        for m in ["nct6775", "nct6683"] {
            put(root, &format!("usr/lib/modules/6.1.0-example/kernel/drivers/hwmon/{m}.ko.zst"), "");
        }
    }

    pub fn put(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
}
