//! Drive health: the verdict on every drive, read from the disk service with
//! no password, and the alert when a verdict gets worse.

pub mod fscount;
pub mod selftest;
pub mod udisks;
pub mod verdict;
pub mod wearlog;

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
    /// The error counters of the file systems on it (see `fscount`).
    pub files: Vec<fscount::FsCount>,
    /// No health reading: the disk service is absent or does not list it. The card is there for `files` alone.
    pub plain: bool,
    /// The drive's own verdict and reason, when `files` changed what `verdict` and `reason` say.
    #[serde(skip)]
    pub own: Option<(Verdict, String)>,
    /// The drive did not give its numbers (wear and the like) in this reading: that says nothing of them.
    #[serde(skip)]
    pub partial: bool,
}

impl DriveHealth {
    /// What the drive says of itself, whatever the file systems on it have counted.
    pub fn own(&self) -> (Verdict, &str) {
        self.own.as_ref().map_or((self.verdict, self.reason.as_str()), |(v, r)| (*v, r.as_str()))
    }
}

impl Default for DriveHealth {
    fn default() -> Self {
        DriveHealth { id: String::new(), model: String::new(), device: String::new(), kind: "Other".into(), verdict: Verdict::Unknown, reason: String::new(), wear_pct: None, written_bytes: None, power_on_hours: None, power_cycles: None, unsafe_shutdowns: None, media_errors: None, bad_sectors: None, spare_pct: None, spare_threshold_pct: None, temp_c: None, over_warning_temp_minutes: None, updated_s: None, selftest: None, files: Vec::new(), plain: false, own: None, partial: false }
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
    /// The disk service cannot be asked (absent or refused). The drives are the plain ones: what their file systems
    /// counted is known all the same.
    Unavailable(Vec<DriveHealth>),
}

impl Read {
    /// The drives of a reading that finished just now, for what may raise an alert; an older one never does.
    pub fn current(&self) -> Option<&[DriveHealth]> {
        match self {
            Read::Fresh(v) | Read::Unavailable(v) => Some(v),
            Read::Stale(..) | Read::StillReading => None,
        }
    }
}

/// What the owner is shown: a drive without a health reading only when a file system on it counted something.
pub fn shown(mut v: Vec<DriveHealth>) -> Vec<DriveHealth> {
    v.retain(|d| !d.plain || d.files.iter().any(|f| f.hurt()));
    v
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

/// Gives what is remembered of the file systems' counters.
pub type Remember = Arc<dyn Fn() -> BTreeMap<String, fscount::Remembered> + Send + Sync>;

/// Gives what the checks of the files said, by file system.
pub type Checked = Arc<dyn Fn() -> BTreeMap<String, crate::scrub::Brief> + Send + Sync>;

/// Every drive, or (`Err`: the service is absent) only the plain ones.
type Outcome = Result<Vec<DriveHealth>, Vec<DriveHealth>>;

struct Slot {
    /// A reading thread is running.
    running: bool,
    /// Number of the reading in flight, or the last one finished.
    gen: u64,
    /// The outcome of the latest finished reading, with its number.
    done: Option<(u64, Outcome)>,
    /// The last good reading.
    good: Option<(Vec<DriveHealth>, std::time::Instant)>,
}

/// Reads drive health with a time limit and never two reads at once: a caller
/// that arrives while a read is running waits for that same read (up to the same
/// limit). A read that is too slow is given up on by its callers (its thread ends
/// by itself; these are plain reads, nothing is killed). A good earlier reading is
/// kept, with its age, when a later try fails to finish.
pub struct Reader {
    counts: Option<(fscount::Places, Remember)>,
    checks: Option<Checked>,
    runner: Arc<dyn Runner>,
    salt: String,
    limit: Duration,
    slot: Arc<(Mutex<Slot>, Condvar)>,
}

/// Ends the reading in `Slot`: stores the outcome and wakes the waiters; also when the thread panics.
struct Finish {
    slot: Arc<(Mutex<Slot>, Condvar)>,
    gen: u64,
    outcome: Option<Outcome>,
}
impl Drop for Finish {
    fn drop(&mut self) {
        let (m, cv) = &*self.slot;
        let mut st = m.lock().unwrap_or_else(|e| e.into_inner());
        let outcome = self.outcome.take().unwrap_or(Err(Vec::new()));
        // Without the service an older reading says nothing about now.
        st.good = outcome.as_ref().ok().map(|v| (v.clone(), std::time::Instant::now()));
        st.done = Some((self.gen, outcome));
        st.running = false;
        cv.notify_all();
    }
}

impl Reader {
    pub fn new(runner: Arc<dyn Runner>, limit: Duration, salt: String) -> Reader {
        Reader { counts: None, checks: None, runner, salt, limit, slot: Arc::new((Mutex::new(Slot { running: false, gen: 0, done: None, good: None }), Condvar::new())) }
    }

    /// The same reader, which also reads the counters of the file systems on the drives.
    pub fn with_counts(mut self, places: fscount::Places, remembered: Remember) -> Reader {
        self.counts = Some((places, remembered));
        self
    }

    /// The same reader, whose counters also know what the checks of the files said.
    pub fn with_checks(mut self, checks: Checked) -> Reader {
        self.checks = Some(checks);
        self
    }

    /// Weighs the counters with what is remembered now, so "I checked this drive" shows at once. Never called with the
    /// slot locked: what is remembered has a lock of its own.
    fn settled(&self, mut v: Vec<DriveHealth>) -> Vec<DriveHealth> {
        if let Some((_, remembered)) = &self.counts {
            if let Some(checks) = &self.checks {
                let said = checks();
                v.iter_mut().flat_map(|d| &mut d.files).for_each(|f| f.check = f.volume.as_ref().and_then(|k| said.get(k)).cloned());
            }
            fscount::settle(&mut v, &remembered());
            sort_drives(&mut v);
        }
        v
    }

    /// The latest good reading (for "Worth a look"); empty until there is one. Without the disk service: the plain
    /// drives of the latest try.
    pub fn latest(&self) -> Vec<DriveHealth> {
        let v = {
            let st = self.slot.0.lock().unwrap_or_else(|e| e.into_inner());
            match (&st.good, &st.done) {
                (Some((v, _)), _) | (None, Some((_, Err(v)))) => v.clone(),
                _ => Vec::new(),
            }
        };
        shown(self.settled(v))
    }

    /// The file systems' counters, read this moment.
    pub fn counts_now(&self) -> Vec<fscount::FsCount> {
        self.counts.as_ref().map(|(p, _)| fscount::read(p, &self.salt)).unwrap_or_default()
    }

    pub fn read(&self) -> Read {
        match self.read_raw() {
            Read::Fresh(v) => Read::Fresh(self.settled(v)),
            Read::Stale(v, age) => Read::Stale(self.settled(v), age),
            Read::Unavailable(v) => Read::Unavailable(self.settled(v)),
            other => other,
        }
    }

    fn read_raw(&self) -> Read {
        let (m, cv) = &*self.slot;
        let mut st = m.lock().unwrap_or_else(|e| e.into_inner());
        if !st.running {
            st.running = true;
            st.gen += 1;
            let (runner, salt, slot, gen) = (self.runner.clone(), self.salt.clone(), self.slot.clone(), st.gen);
            let places = self.counts.as_ref().map(|(p, _)| p.clone());
            let spawned = std::thread::Builder::new().name("drive-health".into()).spawn(move || {
                let mut fin = Finish { slot, gen, outcome: None };
                let mut read = read_all(&*runner, &salt).ok_or_else(Vec::new);
                if let Some(p) = &places {
                    let (Ok(v) | Err(v)) = &mut read;
                    udisks::name_devices(v, &p.block, &salt);
                    fscount::attach(v, &fscount::read(p, &salt), &p.block, &salt);
                }
                fin.outcome = Some(read);
            });
            if spawned.is_err() {
                st.running = false;
                return Read::Unavailable(Vec::new());
            }
        }
        let mine = st.gen;
        let deadline = std::time::Instant::now() + self.limit;
        loop {
            if let Some((g, outcome)) = st.done.clone() {
                if g >= mine {
                    return match outcome {
                        Ok(v) => Read::Fresh(v),
                        Err(v) => Read::Unavailable(v),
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

/// A verdict that got worse since it was last seen, or a trouble that joined it at the same level.
#[derive(Debug, PartialEq)]
pub struct Worse {
    pub event: AlertEvent,
    /// The troubles this is news of (see `verdict::troubles`).
    pub fresh: Vec<String>,
}

/// Compares each drive with the saved verdict and the troubles it had (`known`), records the new ones, and says which
/// drives got worse. A drive never seen before counts as having been healthy; "unknown" is neither saved nor announced.
/// `true` when something saved changed. While alerts are muted a worse verdict is not saved, so the first check after the
/// mute announces it; a better or equal one is saved as usual. A saved verdict without its troubles is of an older version:
/// what the drive has then counts as told. A reading without the drive's numbers (`partial`) ends no trouble that is known
/// from them. Only the drive's own verdict counts here: the file systems' counters have a
/// memory and a notice of their own (`fscount::observe`).
pub fn worsening(saved: &mut BTreeMap<String, String>, known: &mut BTreeMap<String, Vec<String>>, drives: &[DriveHealth], muted: bool) -> (Vec<Worse>, bool) {
    let mut out = Vec::new();
    let mut changed = false;
    for d in drives {
        let (verdict, reason) = d.own();
        let Some(now) = verdict.rank() else { continue };
        let before = saved.get(&d.id).map_or(0, |s| Verdict::from_saved(s).rank().unwrap_or(0));
        let mut has = if now == 0 { Vec::new() } else { verdict::troubles(reason) };
        // Without its numbers a drive can only look better than it is.
        let unseen: Vec<String> = known.get(&d.id).into_iter().flatten().filter(|t| d.partial && !has.contains(t) && verdict::of_numbers(t)).cloned().collect();
        if now < before && !unseen.is_empty() || d.partial && now > 0 && now == before && !known.contains_key(&d.id) {
            continue;
        }
        let fresh = match known.get(&d.id) {
            _ if now > before => has.clone(),
            Some(k) if now == before => verdict::fresh(k, &has),
            _ => Vec::new(),
        };
        if !fresh.is_empty() {
            let (level, body) = if verdict == Verdict::Replace { (Level::Alarm, "Back up your files now. The Drives page has the numbers.") } else { (Level::Notice, "The Drives page has the numbers.") };
            let reason = verdict::first(reason, &fresh);
            out.push(Worse {
                event: AlertEvent { kind: Kind::Health, level, subject: d.model.clone(), value: f64::from(now), title: format!("{}: {} — {reason}", d.model, verdict.words()), body: body.into() },
                fresh: fresh.clone(),
            });
        }
        if muted && !fresh.is_empty() {
            continue;
        }
        if saved.get(&d.id).map(String::as_str) != Some(verdict.saved()) {
            saved.insert(d.id.clone(), verdict.saved().into());
            changed = true;
        }
        if now == before {
            has.extend(unseen);
        }
        if known.get(&d.id).map_or(&[][..], Vec::as_slice) != has.as_slice() {
            changed = true;
            if has.is_empty() { known.remove(&d.id) } else { known.insert(d.id.clone(), has) };
        }
    }
    (out, changed)
}

/// "Worth a look" lines for drives whose verdict is worse than healthy.
pub fn drive_looks(drives: &[DriveHealth]) -> Vec<Look> {
    drives
        .iter()
        .filter(|d| matches!(d.verdict, Verdict::Watch | Verdict::Attention | Verdict::Replace))
        .map(|d| Look { id: format!("drive:{}", d.id), text: format!("{}: {} — {}", d.model, d.verdict.words(), d.reason), page: "drives".into() })
        .collect()
}

/// A wireless device at or under this percent is worth a look (no sound).
pub const LOW_BATTERY_PCT: u8 = 15;

pub fn battery_looks(batteries: &[Battery]) -> Vec<Look> {
    batteries
        .iter()
        // A device that is already charging will fix itself.
        .filter(|b| b.is_peripheral && b.status != "Charging")
        .filter_map(|b| {
            let text = match (b.percent, b.level_word.as_deref()) {
                (Some(p), _) if p <= LOW_BATTERY_PCT => format!("{} is at {p} %", b.label),
                (None, Some(w @ ("Low" | "Critical"))) => format!("{} says its battery is {}", b.label, w.to_lowercase()),
                _ => return None,
            };
            Some(Look { id: format!("battery:{}", b.label), text, page: "drives".into() })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn muted_keeps_a_worse_verdict_unseen_but_saves_a_better_one() {
        let mut saved = BTreeMap::new();
        let mut known = BTreeMap::new();
        let (w, changed) = worsening(&mut saved, &mut known, &[drive("a", Verdict::Replace, "r")], true);
        assert!(!changed && saved.is_empty());
        assert_eq!(w.len(), 1);
        let (w, _) = worsening(&mut saved, &mut known, &[drive("a", Verdict::Replace, "r")], false);
        assert_eq!(w.len(), 1);
        let (w, changed) = worsening(&mut saved, &mut known, &[drive("a", Verdict::Watch, "r")], true);
        assert!(w.is_empty() && changed);
        assert_eq!(saved["a"], "watch");
    }

    #[test]
    fn the_saved_verdict_and_its_alert_follow_the_drives_own_word_only() {
        // The counters of the file systems have their own memory and notice (`fscount`).
        let mut saved = BTreeMap::from([("a".to_string(), "healthy".to_string())]);
        let mut known = BTreeMap::new();
        let d = DriveHealth { own: Some((Verdict::Healthy, "no warnings, no errors".into())), ..drive("a", Verdict::Attention, "its file system has found damaged data again") };
        let (w, changed) = worsening(&mut saved, &mut known, std::slice::from_ref(&d), false);
        assert!(w.is_empty() && !changed);
        let looks = drive_looks(&[d]);
        assert_eq!(looks.len(), 1);
        assert_eq!(looks[0].text, "Samsung SSD 970 PRO: needs attention — its file system has found damaged data again");
    }

    #[test]
    fn the_reader_weighs_the_counters_with_what_is_remembered_at_that_moment() {
        use super::fscount::{Places, Remembered};
        use super::*;
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let put = |rel: &str, text: &str| {
            std::fs::create_dir_all(r.join(rel).parent().unwrap()).unwrap();
            std::fs::write(r.join(rel), text).unwrap();
        };
        put("block/nvme0n1/nvme0n1p2/partition", "2\n");
        put("btrfs/0f0e0d0c-1111-2222-3333-444455556666/devices/nvme0n1p2/x", "");
        put("btrfs/0f0e0d0c-1111-2222-3333-444455556666/devinfo/1/error_stats", "write_errs 0\nread_errs 0\nflush_errs 0\ncorruption_errs 158\ngeneration_errs 0\n");
        let places = Places { btrfs: r.join("btrfs"), ext4: r.join("ext4"), block: r.join("block"), by_uuid: r.join("by-uuid"), mountinfo: r.join("mountinfo") };
        let memory: Arc<Mutex<BTreeMap<String, Remembered>>> = Arc::default();
        let m = memory.clone();
        let reader = Reader::new(Arc::new(working()), Duration::from_secs(20), "aabb".into()).with_counts(places, Arc::new(move || m.lock().unwrap().clone()));
        let Read::Fresh(v) = reader.read() else { panic!("a reading") };
        // Worst first, also when the files make it the worst (the drives' own readings are old ones here).
        assert_eq!((v[0].device.as_str(), v[0].verdict), ("/dev/nvme0n1", Verdict::Watch));
        assert_eq!(reader.counts_now(), fscount::read(&reader.counts.as_ref().unwrap().0, "aabb"));
        assert_eq!(fscount::confirm(&mut memory.lock().unwrap(), &v[0].files[0].parts, &reader.counts_now()), fscount::Checked::Remembered);
        let after = reader.latest();
        let n = after.iter().find(|x| x.device == "/dev/nvme0n1").unwrap();
        assert_eq!((n.verdict, n.files[0].level, n.files[0].total()), (n.own().0, fscount::Level::Quiet, 158), "at once, without another reading");
    }

    #[test]
    fn a_drive_without_a_health_reading_still_shows_what_its_file_systems_counted() {
        use super::fscount::{observe, Places};
        use super::*;
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let put = |rel: &str, text: &str| {
            std::fs::create_dir_all(r.join(rel).parent().unwrap()).unwrap();
            std::fs::write(r.join(rel), text).unwrap();
        };
        put("block/vda/vda1/partition", "1\n");
        put("block/vda/device/model", "Example Disk    \n");
        put("block/vdb/vdb1/partition", "1\n");
        put("btrfs/0f0e0d0c-1111-2222-3333-444455556666/devices/vda1/x", "");
        put("btrfs/0f0e0d0c-1111-2222-3333-444455556666/devinfo/1/error_stats", "write_errs 0\nread_errs 0\nflush_errs 0\ncorruption_errs 5\ngeneration_errs 0\n");
        put("ext4/vdb1/errors_count", "0\n");
        let places = Places { btrfs: r.join("btrfs"), ext4: r.join("ext4"), block: r.join("block"), by_uuid: r.join("by-uuid"), mountinfo: r.join("mountinfo") };
        let with = |runner: FakeRunner| Reader::new(Arc::new(runner), Duration::from_secs(20), "aabb".into()).with_counts(places.clone(), Arc::new(BTreeMap::new));
        // The disk service does not list it; and there is no disk service at all.
        for (service, runner, own) in [(true, working(), 3), (false, FakeRunner::new(), 0)] {
            let reader = with(runner);
            let read = reader.read();
            assert_eq!(matches!(read, Read::Fresh(_)), service, "{read:?}");
            assert_eq!(matches!(read, Read::Unavailable(_)), !service, "{read:?}");
            // The hourly look gets every counter, so the first error on a clean drive is noticed as a rise.
            let mut all = read.current().unwrap().to_vec();
            assert_eq!(all.len(), own + 2);
            let mut saved = BTreeMap::new();
            observe(&mut saved, &all, false);
            assert_eq!(saved.len(), 2);
            all.iter_mut().filter(|d| d.device == "/dev/vdb").for_each(|d| d.files[0].parts[0].1 = 1);
            assert_eq!(observe(&mut saved, &all, false).0[0].title, "Drive vdb: its file system counted 1 more error");
            // Shown: only a drive with something counted.
            let shown = reader.latest();
            assert_eq!(shown.len(), own + 1);
            let c = shown.iter().find(|d| d.device == "/dev/vda").unwrap();
            assert_eq!((c.plain, c.model.as_str(), c.verdict, c.own().0), (true, "Example Disk", Verdict::Watch, Verdict::Unknown));
            assert_eq!(c.reason, "its file system has found damaged data; Lunaris has no health reading for this drive");
            assert!(c.files[0].line.contains("5 times") && c.id.len() == 10);
            assert_eq!(drive_looks(&shown).iter().filter(|l| l.text.starts_with("Example Disk: ")).count(), 1);
        }
        assert!(Read::StillReading.current().is_none() && Read::Stale(vec![], Duration::ZERO).current().is_none(), "only a finished reading");
    }

    #[test]
    fn a_disk_service_that_names_no_device_for_a_drive_does_not_make_two_cards_of_it() {
        use super::fscount::Places;
        use super::*;
        // As version 2.12.1 answers for NVMe: the block devices belong to the drive "/".
        let mut managed = String::from_utf8(fx("managed.json")).unwrap();
        for drive in ["Samsung_SSD_980_1TB_SERIAL0002", "Samsung_SSD_980_PRO_2TB_SERIAL0003"] {
            let named = format!("\"data\": \"/org/freedesktop/UDisks2/drives/{drive}\"");
            assert_eq!(managed.matches(&named).count(), 1);
            managed = managed.replace(&named, "\"data\": \"/\"");
        }
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let put = |rel: &str, text: &str| {
            std::fs::create_dir_all(r.join(rel).parent().unwrap()).unwrap();
            std::fs::write(r.join(rel), text).unwrap();
        };
        put("block/nvme0n1/nvme0n1p2/partition", "2\n");
        put("block/nvme0n1/device/serial", "SERIAL0003          \n");
        put("block/nvme1n1/device/serial", "SERIAL0002          \n");
        put("btrfs/0f0e0d0c-1111-2222-3333-444455556666/devices/nvme0n1p2/x", "");
        put("btrfs/0f0e0d0c-1111-2222-3333-444455556666/devinfo/1/error_stats", "write_errs 0\nread_errs 0\nflush_errs 0\ncorruption_errs 158\ngeneration_errs 0\n");
        let places = Places { btrfs: r.join("btrfs"), ext4: r.join("ext4"), block: r.join("block"), by_uuid: r.join("by-uuid"), mountinfo: r.join("mountinfo") };
        let cards = || {
            let reader = Reader::new(Arc::new(working_with(managed.clone().into_bytes())), Duration::from_secs(20), "aabb".into()).with_counts(places.clone(), Arc::new(BTreeMap::new));
            reader.read();
            reader.latest()
        };
        let v = cards();
        let mut found: Vec<(&str, &str, usize, bool)> = v.iter().map(|d| (d.device.as_str(), d.model.as_str(), d.files.len(), d.plain)).collect();
        found.sort();
        assert_eq!(found, [("/dev/nvme0n1", "Samsung SSD 970 PRO 2TB", 1, false), ("/dev/nvme1n1", "Samsung SSD 970 1TB", 0, false), ("/dev/sda", "Samsung SSD 850 EVO 1TB", 0, false)]);
        // Nothing tells which card it is: the count is still shown, and nothing untrue is said about its health.
        std::fs::remove_file(r.join("block/nvme0n1/device/serial")).unwrap();
        let v = cards();
        let plain: Vec<&DriveHealth> = v.iter().filter(|d| d.plain).collect();
        assert_eq!((v.len(), plain.len()), (4, 1));
        assert_eq!(plain[0].reason, "its file system has found damaged data; Lunaris cannot tell which of the listed drives this is");
    }

    #[test]
    fn no_answer_is_retried_once_after_five_minutes_then_hourly() {
        use super::*;
        let stale = Read::Stale(vec![], Duration::from_secs(900));
        assert_eq!(next_check(&Read::Fresh(vec![]), false), (CHECK_EVERY, false));
        assert_eq!(next_check(&stale, false), (RETRY_AFTER, true));
        assert_eq!(next_check(&stale, true), (CHECK_EVERY, false), "only one quick retry");
        assert_eq!(next_check(&Read::Unavailable(vec![]), false), (RETRY_AFTER, true));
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
        let mut known = BTreeMap::new();
        let (w, changed) = worsening(&mut saved, &mut known, &[drive("a", Verdict::Watch, "80 % of its rated life used")], false);
        assert!(changed);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].event.title, "Samsung SSD 970 PRO: keep an eye on it — 80 % of its rated life used");
        assert_eq!((w[0].event.kind, w[0].event.level), (Kind::Health, Level::Notice));
        let (w, _) = worsening(&mut saved, &mut known, &[drive("a", Verdict::Replace, "100 % of its rated life used")], false);
        assert_eq!((w.len(), w[0].event.level), (1, Level::Alarm));
        assert!(w[0].event.title.contains("replace soon, back up now"));
    }

    #[test]
    fn the_same_or_a_better_verdict_does_not_alert_but_is_remembered() {
        let mut saved = BTreeMap::new();
        let mut known = BTreeMap::new();
        worsening(&mut saved, &mut known, &[drive("a", Verdict::Watch, "r")], false);
        let (w, changed) = worsening(&mut saved, &mut known, &[drive("a", Verdict::Watch, "r")], false);
        assert!((w.is_empty(), changed) == (true, false));
        let (w, changed) = worsening(&mut saved, &mut known, &[drive("a", Verdict::Healthy, "r")], false);
        assert!(w.is_empty() && changed);
        assert_eq!(saved["a"], "healthy");
        // Getting worse again after an improvement alerts again.
        assert_eq!(worsening(&mut saved, &mut known, &[drive("a", Verdict::Watch, "r")], false).0.len(), 1);
        // Healthy never alerts, also the first time a drive is seen.
        assert!(worsening(&mut BTreeMap::new(), &mut BTreeMap::new(), &[drive("b", Verdict::Healthy, "r")], false).0.is_empty());
    }

    #[test]
    fn unknown_is_neither_announced_nor_saved() {
        let mut saved = BTreeMap::from([("a".to_string(), "watch".to_string())]);
        let mut known = BTreeMap::new();
        let (w, changed) = worsening(&mut saved, &mut known, &[drive("a", Verdict::Unknown, "r")], false);
        assert!(w.is_empty() && !changed);
        assert_eq!(saved["a"], "watch");
        // So a drive that goes quiet and comes back as watch is not announced twice.
        assert!(worsening(&mut saved, &mut known, &[drive("a", Verdict::Watch, "r")], false).0.is_empty());
    }

    #[test]
    fn only_worse_than_healthy_drives_are_worth_a_look() {
        let looks = drive_looks(&[drive("a", Verdict::Healthy, "r"), drive("b", Verdict::Unknown, "r"), drive("c", Verdict::Watch, "x"), drive("d", Verdict::Replace, "y")]);
        assert_eq!(looks.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["drive:c", "drive:d"]);
        assert!(looks.iter().all(|l| l.page == "drives"));
    }

    fn battery(label: &str, pct: Option<u8>, peripheral: bool) -> Battery {
        Battery { name: "x".into(), percent: pct, status: "Discharging".into(), is_peripheral: peripheral, label: label.into(), ..Default::default() }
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

    fn fx(n: &str) -> Vec<u8> {
        std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/udisks").join(n)).unwrap()
    }

    fn working() -> FakeRunner {
        working_with(fx("managed.json"))
    }

    fn working_with(managed: Vec<u8>) -> FakeRunner {
        let head = ["/usr/bin/busctl", "--system", "--json=short", "--timeout=4", "--allow-interactive-authorization=no", "call", "org.freedesktop.UDisks2"];
        let with = |path: &str, body: Vec<u8>, f: FakeRunner| {
            let mut argv = head.to_vec();
            argv.push(path);
            f.reply(&argv, 0, &body, b"")
        };
        let drive = |n: &str| format!("/org/freedesktop/UDisks2/drives/{n}");
        let f = with("/org/freedesktop/UDisks2", managed, FakeRunner::new());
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
        assert_eq!(b.read(), Read::Unavailable(vec![]));
        // And the next try is not blocked by the dead one.
        assert_eq!(b.read(), Read::Unavailable(vec![]));
    }

    #[test]
    fn a_device_that_only_says_low_is_worth_a_look_too() {
        let word = |w: &str, peripheral| Battery { level_word: Some(w.into()), ..battery("Pad", None, peripheral) };
        assert_eq!(battery_looks(&[word("Low", true)])[0].text, "Pad says its battery is low");
        assert_eq!(battery_looks(&[word("Critical", true)])[0].text, "Pad says its battery is critical");
        assert!(battery_looks(&[word("Normal", true), word("Low", false)]).is_empty());
    }

    #[test]
    fn a_charging_device_is_not_worth_a_look() {
        let mut b = battery("Mouse", Some(10), true);
        b.status = "Charging".into();
        assert!(battery_looks(&[b]).is_empty());
    }
}
