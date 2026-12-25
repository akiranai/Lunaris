//! The commands of version 7 ("Is this error a problem?"): kept in a file of their own so `commands.rs` stays
//! easy to merge. Each is registered in `lib.rs`'s handler list (a test below checks that).

use crate::diagnose::facts::WithTimeout;
use crate::now_s;
use std::sync::Arc;
use std::time::Duration;
use tauri::State;

/// Longest one command of a check may run.
const CHECK_COMMAND_LIMIT: Duration = Duration::from_secs(20);
/// Most keys one "ignore" may carry: as many as the check lists of one program (its errors and its warnings).
const MAX_IGNORE_KEYS: usize = 1000;

/// Frees the check slot when the check ends, however it ends.
struct Slot<'a>(&'a crate::diagnose::CheckStore);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.end();
    }
}

/// "Check everything": reads the warnings and errors of `range`, sorts them into four piles and builds the cards.
/// Runs on a blocking task so the window never waits; one check at a time (worst case about 53 s: see
/// `diagnose::check`; the window waits quietly and asks again while another check holds the slot). Nothing here is elevated or changes
/// anything: it reads the log, small system files and the crash and service lists. Opening the Logs page and the
/// button call it; nothing runs it by itself.
#[tauri::command]
pub async fn diagnose_check(
    range: crate::logs::Range,
    shared: State<'_, Arc<crate::hub::Shared>>,
    store: State<'_, Arc<crate::diagnose::CheckStore>>,
    reader: State<'_, Arc<crate::health::Reader>>,
    remembered: State<'_, Arc<crate::ask::remember::Remembered>>,
) -> Result<crate::diagnose::CheckView, String> {
    // Clone what is needed out of the locks first; nothing below holds one.
    let ignored = shared.config.read().unwrap_or_else(|e| e.into_inner()).ignored_log_keys.clone();
    let home = shared.paths.home.clone();
    let scrub_home = home.clone();
    let remembered = remembered.inner().clone();
    let drives = reader.latest();
    let store = store.inner().clone();
    let id = store.begin().ok_or_else(|| "A check is already running.".to_string())?;
    let kept = store.clone();
    let done = tauri::async_runtime::spawn_blocking(move || {
        let _slot = Slot(&kept);
        let runner = WithTimeout { inner: &crate::runner::RealRunner, limit: CHECK_COMMAND_LIMIT };
        let now = now_s();
        let env = crate::diagnose::CheckEnv { usb_root: "/sys/bus/usb/devices".into(), mountinfo: "/proc/self/mountinfo".into(), block_root: "/sys/block".into(), drives, home, boot_s: crate::logs::boot_time_s(now) };
        let (mut view, findings) = crate::diagnose::check(&runner, &env, range, &ignored, now, &crate::timeutil::local_offset_s);
        view.check_id = id;
        attach_kept(crate::ask::run::ASK_PROVEN, &mut view, &remembered, &|| crate::report::scrub::ScrubCtx::from_system(&scrub_home));
        kept.keep(id, findings);
        view
    })
    .await;
    // The slot is freed by `Slot`'s drop, also when the task panics; freeing it again here could clear a newer check's flag.
    done.map_err(|e| format!("The check stopped: {e}"))
}

/// Lists Claude's kept answers beside the verdicts — only while Ask Claude is switched on (`proven`): while it is off,
/// an old file of answers surfaces nothing (no text, no pile moved). Read once per check, after it, and only when
/// something is kept.
fn attach_kept(proven: bool, view: &mut crate::diagnose::CheckView, rem: &crate::ask::remember::Remembered, ctx: &dyn Fn() -> crate::report::scrub::ScrubCtx) {
    if proven && rem.count() > 0 {
        crate::ask::remember::attach_opinions(view, rem, &ctx());
    }
}

fn few_enough(keys: &[String]) -> Result<(), String> {
    if keys.len() > MAX_IGNORE_KEYS {
        return Err("That is too many messages to ignore at once.".into());
    }
    Ok(())
}

/// Puts the messages of one finding (up to `MAX_IGNORE_KEYS`) on the ignore list. Each key is what the window got from the
/// check; it is saved like a single "Ignore this message".
#[tauri::command]
pub fn logs_ignore_many(keys: Vec<String>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<(), String> {
    few_enough(&keys)?;
    // One save for the whole list (it used to be one per key).
    crate::commands::change_ignored_many(&shared, &keys, true)
}

/// What the window learns about Ask Claude: whether it may be offered, why not, and how many answers are kept. (Whether
/// a probe runs is told during the send, by the `ask-phase` event: the status never learns the installed version.)
#[derive(serde::Serialize, Debug, PartialEq)]
pub struct AskStatus {
    pub available: bool,
    pub reason: Option<String>,
    pub remembered: usize,
    /// Said when the file of remembered answers could not be used.
    pub note: Option<String>,
    /// The names of Claude Code's own add-ons the owner allowed (Settings lists them, with a way back);
    /// none while Ask Claude is switched off.
    pub allowed: crate::ask::probe::Own,
}

/// Said in Settings while Ask Claude is switched off at build time.
pub const SWITCHED_OFF: &str = "Asking Claude about log messages Lunaris does not know is switched off in this version: its test of the installed Claude Code program showed something Lunaris does not accept yet.";

/// The status for given facts (so a test can pose `enabled = true` without any build flag). Runs nothing: it only
/// looks for the program on disk and reads what is held in memory. It never probes.
pub fn status_with(enabled: bool, claude_found: impl FnOnce() -> bool, rem: &crate::ask::remember::Remembered, allowed: crate::ask::probe::Own) -> AskStatus {
    let (available, reason) = if !enabled {
        (false, Some(SWITCHED_OFF.to_string()))
    } else if !claude_found() {
        (false, Some(crate::ask::run::message_for("missing").to_string()))
    } else {
        (true, None)
    };
    AskStatus { available, reason, remembered: rem.count(), note: rem.note(), allowed: if enabled { allowed } else { Default::default() } }
}

/// Whether Ask Claude may be offered. Looks nothing up while it is switched off; runs nothing and sends nothing, ever
/// (the probe runs only from `ask_send`, after the owner pressed Send).
#[tauri::command]
pub fn ask_status(shared: State<'_, Arc<crate::hub::Shared>>, rem: State<'_, Arc<crate::ask::remember::Remembered>>, probed: State<'_, Arc<crate::ask::probe::Probed>>) -> AskStatus {
    let home = shared.paths.home.clone();
    status_with(crate::ask::run::ASK_PROVEN, || crate::ask::run::find_claude(std::env::var_os("PATH").as_deref(), &home).is_some(), &rem, probed.allowed())
}

/// Forgets Claude's remembered answer for one group (its key as the check gave it). Works whether or not Ask Claude is
/// switched on: the owner can always remove what is kept.
#[tauri::command]
pub async fn ask_forget(key: String, shared: State<'_, Arc<crate::hub::Shared>>, rem: State<'_, Arc<crate::ask::remember::Remembered>>) -> Result<bool, String> {
    if key.chars().count() > 4000 {
        return Err("That message is not one Lunaris keeps.".into());
    }
    let (rem, home) = (rem.inner().clone(), shared.paths.home.clone());
    let done = tauri::async_runtime::spawn_blocking(move || rem.forget(&key, &crate::report::scrub::ScrubCtx::from_system(&home))).await;
    done.map_err(|e| format!("Forgetting stopped: {e}"))?.map_err(|e| format!("Claude's answer could not be forgotten: {e}"))
}

/// Forgets all of Claude's remembered answers (the file is deleted).
#[tauri::command]
pub async fn ask_forget_all(rem: State<'_, Arc<crate::ask::remember::Remembered>>) -> Result<(), String> {
    let rem = rem.inner().clone();
    let done = tauri::async_runtime::spawn_blocking(move || rem.forget_all()).await;
    done.map_err(|e| format!("Forgetting stopped: {e}"))?.map_err(|e| format!("Claude's answers could not be forgotten: {e}"))
}

// ---- Ask Claude (version 7, task 9) ----
// Every command below that could build a question or send one starts with the gate: while the build-time switch
// `ASK_PROVEN` is false each refuses before any store, file or runner is touched, and the window shows no Claude
// control at all. While it is true, `ask_send` still sends the owner's text only after the probe passed for the
// installed Claude Code version.

/// Said when the window's check is not the latest one any more.
pub const CHECK_CHANGED: &str = "The check changed. Press Check everything again.";
/// Most findings one question may name (the question itself is cut to 20 groups and 12,000 characters).
const MAX_ASK_FINDINGS: usize = 200;

/// The preview for the findings `ids` of check `check_id`: their groups, scrubbed with `ctx`, cut to one send
/// (the rest offered after it), under a new one-use token. Nothing is run or sent.
#[allow(clippy::too_many_arguments)]
pub fn preview_with(
    checks: &crate::diagnose::CheckStore,
    asks: &crate::ask::AskStore,
    check_id: u64,
    ids: &[String],
    ctx: crate::report::scrub::ScrubCtx,
    now: i64,
    off: &dyn Fn(i64) -> i64,
    distro: Option<String>,
    kernel: Option<String>,
) -> Result<crate::ask::AskPreview, String> {
    if ids.is_empty() || ids.len() > MAX_ASK_FINDINGS {
        return Err("Choose what to ask about first.".to_string());
    }
    let found = checks.findings(check_id, ids).ok_or(CHECK_CHANGED)?;
    let groups = crate::ask::qgroups(&found, now, off);
    if groups.is_empty() {
        return Err(CHECK_CHANGED.to_string());
    }
    let q = crate::ask::Question { groups, distro, kernel };
    Ok(asks.preview(q, Vec::new(), ctx, crate::ask::run::SYSTEM_PROMPT, now))
}

/// Builds the question for findings of the latest check and shows it: the exact text that would be sent, with its
/// replacements marked and the fixed instructions. Sends nothing.
#[tauri::command]
pub async fn ask_preview(
    check_id: u64,
    finding_ids: Vec<String>,
    shared: State<'_, Arc<crate::hub::Shared>>,
    checks: State<'_, Arc<crate::diagnose::CheckStore>>,
    asks: State<'_, Arc<crate::ask::AskStore>>,
) -> Result<crate::ask::AskPreview, String> {
    crate::ask::gate(crate::ask::run::ASK_PROVEN)?;
    let (home, checks, asks) = (shared.paths.home.clone(), checks.inner().clone(), asks.inner().clone());
    let done = tauri::async_runtime::spawn_blocking(move || {
        let ctx = crate::report::scrub::ScrubCtx::from_system(&home);
        preview_with(&checks, &asks, check_id, &finding_ids, ctx, now_s(), &crate::timeutil::local_offset_s, crate::advice::fixit::distro_of_system(), crate::ask::kernel_of_system())
    })
    .await;
    done.map_err(|e| format!("The question could not be built: {e}"))?
}

/// The same question with only the groups at `included` ticked (a new version; the old text can no longer be sent).
/// Composing and scrubbing up to 20 groups runs on a blocking task, not on the window's main thread.
#[tauri::command]
pub async fn ask_reselect(token: String, included: Vec<usize>, asks: State<'_, Arc<crate::ask::AskStore>>) -> Result<crate::ask::AskPreview, String> {
    crate::ask::gate(crate::ask::run::ASK_PROVEN)?;
    if included.len() > crate::ask::MAX_GROUPS {
        return Err(crate::ask::BAD_INDEX.to_string());
    }
    let asks = asks.inner().clone();
    let done = tauri::async_runtime::spawn_blocking(move || asks.reselect(&token, &included, now_s())).await;
    done.map_err(|e| format!("The question could not be built: {e}"))?
}

/// Settings: one of Claude Code's own add-ons is not allowed any more. The next Send that meets it asks
/// again. (While Ask Claude is switched off, Settings lists none: nothing is sent, so none counts.)
#[tauri::command]
pub async fn ask_stop_allowing(name: String, probed: State<'_, Arc<crate::ask::probe::Probed>>) -> Result<(), String> {
    crate::ask::gate(crate::ask::run::ASK_PROVEN)?;
    let probed = probed.inner().clone();
    let done = tauri::async_runtime::spawn_blocking(move || probed.stop_allowing(&name)).await;
    done.map_err(|e| format!("Taking it back stopped: {e}"))?.map_err(|e| format!("It is not allowed any more, but that could not be written down, so it counts again after Lunaris restarts: {e}"))
}

/// "Try again" after a test of Claude Code that did not pass: forgets how it ended. Runs and sends nothing: the window
/// then shows a fresh preview, and only its Send tests again.
#[tauri::command]
pub async fn ask_test_again(probed: State<'_, Arc<crate::ask::probe::Probed>>) -> Result<(), String> {
    crate::ask::gate(crate::ask::run::ASK_PROVEN)?;
    let probed = probed.inner().clone();
    let done = tauri::async_runtime::spawn_blocking(move || probed.forget_refused()).await;
    done.map_err(|e| format!("The last test could not be forgotten: {e}"))?.map_err(|e| format!("The last test could not be forgotten: {e}"))
}

/// The event the window's wait line follows during a send.
pub const ASK_PHASE_EVENT: &str = "ask-phase";

/// One `ask-phase` event: the send's token and `run::PHASE_CHECKING` or `run::PHASE_ASKING`.
#[derive(serde::Serialize, Clone)]
pub struct PhaseNote {
    pub token: String,
    pub phase: &'static str,
}

/// Send: the version on screen (`version`) of the preview `token`, exactly as shown, once. On a blocking task, in a
/// private room made just before: reads the installed Claude Code version, runs the probe first when that version has
/// no stored pass (the only place the probe can run), and only then the owner's text, each with the full 90-second
/// limit (no shorter limit around it); no lock is held while it runs. Refused while another send runs. As each phase
/// starts (the probe, the owner's own run) the window gets an `ask-phase` event `{token, phase}` (`PhaseNote`), so
/// its wait line says exactly what is happening. `allow` is given only by "Allow and send": the names of Claude Code's
/// own shown beside it, which must be exactly those this preview is held for (`AskStore::hold`).
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn ask_send(
    app: tauri::AppHandle,
    token: String,
    version: u32,
    allow: Option<crate::ask::probe::Own>,
    shared: State<'_, Arc<crate::hub::Shared>>,
    asks: State<'_, Arc<crate::ask::AskStore>>,
    rem: State<'_, Arc<crate::ask::remember::Remembered>>,
    probed: State<'_, Arc<crate::ask::probe::Probed>>,
) -> Result<crate::ask::run::AskOutcome, String> {
    crate::ask::gate(crate::ask::run::ASK_PROVEN)?;
    let (home, asks, rem, probed) = (shared.paths.home.clone(), asks.inner().clone(), rem.inner().clone(), probed.inner().clone());
    let done = tauri::async_runtime::spawn_blocking(move || {
        let ctx = crate::report::scrub::ScrubCtx::from_system(&home);
        let claude = crate::ask::run::find_claude(std::env::var_os("PATH").as_deref(), &home);
        let phase = |p: &'static str| {
            use tauri::Emitter;
            let _ = app.emit(ASK_PHASE_EVENT, PhaseNote { token: token.clone(), phase: p });
        };
        crate::ask::ask_send_with(&crate::runner::RealRunner, &asks, &rem, &probed, claude.as_deref(), &crate::ask::run::room_for_ask, &token, version, allow.as_ref(), &ctx, now_s(), crate::ask::run::ASK_PROVEN, &phase)
    })
    .await;
    // A stopped background task may have stopped after the text left: say so, never "nothing was sent".
    done.map_err(|_| crate::ask::SEND_UNKNOWN.to_string())?
}

/// "Stop waiting": ends the running send under `token` (its child and that child's group); false when none runs.
#[tauri::command]
pub fn ask_cancel(token: String, asks: State<'_, Arc<crate::ask::AskStore>>) -> Result<bool, String> {
    crate::ask::gate(crate::ask::run::ASK_PROVEN)?;
    Ok(asks.cancel(&token))
}

/// The preview was closed without sending: its token stops working.
#[tauri::command]
pub fn ask_close(token: String, asks: State<'_, Arc<crate::ask::AskStore>>) -> Result<(), String> {
    crate::ask::gate(crate::ask::run::ASK_PROVEN)?;
    asks.close(&token);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ask::remember::{Remembered, FILE};

    fn rem() -> (tempfile::TempDir, Remembered) {
        let d = tempfile::tempdir().unwrap();
        let r = Remembered::open(d.path().join(FILE));
        (d, r)
    }

    #[test]
    fn ignoring_many_keys_saves_them_all_once_each() {
        let d = tempfile::tempdir().unwrap();
        let paths = crate::paths::Paths::under(d.path());
        let config = crate::config::Config { ignored_log_keys: vec!["kernel\u{1f}a".into()], ..Default::default() };
        let shared = crate::hub::Shared::new(paths.clone(), config, crate::config::State::default(), None);
        let keys: Vec<String> = ["kernel\u{1f}a", "kernel\u{1f}b", "kernel\u{1f}c", "kernel\u{1f}b"].iter().map(|s| s.to_string()).collect();
        crate::commands::change_ignored_many(&shared, &keys, true).unwrap();
        let want = vec!["kernel\u{1f}a".to_string(), "kernel\u{1f}b".into(), "kernel\u{1f}c".into()];
        assert_eq!(shared.config.read().unwrap().ignored_log_keys, want);
        assert_eq!(crate::config::load_config(&paths).ignored_log_keys, want, "what is saved is what is held");
        crate::commands::change_ignored(&shared, "kernel\u{1f}b", false).unwrap();
        assert_eq!(crate::config::load_config(&paths).ignored_log_keys, vec!["kernel\u{1f}a".to_string(), "kernel\u{1f}c".into()]);
    }

    #[test]
    fn a_row_with_many_messages_can_be_ignored_but_not_without_end() {
        let keys = |n: usize| (0..n).map(|i| format!("example-app\u{1f}message {i}")).collect::<Vec<_>>();
        // The login screen's row alone has over fifty; a program lists 500 errors and 500 warnings at most.
        assert!(few_enough(&keys(65)).is_ok() && few_enough(&keys(1000)).is_ok());
        assert!(few_enough(&keys(1001)).unwrap_err().contains("too many"));
    }

    fn probed() -> (tempfile::TempDir, crate::ask::probe::Probed) {
        let d = tempfile::tempdir().unwrap();
        let p = crate::ask::probe::Probed::open(d.path().join(crate::ask::probe::FILE));
        (d, p)
    }

    #[test]
    fn nothing_is_offered_while_it_is_switched_off() {
        let none = crate::ask::probe::Own::default;
        let (_d, r) = rem();
        let (_e, pr) = probed();
        let s = status_with(false, || panic!("must not even look for claude"), &r, none());
        assert!(!s.available && s.reason.is_some() && s.remembered == 0);
        // The Settings line stands on its own: it says what is off, in plain words.
        let why = s.reason.clone().unwrap();
        assert!(why.starts_with("Asking Claude about log messages Lunaris does not know is switched off"), "{why}");
        assert_eq!(crate::ask::gate(false), Err(crate::ask::NOT_AVAILABLE.to_string()));
        // Switched on (a test value): offered only when claude is found.
        assert!(status_with(true, || true, &r, none()).available);
        let missing = status_with(true, || false, &r, none());
        assert!(!missing.available && missing.reason.unwrap().contains("not found"));
        assert_eq!(crate::ask::gate(true), Ok(()));
        // The names the owner allowed are listed while it is on, also when the program is missing.
        let named = || crate::ask::probe::Own { addons: vec!["cc-plugin-btw".into()] };
        assert!(status_with(false, || true, &r, named()).allowed.is_empty());
        assert_eq!(status_with(true, || false, &r, named()).allowed, named());
        // A stored pass changes nothing in the status: it never says anything about the installed version.
        pr.remember("2.1.335", 1).unwrap();
        assert_eq!(status_with(true, || true, &r, none()), status_with(true, || true, &r, none()));
    }

    #[test]
    fn a_stopped_background_task_does_not_claim_nothing_was_sent() {
        let src = include_str!("commands_v7.rs");
        let body = src.split("pub async fn ask_send(").nth(1).unwrap().split("\n}\n").next().unwrap();
        assert!(body.contains("done.map_err(|_| crate::ask::SEND_UNKNOWN.to_string())?"));
        assert!(crate::ask::SEND_UNKNOWN.contains("cannot tell whether your text was sent"));
        assert!(!crate::ask::SEND_UNKNOWN.contains("Nothing was sent"));
    }

    #[test]
    fn the_probe_runs_only_from_ask_send() {
        // Source scan: outside tests, the send path (which holds the probe) is reached from `ask_send` only, and
        // `ask_status` (called when the Logs page opens) runs nothing.
        let dir = env!("CARGO_MANIFEST_DIR");
        let me = std::fs::read_to_string(format!("{dir}/src/commands_v7.rs")).unwrap();
        let code = me.split("#[cfg(test)]").next().unwrap();
        let fns: Vec<&str> = code.split("#[tauri::command]").skip(1).collect();
        let callers: Vec<&&str> = fns.iter().filter(|f| f.contains("ask_send_with(") || f.contains("ask_checked(") || f.contains("installed_version(")).collect();
        assert_eq!(callers.len(), 1);
        assert!(callers[0].trim_start().starts_with("pub async fn ask_send("));
        let status = fns.iter().find(|f| f.trim_start().starts_with("pub fn ask_status(")).unwrap();
        let status_body = status.split("\n}\n").next().unwrap();
        for never in ["Runner", "run_with", "ask_send_with", "ask_checked", "installed_version", "remember(", "spawn"] {
            assert!(!status_body.contains(never), "ask_status mentions {never}");
        }
        // Across all the code: only `ask_send_with` calls `ask_checked`, only `ask_checked` calls the probe and the
        // version, and nothing but `ask_send` calls `ask_send_with`.
        let mut files = Vec::new();
        fn walk(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") && !p.to_string_lossy().ends_with("_tests.rs") {
                    out.push(p);
                }
            }
        }
        walk(&std::path::Path::new(dir).join("src"), &mut files);
        let count = |needle: &str| -> usize { files.iter().map(|f| std::fs::read_to_string(f).unwrap().split("#[cfg(test)]\nmod tests").next().unwrap().matches(needle).count()).sum() };
        assert_eq!(count("ask_send_with("), 2, "its definition and ask_send");
        assert_eq!(count("ask_checked("), 2, "its definition and ask_send_with");
        assert_eq!(count("run_probe(runner, claude, room, &pending.cancel"), 1, "called from ask_checked only");
        assert_eq!(count("run_probe("), 2, "its definition and that one call");
        // Nor is the run that skips the probe, or the raw run, reached from anywhere else.
        assert_eq!(count("ask_claude_as("), 2, "its definition and ask_checked");
        assert_eq!(count("run_once("), 4, "its definition, installed_version, ask_claude_as and run_probe");
        assert_eq!(count("claude_argv("), 3, "its definition, ask_claude_as and run_probe");
        assert_eq!(count("installed_version(runner, claude, room, &pending.cancel)"), 2, "called from ask_checked only: before the probe and right before the owner's text");
    }

    #[test]
    fn a_preview_needs_the_latest_check_and_sends_nothing() {
        use crate::diagnose::{check, CheckEnv, CheckStore};
        use crate::runner::FakeRunner;
        const WARNINGS: &[u8] = include_bytes!("../tests/fixtures/journal/warnings.jsonl");
        const NOW: i64 = 1_796_860_800 + 18 * 3600;
        let runner = FakeRunner::new().reply(&["journalctl"], 0, WARNINGS, b"").reply(&["coredumpctl"], 0, b"[]", b"").reply(&["systemctl"], 0, b"[]", b"");
        let env = CheckEnv { usb_root: "/nonexistent".into(), mountinfo: "/nonexistent".into(), block_root: "/nonexistent".into(), drives: Vec::new(), home: "/home/maren".into(), boot_s: 0 };
        let (view, findings) = check(&runner, &env, crate::logs::Range::Today, &[], NOW, &|_| 0);
        let checks = CheckStore::default();
        let id = checks.begin().unwrap();
        checks.keep(id, findings);
        checks.end();
        let asks = crate::ask::AskStore::default();
        let ctx = || crate::report::scrub::ScrubCtx::new(std::path::Path::new("/home/maren"), &["maren"], &["lumen-desk"]);
        let unsure: Vec<String> = view.findings.iter().filter(|f| f.pile == crate::diagnose::Pile::Unsure).map(|f| f.id.clone()).collect();
        assert!(!unsure.is_empty());
        let p = preview_with(&checks, &asks, id, &unsure, ctx(), NOW, &|_| 0, Some("Example Linux".into()), None).unwrap();
        assert_eq!(p.version, 1);
        assert_eq!(p.instructions, crate::ask::run::SYSTEM_PROMPT);
        assert!(!p.text.contains("/home/maren") && !p.text.contains("lumen-desk"));
        assert_eq!(p.segments.iter().map(|s| s.text.as_str()).collect::<String>(), p.text);
        // An older check, nothing named, or only unknown ids: no preview.
        assert_eq!(preview_with(&checks, &asks, id + 1, &unsure, ctx(), NOW, &|_| 0, None, None).err().as_deref(), Some(CHECK_CHANGED));
        assert!(preview_with(&checks, &asks, id, &[], ctx(), NOW, &|_| 0, None, None).is_err());
        assert_eq!(preview_with(&checks, &asks, id, &["nope".to_string()], ctx(), NOW, &|_| 0, None, None).err().as_deref(), Some(CHECK_CHANGED));
        // Only the check's own reading of the log ran: building a question runs nothing.
        assert!(runner.calls().iter().all(|c| ["journalctl", "coredumpctl", "systemctl"].contains(&c[0].as_str())));
    }

    #[test]
    fn the_shipped_build_follows_its_switch() {
        // The commands refuse at their first line exactly when the build-time switch is off.
        assert_eq!(crate::ask::gate(crate::ask::run::ASK_PROVEN).is_ok(), crate::ask::run::ASK_PROVEN);
    }

    #[test]
    fn kept_answers_show_only_while_ask_claude_is_on() {
        use crate::diagnose::{check, CheckEnv};
        use crate::runner::FakeRunner;
        const WARNINGS: &[u8] = include_bytes!("../tests/fixtures/journal/warnings.jsonl");
        const NOW: i64 = 1_796_860_800 + 18 * 3600;
        let runner = FakeRunner::new().reply(&["journalctl"], 0, WARNINGS, b"").reply(&["coredumpctl"], 0, b"[]", b"").reply(&["systemctl"], 0, b"[]", b"");
        let env = CheckEnv { usb_root: "/nonexistent".into(), mountinfo: "/nonexistent".into(), block_root: "/nonexistent".into(), drives: Vec::new(), home: "/home/maren".into(), boot_s: 0 };
        let ctx = || crate::report::scrub::ScrubCtx::new(std::path::Path::new("/home/maren"), &["maren"], &["lumen-desk"]);
        let (base, _) = check(&runner, &env, crate::logs::Range::Today, &[], NOW, &|_| 0);
        let unknown = base.findings.iter().find(|f| f.by == "none").unwrap();
        // An old file holds an answer for that message.
        let (_d, r) = rem();
        let op = crate::ask::run::Opinion { key: unknown.keys[0].clone(), verdict: "harmless".into(), what: "Old text.".into(), impact: "None.".into(), steps: vec![], sure: "high".into(), asked_s: NOW, remembered: false };
        r.keep(&[op], &ctx()).unwrap();
        let mut off = base.clone();
        attach_kept(false, &mut off, &r, &ctx);
        assert_eq!(serde_json::to_string(&off).unwrap(), serde_json::to_string(&base).unwrap(), "off: nothing shows, nothing moves");
        let mut on = base.clone();
        attach_kept(true, &mut on, &r, &ctx);
        assert!(on.findings.iter().any(|f| f.by == "claude" && f.opinions.len() == 1));
    }

    #[test]
    fn every_command_here_is_registered() {
        let dir = env!("CARGO_MANIFEST_DIR");
        let me = std::fs::read_to_string(format!("{dir}/src/commands_v7.rs")).unwrap();
        let lib = std::fs::read_to_string(format!("{dir}/src/lib.rs")).unwrap();
        let handler = lib.split("generate_handler![").nth(1).unwrap().split(']').next().unwrap().to_string();
        let code = me.split("#[cfg(test)]").next().unwrap();
        let mut seen = 0;
        let mut rest = code;
        while let Some(at) = rest.find("#[tauri::command") {
            rest = &rest[at + 1..];
            let after = rest.split("fn ").nth(1).unwrap();
            let name: String = after.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            assert!(handler.contains(&format!("commands_v7::{name}")), "{name} is not in generate_handler!");
            seen += 1;
        }
        assert!(seen >= 5);
    }
}
