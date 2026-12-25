//! What the letter keeps on disk, all in the state folder, private, written with the shared atomic save:
//! `letters/<year>-<month>.json` (one per letter), `letters/seen.json` (which letters were opened, which were
//! put away with "Not now", and which months were tried) and `letter-free.json` (the main drive's free space,
//! one reading a day, for a year). Everything tolerates damage: a file that cannot be read is skipped.

use super::months::{id_of, parse_id, MONTH_NAMES};
use super::{FreeDay, Letter};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;

pub const DIR: &str = "letters";
pub const SEEN_FILE: &str = "seen.json";
pub const DAYS_FILE: &str = "letter-free.json";
/// The list of earlier versions, which counted what the file system keeps back as free too. Read once, never written.
pub const OLD_DAYS_FILE: &str = "letter-days.json";
const MAX_FILE_BYTES: u64 = 256 * 1024;
const KEEP_DAYS: i64 = 400;
/// How many letters are kept (a letter is a few hundred bytes; ten years is plenty).
const MAX_LETTERS: usize = 120;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    pub opened: Vec<String>,
    pub dismissed: Vec<String>,
    pub tried: Vec<String>,
}

/// A letter in a list: enough for a row and for the Overview's card.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Info {
    pub id: String,
    pub name: String,
    pub year: i32,
    pub month: u32,
    pub opened: bool,
    pub dismissed: bool,
}

pub fn month_name(month: u32) -> &'static str {
    MONTH_NAMES.get((month as usize).wrapping_sub(1)).copied().unwrap_or("")
}

fn read_small(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(path).ok()?.take(MAX_FILE_BYTES).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// After a failed try a month waits this long before the next one (seconds, on a monotonic clock).
pub const RETRY_AFTER_S: u64 = 600;

pub struct Letters {
    dir: PathBuf,
    lock: Mutex<()>,
    /// When each month's last failed try was (monotonic seconds); in memory only.
    failed_at: Mutex<std::collections::BTreeMap<String, u64>>,
}

impl Letters {
    pub fn new(state_dir: &Path) -> Letters {
        Letters { dir: state_dir.join(DIR), lock: Mutex::new(()), failed_at: Mutex::new(Default::default()) }
    }

    /// Whether a try for this month may be made now: no failed try yet, or the last one was `RETRY_AFTER_S` ago.
    pub fn may_try(&self, id: &str, mono_s: u64) -> bool {
        let g = self.failed_at.lock().unwrap_or_else(|e| e.into_inner());
        g.get(id).is_none_or(|t| mono_s < *t || mono_s - *t >= RETRY_AFTER_S)
    }

    pub fn note_failed(&self, id: &str, mono_s: u64) {
        self.failed_at.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), mono_s);
    }

    pub fn note_done(&self, id: &str) {
        self.failed_at.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }

    fn path_of(&self, id: &str) -> Option<PathBuf> {
        let (y, m) = parse_id(id)?;
        Some(self.dir.join(format!("{}.json", id_of(y, m))))
    }

    pub fn seen(&self) -> Seen {
        read_small(&self.dir.join(SEEN_FILE)).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save_seen(&self, s: &Seen) -> std::io::Result<()> {
        let mut s = s.clone();
        for v in [&mut s.opened, &mut s.dismissed, &mut s.tried] {
            v.retain(|x| parse_id(x).is_some());
            v.sort();
            v.dedup();
            let extra = v.len().saturating_sub(MAX_LETTERS);
            v.drain(..extra);
        }
        crate::history::ring::save_bytes(&self.dir.join(SEEN_FILE), &serde_json::to_vec(&s).map_err(std::io::Error::other)?).map(|_| ())
    }

    fn update_seen(&self, f: impl FnOnce(&mut Seen)) -> std::io::Result<()> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = self.seen();
        f(&mut s);
        self.save_seen(&s)
    }

    /// The ids of the letters on disk, newest first.
    pub fn ids(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".json")).map(str::to_string))
            .filter(|id| parse_id(id).is_some())
            .collect();
        v.sort_by(|a, b| b.cmp(a));
        v.truncate(MAX_LETTERS);
        v
    }

    pub fn load(&self, id: &str) -> Option<Letter> {
        let l: Letter = serde_json::from_slice(&read_small(&self.path_of(id)?)?).ok()?;
        (l.id == id).then_some(l)
    }

    /// Saves a letter. An existing one is left as it is (a letter is written once).
    pub fn save(&self, l: &Letter) -> std::io::Result<()> {
        let path = self.path_of(&l.id).ok_or_else(|| std::io::Error::other("not a month"))?;
        if path.exists() {
            return Ok(());
        }
        crate::history::ring::save_bytes(&path, &serde_json::to_vec(l).map_err(std::io::Error::other)?).map(|_| ())
    }

    /// The letters that can be read, newest first, with what was done with them.
    pub fn list(&self) -> Vec<Info> {
        let seen = self.seen();
        self.ids()
            .into_iter()
            .filter_map(|id| {
                let l = self.load(&id)?;
                Some(Info { opened: seen.opened.contains(&id), dismissed: seen.dismissed.contains(&id), name: month_name(l.month).to_string(), year: l.year, month: l.month, id })
            })
            .collect()
    }

    pub fn mark_opened(&self, id: &str) -> std::io::Result<()> {
        parse_id(id).ok_or_else(|| std::io::Error::other("not a month"))?;
        self.update_seen(|s| s.opened.push(id.to_string()))
    }

    /// "Not now": the card for this month is gone for good (the letter stays in History).
    pub fn dismiss(&self, id: &str) -> std::io::Result<()> {
        parse_id(id).ok_or_else(|| std::io::Error::other("not a month"))?;
        self.update_seen(|s| s.dismissed.push(id.to_string()))
    }

    pub fn mark_tried(&self, id: &str) -> std::io::Result<()> {
        self.update_seen(|s| s.tried.push(id.to_string()))
    }
}

/// The letter the Overview's card is about: the newest one that was neither opened nor put away.
pub fn card_of(list: &[Info]) -> Option<&Info> {
    list.iter().find(|i| !i.opened && !i.dismissed)
}

// ---- the free-space reading ----

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DaysFile {
    pub days: Vec<FreeDay>,
}

/// The main drive's free space (what the owner can use, as `df` counts), noted once a local day, from the first reading
/// of the day.
pub struct Ledger {
    path: PathBuf,
    /// The list, and whether it still is the one of an earlier version: brought over at the first new reading.
    data: Mutex<(DaysFile, bool)>,
    last_day: AtomicI64,
}

impl Ledger {
    pub fn open(state_dir: &Path) -> Ledger {
        let path = state_dir.join(DAYS_FILE);
        let read = |p: &Path| read_small(p).and_then(|b| serde_json::from_slice::<DaysFile>(&b).ok());
        let (data, old) = read(&path).map_or_else(|| (read(&state_dir.join(OLD_DAYS_FILE)).unwrap_or_default(), true), |d| (d, false));
        let last = data.days.iter().map(|d| d.d).max().unwrap_or(i64::MIN);
        Ledger { path, data: Mutex::new((data, old)), last_day: AtomicI64::new(last) }
    }

    pub fn days(&self) -> Vec<FreeDay> {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).0.days.clone()
    }

    /// Notes the reading of local day `day` unless that day has one. Returns the bytes to write when it added
    /// one (the caller writes them on a worker: this is called from the sampler's tick). `kept_back` is what the file
    /// system does not give out now.
    pub fn note(&self, day: i64, free: u64, kept_back: u64) -> Option<Vec<u8>> {
        if day <= self.last_day.load(Ordering::SeqCst) {
            return None;
        }
        self.last_day.store(day, Ordering::SeqCst);
        let mut g = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let (g, old) = &mut *g;
        if std::mem::take(old) {
            g.days.iter_mut().for_each(|d| d.free = d.free.saturating_sub(kept_back));
        }
        g.days.push(FreeDay { d: day, free });
        g.days.sort_by_key(|d| d.d);
        g.days.dedup_by_key(|d| d.d);
        g.days.retain(|d| d.d >= day - KEEP_DAYS);
        serde_json::to_vec(g).ok()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}
