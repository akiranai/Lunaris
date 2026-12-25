//! What the owner hid. "Not now" hides a kind for 30 days, "Don't suggest this"
//! for good (`i64::MAX`). The map lives in the state file; kinds this version
//! does not know are ignored (and dropped), and so are entries whose time passed.
//!
//! Safety-relevant kinds (an alert over its level, a drive's health, a nearly full
//! drive) can only be hidden for one day, never for good, and a hidden one
//! comes back at once if it gets worse (it records how bad it was when hidden).

use crate::config::State;
use std::collections::BTreeMap;

pub const DAY_S: i64 = 86_400;
pub const NOT_NOW_S: i64 = 30 * DAY_S;
pub const FOR_GOOD: i64 = i64::MAX;

/// Never hidden for good; "Not now" lasts a day.
pub const SAFETY: [&str; 6] = ["look_alert", "look_drive", "drive_verdict", "file_errors", "drive_full", "fan_stopped"];

/// Every kind of card, with the words Settings shows for it.
pub const KINDS: [(&str, &str); 35] = [
    ("drive_full", "A drive is getting full"),
    ("cleanable", "Things Clean up can clear"),
    ("drive_verdict", "A drive's health"),
    ("file_errors", "Errors counted by a drive's file system"),
    ("files_check", "The reminder to check your files for damage"),
    ("apps_unused", "Apps you have not used in a while"),
    ("log_errors", "Repeating errors or a failed service"),
    ("slow_start", "Slow start-up"),
    ("service_failed", "A background service you switched on failed"),
    ("hot_hour", "Heat for more than an hour"),
    ("memory_hour", "Memory full for more than an hour"),
    ("memory_pressure", "Memory pressure on several days"),
    ("temp_trend", "Running warmer than before"),
    ("sensors_locked", "Fan and voltage readings are locked"),
    ("snapshots", "Many or large snapshots"),
    ("autostart", "Start with the PC does nothing here"),
    ("start_line", "Lunaris does not start with the PC"),
    ("fan_stopped", "A fan that stands still"),
    ("fan_loud", "A fan runs near full speed while everything is cool"),
    ("updates_waiting", "Updates have been waiting a while"),
    ("after_update", "What changed after an update"),
    ("game_recap", "A recap of a game session"),
    ("game_hotter", "A game running hotter than before"),
    ("game_slower", "A game running slower than before"),
    ("crash_loop", "A program that keeps crashing"),
    ("battery_evening", "A wireless device will run out by tomorrow noon"),
    ("look_alert", "A reading is over its alert level"),
    ("look_crash", "A program crashed"),
    ("look_drive", "A drive needs a look"),
    ("look_battery", "A wireless device is running low"),
    ("look_leftovers", "Leftovers to clean up"),
    ("look_other", "Other things worth a look"),
    ("restart_needed", "A restart to finish an update"),
    ("settings_files", "Settings files left by updates"),
    ("firmware_update", "A firmware update is waiting"),
];

pub fn known(kind: &str) -> bool {
    KINDS.iter().any(|(k, _)| *k == kind)
}

pub fn label(kind: &str) -> Option<&'static str> {
    KINDS.iter().find(|(k, _)| *k == kind).map(|(_, l)| *l)
}

pub fn safety(kind: &str) -> bool {
    SAFETY.contains(&kind)
}

/// Hidden for a day only: the safety kinds, and a restart without which something may already not work. An ordinary
/// restart after an update is a suggestion like any other; hidden, it still comes back when it gets to that.
pub fn day_only(kind: &str, level: u8) -> bool {
    safety(kind) || (kind == "restart_needed" && level >= 2)
}

/// How long "Not now" lasts for this kind, in seconds.
pub fn not_now_s(kind: &str, level: u8) -> i64 {
    if day_only(kind, level) { DAY_S } else { NOT_NOW_S }
}

/// Most things kept that one hidden card spoke of.
const ABOUT_KEPT: usize = 64;

/// The hidden kinds: when each shows again, and how bad it was when hidden.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hidden {
    pub until: BTreeMap<String, i64>,
    pub level: BTreeMap<String, u8>,
    /// What the card spoke of. Not there for a kind that says nothing of it, nor when an older version hid it.
    pub about: BTreeMap<String, Vec<String>>,
}

impl Hidden {
    pub fn from_state(st: &State) -> Hidden {
        Hidden { until: st.advice_hidden.clone(), level: st.advice_hidden_level.clone(), about: st.advice_hidden_about.clone() }
    }

    pub fn write_to(&self, st: &mut State) {
        st.advice_hidden = self.until.clone();
        st.advice_hidden_level = self.level.clone();
        st.advice_hidden_about = self.about.clone();
    }

    /// "Not now" (a day or 30 days), or with `for_good` "Don't suggest this".
    /// `level` is how bad the card is right now. Unknown kinds, and a for-good hide of what
    /// hides for a day only, are refused.
    pub fn hide(&mut self, kind: &str, for_good: bool, now_s: i64, level: u8) -> Result<(), String> {
        if !known(kind) {
            return Err("That suggestion is not known.".into());
        }
        if for_good && day_only(kind, level) {
            return Err("This one can only be hidden for a day, because it is about something that can hurt.".into());
        }
        let until = if for_good { FOR_GOOD } else { now_s.saturating_add(not_now_s(kind, level)) };
        self.until.insert(kind.to_string(), until);
        self.level.insert(kind.to_string(), level);
        self.about.remove(kind);
        Ok(())
    }

    /// The hidden card spoke of these, as the window showed it.
    pub fn spoke_of(&mut self, kind: &str, ids: Vec<String>) {
        if self.until.contains_key(kind) && !ids.is_empty() {
            self.about.insert(kind.to_string(), ids.into_iter().take(ABOUT_KEPT).collect());
        }
    }

    pub fn show_again(&mut self, kind: &str) {
        self.until.remove(kind);
        self.level.remove(kind);
        self.about.remove(kind);
    }

    /// Drops expired entries and kinds this version does not know (and for-good entries of safety kinds).
    /// True when something was dropped.
    pub fn prune(&mut self, now_s: i64) -> bool {
        let before = (self.until.len(), self.level.len());
        self.until.retain(|k, until| known(k) && *until > now_s && !(safety(k) && *until == FOR_GOOD));
        let keep = &self.until;
        self.level.retain(|k, _| keep.contains_key(k));
        self.about.retain(|k, _| keep.contains_key(k));
        before != (self.until.len(), self.level.len())
    }

    /// Hidden now, and not worse than when it was hidden (`severity` 1 is the usual case).
    pub fn is_hidden(&self, kind: &str, now_s: i64, severity: u8) -> bool {
        self.until.get(kind).is_some_and(|until| *until > now_s) && severity <= self.level.get(kind).copied().unwrap_or(1)
    }

    /// This card is hidden: no worse than it was, and it speaks of nothing that it did not speak of then.
    pub fn hides(&self, card: &super::Card, now_s: i64) -> bool {
        self.is_hidden(card.kind, now_s, card.severity) && self.about.get(card.kind).is_none_or(|then| card.about.iter().all(|id| then.contains(id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden() -> Hidden {
        Hidden::default()
    }

    #[test]
    fn not_now_is_thirty_days_and_for_good_is_for_good() {
        let mut h = hidden();
        h.hide("cleanable", false, 1000, 1).unwrap();
        h.hide("slow_start", true, 1000, 1).unwrap();
        assert_eq!(h.until["cleanable"], 1000 + 30 * 86_400);
        assert_eq!(h.until["slow_start"], i64::MAX);
        assert!(h.is_hidden("cleanable", 1000 + 30 * 86_400 - 1, 1));
        assert!(!h.is_hidden("cleanable", 1000 + 30 * 86_400, 1));
        assert!(h.is_hidden("slow_start", i64::MAX - 1, 1));
    }

    #[test]
    fn safety_kinds_hide_for_a_day_only_and_never_for_good() {
        for k in SAFETY {
            let mut h = hidden();
            assert!(h.hide(k, true, 0, 1).is_err(), "{k}");
            assert!(h.until.is_empty());
            h.hide(k, false, 1000, 1).unwrap();
            assert_eq!(h.until[k], 1000 + 86_400, "{k}");
            assert!(h.is_hidden(k, 1000 + 86_399, 1));
            assert!(!h.is_hidden(k, 1000 + 86_400, 1));
        }
    }

    #[test]
    fn a_restart_can_be_put_away_like_any_suggestion_until_something_may_not_work() {
        let mut h = hidden();
        h.hide("restart_needed", false, 1000, 1).unwrap();
        assert_eq!(h.until["restart_needed"], 1000 + 30 * 86_400);
        h.hide("restart_needed", true, 1000, 1).unwrap();
        assert!(!h.prune(2000) && h.is_hidden("restart_needed", 2000, 1));
        // The kernel's or the graphics driver's files are gone: back at once, and then for a day only.
        assert!(!h.is_hidden("restart_needed", 2000, 2));
        assert!(h.hide("restart_needed", true, 2000, 2).is_err());
        h.hide("restart_needed", false, 2000, 2).unwrap();
        assert!(h.is_hidden("restart_needed", 2000 + 86_399, 2) && !h.is_hidden("restart_needed", 2000 + 86_400, 2));
    }

    #[test]
    fn a_hidden_card_comes_back_at_once_when_it_gets_worse() {
        let mut h = hidden();
        h.hide("look_alert", false, 0, 1).unwrap();
        assert!(h.is_hidden("look_alert", 10, 1));
        assert!(!h.is_hidden("look_alert", 10, 2));
        // Hidden while already bad: staying bad does not bring it back, getting no worse keeps it hidden.
        h.hide("drive_full", false, 0, 2).unwrap();
        assert!(h.is_hidden("drive_full", 10, 2));
        assert!(h.is_hidden("drive_full", 10, 1));
    }

    #[test]
    fn expired_unknown_and_for_good_safety_entries_are_dropped_on_read() {
        let mut h = hidden();
        h.until = [("cleanable".to_string(), 50), ("slow_start".to_string(), i64::MAX), ("from_the_future".to_string(), i64::MAX), ("drive_full".to_string(), i64::MAX)].into();
        h.level = [("cleanable".to_string(), 1), ("slow_start".to_string(), 1), ("stray".to_string(), 1)].into();
        assert!(h.prune(100));
        assert_eq!(h.until.keys().collect::<Vec<_>>(), vec!["slow_start"]);
        assert_eq!(h.level.keys().collect::<Vec<_>>(), vec!["slow_start"]);
        assert!(!h.prune(100));
        assert!(!h.is_hidden("from_the_future", 100, 1));
    }

    #[test]
    fn an_unknown_kind_cannot_be_hidden_and_show_again_removes() {
        let mut h = hidden();
        assert!(h.hide("nonsense", true, 0, 1).is_err());
        assert!(h.until.is_empty());
        h.hide("cleanable", true, 0, 1).unwrap();
        h.show_again("cleanable");
        assert_eq!(h, hidden());
    }

    #[test]
    fn the_state_round_trips() {
        let mut h = hidden();
        h.hide("cleanable", false, 5, 1).unwrap();
        let mut st = State::default();
        h.write_to(&mut st);
        assert_eq!(Hidden::from_state(&st), h);
    }

    #[test]
    fn every_kind_has_a_label() {
        for (k, l) in KINDS {
            assert_eq!(label(k), Some(l));
        }
        for k in SAFETY {
            assert!(known(k));
        }
    }
}
