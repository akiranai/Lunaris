//! Drives: mounted filesystems, whole disks nobody has mounted, and I/O totals.

use super::hwmon::{hwmons, limit_c, temp_c, Hwmon};
use super::read_trim;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

/// (`fuseblk` is how the NTFS and exFAT helper programs show a disk partition.)
const REAL_FS: [&str; 9] = ["btrfs", "ext4", "xfs", "f2fs", "vfat", "ntfs", "ntfs3", "exfat", "fuseblk"];
/// Block devices that are not physical disks.
const NOT_DISKS: [&str; 6] = ["zram", "loop", "dm-", "ram", "md", "sr"];

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Drive {
    #[serde(serialize_with = "crate::paths::lossy_path")]
    pub mount: PathBuf,
    pub device: String,
    pub fs: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    /// Free for the owner's files. Some file systems keep a little back, so used and free can be less than the whole.
    pub avail_bytes: u64,
    pub model: Option<String>,
    pub temp_c: Option<f32>,
    /// The whole disk this mount lives on ("nvme0n1"), also behind an encrypted or mapped device: the key that
    /// ties it to the drive-health list. The first one, where there are several.
    pub disk: Option<String>,
    /// Every whole disk behind it (LVM, RAID and btrfs can span several); empty when that cannot be told.
    pub disks: Vec<String>,
}

/// The space of one mounted file system.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Space {
    pub total: u64,
    pub used: u64,
    pub avail: u64,
}

impl Drive {
    /// What files can use at most: the part in use and the part free for the owner.
    pub fn usable_bytes(&self) -> u64 {
        self.used_bytes.saturating_add(self.avail_bytes)
    }

    /// How full it is, counted as `df` does: used, of what files can use. `None` when it has no size.
    pub fn used_pct(&self) -> Option<f64> {
        (self.usable_bytes() > 0).then(|| self.used_bytes as f64 * 100.0 / self.usable_bytes() as f64)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Unmounted {
    pub device: String,
    pub model: Option<String>,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IoCounters {
    pub read_bytes: u64,
    pub write_bytes: u64,
}

struct MountLine {
    device: String,
    mount: PathBuf,
    fs: String,
}

/// `/proc/mounts` escapes space, tab, newline and backslash as `\040` style octal.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            let v = u32::from(b[i + 1] - b'0') * 64 + u32::from(b[i + 2] - b'0') * 8 + u32::from(b[i + 3] - b'0');
            out.push(v as u8);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn mounts(root: &Path) -> Vec<MountLine> {
    let text = fs::read_to_string(root.join("proc/mounts")).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (dev, mnt, fs) = (f.next()?, f.next()?, f.next()?);
            Some(MountLine { device: unescape(dev), mount: PathBuf::from(unescape(mnt)), fs: fs.to_string() })
        })
        .collect()
}

/// Names of the whole disks under a block device or partition name. Mapper and RAID devices are followed
/// through all their `slaves`; `None` when any part of the chain cannot be followed.
fn disks_of_name(root: &Path, name: &str, depth: u8) -> Option<BTreeSet<String>> {
    if depth > 6 {
        return None;
    }
    let block = root.join("sys/block");
    if block.join(name).is_dir() {
        if !(name.starts_with("dm-") || name.starts_with("md")) {
            return Some(BTreeSet::from([name.to_string()]));
        }
        let mut out = BTreeSet::new();
        for slave in fs::read_dir(block.join(name).join("slaves")).ok()?.flatten() {
            out.extend(disks_of_name(root, &slave.file_name().to_string_lossy(), depth + 1)?);
        }
        return (!out.is_empty()).then_some(out);
    }
    // a partition lives inside its disk's directory
    let disk = fs::read_dir(&block).ok()?.flatten().find(|e| e.path().join(name).is_dir())?.file_name().to_string_lossy().into_owned();
    disks_of_name(root, &disk, depth + 1)
}

/// The kernel's name for a mount source such as `/dev/nvme0n1p1` or `/dev/mapper/luks-root`.
fn kernel_name(root: &Path, source: &str) -> Option<String> {
    let rest = source.strip_prefix("/dev/")?;
    let Some(mapper) = rest.strip_prefix("mapper/") else { return Some(rest.to_string()) };
    let dm = fs::read_dir(root.join("sys/block"))
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("dm-"))
        .find(|e| read_trim(&e.path().join("dm/name")).as_deref() == Some(mapper))?;
    Some(dm.file_name().to_string_lossy().into_owned())
}

/// The devices of the btrfs volume that `name` belongs to (the mount table names only one of them).
fn btrfs_members(root: &Path, name: &str) -> Vec<String> {
    let volumes = fs::read_dir(root.join("sys/fs/btrfs")).into_iter().flatten().flatten();
    let found = volumes.map(|v| v.path().join("devices")).find(|d| d.join(name).exists());
    found.and_then(|d| fs::read_dir(d).ok()).map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
}

/// Every whole disk behind a mount source; empty when that cannot be told.
fn disks_of_source(root: &Path, source: &str) -> Vec<String> {
    let Some(name) = kernel_name(root, source) else { return Vec::new() };
    let mut names = btrfs_members(root, &name);
    if names.is_empty() {
        names.push(name);
    }
    let mut out = BTreeSet::new();
    for n in &names {
        let Some(disks) = disks_of_name(root, n, 0) else { return Vec::new() };
        out.extend(disks);
    }
    out.into_iter().collect()
}

fn model_of(root: &Path, disk: &str) -> Option<String> {
    read_trim(&root.join("sys/block").join(disk).join("device/model")).filter(|m| !m.is_empty())
}

/// What a file system is known by for good: the id it was made with. A drive that comes back after a loose cable has
/// another device name, and maybe another folder.
pub fn fs_id(root: &Path, source: &str) -> Option<String> {
    let name = kernel_name(root, source)?;
    let entries = |dir: &str| fs::read_dir(root.join(dir)).into_iter().flatten().flatten();
    let btrfs = entries("sys/fs/btrfs").find(|v| v.path().join("devices").join(&name).exists());
    let found = btrfs.or_else(|| entries("dev/disk/by-uuid").find(|l| fs::read_link(l.path()).is_ok_and(|t| t.file_name().is_some_and(|f| f == name.as_str()))))?;
    Some(found.file_name().to_string_lossy().into_owned())
}

/// What a whole disk calls itself for good (its maker's number for it), whatever the kernel calls it today.
pub fn disk_id(root: &Path, disk: &str) -> Option<String> {
    let dir = root.join("sys/block").join(disk);
    ["wwid", "device/wwid"].iter().find_map(|f| read_trim(&dir.join(f)).filter(|t| !t.is_empty()))
}

/// All that tells this disk from another one of its kind: what it calls itself, and the serial number of the disk or of
/// the USB stick it is. Some sticks of one batch have the same file system id. Empty when it says nothing.
pub fn disk_serial(root: &Path, disk: &str) -> String {
    let Ok(dir) = fs::canonicalize(root.join("sys/block").join(disk)) else { return String::new() };
    let serial = |d: &Path| read_trim(&d.join("serial")).filter(|t| !t.is_empty());
    let own = serial(&dir.join("device")).or_else(|| {
        // The first USB device above it is the stick. What is above that is the hub, which has a number too.
        dir.ancestors().find(|d| d.join("idVendor").exists()).and_then(serial)
    });
    [disk_id(root, disk), own].into_iter().flatten().collect::<Vec<_>>().join(":")
}

/// Temperature of the chip attached to the same device as the disk (nvme composite, drivetemp).
fn disk_temp(root: &Path, disk: &str) -> Option<f32> {
    temp_c(&disk_chip(root, disk)?, 1)
}

fn disk_chip(root: &Path, disk: &str) -> Option<Hwmon> {
    let dev = fs::canonicalize(root.join("sys/block").join(disk).join("device")).ok()?;
    hwmons(root).into_iter().find(|h| fs::canonicalize(h.dir.join("device")).is_ok_and(|d| d == dev))
}

/// The heat the drive itself calls its most, and the one it calls critical.
pub fn disk_limit(root: &Path, disk: &str) -> Option<crate::heat::Limit> {
    let h = disk_chip(root, disk)?;
    crate::heat::Limit::new(crate::alerts::Kind::DriveHot, limit_c(&h, 1, "max"), limit_c(&h, 1, "crit"))
}

/// Real filesystems, one row per source device (the shortest mount point that
/// can be measured wins, so a btrfs volume with many subvolumes shows once).
/// `statvfs` maps a mount point to its space; a device none of
/// whose mounts it can measure is left out.
pub fn mounted_drives(root: &Path, statvfs: &dyn Fn(&Path) -> Option<Space>) -> Vec<Drive> {
    let mut by_device: HashMap<String, Vec<MountLine>> = HashMap::new();
    for m in mounts(root).into_iter().filter(|m| m.device.starts_with("/dev/") && REAL_FS.contains(&m.fs.as_str())) {
        by_device.entry(m.device.clone()).or_default().push(m);
    }
    let best = by_device.into_values().filter_map(|mut list| {
        list.sort_by(|a, b| a.mount.as_os_str().len().cmp(&b.mount.as_os_str().len()).then_with(|| a.mount.cmp(&b.mount)));
        list.into_iter().find_map(|m| statvfs(&m.mount).map(|sizes| (m, sizes)))
    });
    let mut out: Vec<Drive> = best
        .map(|(m, space)| {
            let disks = disks_of_source(root, &m.device);
            let disk = disks.first().cloned();
            Drive {
                model: disk.as_deref().and_then(|d| model_of(root, d)),
                temp_c: disk.as_deref().and_then(|d| disk_temp(root, d)),
                disk,
                disks,
                mount: m.mount,
                device: m.device,
                fs: m.fs,
                total_bytes: space.total,
                used_bytes: space.used,
                avail_bytes: space.avail,
            }
        })
        .collect();
    out.sort_by(|a, b| a.mount.cmp(&b.mount));
    out
}

fn is_physical(name: &str) -> bool {
    !NOT_DISKS.iter().any(|p| name.starts_with(p))
}

/// Devices listed in `/proc/swaps` (first column; spaces are escaped like in mounts).
fn swap_devices(root: &Path) -> Vec<String> {
    let text = fs::read_to_string(root.join("proc/swaps")).unwrap_or_default();
    text.lines().skip(1).filter_map(|l| l.split_whitespace().next()).map(unescape).collect()
}

/// Whole disks that have no mounted partition and no swap partition.
pub fn unmounted_disks(root: &Path) -> Vec<Unmounted> {
    let used: BTreeSet<String> = mounts(root)
        .iter()
        .map(|m| m.device.clone())
        .chain(swap_devices(root))
        .flat_map(|dev| disks_of_source(root, &dev))
        .collect();
    let Ok(rd) = fs::read_dir(root.join("sys/block")) else { return Vec::new() };
    let mut out: Vec<Unmounted> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| is_physical(n) && !used.contains(n))
        .map(|n| Unmounted {
            model: model_of(root, &n),
            size_bytes: super::read_u64(&root.join("sys/block").join(&n).join("size")).unwrap_or(0) * 512,
            device: n,
        })
        .collect();
    out.sort_by(|a, b| a.device.cmp(&b.device));
    out
}

/// Bytes read and written since boot, summed over whole disks.
pub fn read_io(root: &Path) -> IoCounters {
    let text = fs::read_to_string(root.join("proc/diskstats")).unwrap_or_default();
    let mut io = IoCounters::default();
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 10 || !is_physical(f[2]) || !root.join("sys/block").join(f[2]).is_dir() {
            continue;
        }
        io.read_bytes += f[5].parse::<u64>().unwrap_or(0) * 512;
        io.write_bytes += f[9].parse::<u64>().unwrap_or(0) * 512;
    }
    io
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::testutil::*;

    fn space(total: u64, used: u64, avail: u64) -> Option<Space> {
        Some(Space { total, used, avail })
    }

    fn fake_statvfs(p: &Path) -> Option<Space> {
        match p.to_str()? {
            "/" => space(2_000_000, 500_000, 1_400_000),
            "/boot" => space(1_000, 100, 900),
            _ => None,
        }
    }

    #[test]
    fn a_non_utf8_mount_point_still_serialises() {
        use std::os::unix::ffi::OsStrExt;
        let mount = PathBuf::from(std::ffi::OsStr::from_bytes(b"/mnt/usb\xff"));
        let d = Drive { mount, device: "sdb1".into(), fs: "ext4".into(), total_bytes: 10, used_bytes: 5, avail_bytes: 5, model: None, temp_c: None, disk: None, disks: vec![] };
        let v = serde_json::to_value(&d).unwrap();
        assert_eq!(v["mount"], "/mnt/usb\u{fffd}");
        // and so does the whole config with such a protected folder in it
        let c = crate::config::Config { protected_paths: vec![d.mount.clone()], ..Default::default() };
        assert_eq!(serde_json::to_value(&c).unwrap()["protected_paths"][0], "/mnt/usb\u{fffd}");
    }

    #[test]
    fn mounted_drives_one_row_per_device_with_model_and_temp() {
        let d = mounted_drives(&fixture("sysroot-desktop"), &fake_statvfs);
        let model = Some("Samsung SSD 970 PRO 2TB".to_string());
        assert_eq!(
            d,
            vec![
                Drive {
                    mount: "/".into(),
                    device: "/dev/mapper/luks-root".into(),
                    fs: "btrfs".into(),
                    total_bytes: 2_000_000,
                    used_bytes: 500_000,
                    avail_bytes: 1_400_000,
                    model: model.clone(),
                    temp_c: Some(41.85),
                    disk: Some("nvme0n1".into()),
                    disks: vec!["nvme0n1".into()],
                },
                Drive {
                    mount: "/boot".into(),
                    device: "/dev/nvme0n1p1".into(),
                    fs: "vfat".into(),
                    total_bytes: 1_000,
                    used_bytes: 100,
                    avail_bytes: 900,
                    model,
                    temp_c: Some(41.85),
                    disk: Some("nvme0n1".into()),
                    disks: vec!["nvme0n1".into()],
                },
            ]
        );
    }

    /// A 1000 GB ext4 drive that keeps 50 GB back: `df` says 53 % full with 450 GB free, not 50 % with 500 GB.
    fn reserved() -> Drive {
        let gib = 1u64 << 30;
        Drive { mount: "/".into(), device: "sda1".into(), fs: "ext4".into(), total_bytes: 1000 * gib, used_bytes: 500 * gib, avail_bytes: 450 * gib, model: None, temp_c: None, disk: None, disks: vec![] }
    }

    #[test]
    fn how_full_a_drive_is_counts_as_df_does() {
        let d = reserved();
        assert_eq!(d.usable_bytes(), 950 << 30);
        assert!((d.used_pct().unwrap() - 52.631).abs() < 0.001);
        // Nothing left for the owner is full, whatever is kept back.
        assert_eq!(Drive { used_bytes: 950 << 30, avail_bytes: 0, ..reserved() }.used_pct(), Some(100.0));
        assert_eq!(Drive { total_bytes: 0, used_bytes: 0, avail_bytes: 0, ..reserved() }.used_pct(), None);
    }

    #[test]
    fn every_place_that_speaks_of_the_free_space_says_the_same() {
        let root = fixture("sysroot-minimal");
        let mut s = crate::sample::Collector::new(root, vec![]).collect(1);
        s.drives = vec![reserved()];
        let full = |k: &crate::alerts::Metric| k.kind == crate::alerts::Kind::DiskFull;
        assert_eq!(crate::alerts::metrics(&s).into_iter().find(full).unwrap().value.round(), 53.0);
        assert!(crate::tray::menu_lines(&s).contains(&"Main drive  450 GB free".to_string()));
        assert_eq!(crate::history::values(&s)[crate::history::Metric::MainDriveUsed.index()].unwrap().round(), 53.0);
        // The same drive at 86 % by `df` (81 % of the whole): advice speaks up, with the same free space.
        let nearly = Drive { used_bytes: 817 << 30, avail_bytes: 133 << 30, ..reserved() };
        let c = crate::advice::rules::drive_full(&crate::advice::Facts { drives: Some(std::slice::from_ref(&nearly)), ..Default::default() }).expect("over 85 %");
        assert!(c.text.starts_with("Main drive is 86% full, with 133 GB free."), "{}", c.text);
        s.drives = vec![nearly];
        let snap = crate::ready::collect(&crate::ready::Known { sample: Some(&s), drive_limit_pct: None, jobs: vec![], starting: crate::ready::Starting::No }, Path::new("/nonexistent"), 1000, &crate::procs::Names::default(), &|| {});
        let m = snap.main_drive.unwrap();
        assert_eq!((m.used_pct.round(), m.free_bytes), (86.0, 133 << 30));
    }

    #[test]
    fn unmeasurable_mount_is_left_out_and_minimal_root_has_no_model() {
        let d = mounted_drives(&fixture("sysroot-desktop"), &|p| space(10, 1, 9).filter(|_| p == Path::new("/boot")));
        assert_eq!(d.len(), 1);
        let m = mounted_drives(&fixture("sysroot-minimal"), &|_| space(10, 5, 5));
        assert_eq!(m.len(), 1);
        assert_eq!((m[0].model.clone(), m[0].temp_c, m[0].fs.as_str()), (None, None, "ext4"));
    }

    #[test]
    fn first_measurable_mount_wins_for_a_device() {
        let t = tempfile::tempdir().unwrap();
        put(t.path(), "proc/mounts", "/dev/sdb1 /a btrfs rw 0 0\n/dev/sdb1 /data/long btrfs rw 0 0\n/dev/sdb1 /data btrfs rw 0 0\n");
        let d = mounted_drives(t.path(), &|p| space(7, 3, 4).filter(|_| p == Path::new("/data")));
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].mount.clone(), d[0].total_bytes), (PathBuf::from("/data"), 7));
        let d = mounted_drives(t.path(), &|p| space(7, 3, 4).filter(|_| p != Path::new("/a")));
        assert_eq!(d[0].mount, PathBuf::from("/data"));
        assert!(mounted_drives(t.path(), &|_| None).is_empty());
    }

    /// A volume over several drives (LVM or md, encrypted on top, or btrfs itself) is on all of them.
    #[test]
    fn a_volume_over_several_drives_names_every_one_and_says_nothing_when_it_cannot() {
        let t = tempfile::tempdir().unwrap();
        for p in ["sys/block/sda/sda1", "sys/block/sdb/sdb1", "sys/block/sdc", "sys/block/md0/md0p1", "sys/block/md0/slaves/sda1", "sys/block/md0/slaves/sdb1", "sys/block/dm-0/slaves/md0p1", "sys/block/dm-1/slaves/nothing", "sys/fs/btrfs/abc/devices/sdc", "sys/fs/btrfs/abc/devices/sdb1"] {
            std::fs::create_dir_all(t.path().join(p)).unwrap();
        }
        put(t.path(), "sys/block/dm-0/dm/name", "vault\n");
        put(t.path(), "sys/block/dm-1/dm/name", "broken\n");
        put(t.path(), "proc/mounts", "/dev/mapper/vault /v ext4 rw 0 0\n/dev/mapper/broken /x ext4 rw 0 0\n/dev/sdc /pool btrfs rw 0 0\n");
        let d = mounted_drives(t.path(), &|_| space(10, 5, 5));
        let by = |m: &str| d.iter().find(|d| d.mount == Path::new(m)).unwrap();
        assert_eq!((by("/v").disks.clone(), by("/v").disk.as_deref()), (vec!["sda".to_string(), "sdb".to_string()], Some("sda")));
        assert_eq!(by("/pool").disks, ["sdb", "sdc"]);
        assert_eq!((by("/x").disks.len(), by("/x").disk.clone()), (0, None), "cannot be told: no guess");
        // none of them is a drive nobody uses
        assert!(unmounted_disks(t.path()).is_empty(), "{:?}", unmounted_disks(t.path()));
    }

    #[test]
    fn swap_partition_counts_as_in_use() {
        let t = temp_copy("sysroot-desktop");
        assert!(unmounted_disks(t.path()).iter().any(|u| u.device == "sda"));
        put(t.path(), "proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/sda1 partition 1024 0 -2\n");
        assert!(!unmounted_disks(t.path()).iter().any(|u| u.device == "sda"));
        assert!(unmounted_disks(t.path()).iter().any(|u| u.device == "nvme1n1"));
    }

    #[test]
    fn mount_paths_with_spaces_are_unescaped() {
        let t = tempfile::tempdir().unwrap();
        put(t.path(), "proc/mounts", "/dev/sdb1 /run/media/me/My\\040Disk ntfs3 rw 0 0\n");
        let d = mounted_drives(t.path(), &|_| space(1, 1, 0));
        assert_eq!(d[0].mount, PathBuf::from("/run/media/me/My Disk"));
    }

    #[test]
    fn unmounted_disks_skip_zram_and_mounted_ones() {
        assert_eq!(
            unmounted_disks(&fixture("sysroot-desktop")),
            vec![
                Unmounted { device: "nvme1n1".into(), model: Some("Samsung SSD 970 1TB".into()), size_bytes: 1953525168 * 512 },
                Unmounted { device: "sda".into(), model: Some("Samsung SSD 850".into()), size_bytes: 1953525168 * 512 },
            ]
        );
        assert!(unmounted_disks(&fixture("sysroot-minimal")).is_empty());
    }

    #[test]
    fn io_counts_whole_disks_only() {
        let io = read_io(&fixture("sysroot-desktop"));
        assert_eq!(io.read_bytes, (23677301 + 10336 + 9356) * 512);
        assert_eq!(io.write_bytes, 27346252 * 512);
        assert_eq!(read_io(&fixture("sysroot-minimal")), IoCounters::default());
    }
}
