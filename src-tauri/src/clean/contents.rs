//! What is in the trash folders, remembered when the list is shown. The trash tools delete for good and cannot be
//! told to leave something out, so right before one is started Lunaris looks again: with anything there that was not
//! there when the owner was asked, it is not started.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// One number for each thing, however deep: where it is and which file it is, and of a file also its size and when
/// it was last written.
#[derive(Clone, Debug, Default)]
pub(crate) struct Contents(HashSet<u64>);

impl Contents {
    /// Nothing is in here that is not in `shown`.
    pub fn within(&self, shown: &Contents) -> bool {
        self.0.is_subset(&shown.0)
    }

    fn has(&self, path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok_and(|m| self.0.contains(&number(path, &m)))
    }

    /// How much room the things take that were shown and are still at the top of this trash folder, and how many of
    /// them lie in `files`. What came in since is not one of them.
    pub fn still_in(&self, dir: &Path) -> (u64, usize) {
        let shown = |part: &str| super::guard::measure(&dir.join(part)).children.into_iter().filter(|c| self.has(&c.0)).map(|c| c.1).collect::<Vec<u64>>();
        let (files, info) = (shown("files"), shown("info"));
        (files.iter().chain(&info).fold(0, |a, x| a.saturating_add(*x)), files.len())
    }
}

/// Something is in this trash folder, or nobody can tell. A place that the owner may not enter holds none: the tool,
/// run by the same person, cannot go there either.
pub(super) fn holds(dir: &Path) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound, PermissionDenied};
    if std::fs::symlink_metadata(dir).is_err_and(|e| matches!(e.kind(), NotFound | NotADirectory | PermissionDenied)) {
        return false;
    }
    ["files", "info"].iter().any(|part| match std::fs::read_dir(dir.join(part)) {
        Ok(mut r) => r.next().is_some(),
        Err(e) => !matches!(e.kind(), NotFound | NotADirectory),
    })
}

/// The top of a trash folder: every name in `files` and `info` with its time, then these folders themselves with who
/// may change them. Reading everything in a full trash takes seconds; when this is the same before and after, nothing
/// came in at the top meanwhile. The records are read after the files, since whoever trashes something writes its
/// record first, and the times of the two folders last: they change with each name that comes or goes, so what comes
/// in during this very look is seen as well.
pub(super) fn top(dir: &Path) -> Vec<u64> {
    let parts = [dir.join("files"), dir.join("info")];
    let told = |p: &Path, times: bool| {
        let mut h = DefaultHasher::new();
        let m = std::fs::symlink_metadata(p).ok().map(|m| (m.dev(), m.ino(), m.mode(), m.uid(), times.then(|| (m.size(), m.mtime(), m.mtime_nsec()))));
        (p, m).hash(&mut h);
        h.finish()
    };
    let names = |p: &PathBuf| std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| told(&e.path(), true)).collect::<Vec<u64>>();
    let mut out: Vec<u64> = parts.iter().flat_map(names).collect();
    out.sort_unstable();
    // The folder that both lie in, and the one above it: a desktop may note sizes there, so their times do not count.
    out.extend([dir.parent(), Some(dir)].into_iter().flatten().map(|p| told(p, false)));
    out.extend(parts.iter().map(|p| told(p, true)));
    out
}

/// The first of these trash folders that is a link, or whose files or records are: the tools go where it leads and
/// delete what is there.
pub(super) fn link_in(dirs: &[PathBuf]) -> Option<PathBuf> {
    let is_link = |p: &PathBuf| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink());
    dirs.iter().flat_map(|d| [d.clone(), d.join("files"), d.join("info")]).find(is_link)
}

/// Reads names, sizes and times only, and follows no link. `None`: something could not be looked at, or is a drive
/// (or a part of one) of its own, so nobody can tell what would go.
pub(super) fn contents(dirs: &[PathBuf]) -> Option<Contents> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    let mut all = HashSet::new();
    for d in dirs {
        // What the owner may not enter, the tool may not either: it runs as the same person.
        let Ok(top) = std::fs::symlink_metadata(d) else { continue };
        let mut todo = vec![d.join("files"), d.join("info")];
        while let Some(dir) = todo.pop() {
            let rd = match std::fs::read_dir(&dir) {
                Err(e) if matches!(e.kind(), NotFound | NotADirectory) => continue,
                rd => rd.ok()?,
            };
            if std::fs::symlink_metadata(&dir).ok()?.dev() != top.dev() {
                return None;
            }
            for e in rd {
                let path = e.ok()?.path();
                let m = match std::fs::symlink_metadata(&path) {
                    Err(e) if e.kind() == NotFound => continue,
                    m => m.ok()?,
                };
                all.insert(number(&path, &m));
                if m.is_dir() {
                    todo.push(path);
                }
            }
        }
    }
    #[cfg(test)]
    AFTER_THE_WALK.with(|f| f.take()).into_iter().for_each(|f| f());
    Some(Contents(all))
}

#[cfg(test)]
thread_local! {
    /// Done once, when everything was read and the tool has not started yet.
    pub(super) static AFTER_THE_WALK: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

fn number(path: &Path, m: &std::fs::Metadata) -> u64 {
    let mut h = DefaultHasher::new();
    // A folder's own time changes when something is taken out of it, and what is put in counts by itself.
    let written = (!m.is_dir()).then(|| (m.size(), m.mtime(), m.mtime_nsec()));
    (path, m.dev(), m.ino(), written).hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_nobody_may_enter_holds_no_trash_but_a_closed_trash_may_hold_something() {
        let d = tempfile::tempdir().unwrap();
        let mode = |p: &Path, m| std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(m)).unwrap();
        let (place, t) = (d.path().join("place"), d.path().join("place/.Trash-1000"));
        std::fs::create_dir_all(t.join("files")).unwrap();
        assert!(!holds(&t) && !holds(&d.path().join("gone")));
        std::fs::write(t.join("files/a"), "x").unwrap();
        assert!(holds(&t));
        // As the folders the system mounts for its own services: the tool, run by the same person, cannot go there.
        mode(&place, 0o000);
        // An administrator may enter it all the same.
        if std::fs::symlink_metadata(&t).is_err() {
            assert!(!holds(&t));
        }
        mode(&place, 0o700);
        std::fs::remove_file(t.join("files/a")).unwrap();
        mode(&t, 0o000);
        if std::fs::read_dir(t.join("files")).is_err() {
            assert!(holds(&t), "nobody can tell");
        }
        mode(&t, 0o700);
    }

    #[test]
    fn the_top_tells_what_came_and_went_and_who_may_change_it() {
        let d = tempfile::tempdir().unwrap();
        let t = d.path().join("Trash");
        for p in ["files/folder/deep", "info"] {
            std::fs::create_dir_all(t.join(p)).unwrap();
        }
        let mut last = top(&t);
        assert_eq!(top(&t), last);
        std::fs::write(d.path().join("beside"), "x").unwrap();
        std::fs::write(t.join("directorysizes"), "x").unwrap();
        assert_eq!(top(&t), last, "a note of the desktop beside them is not in the trash");
        for (n, change) in [("files/a", true), ("info/a.trashinfo", true), ("files/folder/b", true), ("files/a", false)] {
            std::thread::sleep(std::time::Duration::from_millis(10));
            if change { std::fs::write(t.join(n), "x").unwrap() } else { std::fs::remove_file(t.join(n)).unwrap() }
            let now = top(&t);
            assert_ne!(now, last, "{n}");
            last = now;
        }
        std::fs::set_permissions(t.join("info"), std::os::unix::fs::PermissionsExt::from_mode(0o777)).unwrap();
        assert_ne!(top(&t), last);
    }

    #[test]
    fn a_folder_that_cannot_be_read_and_a_drive_inside_are_not_guessed_at() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let t = d.path().to_path_buf();
        assert!(contents(&[t.join("gone")]).unwrap().0.is_empty());
        std::fs::create_dir_all(t.join("files/a/b")).unwrap();
        std::fs::write(t.join("files/a/b/c"), "x").unwrap();
        assert_eq!(contents(std::slice::from_ref(&t)).unwrap().0.len(), 3);
        std::fs::set_permissions(t.join("files/a/b"), std::fs::Permissions::from_mode(0o000)).unwrap();
        // An administrator may read it all the same.
        if std::fs::read_dir(t.join("files/a/b")).is_err() {
            assert!(contents(std::slice::from_ref(&t)).is_none());
        }
        std::fs::set_permissions(t.join("files/a/b"), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}
