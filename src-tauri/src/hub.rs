//! The shared alert state: the rule engine, the latest crash list, the places
//! that add "worth a look" items, and the delivery of notifications and sounds.

use crate::alerts::{is_heat, metrics, ActiveAlert, AlertEvent, Engine, Kept, Kind, Level, Metric, Past};
use crate::config::{save_state, Config, State};
use crate::crashes::{list_crashes_checked, new_crashes, Crash};
use crate::lowbattery::LowBattery;
use crate::messages::{Said, Shown};
use crate::notify::{deliver, Look, Notifier};
use crate::paths::Paths;
use crate::runner::Runner;
use crate::sample::{disks, Sample};
use crate::told::{self, Clock, Moved};
use crate::worker::Flight;
use std::collections::BTreeMap;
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
    /// How hot each part may get (see `heat`).
    pub heat: Arc<crate::heat::Book>,
    /// Taken for the whole of a state save, so saves reach the disk in the order their snapshots were taken.
    save_lock: Mutex<()>,
}

/// When free space was first counted as `df` does (seconds since 1970).
const SPACE_SINCE_FILE: &str = "space-since.json";

impl Shared {
    /// `settings_trouble` as found at start-up (see `config::load_startup`); it is
    /// also written to the state file so it survives a restart.
    pub fn new(paths: Paths, config: Config, mut state: State, settings_trouble: Option<String>) -> Shared {
        let trimmed = crate::apps::lastused::trim(&mut state.app_last_seen);
        let changed = state.settings_trouble != settings_trouble || trimmed;
        state.settings_trouble = settings_trouble.clone();
        let shared = Shared { paths, config: RwLock::new(config), state: Mutex::new(state), settings_trouble: Mutex::new(settings_trouble), heat: Default::default(), save_lock: Mutex::new(()) };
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

    /// Since when free space is counted as `df` does. The first call notes the time; call it before the first reading.
    /// An older version drops the field from the state file, so the very first time also has a small file of its own.
    pub fn space_since(&self, now_s: i64) -> crate::history::Since {
        let (last, fresh) = {
            let mut st = lock(&self.state);
            let fresh = st.space_since == 0;
            if fresh {
                st.space_since = now_s;
            }
            (st.space_since, fresh)
        };
        let own = self.paths.state_dir.join(SPACE_SINCE_FILE);
        let first = std::fs::read(&own).ok().and_then(|b| serde_json::from_slice::<i64>(&b).ok()).filter(|t| (1..=last).contains(t));
        if fresh {
            if first.is_none() {
                let _ = crate::history::ring::save_bytes(&own, last.to_string().as_bytes());
            }
            self.persist_state();
        }
        crate::history::Since { first: first.unwrap_or(last), last }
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

    /// The sensor drivers that were tried on this PC and showed nothing.
    pub fn drivers_tried(&self) -> Vec<String> {
        lock(&self.state).sensor_drivers_tried.clone()
    }

    pub fn note_driver_tried(&self, driver: crate::elevate::BoardDriver, in_vain: bool) {
        let (name, mut list) = (driver.module(), self.drivers_tried());
        if list.iter().any(|d| d == name) == in_vain {
            return;
        }
        list.retain(|d| d != name);
        list.extend(in_vain.then(|| name.to_string()));
        lock(&self.state).sensor_drivers_tried = list;
        self.persist_state();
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
    fn log_read(&self) -> bool {
        lock(&self.state).startup_log_read
    }
    fn set_log_read(&self) {
        lock(&self.state).startup_log_read = true;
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
        Kind::LaptopBattery => format!("The laptop battery is at {v}%"),
    }
}

/// 128 random bits as hex, from the system's random source.
pub(crate) fn random_hex() -> String {
    use std::io::Read;
    let mut b = [0u8; 16];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        // No random source: fall back on the clock and process id (still unique per install).
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        b = (t ^ (u128::from(std::process::id()) << 64)).to_le_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// What the messages that are tried again go by (see `quiet::Backoff`); the others by `name_of`.
const SUMMARY: &str = "summary";
const UPDATE: &str = "after an update";
const CRASHES: &str = "crashes";
const BATTERY_LOW: &str = "battery";

/// A message that comes at most once a day and is still on its way to the desktop is not sent a second time meanwhile (a
/// desktop that hangs answers late or never). After this long it no longer counts as on its way.
const ON_ITS_WAY_S: i64 = 3600;

/// While heat that was told goes on, its memory is saved this often: after a restart that tells how long nobody looked.
const HEAT_KEPT_MS: i64 = 5 * 60_000;

fn name_of(kind: Kind, subject: &str) -> String {
    format!("{kind:?}:{subject}")
}

fn at_level(name: &str, level: Level) -> String {
    format!("{name}:{level:?}")
}

fn update_event(title: &str, body: String) -> AlertEvent {
    AlertEvent { kind: Kind::AfterUpdate, level: Level::Notice, subject: title.to_string(), value: 0.0, title: title.to_string(), body }
}

/// What is said about a drive that waited to be told and is not there any more.
const DRIVE_GONE: &str = "This was found earlier, and Lunaris does not see the drive now. Back up what you need from it if you can reach it.";

pub struct AlertHub {
    shared: Arc<Shared>,
    engine: Arc<Mutex<Engine>>,
    low_battery: Arc<Mutex<LowBattery>>,
    providers: Mutex<Vec<SharedProvider>>,
    crashes: Mutex<Vec<Crash>>,
    /// The programs whose crashes were told lately: one that keeps crashing is not told every minute.
    crashed_lately: Mutex<crate::crashes::Lately>,
    /// Crashes after this moment are "worth a look" (the previous time the window was shown).
    look_since: Mutex<i64>,
    notifier: Arc<dyn Notifier>,
    runner: Arc<dyn Runner>,
    bundled: PathBuf,
    /// A game is fullscreen right now: quiet notices that can wait stay unsent.
    game_open: std::sync::atomic::AtomicBool,
    /// The summary, drive news that waits, and the notice after an update are each told by one thread at a time.
    summing: Arc<std::sync::atomic::AtomicBool>,
    telling: Arc<std::sync::atomic::AtomicBool>,
    noticing: Arc<std::sync::atomic::AtomicBool>,
    /// When a notification that failed is tried again.
    tries: Arc<Mutex<crate::quiet::Backoff>>,
    /// What comes at most once a day and was sent, but has not been answered by the desktop yet: since when.
    on_its_way: Arc<Mutex<BTreeMap<String, i64>>>,
    /// The drives and memory that had room at the latest reading (see `told`), and when that was.
    with_room: Mutex<BTreeMap<String, i64>>,
    /// Of a message about crashes that failed and is in the action log already: its programs and its title.
    crash_logged: Mutex<Option<(String, String)>>,
    /// What the parts and drives of the latest reading are remembered by (see `names`), each with how it looked.
    things: Mutex<BTreeMap<String, (String, Option<String>)>>,
    /// The drives of the latest reading, by their short ids; `None` before the first.
    latest_drives: Mutex<Option<Vec<String>>>,
    /// The latest reading in which a file system's error counter had risen while a game was fullscreen or alerts
    /// were muted: looked at again when that ends.
    held_counts: Mutex<(Vec<crate::health::DriveHealth>, Option<Shown>)>,
    /// A crash, or the first battery warning, waits for a game to end: its line says so.
    crash_waited: std::sync::atomic::AtomicBool,
    battery_waited: std::sync::atomic::AtomicBool,
    /// What is known of the checks of the drives' files (set once at start-up): what of a counter's rise is no news.
    file_checks: Mutex<Option<Arc<crate::scrub::Checks>>>,
    /// Asks the game tracker for a look that is not older than ten seconds (set once at start-up).
    game_refresh: Mutex<Option<GameRefresh>>,
    /// How many alert lines were written to the action log (the weekly card is made again when it changes).
    alerts_logged: std::sync::atomic::AtomicU64,
    /// The local clock's offset from UTC at a moment (tests choose their own).
    local_off: fn(i64) -> i64,
    /// Which start of the PC this is (a salted hash), where the system's own folders are, and how something is done apart
    /// from the thread that reads the sensors (tests choose their own).
    boot: String,
    root: PathBuf,
    apart: fn(Box<dyn FnOnce() + Send>),
}

/// What came of a message.
#[derive(PartialEq, Eq, Clone, Copy)]
enum Went {
    Shown,
    /// It waits for the summary after the quiet hours.
    Held,
    /// The desktop did not take it: it is tried again.
    Failed,
    /// Alerts were muted a moment ago.
    Muted,
}

/// Says at once whether a notification appeared: the sound that follows takes its time.
struct Tell<'a, F: FnOnce(bool)>(&'a dyn Notifier, Mutex<Option<F>>);

impl<F: FnOnce(bool) + Send> Notifier for Tell<'_, F> {
    fn notify(&self, title: &str, body: &str, critical: bool, silent: bool) -> bool {
        let took = self.0.notify(title, body, critical, silent);
        if let Some(done) = lock(&self.1).take() {
            done(took);
        }
        took
    }
}


type GameRefresh = Arc<dyn Fn() + Send + Sync>;

impl AlertHub {
    pub fn new(shared: Arc<Shared>, notifier: Arc<dyn Notifier>, runner: Arc<dyn Runner>, bundled: PathBuf) -> AlertHub {
        let (since, battery) = {
            let mut st = lock(&shared.state);
            crate::quiet::one_message_each(&mut st.drive_untold);
            (st.last_shown, LowBattery::after(st.laptop_battery_told))
        };
        let mut hub = AlertHub { shared, engine: Default::default(), low_battery: Arc::new(Mutex::new(battery)), providers: Mutex::new(Vec::new()), crashes: Mutex::new(Vec::new()), crashed_lately: Default::default(), look_since: Mutex::new(since), notifier, runner, bundled, game_open: Default::default(), summing: Default::default(), telling: Default::default(), noticing: Default::default(), tries: Default::default(), on_its_way: Default::default(), with_room: Default::default(), crash_logged: Default::default(), things: Default::default(), latest_drives: Default::default(), held_counts: Default::default(), file_checks: Mutex::new(None), crash_waited: Default::default(), battery_waited: Default::default(), game_refresh: Mutex::new(None), alerts_logged: Default::default(), local_off: crate::timeutil::local_offset_now_s, boot: String::new(), root: "/".into(), apart: |f| {
            std::thread::spawn(f);
        } };
        let salt = hub.install_salt();
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
        hub.boot = if boot.trim().is_empty() { String::new() } else { crate::health::udisks::short_id(&format!("boot:{}", boot.trim()), "", &salt) };
        let lately = lock(&hub.shared.state).crashes_lately.clone();
        *lock(&hub.crashed_lately) = crate::crashes::Lately::after(lately, salt);
        hub
    }

    /// The game tracker says whether a game is fullscreen. When it ends, a quiet notice that was held back
    /// is sent (once, and still subject to Mute).
    pub fn set_game_open(&self, open: bool) {
        self.set_game_open_at(open, crate::now_s());
    }

    pub fn set_game_open_at(&self, open: bool, now_s: i64) {
        self.game_open.store(open, std::sync::atomic::Ordering::Relaxed);
        if !open {
            self.send_held(now_s);
        }
    }

    /// What was held back is told once, as soon as no game is fullscreen and no mute runs.
    fn send_held(&self, now_s: i64) {
        if self.game_open.load(std::sync::atomic::Ordering::Relaxed) || self.muted_until(now_s).is_some() {
            return;
        }
        self.tell_drive_news(now_s);
        self.tell_notices(now_s);
        let counted = lock(&self.held_counts).0.clone();
        if !counted.is_empty() {
            self.check_counts(&counted, now_s, false);
        }
        self.low_battery_notice(now_s);
        self.sum_up(now_s);
    }

    /// News of a failing drive that has not appeared yet (see `quiet::DriveNews`): all of it goes out here, once no
    /// mute is in the way (and no game, where it waits for one), and is kept until the notification service has taken
    /// it. The state file is written only when something about it changed.
    fn tell_drive_news(&self, now_s: i64) {
        if lock(&self.shared.state).drive_untold.is_empty() {
            return;
        }
        // Right after a start the game is not known yet.
        self.fresh_game();
        if self.muted_until(now_s).is_some() {
            return;
        }
        let playing = self.game_open.load(std::sync::atomic::Ordering::Relaxed);
        let Some(_one) = Flight::take(&self.telling) else { return };
        let salt = self.install_salt();
        let mut waiting = lock(&self.shared.state).drive_untold.clone();
        waiting.sort_by_key(|n| !n.alarm);
        for news in waiting {
            let mut ev = news.event();
            let what = at_level(news.about(), ev.level);
            if !news.id.is_empty() {
                let there = lock(&self.latest_drives).as_ref().map(|all| all.contains(&news.id));
                match there {
                    // Nothing read yet: it waits for that.
                    None => continue,
                    // Better by now: no news any more.
                    Some(true) if self.is_over(&news) => {
                        self.drop_drive_news(&news);
                        continue;
                    }
                    Some(true) => {}
                    // It is still told: nobody can look at the drive now, and it may be gone because of this.
                    Some(false) => ev.body = DRIVE_GONE.into(),
                }
            }
            // A trouble that comes and goes is told at most once a day; until then it waits.
            let troubles = if news.id.is_empty() { Vec::new() } else { news.troubles(&salt) };
            if !troubles.is_empty() {
                let st = lock(&self.shared.state);
                if news.news_of(st.drive_troubles.get(&news.id), &salt).iter().all(|k| st.told_lately.lately(k, ev.level, now_s)) {
                    continue;
                }
            }
            if playing && (news.after_game || news.logged) || !lock(&self.tries).due(&what, now_s, news.logged) {
                continue;
            }
            // A verdict that still stands is not of then.
            let when = if ev.body == DRIVE_GONE { "It was found" } else { "This was" };
            if news.rise.is_some() || ev.body == DRIVE_GONE {
                ev.body.push_str(&crate::quiet::late(when, news.at, now_s, &self.local_off));
            }
            // Drive news always comes through the quiet hours.
            let quiet = if news.logged { self.quiet(now_s) } else { self.post(&ev, now_s, news.why, None, false).unwrap_or(true) };
            let mut cfg = self.shared.config.read().unwrap_or_else(|e| e.into_inner()).clone();
            let sound_due = !quiet && cfg.sounds_enabled && !news.heard;
            cfg.sounds_enabled = sound_due;
            let st = lock(&self.shared.state).clone();
            if deliver(&ev, &cfg, &st, now_s, quiet, &*self.notifier, &*self.runner, &self.shared.paths, &self.bundled) {
                lock(&self.tries).done(&what, now_s, news.logged);
                {
                    let mut st = lock(&self.shared.state);
                    troubles.iter().for_each(|k| st.told_lately.note(k, ev.level, now_s));
                    news.gone_out(&mut st.drive_untold);
                }
                self.shared.persist_state();
                continue;
            }
            lock(&self.tries).failed(&what, now_s, false);
            let changed = {
                let mut st = lock(&self.shared.state);
                st.drive_untold.iter_mut().find(|n| **n == news).is_some_and(|n| {
                    (n.logged, n.heard) = (true, news.heard || sound_due);
                    *n != news
                })
            };
            if changed {
                self.shared.persist_state();
            }
        }
    }

    /// The drive's verdict is better by now, or none of the troubles it is news of is there any more.
    fn is_over(&self, news: &crate::quiet::DriveNews) -> bool {
        let st = lock(&self.shared.state);
        let rank = st.drive_verdicts.get(&news.id).and_then(|v| crate::health::Verdict::from_saved(v).rank());
        let gone = |has: &Vec<String>| crate::health::verdict::fresh(&news.fresh(), has).len() == has.len();
        rank.is_some_and(|r| r < news.rank) || st.drive_troubles.get(&news.id).is_some_and(gone)
    }

    fn drop_drive_news(&self, news: &crate::quiet::DriveNews) {
        lock(&self.shared.state).drive_untold.retain(|n| n != news);
        self.shared.persist_state();
    }

    /// The summary of what waited for the quiet hours, once they are over and no game or mute is in the way. What
    /// waited is kept in the state file until the summary has appeared, so a PC that was off at the end of them, or a
    /// notification service that was not up yet, loses nothing.
    fn sum_up(&self, now_s: i64) {
        let none = lock(&self.shared.state).quiet_held.count == 0;
        if none || self.quiet(now_s) {
            return;
        }
        self.fresh_game();
        if self.game_open.load(std::sync::atomic::Ordering::Relaxed) || self.muted_until(now_s).is_some() {
            return;
        }
        let more = lock(&self.shared.state).quiet_held.more;
        if !lock(&self.tries).due(SUMMARY, now_s, more) {
            return;
        }
        let Some(_one) = Flight::take(&self.summing) else { return };
        // From here on what comes is kept for the next summary, so that its title is named there.
        let held = lock(&self.shared.state).quiet_held.sum();
        let Some((title, body)) = held.summary() else {
            lock(&self.shared.state).quiet_held.not_told();
            return;
        };
        if !self.notifier.notify(&title, &body, false, false) {
            lock(&self.shared.state).quiet_held.not_told();
            lock(&self.tries).failed(SUMMARY, now_s, false);
            return;
        }
        // What it does not name is in the next one, a minute from now.
        lock(&self.tries).done(SUMMARY, now_s, !held.rest.is_empty());
        crate::messages::record(&self.shared.paths, &Said { time: now_s, kind: "QuietSummary", level: Level::Notice, title: &title, body: &body, shown: Shown::Yes }, false);
        {
            let mut st = lock(&self.shared.state);
            for (key, level) in st.quiet_held.told() {
                st.told_lately.note(&key, level, now_s);
            }
        }
        self.shared.persist_state();
    }

    fn quiet(&self, now_s: i64) -> bool {
        let q = self.shared.config.read().unwrap_or_else(|e| e.into_inner()).quiet.clone();
        q.covers(now_s, &self.local_off)
    }

    /// The first warning about the laptop battery (15 per cent) waits for a game and a mute to end; it is looked for
    /// once a minute and as soon as a game ends, and then has the level of that moment.
    fn low_battery_notice(&self, now_s: i64) {
        if !self.battery_enabled() || !lock(&self.low_battery).due(Level::Notice) {
            // Nothing waits any more.
            self.battery_waited.store(false, std::sync::atomic::Ordering::Relaxed);
            lock(&self.tries).over(|what| what == BATTERY_LOW);
            return;
        }
        self.fresh_game();
        if self.game_open.load(std::sync::atomic::Ordering::Relaxed) {
            self.battery_waited.store(true, std::sync::atomic::Ordering::Relaxed);
            return;
        }
        let again = lock(&self.tries).just_failed(BATTERY_LOW, now_s).is_some();
        if self.muted_until(now_s).is_some() || !lock(&self.tries).due(BATTERY_LOW, now_s, false) {
            return;
        }
        let (before, ev) = {
            let mut b = lock(&self.low_battery);
            (b.told(), b.take(Level::Notice))
        };
        if let Some(ev) = ev {
            let waited = self.battery_waited.load(std::sync::atomic::Ordering::Relaxed);
            if matches!(self.send(&ev, now_s, if waited { Shown::Game } else { Shown::Yes }, BATTERY_LOW, again), Went::Shown | Went::Held) {
                self.battery_waited.store(false, std::sync::atomic::Ordering::Relaxed);
            } else {
                // Nobody saw it. The next look says the level of that moment.
                lock(&self.low_battery).not_told(Level::Notice, before);
            }
        }
        self.keep_battery_told();
    }

    /// Writes down when the battery warnings were given, when that changed: a restart must not repeat them.
    fn keep_battery_told(&self) {
        let told = lock(&self.low_battery).told();
        let changed = std::mem::replace(&mut lock(&self.shared.state).laptop_battery_told, told) != told;
        if changed {
            self.shared.persist_state();
        }
    }

    fn battery_enabled(&self) -> bool {
        self.shared.config.read().unwrap_or_else(|e| e.into_inner()).alerts.battery_enabled
    }

    /// How the hub asks the game tracker for a look that is at most ten seconds old.
    pub fn set_game_refresh(&self, f: impl Fn() + Send + Sync + 'static) {
        *lock(&self.game_refresh) = Some(Arc::new(f));
    }

    pub fn set_file_checks(&self, checks: Arc<crate::scrub::Checks>) {
        *lock(&self.file_checks) = Some(checks);
    }

    /// Before a notice or sound goes out: a game that started a moment ago is known by now. Never called
    /// on the sampler thread, and no hub lock is held while the look runs. Without a tracker it does nothing.
    fn fresh_game(&self) {
        let f = lock(&self.game_refresh).clone();
        if let Some(f) = f {
            f();
        }
    }

    /// The quiet "worth a look" after an update. Same path as every alert (so Mute and the quiet hours apply), no
    /// sound. While a game is fullscreen or alerts are muted it is held and sent when that ends, and when
    /// the desktop did not take it, it is tried again, also after a restart; returns false then (true does not mean shown:
    /// in the quiet hours it waits for the summary).
    pub fn after_update_notice(&self, title: &str, body: &str, now_s: i64) -> bool {
        self.fresh_game();
        let why = self.in_the_way(now_s);
        let new = crate::quiet::Notice { title: title.into(), body: body.into(), why: why.unwrap_or_default(), at: now_s, logged: false };
        {
            let waiting = &mut lock(&self.shared.state).notices_untold;
            // One about another update waits beside this one, unless it says the same.
            waiting.retain(|n| (&n.title, &n.body) != (&new.title, &new.body));
            waiting.push(new.clone());
            let extra = waiting.len().saturating_sub(5);
            waiting.drain(..extra);
        }
        self.shared.persist_state();
        why.is_none() && self.tell_notices(now_s).as_ref() == Some(&new)
    }

    /// Why a message that can wait has to wait now.
    fn in_the_way(&self, now_s: i64) -> Option<Shown> {
        if self.muted_until(now_s).is_some() {
            return Some(Shown::Muted);
        }
        self.game_open.load(std::sync::atomic::Ordering::Relaxed).then_some(Shown::Game)
    }

    /// The notices after updates that have not appeared yet, once nothing is in the way: the oldest first, one at each
    /// look. Gives the one that need not wait longer.
    fn tell_notices(&self, now_s: i64) -> Option<crate::quiet::Notice> {
        let mut went = None;
        if lock(&self.shared.state).notices_untold.is_empty() {
            return went;
        }
        // Right after a start the game is not known yet.
        self.fresh_game();
        let _one = Flight::take(&self.noticing)?;
        let waiting = lock(&self.shared.state).notices_untold.clone();
        for n in waiting {
            let what = format!("{UPDATE}:{}", n.at);
            // The card under Problems that it speaks of is gone by then.
            if now_s.saturating_sub(n.at) <= crate::updates::after::CARD_LIFE_S {
                if went.is_some() || self.in_the_way(now_s).is_some() || !lock(&self.tries).due(&what, now_s, n.logged) {
                    continue;
                }
                let late = crate::quiet::late("This was", n.at, now_s, &self.local_off);
                match self.send(&update_event(&n.title, format!("{}{late}", n.body)), now_s, n.why, &what, n.logged) {
                    Went::Shown | Went::Held => went = Some(n.clone()),
                    Went::Muted => continue,
                    Went::Failed => {
                        if !n.logged {
                            lock(&self.shared.state).notices_untold.iter_mut().filter(|x| **x == n).for_each(|x| x.logged = true);
                            self.shared.persist_state();
                        }
                        continue;
                    }
                }
            }
            lock(&self.shared.state).notices_untold.retain(|x| *x != n);
            self.shared.persist_state();
        }
        went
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
        let battery = if self.battery_enabled() { lock(&self.low_battery).active() } else { None };
        let mut v = lock(&self.engine).active();
        v.extend(battery);
        v
    }

    /// One line in the action log. `mark`: an alert, which History marks on its time axis.
    fn write_down(&self, ev: &AlertEvent, now_s: i64, shown: Shown, mark: bool) {
        let kind = format!("{:?}", ev.kind);
        crate::messages::record(&self.shared.paths, &Said { time: now_s, kind: &kind, level: ev.level, title: &ev.title, body: &ev.body, shown }, mark);
        if mark {
            self.alerts_logged.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// An alert that is raised: written down (unless it is `logged` from a try before), and either to be delivered (`Some`:
    /// whether it is quiet hours) or, in the quiet hours, kept for the summary (`None`), with what it is remembered by.
    fn post(&self, ev: &AlertEvent, now_s: i64, was: Shown, key: Option<String>, logged: bool) -> Option<bool> {
        let quiet = self.quiet(now_s);
        let held = quiet && !crate::quiet::comes_through(ev);
        if !logged {
            self.write_down(ev, now_s, if held { Shown::Quiet } else { was }, true);
        }
        if held {
            lock(&self.shared.state).quiet_held.hold(&ev.title, key.map(|k| (k, ev.level)));
            self.shared.persist_state();
        }
        (!held).then_some(quiet)
    }

    /// How many alert lines this run has written to the action log.
    pub fn alerts_logged(&self) -> u64 {
        self.alerts_logged.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Shows a message without a sound and counts it; while muted neither. In the quiet hours it is only kept (see
    /// `post`). `what` is its name for the next try, `again`: it was tried before and is written down.
    fn send(&self, ev: &AlertEvent, now_s: i64, was: Shown, what: &str, again: bool) -> Went {
        self.fresh_game();
        let st = lock(&self.shared.state).clone();
        if st.muted_until(now_s).is_some() {
            return Went::Muted;
        }
        let Some(quiet) = self.post(ev, now_s, was, None, again) else {
            lock(&self.tries).afresh(what);
            return Went::Held;
        };
        let cfg = self.shared.config.read().unwrap_or_else(|e| e.into_inner()).clone();
        let took = deliver(ev, &cfg, &st, now_s, quiet, &*self.notifier, &*self.runner, &self.shared.paths, &self.bundled);
        if took {
            lock(&self.tries).done(what, now_s, again);
            return Went::Shown;
        }
        lock(&self.tries).failed(what, now_s, false);
        Went::Failed
    }

    /// Notes how the clock stands, and when it was set back since the last look (also while Lunaris was closed) lets what
    /// was told stay as long ago as it was. Where that cannot be known it is forgotten: told twice is better than not.
    fn follow_clock(&self, now_s: i64, up_s: i64) {
        let now = Clock { boot: self.boot.clone(), wall_s: now_s, up_s };
        let moved = {
            let mut st = lock(&self.shared.state);
            let before = std::mem::replace(&mut st.told_clock, now.clone());
            let started = !before.boot.is_empty() && !now.boot.is_empty() && before.boot != now.boot;
            if started {
                st.told_lately.memory_was_emptied();
                st.heat_told.values_mut().for_each(Kept::pc_started);
            }
            let moved = before.moved(&now);
            match moved {
                Moved::No if !started => return,
                Moved::No => {}
                Moved::Back(by) => {
                    st.told_lately.shift(by);
                    st.heat_told.values_mut().for_each(|k| k.shift(by.saturating_mul(1000)));
                }
                Moved::Unknown => {
                    st.told_lately = Default::default();
                    st.heat_told.clear();
                }
            }
            moved
        };
        if let Moved::Back(by) = moved {
            lock(&self.engine).shift(by.saturating_mul(1000));
        }
        self.shared.persist_state();
    }

    /// What each part and drive of this reading is remembered by, by its `name_of`: a file system by its own id and a
    /// drive by its maker's number for it, so that one that comes back after a loose cable is the same one, whatever it is
    /// called now, and another stick in the same folder is not. None where nothing says which drive it is.
    fn names(&self, readings: &[Metric], sample: &Sample) -> BTreeMap<String, String> {
        let salt = self.install_salt();
        let mut before = std::mem::take(&mut *lock(&self.things));
        let mut found = BTreeMap::new();
        for x in readings {
            let name = name_of(x.kind, &x.subject);
            let drive = || match x.kind {
                Kind::DiskFull => sample.drives.iter().find(|d| d.mount.to_string_lossy() == x.subject),
                Kind::DriveHot => sample.drives.iter().find(|d| crate::alerts::drive_subject(d) == x.subject),
                _ => None,
            };
            let model = |d: &disks::Drive| d.model.clone().unwrap_or_default();
            let look = drive().map_or_else(String::new, |d| format!("{}:{}:{}", d.device, d.total_bytes, model(d)));
            // Of a file system on one disk also which disk: sticks of one batch can have the same file system id.
            let serial = |d: &disks::Drive| match (&d.disk, d.disks.len()) {
                (Some(disk), 0 | 1) => disks::disk_serial(&self.root, disk),
                _ => String::new(),
            };
            let one = before.remove(&name).filter(|b| b.0 == look).unwrap_or_else(|| {
                let thing = match (x.kind, drive()) {
                    (Kind::DiskFull, Some(d)) => Some(match disks::fs_id(&self.root, &d.device) {
                        Some(id) => format!("{id}:{}:{}", model(d), serial(d)),
                        None => format!("{}:{}:{}:{}:{}", x.subject, d.fs, d.total_bytes, model(d), serial(d)),
                    }),
                    (Kind::DriveHot, Some(d)) => disks::disk_id(&self.root, d.disk.as_ref().unwrap_or(&d.device)),
                    (Kind::DiskFull | Kind::DriveHot, None) => None,
                    _ => Some(x.subject.clone()),
                };
                (look, thing.map(|t| told::key(x.kind, &t, &salt)))
            });
            found.insert(name, one);
        }
        let names = found.iter().filter_map(|(k, v)| Some((k.clone(), v.1.clone()?))).collect();
        *lock(&self.things) = found;
        names
    }

    /// Counts how long the drives and the memory have had room again since they were told as "not good".
    fn count_room(&self, readings: &[Metric], names: &BTreeMap<String, String>, cfg: &crate::config::AlertConfig, now_ms: i64) {
        // Two folders of one file system are one thing.
        let mut full: BTreeMap<&String, (Kind, f64)> = BTreeMap::new();
        for x in readings.iter().filter(|x| !is_heat(x.kind)) {
            if let Some(key) = names.get(&name_of(x.kind, &x.subject)) {
                let most = full.entry(key).or_insert((x.kind, x.value));
                most.1 = most.1.max(x.value);
            }
        }
        let now: Vec<(&String, Option<bool>)> = full.into_iter().map(|(key, (kind, v))| (key, crate::alerts::has_room(kind, v, cfg))).collect();
        let with_room = now.iter().filter(|n| n.1 == Some(true)).map(|n| (n.0.clone(), now_ms)).collect();
        let before = std::mem::replace(&mut *lock(&self.with_room), with_room);
        let changed = {
            let mut st = lock(&self.shared.state);
            now.into_iter().fold(false, |changed, (key, room)| {
                // What lies between two readings counts only when both have it.
                let passed = before.get(key).map(|t| now_ms - t).filter(|p| (0..=crate::alerts::SAMPLING_GAP_MS).contains(p)).unwrap_or(0);
                st.told_lately.reading(key, room, passed, now_ms / 1000) || changed
            })
        };
        if changed {
            self.shared.persist_state();
        }
    }

    /// Saves what the engine has to know of the heat it told after a restart: when that changed, and now and then while the
    /// heat goes on.
    fn keep_heat(&self, now_ms: i64, names: &BTreeMap<String, String>) {
        let heat = lock(&self.engine).kept(now_ms);
        let heat: Vec<(&String, Kept)> = heat.iter().filter_map(|(kind, subject, k)| Some((names.get(&name_of(*kind, subject))?, *k))).collect();
        {
            let mut st = lock(&self.shared.state);
            let news = |(key, k): &(&String, Kept)| st.heat_told.get(*key).is_none_or(|old| !old.says_the_same(k) || k.goes_on() && now_ms.saturating_sub(old.seen) >= HEAT_KEPT_MS);
            if !heat.iter().any(news) {
                return;
            }
            st.heat_told.extend(heat.into_iter().map(|(key, k)| (key.clone(), k)));
            st.heat_told.retain(|_, k| k.matters(now_ms));
        }
        self.shared.persist_state();
    }

    /// Called after every sample.
    pub fn on_sample(&self, sample: &Sample) {
        let cfg = self.shared.config.read().unwrap_or_else(|e| e.into_inner()).alerts.clone();
        let now_s = sample.t_ms / 1000;
        self.follow_clock(now_s, sample.uptime_secs as i64);
        // Asked once: an alert is either kept for after the mute, or shown and counted.
        let muted = self.muted_until(now_s).is_some();
        let mut readings = metrics(sample);
        self.shared.heat.fill(&mut readings, sample);
        let names = self.names(&readings, sample);
        self.count_room(&readings, &names, &cfg, sample.t_ms);
        let playing = self.game_open.load(std::sync::atomic::Ordering::Relaxed);
        let (told, waiting, heat) = {
            let st = lock(&self.shared.state);
            (st.told_lately.clone(), st.quiet_held.clone(), st.heat_told.clone())
        };
        let tries = lock(&self.tries).clone();
        let sent = lock(&self.on_its_way).clone();
        // "Not good" that is on its way says "worth a look" as well.
        let on_its_way = |key: &str, level: Level| [level, Level::Alarm].iter().any(|l| sent.get(&at_level(key, *l)).is_some_and(|t| (0..ON_ITS_WAY_S).contains(&(now_s - t))));
        // Of those that failed before only one goes out at a time, and a mild one not over a game.
        let turn = std::cell::Cell::new(true);
        let failed = |what: &str, level: Level| tries.failed_before(what, now_s) && (level == Level::Notice && playing || !tries.due(what, now_s, false) || !turn.replace(false));
        // What waits for a summary is told there. But it does not wait for a game to end, or for a notification service,
        // when it happens again after the quiet hours.
        let summary_soon = waiting.next.is_some() || self.quiet(now_s) || !playing && tries.due(SUMMARY, now_s, waiting.more);
        let held = |x: &Metric, level: Level| {
            let name = name_of(x.kind, &x.subject);
            let day = names.get(&name).filter(|_| !is_heat(x.kind));
            day.is_some_and(|k| told.lately(k, level, now_s) || summary_soon && waiting.has(k, level) || on_its_way(k, level)) || failed(&at_level(&name, level), level)
        };
        let kept = |x: &Metric| heat.get(names.get(&name_of(x.kind, &x.subject))?).copied();
        let events = lock(&self.engine).step_after(sample.t_ms, &readings, &cfg, muted, &Past { held: &held, kept: &kept });
        let empty = {
            let mut b = lock(&self.low_battery);
            b.step(sample.t_ms, &sample.batteries);
            // Nearly empty is told at once, over a game too; the earlier warning waits its turn (`low_battery_notice`).
            let before = b.told();
            let due = cfg.battery_enabled && !muted && b.due(Level::Alarm) && !failed(&at_level(&name_of(Kind::LaptopBattery, ""), Level::Alarm), Level::Alarm);
            due.then(|| b.take(Level::Alarm)).flatten().map(|ev| (ev, before))
        };
        self.keep_battery_told();
        self.end_tries();
        for ev in events {
            let name = name_of(ev.kind, &ev.subject);
            let day = names.get(&name).filter(|_| !is_heat(ev.kind)).cloned();
            self.raise(ev, name, day, now_s, None);
        }
        if let Some((ev, before)) = empty {
            self.raise(ev, name_of(Kind::LaptopBattery, ""), None, now_s, Some(before));
        }
        self.keep_heat(sample.t_ms, &names);
    }

    /// What is not so any more, or not there, need not wait for its next try when it comes back.
    fn end_tries(&self) {
        let mut now = lock(&self.engine).active();
        now.extend(lock(&self.low_battery).active().map(|a| ActiveAlert { subject: String::new(), ..a }));
        let still: Vec<String> = now.iter().flat_map(|a| [Level::Notice, Level::Alarm].into_iter().filter(|l| *l <= a.level).map(|l| at_level(&name_of(a.kind, &a.subject), l))).collect();
        const WATCHED: [Kind; 6] = [Kind::DiskFull, Kind::CpuHot, Kind::GpuHot, Kind::DriveHot, Kind::MemoryFull, Kind::LaptopBattery];
        lock(&self.tries).over(|what| !still.iter().any(|s| s == what) && WATCHED.iter().any(|k| what.starts_with(&name_of(*k, ""))));
    }

    /// An alert that is still so when it is told. It counts as told only when it has appeared; until then the next readings
    /// raise it again, after a while and with the numbers of that moment, as long as it is so. `day`: what it is
    /// remembered by, when it comes at most once a day; `battery`: when the battery's warnings were told before this one.
    fn raise(&self, ev: AlertEvent, name: String, day: Option<String>, now_s: i64, battery: Option<[i64; 2]>) {
        let what = at_level(&name, ev.level);
        let failed = lock(&self.tries).just_failed(&what, now_s);
        let Some(quiet) = self.post(&ev, now_s, Shown::Yes, day.clone(), failed.is_some()) else {
            lock(&self.engine).settled(ev.kind, &ev.subject, ev.level, true);
            lock(&self.tries).afresh(&what);
            return;
        };
        let heard = failed == Some(true);
        let (kind, subject, level) = (ev.kind, ev.subject.clone(), ev.level);
        let (engine, low, tries, shared, sent) = (self.engine.clone(), self.low_battery.clone(), self.tries.clone(), self.shared.clone(), self.on_its_way.clone());
        if let Some(k) = &day {
            lock(&sent).insert(at_level(k, level), now_s);
        }
        // Playing a sound takes a moment; keep the sampling thread free.
        self.deliver_detached(ev, quiet, now_s, heard, move |took| {
            let sent_no_more = || {
                if let Some(k) = &day {
                    lock(&sent).remove(&at_level(k, level));
                }
            };
            if took {
                lock(&tries).done(&what, now_s, false);
                lock(&engine).settled(kind, &subject, level, true);
                if let Some(k) = &day {
                    {
                        let mut st = lock(&shared.state);
                        st.told_lately.note(k, level, now_s);
                        st.quiet_held.leave_out(k, level);
                    }
                    shared.persist_state();
                }
                sent_no_more();
                return;
            }
            // First when it is due again, then that it is.
            lock(&tries).failed(&what, now_s, heard || !quiet);
            lock(&engine).settled(kind, &subject, level, false);
            if let Some(before) = battery {
                lock(&low).not_told(level, before);
            }
            sent_no_more();
        });
    }

    /// Shows an alert on a thread of its own, whatever the mute says: whoever calls this has looked at it. `heard`: its
    /// sound was played at a try before; `done` learns whether it has appeared.
    fn deliver_detached(&self, ev: AlertEvent, quiet: bool, now_s: i64, heard: bool, done: impl FnOnce(bool) + Send + 'static) {
        let mut cfg = self.shared.config.read().unwrap_or_else(|e| e.into_inner()).clone();
        cfg.sounds_enabled &= !heard;
        let mut st = lock(&self.shared.state).clone();
        st.mute_until = 0;
        let (n, r, p, b) = (self.notifier.clone(), self.runner.clone(), self.shared.paths.clone(), self.bundled.clone());
        let refresh = lock(&self.game_refresh).clone();
        (self.apart)(Box::new(move || {
            if let Some(f) = refresh {
                f();
            }
            deliver(&ev, &cfg, &st, now_s, quiet, &Tell(&*n, Mutex::new(Some(done))), &*r, &p, &b);
        }));
    }

    /// The first look after an update from a version that may have forgotten crashes it had told. Once: what is remembered
    /// from then on says all.
    fn take_over_crashes(&self, now_s: i64) {
        let old = lock(&self.shared.state).clone();
        if old.crashes_taken_over {
            return;
        }
        if crate::crashes::may_have_forgotten(&old) {
            let last_told = crate::history::marks_since(&self.shared.paths, 0).iter().filter(|m| m.text.starts_with("A program crashed")).map(|m| m.t_s).filter(|t| *t <= now_s).max();
            lock(&self.shared.state).crashes_told_to = crate::crashes::told_before(&old, last_told, now_s);
        }
        lock(&self.shared.state).crashes_taken_over = true;
        self.shared.persist_state();
    }

    /// Look for new crashes (called once a minute) and announce them quietly; also tells what waited for a mute to end.
    /// What is found together is one message. A crash of a program that was told lately, or during a full-screen game,
    /// stays new until its time comes.
    pub fn check_crashes(&self, now_s: i64) {
        self.send_held(now_s);
        self.take_over_crashes(now_s);
        // A list that could not be read says nothing: nothing is told and nothing forgotten.
        let Some(all) = list_crashes_checked(&*self.runner) else { return };
        let enabled = self.shared.config.read().unwrap_or_else(|e| e.into_inner()).alerts.crash_enabled;
        let muted = self.muted_until(now_s).is_some();
        let all = crate::crashes::as_seen(all, &lock(&self.crashes), &lock(&self.shared.state), now_s);
        let fresh = new_crashes(&all, &lock(&self.shared.state));
        if !fresh.is_empty() {
            self.fresh_game();
        }
        // One that was not there at the last look is new: it does not wait for the next try of the others.
        let new = {
            let known = lock(&self.crashes);
            fresh.iter().any(|c| !known.iter().any(|k| k.id == c.id))
        };
        if new {
            lock(&self.tries).over(|what| what == CRASHES);
        }
        let playing = self.game_open.load(std::sync::atomic::Ordering::Relaxed);
        let not_yet = !lock(&self.tries).due(CRASHES, now_s, false);
        let lately = lock(&self.crashed_lately).clone();
        let mut due = if !enabled || muted || playing || not_yet { Vec::new() } else { lock(&self.crashed_lately).due(&fresh, now_s) };
        if enabled && !fresh.is_empty() {
            if muted {
                // Not announced, as before, but it is in the list of messages.
                let (title, body) = crate::crashes::message(&crate::crashes::Lately::default().due(&fresh, now_s));
                self.write_down(&AlertEvent { kind: Kind::Crash, level: Level::Notice, subject: String::new(), value: 0.0, title, body }, now_s, Shown::Muted, false);
            } else if playing {
                self.crash_waited.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        *lock(&self.crashes) = all;
        // What nobody saw was not told: these crashes stay new, and the next try tells them with those that come till then.
        if !due.is_empty() && !self.tell_crashes(&due, &fresh, now_s) {
            due.clear();
            *lock(&self.crashed_lately) = lately;
        }
        // Switched off or muted, they are remembered without a word.
        let (done, waiting): (Vec<Crash>, Vec<Crash>) = fresh.into_iter().partition(|c| !enabled || muted || due.iter().any(|t| t.program == c.program()));
        let told = lock(&self.crashed_lately).saved();
        let changed = {
            let mut st = lock(&self.shared.state);
            if !due.is_empty() {
                st.crashes_lately = told;
            }
            crate::crashes::remember(&mut st, &done, &waiting, now_s)
        };
        if changed {
            self.shared.persist_state();
        }
        if due.is_empty() && waiting.is_empty() {
            self.crash_waited.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// The one message about these crashes. Whether it has appeared (or waits for the summary).
    fn tell_crashes(&self, due: &[crate::crashes::Told], fresh: &[Crash], now_s: i64) -> bool {
        let (title, mut body) = crate::crashes::message(due);
        let newest = fresh.iter().filter(|c| due.iter().any(|t| t.program == c.program())).map(|c| c.time_s).max().unwrap_or(0);
        let one = due.iter().map(|t| t.times).sum::<usize>() == 1;
        body.push_str(&crate::quiet::late(if one { "This was" } else { "The last one was" }, newest, now_s, &self.local_off));
        let subject = due.iter().map(|t| t.program.as_str()).collect::<Vec<_>>().join(", ");
        let waited = self.crash_waited.load(std::sync::atomic::Ordering::Relaxed);
        let logged = lock(&self.crash_logged).clone().filter(|l| l.0 == subject).map(|l| l.1);
        let ev = AlertEvent { kind: Kind::Crash, level: Level::Notice, subject, value: 0.0, title, body };
        let went = self.send(&ev, now_s, if waited { Shown::Game } else { Shown::Yes }, CRASHES, logged.is_some());
        if went == Went::Failed && logged.is_none() {
            *lock(&self.crash_logged) = Some((ev.subject.clone(), ev.title.clone()));
        }
        let told = matches!(went, Went::Shown | Went::Held);
        if told {
            // More of them came between the first try and this one: the list has what was said in the end.
            if logged.is_some_and(|title| title != ev.title) {
                self.write_down(&ev, now_s, if went == Went::Held { Shown::Quiet } else { Shown::Yes }, true);
            }
            *lock(&self.crash_logged) = None;
            self.crash_waited.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        told
    }

    /// A fresh drive reading: announce each drive whose verdict got worse since the saved one (once). The new verdict
    /// is saved together with the news, so neither a restart nor a mute loses or repeats it.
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
        let seen: Vec<String> = drives.iter().filter(|d| !d.plain).map(|d| d.id.clone()).collect();
        // A reading without a single drive that answered says nothing of any.
        if !seen.is_empty() {
            *lock(&self.latest_drives) = Some(seen);
        }
        let why = if self.muted_until(now_s).is_some() {
            Shown::Muted
        } else if hold_in_game && self.game_open.load(std::sync::atomic::Ordering::Relaxed) {
            Shown::Game
        } else {
            Shown::Yes
        };
        let mut new: Vec<String> = Vec::new();
        let changed = {
            let mut st = lock(&self.shared.state);
            let mut changed = false;
            for d in drives {
                let State { drive_verdicts, drive_troubles, .. } = &mut *st;
                let (events, moved) = crate::health::worsening(drive_verdicts, drive_troubles, std::slice::from_ref(d), false);
                changed |= moved;
                for w in events {
                    let news = crate::quiet::DriveNews { id: d.id.clone(), fresh: w.fresh, after_game: hold_in_game, at: now_s, ..crate::quiet::DriveNews::of(&w.event, why) };
                    new.push(at_level(news.about(), w.event.level));
                    news.join(&mut st.drive_untold);
                }
            }
            changed
        };
        new.iter().for_each(|what| lock(&self.tries).afresh(what));
        if changed {
            self.shared.persist_state();
        }
        self.tell_drive_news(now_s);
        // The log after the counters: what a check added to them is in it by then.
        let checks = lock(&self.file_checks).clone();
        if let Some(c) = &checks {
            c.refresh(now_s, true);
        }
        self.check_counts(drives, now_s, true);
    }

    /// Tells of file systems whose error counters rose. Never over a game or in a mute, whichever look found it: the
    /// reading is kept and looked at again when that ends. The state file has a rise as told only once its notice went out, so
    /// closing Lunaris before that loses nothing. `new`: this reading was not looked at before.
    fn check_counts(&self, drives: &[crate::health::DriveHealth], now_s: i64, new: bool) {
        self.fresh_game();
        let playing = self.game_open.load(std::sync::atomic::Ordering::Relaxed);
        let look = |news: &std::collections::BTreeMap<_, _>| {
            let mut st = lock(&self.shared.state);
            let muted = now_s < st.mute_until;
            let (rose, changed, came) = crate::health::fscount::rises(&mut st.fs_counts, drives, muted || playing, news);
            ((rose, changed, muted), came)
        };
        let checks = lock(&self.file_checks).clone();
        let (rose, changed, muted) = match checks {
            Some(c) => c.look(new.then(|| crate::health::fscount::counts_of(drives.iter().flat_map(|d| &d.files))).as_ref(), look),
            None => look(&Default::default()).0,
        };
        // Only the latest reading may wait: an older one looked at after it would read as a counter that was reset.
        let wait = (playing || muted) && !rose.is_empty();
        let was = {
            let mut held = lock(&self.held_counts);
            let before = held.1;
            *held = if wait { (drives.to_vec(), before.or(Some(if muted { Shown::Muted } else { Shown::Game }))) } else { Default::default() };
            before
        };
        if !wait && !rose.is_empty() {
            for rise in rose {
                let news = crate::quiet::DriveNews::counted(rise, was.unwrap_or(Shown::Yes), now_s);
                // More was counted: that is news, also when what waited before could not be shown.
                lock(&self.tries).afresh(&at_level(news.about(), Level::Notice));
                news.join(&mut lock(&self.shared.state).drive_untold);
            }
            self.shared.persist_state();
            self.tell_drive_news(now_s);
        } else if changed {
            self.shared.persist_state();
        }
    }

    /// What is remembered of the file systems' own error counters.
    pub fn fs_counts(&self) -> std::collections::BTreeMap<String, crate::health::fscount::Remembered> {
        lock(&self.shared.state).fs_counts.clone()
    }

    /// "I checked this drive": remembers the totals the owner saw, if `now` still says the same.
    pub fn drive_checked(&self, shown: &[(String, u64)], now: &[crate::health::fscount::FsCount]) -> crate::health::fscount::Checked {
        let done = crate::health::fscount::confirm(&mut lock(&self.shared.state).fs_counts, shown, now);
        if done == crate::health::fscount::Checked::Remembered {
            // A reading that waits is older than this one. Another drive's rise is met again at the next look.
            *lock(&self.held_counts) = Default::default();
            self.shared.persist_state();
            // What a check met until now is in the number the owner saw. What is new among it is still told.
            if let Some(c) = lock(&self.file_checks).clone() {
                c.refresh(crate::now_s(), true);
                c.used_up(&crate::health::fscount::counts_of(now.iter().filter(|f| f.parts.iter().any(|(k, _)| shown.iter().any(|(s, _)| s == k)))));
            }
        }
        done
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
                page: "problems".into(),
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
        lock(&self.shared.state).muted_until(now_s)
    }

    pub fn mute_for(&self, minutes: u32, now_s: i64) {
        lock(&self.shared.state).mute_until = if minutes == 0 { 0 } else { now_s + minutes as i64 * 60 };
        self.shared.persist_state();
    }

    /// A sample Alarm of the given kind, so the owner can hear its sound.
    pub fn test_alert(&self, kind: Kind, now_s: i64) {
        let ev = crate::commands::sample_alarm(kind);
        // The owner asked to hear it, so the quiet hours do not apply.
        self.deliver_detached(ev, false, now_s, false, |_| {});
    }
}

#[cfg(test)]
#[path = "hub_told_tests.rs"]
mod told_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actionlog::{ActionEntry, ALERT_ACTION};

    #[test]
    fn a_sensor_driver_tried_in_vain_is_remembered_over_a_restart_and_forgotten_when_it_helps() {
        use crate::elevate::BoardDriver::{Nct6683, Nct6775};
        let d = tempfile::tempdir().unwrap();
        let paths = crate::paths::Paths::under(d.path());
        let start = || Shared::new(paths.clone(), crate::config::Config::default(), crate::config::load_state(&paths), None);
        let s = start();
        s.note_driver_tried(Nct6683, true);
        s.note_driver_tried(Nct6683, true);
        s.note_driver_tried(Nct6775, true);
        assert_eq!(start().drivers_tried(), ["nct6683", "nct6775"]);
        s.note_driver_tried(Nct6683, false);
        assert_eq!(start().drivers_tried(), ["nct6775"]);
    }
    use crate::runner::FakeRunner;

    #[derive(Default)]
    struct Rec(Mutex<Vec<String>>);
    impl Notifier for Rec {
        fn notify(&self, t: &str, _: &str, _: bool, _: bool) -> bool {
            self.0.lock().unwrap().push(t.into());
            true
        }
    }

    const FIXTURE: &[u8] = include_bytes!("../tests/fixtures/coredumpctl-list.json");

    fn hub(d: &tempfile::TempDir, state: State, cfg: Config) -> (AlertHub, Arc<Rec>) {
        let shared = Arc::new(Shared::new(Paths::under(d.path()), cfg, state, None));
        let rec = Arc::new(Rec::default());
        let runner = Arc::new(FakeRunner::new().reply(&["coredumpctl"], 0, FIXTURE, b""));
        let mut h = AlertHub::new(shared, rec.clone(), runner, PathBuf::from("/b"));
        // Not this PC's own drives.
        h.root = d.path().into();
        (h, rec)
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
        assert_eq!(h.alerts_logged(), 2, "what was not shown is not counted");
        assert_eq!(crate::notify::sound_for(Kind::AfterUpdate), None);
    }

    /// Readings of a laptop battery every five seconds for `secs`, starting at `from_s`.
    fn on_battery(h: &AlertHub, from_s: i64, secs: i64, level: u8) {
        use crate::sample::{battery, ownbattery::Own};
        for s in (0..secs).step_by(5) {
            let mut r = reading(from_s + s, 40.0, 10);
            r.batteries = vec![battery::Battery { kind: battery::Kind::Computer, percent: Some(level), status: "Discharging".into(), own: Some(Own { level_all: Some(level), ..Default::default() }), ..Default::default() }];
            h.on_sample(&r);
        }
    }

    /// The battery's notices among those shown (the made-up crash list has some of its own).
    fn battery_told(rec: &Rec, n: usize) -> Vec<String> {
        for _ in 0..200 {
            if rec.0.lock().unwrap().iter().filter(|t| t.contains("battery")).count() >= n {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        shown(rec, 0).into_iter().filter(|t| t.contains("battery")).collect()
    }

    const LOW: &str = "The laptop battery is at 15%";
    const EMPTY: &str = "The laptop battery is almost empty: 5%";

    #[test]
    fn a_low_laptop_battery_is_told_within_a_minute_and_a_nearly_empty_one_at_once() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec) = hub(&d, State::default(), Config::default());
        on_battery(&h, 1_796_400_000, 60, 15);
        h.check_crashes(1_796_400_060);
        h.check_crashes(1_796_400_120);
        assert_eq!(battery_told(&rec, 1), [LOW]);
        assert_eq!(h.worth_a_look()[0].text, LOW);
        assert!(h.active().iter().all(|a| a.level == Level::Notice));
        on_battery(&h, 1_796_400_060, 300, 5);
        assert_eq!(battery_told(&rec, 2), [LOW, EMPTY], "without waiting for the minute");
        assert_eq!(h.active()[0].level, Level::Alarm);
        assert_eq!(crate::history::marks_since(&h.shared().paths, 0).iter().filter(|m| m.text.contains("battery")).count(), 2);
    }

    #[test]
    fn over_a_game_only_the_nearly_empty_battery_is_told_and_the_other_warning_follows_it() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec) = hub(&d, State::default(), Config::default());
        h.set_game_open_at(true, 1000);
        on_battery(&h, 1000, 120, 15);
        h.check_crashes(1120);
        assert!(battery_told(&rec, 0).is_empty(), "it can wait");
        h.set_game_open_at(false, 1121);
        assert_eq!(battery_told(&rec, 1), [LOW], "told when the game ends");
        h.set_game_open_at(true, 1130);
        on_battery(&h, 1130, 30, 5);
        assert_eq!(battery_told(&rec, 2), [LOW, EMPTY], "the computer would switch off in the middle of the game");
    }

    #[test]
    fn a_game_that_began_a_moment_ago_is_asked_for_before_the_first_battery_warning() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec) = hub(&d, State::default(), Config::default());
        let h = Arc::new(h);
        let h2 = Arc::downgrade(&h);
        h.set_game_refresh(move || h2.upgrade().unwrap().set_game_open_at(true, 1000));
        on_battery(&h, 1000, 30, 15);
        h.check_crashes(1030);
        assert!(battery_told(&rec, 0).is_empty());
        h.set_game_refresh(|| {});
        h.set_game_open_at(false, 1040);
        assert_eq!(battery_told(&rec, 1), [LOW], "and it is not lost");
    }

    #[test]
    fn a_battery_warning_is_not_repeated_by_a_restart() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec) = hub(&d, State::default(), Config::default());
        on_battery(&h, 1_796_400_000, 60, 15);
        h.check_crashes(1_796_400_060);
        assert_eq!(battery_told(&rec, 1), [LOW]);
        let (h, rec) = hub(&d, crate::config::load_state(&h.shared().paths), Config::default());
        on_battery(&h, 1_796_400_120, 60, 14);
        h.check_crashes(1_796_400_180);
        assert!(battery_told(&rec, 0).is_empty());
        on_battery(&h, 1_796_400_180, 30, 5);
        assert_eq!(battery_told(&rec, 1), [EMPTY], "the second warning still comes");
    }

    #[test]
    fn a_muted_battery_warning_is_told_when_the_mute_ends_and_the_switch_turns_both_off() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec) = hub(&d, State { mute_until: 2000, ..State::default() }, Config::default());
        on_battery(&h, 1000, 60, 5);
        h.check_crashes(1060);
        assert!(battery_told(&rec, 0).is_empty());
        on_battery(&h, 1990, 30, 5);
        assert_eq!(battery_told(&rec, 1), [EMPTY]);
        let d = tempfile::tempdir().unwrap();
        let mut cfg = Config::default();
        cfg.alerts.battery_enabled = false;
        let (h, rec) = hub(&d, State::default(), cfg);
        for level in [15, 5] {
            on_battery(&h, 1000 + 100 * i64::from(level), 60, level);
            h.check_crashes(3000);
        }
        assert!(battery_told(&rec, 0).is_empty() && h.active().is_empty());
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
        // the same crash is not told again, so it adds no line
        h.check_crashes(1_796_400_060);
        assert_eq!(crate::history::marks_since(&h.shared().paths, 0).len(), 1);
        assert_eq!(h.alerts_logged(), 1);
        // a test alert is not a real one and leaves no mark
        h.test_alert(Kind::DiskFull, 5);
        assert_eq!(crate::history::marks_since(&h.shared().paths, 0).len(), 1);
    }

    /// Waits for `n` notices (they go out on their own threads) and gives them.
    fn shown(rec: &Rec, n: usize) -> Vec<String> {
        for _ in 0..200 {
            if rec.0.lock().unwrap().len() >= n {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
        rec.0.lock().unwrap().clone()
    }

    fn reading(s: i64, temp: f32, full_pct: u64) -> Sample {
        use crate::sample::{CpuView, MemView, Rates, Rates2};
        let drive = crate::sample::disks::Drive { mount: "/".into(), device: "sda1".into(), fs: "ext4".into(), total_bytes: 100, used_bytes: full_pct, avail_bytes: 100 - full_pct, model: None, temp_c: None, disk: None, disks: vec![] };
        Sample {
            t_ms: s * 1000,
            cpu: CpuView { load_pct: 0.0, per_thread: vec![], temp_c: Some(temp), freq_mhz: None, watts: None, model: String::new() },
            gpus: vec![],
            mem: MemView { total_kb: 0, used_kb: 0, swap_total_kb: 0, swap_used_kb: 0, stick_temps_c: vec![], pressure: None, pressure_level: crate::sample::pressure::Level::None, swap_kind: crate::sample::swap::SwapKind::None },
            drives: vec![drive],
            unmounted: vec![],
            io: Rates { read_bps: 0, write_bps: 0 },
            net: Rates2 { rx_bps: 0, tx_bps: 0 },
            batteries: vec![],
            locked: vec![],
            fans: vec![],
            volts: vec![],
            uptime_secs: 0,
        }
    }

    /// The same reading of another drive.
    fn another(mut s: Sample, i: i64) -> Sample {
        (s.drives[0].mount, s.drives[0].device) = (format!("/mnt/{i}").into(), format!("sdx{i}"));
        s
    }

    #[test]
    fn every_alert_that_is_shown_counts_once() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec) = hub(&d, State { installed_at: 1, ..State::default() }, Config::default());
        // Eight drives, one after the other.
        for i in 0..8 {
            h.on_sample(&another(reading(1_796_400_000 + i * 5, 40.0, 91), i));
        }
        assert_eq!(shown(&rec, 8).len(), 8);
        assert_eq!((crate::history::marks_since(&h.shared().paths, 0).len(), h.alerts_logged()), (8, 8));
    }

    #[test]
    fn an_alert_raised_in_a_mute_is_not_counted_and_is_told_when_the_mute_ends() {
        let start = 1_796_400_000;
        let d = tempfile::tempdir().unwrap();
        let (h, rec) = hub(&d, State { installed_at: 1, ..State::default() }, Config::default());
        h.mute_for(30, start);
        for s in (0..30 * 60).step_by(5) {
            h.on_sample(&reading(start + s, 88.0, 92));
        }
        assert!(shown(&rec, 0).is_empty());
        assert_eq!((crate::history::marks_since(&h.shared().paths, 0).len(), h.alerts_logged()), (0, 0), "nothing was shown, so nothing is counted");
        assert_eq!(h.active().len(), 2, "the Overview shows it all the same");
        for s in (30 * 60..60 * 60).step_by(5) {
            h.on_sample(&reading(start + s, 88.0, 92));
        }
        let mut got = shown(&rec, 2);
        got.sort();
        assert_eq!(got, ["Main drive is 92% full", "Processor is running hot \u{2014} 88 \u{b0}C"]);
        let marks = crate::history::marks_since(&h.shared().paths, 0);
        assert_eq!(marks.iter().map(|m| m.t_s).collect::<Vec<_>>(), [start + 1800, start + 1800]);
    }

    #[test]
    fn what_waited_for_a_game_waits_for_the_mute_as_well() {
        use crate::health::Verdict::*;
        let d = tempfile::tempdir().unwrap();
        let (h, rec, _) = health_hub(&d, State::default());
        h.check_drive_health(&[drive("a", Healthy)], 1000);
        h.set_game_open_at(true, 1010);
        h.check_drive_health_after_selftest(&[drive("a", Replace)], 1020);
        h.after_update_notice("after the update", "body", 1030);
        h.mute_for(30, 1040);
        h.set_game_open_at(false, 1050);
        h.check_crashes(1100);
        assert!(rec.0.lock().unwrap().is_empty() && h.alerts_logged() == 0);
        // The verdict was saved when it was found, so nothing else would tell it later.
        h.check_crashes(1040 + 30 * 60);
        assert_eq!(rec.0.lock().unwrap().len(), 2);
        assert_eq!(h.alerts_logged(), 2);
        h.check_crashes(1040 + 31 * 60);
        assert_eq!(rec.0.lock().unwrap().len(), 2, "only once");
    }

    #[test]
    fn a_warm_evening_counts_exactly_the_alerts_that_were_sent() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec) = hub(&d, State { installed_at: 1, ..State::default() }, Config::default());
        // Three hours up and down around 85 degrees; two minutes after the first alert it is briefly 96.
        for s in (0..3 * 3600).step_by(5) {
            h.on_sample(&reading(1_796_400_000 + s, if (150..200).contains(&s) { 96.0 } else if s / 60 % 4 < 2 { 88.0 } else { 81.0 }, 10));
        }
        let marks = crate::history::marks_since(&h.shared().paths, 0).len();
        assert_eq!((marks, h.alerts_logged()), (2, 2), "worth a look, then not good");
        assert_eq!(shown(&rec, marks).len(), marks);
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
        let (h, rec) = hub(&d2, State { installed_at: 1, mute_until: 2_000_000_000 + 3000, ..State::default() }, Config::default());
        h.check_crashes(2_000_000_000);
        assert!(rec.0.lock().unwrap().is_empty());
        assert_eq!(h.alerts_logged(), 0, "not shown, not counted");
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
    fn the_time_free_space_began_to_count_as_df_does_is_noted_once() {
        let d = tempfile::tempdir().unwrap();
        let (h, _, _) = health_hub(&d, State::default());
        let since = |first, last| crate::history::Since { first, last };
        assert_eq!((h.shared().space_since(500), h.shared().space_since(900)), (since(500, 500), since(500, 500)));
        let mut st = crate::config::load_state(&h.shared().paths);
        assert_eq!(st.space_since, 500);
        let (h, _, _) = health_hub(&d, st.clone());
        assert_eq!(h.shared().space_since(1000), since(500, 500), "a restart changes nothing");
        // The old version ran in between: it does not know the field and drops it from the state file.
        st.space_since = 0;
        let (h, _, _) = health_hub(&d, st);
        assert_eq!((h.shared().space_since(2000), h.shared().space_since(3000)), (since(500, 2000), since(500, 2000)));
    }

    /// A healthy drive whose file system has counted `total` errors.
    fn with(st: &std::collections::BTreeMap<String, crate::health::fscount::Remembered>, total: u64) -> Vec<crate::health::DriveHealth> {
        use crate::health::{fscount, DriveHealth, Verdict};
        let mut v = vec![DriveHealth { reason: "no warnings, no errors".into(), files: vec![fscount::FsCount { parts: vec![("0123456789".into(), total)], checks: total, members: 1, ..Default::default() }], ..drive("a", Verdict::Healthy) }];
        fscount::settle(&mut v, st);
        v
    }

    #[test]
    fn a_counter_rise_waits_for_the_end_of_a_game_whichever_look_found_it_and_quitting_loses_nothing() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec, fr) = health_hub(&d, State::default());
        let told = || crate::config::load_state(&h.shared().paths).fs_counts["0123456789"].seen;
        h.check_drive_health(&with(&h.fs_counts(), 158), 1000);
        // The hourly look.
        h.set_game_open_at(true, 1010);
        h.check_drive_health(&with(&h.fs_counts(), 168), 1020);
        assert!(rec.0.lock().unwrap().is_empty() && fr.calls().is_empty(), "no notice and no sound over a game");
        assert_eq!(told(), 158, "not saved as told");
        // Lunaris is closed during the game: the next run tells it.
        let (h2, rec2, _) = health_hub(&d, crate::config::load_state(&h.shared().paths));
        h2.check_drive_health(&with(&h2.fs_counts(), 168), 1100);
        assert_eq!(*rec2.0.lock().unwrap(), vec!["Samsung SSD 970 PRO: its file system counted 10 more errors"]);
        // It stays open: told when the game ends, once, with all that came during it.
        h.check_drive_health(&with(&h.fs_counts(), 170), 1200);
        h.set_game_open_at(false, 1300);
        h.set_game_open_at(false, 1310);
        h.check_drive_health(&with(&h.fs_counts(), 170), 1400);
        assert_eq!(*rec.0.lock().unwrap(), vec!["Samsung SSD 970 PRO: its file system counted 12 more errors"]);
        assert_eq!(told(), 170);
        // Muted when the game ends: still not told, and kept for after the mute.
        h.set_game_open_at(true, 1500);
        h.check_drive_health(&with(&h.fs_counts(), 171), 1510);
        h.mute_for(60, 1520);
        h.set_game_open_at(false, 1530);
        assert_eq!((rec.0.lock().unwrap().len(), told()), (1, 170));
        h.check_crashes(1530 + 3600);
        h.check_crashes(1530 + 3660);
        assert_eq!(rec.0.lock().unwrap()[1..], ["Samsung SSD 970 PRO: its file system counted 1 more error"], "told once when the mute is over");
        assert_eq!(told(), 171);
    }

    #[test]
    fn a_monthly_check_that_meets_the_one_damaged_file_again_is_no_alert_and_a_second_damaged_file_is() {
        use crate::scrub::{run::tests::one_file, tests::{later, Pc}};
        const T: i64 = 1_798_118_503;
        let d = tempfile::tempdir().unwrap();
        let (h, rec, _) = health_hub(&d, State::default());
        // The state on the day this was built: one damaged file, five places, and the counter at 168.
        let pc = Pc::new();
        pc.says(one_file(153));
        let checks = Arc::new(pc.checks());
        h.set_file_checks(checks.clone());
        let look = |total: u64, now: i64| {
            let mut v = with(&h.fs_counts(), total);
            pc.counter(total);
            v[0].files[0].volume = checks.report().checks.first().map(|c| c.id.clone());
            v[0].files[0].corrupt = total;
            h.check_drive_health(&v, now);
        };
        checks.refresh(T + 4000, true);
        look(168, T + 4000);
        // A month later the check meets the same five places: 173.
        let month = 30 * 86_400;
        pc.says(later(one_file(168), month));
        look(173, T + month + 600);
        assert!(rec.0.lock().unwrap().is_empty(), "{:?}", rec.0.lock().unwrap());
        assert_eq!(h.fs_counts()["0123456789"], crate::health::fscount::Remembered { base: 173, checked: false, seen: 173 });
        // The month after, a second file is damaged too. A game is open when Lunaris sees it: told when that ends.
        let mut l = one_file(173);
        let end = l.0.pop().unwrap();
        l.place(200.0, 7_000_000, true).named(200.0, 7_000_000, 256, 42, "maren/papers/Example.odt").counted(200.0, 179);
        l.0.push(end);
        pc.says(later(l, 2 * month));
        h.set_game_open_at(true, T + 2 * month + 500);
        look(179, T + 2 * month + 600);
        assert!(rec.0.lock().unwrap().is_empty());
        h.set_game_open_at(false, T + 2 * month + 700);
        assert_eq!(*rec.0.lock().unwrap(), vec!["Samsung SSD 970 PRO: its file system counted 1 more error"]);
        // And not again; a rise that no check explains is told at the next look, as ever.
        look(179, T + 2 * month + 4200);
        assert_eq!(rec.0.lock().unwrap().len(), 1);
        look(189, T + 2 * month + 7800);
        assert_eq!(rec.0.lock().unwrap()[1..], ["Samsung SSD 970 PRO: its file system counted 10 more errors"]);
        // The names stay on the page: not in the action log, and not in the state file.
        for f in ["actions.log", "state.json"] {
            let text = std::fs::read_to_string(h.shared().paths.state_dir.join(f)).unwrap_or_default();
            assert!(!text.contains("Example.odt") && !text.contains("maren/films"), "{f}");
        }
        let v = checks.report().checks.remove(0);
        assert_eq!(v.last.unwrap().files.len(), 2);
    }

    #[test]
    fn a_reading_that_waited_is_never_looked_at_after_a_newer_one() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec, _) = health_hub(&d, State::default());
        h.check_drive_health(&with(&h.fs_counts(), 158), 1000);
        h.set_game_open_at(true, 1010);
        h.check_drive_health(&with(&h.fs_counts(), 168), 1020);
        // The owner runs the check on a second screen during the game and says so at the newer number.
        let now = with(&h.fs_counts(), 170).remove(0).files;
        assert_eq!(h.drive_checked(&[("0123456789".into(), 170)], &now), crate::health::fscount::Checked::Remembered);
        h.set_game_open_at(false, 1300);
        assert!(rec.0.lock().unwrap().is_empty(), "168 after 170 would read as a reset counter with 168 new errors");
        let r = h.fs_counts()["0123456789"];
        assert_eq!((r.base, r.seen, r.checked), (170, 170, true));
        // A reset during the game: the older, higher reading is dropped too.
        h.set_game_open_at(true, 1400);
        h.check_drive_health(&with(&h.fs_counts(), 175), 1410);
        h.check_drive_health(&with(&h.fs_counts(), 0), 1420);
        h.set_game_open_at(false, 1500);
        assert!(rec.0.lock().unwrap().is_empty());
    }

    #[test]
    fn a_file_system_counter_that_rises_is_told_once_also_after_a_restart_and_never_on_first_sight() {
        use crate::health::fscount;
        let d = tempfile::tempdir().unwrap();
        let (h, rec, fr) = health_hub(&d, State::default());
        h.check_drive_health(&with(&h.fs_counts(), 158), 1000);
        assert!(rec.0.lock().unwrap().is_empty(), "an old total is no news");
        let now = with(&h.fs_counts(), 158).remove(0).files;
        assert_eq!(h.drive_checked(&[("ffffffffff".into(), 158)], &now), fscount::Checked::Gone);
        assert_eq!(h.drive_checked(&[("0123456789".into(), 158)], &now), fscount::Checked::Remembered);
        // Muted: nothing is sent, and it is told once the mute has ended.
        h.mute_for(60, 1100);
        h.check_drive_health(&with(&h.fs_counts(), 168), 1200);
        assert!(rec.0.lock().unwrap().is_empty() && fr.calls().is_empty());
        h.mute_for(0, 1300);
        h.check_drive_health(&with(&h.fs_counts(), 168), 1400);
        h.check_drive_health(&with(&h.fs_counts(), 168), 1500);
        assert_eq!(*rec.0.lock().unwrap(), vec!["Samsung SSD 970 PRO: its file system counted 10 more errors"]);
        // What is remembered survives a restart; a rise since the last run is told, but not over a game.
        let (h2, rec2, _) = health_hub(&d, crate::config::load_state(&h.shared().paths));
        assert_eq!(h2.fs_counts()["0123456789"], fscount::Remembered { base: 158, checked: true, seen: 168 });
        h2.set_game_open_at(true, 1600);
        h2.check_drive_health_after_selftest(&with(&h2.fs_counts(), 170), 1610);
        assert!(rec2.0.lock().unwrap().is_empty(), "held while a game is open");
        h2.set_game_open_at(false, 1700);
        assert_eq!(*rec2.0.lock().unwrap(), vec!["Samsung SSD 970 PRO: its file system counted 2 more errors"]);
        // The saved file never holds the file system's own id or the word for it.
        assert!(h2.shared().state.lock().unwrap().drive_verdicts.get("a").is_some_and(|v| v == "healthy"));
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
        let sent = rec.0.lock().unwrap().len();
        h.check_drive_health(&with(&h.fs_counts(), 158), 30);
        h.game_open.store(false, std::sync::atomic::Ordering::Relaxed);
        h.check_drive_health(&with(&h.fs_counts(), 168), 40);
        assert_eq!(rec.0.lock().unwrap().len(), sent, "a counter that rose waits for a game that started a moment ago");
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
        let (h, rec, fr) = health_hub(&d, State { mute_until: 3000, ..State::default() });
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
    fn a_mute_that_would_last_longer_than_the_longest_on_offer_is_none() {
        use crate::health::Verdict::*;
        // Muted for an hour, then the clock was set back a day: nobody asked for a day of silence.
        let day = 86_400;
        let d = tempfile::tempdir().unwrap();
        let (h, rec, _) = health_hub(&d, State::default());
        h.mute_for(60, 10 * day);
        assert_eq!(h.muted_until(10 * day), Some(10 * day + 3600));
        assert_eq!(h.muted_until(9 * day), None);
        h.check_drive_health(&[drive("a", Replace)], 9 * day);
        assert_eq!(rec.0.lock().unwrap().len(), 1);
        assert_eq!(h.shared().state.lock().unwrap().drive_verdicts["a"], "replace");
        // A made-up time in the file is no mute either.
        assert_eq!(State { mute_until: i64::MAX, ..State::default() }.muted_until(-5), None);
    }

    #[test]
    fn mute_is_respected() {
        use crate::health::Verdict::*;
        let d = tempfile::tempdir().unwrap();
        let (h, rec, fr) = health_hub(&d, State { mute_until: 3000, ..State::default() });
        h.check_drive_health(&[drive("a", Replace)], 10);
        assert!(rec.0.lock().unwrap().is_empty() && fr.calls().is_empty());
        // It is kept with the news until that has been shown, so the first check after the mute announces it.
        assert_eq!(h.shared().state.lock().unwrap().drive_untold.len(), 1);
        h.mute_for(0, 20);
        h.check_drive_health(&[drive("a", Replace)], 30);
        assert_eq!(rec.0.lock().unwrap().len(), 1);
        assert_eq!(h.shared().state.lock().unwrap().drive_verdicts["a"], "replace");
    }

    #[test]
    fn an_improvement_during_a_mute_is_still_saved() {
        use crate::health::Verdict::*;
        let d = tempfile::tempdir().unwrap();
        let st = State { mute_until: 3000, drive_verdicts: [("a".to_string(), "replace".to_string())].into(), ..State::default() };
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
        let (h, rec) = hub(&d, State { mute_until: 3000, ..State::default() }, Config::default());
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

    /// `coredumpctl` with a list that can change: (seconds, program); `None` = it cannot be read.
    #[derive(Default)]
    struct Dumps(Mutex<Option<Vec<(i64, String)>>>);
    impl Runner for Dumps {
        fn run(&self, _: &[String]) -> std::io::Result<crate::runner::Output> {
            let list = self.0.lock().unwrap().clone().ok_or_else(|| std::io::Error::other("no journal"))?;
            let rows: Vec<serde_json::Value> = list.iter().map(|(t, p)| serde_json::json!({"time": t * 1_000_000, "pid": 7, "sig": 11, "exe": format!("/opt/{p}")})).collect();
            Ok(crate::runner::Output { status: 0, stdout: serde_json::to_vec(&rows).unwrap(), stderr: Vec::new() })
        }
        fn stream(&self, _: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
            Err(std::io::Error::other("no"))
        }
    }
    impl Dumps {
        fn set(&self, times: impl IntoIterator<Item = i64>, program: &str) {
            *self.0.lock().unwrap() = Some(times.into_iter().map(|t| (t, program.to_string())).collect());
        }
        fn add(&self, t: i64, program: &str) {
            self.0.lock().unwrap().get_or_insert_with(Vec::new).push((t, program.to_string()));
        }
    }

    fn crash_hub(d: &tempfile::TempDir, state: State) -> (AlertHub, Arc<Rec>, Arc<Dumps>) {
        let shared = Arc::new(Shared::new(Paths::under(d.path()), Config::default(), state, None));
        let (rec, dumps) = (Arc::new(Rec::default()), Arc::new(Dumps::default()));
        (AlertHub::new(shared, rec.clone(), dumps.clone(), PathBuf::from("/b")), rec, dumps)
    }

    fn told(rec: &Rec) -> Vec<String> {
        std::mem::take(&mut *rec.0.lock().unwrap())
    }

    #[test]
    fn more_crashes_than_are_remembered_are_never_told_again_and_a_new_one_is_told_at_the_next_look() {
        for stored in [199, 200, 201, 250, 2_500] {
            let d = tempfile::tempdir().unwrap();
            let (h, rec, dumps) = crash_hub(&d, State { installed_at: 1, ..State::default() });
            dumps.set(1000..1000 + stored, "example-daemon");
            h.check_crashes(10_000);
            assert_eq!(told(&rec), vec![format!("example-daemon crashed {stored} times")]);
            for i in 1..200 {
                h.check_crashes(10_000 + i * 60);
            }
            assert_eq!(told(&rec), Vec::<String>::new(), "{stored} stored");
            dumps.add(22_010, "example-game");
            h.check_crashes(22_060);
            assert_eq!(told(&rec), vec!["A program crashed: example-game"], "{stored} stored");
            // After a restart nothing is told again either.
            let (again, rec, dumps) = crash_hub(&d, crate::config::load_state(&h.shared().paths));
            dumps.set(1000..1000 + stored, "example-daemon");
            dumps.add(22_010, "example-game");
            again.check_crashes(22_120);
            assert_eq!(told(&rec), Vec::<String>::new(), "{stored} stored, after a restart");
            assert!(again.shared().state.lock().unwrap().announced_crashes.len() <= 2_000, "bounded");
        }
    }

    #[test]
    fn an_update_from_the_version_that_forgot_crashes_tells_none_of_the_old_ones() {
        // It kept 200 of the 250 and had just told the others again: here the newest 50 are the forgotten ones.
        let d = tempfile::tempdir().unwrap();
        let kept: Vec<String> = (1000..1200).map(|t| format!("{}-7", t * 1_000_000)).collect();
        let (h, rec, dumps) = crash_hub(&d, State { installed_at: 1, announced_crashes: kept, ..State::default() });
        let entry = ActionEntry { time: 5000, action: ALERT_ACTION.into(), target: "Crash".into(), freed_bytes: 0, ok: true, message: "A program crashed: example-daemon".into() };
        crate::actionlog::append(&h.shared().paths, &entry).unwrap();
        dumps.set(1000..1250, "example-daemon");
        h.check_crashes(9000);
        assert_eq!(told(&rec), Vec::<String>::new());
        // What crashed since that version last looked is told.
        dumps.add(5010, "example-game");
        h.check_crashes(9060);
        assert_eq!(told(&rec), vec!["A program crashed: example-game"]);
    }

    #[test]
    fn a_list_that_is_empty_or_cannot_be_read_for_a_while_changes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec, dumps) = crash_hub(&d, State { installed_at: 1, ..State::default() });
        dumps.set(1000..1004, "example-daemon");
        h.check_crashes(2000);
        told(&rec);
        // This one waits: its program was told a minute ago.
        dumps.add(2010, "example-daemon");
        h.check_crashes(2060);
        for (now, list) in [(2120, Some(vec![])), (2180, None)] {
            *dumps.0.lock().unwrap() = list;
            h.check_crashes(now);
        }
        let saved = crate::config::load_state(&h.shared().paths);
        assert_eq!((saved.announced_crashes.len(), saved.crashes_told_to), (4, 0));
        dumps.set((1000..1004).chain([2010]), "example-daemon");
        h.check_crashes(2240);
        assert_eq!(told(&rec), Vec::<String>::new());
        h.check_crashes(3900);
        assert_eq!(told(&rec), vec!["A program crashed: example-daemon"]);
    }

    #[test]
    fn crashes_that_wait_are_told_however_many_others_come_meanwhile() {
        // Update from the version before at the 199th crash it remembers: nothing is taken over then, or later.
        let d = tempfile::tempdir().unwrap();
        let kept: Vec<String> = (1000..1199).map(|t| format!("{}-7", t * 1_000_000)).collect();
        let (h, rec, dumps) = crash_hub(&d, State { installed_at: 1, announced_crashes: kept, ..State::default() });
        dumps.set(1000..1199, "example-daemon");
        dumps.add(5000, "example-game");
        h.check_crashes(5010);
        assert_eq!(told(&rec), vec!["A program crashed: example-game"]);
        dumps.add(5020, "example-game");
        for i in 0..2_500 {
            dumps.add(5021 + i % 30, &format!("example-{i}"));
        }
        h.check_crashes(5070);
        assert_eq!(told(&rec), vec!["2500 programs crashed"]);
        h.check_crashes(5130);
        assert_eq!(told(&rec), Vec::<String>::new());
        h.check_crashes(5010 + 1800);
        assert_eq!(told(&rec), vec!["A program crashed: example-game"], "it waited behind 2500 newer ones");
        h.check_crashes(5010 + 1860);
        assert_eq!(told(&rec), Vec::<String>::new());
    }

    #[test]
    fn a_crash_dated_in_the_future_counts_as_now() {
        let d = tempfile::tempdir().unwrap();
        let ahead = 9_000_000;
        let mut kept: Vec<String> = (1000..1250).map(|t| format!("{}-7", t * 1_000_000)).collect();
        kept.push(format!("{}-7", ahead * 1_000_000));
        let (h, rec, dumps) = crash_hub(&d, State { installed_at: 1, last_shown: 1500, announced_crashes: kept, ..State::default() });
        dumps.set((1000..1250).chain([ahead]), "example-daemon");
        dumps.add(1990, "example-game");
        h.check_crashes(2000);
        assert_eq!(told(&rec), vec!["A program crashed: example-game"], "the clock was ahead once: later crashes are told all the same");
        dumps.add(ahead + 5, "example-tool");
        h.check_crashes(2060);
        assert_eq!(told(&rec), vec!["A program crashed: example-tool"]);
        let looks = |h: &AlertHub| h.worth_a_look().into_iter().map(|l| l.text).collect::<Vec<_>>();
        assert_eq!(looks(&h), vec!["example-game crashed", "example-tool crashed"], "the one that was told long ago is not new");
        h.check_crashes(2120);
        // Seen once, it is no longer new.
        h.mark_shown(2130);
        h.mark_shown(2140);
        h.check_crashes(2180);
        assert_eq!(looks(&h), Vec::<String>::new());
        let (again, rec, dumps) = crash_hub(&d, crate::config::load_state(&h.shared().paths));
        dumps.set([ahead, ahead + 5], "example-tool");
        again.check_crashes(2240);
        assert_eq!((told(&rec), looks(&again)), (vec![], vec![]), "after a restart neither");
        assert!(again.shared().state.lock().unwrap().crashes_told_to < 2240);
    }

    #[test]
    fn crashes_found_together_are_one_message() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec, dumps) = crash_hub(&d, State { installed_at: 1, ..State::default() });
        dumps.set(1000..1006, "Example game");
        h.check_crashes(2000);
        assert_eq!(told(&rec), vec!["Example game crashed 6 times"]);
        dumps.add(2010, "example-daemon");
        dumps.add(2011, "example-tool");
        dumps.add(2012, "example-tool");
        h.check_crashes(2060);
        assert_eq!(told(&rec), vec!["2 programs crashed"]);
        assert_eq!(h.alerts_logged(), 2);
        assert_eq!(h.crashes.lock().unwrap().len(), 9, "every one is still listed");
    }

    #[test]
    fn a_program_that_keeps_crashing_is_told_at_once_and_then_now_and_then_while_others_are_told_at_once() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec, dumps) = crash_hub(&d, State { installed_at: 1, ..State::default() });
        let mut at = Vec::new();
        for m in 0..12 * 60 {
            let now = 10_000 + m * 60;
            dumps.add(now - 5, "example-daemon");
            if m == 100 {
                dumps.add(now - 3, "example-game");
            }
            h.check_crashes(now);
            for t in told(&rec) {
                at.push((m, t));
            }
        }
        let text: Vec<(i64, &str)> = at.iter().map(|(m, t)| (*m, t.as_str())).collect();
        assert_eq!(text, vec![(0, "A program crashed: example-daemon"), (30, "example-daemon crashed 30 more times"), (90, "example-daemon crashed 60 more times"), (100, "A program crashed: example-game"), (210, "example-daemon crashed 120 more times"), (450, "example-daemon crashed 240 more times"), (690, "example-daemon crashed 240 more times")]);
        // After a quiet spell the next one is told at once again.
        for m in 12 * 60..24 * 60 {
            h.check_crashes(10_000 + m * 60);
        }
        assert_eq!(told(&rec), vec!["example-daemon crashed 29 more times"]);
        dumps.add(10_000 + 24 * 3600, "example-daemon");
        h.check_crashes(10_010 + 24 * 3600);
        assert_eq!(told(&rec), vec!["A program crashed: example-daemon"]);
    }

    #[test]
    fn a_crash_during_a_full_screen_game_is_told_when_the_game_ends() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec, dumps) = crash_hub(&d, State { installed_at: 1, ..State::default() });
        h.set_game_open_at(true, 1000);
        dumps.add(1010, "example-daemon");
        dumps.add(1015, "example-daemon");
        h.check_crashes(1020);
        h.check_crashes(1080);
        assert_eq!(told(&rec), Vec::<String>::new());
        h.set_game_open_at(false, 1100);
        h.check_crashes(1140);
        assert_eq!(told(&rec), vec!["example-daemon crashed 2 times"]);
        h.check_crashes(1200);
        assert_eq!(told(&rec), Vec::<String>::new());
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

    const QDAY: i64 = 86_400 * 20_000;
    fn hm(h: i64, m: i64) -> i64 {
        QDAY + h * 3600 + m * 60
    }

    /// Quiet from 23:00 to 08:00, by a clock on UTC.
    fn quiet_hub(d: &tempfile::TempDir, state: State) -> (AlertHub, Arc<Rec>, Arc<FakeRunner>) {
        let cfg = Config { quiet: crate::quiet::Quiet { enabled: true, ..Default::default() }, ..Config::default() };
        let shared = Arc::new(Shared::new(Paths::under(d.path()), cfg, state, None));
        let rec = Arc::new(Rec::default());
        let runner = Arc::new(FakeRunner::new().reply(&["pw-play"], 0, b"", b""));
        let mut h = AlertHub::new(shared, rec.clone(), runner.clone(), PathBuf::from("/b"));
        h.local_off = |_| 0;
        h.root = d.path().into();
        (h, rec, runner)
    }

    fn settle() {
        std::thread::sleep(std::time::Duration::from_millis(150));
    }

    fn sounds(r: &FakeRunner) -> usize {
        r.calls().iter().filter(|c| c[0] == "pw-play").count()
    }

    /// Readings every five seconds from `from` for `secs`.
    fn warm(h: &AlertHub, from: i64, secs: i64, temp: f32, full: u64) {
        for s in (0..secs).step_by(5) {
            h.on_sample(&reading(from + s, temp, full));
        }
    }

    fn seen(h: &AlertHub) -> Vec<(String, String)> {
        crate::messages::list(&h.shared().paths).messages.into_iter().rev().map(|m| (m.title, m.shown)).collect()
    }

    const SUMMARY1: &str = "While it was quiet: 1 message";

    #[test]
    fn a_mild_message_waits_and_the_same_thing_turning_not_good_comes_through_at_once_without_a_sound() {
        for (mild, bad) in [((86.0, 10), (97.0, 10)), ((40.0, 91), (40.0, 99))] {
            let d = tempfile::tempdir().unwrap();
            let (h, rec, fr) = quiet_hub(&d, State::default());
            warm(&h, hm(1, 0), 60, mild.0, mild.1);
            settle();
            assert!(shown(&rec, 0).is_empty(), "it waits");
            // Told after the thirty seconds a temperature has to last, as by day; a full drive at once.
            warm(&h, hm(1, 1), 35, bad.0, bad.1);
            assert_eq!(shown(&rec, 1).len(), 1);
            settle();
            assert_eq!(sounds(&fr), 0, "no sound at night");
            // By day the same has its sound.
            let d = tempfile::tempdir().unwrap();
            let (h, rec, fr) = quiet_hub(&d, State::default());
            warm(&h, hm(12, 0), 35, bad.0, bad.1);
            shown(&rec, 1);
            settle();
            assert_eq!(sounds(&fr), 1);
        }
    }

    #[test]
    fn a_drive_that_gets_worse_appears_in_the_quiet_hours_without_a_sound() {
        use crate::health::Verdict::{Replace, Watch};
        for verdict in [Watch, Replace] {
            let d = tempfile::tempdir().unwrap();
            let (h, rec, fr) = quiet_hub(&d, State::default());
            h.check_drive_health(&[drive("a", verdict)], hm(2, 0));
            assert_eq!(shown(&rec, 1).len(), 1);
            assert_eq!(sounds(&fr), 0);
        }
        // A file system's error counter as well.
        let d = tempfile::tempdir().unwrap();
        let (h, rec, fr) = quiet_hub(&d, State::default());
        h.check_drive_health(&with(&h.fs_counts(), 2), hm(2, 0));
        h.check_drive_health(&with(&h.fs_counts(), 5), hm(2, 1));
        assert_eq!(shown(&rec, 1).len(), 1);
        assert_eq!(sounds(&fr), 0);
    }

    #[test]
    fn one_summary_comes_after_the_quiet_hours_and_only_once() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec, fr) = quiet_hub(&d, State::default());
        warm(&h, hm(7, 0), 60, 86.0, 91);
        h.after_update_notice("Worth a look after the update", "body", hm(7, 30));
        h.check_crashes(hm(7, 59));
        assert!(shown(&rec, 0).is_empty());
        h.check_crashes(hm(8, 0));
        assert_eq!(shown(&rec, 1), ["While it was quiet: 3 messages"]);
        h.check_crashes(hm(8, 1));
        h.set_game_open_at(false, hm(8, 2));
        assert_eq!(shown(&rec, 1).len(), 1);
        assert_eq!(sounds(&fr), 0);
        let got = seen(&h);
        assert_eq!(got.iter().map(|g| g.1.as_str()).collect::<Vec<_>>(), ["quiet", "quiet", "quiet", "yes"]);
        assert_eq!(got[3].0, "While it was quiet: 3 messages");
        // History marks what was raised, as it did before, and not the summary.
        assert_eq!(crate::history::marks_since(&h.shared().paths, 0).len(), 3);
        // The next night starts from nothing.
        h.check_crashes(hm(32, 0));
        assert_eq!(shown(&rec, 1).len(), 1);
    }

    #[test]
    fn the_summary_waits_out_the_next_quiet_hours_after_a_pc_that_was_off() {
        let d = tempfile::tempdir().unwrap();
        let (h, _, _) = quiet_hub(&d, State::default());
        warm(&h, hm(23, 30), 5, 40.0, 91);
        let (h, rec, _) = quiet_hub(&d, crate::config::load_state(&Paths::under(d.path())));
        h.check_crashes(hm(47, 30)); // 23:30 a day later: a new quiet period
        assert!(shown(&rec, 0).is_empty(), "it waits");
        h.check_crashes(hm(56, 0));
        assert_eq!(shown(&rec, 1), [SUMMARY1]);
        assert_eq!(lock(&h.shared().state).quiet_held.count, 0);
    }

    #[test]
    fn a_game_and_quiet_hours_together() {
        // Held by a game that ends in the quiet hours: it follows the quiet hours.
        let d = tempfile::tempdir().unwrap();
        let (h, rec, _) = quiet_hub(&d, State::default());
        h.set_game_open_at(true, hm(22, 0));
        h.after_update_notice("after", "body", hm(22, 30));
        h.set_game_open_at(false, hm(23, 30));
        assert!(shown(&rec, 0).is_empty());
        h.check_crashes(hm(32, 0));
        assert_eq!(shown(&rec, 1), [SUMMARY1]);
        assert_eq!(seen(&h)[0], ("after".into(), "quiet".into()));
        // Quiet hours end during a game: the summary waits for the game.
        let d = tempfile::tempdir().unwrap();
        let (h, rec, _) = quiet_hub(&d, State::default());
        h.after_update_notice("night", "body", hm(7, 0));
        h.set_game_open_at(true, hm(7, 30));
        h.check_crashes(hm(9, 0));
        assert!(shown(&rec, 0).is_empty(), "never over a game");
        h.set_game_open_at(false, hm(9, 5));
        assert_eq!(shown(&rec, 1), [SUMMARY1]);
        // Held by a game that ends after the quiet hours: shown itself, marked as after the game.
        let d = tempfile::tempdir().unwrap();
        let (h, rec, _) = quiet_hub(&d, State::default());
        h.set_game_open_at(true, hm(7, 0));
        h.after_update_notice("late", "body", hm(7, 30));
        h.set_game_open_at(false, hm(8, 30));
        assert_eq!(shown(&rec, 1), ["late"]);
        assert_eq!(seen(&h), [("late".to_string(), "game".to_string())]);
        // A game that began a moment ago holds the summary back too.
        let d = tempfile::tempdir().unwrap();
        let (h, rec, _) = quiet_hub(&d, State::default());
        h.after_update_notice("night", "body", hm(7, 0));
        let h = Arc::new(h);
        let h2 = Arc::downgrade(&h);
        h.set_game_refresh(move || h2.upgrade().unwrap().game_open.store(true, std::sync::atomic::Ordering::Relaxed));
        h.check_crashes(hm(8, 0));
        assert!(shown(&rec, 0).is_empty());
    }

    #[test]
    fn a_mute_and_quiet_hours_together() {
        // Muted and quiet: nothing is raised. When the mute ends in the quiet hours, "not good" appears, silently,
        // and the mild one goes to the summary.
        let d = tempfile::tempdir().unwrap();
        let (h, rec, fr) = quiet_hub(&d, State::default());
        h.mute_for(60, hm(1, 0));
        warm(&h, hm(1, 0), 60, 97.0, 91);
        assert!(shown(&rec, 0).is_empty() && seen(&h).is_empty());
        warm(&h, hm(2, 1), 40, 97.0, 91);
        assert_eq!(shown(&rec, 1).len(), 1);
        assert_eq!(sounds(&fr), 0);
        h.check_crashes(hm(8, 0));
        assert_eq!(shown(&rec, 2)[1], SUMMARY1);
        // The quiet hours end during a mute: the summary waits for the mute to end.
        let d = tempfile::tempdir().unwrap();
        let (h, rec, _) = quiet_hub(&d, State::default());
        h.after_update_notice("night", "body", hm(7, 0));
        h.mute_for(60, hm(7, 45));
        h.check_crashes(hm(8, 10));
        assert!(shown(&rec, 0).is_empty());
        h.check_crashes(hm(8, 46));
        assert_eq!(shown(&rec, 1), [SUMMARY1]);
        // Held by a mute that ends in the quiet hours: it follows them.
        let d = tempfile::tempdir().unwrap();
        let (h, rec, _) = quiet_hub(&d, State::default());
        h.mute_for(60, hm(22, 30));
        h.after_update_notice("muted", "body", hm(22, 45));
        h.check_crashes(hm(23, 31));
        assert!(shown(&rec, 0).is_empty());
        h.check_crashes(hm(32, 0));
        assert_eq!(shown(&rec, 1), [SUMMARY1]);
    }

    #[test]
    fn a_game_a_mute_and_quiet_hours_at_once() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec, _) = quiet_hub(&d, State::default());
        h.set_game_open_at(true, hm(7, 0));
        h.mute_for(60, hm(7, 30));
        h.after_update_notice("all three", "body", hm(7, 40));
        h.set_game_open_at(false, hm(7, 50));
        assert!(shown(&rec, 0).is_empty());
        h.set_game_open_at(true, hm(8, 0));
        h.check_crashes(hm(8, 40));
        assert!(shown(&rec, 0).is_empty(), "the game is still on");
        h.set_game_open_at(false, hm(8, 45));
        assert_eq!(shown(&rec, 1), ["all three"]);
        assert_eq!(seen(&h), [("all three".to_string(), "muted".to_string())]);
    }

    #[test]
    fn the_nearly_empty_battery_comes_through_after_the_low_one_waited() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec, _) = quiet_hub(&d, State::default());
        on_battery(&h, hm(1, 0), 60, 15);
        h.check_crashes(hm(1, 1));
        assert!(shown(&rec, 0).is_empty());
        on_battery(&h, hm(1, 2), 30, 5);
        assert_eq!(shown(&rec, 1), [EMPTY]);
    }

    #[test]
    fn crashes_at_night_are_summed_up_and_muted_ones_are_only_in_the_list() {
        let d = tempfile::tempdir().unwrap();
        let cfg = |d: &tempfile::TempDir| {
            let (mut h, rec, dumps) = crash_hub(d, State { installed_at: 1, crashes_taken_over: true, ..State::default() });
            h.local_off = |_| 0;
            h.shared.config.write().unwrap().quiet.enabled = true;
            (h, rec, dumps)
        };
        let (h, rec, dumps) = cfg(&d);
        dumps.add(hm(1, 0), "editor");
        h.check_crashes(hm(1, 0));
        assert!(told(&rec).is_empty());
        h.check_crashes(hm(8, 0));
        assert_eq!(told(&rec), [SUMMARY1]);
        h.mute_for(60, hm(12, 0));
        dumps.add(hm(12, 1), "player");
        h.check_crashes(hm(12, 1));
        h.check_crashes(hm(14, 0));
        assert!(told(&rec).is_empty(), "as before: a crash in a mute is not announced");
        let got = seen(&h);
        assert_eq!(got.iter().map(|g| g.1.as_str()).collect::<Vec<_>>(), ["quiet", "yes", "muted"]);
        assert_eq!(crate::history::marks_since(&h.shared().paths, 0).len(), 1, "the muted one marks nothing, as before");
        // Switched off in Settings it is no message at all.
        h.shared.config.write().unwrap().alerts.crash_enabled = false;
        dumps.add(hm(15, 0), "game");
        h.check_crashes(hm(15, 0));
        assert_eq!(seen(&h).len(), 3);
    }

    #[test]
    fn a_crash_and_a_counter_that_waited_for_a_game_say_so_in_the_list() {
        let d = tempfile::tempdir().unwrap();
        let (mut h, _, dumps) = crash_hub(&d, State { installed_at: 1, crashes_taken_over: true, ..State::default() });
        h.local_off = |_| 0;
        h.set_game_open_at(true, hm(12, 0));
        dumps.add(hm(12, 1), "editor");
        h.check_crashes(hm(12, 1));
        h.check_drive_health(&with(&h.fs_counts(), 2), hm(12, 2));
        h.check_drive_health(&with(&h.fs_counts(), 5), hm(12, 3));
        h.set_game_open_at(false, hm(12, 30));
        h.check_crashes(hm(12, 31));
        assert_eq!(seen(&h).iter().map(|g| g.1.as_str()).collect::<Vec<_>>(), ["game", "game"]);
    }

    #[test]
    fn the_test_buttons_keep_their_sound_at_night_and_are_not_messages() {
        let d = tempfile::tempdir().unwrap();
        let (h, rec, fr) = quiet_hub(&d, State::default());
        h.test_alert(Kind::MemoryFull, hm(1, 0));
        shown(&rec, 1);
        settle();
        assert_eq!(sounds(&fr), 1);
        assert!(seen(&h).is_empty());
    }

    /// A desktop that says how each notice arrived, and can be out of order.
    #[derive(Default)]
    struct Desk {
        got: Mutex<Vec<(String, bool, bool)>>,
        down: std::sync::atomic::AtomicBool,
        /// Shows it, and answers that it failed.
        odd: std::sync::atomic::AtomicBool,
    }
    impl Notifier for Desk {
        fn notify(&self, t: &str, _: &str, critical: bool, silent: bool) -> bool {
            if self.down.load(std::sync::atomic::Ordering::Relaxed) {
                return false;
            }
            self.got.lock().unwrap().push((t.into(), critical, silent));
            !self.odd.load(std::sync::atomic::Ordering::Relaxed)
        }
    }
    impl Desk {
        fn down(&self, yes: bool) {
            self.down.store(yes, std::sync::atomic::Ordering::Relaxed);
        }
        /// (critical, silent) of each, once `n` have come.
        fn how(&self, n: usize) -> Vec<(bool, bool)> {
            for _ in 0..200 {
                if self.got.lock().unwrap().len() >= n {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            self.got.lock().unwrap().iter().map(|g| (g.1, g.2)).collect()
        }
        fn titles(&self) -> Vec<String> {
            self.got.lock().unwrap().iter().map(|g| g.0.clone()).collect()
        }
    }

    /// The same hub as `quiet_hub`, started again over what is on disk.
    fn desk_hub(d: &tempfile::TempDir) -> (AlertHub, Arc<Desk>) {
        let cfg = Config { quiet: crate::quiet::Quiet { enabled: true, ..Default::default() }, ..Config::default() };
        let shared = Arc::new(Shared::new(Paths::under(d.path()), cfg, crate::config::load_state(&Paths::under(d.path())), None));
        let desk = Arc::new(Desk::default());
        let mut h = AlertHub::new(shared, desk.clone(), Arc::new(FakeRunner::new().reply(&["pw-play"], 0, b"", b"")), PathBuf::from("/b"));
        h.local_off = |_| 0;
        h.root = d.path().into();
        (h, desk)
    }

    #[test]
    fn in_the_quiet_hours_the_desktop_makes_no_sound_and_drive_news_stays_on_the_screen() {
        use crate::health::Verdict::{Replace, Watch};
        // At night: (critical, silent).
        for (verdict, night, day) in [(Watch, (true, true), (false, false)), (Replace, (true, true), (true, false))] {
            for (at, want) in [(hm(2, 0), night), (hm(12, 0), day)] {
                let d = tempfile::tempdir().unwrap();
                let (h, desk) = desk_hub(&d);
                h.check_drive_health(&[drive("a", verdict)], at);
                assert_eq!(desk.how(1), [want]);
            }
        }
        // A full drive at night is silent too; the summary comes by day and is a normal notice.
        let d = tempfile::tempdir().unwrap();
        let (h, desk) = desk_hub(&d);
        warm(&h, hm(7, 0), 5, 40.0, 99);
        assert_eq!(desk.how(1), [(true, true)]);
        h.on_sample(&another(reading(hm(7, 50), 40.0, 91), 1));
        h.check_crashes(hm(8, 0));
        assert_eq!(desk.how(2)[1], (false, false));
    }

    #[test]
    fn what_was_held_is_summed_up_however_long_the_pc_slept() {
        let d = tempfile::tempdir().unwrap();
        let (h, desk) = desk_hub(&d);
        warm(&h, hm(23, 30), 5, 40.0, 92);
        h.check_crashes(hm(23, 30) + 40 * 86_400 + 10 * 3600);
        assert_eq!(desk.titles(), [SUMMARY1]);
    }

    #[test]
    fn a_summary_that_did_not_appear_is_tried_again_and_written_down_once() {
        let d = tempfile::tempdir().unwrap();
        let (h, desk) = desk_hub(&d);
        warm(&h, hm(7, 0), 5, 40.0, 92);
        desk.down(true);
        h.check_crashes(hm(8, 0));
        h.check_crashes(hm(8, 1));
        assert_eq!(seen(&h).len(), 1, "no line for a summary nobody saw");
        // Closed meanwhile: it is still waiting.
        drop(h);
        let (h, desk) = desk_hub(&d);
        h.check_crashes(hm(9, 0));
        h.check_crashes(hm(9, 1));
        assert_eq!(desk.titles(), [SUMMARY1]);
        assert_eq!(seen(&h).iter().filter(|m| m.0 == SUMMARY1).count(), 1);
    }

    #[test]
    fn the_summary_counts_everything_that_waited() {
        let d = tempfile::tempdir().unwrap();
        let (h, desk) = desk_hub(&d);
        for i in 0..300 {
            h.on_sample(&another(reading(hm(1, 0) + i * 5, 40.0, 91), i));
        }
        h.check_crashes(hm(8, 0));
        assert_eq!(desk.titles(), ["While it was quiet: 300 messages"]);
    }

    #[test]
    fn what_waited_for_a_game_that_is_over_without_a_wait_is_not_said_to_have_waited() {
        let d = tempfile::tempdir().unwrap();
        let (mut h, _, dumps) = crash_hub(&d, State { installed_at: 1, crashes_taken_over: true, ..State::default() });
        h.local_off = |_| 0;
        h.set_game_open_at(true, hm(12, 0));
        dumps.add(hm(12, 1), "editor");
        h.check_crashes(hm(12, 1));
        h.mute_for(60, hm(12, 2));
        h.set_game_open_at(false, hm(12, 3));
        h.check_crashes(hm(12, 4));
        dumps.add(hm(18, 0), "player");
        h.check_crashes(hm(18, 0));
        assert_eq!(seen(&h).iter().map(|m| m.1.as_str()).collect::<Vec<_>>(), ["muted", "yes"]);
        // The first battery warning: it waited, but the battery was charged before the game ended.
        let d = tempfile::tempdir().unwrap();
        let (h, desk) = desk_hub(&d);
        h.set_game_open_at(true, hm(12, 0));
        on_battery(&h, hm(12, 0), 60, 15);
        h.check_crashes(hm(12, 1));
        h.low_battery_notice(hm(12, 1));
        on_battery(&h, hm(12, 2), 300, 50);
        h.set_game_open_at(false, hm(12, 10));
        on_battery(&h, hm(15, 0), 60, 15);
        h.check_crashes(hm(15, 1));
        assert_eq!(desk.titles(), [LOW]);
        assert_eq!(seen(&h)[0].1, "yes");
    }

    #[test]
    fn a_self_test_alert_held_for_a_game_is_told_also_when_lunaris_was_closed_meanwhile() {
        use crate::health::Verdict::Replace;
        let d = tempfile::tempdir().unwrap();
        let (h, desk) = desk_hub(&d);
        h.set_game_open_at(true, hm(12, 0));
        h.check_drive_health_after_selftest(&[drive("a", Replace)], hm(12, 1));
        assert!(desk.titles().is_empty());
        drop(h);
        // Started again while the game still runs: not over it.
        let (h, desk) = desk_hub(&d);
        let h = Arc::new(h);
        let h2 = Arc::downgrade(&h);
        h.set_game_refresh(move || h2.upgrade().unwrap().game_open.store(true, std::sync::atomic::Ordering::Relaxed));
        h.check_crashes(hm(12, 5));
        assert!(desk.titles().is_empty());
        h.set_game_refresh(|| {});
        h.set_game_open_at(false, hm(12, 30));
        h.check_drive_health(&[drive("a", Replace)], hm(12, 30));
        h.check_crashes(hm(12, 31));
        assert_eq!(desk.titles().len(), 1);
        assert_eq!(seen(&h).iter().map(|m| m.1.as_str()).collect::<Vec<_>>(), ["game"]);
        h.check_drive_health(&[drive("a", Replace)], hm(13, 0));
        assert_eq!(desk.titles().len(), 1, "once");
    }

    #[test]
    fn drive_news_that_did_not_appear_is_tried_again() {
        use crate::health::Verdict::Replace;
        let d = tempfile::tempdir().unwrap();
        let (h, desk) = desk_hub(&d);
        desk.down(true);
        h.check_drive_health(&[drive("a", Replace)], hm(12, 0));
        h.check_crashes(hm(12, 1));
        drop(h);
        let (h, desk) = desk_hub(&d);
        h.check_drive_health(&[drive("a", Replace)], hm(12, 5));
        h.check_crashes(hm(12, 6));
        assert_eq!(desk.titles().len(), 1);
        assert_eq!(seen(&h).len(), 1, "one line");
    }

    /// Looks once a minute for the minutes from `from` up to `to`.
    fn looks(h: &AlertHub, from: i64, to: i64) {
        (from..to).step_by(60).for_each(|t| h.check_crashes(t));
    }

    #[test]
    fn a_self_test_that_fails_in_a_game_and_a_mute_is_told_once_as_soon_as_both_are_over() {
        use crate::health::Verdict::Replace;
        for game in [true, false] {
            let d = tempfile::tempdir().unwrap();
            let (h, desk) = desk_hub(&d);
            h.set_game_open_at(game, hm(12, 0));
            h.mute_for(30, hm(12, 0));
            h.check_drive_health_after_selftest(&[drive("a", Replace)], hm(12, 5));
            h.set_game_open_at(false, hm(12, 10));
            looks(&h, hm(12, 11), hm(12, 30));
            assert!(desk.titles().is_empty(), "muted");
            h.check_crashes(hm(12, 30));
            assert_eq!(desk.titles().len(), 1, "game {game}");
            assert_eq!(seen(&h)[0].1, "muted");
            h.check_drive_health(&[drive("a", Replace)], hm(13, 0));
            assert_eq!(desk.titles().len(), 1, "once");
        }
    }

    #[test]
    fn waiting_drive_news_writes_the_state_file_only_when_something_changes() {
        use crate::health::Verdict::Replace;
        use std::os::unix::fs::MetadataExt;
        let d = tempfile::tempdir().unwrap();
        let (h, desk) = desk_hub(&d);
        desk.down(true);
        h.check_drive_health(&[drive("a", Replace), drive("b", Replace)], hm(12, 0));
        let file = || std::fs::metadata(Paths::under(d.path()).state_dir.join("state.json")).map(|m| m.ino()).unwrap();
        // The first look of all notes other things once.
        h.check_crashes(hm(12, 0));
        let before = file();
        looks(&h, hm(12, 1), hm(13, 0));
        assert_eq!(file(), before);
    }

    #[test]
    fn a_notice_that_keeps_failing_is_tried_less_and_less_often() {
        use crate::health::Verdict::Replace;
        let d = tempfile::tempdir().unwrap();
        let (h, desk) = desk_hub(&d);
        warm(&h, hm(7, 0), 5, 40.0, 92);
        desk.odd.store(true, std::sync::atomic::Ordering::Relaxed);
        h.check_drive_health(&[drive("a", Replace)], hm(12, 0));
        looks(&h, hm(12, 0), hm(16, 0));
        let count = |t: &str| desk.titles().iter().filter(|x| x.starts_with(t)).count();
        // At once, then after 1, 2, 4, 8, 16 and 32 minutes, then once an hour.
        for what in ["Samsung", "While"] {
            assert!((9..=10).contains(&count(what)), "{what}: {}", count(what));
        }
        // A fresh start tries at once.
        let (h, desk) = desk_hub(&d);
        h.check_drive_health(&[drive("a", Replace)], hm(16, 0));
        h.check_crashes(hm(16, 0));
        assert_eq!(desk.titles().len(), 2);
    }

    #[test]
    fn drive_news_that_waited_is_checked_against_the_latest_reading() {
        use crate::health::Verdict::{Healthy, Replace, Watch};
        let waiting = || {
            let d = tempfile::tempdir().unwrap();
            let (h, desk) = desk_hub(&d);
            h.set_game_open_at(true, hm(12, 0));
            (d, h, desk)
        };
        let end = |h: &AlertHub| {
            h.set_game_open_at(false, hm(14, 0));
            h.check_crashes(hm(14, 1));
        };
        // Healthy again: not told.
        let (_d, h, desk) = waiting();
        h.check_drive_health_after_selftest(&[drive("a", Replace)], hm(12, 1));
        h.check_drive_health(&[drive("a", Healthy)], hm(13, 0));
        end(&h);
        assert!(desk.titles().is_empty());
        // Worse again meanwhile: only the worse one.
        let (_d, h, desk) = waiting();
        h.check_drive_health_after_selftest(&[drive("a", Watch)], hm(12, 1));
        h.check_drive_health_after_selftest(&[drive("a", Replace)], hm(12, 2));
        end(&h);
        assert_eq!(desk.how(1), [(true, false)]);
        // Gone: told, in words that are still true.
        let (_d, h, desk) = waiting();
        h.check_drive_health_after_selftest(&[drive("a", Replace), drive("b", Healthy)], hm(12, 1));
        h.check_drive_health(&[drive("b", Healthy)], hm(13, 0));
        end(&h);
        assert_eq!(desk.titles().len(), 1);
        assert_eq!(crate::messages::list(&h.shared().paths).messages[0].body.as_deref(), Some(format!("{DRIVE_GONE} It was found at 12:01.").as_str()));
        // After a restart nothing is known of the drive yet: it waits for a reading.
        let (d, h, _) = waiting();
        h.check_drive_health_after_selftest(&[drive("a", Replace)], hm(12, 1));
        drop(h);
        let (h, desk) = desk_hub(&d);
        h.check_crashes(hm(14, 1));
        assert!(desk.titles().is_empty());
        h.check_drive_health(&[drive("a", Replace)], hm(14, 2));
        assert_eq!(desk.titles().len(), 1);
    }

    #[test]
    fn news_that_failed_at_night_has_its_sound_when_it_is_sent_by_day_and_only_once() {
        let d = tempfile::tempdir().unwrap();
        let cfg = Config { quiet: crate::quiet::Quiet { enabled: true, ..Default::default() }, ..Config::default() };
        let shared = Arc::new(Shared::new(Paths::under(d.path()), cfg, State::default(), None));
        let desk = Arc::new(Desk::default());
        let runner = Arc::new(FakeRunner::new().reply(&["pw-play"], 0, b"", b""));
        let mut h = AlertHub::new(shared, desk.clone(), runner.clone(), PathBuf::from("/b"));
        h.local_off = |_| 0;
        desk.down(true);
        h.check_drive_health(&[drive("a", crate::health::Verdict::Replace)], hm(3, 0));
        assert_eq!(sounds(&runner), 0);
        // By day, still failing: heard once.
        looks(&h, hm(9, 0), hm(9, 30));
        assert_eq!(sounds(&runner), 1);
        desk.down(false);
        looks(&h, hm(9, 30), hm(11, 0));
        assert_eq!((desk.titles().len(), sounds(&runner)), (1, 1));
    }
}
