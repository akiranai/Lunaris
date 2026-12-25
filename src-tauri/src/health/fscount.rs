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
    /// ext4: errors the file system noted since it was last checked.
    pub noted: u64,
    /// How many drives the volume uses.
    pub members: usize,
    #[serde(skip)]
    pub disks: Vec<String>,
    #[serde(skip)]
    pub mount: Option<String>,
    pub level: Level,
    /// It rose, and there was something before that: "again" is true.
    #[serde(skip)]
    pub again: bool,
    /// "This drive's file system has found damaged data 158 times …"; empty while nothing was counted.
    pub line: String,
    /// What that means now; empty while nothing was counted.
    pub note: String,
    /// The check to copy into a terminal; it only reads. Never run by Lunaris.
    pub command: Option<String>,
}

impl FsCount {
    pub fn total(&self) -> u64 {
        self.parts.iter().map(|(_, t)| *t).sum()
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

fn plain_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && !s.starts_with('.') && !s.contains(['/', '\0'])
}

/// The names in a folder, sorted; empty when it cannot be read.
fn names(dir: &Path) -> Vec<String> {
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

/// The five numbers of a Btrfs `error_stats` file as (failed checks, failed reads and writes); `None` when it does not
/// hold them all.
fn btrfs_stats(text: &str) -> Option<(u64, u64)> {
    let get = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(' ')?.trim().parse::<u64>().ok());
    let checks = get("corruption_errs")?.saturating_add(get("generation_errs")?);
    Some((checks, get("write_errs")?.saturating_add(get("read_errs")?).saturating_add(get("flush_errs")?)))
}

/// The shortest place where one of these devices is mounted as `fs`.
fn mounted_at(p: &Places, devices: &[String], fs: &str, mountinfo: &str) -> Option<String> {
    let wanted: Vec<String> = devices.iter().flat_map(|d| std::iter::once(format!("/dev/{d}")).chain(mapper_source(&p.block, d))).collect();
    let point = |line: &str| {
        let (left, right) = line.split_once(" - ")?;
        let mut r = right.split_whitespace();
        (r.next()? == fs && r.next().is_some_and(|s| wanted.iter().any(|w| w == s))).then(|| left.split_whitespace().nth(4).map(unescape_mount))?
    };
    mountinfo.lines().filter_map(point).filter(|m| m.starts_with('/') && !m.contains(char::is_control)).min_by_key(|m| (m.len(), m.clone()))
}

fn quoted(path: &str) -> String {
    if path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b)) { path.to_string() } else { shell_quote(path) }
}

fn key(basis: &str, salt: &str) -> String {
    super::udisks::short_id(basis, "", &format!("fscount:{salt}"))
}

fn disks_of(p: &Places, devices: &[String]) -> Vec<String> {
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
        let mut c = FsCount { members: disks.len(), disks, ..Default::default() };
        for id in names(&dir.join("devinfo")) {
            let Some((checks, io)) = std::fs::read_to_string(dir.join("devinfo").join(&id).join("error_stats")).ok().and_then(|t| btrfs_stats(&t)) else { continue };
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
        if total == 0 {
            return;
        }
        let levels: Vec<(Level, u64)> = self.parts.iter().map(|(k, t)| level_of(*t, remembered.get(k))).collect();
        self.level = levels.iter().map(|l| l.0).max().unwrap_or_default();
        let grown: u64 = levels.iter().map(|l| l.1).sum();
        self.again = self.level == Level::Risen && grown < total;
        let checked = self.parts.iter().any(|(k, _)| remembered.get(k).is_some_and(|r| r.checked));

        self.line = self.line_with(&self.mount.as_deref().filter(|_| several).map_or(String::new(), |m| format!(" in {m}")));

        let stays = if self.noted > 0 { "The count does not go down until the file system is checked and repaired" } else { "The count never goes down by itself" };
        let mut note: Vec<String> = Vec::new();
        match self.level {
            Level::Quiet => note.push(format!("{stays}. You checked this drive at this count; Lunaris speaks up again if it rises.")),
            Level::Watch => {
                note.push(format!("{stays}, so this can be from long ago."));
                if self.checks > 0 {
                    note.push("A check of the whole drive tells whether there are still damaged files.".into());
                }
            }
            Level::Risen => {
                note.push(format!("It went up by {grown} since {}.", if checked { "you last checked this drive" } else { "Lunaris first saw it" }));
                if self.checks > 0 {
                    note.push("Damaged spots were met again, or new ones appeared; a check tells which.".into());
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

    /// The sentence without the folder it is mounted at: for what leaves this PC.
    pub fn plain_line(&self) -> String {
        self.line_with("")
    }

    fn line_with(&self, place: &str) -> String {
        let total = self.total();
        let whose = if self.members > 1 { format!("The file system{place} on the group of {} drives this one belongs to", self.members) } else { format!("This drive's file system{place}") };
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
            (0, 0) => "counted errors",
            (0, _) => "failed to read or write",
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
        let several = d.files.iter().filter(|f| f.total() > 0).count() > 1;
        d.files.iter_mut().for_each(|f| f.say(remembered, several));
        let Some(worst) = d.files.iter().filter(|f| f.total() > 0).max_by_key(|f| (f.level, f.total())) else { continue };
        let (own, reason) = (d.verdict, d.reason.clone());
        let mut says = reason.replacen("no warnings, no errors", "the drive itself reports nothing wrong", 1);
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

/// Compares every counter with what is remembered and saves what is new: a notice for each file system whose total rose,
/// none for a total seen for the first time. With `wait` (alerts are muted, or a game is open) a rise is given but not
/// marked as told, so the next look gives it again. `true` when the saved map changed.
pub fn observe(saved: &mut BTreeMap<String, Remembered>, drives: &[DriveHealth], wait: bool) -> (Vec<AlertEvent>, bool) {
    let before = saved.clone();
    let mut done: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for (d, f) in drives.iter().flat_map(|d| d.files.iter().map(move |f| (d, f))) {
        let Some((first, _)) = f.parts.first() else { continue };
        if done.contains(&first.as_str()) {
            continue;
        }
        done.push(first);
        let mut grown = 0;
        for (k, total) in &f.parts {
            let r = saved.entry(k.clone()).or_insert(Remembered { base: *total, checked: false, seen: *total });
            if *total < r.base || *total < r.seen {
                *r = Remembered::default();
            }
            grown += total.saturating_sub(r.seen);
            if !wait {
                r.seen = *total;
            }
        }
        if grown == 0 {
            continue;
        }
        let what = if f.checks > 0 { "Damaged spots were met again, or new ones appeared. A check tells which; it counts the damaged spots again too. Advice has the command." } else { "Back up what matters. The Drives page says more." };
        out.push(AlertEvent { kind: Kind::Health, level: AlertLevel::Notice, subject: f.owner(&d.model), value: grown as f64, title: format!("{}: its file system counted {grown} more error{}", f.owner(&d.model), if grown == 1 { "" } else { "s" }), body: what.into() });
    }
    (out, *saved != before)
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
