//! The error counters the file systems keep by themselves: how often a file's own check failed, or reading or writing
//! did. A drive can call itself healthy while files on it are damaged, so these are shown next to its own verdict.
//!
//! Plain reads of `/sys`, no password. The counters never go down by themselves, so the owner can say "I checked this
//! drive": Lunaris remembers the total then and speaks up again only above it. What is remembered is keyed by a salted
//! hash; the file system's own id is never kept or shown.

use super::{DriveHealth, Verdict};
use crate::alerts::{AlertEvent, Kind, Level as AlertLevel};
use crate::convert::reformat::shell_quote;
use crate::diagnose::facts::{mapper_source, unescape_mount};
use crate::scrub::{
    book::{Counts, News},
    Brief, Pending,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// How a counter stands against what is remembered of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Nothing counted, or the owner has checked the drive at this total.
    #[default]
    Quiet,
    /// Counted before Lunaris first looked, and not checked by the owner yet.
    Watch,
    /// More than Lunaris remembers.
    Risen,
}

/// What Lunaris remembers of one counter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Remembered {
    /// The total the owner checked the drive at, or the first one Lunaris saw.
    pub base: u64,
    pub checked: bool,
    /// The highest total that was already spoken of in a notice (or seen first).
    pub seen: u64,
}

/// The counters of one mounted file system, as a drive's card shows them.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct FsCount {
    /// Every counter behind this, as (salted hash, total): Btrfs keeps one for each drive of the volume.
    pub parts: Vec<(String, u64)>,
    /// Btrfs: a file's own check failed (what was read is not what was written).
    pub checks: u64,
    /// Btrfs: reading or writing itself failed.
    pub io: u64,
    /// How many of `checks` were damaged data; the others found old data where newer was expected.
    #[serde(skip)]
    pub corrupt: u64,
    /// ext4: errors the file system noted since it was last checked.
    pub noted: u64,
    /// How many drives the volume uses.
    pub members: usize,
    #[serde(skip)]
    pub disks: Vec<String>,
    #[serde(skip)]
    pub mount: Option<String>,
    pub level: Level,
    /// It rose while a check runs, or since one that was not looked at yet: whether that is news is not known.
    #[serde(skip)]
    pub waits: bool,
    /// It rose, and there was something before that: "again" is true.
    #[serde(skip)]
    pub again: bool,
    /// "This drive's file system has found damaged data 158 times …"; empty while nothing was counted.
    pub line: String,
    /// What that means now; empty while nothing was counted.
    pub note: String,
    /// The check to copy into a terminal; it only reads. Never run by Lunaris. Empty where the Drives page has a button.
    pub command: Option<String>,
    /// What the checks of its files are remembered under, and what the last one said (see `scrub`). Btrfs only.
    #[serde(skip)]
    pub volume: Option<String>,
    #[serde(skip)]
    pub check: Option<Brief>,
}

impl FsCount {
    pub fn total(&self) -> u64 {
        self.parts.iter().map(|(_, t)| *t).sum()
    }

    /// Its counters by what they count (Btrfs).
    pub fn counts(&self) -> Counts {
        [self.corrupt, self.checks.saturating_sub(self.corrupt), self.io]
    }

    /// A check that moves the counters just now, or did and was not looked at yet, when that explains what they rose by.
    fn pending(&self) -> Option<Pending> {
        let [_, old, io] = self.counts();
        self.check.as_ref()?.pending.filter(|p| p.others.is_some_and(|n| old.saturating_add(io) <= n))
    }

    /// Something was counted, or a check left damage behind: the kernels from 6.4 to 6.15 do not count what a check finds.
    pub fn hurt(&self) -> bool {
        self.total() > 0 || self.places() > 0
    }

    fn places(&self) -> usize {
        self.check.as_ref().map_or(0, |c| c.places)
    }
}

/// Where the counters are read (a test gives its own folders).
#[derive(Clone, Debug)]
pub struct Places {
    pub btrfs: PathBuf,
    pub ext4: PathBuf,
    pub block: PathBuf,
    pub by_uuid: PathBuf,
    pub mountinfo: PathBuf,
}

impl Places {
    pub fn system() -> Places {
        Places { btrfs: "/sys/fs/btrfs".into(), ext4: "/sys/fs/ext4".into(), block: "/sys/block".into(), by_uuid: "/dev/disk/by-uuid".into(), mountinfo: "/proc/self/mountinfo".into() }
    }
}

/// What the counters of these file systems say, by `FsCount::volume`.
pub(crate) fn counts_of<'a>(files: impl Iterator<Item = &'a FsCount>) -> BTreeMap<String, Counts> {
    files.filter_map(|f| Some((f.volume.clone()?, f.counts()))).collect()
}

fn plain_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && !s.starts_with('.') && !s.contains(['/', '\0'])
}

/// The names in a folder, sorted; empty when it cannot be read.
pub(crate) fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).map(|d| d.flatten().filter_map(|e| e.file_name().into_string().ok()).collect()).unwrap_or_default();
    v.sort();
    v
}

/// The real drives under a block device: a partition's drive, and what an encrypted volume, a volume group or a RAID
/// is made of, however deep.
pub fn real_disks(block: &Path, name: &str) -> Vec<String> {
    fn walk(block: &Path, name: &str, depth: u8, out: &mut Vec<String>) {
        if depth == 0 || !plain_name(name) {
            return;
        }
        if block.join(name).is_dir() {
            let under = names(&block.join(name).join("slaves"));
            if under.is_empty() {
                out.push(name.to_string());
            }
            under.iter().for_each(|u| walk(block, u, depth - 1, out));
        } else if let Some(disk) = names(block).into_iter().find(|d| name.starts_with(d.as_str()) && block.join(d).join(name).is_dir()) {
            walk(block, &disk, depth - 1, out);
        }
    }
    let mut out = Vec::new();
    walk(block, name, 8, &mut out);
    out.sort();
    out.dedup();
    out
}

/// The five numbers of a Btrfs `error_stats` file as damaged data, old data, and failed reads, writes and flushes;
/// `None` when it does not hold them all.
pub(crate) fn btrfs_stats(text: &str) -> Option<Counts> {
    let get = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(' ')?.trim().parse::<u64>().ok());
    Some([get("corruption_errs")?, get("generation_errs")?, get("write_errs")?.saturating_add(get("read_errs")?).saturating_add(get("flush_errs")?)])
}

pub(crate) fn add(a: Counts, b: Counts) -> Counts {
    [0, 1, 2].map(|i| a[i].saturating_add(b[i]))
}

/// One place where a file system is mounted.
#[derive(Clone, Debug, PartialEq)]
pub struct MountPoint {
    pub at: String,
    /// The folder inside the file system that shows there.
    pub root: String,
    /// Its own options and those of the file system.
    pub options: String,
}

/// Every place where one of these devices is mounted as `fs`.
pub(crate) fn mounts_of(p: &Places, devices: &[String], fs: &str, mountinfo: &str) -> Vec<MountPoint> {
    let wanted: Vec<String> = devices.iter().flat_map(|d| std::iter::once(format!("/dev/{d}")).chain(mapper_source(&p.block, d))).collect();
    let point = |line: &str| {
        let (left, right) = line.split_once(" - ")?;
        let mut r = right.split_whitespace();
        if r.next()? != fs || !r.next().is_some_and(|s| wanted.iter().any(|w| w == s)) {
            return None;
        }
        let mut l = left.split_whitespace().skip(3);
        let (root, at, own) = (unescape_mount(l.next()?), unescape_mount(l.next()?), l.next().unwrap_or(""));
        Some(MountPoint { at, root, options: format!("{own},{}", r.next().unwrap_or("")) })
    };
    mountinfo.lines().filter_map(point).filter(|m| m.at.starts_with('/') && !m.at.contains(char::is_control)).collect()
}

/// The shortest place where one of these devices is mounted as `fs`.
fn mounted_at(p: &Places, devices: &[String], fs: &str, mountinfo: &str) -> Option<String> {
    mounts_of(p, devices, fs, mountinfo).into_iter().map(|m| m.at).min_by_key(|m| (m.len(), m.clone()))
}

fn quoted(path: &str) -> String {
    if path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b)) { path.to_string() } else { shell_quote(path) }
}

/// A Btrfs file system's own key: what its checks are remembered under (see `scrub`).
pub(crate) fn volume_key(uuid: &str, salt: &str) -> String {
    key(&format!("btrfs:{uuid}"), salt)
}

fn key(basis: &str, salt: &str) -> String {
    super::udisks::short_id(basis, "", &format!("fscount:{salt}"))
}

pub(crate) fn disks_of(p: &Places, devices: &[String]) -> Vec<String> {
    let mut v: Vec<String> = devices.iter().flat_map(|d| real_disks(&p.block, d)).collect();
    v.sort();
    v.dedup();
    v
}

/// The counters of every Btrfs and ext4 file system that is mounted now. One that cannot be read is left out: it is
/// not known, which is not the same as none.
pub fn read(p: &Places, salt: &str) -> Vec<FsCount> {
    let mountinfo = std::fs::read(&p.mountinfo).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let mut out = Vec::new();
    for uuid in names(&p.btrfs) {
        let dir = p.btrfs.join(&uuid);
        let devices = names(&dir.join("devices"));
        let disks = disks_of(p, &devices);
        let mut c = FsCount { members: disks.len(), disks, volume: Some(volume_key(&uuid, salt)), ..Default::default() };
        for id in names(&dir.join("devinfo")) {
            let Some([corrupt, old, io]) = std::fs::read_to_string(dir.join("devinfo").join(&id).join("error_stats")).ok().and_then(|t| btrfs_stats(&t)) else { continue };
            let checks = corrupt.saturating_add(old);
            c.corrupt = c.corrupt.saturating_add(corrupt);
            c.checks = c.checks.saturating_add(checks);
            c.io = c.io.saturating_add(io);
            c.parts.push((key(&format!("btrfs:{uuid}:{id}"), salt), checks.saturating_add(io)));
        }
        if c.parts.is_empty() || c.disks.is_empty() {
            continue;
        }
        c.mount = mounted_at(p, &devices, "btrfs", &mountinfo);
        if c.total() > 0 {
            c.command = c.mount.as_deref().map(|m| format!("sudo btrfs scrub start -Br {}", quoted(m)));
        }
        out.push(c);
    }
    for dev in names(&p.ext4) {
        let Some(noted) = std::fs::read_to_string(p.ext4.join(&dev).join("errors_count")).ok().and_then(|t| t.trim().parse::<u64>().ok()) else { continue };
        let devices = [dev.clone()];
        let disks = disks_of(p, &devices);
        if disks.is_empty() {
            continue;
        }
        let uuid = names(&p.by_uuid).into_iter().find(|u| std::fs::read_link(p.by_uuid.join(u)).is_ok_and(|t| t.file_name().is_some_and(|f| f == dev.as_str())));
        let source = mapper_source(&p.block, &dev).unwrap_or_else(|| format!("/dev/{dev}"));
        let mount = mounted_at(p, &devices, "ext4", &mountinfo);
        // It can only be checked while it is unmounted, so there is no command for a part of the running system.
        let apart = mount.as_deref().is_some_and(|m| ["/run/media/", "/media/", "/mnt/"].iter().any(|s| m.starts_with(s)));
        let command = (noted > 0 && apart).then(|| format!("sudo e2fsck -fn {}", quoted(&source)));
        out.push(FsCount { parts: vec![(key(&format!("ext4:{}", uuid.as_deref().unwrap_or(&source)), salt), noted)], noted, members: disks.len(), disks, mount, command, ..Default::default() });
    }
    out
}

/// Puts every counter on the cards of the drives it belongs to. A drive that has no card (the disk service is absent or
/// does not list it) gets a plain one. While a card has no device, that card may be this very drive: then the plain one
/// says so, and claims nothing about a health reading.
pub fn attach(drives: &mut Vec<DriveHealth>, counts: &[FsCount], block: &Path, salt: &str) {
    let unsure = drives.iter().any(|d| d.device.is_empty());
    let reason = if unsure { "Lunaris cannot tell which of the listed drives this is" } else { "Lunaris has no health reading for this drive" };
    let mut disks: Vec<&String> = counts.iter().flat_map(|c| &c.disks).collect();
    disks.sort();
    disks.dedup();
    for disk in disks {
        let device = format!("/dev/{disk}");
        if drives.iter().any(|d| d.device == device) {
            continue;
        }
        let model = std::fs::read_to_string(block.join(disk).join("device/model")).ok().map(|m| m.trim().to_string()).filter(|m| !m.is_empty() && m.len() <= 80 && !m.contains(char::is_control));
        let kind = if disk.starts_with("nvme") { "NVMe" } else { "Other" };
        drives.push(DriveHealth { id: key(&format!("disk:{disk}"), salt), model: model.unwrap_or_else(|| format!("Drive {disk}")), device, kind: kind.into(), reason: reason.into(), plain: true, ..Default::default() });
    }
    for d in drives {
        let Some(disk) = d.device.strip_prefix("/dev/").filter(|n| !n.is_empty()) else { continue };
        d.files = counts.iter().filter(|c| c.disks.iter().any(|x| x == disk)).cloned().collect();
    }
}

fn times(n: u64) -> String {
    if n == 1 { "once".into() } else { format!("{n} times") }
}

/// How one total stands, and by how much it is above what is remembered.
fn level_of(total: u64, r: Option<&Remembered>) -> (Level, u64) {
    match r {
        _ if total == 0 => (Level::Quiet, 0),
        None => (Level::Watch, 0),
        // Less than before: the counter was started again, so all of it is new.
        Some(r) if total < r.base => (Level::Risen, total),
        Some(r) if total > r.base => (Level::Risen, total - r.base),
        Some(r) => (if r.checked { Level::Quiet } else { Level::Watch }, 0),
    }
}

const CABLE: &str = "A loose cable, a drive unplugged while in use or a failing drive can cause this.";

impl FsCount {
    fn say(&mut self, remembered: &BTreeMap<String, Remembered>, several: bool) {
        let total = self.total();
        let can = self.check.as_ref().is_some_and(|c| c.can);
        if can {
            self.command = None;
        }
        if total == 0 {
            if self.hurt() {
                self.level = Level::Watch;
                self.line = self.found_by_check(&self.whose("")).unwrap_or_default();
                self.note = "This stays until a check finds nothing damaged.".into();
            }
            return;
        }
        // While a check runs, and until what it found was looked at, the drive stands as it stood at the last look.
        let pending = self.pending();
        let stands = |t: u64, r: Option<&Remembered>| r.filter(|r| pending.is_some() && t > r.seen && r.seen >= r.base).map_or(t, |r| r.seen);
        let levels: Vec<(Level, u64)> = self.parts.iter().map(|(k, t)| level_of(stands(*t, remembered.get(k)), remembered.get(k))).collect();
        self.waits = self.parts.iter().any(|(k, t)| stands(*t, remembered.get(k)) != *t);
        self.level = levels.iter().map(|l| l.0).max().unwrap_or_default();
        let grown: u64 = levels.iter().map(|l| l.1).sum();
        self.again = self.level == Level::Risen && grown < total;
        let checked = self.parts.iter().any(|(k, _)| remembered.get(k).is_some_and(|r| r.checked));

        self.line = self.line_with(&self.mount.as_deref().filter(|_| several).map_or(String::new(), |m| format!(" in {m}")));

        let stays = if self.noted > 0 { "The count does not go down until the file system is checked and repaired" } else { "The count never goes down by itself" };
        let mut note: Vec<String> = Vec::new();
        if let Some(p) = pending {
            note.push(if p.over { "A check of its files has just ended. Lunaris looks at what it found within minutes." } else { "A check of its files is under way. Lunaris will tell you what it finds." }.into());
        }
        match self.level {
            Level::Quiet if self.waits => note.push(format!("{stays}.")),
            Level::Quiet => note.push(format!("{stays}. You checked this drive at this count; Lunaris speaks up again if it rises.")),
            Level::Watch => {
                note.push(format!("{stays}, so this can be from long ago."));
                if self.checks > 0 {
                    note.push(self.found_by_check("").unwrap_or_else(|| "A check of the whole drive tells whether there are still damaged files.".into()));
                }
            }
            Level::Risen => {
                note.push(format!("It went up by {grown} since {}.", if checked { "you last checked this drive" } else { "Lunaris first saw it" }));
                if self.checks > 0 {
                    note.push("Damaged spots were met again, or new ones appeared; a check tells which.".into());
                    note.extend(self.found_by_check(""));
                }
                note.push(format!("{stays}."));
            }
        }
        if self.level != Level::Quiet {
            if self.io > 0 {
                note.push(CABLE.into());
            }
            if self.noted > 0 {
                note.push(if self.command.is_some() { "It can only be checked while it is not in use: unmount it in Storage first." } else { "It can only be checked while it is not in use; most systems do that when the computer starts." }.into());
            }
        }
        self.note = note.join(" ");
    }

    /// What the last check that says something about the damage came to. `on`: what it was a check of, when that is not
    /// clear from the sentence before.
    fn found_by_check(&self, on: &str) -> Option<String> {
        let c = self.check.as_ref()?;
        let on = if on.is_empty() { String::new() } else { format!(" of {}{}", on[..1].to_lowercase(), &on[1..]) };
        if c.clean {
            return Some(format!("The check{on} on {} found nothing damaged.", c.day));
        }
        (c.places > 0).then(|| format!("The check{on} on {} found damage in {}{} place{}.", c.day, if c.more { "at least " } else { "" }, c.places, if c.places == 1 { "" } else { "s" }))
    }

    fn whose(&self, place: &str) -> String {
        if self.members > 1 { format!("The file system{place} on the group of {} drives this one belongs to", self.members) } else { format!("This drive's file system{place}") }
    }

    /// The sentence without the folder it is mounted at: for what leaves this PC.
    pub fn plain_line(&self) -> String {
        if self.total() == 0 {
            return self.line.clone();
        }
        self.line_with("")
    }

    fn line_with(&self, place: &str) -> String {
        let total = self.total();
        let whose = self.whose(place);
        let mut line = match (self.checks, self.io) {
            (0, 0) => format!("{whose} has counted {total} error{} since it was last checked.", if total == 1 { "" } else { "s" }),
            (0, io) => format!("{whose} has failed to read or write {} since its counter started.", times(io)),
            (c, 0) => format!("{whose} has found damaged data {} since its counter started.", times(c)),
            (c, io) => format!("{whose} has found damaged data {} and failed to read or write {} since its counter started.", times(c), times(io)),
        };
        if self.members > 1 {
            line.push_str(" Lunaris cannot tell which drive it was.");
        }
        line
    }

    /// "its file system has found damaged data", for the reason line of the drive; "again" when that has happened before.
    fn trouble(&self) -> String {
        let what = match (self.checks, self.io) {
            (0, 0) if self.total() > 0 => "counted errors",
            (0, 1..) => "failed to read or write",
            (_, 0) => "found damaged data",
            // Only the sum is remembered, so it is not known which of the two rose.
            _ => return format!("its file system has found damaged data and failed to read or write{}", if self.again { ", and the count has gone up" } else { "" }),
        };
        format!("its file system has {what}{}", if self.again { " again" } else { "" })
    }

    /// Whose count it is, for a notice: on several drives nobody knows which one it was.
    fn owner(&self, model: &str) -> String {
        if self.members > 1 { format!("A volume on {} drives", self.members) } else { model.to_string() }
    }
}

/// Says how the counters on each drive stand against what is remembered, and lets that weigh on the drive's verdict: it
/// can make it worse, never better, and a drive with anything counted never reads "no errors".
pub fn settle(drives: &mut [DriveHealth], remembered: &BTreeMap<String, Remembered>) {
    for d in drives {
        let several = d.files.iter().filter(|f| f.hurt()).count() > 1;
        d.files.iter_mut().for_each(|f| f.say(remembered, several));
        let Some(worst) = d.files.iter().filter(|f| f.hurt()).max_by_key(|f| (f.level, f.total())) else { continue };
        let (own, reason) = (d.verdict, d.reason.clone());
        let mut says = reason.replacen("no warnings, no errors", "the drive itself reports nothing wrong", 1);
        if d.files.iter().any(|f| f.waits) {
            says = format!("a check of its files is {}; {says}", if d.files.iter().any(|f| f.waits && f.check.as_ref().is_some_and(|c| c.pending.is_some_and(|p| !p.over))) { "under way" } else { "just over" });
        }
        let from_files = match worst.level {
            Level::Quiet => None,
            Level::Watch => Some((Verdict::Watch, worst.trouble())),
            Level::Risen => Some((Verdict::Attention, worst.trouble())),
        };
        if let Some((v, trouble)) = from_files {
            // What the drive says of itself comes first when that is a warning already.
            says = if matches!(own, Verdict::Healthy | Verdict::Unknown) { format!("{trouble}; {says}") } else { format!("{says}; {trouble}") };
            if v.severity() > own.severity() {
                d.verdict = v;
            }
        }
        d.reason = says;
        d.own = Some((own, reason));
    }
}

/// What there is to tell of one file system's counter, in numbers: more of it that comes before this was told is added.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rise {
    /// The counter, by its salted hash.
    pub key: String,
    /// Whose count it is (`FsCount::owner`).
    pub owner: String,
    pub grown: u64,
    /// New damaged places that checks found, and how many of them had no good copy; whether Lunaris started those checks.
    pub places: usize,
    pub left: usize,
    pub ours: bool,
    /// A check found damage in the file system's own records, wrote a warning, or could not read or write.
    pub own: bool,
    pub odd: bool,
    pub io: bool,
    /// It counts files whose check failed; or only that reading or writing did.
    pub checks: bool,
    pub only_io: bool,
    /// The system's warning is news of its own, added to other news.
    pub warned: bool,
}

impl Rise {
    /// This and what came after it.
    pub fn with(&self, newer: &Rise) -> Rise {
        let warning_alone = |r: &Rise| r.odd && r.grown == 0 && r.places == 0 && !r.own;
        Rise {
            warned: self.warned || newer.warned || warning_alone(self) != warning_alone(newer),
            grown: self.grown.saturating_add(newer.grown),
            places: self.places.saturating_add(newer.places),
            left: self.left.saturating_add(newer.left),
            // Only when it is true of both.
            ours: (self.ours || self.places == 0) && (newer.ours || newer.places == 0),
            own: self.own || newer.own,
            odd: self.odd || newer.odd,
            io: self.io || newer.io || self.only_io != newer.only_io,
            checks: self.checks || newer.checks,
            only_io: self.only_io && newer.only_io,
            ..newer.clone()
        }
    }

    /// What is left of it once `told` of it was told.
    pub fn after(&self, told: &Rise) -> Rise {
        Rise { grown: self.grown.saturating_sub(told.grown), places: self.places.saturating_sub(told.places), left: self.left.saturating_sub(told.left), ..self.clone() }
    }

    pub fn event(&self) -> AlertEvent {
        let Rise { grown, .. } = *self;
        let places = format!("{} damaged place{}", self.places, if self.places == 1 { "" } else { "s" });
        const OWN: &str = "found damage in the file system's own records";
        let title = if grown > 0 {
            format!("its file system counted {grown} more error{}", if grown == 1 { "" } else { "s" })
        } else if self.places > 0 {
            format!("a check found {places}")
        } else if self.own {
            format!("a check {OWN}")
        } else {
            "the system wrote a warning during a check".into()
        };
        let mut what: Vec<String> = Vec::new();
        if self.places > 0 {
            what.push(if grown > 0 { format!("A check of the files found {places}.") } else { "Some files there may be damaged.".into() });
            if self.left == 0 {
                what.push(if self.ours { "The system reports them as repaired." } else { "The system had a good copy to repair them from." }.into());
            }
        }
        if self.own && (grown > 0 || self.places > 0) {
            what.push(format!("A check {OWN}."));
        }
        if self.warned {
            what.push("The system wrote a warning during a check.".into());
        }
        if self.io || (self.only_io && grown > 0) {
            what.push("Reading or writing failed.".into());
        }
        if what.is_empty() && self.checks && grown > 0 {
            what.push("Damaged spots were met again, or new ones appeared. A check tells which; the Drives page says how.".into());
        } else {
            if self.own || self.io || self.warned || self.places == 0 {
                what.push("Back up what matters.".into());
            }
            what.push("The Drives page says more.".into());
        }
        AlertEvent { kind: Kind::Health, level: AlertLevel::Notice, subject: self.owner.clone(), value: grown.max(self.places as u64) as f64, title: format!("{}: {title}", self.owner), body: what.join(" ") }
    }
}

/// Compares every counter with what is remembered and saves what is new: a notice for each file system whose total rose,
/// none for a total seen for the first time. With `wait` (alerts are muted, or a game is open) a rise is given but not
/// marked as told, so the next look gives it again. `true` when the saved map changed.
pub fn observe(saved: &mut BTreeMap<String, Remembered>, drives: &[DriveHealth], wait: bool) -> (Vec<AlertEvent>, bool) {
    let (out, changed, _) = observe_with(saved, drives, wait, &BTreeMap::new());
    (out, changed)
}

/// The same with what the checks of the files found (by `FsCount::volume`): what a check adds to a counter by meeting
/// damage again that the owner was told of is remembered without a word; a damaged place that is new is told, also when
/// the counter does not move. The last list says for each of them whether it was told.
pub fn observe_with(saved: &mut BTreeMap<String, Remembered>, drives: &[DriveHealth], wait: bool, news: &BTreeMap<String, News>) -> (Vec<AlertEvent>, bool, Vec<(String, bool)>) {
    let (out, changed, came) = rises(saved, drives, wait, news);
    (out.iter().map(Rise::event).collect(), changed, came)
}

/// The same in numbers, as the hub keeps what waits.
pub fn rises(saved: &mut BTreeMap<String, Remembered>, drives: &[DriveHealth], wait: bool, news: &BTreeMap<String, News>) -> (Vec<Rise>, bool, Vec<(String, bool)>) {
    let before = saved.clone();
    let mut done: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    let mut came = Vec::new();
    for (d, f) in drives.iter().flat_map(|d| d.files.iter().map(move |f| (d, f))) {
        let Some((first, _)) = f.parts.first() else { continue };
        if done.contains(&first.as_str()) {
            continue;
        }
        done.push(first);
        let new = f.volume.as_ref().and_then(|v| news.get(v)).copied().unwrap_or_default();
        let (mut grown, mut quiet) = (0, new.quiet);
        for (k, total) in &f.parts {
            let r = saved.entry(k.clone()).or_insert(Remembered { base: *total, checked: false, seen: *total });
            if *total < r.base || *total < r.seen {
                *r = Remembered::default();
            }
            let up = total.saturating_sub(r.seen);
            let known = up.min(quiet);
            quiet -= known;
            (r.seen, r.base) = (r.seen + known, r.base + known);
            grown += up - known;
            if !wait {
                r.seen = *total;
            }
        }
        let tell = grown > 0 || new.places > 0 || new.own || new.odd;
        came.extend(f.volume.clone().map(|v| (v, tell && !wait)));
        if !tell {
            continue;
        }
        out.push(Rise { key: first.clone(), owner: f.owner(&d.model), grown, places: new.places, left: new.left, ours: new.ours, own: new.own, odd: new.odd, io: new.io, checks: f.checks > 0, only_io: f.checks == 0 && f.io > 0, warned: false });
    }
    (out, *saved != before, came)
}

/// What came of "I checked this drive".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checked {
    Remembered,
    /// A count is not the one the page showed any more: nothing is remembered, the owner sees the new one first.
    Moved,
    /// None of them is a counter there is now.
    Gone,
}

/// "I checked this drive": remembers the totals the owner had on the screen, if they are still the ones there are `now`.
pub fn confirm(saved: &mut BTreeMap<String, Remembered>, shown: &[(String, u64)], now: &[FsCount]) -> Checked {
    let there: Vec<(&String, u64, u64)> = shown.iter().filter_map(|(k, t)| now.iter().flat_map(|f| &f.parts).find(|(x, _)| x == k).map(|(_, n)| (k, *t, *n))).collect();
    if there.is_empty() {
        return Checked::Gone;
    }
    if there.iter().any(|(_, shown, now)| shown != now) {
        return Checked::Moved;
    }
    for (k, total, _) in there {
        saved.insert(k.clone(), Remembered { base: total, checked: true, seen: total });
    }
    Checked::Remembered
}

#[cfg(test)]
#[path = "fscount_tests.rs"]
mod tests;
