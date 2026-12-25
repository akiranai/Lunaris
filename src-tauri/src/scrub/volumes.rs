//! The Btrfs file systems that are mounted now: what a check of their files can be started on, and whose lines are whose
//! in the log. Plain reads of `/sys` and the list of mounts, no password.

use super::book::Counts;
use crate::health::fscount::{self, MountPoint, Places};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Volume {
    /// Salted hash of the file system's id: what is kept and shown instead of it.
    pub key: String,
    pub uuid: String,
    /// The kernel's names of the devices it is on ("dm-0", "sda2"), and their numbers in the file system.
    pub devices: Vec<String>,
    pub ids: Vec<u64>,
    /// The real drives under them.
    pub disks: Vec<String>,
    pub mounts: Vec<MountPoint>,
    /// Its error counters, all its drives together.
    pub counts: Counts,
    /// It holds the system or the owner's home folder.
    pub main: bool,
}

fn has(options: &str, what: &str) -> bool {
    options.split(',').any(|o| o == what)
}

impl Volume {
    pub fn total(&self) -> u64 {
        self.counts.iter().fold(0, |a, n| a.saturating_add(*n))
    }

    /// Where a check is started: the shortest place it can be written to, because a check of a place that is read-only
    /// is refused by the system.
    pub fn start_at(&self) -> Option<&str> {
        self.mounts.iter().filter(|m| !has(&m.options, "ro")).map(|m| m.at.as_str()).min_by_key(|m| (m.len(), *m))
    }

    /// What it is called on the page: the shortest place it is mounted at.
    pub fn place(&self) -> &str {
        self.mounts.iter().map(|m| m.at.as_str()).min_by_key(|m| (m.len(), *m)).unwrap_or("")
    }

    /// Whether the mount with this number, at `at`, is this file system as the system has it at this moment.
    pub fn is_mount(&self, p: &Places, mount: u64, at: &str) -> bool {
        let list = std::fs::read(&p.mountinfo).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let line = list.lines().find(|l| l.split_whitespace().next() == Some(mount.to_string().as_str())).unwrap_or_default();
        let devices = fscount::names(&p.btrfs.join(&self.uuid).join("devices"));
        fscount::mounts_of(p, &devices, "btrfs", line).iter().any(|m| m.at == at)
    }

    /// Where the part with this number is mounted as a whole.
    pub fn part_at(&self, number: u64) -> Option<String> {
        let id = format!("subvolid={number}");
        self.mounts.iter().filter(|m| has(&m.options, &id) && has(&m.options, &format!("subvol={}", m.root))).map(|m| &m.at).min_by_key(|m| (m.len(), (*m).clone())).cloned()
    }
}

/// Opens a folder, and gives the number of the mount it is in. As long as it is open, that mount cannot be unmounted.
pub fn hold(at: &Path) -> std::io::Result<(std::fs::File, u64)> {
    use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
    // O_PATH needs no right to look into the folder.
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH | libc::O_DIRECTORY).open(at)?;
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", f.as_raw_fd()))?;
    let mount = info.lines().find_map(|l| l.strip_prefix("mnt_id:")?.trim().parse().ok()).ok_or(std::io::ErrorKind::Unsupported)?;
    Ok((f, mount))
}

/// Every mounted Btrfs file system, by its place.
pub fn list(p: &Places, salt: &str, home: &Path) -> Vec<Volume> {
    let ids = fscount::names(&p.btrfs);
    if ids.is_empty() {
        return Vec::new();
    }
    let mountinfo = std::fs::read(&p.mountinfo).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let home = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    // The mount the home folder is in, of whatever file system.
    let points = mountinfo.lines().filter_map(|l| l.split_whitespace().nth(4)).map(crate::diagnose::facts::unescape_mount);
    let homes = points.filter(|m| home.starts_with(m)).max_by_key(String::len).unwrap_or_default();
    let mut out: Vec<Volume> = ids
        .into_iter()
        .filter_map(|uuid| {
            let dir = p.btrfs.join(&uuid);
            let devices = fscount::names(&dir.join("devices"));
            let mounts = fscount::mounts_of(p, &devices, "btrfs", &mountinfo);
            if mounts.is_empty() {
                return None;
            }
            let ids: Vec<u64> = fscount::names(&dir.join("devinfo")).iter().filter_map(|n| n.parse().ok()).collect();
            let counted = |id: &u64| std::fs::read_to_string(dir.join("devinfo").join(id.to_string()).join("error_stats")).ok().and_then(|t| fscount::btrfs_stats(&t));
            let counts = ids.iter().filter_map(counted).fold([0; 3], fscount::add);
            let main = mounts.iter().any(|m| m.at == "/" || m.at == homes);
            Some(Volume { key: fscount::volume_key(&uuid, salt), disks: fscount::disks_of(p, &devices), uuid, devices, ids, mounts, counts, main })
        })
        .collect();
    out.sort_by(|a, b| b.main.cmp(&a.main).then_with(|| a.place().cmp(b.place())));
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const UUID: &str = "0f0e0d0c-1111-2222-3333-444455556666";
    pub const SALT: &str = "aabb";

    pub fn put(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    pub fn stats(corrupt: u64) -> String {
        format!("write_errs 0\nread_errs 0\nflush_errs 0\ncorruption_errs {corrupt}\ngeneration_errs 0\n")
    }

    /// A made-up PC: one encrypted Btrfs drive with the system and the home folder.
    pub fn tree(d: &Path) -> Places {
        put(d, "block/nvme0n1/nvme0n1p2/partition", "2\n");
        put(d, "block/dm-0/dm/name", "example-root\n");
        put(d, "block/dm-0/slaves/nvme0n1p2/x", "");
        put(d, "btrfs/features/skinny_metadata", "1\n");
        put(d, &format!("btrfs/{UUID}/devices/dm-0/x"), "");
        put(d, &format!("btrfs/{UUID}/devinfo/1/error_stats"), &stats(168));
        put(
            d,
            "mountinfo",
            "36 1 0:30 /@ / rw,noatime shared:1 - btrfs /dev/mapper/example-root rw,ssd,subvolid=999,subvol=/@\n\
             40 36 0:30 /@home /home rw - btrfs /dev/mapper/example-root rw,ssd,subvolid=256,subvol=/@home\n\
             41 36 0:30 /@home/maren/shared /srv/shared rw - btrfs /dev/mapper/example-root rw,subvolid=256,subvol=/@home\n\
             42 36 0:44 / /tmp rw - tmpfs tmpfs rw\n",
        );
        Places { btrfs: d.join("btrfs"), ext4: d.join("ext4"), block: d.join("block"), by_uuid: d.join("by-uuid"), mountinfo: d.join("mountinfo") }
    }

    #[test]
    fn a_file_system_is_listed_once_with_its_drives_its_places_and_its_counter() {
        let d = tempfile::tempdir().unwrap();
        let p = tree(d.path());
        let v = list(&p, SALT, Path::new("/home/maren"));
        assert_eq!(v.len(), 1);
        let f = &v[0];
        assert_eq!((f.place(), f.start_at(), f.total(), f.main), ("/", Some("/"), 168, true));
        assert_eq!((f.devices.clone(), f.ids.clone(), f.disks.clone()), (vec!["dm-0".to_string()], vec![1], vec!["nvme0n1".to_string()]));
        assert_eq!(f.part_at(256).as_deref(), Some("/home"), "the whole part, not a folder of it that shows elsewhere too");
        assert_eq!(f.part_at(900), None);
        assert!(f.key.len() == 10 && !f.key.contains("0f0e"));
        // No Btrfs: nothing.
        let none = Places { btrfs: d.path().join("nowhere"), ..p };
        assert!(list(&none, SALT, Path::new("/home/maren")).is_empty());
    }

    #[test]
    fn a_place_that_cannot_be_written_to_is_not_where_a_check_starts() {
        let d = tempfile::tempdir().unwrap();
        let p = tree(d.path());
        put(d.path(), "mountinfo", "36 1 0:30 /@ /sysroot ro - btrfs /dev/mapper/example-root rw,subvolid=999,subvol=/@\n40 36 0:30 /@home /var/home rw - btrfs /dev/dm-0 rw,subvolid=256,subvol=/@home\n");
        let f = list(&p, SALT, Path::new("/var/home/maren")).remove(0);
        assert_eq!((f.place(), f.start_at(), f.main), ("/sysroot", Some("/var/home"), true));
        put(d.path(), "mountinfo", "36 1 0:30 /@ /mnt/old rw - btrfs /dev/mapper/example-root ro,subvolid=999,subvol=/@\n50 1 8:1 / / rw - ext4 /dev/sda1 rw\n");
        let f = list(&p, SALT, Path::new("/home/maren")).remove(0);
        assert_eq!((f.start_at(), f.main), (None, false), "neither the system nor the home folder is on it");
    }
}
