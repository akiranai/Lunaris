//! Where a file lies on its drive, as the file system tells it (FIEMAP: no password, nothing is read or written).
//! Two copies can be the same blocks (a "reflink" copy, common on btrfs), and a snapshot can hold blocks too:
//! removing such a copy does not give its size back.

use super::find::{open_regular, Copy};
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OnDisk {
    /// The same for two files that are exactly the same blocks.
    pub place: u64,
    /// Nothing else uses any of the blocks, and they are as big as the file (not compressed, no holes).
    pub alone: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Extent {
    pub logical: u64,
    pub physical: u64,
    pub length: u64,
    _r64: [u64; 2],
    pub flags: u32,
    _r: [u32; 3],
}

const AT_ONCE: usize = 256;

#[repr(C)]
struct Map {
    start: u64,
    length: u64,
    flags: u32,
    mapped: u32,
    count: u32,
    _r: u32,
    extents: [Extent; AT_ONCE],
}

/// `_IOWR('f', 11, struct fiemap)`: 32 bytes without the extents.
const FS_IOC_FIEMAP: libc::c_ulong = 0xC020_660B;
const LAST: u32 = 0x1;
/// Not yet on the drive, or the place is not known.
const NO_PLACE: u32 = 0x2 | 0x4;
/// Two neighbours told as one: nothing special.
const MERGED: u32 = 0x1000;
/// More pieces than this are not followed: the place is then not known.
const MAX_EXTENTS: usize = 16 * AT_ONCE;
/// All groups together get this long; the rest stays "up to".
const BUDGET: Duration = Duration::from_secs(4);

/// `None` when it cannot be told: this drive does not say, or the file is not all on it yet.
pub(super) fn on_disk(dev: u64, size: u64, extents: &[Extent]) -> Option<OnDisk> {
    if extents.last()?.flags & LAST == 0 || extents.iter().any(|e| e.flags & NO_PLACE != 0) {
        return None;
    }
    let mut h = DefaultHasher::new();
    dev.hash(&mut h);
    extents.iter().for_each(|e| (e.logical, e.physical, e.length).hash(&mut h));
    let whole = extents.iter().fold(0u64, |a, e| a.saturating_add(e.length)) >= size;
    Some(OnDisk { place: h.finish(), alone: whole && extents.iter().all(|e| e.flags & !(LAST | MERGED) == 0) })
}

fn extents(f: &File) -> Option<Vec<Extent>> {
    let mut out: Vec<Extent> = Vec::new();
    while out.len() < MAX_EXTENTS {
        let start = out.last().map_or(0, |e| e.logical.saturating_add(e.length));
        let mut m = Map { start, length: u64::MAX - start, flags: 0, mapped: 0, count: AT_ONCE as u32, _r: 0, extents: [Extent::default(); AT_ONCE] };
        // SAFETY: `f` is open for the whole call, and `m` has room for the `count` extents the kernel may write.
        if unsafe { libc::ioctl(f.as_raw_fd(), FS_IOC_FIEMAP as _, &mut m) } != 0 {
            return None;
        }
        let got = &m.extents[..(m.mapped as usize).min(AT_ONCE)];
        out.extend_from_slice(got);
        if got.last().is_none_or(|e| e.flags & LAST != 0) {
            return Some(out);
        }
    }
    None
}

/// Notes where the copies lie, for as many as fit in the time. Stops when `stop` says so.
pub fn note<'a>(copies: impl Iterator<Item = &'a mut Copy>, stop: impl Fn() -> bool) {
    let until = Instant::now() + BUDGET;
    for c in copies {
        if stop() || Instant::now() > until {
            return;
        }
        c.on_disk = open_regular(&c.path, Some((c.dev, c.ino)), Some(c.size)).ok().and_then(|f| extents(&f)).and_then(|e| on_disk(c.dev, c.size, &e));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(logical: u64, physical: u64, length: u64, flags: u32) -> Extent {
        Extent { logical, physical, length, flags, ..Default::default() }
    }

    #[test]
    fn the_kernel_structures_have_their_sizes() {
        assert_eq!((std::mem::size_of::<Extent>(), std::mem::offset_of!(Map, extents)), (56, 32));
    }

    #[test]
    fn only_whole_plain_blocks_nobody_else_uses_are_alone() {
        let plain = [e(0, 4096, 8192, 0), e(8192, 65536, 4096, LAST)];
        assert!(on_disk(1, 12000, &plain).unwrap().alone);
        const SHARED: u32 = 0x2000;
        const COMPRESSED: u32 = 0x8;
        for flags in [SHARED, COMPRESSED] {
            assert!(!on_disk(1, 12000, &[e(0, 4096, 8192, flags), plain[1]]).unwrap().alone);
        }
        assert!(!on_disk(1, 50_000, &plain).unwrap().alone, "a file with holes is smaller than it looks");
        assert_eq!(on_disk(1, 12000, &[]), None);
        assert_eq!(on_disk(1, 12000, &plain[..1]), None, "the list ended early");
        assert_eq!(on_disk(1, 12000, &[e(0, 0, 12000, LAST | 0x4 | 0x2)]), None, "not written yet");
    }

    #[test]
    fn the_same_blocks_on_the_same_drive_are_one_place() {
        let a = [e(0, 4096, 8192, LAST | 0x2000)];
        let place = |dev, x: &[Extent]| on_disk(dev, 8192, x).unwrap().place;
        assert_eq!(place(1, &a), place(1, &a));
        assert_ne!(place(1, &a), place(2, &a));
        assert_ne!(place(1, &a), place(1, &[e(0, 12288, 8192, LAST | 0x2000)]));
    }
}
