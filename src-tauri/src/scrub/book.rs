//! What is remembered of the checks of each file system, and what of them the owner has been told. Pure, but for the
//! small private file it is kept in: the system's log is trimmed after a while, this is not.
//!
//! A check meets damage that was found before once more, and newer kernels count it again on the drive's error counter
//! then. That is no news. So the places a check finds are remembered with the files that lie there, and what the counter
//! rises by for a known place is `quiet`: it is not told and does not make the drive "need attention" again.
//!
//! When in doubt, it is told: a notice too many is a nuisance, a missing one can cost files. So the quiet part is only
//! ever as large as what the counter of damaged data rose by since the last look, the known places the check met since
//! then, and the times the log says that the counter went up. It is nothing at all when another counter moved too
//! (failed writes, reads and flushes, old data), when an ordinary read met damage during the check, when the log is not
//! complete, or when the file system's own records are damaged. And every look at the counters uses it up.

use super::lines::Spot;
use super::run::{End, File, Found, Id, Place, MAX_FILES, MAX_SPOTS};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, Instant};

pub const FILE: &str = "file-checks.json";
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// A check that ended counts as "not looked at yet" for so long at most.
const LOOKED_AT_WITHIN: Duration = Duration::from_secs(2 * 3600);
/// How many file systems are remembered; the one not seen for longest goes first.
const MAX_VOLUMES: usize = 32;

/// One check, as it is kept and shown. The paths in it stay in the file and on the page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    pub id: Id,
    pub began: i64,
    /// 0: not known.
    pub ended: i64,
    pub took_s: u64,
    pub end: End,
    /// Damaged places that could not be repaired, and those the system reports as repaired.
    pub left: usize,
    pub repaired: usize,
    /// The numbers are "at least".
    pub more: bool,
    /// Some of the damage is in the file system's own records.
    pub own: bool,
    pub files: Vec<File>,
    pub files_more: bool,
    pub unnamed: usize,
    /// The part with the swap file was left out.
    pub swap: bool,
    /// The system wrote something during the check that Lunaris cannot place.
    pub noise: bool,
    /// Lunaris started it.
    pub ours: bool,
    /// How many drives of the file system were in it, and how many it has.
    pub drives: usize,
    pub of: usize,
    /// Damaged places and files of the check before it, which did not finish, that this one did not meet: it may have gone
    /// on from there without looking at them again, or have ended before it came to them.
    pub earlier: usize,
    pub earlier_files: Vec<File>,
    /// What the drives' counters added up to, when that was the same before it began and after it ended.
    pub total: Option<u64>,
}

impl Check {
    pub fn damaged(&self) -> bool {
        self.left > 0 || self.repaired > 0 || self.own
    }

    /// Damaged places that are still there, as far as this check and the one before it tell.
    pub fn open_places(&self) -> usize {
        self.left + self.earlier
    }

    /// The only check that may say "nothing found".
    pub fn clean(&self) -> bool {
        self.end == End::Finished && !self.damaged() && !self.more && !self.noise && self.earlier == 0
    }

    /// Puts what was found into it.
    pub fn with(mut self, f: &Found) -> Check {
        (self.left, self.repaired, self.more, self.own) = (f.left.len(), f.repaired.len(), f.more, f.own);
        (self.files, self.files_more, self.unnamed, self.swap) = (f.files.clone(), f.files_more, f.unnamed, f.swap);
        // The counter moved and no place was named for it.
        self.noise = f.noise || (f.counted > 0 && !self.damaged());
        self
    }
}

/// A check whose end was not seen yet.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Open {
    pub id: Id,
    pub began: i64,
    /// What the counters added up to before it.
    pub total: Option<u64>,
}

/// What a file system's counters say, all its drives together: damaged data, old data, and failed reads, writes and
/// flushes.
pub type Counts = [u64; 3];

/// What is remembered of one file system.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The newest check that is over, and the newest that finished when that is another one.
    pub last: Option<Check>,
    pub finished: Option<Check>,
    pub open: Option<Open>,
    /// Every place that stayed damaged in `last`, those from the check before it included.
    pub still: Vec<Place>,
    /// Damaged places the owner was told of (or that were there when Lunaris first looked), and those still to be told.
    pub told: Vec<Place>,
    pub fresh: Vec<Place>,
    /// Also still to be told: damage in the file system's own records, a warning Lunaris cannot place, and that reading or
    /// writing failed.
    pub own: bool,
    pub odd: bool,
    pub io: bool,
    /// The check the next five are about, and whether Lunaris started it.
    pub run: Id,
    pub run_ours: bool,
    /// The places that were news in it, and whether the other two were.
    pub run_new: Vec<Place>,
    pub run_own: bool,
    pub run_odd: bool,
    /// How many known places it had met, and how often it had been counted, at the last look; `None`: nothing more of it
    /// is quiet.
    pub used: Option<[u64; 2]>,
    /// The same as of now. Not kept over a restart: then what it added is told.
    #[serde(skip)]
    pub met: Option<[u64; 2]>,
    /// What the counters said at the last look.
    pub stood: Option<Counts>,
    /// A check ended then, and the counters were not looked at since.
    #[serde(skip)]
    pub ended: Option<Instant>,
    /// The counters added together.
    pub total: u64,
    /// Where the log is read on from.
    pub cursor: Option<String>,
    /// When it was last mounted while Lunaris looked; 0: never looked at.
    pub seen: i64,
    /// The owner started one from here between these two moments (the password window was open).
    pub asked: Option<(i64, i64)>,
}

/// What the notice about a drive's counter has to know of the checks (see `fscount::observe_with`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct News {
    pub quiet: u64,
    /// New damaged places, and how many of them had no good copy.
    pub places: usize,
    pub left: usize,
    /// Lunaris started that check: what had a good copy is repaired. One that only reads says the same of it.
    pub ours: bool,
    pub own: bool,
    pub odd: bool,
    pub io: bool,
}

impl Kept {
    pub fn finished(&self) -> Option<&Check> {
        self.last.as_ref().filter(|c| c.end == End::Finished).or(self.finished.as_ref())
    }

    pub fn unlooked(&self) -> bool {
        self.ended.is_some_and(|t| t.elapsed() < LOOKED_AT_WITHIN)
    }

    /// The newest check that left damage behind, unless a later one finished and found none.
    pub fn damage(&self) -> Option<&Check> {
        let hurt = |c: &&Check| c.open_places() > 0 || c.own;
        self.last.as_ref().filter(hurt).or_else(|| self.finished().filter(hurt))
    }

    /// Writes down a check that is over; one that was written down without its end is replaced.
    pub fn record(&mut self, mut c: Check, f: &Found) {
        let bare = |p: &Place| Place { files: Vec::new(), ..p.clone() };
        let mut still = std::mem::take(&mut self.still);
        // Only one that Lunaris started is sure to begin at the beginning, and only a whole one has met everything.
        let all = c.ours && c.end == End::Finished;
        match self.last.take() {
            Some(p) if p.end != End::Finished && !all => {
                let met: BTreeSet<_> = f.left.iter().chain(&f.repaired).map(Place::at).collect();
                still.retain(|x| !met.contains(&x.at()));
                c.earlier = still.len();
                let here = |x: &File, v: &[File]| v.iter().any(|y| y.path == x.path);
                for x in p.files.into_iter().chain(p.earlier_files) {
                    if !here(&x, &c.files) && !here(&x, &c.earlier_files) && c.earlier_files.len() < MAX_FILES {
                        c.earlier_files.push(x);
                    }
                }
                (c.own, c.more, c.files_more, c.noise) = (c.own | p.own, c.more | p.more, c.files_more | p.files_more, c.noise | p.noise);
            }
            other => {
                still.clear();
                self.finished = other.filter(|p| p.end == End::Finished && p.id != c.id).or(self.finished.take());
            }
        }
        still.extend(f.left.iter().map(bare));
        if c.end == End::Finished {
            self.finished = None;
            // All of it was read and everything was written down: a place that is not in it is damaged no more.
            if !f.more {
                let here: BTreeSet<_> = still.iter().chain(&f.repaired).map(Place::at).collect();
                self.told.retain(|p| here.contains(&p.at()));
                self.fresh.iter_mut().filter(|p| !here.contains(&p.at())).for_each(|p| p.gone = true);
            }
        }
        (self.still, self.last) = (still, Some(c));
    }

    /// Takes in what a check has found so far; `over`: it has ended.
    pub fn met(&mut self, id: &Id, ours: bool, f: &Found, over: bool) {
        if self.run != *id {
            // Damaged once more after it was repaired: that is new.
            self.told.retain(|p| !p.good_copy);
            (self.run, self.run_ours, self.used) = (id.clone(), ours, Some([0, 0]));
            (self.run_new, self.run_own, self.run_odd) = (Vec::new(), false, false);
        }
        let first = self.seen == 0;
        let mut known = 0;
        let mut new = Vec::new();
        {
            let run_new: BTreeSet<_> = self.run_new.iter().map(Place::at).collect();
            let at: BTreeMap<(Spot, String), usize> = self.told.iter().enumerate().map(|(i, p)| ((p.spot, p.dev.clone()), i)).collect();
            let files: BTreeSet<[u64; 2]> = self.told.iter().flat_map(|p| p.files.iter().copied()).collect();
            for p in f.left.iter().chain(&f.repaired).filter(|p| !run_new.contains(&p.at())) {
                let old = at.get(&(p.spot, p.dev.clone())).map(|i| &mut self.told[*i]);
                match old.filter(|o| if o.files.is_empty() { p.files.is_empty() || p.files.iter().any(|x| files.contains(x)) } else { o.files.iter().any(|x| p.files.contains(x)) }) {
                    Some(o) => {
                        known += 1;
                        o.good_copy = p.good_copy;
                        // Its snapshots come and go. One that never had a name may lose it again.
                        if !o.files.is_empty() {
                            o.files = p.files.clone();
                        }
                    }
                    None => new.push(p.clone()),
                }
            }
        }
        // The first look: what is there is old, as with the counters themselves.
        let to = if first { &mut self.told } else { &mut self.fresh };
        put(to, new.iter().cloned());
        if !first {
            self.run_new.extend(new.into_iter().map(|p| Place { files: Vec::new(), ..p }));
        }
        if f.own && !self.run_own {
            (self.run_own, self.own) = (true, self.own || !first);
        }
        if over && f.odd && f.left.is_empty() && f.repaired.is_empty() && !f.own && !self.run_odd {
            (self.run_odd, self.odd) = (true, self.odd || !first);
        }
        self.met = (!first && !f.more && !f.others && !f.own && !f.odd).then_some([known, f.counted]);
    }

    /// `now`: what the counters say, when this is a new reading of them.
    pub fn news(&self, now: Option<&Counts>) -> News {
        let quiet = match (self.met, self.used, self.stood, now) {
            (Some(met), Some(used), Some(was), Some(now)) if now[0] >= was[0] && now[1..] == was[1..] => (now[0] - was[0]).min(met[0].saturating_sub(used[0])).min(met[1].saturating_sub(used[1])),
            _ => 0,
        };
        let failed = matches!((self.stood, now), (Some(was), Some(now)) if now[2] > was[2]);
        News { quiet, places: self.fresh.len(), left: self.fresh.iter().filter(|p| !p.good_copy).count(), ours: self.run_ours, own: self.own, odd: self.odd, io: self.io || failed }
    }

    /// The counters were looked at, or the owner said "I checked this drive": what could be quiet until now is used up.
    pub fn used_up(&mut self, now: &Counts) {
        (self.used, self.stood) = (self.met, Some(*now));
    }

    /// What came of the look at the counters: whether the owner was told.
    pub fn looked(&mut self, now: Option<&Counts>, told: bool) {
        if let Some(now) = now {
            self.io = self.news(Some(now)).io;
            self.used_up(now);
            self.ended = None;
        }
        if told {
            let fresh = std::mem::take(&mut self.fresh);
            put(&mut self.told, fresh.into_iter().filter(|p| !p.gone));
            (self.own, self.odd, self.io) = (false, false, false);
        }
    }
}

/// Adds these places; one that is there already is replaced.
fn put(to: &mut Vec<Place>, new: impl Iterator<Item = Place>) {
    let new: Vec<Place> = new.collect();
    let at: BTreeSet<_> = new.iter().map(Place::at).collect();
    to.retain(|p| !at.contains(&p.at()));
    to.extend(new.iter().cloned());
    let extra = to.len().saturating_sub(2 * MAX_SPOTS);
    to.drain(..extra);
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Book {
    pub volumes: BTreeMap<String, Kept>,
}

impl Book {
    /// A file that is missing, damaged or far too large is an empty book: the log is read again.
    pub fn load(path: &Path) -> Book {
        use std::io::Read;
        let read = || {
            let mut buf = Vec::new();
            std::fs::File::open(path).ok()?.take(MAX_FILE_BYTES).read_to_end(&mut buf).ok()?;
            serde_json::from_slice(&buf).ok()
        };
        read().unwrap_or_default()
    }

    pub fn save(&mut self, path: &Path) -> std::io::Result<()> {
        while self.volumes.len() > MAX_VOLUMES {
            let Some(oldest) = self.volumes.iter().min_by_key(|(_, v)| v.seen).map(|(k, _)| k.clone()) else { break };
            self.volumes.remove(&oldest);
        }
        crate::history::ring::save_bytes(path, &serde_json::to_vec(self).map_err(std::io::Error::other)?).map(|_| ())
    }

    /// Whether anything but the time of the last look, and where the log is read on from, is different.
    pub fn differs(&self, old: &Book) -> bool {
        let core = |k: &Kept| Kept { seen: i64::from(k.seen != 0), cursor: None, met: None, ended: None, ..k.clone() };
        self.volumes.len() != old.volumes.len() || self.volumes.iter().any(|(k, v)| old.volumes.get(k).is_none_or(|o| core(o) != core(v)))
    }
}

#[cfg(test)]
#[path = "book_tests.rs"]
mod tests;
