use super::*;
use crate::runner::FakeRunner;
use serde_json::json;

const SALT: &str = "test-salt";

fn blk(name: &str) -> Block {
    Block { path: format!("{BLOCK_PREFIX}{name}"), drive: Some(format!("/org/freedesktop/UDisks2/drives/Disk_{name}")), device: format!("/dev/{name}"), usage: "filesystem".into(), fs_type: "ext4".into(), size_bytes: 500_000_000_000, has_filesystem: true, drive_model: "Test Disk".into(), ..Block::default() }
}

fn mounted(name: &str, at: &[&str]) -> Block {
    Block { mount_points: at.iter().map(|s| s.to_string()).collect(), ..blk(name) }
}

fn no_fstab() -> Fstab {
    Fstab::readable(BTreeSet::new())
}

fn id_of(name: &str) -> String {
    block_id(&format!("{BLOCK_PREFIX}{name}"), SALT)
}

// ---- what is offered for each kind of device ----

#[test]
fn what_is_offered_for_each_kind_of_device() {
    let root = Block { device: "/dev/dm-0".into(), ..mounted("dm_2d0", &["/", "/home", "/srv", "/var/log"]) };
    let locked = Block { usage: "crypto".into(), fs_type: "crypto_LUKS".into(), has_filesystem: false, ..blk("sdc1") };
    let unlocked_backing = Block { usage: "crypto".into(), fs_type: "crypto_LUKS".into(), has_filesystem: false, ..blk("nvme0n1p2") };
    let unlocked_view = Block { crypto_backing: Some(unlocked_backing.path.clone()), ..mounted("dm_2d1", &[]) };
    let fstab_cfg = Block { fstab: true, ..mounted("sdb1", &["/mnt/games"]) };
    let all = vec![root.clone(), locked.clone(), unlocked_backing.clone(), unlocked_view.clone(), fstab_cfg.clone()];
    let fs = no_fstab();
    let o = |b: &Block| offer(b, &all, &fs);

    // (name, block, expected)
    let table: Vec<(&str, Block, Option<Kind>)> = vec![
        ("unmounted ext4", blk("sda1"), Some(Kind::Mount)),
        ("unmounted ntfs with a label", Block { fs_type: "ntfs".into(), label: "Games".into(), ..blk("sda2") }, Some(Kind::Mount)),
        ("unmounted usb stick (vfat)", Block { fs_type: "vfat".into(), ..blk("sdd1") }, Some(Kind::Mount)),
        ("hidden by the service", Block { hint_ignore: true, ..blk("sda3") }, None),
        ("swap object", Block { is_swap: true, usage: "other".into(), fs_type: "swap".into(), has_filesystem: false, ..blk("zram0") }, None),
        ("swap by type", Block { fs_type: "swap".into(), ..blk("sda4") }, None),
        ("a RAID or LVM member by usage", Block { usage: "raid".into(), fs_type: "LVM2_member".into(), has_filesystem: false, ..blk("sda5") }, None),
        ("a member of a RAID set", Block { md_member: true, ..blk("sda6") }, None),
        ("a whole disk with a partition table", Block { usage: String::new(), fs_type: String::new(), has_filesystem: false, ..blk("sde") }, None),
        ("a filesystem the service cannot mount (no filesystem interface)", Block { has_filesystem: false, ..blk("sda7") }, None),
        ("something else (usage other)", Block { usage: "other".into(), ..blk("sda8") }, None),
        ("an object path of another shape", Block { path: "/org/freedesktop/UDisks2/drives/X".into(), ..blk("sda9") }, None),
        ("an encrypted container, locked", locked.clone(), Some(Kind::Encrypted)),
        ("an encrypted container, already unlocked", unlocked_backing.clone(), None),
        ("the unlocked view, unmounted", unlocked_view.clone(), Some(Kind::Mount)),
        ("a hidden encrypted container", Block { hint_ignore: true, ..locked.clone() }, None),
        ("mounted by the owner", mounted("sdf1", &["/run/media/someone/DATA"]), Some(Kind::Unmount)),
        ("a data drive mounted below a home folder is the system's", mounted("sdf2", &["/home/someone/games"]), Some(Kind::System)),
        ("mounted and in the system's table (service entry)", fstab_cfg.clone(), Some(Kind::Startup)),
        ("the running system's drive", root.clone(), Some(Kind::System)),
    ];
    for (name, b, want) in table {
        assert_eq!(o(&b), want, "{name}");
    }
}

#[test]
fn a_mount_folder_named_in_the_system_table_is_start_up_even_without_a_service_entry() {
    let b = mounted("sdb1", &["/mnt/games"]);
    let mut dirs = BTreeSet::new();
    dirs.insert("/mnt/games".to_string());
    assert_eq!(offer(&b, std::slice::from_ref(&b), &Fstab::readable(dirs)), Some(Kind::Startup));
    assert_eq!(offer(&b, std::slice::from_ref(&b), &no_fstab()), Some(Kind::Unmount));
    assert_eq!(fstab_from("# c\nUUID=1 / btrfs defaults 0 0\n\n/dev/sdb1 /mnt/my\\040games ext4 nofail 0 2\n").dirs, ["/", "/mnt/my games"].iter().map(|s| s.to_string()).collect());
}

#[test]
fn every_system_mount_is_never_unmountable() {
    for m in ["/", "/boot", "/boot/efi", "/home", "/usr", "/var", "/nix", "/var/log", "/var/cache", "/usr/local", "/nix/store", "/boot/loader"] {
        let b = mounted("sdq1", &[m]);
        assert_eq!(offer(&b, std::slice::from_ref(&b), &no_fstab()), Some(Kind::System), "{m}");
        // Also when it is only one of several mounts of the drive.
        let b = mounted("sdq1", &["/run/media/x/y", m]);
        assert_eq!(offer(&b, std::slice::from_ref(&b), &no_fstab()), Some(Kind::System), "{m} as a second mount");
    }
}

#[test]
fn everything_mounted_from_the_drive_that_holds_the_root_is_system() {
    let root = Block { device: "/dev/dm-0".into(), ..mounted("dm_2d0", &["/"]) };
    // Another object for the same device (a subvolume mount listed under its own object) and an odd folder.
    let sub = Block { device: "/dev/dm-0".into(), ..mounted("dm_2d0b", &["/srv/data"]) };
    let other = mounted("sdz1", &["/mnt/other"]);
    let all = vec![root.clone(), sub.clone(), other.clone()];
    assert_eq!(offer(&sub, &all, &no_fstab()), Some(Kind::System));
    assert_eq!(offer(&other, &all, &no_fstab()), Some(Kind::Unmount), "a different drive is not the root's");
    // The root block with only odd mounts listed first is still the root's.
    let one = Block { device: "/dev/dm-0".into(), ..mounted("dm_2d0", &["/srv/a", "/"]) };
    assert_eq!(offer(&one, std::slice::from_ref(&one), &no_fstab()), Some(Kind::System));
}

// ---- a fake bus ----

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Ok,
    Refuse,
    Busy,
    Break,
}

struct FakeBus {
    gate: PromptGate,
    blocks: Mutex<Option<Vec<Block>>>,
    fstab: Fstab,
    answer: Answer,
    calls: Mutex<Vec<String>>,
    held_during_call: Mutex<Vec<bool>>,
}

impl FakeBus {
    fn new(gate: &PromptGate, blocks: Vec<Block>) -> FakeBus {
        FakeBus { gate: gate.clone(), blocks: Mutex::new(Some(blocks)), fstab: no_fstab(), answer: Answer::Ok, calls: Mutex::new(vec![]), held_during_call: Mutex::new(vec![]) }
    }
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    fn changes(&self) -> Vec<String> {
        self.calls().into_iter().filter(|c| c.starts_with("mount ") || c.starts_with("unmount ")).collect()
    }
    fn held(&self) -> bool {
        self.gate.busy() == Some(gate::MOUNTING) && self.gate.close_if_free() == Err(gate::MOUNTING)
    }
}

impl MountBus for FakeBus {
    fn blocks(&self) -> Option<Vec<Block>> {
        self.calls.lock().unwrap().push("blocks".into());
        self.blocks.lock().unwrap().clone()
    }
    fn fstab(&self) -> Fstab {
        self.fstab.clone()
    }
    fn mount(&self, p: &str) -> Result<String, BusError> {
        self.calls.lock().unwrap().push(format!("mount {p}"));
        self.held_during_call.lock().unwrap().push(self.held());
        match self.answer {
            Answer::Ok => Ok("/run/media/someone/DATA".into()),
            Answer::Refuse => Err(BusError::Refused),
            Answer::Busy => Err(BusError::Failed("Error mounting: already mounted at /x".into())),
            Answer::Break => Err(BusError::Failed("wrong fs type, bad superblock".into())),
        }
    }
    fn unmount(&self, p: &str) -> Result<(), BusError> {
        self.calls.lock().unwrap().push(format!("unmount {p}"));
        self.held_during_call.lock().unwrap().push(self.held());
        match self.answer {
            Answer::Ok => Ok(()),
            Answer::Refuse => Err(BusError::Refused),
            Answer::Busy => Err(BusError::Failed("Error unmounting /dev/sdf1: target is busy".into())),
            Answer::Break => Err(BusError::Failed("Input/output error".into())),
        }
    }
}

fn setup(blocks: Vec<Block>, answer: Answer) -> (tempfile::TempDir, PromptGate, Arc<FakeBus>, Mounting) {
    let d = tempfile::tempdir().unwrap();
    let gate = PromptGate::new();
    let mut bus = FakeBus::new(&gate, blocks);
    bus.answer = answer;
    let bus = Arc::new(bus);
    let m = Mounting::new(gate.clone(), bus.clone(), Paths::under(d.path()), SALT.into());
    (d, gate, bus, m)
}

fn log_lines(d: &tempfile::TempDir) -> Vec<ActionEntry> {
    std::fs::read_to_string(actionlog::log_path(&Paths::under(d.path()))).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn usb() -> Block {
    Block { label: "STICK".into(), fs_type: "vfat".into(), ..blk("sdd1") }
}

// ---- the list ----

#[test]
fn the_list_shows_what_the_window_may_show_and_nothing_with_a_path() {
    let root = Block { device: "/dev/dm-0".into(), ..mounted("dm_2d0", &["/", "/home"]) };
    let blocks = vec![usb(), mounted("sdf1", &["/run/media/someone/DATA"]), Block { usage: "crypto".into(), fs_type: "crypto_LUKS".into(), has_filesystem: false, ..blk("sdc1") }, Block { fstab: true, ..mounted("sdb1", &["/mnt/games"]) }, root];
    let (_d, _g, _bus, m) = setup(blocks, Answer::Ok);
    let l = m.list();
    let kinds: Vec<Kind> = l.rows.iter().map(|r| r.kind).collect();
    assert_eq!(kinds.len(), 4, "the system's own drive is not listed: {l:?}");
    assert!(kinds.contains(&Kind::Mount) && kinds.contains(&Kind::Unmount) && kinds.contains(&Kind::Encrypted) && kinds.contains(&Kind::Startup));
    let stick = l.rows.iter().find(|r| r.title == "STICK").unwrap();
    assert_eq!((stick.drive.as_str(), stick.size_bytes, stick.id.len()), ("Test Disk", 500_000_000_000, 10));
    let enc = l.rows.iter().find(|r| r.kind == Kind::Encrypted).unwrap();
    assert_eq!(enc.note, "Encrypted \u{2014} unlock it with your file manager first");
    assert_eq!(l.rows.iter().find(|r| r.kind == Kind::Startup).unwrap().note, "Mounted by the system at start-up");
    // Nothing the window gets holds an object path or a device file.
    let json = serde_json::to_string(&l).unwrap();
    assert!(!json.contains("UDisks2") && !json.contains("/dev/"), "{json}");
    // A title falls back to the kind of filesystem.
    assert!(l.rows.iter().any(|r| r.title == "EXT4 partition"), "{l:?}");
}

#[test]
fn a_service_that_does_not_answer_gives_an_empty_list_and_a_busy_gate_is_reported() {
    let (_d, gate, bus, m) = setup(vec![usb()], Answer::Ok);
    *bus.blocks.lock().unwrap() = None;
    assert!(m.list().rows.is_empty());
    let _held = gate.try_begin(gate::SCAN).unwrap();
    assert!(m.list().busy.unwrap().contains("scan"));
}

// ---- mounting ----

#[test]
fn mounting_takes_the_gate_first_holds_it_during_the_call_and_logs_it() {
    let (d, gate, bus, m) = setup(vec![usb()], Answer::Ok);
    m.list();
    let o = m.mount(&id_of("sdd1"), 1000);
    assert_eq!(o.state, "mounted");
    assert!(o.text.contains("/run/media/someone/DATA"), "{o:?}");
    assert_eq!(bus.changes(), vec![format!("mount {BLOCK_PREFIX}sdd1")]);
    assert_eq!(*bus.held_during_call.lock().unwrap(), vec![true], "the gate was held while the call ran");
    assert_eq!(gate.busy(), None, "and let go after");
    let log = log_lines(&d);
    assert_eq!(log.len(), 2, "the attempt, then the result: {log:?}");
    assert!(log.iter().all(|e| e.action == "mount" && e.target == "STICK"));
    assert!(log[0].ok && log[1].ok && log[1].message.starts_with("Mounted"));
}

#[test]
fn a_busy_gate_means_no_call_of_any_kind() {
    let (d, gate, bus, m) = setup(vec![usb()], Answer::Ok);
    m.list();
    let before = bus.calls().len();
    let held = gate.try_begin(gate::SELFTEST).unwrap();
    let o = m.mount(&id_of("sdd1"), 1);
    assert_eq!(o.state, "busy");
    assert!(o.text.contains("self-test"), "{o:?}");
    assert_eq!(bus.calls().len(), before, "not even a read");
    let log = log_lines(&d);
    assert_eq!(log.len(), 1, "the refused click is written down: {log:?}");
    assert!(!log[0].ok && log[0].target.starts_with("STICK") && log[0].message.contains("self-test"), "{log:?}");
    drop(held);
    // Once quit was asked for, nothing starts either.
    gate.set_closing();
    assert_eq!(m.mount(&id_of("sdd1"), 1).state, "closing");
    assert_eq!(bus.calls().len(), before);
}

#[test]
fn a_refusal_ends_with_one_plain_line_and_no_second_call() {
    let (d, gate, bus, m) = setup(vec![usb()], Answer::Refuse);
    m.list();
    let o = m.mount(&id_of("sdd1"), 5);
    assert_eq!(o.state, "refused");
    assert_eq!(o.text, REFUSED_TEXT);
    assert_eq!(bus.changes().len(), 1, "asked once");
    assert_eq!(gate.busy(), None);
    let log = log_lines(&d);
    assert!(log.last().unwrap().message.starts_with("Refused") && !log.last().unwrap().ok, "{log:?}");
}

#[test]
fn a_failed_mount_says_why_in_the_drive_services_words() {
    let (d, _g, bus, m) = setup(vec![usb()], Answer::Break);
    m.list();
    let o = m.mount(&id_of("sdd1"), 5);
    assert_eq!(o.state, "failed");
    assert!(o.text.contains("wrong fs type"), "{o:?}");
    assert_eq!(bus.changes().len(), 1);
    assert!(!log_lines(&d).last().unwrap().ok);
}

#[test]
fn an_encrypted_container_and_a_mounted_filesystem_are_not_mounted_again() {
    let enc = Block { usage: "crypto".into(), fs_type: "crypto_LUKS".into(), has_filesystem: false, ..blk("sdc1") };
    let (_d, _g, bus, m) = setup(vec![enc, mounted("sdf1", &["/run/media/someone/DATA"])], Answer::Ok);
    m.list();
    assert_eq!(m.mount(&id_of("sdc1"), 1).state, "locked");
    assert_eq!(m.mount(&id_of("sdf1"), 1).state, "mounted");
    assert!(bus.changes().is_empty());
}

// ---- unmounting ----

#[test]
fn unmounting_an_owner_mount_works_and_is_logged() {
    let (d, _g, bus, m) = setup(vec![mounted("sdf1", &["/run/media/someone/DATA"])], Answer::Ok);
    m.list();
    let o = m.unmount(&id_of("sdf1"), 9);
    assert_eq!(o.state, "unmounted");
    assert_eq!(bus.changes(), vec![format!("unmount {BLOCK_PREFIX}sdf1")]);
    assert_eq!(*bus.held_during_call.lock().unwrap(), vec![true]);
    let log = log_lines(&d);
    assert_eq!(log.len(), 2);
    assert!(log.iter().all(|e| e.action == "unmount"));
}

#[test]
fn a_busy_drive_gives_the_plain_something_is_using_it_line() {
    let (d, _g, bus, m) = setup(vec![mounted("sdf1", &["/run/media/someone/DATA"])], Answer::Busy);
    m.list();
    let o = m.unmount(&id_of("sdf1"), 9);
    assert_eq!(o.state, "in_use");
    assert_eq!(o.text, "Something is still using this drive. Close the programs or folders using it and try again.");
    assert_eq!(bus.changes().len(), 1, "no retry, no forcing");
    assert!(!log_lines(&d).last().unwrap().ok);
}

#[test]
fn every_deny_list_entry_is_refused_at_click_time_without_a_call() {
    for mp in ["/", "/boot", "/boot/efi", "/home", "/usr", "/var", "/nix"] {
        let (d, _g, bus, m) = setup(vec![mounted("sdq1", &[mp])], Answer::Ok);
        let l = m.list();
        assert!(l.rows.is_empty(), "{mp} is not listed");
        // Even with its id (the window cannot know it, but a forged or leaked one must still fail).
        let o = m.unmount(&id_of("sdq1"), 1);
        assert_eq!(o.state, "not_allowed", "{mp}: {o:?}");
        assert!(bus.changes().is_empty(), "{mp}");
        let log = log_lines(&d);
        assert_eq!(log.len(), 1, "{mp}: one refusal line");
        assert!(!log[0].ok && log[0].action == "unmount" && log[0].message.starts_with("Refused"), "{mp}: {log:?}");
    }
}

#[test]
fn everything_from_the_root_drive_and_every_fstab_entry_is_refused() {
    let root = Block { device: "/dev/dm-0".into(), ..mounted("dm_2d0", &["/", "/srv", "/var/log"]) };
    let subvol = Block { device: "/dev/dm-0".into(), ..mounted("dm_2d0b", &["/srv/data"]) };
    let fstab_entry = mounted("sdb1", &["/mnt/games"]);
    let (_d, gate, mut bus, _) = setup(vec![], Answer::Ok);
    {
        let b = Arc::get_mut(&mut bus).unwrap();
        *b.blocks.lock().unwrap() = Some(vec![root, subvol, fstab_entry]);
        b.fstab.dirs.insert("/mnt/games".into());
    }
    let d2 = tempfile::tempdir().unwrap();
    let m = Mounting::new(gate, bus.clone(), Paths::under(d2.path()), SALT.into());
    let l = m.list();
    assert_eq!(l.rows.len(), 1, "only the start-up entry is listed (as information)");
    assert_eq!(l.rows[0].kind, Kind::Startup);
    for name in ["dm_2d0", "dm_2d0b", "sdb1"] {
        let o = m.unmount(&id_of(name), 1);
        assert_eq!(o.state, "not_allowed", "{name}");
    }
    assert!(bus.changes().is_empty());
}

#[test]
fn a_swap_device_is_never_listed_and_never_acted_on() {
    let swap = Block { is_swap: true, usage: "other".into(), fs_type: "swap".into(), has_filesystem: false, ..blk("zram0") };
    let (_d, _g, bus, m) = setup(vec![swap], Answer::Ok);
    assert!(m.list().rows.is_empty());
    assert_eq!(m.unmount(&id_of("zram0"), 1).state, "gone");
    assert_eq!(m.mount(&id_of("zram0"), 1).state, "gone");
    assert!(bus.changes().is_empty());
}

// ---- stale and forged ids ----

#[test]
fn an_id_that_was_never_offered_is_refused_before_anything_is_asked() {
    let (_d, _g, bus, m) = setup(vec![usb()], Answer::Ok);
    // No list yet: nothing was issued.
    assert_eq!(m.mount(&id_of("sdd1"), 1).state, "gone");
    m.list();
    let calls = bus.calls().len();
    for forged in ["0123456789", "zzzzzzzzzz", "", "../../etc", "/org/freedesktop/UDisks2/block_devices/sdd1", "0123456789ab"] {
        assert_eq!(m.mount(forged, 1).state, "gone", "{forged:?}");
        assert_eq!(m.unmount(forged, 1).state, "gone", "{forged:?}");
    }
    assert_eq!(bus.calls().len(), calls, "not even a read");
    assert!(bus.changes().is_empty());
}

#[test]
fn an_id_for_a_drive_that_went_away_is_refused_by_the_fresh_list() {
    let (_d, gate, bus, m) = setup(vec![usb()], Answer::Ok);
    m.list();
    *bus.blocks.lock().unwrap() = Some(vec![]); // pulled out after the list
    let o = m.mount(&id_of("sdd1"), 1);
    assert_eq!(o.state, "gone");
    assert!(bus.changes().is_empty());
    assert_eq!(gate.busy(), None);
}

#[test]
fn what_changed_since_the_list_is_judged_on_the_fresh_state() {
    // Listed as unmounted, mounted by someone else since: a Mount click does nothing.
    let (_d, _g, bus, m) = setup(vec![usb()], Answer::Ok);
    m.list();
    *bus.blocks.lock().unwrap() = Some(vec![Block { mount_points: vec!["/run/media/someone/STICK".into()], ..usb() }]);
    assert_eq!(m.mount(&id_of("sdd1"), 1).state, "mounted");
    // Listed as unmountable, then became part of the system table: an Unmount click does nothing.
    let (_d2, _g2, bus2, m2) = setup(vec![mounted("sdf1", &["/run/media/someone/DATA"])], Answer::Ok);
    m2.list();
    *bus2.blocks.lock().unwrap() = Some(vec![mounted("sdf1", &["/boot"])]);
    assert_eq!(m2.unmount(&id_of("sdf1"), 1).state, "not_allowed");
    assert!(bus.changes().is_empty() && bus2.changes().is_empty());
}

#[test]
fn the_service_not_answering_changes_nothing() {
    let (_d, gate, bus, m) = setup(vec![usb()], Answer::Ok);
    m.list();
    *bus.blocks.lock().unwrap() = None;
    assert_eq!(m.mount(&id_of("sdd1"), 1).state, "failed");
    assert!(bus.changes().is_empty());
    assert_eq!(gate.busy(), None);
}

// ---- the real bus ----

fn argv_of(r: &FakeRunner) -> Vec<Vec<String>> {
    r.calls()
}

#[test]
fn the_real_bus_asks_with_empty_options_no_time_limit_and_never_force() {
    let r = Arc::new(FakeRunner::new().reply(&["/usr/bin/busctl"], 0, b"s \"/run/media/someone/DATA\"\n", b""));
    let bus = BusctlMountBus::new(r.clone());
    let at = bus.mount(&format!("{BLOCK_PREFIX}sdd1")).unwrap();
    assert_eq!(at, "/run/media/someone/DATA");
    bus.unmount(&format!("{BLOCK_PREFIX}sdd1")).unwrap();
    let calls = argv_of(&r);
    assert_eq!(calls.len(), 2);
    for (c, method) in calls.iter().zip(["Mount", "Unmount"]) {
        assert_eq!(&c[..4], ["/usr/bin/busctl", "--system", "--timeout=infinity", "--allow-interactive-authorization=yes"]);
        assert_eq!(&c[4..], ["call", "org.freedesktop.UDisks2", &format!("{BLOCK_PREFIX}sdd1"), "org.freedesktop.UDisks2.Filesystem", method, "a{sv}", "0"], "an empty option dictionary and nothing else");
        assert!(!c.iter().any(|a| a.to_lowercase().contains("force")));
    }
}

#[test]
fn the_real_bus_refuses_an_odd_object_path_without_a_call() {
    let r = Arc::new(FakeRunner::new().reply(&["/usr/bin/busctl"], 0, b"", b""));
    let bus = BusctlMountBus::new(r.clone());
    for bad in ["/org/freedesktop/UDisks2/block_devices/sda1 ; rm", "/org/freedesktop/UDisks2/drives/X", "/org/freedesktop/UDisks2/block_devices/", "sda1", "/org/freedesktop/UDisks2/block_devices/a/b", "--help"] {
        assert!(matches!(bus.mount(bad), Err(BusError::Failed(_))), "{bad}");
        assert!(matches!(bus.unmount(bad), Err(BusError::Failed(_))), "{bad}");
    }
    assert!(r.calls().is_empty());
}

#[test]
fn the_systems_no_is_a_refusal_and_other_complaints_are_failures() {
    let no = Arc::new(FakeRunner::new().reply(&["/usr/bin/busctl"], 1, b"", b"Call failed: Not authorized to perform operation"));
    assert!(matches!(BusctlMountBus::new(no).mount(&format!("{BLOCK_PREFIX}sdd1")), Err(BusError::Refused)));
    let busy = Arc::new(FakeRunner::new().reply(&["/usr/bin/busctl"], 1, b"", b"Call failed: Error unmounting /dev/sdd1: target is busy\n"));
    match BusctlMountBus::new(busy).unmount(&format!("{BLOCK_PREFIX}sdd1")) {
        Err(BusError::Failed(w)) => assert!(w.contains("target is busy"), "{w}"),
        other => panic!("{other:?}"),
    }
}

// ---- reading the service's answer ----

fn ay(s: &str) -> Value {
    let mut b: Vec<Value> = s.bytes().map(|x| json!(x)).collect();
    b.push(json!(0));
    json!({"type": "ay", "data": b})
}

fn block_obj(device: &str, usage: &str, ty: &str, label: &str, ignore: bool, extra: Value, mounts: Option<Vec<&str>>) -> Value {
    let mut o = json!({
        BLOCK: {
            "Device": ay(device), "IdUsage": {"type": "s", "data": usage}, "IdType": {"type": "s", "data": ty}, "IdLabel": {"type": "s", "data": label},
            "Size": {"type": "t", "data": 4_000_000_000_u64}, "HintIgnore": {"type": "b", "data": ignore},
            "CryptoBackingDevice": {"type": "o", "data": "/"}, "MDRaidMember": {"type": "o", "data": "/"},
            "Drive": {"type": "o", "data": "/org/freedesktop/UDisks2/drives/Disk_A"},
            "Configuration": {"type": "a(sa{sv})", "data": []},
        }
    });
    if let Some(m) = mounts {
        o[FILESYSTEM] = json!({"MountPoints": {"type": "aay", "data": m.iter().map(|s| ay(s)["data"].clone()).collect::<Vec<_>>()}});
    }
    if let (Some(base), Some(add)) = (o[BLOCK].as_object_mut(), extra.as_object()) {
        for (k, v) in add {
            base.insert(k.clone(), v.clone());
        }
    }
    o
}

#[test]
fn the_services_answer_is_read_into_blocks() {
    let all = json!({
        "/org/freedesktop/UDisks2/drives/Disk_A": {DRIVE: {"Model": {"type": "s", "data": "Test Disk 1TB"}}},
        "/org/freedesktop/UDisks2/block_devices/sda2": block_obj("/dev/sda2", "filesystem", "ntfs", "Games", false, json!({}), Some(vec![])),
        "/org/freedesktop/UDisks2/block_devices/dm_2d0": block_obj("/dev/dm-0", "filesystem", "btrfs", "", false, json!({
            "CryptoBackingDevice": {"type": "o", "data": "/org/freedesktop/UDisks2/block_devices/sda3"},
            "Configuration": {"type": "a(sa{sv})", "data": [["fstab", {"dir": ay("/")}]]},
        }), Some(vec!["/", "/home"])),
        "/org/freedesktop/UDisks2/block_devices/zram0": {BLOCK: block_obj("/dev/zram0", "other", "swap", "", true, json!({}), None)[BLOCK].clone(), SWAP: {}},
        "/org/freedesktop/UDisks2/drives/Not_A_Block": {},
        "/org/freedesktop/UDisks2/block_devices/bad-name": block_obj("/dev/x", "filesystem", "ext4", "", false, json!({}), Some(vec![])),
    });
    let blocks = parse_blocks(all.as_object().unwrap());
    let names: Vec<&str> = blocks.iter().map(|b| b.device.as_str()).collect();
    assert_eq!(names, ["/dev/dm-0", "/dev/sda2", "/dev/zram0"], "an odd object name is skipped");
    let sda2 = blocks.iter().find(|b| b.device == "/dev/sda2").unwrap();
    assert_eq!((sda2.label.as_str(), sda2.fs_type.as_str(), sda2.drive_model.as_str(), sda2.size_bytes), ("Games", "ntfs", "Test Disk 1TB", 4_000_000_000));
    assert!(sda2.has_filesystem && sda2.mount_points.is_empty() && !sda2.fstab && !sda2.md_member);
    let dm = blocks.iter().find(|b| b.device == "/dev/dm-0").unwrap();
    assert_eq!(dm.mount_points, ["/", "/home"]);
    assert!(dm.fstab);
    assert_eq!(dm.crypto_backing.as_deref(), Some("/org/freedesktop/UDisks2/block_devices/sda3"));
    assert!(blocks.iter().find(|b| b.device == "/dev/zram0").unwrap().is_swap);
    assert_eq!(offer(sda2, &blocks, &no_fstab()), Some(Kind::Mount));
    assert_eq!(offer(dm, &blocks, &no_fstab()), Some(Kind::System));
}

// ---- fix round 1 ----

fn table_offer(b: &Block, all: &[Block]) -> Option<Kind> {
    offer(b, all, &no_fstab())
}

#[test]
fn unmount_is_an_allow_list_of_where_an_owners_drive_goes() {
    let root = Block { device: "/dev/dm-0".into(), ..mounted("dm_2d0", &["/"]) };
    let table: Vec<(&str, Vec<&str>, Kind)> = vec![
        ("/run/media/u/USB", vec!["/run/media/u/USB"], Kind::Unmount),
        ("trailing slash and double slash", vec!["/run/media//u/USB/"], Kind::Unmount),
        ("/mnt/data", vec!["/mnt/data"], Kind::Unmount),
        ("/mnt itself", vec!["/mnt"], Kind::Unmount),
        ("/media/USB", vec!["/media/USB"], Kind::Unmount),
        ("/efi", vec!["/efi"], Kind::System),
        ("/opt", vec!["/opt"], Kind::System),
        ("/srv", vec!["/srv"], Kind::System),
        ("/root", vec!["/root"], Kind::System),
        ("/tmp", vec!["/tmp"], Kind::System),
        ("/home/u", vec!["/home/u"], Kind::System),
        ("/home/u/data", vec!["/home/u/data"], Kind::System),
        ("not under an allowed root: /data", vec!["/data"], Kind::BySystem),
        ("/run/media itself", vec!["/run/media"], Kind::BySystem),
        ("/run/media/u alone is not a drive folder either way", vec!["/run/other/u/x"], Kind::BySystem),
        ("/mntx is not /mnt", vec!["/mntx/a"], Kind::BySystem),
        ("a dot-dot escape", vec!["/mnt/../etc"], Kind::System),
        ("two mounts, one allowed and one not", vec!["/mnt/data", "/data"], Kind::BySystem),
        ("two mounts, one allowed and one system", vec!["/mnt/data", "/opt/x"], Kind::System),
    ];
    for (name, mps, want) in table {
        let b = mounted("sdq1", &mps);
        assert_eq!(table_offer(&b, &[root.clone(), b.clone()]), Some(want), "{name}");
    }
    // A drive nobody can place is never unmountable: no parent drive and no encrypted container to follow.
    let lost = Block { drive: None, ..mounted("sdq2", &["/mnt/data"]) };
    assert_eq!(table_offer(&lost, &[root.clone(), lost.clone()]), Some(Kind::System), "unresolved parent drive");
    let chain = Block { drive: None, crypto_backing: Some(format!("{BLOCK_PREFIX}gone")), ..mounted("dm_2d5", &["/mnt/data"]) };
    assert_eq!(table_offer(&chain, &[root.clone(), chain.clone()]), Some(Kind::System), "a chain that ends nowhere");
    // The root's own drive cannot be traced: nothing else can be judged, so nothing is unmountable.
    let root_lost = Block { drive: None, ..root.clone() };
    let usb = mounted("sdd1", &["/run/media/u/USB"]);
    assert_eq!(table_offer(&usb, &[root_lost, usb.clone()]), Some(Kind::System));
}

#[test]
fn another_partition_of_the_root_drive_is_never_unmountable_and_a_chain_is_followed() {
    let backing = Block { usage: "crypto".into(), has_filesystem: false, drive: Some("/org/freedesktop/UDisks2/drives/Main".into()), ..blk("nvme0n1p2") };
    let root = Block { device: "/dev/dm-0".into(), drive: None, crypto_backing: Some(backing.path.clone()), ..mounted("dm_2d0", &["/"]) };
    let same_disk = Block { drive: Some("/org/freedesktop/UDisks2/drives/Main".into()), ..mounted("nvme0n1p3", &["/mnt/spare"]) };
    let other_disk = mounted("sdd1", &["/mnt/spare2"]);
    let all = vec![backing, root, same_disk.clone(), other_disk.clone()];
    assert_eq!(table_offer(&same_disk, &all), Some(Kind::System));
    assert_eq!(table_offer(&other_disk, &all), Some(Kind::Unmount));
}

#[test]
fn a_member_of_the_root_filesystem_is_never_offered_mount() {
    let root = Block { uuid: "aaaa-1".into(), device: "/dev/sda1".into(), ..mounted("sda1", &["/"]) };
    let member = Block { uuid: "aaaa-1".into(), ..blk("sdb1") };
    let other = Block { uuid: "bbbb-2".into(), ..blk("sdc1") };
    let no_uuid = blk("sdd1");
    let all = vec![root, member.clone(), other.clone(), no_uuid.clone()];
    assert_eq!(table_offer(&member, &all), None);
    assert_eq!(table_offer(&other, &all), Some(Kind::Mount));
    assert_eq!(table_offer(&no_uuid, &all), Some(Kind::Mount));
}

#[test]
fn fstab_folders_are_compared_after_cleaning() {
    let t = "UUID=1 /mnt/games/ ext4 defaults 0 2\n/dev/sdb2 /mnt/a\\040b ext4 x 0 0\n/dev/sdb3 /mnt/h\\043ash/ ext4 x 0 0\nUUID=2 none swap sw 0 0\n";
    let f = fstab_from(t);
    assert!(f.readable);
    assert!(f.dirs.contains("/mnt/games") && f.dirs.contains("/mnt/a b") && f.dirs.contains("/mnt/h#ash"), "{:?}", f.dirs);
    for mp in ["/mnt/games", "/mnt/games/", "/mnt/a b", "/mnt/h#ash"] {
        assert_eq!(offer(&mounted("sdb9", &[mp]), &[], &f), Some(Kind::Startup), "{mp}");
    }
}

#[test]
fn an_unreadable_or_unparsable_fstab_switches_unmounting_off_with_one_line() {
    assert!(!fstab_from("UUID=1\n").readable, "a line with one column is not a table");
    assert!(fstab_from("# only a comment\n\n").readable);
    let (_d, gate, mut bus, _) = setup(vec![], Answer::Ok);
    {
        let b = Arc::get_mut(&mut bus).unwrap();
        *b.blocks.lock().unwrap() = Some(vec![mounted("sdf1", &["/run/media/someone/DATA"])]);
        b.fstab = Fstab::default(); // could not be read
    }
    let d2 = tempfile::tempdir().unwrap();
    let m = Mounting::new(gate, bus.clone(), Paths::under(d2.path()), SALT.into());
    let l = m.list();
    assert_eq!(l.notice.as_deref(), Some("Could not read the system's mount list, so unmounting is switched off."));
    assert_eq!(l.rows.len(), 1);
    assert_eq!(l.rows[0].kind, Kind::BySystem, "no Unmount button");
    assert_eq!(m.unmount(&id_of("sdf1"), 1).state, "not_allowed");
    assert!(bus.changes().is_empty());
    // A readable table gives no notice.
    let (_d, _g, _b, m) = setup(vec![mounted("sdf1", &["/run/media/someone/DATA"])], Answer::Ok);
    assert_eq!(m.list().notice, None);
}

#[test]
fn every_refused_click_is_written_down_with_what_was_asked() {
    let (d, gate, bus, m) = setup(vec![Block { label: "STICK".into(), ..usb() }, mounted("sdq1", &["/boot"])], Answer::Ok);
    // A forged id: "unknown drive". Nothing is called.
    assert_eq!(m.mount("0123456789", 1).state, "gone");
    m.list();
    assert_eq!(m.unmount(&id_of("sdq1"), 2).state, "not_allowed");
    *bus.blocks.lock().unwrap() = Some(vec![]);
    assert_eq!(m.mount(&id_of("sdd1"), 3).state, "gone");
    gate.set_closing();
    assert_eq!(m.mount(&id_of("sdd1"), 4).state, "closing");
    let log = log_lines(&d);
    assert_eq!(log.len(), 4, "{log:?}");
    assert!(log.iter().all(|e| !e.ok && e.message.starts_with("Refused")), "{log:?}");
    assert_eq!(log[0].target, "unknown drive");
    assert!(log[1].target.contains("EXT4 partition") && log[1].target.contains("GB"), "{log:?}");
    assert!(log[2].target.starts_with("STICK, ") && log[3].target.starts_with("STICK, "), "{log:?}");
    assert!(bus.changes().is_empty());
}

#[test]
fn a_mount_folder_that_is_not_utf8_still_counts_as_mounted() {
    let bytes = |b: &[u8]| json!({"type": "ay", "data": b.iter().map(|x| json!(x)).collect::<Vec<_>>()});
    let mut o = block_obj("/dev/sdx1", "filesystem", "ext4", "", false, json!({}), Some(vec![]));
    o[FILESYSTEM] = json!({"MountPoints": {"type": "aay", "data": [bytes(b"/mnt/caf\xe9\x00")["data"].clone()]}});
    let all = json!({ "/org/freedesktop/UDisks2/block_devices/sdx1": o });
    let blocks = parse_blocks(all.as_object().unwrap());
    assert_eq!(blocks[0].mount_points, vec!["/mnt/caf\u{fffd}".to_string()]);
    assert_eq!(offer(&blocks[0], &blocks, &no_fstab()), Some(Kind::BySystem), "mounted, so never Mount; not understood, so never Unmount");
    let mut m = blocks[0].clone();
    m.mount_points.clear();
    assert_eq!(offer(&m, &[m.clone()], &no_fstab()), Some(Kind::Mount), "(control: without the folder it would be offered Mount)");
}

#[test]
fn a_partition_the_service_names_no_drive_for_is_named_by_the_kernel() {
    let t = tempfile::tempdir().unwrap();
    let put = |p: &str, text: &str| {
        let f = t.path().join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    };
    put("nvme0n1/device/serial", "SERIAL-NV   \n");
    put("nvme0n1/device/model", "Example NVMe 1TB   \n");
    put("nvme0n1/nvme0n1p1/size", "1");
    put("dm-0/dm/name", "vault");
    let lost = |name: &str| Block { drive: None, drive_model: String::new(), ..blk(name) };
    let mut v = vec![lost("nvme0n1p1"), lost("dm-0"), lost("sdz1"), Block { drive_model: "From the service".into(), ..lost("nvme0n1p1") }];
    name_from_kernel(&mut v, t.path());
    let got: Vec<(&str, &str)> = v.iter().map(|b| (b.drive_model.as_str(), b.drive_serial.as_str())).collect();
    assert_eq!(got, [("Example NVMe 1TB", "SERIAL-NV"), ("", ""), ("", ""), ("From the service", "")]);
    assert!(v[0].drive.is_none(), "what the mounting rules go by is unchanged");
}

#[test]
fn a_drive_whose_use_cannot_be_told_is_shown_without_a_button_and_is_not_called_the_systems() {
    let root = Block { system: SystemUse::NotKnown, ..mounted("nvme0n1p2", &["/"]) };
    let stick = Block { system: SystemUse::NotKnown, ..mounted("sdd1", &["/run/media/someone/STICK"]) };
    let (_d, _g, bus, m) = setup(vec![root, stick], Answer::Ok);
    let l = m.list();
    assert_eq!(l.rows.len(), 1, "{l:?}");
    assert_eq!((l.rows[0].kind, l.rows[0].note.as_str()), (Kind::BySystem, "Lunaris cannot tell whether the running system uses this drive"));
    let o = m.unmount(&id_of("sdd1"), 1);
    assert_eq!((o.state, o.text.as_str()), ("not_allowed", "Lunaris cannot tell whether the running system uses this drive, so it was not unmounted."));
    assert!(m.unmount(&id_of("nvme0n1p2"), 1).text.starts_with("Part of the running system"));
    assert!(bus.changes().is_empty());
}

#[test]
fn the_kernels_yes_is_never_overruled_by_the_service() {
    // The service names two different drives; the kernel says the system uses this one too (swap, /home, RAID...).
    let root = mounted("nvme0n1p2", &["/"]);
    let data = Block { system: SystemUse::Yes, drives: BTreeSet::from(["sdf".to_string()]), direct: true, ..mounted("sdf1", &["/run/media/someone/DATA"]) };
    let all = [root.clone(), data.clone()];
    assert_eq!(offer(&data, &all, &no_fstab()), Some(Kind::System));
    assert!(on_root_drive(&data, &all));
    // And the service's yes is not overruled by the kernel's no.
    let same = Block { system: SystemUse::No, drives: BTreeSet::from(["sdf".to_string()]), drive: root.drive.clone(), ..data };
    let all = [root, same.clone()];
    assert_eq!(offer(&same, &all, &no_fstab()), Some(Kind::System));
    assert!(on_root_drive(&same, &all));
}

#[test]
fn a_volume_in_layers_gets_no_new_unmount_button_and_is_not_called_the_systems() {
    let root = Block { system: SystemUse::Yes, drives: BTreeSet::from(["nvme0n1".to_string()]), ..mounted("nvme0n1p2", &["/"]) };
    // LVM, RAID, a disk image, or encryption on a drive the service does not name.
    let layered = Block { system: SystemUse::No, drive: None, drives: BTreeSet::from(["sdd".to_string()]), direct: false, ..mounted("dm_2d7", &["/run/media/someone/VAULT"]) };
    let all = [root.clone(), layered.clone()];
    assert!(!on_root_drive(&layered, &all), "it is not the system's");
    let (_d, _g, bus, m) = setup(all.to_vec(), Answer::Ok);
    assert!(m.list().rows.is_empty(), "{:?}", m.list().rows);
    let o = m.unmount(&id_of("dm_2d7"), 1);
    assert_eq!((o.state, o.text.as_str()), ("not_allowed", "Lunaris does not unmount encrypted volumes, LVM, RAID or disk images here."));
    assert!(bus.changes().is_empty());
    // Encryption on a drive the service does name had the button before, and keeps it.
    let crypt = Block { drive: root.drive.clone().map(|_| "/org/freedesktop/UDisks2/drives/Other".into()), ..layered.clone() };
    assert_eq!(offer(&crypt, &[root.clone(), crypt.clone()], &no_fstab()), Some(Kind::Unmount));
    // A partition right on an NVMe drive the service does not name gets it.
    let plain = Block { direct: true, ..layered };
    assert_eq!(offer(&plain, &[root, plain.clone()], &no_fstab()), Some(Kind::Unmount));
}
