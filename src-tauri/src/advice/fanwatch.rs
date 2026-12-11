//! What the fans have been doing, for the two fan cards. A small in-memory tracker fed from the
//! sampler's subscription (one cheap pass over a handful of fans per reading, no disk, no
//! command); Advice only asks it for a copy of its conclusions. Its lock is held for nothing
//! but that pass or that copy.
//!
//! The sensor list only holds fans that are turning (a header that reads 0 is left out), so a fan
//! that "reads 0" is one that was seen turning earlier in this session and is missing now while
//! other fans still report. A fan never seen turning is never accused: many boards report
//! unconnected headers as 0.

use crate::sample::fanheat::{pair, temps_of};
use crate::sample::Sample;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// A part above this with its fan not turning is worth a card.
pub const HOT_C: f32 = 70.0;
/// "Everything is cool" below this.
pub const COOL_C: f32 = 55.0;
/// How long the fan must have been missing, in seconds.
pub const STOPPED_FOR_S: i64 = 60;
/// How long a fan must have run near full speed while everything is cool, in seconds.
pub const LOUD_FOR_S: i64 = 600;
/// "Near full speed": at least this share of the fastest the fan has been seen.
const NEAR_FULL_PCT: u32 = 90;
/// A fan only counts as having a top speed worth speaking of once it has spent time at or below
/// this share of that speed: a fan that never changes speed is not "at full speed".
const VARIED_PCT: u32 = 70;
/// ... at least this long in all (not necessarily in one stretch), in seconds. A fan that only
/// ramped up once at start-up (a few seconds) does not qualify.
pub const SLOW_FOR_S: i64 = 60;
/// The top speed is only trusted after the fan has been watched this long, in seconds.
pub const TRUST_AFTER_S: i64 = 600;
/// Seconds spent are kept in rpm buckets of this size (bounded memory per fan).
const BUCKET_RPM: u32 = 50;
/// One reading never counts for more than this many seconds (a gap in the readings is not time spent).
const MAX_STEP_S: i64 = 30;
/// Most rpm buckets kept per fan (a fan reading wildly would otherwise grow the map).
const MAX_BUCKETS: usize = 400;
/// Readings older than this are not talked about.
const STALE_S: i64 = 120;

#[derive(Debug, Clone, PartialEq)]
pub struct StoppedFan {
    pub label: String,
    /// What it sits next to (a guess from its name) and how hot that is.
    pub part: String,
    pub temp_c: f32,
}

/// The tracker's conclusions at one moment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FanFact {
    pub stopped: Vec<StoppedFan>,
    pub loud: Vec<String>,
}

#[derive(Default)]
struct FanState {
    seen_spinning: bool,
    max: u32,
    /// When this session first saw it turn, and when it last reported.
    first_s: i64,
    last_s: i64,
    /// Seconds spent at each speed (bucketed), to tell "ran slower for a while" from "ramped up once".
    spent: BTreeMap<u32, i64>,
    stopped_since: Option<i64>,
    loud_since: Option<i64>,
    /// The part it sits next to while missing, for the card's words.
    part: Option<(String, f32)>,
}

impl FanState {
    /// Seconds this fan has spent at or below the "slow" share of the fastest it has been seen.
    fn slow_secs(&self) -> i64 {
        // A bucket counts as slow only when its fastest possible speed is slow.
        self.spent.iter().filter(|(k, _)| u64::from(**k * BUCKET_RPM + BUCKET_RPM - 1) * 100 <= u64::from(self.max) * u64::from(VARIED_PCT)).map(|(_, s)| *s).sum()
    }

    /// The fastest speed seen is a real "full speed": watched long enough, and seen to vary for a while.
    fn max_is_trusted(&self, now_s: i64) -> bool {
        now_s - self.first_s >= TRUST_AFTER_S && self.slow_secs() >= SLOW_FOR_S
    }
}

#[derive(Default)]
struct Inner {
    fans: BTreeMap<String, FanState>,
    last_s: Option<i64>,
}

#[derive(Default)]
pub struct FanWatch {
    inner: Mutex<Inner>,
}

impl FanWatch {
    /// Folds one reading in. Cheap: a few fans, no allocation beyond new names.
    pub fn update(&self, s: &Sample) {
        let t = s.t_ms.div_euclid(1000);
        let temps = temps_of(s);
        let cool = temps.hottest.as_ref().is_some_and(|(_, h)| *h < COOL_C);
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // The clock went backwards by a lot: start the timers again.
        if g.last_s.is_some_and(|l| t < l - 3600) {
            for f in g.fans.values_mut() {
                f.stopped_since = None;
                f.loud_since = None;
            }
        }
        g.last_s = Some(t);
        for fan in &s.fans {
            let st = g.fans.entry(fan.label.clone()).or_default();
            if !st.seen_spinning {
                st.first_s = t;
                st.last_s = t;
            }
            st.seen_spinning = true;
            let step = (t - st.last_s).clamp(0, MAX_STEP_S);
            st.last_s = t;
            let key = fan.rpm / BUCKET_RPM;
            if step > 0 && (st.spent.contains_key(&key) || st.spent.len() < MAX_BUCKETS) {
                *st.spent.entry(key).or_insert(0) += step;
            }
            st.max = st.max.max(fan.rpm);
            st.stopped_since = None;
            st.part = None;
            let near_full = u64::from(fan.rpm) * 100 >= u64::from(st.max) * u64::from(NEAR_FULL_PCT);
            st.loud_since = if near_full && cool { st.loud_since.or(Some(t)) } else { None };
        }
        // With no fan reporting at all the board's driver is gone, not every fan stopped.
        if s.fans.is_empty() {
            for st in g.fans.values_mut() {
                st.stopped_since = None;
                st.loud_since = None;
            }
            return;
        }
        for (label, st) in g.fans.iter_mut() {
            if s.fans.iter().any(|f| &f.label == label) || !st.seen_spinning {
                continue;
            }
            st.loud_since = None;
            match pair(label, &temps) {
                Some(f) if f.temp_c > HOT_C => {
                    st.stopped_since = st.stopped_since.or(Some(t));
                    st.part = Some((f.name, f.temp_c));
                }
                _ => {
                    st.stopped_since = None;
                    st.part = None;
                }
            }
        }
    }

    /// What has held for long enough, as of the last reading. Nothing when the readings stopped coming.
    pub fn fact(&self, now_s: i64) -> FanFact {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(last) = g.last_s else { return FanFact::default() };
        if now_s - last > STALE_S || last > now_s + STALE_S {
            return FanFact::default();
        }
        let mut out = FanFact::default();
        for (label, st) in &g.fans {
            if let (Some(since), Some((part, temp_c))) = (st.stopped_since, &st.part) {
                if last - since >= STOPPED_FOR_S {
                    out.stopped.push(StoppedFan { label: label.clone(), part: part.clone(), temp_c: *temp_c });
                }
            }
            if st.loud_since.is_some_and(|since| last - since >= LOUD_FOR_S) && st.max_is_trusted(last) {
                out.loud.push(label.clone());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::disks::Drive;
    use crate::sample::fanheat::Follows;
    use crate::sample::hwmon::Fan;
    use crate::sample::{CpuView, MemView, Rates, Rates2};

    fn fan(label: &str, rpm: u32) -> Fan {
        Fan { label: label.into(), rpm, max_rpm: rpm, follows: None::<Follows> }
    }

    fn sample(t_s: i64, cpu_c: f32, fans: Vec<Fan>) -> Sample {
        Sample {
            t_ms: t_s * 1000,
            cpu: CpuView { load_pct: 5.0, per_thread: vec![], temp_c: Some(cpu_c), freq_mhz: None, watts: None, model: String::new() },
            gpus: vec![],
            mem: MemView { total_kb: 1000, used_kb: 500, swap_total_kb: 0, swap_used_kb: 0, stick_temps_c: vec![], pressure: None, pressure_level: crate::sample::pressure::Level::None, swap_kind: crate::sample::swap::SwapKind::None },
            drives: Vec::<Drive>::new(),
            unmounted: vec![],
            io: Rates { read_bps: 0, write_bps: 0 },
            net: Rates2 { rx_bps: 0, tx_bps: 0 },
            batteries: vec![],
            locked: vec![],
            fans,
            volts: vec![],
            uptime_secs: 0,
        }
    }

    /// Feeds one reading every 5 s from `from` for `secs`.
    fn run(w: &FanWatch, from: i64, secs: i64, cpu_c: f32, fans: impl Fn(i64) -> Vec<Fan>) {
        let mut t = from;
        while t <= from + secs {
            w.update(&sample(t, cpu_c, fans(t)));
            t += 5;
        }
    }

    #[test]
    fn a_fan_that_was_turning_and_is_gone_while_its_part_is_hot_is_reported_after_a_minute() {
        let w = FanWatch::default();
        run(&w, 0, 100, 50.0, |_| vec![fan("CPU Fan", 1200), fan("Fan 2", 800)]);
        // The CPU fan disappears (reads 0) with the processor at 78.
        run(&w, 105, 50, 78.0, |_| vec![fan("Fan 2", 800)]);
        assert_eq!(w.fact(155), FanFact::default(), "not yet a minute");
        run(&w, 160, 20, 78.0, |_| vec![fan("Fan 2", 800)]);
        let f = w.fact(180);
        assert_eq!(f.stopped.len(), 1);
        assert_eq!((f.stopped[0].label.as_str(), f.stopped[0].part.as_str(), f.stopped[0].temp_c), ("CPU Fan", "the processor", 78.0));
        // It comes back: the card goes.
        w.update(&sample(185, 78.0, vec![fan("CPU Fan", 1100), fan("Fan 2", 800)]));
        assert!(w.fact(185).stopped.is_empty());
    }

    #[test]
    fn a_fan_never_seen_turning_is_never_accused() {
        let w = FanWatch::default();
        // "Fan 4" is an empty header: it was never in the list. Only Fan 2 reports.
        run(&w, 0, 300, 90.0, |_| vec![fan("Fan 2", 800)]);
        assert_eq!(w.fact(300), FanFact::default());
    }

    #[test]
    fn a_cool_part_means_a_fan_that_stops_on_purpose_is_left_alone() {
        let w = FanWatch::default();
        run(&w, 0, 20, 40.0, |_| vec![fan("GPU Fan", 900), fan("Fan 2", 800)]);
        run(&w, 25, 400, 60.0, |_| vec![fan("Fan 2", 800)]);
        assert!(w.fact(425).stopped.is_empty());
    }

    #[test]
    fn the_part_cooling_down_again_resets_the_minute() {
        let w = FanWatch::default();
        run(&w, 0, 20, 40.0, |_| vec![fan("CPU Fan", 900), fan("Fan 2", 800)]);
        run(&w, 25, 40, 80.0, |_| vec![fan("Fan 2", 800)]);
        run(&w, 70, 10, 50.0, |_| vec![fan("Fan 2", 800)]);
        run(&w, 85, 40, 80.0, |_| vec![fan("Fan 2", 800)]);
        assert!(w.fact(125).stopped.is_empty(), "40 s since it got hot again");
    }

    #[test]
    fn no_fans_at_all_means_the_driver_went_not_that_every_fan_stopped() {
        let w = FanWatch::default();
        run(&w, 0, 20, 50.0, |_| vec![fan("CPU Fan", 900)]);
        run(&w, 25, 300, 90.0, |_| vec![]);
        assert_eq!(w.fact(325), FanFact::default());
    }

    #[test]
    fn a_fan_at_its_top_speed_for_ten_minutes_while_cool_is_loud_but_a_steady_fan_is_not() {
        let w = FanWatch::default();
        // Varied fan: slow for a while, then near its top for 11 minutes, everything at 45 degrees.
        run(&w, 0, 100, 45.0, |_| vec![fan("Fan 2", 600), fan("Pump", 2800)]);
        run(&w, 105, 660, 45.0, |_| vec![fan("Fan 2", 1500), fan("Pump", 2800)]);
        let f = w.fact(765);
        assert_eq!(f.loud, vec!["Fan 2".to_string()], "the pump never varied, so it has no 'full speed'");
    }

    #[test]
    fn a_boot_time_ramp_up_followed_by_a_steady_speed_is_never_full_speed() {
        let w = FanWatch::default();
        // Autostart at login: the fan is read at 300 rpm once, then holds a steady 1200 for an hour, cool.
        w.update(&sample(0, 40.0, vec![fan("Fan 2", 300)]));
        run(&w, 5, 3600, 40.0, |_| vec![fan("Fan 2", 1200)]);
        assert!(w.fact(3605).loud.is_empty());
        // Even a ramp of half a minute is not a spell of running slower.
        let w = FanWatch::default();
        run(&w, 0, 30, 40.0, |_| vec![fan("Fan 2", 500)]);
        run(&w, 35, 3000, 40.0, |_| vec![fan("Fan 2", 1200)]);
        assert!(w.fact(3035).loud.is_empty(), "about 30 s slow is under the minute");
    }

    #[test]
    fn a_minute_of_running_slower_counts_even_when_it_came_in_pieces() {
        let pieces = |slow_each: i64| {
            let w = FanWatch::default();
            run(&w, 0, slow_each, 40.0, |_| vec![fan("Fan 2", 600)]);
            run(&w, slow_each + 5, 100, 40.0, |_| vec![fan("Fan 2", 1500)]);
            run(&w, slow_each + 110, slow_each, 40.0, |_| vec![fan("Fan 2", 600)]);
            let from = 2 * slow_each + 115;
            run(&w, from, 700, 40.0, |_| vec![fan("Fan 2", 1500)]);
            w.fact(from + 700).loud.len()
        };
        assert_eq!(pieces(35), 1, "two stretches of about 35 s make over a minute");
        assert_eq!(pieces(25), 0, "two stretches of about 25 s do not");
    }

    #[test]
    fn the_top_speed_is_not_trusted_before_ten_minutes_of_watching() {
        let w = FanWatch::default();
        run(&w, 0, 100, 40.0, |_| vec![fan("Fan 2", 600)]);
        run(&w, 105, 450, 40.0, |_| vec![fan("Fan 2", 1500)]);
        assert!(w.fact(555).loud.is_empty());
        // The state stays small however the speed wanders.
        let w = FanWatch::default();
        for t in 0..2000 {
            w.update(&sample(t * 5, 40.0, vec![fan("Fan 2", 100 + (t as u32 * 37) % 9000)]));
        }
        assert!(w.inner.lock().unwrap().fans["Fan 2"].spent.len() <= MAX_BUCKETS);
    }

    #[test]
    fn a_hot_moment_or_a_slower_spell_resets_the_ten_minutes() {
        let w = FanWatch::default();
        run(&w, 0, 100, 45.0, |_| vec![fan("Fan 2", 600)]);
        run(&w, 105, 500, 45.0, |_| vec![fan("Fan 2", 1500)]);
        run(&w, 610, 10, 70.0, |_| vec![fan("Fan 2", 1500)]); // not cool any more
        run(&w, 625, 400, 45.0, |_| vec![fan("Fan 2", 1500)]);
        assert!(w.fact(1025).loud.is_empty(), "only 400 s since it was cool again");
        run(&w, 1030, 250, 45.0, |_| vec![fan("Fan 2", 1500)]);
        assert_eq!(w.fact(1280).loud.len(), 1);
    }

    #[test]
    fn old_readings_are_not_talked_about() {
        let w = FanWatch::default();
        run(&w, 0, 100, 45.0, |_| vec![fan("Fan 2", 600)]);
        run(&w, 105, 700, 45.0, |_| vec![fan("Fan 2", 1500)]);
        assert_eq!(w.fact(805).loud.len(), 1);
        assert_eq!(w.fact(805 + 3600), FanFact::default());
        assert_eq!(FanWatch::default().fact(100), FanFact::default());
    }
}
