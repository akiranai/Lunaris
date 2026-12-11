//! The pattern every periodic background check follows: the sampler's own tick only decides (cheap,
//! on the injected clock), and the work runs on one short worker thread at a time. A check that is still
//! going makes the next turn skip; the "in flight" flag is cleared by a drop guard, also when the worker panics.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Clears the "a check is in flight" flag when it goes out of scope (also while a thread unwinds).
pub struct Flight(Arc<AtomicBool>);

impl Flight {
    /// Takes the flag, or `None` when a check is already in flight.
    pub fn take(flag: &Arc<AtomicBool>) -> Option<Flight> {
        (!flag.swap(true, Ordering::SeqCst)).then(|| Flight(flag.clone()))
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// True (and the turn is used up) when `gap` seconds have passed since the last turn, or there was none.
/// A clock that went backwards counts as a fresh turn.
pub fn every(last: &mut Option<i64>, now_s: i64, gap: i64) -> bool {
    match *last {
        Some(t) if now_s >= t && now_s - t < gap => false,
        _ => {
            *last = Some(now_s);
            true
        }
    }
}

/// Runs `f` on a worker thread; a panic in it ends that run only.
pub fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(name.to_string()).spawn(move || {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flight_is_taken_once_and_given_back_also_on_panic() {
        let flag = Arc::new(AtomicBool::new(false));
        let a = Flight::take(&flag).unwrap();
        assert!(Flight::take(&flag).is_none());
        drop(a);
        assert!(Flight::take(&flag).is_some(), "given back on drop");
        let f2 = flag.clone();
        let _ = std::thread::spawn(move || {
            let _g = Flight::take(&f2).unwrap();
            panic!("boom");
        })
        .join();
        assert!(Flight::take(&flag).is_some(), "given back after a panic");
    }

    #[test]
    fn every_paces_on_the_injected_clock() {
        let mut last = None;
        assert!(every(&mut last, 1000, 60));
        assert!(!every(&mut last, 1059, 60));
        assert!(every(&mut last, 1060, 60));
        assert!(every(&mut last, 5, 60), "a clock that went back is a fresh turn");
    }
}
