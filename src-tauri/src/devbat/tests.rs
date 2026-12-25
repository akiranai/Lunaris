use super::headset::tests::{answer, cloud, CLOUD};
use super::silent::{rows, usb_devices, Tool};
use super::upower::tests::{device, list, props, HEADPHONES, MOUSE};
use super::*;
use crate::runner::FakeRunner;
use crate::sample::testutil::put;
use serde_json::json;

fn bat(name: &str, model: &str, percent: Option<u8>) -> Battery {
    Battery { name: name.into(), percent, status: "Discharging".into(), is_peripheral: true, label: battery::base_label(Some(model), None, true), model: Some(model.into()), ..Default::default() }
}

fn made_by(mut b: Battery, maker: &str) -> Battery {
    b.maker = Some(maker.into());
    b.label = battery::base_label(b.model.as_deref(), Some(maker), true);
    b
}

fn labels(v: &[Battery]) -> Vec<(&str, Option<u8>)> {
    v.iter().map(|b| (b.label.as_str(), b.percent)).collect()
}

// ---- merge ----

#[test]
fn upower_gives_a_kernel_battery_its_kind_and_the_kernel_keeps_the_level() {
    let k = made_by(bat("hidpp_battery_0", "MX Master 3S", Some(67)), "Logitech");
    let u = Battery { kind: Kind::Mouse, status: "Charging".into(), ..made_by(bat("hidpp_battery_0", "Logitech MX Master 3S", Some(70)), "Logitech") };
    let m = merge(vec![k.clone()], std::slice::from_ref(&u), &[]);
    assert_eq!((m.len(), m[0].kind, m[0].percent, m[0].status.as_str(), m[0].label.as_str(), m[0].name.as_str()), (1, Kind::Mouse, Some(67), "Discharging", "Logitech MX Master 3S", "hidpp_battery_0"));
    // The same when UPower gives the whole path, and a nameless one gets UPower's name.
    let nameless = Battery { model: None, maker: None, label: "Wireless device".into(), ..k };
    let m = merge(vec![nameless], &[Battery { name: "/sys/devices/usb3/3-1/power_supply/hidpp_battery_0".into(), ..u }], &[]);
    assert_eq!(labels(&m), [("Logitech MX Master 3S", Some(67))]);
}

#[test]
fn a_bluetooth_mouse_the_kernel_and_bluez_both_report_appears_once() {
    let k = bat("hid-aa:bb:cc:0d:ee:ff-battery", "Example Mouse", Some(50));
    let u = Battery { kind: Kind::Mouse, ..bat("/org/bluez/hci0/dev_AA_BB_CC_0D_EE_FF", "Example Mouse", Some(49)) };
    let m = merge(vec![k], &[u.clone(), Battery { name: "hid-aa:bb:cc:0d:ee:ff-battery".into(), ..u }], &[]);
    assert_eq!((labels(&m), m[0].kind), (vec![("Example Mouse", Some(50))], Kind::Mouse));
}

#[test]
fn a_battery_the_kernel_dropped_does_not_live_on_in_upowers_last_answer() {
    assert_eq!(merge(vec![], &[bat("hidpp_battery_0", "Mouse", Some(5))], &[]), vec![]);
    assert_eq!(merge(vec![], &[bat("/org/bluez/hci0/dev_AA_BB_CC_0D_EE_FF", "Buds", Some(5))], &[]).len(), 1);
}

#[test]
fn a_headset_two_sources_know_appears_once() {
    let tool = |b: Battery| Battery { kind: Kind::Headset, usb: Some(CLOUD), ..b };
    // by the USB numbers, whatever the names say
    let k = Battery { usb: Some(CLOUD), ..bat("headset_battery_0", "HP Headset", Some(40)) };
    let m = merge(vec![k], &[], &[tool(bat("headsetcontrol:03f0:02cc", "HyperX Cloud III S Wireless", Some(44)))]);
    assert_eq!((labels(&m), m[0].kind), (vec![("HP Headset", Some(40))], Kind::Headset));
    // by name, when one of them came over Bluetooth
    let h = tool(made_by(bat("headsetcontrol:03f0:02cc", "HyperX Cloud III S Wireless", Some(44)), "HP, Inc"));
    let m = merge(vec![], &[bat("/org/bluez/hci0/dev_AA_BB_CC_0D_EE_FF", "HyperX Cloud III S", None)], std::slice::from_ref(&h));
    assert_eq!(labels(&m), [("HyperX Cloud III S", Some(44))], "a level only one of them has is used");
    // different numbers, or another model, are two devices
    let other = Battery { usb: Some((0x03f0, 0x1111)), ..bat("x", "HyperX Cloud III S Wireless", Some(1)) };
    assert_eq!(merge(vec![other], &[], std::slice::from_ref(&h)).len(), 2);
    assert_eq!(merge(vec![], &[bat("/org/bluez/hci0/dev_AA_BB_CC_0D_EE_FF", "HyperX Cloud III", Some(9))], std::slice::from_ref(&h)).len(), 2);
}

#[test]
fn names_are_compared_without_the_words_that_say_nothing() {
    let same = |a: (&str, &str), b: (&str, &str)| {
        let m = |(maker, model): (&str, &str)| if maker.is_empty() { bat("", model, None) } else { made_by(bat("", model, None), maker) };
        same_device(&m(a), &m(b))
    };
    assert!(same(("Logitech", "G733 Gaming Headset"), ("", "Logitech G733")));
    assert!(same(("SteelSeries ", "SteelSeries Arctis 7"), ("SteelSeries", "Arctis 7 Wireless")));
    assert!(!same(("SteelSeries", "Arctis 7"), ("SteelSeries", "Arctis 7+")));
    assert!(!same(("", "G Pro"), ("", "G Pro 2")), "a version number counts");
    assert!(!same(("Acme", "One"), ("Other", "One")), "one word is too little when the makers differ");
    assert!(!same(("", "Wireless Headset"), ("", "Wireless Gaming Headset")), "nothing left to compare");
}

#[test]
fn the_order_is_computer_supply_then_accessories_by_name_and_twins_are_numbered() {
    let own = |name: &str, kind, label: &str| Battery { name: name.into(), kind, label: label.into(), ..Default::default() };
    let kernel = vec![bat("b", "zebra", Some(1)), own("BAT1", Kind::Computer, "Battery"), bat("m2", "Mouse", Some(3)), own("BAT0", Kind::Computer, "Battery"), bat("m1", "Mouse", Some(2))];
    let ups = own("/sys/devices/usb1/1-1/usbmisc/hiddev0", Kind::Ups, "Example UPS");
    let m = merge(kernel, &[ups, bat("/org/bluez/hci0/dev_AA_BB_CC_0D_EE_FF", "Buds", Some(9))], &[bat("headsetcontrol:1:2", "Zebra", Some(8))]);
    assert_eq!(m.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(), ["Battery", "Battery #2", "Example UPS", "Buds", "Mouse", "Mouse #2", "zebra"]);
    assert_eq!(m.iter().filter(|b| b.label.starts_with("Mouse")).map(|b| b.percent).collect::<Vec<_>>(), [Some(2), Some(3)]);
}

// ---- asking ----

fn tree() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "usr/bin/headsetcontrol", "");
    t
}

/// UPower with headphones at `pct` (None: listed, but without an answer), the headset tool with `headset`.
fn world(root: &Path, pct: Option<f64>, headset: Option<serde_json::Value>) -> (Arc<FakeRunner>, Arc<Devices>) {
    let mut f = list(FakeRunner::new(), &[HEADPHONES]);
    if let Some(p) = pct {
        f = device(f, HEADPHONES, props(json!({"NativePath": "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF", "Model": "Example Buds", "Type": 19, "Percentage": p})));
    }
    if let Some(h) = headset {
        f = f.reply(&[root.join("usr/bin/headsetcontrol").to_str().unwrap()], 0, &answer(vec![h]), b"");
    }
    let f = Arc::new(f);
    (f.clone(), Arc::new(Devices::new(root.to_path_buf(), f)))
}

fn full(level: i64) -> serde_json::Value {
    cloud(json!({"status": "BATTERY_AVAILABLE", "level": level}))
}

fn wait(d: &Devices) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while d.asking_upower.load(std::sync::atomic::Ordering::SeqCst) || d.asking_headsets.load(std::sync::atomic::Ordering::SeqCst) {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// How often each source has been asked: (UPower, headset tool).
fn asked(f: &FakeRunner) -> (usize, usize) {
    let c = f.calls();
    (c.iter().filter(|a| a.iter().any(|x| x == "EnumerateDevices")).count(), c.iter().filter(|a| a[0].ends_with("headsetcontrol")).count())
}

#[test]
fn all_sources_together_make_one_list() {
    let t = tree();
    put(t.path(), "sys/class/power_supply/hidpp_battery_0/type", "Battery");
    put(t.path(), "sys/class/power_supply/hidpp_battery_0/scope", "Device");
    put(t.path(), "sys/class/power_supply/hidpp_battery_0/model_name", "Example Mouse");
    put(t.path(), "sys/class/power_supply/hidpp_battery_0/capacity", "67");
    let (_, d) = world(t.path(), Some(74.0), Some(full(18)));
    assert_eq!(labels(&d.merged(1000)), [("Example Mouse", Some(67))], "before anything was asked");
    d.ask_upower(1000);
    d.ask_headsets(1000);
    assert_eq!(labels(&d.merged(1000)), [("Example Buds", Some(74)), ("Example Mouse", Some(67)), ("HyperX Cloud III S Wireless", Some(18))]);
    // Everything that goes to the window, looked at as a whole: no address, no serial number.
    let text = serde_json::to_string(&d.merged(1000)).unwrap();
    assert!(!text.contains("AA") && !text.contains("SERIAL") && !text.contains("bluez"), "{text}");
}

#[test]
fn a_reading_lives_fifteen_minutes_without_news_and_a_gone_device_not_at_all() {
    let buds = || vec![("a".to_string(), Some(bat("a", "Buds", Some(50))))];
    let mut kept = BTreeMap::new();
    renew(&mut kept, buds(), 1000, None);
    renew(&mut kept, vec![("a".to_string(), None)], 1000 + STALE_S - 1, None);
    assert_eq!(kept["a"].1, 1000, "still the old reading, with its old time");
    assert!(fresh(&kept["a"], 1000 + STALE_S - 1, None) && !fresh(&kept["a"], 1000 + STALE_S, None));
    renew(&mut kept, vec![("a".to_string(), None)], 1000 + STALE_S, None);
    assert!(kept.is_empty());
    renew(&mut kept, buds(), 5000, None);
    renew(&mut kept, vec![], 5001, None);
    assert!(kept.is_empty(), "a successful answer without it: gone at once");
}

#[test]
fn a_source_that_stops_answering_keeps_its_last_word_for_fifteen_minutes() {
    let t = tree();
    let (_, d) = world(t.path(), Some(74.0), Some(full(18)));
    d.ask_upower(1000);
    d.ask_headsets(1000);
    let silent = Devices { runner: Arc::new(FakeRunner::new()), known: Mutex::new(std::mem::take(&mut lock(&d.known))), ..Devices::new(t.path().into(), Arc::new(FakeRunner::new())) };
    silent.ask_upower(1400);
    silent.ask_headsets(1400);
    assert_eq!(silent.merged(1899).len(), 2);
    assert_eq!(silent.merged(1900).len(), 0);
}

#[test]
fn the_pace_follows_the_window_and_a_game_or_password_holds_it_back() {
    let t = tree();
    let (f, d) = world(t.path(), Some(74.0), Some(full(18)));
    let go = |now: i64, shown: bool, busy: bool| {
        d.tick(now, shown, true, || busy);
        wait(&d);
        asked(&f)
    };
    assert_eq!(go(1000, true, true), (0, 0), "not even the first time while busy");
    assert_eq!(go(1001, true, false), (1, 1));
    assert_eq!(go(1060, true, false), (1, 1));
    assert_eq!(go(1061, true, false), (2, 1), "UPower every minute while the window shows");
    assert_eq!(go(1200, false, false), (2, 1));
    assert_eq!(go(1301, false, false), (2, 2), "headsets every five minutes");
    assert_eq!(go(1361, false, false), (3, 2), "UPower every five minutes when it does not");
    assert_eq!(go(1700, true, true), (3, 2));
    assert_eq!(go(1701, true, false), (4, 3));
}

#[test]
fn a_device_that_comes_or_goes_is_asked_about_at_once_and_ten_seconds_later_also_in_a_game() {
    let t = tree();
    let (f, d) = world(t.path(), Some(74.0), Some(full(18)));
    let go = |now: i64| {
        d.tick(now, false, true, || now > 1000);
        wait(&d);
        asked(&f)
    };
    assert_eq!(go(1000), (1, 1));
    put(t.path(), "sys/bus/usb/devices/6-3/product", "x");
    assert_eq!(go(1004), (1, 1), "looked at most every five seconds");
    assert_eq!(go(1005), (2, 2));
    assert_eq!(go(1014), (2, 2));
    assert_eq!(go(1015), (3, 3));
    assert_eq!(go(1030), (3, 3));
    std::fs::remove_dir_all(t.path().join("sys/bus/usb/devices/6-3")).unwrap();
    assert_eq!(go(1036), (4, 4));
}

#[test]
fn the_switch_in_settings_stops_the_tool_and_forgets_what_it_said() {
    let t = tree();
    let (f, d) = world(t.path(), None, Some(full(18)));
    d.tick(1000, true, true, || false);
    wait(&d);
    assert_eq!(labels(&d.merged(1000)), [("HyperX Cloud III S Wireless", Some(18))]);
    d.tick(1005, true, false, || false);
    wait(&d);
    assert!(d.merged(1005).is_empty());
    assert_eq!(asked(&f).1, 1);
    d.tick(1010, true, true, || false);
    wait(&d);
    assert_eq!((asked(&f).1, d.merged(1010).len()), (2, 1), "switched on again: asked at once");
}

#[test]
fn a_tick_never_waits_for_a_program_and_asks_one_question_at_a_time() {
    let t = tree();
    let tool = t.path().join("usr/bin/headsetcontrol");
    let f = Arc::new(list(FakeRunner::new(), &[]).hang(&[tool.to_str().unwrap()]));
    let d = Arc::new(Devices::new(t.path().into(), f.clone()));
    let t0 = std::time::Instant::now();
    for i in 0..5 {
        d.tick(1000 + i * 400, true, true, || false);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(t0.elapsed() < std::time::Duration::from_secs(2));
    assert_eq!(asked(&f), (5, 1), "a headset that does not answer holds up neither the tick nor UPower");
}

#[test]
fn without_the_tool_nothing_is_started_for_it() {
    let t = tempfile::tempdir().unwrap();
    let (f, d) = world(t.path(), None, Some(full(18)));
    d.tick(1000, true, true, || false);
    wait(&d);
    assert_eq!(asked(&f), (1, 0));
    assert!(!d.has_tool());
}

/// A runner whose answers can be changed while `Devices` holds it.
struct Swap(Mutex<Arc<FakeRunner>>);

impl Swap {
    fn now(&self) -> Arc<FakeRunner> {
        lock(&self.0).clone()
    }
}

impl Runner for Swap {
    fn run(&self, argv: &[String]) -> std::io::Result<crate::runner::Output> {
        self.now().run(argv)
    }
    fn stream(&self, argv: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
        self.now().stream(argv)
    }
    fn run_with(&self, argv: &[String], opts: &crate::runner::RunOpts) -> std::io::Result<crate::runner::Output> {
        self.now().run_with(argv, opts)
    }
}

#[test]
fn a_long_game_does_not_age_the_readings_and_a_device_unplugged_in_it_still_goes() {
    let t = desk();
    std::fs::remove_file(t.path().join("sys/class/power_supply/hidpp_battery_0")).unwrap();
    put(t.path(), "usr/bin/headsetcontrol", "");
    let swap = Arc::new(Swap(Mutex::new(world(t.path(), Some(74.0), Some(full(18))).0)));
    let d = Arc::new(Devices::new(t.path().into(), swap.clone()));
    let go = |from: i64, to: i64, busy: bool| {
        for now in (from..=to).step_by(5) {
            d.tick(now, false, true, || busy);
            wait(&d);
            // What the window sees at any moment, also just before the next tick.
            for at in [now, now + 4] {
                if d.merged(at).len() == 2 {
                    assert!(!d.unlisted(at, true).iter().any(|r| r.label.starts_with("HyperX")), "at {at}");
                }
            }
        }
        labels(&d.merged(to)).iter().map(|(l, p)| (l.to_string(), *p)).collect::<Vec<_>>()
    };
    let both = |buds, headset| vec![("Example Buds".to_string(), Some(buds)), ("HyperX Cloud III S Wireless".to_string(), Some(headset))];
    assert_eq!(go(1000, 1290, false), both(74, 18));
    let before = asked(&swap.now());
    let game = 1295;
    assert_eq!(go(game, game + 20 * 60, true), both(74, 18), "twenty minutes");
    assert_eq!(go(game + 20 * 60 + 5, game + 3 * 3600, true), both(74, 18), "three hours");
    assert_eq!(asked(&swap.now()), before, "and nothing was asked meanwhile");
    // The game ends: asked at once, and the new levels are there.
    let end = game + 3 * 3600 + 5;
    *lock(&swap.0) = world(t.path(), Some(60.0), Some(full(9))).0;
    assert_eq!(go(end, end, false), both(60, 9));
    // The next game: the dongle is pulled out. Only the headset goes, without waiting for the end.
    assert_eq!(go(end + 5, end + 1800, true), both(60, 9));
    let mut gone = list(FakeRunner::new(), &[HEADPHONES]);
    gone = device(gone, HEADPHONES, props(json!({"NativePath": "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF", "Model": "Example Buds", "Type": 19, "Percentage": 58.0})));
    *lock(&swap.0) = Arc::new(gone.reply(&[t.path().join("usr/bin/headsetcontrol").to_str().unwrap()], 1, &answer(vec![]), b""));
    std::fs::remove_file(t.path().join("sys/bus/usb/devices/1-2.1")).unwrap();
    assert_eq!(go(end + 1805, end + 1805, true), vec![("Example Buds".to_string(), Some(58))]);
}

#[test]
fn after_a_game_an_answer_that_fails_ages_the_reading_from_where_it_was() {
    let t = tree();
    let swap = Arc::new(Swap(Mutex::new(world(t.path(), Some(74.0), None).0)));
    let d = Arc::new(Devices::new(t.path().into(), swap.clone()));
    let go = |now: i64, busy: bool| {
        d.tick(now, false, true, || busy);
        wait(&d);
        d.merged(now).len()
    };
    assert_eq!(go(1000, false), 1);
    *lock(&swap.0) = Arc::new(FakeRunner::new());
    assert_eq!((go(1200, true), go(9200, true)), (1, 1));
    // 200 s before the game, nothing during it: 700 s are left.
    assert_eq!((go(9200, false), go(9899, false), go(9900, false)), (1, 1, 0));
}

#[test]
fn a_headset_whose_last_answer_held_a_level_is_never_said_to_be_silent() {
    let t = desk();
    put(t.path(), "usr/bin/headsetcontrol", "");
    let d = world(t.path(), None, Some(full(18))).1;
    d.ask_headsets(1000);
    // The computer slept for an hour and nothing has been asked since.
    assert!(!d.unlisted(4600, true).iter().any(|r| r.label.starts_with("HyperX")));
}

#[test]
fn two_dongles_of_one_model_keep_two_names() {
    let t = tree();
    let tool = t.path().join("usr/bin/headsetcontrol");
    let f = FakeRunner::new().reply(&[tool.to_str().unwrap()], 0, &answer(vec![full(18), full(80)]), b"");
    let d = Devices::new(t.path().into(), Arc::new(f));
    d.ask_headsets(1000);
    let m = d.merged(1000);
    assert_eq!(m.iter().map(|b| (b.name.as_str(), b.label.as_str(), b.percent)).collect::<Vec<_>>(), [("headsetcontrol:03f0:02cc", "HyperX Cloud III S Wireless", Some(18)), ("headsetcontrol:03f0:02cc#2", "HyperX Cloud III S Wireless #2", Some(80))]);
}

#[test]
fn a_bluetooth_mouse_that_leaves_does_not_live_on_under_its_other_name() {
    let t = tempfile::tempdir().unwrap();
    let dir = "sys/class/power_supply/hid-aa:bb:cc:dd:ee:ff-battery";
    for (f, v) in [("type", "Battery"), ("scope", "Device"), ("capacity", "50"), ("model_name", "Example Mouse")] {
        put(t.path(), &format!("{dir}/{f}"), v);
    }
    let d = world(t.path(), Some(49.0), None).1;
    d.ask_upower(1000);
    assert_eq!(d.merged(1000).iter().map(|b| b.name.clone()).collect::<Vec<_>>(), ["hid-aa:bb:cc:dd:ee:ff-battery"]);
    std::fs::remove_dir_all(t.path().join(dir)).unwrap();
    assert_eq!(d.merged(1001), vec![], "UPower's answer is from before it left");
    assert_eq!(d.merged(1002), vec![]);
    d.ask_upower(1003);
    assert_eq!(d.merged(1003).len(), 1, "UPower says again that it is there");
    assert_eq!(d.merged(1004).len(), 1);
}

// ---- connected, but it does not say ----

/// A desk like many: a receiver with a mouse behind it (which has a battery), a headset on its own dongle, a
/// Bluetooth adapter and a hub that both call themselves wireless, a Wi-Fi stick, a wired keyboard, a wired
/// headset, and a nameless keyboard receiver.
fn desk() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let dev = |at: &str, id: (&str, &str), class: &str, maker: &str, product: &str, parts: &[(&str, &str)]| {
        let dir = format!("sys/devices/pci0/usb1/{at}");
        for (f, v) in [("idVendor", id.0), ("idProduct", id.1), ("bDeviceClass", class), ("manufacturer", maker), ("product", product), ("serial", "SERIAL0001")] {
            put(t.path(), &format!("{dir}/{f}"), v);
        }
        let short = at.rsplit('/').next().unwrap();
        for (i, (c, sub)) in parts.iter().enumerate() {
            put(t.path(), &format!("{dir}/{short}:1.{i}/bInterfaceClass"), c);
            put(t.path(), &format!("{dir}/{short}:1.{i}/bInterfaceSubClass"), sub);
        }
        let bus = t.path().join("sys/bus/usb/devices");
        std::fs::create_dir_all(&bus).unwrap();
        std::os::unix::fs::symlink(format!("../../../devices/pci0/usb1/{at}"), bus.join(short)).unwrap();
        if !parts.is_empty() {
            std::os::unix::fs::symlink(format!("../../../devices/pci0/usb1/{at}/{short}:1.0"), bus.join(format!("{short}:1.0"))).unwrap();
        }
    };
    dev("1-1", ("046d", "c547"), "00", "Logitech", "Wireless Receiver", &[("03", "01"), ("03", "00")]);
    let mouse = "sys/devices/pci0/usb1/1-1/1-1:1.1/0003:046D:C547.0003/0003:046D:4099.0004/power_supply/hidpp_battery_0";
    for (f, v) in [("type", "Battery"), ("scope", "Device"), ("capacity", "67"), ("manufacturer", "Logitech"), ("model_name", "MX Master 3S")] {
        put(t.path(), &format!("{mouse}/{f}"), v);
    }
    std::fs::create_dir_all(t.path().join("sys/class/power_supply")).unwrap();
    std::os::unix::fs::symlink(format!("../../../{mouse}"), t.path().join("sys/class/power_supply/hidpp_battery_0")).unwrap();
    dev("1-2", ("1d6b", "0002"), "09", "Example", "Wireless Hub", &[("09", "00")]);
    dev("1-2/1-2.1", ("03f0", "02cc"), "00", "HP, Inc", "HyperX Cloud III S Wireless", &[("01", "01"), ("01", "02"), ("03", "00")]);
    dev("1-3", ("13d3", "3571"), "e0", "", "Wireless Bluetooth Radio", &[("e0", "01"), ("03", "00")]);
    dev("1-4", ("0bda", "8812"), "00", "Realtek", "802.11ac Wireless Adapter", &[("ff", "ff")]);
    dev("1-5", ("1b1c", "1b13"), "00", "Corsair", "K65 Keyboard", &[("03", "01")]);
    dev("1-6", ("1234", "0001"), "00", "Example", "Studio Headset", &[("01", "01"), ("03", "00")]);
    dev("1-7", ("3554", "fa09"), "00", "Keychron", "", &[("03", "01")]);
    put(t.path(), "sys/devices/pci0/usb1/1-7/1-7:1.0/0003:3554:FA09.0005/uevent", "DRIVER=hid-generic\nHID_NAME=2.4G Receiver\nHID_UNIQ=SERIAL0001\n");
    dev("1-8", ("0bda", "b812"), "00", "Example", "Wireless LAN", &[("02", "06"), ("03", "00")]);
    t
}

#[test]
fn only_wireless_devices_without_a_battery_are_named() {
    let t = desk();
    let found = battery::batteries(t.path());
    assert_eq!((labels(&found), found[0].usb), (vec![("Logitech MX Master 3S", Some(67))], Some((0x046d, 0xc547))));
    let r = rows(&usb_devices(t.path()), &found, &Tool::NotInstalled { pacman: true });
    assert_eq!(r.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), ["HyperX Cloud III S Wireless", "Keychron 2.4G Receiver"]);
    assert!(!serde_json::to_string(&r).unwrap().contains("SERIAL"));
    // The receiver counts again once the mouse behind it has no battery at all.
    std::fs::remove_file(t.path().join("sys/class/power_supply/hidpp_battery_0")).unwrap();
    let r = rows(&usb_devices(t.path()), &[], &Tool::NotAskedYet);
    assert_eq!(r.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), ["Keychron 2.4G Receiver", "Logitech Wireless Receiver"]);
}

#[test]
fn a_headset_found_by_another_source_is_not_named() {
    let t = desk();
    let usb = usb_devices(t.path());
    let named = |found: &[Battery]| rows(&usb, found, &Tool::NoAnswer).iter().any(|r| r.label.starts_with("HyperX"));
    assert!(named(&[]) && named(&[bat("x", "Example Buds", Some(1))]));
    assert!(!named(&[Battery { usb: Some(CLOUD), ..bat("headsetcontrol:03f0:02cc", "Cloud", Some(1)) }]));
    assert!(!named(&[bat("/org/bluez/hci0/dev_AA_BB_CC_0D_EE_FF", "HyperX Cloud III S", Some(1))]));
}

#[test]
fn the_reason_says_what_helps() {
    let t = desk();
    let usb = usb_devices(t.path());
    let say = |tool: Tool| rows(&usb, &[], &tool).into_iter().find(|r| r.label.starts_with("HyperX")).map(|r| (r.why, r.copy));
    let seen = |can_ask, locked_out| Tool::Answered(vec![headset::Seen { usb: CLOUD, can_ask, locked_out, battery: None }]);
    let install = "It does not tell Linux its battery level. The free tool HeadsetControl can ask many wireless headsets. Install it and Lunaris will use it by itself.";
    let no_way = "It does not tell Linux its battery level, and Lunaris has no way to ask it.";
    assert_eq!(say(Tool::NotInstalled { pacman: true }).unwrap(), (install.into(), Some("sudo pacman -S headsetcontrol".into())));
    assert_eq!(say(Tool::NotInstalled { pacman: false }).unwrap(), (install.into(), None));
    assert_eq!(say(Tool::SwitchedOff).unwrap().0, "It does not tell Linux its battery level. Asking headsets with HeadsetControl is switched off in Settings.");
    assert_eq!(say(Tool::NotAskedYet), None, "a moment later it is known; until then nothing is claimed");
    assert_eq!(say(Tool::NoAnswer).unwrap().0, "It does not tell Linux its battery level, and HeadsetControl gave no usable answer.");
    assert_eq!(say(Tool::Answered(vec![])).unwrap().0, no_way);
    assert_eq!(say(seen(false, false)).unwrap().0, no_way);
    assert_eq!(say(seen(true, true)).unwrap().0, "HeadsetControl knows this headset but may not talk to it yet. Unplug its USB dongle and plug it in again.");
    assert_eq!(say(seen(true, false)).unwrap().0, "HeadsetControl knows this headset but got no answer. Is it switched on? On Linux this dongle also needs one extra setting: see the note about it in HeadsetControl's README.");
    // Another known headset gets the question without the extra line; a keyboard never hears of the headset tool.
    let other = silent::UsbDevice { id: (0x1038, 0x12ad), product: Some("Arctis 7 Wireless".into()), audio: true, ..Default::default() };
    let known = Tool::Answered(vec![headset::Seen { usb: other.id, can_ask: true, locked_out: false, battery: None }]);
    assert_eq!(rows(std::slice::from_ref(&other), &[], &known)[0].why, "HeadsetControl knows this headset but got no answer. Is it switched on?");
    let pad = silent::UsbDevice { product: Some("Wireless Controller".into()), ..other };
    let not = Tool::NotInstalled { pacman: true };
    assert_eq!((rows(&[pad], &[], &not)[0].why.as_str(), rows(&usb, &[], &not).pop().unwrap()), (no_way, silent::Row { label: "Keychron 2.4G Receiver".into(), why: no_way.into(), copy: None }));
}

#[test]
fn the_rows_follow_what_the_tool_last_said() {
    let t = desk();
    let runner = |b: serde_json::Value| Arc::new(FakeRunner::new().reply(&[t.path().join("usr/bin/headsetcontrol").to_str().unwrap()], 0, &answer(vec![cloud(b)]), b""));
    let why = |d: &Devices, ask| d.unlisted(1000, ask).into_iter().find(|r| r.label.starts_with("HyperX")).map(|r| r.why);
    let off = Devices::new(t.path().into(), runner(json!({"status": "BATTERY_UNAVAILABLE", "level": -1})));
    assert!(why(&off, true).unwrap().contains("Install it") && off.unlisted(1000, true)[0].copy.is_none(), "no pacman here: no command");
    put(t.path(), "usr/bin/pacman", "");
    assert!(off.unlisted(1000, true)[0].copy.is_some());
    put(t.path(), "usr/bin/headsetcontrol", "");
    assert_eq!(why(&off, true), None);
    assert!(why(&off, false).unwrap().contains("switched off"));
    off.ask_headsets(1000);
    assert!(why(&off, true).unwrap().contains("Is it switched on?"));
    let on = Devices::new(t.path().into(), runner(json!({"status": "BATTERY_AVAILABLE", "level": 50})));
    on.ask_headsets(1000);
    assert_eq!((why(&on, true), on.merged(1000).len()), (None, 2));
}

/// This computer, for real: UPower on the system bus and `/sys` (reads only; no headset tool is started).
#[test]
#[ignore = "asks the real UPower and reads the real /sys; run by hand"]
fn the_real_computer() {
    let d = Devices::new("/".into(), Arc::new(crate::runner::RealRunner));
    d.ask_upower(0);
    println!("listed: {}", serde_json::to_string_pretty(&d.merged(0)).unwrap());
    println!("does not say: {}", serde_json::to_string_pretty(&d.unlisted(0, true)).unwrap());
}

#[test]
fn the_mouse_of_upowers_answer_and_of_the_kernel_are_one() {
    let t = desk();
    let f = device(list(FakeRunner::new(), &[MOUSE]), MOUSE, props(json!({"NativePath": "hidpp_battery_0", "Vendor": "Logitech", "Model": "Logitech MX Master 3S", "Type": 5, "Percentage": 88.0, "State": 2})));
    let d = Devices::new(t.path().into(), Arc::new(f));
    d.ask_upower(0);
    let m = d.merged(0);
    assert_eq!((labels(&m), m[0].kind, m[0].name.as_str()), (vec![("Logitech MX Master 3S", Some(67))], Kind::Mouse, "hidpp_battery_0"));
}
