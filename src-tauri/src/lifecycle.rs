//! Small decisions about when the app may leave and when it may let go of
//! memory. They are plain functions of plain values so they can be tested
//! without a window.

use crate::ready::ConvStep;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Shown in the window when Quit is chosen while a password window is open or a
/// clean-up is finishing.
pub const CLOSING: &str = "Lunaris is closing.";

pub const QUIT_BUSY_MESSAGE: &str = "Lunaris is waiting for a password window or finishing a clean-up or a move to the trash, and closes by itself after that. Answer or close the password window first, or stop the whole-drive scan on the Storage page.";

#[derive(Debug, PartialEq, Eq)]
pub enum ExitDecision {
    Exit,
    Wait,
}

/// Leaving while a password prompt is open would orphan it (and a restarted
/// Lunaris could raise a second one); leaving while an elevated command runs
/// could cut it off half-way. Nothing is ever killed: we wait.
pub fn may_exit(gate_busy: bool) -> ExitDecision {
    if gate_busy {
        ExitDecision::Wait
    } else {
        ExitDecision::Exit
    }
}

/// The watcher's question: the owner asked to quit earlier; may the app go now?
pub fn quit_now(requested: bool, gate_busy: bool) -> bool {
    requested && may_exit(gate_busy) == ExitDecision::Exit
}

/// Moves to the trash that are under way. They ask no password, so the gate does not know of them; leaving halfway
/// would leave the rest of a list where it was and the action log without its line.
pub static TRASH_MOVES: Work = Work::new();

pub struct Work(AtomicUsize);

/// Held while one piece of work goes on; dropping it (also in a panic) ends it.
pub struct Working<'a>(&'a AtomicUsize);

impl Work {
    pub const fn new() -> Work {
        Work(AtomicUsize::new(0))
    }
    pub fn begin(&self) -> Working<'_> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Working(&self.0)
    }
    pub fn busy(&self) -> bool {
        self.0.load(Ordering::SeqCst) > 0
    }
}

impl Default for Work {
    fn default() -> Self {
        Work::new()
    }
}

impl Drop for Working<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What the question before quitting says of the work going on right now; `None` when nothing is.
/// `gate`: a password window or a job that needed one. `moving`: to the trash. `asking`: a question to Claude. `copy`: what a
/// drive conversion is doing, and how far it is.
pub fn quit_note(gate: bool, moving: bool, asking: bool, copy: Option<(ConvStep, Option<u8>)>) -> Option<String> {
    let mut out = Vec::new();
    if gate {
        out.push("A password window is open, or a job that needed one is still running. If you quit, Lunaris waits for that first.".to_string());
    }
    if moving {
        out.push("Files are being moved to the trash. If you quit, Lunaris waits for that first.".to_string());
    }
    if asking {
        out.push("A question to Claude is under way. Quitting stops it, and its answer is lost.".to_string());
    }
    if let Some((step, pct)) = copy {
        // A copy keeps the files it has done; a check begins again (what Extra tools says after a restart).
        let (what, then) = match step {
            ConvStep::Copy => ("copying your files", "goes on with it"),
            ConvStep::Check => ("checking its copy of your files", "starts the check again"),
            ConvStep::CopyBack => ("copying your files back", "goes on with it"),
        };
        let far = pct.map(|p| format!(" ({p}% done)")).unwrap_or_default();
        out.push(format!("A drive conversion is {what}{far}. Quitting pauses it: nothing is deleted, and Continue on the Extra tools page {then}."));
    }
    (!out.is_empty()).then(|| out.join(" "))
}

/// How long a hidden start looks for a tray before the window opens instead. A bar starts within seconds of signing in,
/// on a slow or busy PC within half a minute; alerts work meanwhile, so waiting a full minute costs nothing, while a
/// window that opens although the icon was about to appear would be wrong at every sign-in.
pub const TRAY_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq, Eq)]
pub enum HiddenStart {
    Wait,
    /// Nothing to do: there is a tray, the window was opened meanwhile, or it cannot be told.
    Done,
    ShowWindow,
}

/// Lunaris was started hidden `waited` ago. `there`: what is known of the tray now; `seen`: it was there at some moment
/// since; `opened`: the window has been shown since; `playing`: a fullscreen game is up (nothing opens over it); `keeps`:
/// the answer once given on a desktop without a tray. Who chose "Keep running" knows that Lunaris runs without a window.
pub fn hidden_start(there: Option<bool>, seen: bool, waited: Duration, opened: bool, playing: bool, keeps: Option<bool>) -> HiddenStart {
    if opened || seen || keeps == Some(true) {
        HiddenStart::Done
    } else if waited < TRAY_WAIT || playing {
        HiddenStart::Wait
    } else if there == Some(false) {
        HiddenStart::ShowWindow
    } else {
        HiddenStart::Done
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum OnClose {
    Hide,
    Ask,
    Quit,
}

/// The window was closed. With a tray (or when that cannot be told) it hides, as ever. `gone_for`: the tray was there
/// earlier in this run and left this long ago: a bar that restarts is back within a minute, and a kept "quit" is an
/// answer for a desktop without a tray, so it is not used on one that had a tray today.
pub fn on_close(there: Option<bool>, gone_for: Option<Duration>, keeps: Option<bool>) -> OnClose {
    if there != Some(false) || gone_for.is_some_and(|d| d < TRAY_WAIT) {
        return OnClose::Hide;
    }
    match keeps {
        Some(true) => OnClose::Hide,
        Some(false) if gone_for.is_none() => OnClose::Quit,
        _ => OnClose::Ask,
    }
}

/// How long the window must stay hidden before the scan map is let go.
pub const TREE_KEEP: Duration = Duration::from_secs(600);

/// How long the window must stay hidden before a duplicate check (running or finished) is let go.
pub const DUPES_KEEP: Duration = Duration::from_secs(60);

/// Whether a duplicate check should be cancelled and its findings dropped: the window has been hidden for
/// `DUPES_KEEP`.
pub fn should_drop_dupes(hidden_for: Option<Duration>) -> bool {
    hidden_for.is_some_and(|d| d >= DUPES_KEEP)
}

/// Whether the stored scan map should be dropped: only when there is one, the
/// window has been hidden for `TREE_KEEP`, no scan is running or waiting for a
/// password, and no trash preview is waiting for its confirmation.
pub fn should_drop_tree(hidden_for: Option<Duration>, has_tree: bool, scanning: bool, trash_token_live: bool) -> bool {
    has_tree && !scanning && !trash_token_live && hidden_for.is_some_and(|d| d >= TREE_KEEP)
}

/// A second launch shows the window unless it was itself started `--hidden`
/// (the autostart entry); `argv` includes the program name.
pub fn second_launch_shows(argv: &[String]) -> bool {
    !argv.iter().skip(1).any(|a| a == "--hidden")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_only_when_nothing_is_waiting_or_running() {
        assert_eq!(may_exit(false), ExitDecision::Exit);
        assert_eq!(may_exit(true), ExitDecision::Wait);
    }

    #[test]
    fn quit_waits_for_the_gate_and_only_if_it_was_asked_for() {
        assert!(!quit_now(false, false), "never leaves by itself");
        assert!(!quit_now(true, true));
        assert!(quit_now(true, false));
    }

    #[test]
    fn a_move_to_the_trash_counts_until_it_ends_even_in_a_panic() {
        static W: Work = Work::new();
        assert!(!W.busy());
        let a = W.begin();
        let b = W.begin();
        drop(a);
        assert!(W.busy(), "the other one goes on");
        drop(b);
        assert!(!W.busy());
        let _ = std::thread::spawn(|| {
            let _w = W.begin();
            panic!("boom");
        })
        .join();
        assert!(!W.busy());
    }

    #[test]
    fn the_question_before_quitting_names_what_goes_on() {
        assert_eq!(quit_note(false, false, false, None), None);
        // The same words stand in "Keep Lunaris running?", where nothing closes unless "Quit" is chosen.
        assert_eq!(quit_note(true, false, false, None).unwrap(), "A password window is open, or a job that needed one is still running. If you quit, Lunaris waits for that first.");
        assert_eq!(quit_note(false, true, false, None).unwrap(), "Files are being moved to the trash. If you quit, Lunaris waits for that first.");
        assert_eq!(quit_note(false, false, true, None).unwrap(), "A question to Claude is under way. Quitting stops it, and its answer is lost.");
        assert_eq!(quit_note(false, false, false, Some((ConvStep::Copy, Some(43)))).unwrap(), "A drive conversion is copying your files (43% done). Quitting pauses it: nothing is deleted, and Continue on the Extra tools page goes on with it.");
        assert!(quit_note(false, false, false, Some((ConvStep::CopyBack, None))).unwrap().starts_with("A drive conversion is copying your files back. "));
        let both = quit_note(true, false, true, Some((ConvStep::Check, None))).unwrap();
        assert!(both.contains("password window") && both.contains("question to Claude") && both.contains("checking its copy") && both.ends_with("starts the check again."), "{both}");
    }

    #[test]
    fn a_hidden_start_opens_the_window_only_when_there_is_certainly_no_tray() {
        let s = Duration::from_secs;
        // A bar that comes a few seconds (or most of a minute) late: no window.
        assert_eq!(hidden_start(Some(false), false, s(5), false, false, None), HiddenStart::Wait);
        assert_eq!(hidden_start(Some(false), false, s(55), false, false, None), HiddenStart::Wait);
        assert_eq!(hidden_start(Some(true), true, s(55), false, false, None), HiddenStart::Done);
        // It was there and is just restarting.
        assert_eq!(hidden_start(Some(false), true, s(60), false, false, None), HiddenStart::Done);
        // None for a whole minute.
        assert_eq!(hidden_start(Some(false), false, s(60), false, false, None), HiddenStart::ShowWindow);
        // It cannot be told: as before.
        assert_eq!(hidden_start(None, false, s(60), false, false, None), HiddenStart::Done);
        // The owner opened it already, or plays: never over a game, but after it.
        assert_eq!(hidden_start(Some(false), false, s(60), true, false, None), HiddenStart::Done);
        assert_eq!(hidden_start(Some(false), false, s(600), false, true, None), HiddenStart::Wait);
        assert_eq!(hidden_start(Some(false), false, s(605), false, false, None), HiddenStart::ShowWindow);
        // Who chose to keep it running without a tray is not shown the window at every sign-in; who chose "Quit" is.
        assert_eq!(hidden_start(Some(false), false, s(60), false, false, Some(true)), HiddenStart::Done);
        assert_eq!(hidden_start(Some(false), false, s(60), false, false, Some(false)), HiddenStart::ShowWindow);
    }

    #[test]
    fn closing_the_window_asks_only_without_a_tray() {
        let s = Duration::from_secs;
        // A tray, or not known: hides, whatever was answered on another day.
        for there in [Some(true), None] {
            for keeps in [None, Some(true), Some(false)] {
                assert_eq!(on_close(there, None, keeps), OnClose::Hide);
            }
        }
        // None at all: asks once, then does what was answered.
        assert_eq!(on_close(Some(false), None, None), OnClose::Ask);
        assert_eq!(on_close(Some(false), None, Some(true)), OnClose::Hide);
        assert_eq!(on_close(Some(false), None, Some(false)), OnClose::Quit);
        // The bar is restarting: hides, never quits. Gone for good: asks, never quits by itself.
        assert_eq!(on_close(Some(false), Some(s(3)), Some(false)), OnClose::Hide);
        assert_eq!(on_close(Some(false), Some(s(300)), Some(false)), OnClose::Ask);
        assert_eq!(on_close(Some(false), Some(s(300)), None), OnClose::Ask);
        assert_eq!(on_close(Some(false), Some(s(300)), Some(true)), OnClose::Hide);
    }

    #[test]
    fn the_scan_map_is_dropped_after_ten_hidden_minutes_only_when_idle() {
        let ten = Some(TREE_KEEP);
        assert!(should_drop_tree(ten, true, false, false));
        assert!(!should_drop_tree(Some(TREE_KEEP - Duration::from_secs(1)), true, false, false));
        assert!(!should_drop_tree(None, true, false, false), "window is showing");
        assert!(!should_drop_tree(ten, true, true, false), "a scan is running or waiting");
        assert!(!should_drop_tree(ten, true, false, true), "a trash preview is live");
        assert!(!should_drop_tree(ten, false, false, false), "nothing to drop");
    }

    #[test]
    fn a_duplicate_check_is_dropped_after_a_minute_hidden() {
        assert!(should_drop_dupes(Some(DUPES_KEEP)));
        assert!(!should_drop_dupes(Some(DUPES_KEEP - Duration::from_secs(1))));
        assert!(!should_drop_dupes(None));
    }

    #[test]
    fn a_hidden_second_launch_stays_hidden() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(second_launch_shows(&a(&["lunaris"])));
        assert!(!second_launch_shows(&a(&["lunaris", "--hidden"])));
        assert!(second_launch_shows(&a(&["--hidden"])), "the first word is the program");
    }
}
