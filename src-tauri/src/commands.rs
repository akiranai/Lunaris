//! Thin command wrappers. Real work lives in the modules they call.

use crate::sample::Sample;
use crate::sampler::{HistoryPoint, Sampler};
use crate::alerts::{AlertEvent, Kind, Level};
use crate::hub::AlertHub;
use std::sync::Arc;
use tauri::State;

#[tauri::command]
pub fn get_latest(sampler: State<'_, Arc<Sampler>>) -> Option<Sample> {
    sampler.latest()
}

#[tauri::command]
pub fn get_history(sampler: State<'_, Arc<Sampler>>) -> Vec<HistoryPoint> {
    sampler.history()
}

/// What the Drives page shows. `state` is "ok" (fresh reading), "stale" (the last
/// good reading, `age_s` old, because the latest try did not finish), "reading"
/// (the first reading is still under way: ask again in a few seconds) or
/// "unavailable" (the disk service did not answer: every drive is "Unknown").
#[derive(serde::Serialize)]
pub struct DrivesReport {
    pub state: &'static str,
    pub age_s: Option<u64>,
    pub drives: Vec<crate::health::DriveHealth>,
    /// What Lunaris's own record says of the months, by drive id.
    pub wear: Vec<crate::health::wearlog::View>,
}

#[tauri::command]
pub async fn drives_health(checks: State<'_, Arc<crate::scrub::Checks>>, reader: State<'_, Arc<crate::health::Reader>>, tests: State<'_, Arc<crate::health::selftest::SelfTests>>, wear: State<'_, Arc<crate::health::wearlog::WearLog>>) -> Result<DrivesReport, String> {
    let (checks, reader, tests, wear) = (checks.inner().clone(), reader.inner().clone(), tests.inner().clone(), wear.views(&crate::timeutil::local_offset_s));
    // The read has its own time limit; it runs off the command thread either way.
    tauri::async_runtime::spawn_blocking(move || {
        checks.before_counters(now_s());
        match reader.read() {
            crate::health::Read::Fresh(drives) => {
                tests.note_drives(&drives, now_s());
                DrivesReport { state: "ok", age_s: None, drives: crate::health::shown(drives), wear }
            }
            crate::health::Read::Stale(drives, age) => DrivesReport { state: "stale", age_s: Some(age.as_secs()), drives: crate::health::shown(drives), wear },
            crate::health::Read::StillReading => DrivesReport { state: "reading", age_s: None, drives: Vec::new(), wear },
            crate::health::Read::Unavailable(drives) => DrivesReport { state: "unavailable", age_s: None, drives: crate::health::shown(drives), wear },
        }
    })
    .await
    .map_err(|e| e.to_string())
}

/// "I checked this drive": the totals of the file systems' error counters the owner had on the screen are remembered,
/// and only more than that is spoken of again. The counters are read again first: `false` when one is not what the page
/// showed any more, and then nothing is remembered. Nothing on the drive is touched.
#[tauri::command]
pub async fn drive_checked(parts: Vec<(String, u64)>, reader: State<'_, Arc<crate::health::Reader>>, hub: State<'_, Arc<AlertHub>>) -> Result<bool, String> {
    let (reader, hub) = (reader.inner().clone(), hub.inner().clone());
    tauri::async_runtime::spawn_blocking(move || match hub.drive_checked(&parts, &reader.counts_now()) {
        crate::health::fscount::Checked::Remembered => Ok(true),
        crate::health::fscount::Checked::Moved => Ok(false),
        crate::health::fscount::Checked::Gone => Err("The count could not be found any more. Open the page again and try once more.".to_string()),
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Starts a drive self-test (`kind` is "short" or "long"). The system asks for the password in its own
/// window; this returns when the owner has answered. The call is never cut short and never repeated.
#[tauri::command]
pub async fn selftest_start(id: String, kind: String, tests: State<'_, Arc<crate::health::selftest::SelfTests>>) -> Result<crate::health::selftest::Outcome, String> {
    let tests = tests.inner().clone();
    tauri::async_runtime::spawn_blocking(move || match crate::health::selftest::TestKind::parse(&kind) {
        Some(k) => tests.start(&id, k, now_s()),
        None => crate::health::selftest::Outcome { state: "failed", text: "That kind of test is not known.".into() },
    })
    .await
    .map_err(|e| format!("The self-test request stopped: {e}"))
}

/// Stops the running self-test of one drive (the system may ask for the password here too).
#[tauri::command]
pub async fn selftest_stop(id: String, tests: State<'_, Arc<crate::health::selftest::SelfTests>>) -> Result<crate::health::selftest::Outcome, String> {
    let tests = tests.inner().clone();
    tauri::async_runtime::spawn_blocking(move || tests.stop(&id, now_s())).await.map_err(|e| format!("The self-test request stopped: {e}"))
}

/// What holds the password gate, and the progress of every drive whose test is known to run. Reads
/// only (no password); when nothing is known to run it reads nothing at all.
#[tauri::command]
pub async fn selftest_status(tests: State<'_, Arc<crate::health::selftest::SelfTests>>, reader: State<'_, Arc<crate::health::Reader>>, hub: State<'_, Arc<AlertHub>>) -> Result<crate::health::selftest::Status, String> {
    let (tests, reader, hub) = (tests.inner().clone(), reader.inner().clone(), hub.inner().clone());
    tauri::async_runtime::spawn_blocking(move || {
        let now = now_s();
        let (status, finished) = tests.status(now);
        // A test that just ended badly: read the drives' health again now, so the verdict and the
        // alert do not wait for the hourly read.
        if finished.iter().any(|f| f.state.failed) {
            if let crate::health::Read::Fresh(drives) = reader.read() {
                hub.check_drive_health_after_selftest(&drives, now);
            }
        }
        status
    })
    .await
    .map_err(|e| format!("The self-test status could not be read: {e}"))
}

/// The checks of the files on every mounted Btrfs file system: the last one, and one that runs. Read from the system's
/// log, no password; without Btrfs nothing is read.
#[tauri::command]
pub async fn files_checks(checks: State<'_, Arc<crate::scrub::Checks>>) -> Result<crate::scrub::Report, String> {
    let checks = checks.inner().clone();
    tauri::async_runtime::spawn_blocking(move || checks.poll(now_s())).await.map_err(|e| format!("The checks of the files could not be read: {e}"))
}

/// Starts a check of every file on one file system, after the page's question. The system asks for the password in its own
/// window; this returns when that was answered and the check was seen to begin.
#[tauri::command]
pub async fn files_check_start(id: String, checks: State<'_, Arc<crate::scrub::Checks>>) -> Result<crate::health::selftest::Outcome, String> {
    let checks = checks.inner().clone();
    tauri::async_runtime::spawn_blocking(move || checks.start(&id, &now_s, &|| std::thread::sleep(crate::scrub::START_EVERY))).await.map_err(|e| format!("The request stopped: {e}"))
}

/// Stops the check that runs; the system asks for the password again.
#[tauri::command]
pub async fn files_check_stop(id: String, checks: State<'_, Arc<crate::scrub::Checks>>) -> Result<crate::health::selftest::Outcome, String> {
    let checks = checks.inner().clone();
    tauri::async_runtime::spawn_blocking(move || checks.stop(&id, &now_s, &|| std::thread::sleep(crate::scrub::START_EVERY))).await.map_err(|e| format!("The request stopped: {e}"))
}

/// Whether the window is showing (false after a `--hidden` start), so the window can seed its timers.
#[tauri::command]
pub fn is_window_visible(views: State<'_, Arc<crate::mini::ViewState>>) -> bool {
    // The main window alone: the mini window being up does not make it "shown".
    views.get().main
}

/// Whether it is open where nobody can see it (see `onscreen`): the page's timers rest then as well.
#[tauri::command]
pub fn is_window_away(views: State<'_, Arc<crate::mini::ViewState>>) -> bool {
    views.get().away
}

/// Opens the small mini-mode window when it is closed, closes it when it is open.
#[tauri::command]
pub async fn toggle_mini(app: tauri::AppHandle) -> Result<(), String> {
    crate::mini::toggle(&app)
}

/// The small window's close control. Never quits.
#[tauri::command]
pub async fn close_mini(app: tauri::AppHandle) {
    crate::mini::close(&app);
}

/// The mini window's double-click: bring the main window up on the Overview.
#[tauri::command]
pub async fn show_overview(app: tauri::AppHandle) {
    crate::show_main(&app);
    let _ = tauri::Emitter::emit(&app, "navigate", "overview");
}

/// The window-rule lines for the owner's desktop config, in that config's format, and whether the
/// config's main file already has them with a size (read-only, on a worker).
#[tauri::command]
pub async fn mini_rule(shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::mini::RuleText, String> {
    let shared = shared.inner().clone();
    blocking(move || {
        let mut r = crate::mini::rule_text(crate::advice::detect_format(&shared.paths));
        r.status = mini_rule_status(&shared.paths);
        r
    })
    .await
}

/// The same main config file the start-up line check reads, and the same way (no other file).
fn mini_rule_status(paths: &crate::paths::Paths) -> Option<crate::mini::RuleStatus> {
    let base = paths.autostart_dir.parent().map(std::path::Path::to_path_buf).unwrap_or_else(|| paths.home.join(".config"));
    let file = crate::startup::hypr::find_config(&base)?;
    let lua = file.extension().is_some_and(|e| e == "lua");
    let text = crate::startup::hypr::read_config_text(&file).ok()?;
    let includes = !crate::startup::hypr::includes_of(&text, lua).is_empty();
    Some(crate::mini::rule_status(&text, lua, includes))
}

#[tauri::command]
pub async fn advice_list(app: tauri::AppHandle) -> Result<Vec<crate::advice::Card>, String> {
    blocking(move || crate::advice::current(&app)).await
}

/// "Not now" (a day for the kinds about safety, otherwise 30 days) or, with `for_good`, "Don't suggest this" (refused for the safety kinds).
/// `for_good` with a `fan`: that one fan may stand still.
#[tauri::command]
pub async fn advice_hide(kind: String, for_good: bool, fan: Option<String>, about: Option<Vec<String>>, app: tauri::AppHandle) -> Result<(), String> {
    blocking(move || crate::advice::hide_now(&app, &kind, for_good, fan.as_deref(), about.unwrap_or_default())).await?
}

#[tauri::command]
pub async fn advice_hidden(shared: State<'_, Arc<crate::hub::Shared>>) -> Result<Vec<crate::advice::HiddenView>, String> {
    let shared = shared.inner().clone();
    blocking(move || {
        let now = now_s();
        let hidden = crate::advice::change_hidden(&shared, |h, _| h.clone(), now);
        let mut rows = crate::advice::hidden_list(&hidden, now);
        rows.extend(crate::advice::quiet_fans(&shared.state.lock().unwrap_or_else(|e| e.into_inner())));
        rows
    })
    .await
}

#[tauri::command]
pub async fn advice_show_again(kind: String, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<(), String> {
    let shared = shared.inner().clone();
    blocking(move || crate::advice::show_again(&shared, &kind, now_s())).await
}

fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// "disk", "heat", "memory" (or a kind name) to the kind whose sound it tests.
pub fn kind_from_name(name: &str) -> Option<Kind> {
    match name {
        "disk" => Some(Kind::DiskFull),
        "heat" => Some(Kind::CpuHot),
        "memory" => Some(Kind::MemoryFull),
        "health" => Some(Kind::Health),
        _ => None,
    }
}

/// A made-up "not good" alert of that kind.
pub fn sample_alarm(kind: Kind) -> AlertEvent {
    let what = match kind {
        Kind::DiskFull => "a drive is 99% full",
        Kind::MemoryFull => "memory is nearly full",
        Kind::Health => "a drive needs a look",
        Kind::LaptopBattery => "the laptop battery is almost empty",
        _ => "something is running hot",
    };
    AlertEvent { kind, level: Level::Alarm, subject: "test".into(), value: 99.0, title: format!("Test: {what}"), body: "This is only a test of the alert sound.".into() }
}

#[tauri::command]
pub fn test_alert(kind: String, hub: State<'_, Arc<AlertHub>>) -> Result<(), String> {
    let k = kind_from_name(&kind).ok_or_else(|| format!("unknown alert kind: {kind}"))?;
    hub.test_alert(k, now_s());
    Ok(())
}

/// Quick jump's "Mute alerts for 1 hour": the tray item's own mute (`AlertHub::mute_for`), its
/// small file write on a worker. Returns the local time it ends ("14:30").
#[tauri::command]
pub async fn mute_alerts(hub: State<'_, Arc<AlertHub>>) -> Result<String, String> {
    let now = now_s();
    let h = hub.inner().clone();
    blocking(move || h.mute_for(60, now)).await?;
    Ok(crate::tray::clock_text(now + 3600))
}

/// The last process snapshot, and the recent listings the window may act on.
#[derive(Default)]
pub struct ProcState {
    pub snap: std::sync::Mutex<Option<(std::time::Instant, crate::procs::ProcSnapshot)>>,
    pub store: std::sync::Mutex<crate::procs::Store>,
}

fn my_uid() -> u32 {
    // SAFETY: getuid cannot fail.
    unsafe { libc::getuid() }
}

/// Reading every process is real work; nobody sees the answer while the window is hidden. One that is only out of sight
/// does not ask, and what it asked just before is answered: an empty list would stand there when it is back.
pub fn skip_listing(shown: crate::mini::Shown) -> bool {
    !shown.open()
}

#[tauri::command]
pub async fn top_programs(by: crate::procs::By, state: State<'_, Arc<ProcState>>, views: State<'_, Arc<crate::mini::ViewState>>) -> Result<Vec<crate::procs::ProgramUse>, String> {
    if skip_listing(views.get()) {
        return Ok(Vec::new());
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (root, names) = (std::path::Path::new("/proc"), crate::procs::Names::real());
        let prev = {
            let mut g = state.snap.lock().map_err(|_| "busy".to_string())?;
            match g.take() {
                Some((t, s)) if t.elapsed() < std::time::Duration::from_secs(10) => Some(s),
                _ => None,
            }
        };
        let prev = prev.unwrap_or_else(|| {
            let s = names.snapshot(root);
            std::thread::sleep(std::time::Duration::from_millis(500));
            s
        });
        let now = names.snapshot(root);
        let mut out = names.top(&prev, &now, by, my_uid(), 8);
        crate::procs::label(&mut out);
        *state.snap.lock().map_err(|_| "busy".to_string())? = Some((std::time::Instant::now(), now));
        state.store.lock().map_err(|_| "busy".to_string())?.add(by, now_s().max(0) as u64, out.clone());
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The before-you-play check right now, from what the app already holds plus a half-second look at the processes.
/// Read-only; call it on a worker, never on the sampler thread.
pub fn ready_now(app: &tauri::AppHandle, starting: crate::ready::Starting) -> crate::ready::Ready {
    use tauri::Manager;
    let now = now_s();
    let sample = app.try_state::<Arc<Sampler>>().and_then(|s| s.latest());
    let drive_limit_pct = app.try_state::<Arc<crate::hub::Shared>>().and_then(|sh| {
        let c = sh.config.read().unwrap_or_else(|e| e.into_inner());
        c.alerts.disk.enabled.then_some(c.alerts.disk.notice)
    });
    let mut jobs = Vec::new();
    if let Some(sc) = app.try_state::<Arc<crate::scan::ScanState>>() {
        let st = sc.status();
        if st.scanning {
            jobs.push(if st.mode == "home" { crate::ready::Job::HomeScan } else { crate::ready::Job::DriveScan });
        }
    }
    if app.try_state::<Arc<crate::dupes::DupeStore>>().is_some_and(|d| d.running()) {
        jobs.push(crate::ready::Job::Duplicates);
    }
    if app.try_state::<Arc<crate::updates::Updates>>().is_some_and(|u| u.is_checking()) {
        jobs.push(crate::ready::Job::UpdateCheck);
    }
    if let Some((step, pct)) = app.try_state::<Arc<crate::convert::Convert>>().and_then(|c| c.busy()) {
        jobs.push(crate::ready::Job::Conversion { step, pct });
    }
    let known = crate::ready::Known { sample: sample.as_ref(), drive_limit_pct, jobs, starting };
    let snap = crate::ready::collect(&known, std::path::Path::new("/proc"), my_uid(), crate::procs::Names::real(), &|| std::thread::sleep(std::time::Duration::from_millis(500)));
    crate::ready::Ready { findings: crate::ready::check(&snap), checked_at_s: now }
}

/// "Ready to play?": what could get in a game's way right now, in plain words. Changes nothing.
#[tauri::command]
pub async fn ready_to_play(app: tauri::AppHandle) -> Result<crate::ready::Ready, String> {
    blocking(move || ready_now(&app, crate::ready::Starting::No)).await
}

/// Everything "Memory in detail" shows, apart from the history line (the window gets that from History).
#[derive(serde::Serialize, Debug)]
pub struct MemoryDetail {
    pub total_kb: u64,
    pub used_kb: u64,
    pub cached_kb: u64,
    pub swap_total_kb: u64,
    pub swap_used_kb: u64,
    pub swap: crate::sample::swap::SwapInfo,
    pub pressure: Option<crate::sample::pressure::Pressure>,
    pub level: crate::sample::pressure::Level,
    pub top: crate::sample::swap::SwappedList,
}

/// The "Memory in detail" dialog's data. Reads the owner's processes (at most 2000), so it runs off
/// the command thread and only for a shown window.
#[tauri::command]
pub async fn memory_detail(sampler: State<'_, Arc<Sampler>>, views: State<'_, Arc<crate::mini::ViewState>>) -> Result<Option<MemoryDetail>, String> {
    if skip_listing(views.get()) {
        return Ok(None);
    }
    let latest = sampler.latest();
    blocking(move || {
        let root = std::path::Path::new("/");
        let m = latest.map(|s| s.mem)?;
        Some(MemoryDetail {
            total_kb: m.total_kb,
            used_kb: m.used_kb,
            cached_kb: crate::sample::swap::cached_kb(root),
            swap_total_kb: m.swap_total_kb,
            swap_used_kb: m.swap_used_kb,
            swap: crate::sample::swap::info(root),
            pressure: m.pressure,
            level: m.pressure_level,
            top: crate::sample::swap::top_swapped(std::path::Path::new("/proc"), my_uid(), 8, crate::procs::Names::real()),
        })
    })
    .await
}

/// Ends the program a listing row stands for. Only a token from a recent
/// listing is accepted; pids never come from the window.
#[tauri::command]
pub async fn end_program(id: String, force: bool, state: State<'_, Arc<ProcState>>) -> Result<crate::procs::EndResult, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let group = state.store.lock().map_err(|_| "busy".to_string())?.find(&id, now_s().max(0) as u64).cloned();
        Ok(crate::procs::end_program(group.as_ref(), force, my_uid(), &crate::procs::real_kill, &crate::procs::real_alive))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// "Busy now": every program with its graphics memory, disk traffic and window mark. Read-only; ending one
/// goes through `end_program` with the row's token, as for the Overview panel.
#[tauri::command]
pub async fn busy_list(busy: State<'_, Arc<crate::busy::Busy>>, state: State<'_, Arc<ProcState>>, views: State<'_, Arc<crate::mini::ViewState>>) -> Result<Vec<crate::procs::ProgramUse>, String> {
    if skip_listing(views.get()) {
        return Ok(Vec::new());
    }
    let (busy, state) = (busy.inner().clone(), state.inner().clone());
    tauri::async_runtime::spawn_blocking(move || {
        let out = busy.list(std::path::Path::new("/proc"), my_uid());
        state.store.lock().map_err(|_| "busy".to_string())?.add(crate::procs::By::Busy, now_s().max(0) as u64, out.clone());
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn get_autostart(shared: State<'_, Arc<crate::hub::Shared>>) -> bool {
    crate::tray::autostart_enabled(&shared.paths)
}

/// What "Check again" in Settings shows: whether a start-up line was found, and the line to copy for this desktop.
#[derive(serde::Serialize, Debug)]
pub struct StartLineView {
    pub found: bool,
    /// "desktop", "autostart" or "service" when found.
    pub kind: Option<&'static str>,
    pub place: Option<String>,
    /// "lua" or "conf" when the desktop's config was found; None shows both lines.
    pub format: Option<&'static str>,
    pub lua: Option<String>,
    pub conf: Option<String>,
    pub includes_unread: bool,
}

pub fn start_line_view(c: &crate::startup::found::LineCheck, exe: Option<&std::path::Path>, home: &std::path::Path, format: Option<crate::advice::AutoFormat>) -> StartLineView {
    use crate::advice::{autostart_line, AutoFormat};
    let line = |f| exe.and_then(|e| autostart_line(f, e, home));
    StartLineView {
        found: c.found.is_some(),
        kind: c.found.as_ref().map(|f| f.kind),
        place: c.found.as_ref().map(|f| f.place.clone()),
        format: format.map(|f| if f == AutoFormat::Lua { "lua" } else { "conf" }),
        lua: line(AutoFormat::Lua),
        conf: line(AutoFormat::Conf),
        includes_unread: c.includes_unread,
    }
}

/// "Check again": a fresh read-only look for a start-up line for Lunaris. Never writes anything.
#[tauri::command]
pub async fn start_line_check(shared: State<'_, Arc<crate::hub::Shared>>, seen: State<'_, Arc<crate::advice::Seen>>) -> Result<StartLineView, String> {
    let (shared, seen) = (shared.inner().clone(), seen.inner().clone());
    blocking(move || {
        let now = now_s();
        let honoured = Some(crate::startup::units::autostart_honoured(&crate::runner::RealRunner));
        let c = crate::startup::found::check_real(&shared.paths, honoured);
        seen.note_start_line(&c, now);
        start_line_view(&c, crate::paths::own_program().as_deref(), &shared.paths.home, crate::advice::detect_format(&shared.paths))
    })
    .await
}

#[tauri::command]
pub fn set_autostart(on: bool, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<(), String> {
    let exe = crate::paths::own_program().ok_or("Lunaris could not find out where its own program is.")?;
    crate::tray::set_autostart(&shared.paths, on, &exe).map_err(|e| e.to_string())
}

pub(crate) fn protected_list(shared: &crate::hub::Shared) -> Vec<std::path::PathBuf> {
    let mut v = crate::scan::protected_here(&shared.paths.home);
    v.extend(shared.config.read().unwrap_or_else(|e| e.into_inner()).protected_paths.iter().cloned());
    v
}

#[tauri::command]
pub fn scan_home(scan: State<'_, Arc<crate::scan::ScanState>>, shared: State<'_, Arc<crate::hub::Shared>>) {
    scan.start_home(shared.paths.home.clone(), protected_list(&shared));
}

/// Asks for the password (in a separate window) and scans the whole drive
/// mounted at `mount`. Returns at once; progress and any plain-English
/// problem arrive through `scan_status`.
#[tauri::command]
pub fn scan_whole_drive(mount: String, scan: State<'_, Arc<crate::scan::ScanState>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<(), String> {
    let text = std::fs::read("/proc/mounts").map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|_| "Lunaris could not read the list of drives.".to_string())?;
    scan.start_drive(std::path::Path::new(&mount), &text, shared.paths.home.clone(), protected_list(&shared))
}

#[tauri::command]
pub fn scan_status(scan: State<'_, Arc<crate::scan::ScanState>>) -> crate::scan::ScanStatus {
    scan.status()
}

#[tauri::command]
pub fn storage_list(path: String, max: usize, scan: State<'_, Arc<crate::scan::ScanState>>) -> Result<crate::scan::Listing, String> {
    scan.list(std::path::Path::new(&path), max).ok_or_else(|| "That folder has not been scanned yet.".to_string())
}

/// The biggest files and the ones not opened for a year, from the finished home scan (no new scan).
#[tauri::command]
pub fn big_files(scan: State<'_, Arc<crate::scan::ScanState>>, shared: State<'_, Arc<crate::hub::Shared>>) -> crate::scan::BigView {
    scan.big_view(&shared.paths.home)
}

#[tauri::command]
pub fn cancel_scan(scan: State<'_, Arc<crate::scan::ScanState>>) {
    scan.cancel();
}

// ---- Logs (task 13): journal reads can be slow, so they run off the UI thread ----

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| format!("The log reader stopped: {e}"))
}

#[tauri::command]
pub async fn logs_summary(range: crate::logs::Range, shared: State<'_, Arc<crate::hub::Shared>>, seen: State<'_, Arc<crate::advice::Seen>>) -> Result<crate::logs::Summary, String> {
    let ignored = shared.config.read().unwrap_or_else(|e| e.into_inner()).ignored_log_keys.clone();
    let seen = seen.inner().clone();
    blocking(move || {
        let now = now_s();
        let limited = crate::diagnose::facts::WithTimeout { inner: &crate::runner::RealRunner, limit: std::time::Duration::from_secs(30) };
        let s = crate::logs::summary(&limited, range, &ignored, now, crate::logs::boot_time_s(now));
        seen.note_logs(range, &s, now);
        s
    })
    .await
}

#[tauri::command]
pub async fn logs_raw(range: crate::logs::Range, min: crate::logs::MinLevel, source: Option<String>, search: Option<String>, before_cursor: Option<String>) -> Result<crate::logs::Raw, String> {
    blocking(move || crate::logs::raw(&crate::runner::RealRunner, range, min, source.as_deref(), search.as_deref(), before_cursor.as_deref())).await?
}

#[tauri::command]
pub async fn logs_context(cursor: String) -> Result<crate::logs::Context, String> {
    blocking(move || crate::logs::context(&crate::runner::RealRunner, &cursor)).await?
}

pub(crate) fn change_ignored(shared: &crate::hub::Shared, key: &str, ignore: bool) -> Result<(), String> {
    change_ignored_many(shared, std::slice::from_ref(&key.to_string()), ignore)
}

/// `change_ignored` for several keys at once, with one save of the settings file.
pub(crate) fn change_ignored_many(shared: &crate::hub::Shared, keys: &[String], ignore: bool) -> Result<(), String> {
    let _saving = save_lock();
    let snapshot = {
        let mut c = shared.config.write().unwrap_or_else(|e| e.into_inner());
        c.ignored_log_keys.retain(|k| !keys.contains(k));
        if ignore {
            for key in keys {
                if !c.ignored_log_keys.contains(key) {
                    c.ignored_log_keys.push(key.clone());
                }
            }
        }
        c.clone()
    };
    crate::config::save_config(&shared.paths, &snapshot).map_err(|e| format!("Could not save the setting: {e}"))
}

#[tauri::command]
pub fn logs_ignore(key: String, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<(), String> {
    change_ignored(&shared, &key, true)
}

#[tauri::command]
pub fn logs_unignore(key: String, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<(), String> {
    change_ignored(&shared, &key, false)
}

// ---- Theme and Settings (task 14) ----

#[tauri::command]
pub fn get_theme(shared: State<'_, Arc<crate::hub::Shared>>) -> crate::theme::Theme {
    crate::theme::load(&shared.paths)
}

/// The desktop shell's painted night for the lake, if it keeps one (see `night`).
#[tauri::command]
pub async fn get_night(shared: State<'_, Arc<crate::hub::Shared>>) -> Result<Option<crate::night::Night>, String> {
    let paths = shared.paths.clone();
    blocking(move || crate::night::load(&paths)).await
}

#[tauri::command]
pub fn get_config(shared: State<'_, Arc<crate::hub::Shared>>) -> crate::config::Config {
    shared.config.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The heat levels in use (the owner's, else what follows from the part, see `heat`) and the heat alerts that hold now.
#[tauri::command]
pub fn heat_levels(shared: State<'_, Arc<crate::hub::Shared>>, sampler: State<'_, Arc<Sampler>>, hub: State<'_, Arc<crate::hub::AlertHub>>) -> crate::heat::Rows {
    let alerts = shared.config.read().unwrap_or_else(|e| e.into_inner()).alerts.clone();
    crate::heat::rows(&shared.heat, sampler.latest().as_ref(), &alerts, &hub.active())
}

/// What the Settings page needs besides the settings themselves.
#[derive(serde::Serialize)]
pub struct SettingsInfo {
    pub builtin_protected: Vec<String>,
    pub version: String,
    /// Plain-English note when the settings file could not be read at start-up (None otherwise).
    pub settings_trouble: Option<String>,
    /// HeadsetControl is installed, so its switch means something.
    pub headset_tool: bool,
}

#[tauri::command]
pub fn get_settings_info(shared: State<'_, Arc<crate::hub::Shared>>, devices: State<'_, Arc<crate::devbat::Devices>>) -> SettingsInfo {
    SettingsInfo {
        builtin_protected: crate::scan::protected_here(&shared.paths.home).iter().map(|p| p.to_string_lossy().into_owned()).collect(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        settings_trouble: shared.trouble(),
        headset_tool: devices.has_tool(),
    }
}

/// The owner has looked at the protected list on the Settings page and says it is right.
#[tauri::command]
pub fn settings_are_fine(shared: State<'_, Arc<crate::hub::Shared>>) {
    shared.clear_trouble();
}

const MAX_HOLD_SECS: u64 = 3600;
const MAX_PROTECTED: usize = 200;

fn check_threshold(name: &str, t: &crate::config::Threshold, max: f64) -> Result<(), String> {
    if t.hold_secs > MAX_HOLD_SECS {
        return Err(format!("{name}: the waiting time can be at most {MAX_HOLD_SECS} seconds (1 hour)."));
    }
    // Written so that NaN fails every comparison.
    // Of a heat level that is automatic only the number for older versions is saved, which says nothing about the other one.
    let ordered = t.notice < t.alarm || t.own_notice != t.own_alarm;
    if !(t.notice > 0.0 && t.alarm > 0.0 && t.notice <= max && t.alarm <= max && ordered) {
        let unit = if max > 100.0 { "°C" } else { "%" };
        return Err(format!("{name}: \"Worth a look at\" must be above 0 and lower than \"Not good at\", and \"Not good at\" can be at most {max} {unit}."));
    }
    Ok(())
}

/// Checks a configuration from the window and returns the one to keep:
/// protected folders are made tidy, built-in ones are dropped from the stored
/// list (they are always protected, and cannot be removed).
pub fn validate_config(mut c: crate::config::Config, home: &std::path::Path) -> Result<crate::config::Config, String> {
    use std::path::{Component, PathBuf};
    let a = &c.alerts;
    check_threshold("Drive space", &a.disk, 100.0)?;
    check_threshold("Memory", &a.memory, 100.0)?;
    check_threshold("Processor heat", &a.cpu_temp, 120.0)?;
    check_threshold("Graphics card heat", &a.gpu_temp, 120.0)?;
    check_threshold("Drive heat", &a.drive_temp, 120.0)?;
    if !(0.0..=1.0).contains(&c.sound_volume) {
        return Err("The volume must be between 0 and 100%.".to_string());
    }
    // Only the ones that are always there: a folder that is protected today because a setting names it would lose
    // its place on the owner's own list, and its protection with the setting.
    let builtin = crate::scan::builtin_protected(home);
    if c.protected_paths.len() > MAX_PROTECTED {
        return Err(format!("You can protect at most {MAX_PROTECTED} folders."));
    }
    let mut kept: Vec<PathBuf> = Vec::new();
    for p in &c.protected_paths {
        if !p.is_absolute() {
            return Err(format!("A protected folder needs its full path, starting with \"/\": {}", p.display()));
        }
        if p.components().any(|x| x == Component::ParentDir) {
            return Err(format!("A protected folder path cannot contain \"..\": {}", p.display()));
        }
        let tidy: PathBuf = p.components().filter(|x| *x != Component::CurDir).collect();
        if tidy == std::path::Path::new("/") {
            return Err("That would protect the whole drive. Choose a folder inside it.".to_string());
        }
        if !builtin.contains(&tidy) && !kept.contains(&tidy) {
            kept.push(tidy);
        }
    }
    c.protected_paths = kept;
    Ok(c)
}

#[tauri::command]
pub fn set_config(config: crate::config::Config, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::config::Config, String> {
    let _saving = save_lock();
    let current = shared.config.read().unwrap_or_else(|e| e.into_inner()).clone();
    let c = keep_window_owned(validate_config(config, &shared.paths.home)?, &current);
    crate::config::save_config(&shared.paths, &c).map_err(|e| format!("Could not save the settings: {e}"))?;
    *shared.config.write().unwrap_or_else(|e| e.into_inner()) = c.clone();
    Ok(c)
}

/// One settings save at a time, from reading the current settings to updating them in memory after
/// the file is written, so two saves at once (Settings and the mini window's menu) cannot write an
/// older copy over a newer one. Only the file is written while it is held, never the hub.
static SAVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub fn save_lock() -> std::sync::MutexGuard<'static, ()> {
    SAVE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Settings that another window owns stay as saved: the mini window's view is changed only from
/// its own menu, so a Settings page opened earlier (holding the older value) cannot put it back.
/// The same for the answer about closing the window without a tray (`commands_quit`), and for whether the owner
/// picked the sky, which is told from what is saved.
pub fn keep_window_owned(mut next: crate::config::Config, current: &crate::config::Config) -> crate::config::Config {
    next.mini_view = current.mini_view;
    next.close_keeps_running = current.close_keeps_running;
    // A sky other than the saved one was picked; one that was picked stays picked.
    next.sky_chosen = current.sky_chosen || next.sky_style != current.sky_style;
    next
}

/// The mini window's "Show as: Moon / Four dials": saved, then the other view's window opens in place of this one.
#[tauri::command]
pub async fn set_mini_view(view: String, app: tauri::AppHandle, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<(), String> {
    let v = crate::config::MiniView::from_name(&view).ok_or_else(|| format!("unknown mini view: {view}"))?;
    let sh = shared.inner().clone();
    // Read, save and update under the one save lock, on a worker (the file write blocks).
    blocking(move || -> Result<(), String> {
        let _saving = save_lock();
        let mut c = sh.config.read().unwrap_or_else(|e| e.into_inner()).clone();
        if c.mini_view == v {
            return Ok(());
        }
        c.mini_view = v;
        crate::config::save_config(&sh.paths, &c).map_err(|e| format!("Could not save the settings: {e}"))?;
        sh.config.write().unwrap_or_else(|e| e.into_inner()).mini_view = v;
        Ok(())
    })
    .await??;
    // The other view is another window (its own title, so the desktop's rule gives its size):
    // opened, then this one closed, on the main thread, after this answer is on its way.
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = crate::mini::switch_view(&handle, v);
    })
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Everything Lunaris sent or held back, for History's "Messages".
#[tauri::command]
pub async fn messages_list(shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::messages::Messages, String> {
    let paths = shared.paths.clone();
    blocking(move || crate::messages::list(&paths)).await
}

/// Opens the log of removals with the system's default program. `false` when
/// nothing has been removed yet (there is no file).
#[tauri::command]
pub async fn open_action_log(shared: State<'_, Arc<crate::hub::Shared>>) -> Result<bool, String> {
    let file = shared.paths.state_dir.join("actions.log");
    blocking(move || open_if_exists(&crate::runner::RealRunner, &file)).await?
}

fn open_if_exists(runner: &dyn crate::runner::Runner, file: &std::path::Path) -> Result<bool, String> {
    if !file.is_file() {
        return Ok(false);
    }
    let argv = vec!["xdg-open".to_string(), file.to_string_lossy().into_owned()];
    // Started and left alone: `xdg-open` can stay alive as long as the program it opened does.
    match runner.spawn_detached(&argv) {
        Ok(()) => Ok(true),
        Err(_) => Err("Lunaris could not open the action log with any program.".to_string()),
    }
}

#[cfg(test)]
mod settings_tests {
    use super::*;
    use crate::config::Config;
    use std::path::{Path, PathBuf};

    const HOME: &str = "/h/u";

    #[test]
    fn every_alert_kind_with_a_sound_can_be_tested_by_name() {
        for (name, kind) in [("disk", Kind::DiskFull), ("heat", Kind::CpuHot), ("memory", Kind::MemoryFull), ("health", Kind::Health)] {
            assert_eq!(kind_from_name(name), Some(kind));
            assert_eq!(sample_alarm(kind).kind, kind);
        }
        assert_eq!(kind_from_name("nonsense"), None);
    }

    #[test]
    fn settings_saves_take_turns() {
        // While one save holds the lock, another waits for it.
        let first = save_lock();
        let (tx, rx) = std::sync::mpsc::channel();
        let t = std::thread::spawn(move || {
            let _second = save_lock();
            tx.send(()).unwrap();
        });
        assert!(rx.recv_timeout(std::time::Duration::from_millis(100)).is_err(), "the second save waited");
        drop(first);
        assert!(rx.recv_timeout(std::time::Duration::from_secs(5)).is_ok());
        t.join().unwrap();
    }

    #[test]
    fn saving_settings_never_changes_the_mini_windows_view() {
        let current = Config { mini_view: crate::config::MiniView::Moon, close_keeps_running: Some(true), ..Config::default() };
        let next = Config { sounds_enabled: false, ..Config::default() };
        let kept = keep_window_owned(next, &current);
        assert_eq!(kept.mini_view, crate::config::MiniView::Moon);
        assert_eq!(kept.close_keeps_running, Some(true));
        assert!(!kept.sounds_enabled, "everything else is the new settings");
    }

    #[test]
    fn a_sky_counts_as_picked_from_the_first_change_on() {
        use crate::config::SkyStyle;
        let fresh = Config::default();
        assert!(!keep_window_owned(Config { sounds_enabled: false, ..fresh.clone() }, &fresh).sky_chosen, "another setting");
        let picked = keep_window_owned(Config { sky_style: SkyStyle::Aurora, ..fresh.clone() }, &fresh);
        assert_eq!((picked.sky_style, picked.sky_chosen), (SkyStyle::Aurora, true));
        let later = keep_window_owned(Config { sky_chosen: false, sounds_enabled: false, ..picked.clone() }, &picked);
        assert_eq!((later.sky_style, later.sky_chosen), (SkyStyle::Aurora, true), "whatever the window sent");
        assert!(keep_window_owned(Config { sky_style: SkyStyle::Glass, ..picked.clone() }, &picked).sky_chosen, "back to the glass is a choice too");
    }

    #[test]
    fn set_config_rejects_notice_above_alarm() {
        let mut c = Config::default();
        c.alerts.disk.notice = 99.0;
        c.alerts.disk.alarm = 95.0;
        assert!(validate_config(c, Path::new(HOME)).unwrap_err().starts_with("Drive space"));
        let mut c = Config::default();
        c.alerts.cpu_temp.alarm = 121.0;
        assert!(validate_config(c, Path::new(HOME)).is_err());
        let mut c = Config::default();
        c.alerts.memory.alarm = 101.0;
        assert!(validate_config(c, Path::new(HOME)).is_err());
        let mut c = Config::default();
        c.alerts.gpu_temp.notice = 0.0;
        assert!(validate_config(c, Path::new(HOME)).is_err());
        let mut c = Config::default();
        c.alerts.drive_temp.notice = f64::NAN;
        assert!(validate_config(c, Path::new(HOME)).is_err());
        let c = Config { sound_volume: 1.5, ..Config::default() };
        assert!(validate_config(c, Path::new(HOME)).is_err());
        // Temperatures may go to 120; equal values are not allowed.
        let mut c = Config::default();
        c.alerts.cpu_temp.alarm = 120.0;
        assert!(validate_config(c.clone(), Path::new(HOME)).is_ok());
        c.alerts.cpu_temp.notice = 120.0;
        assert!(validate_config(c, Path::new(HOME)).is_err());
        assert_eq!(validate_config(Config::default(), Path::new(HOME)).unwrap(), Config::default());
    }

    #[test]
    fn builtin_protected_cannot_be_removed() {
        let builtin = crate::scan::builtin_protected(Path::new(HOME));
        // The window sends back a list with a built-in folder in it, or without any.
        let c = Config { protected_paths: vec![builtin[0].clone(), PathBuf::from("/data/models/"), PathBuf::from("/data/./models"), PathBuf::from("/data/other")], ..Config::default() };
        let kept = validate_config(c, Path::new(HOME)).unwrap();
        assert_eq!(kept.protected_paths, vec![PathBuf::from("/data/models"), PathBuf::from("/data/other")]);
        let mut all = builtin.clone();
        all.extend(kept.protected_paths);
        for b in &builtin {
            assert!(crate::scan::is_protected(b, &all), "{}", b.display());
        }
        let empty = validate_config(Config::default(), Path::new(HOME)).unwrap();
        let mut all = builtin.clone();
        all.extend(empty.protected_paths);
        assert!(crate::scan::is_protected(&builtin[3], &all));
    }

    #[test]
    fn hold_time_and_protected_list_are_bounded() {
        let mut c = Config::default();
        c.alerts.memory.hold_secs = 3601;
        assert!(validate_config(c.clone(), Path::new(HOME)).unwrap_err().contains("3600 seconds"));
        c.alerts.memory.hold_secs = 3600;
        assert!(validate_config(c, Path::new(HOME)).is_ok());
        for root in ["/", "//", "/."] {
            let c = Config { protected_paths: vec![PathBuf::from(root)], ..Config::default() };
            assert!(validate_config(c, Path::new(HOME)).unwrap_err().contains("whole drive"), "{root}");
        }
        let many = |n: usize| Config { protected_paths: (0..n).map(|i| PathBuf::from(format!("/m/{i}"))).collect(), ..Config::default() };
        assert!(validate_config(many(200), Path::new(HOME)).is_ok());
        assert!(validate_config(many(201), Path::new(HOME)).is_err());
    }

    #[test]
    fn protected_paths_must_be_absolute_and_plain() {
        for bad in ["models", "~/models", "", "/a/../b"] {
            let c = Config { protected_paths: vec![PathBuf::from(bad)], ..Config::default() };
            assert!(validate_config(c, Path::new(HOME)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_program_list_is_not_read_while_the_window_is_hidden() {
        use crate::mini::Shown;
        assert!(skip_listing(Shown::default()));
        for s in [Shown { main: true, ..Default::default() }, Shown { mini: true, ..Default::default() }, Shown { main: true, away: true, ..Default::default() }] {
            assert!(!skip_listing(s), "{s:?}");
        }
    }

    #[test]
    fn action_log_opens_only_when_it_exists() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("actions.log");
        let r = crate::runner::FakeRunner::new();
        assert_eq!(open_if_exists(&r, &f), Ok(false));
        assert!(r.calls().is_empty());
        std::fs::write(&f, "x").unwrap();
        let r = crate::runner::FakeRunner::new().reply(&["xdg-open"], 0, b"", b"");
        assert_eq!(open_if_exists(&r, &f), Ok(true));
        assert_eq!(r.calls()[0][0], "xdg-open");
    }
}

// ---- Storage (task 11): trash and the file manager ----

pub(crate) fn trash_env(shared: &crate::hub::Shared) -> crate::trashcan::Env {
    let mounts = std::fs::read("/proc/mounts").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    crate::trashcan::Env::new(shared.paths.home.clone(), protected_list(shared), &mounts)
}

#[tauri::command]
pub fn trash_preview(path: String, tc: State<'_, Arc<crate::trashcan::Trashcan>>, scan: State<'_, Arc<crate::scan::ScanState>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::trashcan::Preview, String> {
    tc.preview(&path, &trash_env(&shared), &**scan)
}

/// Many files from the big-file lists at once: one request, one token. The window sends only paths it was given.
#[tauri::command]
pub async fn trash_batch_preview(paths: Vec<String>, tc: State<'_, Arc<crate::trashcan::Trashcan>>, scan: State<'_, Arc<crate::scan::ScanState>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::trashcan::BatchPreview, String> {
    let (tc, scan, shared) = (tc.inner().clone(), scan.inner().clone(), shared.inner().clone());
    shared.removal_gate()?;
    blocking(move || {
        let v = scan.big_view(&shared.paths.home);
        let known: std::collections::HashSet<std::path::PathBuf> = v.largest.into_iter().chain(v.stale).map(|r| r.path).collect();
        tc.preview_batch(&paths, &known, &trash_env(&shared), &*scan)
    })
    .await?
}

#[tauri::command]
pub async fn trash_batch_confirm(token: String, tc: State<'_, Arc<crate::trashcan::Trashcan>>, scan: State<'_, Arc<crate::scan::ScanState>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::trashcan::BatchDone, String> {
    let (tc, scan, shared) = (tc.inner().clone(), scan.inner().clone(), shared.inner().clone());
    shared.removal_gate()?;
    blocking(move || {
        let _moving = crate::lifecycle::TRASH_MOVES.begin();
        tc.confirm_batch(&token, &trash_env(&shared), &*scan, &crate::trashcan::RealTrasher, &shared.paths, now_s())
    })
    .await?
}

/// The dialog was closed without confirming: drop the waiting request.
#[tauri::command]
pub fn trash_cancel(token: String, tc: State<'_, Arc<crate::trashcan::Trashcan>>) {
    tc.cancel(&token);
}

/// Only the token comes back from the window; the path is the one stored at preview.
#[tauri::command]
pub async fn trash_confirm(token: String, tc: State<'_, Arc<crate::trashcan::Trashcan>>, scan: State<'_, Arc<crate::scan::ScanState>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::trashcan::Done, String> {
    let (tc, scan, shared) = (tc.inner().clone(), scan.inner().clone(), shared.inner().clone());
    shared.removal_gate()?;
    blocking(move || {
        let _moving = crate::lifecycle::TRASH_MOVES.begin();
        tc.confirm(&token, &trash_env(&shared), &*scan, &crate::trashcan::RealTrasher, &shared.paths, now_s())
    })
    .await?
}

#[tauri::command]
pub async fn open_in_file_manager(path: String, scan: State<'_, Arc<crate::scan::ScanState>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<(), String> {
    let (scan, shared) = (scan.inner().clone(), shared.inner().clone());
    blocking(move || {
        let dir = crate::trashcan::folder_to_open(&path, &trash_env(&shared), &*scan)?;
        let argv = vec!["xdg-open".to_string(), dir.to_string_lossy().into_owned()];
        match crate::runner::Runner::spawn_detached(&crate::runner::RealRunner, &argv) {
            Ok(()) => Ok(()),
            Err(_) => Err("Lunaris could not open the file manager.".to_string()),
        }
    })
    .await?
}

// ---- Clean up (task 12) ----

fn running_programs() -> Vec<String> {
    crate::procs::snapshot(std::path::Path::new("/proc")).running_names()
}

/// Measures everything (can take a while on big caches, so off the UI thread).
#[tauri::command]
pub async fn clean_preview(store: State<'_, Arc<crate::clean::PreviewStore>>, shared: State<'_, Arc<crate::hub::Shared>>, games: State<'_, Arc<crate::games::Games>>, snaps: State<'_, Arc<SnapStore>>) -> Result<crate::clean::Preview, String> {
    let (store, shared) = (store.inner().clone(), shared.inner().clone());
    store.set_game_open(games.is_open());
    store.set_snapshots(crate::clean::known_snapshots(snaps.cached().as_ref(), crate::now_s()));
    blocking(move || {
        let cfg = shared.config.read().unwrap_or_else(|e| e.into_inner()).clone();
        crate::clean::preview(&shared.paths, &cfg, &crate::runner::RealRunner, &running_programs(), &store)
    })
    .await?
}

/// The exact commands a selection will run, for the confirm dialog.
#[tauri::command]
pub fn clean_describe(token: String, selections: Vec<crate::clean::Selection>, store: State<'_, Arc<crate::clean::PreviewStore>>) -> Result<Vec<crate::clean::Described>, String> {
    crate::clean::describe(&token, &selections, &store)
}

/// Only the token and the ticks come from the window.
#[tauri::command]
pub async fn clean_execute(token: String, selections: Vec<crate::clean::Selection>, store: State<'_, Arc<crate::clean::PreviewStore>>, shared: State<'_, Arc<crate::hub::Shared>>, games: State<'_, Arc<crate::games::Games>>, snaps: State<'_, Arc<SnapStore>>) -> Result<Vec<crate::clean::ItemResult>, String> {
    let (store, shared) = (store.inner().clone(), shared.inner().clone());
    store.set_game_open(games.is_open());
    store.set_snapshots(crate::clean::known_snapshots(snaps.cached().as_ref(), crate::now_s()));
    shared.removal_gate()?;
    blocking(move || {
        let cfg = shared.config.read().unwrap_or_else(|e| e.into_inner()).clone();
        crate::clean::execute(&token, &selections, &store, &shared.paths, &cfg, &crate::runner::RealRunner, &running_programs())
    })
    .await?
}

// ---- Snapshots (version 2, task 2): each of these that asks for a password runs off the UI thread ----

use crate::snapshots::{CreateDone, DeleteDone, DeletePreview, ListingView, SnapStore};

/// The configuration names the snapshot tool lists (no password).
#[tauri::command]
pub async fn snap_configs() -> Result<Vec<String>, String> {
    blocking(|| crate::snapshots::configs(&crate::runner::RealRunner)).await?
}

/// One password prompt; the list is then kept in memory.
#[tauri::command]
pub async fn snap_load(config: Option<String>, store: State<'_, Arc<SnapStore>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<ListingView, String> {
    let (store, shared) = (store.inner().clone(), shared.inner().clone());
    blocking(move || crate::snapshots::load(&store, &shared.paths, &crate::runner::RealRunner, config.as_deref())).await?
}

/// The list as loaded earlier, or nothing. Never prompts.
#[tauri::command]
pub fn snap_cached(store: State<'_, Arc<SnapStore>>) -> Option<ListingView> {
    crate::snapshots::cached(&store)
}

#[tauri::command]
pub fn snap_delete_preview(numbers: Vec<u64>, store: State<'_, Arc<SnapStore>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<DeletePreview, String> {
    crate::snapshots::delete_preview(&store, &shared, &numbers)
}

/// Only the token and the extra tick come from the window.
#[tauri::command]
pub async fn snap_delete_confirm(token: String, accept_leaves_none: bool, store: State<'_, Arc<SnapStore>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<DeleteDone, String> {
    let (store, shared) = (store.inner().clone(), shared.inner().clone());
    blocking(move || crate::snapshots::delete_confirm(&store, &shared, &crate::runner::RealRunner, &token, accept_leaves_none)).await?
}

#[tauri::command]
pub async fn snap_create(description: String, store: State<'_, Arc<SnapStore>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<CreateDone, String> {
    let (store, shared) = (store.inner().clone(), shared.inner().clone());
    blocking(move || crate::snapshots::create(&store, &shared.paths, &crate::runner::RealRunner, &description)).await?
}

// ---- Unlock more sensors (v2 task 4) ----

use crate::sensors_unlock::{TryStatus, UnlockInfo, Unlocker};

/// What is locked now, and the copy-only lines. Reads a few small system files; never prompts.
#[tauri::command]
pub async fn unlock_info(shared: State<'_, Arc<crate::hub::Shared>>) -> Result<UnlockInfo, String> {
    let tried = shared.drivers_tried();
    blocking(move || crate::sensors_unlock::info(std::path::Path::new("/"), &tried)).await
}

/// What the one "Try it now" is doing; the page asks every second or so while it waits.
#[tauri::command]
pub fn unlock_status(un: State<'_, Arc<Unlocker>>) -> TryStatus {
    un.status()
}

/// One password prompt, then a short look for new readings. Returns at once; the work runs on its own
/// thread and the page follows it with `unlock_status`. Nothing is sent from the window: which driver it is
/// follows from the board, out of a list that is fixed in the code.
#[tauri::command]
pub fn unlock_try(un: State<'_, Arc<Unlocker>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<(), String> {
    let (un, shared) = (un.inner().clone(), shared.inner().clone());
    let root = std::path::Path::new("/");
    let (driver, _) = crate::sensors_unlock::next_driver(root, &shared.drivers_tried()).ok_or("Lunaris knows no sensor driver that would help on this computer.")?;
    let ticket = un.begin(driver)?;
    std::thread::spawn(move || {
        un.run(ticket, &crate::runner::RealRunner, &shared.paths, root, &|| std::thread::sleep(crate::sensors_unlock::WATCH_EVERY), &|d, in_vain| shared.note_driver_tried(d, in_vain));
    });
    Ok(())
}

// ---- A failed service once more (version 12) ----

use crate::services::Again;

/// Which of the services that are failed now may be started again. Read only.
#[tauri::command]
pub async fn services_look(again: State<'_, Arc<Again>>) -> Result<Vec<crate::services::Row>, String> {
    let again = again.inner().clone();
    blocking(move || again.look(&crate::runner::RealRunner, std::path::Path::new("/"))).await
}

/// The question for one of them. The name counts only if it is on the list that is read again here.
#[tauri::command]
pub async fn service_ask(scope: String, name: String, again: State<'_, Arc<Again>>) -> Result<crate::services::Question, String> {
    let again = again.inner().clone();
    blocking(move || again.ask(&scope, &name, &crate::runner::RealRunner, std::path::Path::new("/"))).await?
}

/// Only the token of an answered question comes from the window. Ends when it is clear how the start went.
#[tauri::command]
pub async fn service_start(token: String, again: State<'_, Arc<Again>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::services::Answer, String> {
    let (again, shared) = (again.inner().clone(), shared.inner().clone());
    blocking(move || again.start(&token, &crate::runner::RealRunner, std::path::Path::new("/"), &shared.paths, &|| std::thread::sleep(crate::services::LOOK_EVERY))).await?
}

// ---- Startup (v2 task 3) ----

fn startup_env<'a>(shared: &'a crate::hub::Shared, runner: &'a dyn crate::runner::Runner) -> crate::startup::switch::Env<'a> {
    crate::startup::switch::Env { paths: &shared.paths, system_autostart: std::path::Path::new(crate::startup::SYSTEM_AUTOSTART), runner, memory: shared }
}

/// Everything the Startup page shows. Runs a few read-only commands, so off the UI thread.
#[tauri::command]
pub async fn startup_info(sw: State<'_, Arc<crate::startup::switch::Switcher>>, shared: State<'_, Arc<crate::hub::Shared>>, seen: State<'_, Arc<crate::advice::Seen>>) -> Result<crate::startup::StartupInfo, String> {
    let (sw, shared, seen) = (sw.inner().clone(), shared.inner().clone(), seen.inner().clone());
    blocking(move || {
        let i = crate::startup::info(&shared.paths, &crate::runner::RealRunner, std::path::Path::new(crate::startup::SYSTEM_AUTOSTART), &*shared, sw.undo_label());
        seen.note_startup(&i, now_s());
        i
    })
    .await
}

#[tauri::command]
pub async fn startup_switch_preview(row_id: String, on: bool, sw: State<'_, Arc<crate::startup::switch::Switcher>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::startup::switch::SwitchPreview, String> {
    let (sw, shared) = (sw.inner().clone(), shared.inner().clone());
    blocking(move || sw.preview(&row_id, on, &startup_env(&shared, &crate::runner::RealRunner))).await?
}

/// Only the token comes back from the window; what is switched is what was stored at preview.
#[tauri::command]
pub async fn startup_switch_confirm(token: String, sw: State<'_, Arc<crate::startup::switch::Switcher>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::startup::switch::Switched, String> {
    let (sw, shared) = (sw.inner().clone(), shared.inner().clone());
    shared.removal_gate()?;
    blocking(move || sw.confirm(&token, &startup_env(&shared, &crate::runner::RealRunner), now_s())).await?
}

#[tauri::command]
pub async fn startup_undo(sw: State<'_, Arc<crate::startup::switch::Switcher>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::startup::switch::Switched, String> {
    let (sw, shared) = (sw.inner().clone(), shared.inner().clone());
    shared.removal_gate()?;
    blocking(move || sw.undo(&startup_env(&shared, &crate::runner::RealRunner), now_s())).await?
}

/// Opens the Hyprland config (found by the backend) at a line that was listed.
#[tauri::command]
pub async fn startup_open_in_editor(line_no: u32, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<(), String> {
    let shared = shared.inner().clone();
    blocking(move || crate::startup::open_in_editor(&shared.paths, line_no, &crate::runner::RealRunner, &crate::startup::program_on_path)).await?
}

/// The readings of the last day or week, with the gaps in them and the alert marks.
/// Reading the end of the action log happens off the command thread.
#[tauri::command]
pub async fn history_range(span: String, history: State<'_, Arc<crate::history::History>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::history::HistoryView, String> {
    let span = crate::history::Span::parse(&span).ok_or("unknown span")?;
    let (history, shared) = (history.inner().clone(), shared.inner().clone());
    blocking(move || crate::history::view(&history, &shared.paths, span, now_s())).await
}

/// The three plain lines under the graph.
#[tauri::command]
pub async fn history_summary(history: State<'_, Arc<crate::history::History>>) -> Result<crate::history::Summary, String> {
    let history = history.inner().clone();
    blocking(move || history.summary(now_s())).await
}

/// The Overview's weekly card, from the readings and the action log already on hand.
#[tauri::command]
pub async fn week_summary(history: State<'_, Arc<crate::history::History>>, shared: State<'_, Arc<crate::hub::Shared>>, sampler: State<'_, Arc<Sampler>>, cache: State<'_, Arc<crate::history::WeekCache>>, hub: State<'_, Arc<AlertHub>>) -> Result<crate::history::summary::WeekSummary, String> {
    let (history, shared, cache) = (history.inner().clone(), shared.inner().clone(), cache.inner().clone());
    let seen = hub.alerts_logged();
    let main = sampler.latest().and_then(|s| s.drives.iter().find(|d| d.mount == std::path::Path::new("/")).cloned());
    // Kept for ten minutes (or until a new alert), so the Overview asking now and then costs nothing.
    blocking(move || cache.get(now_s(), seen, || crate::history::week_summary(&history, &shared.paths, main.as_ref(), shared.space_since(now_s()), now_s()))).await
}

// ---- Health report (version 4) ----

pub(crate) fn scrub_ctx(shared: &crate::hub::Shared) -> crate::report::scrub::ScrubCtx {
    crate::report::scrub::ScrubCtx::from_system(&shared.paths.home)
}

/// Builds the report from what Lunaris already holds (no scan, no command, no password) and keeps it
/// under a one-use token. The window shows the text; saving takes only the token and the chosen path.
#[tauri::command]
pub async fn report_preview(
    sampler: State<'_, Arc<Sampler>>,
    reader: State<'_, Arc<crate::health::Reader>>,
    history: State<'_, Arc<crate::history::History>>,
    seen: State<'_, Arc<crate::advice::Seen>>,
    shared: State<'_, Arc<crate::hub::Shared>>,
    store: State<'_, Arc<crate::report::ReportStore>>,
    updates: State<'_, Arc<crate::updates::Updates>>,
) -> Result<crate::report::Preview, String> {
    let (sample, drives) = (sampler.latest(), reader.latest());
    let updates = updates.inner().clone();
    let (history, seen, shared, store) = (history.inner().clone(), seen.inner().clone(), shared.inner().clone(), store.inner().clone());
    blocking(move || {
        let now = now_s();
        let (boot, log, crashes) = seen.for_report(now);
        let points = history.range(crate::history::Span::Week);
        let main = sample.as_ref().and_then(|s| s.drives.iter().find(|d| d.mount == std::path::Path::new("/")).cloned());
        let input = crate::report::ReportInput {
            version: env!("CARGO_PKG_VERSION").to_string(),
            now_s: now,
            sample,
            drives,
            peaks: crate::report::peaks(&points),
            week: Some(crate::history::week_summary(&history, &shared.paths, main.as_ref(), shared.space_since(now), now)),
            boot,
            log,
            crashes,
            updates: Some(updates.view(now)),
        };
        store.keep(crate::report::build(&input, &scrub_ctx(&shared)), now)
    })
    .await?
}

/// The system's own save dialog, opened from here (never from the window).
struct SystemSaveDialog(tauri::AppHandle);

impl crate::report::SaveDialog for SystemSaveDialog {
    fn choose(&self, suggested_name: &str) -> Option<std::path::PathBuf> {
        use tauri_plugin_dialog::DialogExt;
        // Called on a blocking task, as the blocking variant requires.
        self.0.dialog().file().set_title("Save the health report").set_file_name(suggested_name).add_filter("Text", &["txt"]).blocking_save_file()?.into_path().ok()
    }
}

/// Asks where to save (the dialog is opened here, the window sends only the token), then writes the previewed
/// report there. A cancelled dialog writes nothing.
#[tauri::command]
pub async fn report_save(app: tauri::AppHandle, token: String, shared: State<'_, Arc<crate::hub::Shared>>, store: State<'_, Arc<crate::report::ReportStore>>) -> Result<crate::report::Saved, String> {
    let (shared, store) = (shared.inner().clone(), store.inner().clone());
    blocking(move || store.save(&token, &SystemSaveDialog(app), &shared.paths, &scrub_ctx(&shared), now_s())).await?
}

// ---- Updates at a glance (version 4): the cached list, and "Check now" ----

/// The waiting updates as last checked (no command is run), with the days since the last system update.
#[tauri::command]
pub fn updates_view(updates: State<'_, Arc<crate::updates::Updates>>) -> crate::updates::View {
    updates.view(now_s())
}

/// Runs the check now (and the community query too when paru is there). Nothing is ever installed.
#[tauri::command]
pub async fn updates_check_now(updates: State<'_, Arc<crate::updates::Updates>>) -> Result<crate::updates::View, String> {
    let updates = updates.inner().clone();
    tauri::async_runtime::spawn_blocking(move || updates.check_now(now_s())).await.map_err(|e| format!("The check stopped: {e}"))?
}

// ---- Read before you update (version 6): news from two fixed feeds, and the way back ----

/// The news card: asks the two feeds at most every 30 minutes (or at once with `force`), on a worker. Only the
/// Updates view calls this. Plain text only comes back.
#[tauri::command]
pub async fn news_view(force: bool, news: State<'_, Arc<crate::updates::news::News>>) -> Result<crate::updates::news::NewsView, String> {
    let news = news.inner().clone();
    tauri::async_runtime::spawn_blocking(move || news.view(now_s(), force)).await.map_err(|_| "The news could not be read.".to_string())?
}

/// What the snapshot list read earlier this session says about a way back. Never asks for a password.
#[tauri::command]
pub fn news_way_back(store: State<'_, Arc<SnapStore>>) -> crate::updates::news::WayBack {
    crate::updates::news::way_back(crate::snapshots::cached(&store).as_ref(), now_s())
}

/// "Open in browser": a link of the news just shown, on one of the two news hosts, through the system opener.
#[tauri::command]
pub fn news_open(link: String, news: State<'_, Arc<crate::updates::news::News>>) -> Result<(), String> {
    news.open(&link, &crate::runner::RealRunner)
}

// ---- Apps (version 3, task 2) ----

/// Every app with its size, origin, last use and (where there is no remove button) the reason.
/// `refresh` reads everything again; without it the last list is returned when there is one.
#[tauri::command]
pub async fn apps_list(refresh: bool, cache: State<'_, Arc<crate::apps::AppsCache>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::apps::Inventory, String> {
    let (cache, shared) = (cache.inner().clone(), shared.inner().clone());
    tauri::async_runtime::spawn_blocking(move || match cache.get() {
        Some(inv) if !refresh => inv,
        _ => cache.build(&shared, &crate::runner::RealRunner, now_s()),
    })
    .await
    .map_err(|e| format!("The app list could not be read: {e}"))
}

// ---- Apps: removal and leftovers (version 3, task 3) ----

use crate::apps::{leftovers::LeftoverStore, remove::Remover};

/// Reads the real places and runs `f` with everything a removal needs. Off the UI thread only.
fn with_removal_ctx<R>(shared: &crate::hub::Shared, f: impl FnOnce(&crate::apps::remove::Ctx) -> R) -> R {
    let (env, running) = crate::apps::live(shared);
    let tenv = trash_env(shared);
    let gate = || shared.removal_gate();
    let cx = crate::apps::remove::Ctx { env: &env, runner: &crate::runner::RealRunner, running: &running, paths: &shared.paths, removal_gate: &gate, trasher: &crate::trashcan::RealTrasher, trash_env: &tenv, now_s: now_s() };
    f(&cx)
}

/// What removing this app would do, read fresh (no password). The window sends only the row id.
#[tauri::command]
pub async fn apps_remove_preview(id: String, remover: State<'_, Arc<Remover>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::apps::remove::RemovePlan, String> {
    let (remover, shared) = (remover.inner().clone(), shared.inner().clone());
    blocking(move || with_removal_ctx(&shared, |cx| remover.preview(&id, cx))).await?
}

/// Only the token comes from the window; what is removed is the plan stored at preview.
#[tauri::command]
pub async fn apps_remove_confirm(token: String, remover: State<'_, Arc<Remover>>, gate: State<'_, crate::gate::PromptGate>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::apps::remove::RemoveOutcome, String> {
    let (remover, gate, shared) = (remover.inner().clone(), gate.inner().clone(), shared.inner().clone());
    blocking(move || with_removal_ctx(&shared, |cx| remover.confirm(&token, &gate, cx))).await
}

/// The folders an app left behind, only for an app removed in this session; the names come from
/// the stored removal, never from the window. What else is installed is read fresh; if that cannot
/// be read, nothing is offered.
#[tauri::command]
pub async fn apps_leftovers(id: String, remover: State<'_, Arc<Remover>>, store: State<'_, Arc<LeftoverStore>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<Vec<crate::apps::leftovers::Leftover>, String> {
    let (remover, store, shared) = (remover.inner().clone(), store.inner().clone(), shared.inner().clone());
    blocking(move || {
        let names = remover.removed_names(&id).ok_or("Lunaris only looks for leftovers of an app it has just removed.")?;
        let (env, _) = crate::apps::live(&shared);
        let others = crate::apps::leftovers::installed_names(&env, &crate::runner::RealRunner)?;
        let list = crate::apps::leftovers::find(&names, store.places(), &protected_list(&shared), &others);
        store.offer(&id, list.clone());
        Ok(list)
    })
    .await?
}

#[tauri::command]
pub async fn apps_leftovers_preview(id: String, paths: Vec<String>, store: State<'_, Arc<LeftoverStore>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::apps::leftovers::LeftoverPlan, String> {
    let (store, shared) = (store.inner().clone(), shared.inner().clone());
    blocking(move || {
        shared.removal_gate()?;
        store.preview(&id, &paths, &trash_env(&shared))
    })
    .await?
}

#[tauri::command]
pub async fn apps_leftovers_confirm(token: String, store: State<'_, Arc<LeftoverStore>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::apps::leftovers::LeftoverDone, String> {
    let (store, shared) = (store.inner().clone(), shared.inner().clone());
    blocking(move || {
        let _moving = crate::lifecycle::TRASH_MOVES.begin();
        let others = || crate::apps::leftovers::installed_names(&crate::apps::live(&shared).0, &crate::runner::RealRunner);
        store.confirm(&token, &|| shared.removal_gate(), &others, &trash_env(&shared), &crate::trashcan::RealTrasher, &shared.paths)
    })
    .await?
}

// ---- Mounting drives (version 4): through the system's drive service, behind the one prompt gate ----

/// What can be mounted or unmounted (read without a password), and what holds the gate.
#[tauri::command]
pub async fn mount_list(m: State<'_, Arc<crate::mounting::Mounting>>) -> Result<crate::mounting::Listing, String> {
    let m = m.inner().clone();
    blocking(move || m.list()).await
}

/// Mounts one listed filesystem with the service's own safe defaults. The system may ask for the password in
/// its own window; this returns when the owner has answered. Never cut short, never repeated.
#[tauri::command]
pub async fn mount_start(id: String, m: State<'_, Arc<crate::mounting::Mounting>>) -> Result<crate::health::selftest::Outcome, String> {
    let m = m.inner().clone();
    tauri::async_runtime::spawn_blocking(move || m.mount(&id, now_s())).await.map_err(|e| format!("The mount request stopped: {e}"))
}

/// Unmounts one listed filesystem (never a system one, never forced). Same prompt rules as mounting.
#[tauri::command]
pub async fn unmount_start(id: String, m: State<'_, Arc<crate::mounting::Mounting>>) -> Result<crate::health::selftest::Outcome, String> {
    let m = m.inner().clone();
    tauri::async_runtime::spawn_blocking(move || m.unmount(&id, now_s())).await.map_err(|e| format!("The unmount request stopped: {e}"))
}

// ---- Network page (version 4) ----

/// The programs' connection totals since the page opened. `reset` is true on the first call after the page
/// opened. Runs `ss` (read-only); only called while the page is on screen.
#[tauri::command]
pub async fn network_poll(reset: bool, watch: State<'_, Arc<crate::netwatch::Watch>>) -> Result<crate::netwatch::View, String> {
    let watch = watch.inner().clone();
    blocking(move || watch.poll(&crate::runner::RealRunner, crate::procs::Names::real(), std::path::Path::new("/proc"), reset, now_s())).await
}

/// The page was closed: forget the tally.
#[tauri::command]
pub fn network_close(watch: State<'_, Arc<crate::netwatch::Watch>>) {
    watch.close();
}

fn local_offset_s(now: i64) -> i64 {
    let t = now as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    tm.tm_gmtoff
}

/// Download and upload per day for the last seven days, from History.
#[tauri::command]
pub async fn network_week(history: State<'_, Arc<crate::history::History>>) -> Result<Vec<crate::netwatch::NetDay>, String> {
    let history = history.inner().clone();
    blocking(move || {
        let now = now_s();
        crate::netwatch::week_days(&history.range(crate::history::Span::Week), now, local_offset_s(now))
    })
    .await
}

// ---- Duplicate finder (version 4) ----

/// The system's own folder dialog, opened from here (never from the window).
struct SystemFolderDialog(tauri::AppHandle, std::path::PathBuf);

impl crate::dupes::FolderDialog for SystemFolderDialog {
    fn choose(&self) -> Option<std::path::PathBuf> {
        use tauri_plugin_dialog::DialogExt;
        // Called on a blocking task, as the blocking variant requires.
        self.0.dialog().file().set_title("Choose a folder to check for identical files").set_directory(&self.1).blocking_pick_folder()?.into_path().ok()
    }
}

/// Asks which folder to check (the dialog is opened here; the window never sends a path) and starts the
/// check. True when a check started, false when the dialog was cancelled. Only ever called by a click.
#[tauri::command]
pub async fn dupes_start(app: tauri::AppHandle, store: State<'_, Arc<crate::dupes::DupeStore>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<bool, String> {
    let (store, shared) = (store.inner().clone(), shared.inner().clone());
    blocking(move || store.pick_and_start(&SystemFolderDialog(app, shared.paths.home.clone()), &shared.paths.home, protected_list(&shared), crate::dupes::Limits::default())).await?
}

#[tauri::command]
pub fn dupes_status(store: State<'_, Arc<crate::dupes::DupeStore>>, shared: State<'_, Arc<crate::hub::Shared>>) -> crate::dupes::Status {
    store.status(&shared.paths.home)
}

/// The groups of identical files from the finished check, biggest waste first.
#[tauri::command]
pub fn dupes_results(store: State<'_, Arc<crate::dupes::DupeStore>>, shared: State<'_, Arc<crate::hub::Shared>>) -> crate::dupes::Results {
    store.results(&shared.paths.home)
}

#[tauri::command]
pub fn dupes_cancel(store: State<'_, Arc<crate::dupes::DupeStore>>) {
    store.cancel();
}

/// The page was left: stop, and forget the findings and any waiting request.
#[tauri::command]
pub fn dupes_clear(store: State<'_, Arc<crate::dupes::DupeStore>>) {
    store.clear();
}

/// Checks that the files may go (never every copy of a group) and returns a one-use token. Off the window's
/// thread: a big request looks at many files.
#[tauri::command]
pub async fn dupes_remove_preview(paths: Vec<String>, store: State<'_, Arc<crate::dupes::DupeStore>>, scan: State<'_, Arc<crate::scan::ScanState>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::dupes::RemovePreview, String> {
    let (store, scan, shared) = (store.inner().clone(), scan.inner().clone(), shared.inner().clone());
    shared.removal_gate()?;
    blocking(move || store.remove_preview(&paths, &trash_env(&shared), &*scan)).await?
}

/// Only the token comes back from the window. Every file is looked at again before it goes to the trash.
#[tauri::command]
pub async fn dupes_remove_confirm(token: String, store: State<'_, Arc<crate::dupes::DupeStore>>, scan: State<'_, Arc<crate::scan::ScanState>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::dupes::RemoveDone, String> {
    let (store, scan, shared) = (store.inner().clone(), scan.inner().clone(), shared.inner().clone());
    shared.removal_gate()?;
    blocking(move || {
        let _moving = crate::lifecycle::TRASH_MOVES.begin();
        store.remove_confirm(&token, &trash_env(&shared), &*scan, &crate::trashcan::RealTrasher, &shared.paths, now_s())
    })
    .await?
}

// ---- Version 12: restart, settings files left by updates, firmware (all of them only look) ----

/// What still waits for a restart, in the card's own words; nothing when nothing does.
#[tauri::command]
pub async fn restart_view(watch: State<'_, Arc<crate::updates::restart::RestartWatch>>) -> Result<Option<[String; 2]>, String> {
    let watch = watch.inner().clone();
    blocking(move || watch.need(now_s()).map(|n| [n.text(), n.until_then().to_string()])).await
}

/// The settings files left by updates (nothing on a PC without pacman). `fresh`: the part was just opened.
#[tauri::command]
pub async fn left_files(fresh: bool, left: State<'_, Arc<crate::updates::leftfiles::LeftFiles>>) -> Result<Option<crate::updates::leftfiles::View>, String> {
    let left = left.inner().clone();
    blocking(move || left.view(now_s(), fresh)).await
}

/// The comparison for one file of that list.
#[tauri::command]
pub async fn left_file_diff(path: String, left: State<'_, Arc<crate::updates::leftfiles::LeftFiles>>) -> Result<crate::updates::leftfiles::Diff, String> {
    let left = left.inner().clone();
    blocking(move || left.diff(&path)).await?
}

/// Firmware updates fwupd knows of (nothing on a PC without it). Not asked while a game is open.
#[tauri::command]
pub async fn firmware_view(app: tauri::AppHandle, firmware: State<'_, Arc<crate::updates::firmware::Firmware>>) -> Result<Option<crate::updates::firmware::View>, String> {
    let playing = tauri::Manager::try_state::<Arc<crate::games::Games>>(&app).is_some_and(|g| g.is_open());
    let firmware = firmware.inner().clone();
    blocking(move || firmware.view(now_s(), playing)).await
}
