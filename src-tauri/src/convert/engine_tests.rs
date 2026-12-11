use super::*;
use crate::convert::fsview::FsView;
use crate::convert::model::*;
use crate::convert::testsupport::*;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::sync::Arc;
use std::time::Duration;

fn env<'a>(fs: &'a dyn FsView, ctl: &'a Ctl, prog: &'a Progress, force: &'a HashSet<String>, temp: &'a Path) -> CopyEnv<'a> {
    CopyEnv { fs, ctl, prog, force, force_all: false, temp, recheck_bytes: 0, reserve: 0, file_mode: 0o644, keep_existing: false }
}

fn copy(src: &Path, dst: &Path, fs: &dyn FsView) -> CopyEnd {
    let (ctl, prog, force) = (Ctl::default(), Progress::default(), HashSet::new());
    let temp = dst.parent().unwrap().join(".partial");
    prog.reset(100, 1 << 30, 1);
    copy_tree(src, dst, &env(fs, &ctl, &prog, &force, &temp))
}

fn verify(src: &Path, dst: &Path) -> Report {
    let (ctl, prog) = (Ctl::default(), Progress::default());
    match verify_tree(src, dst, &VerifyEnv { fs: &crate::convert::fsview::RealFs, ctl: &ctl, prog: &prog, ignore_top: &[], now_s: 5 }) {
        VerifyEnd::Done(r) => r,
        VerifyEnd::Cancelled => panic!("cancelled"),
    }
}

fn pair() -> (Scratch, Scratch, PathBuf, PathBuf) {
    let a = tmp_disk();
    let b = tmp_disk();
    let (s, d) = (a.path().join("src"), b.path().join("holding").join("files"));
    std::fs::create_dir_all(&s).unwrap();
    std::fs::create_dir_all(d.parent().unwrap()).unwrap();
    (a, b, s, d)
}

use Scratch;

#[test]
fn copy_then_check_happy_path_keeps_dates_and_never_writes_the_source() {
    let (_a, _b, s, d) = pair();
    make_tree(&s);
    // A distinctive old date, to see it carried over.
    let f = std::fs::File::open(s.join("readme.txt")).unwrap();
    f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_500_000_000)).unwrap();
    let before = snapshot(&s);
    // The source is made read-only: any attempt to write below it would fail loudly.
    let read_only = ReadOnly::new(["", "Games", "Docs", "Empty"].map(|e| s.join(e)));
    let fs = FakeFs::new();
    let end = copy(&s, &d, &*fs); let CopyEnd::Done(stats) = end else { panic!("not done: {end:?}") };
    assert_eq!(stats.files_copied, 5);
    assert_eq!(snapshot(&s), before, "the source was not changed");
    read_only.restore();
    assert_eq!(std::fs::metadata(d.join("readme.txt")).unwrap().mtime(), 1_500_000_000);
    assert!(d.join("Empty").is_dir());
    assert_eq!(std::fs::read(d.join("Games/big.bin")).unwrap(), std::fs::read(s.join("Games/big.bin")).unwrap());
    assert_eq!(std::fs::metadata(d.join("readme.txt")).unwrap().permissions().mode() & 0o777, 0o644);
    assert!(std::fs::read_dir(d.parent().unwrap().join(".partial")).unwrap().next().is_none(), "no temporary file is left");
    let r = verify(&s, &d);
    assert!(r.clean(), "{:?}", r.diffs);
    assert_eq!((r.files_compared, r.source_files), (5, 5));
    assert_eq!(r.bytes_compared, 5 + 2_500_000 + 4096 + 4 + 12);
}

#[test]
fn a_second_run_keeps_what_is_there_and_force_writes_again() {
    let (_a, _b, s, d) = pair();
    make_tree(&s);
    let fs = FakeFs::new();
    assert!(matches!(copy(&s, &d, &*fs), CopyEnd::Done(_)));
    let CopyEnd::Done(again) = copy(&s, &d, &*fs) else { panic!() };
    assert_eq!((again.files_copied, again.files_kept), (0, 5));
    let (ctl, prog) = (Ctl::default(), Progress::default());
    let force: HashSet<String> = ["readme.txt".to_string()].into_iter().collect();
    let temp = d.parent().unwrap().join(".partial");
    let CopyEnd::Done(forced) = copy_tree(&s, &d, &env(&*fs, &ctl, &prog, &force, &temp)) else { panic!() };
    assert_eq!(forced.files_copied, 1);
}

#[test]
fn symlinks_and_pipes_are_counted_and_never_followed_or_copied() {
    let (_a, _b, s, d) = pair();
    make_tree(&s);
    let outside = tmp_disk();
    write(&outside.path().join("secret.txt"), "not yours");
    std::os::unix::fs::symlink(outside.path(), s.join("Games/link-to-folder")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("secret.txt"), s.join("link-to-file")).unwrap();
    std::os::unix::fs::symlink("/definitely/not/there", s.join("dangling")).unwrap();
    let fifo = std::ffi::CString::new(s.join("pipe").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
    let prog = Progress::default();
    let m = measure(&crate::convert::fsview::RealFs, &s, &Ctl::default(), &prog).unwrap();
    assert_eq!((m.files, m.skipped.links.count, m.skipped.special.count), (5, 3, 1), "{m:?}");
    assert!(m.skipped.special.sample[0].ends_with("pipe"));
    let fs = FakeFs::new();
    let CopyEnd::Done(stats) = copy(&s, &d, &*fs) else { panic!() };
    assert_eq!((stats.skipped.links.count, stats.skipped.special.count), (3, 1));
    assert!(std::fs::symlink_metadata(d.join("link-to-file")).is_err());
    assert!(std::fs::symlink_metadata(d.join("pipe")).is_err());
    assert!(!d.join("Games/link-to-folder").exists());
    let r = verify(&s, &d);
    assert!(r.clean(), "links and pipes are not differences: {:?}", r.diffs);
    assert_eq!((r.skipped.links.count, r.skipped.special.count), (3, 1));
}

#[test]
fn measure_finds_the_biggest_files_and_a_steam_library() {
    let (_a, _b, s, _d) = pair();
    make_tree(&s);
    write_bytes(&s.join("SteamLibrary/steamapps/common/Game/data.pak"), 3_000_000, 3);
    write(&s.join("SteamLibrary/steamapps/appmanifest_1.acf"), "x");
    let m = measure(&crate::convert::fsview::RealFs, &s, &Ctl::default(), &Progress::default()).unwrap();
    assert_eq!(m.files, 7);
    assert_eq!(m.largest[0].rel, "SteamLibrary/steamapps/common/Game/data.pak");
    assert_eq!(m.steam_bytes, Some(3_000_001));
    assert!(m.dirs >= 9);
    let none = tmp_disk();
    assert_eq!(measure(&crate::convert::fsview::RealFs, none.path(), &Ctl::default(), &Progress::default()).unwrap().steam_bytes, None);
}

#[test]
fn an_unreadable_file_is_reported_and_is_not_a_difference_once_named() {
    let (_a, _b, s, d) = pair();
    make_tree(&s);
    write(&s.join("locked.dat"), "private");
    std::fs::set_permissions(s.join("locked.dat"), std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::File::open(s.join("locked.dat")).is_ok() {
        return; // running as root: permissions do not stop reading
    }
    let fs = FakeFs::new();
    let CopyEnd::Done(stats) = copy(&s, &d, &*fs) else { panic!() };
    assert_eq!(stats.skipped.unreadable.count, 1);
    let r = verify(&s, &d);
    assert!(r.clean(), "{:?}", r.diffs);
    assert_eq!(r.skipped.unreadable.count, 1);
    assert_eq!(r.skipped.unreadable.sample, ["locked.dat"]);
    std::fs::set_permissions(s.join("locked.dat"), std::fs::Permissions::from_mode(0o644)).unwrap();
}

#[test]
fn a_file_that_changes_during_the_copy_is_copied_again_once_then_reported() {
    let (_a, _b, s, d) = pair();
    write_bytes(&s.join("moving.bin"), 3_000_000, 9);
    write(&s.join("steady.txt"), "same");
    let fs = FakeFs::new();
    // The free-space look happens before every chunk: grow the file during the first read, once.
    let target = s.join("moving.bin");
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let c2 = calls.clone();
    fs.set_free(move |_| {
        if c2.fetch_add(1, Ordering::SeqCst) == 2 {
            let mut f = std::fs::OpenOptions::new().append(true).open(&target).unwrap();
            f.write_all(b"more").unwrap();
        }
        Some(u64::MAX / 4)
    });
    let CopyEnd::Done(stats) = copy(&s, &d, &*fs) else { panic!() };
    assert!(stats.changed.count == 0, "the second try was stable: {stats:?}");
    assert_eq!(std::fs::read(d.join("moving.bin")).unwrap(), std::fs::read(s.join("moving.bin")).unwrap());
    assert!(verify(&s, &d).clean());

    // Changing every time: reported, and the check will say the file is not in the copy.
    let (_a2, _b2, s2, d2) = pair();
    write_bytes(&s2.join("busy.bin"), 3_000_000, 4);
    let t2 = s2.join("busy.bin");
    let fs2 = FakeFs::new();
    fs2.set_free(move |_| {
        let mut f = std::fs::OpenOptions::new().append(true).open(&t2).unwrap();
        f.write_all(b"x").unwrap();
        Some(u64::MAX / 4)
    });
    let CopyEnd::Done(stats) = copy(&s2, &d2, &*fs2) else { panic!() };
    assert_eq!(stats.changed.sample, ["busy.bin"]);
    assert!(!d2.join("busy.bin").exists(), "a file that never held still is not put in place");
    let r = verify(&s2, &d2);
    assert_eq!(r.diffs, [Diff { kind: DiffKind::Missing, rel: "busy.bin".into() }]);
}

#[test]
fn the_destination_filling_up_stops_the_copy_without_losing_what_was_copied_and_it_can_go_on() {
    let (_a, _b, s, d) = pair();
    make_tree(&s);
    let fs = FakeFs::new();
    let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let s2 = seen.clone();
    fs.set_free(move |_| if s2.fetch_add(1, Ordering::SeqCst) < 3 { Some(u64::MAX / 4) } else { Some(1000) });
    let (ctl, prog, force) = (Ctl::default(), Progress::default(), HashSet::new());
    prog.reset(5, 2_509_000, 1);
    let temp = d.parent().unwrap().join(".partial");
    let end = copy_tree(&s, &d, &env(&*fs, &ctl, &prog, &force, &temp));
    assert!(matches!(end, CopyEnd::Stopped(StopWhy::DestFull { free: 1000, .. })), "{end:?}");
    assert!(std::fs::read_dir(&temp).unwrap().next().is_none(), "the half-written file is removed");
    // Room again: it goes on, keeping what is there.
    fs.set_free(|_| Some(u64::MAX / 4));
    let CopyEnd::Done(stats) = copy(&s, &d, &*fs) else { panic!() };
    assert!(stats.files_kept >= 1 && stats.files_copied >= 1);
    assert!(verify(&s, &d).clean());
}

#[test]
fn cancel_stops_between_chunks_and_leaves_the_partial_copy() {
    let (_a, _b, s, d) = pair();
    make_tree(&s);
    let fs = FakeFs::new();
    let ctl = Arc::new(Ctl::default());
    let c = ctl.clone();
    let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    fs.set_free(move |_| {
        if n.fetch_add(1, Ordering::SeqCst) == 2 {
            c.cancel.store(true, Ordering::SeqCst);
        }
        Some(u64::MAX / 4)
    });
    let (prog, force) = (Progress::default(), HashSet::new());
    let temp = d.parent().unwrap().join(".partial");
    let end = copy_tree(&s, &d, &env(&*fs, &ctl, &prog, &force, &temp));
    assert_eq!(end, CopyEnd::Cancelled);
    assert!(d.exists(), "the partial copy stays");
    assert!(std::fs::read_dir(&temp).map(|mut r| r.next().is_none()).unwrap_or(true), "no half file remains");
    assert!(!verify(&s, &d).clean(), "a partial copy is never mistaken for a whole one");
}

#[test]
fn pause_holds_the_work_and_resume_lets_it_finish() {
    let (_a, _b, s, d) = pair();
    make_tree(&s);
    let fs = FakeFs::new();
    let ctl = Arc::new(Ctl::default());
    ctl.pause.store(true, Ordering::SeqCst);
    let prog = Arc::new(Progress::default());
    prog.reset(5, 2_509_000, 1);
    let (c2, p2, s2, d2, fs2) = (ctl.clone(), prog.clone(), s.clone(), d.clone(), fs.clone());
    let h = std::thread::spawn(move || {
        let force = HashSet::new();
        let temp = d2.parent().unwrap().join(".partial");
        copy_tree(&s2, &d2, &env(&*fs2, &c2, &p2, &force, &temp))
    });
    std::thread::sleep(Duration::from_millis(250));
    assert!(!h.is_finished(), "paused work waits");
    assert_eq!(prog.files.load(Ordering::SeqCst), 0);
    ctl.pause.store(false, Ordering::SeqCst);
    assert!(matches!(h.join().unwrap(), CopyEnd::Done(_)));
    assert_eq!(prog.files.load(Ordering::SeqCst), 5);
}

#[test]
fn the_check_catches_a_flipped_byte_a_missing_file_an_extra_file_a_short_file_and_a_swapped_kind() {
    let (_a, _b, s, d) = pair();
    make_tree(&s);
    let fs = FakeFs::new();
    assert!(matches!(copy(&s, &d, &*fs), CopyEnd::Done(_)));
    assert!(verify(&s, &d).clean());
    // A flipped byte (same size, date kept so a size-and-date shortcut would miss it).
    let big = d.join("Games/big.bin");
    let mt = std::fs::metadata(&big).unwrap().modified().unwrap();
    let mut data = std::fs::read(&big).unwrap();
    data[1_234_567] ^= 0x01;
    std::fs::write(&big, data).unwrap();
    std::fs::File::options().write(true).open(&big).unwrap().set_modified(mt).unwrap();
    std::fs::remove_file(d.join("readme.txt")).unwrap();
    write(&d.join("Docs/extra.txt"), "I should not be here");
    write(&d.join("Games/Saves/one.sav"), "short");
    std::fs::remove_file(d.join("Docs/a/b/c/deep.txt")).unwrap();
    std::fs::create_dir(d.join("Docs/a/b/c/deep.txt")).unwrap();
    let r = verify(&s, &d);
    let got: HashSet<(DiffKind, String)> = r.diffs.iter().map(|x| (x.kind, x.rel.clone())).collect();
    let want: HashSet<(DiffKind, String)> = [
        (DiffKind::Content, "Games/big.bin"),
        (DiffKind::Missing, "readme.txt"),
        (DiffKind::Extra, "Docs/extra.txt"),
        (DiffKind::Size, "Games/Saves/one.sav"),
        (DiffKind::Kind, "Docs/a/b/c/deep.txt"),
    ]
    .into_iter()
    .map(|(k, p)| (k, p.to_string()))
    .collect();
    assert_eq!(got, want);
    assert_eq!(r.diffs_total, 5);
    assert!(!r.clean());
}

#[test]
fn a_whole_missing_folder_is_one_difference_and_its_files_still_count_as_the_drives() {
    let (_a, _b, s, d) = pair();
    make_tree(&s);
    let fs = FakeFs::new();
    assert!(matches!(copy(&s, &d, &*fs), CopyEnd::Done(_)));
    std::fs::remove_dir_all(d.join("Docs")).unwrap();
    let r = verify(&s, &d);
    assert_eq!(r.diffs, [Diff { kind: DiffKind::Missing, rel: "Docs".into() }]);
    assert_eq!(r.source_files, 5);
}

#[test]
fn the_check_reads_both_sides_again_and_the_top_level_ignore_list_applies() {
    let (_a, _b, s, d) = pair();
    write(&s.join("a.txt"), "a");
    std::fs::create_dir_all(&d).unwrap();
    write(&d.join("a.txt"), "a");
    std::fs::create_dir_all(d.join("lost+found")).unwrap();
    let (ctl, prog) = (Ctl::default(), Progress::default());
    let VerifyEnd::Done(r) = verify_tree(&s, &d, &VerifyEnv { fs: &crate::convert::fsview::RealFs, ctl: &ctl, prog: &prog, ignore_top: &["lost+found"], now_s: 1 }) else { panic!() };
    assert!(r.clean());
    assert_eq!(prog.bytes.load(Ordering::SeqCst), 2, "one byte from each side");
    let VerifyEnd::Done(r2) = verify_tree(&s, &d, &VerifyEnv { fs: &crate::convert::fsview::RealFs, ctl: &ctl, prog: &prog, ignore_top: &[], now_s: 1 }) else { panic!() };
    assert_eq!(r2.diffs[0].kind, DiffKind::Extra);
}

#[test]
fn names_and_paths_the_target_cannot_hold_are_recognised() {
    assert!(bad_name(OsStr::new("")));
    assert!(bad_name(OsStr::new(&"x".repeat(256))));
    assert!(!bad_name(OsStr::new(&"x".repeat(255))));
    assert!(too_long(Path::new(&"a/".repeat(2000))));
    assert!(!too_long(Path::new("short/path")));
}

#[test]
fn file_names_are_cut_in_the_middle_to_length() {
    assert_eq!(cut_name("short.txt", 48), "short.txt");
    let cut = cut_name(&format!("{}.iso", "a".repeat(100)), 20);
    assert_eq!(cut.chars().count(), 20);
    assert!(cut.contains('\u{2026}') && cut.ends_with(".iso"));
    assert!(!cut_name("bad\nname\u{7}", 20).contains('\n'));
}

#[test]
fn a_leftover_temporary_file_from_an_interrupted_run_is_cleared_before_copying() {
    let (_a, _b, s, d) = pair();
    make_tree(&s);
    let temp = d.parent().unwrap().join(".partial");
    write(&temp.join("1.part"), "half a file");
    let fs = FakeFs::new();
    assert!(matches!(copy(&s, &d, &*fs), CopyEnd::Done(_)));
    assert!(!temp.join("1.part").exists());
}
