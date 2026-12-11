//! The shared alert state: the rule engine, the latest crash list, the places
//! that add "worth a look" items, and the delivery of notifications and sounds.

use crate::actionlog::{ActionEntry, ALERT_ACTION};
use crate::alerts::{metrics, ActiveAlert, AlertEvent, Engine, Kind, Level};
use crate::config::{save_state, Config, State};
use crate::crashes::{list_crashes, new_crashes, Crash};
use crate::notify::{deliver, Look, Notifier};
use crate::paths::Paths;
use crate::runner::Runner;
use crate::sample::Sample;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

pub type LookProvider = Box<dyn Fn() -> Vec<Look> + Send + Sync>;

type SharedProvider = Arc<dyn Fn() -> Vec<Look> + Send + Sync>;

/// Settings and bookkeeping shared by every part of the app.
pub struct Shared {
    pub paths: Paths,
    pub config: RwLock<Config>,
    pub state: Mutex<State>,
    /// Set when `config.json` could not be used at start-up (see `config::SETTINGS_TROUBLE`);
    /// cleared by the owner on the Settings page after looking at the protected list.
    pub settings_trouble: Mutex<Option<String>>,
    /// Taken for the whole of a state save, so saves reach the disk in the order their snapshots were taken.
    save_lock: Mutex<()>,
}

impl Shared {
    /// `settings_trouble` as found at start-up (see `config::load_startup`); it is
    /// also written to the state file so it survives a restart.
    pub fn new(paths: Paths, config: Config, mut state: State, settings_trouble: Option<String>) -> Shared {
        let trimmed = crate::apps::lastused::trim(&mut state.app_last_seen);
        let changed = state.settings_trouble != settings_trouble || trimmed;
        state.settings_trouble = settings_trouble.clone();
        let shared = Shared { paths, config: RwLock::new(config), state: Mutex::new(state), settings_trouble: Mutex::new(settings_trouble), save_lock: Mutex::new(()) };
        if changed {
            shared.persist_state();
        }
        shared
    }

    /// Writes the current state to disk. The `state` lock is held only to copy
    /// the value, never during the file work (nothing that takes `state` ever
    /// waits for the disk). Call it after the lock that changed the state is released.
    pub fn persist_state(&self) {
        let _order = lock(&self.save_lock);
        let snapshot = lock(&self.state).clone();
        let _ = save_state(&self.paths, &snapshot);
    }

    pub fn trouble(&self) -> Option<String> {
        lock(&self.settings_trouble).clone()
    }

    /// Only the owner's "Settings are fine" does this; it is saved, so it stays cleared.
    pub fn clear_trouble(&self) {
        *lock(&self.settings_trouble) = None;
        lock(&self.state).settings_trouble = None;
        self.persist_state();
        crate::config::mark_bad_seen(&self.paths);
    }

    /// Removing anything is refused while the settings could not be read: the
    /// owner's own protected folders may be missing from the list.
    pub fn removal_gate(&self) -> Result<(), String> {
        match self.trouble() {
            Some(t) => Err(t),
            None => Ok(()),
        }
    }
}

impl crate::startup::switch::Memory for Shared {
    fn instances(&self) -> Vec<String> {
        crate::startup::units::remembered_instances(&lock(&self.state).startup_off_instances)
    }
    fn set_instances(&self, names: Vec<String>) {
        let names = crate::startup::units::remembered_instances(&names);
        {
            let mut st = lock(&self.state);
            if st.startup_off_instances == names {
                return;
            }
            st.startup_off_instances = names;
        }
        self.persist_state();
    }
}

// Lock rule: never hold two hub/shared locks at once (the one exception is
// `persist_state`: `save_lock`, then `state` only to copy it, and nothing that
// holds `state` ever takes `save_lock`). Copy a value out of one in its own
// statement before taking another; this rules out lock-order deadlocks.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn look_text(a: &ActiveAlert) -> String {
    let v = a.value.round() as i64;
    let name = a.subject.as_str();
    match a.kind {
        Kind::DiskFull => format!("{} is {v}% full", crate::alerts::disk_name(name)),
        Kind::CpuHot => format!("Processor is running hot ({v} °C)"),
        Kind::GpuHot => format!("Graphics card is running hot ({v} °C)"),
        Kind::DriveHot => format!("{name} is running hot ({v} °C)"),
        Kind::MemoryFull => format!("Memory is nearly full ({v}%)"),
        Kind::Crash => format!("{name} crashed"),
        Kind::Health => format!("{name}: its health got worse"),
        Kind::AfterUpdate => name.to_string(),
    }
}

/// 128 random bits as hex, from the system's random source.
fn random_hex() -> String {
    use std::io::Read;
    let mut b = [0u8; 16];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        // No random source: fall back on the clock and process id (still unique per install).
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        b = (t ^ (u128::from(std::process::id()) << 64)).to_le_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

const KEEP_ANNOUNCED: usize = 200;

pub struct AlertHub {
    shared: Arc<Shared>,
    engine: Mutex<Engine>,
    providers: Mutex<Vec<SharedProvider>>,
    crashes: Mutex<Vec<Crash>>,
    /// Crashes after this moment are "worth a look" (the previous time the window was shown).
    look_since: Mutex<i64>,
    notifier: Arc<dyn Notifier>,
    runner: Arc<dyn Runner>,
    bundled: PathBuf,
    /// When each (kind, subject) last left an `alert` line in the action log.
    logged: Mutex<std::collections::HashMap<(Kind, String), i64>>,
    /// A game is fullscreen right now: quiet notices that can wait stay unsent.
    game_open: std::sync::atomic::AtomicBool,
    /// A quiet notice that came while a game was fullscreen: sent once when the session ends.
    held_notice: Mutex<Option<(String, String)>>,
    /// Drive-health alerts raised by a finished self-test while a game was fullscreen: sent when it ends.
    held_drive: Mutex<Vec<AlertEvent>>,
    /// Asks the game tracker for a look that is not older than ten seconds (set once at start-up).
    game_refresh: Mutex<Option<GameRefresh>>,
    /// How many alert lines were written to the action log (the weekly card is made again when it changes).
    alerts_logged: std::sync::atomic::AtomicU64,
}

type GameRefresh = Arc<dyn Fn() + Send + Sync>;

/// The same alert is written to the action log at most once in this long.
const ALERT_LOG_EVERY_S: i64 = 600;

impl AlertHub {
    pub fn new(shared: Arc<Shared>, notifier: Arc<dyn Notifier>, runner: Arc<dyn Runner>, bundled: PathBuf) -> AlertHub {
        let since = lock(&shared.state).last_shown;
        AlertHub { shared, engine: Mutex::new(Engine::new()), providers: Mutex::new(Vec::new()), crashes: Mutex::new(Vec::new()), look_since: Mutex::new(since), notifier, runner, bundled, logged: Mutex::new(Default::default()), game_open: Default::default(), held_notice: Mutex::new(None), held_drive: Mutex::new(Vec::new()), game_refresh: Mutex::new(None), alerts_logged: Default::default() }
    }

    /// The game tracker says whether a game is fullscreen. When it ends, a quiet notice that was held back
    /// is sent (once, and still subject to Mute).
    pub fn set_game_open(&self, open: bool) {
        self.set_game_open_at(open, crate::now_s());
    }

    pub fn set_game_open_at(&self, open: bool, now_s: i64) {
        self.game_open.store(open, std::sync::atomic::Ordering::Relaxed);
        if !open {
            let held = lock(&self.held_notice).take();
            if let Some((title, body)) = held {
                self.after_update_notice(&title, &body, now_s);
            }
            let drive: Vec<AlertEvent> = std::mem::take(&mut *lock(&self.held_drive));
            for ev in drive {
                self.send(&ev, now_s);
            }
        }
    }

    /// How the hub asks the game tracker for a look that is at most ten seconds old.
    pub fn set_game_refresh(&self, f: impl Fn() + Send + Sync + 'static) {
        *lock(&self.game_refresh) = Some(Arc::new(f));
    }

    /// Before a notice or sound goes out: a game that started a moment ago is known by now. Never called
    /// on the sampler thread, and no hub lock is held while the look runs. Without a tracker it does nothing.
    fn fresh_game(&self) {
        let f = lock(&self.game_refresh).clone();
        if let Some(f) = f {
            f();
        }
    }

    /// The quiet "worth a look" after an update. Same path as every alert (so Mute applies), no sound. While a
    /// game is fullscreen it is held (the first one) and sent when the session ends; returns whether it was sent.
    pub fn after_update_notice(&self, title: &str, body: &str, now_s: i64) -> bool {
        self.fresh_game();
        if self.game_open.load(std::sync::atomic::Ordering::Relaxed) {
            lock(&self.held_notice).get_or_insert((title.to_string(), body.to_string()));
            return false;
        }
        let ev = AlertEvent { kind: Kind::AfterUpdate, level: Level::Notice, subject: title.to_string(), value: 0.0, title: title.to_string(), body: body.to_string() };
        self.send(&ev, now_s);
        true
    }

    pub fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    /// The first time the app runs, remember when; crashes before that are never announced.
    pub fn ensure_installed(&self, now_s: i64) {
        let first = {
            let mut st = lock(&self.shared.state);
            let first = st.installed_at == 0;
            if first {
                st.installed_at = now_s;
            }
            first
        };
        if first {
            self.shared.persist_state();
        }
    }

    /// The window is being shown: crashes seen from now on are new to the owner.
    pub fn mark_shown(&self, now_s: i64) {
        let prev = {
            let mut st = lock(&self.shared.state);
            let prev = st.last_shown;
            st.last_shown = now_s;
            prev
        };
        self.shared.persist_state();
        *lock(&self.look_since) = prev;
    }

    /// This install's random salt, made once and saved (never shown anywhere).
    pub fn install_salt(&self) -> String {
        let (salt, fresh) = {
            let mut st = lock(&self.shared.state);
            let fresh = st.install_salt.is_empty();
            if fresh {
                st.install_salt = random_hex();
            }
            (st.install_salt.clone(), fresh)
        };
        if fresh {
            self.shared.persist_state();
        }
        salt
    }

    pub fn add_look_provider(&self, p: LookProvider) {
        lock(&self.providers).push(Arc::from(p));
    }

    pub fn active(&self) -> Vec<ActiveAlert> {
        lock(&self.engine).active()
    }

    /// An alert fired: one line in the action log, so History can mark it on its time axis.
    /// Not again for the same kind and subject within ten minutes.
    fn record_alert(&self, ev: &AlertEvent, now_s: i64) {
        {
            let mut seen = lock(&self.logged);
            let key = (ev.kind, ev.subject.clone());
            if seen.get(&key).is_some_and(|&t| now_s >= t && now_s - t < ALERT_LOG_EVERY_S) {
                return;
            }
            seen.insert(key, now_s);
        }
        let entry = ActionEntry { time: now_s, action: ALERT_ACTION.into(), target: format!("{:?}", ev.kind), freed_bytes: 0, ok: true, message: ev.title.clone() };
        let _ = crate::actionlog::append(&self.shared.paths, &entry);
        self.alerts_logged.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// How many alert lines this run has written to the action log.
    pub fn alerts_logged(&self) -> u64 {
        self.alerts_logged.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn send(&self, ev: &AlertEvent, now_s: i64) {
        self.fresh_game();
        self.record_alert(ev, now_s);
        let cfg = self.shared.config.read().unwrap_or_else(|e| e.into_inner()).clone();
        let st = lock(&self.shared.state).clone();
        deliver(ev, &cfg, &st, now_s, &*self.notifier, &*self.runner, &self.shared.paths, &self.bundled);
    }

    /// Called after every sample.
    pub fn on_sample(&self, sample: &Sample) {
        let cfg = self.shared.config.read().unwrap_or_else(|e| e.into_inner()).alerts.clone();
        let events = lock(&self.engine).step(sample.t_ms, &metrics(sample), &cfg);
        for ev in events {
            // Playing a sound takes a moment; keep the sampling thread free.
            self.deliver_detached(ev, sample.t_ms / 1000);
        }
    }

    fn deliver_detached(&self, ev: AlertEvent, now_s: i64) {
        self.record_alert(&ev, now_s);
        self.deliver_with(ev, now_s, false);
    }

    fn deliver_with(&self, ev: AlertEvent, now_s: i64, ignore_mute: bool) {
        let cfg = self.shared.config.read().unwrap_or_else(|e| e.into_inner()).clone();
        let mut st = lock(&self.shared.state).clone();
        if ignore_mute {
            st.mute_until = 0;
        }
        let (n, r, p, b) = (self.notifier.clone(), self.runner.clone(), self.shared.paths.clone(), self.bundled.clone());
        let refresh = lock(&self.game_refresh).clone();
        std::thread::spawn(move || {
            if let Some(f) = refresh {
                f();
            }
            deliver(&ev, &cfg, &st, now_s, &*n, &*r, &p, &b);
        });
    }

    /// Look for new crashes (called once a minute) and announce them quietly.
    pub fn check_crashes(&self, now_s: i64) {
        let all = list_crashes(&*self.runner);
        let fresh = {
            let mut st = lock(&self.shared.state);
            let fresh = new_crashes(&all, &st);
            if !fresh.is_empty() {
                st.announced_crashes.extend(fresh.iter().map(|c| c.id.clone()));
                let extra = st.announced_crashes.len().saturating_sub(KEEP_ANNOUNCED);
                st.announced_crashes.drain(..extra);
            }
            fresh
        };
        if !fresh.is_empty() {
            self.shared.persist_state();
        }
        *lock(&self.crashes) = all;
        let enabled = self.shared.config.read().unwrap_or_else(|e| e.into_inner()).alerts.crash_enabled;
        if !enabled {
            return;
        }
        for c in fresh {
            let ev = AlertEvent {
                kind: Kind::Crash,
                level: Level::Notice,
                subject: c.program().to_string(),
                value: 0.0,
                title: format!("A program crashed: {}", c.program()),
                body: "It stopped unexpectedly. The Logs page has the details.".into(),
            };
            self.send(&ev, now_s);
        }
    }

    /// A fresh drive reading: announce each drive whose verdict got worse since
    /// the saved one (once; the new verdict is saved, so a restart does not
    /// repeat it). The mute is honoured by the delivery; while muted a worse verdict is
    /// not saved, so the first check after the mute announces it.
    pub fn check_drive_health(&self, drives: &[crate::health::DriveHealth], now_s: i64) {
        self.check_drives(drives, now_s, false);
    }

    /// The same, for a read made because a self-test just ended badly: while a game is fullscreen the alert
    /// is held and sent when the session ends (the Drives page and Advice show the verdict at once).
    pub fn check_drive_health_after_selftest(&self, drives: &[crate::health::DriveHealth], now_s: i64) {
        self.check_drives(drives, now_s, true);
    }

    fn check_drives(&self, drives: &[crate::health::DriveHealth], now_s: i64, hold_in_game: bool) {
        if hold_in_game {
            self.fresh_game();
        }
        let (worse, changed) = {
            let mut st = lock(&self.shared.state);
            let muted = now_s < st.mute_until;
            crate::health::worsening(&mut st.drive_verdicts, drives, muted)
        };
        if changed {
            self.shared.persist_state();
        }
        for w in worse {
            if hold_in_game && self.game_open.load(std::sync::atomic::Ordering::Relaxed) {
                lock(&self.held_drive).push(w.event);
            } else {
                self.send(&w.event, now_s);
            }
        }
    }

    pub fn worth_a_look(&self) -> Vec<Look> {
        let mut out: Vec<Look> = self
            .active()
            .into_iter()
            .map(|a| Look { id: format!("alert:{:?}:{}", a.kind, a.subject), text: look_text(&a), page: "overview".into() })
            .collect();
        let since = *lock(&self.look_since);
        let installed = lock(&self.shared.state).installed_at;
        let crash_enabled = self.shared.config.read().unwrap_or_else(|e| e.into_inner()).alerts.crash_enabled;
        if crash_enabled {
            let crashes = lock(&self.crashes).clone();
            out.extend(crashes.iter().filter(|c| c.time_s > since && c.time_s > installed).map(|c| Look {
                id: format!("crash:{}", c.id),
                text: format!("{} crashed", c.program()),
                page: "logs".into(),
            }));
        }
        let providers = lock(&self.providers).clone();
        for p in providers {
            out.extend(p());
        }
        out
    }

    /// When the mute ends, if alerts are muted right now.
    pub fn muted_until(&self, now_s: i64) -> Option<i64> {
        let until = lock(&self.shared.state).mute_until;
        (now_s < until).then_some(until)
    }

    pub fn mute_for(&self, minutes: u32, now_s: i64) {
        lock(&self.shared.state).mute_until = if minutes == 0 { 0 } else { now_s + minutes as i64 * 60 };
        self.shared.persist_state();
    }

    /// A sample Alarm of the given kind, so the owner can hear its sound.
    pub fn test_alert(&self, kind: Kind, now_s: i64) {
        let ev = crate::commands::sample_alarm(kind);
        self.deliver_with(ev, now_s, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    #[derive(Default)]
    struct Rec(Mutex<Vec<String>>);
    impl Notifier for Rec {
        fn notify(&self, t: &str, _: &str, _: bool) {
            self.0.lock().unwrap().push(t.into());
        }
    }

    const FIXTURE: &[u8] = include_bytes!("../tests/fixtures/coredumpctl-list.json");

    fn hub(d: &tempfile::TempDir, state: State, cfg: Config) -> (AlertHub, Arc<Rec>) {
        let shared = Arc::new(Shared::new(Paths::under(d.path()), cfg, state, None));
        let rec = Arc::new(Rec::default());
        let runner = Arc::new(FakeRunner::new().reply(&["coredumpctl"], 0, FIXTURE, b""));
        (AlertHub::new(shared, rec.clone(), runner, PathBuf::from("/b")), rec)
    }

    /// Advice reads the state and asks the hub in one go; the hub locks the same
    /// state. Holding the first lock across the second call froze the installed app.
    #[test]
    fn advice_can_read_the_state_and_ask_the_hub_without_freezing() {
        let d = tempfile::tempdir().unwrap();
        let st = State { app_last_seen: [("pkg:x".to_string(), 7)].into(), ..State::default() };
        let (h, _) = hub(&d, st, Config::default());
        let h = Arc::new(h);
        let (tx, rx) = std::sync::mpsc::channel();
        let h2 = h.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::advice::hub_parts(h2.shared(), Some(&h2)));
        });
        let (seen, alarm, _looks) = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("froze: a lock was held across the hub call");
        assert_eq!(seen.get("pkg:x"), Some(&7));
        assert!(!alarm);
    }

    #[test]
    fn the_after_update_notice_is_quiet_obeys_mute_and_waits_while_a_game_is_open() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec) = hub(&d, State::default(), Config::default());
        assert!(h.after_update_notice("Worth a look after the update: a.service failed", "body", 1_796_400_000));
        assert_eq!(rec.0.lock().unwrap().len(), 1);
        h.set_game_open(true);
        assert!(!h.after_update_notice("again", "body", 1_796_400_100));
        assert_eq!(rec.0.lock().unwrap().len(), 1, "nothing is raised while a game is fullscreen");
        // It is kept, not dropped: sent once when the session ends.
        h.set_game_open_at(false, 1_796_400_150);
        assert_eq!(*rec.0.lock().unwrap(), vec!["Worth a look after the update: a.service failed", "again"]);
        h.set_game_open_at(false, 1_796_400_160);
        assert_eq!(rec.0.lock().unwrap().len(), 2, "only once");
        // Still subject to Mute when it is finally sent.
        h.set_game_open_at(true, 1_796_400_170);
        h.after_update_notice("held", "body", 1_796_400_180);
        h.mute_for(30, 1_796_400_190);
        h.set_game_open_at(false, 1_796_400_200);
        assert_eq!(rec.0.lock().unwrap().len(), 2, "Mute applies to a held notice too");
        h.after_update_notice("muted", "body", 1_796_400_300);
        assert_eq!(rec.0.lock().unwrap().len(), 2, "Mute applies");
        assert_eq!(crate::notify::sound_for(Kind::AfterUpdate), None);
    }

    #[test]
    fn new_crash_is_announced_once_quietly_and_listed() {
        let d = tempfile::tempdir().unwrap();
        let st = State { installed_at: 1_796_200_000, ..State::default() };
        let (h, rec) = hub(&d, st, Config::default());
        h.check_crashes(1_796_400_000);
        h.check_crashes(1_796_400_060);
        assert_eq!(*rec.0.lock().unwrap(), vec!["A program crashed: a program"]);
        assert_eq!(h.worth_a_look().len(), 1);
        assert_eq!(h.shared().state.lock().unwrap().announced_crashes.len(), 1);
        let saved = crate::config::load_state(&h.shared().paths);
        assert_eq!(saved.announced_crashes.len(), 1);
    }

    #[test]
    fn a_fired_alert_is_written_to_the_action_log_for_history_marks() {
        let d = tempfile::tempdir().unwrap();
        let (h, _rec) = hub(&d, State { installed_at: 1_796_200_000, ..State::default() }, Config::default());
        h.check_crashes(1_796_400_000);
        let marks = crate::history::marks_since(&h.shared().paths, 0);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].t_s, 1_796_400_000);
        assert_eq!(marks[0].text, "A program crashed: a program");
        assert_eq!(h.alerts_logged(), 1, "the weekly card is made again after a new alert");
        // the same alert again within ten minutes adds no line; after ten minutes it does
        h.check_crashes(1_796_400_060);
        assert_eq!(crate::history::marks_since(&h.shared().paths, 0).len(), 1);
        assert_eq!(h.alerts_logged(), 1);
        let ev = crate::commands::sample_alarm(Kind::DiskFull);
        h.record_alert(&ev, 1000);
        h.record_alert(&ev, 1000 + 599);
        assert_eq!(crate::history::marks_since(&h.shared().paths, 0).len(), 2);
        h.record_alert(&ev, 1000 + 600);
        assert_eq!(crate::history::marks_since(&h.shared().paths, 0).len(), 3);
        let other = AlertEvent { subject: "/data".into(), ..ev.clone() };
        h.record_alert(&other, 1000 + 601);
        assert_eq!(crate::history::marks_since(&h.shared().paths, 0).len(), 4);
        // a test alert is not a real one and leaves no mark
        h.test_alert(Kind::DiskFull, 5);
        assert_eq!(crate::history::marks_since(&h.shared().paths, 0).len(), 4);
    }

    #[test]
    fn crash_alerts_off_or_muted_stay_quiet_but_are_recorded() {
        let d = tempfile::tempdir().unwrap();
        let mut cfg = Config::default();
        cfg.alerts.crash_enabled = false;
        let (h, rec) = hub(&d, State { installed_at: 1, ..State::default() }, cfg);
        h.check_crashes(2_000_000_000);
        assert!(rec.0.lock().unwrap().is_empty());
        assert_eq!(h.shared().state.lock().unwrap().announced_crashes.len(), 4);

        let d2 = tempfile::tempdir().unwrap();
        let (h, rec) = hub(&d2, State { installed_at: 1, mute_until: i64::MAX, ..State::default() }, Config::default());
        h.check_crashes(2_000_000_000);
        assert!(rec.0.lock().unwrap().is_empty());
    }

    fn drive(id: &str, v: crate::health::Verdict) -> crate::health::DriveHealth {
        crate::health::DriveHealth { id: id.into(), model: "Samsung SSD 970 PRO".into(), verdict: v, reason: "80 % of its rated life used".into(), ..Default::default() }
    }

    fn health_hub(d: &tempfile::TempDir, st: State) -> (AlertHub, Arc<Rec>, Arc<FakeRunner>) {
        let shared = Arc::new(Shared::new(Paths::under(d.path()), Config::default(), st, None));
        let rec = Arc::new(Rec::default());
        let fr = Arc::new(FakeRunner::new().reply(&["pw-play"], 0, b"", b""));
        (AlertHub::new(shared, rec.clone(), fr.clone(), PathBuf::from("/b")), rec, fr)
    }

    #[test]
    fn worsening_alerts_once_and_survives_restart() {
        use crate::health::Verdict::*;
        let d = tempfile::tempdir().unwrap();
        let (h, rec, fr) = health_hub(&d, State::default());
        h.check_drive_health(&[drive("a", Healthy)], 1000);
        assert!(rec.0.lock().unwrap().is_empty());
        h.check_drive_health(&[drive("a", Watch)], 1060);
        h.check_drive_health(&[drive("a", Watch)], 1120);
        assert_eq!(*rec.0.lock().unwrap(), vec!["Samsung SSD 970 PRO: keep an eye on it — 80 % of its rated life used"]);
        // The health sound plays, also for "keep an eye on it".
        assert_eq!(fr.calls(), vec![vec!["pw-play", "--volume", "0.6", "/b/health.wav"]]);
        // A restart: the saved verdict is read back and the same verdict is not announced again.
        let (h2, rec2, _) = health_hub(&d, crate::config::load_state(&h.shared().paths));
        h2.check_drive_health(&[drive("a", Watch)], 2000);
        assert!(rec2.0.lock().unwrap().is_empty());
        h2.check_drive_health(&[drive("a", Replace)], 2060);
        assert_eq!(rec2.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_self_test_drive_alert_waits_for_the_end_of_a_game_but_the_hourly_check_does_not() {
        use crate::health::Verdict::*;
        let d = tempfile::tempdir().unwrap();
        let (h, rec, fr) = health_hub(&d, State::default());
        h.check_drive_health(&[drive("a", Healthy), drive("b", Healthy)], 1000);
        h.set_game_open_at(true, 1010);
        // The self-test read: held, and no sound.
        h.check_drive_health_after_selftest(&[drive("a", Replace), drive("b", Healthy)], 1020);
        assert!(rec.0.lock().unwrap().is_empty() && fr.calls().is_empty(), "nothing over a game");
        // The same verdict is not announced twice, then or later.
        h.check_drive_health_after_selftest(&[drive("a", Replace), drive("b", Healthy)], 1030);
        // The hourly check keeps its behaviour: it still alerts during a game.
        h.check_drive_health(&[drive("a", Replace), drive("b", Watch)], 1040);
        assert_eq!(rec.0.lock().unwrap().len(), 1);
        h.set_game_open_at(false, 1100);
        assert_eq!(rec.0.lock().unwrap().len(), 2, "the held alert is delivered when the session ends");
        h.set_game_open_at(false, 1110);
        assert_eq!(rec.0.lock().unwrap().len(), 2, "only once");
        // Without a game it goes out at once.
        h.check_drive_health_after_selftest(&[drive("a", Replace), drive("b", Replace)], 1200);
        assert_eq!(rec.0.lock().unwrap().len(), 3);
    }

    #[test]
    fn a_fresh_game_look_is_asked_for_before_a_notice_goes_out_and_may_hold_it() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec) = hub(&d, State::default(), Config::default());
        let h = Arc::new(h);
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (a, hh) = (asked.clone(), h.clone());
        // The look finds a game that started a moment ago.
        h.set_game_refresh(move || {
            a.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            hh.game_open.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        assert!(!h.after_update_notice("t", "b", 5), "held: the fresh look knew about the game");
        assert!(rec.0.lock().unwrap().is_empty());
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
        h.check_crashes(10);
        assert!(asked.load(std::sync::atomic::Ordering::SeqCst) >= 2, "a crash notice asks too");
    }

    #[test]
    fn the_install_salt_is_made_once_saved_and_differs_between_installs() {
        let d = tempfile::tempdir().unwrap();
        let (h, _, _) = health_hub(&d, State::default());
        let a = h.install_salt();
        assert_eq!(a.len(), 32);
        assert_eq!(h.install_salt(), a);
        // After a restart it is the same, so drive ids stay stable.
        let (h2, _, _) = health_hub(&d, crate::config::load_state(&h.shared().paths));
        assert_eq!(h2.install_salt(), a);
        let d2 = tempfile::tempdir().unwrap();
        let (other, _, _) = health_hub(&d2, State::default());
        assert_ne!(other.install_salt(), a);
    }

    #[test]
    fn improving_or_equal_does_not_alert() {
        use crate::health::Verdict::*;
        let d = tempfile::tempdir().unwrap();
        let st = State { drive_verdicts: [("a".to_string(), "replace".to_string())].into(), ..State::default() };
        let (h, rec, fr) = health_hub(&d, st);
        h.check_drive_health(&[drive("a", Replace)], 10);
        h.check_drive_health(&[drive("a", Watch)], 20);
        h.check_drive_health(&[drive("a", Unknown)], 30);
        assert!(rec.0.lock().unwrap().is_empty() && fr.calls().is_empty());
        assert_eq!(crate::config::load_state(&h.shared().paths).drive_verdicts["a"], "watch");
    }

    #[test]
    fn health_test_alert_plays_the_health_sound_and_bypasses_mute() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec, fr) = health_hub(&d, State { mute_until: i64::MAX, ..State::default() });
        h.test_alert(crate::commands::kind_from_name("health").unwrap(), 10);
        for _ in 0..200 {
            if !fr.calls().is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(rec.0.lock().unwrap().len(), 1);
        assert_eq!(fr.calls(), vec![vec!["pw-play", "--volume", "0.6", "/b/health.wav"]]);
    }

    #[test]
    fn muted_until_is_only_given_while_the_mute_lasts() {
        let d = tempfile::tempdir().unwrap();
        let (h, _rec, _fr) = health_hub(&d, State::default());
        assert_eq!(h.muted_until(100), None);
        h.mute_for(60, 100);
        assert_eq!(h.muted_until(101), Some(100 + 3600));
        assert_eq!(h.muted_until(100 + 3600), None);
        h.mute_for(0, 200);
        assert_eq!(h.muted_until(201), None);
    }

    #[test]
    fn mute_is_respected() {
        use crate::health::Verdict::*;
        let d = tempfile::tempdir().unwrap();
        let (h, rec, fr) = health_hub(&d, State { mute_until: i64::MAX, ..State::default() });
        h.check_drive_health(&[drive("a", Replace)], 10);
        assert!(rec.0.lock().unwrap().is_empty() && fr.calls().is_empty());
        // The muted worsening is not recorded as seen, so the first check after the mute announces it.
        assert!(!h.shared().state.lock().unwrap().drive_verdicts.contains_key("a"));
        h.mute_for(0, 20);
        h.check_drive_health(&[drive("a", Replace)], 30);
        assert_eq!(rec.0.lock().unwrap().len(), 1);
        assert_eq!(h.shared().state.lock().unwrap().drive_verdicts["a"], "replace");
    }

    #[test]
    fn an_improvement_during_a_mute_is_still_saved() {
        use crate::health::Verdict::*;
        let d = tempfile::tempdir().unwrap();
        let st = State { mute_until: i64::MAX, drive_verdicts: [("a".to_string(), "replace".to_string())].into(), ..State::default() };
        let (h, rec, _) = health_hub(&d, st);
        h.check_drive_health(&[drive("a", Watch)], 10);
        assert!(rec.0.lock().unwrap().is_empty());
        assert_eq!(h.shared().state.lock().unwrap().drive_verdicts["a"], "watch");
    }

    #[test]
    fn installed_at_set_once_and_providers_listed() {
        let d = tempfile::tempdir().unwrap();
        let (h, _) = hub(&d, State::default(), Config::default());
        h.ensure_installed(500);
        h.ensure_installed(900);
        assert_eq!(crate::config::load_state(&h.shared().paths).installed_at, 500);
        h.add_look_provider(Box::new(|| vec![Look { id: "x".into(), text: "t".into(), page: "cleanup".into() }]));
        assert_eq!(h.worth_a_look()[0].id, "x");
    }

    #[test]
    fn mute_sets_deadline_and_shown_updates_last_shown() {
        let d = tempfile::tempdir().unwrap();
        let (h, _) = hub(&d, State::default(), Config::default());
        h.mute_for(60, 1000);
        h.mark_shown(77);
        let st = crate::config::load_state(&h.shared().paths);
        assert_eq!((st.mute_until, st.last_shown), (4600, 77));
    }

    #[test]
    fn the_trouble_note_survives_a_restart_until_the_owner_clears_it() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        // First start: config damaged.
        std::fs::create_dir_all(&p.config_dir).unwrap();
        std::fs::write(p.config_dir.join("config.json"), "{ nope").unwrap();
        let start = |p: &Paths| {
            let (c, st, t) = crate::config::load_startup(p);
            Shared::new(p.clone(), c, st, t)
        };
        assert_eq!(start(&p).trouble().as_deref(), Some(crate::config::SETTINGS_TROUBLE));
        // Restart: the config is now a clean default (the bad one was set aside), the note stays.
        let s2 = start(&p);
        assert_eq!(s2.trouble().as_deref(), Some(crate::config::SETTINGS_TROUBLE));
        assert!(s2.removal_gate().is_err());
        s2.clear_trouble();
        assert_eq!(start(&p).trouble(), None, "cleared stays cleared");
        assert!(p.config_dir.join("config.json.bad.seen").exists() && !p.config_dir.join("config.json.bad").exists());
        assert_eq!(start(&p).removal_gate(), Ok(()));
    }

    #[test]
    fn a_bad_config_alone_is_trouble_even_with_a_clean_state_until_cleared() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        std::fs::create_dir_all(&p.config_dir).unwrap();
        // e.g. `--test-alert` set it aside without recording anything
        std::fs::write(p.config_dir.join("config.json.bad"), "{").unwrap();
        std::fs::write(p.config_dir.join("config.json.bad.seen"), "older").unwrap();
        let (c, st, t) = crate::config::load_startup(&p);
        let s = Shared::new(p.clone(), c, st, t);
        assert_eq!(s.trouble().as_deref(), Some(crate::config::SETTINGS_TROUBLE));
        s.clear_trouble();
        assert_eq!(crate::config::load_startup(&p).2, None);
        assert_eq!(std::fs::read_to_string(p.config_dir.join("config.json.bad.seen")).unwrap(), "{", "the older one was replaced");
    }

    #[test]
    fn concurrent_saves_leave_the_disk_equal_to_memory() {
        let d = tempfile::tempdir().unwrap();
        let (h, _) = hub(&d, State::default(), Config::default());
        let h = Arc::new(h);
        let threads: Vec<_> = (0..4)
            .map(|t| {
                let h = h.clone();
                std::thread::spawn(move || {
                    for i in 0..25 {
                        h.mute_for(1, 1000 * (t + 1) + i);
                        h.mark_shown(i);
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let mem = h.shared().state.lock().unwrap().clone();
        let disk = crate::config::load_state(&h.shared().paths);
        assert_eq!((mem.mute_until, mem.last_shown), (disk.mute_until, disk.last_shown));
    }

    #[test]
    fn removal_is_refused_while_the_settings_trouble_is_set_and_allowed_after_it_is_cleared() {
        let d = tempfile::tempdir().unwrap();
        let shared = Shared::new(Paths::under(d.path()), Config::default(), State::default(), Some(crate::config::SETTINGS_TROUBLE.to_string()));
        assert_eq!(shared.removal_gate().unwrap_err(), crate::config::SETTINGS_TROUBLE);
        shared.clear_trouble();
        assert!(shared.removal_gate().is_ok() && shared.trouble().is_none());
    }

    #[test]
    fn test_alert_bypasses_mute() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec) = hub(&d, State { mute_until: i64::MAX, ..State::default() }, Config::default());
        h.test_alert(Kind::DiskFull, 10);
        for _ in 0..200 {
            if !rec.0.lock().unwrap().is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(rec.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn worth_a_look_hides_crashes_when_crash_alerts_off() {
        let d = tempfile::tempdir().unwrap();
        let mut cfg = Config::default();
        let (h, _) = hub(&d, State { installed_at: 1, ..State::default() }, cfg.clone());
        h.check_crashes(2_000_000_000);
        assert_eq!(h.worth_a_look().len(), 4);
        cfg.alerts.crash_enabled = false;
        *h.shared().config.write().unwrap() = cfg;
        assert!(h.worth_a_look().is_empty());
    }

    #[test]
    fn announced_crashes_capped_at_200() {
        let d = tempfile::tempdir().unwrap();
        let old: Vec<String> = (0..250).map(|i| format!("old-{i}")).collect();
        let (h, _) = hub(&d, State { installed_at: 1, announced_crashes: old, ..State::default() }, Config::default());
        h.check_crashes(2_000_000_000);
        let ids = h.shared().state.lock().unwrap().announced_crashes.clone();
        assert_eq!(ids.len(), 200);
        assert_eq!(ids.last().unwrap(), "1796300000000000-1010");
        assert!(!ids.contains(&"old-0".to_string()));
    }

    #[test]
    fn worth_a_look_uses_previous_last_shown() {
        let d = tempfile::tempdir().unwrap();
        // Fixture crash times: 1796000000, 1796086400, 1796172800, 1796300000.
        let (h, _) = hub(&d, State { installed_at: 1, last_shown: 1_796_200_000, ..State::default() }, Config::default());
        h.check_crashes(2_000_000_000);
        h.mark_shown(1_900_000_000); // window opens: last_shown moves on, the list must not empty
        let ids: Vec<String> = h.worth_a_look().into_iter().map(|l| l.id).collect();
        assert_eq!(ids, vec!["crash:1796300000000000-1010"]);
        h.mark_shown(1_900_000_100); // next time it is shown, that crash has been seen
        assert!(h.worth_a_look().is_empty());
    }
}
