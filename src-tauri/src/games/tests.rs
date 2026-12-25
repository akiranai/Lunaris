use super::*;
use crate::runner::{Output, StreamHandle};
use std::sync::atomic::AtomicUsize;

const T0: i64 = 1_800_000_000;

fn game(id: &str) -> Option<Game> {
    Some(Game { id: id.into(), name: format!("Game {id}"), pid: None })
}

fn win(class: &str, title: &str, fullscreen: u8) -> Window {
    Window { class: class.into(), title: title.into(), fullscreen, pid: None }
}

fn known(name: &str, programs: &[&str]) -> KnownGame {
    KnownGame { name: name.into(), programs: programs.iter().map(|p| p.to_string()).collect() }
}

// ---- reading and recognising the window ----

const CLIENTS: &str = include_str!("../../tests/fixtures/hyprland/clients-game-other-screen.json");
const MONITORS: &str = include_str!("../../tests/fixtures/hyprland/monitors-two.json");
const MONITORS_GAME_HIDDEN: &str = include_str!("../../tests/fixtures/hyprland/monitors-two-game-hidden.json");

#[test]
fn the_windows_and_the_shown_workspaces_are_read_from_hyprctl_json() {
    let clients = parse_clients(CLIENTS).unwrap();
    assert_eq!(clients.len(), 4);
    let g = clients.iter().find(|c| c.window.class == "steam_proton").unwrap();
    assert_eq!((g.window.title.as_str(), g.window.fullscreen, g.workspace), ("Example Racer", 2, 3));
    assert_eq!(parse_shown(MONITORS).unwrap(), vec![12, 3]);
    assert_eq!(parse_shown(r#"[{"activeWorkspace":{"id":1},"specialWorkspace":{"id":-98,"name":"special:scratch"}}]"#).unwrap(), vec![1, -98], "an open special workspace is on show too");
    assert!(parse_clients("{}").is_none() && parse_clients("").is_none() && parse_clients("not json").is_none());
    assert!(parse_shown("{}").is_none() && parse_shown("").is_none());
    // A window that is not mapped or is hidden is not there.
    let c = parse_clients(r#"[{"class":"steam_app_1","title":"x","fullscreen":2,"workspace":{"id":1},"mapped":false},{"class":"steam_app_2","title":"y","fullscreen":2,"workspace":{"id":1},"hidden":true}]"#).unwrap();
    assert!(c.is_empty());
}

#[test]
fn any_fullscreen_game_on_a_shown_workspace_counts_not_only_the_focused_window() {
    let clients = parse_clients(CLIENTS).unwrap();
    let shown = parse_shown(MONITORS).unwrap();
    let g = pick_game(&clients, &shown, &[], None).expect("the Proton game on the other screen");
    assert_eq!((g.id.as_str(), g.name.as_str()), ("steam_proton", "Example Racer"));
    // Its workspace is not on show on any monitor: not a game being played now.
    assert!(pick_game(&clients, &parse_shown(MONITORS_GAME_HIDDEN).unwrap(), &[], None).is_none());
    // Two fullscreen games: the open session's game is kept.
    let mut two = clients.clone();
    two.push(Client { window: win("steam_app_9", "Second Game", 2), workspace: 12 });
    assert_eq!(pick_game(&two, &shown, &[], None).unwrap().id, "steam_proton");
    assert_eq!(pick_game(&two, &shown, &[], Some("steam_app_9")).unwrap().id, "steam_app_9");
}

#[test]
fn a_game_is_a_fullscreen_steam_app_gamescope_or_a_listed_game() {
    let names = vec![known("Example Adventure", &["example-adventure"]), known("abc", &["abc"])];
    // Steam, fullscreen 1 and 2.
    assert_eq!(recognise(&win("steam_app_7", "Some Game", 2), &[]).unwrap().name, "Some Game");
    assert!(recognise(&win("steam_app_7", "Some Game", 1), &[]).is_some());
    // Not fullscreen (0) is no game, however it is named.
    assert!(recognise(&win("steam_app_7", "Some Game", 0), &[]).is_none());
    assert!(recognise(&win("gamescope", "Whatever", 2), &[]).is_some());
    // A non-Steam shortcut run through Proton has its own class.
    assert_eq!(recognise(&win("steam_proton", "Example Racer", 2), &[]).unwrap().name, "Example Racer");
    assert!(recognise(&win("steam_proton", "Example Racer", 0), &[]).is_none());
    // A game the Apps page lists, found in the title or the class; a plain app is not.
    // By the program's own class or executable name, or by a title that IS the game's name.
    assert!(recognise(&win("example-adventure", "Chapter 2", 2), &names).is_some());
    assert!(recognise(&win("Example-Adventure.exe", "Chapter 2", 1), &names).is_some(), "a class that contains the known name");
    assert!(recognise(&win("unknown-launcher", "example ADVENTURE", 2), &names).is_some(), "the title equals the name, any case");
    // A title that merely contains the name is not enough: a fullscreen browser video must not open a session.
    assert!(recognise(&win("example-browser", "Example Adventure - full playthrough - Example Browser", 2), &names).is_none());
    assert!(recognise(&win("unknown-launcher", "Example Adventure - Chapter 2", 2), &names).is_none());
    assert!(recognise(&win("example-browser", "Example page", 1), &names).is_none());
    assert!(recognise(&win("abc", "abc", 2), &names).is_none(), "names under four letters never match");
    assert!(recognise(&win("x", "Example Adventure", 0), &names).is_none(), "not fullscreen");
    // The shown name is the title cut to 60 characters, without control characters.
    let long = "x".repeat(90);
    assert_eq!(recognise(&win("steam_app_7", &long, 2), &[]).unwrap().name.chars().count(), 60);
    assert_eq!(recognise(&win("steam_app_7", "A\nB", 2), &[]).unwrap().name, "AB");
    assert_eq!(recognise(&win("steam_app_7", "", 2), &[]).unwrap().name, "steam_app_7");
}

// ---- the session logic ----

#[test]
fn the_average_of_a_session_does_not_follow_the_pace_of_the_readings() {
    let mut t = Tracker::default();
    t.feed(T0 * 1000, reading(40.0, 40.0));
    t.observe(T0, game("a"));
    // The window beside the game shows for ten seconds, then it is out of sight for ten: 60 °C and 80 °C.
    for s in 1..=10 {
        t.feed((T0 + s) * 1000, reading(60.0, 60.0));
    }
    for s in [15, 20] {
        t.feed((T0 + s) * 1000, reading(80.0, 80.0));
    }
    t.observe(T0 + 600, game("a"));
    let r = t.observe(T0 + 720, None).unwrap();
    assert_eq!((r.cpu_avg, r.gpu_avg, r.cpu_peak), (Some(70.0), Some(70.0), Some(80.0)));
}

fn reading(cpu: f32, gpu: f32) -> Reading {
    Reading { cpu_temp: Some(cpu), gpu_temp: Some(gpu), mem_used_kb: Some(8_000_000 + (gpu as u64) * 1000), vram_free_mb: Some(10_000 - (gpu as u64) * 10) }
}

#[test]
fn a_session_starts_when_first_seen_and_ends_after_two_minutes_without_it() {
    let mut t = Tracker::default();
    assert!(t.observe(T0, game("a")).is_none() && t.is_open());
    t.feed(T0 * 1000, reading(60.0, 70.0));
    t.feed(T0 * 1000 + 5000, reading(80.0, 90.0));
    for i in 1..=10 {
        assert!(t.observe(T0 + i * 60, game("a")).is_none());
    }
    let end = T0 + 600;
    // 119 seconds without it: still open. 120: over.
    assert!(t.observe(end + 119, None).is_none() && t.is_open());
    let r = t.observe(end + 120, None).unwrap();
    assert!(!t.is_open());
    assert_eq!((r.name.as_str(), r.start_s, r.duration_s), ("Game a", T0, 600), "it lasted until it was last seen");
    assert_eq!((r.cpu_peak, r.cpu_avg, r.gpu_peak, r.gpu_avg), (Some(80.0), Some(70.0), Some(90.0), Some(80.0)));
    assert_eq!(r.mem_peak_kb, Some(8_090_000));
    assert_eq!(r.vram_free_min_mb, Some(9_100));
}

#[test]
fn a_brief_alt_tab_keeps_the_session() {
    let mut t = Tracker::default();
    t.observe(T0, game("a"));
    assert!(t.observe(T0 + 60, None).is_none());
    assert!(t.observe(T0 + 90, None).is_none());
    assert!(t.observe(T0 + 100, game("a")).is_none());
    assert!(t.observe(T0 + 400, None).is_none());
    let r = t.observe(T0 + 100 + 120, None);
    assert!(r.is_none(), "it was last seen at +100: only {} s of the session counted, which is too short", 100);
    // Same, long enough this time.
    t.observe(T0 + 1000, game("a"));
    t.observe(T0 + 1060, None);
    t.observe(T0 + 1100, game("a"));
    t.observe(T0 + 1160, None);
    t.observe(T0 + 1400, game("a"));
    let r = t.observe(T0 + 1400 + 130, None).unwrap();
    assert_eq!(r.duration_s, 400, "the gaps inside the session are part of it");
}

#[test]
fn a_session_under_five_minutes_is_dropped() {
    let mut t = Tracker::default();
    t.observe(T0, game("a"));
    t.observe(T0 + 299, game("a"));
    assert!(t.observe(T0 + 299 + 120, None).is_none());
    assert!(!t.is_open());
    t.observe(T0 + 1000, game("a"));
    t.observe(T0 + 1300, game("a"));
    assert!(t.observe(T0 + 1300 + 120, None).is_some(), "exactly five minutes is kept");
}

#[test]
fn two_games_back_to_back_make_two_sessions() {
    let mut t = Tracker::default();
    t.observe(T0, game("a"));
    t.observe(T0 + 600, game("a"));
    let first = t.observe(T0 + 660, game("b")).unwrap();
    assert_eq!((first.name.as_str(), first.duration_s), ("Game a", 600));
    t.feed(T0 * 1000, reading(50.0, 60.0));
    t.observe(T0 + 1260, game("b"));
    let second = t.observe(T0 + 1260 + 120, None).unwrap();
    assert_eq!((second.name.as_str(), second.start_s, second.duration_s), ("Game b", T0 + 660, 600));
    assert_eq!(second.gpu_peak, Some(60.0), "the first game's readings did not leak into the second");
}

#[test]
fn readings_are_ignored_while_no_session_is_open() {
    let mut t = Tracker::default();
    t.feed(T0 * 1000, reading(99.0, 99.0));
    t.observe(T0, game("a"));
    t.observe(T0 + 600, game("a"));
    let r = t.observe(T0 + 720, None).unwrap();
    assert_eq!((r.cpu_peak, r.gpu_peak, r.mem_peak_kb, r.vram_free_min_mb), (None, None, None, None));
}

#[test]
fn a_sample_gives_the_hottest_card_and_the_free_video_memory_of_the_biggest() {
    use crate::sample::gpu::{Gpu, GpuKind};
    let gpu = |t: f32, used: u64, total: u64| Gpu { name: "g".into(), kind: GpuKind::Discrete, load_pct: None, temp_c: Some(t), watts: None, clock_mhz: None, vram_used_mb: Some(used), vram_total_mb: Some(total), volts: None, power_limit_w: None, asleep: false, missing: None };
    use crate::sample::{CpuView, MemView, Rates, Rates2, Sample};
    let s = Sample {
        t_ms: 0,
        cpu: CpuView { load_pct: 0.0, per_thread: vec![], temp_c: Some(55.0), freq_mhz: None, watts: None, model: String::new() },
        gpus: vec![gpu(50.0, 100, 512), gpu(70.0, 4000, 24_000)],
        mem: MemView { total_kb: 0, used_kb: 9_000_000, swap_total_kb: 0, swap_used_kb: 0, stick_temps_c: vec![], pressure: None, pressure_level: crate::sample::pressure::Level::None, swap_kind: crate::sample::swap::SwapKind::None },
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
    let mut s = s;
    let r = reading_of(&s);
    assert_eq!((r.cpu_temp, r.gpu_temp, r.mem_used_kb, r.vram_free_mb), (Some(55.0), Some(70.0), Some(9_000_000), Some(20_000)));
    // The big card sleeps: the built-in chip's 412 MB are not "the free video memory".
    let asleep = |g: &Gpu| Gpu { asleep: true, temp_c: None, vram_used_mb: None, vram_total_mb: None, ..g.clone() };
    let big = s.gpus[1].clone();
    s.gpus[0].kind = GpuKind::Integrated;
    s.gpus[1] = asleep(&big);
    assert_eq!((reading_of(&s).gpu_temp, reading_of(&s).vram_free_mb), (Some(50.0), None));
    // The game runs on the big card, and the built-in chip or a second separate card sleeps beside it.
    for kind in [GpuKind::Integrated, GpuKind::Discrete] {
        s.gpus = vec![Gpu { kind, ..asleep(&big) }, big.clone()];
        assert_eq!(reading_of(&s).vram_free_mb, Some(20_000), "{kind:?}");
    }
}

// ---- the file ----

fn record(start: i64, name: &str) -> Record {
    Record { name: name.into(), start_s: start, duration_s: 600, gpu_peak: Some(70.0), ..Default::default() }
}

#[test]
fn the_file_keeps_twenty_is_private_and_survives_damage() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("state").join(FILE);
    let many: Vec<Record> = (0..30).rev().map(|i| record(T0 + i, "g")).collect();
    save_records(&p, &many).unwrap();
    assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
    let back = load_records(&p);
    assert_eq!(back.len(), 20);
    assert_eq!(back[0].start_s, T0 + 29, "newest first");
    // Damage: not JSON, wrong shape, half-filled rows.
    std::fs::write(&p, "{ not json").unwrap();
    assert!(load_records(&p).is_empty());
    std::fs::write(&p, r#"{"a": 1}"#).unwrap();
    assert!(load_records(&p).is_empty());
    std::fs::write(&p, r#"[{"name": "x"}, {"name": "ok", "start_s": 5, "duration_s": 400}, 7]"#).unwrap();
    assert!(load_records(&p).is_empty(), "one bad row loses the list rather than showing nonsense");
    std::fs::write(&p, r#"[{"name": "ok", "start_s": 5, "duration_s": 400}, {"name": "zero"}]"#).unwrap();
    assert_eq!(load_records(&p).len(), 1, "rows without a time or length are dropped");
    assert!(load_records(&d.path().join("missing.json")).is_empty());
}

// ---- the recap words ----

#[test]
fn the_recap_is_plain_numbers_and_judges_only_over_the_owners_level() {
    let r = Record { key: String::new(), name: "Example Racer".into(), start_s: T0, duration_s: 2 * 3600 + 10 * 60, cpu_peak: Some(74.0), cpu_avg: Some(61.0), gpu_peak: Some(86.0), gpu_avg: Some(70.0), mem_peak_kb: Some(19_000_000), vram_free_min_mb: Some(1_228), fps_avg: None, fps_low1: None, start_check: None };
    let calm = recap_text(&r, Some(95.0), None);
    assert_eq!(calm, "Example Racer was played for 2 h 10 min. The processor averaged 61 °C and peaked at 74 °C. The graphics card averaged 70 °C and peaked at 86 °C. Memory in use peaked at 18.1 GB. The least free video memory was 1.2 GB.");
    assert!(!calm.contains("above"), "no judgement without a level that was passed");
    let hot = recap_text(&r, Some(95.0), Some(80.0));
    assert!(hot.ends_with("The graphics card reached 86 °C, above its alert level of 80 °C."), "{hot}");
    assert!(!hot.contains("The processor reached"));
    let bare = recap_text(&Record { name: "X".into(), duration_s: 400, ..Default::default() }, None, None);
    assert_eq!(bare, "X was played for 7 min.");
}

// ---- the worker ----

struct Hypr {
    /// The replies to `clients -j`, in turn (the last one repeats). `monitors -j` always answers MONITORS.
    replies: Mutex<Vec<std::io::Result<Output>>>,
    calls: AtomicUsize,
    argv: Mutex<Vec<Vec<String>>>,
}

impl Hypr {
    fn new(replies: Vec<std::io::Result<Output>>) -> Arc<Hypr> {
        Arc::new(Hypr { replies: Mutex::new(replies), calls: AtomicUsize::new(0), argv: Mutex::new(vec![]) })
    }
}

impl Runner for Hypr {
    fn run(&self, argv: &[String]) -> std::io::Result<Output> {
        self.argv.lock().unwrap().push(argv.to_vec());
        if argv[1] == "monitors" {
            return out(MONITORS);
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        let mut r = self.replies.lock().unwrap();
        if r.len() > 1 { r.remove(0) } else { r.first().map(|x| x.as_ref().map(|o| Output { status: o.status, stdout: o.stdout.clone(), stderr: vec![] }).map_err(|e| std::io::Error::new(e.kind(), "x"))).unwrap() }
    }
    fn stream(&self, _: &[String]) -> std::io::Result<StreamHandle> {
        Err(std::io::Error::other("no"))
    }
}

fn out(json: &str) -> std::io::Result<Output> {
    Ok(Output { status: 0, stdout: json.as_bytes().to_vec(), stderr: vec![] })
}

const GAME_JSON: &str = CLIENTS;

type Flags = Arc<Mutex<Vec<bool>>>;

fn rig(replies: Vec<std::io::Result<Output>>) -> (tempfile::TempDir, Arc<Games>, Arc<Hypr>, Flags) {
    let d = tempfile::tempdir().unwrap();
    let runner = Hypr::new(replies);
    let flags: Arc<Mutex<Vec<bool>>> = Arc::default();
    let f = flags.clone();
    let g = Arc::new(Games::new(runner.clone(), d.path().join(FILE), Vec::new, move |o| f.lock().unwrap().push(o)));
    (d, g, runner, flags)
}

#[test]
fn the_probe_runs_every_sixty_seconds_or_thirty_while_a_session_is_open_on_a_worker() {
    let (_d, g, r, _) = rig(vec![out(GAME_JSON)]);
    g.tick(T0);
    g.wait_idle();
    assert_eq!(r.calls.load(Ordering::SeqCst), 1);
    assert!(g.is_open());
    g.tick(T0 + 10);
    g.tick(T0 + 29);
    g.wait_idle();
    assert_eq!(r.calls.load(Ordering::SeqCst), 1, "open: not before thirty seconds");
    g.tick(T0 + 30);
    g.wait_idle();
    assert_eq!(r.calls.load(Ordering::SeqCst), 2);
    assert_eq!(r.argv.lock().unwrap()[0], ["/usr/bin/hyprctl", "clients", "-j"], "a read-only query");
    assert_eq!(r.argv.lock().unwrap()[1], ["/usr/bin/hyprctl", "monitors", "-j"]);
    // Without a session the gap is sixty.
    let (_d, g, r, _) = rig(vec![out("[]")]);
    g.tick(T0);
    g.wait_idle();
    g.tick(T0 + 59);
    g.wait_idle();
    assert_eq!(r.calls.load(Ordering::SeqCst), 1);
    g.tick(T0 + 60);
    g.wait_idle();
    assert_eq!(r.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn a_missing_hyprctl_turns_the_feature_silently_off_for_good() {
    let (_d, g, r, flags) = rig(vec![Err(std::io::Error::from(std::io::ErrorKind::NotFound))]);
    g.tick(T0);
    g.wait_idle();
    g.tick(T0 + 100_000);
    g.wait_idle();
    assert_eq!(r.calls.load(Ordering::SeqCst), 1);
    assert!(flags.lock().unwrap().is_empty() && !g.is_open());
}

#[test]
fn repeated_failures_with_no_session_slow_the_probe_down() {
    let (_d, g, r, _) = rig(vec![Ok(Output { status: 1, stdout: vec![], stderr: vec![] })]);
    let mut t = T0;
    for _ in 0..FAILS_BEFORE_SLOW {
        g.tick(t);
        g.wait_idle();
        t += 60;
    }
    assert_eq!(r.calls.load(Ordering::SeqCst), FAILS_BEFORE_SLOW as usize);
    g.tick(t + 60);
    g.wait_idle();
    assert_eq!(r.calls.load(Ordering::SeqCst), FAILS_BEFORE_SLOW as usize, "now ten minutes apart");
    g.tick(t + PROBE_EVERY_SLOW_S);
    g.wait_idle();
    assert_eq!(r.calls.load(Ordering::SeqCst), FAILS_BEFORE_SLOW as usize + 1);
}

#[test]
fn nothing_runs_while_a_password_window_is_open() {
    let d = tempfile::tempdir().unwrap();
    let runner = Hypr::new(vec![out("[]")]);
    let busy = Arc::new(AtomicBool::new(true));
    let b = busy.clone();
    let g = Arc::new(Games::new(runner.clone(), d.path().join(FILE), Vec::new, |_| {}).with_gate_busy(move || b.load(Ordering::SeqCst)));
    g.tick(T0);
    g.wait_idle();
    assert_eq!(runner.calls.load(Ordering::SeqCst), 0);
    busy.store(false, Ordering::SeqCst);
    g.tick(T0 + 1);
    g.wait_idle();
    assert_eq!(runner.calls.load(Ordering::SeqCst), 1, "the turn was kept");
}

#[test]
fn a_whole_session_is_saved_when_it_ends_and_a_failing_probe_mid_session_does_not_end_it() {
    let fail = || Ok(Output { status: 1, stdout: vec![], stderr: vec![] });
    let (d, g, _, flags) = rig(vec![out(GAME_JSON), out(GAME_JSON), fail(), fail(), out(GAME_JSON), out(GAME_JSON), out("[]")]);
    for (i, now) in [0, 30, 60, 90, 120, 600, 630].iter().enumerate() {
        g.tick(T0 + now);
        g.wait_idle();
        if i < 6 {
            assert!(g.is_open(), "still open at step {i}");
        }
    }
    assert!(g.is_open(), "30 s without the game is not enough");
    // Two failed probes (60 and 90) did not end it; the game came back at 120 and was last seen at 600.
    g.tick(T0 + 760);
    g.wait_idle();
    assert!(!g.is_open());
    let saved = load_records(&d.path().join(FILE));
    assert_eq!(saved.len(), 1);
    assert_eq!((saved[0].name.as_str(), saved[0].duration_s), ("Example Racer", 600));
    assert_eq!(g.latest_within_a_day(T0 + 1000).unwrap().start_s, T0);
    assert!(g.latest_within_a_day(T0 + 600 + 86_401).is_none());
    let f = flags.lock().unwrap().clone();
    assert_eq!((f.first(), f.last()), (Some(&true), Some(&false)), "the open flag followed the session");
}

#[test]
fn the_module_has_no_way_to_notify_show_or_sound() {
    let src = include_str!("mod.rs");
    let code = src.split("#[cfg(test)]\nmod tests;").next().unwrap();
    for banned in ["notify", "Notifier", "deliver", "AlertHub", "pw-play", "AlertEvent", "send(", "show("] {
        assert!(!code.lines().filter(|l| !l.trim_start().starts_with("//")).any(|l| l.contains(banned)), "the game recap must not use {banned}");
    }
}

#[test]
fn a_fresh_look_is_made_on_request_only_when_the_last_one_is_older_than_the_limit() {
    let (_d, g, r, flags) = rig(vec![out("[]"), out(GAME_JSON)]);
    g.refresh_if_stale(T0, 10);
    assert_eq!(r.calls.load(Ordering::SeqCst), 1, "never looked yet: look now");
    assert!(!g.is_open());
    g.refresh_if_stale(T0 + 9, 10);
    assert_eq!(r.calls.load(Ordering::SeqCst), 1, "a look from nine seconds ago is fresh enough");
    g.refresh_if_stale(T0 + 10, 10);
    assert_eq!(r.calls.load(Ordering::SeqCst), 2);
    assert!(g.is_open(), "the game that started in between is known now");
    assert_eq!(flags.lock().unwrap().clone(), vec![false, true]);
}

#[test]
fn a_fresh_look_that_cannot_run_changes_nothing_and_never_waits_on_a_password_window() {
    let (_d, g, r, flags) = rig(vec![Ok(Output { status: 1, stdout: vec![], stderr: vec![] })]);
    g.refresh_if_stale(T0, 10);
    assert!(!g.is_open());
    assert_eq!(flags.lock().unwrap().clone(), vec![false], "a failed look is 'not seen'");
    let d = tempfile::tempdir().unwrap();
    let runner = Hypr::new(vec![out(GAME_JSON)]);
    let g2 = Games::new(runner.clone(), d.path().join(FILE), Vec::new, |_| {}).with_gate_busy(|| true);
    g2.refresh_if_stale(T0, 10);
    assert_eq!(runner.calls.load(Ordering::SeqCst), 0);
    let _ = r;
    let (_d3, g3, r3, _) = rig(vec![Err(std::io::Error::from(std::io::ErrorKind::NotFound))]);
    g3.refresh_if_stale(T0, 10);
    g3.refresh_if_stale(T0 + 100, 10);
    assert_eq!(r3.calls.load(Ordering::SeqCst), 1, "no hyprctl: off for good");
}

#[test]
fn the_page_hears_whether_games_can_be_seen_on_this_desktop() {
    // Hyprland answers: yes, and one failed look later does not take it back.
    let (_d, g, r, _) = rig(vec![out("[]"), Ok(Output { status: 1, stdout: vec![], stderr: vec![] })]);
    assert_eq!(g.can_see(T0), Some(true), "it looks when nobody has looked yet");
    g.probe(T0 + 60);
    assert_eq!(g.can_see(T0 + 61), Some(true));
    assert_eq!(r.calls.load(Ordering::SeqCst), 2, "a known answer needs no look of its own");
    // No Hyprland on this PC, and Hyprland's tools there but another desktop running.
    let (_d, g, _, _) = rig(vec![Err(std::io::Error::from(std::io::ErrorKind::NotFound))]);
    assert_eq!(g.can_see(T0), Some(false));
    let (_d, g, _, _) = rig(vec![Ok(Output { status: 1, stdout: vec![], stderr: vec![] })]);
    assert_eq!(g.can_see(T0), Some(false));
    // A password window is open: no look is made, so it is not known.
    let d = tempfile::tempdir().unwrap();
    let g = Games::new(Hypr::new(vec![out("[]")]), d.path().join(FILE), Vec::new, |_| {}).with_gate_busy(|| true);
    assert_eq!(g.can_see(T0), None);
}

// ---- the start check ----

#[test]
fn the_start_check_runs_once_when_a_session_opens_and_ends_up_in_the_recap() {
    let d = tempfile::tempdir().unwrap();
    let runner = Hypr::new(vec![out("[]"), out(GAME_JSON), out(GAME_JSON), out(GAME_JSON), out("[]")]);
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let g = Arc::new(
        Games::new(runner.clone(), d.path().join(FILE), Vec::new, |_| {}).with_start_check(move |_| {
            c.fetch_add(1, Ordering::SeqCst);
            Some(vec!["Memory is under real pressure.".to_string(), "The processor is already at 72 °C.".to_string()])
        }),
    );
    g.tick(T0);
    g.wait_idle();
    assert_eq!(calls.load(Ordering::SeqCst), 0, "no game yet: no check");
    for now in [60, 90, 600 + 60] {
        g.tick(T0 + now);
        g.wait_idle();
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1, "once per session, not once per look");
    g.tick(T0 + 900);
    g.wait_idle();
    g.tick(T0 + 1100);
    g.wait_idle();
    assert!(!g.is_open());
    let r = g.recent().remove(0);
    assert_eq!(r.start_check.as_ref().map(Vec::len), Some(2));
    let text = recap_text(&r, None, None);
    assert!(text.contains("When you started: Memory is under real pressure. The processor is already at 72 °C."), "{text}");
    // It survives the file.
    assert_eq!(load_records(&d.path().join(FILE))[0].start_check, r.start_check);
}

#[test]
fn an_all_clear_start_check_says_so_and_a_missing_one_says_nothing() {
    let clear = Record { name: "X".into(), duration_s: 400, start_check: Some(vec![]), ..Default::default() };
    assert!(recap_text(&clear, None, None).ends_with("When you started: all clear."));
    let none = Record { name: "X".into(), duration_s: 400, ..Default::default() };
    assert!(!recap_text(&none, None, None).contains("When you started"));
    // An older file without the field still loads.
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join(FILE), r#"[{"name":"Old","start_s":5,"duration_s":600}]"#).unwrap();
    assert_eq!(load_records(&d.path().join(FILE))[0].start_check, None);
}

#[test]
fn the_start_check_is_made_with_no_lock_held_and_a_check_that_cannot_run_is_left_out() {
    let d = tempfile::tempdir().unwrap();
    let runner = Hypr::new(vec![out(GAME_JSON)]);
    let slot: Arc<Mutex<Option<Arc<Games>>>> = Arc::default();
    let s = slot.clone();
    let seen_open = Arc::new(AtomicBool::new(false));
    let so = seen_open.clone();
    let g = Arc::new(Games::new(runner, d.path().join(FILE), Vec::new, |_| {}).with_start_check(move |_| {
        // Asking the games module itself from inside the check must not hang: nothing is locked meanwhile.
        so.store(s.lock().unwrap().as_ref().is_some_and(|g| g.is_open() && g.recent().is_empty()), Ordering::SeqCst);
        None
    }));
    *slot.lock().unwrap() = Some(g.clone());
    g.tick(T0);
    g.wait_idle();
    assert!(seen_open.load(Ordering::SeqCst));
    g.tick(T0 + 30);
    g.wait_idle();
    g.tick(T0 + 700);
    g.wait_idle();
    *slot.lock().unwrap() = None;
}

#[test]
fn the_hub_hears_a_game_opened_before_the_start_check_runs() {
    let d = tempfile::tempdir().unwrap();
    let runner = Hypr::new(vec![out("[]"), out(GAME_JSON), out(GAME_JSON), out(GAME_JSON)]);
    let heard = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (h1, h2) = (heard.clone(), heard.clone());
    let heard_first = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hf = heard_first.clone();
    let g = Arc::new(
        Games::new(runner, d.path().join(FILE), Vec::new, move |open| {
            if open {
                h1.store(true, Ordering::SeqCst);
            }
        })
        .with_start_check(move |_| {
            hf.store(h2.load(Ordering::SeqCst), Ordering::SeqCst);
            Some(vec![])
        }),
    );
    for now in [0, 60, 90, 660] {
        g.tick(T0 + now);
        g.wait_idle();
    }
    assert!(heard_first.load(Ordering::SeqCst), "on_open(true) must come before the start check");
}

// ---- the year of summaries (version 5) ----

#[test]
fn a_finished_session_adds_a_summary_line_and_the_recap_file_is_unchanged() {
    let fail = || Ok(Output { status: 1, stdout: vec![], stderr: vec![] });
    let (d, g, _, _) = rig(vec![out(GAME_JSON), out(GAME_JSON), fail(), fail(), out(GAME_JSON), out(GAME_JSON), out("[]")]);
    for now in [0, 30, 60, 90, 120, 600, 630, 760] {
        g.tick(T0 + now);
        g.wait_idle();
    }
    let lines = g.summaries();
    assert_eq!(lines.len(), 1);
    assert_eq!((lines[0].name.as_str(), lines[0].duration_s, lines[0].key.as_str()), ("Example Racer", 600, "title:example-racer"), "a shared Proton class is told apart by the title");
    assert_eq!(summary::load(&d.path().join(summary::FILE), 0).unwrap(), lines, "written to its own file");
    assert_eq!(load_records(&d.path().join(FILE)).len(), 1, "the twenty-session file still works for the recap");
    assert_eq!(load_records(&d.path().join(FILE))[0].key, "title:example-racer");
}

#[test]
fn the_first_start_of_this_version_migrates_the_twenty_sessions_once() {
    let d = tempfile::tempdir().unwrap();
    let old: Vec<Record> = (0..5).map(|i| record(T0 + i * 1000, "Example Racer")).collect();
    save_records(&d.path().join(FILE), &old).unwrap();
    let runner = Hypr::new(vec![out("[]")]);
    let g = Games::new(runner.clone(), d.path().join(FILE), Vec::new, |_| {});
    assert_eq!(g.summaries().len(), 5);
    assert!(d.path().join(summary::FILE).exists());
    // Starting again does not add them a second time, and a log that exists is never rebuilt.
    drop(g);
    let again = Games::new(runner.clone(), d.path().join(FILE), Vec::new, |_| {});
    assert_eq!(again.summaries().len(), 5);
    std::fs::write(d.path().join(summary::FILE), "").unwrap();
    assert!(Games::new(runner, d.path().join(FILE), Vec::new, |_| {}).summaries().is_empty(), "an emptied log stays empty");
    // Nothing to migrate: no file is made.
    let fresh = tempfile::tempdir().unwrap();
    let _ = Games::new(Hypr::new(vec![out("[]")]), fresh.path().join(FILE), Vec::new, |_| {});
    assert!(!fresh.path().join(summary::FILE).exists());
}

// ---- the overlay and the frame history ----

#[test]
fn the_program_is_learned_while_the_game_is_open_and_its_log_fills_the_summary_after_the_session() {
    use crate::paths::Paths;
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::under(d.path());
    let proc_dir = d.path().join("procroot/4003");
    std::fs::create_dir_all(&proc_dir).unwrap();
    std::fs::write(proc_dir.join("cmdline"), b"Z:\\g\\Racer.exe\0").unwrap();
    std::os::unix::fs::symlink("/usr/lib/wine/wine64-preloader", proc_dir.join("exe")).unwrap();
    let o = Arc::new(overlay::Overlay::new(&paths).with_roots(&d.path().join("procroot"), &d.path().join("etc"), |_| None));
    let runner = Hypr::new(vec![out(GAME_JSON), out(GAME_JSON), out(GAME_JSON), out("[]")]);
    let g = Arc::new(Games::new(runner, paths.state_dir.join(FILE), Vec::new, |_| {}).with_overlay(o.clone()).with_gate_busy(|| false));
    let key = "title:example-racer";
    g.tick(T0);
    g.wait_idle();
    assert_eq!(o.exes.get(key).as_deref(), Some("wine-Racer"), "learned from the window's process");
    // The owner switches recording on for it (preview, click).
    let p = o.preview(key, overlay::Mode::Small, true, T0).unwrap();
    o.confirm(p.token.as_deref().unwrap(), T0 + 1).unwrap();
    // MangoHud wrote a log while the game ran; nothing reads it while the game is open.
    let dir = o.log_dir(key).unwrap();
    let log = dir.join(frames::utc_log_name("wine-Racer", T0 + 20));
    let mut text = String::from("os,cpu\nx,y\nfps,frametime,elapsed\n");
    for i in 0..300 {
        text.push_str(&format!("50.0,20.000,{i}\n"));
    }
    std::fs::write(&log, text).unwrap();
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs((T0 + 500) as u64);
    std::fs::File::options().write(true).open(&log).unwrap().set_modified(t).unwrap();
    g.tick(T0 + 30);
    g.wait_idle();
    g.tick(T0 + 600);
    g.wait_idle();
    assert!(g.is_open() && log.exists(), "never read while a session is open");
    g.tick(T0 + 760);
    g.wait_idle();
    assert!(!g.is_open());
    let line = g.summaries().pop().unwrap();
    assert!((line.fps_avg.unwrap() - 50.0).abs() < 0.1 && (line.fps_low1.unwrap() - 50.0).abs() < 0.1 && (line.frametime_ms_p99.unwrap() - 20.0).abs() < 0.01, "{line:?}");
    assert_eq!(line.overlay, Some(1), "the overlay that was set is remembered with the session");
    assert!(!log.exists(), "the raw log is deleted after it was read");
    let rec = g.recent().remove(0);
    assert!(rec.fps_avg.is_some());
    assert!(recap_text(&rec, None, None).contains("averaged 50 frames per second"));
    // and it is what a restart reads back
    let again = Games::new(Hypr::new(vec![out("[]")]), paths.state_dir.join(FILE), Vec::new, |_| {});
    assert!(again.summaries().pop().unwrap().fps_avg.is_some());
}

#[test]
fn without_the_overlay_part_nothing_is_learned_or_read() {
    let (_d, g, _, _) = rig(vec![out(GAME_JSON), out("[]")]);
    assert!(g.overlay().is_none());
    g.tick(T0);
    g.wait_idle();
    assert!(g.is_open());
    }

#[test]
fn the_window_process_is_read_and_a_found_app_id_names_the_game() {
    let c = parse_clients(r#"[{"class":"steam_proton","title":"Example Racer - Chapter 2","fullscreen":2,"workspace":{"id":1},"pid":4321}]"#).unwrap();
    assert_eq!(c[0].window.pid, Some(4321));
    let g = recognise(&c[0].window, &[]).unwrap();
    assert_eq!(g.pid, Some(4321));
    let mut t = Tracker::default();
    t.observe(T0, Some(g.clone()));
    assert_eq!(t.look_at("steam_proton"), Some((4321, true)));
    t.set_app_id("steam_proton", "777".into());
    assert_eq!(t.look_at("steam_proton"), Some((4321, false)), "the id is asked once; the program is still looked at");
    t.set_app_id("other", "1".into());
    t.observe(T0 + 600, Some(g.clone()));
    let rec = t.observe(T0 + 3000, None).or_else(|| t.observe(T0 + 3000 + GAP_S, None)).unwrap();
    assert_eq!(rec.key, "steam:777");
    // a native Steam window already has its id; and with no pid nothing is asked
    let mut t = Tracker::default();
    t.observe(T0, Some(Game { id: "steam_app_5".into(), name: "x".into(), pid: Some(9) }));
    assert_eq!(t.look_at("steam_app_5"), Some((9, false)));
    let mut t = Tracker::default();
    t.observe(T0, Some(Game { id: "gamescope".into(), name: "x".into(), pid: None }));
    assert_eq!(t.look_at("gamescope"), None);
}

// ---- fix round: the program is learned under the final key, again each session ----

fn proc_of(d: &std::path::Path, pid: i64, exe: &str, cmd: &[u8], env: &[u8]) {
    let p = d.join("procroot").join(pid.to_string());
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(p.join("cmdline"), cmd).unwrap();
    std::fs::write(p.join("environ"), env).unwrap();
    std::fs::write(p.join("stat"), format!("{pid} (x) S 1 1 1")).unwrap();
    let _ = std::fs::remove_file(p.join("exe"));
    std::os::unix::fs::symlink(exe, p.join("exe")).unwrap();
}

fn overlay_rig(d: &tempfile::TempDir, replies: Vec<std::io::Result<Output>>) -> (Arc<overlay::Overlay>, Arc<Games>) {
    use crate::paths::Paths;
    let paths = Paths::under(d.path());
    let o = Arc::new(overlay::Overlay::new(&paths).with_roots(&d.path().join("procroot"), &d.path().join("etc"), |_| None));
    let g = Arc::new(Games::new(Hypr::new(replies), paths.state_dir.join(FILE), Vec::new, |_| {}).with_overlay(o.clone()).with_gate_busy(|| false));
    (o, g)
}

#[test]
fn a_steam_game_found_by_its_app_id_is_learned_under_the_steam_key_the_window_uses() {
    let d = tempfile::tempdir().unwrap();
    proc_of(d.path(), 4003, "/usr/lib/wine/wine64-preloader", b"Z:\\g\\Racer.exe\0", b"SteamAppId=777\0");
    let (o, g) = overlay_rig(&d, vec![out(GAME_JSON), out(GAME_JSON), out("[]")]);
    g.tick(T0);
    g.wait_idle();
    assert_eq!(o.exes.get("steam:777").as_deref(), Some("wine-Racer"), "under the key the session is recorded and shown under");
    assert_eq!(o.exes.get("title:example-racer"), None, "not under the early title key");
    assert_eq!(o.view("steam:777").state, "none");
}

#[test]
fn the_program_is_looked_at_again_each_session_and_the_latest_wins() {
    let d = tempfile::tempdir().unwrap();
    proc_of(d.path(), 4003, "/usr/lib/wine/wine64-preloader", b"Z:\\g\\Launcher.exe\0", b"SteamAppId=777\0");
    let (o, g) = overlay_rig(&d, vec![out(GAME_JSON), out("[]"), out(GAME_JSON), out("[]")]);
    g.tick(T0);
    g.wait_idle();
    assert_eq!(o.exes.get("steam:777").as_deref(), Some("wine-Launcher"));
    g.tick(T0 + 700);
    g.wait_idle();
    assert!(!g.is_open());
    // a later session: the game's process is another program now
    proc_of(d.path(), 4003, "/usr/lib/wine/wine64-preloader", b"Z:\\g\\Racer.exe\0", b"SteamAppId=777\0");
    g.tick(T0 + 1500);
    g.wait_idle();
    assert_eq!(o.exes.get("steam:777").as_deref(), Some("wine-Racer"));
}

#[test]
fn a_finished_sessions_log_read_survives_quitting_lunaris() {
    use crate::paths::Paths;
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::under(d.path());
    proc_of(d.path(), 4003, "/usr/lib/wine/wine64-preloader", b"Z:\\g\\Racer.exe\0", b"SteamAppId=777\0");
    let (o, g) = overlay_rig(&d, vec![out(GAME_JSON), out(GAME_JSON), out(GAME_JSON), out("[]")]);
    let key = "steam:777";
    g.tick(T0);
    g.wait_idle();
    let p = o.preview(key, overlay::Mode::Small, true, T0).unwrap();
    o.confirm(p.token.as_deref().unwrap(), T0 + 1).unwrap();
    // MangoHud's log of the session, still being written when the game closes
    let dir = o.log_dir(key).unwrap();
    let log = dir.join(frames::utc_log_name("wine-Racer", T0 + 20));
    let mut text = String::from("os,cpu\nx,y\nfps,frametime,elapsed\n");
    for i in 0..400 {
        text.push_str(&format!("50.0,20.000,{i}\n"));
    }
    std::fs::write(&log, text).unwrap();
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs((T0 + 835) as u64);
    std::fs::File::options().write(true).open(&log).unwrap().set_modified(t).unwrap();
    g.tick(T0 + 30);
    g.wait_idle();
    g.tick(T0 + 700);
    g.wait_idle();
    g.tick(T0 + 840);
    g.wait_idle();
    assert!(!g.is_open());
    let pending_file = paths.state_dir.join(PENDING_FILE);
    let on_disk = std::fs::read_to_string(&pending_file).unwrap();
    assert!(on_disk.contains(key), "the waiting read is on disk: {on_disk}");
    assert_eq!(std::fs::metadata(&pending_file).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(log.exists());
    // Lunaris quits and starts again a while later: the read is resumed
    drop(g);
    let again = Arc::new(Games::new(Hypr::new(vec![out("[]")]), paths.state_dir.join(FILE), Vec::new, |_| {}).with_overlay(o).with_gate_busy(|| false));
    again.tick(T0 + 2000);
    again.wait_idle();
    assert!(!log.exists(), "read and deleted after the restart");
    assert!(again.summaries().pop().unwrap().fps_avg.is_some());
}

#[test]
fn waiting_reads_are_loaded_at_start_bounded_and_old_ones_dropped() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join(PENDING_FILE);
    let mk = |k: &str, end: i64| PendingFrames { key: k.into(), rec_key: k.into(), start_s: end - 600, end_s: end, floor_s: 0 };
    let mut list: Vec<PendingFrames> = (0..30).map(|i| mk(&format!("steam:{i}"), T0 - 60)).collect();
    list.push(mk("steam:old", T0 - 8 * 86_400));
    save_pending(&f, &list).unwrap();
    let got = load_pending(&f, T0);
    assert_eq!(got.len(), PENDING_MAX);
    assert!(got.iter().all(|p| p.key != "steam:old"));
    std::fs::write(&f, "garbage").unwrap();
    assert!(load_pending(&f, T0).is_empty());
}

#[test]
fn a_pending_read_loaded_from_the_file_is_read_when_no_game_is_open() {
    use crate::paths::Paths;
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::under(d.path());
    let o = Arc::new(overlay::Overlay::new(&paths).with_roots(&d.path().join("procroot"), &d.path().join("etc"), |_| None));
    let key = "steam:777";
    o.exes.learn(key, "wine-Racer", T0);
    // the previous run left a waiting read and its log
    let dir = o.log_dir(key).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join(frames::utc_log_name("wine-Racer", T0 + 20));
    let mut text = String::from("os,cpu\nx,y\nfps,frametime,elapsed\n");
    for i in 0..400 {
        text.push_str(&format!("50.0,20.000,{i}\n"));
    }
    std::fs::write(&log, text).unwrap();
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs((T0 + 600) as u64);
    std::fs::File::options().write(true).open(&log).unwrap().set_modified(t).unwrap();
    let line = summary::Line { key: key.into(), name: "Racer".into(), start_s: T0, duration_s: 700, ..Default::default() };
    summary::save(&paths.state_dir.join(summary::FILE), &[line]).unwrap();
    save_pending(&paths.state_dir.join(PENDING_FILE), &[PendingFrames { key: key.into(), rec_key: key.into(), start_s: T0, end_s: T0 + 700, floor_s: 0 }]).unwrap();
    let g = Arc::new(Games::new(Hypr::new(vec![out("[]")]), paths.state_dir.join(FILE), Vec::new, |_| {}).with_overlay(o).with_gate_busy(|| false));
    g.tick(T0 + 5000);
    g.wait_idle();
    let l = g.summaries().pop().unwrap();
    assert!((l.fps_avg.unwrap() - 50.0).abs() < 0.1, "{l:?}");
    assert_eq!(l.fps_s, Some(20), "400 samples at 50 ms");
    assert!(!log.exists());
    assert!(std::fs::read_to_string(paths.state_dir.join(PENDING_FILE)).unwrap().trim() == "[]", "the list is emptied once read");
}

#[test]
fn the_other_lists_learn_what_a_game_is_called_while_it_runs_and_afterwards() {
    let d = tempfile::tempdir().unwrap();
    proc_of(d.path(), 4003, "/usr/lib/wine/wine64-preloader", b"Z:\\g\\Racer.exe\0", b"SteamAppId=777\0");
    let (o, g) = overlay_rig(&d, vec![out(GAME_JSON), out("[]")]);
    let sorted = || {
        let mut v = g.known_names();
        v.sort();
        v
    };
    assert!(sorted().is_empty());
    g.tick(T0);
    g.wait_idle();
    let both = vec![("racer".to_string(), "Example Racer".to_string()), ("steam:777".into(), "Example Racer".into())];
    assert_eq!(sorted(), both, "the session is still open");
    // Another game with the same program file: the file no longer says which one it is.
    o.exes.learn("title:other", "wine-Racer", T0);
    g.lines.lock().unwrap().push(summary::Line { key: "title:other".into(), name: "Other Racer".into(), start_s: 1, duration_s: 600, ..Default::default() });
    assert_eq!(sorted(), both[1..]);
}

#[test]
fn overlay_state_follows_the_game_when_its_canonical_key_moves_from_a_title_to_a_steam_id() {
    // Session 1 is found by its title only; the owner turns the overlay and recording on. A later session of the
    // same name is found with a Steam app id, so the game's canonical key becomes steam:777. The panel must still
    // show what was set, and the frame history must go on in the same folder.
    let d = tempfile::tempdir().unwrap();
    proc_of(d.path(), 4003, "/usr/lib/wine/wine64-preloader", b"Z:\\g\\Racer.exe\0", b"");
    let (o, g) = overlay_rig(&d, vec![out(GAME_JSON), out(GAME_JSON), out("[]"), out(GAME_JSON), out(GAME_JSON), out("[]")]);
    for t in [0, 400, 700] {
        g.tick(T0 + t);
        g.wait_idle();
    }
    assert!(!g.is_open());
    let first = g.summaries();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].key, "title:example-racer");
    let p = o.preview("title:example-racer", overlay::Mode::Small, true, T0 + 710).unwrap();
    o.confirm(p.token.as_deref().unwrap(), T0 + 711).unwrap();
    let dir_before = o.log_dir("title:example-racer").unwrap();
    // Later: the same game, now with a Steam app id.
    proc_of(d.path(), 4003, "/usr/lib/wine/wine64-preloader", b"Z:\\g\\Racer.exe\0", b"SteamAppId=777\0");
    g.tick(T0 + 1500);
    g.wait_idle();
    assert!(g.is_open());
    g.tick(T0 + 2000);
    g.wait_idle();
    // The panel (asked by the new canonical key) still shows the overlay and recording as set, and the file as ours.
    let v = o.view("steam:777");
    assert_eq!((v.state, v.mode, v.record), ("ours", overlay::Mode::Small, true), "{v:?}");
    assert_eq!(o.active_mode("steam:777"), Some(1));
    assert!(o.recording("steam:777"));
    assert_eq!(o.log_dir("steam:777").unwrap(), dir_before, "the same log folder keeps being used");
    // A log written during the second session is found and read through the new key.
    let log = dir_before.join(frames::utc_log_name("wine-Racer", T0 + 1520));
    let mut text = String::from("os,cpu\nx,y\nfps,frametime,elapsed\n");
    for i in 0..300 {
        text.push_str(&format!("40.0,25.000,{i}\n"));
    }
    std::fs::write(&log, text).unwrap();
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs((T0 + 2200) as u64);
    std::fs::File::options().write(true).open(&log).unwrap().set_modified(t).unwrap();
    g.tick(T0 + 2300);
    g.wait_idle();
    g.tick(T0 + 2500);
    g.wait_idle();
    let last = g.summaries().pop().unwrap();
    assert_eq!(last.key, "steam:777");
    assert_eq!(last.overlay, Some(1), "{last:?}");
    assert!((last.fps_avg.unwrap() - 40.0).abs() < 0.1, "frame history continued: {last:?}");
    // And a change made now is filed once, under the game, not as a second copy.
    let p = o.preview("steam:777", overlay::Mode::Full, true, T0 + 2600).unwrap();
    let after = o.confirm(p.token.as_deref().unwrap(), T0 + 2601).unwrap();
    assert_eq!(after.mode, overlay::Mode::Full);
    assert_eq!(o.view("title:example-racer").mode, overlay::Mode::Full);
}

#[test]
fn the_panel_never_shows_off_while_a_marked_file_is_active() {
    // The settings are gone (lost, or filed under a key that no longer names the game), the marked file is there.
    let d = tempfile::tempdir().unwrap();
    proc_of(d.path(), 4003, "/usr/lib/wine/wine64-preloader", b"Z:\\g\\Racer.exe\0", b"SteamAppId=777\0");
    let (o, g) = overlay_rig(&d, vec![out(GAME_JSON), out("[]")]);
    g.tick(T0);
    g.wait_idle();
    let p = o.preview("steam:777", overlay::Mode::Full, true, T0 + 1).unwrap();
    o.confirm(p.token.as_deref().unwrap(), T0 + 2).unwrap();
    let paths = crate::paths::Paths::under(d.path());
    std::fs::remove_file(paths.state_dir.join(overlay::FILE)).unwrap();
    let again = overlay::Overlay::new(&paths).with_roots(&d.path().join("procroot"), &d.path().join("etc"), |_| None);
    again.exes.learn("steam:777", "wine-Racer", T0);
    let v = again.view("steam:777");
    assert_eq!((v.state, v.mode, v.record), ("ours", overlay::Mode::Full, true), "{v:?}");
    assert!(again.recording("steam:777"));
    assert_eq!(again.active_mode("steam:777"), Some(2));
}

// ---- games started through one launcher shortcut ----

/// Every game a non-Steam shortcut starts carries the shortcut's own number (2147483648 and above).
const SHORTCUT: &str = "steam_app_3000000000";

fn at_pid(title: &str, pid: i64) -> Window {
    Window { class: SHORTCUT.into(), title: title.into(), fullscreen: 2, pid: Some(pid) }
}

#[test]
fn a_launcher_is_never_a_game() {
    for title in ["Battle.net", "Battle.net Login", "EA app", "Ubisoft Connect", "Epic Games Launcher", "GOG GALAXY 2.0", "Rockstar Games Launcher", "Riot Client", "HoYoPlay"] {
        assert_eq!(recognise(&at_pid(title, 9), &[]), None, "{title}");
        assert_eq!(recognise(&win("steam_proton", title, 2), &[]), None, "{title}");
        assert_eq!(recognise(&win("x", title, 2), &[known(title, &[])]), None, "{title}: even when the Apps page lists it as a game");
    }
    assert!(recognise(&at_pid("Example Quest", 9), &[]).is_some(), "a real fullscreen game still counts");
    assert!(recognise(&at_pid("", 9), &[]).is_some());
}

#[test]
fn two_games_of_one_shortcut_are_two_games_and_a_changing_title_is_one() {
    let g = |title: &str, pid| recognise(&at_pid(title, pid), &[]);
    let mut t = Tracker::default();
    assert!(t.observe(T0, g("Example Quest", 9)).is_none());
    // Menus, levels and a frame counter in the title: the same process, the same session.
    for (i, title) in ["Example Quest - Level 3", "Example Quest - 60 fps", "Main menu"].iter().enumerate() {
        assert!(t.observe(T0 + 200 * (i as i64 + 1), g(title, 9)).is_none(), "{title}");
    }
    // It restarts itself (a new process, the same title): still the same session.
    assert!(t.observe(T0 + 700, g("Example Quest", 10)).is_none());
    let first = t.observe(T0 + 760, g("Example Racer", 11)).expect("another game ends the first session");
    assert_eq!((first.key.as_str(), first.name.as_str(), first.duration_s), ("title:example-quest", "Example Quest", 700));
}

#[test]
fn a_shortcut_number_is_not_a_steam_app_id() {
    use super::appid::id_in;
    assert_eq!(id_in(b"SteamAppId=3000000000\0", b""), None);
    assert_eq!(id_in(b"", b"reaper\0AppId=3000000000\0"), None);
    assert_eq!(id_in(b"SteamAppId=777\0", b""), Some("777".into()));
    assert_eq!(summary::game_key(SHORTCUT, "Example Quest"), "title:example-quest");
    assert_eq!(summary::game_key("steam_app_0", "Example Quest"), "title:example-quest");
}

#[test]
fn sessions_saved_under_a_shortcut_number_keep_their_names_and_hours_apart() {
    let line = |key: &str, name: &str, start_s: i64| summary::Line { key: key.into(), name: name.into(), start_s, duration_s: 3600, ..Default::default() };
    let old = "steam:3000000000";
    let lines = vec![line(old, "Battle.net", T0), line(old, "Example Quest", T0 + 1), line(old, "Example Racer", T0 + 2), line("title:example-quest", "Example Quest - 144 FPS", T0 + 3)];
    let rows = summary::list_games(&lines, T0 + 10_000);
    let got: Vec<(&str, &str, u32)> = rows.iter().map(|r| (r.key.as_str(), r.name.as_str(), r.sessions)).collect();
    assert_eq!(got, [("title:example-quest", "Example Quest - 144 FPS", 2), ("title:example-racer", "Example Racer", 1), ("title:battle-net", "Battle.net", 1)]);
    assert_eq!(summary::sessions_of(&lines, "title:example-racer").len(), 1);
    assert!(!summary::sessions_of(&lines, old).is_empty(), "an old link still opens a game");
    // What was filed under the shared number (overlay choice, program) belongs to no one game.
    assert_eq!(summary::stored_keys(&lines, "title:example-racer"), ["title:example-racer"]);
    assert_eq!(summary::stored_keys(&lines, "title:example-quest"), ["title:example-quest"]);
    // A shortcut that only ever started one game keeps what was filed for it.
    let one = vec![line(old, "Example Quest", T0)];
    assert_eq!(summary::stored_keys(&one, "title:example-quest"), [old, "title:example-quest"]);
}

#[test]
fn a_frame_counter_in_a_title_is_not_part_of_the_name() {
    for t in ["Example Racer - 60 fps", "Example Racer | 144 FPS", "Example Racer (59.9 FPS)", "Example Racer 60fps", "Example Racer - FPS: 60"] {
        assert_eq!(summary::title_base(t), "example-racer", "{t}");
    }
    assert_eq!(summary::title_base("Portal 2 - 60 fps"), "portal-2");
    assert_eq!(summary::title_base("Pure FPS"), "pure-fps");
}

#[test]
fn a_launcher_window_of_any_title_is_known_by_its_program() {
    let d = tempfile::tempdir().unwrap();
    proc_of(d.path(), 4003, "/usr/lib/wine/wine64-preloader", b"C:\\x\\Battle.net.exe\0", b"");
    let json = r#"[{"class":"steam_app_3000000000","title":"Friends","fullscreen":2,"workspace":{"id":3},"pid":4003}]"#;
    let (_o, g) = overlay_rig(&d, vec![out(json)]);
    g.tick(T0);
    g.wait_idle();
    assert!(!g.is_open(), "no session, so nothing is held back");
}

#[test]
fn a_shortcut_game_with_no_title_yet_takes_the_first_one_that_appears() {
    let g = |title: &str, pid| recognise(&at_pid(title, pid), &[]);
    let mut t = Tracker::default();
    t.observe(T0, g("", 9));
    t.observe(T0 + 60, g("Example Quest", 9));
    t.observe(T0 + 400, g("", 9));
    let r = t.observe(T0 + 1000, None).expect("closed");
    assert_eq!((r.key.as_str(), r.name.as_str()), ("title:example-quest", "Example Quest"));
}

#[test]
fn a_game_with_no_title_at_all_is_named_by_its_program_and_never_merged_for_having_none() {
    let g = |pid| recognise(&at_pid("", pid), &[]);
    let mut t = Tracker::default();
    t.observe(T0, g(9));
    t.set_program(&format!("{SHORTCUT}#9"), &appid::Program::Name("wine-Quest".into()));
    let first = t.observe(T0 + 400, g(10)).or_else(|| t.observe(T0 + 500, None));
    assert!(first.is_none(), "one look apart: too short to keep");
    let mut t = Tracker::default();
    t.observe(T0, g(9));
    t.set_program(&format!("{SHORTCUT}#9"), &appid::Program::Name("wine-Quest".into()));
    t.observe(T0 + 600, g(9));
    let a = t.observe(T0 + 610, g(10)).expect("another process, neither with a name: another game");
    assert_eq!((a.key.as_str(), a.name.as_str()), ("title:quest", "Quest"));
    t.observe(T0 + 1200, g(10));
    let b = t.observe(T0 + 2000, None).expect("closed");
    assert_eq!((b.key.as_str(), b.name.as_str()), (format!("title:unnamed-{}", T0 + 610).as_str(), "Unnamed game"));
    // Two such sessions stay two entries.
    let c = Record { key: format!("title:unnamed-{}", T0 + 9000), start_s: T0 + 9000, ..b.clone() };
    let lines = vec![summary::line_of(&b), summary::line_of(&c)];
    assert_eq!(summary::list_games(&lines, T0 + 10_000).len(), 2);
}

#[test]
fn without_a_process_number_two_games_in_a_row_are_two_sessions() {
    let g = |title: &str| recognise(&Window { pid: None, ..at_pid(title, 9) }, &[]);
    let mut t = Tracker::default();
    t.observe(T0, g("Example Quest"));
    t.observe(T0 + 600, g("Example Quest"));
    let a = t.observe(T0 + 610, g("Example Racer")).expect("another game");
    assert_eq!(a.name, "Example Quest");
}

#[test]
fn a_launcher_saved_under_the_number_does_not_make_it_shared() {
    let line = |name: &str, start_s: i64| summary::Line { key: "steam:3000000000".into(), name: name.into(), start_s, duration_s: 3600, ..Default::default() };
    let lines = vec![line("Battle.net", T0), line("Example Quest", T0 + 1)];
    assert_eq!(summary::stored_keys(&lines, "title:example-quest"), ["steam:3000000000", "title:example-quest"]);
}
