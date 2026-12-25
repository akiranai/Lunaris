//! The only code that removes files for the cleaner. It never follows a
//! symlink, never opens a file, never crosses onto another file system, and
//! refuses any root that is not a plain folder inside the declared base or that
//! has anything to do with a protected path. It only ever calls
//! `symlink_metadata`, `read_dir`, `remove_file` and `remove_dir`.

use crate::scan::models::{is_store, model_at, models_in, Models};
use crate::scan::{contains_protected, is_protected};
use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum GuardError {
    /// The root is, is inside, or holds a protected path.
    Protected,
    /// The root does not resolve to a place at or inside the allowed base.
    OutsideRoot,
    RootIsSymlink,
    RootMissing,
    /// AI model files are somewhere inside.
    HoldsModels,
}

impl GuardError {
    pub fn plain(self) -> &'static str {
        match self {
            GuardError::Protected => "This folder is protected, so Lunaris will not touch it.",
            GuardError::OutsideRoot => "This folder is not in a place Lunaris cleans.",
            GuardError::RootIsSymlink => "This folder is a link, so Lunaris will not touch it.",
            GuardError::RootMissing => "This folder is not there.",
            GuardError::HoldsModels => "This folder holds AI model files, so Lunaris will not clear it.",
        }
    }
}

/// What a removal did. Entries that could not be removed are counted, not fatal.
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub struct Removal {
    /// Space given back (allocated blocks of what was really removed).
    pub freed: u64,
    /// Entries that could not be removed (permissions, vanished, protected inside).
    pub failed: u64,
    /// Entries left alone because they live on another file system.
    pub other_fs: u64,
}

/// The protected list as written, plus where each existing entry really points.
fn protected_forms(protected: &[PathBuf]) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = protected.to_vec();
    v.extend(protected.iter().filter_map(|p| std::fs::canonicalize(p).ok()));
    v
}

fn touches_protected(p: &Path, prot: &[PathBuf]) -> bool {
    is_protected(p, prot) || contains_protected(p, prot)
}

/// Every reason to say no before anything is removed. Returns the canonical root.
pub fn check_root(root: &Path, allowed_base: &Path, protected: &[PathBuf]) -> Result<PathBuf, GuardError> {
    if !root.is_absolute() {
        return Err(GuardError::OutsideRoot);
    }
    let md = std::fs::symlink_metadata(root).map_err(|_| GuardError::RootMissing)?;
    if md.file_type().is_symlink() {
        return Err(GuardError::RootIsSymlink);
    }
    if !md.is_dir() {
        return Err(GuardError::RootMissing);
    }
    let canon = std::fs::canonicalize(root).map_err(|_| GuardError::RootMissing)?;
    let base = std::fs::canonicalize(allowed_base).map_err(|_| GuardError::OutsideRoot)?;
    if !canon.starts_with(&base) {
        return Err(GuardError::OutsideRoot);
    }
    let prot = protected_forms(protected);
    if touches_protected(root, &prot) || touches_protected(&canon, &prot) {
        return Err(GuardError::Protected);
    }
    // The base folder itself (~/.cache, ~/.npm) is never a root, only places inside it.
    if canon == base {
        return Err(GuardError::OutsideRoot);
    }
    // A folder inside that cannot be read is no reason to stop here: nothing in it can be removed either.
    if models_in(&canon) == Models::Some {
        return Err(GuardError::HoldsModels);
    }
    Ok(canon)
}

/// Removes everything inside `root` and leaves `root` itself.
pub fn remove_contents_report(root: &Path, allowed_base: &Path, protected: &[PathBuf]) -> Result<Removal, GuardError> {
    let canon = check_root(root, allowed_base, protected)?;
    let dev = std::fs::symlink_metadata(&canon).map_err(|_| GuardError::RootMissing)?.dev();
    let prot = protected_forms(protected);
    let mut r = Removal::default();
    purge(&canon, dev, &prot, &mut r);
    Ok(r)
}

/// Removes everything inside `root` and then `root` itself when nothing is left in it (a game's own folder).
pub fn remove_folder_report(root: &Path, allowed_base: &Path, protected: &[PathBuf]) -> Result<Removal, GuardError> {
    let canon = check_root(root, allowed_base, protected)?;
    let r = remove_contents_report(root, allowed_base, protected)?;
    if r.failed == 0 && r.other_fs == 0 {
        let _ = std::fs::remove_dir(&canon);
    }
    Ok(r)
}

/// As `remove_contents_report`, returning only the space freed.
pub fn remove_contents(root: &Path, allowed_base: &Path, protected: &[PathBuf]) -> Result<u64, GuardError> {
    remove_contents_report(root, allowed_base, protected).map(|r| r.freed)
}

/// Empties `dir`. True when nothing is left in it.
fn purge(dir: &Path, dev: u64, prot: &[PathBuf], r: &mut Removal) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        r.failed += 1;
        return false;
    };
    let mut empty = true;
    for ent in rd {
        let Ok(ent) = ent else {
            r.failed += 1;
            empty = false;
            continue;
        };
        let path = ent.path();
        if touches_protected(&path, prot) {
            r.failed += 1;
            empty = false;
            continue;
        }
        let Ok(md) = std::fs::symlink_metadata(&path) else {
            // Gone already (or unreadable): nothing for us to do, but not "empty" either.
            r.failed += 1;
            empty = false;
            continue;
        };
        if md.is_dir() {
            if md.dev() != dev {
                r.other_fs += 1;
                empty = false;
                continue;
            }
            if is_store(&path) {
                r.failed += 1;
                empty = false;
                continue;
            }
            if purge(&path, dev, prot, r) && std::fs::remove_dir(&path).is_ok() {
                r.freed += md.blocks() * 512;
            } else {
                empty = false;
            }
        } else if model_at(&path) != Models::None {
            // It came after the check: it stays.
            r.failed += 1;
            empty = false;
        } else if std::fs::remove_file(&path).is_ok() {
            // A file with other links elsewhere gives nothing back until the last one goes.
            if md.nlink() == 1 {
                r.freed += md.blocks() * 512;
            }
        } else {
            r.failed += 1;
            empty = false;
        }
    }
    empty
}

/// Space taken on disk by what is inside a folder, and by each top-level entry.
#[derive(Debug, Default)]
pub struct Measured {
    pub total: u64,
    pub children: Vec<(PathBuf, u64)>,
}

fn size_of(path: &Path, dev: u64, seen: &mut HashSet<(u64, u64)>) -> u64 {
    let Ok(md) = std::fs::symlink_metadata(path) else { return 0 };
    if md.is_dir() {
        if md.dev() != dev {
            return 0;
        }
        let mut n = md.blocks() * 512;
        if let Ok(rd) = std::fs::read_dir(path) {
            for e in rd.flatten() {
                n += size_of(&e.path(), dev, seen);
            }
        }
        n
    } else if md.nlink() > 1 && !seen.insert((md.dev(), md.ino())) {
        0
    } else {
        md.blocks() * 512
    }
}

/// Reads only metadata; never follows a link, never leaves the file system.
pub fn measure(root: &Path) -> Measured {
    let Ok(md) = std::fs::symlink_metadata(root) else { return Measured::default() };
    if !md.is_dir() {
        return Measured::default();
    }
    let dev = md.dev();
    let mut seen = HashSet::new();
    let mut out = Measured::default();
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let p = e.path();
            let s = size_of(&p, dev, &mut seen);
            out.total += s;
            out.children.push((p, s));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};

    struct Env {
        _d: tempfile::TempDir,
        home: PathBuf,
        cache: PathBuf,
    }
    fn env() -> Env {
        let d = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(d.path()).unwrap();
        let cache = home.join(".cache");
        fs::create_dir_all(&cache).unwrap();
        Env { _d: d, home, cache }
    }
    fn file(p: &Path, n: usize) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![7u8; n]).unwrap();
    }

    #[test]
    fn remove_folder_takes_the_folder_too_but_never_a_link_or_the_base() {
        let e = env();
        let root = e.cache.join("games/10");
        file(&root.join("a/b.bin"), 4096);
        let base = e.cache.join("games");
        assert!(remove_folder_report(&root, &base, &[]).unwrap().freed >= 4096);
        assert!(!root.exists());
        assert!(base.is_dir());
        assert_eq!(remove_folder_report(&base, &base, &[]), Err(GuardError::OutsideRoot));
        let outside = e.home.join("precious");
        file(&outside.join("k"), 10);
        symlink(&outside, base.join("20")).unwrap();
        assert_eq!(remove_folder_report(&base.join("20"), &base, &[]), Err(GuardError::RootIsSymlink));
        assert!(outside.join("k").exists());
    }

    #[test]
    fn a_folder_with_a_model_file_is_refused_before_anything_goes_and_the_file_itself_is_never_removed() {
        use crate::scan::models::{testing::model, MODEL_MIN};
        let e = env();
        let root = e.cache.join("some-cache");
        file(&root.join("a.bin"), 4096);
        let m = model(&root.join("deep/down/base.onnx"), MODEL_MIN);
        assert_eq!(remove_contents(&root, &e.cache, &[]), Err(GuardError::HoldsModels));
        assert!(root.join("a.bin").exists() && m.exists(), "nothing at all went");
        // One that turns up while the folder is being emptied.
        let mut r = Removal::default();
        let dev = fs::symlink_metadata(&root).unwrap().dev();
        assert!(!purge(&root, dev, &[], &mut r));
        assert!(m.exists() && !root.join("a.bin").exists() && r.failed == 1, "{r:?}");
    }

    #[test]
    fn a_model_store_and_what_is_in_it_are_never_cleared() {
        let e = env();
        let root = e.cache.join("some-cache");
        file(&root.join("a.bin"), 4096);
        let store = crate::scan::models::testing::store(&root.join("hub/models--a--b"));
        for r in [root.clone(), store.clone(), store.join("blobs")] {
            assert_eq!(remove_contents(&r, &e.cache, &[]), Err(GuardError::HoldsModels), "{r:?}");
        }
        let mut r = Removal::default();
        purge(&root, fs::symlink_metadata(&root).unwrap().dev(), &[], &mut r);
        assert!(store.join("blobs/0a1b").exists() && store.join("refs/main").exists() && !root.join("a.bin").exists());
    }

    #[test]
    fn removes_files_keeps_root() {
        let e = env();
        let root = e.cache.join("thumbnails");
        file(&root.join("a.png"), 8192);
        file(&root.join("sub/deep/b.png"), 8192);
        symlink("/nonexistent-target", root.join("dangling")).unwrap();
        let freed = remove_contents(&root, &e.cache, &[]).unwrap();
        assert!(root.is_dir(), "the root itself stays");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        assert!(freed >= 16384, "{freed}");
    }

    #[test]
    fn does_not_follow_symlink_to_outside() {
        let e = env();
        let outside = e.home.join("precious");
        file(&outside.join("keep.txt"), 100);
        let root = e.cache.join("x");
        fs::create_dir_all(&root).unwrap();
        symlink(&outside, root.join("link-to-dir")).unwrap();
        symlink(outside.join("keep.txt"), root.join("link-to-file")).unwrap();
        remove_contents(&root, &e.cache, &[]).unwrap();
        assert!(outside.join("keep.txt").is_file(), "target survives");
        assert!(fs::symlink_metadata(root.join("link-to-dir")).is_err(), "the link itself went");
        assert!(fs::symlink_metadata(root.join("link-to-file")).is_err());
    }

    #[test]
    fn refuses_symlinked_root() {
        let e = env();
        let real = e.cache.join("real");
        file(&real.join("f"), 10);
        let link = e.cache.join("link");
        symlink(&real, &link).unwrap();
        assert_eq!(remove_contents(&link, &e.cache, &[]), Err(GuardError::RootIsSymlink));
        assert!(real.join("f").is_file());
    }

    #[test]
    fn refuses_root_outside_base() {
        let e = env();
        let other = e.home.join("Documents");
        file(&other.join("f"), 10);
        assert_eq!(remove_contents(&other, &e.cache, &[]), Err(GuardError::OutsideRoot));
        // Reaching out with dots does not help either.
        let sneaky = e.cache.join("../Documents");
        assert_eq!(remove_contents(&sneaky, &e.cache, &[]), Err(GuardError::OutsideRoot));
        // Nor does a path that lexically starts in the base but resolves outside
        // (a trailing slash makes the kernel look through the link).
        symlink(&other, e.cache.join("hop")).unwrap();
        assert_eq!(remove_contents(&e.cache.join("hop"), &e.cache, &[]), Err(GuardError::RootIsSymlink));
        assert_eq!(remove_contents(&e.cache.join("hop/"), &e.cache, &[]), Err(GuardError::OutsideRoot));
        assert!(other.join("f").is_file());
        assert_eq!(remove_contents(&e.cache.join("missing"), &e.cache, &[]), Err(GuardError::RootMissing));
        assert_eq!(remove_contents(Path::new("rel/dir"), &e.cache, &[]), Err(GuardError::OutsideRoot));
    }

    #[test]
    fn refuses_the_base_folder_itself_even_with_nothing_protected() {
        let e = env();
        file(&e.cache.join("a/b"), 10);
        assert_eq!(remove_contents(&e.cache, &e.cache, &[]), Err(GuardError::OutsideRoot));
        assert_eq!(remove_contents(&e.cache.join("a/.."), &e.cache, &[]), Err(GuardError::OutsideRoot));
        assert!(e.cache.join("a/b").exists());
        // A folder inside it is fine.
        assert!(remove_contents(&e.cache.join("a"), &e.cache, &[]).is_ok());
    }

    #[test]
    fn refuses_root_inside_protected() {
        let e = env();
        let prot = e.cache.join("huggingface");
        file(&prot.join("models/m.bin"), 10);
        let p = vec![prot.clone()];
        assert_eq!(remove_contents(&prot.join("models"), &e.cache, &p), Err(GuardError::Protected));
        assert_eq!(remove_contents(&prot, &e.cache, &p), Err(GuardError::Protected));
        assert!(prot.join("models/m.bin").is_file());
    }

    #[test]
    fn refuses_root_containing_protected() {
        let e = env();
        let prot = e.cache.join("lm-studio");
        file(&prot.join("m.gguf"), 10);
        file(&e.cache.join("other"), 10);
        let p = vec![prot.clone()];
        assert_eq!(remove_contents(&e.cache, &e.cache, &p), Err(GuardError::Protected));
        assert!(prot.join("m.gguf").is_file());
        assert!(e.cache.join("other").is_file());
    }

    #[test]
    fn refuses_protected_reached_through_a_symlink() {
        let e = env();
        // The owner's models folder is really somewhere else and linked into the cache.
        let models = e.home.join("models-disk");
        file(&models.join("m.bin"), 10);
        symlink(&models, e.cache.join("torch")).unwrap();
        let p = vec![e.cache.join("torch")];
        // A root that is the real place behind the protected link is protected too.
        assert_eq!(check_root(&models, &e.home, &p), Err(GuardError::Protected));
    }

    #[test]
    fn continues_past_undeletable_entry() {
        let e = env();
        let root = e.cache.join("x");
        file(&root.join("good1"), 4096);
        file(&root.join("locked/stuck"), 4096);
        file(&root.join("good2"), 4096);
        fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o555)).unwrap();
        let r = remove_contents_report(&root, &e.cache, &[]).unwrap();
        fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!root.join("good1").exists() && !root.join("good2").exists());
        assert!(root.join("locked/stuck").exists());
        assert!(r.failed >= 1, "{r:?}");
        assert!(r.freed >= 8192);
    }

    #[test]
    fn leaves_a_protected_folder_inside_alone_even_if_the_check_missed_it() {
        // Not reachable through check_root (it refuses), but the walk checks each entry too.
        let e = env();
        let root = e.cache.join("x");
        file(&root.join("a"), 10);
        file(&root.join("keepme/b"), 10);
        let prot = vec![root.join("keepme")];
        let mut r = Removal::default();
        let dev = fs::symlink_metadata(&root).unwrap().dev();
        let forms = protected_forms(&prot);
        purge(&root, dev, &forms, &mut r);
        assert!(root.join("keepme/b").exists(), "the per-entry check alone keeps the protected folder");
        assert!(!root.join("a").exists());
        assert_eq!(r.failed, 1);
        // And with that check missing it would be gone: the walk itself does not know about the list.
        let mut r2 = Removal::default();
        purge(&root, dev, &[], &mut r2);
        assert!(!root.join("keepme").exists());
    }

    #[test]
    fn measure_counts_blocks_and_lists_children() {
        let e = env();
        let root = e.cache.join("m");
        file(&root.join("a/one"), 5000);
        file(&root.join("two"), 100);
        let m = measure(&root);
        assert_eq!(m.children.len(), 2);
        assert!(m.total >= 4096 + 4096 + 4096, "{}", m.total);
        assert_eq!(m.total, m.children.iter().map(|c| c.1).sum::<u64>());
        assert_eq!(measure(&e.cache.join("nope")).total, 0);
    }
}
