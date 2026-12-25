//! Does the drive a file is on note when the file is opened? A drive mounted `noatime` does not, and then the "last
//! opened" date is only the day the file was put there. Read from `/proc/self/mountinfo`, by path: the device number of
//! a btrfs file does not say which mount it is reached through.

use super::mounts::unescape;
use std::path::{Path, PathBuf};

struct Mounted {
    id: u32,
    /// The mount this one sits on.
    parent: u32,
    point: PathBuf,
    notes: bool,
}

/// Empty (nothing could be read) means "not noted" everywhere.
#[derive(Default)]
pub struct OpenTimes {
    mounts: Vec<Mounted>,
    /// A folder and where it really is, when a link leads to it (the home folder on some systems).
    linked: Option<(PathBuf, PathBuf)>,
}

impl OpenTimes {
    pub fn parse(mountinfo: &str) -> OpenTimes {
        let one = |line: &str| {
            let (left, right) = line.split_once(" - ")?;
            let f: Vec<&str> = left.split_whitespace().collect();
            let has = |list: &str, word: &str| list.split(',').any(|o| o == word);
            let (mine, drive) = (*f.get(5)?, right.split_whitespace().nth(2).unwrap_or(""));
            // Nothing is written to a read-only drive, so no opening time either.
            let notes = ![mine, drive].iter().any(|l| has(l, "noatime") || has(l, "ro"));
            Some(Mounted { id: f[0].parse().ok()?, parent: f[1].parse().ok()?, point: PathBuf::from(unescape(f[4])), notes })
        };
        OpenTimes { mounts: mountinfo.lines().filter_map(one).collect(), linked: None }
    }

    /// As the computer is right now, for files below `folder`.
    pub fn here(folder: &Path) -> OpenTimes {
        let text = std::fs::read("/proc/self/mountinfo").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let linked = std::fs::canonicalize(folder).ok().filter(|real| real != folder).map(|real| (folder.to_path_buf(), real));
        OpenTimes { linked, ..OpenTimes::parse(&text) }
    }

    /// True when opening `path` leaves a date behind. Give a full, plain path with no link in it below `folder`.
    pub fn noted(&self, path: &Path) -> bool {
        let real = self.linked.as_ref().and_then(|(link, real)| path.strip_prefix(link).ok().map(|rest| real.join(rest)));
        let path = real.as_deref().unwrap_or(path);
        let is_root = |m: &&Mounted| m.point == Path::new("/") && (m.parent == m.id || !self.mounts.iter().any(|o| o.id == m.parent));
        let Some(mut at) = self.mounts.iter().find(is_root).filter(|_| path.is_absolute()) else { return false };
        // From the top down, the way the system finds a file: the next mount is the first one met on the way.
        for _ in 0..self.mounts.len() {
            let on_the_way = |m: &&Mounted| m.parent == at.id && m.id != at.id && path.starts_with(&m.point);
            match self.mounts.iter().filter(on_the_way).min_by_key(|m| m.point.components().count()) {
                Some(next) => at = next,
                None => break,
            }
        }
        at.notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "\
41 44 0:9 / /dev rw,nosuid shared:2 - devtmpfs devtmpfs rw,size=4096k
44 1 0:37 /@ / rw,noatime shared:1 - btrfs /dev/mapper/root rw,compress=zstd:1,subvol=/@
52 44 0:26 / /proc rw,nosuid,relatime shared:11 - proc proc rw
60 44 0:37 /@home /home rw,noatime shared:30 - btrfs /dev/mapper/root rw,subvol=/@home
61 44 259:1 / /boot rw,relatime shared:31 - vfat /dev/nvme0n1p1 rw
70 60 8:1 / /home/maren/My\\040Films rw,relatime shared:40 - ext4 /dev/sda1 rw
71 70 0:37 /@keep /home/maren/My\\040Films/keep rw,noatime - btrfs /dev/mapper/root rw,subvol=/@keep
80 44 8:2 / /data rw - ext4 /dev/sdb1 rw
81 44 8:3 / /old ro,relatime - ext4 /dev/sdc1 ro
82 44 8:4 / /lazy rw,relatime - xfs /dev/sdd1 rw,noatime
broken line
";

    #[test]
    fn a_path_takes_the_answer_of_the_mount_it_is_really_on() {
        let t = OpenTimes::parse(TEXT);
        for p in ["/home/maren/My Films/a.mkv", "/home/maren/My Films/keeper/a", "/boot/x", "/data/deep/down/x"] {
            assert!(t.noted(Path::new(p)), "{p}");
        }
        for p in ["/etc/x", "/home/maren/a", "/home/maren/My Films2/a", "/home/maren/My Films/keep/a", "/homes/x", "/old/x", "/lazy/x", "relative/x"] {
            assert!(!t.noted(Path::new(p)), "{p}");
        }
    }

    #[test]
    fn the_mount_on_top_counts_and_one_hidden_under_it_does_not() {
        // A second drive over the same folder, listed first.
        let t = OpenTimes::parse("3 2 8:2 / /m rw,noatime - ext4 /dev/b rw\n1 0 8:0 / / rw,relatime - ext4 /dev/r rw\n2 1 8:1 / /m rw,relatime - ext4 /dev/a rw\n");
        assert!(t.noted(Path::new("/x")) && !t.noted(Path::new("/m/x")));
        // /m/in was mounted before something else was put over /m, so it cannot be reached any more.
        let t = OpenTimes::parse("1 0 8:0 / / rw,noatime - ext4 /dev/r rw\n2 1 8:1 / /m/in rw,relatime - ext4 /dev/a rw\n3 1 8:2 / /m rw,noatime - ext4 /dev/b rw\n");
        assert!(!t.noted(Path::new("/m/in/x")));
    }

    #[test]
    fn nothing_to_go_by_means_not_noted() {
        assert!(!OpenTimes::default().noted(Path::new("/home/maren/x")));
        assert!(!OpenTimes::parse("garbage\n\n").noted(Path::new("/x")));
        // A list that goes round in a circle ends too.
        assert!(!OpenTimes::parse("1 1 8:0 / / rw,noatime - ext4 /dev/r rw\n2 3 8:0 / / rw - ext4 /dev/r rw\n3 2 8:0 / / rw - ext4 /dev/r rw\n").noted(Path::new("/x")));
    }

    #[test]
    fn a_home_folder_reached_through_a_link_is_looked_up_where_it_really_is() {
        let mut t = OpenTimes::parse("1 0 8:0 / / rw,noatime - ext4 /dev/r rw\n2 1 8:1 / /var/home rw,relatime - ext4 /dev/a rw\n");
        assert!(!t.noted(Path::new("/home/maren/a")));
        t.linked = Some(("/home/maren".into(), "/var/home/maren".into()));
        assert!(t.noted(Path::new("/home/maren/a")) && !t.noted(Path::new("/home/other/a")));
    }

    #[test]
    fn this_computers_own_list_can_be_read() {
        let d = tempfile::tempdir().unwrap();
        let text = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
        assert!(!OpenTimes::parse(&text).mounts.is_empty());
        // Whatever it says, asking for a folder and asking for a file in it agree.
        let t = OpenTimes::here(d.path());
        assert_eq!(t.noted(d.path()), t.noted(&d.path().join("a/b")));
    }
}
