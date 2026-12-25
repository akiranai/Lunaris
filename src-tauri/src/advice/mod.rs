//! Advice: plain cards about things Lunaris noticed, built only from data it
//! already has without a password (the latest reading, the cached lists, a week
//! of history). Advice never acts, never notifies, never makes a sound. Nothing
//! here starts a scan, a clean-up preview, a snapshot load or any command: the
//! gathering takes no `Runner` at all.

pub mod fandays;
pub mod fanwatch;
pub mod fixit;
pub mod hide;
pub mod rules;

use crate::apps::{AppsCache, Inventory, LastUsed};
use crate::config::Config;
use crate::health::DriveHealth;
use crate::history::{summary, History, Metric, Point, Span, WEEK_SECS};
use crate::notify::Look;
use crate::sample::{disks::Drive, LockedView, Sample};
use serde::Serialize;
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Card {
    pub kind: &'static str,
    pub text: String,
    pub why: String,
    pub page: &'static str,
    pub page_arg: Option<String>,
    pub button: &'static str,
    /// A line to show in its own field with a Copy button (copy-only: Lunaris never writes it).
    pub copy: Option<String>,
    /// A second line with its own button (the after-update card names a snapshot and opens Snapshots).
    pub extra: Option<Extra>,
    /// False for the kinds that can only be hidden for a day.
    pub can_hide_for_good: bool,
    /// How long "Not now" hides it.
    pub hide_days: u32,
    /// The fans of a "stopped" card that may rest, each one by itself.
    pub fans: Vec<CardFan>,
    /// A guided fix exists for this card (the fix-it catalogue has an entry and every fact it needs is there).
    pub help: bool,
    /// 1 usual, 2 worse than before: a hidden card that gets worse shows again at once. The window reads it
    /// to tell an alert at its "not good" level.
    pub severity: u8,
    /// Ids of the items the card already speaks of (drive mounts, drive ids), so older lines about
    /// the same thing are not shown twice.
    #[serde(skip)]
    pub covers: Vec<String>,
    /// Ids of the fans it speaks of. Put away, it comes back at once when there is another one; the window says which
    /// ones it showed.
    pub about: Vec<String>,
}

/// A fan's id and the name shown for it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CardFan {
    pub id: String,
    pub name: String,
    /// What its button says: "It may rest" on a card about this one alone, else with its name.
    pub button: String,
    /// When it is spoken of again although it may rest: "the processor stays at 92 °C or more for a minute".
    pub again: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Extra {
    pub text: String,
    pub page: &'static str,
    pub page_arg: Option<String>,
    pub button: &'static str,
}

/// The after-update result and, when the snapshot list is already loaded, the pre/post pair around the update.
#[derive(Clone, Debug, PartialEq)]
pub struct AfterFact {
    pub done: crate::updates::after::Done,
    /// (pre number, post number, description of the pre one)
    pub snapshot: Option<(u64, u64, String)>,
}

/// The most recent game session that ended within a day, and the alert levels for judging it.
#[derive(Clone, Debug, PartialEq)]
pub struct GameFact {
    pub record: crate::games::Record,
    /// The key the Games page knows this game by (the record's own key may be an older name of it).
    pub key: String,
    pub cpu_limit: Option<f64>,
    pub gpu_limit: Option<f64>,
    /// A game is fullscreen right now: nothing is shown until it is closed.
    pub open: bool,
}

/// What the Logs page saw today (kept when the window asked for it).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct LogFact {
    /// The most repeated error: where it came from, and how many times.
    pub repeated: Option<(String, u64)>,
    /// Services that failed, system first.
    pub failed: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BootFact {
    /// Start-up time without the disk-password wait.
    pub measured_ms: u64,
    pub slowest: Option<(String, u64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SnapFact {
    pub count: usize,
    /// What deleting every snapshot that is not kept or locked would free.
    pub freeable_bytes: u64,
}

/// The line to add (when the desktop's config format is known) for "Start with the PC".
#[derive(Clone, Debug, PartialEq)]
pub struct AutostartFact {
    pub line: Option<String>,
}

/// No start-up line for Lunaris was found anywhere (compositor, autostart folders, user services).
#[derive(Clone, Debug, PartialEq)]
pub struct StartLineFact {
    /// The line to add, when the desktop's config format is known.
    pub line: Option<String>,
    /// The config loads other files, which Lunaris does not read.
    pub includes_unread: bool,
}

/// Memory was under real pressure on several of the last seven days.
#[derive(Clone, Debug, PartialEq)]
pub struct PressureFact {
    pub days: u32,
    /// The programs holding the most swapped (compressed) memory right now, biggest first.
    pub top: Vec<String>,
}

/// Days of real pressure in the last week that make the card appear.
pub const PRESSURE_DAYS: u32 = 3;

/// The format of the Hyprland config that was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoFormat {
    Lua,
    Conf,
}

fn plain(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-+/@:,=".contains(c))
}

/// The program as one shell word: `~/...` for a plain path under the home folder, else absolute,
/// single-quoted when it holds anything the shell would read specially. None for a path with control characters.
fn exe_word(exe: &std::path::Path, home: &std::path::Path) -> Option<String> {
    let cleaned = crate::procs::clean_exe(exe);
    let clean = cleaned.to_string_lossy().into_owned();
    let clean = clean.as_str();
    if clean.chars().any(char::is_control) || !clean.starts_with('/') {
        return None;
    }
    if let Ok(rest) = std::path::Path::new(clean).strip_prefix(home) {
        let rest = rest.to_string_lossy();
        if plain(&rest) {
            return Some(format!("~/{rest}"));
        }
    }
    Some(if plain(clean) { clean.to_string() } else { format!("'{}'", clean.replace('\'', "'\\''")) })
}

/// The one line to add to the desktop's config, in that config's own format.
pub fn autostart_line(format: AutoFormat, exe: &std::path::Path, home: &std::path::Path) -> Option<String> {
    let word = exe_word(exe, home)?;
    Some(match format {
        AutoFormat::Lua => format!("hl.exec_cmd(\"{} --hidden\")", word.replace('\\', "\\\\").replace('"', "\\\"")),
        AutoFormat::Conf => format!("exec-once = {word} --hidden"),
    })
}

/// What a week of readings says (levels are `None` when that alert is switched off).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct HistoryFact {
    pub cpu_level: Option<f64>,
    pub cpu_hours: f32,
    pub cpu_last_s: Option<i64>,
    pub gpu_level: Option<f64>,
    pub gpu_hours: f32,
    pub gpu_last_s: Option<i64>,
    pub mem_hours: f32,
    pub mem_last_s: Option<i64>,
    pub covers_days: f32,
    pub cpu_typical: Option<f32>,
    pub cpu_baseline: Option<f32>,
}

/// Every field is `None` (or empty) when its source has nothing yet: the rule is then silent.
#[derive(Default)]
pub struct Facts<'a> {
    pub drives: Option<&'a [Drive]>,
    /// What Clean up's last preview said it can safely clear.
    pub cleanable: Option<u64>,
    pub verdicts: Option<&'a [DriveHealth]>,
    pub inventory: Option<&'a Inventory>,
    pub log: Option<&'a LogFact>,
    pub boot: Option<&'a BootFact>,
    pub failed_owner: Option<&'a [String]>,
    pub history: Option<&'a HistoryFact>,
    pub locked: Option<&'a [LockedView]>,
    pub snapshots: Option<&'a SnapFact>,
    pub autostart: Option<&'a AutostartFact>,
    pub start_line: Option<&'a StartLineFact>,
    pub pressure: Option<&'a PressureFact>,
    /// What the fans have been doing (None when no fan is readable).
    pub fans: Option<&'a fanwatch::FanFact>,
    /// Some alert is at its "not good" level (not just "worth a look").
    pub alert_alarm: bool,
    /// The older "worth a look" items (alerts, crashes, low batteries, leftovers).
    pub looks: &'a [Look],
    /// What the update check found (None until a check has worked).
    pub updates: Option<&'a crate::updates::UpdateFact>,
    /// The last after-update result.
    pub after: Option<&'a AfterFact>,
    /// The last game session (None when none ended in the last day).
    pub game: Option<&'a GameFact>,
    /// A game that runs clearly hotter than its own earlier sessions (version 5).
    pub game_hot: Option<&'a crate::games::summary::HotFact>,
    /// A game whose last session ran clearly slower than its earlier ones (version 5, stage 3).
    pub game_slow: Option<&'a crate::games::summary::SlowFact>,
    /// Today's crashes as (program, signal), from the Logs summary (None when the Logs page has not read them).
    pub crashes: Option<&'a [(String, String)]>,
    /// What the learned daily temperatures say (version 5); when it could judge, the older comparison stays silent.
    pub baseline: Option<&'a crate::tempbase::Fact>,
    /// Wireless devices projected to reach 10 per cent before tomorrow noon, this evening (version 5).
    pub battery: Option<&'a [crate::batterylog::Evening]>,
    // ---- Version 12: restart, settings files left by updates, firmware ----
    /// Parts that still wait for a restart.
    pub restart: Option<&'a crate::updates::restart::Need>,
    /// New versions' settings files waiting, when one of them asks for a look.
    pub settings_files: Option<usize>,
    /// Devices a firmware update waits for.
    pub firmware: Option<&'a [String]>,
    /// The files on the main drive were not checked for a month (see `scrub`).
    pub files_due: Option<&'a crate::scrub::Due>,
}

/// All the cards, in the order of the spec's table, minus what the owner hid. Which older lines
/// count as "already said" is worked out from the cards that are actually visible, so hiding
/// a card never makes the item behind it vanish.
pub fn cards(f: &Facts, hidden: &hide::Hidden, now_s: i64) -> Vec<Card> {
    let mut visible: Vec<Card> = [
        rules::drive_full(f),
        rules::cleanable(f),
        rules::drive_verdict(f),
        rules::file_errors(f),
        rules::files_check(f, now_s),
        rules::apps_unused(f, now_s),
        rules::log_errors(f),
        rules::slow_start(f),
        rules::service_failed(f),
        rules::hot_hour(f, now_s),
        rules::memory_hour(f, now_s),
        rules::memory_pressure(f),
        rules::temp_trend(f),
        rules::sensors_locked(f),
        rules::snapshots(f),
        rules::autostart(f),
        rules::start_line(f),
        rules::fan_stopped(f),
        rules::fan_loud(f),
        rules::updates_waiting(f, now_s),
        rules::after_update(f, now_s),
        rules::game_recap(f),
        rules::game_hotter(f),
        rules::game_slower(f),
        rules::crash_loop(f),
        rules::battery_evening(f),
        rules::restart_needed(f),
        rules::settings_files(f),
        rules::firmware_update(f),
    ]
    .into_iter()
    .flatten()
    .filter(|c| !hidden.hides(c, now_s))
    .collect();
    for c in &mut visible {
        c.help = fixit::guide_for(c.kind, f, now_s).is_some();
    }
    let looks: Vec<Card> = f.looks.iter().filter_map(|l| look_card(l, f, &visible)).filter(|c| !hidden.hides(c, now_s)).collect();
    visible.extend(looks);
    visible
}

/// One older "worth a look" line as a card; None when a visible card already speaks of that very item.
fn look_card(l: &Look, f: &Facts, visible: &[Card]) -> Option<Card> {
    let said = |kind: &str, item: &str| visible.iter().any(|c| c.kind == kind && c.covers.iter().any(|x| x == item));
    let (kind, why, severity): (&'static str, &str, u8) = match l.id.split(':').next().unwrap_or("") {
        "alert" => {
            if l.id.strip_prefix("alert:DiskFull:").is_some_and(|mount| said("drive_full", mount)) {
                return None;
            }
            let why = match l.id.strip_prefix("alert:LaptopBattery:") {
                Some(crate::lowbattery::ON_CHARGER) => "The computer switches off when it is empty. It is plugged in but not charging. The charger may be too weak.",
                Some(_) => "The computer switches off when it is empty. Plug in the charger.",
                None => "A reading is over its alert level. It may pass by itself.",
            };
            ("look_alert", why, if f.alert_alarm { 2 } else { 1 })
        }
        "crash" => ("look_crash", "A program stopped unexpectedly. The logs have the details.", 1),
        "battery" => ("look_battery", "A wireless device will stop working when its battery runs out.", 1),
        "leftovers" => {
            if visible.iter().any(|c| c.kind == "cleanable") {
                return None;
            }
            ("look_leftovers", "Clean up can clear these; you choose what goes.", 1)
        }
        "drive" => {
            if l.id.strip_prefix("drive:").is_some_and(|id| said("drive_verdict", id) || said("file_errors", id)) {
                return None;
            }
            ("look_drive", "Back up what matters to you; the Drives page has the details.", 1)
        }
        _ => ("look_other", "Lunaris noticed this.", 1),
    };
    let (page, arg, button): (&'static str, Option<&str>, &'static str) = match l.page.as_str() {
        "cleanup" => ("cleanup", None, "Open Clean up"),
        "problems" => ("problems", Some("tab=logs"), "Look in the logs"),
        "drives" => ("drives", None, "Open Drives"),
        _ => ("overview", None, "Open the Overview"),
    };
    Some(Card { kind, text: l.text.clone(), why: why.to_string(), page, page_arg: arg.map(str::to_string), button, copy: None, extra: None, can_hide_for_good: !hide::safety(kind), hide_days: (hide::not_now_s(kind, severity) / hide::DAY_S) as u32, severity, covers: Vec::new(), about: Vec::new(), help: false, fans: Vec::new() })
}

/// Cached facts older than this are treated as missing.
pub const MAX_AGE_S: i64 = 3600;
/// A week of readings changes every ten minutes; the facts from it are worked out at most this often.
const HISTORY_EVERY_S: i64 = 300;

/// The alert levels the history facts were worked out with, and the facts.
type HistoryNote = (Option<f64>, Option<f64>, Option<HistoryFact>);

struct Stamped<T> {
    at: i64,
    v: T,
}

impl<T> Stamped<T> {
    fn new(v: T, at: i64) -> Option<Stamped<T>> {
        Some(Stamped { at, v })
    }

    /// The value, unless it is older than `max_age` (or from the future).
    fn fresh(&self, now_s: i64, max_age: i64) -> Option<&T> {
        (self.at <= now_s && now_s - self.at <= max_age).then_some(&self.v)
    }
}

/// What the window's own pages learned when they last asked, kept so Advice can
/// use it without asking again (and without any command of its own). Every note
/// carries the time it was taken; one older than an hour counts as missing.
#[derive(Default)]
pub struct Seen {
    inner: Mutex<SeenInner>,
}

#[derive(Default)]
struct SeenInner {
    log: Option<Stamped<LogFact>>,
    /// Recent crashes as (program, signal), from the same Logs summary.
    crashes: Option<Stamped<Vec<(String, String)>>>,
    failed_user: Option<Stamped<Vec<String>>>,
    swap_top: Option<Stamped<Vec<String>>>,
    boot: Option<Stamped<BootFact>>,
    enabled_units: Option<Stamped<Vec<String>>>,
    honoured: Option<Stamped<bool>>,
    start_line: Option<Stamped<crate::startup::found::LineCheck>>,
    history: Option<Stamped<HistoryNote>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Seen {
    /// The Logs page's summary, only the day's (the rule speaks of errors "a day").
    pub fn note_logs(&self, range: crate::logs::Range, s: &crate::logs::Summary, now_s: i64) {
        if range != crate::logs::Range::Today || !s.readable {
            return;
        }
        let repeated = s.groups.iter().max_by_key(|g| g.count).map(|g| (g.source.clone(), g.count));
        let failed: Vec<String> = s.failed.iter().map(|u| u.name.clone()).collect();
        let user: Vec<String> = s.failed.iter().filter(|u| u.scope == "user").map(|u| u.name.clone()).collect();
        let mut g = lock(&self.inner);
        // What could not be looked at is not noted: an empty list here means "none" to everyone who reads it.
        g.log = s.failed_unread.is_empty().then(|| Stamped::new(LogFact { repeated, failed }, now_s)).flatten();
        g.crashes = s.crashes_known.then(|| Stamped::new(s.crashes.iter().map(|c| (c.program().to_string(), c.signal.clone())).collect(), now_s)).flatten();
        g.failed_user = (!s.failed_unread.contains(&"user")).then(|| Stamped::new(user, now_s)).flatten();
    }

    /// What the pages left behind that the health report may use: start-up, the Logs day summary and its crashes.
    /// Each is missing when the page was not opened this session (or not within the last hour).
    pub fn for_report(&self, now_s: i64) -> ReportNotes {
        let g = lock(&self.inner);
        (
            g.boot.as_ref().and_then(|x| x.fresh(now_s, MAX_AGE_S)).cloned(),
            g.log.as_ref().and_then(|x| x.fresh(now_s, MAX_AGE_S)).cloned(),
            g.crashes.as_ref().and_then(|x| x.fresh(now_s, MAX_AGE_S)).cloned(),
        )
    }

    /// The last look for a start-up line (kept five minutes; "Check again" always looks anew).
    pub fn start_line_cached(&self, now_s: i64) -> Option<crate::startup::found::LineCheck> {
        lock(&self.inner).start_line.as_ref().and_then(|x| x.fresh(now_s, HISTORY_EVERY_S)).cloned()
    }

    pub fn note_start_line(&self, c: &crate::startup::found::LineCheck, now_s: i64) {
        lock(&self.inner).start_line = Stamped::new(c.clone(), now_s);
    }

    /// The programs holding the most swapped memory, looked up at most every ten minutes (a scan of /proc).
    pub fn swap_top(&self, now_s: i64, look: impl FnOnce() -> Vec<String>) -> Vec<String> {
        if let Some(v) = lock(&self.inner).swap_top.as_ref().and_then(|x| x.fresh(now_s, 600)) {
            return v.clone();
        }
        // The lock is let go while /proc is read.
        let v = look();
        lock(&self.inner).swap_top = Stamped::new(v.clone(), now_s);
        v
    }

    /// Whether this desktop starts autostart entries, when the Startup page learned it within the hour.
    pub fn honoured(&self, now_s: i64) -> Option<bool> {
        lock(&self.inner).honoured.as_ref().and_then(|x| x.fresh(now_s, MAX_AGE_S)).copied()
    }

    /// The Startup page's info: the boot time, the services the owner has on, whether autostart works.
    pub fn note_startup(&self, i: &crate::startup::StartupInfo, now_s: i64) {
        let boot = i.boot.as_ref().and_then(|b| {
            let measured_ms = match (b.password_wait_likely, b.early_ms) {
                (true, Some(early)) => b.total_ms.saturating_sub(early),
                _ => b.total_ms,
            };
            let user = i.services.iter().filter_map(|s| s.cost_ms.map(|c| (s.label.clone(), c)));
            let system = i.system.iter().filter_map(|s| s.cost_ms.map(|c| (s.name.clone(), c)));
            Stamped::new(BootFact { measured_ms, slowest: user.chain(system).max_by_key(|x| x.1) }, now_s)
        });
        let enabled: Vec<String> = i.services.iter().filter(|s| s.enabled).flat_map(|s| s.units.iter().cloned()).collect();
        let mut g = lock(&self.inner);
        g.boot = boot;
        g.enabled_units = Stamped::new(enabled, now_s);
        g.honoured = Stamped::new(i.autostart.honoured, now_s);
    }
}

/// Everything gathered, owning its data; `facts()` lends it to the rules.
#[derive(Default)]
pub struct Gathered {
    pub drives: Option<Vec<Drive>>,
    pub cleanable: Option<u64>,
    pub verdicts: Option<Vec<DriveHealth>>,
    pub inventory: Option<Inventory>,
    pub log: Option<LogFact>,
    pub boot: Option<BootFact>,
    pub failed_owner: Option<Vec<String>>,
    pub history: Option<HistoryFact>,
    pub locked: Option<Vec<LockedView>>,
    pub snapshots: Option<SnapFact>,
    pub autostart: Option<AutostartFact>,
    pub start_line: Option<StartLineFact>,
    pub pressure: Option<PressureFact>,
    pub fans: Option<fanwatch::FanFact>,
    pub alert_alarm: bool,
    pub looks: Vec<Look>,
    pub updates: Option<crate::updates::UpdateFact>,
    pub after: Option<AfterFact>,
    pub game: Option<GameFact>,
    /// Version 5, stage 2: facts worked out from the games' year of summaries.
    pub game_hot: Option<crate::games::summary::HotFact>,
    pub game_slow: Option<crate::games::summary::SlowFact>,
    pub crashes: Option<Vec<(String, String)>>,
    pub baseline: Option<crate::tempbase::Fact>,
    pub battery: Option<Vec<crate::batterylog::Evening>>,
    // ---- Version 12: restart, settings files, firmware ----
    pub restart: Option<crate::updates::restart::Need>,
    pub settings_files: Option<usize>,
    pub firmware: Option<Vec<String>>,
    pub files_due: Option<crate::scrub::Due>,
}

impl Gathered {
    pub fn facts(&self) -> Facts<'_> {
        Facts {
            drives: self.drives.as_deref(),
            cleanable: self.cleanable,
            verdicts: self.verdicts.as_deref(),
            inventory: self.inventory.as_ref(),
            log: self.log.as_ref(),
            boot: self.boot.as_ref(),
            failed_owner: self.failed_owner.as_deref(),
            history: self.history.as_ref(),
            locked: self.locked.as_deref(),
            snapshots: self.snapshots.as_ref(),
            autostart: self.autostart.as_ref(),
            start_line: self.start_line.as_ref(),
            pressure: self.pressure.as_ref(),
            fans: self.fans.as_ref(),
            alert_alarm: self.alert_alarm,
            looks: &self.looks,
            updates: self.updates.as_ref(),
            after: self.after.as_ref(),
            game: self.game.as_ref(),
            game_hot: self.game_hot.as_ref(),
            files_due: self.files_due.as_ref(),
            game_slow: self.game_slow.as_ref(),
            crashes: self.crashes.as_deref(),
            baseline: self.baseline.as_ref(),
            battery: self.battery.as_deref(),
            restart: self.restart.as_ref(),
            settings_files: self.settings_files,
            firmware: self.firmware.as_deref(),
        }
    }
}

/// The places Advice reads from; each may be missing.
pub struct Sources<'a> {
    pub sample: Option<Sample>,
    pub config: &'a Config,
    pub verdicts: Vec<DriveHealth>,
    pub apps: Option<&'a AppsCache>,
    /// The live "last seen running" notes (they are newer than the cached list's rows).
    pub app_seen: std::collections::BTreeMap<String, i64>,
    pub history: Option<&'a History>,
    pub snapshots: Option<crate::snapshots::ListingView>,
    pub seen: Option<&'a Seen>,
    /// What Clean up can safely clear: the hourly measure (kept up to date by every preview and clean-up).
    pub cleanable: Option<u64>,
    /// Whether the "Start with the PC" file exists, the program's own path, the home folder and the desktop config's format.
    pub autostart_on: bool,
    pub exe: Option<std::path::PathBuf>,
    pub home: std::path::PathBuf,
    pub format: Option<AutoFormat>,
    /// What the look for a start-up line found (None when it was not made).
    pub start_line: Option<crate::startup::found::LineCheck>,
    /// Days of real memory pressure in the last week, and the programs holding the most swapped memory.
    pub pressure_days: u32,
    pub swap_top: Vec<String>,
    /// The fan tracker's conclusions (None when there is no tracker or no fan is readable).
    pub fans: Option<fanwatch::FanFact>,
    pub alert_alarm: bool,
    pub looks: Vec<Look>,
    pub updates: Option<crate::updates::UpdateFact>,
    /// The last after-update result (from the state file).
    pub after: Option<crate::updates::after::Done>,
    pub game: Option<GameFact>,
}

fn last_above(points: &[Point], m: Metric, level: f32) -> Option<i64> {
    points.iter().rev().find(|p| p.v[m.index()].is_some_and(|x| x.0 > level)).map(|p| p.t_s)
}

fn history_fact(h: &History, levels: (Option<f64>, Option<f64>), now_s: i64) -> Option<HistoryFact> {
    let points = h.range(Span::Week);
    if points.is_empty() {
        return None;
    }
    let since = now_s - WEEK_SECS;
    let (cpu_level, gpu_level) = levels;
    let above = |m: Metric, l: Option<f64>| match l {
        Some(l) => (summary::hours_above(&points, m, l as f32, since), last_above(&points, m, l as f32)),
        None => (0.0, None),
    };
    let (cpu_hours, cpu_last_s) = above(Metric::CpuTemp, cpu_level);
    let (gpu_hours, gpu_last_s) = above(Metric::GpuTemp, gpu_level);
    let (mem_hours, mem_last_s) = above(Metric::MemUsed, Some(rules::MEMORY_PCT as f64));
    Some(HistoryFact {
        cpu_level,
        cpu_hours,
        cpu_last_s,
        gpu_level,
        gpu_hours,
        gpu_last_s,
        mem_hours,
        mem_last_s,
        covers_days: summary::covers_days(&points),
        cpu_typical: summary::typical(&points, Metric::CpuTemp, since, now_s),
        cpu_baseline: h.baseline().and_then(|b| b.cpu_temp),
    })
}

/// Reads only memory and cheap files; takes no `Runner`, so it cannot run a command.
pub fn gather(src: Sources, now_s: i64) -> Gathered {
    let mut g = Gathered { game: src.game, fans: src.fans, looks: src.looks, updates: src.updates, alert_alarm: src.alert_alarm, cleanable: src.cleanable, ..Default::default() };
    if let Some(c) = src.start_line.filter(|c| c.found.is_none()) {
        let line = src.exe.as_deref().zip(src.format).and_then(|(exe, fmt)| autostart_line(fmt, exe, &src.home));
        g.start_line = Some(StartLineFact { line, includes_unread: c.includes_unread });
    }
    if src.pressure_days >= PRESSURE_DAYS {
        g.pressure = Some(PressureFact { days: src.pressure_days, top: src.swap_top });
    }
    g.drives = src.sample.as_ref().map(|s| s.drives.clone());
    g.locked = src.sample.as_ref().map(|s| s.locked.clone());
    g.verdicts = (!src.verdicts.is_empty()).then_some(src.verdicts);
    g.inventory = src.apps.and_then(|a| a.get()).filter(|i| i.read_at <= now_s && now_s - i.read_at <= crate::apps::lastused::REFRESH_EVERY_S).map(|mut i| {
        for a in &mut i.apps {
            let newer = crate::apps::lastused::believable(src.app_seen.get(&a.id).copied(), now_s);
            let at = match a.last_used {
                LastUsed::At(t) => Some(t),
                LastUsed::NotSeenSince(_) => None,
                LastUsed::RunningNow => continue,
            };
            if let Some(n) = newer.filter(|n| at.is_none_or(|t| *n > t)) {
                a.last_used = LastUsed::At(n);
            }
        }
        i
    });
    if let Some(h) = src.history {
        let level = |t: &crate::config::Threshold| t.enabled.then_some(t.notice);
        let levels = (level(&src.config.alerts.cpu_temp), level(&src.config.alerts.gpu_temp));
        let cached = src.seen.and_then(|s| lock(&s.inner).history.as_ref().and_then(|c| c.fresh(now_s, HISTORY_EVERY_S).filter(|c| c.0 == levels.0 && c.1 == levels.1).cloned()));
        g.history = match cached {
            Some((_, _, fact)) => fact,
            None => {
                let fact = history_fact(h, levels, now_s);
                if let Some(s) = src.seen {
                    lock(&s.inner).history = Stamped::new((levels.0, levels.1, fact.clone()), now_s);
                }
                fact
            }
        };
    }
    g.after = src.after.map(|done| AfterFact { snapshot: src.snapshots.as_ref().and_then(|l| crate::updates::after::bracketing_pair(&l.snaps, done.tx_s)), done });
    g.snapshots = src.snapshots.map(|l| SnapFact { count: l.snaps.len(), freeable_bytes: l.snaps.iter().filter(|s| !s.kept && !s.locked).filter_map(|s| s.used_bytes).sum() });
    if let Some(seen) = src.seen {
        let s = lock(&seen.inner);
        g.log = s.log.as_ref().and_then(|x| x.fresh(now_s, MAX_AGE_S)).cloned();
        g.boot = s.boot.as_ref().and_then(|x| x.fresh(now_s, MAX_AGE_S)).cloned();
        g.crashes = s.crashes.as_ref().and_then(|x| x.fresh(now_s, MAX_AGE_S)).cloned();
        let failed = s.failed_user.as_ref().and_then(|x| x.fresh(now_s, MAX_AGE_S));
        let enabled = s.enabled_units.as_ref().and_then(|x| x.fresh(now_s, MAX_AGE_S));
        if let (Some(failed), Some(enabled)) = (failed, enabled) {
            g.failed_owner = Some(failed.iter().filter(|n| enabled.contains(n)).cloned().collect());
        }
        let honoured = s.honoured.as_ref().and_then(|x| x.fresh(now_s, MAX_AGE_S));
        if src.autostart_on && honoured == Some(&false) {
            let line = src.exe.as_deref().zip(src.format).and_then(|(exe, fmt)| autostart_line(fmt, exe, &src.home));
            g.autostart = Some(AutostartFact { line });
        }
    }
    g
}

/// The hidden kinds for Settings.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct HiddenView {
    pub kind: String,
    pub label: String,
    pub until: i64,
}

pub fn hidden_list(hidden: &hide::Hidden, now_s: i64) -> Vec<HiddenView> {
    hide::KINDS.iter().filter(|(k, _)| hidden.until.get(*k).is_some_and(|u| *u > now_s)).map(|(k, l)| HiddenView { kind: (*k).to_string(), label: (*l).to_string(), until: hidden.until[*k] }).collect()
}

/// In the list of hidden suggestions a fan that may stand still has this and its id for a kind.
const FAN_KIND: &str = "fan:";
const FANS_KEPT: usize = 64;

/// The fans that may stand still, as rows for the same list.
pub fn quiet_fans(st: &crate::config::State) -> Vec<HiddenView> {
    st.fans_left_alone.iter().map(|(id, name)| HiddenView { kind: format!("{FAN_KIND}{id}"), label: format!("The fan \"{name}\" standing still"), until: hide::FOR_GOOD }).collect()
}

/// "It may rest": Lunaris no longer speaks of this one fan. Every other fan is still watched.
pub fn leave_fan_alone(st: &mut crate::config::State, id: &str, name: Option<String>) -> Result<(), String> {
    let name = name.ok_or("That fan is not known.")?;
    // One whose id held for an earlier start only is never read again.
    let start = |id: &str| id.split_once(crate::sample::hwmon::ONLY_NOW).map(|(_, s)| s.split([' ', '/']).next().unwrap_or_default().to_string());
    if let Some(now) = start(id) {
        st.fans_left_alone.retain(|k, _| start(k).is_none_or(|then| then == now));
    }
    if st.fans_left_alone.len() >= FANS_KEPT && !st.fans_left_alone.contains_key(id) {
        return Err("Too many fans are hidden already. Bring one back in Settings first.".into());
    }
    st.fans_left_alone.insert(id.to_string(), crate::apps::clean_text(&name, 60));
    Ok(())
}

/// Brings a hidden kind back, or (for a kind that names a fan) watches that fan again.
pub fn show_again(shared: &crate::hub::Shared, kind: &str, now_s: i64) {
    let Some(id) = kind.strip_prefix(FAN_KIND) else { return change_hidden(shared, |h, _| h.show_again(kind), now_s) };
    if lock(&shared.state).fans_left_alone.remove(id).is_some() {
        shared.persist_state();
    }
}

/// Runs `f` on the saved hidden kinds (after dropping what expired), and saves them when anything changed.
pub fn change_hidden<R>(shared: &crate::hub::Shared, f: impl FnOnce(&mut hide::Hidden, i64) -> R, now_s: i64) -> R {
    let (out, changed) = {
        let mut st = lock(&shared.state);
        let before = hide::Hidden::from_state(&st);
        let mut h = before.clone();
        h.prune(now_s);
        let out = f(&mut h, now_s);
        h.write_to(&mut st);
        (out, h != before)
    };
    if changed {
        shared.persist_state();
    }
    out
}

/// The notes the health report reads: start-up, the Logs day summary, and recent crashes as (program, signal).
pub type ReportNotes = (Option<BootFact>, Option<LogFact>, Option<Vec<(String, String)>>);

/// What the state file and the alert hub contribute. Each lock is taken and let go
/// in its own statement: the hub locks the same state again, so a guard that lived
/// across both calls would freeze the whole app.
pub(crate) fn hub_parts(shared: &crate::hub::Shared, hub: Option<&crate::hub::AlertHub>) -> (std::collections::BTreeMap<String, i64>, bool, Vec<crate::notify::Look>) {
    let app_seen = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        st.app_last_seen.clone()
    };
    let alert_alarm = hub.is_some_and(|h| h.active().iter().any(|a| a.level == crate::alerts::Level::Alarm));
    let looks = hub.map(|h| h.worth_a_look()).unwrap_or_default();
    (app_seen, alert_alarm, looks)
}

/// The format of the Hyprland config that was found (the Lua one wins), or None.
pub fn detect_format(paths: &crate::paths::Paths) -> Option<AutoFormat> {
    let config_base = paths.autostart_dir.parent().map(std::path::Path::to_path_buf).unwrap_or_else(|| paths.home.join(".config"));
    crate::startup::hypr::find_config(&config_base).map(|f| if f.extension().is_some_and(|e| e == "lua") { AutoFormat::Lua } else { AutoFormat::Conf })
}

pub(crate) fn gather_now(app: &tauri::AppHandle, shared: &crate::hub::Shared, now_s: i64) -> Gathered {
    use std::sync::Arc;
    use tauri::Manager;
    let mut cfg = shared.config.read().unwrap_or_else(|e| e.into_inner()).clone();
    let sample = app.try_state::<Arc<crate::sampler::Sampler>>().and_then(|s| s.latest());
    cfg.alerts = crate::heat::in_use_now(&shared.heat, sample.as_ref(), &cfg.alerts);
    let apps = app.try_state::<Arc<AppsCache>>();
    let history = app.try_state::<Arc<History>>();
    let seen = app.try_state::<Arc<Seen>>();
    let hub = app.try_state::<Arc<crate::hub::AlertHub>>();
    let format = detect_format(&shared.paths);
    let (app_seen, alert_alarm, looks) = hub_parts(shared, hub.as_deref().map(|h| &**h));
    // Copied out in a block of its own: the state lock is let go before anything below can ask the hub.
    let after = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        st.after_result.clone()
    };
    let quiet = lock(&shared.state).fans_left_alone.clone();
    let src = Sources {
        sample,
        config: &cfg,
        verdicts: app.try_state::<Arc<crate::health::Reader>>().map(|r| r.latest()).unwrap_or_default(),
        apps: apps.as_deref().map(|a| &**a),
        app_seen,
        history: history.as_deref().map(|h| &**h),
        snapshots: app.try_state::<Arc<crate::snapshots::SnapStore>>().and_then(|s| crate::snapshots::cached(&s)),
        seen: seen.as_deref().map(|s| &**s),
        cleanable: app.try_state::<Arc<crate::clean::PreviewStore>>().map(|s| s.leftovers_counter().load(std::sync::atomic::Ordering::Relaxed)),
        autostart_on: crate::tray::autostart_enabled(&shared.paths),
        start_line: seen.as_deref().map(|s| s.start_line_cached(now_s).unwrap_or_else(|| {
            let c = crate::startup::found::check_real(&shared.paths, s.honoured(now_s));
            s.note_start_line(&c, now_s);
            c
        })),
        pressure_days: history.as_deref().map_or(0, |h| summary::pressure_days(&h.range(Span::Week), now_s, 7)),
        swap_top: Vec::new(),
        exe: crate::paths::own_program(),
        home: shared.paths.home.clone(),
        format,
        fans: app.try_state::<Arc<fanwatch::FanWatch>>().map(|w| w.fact(now_s).without(&w.still_meant(quiet))),
        alert_alarm,
        looks,
        updates: app.try_state::<Arc<crate::updates::Updates>>().and_then(|u| u.fact(now_s)),
        game: app.try_state::<Arc<crate::games::Games>>().and_then(|g| g.latest_within_a_day(now_s).map(|record| GameFact { key: g.canon_key(&record.key, &record.name, record.start_s), record, cpu_limit: cfg.alerts.cpu_temp.enabled.then_some(cfg.alerts.cpu_temp.notice), gpu_limit: cfg.alerts.gpu_temp.enabled.then_some(cfg.alerts.gpu_temp.notice), open: g.is_open() })),
        after,
    };
    let mut src = src;
    if src.pressure_days >= PRESSURE_DAYS {
        // Only when the card could show, and then at most every ten minutes.
        let look = || crate::sample::swap::top_swapped(std::path::Path::new("/proc"), unsafe { libc::getuid() }, 3, crate::procs::Names::real()).programs.into_iter().map(|p| p.name).collect();
        src.swap_top = seen.as_deref().map_or_else(look, |s| s.swap_top(now_s, look));
    }
    let mut g = gather(src, now_s);
    // Version 5, stage 2 facts: all from memory (the games' summaries), none from a command.
    if let Some(games) = app.try_state::<Arc<crate::games::Games>>() {
        if !games.is_open() {
            let lines = games.summaries();
            g.game_hot = crate::games::summary::hot_fact(&lines, now_s);
            g.game_slow = crate::games::summary::slow_fact(&lines, now_s);
        }
    }
    g.baseline = app.try_state::<Arc<crate::tempbase::TempBase>>().map(|t| t.fact(now_s));
    g.battery = app.try_state::<Arc<crate::batterylog::BatteryLog>>().map(|b| b.evening(now_s)).filter(|v| !v.is_empty());
    // ---- Version 12: from cheap files and from the last looks; no command is run here ----
    g.restart = app.try_state::<Arc<crate::updates::restart::RestartWatch>>().and_then(|w| w.need(now_s));
    g.settings_files = app.try_state::<Arc<crate::updates::leftfiles::LeftFiles>>().and_then(|l| l.waiting());
    g.firmware = app.try_state::<Arc<crate::updates::firmware::Firmware>>().map(|f| f.waiting(now_s)).filter(|v| !v.is_empty());
    let installed_at = shared.state.lock().unwrap_or_else(|e| e.into_inner()).installed_at;
    g.files_due = app.try_state::<Arc<crate::scrub::Checks>>().and_then(|c| c.due(installed_at, now_s));
    g
}

/// The cards right now, from whatever the app already holds (anything missing is left out).
pub fn current(app: &tauri::AppHandle) -> Vec<Card> {
    use std::sync::Arc;
    use tauri::Manager;
    let Some(shared) = app.try_state::<Arc<crate::hub::Shared>>() else { return Vec::new() };
    let now_s = crate::now_s();
    let hidden = change_hidden(&shared, |h, _| h.clone(), now_s);
    let gathered = gather_now(app, &shared, now_s);
    cards(&gathered.facts(), &hidden, now_s)
}

/// Hides one kind. How bad the card is right now is recorded, so it comes back at once if it gets worse.
/// `fan` with `for_good`: that one fan may stand still from now on; the kind itself stays. `about`: what the card spoke
/// of in the window, which can be a moment old.
pub fn hide_now(app: &tauri::AppHandle, kind: &str, for_good: bool, fan: Option<&str>, about: Vec<String>) -> Result<(), String> {
    use std::sync::Arc;
    use tauri::Manager;
    let shared = app.try_state::<Arc<crate::hub::Shared>>().ok_or("Lunaris is not ready yet.")?;
    let now_s = crate::now_s();
    if let Some(id) = fan.filter(|_| for_good && kind == "fan_stopped") {
        let watch = app.try_state::<Arc<fanwatch::FanWatch>>();
        let name = watch.as_ref().and_then(|w| w.name_of(id));
        leave_fan_alone(&mut lock(&shared.state), id, name)?;
        // Unplugged or resting by now: that it always turned is over.
        if let Some(w) = watch {
            w.leave(id);
        }
        shared.persist_state();
        return Ok(());
    }
    let gathered = gather_now(app, &shared, now_s);
    let level = cards(&gathered.facts(), &hide::Hidden::default(), now_s).iter().filter(|c| c.kind == kind).map(|c| c.severity).max().unwrap_or(1);
    change_hidden(&shared, |h, now| h.hide(kind, for_good, now, level).map(|()| h.spoke_of(kind, about)), now_s)
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
