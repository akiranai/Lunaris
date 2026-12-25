use super::*;

const UUID: &str = "0f0e0d0c-1111-2222-3333-444455556666";
const UUID2: &str = "0f0e0d0c-1111-2222-3333-777788889999";
const SALT: &str = "aabb";

fn put(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// `error_stats` as `fs/btrfs/sysfs.c` writes it.
fn stats(write: u64, read: u64, flush: u64, corruption: u64, generation: u64) -> String {
    format!("write_errs {write}\nread_errs {read}\nflush_errs {flush}\ncorruption_errs {corruption}\ngeneration_errs {generation}\n")
}

/// A made-up /sys: an NVMe drive with an encrypted Btrfs volume, two SATA drives with one more partition each, and a
/// volume group over an encrypted partition of the second.
fn tree() -> (tempfile::TempDir, Places) {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    for p in ["nvme0n1/nvme0n1p1", "nvme0n1/nvme0n1p2", "sda/sda1", "sda/sda2", "sdb/sdb1", "sdb/sdb2"] {
        put(r, &format!("block/{p}/partition"), "1\n");
    }
    for (dm, name, under) in [("dm-0", "example-root", "nvme0n1p2"), ("dm-1", "example-crypt", "sdb2"), ("dm-2", "example-data", "dm-1")] {
        put(r, &format!("block/{dm}/dm/name"), &format!("{name}\n"));
        put(r, &format!("block/{dm}/slaves/{under}/x"), "");
    }
    put(r, "btrfs/features/skinny_metadata", "1\n");
    put(r, "ext4/features/lazy_itable_init", "supported\n");
    put(r, "mountinfo", "");
    let p = Places { btrfs: r.join("btrfs"), ext4: r.join("ext4"), block: r.join("block"), by_uuid: r.join("by-uuid"), mountinfo: r.join("mountinfo") };
    (d, p)
}

fn btrfs(root: &Path, uuid: &str, devices: &[&str], totals: &[(u32, String)]) {
    for d in devices {
        put(root, &format!("btrfs/{uuid}/devices/{d}/x"), "");
    }
    for (id, s) in totals {
        put(root, &format!("btrfs/{uuid}/devinfo/{id}/error_stats"), s);
    }
}

fn drive(id: &str, device: &str, verdict: Verdict, reason: &str) -> DriveHealth {
    DriveHealth { id: id.into(), model: format!("Example SSD {id}"), device: device.into(), verdict, reason: reason.into(), ..Default::default() }
}

const FINE: &str = "no warnings, no errors, 7 % of its rated life used";

/// The drives of `tree`, all healthy by their own word.
fn drives() -> Vec<DriveHealth> {
    vec![drive("n", "/dev/nvme0n1", Verdict::Healthy, FINE), drive("a", "/dev/sda", Verdict::Healthy, FINE), drive("b", "/dev/sdb", Verdict::Healthy, FINE)]
}

fn shown(p: &Places, saved: &BTreeMap<String, Remembered>) -> Vec<DriveHealth> {
    let mut v = drives();
    attach(&mut v, &read(p, SALT), &p.block, SALT);
    settle(&mut v, saved);
    v
}

#[test]
fn the_real_drive_is_found_under_partitions_encryption_and_volume_groups() {
    let (_d, p) = tree();
    assert_eq!(real_disks(&p.block, "nvme0n1"), vec!["nvme0n1"]);
    assert_eq!(real_disks(&p.block, "nvme0n1p2"), vec!["nvme0n1"]);
    assert_eq!(real_disks(&p.block, "dm-0"), vec!["nvme0n1"]);
    assert_eq!(real_disks(&p.block, "dm-2"), vec!["sdb"], "a volume group over an encrypted partition");
    // A volume over two drives names both; a loop, an unknown name and a path end quietly.
    put(&p.block, "md0/slaves/sda1/x", "");
    put(&p.block, "md0/slaves/sdb1/x", "");
    assert_eq!(real_disks(&p.block, "md0"), vec!["sda", "sdb"]);
    put(&p.block, "dm-9/slaves/dm-9/x", "");
    for odd in ["dm-9", "sdz1", "../block/sda", ""] {
        assert!(real_disks(&p.block, odd).is_empty(), "{odd}");
    }
}

#[test]
fn a_total_that_was_there_already_is_watched_until_the_owner_checked_the_drive() {
    let (d, p) = tree();
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 158, 0))]);
    put(d.path(), "mountinfo", "40 36 0:30 /@home /home rw - btrfs /dev/mapper/example-root rw\n36 1 0:30 /@ / rw - btrfs /dev/mapper/example-root rw\n");
    let mut saved = BTreeMap::new();
    let v = shown(&p, &saved);
    let n = &v[0];
    assert_eq!((n.verdict, n.own().0), (Verdict::Watch, Verdict::Healthy));
    assert_eq!(n.reason, "its file system has found damaged data; the drive itself reports nothing wrong, 7 % of its rated life used");
    let f = &n.files[0];
    assert_eq!((f.total(), f.level, f.members), (158, Level::Watch, 1));
    assert_eq!(f.line, "This drive's file system has found damaged data 158 times since its counter started.");
    assert!(f.note.starts_with("The count never goes down by itself, so this can be from long ago."), "{}", f.note);
    assert_eq!(f.command.as_deref(), Some("sudo btrfs scrub start -Br /"));
    assert!(v[1].files.is_empty() && v[2].files.is_empty(), "the other drives have nothing to do with it");
    assert_eq!((v[1].verdict, v[1].reason.as_str()), (Verdict::Healthy, FINE));
    // The first look stores it without a notice, and it stays "keep an eye on it".
    let (events, changed) = observe(&mut saved, &v, false);
    assert!(events.is_empty() && changed);
    assert_eq!(shown(&p, &saved)[0].verdict, Verdict::Watch);
    assert!(!observe(&mut saved, &v, false).1, "nothing new to save");
    // "I checked this drive": its own verdict again, a quiet line, and never "no errors".
    assert_eq!(confirm(&mut saved, &f.parts, &read(&p, SALT)), Checked::Remembered);
    let n = &shown(&p, &saved)[0];
    assert_eq!((n.verdict, n.files[0].level), (Verdict::Healthy, Level::Quiet));
    assert_eq!(n.reason, "the drive itself reports nothing wrong, 7 % of its rated life used");
    assert!(n.files[0].line.contains("158 times") && n.files[0].note.contains("never goes down by itself") && n.files[0].note.contains("You checked"), "{}", n.files[0].note);
    // It rises: attention, one notice, once.
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 168, 0))]);
    let v = shown(&p, &saved);
    assert_eq!((v[0].verdict, v[0].files[0].level), (Verdict::Attention, Level::Risen));
    assert!(v[0].reason.starts_with("its file system has found damaged data again; the drive itself reports nothing wrong"), "{}", v[0].reason);
    let note = &v[0].files[0].note;
    assert!(note.contains("up by 10 since you last checked") && note.contains("met again") && note.contains("new ones"), "a rising count proves no new damage: {note}");
    let (events, _) = observe(&mut saved, &v, false);
    assert_eq!(events.len(), 1);
    assert_eq!((events[0].kind, events[0].level), (Kind::Health, AlertLevel::Notice));
    assert!(events[0].title.contains("Example SSD n") && events[0].title.contains("10 more"), "{}", events[0].title);
    assert!(events[0].body.contains("met again") && events[0].body.contains("new ones"), "{}", events[0].body);
    let v = shown(&p, &saved);
    assert_eq!(v[0].verdict, Verdict::Attention, "it stays until the owner has checked");
    assert!(observe(&mut saved, &v, false).0.is_empty());
}

#[test]
fn a_clean_counter_changes_nothing_and_its_first_error_is_a_rise() {
    let (d, p) = tree();
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 0, 0))]);
    let mut saved = BTreeMap::new();
    let v = shown(&p, &saved);
    assert_eq!((v[0].verdict, v[0].reason.as_str()), (Verdict::Healthy, FINE));
    assert_eq!((v[0].files[0].line.as_str(), v[0].files[0].command.clone()), ("", None));
    observe(&mut saved, &v, false);
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 1, 0))]);
    let v = shown(&p, &saved);
    assert_eq!(v[0].verdict, Verdict::Attention);
    assert_eq!(v[0].files[0].line, "This drive's file system has found damaged data once since its counter started.");
    assert!(v[0].reason.starts_with("its file system has found damaged data; "), "the first time is not \"again\": {}", v[0].reason);
    assert_eq!(observe(&mut saved, &v, false).0.len(), 1);
}

#[test]
fn a_rise_while_muted_is_told_after_the_mute_and_a_check_in_between_settles_it() {
    let (d, p) = tree();
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 5, 0))]);
    let mut saved = BTreeMap::new();
    observe(&mut saved, &shown(&p, &BTreeMap::new()), false);
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 7, 0))]);
    let v = shown(&p, &saved);
    // The delivery honours the mute; it is not marked as told.
    observe(&mut saved, &v, true);
    assert_eq!(observe(&mut saved.clone(), &v, false).0.len(), 1);
    assert_eq!(confirm(&mut saved, &v[0].files[0].parts, &read(&p, SALT)), Checked::Remembered);
    assert!(observe(&mut saved, &v, false).0.is_empty(), "the owner has seen it");
    assert_eq!(shown(&p, &saved)[0].verdict, Verdict::Healthy);
}

#[test]
fn a_count_that_moved_since_the_page_showed_it_is_not_remembered() {
    let (d, p) = tree();
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 168, 0))]);
    btrfs(d.path(), UUID2, &["sda2"], &[(1, stats(0, 0, 0, 4, 0))]);
    let now = read(&p, SALT);
    let (key, other) = (now[0].parts[0].clone(), now[1].parts[0].clone());
    let mut saved = BTreeMap::new();
    // The page still showed 158; or more than there is now, because the counter was started again.
    for shown in [158, 169] {
        assert_eq!(confirm(&mut saved, &[other.clone(), (key.0.clone(), shown)], &now), Checked::Moved);
        assert!(saved.is_empty(), "nothing is remembered, not the other one either");
    }
    // The second press, with the new number.
    assert_eq!(confirm(&mut saved, &[other, key.clone()], &now), Checked::Remembered);
    assert_eq!(saved[&key.0], Remembered { base: 168, checked: true, seen: 168 });
    assert_eq!(confirm(&mut saved, &[("ffffffffff".into(), 3)], &now), Checked::Gone);
    assert_eq!(saved.len(), 2);
}

#[test]
fn a_counter_that_was_started_again_forgets_the_old_total() {
    let (d, p) = tree();
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 168, 0))]);
    let mut saved = BTreeMap::new();
    let v = shown(&p, &saved);
    confirm(&mut saved, &v[0].files[0].parts, &read(&p, SALT));
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 0, 0))]);
    let v = shown(&p, &saved);
    assert_eq!((v[0].verdict, v[0].reason.as_str()), (Verdict::Healthy, FINE));
    assert!(observe(&mut saved, &v, false).0.is_empty());
    // What it counts from then on is new, although it is less than before.
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 3, 0))]);
    let v = shown(&p, &saved);
    assert_eq!(v[0].verdict, Verdict::Attention);
    assert_eq!(observe(&mut saved, &v, false).0.len(), 1);
}

#[test]
fn a_volume_on_two_drives_is_shown_on_both_and_told_once() {
    let (d, p) = tree();
    btrfs(d.path(), UUID, &["sda2", "sdb1"], &[(1, stats(0, 0, 0, 2, 1)), (2, stats(0, 0, 0, 0, 0))]);
    put(d.path(), "mountinfo", "36 1 0:30 / /mnt/two\\040drives rw - btrfs /dev/sdb1 rw\n");
    let mut saved = BTreeMap::new();
    let v = shown(&p, &saved);
    for x in &v[1..] {
        let f = &x.files[0];
        assert_eq!((x.verdict, f.total(), f.members, f.parts.len()), (Verdict::Watch, 3, 2, 2));
        assert_eq!(f.line, "The file system on the group of 2 drives this one belongs to has found damaged data 3 times since its counter started. Lunaris cannot tell which drive it was.");
        assert_eq!(f.command.as_deref(), Some("sudo btrfs scrub start -Br '/mnt/two drives'"));
    }
    assert!(v[0].files.is_empty());
    observe(&mut saved, &v, false);
    btrfs(d.path(), UUID, &["sda2", "sdb1"], &[(2, stats(0, 0, 0, 4, 0))]);
    let v = shown(&p, &saved);
    let (events, _) = observe(&mut saved, &v, false);
    assert_eq!(events.len(), 1, "one volume, one notice");
    // It names neither drive: nobody knows which it was.
    assert_eq!((events[0].title.as_str(), events[0].subject.as_str()), ("A volume on 2 drives: its file system counted 4 more errors", "A volume on 2 drives"));
    // Checked on one card, settled on both. One drive missing for a while is not a counter that started again.
    let v = shown(&p, &saved);
    confirm(&mut saved, &v[1].files[0].parts, &read(&p, SALT));
    assert!(shown(&p, &saved).iter().all(|x| x.verdict == Verdict::Healthy));
    std::fs::remove_dir_all(d.path().join(format!("btrfs/{UUID}/devinfo/2"))).unwrap();
    let v = shown(&p, &saved);
    observe(&mut saved, &v, false);
    btrfs(d.path(), UUID, &["sda2", "sdb1"], &[(2, stats(0, 0, 0, 4, 0))]);
    assert!(shown(&p, &saved).iter().all(|x| x.verdict == Verdict::Healthy));
}

#[test]
fn reading_and_writing_errors_are_told_apart_from_failed_checks() {
    let (d, p) = tree();
    btrfs(d.path(), UUID, &["sda2"], &[(1, stats(4, 1, 0, 0, 0))]);
    btrfs(d.path(), UUID2, &["nvme0n1p1"], &[(1, stats(0, 2, 0, 3, 0))]);
    let v = shown(&p, &BTreeMap::new());
    let (n, a) = (&v[0], &v[1]);
    assert_eq!(a.files[0].line, "This drive's file system has failed to read or write 5 times since its counter started.");
    assert!(a.reason.starts_with("its file system has failed to read or write;"), "{}", a.reason);
    assert!(a.files[0].note.contains("cable"), "{}", a.files[0].note);
    assert_eq!(n.files[0].line, "This drive's file system has found damaged data 3 times and failed to read or write 2 times since its counter started.");
    // No mount found: the check cannot be written out.
    assert_eq!(n.files[0].command, None);
}

#[test]
fn two_file_systems_on_one_drive_say_which_one_and_one_error_is_one() {
    let (d, p) = tree();
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 158, 0))]);
    put(d.path(), "ext4/nvme0n1p1/errors_count", "1\n");
    put(d.path(), "mountinfo", "36 1 0:30 / / rw - btrfs /dev/mapper/example-root rw\n51 1 259:1 / /boot rw - ext4 /dev/nvme0n1p1 rw\n");
    let v = shown(&p, &BTreeMap::new());
    let lines: Vec<&str> = v[0].files.iter().map(|f| f.line.as_str()).collect();
    assert_eq!(lines, ["This drive's file system in / has found damaged data 158 times since its counter started.", "This drive's file system in /boot has counted 1 error since it was last checked."]);
}

#[test]
fn a_volume_on_two_parts_of_one_drive_is_on_one_drive() {
    let (d, p) = tree();
    btrfs(d.path(), UUID, &["sda1", "sda2"], &[(1, stats(0, 0, 0, 2, 0)), (2, stats(0, 0, 0, 0, 0))]);
    let v = shown(&p, &BTreeMap::new());
    assert_eq!(v[1].files[0].line, "This drive's file system has found damaged data 2 times since its counter started.");
}

#[test]
fn ext4_errors_count_the_same_way() {
    let (d, p) = tree();
    put(d.path(), "ext4/dm-2/errors_count", "3\n");
    put(d.path(), "ext4/sda1/errors_count", "0\n");
    put(d.path(), "ext4/nvme0n1p1/errors_count", "9\n");
    std::fs::create_dir_all(d.path().join("by-uuid")).unwrap();
    std::os::unix::fs::symlink("../dm-2", d.path().join(format!("by-uuid/{UUID}"))).unwrap();
    put(d.path(), "mountinfo", "50 1 254:2 / /mnt/data rw - ext4 /dev/mapper/example-data rw\n51 1 259:1 / / rw - ext4 /dev/nvme0n1p1 rw\n");
    let v = shown(&p, &BTreeMap::new());
    let (n, a, b) = (&v[0], &v[1], &v[2]);
    assert_eq!((a.verdict, a.files[0].total()), (Verdict::Healthy, 0));
    assert_eq!((b.verdict, b.files[0].noted), (Verdict::Watch, 3));
    assert_eq!(b.files[0].line, "This drive's file system has counted 3 errors since it was last checked.");
    assert!(b.reason.starts_with("its file system has counted errors;"), "{}", b.reason);
    // It can only be checked while it is not in use: no command for the running system's own.
    assert_eq!(b.files[0].command.as_deref(), Some("sudo e2fsck -fn /dev/mapper/example-data"));
    assert!(b.files[0].note.contains("not in use"), "{}", b.files[0].note);
    assert_eq!(n.files[0].command, None);
    assert!(n.files[0].note.contains("starts"), "{}", n.files[0].note);
}

#[test]
fn the_drives_own_verdict_never_gets_better_and_its_own_words_stay() {
    let (d, p) = tree();
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 158, 0))]);
    btrfs(d.path(), UUID2, &["sda2"], &[(1, stats(0, 0, 0, 1, 0))]);
    let counts = read(&p, SALT);
    let cases = [
        (Verdict::Replace, "3 media errors (the drive could not keep some data intact)", Verdict::Replace),
        (Verdict::Watch, "5 bad sectors found", Verdict::Watch),
        (Verdict::Unknown, "this drive gives no health data", Verdict::Watch),
        (Verdict::Healthy, FINE, Verdict::Watch),
    ];
    for (own, reason, want) in cases {
        let mut v = vec![drive("n", "/dev/nvme0n1", own, reason)];
        attach(&mut v, &counts, &p.block, SALT);
        settle(&mut v, &BTreeMap::new());
        assert_eq!((v[0].verdict, v[0].own()), (want, (own, reason)), "{reason}");
        assert!(v[0].reason.contains("its file system has found damaged data"), "{}", v[0].reason);
        if own != Verdict::Healthy {
            assert!(v[0].reason.contains(reason), "{}", v[0].reason);
        }
        assert!(!v[0].reason.contains("no errors"), "{}", v[0].reason);
    }
    // A drive that is "replace soon" stays that when the count rises too.
    let mut v = vec![drive("n", "/dev/nvme0n1", Verdict::Replace, "r")];
    attach(&mut v, &counts, &p.block, SALT);
    settle(&mut v, &BTreeMap::from([(counts[0].parts[0].0.clone(), Remembered::default())]));
    assert_eq!((v[0].verdict, v[0].files[0].level), (Verdict::Replace, Level::Risen));
}

#[test]
fn nothing_that_names_the_file_system_leaves_and_odd_files_are_not_guessed_at() {
    let (d, p) = tree();
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 158, 0))]);
    let v = shown(&p, &BTreeMap::new());
    let json = serde_json::to_string(&v).unwrap();
    assert!(!json.contains(UUID) && !json.contains("example-root"), "{json}");
    let key = &v[0].files[0].parts[0].0;
    assert!(key.len() == 10 && key.bytes().all(|b| b.is_ascii_hexdigit()), "{key}");
    assert_ne!(read(&p, "other")[0].parts[0].0, *key, "another install, another name");
    // "invalid", a missing line, a number that is none: not known, so nothing is said.
    for bad in ["invalid\n", "write_errs 0\nread_errs 0\n", "write_errs x\nread_errs 0\nflush_errs 0\ncorruption_errs 1\ngeneration_errs 0\n"] {
        put(d.path(), &format!("btrfs/{UUID}/devinfo/1/error_stats"), bad);
        assert!(read(&p, SALT).is_empty(), "{bad}");
    }
    // No such folders at all (no Btrfs, no ext4).
    let none = Places { btrfs: "/nonexistent".into(), ext4: "/nonexistent".into(), ..p };
    assert!(read(&none, SALT).is_empty());
}

/// The brief of the last check of `UUID`, for the drives `shown` gives.
fn with_check(p: &Places, saved: &BTreeMap<String, Remembered>, check: Brief) -> Vec<DriveHealth> {
    let mut v = drives();
    attach(&mut v, &read(p, SALT), &p.block, SALT);
    v.iter_mut().flat_map(|d| &mut d.files).for_each(|f| f.check = Some(check.clone()));
    settle(&mut v, saved);
    v
}

fn news(quiet: u64, places: usize, left: usize) -> BTreeMap<String, News> {
    BTreeMap::from([(volume_key(UUID, SALT), News { quiet, places, left, ..Default::default() })])
}

#[test]
fn a_check_that_meets_known_damage_again_is_not_told_and_a_new_damaged_file_is() {
    let (d, p) = tree();
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 168, 0))]);
    let mut saved = BTreeMap::new();
    let v = shown(&p, &saved);
    observe(&mut saved, &v, false);
    let k = shown(&p, &saved)[0].files[0].parts[0].0.clone();
    // The owner has looked into it; the monthly check meets the five places of the one damaged file: 168, then 173.
    assert_eq!(confirm(&mut saved, &[(k.clone(), 168)], &read(&p, SALT)), Checked::Remembered);
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 173, 0))]);
    let v = shown(&p, &saved);
    let (told, changed, came) = observe_with(&mut saved, &v, false, &news(5, 0, 0));
    assert!(told.is_empty() && changed, "{told:?}");
    assert_eq!(came, vec![(volume_key(UUID, SALT), false)]);
    assert_eq!(saved[&k], Remembered { base: 173, checked: true, seen: 173 });
    assert_eq!((shown(&p, &saved)[0].verdict, shown(&p, &saved)[0].files[0].level), (Verdict::Healthy, Level::Quiet), "the drive does not need attention again");
    // The next one meets a second damaged file as well: two places more, told at once, with the right number.
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 180, 0))]);
    let v = shown(&p, &saved);
    let (told, _, came) = observe_with(&mut saved, &v, true, &news(5, 2, 2));
    assert_eq!((told.len(), came[0].1), (1, false), "over a game it waits, and is not taken as told");
    let (told, _, came) = observe_with(&mut saved, &v, false, &news(0, 2, 2));
    assert_eq!(told[0].title, "Example SSD n: its file system counted 2 more errors");
    assert_eq!(told[0].body, "A check of the files found 2 damaged places. The Drives page says more.");
    assert!(came[0].1);
    let v = shown(&p, &saved);
    assert_eq!((v[0].verdict, v[0].files[0].level), (Verdict::Attention, Level::Risen));
    assert!(v[0].files[0].note.contains("up by 2 since you last checked"), "{}", v[0].files[0].note);
    // An ordinary read that meets damage afterwards is told as before: nothing is quiet any more.
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 190, 0))]);
    let v = shown(&p, &saved);
    let (told, _, _) = observe_with(&mut saved, &v, false, &news(0, 0, 0));
    assert_eq!(told[0].title, "Example SSD n: its file system counted 10 more errors");
}

#[test]
fn damage_a_check_found_is_told_and_watched_also_where_the_counter_does_not_move() {
    let (d, p) = tree();
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 0, 0))]);
    let mut saved = BTreeMap::new();
    let v = shown(&p, &saved);
    observe(&mut saved, &v, false);
    let bad = Brief { day: "24 December 2026".into(), places: 5, can: true, ..Default::default() };
    let v = with_check(&p, &saved, bad.clone());
    let f = &v[0].files[0];
    assert_eq!((v[0].verdict, f.level, f.total()), (Verdict::Watch, Level::Watch, 0));
    assert_eq!(v[0].reason, "its file system has found damaged data; the drive itself reports nothing wrong, 7 % of its rated life used");
    assert_eq!(f.line, "The check of this drive's file system on 24 December 2026 found damage in 5 places.");
    let (told, _, _) = observe_with(&mut saved, &v, false, &news(0, 5, 5));
    assert_eq!((told.len(), told[0].title.as_str()), (1, "Example SSD n: a check found 5 damaged places"));
    // Repaired from a second copy: still told, because a drive that damages data may be failing.
    let (told, _, _) = observe_with(&mut saved, &v, false, &news(0, 1, 0));
    assert_eq!((told[0].title.as_str(), told[0].body.as_str()), ("Example SSD n: a check found 1 damaged place", "Some files there may be damaged. The system had a good copy to repair them from. The Drives page says more."));
    // Only of its own check does Lunaris know that it could write.
    let ours = BTreeMap::from([(volume_key(UUID, SALT), News { places: 1, ours: true, ..Default::default() })]);
    assert_eq!(observe_with(&mut saved, &v, false, &ours).0[0].body, "Some files there may be damaged. The system reports them as repaired. The Drives page says more.");
    // The next check finds nothing: the drive is as healthy as it says.
    let v = with_check(&p, &saved, Brief { day: "3 January 2027".into(), clean: true, can: true, ..Default::default() });
    assert_eq!((v[0].verdict, v[0].files[0].line.as_str()), (Verdict::Healthy, ""));
}

#[test]
fn the_note_says_what_the_last_check_found_and_the_command_goes_where_there_is_a_button() {
    let (d, p) = tree();
    btrfs(d.path(), UUID, &["dm-0"], &[(1, stats(0, 0, 0, 168, 0))]);
    put(d.path(), "mountinfo", "36 1 0:30 /@ / rw - btrfs /dev/mapper/example-root rw\n");
    let saved = BTreeMap::new();
    let f = |check: Brief| with_check(&p, &saved, check).remove(0).files.remove(0);
    let none = f(Brief::default());
    assert!(none.command.is_some() && none.note.ends_with("A check of the whole drive tells whether there are still damaged files."), "{}", none.note);
    let bad = f(Brief { day: "24 December 2026".into(), places: 1, more: true, can: true, ..Default::default() });
    assert_eq!(bad.command, None);
    assert_eq!(bad.note, "The count never goes down by itself, so this can be from long ago. The check on 24 December 2026 found damage in at least 1 place.");
    assert_eq!(f(Brief { day: "3 January 2027".into(), clean: true, ..Default::default() }).note, "The count never goes down by itself, so this can be from long ago. The check on 3 January 2027 found nothing damaged.");
}
