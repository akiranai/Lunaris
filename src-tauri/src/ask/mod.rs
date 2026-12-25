//! Ask Claude (version 7): the question's preview, kept under a one-use, versioned token, so that what is sent is
//! exactly the text the owner saw. Nothing here runs anything or sends anything.

pub mod probe;
pub mod question;
pub mod remember;
pub mod run;

#[cfg(test)]
mod private_tests;
#[cfg(test)]
mod probe_tests;
#[cfg(test)]
mod question_tests;
#[cfg(test)]
mod remember_tests;
#[cfg(test)]
mod run_tests;

use crate::report::scrub::{ScrubCtx, Segment};
pub use question::{compose, plain_title, qgroups, split_for_send, tick_title, tick_titles, QGroup, Question, MAX_CHARS, MAX_GROUPS};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    pub index: usize,
    pub title: String,
    pub included: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AskPreview {
    pub token: String,
    pub version: u32,
    pub text: String,
    pub segments: Vec<Segment>,
    pub parts: Vec<Part>,
    pub instructions: String,
    /// Finding ids left for a second send.
    pub rest: Vec<String>,
    /// Said plainly when groups of one problem too large for a send are left out (they are not offered again).
    pub left_out: Option<String>,
}

/// A send that may start: the exact text shown, the included groups' keys in "Group n" order, and its stop flag.
pub struct Pending {
    pub text: String,
    pub keys: Vec<String>,
    pub cancel: Arc<AtomicBool>,
}

/// How many previews are kept at once; a newer one pushes out the oldest.
const KEEP: usize = 4;
/// How long a preview may be sent, in seconds.
const LIFE_S: i64 = 600;
/// A clock that moved back by more than this ends a preview too.
const BACK_S: i64 = 60;

/// Said by every command that would send something while Lunaris has not proven that Claude runs with nothing attached.
pub const NOT_AVAILABLE: &str = "Ask Claude is not available in this version.";

/// The first line of every command that could send anything, make a preview or run Claude: refuses before any store
/// or runner is touched while `proven` is false. Callers pass `run::ASK_PROVEN`; tests pass their own value.
pub fn gate(proven: bool) -> Result<(), String> {
    if proven {
        Ok(())
    } else {
        Err(NOT_AVAILABLE.to_string())
    }
}

pub const CHANGED: &str = "The text changed; look at it again.";
pub const GONE: &str = "This question is no longer open. Ask again to see it.";
pub const NONE_TICKED: &str = "Tick at least one group to send.";
pub const BAD_INDEX: &str = "That group is not part of this question. Open the question again.";
/// Said (internally) when Send comes for a preview whose wait was already stopped before the send started; the window
/// shows the plain "Stopped" outcome for it.
pub const STOPPED_BEFORE: &str = "Stopped before anything was sent.";
/// Said when the background task of a send stopped unexpectedly: it may have stopped after the text left.
pub const SEND_UNKNOWN: &str = "Something went wrong inside Lunaris while asking Claude; Lunaris cannot tell whether your text was sent. Nothing was kept.";
/// Said when Send is pressed while another question is still with Claude.
pub const BUSY: &str = "Claude is still answering another question. Wait for it, or stop waiting first.";

struct Entry {
    token: String,
    version: u32,
    born_s: i64,
    q: Question,
    ctx: ScrubCtx,
    instructions: String,
    rest: Vec<String>,
    left_out: Option<String>,
    included: Vec<bool>,
    text: String,
    segments: Vec<Segment>,
    /// Stop was pressed (or the dialog closed) before this preview's send started: it may never be sent.
    stopped: bool,
    /// Send was pressed for this text and nothing of it was sent, because Claude Code starts with these new names of
    /// its own. From then on the text cannot change, and only "Allow and send" for exactly these names sends it.
    offer: Option<probe::Own>,
}

/// A send that is running: its stop flag, and the preview it came from (kept for `hold`).
struct Sending {
    flag: Arc<AtomicBool>,
    entry: Entry,
}

impl Entry {
    fn expired(&self, now_s: i64) -> bool {
        let age = now_s.saturating_sub(self.born_s);
        !(-BACK_S..LIFE_S).contains(&age)
    }

    fn view(&self) -> AskPreview {
        AskPreview {
            token: self.token.clone(),
            version: self.version,
            text: self.text.clone(),
            segments: self.segments.clone(),
            parts: tick_titles(&self.q.groups, &self.ctx).into_iter().enumerate().map(|(index, title)| Part { index, title, included: self.included.get(index).copied().unwrap_or(false) }).collect(),
            instructions: self.instructions.clone(),
            rest: self.rest.clone(),
            left_out: self.left_out.clone(),
        }
    }

    fn keys(&self) -> Vec<String> {
        self.q.groups.iter().zip(&self.included).filter(|(_, &on)| on).map(|(g, _)| g.key.clone()).collect()
    }
}

#[derive(Default)]
struct Inner {
    previews: Vec<Entry>,
    running: HashMap<String, Sending>,
    made: u64,
}

/// Previews waiting for Send (≤ 4, 10 minutes each) and the stop flags of sends that are running. Its lock is held
/// only for bookkeeping: the text is composed outside it.
#[derive(Default)]
pub struct AskStore {
    inner: Mutex<Inner>,
}

fn joined(segs: &[Segment]) -> String {
    segs.iter().map(|s| s.text.as_str()).collect()
}

/// A token no earlier preview had: a counter that only grows, and random digits so it cannot be guessed.
fn new_token(n: u64) -> String {
    let random = crate::procs::random_id().unwrap_or_else(|| {
        use std::hash::{BuildHasher, Hasher};
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(n);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        format!("{:016x}", h.finish())
    });
    format!("{n}-{random}")
}

impl AskStore {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A new preview with every group ticked, version 1. The question is cut to one send first (groups past it are
    /// added to `rest`), so the preview never shows more or less than what would be sent.
    pub fn preview(&self, q: Question, rest: Vec<String>, ctx: ScrubCtx, instructions: &str, now_s: i64) -> AskPreview {
        let Question { groups, distro, kernel } = q;
        let (first, more) = split_for_send(groups, &ctx);
        // The second send never holds a finding of this one (that would send its groups twice): a finding too large
        // for one send keeps only what fits.
        let sent: Vec<&String> = first.iter().map(|g| &g.finding_id).collect();
        let mut rest: Vec<String> = rest.into_iter().filter(|id| !sent.contains(&id)).collect();
        let left_out = match more.iter().filter(|g| sent.contains(&&g.finding_id)).count() {
            0 => None,
            1 => Some("1 more group of this problem is left out.".to_string()),
            n => Some(format!("{n} more groups of this problem are left out.")),
        };
        for g in more {
            if !sent.contains(&&g.finding_id) && !rest.contains(&g.finding_id) {
                rest.push(g.finding_id);
            }
        }
        let q = Question { groups: first, distro, kernel };
        let included = vec![true; q.groups.len()];
        let segments = compose(&q, &included, &ctx);
        let text = joined(&segments);
        let mut inner = self.lock();
        inner.previews.retain(|e| !e.expired(now_s));
        while inner.previews.len() >= KEEP {
            inner.previews.remove(0);
        }
        inner.made += 1;
        let token = new_token(inner.made);
        let e = Entry { token, version: 1, born_s: now_s, q, ctx, instructions: instructions.to_string(), rest, left_out, included, text, segments, stopped: false, offer: None };
        let view = e.view();
        inner.previews.push(e);
        view
    }

    /// The preview with only the groups at `included` (indexes into its parts) ticked, version + 1. Every call ends
    /// the version shown before it, also one that fails: none ticked or an index that is not there is an error and
    /// leaves nothing that can be sent until a good selection is made.
    ///
    /// For the window (Task 9): after ANY failed `reselect`, the text on screen can no longer be sent. The window
    /// must not leave it showing: it clears the text and disables Send, and either asks for a fresh preview (a new
    /// `preview` call) or lets the owner tick again (a successful `reselect` shows the new text and version).
    pub fn reselect(&self, token: &str, included: &[usize], now_s: i64) -> Result<AskPreview, String> {
        let (q, ctx, version) = {
            let mut inner = self.lock();
            let e = Self::open(&mut inner, token, now_s)?;
            // Sent once and waiting for "Allow and send": this text stays as it was confirmed.
            if e.offer.is_some() {
                return Err(GONE.to_string());
            }
            let next = e.version.checked_add(1).ok_or(CHANGED)?;
            // The text on screen stops being sendable now, whatever follows.
            e.version = next;
            e.included = vec![false; e.q.groups.len()];
            e.text.clear();
            e.segments.clear();
            (e.q.clone(), e.ctx.clone(), next)
        };
        let mut mask = vec![false; q.groups.len()];
        for &i in included {
            *mask.get_mut(i).ok_or(BAD_INDEX)? = true;
        }
        if !mask.contains(&true) {
            return Err(NONE_TICKED.to_string());
        }
        let segments = compose(&q, &mask, &ctx);
        let text = joined(&segments);
        let mut inner = self.lock();
        let e = Self::open(&mut inner, token, now_s)?;
        if e.version != version {
            return Err(CHANGED.to_string());
        }
        e.included = mask;
        e.text = text;
        e.segments = segments;
        Ok(e.view())
    }

    /// The open, unexpired preview for `token` (an expired one is dropped).
    fn open<'a>(inner: &'a mut Inner, token: &str, now_s: i64) -> Result<&'a mut Entry, String> {
        let i = inner.previews.iter().position(|e| e.token == token).ok_or(GONE)?;
        if inner.previews[i].expired(now_s) {
            inner.previews.remove(i);
            return Err(GONE.to_string());
        }
        Ok(&mut inner.previews[i])
    }

    /// The text of `version` exactly as it was shown, once: the preview is gone afterwards and a stop flag is kept
    /// under the token until `finish`. Tests only: the app takes with `take_alone`.
    #[cfg(test)]
    pub fn take(&self, token: &str, version: u32, now_s: i64) -> Result<Pending, String> {
        Self::take_in(&mut self.lock(), token, version, None, now_s)
    }

    /// `take`, refused with `BUSY` (the preview left as it is) while another send is still running. Checked and
    /// taken under one lock, so two Sends pressed at once cannot both start. `allow` is what the window named beside
    /// "Allow and send" (None for a plain Send): a preview held for an answer is taken only with exactly the names it
    /// is held for, and any other preview only without.
    pub fn take_alone(&self, token: &str, version: u32, allow: Option<&probe::Own>, now_s: i64) -> Result<Pending, String> {
        let mut inner = self.lock();
        if !inner.running.is_empty() {
            return Err(BUSY.to_string());
        }
        Self::take_in(&mut inner, token, version, allow, now_s)
    }

    fn take_in(inner: &mut Inner, token: &str, version: u32, allow: Option<&probe::Own>, now_s: i64) -> Result<Pending, String> {
        let e = Self::open(inner, token, now_s)?;
        if e.stopped {
            inner.previews.retain(|e| e.token != token);
            return Err(STOPPED_BEFORE.to_string());
        }
        if e.version != version {
            return Err(CHANGED.to_string());
        }
        if e.offer.as_ref() != allow {
            return Err(GONE.to_string());
        }
        if !e.included.contains(&true) || e.text.is_empty() {
            return Err(NONE_TICKED.to_string());
        }
        let i = inner.previews.iter().position(|e| e.token == token).ok_or(GONE)?;
        let e = inner.previews.remove(i);
        let cancel = Arc::new(AtomicBool::new(false));
        let pending = Pending { text: e.text.clone(), keys: e.keys(), cancel: cancel.clone() };
        inner.running.insert(token.to_string(), Sending { flag: cancel, entry: e });
        Ok(pending)
    }

    /// Asks the running send under `token` to stop; false when none is running. A stop that comes before the send has
    /// started (the window's Stop or close racing its own Send) marks that preview instead, so a later Send with its
    /// token is refused (`STOPPED_BEFORE`) and nothing is run.
    pub fn cancel(&self, token: &str) -> bool {
        let mut inner = self.lock();
        if let Some(s) = inner.running.get(token) {
            s.flag.store(true, Ordering::SeqCst);
            return true;
        }
        if let Some(e) = inner.previews.iter_mut().find(|e| e.token == token) {
            e.stopped = true;
        }
        false
    }

    /// Whether a send is running.
    pub fn busy(&self) -> bool {
        !self.lock().running.is_empty()
    }

    /// Lunaris is leaving: every running send is stopped (its child has a process group of its own and would go on
    /// without its time limit), and `limit` at most is waited until it is.
    pub fn stop_all(&self, limit: std::time::Duration) {
        for s in self.lock().running.values() {
            s.flag.store(true, Ordering::SeqCst);
        }
        let since = std::time::Instant::now();
        while self.busy() && since.elapsed() < limit {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// The preview was closed without sending: its token stops working.
    pub fn close(&self, token: &str) {
        self.lock().previews.retain(|e| e.token != token);
    }

    /// Ends the send under `token` and says whether it was stopped: the stop flag is read and the send removed under
    /// the one lock `cancel` also takes, so a Stop either lands before this (and is seen) or finds nothing running
    /// (and sets nothing). Nothing is kept for a send this returns true for.
    pub fn end_send(&self, token: &str, flag: &AtomicBool) -> bool {
        let mut inner = self.lock();
        let stopped = flag.load(Ordering::SeqCst);
        inner.running.remove(token);
        stopped
    }

    /// `end_send` for a send that sent nothing because of the new names `own`: unless it was stopped, its preview is
    /// put back unchanged (same text, same version, same ten minutes), waiting for "Allow and send".
    pub fn hold(&self, token: &str, flag: &AtomicBool, own: probe::Own) -> bool {
        let mut inner = self.lock();
        let stopped = flag.load(Ordering::SeqCst);
        if let Some(mut s) = inner.running.remove(token).filter(|_| !stopped) {
            s.entry.offer = Some(own);
            while inner.previews.len() >= KEEP {
                inner.previews.remove(0);
            }
            inner.previews.push(s.entry);
        }
        stopped
    }

    /// The send under `token` ended (answered, failed, stopped or panicked); nothing when it was already ended.
    pub fn finish(&self, token: &str) {
        self.lock().running.remove(token);
    }
}

/// One Send, start to end: takes the version on screen (once: the token is spent, and refused while another send
/// runs), gets the private room (`room`, called only now; if it fails nothing is run and `ROOM_FAILED` is said), then
/// `run::ask_checked` (with `enabled` off nothing is run; else the installed version, the probe when that version has
/// no stored pass in `probed`, and only then the preview's exact bytes, each with the full 90-second limit), frees the
/// stop flag, and remembers the opinions only when Claude answered and the owner did not stop the wait meanwhile (a
/// stopped wait throws the answer away). No lock is held while Claude runs or while a file is written.
///
/// When only new names of Claude Code's own stood in the way (`new_own`), nothing of the text was sent and the preview
/// is held: pressing "Allow and send" calls this again with those names as `allow`. They are written down, and then
/// the same text goes the same way (the test counts, now that its names are allowed).
#[allow(clippy::too_many_arguments)]
pub fn ask_send_with(
    runner: &dyn crate::runner::Runner,
    store: &AskStore,
    rem: &remember::Remembered,
    probed: &probe::Probed,
    claude: Option<&std::path::Path>,
    room: &dyn Fn() -> std::io::Result<std::path::PathBuf>,
    token: &str,
    version: u32,
    allow: Option<&probe::Own>,
    ctx: &ScrubCtx,
    now_s: i64,
    enabled: bool,
    phase: &dyn Fn(&'static str),
) -> Result<run::AskOutcome, String> {
    let pending = match store.take_alone(token, version, allow, now_s) {
        // Stopped before it started: nothing runs, and it reads as a stop.
        Err(e) if e == STOPPED_BEFORE => return Ok(run::said("cancelled")),
        other => other?,
    };
    // However this send ends (a panic included), its "still answering" mark goes with it. On the normal path
    // `end_send` below has already removed it and this removes nothing (the token is never used again).
    struct Running<'a>(&'a AskStore, &'a str);
    impl Drop for Running<'_> {
        fn drop(&mut self) {
            self.0.finish(self.1);
        }
    }
    let _running = Running(store, token);
    // The names were checked against the held preview just above; without a note of them nothing is sent.
    if let Some(own) = allow.filter(|_| enabled) {
        if probed.allow(own).is_err() {
            return Ok(run::outcome("not_sent", run::NOT_KEPT.to_string()));
        }
    }
    let out = match room() {
        Ok(room) => run::ask_checked(runner, claude, &room, &pending, probed, now_s, run::TIMEOUT, enabled, phase),
        Err(_) => run::outcome("failed", run::ROOM_FAILED.to_string()),
    };
    // The last moment a Stop counts: after this, `cancel` finds nothing running, so the answer below is kept only
    // for a send that was not stopped.
    let stopped = match &out.tested {
        Some(t) if !t.own.is_empty() => store.hold(token, &pending.cancel, t.own.clone()),
        _ => store.end_send(token, &pending.cancel),
    };
    if stopped {
        return Ok(run::said("cancelled"));
    }
    let mut out = out;
    if out.state == "answered" && rem.keep(&out.opinions, ctx).is_err() {
        out.message = "Claude answered. Lunaris could not keep the answer for next time.".to_string();
    }
    Ok(out)
}

/// The kernel version from the text of `/proc/sys/kernel/osrelease`: trimmed, at most 60 characters, no control
/// characters; anything else is not passed on.
pub fn kernel_release(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty() && t.chars().count() <= 60 && !t.chars().any(char::is_control)).then(|| t.to_string())
}

/// This system's kernel version (None when it cannot be read or looks odd).
pub fn kernel_of_system() -> Option<String> {
    use std::io::Read;
    let mut s = String::new();
    std::fs::File::open("/proc/sys/kernel/osrelease").ok()?.take(256).read_to_string(&mut s).ok()?;
    kernel_release(&s)
}

#[cfg(test)]
mod tests {
    use super::remember::{Remembered, FILE};
    use super::run::{AskOutcome, SYSTEM_PROMPT};
    use super::*;
    use crate::runner::FakeRunner;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    const NOW: i64 = 1_796_860_800 + 18 * 3600;
    const INIT_CLEAN: &str = include_str!("../../tests/fixtures/claude/init-clean.jsonl");
    /// The build-time switch, on (tests pose it; the shipped value is `run::ASK_PROVEN`).
    const ON: bool = true;
    /// What the made-up `--version` says: the version the made-up fixtures carry.
    const VERSION_OUT: &[u8] = b"0.0.0-example (Claude Code)\n";
    const CLAUDE: &str = "/opt/example/bin/claude";

    fn maren() -> ScrubCtx {
        ScrubCtx::new(Path::new("/home/maren"), &["maren", "Maren"], &["lumen-desk"])
    }

    fn one_group() -> Question {
        let line = "frobnication queue stalled after 3 retries";
        let g = QGroup {
            key: "example-widgetd\u{1f}frobnication queue stalled".to_string(),
            finding_id: "u1".to_string(),
            title: String::new(),
            source: "example-widgetd".to_string(),
            norm: crate::logs::normalize(line),
            samples: vec![line.to_string()],
            count: 2,
            timing: "twice today".to_string(),
        };
        Question { groups: vec![g], distro: Some("Example Linux".to_string()), kernel: Some("6.18.1-example-1".to_string()) }
    }

    /// A clean stream holding one valid answer for group 1.
    fn one_answer() -> Vec<u8> {
        let reply = serde_json::json!({"answers":[{"group":1,"verdict":"look","what":"A made-up service gave up.","impact":"Widgets wait.","steps":["Restart it with `systemctl --user restart example-widgetd.service`."],"sure":"medium"}]});
        let r = serde_json::json!({"type":"result","subtype":"success","is_error":false,"num_turns":1,"permission_denials":[],"result":reply.to_string(),"session_id":"00000000-0000-4000-8000-000000000000","usage":{"input_tokens":1,"output_tokens":1,"server_tool_use":{"web_search_requests":0,"web_fetch_requests":0}},"modelUsage":{"example-model":{"inputTokens":1,"outputTokens":1}}});
        format!("{INIT_CLEAN}{r}\n").into_bytes()
    }

    struct Bench {
        _d: tempfile::TempDir,
        room: PathBuf,
        rem: Remembered,
        probed: super::probe::Probed,
        store: AskStore,
    }

    fn bench() -> Bench {
        let d = tempfile::tempdir().unwrap();
        let room = d.path().join("room");
        std::fs::create_dir(&room).unwrap();
        std::fs::set_permissions(&room, std::fs::Permissions::from_mode(0o700)).unwrap();
        let rem = Remembered::open(d.path().join(FILE));
        // That version already passed the probe: these tests are about the send itself (probe_tests.rs covers the probe).
        let probed = super::probe::Probed::open(d.path().join(super::probe::FILE));
        probed.remember("0.0.0-example", NOW).unwrap();
        Bench { _d: d, room, rem, probed, store: AskStore::default() }
    }

    /// A runner answering `--version` and every question with `answer`.
    fn runner_with(answer: &[u8]) -> FakeRunner {
        FakeRunner::new().reply(&[CLAUDE, "--version"], 0, VERSION_OUT, b"").reply(&[CLAUDE], 0, answer, b"")
    }

    /// The questions handed to the runner (not the `--version` calls).
    fn questions(r: &FakeRunner) -> Vec<Vec<u8>> {
        r.inputs().into_iter().filter(|(argv, ..)| argv.get(1).map(String::as_str) != Some("--version")).map(|(_, input, _)| input).collect()
    }

    fn send(b: &Bench, runner: &FakeRunner, token: &str, version: u32) -> Result<AskOutcome, String> {
        let room = b.room.clone();
        ask_send_with(runner, &b.store, &b.rem, &b.probed, Some(Path::new(CLAUDE)), &move || Ok(room.clone()), token, version, None, &maren(), NOW, ON, &|_| {})
    }

    #[test]
    fn send_keeps_answers_and_spends_the_token() {
        let b = bench();
        let p = b.store.preview(one_group(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
        let runner = runner_with(&one_answer());
        let out = send(&b, &runner, &p.token, p.version).unwrap();
        assert_eq!(out.state, "answered");
        assert_eq!(out.opinions.len(), 1);
        assert_eq!(b.rem.count(), 1);
        // The bytes given to Claude are the preview's bytes, once (the version had passed the probe: no probe).
        assert_eq!(questions(&runner), vec![p.text.as_bytes().to_vec()]);
        // The same token again: refused, and nothing more is run.
        let ran = runner.calls().len();
        assert!(send(&b, &runner, &p.token, p.version).is_err());
        assert_eq!(runner.calls().len(), ran);
        // The send's stop flag is gone: nothing is left running.
        assert!(!b.store.cancel(&p.token));
    }

    #[test]
    fn a_stale_version_sends_nothing() {
        let b = bench();
        let p = b.store.preview(one_group(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
        let runner = runner_with(&one_answer());
        assert_eq!(send(&b, &runner, &p.token, p.version + 1).err().as_deref(), Some(CHANGED));
        assert!(runner.calls().is_empty());
        assert_eq!(b.rem.count(), 0);
    }

    #[test]
    fn a_second_send_while_one_runs_is_refused() {
        let b = bench();
        let p1 = b.store.preview(one_group(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
        let p2 = b.store.preview(one_group(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
        // The first send is taken and still running.
        let running = b.store.take_alone(&p1.token, p1.version, None, NOW).unwrap();
        let runner = runner_with(&one_answer());
        assert_eq!(send(&b, &runner, &p2.token, p2.version).err().as_deref(), Some(BUSY));
        assert!(runner.calls().is_empty());
        // The refused preview is still there to send once the first one ends.
        drop(running);
        b.store.finish(&p1.token);
        assert_eq!(send(&b, &runner, &p2.token, p2.version).unwrap().state, "answered");
    }

    #[test]
    fn a_stopped_send_keeps_nothing() {
        // The flag is set while the child runs and the answer still arrives: it is thrown away.
        struct StopThenAnswer(FakeRunner);
        impl crate::runner::Runner for StopThenAnswer {
            fn run(&self, argv: &[String]) -> std::io::Result<crate::runner::Output> {
                self.0.run(argv)
            }
            fn run_with(&self, argv: &[String], opts: &crate::runner::RunOpts) -> std::io::Result<crate::runner::Output> {
                opts.cancel.unwrap().store(true, Ordering::SeqCst);
                self.0.run_with(argv, opts)
            }
            fn stream(&self, argv: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
                self.0.stream(argv)
            }
        }
        let b = bench();
        let p = b.store.preview(one_group(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
        let room = b.room.clone();
        let runner = StopThenAnswer(runner_with(&one_answer()));
        let out = ask_send_with(&runner, &b.store, &b.rem, &b.probed, Some(Path::new(CLAUDE)), &move || Ok(room.clone()), &p.token, p.version, None, &maren(), NOW, ON, &|_| {}).unwrap();
        assert_eq!(out.state, "cancelled");
        assert!(out.opinions.is_empty());
        assert_eq!(b.rem.count(), 0);
        assert!(questions(&runner.0).is_empty(), "stopped before the owner's run: the question never reached a program");
    }

    #[test]
    fn a_stop_after_the_child_ended_still_keeps_nothing() {
        // The child has exited and its answer is read; Stop (or closing the dialog) arrives before it is kept.
        struct AnswerThenStop(FakeRunner);
        impl crate::runner::Runner for AnswerThenStop {
            fn run(&self, argv: &[String]) -> std::io::Result<crate::runner::Output> {
                self.0.run(argv)
            }
            fn run_with(&self, argv: &[String], opts: &crate::runner::RunOpts) -> std::io::Result<crate::runner::Output> {
                let out = self.0.run_with(argv, opts);
                // After the question itself (not after `--version`).
                if argv.get(1).map(String::as_str) != Some("--version") {
                    opts.cancel.unwrap().store(true, Ordering::SeqCst);
                }
                out
            }
            fn stream(&self, argv: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
                self.0.stream(argv)
            }
        }
        let b = bench();
        let p = b.store.preview(one_group(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
        let room = b.room.clone();
        let runner = AnswerThenStop(runner_with(&one_answer()));
        let out = ask_send_with(&runner, &b.store, &b.rem, &b.probed, Some(Path::new(CLAUDE)), &move || Ok(room.clone()), &p.token, p.version, None, &maren(), NOW, ON, &|_| {}).unwrap();
        assert_eq!(out.state, "cancelled");
        assert!(out.opinions.is_empty());
        assert_eq!(b.rem.count(), 0, "a stopped send never stores anything");
    }

    #[test]
    fn once_a_send_is_ended_a_late_stop_changes_nothing() {
        let b = bench();
        let p = b.store.preview(one_group(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
        let pending = b.store.take_alone(&p.token, p.version, None, NOW).unwrap();
        assert!(b.store.cancel(&p.token));
        assert!(b.store.end_send(&p.token, &pending.cancel), "the stop is seen when the send ends");
        // Ended: Stop finds nothing to stop, so no flag can be set between ending and keeping.
        assert!(!b.store.cancel(&p.token));
        let fresh = AtomicBool::new(false);
        assert!(!b.store.end_send(&p.token, &fresh));
    }

    #[test]
    fn a_room_that_cannot_be_made_runs_nothing() {
        let b = bench();
        let p = b.store.preview(one_group(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
        let runner = runner_with(&one_answer());
        let out = ask_send_with(&runner, &b.store, &b.rem, &b.probed, Some(Path::new(CLAUDE)), &|| Err(std::io::Error::other("no")), &p.token, p.version, None, &maren(), NOW, ON, &|_| {}).unwrap();
        assert_eq!((out.state, out.message.as_str()), ("failed", run::ROOM_FAILED));
        assert!(runner.calls().is_empty());
        assert_eq!(b.rem.count(), 0);
    }

    #[test]
    fn a_send_that_panics_does_not_leave_the_next_one_busy() {
        // Review M7: the "one send at a time" mark is cleared even when the send stops by a panic.
        let b = bench();
        let p = b.store.preview(one_group(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
        let runner = runner_with(&one_answer());
        let hit = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ask_send_with(&runner, &b.store, &b.rem, &b.probed, Some(Path::new(CLAUDE)), &|| panic!("made-up failure"), &p.token, p.version, None, &maren(), NOW, ON, &|_| {})
        }));
        assert!(hit.is_err());
        let next = b.store.preview(one_group(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
        let out = send(&b, &runner, &next.token, next.version).expect("not refused as busy");
        assert_eq!(out.state, "answered");
    }

    #[test]
    fn a_stop_before_the_send_started_runs_nothing() {
        // The window's Stop (or closing the dialog) reaches the backend before its own Send does.
        let b = bench();
        let p = b.store.preview(one_group(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
        assert!(!b.store.cancel(&p.token), "nothing was running");
        let runner = runner_with(&one_answer());
        let out = send(&b, &runner, &p.token, p.version).unwrap();
        assert_eq!((out.state, out.message.as_str()), ("cancelled", run::message_for("cancelled")));
        assert!(runner.calls().is_empty(), "not even the version was read");
        assert_eq!(b.rem.count(), 0);
        // The token is spent; nothing is left running.
        assert!(send(&b, &runner, &p.token, p.version).is_err());
        assert!(!b.store.cancel(&p.token));
        assert!(runner.calls().is_empty());
    }

    #[test]
    fn switched_off_at_build_time_nothing_is_run() {
        // With the build-time switch off, even a version with a stored pass gets nothing: refused before any run.
        let b = bench();
        let p = b.store.preview(one_group(), Vec::new(), maren(), SYSTEM_PROMPT, NOW);
        let room = b.room.clone();
        let runner = runner_with(&one_answer());
        let out = ask_send_with(&runner, &b.store, &b.rem, &b.probed, Some(Path::new(CLAUDE)), &move || Ok(room.clone()), &p.token, p.version, None, &maren(), NOW, false, &|_| {}).unwrap();
        assert_eq!((out.state, out.message.as_str()), ("not_sent", NOT_AVAILABLE));
        assert_eq!(b.rem.count(), 0);
        assert!(runner.calls().is_empty(), "claude was started");
        assert!(runner.inputs().is_empty(), "the question was given to a program");
    }
}
