//! "Last used": the newer of the shell launcher's own record and Lunaris's note
//! of having seen the app's program running. Unknown stays unknown.

use super::{App, LastUsed};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// At most this many apps are remembered between runs.
pub const MAX_SEEN: usize = 2000;
/// Once a minute, no oftener.
pub const NOTE_EVERY_S: i64 = 60;
/// The state file is written at most this often (and at quit).
pub const PERSIST_EVERY_S: i64 = 600;
/// Lazy inventory builds while the window is hidden: at most hourly.
pub const BUILD_EVERY_S: i64 = 3600;
/// A cached list older than this is read again by the minute worker (and counts as missing for Advice).
pub const REFRESH_EVERY_S: i64 = 24 * 3600;

/// Seconds, whether the file holds seconds or milliseconds (anything past year 5138 in seconds is milliseconds).
pub fn to_seconds(t: i64) -> i64 {
    if t >= 100_000_000_000 { t / 1000 } else { t }
}

/// The shell's usage record: app id → time of last launch, in seconds. A record
/// with a count but no usable time is no record at all.
pub fn launcher_usage(settings_file: &Path) -> BTreeMap<String, i64> {
    let mut out = BTreeMap::new();
    let Ok(f) = std::fs::File::open(settings_file) else { return out };
    let mut bytes = Vec::new();
    use std::io::Read;
    if f.take(8 * 1024 * 1024).read_to_end(&mut bytes).is_err() {
        return out;
    }
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) else { return out };
    let Some(map) = json.get("appUsage").and_then(|v| v.as_object()) else { return out };
    for (id, rec) in map {
        let t = rec.get("t").and_then(|t| t.as_i64().or_else(|| t.as_f64().map(|f| f as i64)));
        if let Some(t) = t.filter(|t| *t > 0) {
            out.insert(id.clone(), to_seconds(t));
        }
    }
    out
}

/// A time that can be believed: not zero, not in the future.
pub fn believable(t: Option<i64>, now_s: i64) -> Option<i64> {
    t.filter(|t| *t > 0 && *t <= now_s)
}

/// Running wins; else the newer of the two records; else "not seen since" the install date.
pub fn merge(launcher: Option<i64>, seen: Option<i64>, running: bool, installed_at: i64) -> LastUsed {
    if running {
        return LastUsed::RunningNow;
    }
    match (launcher, seen) {
        (Some(a), Some(b)) => LastUsed::At(a.max(b)),
        (Some(t), None) | (None, Some(t)) => LastUsed::At(t),
        (None, None) => LastUsed::NotSeenSince(installed_at),
    }
}

/// True when a running program path belongs to one of the app's programs.
/// (A program may be a folder: a Flatpak app's files all count.)
pub fn is_running(programs: &[PathBuf], running: &[PathBuf]) -> bool {
    programs.iter().any(|p| running.iter().any(|r| r.starts_with(p)))
}

/// Notes today's time for every known app that is running. True if anything changed.
pub fn note_running(seen: &mut BTreeMap<String, i64>, apps: &[App], running: &[PathBuf], now_s: i64) -> bool {
    let mut changed = false;
    for a in apps {
        if is_running(&a.programs, running) && seen.get(&a.id) != Some(&now_s) {
            seen.insert(a.id.clone(), now_s);
            changed = true;
        }
    }
    if trim(seen) {
        changed = true;
    }
    changed
}

/// Drops nonsense times and keeps the newest `MAX_SEEN`. True if anything was dropped.
pub fn trim(seen: &mut BTreeMap<String, i64>) -> bool {
    let before = seen.len();
    seen.retain(|k, t| *t > 0 && !k.is_empty() && k.len() <= 300);
    if seen.len() > MAX_SEEN {
        // oldest first; equal times by name, so the result is stable
        let mut by_age: Vec<(i64, String)> = seen.iter().map(|(k, t)| (*t, k.clone())).collect();
        by_age.sort();
        for (_, k) in by_age.into_iter().take(seen.len() - MAX_SEEN) {
            seen.remove(&k);
        }
    }
    seen.len() != before
}

/// When to note and when to write, with the clock handed in (a clock that jumps
/// backwards counts as "due" and starts the count again).
#[derive(Default)]
pub struct Pacer {
    last_note: Option<i64>,
    last_persist: Option<i64>,
    last_build: Option<i64>,
    last_refresh: Option<i64>,
    dirty: bool,
}

impl Pacer {
    pub fn note_due(&mut self, now_s: i64) -> bool {
        every(&mut self.last_note, now_s, NOTE_EVERY_S)
    }

    /// Call after a note; says whether the state file should be written now.
    pub fn persist_due(&mut self, changed: bool, now_s: i64) -> bool {
        self.dirty |= changed;
        if self.dirty && every(&mut self.last_persist, now_s, PERSIST_EVERY_S) {
            self.dirty = false;
            return true;
        }
        false
    }

    /// True once if something was noted and not yet written (for the write at quit).
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// Whether a lazy inventory build may start now (at most hourly).
    pub fn build_due(&mut self, now_s: i64) -> bool {
        every(&mut self.last_build, now_s, BUILD_EVERY_S)
    }
}

impl Pacer {
    /// Whether the cached list (read at `read_at`) should be read again now: only when it is a day
    /// old, at most once a day, and never while a removal holds the password gate.
    pub fn refresh_due(&mut self, now_s: i64, read_at: i64, gate_busy: bool) -> bool {
        if gate_busy || (now_s >= read_at && now_s - read_at < REFRESH_EVERY_S) {
            return false;
        }
        every(&mut self.last_refresh, now_s, REFRESH_EVERY_S)
    }
}

fn every(last: &mut Option<i64>, now_s: i64, gap: i64) -> bool {
    match *last {
        Some(t) if now_s >= t && now_s - t < gap => false,
        _ => {
            *last = Some(now_s);
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::Origin;

    fn app(id: &str, programs: &[&str]) -> App {
        App {
            id: id.into(),
            name: id.into(),
            entries: vec![],
            origin: Origin::System,
            package: None,
            flatpak_id: None,
            flatpak_install: None,
            size: None,
            last_used: LastUsed::NotSeenSince(0),
            known_since: 0,
            basis: String::new(),
            locked: None,
            programs: programs.iter().map(PathBuf::from).collect(),
        }
    }

    #[test]
    fn the_list_is_read_again_at_most_daily_and_never_while_the_gate_is_busy() {
        let mut p = Pacer::default();
        assert!(!p.refresh_due(1000 + 3600, 1000, false), "an hour old is fresh");
        assert!(!p.refresh_due(1000 + REFRESH_EVERY_S - 1, 1000, false));
        assert!(!p.refresh_due(1000 + REFRESH_EVERY_S, 1000, true), "busy gate: skip, and the turn is not used up");
        assert!(p.refresh_due(1000 + REFRESH_EVERY_S, 1000, false));
        // the read failed to move read_at: still not twice inside a day
        assert!(!p.refresh_due(1000 + REFRESH_EVERY_S + 60, 1000, false));
        assert!(p.refresh_due(1000 + 2 * REFRESH_EVERY_S, 1000, false));
        // a list stamped in the future (clock jump) counts as old
        assert!(Pacer::default().refresh_due(500, 9000, false));
    }

    #[test]
    fn merge_rules() {
        assert_eq!(merge(Some(100), Some(200), false, 5), LastUsed::At(200));
        assert_eq!(merge(Some(300), Some(200), false, 5), LastUsed::At(300));
        assert_eq!(merge(Some(300), None, false, 5), LastUsed::At(300));
        assert_eq!(merge(None, Some(200), false, 5), LastUsed::At(200));
        assert_eq!(merge(Some(300), Some(200), true, 5), LastUsed::RunningNow);
        assert_eq!(merge(None, None, true, 5), LastUsed::RunningNow);
        assert_eq!(merge(None, None, false, 5), LastUsed::NotSeenSince(5));
    }

    #[test]
    fn a_time_in_the_future_is_ignored() {
        assert_eq!(believable(Some(2000), 1000), None);
        assert_eq!(believable(Some(0), 1000), None);
        assert_eq!(believable(Some(-4), 1000), None);
        assert_eq!(believable(Some(1000), 1000), Some(1000));
        assert_eq!(merge(believable(Some(2000), 1000), None, false, 7), LastUsed::NotSeenSince(7));
    }

    #[test]
    fn times_in_seconds_or_milliseconds() {
        assert_eq!(to_seconds(1_791_063_531), 1_791_063_531);
        assert_eq!(to_seconds(1_791_063_531_409), 1_791_063_531);
    }

    #[test]
    fn reads_the_launcher_record_from_a_fixture() {
        let f = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/apps/selene.json");
        let u = launcher_usage(&f);
        assert_eq!(u.get("example-editor"), Some(&1_790_000_000)); // milliseconds, normalised
        assert_eq!(u.get("org.example.Viewer"), Some(&1_780_000_000)); // seconds
        assert!(!u.contains_key("count-only"), "a count without a time is no record");
        assert!(!u.contains_key("zero-time"));
        assert!(!u.contains_key("bad-time"));
    }

    #[test]
    fn a_missing_or_odd_settings_file_gives_no_records() {
        let d = tempfile::tempdir().unwrap();
        assert!(launcher_usage(&d.path().join("nope.json")).is_empty());
        let f = d.path().join("s.json");
        std::fs::write(&f, "{ not json").unwrap();
        assert!(launcher_usage(&f).is_empty());
        std::fs::write(&f, r#"{"other": 1}"#).unwrap();
        assert!(launcher_usage(&f).is_empty());
        std::fs::write(&f, r#"{"appUsage": [1,2]}"#).unwrap();
        assert!(launcher_usage(&f).is_empty());
    }

    #[test]
    fn noting_running_programs() {
        let apps = vec![app("pkg:a", &["/usr/bin/a"]), app("pkg:b", &["/usr/bin/b"]), app("flatpak:c", &["/var/lib/flatpak/app/c"]), app("pkg:none", &[])];
        let running: Vec<PathBuf> = vec!["/usr/bin/a".into(), "/var/lib/flatpak/app/c/x86_64/stable/abc/files/bin/c".into(), "/usr/bin/abc".into()];
        let mut seen = BTreeMap::new();
        assert!(note_running(&mut seen, &apps, &running, 1000));
        assert_eq!(seen.get("pkg:a"), Some(&1000));
        assert_eq!(seen.get("flatpak:c"), Some(&1000));
        assert!(!seen.contains_key("pkg:b"));
        assert!(!seen.contains_key("pkg:none"), "an app with no program is never matched");
        // same minute again: nothing changed
        assert!(!note_running(&mut seen, &apps, &running, 1000));
        // a later minute moves the date
        assert!(note_running(&mut seen, &apps, &running, 1060));
        assert_eq!(seen.get("pkg:a"), Some(&1060));
        // an older note stays when the app is not running
        assert!(!note_running(&mut seen, &apps, &[], 1200));
        assert_eq!(seen.get("pkg:a"), Some(&1060));
    }

    #[test]
    fn a_file_is_not_a_prefix_of_a_longer_name() {
        assert!(!is_running(&["/usr/bin/foo".into()], &["/usr/bin/foobar".into()]));
        assert!(is_running(&["/usr/bin/foo".into()], &["/usr/bin/foo".into()]));
    }

    #[test]
    fn the_remembered_list_is_capped_and_cleaned() {
        let mut seen: BTreeMap<String, i64> = (0..2100).map(|i| (format!("pkg:{i:04}"), 1000 + i)).collect();
        seen.insert("pkg:bad".into(), -5);
        assert!(trim(&mut seen));
        assert_eq!(seen.len(), MAX_SEEN);
        assert!(!seen.contains_key("pkg:bad"));
        assert!(!seen.contains_key("pkg:0000"), "the oldest go first");
        assert!(seen.contains_key("pkg:2099"));
        assert!(!trim(&mut seen));
    }

    #[test]
    fn pacing() {
        let mut p = Pacer::default();
        assert!(p.note_due(1000));
        assert!(!p.note_due(1001));
        assert!(!p.note_due(1059));
        assert!(p.note_due(1060));
        // the clock jumped back: due again
        assert!(p.note_due(500));
        // nothing changed: never written
        assert!(!p.persist_due(false, 2000));
        // first change is written at once, later ones wait ten minutes
        assert!(p.persist_due(true, 2000));
        assert!(!p.persist_due(true, 2100));
        assert!(!p.persist_due(false, 2599));
        assert!(p.persist_due(false, 2600), "the waiting change goes out when the time is up");
        assert!(!p.persist_due(false, 9000));
        // lazy builds: hourly
        assert!(p.build_due(10_000));
        assert!(!p.build_due(13_599));
        assert!(p.build_due(13_600));
    }
}
