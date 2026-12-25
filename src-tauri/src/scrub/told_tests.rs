//! The whole way from the kernel's lines and the drives' counters to the notice and the page: damage that is new is
//! always told, whatever else a check met. When it is not certain that something is old, it is told once more.

use super::run::tests::{one_file, Log, DEV, PLACES};
use super::tests::{later, ran, Pc};
use super::volumes::tests::SALT;
use super::*;
use crate::health::{fscount, DriveHealth, Verdict};
use crate::hub::{AlertHub, Shared};

const T: i64 = 1_798_118_503;
const DAY: i64 = 86_400;
const MONTH: i64 = 30 * DAY;

#[derive(Default)]
struct Heard(Mutex<Vec<String>>);
impl crate::notify::Notifier for Heard {
    fn notify(&self, title: &str, body: &str, _: bool, _: bool) -> bool {
        lock(&self.0).push(format!("{title}. {body}"));
        true
    }
}

/// A PC on which Lunaris has already looked once: one file with five damaged places, the counter at 168.
struct Room {
    pc: Arc<Pc>,
    checks: Arc<Checks>,
    hub: AlertHub,
    heard: Arc<Heard>,
    _own: tempfile::TempDir,
}

impl Room {
    fn with(pc: Arc<Pc>, log: Log) -> Room {
        let own = tempfile::tempdir().unwrap();
        pc.says(log);
        let checks = Arc::new(pc.checks());
        let heard = Arc::new(Heard::default());
        let shared = Arc::new(Shared::new(Paths::under(own.path()), Default::default(), Default::default(), None));
        let sounds = Arc::new(crate::runner::FakeRunner::new().reply(&["pw-play"], 0, b"", b""));
        let hub = AlertHub::new(shared, heard.clone(), sounds, "/b".into());
        hub.set_file_checks(checks.clone());
        let r = Room { pc, checks, hub, heard, _own: own };
        assert_eq!(r.look(T + 4000), "", "the first look is no news");
        r
    }

    fn new() -> Room {
        let pc = Pc::new();
        pc.counter(168);
        Room::with(pc, one_file(163))
    }

    fn drives(&self) -> Vec<DriveHealth> {
        let mut v = vec![DriveHealth { id: "a".into(), model: "Example SSD".into(), device: "/dev/nvme0n1".into(), verdict: Verdict::Healthy, reason: "no warnings, no errors".into(), ..Default::default() }];
        fscount::attach(&mut v, &fscount::read(&self.pc.places(), SALT), &self.pc.places().block, SALT);
        v
    }

    /// The hourly look; what was told in it.
    fn look(&self, now: i64) -> String {
        self.hub.check_drive_health(&self.drives(), now);
        self.heard()
    }

    fn heard(&self) -> String {
        std::mem::take(&mut *lock(&self.heard.0)).join(" | ")
    }

    /// The drive as the page shows it.
    fn page(&self) -> DriveHealth {
        let mut v = self.drives();
        let said = self.checks.briefs();
        v.iter_mut().flat_map(|d| &mut d.files).for_each(|f| f.check = f.volume.as_ref().and_then(|k| said.get(k)).cloned());
        fscount::settle(&mut v, &self.hub.fs_counts());
        v.remove(0)
    }

    /// "I checked this drive", at the count that is there now.
    fn press(&self) {
        let now = fscount::read(&self.pc.places(), SALT);
        assert_eq!(self.hub.drive_checked(&now[0].parts, &now), fscount::Checked::Remembered);
    }

    /// The check of the month: it meets the same five places again, and what `also` puts in before its end.
    fn check(&self, from: u64, s: i64, also: impl FnOnce(&mut Log)) {
        let mut l = one_file(from);
        let end = l.0.pop().unwrap();
        also(&mut l);
        l.0.push(end);
        self.pc.says(later(l, s));
    }
}

/// That check in two parts: it meets two of the five places, and later the other three.
fn halves(from: u64, s: i64) -> (Log, Log) {
    let (mut one, mut two) = (later(one_file(from), s).0, Vec::new());
    for i in [111, 110, 109, 108, 5, 4, 3] {
        two.insert(0, one.remove(i));
    }
    let (end, late) = two.split_last_mut().unwrap();
    assert!(end.msg.contains("finished") && late.len() == 6);
    late.iter_mut().for_each(|r| (r.t, r.up_us) = (r.t + 100, r.up_us + 100_000_000));
    (Log(one), Log(two))
}

fn errs(l: &mut Log, s: f64, [wr, rd, flush, corrupt, gen]: [u64; 5]) {
    l.at("now", s, &format!("BTRFS error (device dm-0): bdev {DEV} errs: wr {wr}, rd {rd}, flush {flush}, corrupt {corrupt}, gen {gen}"));
}

#[test]
fn the_same_damage_met_again_is_quiet_also_when_lunaris_looked_in_the_middle_of_it() {
    let r = Room::new();
    r.check(168, MONTH, |_| {});
    r.pc.counter(173);
    assert_eq!(r.look(T + MONTH + 600), "");
    // The next month a look falls into it: two of the five are counted by then.
    let (l, rest) = halves(173, 2 * MONTH);
    r.pc.says(l);
    r.pc.tool_runs(true);
    r.pc.counter(175);
    assert_eq!(r.look(T + 2 * MONTH + 101), "");
    r.pc.says(rest);
    r.pc.tool_runs(false);
    r.pc.counter(178);
    assert_eq!(r.look(T + 2 * MONTH + 600), "");
    assert_eq!(r.page().files[0].level, fscount::Level::Watch, "nothing rose");
}

#[test]
fn failed_writes_reads_and_flushes_during_a_check_are_always_told() {
    // Written during the check, each with its own line, as if the check had done it.
    for (what, n) in [("write", 0), ("read", 1), ("flush", 2), ("old data", 4)] {
        let r = Room::new();
        let mut stood = [0, 0, 0, 173, 0];
        r.check(168, MONTH, |l| {
            for i in 0..2 {
                stood[n] += 1;
                errs(l, 200.0 + f64::from(i), stood);
            }
        });
        r.pc.counters(1, stood);
        let told = r.look(T + MONTH + 600);
        assert!(told.starts_with("Example SSD: its file system counted "), "{what}: {told}");
        assert_eq!(told.contains("Reading or writing failed. Back up what matters."), n < 3, "{what}: {told}");
        assert_eq!(r.look(T + MONTH + 4200), "", "once");
    }
}

#[test]
fn damage_that_ordinary_reading_met_before_during_or_after_a_check_is_told() {
    let read = |l: &mut Log, s: f64| {
        l.at("now", s, "BTRFS warning (device dm-0): csum failed root 256 ino 300 off 0 csum 0x1 expected csum 0x2 mirror 1");
    };
    // During it: 173 by the check, 175 by a program that read a file.
    let r = Room::new();
    r.check(168, MONTH, |l| {
        read(l, 200.0);
        l.counted(200.0, 174).counted(200.0, 175);
    });
    r.pc.counter(175);
    assert!(r.look(T + MONTH + 600).contains("Example SSD: its file system counted "));
    // Before it began, and after it ended, but before the look.
    for from in [168, 171] {
        let r = Room::new();
        r.check(from, MONTH, |_| {});
        r.pc.counter(176);
        assert!(r.look(T + MONTH + 600).starts_with("Example SSD: its file system counted 3 more errors."), "{from}");
    }
    // The kernels from 6.4 to 6.15 do not count what a check meets: the rise is all from reading.
    let r = Room::new();
    let mut l = later(one_file(168), MONTH);
    l.0.retain(|x| !x.msg.contains(" errs: "));
    r.pc.says(l);
    r.pc.counter(173);
    assert!(r.look(T + MONTH + 600).starts_with("Example SSD: its file system counted 5 more errors."));
}

#[test]
fn i_checked_this_drive_uses_up_what_a_check_may_add_quietly() {
    // After the check, before the look that would have used it.
    let r = Room::new();
    r.check(168, MONTH, |_| {});
    r.pc.counter(173);
    r.checks.refresh(T + MONTH + 400, false);
    r.press();
    r.pc.counter(177);
    assert!(r.look(T + MONTH + 3600).starts_with("Example SSD: its file system counted 4 more errors."));
    // In the middle of it, at two of the five; then the other three, and two that ordinary reading met.
    let r = Room::new();
    let (l, rest) = halves(168, MONTH);
    r.pc.says(l);
    r.pc.tool_runs(true);
    r.pc.counter(170);
    r.press();
    r.pc.says(rest);
    r.pc.tool_runs(false);
    r.pc.counter(175);
    assert!(r.look(T + MONTH + 3600).starts_with("Example SSD: its file system counted 2 more errors."));
    // And nothing is left over for later.
    r.pc.counter(180);
    assert!(r.look(T + MONTH + 7200).starts_with("Example SSD: its file system counted 5 more errors."));
}

#[test]
fn a_new_place_is_told_also_when_the_owner_pressed_before_it_was() {
    let r = Room::new();
    r.check(168, MONTH, |l| {
        l.place(200.0, 7_000_000, true).named(200.0, 7_000_000, 256, 42, "maren/papers/Example.odt").counted(200.0, 174);
    });
    r.pc.counter(174);
    r.press();
    assert!(r.look(T + MONTH + 600).starts_with("Example SSD: a check found 1 damaged place."));
}

#[test]
fn new_damage_at_a_place_where_another_file_lies_now_is_told() {
    // The first check of the month after, with these names at these places.
    let next = |names: &[(usize, u64, u64, &str)]| {
        let r = Room::new();
        let mut l = one_file(168);
        l.0.retain(|x| !x.msg.contains("(path: "));
        let at = l.0.len() - 6;
        let mut named = Log::default();
        for (i, root, inode, path) in names {
            named.named(100.1, PLACES[*i], *root, *inode, path);
        }
        l.0.splice(at..at, named.0);
        r.pc.says(later(l, MONTH));
        r.pc.counter(173);
        r.look(T + MONTH + 600)
    };
    const FILE: u64 = 1_283_062;
    let old = "maren/films/Example.mkv";
    assert_eq!(next(&[(0, 256, FILE, old), (1, 256, FILE, old)]), "", "the same file; the other three had no name before either");
    assert_eq!(next(&[(0, 256, FILE, "maren/films/Renamed.mkv"), (1, 272, FILE, old)]), "", "renamed, and one that only a snapshot still has");
    assert_eq!(next(&[(0, 256, FILE, old), (1, 256, FILE, old), (4, 256, FILE, old)]), "", "one that had no name turns out to be of the file that was told");
    let other = next(&[(0, 256, FILE, old), (1, 256, 77, "maren/papers/Example.odt")]);
    assert!(other.contains("found 1 damaged place"), "another file lies there now: {other}");
    let other = next(&[(0, 256, FILE, old), (1, 256, FILE, old), (3, 256, 77, "maren/papers/Example.odt")]);
    assert!(other.contains("found 1 damaged place"), "a file nobody was told of: {other}");
    let gone = next(&[(0, 256, FILE, old)]);
    assert!(gone.contains("found 1 damaged place"), "it had a name before and has none now: {gone}");
}

#[test]
fn a_damaged_copy_of_the_first_page_and_damaged_own_records_are_told_once_a_check() {
    for (line, words) in [
        ("BTRFS error (device dm-0): scrub: super block at physical 65536 devid 1 has bad csum", "Example SSD: a check found damage in the file system's own records."),
        ("BTRFS error (device dm-0): scrub: something a later kernel says", "Example SSD: the system wrote a warning during a check."),
    ] {
        let pc = Pc::new();
        pc.counter(0);
        let r = Room::with(pc, ran(0.0, 300.0, 0));
        let mut l = ran(0.0, 300.0, 0);
        let end = l.0.pop().unwrap();
        l.at("now", 1.0, line);
        l.0.push(end);
        r.pc.says(later(l, MONTH));
        let told = r.look(T + MONTH + 600);
        assert!(told.starts_with(words), "{told}");
        assert_eq!(r.look(T + MONTH + 4200), "", "once");
        assert!(!r.checks.report().checks[0].last.as_ref().unwrap().clean());
    }
    // A plain word from a later kernel is no warning.
    let pc = Pc::new();
    pc.counter(0);
    let r = Room::with(pc, ran(0.0, 300.0, 0));
    let mut l = ran(0.0, 300.0, 0);
    l.at("now", 1.0, "BTRFS info (device dm-0): scrub: something a later kernel says");
    l.0.swap(1, 2);
    r.pc.says(later(l, MONTH));
    assert_eq!(r.look(T + MONTH + 600), "");
}

#[test]
fn what_every_check_says_of_a_very_old_file_system_is_no_news_and_another_warning_is() {
    let month = |room: &Room, n: i64, line: &str| {
        let mut l = Log::default();
        l.began(0.0, 1).at("now", 60.0, line).ended(377.0, 1, 0);
        room.pc.says(later(l, n * MONTH));
        room.look(T + n * MONTH + 600)
    };
    for old in ["BTRFS warning (device dm-0): tree block at 30605312 crosses stripe boundary 30605312", "BTRFS error (device dm-0): scrub: tree block 30605312 spanning stripes, ignored. logical=30605312"] {
        let room = Room::new();
        assert_eq!([1, 2, 3].map(|n| month(&room, n, old)), ["", "", ""], "{old}");
        let last = room.checks.report().checks.remove(0).last.unwrap();
        assert!(last.noise && !last.clean(), "the page does not call it clean: that block was not checked");
        assert!(month(&room, 4, "BTRFS warning (device dm-0): scrub: something not seen before").contains("the system wrote a warning"));
    }
}

#[test]
fn while_a_check_runs_or_was_not_looked_at_the_drive_keeps_its_verdict_and_the_note_says_so() {
    let r = Room::new();
    r.press();
    let before = r.page();
    assert_eq!((before.verdict, before.files[0].level), (Verdict::Healthy, fscount::Level::Quiet));
    let (l, rest) = halves(168, MONTH);
    r.pc.says(l);
    r.pc.tool_runs(true);
    r.pc.counter(170);
    r.checks.before_counters(T + MONTH + 101);
    let v = r.page();
    assert_eq!((v.verdict, v.files[0].level), (before.verdict, before.files[0].level), "{}", v.files[0].note);
    assert!(v.files[0].note.contains("A check of its files is under way. Lunaris will tell you what it finds.") && !v.files[0].note.contains("went up"), "{}", v.files[0].note);
    assert!(v.reason.starts_with("a check of its files is under way"), "it is not simply called healthy: {}", v.reason);
    // Over, and not looked at yet.
    r.pc.says(rest);
    r.pc.tool_runs(false);
    r.pc.counter(173);
    r.checks.poll(T + MONTH + 400);
    let v = r.page();
    assert_eq!(v.verdict, before.verdict);
    assert!(v.files[0].note.contains("A check of its files has just ended. Lunaris looks at what it found within minutes.") && !v.files[0].note.contains("went up"), "{}", v.files[0].note);
    assert_eq!(r.look(T + MONTH + 600), "");
    assert!(!r.page().files[0].note.contains("ended"));
    // Failed writes are not put off until then.
    let r = Room::new();
    r.pc.says(later({ let mut l = Log::default(); l.began(0.0, 1); l }, MONTH));
    r.pc.tool_runs(true);
    r.pc.counters(1, [3, 0, 0, 168, 0]);
    r.checks.poll(T + MONTH + 101);
    assert_eq!(r.page().verdict, Verdict::Attention);
}

#[test]
fn a_clock_that_was_wrong_hides_no_check() {
    // The clock was ten years ahead when the last check ran, and Lunaris saw it like that.
    let ahead = |mut l: Log, s: i64| {
        l.0.iter_mut().for_each(|r| r.t += s);
        l
    };
    let pc = Pc::new();
    pc.counter(168);
    let r = Room::with(pc, one_file(163));
    r.pc.says(ahead(later(ran(0.0, 300.0, 0), 5000), 3650 * DAY));
    r.checks.refresh(T + 5400 + 3650 * DAY, true);
    // Set right: a check with damage in it, hours before Lunaris looks again.
    let mut l = Log::default();
    l.began(0.0, 1).place(9.0, 4096, true).named(9.0, 4096, 256, 42, "maren/papers/Example.odt").counted(9.0, 169).ended(300.0, 1, 0);
    r.pc.says(later(l, 9000));
    r.pc.counter(169);
    let told = r.look(T + 9000 + 4 * 3600);
    assert!(told.contains("found 1 damaged place"), "{told}");
    assert_eq!(r.checks.report().checks[0].last.as_ref().unwrap().left, 1);
    // Set back in the middle of a check: its lines are still all read.
    let r = Room::new();
    let mut l = Log::default();
    l.began(0.0, 1);
    let mut rest = Log::default();
    rest.place(9.0, 4096, true).counted(9.0, 169).ended(300.0, 1, 0);
    r.pc.says(later(l, 9000));
    r.pc.says(ahead(later(rest, 9000), -400 * DAY));
    r.pc.counter(169);
    assert!(r.look(T + 9600).contains("found 1 damaged place"));
}

#[test]
fn a_check_that_went_on_after_a_pause_keeps_the_file_found_before_it() {
    let r = Room::new();
    let mut l = Log::default();
    l.began(0.0, 1).place(9.0, 4096, true).named(9.0, 4096, 256, 42, "maren/papers/Example.odt").counted(9.0, 169).ended(30.0, 1, -125);
    r.pc.says(later(l, 9000));
    r.pc.counter(169);
    assert!(r.look(T + 9100).contains("found 1 damaged place"));
    // The rest of the drive has a damaged file as well.
    let mut l = Log::default();
    l.began(0.0, 1).place(9.0, 90_112, true).named(9.0, 90_112, 256, 43, "maren/papers/Second.odt").counted(9.0, 170).ended(300.0, 1, 0);
    r.pc.says(later(l, 9200));
    r.pc.counter(170);
    assert!(r.look(T + 9600).contains("found 1 damaged place"));
    let last = r.checks.report().checks.remove(0).last.unwrap();
    let names = |v: &[run::File]| v.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
    assert_eq!((names(&last.files), names(&last.earlier_files)), (vec!["/home/maren/papers/Second.odt".to_string()], vec!["/home/maren/papers/Example.odt".to_string()]));
    assert_eq!((last.left, last.earlier, last.open_places()), (1, 1, 2));
    assert!(r.page().files[0].note.contains("found damage in 2 places"), "{}", r.page().files[0].note);
}

#[test]
fn a_file_system_on_two_drives_adds_up_and_each_copy_is_a_place_of_its_own() {
    let pc = Pc::new();
    pc.second_drive();
    pc.counters(1, [0; 5]);
    // Each file is on both drives. The copy on the second one is damaged; on the first it is good.
    let check = |copies: &[(&str, &str)], from: u64| {
        let mut l = Log::default();
        l.began(0.0, 1).began(0.1, 2);
        for (i, (dev, what)) in copies.iter().enumerate() {
            l.at("now", 5.0, &format!("BTRFS error (device dm-0): scrub: {what} error at logical 4096 on dev {dev} physical 8192"));
            l.at("now", 5.0, &format!("BTRFS warning (device dm-0): scrub: checksum error at logical 4096 on dev {dev}, physical 8192 root 256 inode 300 offset 0 length 4096 links 1 (path: maren/a.mkv)"));
            l.at("now", 5.0, &format!("BTRFS error (device dm-0): bdev {dev} errs: wr 0, rd 0, flush 0, corrupt {}, gen 0", from + i as u64));
        }
        l.ended(100.0, 2, 0).ended(300.0, 1, 0);
        l
    };
    const TWO: &str = "/dev/sdb";
    let r = Room::with(pc, Log::default());
    r.pc.says(later(check(&[(TWO, "unable to fixup (regular)")], 1), 5000));
    r.pc.counters(2, [0, 0, 0, 1, 0]);
    let told = r.look(T + 5600);
    assert!(told.starts_with("A volume on 2 drives: its file system counted 1 more error. A check of the files found 1 damaged place."), "{told}");
    let c = r.checks.report().checks.remove(0);
    assert_eq!((c.disks.len(), c.last.as_ref().map(|l| (l.drives, l.of, l.took_s, l.left, l.end))), (2, Some((2, 2, 300, 1, End::Finished))), "one check, over when both are");
    // The same copy again: quiet. The other copy, at the same place of the other drive: new.
    r.pc.says(later(check(&[(TWO, "unable to fixup (regular)")], 2), MONTH));
    r.pc.counters(2, [0, 0, 0, 2, 0]);
    assert_eq!(r.look(T + MONTH + 600), "");
    r.pc.says(later(check(&[(TWO, "unable to fixup (regular)"), (DEV, "unable to fixup (regular)")], 1), 2 * MONTH));
    r.pc.counters(2, [0, 0, 0, 3, 0]);
    r.pc.counters(1, [0, 0, 0, 1, 0]);
    let told = r.look(T + 2 * MONTH + 600);
    assert!(told.starts_with("A volume on 2 drives: its file system counted 1 more error. A check of the files found 1 damaged place."), "{told}");
    assert_eq!(r.checks.report().checks[0].last.as_ref().unwrap().left, 2);
    // Only one of the two ended well: that is no whole check.
    let mut l = Log::default();
    l.began(0.0, 1).began(0.1, 2).ended(50.0, 2, -5).ended(300.0, 1, 0);
    r.pc.says(later(l, 3 * MONTH));
    r.checks.refresh(T + 3 * MONTH + 600, true);
    assert_eq!(r.checks.report().checks[0].last.as_ref().unwrap().end, End::Failed);
}

#[test]
fn a_place_without_a_name_that_was_found_clean_and_is_damaged_again_is_told_again() {
    // One place, for which the kernel names no file, or a check of everything that finds nothing.
    let check = |s: i64, counted: Option<u64>| {
        let mut l = Log::default();
        l.began(0.0, 1);
        if let Some(n) = counted {
            l.place(9.0, 4096, true).counted(9.0, n);
        }
        l.ended(300.0, 1, 0);
        later(l, s)
    };
    let told = |r: &Room, n: i64| r.look(T + n * MONTH + 600).contains("found 1 damaged place");
    let start = || {
        let pc = Pc::new();
        pc.counter(0);
        Room::with(pc, ran(0.0, 300.0, 0))
    };
    // Lunaris looked after each of them.
    let r = start();
    r.pc.says(check(MONTH, Some(1)));
    r.pc.counter(1);
    assert!(told(&r, 1));
    r.pc.says(check(2 * MONTH, None));
    assert!(!told(&r, 2));
    r.pc.says(check(3 * MONTH, Some(2)));
    r.pc.counter(2);
    assert!(told(&r, 3), "new damage at the same place");
    // It was closed or the drive was away in between: both are read at once, and the first is told after the second.
    let r = start();
    r.pc.says(check(MONTH, Some(1)));
    r.pc.says(check(2 * MONTH, None));
    r.pc.counter(1);
    assert!(told(&r, 2), "it was damaged, and nobody was told yet");
    assert!(!told(&r, 2), "once");
    r.pc.says(check(3 * MONTH, Some(2)));
    r.pc.counter(2);
    assert!(told(&r, 3), "new damage at the same place");
    // The same damage met once more after that is no news.
    r.pc.says(check(4 * MONTH, Some(3)));
    r.pc.counter(3);
    assert!(!told(&r, 4));
}
