//! The kernel's own lines about a check of the files on a Btrfs file system ("scrub"), as the system's log has them.
//! Pure. The words were looked up in the kernel's `fs/btrfs/scrub.c` and `messages.c` from 5.15 to 7.4: before 6.16
//! most of them come without "scrub:" in front, and 5.15 leaves out the place on the drive.

use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

/// One line of the log: when (seconds since 1970), how long after the start of the PC (in microseconds, so a clock that
/// is set does no harm), in which session, and the words.
#[derive(Clone, Debug, PartialEq)]
pub struct Rec {
    pub t: i64,
    pub up_us: u64,
    pub boot: String,
    pub msg: String,
    /// The journal's own mark for this line's place in the log. The log can be read on from there, whatever the clock says.
    pub cursor: String,
}

/// A damaged place: where in the file system, and where on the drive (0 when the kernel does not say).
pub type Spot = [u64; 2];

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// The check of one drive of the file system began.
    Began(u64),
    /// It ended, with the kernel's status: 0 is the whole drive, anything else is not.
    Ended(u64, i32),
    /// A damaged place; `left`: there was no good copy to repair it from.
    Place { spot: Spot, dev: String, left: bool },
    /// The file a damaged place belongs to, once for every name and every copy of it; `None`: the kernel could not find
    /// out its name.
    Named { logical: u64, root: u64, inode: u64, path: Option<String> },
    /// A damaged place in the file system's own records, not in a file.
    Own { logical: u64 },
    /// One of the file system's copies of its first page is damaged.
    First,
    /// The part that holds the swap file was left out.
    Swap,
    /// A drive's error counter went up.
    Counted,
    /// An ordinary read (not a check) met damage. What the counter says next belongs to it.
    Read,
    /// Something else a check wrote.
    Else,
}

/// The lines of `journalctl -o json`. One without a time or a session is left out.
pub fn records(json: &[u8]) -> Vec<Rec> {
    let text = |d: &Value, k: &str| d.get(k).and_then(Value::as_str).map(str::to_string);
    json.split(|b| *b == b'\n')
        .filter_map(|l| {
            let d: Value = serde_json::from_slice(l).ok()?;
            let msg = match d.get("MESSAGE")? {
                Value::String(s) => s.clone(),
                // A file name that is not UTF-8 makes the log give the line as bytes.
                Value::Array(a) => String::from_utf8_lossy(&a.iter().filter_map(|b| b.as_u64().and_then(|n| u8::try_from(n).ok())).collect::<Vec<u8>>()).into_owned(),
                _ => return None,
            };
            let t_us: i64 = text(&d, "__REALTIME_TIMESTAMP")?.parse().ok()?;
            Some(Rec { t: t_us.div_euclid(1_000_000), up_us: text(&d, "__MONOTONIC_TIMESTAMP")?.parse().ok()?, boot: text(&d, "_BOOT_ID")?, msg, cursor: text(&d, "__CURSOR").unwrap_or_default() })
        })
        .collect()
}

struct Patterns {
    head: Regex,
    ran: Regex,
    place: Regex,
    named: Regex,
    nameless: Regex,
    own: Regex,
    counted: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| {
        let r = |s: &str| Regex::new(s).expect("fixed pattern");
        Patterns {
            // "BTRFS error (device dm-0 state M): …"; the letters after "state" say what else is going on.
            head: r(r"^BTRFS \w+ \(device ([^\s()]+)(?: state \w+)?\): (?s:(.*))$"),
            ran: r(r"^(started|finished|not finished) on devid (\d+)(?: with status: (-?\d+))?$"),
            place: r(r"^(fixed up|unable to fixup \([a-z]+\)) error at logical (\d+) on (?:dev (\S+)|mirror \d+)(?: physical (\d+))?"),
            named: r(r"^[\w/ ]+ at logical (\d+) on dev \S+, physical \d+,? root (\d+),? inode (\d+),? offset \d+,? length \d+,? links \d+ \(path: (?s:(.*))\)$"),
            nameless: r(r"^[\w/ ]+ at logical (\d+) on dev \S+, physical \d+,? root (\d+),? inode (\d+),? offset \d+: path resolving failed "),
            own: r(r"^[\w/ ]+ at logical (\d+) on dev \S+, physical \d+: metadata "),
            counted: r(r"^bdev \S+ errs: wr \d+, rd \d+, flush \d+, corrupt \d+, gen \d+"),
        }
    })
}

/// The device the line names, and what it says; `None` for anything that has nothing to do with a check.
pub fn read(msg: &str) -> Option<(&str, What)> {
    let p = patterns();
    let c = p.head.captures(msg)?;
    let (dev, all) = (c.get(1)?.as_str(), c.get(2)?.as_str());
    let (marked, rest) = all.strip_prefix("scrub: ").map_or((false, all), |r| (true, r));
    let n = |c: &regex::Captures, i: usize| c.get(i).and_then(|m| m.as_str().parse::<u64>().ok());
    if let Some(c) = p.ran.captures(rest).filter(|_| marked) {
        let id = n(&c, 2)?;
        return Some((dev, match (&c[1], c.get(3).and_then(|m| m.as_str().parse().ok())) {
            ("started", _) => What::Began(id),
            // The number counts, not the word: 0 is the only one that means the whole drive was read.
            (_, Some(status)) => What::Ended(id, status),
            _ => What::Else,
        }));
    }
    if let Some(c) = p.place.captures(rest) {
        return Some((dev, What::Place { spot: [n(&c, 2)?, n(&c, 4).unwrap_or(0)], dev: c.get(3).map_or(String::new(), |m| m.as_str().trim_end_matches(',').to_string()), left: &c[1] != "fixed up" }));
    }
    if let Some(c) = p.named.captures(rest) {
        return Some((dev, What::Named { logical: n(&c, 1)?, root: n(&c, 2)?, inode: n(&c, 3)?, path: Some(c[4].to_string()) }));
    }
    if let Some(c) = p.nameless.captures(rest) {
        return Some((dev, What::Named { logical: n(&c, 1)?, root: n(&c, 2)?, inode: n(&c, 3)?, path: None }));
    }
    if let Some(c) = p.own.captures(rest) {
        return Some((dev, What::Own { logical: n(&c, 1)? }));
    }
    if p.counted.is_match(rest) {
        return Some((dev, What::Counted));
    }
    if rest.starts_with("skipping scrub of block group ") && rest.ends_with("due to active swapfile") {
        return Some((dev, What::Swap));
    }
    if rest.starts_with("super block at physical ") {
        return Some((dev, What::First));
    }
    if rest.starts_with("csum failed ") || rest.starts_with("csum hole found ") || rest.starts_with("checksum verify failed ") || rest.starts_with("parent transid verify failed ") {
        return Some((dev, What::Read));
    }
    (marked || rest.starts_with("unrepaired sectors detected") || rest.starts_with("tree block ")).then_some((dev, What::Else))
}

/// The file system this device was started with, from the line newer kernels write when it is mounted (6.6 does not).
pub fn mounted(msg: &str) -> Option<(&str, &str)> {
    let c = patterns().head.captures(msg)?;
    Some((c.get(1)?.as_str(), c.get(2)?.as_str().strip_prefix("first mount of filesystem ")?.trim()))
}

/// A block of a very old file system that lies across a border, so that a check skips it. Every check says so again: the
/// page mentions it, a notice would be one each month.
pub fn old_layout(msg: &str) -> bool {
    msg.contains("tree block ") && (msg.contains(" crosses stripe boundary ") || msg.contains(" spanning stripes, ignored"))
}

/// "scrub_stripe_report_errors: 40 callbacks suppressed": the kernel left out lines about damaged places.
pub fn left_out(msg: &str) -> bool {
    msg.starts_with("scrub") && msg.ends_with(" callbacks suppressed")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEV: &str = "/dev/mapper/example-root";

    fn what(msg: &str) -> What {
        read(msg).unwrap_or_else(|| panic!("not read: {msg}")).1
    }

    #[test]
    fn the_start_and_the_end_are_read_and_only_status_0_is_a_whole_check() {
        assert_eq!(read("BTRFS info (device dm-0): scrub: started on devid 1"), Some(("dm-0", What::Began(1))));
        assert_eq!(read("BTRFS info (device sda2 state M): scrub: finished on devid 2 with status: 0"), Some(("sda2", What::Ended(2, 0))));
        assert_eq!(what("BTRFS info (device dm-0): scrub: not finished on devid 1 with status: -125"), What::Ended(1, -125));
        // Whatever the word says, the number is what counts.
        assert_eq!(what("BTRFS info (device dm-0): scrub: finished on devid 1 with status: -4"), What::Ended(1, -4));
        assert_eq!(what("BTRFS info (device dm-0): scrub: finished on devid 1"), What::Else, "without a number nothing is known");
        for other in ["scrub: started on devid 1", "BTRFS info (device dm-0): using crc32c (crc32c-lib) checksum algorithm", "EXT4-fs (dm-0): mounted filesystem", ""] {
            assert_eq!(read(other), None, "{other}");
        }
    }

    #[test]
    fn damaged_places_are_read_as_every_kernel_since_5_15_writes_them() {
        let place = |spot, dev: &str, left| What::Place { spot, dev: dev.into(), left };
        assert_eq!(what(&format!("BTRFS error (device dm-0): scrub: unable to fixup (regular) error at logical 405158551552 on dev {DEV} physical 407314423808")), place([405158551552, 407314423808], DEV, true));
        assert_eq!(what(&format!("BTRFS error (device dm-0): unable to fixup (regular) error at logical 4096 on dev {DEV}")), place([4096, 0], DEV, true), "5.15");
        assert_eq!(what(&format!("BTRFS error (device dm-0): fixed up error at logical 4096 on dev {DEV} physical 8192")), place([4096, 8192], DEV, false));
        assert_eq!(what("BTRFS error (device dm-0): scrub: fixed up error at logical 4096 on mirror 2"), place([4096, 0], "", false));
    }

    #[test]
    fn a_files_name_is_read_whole_whatever_is_in_it() {
        let named = |path: &str| What::Named { logical: 4096, root: 256, inode: 300, path: Some(path.into()) };
        let new = |path: &str| format!("BTRFS warning (device dm-0): scrub: checksum error at logical 4096 on dev {DEV}, physical 8192 root 256 inode 300 offset 0 length 4096 links 3 (path: {path})");
        let old = |path: &str| format!("BTRFS warning (device dm-0): i/o error at logical 4096 on dev {DEV}, physical 8192, root 256, inode 300, offset 0, length 4096, links 1 (path: {path})");
        for path in ["maren/films/Example (2024).mkv", "a) b (path: c)", "two\nlines", "é"] {
            assert_eq!((what(&new(path)), what(&old(path))), (named(path), named(path)), "{path}");
        }
        // No name, and damage in the file system's own records.
        assert_eq!(what(&format!("BTRFS warning (device dm-0): scrub: checksum error at logical 4096 on dev {DEV}, physical 8192 root 256 inode 300 offset 0: path resolving failed with ret=-2")), What::Named { logical: 4096, root: 256, inode: 300, path: None });
        assert_eq!(what(&format!("BTRFS warning (device dm-0): checksum error at logical 4096 on dev {DEV}, physical 8192: metadata leaf (level 0) in tree 5")), What::Own { logical: 4096 });
        assert_eq!(what("BTRFS error (device dm-0): scrub: super block at physical 65536 devid 1 has bad csum"), What::First);
    }

    #[test]
    fn counters_ordinary_reads_and_what_was_left_out() {
        assert_eq!(what(&format!("BTRFS error (device dm-0): bdev {DEV} errs: wr 1, rd 2, flush 0, corrupt 154, gen 3")), What::Counted);
        assert_eq!(what("BTRFS warning (device dm-0): csum failed root 256 ino 300 off 0 csum 0x1 expected csum 0x2 mirror 1"), What::Read);
        assert_eq!(what("BTRFS warning (device dm-0): scrub: skipping scrub of block group 1104150528 due to active swapfile"), What::Swap);
        assert_eq!(what("BTRFS error (device dm-0): scrub: something a later kernel says"), What::Else);
        assert_eq!(mounted("BTRFS info (device dm-0): first mount of filesystem 0f0e0d0c-1111-2222-3333-444455556666"), Some(("dm-0", "0f0e0d0c-1111-2222-3333-444455556666")));
        assert_eq!(mounted("BTRFS info (device dm-0): last unmount of filesystem x"), None);
        assert!(left_out("scrub_stripe_report_errors: 40 callbacks suppressed") && !left_out("_btrfs_printk: 665 callbacks suppressed"));
    }

    #[test]
    fn the_logs_json_is_read_also_when_a_name_is_not_utf8() {
        let json = br#"{"__REALTIME_TIMESTAMP":"1798118503123456","__MONOTONIC_TIMESTAMP":"77000000","_BOOT_ID":"b1","MESSAGE":"hello","__CURSOR":"s=1"}
{"__REALTIME_TIMESTAMP":"1798118504000000","__MONOTONIC_TIMESTAMP":"78000000","_BOOT_ID":"b1","MESSAGE":[104,105,255]}
{"MESSAGE":"no time"}
not json
"#;
        let r = records(json);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0], Rec { t: 1798118503, up_us: 77_000_000, boot: "b1".into(), msg: "hello".into(), cursor: "s=1".into() });
        assert_eq!(r[1].msg, "hi\u{fffd}");
    }
}
