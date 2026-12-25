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

/// Kinds that hold no files of the owner's.
const MADE_UP: [&str; 24] = [
    "proc", "sysfs", "devtmpfs", "devpts", "securityfs", "cgroup", "cgroup2", "pstore", "efivarfs", "bpf", "configfs", "debugfs", "tracefs", "mqueue", "hugetlbfs", "fusectl", "binfmt_misc",
    "rpc_pipefs", "nsfs", "selinuxfs", "nfsd", "fuse.portal", "fuse.gvfsd-fuse", "fuse.lxcfs",
];
/// Kinds that may wait for another computer (or, `autofs`, for a drive that is not there yet).
const FAR: [&str; 18] = ["nfs", "nfs4", "cifs", "smb3", "smbfs", "ncpfs", "afs", "coda", "ceph", "9p", "virtiofs", "lustre", "beegfs", "orangefs", "ocfs2", "gfs2", "vboxsf", "autofs"];

/// `/proc/mounts` writes space, tab, newline and backslash as `\040 \011 \012 \134`.
pub(super) fn unescape(s: &str) -> String {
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

/// Kinds that keep no owner for a file: all files get the one that the drive was mounted with.
const NO_OWNERS: [&str; 7] = ["vfat", "msdos", "exfat", "ntfs", "ntfs3", "fuseblk", "hfs"];

/// The mount points of drives that keep no owners. `text` is `/proc/mounts`; the last line for a place is on top.
pub fn without_owners(text: &str) -> Vec<PathBuf> {
    let mounts = parse_mounts(text);
    let on_top = |i: usize, m: &Mount| !mounts[i + 1..].iter().any(|later| later.point == m.point);
    mounts.iter().enumerate().filter(|(i, m)| NO_OWNERS.contains(&m.fstype.as_str()) && on_top(*i, m)).map(|(_, m)| m.point.clone()).collect()
}

/// Where a drive's trash may be: the mounts to look at, and the ones not to touch. `text` is `/proc/mounts`.
/// Every kind counts that is not known to be made up by the system, so a kind Lunaris has never heard of is looked at.
pub fn trash_tops(text: &str) -> (Vec<PathBuf>, Vec<PathBuf>) {
    // For each mount point: not at all (None), far away (true), or to look at (false). The last one is on top.
    let mut at: Vec<(PathBuf, Option<bool>)> = Vec::new();
    for (m, line) in parse_mounts(text).into_iter().zip(text.lines().filter(|l| l.split_whitespace().count() > 2)) {
        let kind = m.fstype.as_str();
        let read_only = line.split_whitespace().nth(3).is_some_and(|o| o.split(',').any(|w| w == "ro"));
        let of_system = kind == "autofs" && ["/proc", "/sys", "/dev"].iter().any(|d| m.point.starts_with(d));
        let far = FAR.contains(&kind) || (kind.starts_with("fuse") && kind != "fuseblk") || m.point.to_string_lossy().contains('\u{FFFD}');
        let what = if MADE_UP.contains(&kind) || of_system || (far && read_only) { None } else { Some(far) };
        match at.iter_mut().find(|(p, _)| *p == m.point) {
            Some(old) => old.1 = what,
            None => at.push((m.point, what)),
        }
    }
    // What lies behind a drive that may not answer is as far away.
    let behind: Vec<PathBuf> = at.iter().filter(|(p, what)| *what == Some(true) && p != Path::new("/")).map(|(p, _)| p.clone()).collect();
    let (far, look): (Vec<_>, Vec<_>) = at.into_iter().filter(|(_, what)| what.is_some()).partition(|(p, what)| *what == Some(true) || behind.iter().any(|b| p.starts_with(b)));
    let points = |v: Vec<(PathBuf, Option<bool>)>| v.into_iter().map(|(p, _)| p).collect();
    (points(look), points(far))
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
    fn a_trash_is_looked_for_on_every_mount_but_the_made_up_and_the_far_away_ones() {
        let t = "\
/dev/a / btrfs rw 0 0
proc /proc proc rw 0 0
systemd-1 /proc/sys/fs/binfmt_misc autofs rw 0 0
cgroup2 /sys/fs/cgroup cgroup2 rw 0 0
devtmpfs /dev devtmpfs rw 0 0
gvfsd-fuse /run/user/1000/gvfs fuse.gvfsd-fuse rw 0 0
portal /run/user/1000/doc fuse.portal rw 0 0
/dev/b /mnt/win fuseblk rw 0 0
/dev/c /mnt/ext3 ext3 rw 0 0
/dev/d /mnt/bc bcachefs rw 0 0
tank /tank zfs rw 0 0
newfs /mnt/new some-new-fs rw 0 0
nas:/x /mnt/nas\\040box nfs4 rw 0 0
/dev/e /mnt/nas\\040box/usb ext4 rw 0 0
//srv/y /mnt/smb cifs rw 0 0
srv:/z /mnt/ssh fuse.sshfs rw 0 0
srv:/r /mnt/read-only nfs ro 0 0
Tool.AppImage /tmp/.mount_Tool fuse.Tool.AppImage ro,nosuid 0 0
systemd-1 /mnt/lazy autofs rw 0 0
systemd-1 /mnt/woken autofs rw 0 0
/dev/f /mnt/woken ext4 rw 0 0
";
        let (look, far) = trash_tops(t);
        let v = |l: &[&str]| l.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(look, v(&["/", "/mnt/win", "/mnt/ext3", "/mnt/bc", "/tank", "/mnt/new", "/mnt/woken"]));
        // The stick is reached through the network drive, so looking at it could wait for ever too.
        assert_eq!(far, v(&["/mnt/nas box", "/mnt/nas box/usb", "/mnt/smb", "/mnt/ssh", "/mnt/lazy"]));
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

    #[test]
    fn drives_that_keep_no_owners_are_known_by_their_kind() {
        let text = "/dev/a / btrfs rw 0 0\n/dev/b /run/media/maren/STICK exfat rw,uid=1000,gid=1000,fmask=0022,dmask=0022 0 0\n/dev/c /mnt/my\\040win fuseblk rw,user_id=0,group_id=0,default_permissions,allow_other 0 0\n/dev/d /mnt/x vfat rw 0 0\n/dev/e /mnt/x ext4 rw 0 0\n";
        assert_eq!(without_owners(text), ["/run/media/maren/STICK", "/mnt/my win"].map(PathBuf::from));
    }
}
