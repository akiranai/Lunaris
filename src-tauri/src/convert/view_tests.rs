use super::*;
use crate::convert::testsupport::*;

fn job(state: State, verified: bool) -> Job {
    let id = crate::convert::ident::identity_of(&ntfs_block(), SALT);
    let mut j = Job::new("j".into(), id, "Games".into(), "Test SSD".into(), 1);
    j.state = state;
    j.holding = Some(Holding { folder: "/home/me/Lunaris holding/Games-2026-12-10".into(), on_mount: "/home/me".into(), verified: verified.then_some(Verified { files: 3, bytes: 30, at_s: 2, ..Verified::default() }) });
    j
}

#[test]
fn text_from_the_drive_is_made_safe_before_it_is_shown() {
    assert_eq!(plain("a\nb\tc\u{7}d", 20), "abcd");
    assert!(plain(&"x".repeat(500), 40).chars().count() <= 40);
    assert!(!plain("\u{202e}evil", 20).contains('\u{202e}'));
}

#[test]
fn numbers_get_thin_grouping() {
    assert_eq!(digits(0), "0");
    assert_eq!(digits(1234567), "1,234,567");
}

#[test]
fn the_holding_box_never_calls_an_unchecked_copy_a_copy_and_never_says_erase_before_the_check() {
    let home = Path::new("/home/me");
    for state in [State::DestinationChosen, State::Copying, State::Copied, State::Verifying, State::VerifyFailed, State::Cancelled] {
        let w = where_now(&job(state, false), Run::Idle, home);
        assert!(!w.holding.to_lowercase().contains("erase"), "{state:?}: {}", w.holding);
        assert!(!w.holding.contains("A verified copy"), "{state:?}: {}", w.holding);
    }
    let w = where_now(&job(State::Verified, true), Run::Idle, home);
    assert!(w.holding.contains("A copy of 3 files") && w.holding.contains("was checked on"), "{}", w.holding);
    assert!(w.source.contains("only read from it") || w.source.contains("unchanged"), "{}", w.source);
    assert!(w.holding.contains("~/Lunaris holding/Games-2026-12-10"), "the home folder is written as ~: {}", w.holding);
}

#[test]
fn a_blocked_step_names_what_is_wrong_and_says_nothing_changed() {
    assert_eq!(blocked_or_refusal(&Connection::NotConnected, State::Copied), NOT_CONNECTED);
    assert!(blocked_or_refusal(&Connection::Different { why: "size".into() }, State::Copied).contains("size"));
    assert!(blocked_or_refusal(&Connection::Unknown, State::Copied).contains("could not ask the system"));
}
