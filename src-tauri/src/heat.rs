//! How hot a part may get: the most its maker built it for, and the alert levels that follow from it. Pure rules, and a
//! small book of the limits that were found (memory only).

use crate::alerts::{Kind, Level, Metric};
use crate::config::{AlertConfig, Threshold};
use crate::heatwatch::Work;
use crate::sample::gpu::GpuKind;
use crate::sample::Sample;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock};

/// What a part is built for, in °C: the most it may run at, and the heat its maker calls critical (if known).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Limit {
    pub max: f32,
    pub critical: Option<f32>,
    /// A card's driver holds it at this heat by slowing it down, below `max`.
    pub held: Option<f32>,
    /// The sensor reads higher than the part is (see `amd_reads_high`), so `max` is right for judging a reading and is
    /// not what the part is built for.
    pub reads_high: bool,
}

/// A limit outside these is a sensor's nonsense (some drives say 65261 °C) or stands for something else.
fn plausible(kind: Kind) -> std::ops::RangeInclusive<f32> {
    match kind {
        Kind::DriveHot => 50.0..=100.0,
        Kind::GpuHot => 80.0..=115.0,
        _ => 70.0..=115.0,
    }
}

impl Limit {
    pub fn new(kind: Kind, max: Option<f32>, critical: Option<f32>) -> Option<Limit> {
        let max = max.filter(|m| plausible(kind).contains(m))?;
        Some(Limit { max, critical: critical.filter(|c| *c > max && *c <= max + 30.0), ..Limit::default() })
    }

    /// `at`: where the driver holds a card. One set far lower on purpose is no limit of the card.
    pub fn held_at(self, at: Option<f32>) -> Limit {
        Limit { held: at.filter(|a| (70.0..self.max).contains(a)), ..self }
    }
}

/// One of a card's further sensors, with its own limit: an AMD card is held back by its hottest spot or its memory while
/// the temperature everyone looks at is still fine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub name: &'static str,
    pub value: f32,
    pub limit: Limit,
}

/// What a card's driver says about its heat besides the temperature.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CardHeat {
    pub limit: Option<Limit>,
    pub spots: Vec<Spot>,
}

/// The highest temperature AMD builds a Ryzen for ("Max. Operating Temperature (Tjmax)"), by its name in
/// `/proc/cpuinfo`: AMD's driver does not say it, Intel's does. From AMD's own list of processors,
/// amd.com/en/products/specifications/processors.html, read in December 2026. A name that is not in that list has no
/// limit here. It is the limit on the scale the driver reads: the first Threadrippers (68 °C in the list) and the 2700X
/// (85 °C) report 27 and 10 °C more than they are, so both read 95 at their limit.
pub fn amd_max_c(model: &str) -> Option<f32> {
    let model = model.to_ascii_uppercase();
    let rest = model.split("RYZEN").nth(1)?;
    let word = rest.split_whitespace().find(|w| w.len() >= 3 && w.as_bytes()[..3].iter().all(u8::is_ascii_digit))?;
    let digits = word.bytes().take_while(u8::is_ascii_digit).count();
    let (n, tail) = (word[..digits].parse::<u32>().ok()?, &word[digits..]);
    let desktop_graphics = matches!(tail, "G" | "GE");
    let pro = rest.split_whitespace().any(|w| w == "PRO");
    let mobile = matches!(tail, "U" | "C" | "H" | "HS" | "HX" | "HX3D");
    if rest.contains("THREADRIPPER") {
        return (n >= 1000).then_some(if n / 100 == 39 && tail == "WX" { 90.0 } else { 95.0 });
    }
    if rest.trim_start().starts_with("AI") {
        return (300..500).contains(&n).then_some(if desktop_graphics { 95.0 } else { 100.0 });
    }
    Some(match (n / 1000, n) {
        (0, 110 | 130 | 150 | 160 | 170) => 95.0,
        (0, 126 | 156 | 200..=299 | 439 | 449) => 100.0,
        (1 | 2, _) => 95.0,
        (3, _) if matches!(word, "3100" | "3300X") => return None,
        (3, 3250) if tail == "U" => 95.0,
        (3, 3300 | 3500 | 3700) if tail == "U" && pro => 95.0,
        (3 | 4, _) if mobile => 105.0,
        (3 | 4, _) => 95.0,
        (5, 5125 | 5425 | 5475 | 5625 | 5675 | 5825 | 5875) => 95.0,
        (5, _) if mobile => 105.0,
        (5, _) => match word {
            "5950X" | "5900X" | "5900XT" | "5800X" | "5800XT" | "5800X3D" | "5700X" | "5700X3D" | "5600" | "5600X3D" | "5500X3D" | "5500" => 90.0,
            _ => 95.0,
        },
        (6, _) => 95.0,
        (7 | 9, _) if tail == "X3D" && n / 1000 == 7 || word == "7945HX3D" => 89.0,
        (7 | 9, _) if matches!(tail, "HX" | "HX3D") => 100.0,
        // The third digit says which design a mobile 7000 is.
        (7, _) if mobile => match n / 10 % 10 {
            3 => 95.0,
            4 => 100.0,
            _ => return None,
        },
        (8, _) if mobile => 100.0,
        (7..=9, _) => 95.0,
        _ => return None,
    })
}

/// The processors whose sensor reads 10 to 27 °C more than they are, on purpose: the list in the kernel's own driver
/// (`tctl_offset_table` in drivers/hwmon/k10temp.c).
fn amd_reads_high(model: &str) -> bool {
    let model = model.to_ascii_uppercase();
    ["1600X", "1700X", "1800X", "2700X", "THREADRIPPER 19", "THREADRIPPER 29"].iter().any(|m| model.contains(m))
}

/// The processor's limit: what its own sensor calls critical, else the maker's published one.
pub fn cpu_limit(root: &Path) -> Option<Limit> {
    let model = crate::sample::cpu::cpu_model(root);
    Limit::new(Kind::CpuHot, crate::sample::hwmon::cpu_crit_c(root), None)
        .or_else(|| Limit::new(Kind::CpuHot, amd_max_c(&model), None).map(|l| Limit { reads_high: amd_reads_high(&model), ..l }))
}

/// The levels a part is judged by. The rule: as Lunaris always did ("worth a look" at 85, "not good" at 95; cards and drives
/// have their own), only lower where the part's own limit is lower: a level above the heat it holds itself at would never be
/// reached. Never higher by itself: what a computer reaches every day may still be a cooler that is failing slowly, so only
/// its owner raises a level (in Settings).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lines {
    pub notice: f64,
    pub alarm: f64,
    /// The same without the owner's own numbers.
    pub hot: f64,
    pub very_hot: f64,
    /// At its limit: a chip that holds itself there reads a degree or two less.
    pub at: Option<f64>,
}

pub fn lines(kind: Kind, t: &Threshold, known: &Known) -> Lines {
    let d = default_of(kind);
    let max = known.limit.map(|l| f64::from(l.max));
    let hot = known.limit.and_then(|l| l.held).map(f64::from).or(max).map_or(d.notice, |m| d.notice.min(m));
    let very_hot = max.map_or(d.alarm, |m| d.alarm.min(m));
    let [notice, alarm] = automatic(kind, t);
    let alarm = if alarm { very_hot } else { t.alarm };
    // "Worth a look" is never above "not good": it gives way downwards, so that nothing is told later than chosen.
    let notice = if notice { hot } else { t.notice }.min(alarm);
    Lines { notice, alarm, hot, very_hot, at: max.map(|m| m - 2.0) }
}

fn default_of(kind: Kind) -> Threshold {
    let d = AlertConfig::default();
    match kind {
        Kind::GpuHot => d.gpu_temp,
        Kind::DriveHot => d.drive_temp,
        _ => d.cpu_temp,
    }
}

/// For "worth a look" and "not good": whether nobody chose the number. Then it follows the part.
pub fn automatic(kind: Kind, t: &Threshold) -> [bool; 2] {
    let d = default_of(kind);
    [!t.own_notice && t.notice == d.notice, !t.own_alarm && t.alarm == d.alarm]
}

/// The levels in use: the owner's, else what follows from the part.
pub fn in_use(kind: Kind, t: &Threshold, known: &Known) -> Threshold {
    let l = lines(kind, t, known);
    Threshold { notice: l.notice, alarm: l.alarm, ..t.clone() }
}

/// What is known of a part besides its temperature.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Known {
    pub limit: Option<Limit>,
    pub work: Work,
    pub spots: [Option<Spot>; 2],
}

/// Why a level was reached.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Why {
    /// Over the level.
    Level,
    /// It got this hot from `from` °C within three minutes, without more work to do.
    Jump { from: f64 },
    /// With little to do.
    Idle,
    /// Another sensor of the card: its name, its reading and its limit.
    Spot(&'static str, f32, f32),
}

/// A limit in whole degrees, as every temperature is shown: some drives name 81.85, which is 355 kelvin.
fn deg(c: f32) -> String {
    format!("{c:.0}")
}

/// What a heat alert says: only what is known, and what helps.
pub fn body(kind: Kind, level: Level, why: Why, value: f64, t: &Threshold, known: &Known) -> String {
    let part = part_name(kind);
    let drive = kind == Kind::DriveHot;
    let l = lines(kind, t, known);
    // A sensor that reads high says nothing about what the part is built for.
    let built = known.limit.filter(|m| !m.reads_high).map(|m| format!("This {part} is built for up to {} °C.", deg(m.max)));
    // From two degrees below its limit on. "At" it is said of what is shown as the same number.
    let near = |value: f64, limit: f32| if value >= f64::from(limit) - 0.5 { "at" } else { "close to" };
    let at_limit = known.limit.filter(|_| l.at.is_some_and(|a| value >= a) && !drive).map(|m| format!("{} its limit of {} °C", near(value, m.max), deg(m.max)));
    let slowed = at_limit.as_ref().map(|at| if at.starts_with("at") { format!("It is {at} and slows itself down to stay there.") } else { format!("It is {at}, where it slows itself down.") });
    let check = match kind {
        Kind::DriveHot => "Give it a rest and check that air can reach it.",
        Kind::GpuHot => "Check for dust and that its fans are running.",
        _ => "Check for dust and that its fan or pump is running.",
    };
    let often = format!("If this happens often, {}{}", check[..1].to_lowercase(), &check[1..]);
    match (why, level) {
        (Why::Level, l) if !automatic(kind, t)[l as usize] => {
            let from = if l == Level::Notice { t.notice } else { t.alarm };
            [Some(format!("You asked to be told from {from} °C.")), built].into_iter().flatten().collect::<Vec<_>>().join(" ")
        }
        (Why::Level, Level::Notice) if drive => [built, Some("More air around it would help.".into())].into_iter().flatten().collect::<Vec<_>>().join(" "),
        (Why::Level, Level::Notice) => {
            let held = known.limit.and_then(|m| m.held).filter(|h| (f64::from(*h) - value).abs() <= 2.0);
            let slows = match (held, slowed) {
                (Some(h), _) => format!("It slows itself down to stay at about {} °C. ", deg(h)),
                (_, Some(s)) => format!("{s} "),
                _ => String::new(),
            };
            format!("{slows}{often}")
        }
        (Why::Level, Level::Alarm) => {
            let what = match (known.limit, slowed) {
                (Some(m), _) if value >= f64::from(m.max) + 1.0 && !m.reads_high => format!("That is hotter than the {} °C it is built for.", deg(m.max)),
                (_, Some(s)) => s,
                _ if drive && built.is_some() => built.unwrap_or_default(),
                _ => format!("That is very hot for most {part}s."),
            };
            format!("{what} {check}")
        }
        (Why::Jump { from }, _) => format!("It went up from {from:.0} °C within three minutes without more work to do, so its cooling may not keep up. {check}"),
        (Why::Idle, _) => match at_limit {
            Some(at) => format!("It is {at} with little to do, so its cooling cannot keep up. {check}"),
            None => format!("That is hot for a {part} with little to do. {check}"),
        },
        (Why::Spot(name, is, max), Level::Notice) => {
            let near = near(f64::from(is), max);
            format!("The card's {name} is {near} its limit of {} °C, {} the card slows itself down. {check}", deg(max), if near == "at" { "so" } else { "where" })
        }
        (Why::Spot(name, _, max), Level::Alarm) => format!("The card's {name} is hotter than the {} °C it is built for. {check}", deg(max)),
    }
}

fn part_name(kind: Kind) -> &'static str {
    match kind {
        Kind::GpuHot => "graphics card",
        Kind::DriveHot => "drive",
        _ => "processor",
    }
}

/// A part that named no limit is asked again this often: it may have been asleep, or its driver busy.
const ASK_AGAIN_MS: i64 = 60_000;

/// The answer to "what is this part built for", and when it was asked.
#[derive(Clone, Copy)]
struct Asked {
    limit: Option<Limit>,
    at_ms: i64,
}

/// The limits by the name of the part.
#[derive(Default)]
pub struct Limits(BTreeMap<String, Asked>);

impl Limits {
    /// Asks for the limit of a part that has none yet, at most once a minute.
    pub fn learn(&mut self, name: &str, now_ms: i64, ask: impl FnOnce() -> Option<Limit>) {
        if self.0.get(name).is_none_or(|a| a.limit.is_none() && !(a.at_ms..a.at_ms + ASK_AGAIN_MS).contains(&now_ms)) {
            self.0.insert(name.to_string(), Asked { limit: ask(), at_ms: now_ms });
        }
    }

    pub fn get(&self, name: &str) -> Option<Limit> {
        self.0.get(name)?.limit
    }

    /// The same card under another name.
    pub fn also_called(&mut self, name: &str, new: &str) {
        if let Some(a) = self.0.get(name).copied() {
            self.0.insert(new.to_string(), a);
        }
    }
}

/// The limits that were found.
#[derive(Default)]
pub struct Book {
    cpu: OnceLock<Option<Limit>>,
    /// By the name the alerts use for the part (without the number of a second card of the same name).
    gpus: Mutex<BTreeMap<String, CardHeat>>,
    drives: Mutex<Limits>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The card History, the Overview and the learned temperatures follow.
pub(crate) fn main_card(sample: &Sample) -> Option<&crate::sample::gpu::Gpu> {
    sample.gpus.iter().find(|g| g.kind == GpuKind::Discrete).or_else(|| sample.gpus.first())
}

/// How many threads' worth of work the processor does.
fn threads(s: &Sample) -> f32 {
    s.cpu.per_thread.iter().sum::<f32>() / 100.0
}

impl Book {
    pub fn set_cpu(&self, limit: Option<Limit>) {
        let _ = self.cpu.set(limit);
    }

    pub fn cpu(&self) -> Option<Limit> {
        self.cpu.get().copied().flatten()
    }

    /// Called with every sample. `gpu` answers from what was read with the temperatures and asks no card.
    pub fn learn(&self, sample: &Sample, gpu: impl Fn(&str) -> CardHeat, drive: impl Fn(&str) -> Option<Limit>) {
        let mut gpus = lock(&self.gpus);
        for g in sample.gpus.iter().filter(|g| g.temp_c.is_some()) {
            let mut heat = gpu(&g.name);
            // Built into the processor: the same piece of silicon.
            heat.limit = heat.limit.or_else(|| self.cpu().filter(|_| g.kind == GpuKind::Integrated));
            gpus.insert(g.name.clone(), heat);
        }
        let mut drives = lock(&self.drives);
        for d in sample.drives.iter().filter(|d| d.temp_c.is_some()) {
            drives.learn(&crate::alerts::drive_subject(d), sample.t_ms, || d.disk.as_deref().and_then(&drive));
        }
    }

    fn known_cpu(&self, sample: Option<&Sample>) -> Known {
        let work = sample.map(|s| Work {
            threads: Some(threads(s)),
            busiest: s.cpu.per_thread.iter().copied().reduce(f32::max),
            card: s.gpus.iter().filter(|g| g.kind == GpuKind::Integrated).filter_map(|g| g.load_pct).reduce(f32::max),
            watts: None,
        });
        Known { limit: self.cpu(), work: work.unwrap_or_default(), ..Known::default() }
    }

    /// `subject`: the name the alerts use, with the number of a second card of the same name.
    fn known_card(&self, sample: &Sample, subject: &str) -> Known {
        let name = subject.rsplit_once(" #").map_or(subject, |x| x.0);
        let heat = lock(&self.gpus).get(name).cloned().unwrap_or_default();
        // Two of the same name: which of them has little to do is not told apart here.
        let only = sample.gpus.iter().filter(|g| g.name == name).count() == 1;
        let g = sample.gpus.iter().find(|g| g.name == name).filter(|_| only);
        let work = Work { threads: Some(threads(sample)), busiest: sample.cpu.per_thread.iter().copied().reduce(f32::max), card: g.and_then(|g| g.load_pct), watts: g.and_then(|g| g.watts) };
        let hottest = |spot: &str| heat.spots.iter().filter(|s| s.name == spot && subject == name).copied().reduce(|a, b| if b.value > a.value { b } else { a });
        Known { limit: heat.limit, work, spots: [hottest(HOT_SPOT), hottest(CARD_MEMORY)] }
    }

    fn known_drive(&self, subject: &str) -> Known {
        Known { limit: lock(&self.drives).get(subject), ..Known::default() }
    }

    /// Adds to each heat reading what is known of its part.
    pub fn fill(&self, metrics: &mut [Metric], sample: &Sample) {
        for m in metrics {
            m.known = match m.kind {
                Kind::CpuHot => self.known_cpu(Some(sample)),
                Kind::GpuHot => self.known_card(sample, &m.subject),
                Kind::DriveHot => self.known_drive(&m.subject),
                _ => Known::default(),
            };
        }
    }
}

/// The names of a card's further sensors, as they are said.
pub const HOT_SPOT: &str = "hottest spot";
pub const CARD_MEMORY: &str = "memory";

/// One row of heat levels, for the window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub enabled: bool,
    pub notice: f64,
    pub alarm: f64,
    /// Neither number was set by the owner.
    pub automatic: bool,
    /// The numbers "automatic" is saved as, in the settings file every version reads: what Lunaris came with.
    pub came_with: [f64; 2],
    /// Where the levels come from, in a sentence; empty for a part this computer does not have.
    pub text: String,
}

/// The levels in use for the parts the window shows (the processor, the main graphics card, the main drive), and the alerts
/// that hold right now: the chips and the mini window show these and judge nothing themselves.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rows {
    pub cpu_temp: Row,
    pub gpu_temp: Row,
    pub drive_temp: Row,
    pub now: Now,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Now {
    pub cpu: Option<Level>,
    pub gpu: Option<Level>,
    /// Of every part together, each drive and each card included.
    pub worst: Option<Level>,
}

/// `known`: of every part of the kind; the first one is the one the window shows.
fn row(kind: Kind, t: &Threshold, known: &[Known]) -> Row {
    let first = known.first().copied().unwrap_or_default();
    let l = lines(kind, t, &first);
    let part = part_name(kind);
    let limits: Vec<f32> = known.iter().filter_map(|k| k.limit).filter(|m| !m.reads_high).map(|m| m.max).collect();
    let (low, high) = limits.iter().fold((f32::MAX, f32::MIN), |(l, h), m| (l.min(*m), h.max(*m)));
    let high_word = deg(high);
    let built = match (known.len(), limits.len()) {
        (0, _) => String::new(),
        (_, 0) if known.iter().any(|k| k.limit.is_some()) => String::new(),
        (_, 0) => format!("how hot this {part} may get is not known"),
        (1, _) => format!("this {part} is built for up to {high_word} °C"),
        (all, n) if n < all => format!("each {part} by its own limit where it is known (up to {high_word} °C)"),
        _ if low == high => format!("your {part}s are built for up to {high_word} °C"),
        _ => format!("each {part} by its own limit, {} to {high_word} °C", deg(low)),
    };
    let own = automatic(kind, t).map(|a| !a);
    let text = match own {
        _ if known.is_empty() => String::new(),
        [false, false] if built.is_empty() => "Automatic.".into(),
        [false, false] => format!("Automatic: {built}."),
        [true, true] if known.len() == 1 && limits.len() == 1 => format!("Set by you. T{}.", &built[1..]),
        [true, true] => "Set by you.".into(),
        [true, false] => "\"Worth a look\" is set by you, \"Not good\" is automatic.".into(),
        [false, true] => "\"Not good\" is set by you, \"Worth a look\" is automatic.".into(),
    };
    let d = default_of(kind);
    // Shown as whole numbers, a level never lower than it is.
    let shown = |v: f64, own: bool| if own || kind == Kind::DriveHot { v } else { v.ceil() };
    Row { enabled: t.enabled, notice: shown(l.notice, own[0]), alarm: shown(l.alarm, own[1]), automatic: own == [false; 2], came_with: [d.notice, d.alarm], text }
}

pub fn rows(book: &Book, sample: Option<&Sample>, a: &AlertConfig, active: &[crate::alerts::ActiveAlert]) -> Rows {
    let mut names: Vec<&str> = sample.iter().flat_map(|s| &s.gpus).filter(|g| g.temp_c.is_some()).map(|g| g.name.as_str()).collect();
    let main = sample.and_then(main_card).map(|g| g.name.as_str());
    names.sort_by_key(|n| Some(*n) != main);
    let cards: Vec<Known> = sample.map(|s| names.iter().map(|n| book.known_card(s, n)).collect()).unwrap_or_default();
    let mut warm: Vec<&crate::sample::disks::Drive> = sample.iter().flat_map(|s| &s.drives).filter(|d| d.temp_c.is_some()).collect();
    warm.sort_by_key(|d| d.mount != Path::new("/"));
    let mut disks: Vec<String> = Vec::new();
    for name in warm.iter().map(|d| crate::alerts::drive_subject(d)) {
        if !disks.contains(&name) {
            disks.push(name);
        }
    }
    let disks: Vec<Known> = disks.iter().map(|d| book.known_drive(d)).collect();
    let hot = |of: &dyn Fn(&crate::alerts::ActiveAlert) -> bool| active.iter().filter(|a| of(a)).map(|a| a.level).reduce(|a, b| if b > a { b } else { a });
    let same_card = |subject: &str| main.is_some_and(|m| subject == m || subject.strip_prefix(m).is_some_and(|rest| rest.starts_with(" #")));
    Rows {
        cpu_temp: row(Kind::CpuHot, &a.cpu_temp, &[book.known_cpu(sample)]),
        gpu_temp: row(Kind::GpuHot, &a.gpu_temp, &cards),
        drive_temp: row(Kind::DriveHot, &a.drive_temp, &disks),
        now: Now {
            cpu: hot(&|a| a.kind == Kind::CpuHot),
            gpu: hot(&|a| a.kind == Kind::GpuHot && same_card(&a.subject)),
            worst: hot(&|a| matches!(a.kind, Kind::CpuHot | Kind::GpuHot | Kind::DriveHot)),
        },
    }
}

/// The settings with the levels in use for the processor and the main graphics card, for everything that judges by them.
pub fn in_use_now(book: &Book, sample: Option<&Sample>, a: &AlertConfig) -> AlertConfig {
    let card = sample.and_then(|s| Some(book.known_card(s, &main_card(s)?.name))).unwrap_or_default();
    AlertConfig { cpu_temp: in_use(Kind::CpuHot, &a.cpu_temp, &book.known_cpu(sample)), gpu_temp: in_use(Kind::GpuHot, &a.gpu_temp, &card), ..a.clone() }
}

#[cfg(test)]
#[path = "heat_tests.rs"]
mod tests;
