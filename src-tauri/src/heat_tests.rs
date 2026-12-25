use super::*;
use std::sync::Arc;
use crate::alerts::{AlertEvent, Engine};

fn limit(max: f32) -> Limit {
    Limit { max, ..Limit::default() }
}

#[test]
fn the_processors_amd_lists_have_the_limit_amd_lists() {
    for (name, max) in [
        ("AMD Ryzen 7 9700X 8-Core Processor", Some(95.0)),
        ("AMD Ryzen 9 9950X 16-Core Processor", Some(95.0)),
        ("AMD Ryzen 9 7950X3D 16-Core Processor", Some(89.0)),
        ("AMD Ryzen 7 7800X3D 8-Core Processor", Some(89.0)),
        ("AMD Ryzen 7 7700X 8-Core Processor", Some(95.0)),
        ("AMD Ryzen 7 5800X3D 8-Core Processor", Some(90.0)),
        ("AMD Ryzen 9 5950X 16-Core Processor", Some(90.0)),
        ("AMD Ryzen 5 5600X 6-Core Processor", Some(95.0)),
        ("AMD Ryzen 5 5600 6-Core Processor", Some(90.0)),
        ("AMD Ryzen 7 5700G with Radeon Graphics", Some(95.0)),
        ("AMD Ryzen 5 3600 6-Core Processor", Some(95.0)),
        ("AMD Ryzen 7 2700X Eight-Core Processor", Some(95.0)),
        ("AMD Ryzen 7 PRO 2700X Eight-Core Processor", Some(95.0)),
        ("AMD Ryzen 7 4980U Microsoft Surface (R) Edition", Some(105.0)),
        ("AMD Ryzen Threadripper 1950X 16-Core Processor", Some(95.0)),
        ("AMD Ryzen Threadripper PRO 3995WX 64-Cores", Some(90.0)),
        ("AMD Ryzen 7 5800H with Radeon Graphics", Some(105.0)),
        ("AMD Ryzen 7 PRO 4750U with Radeon Graphics", Some(105.0)),
        ("AMD Ryzen 5 5625U with Radeon Graphics", Some(95.0)),
        ("AMD Ryzen 7 7840U w/ Radeon 780M Graphics", Some(100.0)),
        ("AMD Ryzen 7 7735HS with Radeon Graphics", Some(95.0)),
        ("AMD Ryzen 9 7945HX with Radeon Graphics", Some(100.0)),
        ("AMD Ryzen 9 7945HX3D with Radeon Graphics", Some(89.0)),
        ("AMD Ryzen AI 9 HX 370 w/ Radeon 890M", Some(100.0)),
        ("AMD RYZEN AI MAX+ 395 w/ Radeon 8060S", Some(100.0)),
        // Not in the list, or no Ryzen: not known, never guessed.
        ("AMD Ryzen 5 7520U with Radeon Graphics", None),
        ("AMD Ryzen Z1 Extreme", None),
        ("AMD Ryzen 3 3100 4-Core Processor", None),
        ("AMD EPYC 7763 64-Core Processor", None),
        ("AMD FX(tm)-8350 Eight-Core Processor", None),
        ("13th Gen Intel(R) Core(TM) i7-13700K", None),
        ("AMD Ryzen", None),
        ("Unknown processor", None),
        ("", None),
    ] {
        assert_eq!(amd_max_c(name), max, "{name}");
    }
}

#[test]
fn a_limit_that_cannot_be_meant_is_not_believed() {
    assert_eq!(Limit::new(Kind::DriveHot, Some(81.85), Some(84.85)), Some(Limit { critical: Some(84.85), ..limit(81.85) }));
    assert_eq!(Limit::new(Kind::DriveHot, Some(65261.85), None), None);
    assert_eq!(Limit::new(Kind::DriveHot, Some(81.85), Some(65261.85)), Some(limit(81.85)), "only the nonsense is dropped");
    assert_eq!(Limit::new(Kind::DriveHot, Some(0.0), Some(0.0)), None);
    assert_eq!(Limit::new(Kind::CpuHot, Some(125.0), None), None, "a mainboard's own default");
    assert_eq!(Limit::new(Kind::CpuHot, Some(-273.0), None), None);
    assert_eq!(Limit::new(Kind::CpuHot, Some(f32::NAN), None), None);
    assert_eq!(Limit::new(Kind::GpuHot, Some(90.0), Some(90.0)), Some(limit(90.0)));
    assert_eq!(Limit::new(Kind::GpuHot, None, Some(99.0)), None);
}

fn cfg() -> AlertConfig {
    AlertConfig::default()
}

fn part(kind: Kind, value: f64, known: Known) -> Metric {
    Metric { kind, subject: "Part".into(), value, known }
}

/// What a processor with 16 threads does: all of it, and its busiest thread, in percent.
fn busy(total: f32, busiest: f32) -> Work {
    Work { threads: Some(total * 0.16), busiest: Some(busiest), ..Work::default() }
}

/// A card and the processor beside it.
fn card(load: f32, watts: f32) -> Work {
    Work { threads: Some(2.0), busiest: Some(30.0), card: Some(load), watts: Some(watts) }
}

/// A sensor is never quite still.
fn jitter(s: i64) -> f64 {
    [0.0, 0.4, -0.3, 0.1, -0.5, 0.3][(s.rem_euclid(6)) as usize]
}

/// How the readings come: one every `pace` seconds, some of them missing, and pauses.
#[derive(Clone, Copy)]
struct Readings {
    pace: i64,
    /// One reading in fifteen minutes does not come.
    misses: bool,
    /// Every four minutes there is none at all for half a minute.
    pauses: bool,
}

const EVERY_WAY: [Readings; 6] = [
    Readings { pace: 1, misses: false, pauses: false },
    Readings { pace: 5, misses: false, pauses: false },
    Readings { pace: 1, misses: true, pauses: false },
    Readings { pace: 5, misses: true, pauses: false },
    Readings { pace: 1, misses: false, pauses: true },
    Readings { pace: 5, misses: false, pauses: true },
];

/// What was said, as (second, level, text).
fn play_as(r: Readings, c: &AlertConfig, secs: i64, m: impl Fn(i64) -> Metric) -> Vec<(i64, Level, String)> {
    let mut e = Engine::new();
    let mut out = Vec::new();
    for s in (0..secs).step_by(r.pace as usize) {
        if r.pauses && (200..230).contains(&(s % 240)) {
            continue;
        }
        let missing = r.misses && s % 900 / r.pace == 640 / r.pace;
        let now = if missing { vec![] } else { vec![m(s)] };
        out.extend(e.step(s * 1000, &now, c).into_iter().map(|v: AlertEvent| (s, v.level, v.body)));
    }
    out
}

fn play(minutes: i64, c: &AlertConfig, m: impl Fn(i64) -> Metric) -> Vec<(i64, Level, String)> {
    play_as(EVERY_WAY[1], c, minutes * 60, m)
}

fn said(got: &[(i64, Level, String)]) -> Vec<(i64, Level)> {
    got.iter().map(|g| (g.0, g.1)).collect()
}

/// When "worth a look" and "not good" were first told, in seconds after `at` ("not good" says the other as well).
fn told(got: &[(i64, Level, String)], at: i64) -> [Option<i64>; 2] {
    [got.first().map(|g| g.0 - at), got.iter().find(|g| g.1 == Level::Alarm).map(|g| g.0 - at)]
}

/// Each no later than; a reading that did not come at that very moment is forgiven.
fn in_time(what: &str, got: &[(i64, Level, String)], at: i64, r: Readings, by: [Option<i64>; 2]) {
    // The first reading that shows it.
    let at = at + (r.pace - at % r.pace) % r.pace;
    let late = if r.pauses { 30 + r.pace } else if r.misses { r.pace } else { 0 };
    for (when, by) in told(got, at).into_iter().zip(by) {
        if let Some(by) = by {
            assert!(when.is_some_and(|w| w <= by + late), "{what} (every {} s, misses {}, pauses {}): {when:?} instead of {by}; {got:?}", r.pace, r.misses, r.pauses);
        }
    }
}

/// From `low` to `held` in `over` seconds, starting at `at`.
fn climb(s: i64, at: i64, low: f64, held: f64, over: i64) -> f64 {
    low + (held - low) * ((s - at) as f64 / over as f64).clamp(0.0, 1.0) + jitter(s)
}

const AT: i64 = 700;

#[test]
fn table_a_jump_to_where_the_part_is_held() {
    let mut worst = [0; 2];
    for r in EVERY_WAY {
        // (built for, held at): at its limit, held below it by the firmware, and a desktop that is capped.
        for (max, held) in [(89.0f32, 89.0), (95.0, 95.0), (100.0, 100.0), (105.0, 105.0), (105.0, 95.0), (100.0, 94.0), (95.0, 88.0)] {
            for work in [busy(3.0, 8.0), busy(35.0, 70.0), busy(100.0, 100.0)] {
                for (rise, over) in [(15.6, 170), (20.0, 60), (30.0, 30), (30.0, 1)] {
                    let k = Known { limit: Some(limit(max)), work, ..Known::default() };
                    let got = play_as(r, &cfg(), AT + 600, |s| part(Kind::CpuHot, climb(s, AT, held - rise, held, over), k));
                    let what = format!("{max} held at {held}, {work:?}, {rise} in {over} s");
                    // Threads that are full already cannot show heavier work, so there it is told by its level alone.
                    let full = work.busiest == Some(100.0);
                    in_time(&what, &got, AT + over, r, [Some(30), (!full).then_some(120)]);
                    assert!(!full || got.iter().all(|g| !g.2.contains("may not keep up")), "{what}: {got:?}");
                    let t = told(&got, AT + over).map(|t| t.filter(|_| !r.misses && !r.pauses).unwrap_or(0));
                    worst = [worst[0].max(t[0]), worst[1].max(t[1])];
                }
            }
        }
        // In the middle of a game, whose load wavers.
        let k = |s: i64| Known { limit: Some(limit(95.0)), work: busy(32.0 + ((s * 7) % 13 - 6) as f32, 88.0 + (s % 5) as f32 * 3.0), ..Known::default() };
        in_time("a game", &play_as(r, &cfg(), AT + 600, |s| part(Kind::CpuHot, climb(s, AT, 72.0, 95.0, 45), k(s))), AT + 45, r, [Some(30), Some(120)]);
        // A card.
        let k = Known { limit: Some(limit(90.0)), work: card(98.0, 290.0), ..Known::default() };
        let got = play_as(r, &cfg(), AT + 600, |s| part(Kind::GpuHot, climb(s, AT, 70.0, 88.0, 60), k));
        in_time("card", &got, AT + 60, r, [Some(30), Some(120)]);
    }
    println!("jump: {worst:?}");
}

#[test]
fn table_a_pump_that_dies_at_idle() {
    let mut worst = [0; 2];
    for r in EVERY_WAY {
        for max in [89.0f32, 95.0, 100.0, 105.0] {
            // From far below, and from an idle that is warm already: that is no jump of 15 degrees.
            for low in [45.0, f64::from(max) - 13.0] {
                for over in [1, 40, 160, 400] {
                    // At the limit the chip slows down, and what little there is to do keeps one thread busy.
                    for slowed in [busy(3.0, 7.0), busy(6.0, 45.0), busy(7.0, 58.0)] {
                        let work = |s: i64| if s < AT + over { if s % 37 == 0 { busy(5.0, 55.0) } else { busy(2.0, 7.0) } } else { slowed };
                        let k = |s: i64| Known { limit: Some(limit(max)), work: work(s), ..Known::default() };
                        let got = play_as(r, &cfg(), AT + over + 900, |s| part(Kind::CpuHot, climb(s, AT, low, f64::from(max) - 0.5, over), k(s)));
                        in_time(&format!("{max} from {low} in {over} s, then {slowed:?}"), &got, AT + over, r, [Some(30), Some(180)]);
                        let t = told(&got, AT + over).map(|t| t.filter(|_| !r.misses && !r.pauses).unwrap_or(0));
                        worst = [worst[0].max(t[0]), worst[1].max(t[1])];
                    }
                }
            }
        }
    }
    println!("pump at idle: {worst:?}");
}

#[test]
fn table_a_pump_that_dies_in_the_middle_of_work() {
    let mut worst = [[0; 2]; 2];
    for r in EVERY_WAY {
        // Held at the limit from then on. The work wavers as a compile does.
        let work = |s: i64| busy([80.0, 72.0, 60.0, 79.0, 66.0][(s / 7 % 5) as usize], 92.0);
        let known = |s: i64| Known { limit: Some(limit(95.0)), work: work(s), ..Known::default() };
        for (i, (low, over, alarm)) in [(78.0, 60, Some(180)), (79.0, 20, Some(180)), (87.0, 60, None), (84.0, 300, None)].into_iter().enumerate() {
            // The compile began ten minutes before.
            let c = |s: i64| if s < 60 { 55.0 + jitter(s) } else { climb(s, AT, low, 95.0, over) };
            let k = |s: i64| if s < 60 { Known { work: busy(2.0, 6.0), ..known(s) } } else { known(s) };
            let got = play_as(r, &cfg(), AT + over + 1500, |s| part(Kind::CpuHot, c(s), k(s)));
            in_time(&format!("from {low} in {over} s"), &got, AT + over, r, [Some(30), alarm]);
            let t = told(&got, AT + over).map(|t| t.filter(|_| !r.misses && !r.pauses).unwrap_or(0));
            worst[i / 2] = [worst[i / 2][0].max(t[0]), worst[i / 2][1].max(t[1])];
        }
    }
    println!("pump under load: as a jump {:?}, otherwise {:?}", worst[0], worst[1]);
}

/// The version before: 85 and 95 (80 and 90, 70 and 80), each for thirty seconds.
fn before(r: Readings, secs: i64, kind: Kind, value: impl Fn(i64) -> f64) -> [Option<i64>; 2] {
    told(&play_as(r, &cfg(), secs, |s| part(kind, value(s), Known::default())), 0)
}

#[test]
fn table_a_chip_that_is_held_below_its_limit_is_told_as_before() {
    for r in EVERY_WAY {
        for (max, held) in [(105.0f32, 95.6), (100.0, 94.0), (95.0, 85.6), (95.0, 88.0), (110.0, 95.6)] {
            // Slowly, so that it is no jump, and with work all the time.
            let value = |s: i64| climb(s, 60, 70.0, held, 900);
            let known = Known { limit: Some(limit(max)), work: busy(80.0, 100.0), ..Known::default() };
            let got = play_as(r, &cfg(), 2400, |s| part(Kind::CpuHot, value(s), known));
            let old = before(r, 2400, Kind::CpuHot, value);
            let new = told(&got, 0);
            assert!(old[0].is_some() && new[0] <= old[0], "{max} held at {held}: {new:?}, before {old:?}");
            assert!(old[1].is_none() || new[1].is_some() && new[1] <= old[1], "{max} held at {held}: {new:?}, before {old:?}");
        }
    }
}

#[test]
fn table_cards() {
    let nvidia = Limit { max: 90.0, critical: Some(99.0), ..Limit::default() }.held_at(Some(84.0));
    for r in EVERY_WAY {
        // Held at 84 by its driver.
        let k = Known { limit: Some(nvidia), work: card(99.0, 300.0), ..Known::default() };
        let got = play_as(r, &cfg(), 600, |_| part(Kind::GpuHot, 84.0, k));
        in_time("held at 84", &got, 0, r, [Some(30), None]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].2, "It slows itself down to stay at about 84 °C. If this happens often, check for dust and that its fans are running.");
        // One that is set to hold itself at 75 never comes to 80.
        let cool = Known { limit: Some(nvidia.held_at(Some(75.0))), ..k };
        in_time("held at 75", &play_as(r, &cfg(), 600, |_| part(Kind::GpuHot, 75.0, cool)), 0, r, [Some(30), None]);
        // 96 °C.
        let got = play_as(r, &cfg(), 600, |_| part(Kind::GpuHot, 96.0, k));
        in_time("96", &got, 0, r, [Some(30), Some(30)]);
        // An AMD card that looks cool while its hottest spot, or its memory, holds it back.
        let spot = |name, value, max| Some(Spot { name, value, limit: Limit { max, critical: Some(max + 5.0), ..Limit::default() } });
        let amd = |s: i64, edge: f64, hot: f32, mem: f32| {
            let spots = [spot(HOT_SPOT, hot + jitter(s) as f32, 110.0), spot(CARD_MEMORY, mem + jitter(s) as f32, 100.0)];
            part(Kind::GpuHot, edge, Known { limit: Limit::new(Kind::GpuHot, Some(100.0), Some(105.0)), spots, ..k })
        };
        let got = play_as(r, &cfg(), 3000, |s| amd(s, 74.0, 109.2, 80.0));
        in_time("hottest spot", &got, 0, r, [Some(30), None]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].2, "The card's hottest spot is close to its limit of 110 °C, where the card slows itself down. Check for dust and that its fans are running.");
        in_time("memory", &play_as(r, &cfg(), 600, |s| amd(s, 74.0, 90.0, 99.0)), 0, r, [Some(30), None]);
        in_time("as before", &play_as(r, &cfg(), 600, |s| amd(s, 91.0, 109.2, 80.0)), 0, r, [Some(30), Some(30)]);
        in_time("critical", &play_as(r, &cfg(), 600, |s| amd(s, 74.0, 116.0, 80.0)), 0, r, [Some(30), Some(30)]);
        assert!(play_as(r, &cfg(), 3000, |s| amd(s, 74.0, 95.0, 90.0)).is_empty(), "both well below their limits");
    }
}

#[test]
fn table_drives_and_critical_heat() {
    for r in EVERY_WAY {
        for max in [57.0f32, 69.85, 81.85, 84.85] {
            let k = Known { limit: Limit::new(Kind::DriveHot, Some(max), Some(max + 3.0)), ..Known::default() };
            in_time(&format!("a drive at {max}"), &play_as(r, &cfg(), 300, |_| part(Kind::DriveHot, f64::from(max), k)), 0, r, [Some(30), Some(30)]);
        }
        let k = Known { limit: Limit::new(Kind::DriveHot, Some(69.85), None), ..Known::default() };
        assert!(play_as(r, &cfg(), 900, |_| part(Kind::DriveHot, 69.6, k)).is_empty(), "judged by the exact number, not by 70");
        // What the maker calls critical, or 3 degrees over the limit.
        for (kind, max, critical, value) in [(Kind::CpuHot, 95.0, None, 98.0), (Kind::CpuHot, 100.0, None, 103.0), (Kind::CpuHot, 89.0, None, 92.0), (Kind::GpuHot, 90.0, Some(92.0), 92.0), (Kind::GpuHot, 90.0, Some(99.0), 93.0)] {
            let k = Known { limit: Limit::new(kind, Some(max), critical), work: busy(100.0, 100.0), ..Known::default() };
            in_time(&format!("{value} of {max}"), &play_as(r, &cfg(), 300, |_| part(kind, value, k)), 0, r, [Some(30), Some(30)]);
        }
    }
}

#[test]
fn every_level_is_the_one_from_before() {
    // Whether its limit is known or not.
    let own = [Known::default(), Known { limit: Some(limit(100.0)), ..Known::default() }, Known { limit: Some(limit(105.0)), ..Known::default() }];
    for k in own {
        for (kind, notice, alarm) in [(Kind::CpuHot, 85.0, 95.0), (Kind::GpuHot, 80.0, 90.0), (Kind::DriveHot, 70.0, 80.0)] {
            let at = |v: f64| said(&play(5, &cfg(), |_| part(kind, v, k)));
            assert_eq!((at(notice - 0.1), at(notice), at(alarm - 0.1), at(alarm)), (vec![], vec![(30, Level::Notice)], vec![(30, Level::Notice)], vec![(30, Level::Alarm)]), "{kind:?} {k:?}");
        }
    }
    // A chip built for 89 never gets to 95.
    let at = |v: f64| said(&play(5, &cfg(), |_| part(Kind::CpuHot, v, Known { limit: Some(limit(89.0)), ..Known::default() })));
    assert_eq!((at(88.9), at(89.0)), (vec![(30, Level::Notice)], vec![(30, Level::Alarm)]));
    // And no drive is ever quieter than it was.
    let l = lines(Kind::DriveHot, &cfg().drive_temp, &Known { limit: Some(limit(84.85)), ..Known::default() });
    assert_eq!((l.notice, l.alarm), (70.0, 80.0));
}

/// A part as physics has it: it follows its work with a delay of `slow` seconds, on top of a quick jump of `quick`.
fn warmed(secs: i64, idle: f64, full: f64, quick: f64, slow: f64, load: impl Fn(i64) -> f64) -> Vec<f64> {
    let mut slow_part = 0.0;
    (0..secs)
        .map(|s| {
            let target = (full - idle) * load(s) / 100.0;
            slow_part += (target * (1.0 - quick) - slow_part) / slow;
            idle + target * quick + slow_part + jitter(s)
        })
        .collect()
}

#[test]
fn work_that_explains_the_heat_is_no_jump() {
    // Compiles are told by their level, as before, and nothing says that the cooling fails.
    for slow in [10.0, 90.0, 300.0] {
        let load = |s: i64| if s < 400 { 2.0 } else { 100.0 };
        let c = warmed(3600, 55.0, 91.0, 0.4, slow, load);
        let k = |s: i64| Known { limit: Some(limit(95.0)), work: if s < 400 { busy(2.0, 7.0) } else { busy(100.0, 100.0) }, ..Known::default() };
        let got = play(60, &cfg(), |s| part(Kind::CpuHot, c[s as usize], k(s)));
        assert!(got.len() == 1 && got[0].1 == Level::Notice && got[0].2.starts_with("If this happens often"), "{slow}: {got:?}");
    }
    // In a game one more busy thread among sixteen takes this processor from 76 to 94 degrees, again and again.
    let more = |s: i64| s % 700 > 400;
    let k = |s: i64| Known { limit: Some(limit(95.0)), work: if more(s) { busy(26.5 + jitter(s) as f32 * 4.0, 100.0) } else { busy(20.0 + jitter(s) as f32 * 4.0, 82.0) }, ..Known::default() };
    assert_eq!(said(&play(120, &cfg(), |s| part(Kind::CpuHot, if more(s) { 94.0 } else { 76.0 } + jitter(s), k(s)))).iter().map(|g| g.1).collect::<Vec<_>>(), [Level::Notice]);
    // Two hot programs one after the other: a browser on one thread, then a game on a few.
    let work = |s: i64| match s { 0..=399 => busy(3.0, 10.0), 400..=699 => busy(6.0, 95.0), _ => busy(24.0, 80.0) };
    let c = |s: i64| match s { 0..=399 => 60.0, 400..=699 => 76.0, _ => 91.0 } + jitter(s);
    let got = play(30, &cfg(), |s| part(Kind::CpuHot, c(s), Known { limit: Some(limit(95.0)), work: work(s), ..Known::default() }));
    assert_eq!(told(&got, 0)[1], None, "{got:?}");
}

#[test]
fn the_words_say_only_what_is_known() {
    let k = |work| Known { limit: Some(limit(95.0)), work, ..Known::default() };
    let text = |from: f64, over: i64, held: f64, work: Work, level: Level| {
        let got = play(60, &cfg(), |s| part(Kind::CpuHot, if s < AT { from } else { (from + (held - from) * ((s - AT) as f64 / over as f64)).min(held) }, k(work)));
        got.into_iter().rev().find(|g| g.1 == level).map(|g| g.2).unwrap_or_default()
    };
    let hard = busy(100.0, 100.0);
    assert_eq!(text(78.0, 60, 95.0, busy(60.0, 92.0), Level::Alarm), "It went up from 78 °C within three minutes without more work to do, so its cooling may not keep up. Check for dust and that its fan or pump is running.");
    assert_eq!(text(70.0, 900, 95.0, busy(2.0, 6.0), Level::Alarm), "It is at its limit of 95 °C with little to do, so its cooling cannot keep up. Check for dust and that its fan or pump is running.");
    assert_eq!(text(84.0, 300, 95.0, hard, Level::Alarm), "It is at its limit of 95 °C and slows itself down to stay there. Check for dust and that its fan or pump is running.");
    assert_eq!(text(80.0, 300, 88.0, hard, Level::Notice), "If this happens often, check for dust and that its fan or pump is running.");
    let nvme = Known { limit: Limit::new(Kind::DriveHot, Some(81.85), Some(84.85)), ..Known::default() };
    let drive = |v: f64| play(5, &cfg(), |_| part(Kind::DriveHot, v, nvme))[0].2.clone();
    assert_eq!(drive(74.0), "This drive is built for up to 82 °C. More air around it would help.");
    assert_eq!(drive(82.85), "That is hotter than the 82 °C it is built for. Give it a rest and check that air can reach it.");
    for bad in ["danger", "—", "%"] {
        assert!(!drive(74.0).contains(bad) && !drive(82.85).contains(bad));
    }
}

#[test]
fn a_sensor_that_reads_high_is_never_called_what_the_part_is_built_for() {
    use crate::sample::testutil::put;
    for (name, high) in [("AMD Ryzen 7 2700X Eight-Core Processor", true), ("AMD Ryzen Threadripper 1950X 16-Core Processor", true), ("AMD Ryzen 7 1800X Eight-Core Processor", true), ("AMD Ryzen 7 5800X 8-Core Processor", false)] {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "proc/cpuinfo", &format!("model name\t: {name}\n"));
        let l = cpu_limit(d.path()).unwrap();
        assert_eq!(l.reads_high, high, "{name}");
        let k = Known { limit: Some(l), ..Known::default() };
        assert_eq!(row(Kind::CpuHot, &cfg().cpu_temp, &[k]).text == "Automatic.", high, "{name}");
        for (value, level) in [(86.0, Level::Notice), (96.0, Level::Alarm), (99.0, Level::Alarm)] {
            let text = body(Kind::CpuHot, level, Why::Level, value, &cfg().cpu_temp, &k);
            assert!(!high || !text.contains("built for"), "{text}");
        }
    }
}

#[test]
fn an_evening_at_the_limit_is_a_few_messages() {
    for load in [100.0, 5.0] {
        for period in [2, 5, 12, 30, 60] {
            let wave = |s: i64| 90.0 + 5.0 * (s as f64 * std::f64::consts::TAU / (period * 60) as f64).sin();
            let got = play(180, &cfg(), |s| part(Kind::CpuHot, wave(s), Known { limit: Some(limit(95.0)), work: busy(load, load), ..Known::default() }));
            assert!(got.len() <= 6, "{load} {period}: {:?}", said(&got));
        }
    }
}

#[test]
fn the_same_mild_heat_is_told_every_four_hours_and_nothing_worse_waits_for_it() {
    // Twenty minutes of compiling at 90 °C in every hour, all day.
    let does = |work: Work| Known { limit: Some(limit(95.0)), work, ..Known::default() };
    let (hard, little) = (does(busy(100.0, 100.0)), does(busy(2.0, 6.0)));
    let day = |s: i64| if s % 3600 < 1200 { part(Kind::CpuHot, 90.0, hard) } else { part(Kind::CpuHot, 55.0, little) };
    let got = said(&play(12 * 60, &cfg(), day));
    assert_eq!(got, [(30, Level::Notice), (4 * 3600 + 30, Level::Notice), (8 * 3600 + 30, Level::Notice)]);
    // What comes in between is told as soon as ever: hotter, or hot with nothing to do.
    for at in [1, 2, 3].map(|h| h * 3600 + 1800) {
        let worse = |v: f64, k: Known| {
            let m = |s: i64| if s < at { day(s) } else { part(Kind::CpuHot, climb(s, at, 55.0, v, 60), k) };
            play(12 * 60, &cfg(), m).into_iter().find(|g| g.0 >= at).map(|g| (g.0 - at, g.1))
        };
        assert!(worse(96.0, hard).is_some_and(|(s, l)| s <= 95 && l == Level::Alarm), "{at}: {:?}", worse(96.0, hard));
        assert!(worse(90.0, little).is_some_and(|(s, _)| s <= 95), "{at}: {:?}", worse(90.0, little));
    }
    // It never stays unsaid: heat that does not go away is told again after the four hours at the latest.
    let got = said(&play(9 * 60, &cfg(), |s| if !(1200..=3000).contains(&s) { part(Kind::CpuHot, 90.0, hard) } else { part(Kind::CpuHot, 55.0, little) }));
    assert_eq!(got, [(30, Level::Notice), (4 * 3600 + 30, Level::Notice)]);
}

#[test]
fn heat_above_what_was_told_is_told_and_the_limit_is_named_only_when_it_is_there() {
    // A build at 86 °C in the morning; 70 minutes later a fan dies slowly in a game.
    let k = |w: Work| Known { limit: Some(limit(95.0)), work: w, ..Known::default() };
    let at = 1200 + 70 * 60;
    let m = |s: i64| match s { 0..=1199 => part(Kind::CpuHot, 86.0, k(busy(100.0, 100.0))), s if s < at => part(Kind::CpuHot, 55.0, k(busy(2.0, 6.0))), s => part(Kind::CpuHot, climb(s, at, 72.0, 93.6, 600), k(busy(30.0, 80.0))) };
    let got = play(300, &cfg(), m);
    assert!(got.len() == 2 && got[1].0 - at <= 540, "{got:?}");
    // The same for a card and a drive.
    for (kind, first, then) in [(Kind::GpuHot, 81.0, 88.0), (Kind::DriveHot, 71.0, 79.0)] {
        let got = play(300, &cfg(), |s| part(kind, match s { 0..=1199 => first, s if s < at => 50.0, _ => then }, Known::default()));
        assert_eq!(said(&got), [(30, Level::Notice), (at + 30, Level::Notice)], "{kind:?}");
    }
    // A moment above it is not that, nor is what it already got to while the message stood.
    let got = play(300, &cfg(), |s| part(Kind::CpuHot, match s { 0..=99 => 86.0, 100..=1199 => 93.0, s if s < at => 55.0, s if s % 600 < 20 => 94.5, _ => 92.0 }, k(busy(100.0, 100.0))));
    assert_eq!(said(&got)[..1], [(30, Level::Notice)]);
    assert!(got.len() == 1 || got[1].0 >= 4 * 3600, "{got:?}");
    // The owner's own level comes as often as ever.
    let mut a = cfg();
    a.cpu_temp = Threshold { notice: 75.0, own_notice: true, ..a.cpu_temp };
    let got = play(120, &a, |s| part(Kind::CpuHot, match s { 0..=1199 => 80.0, s if s < at => 55.0, _ => 80.0 }, k(busy(100.0, 100.0))));
    assert_eq!(said(&got), [(30, Level::Notice), (at + 30, Level::Notice)]);
    // The hottest spot was told; then the card itself gets hot.
    let spot = Spot { name: HOT_SPOT, value: 110.0, limit: Limit { max: 110.0, critical: Some(115.0), ..Limit::default() } };
    let k = Known { limit: Limit::new(Kind::GpuHot, Some(100.0), Some(105.0)), spots: [Some(spot), None], work: card(98.0, 290.0) };
    let got = play(60, &cfg(), |s| part(Kind::GpuHot, climb(s, 600, 74.0, 88.0, 400), k));
    assert!(got.len() == 2 && got[0].2.contains("is at its limit of 110 °C, so") && got[1].2.starts_with("If this happens often"), "{got:?}");
}

#[test]
fn a_game_that_went_on_after_a_sleep_is_no_failing_cooler() {
    // Awake again, cool from the sleep, and the game takes all of the card (and most of a thread) from the first reading.
    let secs = 1200;
    let known = |w: Work, max: f32| Known { limit: Some(limit(max)), work: w, ..Known::default() };
    let warm = |s: i64, to: f64| 45.0 + (to - 45.0) * (1.0 - (-(s as f64) / 60.0).exp()) + jitter(s);
    for r in EVERY_WAY {
        let got = play_as(r, &cfg(), secs, |s| part(Kind::GpuHot, warm(s, 84.0), known(card(98.0, 290.0), 95.0)));
        assert!(got.len() == 1 && got[0].1 == Level::Notice && !got[0].2.contains("keep up"), "{got:?}");
        let got = play_as(r, &cfg(), secs, |s| part(Kind::CpuHot, warm(s, 88.0), known(busy(30.0, 90.0), 95.0)));
        assert!(got.len() == 1 && got[0].1 == Level::Notice && !got[0].2.contains("keep up"), "{got:?}");
    }
}

#[test]
fn a_hot_spot_and_the_card_are_each_told_once_in_an_evening() {
    let spot = |v: f32| [Some(Spot { name: HOT_SPOT, value: v, limit: Limit { max: 110.0, critical: Some(115.0), ..Limit::default() } }), None];
    let k = |v: f32, w: Work| Known { limit: Limit::new(Kind::GpuHot, Some(100.0), Some(105.0)), spots: spot(v), work: w };
    // Games of half an hour with half an hour between them, the spot at its limit and the card at 84.
    let evening = |s: i64| if s % 3600 < 1800 { part(Kind::GpuHot, climb(s % 3600, 0, 60.0, 84.0, 300), k(109.0, card(98.0, 290.0))) } else { part(Kind::GpuHot, 50.0, k(55.0, card(3.0, 30.0))) };
    let got = play(225, &cfg(), evening);
    assert!(got.len() == 2 && got.iter().filter(|g| g.2.contains("hottest spot")).count() == 1, "{got:?}");
    assert!(play(7 * 60, &cfg(), evening).len() <= 4);
    // The spot was told and has cooled below its limit by the time the card itself gets hot, at once or 70 minutes later.
    let load = card(98.0, 290.0);
    let got = play(400, &cfg(), |s| if s < 600 { part(Kind::GpuHot, 77.0 + jitter(s), k(109.0, load)) } else { part(Kind::GpuHot, climb(s, 600, 77.0, 86.0, 300), k(106.0, load)) });
    assert!(got.len() == 2 && got[1].0 < 960, "{got:?}");
    let got = play(400, &cfg(), |s| match s { 0..=599 => part(Kind::GpuHot, 77.0, k(109.0, load)), 600..=4799 => part(Kind::GpuHot, 50.0, k(55.0, card(3.0, 30.0))), _ => part(Kind::GpuHot, 82.0, k(100.0, load)) });
    assert_eq!(said(&got), [(30, Level::Notice), (4830, Level::Notice)]);
    // A spot that swings around its critical heat: no mild message after each "not good".
    let got = play(360, &cfg(), |s| part(Kind::GpuHot, 84.0, k(if s % 1200 < 300 { 116.0 } else { 100.0 }, card(98.0, 290.0))));
    assert!(got.iter().filter(|g| g.1 == Level::Notice).count() <= 2, "{got:?}");
}

#[test]
fn a_sleep_and_a_clock_set_back_prove_nothing() {
    let k = Known { limit: Some(limit(95.0)), work: busy(3.0, 5.0), ..Known::default() };
    let hot = [part(Kind::CpuHot, 95.0, k)];
    let mut e = Engine::new();
    assert!(e.step(0, &hot, &cfg()).is_empty() && e.step(3_600_000, &hot, &cfg()).is_empty(), "an hour asleep is not an hour at the limit");
    // The clock goes back a day: counted afresh, and told.
    let got: Vec<i64> = (0..=60).map(|i| i * 5).filter(|s| !e.step((s - 86_400) * 1000, &hot, &cfg()).is_empty()).collect();
    assert_eq!(got.first(), Some(&30));
}

#[test]
fn a_level_the_owner_chose_is_kept_and_leaves_the_other_automatic() {
    let mut a = cfg();
    let k = Known { limit: Some(limit(95.0)), work: busy(100.0, 100.0), ..Known::default() };
    let at = |a: &AlertConfig, v: f64| said(&play(5, a, |_| part(Kind::CpuHot, v, k)));
    a.cpu_temp = Threshold { notice: 80.0, own_notice: true, ..a.cpu_temp };
    assert_eq!(at(&a, 81.0), [(30, Level::Notice)]);
    assert_eq!((at(&a, 94.9), at(&a, 95.0)), (vec![(30, Level::Notice)], vec![(30, Level::Alarm)]), "\"not good\" still follows the part");
    // The version before saved a changed number without a mark.
    a.cpu_temp = Threshold { notice: 80.0, ..cfg().cpu_temp };
    assert_eq!(at(&a, 81.0), [(30, Level::Notice)]);
    // The same number as the default one, but chosen.
    a.cpu_temp = Threshold { own_notice: true, ..cfg().cpu_temp };
    let got = play(5, &a, |_| part(Kind::CpuHot, 88.0, k));
    assert_eq!(got[0].2, "You asked to be told from 85 °C. This processor is built for up to 95 °C.");
    // A jump is not news to someone who asked to be told from 105 only.
    a.cpu_temp = Threshold { alarm: 105.0, own_alarm: true, ..cfg().cpu_temp };
    let got = play(30, &a, |s| part(Kind::CpuHot, climb(s, AT, 60.0, 95.0, 30), k));
    assert_eq!(said(&got).iter().map(|g| g.1).collect::<Vec<_>>(), [Level::Notice]);
    a.cpu_temp.enabled = false;
    assert_eq!(at(&a, 99.0), []);
}

#[test]
fn the_window_shows_the_levels_in_use_and_where_they_come_from() {
    let mut a = cfg();
    let k = |max: f32| Known { limit: Some(limit(max)), ..Known::default() };
    let cpu = |a: &AlertConfig| {
        let r = row(Kind::CpuHot, &a.cpu_temp, &[k(95.0)]);
        (r.notice, r.alarm, r.automatic, r.text)
    };
    assert_eq!(cpu(&a), (85.0, 95.0, true, "Automatic: this processor is built for up to 95 °C.".into()));
    let r = row(Kind::CpuHot, &a.cpu_temp, &[Known::default()]);
    assert_eq!((r.notice, r.alarm, r.text.as_str()), (85.0, 95.0, "Automatic: how hot this processor may get is not known."));
    assert_eq!(row(Kind::GpuHot, &a.gpu_temp, &[k(90.0), k(95.0)]).text, "Automatic: each graphics card by its own limit, 90 to 95 °C.");
    let r = row(Kind::DriveHot, &a.drive_temp, &[k(81.85), k(81.85)]);
    assert_eq!((r.notice, r.alarm, r.text.as_str()), (70.0, 80.0, "Automatic: your drives are built for up to 82 °C."));
    assert_eq!(row(Kind::DriveHot, &a.drive_temp, &[k(81.85), Known::default()]).text, "Automatic: each drive by its own limit where it is known (up to 82 °C).");
    assert_eq!(row(Kind::DriveHot, &a.drive_temp, &[]).text, "");
    a.cpu_temp.notice = 80.0;
    assert_eq!(cpu(&a), (80.0, 95.0, false, "\"Worth a look\" is set by you, \"Not good\" is automatic.".into()));
    a.cpu_temp.alarm = 90.0;
    assert_eq!(cpu(&a), (80.0, 90.0, false, "Set by you. This processor is built for up to 95 °C.".into()));
}

/// The test computer, with drives that name their limits.
fn computer(root: &Path) -> (Arc<Book>, crate::sample::Collector) {
    use crate::sample::testutil::{copy_tree, fixture};
    copy_tree(&fixture("sysroot-desktop"), root);
    for h in crate::sample::hwmon::hwmons(root).into_iter().filter(|h| h.name == "nvme") {
        std::fs::write(h.dir.join("temp1_max"), "81850\n").unwrap();
        std::fs::write(h.dir.join("temp1_crit"), "84850\n").unwrap();
    }
    let book = Arc::new(Book::default());
    book.set_cpu(cpu_limit(root));
    let gpus: Vec<Box<dyn crate::sample::gpu::GpuSource>> = vec![Box::new(crate::sample::gpu::AmdSysfsSource::new(root.to_path_buf()))];
    (book.clone(), crate::sample::Collector::new(root.to_path_buf(), gpus).with_heat(book))
}

#[test]
fn the_limits_are_read_where_the_temperatures_are() {
    let d = tempfile::tempdir().unwrap();
    let (book, mut c) = computer(d.path());
    let s = c.collect(1_000_000);
    assert_eq!(book.cpu(), Some(limit(95.0)), "by its name: its sensor names none");
    let mut m = crate::alerts::metrics(&s);
    book.fill(&mut m, &s);
    let known = |k: Kind| m.iter().find(|x| x.kind == k).map(|x| x.known.limit);
    assert_eq!(known(Kind::CpuHot), Some(Some(limit(95.0))));
    assert_eq!(known(Kind::GpuHot), Some(Some(limit(95.0))), "built into the processor and without a limit of its own");
    assert_eq!(known(Kind::DriveHot), Some(Some(Limit { critical: Some(84.85), ..limit(81.85) })));
    assert_eq!(known(Kind::DiskFull), Some(None));
    assert!(m.iter().any(|x| x.kind == Kind::CpuHot && x.known.work.busiest.is_some()));
    let r = rows(&book, Some(&s), &cfg(), &[]);
    assert_eq!((r.cpu_temp.notice, r.gpu_temp.notice, r.drive_temp.notice), (85.0, 80.0, 70.0));
    let a = in_use_now(&book, Some(&s), &cfg());
    assert_eq!((a.cpu_temp.notice, a.gpu_temp.notice, a.disk.notice), (85.0, 80.0, 90.0));
    // Nothing read yet: what the processor is built for is known, the rest is not there.
    let r = rows(&book, None, &cfg(), &[]);
    assert_eq!((r.cpu_temp.text.as_str(), r.gpu_temp.text.as_str(), r.drive_temp.text.as_str()), ("Automatic: this processor is built for up to 95 °C.", "", ""));
}

#[test]
fn the_window_is_told_which_heat_alerts_hold_and_judges_nothing_itself() {
    let d = tempfile::tempdir().unwrap();
    let (book, mut c) = computer(d.path());
    let s = c.collect(1_000_000);
    let card = s.gpus[0].name.clone();
    let on = |kind, level, subject: &str| crate::alerts::ActiveAlert { kind, level, subject: subject.into(), value: 90.0 };
    let now = |a: &[crate::alerts::ActiveAlert]| rows(&book, Some(&s), &cfg(), a).now;
    assert_eq!(now(&[]), Now::default());
    assert_eq!(now(&[on(Kind::DiskFull, Level::Alarm, "/")]), Now::default(), "no heat");
    assert_eq!(now(&[on(Kind::CpuHot, Level::Notice, "Processor"), on(Kind::GpuHot, Level::Alarm, &card)]), Now { cpu: Some(Level::Notice), gpu: Some(Level::Alarm), worst: Some(Level::Alarm) });
    // A second card and a drive have no chip on the Overview; the rim shows them.
    assert_eq!(now(&[on(Kind::GpuHot, Level::Notice, "Another card"), on(Kind::DriveHot, Level::Alarm, "Same SSD (sda)")]), Now { worst: Some(Level::Alarm), ..Now::default() });
    assert_eq!(now(&[on(Kind::GpuHot, Level::Notice, &format!("{card} #2"))]).gpu, Some(Level::Notice));
}

#[test]
fn a_part_that_named_no_limit_is_asked_again_once_a_minute_until_it_does() {
    let d = tempfile::tempdir().unwrap();
    let (_, mut c) = computer(d.path());
    let s = c.collect(1_000_000);
    let book = Book::default();
    let drive = crate::alerts::drive_subject(s.drives.iter().find(|d| d.temp_c.is_some()).unwrap());
    let asked = std::cell::Cell::new(0);
    let learn = |secs: i64, answer: Option<Limit>| {
        let now = crate::sample::Sample { t_ms: 1_000_000 + secs * 1000, ..s.clone() };
        asked.set(0);
        book.learn(&now, |_| CardHeat { limit: answer, spots: vec![] }, |_| {
            asked.set(asked.get() + 1);
            answer
        });
        asked.get() > 0
    };
    assert!(learn(0, None) && !learn(30, Some(limit(81.85))) && book.known_drive(&drive).limit.is_none());
    assert!(learn(60, Some(limit(81.85))) && book.known_drive(&drive).limit == Some(limit(81.85)));
    assert!(!learn(600, None) && book.known_drive(&drive).limit == Some(limit(81.85)), "once known it stays");
}

#[test]
fn a_sensor_that_names_its_critical_heat_comes_before_the_list() {
    use crate::sample::testutil::put;
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "sys/class/hwmon/hwmon0/name", "coretemp\n");
    put(d.path(), "sys/class/hwmon/hwmon0/temp1_input", "50000\n");
    put(d.path(), "sys/class/hwmon/hwmon0/temp1_max", "80000\n");
    put(d.path(), "sys/class/hwmon/hwmon0/temp1_crit", "100000\n");
    assert_eq!(cpu_limit(d.path()), Some(limit(100.0)));
    // A mainboard's sensor beside it says nothing about the processor.
    put(d.path(), "sys/class/hwmon/hwmon1/name", "nct6799\n");
    put(d.path(), "sys/class/hwmon/hwmon1/temp1_input", "40000\n");
    put(d.path(), "sys/class/hwmon/hwmon1/temp1_crit", "110000\n");
    assert_eq!(cpu_limit(d.path()), Some(limit(100.0)));
    std::fs::remove_dir_all(d.path().join("sys/class/hwmon/hwmon0")).unwrap();
    assert_eq!(cpu_limit(d.path()), None);
}

#[test]
fn not_good_never_starts_below_worth_a_look() {
    let d = crate::config::AlertConfig::default().cpu_temp;
    let known = Known { limit: Some(limit(95.0)), ..Known::default() };
    // Only "not good" chosen, under where "worth a look" would start by itself: that one gives way downwards.
    let l = lines(Kind::CpuHot, &Threshold { alarm: 70.0, own_alarm: true, ..d.clone() }, &known);
    assert_eq!((l.notice, l.alarm), (70.0, 70.0));
    // Only "worth a look" chosen, over where "not good" starts: that one is not made quieter for it.
    let l = lines(Kind::CpuHot, &Threshold { notice: 110.0, own_notice: true, ..d }, &known);
    assert_eq!((l.notice, l.alarm), (95.0, 95.0), "too hot is still told at the part's own limit");
}
