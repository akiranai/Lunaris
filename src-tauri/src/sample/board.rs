//! Whether loading a sensor driver could show the board's fan speeds, told without an administrator and without
//! touching the hardware: what kind of case and whose board it is (`/sys/class/dmi/id`), which sensor chips already
//! have a driver (`/sys/class/hwmon`, `/sys/devices/platform`, `/sys/module`), and whether the driver is on this PC
//! for the running kernel, with the program that loads it. Which chip a board has cannot be read this way, so the answer is "worth a try", never "yes".

use super::{hwmon, read_trim, read_u64};
use crate::elevate::BoardDriver::{self, Nct6683, Nct6775};
use crate::elevate::{modprobe_board_sensors, PKEXEC};
use std::path::Path;

/// Case types that hold an ordinary desktop board (SMBIOS "Chassis Type"): desktop, low-profile, pizza box, mini
/// tower, tower, space-saving, lunch box. Not laptops, all-in-ones, tablets or mini PCs: their fans are run by a
/// chip of the maker's own that no driver here knows.
const DESKTOPS: [u64; 7] = [3, 4, 5, 6, 7, 15, 16];

/// Names of the sensor chips found on boards, by how they begin.
const BOARD_CHIPS: [&str; 11] = ["nct6", "nct7", "it8", "f71", "f81", "w83", "sch5", "dme1737", "smsc47", "pc87", "vt1211"];

/// The drivers worth trying for a maker's boards, the likeliest first. Makers whose boards mostly carry an ITE chip
/// (Gigabyte, Biostar and others) are left out: the kernel's own `it87` does not know their newer chips. Of the
/// boards that name Intel as their maker, only the kinds that the notes of `nct6683` list: many small and unnamed
/// computers name Intel too.
fn for_maker(vendor: &str, name: &str) -> &'static [BoardDriver] {
    let v = vendor.to_lowercase();
    let is = |names: &[&str]| names.iter().any(|n| v.starts_with(n));
    if is(&["asustek", "asus"]) {
        &[Nct6775]
    } else if is(&["asrock"]) {
        &[Nct6775, Nct6683]
    } else if is(&["micro-star", "msi"]) {
        &[Nct6683, Nct6775]
    } else if is(&["intel"]) && ["DH87", "DB85"].iter().any(|n| name.starts_with(n)) {
        &[Nct6683]
    } else {
        &[]
    }
}

/// A board's sensor chip that a driver already runs.
pub fn chip_is_read(root: &Path) -> bool {
    let known = |n: &str| BOARD_CHIPS.iter().any(|c| n.starts_with(c));
    hwmon::hwmons(root).iter().any(|h| known(&h.name))
}

/// The driver found its chip and has no readings of it: `nct6683` reads it only on the boards it was made to know.
pub fn not_known_to(driver: BoardDriver, root: &Path) -> bool {
    let platform = std::fs::read_dir(root.join("sys/devices/platform")).into_iter().flatten().flatten();
    driver == Nct6683 && !chip_is_read(root) && platform.map(|e| e.file_name()).any(|n| n.to_string_lossy().starts_with("nct6683."))
}

/// The one of the drivers that is loaded now. Each loads only when it finds its chip.
pub fn loaded(root: &Path) -> Option<BoardDriver> {
    BoardDriver::ALL.into_iter().find(|d| root.join("sys/module").join(d.module()).exists())
}

/// The drivers that could still show something, the likeliest first; empty when none can.
pub fn could_help(root: &Path) -> Vec<BoardDriver> {
    let dmi = root.join("sys/class/dmi/id");
    if !read_u64(&dmi.join("chassis_type")).is_some_and(|t| DESKTOPS.contains(&t)) {
        return vec![];
    }
    let said = |what: &str| read_trim(&dmi.join(what)).unwrap_or_default();
    let fits = for_maker(&said("board_vendor"), &said("board_name"));
    let taken = || {
        let platform = std::fs::read_dir(root.join("sys/devices/platform")).into_iter().flatten().flatten();
        chip_is_read(root) || loaded(root).is_some() || platform.map(|e| e.file_name()).any(|n| BOARD_CHIPS.iter().any(|c| n.to_string_lossy().starts_with(c)))
    };
    let can_load = || root.join(PKEXEC.trim_start_matches('/')).exists() && modprobe_board_sensors(Nct6775, root).is_some();
    if fits.is_empty() || !can_load() || taken() {
        return vec![];
    }
    let Some(release) = read_trim(&root.join("proc/sys/kernel/osrelease")).filter(|r| !r.is_empty() && !r.contains('/')) else { return vec![] };
    let there = |d: &&BoardDriver| {
        ["usr/lib/modules", "lib/modules"].iter().any(|base| {
            let dir = root.join(base).join(&release).join("kernel/drivers/hwmon");
            ["", ".zst", ".xz", ".gz"].iter().any(|z| dir.join(format!("{}.ko{z}", d.module())).exists())
        })
    };
    fits.iter().filter(there).copied().collect()
}

/// `drivers` without the ones that were tried here and showed nothing (`tried`: module names).
pub fn not_in(mut drivers: Vec<BoardDriver>, tried: &[String]) -> Vec<BoardDriver> {
    drivers.retain(|d| !tried.iter().any(|t| t == d.module()));
    drivers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::testutil::*;

    /// A PC with this case type and board maker, both drivers on the drive, no chip read.
    fn pc(chassis: &str, vendor: &str) -> tempfile::TempDir {
        let t = temp_copy("sysroot-desktop");
        put_board(t.path(), chassis, vendor);
        t
    }

    #[test]
    fn only_desktop_boards_of_makers_whose_chips_the_drivers_know_are_offered_one() {
        for (chassis, vendor, want) in [
            ("3", "ASUSTeK COMPUTER INC.", vec![Nct6775]),
            ("3", "ASRock", vec![Nct6775, Nct6683]),
            ("7", "Micro-Star International Co., Ltd.", vec![Nct6683, Nct6775]),
            ("3", "Gigabyte Technology Co., Ltd.", vec![]), // mostly ITE chips
            ("3", "Dell Inc.", vec![]),
            ("3", "", vec![]),
            ("10", "ASUSTeK COMPUTER INC.", vec![]), // a laptop
            ("13", "ASUSTeK COMPUTER INC.", vec![]), // an all-in-one
            ("35", "ASRock", vec![]),                // a mini PC
            ("x", "ASRock", vec![]),
        ] {
            assert_eq!(could_help(pc(chassis, vendor).path()), want, "{chassis} {vendor}");
        }
        // Intel's own boards, of the kinds the driver's notes name; others with that maker's name say nothing.
        for (name, want) in [("DH87RL", vec![Nct6683]), ("DB85FL", vec![Nct6683]), ("DH87MC", vec![Nct6683]), ("NUC8i5BEB", vec![]), ("X79", vec![])] {
            let t = pc("3", "Intel Corporation");
            put(t.path(), "sys/class/dmi/id/board_name", &format!("{name}\n"));
            assert_eq!(could_help(t.path()), want, "{name}");
        }
        assert!(could_help(pc("3", "Intel Corporation").path()).is_empty());
        assert!(could_help(&fixture("sysroot-minimal")).is_empty(), "nothing is known: nothing is offered");
    }

    #[test]
    fn a_chip_that_is_already_read_or_a_driver_that_is_missing_means_no_offer() {
        // The programs that load it: in either of two places, and with the password window's own.
        let t = pc("3", "ASRock");
        std::fs::create_dir_all(t.path().join("usr/sbin")).unwrap();
        std::fs::rename(t.path().join("usr/bin/modprobe"), t.path().join("usr/sbin/modprobe")).unwrap();
        assert_eq!(could_help(t.path()).len(), 2);
        std::fs::remove_file(t.path().join("usr/bin/pkexec")).unwrap();
        assert!(could_help(t.path()).is_empty());
        put(t.path(), "usr/bin/pkexec", "");
        std::fs::remove_file(t.path().join("usr/sbin/modprobe")).unwrap();
        assert!(could_help(t.path()).is_empty());
        let t = pc("3", "ASRock");
        // The driver is not on this PC for the running kernel.
        std::fs::remove_file(t.path().join("usr/lib/modules/6.1.0-example/kernel/drivers/hwmon/nct6775.ko.zst")).unwrap();
        assert_eq!(could_help(t.path()), [Nct6683]);
        // Another driver has the chip, seen in either place.
        put(t.path(), "sys/class/hwmon/hwmon12/name", "it8628\n");
        assert!(could_help(t.path()).is_empty() && chip_is_read(t.path()));
        let t = pc("3", "ASRock");
        put(t.path(), "sys/devices/platform/nct6775.656/x", "");
        assert!(could_help(t.path()).is_empty());
        let t = pc("3", "ASRock");
        put(t.path(), "sys/module/nct6775/refcnt", "0\n");
        assert_eq!(loaded(t.path()), Some(Nct6775));
        assert!(could_help(t.path()).is_empty(), "loaded: it found its chip, so no other driver will");
    }

    #[test]
    fn what_was_tried_in_vain_is_not_offered_again() {
        let t = pc("7", "Micro-Star International Co., Ltd.");
        assert_eq!(not_in(could_help(t.path()), &["nct6683".into()]), [Nct6775]);
        assert!(not_in(could_help(t.path()), &["nct6683".into(), "nct6775".into()]).is_empty());
    }
}
