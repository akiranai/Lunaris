//! Which whole drives the running system uses, asked from the kernel (`/proc`, `/sys`, `/dev`; read only).
//!
//! The disk service names no drive for some blocks (NVMe, with version 2.12.1), so "is this on the system's own
//! drive?" cannot rest on it alone. Everything the system runs from is followed down to whole drives here: the
//! folders of the system, swap, and what the system's table mounts there; through encryption, LVM, RAID, btrfs over
//! several drives, disk images and swap files.
//!
//! What cannot be followed is never guessed: the answer is then "not known", and that counts as the system's.

use super::{is_allowed_mount, is_system_mount, norm, unescape_octal, Block, SystemUse, SYSTEM_MOUNTS};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Names of whole drives as the kernel gives them (`sda`, `nvme0n1`).
type Drives = BTreeSet<String>;

/// File systems that live on no drive of this computer: in memory, made by the kernel, or on the network.
const NO_DRIVE: [&str; 35] = [
    "tmpfs", "ramfs", "devtmpfs", "devpts", "proc", "sysfs", "securityfs", "selinuxfs", "smackfs", "cgroup", "cgroup2", "pstore", "bpf", "debugfs", "tracefs", "configfs", "fusectl", "mqueue", "hugetlbfs", "efivarfs", "binfmt_misc", "rpc_pipefs", "nfsd", "nsfs", "resctrl", "nfs", "nfs4", "cifs", "smb3", "9p", "virtiofs", "ceph", "afs", "davfs", "coda",
];
/// Folders the system also runs from that are not in the list of folders Lunaris never unmounts.
const MORE_SYSTEM: [&str; 7] = ["/etc", "/sysroot", "/ostree", "/lib", "/lib64", "/bin", "/sbin"];
/// Fedora Atomic's layer of names in front of `/`. The files themselves, and the image with the names, are below `/sysroot`.
const OSTREE_NAMES: &str = "/run/ostree/.private/cfsroot-lower";
/// Mapped on mapped on mapped...: more than this is a loop.
const DEEP: u8 = 12;

struct Mount {
    /// `major:minor`; major 0 when the file system is not on one device.
    dev: String,
    point: String,
    fs: String,
    source: String,
    options: String,
}

/// The kernel's answers, below `root` (`/`, or a made-up tree in the tests).
struct Kernel {
    root: PathBuf,
    mounts: Vec<Mount>,
    /// Mounts already followed (containers lay many folders of one file system over each other).
    done: RefCell<HashMap<String, (Drives, bool)>>,
}

/// The names in a folder; none when there is no such folder, `None` when it cannot be read.
fn names_in(dir: &Path) -> Option<Vec<String>> {
    match std::fs::read_dir(dir) {
        Ok(rd) => rd.map(|e| e.ok()?.file_name().into_string().ok()).collect(),
        Err(e) if e.kind() == ErrorKind::NotFound => Some(Vec::new()),
        Err(_) => None,
    }
}

fn text_of(p: &Path) -> std::io::Result<String> {
    std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn at_or_below(m: &str, folder: &str) -> bool {
    m.strip_prefix(folder).is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// A folder the running system uses.
fn is_used(point: &str) -> bool {
    is_system_mount(point) || MORE_SYSTEM.iter().any(|f| at_or_below(point, f))
}

/// One line of `/proc/self/mountinfo`.
fn mount_from(line: &str) -> Option<Mount> {
    let (left, right) = line.split_once(" - ")?;
    let l: Vec<&str> = left.split(' ').collect();
    let r: Vec<&str> = right.split(' ').collect();
    Some(Mount { dev: l.get(2)?.to_string(), point: norm(&unescape_octal(l.get(4)?))?, fs: r.first()?.to_string(), source: unescape_octal(r.get(1)?), options: r.get(2).copied().unwrap_or_default().to_string() })
}

/// The folders of an overlay's `lowerdir=`, which are split by colons; one inside a name has a backslash before it.
fn lower_dirs(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut chars) = (Vec::new(), String::new(), s.chars());
    while let Some(c) = chars.next() {
        match c {
            '\\' => cur.extend(chars.next()),
            ':' => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    out.push(cur);
    out
}

/// A name as `/dev/disk/by-label` writes it.
fn link_name(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii() && !c.is_ascii_alphanumeric() && !"#+-.:=@_".contains(c) { format!("\\x{:02x}", c as u32) } else { c.to_string() }).collect()
}

impl Kernel {
    fn read(root: &Path) -> Option<Kernel> {
        // The mount table is octal-escaped, and is only taken as a whole: a line that is not understood could be the one that matters.
        let mounts = text_of(&root.join("proc/self/mountinfo")).ok()?.lines().map(mount_from).collect::<Option<Vec<_>>>()?;
        Some(Kernel { root: root.to_path_buf(), mounts, done: RefCell::default() })
    }

    fn block(&self) -> PathBuf {
        self.root.join("sys/block")
    }

    /// The disk a kernel name belongs to: itself, or the one a partition sits on.
    fn disk_of(&self, name: &str) -> Option<String> {
        if name.is_empty() || name.contains('/') || name.starts_with('.') {
            return None;
        }
        if self.block().join(name).is_dir() {
            return Some(name.to_string());
        }
        names_in(&self.block())?.into_iter().find(|d| self.block().join(d).join(name).join("partition").exists())
    }

    /// The whole drives below a device, by its kernel name. An empty answer is memory (zram); `None`: cannot be followed.
    fn drives_of(&self, name: &str, depth: u8) -> Option<Drives> {
        if depth > DEEP {
            return None;
        }
        let disk = self.disk_of(name)?;
        let dir = self.block().join(&disk);
        let below = names_in(&dir.join("slaves"))?;
        if !below.is_empty() {
            let mut out = Drives::new();
            for b in &below {
                out.extend(self.drives_of(b, depth + 1)?);
            }
            return Some(out);
        }
        if disk.starts_with("loop") {
            let file = text_of(&dir.join("loop/backing_file")).ok()?;
            return self.drives_of_path(file.trim_end_matches('\n'), depth + 1);
        }
        if disk.starts_with("zram") {
            return match text_of(&dir.join("backing_dev")) {
                Ok(t) if t.trim() != "none" => self.drives_of(&self.name_of(t.trim())?, depth + 1),
                Err(e) if e.kind() != ErrorKind::NotFound => None,
                _ => Some(Drives::new()),
            };
        }
        // Only real hardware has a device behind it; a mapped device with nothing below it cannot be followed.
        dir.join("device").exists().then(|| Drives::from([disk]))
    }

    /// The USB device a disk is a part of: the folder above its interface (`.../2-1/2-1:1.0/host6/.../block/sdb`).
    /// Two docks are two of them, the slots of one card reader are one. Empty for a disk that is not on USB.
    fn usb_of(&self, disk: &str) -> String {
        let is_interface = |s: &str| s.split_once(':').is_some_and(|(port, i)| port.contains('-') && i.contains('.') && (port.to_string() + i).chars().all(|c| c.is_ascii_digit() || c == '-' || c == '.'));
        let real = std::fs::canonicalize(self.block().join(disk)).unwrap_or_default();
        let above = real.ancestors().find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(is_interface)).and_then(Path::parent);
        above.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// The kernel name of a device file (`/dev/mapper/luks-root` is `dm-0`).
    fn name_of(&self, device: &str) -> Option<String> {
        let rest = device.strip_prefix("/dev/")?;
        let dev = std::fs::canonicalize(self.root.join("dev"));
        if let (Ok(dev), Ok(real)) = (dev, std::fs::canonicalize(self.root.join("dev").join(rest))) {
            // The kernel writes `cciss!c0d0` for `/dev/cciss/c0d0`.
            return Some(real.strip_prefix(dev).ok()?.to_str()?.replace('/', "!"));
        }
        let mapped = rest.strip_prefix("mapper/")?;
        names_in(&self.block())?.into_iter().find(|d| text_of(&self.block().join(d).join("dm/name")).is_ok_and(|n| n.trim() == mapped))
    }

    /// The mount a path is on.
    fn mount_holding(&self, path: &str) -> Option<&Mount> {
        let path = norm(path)?;
        self.mounts.iter().filter(|m| m.point == "/" || at_or_below(&path, &m.point)).max_by_key(|m| m.point.trim_end_matches('/').matches('/').count())
    }

    /// The whole drives a file or folder is on.
    fn drives_of_path(&self, path: &str, depth: u8) -> Option<Drives> {
        let path = path.strip_suffix(" (deleted)").unwrap_or(path);
        match self.follow(self.mount_holding(path)?, depth + 1) {
            (d, true) if !d.is_empty() => Some(d),
            _ => None,
        }
    }

    /// The whole drives below a mount, and whether all of it could be followed.
    fn follow(&self, m: &Mount, depth: u8) -> (Drives, bool) {
        let key = format!("{} {} {} {} {}", m.dev, m.point == "/", m.fs, m.source, m.options);
        if let Some(d) = self.done.borrow().get(&key) {
            return d.clone();
        }
        let found = self.follow_anew(m, depth);
        self.done.borrow_mut().insert(key, found.clone());
        found
    }

    fn follow_anew(&self, m: &Mount, depth: u8) -> (Drives, bool) {
        let lost = (Drives::new(), false);
        if depth > DEEP {
            return lost;
        }
        let whole = |d: Option<Drives>| d.filter(|d| !d.is_empty()).map_or((Drives::new(), false), |d| (d, true));
        if !m.dev.starts_with("0:") {
            let link = std::fs::canonicalize(self.root.join("sys/dev/block").join(&m.dev)).ok();
            let Some(mut out) = link.and_then(|p| self.drives_of(p.file_name()?.to_str()?, depth + 1)) else { return lost };
            // Some file systems keep their log on another device and name it here (XFS: `logdev=`, `rtdev=`).
            for o in m.options.split(',').filter_map(|o| Some(unescape_octal(o.split_once('=')?.1))).filter(|v| v.starts_with("/dev/")) {
                match self.name_of(&o).and_then(|n| self.drives_of(&n, depth + 1)) {
                    Some(d) => out.extend(d),
                    None => return lost,
                }
            }
            return whole(Some(out));
        }
        if m.fs == "btrfs" {
            return whole(self.name_of(&m.source).and_then(|n| self.btrfs_drives(&n, depth)));
        }
        if NO_DRIVE.contains(&m.fs.as_str()) {
            return (Drives::new(), true);
        }
        if m.fs == "overlay" {
            // Several folders laid over each other: each is followed to where it is.
            let (mut out, mut all) = (Drives::new(), true);
            for o in m.options.split(',') {
                let Some((key, dirs)) = o.split_once('=').filter(|(k, _)| ["lowerdir", "lowerdir+", "datadir+", "upperdir", "workdir"].contains(k)) else { continue };
                let dirs = unescape_octal(dirs);
                for d in if key == "lowerdir" { lower_dirs(&dirs) } else { vec![dirs] }.iter().filter(|d| !d.is_empty() && *d != OSTREE_NAMES) {
                    // The layers of `/` were named before the drives had their places: a name in a place for the
                    // owner's drives could be another drive by now.
                    let moved = m.point == "/" && self.mount_holding(d).is_some_and(|h| is_allowed_mount(&h.point));
                    match self.drives_of_path(d, depth + 1).filter(|_| !moved) {
                        Some(found) => out.extend(found),
                        None => all = false,
                    }
                }
            }
            return (out.clone(), all && !out.is_empty());
        }
        if m.fs == "ecryptfs" {
            return whole(self.drives_of_path(&m.source, depth + 1));
        }
        // A file system over several devices that names them all (bcachefs).
        let mut out = Drives::new();
        for s in m.source.split(':') {
            match self.name_of(s).and_then(|n| self.drives_of(&n, depth + 1)) {
                Some(d) => out.extend(d),
                None => return lost,
            }
        }
        whole(Some(out))
    }

    /// Every drive of the btrfs volume a device belongs to (the mount table names only one of them).
    fn btrfs_drives(&self, name: &str, depth: u8) -> Option<Drives> {
        let volumes = self.root.join("sys/fs/btrfs");
        let members = names_in(&volumes)?.into_iter().map(|v| names_in(&volumes.join(v).join("devices"))).collect::<Option<Vec<_>>>()?;
        let mut out = Drives::new();
        for n in members.iter().find(|m| m.iter().any(|n| n == name))? {
            out.extend(self.drives_of(n, depth + 1)?);
        }
        Some(out)
    }

    /// Every whole drive the running system uses. `None`: some of it could not be followed.
    fn in_use(&self) -> Option<Drives> {
        let mut out = Drives::new();
        let fstab = text_of(&self.root.join("etc/fstab")).unwrap_or_default();
        // (what, the folder or "none", the kind) of each line.
        let table: Vec<(String, String, &str)> = fstab.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).filter(|f| f.len() > 2 && !f[0].starts_with('#')).map(|f| (unescape_octal(f[0]), norm(&unescape_octal(f[1])).unwrap_or_default(), f[2])).collect();
        for m in self.mounts.iter().filter(|m| is_used(&m.point)) {
            let (main, core) = (m.point == "/", SYSTEM_MOUNTS.contains(&m.point.as_str()) || MORE_SYSTEM.contains(&m.point.as_str()));
            if m.fs == "autofs" && !main {
                // Opened on first use. Once open there is a second line; until then the system's table says what it is.
                let known = self.opened_by_systemd(&m.point) || self.mounts.iter().any(|o| o.point == m.point && o.fs != "autofs") || table.iter().any(|t| t.1 == m.point);
                if core && !known {
                    return None;
                }
                continue;
            }
            let (drives, all) = self.follow(m, 0);
            // A program's own mount deep in a folder (a container, an AppImage) is not what the system runs from.
            let aside = !core && m.dev.starts_with("0:") && (m.fs == "overlay" || m.fs.starts_with("fuse"));
            if (!all && !aside) || (main && drives.is_empty()) {
                return None;
            }
            out.extend(drives);
        }
        if !self.mounts.iter().any(|m| m.point == "/") {
            return None;
        }
        let swaps = match text_of(&self.root.join("proc/swaps")) {
            Ok(t) => t,
            Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
            Err(_) => return None,
        };
        for s in swaps.lines().skip(1).filter_map(|l| l.split_whitespace().next()).map(unescape_octal) {
            out.extend(if s.starts_with("/dev/") { self.drives_of(&self.name_of(&s)?, 0)? } else { self.drives_of_path(&s, 0)? });
        }
        // The table may name a system folder or swap that is not in use right now. A drive that is not there is no matter.
        for (what, ..) in table.iter().filter(|(_, dir, kind)| *kind == "swap" || (!dir.is_empty() && is_used(dir))) {
            if let Some(name) = self.name_in_table(what) {
                out.extend(self.drives_of(&name, 0)?);
            } else if what.starts_with('/') && !what.starts_with("/dev/") {
                out.extend(self.drives_of_path(what, 0).unwrap_or_default());
            }
        }
        Some(out)
    }

    /// A folder for start files that systemd itself opens on first use: it takes them only from the drive that holds `/`.
    fn opened_by_systemd(&self, point: &str) -> bool {
        let unit = format!("{}.automount", point.trim_start_matches('/').replace('/', "-"));
        self.root.join("run/systemd/generator.late").join(&unit).exists() && !self.root.join("etc/systemd/system").join(&unit).exists()
    }

    /// The device a line of the system's table names (`UUID=...`, `LABEL=...`, `/dev/...`), when it is connected.
    fn name_in_table(&self, what: &str) -> Option<String> {
        let Some((key, value)) = what.split_once('=').filter(|_| !what.starts_with('/')) else { return self.name_of(what) };
        let value = value.trim_matches('"');
        let by = ["uuid", "label", "partuuid", "partlabel", "id"].into_iter().find(|k| key.eq_ignore_ascii_case(k))?;
        self.name_of(&format!("/dev/disk/by-{by}/{}", if by.ends_with("label") { link_name(value) } else { value.to_string() }))
    }
}

/// The real drives a folder is on (see `real_drives`). `None`: it cannot be followed.
pub fn drives_of_folder(folder: &Path, root: &Path) -> Option<BTreeSet<String>> {
    Kernel::read(root)?.drives_of_path(folder.to_str()?, 0).map(|d| real_drives(&d))
}

/// Two kernel disks can be one real drive: the namespaces of an NVMe drive, the start areas of an eMMC one.
pub fn real_drives(d: &BTreeSet<String>) -> BTreeSet<String> {
    d.iter().map(|n| n.strip_prefix("nvme").and_then(|r| r.split_once('n')).map(|(c, _)| format!("nvme{c}")).or_else(|| Some(n.split_once("boot")?.0.to_string()).filter(|m| m.starts_with("mmcblk"))).unwrap_or_else(|| n.clone())).collect()
}

/// Writes on every block which whole drives it lives on and whether the running system uses one of them.
pub fn mark(blocks: &mut [Block], root: &Path) {
    let kernel = Kernel::read(root);
    let used = kernel.as_ref().and_then(Kernel::in_use).map(|d| real_drives(&d));
    for b in blocks.iter_mut() {
        let name = b.device.strip_prefix("/dev/").map(|n| n.replace('/', "!")).unwrap_or_default();
        let drives = kernel.as_ref().and_then(|k| k.drives_of(&name, 0)).unwrap_or_default();
        b.system = match &used {
            Some(u) if !drives.is_empty() && real_drives(&drives).is_disjoint(u) => SystemUse::No,
            Some(_) if !drives.is_empty() => SystemUse::Yes,
            _ => SystemUse::NotKnown,
        };
        // Nothing in between: the block is a whole drive or a partition right on it.
        b.usb = kernel.as_ref().zip(drives.first().filter(|_| drives.len() == 1)).map(|(k, d)| k.usb_of(d)).unwrap_or_default();
        b.direct = drives.len() == 1 && kernel.as_ref().and_then(|k| k.disk_of(&name)).is_some_and(|d| drives.contains(&d));
        b.drives = drives;
    }
}

#[cfg(test)]
#[path = "system_tests.rs"]
mod tests;
