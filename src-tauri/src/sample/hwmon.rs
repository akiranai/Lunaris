//! Temperature chips under `/sys/class/hwmon`, found by their `name` file
//! because the `hwmonN` numbers change between boots and driver reloads.

use super::cards::Touch;
use super::read_trim;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hwmon {
    pub name: String,
    pub dir: PathBuf,
}

/// The number in `hwmonN`, so `hwmon2` sorts before `hwmon10`.
fn number_of(dir: &Path) -> u64 {
    dir.file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix("hwmon"))
        .and_then(|d| d.parse().ok())
        .unwrap_or(u64::MAX)
}

/// Every chip that has a `name`, ordered by the number in the directory name.
pub fn hwmons(root: &Path) -> Vec<Hwmon> {
    let Ok(rd) = fs::read_dir(root.join("sys/class/hwmon")) else { return Vec::new() };
    let mut out: Vec<Hwmon> = rd
        .flatten()
        .filter_map(|e| Some(Hwmon { name: read_trim(&e.path().join("name"))?, dir: e.path() }))
        .collect();
    out.sort_by(|a, b| number_of(&a.dir).cmp(&number_of(&b.dir)).then_with(|| a.dir.cmp(&b.dir)));
    out
}

/// `tempN_input` in degrees Celsius.
pub fn temp_c(h: &Hwmon, index: u32) -> Option<f32> {
    let milli = read_trim(&h.dir.join(format!("temp{index}_input")))?.parse::<i64>().ok()?;
    Some(milli as f32 / 1000.0)
}

/// A limit the chip names for one of its temperatures ("max", "crit", "emergency"), in degrees Celsius.
pub fn limit_c(h: &Hwmon, sensor: u32, which: &str) -> Option<f32> {
    let milli = read_trim(&h.dir.join(format!("temp{sensor}_{which}")))?.parse::<i64>().ok()?;
    Some(milli as f32 / 1000.0)
}

/// The processor's chip and temperature: AMD `k10temp`, else Intel `coretemp`; both use temp1.
fn cpu_chip(root: &Path) -> Option<(Hwmon, f32)> {
    let all = hwmons(root);
    ["k10temp", "coretemp"]
        .iter()
        .find_map(|want| all.iter().filter(|h| h.name == *want).find_map(|h| Some((h.clone(), temp_c(h, 1)?))))
}

/// Processor temperature.
pub fn cpu_temp_c(root: &Path) -> Option<f32> {
    cpu_chip(root).map(|(_, c)| c)
}

/// The heat the processor's own sensor calls critical, if it names one (`coretemp` does, most AMD ones do not).
pub fn cpu_crit_c(root: &Path) -> Option<f32> {
    limit_c(&cpu_chip(root)?.0, 1, "crit")
}

/// One reading per memory module that has a temperature chip (`spd5118`).
pub fn ram_temps_c(root: &Path) -> Vec<f32> {
    hwmons(root).iter().filter(|h| h.name == "spd5118").filter_map(|h| temp_c(h, 1)).collect()
}

/// One fan. A header that reports 0 has nothing plugged in or its fan stands still: `fans` leaves it out.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fan {
    /// The chip and the number, "nct6799/fan2": what tells two fans apart (their labels can be the same).
    #[serde(skip)]
    pub id: String,
    pub label: String,
    /// It sits on a graphics card. Those stop by themselves when the card is cool, or whenever its driver likes.
    #[serde(skip)]
    pub graphics: bool,
    pub rpm: u32,
    /// The fastest this fan has been seen since Lunaris started (filled in by the collector).
    pub max_rpm: u32,
    /// The temperature it sits next to, a guess from its name (filled in by the collector).
    pub follows: Option<super::fanheat::Follows>,
}

/// One voltage the board names, in volts, as the board reports it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Volt {
    pub label: String,
    pub volts: f32,
}

/// The numbers N for which `<prefix>N_input` exists, ascending.
fn indices(h: &Hwmon, prefix: &str) -> Vec<u32> {
    let Ok(rd) = fs::read_dir(&h.dir) else { return Vec::new() };
    let mut out: Vec<u32> = rd
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let d = n.strip_prefix(prefix)?.strip_suffix("_input")?;
            if d.is_empty() || !d.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            d.parse().ok()
        })
        .collect();
    out.sort_unstable();
    out
}

/// The text of `<prefix>N_label`, if the chip has one with something in it.
fn label(h: &Hwmon, prefix: &str, n: u32) -> Option<String> {
    read_trim(&h.dir.join(format!("{prefix}{n}_label"))).filter(|l| !l.is_empty())
}

/// Chips that are a graphics card; their voltages are not the board's.
const GPU_CHIPS: [&str; 5] = ["amdgpu", "radeon", "nouveau", "i915", "xe"];

/// The name of a USB device without the count it gets anew at each start and each time it is plugged in
/// ("0003:1E71:2007.0005"); None when it has no such count.
fn uncounted(name: &str) -> Option<&str> {
    let (device, n) = name.split_once('.')?;
    (device.matches(':').count() == 2 && n.len() == 4 && n.bytes().all(|b| b.is_ascii_hexdigit())).then_some(device)
}

/// What the chip is connected to, as the system names it: the device, or the socket of one that is only counted.
fn socket(h: &Hwmon) -> Option<String> {
    let link = h.dir.join("device");
    let at = fs::canonicalize(&link).or_else(|_| fs::read_link(&link)).ok()?;
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    let device = name(&at)?;
    if uncounted(&device).is_some() { name(at.parent()?) } else { Some(device) }
}

/// Ends what an id shows of a chip that nothing tells from another one of its name; the rest holds until the next start.
pub const ONLY_NOW: char = '~';

/// A chip's name; where two chips have the same one, also where each is connected. When that is the same too, an id that
/// no chip has after the next start: which is which cannot be told then.
fn chip_id(h: &Hwmon, all: &[Hwmon]) -> String {
    let equal = || all.iter().filter(|o| o.name == h.name && o.dir != h.dir);
    if equal().next().is_none() {
        return h.name.clone();
    }
    match socket(h) {
        Some(at) if equal().all(|o| socket(o).as_ref() != Some(&at)) => format!("{}@{at}", h.name),
        _ => {
            let start = h.dir.ancestors().nth(4).and_then(|root| read_trim(&root.join("proc/sys/kernel/random/boot_id"))).unwrap_or_default();
            let device = fs::read_link(h.dir.join("device")).unwrap_or_default();
            format!("{}@{}{ONLY_NOW}{start} {}", h.name, h.dir.file_name().unwrap_or_default().to_string_lossy(), device.file_name().unwrap_or_default().to_string_lossy())
        }
    }
}

/// Where the chip of the fan `id` sits, the same after every restart: the board's name and the chip's path in the system,
/// without the count of a USB device. None when the system names no place for it, or the same one for two.
pub fn place_of(root: &Path, id: &str) -> Option<String> {
    let chip = id.rsplit_once('/').map(|(c, _)| c).filter(|c| !c.contains(ONLY_NOW))?;
    let chips = hwmons(root);
    let at = fs::canonicalize(chips.iter().find(|h| chip_id(h, &chips) == chip)?.dir.join("device")).ok()?;
    let sys = fs::canonicalize(root.join("sys")).ok()?;
    let parts: Vec<String> = at.strip_prefix(&sys).ok()?.iter().map(|p| p.to_string_lossy()).map(|p| uncounted(&p).unwrap_or(&p).to_string()).collect();
    let board = |what: &str| read_trim(&root.join("sys/class/dmi/id").join(what)).unwrap_or_default();
    Some(format!("{} {}: {}", board("board_vendor"), board("board_name"), parts.join("/")).chars().take(400).collect())
}

/// Readings outside these are a broken sensor or a wrong scale, not a measurement: never shown.
pub const MAX_RPM: u32 = 30_000;
pub const MAX_VOLTS: f32 = 30.0;

/// Every fan from 1 to 30000 rpm on any chip, named by its label file or "Fan N".
pub fn fans(root: &Path) -> Vec<Fan> {
    let mut out = all_fans(root);
    out.retain(|f| f.rpm > 0);
    out
}

/// The same with the ones that read 0: nothing is plugged in there, or the fan stands still. Without the fans of a
/// graphics card that sleeps or could: reading one would wake it or keep it awake.
pub fn all_fans(root: &Path) -> Vec<Fan> {
    let alone = super::cards::left_alone(root);
    let touch = |card: &str| if alone.iter().any(|a| a == card) { Touch::Asleep } else { Touch::Ask };
    fans_with(root, &touch, &[]).into_iter().map(|(_, f)| f).collect()
}

/// A fan, and the address of the graphics card it sits on.
pub type CardFan = (Option<String>, Fan);

/// Every fan, asking each graphics card only as `touch` says for its address. A card that rests keeps the fans it had
/// in `last`, one that sleeps has none.
pub fn fans_with(root: &Path, touch: &dyn Fn(&str) -> Touch, last: &[CardFan]) -> Vec<CardFan> {
    let mut out = Vec::new();
    let chips = hwmons(root);
    for h in &chips {
        let graphics = GPU_CHIPS.contains(&h.name.as_str());
        let card = if graphics { super::cards::address_of(&h.dir) } else { None };
        match card.as_deref().map_or(Touch::Ask, touch) {
            Touch::Ask => {}
            Touch::Rest => {
                out.extend(last.iter().filter(|(c, _)| *c == card).cloned());
                continue;
            }
            Touch::Asleep => continue,
        }
        let fans = indices(h, "fan");
        let chip = if fans.is_empty() { String::new() } else { chip_id(h, &chips) };
        for n in fans {
            let Some(rpm) = read_trim(&h.dir.join(format!("fan{n}_input"))).and_then(|v| v.parse::<u32>().ok()) else { continue };
            if rpm <= MAX_RPM {
                out.push((card.clone(), Fan { id: format!("{chip}/fan{n}"), label: label(h, "fan", n).unwrap_or_else(|| format!("Fan {n}")), graphics, rpm, max_rpm: rpm, follows: None }));
            }
        }
    }
    out
}

/// Voltages that have a label file, on chips that are not a graphics card; the
/// file holds millivolts. An input without a name is never shown, nor one outside 0 to 30 V.
pub fn volts(root: &Path) -> Vec<Volt> {
    let mut out = Vec::new();
    for h in hwmons(root).iter().filter(|h| !GPU_CHIPS.contains(&h.name.as_str())) {
        for n in indices(h, "in") {
            let Some(name) = label(h, "in", n) else { continue };
            let Some(milli) = read_trim(&h.dir.join(format!("in{n}_input"))).and_then(|v| v.parse::<i64>().ok()) else { continue };
            let volts = milli as f32 / 1000.0;
            if (0.0..=MAX_VOLTS).contains(&volts) {
                out.push(Volt { label: name, volts });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::testutil::*;

    #[test]
    fn finds_every_named_chip() {
        let names: Vec<String> = hwmons(&fixture("sysroot-desktop")).into_iter().map(|h| h.name).collect();
        assert_eq!(
            names,
            ["nvme", "nvme", "hidpp_battery_0", "prom21_xhci", "k10temp", "asus", "r8169_0_800:00", "spd5118", "spd5118", "amdgpu"]
        );
    }

    #[test]
    fn chips_are_ordered_by_number_not_text() {
        let t = tempfile::tempdir().unwrap();
        for n in [10, 2, 1, 9] {
            put(t.path(), &format!("sys/class/hwmon/hwmon{n}/name"), &format!("chip{n}\n"));
        }
        let names: Vec<String> = hwmons(t.path()).into_iter().map(|h| h.name).collect();
        assert_eq!(names, ["chip1", "chip2", "chip9", "chip10"]);
    }

    #[test]
    fn cpu_and_ram_temperatures() {
        let root = fixture("sysroot-desktop");
        assert_eq!(cpu_temp_c(&root), Some(68.5));
        assert_eq!(ram_temps_c(&root), vec![46.0, 44.75]);
        let k = hwmons(&root).into_iter().find(|h| h.name == "k10temp").unwrap();
        assert_eq!(temp_c(&k, 3), Some(53.75));
        assert_eq!(temp_c(&k, 2), None);
    }

    #[test]
    fn intel_coretemp_is_the_fallback() {
        let t = tempfile::tempdir().unwrap();
        put(t.path(), "sys/class/hwmon/hwmon0/name", "coretemp\n");
        put(t.path(), "sys/class/hwmon/hwmon0/temp1_input", "55000\n");
        assert_eq!((cpu_temp_c(t.path()), cpu_crit_c(t.path())), (Some(55.0), None));
        put(t.path(), "sys/class/hwmon/hwmon0/temp1_crit", "100000\n");
        assert_eq!(cpu_crit_c(t.path()), Some(100.0));
    }

    #[test]
    fn minimal_root_has_nothing() {
        let root = fixture("sysroot-minimal");
        assert!(hwmons(&root).is_empty());
        assert_eq!(cpu_temp_c(&root), None);
        assert!(ram_temps_c(&root).is_empty());
        assert!(fans(&root).is_empty() && volts(&root).is_empty());
    }

    #[test]
    fn hwmon_found_by_name_regardless_of_number() {
        let t = temp_copy("sysroot-desktop");
        let base = t.path().join("sys/class/hwmon");
        fs::rename(base.join("hwmon4"), base.join("hwmon17")).unwrap();
        assert_eq!(cpu_temp_c(t.path()), Some(68.5));
        assert!(hwmons(t.path()).iter().any(|h| h.name == "k10temp" && h.dir.ends_with("hwmon17")));
    }

    #[test]
    fn reader_survives_vanished_file() {
        let t = temp_copy("sysroot-desktop");
        fs::remove_file(t.path().join("sys/class/hwmon/hwmon4/temp1_input")).unwrap();
        assert_eq!(cpu_temp_c(t.path()), None);
        fs::remove_dir_all(t.path().join("sys/class/hwmon/hwmon7")).unwrap();
        assert_eq!(ram_temps_c(t.path()), vec![44.75]);
        // garbage content is also just "no reading"
        put(t.path(), "sys/class/hwmon/hwmon8/temp1_input", "not a number\n");
        assert!(ram_temps_c(t.path()).is_empty());
    }

    #[test]
    fn the_desktop_without_a_board_driver_reports_no_fans_or_voltages() {
        let root = fixture("sysroot-desktop");
        assert!(volts(&root).is_empty()); // only the amdgpu chip has inN_input
        assert!(fans(&root).is_empty());
    }

    #[test]
    fn fans_are_the_ones_above_zero_named_by_label_or_number() {
        let f = fans(&fixture("sysroot-board"));
        let got: Vec<(&str, u32)> = f.iter().map(|x| (x.label.as_str(), x.rpm)).collect();
        // fan3 is 0 (nothing plugged in) and fan4 is 0 even though it has a label; fan10 sorts after fan5.
        assert_eq!(got, [("CPU Fan", 1204), ("Fan 2", 812), ("Pump", 640), ("Fan 10", 905)]);
    }

    #[test]
    fn voltages_need_a_label_and_are_given_in_volts() {
        let v = volts(&fixture("sysroot-board"));
        let got: Vec<(&str, f32)> = v.iter().map(|x| (x.label.as_str(), x.volts)).collect();
        // in3 has no label file, so it is not shown; the graphics chip's vddgfx is not the board's.
        assert_eq!(got, [("Vcore", 1.008), ("+12V", 12.096), ("AVCC", 3.328), ("+5V", 5.04)]);
    }

    #[test]
    fn odd_fan_and_voltage_files_are_just_missing_readings() {
        let t = tempfile::tempdir().unwrap();
        let c = "sys/class/hwmon/hwmon0";
        put(t.path(), &format!("{c}/name"), "nct6799\n");
        put(t.path(), &format!("{c}/fan1_input"), "not a number\n");
        put(t.path(), &format!("{c}/fan2_input"), "-5\n");
        put(t.path(), &format!("{c}/fan3_input"), "700\n");
        put(t.path(), &format!("{c}/fan3_label"), "   \n"); // an empty label falls back to the number
        put(t.path(), &format!("{c}/fanx_input"), "900\n");
        put(t.path(), &format!("{c}/in0_label"), "Vcore\n"); // label but no input
        put(t.path(), &format!("{c}/in1_input"), "garbage\n");
        put(t.path(), &format!("{c}/in1_label"), "AVCC\n");
        assert_eq!(fans(t.path()), vec![Fan { id: "nct6799/fan3".into(), label: "Fan 3".into(), graphics: false, rpm: 700, max_rpm: 700, follows: None }]);
        assert!(volts(t.path()).is_empty());
    }

    #[test]
    fn implausible_readings_are_dropped_and_the_edges_are_kept() {
        let t = tempfile::tempdir().unwrap();
        let c = "sys/class/hwmon/hwmon0";
        put(t.path(), &format!("{c}/name"), "nct6799\n");
        for (n, v) in [(1, "65535"), (2, "4294967295"), (3, "30001"), (4, "30000"), (5, "1"), (6, "0")] {
            put(t.path(), &format!("{c}/fan{n}_input"), &format!("{v}\n"));
        }
        for (n, v) in [(0, "-12000"), (1, "30001"), (2, "9223372036854775807"), (3, "30000"), (4, "0"), (5, "-1")] {
            put(t.path(), &format!("{c}/in{n}_input"), &format!("{v}\n"));
            put(t.path(), &format!("{c}/in{n}_label"), &format!("V{n}\n"));
        }
        let f: Vec<u32> = fans(t.path()).iter().map(|x| x.rpm).collect();
        assert_eq!(f, [30000, 1]);
        let v: Vec<(String, f32)> = volts(t.path()).into_iter().map(|x| (x.label, x.volts)).collect();
        assert_eq!(v, [("V3".to_string(), 30.0), ("V4".to_string(), 0.0)]);
    }

    #[test]
    fn a_fan_on_a_graphics_chip_counts_but_its_voltages_do_not() {
        let t = temp_copy("sysroot-desktop");
        put(t.path(), "sys/class/hwmon/hwmon9/in0_input", "1200\n"); // hwmon9 is the amdgpu chip
        put(t.path(), "sys/class/hwmon/hwmon9/in0_label", "vddgfx\n");
        put(t.path(), "sys/class/hwmon/hwmon9/fan1_input", "900\n");
        assert!(volts(t.path()).is_empty());
        assert_eq!(fans(t.path()), vec![Fan { id: "amdgpu/fan1".into(), label: "Fan 1".into(), graphics: true, rpm: 900, max_rpm: 900, follows: None }]);
    }

    #[test]
    fn a_fan_is_known_by_its_chip_and_number_and_two_chips_of_one_kind_by_where_they_sit() {
        let t = tempfile::tempdir().unwrap();
        for (n, name, at) in [(0, "nct6799", "platform/nct6775.656"), (1, "examplehub", "usb1/1-2"), (2, "examplehub", "usb1/1-4"), (3, "xe", "pci/0000:03:00.0")] {
            let c = format!("sys/class/hwmon/hwmon{n}");
            put(t.path(), &format!("{c}/name"), &format!("{name}\n"));
            put(t.path(), &format!("{c}/fan1_input"), "900\n");
            put(t.path(), &format!("sys/devices/{at}/uevent"), "");
            std::os::unix::fs::symlink(t.path().join("sys/devices").join(at), t.path().join(&c).join("device")).unwrap();
        }
        let got: Vec<(String, bool)> = fans(t.path()).into_iter().map(|f| (f.id, f.graphics)).collect();
        assert_eq!(got, [("nct6799/fan1".to_string(), false), ("examplehub@1-2/fan1".to_string(), false), ("examplehub@1-4/fan1".to_string(), false), ("xe/fan1".to_string(), true)]);
    }

    #[test]
    fn a_fans_place_stays_the_same_over_restarts_and_changes_with_the_board_or_the_socket() {
        let pc = |board: &str, n: u32, count: &str, port: &str| {
            let t = tempfile::tempdir().unwrap();
            put(t.path(), "sys/class/dmi/id/board_vendor", "Example\n");
            put(t.path(), "sys/class/dmi/id/board_name", &format!("{board}\n"));
            for (i, name, at) in [(n, "nct6799", "platform/nct6775.656".to_string()), (n + 1, "examplehub", format!("pci0000:00/usb1/{port}/{port}:1.0/0003:1E71:2007.{count}"))] {
                let c = format!("sys/class/hwmon/hwmon{i}");
                put(t.path(), &format!("{c}/name"), &format!("{name}\n"));
                put(t.path(), &format!("sys/devices/{at}/uevent"), "");
                std::os::unix::fs::symlink(t.path().join("sys/devices").join(at), t.path().join(&c).join("device")).unwrap();
            }
            put(t.path(), "sys/class/hwmon/hwmon99/name", "nowhere\n");
            ["nct6799/fan2", "examplehub/fan1", "nowhere/fan1", "gone/fan1"].map(|id| place_of(t.path(), id))
        };
        let [board, hub, nowhere, gone] = pc("BOARD A", 2, "0005", "1-4");
        assert_eq!(board.as_deref(), Some("Example BOARD A: devices/platform/nct6775.656"));
        assert_eq!(hub.as_deref(), Some("Example BOARD A: devices/pci0000:00/usb1/1-4/1-4:1.0/0003:1E71:2007"));
        assert_eq!((nowhere, gone), (None, None));
        assert_eq!(pc("BOARD A", 7, "0011", "1-4")[..2], [board.clone(), hub.clone()], "other numbers, the same chips");
        let other = pc("BOARD A", 2, "0005", "1-2");
        assert!(other[0] == board && other[1] != hub, "the hub is in another socket, or it is another hub");
        assert!(pc("BOARD B", 2, "0005", "1-4")[0] != board);
    }

    #[test]
    fn a_fan_that_reads_zero_is_only_in_the_full_list() {
        let root = fixture("sysroot-board");
        assert_eq!(all_fans(&root).iter().filter(|f| f.rpm == 0).map(|f| f.id.rsplit('/').next().unwrap().to_string()).collect::<Vec<_>>(), ["fan3", "fan4", "fan1"], "two empty headers and the graphics card's own");
        assert!(fans(&root).iter().all(|f| f.rpm > 0));
    }

    #[test]
    fn the_fans_of_a_resting_card_are_the_last_ones_and_a_sleeping_card_is_not_read() {
        use crate::sample::cards::tests::{laptop, DGPU};
        let pc = laptop((crate::sample::cards::AMD, 0x7480), "amdgpu", Some(5000));
        let fan = |chip: &str, rpm: &str| put(pc.root(), &format!("sys/class/hwmon/{chip}/fan1_input"), rpm);
        put(pc.root(), "sys/class/hwmon/hwmon1/name", "examplehub\n");
        put(pc.root(), "sys/class/hwmon/hwmon2/name", "amdgpu\n");
        std::os::unix::fs::symlink(format!("../../../bus/pci/devices/{DGPU}"), pc.root().join("sys/class/hwmon/hwmon2/device")).unwrap();
        fan("hwmon1", "800\n");
        fan("hwmon2", "1500\n");
        let read = |t: Touch, last: &[CardFan]| fans_with(pc.root(), &|_| t, last);
        let rpms = |f: &[CardFan]| f.iter().map(|(_, f)| f.rpm).collect::<Vec<_>>();
        let first = read(Touch::Ask, &[]);
        assert_eq!((rpms(&first), first[1].0.as_deref()), (vec![800, 1500], Some(DGPU)));
        fan("hwmon1", "900\n");
        fan("hwmon2", "9999\n"); // would show if it were read
        assert_eq!(rpms(&read(Touch::Rest, &first)), [900, 1500]);
        assert_eq!(rpms(&read(Touch::Asleep, &first)), [900]);
        assert_eq!(fans(pc.root()).iter().map(|f| f.rpm).collect::<Vec<_>>(), [900], "a reader without a count of its own leaves it alone");
    }

    /// Two equal USB hubs, each at a port with the running number its device got at this start; `boot` tells the starts apart.
    fn hubs(boot: &str, at: &[(&str, &str)]) -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        put(t.path(), "sys/class/dmi/id/board_name", "BOARD\n");
        put(t.path(), "proc/sys/kernel/random/boot_id", &format!("{boot}\n"));
        for (i, (port, count)) in at.iter().enumerate() {
            let real = format!("sys/devices/{port}/0003:1E71:2007.{count}");
            put(t.path(), &format!("{real}/uevent"), "");
            let c = format!("sys/class/hwmon/hwmon{i}");
            put(t.path(), &format!("{c}/name"), "examplehub\n");
            put(t.path(), &format!("{c}/fan1_input"), &format!("{}\n", 900 + port.len() + usize::from(port.contains("1-4"))));
            std::os::unix::fs::symlink(t.path().join(real), t.path().join(&c).join("device")).unwrap();
        }
        t
    }

    #[test]
    fn a_fan_on_one_of_two_equal_hubs_keeps_its_id_when_the_running_numbers_change() {
        let ids = |boot: &str, at: &[(&str, &str)]| {
            let t = hubs(boot, at);
            let mut f: Vec<_> = all_fans(t.path()).into_iter().map(|f| (f.rpm, f.id.clone(), place_of(t.path(), &f.id))).collect();
            f.sort();
            f
        };
        let (a, b) = ("pci0000:00/usb1/1-2/1-2:1.0", "pci0000:00/usb1/1-4/1-4:1.0");
        let first = ids("one", &[(a, "0005"), (b, "0006")]);
        assert_eq!(first.iter().map(|f| f.1.as_str()).collect::<Vec<_>>(), ["examplehub@1-2:1.0/fan1", "examplehub@1-4:1.0/fan1"]);
        assert!(first[0].2.is_some() && first[0].2 != first[1].2);
        // The numbers change places, others come, and the chips are found in another order.
        assert_eq!(ids("two", &[(a, "0006"), (b, "0005")]), first);
        assert_eq!(ids("three", &[(b, "0009"), (a, "000A")]), first);
    }

    #[test]
    fn equal_hubs_that_nothing_tells_apart_never_share_an_id_nor_keep_one_over_a_start() {
        let at = [("virtual/uhid", "0005"), ("virtual/uhid", "0006")];
        let ids = |boot: &str| all_fans(hubs(boot, &at).path()).into_iter().map(|f| f.id).collect::<Vec<_>>();
        let (one, two) = (ids("one"), ids("two"));
        assert_eq!(one, ids("one"), "the same as long as the PC is on");
        assert!(one[0] != one[1] && one.iter().all(|id| !two.contains(id)), "{one:?} {two:?}");
        let t = hubs("one", &at);
        assert_eq!(place_of(t.path(), &one[0]), None, "nothing is remembered of them");
        // Two equal chips without any device behind them are no better.
        let t = tempfile::tempdir().unwrap();
        for n in [3, 4] {
            put(t.path(), &format!("sys/class/hwmon/hwmon{n}/name"), "nowhere\n");
            put(t.path(), &format!("sys/class/hwmon/hwmon{n}/fan1_input"), "900\n");
        }
        let got: Vec<_> = all_fans(t.path()).into_iter().map(|f| f.id).collect();
        assert!(got.len() == 2 && got[0] != got[1] && place_of(t.path(), &got[0]).is_none(), "{got:?}");
    }
}
