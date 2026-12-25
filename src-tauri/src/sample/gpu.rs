//! Graphics card readings. Each source reports the cards it can see; a source
//! that fails simply reports none, and the sample goes on without them.

use super::cards::{self, Card, Cards, Claim, Main, Touch, Turn, AMD_NAME};
use super::hwmon::{hwmons, limit_c, temp_c, Hwmon};
use super::{read_trim, read_u64};
use crate::alerts::Kind;
use crate::heat::{CardHeat, Limit, Limits, Spot, CARD_MEMORY, HOT_SPOT};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GpuKind {
    Discrete,
    Integrated,
    /// Not known, or neither: a virtual machine's.
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Gpu {
    pub name: String,
    pub kind: GpuKind,
    pub load_pct: Option<f32>,
    pub temp_c: Option<f32>,
    pub watts: Option<f32>,
    pub clock_mhz: Option<f32>,
    pub vram_used_mb: Option<u64>,
    pub vram_total_mb: Option<u64>,
    pub volts: Option<f32>,
    /// The card's own power limit in watts, when the driver says one (the Overview shows "draw / limit").
    pub power_limit_w: Option<f32>,
    /// It is switched off to save power. Lunaris asks it nothing then, so every reading is absent.
    pub asleep: bool,
    /// Which readings a card of this kind never gives, as a sentence; None for one that gives them all.
    pub missing: Option<String>,
}

/// A power limit written in micro-watts ("320000000"); "[N/A]", empty text, junk and zero are no limit.
pub fn parse_limit_micro_w(text: &str) -> Option<f32> {
    text.trim().parse::<u64>().ok().filter(|w| *w > 0).map(|w| w as f32 / 1_000_000.0)
}

pub trait GpuSource: Send {
    fn read(&mut self) -> Vec<Gpu>;
    /// The same with the time, for a source that asks some cards less often.
    fn read_at(&mut self, _now_ms: i64) -> Vec<Gpu> {
        self.read()
    }
    /// How the card at this address was treated in the last `read_at`; its fans are read or left alone with it.
    fn touch(&self, _address: &str) -> Touch {
        Touch::Ask
    }
    /// What the card of this name, seen by the last `read`, is built for, and its further sensors. Memory only: no card is
    /// asked here.
    fn heat(&self, _name: &str) -> CardHeat {
        CardHeat::default()
    }
}

const MB: u64 = 1024 * 1024;
/// An AMD card with at least this much dedicated memory counts as discrete;
/// integrated graphics only carve a small slice out of main memory.
const DISCRETE_MIN_VRAM: u64 = 3 * 1024 * MB;
const RETRY_EVERY: Duration = Duration::from_secs(30);

/// amdgpu cards, read from sysfs.
pub struct AmdSysfsSource {
    root: PathBuf,
    limits: Limits,
    /// The further sensors of each card, by its name, as last read.
    spots: BTreeMap<String, Vec<Spot>>,
    /// The addresses of all its cards, asked or not, in the order they are read in.
    order: Vec<String>,
}

impl AmdSysfsSource {
    pub fn new(root: PathBuf) -> Self {
        Self { root, limits: Limits::default(), spots: BTreeMap::new(), order: Vec::new() }
    }
}

impl AmdSysfsSource {
    /// The cards `ask` agrees to, with their addresses.
    fn read_some(&mut self, ask: &dyn Fn(&str) -> bool) -> Vec<(Option<String>, Gpu)> {
        let (limits, now_ms) = (&mut self.limits, crate::now_s() * 1000);
        let mut spots: BTreeMap<String, Vec<Spot>> = BTreeMap::new();
        let chips: Vec<(Option<String>, Hwmon)> = hwmons(&self.root).into_iter().filter(|h| h.name == "amdgpu").map(|h| (cards::address_of(&h.dir), h)).collect();
        self.order = chips.iter().filter_map(|(a, _)| a.clone()).collect();
        let found = chips
            .into_iter()
            .filter(|(address, _)| address.as_deref().is_none_or(ask))
            .map(|(address, h)| {
                let g = Self::read_one(&h);
                limits.learn(&g.name, now_ms, || Self::limit_of(&h, 1));
                spots.entry(g.name.clone()).or_default().extend(Self::spots_of(&h));
                (address, g)
            })
            .collect();
        self.spots.extend(spots);
        found
    }

    /// What one of the card's sensors names as its limit; the driver calls the heat it holds the card at "crit".
    fn limit_of(h: &Hwmon, sensor: u32) -> Option<Limit> {
        Limit::new(Kind::GpuHot, limit_c(h, sensor, "crit"), limit_c(h, sensor, "emergency"))
    }

    /// The hottest spot of the chip ("junction") and the memory ("mem"), where the card has them and names their limits.
    fn spots_of(h: &Hwmon) -> Vec<Spot> {
        let known = |sensor: u32| match read_trim(&h.dir.join(format!("temp{sensor}_label"))).as_deref() {
            Some("junction") => Some(HOT_SPOT),
            Some("mem") => Some(CARD_MEMORY),
            _ => None,
        };
        (2..=3).filter_map(|i| Some(Spot { name: known(i)?, value: temp_c(h, i)?, limit: Self::limit_of(h, i)? })).collect()
    }

    /// The same card is shown under another name.
    fn also_called(&mut self, name: &str, new: &str) {
        self.limits.also_called(name, new);
        if let Some(s) = self.spots.get(name).cloned() {
            self.spots.insert(new.to_string(), s);
        }
    }

    fn read_one(h: &Hwmon) -> Gpu {
        let dev = h.dir.join("device");
        let vram_total = read_u64(&dev.join("mem_info_vram_total"));
        let micro_watts = read_u64(&h.dir.join("power1_input")).or_else(|| read_u64(&h.dir.join("power1_average")));
        Gpu {
            name: read_trim(&dev.join("product_name")).filter(|n| !n.is_empty()).unwrap_or_else(|| AMD_NAME.to_string()),
            kind: if vram_total.is_some_and(|t| t >= DISCRETE_MIN_VRAM) { GpuKind::Discrete } else { GpuKind::Integrated },
            load_pct: read_u64(&dev.join("gpu_busy_percent")).map(|p| p.min(100) as f32),
            temp_c: temp_c(h, 1),
            watts: micro_watts.map(|w| w as f32 / 1_000_000.0),
            clock_mhz: read_u64(&h.dir.join("freq1_input")).map(|hz| hz as f32 / 1_000_000.0),
            vram_used_mb: read_u64(&dev.join("mem_info_vram_used")).map(|b| b / MB),
            vram_total_mb: vram_total.map(|b| b / MB),
            volts: read_u64(&h.dir.join("in0_input")).map(|mv| mv as f32 / 1000.0),
            power_limit_w: read_trim(&h.dir.join("power1_cap")).and_then(|t| parse_limit_micro_w(&t)),
            asleep: false,
            missing: None,
        }
    }
}

impl GpuSource for AmdSysfsSource {
    fn read(&mut self) -> Vec<Gpu> {
        self.read_some(&|_| true).into_iter().map(|(_, g)| g).collect()
    }

    fn heat(&self, name: &str) -> CardHeat {
        CardHeat { limit: self.limits.get(name), spots: self.spots.get(name).cloned().unwrap_or_default() }
    }
}

/// NVIDIA cards through the driver's management library. The library is
/// loaded only when first needed; if it is missing or fails, there are simply
/// no NVIDIA cards, and loading is retried at most every 30 seconds.
pub struct NvmlSource {
    nvml: Option<nvml_wrapper::Nvml>,
    next_try: Option<Instant>,
    limits: Limits,
}

impl NvmlSource {
    pub fn new() -> Self {
        Self { nvml: None, next_try: None, limits: Limits::default() }
    }

    /// Every card, or only those at the given addresses: the others are not touched.
    fn read_cards(nvml: &nvml_wrapper::Nvml, only: Option<&[&str]>, limits: &mut Limits) -> Result<Vec<Gpu>, nvml_wrapper::error::NvmlError> {
        match only {
            None => (0..nvml.device_count()?).map(|i| Self::read_one(&nvml.device_by_index(i)?, limits)).collect(),
            Some(addresses) => addresses.iter().map(|a| Self::read_one(&nvml.device_by_pci_bus_id(*a)?, limits)).collect(),
        }
    }

    fn read_one(d: &nvml_wrapper::Device, limits: &mut Limits) -> Result<Gpu, nvml_wrapper::error::NvmlError> {
        use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor, TemperatureThreshold};
        let mem = d.memory_info().ok();
        let name = d.name()?;
        // The card is awake and being asked anyway.
        limits.learn(&name, crate::now_s() * 1000, || {
            let at = |t| d.temperature_threshold(t).ok().map(|c| c as f32);
            nvidia_limit(at(TemperatureThreshold::GpuMax), at(TemperatureThreshold::Slowdown), at(TemperatureThreshold::Shutdown)).map(|l| l.held_at(at(TemperatureThreshold::AcousticCurr)))
        });
        Ok(Gpu {
            name,
            kind: GpuKind::Discrete,
            load_pct: d.utilization_rates().ok().map(|u| u.gpu as f32),
            temp_c: d.temperature(TemperatureSensor::Gpu).ok().map(|t| t as f32),
            watts: d.power_usage().ok().map(|mw| mw as f32 / 1000.0),
            clock_mhz: d.clock_info(Clock::Graphics).ok().map(|m| m as f32),
            vram_used_mb: mem.as_ref().map(|m| m.used / MB),
            vram_total_mb: mem.as_ref().map(|m| m.total / MB),
            volts: None,
            power_limit_w: d.enforced_power_limit().ok().filter(|mw| *mw > 0).map(|mw| mw as f32 / 1000.0),
            asleep: false,
            missing: None,
        })
    }

    fn read_some(&mut self, only: Option<&[&str]>) -> Vec<Gpu> {
        if self.nvml.is_none() {
            if self.next_try.is_some_and(|t| Instant::now() < t) {
                return Vec::new();
            }
            self.next_try = Some(Instant::now() + RETRY_EVERY);
            self.nvml = nvml_wrapper::Nvml::init().ok();
        }
        let Some(nvml) = &self.nvml else { return Vec::new() };
        match Self::read_cards(nvml, only, &mut self.limits) {
            Ok(cards) => cards,
            Err(_) => {
                // driver reloaded or went away: start over at the next retry
                self.nvml = None;
                Vec::new()
            }
        }
    }
}

/// What `SystemCards` needs of NVIDIA's library; a test has a stand-in.
trait Nvidia: Send {
    /// Every card (`None`), or the ones at these addresses and no other.
    fn ask(&mut self, only: Option<&[&str]>) -> Vec<Gpu>;
    /// Closes the library: while it is open the driver may keep a card awake for it.
    fn let_go(&mut self);
    /// What the card of this name is built for, as last asked.
    fn limit(&self, _name: &str) -> Option<Limit> {
        None
    }
}

impl Nvidia for NvmlSource {
    fn ask(&mut self, only: Option<&[&str]>) -> Vec<Gpu> {
        self.read_some(only)
    }

    fn let_go(&mut self) {
        if self.nvml.take().is_some() {
            self.next_try = None;
        }
    }

    fn limit(&self, name: &str) -> Option<Limit> {
        self.limits.get(name)
    }
}

impl Default for NvmlSource {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuSource for NvmlSource {
    fn read(&mut self) -> Vec<Gpu> {
        self.read_some(None)
    }
}

/// The graphics cards of this computer: NVIDIA's through its library, AMD's and Intel's from `/sys`, any other by
/// name. A card that sleeps is not asked, and one that could fall asleep only now and then (see `cards`).
pub struct SystemCards {
    cards: Arc<Cards>,
    nvidia: Box<dyn Nvidia>,
    amd: AmdSysfsSource,
    /// The last readings of each card, by its address.
    last: BTreeMap<String, Gpu>,
    /// An Intel card's energy counter and when it was read, to turn it into watts.
    energy: BTreeMap<String, (i64, u64)>,
    turns: Vec<Turn>,
    /// NVIDIA's library is open on a card that could sleep.
    holds: bool,
    main: Main,
}

impl SystemCards {
    pub fn new(root: PathBuf, cards: Arc<Cards>) -> SystemCards {
        SystemCards::with(root, cards, Box::new(NvmlSource::new()))
    }

    fn with(root: PathBuf, cards: Arc<Cards>, nvidia: Box<dyn Nvidia>) -> SystemCards {
        SystemCards { cards, nvidia, amd: AmdSysfsSource::new(root), last: BTreeMap::new(), energy: BTreeMap::new(), turns: Vec::new(), holds: false, main: Main::default() }
    }

    fn ask_nvidia(&mut self, turns: &[&Turn]) -> Vec<(Option<String>, Gpu)> {
        // As ever where no card can sleep. Without any card in the list the list itself may be what is missing.
        if turns.iter().all(|t| t.touch == Touch::Ask && !t.can_sleep) {
            let found = self.nvidia.ask(None);
            // A monitor that is unplugged can make a sleeper of any of them.
            self.holds = !turns.is_empty();
            let same = turns.len() == found.len();
            let address = |i: usize| turns.get(i).filter(|_| same).map(|t| t.card.address.clone());
            return found.into_iter().enumerate().map(|(i, g)| (address(i), g)).collect();
        }
        let ask: Vec<&str> = turns.iter().filter(|t| t.touch == Touch::Ask).map(|t| t.card.address.as_str()).collect();
        // Opening the library wakes a card, so it stays closed when there is nobody to ask.
        let found = if ask.is_empty() { Vec::new() } else { self.nvidia.ask(Some(&ask)) };
        if found.len() == ask.len() { ask.iter().map(|a| Some(a.to_string())).zip(found).collect() } else { Vec::new() }
    }

    /// Intel's own drivers tell a separate card's temperature and energy, and the clock of either kind. How busy the
    /// graphics are is told only program by program, and not for the programs of other users: that is no load.
    fn ask_intel(&mut self, c: &Card, now_ms: i64) -> Gpu {
        let mut g = named(c);
        let drm = std::fs::read_dir(c.dir.join("drm")).into_iter().flatten().flatten().map(|e| e.path()).find(|p| p.join("gt_act_freq_mhz").is_file());
        // i915, then xe.
        let clock = drm.and_then(|d| read_u64(&d.join("gt_act_freq_mhz"))).or_else(|| read_u64(&c.dir.join("tile0/gt0/freq0/act_freq")));
        g.clock_mhz = clock.map(|m| m as f32);
        let chip = std::fs::read_dir(c.dir.join("hwmon")).into_iter().flatten().flatten().map(|e| e.path()).find(|p| matches!(read_trim(&p.join("name")).as_deref(), Some("i915" | "xe")));
        if let Some(h) = chip {
            // The whole card is channel 1; some cards have only the chip itself, which is xe's channel 2.
            let either = |a: &str, b: &str| read_u64(&h.join(a)).filter(|v| *v > 0).or_else(|| read_u64(&h.join(b)).filter(|v| *v > 0));
            g.temp_c = either("temp1_input", "temp2_input").map(|m| m as f32 / 1000.0);
            g.volts = either("in0_input", "in1_input").map(|mv| mv as f32 / 1000.0);
            let channel = if h.join("energy1_input").is_file() { 1 } else { 2 };
            g.power_limit_w = read_trim(&h.join(format!("power{channel}_max"))).and_then(|t| parse_limit_micro_w(&t));
            if let Some(uj) = read_u64(&h.join(format!("energy{channel}_input"))) {
                if let Some((then_ms, before)) = self.energy.insert(c.address.clone(), (now_ms, uj)) {
                    // A counter that went back was started again.
                    if now_ms > then_ms && uj >= before {
                        g.watts = Some(((uj - before) as f64 / 1000.0 / (now_ms - then_ms) as f64) as f32);
                    }
                }
            }
        }
        g
    }
}

/// A card with a name and no readings.
fn named(c: &Card) -> Gpu {
    Gpu { name: c.name.clone(), kind: c.kind, load_pct: None, temp_c: None, watts: None, clock_mhz: None, vram_used_mb: None, vram_total_mb: None, volts: None, power_limit_w: None, asleep: false, missing: None }
}

/// The readings `g` lacks, in words. `power`: its energy is counted, so the power is known from the second look on.
fn missing_words(g: &Gpu, power: bool) -> Option<String> {
    let separate = g.kind == GpuKind::Discrete;
    let gone: Vec<&str> = [("load", g.load_pct.is_none()), ("temperature", g.temp_c.is_none()), ("power", g.watts.is_none() && !power), ("video memory", separate && g.vram_total_mb.is_none())].iter().filter(|(_, no)| *no).map(|(w, _)| *w).collect();
    let (who, tell) = if separate { ("This card", "gives") } else { ("These graphics", "give") };
    match gone.as_slice() {
        [] => None,
        _ if g.clock_mhz.is_none() && g.temp_c.is_none() && !power => Some(format!("Lunaris gets no readings from {}.", if separate { "this card" } else { "these graphics" })),
        [one] => Some(format!("{who} {tell} no {one} reading here.")),
        [first @ .., last] => Some(format!("{who} {tell} no {} or {last} reading here.", first.join(", "))),
    }
}

impl GpuSource for SystemCards {
    fn read(&mut self) -> Vec<Gpu> {
        self.read_at(crate::now_s() * 1000)
    }

    fn read_at(&mut self, now_ms: i64) -> Vec<Gpu> {
        let turns = self.cards.round(now_ms);
        let nvidia: Vec<&Turn> = turns.iter().filter(|t| t.card.driver.as_deref() == Some("nvidia")).collect();
        let mut found = if !nvidia.is_empty() || turns.is_empty() { self.ask_nvidia(&nvidia) } else { Vec::new() };
        found.extend(self.amd.read_some(&|a| turns.iter().find(|t| t.card.address == a).is_none_or(|t| t.touch == Touch::Ask)));

        for (address, g) in &mut found {
            // The driver's general name says little next to a second card.
            if let Some(t) = turns.iter().find(|t| g.name == AMD_NAME && t.card.name != AMD_NAME && Some(&t.card.address) == address.as_ref()) {
                g.name = t.card.name.clone();
                self.amd.also_called(AMD_NAME, &g.name);
            }
        }
        // A card nobody could read is listed all the same, by its name.
        for t in &turns {
            let address = &t.card.address;
            if found.iter().any(|(a, _)| a.as_ref() == Some(address)) {
                continue;
            }
            let last = self.last.get(address);
            let g = match t.touch {
                Touch::Asleep => Gpu { name: last.map_or(t.card.name.clone(), |g| g.name.clone()), kind: last.map_or(t.card.kind, |g| g.kind), asleep: true, ..named(&t.card) },
                Touch::Rest => last.cloned().unwrap_or_else(|| named(&t.card)),
                // One was read whose place is not known: most likely this one.
                Touch::Ask if found.iter().any(|(a, _)| a.is_none()) => continue,
                Touch::Ask => {
                    let mut g = if t.card.vendor == cards::INTEL { self.ask_intel(&t.card, now_ms) } else { named(&t.card) };
                    g.missing = if t.card.set_aside() { Some("This card is set aside for a virtual machine.".into()) } else { missing_words(&g, self.energy.contains_key(address)) };
                    g
                }
            };
            found.push((Some(address.clone()), g));
        }

        let mut let_go = false;
        let mut claims: Vec<Claim> = Vec::new();
        for t in &turns {
            let address = &t.card.address;
            let nvidia = t.can_sleep && t.card.driver.as_deref() == Some("nvidia");
            match t.touch {
                Touch::Ask => {
                    let g = found.iter().find(|(a, _)| a.as_ref() == Some(address)).map(|(_, g)| g);
                    let used = !t.can_sleep || self.cards.answered(address, now_ms, g.and_then(|g| g.load_pct), g.and_then(|g| g.temp_c));
                    claims.push(if !t.can_sleep { Claim::Fixed } else if used { Claim::InUse } else { Claim::Awake });
                    self.holds |= nvidia;
                    let_go |= nvidia && !used;
                    self.last.extend(g.map(|g| (address.clone(), g.clone())));
                }
                Touch::Rest => claims.push(Claim::Awake),
                Touch::Asleep => {
                    claims.push(Claim::Asleep);
                    let_go |= nvidia && self.holds;
                    // What it used before it slept says nothing about its power once it is awake.
                    self.energy.remove(address);
                }
            }
        }
        if let_go {
            self.nvidia.let_go();
            self.holds = false;
        }
        // Every card has its place, whether it was asked or not: NVIDIA's, AMD's, then the others. Of the separate ones
        // the main one comes first. (Where one has no address nobody knows its place: they stay as they came.)
        if found.iter().all(|(a, _)| a.is_some()) {
            let at = |a: &Option<String>| turns.iter().position(|t| Some(&t.card.address) == a.as_ref());
            found.sort_by_cached_key(|(a, _)| {
                let amd = self.amd.order.iter().position(|o| Some(o) == a.as_ref());
                (at(a).is_none_or(|i| turns[i].card.driver.as_deref() != Some("nvidia")), amd.is_none(), amd, at(a))
            });
            let separate: Vec<(&str, Claim)> = found.iter().filter(|(_, g)| g.kind == GpuKind::Discrete).filter_map(|(a, _)| Some((a.as_deref()?, claims[at(a)?]))).collect();
            let main = self.main.pick(now_ms, &separate);
            found.sort_by_key(|(a, _)| *a != main);
        }
        self.turns = turns;
        found.into_iter().map(|(_, g)| g).collect()
    }

    fn touch(&self, address: &str) -> Touch {
        self.turns.iter().find(|t| t.card.address == address).map_or(Touch::Ask, |t| t.touch)
    }

    fn heat(&self, name: &str) -> CardHeat {
        match self.nvidia.limit(name) {
            Some(l) => CardHeat { limit: Some(l), spots: Vec::new() },
            None => self.amd.heat(name),
        }
    }
}

/// The driver names the most a card may run at, the heat at which it slows down hard and the one at which it switches off;
/// older cards name only the last two.
fn nvidia_limit(most: Option<f32>, slowdown: Option<f32>, shutdown: Option<f32>) -> Option<Limit> {
    match most {
        Some(_) => Limit::new(Kind::GpuHot, most, slowdown.or(shutdown)),
        None => Limit::new(Kind::GpuHot, slowdown, shutdown),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testutil::*;
    use super::*;

    #[test]
    fn a_card_says_what_it_is_built_for() {
        let limit = |max, critical| Some(Limit { max, critical, ..Limit::default() });
        assert_eq!(nvidia_limit(Some(90.0), Some(99.0), Some(104.0)), limit(90.0, Some(99.0)));
        assert_eq!(nvidia_limit(None, Some(95.0), Some(98.0)), limit(95.0, Some(98.0)));
        assert_eq!(nvidia_limit(None, None, Some(98.0)), None);
        assert_eq!(nvidia_limit(Some(0.0), Some(99.0), None), None);
        let t = tempfile::tempdir().unwrap();
        put(t.path(), "sys/class/hwmon/hwmon3/name", "amdgpu\n");
        put(t.path(), "sys/class/hwmon/hwmon3/temp1_input", "61000\n");
        put(t.path(), "sys/class/hwmon/hwmon3/device/product_name", "Example Card\n");
        put(t.path(), "sys/class/hwmon/hwmon3/temp1_crit", "100000\n");
        put(t.path(), "sys/class/hwmon/hwmon3/temp1_emergency", "105000\n");
        let mut s = AmdSysfsSource::new(t.path().to_path_buf());
        assert_eq!(s.heat("Example Card").limit, None, "not read yet");
        s.read();
        assert_eq!((s.heat("Example Card").limit, s.heat("Another").limit), (limit(100.0, Some(105.0)), None));
    }

    #[test]
    fn amd_sysfs_reads_fixture() {
        let g = AmdSysfsSource::new(fixture("sysroot-amd")).read();
        assert_eq!(
            g,
            vec![Gpu {
                name: "AMD Radeon Graphics".into(),
                kind: GpuKind::Integrated,
                load_pct: Some(7.0),
                temp_c: Some(45.0),
                watts: Some(12.0),
                clock_mhz: Some(1800.0),
                vram_used_mb: Some(512),
                vram_total_mb: Some(2048),
                volts: Some(1.25),
                power_limit_w: None,
                asleep: false,
                missing: None,
            }]
        );
    }

    #[test]
    fn amd_big_card_is_discrete_and_average_power_is_used() {
        let t = temp_copy("sysroot-amd");
        let h = "sys/class/hwmon/hwmon3";
        std::fs::remove_file(t.path().join(h).join("power1_input")).unwrap();
        put(t.path(), &format!("{h}/power1_average"), "30000000\n");
        put(t.path(), &format!("{h}/device/mem_info_vram_total"), "17163091968\n");
        put(t.path(), &format!("{h}/device/product_name"), "Test Card\n");
        let g = AmdSysfsSource::new(t.path().to_path_buf()).read();
        assert_eq!((g[0].kind, g[0].watts, g[0].name.as_str()), (GpuKind::Discrete, Some(30.0), "Test Card"));
    }

    #[test]
    fn the_power_limit_is_read_when_present_and_absent_otherwise() {
        let t = temp_copy("sysroot-amd");
        put(t.path(), "sys/class/hwmon/hwmon3/power1_cap", "45000000\n");
        assert_eq!(AmdSysfsSource::new(t.path().to_path_buf()).read()[0].power_limit_w, Some(45.0));
        put(t.path(), "sys/class/hwmon/hwmon3/power1_cap", "[N/A]\n");
        assert_eq!(AmdSysfsSource::new(t.path().to_path_buf()).read()[0].power_limit_w, None);
        assert_eq!(parse_limit_micro_w("320000000"), Some(320.0));
        for bad in ["[N/A]", "", "0", "-5", "abc", "N/A"] {
            assert_eq!(parse_limit_micro_w(bad), None, "{bad}");
        }
    }

    #[test]
    fn amd_missing_files_are_absent_not_errors() {
        assert!(AmdSysfsSource::new(fixture("sysroot-minimal")).read().is_empty());
        let t = temp_copy("sysroot-amd");
        std::fs::remove_dir_all(t.path().join("sys/class/hwmon/hwmon3/device")).unwrap();
        let g = AmdSysfsSource::new(t.path().to_path_buf()).read();
        assert_eq!((g[0].load_pct, g[0].vram_total_mb, g[0].temp_c), (None, None, Some(45.0)));
    }

    // ---- the cards of a whole computer ----

    use crate::sample::cards::tests::{laptop, Pc, DGPU, IGPU};
    use crate::sample::cards::{AMD, INTEL, NVIDIA};
    use std::sync::Mutex;

    /// NVIDIA's library: notes every question ("all", the addresses, "let go") and answers with `load`.
    #[derive(Clone, Default)]
    struct Library(Arc<Mutex<(Vec<String>, f32)>>);
    impl Library {
        fn asked(&self) -> Vec<String> {
            std::mem::take(&mut self.0.lock().unwrap().0)
        }
        fn load(&self, load: f32) {
            self.0.lock().unwrap().1 = load;
        }
    }
    impl Nvidia for Library {
        fn ask(&mut self, only: Option<&[&str]>) -> Vec<Gpu> {
            let mut g = self.0.lock().unwrap();
            g.0.push(only.map_or("all".into(), |a| a.join(" ")));
            let load = g.1;
            (0..only.map_or(1, |a| a.len())).map(|_| Gpu { name: "NVIDIA GeForce RTX 4060 Laptop GPU".into(), kind: GpuKind::Discrete, load_pct: Some(load), temp_c: Some(48.0), watts: Some(14.0), clock_mhz: None, vram_used_mb: Some(10), vram_total_mb: Some(8188), volts: None, power_limit_w: None, asleep: false, missing: None }).collect()
        }
        fn let_go(&mut self) {
            self.0.lock().unwrap().0.push("let go".into());
        }
    }

    /// The sensor chip of an AMD card, with nothing to do.
    fn amd_chip(pc: &Pc, n: u8, address: &str, temp: &str) {
        let chip = format!("sys/class/hwmon/hwmon{n}");
        put(pc.root(), &format!("{chip}/name"), "amdgpu\n");
        put(pc.root(), &format!("{chip}/temp1_input"), temp);
        std::os::unix::fs::symlink(format!("../../../bus/pci/devices/{address}"), pc.root().join(&chip).join("device")).unwrap();
        pc.put(address, "mem_info_vram_total", "8573157376\n");
        pc.put(address, "gpu_busy_percent", "0\n");
    }

    const AMD_AT_3: &str = "0000:03:00.0";
    const NVIDIA_AT_10: &str = "0000:0a:00.0";

    /// A desktop with NVIDIA's card on the screen and an AMD card before it on the bus.
    fn two_cards(chassis: &str) -> Pc {
        let pc = Pc::new(chassis);
        pc.card(AMD_AT_3, (AMD, 0x7480), "amdgpu", "disabled", "auto", Some(5000)).card(NVIDIA_AT_10, (NVIDIA, 0x28e0), "nvidia", "enabled", "auto", None);
        pc.put(NVIDIA_AT_10, "boot_vga", "1\n");
        amd_chip(&pc, 4, AMD_AT_3, "41000\n");
        pc
    }

    /// The card everything in the app speaks of.
    fn main_card(s: &mut SystemCards, t_s: i64) -> (String, Option<f32>, bool) {
        let g = s.read_at(t_s * 1000).into_iter().find(|g| g.kind == GpuKind::Discrete).unwrap();
        (g.name.split(' ').next().unwrap().to_string(), g.load_pct, g.asleep)
    }

    #[test]
    fn the_card_in_use_comes_first_whatever_sleeps_beside_it() {
        let pc = two_cards("3\n");
        pc.status(AMD_AT_3, "suspended");
        let (mut s, lib) = system(&pc);
        lib.load(97.0);
        let game = ("NVIDIA".to_string(), Some(97.0), false);
        assert!((0..60).all(|t| main_card(&mut s, t) == game));
        // The second card's monitor is switched on and off again: nothing changes places.
        pc.status(AMD_AT_3, "active");
        pc.put(AMD_AT_3, "drm/card03/card03-eDP-1/enabled", "enabled\n");
        assert!((60..120).all(|t| main_card(&mut s, t) == game));
        pc.put(AMD_AT_3, "drm/card03/card03-eDP-1/enabled", "disabled\n");
        assert!((120..240).all(|t| main_card(&mut s, t) == game));
        assert_eq!(s.read_at(241_000).len(), 2);
    }

    #[test]
    fn two_cards_that_take_turns_do_not_change_places_and_the_one_left_in_use_comes_first() {
        // A laptop with two separate cards, neither of which has a screen.
        let pc = two_cards("10\n");
        pc.put(NVIDIA_AT_10, "drm/card0a/card0a-eDP-1/enabled", "disabled\n");
        let (mut s, lib) = system(&pc);
        let amd = |load: &str| pc.put(AMD_AT_3, "gpu_busy_percent", load);
        let mut names = Vec::new();
        for t in 0..300 {
            let nvidias = t / 10 % 2 == 0;
            lib.load(if nvidias { 80.0 } else { 0.0 });
            amd(if nvidias { "0\n" } else { "80\n" });
            names.push(main_card(&mut s, t).0);
        }
        names.dedup();
        assert_eq!(names, ["NVIDIA"]);
        // From now on only the other one works.
        lib.load(0.0);
        amd("80\n");
        (300..340).for_each(|t| { main_card(&mut s, t); });
        assert_eq!(main_card(&mut s, 340), ("AMD".into(), Some(80.0), false));
        // Both have nothing to do, and both sleep: it keeps its place.
        amd("0\n");
        assert!((341..400).all(|t| main_card(&mut s, t).0 == "AMD"));
        pc.status(NVIDIA_AT_10, "suspended");
        pc.status(AMD_AT_3, "suspended");
        assert_eq!(main_card(&mut s, 400), ("AMD".into(), None, true));
        // The other one is woken for a moment: no. For good, or for a game: yes.
        pc.status(NVIDIA_AT_10, "active");
        assert!((401..420).all(|t| main_card(&mut s, t).0 == "AMD"));
        pc.status(NVIDIA_AT_10, "suspended");
        assert!((420..460).all(|t| main_card(&mut s, t).0 == "AMD"));
        pc.status(NVIDIA_AT_10, "active");
        lib.load(90.0);
        assert_eq!(main_card(&mut s, 460), ("NVIDIA".into(), Some(90.0), false));
    }

    #[test]
    fn a_card_handed_to_a_virtual_machine_is_no_card_of_this_computer() {
        let pc = two_cards("3\n");
        let hand_over = |a: &str| {
            let driver = pc.root().join(format!("sys/bus/pci/devices/{a}/driver"));
            std::fs::remove_file(&driver).unwrap();
            std::os::unix::fs::symlink("../../../../bus/pci/drivers/vfio-pci", driver).unwrap();
            pc.status(a, "suspended");
        };
        hand_over(AMD_AT_3);
        std::fs::remove_dir_all(pc.root().join("sys/class/hwmon/hwmon4")).unwrap();
        let (mut s, lib) = system(&pc);
        lib.load(97.0);
        assert_eq!(s.read_at(0).iter().map(|g| (g.load_pct, g.asleep)).collect::<Vec<_>>(), [(Some(97.0), false)]);
        // The only one there is: named, with a true sentence, and never "asleep".
        let pc = Pc::new("3\n");
        pc.card(AMD_AT_3, (AMD, 0x7480), "vfio-pci", "disabled", "auto", None);
        pc.status(AMD_AT_3, "suspended");
        let g = system(&pc).0.read_at(0).remove(0);
        assert_eq!((g.name.as_str(), g.asleep, g.missing.as_deref()), ("AMD Radeon RX 7600M XT", false, Some("This card is set aside for a virtual machine.")));
    }

    #[test]
    fn a_card_keeps_one_name_whether_a_screen_hangs_on_it_or_it_sleeps() {
        let pc = two_cards("3\n");
        let (mut s, _) = system(&pc);
        let name = |s: &mut SystemCards, t: i64| s.read_at(t * 1000).into_iter().find(|g| g.vram_total_mb != Some(8188)).unwrap().name;
        let mut names = vec![name(&mut s, 0)];
        pc.put(AMD_AT_3, "drm/card03/card03-eDP-1/enabled", "enabled\n");
        names.push(name(&mut s, 40));
        pc.put(AMD_AT_3, "drm/card03/card03-eDP-1/enabled", "disabled\n");
        names.push(name(&mut s, 80));
        pc.status(AMD_AT_3, "suspended");
        names.push(name(&mut s, 120));
        assert_eq!(names, ["AMD Radeon RX 7600M XT"; 4]);
        // One that may never sleep, and one alone, have the driver's own name, as ever.
        for alone in [false, true] {
            let pc = two_cards("3\n");
            pc.put(AMD_AT_3, "power/control", "on\n");
            if alone {
                std::fs::remove_dir_all(pc.root().join("sys/bus/pci/devices").join(NVIDIA_AT_10)).unwrap();
                pc.put(AMD_AT_3, "power/control", "auto\n");
            }
            assert_eq!(name(&mut system(&pc).0, 0), AMD_NAME);
        }
    }

    #[test]
    fn a_hot_card_is_heard_of_within_half_a_minute_whatever_wait_it_names() {
        for delay in [Some(600_000), Some(5000), None] {
            let pc = laptop((AMD, 0x7480), "amdgpu", delay);
            amd_chip(&pc, 4, DGPU, "41000\n");
            let mut s = system(&pc).0;
            let temp = |s: &mut SystemCards, t: i64| s.read_at(t * 1000).into_iter().find(|g| g.kind == GpuKind::Discrete).unwrap().temp_c.unwrap();
            assert_eq!(temp(&mut s, 0), 41.0);
            // It gets hot a second later, and its load says nothing about it.
            let hot = |c: i64| put(pc.root(), "sys/class/hwmon/hwmon4/temp1_input", &format!("{c}000\n"));
            hot(95);
            let heard = (1..700).find(|t| temp(&mut s, *t) == 95.0).unwrap();
            assert!(heard <= 25, "{delay:?}: after {heard} s");
            // From then on every reading is a fresh one, until it is cool again.
            for t in heard + 1..heard + 60 {
                hot(80 + t % 7);
                assert_eq!(temp(&mut s, t), (80 + t % 7) as f32);
            }
            hot(45);
            (heard + 60..heard + 100).for_each(|t| { temp(&mut s, t); });
            assert_eq!(s.touch(DGPU), Touch::Rest);
        }
    }

    fn system(pc: &Pc) -> (SystemCards, Library) {
        let lib = Library::default();
        (SystemCards::with(pc.root().to_path_buf(), Arc::new(pc.cards()), Box::new(lib.clone())), lib)
    }

    #[test]
    fn a_sleeping_nvidia_card_is_shown_as_asleep_and_the_library_stays_closed() {
        let pc = laptop((NVIDIA, 0x28e0), "nvidia", None);
        let (mut s, lib) = system(&pc);
        pc.status(DGPU, "suspended");
        for t in 0..60 {
            let g = s.read_at(t * 1000);
            assert_eq!(g.len(), 2);
            let g = g.iter().find(|g| g.kind == GpuKind::Discrete).unwrap();
            assert!(g.asleep && g.name == "NVIDIA GeForce RTX 4060 Max-Q / Mobile", "{g:?}");
            assert_eq!((g.load_pct, g.temp_c, g.watts, g.vram_total_mb), (None, None, None, None));
        }
        assert!(lib.asked().is_empty(), "opening the library would wake it");
        assert_eq!(s.touch(DGPU), Touch::Asleep);
        // It wakes, says its own name and keeps it when it sleeps again.
        pc.status(DGPU, "active");
        let name = |v: Vec<Gpu>| v.into_iter().find(|g| g.kind == GpuKind::Discrete).map(|g| (g.name, g.asleep, g.temp_c)).unwrap();
        assert_eq!(name(s.read_at(60_000)), ("NVIDIA GeForce RTX 4060 Laptop GPU".into(), false, Some(48.0)));
        pc.status(DGPU, "suspended");
        assert_eq!(name(s.read_at(61_000)), ("NVIDIA GeForce RTX 4060 Laptop GPU".into(), true, None));
    }

    #[test]
    fn an_idle_nvidia_card_is_asked_once_in_twenty_seconds_and_let_go_after_each_question() {
        let pc = laptop((NVIDIA, 0x28e0), "nvidia", None);
        let (mut s, lib) = system(&pc);
        for t in 0..60 {
            let g = s.read_at(t * 1000);
            assert_eq!(g.iter().find(|g| !g.asleep && g.kind == GpuKind::Discrete).map(|g| g.temp_c), Some(Some(48.0)), "its last reading stands in between");
        }
        assert_eq!(lib.asked(), [DGPU, "let go", DGPU, "let go", DGPU, "let go"]);
        // A game starts: it is noticed within twenty seconds, and from then on every reading is a fresh one.
        lib.load(90.0);
        (60..100).for_each(|t| { s.read_at(t * 1000); });
        assert_eq!(lib.asked(), vec![DGPU; 40]);
        // It ends and the card is asleep at the next look: the library is closed, once.
        pc.status(DGPU, "suspended");
        (100..110).for_each(|t| { s.read_at(t * 1000); });
        assert_eq!(lib.asked(), ["let go"]);
        // The same when a monitor hung on it until a moment ago.
        pc.status(DGPU, "active");
        pc.put(DGPU, "drm/card01/card01-eDP-1/enabled", "enabled\n");
        s.read_at(110_000);
        pc.put(DGPU, "drm/card01/card01-eDP-1/enabled", "disabled\n");
        pc.status(DGPU, "suspended");
        s.read_at(111_000);
        assert_eq!(lib.asked(), ["all", "let go"]);
    }

    #[test]
    fn on_a_desktop_every_card_is_asked_every_time_as_before() {
        let pc = Pc::new("3\n");
        pc.card(DGPU, (NVIDIA, 0x28e0), "nvidia", "enabled", "auto", None);
        pc.put(DGPU, "boot_vga", "1\n");
        let (mut s, lib) = system(&pc);
        (0..30).for_each(|t| assert_eq!(s.read_at(t * 1000)[0].load_pct, Some(0.0)));
        assert_eq!(lib.asked(), vec!["all"; 30]);
        // No list of cards in this system: the library alone knows them.
        let (mut s, lib) = system(&Pc::new("3\n"));
        assert_eq!((s.read_at(0).len(), lib.asked()), (1, vec!["all".to_string()]));
    }

    #[test]
    fn a_resting_amd_card_is_not_read_and_a_sleeping_one_neither() {
        let pc = laptop((AMD, 0x7480), "amdgpu", Some(5000));
        let chip = "sys/class/hwmon/hwmon4";
        put(pc.root(), &format!("{chip}/name"), "amdgpu\n");
        std::os::unix::fs::symlink(format!("../../../bus/pci/devices/{DGPU}"), pc.root().join(chip).join("device")).unwrap();
        pc.put(DGPU, "mem_info_vram_total", "8573157376\n");
        pc.put(DGPU, "gpu_busy_percent", "0\n");
        put(pc.root(), &format!("{chip}/temp1_input"), "41000\n");
        put(pc.root(), &format!("{chip}/temp1_crit"), "100000\n");
        put(pc.root(), &format!("{chip}/temp1_emergency"), "105000\n");
        // Its further sensors have limits of their own; one that names none, or that is not known, says nothing.
        for (n, label, c, crit) in [(2, "junction", 63, Some(110)), (3, "mem", 52, None)] {
            put(pc.root(), &format!("{chip}/temp{n}_label"), &format!("{label}\n"));
            put(pc.root(), &format!("{chip}/temp{n}_input"), &format!("{c}000\n"));
            if let Some(l) = crit {
                put(pc.root(), &format!("{chip}/temp{n}_crit"), &format!("{l}000\n"));
            }
        }
        let (mut s, lib) = system(&pc);
        let built_for = |s: &SystemCards| s.heat("AMD Radeon RX 7600M XT").limit.map(|l| (l.max, l.critical));
        let spots = |s: &SystemCards| s.heat("AMD Radeon RX 7600M XT").spots.iter().map(|x| (x.name, x.value, x.limit.max)).collect::<Vec<_>>();
        let temps = |s: &mut SystemCards, t: i64| s.read_at(t).into_iter().find(|g| g.kind == GpuKind::Discrete).map(|g| (g.name, g.temp_c, g.asleep)).unwrap();
        let named = |t, asleep| ("AMD Radeon RX 7600M XT".to_string(), t, asleep);
        assert_eq!((built_for(&s), spots(&s)), (None, vec![]), "not looked at yet");
        assert_eq!(temps(&mut s, 0), named(Some(41.0), false));
        assert_eq!(built_for(&s), Some((100.0, Some(105.0))), "under the name it is shown by");
        assert_eq!(spots(&s), vec![(HOT_SPOT, 63.0, 110.0)]);
        put(pc.root(), &format!("{chip}/temp1_input"), "50000\n");
        put(pc.root(), &format!("{chip}/temp2_input"), "75000\n");
        assert_eq!(temps(&mut s, 9000), named(Some(41.0), false), "left alone");
        assert_eq!(spots(&s)[0].1, 63.0, "none of its sensors is asked");
        assert_eq!(temps(&mut s, 10_000), named(Some(50.0), false));
        assert_eq!(spots(&s)[0].1, 75.0);
        pc.status(DGPU, "suspended");
        put(pc.root(), &format!("{chip}/temp1_crit"), "1000\n");
        put(pc.root(), &format!("{chip}/temp2_input"), "1000\n");
        assert_eq!(temps(&mut s, 11_000), named(None, true));
        assert_eq!(spots(&s)[0].1, 75.0, "not asked while it sleeps");
        assert_eq!(built_for(&s), Some((100.0, Some(105.0))), "known without asking the sleeping card");
        assert!(lib.asked().is_empty(), "no NVIDIA card: its library is not opened");
    }

    #[test]
    fn built_in_intel_graphics_have_a_name_a_clock_and_a_sentence_about_the_rest() {
        let pc = Pc::new("10\n");
        pc.card(IGPU, (INTEL, 0xa7a0), "i915", "enabled", "auto", Some(10_000));
        pc.put(IGPU, "drm/card00/gt_act_freq_mhz", "350\n");
        let g = system(&pc).0.read_at(0);
        assert_eq!(g.len(), 1);
        assert_eq!((g[0].name.as_str(), g[0].kind, g[0].clock_mhz, g[0].load_pct, g[0].asleep), ("Intel Iris Xe Graphics", GpuKind::Integrated, Some(350.0), None, false));
        assert_eq!(g[0].missing.as_deref(), Some("These graphics give no load, temperature or power reading here."));
        // The newer driver has its clock elsewhere.
        let pc = Pc::new("10\n");
        pc.card(IGPU, (INTEL, 0x64a0), "xe", "enabled", "auto", Some(1000));
        pc.put(IGPU, "tile0/gt0/freq0/act_freq", "1200\n");
        assert_eq!(system(&pc).0.read_at(0)[0].clock_mhz, Some(1200.0));
    }

    #[test]
    fn a_separate_intel_card_tells_its_temperature_power_and_limit() {
        // i915 numbers from 1; xe has the whole card's energy as 1 or only the chip's as 2, and the chip's heat as 2.
        for (driver, energy, limit, heat) in [("i915", "energy1_input", "power1_max", "temp1_input"), ("xe", "energy1_input", "power1_max", "temp2_input"), ("xe", "energy2_input", "power2_max", "temp2_input")] {
            let pc = Pc::new("3\n");
            pc.card("0000:03:00.0", (INTEL, 0x56a0), driver, "enabled", "auto", Some(1000));
            let put = |f: &str, v: &str| pc.put("0000:03:00.0", &format!("hwmon/hwmon3/{f}"), v);
            put("name", driver);
            put(heat, "52000\n");
            put(limit, "190000000\n");
            put(energy, "5000000\n");
            let mut s = system(&pc).0;
            let words = Some("This card gives no load or video memory reading here.");
            let first = s.read_at(0).remove(0);
            assert_eq!((first.name.as_str(), first.kind, first.temp_c, first.watts, first.power_limit_w, first.missing.as_deref()), ("Intel Arc A770", GpuKind::Discrete, Some(52.0), None, Some(190.0), words), "{driver}");
            put(energy, "85000000\n");
            assert_eq!(s.read_at(2000)[0].watts, Some(40.0), "80 joules in 2 seconds");
            put(energy, "100\n");
            assert_eq!(s.read_at(3000)[0].watts, None, "the counter began again");
        }
    }

    #[test]
    fn a_card_with_another_driver_is_named_and_never_called_missing() {
        for (ids, driver, name, words) in [
            ((0x1af4, 0x1050), "virtio-pci", "Virtio 1.0 GPU", "Lunaris gets no readings from these graphics."),
            ((NVIDIA, 0x28e0), "nouveau", "NVIDIA GeForce RTX 4060 Max-Q / Mobile", "Lunaris gets no readings from this card."),
        ] {
            let pc = Pc::new("1\n");
            pc.card("0000:00:01.0", ids, driver, "enabled", "on", None);
            let (mut s, lib) = system(&pc);
            let g = s.read_at(0).remove(0);
            assert_eq!((g.name.as_str(), g.missing.as_deref(), g.asleep), (name, Some(words), false));
            assert!(lib.asked().is_empty());
        }
    }

    #[test]
    fn nvidias_library_failing_leaves_the_card_in_the_list() {
        struct Broken;
        impl Nvidia for Broken {
            fn ask(&mut self, _: Option<&[&str]>) -> Vec<Gpu> {
                Vec::new()
            }
            fn let_go(&mut self) {}
        }
        for pc in [laptop((NVIDIA, 0x28e0), "nvidia", None), { let d = Pc::new("3\n"); d.card(DGPU, (NVIDIA, 0x28e0), "nvidia", "enabled", "auto", None); d }] {
            let g = SystemCards::with(pc.root().to_path_buf(), Arc::new(pc.cards()), Box::new(Broken)).read_at(0);
            let g = g.iter().find(|g| g.kind == GpuKind::Discrete).unwrap();
            assert_eq!((g.name.as_str(), g.missing.as_deref()), ("NVIDIA GeForce RTX 4060 Max-Q / Mobile", Some("Lunaris gets no readings from this card.")));
        }
    }
}
