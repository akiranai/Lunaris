use super::timeline::*;
use super::*;
use crate::actionlog::ActionEntry;
use crate::history::METRICS;

const DAY: i64 = 86_400;
const T0: i64 = 1_800_000_000 - 1_800_000_000 % DAY;
const UTC: fn(i64) -> i64 = |_| 0;

fn map(items: &[(&str, &str)]) -> BTreeMap<String, String> {
    items.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

fn titles(n: &[Note]) -> Vec<String> {
    n.iter().map(|x| x.ev.title.clone()).collect()
}

#[test]
fn apps_that_appear_or_go_are_noted_and_a_crowd_is_one_line() {
    let old = map(&[("pkg:a", "Alpha"), ("pkg:b", "Beta")]);
    let new = map(&[("pkg:b", "Beta"), ("pkg:c", "Gamma")]);
    assert_eq!(titles(&diff_apps(&old, &new, T0)), ["New app: Gamma", "App gone: Alpha"]);
    assert!(diff_apps(&new, &new, T0).is_empty());
    let many: BTreeMap<String, String> = (0..9).map(|i| (format!("pkg:{i}"), format!("App {i}"))).collect();
    let n = diff_apps(&BTreeMap::new(), &many, T0);
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].ev.title, "9 new apps");
    assert_eq!(n[0].ev.detail, "App 0, App 1, App 2, App 3, App 4, App 5 and 3 more");
    assert_eq!(n[0].ev.page, "apps");
}

#[test]
fn startup_entries_added_removed_and_switched_are_noted() {
    let e = |l: &str, on: bool| (l.to_string(), on);
    let old: BTreeMap<String, (String, bool)> = [("unit:a".to_string(), e("Alpha updater", true)), ("autostart:b".to_string(), e("Beta", true)), ("unit:c".to_string(), e("Gamma", false))].into();
    let new: BTreeMap<String, (String, bool)> = [("unit:a".to_string(), e("Alpha updater", false)), ("autostart:d".to_string(), e("Delta", true)), ("unit:c".to_string(), e("Gamma", false))].into();
    let mut t = titles(&diff_startup(&old, &new, T0));
    t.sort();
    assert_eq!(t, ["Alpha updater switched off at start-up", "Start-up entry added: Delta", "Start-up entry removed: Beta"]);
    assert!(diff_startup(&old, &old, T0).is_empty());
    assert!(diff_startup(&old, &new, T0).iter().all(|n| n.ev.page == "startup" && n.ev.kind == K_STARTUP));
}

#[test]
fn only_newly_failing_services_are_noted() {
    let old = vec!["a.service".to_string()];
    let new = vec!["a.service".to_string(), "b.service".to_string()];
    assert_eq!(titles(&diff_failed(&old, &new, T0)), ["b.service started failing"]);
    assert!(diff_failed(&new, &old, T0).is_empty(), "one that got better is not a change worth a line");
    let lots: Vec<String> = (0..8).map(|i| format!("u{i}.service")).collect();
    assert_eq!(diff_failed(&[], &lots, T0).len(), 1);
}

fn pt(t: i64, drive_pct: Option<f32>) -> Point {
    let mut v = [None; METRICS];
    v[Metric::CpuLoad.index()] = Some((10.0, 10.0));
    v[Metric::MainDriveUsed.index()] = drive_pct.map(|p| (p, p));
    Point { t_s: t, v }
}

#[test]
fn gaps_in_the_readings_are_off_periods_and_each_is_noted_once() {
    let mut p: Vec<Point> = (0..6).map(|i| pt(T0 + i * 600, None)).collect();
    p.extend((0..4).map(|i| pt(T0 + 8 * 3600 + i * 600, None)));
    let gaps = off_periods(&p);
    assert_eq!(gaps, vec![(T0 + 3000, T0 + 8 * 3600)]);
    let n = off_notes(&p, &UTC);
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].ev.t, T0 + 8 * 3600, "the event is the return");
    assert_eq!(n[0].ev.title, "Back on after 7 h 10 min");
    assert!(n[0].ev.detail.contains("0:50 to 8:00") && n[0].ev.detail.contains("or Lunaris was closed"), "{}", n[0].ev.detail);
    assert_eq!(n[0].key, format!("off:{}", T0 + 3000));
    // short pauses (a slow tick) are not off periods
    let tight: Vec<Point> = (0..20).map(|i| pt(T0 + i * 900, None)).collect();
    assert!(off_periods(&tight).is_empty());
}

#[test]
fn a_day_that_moves_five_gigabytes_of_free_space_is_a_drive_step() {
    let total = Some(1_000_000_000_000u64); // 1 TB: 1 % = 10 GB
    // used 50 % -> 50.8 % over the day, the jump at 14:00
    let p: Vec<Point> = (0..24).map(|h| pt(T0 + h * 3600, Some(if h < 14 { 50.0 } else { 50.8 }))).collect();
    let n = drive_notes(&p, total, &UTC);
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].ev.title, "Free space on the main drive fell by about 8 GB");
    assert_eq!(n[0].ev.t, T0 + 14 * 3600);
    assert_eq!(n[0].ev.page, "storage");
    // freed space is told the other way round
    let q: Vec<Point> = (0..24).map(|h| pt(T0 + h * 3600, Some(if h < 10 { 60.0 } else { 58.0 }))).collect();
    assert_eq!(drive_notes(&q, total, &UTC)[0].ev.title, "Free space on the main drive grew by about 20 GB");
    // under 5 GB, too few hours, or no size: nothing
    let small: Vec<Point> = (0..24).map(|h| pt(T0 + h * 3600, Some(if h < 14 { 50.0 } else { 50.3 }))).collect();
    assert!(drive_notes(&small, total, &UTC).is_empty());
    assert!(drive_notes(&p[..4], total, &UTC).is_empty());
    assert!(drive_notes(&p, None, &UTC).is_empty());
}

#[test]
fn crashes_name_the_program_only() {
    let c = crate::crashes::Crash { id: "123-45".into(), time_s: T0, exe: "/usr/lib/example/secret-dir/game-bin".into(), signal: "SIGSEGV".into() };
    let n = crash_notes(&[c]);
    assert_eq!(n[0].ev.title, "game-bin crashed");
    assert!(!n[0].ev.detail.contains('/') && n[0].key == "crash:123-45");
}

#[test]
fn package_runs_group_by_command_and_cap_names() {
    let text = include_str!("../../tests/fixtures/pacman/pacman-log.txt");
    let ev = package_runs(text, 0, i64::MAX);
    let titles: Vec<&str> = ev.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(titles, ["Updated 2 packages", "Updated 1 package", "Removed 1 package", "Installed 1 package"]);
    assert_eq!(ev[0].detail, "bash, zlib");
    assert_eq!(ev[0].page, "advice");
    assert_eq!(ev[2].page, "apps");
    let window = package_runs(text, crate::updates::pacmanlog::parse_stamp("2026-12-08T00:00:00+0000").unwrap(), i64::MAX);
    assert_eq!(window.len(), 3, "the window cuts");
    // many names are capped, and a mixed run is one line
    let mut big = String::from("[2026-12-08T10:00:00+0100] [PACMAN] Running 'paru -Syu'\n[2026-12-08T10:00:01+0100] [ALPM] transaction started\n");
    for i in 0..9 {
        big.push_str(&format!("[2026-12-08T10:00:02+0100] [ALPM] upgraded pkg{i} (1 -> 2)\n"));
    }
    big.push_str("[2026-12-08T10:00:03+0100] [ALPM] installed newone (1)\n[2026-12-08T10:00:04+0100] [ALPM] transaction completed\n");
    let e = package_runs(&big, 0, i64::MAX);
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].title, "Updated 9 packages, installed 1 package");
    assert_eq!(e[0].detail, "pkg0, pkg1, pkg2, pkg3, pkg4, pkg5 and 4 more");
    // an aborted transaction (no "completed") leaves nothing
    let aborted = "[2026-12-08T10:00:00+0100] [PACMAN] Running 'pacman -S x'\n[2026-12-08T10:00:01+0100] [ALPM] transaction started\n[2026-12-08T10:00:02+0100] [ALPM] installed x (1)\n";
    assert!(package_runs(aborted, 0, i64::MAX).is_empty());
}

#[test]
fn the_action_log_gives_alerts_and_what_lunaris_did_with_file_names_only() {
    let e = |time: i64, action: &str, target: &str, freed: u64, ok: bool, msg: &str| ActionEntry { time, action: action.into(), target: target.into(), freed_bytes: freed, ok, message: msg.into() };
    let ev = action_events(
        &[e(T0 + 1, "alert", "CpuTemp", 0, true, "The processor is hot"), e(T0 + 2, "trash", "/home/someone/.cache/big-folder/", 2_500_000_000, true, ""), e(T0 + 3, "clean", "/var/x/old.log", 0, false, "no permission"), e(T0 - 5 * DAY, "trash", "/a/b", 1, true, "")],
        T0,
        T0 + DAY,
    );
    assert_eq!(ev.len(), 3);
    assert_eq!((ev[0].kind.as_str(), ev[0].title.as_str(), ev[0].page.as_str()), ("alerts", "The processor is hot", "history"));
    assert_eq!(ev[1].title, "Moved to the trash: big-folder");
    assert_eq!(ev[1].detail, "Freed 2.5 GB.");
    assert_eq!(ev[2].title, "Cleaned failed: old.log");
    assert_eq!(ev[2].detail, "no permission");
    assert!(ev.iter().all(|x| !x.title.contains("someone") && !x.title.contains("/var")));
}

#[test]
fn games_and_drifts_become_events_with_their_pages() {
    let l = crate::games::summary::Line { key: "steam:1".into(), name: "Example Racer".into(), start_s: T0, duration_s: 4800, cpu_peak: Some(71.0), gpu_peak: Some(79.0), ..Default::default() };
    let g = game_events(&[l], T0, T0 + DAY);
    assert_eq!(g[0].title, "Played Example Racer for 1 h 20 min");
    assert_eq!(g[0].arg.as_deref(), Some("game=steam:1"));
    assert_eq!(g[0].t, T0 + 4800);
    let d = crate::tempbase::DriftEvent { t: T0 + 10, part: crate::tempbase::Part::Cpu, kind: crate::tempbase::Kind::Idle, now: 49.2, then: 41.0 };
    let ev = drift_events(&[d], T0, T0 + DAY);
    assert_eq!(ev[0].title, "The processor began to run warmer when idle");
    assert!(ev[0].detail.contains("49") && ev[0].detail.contains("41"));
}

#[test]
fn the_merge_is_newest_first_bounded_and_cut_to_the_window() {
    let e = |t: i64, k: &str, title: &str| Event { t, kind: k.into(), title: title.into(), ..Default::default() };
    let t = merge(vec![vec![e(T0 + 5, "a", "x"), e(T0 + 9, "b", "y")], vec![e(T0 + 5, "a", "w"), e(T0 - 1, "a", "old"), e(T0 + DAY + 1, "a", "future")]], T0, T0 + DAY, 77);
    let order: Vec<&str> = t.events.iter().map(|x| x.title.as_str()).collect();
    assert_eq!(order, ["y", "w", "x"]);
    assert_eq!((t.noting_since, t.capped), (77, false));
    let many: Vec<Event> = (0..(MAX_EVENTS as i64 + 20)).map(|i| e(T0 + i, "a", "x")).collect();
    let t = merge(vec![many], T0, T0 + DAY, 0);
    assert_eq!(t.events.len(), MAX_EVENTS);
    assert!(t.capped);
    assert_eq!(t.events[0].t, T0 + MAX_EVENTS as i64 + 19, "the oldest are the ones left out");
    assert_eq!(clamp_days(None), 14);
    assert_eq!((clamp_days(Some(0)), clamp_days(Some(500))), (1, 30));
}

#[test]
fn the_first_look_sets_a_baseline_and_later_looks_note_differences_once() {
    let dir = tempfile::tempdir().unwrap();
    let log = ChangeLog::open(dir.path().join(FILE), T0);
    let first = Observed { apps: Some(map(&[("pkg:a", "Alpha")])), startup: Some(BTreeMap::new()), failed: Some(vec!["old.service".into()]), ..Default::default() };
    log.absorb(first, T0, &UTC);
    assert!(log.notes_between(0, i64::MAX).0.is_empty(), "nothing before the baseline");
    assert_eq!(log.notes_between(0, i64::MAX).1, T0);
    let second = Observed { apps: Some(map(&[("pkg:a", "Alpha"), ("pkg:b", "Beta")])), startup: Some(BTreeMap::new()), failed: Some(vec!["old.service".into(), "new.service".into()]), ..Default::default() };
    log.absorb(second.clone(), T0 + 1800, &UTC);
    let t: Vec<String> = log.notes_between(0, i64::MAX).0.into_iter().map(|e| e.title).collect();
    assert_eq!(t.len(), 2);
    log.absorb(second, T0 + 3600, &UTC);
    assert_eq!(log.notes_between(0, i64::MAX).0.len(), 2, "the same look again adds nothing");
    // a look that could not read something (None) keeps the old baseline instead of noting a flood
    log.absorb(Observed::default(), T0 + 5400, &UTC);
    log.absorb(Observed { apps: Some(map(&[("pkg:a", "Alpha"), ("pkg:b", "Beta")])), ..Default::default() }, T0 + 7200, &UTC);
    assert_eq!(log.notes_between(0, i64::MAX).0.len(), 2);
}

#[test]
fn keyed_notes_are_replaced_not_repeated() {
    let mut d = Data::default();
    let mk = |t: i64, title: &str| note(t, K_DRIVE, title.into(), String::new(), "storage", "drive:5".into());
    d.put(mk(1, "first"));
    d.put(mk(2, "second"));
    assert_eq!(d.notes.len(), 1);
    assert_eq!(d.notes[0].ev.title, "second");
    d.put(note(3, K_APPS, "x".into(), String::new(), "apps", String::new()));
    d.put(note(3, K_APPS, "x".into(), String::new(), "apps", String::new()));
    assert_eq!(d.notes.len(), 3, "unkeyed notes are all kept");
}

#[test]
fn the_file_is_private_bounded_old_notes_go_and_damage_is_survived() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(FILE);
    let now = T0 + 200 * DAY;
    let log = ChangeLog::open(f.clone(), now);
    for i in 0..(MAX_NOTES as i64 + 50) {
        log.lock().put(note(now - 10 * DAY + i, K_APPS, format!("app {i}"), String::new(), "apps", String::new()));
    }
    log.lock().put(note(now - 100 * DAY, K_APPS, "ancient".into(), String::new(), "apps", String::new()));
    log.absorb(Observed::default(), now, &UTC);
    log.flush();
    assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
    let back = load(&f, now);
    assert_eq!(back.notes.len(), MAX_NOTES);
    assert!(back.notes.iter().all(|n| n.ev.title != "ancient"));
    for bad in ["{ no", "[]", "", "{\"notes\": 3}", "{\"notes\":[{\"ev\":5}]}"] {
        std::fs::write(&f, bad).unwrap();
        assert!(load(&f, now).notes.is_empty(), "{bad}");
    }
    std::fs::write(&f, vec![b'x'; 5 * 1024 * 1024]).unwrap();
    assert!(load(&f, now).notes.is_empty());
}

#[test]
fn the_look_runs_on_a_worker_first_after_five_minutes_then_every_half_hour_and_never_while_told_to_skip() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(FILE);
    let log = Arc::new(ChangeLog::open(f.clone(), T0));
    let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let go = |at: i64, skip: bool| {
        let s = seen.clone();
        log.tick(at, move || skip, move || {
            s.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Observed::default()
        });
        log.wait_idle();
    };
    go(T0, false);
    go(T0 + 200, false);
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 0, "not in the first five minutes");
    go(T0 + 300, true);
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 0, "told to skip");
    go(T0 + 400, false);
    go(T0 + 700, false);
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 1, "once the five minutes are over, and the turn used");
    assert!(f.exists());
    go(T0 + 700 + CHECK_EVERY_S - 1, false);
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 1);
    go(T0 + 700 + CHECK_EVERY_S, false);
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[test]
fn nothing_names_a_remote_address_or_a_host_and_the_module_runs_no_command() {
    let src = [include_str!("mod.rs"), include_str!("timeline.rs")];
    for s in src {
        let code = s.split("#[cfg(test)]\nmod tests;").next().unwrap();
        for banned in ["Runner", "Command::new", "netwatch", "hostname", "remote_addr", "peer", "notify", "AlertHub"] {
            assert!(!code.lines().filter(|l| !l.trim_start().starts_with("//")).any(|l| l.contains(banned)), "{banned}");
        }
    }
}

#[test]
fn a_game_event_links_to_the_canonical_key_of_the_game() {
    use crate::games::summary::Line;
    let old = Line { key: "title:example-racer".into(), name: "Example Racer".into(), start_s: T0 - 5 * DAY, duration_s: 3600, ..Default::default() };
    let new = Line { key: "steam:7".into(), name: "Example Racer".into(), start_s: T0, duration_s: 3600, ..Default::default() };
    let g = game_events(&[old, new], T0 - 6 * DAY, T0 + DAY);
    assert_eq!(g.len(), 2);
    assert!(g.iter().all(|e| e.arg.as_deref() == Some("game=steam:7")), "{:?}", g.iter().map(|e| e.arg.clone()).collect::<Vec<_>>());
}

#[test]
fn a_damaged_notes_file_is_unreadable_not_empty_and_a_missing_one_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.json");
    assert_eq!(load_checked(&path, T0).map(|d| d.notes.len()), Some(0), "nothing written yet is a good, empty read");
    std::fs::write(&path, b"{ not json").unwrap();
    assert!(load_checked(&path, T0).is_none());
    let log = ChangeLog::open(path.clone(), T0);
    assert!(log.notes_between_checked(0, i64::MAX).is_none(), "could not read is not 'nothing changed'");
    assert!(log.notes_between(0, i64::MAX).0.is_empty());
    log.flush();
    assert_eq!(log.notes_between_checked(0, i64::MAX), Some(vec![]), "a good file was written over it");
}

#[test]
fn between_checked_lists_kept_notes_and_fails_when_a_source_fails() {
    let dir = tempfile::tempdir().unwrap();
    let paths = crate::paths::Paths::under(dir.path());
    let log = ChangeLog::open(dir.path().join("c.json"), T0);
    log.absorb(Observed { apps: Some(map(&[("pkg:a", "Alpha")])), ..Default::default() }, T0, &UTC);
    log.absorb(Observed { apps: Some(map(&[("pkg:a", "Alpha"), ("pkg:b", "Beta")])), ..Default::default() }, T0 + 100, &UTC);
    let none = dir.path().join("no-pacman.log");
    let ev = timeline::between_checked(&paths, &none, &log, &[], T0 + 50, T0 + 200).expect("a missing package log is empty, not a failure");
    assert_eq!(ev.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["New app: Beta"]);
    assert!(timeline::between_checked(&paths, &none, &log, &[], T0 + 200, T0 + 300).unwrap().is_empty());
    // a package log that is a folder cannot be read
    let bad = dir.path().join("pacman-dir");
    std::fs::create_dir(&bad).unwrap();
    assert!(timeline::between_checked(&paths, &bad, &log, &[], T0, T0 + 200).is_none());
}
