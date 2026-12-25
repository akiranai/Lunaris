//! Batteries: the laptop's own, and wireless devices such as a mouse. This file reads what the kernel publishes;
//! `crate::devbat` adds what UPower and HeadsetControl know and makes one list of it.

use super::{read_trim, read_u64};
use std::fs;
use std::path::Path;

/// What the battery is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Computer,
    Ups,
    Mouse,
    Keyboard,
    Headset,
    Headphones,
    Speaker,
    Phone,
    Tablet,
    Gamepad,
    Pen,
    Touchpad,
    Remote,
    Camera,
    Wearable,
    #[default]
    Other,
}

/// A USB maker and product number.
pub type UsbId = (u16, u16);

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Battery {
    /// The system's own name for it. It can hold a Bluetooth address, so it never leaves the program: the window
    /// gets `label`, the battery log a hash.
    #[serde(skip_serializing)]
    pub name: String,
    pub kind: Kind,
    pub percent: Option<u8>,
    /// "Low", "Normal", "High", "Full" or "Critical", for a device that gives only a word and no percentage.
    pub level_word: Option<String>,
    pub status: String,
    /// True for a battery inside an accessory, not the computer or its emergency power supply.
    pub is_peripheral: bool,
    /// Model name, when there is one.
    pub model: Option<String>,
    /// Manufacturer, when there is one.
    pub maker: Option<String>,
    /// Human-readable, unique name built in the backend; the UI shows this.
    pub label: String,
    /// The USB device it hangs on, to recognise the same headset in two sources.
    #[serde(skip_serializing)]
    pub usb: Option<UsbId>,
    /// For the battery the computer itself runs on (see `ownbattery`).
    pub own: Option<super::ownbattery::Own>,
}

/// `s` without anything written like a Bluetooth address (six pairs of hex digits joined by `:`, `-` or `_`): a
/// device without a name is called by its address.
fn without_addresses(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let is_address = |w: &[char]| matches!(w[2], ':' | '-' | '_') && w.iter().enumerate().all(|(i, ch)| if i % 3 == 2 { *ch == w[2] } else { ch.is_ascii_hexdigit() });
    let (mut out, mut i) = (String::new(), 0);
    while i < c.len() {
        if c.get(i..i + 17).is_some_and(is_address) {
            i += 17;
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out
}

/// Text from a device: drop control characters and addresses, trim, cap at 64 chars; empty → None.
pub fn clean_text(raw: &str) -> Option<String> {
    let s: String = raw.chars().filter(|c| !c.is_control()).collect();
    let s: String = without_addresses(&s).trim().chars().take(64).collect();
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn clean(path: &Path) -> Option<String> {
    clean_text(&read_trim(path)?)
}

pub fn base_label(model: Option<&str>, maker: Option<&str>, is_peripheral: bool) -> String {
    match (maker, model) {
        (Some(mk), Some(md)) => {
            if md.to_lowercase().starts_with(&mk.to_lowercase()) {
                md.to_string()
            } else {
                format!("{mk} {md}")
            }
        }
        (None, Some(md)) => md.to_string(),
        (Some(mk), None) => format!("{mk} device"),
        (None, None) if is_peripheral => "Wireless device".to_string(),
        (None, None) => "Battery".to_string(),
    }
}

/// The rough level a device gave instead of a percentage, or `None` for a word that says nothing.
pub fn level_word(raw: &str) -> Option<String> {
    ["Critical", "Low", "Normal", "High", "Full"].iter().find(|w| w.eq_ignore_ascii_case(raw.trim())).map(|w| w.to_string())
}

/// The maker and product number of the USB device this `/sys` entry hangs on, if it is on USB.
fn usb_above(entry: &Path) -> Option<UsbId> {
    let hex = |p: &Path, f: &str| u16::from_str_radix(&read_trim(&p.join(f))?, 16).ok();
    fs::canonicalize(entry).ok()?.ancestors().find_map(|p| Some((hex(p, "idVendor")?, hex(p, "idProduct")?)))
}

/// What the kernel knows, in no particular order and without telling twins apart (`devbat::merge` does both).
pub fn kernel(root: &Path) -> Vec<Battery> {
    let Ok(rd) = fs::read_dir(root.join("sys/class/power_supply")) else {
        return Vec::new();
    };
    rd.flatten()
        .filter_map(|e| {
            let at = |f: &str| e.path().join(f);
            let ups = match read_trim(&at("type")).as_deref() {
                Some("Battery") => false,
                Some("UPS") => true,
                _ => return None,
            };
            // An empty battery bay is still listed, as "not present".
            if read_u64(&at("present")) == Some(0) {
                return None;
            }
            let (model, maker) = (clean(&at("model_name")), clean(&at("manufacturer")));
            let is_peripheral = !ups && read_trim(&at("scope")).as_deref() == Some("Device");
            let rough = read_trim(&at("capacity_level"));
            // 0 beside "Unknown" is a device that has not said anything yet, not an empty one.
            let unknown = rough.as_deref() == Some("Unknown");
            let percent = read_trim(&at("capacity")).and_then(|c| c.parse::<u8>().ok()).map(|p| p.min(100)).filter(|p| !(*p == 0 && unknown));
            Some(Battery {
                label: base_label(model.as_deref(), maker.as_deref(), is_peripheral),
                kind: match (ups, is_peripheral) {
                    (true, _) => Kind::Ups,
                    (_, true) => Kind::Other,
                    _ => Kind::Computer,
                },
                model,
                maker,
                name: e.file_name().to_string_lossy().into_owned(),
                level_word: rough.filter(|_| percent.is_none()).and_then(|w| level_word(&w)),
                percent,
                status: read_trim(&at("status")).unwrap_or_else(|| "Unknown".to_string()),
                is_peripheral,
                usb: usb_above(&e.path()),
                own: None,
            })
        })
        .collect()
}

/// Whether this computer is one to carry around, by the kind of case its maker named (the numbers are the SMBIOS
/// ones); None where the maker named none.
pub fn portable(root: &Path) -> Option<bool> {
    match read_u64(&root.join("sys/class/dmi/id/chassis_type")) {
        Some(8..=11 | 14 | 30..=32) => Some(true),
        Some(3..=7 | 13 | 15..=17 | 23..=25 | 28 | 33..=36) => Some(false),
        _ => None,
    }
}

/// The same, where a battery of its own says it for a case nobody named; an emergency supply on a desk is none.
pub fn is_laptop(root: &Path) -> bool {
    portable(root).unwrap_or_else(|| kernel(root).iter().any(|b| b.kind == Kind::Computer))
}

/// The kernel's batteries as a finished list.
pub fn batteries(root: &Path) -> Vec<Battery> {
    crate::devbat::merge(kernel(root), &[], &[])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::testutil::*;

    #[test]
    fn wireless_device_battery_is_a_peripheral() {
        assert_eq!(
            batteries(&fixture("sysroot-desktop")),
            vec![Battery {
                name: "hidpp_battery_0".into(),
                percent: Some(68),
                status: "Discharging".into(),
                is_peripheral: true,
                label: "Wireless device".into(),
                ..Default::default()
            }]
        );
        assert!(batteries(&fixture("sysroot-minimal")).is_empty());
    }

    #[test]
    fn laptop_battery_mains_and_missing_capacity() {
        let t = tempfile::tempdir().unwrap();
        put(t.path(), "sys/class/power_supply/BAT0/type", "Battery\n");
        put(t.path(), "sys/class/power_supply/BAT0/capacity", "87\n");
        put(t.path(), "sys/class/power_supply/BAT0/status", "Charging\n");
        put(t.path(), "sys/class/power_supply/AC/type", "Mains\n");
        put(t.path(), "sys/class/power_supply/BAT1/type", "Battery\n");
        let b = batteries(t.path());
        assert_eq!(b.len(), 2);
        assert_eq!(
            b[0],
            Battery {
                name: "BAT0".into(),
                kind: Kind::Computer,
                percent: Some(87),
                status: "Charging".into(),
                label: "Battery".into(),
                ..Default::default()
            }
        );
        assert_eq!(b[1].label, "Battery #2");
        assert_eq!((b[1].percent, b[1].status.as_str()), (None, "Unknown"));
    }

    fn labels(name: &str) -> Vec<String> {
        batteries(&fixture(name))
            .into_iter()
            .map(|b| b.label)
            .collect()
    }

    #[test]
    fn labels_from_maker_and_model() {
        assert_eq!(labels("sysroot-bat-maker-model"), ["Logitech MX Master 3S"]);
        let b = &batteries(&fixture("sysroot-bat-maker-model"))[0];
        assert_eq!(
            (b.maker.as_deref(), b.model.as_deref()),
            (Some("Logitech"), Some("MX Master 3S"))
        );
        assert_eq!(labels("sysroot-bat-model-only"), ["MX Master 3S"]);
        assert_eq!(labels("sysroot-bat-neither"), ["Wireless device"]);
        assert_eq!(labels("sysroot-bat-maker-in-model"), ["Logitech MX Master"]);
    }

    #[test]
    fn identical_devices_get_numbered() {
        assert_eq!(
            labels("sysroot-bat-twins"),
            ["Logitech MX Master 3S", "Logitech MX Master 3S #2"]
        );
    }

    #[test]
    fn maker_only_and_dirty_text() {
        let t = tempfile::tempdir().unwrap();
        put(t.path(), "sys/class/power_supply/a/type", "Battery\n");
        put(t.path(), "sys/class/power_supply/a/scope", "Device\n");
        put(
            t.path(),
            "sys/class/power_supply/a/manufacturer",
            "  Raz\u{7}er \n",
        );
        put(t.path(), "sys/class/power_supply/a/model_name", "   \n");
        put(t.path(), "sys/class/power_supply/b/type", "Battery\n");
        put(
            t.path(),
            "sys/class/power_supply/b/model_name",
            &"x".repeat(100),
        );
        let b = batteries(t.path());
        assert_eq!(b[1].label, "Razer device");
        assert_eq!(b[1].model, None);
        assert_eq!(b[0].label.len(), 64);
    }

    #[test]
    fn a_device_with_only_a_word_gives_the_word_and_one_with_a_percentage_does_not() {
        let t = tempfile::tempdir().unwrap();
        for (name, file, text) in [("pad", "capacity_level", "Normal\n"), ("odd", "capacity_level", "Unknown\n"), ("mouse", "capacity", "40\n")] {
            put(t.path(), &format!("sys/class/power_supply/{name}/type"), "Battery\n");
            put(t.path(), &format!("sys/class/power_supply/{name}/scope"), "Device\n");
            put(t.path(), &format!("sys/class/power_supply/{name}/model_name"), name);
            put(t.path(), &format!("sys/class/power_supply/{name}/{file}"), text);
        }
        put(t.path(), "sys/class/power_supply/mouse/capacity_level", "Normal\n");
        let b = batteries(t.path());
        assert_eq!(b.iter().map(|b| (b.label.as_str(), b.percent, b.level_word.as_deref())).collect::<Vec<_>>(), [("mouse", Some(40), None), ("odd", None, None), ("pad", None, Some("Normal"))]);
    }

    #[test]
    fn zero_with_an_unknown_level_is_no_reading_and_a_plain_zero_is_empty() {
        let read = |level: Option<&str>| {
            let t = tempfile::tempdir().unwrap();
            put(t.path(), "sys/class/power_supply/pad/type", "Battery\n");
            put(t.path(), "sys/class/power_supply/pad/capacity", "0\n");
            if let Some(l) = level {
                put(t.path(), "sys/class/power_supply/pad/capacity_level", l);
            }
            let b = batteries(t.path()).remove(0);
            (b.percent, b.level_word)
        };
        assert_eq!(read(Some("Unknown\n")), (None, None));
        assert_eq!(read(Some("Critical\n")), (Some(0), None));
        assert_eq!(read(None), (Some(0), None));
    }

    #[test]
    fn an_empty_bay_is_left_out_and_an_emergency_supply_is_not_the_computer() {
        let t = tempfile::tempdir().unwrap();
        put(t.path(), "sys/class/power_supply/BAT1/type", "Battery\n");
        put(t.path(), "sys/class/power_supply/BAT1/present", "0\n");
        put(t.path(), "sys/class/power_supply/ups0/type", "UPS\n");
        put(t.path(), "sys/class/power_supply/ups0/capacity", "100\n");
        let b = batteries(t.path());
        assert_eq!(b.iter().map(|b| (b.name.as_str(), b.kind, b.is_peripheral)).collect::<Vec<_>>(), [("ups0", Kind::Ups, false)]);
    }

    #[test]
    fn an_address_never_leaves_in_a_name_or_in_what_the_window_gets() {
        assert_eq!(clean_text("AA-BB-CC-0D-EE-FF"), None);
        assert_eq!(clean_text("My mouse aa:bb:cc:0d:ee:ff"), Some("My mouse".into()));
        assert_eq!(clean_text("dev_AA_BB_CC_DD_EE_FF"), Some("dev_".into()));
        assert_eq!(clean_text("WH-1000XM5 \u{e9}couteurs"), Some("WH-1000XM5 \u{e9}couteurs".into()), "ordinary names are left alone");
        let t = tempfile::tempdir().unwrap();
        put(t.path(), "sys/class/power_supply/hid-aa:bb:cc:0d:ee:ff-battery/type", "Battery\n");
        put(t.path(), "sys/class/power_supply/hid-aa:bb:cc:0d:ee:ff-battery/scope", "Device\n");
        let b = batteries(t.path());
        assert!(b[0].name.contains("aa:bb"), "kept inside, where the battery log makes its hash of it");
        assert!(!serde_json::to_string(&b).unwrap().contains("aa:bb"));
    }

    #[test]
    fn a_laptop_is_told_by_its_case_and_a_desk_with_an_emergency_supply_is_none() {
        let pc = |chassis: Option<&str>, supply: Option<&str>| {
            let t = tempfile::tempdir().unwrap();
            if let Some(c) = chassis {
                put(t.path(), "sys/class/dmi/id/chassis_type", c);
            }
            if let Some(kind) = supply {
                put(t.path(), "sys/class/power_supply/X/type", kind);
                put(t.path(), "sys/class/power_supply/X/capacity", "80\n");
            }
            is_laptop(t.path())
        };
        assert!(pc(Some("10\n"), None) && pc(Some("31\n"), None) && pc(Some("8\n"), None));
        assert!(!pc(Some("3\n"), None) && !pc(Some("3\n"), Some("UPS\n")) && !pc(Some("35\n"), Some("Battery\n")));
        // A case nobody named (1 "other", 2 "unknown", none at all): the battery says it, a supply does not.
        assert!(pc(Some("2\n"), Some("Battery\n")) && pc(None, Some("Battery\n")));
        assert!(!pc(Some("1\n"), Some("UPS\n")) && !pc(None, None));
    }
}
