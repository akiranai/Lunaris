//! Drive health: the verdict on every drive, read from the disk service with
//! no password, and the alert when a verdict gets worse.

pub mod selftest;
pub mod udisks;
pub mod verdict;

use serde::Serialize;
pub use verdict::Verdict;

/// One physical drive as the window shows it. It never holds the serial number.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DriveHealth {
    /// Short hash of the serial: stable between runs, not the serial.
    pub id: String,
    pub model: String,
    pub device: String,
    /// "NVMe", "SATA" or "Other".
    pub kind: String,
    pub verdict: Verdict,
    pub reason: String,
    pub wear_pct: Option<u8>,
    pub written_bytes: Option<u64>,
    pub power_on_hours: Option<u64>,
    pub power_cycles: Option<u64>,
    pub unsafe_shutdowns: Option<u64>,
    pub media_errors: Option<u64>,
    pub bad_sectors: Option<u64>,
    pub spare_pct: Option<u8>,
    pub spare_threshold_pct: Option<u8>,
    pub temp_c: Option<f32>,
    pub over_warning_temp_minutes: Option<u64>,
    pub updated_s: Option<u64>,
    /// The drive's self-test: `None` when the drive cannot run one (no buttons then).
    pub selftest: Option<selftest::SelfTestState>,
}

impl Default for DriveHealth {
    fn default() -> Self {
        DriveHealth { id: String::new(), model: String::new(), device: String::new(), kind: "Other".into(), verdict: Verdict::Unknown, reason: String::new(), wear_pct: None, written_bytes: None, power_on_hours: None, power_cycles: None, unsafe_shutdowns: None, media_errors: None, bad_sectors: None, spare_pct: None, spare_threshold_pct: None, temp_c: None, over_warning_temp_minutes: None, updated_s: None, selftest: None }
    }
}

use crate::alerts::{AlertEvent, Kind, Level};
use crate::notify::Look;
use crate::runner::Runner;
use crate::sample::battery::Battery;
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Every drive, read now. `None` when the disk service cannot be asked.
/// `salt` is this install's random salt (see `udisks::short_id`).
pub fn read_all(runner: &dyn Runner, salt: &str) -> Option<Vec<DriveHealth>> {
    let mut v = udisks::read_drives(runner, salt)?;
    sort_drives(&mut v);
    Some(v)
}

/// Worst first, then the most worn.
fn sort_drives(v: &mut [DriveHealth]) {
    v.sort_by(|a, b| b.verdict.severity().cmp(&a.verdict.severity()).then(b.wear_pct.cmp(&a.wear_pct)).then_with(|| a.model.cmp(&b.model)).then_with(|| a.id.cmp(&b.id)));
}

/// How long a caller waits for the disk service before giving up on this try.
pub const READ_LIMIT: Duration = Duration::from_secs(5);

/// What a caller gets back from `Reader::read`.
#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    /// A reading finished just now.
    Fresh(Vec<DriveHealth>),
    /// This try did not finish in time; here is the last good reading and how old it is.
    Stale(Vec<DriveHealth>, Duration),
    /// A first reading is still under way and nothing is known yet: ask again shortly.
    StillReading,
    /// The disk service cannot be asked (absent or refused).
    Unavailable,
}

/// The usual wait between two health checks.
pub const CHECK_EVERY: Duration = Duration::from_secs(3600);
/// After a try that gave no answer: one more try this soon.
pub const RETRY_AFTER: Duration = Duration::from_secs(300);

/// What the hourly job does after a read: how long to wait, and whether the
/// next try is the one quick retry. A fresh reading means the usual hour; no
/// answer (stale, still reading, service absent) means one retry after five
/// minutes, then back to the hour. Only a fresh reading may ever raise an alert.
pub fn next_check(read: &Read, was_retry: bool) -> (Duration, bool) {
    match read {
        Read::Fresh(_) => (CHECK_EVERY, false),
        _ if was_retry => (CHECK_EVERY, false),
        _ => (RETRY_AFTER, true),
    }
}

struct Slot {
    /// A reading thread is running.
    running: bool,
    /// Number of the reading in flight, or the last one finished.
    gen: u64,
    /// The outcome of the latest finished reading, with its number (`None` inside: service absent).
    done: Option<(u64, Option<Vec<DriveHealth>>)>,
    /// The last good reading.
    good: Option<(Vec<DriveHealth>, std::time::Instant)>,
}

/// Reads drive health with a time limit and never two reads at once: a caller
/// that arrives while a read is running waits for that same read (up to the same
/// limit). A read that is too slow is given up on by its callers (its thread ends
/// by itself; these are plain reads, nothing is killed). A good earlier reading is
/// kept, with its age, when a later try fails to finish.
pub struct Reader {
    runner: Arc<dyn Runner>,
    salt: String,
    limit: Duration,
    slot: Arc<(Mutex<Slot>, Condvar)>,
}

/// Ends the reading in `Slot`: stores the outcome and wakes the waiters; also when the thread panics.
struct Finish {
    slot: Arc<(Mutex<Slot>, Condvar)>,
    gen: u64,
    outcome: Option<Option<Vec<DriveHealth>>>,
}
impl Drop for Finish {
    fn drop(&mut self) {
        let (m, cv) = &*self.slot;
        let mut st = m.lock().unwrap_or_else(|e| e.into_inner());
        let outcome = self.outcome.take().unwrap_or(None);
        match &outcome {
            Some(v) => st.good = Some((v.clone(), std::time::Instant::now())),
            // The service itself is gone: an older reading says nothing about now.
            None => st.good = None,
        }
        st.done = Some((self.gen, outcome));
        st.running = false;
        cv.notify_all();
    }
}

impl Reader {
    pub fn new(runner: Arc<dyn Runner>, limit: Duration, salt: String) -> Reader {
        Reader { runner, salt, limit, slot: Arc::new((Mutex::new(Slot { running: false, gen: 0, done: None, good: None }), Condvar::new())) }
    }

    /// The latest good reading (for "Worth a look"); empty until there is one.
    pub fn latest(&self) -> Vec<DriveHealth> {
        self.slot.0.lock().unwrap_or_else(|e| e.into_inner()).good.as_ref().map(|(v, _)| v.clone()).unwrap_or_default()
    }

    pub fn read(&self) -> Read {
        let (m, cv) = &*self.slot;
        let mut st = m.lock().unwrap_or_else(|e| e.into_inner());
        if !st.running {
            st.running = true;
            st.gen += 1;
            let (runner, salt, slot, gen) = (self.runner.clone(), self.salt.clone(), self.slot.clone(), st.gen);
            let spawned = std::thread::Builder::new().name("drive-health".into()).spawn(move || {
                let mut fin = Finish { slot, gen, outcome: None };
                fin.outcome = Some(read_all(&*runner, &salt));
            });
            if spawned.is_err() {
                st.running = false;
                return Read::Unavailable;
            }
        }
        let mine = st.gen;
        let deadline = std::time::Instant::now() + self.limit;
        loop {
            if let Some((g, outcome)) = st.done.clone() {
                if g >= mine {
                    return match outcome {
                        Some(v) => Read::Fresh(v),
                        None => Read::Unavailable,
                    };
                }
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return match &st.good {
                    Some((v, at)) => Read::Stale(v.clone(), at.elapsed()),
                    None => Read::StillReading,
                };
            }
            st = cv.wait_timeout(st, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

/// A verdict that got worse since it was last seen.
#[derive(Debug, PartialEq)]
pub struct Worse {
    pub event: AlertEvent,
}

/// Compares each drive with the saved verdict, records the new one, and says
/// which drives got worse. A drive never seen before counts as having been
/// healthy; "unknown" is neither saved nor announced. `true` when the saved map changed.
/// While alerts are muted a worse verdict is not saved, so the first check after the mute
/// announces it; a better or equal one is saved as usual.
pub fn worsening(saved: &mut BTreeMap<String, String>, drives: &[DriveHealth], muted: bool) -> (Vec<Worse>, bool) {
    let mut out = Vec::new();
    let mut changed = false;
    for d in drives {
        let Some(now) = d.verdict.rank() else { continue };
        let before = saved.get(&d.id).map_or(0, |s| Verdict::from_saved(s).rank().unwrap_or(0));
        if now > before {
            let (level, body) = if d.verdict == Verdict::Replace { (Level::Alarm, "Back up your files now. The Drives page has the numbers.") } else { (Level::Notice, "The Drives page has the numbers.") };
            out.push(Worse {
                event: AlertEvent { kind: Kind::Health, level, subject: d.model.clone(), value: f64::from(now), title: format!("{}: {} — {}", d.model, d.verdict.words(), d.reason), body: body.into() },
            });
        }
        if muted && now > before {
            continue;
        }
        if saved.get(&d.id).map(String::as_str) != Some(d.verdict.saved()) {
            saved.insert(d.id.clone(), d.verdict.saved().into());
            changed = true;
        }
    }
    (out, changed)
}

/// "Worth a look" lines for drives whose verdict is worse than healthy.
pub fn drive_looks(drives: &[DriveHealth]) -> Vec<Look> {
    drives
        .iter()
        .filter(|d| matches!(d.verdict, Verdict::Watch | Verdict::Replace))
        .map(|d| Look { id: format!("drive:{}", d.id), text: format!("{}: {} — {}", d.model, d.verdict.words(), d.reason), page: "drives".into() })
        .collect()
}

/// A wireless device at or under this percent is worth a look (no sound).
pub const LOW_BATTERY_PCT: u8 = 15;

pub fn battery_looks(batteries: &[Battery]) -> Vec<Look> {
    batteries
        .iter()
        // A device that is already charging will fix itself.
        .filter(|b| b.is_peripheral && b.status != "Charging" && b.percent.is_some_and(|p| p <= LOW_BATTERY_PCT))
        .map(|b| Look { id: format!("battery:{}", b.label), text: format!("{} is at {} %", b.label, b.percent.unwrap_or(0)), page: "drives".into() })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn muted_keeps_a_worse_verdict_unseen_but_saves_a_better_one() {
        let mut saved = BTreeMap::new();
        let (w, changed) = worsening(&mut saved, &[drive("a", Verdict::Replace, "r")], true);
        assert!(!changed && saved.is_empty());
        assert_eq!(w.len(), 1);
        let (w, _) = worsening(&mut saved, &[drive("a", Verdict::Replace, "r")], false);
        assert_eq!(w.len(), 1);
        let (w, changed) = worsening(&mut saved, &[drive("a", Verdict::Watch, "r")], true);
        assert!(w.is_empty() && changed);
        assert_eq!(saved["a"], "watch");
    }

    #[test]
    fn no_answer_is_retried_once_after_five_minutes_then_hourly() {
        use super::*;
        let stale = Read::Stale(vec![], Duration::from_secs(900));
        assert_eq!(next_check(&Read::Fresh(vec![]), false), (CHECK_EVERY, false));
        assert_eq!(next_check(&stale, false), (RETRY_AFTER, true));
        assert_eq!(next_check(&stale, true), (CHECK_EVERY, false), "only one quick retry");
        assert_eq!(next_check(&Read::Unavailable, false), (RETRY_AFTER, true));
        assert_eq!(next_check(&Read::StillReading, false), (RETRY_AFTER, true));
        assert_eq!(next_check(&Read::Fresh(vec![]), true), (CHECK_EVERY, false), "a good retry returns to hourly");
        assert_eq!(RETRY_AFTER, Duration::from_secs(300));
    }

    use super::*;
    use crate::runner::{FakeRunner, Output, StreamHandle};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn drive(id: &str, v: Verdict, reason: &str) -> DriveHealth {
        DriveHealth { id: id.into(), model: "Samsung SSD 970 PRO".into(), verdict: v, reason: reason.into(), ..DriveHealth::default() }
    }

    #[test]
    fn worsening_names_the_drive_and_the_reason() {
        let mut saved = BTreeMap::new();
        let (w, changed) = worsening(&mut saved, &[drive("a", Verdict::Watch, "80 % of its rated life used")], false);
        assert!(changed);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].event.title, "Samsung SSD 970 PRO: keep an eye on it — 80 % of its rated life used");
        assert_eq!((w[0].event.kind, w[0].event.level), (Kind::Health, Level::Notice));
        let (w, _) = worsening(&mut saved, &[drive("a", Verdict::Replace, "100 % of its rated life used")], false);
        assert_eq!((w.len(), w[0].event.level), (1, Level::Alarm));
        assert!(w[0].event.title.contains("replace soon, back up now"));
    }

    #[test]
    fn the_same_or_a_better_verdict_does_not_alert_but_is_remembered() {
        let mut saved = BTreeMap::new();
        worsening(&mut saved, &[drive("a", Verdict::Watch, "r")], false);
        let (w, changed) = worsening(&mut saved, &[drive("a", Verdict::Watch, "r")], false);
        assert!((w.is_empty(), changed) == (true, false));
        let (w, changed) = worsening(&mut saved, &[drive("a", Verdict::Healthy, "r")], false);
        assert!(w.is_empty() && changed);
        assert_eq!(saved["a"], "healthy");
        // Getting worse again after an improvement alerts again.
        assert_eq!(worsening(&mut saved, &[drive("a", Verdict::Watch, "r")], false).0.len(), 1);
        // Healthy never alerts, also the first time a drive is seen.
        assert!(worsening(&mut BTreeMap::new(), &[drive("b", Verdict::Healthy, "r")], false).0.is_empty());
    }

    #[test]
    fn unknown_is_neither_announced_nor_saved() {
        let mut saved = BTreeMap::from([("a".to_string(), "watch".to_string())]);
        let (w, changed) = worsening(&mut saved, &[drive("a", Verdict::Unknown, "r")], false);
        assert!(w.is_empty() && !changed);
        assert_eq!(saved["a"], "watch");
        // So a drive that goes quiet and comes back as watch is not announced twice.
        assert!(worsening(&mut saved, &[drive("a", Verdict::Watch, "r")], false).0.is_empty());
    }

    #[test]
    fn only_worse_than_healthy_drives_are_worth_a_look() {
        let looks = drive_looks(&[drive("a", Verdict::Healthy, "r"), drive("b", Verdict::Unknown, "r"), drive("c", Verdict::Watch, "x"), drive("d", Verdict::Replace, "y")]);
        assert_eq!(looks.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["drive:c", "drive:d"]);
        assert!(looks.iter().all(|l| l.page == "drives"));
    }

    fn battery(label: &str, pct: Option<u8>, peripheral: bool) -> Battery {
        Battery { name: "x".into(), percent: pct, status: "Discharging".into(), is_peripheral: peripheral, model: None, maker: None, label: label.into() }
    }

    #[test]
    fn battery_low_is_worth_a_look_only() {
        let looks = battery_looks(&[battery("Logitech MX Master 3S", Some(15), true), battery("Keyboard", Some(16), true), battery("Mouse 2", None, true), battery("Laptop", Some(5), false)]);
        assert_eq!(looks.len(), 1);
        assert_eq!(looks[0].text, "Logitech MX Master 3S is at 15 %");
        // No alert event can come from a battery: the only producer of Kind::Health is `worsening`, which takes drives.
    }

    struct Slow {
        calls: Arc<AtomicUsize>,
        pause: Duration,
    }
    impl Runner for Slow {
        fn run(&self, _: &[String]) -> std::io::Result<Output> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(self.pause);
            Err(std::io::Error::other("slow"))
        }
        fn stream(&self, _: &[String]) -> std::io::Result<StreamHandle> {
            Err(std::io::Error::other("no"))
        }
    }

    #[test]
    fn a_slow_read_is_given_up_on_a_second_caller_waits_for_the_same_read() {
        let calls = Arc::new(AtomicUsize::new(0));
        let r = Arc::new(Reader::new(Arc::new(Slow { calls: calls.clone(), pause: Duration::from_millis(300) }), Duration::from_millis(60), "s".into()));
        let t = std::time::Instant::now();
        assert_eq!(r.read(), Read::StillReading, "nothing known yet: the caller is told to ask again");
        assert!(t.elapsed() < Duration::from_millis(250), "the caller must not wait for the slow read");
        // A second caller joins the read in flight instead of starting another.
        assert_eq!(r.read(), Read::StillReading);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        std::thread::sleep(Duration::from_millis(400));
        // That read has ended (with an error); a new one may start.
        assert_eq!(r.read(), Read::StillReading);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_waiting_second_caller_gets_the_result_of_the_read_in_flight() {
        let r = Arc::new(Reader::new(Arc::new(Delayed(Duration::from_millis(150), Arc::new(AtomicUsize::new(0)))), Duration::from_secs(3), "s".into()));
        let first = { let r = r.clone(); std::thread::spawn(move || r.read()) };
        std::thread::sleep(Duration::from_millis(30));
        let second = r.read();
        let first = first.join().unwrap();
        assert!(matches!(first, Read::Fresh(ref v) if v.len() == 3), "{first:?}");
        assert!(matches!(second, Read::Fresh(ref v) if v.len() == 3), "{second:?}");
    }

    /// Answers like the working fake, after a pause; counts the reads it started.
    struct Delayed(Duration, Arc<AtomicUsize>);
    impl Runner for Delayed {
        fn run(&self, argv: &[String]) -> std::io::Result<Output> {
            if argv.iter().any(|a| a == "GetManagedObjects") {
                self.1.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(self.0);
            }
            working().run(argv)
        }
        fn stream(&self, _: &[String]) -> std::io::Result<StreamHandle> {
            Err(std::io::Error::other("no"))
        }
    }

    fn working() -> FakeRunner {
        let fx = |n: &str| std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/udisks").join(n)).unwrap();
        let head = ["/usr/bin/busctl", "--system", "--json=short", "--timeout=4", "--allow-interactive-authorization=no", "call", "org.freedesktop.UDisks2"];
        let with = |path: &str, body: Vec<u8>, f: FakeRunner| {
            let mut argv = head.to_vec();
            argv.push(path);
            f.reply(&argv, 0, &body, b"")
        };
        let drive = |n: &str| format!("/org/freedesktop/UDisks2/drives/{n}");
        let f = with("/org/freedesktop/UDisks2", fx("managed.json"), FakeRunner::new());
        let f = with(&drive("Samsung_SSD_980_PRO_2TB_SERIAL0003"), fx("nvme-attrs-980pro.json"), f);
        let f = with(&drive("Samsung_SSD_980_1TB_SERIAL0002"), fx("nvme-attrs-980.json"), f);
        with(&drive("Samsung_SSD_860_EVO_1TB_SERIAL0001"), fx("sata-attrs-860evo.json"), f)
    }

    #[test]
    fn a_good_reading_is_kept_when_a_later_try_is_too_slow_and_the_age_is_given() {
        // Fresh data is "now" for the reader, so the fixture's age is the same as a real one's: use a clock-free check.
        let gate = Arc::new(AtomicUsize::new(0));
        struct Once(Arc<AtomicUsize>);
        impl Runner for Once {
            fn run(&self, argv: &[String]) -> std::io::Result<Output> {
                if argv.iter().any(|a| a == "GetManagedObjects") && self.0.fetch_add(1, Ordering::SeqCst) >= 1 {
                    std::thread::sleep(Duration::from_millis(400));
                }
                working().run(argv)
            }
            fn stream(&self, _: &[String]) -> std::io::Result<StreamHandle> {
                Err(std::io::Error::other("no"))
            }
        }
        let r = Reader::new(Arc::new(Once(gate)), Duration::from_millis(100), "s".into());
        assert!(matches!(r.read(), Read::Fresh(_)));
        match r.read() {
            Read::Stale(v, age) => assert!(v.len() == 3 && age < Duration::from_secs(2)),
            other => panic!("{other:?}"),
        }
        assert_eq!(r.latest().len(), 3, "the good reading is not thrown away");
    }

    #[test]
    fn a_working_read_is_sorted_cached_and_a_panicking_runner_ends_the_read() {
        let r = Reader::new(Arc::new(working()), READ_LIMIT, "s".into());
        let Read::Fresh(v) = r.read() else { panic!("not fresh") };
        assert_eq!(v.len(), 3);
        assert_eq!(r.latest().len(), 3);
        // A drive in need of attention is first (the real-shape fixture has none, so check the sort directly).
        let mut x = vec![drive("a", Verdict::Healthy, ""), drive("b", Verdict::Replace, ""), drive("c", Verdict::Unknown, "")];
        sort_drives(&mut x);
        assert_eq!(x.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["b", "c", "a"]);

        struct Boom;
        impl Runner for Boom {
            fn run(&self, _: &[String]) -> std::io::Result<Output> {
                panic!("boom")
            }
            fn stream(&self, _: &[String]) -> std::io::Result<StreamHandle> {
                Err(std::io::Error::other("no"))
            }
        }
        let b = Reader::new(Arc::new(Boom), READ_LIMIT, "s".into());
        assert_eq!(b.read(), Read::Unavailable);
        // And the next try is not blocked by the dead one.
        assert_eq!(b.read(), Read::Unavailable);
    }

    #[test]
    fn a_charging_device_is_not_worth_a_look() {
        let mut b = battery("Mouse", Some(10), true);
        b.status = "Charging".into();
        assert!(battery_looks(&[b]).is_empty());
    }
}
