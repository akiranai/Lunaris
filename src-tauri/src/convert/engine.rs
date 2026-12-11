//! The work itself: measuring a drive, copying a tree, and checking a copy against the original.
//!
//! What every function here keeps to:
//! - the source is only ever opened for reading (`open_regular`: no link followed, regular files only, never
//!   waits on a pipe), and nothing is written below it;
//! - links, pipes, sockets and device files are counted and named, never followed or copied;
//! - reading and writing is done in chunks, and the stop and pause flags are looked at between chunks;
//! - a file is written under a temporary name in a folder of its own and renamed into place when whole;
//! - the check reads every file from both sides again (the copy's pages are dropped from the cache first, so
//!   they come from the disk) and compares size and SHA-256, and the sets of names both ways.

use super::fsview::{EntKind, FsView};
use super::model::{Big, Diff, DiffKind, Measure, Report, SkipList, Skipped, MAX_DIFFS};
use crate::dupes::open_regular;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::Duration;

pub const CHUNK: usize = 1 << 20;
const NAME_MAX: usize = 255;
/// Longest path (below the drive's own folder) Lunaris will carry; the system's limit is 4096.
const PATH_LIMIT: usize = 3800;
/// A name of a folder at the top of a freshly made Linux drive, never part of the data.
pub const LOST_FOUND: &str = "lost+found";
/// The folder the temporary copies are written in, at the top of the place being filled.
pub const PARTIAL: &str = ".lunaris-partial";
/// Lunaris's working folder at the top of the drive being filled carries the job's random id, so a clash with the
/// owner's own names is practically impossible.
pub fn work_name(job_id: &str) -> String {
    let id: String = job_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    format!("{PARTIAL}-{id}")
}

/// The names ignored at the top of the drive when the copy back is compared: the folder a new Linux drive starts
/// with and this job's own working folder. Nothing else is ever ignored.
pub fn ignored_top(job_id: &str) -> Vec<String> {
    vec![LOST_FOUND.to_string(), work_name(job_id)]
}

/// Names a drive's top level may not contain when it is converted: they would clash with what Lunaris and a new
/// Linux drive put at the top.
pub fn is_reserved(name: &OsStr) -> bool {
    name == LOST_FOUND || name.as_bytes().starts_with(PARTIAL.as_bytes())
}

/// Stop and pause, shared with the window's buttons.
#[derive(Default)]
pub struct Ctl {
    pub cancel: AtomicBool,
    pub pause: AtomicBool,
}

impl Ctl {
    /// Waits while paused. False when the work was stopped.
    pub fn checkpoint(&self) -> bool {
        while self.pause.load(Ordering::Relaxed) && !self.cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(40));
        }
        !self.cancel.load(Ordering::Relaxed)
    }

    pub fn stopped(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// What the window may read while a worker runs.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub files_total: AtomicU64,
    pub bytes_total: AtomicU64,
    /// 0 reading the drive, 1 copying, 2 checking.
    pub phase: AtomicU8,
    pub current: Mutex<String>,
}

impl Progress {
    pub fn reset(&self, files_total: u64, bytes_total: u64, phase: u8) {
        self.files.store(0, Ordering::Relaxed);
        self.bytes.store(0, Ordering::Relaxed);
        self.files_total.store(files_total, Ordering::Relaxed);
        self.bytes_total.store(bytes_total, Ordering::Relaxed);
        self.phase.store(phase, Ordering::Relaxed);
        self.set_current("");
    }

    pub fn set_current(&self, name: &str) {
        let mut g = self.current.lock().unwrap_or_else(|e| e.into_inner());
        g.clear();
        g.push_str(&cut_name(name, 48));
    }

    pub fn current(&self) -> String {
        self.current.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// A file name cut to `max` characters with a dot-dot-dot in the middle (the ends are what tells files apart).
pub fn cut_name(name: &str, max: usize) -> String {
    let chars: Vec<char> = name.chars().filter(|c| !c.is_control()).collect();
    if chars.len() <= max {
        return chars.into_iter().collect();
    }
    let keep = max.saturating_sub(1);
    let head = keep / 2 + keep % 2;
    let tail = keep / 2;
    chars[..head].iter().chain(std::iter::once(&'\u{2026}')).chain(chars[chars.len() - tail..].iter()).collect()
}

// ---- the folder walk ----

/// What a directory entry is, without following links.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Node {
    Dir,
    File(u64),
    Link,
    Special,
}

pub struct Item {
    pub name: OsString,
    pub node: Node,
    pub dev: u64,
    pub mtime: (i64, i64),
    pub target: Vec<u8>,
}

/// A folder read through the view: the entries in a fixed order (by the bytes of the name), the names whose own
/// details could not be read, and whether the listing broke off on an error (what came after was never seen).
pub struct Sorted {
    pub items: Vec<Item>,
    pub bad: Vec<OsString>,
    pub bad_files: Vec<OsString>,
    pub incomplete: bool,
}

pub fn read_sorted(fs: &dyn FsView, dir: &Path) -> std::io::Result<Sorted> {
    let l = fs.list(dir)?;
    let mut items: Vec<Item> = l
        .ents
        .into_iter()
        .map(|e| Item {
            name: e.name,
            node: match e.kind {
                EntKind::Dir => Node::Dir,
                EntKind::File(n) => Node::File(n),
                EntKind::Link => Node::Link,
                EntKind::Special => Node::Special,
            },
            dev: e.dev,
            mtime: e.mtime,
            target: e.target,
        })
        .collect();
    items.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
    Ok(Sorted { items, bad: l.bad, bad_files: l.bad_files, incomplete: l.incomplete })
}

/// The device number of the file system a folder is on (read from the real folder).
fn root_dev(p: &Path) -> Option<u64> {
    fs::metadata(p).ok().map(|m| m.dev())
}

fn rel_text(rel: &Path) -> String {
    rel.to_string_lossy().into_owned()
}

/// A name the target cannot hold: empty, or longer than 255 bytes. (`/` and NUL cannot occur in a Linux name.)
fn bad_name(name: &OsStr) -> bool {
    name.is_empty() || name.len() > NAME_MAX
}

fn too_long(rel: &Path) -> bool {
    rel.as_os_str().len() > PATH_LIMIT
}

/// Walks one level: the entries worth following, with everything that cannot be carried added to `skipped`.
/// Returns the entries to copy or look at (folders and regular files).
fn carry(fs: &dyn FsView, dev: Option<u64>, dir: &Path, rel: &Path, skipped: &mut Skipped) -> Vec<Item> {
    let here = || if rel.as_os_str().is_empty() { "/".to_string() } else { rel_text(rel) };
    let sorted = match read_sorted(fs, dir) {
        Ok(x) => x,
        Err(_) => {
            // A folder that cannot be listed may hold files that were never seen.
            skipped.incomplete.add(&here());
            return Vec::new();
        }
    };
    if sorted.incomplete {
        skipped.incomplete.add(&here());
    }
    // A regular file that cannot be stat'ed is a known unreadable file (a tick of its own); anything else that
    // cannot be stat'ed may be a folder, so it blocks like an unreadable folder.
    for b in sorted.bad_files {
        skipped.unreadable.add(&rel_text(&rel.join(b)));
    }
    for b in sorted.bad {
        skipped.incomplete.add(&rel_text(&rel.join(b)));
    }
    let mut out = Vec::new();
    for it in sorted.items {
        let r = rel.join(&it.name);
        match it.node {
            Node::Link => skipped.links.add(&rel_text(&r)),
            Node::Special => skipped.special.add(&rel_text(&r)),
            // Another file system mounted inside: never followed, and never silently left out.
            Node::Dir if dev.is_some_and(|d| d != it.dev) => skipped.incomplete.add(&rel_text(&r)),
            _ if bad_name(&it.name) || too_long(&r) => skipped.names.add(&rel_text(&r)),
            _ => out.push(it),
        }
    }
    out
}

// ---- measuring ----

/// Counts what is on the drive. Only reads. `None` when stopped.
pub fn measure(fs: &dyn FsView, root: &Path, ctl: &Ctl, prog: &Progress) -> Option<Measure> {
    let dev = root_dev(root);
    let mut m = Measure::default();
    let mut big: Vec<Big> = Vec::new();
    let mut steam = 0u64;
    let mut seen_steam = false;
    // (folder, path below the drive, inside a steamapps folder)
    let mut stack: Vec<(PathBuf, PathBuf, bool)> = vec![(root.to_path_buf(), PathBuf::new(), false)];
    while let Some((dir, rel, in_steam)) = stack.pop() {
        if !ctl.checkpoint() {
            return None;
        }
        let items = carry(fs, dev, &dir, &rel, &mut m.skipped);
        for it in items {
            match it.node {
                Node::Dir => {
                    m.dirs += 1;
                    let is_steam = it.name == "steamapps";
                    seen_steam |= is_steam;
                    stack.push((dir.join(&it.name), rel.join(&it.name), in_steam || is_steam));
                }
                Node::File(size) => {
                    m.files += 1;
                    m.bytes += size;
                    if in_steam {
                        steam += size;
                    }
                    big.push(Big { rel: rel_text(&rel.join(&it.name)), size });
                    if big.len() > 64 {
                        big.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.rel.cmp(&b.rel)));
                        big.truncate(5);
                    }
                    prog.files.store(m.files, Ordering::Relaxed);
                    prog.bytes.store(m.bytes, Ordering::Relaxed);
                }
                _ => {}
            }
        }
    }
    big.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.rel.cmp(&b.rel)));
    big.truncate(5);
    m.largest = big;
    m.steam_bytes = seen_steam.then_some(steam);
    Some(m)
}

// ---- copying ----

/// Why the copy stopped without being asked to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopWhy {
    /// The place being filled is running out of room.
    DestFull { free: u64, need: u64 },
    /// Writing failed for another reason (plain words).
    WriteFailed(String),
}

#[derive(Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // made once per copy
pub enum CopyEnd {
    Done(CopyStats),
    Cancelled,
    Stopped(StopWhy),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CopyStats {
    pub files_copied: u64,
    pub files_kept: u64,
    pub bytes_copied: u64,
    /// Files that changed while being copied, twice in a row (not copied).
    pub changed: SkipList,
    /// Files asked for again that changed on the drive being filled since the copy (not replaced).
    pub conflicts: SkipList,
    pub skipped: Skipped,
}

pub struct CopyEnv<'a> {
    pub fs: &'a dyn FsView,
    pub ctl: &'a Ctl,
    pub prog: &'a Progress,
    /// Names (relative to the source) that are written again even when a file of the same size and date is there.
    pub force: &'a HashSet<String>,
    /// Write every file again, whatever is already there.
    pub force_all: bool,
    /// The folder the temporary files are written in.
    pub temp: &'a Path,
    /// How many bytes are written between looks at the free space (tests use 0: before every chunk).
    pub recheck_bytes: u64,
    pub reserve: u64,
    /// The permissions of the files written (the holding copy is private to the owner).
    pub file_mode: u32,
    /// Never replace a file that is already there unless it was asked for again (copying onto the owner's drive).
    pub keep_existing: bool,
}

struct Copier<'a> {
    e: &'a CopyEnv<'a>,
    dev: Option<u64>,
    stats: CopyStats,
    since_check: u64,
    counter: u64,
}

enum FileEnd {
    Copied(u64),
    Kept,
    Unreadable,
    Changed,
    /// Asked for again, but the file on the target is no longer the one Lunaris wrote: left alone.
    Conflict,
    Cancelled,
    Stop(StopWhy),
}

fn mtime_of(m: &fs::Metadata) -> (i64, i64) {
    (m.mtime(), m.mtime_nsec())
}

impl Copier<'_> {
    fn free_ok(&mut self, dst: &Path) -> Result<(), StopWhy> {
        let remaining = self.e.prog.bytes_total.load(Ordering::Relaxed).saturating_sub(self.e.prog.bytes.load(Ordering::Relaxed));
        let need = remaining.saturating_add(self.e.reserve);
        match self.e.fs.free_bytes(dst) {
            Some(f) if f >= need => Ok(()),
            Some(f) => Err(StopWhy::DestFull { free: f, need }),
            None => Err(StopWhy::WriteFailed("Lunaris could not read how much room is left in the holding place.".into())),
        }
    }

    fn one_file(&mut self, src: &Path, dst: &Path, rel: &str) -> FileEnd {
        // Already there from an earlier run (same size and date, not asked for again): kept, and the check will decide.
        if !self.e.force_all && !self.e.force.contains(rel) {
            if let (Ok(a), Ok(b)) = (fs::symlink_metadata(src), fs::symlink_metadata(dst)) {
                if b.is_file() && a.len() == b.len() && mtime_of(&a) == mtime_of(&b) {
                    return FileEnd::Kept;
                }
            }
        }
        // Copying back again after a check: a file Lunaris wrote has the date of its source; one with another date was
        // changed on the new drive since, and is never replaced.
        if self.e.keep_existing && (self.e.force_all || self.e.force.contains(rel)) {
            if let (Ok(a), Ok(b)) = (fs::symlink_metadata(src), fs::symlink_metadata(dst)) {
                if b.is_file() && mtime_of(&a) != mtime_of(&b) {
                    return FileEnd::Conflict;
                }
            }
        }
        if self.e.keep_existing && !self.e.force_all && !self.e.force.contains(rel) && fs::symlink_metadata(dst).is_ok() {
            return FileEnd::Stop(StopWhy::WriteFailed(format!("A different file is already on the drive at {}. Lunaris never replaces files there. Move it away, then press Continue.", super::view::plain(rel, 200))));
        }
        for attempt in 0..2 {
            let mut f = match open_regular(src, None, None) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return FileEnd::Changed,
                Err(_) => return FileEnd::Unreadable,
            };
            let Ok(before) = f.metadata() else { return FileEnd::Unreadable };
            self.counter += 1;
            let temp = self.e.temp.join(format!("{}.part", self.counter));
            let _ = fs::remove_file(&temp);
            let mut out = match fs::OpenOptions::new().write(true).create_new(true).mode(self.e.file_mode).open(&temp) {
                Ok(o) => o,
                Err(e) => return FileEnd::Stop(StopWhy::WriteFailed(format!("Lunaris could not create a file in the holding place ({}).", e.kind()))),
            };
            let mut buf = vec![0u8; CHUNK];
            let mut written = 0u64;
            let end = loop {
                if !self.e.ctl.checkpoint() {
                    break Some(FileEnd::Cancelled);
                }
                if self.e.recheck_bytes == 0 || self.since_check >= self.e.recheck_bytes {
                    self.since_check = 0;
                    if let Err(w) = self.free_ok(dst.parent().unwrap_or(dst)) {
                        break Some(FileEnd::Stop(w));
                    }
                }
                // Never read past the size the file had when it was opened: a file that keeps growing is "changed", not endless.
                let left = before.len().saturating_sub(written);
                if left == 0 {
                    break None;
                }
                let want = (left as usize).min(CHUNK);
                let n = match f.read(&mut buf[..want]) {
                    Ok(0) => break None,
                    Ok(n) => n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break Some(FileEnd::Unreadable),
                };
                if let Err(e) = out.write_all(&buf[..n]) {
                    let full = e.raw_os_error() == Some(libc::ENOSPC);
                    let free = self.e.fs.free_bytes(dst.parent().unwrap_or(dst)).unwrap_or(0);
                    break Some(FileEnd::Stop(if full { StopWhy::DestFull { free, need: 0 } } else { StopWhy::WriteFailed(format!("Lunaris could not write to the holding place ({}).", e.kind())) }));
                }
                written += n as u64;
                self.since_check += n as u64;
                self.e.prog.bytes.fetch_add(n as u64, Ordering::Relaxed);
            };
            if let Some(end) = end {
                drop(out);
                let _ = fs::remove_file(&temp);
                // Bytes counted for a file that did not finish are taken back, so the progress stays honest.
                self.e.prog.bytes.fetch_sub(written.min(self.e.prog.bytes.load(Ordering::Relaxed)), Ordering::Relaxed);
                return end;
            }
            let after = f.metadata();
            let stable = after.as_ref().is_ok_and(|a| a.len() == before.len() && mtime_of(a) == mtime_of(&before)) && written == before.len();
            if !stable {
                drop(out);
                let _ = fs::remove_file(&temp);
                self.e.prog.bytes.fetch_sub(written.min(self.e.prog.bytes.load(Ordering::Relaxed)), Ordering::Relaxed);
                if attempt == 0 {
                    continue;
                }
                return FileEnd::Changed;
            }
            // Same date as the original; then into place.
            let mt = before.modified().ok();
            if let Some(t) = mt {
                let _ = out.set_modified(t);
            }
            drop(out);
            if let Err(e) = fs::rename(&temp, dst) {
                let _ = fs::remove_file(&temp);
                return FileEnd::Stop(StopWhy::WriteFailed(format!("Lunaris could not put a file in place ({}).", e.kind())));
            }
            return FileEnd::Copied(written);
        }
        FileEnd::Changed
    }

    /// Copies one folder's worth, then its folders. Returns false when stopped or told to stop.
    fn dir(&mut self, src: &Path, dst: &Path, rel: &Path, end: &mut Option<CopyEnd>) -> bool {
        let items = carry(self.e.fs, self.dev, src, rel, &mut self.stats.skipped);
        if let Err(e) = fs::create_dir(dst) {
            if e.kind() != std::io::ErrorKind::AlreadyExists || !fs::symlink_metadata(dst).is_ok_and(|m| m.is_dir()) {
                *end = Some(CopyEnd::Stopped(StopWhy::WriteFailed(format!("Lunaris could not make a folder in the holding place ({}).", e.kind()))));
                return false;
            }
        }
        for it in items {
            if !self.e.ctl.checkpoint() {
                *end = Some(CopyEnd::Cancelled);
                return false;
            }
            let (s, d, r) = (src.join(&it.name), dst.join(&it.name), rel.join(&it.name));
            match it.node {
                Node::Dir => {
                    if !self.dir(&s, &d, &r, end) {
                        return false;
                    }
                }
                Node::File(size) => {
                    self.e.prog.set_current(&it.name.to_string_lossy());
                    let r_text = rel_text(&r);
                    match self.one_file(&s, &d, &r_text) {
                        FileEnd::Copied(n) => {
                            self.stats.files_copied += 1;
                            self.stats.bytes_copied += n;
                            self.e.prog.files.fetch_add(1, Ordering::Relaxed);
                        }
                        FileEnd::Kept => {
                            self.stats.files_kept += 1;
                            self.e.prog.files.fetch_add(1, Ordering::Relaxed);
                            self.e.prog.bytes.fetch_add(size, Ordering::Relaxed);
                        }
                        FileEnd::Unreadable => {
                            self.stats.skipped.unreadable.add(&r_text);
                            self.e.prog.files.fetch_add(1, Ordering::Relaxed);
                            self.e.prog.bytes.fetch_add(size, Ordering::Relaxed);
                        }
                        FileEnd::Conflict => {
                            self.stats.conflicts.add(&r_text);
                            self.e.prog.files.fetch_add(1, Ordering::Relaxed);
                            self.e.prog.bytes.fetch_add(size, Ordering::Relaxed);
                        }
                        FileEnd::Changed => {
                            self.stats.changed.add(&r_text);
                            self.e.prog.files.fetch_add(1, Ordering::Relaxed);
                            self.e.prog.bytes.fetch_add(size, Ordering::Relaxed);
                        }
                        FileEnd::Cancelled => {
                            *end = Some(CopyEnd::Cancelled);
                            return false;
                        }
                        FileEnd::Stop(w) => {
                            *end = Some(CopyEnd::Stopped(w));
                            return false;
                        }
                    }
                }
                _ => {}
            }
        }
        // The folder's own date, after its contents (writing into it changed it).
        if let Ok(m) = fs::symlink_metadata(src) {
            if let (Ok(t), Ok(d)) = (m.modified(), fs::File::open(dst)) {
                let _ = d.set_modified(t);
            }
        }
        true
    }
}

/// Copies everything carriable under `src` into `dst` (made if needed). Never writes below `src`.
pub fn copy_tree(src: &Path, dst: &Path, e: &CopyEnv) -> CopyEnd {
    if let Err(x) = fs::create_dir_all(e.temp) {
        return CopyEnd::Stopped(StopWhy::WriteFailed(format!("Lunaris could not make its working folder in the holding place ({}).", x.kind())));
    }
    // Leftovers of an interrupted run: the files in the working folder are ours and never complete.
    if let Ok(rd) = fs::read_dir(e.temp) {
        for f in rd.flatten() {
            if f.file_type().is_ok_and(|t| t.is_file()) && is_part_name(&f.file_name()) {
                let _ = fs::remove_file(f.path());
            }
        }
    }
    let mut c = Copier { e, dev: root_dev(src), stats: CopyStats::default(), since_check: 0, counter: 0 };
    let mut end = None;
    if !c.dir(src, dst, Path::new(""), &mut end) {
        return end.unwrap_or(CopyEnd::Cancelled);
    }
    // Make the copy durable before anything is said about it: the check then reads it back from the disk.
    // If the system says it could not, nothing is claimed.
    if let Err(x) = e.fs.sync(dst) {
        return CopyEnd::Stopped(StopWhy::WriteFailed(format!("The system could not confirm that the copy was written to the disk ({}).", x.kind())));
    }
    if c.stats.conflicts.count > 0 {
        let first = c.stats.conflicts.sample.first().map(|s| super::view::plain(s, 200)).unwrap_or_default();
        return CopyEnd::Stopped(StopWhy::WriteFailed(format!("{} on the new drive changed since the copy back (for example {first}), so Lunaris did not replace {}. Look at them, move them away if they are not wanted, then check again.", c.stats.conflicts.count, if c.stats.conflicts.count == 1 { "it" } else { "them" })));
    }
    CopyEnd::Done(c.stats)
}

/// Regular files and their bytes below `root`, by looking at names and sizes only (no content). Same rules as the
/// check: links, special files and unusable names are not counted.
pub fn count_tree(fs: &dyn FsView, root: &Path) -> (u64, u64) {
    let dev = root_dev(root);
    let mut sk = Skipped::default();
    let (mut files, mut bytes) = (0, 0);
    let mut stack = vec![(root.to_path_buf(), PathBuf::new())];
    while let Some((d, r)) = stack.pop() {
        for it in carry(fs, dev, &d, &r, &mut sk) {
            match it.node {
                Node::Dir => stack.push((d.join(&it.name), r.join(&it.name))),
                Node::File(s) => {
                    files += 1;
                    bytes += s;
                }
                _ => {}
            }
        }
    }
    (files, bytes)
}

// ---- the manifest: what a folder looked like, by names and dates only ----

/// One entry of a manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub rel: PathBuf,
    /// `d` folder, `f` file, `l` link, `s` special file, `u` a regular file that cannot be read (name only).
    pub kind: u8,
    pub size: u64,
    pub mtime: (i64, i64),
    /// The raw bytes a link points to.
    pub target: Vec<u8>,
}

/// Every folder, file, link and special file below a root, with size and date (and a link's target); the walk
/// never hashes and never follows a link. `incomplete`: how many folders (or entries) could not be read to the
/// end, or are other file systems mounted inside.
#[derive(Debug, Default)]
pub struct Manifest {
    pub rows: Vec<Row>,
    pub incomplete: u64,
    /// Folders walked so far (for progress), when the walk was stopped.
    pub stopped: bool,
}

pub fn manifest(fs: &dyn FsView, root: &Path, skip_top: &[&str]) -> Manifest {
    manifest_with(fs, root, skip_top, &|_| true)
}

/// Like `manifest`, calling `tick(folders_walked)` after each folder; it returns false to stop the walk.
pub fn manifest_with(fs: &dyn FsView, root: &Path, skip_top: &[&str], tick: &dyn Fn(u64) -> bool) -> Manifest {
    let dev = root_dev(root);
    let mut m = Manifest::default();
    let mut stack = vec![(root.to_path_buf(), PathBuf::new())];
    let mut walked = 0u64;
    while let Some((d, r)) = stack.pop() {
        walked += 1;
        if !tick(walked) {
            m.stopped = true;
            return m;
        }
        let sorted = match read_sorted(fs, &d) {
            Ok(x) => x,
            Err(_) => {
                m.incomplete += 1;
                continue;
            }
        };
        m.incomplete += u64::from(sorted.incomplete) + sorted.bad.len() as u64;
        // A file that is known to be a regular file but cannot be read is part of the picture by name and kind
        // (not carried over, but a different one is a different drive).
        for name in &sorted.bad_files {
            if !(r.as_os_str().is_empty() && skip_top.iter().any(|n| OsStr::new(n) == name.as_os_str())) {
                m.rows.push(Row { rel: r.join(name), kind: b'u', size: 0, mtime: (0, 0), target: Vec::new() });
            }
        }
        for it in sorted.items {
            if r.as_os_str().is_empty() && skip_top.iter().any(|n| OsStr::new(n) == it.name) {
                continue;
            }
            let rel = r.join(&it.name);
            match it.node {
                Node::Dir if dev.is_some_and(|x| x != it.dev) => m.incomplete += 1,
                Node::Dir => {
                    m.rows.push(Row { rel, kind: b'd', size: 0, mtime: it.mtime, target: Vec::new() });
                    stack.push((d.join(&it.name), r.join(&it.name)));
                }
                Node::File(size) => m.rows.push(Row { rel, kind: b'f', size, mtime: it.mtime, target: Vec::new() }),
                Node::Link => m.rows.push(Row { rel, kind: b'l', size: 0, mtime: (0, 0), target: it.target }),
                Node::Special => m.rows.push(Row { rel, kind: b's', size: 0, mtime: (0, 0), target: Vec::new() }),
            }
        }
    }
    m.rows.sort_by(|a, b| a.rel.as_os_str().as_bytes().cmp(b.rel.as_os_str().as_bytes()));
    m
}

impl Manifest {
    /// SHA-256 over the sorted (path bytes, kind, size, date, link target) of every row, and how many folders were unreadable.
    pub fn fingerprint(&self) -> String {
        let mut h = Sha256::new();
        for r in &self.rows {
            h.update((r.rel.as_os_str().len() as u64).to_le_bytes());
            h.update(r.rel.as_os_str().as_bytes());
            h.update([r.kind]);
            h.update(r.size.to_le_bytes());
            h.update(r.mtime.0.to_le_bytes());
            h.update(r.mtime.1.to_le_bytes());
            h.update((r.target.len() as u64).to_le_bytes());
            h.update(&r.target);
        }
        h.update(self.incomplete.to_le_bytes());
        hex(&h.finalize())
    }
}

/// How the live drive differs from the holding copy, by names, sizes and dates: (new, changed, gone).
/// Links and special files are on the drive only (never copied), so they are compared with the copy's own list.
pub fn differences(src: &Manifest, copy: &Manifest) -> (u64, u64, u64) {
    use std::collections::HashMap;
    let carried = |r: &&Row| matches!(r.kind, b'd' | b'f');
    let c: HashMap<&Path, &Row> = copy.rows.iter().filter(carried).map(|r| (r.rel.as_path(), r)).collect();
    let (mut new, mut changed) = (0, 0);
    for r in src.rows.iter().filter(carried) {
        match c.get(r.rel.as_path()) {
            None => new += 1,
            // A folder's own date follows what is inside it; only files and kinds count as changed.
            Some(o) if o.kind != r.kind || (r.kind == b'f' && (o.size != r.size || o.mtime != r.mtime)) => changed += 1,
            Some(_) => {}
        }
    }
    let s: std::collections::HashSet<&Path> = src.rows.iter().filter(carried).map(|r| r.rel.as_path()).collect();
    let gone = copy.rows.iter().filter(carried).filter(|r| !s.contains(r.rel.as_path())).count() as u64;
    // Links and special files that appeared or changed are not in the copy at all; they count as changes of the drive.
    (new, changed, gone)
}

/// Is this one of the temporary files Lunaris writes (`<number>.part`)?
fn is_part_name(n: &OsStr) -> bool {
    n.to_str().and_then(|s| s.strip_suffix(".part")).is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// Removes the temporary files Lunaris recorded creating in its own working folder (`<number>.part` only), then
/// the folder if nothing else is in it. The folder's name carries the job's id, so it is never the owner's.
pub fn clear_work_dir(dir: &Path) {
    if let Ok(rd) = fs::read_dir(dir) {
        for f in rd.flatten() {
            if f.file_type().is_ok_and(|t| t.is_file()) && is_part_name(&f.file_name()) {
                let _ = fs::remove_file(f.path());
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

// ---- checking ----

#[derive(Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // made once per check
pub enum VerifyEnd {
    Done(Report),
    Cancelled,
}

pub struct VerifyEnv<'a> {
    pub fs: &'a dyn FsView,
    pub ctl: &'a Ctl,
    pub prog: &'a Progress,
    pub ignore_top: &'a [&'a str],
    pub now_s: i64,
}

enum Hashed {
    Hex(String),
    Cancelled,
    Unreadable,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// SHA-256 of a whole file, read now. `cold`: drop the file's cached pages first so the bytes come from the disk.
fn hash_path(path: &Path, cold: bool, e: &VerifyEnv) -> Hashed {
    let Ok(mut f) = open_regular(path, None, None) else { return Hashed::Unreadable };
    let Ok(md) = f.metadata() else { return Hashed::Unreadable };
    if cold {
        use std::os::fd::AsRawFd;
        // SAFETY: advice about a valid descriptor; failure only means the pages stay cached.
        unsafe { libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    }
    let mut h = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    let mut total = 0u64;
    loop {
        if !e.ctl.checkpoint() {
            return Hashed::Cancelled;
        }
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                h.update(&buf[..n]);
                total += n as u64;
                e.prog.bytes.fetch_add(n as u64, Ordering::Relaxed);
            }
            Err(x) if x.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Hashed::Unreadable,
        }
    }
    if total != md.len() {
        return Hashed::Unreadable;
    }
    Hashed::Hex(hex(&h.finalize()))
}

struct Checker<'a> {
    e: &'a VerifyEnv<'a>,
    sdev: Option<u64>,
    src_content: Sha256,
    hold_content: Sha256,
    r: Report,
}

impl Checker<'_> {
    fn diff(&mut self, kind: DiffKind, rel: &Path) {
        self.r.diffs_total += 1;
        if self.r.diffs.len() < MAX_DIFFS {
            self.r.diffs.push(Diff { kind, rel: rel_text(rel) });
        }
    }

    /// Adds everything below a folder of the drive that the other side lacks (or holds as something else):
    /// its files and bytes count as the drive's, and what cannot be carried in it is noted.
    fn tally_source(&mut self, dir: &Path, rel: &Path) {
        let mut sk = std::mem::take(&mut self.r.skipped);
        let mut stack = vec![(dir.to_path_buf(), rel.to_path_buf())];
        while let Some((d, r)) = stack.pop() {
            for it in carry(self.e.fs, self.sdev, &d, &r, &mut sk) {
                match it.node {
                    Node::Dir => {
                        self.r.dirs_compared += 1;
                        stack.push((d.join(&it.name), r.join(&it.name)));
                    }
                    Node::File(s) => {
                        self.r.source_files += 1;
                        self.r.source_bytes += s;
                    }
                    _ => {}
                }
            }
        }
        self.r.skipped = sk;
    }

    /// Compares two folders (the drive's and the copy's), level by level, both sorted by name.
    fn dirs(&mut self, src: &Path, dst: &Path, rel: &Path, top: bool) -> bool {
        let s_items = carry(self.e.fs, self.sdev, src, rel, &mut self.r.skipped);
        let Sorted { items: d_items, bad: d_bad, bad_files: d_bad_files, incomplete: d_incomplete } = match read_sorted(self.e.fs, dst) {
            Ok(x) => x,
            Err(_) => {
                self.diff(DiffKind::UnreadableCopy, rel);
                return true;
            }
        };
        for b in d_bad.into_iter().chain(d_bad_files) {
            self.diff(DiffKind::UnreadableCopy, &rel.join(b));
        }
        if d_incomplete {
            self.diff(DiffKind::UnreadableCopy, rel);
        }
        // A name on the ignore list is skipped on the target only, and only when the source has no entry of that name.
        let d_items: Vec<Item> = d_items.into_iter().filter(|i| !(top && self.e.ignore_top.iter().any(|n| OsStr::new(n) == i.name) && !s_items.iter().any(|s| s.name == i.name))).collect();
        let (mut i, mut j) = (0, 0);
        while i < s_items.len() || j < d_items.len() {
            if !self.e.ctl.checkpoint() {
                return false;
            }
            let order = match (s_items.get(i), d_items.get(j)) {
                (Some(a), Some(b)) => a.name.as_bytes().cmp(b.name.as_bytes()),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, _) => std::cmp::Ordering::Greater,
            };
            match order {
                std::cmp::Ordering::Less => {
                    let a = &s_items[i];
                    let r = rel.join(&a.name);
                    match a.node {
                        Node::Dir => {
                            self.diff(DiffKind::Missing, &r);
                            self.tally_source(&src.join(&a.name), &r);
                        }
                        Node::File(sz) => {
                            self.r.source_files += 1;
                            self.r.source_bytes += sz;
                            // Never copied: either the drive would not let it be read (a kind the owner may accept
                            // losing, with a tick of its own) or it is a real miss.
                            match hash_path(&src.join(&a.name), false, self.e) {
                                Hashed::Cancelled => return false,
                                Hashed::Unreadable => self.r.skipped.unreadable.add(&rel_text(&r)),
                                Hashed::Hex(_) => self.diff(DiffKind::Missing, &r),
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    let b = &d_items[j];
                    self.diff(DiffKind::Extra, &rel.join(&b.name));
                    j += 1;
                }
                std::cmp::Ordering::Equal => {
                    let (a, b) = (&s_items[i], &d_items[j]);
                    let r = rel.join(&a.name);
                    let (sp, dp) = (src.join(&a.name), dst.join(&b.name));
                    match (a.node, b.node) {
                        (Node::Dir, Node::Dir) => {
                            self.r.dirs_compared += 1;
                            if !self.dirs(&sp, &dp, &r, false) {
                                return false;
                            }
                        }
                        (Node::File(x), Node::File(y)) => {
                            self.r.source_files += 1;
                            self.r.source_bytes += x;
                            self.e.prog.set_current(&a.name.to_string_lossy());
                            if !self.files(&sp, &dp, &r, x, y) {
                                return false;
                            }
                            self.e.prog.files.fetch_add(1, Ordering::Relaxed);
                        }
                        (x, _) => {
                            match x {
                                Node::File(sz) => {
                                    self.r.source_files += 1;
                                    self.r.source_bytes += sz;
                                }
                                Node::Dir => self.tally_source(&sp, &r),
                                _ => {}
                            }
                            self.diff(DiffKind::Kind, &r);
                        }
                    }
                    i += 1;
                    j += 1;
                }
            }
        }
        true
    }

    fn files(&mut self, sp: &Path, dp: &Path, rel: &Path, x: u64, y: u64) -> bool {
        if x != y {
            self.diff(DiffKind::Size, rel);
            return true;
        }
        let a = match hash_path(sp, false, self.e) {
            Hashed::Hex(h) => h,
            Hashed::Cancelled => return false,
            Hashed::Unreadable => {
                self.diff(DiffKind::UnreadableSource, rel);
                return true;
            }
        };
        let b = match hash_path(dp, true, self.e) {
            Hashed::Hex(h) => h,
            Hashed::Cancelled => return false,
            Hashed::Unreadable => {
                self.diff(DiffKind::UnreadableCopy, rel);
                return true;
            }
        };
        self.r.files_compared += 1;
        self.r.bytes_compared += x;
        for (h, v) in [(&mut self.src_content, &a), (&mut self.hold_content, &b)] {
            h.update(rel.as_os_str().as_bytes());
            h.update(v.as_bytes());
        }
        if a != b {
            self.diff(DiffKind::Content, rel);
        }
        true
    }
}

/// Checks `copy` against `source`: the same names both ways, and every file the same size and the same
/// SHA-256 read from both sides now.
pub fn verify_tree(source: &Path, copy: &Path, e: &VerifyEnv) -> VerifyEnd {
    let mut c = Checker { e, sdev: root_dev(source), src_content: Sha256::new(), hold_content: Sha256::new(), r: Report { at_s: e.now_s, ..Report::default() } };
    if !c.dirs(source, copy, Path::new(""), true) {
        return VerifyEnd::Cancelled;
    }
    c.r.src_content = hex(&c.src_content.finalize());
    c.r.hold_content = hex(&c.hold_content.finalize());
    VerifyEnd::Done(c.r)
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
