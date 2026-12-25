//! Graphics memory per program, from the NVIDIA management library (the one `sample/gpu.rs` loads).
//! Behind a small trait so tests use a fake. Other cards: no answer, and the column stays hidden.

use crate::sample::cards::{Cards, Touch, Turn};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub trait GpuProcs: Send {
    /// Bytes of graphics memory per process id, or `None` when the card or library cannot say.
    fn read(&mut self) -> Option<HashMap<u32, u64>>;
}

const RETRY_EVERY: Duration = Duration::from_secs(30);

type Procs = HashMap<u32, u64>;
type NvmlResult<T> = Result<T, nvml_wrapper::error::NvmlError>;

pub struct NvmlProcs {
    cards: Arc<Cards>,
    library: Box<dyn Library>,
    /// The last answer about each card that could sleep, by its address: it stands while the card is left alone.
    kept: HashMap<String, Procs>,
}

/// What `NvmlProcs` needs of NVIDIA's library; a test has a stand-in.
trait Library: Send {
    /// The programs on every card (`None`), or on the ones at these addresses and no other, card by card.
    fn ask(&mut self, only: Option<&[String]>) -> Option<Vec<Procs>>;
    /// Closes the library if it is open.
    fn let_go(&mut self);
}

#[derive(Default)]
struct NvmlLibrary {
    nvml: Option<nvml_wrapper::Nvml>,
    next_try: Option<Instant>,
}

/// What one listing does about NVIDIA's cards.
#[derive(Debug, PartialEq)]
enum Plan {
    /// There is nobody to ask.
    Nothing,
    /// No card here can ever sleep: all are asked and the library stays open.
    All,
    /// Only the ones at these addresses, and the library is closed again: open, it may keep a card awake.
    Only(Vec<String>),
}

/// `turns`: every graphics card as the sampler last treated it. Forgets what `kept` has of a card that sleeps.
fn plan(turns: Option<Vec<Turn>>, kept: &mut HashMap<String, Procs>) -> Plan {
    let Some(turns) = turns else { return Plan::Nothing };
    let nvidia: Vec<&Turn> = turns.iter().filter(|t| t.card.driver.as_deref() == Some("nvidia")).collect();
    kept.retain(|a, _| nvidia.iter().any(|t| t.card.address == *a && t.touch != Touch::Asleep));
    if nvidia.is_empty() && !turns.is_empty() {
        return Plan::Nothing;
    }
    if nvidia.iter().all(|t| t.stays_awake && t.touch == Touch::Ask) {
        return Plan::All;
    }
    Plan::Only(nvidia.iter().filter(|t| t.touch == Touch::Ask).map(|t| t.card.address.clone()).collect())
}

fn sum(cards: impl Iterator<Item = Procs>) -> Procs {
    let mut out = Procs::new();
    for (pid, b) in cards.flatten() {
        *out.entry(pid).or_insert(0) += b;
    }
    out
}

impl NvmlLibrary {
    fn read_card(d: &nvml_wrapper::Device) -> Procs {
        use nvml_wrapper::enums::device::UsedGpuMemory;
        // A program may be listed as both graphics and compute: take the larger figure, once per card.
        let mut card = Procs::new();
        for list in [d.running_graphics_processes(), d.running_compute_processes()] {
            for p in list.unwrap_or_default() {
                if let UsedGpuMemory::Used(b) = p.used_gpu_memory {
                    let e = card.entry(p.pid).or_insert(0);
                    *e = (*e).max(b);
                }
            }
        }
        card
    }

    fn read_cards(n: &nvml_wrapper::Nvml, only: Option<&[String]>) -> NvmlResult<Vec<Procs>> {
        match only {
            None => (0..n.device_count()?).map(|i| Ok(Self::read_card(&n.device_by_index(i)?))).collect(),
            Some(addresses) => addresses.iter().map(|a| Ok(Self::read_card(&n.device_by_pci_bus_id(a.as_str())?))).collect(),
        }
    }
}

impl Library for NvmlLibrary {
    /// Opens the library when it is closed, at most every 30 seconds while that fails.
    fn ask(&mut self, only: Option<&[String]>) -> Option<Vec<Procs>> {
        if self.nvml.is_none() {
            if self.next_try.is_some_and(|t| Instant::now() < t) {
                return None;
            }
            self.next_try = Some(Instant::now() + RETRY_EVERY);
            self.nvml = nvml_wrapper::Nvml::init().ok();
        }
        match Self::read_cards(self.nvml.as_ref()?, only) {
            Ok(v) => Some(v),
            Err(_) => {
                self.nvml = None;
                None
            }
        }
    }

    fn let_go(&mut self) {
        if self.nvml.take().is_some() {
            self.next_try = None;
        }
    }
}

impl NvmlProcs {
    pub fn new(cards: Arc<Cards>) -> Self {
        Self::with(cards, Box::new(NvmlLibrary::default()))
    }

    fn with(cards: Arc<Cards>, library: Box<dyn Library>) -> Self {
        Self { cards, library, kept: HashMap::new() }
    }
}

impl GpuProcs for NvmlProcs {
    fn read(&mut self) -> Option<Procs> {
        let only = match plan(self.cards.for_others(), &mut self.kept) {
            Plan::All => return self.library.ask(None).map(|v| sum(v.into_iter())),
            Plan::Nothing => Vec::new(),
            Plan::Only(addresses) => addresses,
        };
        if !only.is_empty() {
            let read = self.library.ask(Some(&only)).unwrap_or_default();
            // A card that was asked and gave nothing has no answer to keep.
            self.kept.retain(|a, _| !only.contains(a));
            self.kept.extend(only.into_iter().zip(read));
        }
        // This is asked only while the page is open: what is held now would be held for as long as Lunaris runs.
        self.library.let_go();
        (!self.kept.is_empty()).then(|| sum(self.kept.values().cloned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::cards::tests::{laptop, Pc, DGPU};
    use crate::sample::cards::{AMD, NVIDIA};

    #[test]
    fn programs_are_looked_up_only_on_a_card_that_is_in_use() {
        let pc = laptop((NVIDIA, 0x28e0), "nvidia", None);
        let c = pc.cards();
        let mut kept = HashMap::new();
        assert_eq!(plan(c.for_others(), &mut kept), Plan::Nothing, "before the first sample");
        c.round(0);
        assert_eq!(plan(c.for_others(), &mut kept), Plan::Only(vec![]), "awake, nothing to do");
        c.answered(DGPU, 0, Some(60.0), None);
        assert_eq!(plan(c.for_others(), &mut kept), Plan::Only(vec![DGPU.into()]));
        // The last answer stands while the card rests and is forgotten when it sleeps.
        kept.insert(DGPU.into(), Procs::from([(7, 100)]));
        c.answered(DGPU, 1000, Some(0.0), None);
        c.answered(DGPU, 40_000, Some(0.0), None);
        c.round(41_000);
        assert_eq!(plan(c.for_others(), &mut kept), Plan::Only(vec![DGPU.into()]), "once after the sampler's question");
        assert_eq!((plan(c.for_others(), &mut kept), kept.len()), (Plan::Only(vec![]), 1));
        pc.status(DGPU, "suspended");
        c.round(42_000);
        assert_eq!((plan(c.for_others(), &mut kept), kept.len()), (Plan::Only(vec![]), 0));
    }

    #[test]
    fn a_desktops_cards_are_asked_as_ever_and_other_makers_cards_not_at_all() {
        let desk = Pc::new("3\n");
        desk.card(DGPU, (NVIDIA, 0x28e0), "nvidia", "enabled", "auto", None).card("0000:0d:00.0", (AMD, 0x13c0), "amdgpu", "disabled", "on", None);
        desk.put(DGPU, "boot_vga", "1\n");
        let c = desk.cards();
        c.round(0);
        assert_eq!(plan(c.for_others(), &mut HashMap::new()), Plan::All);
        let pc = laptop((AMD, 0x7480), "amdgpu", Some(5000));
        let amd = pc.cards();
        amd.round(0);
        assert_eq!(plan(amd.for_others(), &mut HashMap::new()), Plan::Nothing);
        // No list of cards at all: the library is tried, as before.
        let pc = Pc::new("3\n");
        let bare = pc.cards();
        bare.round(0);
        assert_eq!(plan(bare.for_others(), &mut HashMap::new()), Plan::All);
    }

    /// Notes every question and whether the library is open.
    #[derive(Clone, Default)]
    struct Stand(Arc<std::sync::Mutex<(usize, bool)>>);
    impl Library for Stand {
        fn ask(&mut self, only: Option<&[String]>) -> Option<Vec<Procs>> {
            let mut g = self.0.lock().unwrap();
            *g = (g.0 + 1, true);
            Some(vec![Procs::from([(7, 100)]); only.map_or(1, <[String]>::len)])
        }
        fn let_go(&mut self) {
            self.0.lock().unwrap().1 = false;
        }
    }

    fn procs(pc: &Pc) -> (Arc<Cards>, NvmlProcs, Stand) {
        let (c, lib) = (Arc::new(pc.cards()), Stand::default());
        (c.clone(), NvmlProcs::with(c, Box::new(lib.clone())), lib)
    }

    #[test]
    fn the_library_is_never_left_open_on_a_card_that_could_sleep_once_its_monitor_is_gone() {
        // The page may be closed when the monitor is unplugged: nobody would come back to close it.
        let pc = laptop((NVIDIA, 0x28e0), "nvidia", None);
        pc.put(DGPU, "drm/card01/card01-eDP-1/enabled", "enabled\n");
        let (c, mut p, lib) = procs(&pc);
        c.round(0);
        assert_eq!((p.read(), *lib.0.lock().unwrap()), (Some(Procs::from([(7, 100)])), (1, false)));
        // A desktop's own card: open as ever.
        let desk = Pc::new("3\n");
        desk.card(DGPU, (NVIDIA, 0x28e0), "nvidia", "enabled", "auto", None);
        desk.put(DGPU, "boot_vga", "1\n");
        let (c, mut p, lib) = procs(&desk);
        c.round(0);
        assert_eq!((p.read().is_some(), *lib.0.lock().unwrap()), (true, (1, true)));
        // It is handed to a virtual machine: nothing of it is held any longer.
        std::fs::remove_dir_all(desk.root().join("sys/bus/pci/devices").join(DGPU)).unwrap();
        desk.card("0000:0d:00.0", (AMD, 0x13c0), "amdgpu", "enabled", "on", None);
        c.round(1000);
        assert_eq!((p.read(), *lib.0.lock().unwrap()), (None, (1, false)));
    }

    #[test]
    fn a_card_that_holds_a_model_and_does_nothing_shows_whose_memory_it_is() {
        // A second card in a desktop, awake at 0 % load because a program keeps its memory in use.
        let desk = Pc::new("3\n");
        desk.card("0000:0d:00.0", (AMD, 0x13c0), "amdgpu", "enabled", "on", None).card(DGPU, (NVIDIA, 0x28e0), "nvidia", "disabled", "auto", None);
        desk.put("0000:0d:00.0", "boot_vga", "1\n");
        let (c, mut p, lib) = procs(&desk);
        for t in 0..60 {
            if c.round(t * 1000).iter().any(|t| t.card.address == DGPU && t.touch == Touch::Ask) {
                c.answered(DGPU, t * 1000, Some(0.0), None);
            }
            assert_eq!(p.read(), Some(Procs::from([(7, 100)])), "second {t}");
        }
        assert_eq!(*lib.0.lock().unwrap(), (3, false), "asked as rarely as the sampler does");
    }

    #[test]
    fn a_program_on_two_cards_counts_both() {
        assert_eq!(sum([Procs::from([(1, 5), (2, 7)]), Procs::from([(1, 10)])].into_iter()), Procs::from([(1, 15), (2, 7)]));
    }
}
