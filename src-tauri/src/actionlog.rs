//! Spec rule 7: every destructive action Lunaris performs is written down.
//! JSON lines in `<state_dir>/actions.log`, append-only.

use crate::paths::Paths;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionEntry {
    /// Seconds since 1970.
    pub time: i64,
    /// What kind of action, for example "trash".
    pub action: String,
    pub target: String,
    pub freed_bytes: u64,
    pub ok: bool,
    pub message: String,
}

/// How a move to the trash tells its size. It frees nothing yet, so `freed_bytes` stays 0 and the size goes in words.
pub fn moved_text(size: u64) -> String {
    format!("{} moved. No space is freed until the trash is emptied.", crate::size::bytes(size))
}

/// The `action` of a line written when an alert fires (the History page marks them on its time axis).
pub const ALERT_ACTION: &str = "alert";
/// A message that is no alert to mark: one that was held back and never raised as an alert, or the summary after the
/// quiet hours (see `messages`).
pub const MESSAGE_ACTION: &str = "message";

/// Above this size the older part of the log moves to `actions.log.old` (replacing what was there), and this much of
/// the newest stays. More than any reader takes from the end (the monthly letter takes the most, 4 MB), so each of
/// them still sees that the log goes further back than what it read.
const MOST_BYTES: u64 = 8 * 1024 * 1024;
const KEPT_BYTES: usize = 5 * 1024 * 1024;

pub fn log_path(paths: &Paths) -> PathBuf {
    paths.state_dir.join("actions.log")
}

/// Adds one line.
pub fn append(paths: &Paths, entry: &ActionEntry) -> std::io::Result<()> {
    append_line(paths, entry)
}

/// The same for a line with more fields than an action's.
pub fn append_line<T: Serialize>(paths: &Paths, entry: &T) -> std::io::Result<()> {
    // One writer at a time, so that no line is written into a file that is being cut.
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::create_dir_all(&paths.state_dir)?;
    let _ = cut_down(paths);
    let mut line = serde_json::to_string(entry).map_err(std::io::Error::other)?;
    line.push('\n');
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut f = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(log_path(paths))?;
    // A log from an earlier version may be readable by others; messages stand in it too now.
    if f.metadata().is_ok_and(|m| m.permissions().mode() & 0o077 != 0) {
        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    f.write_all(line.as_bytes())
}

/// Keeps the log from growing without end.
fn cut_down(paths: &Paths) -> std::io::Result<()> {
    let path = log_path(paths);
    if std::fs::metadata(&path).map_or(0, |m| m.len()) <= MOST_BYTES {
        return Ok(());
    }
    let all = std::fs::read(&path)?;
    let from = all.len().saturating_sub(KEPT_BYTES);
    let at = all[from..].iter().position(|&b| b == b'\n').map_or(all.len(), |i| from + i + 1);
    // Each written whole under another name first, and the owner's alone, whatever was there before.
    crate::history::ring::save_bytes(&paths.state_dir.join("actions.log.old"), &all[..at])?;
    crate::history::ring::save_bytes(&path, &all[at..]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(target: &str, ok: bool) -> ActionEntry {
        ActionEntry { time: 1_700_000_000, action: "trash".into(), target: target.into(), freed_bytes: 4096, ok, message: "line\nbreak \"quoted\"".into() }
    }

    #[test]
    fn appends_one_json_line_per_entry_and_keeps_old_ones() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path());
        append(&paths, &entry("/h/a", true)).unwrap();
        append(&paths, &entry("/h/b", false)).unwrap();
        let text = std::fs::read_to_string(log_path(&paths)).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        let a: ActionEntry = serde_json::from_str(lines[0]).unwrap();
        let b: ActionEntry = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(a, entry("/h/a", true));
        assert_eq!(b, entry("/h/b", false));
        assert!(log_path(&paths).starts_with(dir.path()));
    }

    #[test]
    fn the_log_and_its_older_part_are_the_owners_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path());
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        append(&paths, &entry("/h/a", true)).unwrap();
        assert_eq!(mode(&log_path(&paths)), 0o600, "a new file");
        std::fs::set_permissions(log_path(&paths), std::fs::Permissions::from_mode(0o644)).unwrap();
        append(&paths, &entry("/h/b", true)).unwrap();
        assert_eq!(mode(&log_path(&paths)), 0o600, "one from an earlier version");
        let line = serde_json::to_string(&entry("/h/old", true)).unwrap() + "\n";
        std::fs::write(log_path(&paths), line.repeat(MOST_BYTES as usize / line.len() + 1)).unwrap();
        // An older file that anyone could read does not stay so.
        let old = paths.state_dir.join("actions.log.old");
        std::fs::write(&old, "x").unwrap();
        std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o644)).unwrap();
        append(&paths, &entry("/h/new", true)).unwrap();
        assert_eq!((mode(&log_path(&paths)), mode(&old)), (0o600, 0o600));
    }

    #[test]
    fn a_log_that_grew_big_keeps_its_newest_part_and_one_older_file() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::under(dir.path());
        std::fs::create_dir_all(&paths.state_dir).unwrap();
        let line = serde_json::to_string(&entry("/h/old", true)).unwrap() + "\n";
        let old = line.repeat((MOST_BYTES as usize / line.len()) + 1);
        std::fs::write(log_path(&paths), &old).unwrap();
        append(&paths, &entry("/h/new", true)).unwrap();
        let now = std::fs::read_to_string(log_path(&paths)).unwrap();
        let older = std::fs::read_to_string(paths.state_dir.join("actions.log.old")).unwrap();
        assert!((KEPT_BYTES - line.len()..KEPT_BYTES + 2 * line.len()).contains(&now.len()), "{}", now.len());
        // Nothing is lost or cut in two.
        assert_eq!(older.lines().count() + now.lines().count(), old.lines().count() + 1);
        assert!(now.lines().chain(older.lines()).all(|l| serde_json::from_str::<ActionEntry>(l).is_ok()));
        assert!(now.ends_with(&(serde_json::to_string(&entry("/h/new", true)).unwrap() + "\n")));
    }
}
