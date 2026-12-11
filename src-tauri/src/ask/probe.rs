//! Ask Claude (version 7): which installed Claude Code version passed the probe (the fixed, made-up question judged
//! with the full "nothing attached" check). Kept in `claude-probe.json` next to `claude-verdicts.json`: owner-only,
//! written atomically without following links, read only when it is a plain private file of ours. It holds the
//! version string and the time of the pass, nothing else. Only one version is kept: Claude Code updates itself, and a
//! newer version must pass again.

use serde::{Deserialize, Serialize};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The file's name in `paths.state_dir`.
pub const FILE: &str = "claude-probe.json";
/// A bigger file is not read.
const MAX_FILE_BYTES: u64 = 4096;
/// How long a pass counts: a week (one extra fixed test question a week; Claude Code can start differently without
/// a new version, through account defaults or switches on Anthropic's side).
pub const MAX_PASS_AGE_S: i64 = 7 * 86_400;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Doc {
    version: String,
    checked_s: i64,
}

fn me() -> u32 {
    // SAFETY: getuid cannot fail.
    unsafe { libc::getuid() }
}

/// The version that passed the probe, and where that is written down. The data lock is held only to read or swap the
/// value, never across the file write; `write_gate` keeps two writes in order.
pub struct Probed {
    /// The version that passed, and when (`checkedS`).
    passed: Mutex<Option<(String, i64)>>,
    path: PathBuf,
    write_gate: Mutex<()>,
}

impl Probed {
    /// Missing, not a plain owner-only file of ours, too large or not in the expected shape → no version passed (the
    /// probe simply runs again on the next Send). Never fails and never panics.
    pub fn open(path: PathBuf) -> Probed {
        let passed = Self::load(&path);
        Probed { passed: Mutex::new(passed), path, write_gate: Mutex::new(()) }
    }

    fn load(path: &Path) -> Option<(String, i64)> {
        let md = std::fs::symlink_metadata(path).ok()?;
        if !md.file_type().is_file() || md.uid() != me() || md.mode() & 0o077 != 0 || md.nlink() > 1 || md.len() > MAX_FILE_BYTES {
            return None;
        }
        use std::io::Read;
        let mut text = Vec::new();
        std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path).and_then(|f| f.take(MAX_FILE_BYTES + 1).read_to_end(&mut text)).ok()?;
        let doc: Doc = serde_json::from_slice(&text).ok()?;
        // Only a version as `--version` gives it is believed.
        super::run::parse_version(doc.version.as_bytes()).filter(|v| *v == doc.version).map(|v| (v, doc.checked_s))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<(String, i64)>> {
        self.passed.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether exactly `version` passed the probe, at a time that is not after `now_s` and at most `MAX_PASS_AGE_S`
    /// before it. An older pass, or one dated in the future, does not count (the probe runs again).
    pub fn passed(&self, version: &str, now_s: i64) -> bool {
        !version.is_empty() && self.lock().as_ref().is_some_and(|(v, at)| v == version && *at <= now_s && now_s.saturating_sub(*at) <= MAX_PASS_AGE_S)
    }

    /// Whether any version has passed (the window says "Checking Claude Code first…" when none has).
    pub fn any(&self) -> bool {
        self.lock().is_some()
    }

    /// Writes down that `version` passed at `now_s` (replacing any other version), and only then believes it.
    pub fn remember(&self, version: &str, now_s: i64) -> io::Result<()> {
        if super::run::parse_version(version.as_bytes()).as_deref() != Some(version) {
            return Err(io::Error::other("not a version"));
        }
        let _gate = self.write_gate.lock().unwrap_or_else(|e| e.into_inner());
        let body = serde_json::to_vec(&Doc { version: version.to_string(), checked_s: now_s }).map_err(io::Error::other)?;
        crate::history::ring::save_bytes(&self.path, &body)?;
        *self.lock() = Some((version.to_string(), now_s));
        Ok(())
    }

    /// A real reply from `version` failed the check: its pass is no longer believed, and the file goes. Another
    /// version's pass is left alone.
    pub fn forget(&self, version: &str) -> io::Result<()> {
        let _gate = self.write_gate.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut held = self.lock();
            if held.as_ref().map(|(v, _)| v.as_str()) != Some(version) {
                return Ok(());
            }
            *held = None;
        }
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}
