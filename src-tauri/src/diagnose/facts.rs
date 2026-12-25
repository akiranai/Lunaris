//! The read-only facts a diagnosis needs: which USB hub and port, which drive, which program or service. Plain
//! reads of small files under `/sys` and `/proc` (at most 4 KB each, never `serial`, never a write) and the few
//! commands the crash and failed-service lists already use, each with a time limit. Nothing here starts a self-test,
//! mounts, loads a driver or holds a lock.

use super::catalogue::Family;
use super::{DamagedFile, DriveFacts, FindingFacts, KernelOrigin, Need, UsbFacts, UsbPort};
use crate::advice::fixit::{valid_unit, valid_word};
use crate::crashes::{list_crashes, Crash};
use crate::health::{verdict::Verdict as Health, DriveHealth};
use crate::logs::{failed_units, FailedUnit, GroupDetail, NamedFile};
use crate::paths::tilde;
use crate::runner::{Output, RunOpts, Runner, StreamHandle, DEFAULT_MAX_OUTPUT};
use regex::Regex;
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// How long one read-only command may take while facts are gathered.
pub const FACT_LIMIT: Duration = Duration::from_secs(5);
const FILE_CAP: u64 = 4096;
const MOUNTINFO_CAP: u64 = 512 * 1024;
/// How long the places of damaged files are looked at.
const PLACES_FOR: Duration = Duration::from_secs(1);
const MAX_PORTS: usize = 8;
const MAX_DEVICES: usize = 4;
const MAX_NEIGHBOURS: usize = 8;

/// A runner that gives every command a time limit (through `run_with`, which stops the whole command).
pub struct WithTimeout<'a> {
    pub inner: &'a dyn Runner,
    pub limit: Duration,
}

impl Runner for WithTimeout<'_> {
    fn run(&self, argv: &[String]) -> io::Result<Output> {
        self.run_env(argv, &[])
    }

    fn run_env(&self, argv: &[String], env: &[(&str, &str)]) -> io::Result<Output> {
        self.inner.run_with(argv, &RunOpts { stdin: &[], cwd: None, env, clear_env: false, timeout: self.limit, cancel: None, max_output: DEFAULT_MAX_OUTPUT })
    }

    /// The tighter of this limit and the caller's: a limit wrapped in a looser one stays tight.
    fn run_with(&self, argv: &[String], opts: &RunOpts) -> io::Result<Output> {
        self.inner.run_with(argv, &RunOpts { timeout: self.limit.min(opts.timeout), ..*opts })
    }

    fn stream(&self, argv: &[String]) -> io::Result<StreamHandle> {
        self.inner.stream(argv)
    }
}

// ---- USB ----

struct PortName {
    /// Folder of the hub: `6-4`, or `usb6` for a root hub.
    hub: String,
    /// Folder of the hub's interface: `6-4:1.0`, or `6-0:1.0` for a root hub.
    iface: String,
    /// The port number.
    n: u32,
    /// For a root hub, its bus number; its ports' devices are `<bus>-<n>`.
    root_bus: Option<String>,
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit())
}

/// `6-4-port2` (a hub on a bus) or `usb6-port3` (the root hub of bus 6); nothing else.
fn parse_port(name: &str) -> Option<PortName> {
    let (hub, n) = name.rsplit_once("-port")?;
    if !digits(n) {
        return None;
    }
    let n = n.parse().ok()?;
    if let Some(bus) = hub.strip_prefix("usb") {
        return digits(bus).then(|| PortName { hub: hub.to_string(), iface: format!("{bus}-0:1.0"), n, root_bus: Some(bus.to_string()) });
    }
    let (bus, rest) = hub.split_once('-')?;
    (digits(bus) && rest.split('.').all(digits)).then(|| PortName { hub: hub.to_string(), iface: format!("{hub}:1.0"), n, root_bus: None })
}

/// The text of a small file: it must resolve to a regular file under `entry`'s own folder (a link may not lead out),
/// at most 4 KB, control characters dropped, trimmed. Read only.
fn read_small(entry: &Path, rel: &str) -> Option<String> {
    let base = entry.canonicalize().ok()?;
    let file = entry.join(rel).canonicalize().ok()?;
    if !file.starts_with(&base) || !fs::metadata(&file).ok()?.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    fs::File::open(&file).ok()?.take(FILE_CAP).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string())
}

fn product(entry: &Path) -> Option<String> {
    read_small(entry, "product").filter(|s| !s.is_empty())
}

fn port_dir(root: &Path, p: &PortName, name: &str) -> PathBuf {
    root.join(&p.hub).join(&p.iface).join(name)
}

/// The devices one level below the hub, as (port number, folder name).
fn children(root: &Path, p: &PortName) -> Vec<(u32, String)> {
    let prefix = match &p.root_bus {
        Some(bus) => format!("{bus}-"),
        None => format!("{}.", p.hub),
    };
    let Ok(rd) = fs::read_dir(root) else { return Vec::new() };
    let mut v: Vec<(u32, String)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let rest = name.strip_prefix(&prefix)?;
            if !digits(rest) {
                return None;
            }
            Some((rest.parse().ok()?, name))
        })
        .collect();
    v.sort();
    v
}

/// Each named port with its logged and over-current counts, what is in it, the hub's name (else its neighbours)
/// and which names are one hub seen on two buses. `ports` are (name, times logged). Whatever cannot be read is
/// named in the second answer instead of guessed.
pub fn usb_facts(usb_root: &Path, ports: &[(String, u64)]) -> (UsbFacts, Vec<String>) {
    let mut facts = UsbFacts::default();
    let mut missing = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    let mut parsed: Vec<(String, PortName)> = Vec::new();
    for (name, logged) in ports {
        if seen.contains(&name.as_str()) || parsed.len() >= MAX_PORTS {
            continue;
        }
        seen.push(name);
        let Some(p) = parse_port(name) else { continue };
        let dir = port_dir(usb_root, &p, name);
        let mut port = UsbPort { name: name.clone(), logged: *logged, over_current_count: None, occupant: None };
        if fs::metadata(&dir).is_ok_and(|m| m.is_dir()) {
            port.over_current_count = read_small(&dir, "over_current_count").and_then(|t| t.parse().ok());
            if port.over_current_count.is_none() {
                missing.push(format!("Lunaris could not read the over-current counter of {name}."));
            }
        } else {
            missing.push(format!("Lunaris could not read {name} in the system's USB information."));
        }
        // What is plugged in: a folder for the port's device, or none at all when the hub itself is there.
        if fs::metadata(usb_root.join(&p.hub)).is_err() {
            missing.push(format!("Lunaris could not tell what is plugged into {name}."));
        } else {
            let child = children(usb_root, &p).into_iter().find(|(n, _)| *n == p.n);
            port.occupant = match child {
                None => Some(None),
                Some((_, folder)) => match product(&usb_root.join(folder)) {
                    Some(prod) => Some(Some(prod)),
                    None => {
                        missing.push(format!("Lunaris could not read the name of what is plugged into {name}."));
                        None
                    }
                },
            };
        }
        facts.ports.push(port);
        parsed.push((name.clone(), p));
    }
    // One hub seen twice: a port's `peer` link leads to the folder of another port in the list.
    let peer_of = |name: &str, p: &PortName| port_dir(usb_root, p, name).join("peer").canonicalize().ok();
    let folder_of = |name: &str, p: &PortName| port_dir(usb_root, p, name).canonicalize().ok();
    for (i, (a, pa)) in parsed.iter().enumerate() {
        for (b, pb) in parsed.iter().skip(i + 1) {
            let (fa, fb) = (folder_of(a, pa), folder_of(b, pb));
            let linked = fa.is_some() && fb.is_some() && (peer_of(a, pa) == fb || peer_of(b, pb) == fa);
            if linked {
                facts.one_hub_pairs.push((a.clone(), b.clone()));
            }
        }
    }
    if parsed.is_empty() {
        missing.push("Lunaris could not tell which USB socket the message was about.".into());
        return (facts, missing);
    }
    // The hub: its own name, else what else sits on it.
    facts.hub_name = parsed.iter().find_map(|(_, p)| product(&usb_root.join(&p.hub)));
    if facts.hub_name.is_none() {
        missing.push("Lunaris could not read the name of the hub.".into());
    }
    for (_, p) in &parsed {
        for (n, folder) in children(usb_root, p) {
            if n != p.n {
                if let Some(name) = product(&usb_root.join(folder)) {
                    if !facts.neighbours.contains(&name) && facts.neighbours.len() < MAX_NEIGHBOURS {
                        facts.neighbours.push(name);
                    }
                }
            }
        }
    }
    (facts, missing)
}

/// Every USB port name (`6-4-port2`, `usb6-port3`) the groups' variants name, with the times each was logged.
pub fn usb_ports(groups: &[GroupDetail]) -> Vec<(String, u64)> {
    let mut v: Vec<(String, u64)> = Vec::new();
    for (name, n) in groups.iter().flat_map(|g| g.variants.iter()) {
        if parse_port(name).is_none() {
            continue;
        }
        match v.iter_mut().find(|(x, _)| x == name) {
            Some(e) => e.1 += n,
            None => v.push((name.clone(), *n)),
        }
    }
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v
}

// ---- drives ----

fn drive_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^(?:(nvme\d+n\d+)(?:p\d+)?|(mmcblk\d+)(?:p\d+)?|((?:sd|vd|hd|xvd)[a-z]+)\d*)$").expect("fixed pattern"))
}

/// `nvme0n1p2` → `nvme0n1`, `sda1` → `sda`, `mmcblk0p1` → `mmcblk0`; `dm-0` and anything else → none.
fn drive_of(name: &str) -> Option<String> {
    let c = drive_re().captures(name)?;
    (1..=3).find_map(|i| c.get(i)).map(|m| m.as_str().to_string())
}

pub(crate) fn unescape_mount(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            out.push((b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0'));
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Mount points of `/dev/<name>` from `/proc/self/mountinfo`, home written as `~`.
fn mounts_of(wanted: &[String], mountinfo: &str, home: &Path) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for line in mountinfo.lines() {
        let Some((left, right)) = line.split_once(" - ") else { continue };
        if !right.split_whitespace().nth(1).is_some_and(|src| wanted.iter().any(|w| w == src)) {
            continue;
        }
        let Some(point) = left.split_whitespace().nth(4) else { continue };
        let shown = tilde(Path::new(&unescape_mount(point)), home);
        if !v.contains(&shown) {
            v.push(shown);
        }
    }
    v.truncate(4);
    v
}

/// Device → mounts from mountinfo (via tilde); partition → drive → the Drives page's reading of `/dev/<drive>`.
/// `health_ok` is `Some(the drive's own verdict == Healthy)`, `None` when unknown or absent. A volume (`dm-N`, `mdN`)
/// takes the reading of the one drive it sits on; over several it gets mounts only, and a line saying so.
pub fn drive_facts(devices: &[String], mountinfo: &str, drives: &[DriveHealth], home: &Path) -> (Vec<DriveFacts>, Vec<String>) {
    drive_facts_in(devices, mountinfo, drives, home, Path::new("/sys/block"))
}

/// The name a device-mapper volume (`dm-0`) is mounted under, `/dev/mapper/<name>`, from `<block_root>/dm-N/dm/name`.
pub(crate) fn mapper_source(block_root: &Path, name: &str) -> Option<String> {
    let n = read_small(&block_root.join(name), "dm/name")?;
    (!n.is_empty() && n.len() <= 100 && n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))).then(|| format!("/dev/mapper/{n}"))
}

/// `drive_facts` with the folder of block devices given (for tests).
pub fn drive_facts_in(devices: &[String], mountinfo: &str, drives: &[DriveHealth], home: &Path, block_root: &Path) -> (Vec<DriveFacts>, Vec<String>) {
    let mut out: Vec<DriveFacts> = Vec::new();
    let mut missing = Vec::new();
    for dev in devices {
        let name = dev.strip_prefix("/dev/").unwrap_or(dev);
        if name.is_empty() || name.len() > 30 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            continue;
        }
        let device = format!("/dev/{name}");
        if out.iter().any(|d| d.device == device) || out.len() >= MAX_DEVICES {
            continue;
        }
        let mut wanted = vec![device.clone()];
        if name.starts_with("dm-") {
            wanted.extend(mapper_source(block_root, name));
        }
        let mounts = mounts_of(&wanted, mountinfo, home);
        // An encrypted volume or a volume group on one drive is that drive's; over several it is not known which.
        let drive = drive_of(name).or_else(|| Some(crate::health::fscount::real_disks(block_root, name)).filter(|d| d.len() == 1 && d[0] != *name).map(|mut d| d.remove(0)));
        let health = drive.as_ref().and_then(|d| drives.iter().find(|h| h.device == format!("/dev/{d}")));
        let mut f = DriveFacts { device: device.clone(), mount: (!mounts.is_empty()).then(|| mounts.join(", ")), ..Default::default() };
        if let Some(h) = health {
            f.model = Some(h.model.clone()).filter(|m| !m.is_empty());
            f.health_word = Some(h.verdict.words().to_string());
            // Damaged files alone do not make it a failing drive.
            f.health_ok = match h.own().0 {
                Health::Unknown => None,
                v => Some(v == Health::Healthy),
            };
        }
        if f.mount.is_none() {
            missing.push(format!("Lunaris could not find where {device} is mounted."));
        }
        match (&drive, health) {
            (None, _) => missing.push(format!("Lunaris cannot tell which drive {device} sits on, so it has no health reading for it.")),
            (Some(d), h) if h.is_none_or(|h| h.plain) && drives.iter().any(|h| h.device.is_empty()) => missing.push(format!("Lunaris cannot tell which of the listed drives /dev/{d} is, so it has no health reading for it.")),
            (Some(d), h) if h.is_none_or(|h| h.plain) => missing.push(format!("Lunaris has no health reading for /dev/{d}.")),
            (Some(d), Some(h)) if h.own().0 == Health::Unknown => missing.push(format!("The health of /dev/{d} is unknown: the drive did not report enough.")),
            _ => {}
        }
        out.push(f);
    }
    (out, missing)
}

/// A volume made of other drives: `dm-0` (encrypted or a volume group), `md0` (software RAID). It has no health
/// reading of its own.
fn is_volume(name: &str) -> bool {
    name.strip_prefix("dm-").or_else(|| name.strip_prefix("md")).is_some_and(digits)
}

/// Block devices the groups' variants name (`sda1`, `nvme0n1p2`, `vda1`, `dm-0`, `md0`); a bare `ataN` link is left out.
pub fn drive_devices(groups: &[GroupDetail]) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for (name, _) in groups.iter().flat_map(|g| g.variants.iter()) {
        if (drive_of(name).is_some() || is_volume(name)) && !v.contains(name) {
            v.push(name.clone());
        }
    }
    v
}

// ---- damaged files ----

/// Where each Btrfs subvolume of `/dev/<device>` is mounted now, as (its number, mount point); a mount of only a
/// part of one is left out, because the names in the log start at its top.
fn subvolume_mounts(device: &str, mountinfo: &str, block_root: &Path) -> Vec<(u64, String)> {
    let mut wanted = vec![format!("/dev/{device}")];
    wanted.extend(mapper_source(block_root, device));
    mountinfo
        .lines()
        .filter_map(|line| {
            let (left, right) = line.split_once(" - ")?;
            let mut r = right.split_whitespace();
            let (fs, source, options) = (r.next()?, r.next()?, r.next()?);
            let mut l = left.split_whitespace().skip(3);
            let (top, point) = (l.next()?, l.next()?);
            let option = |name: &str| options.split(',').find_map(|o| o.strip_prefix(name));
            if fs != "btrfs" || !wanted.iter().any(|w| w == source) || option("subvol=") != Some(top) {
                return None;
            }
            Some((option("subvolid=")?.parse().ok()?, unescape_mount(point)))
        })
        .collect()
}

/// A file called only by its checksum, as program stores name theirs: any other name says more.
fn is_hash_name(path: &str) -> bool {
    let stem = path.rsplit('/').next().unwrap_or(path).split('.').next().unwrap_or("");
    stem.len() >= 32 && stem.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The number (inode) of the file at `path` below `top`, a mounted part of a drive; `None` when that cannot be told or it
/// is not a file. Looks at each folder on the way: no link is followed and no other file system entered. Opens nothing.
fn file_at(top: &Path, path: &str) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    let device = fs::symlink_metadata(top).ok().filter(|m| m.is_dir())?.dev();
    let mut at = top.to_path_buf();
    let mut parts = Path::new(path).components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else { return None };
        at.push(name);
        let m = fs::symlink_metadata(&at).ok().filter(|m| m.dev() == device)?;
        if parts.peek().is_none() {
            return m.is_file().then(|| m.ino());
        }
        if !m.is_dir() {
            return None;
        }
    }
    None
}

/// The last mount that decides what is at `point` (at it, or at a folder above it): the mounts are listed in the order
/// they were made, and a later one covers what was there.
fn mount_seen_at<'a>(point: &str, mountinfo: &'a str) -> Option<&'a str> {
    mountinfo.lines().rfind(|l| l.split_whitespace().nth(4).is_some_and(|p| Path::new(point).starts_with(unescape_mount(p))))
}

/// Whether a device name means the same drive from start-up to shutdown: drives in the computer, not on USB, whose names
/// are given again when another one is plugged in.
fn keeps_its_name(device: &str, block_root: &Path) -> bool {
    let disks = crate::health::fscount::real_disks(block_root, device);
    !disks.is_empty() && disks.iter().all(|d| ["nvme", "sd", "vd"].iter().any(|k| d.starts_with(k)) && fs::canonicalize(block_root.join(d)).is_ok_and(|p| !p.to_string_lossy().contains("/usb")))
}

/// The damaged files the groups' lines name, newest first, each once: a snapshot repeats a file under the same name
/// and inode, and a file with several names (hard links) is still one file. A name in a part of the drive that is
/// mounted now is written in full, the home folder as `~`.
pub fn damaged_files(groups: &[GroupDetail], mountinfo: &str, home: &Path, block_root: &Path) -> Vec<DamagedFile> {
    let mut files: Vec<Vec<&NamedFile>> = Vec::new();
    for n in groups.iter().flat_map(|g| g.files.iter()) {
        let same = |f: &Vec<&NamedFile>| f.iter().any(|x| x.device == n.device && x.inode == n.inode && (x.root == n.root || x.path == n.path));
        // A line can join two files met apart until now (a second name, seen in a snapshot first): they become one, at the newer place.
        let Some(first) = files.iter().position(same) else {
            files.push(vec![n]);
            continue;
        };
        while let Some(later) = files.iter().skip(first + 1).position(same) {
            let mut other = files.remove(first + 1 + later);
            files[first].append(&mut other);
        }
        files[first].push(n);
    }
    let until = Instant::now() + PLACES_FOR;
    files
        .iter()
        .filter_map(|f| {
            let mounts = subvolume_mounts(&f[0].device, mountinfo, block_root);
            let mut names: Vec<(bool, bool, String)> = f
                .iter()
                .map(|n| match mounts.iter().find(|(id, _)| *id == n.root) {
                    Some((_, point)) => (false, is_hash_name(&n.path), tilde(&Path::new(point).join(&n.path), home)),
                    None => (true, is_hash_name(&n.path), n.path.clone()),
                })
                .collect();
            names.sort();
            let (elsewhere, _, name) = names.into_iter().next()?;
            let mut paths: Vec<&str> = f.iter().map(|n| n.path.as_str()).collect();
            paths.sort_unstable();
            paths.dedup();
            // Whether another file is at this name now.
            let other_there = |n: &NamedFile| {
                let seen = |m: &(u64, String)| mount_seen_at(&m.1, mountinfo).is_some_and(|l| subvolume_mounts(&n.device, l, block_root).contains(m));
                let place = mounts.iter().find(|m| m.0 == n.root && seen(m));
                Instant::now() < until && place.and_then(|(_, point)| file_at(Path::new(point), &n.path)).is_some_and(|inode| inode != n.inode)
            };
            let replaced = !elsewhere && keeps_its_name(&f[0].device, block_root) && f.iter().filter(|n| mounts.iter().any(|m| m.0 == n.root)).all(|n| other_there(n));
            Some(DamagedFile { name, other_names: paths.len() - 1, in_use: (!mounts.is_empty()).then_some(!elsewhere), replaced })
        })
        .collect()
}

// ---- programs and services ----

fn program_res() -> &'static [Regex; 3] {
    static R: OnceLock<[Regex; 3]> = OnceLock::new();
    R.get_or_init(|| {
        [
            Regex::new(r"^Process \d+ \(([^)]*)\) of user \d+ dumped core").expect("fixed pattern"),
            Regex::new(r"^(.+?)\[\d+\]: segfault at ").expect("fixed pattern"),
            Regex::new(r"^traps: (.+?)\[\d+\] general protection fault").expect("fixed pattern"),
        ]
    })
}

fn unit_res() -> &'static [Regex; 2] {
    static R: OnceLock<[Regex; 2]> = OnceLock::new();
    R.get_or_init(|| {
        [
            Regex::new(r"^(\S+): (?:Failed with result|Main process exited|Start request repeated too quickly|Scheduled restart job)").expect("fixed pattern"),
            Regex::new(r"^Failed to start (.+?)\.?$").expect("fixed pattern"),
        ]
    })
}

/// (programs, crashed programs, services): names from the groups' sample lines, kept only when `valid_word` /
/// `valid_unit` accepts them. `crashed` are the programs that are in the crash list; a service is the owner's own
/// when it is a failed user unit (a service not in the failed list is taken as a system one).
pub fn program_facts(groups: &[GroupDetail], crashes: &[Crash], failed: &[FailedUnit]) -> (Vec<String>, Vec<String>, Vec<(String, bool)>) {
    let mut programs: Vec<String> = Vec::new();
    let mut units: Vec<(String, bool)> = Vec::new();
    for sample in groups.iter().flat_map(|g| g.samples.iter()) {
        for re in program_res() {
            if let Some(c) = re.captures(sample) {
                let name = c[1].to_string();
                if valid_word(&name) && !programs.contains(&name) {
                    programs.push(name);
                }
            }
        }
        let unit = unit_res()[0].captures(sample).map(|c| c[1].to_string()).or_else(|| unit_res()[1].captures(sample).and_then(|c| failed.iter().find(|u| u.description == c[1]).map(|u| u.name.clone())));
        if let Some(u) = unit.filter(|u| valid_unit(u)) {
            if !units.iter().any(|(n, _)| *n == u) {
                let owner = failed.iter().any(|f| f.name == u && f.scope == "user");
                units.push((u, owner));
            }
        }
    }
    let crashed = programs.iter().filter(|p| crashes.iter().any(|c| c.program() == p.as_str())).cloned().collect();
    (programs, crashed, units)
}

/// How often the service that failed most often failed. One failure writes several lines, so each kind of line is
/// counted for itself and the highest count holds. By the service's own name (a group's variants): `backup@1` and
/// `backup@2` are one message and two services.
fn service_failures(groups: &[GroupDetail]) -> Option<u64> {
    let mut seen: HashMap<(&str, &str), u64> = HashMap::new();
    for g in groups.iter().filter(|g| g.part_of.is_none()) {
        let (kind, unit) = match g.norm.split_once(": ") {
            Some((unit, what)) if what.starts_with("Failed with result") => ("result", unit),
            Some((unit, what)) => (what.get(..12).unwrap_or(what), unit),
            None => ("start", g.norm.as_str()),
        };
        let mut add = |name, n| *seen.entry((kind, name)).or_default() += n;
        match g.variants.as_slice() {
            [] => add(unit, g.count),
            each => each.iter().for_each(|(name, n)| add(name, *n)),
        }
    }
    seen.into_values().max()
}

/// Which graphics driver the lines name: `amdgpu`, `i915`, `nouveau` or `nvidia` (for `NVRM`).
fn gpu_driver(groups: &[GroupDetail]) -> Option<String> {
    groups.iter().flat_map(|g| g.samples.iter()).find_map(|s| {
        let l = s.to_lowercase();
        [("amdgpu", "amdgpu"), ("nvrm", "nvidia"), ("i915", "i915"), ("nouveau", "nouveau")].iter().find(|(k, _)| l.contains(k)).map(|(_, d)| d.to_string())
    })
}

/// Where the reports say they happened: first lines (the finding's own groups) before body lines, at most three,
/// each told once.
fn kernel_origin(groups: &[GroupDetail]) -> Vec<KernelOrigin> {
    let mut out: Vec<KernelOrigin> = Vec::new();
    let own = groups.iter().filter(|g| g.part_of.is_none());
    let body = groups.iter().filter(|g| g.part_of.is_some());
    for o in own.chain(body).flat_map(|g| g.samples.iter()).filter_map(|s| super::fold::origin_of(s)) {
        if out.len() == 3 {
            break;
        }
        if !out.contains(&o) {
            out.push(o);
        }
    }
    out
}

// ---- gathering ----

/// What was read once for a whole check; `facts_for` then builds each finding's facts without touching the machine
/// again, except the small `/sys` files of a USB finding.
pub struct FactSources {
    pub usb_root: PathBuf,
    pub mountinfo: String,
    pub drives: Vec<DriveHealth>,
    pub crashes: Vec<Crash>,
    pub failed: Vec<FailedUnit>,
    pub home: PathBuf,
    /// Where block devices are listed (`/sys/block`), to name a `dm-N` volume.
    pub block_root: PathBuf,
}

/// What a check needs read before facts can be built: only what the found families ask for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wants {
    /// A drive family is present: read mountinfo.
    pub drive: bool,
    /// A program or service family is present: run the crash and failed-service lists.
    pub commands: bool,
}

impl Wants {
    pub fn of<'a>(families: impl IntoIterator<Item = &'a Family>) -> Wants {
        let mut w = Wants::default();
        for f in families {
            w.drive |= f.needs.contains(&Need::Drive);
            w.commands |= f.needs.iter().any(|n| matches!(n, Need::Program | Need::Service));
        }
        w
    }
}

impl FactSources {
    /// Reads only what `wants` says is needed: mountinfo (capped) for a drive family, the crash and failed-service
    /// lists (each with a time limit) for a program or service family. `drives` is what the Drives page already
    /// knows (cloned out of its state, never read under a lock). Never call this while holding a lock.
    pub fn read(runner: &dyn Runner, usb_root: &Path, mountinfo: &Path, block_root: &Path, home: &Path, drives: Vec<DriveHealth>, wants: Wants) -> FactSources {
        let limited = WithTimeout { inner: runner, limit: FACT_LIMIT };
        let mut text = Vec::new();
        if wants.drive {
            if let Ok(f) = fs::File::open(mountinfo) {
                let _ = f.take(MOUNTINFO_CAP).read_to_end(&mut text);
            }
        }
        FactSources {
            usb_root: usb_root.to_path_buf(),
            mountinfo: String::from_utf8_lossy(&text).into_owned(),
            drives,
            crashes: if wants.commands { list_crashes(&limited) } else { Vec::new() },
            failed: if wants.commands { failed_units(&limited) } else { Vec::new() },
            home: home.to_path_buf(),
            block_root: block_root.to_path_buf(),
        }
    }

    /// The facts one finding's steps and card need, only for what its family `needs`. The finding's own service is
    /// first in `units`.
    ///
    /// Handled by `diagnose::check`: (1) `boot_s` is wall-clock epoch seconds, the same base as the journal times, and
    /// `after_startup` is computed from the current boot's lines only; (2) `read` runs the commands only for
    /// `Wants` the found families have, once per check, outside every lock.
    pub fn facts_for(&self, f: &Family, groups: &[GroupDetail]) -> FindingFacts {
        let mut facts = FindingFacts::default();
        if f.needs.contains(&Need::Usb) {
            let (u, missing) = usb_facts(&self.usb_root, &usb_ports(groups));
            facts.usb = Some(u);
            facts.missing.extend(missing);
        }
        if f.needs.contains(&Need::Drive) {
            let devices = drive_devices(groups);
            let (d, missing) = drive_facts_in(&devices, &self.mountinfo, &self.drives, &self.home, &self.block_root);
            facts.drives = d;
            facts.missing.extend(missing);
            if devices.is_empty() {
                facts.missing.push("Lunaris could not find which drive the message was about.".into());
            }
            facts.damaged = damaged_files(groups, &self.mountinfo, &self.home, &self.block_root);
        }
        if f.needs.iter().any(|n| matches!(n, Need::Program | Need::Service)) {
            let (programs, crashed, units) = program_facts(groups, &self.crashes, &self.failed);
            if f.needs.contains(&Need::Program) {
                if programs.is_empty() && crashed.is_empty() {
                    facts.missing.push("Lunaris could not find which program this was.".into());
                }
                facts.programs = programs;
                facts.crashed = crashed;
            }
            if f.needs.contains(&Need::Service) {
                if units.is_empty() {
                    facts.missing.push("Lunaris could not find which service this was.".into());
                }
                for (u, _) in &units {
                    if !self.failed.iter().any(|f| f.name == *u) {
                        facts.missing.push(format!("Lunaris could not tell whether {u} is your own service or the system's, so its commands assume the system's."));
                    }
                }
                facts.units = units;
                facts.failures = service_failures(groups);
                facts.held_back = groups.iter().any(|g| g.norm.ends_with("start-limit-hit'.") || g.norm.ends_with("Start request repeated too quickly."));
            }
        }
        if f.id == "gpu_reset" {
            facts.gpu_driver = gpu_driver(groups);
        }
        if f.id == "kernel_warning" || f.id == "kernel_fault" {
            facts.kernel_origin = kernel_origin(groups);
        }
        facts
    }
}
