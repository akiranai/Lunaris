//! Who a partition is, and finding it again in a fresh list from the drive service.
//! Nothing here keeps a serial number: the drive's key is a salted hash of it.

use super::model::Identity;
use crate::health::udisks;
use crate::mounting::Block;

/// The salted hash of a drive's serial number (or, when the drive reports none, of its model).
pub fn drive_key(b: &Block, salt: &str) -> (String, bool) {
    let weak = b.drive_serial.trim().is_empty();
    let basis = if weak { format!("model:{}", b.drive_model.trim()) } else { b.drive_serial.trim().to_string() };
    (udisks::short_id(&basis, "", &format!("convert:{salt}")), weak)
}

pub fn identity_of(b: &Block, salt: &str) -> Identity {
    let (key, weak) = drive_key(b, salt);
    Identity { uuid: b.uuid.clone(), size_bytes: b.size_bytes, drive_key: key, part_number: b.part_number, part_offset: b.part_offset, fs_type: b.fs_type.clone(), weak_serial: weak }
}

/// What a fresh list says about a partition the job knows.
#[derive(Debug, PartialEq)]
pub enum Located<'a> {
    /// Nothing of that drive is there (unplugged, or the partition is gone).
    Absent,
    /// The very partition: same id, size, drive and place.
    Same(&'a Block),
    /// The same size, drive and place, but another filesystem id.
    Changed(&'a Block),
    /// Something else is there; the text says what.
    Mismatch(String),
}

/// Finds the partition by its filesystem id, then checks size, drive and place; failing that, looks at the
/// place on the drive. Every difference is a refusal, never a guess.
pub fn locate<'a>(id: &Identity, blocks: &'a [Block], salt: &str) -> Located<'a> {
    if !id.uuid.is_empty() {
        let hits: Vec<&Block> = blocks.iter().filter(|b| b.has_filesystem && b.uuid == id.uuid).collect();
        if hits.len() > 1 {
            return Located::Mismatch("Two partitions that are connected right now have the very same id (one is probably a clone of the other), so Lunaris cannot tell which one this job is about. Disconnect the one you do not mean.".into());
        }
        if let Some(b) = hits.first().copied() {
            if drive_key(b, salt).0 != id.drive_key {
                return Located::Mismatch("A drive with the same id is connected, but it is a different drive.".into());
            }
            if b.size_bytes != id.size_bytes {
                return Located::Mismatch("The size of the partition is different from when it was chosen.".into());
            }
            if b.part_number != id.part_number || b.part_offset != id.part_offset {
                return Located::Mismatch("The partition is in a different place on the drive than when it was chosen.".into());
            }
            return Located::Same(b);
        }
    }
    let there = blocks.iter().find(|b| drive_key(b, salt).0 == id.drive_key && b.part_number == id.part_number && b.part_offset == id.part_offset && (id.part_number != 0 || b.has_filesystem));
    match there {
        None => Located::Absent,
        Some(b) if b.size_bytes != id.size_bytes => Located::Mismatch("The partition at that place on the drive has a different size than when it was chosen.".into()),
        Some(b) => Located::Changed(b),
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
        assert!(matches!(locate(&id, &with(&|x| { x.uuid = "NEW".into(); x.size_bytes += 1 }), "salt"), Located::Mismatch(_)));
    }
}
