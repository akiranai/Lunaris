//! Reading drive health from the system disk service (UDisks2) with `busctl`.
//! Plain reads only: nothing here asks the drive to do anything (no
//! `SmartUpdate`, no self-test) and nothing needs a password.

use super::selftest::{Iface, SelfTestState, Target};
use super::verdict::{verdict, DriveKind, RawDrive};
use super::DriveHealth;
use crate::runner::Runner;
use serde_json::Value;
use std::path::Path;

pub(crate) const BUS: &str = "org.freedesktop.UDisks2";
pub(crate) const ROOT: &str = "/org/freedesktop/UDisks2";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const ATA: &str = "org.freedesktop.UDisks2.Drive.Ata";
const NVME: &str = "org.freedesktop.UDisks2.NVMe.Controller";
pub const ATA_IFACE: &str = ATA;
pub const NVME_IFACE: &str = NVME;
pub const SERVICE: &str = BUS;
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const PARTITION: &str = "org.freedesktop.UDisks2.Partition";

fn argv(parts: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = ["/usr/bin/busctl", "--system", "--json=short", "--timeout=4", "--allow-interactive-authorization=no"].iter().map(|s| s.to_string()).collect();
    v.extend(parts.iter().map(|s| s.to_string()));
    v
}

/// One `busctl --json=short call` answer: the first returned value, `None` on any failure.
pub(crate) fn call(runner: &dyn Runner, parts: &[&str]) -> Option<Value> {
    let out = runner.run_c_locale(&argv(parts)).ok()?;
    if out.status != 0 {
        return None;
    }
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("data")?.get(0).cloned()
}

pub(crate) fn prop<'a>(ifaces: &'a Value, iface: &str, name: &str) -> Option<&'a Value> {
    ifaces.get(iface)?.get(name)?.get("data")
}

pub(crate) fn text(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or("").chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string()
}

pub(crate) fn non_neg(v: Option<&Value>) -> Option<u64> {
    let v = v?;
    v.as_u64().or_else(|| v.as_i64().and_then(|i| u64::try_from(i).ok()))
}

/// A byte array ("ay") holding a NUL-ended name.
pub(crate) fn byte_string(v: Option<&Value>) -> Option<String> {
    let bytes: Vec<u8> = v?.as_array()?.iter().map(|b| b.as_u64().and_then(|n| u8::try_from(n).ok())).collect::<Option<_>>()?;
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8(bytes[..end].to_vec()).ok()
}

fn celsius(kelvin: Option<f64>) -> Option<f32> {
    let c = kelvin? - 273.15;
    (c > -50.0 && c < 200.0 && kelvin? > 0.0).then_some(c as f32)
}

/// Short, stable name for a drive: a hash of its serial and this install's random
/// salt, so the serial is never kept or shown and the id cannot be tried back to it.
pub fn short_id(serial: &str, fallback: &str, salt: &str) -> String {
    let basis = if serial.is_empty() { fallback } else { serial };
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in b"lunaris-drive:".iter().chain(salt.as_bytes()).chain(b":").chain(basis.as_bytes()) {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:010x}", h & 0xff_ffff_ffff)
}

/// A drive object path is only passed on when it has the shape the service gives.
fn safe_drive_path(p: &str) -> bool {
    p.strip_prefix(&format!("{ROOT}/drives/")).is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

fn whole_disk_device(objects: &serde_json::Map<String, Value>, drive_path: &str) -> String {
    let mut found: Vec<(&String, String)> = objects
        .iter()
        .filter(|(_, i)| i.get(PARTITION).is_none() && prop(i, BLOCK, "Drive").and_then(Value::as_str) == Some(drive_path))
        .filter_map(|(p, i)| byte_string(prop(i, BLOCK, "Device")).map(|d| (p, d)))
        .collect();
    found.sort();
    found.into_iter().next().map(|(_, d)| d).unwrap_or_default()
}

/// The kernel's own serial number (`None` where it gives none) and model name of a physical disk under `block`
/// (`/sys/block`); `None` for anything that is not one.
pub(crate) fn kernel_disk(block: &Path, name: &str) -> Option<(Option<String>, String)> {
    let read = |what: &str| std::fs::read_to_string(block.join(name).join(what)).map(|t| t.trim().to_string()).unwrap_or_default();
    if !block.join(name).join("device").is_dir() || read("hidden") == "1" {
        return None;
    }
    // Empty or only zeros is a maker's placeholder, not a serial.
    let serial = Some(read("device/serial")).filter(|s| s.bytes().any(|b| b.is_ascii_alphanumeric() && b != b'0'));
    Some((serial, read("device/model")))
}

/// Fills in the device of every card that has none: some versions of the disk service (2.12.1) do not say which block
/// device is an NVMe drive. The kernel does, by the serial number; where it gives no serial, by the model. A match must be
/// the only one on both sides; otherwise the card stays without a device.
pub fn name_devices(drives: &mut [DriveHealth], block: &Path, salt: &str) {
    if drives.iter().all(|d| !d.device.is_empty()) {
        return;
    }
    let names = std::fs::read_dir(block).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok());
    // (device, the id its serial gives, model)
    let disks: Vec<(String, Option<String>, String)> = names
        .filter_map(|n| kernel_disk(block, &n).map(|(serial, model)| (format!("/dev/{n}"), serial.map(|s| short_id(&s, "", salt)), model)))
        .collect();
    for i in 0..drives.len() {
        let id = drives[i].id.clone();
        let hits: Vec<_> = disks.iter().filter(|d| d.1.as_ref() == Some(&id)).collect();
        if let ([hit], true, 1) = (hits.as_slice(), drives[i].device.is_empty(), drives.iter().filter(|d| d.id == id).count()) {
            if drives.iter().all(|d| d.device != hit.0) {
                drives[i].device = hit.0.clone();
            }
        }
    }
    let free: Vec<_> = disks.iter().filter(|d| drives.iter().all(|c| c.device != d.0)).collect();
    let open: Vec<String> = drives.iter().filter(|d| d.device.is_empty()).map(|d| d.model.clone()).collect();
    for card in drives.iter_mut().filter(|d| d.device.is_empty() && !d.model.is_empty()) {
        let hits: Vec<_> = free.iter().filter(|d| d.2 == card.model).collect();
        if let ([hit], 1) = (hits.as_slice(), open.iter().filter(|m| **m == card.model).count()) {
            if hit.1.is_none() {
                card.device = hit.0.clone();
            }
        }
    }
}

/// `false` when the drive did not give them this time.
fn nvme_numbers(runner: &dyn Runner, path: &str, raw: &mut RawDrive, h: &mut DriveHealth) -> bool {
    let Some(a) = call(runner, &["call", BUS, path, NVME, "SmartGetAttributes", "a{sv}", "0"]).filter(Value::is_object) else { return false };
    let n = |k: &str| non_neg(a.get(k).and_then(|x| x.get("data")));
    raw.attributes_read = true;
    raw.wear_pct = n("percent_used").and_then(|x| u8::try_from(x).ok());
    raw.spare_pct = n("avail_spare").and_then(|x| u8::try_from(x).ok());
    raw.spare_threshold_pct = n("spare_thresh").and_then(|x| u8::try_from(x).ok());
    raw.media_errors = n("media_errors");
    raw.warning_temp_minutes = n("warning_temp_time");
    raw.critical_temp_minutes = n("critical_temp_time");
    h.written_bytes = n("total_data_written");
    h.power_cycles = n("power_cycles");
    h.unsafe_shutdowns = n("unsafe_shutdowns");
    true
}

/// SATA attribute rows are `[id, name, flags, value, worst, threshold, pretty, unit, extra]`. `false` as above.
fn sata_numbers(runner: &dyn Runner, path: &str, raw: &mut RawDrive, h: &mut DriveHealth) -> bool {
    let Some(rows) = call(runner, &["call", BUS, path, ATA, "SmartGetAttributes", "a{sv}", "0"]) else { return false };
    let Some(rows) = rows.as_array() else { return false };
    let find = |id: u64| rows.iter().filter_map(Value::as_array).find(|r| r.first().and_then(Value::as_u64) == Some(id));
    // Wear is read only from an attribute that is known by id AND name to be a wear
    // gauge counting down from 100; a value of 0 then means fully worn. Anything
    // else (a vendor reusing the id) is "not reported". Data written is not read
    // for SATA: the unit of that attribute differs between makers.
    const WEAR: [(u64, &str); 3] = [(177, "wear_leveling_count"), (231, "ssd_life_left"), (233, "media_wearout_indicator")];
    raw.wear_pct = WEAR.iter().find_map(|(id, name)| {
        let r = find(*id)?;
        let given = r.get(1)?.as_str()?.to_ascii_lowercase().replace('-', "_");
        if given != *name {
            return None;
        }
        match r.get(3)?.as_u64()? {
            v @ 0..=100 => Some((100 - v) as u8),
            _ => None,
        }
    });
    h.power_cycles = find(12).and_then(|r| non_neg(r.get(6)));
    true
}

/// The self-test state held by one drive interface (`None` when the drive cannot run one).
fn selftest_in(ifaces: &Value, iface: &str, supported: bool) -> Option<SelfTestState> {
    if !supported {
        return None;
    }
    let status = prop(ifaces, iface, "SmartSelftestStatus")?.as_str()?;
    let remaining = prop(ifaces, iface, "SmartSelftestPercentRemaining").and_then(Value::as_i64).and_then(|n| i32::try_from(n).ok());
    Some(SelfTestState::from_raw(status, remaining))
}

/// The drives that have a self-test (and the ones that have not), by their short id. The object
/// path stays inside the backend: it holds the drive's serial number.
pub fn read_targets(runner: &dyn Runner, salt: &str) -> Option<Vec<Target>> {
    let all = call(runner, &["call", BUS, ROOT, "org.freedesktop.DBus.ObjectManager", "GetManagedObjects"])?;
    let objects = all.as_object()?;
    let mut out = Vec::new();
    for (path, ifaces) in objects {
        if !path.starts_with(&format!("{ROOT}/drives/")) || !safe_drive_path(path) {
            continue;
        }
        if non_neg(prop(ifaces, DRIVE, "Size")).unwrap_or(0) == 0 || prop(ifaces, DRIVE, "Optical").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let (model, serial) = (text(prop(ifaces, DRIVE, "Model")), text(prop(ifaces, DRIVE, "Serial")));
        let (iface, supported) = if ifaces.get(NVME).is_some() {
            (Iface::Nvme, true)
        } else if ifaces.get(ATA).is_some() {
            (Iface::Ata, prop(ifaces, ATA, "SmartSupported").and_then(Value::as_bool) == Some(true))
        } else {
            continue;
        };
        let has_property = prop(ifaces, iface.name(), "SmartSelftestStatus").is_some();
        out.push(Target { id: short_id(&serial, path, salt), path: path.clone(), model: if model.is_empty() { "Unnamed drive".into() } else { model }, iface, supported: supported && has_property });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Some(out)
}

/// One drive's self-test status and percent remaining, read without a password.
pub fn read_selftest(runner: &dyn Runner, t: &Target) -> Option<SelfTestState> {
    let a = argv(&["get-property", BUS, &t.path, t.iface.name(), "SmartSelftestStatus", "SmartSelftestPercentRemaining"]);
    let out = runner.run_c_locale(&a).ok()?;
    if out.status != 0 {
        return None;
    }
    // One JSON value per line: the status word, then the percent remaining.
    let mut lines = std::str::from_utf8(&out.stdout).ok()?.lines().filter(|l| !l.trim().is_empty());
    let status: Value = serde_json::from_str(lines.next()?).ok()?;
    let remaining: Option<i32> = lines.next().and_then(|l| serde_json::from_str::<Value>(l).ok()).and_then(|v| v.get("data")?.as_i64()).and_then(|n| i32::try_from(n).ok());
    Some(SelfTestState::from_raw(status.get("data")?.as_str()?, remaining))
}

/// Every physical drive the disk service knows, or `None` when the service cannot be asked at all.
pub fn read_drives(runner: &dyn Runner, salt: &str) -> Option<Vec<DriveHealth>> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    read_drives_at(runner, salt, now)
}

/// As `read_drives`, with the current time given (for the age of each reading).
pub fn read_drives_at(runner: &dyn Runner, salt: &str, now_s: u64) -> Option<Vec<DriveHealth>> {
    let all = call(runner, &["call", BUS, ROOT, "org.freedesktop.DBus.ObjectManager", "GetManagedObjects"])?;
    let objects = all.as_object()?;
    let mut out = Vec::new();
    for (path, ifaces) in objects {
        if !path.starts_with(&format!("{ROOT}/drives/")) {
            continue;
        }
        let size = non_neg(prop(ifaces, DRIVE, "Size")).unwrap_or(0);
        if size == 0 || prop(ifaces, DRIVE, "Optical").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let (model, serial) = (text(prop(ifaces, DRIVE, "Model")), text(prop(ifaces, DRIVE, "Serial")));
        let mut raw = RawDrive::default();
        let mut h = DriveHealth { id: short_id(&serial, path, salt), model: if model.is_empty() { "Unnamed drive".into() } else { model }, device: whole_disk_device(objects, path), ..DriveHealth::default() };
        let safe = safe_drive_path(path);
        if ifaces.get(NVME).is_some() {
            raw.kind = DriveKind::Nvme;
            h.selftest = selftest_in(ifaces, NVME, true);
            raw.selftest = h.selftest.as_ref().map(|t| t.status.clone());
            raw.has_health = non_neg(prop(ifaces, NVME, "SmartUpdated")).unwrap_or(0) > 0;
            raw.critical_warnings = prop(ifaces, NVME, "SmartCriticalWarning").and_then(Value::as_array).map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect());
            h.power_on_hours = non_neg(prop(ifaces, NVME, "SmartPowerOnHours")).filter(|h| *h > 0);
            h.temp_c = celsius(prop(ifaces, NVME, "SmartTemperature").and_then(Value::as_f64));
            h.updated_s = non_neg(prop(ifaces, NVME, "SmartUpdated")).filter(|t| *t > 0);
            raw.reading_age_days = h.updated_s.map(|t| now_s.saturating_sub(t) / 86_400);
            if safe && raw.has_health {
                h.partial = !nvme_numbers(runner, path, &mut raw, &mut h) || raw.critical_warnings.is_none();
            }
        } else if ifaces.get(ATA).is_some() {
            raw.kind = DriveKind::Sata;
            h.selftest = selftest_in(ifaces, ATA, prop(ifaces, ATA, "SmartSupported").and_then(Value::as_bool) == Some(true));
            raw.selftest = h.selftest.as_ref().map(|t| t.status.clone());
            raw.has_health = prop(ifaces, ATA, "SmartSupported").and_then(Value::as_bool) == Some(true) && non_neg(prop(ifaces, ATA, "SmartUpdated")).unwrap_or(0) > 0;
            if raw.has_health {
                raw.failing = prop(ifaces, ATA, "SmartFailing").and_then(Value::as_bool);
                raw.bad_sectors = non_neg(prop(ifaces, ATA, "SmartNumBadSectors"));
                raw.attributes_failing = non_neg(prop(ifaces, ATA, "SmartNumAttributesFailing"));
                raw.attributes_failed_in_past = non_neg(prop(ifaces, ATA, "SmartNumAttributesFailedInThePast"));
            }
            h.power_on_hours = non_neg(prop(ifaces, ATA, "SmartPowerOnSeconds")).map(|s| s / 3600).filter(|h| *h > 0);
            h.temp_c = celsius(prop(ifaces, ATA, "SmartTemperature").and_then(Value::as_f64));
            h.updated_s = non_neg(prop(ifaces, ATA, "SmartUpdated")).filter(|t| *t > 0);
            raw.reading_age_days = h.updated_s.map(|t| now_s.saturating_sub(t) / 86_400);
            if safe && raw.has_health {
                h.partial = !sata_numbers(runner, path, &mut raw, &mut h);
            }
        }
        h.kind = raw.kind.name().into();
        h.wear_pct = raw.wear_pct;
        h.spare_pct = raw.spare_pct;
        h.spare_threshold_pct = raw.spare_threshold_pct;
        h.media_errors = raw.media_errors;
        h.bad_sectors = raw.bad_sectors;
        h.over_warning_temp_minutes = raw.warning_temp_minutes;
        let (v, why) = verdict(&raw);
        h.verdict = v;
        h.reason = why;
        out.push(h);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::verdict::Verdict;
    use crate::runner::FakeRunner;

    const SATA_PATH: &str = "/org/freedesktop/UDisks2/drives/Samsung_SSD_860_EVO_1TB_SERIAL0001";
    const NV980: &str = "/org/freedesktop/UDisks2/drives/Samsung_SSD_980_1TB_SERIAL0002";
    const NVPRO: &str = "/org/freedesktop/UDisks2/drives/Samsung_SSD_980_PRO_2TB_SERIAL0003";

    pub fn fake(managed: &[u8], nvme_pro: &[u8], nvme_980: &[u8], sata: &[u8]) -> FakeRunner {
        FakeRunner::new()
            .reply(&["/usr/bin/busctl", "--system", "--json=short", "--timeout=4", "--allow-interactive-authorization=no", "call", BUS, ROOT, "org.freedesktop.DBus.ObjectManager"], 0, managed, b"")
            .reply(&["/usr/bin/busctl", "--system", "--json=short", "--timeout=4", "--allow-interactive-authorization=no", "call", BUS, NVPRO], 0, nvme_pro, b"")
            .reply(&["/usr/bin/busctl", "--system", "--json=short", "--timeout=4", "--allow-interactive-authorization=no", "call", BUS, NV980], 0, nvme_980, b"")
            .reply(&["/usr/bin/busctl", "--system", "--json=short", "--timeout=4", "--allow-interactive-authorization=no", "call", BUS, SATA_PATH], 0, sata, b"")
    }

    const SALT: &str = "test-salt";
    /// A little after the fixture's SmartUpdated.
    const NOW: u64 = 1_796_768_861 + 120;

    fn fx(name: &str) -> Vec<u8> {
        std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/udisks").join(name)).unwrap()
    }

    fn read(managed: &str, pro: &str, n980: &str, sata: &str) -> Vec<DriveHealth> {
        read_drives_at(&fake(&fx(managed), &fx(pro), &fx(n980), &fx(sata)), SALT, NOW).unwrap()
    }

    fn by_model<'a>(v: &'a [DriveHealth], m: &str) -> &'a DriveHealth {
        v.iter().find(|d| d.model == m).unwrap_or_else(|| panic!("no {m}"))
    }

    #[test]
    fn the_real_machine_shape_reads_all_three_drives() {
        let v = read("managed.json", "nvme-attrs-980pro.json", "nvme-attrs-980.json", "sata-attrs-860evo.json");
        assert_eq!(v.len(), 3);
        let pro = by_model(&v, "Samsung SSD 970 PRO 2TB");
        assert_eq!((pro.kind.as_str(), pro.device.as_str(), pro.verdict), ("NVMe", "/dev/nvme0n1", Verdict::Healthy));
        assert_eq!(pro.wear_pct, Some(6));
        assert_eq!(pro.written_bytes, Some(111_619_107_840_000));
        assert_eq!((pro.power_on_hours, pro.power_cycles, pro.unsafe_shutdowns, pro.media_errors), (Some(5186), Some(1780), Some(180), Some(0)));
        assert_eq!((pro.spare_pct, pro.spare_threshold_pct, pro.updated_s), (Some(100), Some(10), Some(1_796_768_861)));
        assert!((pro.temp_c.unwrap() - 44.85).abs() < 0.01);
        // The 980 spent two minutes above its WARNING temperature: shown, but it is Healthy.
        let s980 = by_model(&v, "Samsung SSD 970 1TB");
        assert_eq!((s980.verdict, s980.over_warning_temp_minutes), (Verdict::Healthy, Some(2)));
        let sata = by_model(&v, "Samsung SSD 850 EVO 1TB");
        assert_eq!((sata.kind.as_str(), sata.device.as_str(), sata.verdict), ("SATA", "/dev/sda", Verdict::Healthy));
        assert_eq!((sata.wear_pct, sata.power_on_hours, sata.power_cycles), (Some(2), Some(29_931), Some(3802)));
        assert_eq!(sata.written_bytes, None, "SATA data written is not reported");
        assert_eq!(sata.bad_sectors, Some(0));
        assert!((sata.temp_c.unwrap() - 34.85).abs() < 0.01);
    }

    #[test]
    fn serial_never_appears_in_output() {
        let v = read("managed.json", "nvme-attrs-980pro.json", "nvme-attrs-980.json", "sata-attrs-860evo.json");
        let json = serde_json::to_string(&v).unwrap();
        for s in ["SERIAL0001", "SERIAL0002", "SERIAL0003", "0x0000000000000001"] {
            assert!(!json.contains(s), "{s} leaked: {json}");
        }
        assert!(v.iter().all(|d| d.id.len() == 10 && d.id.bytes().all(|b| b.is_ascii_hexdigit())));
        // Stable between reads (the saved verdicts are keyed by it) and distinct per drive.
        let again = read("managed.json", "nvme-attrs-980pro.json", "nvme-attrs-980.json", "sata-attrs-860evo.json");
        assert_eq!(v.iter().map(|d| &d.id).collect::<Vec<_>>(), again.iter().map(|d| &d.id).collect::<Vec<_>>());
        assert_eq!(v.iter().map(|d| &d.id).collect::<std::collections::HashSet<_>>().len(), 3);
        assert_eq!(short_id("SERIAL0003", "x", SALT), by_model(&v, "Samsung SSD 970 PRO 2TB").id);
        // A different install (another salt) names the same drive differently.
        assert_ne!(short_id("SERIAL0003", "x", "another-salt"), short_id("SERIAL0003", "x", SALT));
    }

    #[test]
    fn worn_drives_and_spare_at_threshold_and_media_errors() {
        let w = |f: &str| by_model(&read("managed.json", f, "nvme-attrs-980.json", "sata-attrs-860evo.json"), "Samsung SSD 970 PRO 2TB").clone();
        assert_eq!(w("nvme-attrs-worn85.json").verdict, Verdict::Watch);
        assert_eq!(w("nvme-attrs-worn100.json").verdict, Verdict::Replace);
        assert_eq!(w("nvme-attrs-spare-at-threshold.json").verdict, Verdict::Replace);
        let m = w("nvme-attrs-media-errors.json");
        assert_eq!((m.verdict, m.media_errors), (Verdict::Replace, Some(3)));
        // A drive that keeps no temperature counters is Healthy on its other signs.
        let n = w("nvme-attrs-no-temp-counter.json");
        assert_eq!((n.verdict, n.over_warning_temp_minutes), (Verdict::Healthy, None));
        // Time above the CRITICAL temperature counts.
        let c = w("nvme-attrs-critical-temp.json");
        assert_eq!(c.verdict, Verdict::Watch);
        assert!(c.reason.contains("1 minute above its critical temperature"), "{}", c.reason);
    }

    #[test]
    fn failing_sata_and_nvme_critical_warning_and_bad_sectors() {
        let v = read("managed-sata-failing.json", "nvme-attrs-980pro.json", "nvme-attrs-980.json", "sata-attrs-860evo.json");
        assert_eq!(by_model(&v, "Samsung SSD 850 EVO 1TB").verdict, Verdict::Replace);
        let v = read("managed-nvme-critical.json", "nvme-attrs-980pro.json", "nvme-attrs-980.json", "sata-attrs-860evo.json");
        let d = by_model(&v, "Samsung SSD 970 PRO 2TB");
        assert_eq!(d.verdict, Verdict::Replace);
        assert!(d.reason.contains("critical warning"), "{}", d.reason);
        let v = read("managed-sata-bad-sectors.json", "nvme-attrs-980pro.json", "nvme-attrs-980.json", "sata-attrs-860evo.json");
        let d = by_model(&v, "Samsung SSD 850 EVO 1TB");
        assert_eq!((d.verdict, d.bad_sectors), (Verdict::Watch, Some(5)));
    }

    #[test]
    fn a_sata_drive_without_a_wear_row_is_healthy_and_says_nothing_made_up() {
        let v = read("managed.json", "nvme-attrs-980pro.json", "nvme-attrs-980.json", "sata-attrs-no-wear.json");
        let d = by_model(&v, "Samsung SSD 850 EVO 1TB");
        assert_eq!((d.verdict, d.wear_pct), (Verdict::Healthy, None));
        assert!(d.reason.contains("not reported"));
    }

    #[test]
    fn sata_wear_comes_only_from_a_known_wear_attribute() {
        let wear = |f: &str| by_model(&read("managed.json", "nvme-attrs-980pro.json", "nvme-attrs-980.json", f), "Samsung SSD 850 EVO 1TB").wear_pct;
        assert_eq!(wear("sata-attrs-860evo.json"), Some(2));
        // Another maker's attribute 177 under a different name is not a wear figure.
        assert_eq!(wear("sata-attrs-177-other-name.json"), None);
        // A normalised value of 0 under the right name means fully worn.
        assert_eq!(wear("sata-attrs-wear-value-zero.json"), Some(100));
    }

    #[test]
    fn an_old_reading_is_called_out_and_a_very_old_one_is_unknown() {
        let go = |now| read_drives_at(&fake(&fx("managed.json"), &fx("nvme-attrs-980pro.json"), &fx("nvme-attrs-980.json"), &fx("sata-attrs-860evo.json")), SALT, now).unwrap();
        let day = 86_400;
        let d = go(1_796_768_861 + 9 * day);
        assert!(by_model(&d, "Samsung SSD 970 PRO 2TB").reason.contains("this reading is 9 days old"));
        assert_eq!(by_model(&d, "Samsung SSD 970 PRO 2TB").verdict, Verdict::Healthy);
        let d = go(1_796_768_861 + 40 * day);
        assert_eq!(by_model(&d, "Samsung SSD 970 PRO 2TB").verdict, Verdict::Unknown);
    }

    #[test]
    fn a_drive_without_a_health_interface_is_unknown() {
        let v = read("managed-no-health-interface.json", "nvme-attrs-980pro.json", "nvme-attrs-980.json", "sata-attrs-860evo.json");
        let d = by_model(&v, "Samsung SSD 850 EVO 1TB");
        assert_eq!((d.kind.as_str(), d.verdict), ("Other", Verdict::Unknown));
        assert_eq!((d.wear_pct, d.written_bytes, d.temp_c), (None, None, None));
    }

    #[test]
    fn a_drive_that_vanishes_between_the_two_reads_is_unknown_not_healthy() {
        // The detailed log call fails (the drive went away): nothing proves it healthy.
        let f = FakeRunner::new().reply(&["/usr/bin/busctl", "--system", "--json=short", "--timeout=4", "--allow-interactive-authorization=no", "call", BUS, ROOT], 0, &fx("managed.json"), b"");
        let v = read_drives(&f, SALT).unwrap();
        assert_eq!(by_model(&v, "Samsung SSD 970 PRO 2TB").verdict, Verdict::Unknown);
        assert!(by_model(&v, "Samsung SSD 850 EVO 1TB").wear_pct.is_none());
    }

    #[test]
    fn the_service_being_absent_gives_none() {
        assert!(read_drives(&FakeRunner::new(), SALT).is_none());
        let failing = FakeRunner::new().reply(&["/usr/bin/busctl"], 1, b"", b"Failed to connect to bus");
        assert!(read_drives(&failing, SALT).is_none());
        let junk = FakeRunner::new().reply(&["/usr/bin/busctl"], 0, b"not json", b"");
        assert!(read_drives(&junk, SALT).is_none());
    }

    #[test]
    fn nothing_that_changes_anything_is_ever_called() {
        let f = fake(&fx("managed.json"), &fx("nvme-attrs-980pro.json"), &fx("nvme-attrs-980.json"), &fx("sata-attrs-860evo.json"));
        read_drives(&f, SALT).unwrap();
        let calls = f.calls();
        assert!(!calls.is_empty());
        for c in calls {
            assert_eq!(c[0], "/usr/bin/busctl");
            assert!(c.iter().any(|a| a == "--allow-interactive-authorization=no"), "drive health must never raise a password window: {c:?}");
            let joined = c.join(" ");
            assert!(!joined.contains("SmartUpdate") && !joined.contains("Selftest") && !joined.contains("pkexec"), "{joined}");
            assert!(joined.contains("GetManagedObjects") || joined.contains("SmartGetAttributes"), "{joined}");
        }
    }

    #[test]
    fn a_drive_that_gave_only_a_part_of_its_numbers_is_marked() {
        let all = read("managed.json", "nvme-attrs-980pro.json", "nvme-attrs-980.json", "sata-attrs-860evo.json");
        assert_eq!(all.iter().map(|d| d.partial).collect::<Vec<_>>(), [false; 3]);
        let none = read_drives_at(&fake(&fx("managed.json"), b"", b"", b""), SALT, NOW).unwrap();
        assert_eq!(none.iter().map(|d| d.partial).collect::<Vec<_>>(), [true; 3]);
    }

    #[test]
    fn the_self_test_state_is_read_with_the_health_and_a_failed_one_worsens_the_verdict() {
        let managed = String::from_utf8(fx("managed.json")).unwrap();
        // The saved reading has no self-test properties: drives show no self-test, and nothing changes.
        let v = read("managed.json", "nvme-attrs-980pro.json", "nvme-attrs-980.json", "sata-attrs-860evo.json");
        assert!(v.iter().all(|d| d.selftest.is_none()));
        // Add a failed result to the SATA drive and a running one to the PRO.
        let mut json: serde_json::Value = serde_json::from_str(&managed).unwrap();
        let objects = json["data"][0].as_object_mut().unwrap();
        for (path, ifaces) in objects.iter_mut() {
            let set = |ifaces: &mut serde_json::Value, iface: &str, status: &str, left: i64| {
                let i = ifaces[iface].as_object_mut().unwrap();
                i.insert("SmartSelftestStatus".into(), serde_json::json!({"type": "s", "data": status}));
                i.insert("SmartSelftestPercentRemaining".into(), serde_json::json!({"type": "i", "data": left}));
            };
            if path == SATA_PATH {
                set(ifaces, ATA, "error_read", 0);
            }
            if path == NVPRO {
                set(ifaces, NVME, "inprogress", 25);
            }
        }
        let f = fake(json.to_string().as_bytes(), &fx("nvme-attrs-980pro.json"), &fx("nvme-attrs-980.json"), &fx("sata-attrs-860evo.json"));
        let v = read_drives_at(&f, SALT, NOW).unwrap();
        let sata = by_model(&v, "Samsung SSD 850 EVO 1TB");
        assert_eq!(sata.verdict, Verdict::Watch);
        assert!(sata.reason.contains("its last self-test failed"), "{}", sata.reason);
        assert!(sata.selftest.as_ref().unwrap().failed);
        let pro = by_model(&v, "Samsung SSD 970 PRO 2TB");
        assert_eq!(pro.verdict, Verdict::Healthy, "a test that is running is not a failure");
        let st = pro.selftest.as_ref().unwrap();
        assert_eq!((st.running, st.percent_done), (true, Some(75)));
        assert!(by_model(&v, "Samsung SSD 970 1TB").selftest.is_none());
    }

    #[test]
    fn unsafe_object_paths_are_not_passed_on() {
        assert!(safe_drive_path(SATA_PATH));
        assert!(!safe_drive_path("/org/freedesktop/UDisks2/drives/x y"));
        assert!(!safe_drive_path("/org/freedesktop/UDisks2/drives/"));
        assert!(!safe_drive_path("/org/freedesktop/UDisks2/block_devices/sda"));
    }

    #[test]
    fn a_card_without_a_device_gets_it_from_the_serial_number_or_not_at_all() {
        let d = tempfile::tempdir().unwrap();
        let put = |disk: &str, what: &str, text: &str| {
            std::fs::create_dir_all(d.path().join(disk).join("device")).unwrap();
            std::fs::write(d.path().join(disk).join(what), text).unwrap();
        };
        let clear = || std::fs::read_dir(d.path()).unwrap().flatten().for_each(|e| std::fs::remove_dir_all(e.path()).unwrap());
        let card = |serial: &str, model: &str, device: &str| DriveHealth { id: short_id(serial, "/some/path", SALT), model: model.into(), device: device.into(), ..Default::default() };
        let named = |cards: &[DriveHealth]| {
            let mut v = cards.to_vec();
            name_devices(&mut v, d.path(), SALT);
            v.into_iter().map(|d| d.device).collect::<Vec<_>>()
        };
        // By serial number, padded as the kernel gives it, also for two drives of one model. A volume is no drive.
        put("nvme0n1", "device/serial", "EXAMPLE1            \n");
        put("nvme1n1", "device/serial", "EXAMPLE2            \n");
        put("nvme0n1", "device/model", "Example SSD    \n");
        put("nvme1n1", "device/model", "Example SSD    \n");
        std::fs::create_dir_all(d.path().join("dm-0")).unwrap();
        let two = [card("EXAMPLE2", "Example SSD", ""), card("EXAMPLE1", "Example SSD", "")];
        assert_eq!(named(&two), ["/dev/nvme1n1", "/dev/nvme0n1"]);
        // A serial that is there and is another one: not that drive, whatever the model says.
        assert_eq!(named(&[card("EXAMPLE3", "Example SSD", "/dev/nvme1n1"), card("EXAMPLE4", "Example SSD", "")]), ["/dev/nvme1n1", ""]);
        // The hidden path of a drive is not a second drive; two parts of one drive (or two drives that share a serial) are.
        put("nvme0c0n1", "device/serial", "EXAMPLE1\n");
        put("nvme0c0n1", "hidden", "1\n");
        assert_eq!(named(&two), ["/dev/nvme1n1", "/dev/nvme0n1"]);
        put("nvme0n2", "device/serial", "EXAMPLE1\n");
        assert_eq!(named(&two), ["/dev/nvme1n1", ""]);
        assert_eq!(named(&[card("EXAMPLE2", "Example SSD", ""), card("EXAMPLE2", "Example SSD", "")]), ["", ""], "two cards with one serial");
        // Empty, all zeros, or none: no serial. Then the model, when only one card and one drive have it.
        for blank in [Some("   \n"), Some("00000000\n"), None] {
            clear();
            put("sda", "device/model", "Example Disk\n");
            put("sdb", "device/model", "Other Disk\n");
            if let Some(b) = blank {
                put("sda", "device/serial", b);
                put("sdb", "device/serial", b);
            }
            assert_eq!(named(&[card("00000000", "Example Disk", ""), card("", "Third Disk", "")]), ["/dev/sda", ""], "{blank:?}");
            assert_eq!(named(&[card("00000000", "Example Disk", ""), card("", "Example Disk", "")]), ["", ""], "two cards");
            assert_eq!(named(&[card("", "Example Disk", "/dev/sda"), card("", "Example Disk", "")]), ["/dev/sda", ""], "that drive has its card");
            put("sdc", "device/model", "Example Disk\n");
            assert_eq!(named(&[card("", "Example Disk", "")]), [""], "two drives");
        }
    }
}
