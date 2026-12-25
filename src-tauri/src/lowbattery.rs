//! When to say that the laptop's battery runs low: once at 15 per cent and once at 5.
//!
//! Why these two. GNOME and UPower speak at 20 per cent, KDE at 10, so 15 is not the same notice at the same moment,
//! and it leaves time to look for the charger. At 5 per cent there is time to save what is open; UPower switches the
//! computer off at 2. A desktop without such a warning (Hyprland, Sway) has only this one.
//!
//! The first waits for a game to end and for a mute to end. The second only waits for a mute: a computer that
//! switches off in the middle of a game is worse than a notice over it.
//!
//! When they were told is kept in the state file, so that a restart of Lunaris does not repeat them.

use crate::alerts::{ActiveAlert, AlertEvent, Kind, Level};
use crate::sample::battery::Battery;

pub const LOW_PCT: u8 = 15;
pub const CRITICAL_PCT: u8 = 5;
/// After sleep the first reading can be an old one: a level counts once it was read for this long.
const HOLD_MS: i64 = 10_000;
/// Told again only after the level was this much above the line, or after this long on the charger: a level that
/// goes back and forth, or a loose plug, is one warning.
const MARGIN_PCT: u8 = 3;
const CHARGED_MS: i64 = 120_000;
/// A longer pause between two readings says nothing about the time in it.
const PAUSE_MS: i64 = 30_000;
/// After such a pause (the computer slept, Lunaris was closed) a warning older than this is given again if it still
/// holds: the battery may have been charged and emptied meanwhile, and whoever comes back has other things in mind.
const FORGET_AFTER_S: i64 = 3600;

const NAME: &str = "Laptop battery";
/// The same with a charger that gives less than the computer uses: "plug it in" would be wrong then.
pub const ON_CHARGER: &str = "Laptop battery on the charger";
const WEAK_CHARGER: &str = "It is plugged in but not charging. The charger may be too weak.";

const LIMITS: [u8; 2] = [LOW_PCT, CRITICAL_PCT];

#[derive(Default)]
pub struct LowBattery {
    /// For each of the two: since when the level is at or under it, and when that was told (in seconds, 0 = not).
    since: [Option<i64>; 2],
    told: [i64; 2],
    charging_since: Option<i64>,
    last_ms: Option<i64>,
    /// The two that hold right now, the level, and the time left when it is known.
    reached: [bool; 2],
    level: u8,
    secs_left: Option<u32>,
    plugged_in: bool,
}

impl LowBattery {
    /// Goes on from what `told` gave when Lunaris was last open.
    pub fn after(told: [i64; 2]) -> LowBattery {
        LowBattery { told, ..Default::default() }
    }

    /// When each of the two was told, to be kept.
    pub fn told(&self) -> [i64; 2] {
        self.told
    }

    /// One reading of all batteries; only the computer's own count, together.
    pub fn step(&mut self, now_ms: i64, batteries: &[Battery]) {
        let own = || batteries.iter().filter_map(|b| Some((b, b.own.as_ref()?)));
        let running_down = own().any(|(b, _)| b.status == "Discharging");
        let known = own().next().and_then(|(_, o)| Some((o.level_all?, o.secs_left, o.plugged_in)));
        if self.last_ms.replace(now_ms).is_none_or(|t| !(0..=PAUSE_MS).contains(&(now_ms - t))) {
            (self.since, self.charging_since) = ([None; 2], None);
            self.told = self.told.map(|t| if (0..FORGET_AFTER_S).contains(&(now_ms / 1000 - t)) { t } else { 0 });
        }
        let Some((level, secs_left, plugged_in)) = known else {
            (self.since, self.reached, self.charging_since) = ([None; 2], [false; 2], None);
            return;
        };
        (self.level, self.secs_left, self.plugged_in) = (level, secs_left, plugged_in);
        self.charging_since = if own().any(|(b, _)| b.status == "Charging") { self.charging_since.or(Some(now_ms)) } else { None };
        let charged = self.charging_since.is_some_and(|t| now_ms - t >= CHARGED_MS);
        for (i, limit) in LIMITS.into_iter().enumerate() {
            if charged || level > limit + MARGIN_PCT {
                self.told[i] = 0;
            }
            self.since[i] = if running_down && level <= limit { self.since[i].or(Some(now_ms)) } else { None };
            self.reached[i] = self.since[i].is_some_and(|t| now_ms - t >= HOLD_MS);
        }
    }

    /// What holds now, for the Overview.
    pub fn active(&self) -> Option<ActiveAlert> {
        let level = if self.reached[1] { Level::Alarm } else { self.reached[0].then_some(Level::Notice)? };
        Some(ActiveAlert { kind: Kind::LaptopBattery, level, subject: if self.plugged_in { ON_CHARGER } else { NAME }.into(), value: self.level as f64 })
    }

    /// Whether the warning of this level still has to be given.
    pub fn due(&self, want: Level) -> bool {
        self.active().is_some_and(|a| a.level == want) && self.told[want as usize] == 0
    }

    /// The warning of this level did not appear: `before` is what `told` gave before it was taken.
    pub fn not_told(&mut self, want: Level, before: [i64; 2]) {
        let upto = want as usize;
        self.told[..=upto].copy_from_slice(&before[..=upto]);
    }

    /// The warning of this level if it is due; it then counts as told. The second one stands for the first too.
    pub fn take(&mut self, want: Level) -> Option<AlertEvent> {
        let now = self.active().filter(|_| self.due(want))?;
        let now_s = self.last_ms.unwrap_or(0) / 1000;
        (0..=want as usize).for_each(|i| self.told[i] = now_s.max(1));
        let left = self.secs_left.map(|s| format!("About {} left. ", minutes(s))).unwrap_or_default();
        let (title, plug_in, weak) = match want {
            Level::Notice => (format!("The laptop battery is at {}%", self.level), "Plug in the charger soon.", ""),
            Level::Alarm => (format!("The laptop battery is almost empty: {}%", self.level), "Plug in the charger now, or save your work.", " Save your work."),
        };
        let body = if self.plugged_in { format!("{left}{WEAK_CHARGER}{weak}") } else { format!("{left}{plug_in}") };
        Some(AlertEvent { kind: now.kind, level: want, subject: now.subject, value: now.value, title, body })
    }
}

/// "1 h 20 min", "25 min", "a few minutes": steps of ten minutes above an hour and of five below.
fn minutes(secs: u32) -> String {
    match secs / 60 {
        0..=7 => "a few minutes".into(),
        m if m < 58 => format!("{} min", (m + 2) / 5 * 5),
        m => {
            let m = (m + 5) / 10 * 10;
            if m.is_multiple_of(60) { format!("{} h", m / 60) } else { format!("{} h {} min", m / 60, m % 60) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::battery::Kind as BatteryKind;
    use crate::sample::ownbattery::Own;

    fn laptop(level: u8, status: &str) -> Vec<Battery> {
        vec![Battery { name: "BAT0".into(), kind: BatteryKind::Computer, percent: Some(level), status: status.into(), label: "Laptop battery".into(), own: Some(Own { level_all: Some(level), secs_left: Some(1500), ..Default::default() }), ..Default::default() }]
    }

    /// Reads once every five seconds for `secs` and gives what is told, both kinds, as "seconds: level".
    struct Run(LowBattery, i64);
    impl Run {
        fn new() -> Run {
            Run(LowBattery::default(), 0)
        }
        fn go(&mut self, secs: i64, level: u8, status: &str) -> Vec<String> {
            let mut out = Vec::new();
            for _ in 0..secs / 5 {
                self.1 += 5;
                self.0.step(self.1 * 1000, &laptop(level, status));
                for l in [Level::Notice, Level::Alarm] {
                    out.extend(self.0.take(l).map(|e| format!("{:?} {}", e.level, e.value)));
                }
            }
            out
        }
    }

    #[test]
    fn it_speaks_once_at_fifteen_and_once_at_five_and_within_ten_seconds() {
        let mut r = Run::new();
        assert!(r.go(600, 16, "Discharging").is_empty());
        assert!(r.go(10, 15, "Discharging").is_empty(), "not from one reading");
        assert_eq!(r.go(5, 15, "Discharging"), ["Notice 15"]);
        for level in (6..15).rev() {
            assert!(r.go(300, level, "Discharging").is_empty(), "{level}");
        }
        assert_eq!(r.go(15, 5, "Discharging"), ["Alarm 5"]);
        assert!((1..5).rev().all(|l| r.go(300, l, "Discharging").is_empty()));
    }

    #[test]
    fn a_level_that_goes_back_and_forth_or_a_loose_plug_is_one_warning() {
        let mut r = Run::new();
        assert_eq!(r.go(60, 15, "Discharging").len(), 1);
        for _ in 0..20 {
            assert!(r.go(30, 16, "Discharging").is_empty() && r.go(30, 15, "Discharging").is_empty());
            assert!(r.go(20, 15, "Charging").is_empty() && r.go(30, 15, "Discharging").is_empty());
        }
    }

    #[test]
    fn after_a_real_charge_the_next_low_level_is_told_again() {
        let mut r = Run::new();
        assert_eq!(r.go(60, 4, "Discharging"), ["Alarm 4"], "started on a nearly empty battery: one notice, the stronger");
        // Two minutes on the charger, only a little higher, and unplugged again.
        assert!(r.go(130, 7, "Charging").is_empty());
        assert_eq!(r.go(60, 7, "Discharging"), ["Notice 7"]);
        assert_eq!(r.go(60, 5, "Discharging"), ["Alarm 5"]);
        // The level alone says it too (the computer was charged while Lunaris was closed or it slept).
        r.1 += 7200;
        assert!(r.go(60, 90, "Discharging").is_empty());
        assert_eq!(r.go(60, 15, "Discharging"), ["Notice 15"]);
    }

    #[test]
    fn it_is_silent_on_the_charger_and_for_every_other_battery() {
        let mut r = Run::new();
        for status in ["Charging", "Full", "Not charging", "Unknown"] {
            assert!(r.go(600, 3, status).is_empty(), "{status}");
            assert!(r.0.active().is_none());
        }
        let mut l = LowBattery::default();
        for t in 0..100 {
            let mut b = laptop(3, "Discharging");
            b[0].own = None; // a mouse, an emergency supply
            l.step(t * 5000, &b);
        }
        assert!(l.active().is_none() && l.take(Level::Alarm).is_none());
    }

    #[test]
    fn a_first_reading_after_sleep_does_not_count() {
        let mut r = Run::new();
        r.go(60, 40, "Discharging");
        r.0.step(65_000, &laptop(3, "Discharging"));
        r.1 = 9000;
        assert!(r.go(10, 4, "Discharging").is_empty());
        assert!(r.go(60, 80, "Charging").is_empty());
    }

    #[test]
    fn a_restart_does_not_repeat_it_and_a_long_sleep_does_not_swallow_it() {
        let mut r = Run::new();
        r.1 = 1_796_400_000;
        assert_eq!(r.go(60, 14, "Discharging"), ["Notice 14"]);
        // Lunaris is started again, twice, a few minutes later.
        for _ in 0..2 {
            r.0 = LowBattery::after(r.0.told());
            assert!(r.go(300, 13, "Discharging").is_empty());
        }
        assert_eq!(r.go(60, 5, "Discharging"), ["Alarm 5"], "the other one is still told");
        r.0 = LowBattery::after(r.0.told());
        assert!(r.go(60, 5, "Discharging").is_empty());
        // Without a pause it is never repeated, however long that takes.
        assert!(r.go(20_000, 5, "Discharging").is_empty());
        // The lid was closed for a moment: no. Overnight, charged and emptied again or not: once more.
        r.1 += 600;
        let mut r = Run(LowBattery::after([0; 2]), r.1);
        assert_eq!(r.go(60, 14, "Discharging"), ["Notice 14"]);
        r.1 += 600;
        assert!(r.go(60, 14, "Discharging").is_empty());
        r.1 += 8 * 3600;
        assert_eq!(r.go(60, 13, "Discharging"), ["Notice 13"]);
        // A time that lies ahead comes from a clock that was set back.
        r.0 = LowBattery::after([r.1 + 9000, 0]);
        assert_eq!(r.go(60, 13, "Discharging"), ["Notice 13"]);
    }

    #[test]
    fn a_warning_nobody_took_is_still_due_and_the_stronger_one_replaces_it() {
        let mut l = LowBattery::default();
        (0..10).for_each(|i| l.step(i * 5000, &laptop(12, "Discharging")));
        assert_eq!(l.active().map(|a| (a.level, a.value)), Some((Level::Notice, 12.0)));
        (10..20).for_each(|i| l.step(i * 5000, &laptop(5, "Discharging")));
        assert!(l.take(Level::Notice).is_none(), "nobody is told the lesser one after that");
        let e = l.take(Level::Alarm).unwrap();
        assert_eq!((e.title.as_str(), e.body.as_str()), ("The laptop battery is almost empty: 5%", "About 25 min left. Plug in the charger now, or save your work."));
    }

    #[test]
    fn on_a_charger_that_is_too_weak_nobody_is_told_to_plug_it_in() {
        let mut l = LowBattery::default();
        let said = |l: &mut LowBattery, from: i64, level: u8, want: Level| {
            let mut b = laptop(level, "Discharging");
            b[0].own.as_mut().unwrap().plugged_in = true;
            (from..from + 5).for_each(|i| l.step(i * 5000, &b));
            l.take(want).unwrap().body
        };
        assert_eq!(said(&mut l, 0, 14, Level::Notice), "About 25 min left. It is plugged in but not charging. The charger may be too weak.");
        assert_eq!(said(&mut l, 5, 4, Level::Alarm), "About 25 min left. It is plugged in but not charging. The charger may be too weak. Save your work.");
        assert_eq!(l.active().unwrap().subject, "Laptop battery on the charger");
    }

    #[test]
    fn the_time_is_rounded_to_what_can_be_known() {
        assert_eq!([60, 7 * 60, 8 * 60, 23 * 60, 57 * 60, 58 * 60, 77 * 60, 170 * 60].map(minutes), ["a few minutes", "a few minutes", "10 min", "25 min", "55 min", "1 h", "1 h 20 min", "2 h 50 min"]);
    }
}
