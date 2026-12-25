//! Ask Claude (version 7): how the probe (the fixed, made-up question judged with the full "nothing attached" check)
//! ended for the installed Claude Code version. Kept in `claude-probe.json` next to `claude-verdicts.json`: owner-only,
//! written atomically without following links, read only when it is a plain private file of ours. It holds the
//! version string, the time, the names of Claude Code's own that were new to Lunaris, and what was refused; nothing
//! else. Only one version is kept: Claude Code updates itself, and a newer version must pass again.
//!
//! Next to it, `claude-allowed.json` (same care): the names of Claude Code's own add-ons the owner allowed in the
//! window. A test in which such a name showed counts as passed only while that name is allowed, so taking a
//! permission back also ends the pass that rests on it.

use serde::{Deserialize, Serialize};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The file's name in `paths.state_dir`.
pub const FILE: &str = "claude-probe.json";
/// The allowed names' file, in the same folder.
pub const ALLOWED_FILE: &str = "claude-allowed.json";
/// A bigger file is not read.
const MAX_FILE_BYTES: u64 = 4096;
const MAX_ALLOWED_BYTES: u64 = 16 * 1024;
/// Most new add-ons one test may show and still be asked about.
pub const MAX_NEW: usize = 16;
/// Most add-ons that can be allowed in all.
const MAX_ALLOWED: usize = 64;
const MAX_NAME: usize = 64;
/// How long a pass counts: a week (one extra fixed test question a week; Claude Code can start differently without
/// a new version, through account defaults or switches on Anthropic's side).
pub const MAX_PASS_AGE_S: i64 = 7 * 86_400;
/// How long a refused test is remembered: a day. Until then Send does not spend another test question on the same
/// version; "Try again" in the window forgets it at once.
pub const MAX_REFUSED_AGE_S: i64 = 86_400;

/// The add-ons Claude Code marks as its own that this version of Lunaris does not know, by exact name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Own {
    #[serde(default)]
    pub addons: Vec<String>,
}

impl Own {
    pub fn is_empty(&self) -> bool {
        self.addons.is_empty()
    }

    /// What of this is not in `other`.
    pub fn without(&self, other: &Own) -> Own {
        Own { addons: self.addons.iter().filter(|n| !other.addons.contains(n)).cloned().collect() }
    }

    /// A bounded list of plain names, each once (what comes from Claude Code, a file or the window is not trusted).
    fn sound(&self, most: usize) -> bool {
        let l = &self.addons;
        l.len() <= most && l.iter().enumerate().all(|(i, n)| name_ok(n) && !l[..i].contains(n))
    }
}

/// `claude-allowed.json` as it is read. An early build of this version could also allow helpers (`helpers`): those names
/// are read over and never count, while the add-ons beside them still do.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AllowedDoc {
    #[serde(default)]
    addons: Vec<String>,
    #[serde(default, rename = "helpers")]
    _helpers: serde::de::IgnoredAny,
}

/// A name the window may show and the owner may allow: 1 to 64 plain letters, digits, `-`, `_` and `.`, starting with
/// a letter or digit. (`:` and `@` are in the names of things from elsewhere, so they are not in here.)
pub fn name_ok(n: &str) -> bool {
    (1..=MAX_NAME).contains(&n.len()) && n.starts_with(|c: char| c.is_ascii_alphanumeric()) && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// What was refused, by kind. Nothing Claude Code printed is kept or shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    OtherVersion,
    Tool,
    Connector,
    Skill,
    Command,
    Folder,
    Hook,
    ForeignAddon,
    OddAddon,
    AddonProblem,
    ConnectorProblem,
    /// A helper (agent) that is not one of Claude Code's own five: it may come from the owner's files, and may be the
    /// only sign that those were loaded.
    Helper,
    OddHelper,
    Style,
    Elsewhere,
    Permissions,
    UsedTool,
    MoreSteps,
    Notice,
    Unclear,
    Unreadable,
}

impl Refusal {
    /// The rest of a sentence that begins with "Claude Code".
    pub fn words(self) -> &'static str {
        match self {
            Refusal::OtherVersion => "reported another version than the installed one",
            Refusal::Tool => "started with a tool",
            Refusal::Connector => "started with a connector",
            Refusal::Skill => "started with a skill",
            Refusal::Command => "started with a command of its own",
            Refusal::Folder => "started with an extra folder it may read",
            Refusal::Hook => "started with a hook (a program that runs along with it)",
            Refusal::ForeignAddon => "started with an add-on that is not Claude Code's own",
            Refusal::OddAddon => "listed its add-ons in a way Lunaris does not know",
            Refusal::AddonProblem => "reported a problem with an add-on",
            Refusal::ConnectorProblem => "reported a problem with a connector",
            Refusal::Helper => "started with a helper Lunaris does not know",
            Refusal::Style => "started with another answer style",
            Refusal::OddHelper => "listed its helpers in a way Lunaris does not know",
            Refusal::Elsewhere => "was not connected to Anthropic directly",
            Refusal::Permissions => "started with other permission settings",
            Refusal::UsedTool => "used a tool",
            Refusal::MoreSteps => "took more than one step to answer",
            Refusal::Notice => "sent a notice Lunaris does not know",
            Refusal::Unclear => "did not say clearly how it ran",
            Refusal::Unreadable => "gave an answer Lunaris could not read",
        }
    }
}

/// One finished test: with `refused`, it did not pass; without, it passed as far as every name in `own` is allowed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Test {
    pub version: String,
    pub at_s: i64,
    pub own: Own,
    pub refused: Option<Refusal>,
}

/// What is known about a version before Send does anything.
#[derive(Debug, PartialEq, Eq)]
pub enum Standing {
    /// Not tested, or too long ago: the probe runs first.
    Unknown,
    /// Tested at `at_s`, and every name in `own` that showed is allowed.
    Passed { own: Own, at_s: i64 },
    /// Tested at `at_s`: only these names of Claude Code's own stand in the way; the owner decides.
    New { own: Own, at_s: i64 },
    Refused { why: Refusal, at_s: i64 },
}

/// The file. A test that passed with nothing new is written exactly as before (`version` and `checkedS`); one with the
/// other fields is not believed by a Lunaris from before them, which then simply runs its probe.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Doc {
    version: String,
    checked_s: i64,
    #[serde(default, skip_serializing_if = "Own::is_empty")]
    own: Own,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refused: Option<Refusal>,
}

fn me() -> u32 {
    // SAFETY: getuid cannot fail.
    unsafe { libc::getuid() }
}

/// The bytes of a plain owner-only file of ours, at most `max` of them; anything else is not read.
fn read_private(path: &Path, max: u64) -> Option<Vec<u8>> {
    let md = std::fs::symlink_metadata(path).ok()?;
    if !md.file_type().is_file() || md.uid() != me() || md.mode() & 0o077 != 0 || md.nlink() > 1 || md.len() > max {
        return None;
    }
    use std::io::Read;
    let mut text = Vec::new();
    std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path).and_then(|f| f.take(max + 1).read_to_end(&mut text)).ok()?;
    Some(text)
}

/// The last test, the names the owner allowed, and where both are written down. A data lock is held only to read or
/// swap a value, never across a file write; `write_gate` keeps two writes in order.
pub struct Probed {
    last: Mutex<Option<Test>>,
    path: PathBuf,
    allowed: Mutex<Own>,
    allowed_path: PathBuf,
    write_gate: Mutex<()>,
}

impl Probed {
    /// Missing, not a plain owner-only file of ours, too large or not in the expected shape → no version passed (the
    /// probe simply runs again on the next Send), and nothing is allowed. Never fails and never panics.
    pub fn open(path: PathBuf) -> Probed {
        let allowed_path = path.with_file_name(ALLOWED_FILE);
        let (last, allowed) = (Self::load(&path), Self::load_allowed(&allowed_path).unwrap_or_default());
        Probed { last: Mutex::new(last), path, allowed: Mutex::new(allowed), allowed_path, write_gate: Mutex::new(()) }
    }

    fn load(path: &Path) -> Option<Test> {
        let doc: Doc = serde_json::from_slice(&read_private(path, MAX_FILE_BYTES)?).ok()?;
        // Only a version as `--version` gives it is believed.
        let version = super::run::parse_version(doc.version.as_bytes()).filter(|v| *v == doc.version)?;
        doc.own.sound(MAX_NEW).then_some(Test { version, at_s: doc.checked_s, own: doc.own, refused: doc.refused })
    }

    fn load_allowed(path: &Path) -> Option<Own> {
        let doc: AllowedDoc = serde_json::from_slice(&read_private(path, MAX_ALLOWED_BYTES)?).ok()?;
        Some(Own { addons: doc.addons }).filter(|o| o.sound(MAX_ALLOWED))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Test>> {
        self.last.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The names the owner allowed.
    pub fn allowed(&self) -> Own {
        self.allowed.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// How exactly `version` stands at `now_s`. A pass (and a test that showed only new names) counts for
    /// `MAX_PASS_AGE_S`, a refused test for `MAX_REFUSED_AGE_S`; an older one, or one dated in the future, does not
    /// count (the probe runs again).
    pub fn standing(&self, version: &str, now_s: i64) -> Standing {
        let Some(t) = self.lock().clone().filter(|t| t.version == version && t.at_s <= now_s) else { return Standing::Unknown };
        let age = now_s.saturating_sub(t.at_s);
        match t.refused {
            Some(why) if age <= MAX_REFUSED_AGE_S => Standing::Refused { why, at_s: t.at_s },
            None if age <= MAX_PASS_AGE_S => match t.own.without(&self.allowed()) {
                left if left.is_empty() => Standing::Passed { own: t.own, at_s: t.at_s },
                own => Standing::New { own, at_s: t.at_s },
            },
            _ => Standing::Unknown,
        }
    }

    /// Whether exactly `version` passed the probe and that still counts.
    pub fn passed(&self, version: &str, now_s: i64) -> bool {
        matches!(self.standing(version, now_s), Standing::Passed { .. })
    }

    /// Whether the end of any test is kept.
    pub fn any(&self) -> bool {
        self.lock().is_some()
    }

    /// Writes down that `version` passed at `now_s` with nothing new (replacing any other version).
    pub fn remember(&self, version: &str, now_s: i64) -> io::Result<()> {
        self.keep(Test { version: version.to_string(), at_s: now_s, own: Own::default(), refused: None })
    }

    /// Writes down how a test ended (replacing any other version's), and only then believes it.
    pub fn keep(&self, t: Test) -> io::Result<()> {
        if super::run::parse_version(t.version.as_bytes()).as_deref() != Some(t.version.as_str()) {
            return Err(io::Error::other("not a version"));
        }
        let _gate = self.write_gate.lock().unwrap_or_else(|e| e.into_inner());
        let body = serde_json::to_vec(&Doc { version: t.version.clone(), checked_s: t.at_s, own: t.own.clone(), refused: t.refused }).map_err(io::Error::other)?;
        crate::history::ring::save_bytes(&self.path, &body)?;
        *self.lock() = Some(t);
        Ok(())
    }

    /// A real reply from `version` failed the check: its pass is no longer believed, and the file goes. Another
    /// version's pass is left alone.
    pub fn forget(&self, version: &str) -> io::Result<()> {
        self.forget_if(|t| t.version == version)
    }

    /// "Try again": a test that did not pass is forgotten, so the next Send tests again. A pass stays.
    pub fn forget_refused(&self) -> io::Result<()> {
        let allowed = self.allowed();
        self.forget_if(|t| t.refused.is_some() || !t.own.without(&allowed).is_empty())
    }

    fn forget_if(&self, which: impl Fn(&Test) -> bool) -> io::Result<()> {
        let _gate = self.write_gate.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut held = self.lock();
            if !held.as_ref().is_some_and(which) {
                return Ok(());
            }
            *held = None;
        }
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// The owner allowed exactly these names: written down first, believed after that.
    pub fn allow(&self, own: &Own) -> io::Result<()> {
        let _gate = self.write_gate.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = self.allowed();
        next.addons.extend(own.without(&next).addons);
        if !next.sound(MAX_ALLOWED) {
            return Err(io::Error::other("not names Lunaris can keep"));
        }
        self.save_allowed(&next)?;
        self.set_allowed(next);
        Ok(())
    }

    /// The owner took the permission for one name back: it ends at once, also when the file cannot be written (the
    /// error is said).
    pub fn stop_allowing(&self, name: &str) -> io::Result<()> {
        let _gate = self.write_gate.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = self.allowed();
        next.addons.retain(|n| n != name);
        self.set_allowed(next.clone());
        self.save_allowed(&next)
    }

    fn save_allowed(&self, own: &Own) -> io::Result<()> {
        crate::history::ring::save_bytes(&self.allowed_path, &serde_json::to_vec(own).map_err(io::Error::other)?).map(|_| ())
    }

    fn set_allowed(&self, own: Own) {
        *self.allowed.lock().unwrap_or_else(|e| e.into_inner()) = own;
    }
}
