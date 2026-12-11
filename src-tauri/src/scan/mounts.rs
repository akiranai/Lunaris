//! `/proc/mounts` text to the facts the whole-drive scan needs.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mount {
    pub point: PathBuf,
    pub source: String,
    pub fstype: String,
}

/// Filesystems that are real storage (everything else is a pseudo or memory fs).
const REAL: [&str; 8] = ["btrfs", "ext4", "xfs", "f2fs", "vfat", "ntfs", "ntfs3", "exfat"];

/// `/proc/mounts` writes space, tab, newline and backslash as `\040 \011 \012 \134`.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|d| (b'0'..=b'7').contains(d)) {
            let v = (b[i + 1] - b'0') as u32 * 64 + (b[i + 2] - b'0') as u32 * 8 + (b[i + 3] - b'0') as u32;
            out.push(v as u8);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_mounts(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (src, point, fstype) = (f.next()?, f.next()?, f.next()?);
            Some(Mount { point: PathBuf::from(unescape(point)), source: unescape(src), fstype: fstype.to_string() })
        })
        .collect()
}

/// Mount points of real filesystems, each once, in file order.
pub fn known_mounts(mounts: &[Mount]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for m in mounts.iter().filter(|m| REAL.contains(&m.fstype.as_str())) {
        if !out.contains(&m.point) {
            out.push(m.point.clone());
        }
    }
    out
}

/// Every mount point strictly inside `chosen` whose source differs from the
/// chosen mount's source. Subvolumes of the same device are not pruned.
pub fn prune_list(chosen: &Path, mounts: &[Mount]) -> Vec<PathBuf> {
    // The last entry for a mount point is the one on top.
    let Some(base) = mounts.iter().rev().find(|m| m.point == chosen) else { return Vec::new() };
    let mut out: Vec<PathBuf> = Vec::new();
    for m in mounts {
        if m.point != chosen && m.point.starts_with(chosen) && m.source != base.source && !out.contains(&m.point) {
            out.push(m.point.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "\
/dev/nvme0n1p2 / btrfs rw,subvolid=256,subvol=/@ 0 0
proc /proc proc rw 0 0
sysfs /sys sysfs rw 0 0
devtmpfs /dev devtmpfs rw 0 0
tmpfs /run tmpfs rw 0 0
tmpfs /tmp tmpfs rw 0 0
/dev/nvme0n1p1 /boot vfat rw 0 0
/dev/nvme0n1p2 /home btrfs rw,subvol=/@home 0 0
/dev/nvme0n1p2 /var/log btrfs rw,subvol=/@log 0 0
/dev/sda1 /mnt/big\\040drive ext4 rw 0 0
/dev/sda1 /mnt/big\\040drive/inner ext4 rw 0 0
tmpfs /mnt/big\\040drive/scratch tmpfs rw 0 0
/dev/nvme0n1p2 / btrfs rw 0 0
";

    #[test]
    fn parses_and_unescapes() {
        let m = parse_mounts(TEXT);
        assert_eq!(m.len(), 13);
        assert_eq!(m[9], Mount { point: "/mnt/big drive".into(), source: "/dev/sda1".into(), fstype: "ext4".into() });
    }

    #[test]
    fn known_mounts_are_real_filesystems_only() {
        let k = known_mounts(&parse_mounts(TEXT));
        let want: Vec<PathBuf> = ["/", "/boot", "/home", "/var/log", "/mnt/big drive", "/mnt/big drive/inner"].iter().map(PathBuf::from).collect();
        assert_eq!(k, want);
    }

    #[test]
    fn prune_keeps_same_source_subvolumes() {
        let p = prune_list(Path::new("/"), &parse_mounts(TEXT));
        let want: Vec<PathBuf> = ["/proc", "/sys", "/dev", "/run", "/tmp", "/boot", "/mnt/big drive", "/mnt/big drive/inner", "/mnt/big drive/scratch"]
            .iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(p, want);
        assert!(!p.contains(&PathBuf::from("/home")) && !p.contains(&PathBuf::from("/var/log")));
    }

    #[test]
    fn prune_inside_a_secondary_drive() {
        let p = prune_list(Path::new("/mnt/big drive"), &parse_mounts(TEXT));
        assert_eq!(p, vec![PathBuf::from("/mnt/big drive/scratch")]);
        assert!(prune_list(Path::new("/nowhere"), &parse_mounts(TEXT)).is_empty());
    }
}
