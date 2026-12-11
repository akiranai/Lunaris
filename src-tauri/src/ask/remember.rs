//! Ask Claude (version 7): the answers Claude gave, kept in `claude-verdicts.json` so a later check can show them
//! beside Lunaris's own verdict. SAFETY: what is stored is only scrubbed text (the key is the scrubbed form of the
//! group key, never the raw one); the file is owner-only, bounded and untrusted when read; a remembered answer is
//! shown as "Claude's opinion" and never hides, ignores, silences or lowers anything: it only places a message no
//! built-in family knows, and only lists itself beside a built-in verdict.

use super::run::Opinion;
use crate::diagnose::{pile_rank, CheckView, Counts, Pile, Verdict};
use crate::report::scrub::{scrub_for_claude, strip_hidden, ScrubCtx};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The file's name in `paths.state_dir`.
pub const FILE: &str = "claude-verdicts.json";
/// Most answers kept; the oldest `asked_s` go first.
pub const MAX_KEPT: usize = 500;
/// A bigger file is not read (it is set aside as damaged).
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_KEY_CHARS: usize = 1200;

/// The key an answer is stored under: each half of the group key (`source`, a unit separator, the normalised
/// message) goes through `scrub_for_claude`, because the normalised message can still hold a home path or a name.
pub fn stored_key(group_key: &str, ctx: &ScrubCtx) -> String {
    let one = |s: &str| scrub_for_claude(s, ctx);
    let joined = match group_key.split_once('\u{1f}') {
        Some((source, rest)) => format!("{}\u{1f}{}", one(source), one(rest)),
        None => one(group_key),
    };
    let (clean, _) = strip_hidden(&joined);
    clean.chars().filter(|c| *c == '\u{1f}' || !c.is_control()).collect()
}

/// The stored key, or `None` when it is too long to keep whole (a cut key would let two messages share one answer).
fn keyed(group_key: &str, ctx: &ScrubCtx) -> Option<String> {
    let k = stored_key(group_key, ctx);
    (k.chars().count() <= MAX_KEY_CHARS).then_some(k)
}

/// What is written: the same fields as an `Opinion` (its `key` is the stored key), without `remembered`.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    key: String,
    verdict: String,
    what: String,
    impact: String,
    steps: Vec<String>,
    sure: String,
    asked_s: i64,
}

#[derive(Serialize, Deserialize)]
struct Doc {
    version: u32,
    answers: Vec<Stored>,
}

fn text_ok(s: &str, max: usize) -> Option<String> {
    let (clean, _) = strip_hidden(s);
    let t: String = clean.chars().filter(|c| !c.is_control() || *c == '\n').collect();
    let t = t.trim().to_string();
    (!t.is_empty() && t.chars().count() <= max).then_some(t)
}

/// A stored answer that is well-formed (the file is untrusted): known verdict and sureness words, capped plain text.
fn checked(s: Stored) -> Option<(String, Opinion)> {
    if !["attention", "look", "harmless", "unsure"].contains(&s.verdict.as_str()) || !["high", "medium", "low"].contains(&s.sure.as_str()) || s.steps.len() > 5 {
        return None;
    }
    if s.key.is_empty() || s.key.chars().count() > MAX_KEY_CHARS || s.key.chars().any(|c| c.is_control() && c != '\u{1f}') {
        return None;
    }
    let what = text_ok(&s.what, 600)?;
    let impact = text_ok(&s.impact, 600)?;
    let steps = s.steps.iter().map(|x| text_ok(x, 400)).collect::<Option<Vec<String>>>()?;
    let op = Opinion { key: s.key.clone(), verdict: s.verdict, what, impact, steps, sure: s.sure, asked_s: s.asked_s, remembered: false };
    Some((s.key, op))
}

fn trimmed(map: &mut BTreeMap<String, Opinion>, protect: &[String]) {
    if map.len() <= MAX_KEPT {
        return;
    }
    // Old answers go first, oldest first; the answers just kept only if nothing else is left to drop.
    let mut order: Vec<(bool, i64, String)> = map.iter().map(|(k, o)| (protect.contains(k), o.asked_s, k.clone())).collect();
    order.sort();
    for (_, _, k) in order.into_iter().take(map.len() - MAX_KEPT) {
        map.remove(&k);
    }
}

fn bad_name(path: &Path) -> PathBuf {
    let mut n = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    n.push(".bad");
    path.with_file_name(n)
}

fn me() -> u32 {
    // SAFETY: getuid cannot fail.
    unsafe { libc::getuid() }
}

/// The remembered answers: `stored key → opinion`, and where they live. The data lock is held only to read or swap
/// the map, never across the file write; `write_gate` keeps two writes in order.
pub struct Remembered {
    map: Mutex<BTreeMap<String, Opinion>>,
    path: PathBuf,
    note: Mutex<Option<String>>,
    write_gate: Mutex<()>,
}

impl Remembered {
    /// Missing → empty. A file that is not a plain owner-only file of ours is not read (empty, said plainly); a
    /// damaged or oversized one is set aside as `.bad`. Never fails and never panics.
    pub fn open(path: PathBuf) -> Remembered {
        let (map, note) = Self::load(&path);
        Remembered { map: Mutex::new(map), path, note: Mutex::new(note), write_gate: Mutex::new(()) }
    }

    fn load(path: &Path) -> (BTreeMap<String, Opinion>, Option<String>) {
        let empty = BTreeMap::new;
        let md = match std::fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (empty(), None),
            Err(_) => return (empty(), Some("Claude's remembered answers could not be read, so none are shown.".into())),
        };
        if !md.file_type().is_file() {
            return (empty(), Some("The file of Claude's remembered answers is not a plain file, so it was not read and none are shown.".into()));
        }
        if md.uid() != me() || md.mode() & 0o077 != 0 || md.nlink() > 1 {
            return (empty(), Some("The file of Claude's remembered answers was not private to you, so it was not read and none are shown.".into()));
        }
        let set_aside = |why: &str| {
            let _ = std::fs::rename(path, bad_name(path));
            (empty(), Some(why.to_string()))
        };
        if md.len() > MAX_FILE_BYTES {
            return set_aside("The file of Claude's remembered answers was far too large, so it was set aside and none are shown.");
        }
        use std::io::Read;
        let mut text = Vec::new();
        let read = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path).and_then(|f| f.take(MAX_FILE_BYTES + 1).read_to_end(&mut text));
        if read.is_err() || text.len() as u64 > MAX_FILE_BYTES {
            return (empty(), Some("Claude's remembered answers could not be read, so none are shown.".into()));
        }
        let Ok(doc) = serde_json::from_slice::<Doc>(&text) else {
            return set_aside("The file of Claude's remembered answers was damaged, so it was set aside and none are shown.");
        };
        if doc.version != 1 {
            return set_aside("The file of Claude's remembered answers is from a different version, so it was set aside and none are shown.");
        }
        let mut map: BTreeMap<String, Opinion> = doc.answers.into_iter().take(MAX_KEPT * 2).filter_map(checked).collect();
        trimmed(&mut map, &[]);
        (map, None)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Opinion>> {
        self.map.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What to tell the owner when the file could not be used (None when all is well).
    pub fn note(&self) -> Option<String> {
        self.note.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Writes `next` and, only if that worked, makes it the kept set.
    fn commit(&self, next: BTreeMap<String, Opinion>) -> io::Result<()> {
        let doc = Doc {
            version: 1,
            answers: next.iter().map(|(k, o)| Stored { key: k.clone(), verdict: o.verdict.clone(), what: o.what.clone(), impact: o.impact.clone(), steps: o.steps.clone(), sure: o.sure.clone(), asked_s: o.asked_s }).collect(),
        };
        let body = serde_json::to_vec(&doc).map_err(io::Error::other)?;
        crate::history::ring::save_bytes(&self.path, &body)?;
        *self.lock() = next;
        *self.note.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(())
    }

    /// Remembers `opinions` (each under its scrubbed key; a newer one replaces an older one for the same message),
    /// keeping the newest `MAX_KEPT`.
    pub fn keep(&self, opinions: &[Opinion], ctx: &ScrubCtx) -> io::Result<()> {
        let _gate = self.write_gate.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = self.lock().clone();
        let mut kept: Vec<String> = Vec::new();
        for o in opinions {
            let Some(key) = keyed(&o.key, ctx) else { continue };
            // Only a newer answer replaces an older one.
            if next.get(&key).is_some_and(|old| old.asked_s > o.asked_s) {
                continue;
            }
            let s = Stored { key: key.clone(), verdict: o.verdict.clone(), what: o.what.clone(), impact: o.impact.clone(), steps: o.steps.clone(), sure: o.sure.clone(), asked_s: o.asked_s };
            if let Some((_, mut op)) = checked(s) {
                op.remembered = false;
                kept.push(key.clone());
                next.insert(key, op);
            }
        }
        trimmed(&mut next, &kept);
        self.commit(next)
    }

    /// The answer for a group (by its raw key), marked `remembered`, with `key` the raw key it was asked about.
    pub fn get(&self, group_key: &str, ctx: &ScrubCtx) -> Option<Opinion> {
        let key = keyed(group_key, ctx)?;
        let mut o = self.lock().get(&key).cloned()?;
        o.remembered = true;
        o.key = group_key.to_string();
        Some(o)
    }

    /// Forgets the answer for a group; whether there was one.
    pub fn forget(&self, group_key: &str, ctx: &ScrubCtx) -> io::Result<bool> {
        let _gate = self.write_gate.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = self.lock().clone();
        if keyed(group_key, ctx).is_none_or(|k| next.remove(&k).is_none()) {
            return Ok(false);
        }
        self.commit(next)?;
        Ok(true)
    }

    /// Forgets everything: the file and any `.bad` copy are removed.
    pub fn forget_all(&self) -> io::Result<()> {
        let _gate = self.write_gate.lock().unwrap_or_else(|e| e.into_inner());
        let gone = |p: &Path| match std::fs::remove_file(p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        };
        gone(&self.path)?;
        // The kept answers are gone from memory as soon as their file is, whatever happens to the set-aside copy.
        self.lock().clear();
        *self.note.lock().unwrap_or_else(|e| e.into_inner()) = None;
        gone(&bad_name(&self.path)).map_err(|e| io::Error::new(e.kind(), format!("all answers are forgotten, but the set-aside copy of a damaged file could not be removed: {e}")))
    }

    pub fn count(&self) -> usize {
        self.lock().len()
    }
}

fn verdict_of(word: &str) -> Option<Verdict> {
    match word {
        "attention" => Some(Verdict::Attention),
        "look" => Some(Verdict::Look),
        "harmless" => Some(Verdict::Harmless),
        _ => None,
    }
}

/// Lists remembered answers on the findings. A finding no built-in family knows (pile Not sure, `by` "none") moves,
/// once every one of its groups has an answer, to the pile of the most serious answer among them, with `by` = "claude"; an answer of "unsure" moves
/// nothing. A built-in finding keeps its pile and verdict and only lists the opinions. Counts and order are
/// recomputed. Never touches the ignore list, a card, or the number of findings.
pub fn attach_opinions(view: &mut CheckView, rem: &Remembered, ctx: &ScrubCtx) {
    if rem.count() == 0 {
        return;
    }
    let mut changed = false;
    for f in &mut view.findings {
        let mut opinions: Vec<Opinion> = Vec::new();
        for k in &f.keys {
            if let Some(o) = rem.get(k, ctx) {
                opinions.push(o);
            }
        }
        if opinions.is_empty() {
            continue;
        }
        // A row that holds several messages moves only when every one of them was answered: a verdict on one message
        // never places another that was not judged.
        // An "unsure" answer does not cover its message.
        let judged = opinions.iter().filter(|o| verdict_of(&o.verdict).is_some()).count();
        if f.pile == Pile::Unsure && f.by == "none" && judged == f.keys.len() {
            if let Some(v) = opinions.iter().filter_map(|o| verdict_of(&o.verdict)).max() {
                f.pile = Pile::from(v);
                f.by = "claude";
                changed = true;
            }
        }
        f.opinions = opinions;
    }
    if changed {
        view.findings.sort_by_key(|f| (pile_rank(f.pile), std::cmp::Reverse(f.last_us)));
        let mut counts = Counts::default();
        for f in &view.findings {
            match f.pile {
                Pile::Attention => counts.attention += 1,
                Pile::Look => counts.look += 1,
                Pile::Harmless => counts.harmless += 1,
                Pile::Unsure => counts.unsure += 1,
            }
        }
        view.counts = counts;
    }
}
