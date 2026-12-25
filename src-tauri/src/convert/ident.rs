//! Who a partition is, and finding it again in a fresh list from the drive service.
//! Nothing here keeps a serial number: the drive's key is a salted hash of it.
//!
//! What tells a partition for certain is its filesystem id. Once the owner has formatted it that id is gone, and only
//! the drive's own serial number together with the partition's id in the partition table (and the place and the size)
//! can say that it is still the same one. The serial number alone cannot: a card reader or dock reports its own for
//! whatever is in it. A drive that lacks one of the two is then never recognised, however well it fits.

use super::model::Identity;
use crate::health::udisks;
use crate::mounting::Block;
use std::collections::BTreeSet;

/// What makers and dock chips put where a serial number belongs (capital letters and digits only; a short one counts
/// only when it is all there is).
const FILLERS: [&str; 20] = [
    "TOBEFILLED", "SERIALNUMBER", "SERIALNO", "NOSERIAL", "NOTSPECIFIED", "NOTAPPLICABLE", "NOTAVAILABLE", "UNKNOWN", "DEFAULT", "INVALID", "PLACEHOLDER", "NONE", "NULL", "GENERIC", "DEADBEEF", "12345678", "87654321", "ABCDEFG", "DD564198838", "152D00539000",
];

/// Whether the serial number a drive reports can tell it from another drive. Doubt means no: empty, (nearly) all zeros,
/// one short piece repeated, a counting row of digits, the model's name, or a known filler.
pub fn usable_serial(b: &Block) -> bool {
    let plain = |s: &str| s.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_uppercase();
    let (t, model) = (plain(&b.drive_serial), plain(&b.drive_model));
    let repeats = |n: usize| t.len() >= 2 * n && t.bytes().skip(n).eq(t.bytes().take(t.len() - n));
    t.trim_matches('0').len() >= 4 && !(1..=4).any(repeats) && t != model && !FILLERS.iter().any(|f| if f.len() < 6 { t == *f } else { t.contains(f) })
}

/// The salted hash of a drive's serial number (or, when the drive reports none, of its model), and whether that is too
/// weak to know the drive by.
pub fn drive_key(b: &Block, salt: &str) -> (String, bool) {
    let serial = b.drive_serial.trim();
    let basis = if serial.is_empty() { format!("model:{}", b.drive_model.trim()) } else { serial.to_string() };
    (udisks::short_id(&basis, "", &format!("convert:{salt}")), !usable_serial(b))
}

/// The salted hash of the partition's id in the partition table; empty when it has none (a table without a number of
/// its own gives ids that start with zeros).
fn part_key(b: &Block, salt: &str) -> String {
    let id = b.part_uuid.trim();
    if id.is_empty() || id.starts_with("00000000") { String::new() } else { udisks::short_id(id, "", &format!("convert-part:{salt}")) }
}

pub fn identity_of(b: &Block, salt: &str) -> Identity {
    let (key, weak) = drive_key(b, salt);
    Identity { uuid: b.uuid.clone(), size_bytes: b.size_bytes, drive_key: key, part_number: b.part_number, part_offset: b.part_offset, fs_type: b.fs_type.clone(), weak_serial: weak, part_key: part_key(b, salt) }
}

/// The key of a drive with neither serial nor model, which is how NVMe partitions looked before the kernel was
/// asked (see `mounting::name_from_kernel`).
fn nameless_key(salt: &str) -> String {
    drive_key(&Block::default(), salt).0
}

/// Whether `b` is on a drive that looks like the job's. A job saved with the nameless key is still found on a block the
/// service names no drive for; size, place and id are then checked as before.
fn same_drive(id: &Identity, b: &Block, salt: &str) -> bool {
    drive_key(b, salt).0 == id.drive_key || (id.weak_serial && b.drive.is_none() && id.drive_key == nameless_key(salt))
}

/// Not an empty slot of a card reader, and not a disc.
fn holds_data(b: &Block) -> bool {
    b.size_bytes > 0 && !b.device.starts_with("/dev/sr")
}

/// Whether more than one connected drive reports the job's serial number. Drives are told apart as the kernel does:
/// the drive service makes one drive of two docks that report the same. The parts of one USB device (the slots of a
/// card reader, the disc some external drives pretend to have) are one: they share its number and cannot be parted.
fn serial_is_shared(id: &Identity, blocks: &[Block], salt: &str) -> bool {
    let on = |b: &Block| if b.usb.is_empty() { b.drives.first().filter(|_| b.direct).cloned().unwrap_or_else(|| b.device.clone()) } else { b.usb.clone() };
    blocks.iter().filter(|b| holds_data(b) && !b.drive_serial.trim().is_empty() && drive_key(b, salt).0 == id.drive_key).map(on).collect::<BTreeSet<_>>().len() > 1
}

/// Writes down what the very partition, found by its filesystem id, adds to what is known about it. That is the moment
/// a job saved by an older version learns what will be needed later.
pub fn learn(id: &mut Identity, same: &Block, salt: &str) {
    (id.drive_key, id.weak_serial) = drive_key(same, salt);
    if id.part_key.is_empty() {
        id.part_key = part_key(same, salt);
    }
}

/// What a fresh list says about a partition the job knows.
#[derive(Debug, PartialEq)]
pub enum Located<'a> {
    /// Nothing of that drive is there (unplugged).
    Absent,
    /// The very partition: same id, size, drive and place.
    Same(&'a Block),
    /// The same size, drive and place, but another filesystem id. Only ever for a drive with a serial number of its own
    /// and a partition with an id of its own.
    Changed(&'a Block),
    /// The old id is gone and something fits, but nothing says for certain that it is the same drive.
    Unsure,
    /// Something else is there; the text says what.
    Mismatch(String),
}

pub const TWO_IDS: &str = "Another connected drive has the same id as the partition you chose (one is probably a clone of the other), so Lunaris cannot tell which one this job is about. Disconnect the one you do not mean, then try again.";
pub const TWINS: &str = "Two connected drives look the same to Lunaris (the same serial number or model), so it cannot tell which one this job is about. Disconnect the one you do not mean, then try again.";
pub const OTHER_DRIVE: &str = "A partition with the same id is connected, but its drive reports another serial number or model than when you chose it. It may be a copy on another drive, or the same drive in another dock or adapter. Connect the drive the way it was.";
pub const OTHER_PARTITION: &str = "The partition at that place has another id in the drive\u{2019}s partition table than when you chose it, so it may be another drive or card. Connect the one you chose.";
pub const NO_PARTITION: &str = "The drive (or the dock or card reader it was in) is connected, but Lunaris does not find the partition you chose on it.";

/// Finds the partition by its filesystem id, then checks size, drive and place; failing that, looks at the
/// place on the drive. Every difference is a refusal, and so is every second thing that fits: never a guess.
pub fn locate<'a>(id: &Identity, blocks: &'a [Block], salt: &str) -> Located<'a> {
    let no = |t: &str| Located::Mismatch(t.to_string());
    let other_partition = |b: &Block| !id.part_key.is_empty() && part_key(b, salt) != id.part_key;
    let at_place: Vec<&Block> = blocks.iter().filter(|b| same_drive(id, b, salt) && b.part_number == id.part_number && b.part_offset == id.part_offset && (id.part_number != 0 || b.has_filesystem)).collect();
    let fits = || at_place.iter().filter(|b| b.size_bytes == id.size_bytes);
    if !id.uuid.is_empty() {
        let hits: Vec<&Block> = blocks.iter().filter(|b| b.has_filesystem && b.uuid == id.uuid).collect();
        if hits.len() > 1 {
            return no(TWO_IDS);
        }
        if let Some(b) = hits.first().copied() {
            if !same_drive(id, b, salt) {
                return no(if at_place.is_empty() { OTHER_DRIVE } else { TWO_IDS });
            }
            if b.size_bytes != id.size_bytes {
                return no("The size of the partition is different from when it was chosen.");
            }
            if b.part_number != id.part_number || b.part_offset != id.part_offset {
                return no("The partition is in a different place on the drive than when it was chosen.");
            }
            if other_partition(b) {
                return no(OTHER_PARTITION);
            }
            // The id could be on a clone while the drive that was erased is the other one that fits.
            if fits().any(|o| o.path != b.path) {
                return no(TWINS);
            }
            return Located::Same(b);
        }
    }
    // The old id is nowhere: only a drive that can be told from every other one may be called the same.
    if id.lost_by_erase().is_some() || at_place.iter().any(|b| !usable_serial(b)) {
        return if fits().next().is_some() { Located::Unsure } else { Located::Absent };
    }
    if serial_is_shared(id, blocks, salt) {
        return no(TWINS);
    }
    match fits().collect::<Vec<_>>().as_slice() {
        [b] if other_partition(b) => no(OTHER_PARTITION),
        [b] => Located::Changed(b),
        [_, ..] => no(TWINS),
        [] if !at_place.is_empty() => no("The partition at that place on the drive has a different size than when it was chosen. If this is another drive or card, connect the one you chose."),
        [] if blocks.iter().any(|b| same_drive(id, b, salt) && holds_data(b)) => no(NO_PARTITION),
        [] if blocks.iter().any(|b| !other_partition(b)) => no(OTHER_DRIVE),
        [] => Located::Absent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::testsupport::*;

    #[test]
    fn the_identity_holds_a_hash_not_the_serial_and_is_stable() {
        let b = ntfs_block();
        let a = identity_of(&b, "salt");
        assert_eq!(a, identity_of(&b, "salt"));
        assert!(!format!("{a:?}").contains("SERIAL-ONE"));
        assert_ne!(drive_key(&b, "salt").0, drive_key(&b, "other-salt").0);
        let mut c = b.clone();
        c.drive_serial = "SERIAL-TWO".into();
        assert_ne!(drive_key(&b, "salt").0, drive_key(&c, "salt").0);
    }

    /// Another drive laid out exactly like the test's one: same model, size and place; its own ids and serial number.
    fn lookalike(serial: &str) -> Block {
        Block {
            path: format!("{BLOCKS}sdc2"),
            device: "/dev/sdc2".into(),
            drive: Some("/org/freedesktop/UDisks2/drives/Disk_sdc".into()),
            uuid: "CCCC3333DDDD4444".into(),
            drive_serial: serial.into(),
            part_uuid: "99887766-02".into(),
            drives: BTreeSet::from(["sdc".to_string()]),
            ..ntfs_block()
        }
    }

    fn with(b: &Block, f: impl FnOnce(&mut Block)) -> Block {
        let mut x = b.clone();
        f(&mut x);
        x
    }

    /// The same partition after the owner ran the commands.
    fn erased(b: &Block) -> Block {
        with(b, |b| {
            b.uuid = "11111111-2222-3333-4444-555555555555".into();
            b.fs_type = "btrfs".into();
        })
    }

    fn says(l: Located, want: &str) {
        assert!(matches!(&l, Located::Mismatch(t) if t == want), "{l:?}, wanted: {want}");
    }

    #[test]
    fn only_a_serial_number_of_its_own_can_tell_a_drive() {
        let b = |s: &str| Block { drive_serial: s.into(), drive_model: "Example Dock 2.0".into(), ..Block::default() };
        for good in ["S64ANX0T123457", "WD-WX11A2233445", "SERIAL-ONE", "MAIN1", "50026B7782A1B2C3", "2142E5D0A1B7", "0025_3851_21B0_4F19.", "AA00000000000489"] {
            assert!(usable_serial(&b(good)), "{good}");
        }
        for bad in ["", "   ", "0", "00000000000000000000", "0000-0000", "FFFFFFFFFFFF", "aaaaaaaa", "XXXXXXXX", "000000000001", "0000000000B1", "ABABABAB", "0123456789ABCDEF", "012345678901", "123456789012", "012345678999", "ABCDEF0123456789", "DB9876543214E", "9876543210", "ABCDEFGHIJK", "DD564198838A2", "152D00539000", "To Be Filled By O.E.M.", "Default string", "Not Specified", "None", "N/A", "unknown", "Serial Number", "DEADBEEF", "DEADBEEFDEADBEEF", "example dock 2.0"] {
            assert!(!usable_serial(&b(bad)), "{bad:?}");
        }
    }

    #[test]
    fn a_drive_without_a_serial_number_is_never_taken_for_the_erased_one() {
        // An old job without a serial number; its own drive is away and one NVMe drive laid out alike is connected.
        let old = identity_of(&Block { drive: None, drive_model: String::new(), drive_serial: String::new(), part_uuid: String::new(), ..ntfs_block() }, "salt");
        assert!(old.weak_serial && old.lost_by_erase().is_some());
        let nvme = Block { drive: None, ..lookalike("NVME-TWO") };
        assert_eq!(locate(&old, &[root_block(), nvme.clone()], "salt"), Located::Unsure);
        assert_eq!(locate(&old, &[root_block(), with(&nvme, |b| b.size_bytes += 1)], "salt"), Located::Absent, "nothing fits");
        // A drive of a model without serial numbers: neither its twin, nor both, nor even itself.
        let plain = Block { drive_serial: String::new(), ..ntfs_block() };
        let id = identity_of(&plain, "salt");
        assert_eq!(locate(&id, &[lookalike("")], "salt"), Located::Unsure);
        assert_eq!(locate(&id, &[lookalike(""), erased(&plain)], "salt"), Located::Unsure);
        assert_eq!(locate(&id, &[erased(&plain)], "salt"), Located::Unsure);
        // A serial number alone is not enough: the reader or dock may be the one that reports it.
        for part in ["", "00000000-02"] {
            let b = Block { part_uuid: part.into(), ..ntfs_block() };
            let id = identity_of(&b, "salt");
            assert!(!id.weak_serial && id.lost_by_erase().is_some());
            assert_eq!(locate(&id, &[erased(&b)], "salt"), Located::Unsure, "{part:?}");
        }
        // The same for a filler, also in a job an older version saved as if it were a serial number.
        for filler in ["000000000000", "0123456789ABCDEF", "Default string"] {
            let b = Block { drive_serial: filler.into(), ..ntfs_block() };
            let mut id = identity_of(&b, "salt");
            assert!(id.weak_serial, "{filler}");
            assert_eq!(locate(&id, &[erased(&b)], "salt"), Located::Unsure, "{filler}");
            id.weak_serial = false;
            assert_eq!(locate(&id, &[erased(&b)], "salt"), Located::Unsure, "{filler}, an older job");
        }
    }

    #[test]
    fn while_the_old_id_is_there_a_drive_without_a_serial_number_is_found_by_it_and_refused_beside_its_twin() {
        let plain = Block { drive_serial: String::new(), ..ntfs_block() };
        let id = identity_of(&plain, "salt");
        assert!(matches!(locate(&id, &[root_block(), plain.clone()], "salt"), Located::Same(_)));
        for list in [[plain.clone(), lookalike("")], [lookalike(""), plain.clone()]] {
            says(locate(&id, &list, "salt"), TWINS);
        }
        assert!(matches!(locate(&id, &[plain.clone(), with(&lookalike(""), |b| b.size_bytes += 1)], "salt"), Located::Same(_)), "the other one does not fit");
        // The one that was erased is beside a clone that still has the old id: not the clone.
        let clone = Block { uuid: plain.uuid.clone(), part_uuid: plain.part_uuid.clone(), ..lookalike("") };
        says(locate(&id, &[erased(&plain), clone], "salt"), TWINS);
    }

    #[test]
    fn two_docks_that_report_one_serial_number_are_told_apart_or_refused() {
        // The drive service makes one drive of them, so its own word for the drive is the same.
        let mine = ntfs_block();
        let other = Block { drive: mine.drive.clone(), ..lookalike("SERIAL-ONE") };
        let id = identity_of(&mine, "salt");
        assert_eq!(id.lost_by_erase(), None);
        for list in [vec![mine.clone(), other.clone()], vec![other.clone(), erased(&mine)], vec![erased(&other), erased(&mine)]] {
            says(locate(&id, &list, "salt"), TWINS);
        }
        // Another layout on the other dock: still the same number on two drives, so not enough once the id is gone.
        let elsewhere = with(&other, |b| b.part_offset += 4096);
        assert!(matches!(locate(&id, &[mine.clone(), elsewhere.clone()], "salt"), Located::Same(_)));
        says(locate(&id, &[erased(&mine), elsewhere], "salt"), TWINS);
        // The wrong one disconnected, or the other drive put into the dock: the partition table says it is another one.
        says(locate(&id, &[erased(&other)], "salt"), OTHER_PARTITION);
        assert!(matches!(locate(&id, &[erased(&mine)], "salt"), Located::Changed(_)));
    }

    #[test]
    fn the_parts_of_one_usb_device_are_one_drive_and_the_partition_must_still_be_the_only_one_that_fits() {
        let usb = "/sys/devices/pci0000:00/0000:00:14.0/usb2/2-1";
        let mine = with(&ntfs_block(), |b| b.usb = usb.into());
        let id = identity_of(&mine, "salt");
        let unit = |name: &str, size: u64, at: &str| Block { path: format!("{BLOCKS}{name}"), device: format!("/dev/{name}"), drives: BTreeSet::from([name.to_string()]), usb: at.into(), size_bytes: size, has_filesystem: false, uuid: String::new(), fs_type: String::new(), part_number: 0, part_offset: 0, part_uuid: String::new(), ..ntfs_block() };
        // An empty slot, the disc some external drives pretend to have, and a card in the next slot.
        let next = Block { part_uuid: "99887766-01".into(), part_number: 1, uuid: "CARD".into(), has_filesystem: true, ..unit("sdc1", 5_000_000_000, usb) };
        let around = [unit("sdb", 2_000_000_000_000, usb), unit("sdc", 0, usb), unit("sr0", 600_000_000, usb), unit("sdd", 8_000_000_000, usb), next];
        let list = |b: Block| around.iter().cloned().chain([b]).collect::<Vec<_>>();
        assert!(matches!(locate(&id, &list(mine.clone()), "salt"), Located::Same(_)));
        assert!(matches!(locate(&id, &list(erased(&mine)), "salt"), Located::Changed(b) if b.device == "/dev/sdb2"));
        // The empty slot and the disc count for nothing on any other kind of connection either.
        let loose = [erased(&ntfs_block()), unit("sdc", 0, ""), unit("sr0", 600_000_000, "")];
        assert!(matches!(locate(&id, &loose, "salt"), Located::Changed(_)));
        // A card laid out alike in the next slot: refused, though its own id differs.
        let alike = Block { usb: usb.into(), ..lookalike("SERIAL-ONE") };
        says(locate(&id, &[erased(&mine), alike.clone()], "salt"), TWINS);
        says(locate(&id, &[mine.clone(), alike.clone()], "salt"), TWINS);
        // Another dock with the same number is another drive, whatever is in it.
        let dock = unit("sdc", 8_000_000_000, "/sys/devices/pci0000:00/0000:00:14.0/usb2/2-2");
        says(locate(&id, &[erased(&mine), dock], "salt"), TWINS);
        // My own card taken out: the reader is there, the card is not.
        says(locate(&id, &around, "salt"), NO_PARTITION);
        assert_eq!(locate(&id, &[unit("sdb", 0, usb), unit("sr0", 600_000_000, usb)], "salt"), Located::Absent);
    }

    #[test]
    fn one_drive_with_several_partitions_is_not_two_drives() {
        let mine = ntfs_block();
        let id = identity_of(&mine, "salt");
        let whole = Block { path: format!("{BLOCKS}sdb"), device: "/dev/sdb".into(), has_filesystem: false, uuid: String::new(), fs_type: String::new(), part_number: 0, part_offset: 0, part_uuid: String::new(), size_bytes: 2_000_000_000_000, ..mine.clone() };
        let first = Block { path: format!("{BLOCKS}sdb1"), device: "/dev/sdb1".into(), uuid: "FIRST".into(), part_number: 1, part_offset: 512, part_uuid: "0b1c2d3e-01".into(), ..mine.clone() };
        let list = [whole.clone(), first.clone(), mine.clone()];
        assert!(matches!(locate(&id, &list, "salt"), Located::Same(_)));
        assert!(matches!(locate(&id, &[whole.clone(), first.clone(), erased(&mine)], "salt"), Located::Changed(b) if b.device == "/dev/sdb2"));
        // The drive is there but the partition is not: that is not "not connected".
        says(locate(&id, &[whole, first], "salt"), NO_PARTITION);
    }

    #[test]
    fn a_drive_with_a_serial_number_is_followed_through_docks_ports_and_a_new_partition_table() {
        let mine = ntfs_block();
        let id = identity_of(&mine, "salt");
        // Another port, another boot: other names, everything that counts is the same.
        let moved = |b: &Block| Block { path: format!("{BLOCKS}sdf2"), device: "/dev/sdf2".into(), drives: BTreeSet::from(["sdf".to_string()]), ..b.clone() };
        assert!(matches!(locate(&id, &[moved(&mine)], "salt"), Located::Same(_)));
        assert!(matches!(locate(&id, &[moved(&erased(&mine))], "salt"), Located::Changed(_)));
        // Another dock that reports its own number, before and after the erase.
        says(locate(&id, &[with(&mine, |b| b.drive_serial = "DOCK-NINE".into())], "salt"), OTHER_DRIVE);
        says(locate(&id, &[with(&erased(&mine), |b| b.drive_serial = "DOCK-NINE".into())], "salt"), OTHER_DRIVE);
        // The partition made anew at the same place, or a table that no longer says.
        says(locate(&id, &[with(&erased(&mine), |b| b.part_uuid = "0b1c2d3f-02".into())], "salt"), OTHER_PARTITION);
        says(locate(&id, &[with(&erased(&mine), |b| b.part_uuid.clear())], "salt"), OTHER_PARTITION);
        says(locate(&id, &[with(&mine, |b| b.part_uuid = "0b1c2d3f-02".into())], "salt"), OTHER_PARTITION);
        // A table without a number of its own is no evidence either way.
        let blank = with(&mine, |b| b.part_uuid = "00000000-02".into());
        assert_eq!(identity_of(&blank, "salt").part_key, "");
        // A drive without a partition table has no such id at all.
        let bare = with(&mine, |b| { b.part_number = 0; b.part_offset = 0; b.part_uuid.clear(); b.device = "/dev/sdb".into() });
        let id = identity_of(&bare, "salt");
        assert!(matches!(locate(&id, std::slice::from_ref(&bare), "salt"), Located::Same(_)));
        assert_eq!(locate(&id, &[erased(&bare)], "salt"), Located::Unsure);
    }

    /// A job saved before the kernel filled in NVMe serial numbers holds the key of a drive with neither.
    #[test]
    fn an_older_job_learns_what_it_lacks_while_the_old_id_is_still_there() {
        let old = Block { drive: None, drive_model: String::new(), drive_serial: String::new(), part_uuid: String::new(), ..ntfs_block() };
        let mut id = identity_of(&old, "salt");
        let now = Block { drive: None, ..ntfs_block() };
        assert!(matches!(locate(&id, &[root_block(), now.clone()], "salt"), Located::Same(_)));
        assert!(matches!(locate(&id, &[Block { size_bytes: 5, ..now.clone() }], "salt"), Located::Mismatch(_)));
        // A drive the service does name was never such a drive.
        assert!(matches!(locate(&id, &[ntfs_block()], "salt"), Located::Mismatch(_)));
        // Erased before Lunaris saw it again: it cannot be known. Seen in time: it is.
        assert_eq!(locate(&id, &[erased(&now)], "salt"), Located::Unsure);
        learn(&mut id, &now, "salt");
        assert_eq!(id, identity_of(&now, "salt"));
        assert!(matches!(locate(&id, &[erased(&now)], "salt"), Located::Changed(_)));
        let other = Block { drive: None, ..lookalike("NVME-TWO") };
        assert!(matches!(locate(&id, &[other, erased(&now)], "salt"), Located::Changed(b) if b.device == "/dev/sdb2"));
    }

    #[test]
    fn locate_tells_same_changed_absent_and_mismatch_apart() {
        let b = ntfs_block();
        let id = identity_of(&b, "salt");
        let with = |f: &dyn Fn(&mut Block)| {
            let mut x = b.clone();
            f(&mut x);
            vec![root_block(), x]
        };
        assert!(matches!(locate(&id, &with(&|_| {}), "salt"), Located::Same(_)));
        assert!(matches!(locate(&id, &[root_block()], "salt"), Located::Absent));
        assert!(matches!(locate(&id, &with(&|x| x.drive_serial = "OTHER".into()), "salt"), Located::Mismatch(_)));
        assert!(matches!(locate(&id, &with(&|x| x.size_bytes += 1), "salt"), Located::Mismatch(_)));
        assert!(matches!(locate(&id, &with(&|x| x.part_offset += 1), "salt"), Located::Mismatch(_)));
        assert!(matches!(locate(&id, &with(&|x| x.uuid = "NEW".into()), "salt"), Located::Changed(_)));
        // Two partitions with the same id (a clone): refused, not "the first one".
        let mut twin = b.clone();
        twin.path = "/other".into();
        twin.device = "/dev/sdc2".into();
        assert!(matches!(locate(&id, &[root_block(), b.clone(), twin], "salt"), Located::Mismatch(t) if t.contains("same id")));
        // The old id gone and another size in its place.
        assert!(matches!(locate(&id, &with(&|x| { x.uuid = "NEW".into(); x.size_bytes += 1 }), "salt"), Located::Mismatch(_)));
    }
}
