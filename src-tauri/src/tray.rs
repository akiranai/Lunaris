//! The tray icon (a StatusNotifierItem through `ksni`), its menu of live key
//! numbers and page shortcuts, and the start-with-the-PC switch.

use crate::alerts::Level;
use crate::hub::AlertHub;
use crate::paths::Paths;
use crate::sample::gpu::GpuKind;
use crate::sample::Sample;
use crate::sampler::Sampler;
use crate::startup::autostart;
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem, SubMenu};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

fn load_line(name: &str, load: Option<f32>, temp: Option<f32>) -> Option<String> {
    let load = load?;
    Some(match temp {
        Some(t) => format!("{name}  {load:.0}% · {t:.0} °C"),
        None => format!("{name}  {load:.0}%"),
    })
}

/// The key numbers shown at the top of the tray menu and in the tooltip. A line
/// whose data is absent is left out.
pub fn menu_lines(s: &Sample) -> Vec<String> {
    let mut out = Vec::new();
    out.extend(load_line("Processor", Some(s.cpu.load_pct), s.cpu.temp_c));
    if let Some(g) = s.gpus.iter().find(|g| g.kind == GpuKind::Discrete) {
        out.extend(if g.asleep { Some("Graphics card  asleep".into()) } else { load_line("Graphics card", g.load_pct, g.temp_c) });
    }
    if s.mem.total_kb > 0 {
        let gb = |kb: u64| kb as f64 / (1024.0 * 1024.0);
        out.push(format!("Memory  {:.1} of {:.1} GB", gb(s.mem.used_kb), gb(s.mem.total_kb)));
    }
    if let Some(d) = s.drives.iter().find(|d| d.mount == Path::new("/")) {
        out.push(format!("Main drive  {} free", crate::size::bytes(d.avail_bytes)));
    }
    out
}

// ---- start with the PC ----

const AUTOSTART_TEMPLATE: &str = include_str!("../../packaging/lunaris-autostart.desktop");

fn autostart_file(p: &Paths) -> std::path::PathBuf {
    p.autostart_dir.join("lunaris.desktop")
}

/// The entry is there, not switched off, and the program it names is there.
pub fn autostart_enabled(p: &Paths) -> bool {
    let Some(text) = autostart::read_entry(&autostart_file(p)) else { return false };
    autostart::key_of(&text, "Hidden").as_deref() != Some("true") && autostart::key_of(&text, "Exec").is_some_and(|x| autostart::program_is_there(&x))
}

/// Run once when Lunaris starts. A version before 0.2 wrote "…/lunaris (deleted)" when an update had just replaced the
/// running program: that line, as Lunaris writes it, names the same place again when a program is there. Any other line
/// that starts nothing is the owner's to change (its drive may only be away) and is shown as off. True when it was.
pub fn repair_autostart(p: &Paths) -> bool {
    let file = autostart_file(p);
    if file.is_symlink() {
        return false;
    }
    let Some(text) = autostart::read_entry(&file).filter(|t| autostart::key_of(t, "Hidden").as_deref() != Some("true")) else { return false };
    let Some(old) = autostart::key_of(&text, "Exec").filter(|x| !autostart::program_is_there(x)) else { return false };
    let Some(exe) = autostart::program_of(&old).filter(|(_, rest)| rest == "--hidden").and_then(|(program, _)| Some(std::path::PathBuf::from(program.strip_suffix(" (deleted)")?))) else { return false };
    if exe.file_name().is_none_or(|n| n != "lunaris") || !exe.is_file() {
        return false;
    }
    let line = |l: &str| if l.split_once('=').is_some_and(|(k, v)| k.trim() == "Exec" && v.trim() == old) { exec_line(&exe) } else { l.to_string() };
    write_entry(p, &text.lines().map(line).collect::<Vec<_>>()).is_ok()
}

fn exec_line(exe: &Path) -> String {
    format!("Exec={} --hidden", exec_word(&crate::procs::clean_exe(exe)))
}

fn write_entry(p: &Paths, lines: &[String]) -> std::io::Result<()> {
    let tmp = p.autostart_dir.join("lunaris.desktop.tmp");
    std::fs::write(&tmp, lines.join("\n") + "\n")?;
    std::fs::rename(&tmp, autostart_file(p))
}

/// The program path as a desktop-entry `Exec` word: quoted when it holds
/// characters the format reserves.
fn exec_word(exe: &Path) -> String {
    let s = exe.to_string_lossy();
    let reserved = " \t\"'\\><~|&;$*?#()`%";
    if !s.chars().any(|c| reserved.contains(c)) {
        return s.into_owned();
    }
    let mut q = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => q.push_str("\\\\\\\\"),
            '"' | '`' | '$' => {
                q.push_str("\\\\");
                q.push(c);
            }
            '%' => q.push_str("%%"),
            _ => q.push(c),
        }
    }
    q.push('"');
    q
}

pub fn set_autostart(p: &Paths, on: bool, exe: &Path) -> anyhow::Result<()> {
    let file = autostart_file(p);
    if !on {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    if exe.to_string_lossy().chars().any(char::is_control) {
        anyhow::bail!("the program path contains a control character");
    }
    std::fs::create_dir_all(&p.autostart_dir)?;
    let body: Vec<String> = AUTOSTART_TEMPLATE.lines().map(|l| if l.starts_with("Exec=") { exec_line(exe) } else { l.to_string() }).collect();
    write_entry(p, &body)?;
    Ok(())
}

// ---- icons ----

fn argb(png_bytes: &[u8]) -> Vec<ksni::Icon> {
    let mut reader = match png::Decoder::new(std::io::Cursor::new(png_bytes)).read_info() {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let mut buf = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let Ok(info) = reader.next_frame(&mut buf) else { return Vec::new() };
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Vec::new();
    }
    // RGBA to ARGB
    let data: Vec<u8> = buf[..info.buffer_size()].as_chunks::<4>().0.iter().flat_map(|&[r, g, b, a]| [a, r, g, b]).collect();
    vec![ksni::Icon { width: info.width as i32, height: info.height as i32, data }]
}

const TRAY_PNG: &[u8] = include_bytes!("../../packaging/icons/tray.png");
const TRAY_WARN_PNG: &[u8] = include_bytes!("../../packaging/icons/tray-warn.png");

// ---- the tray item ----

/// The pages in the order of the window's sidebar (`NAV_GROUPS` in renderer/js/lib/route.js; a test compares them).
const PAGES: [(&str, &str); 14] = [("overview", "Overview"), ("problems", "Problems"), ("history", "History"), ("network", "Network"), ("busy", "Busy now"), ("games", "Games"), ("storage", "Storage"), ("drives", "Drives"), ("cleanup", "Clean up"), ("snapshots", "Snapshots"), ("apps", "Apps"), ("startup", "Startup"), ("tools", "Extra tools"), ("settings", "Settings")];

#[derive(Debug, PartialEq, Eq)]
pub enum ToggleAction {
    Show,
    Hide,
}

/// A click on the icon hides a window that is up and shows one that is hidden or minimised.
pub fn toggle_action(visible: bool, minimized: bool) -> ToggleAction {
    if visible && !minimized { ToggleAction::Hide } else { ToggleAction::Show }
}

/// Show the window if it is hidden (or minimised), hide it if it is up.
pub fn toggle_window(app: &AppHandle) {
    let (visible, minimized) = app.get_webview_window("main").map_or((false, false), |w| (w.is_visible().unwrap_or(false), w.is_minimized().unwrap_or(false)));
    match toggle_action(visible, minimized) {
        ToggleAction::Hide => crate::hide_main(app),
        ToggleAction::Show => crate::show_main(app),
    }
}

/// What the tray shows besides its fixed items. Compared as a whole: the tray is only touched when it changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayState {
    /// The live reading lines at the top of the menu and in the tooltip.
    pub lines: Vec<String>,
    /// An alarm is active: the warning icon.
    pub warn: bool,
    /// Alerts are muted until this local time of day ("14:30"), or not muted.
    pub muted_until: Option<String>,
    /// The mini window is open (its menu item is ticked).
    pub mini_open: bool,
}

struct LunarisTray {
    app: AppHandle,
    state: TrayState,
}

impl LunarisTray {
    fn note_tray(&self, there: bool) {
        if let Some(t) = self.app.try_state::<Arc<crate::traylook::Tray>>() {
            t.note(Some(there), std::time::Instant::now());
        }
    }
}

/// The wording of the mute item.
pub fn mute_label(muted_until: Option<&str>) -> String {
    match muted_until {
        Some(t) => format!("Alerts muted until {t} \u{2014} unmute"),
        None => "Mute alerts for 1 hour".to_string(),
    }
}

/// Runs `f` on a short-lived worker so the tray's own thread never waits on a lock or a file write.
fn off_thread(f: impl FnOnce() + Send + 'static) -> std::thread::JoinHandle<()> {
    std::thread::spawn(f)
}

/// The local time of day of `t_s` as "HH:MM".
pub fn clock_text(t_s: i64) -> String {
    // SAFETY: `localtime_r` only reads the time and fills the struct we hand it.
    unsafe {
        let t: libc::time_t = t_s as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return "later".to_string();
        }
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    }
}

/// The menu, top to bottom: the live readings (greyed), "Open Lunaris", "Open page" with every page, "Ready to play?" (opens the Overview on that dialog), "Mini mode"
/// (ticked while it is open), the mute item, Quit. Icon names are freedesktop names; a host that has none shows text.
fn menu_items(st: &TrayState) -> Vec<MenuItem<LunarisTray>> {
    let mut m: Vec<MenuItem<LunarisTray>> = st.lines.iter().map(|l| StandardItem { label: l.clone(), enabled: false, ..Default::default() }.into()).collect();
    if !m.is_empty() {
        m.push(MenuItem::Separator);
    }
    m.push(StandardItem { label: "Open Lunaris".into(), icon_name: "window-new".into(), activate: Box::new(|t: &mut LunarisTray| crate::show_main(&t.app)), ..Default::default() }.into());
    let pages: Vec<MenuItem<LunarisTray>> = PAGES.iter().map(|(id, label)| StandardItem { label: (*label).into(), activate: Box::new(move |t: &mut LunarisTray| show_page(&t.app, id)), ..Default::default() }.into()).collect();
    m.push(SubMenu { label: "Open page".into(), icon_name: "folder-open".into(), submenu: pages, ..Default::default() }.into());
    m.push(StandardItem { label: "Ready to play?".into(), icon_name: "applications-games".into(), activate: Box::new(|t: &mut LunarisTray| show_ready(&t.app)), ..Default::default() }.into());
    m.push(
        CheckmarkItem {
            label: "Mini mode".into(),
            icon_name: "view-restore".into(),
            checked: st.mini_open,
            activate: Box::new(|t: &mut LunarisTray| {
                // Building or destroying a window belongs on the main thread, not on this menu thread.
                t.state.mini_open = !t.state.mini_open;
                let app = t.app.clone();
                let _ = t.app.run_on_main_thread(move || {
                    let _ = crate::mini::toggle(&app);
                });
            }),
            ..Default::default()
        }
        .into(),
    );
    m.push(MenuItem::Separator);
    let muted = st.muted_until.is_some();
    m.push(
        StandardItem {
            label: mute_label(st.muted_until.as_deref()),
            icon_name: if muted { "notifications" } else { "notifications-disabled" }.into(),
            activate: Box::new(move |t: &mut LunarisTray| {
                if let Some(h) = t.app.try_state::<Arc<AlertHub>>() {
                    let now = crate::now_s();
                    let hub = h.inner().clone();
                    // The write (a lock and a small file) happens off the menu thread; the menu shows the new state at once.
                    let minutes = if muted { 0 } else { 60 };
                    off_thread(move || hub.mute_for(minutes, now));
                    t.state.muted_until = if muted { None } else { Some(clock_text(now + 3600)) };
                }
            }),
            ..Default::default()
        }
        .into(),
    );
    m.push(MenuItem::Separator);
    m.push(StandardItem { label: "Quit".into(), icon_name: "application-exit".into(), activate: Box::new(|t: &mut LunarisTray| crate::commands_quit::quit_or_ask(&t.app)), ..Default::default() }.into());
    m
}

impl ksni::Tray for LunarisTray {
    fn id(&self) -> String {
        "lunaris".into()
    }
    fn title(&self) -> String {
        "Lunaris".into()
    }
    fn category(&self) -> ksni::Category {
        ksni::Category::SystemServices
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        argb(if self.state.warn { TRAY_WARN_PNG } else { TRAY_PNG })
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: "Lunaris".into(), description: self.state.lines.join("\n"), ..Default::default() }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        toggle_window(&self.app);
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        menu_items(&self.state)
    }
    // The bar went away or came back: noted for closing the window; nothing is shown or hidden for it.
    fn watcher_online(&self) {
        // What keeps the icons is there again; whether anything shows them is a question of its own, asked once a bar
        // that starts had the time to say so.
        let app = self.app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(3));
            if let Some(t) = app.try_state::<Arc<crate::traylook::Tray>>() {
                t.note(crate::traylook::look(&crate::runner::RealRunner), std::time::Instant::now());
            }
        });
    }
    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        self.note_tray(false);
        true
    }
}

/// Opens the window on the Overview with the "Ready to play?" dialog up.
fn show_ready(app: &AppHandle) {
    crate::show_main(app);
    let _ = app.emit("ready-to-play", ());
}

fn show_page(app: &AppHandle, id: &str) {
    crate::show_main(app);
    let _ = app.emit("navigate", id);
}

/// How long to wait before the next try to put the icon up, after `failed` tries that did not work.
pub fn retry_wait(failed: u32) -> Duration {
    Duration::from_secs(match failed {
        0 | 1 => 2,
        2 => 5,
        3 => 15,
        _ => 60,
    })
}

/// Puts a tray item up, trying again for as long as it takes. At sign-in Lunaris can start seconds before the bar:
/// `assume_sni_available` makes ksni wait for the bar and register when it appears (and again when the bar
/// restarts); any other failure, such as a session bus that is not there yet, is tried again here.
fn spawn_until_it_works<T: ksni::Tray>(make: impl Fn() -> T) -> Handle<T> {
    let mut failed = 0;
    loop {
        match make().assume_sni_available(true).spawn() {
            Ok(h) => return h,
            Err(e) => {
                failed += 1;
                if failed == 1 {
                    eprintln!("lunaris: the tray is not ready yet ({e}); trying again");
                }
                std::thread::sleep(retry_wait(failed));
            }
        }
    }
}

/// Put the icon in the tray and keep its numbers and warning state current.
/// Returns at once: without a tray host on the desktop the app runs on, and the icon appears when one does.
pub fn start(app: &AppHandle, sampler: &Sampler, hub: Arc<AlertHub>) {
    // The sampling thread only computes the state; a worker does the D-Bus work.
    // Capacity 1 and try_send: if the worker is busy (or still waiting for the tray)
    // the stale update is dropped and the next sample sends a fresh one.
    let (tx, rx) = std::sync::mpsc::sync_channel::<TrayState>(1);
    let tray_app = app.clone();
    std::thread::spawn(move || {
        let handle = spawn_until_it_works(|| LunarisTray { app: tray_app.clone(), state: TrayState::default() });
        let mut last = TrayState::default();
        while let Ok(now) = rx.recv() {
            // Only touch the tray when the text or icon changed.
            if last != now {
                last = now.clone();
                handle.update(|t| t.state = now);
            }
        }
    });
    let app = app.clone();
    sampler.subscribe(Box::new(move |s| {
        let warn = hub.active().iter().any(|a| a.level == Level::Alarm);
        let now = crate::now_s();
        let muted_until = hub.muted_until(now).map(clock_text);
        let mini_open = app.try_state::<Arc<crate::mini::ViewState>>().is_some_and(|v| v.get().mini);
        let _ = tx.try_send(TrayState { lines: menu_lines(s), warn, muted_until, mini_open });
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::disks::Drive;
    use crate::sample::gpu::Gpu;
    use crate::sample::{CpuView, LockedView, MemView, Rates, Rates2};

    fn gpu(kind: GpuKind, load: f32, temp: f32) -> Gpu {
        Gpu { name: "Card".into(), kind, load_pct: Some(load), temp_c: Some(temp), watts: None, clock_mhz: None, vram_used_mb: None, vram_total_mb: None, volts: None, power_limit_w: None, asleep: false, missing: None }
    }

    fn sample(gpus: Vec<Gpu>) -> Sample {
        let gib = 1024u64 * 1024 * 1024;
        Sample {
            t_ms: 0,
            cpu: CpuView { load_pct: 14.2, per_thread: vec![], temp_c: Some(52.0), freq_mhz: None, watts: None, model: String::new() },
            gpus,
            mem: MemView { total_kb: (30.5 * 1024.0 * 1024.0) as u64, used_kb: (12.6 * 1024.0 * 1024.0) as u64, swap_total_kb: 0, swap_used_kb: 0, stick_temps_c: vec![], pressure: None, pressure_level: crate::sample::pressure::Level::None, swap_kind: crate::sample::swap::SwapKind::None },
            drives: vec![
                Drive { mount: "/data".into(), device: "sdb".into(), fs: "ext4".into(), total_bytes: 900 * gib, used_bytes: 0, avail_bytes: 900 * gib, model: None, temp_c: None, disk: None, disks: vec![] },
                Drive { mount: "/".into(), device: "nvme0n1".into(), fs: "ext4".into(), total_bytes: 1000 * gib, used_bytes: 379 * gib, avail_bytes: 621 * gib, model: None, temp_c: None, disk: None, disks: vec![] },
            ],
            unmounted: vec![],
            io: Rates { read_bps: 0, write_bps: 0 },
            net: Rates2 { rx_bps: 0, tx_bps: 0 },
            batteries: vec![],
            locked: Vec::<LockedView>::new(),
            fans: vec![],
            volts: vec![],
            uptime_secs: 0,
        }
    }

    #[test]
    fn menu_lines_exact() {
        let s = sample(vec![gpu(GpuKind::Integrated, 90.0, 80.0), gpu(GpuKind::Discrete, 20.0, 38.0)]);
        assert_eq!(menu_lines(&s), vec!["Processor  14% · 52 °C", "Graphics card  20% · 38 °C", "Memory  12.6 of 30.5 GB", "Main drive  621 GB free"]);
    }

    #[test]
    fn menu_lines_with_missing_gpu() {
        let lines = menu_lines(&sample(vec![gpu(GpuKind::Integrated, 90.0, 80.0)]));
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|l| !l.starts_with("Graphics card")));
        let asleep = Gpu { load_pct: None, temp_c: None, asleep: true, ..gpu(GpuKind::Discrete, 0.0, 0.0) };
        assert_eq!(menu_lines(&sample(vec![asleep]))[1], "Graphics card  asleep");
    }

    // ---- putting the icon up ----

    #[test]
    fn the_tray_is_tried_again_soon_and_then_once_a_minute() {
        let waits: Vec<u64> = (1..=6).map(|n| retry_wait(n).as_secs()).collect();
        assert_eq!(waits, [2, 5, 15, 60, 60, 60]);
        assert_eq!(retry_wait(u32::MAX).as_secs(), 60);
    }

    struct TestTray;

    impl ksni::Tray for TestTray {
        fn id(&self) -> String {
            "lunaris-test".into()
        }
        fn title(&self) -> String {
            "first".into()
        }
    }

    /// The part of a bar that matters here: it notes which tray items registered.
    struct StandInBar(std::sync::mpsc::Sender<String>);

    #[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
    impl StandInBar {
        fn register_status_notifier_item(&self, service: &str) {
            let _ = self.0.send(service.to_string());
        }
        #[zbus(property)]
        fn is_status_notifier_host_registered(&self) -> bool {
            true
        }
    }

    /// Sign-in as it went wrong, on a bus of its own: the tray starts before there is a bus, the bus comes, a few
    /// seconds later the bar comes, and then the bar restarts. The test runs itself a second time as a child whose
    /// `DBUS_SESSION_BUS_ADDRESS` is the private bus, so the desktop's own bus is never spoken to.
    #[test]
    #[ignore = "starts a private dbus-daemon and takes about ten seconds; run by hand"]
    fn the_icon_registers_when_the_bar_comes_up_late_and_again_when_it_restarts() {
        const CHILD: &str = "LUNARIS_TRAY_TEST_SOCKET";
        let Ok(socket) = std::env::var(CHILD) else {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("bus");
            let done = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tray::tests::the_icon_registers_when_the_bar_comes_up_late_and_again_when_it_restarts", "--ignored", "--nocapture"])
                .env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={}", socket.display()))
                .env(CHILD, &socket)
                .status()
                .unwrap();
            assert!(done.success());
            return;
        };
        struct Bus(std::process::Child);
        impl Drop for Bus {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let t0 = std::time::Instant::now();
        let say = |what: &str| println!("{:5.1} s  {what}", t0.elapsed().as_secs_f32());
        assert!(!Path::new(&socket).exists());
        let (up_tx, up_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || up_tx.send(spawn_until_it_works(|| TestTray)).unwrap());
        say("the tray thread runs; there is no bus yet");
        assert!(up_rx.recv_timeout(Duration::from_secs(1)).is_err(), "nothing to connect to: it is waiting to try again");
        let _bus = Bus(std::process::Command::new("dbus-daemon").args(["--session", "--nofork", "--nopidfile", &format!("--address=unix:path={socket}")]).spawn().unwrap());
        say("the bus is up, without a bar");
        let handle = up_rx.recv_timeout(Duration::from_secs(10)).expect("the second try connects and waits for the bar");
        say("the tray is connected and waits for a bar");
        assert!(!handle.is_closed());
        assert!(TestTray.spawn().is_err(), "a plain spawn gives up at once here: how the icon went missing for a whole session");
        std::thread::sleep(Duration::from_secs(3));
        for turn in ["the bar comes up", "the bar comes back after a restart"] {
            let (tx, rx) = std::sync::mpsc::channel();
            let bar = zbus::blocking::connection::Builder::session().unwrap().serve_at("/StatusNotifierWatcher", StandInBar(tx)).unwrap().name("org.kde.StatusNotifierWatcher").unwrap().build().unwrap();
            say(turn);
            let item = rx.recv_timeout(Duration::from_secs(5)).expect("the item registers");
            assert!(item.starts_with("org.kde.StatusNotifierItem-"), "{item}");
            // The bar can read the item, and updates reach it.
            let read = zbus::blocking::Proxy::new(&bar, item.as_str(), "/StatusNotifierItem", "org.kde.StatusNotifierItem").unwrap();
            assert_eq!(read.get_property::<String>("Id").unwrap(), "lunaris-test");
            assert_eq!(handle.update(|_| 1), Some(1));
            say(&format!("registered: {item}"));
            bar.close().unwrap();
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    // ---- the menu ----

    /// A readable skeleton of the menu: label, plus what kind of item it is.
    fn skeleton(items: &[MenuItem<LunarisTray>]) -> Vec<String> {
        items
            .iter()
            .map(|i| match i {
                MenuItem::Standard(s) => format!("{}{}", if s.enabled { "" } else { "(off) " }, s.label),
                MenuItem::SubMenu(s) => format!("> {} [{}]", s.label, s.submenu.iter().map(|p| match p { MenuItem::Standard(x) => x.label.clone(), _ => "?".into() }).collect::<Vec<_>>().join(", ")),
                MenuItem::Checkmark(c) => format!("[{}] {}", if c.checked { "x" } else { " " }, c.label),
                MenuItem::Separator => "---".to_string(),
                _ => "?".to_string(),
            })
            .collect()
    }

    fn state(muted: Option<&str>, mini: bool) -> TrayState {
        TrayState { lines: vec!["Processor  14% · 52 °C".into(), "Memory  12.6 of 30.5 GB".into()], warn: false, muted_until: muted.map(String::from), mini_open: mini }
    }

    #[test]
    fn the_tray_lists_the_pages_in_the_order_of_the_sidebar() {
        let route = include_str!("../../renderer/js/lib/route.js");
        let nav = &route[route.find("NAV_GROUPS = [").unwrap()..];
        let nav = &nav[..nav.find("];").unwrap()];
        let mut sidebar: Vec<String> = Vec::new();
        for line in nav.lines().filter(|l| l.contains("pages: [")) {
            let list = &line[line.find("pages: [").unwrap() + 8..];
            sidebar.extend(list[..list.find(']').unwrap()].split(',').map(|p| p.trim().trim_matches('\'').to_string()));
        }
        assert_eq!(sidebar.len(), 14);
        assert_eq!(PAGES.iter().map(|p| p.0.to_string()).collect::<Vec<_>>(), sidebar);
    }

    #[test]
    fn the_menu_is_readings_then_open_then_pages_then_mini_then_mute_then_quit() {
        let all_pages: Vec<&str> = PAGES.iter().map(|p| p.1).collect();
        let want = vec![
            "(off) Processor  14% · 52 °C".to_string(),
            "(off) Memory  12.6 of 30.5 GB".to_string(),
            "---".to_string(),
            "Open Lunaris".to_string(),
            format!("> Open page [{}]", all_pages.join(", ")),
            "Ready to play?".to_string(),
            "[ ] Mini mode".to_string(),
            "---".to_string(),
            "Mute alerts for 1 hour".to_string(),
            "---".to_string(),
            "Quit".to_string(),
        ];
        assert_eq!(skeleton(&menu_items(&state(None, false))), want);
    }

    #[test]
    fn the_page_submenu_is_the_page_list_and_nothing_else() {
        let items = menu_items(&state(None, false));
        let sub = items.iter().find_map(|i| if let MenuItem::SubMenu(s) = i { Some(s) } else { None }).unwrap();
        let labels: Vec<String> = sub.submenu.iter().map(|i| if let MenuItem::Standard(s) = i { s.label.clone() } else { panic!("only plain items") }).collect();
        assert_eq!(labels, PAGES.iter().map(|p| p.1.to_string()).collect::<Vec<_>>());
        assert_eq!(labels.len(), 14);
        // No page sits loose in the top level any more.
        let top = skeleton(&items);
        assert!(top.iter().all(|l| !PAGES.iter().any(|p| l == p.1)), "{top:?}");
    }

    #[test]
    fn mini_mode_is_ticked_only_while_it_is_open() {
        let ticked = |mini| menu_items(&state(None, mini)).into_iter().find_map(|i| if let MenuItem::Checkmark(c) = i { Some(c.checked) } else { None });
        assert_eq!(ticked(true), Some(true));
        assert_eq!(ticked(false), Some(false));
    }

    #[test]
    fn the_mute_item_says_until_when_and_offers_to_unmute() {
        assert_eq!(mute_label(None), "Mute alerts for 1 hour");
        assert_eq!(mute_label(Some("14:30")), "Alerts muted until 14:30 \u{2014} unmute");
        assert!(skeleton(&menu_items(&state(Some("14:30"), false))).contains(&"Alerts muted until 14:30 \u{2014} unmute".to_string()));
        assert!(!skeleton(&menu_items(&state(Some("14:30"), false))).iter().any(|l| l.starts_with("Mute alerts")));
    }

    #[test]
    fn a_menu_without_readings_has_no_leading_separator_and_items_carry_icon_names() {
        let items = menu_items(&TrayState::default());
        assert!(matches!(&items[0], MenuItem::Standard(s) if s.label == "Open Lunaris"));
        for i in &items {
            match i {
                MenuItem::Standard(s) if ["Open Lunaris", "Quit"].contains(&s.label.as_str()) => assert!(!s.icon_name.is_empty(), "{}", s.label),
                MenuItem::SubMenu(s) => assert!(!s.icon_name.is_empty()),
                MenuItem::Checkmark(c) => assert!(!c.icon_name.is_empty()),
                _ => {}
            }
        }
    }

    #[test]
    fn the_mute_write_runs_on_another_thread_than_the_caller() {
        let me = std::thread::current().id();
        let (tx, rx) = std::sync::mpsc::channel();
        let h = off_thread(move || tx.send(std::thread::current().id()).unwrap());
        h.join().unwrap();
        assert_ne!(rx.recv().unwrap(), me);
    }

    #[test]
    fn the_clock_is_hours_and_minutes() {
        let t = clock_text(1_796_774_400 + 5 * 3600 + 7 * 60);
        assert_eq!(t.len(), 5);
        assert_eq!(t.as_bytes()[2], b':');
        assert!(t.bytes().enumerate().all(|(i, b)| i == 2 || b.is_ascii_digit()));
    }

    #[test]
    fn toggle_action_decides() {
        assert_eq!(toggle_action(true, false), ToggleAction::Hide);
        assert_eq!(toggle_action(false, false), ToggleAction::Show);
        assert_eq!(toggle_action(true, true), ToggleAction::Show);
        assert_eq!(toggle_action(false, true), ToggleAction::Show);
    }

    fn exec_line(exe: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        set_autostart(&p, true, Path::new(exe)).unwrap();
        let text = std::fs::read_to_string(p.autostart_dir.join("lunaris.desktop")).unwrap();
        text.lines().find(|l| l.starts_with("Exec=")).unwrap().to_string()
    }

    #[test]
    fn autostart_exec_escapes_percent() {
        assert_eq!(exec_line("/opt/100%/lunaris"), "Exec=\"/opt/100%%/lunaris\" --hidden");
    }

    #[test]
    fn autostart_exec_escapes_quote_backslash_dollar_backtick() {
        assert_eq!(exec_line("/a\"b"), "Exec=\"/a\\\\\"b\" --hidden");
        assert_eq!(exec_line("/a\\b"), "Exec=\"/a\\\\\\\\b\" --hidden");
        assert_eq!(exec_line("/a$b"), "Exec=\"/a\\\\$b\" --hidden");
        assert_eq!(exec_line("/a`b"), "Exec=\"/a\\\\`b\" --hidden");
    }

    #[test]
    fn autostart_rejects_newline_in_path() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        assert!(set_autostart(&p, true, Path::new("/a\nExec=evil")).is_err());
        assert!(!autostart_enabled(&p));
    }

    #[test]
    fn autostart_creates_missing_directory() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        let exe = dir.path().join("lunaris");
        std::fs::write(&exe, "").unwrap();
        assert!(!p.autostart_dir.exists());
        set_autostart(&p, true, &exe).unwrap();
        assert!(autostart_enabled(&p));
        assert!(!p.autostart_dir.join("lunaris.desktop.tmp").exists());
    }

    #[test]
    fn autostart_off_leaves_other_files_alone() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        let exe = dir.path().join("lunaris");
        std::fs::write(&exe, "").unwrap();
        std::fs::create_dir_all(&p.autostart_dir).unwrap();
        std::fs::write(p.autostart_dir.join("other.desktop"), "x").unwrap();
        set_autostart(&p, true, &exe).unwrap();
        set_autostart(&p, false, &exe).unwrap();
        assert!(p.autostart_dir.join("other.desktop").exists());
        assert!(!autostart_enabled(&p));
    }

    #[test]
    fn autostart_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        let exe = dir.path().join("lunaris");
        std::fs::write(&exe, "").unwrap();
        assert!(!autostart_enabled(&p));
        set_autostart(&p, true, &exe).unwrap();
        assert!(autostart_enabled(&p));
        let text = std::fs::read_to_string(p.autostart_dir.join("lunaris.desktop")).unwrap();
        assert!(text.contains(&format!("Exec={} --hidden\n", exe.display())));
        assert!(text.starts_with("[Desktop Entry]"));
        set_autostart(&p, false, &exe).unwrap();
        assert!(!autostart_enabled(&p));
        set_autostart(&p, false, &exe).unwrap();
    }

    #[test]
    fn autostart_written_after_an_update_replaced_the_running_program_names_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        // What the kernel answers for a program whose file was replaced while it runs.
        set_autostart(&p, true, Path::new("/usr/bin/lunaris (deleted)")).unwrap();
        let text = std::fs::read_to_string(p.autostart_dir.join("lunaris.desktop")).unwrap();
        assert!(text.contains("Exec=/usr/bin/lunaris --hidden\n"), "{text}");
    }

    /// A copy of the program in a temp folder, and an entry with this `Exec` line.
    fn pc_with(exec: &dyn Fn(&Path) -> String) -> (tempfile::TempDir, Paths, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        let exe = dir.path().join("my apps/lunaris");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "").unwrap();
        std::fs::create_dir_all(&p.autostart_dir).unwrap();
        std::fs::write(autostart_file(&p), format!("[Desktop Entry]\nName=Lunaris\nExec={}\nX-Mine=kept\n", exec(&exe))).unwrap();
        (dir, p, exe)
    }

    fn entry(p: &Paths) -> String {
        std::fs::read_to_string(autostart_file(p)).unwrap()
    }

    #[test]
    fn the_line_an_older_version_wrote_after_an_update_is_put_right() {
        let (_d, p, exe) = pc_with(&|e| format!("\"{} (deleted)\" --hidden", e.display()));
        let before = entry(&p);
        assert!(!autostart_enabled(&p), "{before}");
        assert!(repair_autostart(&p));
        assert!(autostart_enabled(&p));
        assert_eq!(entry(&p), before.replace(" (deleted)", ""), "only that");
        assert!(entry(&p).contains(&format!("Exec=\"{}\" --hidden\n", exe.display())));
        assert!(!repair_autostart(&p), "nothing left to do");
    }

    #[test]
    fn every_other_line_that_starts_nothing_stays_as_it_is_and_is_shown_as_off() {
        // The first is on a drive that is not there right now: it will be again.
        type Exec<'a> = &'a dyn Fn(&Path) -> String;
        let exec: [(Exec, bool); 9] = [
            (&|_| "/mnt/usb/lunaris --hidden".into(), false),
            (&|_| "\"/mnt/usb/my apps/lunaris (deleted)\" --hidden".into(), false),
            (&|e| format!("\"{} (deleted)\" --hidden --more", e.display()), false),
            (&|e| format!("\"{} (deleted)\"", e.display()), false),
            (&|e| format!("\"{} (deleted)\" --hidden\nHidden=true", e.display()), false),
            (&|e| format!("\"{}/other (deleted)\" --hidden", e.parent().unwrap().display()), false),
            (&|_| "lunaris --hidden".into(), true),
            (&|_| "env A=1 /mnt/usb/lunaris --hidden".into(), true),
            (&|e| format!("\"{}\" --hidden", e.display()), true),
        ];
        for (n, (exec, on)) in exec.iter().enumerate() {
            let (_d, p, exe) = pc_with(exec);
            std::fs::write(exe.with_file_name("other"), "").unwrap();
            let before = entry(&p);
            assert_eq!(autostart_enabled(&p), *on, "{n}");
            assert!(!repair_autostart(&p) && entry(&p) == before, "{n}");
        }
        // Never through a link, and nothing is made where there was nothing.
        let (d, p, _) = pc_with(&|e| format!("\"{} (deleted)\" --hidden", e.display()));
        std::fs::rename(autostart_file(&p), d.path().join("mine.desktop")).unwrap();
        assert!(!repair_autostart(&p) && !autostart_file(&p).exists());
        std::os::unix::fs::symlink(d.path().join("mine.desktop"), autostart_file(&p)).unwrap();
        assert!(!repair_autostart(&p) && autostart_file(&p).is_symlink());
    }

    #[test]
    fn autostart_exec_is_quoted_when_path_has_space() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::under(dir.path());
        set_autostart(&p, true, Path::new("/opt/my apps/lunaris")).unwrap();
        let text = std::fs::read_to_string(p.autostart_dir.join("lunaris.desktop")).unwrap();
        assert!(text.contains("Exec=\"/opt/my apps/lunaris\" --hidden\n"));
    }

    #[test]
    fn tray_icons_decode() {
        for bytes in [TRAY_PNG, TRAY_WARN_PNG] {
            let icons = argb(bytes);
            assert_eq!(icons.len(), 1);
            assert_eq!((icons[0].width, icons[0].data.len()), (24, 24 * 24 * 4));
        }
    }
}
