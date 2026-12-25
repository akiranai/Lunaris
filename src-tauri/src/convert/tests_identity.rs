//! The whole life of a job on drives that can and cannot be told from another one.

use super::testsupport::*;
use std::collections::BTreeSet;
use super::*;

const NEW_ID: &str = "11111111-2222-3333-4444-555555555555";

fn to(r: &Rig, goal: &str) {
    make_tree(r.src.path());
    r.conv.choose(&r.id(), &r.cx).unwrap();
    for act in ["mount", "measure", "pick_dest", "copy", "show_reformat"] {
        if r.state() == goal {
            return;
        }
        let place = if act == "pick_dest" { r.conv.view(&r.cx).proposals.unwrap().into_iter().find(|p| p.ok).unwrap().id } else { String::new() };
        r.act_arg(act, &place).unwrap();
        r.settle();
    }
    assert_eq!(r.state(), goal);
}

/// The owner unmounted the drive and ran the commands.
fn erase(r: &Rig) {
    r.fs.lines.lock().unwrap().retain(|l| l.point != r.src.path());
    r.edit_source(|b| {
        b.mount_points.clear();
        b.fs_type = "btrfs".into();
        b.uuid = NEW_ID.into();
    });
}

/// Another drive laid out like the test's one, with a Linux format on it.
fn twin(serial: &str) -> Block {
    Block { path: format!("{BLOCKS}sdc2"), device: "/dev/sdc2".into(), uuid: "99999999-2222-3333-4444-555555555555".into(), fs_type: "btrfs".into(), drive_serial: serial.into(), part_uuid: "99887766-02".into(), drives: BTreeSet::from(["sdc".to_string()]), ..ntfs_block() }
}

fn plug(r: &Rig, b: Block) {
    r.bus.blocks.lock().unwrap().push(b);
}

fn unplug(r: &Rig, name: &str) -> Block {
    let mut g = r.bus.blocks.lock().unwrap();
    let i = g.iter().position(|b| b.path.ends_with(name)).unwrap();
    g.remove(i)
}

fn saved(r: &Rig) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(store::path(&Paths::under(r.state.path()))).unwrap()).unwrap()
}

/// The commands, when they are shown.
fn plan(v: &view::View) -> Option<&reformat::Plan> {
    v.reformat.as_ref().and_then(|x| x.plan.as_ref())
}

fn blocked(r: &Rig) -> String {
    r.conv.view(&r.cx).blocked.unwrap_or_default()
}

#[test]
fn a_drive_without_a_serial_number_is_copied_and_checked_and_then_handed_to_its_owner() {
    let r = Rig::new();
    r.edit_source(|b| b.drive_serial.clear());
    to(&r, "chosen");
    assert!(r.conv.view(&r.cx).paragraphs.join(" ").contains("you would then copy the files back yourself"));
    for act in ["mount", "measure"] {
        r.act(act).unwrap();
        r.settle();
    }
    let place = r.conv.view(&r.cx).proposals.unwrap().into_iter().find(|p| p.ok).unwrap().id;
    r.act_arg("pick_dest", &place).unwrap();
    r.act("copy").unwrap();
    r.settle();
    r.act("show_reformat").unwrap();
    let v = r.conv.view(&r.cx);
    let p = plan(&v).expect("the commands are shown");
    assert!(p.weak_note.as_ref().unwrap().contains("no serial number of its own") && p.expect_note.contains("this drive reports no serial number"), "{p:?}");
    assert!(v.paragraphs.join(" ").contains("Copy your files back yourself then, from ~/"), "{:?}", v.paragraphs);
    let mounts = r.bus.mount_calls.load(Ordering::SeqCst);
    // Erased; the drive itself, its twin in its place, both, and after a restart: never taken for the drive.
    erase(&r);
    let refuses = |conv: &Arc<Convert>, at: &str| {
        let e = conv.act("check_reformat", "", &r.cx, &NoDialog).unwrap_err();
        assert!(e.contains("copy your files back yourself from the holding copy"), "{at}: {e}");
        let v = conv.view(&r.cx);
        assert_eq!(v.state, "awaiting_reformat", "{at}");
        assert!(plan(&v).is_none(), "{at}: no commands beside a drive that is not known");
        assert!(v.blocked.unwrap().contains("cannot tell whether this is the drive you chose"), "{at}");
    };
    refuses(&r.conv, "the drive itself");
    plug(&r, twin(""));
    refuses(&r.conv, "with its twin");
    let mine = unplug(&r, "sdb2");
    refuses(&r.conv, "the twin alone");
    refuses(&r.restarted(), "after a restart");
    unplug(&r, "sdc2");
    assert!(r.act("check_reformat").unwrap_err().contains("not connected"));
    plug(&r, mine);
    assert_eq!(r.bus.mount_calls.load(Ordering::SeqCst), mounts, "nothing was mounted");
    // The way out that the words name is there, and keeps the note of where the copy is.
    assert!(r.conv.view(&r.cx).actions.iter().any(|a| a.id == "abandon" && a.label.starts_with("Stop here")));
    r.act("abandon").unwrap();
    assert!(r.conv.st().job.as_ref().unwrap().erase_unsure);
    r.act("forget").unwrap();
    assert!(r.conv.candidates().past[0].note.contains("may be the only copy"));
}

#[test]
fn a_drive_with_a_serial_number_is_followed_to_the_end_over_other_ports_and_restarts() {
    let r = Rig::new();
    to(&r, "awaiting_reformat");
    // Another port, a restart of the PC, another drive of the same model beside it.
    plug(&r, twin("SERIAL-TWO"));
    r.edit_source(|b| (b.device, b.drives) = ("/dev/sdf2".into(), BTreeSet::from(["sdf".to_string()])));
    assert_eq!(r.restarted().view(&r.cx).blocked, None);
    erase(&r);
    r.bus.blocks.lock().unwrap().reverse();
    let again = r.restarted();
    again.act("check_reformat", "", &r.cx, &NoDialog).unwrap();
    let j = again.st().job.clone().unwrap();
    assert_eq!((j.state, j.new_fs.unwrap().uuid.as_str()), (State::Reformatted, NEW_ID));
    // A clone with the old id turns up: which one was erased is not sure any more.
    plug(&r, Block { uuid: ntfs_block().uuid, fs_type: "ntfs".into(), path: format!("{BLOCKS}sdd2"), device: "/dev/sdd2".into(), ..twin("SERIAL-THREE") });
    let b = again.view(&r.cx).blocked.unwrap();
    assert!(b.contains("the old id of this job is connected"), "{b}");
    assert!(again.act("back_mount", "", &r.cx, &NoDialog).is_err());
    unplug(&r, "sdd2");
    assert_eq!(again.view(&r.cx).blocked, None);
}

#[test]
fn two_docks_with_one_serial_number_stop_the_job_until_the_other_is_away() {
    let r = Rig::new();
    to(&r, "awaiting_reformat");
    assert!(plan(&r.conv.view(&r.cx)).is_some());
    plug(&r, twin("SERIAL-ONE"));
    assert!(blocked(&r).starts_with(ident::TWINS), "{}", blocked(&r));
    assert!(plan(&r.conv.view(&r.cx)).is_none(), "no commands while two look alike");
    erase(&r);
    assert!(r.act("check_reformat").unwrap_err().starts_with(ident::TWINS));
    // The wrong one taken away.
    let mine = unplug(&r, "sdb2");
    assert!(r.act("check_reformat").unwrap_err().starts_with(ident::OTHER_PARTITION));
    assert_eq!(r.state(), "awaiting_reformat");
    unplug(&r, "sdc2");
    plug(&r, mine);
    r.act("check_reformat").unwrap();
    assert_eq!(r.state(), "reformatted");
}

#[test]
fn a_job_from_before_and_a_job_for_a_version_from_before_are_both_read() {
    let r = Rig::new();
    to(&r, "awaiting_reformat");
    // As the version before saved it.
    let file = store::path(&Paths::under(r.state.path()));
    let mut old = saved(&r);
    let s = old["source"].as_object_mut().unwrap();
    assert!(s.remove("part_key").is_some_and(|k| !k.as_str().unwrap().is_empty()));
    std::fs::write(&file, serde_json::to_vec(&old).unwrap()).unwrap();
    let again = r.restarted();
    let v = again.view(&r.cx);
    assert_eq!((v.state, v.blocked, v.damaged), ("awaiting_reformat", None, None));
    assert_eq!(saved(&r)["source"]["part_key"], serde_json::json!(identity_of(&ntfs_block(), SALT).part_key), "learned at the first look, and saved");
    // The version before reads what this one saves.
    #[derive(serde::Deserialize)]
    #[allow(dead_code)]
    struct Before {
        uuid: String,
        size_bytes: u64,
        drive_key: String,
        part_number: u32,
        part_offset: u64,
        fs_type: String,
        weak_serial: bool,
    }
    let b: Before = serde_json::from_value(saved(&r)["source"].clone()).unwrap();
    assert_eq!((b.drive_key, b.weak_serial), (identity_of(&ntfs_block(), SALT).drive_key, false));
    assert_eq!(saved(&r)["version"], old["version"]);
}

#[test]
fn a_drive_the_system_started_to_use_is_not_touched_any_more() {
    for (system, words) in [(SystemUse::Yes, "The running system uses this drive now."), (SystemUse::NotKnown, "Lunaris cannot tell whether the running system uses this drive.")] {
        let r = Rig::new();
        to(&r, "awaiting_reformat");
        r.edit_source(|b| b.system = system);
        assert!(blocked(&r).starts_with(words), "{}", blocked(&r));
        assert!(plan(&r.conv.view(&r.cx)).is_none());
    }
}

#[test]
fn what_is_not_offered_says_why_and_names_only_reasons_that_apply() {
    let note = |f: &dyn Fn(&mut Block)| {
        let r = Rig::new();
        let id = r.id();
        r.edit_source(f);
        let c = r.conv.candidates();
        assert!(c.rows.is_empty(), "{:?}", c.rows);
        let why = c.note.strip_prefix("No Windows-format partition (NTFS, exFAT or FAT32) that Lunaris can convert is connected. 1 Windows-format partition is not offered: ").unwrap_or_else(|| panic!("{}", c.note)).to_string();
        // Choosing it all the same (the list was old) is refused with the same words.
        assert_eq!(r.conv.choose(&id, &r.cx).unwrap_err(), format!("Lunaris cannot convert that drive: it is {why}"));
        why
    };
    let known = |b: &mut Block| b.system = SystemUse::No;
    assert_eq!(note(&|b| b.system = SystemUse::Yes), "on a drive the running system uses.");
    assert_eq!(note(&|b| b.system = SystemUse::NotKnown), "on a drive Lunaris cannot tell from the running system\u{2019}s.");
    assert_eq!(note(&|b| b.crypto_backing = Some("/x".into())), "encrypted.");
    assert_eq!(note(&|b| b.fstab = true), "mounted by the system at start-up.");
    assert_eq!(note(&|b| { known(b); b.direct = false }), "inside LVM, RAID or a disk image.");
    assert_eq!(note(&|b| b.uuid.clear()), "without an id Lunaris could know it by.");
    // One that is offered: the note is about the others only, and there is none when there are none.
    let r = Rig::new();
    r.edit_source(known);
    assert_eq!(r.conv.candidates().note, "");
    plug(&r, Block { fs_type: "vfat".into(), system: SystemUse::Yes, ..twin("X1Y2Z3") });
    assert_eq!(r.conv.candidates().note, "1 more Windows-format partition is not offered: on a drive the running system uses.");
}

/// The job's card is out of the reader (or the drive out of the dock) and another one is in the same slot: the slot
/// reports the serial number, so all that is seen of the drive is the same.
fn other_card(id: &str, fs: &str) -> Block {
    Block { uuid: id.into(), fs_type: fs.into(), label: "Camera".into(), ..ntfs_block() }
}

#[test]
fn another_card_in_the_same_reader_is_never_taken_for_the_erased_one() {
    // The usual card: no id of its own in the partition table. Said before anything is erased, not after.
    for part in ["", "00000000-02"] {
        let r = Rig::new();
        r.edit_source(|b| b.part_uuid = part.into());
        to(&r, "chosen");
        let first = r.conv.view(&r.cx).paragraphs.join(" ");
        assert!(first.contains("cannot recognise it any more once you erase it") && first.contains("you would then copy the files back yourself") && !first.contains("no serial number"), "{first}");
        for act in ["mount", "measure", "pick_dest", "copy", "show_reformat"] {
            let place = if act == "pick_dest" { r.conv.view(&r.cx).proposals.unwrap().into_iter().find(|p| p.ok).unwrap().id } else { String::new() };
            r.act_arg(act, &place).unwrap();
            r.settle();
        }
        let v = r.conv.view(&r.cx);
        assert!(plan(&v).is_some() && v.paragraphs.join(" ").contains("Copy your files back yourself then, from ~/"), "{:?}", v.paragraphs);
        unplug(&r, "sdb2");
        for card in [other_card("1234-ABCD", "exfat"), other_card(NEW_ID, "ext4"), Block { has_filesystem: false, ..other_card("", "") }] {
            plug(&r, Block { part_uuid: part.into(), ..card });
            let e = r.act("check_reformat").unwrap_err();
            assert!(e.contains("cannot tell whether this is the drive you chose") && !e.to_lowercase().contains("format command") && !e.contains("run it again"), "{e}");
            assert_eq!(r.state(), "awaiting_reformat");
            assert!(!blocked(&r).contains("format command"), "{}", blocked(&r));
            unplug(&r, "sdb2");
        }
    }
    // A job whose partition has an id: the other card has another one, or none.
    let r = Rig::new();
    to(&r, "awaiting_reformat");
    unplug(&r, "sdb2");
    for part in ["", "00000000-02", "99887766-02"] {
        for (id, fs) in [("1234-ABCD", "exfat"), (NEW_ID, "ext4")] {
            plug(&r, Block { part_uuid: part.into(), ..other_card(id, fs) });
            let e = r.act("check_reformat").unwrap_err();
            assert!(e.starts_with(ident::OTHER_PARTITION), "{part} {fs}: {e}");
            unplug(&r, "sdb2");
        }
    }
    assert_eq!(r.state(), "awaiting_reformat");
}

#[test]
fn an_unplugged_drive_without_a_serial_number_is_not_mixed_up_with_its_twin() {
    let r = Rig::new();
    r.edit_source(|b| b.drive_serial.clear());
    to(&r, "verified");
    let mine = unplug(&r, "sdb2");
    plug(&r, twin(""));
    assert!(blocked(&r).starts_with("Lunaris cannot tell whether this is the drive you chose."), "{}", blocked(&r));
    unplug(&r, "sdc2");
    plug(&r, mine);
    assert_eq!(blocked(&r), "");
}

#[test]
fn a_line_in_the_systems_table_for_the_new_drive_does_not_stop_the_copy_back() {
    let r = Rig::new();
    to(&r, "awaiting_reformat");
    erase(&r);
    r.act("check_reformat").unwrap();
    // The owner listed it for a folder below /home: the kernel lookup now counts the drive as in use.
    r.edit_source(|b| (b.system, b.fstab) = (SystemUse::Yes, true));
    assert_eq!(blocked(&r), "");
    r.bus.mount_dirs.lock().unwrap().insert(format!("{BLOCKS}sdb2"), r.newfs.path().to_path_buf());
    r.fs.add_mount(r.newfs.path(), "btrfs", "/dev/sdb2", false);
    r.act("back_mount").unwrap();
    r.act("back_start").unwrap();
    r.settle();
    assert_eq!(r.state(), "verified_back");
    // Only the new filesystem of the job itself: mounted as a folder the system runs from, it is not written to.
    for core in ["/", "/home", "/var"] {
        r.edit_source(|b| b.mount_points = vec![core.into()]);
        assert!(blocked(&r).contains("mounted in a place Lunaris does not use"), "{core}: {}", blocked(&r));
    }
}

#[test]
fn every_loss_is_named_when_measuring_and_above_the_commands() {
    let names = ["Windows permissions", "alternate data streams", "hidden", "read-only", "creation date"];
    let r = Rig::new();
    to(&r, "source_mounted");
    let all = |t: &str, at: &str| for n in names { assert!(t.contains(n), "{at}: {n} is not in: {t}") };
    all(&r.conv.view(&r.cx).paragraphs.join(" "), "before measuring");
    r.act("measure").unwrap();
    r.settle();
    all(&r.conv.view(&r.cx).paragraphs.join(" "), "measured");
    let r = Rig::new();
    to(&r, "awaiting_reformat");
    all(&r.conv.view(&r.cx).reformat.unwrap().summary.join(" "), "above the commands");
}
