//! The two ring files: reading them back safely and writing them atomically.
//! One JSON line per point; a cut-off last line is ignored, a file that cannot
//! be read is set aside as `*.damaged`.

use super::Point;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

pub const DAY_FILE: &str = "history-day.jsonl";
pub const WEEK_FILE: &str = "history-week.jsonl";

pub struct Loaded {
    pub points: Vec<Point>,
    /// The file could not be read and was renamed to `*.damaged`.
    pub damaged: bool,
    /// The file holds more than the clean points (old, future or repeated ones, or a cut-off end):
    /// it should be rewritten before anything is appended to it.
    pub needs_rewrite: bool,
    /// Lines in the file that parsed.
    pub lines: usize,
}

/// Points that are in the future, not later than the one before, or older than
/// the window are dropped; at most `cap` of the newest are kept.
pub fn clean(points: Vec<Point>, now_s: i64, window_s: i64, cap: usize) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(points.len().min(cap + 1));
    for p in points {
        if p.t_s > now_s || p.t_s < now_s - window_s || out.last().is_some_and(|l| p.t_s <= l.t_s) {
            continue;
        }
        out.push(p);
    }
    let extra = out.len().saturating_sub(cap);
    out.drain(..extra);
    out
}

fn set_aside(path: &Path) {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".damaged");
    let _ = std::fs::rename(path, PathBuf::from(bad));
}

/// A history file bigger than this cannot be ours (a week of minutes is well under a megabyte).
pub const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

pub fn load(path: &Path, now_s: i64, window_s: i64, cap: usize) -> Loaded {
    let empty = |damaged| Loaded { points: Vec::new(), damaged, needs_rewrite: false, lines: 0 };
    if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_FILE_BYTES) {
        set_aside(path);
        return empty(true);
    }
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return empty(false),
        Err(_) => {
            set_aside(path);
            return empty(true);
        }
    };
    let Ok(text) = String::from_utf8(bytes) else {
        set_aside(path);
        return empty(true);
    };
    let mut points = Vec::new();
    let mut cut_off = !text.is_empty() && !text.ends_with('\n');
    let lines: Vec<&str> = text.split('\n').collect();
    for (i, line) in lines.iter().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Point>(line) {
            Ok(p) => points.push(p),
            // The very last line may be cut off by a crash; any other bad line means a bad file.
            Err(_) if i + 1 == lines.len() => cut_off = true,
            Err(_) => {
                set_aside(path);
                return empty(true);
            }
        }
    }
    let parsed = points.len();
    let points = clean(points, now_s, window_s, cap);
    Loaded { needs_rewrite: cut_off || points.len() != parsed, lines: parsed, points, damaged: false }
}

fn encode(points: &[Point]) -> std::io::Result<Vec<u8>> {
    let mut body = Vec::with_capacity(points.len() * 280);
    for p in points {
        serde_json::to_writer(&mut body, p).map_err(std::io::Error::other)?;
        body.push(b'\n');
    }
    Ok(body)
}

/// Adds lines at the end of the file (created with mode 0600 when missing). Returns the bytes written.
pub fn append(path: &Path, points: &[Point]) -> std::io::Result<usize> {
    let body = encode(points)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new().append(true).create(true).mode(0o600).open(path)?;
    f.write_all(&body)?;
    Ok(body.len())
}

/// Temp file in the same folder (mode 0600), then rename over the target.
/// Returns the bytes written.
pub fn save(path: &Path, points: &[Point]) -> std::io::Result<usize> {
    save_bytes(path, &encode(points)?)
}

/// A random suffix for a temp file name (from the system's random source; the clock only if that fails).
pub fn random_suffix() -> String {
    use std::io::Read;
    let mut b = [0u8; 8];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        b = (n as u64 ^ u64::from(std::process::id()).rotate_left(32)).to_le_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Best effort: removes `.<name>.*.tmp` regular files in `dir` (nowhere else, never a link) that are older than
/// ten minutes, left by a write that was cut short.
fn remove_stale_temps(dir: &Path, name: &str) {
    let prefix = format!(".{name}.");
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten().take(500) {
        let f = e.file_name().to_string_lossy().into_owned();
        if !(f.starts_with(&prefix) && f.ends_with(".tmp")) {
            continue;
        }
        let old = std::fs::symlink_metadata(e.path()).ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|a| a > std::time::Duration::from_secs(600));
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Writes `body` to a new private temp file in `dir` (`.<name>.<random>.tmp`), created with `O_EXCL` and
/// `O_NOFOLLOW` so an existing file or link of that name is never opened, then renames it over `path`.
/// A link at `path` is replaced, never written through. Returns the bytes written.
pub fn save_bytes(path: &Path, body: &[u8]) -> std::io::Result<usize> {
    use std::os::unix::fs::OpenOptionsExt;
    let dir = path.parent().ok_or_else(|| std::io::Error::other("no parent folder"))?;
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().ok_or_else(|| std::io::Error::other("no file name"))?.to_string_lossy().into_owned();
    remove_stale_temps(dir, &name);
    let mut last = std::io::Error::other("no temp file");
    for _ in 0..4 {
        let tmp = dir.join(format!(".{name}.{}.tmp", random_suffix()));
        let opened = std::fs::OpenOptions::new().write(true).create_new(true).custom_flags(libc::O_NOFOLLOW).mode(0o600).open(&tmp);
        let mut f = match opened {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                last = e;
                continue;
            }
            Err(e) => return Err(e),
        };
        let written = (|| {
            f.write_all(body)?;
            f.flush()?;
            std::fs::rename(&tmp, path)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        return written.map(|()| body.len());
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::METRICS;

    fn pt(t: i64, v: f32) -> Point {
        let mut p = Point { t_s: t, v: [None; METRICS] };
        p.v[0] = Some((v, v + 1.0));
        p
    }

    #[test]
    fn a_file_from_before_the_pressure_series_still_loads() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("old.jsonl");
        let thirteen = vec!["[1.0,2.0]"; 13].join(",");
        std::fs::write(&f, format!("{{\"t\":100,\"v\":[{thirteen}]}}\n{{\"t\":160,\"v\":[null,null,null,null,null,null,null,null,null,null,null,null,null]}}\n")).unwrap();
        let l = load(&f, 1000, 10_000, 10);
        assert!(!l.damaged && l.points.len() == 2);
        assert_eq!(l.points[0].v[12], Some((1.0, 2.0)));
        assert_eq!(l.points[0].v[13], None);
        assert_eq!(l.points[0].v[14], None);
        // Too many readings is not ours.
        let sixteen = vec!["null"; 16].join(",");
        std::fs::write(&f, format!("{{\"t\":100,\"v\":[{sixteen}]}}\n{{\"t\":160,\"v\":[{sixteen}]}}\n")).unwrap();
        assert!(load(&f, 1000, 10_000, 10).damaged);
    }

    #[test]
    fn save_then_load_round_trips_and_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("sub/h.jsonl");
        save(&f, &[pt(100, 1.0), pt(160, 2.0)]).unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        let l = load(&f, 1000, 10_000, 10);
        assert!(!l.damaged);
        assert_eq!(l.points, vec![pt(100, 1.0), pt(160, 2.0)]);
        assert!(!d.path().join("sub/h.jsonl.tmp").exists());
    }

    #[test]
    fn append_adds_lines_and_a_cut_off_end_asks_for_a_rewrite() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("h.jsonl");
        append(&f, &[pt(100, 1.0)]).unwrap();
        append(&f, &[pt(160, 2.0), pt(220, 3.0)]).unwrap();
        let l = load(&f, 1000, 10_000, 10);
        assert_eq!((l.points.len(), l.lines, l.needs_rewrite), (3, 3, false));
        let mut s = std::fs::read_to_string(&f).unwrap();
        s.push_str("{\"t\":280");
        std::fs::write(&f, s).unwrap();
        assert!(load(&f, 1000, 10_000, 10).needs_rewrite);
        // old points that the load drops also ask for it
        let l = load(&f, 100_000, 500, 10);
        assert!(l.points.is_empty() && l.needs_rewrite);
    }

    #[test]
    fn missing_file_is_empty_not_damaged() {
        let d = tempfile::tempdir().unwrap();
        let l = load(&d.path().join("none"), 1000, 100, 10);
        assert!(l.points.is_empty() && !l.damaged);
    }

    #[test]
    fn a_file_far_too_big_is_set_aside_unread() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("h.jsonl");
        std::fs::File::create(&f).unwrap().set_len(MAX_FILE_BYTES + 1).unwrap();
        let l = load(&f, 1000, 100, 10);
        assert!(l.points.is_empty() && l.damaged);
        assert!(!f.exists() && d.path().join("h.jsonl.damaged").exists());
    }

    #[test]
    fn a_cut_off_last_line_is_ignored() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("h.jsonl");
        save(&f, &[pt(100, 1.0), pt(160, 2.0)]).unwrap();
        let mut s = std::fs::read_to_string(&f).unwrap();
        s.push_str("{\"t\":220,\"v\":[[3.0,");
        std::fs::write(&f, s).unwrap();
        let l = load(&f, 1000, 10_000, 10);
        assert!(!l.damaged);
        assert_eq!(l.points.len(), 2);
    }

    #[test]
    fn unreadable_files_are_set_aside() {
        let d = tempfile::tempdir().unwrap();
        for (i, body) in [b"\xff\xfe\x00 not text".to_vec(), b"garbage\n{\"t\":1,\"v\":[]}\n".to_vec()].into_iter().enumerate() {
            let f = d.path().join(format!("h{i}.jsonl"));
            std::fs::write(&f, body).unwrap();
            let l = load(&f, 1000, 10_000, 10);
            assert!(l.damaged && l.points.is_empty());
            assert!(!f.exists());
            assert!(d.path().join(format!("h{i}.jsonl.damaged")).exists());
        }
    }

    #[test]
    fn future_backwards_old_and_surplus_points_are_dropped() {
        let pts = vec![pt(10, 0.0), pt(500, 1.0), pt(400, 2.0), pt(500, 3.0), pt(600, 4.0), pt(700, 5.0), pt(5000, 6.0)];
        // now 1000, window 600: 10 is too old, 400/500-again go backwards or repeat, 5000 is the future.
        let out = clean(pts, 1000, 600, 10);
        assert_eq!(out.iter().map(|p| p.t_s).collect::<Vec<_>>(), vec![500, 600, 700]);
        let out = clean(vec![pt(1, 0.0), pt(2, 0.0), pt(3, 0.0)], 10, 100, 2);
        assert_eq!(out.iter().map(|p| p.t_s).collect::<Vec<_>>(), vec![2, 3]);
    }

    #[test]
    fn a_save_never_follows_a_link_or_reuses_a_temp_file_of_someone_else() {
        use std::os::unix::fs::symlink;
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("g.json");
        let owners = d.path().join("owners.txt");
        std::fs::write(&owners, "precious").unwrap();
        // the old fixed temp name, pre-made as a link to the owner's file, is not written through
        symlink(&owners, d.path().join("g.json.tmp")).unwrap();
        save_bytes(&target, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&owners).unwrap(), "precious");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        // the target being a link: the link is replaced, its destination is not written
        let t2 = d.path().join("l.json");
        symlink(&owners, &t2).unwrap();
        save_bytes(&t2, b"x").unwrap();
        assert_eq!(std::fs::read_to_string(&owners).unwrap(), "precious");
        assert!(!std::fs::symlink_metadata(&t2).unwrap().file_type().is_symlink());
        // no temp file is left behind
        let left: Vec<_> = std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".tmp") && n != "g.json.tmp").collect();
        assert!(left.is_empty(), "{left:?}");
        // a stale temp of this name (older than ten minutes) goes on the next save; a fresh one, a link and another name stay
        let stale = d.path().join(".g.json.deadbeef.tmp");
        std::fs::write(&stale, "x").unwrap();
        std::fs::File::options().write(true).open(&stale).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
        let fresh = d.path().join(".g.json.fresh.tmp");
        std::fs::write(&fresh, "x").unwrap();
        let other = d.path().join(".other.json.old.tmp");
        std::fs::write(&other, "x").unwrap();
        std::fs::File::options().write(true).open(&other).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
        let lnk = d.path().join(".g.json.link.tmp");
        symlink(&owners, &lnk).unwrap();
        save_bytes(&target, b"again").unwrap();
        assert!(!stale.exists() && fresh.exists() && other.exists() && std::fs::symlink_metadata(&lnk).is_ok());
        assert_eq!(std::fs::read_to_string(&owners).unwrap(), "precious");
        let rest: Vec<_> = std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with(".g.json.") && !["\u{0}"].contains(&n.as_str())).collect();
        assert_eq!(rest.len(), 2, "only the fresh temp and the link remain: {rest:?}");
    }
}
