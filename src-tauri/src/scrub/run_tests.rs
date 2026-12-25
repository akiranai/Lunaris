use super::*;

pub const DEV: &str = "/dev/mapper/example-root";
/// 14:21:43 on a made-up day.
const T: i64 = 1_798_118_503;

/// A session's log, written the way the kernel does.
#[derive(Default)]
pub struct Log(pub Vec<Rec>);

impl Log {
    /// `s` seconds after `T`; the PC had been on for an hour then.
    pub fn at(&mut self, boot: &str, s: f64, msg: &str) -> &mut Log {
        self.0.push(Rec { t: T + s as i64, up_us: ((3600.0 + s) * 1e6) as u64, boot: boot.into(), msg: msg.into(), cursor: String::new() });
        self
    }
    pub fn began(&mut self, s: f64, id: u64) -> &mut Log {
        self.at("now", s, &format!("BTRFS info (device dm-0): scrub: started on devid {id}"))
    }
    pub fn ended(&mut self, s: f64, id: u64, status: i32) -> &mut Log {
        self.at("now", s, &format!("BTRFS info (device dm-0): scrub: {} on devid {id} with status: {status}", if status == 0 { "finished" } else { "not finished" }))
    }
    pub fn place(&mut self, s: f64, logical: u64, left: bool) -> &mut Log {
        let what = if left { "unable to fixup (regular)" } else { "fixed up" };
        self.at("now", s, &format!("BTRFS error (device dm-0): scrub: {what} error at logical {logical} on dev {DEV} physical {}", logical + 1_000_000))
    }
    pub fn named(&mut self, s: f64, logical: u64, root: u64, inode: u64, path: &str) -> &mut Log {
        self.at("now", s, &format!("BTRFS warning (device dm-0): scrub: checksum error at logical {logical} on dev {DEV}, physical {} root {root} inode {inode} offset 0 length 4096 links 1 (path: {path})", logical + 1_000_000))
    }
    pub fn counted(&mut self, s: f64, corrupt: u64) -> &mut Log {
        self.at("now", s, &format!("BTRFS error (device dm-0): bdev {DEV} errs: wr 0, rd 0, flush 0, corrupt {corrupt}, gen 0"))
    }
}

/// The damaged places of that file.
pub const PLACES: [u64; 5] = [405_158_551_552, 405_158_555_648, 405_158_559_744, 405_158_563_840, 405_158_567_936];

/// A check like the one this was built after: five places in one file, which 17 snapshots and three names share; the
/// kernel stops at a hundred names, which are all about two of the places.
pub fn one_file(from: u64) -> Log {
    let mut l = Log::default();
    l.began(0.0, 1);
    for p in PLACES {
        l.place(100.0, p, true);
    }
    for i in 0..100u64 {
        let name = ["maren/films/Example.mkv", "maren/films/copy/Example.mkv", "maren/shared/Example film.mkv"][(i % 3) as usize];
        l.named(100.1, PLACES[(i / 51) as usize], 256 + (i / 3) % 17, 1_283_062, name);
    }
    for i in 1..=5 {
        l.counted(100.2, from + i);
    }
    l.ended(377.0, 1, 0);
    l
}

fn home(root: u64) -> Option<String> {
    (root == 256).then(|| "/home".into())
}

fn one(l: &Log) -> Run {
    let mut v = runs(&l.0);
    assert_eq!(v.len(), 1, "{v:?}");
    v.remove(0)
}

fn end(l: &Log, alive: Option<bool>) -> Option<End> {
    end_of(&one(l), "now", true, alive, &[1])
}

#[test]
fn a_check_that_found_one_damaged_file_names_it_once() {
    let l = one_file(153);
    let r = one(&l);
    assert_eq!((r.began, r.ended().0 - r.began, r.open()), (T, 377, false));
    assert_eq!(end(&l, Some(false)), Some(End::Finished));
    let f = found(&l.0, "dm-0", false, &home, false);
    assert_eq!((f.left.len(), f.repaired.len(), f.more, f.own, f.noise), (5, 0, false, false, false));
    assert_eq!(f.files, vec![File { path: "/home/maren/films/Example.mkv".into(), whole: true, copies: true }]);
    assert_eq!((f.unnamed, f.files_more), (3, true), "the kernel stopped writing names after two of the places");
    assert_eq!((f.counted, f.others), (5, false));
    // What lies at the places that got a name: of its copies the lowest numbers, the parts that are in use.
    assert_eq!(f.left.iter().map(|p| p.files.len()).collect::<Vec<_>>(), [17, 17, 0, 0, 0]);
    assert_eq!((f.left[0].files[0], f.left[0].spot[0], f.left[0].dev.as_str()), ([256, 1_283_062], PLACES[0], ""));
    // Another file system's lines are not its own.
    assert_eq!(found(&l.0, "sdb1", false, &home, false).left.len(), 0);
}

#[test]
fn only_a_check_that_read_everything_and_ended_well_is_finished() {
    let with = |status| {
        let mut l = Log::default();
        l.began(0.0, 1).ended(60.0, 1, status);
        end(&l, Some(false))
    };
    assert_eq!(with(0), Some(End::Finished));
    assert_eq!(with(-125), Some(End::Stopped), "ECANCELED: somebody asked for it");
    assert_eq!(with(-4), Some(End::Interrupted), "EINTR: the PC went to sleep, or the program was ended");
    for error in [-5, -28, -30, -117, -12, 1] {
        assert_eq!(with(error), Some(End::Failed), "{error}");
    }
}

#[test]
fn one_without_an_end_runs_or_was_cut_off_or_is_not_known() {
    let mut l = Log::default();
    l.began(0.0, 1);
    assert_eq!(end(&l, Some(true)), None, "it runs");
    assert_eq!(end(&l, None), None, "other people's programs are hidden here: the log is believed");
    assert_eq!(end(&l, Some(false)), Some(End::Unknown), "nothing runs that could still be checking");
    assert_eq!(end_of(&one(&l), "later", true, Some(true), &[1]), Some(End::CutOff), "the PC was started again since");
    // Another one began after it, so this one is over.
    assert_eq!(end_of(&one(&l), "now", false, Some(true), &[1]), Some(End::Unknown));
}

#[test]
fn a_file_system_on_two_drives_is_one_check_and_done_when_both_are() {
    let mut l = Log::default();
    l.began(0.0, 1).ended(0.2, 1, 0).began(0.4, 2);
    let r = one(&l);
    assert!(r.open());
    assert_eq!(end_of(&r, "now", true, Some(true), &[1, 2]), None);
    l.ended(500.0, 2, 0);
    let r = one(&l);
    assert_eq!((end_of(&r, "now", true, Some(false), &[1, 2]), r.ended().0), (Some(End::Finished), T + 500));
    assert_eq!(end_of(&r, "now", true, Some(false), &[1, 2, 3]), Some(End::Partly), "a third drive was not in it");
    // One drive failed: the check did not finish, whatever the other says.
    let mut l = Log::default();
    l.began(0.0, 1).began(0.0, 2).ended(5.0, 2, -5).ended(500.0, 1, 0);
    assert_eq!(end_of(&one(&l), "now", true, Some(false), &[1, 2]), Some(End::Failed));
}

#[test]
fn a_second_check_of_the_same_drive_is_another_one() {
    let mut l = Log::default();
    l.began(0.0, 1).ended(3.0, 1, -125).began(10.0, 1).ended(400.0, 1, 0);
    let v = runs(&l.0);
    assert_eq!(v.iter().map(|r| end_of(r, "now", true, None, &[1]).unwrap()).collect::<Vec<_>>(), [End::Stopped, End::Finished]);
    // An end whose beginning is no longer in the log says nothing about what came before it.
    let mut l = Log::default();
    l.ended(3.0, 1, 0);
    assert!(runs(&l.0).is_empty());
}

#[test]
fn ten_lines_in_five_seconds_mean_there_may_be_more() {
    let lines = |n: u64, step: f64| {
        let mut l = Log::default();
        l.began(0.0, 1);
        for i in 0..n {
            l.place(10.0 + i as f64 * step, 4096 * i, true);
        }
        found(&l.0, "dm-0", false, &home, false).more
    };
    assert!(!lines(9, 0.0));
    assert!(lines(10, 0.0) && lines(10, 0.5));
    assert!(!lines(30, 1.0), "never ten in five seconds: all of them were written down");
    // Said outright, or the log was too long to be read whole.
    let mut l = Log::default();
    l.began(0.0, 1).at("now", 3.0, "scrub_stripe_report_errors: 40 callbacks suppressed");
    assert!(found(&l.0, "dm-0", false, &home, false).more);
    assert!(found(&[], "dm-0", false, &home, true).more);
}

#[test]
fn repaired_places_own_records_the_swap_file_and_what_is_not_understood() {
    let mut l = Log::default();
    l.began(0.0, 1).place(1.0, 4096, false).place(2.0, 8192, true);
    l.at("now", 2.0, &format!("BTRFS warning (device dm-0): scrub: checksum error at logical 8192 on dev {DEV}, physical 1 metadata"));
    l.at("now", 2.0, &format!("BTRFS warning (device dm-0): scrub: checksum error at logical 8192 on dev {DEV}, physical 1008192: metadata leaf (level 0) in tree 5"));
    l.at("now", 3.0, "BTRFS warning (device dm-0): scrub: skipping scrub of block group 1104150528 due to active swapfile");
    let f = found(&l.0, "dm-0", false, &home, false);
    assert_eq!((f.left.len(), f.repaired.len(), f.own, f.unnamed, f.swap, f.noise), (1, 1, true, 0, true, true));
}

#[test]
fn two_files_that_share_a_damaged_place_are_two_and_one_that_is_only_in_a_snapshot_says_so() {
    let mut l = Log::default();
    l.began(0.0, 1).place(1.0, 4096, true).place(1.0, 8192, true);
    // A copy that shares the data with the first (its own number), in the mounted part and in a snapshot.
    l.named(1.0, 4096, 256, 300, "maren/a.mkv").named(1.0, 4096, 256, 301, "maren/b.mkv").named(1.0, 4096, 900, 300, "maren/a.mkv");
    // Deleted since: only a snapshot still has it. The same number there as another file's here is no relation.
    l.named(1.0, 8192, 900, 777, "maren/old\u{7}.mkv").named(1.0, 12288, 256, 777, "maren/unrelated.mkv");
    let f = found(&l.0, "dm-0", false, &home, false);
    let file = |path: &str, whole, copies| File { path: path.into(), whole, copies };
    assert_eq!(f.files, vec![file("/home/maren/a.mkv", true, true), file("/home/maren/b.mkv", true, false), file("/home/maren/unrelated.mkv", true, false), file("maren/old\u{fffd}.mkv", false, false)]);
}

#[test]
fn an_ordinary_read_that_meets_damage_during_a_check_is_kept_apart() {
    let mut l = Log::default();
    l.began(0.0, 1).place(1.0, 4096, true).counted(1.0, 154);
    l.at("now", 5.0, "BTRFS warning (device dm-0): csum failed root 256 ino 300 off 0 csum 0x1 expected csum 0x2 mirror 1").counted(5.0, 155).counted(5.0, 156);
    l.place(9.0, 8192, true).counted(9.0, 157);
    let f = found(&l.0, "dm-0", false, &home, false);
    assert_eq!((f.counted, f.others), (2, true));
}

#[test]
fn a_place_keeps_its_file_also_without_a_name_and_its_drive_where_there_are_two() {
    let mut l = Log::default();
    l.began(0.0, 1).place(1.0, 4096, true);
    l.at("now", 1.0, &format!("BTRFS warning (device dm-0): scrub: checksum error at logical 4096 on dev {DEV}, physical 1004096 root 256 inode 300 offset 0: path resolving failed with ret=-2"));
    l.at("now", 1.0, "BTRFS error (device dm-0): scrub: unable to fixup (regular) error at logical 4096 on dev /dev/sdb physical 1004096");
    let f = found(&l.0, "dm-0", true, &home, false);
    assert_eq!(f.left.iter().map(|p| (p.dev.as_str(), p.files.clone())).collect::<Vec<_>>(), [(DEV, vec![[256, 300]]), ("/dev/sdb", vec![[256, 300]])]);
    assert_eq!((f.files.len(), f.unnamed, f.noise), (0, 2, false));
}
