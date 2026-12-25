//! Whole days through the real hub, with a clock, a desktop and drives that are made up: what is told, when, and what a
//! restart does to it. The state goes over the disk each time, as when Lunaris is closed and started again.
//! "Version 12" beside it is the rule engine started afresh at each restart, which is all that version did.

use super::*;
use crate::config::Config;
use crate::paths::Paths;
use crate::health::{fscount, DriveHealth, Verdict};
use crate::sample::{battery, disks::Drive, ownbattery::Own};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::SeqCst};

/// Noon (UTC) of a day.
const NOON: i64 = 1_796_385_600;
const H: i64 = 3600;
const GIB: u64 = 1 << 30;

fn hm(h: i64, m: i64) -> i64 {
    NOON - 12 * H + h * H + m * 60
}

/// The desktop: what appeared, and when.
#[derive(Default)]
struct Screen {
    now: AtomicI64,
    dead: AtomicBool,
    got: Mutex<Vec<(i64, String, String)>>,
    tries: AtomicI64,
    /// Something that happens while the next message is being shown.
    meanwhile: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Notifier for Screen {
    fn notify(&self, title: &str, body: &str, _: bool, _: bool) -> bool {
        self.tries.fetch_add(1, SeqCst);
        let meanwhile = self.meanwhile.lock().unwrap().take();
        if let Some(f) = meanwhile {
            f();
        }
        if self.dead.load(SeqCst) {
            return false;
        }
        self.got.lock().unwrap().push((self.now.load(SeqCst), title.into(), body.into()));
        true
    }
}

/// `coredumpctl` with a list that grows, and a player that plays.
#[derive(Default)]
struct Pc(Mutex<Vec<(i64, String)>>);
impl Runner for Pc {
    fn run(&self, args: &[String]) -> std::io::Result<crate::runner::Output> {
        let list = self.0.lock().unwrap().clone();
        let rows: Vec<serde_json::Value> = list.iter().map(|(t, p)| serde_json::json!({"time": t * 1_000_000, "pid": 7, "sig": 11, "exe": format!("/opt/{p}")})).collect();
        Ok(crate::runner::Output { status: 0, stdout: if args[0] == "coredumpctl" { serde_json::to_vec(&rows).unwrap() } else { vec![] }, stderr: vec![] })
    }
    fn stream(&self, _: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
        Err(std::io::Error::other("no"))
    }
}

struct World {
    d: tempfile::TempDir,
    /// The clock on the wall, the seconds since the PC started, and which start it is.
    t: i64,
    up: i64,
    boot: u32,
    hub: Arc<AlertHub>,
    screen: Arc<Screen>,
    pc: Arc<Pc>,
    drives: Vec<Drive>,
    temp: f32,
    memory: u64,
    battery: Option<u8>,
    /// The same readings through version 12's rules.
    old: Engine,
    old_got: Vec<(i64, Level, String)>,
}

fn start_hub(d: &tempfile::TempDir, boot: u32, screen: &Arc<Screen>, pc: &Arc<Pc>, state: State, cfg: Config) -> Arc<AlertHub> {
    let shared = Arc::new(Shared::new(Paths::under(d.path()), cfg, state, None));
    let mut h = AlertHub::new(shared, screen.clone(), pc.clone(), PathBuf::from("/b"));
    h.apart = |f| f();
    (h.local_off, h.root, h.boot) = (|_| 0, d.path().into(), format!("boot{boot}"));
    Arc::new(h)
}

impl World {
    fn new(t: i64) -> World {
        World::with(t, State { installed_at: 1, crashes_taken_over: true, ..State::default() }, Config::default())
    }

    fn with(t: i64, state: State, cfg: Config) -> World {
        let d = tempfile::tempdir().unwrap();
        let (screen, pc) = (Arc::new(Screen::default()), Arc::new(Pc::default()));
        let hub = start_hub(&d, 1, &screen, &pc, state, cfg);
        World { d, t, up: 600, boot: 1, hub, screen, pc, drives: vec![], temp: 45.0, memory: 30, battery: None, old: Engine::new(), old_got: vec![] }
    }

    /// Closes Lunaris and starts it again `after` seconds later.
    fn restart(&mut self, after: i64) {
        let cfg = self.hub.shared.config.read().unwrap().clone();
        (self.t, self.up) = (self.t + after, self.up + after);
        self.hub = start_hub(&self.d, self.boot, &self.screen, &self.pc, crate::config::load_state(&Paths::under(self.d.path())), cfg);
        self.old = Engine::new();
    }

    /// The PC is off for that long.
    fn power_off(&mut self, secs: i64) {
        self.boot += 1;
        self.restart(secs);
        self.up = 30;
    }

    fn sample(&self) -> Sample {
        use crate::sample::{CpuView, MemView, Rates, Rates2};
        let own = |level| battery::Battery { kind: battery::Kind::Computer, percent: Some(level), status: "Discharging".into(), own: Some(Own { level_all: Some(level), ..Default::default() }), ..Default::default() };
        Sample {
            t_ms: self.t * 1000,
            cpu: CpuView { load_pct: 0.0, per_thread: vec![], temp_c: Some(self.temp), freq_mhz: None, watts: None, model: String::new() },
            gpus: vec![],
            mem: MemView { total_kb: 100, used_kb: self.memory, swap_total_kb: 0, swap_used_kb: 0, stick_temps_c: vec![], pressure: None, pressure_level: crate::sample::pressure::Level::None, swap_kind: crate::sample::swap::SwapKind::None },
            drives: self.drives.clone(),
            unmounted: vec![],
            io: Rates { read_bps: 0, write_bps: 0 },
            net: Rates2 { rx_bps: 0, tx_bps: 0 },
            batteries: self.battery.map(own).into_iter().collect(),
            locked: vec![],
            fans: vec![],
            volts: vec![],
            uptime_secs: self.up as u64,
        }
    }

    /// Lets time pass: a reading every five seconds, a look at everything else every minute.
    fn run(&mut self, secs: i64) {
        for i in 0..secs / 5 {
            (self.t, self.up) = (self.t + 5, self.up + 5);
            self.screen.now.store(self.t, SeqCst);
            let s = self.sample();
            self.hub.on_sample(&s);
            let cfg = self.hub.shared.config.read().unwrap().alerts.clone();
            let mut m = metrics(&s);
            self.hub.shared.heat.fill(&mut m, &s);
            self.old_got.extend(self.old.step(self.t * 1000, &m, &cfg).into_iter().map(|e| (self.t, e.level, e.title)));
            if i % 12 == 11 {
                self.hub.check_crashes(self.t);
            }
        }
    }

    fn run_to(&mut self, t: i64) {
        self.run(t - self.t);
    }

    /// What has appeared since this was last asked: "seconds after `from`" and the title.
    fn got(&self) -> Vec<(i64, String)> {
        std::mem::take(&mut *self.screen.got.lock().unwrap()).into_iter().map(|g| (g.0, g.1)).collect()
    }

    fn titles(&self) -> Vec<String> {
        self.got().into_iter().map(|g| g.1).collect()
    }

    fn state_file(&self) -> String {
        std::fs::read_to_string(Paths::under(self.d.path()).state_dir.join("state.json")).unwrap()
    }

    /// Whether the Overview, the tray and Problems all say it, whatever the messages do.
    fn is_seen(&self, kind: Kind, level: Level) -> bool {
        let (_, alarm, looks) = crate::advice::hub_parts(&self.hub.shared, Some(&self.hub));
        self.hub.active().iter().any(|a| a.kind == kind && a.level == level) && looks.iter().any(|l| l.id.starts_with(&format!("alert:{kind:?}:"))) && alarm == (level == Level::Alarm)
    }

    /// A file system with an id of its own on this device.
    fn has_id(&self, device: &str, id: &str) {
        let dir = self.d.path().join("dev/disk/by-uuid");
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join(id));
        std::os::unix::fs::symlink(format!("../../{device}"), dir.join(id)).unwrap();
    }
}

fn disk(mount: &str, device: &str, pct: u64) -> Drive {
    Drive { mount: mount.into(), device: format!("/dev/{device}"), fs: "ext4".into(), total_bytes: 100 * GIB, used_bytes: pct * GIB, avail_bytes: (100 - pct) * GIB, model: Some("Example Portable".into()), temp_c: None, disk: Some(device.trim_end_matches(char::is_numeric).into()), disks: vec![] }
}

fn health(id: &str, verdict: Verdict) -> DriveHealth {
    DriveHealth { id: id.into(), model: "Samsung SSD 970 PRO".into(), verdict, reason: "80 % of its rated life used".into(), ..Default::default() }
}

/// A healthy drive whose file system has counted this many errors.
fn counted(w: &World, total: u64) -> Vec<DriveHealth> {
    let mut v = vec![DriveHealth { reason: "no warnings, no errors".into(), files: vec![fscount::FsCount { parts: vec![("0123456789".into(), total)], checks: total, members: 1, ..Default::default() }], ..health("a", Verdict::Healthy) }];
    fscount::settle(&mut v, &w.hub.fs_counts());
    v
}

#[test]
fn a_full_drive_over_three_days_with_five_restarts_is_told_once_a_day() {
    let mut w = World::new(NOON);
    w.has_id("sda1", "11-22");
    w.drives = vec![disk("/", "sda1", 91)];
    for hours in [5, 20, 30, 50, 71] {
        w.run_to(NOON + hours * H);
        assert!(w.is_seen(Kind::DiskFull, Level::Notice));
        w.restart(20);
        w.run(60);
        assert!(w.is_seen(Kind::DiskFull, Level::Notice), "it is still on the Overview after {hours} hours");
    }
    w.run_to(NOON + 72 * H - 60);
    let got = w.got();
    assert_eq!(got.iter().map(|g| g.0 - NOON).collect::<Vec<_>>(), [5, 24 * H + 5, 48 * H + 5], "{got:?}");
    assert_eq!(w.old_got.len(), 6, "version 12 said it after each start");
}

#[test]
fn a_drive_with_a_loose_cable_that_drops_out_ten_times_is_told_once_whatever_it_is_called_then() {
    let mut w = World::new(NOON);
    for i in 0..10 {
        let device = ["sdb1", "sdc1"][i % 2];
        w.has_id(device, "AB-CD");
        // The old folder is still in the way now and then.
        w.drives = vec![disk(["/run/media/maren/Games", "/run/media/maren/Games1"][i / 3 % 2], device, 92)];
        w.run(600);
        assert!(w.is_seen(Kind::DiskFull, Level::Notice));
        w.drives.clear();
        w.run(300);
        if i == 6 {
            w.restart(30);
        }
    }
    assert_eq!(w.titles(), ["Drive 'Games' is 92% full"]);
    assert_eq!(w.old_got.len(), 10);
    // Another stick in the same folder is another thing, and is told at once.
    w.has_id("sdb1", "EE-FF");
    w.drives = vec![disk("/run/media/maren/Games", "sdb1", 93)];
    w.run(5);
    assert_eq!(w.titles(), ["Drive 'Games' is 93% full"]);
    // The first one again, and now almost no room is left: that is worse, and told with the first reading.
    w.has_id("sdc1", "AB-CD");
    w.drives = vec![disk("/run/media/maren/Games", "sdc1", 99)];
    w.run(5);
    assert_eq!(w.titles(), ["Drive 'Games' is 99% full"]);
}

#[test]
fn a_drive_that_fills_up_on_the_day_it_was_first_told_is_told_again_at_once() {
    let mut w = World::new(NOON);
    w.drives = vec![disk("/", "sda1", 90)];
    w.run(H);
    w.restart(60);
    w.run(H);
    assert_eq!(w.titles(), ["Main drive is 90% full"]);
    w.drives[0].used_bytes = 98 * GIB;
    w.drives[0].avail_bytes = 2 * GIB;
    w.run(5);
    let alarm = w.t;
    assert_eq!(w.got(), [(alarm, "Main drive is 98% full".to_string())], "five seconds later");
    assert!(w.is_seen(Kind::DiskFull, Level::Alarm));
    // Back to "worth a look", with a restart too: no news. It is still shown everywhere.
    w.drives = vec![disk("/", "sda1", 91)];
    w.run(H);
    w.restart(60);
    w.run(H);
    // Emptied and "worth a look" again the same day: no news either.
    for pct in [50, 92, 50, 91] {
        w.drives = vec![disk("/", "sda1", pct)];
        w.run(H);
    }
    assert_eq!(w.titles(), Vec::<String>::new());
    assert!(w.is_seen(Kind::DiskFull, Level::Notice));
    // Still so a day later.
    w.run_to(alarm + 24 * H + 5);
    assert_eq!(w.titles(), ["Main drive is 91% full"]);
}

#[test]
fn memory_that_fills_up_all_day_is_told_once_and_worse_at_once() {
    let mut w = World::new(NOON);
    for i in 0..8 {
        w.memory = 92;
        w.run(H / 2);
        assert!(w.hub.active().iter().any(|a| a.kind == Kind::MemoryFull));
        w.memory = 40;
        w.run(H);
        if i == 3 {
            w.restart(5);
        }
    }
    assert_eq!(w.titles(), ["Memory is nearly full \u{2014} 92%"]);
    w.memory = 99;
    w.run(65);
    assert_eq!(w.titles(), ["Memory is nearly full \u{2014} 99%"], "after its minute, as ever");
}

/// Every message of version 12 that is not in version 13's list must have been told there in the last hours, at that level
/// or a worse one; and none may come later than it would have without the restart.
#[test]
fn a_heat_evening_with_a_restart_in_the_middle_repeats_nothing_and_holds_nothing_back() {
    // 19:00: a game heats the processor, a short break, on; Lunaris is started again at 21:00; at 22:00 the fan fails.
    let evening = |restart: bool| {
        let mut w = World::new(hm(19, 0));
        for (until, temp) in [(hm(19, 10), 50.0), (hm(20, 30), 89.0), (hm(20, 35), 60.0), (hm(21, 0), 89.0)] {
            w.temp = temp;
            w.run_to(until);
        }
        if restart {
            w.restart(10);
        }
        for (until, temp) in [(hm(22, 0), 89.0), (hm(22, 30), 97.0), (hm(23, 0), 60.0)] {
            w.temp = temp;
            w.run_to(until);
        }
        let got: Vec<_> = w.got().into_iter().map(|g| ((g.0 - hm(19, 0)) / 60, g.1)).collect();
        (got, w.old_got.iter().map(|g| ((g.0 - hm(19, 0)) / 60, g.2.clone())).collect::<Vec<_>>())
    };
    let hot = |min: i64, c: i64| (min, format!("Processor is running hot \u{2014} {c} \u{b0}C"));
    let (new, old) = evening(true);
    assert_eq!(new, [hot(10, 89), hot(180, 97)]);
    assert_eq!(old, [hot(10, 89), hot(120, 89), hot(180, 97)]);
    assert_eq!(new, evening(false).0, "as if there had been no restart");
}

/// Made-up evenings, many of them: heat that comes and goes, with restarts and pauses of any length.
#[test]
fn heat_after_a_restart_is_never_told_later_than_without_one_nor_later_than_in_version_12() {
    let mut seed = 7u64;
    let mut pick = |n: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    let (mut told, mut saved) = (0, 0);
    for round in 0..60 {
        // What the processor does, in steps of one to forty minutes.
        let plan: Vec<(i64, f32)> = (0..14).map(|_| (60 * (1 + pick(40) as i64), [50.0, 70.0, 84.0, 88.0, 91.0, 97.0][pick(6) as usize])).collect();
        let stops: Vec<(usize, i64)> = (0..2).map(|_| (1 + pick(13) as usize, [5, 60, 400, 700, 3000, 9000][pick(6) as usize])).collect();
        let (mut w, mut on) = (World::new(NOON), World::new(NOON));
        let mut closed: Vec<(i64, i64)> = vec![];
        for (i, (secs, temp)) in plan.into_iter().enumerate() {
            for (_, away) in stops.iter().filter(|s| s.0 == i) {
                closed.push((w.t, w.t + away));
                w.restart(*away);
                // The other one is not closed: the part does as before meanwhile.
                on.run(away / 5 * 5);
                on.t = w.t;
            }
            (w.temp, on.temp) = (temp, temp);
            w.run(secs);
            on.run(secs);
        }
        let new: Vec<(i64, bool)> = w.got().into_iter().map(|g| (g.0, g.1.contains("97"))).collect();
        let level = |l: &Level| *l == Level::Alarm;
        for (t, l, title) in &w.old_got {
            let before = new.iter().any(|n| n.0 <= *t && t - n.0 < 4 * H && (n.1 || !level(l)));
            assert!(before, "round {round}: version 12 said {title} after {} s, version 13 did not: {new:?} {stops:?}", t - NOON);
        }
        // Next to one that was never closed. What that one said while the other was closed may be over by now.
        for (t, title) in on.got() {
            let before = new.iter().any(|n| n.0 <= t + 35 && t - n.0 < 4 * H && (n.1 || !title.contains("97")));
            let away = closed.iter().any(|c| (c.0..=c.1 + 35).contains(&t));
            assert!(before || away, "round {round}: without a restart {title} came after {} s: {new:?} {stops:?}", t - NOON);
        }
        (told, saved) = (told + new.len(), saved + w.old_got.len() - new.len());
    }
    assert!(told > 60 && saved > 20, "{told} told, {saved} repetitions less");
}

#[test]
fn a_drive_that_gets_hot_again_under_another_name_after_a_restart_is_the_same_one() {
    let mut w = World::new(NOON);
    let hot = |w: &mut World, disk_name: &str, c: f32| {
        let dir = w.d.path().join("sys/block").join(disk_name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("wwid"), "eui.0123456789\n").unwrap();
        w.drives = vec![Drive { temp_c: Some(c), ..disk("/data", &format!("{disk_name}1"), 10) }];
    };
    hot(&mut w, "sda", 73.0);
    w.run(H);
    assert_eq!(w.titles().len(), 1);
    w.restart(20);
    hot(&mut w, "sdb", 73.0);
    w.run(H);
    assert_eq!(w.titles(), Vec::<String>::new());
    hot(&mut w, "sdb", 85.0);
    w.run(120);
    assert_eq!(w.titles().len(), 1, "not good is told all the same");
}

#[test]
fn a_verdict_that_comes_and_goes_is_told_once_a_day_and_worse_at_once() {
    use Verdict::{Healthy, Replace, Watch};
    let mut w = World::new(NOON);
    let look = |w: &mut World, v: Verdict| {
        w.hub.check_drive_health(&[health("a", v)], w.t);
        w.run(H);
    };
    look(&mut w, Healthy);
    for _ in 0..4 {
        look(&mut w, Watch);
        look(&mut w, Healthy);
    }
    look(&mut w, Watch);
    w.restart(60);
    look(&mut w, Watch);
    assert_eq!(w.titles().len(), 1, "ten hours, one message");
    let before = w.t;
    look(&mut w, Replace);
    let got = w.got();
    assert_eq!((got.len(), got[0].0 - before), (1, -before + got[0].0));
    assert!(got[0].0 - before <= 60, "with the reading that says it: {got:?}");
    // Better, and bad again the same day: held back, and told when the day is over because it is still so.
    look(&mut w, Healthy);
    look(&mut w, Replace);
    assert_eq!(w.titles(), Vec::<String>::new());
    w.restart(60);
    look(&mut w, Replace);
    w.run_to(before + 24 * H + 120);
    assert_eq!(w.titles().len(), 1);
    assert!(w.hub.shared.state.lock().unwrap().drive_untold.is_empty());
}

/// Everything that can go wrong, in an evening on which the desktop takes no message for two hours.
#[test]
fn nothing_is_lost_and_nothing_comes_as_a_burst_when_the_desktop_was_dead_for_two_hours() {
    let mut w = World::new(hm(18, 59));
    w.hub.check_drive_health(&counted(&w, 10), w.t);
    w.hub.check_drive_health(&[health("b", Verdict::Healthy)], w.t);
    w.run(60);
    w.screen.dead.store(true, SeqCst);
    w.drives = vec![disk("/", "sda1", 91)];
    w.temp = 97.0;
    w.run_to(hm(19, 10));
    w.pc.0.lock().unwrap().push((hm(19, 10), "editor".into()));
    for (m, total) in [(15, 12), (30, 13), (45, 25)] {
        w.run_to(hm(19, m));
        let v = counted(&w, total);
        w.hub.check_drive_health(&v, w.t);
    }
    w.hub.check_drive_health(&[health("b", Verdict::Watch)], w.t);
    w.hub.after_update_notice("After the update: 1 service is failing", "It was not failing before.", w.t);
    w.battery = Some(12);
    // Closed in the middle: what waits is on the disk, or found again.
    w.run_to(hm(20, 0));
    w.restart(30);
    w.hub.check_drive_health(&[health("b", Verdict::Watch)], w.t);
    w.run_to(hm(21, 0) + 30);
    let tries = w.screen.tries.load(SeqCst);
    // After 1, 2, 4 ... minutes, and anew after the restart; the counter also when it rose.
    assert!(tries < 7 * 14, "{tries} tries in two hours for seven messages");
    assert!(w.is_seen(Kind::CpuHot, Level::Alarm), "it was on the Overview all the time");
    w.screen.dead.store(false, SeqCst);
    let back = w.t;
    w.run(2 * H);
    let got = std::mem::take(&mut *w.screen.got.lock().unwrap());
    let mut titles: Vec<&str> = got.iter().map(|g| g.1.as_str()).collect();
    titles.sort();
    assert_eq!(titles, ["A program crashed: editor", "After the update: 1 service is failing", "Main drive is 91% full", "Processor is running hot \u{2014} 97 \u{b0}C", "Samsung SSD 970 PRO: its file system counted 15 more errors", "Samsung SSD 970 PRO: keep an eye on it \u{2014} 80 % of its rated life used", "The laptop battery is at 12%"], "each once");
    assert!(got.windows(2).all(|g| g[1].0 - g[0].0 >= 50), "one a minute: {:?}", got.iter().map(|g| g.0 - back).collect::<Vec<_>>());
    assert!(got.last().unwrap().0 - back <= H, "all within an hour");
    let body = |title: &str| got.iter().find(|g| g.1.contains(title)).unwrap().2.clone();
    assert!(body("crashed").ends_with(" This was at 19:10."), "{}", body("crashed"));
    assert!(body("After the update").ends_with(" This was at 19:45."));
    assert!(body("15 more").ends_with(" This was at 19:45."), "{}", body("15 more"));
    // The others speak of what is so now, with the numbers of now.
    assert!(!body("91%").contains("This was"));
    // The battery has a rule of its own: more than an hour after its warning a start gives it again.
    w.battery = None;
    w.restart(60);
    w.run(H);
    assert_eq!(w.titles(), Vec::<String>::new(), "and nothing a second time");
}

#[test]
fn what_failed_waits_for_a_game_and_for_the_quiet_hours_unless_it_may_come_then_too() {
    let cfg = Config { quiet: crate::quiet::Quiet { enabled: true, ..Default::default() }, ..Config::default() };
    let mut w = World::with(hm(21, 0), State { installed_at: 1, crashes_taken_over: true, ..State::default() }, cfg);
    w.screen.dead.store(true, SeqCst);
    w.drives = vec![disk("/", "sda1", 91), disk("/data", "sdb1", 99)];
    w.pc.0.lock().unwrap().push((w.t, "editor".into()));
    w.run(600);
    w.hub.set_game_open_at(true, w.t);
    w.screen.dead.store(false, SeqCst);
    w.run(H + 1200);
    assert_eq!(w.titles(), ["Drive 'data' is 99% full"], "only what is told over a game the first time too");
    // The game ends in the quiet hours (from 23:00): the others are in the summary in the morning.
    w.run_to(hm(23, 5));
    w.hub.set_game_open_at(false, w.t);
    w.run_to(hm(24 + 7, 59));
    assert_eq!(w.titles(), Vec::<String>::new());
    w.run_to(hm(24 + 8, 5));
    let got = std::mem::take(&mut *w.screen.got.lock().unwrap());
    assert_eq!(got.iter().map(|g| g.1.as_str()).collect::<Vec<_>>(), ["While it was quiet: 2 messages"]);
    assert!(got[0].2.contains("Main drive is 91% full") && got[0].2.contains("A program crashed: editor"));
}

#[test]
fn a_message_that_did_not_appear_is_told_after_a_restart_although_it_was_tried() {
    let mut w = World::new(NOON);
    w.drives = vec![disk("/", "sda1", 99)];
    w.temp = 97.0;
    w.screen.dead.store(true, SeqCst);
    w.run(H);
    w.restart(10);
    w.screen.dead.store(false, SeqCst);
    w.run(60);
    let mut got = w.titles();
    got.sort();
    assert_eq!(got, ["Main drive is 99% full", "Processor is running hot \u{2014} 97 \u{b0}C"], "within a minute after the start");
    // It gets worse while the milder message could not appear.
    let mut w = World::new(NOON);
    w.screen.dead.store(true, SeqCst);
    w.drives = vec![disk("/", "sda1", 91)];
    w.run(H);
    w.screen.dead.store(false, SeqCst);
    w.drives = vec![disk("/", "sda1", 98)];
    w.run(5);
    assert_eq!(w.titles(), ["Main drive is 98% full"], "with the first reading");
    w.drives = vec![disk("/", "sda1", 91)];
    w.run(2 * H);
    assert_eq!(w.titles(), Vec::<String>::new());
}

/// A desktop that takes a message and never answers.
#[test]
fn a_desktop_that_hangs_gets_a_message_once_and_nothing_counts_as_told() {
    let mut w = World::new(NOON);
    Arc::get_mut(&mut w.hub).unwrap().apart = |f| std::mem::forget(f);
    for i in 0..60 {
        w.drives = if i % 2 == 0 { vec![disk("/mnt/a", "sda1", 91)] } else { vec![] };
        w.run(10);
    }
    let lines = crate::history::marks_since(&w.hub.shared.paths, 0).len();
    assert_eq!(lines, 1, "a loose cable does not make a heap of them");
    // An hour later it is tried again, and after a restart at once.
    w.drives = vec![disk("/mnt/a", "sda1", 91)];
    w.run(H);
    assert_eq!(crate::history::marks_since(&w.hub.shared.paths, 0).len(), 2);
    w.restart(10);
    w.run(10);
    assert_eq!(w.titles(), ["Drive 'a' is 91% full"]);
    // Heat whose message was never answered: it is not saved as told.
    let mut w = World::new(NOON);
    Arc::get_mut(&mut w.hub).unwrap().apart = |f| std::mem::forget(f);
    w.temp = 97.0;
    w.run(600);
    w.restart(10);
    w.run(60);
    assert_eq!(w.titles(), ["Processor is running hot \u{2014} 97 \u{b0}C"]);
}

#[test]
fn a_clock_that_was_set_back_silences_nothing_for_longer_than_a_real_day() {
    // Set back by ten hours: while Lunaris runs, while it is closed, and while the PC is off.
    for how in 0..3 {
        let mut w = World::new(NOON);
        w.drives = vec![disk("/", "sda1", 91)];
        w.run(H);
        assert_eq!(w.titles().len(), 1);
        match how {
            0 => {}
            1 => w.restart(60),
            _ => w.power_off(600),
        }
        w.t -= 10 * H;
        w.run(5);
        // Started again in between, so that it would be told as soon as the day is over.
        w.restart(5);
        let mut hours = 1;
        while w.screen.got.lock().unwrap().is_empty() && hours < 60 {
            w.run(H);
            hours += 1;
        }
        assert!(hours <= 24, "way {how}: after {hours} hours");
        assert!(how == 2 || hours == 24, "way {how}: it is known by how much, so it is not told sooner either: {hours}");
    }
    // A PC whose clock stands still while it is off, and is put right from the network a minute after each start.
    let mut w = World::new(NOON);
    w.drives = vec![disk("/", "sda1", 91)];
    for _ in 0..4 {
        w.run(4 * H);
        w.power_off(5);
        w.run(60);
        w.t += 20 * H;
    }
    assert!(w.titles().len() >= 3, "four days");
}

#[test]
fn heat_is_told_in_time_after_the_clock_was_set_back() {
    let mut w = World::new(NOON);
    w.temp = 97.0;
    w.run(H);
    assert_eq!(w.titles().len(), 1);
    w.temp = 50.0;
    w.run(H);
    w.t -= 5 * H;
    w.run(60);
    w.temp = 97.0;
    w.run(60);
    assert_eq!(w.titles().len(), 1, "an hour of cool lies between");
}

#[test]
fn a_message_held_for_the_morning_is_counted_once_however_often_lunaris_is_started() {
    let cfg = Config { quiet: crate::quiet::Quiet { enabled: true, ..Default::default() }, ..Config::default() };
    let mut w = World::with(hm(23, 30), State { installed_at: 1, crashes_taken_over: true, ..State::default() }, cfg);
    w.drives = vec![disk("/", "sda1", 91)];
    for _ in 0..4 {
        w.run(H);
        assert!(w.is_seen(Kind::DiskFull, Level::Notice), "held, and on the Overview");
        w.restart(20);
    }
    w.run_to(hm(24 + 9, 0));
    assert_eq!(w.titles(), ["While it was quiet: 1 message"]);
    // The summary told it: a day from then.
    w.restart(20);
    w.run_to(hm(48 + 7, 0));
    assert_eq!(w.titles(), Vec::<String>::new());
    w.run_to(hm(48 + 8, 2));
    assert_eq!(w.titles(), ["Main drive is 91% full"]);
    // Worse in the night does not wait.
    w.run_to(hm(48 + 23, 30));
    w.drives = vec![disk("/", "sda1", 99)];
    w.run(5);
    assert_eq!(w.titles(), ["Main drive is 99% full"]);
}

#[test]
fn a_message_that_waits_while_the_summary_is_being_sent_is_named_in_the_next_one() {
    for took in [true, false] {
        let cfg = Config { quiet: crate::quiet::Quiet { enabled: true, ..Default::default() }, ..Config::default() };
        let mut w = World::with(hm(7, 58), State { installed_at: 1, crashes_taken_over: true, ..State::default() }, cfg);
        w.drives = vec![disk("/", "sda1", 91)];
        w.run(60);
        // A reading of the last quiet second is looked at while the summary goes out.
        w.t = hm(7, 59) + 59;
        w.drives.push(disk("/data", "sdb1", 92));
        let (hub, late, screen) = (w.hub.clone(), w.sample(), w.screen.clone());
        *w.screen.meanwhile.lock().unwrap() = Some(Box::new(move || {
            hub.on_sample(&late);
            screen.dead.store(!took, SeqCst);
        }));
        w.hub.check_crashes(hm(8, 0));
        w.screen.dead.store(false, SeqCst);
        w.run_to(hm(8, 10));
        let got: Vec<(String, String)> = std::mem::take(&mut *w.screen.got.lock().unwrap()).into_iter().map(|g| (g.1, g.2)).collect();
        let summary = |n: &str, names: &str| (format!("While it was quiet: {n}"), format!("{names}\n{} in History, under Messages.", if n == "1 message" { "It is also" } else { "All are" }));
        if took {
            assert_eq!(got, [summary("1 message", "Main drive is 91% full"), summary("1 message", "Drive 'data' is 92% full")]);
        } else {
            assert_eq!(got, [summary("2 messages", "Main drive is 91% full\nDrive 'data' is 92% full")]);
        }
    }
}

#[test]
fn a_program_that_keeps_crashing_is_not_told_anew_at_each_start_and_another_one_is() {
    let mut w = World::new(NOON);
    let crash = |w: &World, p: &str| w.pc.0.lock().unwrap().push((w.t, p.into()));
    crash(&w, "helper");
    w.run(60);
    assert_eq!(w.titles(), ["A program crashed: helper"]);
    for _ in 0..4 {
        crash(&w, "helper");
        w.run(60);
        w.restart(10);
        w.run(60);
    }
    assert_eq!(w.titles(), Vec::<String>::new());
    crash(&w, "editor");
    w.run(60);
    assert_eq!(w.titles(), ["A program crashed: editor"], "within a minute");
    w.run(H / 2);
    assert_eq!(w.titles(), ["helper crashed 4 more times"], "half an hour after the first");
}

#[test]
fn the_notice_after_an_update_waits_on_the_disk_and_is_dropped_with_its_card() {
    let mut w = World::new(NOON);
    w.hub.set_game_open_at(true, w.t);
    assert!(!w.hub.after_update_notice("After the update: 1 service is failing", "Body.", w.t));
    w.restart(60);
    w.run(H);
    assert_eq!(w.titles(), ["After the update: 1 service is failing"]);
    w.restart(60);
    w.run(H);
    assert_eq!(w.titles(), Vec::<String>::new());
    w.screen.dead.store(true, SeqCst);
    w.hub.after_update_notice("After the update: 2 services are failing", "Body.", w.t);
    w.power_off(4 * 24 * H);
    w.screen.dead.store(false, SeqCst);
    w.run(H);
    assert_eq!(w.titles(), Vec::<String>::new());
    assert_eq!(w.hub.shared.state.lock().unwrap().notices_untold, []);
}

#[test]
fn the_first_start_after_version_12_is_no_burst_and_silences_nothing() {
    // As version 12 leaves it: news of a drive that waited, a summary that waited, and nothing about the rest.
    let old = r#"{"installed_at": 1, "crashes_taken_over": true, "install_salt": "abc", "quiet_held": {"count": 2, "named": 2, "titles": ["A program crashed: editor", "Main drive is 91% full"]},
        "drive_untold": [{"id": "", "rank": 0, "subject": "Example", "title": "Example: its file system counted 2 more errors", "body": "The Drives page says more.", "alarm": false, "after_game": false, "why": "Yes", "logged": true, "heard": false},
                         {"id": "", "rank": 0, "subject": "Example", "title": "Example: its file system counted 5 more errors", "body": "The Drives page says more.", "alarm": false, "after_game": false, "why": "Yes", "logged": true, "heard": false}]}"#;
    let mut w = World::with(NOON, serde_json::from_str(old).unwrap(), Config::default());
    w.drives = vec![disk("/", "sda1", 92)];
    w.temp = 97.0;
    w.run(120);
    let mut got = w.titles();
    got.sort();
    assert_eq!(got, ["Example: its file system counted 7 more errors", "Main drive is 92% full", "Processor is running hot \u{2014} 97 \u{b0}C", "While it was quiet: 2 messages"]);
    // Back to version 12: what it knows has the form it knows. It reads what is new as nothing.
    let v: serde_json::Value = serde_json::from_str(&w.state_file()).unwrap();
    assert_eq!((&v["quiet_held"], &v["drive_untold"]), (&serde_json::json!({"count": 0, "named": 0, "titles": []}), &serde_json::json!([])));
    assert_eq!((v["installed_at"].as_i64(), v["install_salt"].as_str()), (Some(1), Some("abc")));
}

#[test]
fn the_state_file_names_no_folder_drive_or_program_among_what_was_told() {
    let mut w = World::new(NOON);
    w.has_id("sdb1", "11-22-33");
    w.drives = vec![Drive { temp_c: Some(75.0), ..disk("/run/media/maren/Holiday", "sdb1", 99) }];
    std::fs::create_dir_all(w.d.path().join("sys/block/sdb")).unwrap();
    std::fs::write(w.d.path().join("sys/block/sdb/wwid"), "naa.5000c500a1b2c3d4").unwrap();
    (w.temp, w.memory) = (97.0, 99);
    w.pc.0.lock().unwrap().push((w.t, "secret-program".into()));
    w.hub.check_drive_health(&[health("drive-a", Verdict::Watch)], w.t);
    w.run(600);
    assert_eq!(w.titles().len(), 6);
    let text = w.state_file();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!((v["told_lately"].as_object().unwrap().len(), v["heat_told"].as_object().unwrap().len(), v["crashes_lately"].as_object().unwrap().len()), (3, 2, 1), "{text}");
    for word in ["Holiday", "maren", "Example Portable", "11-22-33", "5000c500", "secret-program", "sdb", "Processor"] {
        assert!(!text.contains(word), "{word}: {text}");
    }
    // Two days on nothing of it is left but what is still so.
    w.drives.clear();
    (w.temp, w.memory) = (40.0, 20);
    w.run(48 * H);
    w.memory = 99;
    w.run(65);
    let v: serde_json::Value = serde_json::from_str(&w.state_file()).unwrap();
    assert_eq!(v["told_lately"].as_object().unwrap().len(), 1);
}

/// "Not good" for the second time on one day. Each goes as it is, with Lunaris started again in the middle, and with the
/// restart while it was all right. Gives what was told, as minutes after the start.
fn not_good_twice(plan: &[(i64, u64)], restart_before: Option<usize>, memory: bool) -> Vec<i64> {
    let mut w = World::new(hm(18, 0));
    w.has_id("sda1", "11-22");
    for (i, (minutes, pct)) in plan.iter().enumerate() {
        if restart_before == Some(i) {
            w.restart(20);
        }
        if memory {
            w.memory = *pct;
        } else {
            w.drives = vec![disk("/", "sda1", *pct)];
        }
        w.run(minutes * 60);
        if *pct >= 98 {
            assert!(w.is_seen(if memory { Kind::MemoryFull } else { Kind::DiskFull }, Level::Alarm), "told or not, it is shown");
        }
    }
    w.got().into_iter().map(|g| (g.0 - hm(18, 0)) / 60).collect()
}

#[test]
fn memory_that_runs_full_a_second_time_in_the_evening_is_told_a_second_time() {
    // Full for ten minutes, an hour of normal use, full again.
    let plan = [(10, 98), (30, 40), (30, 40), (10, 98)];
    assert_eq!(not_good_twice(&plan, None, true), [1, 71]);
    for i in 1..4 {
        assert_eq!(not_good_twice(&plan, Some(i), true), [1, 71], "with a restart before step {i}");
    }
    // A climb on the way there changes nothing, nor does the pause between the level and its margin.
    assert_eq!(not_good_twice(&[(10, 98), (6, 40), (3, 89), (6, 40), (40, 92), (10, 98)], None, true), [1, 66]);
    // All right for a few minutes only: the same event. Twice six minutes, with a high reading between, are not ten.
    assert_eq!(not_good_twice(&[(10, 98), (6, 40), (60, 92), (6, 40), (60, 98)], None, true), [1]);
    // All right again, and full too soon after the last message: as soon as three quarters of an hour are over.
    assert_eq!(not_good_twice(&[(5, 98), (15, 40), (60, 98)], None, true), [1, 46]);
}

#[test]
fn what_wavers_around_not_good_all_evening_is_told_once() {
    let plan: Vec<(i64, u64)> = (0..30).map(|i| (12, [98, 95][i % 2])).collect();
    for memory in [true, false] {
        for restart in [None, Some(1), Some(14), Some(15)] {
            assert_eq!(not_good_twice(&plan, restart, memory).len(), 1, "memory {memory}, restart before {restart:?}");
        }
    }
}

#[test]
fn a_drive_that_was_cleaned_and_fills_up_again_the_same_day_is_told_a_second_time() {
    let plan = [(30, 98), (30, 80), (90, 80), (10, 98)];
    for restart in [None, Some(1), Some(2), Some(3)] {
        assert_eq!(not_good_twice(&plan, restart, false), [0, 150], "restart before {restart:?}");
    }
    // Only "worth a look" the second time: that stays at once a day.
    assert_eq!(not_good_twice(&[(30, 98), (90, 80), (60, 92)], None, false), [0]);
    // Nine minutes before a restart and two after it are ten; four and four are not, however long it was closed.
    assert_eq!(not_good_twice(&[(50, 98), (9, 80), (2, 80), (10, 98)], Some(2), false).len(), 2);
    assert_eq!(not_good_twice(&[(50, 98), (4, 80), (4, 80), (10, 98)], Some(2), false).len(), 1);
}

#[test]
fn a_loose_drive_that_is_almost_full_is_told_once_and_being_away_is_never_all_right() {
    for restart in [None, Some(5)] {
        let mut w = World::new(NOON);
        for i in 0..10 {
            let device = ["sdb1", "sdc1"][i % 2];
            w.has_id(device, "AB-CD");
            w.drives = vec![disk("/run/media/maren/Games", device, 98)];
            w.run(600);
            assert!(w.is_seen(Kind::DiskFull, Level::Alarm));
            w.drives.clear();
            w.run(1200);
            if restart == Some(i) {
                w.restart(3 * H);
            }
        }
        assert_eq!(w.titles(), ["Drive 'Games' is 98% full"], "restart {restart:?}");
    }
    // Off, or closed, over the night: neither is a reading.
    let mut w = World::new(NOON);
    w.has_id("sda1", "11-22");
    w.drives = vec![disk("/", "sda1", 98)];
    w.run(H);
    w.restart(5 * H);
    w.run(H);
    w.power_off(5 * H);
    w.run(H);
    assert_eq!(w.titles().len(), 1);
    // A cable that gives a short sign of life now and then, half empty: the time without the drive does not count.
    for _ in 0..40 {
        w.drives = vec![disk("/", "sda1", 50)];
        w.run(5);
        w.drives.clear();
        w.run(25);
    }
    w.drives = vec![disk("/", "sda1", 98)];
    w.run(600);
    assert_eq!(w.titles(), Vec::<String>::new());
}

#[test]
fn memory_is_all_right_after_a_restart_of_the_pc_and_not_after_one_of_lunaris() {
    let full_after = |stop: fn(&mut World)| {
        let mut w = World::new(NOON);
        w.memory = 98;
        w.run(H);
        stop(&mut w);
        w.run(H / 2);
        w.titles().len()
    };
    assert_eq!(full_after(|w| w.restart(2 * H)), 1);
    assert_eq!(full_after(|w| w.power_off(120)), 2, "the PC was started again: the memory was empty");
    // Lunaris is closed and started once more before it is full again.
    assert_eq!(full_after(|w| {
        w.power_off(120);
        w.memory = 40;
        w.run(60);
        w.restart(20);
        w.memory = 98;
    }), 2);
}

#[test]
fn not_good_for_the_second_time_counts_as_told_only_when_it_appeared() {
    let mut w = World::new(NOON);
    w.memory = 98;
    w.run(600);
    w.memory = 40;
    w.run(H);
    w.screen.dead.store(true, SeqCst);
    w.memory = 98;
    w.run(600);
    assert_eq!(w.titles().len(), 1);
    w.restart(20);
    w.screen.dead.store(false, SeqCst);
    w.run(120);
    assert_eq!(w.titles().len(), 1, "the second one, after the restart");
    w.run(3 * H);
    assert_eq!(w.titles(), Vec::<String>::new());
}

type Raw = crate::health::verdict::RawDrive;

/// A drive as its own numbers judge it.
fn judged(id: &str, change: impl FnOnce(&mut Raw)) -> DriveHealth {
    use crate::health::verdict::{verdict, DriveKind, RawDrive};
    let mut raw = RawDrive { kind: DriveKind::Nvme, has_health: true, critical_warnings: Some(vec![]), attributes_read: true, wear_pct: Some(6), spare_pct: Some(100), spare_threshold_pct: Some(10), media_errors: Some(0), ..Default::default() };
    change(&mut raw);
    let (verdict, reason) = verdict(&raw);
    DriveHealth { id: id.into(), model: "Samsung SSD 970 PRO".into(), verdict, reason, ..Default::default() }
}

fn too_hot(id: &str) -> DriveHealth {
    judged(id, |r| r.critical_warnings = Some(vec!["temperature".into()]))
}

/// Looks at the drive now and lets this many hours pass.
fn look(w: &mut World, d: DriveHealth, hours: i64) {
    w.screen.now.store(w.t, SeqCst);
    w.hub.check_drive_health(&[d], w.t);
    w.run(hours * H);
}

#[test]
fn another_trouble_of_the_same_drive_is_told_at_once() {
    let failed_test = || judged("a", |r| r.selftest = Some("error_read".into()));
    let mut w = World::new(hm(9, 0));
    look(&mut w, too_hot("a"), 1);
    look(&mut w, judged("a", |_| ()), 1);
    assert_eq!(w.titles().len(), 1);
    let from = w.t;
    look(&mut w, failed_test(), 1);
    let got = w.got();
    assert!(got.len() == 1 && got[0].0 - from <= 60 && got[0].1.contains("some data could not be read"), "{got:?}");
    // Both of them again the same day, alone, together and after a restart: known. A third one beside them is not.
    for d in [too_hot("a"), failed_test(), judged("a", |r| (r.selftest, r.critical_warnings) = (Some("error_read".into()), Some(vec!["temperature".into()])))] {
        look(&mut w, judged("a", |_| ()), 1);
        look(&mut w, d, 1);
        w.restart(20);
    }
    assert_eq!(w.titles(), Vec::<String>::new());
    look(&mut w, judged("a", |_| ()), 1);
    look(&mut w, judged("a", |r| (r.selftest, r.bad_sectors) = (Some("error_read".into()), Some(3))), 1);
    assert!(w.titles()[0].contains("3 bad sectors found"));
    // More of the same is the same trouble.
    look(&mut w, judged("a", |_| ()), 1);
    look(&mut w, judged("a", |r| r.bad_sectors = Some(1)), 1);
    assert_eq!(w.titles(), Vec::<String>::new());
}

/// Every trouble of the lower level, each with one that already stands: the second one is told, once, and names itself
/// first. (Up to version 13 only a worse verdict was news, so it was on the Drives page alone.)
#[test]
fn a_second_trouble_beside_one_that_stands_is_told_too() {
    type Set = fn(&mut Raw);
    let watch: [(&str, Set); 6] = [
        ("rated life", |r| r.wear_pct = Some(85)),
        ("bad sectors", |r| r.bad_sectors = Some(3)),
        ("health checks", |r| r.attributes_failing = Some(1)),
        ("too hot right now", |r| r.critical_warnings = Some(vec!["temperature".into()])),
        ("self-test failed", |r| r.selftest = Some("error_read".into())),
        ("critical temperature", |r| r.critical_temp_minutes = Some(4)),
    ];
    let replace: [(&str, Set); 3] = [("media error", |r| r.media_errors = Some(1)), ("reliability reduced", |r| r.critical_warnings = Some(vec!["degraded".into()])), ("rated life", |r| r.wear_pct = Some(100))];
    for all in [&watch[..], &replace[..]] {
        for (a, set_a) in all {
            for (b, set_b) in all.iter().filter(|x| x.0 != *a) {
                let both = || judged("a", |r| (set_a(r), set_b(r)).0);
                let mut w = World::new(hm(9, 0));
                look(&mut w, judged("a", set_a), 30);
                assert_eq!(w.titles().len(), 1);
                let from = w.t;
                look(&mut w, both(), 1);
                let got = w.got();
                assert!(got.len() == 1 && got[0].0 - from <= 60 && got[0].1.split_once(" \u{2014} ").unwrap().1.split("; ").next().unwrap().contains(b), "{b} beside {a}: {got:?}");
                // It stands: no more of it, also days later and after a restart.
                look(&mut w, both(), 30);
                w.restart(20);
                look(&mut w, both(), 30);
                assert_eq!(w.titles(), Vec::<String>::new(), "{b} beside {a}");
            }
        }
    }
}

#[test]
fn a_second_trouble_waits_for_the_game_and_is_told_with_the_first_one() {
    let failed = |r: &mut Raw| r.selftest = Some("error_read".into());
    let worn = |r: &mut Raw| r.wear_pct = Some(85);
    let after_game = |last: DriveHealth| {
        let mut w = World::new(hm(9, 0));
        w.hub.set_game_open_at(true, w.t);
        w.hub.check_drive_health_after_selftest(&[judged("a", failed)], w.t);
        w.hub.check_drive_health_after_selftest(&[judged("a", |r| (failed(r), worn(r)).0)], w.t + 60);
        assert_eq!(w.titles(), Vec::<String>::new());
        w.restart(120);
        w.hub.check_drive_health(&[last], w.t);
        w.hub.set_game_open_at(false, w.t);
        w.hub.check_crashes(w.t + 60);
        w.titles()
    };
    let got = after_game(judged("a", |r| (failed(r), worn(r)).0));
    assert!(got.len() == 1 && got[0].contains("self-test failed") && got[0].contains("85 %"), "{got:?}");
    // One of the two is over by then: the other one was never told, so it still is.
    assert_eq!(after_game(judged("a", failed)).len(), 1);
    assert_eq!(after_game(judged("a", worn)).len(), 1);
    assert_eq!(after_game(judged("a", |_| ())).len(), 0);
}

#[test]
fn a_second_trouble_that_is_over_before_its_message_is_no_news() {
    let mut w = World::new(hm(9, 0));
    let worn = |r: &mut Raw| r.wear_pct = Some(85);
    let hot = |r: &mut Raw| r.critical_warnings = Some(vec!["temperature".into()]);
    look(&mut w, judged("a", worn), 30);
    look(&mut w, judged("a", |r| (worn(r), hot(r)).0), 1);
    assert_eq!(w.titles().len(), 2);
    // Hot now and then for the rest of the day, cool in the end: nothing more is said, also not when the day is over.
    for i in 0..9 {
        look(&mut w, judged("a", |r| if i % 2 == 0 { worn(r) } else { (worn(r), hot(r)).0 }), 1);
    }
    look(&mut w, judged("a", worn), 40);
    assert_eq!(w.titles(), Vec::<String>::new());
    // Hot again on another day is news again.
    look(&mut w, judged("a", |r| (worn(r), hot(r)).0), 1);
    assert_eq!(w.titles().len(), 1);
}

#[test]
fn a_reading_that_was_answered_in_part_forgets_no_trouble() {
    let both = || judged("a", |r| (r.wear_pct, r.selftest) = (Some(85), Some("error_read".into())));
    let mut w = World::new(hm(9, 0));
    look(&mut w, both(), 48);
    assert_eq!(w.titles().len(), 1);
    look(&mut w, DriveHealth { partial: true, ..judged("a", |r| (r.wear_pct, r.attributes_read, r.selftest) = (None, false, Some("error_read".into()))) }, 1);
    look(&mut w, both(), 30);
    assert_eq!(w.titles(), Vec::<String>::new());
}

/// A SATA drive as its own numbers judge it.
fn sata(id: &str, change: impl FnOnce(&mut Raw)) -> DriveHealth {
    use crate::health::verdict::DriveKind;
    judged(id, |r| {
        *r = Raw { kind: DriveKind::Sata, has_health: true, failing: Some(false), wear_pct: Some(2), bad_sectors: Some(0), attributes_failing: Some(0), attributes_failed_in_past: Some(0), selftest: Some("success".into()), ..Default::default() };
        change(r)
    })
}

/// As `look`, for this many minutes.
fn lookm(w: &mut World, d: DriveHealth, minutes: i64) {
    w.screen.now.store(w.t, SeqCst);
    w.hub.check_drive_health(&[d], w.t);
    w.run(minutes * 60);
}

fn mute(w: &World, until: i64) {
    w.hub.shared.state.lock().unwrap().mute_until = until;
    w.hub.shared.persist_state();
}

#[test]
fn a_check_that_failed_in_a_mute_and_recovered_is_still_told() {
    let mut w = World::new(hm(9, 0));
    look(&mut w, sata("a", |_| ()), 1);
    mute(&w, w.t + H);
    lookm(&mut w, sata("a", |r| r.attributes_failing = Some(1)), 20);
    lookm(&mut w, sata("a", |r| r.attributes_failed_in_past = Some(1)), 40);
    for _ in 0..40 {
        look(&mut w, sata("a", |r| r.attributes_failed_in_past = Some(1)), 1);
    }
    assert_eq!(w.titles().len(), 1);
}

#[test]
fn a_check_that_failed_with_a_dead_desktop_and_recovered_is_still_told() {
    let mut w = World::new(hm(9, 0));
    look(&mut w, sata("a", |r| r.bad_sectors = Some(3)), 1);
    assert_eq!(w.titles().len(), 1);
    w.screen.dead.store(true, SeqCst);
    look(&mut w, sata("a", |r| (r.bad_sectors, r.attributes_failing) = (Some(3), Some(1))), 1);
    w.screen.dead.store(false, SeqCst);
    for _ in 0..40 {
        look(&mut w, sata("a", |r| (r.bad_sectors, r.attributes_failed_in_past) = (Some(3), Some(1))), 1);
    }
    assert_eq!(w.titles().len(), 1);
}

#[test]
fn partial_sata_wear_is_not_told_again_each_time() {
    let worn = || sata("a", |r| r.wear_pct = Some(85));
    let mut w = World::new(hm(9, 0));
    look(&mut w, worn(), 48);
    assert_eq!(w.titles().len(), 1);
    for _ in 0..5 {
        look(&mut w, DriveHealth { partial: true, ..sata("a", |r| r.wear_pct = None) }, 1);
        look(&mut w, worn(), 30);
    }
    assert_eq!(w.titles(), Vec::<String>::new());
}

#[test]
fn nvme_partial_with_failed_test_beside_replace() {
    let bad = || judged("a", |r| (r.media_errors, r.selftest) = (Some(4), Some("error_read".into())));
    let mut w = World::new(hm(9, 0));
    look(&mut w, bad(), 48);
    assert_eq!(w.titles().len(), 1);
    for _ in 0..5 {
        look(&mut w, DriveHealth { partial: true, ..judged("a", |r| (r.attributes_read, r.media_errors, r.wear_pct, r.spare_pct, r.selftest) = (false, None, None, None, Some("error_read".into()))) }, 1);
        look(&mut w, bad(), 30);
    }
    assert_eq!(w.titles(), Vec::<String>::new());
}

#[test]
fn a_first_reading_after_the_update_that_is_partial() {
    let both = || judged("a", |r| (r.wear_pct, r.selftest) = (Some(85), Some("error_read".into())));
    let mut w = World::new(hm(9, 0));
    look(&mut w, both(), 48);
    assert_eq!(w.titles().len(), 1);
    w.hub.shared.state.lock().unwrap().drive_troubles.clear();
    w.hub.shared.persist_state();
    w.restart(20);
    look(&mut w, DriveHealth { partial: true, ..judged("a", |r| (r.wear_pct, r.attributes_read, r.selftest) = (None, false, Some("error_read".into()))) }, 1);
    look(&mut w, both(), 30);
    assert_eq!(w.titles(), Vec::<String>::new());
}

#[test]
fn news_of_version_13_that_waits_is_not_lost_beside_a_heat_flag() {
    let mut w = World::new(hm(9, 0));
    look(&mut w, judged("a", |_| ()), 1);
    mute(&w, w.t + H);
    lookm(&mut w, judged("a", |r| r.selftest = Some("error_read".into())), 10);
    // As version 13 saved it.
    {
        let mut st = w.hub.shared.state.lock().unwrap();
        st.drive_troubles.clear();
        st.drive_untold[0].fresh.clear();
    }
    w.hub.shared.persist_state();
    w.restart(20);
    lookm(&mut w, judged("a", |r| r.selftest = Some("error_read".into())), 10);
    lookm(&mut w, judged("a", |r| (r.selftest, r.critical_warnings) = (Some("error_read".into()), Some(vec!["temperature".into()]))), 10);
    lookm(&mut w, judged("a", |r| r.selftest = Some("error_read".into())), 60);
    for _ in 0..40 {
        look(&mut w, judged("a", |r| r.selftest = Some("error_read".into())), 1);
    }
    assert_eq!(w.titles().len(), 1);
}

#[test]
fn what_was_told_today_is_not_told_again_for_something_that_is_over() {
    let mut w = World::new(hm(9, 0));
    look(&mut w, too_hot("a"), 1);
    look(&mut w, judged("a", |_| ()), 1);
    assert_eq!(w.titles().len(), 1);
    mute(&w, w.t + H);
    lookm(&mut w, judged("a", |r| r.selftest = Some("error_read".into())), 20);
    lookm(&mut w, too_hot("a"), 60);
    w.run(6 * H);
    assert_eq!(w.titles(), Vec::<String>::new(), "told at 9 already");
}

#[test]
fn warm_airflow_each_afternoon() {
    // An airflow attribute under its threshold when warm: failing each afternoon, in the past at night.
    let mut w = World::new(hm(9, 0));
    look(&mut w, sata("a", |r| r.attributes_failing = Some(1)), 8);
    for _ in 0..7 {
        look(&mut w, sata("a", |r| r.attributes_failed_in_past = Some(1)), 16);
        look(&mut w, sata("a", |r| r.attributes_failing = Some(1)), 8);
    }
    assert_eq!(w.titles().len(), 1);
}

#[test]
fn serious_news_from_a_mute_does_not_start_to_wait_for_a_game() {
    let mut w = World::new(hm(9, 0));
    look(&mut w, sata("a", |_| ()), 1);
    mute(&w, w.t + H);
    lookm(&mut w, sata("a", |r| r.failing = Some(true)), 20);
    // A self-test ends badly in the same mute; then a game is played for three hours.
    w.screen.now.store(w.t, SeqCst);
    w.hub.check_drive_health_after_selftest(&[sata("a", |r| (r.failing, r.wear_pct) = (Some(true), Some(100)))], w.t);
    w.hub.set_game_open_at(true, w.t);
    w.run(50 * 60);
    for _ in 0..3 {
        look(&mut w, sata("a", |r| (r.failing, r.wear_pct) = (Some(true), Some(100))), 1);
    }
    assert_eq!(w.titles().len(), 1, "the mute is over: a failing drive is told over a game");
}

#[test]
fn a_drive_that_was_told_and_is_cool_and_then_unplugged() {
    let worn = |r: &mut Raw| r.wear_pct = Some(85);
    let hot = |r: &mut Raw| r.critical_warnings = Some(vec!["temperature".into()]);
    let mut w = World::new(hm(9, 0));
    look(&mut w, judged("a", worn), 30);
    look(&mut w, judged("a", |r| (worn(r), hot(r)).0), 1);
    assert_eq!(w.titles().len(), 2);
    look(&mut w, judged("a", worn), 1);
    look(&mut w, judged("a", |r| (worn(r), hot(r)).0), 1);
    // Cool for ten hours, then unplugged.
    for _ in 0..10 {
        look(&mut w, judged("a", worn), 1);
    }
    for _ in 0..30 {
        look(&mut w, judged("b", |_| ()), 1);
    }
    assert_eq!(w.titles(), Vec::<String>::new());
}

#[test]
fn a_part_reading_at_the_step_up_hides_a_worn_out_drive() {
    let worn = |r: &mut Raw| r.wear_pct = Some(99);
    let mut w = World::new(hm(9, 0));
    look(&mut w, judged("a", worn), 30);
    look(&mut w, DriveHealth { partial: true, ..judged("a", |r| (r.critical_warnings, r.attributes_read, r.wear_pct) = (Some(vec!["degraded".into()]), false, None)) }, 1);
    assert_eq!(w.titles().len(), 2);
    for _ in 0..40 {
        look(&mut w, judged("a", |r| (r.critical_warnings, r.wear_pct) = (Some(vec!["degraded".into()]), Some(100))), 1);
    }
    assert_eq!(w.titles().len(), 1, "100 % of its rated life used");
}

/// The disk service may never give the numbers of a drive. What it does say counts all the same.
#[test]
fn a_drive_that_always_answers_in_part_is_told_of_each_new_failure() {
    let part = |set: fn(&mut Raw)| DriveHealth { partial: true, ..sata("a", |r| (r.wear_pct = None, set(r)).0) };
    let mut w = World::new(hm(9, 0));
    look(&mut w, part(|_| ()), 1);
    for _ in 0..2 {
        look(&mut w, part(|r| r.selftest = Some("error_read".into())), 30);
        assert_eq!(w.titles().len(), 1);
        look(&mut w, part(|r| (r.selftest, r.bad_sectors) = (Some("error_read".into()), Some(3))), 30);
        assert_eq!(w.titles().len(), 1);
        look(&mut w, part(|_| ()), 30);
    }
    assert_eq!(w.titles().len(), 0);
}

/// The first start after version 13, which kept the verdict alone.
#[test]
fn what_a_drive_already_has_at_an_update_is_not_told_again_but_the_next_trouble_is() {
    let both = || judged("a", |r| (r.wear_pct, r.selftest) = (Some(85), Some("error_read".into())));
    let mut w = World::new(hm(9, 0));
    look(&mut w, both(), 48);
    assert_eq!(w.titles().len(), 1);
    w.hub.shared.state.lock().unwrap().drive_troubles.clear();
    w.hub.shared.persist_state();
    w.restart(20);
    look(&mut w, both(), 30);
    assert_eq!(w.titles(), Vec::<String>::new());
    look(&mut w, judged("a", |r| (r.wear_pct, r.selftest, r.bad_sectors) = (Some(85), Some("error_read".into()), Some(2))), 1);
    assert_eq!(w.titles().len(), 1);
}

#[test]
fn the_same_trouble_that_comes_and_goes_all_day_is_told_once() {
    let mut w = World::new(hm(9, 0));
    for i in 0..12 {
        look(&mut w, if i % 2 == 1 { too_hot("a") } else { judged("a", |_| ()) }, 1);
    }
    assert_eq!(w.titles().len(), 1);
}

#[test]
fn news_that_was_held_is_told_in_the_end_also_when_the_drive_is_gone_by_then() {
    let mut w = World::new(hm(9, 0));
    look(&mut w, too_hot("a"), 1);
    look(&mut w, judged("a", |_| ()), 1);
    look(&mut w, too_hot("a"), 1);
    assert_eq!(w.titles().len(), 1, "the second time is held");
    // From here on the drive is not there any more.
    for _ in 0..24 {
        look(&mut w, judged("b", |_| ()), 1);
    }
    let got = std::mem::take(&mut *w.screen.got.lock().unwrap());
    assert_eq!(got.len(), 1);
    assert!(got[0].1.contains("too hot right now") && got[0].2.starts_with("This was found earlier") && got[0].2.ends_with(" at 11:00."), "{got:?}");
    // One that is back and well by then is no news.
    let mut w = World::new(hm(9, 0));
    look(&mut w, too_hot("a"), 1);
    look(&mut w, judged("a", |_| ()), 1);
    look(&mut w, too_hot("a"), 1);
    look(&mut w, judged("b", |_| ()), 3);
    look(&mut w, judged("a", |_| ()), 30);
    assert_eq!(w.titles().len(), 1);
}

#[test]
fn something_new_does_not_wait_for_the_next_try_of_something_old() {
    let dead_for = |minutes: i64, set: fn(&mut World), over: fn(&mut World)| {
        let mut w = World::new(NOON);
        w.screen.dead.store(true, SeqCst);
        set(&mut w);
        w.run(minutes * 60);
        over(&mut w);
        w.run(20 * 60);
        w.screen.dead.store(false, SeqCst);
        w
    };
    let nothing = |_: &mut World| ();
    let within = |w: &World, from: i64, title: &str, secs: i64| {
        let got = w.got();
        assert!(got.iter().any(|g| g.1.contains(title) && g.0 - from <= secs), "{title}, from {from}: {got:?}");
    };
    for minutes in [10, 35, 70, 130, 200] {
        // A crash of another program, and one more of the same.
        for program in ["editor", "helper"] {
            let mut w = dead_for(minutes, |w| w.pc.0.lock().unwrap().push((w.t, "helper".into())), nothing);
            w.pc.0.lock().unwrap().push((w.t, program.into()));
            let from = w.t;
            w.run(H);
            within(&w, from, "crashed", 60);
        }
        // Hot, cool, hot again; the same for a full drive, one that was unplugged, memory and a drive's verdict.
        let mut w = dead_for(minutes, |w| w.temp = 97.0, |w| w.temp = 45.0);
        let from = w.t;
        w.temp = 97.0;
        w.run(H);
        within(&w, from, "running hot", 35);
        for away in [false, true] {
            let mut w = dead_for(minutes, |w| w.drives = vec![disk("/", "sda1", 99)], if away { |w| w.drives.clear() } else { |w| w.drives = vec![disk("/", "sda1", 50)] });
            let from = w.t;
            w.drives = vec![disk("/", "sda1", 99)];
            w.run(H);
            within(&w, from, "99% full", 5);
        }
        let mut w = dead_for(minutes, |w| w.memory = 98, |w| w.memory = 40);
        let from = w.t;
        w.memory = 98;
        w.run(H);
        within(&w, from, "Memory", 65);
        let mut w = dead_for(minutes, |w| look(w, too_hot("a"), 0), |w| look(w, judged("a", |_| ()), 0));
        let from = w.t;
        look(&mut w, too_hot("a"), 1);
        within(&w, from, "too hot", 60);
        // The laptop battery, charged in between.
        for (set, title) in [((|w| w.battery = Some(4)) as fn(&mut World), "almost empty"), (|w| w.battery = Some(14), "battery is at 14%")] {
            let mut w = dead_for(minutes, set, |w| w.battery = Some(80));
            let from = w.t;
            set(&mut w);
            w.run(H);
            within(&w, from, title, 65);
        }
    }
}

#[test]
fn what_wavers_while_the_desktop_is_dead_is_written_down_and_heard_once() {
    let mut w = World::new(NOON);
    w.screen.dead.store(true, SeqCst);
    for i in 0..360 {
        w.drives = vec![disk("/", "sda1", if i % 2 == 0 { 91 } else { 80 })];
        if i % 12 == 0 {
            w.pc.0.lock().unwrap().push((w.t, "helper".into()));
        }
        w.run(10);
        w.hub.check_crashes(w.t);
    }
    assert_eq!(crate::history::marks_since(&w.hub.shared.paths, 0).len(), 2, "one for the drive, one for the program");
    w.screen.dead.store(false, SeqCst);
    w.drives = vec![disk("/", "sda1", 91)];
    w.run(H);
    let mut got = w.titles();
    got.sort();
    assert_eq!(got, ["Main drive is 91% full", "helper crashed 30 times"]);
    // The list has what was really said.
    assert!(crate::history::marks_since(&w.hub.shared.paths, 0).iter().any(|m| m.text == "helper crashed 30 times"));
}

#[test]
fn not_good_heat_is_told_again_after_the_pc_was_started_again_and_mild_heat_is_not() {
    for off in [60, 240, 400, 700] {
        let hot = |c: f32| {
            let mut w = World::new(NOON);
            w.temp = c;
            w.run(300);
            w.power_off(off);
            let from = w.t;
            w.got();
            w.run(6 * H);
            w.got().into_iter().map(|g| g.0 - from).collect::<Vec<_>>()
        };
        assert_eq!(hot(97.0), [35], "it may have switched itself off from the heat");
        // As before: a time without a look counts as cooled down, and then it is told again 45 minutes after the last time.
        assert!(hot(88.0).iter().all(|s| off > 300 && 300 + off + s - 35 >= 45 * 60), "off for {off} s: {:?}", hot(88.0));
    }
    // Lunaris alone: nothing new. Lunaris started once more after the PC: only once.
    let mut w = World::new(NOON);
    w.temp = 97.0;
    w.run(300);
    w.restart(60);
    w.run(H);
    assert_eq!(w.titles().len(), 1);
    w.power_off(60);
    w.run(H);
    w.restart(60);
    w.run(H);
    assert_eq!(w.titles().len(), 1);
}

#[test]
fn what_the_summary_does_not_name_is_named_in_the_next_one_a_minute_later() {
    let cfg = Config { quiet: crate::quiet::Quiet { enabled: true, ..Default::default() }, ..Config::default() };
    let mut w = World::with(hm(23, 30), State { installed_at: 1, crashes_taken_over: true, ..State::default() }, cfg);
    w.pc.0.lock().unwrap().push((w.t, "editor".into()));
    w.run(60);
    w.drives = ["a", "b", "work", "d"].iter().enumerate().map(|(i, n)| disk(&format!("/mnt/{n}"), &format!("sd{n}1"), 91 + i as u64)).collect();
    w.run_to(hm(24 + 8, 0));
    // Closed right after the first one: the rest waits on the disk.
    w.restart(5);
    w.run(H);
    let got = std::mem::take(&mut *w.screen.got.lock().unwrap());
    assert_eq!(got.iter().map(|g| (g.1.as_str(), g.2.as_str())).collect::<Vec<_>>(), [
        ("While it was quiet: 5 messages", "A program crashed: editor\nDrive 'a' is 91% full\nDrive 'b' is 92% full\nand 2 more\nAll are in History, under Messages."),
        ("While it was quiet: 2 more messages", "Drive 'work' is 93% full\nDrive 'd' is 94% full\nAll are in History, under Messages."),
    ]);
    assert!((60..=120).contains(&(got[1].0 - got[0].0)));
    w.restart(5);
    w.run(4 * H);
    assert_eq!(w.titles(), Vec::<String>::new(), "each was named once");
}

#[test]
fn what_waits_for_a_summary_that_cannot_come_is_told_when_it_happens_again() {
    let cfg = Config { quiet: crate::quiet::Quiet { enabled: true, ..Default::default() }, ..Config::default() };
    let took = |w: &World| std::mem::take(&mut *w.screen.got.lock().unwrap());
    for (game, restart) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut w = World::with(hm(23, 30), State { installed_at: 1, crashes_taken_over: true, ..State::default() }, cfg.clone());
        (w.memory, w.drives) = (92, vec![disk("/", "sda1", 91)]);
        w.run_to(hm(24 + 7, 0));
        w.memory = 40;
        w.run_to(hm(24 + 7, 50));
        // The summary has to wait: for a game, or for the desktop.
        if game { w.hub.set_game_open_at(true, w.t) } else { w.screen.dead.store(true, SeqCst) }
        w.run_to(hm(24 + 11, 0));
        assert_eq!(w.titles(), Vec::<String>::new());
        if restart {
            w.restart(5);
            w.hub.set_game_open_at(game, w.t);
        }
        w.screen.dead.store(false, SeqCst);
        w.memory = 92;
        let from = w.t;
        w.run(120);
        let got = took(&w);
        assert!(got.iter().any(|g| g.0 - from <= 65 && (g.1.starts_with("Memory") || g.2.contains("Memory"))), "{game} {restart}: {got:?}");
        w.run_to(hm(24 + 13, 0));
        w.hub.set_game_open_at(false, w.t);
        w.run(3 * H);
        let all = got.into_iter().chain(took(&w)).map(|g| format!("{} {}", g.1, g.2)).collect::<String>();
        assert_eq!((all.matches("Memory is nearly full").count(), all.matches("Main drive is 91% full").count()), (1, 1), "{game} {restart}: {all}");
    }
}

#[test]
fn two_sticks_of_one_batch_are_two_and_one_that_comes_back_is_the_same() {
    let mut w = World::new(NOON);
    let mut plug = |name: &str, serial: &str, at: &str| {
        w.has_id(&format!("{name}1"), "AB-CD");
        // As the kernel has it: the stick is a USB device some folders above the disk.
        let usb = w.d.path().join("sys/devices/usb1").join(serial);
        std::fs::create_dir_all(usb.join("host0/block").join(name)).unwrap();
        for (f, text) in [("idVendor", "0951"), ("serial", serial)] {
            std::fs::write(usb.join(f), text).unwrap();
        }
        let link = w.d.path().join("sys/block").join(name);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(usb.join("host0/block").join(name), &link).unwrap();
        w.drives = vec![Drive { disks: vec![name.into()], ..disk(at, &format!("{name}1"), 99) }];
        w.run(600);
        w.drives.clear();
        w.run(600);
        w.titles().len()
    };
    assert_eq!(plug("sdb", "0001", "/run/media/maren/A"), 1);
    assert_eq!(plug("sdb", "0002", "/run/media/maren/B"), 1, "another one");
    assert_eq!(plug("sdc", "0001", "/run/media/maren/A1"), 0, "the first one, elsewhere");
    assert_eq!(plug("sdb", "0002", "/run/media/maren/B"), 0);
    assert!(!w.state_file().contains("0001"));
}

#[test]
fn an_update_that_broke_something_is_told_although_one_after_it_did_too() {
    let mut w = World::new(NOON);
    w.screen.dead.store(true, SeqCst);
    w.hub.after_update_notice("Worth a look after the update: a.service failed", "Body.", w.t);
    w.run(2 * H);
    w.hub.after_update_notice("Worth a look after the update: b.service failed", "Body.", w.t);
    w.run(600);
    w.restart(20);
    w.screen.dead.store(false, SeqCst);
    w.run(H);
    let mut got = w.titles();
    got.sort();
    assert_eq!(got, ["Worth a look after the update: a.service failed", "Worth a look after the update: b.service failed"]);
    // Two updates in one long game: one after the other when it ends, and the same words only once.
    w.hub.set_game_open_at(true, w.t);
    for name in ["c", "d", "d"] {
        w.hub.after_update_notice(&format!("Worth a look after the update: {name}.service failed"), "Body.", w.t);
        w.run(H);
    }
    let from = w.t;
    w.hub.set_game_open_at(false, w.t);
    w.run(H);
    let got = w.got();
    assert_eq!(got.iter().map(|g| &g.1[31..]).collect::<Vec<_>>(), ["c.service failed", "d.service failed"]);
    assert!(got[1].0 - got[0].0 >= 55 && got[1].0 - from <= 125);
}

/// Messages switched off and on, levels changed, a mute, a game without an end.
#[test]
fn settings_a_mute_and_a_game_hold_nothing_back_for_longer_than_they_say() {
    let set = |w: &World, f: &dyn Fn(&mut Config)| f(&mut w.hub.shared.config.write().unwrap());
    let mut w = World::new(NOON);
    (w.drives, w.memory) = (vec![disk("/", "sda1", 91)], 92);
    w.run(H);
    assert_eq!(w.titles().len(), 2);
    set(&w, &|c| (c.alerts.disk.enabled, c.alerts.memory.enabled) = (false, false));
    w.run(H);
    (w.drives, w.memory) = (vec![disk("/", "sda1", 99)], 98);
    w.run(H);
    assert_eq!(w.titles().len(), 0);
    set(&w, &|c| (c.alerts.disk.enabled, c.alerts.memory.enabled) = (true, true));
    w.run(70);
    assert_eq!(w.titles().len(), 2, "worse meanwhile: at once");
    // The level is lowered to where it stands.
    let mut w = World::new(NOON);
    w.drives = vec![disk("/", "sda1", 93)];
    w.run(H);
    assert_eq!(w.titles().len(), 1);
    set(&w, &|c| c.alerts.disk.alarm = 92.0);
    w.run(5);
    assert_eq!(w.titles().len(), 1);
    // Everything at once in a mute and over a game that never ends: told with the end of the mute.
    let mut w = World::new(NOON);
    w.hub.set_game_open_at(true, w.t);
    w.hub.mute_for(60, w.t);
    (w.drives, w.memory, w.temp, w.battery) = (vec![disk("/", "sda1", 99)], 98, 97.0, Some(4));
    w.run(H - 60);
    assert_eq!(w.titles().len(), 0);
    w.restart(5);
    w.hub.set_game_open_at(true, w.t);
    w.run(180);
    assert_eq!(w.titles().len(), 4);
}

/// A state file that was cut off, or whose new parts are nonsense: nothing panics, and what is wrong is told.
#[test]
fn a_state_file_that_is_broken_silences_nothing() {
    let mut w = World::new(NOON);
    w.has_id("sda1", "11-22");
    (w.drives, w.temp, w.memory) = (vec![disk("/", "sda1", 91)], 97.0, 98);
    w.pc.0.lock().unwrap().push((w.t, "editor".into()));
    w.run(600);
    let file = Paths::under(w.d.path()).state_dir.join("state.json");
    let good = std::fs::read_to_string(&file).unwrap();
    let mut check = |text: &str, what: &str| {
        std::fs::write(&file, text).unwrap();
        w.restart(5);
        (w.drives, w.memory) = (vec![disk("/", "sda1", 91)], 40);
        w.run(60);
        w.titles();
        w.drives = vec![disk("/", "sda1", 99)];
        w.run(60);
        let mut got = w.titles();
        if got.is_empty() {
            // As told a moment ago, in a file that is only half nonsense: a day at most.
            w.run(24 * H);
            got = w.titles();
        }
        assert!(got.iter().any(|t| t.contains("99% full")), "{what}: {got:?}");
    };
    for i in 0..12 {
        check(&good[..good.len() * i / 12], &format!("cut at {i}/12"));
    }
    let v: serde_json::Value = serde_json::from_str(&good).unwrap();
    let odd = [serde_json::json!(null), serde_json::json!("x"), serde_json::json!({"a": 1}), serde_json::json!(i64::MAX), serde_json::json!([i64::MIN, i64::MIN])];
    fn places(v: &serde_json::Value, at: String, out: &mut Vec<String>) {
        out.push(at.clone());
        match v {
            serde_json::Value::Object(m) => m.iter().for_each(|(k, x)| places(x, format!("{at}/{}", k.replace('/', "~1")), out)),
            serde_json::Value::Array(a) => a.iter().enumerate().for_each(|(i, x)| places(x, format!("{at}/{i}"), out)),
            _ => {}
        }
    }
    for top in ["told_lately", "heat_told", "told_clock", "notices_untold", "crashes_lately", "quiet_held", "drive_untold"] {
        let mut all = vec![];
        places(&v[top], format!("/{top}"), &mut all);
        for p in all {
            for o in &odd {
                let mut x = v.clone();
                *x.pointer_mut(&p).unwrap() = o.clone();
                check(&x.to_string(), &format!("{p} = {o}"));
            }
        }
    }
}
