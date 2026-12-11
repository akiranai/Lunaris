//! "Busy now": the same program listing as the Overview panel (`procs`), with more columns:
//! graphics memory, disk traffic and whether the program has a window. Everything here only
//! READS (/proc, the graphics library, `hyprctl clients -j`); ending a program is still
//! `procs::end_program` through the same listing tokens, there is no second way to do it.

pub mod gpu;
mod io;
mod windows;

pub use gpu::{GpuProcs, NvmlProcs};
pub use io::{IoSnap, IoStat};
pub use windows::{HyprWindows, WindowSource};

use crate::procs::{self, By, ProcSnapshot, ProgramUse};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How many programs one listing carries (the busiest first, as `procs::top` orders them).
pub const LIMIT: usize = 150;
/// The first listing has nothing to compare with: it looks twice, this far apart.
const FIRST_GAP: Duration = Duration::from_millis(500);

struct Prev {
    at: Instant,
    snap: ProcSnapshot,
    io: IoSnap,
}

/// The program file names the desktop knows as apps (from the Apps page's desktop entries).
pub type KnownApps = Box<dyn Fn() -> HashSet<String> + Send + Sync>;

/// The desktop's window list is asked for this often at most (it starts a program each time).
const WINDOWS_EVERY: Duration = Duration::from_secs(4);
/// The list of known apps (desktop entries) is read again this often.
const KNOWN_EVERY: Duration = Duration::from_secs(60);

pub struct Busy {
    known: KnownApps,
    known_cache: Mutex<Option<(Instant, HashSet<String>)>>,
    /// Program names that were seen with a window earlier in this session.
    windowed: Mutex<HashSet<String>>,
    windows: Box<dyn WindowSource>,
    windows_cache: Mutex<Option<(Instant, Option<HashSet<u32>>)>>,
    gpu: Mutex<Box<dyn GpuProcs>>,
    prev: Mutex<Option<Prev>>,
    cache: Mutex<procs::ProcCache>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Busy {
    pub fn new(windows: Box<dyn WindowSource>, gpu: Box<dyn GpuProcs>, known: KnownApps) -> Busy {
        Busy {
            known,
            known_cache: Mutex::new(None),
            windowed: Mutex::new(HashSet::new()),
            windows,
            windows_cache: Mutex::new(None),
            gpu: Mutex::new(gpu),
            prev: Mutex::new(None),
            cache: Mutex::new(procs::ProcCache::default()),
        }
    }

    /// One listing, labelled with fresh tokens. Run on a worker, never on the sampler thread.
    /// No lock is held while /proc, the graphics library or hyprctl is read.
    pub fn list(&self, root: &Path, my_uid: u32) -> Vec<ProgramUse> {
        self.list_as(root, std::process::id(), my_uid)
    }

    fn list_as(&self, root: &Path, self_pid: u32, my_uid: u32) -> Vec<ProgramUse> {
        let timing = std::env::var_os("LUNARIS_BUSY_TIMING").is_some();
        let t0 = Instant::now();
        let take = || {
            // The slow facts are kept in a cache taken out of its lock for the walk, so nothing is held while /proc is read.
            let mut c = std::mem::take(&mut *lock(&self.cache));
            let s = procs::snapshot_cached(root, procs::page_size(), self_pid, &mut c);
            *lock(&self.cache) = c;
            s
        };
        let prev = lock(&self.prev).take().filter(|p| p.at.elapsed() < Duration::from_secs(10));
        let prev = prev.unwrap_or_else(|| {
            let snap = take();
            let io = io::read_all(root, &procs::top(&snap, &snap, By::Busy, my_uid, LIMIT));
            let at = Instant::now();
            std::thread::sleep(FIRST_GAP);
            Prev { at, snap, io }
        });
        let now_snap = take();
        let t_snap = t0.elapsed();
        // Only the rows that will be shown get the rest of the work.
        let mut rows = procs::top(&prev.snap, &now_snap, By::Busy, my_uid, LIMIT);
        let now_io = io::read_all(root, &rows);
        let at = Instant::now();
        let gpu = lock(&self.gpu).read();
        let window_pids = self.window_pids();
        decorate(&mut rows, &prev.io, &now_io, at.duration_since(prev.at).as_secs_f64(), gpu.as_ref(), window_pids.as_ref(), &now_snap);
        mark_known(&mut rows, &self.known_apps(), &mut lock(&self.windowed));
        procs::label(&mut rows);
        *lock(&self.prev) = Some(Prev { at, snap: now_snap, io: now_io });
        if timing {
            eprintln!("busy tick: {:?} in all, {:?} reading /proc, {} slow reads so far", t0.elapsed(), t_snap, lock(&self.cache).slow_reads);
        }
        rows
    }

    /// Where the windows are, asked for at most every four seconds.
    fn window_pids(&self) -> Option<HashSet<u32>> {
        if let Some((at, w)) = &*lock(&self.windows_cache) {
            if at.elapsed() < WINDOWS_EVERY {
                return w.clone();
            }
        }
        let w = self.windows.window_pids();
        *lock(&self.windows_cache) = Some((Instant::now(), w.clone()));
        w
    }

    /// The desktop entries' program names (lower case), read again once a minute.
    fn known_apps(&self) -> HashSet<String> {
        if let Some((at, k)) = &*lock(&self.known_cache) {
            if at.elapsed() < KNOWN_EVERY {
                return k.clone();
            }
        }
        let k: HashSet<String> = (self.known)().into_iter().map(|n| n.to_lowercase()).collect();
        // An empty answer (the list is not built yet) is not kept for a minute.
        if !k.is_empty() {
            *lock(&self.known_cache) = Some((Instant::now(), k.clone()));
        }
        k
    }
}

/// Marks the programs the desktop knows as apps: a desktop entry names their program file, or they had a window
/// earlier in this session. Whether a program may be closed does not depend on this (only the owner, critical names
/// and services decide that); this only decides "Running without a window" and the extra sentence in the question.
pub fn mark_known(rows: &mut [ProgramUse], known: &HashSet<String>, windowed: &mut HashSet<String>) {
    for r in rows.iter() {
        if r.has_window == Some(true) && !r.exe.is_empty() {
            windowed.insert(r.exe.to_lowercase());
        }
    }
    let cut = |n: &str| n.chars().take(15).collect::<String>();
    for r in rows {
        let name = r.exe.to_lowercase();
        r.known_app = known.contains(&name) || known.iter().any(|k| cut(k) == name) || windowed.contains(&name);
    }
}

/// Adds the Busy now columns to `rows`.
/// - graphics memory: the sum over the program's processes; `None` for all when the library cannot say;
/// - disk: per-second change of each readable process's counters between the two looks, summed;
///   `None` when none of its processes can be read or none was there at the first look;
/// - window: a program has one when any of its processes owns a window, or a window's owner folds into it
///   (the same folding the listing uses); `None` for all when the window list is unknown.
pub fn decorate(rows: &mut [ProgramUse], prev_io: &IoSnap, now_io: &IoSnap, elapsed_s: f64, gpu: Option<&HashMap<u32, u64>>, window_pids: Option<&HashSet<u32>>, snap: &ProcSnapshot) {
    let roots: Option<HashSet<String>> = window_pids.map(|w| w.iter().filter_map(|&p| snap.root_of(p)).map(|r| r.to_string()).collect());
    for r in rows {
        r.gpu_mem_bytes = gpu.map(|m| r.pids.iter().filter_map(|p| m.get(p)).sum());
        let (read, write) = io::rates(prev_io, now_io, elapsed_s, r);
        r.disk_read_bps = read;
        r.disk_write_bps = write;
        r.has_window = match (window_pids, &roots) {
            (Some(w), Some(roots)) => Some(r.pids.iter().any(|p| w.contains(p)) || roots.contains(&r.key)),
            _ => None,
        };
    }
}

#[cfg(test)]
mod tests;
