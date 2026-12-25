//! From the kernel's lines to what a check came to: when it ran, how it ended, which places were damaged and which files
//! they belong to. Pure. One rule above all: only a check that read everything and ended well may say that it found
//! nothing.

use super::lines::{self, Rec, Spot, What};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The drives of one file system are started together; a small one can be done before the last one has begun.
const TOGETHER_US: u64 = 60_000_000;
/// The kernel writes at most ten lines of one kind in five seconds, and tells of the rest later or never.
const BURST: usize = 10;
const BURST_US: u64 = 5_000_000;
/// It writes at most a hundred lines of one weight in that time, whatever they say. The names are in there.
const FLOOD: usize = 100;
/// The files and places that are kept of one check.
pub const MAX_FILES: usize = 100;
pub const MAX_SPOTS: usize = 2000;
const MAX_NAMES: usize = 5000;
/// And of what lies at one place: a file and its snapshots.
const MAX_COPIES: usize = 32;
const MAX_PATH: usize = 400;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    /// Every drive of the file system was read to the end.
    Finished,
    /// Somebody asked for it to stop.
    Stopped,
    /// The system stopped it, for example because the PC went to sleep.
    Interrupted,
    /// An error ended it.
    Failed,
    /// The PC went off or restarted before it ended.
    CutOff,
    /// It ended well, but not every drive of the file system was in it.
    Partly,
    /// It began, and the log does not say how it ended. Also what a newer version may have written.
    #[default]
    #[serde(other)]
    Unknown,
}

/// Which check it is: the session, and how long the PC had been on when it began. A clock that is set changes neither.
pub type Id = (String, u64);

/// One check as the log has it: a line for each drive of the file system.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// Where in the log it begins.
    pub cursor: String,
    pub dev: String,
    pub boot: String,
    pub began: i64,
    pub began_us: u64,
    /// By the drive's number in the file system: when it ended, and the kernel's status.
    pub drives: BTreeMap<u64, Option<(i64, u64, i32)>>,
}

impl Run {
    pub fn id(&self) -> Id {
        (self.boot.clone(), self.began_us)
    }

    pub fn open(&self) -> bool {
        self.drives.values().any(Option::is_none)
    }

    /// When the last drive ended (0: not all of them did).
    pub fn ended(&self) -> (i64, u64) {
        if self.open() { (0, 0) } else { self.drives.values().flatten().map(|e| (e.0, e.1)).max_by_key(|e| e.1).unwrap_or_default() }
    }
}

/// The checks in a stretch of the log, in the order they began. An end without its beginning is left out: what came
/// before it is not known.
pub fn runs(recs: &[Rec]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for r in recs {
        match lines::read(&r.msg) {
            Some((dev, What::Began(id))) => {
                let same = out.iter_mut().rev().find(|x| x.dev == dev && x.boot == r.boot);
                match same.filter(|x| !x.drives.contains_key(&id) && (x.open() || r.up_us.saturating_sub(x.began_us) < TOGETHER_US)) {
                    Some(x) => {
                        x.drives.insert(id, None);
                    }
                    None => out.push(Run { cursor: r.cursor.clone(), dev: dev.into(), boot: r.boot.clone(), began: r.t, began_us: r.up_us, drives: BTreeMap::from([(id, None)]) }),
                }
            }
            Some((dev, What::Ended(id, status))) => {
                if let Some(e) = out.iter_mut().rev().find(|x| x.dev == dev && x.boot == r.boot).and_then(|x| x.drives.get_mut(&id)).filter(|e| e.is_none()) {
                    *e = Some((r.t, r.up_us, status));
                }
            }
            _ => {}
        }
    }
    out
}

/// How a check ended; `None` while it runs. `latest`: none began after it. `alive`: whether the program that runs checks
/// was there when the log was read, `None` when that cannot be seen. `members`: the drives of the file system now.
pub fn end_of(run: &Run, boot_now: &str, latest: bool, alive: Option<bool>, members: &[u64]) -> Option<End> {
    if run.open() {
        return if run.boot != boot_now {
            Some(End::CutOff)
        } else if latest && alive != Some(false) {
            None
        } else {
            Some(End::Unknown)
        };
    }
    let status: Vec<i32> = run.drives.values().flatten().map(|e| e.2).collect();
    let any = |f: &dyn Fn(i32) -> bool| status.iter().any(|s| f(*s));
    Some(if any(&|s| s != 0 && s != -libc::ECANCELED && s != -libc::EINTR) {
        End::Failed
    } else if any(&|s| s == -libc::EINTR) {
        End::Interrupted
    } else if any(&|s| s == -libc::ECANCELED) {
        End::Stopped
    } else if members.iter().any(|m| !run.drives.contains_key(m)) {
        End::Partly
    } else {
        End::Finished
    })
}

/// A damaged file, once, however many names and copies it has.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct File {
    /// Where it is now; when the part it is in is not mounted by itself, the path inside that part.
    pub path: String,
    pub whole: bool,
    /// The same damaged data is in a snapshot or a copy as well.
    pub copies: bool,
}

/// A damaged place, and what lies there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub spot: Spot,
    /// The drive it is on, where the file system has several: both copies of a file can have the same place.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub dev: String,
    /// The files (each one's part of the file system, and its number there), as far as the kernel named them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<[u64; 2]>,
    /// The system had a good copy.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub good_copy: bool,
    /// A later check read everything and did not meet it: it is still to be told, and damage there after that is new.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
}

impl Place {
    pub fn at(&self) -> (Spot, &str) {
        (self.spot, &self.dev)
    }
}

/// What the lines between a check's beginning and its end say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// Damaged places that stay damaged, and those the system says it had a good copy for.
    pub left: Vec<Place>,
    pub repaired: Vec<Place>,
    /// There were more than the kernel wrote down: the numbers are "at least".
    pub more: bool,
    /// Some of it is in the file system's own records.
    pub own: bool,
    pub files: Vec<File>,
    /// Not every name was written down.
    pub files_more: bool,
    /// Damaged places that no name was given for.
    pub unnamed: usize,
    pub swap: bool,
    /// Something was written that Lunaris cannot place, or a block could not be checked; `odd`: a warning or an error that
    /// is worth telling.
    pub noise: bool,
    pub odd: bool,
    /// How often a drive's error counter went up, as far as it was written down and not by an ordinary read.
    pub counted: u64,
    /// An ordinary read met damage meanwhile.
    pub others: bool,
}

/// Whether ten or more of these came within five seconds.
fn burst(times: &[u64], most: usize) -> bool {
    times.windows(most).any(|w| w[most - 1].saturating_sub(w[0]) < BURST_US)
}

fn clean_path(p: &str) -> String {
    p.chars().map(|c| if c.is_control() { '\u{fffd}' } else { c }).take(MAX_PATH).collect()
}

/// Reads the lines of one check of the file system on `dev`; `recs` begins where the check did and ends where it ended.
/// `several`: it is on more than one drive. `mounted` gives the folder a part of the file system (by its number) is
/// mounted at. `cut`: there were more lines than were read.
pub fn found(recs: &[Rec], dev: &str, several: bool, mounted: &dyn Fn(u64) -> Option<String>, cut: bool) -> Found {
    let mut f = Found { more: cut, files_more: cut, ..Default::default() };
    let (mut left, mut repaired) = (BTreeSet::<(Spot, String)>::new(), BTreeSet::<(Spot, String)>::new());
    let (mut left_at, mut repaired_at, mut warned_at) = (Vec::new(), Vec::new(), Vec::new());
    let mut own = BTreeSet::new();
    let mut named: Vec<(u64, u64, u64, String)> = Vec::new();
    // What lies at each place, also when only its number is known.
    let mut lies: BTreeMap<u64, BTreeSet<[u64; 2]>> = BTreeMap::new();
    // Whether an ordinary read was the last to meet damage.
    let mut reading = false;
    for r in recs {
        f.more |= lines::left_out(&r.msg);
        if r.msg.starts_with("BTRFS warning ") {
            warned_at.push(r.up_us);
        }
        let Some((d, what)) = lines::read(&r.msg) else { continue };
        // The limit on the lines is one for the whole kernel, so those of another file system count here too.
        if let What::Place { left, .. } = &what {
            if *left { &mut left_at } else { &mut repaired_at }.push(r.up_us);
        }
        if d != dev {
            continue;
        }
        match what {
            What::Began(_) | What::Ended(..) => continue,
            What::Read => {
                (reading, f.others) = (true, true);
                continue;
            }
            What::Counted => {
                f.counted += u64::from(!reading);
                continue;
            }
            What::Place { spot, dev, left: stays } => {
                if stays { &mut left } else { &mut repaired }.insert((spot, if several { dev } else { String::new() }));
            }
            What::Named { logical, root, inode, path } if named.len() < MAX_NAMES => {
                lies.entry(logical).or_default().insert([root, inode]);
                named.extend(path.map(|p| (logical, root, inode, p)));
            }
            What::Named { .. } => f.files_more = true,
            What::Own { logical } => {
                own.insert(logical);
            }
            What::First => f.own = true,
            What::Swap => f.swap = true,
            What::Else => {
                f.noise = true;
                f.odd |= !r.msg.starts_with("BTRFS info ") && !lines::old_layout(&r.msg);
            }
        }
        reading = false;
    }
    f.more |= burst(&left_at, BURST) || burst(&repaired_at, BURST);
    f.files_more |= f.more || burst(&warned_at, FLOOD);
    f.own |= !own.is_empty();
    let known: BTreeSet<u64> = named.iter().map(|n| n.0).chain(own).collect();
    f.unnamed = left.iter().filter(|(s, _)| !known.contains(&s[0])).count();
    f.files = files(named, mounted);
    f.files_more |= f.files.len() > MAX_FILES;
    f.files.truncate(MAX_FILES);
    // The lowest numbers first: the parts that are in use, not the newest snapshots.
    let lying = |s: &Spot| lies.get(&s[0]).map(|l| l.iter().take(MAX_COPIES).copied().collect()).unwrap_or_default();
    let places = |m: BTreeSet<(Spot, String)>, good_copy| m.into_iter().map(|(spot, dev)| Place { files: lying(&spot), spot, dev, good_copy, gone: false }).collect::<Vec<_>>();
    (f.left, f.repaired) = (places(left, false), places(repaired, true));
    for v in [&mut f.left, &mut f.repaired] {
        f.more |= v.len() > MAX_SPOTS;
        v.truncate(MAX_SPOTS);
    }
    f
}

/// One line for each damaged file: names of the same file, and the same file in a snapshot (the same number and the same
/// damaged place), are one.
fn files(named: Vec<(u64, u64, u64, String)>, mounted: &dyn Fn(u64) -> Option<String>) -> Vec<File> {
    struct One {
        inode: u64,
        places: BTreeSet<u64>,
        names: BTreeSet<(u64, String)>,
    }
    let mut all: Vec<One> = Vec::new();
    for (logical, root, inode, path) in named {
        let fits = |o: &One| o.inode == inode && (o.places.contains(&logical) || o.names.iter().any(|n| n.0 == root));
        let mut hits: Vec<usize> = (0..all.len()).filter(|i| fits(&all[*i])).collect();
        let at = if hits.is_empty() {
            all.push(One { inode, places: BTreeSet::new(), names: BTreeSet::new() });
            all.len() - 1
        } else {
            hits.remove(0)
        };
        // A line can show that two are one: the same place in a snapshot, and another place of the same file.
        for i in hits.into_iter().rev() {
            let o = all.remove(i);
            all[at].places.extend(o.places);
            all[at].names.extend(o.names);
        }
        all[at].places.insert(logical);
        all[at].names.insert((root, path));
    }
    let mut out: Vec<File> = all
        .into_iter()
        .map(|o| {
            let roots: BTreeSet<u64> = o.names.iter().map(|n| n.0).collect();
            let here = o.names.iter().filter_map(|(root, path)| mounted(*root).map(|m| format!("{}/{path}", m.trim_end_matches('/')))).min_by_key(|p| (p.chars().count(), p.clone()));
            let there = || o.names.iter().map(|n| n.1.clone()).min_by_key(|p| (p.chars().count(), p.clone())).unwrap_or_default();
            File { whole: here.is_some(), path: clean_path(&here.unwrap_or_else(there)), copies: roots.len() > 1 }
        })
        .collect();
    out.sort_by(|a, b| b.whole.cmp(&a.whole).then_with(|| a.path.cmp(&b.path)));
    out
}

#[cfg(test)]
#[path = "run_tests.rs"]
pub(crate) mod tests;
