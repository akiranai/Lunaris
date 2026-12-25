//! Ask Claude (version 7): the answers Claude gave, kept in `claude-verdicts.json` so a later check can show them
//! beside Lunaris's own verdict. SAFETY: what is stored is only scrubbed text (the key is the scrubbed form of the
//! group key, never the raw one, with a salted hash of the raw one beside it to tell two such messages apart); the file is owner-only, bounded and untrusted when read; a remembered answer is
//! shown as "Claude's opinion" and never hides, ignores, silences or lowers anything: it only places a message no
//! built-in family knows, and only lists itself beside a built-in verdict.

use super::run::Opinion;
use crate::diagnose::{pile_rank, CheckView, Counts, Pile, Verdict};
use crate::report::scrub::{scrub_for_claude, scrub_pattern_for_claude, strip_hidden, ScrubCtx, ARGUMENTS, UNREADABLE};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The file's name in `paths.state_dir`.
pub const FILE: &str = "claude-verdicts.json";
/// Most answers kept; the oldest `asked_s` go first.
pub const MAX_KEPT: usize = 500;
/// A bigger file is not read (it is set aside as damaged).
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_KEY_CHARS: usize = 1200;

/// The key an answer is stored under: each half of the group key (`source`, a unit separator, the normalised
/// message) goes through the scrubber for Claude, because the normalised message can still hold a home path or a name.
/// A message with nothing private in it keeps the key it always had, so an answer kept earlier is still found.
pub fn stored_key(group_key: &str, ctx: &ScrubCtx) -> String {
    let joined = match group_key.split_once('\u{1f}') {
        Some((source, rest)) => format!("{}\u{1f}{}", scrub_for_claude(source, ctx), scrub_pattern_for_claude(source, rest, ctx)),
        None => scrub_pattern_for_claude("", group_key, ctx),
    };
    let (clean, _) = strip_hidden(&joined);
    clean.chars().filter(|c| *c == '\u{1f}' || !c.is_control()).collect()
}

/// Where an answer is kept: the stored key, and the mark of the message it stands for. Two messages may differ only in
/// what the scrubber takes out (a reason behind a path); their marks tell them apart. An answer from before there were
/// marks has an empty one.
type Slot = (String, String);

/// The mark of a message: a salted hash of its raw group key, in which numbers are `<n>` already. A word with letters
/// around its numbers (`kx<n>zz<n>`) is a code that changes from one time to the next, so it does not count.
fn mark_of(group_key: &str, salt: &str) -> String {
    use sha2::{Digest, Sha256};
    static CODE: OnceLock<regex::Regex> = OnceLock::new();
    let code = CODE.get_or_init(|| regex::Regex::new(r"\w*(?:<(?:n|hex|id)>\w+)+(?:<(?:n|hex|id)>)?").expect("fixed pattern"));
    let mut h = Sha256::new();
    h.update(salt.as_bytes());
    h.update([0u8]);
    h.update(code.replace_all(group_key, "<id>").as_bytes());
    h.finalize()[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// A salt or a mark as this program writes them; anything else in the file is not used.
fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// What is written: the same fields as an `Opinion` (its `key` is the stored key), without `remembered`.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    key: String,
    #[serde(default)]
    mark: String,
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
    /// Random, made once per file: the marks in it are hashed with it.
    #[serde(default)]
    salt: String,
    answers: Vec<Stored>,
}

fn text_ok(s: &str, max: usize) -> Option<String> {
    let (clean, _) = strip_hidden(s);
    let t: String = clean.chars().filter(|c| !c.is_control() || *c == '\n').collect();
    let t = t.trim().to_string();
    (!t.is_empty() && t.chars().count() <= max).then_some(t)
}

/// A stored answer that is well-formed (the file is untrusted): known verdict and sureness words, capped plain text.
fn checked(s: Stored) -> Option<(Slot, Opinion)> {
    if !["attention", "look", "harmless", "unsure"].contains(&s.verdict.as_str()) || !["high", "medium", "low"].contains(&s.sure.as_str()) || s.steps.len() > 5 {
        return None;
    }
    if s.key.is_empty() || s.key.chars().count() > MAX_KEY_CHARS || s.key.chars().any(|c| c.is_control() && c != '\u{1f}') || !(s.mark.is_empty() || is_hex(&s.mark, 16)) {
        return None;
    }
    let what = text_ok(&s.what, 600)?;
    let impact = text_ok(&s.impact, 600)?;
    let steps = s.steps.iter().map(|x| text_ok(x, 400)).collect::<Option<Vec<String>>>()?;
    let op = Opinion { key: s.key.clone(), verdict: s.verdict, what, impact, steps, sure: s.sure, asked_s: s.asked_s, remembered: false };
    Some(((s.key, s.mark), op))
}

fn trimmed(map: &mut BTreeMap<Slot, Opinion>, protect: &[Slot]) {
    if map.len() <= MAX_KEPT {
        return;
    }
    // Old answers go first, oldest first; the answers just kept only if nothing else is left to drop.
    let mut order: Vec<(bool, i64, Slot)> = map.iter().map(|(k, o)| (protect.contains(k), o.asked_s, k.clone())).collect();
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

/// The remembered answers: `(stored key, mark) → opinion`, and where they live. The data lock is held only to read or swap
/// the map, never across the file write; `write_gate` keeps two writes in order.
pub struct Remembered {
    map: Mutex<BTreeMap<Slot, Opinion>>,
    salt: String,
    path: PathBuf,
    note: Mutex<Option<String>>,
    write_gate: Mutex<()>,
}

impl Remembered {
    /// Missing → empty. A file that is not a plain owner-only file of ours is not read (empty, said plainly); a
    /// damaged or oversized one is set aside as `.bad`. Never fails and never panics.
    pub fn open(path: PathBuf) -> Remembered {
        let (map, salt, note) = Self::load(&path);
        let salt = Some(salt).filter(|s| is_hex(s, 32)).unwrap_or_else(crate::hub::random_hex);
        Remembered { map: Mutex::new(map), salt, path, note: Mutex::new(note), write_gate: Mutex::new(()) }
    }

    /// The answers in the file, its salt, and what to tell the owner.
    fn load(path: &Path) -> (BTreeMap<Slot, Opinion>, String, Option<String>) {
        let none = |note: Option<&str>| (BTreeMap::new(), String::new(), note.map(String::from));
        let md = match std::fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return none(None),
            Err(_) => return none(Some("Claude's remembered answers could not be read, so none are shown.")),
        };
        if !md.file_type().is_file() {
            return none(Some("The file of Claude's remembered answers is not a plain file, so it was not read and none are shown."));
        }
        if md.uid() != me() || md.mode() & 0o077 != 0 || md.nlink() > 1 {
            return none(Some("The file of Claude's remembered answers was not private to you, so it was not read and none are shown."));
        }
        let set_aside = |why: &str| {
            let _ = std::fs::rename(path, bad_name(path));
            none(Some(why))
        };
        if md.len() > MAX_FILE_BYTES {
            return set_aside("The file of Claude's remembered answers was far too large, so it was set aside and none are shown.");
        }
        use std::io::Read;
        let mut text = Vec::new();
        let read = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path).and_then(|f| f.take(MAX_FILE_BYTES + 1).read_to_end(&mut text));
        if read.is_err() || text.len() as u64 > MAX_FILE_BYTES {
            return none(Some("Claude's remembered answers could not be read, so none are shown."));
        }
        let Ok(doc) = serde_json::from_slice::<Doc>(&text) else {
            return set_aside("The file of Claude's remembered answers was damaged, so it was set aside and none are shown.");
        };
        if doc.version != 1 {
            return set_aside("The file of Claude's remembered answers is from a different version, so it was set aside and none are shown.");
        }
        let mut map: BTreeMap<Slot, Opinion> = doc.answers.into_iter().take(MAX_KEPT * 2).filter_map(checked).collect();
        trimmed(&mut map, &[]);
        (map, doc.salt, None)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<Slot, Opinion>> {
        self.map.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Where the answer for a message is kept, or `None` when two different messages could share it: when its key is
    /// too long to keep whole, and for a command whose arguments were taken out. A message that could not be read has
    /// no answer either.
    fn slot(&self, group_key: &str, ctx: &ScrubCtx) -> Option<Slot> {
        let k = stored_key(group_key, ctx);
        (k.chars().count() <= MAX_KEY_CHARS && !k.contains(ARGUMENTS) && !k.contains(UNREADABLE)).then(|| (k, mark_of(group_key, &self.salt)))
    }

    /// What to tell the owner when the file could not be used (None when all is well).
    pub fn note(&self) -> Option<String> {
        self.note.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Writes `next` and, only if that worked, makes it the kept set.
    fn commit(&self, next: BTreeMap<Slot, Opinion>) -> io::Result<()> {
        let doc = Doc {
            version: 1,
            salt: self.salt.clone(),
            answers: next.iter().map(|((key, mark), o)| Stored { key: key.clone(), mark: mark.clone(), verdict: o.verdict.clone(), what: o.what.clone(), impact: o.impact.clone(), steps: o.steps.clone(), sure: o.sure.clone(), asked_s: o.asked_s }).collect(),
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
        let mut kept: Vec<Slot> = Vec::new();
        for o in opinions {
            let Some(slot) = self.slot(&o.key, ctx) else { continue };
            // Only a newer answer replaces an older one.
            if next.get(&slot).is_some_and(|old| old.asked_s > o.asked_s) {
                continue;
            }
            let s = Stored { key: slot.0.clone(), mark: slot.1.clone(), verdict: o.verdict.clone(), what: o.what.clone(), impact: o.impact.clone(), steps: o.steps.clone(), sure: o.sure.clone(), asked_s: o.asked_s };
            if let Some((_, mut op)) = checked(s) {
                op.remembered = false;
                // One from before there were marks goes: this answer is about the message it could stand for.
                next.remove(&(slot.0.clone(), String::new()));
                kept.push(slot.clone());
                next.insert(slot, op);
            }
        }
        trimmed(&mut next, &kept);
        self.commit(next)
    }

    /// The answer for a group (by its raw key), marked `remembered`, with `key` the raw key it was asked about.
    pub fn get(&self, group_key: &str, ctx: &ScrubCtx) -> Option<Opinion> {
        let slot = self.slot(group_key, ctx)?;
        // An answer from before there were marks counts only when its key is the whole message: nothing was taken out.
        let old = (slot.0 == group_key).then(|| (slot.0.clone(), String::new()));
        let mut o = {
            let map = self.lock();
            map.get(&slot).or_else(|| map.get(&old?)).cloned()?
        };
        o.remembered = true;
        o.key = group_key.to_string();
        Some(o)
    }

    /// Forgets the answer for a group; whether there was one.
    pub fn forget(&self, group_key: &str, ctx: &ScrubCtx) -> io::Result<bool> {
        let _gate = self.write_gate.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = self.lock().clone();
        let Some(slot) = self.slot(group_key, ctx) else { return Ok(false) };
        let old = next.remove(&(slot.0.clone(), String::new()));
        if next.remove(&slot).or(old).is_none() {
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
