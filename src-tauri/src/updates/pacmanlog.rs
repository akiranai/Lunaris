//! What the package log (`/var/log/pacman.log`) says: when packages were last upgraded, and when the
//! last full system update finished. The log is world-readable; a missing, rotated or damaged log just
//! means "unknown".

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// How much of the end of the log is looked at for the last system update (the log is a few MB).
pub const TAIL_BYTES: u64 = 8 * 1024 * 1024;
/// A smaller look at the end, for the cheap "was there a new transaction" check.
pub const SMALL_TAIL_BYTES: u64 = 256 * 1024;

/// At most this many upgrade transactions are kept (the newest).
const KEEP_UPGRADES: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogFacts {
    /// The last finished transaction that upgraded at least one package.
    pub last_upgrade: Option<i64>,
    /// Every finished transaction that upgraded something, oldest first (the newest 64).
    pub upgrades: Vec<i64>,
    /// The last finished transaction after a "starting full system upgrade" line (a `pacman -Syu`).
    pub last_full_update: Option<i64>,
    /// Packages put back to an older version, with the time (the newest 64).
    pub downgrades: Vec<(i64, String)>,
}

pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `2026-12-08T14:31:44+0100` as seconds since 1970; `None` for anything else.
pub fn parse_stamp(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 24 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' || !(b[19] == b'+' || b[19] == b'-') {
        return None;
    }
    let num = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let (oh, om) = (num(20, 22)?, num(22, 24)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 || oh > 14 || om > 59 {
        return None;
    }
    let off = (oh * 3600 + om * 60) * if b[19] == b'-' { -1 } else { 1 };
    Some(days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + se - off)
}

/// Reads the log text. Lines are `[stamp] [SOURCE] message`.
pub fn parse_log(text: &str) -> LogFacts {
    let mut facts = LogFacts::default();
    let (mut upgraded, mut full) = (false, false);
    for line in text.lines() {
        let Some(rest) = line.strip_prefix('[') else { continue };
        let Some((stamp, rest)) = rest.split_once("] [") else { continue };
        let Some((source, msg)) = rest.split_once("] ") else { continue };
        match (source, msg) {
            // Every command logs a "Running" line first, so an earlier unfinished upgrade never leaks into the next one.
            ("PACMAN", m) if m.starts_with("Running ") => full = false,
            ("PACMAN", "starting full system upgrade") => full = true,
            ("ALPM", "transaction started") => upgraded = false,
            ("ALPM", m) if m.starts_with("upgraded ") => upgraded = true,
            ("ALPM", m) if m.starts_with("downgraded ") => {
                if let (Some(t), Some(name)) = (parse_stamp(stamp), m.split(' ').nth(1)) {
                    facts.downgrades.push((t, name.to_string()));
                    if facts.downgrades.len() > KEEP_UPGRADES {
                        facts.downgrades.remove(0);
                    }
                }
            }
            ("ALPM", "transaction completed") => {
                if let Some(t) = parse_stamp(stamp) {
                    if upgraded {
                        facts.last_upgrade = Some(t);
                        facts.upgrades.push(t);
                        if facts.upgrades.len() > KEEP_UPGRADES {
                            facts.upgrades.remove(0);
                        }
                    }
                    if full {
                        facts.last_full_update = Some(t);
                    }
                }
                upgraded = false;
                full = false;
            }
            _ => {}
        }
    }
    facts
}

/// The last `max` bytes of a file as text, starting at a line start. `None` when it cannot be read.
pub fn read_tail(path: &Path, max: u64) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.take(max).read_to_end(&mut buf).ok()?;
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if start > 0 {
        // Drop the cut first line.
        match text.find('\n') {
            Some(i) => text.drain(..=i),
            None => return Some(String::new()),
        };
    }
    Some(text)
}

/// The log's size and modification time (seconds): enough to tell whether it changed since the last look.
pub fn stamp_of(path: &Path) -> Option<(u64, i64)> {
    let md = std::fs::metadata(path).ok()?;
    let m = md.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    Some((md.len(), m))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = include_str!("../../tests/fixtures/pacman/pacman-log.txt");

    #[test]
    fn stamps_are_read_with_their_offset() {
        assert_eq!(parse_stamp("1970-01-01T00:00:00+0000"), Some(0));
        assert_eq!(parse_stamp("2026-12-08T14:31:44+0100"), Some(1_796_736_704));
        assert_eq!(parse_stamp("2026-12-08T14:31:44-0200"), Some(1_796_736_704 + 3 * 3600));
        for bad in ["", "2026-12-08 14:31:44+0100", "2026-13-08T14:31:44+0100", "2026-12-08T25:31:44+0100", "2026-12-08T14:31:44Z", "garbage garbage garbag"] {
            assert_eq!(parse_stamp(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_last_upgrade_and_the_last_full_update_come_from_the_right_lines() {
        let f = parse_log(LOG);
        // The last -Syu finished on the 29th at 01:18; later transactions only installed or removed things.
        assert_eq!(f.last_full_update, parse_stamp("2026-11-29T01:18:34+0100"));
        assert_eq!(f.last_upgrade, parse_stamp("2026-12-08T10:31:42+0100"));
        assert_eq!(f.upgrades, vec![parse_stamp("2026-11-29T01:18:34+0100").unwrap(), parse_stamp("2026-12-08T10:31:42+0100").unwrap()], "only transactions that upgraded something, oldest first");
    }

    #[test]
    fn only_the_newest_upgrades_are_kept() {
        let mut text = String::new();
        for i in 0..70 {
            text.push_str(&format!("[2026-01-01T00:{:02}:00+0000] [ALPM] transaction started\n[2026-01-01T00:{:02}:01+0000] [ALPM] upgraded foo (1 -> 2)\n[2026-01-01T00:{:02}:02+0000] [ALPM] transaction completed\n", i % 60, i % 60, i % 60));
        }
        let f = parse_log(&text);
        assert_eq!(f.upgrades.len(), 64);
    }

    #[test]
    fn a_full_upgrade_that_never_finished_does_not_count_for_the_next_command() {
        let text = "[2026-01-01T10:00:00+0000] [PACMAN] Running 'pacman -Syu'\n\
                    [2026-01-01T10:00:01+0000] [PACMAN] starting full system upgrade\n\
                    [2026-01-02T10:00:00+0000] [PACMAN] Running 'pacman -S foo'\n\
                    [2026-01-02T10:00:01+0000] [ALPM] transaction started\n\
                    [2026-01-02T10:00:02+0000] [ALPM] installed foo (1-1)\n\
                    [2026-01-02T10:00:03+0000] [ALPM] transaction completed\n";
        assert_eq!(parse_log(text), LogFacts::default());
    }

    #[test]
    fn only_a_completed_transaction_counts_and_an_install_is_not_an_upgrade() {
        let text = "[2026-01-02T10:00:01+0000] [ALPM] transaction started\n\
                    [2026-01-02T10:00:02+0000] [ALPM] upgraded foo (1-1 -> 1-2)\n";
        assert_eq!(parse_log(text), LogFacts::default(), "never completed");
        let ok = format!("{text}[2026-01-02T10:00:09+0000] [ALPM] transaction completed\n");
        assert_eq!(parse_log(&ok).last_upgrade, parse_stamp("2026-01-02T10:00:09+0000"));
    }

    #[test]
    fn damage_absence_and_rotation_are_just_unknown() {
        assert_eq!(parse_log(""), LogFacts::default());
        assert_eq!(parse_log("\u{0}\u{1}garbage\n[no end\n[a] [b]\n"), LogFacts::default());
        assert_eq!(read_tail(Path::new("/nonexistent/pacman.log"), 100), None);
        assert_eq!(stamp_of(Path::new("/nonexistent/pacman.log")), None);
    }

    #[test]
    fn the_tail_starts_at_a_line_start_and_a_short_file_is_whole() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("log");
        std::fs::write(&f, "first line\nsecond line\nthird line\n").unwrap();
        assert_eq!(read_tail(&f, 1000).unwrap(), "first line\nsecond line\nthird line\n");
        assert_eq!(read_tail(&f, 15).unwrap(), "third line\n", "the cut line is dropped");
        let (len, _) = stamp_of(&f).unwrap();
        assert_eq!(len, 34);
    }
}
