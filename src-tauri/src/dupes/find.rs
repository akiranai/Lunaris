//! The duplicate finder's work: walk one folder, group files by size, then by a hash of their first
//! 64 KiB, then by a hash of the whole file. Reads in chunks, checks the cancel flag between chunks,
//! and pauses now and then so the rest of the computer is never starved.
//!
//! The hash is SHA-256 (the `sha2` crate was already in the dependency tree through Tauri; no new
//! crate is downloaded).

use crate::scan::{is_in_trash, is_protected, models, Trashes};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::time::Duration;

pub const MIN_SIZE: u64 = 1 << 20;
pub const MAX_FILES: usize = 200_000;
const PARTIAL: usize = 64 * 1024;
const CHUNK: usize = 256 * 1024;
/// A short rest after this many chunks (2 MiB).
const PAUSE_EVERY: usize = 8;

#[derive(Clone, Debug)]
pub struct Limits {
    pub min_size: u64,
    pub max_files: usize,
    /// The rest taken after every few chunks read. Zero in tests.
    pub pause: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { min_size: MIN_SIZE, max_files: MAX_FILES, pause: Duration::from_micros(400) }
    }
}

pub const PHASE_WALK: u8 = 0;
pub const PHASE_START: u8 = 1;
pub const PHASE_WHOLE: u8 = 2;

/// What the window may read while the work runs.
#[derive(Default)]
pub struct Progress {
    pub phase: AtomicU8,
    /// Files of the size that counts, found so far.
    pub found: AtomicU64,
    /// Files whose content was looked at (the start, or all of it).
    pub checked: AtomicU64,
    pub bytes: AtomicU64,
    pub unreadable: AtomicU64,
}

impl Progress {
    pub fn reset(&self) {
        for a in [&self.found, &self.checked, &self.bytes, &self.unreadable] {
            a.store(0, Ordering::Relaxed);
        }
        self.phase.store(PHASE_WALK, Ordering::Relaxed);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copy {
    pub path: PathBuf,
    pub size: u64,
    pub mtime_s: i64,
    pub atime_s: i64,
    pub dev: u64,
    pub ino: u64,
    /// How many names the file has (more than one: another name exists outside the checked folder).
    pub nlink: u64,
    /// Where it lies on its drive, when that could be told.
    pub on_disk: Option<super::blocks::OnDisk>,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub size: u64,
    /// SHA-256 of the whole content, in hex.
    pub hash: String,
    pub copies: Vec<Copy>,
}

impl Group {
    /// What removing every copy but one would free. Copies that are the same blocks count as one.
    pub fn wasted(&self) -> u64 {
        let places: HashSet<u64> = self.copies.iter().filter_map(|c| c.on_disk).map(|d| d.place).collect();
        let unknown = self.copies.iter().filter(|c| c.on_disk.is_none()).count();
        self.size * (places.len() + unknown).saturating_sub(1) as u64
    }

    /// `wasted` is a ceiling: something else (a snapshot, another file or name) may use the same blocks, or they are
    /// packed smaller than the file.
    pub fn at_most(&self) -> bool {
        self.wasted() > 0 && self.copies.iter().any(|c| c.nlink > 1 || !c.on_disk.is_some_and(|d| d.alone))
    }
}

#[derive(Default, Debug)]
pub struct Found {
    /// Largest waste first.
    pub groups: Vec<Group>,
    /// The walk stopped at the file limit.
    pub capped: bool,
    pub cancelled: bool,
    pub unreadable: u64,
}

pub enum Hashed {
    Done(String),
    Cancelled,
    /// Could not be read, or changed size while being read.
    Unreadable,
}

/// Opens a file for reading without following a link and without ever waiting (a FIFO or device swapped
/// in for the file would otherwise block the open for good), then looks at the open handle: it must be a
/// regular file, the same one as the scan saw (`id` is device and inode) and, when known, of the same size.
pub fn open_regular(path: &Path, id: Option<(u64, u64)>, expect_len: Option<u64>) -> std::io::Result<fs::File> {
    let f = fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    let md = f.metadata()?;
    let same = id.is_none_or(|(dev, ino)| md.dev() == dev && md.ino() == ino);
    if !md.is_file() || !same || expect_len.is_some_and(|n| md.len() != n) {
        return Err(std::io::Error::other("not the file that was checked"));
    }
    Ok(f)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Hashes the first `limit` bytes (or all of the file when `None`). A whole-file hash fails when the
/// file is not exactly `expect_len` long.
pub fn hash_file(path: &Path, limit: Option<usize>, expect_len: u64, id: Option<(u64, u64)>, cancel: &AtomicBool, progress: Option<&Progress>, pause: Duration) -> Hashed {
    let Ok(mut f) = open_regular(path, id, Some(expect_len)) else { return Hashed::Unreadable };
    let mut h = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    let mut left = limit.unwrap_or(usize::MAX);
    let mut total: u64 = 0;
    let mut chunks = 0usize;
    while left > 0 {
        if cancel.load(Ordering::Relaxed) {
            return Hashed::Cancelled;
        }
        let want = left.min(CHUNK);
        let n = match f.read(&mut buf[..want]) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Hashed::Unreadable,
        };
        h.update(&buf[..n]);
        total += n as u64;
        left -= n;
        if let Some(p) = progress {
            p.bytes.fetch_add(n as u64, Ordering::Relaxed);
        }
        chunks += 1;
        if !pause.is_zero() && chunks.is_multiple_of(PAUSE_EVERY) {
            std::thread::sleep(pause);
        }
    }
    if limit.is_none() && total != expect_len {
        return Hashed::Unreadable;
    }
    Hashed::Done(hex(&h.finalize()))
}

/// Every plain file of at least `min_size` under `root` (links are never followed, hard links are one
/// file, protected folders, the trash and AI model files are skipped). Stops when `max_files` are found.
fn walk(root: &Path, protected: &[PathBuf], trashes: &Trashes, limits: &Limits, cancel: &AtomicBool, progress: &Progress) -> (Vec<Copy>, bool) {
    let mut out: Vec<Copy> = Vec::new();
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut stack = if models::in_store(root) { vec![] } else { vec![root.to_path_buf()] };
    while let Some(dir) = stack.pop() {
        if models::is_store(&dir) {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            progress.unreadable.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        for entry in rd {
            if cancel.load(Ordering::Relaxed) {
                return (out, false);
            }
            let Ok(entry) = entry else { continue };
            let Ok(ft) = entry.file_type() else { continue };
            let path = entry.path();
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if !is_protected(&path, protected) && !is_in_trash(&path, trashes) {
                    stack.push(path);
                }
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let Ok(md) = entry.metadata() else { continue };
            if md.len() < limits.min_size || is_protected(&path, protected) || models::is_model_file(&path, models::size_of(&md)) {
                continue;
            }
            if !seen.insert((md.dev(), md.ino())) {
                continue;
            }
            if out.len() >= limits.max_files {
                return (out, true);
            }
            out.push(Copy { path, size: md.len(), mtime_s: md.mtime(), atime_s: md.atime(), dev: md.dev(), ino: md.ino(), nlink: md.nlink(), on_disk: None });
            progress.found.store(out.len() as u64, Ordering::Relaxed);
        }
    }
    (out, false)
}

/// Splits `files` by `key`; groups of one are dropped. `None` from `key` leaves the file out (cancel stops everything).
fn split<K: std::hash::Hash + Eq>(files: Vec<Copy>, mut key: impl FnMut(&Copy) -> Option<Option<K>>) -> Option<Vec<(K, Vec<Copy>)>> {
    let mut map: HashMap<K, Vec<Copy>> = HashMap::new();
    for f in files {
        if let Some(k) = key(&f)? {
            map.entry(k).or_default().push(f);
        }
    }
    Some(map.into_iter().filter(|(_, g)| g.len() >= 2).collect())
}

pub fn find(root: &Path, protected: &[PathBuf], trashes: &Trashes, limits: &Limits, cancel: &AtomicBool, progress: &Progress) -> Found {
    progress.reset();
    let (files, capped) = walk(root, protected, trashes, limits, cancel, progress);
    let stopped = || Found { cancelled: true, ..Default::default() };
    if cancel.load(Ordering::Relaxed) {
        return stopped();
    }
    // 1. Same size.
    let by_size: Vec<Vec<Copy>> = split(files, |c| Some(Some(c.size))).unwrap_or_default().into_iter().map(|(_, g)| g).collect();
    // 2. Same first 64 KiB.
    progress.phase.store(PHASE_START, Ordering::Relaxed);
    let mut candidates: Vec<Vec<Copy>> = Vec::new();
    for group in by_size {
        let size = group[0].size;
        let Some(parts) = split(group, |c| match hash_file(&c.path, Some(PARTIAL), c.size, Some((c.dev, c.ino)), cancel, Some(progress), limits.pause) {
            Hashed::Done(h) => {
                progress.checked.fetch_add(1, Ordering::Relaxed);
                Some(Some((size, h)))
            }
            Hashed::Cancelled => None,
            Hashed::Unreadable => {
                progress.unreadable.fetch_add(1, Ordering::Relaxed);
                Some(None)
            }
        }) else {
            return stopped();
        };
        candidates.extend(parts.into_iter().map(|(_, g)| g));
    }
    // 3. Same whole content.
    progress.phase.store(PHASE_WHOLE, Ordering::Relaxed);
    progress.checked.store(0, Ordering::Relaxed);
    let mut groups: Vec<Group> = Vec::new();
    for group in candidates {
        let size = group[0].size;
        let Some(parts) = split(group, |c| match hash_file(&c.path, None, c.size, Some((c.dev, c.ino)), cancel, Some(progress), limits.pause) {
            Hashed::Done(h) => {
                progress.checked.fetch_add(1, Ordering::Relaxed);
                Some(Some(h))
            }
            Hashed::Cancelled => None,
            Hashed::Unreadable => {
                progress.unreadable.fetch_add(1, Ordering::Relaxed);
                Some(None)
            }
        }) else {
            return stopped();
        };
        for (hash, mut copies) in parts {
            copies.sort_by(|a, b| a.path.cmp(&b.path));
            groups.push(Group { size, hash, copies });
        }
    }
    // The biggest first: they get the time there is.
    groups.sort_by_key(|g| std::cmp::Reverse(g.wasted()));
    super::blocks::note(groups.iter_mut().flat_map(|g| g.copies.iter_mut()), || cancel.load(Ordering::Relaxed));
    groups.sort_by(|a, b| b.wasted().cmp(&a.wasted()).then_with(|| a.copies[0].path.cmp(&b.copies[0].path)));
    Found { groups, capped, cancelled: false, unreadable: progress.unreadable.load(Ordering::Relaxed) }
}
