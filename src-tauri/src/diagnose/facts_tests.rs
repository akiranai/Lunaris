use super::card::{build_card, settle};
use super::catalogue::{family_of, Family, FAMILIES};
use super::facts::*;
use super::timing::{timing, timing_line, Timing};
use super::{DamagedFile, DriveFacts, FindingFacts, Verdict};
use crate::advice::fixit::Step;
use crate::crashes::Crash;
use crate::health::{verdict::Verdict as Health, DriveHealth};
use crate::logs::{normalize, FailedUnit, GroupDetail};
use crate::runner::FakeRunner;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::{Duration, Instant};

const DAY: i64 = 1_796_860_800; // 2026-12-10 00:00 UTC

fn at(h: i64, m: i64, s: i64) -> i64 {
    DAY + h * 3600 + m * 60 + s
}

/// The fixture's twelve times: one at 00:18, four at 15:02, seven from 17:26 to 17:31.
fn twelve() -> Vec<i64> {
    let mut v = vec![at(0, 18, 3), at(15, 2, 0), at(15, 2, 1), at(15, 2, 2), at(15, 2, 3)];
    v.extend([at(17, 26, 0), at(17, 26, 50), at(17, 27, 40), at(17, 28, 30), at(17, 29, 20), at(17, 30, 10), at(17, 31, 0)]);
    v.iter().map(|s| s * 1_000_000).collect()
}

fn off0(_: i64) -> i64 {
    0
}

#[test]
fn the_burst_line_reads_like_the_spec() {
    let times = twelve();
    let now = at(18, 0, 0);
    let t = timing(&times, now, DAY - 3600);
    assert_eq!(t.bursts.len(), 3);
    assert_eq!(timing_line(&t, now, &off0), "three bursts today: 00:18, 15:02, 17:26\u{2013}17:31; quiet since 17:31");
    let now = at(17, 35, 0);
    let t = timing(&times, now, DAY - 3600);
    assert!(timing_line(&t, now, &off0).ends_with("still happening (last at 17:31)"), "{}", timing_line(&t, now, &off0));
    let one = timing(&[at(0, 18, 3) * 1_000_000], at(18, 0, 0), 0);
    assert_eq!(timing_line(&one, at(18, 0, 0), &off0), "once, at 00:18");
    let many: Vec<i64> = (0..12).map(|i| (at(1, 0, 0) + i * 1000) * 1_000_000).collect();
    let t = timing(&many, at(18, 0, 0), 0);
    assert!(timing_line(&t, at(18, 0, 0), &off0).starts_with("12 bursts today; the last three: "), "{}", timing_line(&t, at(18, 0, 0), &off0));
    // Four to nine are spelled out; a burst on an earlier day carries its date and the header says "since".
    let four: Vec<i64> = (0..4).map(|i| (at(1, 0, 0) + i * 1000) * 1_000_000).collect();
    assert!(timing_line(&timing(&four, at(18, 0, 0), 0), at(18, 0, 0), &off0).starts_with("four bursts today; the last three: "));
    let older = [(at(2, 0, 0) - 2 * 86_400) * 1_000_000, at(2, 0, 0) * 1_000_000];
    let line = timing_line(&timing(&older, at(18, 0, 0), 0), at(18, 0, 0), &off0);
    assert!(line.starts_with("two bursts since 8 Dec: 8 Dec 02:00, 02:00; quiet since 02:00"), "{line}");
    // Last seen on another day: the end carries its date too, and so does a burst that ran past midnight.
    let two_days_on = at(18, 0, 0) + 2 * 86_400;
    let line = timing_line(&timing(&older, two_days_on, 0), two_days_on, &off0);
    assert_eq!(line, "two bursts since 8 Dec: 8 Dec 02:00, 10 Dec 02:00; quiet since 10 Dec 02:00");
    let night = [(at(0, 0, 0) - 120) * 1_000_000, at(0, 2, 0) * 1_000_000];
    let line = timing_line(&timing(&night, two_days_on, 0), two_days_on, &off0);
    assert_eq!(line, "one burst since 9 Dec: 9 Dec 23:58\u{2013}10 Dec 00:02; quiet since 10 Dec 00:02");
}

#[test]
fn timing_flags() {
    let now = at(18, 0, 0);
    let spread = |n: i64, from: i64, to: i64| -> Vec<i64> { (0..n).map(|i| (from + (to - from) * i / n.max(1)) * 1_000_000).collect() };
    let mut hot = spread(12, now - 3500, now - 100);
    hot.extend(spread(3, now - 7000, now - 3700));
    assert!(timing(&hot, now, 0).rising, "12 against 3");
    let mut flat = spread(12, now - 3500, now - 100);
    flat.extend(spread(7, now - 7000, now - 3700));
    assert!(!timing(&flat, now, 0).rising, "12 against 7");
    assert!(!timing(&spread(9, now - 3500, now - 100), now, 0).rising, "fewer than ten");
    assert!(timing(&[(now - 599) * 1_000_000], now, 0).recent);
    assert!(!timing(&[(now - 601) * 1_000_000], now, 0).recent);
    let boot = at(0, 0, 0);
    assert!(!timing(&[(boot + 100) * 1_000_000, (boot + 300) * 1_000_000], now, boot).after_startup);
    assert!(timing(&[(boot + 100) * 1_000_000, (boot + 301) * 1_000_000], now, boot).after_startup);
    assert_eq!(timing(&[(now - 7200) * 1_000_000], now, 0).last_age_s, 7200);
    assert_eq!(timing(&[], now, 0).count, 0);
}

// ---- USB ----

fn put(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn two_bus_tree() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    put(r, "6-4/6-4:1.0/6-4-port2/over_current_count", "988\n");
    std::fs::create_dir_all(r.join("7-4/7-4:1.0/7-4-port2")).unwrap();
    symlink("../../../7-4/7-4:1.0/7-4-port2", r.join("6-4/6-4:1.0/6-4-port2/peer")).unwrap();
    put(r, "7-4/7-4:1.0/7-4-port2/over_current_count", "0\n");
    put(r, "6-4.1/product", "Example Webcam\n");
    put(r, "6-4.3/product", "Example USB-C Dock\n");
    d
}

fn two_ports() -> Vec<(String, u64)> {
    vec![("6-4-port2".into(), 7), ("7-4-port2".into(), 5)]
}

fn fam(id: &str) -> &'static Family {
    FAMILIES.iter().find(|f| f.id == id).unwrap()
}

fn group(source: &str, norm: &str, samples: &[&str], variants: &[(&str, u64)]) -> GroupDetail {
    GroupDetail {
        key: format!("{source}\u{1f}{norm}"),
        source: source.into(),
        norm: norm.into(),
        count: samples.len() as u64,
        first_us: 0,
        last_us: 0,
        priority: 4,
        last_cursor: String::new(),
        times_us: Vec::new(),
        samples: samples.iter().map(|s| s.to_string()).collect(),
        variants: variants.iter().map(|(n, c)| (n.to_string(), *c)).collect(),
        files: samples.iter().filter_map(|s| crate::logs::named_file(s)).collect(),
        part_of: None,
    }
}

#[test]
fn two_bus_hub_is_one_finding() {
    let d = two_bus_tree();
    let (u, missing) = usb_facts(d.path(), &two_ports());
    assert_eq!(u.one_hub_pairs, vec![("6-4-port2".to_string(), "7-4-port2".to_string())]);
    assert_eq!(u.ports[0].over_current_count, Some(988));
    assert_eq!((u.ports[0].logged, u.ports[1].logged), (7, 5));
    assert_eq!(u.ports[1].over_current_count, Some(0));
    assert_eq!(u.ports[0].occupant, Some(None), "nothing in 6-4.2");
    assert_eq!(u.hub_name, None);
    assert_eq!(u.neighbours, vec!["Example Webcam".to_string(), "Example USB-C Dock".to_string()]);
    assert!(missing.iter().any(|m| m.contains("name of the hub")), "{missing:?}");

    let facts = FindingFacts { usb: Some(u), missing, ..Default::default() };
    let card = build_card(Some(fam("usb_overcurrent")), &[], &facts, Some(Verdict::Look), String::new());
    let mut every: Vec<String> = card.facts.clone();
    every.extend(card.missing.clone());
    for s in &card.steps {
        every.push(s.label.clone());
        every.extend(s.text.clone());
    }
    let mentions = every.iter().filter(|l| l.contains("6-4-port2") && l.contains("7-4-port2")).count();
    assert_eq!(mentions, 1, "{every:#?}");
    assert!(card.facts.iter().any(|l| l.contains("988")) && card.facts.iter().any(|l| l.contains("Also on that hub: Example Webcam, Example USB-C Dock")), "{:#?}", card.facts);
}

#[test]
fn a_root_hub_port_is_read_from_its_own_form() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    put(r, "usb6/6-0:1.0/usb6-port3/over_current_count", "2\n");
    put(r, "usb6/product", "Example xHCI Host Controller\n");
    put(r, "6-3/product", "Example Webcam\n");
    put(r, "6-1/product", "Example Keyboard\n");
    let (u, missing) = usb_facts(r, &[("usb6-port3".into(), 3)]);
    assert_eq!(u.ports[0].over_current_count, Some(2));
    assert_eq!(u.ports[0].occupant, Some(Some("Example Webcam".into())));
    assert_eq!(u.hub_name.as_deref(), Some("Example xHCI Host Controller"));
    assert_eq!(u.neighbours, vec!["Example Keyboard".to_string()]);
    assert!(missing.is_empty(), "{missing:?}");
    // The grouping hands the same name over.
    let g = group("kernel", "usb usb<n>-port<n>: over-current condition", &[], &[("usb6-port3", 3)]);
    assert_eq!(usb_ports(&[g]), vec![("usb6-port3".to_string(), 3)]);
}

#[test]
fn odd_sysfs_never_breaks_the_usb_card() {
    // Port folder missing: a line says so, the card still builds, the verdict does not move.
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "6-4/product", "Example USB-C Dock\n");
    let (u, missing) = usb_facts(d.path(), &[("6-4-port2".into(), 4)]);
    assert!(missing.iter().any(|m| m.contains("6-4-port2")), "{missing:?}");
    assert_eq!(u.ports[0].over_current_count, None);
    let facts = FindingFacts { usb: Some(u), missing, ..Default::default() };
    let t = timing(&[at(10, 0, 0) * 1_000_000], at(18, 0, 0), 0);
    let before = settle(fam("usb_overcurrent"), &t, &FindingFacts::default());
    assert_eq!(settle(fam("usb_overcurrent"), &t, &facts), before);
    let card = build_card(Some(fam("usb_overcurrent")), &[], &facts, Some(before), "x".into());
    assert!(!card.missing.is_empty() && !card.steps.is_empty());

    // A counter that is not a number; a name that is not a socket name; a 1 MB product name.
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    put(r, "6-4/6-4:1.0/6-4-port2/over_current_count", "abc\n");
    put(r, "6-4/product", &"x".repeat(1_000_000));
    put(r, "6-4.2/product", "Example Webcam");
    let (u, _) = usb_facts(r, &[("6-4-port2".into(), 1), ("../etc-port1".into(), 1), ("6-4-port\u{0}2".into(), 1)]);
    assert_eq!(u.ports.len(), 1);
    assert_eq!(u.ports[0].over_current_count, None);
    assert!(u.hub_name.unwrap().len() <= 4096);

    // A peer that leaves the root, loops, or points at itself makes no pair.
    let d = two_bus_tree();
    let r = d.path();
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(outside.path().join("7-4-port2")).unwrap();
    std::fs::remove_file(r.join("6-4/6-4:1.0/6-4-port2/peer")).unwrap();
    symlink(outside.path().join("7-4-port2"), r.join("6-4/6-4:1.0/6-4-port2/peer")).unwrap();
    assert!(usb_facts(r, &two_ports()).0.one_hub_pairs.is_empty(), "out of the root");
    std::fs::remove_file(r.join("6-4/6-4:1.0/6-4-port2/peer")).unwrap();
    symlink("peer", r.join("6-4/6-4:1.0/6-4-port2/peer")).unwrap();
    assert!(usb_facts(r, &two_ports()).0.one_hub_pairs.is_empty(), "a loop");
    std::fs::remove_file(r.join("6-4/6-4:1.0/6-4-port2/peer")).unwrap();
    symlink(".", r.join("6-4/6-4:1.0/6-4-port2/peer")).unwrap();
    assert!(usb_facts(r, &two_ports()).0.one_hub_pairs.is_empty(), "itself");

    // A product that is a link to a file elsewhere is not read.
    let secret = outside.path().join("secret");
    std::fs::write(&secret, "do not read").unwrap();
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("6-4")).unwrap();
    symlink(&secret, d.path().join("6-4/product")).unwrap();
    assert_eq!(usb_facts(d.path(), &[("6-4-port2".into(), 1)]).0.hub_name, None);

    // No ports: the default and a plain line.
    let (u, missing) = usb_facts(d.path(), &[]);
    assert!(u.ports.is_empty() && u.hub_name.is_none() && u.one_hub_pairs.is_empty());
    assert!(!missing.is_empty());
}

// ---- drives ----

const MOUNTINFO: &str = "36 1 259:2 / / rw,relatime shared:1 - btrfs /dev/nvme0n1p2 rw,ssd\n40 36 259:2 /@home /home/maren/Data rw - btrfs /dev/nvme0n1p2 rw\n41 36 8:1 / /mnt/with\\040space rw - ext4 /dev/sda1 rw\n";

fn drive(device: &str, verdict: Health) -> DriveHealth {
    DriveHealth { device: device.into(), model: "Example NVMe".into(), verdict, ..Default::default() }
}

#[test]
fn drive_facts_find_the_mount_and_health() {
    let home = Path::new("/home/maren");
    let (d, missing) = drive_facts(&["/dev/nvme0n1p2".into()], MOUNTINFO, &[drive("/dev/nvme0n1", Health::Watch)], home);
    assert_eq!(d[0].mount.as_deref(), Some("/, ~/Data"));
    assert_eq!(d[0].health_ok, Some(false));
    assert_eq!(d[0].health_word.as_deref(), Some("keep an eye on it"));
    assert!(missing.is_empty(), "{missing:?}");
    let (d, _) = drive_facts(&["sda1".into()], MOUNTINFO, &[drive("/dev/sda", Health::Healthy)], home);
    assert_eq!((d[0].health_ok, d[0].mount.as_deref()), (Some(true), Some("/mnt/with space")));
    let (d, missing) = drive_facts(&["/dev/mmcblk0p1".into()], "", &[drive("/dev/mmcblk0", Health::Unknown)], home);
    assert_eq!(d[0].health_ok, None);
    assert!(!missing.is_empty());
    // An unknown device is named as unknown, not guessed.
    let (d, missing) = drive_facts(&["/dev/sdz9".into()], MOUNTINFO, &[drive("/dev/sda", Health::Healthy)], home);
    assert_eq!((d[0].mount.clone(), d[0].health_ok), (None, None));
    assert!(missing.iter().any(|m| m.contains("/dev/sdz9")), "{missing:?}");
    // Nothing from the Drives page: a line says so and a file-system error is still "needs attention".
    let (d, missing) = drive_facts(&["/dev/nvme0n1p2".into()], MOUNTINFO, &[], home);
    assert!(missing.iter().any(|m| m.contains("health reading")), "{missing:?}");
    let facts = FindingFacts { drives: d, missing, ..Default::default() };
    let t = timing(&[at(10, 0, 0) * 1_000_000], at(18, 0, 0), 0);
    assert_eq!(settle(fam("fs_error"), &t, &facts), Verdict::Attention);
    let card = build_card(Some(fam("fs_error")), &[], &facts, Some(Verdict::Attention), String::new());
    assert!(card.missing.iter().any(|m| m.contains("health reading")));
    // dm-N gets mounts only, and a line about its health.
    let (d, missing) = drive_facts_in(&["dm-0".into()], "50 1 254:0 / /data rw - ext4 /dev/dm-0 rw\n", &[], home, Path::new("/nonexistent"));
    assert_eq!(d[0].mount.as_deref(), Some("/data"));
    assert!(missing.iter().any(|m| m.contains("dm-0")));
    // Hostile names are dropped.
    assert!(drive_facts(&["/dev/../etc".into(), "sda; rm".into()], MOUNTINFO, &[], home).0.is_empty());
}

// ---- damaged files ----

/// A scrub line, shaped like the ones kernel 7.4 writes (`fs/btrfs/scrub.c`), with made-up names.
fn scrub_line(root: u64, inode: u64, path: &str) -> String {
    format!("BTRFS warning (device dm-0): scrub: checksum error at logical 123456 on dev /dev/mapper/example-root, physical 654321 root {root} inode {inode} offset 0 length 4096 links 3 (path: {path})")
}

fn scrub_group(lines: &[String]) -> GroupDetail {
    let v: Vec<&str> = lines.iter().map(String::as_str).collect();
    group("kernel", "x", &v, &[("dm-0", lines.len() as u64)])
}

const BTRFS_MOUNTS: &str = "36 1 0:30 /@ / rw,relatime shared:1 - btrfs /dev/mapper/example-root rw,ssd,subvolid=256,subvol=/@\n40 36 0:30 /@home /home rw - btrfs /dev/mapper/example-root rw,subvolid=257,subvol=/@home\n41 36 0:30 /@/srv /mnt/part rw - btrfs /dev/mapper/example-root rw,subvolid=256,subvol=/@\n";

fn block_dir() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "dm-0/dm/name", "example-root\n");
    d
}

#[test]
fn a_damaged_file_is_named_once_however_many_snapshots_hold_it() {
    let block = block_dir();
    let home = Path::new("/home/maren");
    // One file with two names (hard links) seen through the live system and three snapshots, and one in the home folder.
    let hash = "3d/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.file";
    let mut lines = Vec::new();
    for root in [1318, 1317, 256, 1316] {
        lines.push(scrub_line(root, 42, &format!("var/lib/example/objects/{hash}")));
        lines.push(scrub_line(root, 42, "var/lib/example/runtime/libexample.so"));
    }
    lines.push(scrub_line(257, 42, "maren/Documents/tax.pdf"));
    let f = damaged_files(&[scrub_group(&lines)], BTRFS_MOUNTS, home, block.path());
    assert_eq!(
        f,
        vec![
            DamagedFile { name: "/var/lib/example/runtime/libexample.so".into(), other_names: 1, in_use: Some(true), replaced: false },
            DamagedFile { name: "~/Documents/tax.pdf".into(), other_names: 0, in_use: Some(true), replaced: false },
        ]
    );
    // Only in snapshots: the name as the log gives it, and that it is not in use.
    let f = damaged_files(&[scrub_group(&[scrub_line(1318, 9, "etc/example.conf"), scrub_line(1317, 9, "etc/example.conf")])], BTRFS_MOUNTS, home, block.path());
    assert_eq!(f, vec![DamagedFile { name: "etc/example.conf".into(), other_names: 0, in_use: Some(false), replaced: false }]);
    // Mounts that could not be read: nothing is claimed about where it is.
    let f = damaged_files(&[scrub_group(&[scrub_line(256, 9, "etc/example.conf")])], "", home, block.path());
    assert_eq!(f, vec![DamagedFile { name: "etc/example.conf".into(), other_names: 0, in_use: None, replaced: false }]);
    assert!(damaged_files(&[group("kernel", "x", &["BTRFS error (device dm-0): bad tree block start"], &[])], BTRFS_MOUNTS, home, block.path()).is_empty());
}

#[test]
fn the_card_names_the_damaged_files_says_at_least_and_what_to_do() {
    let block = block_dir();
    let src = FactSources { usb_root: "/nonexistent".into(), mountinfo: BTRFS_MOUNTS.into(), drives: vec![], crashes: vec![], failed: vec![], home: "/home/maren".into(), block_root: block.path().into() };
    let card_of = |lines: &[String]| {
        let facts = src.facts_for(fam("fs_error"), &[scrub_group(lines)]);
        build_card(Some(fam("fs_error")), &[], &facts, Some(Verdict::Attention), String::new())
    };
    let c = card_of(&[scrub_line(256, 42, "var/lib/example/a.so"), scrub_line(1318, 7, "etc/old.conf")]);
    let text = c.facts.join("\n");
    assert!(text.contains("at least 2 damaged files"), "{text}");
    assert!(text.contains("Damaged file: /var/lib/example/a.so."), "{text}");
    assert!(text.contains("etc/old.conf") && text.contains("snapshot"), "{text}");
    assert!(c.steps.iter().any(|s| s.label.contains("reinstall") && s.label.contains("backup")), "{:?}", c.steps);
    // At most five are named, with the number of all.
    let many: Vec<String> = (0..8).map(|i| scrub_line(256, 100 + i, &format!("srv/file-{i}.bin"))).collect();
    let c = card_of(&many);
    let named: Vec<&String> = c.facts.iter().filter(|l| l.starts_with("Damaged file: ")).collect();
    // Newest first, as the log is read.
    assert_eq!(named.len(), 5);
    assert!(named[0].contains("srv/file-0.bin") && named[4].contains("srv/file-4.bin"), "{named:?}");
    assert!(c.facts.iter().any(|l| l.contains("at least 8 damaged files") && l.contains("five")), "{:?}", c.facts);
    // A very long name keeps its end, where the file's own name is.
    let long = format!("var/{}/end-of-name.bin", "x".repeat(400));
    let c = card_of(&[scrub_line(256, 1, &long)]);
    let l = c.facts.iter().find(|l| l.starts_with("Damaged file: ")).unwrap();
    assert!(l.chars().count() < 220 && l.contains("end-of-name.bin"), "{l}");
    assert!(c.facts.iter().any(|l| l.contains("at least 1 damaged file.")), "{:?}", c.facts);
    // No file named: no such lines, and no advice about files.
    let facts = src.facts_for(fam("fs_error"), &[group("kernel", "x", &["EXT4-fs (sda1): Remounting filesystem read-only"], &[])]);
    let c = build_card(Some(fam("fs_error")), &[], &facts, Some(Verdict::Attention), String::new());
    assert!(!c.facts.iter().any(|l| l.contains("amaged file")) && !c.steps.iter().any(|s| s.label.contains("reinstall")));
}

#[test]
fn encrypted_raid_and_virtual_drives_are_named_without_a_health_reading_they_lack() {
    // Review I3: the lines now reach the drive family; the facts name the device and say there is no health reading.
    let home = Path::new("/home/maren");
    for (line, dev) in [
        ("Buffer I/O error on dev dm-0, logical block 1234, async page read", "dm-0"),
        ("Buffer I/O error on dev vda1, logical block 1234, lost async page write", "vda1"),
        ("I/O error, dev md127, sector 8 op 0x0:(READ) flags 0x0 phys_seg 1 prio class 2", "md127"),
    ] {
        let detail = crate::logs::group_detail(&[crate::logs::LogEntry { cursor: "c".into(), time_us: 1, priority: 3, source: "kernel".into(), message: line.into() }], &[]).0;
        assert_eq!(family_of("kernel", &detail[0].norm).map(|f| f.id), Some("disk_io"), "{line}");
        assert_eq!(drive_devices(&detail), vec![dev.to_string()], "{line}");
        let (d, missing) = drive_facts_in(&[dev.into()], "", &[drive("/dev/sda", Health::Healthy)], home, Path::new("/nonexistent"));
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].health_ok, d[0].health_word.as_deref()), (None, None), "{dev}: no reading is claimed");
        assert!(missing.iter().any(|m| m.contains("health reading")), "{dev}: {missing:?}");
        let card = build_card(Some(fam("disk_io")), &detail, &FindingFacts { drives: d, missing, ..Default::default() }, Some(Verdict::Attention), String::new());
        assert!(card.facts.iter().all(|l| !l.contains("health reads as")), "{:?}", card.facts);
    }
}

#[test]
fn an_encrypted_volume_is_followed_to_the_one_drive_it_sits_on() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "nvme0n1/nvme0n1p2/partition", "2\n");
    put(d.path(), "dm-0/slaves/nvme0n1p2/x", "");
    let home = Path::new("/home/maren");
    let counted = DriveHealth { own: Some((Health::Healthy, "r".into())), ..drive("/dev/nvme0n1", Health::Watch) };
    let (f, missing) = drive_facts_in(&["dm-0".into()], "50 1 0:30 / / rw - btrfs /dev/dm-0 rw\n", &[counted], home, d.path());
    // The word is the one on the Drives page; the drive itself is not called a failing one because files on it are damaged.
    assert_eq!((f[0].health_word.as_deref(), f[0].health_ok), (Some("keep an eye on it"), Some(true)));
    assert!(missing.is_empty(), "{missing:?}");
    // A drive that is only known by its counters has no reading; "it did not report enough" would be untrue.
    let plain = DriveHealth { plain: true, own: Some((Health::Unknown, "r".into())), ..drive("/dev/nvme0n1", Health::Watch) };
    let (f, missing) = drive_facts_in(&["dm-0".into()], "50 1 0:30 / / rw - btrfs /dev/dm-0 rw\n", &[plain], home, d.path());
    assert_eq!((f[0].health_ok, missing), (None, vec!["Lunaris has no health reading for /dev/nvme0n1.".to_string()]));
    // A card without a device may be this very drive: then there may well be a reading, only not one to point at.
    let (_, missing) = drive_facts_in(&["dm-0".into()], "50 1 0:30 / / rw - btrfs /dev/dm-0 rw\n", &[drive("", Health::Healthy)], home, d.path());
    assert_eq!(missing, vec!["Lunaris cannot tell which of the listed drives /dev/nvme0n1 is, so it has no health reading for it.".to_string()]);
    // Over two drives it is not known which one the line means.
    put(d.path(), "sda/size", "1\n");
    put(d.path(), "dm-0/slaves/sda/x", "");
    let (f, missing) = drive_facts_in(&["dm-0".into()], "", &[drive("/dev/nvme0n1", Health::Healthy)], home, d.path());
    assert_eq!(f[0].health_ok, None);
    assert!(missing.iter().any(|m| m.contains("cannot tell which drive")), "{missing:?}");
}

// ---- verdict rules ----

fn t_of(times: &[i64], now: i64, boot: i64) -> Timing {
    let us: Vec<i64> = times.iter().map(|s| s * 1_000_000).collect();
    timing(&us, now, boot)
}

#[test]
fn settle_rules() {
    let none = FindingFacts::default();
    let usb = fam("usb_overcurrent");
    let times: Vec<i64> = twelve().iter().map(|u| u / 1_000_000).collect();
    assert_eq!(settle(usb, &t_of(&times, at(18, 0, 0), 0), &none), Verdict::Look);
    assert_eq!(settle(usb, &t_of(&times, at(17, 35, 0), 0), &none), Verdict::Attention);
    // The firewall never rises above harmless, however much it is happening.
    let now = at(18, 0, 0);
    let storm: Vec<i64> = (0..40).map(|i| now - 60 - i * 30).collect();
    let t = t_of(&storm, now, 0);
    assert!(t.recent && t.rising);
    assert_eq!(settle(fam("firewall_block"), &t, &none), Verdict::Harmless);
    // A flapping link is harmless once, worth a look when repeated (five times, or two bursts).
    let flap = fam("net_flap");
    let six: Vec<i64> = (0..6).map(|i| now - 5 * 3600 + i * 60).collect();
    assert_eq!(settle(flap, &t_of(&six, now, 0), &none), Verdict::Look);
    assert_eq!(settle(flap, &t_of(&[now - 5 * 3600], now, 0), &none), Verdict::Harmless);
    assert_eq!(settle(flap, &t_of(&[now - 5 * 3600, now - 3 * 3600], now, 0), &none), Verdict::Look, "two bursts");
    // Start-up oddities: harmless in the first five minutes, worth a look when they come later.
    let boot = at(1, 0, 0);
    let fw = fam("boot_firmware");
    assert_eq!(settle(fw, &t_of(&[boot + 5, boot + 20, boot + 120], boot + 3000, boot), &none), Verdict::Harmless);
    assert_eq!(settle(fw, &t_of(&[boot + 7200], boot + 7260, boot), &none), Verdict::Look);
    assert_eq!(settle(fw, &t_of(&[boot + 5], boot + 60, boot), &none), Verdict::Harmless, "just booted: recent, but start-up only");
    // Once, hours ago: one step down to the floor; a data-loss family stays put.
    let long_ago = t_of(&[now - 5 * 3600], now, 0);
    assert_eq!(settle(fam("thermal_throttle"), &long_ago, &none), Verdict::Look, "held at its floor");
    assert_eq!(settle(fw, &t_of(&[boot + 7200], boot + 7200 + 5 * 3600, boot), &none), Verdict::Harmless, "after start-up, but once and long ago");
    assert_eq!(settle(fam("fs_error"), &long_ago, &none), Verdict::Attention);
    assert_eq!(settle(fam("disk_full"), &long_ago, &none), Verdict::Attention);
    // A drive that is not healthy lifts what it can.
    let bad = FindingFacts { drives: vec![DriveFacts { device: "/dev/sda".into(), health_ok: Some(false), ..Default::default() }], ..Default::default() };
    let good = FindingFacts { drives: vec![DriveFacts { device: "/dev/sda".into(), health_ok: Some(true), ..Default::default() }], ..Default::default() };
    assert_eq!(settle(fam("oom"), &long_ago, &bad), Verdict::Attention);
    assert_eq!(settle(fam("oom"), &t_of(&[now - 5 * 3600, now - 4 * 3600], now, 0), &good), Verdict::Look);
    assert_eq!(settle(fam("firewall_block"), &long_ago, &bad), Verdict::Harmless, "a ceiling is a ceiling");
}

#[test]
fn every_flag_in_the_catalogue_is_honoured() {
    // startup_only and raise_when_repeated are used by exactly the families whose rules the settle tests exercise.
    let startup: Vec<&str> = FAMILIES.iter().filter(|f| f.startup_only).map(|f| f.id).collect();
    let repeated: Vec<&str> = FAMILIES.iter().filter(|f| f.raise_when_repeated).map(|f| f.id).collect();
    assert!(startup.contains(&"boot_firmware") && repeated.contains(&"net_flap"));
    // Behaviour: every start-up-only family that repeats long after start-up in the same boot is lifted one step
    // (unless its ceiling forbids it), and just-booted noise is not; every repeat family reaches "look" by count.
    let boot = at(1, 0, 0);
    let now = boot + 6 * 3600;
    for id in startup {
        let f = fam(id);
        let early = settle(f, &t_of(&[boot + 5, boot + 40], boot + 3000, boot), &FindingFacts::default());
        let late = settle(f, &t_of(&[boot + 5, boot + 3 * 3600, boot + 5 * 3600], now, boot), &FindingFacts::default());
        assert_eq!(early, f.verdict.max(f.floor).min(f.ceiling), "{id}");
        assert!(late > early || early == f.ceiling, "{id}: late {late:?} early {early:?}");
    }
    for id in repeated {
        let f = fam(id);
        let many: Vec<i64> = (0..6).map(|i| now - 5 * 3600 + i * 60).collect();
        assert!(settle(f, &t_of(&many, now, boot), &FindingFacts::default()) >= Verdict::Look, "{id}");
    }
    for f in FAMILIES.iter().filter(|f| f.data_loss) {
        assert_eq!(f.floor, Verdict::Attention, "{}", f.id);
    }
}

// ---- programs, services, the card ----

#[test]
fn program_facts_accept_only_clean_names() {
    let core = group("systemd-coredump", "Process <n> (example-app) of user <n> dumped core.", &["Process 4242 (example-app) of user 1000 dumped core."], &[]);
    let crash = Crash { id: "1-2".into(), time_s: 1, exe: "/usr/bin/example-app".into(), signal: "SIGSEGV".into() };
    let (programs, crashed, units) = program_facts(&[core], std::slice::from_ref(&crash), &[]);
    assert_eq!((programs, crashed, units), (vec!["example-app".to_string()], vec!["example-app".to_string()], vec![]));
    let evil = group("systemd-coredump", "x", &["Process 4242 (rm -rf ~) of user 1000 dumped core.", "traps: $(reboot)[12] general protection fault"], &[]);
    let (programs, crashed, _) = program_facts(&[evil], &[crash], &[]);
    assert!(programs.is_empty() && crashed.is_empty(), "{programs:?}");
    let seg = group("kernel", "x", &["example-app[4242]: segfault at 0 ip 0 sp 0 error 4"], &[]);
    assert_eq!(program_facts(&[seg], &[], &[]).0, vec!["example-app".to_string()]);

    let failed = vec![
        FailedUnit { name: "other.service".into(), scope: "system".into(), description: "Other".into(), past: None },
        FailedUnit { name: "example-sync.service".into(), scope: "user".into(), description: "Example Sync".into(), past: None },
    ];
    let line = group("systemd", "x", &["example-sync.service: Failed with result 'exit-code'."], &[]);
    assert_eq!(program_facts(&[line], &[], &failed).2, vec![("example-sync.service".to_string(), true)]);
    let by_description = group("systemd", "x", &["Failed to start Example Sync."], &[]);
    assert_eq!(program_facts(&[by_description], &[], &failed).2, vec![("example-sync.service".to_string(), true)]);
    let bad = group("systemd", "x", &["x; reboot.service: Failed with result 'exit-code'."], &[]);
    assert!(program_facts(&[bad], &[], &failed).2.is_empty());
}

#[test]
fn the_findings_own_service_comes_first() {
    let failed = vec![
        FailedUnit { name: "other.service".into(), scope: "system".into(), description: "Other".into(), past: None },
        FailedUnit { name: "example-sync.service".into(), scope: "user".into(), description: "Example Sync".into(), past: None },
    ];
    let src = FactSources { usb_root: "/nonexistent".into(), mountinfo: String::new(), drives: vec![], crashes: vec![], failed, home: "/home/maren".into(), block_root: "/nonexistent".into() };
    let g = group("systemd", "x", &["example-sync.service: Failed with result 'exit-code'."], &[]);
    let facts = src.facts_for(fam("service_failed"), &[g]);
    assert_eq!(facts.units, vec![("example-sync.service".to_string(), true)]);
    // Nothing named: the card says which detail is missing, and the steps say it too.
    let facts = src.facts_for(fam("service_failed"), &[group("systemd", "x", &["Something else"], &[])]);
    assert!(facts.units.is_empty() && facts.missing.iter().any(|m| m.contains("which service")));
    let card = build_card(Some(fam("service_failed")), &[], &facts, Some(Verdict::Look), String::new());
    assert!(card.steps.iter().any(|s| s.kind == "by_hand" && s.label.contains("could not find")));
    let facts = src.facts_for(fam("crash"), &[group("kernel", "x", &["no name here"], &[])]);
    assert!(facts.missing.iter().any(|m| m.contains("which program")));
}

#[test]
fn the_gpu_steps_follow_the_driver_the_line_named() {
    let src = FactSources { usb_root: "/nonexistent".into(), mountinfo: String::new(), drives: vec![], crashes: vec![], failed: vec![], home: "/home/maren".into(), block_root: "/nonexistent".into() };
    let nv = group("kernel", "x", &["NVRM: Xid (PCI:0000:01:00): 79, pid=1234, GPU has fallen off the bus."], &[]);
    let amd = group("kernel", "x", &["amdgpu 0000:03:00.0: amdgpu: GPU reset begin!"], &[]);
    let commands = |g: &GroupDetail| -> Vec<String> {
        let facts = src.facts_for(fam("gpu_reset"), std::slice::from_ref(g));
        (fam("gpu_reset").steps)(&facts).into_iter().filter_map(|s| if let Step::CopyCommand { text, .. } = s { Some(text) } else { None }).collect()
    };
    assert_eq!(commands(&nv), vec!["nvidia-smi --query-gpu=driver_version --format=csv,noheader"]);
    assert_eq!(commands(&amd), vec!["uname -r"]);
    assert_eq!(commands(&group("kernel", "x", &["unknown"], &[])).len(), 2);
}

#[test]
fn the_card_for_an_unknown_message_does_not_guess() {
    let g = group("example-tool", "QVariant::load: unknown user type with name effects).", &["QVariant::load: unknown user type with name effects)."], &[]);
    assert!(family_of("example-tool", &normalize("QVariant::load: unknown user type with name effects).")).is_none());
    let card = build_card(None, &[g], &FindingFacts::default(), None, "once, at 10:00".into());
    assert_eq!(card.title, "A message Lunaris does not know");
    assert_eq!(card.verdict, None);
    assert!(card.what.contains("does not guess") && !card.can_ignore);
    // Only what is known: no "probably nothing".
    assert!(!card.impact.contains("probably"), "{}", card.impact);
    assert_eq!(card.impact, "Lunaris cannot say whether it matters. The lines below are what to look up.");
    assert_eq!(card.samples.len(), 1);
    assert_eq!(card.timing, "once, at 10:00");
}

#[test]
fn can_ignore_only_for_a_built_in_harmless_verdict() {
    let none = FindingFacts::default();
    let sched = build_card(Some(fam("sched_attrs")), &[], &none, Some(Verdict::Harmless), String::new());
    assert!(sched.can_ignore);
    assert!(sched.impact.starts_with("A priority request was refused"), "the reason comes first: {}", sched.impact);
    assert!(!build_card(Some(fam("sched_attrs")), &[], &none, Some(Verdict::Look), String::new()).can_ignore);
    assert!(!build_card(None, &[], &none, Some(Verdict::Harmless), String::new()).can_ignore, "a remembered answer is not a built-in verdict");
    for f in FAMILIES.iter().filter(|f| f.data_loss) {
        assert!(!build_card(Some(f), &[], &none, Some(Verdict::Harmless), String::new()).can_ignore, "{}", f.id);
    }
    // A message that can grow to "needs attention" is never offered for ignoring, even at its quietest: the ignore
    // would hide its later, serious repeats too.
    for f in FAMILIES.iter().filter(|f| f.ceiling == Verdict::Attention) {
        assert!(!build_card(Some(f), &[], &none, Some(Verdict::Harmless), String::new()).can_ignore, "{}", f.id);
    }
}

#[test]
fn a_usb_reset_once_long_ago_stays_worth_a_look() {
    // Review I1: one reset more than an hour ago used to settle at Harmless and offer "Ignore this message".
    let none = FindingFacts::default();
    let f = fam("usb_unstable");
    let t = t_of(&[at(9, 0, 0)], at(18, 0, 0), 0);
    assert_eq!(settle(f, &t, &none), Verdict::Look);
    assert!(!build_card(Some(f), &[], &none, Some(settle(f, &t, &none)), String::new()).can_ignore);
    let th = fam("thermal_throttle");
    assert_eq!(settle(th, &t, &none), Verdict::Look, "the spec gives slow-downs Worth a look, no harmless level");
}

#[test]
fn with_timeout_applies_the_limit() {
    let fake = FakeRunner::new().hang(&["coredumpctl"]);
    let limited = WithTimeout { inner: &fake, limit: Duration::from_millis(50) };
    let start = Instant::now();
    assert!(crate::crashes::list_crashes(&limited).is_empty());
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    assert_eq!(fake.calls().len(), 1, "it went through run_with");
}

#[test]
fn a_start_up_message_repeating_late_in_the_same_boot_is_lifted() {
    let boot = at(1, 0, 0);
    let fw = fam("boot_firmware");
    // Early noise, then the same message again hours later in this boot, seen right now.
    let t = t_of(&[boot + 5, boot + 6 * 3600], boot + 6 * 3600 + 30, boot);
    assert!(t.recent && t.after_startup && t.bursts.len() == 2);
    assert_eq!(settle(fw, &t, &FindingFacts::default()), Verdict::Look);
}

#[test]
fn local_time_follows_a_non_zero_offset_and_midnight() {
    let plus1 = |_: i64| 3600;
    // 23:58 and 00:02 local (UTC+1): a burst that crosses local midnight.
    let a = at(22, 58, 0);
    let b = at(23, 2, 0);
    let now = b + 700;
    let t = timing(&[a * 1_000_000, b * 1_000_000], now, 0);
    assert_eq!(t.bursts.len(), 1, "four minutes apart is one burst across midnight");
    let line = timing_line(&t, now, &plus1);
    assert_eq!(line, "one burst since 10 Dec: 10 Dec 23:58\u{2013}00:02; quiet since 00:02");
    // Same instants, clock at UTC: both on the 10th, so "today" with no dates.
    assert_eq!(timing_line(&t, now, &off0), "one burst today: 22:58\u{2013}23:02; quiet since 23:02");
}

#[test]
fn real_sysfs_layout_entries_are_links_and_peer_goes_through_another_bus() {
    let d = tempfile::tempdir().unwrap();
    let dev = d.path().join("devices/pci0/usb6");
    let dev7 = d.path().join("devices/pci0/usb7");
    let root = d.path().join("bus/usb/devices");
    std::fs::create_dir_all(&root).unwrap();
    let h6 = dev.join("6-4");
    let h7 = dev7.join("7-4");
    put(&h6, "6-4:1.0/6-4-port2/over_current_count", "988\n");
    put(&h7, "7-4:1.0/7-4-port2/over_current_count", "0\n");
    put(&h6, "6-4.1/product", "Example Webcam");
    // Real layout: from the port folder up through 6-4:1.0, 6-4, usb6 to the controller, then down through usb7.
    symlink("../../../../usb7/7-4/7-4:1.0/7-4-port2", h6.join("6-4:1.0/6-4-port2/peer")).unwrap();
    for (name, target) in [("6-4", h6.clone()), ("7-4", h7.clone()), ("6-4.1", h6.join("6-4.1"))] {
        symlink(target, root.join(name)).unwrap();
    }
    let (u, missing) = usb_facts(&root, &two_ports());
    assert_eq!(u.one_hub_pairs, vec![("6-4-port2".to_string(), "7-4-port2".to_string())], "{missing:?}");
    assert_eq!(u.ports[0].over_current_count, Some(988));
    assert_eq!(u.neighbours, vec!["Example Webcam".to_string()]);
}

#[test]
fn a_mapped_volume_finds_its_mount_and_a_missing_hub_says_so() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "dm-0/dm/name", "cryptroot\n");
    let info = "50 1 254:0 / /data rw - ext4 /dev/mapper/cryptroot rw\n";
    let (f, missing) = drive_facts_in(&["dm-0".into()], info, &[], Path::new("/home/maren"), d.path());
    assert_eq!(f[0].mount.as_deref(), Some("/data"));
    assert!(!missing.iter().any(|m| m.contains("mounted")), "{missing:?}");
    // A name file with odd characters is not trusted.
    put(d.path(), "dm-1/dm/name", "a b\n");
    assert!(drive_facts_in(&["dm-1".into()], info, &[], Path::new("/home/maren"), d.path()).0[0].mount.is_none());
    // No hub folder at all: what is plugged in is named as unknown.
    let empty = tempfile::tempdir().unwrap();
    let (_, missing) = usb_facts(empty.path(), &[("6-4-port2".into(), 1)]);
    assert!(missing.iter().any(|m| m.contains("what is plugged into 6-4-port2")), "{missing:?}");
}

#[test]
fn a_service_not_on_the_failed_list_says_its_scope_is_unknown() {
    let src = FactSources { usb_root: "/nonexistent".into(), mountinfo: String::new(), drives: vec![], crashes: vec![], failed: vec![], home: "/home/maren".into(), block_root: "/nonexistent".into() };
    let g = group("systemd", "x", &["example-sync.service: Failed with result 'exit-code'."], &[]);
    let facts = src.facts_for(fam("service_failed"), &[g]);
    assert_eq!(facts.units, vec![("example-sync.service".to_string(), false)]);
    assert!(facts.missing.iter().any(|m| m.contains("your own service or the system's")), "{:?}", facts.missing);
}

#[test]
fn a_service_is_judged_by_how_often_it_failed_not_by_how_long_ago() {
    let f = fam("service_failed");
    let now = at(18, 0, 0);
    let group = |norm: &str, count: u64| GroupDetail { count, ..group("systemd", norm, &[norm], &[]) };
    let judge = |groups: &[GroupDetail], age_s: i64, lines: i64| {
        let facts = FactSources { usb_root: "/nonexistent".into(), mountinfo: String::new(), drives: Vec::new(), crashes: Vec::new(), failed: Vec::new(), home: "/home/maren".into(), block_root: "/nonexistent".into() }.facts_for(f, groups);
        let t = t_of(&(0..lines).map(|i| now - age_s - i).collect::<Vec<_>>(), now, 0);
        (facts.failures, settle(f, &t, &facts))
    };
    // One failure writes several lines: worth a look a minute later, twenty minutes later and hours later.
    let once = [group("example-sync.service: Main process exited, code=exited, status=<n>/FAILURE", 1), group("example-sync.service: Failed with result 'exit-code'.", 1), group("Failed to start example-sync.service - Example sync job.", 1)];
    for age in [5, 60, 20 * 60, 5 * 3600] {
        assert_eq!(judge(&once, age, 3), (Some(1), Verdict::Look), "{age} s ago");
    }
    // The second failure needs attention at once, and still does hours later.
    let twice = [group("example-sync.service: Failed with result 'exit-code'.", 1), group("example-sync.service: Failed with result 'signal'.", 1)];
    for age in [5, 20 * 60, 5 * 3600] {
        assert_eq!(judge(&twice, age, 2), (Some(2), Verdict::Attention), "{age} s ago");
    }
    // Two services that failed once each did not fail again and again.
    let two = [group("example-sync.service: Failed with result 'exit-code'.", 1), group("example-daemon.service: Failed with result 'timeout'.", 1)];
    assert_eq!(judge(&two, 5, 2), (Some(1), Verdict::Look));
    // Each other way a repeated failure is told.
    for (norm, count) in [("Failed to start example-sync.service - Example sync job.", 2), ("example-sync.service: Scheduled restart job, restart counter is at <n>.", 3), ("example-sync.service: start operation timed out. Terminating.", 2)] {
        assert_eq!(judge(&[group(norm, count)], 5 * 3600, 1).1, Verdict::Attention, "{norm}");
    }
    // Held back by the system's own limit: how often it failed before that is not known, so no number is given.
    for norm in ["example-sync.service: Start request repeated too quickly.", "example-sync.path: Failed with result 'unit-start-limit-hit'."] {
        let (failures, verdict) = judge(&[group(norm, 1)], 5 * 3600, 1);
        assert!(verdict == Verdict::Attention && failures.is_none_or(|n| n < 2), "{norm}: {failures:?} {verdict:?}");
    }
    let held = FindingFacts { failures: Some(1), held_back: true, ..Default::default() };
    let card = build_card(Some(f), &[], &held, Some(Verdict::Attention), String::new());
    assert!(card.facts.iter().any(|l| l.contains("too often in a short time")) && !card.facts.iter().any(|l| l.contains("failed 1")), "{:?}", card.facts);
    // The card says how often.
    let facts = FindingFacts { failures: Some(3), units: vec![("example-sync.service".into(), true)], ..Default::default() };
    let card = build_card(Some(f), &[], &facts, Some(Verdict::Attention), String::new());
    assert!(card.facts.iter().any(|l| l == "It failed 3 times."), "{:?}", card.facts);
    // Nothing countable: judged like any other message.
    assert_eq!(settle(f, &t_of(&[now - 5 * 3600], now, 0), &FindingFacts::default()), Verdict::Look);
}
