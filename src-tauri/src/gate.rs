//! The one gate every password-asking action goes through. A failed or closed
//! password prompt counts toward a lockout, so at most one such action exists
//! at a time in the whole app, and once a quit was asked for none may start.

use std::sync::{Arc, Mutex, MutexGuard};

/// What holds the gate, in plain words, for the whole-drive scan and the cleaner.
pub const SCAN: &str = "whole-drive scan";
pub const CLEANUP: &str = "cleanup";
pub const SNAPSHOTS: &str = "snapshots";
pub const SENSORS: &str = "sensor driver";
pub const SELFTEST: &str = "drive self-test";
pub const MOUNTING: &str = "drive mounting";
pub const SERVICE: &str = "service start";
pub const FILES_CHECK: &str = "check of the files";

/// What to tell the owner when another action holds the gate: says what is busy.
pub fn busy_text(holder: &str) -> String {
    match holder {
        SCAN => "A whole-drive scan is running. Wait for it to finish.".to_string(),
        CLEANUP => "A cleanup is running. Wait for it to finish.".to_string(),
        SNAPSHOTS => "A snapshot action is running. Wait for it to finish.".to_string(),
        SENSORS => "The sensor driver is being tried. Wait for it to finish.".to_string(),
        SELFTEST => "A drive self-test is waiting for its password window. Answer or close it first.".to_string(),
        SERVICE => "A service is waiting for its password window. Answer or close it first.".to_string(),
        MOUNTING => "A drive is being mounted or unmounted and the system may be waiting for its password window. Answer or close it first.".to_string(),
        FILES_CHECK => "The check of a drive's files is waiting for its password window. Answer or close it first.".to_string(),
        _ => "Another password window is open right now. Finish or close it first.".to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateRefusal {
    /// Another password-asking action holds the gate; says which.
    Busy(&'static str),
    /// Quit was requested: nothing new starts.
    Closing,
}

#[derive(Default)]
struct State {
    holder: Option<&'static str>,
    closing: bool,
}

#[derive(Clone, Default)]
pub struct PromptGate(Arc<Mutex<State>>);

/// Held while a password-asking action is going; dropping it (also while a
/// thread unwinds from a panic) opens the gate again.
pub struct GateGuard(Arc<Mutex<State>>);

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl PromptGate {
    pub fn new() -> PromptGate {
        PromptGate::default()
    }

    /// Takes the gate for `what`, or says why not. `Closing` wins over `Busy`.
    pub fn try_begin(&self, what: &'static str) -> Result<GateGuard, GateRefusal> {
        let mut s = lock(&self.0);
        if s.closing {
            return Err(GateRefusal::Closing);
        }
        if let Some(h) = s.holder {
            return Err(GateRefusal::Busy(h));
        }
        s.holder = Some(what);
        Ok(GateGuard(self.0.clone()))
    }

    /// What holds the gate right now, if anything.
    pub fn busy(&self) -> Option<&'static str> {
        lock(&self.0).holder
    }

    /// One step for leaving: if nothing is in flight, marks the gate closing
    /// (nothing may start afterwards) and returns Ok; otherwise returns the
    /// label of what is busy and leaves the gate as it was.
    pub fn close_if_free(&self) -> Result<(), &'static str> {
        let mut s = lock(&self.0);
        if let Some(h) = s.holder {
            return Err(h);
        }
        s.closing = true;
        Ok(())
    }

    /// Quit was asked for: from now on every `try_begin` is refused.
    pub fn set_closing(&self) {
        lock(&self.0).closing = true;
    }
}

impl Drop for GateGuard {
    fn drop(&mut self) {
        lock(&self.0).holder = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_begin_is_refused_while_held() {
        let g = PromptGate::new();
        let _a = g.try_begin("one").unwrap();
        assert_eq!(g.try_begin("two").err(), Some(GateRefusal::Busy("one")));
        assert_eq!(g.clone().try_begin("two").err(), Some(GateRefusal::Busy("one")), "clones share the gate");
    }

    #[test]
    fn guard_drop_releases() {
        let g = PromptGate::new();
        drop(g.try_begin("one").unwrap());
        assert_eq!(g.busy(), None);
        assert!(g.try_begin("two").is_ok());
    }

    #[test]
    fn guard_releases_on_panic() {
        let g = PromptGate::new();
        let g2 = g.clone();
        let r = std::thread::spawn(move || {
            let _held = g2.try_begin("one").unwrap();
            panic!("boom");
        })
        .join();
        assert!(r.is_err());
        assert_eq!(g.busy(), None);
        assert!(g.try_begin("two").is_ok());
    }

    #[test]
    fn closing_refuses_everything() {
        let g = PromptGate::new();
        g.set_closing();
        assert_eq!(g.try_begin("one").err(), Some(GateRefusal::Closing));
        assert_eq!(g.busy(), None);
    }

    #[test]
    fn closing_does_not_cut_off_what_already_holds_the_gate() {
        let g = PromptGate::new();
        let _a = g.try_begin("one").unwrap();
        g.set_closing();
        assert_eq!(g.busy(), Some("one"), "quit still waits for it");
        assert_eq!(g.try_begin("two").err(), Some(GateRefusal::Closing));
    }

    #[test]
    fn close_if_free_reports_busy_and_leaves_gate_open() {
        let g = PromptGate::new();
        let a = g.try_begin(SCAN).unwrap();
        assert_eq!(g.close_if_free(), Err("whole-drive scan"));
        drop(a);
        assert!(g.try_begin("two").is_ok(), "a refused close must not mark the gate closing");
    }

    #[test]
    fn close_if_free_closes_when_nothing_is_in_flight() {
        let g = PromptGate::new();
        assert_eq!(g.close_if_free(), Ok(()));
        assert_eq!(g.try_begin("one").err(), Some(GateRefusal::Closing));
    }

    #[test]
    fn busy_text_says_what_is_busy() {
        assert!(busy_text(SCAN).starts_with("A whole-drive scan is running"));
        assert!(busy_text(CLEANUP).starts_with("A cleanup is running"));
        assert!(busy_text(SNAPSHOTS).contains("snapshot"));
        assert!(busy_text(SENSORS).contains("sensor driver"));
        assert!(busy_text(SELFTEST).contains("self-test"));
        assert!(busy_text(FILES_CHECK).starts_with("The check of a drive's files"));
        assert!(busy_text("something else").starts_with("Another password window"));
    }

    #[test]
    fn busy_names_the_holder() {
        let g = PromptGate::new();
        assert_eq!(g.busy(), None);
        let a = g.try_begin(SCAN).unwrap();
        assert_eq!(g.busy(), Some("whole-drive scan"));
        drop(a);
        let _b = g.try_begin(CLEANUP).unwrap();
        assert_eq!(g.busy(), Some("cleanup"));
    }

    #[test]
    fn many_threads_race_and_exactly_one_wins() {
        let g = PromptGate::new();
        let barrier = Arc::new(std::sync::Barrier::new(16));
        let hs: Vec<_> = (0..16)
            .map(|_| {
                let (g, b) = (g.clone(), barrier.clone());
                std::thread::spawn(move || {
                    b.wait();
                    g.try_begin("racer").ok().map(|guard| {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        drop(guard);
                    })
                })
            })
            .collect();
        let wins = hs.into_iter().filter_map(|h| h.join().unwrap()).count();
        assert_eq!(wins, 1);
        assert_eq!(g.busy(), None);
    }
}
