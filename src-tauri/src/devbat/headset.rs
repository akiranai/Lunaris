//! Battery levels from HeadsetControl, a free tool (GPL-3, https://github.com/Sapd/HeadsetControl) that knows the
//! private questions many gaming headsets answer over their own USB dongle. Lunaris only uses it when it is
//! installed, and only asks how full the battery is (`-b`); it never passes an option that sets anything.
//!
//! The JSON was read from the tool's source at 4.4.0 (`cli/output/output_data.hpp`, `cli/output/output.cpp`,
//! `cli/main.cpp`): a `devices` list, each with `device` (the tool's own name for it), `vendor` and `product` (the
//! USB names), `id_vendor` and `id_product` ("0x03f0"), `capabilities`, a `battery` object and, when a question
//! failed, `errors` by capability. A headset that is off or did not answer has `BATTERY_UNAVAILABLE` and -1.

use crate::runner::{RunOpts, Runner};
use crate::sample::battery::{base_label, clean_text, Battery, Kind, UsbId};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where a package puts the tool. No search along PATH: a program of that name elsewhere is not started.
const PLACES: [&str; 2] = ["usr/bin/headsetcontrol", "usr/local/bin/headsetcontrol"];
/// The tool waits up to 5 s for each answer of each headset; this ends one that hangs.
const LIMIT: Duration = Duration::from_secs(20);
/// The pretend headset the tool has for its developers; never a real one.
const PRETEND: UsbId = (0xf00b, 0xa00c);
const MAX_HEADSETS: usize = 16;
const MAX_OUTPUT: u64 = 256 * 1024;

/// The installed tool, if any (`root` is `/`, or a test's folder).
pub fn find(root: &Path) -> Option<PathBuf> {
    PLACES.iter().map(|p| root.join(p)).find(|p| p.is_file())
}

/// One headset the tool recognised.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub usb: UsbId,
    /// The tool knows a way to ask this model for its battery (it also lists wired headsets).
    pub can_ask: bool,
    /// The tool was not allowed to open the dongle: its device rules apply only after the dongle is plugged in again.
    pub locked_out: bool,
    /// Its battery; `None` when it is switched off, out of reach or did not answer.
    pub battery: Option<Battery>,
}

/// The headsets the tool recognises, or `None` when it gave no usable answer at all.
pub fn read(runner: &dyn Runner, tool: &Path) -> Option<Vec<Seen>> {
    read_within(runner, tool, LIMIT)
}

fn read_within(runner: &dyn Runner, tool: &Path, timeout: Duration) -> Option<Vec<Seen>> {
    let argv: Vec<String> = [tool.to_str()?, "-b", "-o", "json"].iter().map(|s| s.to_string()).collect();
    // The exit code says nothing here: it is 1 when no headset is connected, with a proper (empty) list.
    let out = runner.run_with(&argv, &RunOpts { stdin: &[], cwd: None, env: &[], clear_env: false, timeout, cancel: None, max_output: MAX_OUTPUT }).ok()?;
    parse(&out.stdout)
}

fn parse(json: &[u8]) -> Option<Vec<Seen>> {
    let v: Value = serde_json::from_slice(json).ok()?;
    Some(v.get("devices")?.as_array()?.iter().filter_map(seen).take(MAX_HEADSETS).collect())
}

fn usb_number(v: Option<&Value>) -> Option<u16> {
    u16::from_str_radix(v?.as_str()?.trim_start_matches("0x"), 16).ok()
}

fn seen(d: &Value) -> Option<Seen> {
    let usb = (usb_number(d.get("id_vendor"))?, usb_number(d.get("id_product"))?);
    if usb == PRETEND {
        return None;
    }
    let text = |k: &str| d.get(k).and_then(Value::as_str).and_then(clean_text);
    let battery = d.get("battery");
    let level = battery.and_then(|b| b.get("level")).and_then(Value::as_i64).and_then(|n| u8::try_from(n).ok()).filter(|n| *n <= 100);
    let status = match battery.and_then(|b| b.get("status")).and_then(Value::as_str) {
        Some("BATTERY_CHARGING") => Some("Charging"),
        Some("BATTERY_AVAILABLE") => Some("Discharging"),
        // BATTERY_UNAVAILABLE, BATTERY_TIMEOUT, BATTERY_ERROR or a word of a later version: no reading.
        _ => None,
    };
    let (maker, model) = match text("device") {
        Some(own) if !covers_several(&own) => (None, Some(own)),
        own => match text("product") {
            Some(p) => (text("vendor"), Some(p)),
            None => (None, own),
        },
    };
    Some(Seen {
        usb,
        can_ask: battery.is_some() || d.get("capabilities").and_then(Value::as_array).is_some_and(|c| c.iter().any(|x| x == "CAP_BATTERY_STATUS")),
        locked_out: d.get("errors").and_then(|e| e.get("battery")).and_then(Value::as_str).is_some_and(|m| m.contains("Could not open device")),
        battery: level.zip(status).map(|(percent, status)| Battery {
            name: format!("headsetcontrol:{:04x}:{:04x}", usb.0, usb.1),
            kind: Kind::Headset,
            percent: Some(percent),
            level_word: None,
            status: status.into(),
            is_peripheral: true,
            label: base_label(model.as_deref(), maker.as_deref(), true),
            model,
            maker,
            usb: Some(usb),
            own: None,
        }),
    })
}

/// The tool names some groups of models at once ("Logitech G633/G635/G733", "Corsair Headset Device"); the USB name
/// is the better one then.
fn covers_several(name: &str) -> bool {
    name.contains(['/', '(']) || name.contains("Device") || name.contains("Series")
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::runner::FakeRunner;
    use serde_json::json;

    pub const CLOUD: UsbId = (0x03f0, 0x02cc);

    pub fn headset(device: &str, ids: (&str, &str), battery: Value) -> Value {
        json!({"status": "success", "device": device, "vendor": "HP, Inc", "product": device, "id_vendor": ids.0, "id_product": ids.1, "capabilities": ["CAP_SIDETONE", "CAP_BATTERY_STATUS"], "battery": battery})
    }

    pub fn answer(devices: Vec<Value>) -> Vec<u8> {
        json!({"name": "HeadsetControl", "version": "4.4.0", "api_version": "1.10", "hidapi_version": "0.15.0", "device_count": devices.len(), "devices": devices}).to_string().into_bytes()
    }

    pub fn cloud(battery: Value) -> Value {
        headset("HyperX Cloud III S Wireless", ("0x03f0", "0x02cc"), battery)
    }

    fn ask(out: &[u8], code: i32) -> Option<Vec<Seen>> {
        read(&FakeRunner::new().reply(&["/usr/bin/headsetcontrol", "-b", "-o", "json"], code, out, b""), Path::new("/usr/bin/headsetcontrol"))
    }

    #[test]
    fn a_level_and_charging_are_read() {
        let v = ask(&answer(vec![cloud(json!({"status": "BATTERY_AVAILABLE", "level": 64, "voltage_mv": 3900}))]), 0).unwrap();
        let b = v[0].battery.as_ref().unwrap();
        assert_eq!((v[0].usb, b.percent, b.status.as_str(), b.label.as_str(), b.kind), (CLOUD, Some(64), "Discharging", "HyperX Cloud III S Wireless", Kind::Headset));
        let v = ask(&answer(vec![cloud(json!({"status": "BATTERY_CHARGING", "level": 12}))]), 0).unwrap();
        assert_eq!(v[0].battery.as_ref().unwrap().status, "Charging");
    }

    #[test]
    fn off_timed_out_or_odd_is_a_known_headset_without_a_reading() {
        for b in [json!({"status": "BATTERY_UNAVAILABLE", "level": -1}), json!({"status": "BATTERY_TIMEOUT", "level": 40}), json!({"status": "BATTERY_ERROR", "level": 0}), json!({"status": "BATTERY_AVAILABLE", "level": -1}), json!({"status": "BATTERY_AVAILABLE", "level": 255}), json!({"status": "SOMETHING_NEW", "level": 50}), json!("?")] {
            let v = ask(&answer(vec![cloud(b.clone())]), 0).unwrap();
            assert_eq!((v.len(), v[0].can_ask, v[0].battery.is_none(), v[0].locked_out), (1, true, true, false), "{b}");
        }
    }

    #[test]
    fn a_dongle_the_tool_may_not_open_is_told_apart_from_a_silent_one() {
        let mut d = cloud(json!({"status": "BATTERY_UNAVAILABLE", "level": -1}));
        d["errors"] = json!({"battery": "Could not open device"});
        assert!(ask(&answer(vec![d.clone()]), 0).unwrap()[0].locked_out);
        d["errors"] = json!({"battery": "Headset not connected"});
        assert!(!ask(&answer(vec![d]), 0).unwrap()[0].locked_out);
    }

    #[test]
    fn several_headsets_and_the_names_of_groups() {
        let mut group = headset("Logitech G633/G635/G733/G933/G935", ("0x046d", "0x0ab5"), json!({"status": "BATTERY_AVAILABLE", "level": 80}));
        group["vendor"] = json!("Logitech");
        group["product"] = json!("G733 Gaming Headset");
        let v = ask(&answer(vec![cloud(json!({"status": "BATTERY_AVAILABLE", "level": 64})), group]), 0).unwrap();
        assert_eq!(v.iter().map(|s| s.battery.as_ref().unwrap().label.clone()).collect::<Vec<_>>(), ["HyperX Cloud III S Wireless", "Logitech G733 Gaming Headset"]);
    }

    #[test]
    fn a_wired_headset_the_tool_cannot_ask_is_marked_so() {
        let wired = json!({"device": "HyperX Cloud 3", "id_vendor": "0x03f0", "id_product": "0x089d", "capabilities": ["CAP_SIDETONE"]});
        let v = ask(&answer(vec![wired]), 0).unwrap();
        assert_eq!((v[0].can_ask, v[0].battery.is_none()), (false, true));
    }

    #[test]
    fn the_pretend_headset_never_appears() {
        let fake = headset("HeadsetControl Test device", ("0xf00b", "0xa00c"), json!({"status": "BATTERY_AVAILABLE", "level": 42}));
        assert_eq!(ask(&answer(vec![fake]), 0).unwrap(), vec![]);
    }

    #[test]
    fn no_headset_is_an_answer_and_junk_or_a_hang_is_not() {
        assert_eq!(ask(&answer(vec![]), 1).unwrap(), vec![], "the tool ends with 1 when nothing is connected");
        for junk in [&b""[..], b"Error: unknown option", b"{\"devices\": 5}", b"[]", b"\xff\xfe"] {
            assert!(ask(junk, 0).is_none());
        }
        let ids = json!({"device": "x", "id_vendor": 5, "id_product": "0xzz"});
        assert_eq!(ask(&answer(vec![ids]), 0).unwrap(), vec![], "a headset without a readable id is left out");
        let hangs = FakeRunner::new().hang(&["/usr/bin/headsetcontrol"]);
        assert!(read_within(&hangs, Path::new("/usr/bin/headsetcontrol"), Duration::from_millis(30)).is_none());
        assert_eq!(hangs.calls().len(), 1, "it was started, and stopped");
    }

    #[test]
    fn only_the_battery_question_is_ever_asked() {
        let f = FakeRunner::new().reply(&["/usr/bin/headsetcontrol"], 0, &answer(vec![]), b"");
        read(&f, Path::new("/usr/bin/headsetcontrol"));
        assert_eq!(f.calls(), vec![vec!["/usr/bin/headsetcontrol", "-b", "-o", "json"]]);
    }

    #[test]
    fn the_tool_is_found_only_where_a_package_puts_it() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(find(t.path()), None);
        crate::sample::testutil::put(t.path(), "usr/local/bin/headsetcontrol", "x");
        assert_eq!(find(t.path()), Some(t.path().join("usr/local/bin/headsetcontrol")));
        crate::sample::testutil::put(t.path(), "usr/bin/headsetcontrol", "x");
        assert_eq!(find(t.path()), Some(t.path().join("usr/bin/headsetcontrol")));
    }
}
