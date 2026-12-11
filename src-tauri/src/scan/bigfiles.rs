//! The biggest files of a home scan, kept while the walk runs. Two small heaps, so memory stays
//! the same however many files the walk sees: the 50 largest files, and the 200 largest files that
//! have not been opened for a year. A file smaller than the smallest one kept is turned away with
//! one atomic read and no lock, so the walk is not slowed.

use super::protect::is_protected;
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

pub const LARGEST: usize = 50;
pub const STALE: usize = 200;
/// "Not opened in a year".
pub const STALE_AFTER_S: i64 = 365 * 86_400;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct BigFile {
    /// Space taken on disk (blocks), the same measure as the rest of the scan. First, so files order by size.
    pub size: u64,
    pub path: PathBuf,
    pub mtime_s: i64,
    pub atime_s: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BigFiles {
    /// Biggest first.
    pub largest: Vec<BigFile>,
    /// Not opened for a year, biggest first.
    pub stale: Vec<BigFile>,
}

struct Heaps {
    largest: BinaryHeap<Reverse<BigFile>>,
    stale: BinaryHeap<Reverse<BigFile>>,
}

pub struct BigCollector {
    now_s: i64,
    protected: Vec<PathBuf>,
    caps: (usize, usize),
    /// The size a file must beat to get in (0 until that list is full).
    largest_floor: AtomicU64,
    stale_floor: AtomicU64,
    heaps: Mutex<Heaps>,
}

fn push(heap: &mut BinaryHeap<Reverse<BigFile>>, cap: usize, f: BigFile) -> u64 {
    if heap.len() < cap {
        heap.push(Reverse(f));
    } else if heap.peek().is_some_and(|Reverse(min)| f > *min) {
        heap.pop();
        heap.push(Reverse(f));
    }
    if heap.len() >= cap { heap.peek().map_or(0, |Reverse(m)| m.size) } else { 0 }
}

impl BigCollector {
    pub fn new(now_s: i64, protected: Vec<PathBuf>) -> BigCollector {
        BigCollector::with_caps(now_s, protected, LARGEST, STALE)
    }

    pub fn with_caps(now_s: i64, protected: Vec<PathBuf>, largest: usize, stale: usize) -> BigCollector {
        BigCollector {
            now_s,
            protected,
            caps: (largest, stale),
            largest_floor: AtomicU64::new(0),
            stale_floor: AtomicU64::new(0),
            heaps: Mutex::new(Heaps { largest: BinaryHeap::new(), stale: BinaryHeap::new() }),
        }
    }

    /// Offers one regular file. `size` is its allocated size.
    pub fn offer(&self, path: &Path, size: u64, mtime_s: i64, atime_s: i64) {
        if size == 0 {
            return;
        }
        let stale = atime_s < self.now_s - STALE_AFTER_S;
        let wants_large = self.caps.0 > 0 && size > self.largest_floor.load(Ordering::Relaxed);
        let wants_stale = stale && self.caps.1 > 0 && size > self.stale_floor.load(Ordering::Relaxed);
        if !wants_large && !wants_stale {
            return;
        }
        // Protected folders (AI models) never appear in either list.
        if is_protected(path, &self.protected) {
            return;
        }
        let file = BigFile { size, path: path.to_path_buf(), mtime_s, atime_s };
        let mut g = self.heaps.lock().unwrap_or_else(|e| e.into_inner());
        if wants_large {
            let floor = push(&mut g.largest, self.caps.0, file.clone());
            self.largest_floor.store(floor, Ordering::Relaxed);
        }
        if wants_stale {
            let floor = push(&mut g.stale, self.caps.1, file);
            self.stale_floor.store(floor, Ordering::Relaxed);
        }
    }

    /// The two lists, biggest first.
    pub fn finish(&self) -> BigFiles {
        let g = self.heaps.lock().unwrap_or_else(|e| e.into_inner());
        let sorted = |h: &BinaryHeap<Reverse<BigFile>>| {
            let mut v: Vec<BigFile> = h.iter().map(|Reverse(f)| f.clone()).collect();
            v.sort_by(|a, b| b.cmp(a));
            v
        };
        BigFiles { largest: sorted(&g.largest), stale: sorted(&g.stale) }
    }
}

impl BigFiles {
    /// Forgets a trashed file, or everything under a trashed folder.
    pub fn forget(&mut self, path: &Path) {
        self.largest.retain(|f| !f.path.starts_with(path));
        self.stale.retain(|f| !f.path.starts_with(path));
    }

    pub fn is_empty(&self) -> bool {
        self.largest.is_empty() && self.stale.is_empty()
    }
}

/// One row for the window.
#[derive(Debug, Clone, Serialize)]
pub struct BigRow {
    pub name: String,
    /// The folder it is in, with the home folder written as `~`.
    pub folder: String,
    #[serde(serialize_with = "crate::paths::lossy_path")]
    pub path: PathBuf,
    pub size: u64,
    pub mtime_s: i64,
    pub atime_s: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BigView {
    /// False until a finished home scan has produced the lists.
    pub ready: bool,
    pub scanning: bool,
    pub note: Option<String>,
    pub largest: Vec<BigRow>,
    pub stale: Vec<BigRow>,
}

pub const SCAN_FIRST: &str = "Scan your home folder first (Folders tab), then the biggest files are listed here.";
pub const STILL_SCANNING: &str = "The scan is still running. The lists appear when it is done.";

fn row(f: &BigFile, home: &Path) -> BigRow {
    let folder = f.path.parent().map(|p| match p.strip_prefix(home) {
        Ok(rel) if rel.as_os_str().is_empty() => "~".to_string(),
        Ok(rel) => format!("~/{}", rel.to_string_lossy()),
        Err(_) => p.to_string_lossy().into_owned(),
    });
    BigRow {
        name: f.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        folder: folder.unwrap_or_default(),
        path: f.path.clone(),
        size: f.size,
        mtime_s: f.mtime_s,
        atime_s: f.atime_s,
    }
}

pub fn view(big: Option<&BigFiles>, scanning: bool, home: &Path) -> BigView {
    match big {
        Some(b) if !scanning => BigView { ready: true, scanning: false, note: None, largest: b.largest.iter().map(|f| row(f, home)).collect(), stale: b.stale.iter().map(|f| row(f, home)).collect() },
        _ => BigView { ready: false, scanning, note: Some(if scanning { STILL_SCANNING } else { SCAN_FIRST }.to_string()), largest: vec![], stale: vec![] },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;
    const OLD: i64 = NOW - STALE_AFTER_S - 10;

    fn offer(c: &BigCollector, p: &str, size: u64, atime: i64) {
        c.offer(Path::new(p), size, 5, atime);
    }

    #[test]
    fn keeps_only_the_biggest_in_order_and_never_more_than_the_cap() {
        let c = BigCollector::with_caps(NOW, vec![], 3, 3);
        for i in 1..=100u64 {
            offer(&c, &format!("/h/f{i}"), i * 10, NOW);
        }
        let b = c.finish();
        assert_eq!(b.largest.iter().map(|f| f.size).collect::<Vec<_>>(), [1000, 990, 980]);
        assert!(b.stale.is_empty());
        let g = c.heaps.lock().unwrap();
        assert_eq!(g.largest.len(), 3);
    }

    #[test]
    fn the_stale_list_holds_only_files_not_opened_for_a_year() {
        let c = BigCollector::with_caps(NOW, vec![], 10, 2);
        offer(&c, "/h/new-huge", 9000, NOW - 86_400);
        offer(&c, "/h/old-a", 100, OLD);
        offer(&c, "/h/old-b", 300, OLD);
        offer(&c, "/h/old-c", 200, OLD);
        offer(&c, "/h/edge", 400, NOW - STALE_AFTER_S + 60); // opened just under a year ago
        let b = c.finish();
        assert_eq!(b.stale.iter().map(|f| f.path.to_string_lossy().into_owned()).collect::<Vec<_>>(), ["/h/old-b", "/h/old-c"]);
        assert_eq!(b.largest.len(), 5, "every file is a candidate for the largest list");
        assert_eq!(b.largest[0].path, Path::new("/h/new-huge"));
    }

    #[test]
    fn protected_folders_and_empty_files_are_left_out() {
        let c = BigCollector::new(NOW, vec![PathBuf::from("/h/.cache/huggingface")]);
        offer(&c, "/h/.cache/huggingface/model.bin", 1 << 40, OLD);
        offer(&c, "/h/.cache/huggingface2/x", 100, OLD);
        offer(&c, "/h/empty", 0, OLD);
        let b = c.finish();
        assert_eq!(b.largest.len(), 1);
        assert_eq!(b.stale.len(), 1);
        assert_eq!(b.largest[0].path, Path::new("/h/.cache/huggingface2/x"));
    }

    #[test]
    fn equal_sizes_are_ordered_and_bounded_without_losing_the_cap() {
        let c = BigCollector::with_caps(NOW, vec![], 2, 2);
        for n in ["a", "b", "c", "d"] {
            offer(&c, &format!("/h/{n}"), 50, NOW);
        }
        assert_eq!(c.finish().largest.len(), 2);
    }

    #[test]
    fn many_threads_offering_at_once_still_give_the_right_answer() {
        let c = std::sync::Arc::new(BigCollector::with_caps(NOW, vec![], 50, 200));
        let hs: Vec<_> = (0..8u64)
            .map(|t| {
                let c = c.clone();
                std::thread::spawn(move || {
                    for i in 0..5000u64 {
                        offer(&c, &format!("/h/{t}/{i}"), t * 5000 + i + 1, if i % 2 == 0 { OLD } else { NOW });
                    }
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        let b = c.finish();
        assert_eq!(b.largest.len(), 50);
        assert_eq!(b.largest[0].size, 40_000);
        assert_eq!(b.largest[49].size, 39_951);
        assert_eq!(b.stale.len(), 200);
        assert!(b.stale.iter().all(|f| f.atime_s == OLD));
        let want_top_stale = (0..40_000u64).rev().filter(|n| (n % 5000) % 2 == 0).map(|n| n + 1).next().unwrap();
        assert_eq!(b.stale[0].size, want_top_stale);
    }

    #[test]
    fn forgetting_a_folder_drops_what_was_inside_it() {
        let c = BigCollector::new(NOW, vec![]);
        offer(&c, "/h/d/a", 10, OLD);
        offer(&c, "/h/d2/b", 20, OLD);
        offer(&c, "/h/c", 30, OLD);
        let mut b = c.finish();
        b.forget(Path::new("/h/d"));
        assert_eq!(b.largest.len(), 2, "d2 is not inside d");
        b.forget(Path::new("/h/c"));
        assert_eq!(b.stale.len(), 1);
    }

    #[test]
    fn the_view_shows_home_as_a_tilde_and_asks_for_a_scan_when_there_is_none() {
        let c = BigCollector::new(NOW, vec![]);
        offer(&c, "/h/u/Videos/a.mkv", 10, OLD);
        offer(&c, "/h/u/top.iso", 5, NOW);
        offer(&c, "/mnt/x/y", 1, NOW);
        let b = c.finish();
        let v = view(Some(&b), false, Path::new("/h/u"));
        assert!(v.ready);
        assert_eq!((v.largest[0].name.as_str(), v.largest[0].folder.as_str()), ("a.mkv", "~/Videos"));
        assert_eq!(v.largest[1].folder, "~");
        assert_eq!(v.largest[2].folder, "/mnt/x");
        let none = view(None, false, Path::new("/h/u"));
        assert!(!none.ready);
        assert_eq!(none.note.as_deref(), Some(SCAN_FIRST));
        assert_eq!(view(Some(&b), true, Path::new("/h/u")).note.as_deref(), Some(STILL_SCANNING));
    }
}
