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

pub fn log_path(paths: &Paths) -> PathBuf {
    paths.state_dir.join("actions.log")
}

/// Adds one line; never rewrites earlier ones.
pub fn append(paths: &Paths, entry: &ActionEntry) -> std::io::Result<()> {
    std::fs::create_dir_all(&paths.state_dir)?;
    let mut line = serde_json::to_string(entry).map_err(std::io::Error::other)?;
    line.push('\n');
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(log_path(paths))?;
    f.write_all(line.as_bytes())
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
}
