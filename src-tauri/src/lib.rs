//! Lunaris library crate. Later tasks add their modules here.

pub mod actionlog;
pub mod alerts;
pub mod advice;
pub mod ask;
pub mod apps;
pub mod batterylog;
pub mod busy;
pub mod changes;
pub mod clean;
pub mod commands;
pub mod commands_convert;
pub mod commands_quit;
pub mod commands_v5;
pub mod commands_v7;
pub mod config;
pub mod convert;
pub mod devbat;
pub mod diagnose;
pub mod dupes;
pub mod crashes;
pub mod elevate;
pub mod engine;
pub mod flatparts;
pub mod gate;
pub mod health;
pub mod heat;
pub mod heatwatch;
pub mod history;
pub mod hub;
pub mod lifecycle;
pub mod logs;
pub mod messages;
pub mod lowbattery;
pub mod memtrim;
pub mod mini;
pub mod mounting;
pub mod netwatch;
pub mod night;
pub mod notify;
pub mod onscreen;
pub mod paths;
pub mod procs;
pub mod quiet;
pub mod ready;
pub mod report;
pub mod runner;
pub mod scan;
pub mod services;
pub mod size;
pub mod snapshots;
pub mod startup;
pub mod sample;
pub mod scrub;
pub mod sensors_unlock;
pub mod sampler;
pub mod theme;
pub mod trashcan;
pub mod tray;
pub mod traylook;
pub mod updates;
pub mod gameleft;
pub mod games;
pub mod letter;
pub mod tempbase;
pub mod timeutil;
pub mod told;
pub mod worker;

use sampler::Sampler;
use std::sync::Arc;
use tauri::Manager;

/// Refuse to run with administrator rights.
pub fn startup_check(euid: u32) -> Result<(), String> {
    if euid == 0 {
        Err("Lunaris must not run as root.".to_string())
    } else {
        Ok(())
    }
}

/// True when `--hidden` is among the arguments.
pub fn parse_hidden<I: IntoIterator<Item = String>>(args: I) -> bool {
    args.into_iter().any(|a| a == "--hidden")
}

/// The main window is shown or hidden. The sampler stays at its quick pace while the mini window
/// is still up; the scan map and the window's own timers follow the main window alone.
fn set_visible(app: &tauri::AppHandle, v: bool) {
    match app.try_state::<Arc<mini::ViewState>>() {
        Some(vs) => {
            vs.set_main(v, |s| set_pace(app, s));
        }
        None => set_pace(app, mini::Shown { main: v, ..Default::default() }),
    }
    if let Some(s) = app.try_state::<Arc<scan::ScanState>>() {
        s.window_hidden(!v);
    }
    tell_page(app);
}

fn set_pace(app: &tauri::AppHandle, shown: mini::Shown) {
    if let Some(s) = app.try_state::<Arc<Sampler>>() {
        s.set_visible(shown.sampler_visible());
    }
}

/// Nobody can see the open main window, or somebody can again (`onscreen`). The page and the readings rest as if it were
/// closed. What closing it lets go of after a while (a duplicate check, the scan map) stays: `ScanState` hears nothing.
fn set_away(app: &tauri::AppHandle, v: bool) {
    if app.try_state::<Arc<mini::ViewState>>().is_some_and(|vs| vs.set_away(v, |s| set_pace(app, s))) {
        tell_page(app);
    }
}

/// The window's pages stop (or restart) every timer of their own. The state is read with the lock held, so when two
/// threads change it at the same moment, the last word the page hears is the true one.
fn tell_page(app: &tauri::AppHandle) {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(vs) = app.try_state::<Arc<mini::ViewState>>() {
        let _ = tauri::Emitter::emit(app, vs.get().word(), ());
    }
}

/// Whether a password-asking action (a password window or an elevated job) holds the gate.
fn gate_busy(app: &tauri::AppHandle) -> bool {
    app.try_state::<gate::PromptGate>().is_some_and(|g| g.busy().is_some())
}

/// Whether something is under way that leaving would cut off: the gate, or a move to the trash.
fn quit_held(app: &tauri::AppHandle) -> bool {
    gate_busy(app) || lifecycle::TRASH_MOVES.busy()
}

/// Whether a question to Claude is under way.
fn asking(app: &tauri::AppHandle) -> bool {
    app.try_state::<Arc<ask::AskStore>>().is_some_and(|a| a.busy())
}

/// The owner asked to quit (the tray's Quit, Settings, the quick jump). Leaves at once when nothing is
/// waiting; otherwise remembers the wish, tells the owner in the window, and
/// the watcher leaves when the gate clears. Nothing is ever killed.
pub(crate) fn request_quit(app: &tauri::AppHandle) {
    if let Some(q) = app.try_state::<QuitState>() {
        q.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    // From now on no new password-asking job may start.
    if let Some(g) = app.try_state::<gate::PromptGate>() {
        g.set_closing();
    }
    if lifecycle::may_exit(quit_held(app)) == lifecycle::ExitDecision::Exit {
        app.exit(0);
    } else {
        tell_busy(app);
    }
}

fn tell_busy(app: &tauri::AppHandle) {
    show_main(app);
    let _ = tauri::Emitter::emit(app, "quit-blocked", lifecycle::QUIT_BUSY_MESSAGE);
}

/// "The owner asked to quit" (set by Quit, read by the watcher thread).
#[derive(Default)]
pub struct QuitState(std::sync::atomic::AtomicBool);

pub(crate) fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub(crate) fn show_main(app: &tauri::AppHandle) {
    show_window(app, true);
}

/// `show_main` for a moment nobody asked for the window: it opens without taking the focus. X11 desktops follow that;
/// under Wayland a window cannot ask for it, and the desktop decides.
pub(crate) fn show_main_quietly(app: &tauri::AppHandle) {
    show_window(app, false);
}

fn show_window(app: &tauri::AppHandle, focus: bool) {
    set_visible(app, true);
    if let Some(h) = app.try_state::<Arc<hub::AlertHub>>() {
        h.mark_shown(now_s());
    }
    if let Some(w) = app.get_webview_window("main") {
        let gtk = w.clone();
        let _ = w.run_on_main_thread(move || {
            use webkit2gtk::glib::prelude::ObjectExt;
            if let Ok(g) = gtk.gtk_window() {
                g.set_property("focus-on-map", focus);
            }
        });
        if focus {
            let _ = w.unminimize();
        }
        let _ = w.show();
        if focus {
            let _ = w.set_focus();
        }
    }
}

pub(crate) fn hide_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    set_visible(app, false);
}

/// `--print-sample`: read the machine twice, a second apart, print the second
/// reading as JSON. Used to check the readings against other tools.
pub fn print_sample() {
    let devices = std::sync::Arc::new(devbat::Devices::new("/".into(), std::sync::Arc::new(runner::RealRunner)));
    devices.ask_upower(now_s());
    let mut c = sample::Collector::system(std::sync::Arc::new(sample::cards::Cards::new("/".into()))).with_devices(devices);
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    c.collect(now());
    std::thread::sleep(std::time::Duration::from_secs(1));
    let s = c.collect(now());
    println!("{}", serde_json::to_string_pretty(&s).unwrap_or_default());
}

/// `--test-alert <disk|heat|memory|health>`: deliver one sample "not good" alert
/// (notification and sound), wait for the sound, and return.
pub fn test_alert_cli(name: &str) -> Result<(), String> {
    let kind = commands::kind_from_name(name).ok_or_else(|| format!("unknown alert kind: {name}"))?;
    let paths = paths::Paths::from_env();
    let (cfg, state) = (config::load_config(&paths), config::State::default());
    let ev = commands::sample_alarm(kind);
    notify::deliver(&ev, &cfg, &state, now_s(), false, &notify::DesktopNotifier, &runner::RealRunner, &paths, &notify::bundled_sounds_dir(&paths));
    Ok(())
}

/// Two small background jobs: leave once a requested Quit is no longer blocked, and let go of what the
/// window no longer needs after it has been hidden: a duplicate check and its findings after one minute,
/// the scan map after ten (`lifecycle::TREE_KEEP`). A big drop is followed by a trim of freed memory, once
/// per hiding for the one-minute step too (the window's own memory is still given back).
fn watch_lifetime(app: tauri::AppHandle, scan_state: Arc<scan::ScanState>, trashcan: Arc<trashcan::Trashcan>, dupes: Arc<dupes::DupeStore>) {
    std::thread::spawn(move || {
        let mut ticks = 0u32;
        let mut trimmed_this_hiding = false;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let requested = app.try_state::<QuitState>().is_some_and(|q| q.0.load(std::sync::atomic::Ordering::SeqCst));
            if lifecycle::quit_now(requested, quit_held(&app)) {
                app.exit(0);
            }
            ticks += 1;
            // Every ten seconds.
            if ticks.is_multiple_of(20) {
                let hidden_for = scan_state.hidden_for(std::time::Instant::now());
                if lifecycle::should_drop_dupes(hidden_for) {
                    dupes.drop_everything();
                }
                match hidden_for {
                    Some(d) if d >= lifecycle::DUPES_KEEP => {
                        if !trimmed_this_hiding {
                            trimmed_this_hiding = true;
                            memtrim::trim_later();
                        }
                    }
                    _ => trimmed_this_hiding = false,
                }
            }
            if ticks.is_multiple_of(60) && scan_state.drop_stale_tree(std::time::Instant::now(), trashcan.has_live_token()) {
                memtrim::trim_later();
            }
        }
    });
}

/// The "leftovers over 1 GB" line on the Overview. Measured now and then in the
/// background (never while the Overview asks), and read from the last result.
fn clean_look(hub: &Arc<hub::AlertHub>, shared: Arc<hub::Shared>, bytes: Arc<std::sync::atomic::AtomicU64>) {
    use std::sync::atomic::Ordering;
    const ONE_GB: u64 = 1_000_000_000;
    let seen = bytes.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(120));
        let mut reported = false;
        loop {
            let cfg = shared.config.read().unwrap_or_else(|e| e.into_inner()).clone();
            // A panic in the measure must not end the hourly job: say so once and carry on.
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| clean::leftovers_bytes(&shared.paths, &cfg, &runner::RealRunner))) {
                Ok(n) => seen.store(n, Ordering::Relaxed),
                Err(_) if !reported => {
                    reported = true;
                    eprintln!("lunaris: measuring the leftovers failed; trying again in an hour");
                }
                Err(_) => {}
            }
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    });
    hub.add_look_provider(Box::new(move || {
        let n = bytes.load(Ordering::Relaxed);
        if n < ONE_GB {
            return vec![];
        }
        vec![notify::Look { id: "leftovers".into(), text: format!("About {} of leftovers can be cleaned up", size::bytes(n)), page: "cleanup".into() }]
    }));
}

/// Drive health: the "Worth a look" lines (drives worse than healthy, low
/// wireless batteries) and the hourly read that raises the health alert.
/// One thread, panic-guarded; a read that is still running is never doubled.
fn drive_health_jobs(hub: Arc<hub::AlertHub>, reader: Arc<health::Reader>, sampler: Arc<Sampler>, selftests: Arc<health::selftest::SelfTests>, checks: Arc<scrub::Checks>, wear: Arc<health::wearlog::WearLog>, busy: impl Fn() -> bool + Send + 'static) {
    let (r, s) = (reader.clone(), sampler);
    hub.add_look_provider(Box::new(move || {
        let mut v = health::drive_looks(&r.latest());
        v.extend(s.latest().map(|x| health::battery_looks(&x.batteries)).unwrap_or_default());
        v
    }));
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(45));
        let mut was_retry = false;
        loop {
            let wait = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let read = reader.read();
                // Only a reading of this moment may raise the alert; a stale one never does.
                if let Some(drives) = read.current() {
                    // A self-test that ended since the last look is noticed here (logged once).
                    selftests.note_drives(drives, now_s());
                    hub.check_drive_health(drives, now_s());
                    wear.note(drives, now_s(), &timeutil::local_offset_s, &busy);
                }
                health::next_check(&read, was_retry)
            }))
            .unwrap_or((health::CHECK_EVERY, false));
            was_retry = wait.1;
            // Shorter when a check of the files ends meanwhile.
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| checks.rest(wait.0, &std::thread::sleep, &now_s, &busy))).is_err() {
                std::thread::sleep(wait.0);
            }
        }
    });
}

pub fn run(hidden: bool) {
    tauri::Builder::default()
        // Must be the first plugin: a second launch shows this window and exits.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            // A second launch from the autostart entry (`--hidden`) must not pop the window up.
            if lifecycle::second_launch_shows(&argv) {
                show_main(app);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![commands::get_latest, commands::get_history, commands::drives_health, commands::drive_checked, commands::selftest_start, commands::selftest_stop, commands::selftest_status, commands::test_alert, commands::top_programs, commands::memory_detail, commands::ready_to_play, commands::end_program, commands::busy_list, commands::get_autostart, commands::set_autostart, commands::start_line_check, commands::scan_home, commands::scan_whole_drive, commands::scan_status, commands::storage_list, commands::cancel_scan, commands::big_files, commands::logs_summary, commands::logs_raw, commands::logs_context, commands::logs_ignore, commands::logs_unignore, commands::open_in_file_manager, commands::trash_preview, commands::trash_confirm, commands::trash_batch_preview, commands::trash_batch_confirm, commands::trash_cancel, commands::get_theme, commands::get_night, commands::get_config, commands::set_config, commands::heat_levels, commands::get_settings_info, commands::open_action_log, commands::clean_preview, commands::clean_describe, commands::clean_execute, commands::settings_are_fine, commands::is_window_visible, commands::toggle_mini, commands::close_mini, commands::show_overview, commands::mini_rule, commands::report_preview, commands::report_save, commands::snap_configs, commands::snap_load, commands::snap_cached, commands::snap_delete_preview, commands::snap_delete_confirm, commands::snap_create, commands::unlock_info, commands::unlock_status, commands::unlock_try, commands::startup_info, commands::startup_switch_preview, commands::startup_switch_confirm, commands::startup_undo, commands::startup_open_in_editor, commands::history_range, commands::history_summary, commands::week_summary, commands::updates_view, commands::updates_check_now, commands::news_view, commands::news_way_back, commands::news_open, commands::restart_view, commands::left_files, commands::left_file_diff, commands::firmware_view, commands::apps_list, commands::apps_remove_preview, commands::apps_remove_confirm, commands::apps_leftovers, commands::apps_leftovers_preview, commands::apps_leftovers_confirm, commands::advice_list, commands::advice_hide, commands::advice_hidden, commands::advice_show_again, commands::mount_list, commands::mount_start, commands::unmount_start, commands::network_poll, commands::network_close, commands::network_week, commands::dupes_start, commands::dupes_status, commands::dupes_results, commands::dupes_cancel, commands::dupes_clear, commands::dupes_remove_preview, commands::dupes_remove_confirm, commands_v5::games_list, commands_v5::games_can_see, commands_v5::game_sessions_of, commands_v5::temp_baseline, commands_v5::battery_devices, commands_v5::battery_unlisted, commands_v5::battery_history, commands_v5::changes_timeline, commands_v5::game_overlay_view, commands_v5::game_overlay_preview, commands_v5::game_overlay_confirm, commands_v5::game_overlay_open_folder, commands_v5::fixit_open, commands_v5::fixit_explain, commands_convert::convert_candidates, commands_convert::convert_choose, commands_convert::convert_view, commands_convert::convert_act, commands_convert::convert_trash_preview, commands_convert::convert_trash_confirm, commands_convert::convert_card, commands_v5::game_page, commands_v5::letter_status, commands_v5::letter_get, commands_v5::letter_dismiss, commands::mute_alerts, commands::set_mini_view, commands_v7::diagnose_check, commands_v7::logs_ignore_many, commands_v7::ask_status, commands_v7::ask_forget, commands_v7::ask_forget_all, commands_v7::ask_stop_allowing, commands_v7::ask_test_again, commands_v7::ask_preview, commands_v7::ask_reselect, commands_v7::ask_send, commands_v7::ask_cancel, commands_v7::ask_close, commands_quit::tray_there, commands_quit::quit_note, commands_quit::quit_app, commands_quit::close_dialog_up, commands_quit::set_close_keeps, commands_quit::close_answer, commands::messages_list, commands::services_look, commands::service_ask, commands::service_start, commands::files_checks, commands::files_check_start, commands::files_check_stop, commands::is_window_away])
        .setup(move |app| {
            let paths = paths::Paths::from_env();
            runner::clean_old_run_files(&paths.state_dir.join("run"), std::time::SystemTime::now());
            let (cfg, state, trouble) = config::load_startup(&paths);
            let shared = Arc::new(hub::Shared::new(paths.clone(), cfg, state, trouble));
            let alert_hub = Arc::new(hub::AlertHub::new(shared.clone(), Arc::new(notify::DesktopNotifier), Arc::new(runner::RealRunner), notify::bundled_sounds_dir(&paths)));
            alert_hub.ensure_installed(now_s());
            tray::repair_autostart(&paths);
            app.manage(shared.clone());
            app.manage(Arc::new(diagnose::CheckStore::default()));
            app.manage(Arc::new(ask::AskStore::default()));
            app.manage(Arc::new(ask::remember::Remembered::open(paths.state_dir.join(ask::remember::FILE))));
            app.manage(Arc::new(ask::probe::Probed::open(paths.state_dir.join(ask::probe::FILE))));
            app.manage(Arc::new(advice::Seen::default()));
            app.manage(Arc::new(commands::ProcState::default()));
            let trashcan = Arc::new(trashcan::Trashcan::default());
            app.manage(trashcan.clone());
            app.manage(QuitState::default());
            app.manage(Arc::new(traylook::Tray::default()));
            app.manage(commands_quit::QuestionUp::default());
            app.manage(Arc::new(startup::switch::Switcher::default()));
            // Never two password prompts at once: every password-asking job takes this one gate.
            let prompt_gate = gate::PromptGate::new();
            app.manage(prompt_gate.clone());
            let scan_state = Arc::new(scan::ScanState::new(Arc::new(runner::RealRunner), prompt_gate.clone()));
            let prompt_gate_for_snapshots = prompt_gate.clone();
            let prompt_gate_for_selftest = prompt_gate.clone();
            let prompt_gate_for_files = prompt_gate.clone();
            let prompt_gate_for_mounting = prompt_gate.clone();
            app.manage(Arc::new(sensors_unlock::Unlocker::new(prompt_gate.clone())));
            app.manage(Arc::new(services::Again::new(prompt_gate.clone())));
            let clean_store = Arc::new(clean::PreviewStore::new(prompt_gate));
            clean_look(&alert_hub, shared.clone(), clean_store.leftovers_counter());
            app.manage(clean_store);
            app.manage(Arc::new(snapshots::SnapStore::new(prompt_gate_for_snapshots)));
            app.manage(scan_state.clone());
            scan_state.window_hidden(hidden);
            app.manage(alert_hub.clone());
            app.manage(Arc::new(report::ReportStore::default()));
            app.manage(Arc::new(netwatch::Watch::default()));
            app.manage(Arc::new(history::WeekCache::default()));
            let dupe_store = Arc::new(dupes::DupeStore::default());
            app.manage(dupe_store.clone());
            watch_lifetime(app.handle().clone(), scan_state, trashcan, dupe_store);
            app.manage(Arc::new(mini::ViewState::new(!hidden)));
            shared.heat.set_cpu(heat::cpu_limit(std::path::Path::new("/")));
            let fan_watch = advice::fanwatch::FanWatch::new(sample::hwmon::cpu_crit_c(std::path::Path::new("/"))).built_for(shared.heat.cpu().map(|l| l.max));
            // What each fan did in the last weeks: one that always turned is missed when it stands still.
            let fan_watch = Arc::new(fan_watch.remembering(paths.state_dir.join(advice::fandays::FILE), Box::new(|id| sample::hwmon::place_of(std::path::Path::new("/"), id))));
            app.manage(fan_watch.clone());
            // Batteries of connected devices from UPower and HeadsetControl: the sampler only merges their last answers.
            let devices = Arc::new(devbat::Devices::new("/".into(), Arc::new(runner::RealRunner)));
            app.manage(devices.clone());
            // Before the first reading: from now on free space counts as `df` does (see `history::one_rule`).
            shared.space_since(now_s());
            // Which graphics cards may be asked: a laptop's second one is left to sleep.
            let cards = Arc::new(sample::cards::Cards::new("/".into()));
            let sampler = Sampler::start(app.handle().clone(), sample::Collector::system(cards.clone()).with_devices(devices.clone()).with_heat(shared.heat.clone()).with_tried(Box::new({ let s = shared.clone(); move || s.drivers_tried() })).with_expected_fans(Box::new({ let w = fan_watch.clone(); move |id, label, t_ms| w.expects(id, label, t_ms) })), !hidden);
            // The checks of a Btrfs drive's files: read from the system's log; started and stopped behind the same gate.
            let file_checks = Arc::new(scrub::Checks::new(Arc::new(runner::RealRunner), prompt_gate_for_files, paths.clone(), alert_hub.install_salt(), health::fscount::Places::system(), "/".into()));
            app.manage(file_checks.clone());
            alert_hub.set_file_checks(file_checks.clone());
            let health_reader = Arc::new(health::Reader::new(Arc::new(runner::RealRunner), health::READ_LIMIT, alert_hub.install_salt()).with_counts(health::fscount::Places::system(), {
                let hub = alert_hub.clone();
                Arc::new(move || hub.fs_counts())
            }).with_checks({
                let checks = file_checks.clone();
                Arc::new(move || checks.briefs())
            }));
            app.manage(health_reader.clone());
            // Drive self-tests go through the system's own drive service (its own password window), behind the same gate.
            let selftests = Arc::new(health::selftest::SelfTests::new(prompt_gate_for_selftest, Arc::new(health::selftest::BusctlBus::new(Arc::new(runner::RealRunner), alert_hub.install_salt())), paths.clone()));
            app.manage(selftests.clone());
            // Mounting goes through the same drive service and the same gate, with the same prompt rules.
            let mounting_service = Arc::new(mounting::Mounting::new(prompt_gate_for_mounting, Arc::new(mounting::BusctlMountBus::new(Arc::new(runner::RealRunner))), paths.clone(), alert_hub.install_salt()));
            app.manage(mounting_service.clone());
            // The drive conversion helper reads and copies files and shows commands; it formats nothing.
            app.manage(convert::Convert::new(paths.clone(), alert_hub.install_salt(), mounting_service, Arc::new(convert::fsview::RealFs)));
            let wear = Arc::new(health::wearlog::WearLog::open(paths.state_dir.join(health::wearlog::FILE)));
            app.manage(wear.clone());
            let ah = app.handle().clone();
            drive_health_jobs(alert_hub.clone(), health_reader, sampler.clone(), selftests, file_checks, wear, move || gate_busy(&ah) || ah.try_state::<Arc<games::Games>>().is_some_and(|g| g.is_open()));
            // Once a minute: which known apps are running (for "last used"); needs no thread of its own.
            let apps_cache = Arc::new(apps::AppsCache::default());
            app.manage(apps_cache.clone());
            app.manage(Arc::new(busy::Busy::new(
                Box::new(busy::HyprWindows::new(Arc::new(runner::RealRunner))),
                Box::new(busy::NvmlProcs::new(cards)),
                {
                    // Program file names of the apps the desktop knows (desktop entries), from the Apps page's list.
                    let cache = apps_cache.clone();
                    Box::new(move || cache.get().map(|i| i.apps.into_iter().flat_map(|a| a.programs).filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect()).unwrap_or_default())
                },
            )
            .with_names(procs::Names::real().clone())));
            app.manage(Arc::new(apps::remove::Remover::default()));
            app.manage(Arc::new(apps::leftovers::LeftoverStore::new(&paths.home)));
            let noter = Arc::new(
                apps::Noter::new(shared.clone(), apps_cache.clone(), {
                    let s = sampler.clone();
                    Box::new(move || s.is_visible())
                })
                .with_gate_busy({
                    let h = app.handle().clone();
                    move || gate_busy(&h)
                }),
            );
            app.manage(noter.clone());
            sampler.subscribe(Box::new(move |_| noter.tick(now_s())));
            // Waiting package updates: a check at most every six hours on a worker, never while a password window is open.
            let updates = Arc::new(
                updates::Updates::new(Arc::new(runner::RealRunner), "/var/log/pacman.log".into(), "/usr/bin/paru".into())
                    .with_yay("/usr/bin/yay".into())
                    .with_flatpak(vec!["/var/lib/flatpak".into(), paths.home.join(".local/share/flatpak")])
                    .with_foreign_probe()
                    .with_pacman_db("/var/lib/pacman/local".into())
                    .with_gate_busy({
                        let h = app.handle().clone();
                        move || gate_busy(&h)
                    })
                    .with_detail_log({
                        let sh = shared.clone();
                        move |now, raw| {
                            // The tool's own words, with the home folder and user name left out.
                            let message = format!("The update check failed: {}", report::scrub::scrub(raw, &commands::scrub_ctx(&sh)));
                            let entry = actionlog::ActionEntry { time: now, action: "update check".into(), target: "checkupdates".into(), freed_bytes: 0, ok: false, message };
                            let _ = actionlog::append(&sh.paths, &entry);
                        }
                    }),
            );
            app.manage(updates.clone());
            app.manage(Arc::new(updates::news::News::new(Arc::new(updates::news::UreqFetcher::new()), paths.state_dir.join(updates::news::CACHE_FILE), "/var/log/pacman.log".into())));
            sampler.subscribe(Box::new(move |_| updates.tick(now_s())));
            // ---- Version 12: restart, settings files left by updates, firmware ----
            app.manage(Arc::new(updates::restart::RestartWatch::new("/".into())));
            let left = Arc::new(updates::leftfiles::LeftFiles::new("/etc".into(), "/usr/bin/pacman".into(), "/usr/bin/pacdiff".into(), "/var/log/pacman.log".into(), Arc::new(runner::RealRunner)));
            let firmware = Arc::new(updates::firmware::Firmware::new(updates::firmware::FWUPDMGR.into(), "/var/lib/fwupd".into(), paths.state_dir.join(updates::firmware::FILE), Arc::new(runner::RealRunner)));
            app.manage(left.clone());
            app.manage(firmware.clone());
            let ah = app.handle().clone();
            sampler.subscribe(Box::new(move |_| {
                let playing = gate_busy(&ah) || ah.try_state::<Arc<games::Games>>().is_some_and(|g| g.is_open());
                left.tick(now_s(), playing);
                firmware.tick(now_s(), playing);
            }));
            // After an update: the package log is looked at every ten minutes on a worker; fifteen minutes after
            // the first start-up following an update, what is newly failing is compared with before.
            let after_update = Arc::new(
                updates::after::AfterUpdate::new(
                    shared.clone(),
                    Arc::new(runner::RealRunner),
                    "/var/log/pacman.log".into(),
                    logs::boot_time_s,
                    {
                        let hub = alert_hub.clone();
                        move |title, body, now| {
                            hub.after_update_notice(title, body, now);
                        }
                    },
                )
                .with_gate_busy({
                    let h = app.handle().clone();
                    move || gate_busy(&h)
                }),
            );
            sampler.subscribe(Box::new(move |_| after_update.tick(now_s())));
            // Game sessions: the active window is looked at on a worker (every minute, every 30 s while a game is
            // fullscreen); the sampler only hands over its readings. Nothing is ever shown or notified from here.
            let games = Arc::new(
                games::Games::new(
                    Arc::new(runner::RealRunner),
                    paths.state_dir.join(games::FILE),
                    {
                        let cache = apps_cache.clone();
                        move || {
                            cache.get().map(|i| i.apps.into_iter().filter(|a| a.origin == apps::Origin::Game).map(|a| games::KnownGame { programs: a.programs.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect(), name: a.name }).collect()).unwrap_or_default()
                        }
                    },
                    {
                        let hub = alert_hub.clone();
                        move |open| hub.set_game_open(open)
                    },
                )
                .with_gate_busy({
                    let h = app.handle().clone();
                    move || gate_busy(&h)
                })
                // The in-game overlay's files and frame logs (version 5, stage 3).
                .with_overlay(Arc::new(games::overlay::Overlay::new(&paths)))
                // Once, when a session opens, on the probe worker: what could be in the way, kept for the recap only.
                .with_start_check({
                    let h = app.handle().clone();
                    move |pid| Some(ready::lines(&commands::ready_now(&h, ready::Starting::Game(pid)).findings))
                }),
            );
            app.manage(games.clone());
            // Every list calls a game what the Games page calls it.
            procs::Names::real().set_games({
                let g = games.clone();
                Box::new(move || g.known_names())
            });
            // Frame logs older than a week (left by a game that never ended cleanly) are swept once at start.
            if let Some(o) = games.overlay().cloned() {
                worker::spawn("frame-log-sweep", move || {
                    o.sweep(now_s());
                });
            }
            // Before a quiet notice or a sound, the hub asks for a look at most ten seconds old (on its own
            // worker, never the sampler's), so a game that started a moment ago is known.
            {
                let g = games.clone();
                alert_hub.set_game_refresh(move || g.refresh_if_stale(now_s(), 10));
            }
            {
                let g = games.clone();
                sampler.subscribe(Box::new(move |s| g.feed(s)));
            }
            sampler.subscribe(Box::new(move |_| games.tick(now_s())));
            let alert_hub_for_tray = alert_hub.clone();
            let h = alert_hub.clone();
            sampler.subscribe(Box::new(move |s| h.on_sample(s)));
            {
                let ah = app.handle().clone();
                sampler.subscribe(Box::new(move |s| {
                    fan_watch.update(s);
                    fan_watch.tick(now_s(), || gate_busy(&ah) || ah.try_state::<Arc<games::Games>>().is_some_and(|g| g.is_open()));
                }));
            }
            // A week of readings: folded in memory on every sample, written in one batch every five minutes.
            let (history, _) = history::History::open(&paths.state_dir, now_s());
            let history = Arc::new(history);
            app.manage(history.clone());
            // What is normal: once a day, on a worker, the finished days of History's week ring become idle and load
            // figures per part (never while a password window or a game session is open).
            let tempbase = Arc::new(tempbase::TempBase::open(paths.state_dir.join(tempbase::FILE), now_s()));
            app.manage(tempbase.clone());
            {
                let (h, tb, ah) = (history.clone(), tempbase, app.handle().clone());
                sampler.subscribe(Box::new(move |_| {
                    let h = h.clone();
                    tb.tick(move || h.range(history::Span::Week), now_s(), || gate_busy(&ah) || ah.try_state::<Arc<games::Games>>().is_some_and(|g| g.is_open()));
                }));
            }
            sampler.subscribe(Box::new(move |s| {
                history.on_sample(s);
                history.tick(now_s());
            }));
            // The monthly letter: the files are read when the window asks; the sampler only notes the main drive's
            // free space once a day (a few bytes, written on a worker).
            {
                app.manage(Arc::new(letter::store::Letters::new(&paths.state_dir)));
                let ledger = Arc::new(letter::store::Ledger::open(&paths.state_dir));
                app.manage(ledger.clone());
                let ah = app.handle().clone();
                sampler.subscribe(Box::new(move |s| {
                    let Some(d) = s.drives.iter().find(|d| d.mount == std::path::Path::new("/") && d.total_bytes > 0) else { return };
                    if gate_busy(&ah) || ah.try_state::<Arc<games::Games>>().is_some_and(|g| g.is_open()) {
                        return;
                    }
                    let day = timeutil::day_of(s.t_ms.div_euclid(1000), &timeutil::local_offset_s);
                    if let Some(body) = ledger.note(day, d.avail_bytes, d.total_bytes.saturating_sub(d.usable_bytes())) {
                        let path = ledger.path().to_path_buf();
                        worker::spawn("letter-days", move || {
                            let _ = history::ring::save_bytes(&path, &body);
                        });
                    }
                }));
            }
            // Workers ask UPower and the headsets, sooner while a window shows and at once when a device comes or goes.
            {
                let (ah, sh, sp) = (app.handle().clone(), shared.clone(), sampler.clone());
                sampler.subscribe(Box::new(move |_| {
                    let ask = sh.config.read().unwrap_or_else(|e| e.into_inner()).ask_headsets;
                    devices.tick(now_s(), sp.is_visible(), ask, || gate_busy(&ah) || ah.try_state::<Arc<games::Games>>().is_some_and(|g| g.is_open()));
                }));
            }
            // Wireless battery log: the sampler only compares levels in memory; a worker writes the file.
            {
                let log = Arc::new(batterylog::BatteryLog::open(paths.state_dir.join(batterylog::FILE), now_s()));
                app.manage(log.clone());
                let (feed, ah) = (log.clone(), app.handle().clone());
                sampler.subscribe(Box::new(move |s| {
                    feed.feed(s);
                    feed.tick(now_s(), || gate_busy(&ah) || ah.try_state::<Arc<games::Games>>().is_some_and(|g| g.is_open()));
                }));
            }
            // "What changed?": a worker looks every half hour and writes down what differs (see `changes`).
            {
                let log = Arc::new(changes::ChangeLog::open(paths.state_dir.join(changes::FILE), now_s()));
                app.manage(log.clone());
                let (ah, sh, sp) = (app.handle().clone(), shared.clone(), sampler.clone());
                sampler.subscribe(Box::new(move |_| {
                    let (a2, sh2, sp2) = (ah.clone(), sh.clone(), sp.clone());
                    log.tick(now_s(), || gate_busy(&ah) || ah.try_state::<Arc<games::Games>>().is_some_and(|g| g.is_open()), move || {
                        let main = sp2.latest().and_then(|s| s.drives.iter().find(|d| d.mount == std::path::Path::new("/")).cloned());
                        let points = a2.try_state::<Arc<history::History>>().map(|h| history::one_rule(h.range(history::Span::Week), sh2.space_since(now_s()), main.as_ref())).unwrap_or_default();
                        let total = main.map(|d| d.usable_bytes());
                        // Read now, whether the window is open or not. Unknown (never "gone") while packages are being changed.
                        let starts = || changes::gather::startup_checked(&sh2.paths, &runner::RealRunner);
                        let (apps, startup) = a2.try_state::<Arc<apps::AppsCache>>().and_then(|c| c.look_again(|| apps::live(&sh2), &runner::RealRunner, starts, now_s())).unzip();
                        changes::gather::observe(&runner::RealRunner, apps, startup.flatten(), points, total, now_s())
                    });
                }));
            }
            std::thread::spawn(move || loop {
                alert_hub.check_crashes(now_s());
                std::thread::sleep(std::time::Duration::from_secs(60));
            });
            let (theme_app, night_app) = (app.handle().clone(), app.handle().clone());
            let mut night = night::Watch::new(&paths);
            theme::watch(paths.clone(), move |t| {
                let _ = tauri::Emitter::emit(&theme_app, "theme", t);
            }, move || {
                // Only the news: the window asks for the pictures when it shows the lake (`get_night`).
                if night.changed() {
                    let _ = tauri::Emitter::emit(&night_app, "night", ());
                }
            });
            tray::start(app.handle(), &sampler, alert_hub_for_tray);
            app.manage(sampler);
            commands_quit::watch_start(app.handle().clone());
            if let Some(w) = app.get_webview_window("main") {
                engine::prefer_screen_rate(&w);
                let handle = app.handle().clone();
                w.on_window_event(move |ev| match ev {
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        commands_quit::close_window(&handle);
                    }
                    // Who works in it sees it, whatever the desktop said last.
                    tauri::WindowEvent::Focused(true) => set_away(&handle, false),
                    _ => {}
                });
                if let Some(desk) = onscreen::Desk::here() {
                    let (open, told) = (app.handle().clone(), app.handle().clone());
                    desk.watch(move || open.try_state::<Arc<mini::ViewState>>().is_some_and(|v| v.get().main), move |v| set_away(&told, v));
                }
                if !hidden {
                    show_main(app.handle());
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Lunaris")
        .run(|app, event| {
            // Whatever asks the app to end (even something that is not the tray's Quit)
            // is held back while a password window is open or a clean-up is running.
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(a) = app.try_state::<Arc<ask::AskStore>>() {
                    a.stop_all(std::time::Duration::from_secs(1));
                }
                if let Some(n) = app.try_state::<Arc<apps::Noter>>() {
                    n.flush();
                }
                if let Some(h) = app.try_state::<Arc<history::History>>() {
                    h.flush(now_s());
                }
                if let Some(b) = app.try_state::<Arc<batterylog::BatteryLog>>() {
                    b.flush(now_s());
                }
                if let Some(c) = app.try_state::<Arc<changes::ChangeLog>>() {
                    c.flush();
                }
                if let Some(w) = app.try_state::<Arc<advice::fanwatch::FanWatch>>() {
                    w.flush();
                }
            }
            if let tauri::RunEvent::ExitRequested { api, .. } = event {
                // Checking for busy and marking closing is one step, so nothing can
                // take the gate in between.
                let busy = lifecycle::TRASH_MOVES.busy()
                    || match app.try_state::<gate::PromptGate>() {
                        Some(g) => g.close_if_free().is_err(),
                        None => false,
                    };
                if lifecycle::may_exit(busy) == lifecycle::ExitDecision::Wait {
                    api.prevent_exit();
                    tell_busy(app);
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_root() {
        assert_eq!(startup_check(0), Err("Lunaris must not run as root.".to_string()));
        assert!(startup_check(1000).is_ok());
    }

    #[test]
    fn hidden_flag() {
        assert!(parse_hidden(["--hidden".to_string()]));
        assert!(!parse_hidden(["x".to_string()]));
    }

    #[test]
    fn every_command_is_registered() {
        let dir = env!("CARGO_MANIFEST_DIR");
        let cmds = std::fs::read_to_string(format!("{dir}/src/commands.rs")).unwrap();
        let lib = std::fs::read_to_string(format!("{dir}/src/lib.rs")).unwrap();
        let handler = lib.split("generate_handler![").nth(1).unwrap().split(']').next().unwrap().to_string();
        let mut seen = 0;
        let mut rest = cmds.as_str();
        while let Some(at) = rest.find("#[tauri::command") {
            rest = &rest[at + 1..];
            let after = rest.split("fn ").nth(1).unwrap();
            let name: String = after.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            assert!(handler.contains(&format!("commands::{name}")), "{name} is not in generate_handler!");
            seen += 1;
        }
        assert!(seen > 40);
    }
}
