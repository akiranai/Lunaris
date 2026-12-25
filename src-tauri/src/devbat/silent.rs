//! "Connected, but it does not say": wireless USB devices whose battery level nobody can tell Lunaris. Without
//! these rows a headset that keeps its level to itself would simply seem to be missing.

use super::{same_device, words};
use crate::sample::battery::{base_label, clean_text, Battery, UsbId};
use crate::sample::read_trim;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// What the window shows for one of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub label: String,
    pub why: String,
    /// A command to copy (never run by Lunaris).
    pub copy: Option<String>,
}

/// What is known of HeadsetControl.
#[derive(Debug, Clone, PartialEq)]
pub enum Tool {
    NotInstalled { pacman: bool },
    /// "Ask wireless headsets for their battery" is off in Settings.
    SwitchedOff,
    NotAskedYet,
    /// It ran, but said nothing usable.
    NoAnswer,
    Answered(Vec<super::headset::Seen>),
}

/// One plugged-in USB device, as far as it matters here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsbDevice {
    pub id: UsbId,
    pub maker: Option<String>,
    pub product: Option<String>,
    /// The names its input parts go by; some receivers have a name only there.
    pub hid_names: Vec<String>,
    pub audio: bool,
    pub hid: bool,
    /// A hub, a network adapter or a Bluetooth adapter: what hangs on it is not its own.
    pub carrier: bool,
    /// The kernel has a battery for something on this device (a mouse behind its receiver).
    pub battery_below: bool,
}

fn hex(p: &Path) -> Option<u32> {
    u32::from_str_radix(&read_trim(p)?, 16).ok()
}

fn children(p: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}

/// The USB devices plugged into this computer, read from `/sys` (`root` is `/`, or a test's folder).
pub fn usb_devices(root: &Path) -> Vec<UsbDevice> {
    let batteries: Vec<PathBuf> = children(&root.join("sys/class/power_supply"))
        .into_iter()
        .filter(|p| read_trim(&p.join("type")).as_deref() == Some("Battery"))
        .filter_map(|p| std::fs::canonicalize(p).ok())
        .collect();
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    children(&root.join("sys/bus/usb/devices"))
        .iter()
        // "3-1:1.0" is one part of device "3-1".
        .filter(|p| !name(p).contains(':'))
        .filter_map(|p| std::fs::canonicalize(p).ok())
        .filter_map(|dev| {
            let mut d = UsbDevice {
                id: (hex(&dev.join("idVendor"))? as u16, hex(&dev.join("idProduct"))? as u16),
                maker: read_trim(&dev.join("manufacturer")).and_then(|s| clean_text(&s)),
                product: read_trim(&dev.join("product")).and_then(|s| clean_text(&s)),
                // 09 is a hub, e0 a radio (Bluetooth).
                carrier: matches!(hex(&dev.join("bDeviceClass")), Some(0x09 | 0xe0)),
                battery_below: batteries.iter().any(|b| b.starts_with(&dev)),
                ..Default::default()
            };
            for part in children(&dev).iter().filter(|p| name(p).contains(':')) {
                match (hex(&part.join("bInterfaceClass")), hex(&part.join("bInterfaceSubClass"))) {
                    (Some(0x01), _) => d.audio = true,
                    (Some(0x03), _) => d.hid = true,
                    // Network over USB, and radios.
                    (Some(0x02), Some(0x06 | 0x0d | 0x0e)) | (Some(0x09 | 0xe0), _) => d.carrier = true,
                    _ => {}
                }
                d.carrier |= part.join("net").is_dir();
                for hid in children(part) {
                    let uevent = std::fs::read_to_string(hid.join("uevent")).unwrap_or_default();
                    d.hid_names.extend(uevent.lines().find_map(|l| l.strip_prefix("HID_NAME=")).and_then(clean_text));
                }
            }
            Some(d)
        })
        .collect()
}

fn says_wireless(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("wireless") || n.contains("2.4g")
}

/// HyperX Cloud III S Wireless: its dongle needs a kernel setting before it answers anyone on Linux.
const CLOUD_III_S: UsbId = (0x03f0, 0x02cc);

const QUIET: &str = "It does not tell Linux its battery level";

/// The rows to show: devices that call themselves wireless, are used directly (keys, buttons or sound) and have no
/// battery in `found`.
pub fn rows(devices: &[UsbDevice], found: &[Battery], tool: &Tool) -> Vec<Row> {
    let mut out: Vec<Row> = devices.iter().filter(|d| !d.carrier && (d.audio || d.hid) && !d.battery_below).filter_map(|d| row(d, found, tool)).collect();
    out.sort_by_key(|r| r.label.to_lowercase());
    out
}

fn row(d: &UsbDevice, found: &[Battery], tool: &Tool) -> Option<Row> {
    let name = d.product.iter().chain(&d.hid_names).find(|n| says_wireless(n))?;
    let me = Battery { model: Some(name.clone()), maker: d.maker.clone(), usb: Some(d.id), ..Default::default() };
    if found.iter().any(|b| same_device(&me, b)) {
        return None;
    }
    // "2.4G Wireless Receiver" says nothing without its maker; "HyperX Cloud III S Wireless" needs none.
    let maker = d.maker.as_deref().filter(|_| words(Some(name)).is_empty());
    let (why, copy) = reason(d, name, tool)?;
    Some(Row { label: base_label(Some(name), maker, true), why, copy })
}

/// Why its level is not known, and what helps; `None` while HeadsetControl has not been asked yet, or when it
/// did give a level that is only too old to show.
fn reason(d: &UsbDevice, name: &str, tool: &Tool) -> Option<(String, Option<String>)> {
    let nothing_to_do = format!("{QUIET}, and Lunaris has no way to ask it.");
    // A game pad can have a headphone socket, and with it a sound part.
    if !d.audio || name.to_lowercase().contains("controller") {
        return Some((nothing_to_do, None));
    }
    let text = match tool {
        Tool::NotInstalled { pacman } => {
            let why = format!("{QUIET}. The free tool HeadsetControl can ask many wireless headsets. Install it and Lunaris will use it by itself.");
            return Some((why, pacman.then(|| "sudo pacman -S headsetcontrol".to_string())));
        }
        Tool::SwitchedOff => format!("{QUIET}. Asking headsets with HeadsetControl is switched off in Settings."),
        Tool::NotAskedYet => return None,
        Tool::NoAnswer => format!("{QUIET}, and HeadsetControl gave no usable answer."),
        Tool::Answered(seen) => match seen.iter().find(|s| s.usb == d.id && s.can_ask) {
            None => nothing_to_do,
            Some(s) if s.battery.is_some() => return None,
            Some(s) if s.locked_out => "HeadsetControl knows this headset but may not talk to it yet. Unplug its USB dongle and plug it in again.".to_string(),
            Some(_) if d.id == CLOUD_III_S => "HeadsetControl knows this headset but got no answer. Is it switched on? On Linux this dongle also needs one extra setting: see the note about it in HeadsetControl's README.".to_string(),
            Some(_) => "HeadsetControl knows this headset but got no answer. Is it switched on?".to_string(),
        },
    };
    Some((text, None))
}
