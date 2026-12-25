//! Batteries of connected devices, from three places at once: the kernel (read with every sample), UPower (which
//! adds Bluetooth headsets, speakers and phones) and HeadsetControl, when it is installed (which can ask many
//! headsets on their own USB dongle). `merge` makes one list in which every device appears once.
//!
//! UPower and HeadsetControl are programs, so they are only ever asked on a worker: the sampler's tick decides,
//! and `merged` reads what the last answers left in memory. Nothing here is written to a file.

pub mod headset;
pub mod silent;
pub mod upower;

use crate::runner::Runner;
use crate::sample::battery::{self, Battery, Kind};
use crate::worker::{self, Flight};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};

/// UPower is asked this often while a Lunaris window shows, and this often otherwise.
pub const UPOWER_SHOWN_S: i64 = 60;
pub const UPOWER_HIDDEN_S: i64 = 300;
/// Headsets are asked this often: every question goes over the air to the headset.
pub const HEADSET_S: i64 = 300;
/// Looking for a device that came or went costs three folder listings.
pub const LOOK_S: i64 = 5;
/// After a device came or went both are asked at once, and again after this long: a headset needs a moment.
pub const AGAIN_S: i64 = 10;
/// A reading that could not be renewed for this long is no longer shown (a game's time does not count, see `hold`).
pub const STALE_S: i64 = 900;

// ---- one list from three ----

/// Words that say nothing about which model it is.
const FILLER: [&str; 14] = ["wireless", "gaming", "headset", "bluetooth", "usb", "receiver", "dongle", "device", "inc", "corp", "corporation", "ltd", "co", "llc"];

fn words(text: Option<&str>) -> BTreeSet<String> {
    let t = text.unwrap_or("").to_lowercase().replace("2.4ghz", " ").replace("2.4g", " ");
    // "Arctis 7" and "Arctis 7+" are two models.
    t.split(|c: char| !c.is_alphanumeric() && c != '+').filter(|w| !w.is_empty() && !FILLER.contains(w)).map(str::to_string).collect()
}

/// True when two sources speak of the same device: the same USB numbers when both know them, else the same maker
/// and model, however each spells them.
fn same_device(a: &Battery, b: &Battery) -> bool {
    if let (Some(x), Some(y)) = (a.usb, b.usb) {
        return x == y;
    }
    let (ma, mb) = (words(a.model.as_deref()), words(b.model.as_deref()));
    let (ka, kb) = (words(a.maker.as_deref()), words(b.maker.as_deref()));
    let makers_differ = !ka.is_empty() && !kb.is_empty() && ka.is_disjoint(&kb);
    if ma.is_empty() || mb.is_empty() {
        return false;
    }
    // The brand is often part of the model name already ("HyperX Cloud", made by "HP, Inc").
    if ma == mb {
        return !makers_differ || ma.len() >= 2;
    }
    let bare = |m: &BTreeSet<String>| -> BTreeSet<String> { m.iter().filter(|w| !ka.contains(*w) && !kb.contains(*w)).cloned().collect() };
    let (ma, mb) = (bare(&ma), bare(&mb));
    !makers_differ && !ma.is_empty() && ma == mb
}

/// The twelve hex digits of the Bluetooth address in a system name (`hid-aa:bb:…-battery`, `/org/bluez/hci0/dev_AA_BB_…`).
fn address(name: &str) -> Option<String> {
    let c: Vec<char> = name.chars().collect();
    c.windows(17)
        .find(|w| matches!(w[2], ':' | '_') && w.iter().enumerate().all(|(i, ch)| if i % 3 == 2 { *ch == w[2] } else { ch.is_ascii_hexdigit() }))
        .map(|w| w.iter().filter(|ch| ch.is_ascii_hexdigit()).collect::<String>().to_lowercase())
}

/// The kernel's name for a battery UPower speaks of, when it got it from the kernel.
fn kernel_name(native: &str) -> Option<&str> {
    match native.rsplit_once("/power_supply/") {
        Some((_, name)) => Some(name),
        None => (!native.contains('/')).then_some(native),
    }
}

/// Adds what `more` knows and `b` does not. The level stays `b`'s when it has one.
fn complete(b: &mut Battery, more: &Battery) {
    if b.model.is_none() && more.model.is_some() {
        (b.model, b.maker, b.label) = (more.model.clone(), more.maker.clone(), more.label.clone());
    }
    if (b.kind == Kind::Other || !b.is_peripheral) && more.kind != Kind::Other {
        (b.kind, b.is_peripheral) = (more.kind, more.is_peripheral);
    }
    if b.percent.is_none() && (more.percent.is_some() || b.level_word.is_none()) {
        (b.percent, b.level_word) = (more.percent, more.level_word.clone());
        if b.status == "Unknown" {
            b.status = more.status.clone();
        }
    }
    b.usb = b.usb.or(more.usb);
}

/// Every device once: the kernel's reading wins (it is the freshest), then UPower's, then the headset tool's.
/// The computer comes first, then its emergency supply, then the accessories by name; twins are numbered.
pub fn merge(kernel: Vec<Battery>, upower: &[Battery], headsets: &[Battery]) -> Vec<Battery> {
    let mut out = kernel;
    let from_kernel = out.len();
    for u in upower {
        let native = kernel_name(&u.name);
        let at = out[..from_kernel].iter().position(|k| native.is_some_and(|n| n == k.name) || address(&u.name).is_some_and(|a| address(&k.name) == Some(a)));
        match at {
            Some(i) => complete(&mut out[i], u),
            // The kernel no longer has it: UPower's answer is from before it was unplugged.
            None if native.is_some() => {}
            None => out.push(u.clone()),
        }
    }
    let others = out.len();
    let mut taken = BTreeSet::new();
    for h in headsets {
        match (0..others).find(|i| !taken.contains(i) && same_device(&out[*i], h)) {
            Some(i) => {
                taken.insert(i);
                complete(&mut out[i], h);
            }
            None => out.push(h.clone()),
        }
    }
    let rank = |b: &Battery| match b.kind {
        Kind::Computer => 0,
        Kind::Ups => 1,
        _ => 2,
    };
    out.sort_by_cached_key(|b| (rank(b), b.label.to_lowercase(), b.name.clone()));
    let mut seen: HashMap<String, usize> = HashMap::new();
    for b in &mut out {
        let n = seen.entry(b.label.clone()).or_insert(0);
        *n += 1;
        if *n > 1 {
            b.label = format!("{} #{}", b.label, n);
        }
    }
    out
}

// ---- when to ask ----

/// When one source is asked again.
#[derive(Default)]
struct Pace {
    last: Option<i64>,
    /// A device came or went: ask now, whatever the clock says.
    now: bool,
}

/// The decisions of the tick, on the injected clock.
#[derive(Default)]
struct Plan {
    looked: Option<i64>,
    names: Option<BTreeSet<String>>,
    again_at: Option<i64>,
    upower: Pace,
    headsets: Pace,
}

/// What can come and go: the kernel's batteries, USB devices and Bluetooth connections.
fn connected(root: &Path) -> BTreeSet<String> {
    ["sys/class/power_supply", "sys/bus/usb/devices", "sys/class/bluetooth"]
        .iter()
        .flat_map(|d| std::fs::read_dir(root.join(d)).into_iter().flatten().flatten().map(move |e| format!("{d}/{}", e.file_name().to_string_lossy())))
        .collect()
}

impl Plan {
    /// Looks for a device that came or went, at most every `LOOK_S`. A change asks both sources at once and once
    /// more a little later.
    fn look(&mut self, now_s: i64, names: impl FnOnce() -> BTreeSet<String>) {
        if worker::every(&mut self.looked, now_s, LOOK_S) {
            let names = names();
            if self.names.as_ref().is_some_and(|before| *before != names) {
                (self.upower.now, self.headsets.now) = (true, true);
                self.again_at = Some(now_s + AGAIN_S);
            }
            self.names = Some(names);
        }
        if self.again_at.is_some_and(|t| now_s >= t) {
            (self.upower.now, self.headsets.now) = (true, true);
            self.again_at = None;
        }
    }
}

impl Pace {
    /// Whether to ask now. `busy` (a password window or a game is open) holds back only the regular turn.
    fn due(&self, now_s: i64, gap: i64, busy: bool) -> bool {
        self.now || (self.last.is_none_or(|t| now_s < t || now_s - t >= gap) && !busy)
    }

    fn asked(&mut self, now_s: i64) {
        (self.last, self.now) = (Some(now_s), false);
    }
}

// ---- what the last answers left ----

/// A reading and when it was last confirmed.
type Kept = (Battery, i64);

/// `held`: since when nothing may be asked; from then on a reading does not get older.
fn fresh(kept: &Kept, now_s: i64, held: Option<i64>) -> bool {
    (held.map_or(now_s, |h| h.max(kept.1)) - kept.1).abs() < STALE_S
}

#[derive(Default)]
struct Headsets {
    /// How the last question went: `None` before the first, `false` without a usable answer.
    answered: Option<bool>,
    seen: Vec<headset::Seen>,
    kept: BTreeMap<(u16, u16, usize), Kept>,
}

#[derive(Default)]
struct Known {
    /// By UPower's own name for the device.
    upower: BTreeMap<String, Kept>,
    headsets: Headsets,
    /// Since when a game or a password window holds the regular questions back.
    held: Option<i64>,
    /// The Bluetooth addresses the kernel had a battery for when it was last read.
    kernel_addresses: BTreeSet<String>,
}

impl Known {
    /// Notes whether the regular questions are held back. When that ends every reading is as old as it was when it
    /// began, so a long game does not make devices vanish that nobody was allowed to ask.
    fn hold(&mut self, busy: bool, now_s: i64) {
        if busy {
            self.held.get_or_insert(now_s);
        } else if let Some(since) = self.held.take() {
            for kept in self.upower.values_mut().chain(self.headsets.kept.values_mut()) {
                kept.1 += now_s - since.max(kept.1);
            }
        }
    }

    /// A Bluetooth battery the kernel no longer has is gone from UPower's last answer too, or it would live on
    /// under UPower's name for it as if it were another device. UPower's next answer decides again.
    fn follow(&mut self, kernel: &[Battery]) {
        let here: BTreeSet<String> = kernel.iter().filter_map(|k| address(&k.name)).collect();
        let left: Vec<&String> = self.kernel_addresses.difference(&here).collect();
        self.upower.retain(|_, k| address(&k.0.name).is_none_or(|a| !left.contains(&&a)));
        self.kernel_addresses = here;
    }
}

/// Takes over a successful answer: a device it does not name is gone at once; one it names without a reading keeps
/// its last one until that is too old.
fn renew<K: Ord + Clone>(kept: &mut BTreeMap<K, Kept>, answer: Vec<(K, Option<Battery>)>, now_s: i64, held: Option<i64>) {
    let mut before = std::mem::take(kept);
    for (key, reading) in answer {
        let entry = match reading {
            Some(b) => Some((b, now_s)),
            None => before.remove(&key).filter(|k| fresh(k, now_s, held)),
        };
        if let Some(e) = entry {
            kept.insert(key, e);
        }
    }
}

/// The two askable sources and what they last said.
pub struct Devices {
    root: PathBuf,
    runner: Arc<dyn Runner>,
    known: Mutex<Known>,
    plan: Mutex<Plan>,
    asking_upower: Arc<AtomicBool>,
    asking_headsets: Arc<AtomicBool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Devices {
    pub fn new(root: PathBuf, runner: Arc<dyn Runner>) -> Devices {
        Devices { root, runner, known: Mutex::default(), plan: Mutex::default(), asking_upower: Arc::default(), asking_headsets: Arc::default() }
    }

    /// True when HeadsetControl is installed.
    pub fn has_tool(&self) -> bool {
        headset::find(&self.root).is_some()
    }

    /// Every battery there is: the kernel's as they are now, the others as they were last heard of. Never waits
    /// for a program.
    pub fn merged(&self, now_s: i64) -> Vec<Battery> {
        let kernel = battery::kernel(&self.root);
        let (upower, headsets) = {
            let mut g = lock(&self.known);
            g.follow(&kernel);
            let list = |kept: &mut dyn Iterator<Item = &Kept>| -> Vec<Battery> { kept.filter(|k| fresh(k, now_s, g.held)).map(|k| k.0.clone()).collect() };
            (list(&mut g.upower.values()), list(&mut g.headsets.kept.values()))
        };
        merge(kernel, &upower, &headsets)
    }

    /// Asks UPower and waits for the answer (on a worker; a second or so at most when all is well).
    pub fn ask_upower(&self, now_s: i64) {
        if let Some(answer) = upower::read(&*self.runner) {
            let mut g = lock(&self.known);
            let held = g.held;
            renew(&mut g.upower, answer, now_s, held);
        }
    }

    /// Asks the installed HeadsetControl and waits for the answer. Not installed: nothing is known of headsets.
    pub fn ask_headsets(&self, now_s: i64) {
        let Some(tool) = headset::find(&self.root) else {
            lock(&self.known).headsets = Headsets::default();
            return;
        };
        let answer = headset::read(&*self.runner, &tool);
        let mut g = lock(&self.known);
        g.headsets.answered = Some(answer.is_some());
        if let Some(seen) = answer {
            // Two of the same model are told apart by their order.
            let mut count: BTreeMap<(u16, u16), usize> = BTreeMap::new();
            let keyed = seen
                .iter()
                .map(|s| {
                    let n = count.entry(s.usb).or_insert(0);
                    *n += 1;
                    let mut b = s.battery.clone();
                    if let Some(b) = b.as_mut().filter(|_| *n > 1) {
                        b.name = format!("{}#{n}", b.name);
                    }
                    ((s.usb.0, s.usb.1, *n), b)
                })
                .collect();
            let held = g.held;
            renew(&mut g.headsets.kept, keyed, now_s, held);
            g.headsets.seen = seen;
        }
    }

    /// Called on every sampler tick: only decides. Each source is asked on a worker of its own, one question at a
    /// time, so a headset that is slow to answer holds up nothing else. `ask` is the switch in Settings.
    pub fn tick(self: &Arc<Self>, now_s: i64, shown: bool, ask: bool, busy: impl Fn() -> bool) {
        let busy = busy();
        lock(&self.known).hold(busy, now_s);
        let mut plan = lock(&self.plan);
        plan.look(now_s, || {
            let mut names = connected(&self.root);
            // Installing the tool or turning the switch counts as a change too.
            if ask && self.has_tool() {
                names.insert("headsetcontrol".into());
            }
            names
        });
        if plan.upower.due(now_s, if shown { UPOWER_SHOWN_S } else { UPOWER_HIDDEN_S }, busy) {
            if let Some(flight) = Flight::take(&self.asking_upower) {
                plan.upower.asked(now_s);
                let me = self.clone();
                worker::spawn("batteries-upower", move || {
                    let _flight = flight;
                    me.ask_upower(now_s);
                });
            }
        }
        if !ask {
            lock(&self.known).headsets = Headsets::default();
        } else if plan.headsets.due(now_s, HEADSET_S, busy) {
            if let Some(flight) = Flight::take(&self.asking_headsets) {
                plan.headsets.asked(now_s);
                let me = self.clone();
                worker::spawn("batteries-headsets", move || {
                    let _flight = flight;
                    me.ask_headsets(now_s);
                });
            }
        }
    }

    /// The wireless USB devices that are connected and whose battery nothing knows, with the reason in words.
    pub fn unlisted(&self, now_s: i64, ask: bool) -> Vec<silent::Row> {
        let found = self.merged(now_s);
        let installed = self.has_tool();
        let g = lock(&self.known);
        let tool = match g.headsets.answered {
            _ if !installed => silent::Tool::NotInstalled { pacman: self.root.join("usr/bin/pacman").is_file() },
            _ if !ask => silent::Tool::SwitchedOff,
            None => silent::Tool::NotAskedYet,
            Some(false) => silent::Tool::NoAnswer,
            Some(true) => silent::Tool::Answered(g.headsets.seen.clone()),
        };
        drop(g);
        silent::rows(&silent::usb_devices(&self.root), &found, &tool)
    }
}

#[cfg(test)]
mod tests;
