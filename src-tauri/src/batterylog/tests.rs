use super::*;

const DAY: i64 = 86_400;
const T0: i64 = 1_800_000_000 - 1_800_000_000 % DAY; // midnight UTC
const UTC: fn(i64) -> i64 = |_| 0;

fn pt(t: i64, pct: u8) -> Pt {
    Pt(t, pct, false)
}

/// A log that drains `per_day` points a day from `from` for `days` days, a point every 6 hours.
fn drain(start: i64, from: u8, per_day: f32, days: f32) -> Vec<Pt> {
    let n = (days * 4.0) as i64;
    (0..=n).map(|i| pt(start + i * 6 * 3600, (from as f32 - per_day * i as f32 / 4.0).max(0.0).round() as u8)).collect()
}

/// Drain, charge (levels rising over a few points to full), drain again... `spans` lists the days of each drain.
fn cycles_log(spans: &[f32]) -> Vec<Pt> {
    cycles_log_to(spans, 100)
}

/// The same, with charges that stop at `top` per cent.
fn cycles_log_to(spans: &[f32], top: u8) -> Vec<Pt> {
    let mut v = Vec::new();
    let mut t = T0;
    for days in spans {
        // from 100 down to 20 over `days`
        let per_day = (top as f32 - 20.0) / days;
        let d = drain(t, top, per_day, *days);
        t = d.last().unwrap().0;
        v.extend(d);
        // the charge: 20, 55, 90, 100 over three hours
        for (i, lvl) in [top / 3, (top as u16 * 2 / 3) as u8, (top as u16 * 9 / 10) as u8, top].iter().enumerate() {
            v.push(Pt(t + (i as i64 + 1) * 3600, *lvl, true));
        }
        t += 5 * 3600;
    }
    v
}

#[test]
fn a_point_is_written_for_a_change_of_two_points_or_after_thirty_minutes() {
    let mut d = Data::default();
    assert!(d.observe(T0, "hidpp_battery_0", "Example Mouse", 67, false), "the first reading");
    assert!(!d.observe(T0 + 60, "hidpp_battery_0", "Example Mouse", 66, false), "one point is noise");
    assert!(d.observe(T0 + 120, "hidpp_battery_0", "Example Mouse", 65, false), "two points from the last written");
    assert!(!d.observe(T0 + 120 + EVERY_S - 1, "hidpp_battery_0", "Example Mouse", 65, false));
    assert!(d.observe(T0 + 120 + EVERY_S, "hidpp_battery_0", "Example Mouse", 65, false), "thirty minutes");
    assert!(!d.observe(T0 + 100, "hidpp_battery_0", "Example Mouse", 40, false), "a clock that went back writes nothing");
    assert_eq!(d.devices[0].points.len(), 3);
    assert_eq!(d.devices[0].last_seen, T0 + 100, "but it was seen");
    assert!(!d.observe(T0 + 9000, "", "x", 50, false) && !d.observe(T0 + 9000, "k", "x", 101, false));
}

#[test]
fn names_are_cut_and_cleaned_and_keys_have_no_odd_characters() {
    let mut d = Data::default();
    d.observe(T0, "../etc/hid pp\u{7}", "Mouse\u{7}\n with a very long name that goes on and on and on and on and on and on and on and on", 50, false);
    assert_eq!(d.devices[0].key, "..etchidpp", "only plain characters are kept");
    assert!(d.devices[0].label.chars().count() <= 64 && !d.devices[0].label.chars().any(char::is_control));
}

#[test]
fn a_rise_of_twenty_points_is_a_charge_and_smaller_rises_are_not() {
    let (cs, start) = charges(&cycles_log(&[30.0, 25.0]));
    assert_eq!(cs.len(), 2);
    assert_eq!((cs[0].from_pct, cs[0].to_pct), (20, 100));
    assert!(cs[0].to_s > cs[0].from_s && cs[1].from_s > cs[0].to_s);
    let log = cycles_log(&[30.0, 25.0]);
    assert_eq!(despike(&log)[start].1, 100, "the current discharge begins at the last peak");
    // a rise of 19 points is not a charge
    let small = vec![pt(T0, 50), pt(T0 + 3600, 40), pt(T0 + 7200, 59), pt(T0 + 10800, 30)];
    assert!(charges(&small).0.is_empty());
    assert!(charges(&[]).0.is_empty());
    // a jump while the device was not seen (30 to 100 across a gap) is a charge too
    let gap = vec![pt(T0, 40), pt(T0 + 3600, 30), pt(T0 + 5 * DAY, 100), pt(T0 + 5 * DAY + 3600, 99)];
    assert_eq!(charges(&gap).0.len(), 1);
}

#[test]
fn days_per_charge_is_the_median_of_full_spans_and_needs_two() {
    let log = cycles_log(&[30.0]);
    assert_eq!(days_per_charge(&log), (None, 0), "one charge makes no span at all");
    let two = cycles_log(&[30.0, 26.0, 28.0]);
    let (days, n) = days_per_charge(&two);
    assert_eq!(n, 2, "three discharges, the last one not finished: two spans between charges");
    assert!((days.unwrap() - 27.0).abs() < 1.0, "the median of 26 and 28: {days:?}");
    assert_eq!(days_per_charge(&[]), (None, 0));
}

#[test]
fn a_span_that_started_half_empty_or_has_a_hole_is_not_counted() {
    // a charge that only reached 70 starts no full span
    let half = cycles_log_to(&[10.0, 10.0, 10.0], 70);
    assert!(days_per_charge(&half).1 < 2, "{:?}", days_per_charge(&half));
    // a hole of four days inside a span
    let mut hole = cycles_log(&[10.0, 10.0, 10.0]);
    let i = hole.iter().position(|p| p.0 > T0 + 14 * DAY).unwrap();
    for p in &mut hole[i..] {
        p.0 += 4 * DAY;
    }
    let (_, n) = days_per_charge(&hole);
    assert!(n <= 1, "{n}");
}

#[test]
fn the_projection_is_the_time_the_level_reaches_ten_at_the_recent_pace() {
    // 6 points a day from 70, two days of points: 58 now; (58-10)/6 = 8 days more
    let log = drain(T0, 70, 6.0, 2.0);
    let now = log.last().unwrap().0 + 600;
    let p = project(&log, now, true).unwrap();
    assert!((p.per_day - 6.0).abs() < 0.3, "{}", p.per_day);
    let days = (p.t_low_s - now) as f32 / DAY as f32;
    assert!((days - 8.0).abs() < 0.6, "{days}");
}

#[test]
fn nothing_is_projected_for_a_thin_log_a_gone_device_a_charging_one_or_no_drain() {
    let log = drain(T0, 70, 6.0, 2.0);
    let now = log.last().unwrap().0 + 600;
    assert!(project(&log, now, false).is_none(), "gone");
    assert!(project(&log, now + GONE_AFTER_S + 1, true).is_none(), "not read for an hour");
    assert!(project(&log[..4], log[3].0 + 60, true).is_none(), "four points");
    assert!(project(&drain(T0, 70, 6.0, 0.4), T0 + 10 * 3600, true).is_none(), "under twelve hours");
    assert!(project(&drain(T0, 70, 0.5, 2.0), now, true).is_none(), "a drop under three points");
    assert!(project(&drain(T0, 70, 0.2, 40.0), T0 + 40 * DAY + 600, true).is_none(), "no measurable drain");
    let mut charging = log.clone();
    charging.last_mut().unwrap().2 = true;
    assert!(project(&charging, now, true).is_none());
    assert!(project(&[], now, true).is_none());
    // a charge resets the slope: after it, with two points, nothing
    let mut after = cycles_log(&[20.0]);
    let t = after.last().unwrap().0;
    after.push(pt(t + 3600, 99));
    assert!(project(&after, t + 4000, true).is_none());
}

#[test]
fn the_slope_is_taken_from_the_current_discharge_only() {
    // a slow first life, a charge, then a fast drain: the projection follows the fast one
    let mut log = cycles_log(&[60.0]);
    let t = log.last().unwrap().0;
    log.extend(drain(t + 3600, 100, 10.0, 3.0));
    let now = log.last().unwrap().0 + 600;
    let p = project(&log, now, true).unwrap();
    assert!((p.per_day - 10.0).abs() < 0.8, "{}", p.per_day);
}

#[test]
fn an_overdue_projection_is_now_not_the_past() {
    let log = drain(T0, 30, 10.0, 2.0); // 10 now, draining 10 a day
    let last = log.last().unwrap();
    assert!(last.1 <= 12);
    let p = project(&log, last.0 + 600, true).unwrap();
    assert!(p.t_low_s >= last.0 + 600);
}

fn device(points: Vec<Pt>, last_seen: i64) -> Device {
    Device { key: "hidpp_battery_0".into(), label: "Example Mouse".into(), points, last_seen, fired: None }
}

/// A device at 30 % now, losing 20 points a day: it reaches 10 in one day.
fn low_device(now: i64) -> Device {
    let start = now - 2 * DAY;
    let log: Vec<Pt> = (0..=8).map(|i| pt(start + i * 6 * 3600, (70.0 - 20.0 * (i as f32) / 4.0).round() as u8)).collect();
    // 70 down to 30 over two days
    device(log, now - 60)
}

#[test]
fn the_evening_card_needs_after_six_pm_and_ten_per_cent_before_tomorrow_noon() {
    let evening = T0 + 20 * 3600; // 20:00 UTC
    let d = low_device(evening);
    // 30 % now, 20 a day: 1 day to reach 10, i.e. tomorrow 20:00: after noon. Not yet.
    assert!(evening_candidates(std::slice::from_ref(&d), evening, &UTC).is_empty());
    // faster: 30 points a day (reaches 10 in 16 hours, i.e. tomorrow 12:00 or earlier)
    let start = evening - 2 * DAY;
    let fast: Vec<Pt> = (0..=8).map(|i| pt(start + i * 6 * 3600, (90.0 - 30.0 * (i as f32) / 4.0).round() as u8)).collect();
    let f = device(fast, evening - 60);
    let got = evening_candidates(std::slice::from_ref(&f), evening, &UTC);
    assert_eq!(got.len(), 1, "{:?}", project(&f.points, evening, true));
    assert_eq!((got[0].level, got[0].label.as_str()), (30, "Example Mouse"));
    assert!(got[0].t_low_s <= T0 + DAY + 12 * 3600);
    // at 17:59 it is too early, at 18:00 it speaks
    let at = |h: i64, m: i64| T0 + h * 3600 + m * 60;
    let early = device(f.points.iter().map(|p| Pt(p.0 - (evening - at(17, 59)), p.1, p.2)).collect(), at(17, 59) - 60);
    assert!(evening_candidates(&[early], at(17, 59), &UTC).is_empty());
    let six = device(f.points.iter().map(|p| Pt(p.0 - (evening - at(18, 0)), p.1, p.2)).collect(), at(18, 0) - 60);
    assert_eq!(evening_candidates(&[six], at(18, 0), &UTC).len(), 1);
}

#[test]
fn a_device_already_at_ten_or_gone_or_slow_gets_no_evening_card() {
    let evening = T0 + 20 * 3600;
    let start = evening - 2 * DAY;
    let at_ten: Vec<Pt> = (0..=8).map(|i| pt(start + i * 6 * 3600, (50.0 - 20.0 * (i as f32) / 4.0).round() as u8)).collect();
    assert_eq!(at_ten.last().unwrap().1, 10);
    assert!(evening_candidates(&[device(at_ten, evening - 60)], evening, &UTC).is_empty(), "the low-battery warning covers 10 per cent");
    let fast: Vec<Pt> = (0..=8).map(|i| pt(start + i * 6 * 3600, (90.0 - 30.0 * (i as f32) / 4.0).round() as u8)).collect();
    assert!(evening_candidates(&[device(fast, evening - 2 * 3600)], evening, &UTC).is_empty(), "not read for two hours: gone");
    assert!(evening_candidates(&[low_device(evening)], evening, &UTC).is_empty());
}

#[test]
fn the_zone_decides_what_evening_is() {
    let utc_evening = T0 + 20 * 3600;
    let start = utc_evening - 2 * DAY;
    let fast: Vec<Pt> = (0..=8).map(|i| pt(start + i * 6 * 3600, (90.0 - 30.0 * (i as f32) / 4.0).round() as u8)).collect();
    let d = device(fast, utc_evening - 60);
    let plus8 = |_: i64| 8 * 3600; // 04:00 local the next morning
    assert!(evening_candidates(std::slice::from_ref(&d), utc_evening, &plus8).is_empty());
    let minus3 = |_: i64| -3 * 3600; // 17:00 local
    assert!(evening_candidates(&[d], utc_evening, &minus3).is_empty());
}

/// A device draining 30 points a day, 30 % now at `evening`.
fn fast_device(evening: i64) -> Device {
    let start = evening - 2 * DAY;
    let fast: Vec<Pt> = (0..=8).map(|i| pt(start + i * 6 * 3600, (90.0 - 30.0 * (i as f32) / 4.0).round() as u8)).collect();
    device(fast, evening - 60)
}

/// The same device read again at `t` (keeps its points, moves "seen"): what a running Lunaris does.
fn seen_at(mut d: Device, t: i64) -> Device {
    d.last_seen = t;
    d
}

#[test]
fn a_card_that_has_spoken_stays_until_tomorrow_noon_whatever_the_hour_and_speaks_once_per_cycle() {
    let evening = T0 + 20 * 3600; // 20:00 UTC, injected zone: no wall clock anywhere
    let mut devs = vec![fast_device(evening)];
    let (c, marked) = evening_cards(&mut devs, evening, &UTC);
    assert_eq!((c.len(), marked), (1, true), "first time: it speaks");
    assert!(devs[0].fired.is_some());
    let again = |devs: &mut Vec<Device>, t: i64| {
        devs[0] = seen_at(devs[0].clone(), t);
        // the log keeps draining: add readings so the device is "read now" and the pace holds
        let last = *devs[0].points.last().unwrap();
        if t - last.0 >= EVERY_S {
            let lvl = (last.1 as f32 - 30.0 * (t - last.0) as f32 / DAY as f32).max(11.0) as u8;
            devs[0].points.push(Pt(t, lvl, false));
        }
        evening_cards(devs, t, &UTC)
    };
    assert_eq!(again(&mut devs, evening + 3600).0.len(), 1, "21:00");
    assert_eq!(again(&mut devs, T0 + DAY + 7 * 3600).0.len(), 1, "07:00 the next morning: the 18:00 test no longer applies");
    assert_eq!(again(&mut devs, T0 + DAY + 11 * 3600 + 3000).0.len(), 1, "11:50");
    assert!(again(&mut devs, T0 + DAY + 12 * 3600).0.is_empty(), "at noon it is over");
    // the evening after, the same cycle does not speak again
    assert!(again(&mut devs, T0 + 2 * DAY + 20 * 3600).0.is_empty(), "once per cycle");
}

#[test]
fn a_charge_ends_the_card_and_the_next_cycle_may_speak_again() {
    let evening = T0 + 20 * 3600;
    let mut devs = vec![fast_device(evening)];
    assert_eq!(evening_cards(&mut devs, evening, &UTC).0.len(), 1);
    // charged overnight: levels rise from 20 to 100 and it is read again
    let t = evening + 3 * 3600;
    for (i, l) in [30u8, 60, 90, 100].iter().enumerate() {
        devs[0].points.push(Pt(t + i as i64 * 3600, *l, true));
    }
    devs[0].points.push(Pt(t + 5 * 3600, 99, false));
    devs[0].last_seen = t + 5 * 3600;
    assert!(evening_cards(&mut devs, t + 5 * 3600, &UTC).0.is_empty(), "full and charged: nothing to say");
}

#[test]
fn a_fired_card_goes_when_the_device_goes_or_gets_low_but_a_new_one_needs_the_evening() {
    let evening = T0 + 20 * 3600;
    let mut devs = vec![fast_device(evening)];
    evening_cards(&mut devs, evening, &UTC);
    devs[0].last_seen = evening - 7200;
    assert!(evening_cards(&mut devs, evening + 3 * 3600, &UTC).0.is_empty(), "not read for hours: gone");
    // a morning device that was never announced does not start a card at 07:00
    let morning = T0 + DAY + 7 * 3600;
    let mut fresh = vec![fast_device(morning)];
    assert!(evening_cards(&mut fresh, morning, &UTC).0.is_empty());
    assert!(fresh[0].fired.is_none());
}

#[test]
fn tomorrow_noon_is_wall_clock_noon_when_the_clocks_change_that_night() {
    // clocks go forward at 02:00 local on day 11 (+1 h to +2 h)
    let change = 11 * DAY + 3600; // 02:00 local (+1 h) = 01:00 UTC
    let off = move |t: i64| if t < change { 3600 } else { 7200 };
    let evening = 10 * DAY + 19 * 3600 - 3600; // 19:00 local on day 10
    let noon = noon_after(evening, &off);
    assert_eq!((noon + off(noon)).rem_euclid(DAY), 12 * 3600, "12:00 on the wall clock");
    assert_eq!(noon, 11 * DAY + 12 * 3600 - 7200);
    assert_ne!(noon, evening + 17 * 3600, "not an absolute 17 hours after 19:00");
}

#[test]
fn a_device_is_known_by_an_opaque_id_and_no_address_reaches_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(FILE);
    let log = BatteryLog::open(f.clone(), T0);
    let sample_name = "hid-AA:BB:CC:DD:EE:FF-battery";
    {
        let mut g = log.lock();
        assert!(g.observe_named(T0, sample_name, "Example Mouse", 80, false));
        assert!(g.observe_named(T0 + 4000, sample_name, "Example Mouse", 70, false));
    }
    log.dirty.store(true, std::sync::atomic::Ordering::Relaxed);
    log.flush(T0 + 5000);
    let text = std::fs::read_to_string(&f).unwrap();
    for bad in ["AA:BB", "hid-", "battery\"", "FF"] {
        assert!(!text.to_uppercase().contains(&bad.to_uppercase()) || bad == "FF" && !text.contains("AA:"), "{bad} in {text}");
    }
    assert!(!text.contains("AA:BB:CC") && !text.contains("hid-AA"));
    let rows = log.rows(T0 + 5000);
    assert_eq!(rows.len(), 1);
    assert!(is_opaque(&rows[0].key), "{}", rows[0].key);
    assert!(!rows[0].key.contains(':') && !rows[0].key.contains("hid"));
    // the same name gives the same id, another install (another salt) a different one
    let id = rows[0].key.clone();
    assert_eq!(log.lock().id_for(sample_name), id);
    let other = Data { salt: "another-install-salt-0123456789".into(), ..Default::default() };
    assert_ne!(other.id_for(sample_name), id);
    // after a restart the history is still found under the same id, and a reading adds to it
    let again = BatteryLog::open(f.clone(), T0 + 6000);
    again.lock().observe_named(T0 + 6000, sample_name, "Example Mouse", 60, false);
    assert_eq!(again.rows(T0 + 6000).len(), 1);
    assert_eq!(again.lock().devices[0].points.len(), 3);
    assert_eq!(again.history(&id, T0 + 6000).unwrap().row.key, id);
}

#[test]
fn an_old_file_keyed_by_system_names_is_migrated_when_it_is_read() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(FILE);
    let old = r#"{"devices":[{"key":"hid-AA:BB:CC:DD:EE:FF-battery","label":"Example Mouse","points":[[1799999000,80,false],[1799999900,70,false]],"last_seen":1799999900,"fired":null},{"key":"hidpp_battery_0","label":"Keyboard","points":[[1799999500,50,false]],"last_seen":1799999500}]}"#;
    std::fs::write(&f, old).unwrap();
    let d = load(&f, 1_800_000_000);
    assert_eq!(d.devices.len(), 2);
    assert!(d.devices.iter().all(|x| is_opaque(&x.key)), "{:?}", d.devices.iter().map(|x| &x.key).collect::<Vec<_>>());
    assert!(d.salt.len() >= 16);
    let log = BatteryLog::open(f.clone(), 1_800_000_000);
    log.flush(1_800_000_001);
    let text = std::fs::read_to_string(&f).unwrap();
    assert!(!text.contains("AA:BB") && !text.contains("hidpp_battery_0"), "{text}");
    assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(log.lock().devices.iter().map(|x| x.points.len()).sum::<usize>(), 3, "the points came along");
    // reading the migrated file again changes nothing
    assert_eq!(load(&f, 1_800_000_002).devices.iter().map(|x| x.key.clone()).collect::<Vec<_>>(), log.lock().devices.iter().map(|x| x.key.clone()).collect::<Vec<_>>());
}

#[test]
fn a_one_point_dip_does_not_split_a_charge_and_a_lone_glitch_is_ignored() {
    let slow = vec![pt(T0, 30), pt(T0 + 600, 20), pt(T0 + 1200, 40), pt(T0 + 1800, 39), pt(T0 + 2400, 60), pt(T0 + 3000, 59), pt(T0 + 3600, 85), pt(T0 + 4200, 100), pt(T0 + 4800, 99)];
    let (cs, _) = charges(&slow);
    assert_eq!(cs.len(), 1, "{cs:?}");
    assert_eq!((cs[0].from_pct, cs[0].to_pct), (20, 100));
    // a drop of five points does end it
    let two = vec![pt(T0, 20), pt(T0 + 600, 50), pt(T0 + 1200, 44), pt(T0 + 1800, 70)];
    assert_eq!(charges(&two).0.len(), 2, "a six-point drop ends the first charge, and 44 to 70 is a second rise");
    // 58 -> 20 -> 57: the 20 is a glitch, not the bottom of a discharge followed by a charge
    let glitch = vec![pt(T0, 60), pt(T0 + 600, 59), pt(T0 + 1200, 20), pt(T0 + 1800, 58), pt(T0 + 2400, 57)];
    assert!(charges(&glitch).0.is_empty());
    assert_eq!(despike(&glitch).len(), 4);
    // a real fall followed by a real rise is kept
    let real = vec![pt(T0, 60), pt(T0 + 600, 20), pt(T0 + 1200, 21), pt(T0 + 1800, 60)];
    assert_eq!(charges(&real).0.len(), 1);
    // the ends are never dropped
    assert_eq!(despike(&[pt(T0, 10), pt(T0 + 1, 90)]).len(), 2);
}

#[test]
fn the_in_memory_log_is_pruned_too_when_it_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let log = BatteryLog::open(dir.path().join(FILE), T0);
    let now = T0 + 200 * DAY;
    {
        let mut g = log.lock();
        g.observe(now - 120 * DAY, "dev-000000000001", "Old", 50, false);
        g.observe(now - 120 * DAY + 4000, "dev-000000000001", "Old", 40, false);
        g.observe(now - 10, "dev-000000000002", "New", 50, false);
    }
    log.dirty.store(true, std::sync::atomic::Ordering::Relaxed);
    log.flush(now);
    let g = log.lock();
    assert_eq!(g.devices.len(), 1, "the device with only old points is gone from memory too");
    assert_eq!(g.devices[0].label, "New");
}

#[test]
fn the_file_is_private_bounded_and_survives_damage() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("s").join(FILE);
    let now = T0 + 100 * DAY;
    let log = BatteryLog::open(f.clone(), now);
    let mut d = Data::default();
    for i in 0..(MAX_POINTS as i64 + 100) {
        d.observe(now - 80 * DAY + i * 60 * 20, "k", "Example Mouse", (i % 90) as u8, false);
    }
    d.observe(now - 95 * DAY, "old", "Old", 50, false);
    *log.lock() = d;
    log.dirty.store(true, std::sync::atomic::Ordering::Relaxed);
    log.flush(now);
    assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
    let back = load(&f, now);
    assert_eq!(back.devices.len(), 1, "the device with only an old point is dropped");
    assert!(back.devices[0].points.len() <= MAX_POINTS);
    assert!(back.devices[0].points.iter().all(|p| p.0 >= now - KEEP_S));
    for bad in ["{ no", "[]", "", "{\"devices\": 3}", "{\"devices\":[{\"key\":\"a\",\"points\":[[1,2]]}]}"] {
        std::fs::write(&f, bad).unwrap();
        assert!(load(&f, now).devices.is_empty(), "{bad}");
    }
    std::fs::write(&f, vec![b'x'; 3 * 1024 * 1024]).unwrap();
    assert!(load(&f, now).devices.is_empty());
}

#[test]
fn a_vanished_device_keeps_its_log_but_is_not_projected_and_too_many_devices_are_cut() {
    let now = T0 + 10 * DAY;
    let mut d = Data::default();
    for i in 0..MAX_DEVICES as i64 + 4 {
        d.observe(now - 3 * DAY + i, &format!("dev{i}"), "x", 50, false);
    }
    d.tidy(now);
    assert_eq!(d.devices.len(), MAX_DEVICES);
    let mut one = Data::default();
    let log = drain(now - 3 * DAY, 80, 6.0, 2.5);
    for p in &log {
        one.observe(p.0, "hidpp_battery_0", "Example Mouse", p.1, false);
    }
    let later = now + 5 * DAY;
    let r = rows(&one, later);
    assert!(!r[0].present, "not read for days");
    let h = history(&one, "hidpp_battery_0", later).unwrap();
    assert!(h.projection.is_none(), "gone: not projected");
    assert!(!h.points.is_empty(), "the log is still there");
    assert!(history(&one, "nope", later).is_none());
}

#[test]
fn the_history_view_is_thirty_days_thinned() {
    let now = T0 + 100 * DAY;
    let mut d = Data::default();
    for i in 0..4000 {
        d.observe(now - 60 * DAY + i * 1800 * 20, "k", "Mouse", 50 + (i % 40) as u8, false);
    }
    let h = history(&d, "k", now).unwrap();
    assert!(h.points.len() <= VIEW_POINTS + 1, "{}", h.points.len());
    assert!(h.points.iter().all(|p| p.0 >= now - VIEW_DAYS * DAY));
    assert_eq!(h.points.last().unwrap().0, d.devices[0].points.last().unwrap().0, "the newest point is kept");
}

#[test]
fn the_store_follows_the_sample_writes_on_a_worker_and_never_while_told_to_skip() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(FILE);
    let log = Arc::new(BatteryLog::open(f.clone(), 0));
    let sample = |t: i64, pct: Option<u8>, peripheral: bool| {
        use crate::sample::*;
        let mut s = Sample {
            t_ms: t * 1000,
            cpu: CpuView { load_pct: 1.0, per_thread: vec![], temp_c: None, freq_mhz: None, watts: None, model: String::new() },
            gpus: vec![],
            mem: MemView { total_kb: 1000, used_kb: 250, swap_total_kb: 0, swap_used_kb: 0, stick_temps_c: vec![], pressure: None, pressure_level: crate::sample::pressure::Level::None, swap_kind: crate::sample::swap::SwapKind::None },
            drives: vec![],
            unmounted: vec![],
            io: Rates { read_bps: 0, write_bps: 0 },
            net: Rates2 { rx_bps: 0, tx_bps: 0 },
            batteries: vec![],
            locked: vec![],
            fans: vec![],
            volts: vec![],
            uptime_secs: 0,
        };
        s.batteries = vec![crate::sample::battery::Battery { name: "hidpp_battery_0".into(), percent: pct, status: "Discharging".into(), is_peripheral: peripheral, label: "Example Mouse".into(), ..Default::default() }];
        s
    };
    log.feed(&sample(T0, None, true));
    log.feed(&sample(T0, Some(50), false));
    assert!(log.lock().devices.is_empty(), "a reading without a level, or of something that is no device, is not logged");
    log.feed(&sample(T0, Some(50), true));
    assert_eq!(log.rows(T0)[0].level, Some(50));
    log.tick(T0, || true);
    log.wait_idle();
    assert!(!f.exists(), "told to skip");
    log.tick(T0 + 1, || false);
    log.wait_idle();
    assert!(f.exists());
    // nothing new: nothing written (the dirty flag is clear)
    let before = std::fs::metadata(&f).unwrap().modified().unwrap();
    log.tick(T0 + 5000, || false);
    log.wait_idle();
    assert_eq!(std::fs::metadata(&f).unwrap().modified().unwrap(), before);
}

#[test]
fn the_module_reads_no_command_and_cannot_notify() {
    let src = include_str!("mod.rs");
    let code = src.split("#[cfg(test)]\nmod tests;").next().unwrap();
    for banned in ["Runner", "Command::new", "notify", "AlertHub", "pw-play"] {
        assert!(!code.lines().filter(|l| !l.trim_start().starts_with("//")).any(|l| l.contains(banned)), "{banned}");
    }
}

#[test]
fn the_expected_time_is_said_as_tonight_or_tomorrow_morning_to_a_quarter_hour() {
    let evening = T0 + 20 * 3600;
    assert_eq!(when_text(T0 + 23 * 3600 + 29 * 60, evening, &UTC), "later tonight, around 23:30");
    assert_eq!(when_text(T0 + DAY + 8 * 3600 + 6 * 60, evening, &UTC), "tomorrow morning, around 8:00");
    assert_eq!(when_text(T0 + DAY + 8 * 3600 + 8 * 60, evening, &UTC), "tomorrow morning, around 8:15");
    assert_eq!(when_text(T0 + DAY + 3 * 60, evening, &UTC), "tomorrow morning, around 0:00");
}

#[test]
fn a_log_that_has_never_seen_a_device_writes_nothing_and_the_first_point_writes_the_salt() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(FILE);
    let log = Arc::new(BatteryLog::open(f.clone(), T0));
    log.flush(T0 + 1);
    log.tick(T0, || false);
    log.tick(T0 + 5000, || false);
    log.wait_idle();
    assert!(!f.exists(), "no wireless device yet: no file");
    let again = BatteryLog::open(f.clone(), T0);
    again.flush(T0 + 1);
    assert!(!f.exists());
    log.lock().observe_named(T0, "hidpp_battery_0", "Example Mouse", 70, false);
    log.dirty.store(true, std::sync::atomic::Ordering::Relaxed);
    log.flush(T0 + 2);
    let d = load(&f, T0 + 2);
    assert!(d.salt.len() >= 16 && d.devices.len() == 1);
}

#[test]
fn the_window_gets_every_battery_and_the_logs_of_gone_devices() {
    let dir = tempfile::tempdir().unwrap();
    let log = BatteryLog::open(dir.path().join(FILE), T0);
    let bat = |name: &str, label: &str, percent: Option<u8>, word: Option<&str>, kind: Kind| Battery { name: name.into(), label: label.into(), percent, level_word: word.map(str::to_string), kind, is_peripheral: kind != Kind::Computer, status: "Discharging".into(), ..Default::default() };
    log.lock().observe_named(T0, "old", "Old Keyboard", 40, false);
    log.lock().observe_named(T0 + 9000, "hidpp_battery_0", "Mouse", 50, false);
    let now = [bat("BAT0", "Battery", Some(90), None, Kind::Computer), bat("hidpp_battery_0", "Mouse", Some(49), None, Kind::Mouse), bat("/org/bluez/hci0/dev_AA_BB_CC_0D_EE_FF", "Pad", None, Some("Normal"), Kind::Gamepad)];
    let rows = log.rows_now(&now, T0 + 9000);
    assert_eq!(rows.iter().map(|r| (r.label.as_str(), r.present, r.level, r.level_word.as_deref(), r.chart)).collect::<Vec<_>>(), [("Battery", true, Some(90), None, false), ("Mouse", true, Some(49), None, true), ("Pad", true, None, Some("Normal"), false), ("Old Keyboard", false, Some(40), None, true)]);
    assert!(rows.iter().all(|r| is_opaque(&r.key)));
    // A device that left a minute ago is not here either, although it was read within the hour.
    let mut left = log.rows_now(&now[..1], T0 + 9060);
    left.sort_by(|a, b| a.label.cmp(&b.label));
    assert_eq!(left.iter().map(|r| (r.label.as_str(), r.present)).collect::<Vec<_>>(), [("Battery", true), ("Mouse", false), ("Old Keyboard", false)]);
    let text = serde_json::to_string(&rows).unwrap();
    assert!(!text.contains("AA_BB") && !text.contains("hidpp"), "{text}");
    // Before the first device was ever logged, an id is still a salted one.
    let empty = BatteryLog::open(dir.path().join("other.json"), T0);
    let key = empty.rows_now(&now, T0)[2].key.clone();
    assert_ne!(key, Data::default().id_for(&now[2].name));
}

#[test]
fn a_device_from_any_source_is_logged_and_a_word_the_computer_or_its_supply_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let log = BatteryLog::open(dir.path().join(FILE), T0);
    let mut s = crate::sample::Collector::new(crate::sample::testutil::fixture("sysroot-minimal"), vec![]).collect(T0 * 1000);
    let bat = |name: &str, percent, kind: Kind| Battery { name: name.into(), label: name.into(), percent, kind, is_peripheral: !matches!(kind, Kind::Computer | Kind::Ups), ..Default::default() };
    s.batteries = vec![bat("BAT0", Some(90), Kind::Computer), bat("ups", Some(100), Kind::Ups), bat("hidpp_battery_0", Some(67), Kind::Mouse), bat("headsetcontrol:03f0:02cc", Some(18), Kind::Headset), bat("/org/bluez/hci0/dev_AA_BB_CC_0D_EE_FF", Some(74), Kind::Headphones), bat("pad", None, Kind::Gamepad)];
    log.feed(&s);
    let mut levels: Vec<_> = log.rows(T0).iter().map(|r| r.level).collect();
    levels.sort();
    assert_eq!(levels, [Some(18), Some(67), Some(74)]);
}

#[test]
fn the_largest_log_there_can_be_is_read_back_whole() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(FILE);
    let now = T0 + 90 * DAY;
    // The longest names and numbers the log can hold.
    let points: Vec<Pt> = (0..MAX_POINTS as i64).map(|i| Pt(now - (MAX_POINTS as i64 - i) * 1200, 100, false)).collect();
    let list = |n: usize| -> Vec<Device> { (0..n).map(|i| Device { key: format!("dev-{i:012x}"), label: "\u{1f3a7}".repeat(64), points: points.clone(), last_seen: now, fired: Some((now, now)) }).collect() };
    let d = Data { devices: list(MAX_DEVICES), computer: list(MAX_OWN), salt: random_salt() };
    save(&f, &d).unwrap();
    assert!(std::fs::metadata(&f).unwrap().len() <= MAX_FILE_BYTES);
    let back = load(&f, now);
    assert_eq!((back.devices.len(), back.devices.iter().map(|x| x.points.len()).sum::<usize>()), (MAX_DEVICES, MAX_DEVICES * MAX_POINTS));
    assert_eq!((back.salt, back.computer.len()), (d.salt, MAX_OWN));
}

#[test]
fn a_laptops_own_battery_has_a_log_of_its_own_and_never_an_evening_card() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(FILE);
    let log = BatteryLog::open(f.clone(), T0);
    let mut s = crate::sample::Collector::new(crate::sample::testutil::fixture("sysroot-minimal"), vec![]).collect(T0 * 1000);
    let laptop = |percent| Battery { name: "BAT0".into(), label: "Laptop battery".into(), percent: Some(percent), kind: Kind::Computer, status: "Discharging".into(), own: Some(Own { health_pct: Some(88), ..Default::default() }), ..Default::default() };
    // From 60 down to 12 in the hours before nine in the evening: a mouse would get a card for that.
    let nine = T0 + 21 * 3600;
    for i in 0..=24 {
        s.t_ms = (nine - (24 - i) * 1800) * 1000;
        s.batteries = vec![laptop((60 - 2 * i) as u8)];
        log.feed(&s);
    }
    assert!(log.evening(nine).is_empty() && log.lock().devices.is_empty());
    let row = log.rows_now(&s.batteries, nine).remove(0);
    assert_eq!((row.kind, row.chart, row.level, row.own.as_ref().and_then(|o| o.health_pct)), (Kind::Computer, true, Some(12), Some(88)));
    let h = log.history(&row.key, nine).unwrap();
    assert_eq!((h.points.len(), h.row.kind, h.projection), (25, Kind::Computer, None));
    // It is kept over a restart. An older version, which knows only `devices`, finds no wireless device in it.
    log.flush(nine);
    assert_eq!(BatteryLog::open(f.clone(), nine).rows(nine).len(), 1);
    let file: serde_json::Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    assert_eq!(file["devices"], serde_json::json!([]));
    assert!(!file.to_string().contains("BAT0"));
}
