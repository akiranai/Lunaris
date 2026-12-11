//! Batteries: the laptop's own, and wireless devices such as a mouse.

use super::read_trim;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Battery {
    pub name: String,
    pub percent: Option<u8>,
    pub status: String,
    /// True for a battery inside an accessory (`scope` is `Device`), not the computer.
    pub is_peripheral: bool,
    /// Model name from the kernel, when it exposes one.
    pub model: Option<String>,
    /// Manufacturer from the kernel, when it exposes one.
    pub maker: Option<String>,
    /// Human-readable, unique name built in the backend; the UI shows this.
    pub label: String,
}

/// Read a text file, drop control characters, trim, cap at 64 chars; empty → None.
fn clean(path: &Path) -> Option<String> {
    let raw = read_trim(path)?;
    let s: String = raw.chars().filter(|c| !c.is_control()).collect();
    let s: String = s.trim().chars().take(64).collect();
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn base_label(model: Option<&str>, maker: Option<&str>, is_peripheral: bool) -> String {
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

pub fn batteries(root: &Path) -> Vec<Battery> {
    let Ok(rd) = fs::read_dir(root.join("sys/class/power_supply")) else {
        return Vec::new();
    };
    let mut out: Vec<Battery> = rd
        .flatten()
        .filter(|e| read_trim(&e.path().join("type")).as_deref() == Some("Battery"))
        .map(|e| {
            let model = clean(&e.path().join("model_name"));
            let maker = clean(&e.path().join("manufacturer"));
            let is_peripheral = read_trim(&e.path().join("scope")).as_deref() == Some("Device");
            Battery {
                label: base_label(model.as_deref(), maker.as_deref(), is_peripheral),
                model,
                maker,
                name: e.file_name().to_string_lossy().into_owned(),
                percent: read_trim(&e.path().join("capacity"))
                    .and_then(|c| c.parse::<u8>().ok())
                    .map(|p| p.min(100)),
                status: read_trim(&e.path().join("status"))
                    .unwrap_or_else(|| "Unknown".to_string()),
                is_peripheral,
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for b in &mut out {
        let n = seen.entry(b.label.clone()).or_insert(0);
        *n += 1;
        if *n > 1 {
            b.label = format!("{} #{}", b.label, n);
        }
    }
    out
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
                model: None,
                maker: None,
                label: "Wireless device".into()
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
                percent: Some(87),
                status: "Charging".into(),
                is_peripheral: false,
                model: None,
                maker: None,
                label: "Battery".into()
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
        assert_eq!(b[0].label, "Razer device");
        assert_eq!(b[0].model, None);
        assert_eq!(b[1].label.len(), 64);
    }
}
