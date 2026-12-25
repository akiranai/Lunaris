//! The in-memory tree of a finished (or still running) scan, and its listings.

use super::protect::{contains_protected, is_protected};
use serde::{Serialize, Serializer};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub enum NodeKind {
    Dir,
    File,
    Symlink,
    Other,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub name: OsString,
    pub kind: NodeKind,
    /// Allocated bytes (st_blocks * 512); directories include their children.
    pub size: u64,
    pub files: u64,
    pub mtime_s: i64,
    pub unreadable: bool,
    pub snapshot_stub: bool,
    /// An AI model file, or a folder with one somewhere inside.
    pub models: bool,
    pub children: Vec<Node>,
}

impl Drop for Node {
    /// Iterative, so dropping a very deep tree cannot overflow the stack.
    fn drop(&mut self) {
        let mut stack = std::mem::take(&mut self.children);
        while let Some(mut n) = stack.pop() {
            stack.append(&mut n.children);
        }
    }
}

fn lossy_path<S: Serializer>(p: &Path, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&p.to_string_lossy())
}

#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    pub name: String,
    #[serde(serialize_with = "lossy_path")]
    pub path: PathBuf,
    pub kind: NodeKind,
    pub size: u64,
    pub files: u64,
    pub mtime_s: i64,
    pub protected: bool,
    /// A protected path lies strictly inside this one (removing it would take that too).
    pub holds_protected: bool,
    /// An AI model file, or a folder with one somewhere inside.
    pub models: bool,
    pub unreadable: bool,
    pub snapshot_stub: bool,
    /// Greater than 0 only for the "N smaller items" row.
    pub bucket_count: u32,
    /// Set by a later task for the parts of a whole-drive scan outside home.
    pub view_only: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Listing {
    #[serde(serialize_with = "lossy_path")]
    pub path: PathBuf,
    pub total: u64,
    pub scanning: bool,
    pub entries: Vec<Entry>,
}

struct Inner {
    root: Node,
    scanning: bool,
}

pub struct TreeStore {
    root_path: PathBuf,
    protected: Vec<PathBuf>,
    /// When set, everything not inside this folder is listed as view-only.
    view_only_outside: Option<PathBuf>,
    inner: Mutex<Inner>,
    /// The biggest files of a finished home scan (see `bigfiles`).
    big: Mutex<Option<super::BigFiles>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn find<'a>(mut n: &'a Node, comps: &[&std::ffi::OsStr]) -> Option<&'a Node> {
    for c in comps {
        n = n.children.iter().find(|ch| ch.name.as_os_str() == *c)?;
    }
    Some(n)
}

/// Removes the node at `comps` below `n`, subtracting its size from every
/// directory on the way. Returns false when nothing was removed.
fn remove_in(n: &mut Node, comps: &[&std::ffi::OsStr]) -> bool {
    let Some((first, rest)) = comps.split_first() else { return false };
    let Some(i) = n.children.iter().position(|c| c.name.as_os_str() == *first) else { return false };
    let (size, files) = if rest.is_empty() {
        let c = n.children.remove(i);
        (c.size, c.files)
    } else {
        let before = (n.children[i].size, n.children[i].files);
        if !remove_in(&mut n.children[i], rest) {
            return false;
        }
        (before.0 - n.children[i].size, before.1 - n.children[i].files)
    };
    n.size = n.size.saturating_sub(size);
    n.files = n.files.saturating_sub(files);
    true
}

impl TreeStore {
    pub fn new(root: PathBuf, protected: Vec<PathBuf>) -> Self {
        let name = root.file_name().map(|n| n.to_os_string()).unwrap_or_default();
        let node = Node {
            name,
            kind: NodeKind::Dir,
            size: 0,
            files: 0,
            mtime_s: 0,
            unreadable: false,
            snapshot_stub: false,
            models: false,
            children: Vec::new(),
        };
        TreeStore { root_path: root, protected, view_only_outside: None, inner: Mutex::new(Inner { root: node, scanning: true }), big: Mutex::new(None) }
    }

    pub fn root_path(&self) -> &Path {
        &self.root_path
    }

    /// Whole-drive scans: entries outside `home` can be looked at but not changed.
    pub fn with_view_only_outside(mut self, home: PathBuf) -> Self {
        self.view_only_outside = Some(home);
        self
    }

    fn view_only(&self, p: &Path) -> bool {
        self.view_only_outside.as_ref().is_some_and(|h| !p.starts_with(h))
    }

    /// Adds (or replaces) a finished top-level child of the root.
    pub fn put_top_level(&self, n: Node) {
        let mut g = lock(&self.inner);
        if let Some(i) = g.root.children.iter().position(|c| c.name == n.name) {
            let old = g.root.children.remove(i);
            g.root.size = g.root.size.saturating_sub(old.size);
            g.root.files = g.root.files.saturating_sub(old.files);
        }
        g.root.size += n.size;
        g.root.files += n.files;
        g.root.children.push(n);
    }

    /// Keeps the lists the walk collected.
    pub fn set_big(&self, b: super::BigFiles) {
        *lock(&self.big) = Some(b);
    }

    pub fn big_files(&self) -> Option<super::BigFiles> {
        lock(&self.big).clone()
    }

    pub fn finish(&self) {
        lock(&self.inner).scanning = false;
    }

    fn components<'a>(&self, path: &'a Path) -> Option<Vec<&'a std::ffi::OsStr>> {
        let rel = path.strip_prefix(&self.root_path).ok()?;
        let mut v = Vec::new();
        for c in rel.components() {
            match c {
                std::path::Component::Normal(s) => v.push(s),
                std::path::Component::CurDir => {}
                _ => return None,
            }
        }
        Some(v)
    }

    /// The children of `path`, biggest first, at most `max` rows; the remainder
    /// is merged into one "N smaller items" row.
    pub fn list(&self, path: &Path, max: usize) -> Option<Listing> {
        let comps = self.components(path)?;
        let g = lock(&self.inner);
        let node = find(&g.root, &comps)?;
        let mut kids: Vec<&Node> = node.children.iter().collect();
        kids.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        let max = max.max(1);
        let bucket = kids.len() > max;
        let keep = if bucket { max - 1 } else { kids.len() };
        let mut entries: Vec<Entry> = kids[..keep]
            .iter()
            .map(|k| {
                let p = path.join(&k.name);
                Entry {
                    name: k.name.to_string_lossy().into_owned(),
                    protected: is_protected(&p, &self.protected),
                    holds_protected: contains_protected(&p, &self.protected),
                    view_only: self.view_only(&p),
                    path: p,
                    kind: k.kind,
                    size: k.size,
                    files: k.files,
                    mtime_s: k.mtime_s,
                    unreadable: k.unreadable,
                    snapshot_stub: k.snapshot_stub,
                    models: k.models,
                    bucket_count: 0,
                }
            })
            .collect();
        if bucket {
            let rest = &kids[keep..];
            entries.push(Entry {
                name: format!("{} smaller items", rest.len()),
                // Empty on purpose: acting on the parent folder's path would hit the whole folder.
                path: PathBuf::new(),
                kind: NodeKind::Other,
                size: rest.iter().map(|k| k.size).sum(),
                files: rest.iter().map(|k| k.files).sum(),
                mtime_s: rest.iter().map(|k| k.mtime_s).max().unwrap_or(0),
                protected: false,
                holds_protected: false,
                models: false,
                unreadable: false,
                snapshot_stub: false,
                bucket_count: rest.len() as u32,
                view_only: self.view_only(path),
            });
        }
        Some(Listing { path: path.to_path_buf(), total: node.size, scanning: g.scanning, entries })
    }

    /// Forgets `path` after it was trashed and fixes every ancestor's size.
    /// Empty paths (the "smaller items" row) and the root itself are refused.
    /// With hard-linked files the freed-space figure is approximate: the
    /// removed node's size is subtracted, which may differ from what the disk
    /// really gets back.
    pub fn remove(&self, path: &Path) {
        if path.as_os_str().is_empty() {
            return;
        }
        if let Some(b) = lock(&self.big).as_mut() {
            b.forget(path);
        }
        if let Some(comps) = self.components(path) {
            let mut g = lock(&self.inner);
            remove_in(&mut g.root, &comps);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    fn n(name: &str, kind: NodeKind, size: u64, files: u64, children: Vec<Node>) -> Node {
        Node {
            name: OsStr::new(name).to_os_string(),
            kind,
            size,
            files,
            mtime_s: 1,
            unreadable: false,
            snapshot_stub: false,
            models: false,
            children,
        }
    }

    fn store() -> TreeStore {
        let s = TreeStore::new(PathBuf::from("/h/u"), vec![PathBuf::from("/h/u/.cache/huggingface")]);
        let hf = n("huggingface", NodeKind::Dir, 700, 1, vec![n("m.bin", NodeKind::File, 700, 1, vec![])]);
        let cache = n("cache2", NodeKind::Dir, 0, 0, vec![]);
        let dotcache = n(".cache", NodeKind::Dir, 800, 2, vec![hf, n("x", NodeKind::File, 100, 1, vec![]), cache]);
        s.put_top_level(dotcache);
        s.put_top_level(n("a.txt", NodeKind::File, 50, 1, vec![]));
        s
    }

    #[test]
    fn protected_flag_on_listing_and_children() {
        let s = store();
        let top = s.list(Path::new("/h/u"), 10).unwrap();
        assert!(top.scanning);
        assert_eq!(top.total, 850);
        assert!(!top.entries.iter().any(|e| e.protected));
        let c = s.list(Path::new("/h/u/.cache"), 10).unwrap();
        assert_eq!(c.entries[0].name, "huggingface");
        assert!(c.entries[0].protected);
        assert!(!c.entries[1].protected);
        let inside = s.list(Path::new("/h/u/.cache/huggingface"), 10).unwrap();
        assert!(inside.entries[0].protected);
        assert!(!inside.entries[0].view_only);
        s.finish();
        assert!(!s.list(Path::new("/h/u"), 10).unwrap().scanning);
        assert!(s.list(Path::new("/h/u/nope"), 10).is_none());
        assert!(s.list(Path::new("/elsewhere"), 10).is_none());
    }

    #[test]
    fn listing_buckets_small_entries() {
        let s = TreeStore::new(PathBuf::from("/r"), vec![]);
        for i in 0..6u64 {
            s.put_top_level(n(&format!("f{i}"), NodeKind::File, (i + 1) * 10, 1, vec![]));
        }
        let l = s.list(Path::new("/r"), 4).unwrap();
        assert_eq!(l.entries.len(), 4);
        assert_eq!(l.entries[0].size, 60);
        assert_eq!(l.entries[2].size, 40);
        let b = &l.entries[3];
        assert_eq!(b.bucket_count, 3);
        assert_eq!(b.size, 10 + 20 + 30);
        assert_eq!(b.files, 3);
        assert_eq!(b.name, "3 smaller items");
        assert_eq!(l.total, 210);
        let all = s.list(Path::new("/r"), 6).unwrap();
        assert_eq!(all.entries.len(), 6);
        assert!(all.entries.iter().all(|e| e.bucket_count == 0));
    }

    #[test]
    fn remove_updates_ancestors() {
        let s = store();
        s.remove(Path::new("/h/u/.cache/huggingface/m.bin"));
        let c = s.list(Path::new("/h/u/.cache"), 10).unwrap();
        assert_eq!(c.total, 100);
        assert_eq!(s.list(Path::new("/h/u"), 10).unwrap().total, 150);
        s.remove(Path::new("/h/u/a.txt"));
        let top = s.list(Path::new("/h/u"), 10).unwrap();
        assert_eq!(top.total, 100);
        assert_eq!(top.entries.len(), 1);
        // Unknown path: nothing changes.
        s.remove(Path::new("/h/u/zzz"));
        assert_eq!(s.list(Path::new("/h/u"), 10).unwrap().total, 100);
    }

    #[test]
    fn whole_drive_marks_everything_outside_home_view_only() {
        let s = TreeStore::new(PathBuf::from("/"), vec![]).with_view_only_outside(PathBuf::from("/home/u"));
        s.put_top_level(n("home", NodeKind::Dir, 10, 1, vec![n("u", NodeKind::Dir, 10, 1, vec![n("f", NodeKind::File, 10, 1, vec![])])]));
        s.put_top_level(n("usr", NodeKind::Dir, 5, 1, vec![n("a", NodeKind::File, 5, 1, vec![]), n("b", NodeKind::File, 1, 1, vec![])]));
        let top = s.list(Path::new("/"), 10).unwrap();
        assert!(top.entries.iter().all(|e| e.view_only));
        assert!(!s.list(Path::new("/home"), 10).unwrap().entries[0].view_only); // /home/u is the home folder itself
        let inside = s.list(Path::new("/home/u"), 10).unwrap();
        assert!(!inside.entries[0].view_only);
        let usr = s.list(Path::new("/usr"), 1).unwrap();
        assert!(usr.entries.iter().all(|e| e.view_only));
        assert_eq!(usr.entries[0].bucket_count, 2);
    }

    #[test]
    fn bucket_row_has_empty_path() {
        let s = TreeStore::new(PathBuf::from("/r"), vec![]);
        for i in 0..5u64 {
            s.put_top_level(n(&format!("f{i}"), NodeKind::File, (i + 1) * 10, 1, vec![]));
        }
        let l = s.list(Path::new("/r"), 3).unwrap();
        let b = l.entries.last().unwrap();
        assert!(b.bucket_count > 0);
        assert_eq!(b.path, PathBuf::new());
        s.remove(&b.path);
        s.remove(Path::new(""));
        assert_eq!(s.list(Path::new("/r"), 10).unwrap().total, 150);
    }

    #[test]
    fn listing_marks_ancestors_of_protected() {
        let s = store();
        let top = s.list(Path::new("/h/u"), 10).unwrap();
        let cache = top.entries.iter().find(|e| e.name == ".cache").unwrap();
        assert!(cache.holds_protected);
        assert!(!cache.protected);
        assert!(!top.entries.iter().find(|e| e.name == "a.txt").unwrap().holds_protected);
        let c = s.list(Path::new("/h/u/.cache"), 10).unwrap();
        let hf = c.entries.iter().find(|e| e.name == "huggingface").unwrap();
        assert!(hf.protected && !hf.holds_protected);
        assert!(!c.entries.iter().find(|e| e.name == "x").unwrap().holds_protected);
    }

    #[test]
    fn poisoned_lock_does_not_break_listing() {
        let s = std::sync::Arc::new(store());
        let s2 = s.clone();
        let _ = std::thread::spawn(move || {
            let _g = s2.inner.lock().unwrap();
            panic!("poison");
        })
        .join();
        assert!(s.list(Path::new("/h/u"), 10).is_some());
    }

    #[test]
    fn listing_serialises_to_json() {
        let s = store();
        let j = serde_json::to_value(s.list(Path::new("/h/u"), 10).unwrap()).unwrap();
        assert_eq!(j["entries"][0]["kind"], "Dir");
        assert_eq!(j["entries"][0]["bucket_count"], 0);
        assert_eq!(j["scanning"], true);
    }
}
