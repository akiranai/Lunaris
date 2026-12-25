//! The safety fix round: each test is one finding of the review (named in the test).

use super::testsupport::*;
use std::sync::atomic::Ordering;
use std::collections::HashSet;
use super::*;

fn acts(r: &Rig) -> Vec<&'static str> {
    r.conv.view(&r.cx).actions.iter().map(|a| a.id).collect()
}

fn first_place(r: &Rig) -> String {
    r.conv.view(&r.cx).proposals.unwrap().into_iter().find(|p| p.ok).expect("a place").id
}

fn to_verified(r: &Rig) {
    make_tree(r.src.path());
    r.conv.choose(&r.id(), &r.cx).unwrap();
    r.act("mount").unwrap();
    r.settle();
    r.act("measure").unwrap();
    r.settle();
    r.act_arg("pick_dest", &first_place(r)).unwrap();
    r.act("copy").unwrap();
    r.settle();
    assert_eq!(r.state(), "verified");
}

fn holding_dir(r: &Rig) -> PathBuf {
    PathBuf::from(r.conv.st().job.as_ref().unwrap().holding.as_ref().unwrap().folder.clone())
}

#[test]
fn critical_1_an_unmounted_source_that_changed_never_leads_to_the_commands() {
    let r = Rig::new();
    to_verified(&r);
    // The owner unmounts, boots Windows, saves a file, comes back.
    r.fs.lines.lock().unwrap().retain(|l| l.point != r.src.path());
    r.edit_source(|b| b.mount_points.clear());
    write(&r.src.path().join("saved-in-windows.docx"), "new work");
    assert!(!acts(&r).contains(&"show_reformat"), "{:?}", acts(&r));
    assert!(r.act("show_reformat").is_err());
    assert_eq!(r.state(), "verified");
    // Mounted again with a file added: the final check sees it and sends the job back to be checked.
    r.edit_source(|b| b.mount_points = vec![r.src.path().to_string_lossy().into_owned()]);
    r.fs.add_mount(r.src.path(), "ntfs", "/dev/sdb2", false);
    let e = r.act("show_reformat").unwrap_err();
    assert!(e.contains("changed since the check") && e.contains("1 new"), "{e}");
    assert_eq!(r.state(), "copied");
    assert_eq!(acts(&r).iter().filter(|a| **a != "abandon").copied().collect::<Vec<_>>(), ["verify"]);
}

#[test]
fn critical_1_a_same_size_edit_on_the_source_is_caught_by_the_fingerprint() {
    let r = Rig::new();
    to_verified(&r);
    let f = r.src.path().join("Games/Saves/one.sav");
    let mut d = std::fs::read(&f).unwrap();
    d[10] ^= 1;
    std::fs::write(&f, d).unwrap();
    let f2 = std::fs::File::options().write(true).open(&f).unwrap();
    f2.set_modified(std::time::SystemTime::now() + Duration::from_secs(5)).unwrap();
    let e = r.act("show_reformat").unwrap_err();
    assert!(e.contains("1 changed"), "{e}");
    assert_eq!(r.state(), "copied");
}

#[test]
fn critical_2_the_commands_are_only_in_the_view_while_a_final_check_is_fresh() {
    let r = Rig::new();
    to_verified(&r);
    r.act("show_reformat").unwrap();
    assert_eq!(r.state(), "awaiting_reformat");
    let v = r.conv.view(&r.cx);
    assert!(v.reformat.as_ref().unwrap().plan.is_some());
    // Sixty seconds later (or a restart): hidden, with one button to check again.
    r.conv.expire_final_check();
    let v = r.conv.view(&r.cx);
    let rf = v.reformat.unwrap();
    assert!(rf.plan.is_none() && rf.problem.as_deref().unwrap().contains("Check once more"), "{:?}", rf.problem);
    assert!(!rf.summary.iter().any(|l| l.contains("verified copy")), "{:?}", rf.summary);
    assert!(acts(&r).contains(&"show_reformat"));
    let again = r.restarted();
    assert!(again.view(&r.cx).reformat.unwrap().plan.is_none(), "after a restart the commands are never shown without the check");
    // The holding folder is gone: the check refuses and goes back.
    std::fs::rename(holding_dir(&r).join(FILES_DIR), holding_dir(&r).join("moved-away")).unwrap();
    assert!(r.act("show_reformat").is_err());
    assert_eq!(r.state(), "copied");
}

#[test]
fn critical_2_a_holding_copy_edited_in_place_with_the_same_size_stops_the_commands() {
    let r = Rig::new();
    to_verified(&r);
    let f = holding_dir(&r).join(FILES_DIR).join("readme.txt");
    std::fs::write(&f, "HELLO").unwrap();
    let e = r.act("show_reformat").unwrap_err();
    assert!(e.contains("not what was checked") || e.contains("changed"), "{e}");
    assert_eq!(r.state(), "copied");
}

#[test]
fn important_1_a_hand_edited_job_file_does_not_make_a_copy_verified() {
    let r = Rig::new();
    to_verified(&r);
    {
        let mut st = r.conv.st();
        let v = st.job.as_mut().unwrap().holding.as_mut().unwrap().verified.as_mut().unwrap();
        v.hold_meta = "0".repeat(64);
        let mut j = st.job.take().unwrap();
        j.state = State::Verified;
        st.job = Some(j);
    }
    assert!(r.act("show_reformat").is_err());
}

#[test]
fn important_3_continue_after_a_partial_copy_on_a_tight_place_counts_only_what_is_missing() {
    let r = Rig::new();
    make_tree(r.src.path());
    r.conv.choose(&r.id(), &r.cx).unwrap();
    r.act("mount").unwrap();
    r.act("measure").unwrap();
    r.settle();
    r.act_arg("pick_dest", &first_place(&r)).unwrap();
    let folder = holding_dir(&r);
    let files = folder.join(FILES_DIR);
    // Everything but the big file is already in the holding copy.
    for rel in ["readme.txt", "Games/Saves/one.sav", "Docs/a/b/c/deep.txt", "Docs/\u{e9}t\u{e9} 2020.txt"] {
        let dst = files.join(rel);
        std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
        std::fs::copy(r.src.path().join(rel), &dst).unwrap();
        std::fs::File::options().write(true).open(&dst).unwrap().set_modified(std::fs::metadata(r.src.path().join(rel)).unwrap().modified().unwrap()).unwrap();
    }
    {
        let mut st = r.conv.st();
        st.job.as_mut().unwrap().state = State::Copying;
    }
    r.fs.set_free(|_| Some(2_501_000));
    let t = r.act("resume");
    assert!(t.is_ok(), "{t:?}");
    r.settle();
    assert_eq!(r.state(), "verified");
}

#[test]
fn important_4_after_the_reformat_cancel_is_a_pause_and_stopping_needs_its_own_words() {
    for s in [State::Reformatted, State::CopyingBack, State::VerifyingBack, State::VerifyBackFailed] {
        let mut j = Job::new("j".into(), Identity { uuid: "U".into(), size_bytes: 1, drive_key: "k".into(), part_number: 1, part_offset: 1, fs_type: "ntfs".into(), ..Identity::default() }, "G".into(), "D".into(), 1);
        j.state = s;
        let conn = Connection::Connected { mounted: true, read_only: false };
        let idle: Vec<&str> = offered(&j, &conn, Run::Idle).iter().map(|a| a.name()).collect();
        assert!(!idle.contains(&"abandon"), "{s:?}: {idle:?}");
        assert!(idle.contains(&"stop_helper"), "{s:?}: {idle:?}");
        assert_ne!(next(s, Event::Cancel), Some(State::Cancelled), "{s:?}");
        assert_ne!(next(s, Event::Abandon), None, "{s:?}: stopping stays possible through the explicit step");
    }
}

#[test]
fn important_6_pause_and_continue_never_invent_a_worker() {
    let r = Rig::new();
    to_verified(&r);
    // The worker finished between the offered-check and the set.
    assert_eq!(r.conv.st().run, Run::Idle);
    assert!(r.conv.set_pause(true).is_err());
    assert_eq!(r.conv.st().run, Run::Idle);
    assert!(r.conv.set_pause(false).is_err());
    assert_eq!(r.conv.st().run, Run::Idle);
}

fn fault_on(r: &Rig, dir_name: &'static str, f: Fault) {
    *r.fs.list_fault.lock().unwrap() = Some(Box::new(move |d: &Path| (d.file_name().is_some_and(|n| n == dir_name)).then_some(f)));
}

#[test]
fn critical_3_a_listing_that_breaks_off_mid_folder_is_never_verified_and_cannot_be_ticked_away() {
    let r = Rig::new();
    to_verified(&r);
    // The drive starts failing in the middle of the folder "Docs" during the next check.
    fault_on(&r, "Docs", Fault::After(1));
    r.act("verify").unwrap();
    r.settle();
    assert_eq!(r.state(), "verify_failed");
    let job = r.conv.st().job.clone().unwrap();
    let rep = job.verify.unwrap();
    assert_eq!(rep.skipped.incomplete.count, 1, "{:?}", rep.skipped.incomplete);
    assert!(!rep.clean());
    let v = r.conv.view(&r.cx);
    let blocking: Vec<_> = v.measure.iter().flat_map(|m| m.skipped.iter()).filter(|s| s.blocking).collect();
    assert_eq!(blocking.len(), 1);
    assert!(blocking[0].sample[0].contains("could not read all of the folder Docs") && blocking[0].sample[0].contains("disk check"), "{:?}", blocking[0].sample);
    assert!(blocking[0].ticket.is_empty() && !blocking[0].needs_tick);
    // No tick can clear it, and the commands stay away.
    assert!(r.act_arg("accept", "incomplete:1").is_err());
    assert!(r.act("show_reformat").is_err());
    assert!(!acts(&r).contains(&"show_reformat"));
}

#[test]
fn critical_3_measure_and_copy_notice_an_unreadable_folder_too() {
    let tmp = tmp_disk();
    make_tree(tmp.path());
    let fs = FakeFs::new();
    *fs.list_fault.lock().unwrap() = Some(Box::new(|d: &Path| d.ends_with("Docs").then_some(Fault::Open)));
    let m = crate::convert::engine::measure(&*fs, tmp.path(), &Default::default(), &Default::default()).unwrap();
    assert_eq!(m.skipped.incomplete.count, 1);
    *fs.list_fault.lock().unwrap() = Some(Box::new(|d: &Path| d.ends_with("Docs").then_some(Fault::After(1))));
    let m = crate::convert::engine::measure(&*fs, tmp.path(), &Default::default(), &Default::default()).unwrap();
    assert_eq!(m.skipped.incomplete.count, 1, "an error in the middle of the listing counts, not only a failed open");
}

#[test]
fn minor_the_walk_never_crosses_into_another_file_system_and_says_so() {
    let tmp = tmp_disk();
    make_tree(tmp.path());
    let fs = FakeFs::new();
    let top = tmp.path().to_path_buf();
    *fs.list_fault.lock().unwrap() = Some(Box::new(move |d: &Path| (d == top).then_some(Fault::Foreign("Games"))));
    let m = crate::convert::engine::measure(&*fs, tmp.path(), &Default::default(), &Default::default()).unwrap();
    assert_eq!(m.skipped.incomplete.count, 1, "{:?}", m.skipped);
    assert!(m.skipped.incomplete.sample[0].contains("Games"));
    assert!(m.files < 5);
}

#[test]
fn important_5_a_failed_sync_blocks_the_copy_and_the_final_check() {
    let r = Rig::new();
    make_tree(r.src.path());
    r.conv.choose(&r.id(), &r.cx).unwrap();
    r.act("mount").unwrap();
    r.settle();
    r.act("measure").unwrap();
    r.settle();
    r.act_arg("pick_dest", &first_place(&r)).unwrap();
    r.fs.sync_fails.store(true, Ordering::SeqCst);
    r.act("copy").unwrap();
    r.settle();
    assert_ne!(r.state(), "verified");
    assert!(r.conv.view(&r.cx).error.unwrap().contains("could not confirm"), "{:?}", r.conv.view(&r.cx).error);
    r.fs.sync_fails.store(false, Ordering::SeqCst);
    r.act("resume").unwrap();
    r.settle();
    assert_eq!(r.state(), "verified");
    // And the final check: a failing sync is reported and blocks, with nothing changed in the job.
    r.fs.sync_fails.store(true, Ordering::SeqCst);
    let e = r.act("show_reformat").unwrap_err();
    assert!(e.contains("could not confirm"), "{e}");
    assert_eq!(r.state(), "verified");
}

#[test]
fn minor_the_holding_folder_and_its_files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let r = Rig::new();
    to_verified(&r);
    let h = holding_dir(&r);
    assert_eq!(std::fs::metadata(&h).unwrap().permissions().mode() & 0o777, 0o700);
    let f = h.join(FILES_DIR).join("readme.txt");
    assert_eq!(std::fs::metadata(f).unwrap().permissions().mode() & 0o077, 0, "no group or other access");
}

#[test]
fn minor_a_tick_is_bound_to_the_exact_list_not_its_length() {
    let mut a = SkipList::default();
    let mut b = SkipList::default();
    a.add("one.dat");
    a.add("two.dat");
    b.add("one.dat");
    b.add("other.dat");
    assert_eq!(a.count, b.count);
    assert_ne!(a.ticket(), b.ticket());
    let mut sk = Skipped { unreadable: a.clone(), ..Skipped::default() };
    let mut acc = Accepted::default();
    acc.set(Cat::Unreadable, Some(a.ticket()));
    assert!(acc.missing(&sk).is_empty());
    sk.unreadable = b;
    assert_eq!(acc.missing(&sk), vec![Cat::Unreadable], "same count, different files: the tick no longer holds");
}

#[test]
fn minor_lost_and_found_on_the_target_is_ignored_only_when_the_holding_copy_has_no_such_entry() {
    let src = tmp_disk();
    let dst = tmp_disk();
    write(&src.path().join("a.txt"), "a");
    write(&dst.path().join("lost+found/x"), "system");
    write(&dst.path().join("a.txt"), "a");
    let t = std::fs::metadata(src.path().join("a.txt")).unwrap().modified().unwrap();
    std::fs::File::options().write(true).open(dst.path().join("a.txt")).unwrap().set_modified(t).unwrap();
    let (ctl, prog) = (Default::default(), Default::default());
    let ig = crate::convert::engine::ignored_top("job1");
    let igr: Vec<&str> = ig.iter().map(String::as_str).collect();
    let env = crate::convert::engine::VerifyEnv { fs: &crate::convert::fsview::RealFs, ctl: &ctl, prog: &prog, ignore_top: &igr, now_s: 1 };
    let crate::convert::engine::VerifyEnd::Done(r) = crate::convert::engine::verify_tree(src.path(), dst.path(), &env) else { panic!() };
    assert!(r.clean(), "{:?}", r.diffs);
    // The holding copy has its own lost+found: it is compared, so the target's extra file shows.
    write(&src.path().join("lost+found/keep.txt"), "mine");
    let crate::convert::engine::VerifyEnd::Done(r) = crate::convert::engine::verify_tree(src.path(), dst.path(), &env) else { panic!() };
    assert!(!r.clean(), "a name on the list is not ignored when the holding copy has it");
    assert_eq!(ig, ["lost+found", ".lunaris-partial-job1"]);
}

#[test]
fn r2_important_3_a_drive_with_a_reserved_top_level_name_is_refused_at_measure() {
    for name in ["lost+found", ".lunaris-partial", ".lunaris-partial-abc"] {
        let r = Rig::new();
        make_tree(r.src.path());
        write(&r.src.path().join(name).join("x.txt"), "mine");
        r.conv.choose(&r.id(), &r.cx).unwrap();
        r.act("mount").unwrap();
        r.settle();
        r.act("measure").unwrap();
        r.settle();
        let v = r.conv.view(&r.cx);
        assert_eq!(v.state, "source_mounted", "{name}");
        assert!(v.error.as_deref().unwrap().contains(name) && v.error.unwrap().contains("Rename it"), "{name}");
    }
}

#[test]
fn r2_important_3_the_work_folder_name_has_the_job_id_and_only_recorded_part_files_are_removed() {
    let tmp = tmp_disk();
    let work = tmp.path().join(crate::convert::engine::work_name("abc123"));
    write(&work.join("7.part"), "ours");
    write(&work.join("notes.txt"), "not ours");
    crate::convert::engine::clear_work_dir(&work);
    assert!(!work.join("7.part").exists());
    assert!(work.join("notes.txt").exists(), "only <number>.part files are ever removed");
    assert!(work.ends_with(".lunaris-partial-abc123"));
}

#[test]
fn minor_the_copy_back_never_replaces_a_file_that_is_already_there() {
    let src = tmp_disk();
    let dst = tmp_disk();
    write(&src.path().join("a.txt"), "from the copy");
    write(&dst.path().join("a.txt"), "the owner's own file");
    let temp = dst.path().join(".lunaris-partial");
    let fs = FakeFs::new();
    let (ctl, prog, force) = (Default::default(), Default::default(), HashSet::new());
    let env = crate::convert::engine::CopyEnv { fs: &*fs, ctl: &ctl, prog: &prog, force: &force, force_all: false, temp: &temp, recheck_bytes: 0, reserve: 0, file_mode: 0o644, keep_existing: true };
    let end = crate::convert::engine::copy_tree(src.path(), dst.path(), &env);
    assert!(matches!(end, crate::convert::engine::CopyEnd::Stopped(_)), "{end:?}");
    assert_eq!(std::fs::read_to_string(dst.path().join("a.txt")).unwrap(), "the owner's own file");
}

#[test]
fn important_4_cancel_during_the_copy_back_pauses_it_and_stopping_has_its_own_words() {
    let r = Rig::new();
    to_verified(&r);
    r.act("show_reformat").unwrap();
    {
        let mut st = r.conv.st();
        let j = st.job.as_mut().unwrap();
        j.state = State::CopyingBack;
        j.new_fs = Some(NewFs { uuid: "N".into(), fs_type: "btrfs".into() });
    }
    // A worker that is cancelled while copying back leaves the job where it is.
    r.conv.st().gen += 1;
    let g = r.conv.st().gen;
    r.conv.cancelled(g);
    assert_eq!(r.state(), "copying_back");
    assert!(r.conv.st().job.as_ref().unwrap().note.contains("Paused"));
    // The one way out names the consequence and leaves everything in place.
    let o = acts(&r);
    assert!(o.contains(&"stop_helper") && !o.contains(&"abandon"), "{o:?}");
    let t = r.act("stop_helper").unwrap();
    assert!(t.contains("only complete copy") && t.contains("Lunaris holding"), "{t}");
    assert_eq!(r.state(), "abandoned");
    assert!(holding_dir(&r).join(FILES_DIR).join("readme.txt").exists(), "nothing was deleted");
}

#[test]
fn minor_the_not_yet_text_warns_about_commands_that_already_ran() {
    let r = Rig::new();
    to_verified(&r);
    r.act("show_reformat").unwrap();
    let e = r.act("check_reformat").unwrap_err();
    assert!(e.contains("Nothing has changed yet") && e.contains("If you already ran the commands, stop and check which drive they ran on."), "{e}");
}

// ---- round 2 ----

fn measure_with_fault(f: Fault) -> crate::convert::model::Measure {
    let tmp = tmp_disk();
    make_tree(tmp.path());
    let fs = FakeFs::new();
    let top = tmp.path().to_path_buf();
    *fs.list_fault.lock().unwrap() = Some(Box::new(move |d: &Path| (d == top).then_some(f)));
    crate::convert::engine::measure(&*fs, tmp.path(), &Default::default(), &Default::default()).unwrap()
}

#[test]
fn r2_critical_1_an_entry_that_cannot_be_statted_blocks_unless_known_to_be_a_regular_file() {
    // A folder entry (or any entry of unknown type) that fails stat: incomplete, blocking, never tickable.
    for name in ["Games", "readme.txt"] {
        let m = measure_with_fault(Fault::BadStat(Box::leak(name.to_string().into_boxed_str())));
        assert_eq!(m.skipped.incomplete.count, 1, "{name}: {:?}", m.skipped);
        assert_eq!(m.skipped.unreadable.count, 0, "{name}: it must not be a tickable unreadable item");
    }
    // The listing itself says it is a regular file: the known unreadable file, with the count-exact tick.
    let m = measure_with_fault(Fault::BadStatFile("readme.txt"));
    assert_eq!((m.skipped.unreadable.count, m.skipped.incomplete.count), (1, 0));
}

#[test]
fn r2_minor_7_links_and_special_files_are_part_of_the_fingerprint() {
    let tmp = tmp_disk();
    write(&tmp.path().join("a.txt"), "a");
    let fs = FakeFs::new();
    let before = crate::convert::engine::manifest(&*fs, tmp.path(), &[]).fingerprint();
    std::os::unix::fs::symlink("a.txt", tmp.path().join("l")).unwrap();
    let with = crate::convert::engine::manifest(&*fs, tmp.path(), &[]).fingerprint();
    assert_ne!(before, with, "a new link changes it");
    std::fs::remove_file(tmp.path().join("l")).unwrap();
    std::os::unix::fs::symlink("elsewhere", tmp.path().join("l")).unwrap();
    assert_ne!(with, crate::convert::engine::manifest(&*fs, tmp.path(), &[]).fingerprint(), "a different target changes it");
}

fn no_present_claim(text: &str, at: &str) {
    for bad in ["holds a verified copy", "Two verified", "A verified copy", "is verified", "still verified", "The copy is verified"] {
        assert!(!text.contains(bad), "{at}: {bad:?} in {text}");
    }
}

#[test]
fn r2_important_1_a_view_built_from_a_state_file_never_claims_a_verified_copy() {
    let r = Rig::new();
    to_verified(&r);
    let json = |c: &Arc<Convert>| serde_json::to_string(&c.view(&r.cx)).unwrap();
    no_present_claim(&json(&r.restarted()), "verified");
    assert!(json(&r.restarted()).contains("was checked on"));
    r.act("show_reformat").unwrap();
    // While the final check is fresh the summary may say it; after a restart it must not.
    assert!(json(&r.conv).contains("holds a verified copy"));
    no_present_claim(&json(&r.restarted()), "awaiting_reformat after restart");
    r.conv.expire_final_check();
    no_present_claim(&json(&r.conv), "awaiting_reformat expired");
    r.act("abandon").unwrap();
    no_present_claim(&json(&r.restarted()), "abandoned");
}

#[test]
fn r2_important_2_stopping_after_the_commands_ran_never_says_the_drive_is_untouched() {
    // The owner ran mkfs, then pressed "Stop here" instead of "I've done it".
    let r = Rig::new();
    to_verified(&r);
    r.act("show_reformat").unwrap();
    r.fs.lines.lock().unwrap().retain(|l| l.point != r.src.path());
    r.edit_source(|b| {
        b.mount_points.clear();
        b.fs_type = "btrfs".into();
        b.uuid = "11111111-2222-3333-4444-555555555555".into();
    });
    r.act("abandon").unwrap();
    let v = r.conv.view(&r.cx);
    let all = serde_json::to_string(&v).unwrap();
    assert!(!all.contains("untouched") && !all.contains("still holds all") && !all.contains("old format"), "{all}");
    assert!(all.contains("If you ran the commands, the holding copy at ~/") && all.contains("only copy"), "{all}");
    assert!(r.conv.st().job.as_ref().unwrap().erase_unsure);
    // "Close this" keeps the note of where the holding copy is, on the starting page.
    let folder = holding_dir(&r);
    r.act("forget").unwrap();
    let c = r.conv.candidates();
    assert_eq!(c.past.len(), 1, "{:?}", c.past);
    assert!(c.past[0].exists && c.past[0].note.contains("may be the only copy") && c.past[0].label == "Games", "{:?}", c.past[0]);
    assert!(folder.exists());
    // A drive that is still as it was allows the calm wording.
    let r2 = Rig::new();
    to_verified(&r2);
    r2.act("show_reformat").unwrap();
    r2.act("abandon").unwrap();
    assert!(!r2.conv.st().job.as_ref().unwrap().erase_unsure);
    assert!(serde_json::to_string(&r2.conv.view(&r2.cx)).unwrap().contains("still has its old format"));
}

fn to_reformatted(r: &Rig) {
    to_verified(r);
    r.act("show_reformat").unwrap();
    r.fs.lines.lock().unwrap().retain(|l| l.point != r.src.path());
    r.edit_source(|b| {
        b.mount_points.clear();
        b.fs_type = "btrfs".into();
        b.uuid = "11111111-2222-3333-4444-555555555555".into();
    });
    r.act("check_reformat").unwrap();
    r.bus.mount_dirs.lock().unwrap().insert(format!("{BLOCKS}sdb2"), r.newfs.path().to_path_buf());
    r.fs.add_mount(r.newfs.path(), "btrfs", "/dev/sdb2", false);
    r.act("back_mount").unwrap();
}

#[test]
fn r2_important_4_the_do_not_save_sentence_runs_from_the_check_to_the_erase_step() {
    let r = Rig::new();
    to_verified(&r);
    let sentence = "From now on, do not save anything to this drive, and close programs that use it.";
    let text = |r: &Rig| r.conv.view(&r.cx).paragraphs.join(" ");
    assert!(text(&r).contains(sentence), "verified");
    r.act("show_reformat").unwrap();
    assert!(text(&r).contains(sentence), "awaiting_reformat");
    {
        let mut st = r.conv.st();
        st.job.as_mut().unwrap().state = State::Verifying;
    }
    assert!(text(&r).contains(sentence), "verifying");
    r.conv.st().job.as_mut().unwrap().state = State::Measured;
    assert!(!text(&r).contains(sentence), "not before the check starts");
}

#[test]
fn r2_minor_1_the_pass_is_dropped_when_the_wall_clock_jumped_or_the_partition_changed() {
    let r = Rig::new();
    to_verified(&r);
    r.act("show_reformat").unwrap();
    let id = r.conv.st().job.as_ref().unwrap().id.clone();
    assert!(r.conv.final_valid(&id));
    // The computer slept (monotonic clock stopped) or the clock moved: the wall clock disagrees.
    let at = r.conv.st().final_ok.clone().unwrap();
    r.conv.st().final_ok = Some((at.0, at.1 - 3600, at.2.clone()));
    assert!(!r.conv.final_valid(&id), "an hour of wall time passed");
    r.conv.st().final_ok = Some((at.0, at.1 + 3600, at.2.clone()));
    assert!(!r.conv.final_valid(&id), "the clock jumped back");
    // The fresh look no longer finds the same partition: the pass goes at the next view.
    r.conv.st().final_ok = Some((at.0, at.1, at.2));
    assert!(r.conv.final_valid(&id));
    r.edit_source(|b| b.size_bytes += 1);
    r.conv.view(&r.cx);
    assert!(!r.conv.final_valid(&id));
}

#[test]
fn r2_minor_2_commands_need_the_recorded_id_and_a_by_uuid_link_that_points_at_the_device() {
    let r = Rig::new();
    to_verified(&r);
    *r.fs.link_to.lock().unwrap() = Some(PathBuf::from("/dev/sdc9"));
    let e = r.act("show_reformat").unwrap_err();
    assert!(e.contains("id link"), "{e}");
    assert_eq!(r.state(), "verified");
    *r.fs.link_to.lock().unwrap() = None;
    r.act("show_reformat").unwrap();
    assert!(r.conv.view(&r.cx).reformat.unwrap().plan.is_some());
    // A different id on the partition: no commands (a mkfs may have just happened).
    r.edit_source(|b| b.uuid = "AAAA1111BBBB9999".into());
    let rf = r.conv.view(&r.cx).reformat.unwrap();
    assert!(rf.plan.is_none(), "{rf:?}");
    // And with the link broken the view hides the plan again.
    r.edit_source(|b| b.uuid = "AAAA1111BBBB2222".into());
    r.act("show_reformat").unwrap();
    *r.fs.link_to.lock().unwrap() = Some(PathBuf::from("/dev/sdc9"));
    assert!(r.conv.view(&r.cx).reformat.unwrap().plan.is_none());
}

#[test]
fn r2_minor_3_the_copy_back_check_notices_a_holding_copy_that_changed_during_the_copy() {
    let r = Rig::new();
    to_reformatted(&r);
    r.fs.set_free(|_| {
        std::thread::sleep(Duration::from_millis(80));
        Some(10 << 40)
    });
    r.act("back_start").unwrap();
    // While the files go back, someone edits the holding copy.
    let f = holding_dir(&r).join(FILES_DIR).join("readme.txt");
    std::fs::write(&f, "CHANGED!!").unwrap();
    r.settle();
    assert_eq!(r.state(), "verify_back_failed");
    let rep = r.conv.st().job.as_ref().unwrap().back_report.clone().unwrap();
    assert!(rep.diffs.iter().any(|d| d.kind == DiffKind::Moving), "{:?}", rep.diffs);
}

#[test]
fn r2_minor_4_copying_back_again_never_replaces_a_file_changed_on_the_new_drive() {
    let src = tmp_disk();
    let dst = tmp_disk();
    write(&src.path().join("a.txt"), "from the copy");
    write(&src.path().join("b.txt"), "from the copy too");
    write(&dst.path().join("a.txt"), "edited by the owner afterwards");
    // "Afterwards" in so many words: two files written in the same instant can carry the same date.
    std::fs::File::options().write(true).open(dst.path().join("a.txt")).unwrap().set_modified(std::time::SystemTime::now() + Duration::from_secs(2)).unwrap();
    let t = std::fs::metadata(src.path().join("b.txt")).unwrap().modified().unwrap();
    write(&dst.path().join("b.txt"), "a flipped copy");
    std::fs::File::options().write(true).open(dst.path().join("b.txt")).unwrap().set_modified(t).unwrap();
    let temp = dst.path().join(".lunaris-partial-j");
    let fs = FakeFs::new();
    let (ctl, prog) = (Default::default(), Default::default());
    let force: HashSet<String> = ["a.txt".to_string(), "b.txt".to_string()].into();
    let env = crate::convert::engine::CopyEnv { fs: &*fs, ctl: &ctl, prog: &prog, force: &force, force_all: false, temp: &temp, recheck_bytes: 0, reserve: 0, file_mode: 0o644, keep_existing: true };
    let end = crate::convert::engine::copy_tree(src.path(), dst.path(), &env);
    let crate::convert::engine::CopyEnd::Stopped(crate::convert::engine::StopWhy::WriteFailed(t)) = end else { panic!("{end:?}") };
    assert!(t.contains("changed since the copy back") && t.contains("a.txt"), "{t}");
    assert_eq!(std::fs::read_to_string(dst.path().join("a.txt")).unwrap(), "edited by the owner afterwards");
    assert_eq!(std::fs::read_to_string(dst.path().join("b.txt")).unwrap(), "from the copy too", "our own wrong copy (same date) is repaired");
}

#[test]
fn r2_minor_5_the_final_check_reports_progress_and_can_be_stopped_with_true_messages() {
    let r = Rig::new();
    to_verified(&r);
    *r.fs.list_fault.lock().unwrap() = Some(Box::new(|_: &Path| {
        std::thread::sleep(Duration::from_millis(60));
        None
    }));
    let conv = r.conv.clone();
    let cx = r.cx.clone();
    let worker = std::thread::spawn(move || conv.act("show_reformat", "", &cx, &NoDialog));
    let t = std::time::Instant::now();
    while !r.conv.final_running.load(Ordering::SeqCst) {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(150));
    let v = r.conv.view(&r.cx);
    assert_eq!(v.progress.as_ref().unwrap().phase, "rechecking");
    assert!(v.progress.unwrap().files_done > 0, "folders walked are counted");
    assert!(v.actions.iter().any(|a| a.id == "cancel"));
    assert!(r.act("pause").unwrap_err().contains("cannot be paused"));
    assert!(r.act("cancel").unwrap().contains("Stopping the final check"));
    let e = worker.join().unwrap().unwrap_err();
    assert!(e.contains("final check was stopped"), "{e}");
    assert_eq!(r.state(), "verified", "nothing changed");
    let id = r.conv.st().job.as_ref().unwrap().id.clone();
    assert!(!r.conv.final_valid(&id));
}

#[test]
fn r2_minor_6_an_unreadable_new_drive_is_reported_not_called_empty() {
    let r = Rig::new();
    to_reformatted(&r);
    let top = r.newfs.path().to_path_buf();
    *r.fs.list_fault.lock().unwrap() = Some(Box::new(move |d: &Path| (d == top).then_some(Fault::After(0))));
    let e = r.act("back_start").unwrap_err();
    assert!(e.contains("could not read everything"), "{e}");
    assert_eq!(r.state(), "reformatted");
}

// ---- the final fix wave ----

fn mkfs_ran(r: &Rig) {
    r.fs.lines.lock().unwrap().retain(|l| l.point != r.src.path());
    r.edit_source(|b| {
        b.mount_points.clear();
        b.fs_type = "btrfs".into();
        b.uuid = "11111111-2222-3333-4444-555555555555".into();
    });
}

fn past_paths(r: &Rig) -> Paths {
    Paths::under(r.state.path())
}

#[test]
fn rr2_important_1_closing_with_the_holding_folder_unreachable_still_keeps_the_note() {
    let r = Rig::new();
    to_verified(&r);
    r.act("abandon").unwrap();
    // The holding copy's drive is unplugged: the folder cannot be seen when the job is closed.
    let folder = holding_dir(&r);
    let away = r.place.path().join("moved-away");
    std::fs::rename(&folder, &away).unwrap();
    r.act("forget").unwrap();
    let c = r.conv.candidates();
    assert_eq!(c.past.len(), 1, "{:?}", c.past);
    assert!(!c.past[0].exists && c.past[0].note.contains("not reachable when this was closed"), "{:?}", c.past[0]);
    assert!(c.past[0].folder.ends_with(folder.file_name().unwrap().to_str().unwrap()), "{:?}", c.past[0]);
}

#[test]
fn rr2_important_1_if_the_note_cannot_be_saved_nothing_is_closed() {
    let r = Rig::new();
    to_verified(&r);
    r.act("abandon").unwrap();
    // A folder where the temporary file must go makes the save fail.
    std::fs::create_dir_all(past_paths(&r).state_dir.join("convert-past.json.tmp")).unwrap();
    let e = r.act("forget").unwrap_err();
    assert!(e.contains("could not save the note") && e.contains("did not close"), "{e}");
    assert!(r.conv.st().job.is_some());
    assert!(store::path(&past_paths(&r)).exists(), "the job file stays");
    assert_eq!(r.state(), "abandoned");
    // Once it works again, closing succeeds and keeps the note.
    std::fs::remove_dir(past_paths(&r).state_dir.join("convert-past.json.tmp")).unwrap();
    r.act("forget").unwrap();
    assert_eq!(r.conv.candidates().past.len(), 1);
}

#[test]
fn rr2_important_1_a_damaged_past_list_is_set_aside_and_never_overwritten() {
    let r = Rig::new();
    let paths = past_paths(&r);
    std::fs::create_dir_all(&paths.state_dir).unwrap();
    std::fs::write(paths.state_dir.join(store::PAST_FILE), "{ this is not a list").unwrap();
    let c = r.conv.candidates();
    assert!(c.past.is_empty());
    assert!(c.past_notice.contains("set aside") && c.past_notice.contains(".damaged-"), "{}", c.past_notice);
    let aside: Vec<_> = std::fs::read_dir(&paths.state_dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.contains(".damaged-")).collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(std::fs::read_to_string(paths.state_dir.join(&aside[0])).unwrap(), "{ this is not a list");
    // A later save does not touch the set-aside file.
    to_verified(&r);
    r.act("abandon").unwrap();
    r.act("forget").unwrap();
    assert_eq!(std::fs::read_to_string(paths.state_dir.join(&aside[0])).unwrap(), "{ this is not a list");
    assert_eq!(r.conv.candidates().past.len(), 1);
}

#[test]
fn rr2_important_1_the_cap_never_drops_a_note_that_says_it_may_be_the_only_copy() {
    let state = tmp_disk();
    let paths = Paths::under(state.path());
    let mk = |i: usize, erased: bool| {
        let mut j = Job::new(format!("j{i}"), Identity { uuid: "u".into(), size_bytes: 1, drive_key: "k".into(), part_number: 1, part_offset: 0, fs_type: "ntfs".into(), ..Identity::default() }, format!("Drive {i}"), "Model".into(), 1);
        j.holding = Some(Holding { folder: format!("/nowhere/h{i}"), on_mount: "/nowhere".into(), verified: None });
        j.erase_unsure = erased;
        j
    };
    for i in 0..3 {
        store::remember_past(&paths, &mk(i, true), 100 + i as i64).unwrap();
    }
    for i in 3..40 {
        store::remember_past(&paths, &mk(i, false), 100 + i as i64).unwrap();
    }
    let list = store::load_past(&paths);
    assert_eq!(list.len(), 20);
    for i in 0..3 {
        assert!(list.iter().any(|p| p.folder == format!("/nowhere/h{i}") && p.erase_possible), "erased note {i} was dropped");
    }
    // All erased: nothing is dropped, even over the cap.
    let state2 = tmp_disk();
    let paths2 = Paths::under(state2.path());
    for i in 0..25 {
        store::remember_past(&paths2, &mk(i, true), 100 + i as i64).unwrap();
    }
    assert_eq!(store::load_past(&paths2).len(), 25);
    // Re-closing the same folder as a plain note does not forget that it was erased.
    store::remember_past(&paths2, &mk(0, false), 999).unwrap();
    assert!(store::load_past(&paths2).iter().find(|p| p.folder == "/nowhere/h0").unwrap().erase_possible);
}

#[test]
fn rr2_important_2_after_the_commands_were_shown_every_stop_path_looks_at_the_drive_first() {
    // The final check later fails (a file was added), the job goes back to "copied", but the owner still has the
    // commands in a terminal and runs them. Stopping from there must not say "untouched".
    let r = Rig::new();
    to_verified(&r);
    r.act("show_reformat").unwrap();
    write(&r.src.path().join("late.txt"), "added after the commands were shown");
    let e = r.act("show_reformat").unwrap_err();
    assert!(e.contains("Do not run commands you copied earlier"), "{e}");
    assert_eq!(r.state(), "copied");
    mkfs_ran(&r);
    r.act("abandon").unwrap();
    let all = serde_json::to_string(&r.conv.view(&r.cx)).unwrap();
    assert!(r.conv.st().job.as_ref().unwrap().erase_unsure);
    assert!(!all.contains("untouched") && all.contains("If you ran the commands, the holding copy at ~/") && all.contains("only copy"), "{all}");
    r.act("forget").unwrap();
    assert!(r.conv.candidates().past[0].note.contains("may be the only copy"));
}

#[test]
fn rr2_important_2_a_stop_that_finds_the_old_filesystem_still_there_keeps_the_calm_words() {
    let r = Rig::new();
    to_verified(&r);
    r.act("show_reformat").unwrap();
    write(&r.src.path().join("late.txt"), "x");
    r.act("show_reformat").unwrap_err();
    r.act("abandon").unwrap();
    assert!(!r.conv.st().job.as_ref().unwrap().erase_unsure);
    // And a job whose commands were never shown never carries the warning.
    let r2 = Rig::new();
    to_verified(&r2);
    write(&r2.src.path().join("late.txt"), "x");
    let e = r2.act("show_reformat").unwrap_err();
    assert!(!e.contains("copied earlier"), "{e}");
}

#[test]
fn rr2_important_2_cancelling_a_worker_after_the_commands_were_shown_looks_at_the_drive_too() {
    let r = Rig::new();
    to_verified(&r);
    r.act("show_reformat").unwrap();
    write(&r.src.path().join("late.txt"), "x");
    r.act("show_reformat").unwrap_err();
    mkfs_ran(&r);
    let gen = {
        let mut st = r.conv.st();
        st.job.as_mut().unwrap().state = State::Verifying;
        st.gen
    };
    r.conv.cancelled(gen);
    let j = r.conv.st().job.clone().unwrap();
    assert_eq!(j.state, State::Cancelled);
    assert!(j.erase_unsure);
    assert!(serde_json::to_string(&r.conv.view(&r.cx)).unwrap().contains("If you ran the commands"));
}

#[test]
fn rr2_minor_4_a_stop_after_the_last_step_of_the_final_check_throws_the_pass_away() {
    let r = Rig::new();
    to_verified(&r);
    let conv = r.conv.clone();
    *r.fs.on_sync.lock().unwrap() = Some(Box::new(move || {
        conv.final_cancel.store(true, Ordering::SeqCst);
    }));
    let e = r.act("show_reformat").unwrap_err();
    assert!(e.contains("final check was stopped") && e.contains("commands stay hidden"), "{e}");
    assert_eq!(r.state(), "verified");
    let id = r.conv.st().job.as_ref().unwrap().id.clone();
    assert!(!r.conv.final_valid(&id));
    assert!(r.conv.view(&r.cx).reformat.is_none());
}

#[test]
fn rr2_minor_5_a_panic_inside_the_final_check_does_not_leave_the_helper_stuck() {
    let r = Rig::new();
    to_verified(&r);
    *r.fs.list_fault.lock().unwrap() = Some(Box::new(|_: &Path| panic!("a bug in the check")));
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| r.act("show_reformat")));
    assert!(out.is_err());
    assert!(!r.conv.final_running.load(Ordering::SeqCst), "the flag is cleared when the check dies");
    *r.fs.list_fault.lock().unwrap_or_else(|e| e.into_inner()) = None;
    r.fs.list_fault.clear_poison();
    r.act("show_reformat").unwrap();
}

#[test]
fn rr2_minor_6_a_known_unreadable_file_is_part_of_the_fingerprint_by_name() {
    let r = Rig::new();
    make_tree(r.src.path());
    let clean = engine::manifest(&*r.fs, r.src.path(), &[]).fingerprint();
    let with = |name: &'static str| {
        let top = r.src.path().join("Games/Saves");
        *r.fs.list_fault.lock().unwrap() = Some(Box::new(move |d: &Path| (d == top).then_some(Fault::BadStatFile(name))));
        engine::manifest(&*r.fs, r.src.path(), &[]).fingerprint()
    };
    let one = with("one.sav");
    assert_ne!(one, clean, "a file that cannot be read is not invisible");
    write(&r.src.path().join("Games/Saves/two.sav"), "t");
    let two = with("two.sav");
    assert_ne!(two, one);
    assert_eq!(with("two.sav"), two, "stable");
}

#[test]
fn rr2_the_awaiting_sentence_is_conditional() {
    let r = Rig::new();
    to_verified(&r);
    r.act("show_reformat").unwrap();
    let v = r.conv.view(&r.cx);
    assert!(serde_json::to_string(&v).unwrap().contains("Unless you have already run the commands, the drive still holds everything"));
}

#[test]
fn ready_a_running_copy_is_reported_by_busy_and_a_paused_one_is_not() {
    let r = Rig::new();
    assert!(r.conv.busy().is_none());
    to_verified(&r);
    assert!(r.conv.busy().is_none(), "idle");
    {
        let mut st = r.conv.st();
        st.run = Run::Running;
        st.work = Some(Work::Copy);
    }
    let (step, _) = r.conv.busy().unwrap();
    assert_eq!(step, crate::ready::ConvStep::Copy);
    r.conv.st().work = Some(Work::VerifyBack);
    assert_eq!(r.conv.busy().unwrap().0, crate::ready::ConvStep::Check);
    r.conv.st().work = Some(Work::Measure);
    assert!(r.conv.busy().is_none(), "measuring only reads");
    r.conv.st().work = Some(Work::Copy);
    r.conv.st().run = Run::Paused;
    assert!(r.conv.busy().is_none(), "paused");
    r.conv.st().run = Run::Idle;
    r.conv.st().work = None;
}
