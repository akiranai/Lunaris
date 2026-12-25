//! The computer's own battery: its name, how long it lasts at the present pace, how much it still holds of what it
//! did when new, and whether charging stops early on purpose. From the kernel's figures only.

use super::battery::{self, Battery, Kind};
use super::read_trim;
use std::fs;
use std::path::Path;

/// The pace is an average over about this long: opening a web page must not halve the hours.
const AVERAGE_S: f64 = 180.0;
/// No time is told from less than this much of running down.
const LEARN_MS: i64 = 30_000;
/// A longer pause between two readings (the computer slept) starts the average again.
const PAUSE_MS: i64 = 60_000;
/// A figure above this is an idle moment or a driver that knows no better.
const LONGEST_S: f64 = 48.0 * 3600.0;

/// What is known of the computer's own battery beside its level. Every figure is absent when it is not known.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Own {
    /// How long until it is empty at the pace of the last minutes; with two batteries, until both are.
    pub secs_left: Option<u32>,
    pub plugged_in: bool,
    /// How much a full charge is of what it was when new, in per cent (at most 100).
    pub health_pct: Option<u8>,
    /// Charging stops at this level because someone set it so.
    pub limit_pct: Option<u8>,
    /// The level of all of the computer's batteries together, and how many there are.
    pub level_all: Option<u8>,
    pub count: u8,
}

/// One battery as the kernel has it: energy in µWh, pace in µW.
struct Raw {
    discharging: bool,
    now: Option<f64>,
    full: Option<f64>,
    pace: Option<f64>,
    health_pct: Option<u8>,
    limit_pct: Option<u8>,
}

impl Raw {
    fn read(root: &Path, b: &Battery) -> Raw {
        let dir = root.join("sys/class/power_supply").join(&b.name);
        // Some drivers give the current a sign.
        let any = |f: &str| read_trim(&dir.join(f)).and_then(|v| v.parse::<f64>().ok()).map(f64::abs);
        let get = |f: &str| any(f).filter(|v| *v > 0.0);
        // A battery is counted in energy or in charge; the voltage turns one into the other.
        let volts = get("voltage_now").or_else(|| get("voltage_min_design")).map(|uv| uv / 1e6);
        // Nothing left is a figure too, unless the level says otherwise: then the driver just has none.
        let empty = b.percent.is_none_or(|p| p < 5);
        let left = |f: &str| any(f).filter(|v| *v > 0.0 || empty);
        // The same figure twice is a battery that does not measure what it still holds.
        let health = ["energy", "charge"].iter().find_map(|u| Some((get(&format!("{u}_full"))?, get(&format!("{u}_full_design"))?))).filter(|(full, new)| full != new);
        Raw {
            discharging: b.status == "Discharging",
            now: left("energy_now").or_else(|| Some(left("charge_now")? * volts?)),
            full: get("energy_full").or_else(|| Some(get("charge_full")? * volts?)),
            pace: any("power_now").or_else(|| Some(any("current_now")? * volts?)),
            health_pct: health.map(|(full, new)| (full * 100.0 / new).round()).filter(|p| (1.0..=150.0).contains(p)).map(|p| p.min(100.0) as u8),
            limit_pct: get("charge_control_end_threshold").map(|v| v as u8).filter(|v| (1..=99).contains(v)),
        }
    }
}

/// Whether a charger is connected, when some supply says so either way.
fn charger(root: &Path) -> Option<bool> {
    let supplies = fs::read_dir(root.join("sys/class/power_supply")).ok()?.flatten().map(|e| e.path());
    let online: Vec<bool> = supplies.filter(|p| matches!(read_trim(&p.join("type")).as_deref(), Some("Mains" | "USB"))).filter_map(|p| Some(read_trim(&p.join("online"))? != "0")).collect();
    (!online.is_empty()).then(|| online.contains(&true))
}

struct Average {
    since_ms: i64,
    at_ms: i64,
    micro_w: f64,
}

/// Fills in `Battery::own`; keeps the average pace between two readings.
#[derive(Default)]
pub struct Meter {
    average: Option<Average>,
}

impl Meter {
    /// The smoothed pace after this reading. `pace`: None while the battery is not running down.
    fn step(&mut self, now_ms: i64, pace: Option<f64>) -> Option<f64> {
        let Some(pace) = pace else {
            self.average = None;
            return None;
        };
        let a = match self.average.as_mut().filter(|a| (0..=PAUSE_MS).contains(&(now_ms - a.at_ms))) {
            Some(a) => a,
            None => {
                self.average = Some(Average { since_ms: now_ms, at_ms: now_ms, micro_w: pace });
                return None;
            }
        };
        let (dt, all) = ((now_ms - a.at_ms) as f64 / 1000.0, (now_ms - a.since_ms) as f64 / 1000.0);
        // A plain mean at first, then one in which the last three minutes count most.
        let weight = (1.0 - (-dt / AVERAGE_S).exp()).max(if all > 0.0 { dt / (all + dt) } else { 0.0 });
        a.micro_w += (pace - a.micro_w) * weight;
        a.at_ms = now_ms;
        (now_ms - a.since_ms >= LEARN_MS).then_some(a.micro_w)
    }

    /// Names the computer's own batteries and adds what else is known of them. Nothing on a desktop: what is listed
    /// there is an emergency supply or a device that does not say so.
    pub fn fill(&mut self, root: &Path, now_ms: i64, list: &mut [Battery]) {
        let n = list.iter().take_while(|b| b.kind == Kind::Computer).count();
        let own = &mut list[..n];
        if own.is_empty() || battery::portable(root) == Some(false) {
            self.average = None;
            return;
        }
        own.sort_by(|a, b| a.name.cmp(&b.name));
        let raw: Vec<Raw> = own.iter().map(|b| Raw::read(root, b)).collect();
        let sum = |f: &dyn Fn(&Raw) -> Option<f64>| raw.iter().map(f).sum::<Option<f64>>();
        let (now, full) = (sum(&|r| r.now), sum(&|r| r.full));
        let running_down = raw.iter().any(|r| r.discharging);
        // One of two may give nothing; when nothing flows at all there is no pace.
        let pace = raw.iter().filter(|r| r.discharging).map(|r| r.pace).sum::<Option<f64>>().filter(|p| running_down && *p > 0.0);
        let secs_left = self.step(now_ms, pace).zip(now).map(|(w, wh)| wh / w * 3600.0).filter(|s| *s <= LONGEST_S).map(|s| s as u32);
        let level_all = match (now, full) {
            _ if n == 1 => own[0].percent,
            (Some(now), Some(full)) => Some((now * 100.0 / full).round().min(100.0) as u8),
            _ => own.iter().map(|b| b.percent.map(u32::from)).sum::<Option<u32>>().map(|p| (p / n as u32) as u8),
        };
        let plugged_in = charger(root).unwrap_or_else(|| !running_down && own.iter().any(|b| matches!(b.status.as_str(), "Charging" | "Full" | "Not charging")));
        for (i, (b, r)) in own.iter_mut().zip(&raw).enumerate() {
            b.label = if n == 1 { "Laptop battery".into() } else { format!("Laptop battery {}", i + 1) };
            b.own = Some(Own { secs_left, plugged_in, health_pct: r.health_pct, limit_pct: r.limit_pct, level_all, count: n as u8 });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testutil::put;
    use super::*;

    /// A made-up laptop; each battery is a list of files.
    struct Pc(tempfile::TempDir);
    impl Pc {
        fn new(chassis: &str) -> Pc {
            let t = tempfile::tempdir().unwrap();
            put(t.path(), "sys/class/dmi/id/chassis_type", chassis);
            Pc(t)
        }
        fn set(&self, supply: &str, files: &[(&str, &str)]) -> &Pc {
            files.iter().for_each(|(f, v)| put(self.0.path(), &format!("sys/class/power_supply/{supply}/{f}"), v));
            self
        }
        fn read(&self, m: &mut Meter, now_s: i64) -> Vec<Battery> {
            let mut list = battery::batteries(self.0.path());
            m.fill(self.0.path(), now_s * 1000, &mut list);
            list
        }
        /// Two minutes of readings, five seconds apart; the last one.
        fn settled(&self) -> Vec<Battery> {
            let mut m = Meter::default();
            (0..24).map(|i| self.read(&mut m, i * 5)).last().unwrap()
        }
    }

    /// 40 of 50 Wh left (57 when new), 10 W.
    const ENERGY: [(&str, &str); 8] = [("type", "Battery\n"), ("status", "Discharging\n"), ("capacity", "80\n"), ("model_name", "5B10W13930\n"), ("energy_now", "40000000\n"), ("energy_full", "50000000\n"), ("energy_full_design", "57000000\n"), ("power_now", "10000000\n")];

    #[test]
    fn a_laptops_battery_has_its_name_its_time_and_its_wear() {
        let pc = Pc::new("10\n");
        pc.set("BAT0", &ENERGY).set("ADP1", &[("type", "Mains\n"), ("online", "0\n")]);
        let b = pc.settled().remove(0);
        assert_eq!(b.label, "Laptop battery", "never the bare part number");
        assert_eq!(b.own, Some(Own { secs_left: Some(4 * 3600), plugged_in: false, health_pct: Some(88), limit_pct: None, level_all: Some(80), count: 1 }));
    }

    #[test]
    fn a_battery_that_counts_charge_gives_the_same_figures() {
        let pc = Pc::new("10\n");
        // 3.2 of 4 Ah at 12.5 V (5 Ah when new), 0.8 A flowing out: some drivers write that as a negative number.
        pc.set("BAT1", &[("type", "Battery\n"), ("status", "Discharging\n"), ("capacity", "80\n"), ("charge_now", "3200000\n"), ("charge_full", "4000000\n"), ("charge_full_design", "5000000\n"), ("current_now", "-800000\n"), ("voltage_now", "12500000\n")]);
        let o = pc.settled().remove(0).own.unwrap();
        assert_eq!((o.secs_left, o.health_pct), (Some(4 * 3600), Some(80)));
    }

    #[test]
    fn the_time_is_a_calm_figure_and_absent_while_it_cannot_be_known() {
        let pc = Pc::new("10\n");
        pc.set("BAT0", &ENERGY);
        let mut m = Meter::default();
        let left = |m: &mut Meter, s: i64| pc.read(m, s)[0].own.as_ref().unwrap().secs_left;
        assert_eq!((left(&mut m, 0), left(&mut m, 25)), (None, None), "too early");
        assert_eq!(left(&mut m, 30), Some(4 * 3600));
        (31..600).for_each(|s| { left(&mut m, s); });
        // One reading at four times the pace moves the figure by a few minutes, not to an hour.
        pc.set("BAT0", &[("power_now", "40000000\n")]);
        assert!(left(&mut m, 601).unwrap() > 3 * 3600 + 3000);
        // Ten minutes at the new pace and it is the new figure.
        (602..1200).for_each(|s| { left(&mut m, s); });
        assert!((3500..4100).contains(&left(&mut m, 1201).unwrap()));
        // The computer slept, or the charger was in: the pace is learned again.
        assert_eq!(left(&mut m, 9000), None);
        (9001..9100).for_each(|s| { left(&mut m, s); });
        pc.set("BAT0", &[("status", "Charging\n")]);
        assert_eq!(left(&mut m, 9101), None);
        pc.set("BAT0", &[("status", "Discharging\n")]);
        assert_eq!(left(&mut m, 9102), None);
        // A driver that gives no pace, or next to none.
        for pace in ["0\n", "100000\n"] {
            pc.set("BAT0", &[("power_now", pace)]);
            assert_eq!(pc.settled()[0].own.as_ref().unwrap().secs_left, None, "{pace}");
        }
    }

    #[test]
    fn a_charge_limit_and_the_charger_are_told_and_no_limit_is_none() {
        let pc = Pc::new("10\n");
        pc.set("BAT0", &ENERGY).set("BAT0", &[("status", "Not charging\n"), ("charge_control_end_threshold", "80\n")]).set("AC", &[("type", "Mains\n"), ("online", "1\n")]);
        let own = |pc: &Pc| pc.settled().remove(0).own.unwrap();
        assert_eq!((own(&pc).limit_pct, own(&pc).plugged_in, own(&pc).secs_left), (Some(80), true, None));
        for none in ["100\n", "0\n", "\n"] {
            pc.set("BAT0", &[("charge_control_end_threshold", none)]);
            assert_eq!(own(&pc).limit_pct, None);
        }
        // No supply says it: the battery's own word does.
        let bare = Pc::new("10\n");
        bare.set("BAT0", &ENERGY).set("BAT0", &[("status", "Full\n")]);
        assert!(own(&bare).plugged_in);
    }

    #[test]
    fn wear_is_told_only_when_it_is_measured() {
        let health = |full: &str| {
            let pc = Pc::new("10\n");
            pc.set("BAT0", &ENERGY).set("BAT0", &[("energy_full", full)]);
            pc.settled().remove(0).own.unwrap().health_pct
        };
        assert_eq!(health("57000000\n"), None, "the same figure twice");
        assert_eq!(health("58500000\n"), Some(100), "a new battery can hold a little more");
        assert_eq!([health("0\n"), health("570000000\n")], [None, None], "nonsense");
    }

    #[test]
    fn two_batteries_are_numbered_and_share_one_time() {
        let pc = Pc::new("10\n");
        // The second has 10 of 20 Wh and rests while the first is used.
        pc.set("BAT0", &ENERGY).set("BAT1", &[("type", "Battery\n"), ("status", "Not charging\n"), ("capacity", "50\n"), ("model_name", "01AV424\n"), ("energy_now", "10000000\n"), ("energy_full", "20000000\n"), ("power_now", "0\n")]);
        let b = pc.settled();
        assert_eq!(b.iter().map(|b| (b.label.as_str(), b.percent)).collect::<Vec<_>>(), [("Laptop battery 1", Some(80)), ("Laptop battery 2", Some(50))]);
        for b in &b {
            let o = b.own.as_ref().unwrap();
            assert_eq!((o.secs_left, o.level_all, o.count, o.plugged_in), (Some(5 * 3600), Some(71), 2, false));
        }
    }

    #[test]
    fn an_empty_battery_and_one_that_gives_nothing_count_as_zero_and_not_as_unknown() {
        let bat = |status: &'static str, level: &'static str, now: &'static str, full: &'static str, pace: &'static str| [("type", "Battery\n"), ("status", status), ("capacity", level), ("energy_now", now), ("energy_full", full), ("power_now", pace)];
        let own = |a: &[(&str, &str)], b: &[(&str, &str)]| {
            let pc = Pc::new("10\n");
            pc.set("BAT0", a).set("BAT1", b);
            pc.settled().remove(0).own.map(|o| (o.level_all, o.secs_left)).unwrap()
        };
        // 20.16 of 72 Wh and an empty one of 24: 21 of a hundred, and two hours at 10 W.
        let big = bat("Discharging\n", "28\n", "20160000\n", "72000000\n", "10080000\n");
        assert_eq!(own(&big, &bat("Not charging\n", "0\n", "0\n", "24000000\n", "0\n")), (Some(21), Some(7200)));
        // Both say they run down, one of them gives nothing.
        assert_eq!(own(&big, &bat("Discharging\n", "50\n", "12000000\n", "24000000\n", "0\n")), (Some(34), Some(11_485)));
        // A driver that has no figure writes 0 for half a battery: that is not an empty one.
        assert_eq!(own(&big, &bat("Not charging\n", "50\n", "0\n", "24000000\n", "0\n")), (Some(39), None));
    }

    #[test]
    fn a_desktop_with_an_emergency_supply_or_a_mouse_has_no_laptop_battery() {
        let pc = Pc::new("3\n");
        pc.set("ups0", &[("type", "UPS\n"), ("status", "Discharging\n"), ("capacity", "60\n"), ("model_name", "Example UPS\n")]).set("odd", &ENERGY);
        let b = pc.settled();
        assert!(b.iter().all(|b| b.own.is_none() && !b.label.contains("Laptop")), "{b:?}");
        let laptop = Pc::new("10\n");
        laptop.set("ups0", &[("type", "UPS\n"), ("capacity", "60\n")]).set("m", &[("type", "Battery\n"), ("scope", "Device\n"), ("capacity", "60\n"), ("model_name", "Example Mouse\n")]);
        assert!(laptop.settled().iter().all(|b| b.own.is_none()));
    }
}
