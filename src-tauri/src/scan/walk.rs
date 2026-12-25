//! The walk: allocated sizes, hard links once, symlinks never followed.

use super::tree::{Node, NodeKind};
use rayon::prelude::*;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

pub struct ScanOptions {
    pub root: PathBuf,
    /// Directory names that become stubs and are not entered (".snapshots").
    pub skip_names: Vec<OsString>,
    /// False for the home folder: btrfs subvolumes have different device ids.
    pub same_device_only: bool,
    pub skip_mounts: Vec<PathBuf>,
    /// Collects the biggest and the long-unopened files while walking (home scan only).
    pub big: Option<std::sync::Arc<super::BigCollector>>,
}

pub struct Progress {
    pub files: u64,
    pub bytes: u64,
    pub current: PathBuf,
}

struct Ctx<'a> {
    opts: &'a ScanOptions,
    root_dev: u64,
    seen: Mutex<HashSet<(u64, u64)>>,
    files: AtomicU64,
    bytes: AtomicU64,
    progress: &'a (dyn Fn(Progress) + Sync),
    cancel: &'a AtomicBool,
}

/// Directories this many levels below the root fan out over the thread pool.
const PARALLEL_DEPTH: usize = 3;
const PROGRESS_EVERY: u64 = 512;

fn blank(name: OsString, kind: NodeKind) -> Node {
    Node { name, kind, size: 0, files: 0, mtime_s: 0, unreadable: false, snapshot_stub: false, models: false, children: Vec::new() }
}

fn kind_of(ft: fs::FileType) -> NodeKind {
    if ft.is_dir() {
        NodeKind::Dir
    } else if ft.is_symlink() {
        NodeKind::Symlink
    } else if ft.is_file() {
        NodeKind::File
    } else {
        NodeKind::Other
    }
}

/// Names in a directory, and whether any entry failed to read.
fn names_of(rd: fs::ReadDir) -> (Vec<OsString>, bool) {
    let mut failed = false;
    let names = rd
        .filter_map(|e| match e {
            Ok(e) => Some(e.file_name()),
            Err(_) => {
                failed = true;
                None
            }
        })
        .collect();
    (names, failed)
}

/// Deep trees recurse; give every worker a stack that cannot overflow.
const WORKER_STACK: usize = 64 * 1024 * 1024;

impl Ctx<'_> {
    fn count(&self, path: &Path, bytes: u64) {
        let f = self.files.fetch_add(1, Ordering::Relaxed) + 1;
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        if f.is_multiple_of(PROGRESS_EVERY) {
            (self.progress)(Progress { files: f, bytes: self.bytes.load(Ordering::Relaxed), current: path.to_path_buf() });
        }
    }

    /// `store`: inside a store of AI models, where every file counts as one.
    fn scan_entry(&self, path: &Path, name: OsString, depth: usize, store: bool) -> Node {
        let md = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(_) => {
                let mut n = blank(name, NodeKind::Other);
                n.unreadable = true;
                return n;
            }
        };
        let kind = kind_of(md.file_type());
        let mut node = blank(name, kind);
        node.mtime_s = md.mtime();
        node.models = store;
        let own = md.blocks() * 512;
        if kind == NodeKind::Dir {
            node.size = own;
            self.bytes.fetch_add(own, Ordering::Relaxed);
            if self.opts.skip_names.contains(&node.name) {
                node.snapshot_stub = true;
                return node;
            }
            if self.opts.skip_mounts.iter().any(|m| m == path) || (self.opts.same_device_only && md.dev() != self.root_dev) {
                return node;
            }
            self.scan_dir(path, &mut node, depth, store);
        } else {
            node.files = 1;
            node.models |= match kind {
                NodeKind::File => super::models::is_model_file(path, super::models::size_of(&md)),
                NodeKind::Symlink => super::models::model_at(path) == super::models::Models::Some,
                _ => false,
            };
            let counted = md.nlink() <= 1 || self.seen.lock().unwrap().insert((md.dev(), md.ino()));
            if counted {
                node.size = own;
                // An AI model file is never on a list of things to remove.
                if kind == NodeKind::File && !node.models {
                    if let Some(big) = &self.opts.big {
                        big.offer(path, own, md.mtime(), md.atime());
                    }
                }
                self.count(path, own);
            } else {
                self.count(path, 0);
            }
        }
        node
    }

    /// Fills `node.children`, `size`, `files` for the directory at `path`.
    fn scan_dir(&self, path: &Path, node: &mut Node, depth: usize, store: bool) {
        let rd = match fs::read_dir(path) {
            Ok(r) => r,
            Err(_) => {
                node.unreadable = true;
                node.size = 0;
                return;
            }
        };
        let (names, partial) = names_of(rd);
        if partial {
            node.unreadable = true;
        }
        let store = store || (names.iter().any(|n| n == "blobs") && super::models::is_store(path));
        node.models |= store;
        let one = |n: &OsString| -> Option<Node> {
            if self.cancel.load(Ordering::Relaxed) {
                return None;
            }
            Some(self.scan_entry(&path.join(n), n.clone(), depth + 1, store))
        };
        let kids: Vec<Node> = if depth < PARALLEL_DEPTH {
            names.par_iter().filter_map(one).collect()
        } else {
            names.iter().filter_map(one).collect()
        };
        for k in &kids {
            node.size += k.size;
            node.files += k.files;
            node.models |= k.models;
        }
        node.children = kids;
    }
}

/// Scans `opts.root`. Each top-level child is handed to `on_top_level` as it
/// completes. When `cancel` is set the walk stops and a partial tree comes
/// back: the returned root and its sizes are incomplete, and a top-level child
/// that was cut short is not handed to `on_top_level`. Callers that cancel
/// should treat the returned tree as partial.
pub fn scan(
    opts: &ScanOptions,
    on_top_level: &(dyn Fn(Node) + Sync),
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
) -> Node {
    run_scan(opts, on_top_level, progress, cancel, true)
}

/// Like `scan`, for the app: every top-level child is handed over by value (no
/// second copy of the tree is ever held), and the returned root has the right
/// `size` and `files` but no children; the caller keeps the children it was given.
pub fn scan_streaming(
    opts: &ScanOptions,
    on_top_level: &(dyn Fn(Node) + Sync),
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
) -> Node {
    run_scan(opts, on_top_level, progress, cancel, false)
}

fn run_scan(
    opts: &ScanOptions,
    on_top_level: &(dyn Fn(Node) + Sync),
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
    keep: bool,
) -> Node {
    match rayon::ThreadPoolBuilder::new().stack_size(WORKER_STACK).build() {
        Ok(pool) => pool.install(|| scan_inner(opts, on_top_level, progress, cancel, keep)),
        Err(_) => scan_inner(opts, on_top_level, progress, cancel, keep),
    }
}

fn scan_inner(
    opts: &ScanOptions,
    on_top_level: &(dyn Fn(Node) + Sync),
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
    keep: bool,
) -> Node {
    let name = opts.root.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    let mut root = blank(name, NodeKind::Dir);
    let md = match fs::symlink_metadata(&opts.root) {
        Ok(m) => m,
        Err(_) => {
            root.unreadable = true;
            return root;
        }
    };
    root.mtime_s = md.mtime();
    root.size = md.blocks() * 512;
    let ctx = Ctx {
        opts,
        root_dev: md.dev(),
        seen: Mutex::new(HashSet::new()),
        files: AtomicU64::new(0),
        bytes: AtomicU64::new(0),
        progress,
        cancel,
    };
    let names: Vec<OsString> = match fs::read_dir(&opts.root) {
        Ok(r) => {
            let (names, partial) = names_of(r);
            root.unreadable = partial;
            names
        }
        Err(_) => {
            root.unreadable = true;
            root.size = 0;
            return root;
        }
    };
    // (size, files, the node itself when the caller wants the tree back)
    let kids: Vec<(u64, u64, Option<Node>)> = names
        .par_iter()
        .filter_map(|n| {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let node = ctx.scan_entry(&opts.root.join(n), n.clone(), 1, false);
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let (size, files) = (node.size, node.files);
            if keep {
                on_top_level(node.clone());
                Some((size, files, Some(node)))
            } else {
                on_top_level(node);
                Some((size, files, None))
            }
        })
        .collect();
    for k in &kids {
        root.size += k.0;
        root.files += k.1;
    }
    root.children = kids.into_iter().filter_map(|k| k.2).collect();
    progress(Progress {
        files: ctx.files.load(Ordering::Relaxed),
        bytes: ctx.bytes.load(Ordering::Relaxed),
        current: opts.root.clone(),
    });
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::sync::atomic::AtomicUsize;

    fn opts(root: &Path) -> ScanOptions {
        ScanOptions {
            root: root.to_path_buf(),
            skip_names: vec![OsString::from(".snapshots")],
            same_device_only: false,
            skip_mounts: vec![],
            big: None,
        }
    }

    fn run(root: &Path) -> Node {
        scan(&opts(root), &|_| {}, &|_| {}, &AtomicBool::new(false))
    }

    fn child<'a>(n: &'a Node, name: &str) -> &'a Node {
        n.children.iter().find(|c| c.name == name).unwrap()
    }

    fn alloc(p: &Path) -> u64 {
        fs::symlink_metadata(p).unwrap().blocks() * 512
    }

    #[test]
    fn sizes_sum_up() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join("a/b")).unwrap();
        fs::write(t.path().join("a/one"), vec![1u8; 10_000]).unwrap();
        fs::write(t.path().join("a/b/two"), vec![2u8; 70_000]).unwrap();
        fs::write(t.path().join("top"), vec![3u8; 5]).unwrap();
        let n = run(t.path());
        let a = child(&n, "a");
        let b = child(a, "b");
        assert_eq!(b.size, alloc(&t.path().join("a/b")) + alloc(&t.path().join("a/b/two")));
        assert_eq!(a.size, alloc(&t.path().join("a")) + alloc(&t.path().join("a/one")) + b.size);
        assert_eq!(n.files, 3);
        assert_eq!(a.files, 2);
        assert_eq!(n.size, alloc(t.path()) + a.size + alloc(&t.path().join("top")));
        assert_eq!(child(&n, "top").kind, NodeKind::File);
        assert_eq!(a.kind, NodeKind::Dir);
    }

    #[test]
    fn hardlink_counted_once() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("orig"), vec![1u8; 100_000]).unwrap();
        fs::hard_link(t.path().join("orig"), t.path().join("link1")).unwrap();
        fs::create_dir(t.path().join("d")).unwrap();
        fs::hard_link(t.path().join("orig"), t.path().join("d/link2")).unwrap();
        let n = run(t.path());
        let file = alloc(&t.path().join("orig"));
        assert_eq!(n.size, alloc(t.path()) + alloc(&t.path().join("d")) + file);
    }

    #[test]
    fn symlink_not_followed_even_when_looping() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir(t.path().join("d")).unwrap();
        fs::write(t.path().join("d/f"), vec![1u8; 50_000]).unwrap();
        symlink("..", t.path().join("d/up")).unwrap();
        symlink(".", t.path().join("self")).unwrap();
        symlink("/proc", t.path().join("elsewhere")).unwrap();
        let n = run(t.path());
        let up = child(child(&n, "d"), "up");
        assert_eq!(up.kind, NodeKind::Symlink);
        assert!(up.children.is_empty());
        assert_eq!(child(&n, "self").kind, NodeKind::Symlink);
        assert_eq!(n.files, 4);
        assert_eq!(
            n.size,
            alloc(t.path())
                + alloc(&t.path().join("d"))
                + alloc(&t.path().join("d/f"))
                + alloc(&t.path().join("d/up"))
                + alloc(&t.path().join("self"))
                + alloc(&t.path().join("elsewhere"))
        );
    }

    #[test]
    fn unreadable_dir_flagged_and_scan_continues() {
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        fs::create_dir(t.path().join("locked")).unwrap();
        fs::write(t.path().join("locked/hidden"), vec![1u8; 20_000]).unwrap();
        fs::write(t.path().join("ok"), vec![1u8; 20_000]).unwrap();
        fs::set_permissions(t.path().join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
        let n = run(t.path());
        fs::set_permissions(t.path().join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
        let l = child(&n, "locked");
        assert!(l.unreadable);
        assert_eq!(l.size, 0);
        assert!(!child(&n, "ok").unreadable);
        assert_eq!(n.files, 1);
        assert!(n.size >= alloc(&t.path().join("ok")));
    }

    #[test]
    fn snapshots_dir_is_stub() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join(".snapshots/1/snapshot")).unwrap();
        fs::write(t.path().join(".snapshots/1/snapshot/big"), vec![1u8; 200_000]).unwrap();
        fs::create_dir_all(t.path().join("sub/.snapshots")).unwrap();
        let n = run(t.path());
        let s = child(&n, ".snapshots");
        assert!(s.snapshot_stub);
        assert!(s.children.is_empty());
        assert_eq!(s.files, 0);
        assert!(child(child(&n, "sub"), ".snapshots").snapshot_stub);
        assert_eq!(n.files, 0);
    }

    #[test]
    fn non_utf8_and_newline_names_survive() {
        let t = tempfile::tempdir().unwrap();
        let odd = OsStr::from_bytes(b"bad\xff\xfename");
        let nl = OsStr::from_bytes(b"two\nlines");
        fs::write(t.path().join(odd), b"x").unwrap();
        fs::write(t.path().join(nl), b"y").unwrap();
        let n = run(t.path());
        assert_eq!(n.files, 2);
        assert!(n.children.iter().any(|c| c.name.as_bytes() == b"bad\xff\xfename"));
        assert!(n.children.iter().any(|c| c.name.as_bytes() == b"two\nlines"));
        // And the listing stays serialisable.
        let s = crate::scan::TreeStore::new(t.path().to_path_buf(), vec![]);
        for c in &n.children {
            s.put_top_level(c.clone());
        }
        let l = s.list(t.path(), 10).unwrap();
        assert!(serde_json::to_string(&l).is_ok());
    }

    use std::ffi::OsStr;

    #[test]
    fn top_level_callback_and_progress() {
        let t = tempfile::tempdir().unwrap();
        for i in 0..5 {
            fs::create_dir(t.path().join(format!("d{i}"))).unwrap();
            fs::write(t.path().join(format!("d{i}/f")), b"x").unwrap();
        }
        let got = AtomicUsize::new(0);
        let prog = AtomicUsize::new(0);
        let n = scan(
            &opts(t.path()),
            &|c| {
                assert_eq!(c.files, 1);
                got.fetch_add(1, Ordering::SeqCst);
            },
            &|_| {
                prog.fetch_add(1, Ordering::SeqCst);
            },
            &AtomicBool::new(false),
        );
        assert_eq!(got.load(Ordering::SeqCst), 5);
        assert!(prog.load(Ordering::SeqCst) >= 1);
        assert_eq!(n.files, 5);
    }

    #[test]
    fn streaming_scan_hands_nodes_over_and_keeps_only_the_totals() {
        let t = tempfile::tempdir().unwrap();
        for i in 0..4 {
            fs::create_dir(t.path().join(format!("d{i}"))).unwrap();
            fs::write(t.path().join(format!("d{i}/f")), vec![1u8; 9000]).unwrap();
        }
        let full = run(t.path());
        let got = Mutex::new(Vec::new());
        let n = scan_streaming(&opts(t.path()), &|c| got.lock().unwrap().push(c), &|_| {}, &AtomicBool::new(false));
        assert!(n.children.is_empty(), "the returned root does not hold a second copy");
        assert_eq!((n.size, n.files), (full.size, full.files));
        let got = got.into_inner().unwrap();
        assert_eq!(got.len(), 4);
        assert_eq!(got.iter().map(|c| c.size).sum::<u64>() + alloc(t.path()), full.size);
    }

    #[test]
    fn skip_mounts_are_not_entered() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir(t.path().join("mnt")).unwrap();
        fs::write(t.path().join("mnt/f"), b"x").unwrap();
        let mut o = opts(t.path());
        o.skip_mounts = vec![t.path().join("mnt")];
        let n = scan(&o, &|_| {}, &|_| {}, &AtomicBool::new(false));
        assert!(child(&n, "mnt").children.is_empty());
        assert_eq!(n.files, 0);
    }

    #[test]
    fn cancel_stops_early() {
        let t = tempfile::tempdir().unwrap();
        for i in 0..20 {
            fs::create_dir(t.path().join(format!("d{i}"))).unwrap();
            fs::write(t.path().join(format!("d{i}/f")), b"x").unwrap();
        }
        let full = run(t.path());
        assert_eq!(full.files, 20);
        let cancelled = scan(&opts(t.path()), &|_| {}, &|_| {}, &AtomicBool::new(true));
        assert_eq!(cancelled.files, 0);
        assert!(cancelled.children.is_empty());
        // Cancelling from inside a top-level callback also stops the rest.
        let flag = AtomicBool::new(false);
        let n = scan(&opts(t.path()), &|_| flag.store(true, Ordering::SeqCst), &|_| {}, &flag);
        assert!(n.files < 20, "scanned {} of 20", n.files);
    }

    #[test]
    fn thousand_level_tree_scans() {
        let t = tempfile::tempdir().unwrap();
        let mut p = t.path().to_path_buf();
        for _ in 0..1000 {
            p.push("d");
        }
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join("leaf"), b"x").unwrap();
        let n = run(t.path());
        assert_eq!(n.files, 1);
        let mut depth = 0;
        let mut cur = &n;
        while let Some(c) = cur.children.first() {
            depth += 1;
            cur = c;
        }
        assert_eq!(depth, 1001);
        let copy = n.clone();
        drop(copy);
        drop(n);
    }

    #[test]
    fn cancelled_top_level_child_is_not_handed_over() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir(t.path().join("d")).unwrap();
        fs::write(t.path().join("d/f"), b"x").unwrap();
        let got = AtomicUsize::new(0);
        scan(&opts(t.path()), &|_| { got.fetch_add(1, Ordering::SeqCst); }, &|_| {}, &AtomicBool::new(true));
        assert_eq!(got.load(Ordering::SeqCst), 0);
    }

    fn set_atime(p: &Path, secs: i64) {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap();
        let times = [libc::timespec { tv_sec: secs as libc::time_t, tv_nsec: 0 }, libc::timespec { tv_sec: 0, tv_nsec: libc::UTIME_OMIT }];
        assert_eq!(unsafe { libc::utimensat(libc::AT_FDCWD, c.as_ptr(), times.as_ptr(), 0) }, 0);
    }

    #[test]
    fn the_walk_collects_the_biggest_and_the_long_unopened_files() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join("d/e")).unwrap();
        fs::create_dir_all(t.path().join("models")).unwrap();
        fs::write(t.path().join("big"), vec![1u8; 300_000]).unwrap();
        fs::write(t.path().join("d/mid"), vec![1u8; 100_000]).unwrap();
        fs::write(t.path().join("d/e/old"), vec![1u8; 200_000]).unwrap();
        fs::write(t.path().join("models/weights"), vec![1u8; 900_000]).unwrap();
        fs::hard_link(t.path().join("big"), t.path().join("big-link")).unwrap();
        fs::write(t.path().join("tiny"), b"").unwrap();
        let now = 1_900_000_000;
        set_atime(&t.path().join("d/e/old"), now - 400 * 86_400);
        set_atime(&t.path().join("models/weights"), now - 400 * 86_400);
        set_atime(&t.path().join("big"), now - 10);
        set_atime(&t.path().join("d/mid"), now - 10);
        let big = std::sync::Arc::new(crate::scan::BigCollector::new(now, vec![t.path().join("models")]));
        let mut o = opts(t.path());
        o.big = Some(big.clone());
        scan(&o, &|_| {}, &|_| {}, &AtomicBool::new(false));
        let b = big.finish();
        let names: Vec<_> = b.largest.iter().map(|f| f.path.strip_prefix(t.path()).unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 3, "{names:?}: the hard link is one file, the empty file and the protected folder are out");
        assert!(names[0] == "big" || names[0] == "big-link");
        assert_eq!(&names[1..], ["d/e/old", "d/mid"]);
        assert_eq!(b.stale.len(), 1);
        assert_eq!(b.stale[0].path, t.path().join("d/e/old"));
        assert_eq!(b.stale[0].size, alloc(&t.path().join("d/e/old")));
    }

    /// Timing only (run with `cargo test --lib bench_big_collector -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn bench_big_collector() {
        let t = tempfile::tempdir().unwrap();
        for d in 0..200 {
            let dir = t.path().join(format!("d{d}/sub"));
            fs::create_dir_all(&dir).unwrap();
            for f in 0..400 {
                fs::write(dir.join(format!("f{f}")), vec![0u8; (f * 37 + d) % 9000]).unwrap();
            }
        }
        let time = |with: bool| {
            let big = std::sync::Arc::new(crate::scan::BigCollector::new(1_900_000_000, vec![]));
            let mut o = opts(t.path());
            if with {
                o.big = Some(big);
            }
            let start = std::time::Instant::now();
            scan(&o, &|_| {}, &|_| {}, &AtomicBool::new(false));
            start.elapsed()
        };
        time(false); // warm the cache
        let (mut a, mut b) = (vec![], vec![]);
        for _ in 0..7 {
            a.push(time(false));
            b.push(time(true));
        }
        a.sort();
        b.sort();
        println!("80,000 files, median of 7: without {:?}, with {:?}", a[3], b[3]);
    }

    /// Manual check against `du -sx --block-size=1 ~`; prints totals only.
    /// Run: cargo test --release --lib scan_real_home -- --ignored --nocapture
    #[test]
    #[ignore]
    fn scan_real_home() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let t = std::time::Instant::now();
        let n = run(&home);
        println!("SCAN bytes={} files={} secs={:.2}", n.size, n.files, t.elapsed().as_secs_f64());
    }
}
