//! Drives: mounted filesystems, whole disks nobody has mounted, and I/O totals.

use super::hwmon::{hwmons, temp_c};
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
    pub model: Option<String>,
    pub temp_c: Option<f32>,
    /// The whole disk this mount lives on ("nvme0n1"), also behind an encrypted or mapped device: the key that
    /// ties it to the drive-health list.
    pub disk: Option<String>,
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

/// Name of the whole disk under a block device or partition name. Mapper
/// devices (encryption, LVM) are followed through `slaves` to their first member.
fn disk_of_name(root: &Path, name: &str, depth: u8) -> Option<String> {
    let block = root.join("sys/block");
    if block.join(name).is_dir() {
        if name.starts_with("dm-") || name.starts_with("md") {
            if depth >= 4 {
                return None;
            }
            let first = fs::read_dir(block.join(name).join("slaves")).ok()?.flatten().map(|e| e.file_name()).min()?;
            return disk_of_name(root, &first.to_string_lossy(), depth + 1);
        }
        return Some(name.to_string());
    }
    // a partition lives inside its disk's directory
    fs::read_dir(&block).ok()?.flatten().find(|e| e.path().join(name).is_dir()).map(|e| e.file_name().to_string_lossy().into_owned())
}

/// Whole disk behind a mount source such as `/dev/nvme0n1p1` or `/dev/mapper/luks-root`.
fn disk_of_source(root: &Path, source: &str) -> Option<String> {
    let rest = source.strip_prefix("/dev/")?;
    if let Some(mapper) = rest.strip_prefix("mapper/") {
        let dm = fs::read_dir(root.join("sys/block"))
            .ok()?
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("dm-"))
            .find(|e| read_trim(&e.path().join("dm/name")).as_deref() == Some(mapper))?;
        return disk_of_name(root, &dm.file_name().to_string_lossy(), 0);
    }
    disk_of_name(root, rest, 0)
}

fn model_of(root: &Path, disk: &str) -> Option<String> {
    read_trim(&root.join("sys/block").join(disk).join("device/model")).filter(|m| !m.is_empty())
}

/// Temperature of the chip attached to the same device as the disk (nvme composite, drivetemp).
fn disk_temp(root: &Path, disk: &str) -> Option<f32> {
    let dev = fs::canonicalize(root.join("sys/block").join(disk).join("device")).ok()?;
    hwmons(root)
        .into_iter()
        .find(|h| fs::canonicalize(h.dir.join("device")).is_ok_and(|d| d == dev))
        .and_then(|h| temp_c(&h, 1))
}

/// Real filesystems, one row per source device (the shortest mount point that
/// can be measured wins, so a btrfs volume with many subvolumes shows once).
/// `statvfs` maps a mount point to `(total_bytes, used_bytes)`; a device none of
/// whose mounts it can measure is left out.
pub fn mounted_drives(root: &Path, statvfs: &dyn Fn(&Path) -> Option<(u64, u64)>) -> Vec<Drive> {
    let mut by_device: HashMap<String, Vec<MountLine>> = HashMap::new();
    for m in mounts(root).into_iter().filter(|m| m.device.starts_with("/dev/") && REAL_FS.contains(&m.fs.as_str())) {
        by_device.entry(m.device.clone()).or_default().push(m);
    }
    let best = by_device.into_values().filter_map(|mut list| {
        list.sort_by(|a, b| a.mount.as_os_str().len().cmp(&b.mount.as_os_str().len()).then_with(|| a.mount.cmp(&b.mount)));
        list.into_iter().find_map(|m| statvfs(&m.mount).map(|sizes| (m, sizes)))
    });
    let mut out: Vec<Drive> = best
        .map(|(m, (total_bytes, used_bytes))| {
            let disk = disk_of_source(root, &m.device);
            Drive {
                model: disk.as_deref().and_then(|d| model_of(root, d)),
                temp_c: disk.as_deref().and_then(|d| disk_temp(root, d)),
                disk,
                mount: m.mount,
                device: m.device,
                fs: m.fs,
                total_bytes,
                used_bytes,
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
        .filter_map(|dev| disk_of_source(root, &dev))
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

    fn fake_statvfs(p: &Path) -> Option<(u64, u64)> {
        match p.to_str()? {
            "/" => Some((2_000_000, 500_000)),
            "/boot" => Some((1_000, 100)),
            _ => None,
        }
    }

    #[test]
    fn a_non_utf8_mount_point_still_serialises() {
        use std::os::unix::ffi::OsStrExt;
        let mount = PathBuf::from(std::ffi::OsStr::from_bytes(b"/mnt/usb\xff"));
        let d = Drive { mount, device: "sdb1".into(), fs: "ext4".into(), total_bytes: 10, used_bytes: 5, model: None, temp_c: None, disk: None };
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
                    model: model.clone(),
                    temp_c: Some(41.85),
                    disk: Some("nvme0n1".into()),
                },
                Drive {
                    mount: "/boot".into(),
                    device: "/dev/nvme0n1p1".into(),
                    fs: "vfat".into(),
                    total_bytes: 1_000,
                    used_bytes: 100,
                    model,
                    temp_c: Some(41.85),
                    disk: Some("nvme0n1".into()),
                },
            ]
        );
    }

    #[test]
    fn unmeasurable_mount_is_left_out_and_minimal_root_has_no_model() {
        let d = mounted_drives(&fixture("sysroot-desktop"), &|p| (p == Path::new("/boot")).then_some((10, 1)));
        assert_eq!(d.len(), 1);
        let m = mounted_drives(&fixture("sysroot-minimal"), &|_| Some((10, 5)));
        assert_eq!(m.len(), 1);
        assert_eq!((m[0].model.clone(), m[0].temp_c, m[0].fs.as_str()), (None, None, "ext4"));
    }

    #[test]
    fn first_measurable_mount_wins_for_a_device() {
        let t = tempfile::tempdir().unwrap();
        put(t.path(), "proc/mounts", "/dev/sdb1 /a btrfs rw 0 0\n/dev/sdb1 /data/long btrfs rw 0 0\n/dev/sdb1 /data btrfs rw 0 0\n");
        let d = mounted_drives(t.path(), &|p| (p == Path::new("/data")).then_some((7, 3)));
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].mount.clone(), d[0].total_bytes), (PathBuf::from("/data"), 7));
        let d = mounted_drives(t.path(), &|p| (p != Path::new("/a")).then_some((7, 3)));
        assert_eq!(d[0].mount, PathBuf::from("/data"));
        assert!(mounted_drives(t.path(), &|_| None).is_empty());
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
        let d = mounted_drives(t.path(), &|_| Some((1, 1)));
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
