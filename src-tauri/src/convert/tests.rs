//! The service end to end, on temp folders and a fake drive service. Nothing here touches a real device.

use super::testsupport::*;
use super::view::{NOT_CONNECTED, WINDOWS_DIRTY};
use super::*;
use crate::scan::NodeKind;
use std::sync::atomic::AtomicUsize;

/// The tick for one kind of unreadable thing, as the window would send it back (`kind:ticket`).
fn tick(r: &Rig, cat: &str) -> String {
    let c = Cat::from_name(cat).unwrap();
    format!("{cat}:{}", r.conv.st().job.as_ref().unwrap().verify.as_ref().unwrap().skipped.list(c).ticket())
}

fn acts(r: &Rig) -> Vec<&'static str> {
    r.conv.view(&r.cx).actions.iter().map(|a| a.id).collect()
}

fn first_place(r: &Rig) -> String {
    let v = r.conv.view(&r.cx);
    v.proposals.unwrap().into_iter().find(|p| p.ok).expect("a place with room").id
}

/// Drives the real steps up to (and including) the named state.
fn drive_to(r: &Rig, goal: &str) {
    r.conv.choose(&r.id(), &r.cx).unwrap();
    let steps: [(&str, &str); 6] = [("chosen", "mount"), ("source_mounted", "measure"), ("measured", "pick_dest"), ("destination_chosen", "copy"), ("verified", "show_reformat"), ("awaiting_reformat", "")];
    for (state, act) in steps {
        if r.state() == goal {
            return;
        }
        assert_eq!(r.state(), state, "on the way to {goal}");
        match act {
            "pick_dest" => {
                r.act_arg("pick_dest", &first_place(r)).unwrap();
            }
            "" => return,
            a => {
                r.act(a).unwrap();
            }
        }
        r.settle();
    }
}

fn reformat_the_drive(r: &Rig, fs: &str) {
    // The owner unmounted it and made the new filesystem: the old mount is gone.
    r.fs.lines.lock().unwrap().retain(|l| l.point != r.src.path());
    r.edit_source(|b| {
        b.mount_points.clear();
        b.fs_type = fs.into();
        b.uuid = "11111111-2222-3333-4444-555555555555".into();
        b.label = "Games".into();
    });
}

fn setup_small(r: &Rig) {
    make_tree(r.src.path());
}

struct FakeTrasher {
    done: Mutex<Vec<PathBuf>>,
    fail: bool,
}

impl Trasher for FakeTrasher {
    fn resolve(&self, path: &Path, _kind: NodeKind, _env: &TrashEnv) -> Result<PathBuf, String> {
        Ok(path.to_path_buf())
    }
    fn trash(&self, path: &Path) -> Result<(), String> {
        if self.fail {
            return Err("The trash is full.".into());
        }
        self.done.lock().unwrap().push(path.to_path_buf());
        Ok(())
    }
}

// ---- choosing ----

#[test]
fn only_windows_format_partitions_that_are_safe_are_offered() {
    let r = Rig::new();
    let c = r.conv.candidates();
    assert_eq!(c.rows.len(), 1);
    assert_eq!((c.rows[0].title.as_str(), c.rows[0].fs.as_str(), c.rows[0].drive.as_str()), ("Games", "ntfs", "Test SSD"));
    assert!(!c.rows[0].mounted);
    let more = |f: &dyn Fn(&mut Vec<Block>)| {
        let r = Rig::new();
        f(&mut r.bus.blocks.lock().unwrap());
        r.conv.candidates().rows.len()
    };
    let base = |name: &str, fs: &str| Block { path: format!("{BLOCKS}{name}"), device: format!("/dev/{name}"), fs_type: fs.into(), uuid: format!("U-{name}"), part_number: 1, part_offset: 1 << 20, size_bytes: 10_000_000_000, drive: Some("/org/freedesktop/UDisks2/drives/Other".into()), drive_serial: "OTHER".into(), ..ntfs_block() };
    assert_eq!(more(&|b| b.push(base("sdc1", "exfat"))), 2, "exFAT is offered");
    assert_eq!(more(&|b| b.push(base("sdc1", "vfat"))), 2, "FAT32 is offered");
    assert_eq!(more(&|b| b.push(base("sdc1", "ext4"))), 1, "a Linux format needs no conversion");
    assert_eq!(more(&|b| b.push(Block { fstab: true, ..base("sdc1", "ntfs") })), 1, "mounted by the system at start-up: not offered");
    assert_eq!(more(&|b| b.push(Block { uuid: String::new(), ..base("sdc1", "ntfs") })), 1, "no id to tell it apart by");
    assert_eq!(more(&|b| b.push(Block { usage: "crypto".into(), has_filesystem: false, ..base("sdc1", "ntfs") })), 1, "encrypted: not offered");
    assert_eq!(more(&|b| b.push(Block { hint_ignore: true, ..base("sdc1", "ntfs") })), 1);
    // A Windows-format partition on the same physical drive as the running system is never offered.
    assert_eq!(more(&|b| b.push(Block { drive: Some("/org/freedesktop/UDisks2/drives/Main".into()), ..base("nvme0n1p3", "ntfs") })), 1);
    assert_eq!(more(&|b| b.push(Block { device: "/dev/sdc1; reboot".into(), ..base("sdc1", "ntfs") })), 1, "an odd device name");
    // The system's own partition has no Windows format, but even then nothing mounted at / is offered.
    assert_eq!(more(&|b| b[0].fs_type = "ntfs".into()), 1);
    let down = Rig::new();
    *down.bus.down.lock().unwrap() = true;
    assert!(down.conv.candidates().rows.is_empty() && !down.conv.candidates().note.is_empty());
}

#[test]
fn choosing_saves_a_private_job_and_one_job_at_a_time() {
    use std::os::unix::fs::PermissionsExt;
    let r = Rig::new();
    assert!(!r.conv.view(&r.cx).has_job);
    r.conv.choose(&r.id(), &r.cx).unwrap();
    let file = store::path(&Paths::under(r.state.path()));
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(r.state(), "chosen");
    let e = r.conv.choose(&r.id(), &r.cx).unwrap_err();
    assert!(e.contains("already in progress"), "{e}");
    assert!(r.conv.choose("0000000000", &r.cx).is_err());
    // Stopping, then closing, lets a new one start.
    r.act("abandon").unwrap();
    assert_eq!(r.state(), "abandoned");
    r.act("forget").unwrap();
    assert!(!file.exists());
    r.conv.choose(&r.id(), &r.cx).unwrap();
    assert_eq!(r.state(), "chosen");
    let card = r.conv.card().unwrap();
    assert_eq!(card.step, 2);
    assert!(card.text.contains("waiting at step 2"));
}

#[test]
fn a_finished_job_is_replaced_when_another_drive_is_chosen() {
    let r = Rig::new();
    r.conv.choose(&r.id(), &r.cx).unwrap();
    r.act("abandon").unwrap();
    r.conv.choose(&r.id(), &r.cx).unwrap();
    assert_eq!(r.state(), "chosen");
    assert!(r.conv.card().is_some());
    r.act("abandon").unwrap();
    assert!(r.conv.card().is_none(), "a stopped job is not a waiting job");
}

// ---- opening the drive ----

#[test]
fn opening_the_drive_goes_through_the_mounting_flow_once() {
    let r = Rig::new();
    r.conv.choose(&r.id(), &r.cx).unwrap();
    let t = r.act("mount").unwrap();
    assert!(t.contains("open for reading"));
    assert_eq!(r.state(), "source_mounted");
    assert_eq!(r.bus.mount_calls.load(Ordering::SeqCst), 1);
    // Already open: used as it is, the system is not asked again.
    let r2 = Rig::new();
    r2.conv.choose(&r2.id(), &r2.cx).unwrap();
    r2.edit_source(|b| b.mount_points = vec![r2.src.path().to_string_lossy().into_owned()]);
    r2.act("mount").unwrap();
    assert_eq!(r2.bus.mount_calls.load(Ordering::SeqCst), 0);
    assert_eq!(r2.state(), "source_mounted");
}

#[test]
fn a_drive_windows_left_dirty_stops_with_plain_words_and_offers_no_repair() {
    for why in ["The disk contains an unclean file system (0, 0). Metadata kept in Windows cache, refused to mount.", "Windows is hibernated, refused to mount.", "volume is dirty"] {
        let r = Rig::new();
        r.conv.choose(&r.id(), &r.cx).unwrap();
        *r.bus.mount_error.lock().unwrap() = Some(crate::health::selftest::BusError::Failed(why.into()));
        let e = r.act("mount").unwrap_err();
        assert!(e.contains(WINDOWS_DIRTY), "{e}");
        assert!(e.contains("not hibernate") && e.contains("Fast Startup"));
        assert_eq!(r.state(), "chosen");
        assert!(!acts(&r).iter().any(|a| a.contains("fix") || a.contains("repair") || a.contains("force") || a.contains("ntfsfix")));
    }
    // Mounted, but read-only: also stops.
    let r = Rig::new();
    r.fs.lines.lock().unwrap().iter_mut().find(|l| l.point == r.src.path()).unwrap().read_only = true;
    r.conv.choose(&r.id(), &r.cx).unwrap();
    let e = r.act("mount").unwrap_err();
    assert!(e.contains("did not shut this drive down cleanly"), "{e}");
    assert_eq!(r.state(), "chosen");
    assert!(acts(&r).iter().all(|a| *a == "abandon"), "{:?}", acts(&r));
    // The password window closed: said in one line, no second try.
    let r = Rig::new();
    r.conv.choose(&r.id(), &r.cx).unwrap();
    *r.bus.mount_error.lock().unwrap() = Some(crate::health::selftest::BusError::Refused);
    let e = r.act("mount").unwrap_err();
    assert!(e.contains("did not accept"), "{e}");
    assert_eq!(r.bus.mount_calls.load(Ordering::SeqCst), 1);
}

// ---- measuring and choosing where the copy goes ----

#[test]
fn measuring_reports_what_is_there_and_what_cannot_be_carried_over() {
    let r = Rig::new();
    setup_small(&r);
    write_bytes(&r.src.path().join("SteamLibrary/steamapps/common/G/d.pak"), 2_000_000, 1);
    std::os::unix::fs::symlink("/etc", r.src.path().join("junction")).unwrap();
    drive_to(&r, "measured");
    let v = r.conv.view(&r.cx);
    let m = v.measure.unwrap();
    assert_eq!((m.files, m.skipped.len()), (6, 1));
    assert_eq!(m.skipped[0].cat, "links");
    assert!(m.steam_note.unwrap().contains("downloaded again faster"));
    assert!(v.paragraphs.iter().any(|p| p.contains("cannot be carried over")));
    assert!(v.where_now.unwrap().source.contains("only read from it"));
}

#[test]
fn places_for_the_copy_are_proposed_checked_and_nothing_with_too_little_room_is_chosen() {
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "measured");
    let ps = r.conv.view(&r.cx).proposals.unwrap();
    assert_eq!(ps.len(), 1);
    assert!(ps[0].ok && ps[0].need == fsview::needed_bytes(2_500_000 + 5 + 4096 + 4 + 12), "{:?}", ps[0]);
    // No room: the words say how much is missing, and choosing is refused.
    r.fs.set_free(|_| Some(3 << 30));
    let v = r.conv.view(&r.cx);
    assert!(v.proposals.as_ref().unwrap().iter().all(|p| !p.ok));
    let said = v.paragraphs.join(" ");
    assert!(said.contains("No place has enough room") && said.contains("short by 2.00 GB"), "{said}");
    let id = v.proposals.unwrap()[0].id.clone();
    let e = r.act_arg("pick_dest", &id).unwrap_err();
    assert!(e.contains("Not enough room"), "{e}");
    assert_eq!(r.state(), "measured");
    // An id that was never offered is refused.
    assert!(r.act_arg("pick_dest", "ffffffffff").unwrap_err().contains("not in the list"));
}

#[test]
fn a_folder_the_owner_picks_in_the_dialog_is_checked_like_any_other() {
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "measured");
    // Inside the drive being converted: refused.
    let e = r.conv.act("pick_custom", "", &r.cx, &PickDialog(r.src.path().to_path_buf())).unwrap_err();
    assert!(e.contains("on the drive being converted"), "{e}");
    // A protected folder: refused.
    let models = r.place.path().join(".ollama");
    std::fs::create_dir_all(&models).unwrap();
    assert!(r.conv.act("pick_custom", "", &r.cx, &PickDialog(models)).unwrap_err().contains("protected"));
    // A cancelled dialog changes nothing.
    assert!(r.conv.act("pick_custom", "", &r.cx, &NoDialog).unwrap().contains("No folder was chosen"));
    assert_eq!(r.state(), "measured");
    // A good one.
    let good = r.place.path().join("elsewhere");
    std::fs::create_dir_all(&good).unwrap();
    r.fs.add_mount(&good, "btrfs", "/dev/nvme3n1p1", false);
    r.conv.act("pick_custom", "", &r.cx, &PickDialog(good.clone())).unwrap();
    assert_eq!(r.state(), "destination_chosen");
    let folder = r.conv.st().job.as_ref().unwrap().holding.as_ref().unwrap().folder.clone();
    assert!(Path::new(&folder).starts_with(std::fs::canonicalize(&good).unwrap().join(HOLDING_DIR)), "{folder}");
    assert!(Path::new(&folder).join(FILES_DIR).is_dir());
}

// ---- the whole way ----

#[test]
fn the_whole_conversion_end_to_end_with_the_source_never_written() {
    let r = Rig::new();
    setup_small(&r);
    let before = snapshot(r.src.path());
    drive_to(&r, "verified");
    assert_eq!(r.state(), "verified", "copy and check ran as one");
    let v = r.conv.view(&r.cx);
    assert!(v.paragraphs[0].contains("5 files") && v.paragraphs[0].contains("identical"), "{:?}", v.paragraphs);
    let holding = v.where_now.unwrap().holding;
    assert!(holding.contains("A copy of 5 files") && holding.contains("was checked on"), "{holding}");
    assert_eq!(snapshot(r.src.path()), before);
    // The report is next to the holding folder, private, and lists counts.
    let folder = PathBuf::from(r.conv.st().job.as_ref().unwrap().holding.as_ref().unwrap().folder.clone());
    let report = folder.with_file_name(format!("{}-check-report.txt", folder.file_name().unwrap().to_string_lossy()));
    let text = std::fs::read_to_string(&report).unwrap();
    assert!(text.contains("Differences: 0") && text.contains("Files compared"), "{text}");
    // The commands.
    r.act("show_reformat").unwrap();
    assert_eq!(r.state(), "awaiting_reformat");
    let v = r.conv.view(&r.cx);
    let rf = v.reformat.unwrap();
    assert_eq!(rf.fs, "btrfs");
    let plan = rf.plan.unwrap();
    assert_eq!(plan.make.text, "sudo mkfs.btrfs -f -L 'Games' '/dev/disk/by-uuid/AAAA1111BBBB2222'");
    assert_eq!(plan.unmount.text, "sudo umount '/dev/disk/by-uuid/AAAA1111BBBB2222'");
    assert_eq!(plan.device, "/dev/sdb2");
    assert!(rf.summary.iter().any(|l| l.contains("ERASES everything")) && rf.summary.iter().any(|l| l.contains("verified copy of 5 files")));
    assert!(rf.summary[0].contains("Test SSD") && rf.summary[0].contains("Games"));
    // Switching to ext4 shows the other commands.
    r.act_arg("show_reformat", "ext4").unwrap();
    let p2 = r.conv.view(&r.cx).reformat.unwrap().plan.unwrap();
    assert!(p2.make.text.starts_with("sudo mkfs.ext4 -L 'Games' -E root_owner=1000:1000"), "{}", p2.make.text);
    assert!(r.act_arg("show_reformat", "ntfs").unwrap_err().contains("btrfs or ext4"));
    // Not done yet.
    let e = r.act("check_reformat").unwrap_err();
    assert!(e.contains("Nothing has changed yet"), "{e}");
    assert_eq!(r.state(), "awaiting_reformat");
    // The owner runs the commands (here: the fake drive service now reports a new filesystem).
    reformat_the_drive(&r, "btrfs");
    r.act("check_reformat").unwrap();
    assert_eq!(r.state(), "reformatted");
    // The new filesystem is opened through the same mounting flow, at another folder.
    r.bus.mount_dirs.lock().unwrap().insert(format!("{BLOCKS}sdb2"), r.newfs.path().to_path_buf());
    r.fs.add_mount(r.newfs.path(), "btrfs", "/dev/sdb2", false);
    r.act("back_mount").unwrap();
    assert_eq!(r.bus.mount_calls.load(Ordering::SeqCst), 2);
    std::fs::create_dir(r.newfs.path().join("lost+found")).unwrap();
    r.act("back_start").unwrap();
    r.settle();
    assert_eq!(r.state(), "verified_back");
    assert_eq!(snapshot(&r.newfs.path().join("Games")), snapshot(&r.src.path().join("Games")));
    assert!(r.newfs.path().join("Docs/\u{00e9}t\u{00e9} 2020.txt").exists());
    assert!(!r.newfs.path().join(engine::work_name(&r.conv.st().job.as_ref().unwrap().id)).exists(), "the working folder is gone");
    assert_eq!(snapshot(r.src.path()), before, "the old drive was never written to either");
    // The holding copy: the existing preview and confirm.
    let tc = Trashcan::default();
    let env = TrashEnv::new(r.cx.home.clone(), r.cx.protected.clone(), "");
    let p = r.conv.trash_preview(&tc, &env).unwrap();
    assert_eq!(p.files.len(), 1);
    assert!(p.files[0].path.starts_with("~/Lunaris holding/Games-"), "{}", p.files[0].path);
    let tr = FakeTrasher { done: Mutex::new(Vec::new()), fail: false };
    let t = r.conv.trash_confirm(&tc, &p.token, &env, &tr, 5).unwrap();
    assert!(t.contains("in the trash"), "{t}");
    assert_eq!(tr.done.lock().unwrap().len(), 1);
    assert_eq!(r.state(), "done");
    assert!(folder.exists(), "Lunaris moved nothing itself: only the trash step ran");
    assert!(r.conv.view(&r.cx).where_now.unwrap().holding.contains("moved to the trash"));
    // The token is good once.
    assert!(r.conv.trash_confirm(&tc, &p.token, &env, &tr, 6).is_err());
    // Every action line is counts and sizes: no file name anywhere.
    let log = std::fs::read_to_string(crate::actionlog::log_path(&Paths::under(r.state.path()))).unwrap();
    for name in ["big.bin", "readme", "deep.txt", "one.sav", "Docs", "Empty", "2020.txt"] {
        assert!(!log.contains(name), "{name} is in the action log:\n{log}");
    }
    assert!(log.contains("drive conversion"), "{log}");
}

#[test]
fn the_trash_that_cannot_take_the_copy_leaves_it_where_it_is() {
    let r = Rig::new();
    setup_small(&r);
    set_state_after_copy_back(&r);
    let tc = Trashcan::default();
    let env = TrashEnv::new(r.cx.home.clone(), r.cx.protected.clone(), "");
    let p = r.conv.trash_preview(&tc, &env).unwrap();
    let tr = FakeTrasher { done: Mutex::new(Vec::new()), fail: true };
    let t = r.conv.trash_confirm(&tc, &p.token, &env, &tr, 5).unwrap();
    assert!(t.contains("could not take the holding copy") && t.contains("trash is full") && t.contains("did not delete"), "{t}");
    assert_eq!(r.state(), "done");
    let folder = r.conv.st().job.as_ref().unwrap().holding.as_ref().unwrap().folder.clone();
    assert!(Path::new(&folder).join(FILES_DIR).join("readme.txt").exists());
    assert_eq!(r.conv.st().job.as_ref().unwrap().finish, Some(Finish::LeftInPlace));
    // Outside the home folder the trash is not even offered; keeping is.
    let r2 = Rig::new();
    setup_small(&r2);
    set_state_after_copy_back(&r2);
    let elsewhere = TrashEnv::new(PathBuf::from("/home/someone-else"), vec![], "");
    assert!(r2.conv.trash_preview(&Trashcan::default(), &elsewhere).unwrap_err().contains("outside your home folder"));
    r2.act("keep").unwrap();
    assert_eq!(r2.state(), "done");
    assert_eq!(r2.conv.st().job.as_ref().unwrap().finish, Some(Finish::Kept));
}

/// Gets a job to VerifiedBack quickly (the copy back is the same code as the first copy).
fn set_state_after_copy_back(r: &Rig) {
    drive_to(r, "verified");
    r.act("show_reformat").unwrap();
    reformat_the_drive(r, "btrfs");
    r.act("check_reformat").unwrap();
    r.bus.mount_dirs.lock().unwrap().insert(format!("{BLOCKS}sdb2"), r.newfs.path().to_path_buf());
    r.fs.add_mount(r.newfs.path(), "btrfs", "/dev/sdb2", false);
    r.act("back_mount").unwrap();
    r.act("back_start").unwrap();
    r.settle();
    assert_eq!(r.state(), "verified_back");
}

#[test]
fn the_trash_is_offered_only_after_the_files_on_the_drive_were_checked() {
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "verified");
    let tc = Trashcan::default();
    let env = TrashEnv::new(r.cx.home.clone(), r.cx.protected.clone(), "");
    assert!(r.conv.trash_preview(&tc, &env).unwrap_err().contains("after the files on the drive were checked"));
    assert!(!acts(&r).contains(&"trash"));
}

// ---- the erase step is guarded ----

#[test]
fn a_flipped_byte_stops_everything_until_the_missing_files_are_copied_again() {
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "verified");
    let folder = PathBuf::from(r.conv.st().job.as_ref().unwrap().holding.as_ref().unwrap().folder.clone());
    let victim = folder.join(FILES_DIR).join("Games/big.bin");
    let mt = std::fs::metadata(&victim).unwrap().modified().unwrap();
    let mut d = std::fs::read(&victim).unwrap();
    d[777] ^= 0x40;
    std::fs::write(&victim, d).unwrap();
    std::fs::File::options().write(true).open(&victim).unwrap().set_modified(mt).unwrap();
    std::fs::remove_file(folder.join(FILES_DIR).join("readme.txt")).unwrap();
    r.act("verify").unwrap();
    r.settle();
    assert_eq!(r.state(), "verify_failed");
    let v = r.conv.view(&r.cx);
    assert!(v.paragraphs[0].contains("2 differences"), "{:?}", v.paragraphs);
    assert!(v.paragraphs.iter().any(|p| p.contains("will not show the erase step")));
    assert!(!acts(&r).contains(&"show_reformat") && !acts(&r).contains(&"check_reformat"));
    assert!(acts(&r).contains(&"recopy"));
    assert!(r.act("show_reformat").is_err());
    assert!(v.where_now.unwrap().holding.contains("cannot be trusted yet"));
    assert!(v.reformat.is_none());
    assert_eq!(r.conv.st().job.as_ref().unwrap().holding.as_ref().unwrap().verified, None, "no longer counted as verified");
    r.act("recopy").unwrap();
    r.settle();
    assert_eq!(r.state(), "verified");
    r.act("show_reformat").unwrap();
}

#[test]
fn an_extra_file_in_the_copy_is_a_difference_too() {
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "verified");
    let folder = PathBuf::from(r.conv.st().job.as_ref().unwrap().holding.as_ref().unwrap().folder.clone());
    write(&folder.join(FILES_DIR).join("stray.txt"), "x");
    r.act("verify").unwrap();
    r.settle();
    assert_eq!(r.state(), "verify_failed");
    assert_eq!(r.conv.st().job.as_ref().unwrap().verify.as_ref().unwrap().diffs[0].kind, DiffKind::Extra);
}

#[test]
fn things_that_cannot_be_copied_need_a_tick_each_and_unreadable_files_need_their_own() {
    let r = Rig::new();
    setup_small(&r);
    std::os::unix::fs::symlink("/etc/hostname", r.src.path().join("link1")).unwrap();
    std::os::unix::fs::symlink("/etc", r.src.path().join("link2")).unwrap();
    let fifo = std::ffi::CString::new(r.src.path().join("pipe").to_str().unwrap()).unwrap();
    unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) };
    write(&r.src.path().join("locked.dat"), "x");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(r.src.path().join("locked.dat"), std::fs::Permissions::from_mode(0o000)).unwrap();
    let can_read_anyway = std::fs::File::open(r.src.path().join("locked.dat")).is_ok();
    drive_to(&r, "verified");
    let v = r.conv.view(&r.cx);
    let cats: Vec<(&str, u64)> = v.measure.as_ref().unwrap().skipped.iter().map(|s| (s.cat, s.count)).collect();
    let want_unreadable = if can_read_anyway { vec![] } else { vec![("unreadable", 1)] };
    let mut want: Vec<(&str, u64)> = vec![("links", 2), ("special", 1)];
    want.extend(want_unreadable);
    assert_eq!(cats, want);
    assert!(v.measure.unwrap().skipped.iter().all(|s| s.needs_tick && !s.accepted));
    assert_eq!(r.state(), "verified", "the copy itself is clean");
    let o = acts(&r);
    assert!(!o.contains(&"show_reformat"), "{o:?}");
    let job = r.conv.st().job.clone().unwrap();
    assert!(offered(&job, &Connection::Connected { mounted: true, read_only: false }, Run::Idle).contains(&Act::Accept));
    assert!(r.act("show_reformat").is_err(), "not before every kind is ticked");
    // A tick for a count other than the one shown is refused.
    assert!(r.act_arg("accept", "links:1").unwrap_err().contains("changed since you read it"));
    assert!(r.act_arg("accept", "everything:1").is_err());
    let (tl, ts) = (tick(&r, "links"), tick(&r, "special"));
    r.act_arg("accept", &tl).unwrap();
    r.act_arg("accept", &ts).unwrap();
    if can_read_anyway {
        assert!(acts(&r).contains(&"show_reformat"));
    } else {
        assert!(!acts(&r).contains(&"show_reformat"), "the unreadable file has not been ticked");
        assert!(r.act("show_reformat").is_err());
        assert!(r.act_arg("accept", "unreadable:5").is_err());
        let tu = tick(&r, "unreadable");
        r.act_arg("accept", &tu).unwrap();
        assert!(acts(&r).contains(&"show_reformat"));
    }
    r.act("show_reformat").unwrap();
    let v = r.conv.view(&r.cx);
    assert!(v.reformat.unwrap().summary.iter().any(|l| l.contains("NOT in that copy")));
    std::fs::set_permissions(r.src.path().join("locked.dat"), std::fs::Permissions::from_mode(0o644)).unwrap();
}

#[test]
fn a_copy_or_drive_that_changed_since_the_check_sends_the_job_back_to_be_checked() {
    // The drive gained a file after the check.
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "verified");
    write(&r.src.path().join("new-since-check.txt"), "hello");
    let e = r.act("show_reformat").unwrap_err();
    assert!(e.contains("changed since the check: 1 new"), "{e}");
    assert_eq!(r.state(), "copied");
    assert!(r.conv.st().job.as_ref().unwrap().holding.as_ref().unwrap().verified.is_none());
    assert!(acts(&r).contains(&"verify"));
    // The holding copy lost a file after the check.
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "verified");
    let folder = PathBuf::from(r.conv.st().job.as_ref().unwrap().holding.as_ref().unwrap().folder.clone());
    std::fs::remove_file(folder.join(FILES_DIR).join("readme.txt")).unwrap();
    let e = r.act("show_reformat").unwrap_err();
    assert!(e.contains("not what was checked"), "{e}");
    assert_eq!(r.state(), "copied");
}

// ---- identity: every step checks it again ----

#[test]
fn every_step_that_touches_the_drive_refuses_a_different_drive() {
    type Change = (&'static str, fn(&mut Block));
    let changes: [Change; 5] = [
        ("another filesystem id", |b| b.uuid = "ZZZZ0000ZZZZ0000".into()),
        ("another size", |b| b.size_bytes += 1_000_000),
        ("another drive (serial)", |b| b.drive_serial = "SOMEONE-ELSE".into()),
        ("another place on the drive", |b| b.part_offset += 4096),
        ("another partition number", |b| b.part_number = 3),
    ];
    for (label, change) in changes {
        // Before opening it.
        let r = Rig::new();
        r.conv.choose(&r.id(), &r.cx).unwrap();
        r.edit_source(change);
        let e = r.act("mount").unwrap_err();
        assert!(!e.is_empty(), "{label}");
        assert_eq!((r.state().as_str(), r.bus.mount_calls.load(Ordering::SeqCst)), ("chosen", 0), "{label}: nothing was mounted");
        assert!(!acts(&r).contains(&"mount"), "{label}");
        // While measuring, copying and checking each step is refused with the drive swapped.
        for (state, act) in [("source_mounted", "measure"), ("destination_chosen", "copy"), ("verified", "verify"), ("verified", "show_reformat")] {
            let r = Rig::new();
            setup_small(&r);
            drive_to(&r, state);
            assert_eq!(r.state(), state, "{label}");
            let snap = snapshot(r.src.path());
            r.edit_source(change);
            assert!(r.act(act).is_err(), "{label}: {act} must refuse");
            assert_eq!(r.state(), state, "{label}: {act} changed nothing");
            assert_eq!(r.conv.st().run, Run::Idle, "{label}: no worker started");
            assert_eq!(snapshot(r.src.path()), snap);
            // Different, not "not connected": the words say which.
            let v = r.conv.view(&r.cx);
            assert!(matches!(v.connection, Connection::Different { .. } | Connection::NotConnected), "{label}: {:?}", v.connection);
            assert!(v.blocked.is_some());
        }
    }
}

#[test]
fn identity_after_the_reformat_is_the_new_filesystem_on_the_same_place() {
    let r = Rig::new();
    setup_small(&r);
    set_state_after_copy_back(&r);
    // Back to a state in which the new filesystem has to be found again: a different size is refused.
    let r2 = Rig::new();
    setup_small(&r2);
    drive_to(&r2, "verified");
    r2.act("show_reformat").unwrap();
    reformat_the_drive(&r2, "ext4");
    r2.edit_source(|b| b.size_bytes = 500_000_000_000);
    let e = r2.act("check_reformat").unwrap_err();
    assert!(e.contains("size") && e.contains("will not go on"), "{e}");
    assert_eq!(r2.state(), "awaiting_reformat");
    // The same size and place but another drive: not this drive.
    let r3 = Rig::new();
    setup_small(&r3);
    drive_to(&r3, "verified");
    r3.act("show_reformat").unwrap();
    reformat_the_drive(&r3, "btrfs");
    r3.edit_source(|b| b.drive_serial = "OTHER".into());
    assert!(r3.act("check_reformat").unwrap_err().contains("another serial number or model"));
    assert_eq!(r3.state(), "awaiting_reformat");
    // Formatted again as NTFS by Windows: explained, stays.
    let r4 = Rig::new();
    setup_small(&r4);
    drive_to(&r4, "verified");
    r4.act("show_reformat").unwrap();
    r4.edit_source(|b| b.uuid = "NEW-NTFS-ID".into());
    assert!(r4.act("check_reformat").unwrap_err().contains("not a Linux format"));
    assert_eq!(r4.state(), "awaiting_reformat");
}

#[test]
fn a_new_drive_is_not_copied_onto_when_it_is_not_what_was_made() {
    // Not empty.
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "verified");
    r.act("show_reformat").unwrap();
    reformat_the_drive(&r, "btrfs");
    r.act("check_reformat").unwrap();
    r.bus.mount_dirs.lock().unwrap().insert(format!("{BLOCKS}sdb2"), r.newfs.path().to_path_buf());
    r.fs.add_mount(r.newfs.path(), "btrfs", "/dev/sdb2", false);
    r.act("back_mount").unwrap();
    write(&r.newfs.path().join("somebody-elses.txt"), "x");
    let e = r.act("back_start").unwrap_err();
    assert!(e.contains("not empty") && e.contains("somebody-elses.txt") && e.contains("never replaces"), "{e}");
    assert_eq!(r.state(), "reformatted");
    std::fs::remove_file(r.newfs.path().join("somebody-elses.txt")).unwrap();
    // Mounted as something else than what was made.
    r.fs.lines.lock().unwrap().iter_mut().find(|l| l.point == r.newfs.path()).unwrap().fstype = "ntfs".into();
    assert!(r.act("back_start").unwrap_err().contains("not as btrfs"));
    r.fs.lines.lock().unwrap().iter_mut().find(|l| l.point == r.newfs.path()).unwrap().fstype = "btrfs".into();
    // The top folder is not the owner's: the chown line is shown, quoted, for the owner to run.
    let read_only = ReadOnly::new([r.newfs.path().to_path_buf()]);
    let e = r.act("back_start");
    read_only.restore();
    if std::fs::File::create(r.newfs.path().join("probe")).is_ok() {
        let _ = std::fs::remove_file(r.newfs.path().join("probe"));
    } else {
        unreachable!();
    }
    if let Err(e) = e {
        assert!(e.contains("sudo chown 1000:1000 '") && e.contains("belongs to the system"), "{e}");
    }
    // The holding copy changed since it was checked: not copied from.
    let folder = PathBuf::from(r.conv.st().job.as_ref().unwrap().holding.as_ref().unwrap().folder.clone());
    std::fs::remove_file(folder.join(FILES_DIR).join("readme.txt")).unwrap();
    let e = r.act("back_start").unwrap_err();
    assert!(e.contains("not what was checked"), "{e}");
    assert_eq!(r.state(), "reformatted");
}

// ---- the drive is not there ----

#[test]
fn an_unplugged_drive_blocks_what_needs_it_and_changes_nothing() {
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "destination_chosen");
    let keep = r.bus.blocks.lock().unwrap().clone();
    r.bus.blocks.lock().unwrap().retain(|b| !b.path.ends_with("sdb2"));
    let v = r.conv.view(&r.cx);
    assert_eq!(v.blocked.as_deref(), Some(NOT_CONNECTED));
    assert_eq!(v.connection, Connection::NotConnected);
    assert!(acts(&r).contains(&"abandon") && !acts(&r).iter().any(|a| ["verify", "recopy", "mount", "measure"].contains(a)));
    assert!(!acts(&r).contains(&"copy"));
    assert!(r.act("copy").unwrap_err().contains("not connected"));
    assert_eq!(r.state(), "destination_chosen");
    // The service itself not answering is said differently.
    *r.bus.down.lock().unwrap() = true;
    assert!(r.conv.view(&r.cx).blocked.unwrap().contains("could not ask the system"));
    *r.bus.down.lock().unwrap() = false;
    // Plugged in again: carries on.
    *r.bus.blocks.lock().unwrap() = keep;
    assert!(acts(&r).contains(&"copy"));
    r.act("copy").unwrap();
    r.settle();
    assert_eq!(r.state(), "verified");
}

// ---- restarting ----

#[test]
fn a_restart_at_every_resting_state_picks_up_where_it_was() {
    for goal in ["chosen", "source_mounted", "measured", "destination_chosen", "verified", "awaiting_reformat"] {
        let r = Rig::new();
        setup_small(&r);
        drive_to(&r, goal);
        let before = r.conv.view(&r.cx);
        assert_eq!(before.state, goal);
        let again = r.restarted();
        let v = again.view(&r.cx);
        assert_eq!(v.state, goal, "{goal}");
        assert_eq!(v.where_now.as_ref().map(|w| (&w.source, &w.holding)), before.where_now.as_ref().map(|w| (&w.source, &w.holding)), "{goal}");
        assert_eq!(v.actions.iter().map(|a| a.id).collect::<Vec<_>>(), before.actions.iter().map(|a| a.id).collect::<Vec<_>>(), "{goal}");
        assert_eq!(v.reformat.as_ref().map(|r| r.fs.clone()), before.reformat.as_ref().map(|r| r.fs.clone()));
    }
    // After the reformat, and after the copy back.
    let r = Rig::new();
    setup_small(&r);
    set_state_after_copy_back(&r);
    let again = r.restarted();
    assert_eq!(again.view(&r.cx).state, "verified_back");
    assert!(again.view(&r.cx).actions.iter().any(|a| a.id == "trash"));
    assert_eq!(again.view(&r.cx).where_now.unwrap().holding, r.conv.view(&r.cx).where_now.unwrap().holding);
}

#[test]
fn a_restart_while_copying_offers_continue_and_the_copy_finishes_from_what_is_there() {
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "destination_chosen");
    // As if Lunaris was closed halfway: some files copied, the job saved as "copying".
    let folder = PathBuf::from(r.conv.st().job.as_ref().unwrap().holding.as_ref().unwrap().folder.clone());
    std::fs::create_dir_all(folder.join(FILES_DIR).join("Docs")).unwrap();
    std::fs::copy(r.src.path().join("readme.txt"), folder.join(FILES_DIR).join("readme.txt")).unwrap();
    write(&folder.join(WORK_DIR).join("3.part"), "half a file");
    r.conv.st().job.as_mut().unwrap().state = State::Copying;
    {
        let mut st = r.conv.st();
        r.conv.save(&mut st);
    }
    let again = r.restarted();
    let v = again.view(&r.cx);
    assert_eq!((v.state, v.interrupted, v.running), ("copying", true, false));
    assert!(v.paragraphs.iter().any(|p| p.contains("Press Continue")));
    let ids: Vec<_> = v.actions.iter().map(|a| a.id).collect();
    assert!(ids.contains(&"resume") && ids.contains(&"abandon") && !ids.contains(&"cancel"), "{ids:?}");
    again.act("resume", "", &r.cx, &NoDialog).unwrap();
    let t = Instant::now();
    while again.st().run != Run::Idle {
        assert!(t.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(again.view(&r.cx).state, "verified");
    assert!(!folder.join(WORK_DIR).join("3.part").exists());
}

#[test]
fn a_restart_while_checking_or_copying_back_offers_continue_too() {
    for state in [State::Verifying, State::CopyingBack, State::VerifyingBack] {
        let r = Rig::new();
        setup_small(&r);
        drive_to(&r, "verified");
        {
            let mut st = r.conv.st();
            let j = st.job.as_mut().unwrap();
            j.state = state;
            if state != State::Verifying {
                j.new_fs = Some(NewFs { uuid: "11111111-2222-3333-4444-555555555555".into(), fs_type: "btrfs".into() });
            }
            r.conv.save(&mut st);
        }
        let again = r.restarted();
        let v = again.view(&r.cx);
        assert!(v.interrupted, "{state:?}");
        assert!(v.title.contains("stopped"), "{}", v.title);
    }
}

#[test]
fn a_damaged_job_file_is_reported_and_set_aside_on_request() {
    let r = Rig::new();
    r.conv.choose(&r.id(), &r.cx).unwrap();
    let file = store::path(&Paths::under(r.state.path()));
    std::fs::write(&file, "garbage").unwrap();
    let again = r.restarted();
    let v = again.view(&r.cx);
    assert!(v.damaged.unwrap().contains("untouched"));
    assert!(again.choose(&r.id(), &r.cx).is_err());
    again.act("forget", "", &r.cx, &NoDialog).unwrap();
    assert!(file.with_extension("json.damaged").exists());
    assert!(!again.view(&r.cx).has_job);
    again.choose(&r.id(), &r.cx).unwrap();
}

// ---- working: pause, cancel, room running out ----

/// Holds the copy worker (and only it) inside its free-space look until the test lets it go. No sleeps decide anything:
/// while the worker waits here the copy cannot have finished.
struct Latch {
    state: Mutex<(usize, usize)>,
    changed: std::sync::Condvar,
}

impl Latch {
    fn new() -> Arc<Latch> {
        Arc::new(Latch { state: Mutex::new((0, 0)), changed: std::sync::Condvar::new() })
    }

    /// The hook for `set_free`: the worker thread counts itself in and waits until it is allowed through.
    fn hook(self: &Arc<Self>) -> impl FnMut(&Path) -> Option<u64> + Send + 'static {
        let me = self.clone();
        move |_| {
            if std::thread::current().name() == Some("lunaris-convert") {
                let mut g = me.state.lock().unwrap();
                g.0 += 1;
                me.changed.notify_all();
                while g.1 < g.0 {
                    g = me.changed.wait(g).unwrap();
                }
            }
            Some(10 << 40)
        }
    }

    /// Waits until the worker is inside the hook.
    fn wait_inside(&self) {
        let g = self.state.lock().unwrap();
        let (g, t) = self.changed.wait_timeout_while(g, Duration::from_secs(20), |s| s.0 == 0).unwrap();
        assert!(!t.timed_out() && g.0 > 0, "the worker never reached the hook");
    }

    fn open(&self) {
        self.state.lock().unwrap().1 = usize::MAX;
        self.changed.notify_all();
    }
}

/// Waits until the number of files done stops changing (the worker is parked), and returns it.
fn parked_files(r: &Rig) -> u64 {
    let mut last = r.conv.view(&r.cx).progress.unwrap().files_done;
    let mut same = 0;
    for _ in 0..400 {
        std::thread::sleep(Duration::from_millis(25));
        let now = r.conv.view(&r.cx).progress.unwrap().files_done;
        same = if now == last { same + 1 } else { 0 };
        last = now;
        if same >= 6 {
            return last;
        }
    }
    panic!("the copy never settled");
}

#[test]
fn pause_holds_the_copy_until_continue() {
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "destination_chosen");
    let latch = Latch::new();
    r.fs.set_free(latch.hook());
    r.act("copy").unwrap();
    latch.wait_inside();
    // The worker is held inside its first look at the free space: it cannot have finished.
    assert!(acts(&r).contains(&"pause") && acts(&r).contains(&"cancel") && !acts(&r).contains(&"abandon"));
    r.act("pause").unwrap();
    let v = r.conv.view(&r.cx);
    assert!(v.paused && v.title.contains("paused"));
    assert!(acts(&r).contains(&"resume"));
    latch.open();
    let at = parked_files(&r);
    assert!(at < 5, "paused before the copy could finish");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(r.conv.view(&r.cx).progress.unwrap().files_done, at, "nothing moves while paused");
    assert_eq!(r.state(), "copying");
    r.act("resume").unwrap();
    r.settle();
    assert_eq!(r.state(), "verified");
}

#[test]
fn cancel_leaves_the_partial_copy_and_says_so() {
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "destination_chosen");
    let latch = Latch::new();
    r.fs.set_free(latch.hook());
    r.act("copy").unwrap();
    latch.wait_inside();
    r.act("cancel").unwrap();
    latch.open();
    r.settle();
    assert_eq!(r.state(), "cancelled");
    let v = r.conv.view(&r.cx);
    assert!(v.paragraphs[0].contains("keeps what was copied so far") || v.paragraphs[0].contains("may be incomplete"), "{:?}", v.paragraphs);
    let holding = v.where_now.unwrap().holding;
    assert!(holding.contains("NOT a verified copy") && holding.contains("leaves it there"), "{holding}");
    let folder = PathBuf::from(r.conv.st().job.as_ref().unwrap().holding.as_ref().unwrap().folder.clone());
    assert!(folder.exists());
    assert_eq!(acts(&r), ["forget"]);
    assert!(r.conv.card().is_none());
}

#[test]
fn the_destination_filling_up_stops_with_a_plain_line_and_continue_finishes_it() {
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "destination_chosen");
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    r.fs.set_free(move |_| if c.fetch_add(1, Ordering::SeqCst) < 4 { Some(10 << 40) } else { Some(2000) });
    r.act("copy").unwrap();
    r.settle();
    let v = r.conv.view(&r.cx);
    assert_eq!(v.state, "copying");
    assert!(v.error.unwrap().contains("running out of room"));
    assert!(!v.running);
    assert!(acts(&r).contains(&"resume"));
    r.fs.set_free(|_| Some(10 << 40));
    r.act("resume").unwrap();
    r.settle();
    assert_eq!(r.state(), "verified");
}

#[test]
fn a_second_worker_cannot_start_while_one_runs() {
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "destination_chosen");
    r.fs.set_free(|_| {
        std::thread::sleep(Duration::from_millis(60));
        Some(10 << 40)
    });
    r.act("copy").unwrap();
    assert!(r.act("copy").is_err());
    assert!(r.act("verify").is_err());
    r.act("cancel").unwrap();
    r.settle();
}

#[test]
fn unknown_and_unoffered_steps_are_refused() {
    let r = Rig::new();
    assert!(r.act("mount").unwrap_err().contains("no drive conversion"));
    r.conv.choose(&r.id(), &r.cx).unwrap();
    for a in ["copy", "verify", "show_reformat", "back_start", "trash", "keep", "forget", "format", "mkfs", "wipefs", "umount", ""] {
        assert!(r.act(a).is_err(), "{a}");
    }
    assert_eq!(r.state(), "chosen");
    assert_eq!(r.bus.mount_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn the_window_cannot_name_a_path_or_a_device() {
    // The only text a button takes is a place id issued by the last list, a format name or a tick.
    let r = Rig::new();
    setup_small(&r);
    drive_to(&r, "measured");
    for evil in ["/etc", "/", "/dev/sdb2", "../..", &r.cx.home.to_string_lossy()] {
        assert!(r.act_arg("pick_dest", evil).is_err(), "{evil}");
    }
    assert_eq!(r.state(), "measured");
}
