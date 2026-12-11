//! Small decisions about when the app may leave and when it may let go of
//! memory. They are plain functions of plain values so they can be tested
//! without a window.

use std::time::Duration;

/// Shown in the window when Quit is chosen while a password window is open or a
/// clean-up is finishing.
pub const CLOSING: &str = "Lunaris is closing.";

pub const QUIT_BUSY_MESSAGE: &str = "Lunaris is waiting for a password window or finishing a clean-up. Answer or close the password window first, or stop the whole-drive scan on the Storage page.";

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
