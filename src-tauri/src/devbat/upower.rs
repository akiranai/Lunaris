//! Battery levels from UPower, the desktop's battery service, asked with `busctl` as the drive health is. It
//! knows what the kernel publishes and, through BlueZ, Bluetooth headsets, earbuds, speakers and phones that have
//! no file in `/sys`. Plain reads only; nothing here can raise a password window.

use crate::health::udisks;
use crate::runner::Runner;
use crate::sample::battery::{base_label, clean_text, level_word, Battery, Kind};
use serde_json::Value;

const BUS: &str = "org.freedesktop.UPower";
const ROOT: &str = "/org/freedesktop/UPower";
const DEVICE: &str = "org.freedesktop.UPower.Device";
/// A desktop has a handful of these; more than this is not a real answer.
const MAX_DEVICES: usize = 64;

/// One device UPower listed: its object path (never shown or written: it can hold a Bluetooth address) and its
/// battery, or `None` when UPower named the device but did not say how it is this time.
pub type Listed = (String, Option<Battery>);

fn safe_path(p: &str) -> bool {
    p.strip_prefix("/org/freedesktop/UPower/devices/").is_some_and(|rest| !rest.is_empty() && rest != "DisplayDevice" && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

/// Every battery UPower knows, or `None` when it could not be asked (it is not installed, or did not answer).
pub fn read(runner: &dyn Runner) -> Option<Vec<Listed>> {
    let paths = udisks::call(runner, &["call", BUS, ROOT, BUS, "EnumerateDevices"])?;
    let mut out = Vec::new();
    for path in paths.as_array()?.iter().filter_map(Value::as_str).filter(|p| safe_path(p)).take(MAX_DEVICES) {
        match udisks::call(runner, &["call", BUS, path, "org.freedesktop.DBus.Properties", "GetAll", "s", DEVICE]) {
            None => out.push((path.to_string(), None)),
            Some(props) => out.extend(battery(path, &props).map(|b| (path.to_string(), Some(b)))),
        }
    }
    Some(out)
}

/// UPower's number for the type of a device. `own` is its "supplies this computer" flag: a plain battery that does
/// not is some accessory UPower could not place.
fn kind_of(kind: u64, own: bool) -> Kind {
    match kind {
        2 if own => Kind::Computer,
        3 => Kind::Ups,
        5 => Kind::Mouse,
        6 => Kind::Keyboard,
        8 => Kind::Phone,
        10 => Kind::Tablet,
        12 => Kind::Gamepad,
        13 => Kind::Pen,
        14 => Kind::Touchpad,
        17 => Kind::Headset,
        18 => Kind::Speaker,
        19 => Kind::Headphones,
        22 => Kind::Remote,
        25 => Kind::Camera,
        26 => Kind::Wearable,
        // "Computer" (11) is another computer connected over Bluetooth, not this one.
        _ => Kind::Other,
    }
}

/// The state in the kernel's own words, so both sources read alike.
fn status_of(state: u64) -> &'static str {
    match state {
        1 => "Charging",
        2 | 3 => "Discharging",
        4 => "Full",
        5 | 6 => "Not charging",
        _ => "Unknown",
    }
}

/// One device's properties as a battery; `None` for a mains adapter or a battery that is not there.
fn battery(path: &str, props: &Value) -> Option<Battery> {
    let p = |name: &str| props.get(name).and_then(|v| v.get("data"));
    let number = |name: &str| p(name).and_then(Value::as_u64);
    let flag = |name: &str| p(name).and_then(Value::as_bool);
    let text = |name: &str| p(name).and_then(Value::as_str).unwrap_or("");
    let kind = number("Type")?;
    if kind == 1 || flag("IsPresent") != Some(true) {
        return None;
    }
    let kind = kind_of(kind, flag("PowerSupply") == Some(true));
    // 1 means "no rough level", so the percentage is a real one. Anything else means the device gives only a word
    // and UPower put a stand-in number beside it (55 for "Normal"), which must not be shown as a reading.
    let (percent, word) = match number("BatteryLevel").unwrap_or(1) {
        1 => (p("Percentage").and_then(Value::as_f64).filter(|x| x.is_finite()).map(|x| x.round().clamp(0.0, 100.0) as u8), None),
        3 => (None, level_word("Low")),
        4 | 5 => (None, level_word("Critical")),
        6 => (None, level_word("Normal")),
        7 => (None, level_word("High")),
        8 => (None, level_word("Full")),
        _ => (None, None),
    };
    let (maker, model) = (clean_text(text("Vendor")), clean_text(text("Model")));
    let is_peripheral = !matches!(kind, Kind::Computer | Kind::Ups);
    let native = text("NativePath");
    Some(Battery {
        name: if native.is_empty() { path } else { native }.to_string(),
        kind,
        percent,
        level_word: word,
        status: status_of(number("State").unwrap_or(0)).into(),
        is_peripheral,
        label: base_label(model.as_deref(), maker.as_deref(), is_peripheral),
        model,
        maker,
        usb: None,
        own: None,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::runner::FakeRunner;
    use serde_json::json;

    const BUSCTL: [&str; 5] = ["/usr/bin/busctl", "--system", "--json=short", "--timeout=4", "--allow-interactive-authorization=no"];
    pub const HEADPHONES: &str = "/org/freedesktop/UPower/devices/headphones_dev_AA_BB_CC_DD_EE_FF";
    pub const MOUSE: &str = "/org/freedesktop/UPower/devices/mouse_hidpp_battery_0";

    /// UPower's answer about one device, as `busctl --json=short` prints it.
    pub fn props(over: serde_json::Value) -> serde_json::Value {
        let mut all = json!({"NativePath": "", "Vendor": "", "Model": "", "Serial": "SERIAL0001", "Type": 2, "PowerSupply": false, "Percentage": 0.0, "IsPresent": true, "State": 0, "BatteryLevel": 1});
        for (k, v) in over.as_object().unwrap() {
            all[k] = v.clone();
        }
        let wrapped: serde_json::Map<String, serde_json::Value> = all.as_object().unwrap().iter().map(|(k, v)| (k.clone(), json!({"type": "x", "data": v}))).collect();
        json!({"type": "a{sv}", "data": [wrapped]})
    }

    pub fn list(mut f: FakeRunner, paths: &[&str]) -> FakeRunner {
        let mut cmd = BUSCTL.to_vec();
        cmd.extend(["call", BUS, ROOT, BUS, "EnumerateDevices"]);
        f = f.reply(&cmd, 0, json!({"type": "ao", "data": [paths]}).to_string().as_bytes(), b"");
        f
    }

    pub fn device(f: FakeRunner, path: &str, answer: serde_json::Value) -> FakeRunner {
        let mut cmd = BUSCTL.to_vec();
        cmd.extend(["call", BUS, path]);
        f.reply(&cmd, 0, answer.to_string().as_bytes(), b"")
    }

    fn one(over: serde_json::Value) -> Option<Battery> {
        let path = "/org/freedesktop/UPower/devices/x_1";
        read(&device(list(FakeRunner::new(), &[path]), path, props(over))).unwrap().pop().and_then(|(_, b)| b)
    }

    #[test]
    fn a_mouse_and_bluetooth_headphones_are_read() {
        let f = list(FakeRunner::new(), &[MOUSE, HEADPHONES]);
        let f = device(f, MOUSE, props(json!({"NativePath": "hidpp_battery_0", "Vendor": "Logitech", "Model": "Logitech MX Master 3S", "Type": 5, "Percentage": 88.0, "State": 2})));
        let f = device(f, HEADPHONES, props(json!({"NativePath": "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF", "Model": "Example Buds", "Type": 19, "Percentage": 74.4})));
        let v: Vec<Battery> = read(&f).unwrap().into_iter().filter_map(|(_, b)| b).collect();
        assert_eq!((v[0].name.as_str(), v[0].kind, v[0].percent, v[0].status.as_str(), v[0].label.as_str()), ("hidpp_battery_0", Kind::Mouse, Some(88), "Discharging", "Logitech MX Master 3S"));
        assert_eq!((v[1].kind, v[1].percent, v[1].status.as_str(), v[1].label.as_str(), v[1].is_peripheral), (Kind::Headphones, Some(74), "Unknown", "Example Buds", true));
        // Only questions, and none that could open a password window.
        for c in f.calls() {
            assert_eq!(c[0], "/usr/bin/busctl");
            assert!(c.iter().any(|a| a == "--allow-interactive-authorization=no"));
            assert!(c.iter().any(|a| a == "EnumerateDevices" || a == "GetAll"), "{c:?}");
        }
    }

    #[test]
    fn a_rough_level_gives_the_word_and_never_the_stand_in_number() {
        for (level, word) in [(3, Some("Low")), (4, Some("Critical")), (6, Some("Normal")), (7, Some("High")), (8, Some("Full")), (0, None), (2, None)] {
            let b = one(json!({"Type": 12, "Percentage": 55.0, "BatteryLevel": level})).unwrap();
            assert_eq!((b.percent, b.level_word.as_deref()), (None, word), "level {level}");
        }
        let b = one(json!({"Type": 12, "Percentage": 55.0, "BatteryLevel": 1})).unwrap();
        assert_eq!((b.percent, b.level_word), (Some(55), None));
        assert_eq!(one(json!({"Percentage": 180.0})).unwrap().percent, Some(100));
        assert_eq!(one(json!({"Percentage": "lots"})).unwrap().percent, None);
    }

    #[test]
    fn mains_absent_batteries_and_the_display_device_are_left_out() {
        assert!(one(json!({"Type": 1})).is_none());
        assert!(one(json!({"IsPresent": false})).is_none());
        let f = list(FakeRunner::new(), &["/org/freedesktop/UPower/devices/DisplayDevice", "/org/freedesktop/UPower/devices/../x", "/other/y"]);
        assert_eq!(read(&f).unwrap(), vec![]);
        assert_eq!(f.calls().len(), 1, "an odd path is never passed on");
    }

    #[test]
    fn the_computer_its_ups_and_an_unplaced_accessory_are_told_apart() {
        let k = |o| one(o).map(|b| (b.kind, b.is_peripheral)).unwrap();
        assert_eq!(k(json!({"Type": 2, "PowerSupply": true})), (Kind::Computer, false));
        assert_eq!(k(json!({"Type": 2, "PowerSupply": false})), (Kind::Other, true));
        assert_eq!(k(json!({"Type": 3, "PowerSupply": true})), (Kind::Ups, false));
        assert_eq!(k(json!({"Type": 11})), (Kind::Other, true));
        assert_eq!(k(json!({"Type": 999})), (Kind::Other, true));
    }

    #[test]
    fn a_nameless_bluetooth_device_does_not_show_its_address() {
        // BlueZ uses the address, written with dashes, as the name of a device that has none.
        let b = one(json!({"Model": "AA-BB-CC-DD-EE-FF", "Type": 17, "NativePath": "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF"})).unwrap();
        assert_eq!((b.model.as_deref(), b.label.as_str()), (None, "Wireless device"));
        assert!(!serde_json::to_string(&b).unwrap().contains("AA"));
    }

    #[test]
    fn a_device_that_did_not_answer_is_listed_without_a_battery_and_no_service_is_none() {
        assert_eq!(read(&list(FakeRunner::new(), &[MOUSE])).unwrap(), vec![(MOUSE.to_string(), None)]);
        assert!(read(&FakeRunner::new()).is_none());
        assert!(read(&FakeRunner::new().reply(&["/usr/bin/busctl"], 1, b"", b"The name is not activatable")).is_none());
        assert!(read(&FakeRunner::new().reply(&["/usr/bin/busctl"], 0, b"junk", b"")).is_none());
    }

    /// The real service on this computer (reads only). Prints nothing that identifies a device beyond its model.
    #[test]
    #[ignore = "asks the real UPower on the system bus; run by hand"]
    fn the_real_upower_answers() {
        for (_, b) in read(&crate::runner::RealRunner).expect("UPower answers") {
            println!("{}", serde_json::to_string(&b).unwrap());
        }
    }
}
