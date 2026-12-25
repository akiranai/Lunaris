//! The alert rule engine: a pure state machine. It is fed readings with the
//! time they were taken and says which alerts have just fired. It reads no
//! clock and touches no files.

use crate::config::{AlertConfig, Threshold};
use crate::heat::{self, Known, Why};
use crate::heatwatch::Track;
use crate::sample::Sample;
use serde::{Deserialize, Serialize};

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
    /// The computer's own battery runs low (raised by `lowbattery`, never by the engine).
    LaptopBattery,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Hash, Debug, Serialize, Deserialize)]
pub enum Level {
    Notice,
    Alarm,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Metric {
    pub kind: Kind,
    pub subject: String,
    pub value: f64,
    /// Of a temperature: what else is known of the part (see `heat`).
    pub known: Known,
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

/// The name a drive's temperature goes by: its model and its disk.
pub fn drive_subject(d: &crate::sample::disks::Drive) -> String {
    let disk = d.disk.as_ref().unwrap_or(&d.device);
    match &d.model {
        Some(m) => format!("{m} ({disk})"),
        None => disk.clone(),
    }
}

/// The readings the engine watches, taken from one sample.
pub fn metrics(sample: &Sample) -> Vec<Metric> {
    let mut out = Vec::new();
    let mut push = |kind, subject: String, value: f64| out.push(Metric { kind, subject, value, known: Known::default() });
    let mut hot: Vec<String> = Vec::new();
    for d in &sample.drives {
        let mount = d.mount.to_string_lossy().into_owned();
        if let Some(p) = d.used_pct() {
            push(Kind::DiskFull, mount, p);
        }
        if let Some(t) = d.temp_c {
            let subject = drive_subject(d);
            // Two folders on one drive share its temperature: that is one part getting warm.
            if hot.contains(&subject) {
                continue;
            }
            hot.push(subject.clone());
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
        Kind::Crash | Kind::Health | Kind::AfterUpdate | Kind::LaptopBattery => return None,
    };
    t.enabled.then_some(t)
}

/// How far below its level a reading must fall before that level can fire again.
fn margin(kind: Kind) -> f64 {
    match kind {
        Kind::DiskFull | Kind::MemoryFull => 2.0,
        _ => 3.0,
    }
}

/// Whether a drive or the memory has room again by this reading: clearly below its "worth a look". None in between, and for
/// everything else.
pub fn has_room(kind: Kind, value: f64, cfg: &AlertConfig) -> Option<bool> {
    let full = match kind {
        Kind::DiskFull => cfg.disk.notice,
        Kind::MemoryFull => cfg.memory.notice,
        _ => return None,
    };
    if value < full - margin(kind) { Some(true) } else { (value >= full).then_some(false) }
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
        // What to say about heat depends on what is known of the part (`heat::body`).
        Kind::CpuHot => (format!("Processor is running hot — {v} °C"), String::new()),
        Kind::GpuHot => (format!("Graphics card is running hot — {v} °C"), String::new()),
        Kind::DriveHot => (format!("{name} is running hot — {v} °C"), String::new()),
        Kind::MemoryFull => (
            format!("Memory is nearly full — {v}%"),
            if bad { "Almost all memory is in use; close some programs to avoid slowdowns." } else { "Memory use is high; closing unused programs would help." }.into(),
        ),
        Kind::Crash => (format!("{subject} crashed"), "A program stopped unexpectedly.".into()),
        Kind::Health => (format!("{subject}: its health got worse"), "The Drives page has the numbers.".into()),
        Kind::AfterUpdate => (subject.to_string(), "It was not failing before the update. The Problems page has the details.".into()),
        Kind::LaptopBattery => (format!("The laptop battery is at {v}%"), "Plug in the charger soon.".into()),
    }
}

/// A reading not seen for longer than this restarts its hold timers: half a minute, and the five seconds between two readings.
pub const SAMPLING_GAP_MS: i64 = 35_000;
/// Heat and memory go up and down all evening. The same level of the same part is told again only after this much
/// time in a row below it (a short pause counts as neither warm nor cool; after one of more than 45 minutes a first
/// reading below it is enough) ...
const COOL_MS: i64 = 10 * 60_000;
/// ... and never sooner than this after the last time.
const AGAIN_MS: i64 = 45 * 60_000;
/// "Worth a look" for the same heat comes less often than that: compiling or playing all day is the same news every time.
/// Never held back by this: "not good", heat for another reason than its level, a level the owner chose, and heat that is
/// this much above all there was after the last message (a build in the morning says nothing about a fan that dies later).
const SAME_HEAT_MS: i64 = 4 * 3_600_000;
const HOTTER_C: f64 = 3.0;

pub fn is_heat(kind: Kind) -> bool {
    matches!(kind, Kind::CpuHot | Kind::GpuHot | Kind::DriveHot)
}

/// Whether a kind follows the two rules above; a full drive is told again as soon as it was cleared and fills up.
fn wavers(kind: Kind) -> bool {
    matches!(kind, Kind::CpuHot | Kind::GpuHot | Kind::DriveHot | Kind::MemoryFull)
}

/// What is remembered of a part's heat when Lunaris is closed or the part is gone for a while: as much of its `Entry` as
/// the rules above need. Times in milliseconds since 1970.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    fired: [bool; 2],
    cool: [Option<i64>; 2],
    sent: [Option<i64>; 2],
    most: f64,
    told_spot: bool,
    spot: Option<i64>,
    own: Option<i64>,
    /// When this was noted: nothing is known of the time since.
    pub seen: i64,
}

impl Kept {
    /// The same but for what changes with every reading.
    pub fn says_the_same(&self, o: &Kept) -> bool {
        (self.fired, self.sent, self.told_spot, self.spot, self.own) == (o.fired, o.sent, o.told_spot, o.spot, o.own)
    }

    /// Heat that was told and has not cooled down yet.
    pub fn goes_on(&self) -> bool {
        self.fired[0] || self.fired[1]
    }

    /// The PC was started again: "not good" is news once more (it may have switched itself off from the heat).
    pub fn pc_started(&mut self) {
        (self.fired[1], self.sent[1]) = (false, None);
    }

    /// Whether a rule can still ask for it.
    pub fn matters(&self, now_ms: i64) -> bool {
        self.sent.into_iter().chain([self.spot, self.own, Some(self.seen)]).flatten().any(|t| (0..SAME_HEAT_MS).contains(&now_ms.saturating_sub(t)))
    }

    /// The clock was set back by this much.
    pub fn shift(&mut self, by_ms: i64) {
        self.sent.iter_mut().chain([&mut self.spot, &mut self.own]).flatten().for_each(|t| *t = t.saturating_add(by_ms));
        self.seen = self.seen.saturating_add(by_ms);
    }
}

/// What the engine asks before it announces something, because it does not know it itself.
pub struct Past<'a> {
    /// Whether an alert that is due has to wait all the same (see `told`; asked last, so what is not held is announced).
    pub held: &'a dyn Fn(&Metric, Level) -> bool,
    /// What was kept of this part's heat, for a part that is new to the engine.
    pub kept: &'a dyn Fn(&Metric) -> Option<Kept>,
}

struct Entry {
    kind: Kind,
    subject: String,
    value: f64,
    notice_since: Option<i64>,
    alarm_since: Option<i64>,
    /// For "worth a look" and "not good" (as `Level` counts them): announced since the reading last dropped back,
    fired: [bool; 2],
    /// how long the readings have been below it in a row (None: the last one was not),
    cool: [Option<i64>; 2],
    /// and when it was last announced.
    sent: [Option<i64>; 2],
    /// The most heat that lasted since "worth a look" was last told, until it cooled down; the half minute that is being
    /// looked at (since when, and its lowest reading); and since when it has been clearly hotter than that.
    most: f64,
    half_minute: Option<(i64, f64)>,
    hotter_since: Option<i64>,
    /// "Worth a look" was told for another sensor of the card, not for its own heat; and when each was last told.
    told_spot: bool,
    spot: Option<i64>,
    own: Option<i64>,
    /// Level the reading currently qualifies for (held long enough).
    reached: Option<Level>,
    /// What a temperature says over time besides its level.
    track: Track,
    last_seen: i64,
    /// How long the part has had no reading while others were taken.
    gone: i64,
    /// As it was before each level was last announced, until it is known whether that appeared (`Engine::settled`).
    before: [Option<Kept>; 2],
}

impl Entry {
    fn new(kind: Kind, subject: String, value: f64, now_ms: i64) -> Entry {
        Entry { kind, subject, value, notice_since: None, alarm_since: None, fired: [false; 2], cool: [None; 2], sent: [None; 2], most: f64::MIN, half_minute: None, hotter_since: None, told_spot: false, spot: None, own: None, reached: None, track: Track::default(), last_seen: now_ms, gone: 0, before: [None; 2] }
    }

    fn kept(&self, now_ms: i64) -> Kept {
        Kept { fired: self.fired, cool: self.cool, sent: self.sent, most: self.most.max(-1000.0), told_spot: self.told_spot, spot: self.spot, own: self.own, seen: now_ms }
    }

    fn take_back(&mut self, k: &Kept) {
        (self.fired, self.sent, self.most, self.told_spot, self.spot, self.own) = (k.fired, k.sent, k.most, k.told_spot, k.spot, k.own);
    }

    /// Goes on from what was kept. Nobody looked meanwhile, so it may have been cool all that time, and it counts as if:
    /// the pause then holds nothing back that would have been told without it. (With less than ten such minutes and
    /// a hot reading now it is the same heat.)
    fn go_on(&mut self, k: &Kept, now_ms: i64) {
        let past = |t: Option<i64>| t.filter(|t| (0..=now_ms).contains(t));
        let away = past(Some(k.seen)).map_or(COOL_MS, |t| now_ms - t);
        self.take_back(&Kept { sent: k.sent.map(past), spot: past(k.spot), own: past(k.own), ..*k });
        for i in 0..2 {
            let cool = k.cool[i].unwrap_or(0).max(0).saturating_add(away);
            self.cool[i] = Some(cool);
            self.fired[i] &= cool < COOL_MS;
        }
    }
}

#[derive(Default)]
pub struct Engine {
    entries: Vec<Entry>,
    last_step: Option<i64>,
}

impl Engine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn step(&mut self, now_ms: i64, m: &[Metric], cfg: &AlertConfig) -> Vec<AlertEvent> {
        self.step_with(now_ms, m, cfg, false)
    }

    /// While `muted` nothing is announced and nothing counts as announced: what is still true when the mute ends is
    /// told then, once.
    pub fn step_with(&mut self, now_ms: i64, m: &[Metric], cfg: &AlertConfig, muted: bool) -> Vec<AlertEvent> {
        self.step_after(now_ms, m, cfg, muted, &Past { held: &|_, _| false, kept: &|_| None })
    }

    /// The same with what is known from before. What it announces counts as told until `settled` says otherwise.
    pub fn step_after(&mut self, now_ms: i64, m: &[Metric], cfg: &AlertConfig, muted: bool, past: &Past) -> Vec<AlertEvent> {
        let since_last = now_ms.saturating_sub(self.last_step.replace(now_ms).unwrap_or(now_ms)).max(0);
        let awake = if since_last > SAMPLING_GAP_MS { 0 } else { since_last };
        // Forget disabled kinds and subjects that are no longer reported, silently. Heat that was just announced is
        // remembered a while longer, so that a sensor that misses a reading does not repeat it.
        self.entries.retain_mut(|e| {
            // The clock was set back: a time that now lies ahead counts as this moment.
            for t in [&mut e.notice_since, &mut e.alarm_since, &mut e.hotter_since, &mut e.spot, &mut e.own].into_iter().chain(&mut e.sent).flatten() {
                *t = (*t).min(now_ms);
            }
            let watched = threshold(e.kind, cfg).is_some();
            if watched && m.iter().any(|x| x.kind == e.kind && x.subject == e.subject) {
                return true;
            }
            // One missed reading ends nothing: every count goes on with the next one.
            if watched && wavers(e.kind) && (0..=SAMPLING_GAP_MS).contains(&(now_ms - e.last_seen)) {
                e.gone += awake;
                return true;
            }
            (e.notice_since, e.alarm_since, e.hotter_since, e.half_minute, e.reached, e.track) = (None, None, None, None, None, Track::default());
            e.gone += awake;
            if !wavers(e.kind) || !e.sent.iter().flatten().any(|&t| now_ms - t < AGAIN_MS || e.gone < COOL_MS) {
                // A new start, except that its mild heat is not told again so soon.
                (e.fired, e.cool, e.sent[1]) = ([false; 2], [None; 2], None);
                return is_heat(e.kind) && e.sent[0].is_some_and(|t| now_ms - t < SAME_HEAT_MS);
            }
            true
        });

        let mut events = Vec::new();
        for x in m {
            let Some(t) = threshold(x.kind, cfg) else { continue };
            let idx = match self.entries.iter().position(|e| e.kind == x.kind && e.subject == x.subject) {
                Some(i) => i,
                None => {
                    let mut e = Entry::new(x.kind, x.subject.clone(), x.value, now_ms);
                    if let Some(k) = is_heat(x.kind).then(|| (past.kept)(x)).flatten() {
                        e.go_on(&k, now_ms);
                    }
                    self.entries.push(e);
                    self.entries.len() - 1
                }
            };
            let e = &mut self.entries[idx];
            e.gone = 0;
            let passed = now_ms - e.last_seen.min(now_ms);
            if passed > SAMPLING_GAP_MS {
                // Sampling paused: the old timers prove nothing about the pause.
                (e.notice_since, e.alarm_since, e.hotter_since, e.half_minute, e.track) = (None, None, None, None, Track::default());
            }
            if now_ms < e.last_seen {
                e.track = Track::default();
            }
            e.last_seen = now_ms;
            e.value = x.value;
            let wavers = wavers(x.kind);
            let heat = is_heat(x.kind).then(|| heat::lines(x.kind, t, &x.known));
            let (notice, alarm) = heat.map_or((t.notice, t.alarm), |l| (l.notice, l.alarm));
            e.notice_since = if x.value >= notice { e.notice_since.or(Some(now_ms)) } else { None };
            e.alarm_since = if x.value >= alarm { e.alarm_since.or(Some(now_ms)) } else { None };
            // A full drive has one line to drop below, for both levels.
            let floor = [notice, if wavers { alarm } else { notice }];
            let (cool_ms, again_ms) = if wavers { (COOL_MS, AGAIN_MS) } else { (0, 0) };
            // Hot for another reason than its level: that has not cooled down either.
            let still = [Level::Notice, Level::Alarm].map(|l| wavers && e.reached.is_some_and(|r| r >= l));
            for (i, limit) in floor.into_iter().enumerate() {
                // A short pause adds nothing; after a long one the count starts again.
                let before = e.cool[i].filter(|_| passed <= AGAIN_MS);
                let more = if passed > SAMPLING_GAP_MS { 0 } else { passed };
                e.cool[i] = (x.value < limit - margin(x.kind) && !still[i]).then(|| before.map_or(0, |c| c + more));
                // Below the limit after such a long pause: it cooled down in the meantime.
                let slept = wavers && passed > AGAIN_MS && x.value < limit;
                if slept || e.cool[i].is_some_and(|c| c >= cool_ms) {
                    e.fired[i] = false;
                }
            }
            let hold = (t.hold_secs as i64).saturating_mul(1000);
            let held = |since: Option<i64>| since.is_some_and(|s| now_ms - s >= hold);
            let mut why = [Why::Level; 2];
            let mut over = [held(e.notice_since), held(e.alarm_since)];
            let mut same_heat = false;
            if let Some(l) = &heat {
                let more = e.track.step(now_ms, x.kind, x.value, l, &x.known);
                // A number the owner chose is all there is to that level.
                let auto = heat::automatic(x.kind, t);
                e.hotter_since = if x.value >= e.most + HOTTER_C { e.hotter_since.or(Some(now_ms)) } else { None };
                same_heat = auto[0] && !held(e.hotter_since);
                if e.fired[0] {
                    let (from, low) = e.half_minute.get_or_insert((now_ms, x.value));
                    *low = low.min(x.value);
                    if now_ms - *from >= hold {
                        e.most = e.most.max(*low);
                        e.half_minute = None;
                    }
                }
                for i in 0..2 {
                    if let Some(w) = more[i].filter(|_| auto[i]) {
                        (over[i], why[i]) = (true, w);
                    }
                }
                // What is known to be wrong says more than the number.
                if auto[1] && why[1] == Why::Level && matches!(more[0], Some(Why::Jump { .. } | Why::Idle)) {
                    why[1] = more[0].unwrap_or(Why::Level);
                }
            }
            let within = |t: Option<i64>, long: i64| t.is_some_and(|t| now_ms - t < long);
            let spot_known = within(e.spot, SAME_HEAT_MS);
            // The other sensor of the card was told; the card's own heat is judged by itself, and the first time it is news.
            if spot_known && held(e.notice_since) && matches!(why[0], Why::Spot(..)) {
                why[0] = Why::Level;
            }
            // Also when the spot has cooled again by then.
            if held(e.notice_since) && why[0] == Why::Level && std::mem::take(&mut e.told_spot) {
                (e.fired[0], e.sent[0]) = (false, e.own);
            }
            e.reached = if over[1] { Some(Level::Alarm) } else { over[0].then_some(Level::Notice) };
            let known = match why[0] {
                Why::Level => same_heat && within(e.own, SAME_HEAT_MS),
                Why::Spot(..) => spot_known,
                _ => false,
            };
            let due = |l: Level| !e.fired[l as usize] && !within(e.sent[l as usize], again_ms) && !(known && l == Level::Notice);
            if let Some(level) = e.reached.filter(|&l| !muted && due(l) && !(past.held)(x, l)) {
                e.before[level as usize] = Some(e.kept(now_ms));
                // "Not good" says "worth a look" as well.
                for i in 0..=level as usize {
                    (e.fired[i], e.sent[i]) = (true, Some(now_ms));
                }
                let why = why[level as usize];
                // From the level on: one reading says little about how hot it gets.
                (e.most, e.half_minute, e.hotter_since) = (notice, None, None);
                let spot = matches!(why, Why::Spot(..));
                e.told_spot = spot && level == Level::Notice;
                *if spot { &mut e.spot } else { &mut e.own } = Some(now_ms);
                let (title, mut body) = describe(x.kind, level, &x.subject, if let Why::Spot(_, v, _) = why { f64::from(v) } else { x.value });
                if heat.is_some() {
                    body = heat::body(x.kind, level, why, x.value, t, &x.known);
                }
                events.push(AlertEvent { kind: x.kind, level, subject: x.subject.clone(), value: x.value, title, body });
            }
        }
        events
    }

    /// Whether an alert that was announced has appeared. One that has not counts as never told: it is due again.
    pub fn settled(&mut self, kind: Kind, subject: &str, level: Level, appeared: bool) {
        let Some(e) = self.entries.iter_mut().find(|e| e.kind == kind && e.subject == subject) else { return };
        let Some(b) = e.before[level as usize].take().filter(|_| !appeared) else { return };
        // When something worse went out meanwhile, that stands; should it fail too, this one was not told either.
        if e.sent[level as usize] == Some(b.seen) {
            e.take_back(&b);
        } else if let Some(worse) = e.before[Level::Alarm as usize].as_mut().filter(|w| w.sent[0] == Some(b.seen)) {
            *worse = Kept { cool: worse.cool, seen: worse.seen, ..b };
        }
    }

    /// What has to be remembered of the heat of each part, by kind and name. What may not have appeared yet is not in it.
    pub fn kept(&self, now_ms: i64) -> Vec<(Kind, String, Kept)> {
        let on_its_way = |e: &Entry| e.before[0].or(e.before[1]).map(|b| Kept { cool: e.cool, seen: now_ms, ..b });
        let all = self.entries.iter().filter(|e| is_heat(e.kind)).map(|e| (e.kind, e.subject.clone(), on_its_way(e).unwrap_or_else(|| e.kept(now_ms))));
        all.filter(|(_, _, k)| k.goes_on() || k.sent.iter().chain([&k.spot, &k.own]).flatten().any(|t| now_ms - t < SAME_HEAT_MS)).collect()
    }

    /// The clock was set back by this much: what happened stays as long ago as it was.
    pub fn shift(&mut self, by_ms: i64) {
        self.last_step.iter_mut().for_each(|t| *t += by_ms);
        for e in &mut self.entries {
            [&mut e.notice_since, &mut e.alarm_since, &mut e.hotter_since, &mut e.spot, &mut e.own].into_iter().chain(&mut e.sent).flatten().for_each(|t| *t += by_ms);
            e.half_minute.iter_mut().for_each(|h| h.0 += by_ms);
            e.before.iter_mut().flatten().for_each(|b| b.shift(by_ms));
            e.last_seen += by_ms;
            e.track = Track::default();
        }
    }

    /// Alerts whose condition currently holds, worst first.
    pub fn active(&self) -> Vec<ActiveAlert> {
        let mut v: Vec<ActiveAlert> = self
            .entries
            .iter()
            // A part without a reading is not shown as hot.
            .filter(|e| Some(e.last_seen) == self.last_step)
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
        Metric { kind: Kind::CpuHot, subject: "Processor".into(), value: v, known: Known::default() }
    }
    fn disk(s: &str, v: f64) -> Metric {
        Metric { kind: Kind::DiskFull, subject: s.into(), value: v, known: Known::default() }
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

    const MIN: i64 = 60;

    /// One reading every five seconds from `from` up to `to` (seconds); the alerts as (second, level).
    fn play(e: &mut Engine, from: i64, to: i64, m: impl Fn(i64) -> Metric) -> Vec<(i64, Level)> {
        let mut got = vec![];
        for s in (from..to).step_by(5) {
            got.extend(step(e, s, &[m(s)]).iter().map(|v| (s, v.level)));
        }
        got
    }

    #[test]
    fn a_warm_evening_of_gaming_gives_a_few_alerts_not_twenty() {
        // Three hours between 80 and 90 degrees, around the limit of 85, however slowly it goes up and down.
        for period_min in [2, 3, 5, 8, 12, 20, 30, 45, 50, 60] {
            let mut e = Engine::new();
            let wave = |s: i64| cpu(85.0 + 5.0 * (s as f64 * std::f64::consts::TAU / (period_min * MIN) as f64).sin());
            let got = play(&mut e, 0, 180 * MIN, wave);
            assert!((1..=4).contains(&got.len()), "period {period_min} min: {got:?}");
            assert!(got.iter().all(|g| g.1 == Level::Notice) && got.windows(2).all(|w| w[1].0 - w[0].0 >= 45 * MIN), "{got:?}");
        }
        // The usual evening never stays cool for ten minutes: one alert.
        let mut e = Engine::new();
        assert_eq!(play(&mut e, 0, 180 * MIN, |s| cpu(if s / 60 % 4 < 3 { 88.0 } else { 80.0 })).len(), 1);
    }

    #[test]
    fn ninety_five_degrees_alerts_at_once_in_the_middle_of_that_evening() {
        let mut e = Engine::new();
        let hot_from = 20 * MIN;
        let got = play(&mut e, 0, 60 * MIN, |s| cpu(if s >= hot_from { 95.0 } else { 86.0 }));
        assert_eq!(got, [(30, Level::Notice), (hot_from + 30, Level::Alarm)]);
    }

    #[test]
    fn heat_is_told_again_only_after_ten_cool_minutes_and_not_within_forty_five() {
        let hot_again = |cool_from: i64, cool_to: i64| {
            let mut e = Engine::new();
            play(&mut e, 0, cool_to + 60 * MIN, |s| cpu(if (cool_from..cool_to).contains(&s) { 91.9 } else { 96.0 }))
        };
        assert_eq!(hot_again(60 * MIN, 69 * MIN).len(), 1, "nine cool minutes are too few");
        assert_eq!(hot_again(60 * MIN, 71 * MIN), [(30, Level::Alarm), (71 * MIN + 30, Level::Alarm)]);
        // Cool long enough but soon hot again: told once the forty-five minutes are over, as it is still hot.
        assert_eq!(hot_again(5 * MIN, 16 * MIN), [(30, Level::Alarm), (30 + 45 * MIN, Level::Alarm)]);
        // Within the margin is not cool, and a warm reading starts the ten minutes again.
        let mut e = Engine::new();
        assert_eq!(play(&mut e, 0, 120 * MIN, |s| cpu(if (50 * MIN..70 * MIN).contains(&s) { 92.5 } else { 96.0 })).len(), 1);
        let mut e = Engine::new();
        assert_eq!(play(&mut e, 0, 120 * MIN, |s| cpu(if (50 * MIN..68 * MIN).contains(&s) && s != 59 * MIN { 70.0 } else { 96.0 })).len(), 1);
    }

    #[test]
    fn a_part_built_for_95_has_cooled_down_below_92_and_not_only_below_90() {
        // Two hours of building at 91 °C, and then its pump fails.
        let known = Known { limit: crate::heat::Limit::new(Kind::CpuHot, Some(95.0), None), ..Known::default() };
        let mut e = Engine::new();
        let got = play(&mut e, 0, 150 * MIN, |s| Metric { known, ..cpu(if (5 * MIN..125 * MIN).contains(&s) { 91.0 } else { 95.5 }) });
        assert_eq!(got, [(30, Level::Alarm), (125 * MIN + 30, Level::Alarm)]);
    }

    #[test]
    fn a_second_climb_to_not_good_is_told_again_without_a_cool_evening() {
        // It stays "worth a look" for an hour after the first peak: the second peak is worse again and is told.
        let at = |s: i64| if (5 * MIN..65 * MIN).contains(&s) { 88.0 } else { 96.0 };
        let mut e = Engine::new();
        assert_eq!(play(&mut e, 0, 80 * MIN, |s| cpu(at(s))), [(30, Level::Alarm), (65 * MIN + 30, Level::Alarm)]);
        // A peak every five minutes is one alert, and its milder level is not told on top of it.
        let mut e = Engine::new();
        assert_eq!(play(&mut e, 0, 44 * MIN, |s| cpu(if s / MIN % 5 < 2 { 96.0 } else { 86.0 })), [(30, Level::Alarm)]);
    }

    #[test]
    fn graphics_card_drives_and_memory_follow_the_same_rule() {
        for (kind, warm, cool) in [(Kind::GpuHot, 91.0, 76.0), (Kind::DriveHot, 81.0, 66.0), (Kind::MemoryFull, 91.0, 87.0)] {
            let m = |v: f64| Metric { kind, subject: "Part".into(), value: v, known: Known::default() };
            let mut e = Engine::new();
            assert_eq!(play(&mut e, 0, 180 * MIN, |s| m(if s / MIN % 6 < 4 { warm } else { cool })).len(), 1, "{kind:?}");
            let mut e = Engine::new();
            assert_eq!(play(&mut e, 0, 80 * MIN, |s| m(if (50 * MIN..61 * MIN).contains(&s) { cool } else { warm })).len(), 2, "{kind:?}");
        }
        // Two parts each have their own count.
        let two = |v: f64| [Metric { kind: Kind::GpuHot, subject: "A".into(), value: 85.0, known: Known::default() }, Metric { kind: Kind::GpuHot, subject: "B".into(), value: v, known: Known::default() }];
        let mut e = Engine::new();
        step(&mut e, 0, &two(50.0));
        assert_eq!(step(&mut e, 30, &two(85.0)).len(), 1);
        assert_eq!(step(&mut e, 60, &two(85.0))[0].subject, "B");
    }

    #[test]
    fn a_full_drive_keeps_its_rule() {
        let mut e = Engine::new();
        assert_eq!(step(&mut e, 0, &[disk("/", 91.0)]).len(), 1);
        assert!(step(&mut e, 1, &[disk("/", 89.0)]).is_empty());
        assert!(step(&mut e, 2, &[disk("/", 91.0)]).is_empty(), "within the margin");
        step(&mut e, 3, &[disk("/", 87.9)]);
        assert_eq!(step(&mut e, 4, &[disk("/", 91.0)]).len(), 1, "cleared and full again: told at once");
    }

    #[test]
    fn sleep_is_neither_hot_nor_cool_time() {
        // After a sleep of more than 45 minutes one reading below the limit is enough: this heat is a new one.
        let evening = |more: i64| {
            let mut e = Engine::new();
            let mut n = play(&mut e, 0, 5 * MIN, |_| cpu(86.0)).len();
            n += play(&mut e, 5 * MIN, 11 * MIN, |_| cpu(60.0)).len();
            let wake = 11 * MIN + 8 * 3600;
            n += play(&mut e, wake, wake + more * MIN, |_| cpu(60.0)).len();
            n + play(&mut e, wake + more * MIN, wake + more * MIN + 5 * MIN, |_| cpu(86.0)).len()
        };
        assert_eq!((evening(1), evening(3), evening(11)), (2, 2, 2));
        // 97 °C told, eight hours asleep, nine cool minutes, 97 °C again: told again.
        let mut e = Engine::new();
        assert_eq!(play(&mut e, 0, 5 * MIN, |_| cpu(97.0)).last().map(|g| g.1), Some(Level::Alarm));
        let wake = 5 * MIN + 8 * 3600;
        assert!(play(&mut e, wake, wake + 9 * MIN, |_| cpu(84.0)).is_empty());
        assert_eq!(play(&mut e, wake + 9 * MIN, wake + 14 * MIN, |_| cpu(97.0)).last().map(|g| g.1), Some(Level::Alarm));
        // Only the first reading after it counts that way: hot on waking is the same heat, and then ten cool minutes
        // are needed as always.
        let mut e = Engine::new();
        assert_eq!(play(&mut e, 0, 5 * MIN, |_| cpu(86.0)).len(), 1);
        assert!(play(&mut e, wake, wake + 5 * MIN, |_| cpu(86.0)).is_empty());
        play(&mut e, wake + 5 * MIN, wake + 10 * MIN, |_| cpu(60.0));
        assert!(play(&mut e, wake + 10 * MIN, wake + 15 * MIN, |_| cpu(86.0)).is_empty());
        // Nearly ten cool minutes, forty of sleep, and one cool reading are not ten minutes.
        let mut e = Engine::new();
        assert_eq!(play(&mut e, 0, 5 * MIN, |_| cpu(86.0)).len(), 1);
        play(&mut e, 5 * MIN, 15 * MIN - 10, |_| cpu(60.0));
        step(&mut e, 55 * MIN, &[cpu(60.0)]);
        assert!(play(&mut e, 55 * MIN + 5, 60 * MIN, |_| cpu(86.0)).is_empty());
        // A shorter pause adds nothing and takes nothing away.
        let mut e = Engine::new();
        assert_eq!(play(&mut e, 0, 5 * MIN, |_| cpu(86.0)).len(), 1);
        play(&mut e, 5 * MIN, 11 * MIN, |_| cpu(60.0));
        play(&mut e, 51 * MIN, 56 * MIN, |_| cpu(60.0));
        assert_eq!(play(&mut e, 56 * MIN, 60 * MIN, |_| cpu(96.0)).len(), 1);
        // Hot before and after the sleep: the thirty seconds start again, and it is the same heat, told once.
        let mut e = Engine::new();
        assert!(step(&mut e, 0, &[cpu(86.0)]).is_empty());
        assert!(step(&mut e, 8 * 3600, &[cpu(86.0)]).is_empty());
        assert_eq!(step(&mut e, 8 * 3600 + 30, &[cpu(86.0)]).len(), 1);
        assert!(step(&mut e, 16 * 3600, &[cpu(86.0)]).is_empty() && step(&mut e, 16 * 3600 + 30, &[cpu(86.0)]).is_empty());
    }

    #[test]
    fn a_clock_set_back_silences_nothing_for_longer_than_forty_five_minutes() {
        let day = 86_400;
        let mut e = Engine::new();
        assert_eq!(play(&mut e, 10 * day, 10 * day + 5 * MIN, |_| cpu(96.0)).len(), 1);
        // The clock goes back nine days. Cool for eleven minutes, then hot: told 45 minutes after the change.
        let back = day;
        let got = play(&mut e, back, back + 90 * MIN, |s| cpu(if s < back + 11 * MIN { 60.0 } else { 96.0 }));
        assert_eq!(got, [(back + 45 * MIN, Level::Alarm)]);
        // Getting worse is told at once even then, once it lasted thirty seconds by the new clock.
        let mut e = Engine::new();
        play(&mut e, 10 * day, 10 * day + 5 * MIN, |_| cpu(86.0));
        assert_eq!(play(&mut e, back, back + 5 * MIN, |_| cpu(96.0)), [(back + 30, Level::Alarm)]);
        // A heat that had just begun when the clock went back.
        let mut e = Engine::new();
        step(&mut e, 10 * day, &[cpu(86.0)]);
        assert_eq!(play(&mut e, back, back + 5 * MIN, |_| cpu(86.0)), [(back + 30, Level::Notice)]);
    }

    #[test]
    fn a_sensor_that_comes_and_goes_does_not_repeat_the_alert() {
        // It is missing in one reading a minute: the same heat all evening is told once.
        let mut e = Engine::new();
        let mut n = 0;
        for s in (0..180 * MIN).step_by(5) {
            n += step(&mut e, s, &if s % 60 == 55 { vec![] } else { vec![cpu(86.0)] }).len();
            assert!(s % 60 != 55 || e.active().is_empty(), "a part without a reading is not shown as hot");
        }
        assert_eq!(n, 1);
        // Switched off and on again in Settings: still the same heat.
        let mut cfg = AlertConfig::default();
        cfg.cpu_temp.enabled = false;
        assert!(e.step(180 * MIN * 1000, &[cpu(86.0)], &cfg).is_empty() && e.active().is_empty());
        assert!(play(&mut e, 180 * MIN + 5, 185 * MIN, |_| cpu(86.0)).is_empty());
        // Gone for an hour (a drive unplugged and plugged in again): a new start.
        let mut e = Engine::new();
        assert_eq!(play(&mut e, 0, 5 * MIN, |_| cpu(96.0)).len(), 1);
        for s in (5 * MIN..65 * MIN).step_by(5) {
            step(&mut e, s, &[]);
        }
        assert_eq!(play(&mut e, 65 * MIN, 70 * MIN, |_| cpu(96.0)).len(), 1);
    }

    #[test]
    fn a_part_missing_after_a_sleep_or_a_clock_change_is_still_remembered() {
        // One reading without it after eight hours of sleep: the same heat, told before the sleep.
        let mut e = Engine::new();
        assert_eq!(play(&mut e, 0, 5 * MIN, |_| cpu(86.0)).len(), 1);
        step(&mut e, 8 * 3600, &[]);
        assert!(play(&mut e, 8 * 3600 + 5, 8 * 3600 + 5 * MIN, |_| cpu(86.0)).is_empty());
        // The clock goes back nine days while it is missing: forgotten after ten minutes without it and 45 since then.
        let day = 86_400;
        let mut e = Engine::new();
        assert_eq!(play(&mut e, 10 * day, 10 * day + 5 * MIN, |_| cpu(86.0)).len(), 1);
        for s in (day..day + 50 * MIN).step_by(5) {
            step(&mut e, s, &[]);
        }
        assert_eq!(play(&mut e, day + 50 * MIN, day + 55 * MIN, |_| cpu(96.0)).len(), 1);
    }

    #[test]
    fn a_mute_uses_up_no_alert() {
        let mut e = Engine::new();
        let cfg = AlertConfig::default();
        let muted = |e: &mut Engine, from: i64, to: i64, m: Metric| (from..to).step_by(5).map(|s| e.step_with(s * 1000, std::slice::from_ref(&m), &cfg, true).len()).sum::<usize>();
        // Hot all through the mute: told once, when it ends.
        assert_eq!(muted(&mut e, 0, 10 * MIN, cpu(86.0)), 0);
        assert_eq!(e.active().len(), 1, "it is on the Overview meanwhile");
        assert_eq!(play(&mut e, 10 * MIN, 60 * MIN, |_| cpu(86.0)), [(10 * MIN, Level::Notice)]);
        // Worse in a second mute: told when it ends. Over before the end: never.
        assert_eq!(muted(&mut e, 60 * MIN, 62 * MIN, cpu(96.0)), 0);
        assert_eq!(play(&mut e, 62 * MIN, 63 * MIN, |_| cpu(96.0)), [(62 * MIN, Level::Alarm)]);
        let mut e = Engine::new();
        assert_eq!(muted(&mut e, 0, 10 * MIN, cpu(96.0)), 0);
        assert!(play(&mut e, 10 * MIN, 60 * MIN, |_| cpu(60.0)).is_empty());
        // Begun just before the end: the thirty seconds still count.
        let mut e = Engine::new();
        assert_eq!(muted(&mut e, 0, 10, cpu(86.0)), 0);
        assert_eq!(play(&mut e, 10, 60, |_| cpu(86.0)), [(30, Level::Notice)]);
        // A full drive as well.
        let mut e = Engine::new();
        assert_eq!(muted(&mut e, 0, 60, disk("/", 91.0)), 0);
        assert_eq!(play(&mut e, 60, 120, |_| disk("/", 91.0)), [(60, Level::Notice)]);
    }

    #[test]
    fn one_hot_drive_with_two_folders_is_one_alert() {
        let on = |mount: &str, device: &str, disk: &str, t: f32| Drive { disk: Some(disk.into()), ..hot_drive(mount, device, t) };
        let s = sample_with(vec![on("/", "dm-0", "nvme0n1", 72.0), on("/boot", "nvme0n1p1", "nvme0n1", 72.0), on("/data", "sda1", "sda", 30.0)], vec![]);
        let hot: Vec<Metric> = metrics(&s).into_iter().filter(|m| m.kind == Kind::DriveHot).collect();
        assert_eq!(hot.iter().map(|m| m.subject.as_str()).collect::<Vec<_>>(), ["Same SSD (nvme0n1)", "Same SSD (sda)"]);
        let mut e = Engine::new();
        assert!(step(&mut e, 0, &hot).is_empty());
        assert_eq!(step(&mut e, 30, &hot).len(), 1);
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
        let m = Metric { kind: Kind::Crash, subject: "x".into(), value: 1.0, known: Known::default() };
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
            avail_bytes: 200 - used,
            model: model.map(String::from),
            temp_c: temp,
            disk: None,
            disks: vec![],
        };
        let gpu = |name: &str, t| Gpu { name: name.into(), kind: GpuKind::Discrete, load_pct: None, temp_c: t, watts: None, clock_mhz: None, vram_used_mb: None, vram_total_mb: None, volts: None, power_limit_w: None, asleep: false, missing: None };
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
        Drive { mount: mount.into(), device: device.into(), fs: "ext4".into(), total_bytes: 0, used_bytes: 0, avail_bytes: 0, model: Some("Same SSD".into()), temp_c: Some(t), disk: None, disks: vec![] }
    }

    fn gpu_at(t: f32) -> Gpu {
        Gpu { name: "Same Card".into(), kind: GpuKind::Discrete, load_pct: None, temp_c: Some(t), watts: None, clock_mhz: None, vram_used_mb: None, vram_total_mb: None, volts: None, power_limit_w: None, asleep: false, missing: None }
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
