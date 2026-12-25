//! Parses the NUL-separated `find -printf` stream of the whole-drive scan
//! into the same `Node` tree the home scan produces.

use super::tree::{Node, NodeKind};
use super::walk::Progress;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

const PROGRESS_EVERY: u64 = 512;
/// A record longer than this is garbage (PATH_MAX is 4096).
const MAX_RECORD: usize = 64 * 1024;

enum Next {
    Eof,
    Record,
    /// Longer than the cap: skipped to its NUL without being buffered.
    Oversized,
    /// The stream ended in the middle of a record.
    Truncated,
}

fn read_record(br: &mut impl BufRead, buf: &mut Vec<u8>) -> io::Result<Next> {
    buf.clear();
    let mut over = false;
    loop {
        let avail = br.fill_buf()?;
        if avail.is_empty() {
            return Ok(if over || !buf.is_empty() { Next::Truncated } else { Next::Eof });
        }
        let (take, found) = match avail.iter().position(|&b| b == 0) {
            Some(i) => (i + 1, true),
            None => (avail.len(), false),
        };
        let body = if found { take - 1 } else { take };
        if !over {
            if buf.len() + body > MAX_RECORD {
                over = true;
                buf.clear();
            } else {
                buf.extend_from_slice(&avail[..body]);
            }
        }
        br.consume(take);
        if found {
            return Ok(if over { Next::Oversized } else { Next::Record });
        }
    }
}

/// Paths from `find` are never relative-looking; a "." or ".." segment is garbage.
fn has_dot_segment(path: &[u8]) -> bool {
    path.split(|&b| b == b'/').any(|c| c == b"." || c == b"..")
}

pub struct FindStats {
    pub root: Node,
    /// Records that became tree entries (the root record included).
    pub parsed: u64,
    /// Malformed or truncated records that were skipped.
    pub skipped: u64,
    /// The stream broke (a read error, not the normal end).
    pub read_error: bool,
}

struct Record {
    kind: NodeKind,
    blocks: u64,
    ino: u64,
    nlink: u64,
    dev: u64,
    mtime_s: i64,
    path: PathBuf,
}

fn num(b: &[u8]) -> Option<u64> {
    std::str::from_utf8(b).ok()?.parse().ok()
}

/// Splits on the first six tabs only: the path may contain tabs and newlines.
fn parse_record(rec: &[u8]) -> Option<Record> {
    let mut f: Vec<&[u8]> = Vec::with_capacity(7);
    let mut rest = rec;
    for _ in 0..6 {
        let i = rest.iter().position(|&b| b == b'\t')?;
        f.push(&rest[..i]);
        rest = &rest[i + 1..];
    }
    if rest.is_empty() || f[0].len() != 1 {
        return None;
    }
    let kind = match f[0][0] {
        b'd' => NodeKind::Dir,
        b'f' => NodeKind::File,
        b'l' => NodeKind::Symlink,
        _ => NodeKind::Other,
    };
    let mtime = std::str::from_utf8(f[5]).ok()?;
    let secs = mtime.split('.').next()?.parse::<i64>().ok()?;
    Some(Record {
        kind,
        blocks: num(f[1])?,
        ino: num(f[2])?,
        nlink: num(f[3])?,
        dev: num(f[4])?,
        mtime_s: secs,
        path: PathBuf::from(OsStr::from_bytes(rest)),
    })
}

struct Open {
    node: Node,
    comps: Vec<OsString>,
}

fn blank(name: OsString, kind: NodeKind) -> Node {
    Node { name, kind, size: 0, files: 0, mtime_s: 0, unreadable: false, snapshot_stub: false, models: false, children: Vec::new() }
}

/// Adds `child` to the directory on top of the stack. Finished children of the
/// root go to `emit` when there is one (and are then not kept).
fn attach(stack: &mut [Open], child: Node, emit: &mut Option<&mut dyn FnMut(Node)>) {
    let at_root = stack.len() == 1;
    let top = &mut stack.last_mut().expect("root stays on the stack").node;
    top.size = top.size.saturating_add(child.size);
    top.files = top.files.saturating_add(child.files);
    top.models |= child.models;
    match emit {
        Some(f) if at_root => f(child),
        _ => top.children.push(child),
    }
}

fn is_prefix(prefix: &[OsString], of: &[OsString]) -> bool {
    of.len() > prefix.len() && of[..prefix.len()] == *prefix
}

/// Reads the stream to its end. `on_top_level`, when given, receives each
/// child of `root` as soon as it is complete and the tree then keeps only the
/// totals (saves holding every node twice).
pub fn parse_find_stream_into(
    r: impl Read,
    root: &Path,
    mut on_top_level: Option<&mut dyn FnMut(Node)>,
    on_progress: &dyn Fn(Progress),
) -> FindStats {
    let name = root.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    let mut stack = vec![Open { node: blank(name, NodeKind::Dir), comps: Vec::new() }];
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let (mut parsed, mut skipped, mut files, mut bytes) = (0u64, 0u64, 0u64, 0u64);
    let mut br = BufReader::with_capacity(1 << 16, r);
    let mut buf = Vec::new();
    let mut read_error = false;
    loop {
        match read_record(&mut br, &mut buf) {
            Err(_) => {
                read_error = true;
                break;
            }
            Ok(Next::Eof) => break,
            Ok(Next::Truncated) => {
                skipped += 1;
                break;
            }
            Ok(Next::Oversized) => {
                skipped += 1;
                continue;
            }
            Ok(Next::Record) => {}
        }
        let Some(rec) = parse_record(&buf).filter(|r| !has_dot_segment(r.path.as_os_str().as_bytes())) else {
            skipped += 1;
            continue;
        };
        let Ok(rel) = rec.path.strip_prefix(root) else {
            skipped += 1;
            continue;
        };
        let comps: Vec<OsString> = rel
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_os_string()),
                _ => None,
            })
            .collect();
        parsed += 1;
        let own = rec.blocks.saturating_mul(512);
        if comps.is_empty() {
            let r = &mut stack[0].node;
            r.mtime_s = rec.mtime_s;
            r.size = own;
            continue;
        }
        // Close every directory the stream has left.
        while stack.len() > 1 && !is_prefix(&stack.last().expect("non-empty").comps, &comps) {
            let done = stack.pop().expect("len > 1").node;
            attach(&mut stack, done, &mut on_top_level);
        }
        let mut node = blank(comps.last().expect("non-empty").clone(), rec.kind);
        node.mtime_s = rec.mtime_s;
        if rec.kind == NodeKind::Dir {
            node.size = own;
            bytes = bytes.saturating_add(own);
            stack.push(Open { node, comps });
            continue;
        }
        node.files = 1;
        node.models = rec.kind == NodeKind::File && super::models::is_model_file(&rec.path, own);
        if rec.nlink <= 1 || seen.insert((rec.dev, rec.ino)) {
            node.size = own;
            bytes = bytes.saturating_add(own);
        }
        files += 1;
        if files.is_multiple_of(PROGRESS_EVERY) {
            on_progress(Progress { files, bytes, current: rec.path.clone() });
        }
        attach(&mut stack, node, &mut on_top_level);
    }
    while stack.len() > 1 {
        let done = stack.pop().expect("len > 1").node;
        attach(&mut stack, done, &mut on_top_level);
    }
    let root_node = stack.pop().expect("root").node;
    on_progress(Progress { files, bytes, current: root.to_path_buf() });
    FindStats { root: root_node, parsed, skipped, read_error }
}

/// The whole tree below `root`, hard links counted once.
pub fn parse_find_stream(r: impl Read, root: &Path, on_progress: &dyn Fn(Progress)) -> Node {
    parse_find_stream_into(r, root, None, on_progress).root
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn rec(kind: &str, blocks: u64, ino: u64, nlink: u64, path: &[u8]) -> Vec<u8> {
        let mut v = format!("{kind}\t{blocks}\t{ino}\t{nlink}\t54\t1700000000.5000000000\t").into_bytes();
        v.extend_from_slice(path);
        v.push(0);
        v
    }

    fn child<'a>(n: &'a Node, name: &[u8]) -> &'a Node {
        n.children.iter().find(|c| c.name.as_os_str().as_bytes() == name).unwrap_or_else(|| panic!("no {name:?}"))
    }

    fn sample() -> Vec<u8> {
        let mut s = Vec::new();
        s.extend(rec("d", 8, 1, 4, b"/m"));
        s.extend(rec("d", 8, 2, 2, b"/m/docs"));
        s.extend(rec("f", 16, 3, 2, b"/m/docs/big")); // hard link pair, counted once
        s.extend(rec("f", 16, 3, 2, b"/m/docs/big-link"));
        s.extend(rec("f", 8, 4, 1, b"/m/docs/we\tird\nname"));
        s.extend(rec("f", 8, 5, 1, b"/m/docs/bad\xFFname"));
        s.extend(rec("l", 0, 6, 1, b"/m/docs/sym"));
        s.extend(b"f\t8\tnot-a-number\t1\t54\t1.0\t/m/skipme\0"); // malformed
        s.extend(rec("d", 8, 7, 2, b"/m/empty"));
        s.extend(rec("f", 24, 8, 1, b"/m/top.bin"));
        s.extend(b"f\t8\t9\t1\t54\t1700000000.0\t/m/trunc"); // truncated: no NUL
        s
    }

    #[test]
    fn parses_fixture_into_tree() {
        let last = Cell::new(0);
        let t = parse_find_stream(sample().as_slice(), Path::new("/m"), &|p| last.set(p.files));
        let docs = child(&t, b"docs");
        assert_eq!(docs.kind, NodeKind::Dir);
        // own 8*512 + big 16*512 once + two 8-block files + symlink 0
        assert_eq!(docs.size, (8 + 16 + 8 + 8) * 512);
        assert_eq!(docs.files, 5);
        assert_eq!(child(docs, b"big").size, 16 * 512);
        assert_eq!(child(docs, b"big-link").size, 0);
        assert_eq!(child(docs, b"big-link").files, 1);
        assert_eq!(child(docs, b"we\tird\nname").size, 8 * 512);
        assert_eq!(child(docs, b"bad\xFFname").size, 8 * 512);
        assert_eq!(child(docs, b"sym").kind, NodeKind::Symlink);
        assert_eq!(docs.children.len(), 5);
        assert_eq!(child(&t, b"empty").size, 8 * 512);
        assert_eq!(child(&t, b"top.bin").size, 24 * 512);
        assert_eq!(child(&t, b"top.bin").mtime_s, 1_700_000_000);
        assert_eq!(t.size, (8 + 40 + 8 + 24) * 512);
        assert_eq!(t.files, 6);
        assert!(t.children.iter().all(|c| c.name != "skipme" && c.name != "trunc"));
        assert_eq!(last.get(), 6);
    }

    #[test]
    fn counts_skipped_and_parsed() {
        let st = parse_find_stream_into(sample().as_slice(), Path::new("/m"), None, &|_| {});
        assert_eq!((st.parsed, st.skipped), (9, 2));
    }

    #[test]
    fn emits_top_level_children_as_they_complete() {
        let mut got: Vec<(String, u64)> = Vec::new();
        let mut cb = |n: Node| got.push((n.name.to_string_lossy().into_owned(), n.size));
        let st = parse_find_stream_into(sample().as_slice(), Path::new("/m"), Some(&mut cb), &|_| {});
        assert_eq!(got.iter().map(|g| g.0.as_str()).collect::<Vec<_>>(), ["docs", "empty", "top.bin"]);
        assert_eq!(got[0].1, 40 * 512);
        assert!(st.root.children.is_empty());
        assert_eq!(st.root.size, (8 + 40 + 8 + 24) * 512);
    }

    #[test]
    fn missing_directory_record_attaches_to_nearest_open_ancestor() {
        let mut s = rec("d", 8, 1, 2, b"/m");
        s.extend(rec("f", 8, 2, 1, b"/m/gone/x"));
        let t = parse_find_stream(s.as_slice(), Path::new("/m"), &|_| {});
        assert_eq!(child(&t, b"x").size, 8 * 512);
    }

    #[test]
    fn absurd_numbers_do_not_overflow() {
        let mut s = rec("d", u64::MAX, 1, 2, b"/m");
        s.extend(rec("d", u64::MAX, 2, 2, b"/m/a"));
        s.extend(rec("f", u64::MAX, 3, u64::MAX, b"/m/a/x"));
        s.extend(rec("f", u64::MAX, 4, 1, b"/m/a/y"));
        s.extend(b"f\t-5\t1\t1\t54\t1.0\t/m/neg\0");
        s.extend(b"f\t1\t99999999999999999999999\t1\t54\t1.0\t/m/huge\0");
        s.extend(b"f\t1\t1\t1\t54\tgarbage\t/m/g\0");
        let st = parse_find_stream_into(s.as_slice(), Path::new("/m"), None, &|_| {});
        assert_eq!(st.skipped, 3);
        assert_eq!(st.root.size, u64::MAX);
        assert_eq!(child(&st.root, b"a").size, u64::MAX);
    }

    #[test]
    fn oversized_record_is_skipped_without_buffering() {
        struct Big(usize, bool);
        impl Read for Big {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                if self.0 > 0 {
                    let n = b.len().min(self.0);
                    b[..n].fill(b'x');
                    self.0 -= n;
                    return Ok(n);
                }
                if !self.1 {
                    self.1 = true;
                    let mut t = vec![0u8];
                    t.extend(rec("f", 8, 5, 1, b"/m/ok"));
                    b[..t.len()].copy_from_slice(&t);
                    return Ok(t.len());
                }
                Ok(0)
            }
        }
        let mut buf = Vec::new();
        let mut br = BufReader::new(Big(10 << 20, false));
        assert!(matches!(read_record(&mut br, &mut buf).unwrap(), Next::Oversized));
        assert!(buf.capacity() < 1 << 20, "oversized data must not be buffered");
        let st = parse_find_stream_into(Big(10 << 20, false), Path::new("/m"), None, &|_| {});
        assert_eq!((st.skipped, st.parsed), (1, 1));
        assert_eq!(child(&st.root, b"ok").size, 8 * 512);
    }

    #[test]
    fn dot_segments_are_skipped_not_normalised() {
        let mut s = rec("d", 8, 1, 2, b"/m");
        for bad in [&b"/m/../etc/x"[..], b"/m/./x", b"/m/a/..", b"/m/.."] {
            s.extend(rec("f", 8, 2, 1, bad));
        }
        s.extend(rec("f", 8, 3, 1, b"/m/..hidden"));
        let st = parse_find_stream_into(s.as_slice(), Path::new("/m"), None, &|_| {});
        assert_eq!((st.skipped, st.root.children.len()), (4, 1));
    }

    #[test]
    fn read_error_is_reported() {
        struct Fail(Vec<u8>);
        impl Read for Fail {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                if self.0.is_empty() {
                    return Err(io::Error::other("boom"));
                }
                let n = b.len().min(self.0.len());
                b[..n].copy_from_slice(&self.0[..n]);
                self.0.drain(..n);
                Ok(n)
            }
        }
        let st = parse_find_stream_into(Fail(rec("d", 8, 1, 2, b"/m")), Path::new("/m"), None, &|_| {});
        assert!(st.read_error);
        assert!(!parse_find_stream_into(sample().as_slice(), Path::new("/m"), None, &|_| {}).read_error);
    }

    #[test]
    fn folders_that_hold_a_model_file_are_marked_here_too() {
        let blocks = crate::scan::models::MODEL_MIN / 512 + 1;
        let mut s = rec("d", 8, 1, 2, b"/m");
        for (i, (kind, b, p)) in [("d", 8, "/m/a"), ("d", 8, "/m/a/b"), ("f", blocks, "/m/a/b/x.gguf"), ("d", 8, "/m/c"), ("f", blocks, "/m/c/film.mkv")].iter().enumerate() {
            s.extend(rec(kind, *b, i as u64 + 2, 1, p.as_bytes()));
        }
        let t = parse_find_stream(s.as_slice(), Path::new("/m"), &|_| {});
        let a = child(&t, b"a");
        assert!(a.models && child(a, b"b").models && child(child(a, b"b"), b"x.gguf").models);
        assert!(!child(&t, b"c").models);
    }

    #[test]
    fn empty_stream_parses_nothing() {
        let st = parse_find_stream_into(&b""[..], Path::new("/"), None, &|_| {});
        assert_eq!((st.parsed, st.skipped, st.root.size), (0, 0, 0));
    }

    #[test]
    fn root_slash_strips_cleanly() {
        let mut s = rec("d", 8, 1, 2, b"/");
        s.extend(rec("f", 8, 2, 1, b"/a"));
        let t = parse_find_stream(s.as_slice(), Path::new("/"), &|_| {});
        assert_eq!((t.size, t.children.len()), (16 * 512, 1));
    }

    #[test]
    fn parses_real_find_output_fixture() {
        // Produced by plain `find ... -printf FORMAT` on a small temp tree
        // (fifo, hard link, tab+newline name, non-UTF-8 name, pruned .snapshots).
        let bytes = include_bytes!("../../tests/fixtures/find-sample.bin");
        let st = parse_find_stream_into(&bytes[..], Path::new("/tmp/lunaris-fx/r"), None, &|_| {});
        assert_eq!(st.skipped, 0);
        assert_eq!(st.parsed, 11);
        let t = st.root;
        let d = child(&t, b"d");
        // The pair is counted once (whichever name `find` printed first).
        assert_eq!(child(d, b"big").size + child(d, b"big-link").size, 24 * 512);
        assert_eq!(child(d, b"big").size.min(child(d, b"big-link").size), 0);
        assert_eq!(child(d, b"we\tird\nname").size, 8 * 512);
        assert_eq!(child(d, b"bad\xFFname").size, 8 * 512);
        assert_eq!(child(&t, b"pipe").kind, NodeKind::Other);
        assert!(t.children.iter().all(|c| c.name != ".snapshots"));
        assert_eq!(t.size, (8 + 8 + 24 + 8 + 8) * 512);
    }
}
