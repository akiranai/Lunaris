//! Where the trash folders are. What is in one is on its way out: it is never listed as a file to remove,
//! and a copy in the trash never counts as "another copy" of a real file.

use super::mounts::parse_mounts;
use std::path::{Path, PathBuf};

/// The trash folders of this computer: the owner's own, and the ones at the top of each drive.
#[derive(Clone, Debug, Default)]
pub struct Trashes {
    own: Vec<PathBuf>,
    /// A drive may hold a shared `.Trash` at its top.
    tops: Vec<PathBuf>,
}

impl Trashes {
    /// `data_home` is `XDG_DATA_HOME` when it is set. The usual place counts even then: an older trash may be there.
    pub fn new(home: &Path, data_home: Option<&Path>, mounts: &[PathBuf]) -> Trashes {
        let mut own = vec![home.join(".local/share/Trash")];
        own.extend(data_home.filter(|d| d.is_absolute()).map(|d| d.join("Trash")).filter(|d| !own.contains(d)));
        Trashes { own, tops: mounts.to_vec() }
    }

    /// As the computer is right now, with the drives named in `mounts`.
    pub fn with_mounts(home: &Path, mounts: &[PathBuf]) -> Trashes {
        Trashes::spelled(home, std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).as_deref(), mounts)
    }

    /// As `new`, with every spelling of the same folder that a link makes possible.
    fn spelled(home: &Path, data_home: Option<&Path>, mounts: &[PathBuf]) -> Trashes {
        let mut t = Trashes::new(home, data_home, mounts);
        // A folder on the way may be a link (the home folder itself, for one): both spellings count. The drives
        // are left as the system names them: looking at one that no longer answers could wait for ever.
        let in_real_folder = |p: &PathBuf| std::fs::canonicalize(p.parent()?).ok().map(|d| d.join("Trash"));
        t.own.extend(t.own.iter().flat_map(|p| [std::fs::canonicalize(p).ok(), in_real_folder(p)]).flatten().collect::<Vec<_>>());
        if let Some(real_home) = std::fs::canonicalize(home).ok().filter(|r| r != home) {
            t.own.extend(t.own.iter().filter_map(|p| p.strip_prefix(&real_home).ok()).map(|rest| home.join(rest)).collect::<Vec<_>>());
            t.tops.extend(mounts.iter().filter_map(|m| m.strip_prefix(&real_home).ok()).map(|rest| home.join(rest)));
        }
        t
    }

    /// As the computer is right now.
    pub fn here(home: &Path) -> Trashes {
        let text = std::fs::read("/proc/mounts").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        Trashes::with_mounts(home, &parse_mounts(&text).into_iter().map(|m| m.point).collect::<Vec<_>>())
    }

    /// The owner's own trash folders (not the ones on other drives).
    pub fn own(&self) -> &[PathBuf] {
        &self.own
    }
}

fn is_number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// `.Trash-<user number>` or `.Trash/<user number>` somewhere on the way: the trash of a drive, wherever it is (or
/// was) mounted.
fn has_drive_trash(path: &Path) -> bool {
    let names: Vec<&str> = path.components().map(|c| c.as_os_str().to_str().unwrap_or("")).collect();
    names.iter().any(|n| n.strip_prefix(".Trash-").is_some_and(is_number)) || names.windows(2).any(|w| w[0] == ".Trash" && is_number(w[1]))
}

/// True for a trash folder and for everything in it. Looks at the text of the path only: pass a full, plain path.
pub fn is_in_trash(path: &Path, trashes: &Trashes) -> bool {
    trashes.own.iter().any(|t| path.starts_with(t))
        || has_drive_trash(path)
        || trashes.tops.iter().any(|top| path.strip_prefix(top).is_ok_and(|rest| rest.starts_with(".Trash")))
}

/// True for a folder that has the owner's trash somewhere inside it.
pub fn holds_trash(path: &Path, trashes: &Trashes) -> bool {
    trashes.own.iter().any(|t| t != path && t.starts_with(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t() -> Trashes {
        Trashes::new(Path::new("/h/u"), Some(Path::new("/data/u")), &["/".into(), "/h".into(), "/mnt/big drive".into()])
    }

    #[test]
    fn the_trash_and_all_that_is_in_it() {
        for p in ["/h/u/.local/share/Trash", "/h/u/.local/share/Trash/files/a/b", "/h/u/.local/share/Trash/info/a.trashinfo", "/data/u/Trash/files/x"] {
            assert!(is_in_trash(Path::new(p), &t()), "{p}");
        }
        for p in ["/h/u/.local/share", "/h/u/.local/share/Trash2/x", "/h/u/Trash/x", "/data/u/x", "/h/u/Documents/Trash/files/x"] {
            assert!(!is_in_trash(Path::new(p), &t()), "{p}");
        }
    }

    #[test]
    fn the_trash_of_a_drive_wherever_it_is_mounted() {
        for p in ["/.Trash-1000/files/a", "/h/.Trash/1000/files/a", "/mnt/big drive/.Trash-1001", "/mnt/big drive/.Trash-0/files/x", "/h/.Trash", "/mnt/big drive/Games/.Trash-1000/x", "/mnt/other/.Trash-1000/a", "/h/u/usb/.Trash/1000", "/h/u/usb/.Trash/1000/files/a"] {
            assert!(is_in_trash(Path::new(p), &t()), "{p}");
        }
        for p in ["/mnt/big drive/.Trash-x/a", "/mnt/big drive/.Trash-/a", "/mnt/big drive/.Trashes/a", "/mnt/big drive", "/h/u/Notes/.Trash/a", "/h/u/Notes/.Trash", "/h/u/Trash/1000/a"] {
            assert!(!is_in_trash(Path::new(p), &t()), "{p}");
        }
    }

    #[test]
    fn a_data_folder_that_is_missing_or_not_a_full_path_leaves_the_usual_place() {
        for d in [None, Some(Path::new("relative")), Some(Path::new("/h/u/.local/share"))] {
            assert_eq!(Trashes::new(Path::new("/h/u"), d, &[]).own(), [PathBuf::from("/h/u/.local/share/Trash")]);
        }
    }

    #[test]
    fn a_home_reached_through_a_link_counts_in_both_spellings() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("real/u/.local/share/Trash")).unwrap();
        std::os::unix::fs::symlink(root.join("real"), root.join("homes")).unwrap();
        let t = Trashes::with_mounts(&root.join("homes/u"), &[root.join("real/u/usb")]);
        for home in ["real/u", "homes/u"] {
            assert!(is_in_trash(&root.join(home).join(".local/share/Trash/files/a"), &t), "{home}");
            assert!(is_in_trash(&root.join(home).join("usb/.Trash-1000/files/a"), &t), "{home}");
            assert!(!is_in_trash(&root.join(home).join("usb/a"), &t), "{home}");
        }
    }

    #[test]
    fn a_data_folder_written_the_other_way_round_than_the_home_folder_counts_too() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("real/u")).unwrap();
        std::os::unix::fs::symlink(root.join("real"), root.join("homes")).unwrap();
        // The home folder by its link, the data folder by its real path; its trash is not there yet.
        for (home, data) in [("homes/u", "real/u/data"), ("real/u", "homes/u/data")] {
            std::fs::create_dir_all(root.join(data)).unwrap();
            let t = Trashes::spelled(&root.join(home), Some(&root.join(data)), &[]);
            for p in ["real/u", "homes/u"] {
                assert!(is_in_trash(&root.join(p).join("data/Trash/files/a"), &t), "{home}, {data}: {p}");
                assert!(!is_in_trash(&root.join(p).join("data/a"), &t));
            }
            assert!(holds_trash(&root.join(home).join("data"), &t));
        }
    }

    #[test]
    fn a_folder_above_the_trash_holds_it() {
        assert!(holds_trash(Path::new("/h/u/.local/share"), &t()) && holds_trash(Path::new("/h/u/.local"), &t()));
        assert!(!holds_trash(Path::new("/h/u/.local/share/Trash"), &t()) && !holds_trash(Path::new("/h/u/.local/share/Tra"), &t()));
    }
}
