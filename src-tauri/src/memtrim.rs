//! Gives freed memory back to the system. glibc keeps what a big scan or a duplicate check freed (in
//! per-thread pools) until `malloc_trim` is asked to return it, so a map that was dropped still showed as
//! resident memory. This is called after each large drop, always on its own short thread and never on the
//! sampler thread. On a system without glibc it does nothing.

use std::sync::atomic::{AtomicBool, Ordering};

static PENDING: AtomicBool = AtomicBool::new(false);

/// Resident memory of this process in kB (`/proc/self/statm`), for the numbers a test prints.
pub fn rss_kb() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages * 4)
}

/// Returns freed memory to the system now (blocks for as long as the walk of the pools takes).
#[cfg(target_env = "gnu")]
pub fn trim_now() {
    // SAFETY: malloc_trim only reads and releases the allocator's own free memory.
    unsafe {
        libc::malloc_trim(0);
    }
}

#[cfg(not(target_env = "gnu"))]
pub fn trim_now() {}

/// Trims shortly from now on a worker thread (the dropped value has been released by then). Calls that
/// arrive while one is waiting are folded into it.
pub fn trim_later() {
    if PENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new().name("lunaris-trim".into()).spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(300));
        PENDING.store(false, Ordering::SeqCst);
        trim_now();
    });
    if spawned.is_err() {
        PENDING.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a large fake scan map, drops it and prints the resident memory before and after the trim.
    /// Run by hand: `cargo test --lib memtrim -- --ignored --nocapture`.
    #[test]
    #[ignore = "prints memory numbers; run by hand"]
    fn a_dropped_big_map_goes_back_to_the_system_after_a_trim() {
        use std::collections::HashMap;
        let start = rss_kb().unwrap();
        // Many small allocations from several threads, like the scanner's per-thread listings.
        let parts: Vec<_> = (0..4)
            .map(|t| {
                std::thread::spawn(move || {
                    let mut m: HashMap<std::path::PathBuf, (u64, Vec<String>)> = HashMap::new();
                    for i in 0..400_000u64 {
                        m.insert(std::path::PathBuf::from(format!("/home/user/some/deep/folder/{t}/file-{i}.dat")), (i, vec![format!("name-{i}")]));
                    }
                    m
                })
            })
            .collect();
        let maps: Vec<_> = parts.into_iter().map(|h| h.join().unwrap()).collect();
        let built = rss_kb().unwrap();
        drop(maps);
        let dropped = rss_kb().unwrap();
        trim_now();
        let trimmed = rss_kb().unwrap();
        println!("RSS kB: start {start}, map built {built}, after drop {dropped}, after malloc_trim {trimmed}");
        assert!(trimmed <= dropped, "a trim never grows the process");
        #[cfg(target_env = "gnu")]
        assert!(trimmed + 20_000 < dropped, "the trim should give back what the freed map left behind");
    }

    #[test]
    fn a_trim_can_be_asked_for_many_times_and_rss_is_readable() {
        trim_later();
        trim_later();
        trim_now();
        assert!(rss_kb().is_some_and(|k| k > 0));
    }
}
