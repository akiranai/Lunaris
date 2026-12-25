//! Which graphics cards there are, and whether each may be asked for its readings right now.
//!
//! A laptop's second card sleeps most of the day. Any question to it wakes it, or starts its wait for sleep over, so
//! a program that asks every few seconds costs hours of battery. What is read in this file is only what the kernel
//! holds in memory and reaches no card: `runtime_status`, `control` and `autosuspend_delay_ms`
//! (drivers/base/power/sysfs.c), the PCI numbers (drivers/pci/pci-sysfs.c) and a connector's `enabled`
//! (drivers/gpu/drm/drm_sysfs.c). The PCI `config` file does wake a card and is never opened.

use super::gpu::GpuKind;
use super::read_trim;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

pub const NVIDIA: u16 = 0x10de;
pub const INTEL: u16 = 0x8086;
pub const AMD: u16 = 0x1002;
/// What an AMD card is called whose driver gives no name.
pub const AMD_NAME: &str = "AMD Radeon Graphics";

/// How often the list of cards is made again (a card in a dock comes and goes, a driver is loaded).
const LIST_EVERY_MS: i64 = 30_000;
/// From this load on a card that could sleep is in use: it is read as often as any other.
const IN_USE_PCT: f32 = 5.0;
/// A game's loading screen is no end of use: only after this long without load is the card left alone again.
const STILL_USED_MS: i64 = 30_000;
/// Added to the card's own wait for sleep, so that it is over before the next question.
const MARGIN_MS: i64 = 5_000;
const SHORTEST_REST_MS: i64 = 10_000;
/// No rest is longer, whatever wait a card names: heat has to be heard of, and an alert takes more than 30 seconds
/// without a reading for a pause. A card that wants to wait longer than this itself does not fall asleep meanwhile.
const LONGEST_REST_MS: i64 = 25_000;
/// A card this hot counts as in use, whatever load it tells: it is read every time until it has cooled down.
const HOT_C: f32 = 70.0;
/// For a driver that names no wait. NVIDIA's looks every 5 seconds whether the card was used since the last look
/// (GC6_PRECONDITION_CHECK_TIME in its dynamic-power.c), so sleep comes a little over 10 seconds after the last use.
const REST_WITHOUT_A_DELAY_MS: i64 = 20_000;

/// What may be done with a card in this round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touch {
    /// Read it.
    Ask,
    /// It is awake with nothing to do: left alone so that it can fall asleep. Its last readings stand in.
    Rest,
    /// It is switched off to save power. Nothing is asked of it by any path.
    Asleep,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// Its place on the PCI bus, "0000:01:00.0".
    pub address: String,
    pub dir: PathBuf,
    pub vendor: u16,
    pub driver: Option<String>,
    /// From the list of PCI names on this computer, else a general one.
    pub name: String,
    /// What it most likely is; the driver's own readings know better.
    pub kind: GpuKind,
    /// The computer started up on it.
    boot: bool,
    /// The `enabled` files of its screen connectors.
    screens: Vec<PathBuf>,
}

/// One card in one round.
#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    pub card: Card,
    pub touch: Touch,
    /// It could fall asleep if it were left alone. Never true for the card a desktop's screen hangs on.
    pub can_sleep: bool,
    /// Nor could it with its screen unplugged: nothing has to be let go of for it.
    pub stays_awake: bool,
}

/// When a card that can sleep is asked again.
#[derive(Debug, Default)]
struct Pace {
    asked: Option<i64>,
    in_use: bool,
    idle_since: Option<i64>,
    /// The question of ours after which someone else had a turn (see `for_others`).
    followed: Option<i64>,
}

impl Pace {
    fn due(&self, now_ms: i64, rest_ms: i64) -> bool {
        self.in_use || self.asked.is_none_or(|t| now_ms < t || now_ms - t >= rest_ms)
    }

    /// `load`: None when the card does not say, and then only its heat can tell that it is in use.
    fn answered(&mut self, now_ms: i64, load: Option<f32>, temp_c: Option<f32>) {
        self.asked = Some(now_ms);
        if load.is_some_and(|l| l >= IN_USE_PCT) || temp_c.is_some_and(|t| t >= HOT_C) {
            (self.in_use, self.idle_since) = (true, None);
        } else if self.in_use {
            let since = *self.idle_since.get_or_insert(now_ms);
            if now_ms < since || now_ms - since >= STILL_USED_MS {
                (self.in_use, self.idle_since) = (false, None);
            }
        }
    }
}

/// What speaks for showing a card as the main one, the least first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Claim {
    Asleep,
    Awake,
    /// A screen hangs on it, or it never sleeps.
    Fixed,
    InUse,
}

/// How long another card must have more to say for itself before it becomes the main one.
const CHANGE_AFTER_MS: i64 = 30_000;

/// Which of several separate cards the dial, the tray and the History speak of: one that is in use or has a screen,
/// else one that is awake, else the first. It stays the same as long as it is one of the first kind, and otherwise
/// changes only for a card that is in use, for one with a screen while it sleeps, or for one that has had the better
/// claim for a while: a card that is woken, or a monitor that goes off, for a moment moves nothing.
#[derive(Default)]
pub struct Main {
    address: Option<String>,
    better_since: Option<(String, i64)>,
}

impl Main {
    /// `cards`: address and claim, in their usual order.
    pub fn pick(&mut self, now_ms: i64, cards: &[(&str, Claim)]) -> Option<String> {
        let first_of = |rank: &dyn Fn(Claim) -> Claim| cards.iter().rev().max_by_key(|(_, c)| rank(*c)).copied();
        let Some((_, mine)) = cards.iter().find(|(a, _)| Some(*a) == self.address.as_deref()).copied() else {
            self.better_since = None;
            self.address = first_of(&|c| c.min(Claim::Fixed)).map(|(a, _)| a.to_string());
            return self.address.clone();
        };
        let better = first_of(&|c| c).filter(|(_, c)| mine < Claim::Fixed && *c > mine);
        self.better_since = better.map(|(a, _)| self.better_since.take().filter(|(b, t)| b == a && now_ms >= *t).unwrap_or((a.to_string(), now_ms)));
        if let (Some((address, claim)), Some((_, since))) = (better, &self.better_since) {
            if claim == Claim::InUse || (mine, claim) == (Claim::Asleep, Claim::Fixed) || now_ms - since >= CHANGE_AFTER_MS {
                (self.address, self.better_since) = (Some(address.to_string()), None);
            }
        }
        self.address.clone()
    }
}

#[derive(Default)]
struct Seen {
    listed: Option<i64>,
    cards: Vec<Card>,
    names: BTreeMap<(u16, u16), Option<String>>,
    paces: BTreeMap<String, Pace>,
    turns: Vec<Turn>,
}

/// Shared by the sampler, which decides, and "Busy now", which follows.
pub struct Cards {
    root: PathBuf,
    laptop: bool,
    seen: Mutex<Seen>,
}

fn hex(path: &Path) -> Option<u32> {
    u32::from_str_radix(read_trim(path)?.trim_start_matches("0x"), 16).ok()
}

fn link_name(path: &Path) -> Option<String> {
    Some(fs::read_link(path).ok()?.file_name()?.to_string_lossy().into_owned())
}

/// The device a `/sys` entry belongs to, by the name of its folder ("0000:01:00.0" for a PCI card).
pub fn address_of(entry: &Path) -> Option<String> {
    Some(fs::canonicalize(entry.join("device")).ok()?.file_name()?.to_string_lossy().into_owned())
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The name the system's PCI list has for a device: its line under the vendor's.
fn pci_name(root: &Path, vendor: u16, device: u16) -> Option<String> {
    let text = ["usr/share/hwdata/pci.ids", "usr/share/misc/pci.ids"].iter().find_map(|p| fs::read(root.join(p)).ok())?;
    let (v, d) = (format!("{vendor:04x}  "), format!("\t{device:04x}  "));
    let mut lines = text.split(|b| *b == b'\n').skip_while(|l| !l.starts_with(v.as_bytes())).skip(1).take_while(|l| l.first().is_none_or(|c| *c == b'\t' || *c == b'#'));
    let line = lines.find(|l| l.starts_with(d.as_bytes()))?;
    Some(String::from_utf8_lossy(&line[d.len()..]).trim().to_string()).filter(|n| !n.is_empty())
}

/// The name shown. The list has the chip first and the name people know in brackets: "AD103 [GeForce RTX 4080]".
fn shown_name(vendor: u16, listed: Option<&str>) -> String {
    let known = listed.and_then(|n| n.split_once('[')).and_then(|(_, rest)| rest.split_once(']')).map(|(name, _)| name.trim()).filter(|n| !n.is_empty());
    let (maker, plain) = match vendor {
        NVIDIA => ("NVIDIA", "NVIDIA graphics card"),
        AMD => ("AMD", AMD_NAME),
        // Intel's older chips have only a description of the whole processor.
        INTEL => {
            let family = |n: &str| ["Arc Graphics", "Iris", "UHD Graphics", "HD Graphics"].iter().find_map(|f| n.find(f).map(|at| n[at..].trim_end_matches(" GPU").to_string()));
            let name = known.map(str::to_string).or_else(|| listed.and_then(family));
            return name.map_or("Intel graphics".into(), |n| if n.starts_with("Intel") { n } else { format!("Intel {n}") });
        }
        _ => return listed.map_or("Graphics card".into(), |n| known.unwrap_or(n).to_string()),
    };
    known.map_or(plain.into(), |n| format!("{maker} {n}"))
}

fn card(dir: PathBuf, vendor: u16, name: String) -> Card {
    let address = file_name(&dir);
    let driver = link_name(&dir.join("driver"));
    let boot = read_trim(&dir.join("boot_vga")).as_deref() == Some("1");
    // Built-in Intel graphics are always on the processor's own bus, a separate card never is.
    let own_bus = address.get(5..7) == Some("00");
    let kind = match vendor {
        NVIDIA => GpuKind::Discrete,
        INTEL if own_bus => GpuKind::Integrated,
        INTEL => GpuKind::Discrete,
        // AMD's processors have their security chip next to the graphics, a separate card has none.
        AMD if (1..8).any(|f| hex(&dir.with_file_name(format!("{}{f}", address.trim_end_matches('0'))).join("class")).is_some_and(|c| c >> 8 == 0x1080)) => GpuKind::Integrated,
        AMD => GpuKind::Discrete,
        _ => GpuKind::Other,
    };
    let screens = entries(&dir.join("drm")).iter().filter(|p| file_name(p).starts_with("card")).flat_map(|c| entries(c)).map(|c| c.join("enabled")).filter(|e| e.is_file()).collect();
    Card { address, vendor, driver, name, kind, boot, screens, dir }
}

/// Every graphics card of this computer; `name` finds the name for a vendor's and a device's number.
fn find(root: &Path, mut name: impl FnMut(u16, u16) -> String) -> Vec<Card> {
    let mut out: Vec<Card> = entries(&root.join("sys/bus/pci/devices"))
        .into_iter()
        .filter(|d| hex(&d.join("class")).is_some_and(|c| c >> 16 == 0x03))
        .map(|d| {
            let id = |f: &str| hex(&d.join(f)).unwrap_or(0) as u16;
            let (vendor, device) = (id("vendor"), id("device"));
            card(d, vendor, name(vendor, device))
        })
        .collect();
    // An old card has a second entry that nothing drives; one without a driver counts only when it is all there is.
    if out.iter().any(|c| c.driver.is_some()) {
        out.retain(|c| c.driver.is_some());
    }
    // So does one that was handed to a virtual machine: this computer has nothing from it.
    if !out.iter().all(Card::set_aside) {
        out.retain(|c| !c.set_aside());
    }
    // Not on PCI at all: the graphics of a small board.
    if out.is_empty() {
        let drm = entries(&root.join("sys/class/drm")).into_iter().find(|p| file_name(p).starts_with("card") && !file_name(p).contains('-') && p.join("device").exists());
        out.extend(drm.map(|p| card(fs::canonicalize(p.join("device")).unwrap_or(p), 0, "Built-in graphics".into())));
    }
    out
}

/// Whether this card could fall asleep: it is allowed to, no screen hangs on it, and it is a laptop's or a second one.
/// On a desktop the card it started up on counts as the screen's, whatever its driver tells of screens.
fn can_sleep(c: &Card, laptop: bool, cards: usize) -> bool {
    !stays_awake(c, laptop, cards) && c.may_sleep() && !c.shows_a_picture()
}

/// The part of that which no monitor changes. On a laptop nothing is certain: saving power on battery is what
/// allows its cards to sleep.
fn stays_awake(c: &Card, laptop: bool, cards: usize) -> bool {
    c.set_aside() || !laptop && (c.boot || cards < 2 || !c.may_sleep())
}

/// The cards that sleep or could, by their address: for a reader that keeps no count of when it asked.
pub fn left_alone(root: &Path) -> Vec<String> {
    let (cards, laptop) = (find(root, |_, _| String::new()), super::battery::is_laptop(root));
    cards.iter().filter(|c| c.asleep() || can_sleep(c, laptop, cards.len())).map(|c| c.address.clone()).collect()
}

impl Card {
    fn power(&self, file: &str) -> Option<String> {
        read_trim(&self.dir.join("power").join(file))
    }

    fn may_sleep(&self) -> bool {
        self.power("control").as_deref() == Some("auto")
    }

    /// A virtual machine has it, or is to have it.
    pub fn set_aside(&self) -> bool {
        matches!(self.driver.as_deref(), Some("vfio-pci" | "pci-stub"))
    }

    fn asleep(&self) -> bool {
        // What is not on PCI has no readings anyway, and rests between two pictures.
        self.vendor != 0 && !self.set_aside() && matches!(self.power("runtime_status").as_deref(), Some("suspended" | "suspending"))
    }

    fn shows_a_picture(&self) -> bool {
        self.screens.iter().any(|e| read_trim(e).as_deref() == Some("enabled"))
    }

    /// How long to leave it alone after a question: longer than it waits itself. None when it never falls asleep.
    fn rest_ms(&self) -> Option<i64> {
        match self.power("autosuspend_delay_ms").and_then(|d| d.parse::<i64>().ok()) {
            Some(d) if d < 0 => None,
            Some(d) => Some(d.saturating_add(MARGIN_MS).clamp(SHORTEST_REST_MS, LONGEST_REST_MS)),
            None => Some(REST_WITHOUT_A_DELAY_MS),
        }
    }
}

impl Cards {
    pub fn new(root: PathBuf) -> Cards {
        let laptop = super::battery::is_laptop(&root);
        Cards { root, laptop, seen: Mutex::default() }
    }

    fn lock(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Decides for every card; called once for each sample.
    pub fn round(&self, now_ms: i64) -> Vec<Turn> {
        let mut g = self.lock();
        let g = &mut *g;
        if g.listed.is_none_or(|t| now_ms < t || now_ms - t >= LIST_EVERY_MS) || g.cards.iter().any(|c| !c.dir.exists()) {
            let names = &mut g.names;
            let before = std::mem::take(&mut g.cards);
            g.cards = find(&self.root, |v, d| shown_name(v, names.entry((v, d)).or_insert_with(|| pci_name(&self.root, v, d)).as_deref()));
            let n = g.cards.len();
            for c in &mut g.cards {
                // One name for good, whatever happens to its screen or its settings. AMD's driver has only a general one,
                // which stays for a desktop's own card.
                match before.iter().find(|b| b.address == c.address) {
                    Some(b) => c.name = b.name.clone(),
                    None if c.vendor == AMD && !c.set_aside() && stays_awake(c, self.laptop, n) => c.name = AMD_NAME.into(),
                    None => {}
                }
            }
            g.listed = Some(now_ms);
        }
        let paces = &mut g.paces;
        g.turns = g
            .cards
            .iter()
            .map(|c| {
                let asleep = c.asleep();
                let rest = if can_sleep(c, self.laptop, g.cards.len()) { c.rest_ms() } else { None };
                let touch = if asleep {
                    // Woken again it is asked at once.
                    paces.remove(&c.address);
                    Touch::Asleep
                } else if rest.is_none_or(|ms| paces.entry(c.address.clone()).or_default().due(now_ms, ms)) {
                    Touch::Ask
                } else {
                    Touch::Rest
                };
                Turn { card: c.clone(), touch, can_sleep: rest.is_some(), stays_awake: stays_awake(c, self.laptop, g.cards.len()) }
            })
            .collect();
        g.turns.clone()
    }

    /// Notes that a card was asked, what load it told and how warm it is. True when it is in use and will be asked
    /// again next time.
    pub fn answered(&self, address: &str, now_ms: i64, load: Option<f32>, temp_c: Option<f32>) -> bool {
        let mut g = self.lock();
        let p = g.paces.entry(address.to_string()).or_default();
        p.answered(now_ms, load, temp_c);
        p.in_use
    }

    /// The last round, for someone else who will ask: a card that could sleep may be asked all the time only while it
    /// is in use, and otherwise once after each question of ours, so that both fall into the same waking moment.
    /// None before the first round, when nothing is known of any card.
    pub fn for_others(&self) -> Option<Vec<Turn>> {
        let mut g = self.lock();
        g.listed?;
        let Seen { turns, paces, .. } = &mut *g;
        let mut free = |t: &Turn| {
            !t.can_sleep || paces.get_mut(&t.card.address).is_some_and(|p| p.in_use || p.asked.is_some() && std::mem::replace(&mut p.followed, p.asked) != p.asked)
        };
        Some(turns.iter().map(|t| Turn { touch: if t.touch == Touch::Asleep { t.touch } else if free(t) { Touch::Ask } else { Touch::Rest }, ..t.clone() }).collect())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::testutil::put;
    use super::*;
    use std::os::unix::fs::symlink;

    /// A made-up computer: `/sys/bus/pci/devices` as the kernel lays it out.
    pub struct Pc(pub tempfile::TempDir);

    impl Pc {
        pub fn new(chassis: &str) -> Pc {
            let t = tempfile::tempdir().unwrap();
            put(t.path(), "sys/class/dmi/id/chassis_type", chassis);
            put(
                t.path(),
                "usr/share/hwdata/pci.ids",
                "# made up\n1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t7480  Navi 33 [Radeon RX 7600M XT]\n10de  NVIDIA Corporation\n\t28e0  AD107M [GeForce RTX 4060 Max-Q / Mobile]\n\t\t1043 1234  A board of its own\n1af4  Red Hat, Inc.\n\t1050  Virtio 1.0 GPU\n8086  Intel Corporation\n\t0412  Xeon E3-1200 v3/4th Gen Core Processor Integrated Graphics Controller\n\t56a0  DG2 [Arc A770]\n\t64a0  Core Ultra 200V Series Processors Arc Graphics 130V/140V GPU\n\t7d55  Meteor Lake-P [Intel Arc Graphics]\n\ta7a0  Raptor Lake-P [Iris Xe Graphics]\nffff  Illegal Vendor ID\n",
            );
            Pc(t)
        }

        pub fn root(&self) -> &Path {
            self.0.path()
        }

        pub fn put(&self, address: &str, file: &str, text: &str) {
            put(self.root(), &format!("sys/bus/pci/devices/{address}/{file}"), text);
        }

        /// A graphics card with its driver, one connector and the power files.
        pub fn card(&self, address: &str, ids: (u16, u16), driver: &str, screen: &str, control: &str, delay: Option<i64>) -> &Pc {
            self.put(address, "class", "0x030000\n");
            self.put(address, "vendor", &format!("0x{:04x}\n", ids.0));
            self.put(address, "device", &format!("0x{:04x}\n", ids.1));
            self.put(address, "boot_vga", "0\n");
            self.put(address, "power/control", &format!("{control}\n"));
            self.put(address, "power/runtime_status", "active\n");
            if let Some(d) = delay {
                self.put(address, "power/autosuspend_delay_ms", &format!("{d}\n"));
            }
            let n = &address[5..7];
            self.put(address, &format!("drm/card{n}/card{n}-eDP-1/enabled"), &format!("{screen}\n"));
            symlink(format!("../../../../bus/pci/drivers/{driver}"), self.root().join(format!("sys/bus/pci/devices/{address}/driver"))).unwrap();
            self
        }

        pub fn status(&self, address: &str, status: &str) {
            self.put(address, "power/runtime_status", &format!("{status}\n"));
        }

        pub fn cards(&self) -> Cards {
            Cards::new(self.root().to_path_buf())
        }
    }

    pub const IGPU: &str = "0000:00:02.0";
    pub const DGPU: &str = "0000:01:00.0";

    /// A laptop with Intel graphics on the screen and a second card.
    pub fn laptop(second: (u16, u16), driver: &str, delay: Option<i64>) -> Pc {
        let pc = Pc::new("10\n");
        pc.card(IGPU, (INTEL, 0xa7a0), "i915", "enabled", "auto", Some(10_000));
        pc.put(IGPU, "boot_vga", "1\n");
        pc.card(DGPU, second, driver, "disabled", "auto", delay);
        pc
    }

    fn touch(c: &Cards, now_ms: i64, address: &str) -> (Touch, bool) {
        let t = c.round(now_ms).into_iter().find(|t| t.card.address == address).unwrap();
        (t.touch, t.can_sleep)
    }

    #[test]
    fn a_sleeping_card_is_never_asked_and_one_that_wakes_is_asked_at_once() {
        let pc = laptop((AMD, 0x7480), "amdgpu", Some(5000));
        let c = pc.cards();
        pc.status(DGPU, "suspended");
        assert_eq!(touch(&c, 0, DGPU), (Touch::Asleep, true));
        assert_eq!(touch(&c, 60_000, DGPU).0, Touch::Asleep);
        pc.status(DGPU, "suspending");
        assert_eq!(touch(&c, 61_000, DGPU).0, Touch::Asleep, "on its way to sleep");
        pc.status(DGPU, "active");
        assert_eq!(touch(&c, 62_000, DGPU).0, Touch::Ask);
    }

    #[test]
    fn an_awake_card_with_nothing_to_do_is_left_alone_for_longer_than_it_waits_itself() {
        let pc = laptop((AMD, 0x7480), "amdgpu", Some(5000));
        let c = pc.cards();
        assert_eq!(touch(&c, 0, DGPU), (Touch::Ask, true));
        assert!(!c.answered(DGPU, 0, Some(0.0), None));
        for s in 1..10 {
            assert_eq!(touch(&c, s * 1000, DGPU).0, Touch::Rest, "second {s}");
        }
        assert_eq!(touch(&c, 10_000, DGPU).0, Touch::Ask, "still awake after its own five seconds: something else uses it");
        // A driver that names no wait of its own (NVIDIA's) gets twenty seconds.
        // A longer wait gets its own up to a limit: a card that got hot meanwhile has to be heard of.
        for (delay, last_rest, asked) in [(None, 19_000, 20_000), (Some(15_000), 19_000, 20_000), (Some(600_000), 24_000, 25_000)] {
            let pc = laptop((NVIDIA, 0x28e0), "nvidia", delay);
            let c = pc.cards();
            c.round(0);
            c.answered(DGPU, 0, Some(1.0), None);
            assert_eq!((touch(&c, last_rest, DGPU).0, touch(&c, asked, DGPU).0), (Touch::Rest, Touch::Ask), "{delay:?}");
        }
    }

    #[test]
    fn a_card_in_use_is_read_as_often_as_any_other_and_a_loading_screen_does_not_end_that() {
        let pc = laptop((NVIDIA, 0x28e0), "nvidia", None);
        let c = pc.cards();
        for s in 0..60 {
            assert_eq!(touch(&c, s * 1000, DGPU).0, Touch::Ask, "second {s}");
            // Busy, then twenty-five seconds without load, then busy again.
            assert!(c.answered(DGPU, s * 1000, Some(if (20..45).contains(&s) { 0.0 } else { 80.0 }), None));
        }
        // The game ends: after half a minute the card gets its rest.
        let rested = (60..120).find(|s| touch(&c, s * 1000, DGPU).0 == Touch::Rest || { c.answered(DGPU, s * 1000, Some(0.0), None); false });
        assert_eq!(rested, Some(91));
    }

    #[test]
    fn a_card_that_does_not_tell_its_load_never_counts_as_in_use() {
        let pc = laptop((INTEL, 0x56a0), "xe", Some(1000));
        let c = pc.cards();
        c.round(0);
        assert!(!c.answered(DGPU, 0, None, None));
        assert_eq!((touch(&c, 9000, DGPU).0, touch(&c, 10_000, DGPU).0), (Touch::Rest, Touch::Ask));
    }

    #[test]
    fn the_card_a_screen_hangs_on_is_read_every_time_and_so_is_one_that_may_not_sleep() {
        let every_time = |pc: &Pc, address: &str| {
            let c = pc.cards();
            (0..5).all(|s| {
                let t = touch(&c, s * 1000, address);
                c.answered(address, s * 1000, Some(0.0), None);
                t == (Touch::Ask, false)
            })
        };
        let pc = laptop((NVIDIA, 0x28e0), "nvidia", None);
        assert!(every_time(&pc, IGPU), "the laptop's own screen");
        assert!(!every_time(&pc, DGPU));
        pc.put(DGPU, "drm/card01/card01-eDP-1/enabled", "enabled\n");
        assert!(every_time(&pc, DGPU), "an outside screen on the second card");
        let fixed = laptop((AMD, 0x7480), "amdgpu", Some(-1));
        assert!(every_time(&fixed, DGPU), "a negative wait: it never falls asleep");
        fixed.put(DGPU, "power/autosuspend_delay_ms", "5000\n");
        fixed.put(DGPU, "power/control", "on\n");
        assert!(every_time(&fixed, DGPU), "it may not sleep");
        // A desktop like the ones Lunaris was made on: NVIDIA's card on the screens, a second one in the processor.
        let desk = Pc::new("3\n");
        desk.card(DGPU, (NVIDIA, 0x28e0), "nvidia", "disabled", "auto", None).card("0000:0d:00.0", (AMD, 0x13c0), "amdgpu", "disabled", "on", None);
        desk.put(DGPU, "boot_vga", "1\n");
        assert!(every_time(&desk, DGPU) && every_time(&desk, "0000:0d:00.0"));
        // One card alone in a desktop, whose driver tells nothing of screens.
        let alone = Pc::new("3\n");
        alone.card(DGPU, (NVIDIA, 0x28e0), "nvidia", "disabled", "auto", None);
        assert!(every_time(&alone, DGPU));
    }

    #[test]
    fn others_may_ask_a_card_that_could_sleep_only_while_it_is_in_use() {
        let pc = laptop((NVIDIA, 0x28e0), "nvidia", None);
        let c = pc.cards();
        let others = |c: &Cards| c.for_others().unwrap().iter().map(|t| t.touch).collect::<Vec<_>>();
        assert_eq!(c.for_others(), None, "nothing is known before the first round");
        c.round(0);
        assert_eq!(others(&c), [Touch::Ask, Touch::Rest]);
        // Awake with nothing to do: once after each question of the sampler's.
        c.answered(DGPU, 0, Some(0.0), None);
        assert_eq!([others(&c), others(&c)], [[Touch::Ask, Touch::Ask], [Touch::Ask, Touch::Rest]]);
        c.round(1000);
        assert_eq!(others(&c), [Touch::Ask, Touch::Rest]);
        c.answered(DGPU, 0, Some(50.0), None);
        assert_eq!(others(&c), [Touch::Ask, Touch::Ask]);
        pc.status(DGPU, "suspended");
        c.round(1000);
        assert_eq!(others(&c), [Touch::Ask, Touch::Asleep]);
        assert_eq!(left_alone(pc.root()), [DGPU]);
    }

    #[test]
    fn the_main_card_changes_only_for_a_reason_that_lasts() {
        use Claim::*;
        let mut m = Main::default();
        let mut pick = |t: i64, a: Claim, b: Claim| m.pick(t * 1000, &[("a", a), ("b", b)]).unwrap();
        assert_eq!(pick(0, Fixed, InUse), "a", "a screen or work, the first of them");
        assert_eq!((pick(1, InUse, Fixed), pick(2, Fixed, InUse)), ("a".into(), "a".into()));
        // Its monitor goes off for a while, then for good.
        assert_eq!((pick(10, Awake, Fixed), pick(39, Awake, Fixed), pick(40, Fixed, Fixed)), ("a".into(), "a".into(), "a".into()));
        assert_eq!((pick(50, Awake, Fixed), pick(79, Awake, Fixed), pick(80, Awake, Fixed)), ("a".into(), "a".into(), "b".into()));
        assert_eq!(pick(200, Fixed, Fixed), "b", "and it does not jump back");
        assert_eq!(pick(201, InUse, Awake), "a", "work counts at once");
        assert_eq!(pick(202, Asleep, Fixed), "b", "so does a screen while the other sleeps");
        assert_eq!((pick(300, Awake, Asleep), pick(329, Awake, Asleep), pick(330, Awake, Asleep)), ("b".into(), "b".into(), "a".into()));
        assert_eq!(m.pick(331_000, &[("b", Asleep)]), Some("b".into()), "the only one left");
        assert_eq!((m.pick(332_000, &[]), Main::default().pick(0, &[("a", Asleep), ("b", Awake)])), (None, Some("b".into())));
    }

    #[test]
    fn cards_have_names_people_know_and_a_plain_one_without_the_list() {
        let name = |v, d| shown_name(v, pci_name(laptop((NVIDIA, 1), "nvidia", None).root(), v, d).as_deref());
        assert_eq!(name(NVIDIA, 0x28e0), "NVIDIA GeForce RTX 4060 Max-Q / Mobile");
        assert_eq!(name(AMD, 0x7480), "AMD Radeon RX 7600M XT");
        assert_eq!(name(INTEL, 0xa7a0), "Intel Iris Xe Graphics");
        assert_eq!(name(INTEL, 0x56a0), "Intel Arc A770");
        assert_eq!(name(INTEL, 0x64a0), "Intel Arc Graphics 130V/140V");
        assert_eq!(name(INTEL, 0x7d55), "Intel Arc Graphics");
        assert_eq!(name(INTEL, 0x0412), "Intel graphics", "a description of the processor is no name");
        assert_eq!(name(0x1af4, 0x1050), "Virtio 1.0 GPU");
        assert_eq!([name(NVIDIA, 9), name(AMD, 9), name(INTEL, 9), name(0x1234, 0x1111)], ["NVIDIA graphics card", "AMD Radeon Graphics", "Intel graphics", "Graphics card"]);
        assert_eq!(pci_name(Path::new("/nonexistent"), INTEL, 0xa7a0), None);
    }

    #[test]
    fn what_is_no_graphics_card_or_has_no_driver_is_left_out_unless_it_is_all_there_is() {
        let pc = Pc::new("3\n");
        pc.put("0000:02:00.0", "class", "0x020000\n");
        pc.put("0000:03:00.1", "class", "0x038000\n"); // the second half of an old card
        pc.put("0000:03:00.1", "vendor", "0x1002\n");
        let list = |pc: &Pc| pc.cards().round(0).into_iter().map(|t| (t.card.address, t.card.kind)).collect::<Vec<_>>();
        assert_eq!(list(&pc), [("0000:03:00.1".to_string(), GpuKind::Discrete)]);
        pc.card("0000:00:02.0", (INTEL, 0xa7a0), "i915", "enabled", "on", None);
        assert_eq!(list(&pc), [("0000:00:02.0".to_string(), GpuKind::Integrated)]);
        // No PCI card: a small board's own graphics.
        let board = Pc::new("0\n");
        put(board.root(), "sys/devices/platform/gpu/uevent", "");
        fs::create_dir_all(board.root().join("sys/class/drm/card0")).unwrap();
        symlink("../../../devices/platform/gpu", board.root().join("sys/class/drm/card0/device")).unwrap();
        assert_eq!(list(&board), [("gpu".to_string(), GpuKind::Other)]);
        assert!(list(&Pc::new("3\n")).is_empty());
    }

    #[test]
    fn amds_built_in_graphics_are_told_from_a_separate_card() {
        let pc = laptop((AMD, 0x7480), "amdgpu", Some(5000));
        pc.card("0000:c3:00.0", (AMD, 0x15bf), "amdgpu", "enabled", "auto", Some(5000));
        for (function, class) in [(".1", "0x040300"), (".2", "0x108000"), (".4", "0x0c0330")] {
            pc.put(&format!("0000:c3:00{function}"), "class", class);
        }
        pc.put("0000:01:00.1", "class", "0x040300\n");
        let kinds: Vec<_> = pc.cards().round(0).into_iter().map(|t| t.card.kind).collect();
        assert_eq!(kinds, [GpuKind::Integrated, GpuKind::Discrete, GpuKind::Integrated]);
    }

    #[test]
    fn a_card_that_is_plugged_in_or_taken_away_is_noticed() {
        let pc = laptop((NVIDIA, 0x28e0), "nvidia", None);
        let c = pc.cards();
        assert_eq!(c.round(0).len(), 2);
        pc.card("0000:20:00.0", (AMD, 0x7480), "amdgpu", "disabled", "auto", Some(5000));
        assert_eq!((c.round(29_000).len(), c.round(30_000).len()), (2, 3));
        fs::remove_dir_all(pc.root().join("sys/bus/pci/devices/0000:20:00.0")).unwrap();
        assert_eq!(c.round(31_000).len(), 2);
    }
}
