//! Reads the month's figures from the stores for `letter::build`. Each figure is `Some` only when its source
//! could be read and reaches back to the start of the month: a log cut at its start, a missing file or a
//! store that began later than the month all give `None` (left out of the letter), never zero.

use super::months::month_bounds;
use super::Inputs;
use crate::actionlog::{ActionEntry, ALERT_ACTION};
use crate::changes::{timeline, ChangeLog, Event, K_CRASHES};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// How much of the end of each log is read.
const TAIL: u64 = 4 * 1024 * 1024;
/// "What changed?" notes count from the first day they were kept; a month that began before that is partial.
const NOTES_SLACK_S: i64 = 86_400;

/// The end of a file as text, from a whole line, and whether the start of the file was cut off.
fn tail(path: &Path) -> Option<(String, bool)> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(TAIL);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.take(TAIL).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    if start == 0 {
        return Some((text, false));
    }
    Some((text.split_once('\n').map_or(String::new(), |x| x.1.to_string()), true))
}

/// Whether a log read from its end reaches back to `from`: it was not cut, or its first line is that old.
pub fn reaches(first_time: Option<i64>, cut: bool, from: i64) -> bool {
    !cut || first_time.is_some_and(|t| t <= from)
}

/// The alert lines of the month, `None` unless the action log is there and reaches back to the month's start.
pub fn alerts_in(path: &Path, from: i64, to: i64) -> Option<u32> {
    let (text, cut) = match tail(path) {
        Some(x) => x,
        None if !path.exists() => (String::new(), false),
        None => return None,
    };
    let entries: Vec<ActionEntry> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    if !reaches(entries.first().map(|e| e.time), cut, from) {
        return None;
    }
    Some(entries.iter().filter(|e| e.action == ALERT_ACTION && e.time >= from && e.time < to).count() as u32)
}

/// The package runs of the month, `None` unless the log is there and reaches back to the month's start.
pub fn packages_in(path: &Path, from: i64, to: i64) -> Option<Vec<Event>> {
    let (text, cut) = tail(path)?;
    let first = text.lines().find_map(|l| crate::updates::pacmanlog::parse_stamp(l.strip_prefix('[')?.split_once(']')?.0));
    reaches(first, cut, from).then(|| timeline::package_runs(&text, from, to - 1))
}

/// Everything for the month `(year, month)`; `base` carries the sources held in memory (games, day figures, free space).
pub fn gather(paths: &crate::paths::Paths, pacman_log: &Path, log: &ChangeLog, base: Inputs, year: i32, month: u32, off: &dyn Fn(i64) -> i64) -> Inputs {
    let (from, to) = month_bounds(year, month, off);
    // The kept notes: readable, and the noting began before the month did (apart from a day's slack).
    let (notes, started) = log.notes_between(from, to - 1);
    let notes = log.notes_between_checked(from, to - 1).filter(|_| started > 0 && started <= from + NOTES_SLACK_S).map(|_| notes);
    let pkg = packages_in(pacman_log, from, to);
    let crashes = notes.as_ref().map(|n| n.iter().filter(|e| e.kind == K_CRASHES).count() as u32);
    let updates = pkg.as_ref().map(|p| p.iter().filter(|e| e.title.starts_with("Updated")).count() as u32);
    let events = match (&notes, &pkg) {
        (Some(n), Some(p)) => Some(n.iter().chain(p).cloned().collect()),
        _ => None,
    };
    Inputs { events, updates, alerts: alerts_in(&crate::actionlog::log_path(paths), from, to), crashes, ..base }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_that_was_cut_must_still_reach_the_start_of_the_month() {
        assert!(reaches(Some(100), true, 200));
        assert!(!reaches(Some(300), true, 200), "its first kept line is after the month began");
        assert!(!reaches(None, true, 200));
        assert!(reaches(None, false, 200), "a whole file that holds nothing is a true nothing");
        assert!(reaches(Some(300), false, 200), "the log began after the month began, with nothing lost");
    }

    fn entry(t: i64, action: &str) -> String {
        serde_json::to_string(&ActionEntry { time: t, action: action.into(), target: String::new(), freed_bytes: 0, ok: true, message: "m".into() }).unwrap() + "\n"
    }

    #[test]
    fn alerts_are_counted_in_the_month_and_a_missing_log_is_nothing_but_an_unreadable_one_is_unknown() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("actions.log");
        assert_eq!(alerts_in(&p, 1000, 2000), Some(0), "no log yet: nothing happened");
        std::fs::write(&p, [entry(900, "alert"), entry(1000, "alert"), entry(1500, "trash"), entry(1999, "alert"), entry(2000, "alert")].concat()).unwrap();
        assert_eq!(alerts_in(&p, 1000, 2000), Some(2));
        let dir = d.path().join("adir");
        std::fs::create_dir(&dir).unwrap();
        assert_eq!(alerts_in(&dir, 1000, 2000), None);
    }

    #[test]
    fn package_runs_need_the_log_and_count_the_month_only() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("pacman.log");
        assert!(packages_in(&p, 0, 10).is_none(), "no package log: unknown");
        let log = "[2026-11-05T10:00:00+0000] [PACMAN] Running 'pacman -Syu'\n[2026-11-05T10:00:01+0000] [ALPM] transaction started\n[2026-11-05T10:00:02+0000] [ALPM] upgraded mesa (1 -> 2)\n[2026-11-05T10:00:03+0000] [ALPM] transaction completed\n[2026-12-05T10:00:00+0000] [PACMAN] Running 'pacman -Syu'\n[2026-12-05T10:00:01+0000] [ALPM] transaction started\n[2026-12-05T10:00:02+0000] [ALPM] upgraded mesa (2 -> 3)\n[2026-12-05T10:00:03+0000] [ALPM] transaction completed\n";
        std::fs::write(&p, log).unwrap();
        let from = crate::updates::pacmanlog::parse_stamp("2026-11-01T00:00:00+0000").unwrap();
        let to = crate::updates::pacmanlog::parse_stamp("2026-12-01T00:00:00+0000").unwrap();
        let runs = packages_in(&p, from, to).unwrap();
        assert_eq!(runs.len(), 1);
        assert!(runs[0].title.starts_with("Updated"));
    }
}
