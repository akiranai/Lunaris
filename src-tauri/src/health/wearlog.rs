//! How a drive wears over the months. Once a day at most, the hourly health look writes down what each drive says of its
//! own wear, the amount written and the hours it was switched on: the first reading of every month, and the latest. A
//! small private file, ten years at most, by the id the health code uses (never the serial number).

use super::DriveHealth;
use crate::letter::months::{civil_from_days, id_of, next_month, parse_id};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

pub const FILE: &str = "drive-wear.json";
const MAX_MONTHS: usize = 120;
const MAX_DRIVES: usize = 32;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const DAY: i64 = 86_400;
/// An amount per month is only given from a record of at least this long.
const RATE_FROM_S: i64 = 28 * DAY;
/// Nothing is said of the years to come before the record is this long and the wear rose by this much in it.
const PACE_FROM_S: i64 = 90 * DAY;
const PACE_FROM_PCT: u8 = 2;
/// 1 January 2026. A clock before that was never set.
const CLOCK_SET: i64 = 1_767_225_600;
/// The months on the page.
const SHOWN: usize = 12;

/// What a drive said at one moment; `None` is what it does not tell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Point {
    pub t: i64,
    pub wear: Option<u8>,
    pub written: Option<u64>,
    pub hours: Option<u64>,
}

impl Point {
    /// These numbers only ever go up. A lower one is another drive, one that was reset, or an odd reading.
    fn below(&self, old: &Point) -> bool {
        fn less<T: PartialOrd>(new: Option<T>, old: Option<T>) -> bool {
            matches!((new, old), (Some(n), Some(o)) if n < o)
        }
        less(self.wear, old.wear) || less(self.written, old.written) || less(self.hours, old.hours)
    }

    /// More than any drive can come to in the time since: two gigabytes a second without a pause, or five per cent a day.
    fn absurd(&self, old: &Point) -> bool {
        let s = (self.t - old.t).max(0) as u64;
        let more = |new: Option<u64>, old: Option<u64>, most: u64| new.zip(old).is_some_and(|(n, o)| n.saturating_sub(o) > most);
        more(self.written, old.written, 1_000_000_000_000 + s.saturating_mul(2_000_000_000)) || more(self.wear.map(u64::from), old.wear.map(u64::from), 10 + 5 * s / DAY as u64)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// The first reading of each month ("2026-12").
    pub months: BTreeMap<String, Point>,
    pub latest: Point,
    /// A reading with lower numbers than that. Only when the next one is lower too is it another drive, or one that was
    /// reset, and a new record begins.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub low: Option<Point>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    /// The local day of the last look that was written down.
    pub day: i64,
    pub drives: BTreeMap<String, Record>,
}

/// One month on the page.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Month {
    pub month: String,
    /// None: not known, because the next month's first reading is missing.
    pub written: Option<u64>,
    /// The record began in the middle of it (the day), and it is not over yet.
    pub from_day: Option<u32>,
    pub so_far: bool,
}

/// What the Drives page says of one drive's months.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View {
    pub id: String,
    pub since: i64,
    /// Bytes written in a month of 30 days, over the whole record.
    pub per_month: Option<u64>,
    /// Given from three months on.
    pub months: Vec<Month>,
    /// At this pace the rated life lasts at least and at most this many years. The drive only tells whole per cents, so
    /// the two are far apart at first.
    pub years: Option<(f64, f64)>,
}

fn month_of(t: i64, off: &dyn Fn(i64) -> i64) -> (String, u32) {
    let (y, m, d) = civil_from_days(crate::timeutil::day_of(t, off));
    (id_of(y as i32, m), d)
}

impl Record {
    /// When the last reading was taken, an odd one included.
    fn read_at(&self) -> i64 {
        self.latest.t.max(self.low.map_or(0, |p| p.t))
    }

    fn add(&mut self, mut p: Point, off: &dyn Fn(i64) -> i64) {
        if p.below(&self.latest) {
            let Some(low) = self.low.take() else {
                self.low = Some(p);
                return;
            };
            *self = Record::default();
            if !p.below(&low) {
                self.add(low, off);
            }
        }
        self.low = None;
        if !self.months.is_empty() {
            if p.absurd(&self.latest) {
                return;
            }
            // More hours than went by: some drives count them in a way of their own.
            let most = (p.t - self.latest.t).max(0) as u64 / 3600 + 48;
            p.hours = p.hours.filter(|h| self.latest.hours.is_none_or(|o| h.saturating_sub(o) <= most)).or(self.latest.hours);
        }
        self.months.entry(month_of(p.t, off).0).or_insert(p);
        while self.months.len() > MAX_MONTHS {
            self.months.pop_first();
        }
        self.latest = p;
    }

    fn view(&self, id: &str, off: &dyn Fn(i64) -> i64) -> Option<View> {
        let first = *self.months.values().next()?;
        let (span, last) = (self.latest.t - first.t, self.latest);
        let grown = |a: Option<u64>, b: Option<u64>| Some(b?.saturating_sub(a?));
        let per_month = grown(first.written, last.written).filter(|_| span >= RATE_FROM_S && self.months.len() >= 2).map(|n| (n as f64 / span as f64 * (30 * DAY) as f64) as u64);
        let this = month_of(last.t, off).0;
        let mut months = Vec::new();
        let mut m = self.months.keys().next()?.clone();
        while m <= this {
            let after = next_month(parse_id(&m)?);
            let after = id_of(after.0, after.1);
            let (from, so_far) = (self.months.get(&m), m == this);
            let to = if so_far { Some(&last) } else { self.months.get(&after) };
            let day = from.map(|p| month_of(p.t, off).1).filter(|d| *d > 3);
            months.push(Month { written: from.zip(to).and_then(|(a, b)| grown(a.written, b.written)), from_day: day, so_far, month: m });
            m = after;
        }
        if months.len() < 3 || months.iter().all(|m| m.written.is_none()) {
            months.clear();
        }
        months.drain(..months.len().saturating_sub(SHOWN));
        let years = first.wear.zip(last.wear).filter(|(a, b)| span >= PACE_FROM_S && b.saturating_sub(*a) >= PACE_FROM_PCT && *b < 100).map(|(a, b)| {
            // "2 more" can be anything from just over 1 to just under 3.
            let (rose, left, long) = (f64::from(b - a), f64::from(100 - b), span as f64 / (365.25 * DAY as f64));
            (left / (rose + 1.0) * long, left / (rose - 1.0) * long)
        });
        Some(View { id: id.into(), since: first.t, per_month, months, years })
    }
}

pub struct WearLog {
    path: PathBuf,
    data: Mutex<Data>,
}

impl WearLog {
    /// A file that is missing or damaged begins a new record.
    pub fn open(path: PathBuf) -> WearLog {
        use std::io::Read;
        let read = || {
            let mut buf = Vec::new();
            std::fs::File::open(&path).ok()?.take(MAX_FILE_BYTES).read_to_end(&mut buf).ok()?;
            serde_json::from_slice(&buf).ok()
        };
        let mut data: Data = read().unwrap_or_default();
        data.drives.values_mut().for_each(|r| r.months.retain(|m, _| parse_id(m).is_some()));
        WearLog { path, data: Mutex::new(data) }
    }

    /// Writes down what the drives say, once a day and not while `busy` (a game, or a password window). `true` when it did.
    pub fn note(&self, drives: &[DriveHealth], now_s: i64, off: &dyn Fn(i64) -> i64, busy: &dyn Fn() -> bool) -> bool {
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let day = crate::timeutil::day_of(now_s, off);
        if now_s < CLOCK_SET || data.day == day || busy() {
            return false;
        }
        let mut new = data.clone();
        // Written down while the clock was ahead: it goes, or nothing would be added until then.
        for r in new.drives.values_mut().filter(|r| r.read_at() > now_s) {
            r.months.retain(|_, p| p.t <= now_s);
            r.latest = r.months.values().next_back().copied().unwrap_or_default();
            r.low = None;
        }
        new.drives.retain(|_, r| !r.months.is_empty());
        for d in drives.iter().filter(|d| !d.plain && !d.id.is_empty()) {
            // The disk service reads a sleeping drive no more: its last numbers are from then.
            let t = d.updated_s.and_then(|t| i64::try_from(t).ok()).map_or(now_s, |t| t.min(now_s));
            // 0 hours is what a drive says that does not tell them.
            let p = Point { t, wear: d.wear_pct, written: d.written_bytes, hours: d.power_on_hours.filter(|h| *h > 0) };
            let r = new.drives.get(&d.id);
            if (p.wear, p.written, p.hours) == (None, None, None) || r.is_some_and(|r| p.t <= r.read_at()) {
                continue;
            }
            new.drives.entry(d.id.clone()).or_default().add(p, off);
        }
        while new.drives.len() > MAX_DRIVES {
            let Some(oldest) = new.drives.iter().min_by_key(|(_, r)| r.latest.t).map(|(k, _)| k.clone()) else { break };
            new.drives.remove(&oldest);
        }
        if new.drives == data.drives {
            return false;
        }
        new.day = day;
        let saved = serde_json::to_vec(&new).map_err(std::io::Error::other).and_then(|b| crate::history::ring::save_bytes(&self.path, &b));
        if saved.is_ok() {
            *data = new;
        }
        saved.is_ok()
    }

    pub fn views(&self, off: &dyn Fn(i64) -> i64) -> Vec<View> {
        self.data.lock().unwrap_or_else(|e| e.into_inner()).drives.iter().filter_map(|(id, r)| r.view(id, off)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TB: u64 = 1_000_000_000_000;
    /// 20 December 2026, 12:00 UTC.
    const T: i64 = 1_797_768_000;

    fn utc(_: i64) -> i64 {
        0
    }

    fn drive(id: &str, t: i64, wear: Option<u8>, written: Option<u64>, hours: Option<u64>) -> DriveHealth {
        DriveHealth { id: id.into(), wear_pct: wear, written_bytes: written, power_on_hours: hours, updated_s: Some(t as u64), ..Default::default() }
    }

    fn log() -> (tempfile::TempDir, WearLog) {
        let d = tempfile::tempdir().unwrap();
        let l = WearLog::open(d.path().join("state").join(FILE));
        (d, l)
    }

    /// One look a day from `T`, for this many days: 30 GB a day, a per cent of wear every `per` days.
    fn days(l: &WearLog, n: i64, per: i64) {
        for i in 0..n {
            let t = T + i * DAY;
            l.note(&[drive("a", t, Some((4 + i / per) as u8), Some(10 * TB + i as u64 * TB * 3 / 100), Some(5000 + i as u64 * 10))], t, &utc, &|| false);
        }
    }

    #[test]
    fn it_writes_once_a_day_and_never_during_a_game() {
        let (d, l) = log();
        let a = |t| [drive("a", t, Some(4), Some(TB), Some(5000))];
        assert!(!l.note(&a(T), T, &utc, &|| true), "a game is open");
        assert!(l.note(&a(T), T, &utc, &|| false));
        assert!(!l.note(&a(T + 3600), T + 3600, &utc, &|| false), "the same day");
        assert!(l.note(&a(T + DAY), T + DAY, &utc, &|| false));
        let path = d.path().join("state").join(FILE);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        // A restart goes on from there; damage begins again.
        assert_eq!(WearLog::open(path.clone()).views(&utc), l.views(&utc));
        std::fs::write(&path, "{").unwrap();
        assert!(WearLog::open(path).views(&utc).is_empty());
    }

    #[test]
    fn the_amount_a_month_the_months_and_the_years_come_when_there_is_enough() {
        let view = |n, per| {
            let (_d, l) = log();
            days(&l, n, per);
            l.views(&utc).remove(0)
        };
        let v = view(20, 40);
        assert_eq!((v.per_month, v.months.len(), v.years), (None, 0, None), "two months by name, but only twenty days");
        let v = view(30, 40);
        assert_eq!((v.per_month.map(|n| n / 1_000_000_000), v.months.len()), (Some(900), 0));
        // December from the 20th, all of January, February so far.
        let v = view(50, 40);
        assert_eq!(v.months.iter().map(|m| (m.month.as_str(), m.written.map(|n| n / 1_000_000_000), m.from_day, m.so_far)).collect::<Vec<_>>(), vec![("2026-12", Some(360), Some(20), false), ("2027-01", Some(930), None, false), ("2027-02", Some(180), None, true)]);
        assert_eq!(v.years, None);
        // Ninety days, but one per cent: the drive's numbers are too coarse to say anything.
        assert_eq!(view(92, 60).years, None);
        assert_eq!(view(89, 30).years, None);
        let (lo, hi) = view(92, 40).years.unwrap();
        assert!((7.0..8.0).contains(&lo) && (23.0..24.0).contains(&hi), "{lo} {hi}");
        assert_eq!(view(700, 40).months.len(), 12);
    }

    #[test]
    fn two_lower_readings_in_a_row_begin_a_new_record_and_a_silent_drive_has_none() {
        let (_d, l) = log();
        days(&l, 100, 30);
        let t = T + 200 * DAY;
        // Another drive in its place with the same id, or new firmware: the hours are lower.
        let look = |t, hours| l.note(&[drive("a", t, Some(9), Some(20 * TB), Some(hours)), drive("b", t, None, None, None), DriveHealth { plain: true, ..drive("c", t, Some(1), None, None) }], t, &utc, &|| false);
        look(t, 3);
        assert_eq!((l.views(&utc).len(), l.views(&utc)[0].since), (1, T), "one odd reading is not enough");
        // Asleep the day after: the same reading once more is not a second one.
        l.note(&[drive("a", t, Some(9), Some(20 * TB), Some(3))], t + DAY, &utc, &|| false);
        assert_eq!(l.views(&utc)[0].since, T);
        look(t + 2 * DAY, 20);
        let v = l.views(&utc);
        assert_eq!((v.len(), v[0].id.as_str(), v[0].since, v[0].per_month, v[0].years), (1, "a", t, None, None));
        look(t + 3 * DAY, 30);
        assert_eq!(l.views(&utc)[0].since, t, "it goes on from there");
    }

    #[test]
    fn one_odd_reading_never_wipes_or_bends_the_record() {
        for odd in [
            // Not known, said as nothing at all; a little less; and numbers no drive can have come to since yesterday.
            (Some(6), Some(13 * TB), Some(0)),
            (Some(0), Some(0), Some(0)),
            (Some(6), Some(12 * TB), Some(6000)),
            (Some(6), Some(13 * TB), Some(4_294_967_295)),
            (Some(6), Some(u64::MAX), Some(6000)),
            (Some(255), Some(13 * TB), Some(6000)),
        ] {
            // The same days once without the odd one. After it come two good ones, which are lower than it was.
            let after = |odd: Option<(Option<u8>, Option<u64>, Option<u64>)>| {
                let (_d, l) = log();
                days(&l, 100, 40);
                if let Some(o) = odd {
                    l.note(&[drive("a", T + 100 * DAY, o.0, o.1, o.2)], T + 100 * DAY, &utc, &|| false);
                }
                for i in [101, 102] {
                    l.note(&[drive("a", T + i * DAY, Some(6), Some(10 * TB + i as u64 * TB * 3 / 100), Some(5000 + i as u64 * 10))], T + i * DAY, &utc, &|| false);
                }
                let r = l.data.lock().unwrap().drives["a"].clone();
                r
            };
            assert_eq!(after(Some(odd)), after(None), "{odd:?}");
        }
        // A drive that counts its hours in a way of its own still has a record.
        let (_d, l) = log();
        for i in 0..100 {
            l.note(&[drive("a", T + i * DAY, Some((4 + i / 40) as u8), Some(10 * TB + i as u64 * TB / 100), Some(5000 + i as u64 * 1440))], T + i * DAY, &utc, &|| false);
        }
        assert!(l.views(&utc)[0].years.is_some());
    }

    #[test]
    fn a_clock_that_was_wrong_for_a_day_does_not_stop_or_bend_the_record() {
        let (_d, l) = log();
        days(&l, 40, 30);
        let good = l.views(&utc);
        let at = |t, gb: u64| l.note(&[drive("a", t, Some(5), Some(10 * TB + gb * TB / 1000), Some(5390 + gb / 30))], t, &utc, &|| false);
        assert!(at(T + 4000 * DAY, 1200), "ten years ahead: it cannot know");
        assert!(!at(3 * DAY, 1200), "1970: a clock that was never set");
        // Right again: what was written down in between goes, the rest stays.
        assert!(at(T + 40 * DAY, 1200));
        let v = l.views(&utc);
        assert_eq!((v[0].since, v[0].months.len(), v[0].per_month), (good[0].since, 0, good[0].per_month));
    }

    #[test]
    fn a_drive_without_an_amount_gives_none_and_an_old_reading_is_not_taken_twice() {
        let (_d, l) = log();
        for i in 0..100 {
            let t = T + i * DAY;
            // Asleep since the second day: the disk service still gives that day's numbers.
            l.note(&[drive("s", t, Some(1 + (i / 30) as u8), None, Some(30_000 + i as u64)), drive("z", T + DAY.min(i * DAY), Some(5), Some(TB), Some(9))], t, &utc, &|| false);
        }
        let v = l.views(&utc);
        assert_eq!((v[0].per_month, v[0].months.len()), (None, 0), "SATA drives do not tell the amount");
        assert!(v[0].years.is_some());
        assert_eq!((v[1].since, l.data.lock().unwrap().drives["z"].latest.t), (T, T + DAY));
    }

    #[test]
    fn a_month_without_a_reading_is_not_known_and_ten_years_are_the_most() {
        let (_d, l) = log();
        for (i, t) in [T, T + 14 * DAY, T + 75 * DAY, T + 80 * DAY].into_iter().enumerate() {
            l.note(&[drive("a", t, Some(4), Some((i as u64 + 1) * TB), Some(5000 + i as u64))], t, &utc, &|| false);
        }
        // December, January; nothing in February; March.
        let w: Vec<_> = l.views(&utc)[0].months.iter().map(|m| (m.month.clone(), m.written.map(|n| n / TB))).collect();
        assert_eq!(w, vec![("2026-12".into(), Some(1)), ("2027-01".into(), None), ("2027-02".into(), None), ("2027-03".into(), Some(1))]);
        let mut r = Record::default();
        for i in 0..200 {
            r.add(Point { t: T + i * 31 * DAY, hours: Some(i as u64), ..Default::default() }, &utc);
        }
        assert_eq!(r.months.len(), MAX_MONTHS);
    }
}
