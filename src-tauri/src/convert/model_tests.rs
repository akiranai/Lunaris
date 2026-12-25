use super::*;
use crate::convert::store;
use crate::paths::Paths;

fn ident() -> Identity {
    Identity { uuid: "AAAA".into(), size_bytes: 1000, drive_key: "k1".into(), part_number: 2, part_offset: 4096, fs_type: "ntfs".into(), ..Identity::default() }
}

fn job_in(state: State) -> Job {
    let mut j = Job::new("j1".into(), ident(), "Games".into(), "Test SSD".into(), 100);
    j.state = state;
    j
}

fn clean_report() -> Report {
    Report { files_compared: 3, bytes_compared: 30, source_files: 3, source_bytes: 30, at_s: 5, ..Report::default() }
}

fn verified_job() -> Job {
    let mut j = job_in(State::Verified);
    j.verify = Some(clean_report());
    j.holding = Some(Holding { folder: "/h/Lunaris holding/Games-2026-12-10".into(), on_mount: "/h".into(), verified: Some(Verified { files: 3, bytes: 30, at_s: 5, ..Verified::default() }) });
    j
}

const CONNECTED: Connection = Connection::Connected { mounted: true, read_only: false };

// ---- the table of what may follow what ----

#[test]
fn the_state_table_allows_exactly_these_steps_and_nothing_else() {
    use Event::*;
    use State::*;
    let allowed: Vec<(State, Event, State)> = vec![
        (Chosen, Event::Mounted, SourceMounted),
        (SourceMounted, Event::Measured, State::Measured),
        (State::Measured, DestinationPicked, DestinationChosen),
        (DestinationChosen, DestinationPicked, DestinationChosen),
        (DestinationChosen, CopyStarted, Copying),
        (Copying, CopyFinished, Copied),
        (Copied, VerifyStarted, Verifying),
        (Verified, VerifyStarted, Verifying),
        (VerifyFailed, VerifyStarted, Verifying),
        (Verifying, VerifyClean, Verified),
        (Verifying, VerifyDirty, VerifyFailed),
        (VerifyFailed, Recopy, Copying),
        (Verified, ReformatShown, AwaitingReformat),
        (AwaitingReformat, HoldingChanged, Copied),
        (Verified, HoldingChanged, Copied),
        (AwaitingReformat, ReformatDetected, Reformatted),
        (Reformatted, BackStarted, CopyingBack),
        (CopyingBack, BackCopied, VerifyingBack),
        (VerifyingBack, BackClean, VerifiedBack),
        (VerifyingBack, BackDirty, VerifyBackFailed),
        (VerifyBackFailed, BackRecopy, CopyingBack),
        (VerifyBackFailed, BackVerifyStarted, VerifyingBack),
        (VerifiedBack, Finished, Done),
    ];
    let mut seen = 0;
    for s in ALL_STATES {
        for e in ALL_EVENTS {
            let got = next(s, e);
            let erased = matches!(s, Reformatted | CopyingBack | VerifyingBack | VerifyBackFailed);
            let want = if matches!(e, Cancel) && erased {
                None
            } else if matches!(e, Cancel) && !s.is_terminal() {
                Some(Cancelled)
            } else if matches!(e, Abandon) && !s.is_terminal() {
                Some(Abandoned)
            } else {
                allowed.iter().find(|(a, b, _)| *a == s && *b == e).map(|(_, _, c)| *c)
            };
            assert_eq!(got, want, "{s:?} + {e:?}");
            if got.is_some() {
                seen += 1;
            }
        }
    }
    assert_eq!(seen, allowed.len() + 15 + 11, "Abandon from every resting state; Cancel except after the drive was erased");
}

#[test]
fn the_erase_step_cannot_be_reached_without_a_verified_copy() {
    // The only way into AwaitingReformat is from Verified; Verified is only reached from Verifying.
    let into: Vec<(State, Event)> = ALL_STATES.iter().flat_map(|s| ALL_EVENTS.iter().map(move |e| (*s, *e))).filter(|(s, e)| next(*s, *e) == Some(State::AwaitingReformat) && *e != Event::Abandon).collect();
    assert_eq!(into, [(State::Verified, Event::ReformatShown)]);
    let into: Vec<(State, Event)> = ALL_STATES.iter().flat_map(|s| ALL_EVENTS.iter().map(move |e| (*s, *e))).filter(|(s, e)| next(*s, *e) == Some(State::Verified)).collect();
    assert_eq!(into, [(State::Verifying, Event::VerifyClean)]);
}

#[test]
fn a_dirty_check_never_leads_anywhere_but_back_to_copying_or_checking() {
    for e in ALL_EVENTS {
        if let Some(to) = next(State::VerifyFailed, e) {
            assert!(matches!(to, State::Copying | State::Verifying | State::Cancelled | State::Abandoned), "{e:?} -> {to:?}");
        }
    }
}

#[test]
fn cancel_and_abandon_remember_where_the_job_was() {
    let mut j = job_in(State::Copying);
    assert!(j.apply(Event::Cancel, 7));
    assert_eq!((j.state, j.ended_at, j.updated_s), (State::Cancelled, Some(State::Copying), 7));
    assert!(!j.apply(Event::Abandon, 8), "a finished job cannot be changed");
    let mut k = job_in(State::AwaitingReformat);
    assert!(k.apply(Event::Abandon, 9));
    assert_eq!(k.ended_at, Some(State::AwaitingReformat));
}

#[test]
fn every_state_has_a_name_and_a_step_between_one_and_nine() {
    let mut names = HashSet::new();
    for s in ALL_STATES {
        assert!(names.insert(s.name()));
        assert!((1..=9).contains(&s.step()), "{s:?}");
    }
    // The steps never go backwards along the happy path.
    let path = [State::Chosen, State::SourceMounted, State::Measured, State::DestinationChosen, State::Copying, State::Copied, State::Verifying, State::Verified, State::AwaitingReformat, State::Reformatted, State::CopyingBack, State::VerifyingBack, State::VerifiedBack, State::Done];
    assert!(path.windows(2).all(|w| w[0].step() <= w[1].step()));
}

use std::collections::HashSet;

// ---- what is offered when ----

#[test]
fn restarting_at_every_state_offers_a_way_on_or_a_way_out() {
    // After a restart nothing runs. Every state still offers something (continue, check, or stop here), and
    // a finished job offers only "close".
    for s in ALL_STATES {
        let mut j = job_in(s);
        if s == State::Verified {
            j = verified_job();
        }
        let offered = offered(&j, &CONNECTED, Run::Idle);
        assert!(!offered.is_empty(), "{s:?}");
        if s.is_terminal() {
            assert_eq!(offered, [Act::Forget], "{s:?}");
        } else {
            let erased = matches!(s, State::Reformatted | State::CopyingBack | State::VerifyingBack | State::VerifyBackFailed);
            assert!(offered.contains(&if erased { Act::StopHelper } else { Act::Abandon }), "{s:?}: the owner can always stop here");
            assert!(!offered.contains(&Act::Cancel), "{s:?}: nothing runs, so there is nothing to cancel");
        }
    }
    for (s, want) in [
        (State::Chosen, Act::Mount),
        (State::SourceMounted, Act::Measure),
        (State::Measured, Act::PickDest),
        (State::DestinationChosen, Act::Copy),
        (State::Copying, Act::Resume),
        (State::Copied, Act::Verify),
        (State::Verifying, Act::Resume),
        (State::VerifyFailed, Act::Recopy),
        (State::AwaitingReformat, Act::CheckReformat),
        (State::Reformatted, Act::BackStart),
        (State::CopyingBack, Act::Resume),
        (State::VerifyingBack, Act::Resume),
        (State::VerifyBackFailed, Act::BackRecopy),
        (State::VerifiedBack, Act::Trash),
    ] {
        assert!(offered(&job_in(s), &CONNECTED, Run::Idle).contains(&want), "{s:?} should offer {want:?}");
    }
}

#[test]
fn when_the_drive_is_not_connected_only_what_does_not_need_it_is_offered() {
    for conn in [Connection::NotConnected, Connection::Different { why: "x".into() }, Connection::Unknown] {
        for s in ALL_STATES {
            let o = offered(&job_in(s), &conn, Run::Idle);
            for needs_drive in [Act::Mount, Act::Measure, Act::Copy, Act::Verify, Act::Recopy, Act::BackMount, Act::BackStart, Act::BackRecopy, Act::BackVerify, Act::Resume] {
                assert!(!o.contains(&needs_drive), "{s:?} with {conn:?} must not offer {needs_drive:?}");
            }
            if !s.is_terminal() {
                let erased = matches!(s, State::Reformatted | State::CopyingBack | State::VerifyingBack | State::VerifyBackFailed);
                assert!(o.contains(&if erased { Act::StopHelper } else { Act::Abandon }), "{s:?}: stopping never needs the drive");
            }
        }
    }
    // Choosing a place for the copy needs nothing from the drive.
    assert!(offered(&job_in(State::Measured), &Connection::NotConnected, Run::Idle).contains(&Act::PickDest));
    // Checking whether the drive was erased can be tried; the answer is "not connected".
    assert!(offered(&job_in(State::AwaitingReformat), &Connection::NotConnected, Run::Idle).contains(&Act::CheckReformat));
}

#[test]
fn a_drive_that_mounted_read_only_stops_the_steps_that_read_it() {
    let ro = Connection::Connected { mounted: true, read_only: true };
    for s in [State::Chosen, State::SourceMounted, State::DestinationChosen, State::Copied] {
        let o = offered(&job_in(s), &ro, Run::Idle);
        assert!(!o.contains(&Act::Copy) && !o.contains(&Act::Measure) && !o.contains(&Act::Verify) && !o.contains(&Act::Mount), "{s:?}: {o:?}");
    }
}

#[test]
fn while_a_worker_runs_only_pause_and_cancel_are_offered() {
    for s in [State::Copying, State::Verifying, State::CopyingBack, State::VerifyingBack, State::SourceMounted] {
        let o = offered(&job_in(s), &CONNECTED, Run::Running);
        assert!(o.contains(&Act::Cancel), "{s:?}");
        assert!(!o.contains(&Act::Abandon) && !o.contains(&Act::Resume), "{s:?}: {o:?}");
        assert!(!o.contains(&Act::Measure) && !o.contains(&Act::Copy), "{s:?}: no second worker");
    }
    let o = offered(&job_in(State::Copying), &CONNECTED, Run::Running);
    assert!(o.contains(&Act::Pause));
    let p = offered(&job_in(State::Copying), &Connection::NotConnected, Run::Paused);
    assert!(p.contains(&Act::Resume) && p.contains(&Act::Cancel) && !p.contains(&Act::Pause));
}

#[test]
fn the_erase_step_is_offered_only_after_a_clean_check_and_every_tick() {
    let mut j = verified_job();
    assert!(offered(&j, &CONNECTED, Run::Idle).contains(&Act::ShowReformat));
    // Without the drive open there is nothing to compare with: the commands are not offered.
    assert!(!offered(&j, &Connection::Connected { mounted: false, read_only: false }, Run::Idle).contains(&Act::ShowReformat));
    // Not checked clean: no.
    let mut dirty = verified_job();
    dirty.verify.as_mut().unwrap().diffs_total = 1;
    assert!(!offered(&dirty, &CONNECTED, Run::Idle).contains(&Act::ShowReformat));
    assert!(dirty.may_show_reformat().is_err());
    // Not verified in the holding record: no.
    let mut unv = verified_job();
    unv.holding.as_mut().unwrap().verified = None;
    assert!(unv.may_show_reformat().is_err());
    // Things that could not be copied need a tick each, at the count shown.
    j.verify.as_mut().unwrap().skipped.links.add("a/link");
    j.verify.as_mut().unwrap().skipped.unreadable.add("x.dat");
    j.verify.as_mut().unwrap().skipped.unreadable.add("y.dat");
    assert!(j.may_show_reformat().is_err());
    let o = offered(&j, &CONNECTED, Run::Idle);
    assert!(!o.contains(&Act::ShowReformat) && o.contains(&Act::Accept));
    let t = |j: &Job, c: Cat| j.verify.as_ref().unwrap().skipped.list(c).ticket();
    let links = t(&j, Cat::Links);
    j.accepted.set(Cat::Links, Some(links));
    assert!(j.may_show_reformat().is_err(), "the unreadable files still need their own tick");
    j.accepted.set(Cat::Unreadable, Some(1));
    assert!(j.may_show_reformat().is_err(), "a tick for the wrong count (one, not two) does not count");
    let unr = t(&j, Cat::Unreadable);
    j.accepted.set(Cat::Unreadable, Some(unr));
    assert!(j.may_show_reformat().is_ok());
    // The list grew after the tick: the tick no longer holds.
    j.verify.as_mut().unwrap().skipped.unreadable.add("z.dat");
    assert!(j.may_show_reformat().is_err());
    // From any other state it is refused.
    for s in ALL_STATES.into_iter().filter(|s| !matches!(s, State::Verified | State::AwaitingReformat)) {
        let mut k = verified_job();
        k.state = s;
        assert!(k.may_show_reformat().is_err(), "{s:?}");
    }
}

#[test]
fn the_accept_categories_have_names_that_round_trip() {
    for c in ALL_CATS {
        assert_eq!(Cat::from_name(c.name()), Some(c));
    }
    assert_eq!(Cat::from_name("everything"), None);
    for a in ALL_ACTS {
        assert_eq!(Act::from_name(a.name()), Some(a));
    }
    assert_eq!(Act::from_name("format"), None, "there is no step that formats");
    assert!(ALL_ACTS.iter().all(|a| !["run", "exec", "erase", "mkfs", "wipe", "delete", "remove"].iter().any(|w| a.name().contains(w))), "no step runs anything destructive");
}

#[test]
fn the_identity_after_the_reformat_carries_the_new_id_and_the_old_place() {
    let mut j = job_in(State::AwaitingReformat);
    j.new_fs = Some(NewFs { uuid: "NEW".into(), fs_type: "btrfs".into() });
    assert_eq!(j.current_identity().uuid, "AAAA", "before the reformat the old id counts");
    j.state = State::Reformatted;
    let id = j.current_identity();
    assert_eq!((id.uuid.as_str(), id.fs_type.as_str(), id.size_bytes, id.part_number, id.drive_key.as_str()), ("NEW", "btrfs", 1000, 2, "k1"));
    j.state = State::Cancelled;
    j.ended_at = Some(State::CopyingBack);
    assert_eq!(j.current_identity().uuid, "NEW");
    j.ended_at = Some(State::Copying);
    assert_eq!(j.current_identity().uuid, "AAAA");
}

// ---- the saved file ----

#[test]
fn the_job_file_is_private_survives_a_round_trip_and_leaves_no_temporary_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(dir.path());
    assert_eq!(store::load(&paths), store::Loaded::Nothing);
    let mut j = verified_job();
    j.measure = Some(Measure { files: 3, bytes: 30, steam_bytes: Some(5), ..Measure::default() });
    j.accepted.set(Cat::Links, Some(2));
    store::save(&paths, &j).unwrap();
    let mode = std::fs::metadata(store::path(&paths)).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert_eq!(store::load(&paths), store::Loaded::Job(Box::new(j.clone())));
    assert!(!store::path(&paths).with_extension("json.tmp").exists());
    // Saved again after every change: the new content replaces the old whole.
    j.apply(Event::ReformatShown, 9);
    store::save(&paths, &j).unwrap();
    let store::Loaded::Job(back) = store::load(&paths) else { panic!() };
    assert_eq!(back.state, State::AwaitingReformat);
    store::clear(&paths).unwrap();
    assert_eq!(store::load(&paths), store::Loaded::Nothing);
    store::clear(&paths).unwrap();
}

#[test]
fn a_saved_job_holds_no_serial_number_and_no_device_file() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(dir.path());
    let mut j = verified_job();
    j.source = crate::convert::ident::identity_of(&crate::convert::testsupport::ntfs_block(), "salt");
    store::save(&paths, &j).unwrap();
    let text = std::fs::read_to_string(store::path(&paths)).unwrap();
    assert!(!text.contains("/dev/") && !text.contains("SERIAL-ONE") && !text.contains("sdb2"), "{text}");
}

#[test]
fn a_damaged_or_foreign_job_file_is_reported_and_set_aside_never_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(dir.path());
    std::fs::create_dir_all(&paths.state_dir).unwrap();
    std::fs::write(store::path(&paths), "{ this is not a job").unwrap();
    assert!(matches!(store::load(&paths), store::Loaded::Damaged(_)));
    let mut j = verified_job();
    j.version = 99;
    std::fs::write(store::path(&paths), serde_json::to_string(&j).unwrap()).unwrap();
    assert!(matches!(store::load(&paths), store::Loaded::Damaged(w) if w.contains("another version")));
    store::set_aside(&paths).unwrap();
    assert_eq!(store::load(&paths), store::Loaded::Nothing);
    assert!(store::path(&paths).with_extension("json.damaged").exists());
}

#[test]
fn skip_lists_keep_a_short_sample_and_the_whole_count() {
    let mut l = SkipList::default();
    for i in 0..100 {
        l.add(&format!("f{i}"));
    }
    assert_eq!((l.count, l.sample.len()), (100, SAMPLE_MAX));
    let mut s = Skipped::default();
    s.links.add("a");
    s.names.add("b");
    assert_eq!(s.total(), 2);
}
