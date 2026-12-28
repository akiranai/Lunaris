use crate::paths::Paths;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Threshold {
    pub enabled: bool,
    pub notice: f64,
    pub alarm: f64,
    pub hold_secs: u64,
    /// The owner chose this number, also when it is the one Lunaris came with (heat levels follow the part otherwise, see
    /// `heat`). Left out of the file when false.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub own_notice: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub own_alarm: bool,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(from = "PartialAlerts")]
pub struct AlertConfig {
    pub disk: Threshold,
    pub cpu_temp: Threshold,
    pub gpu_temp: Threshold,
    pub drive_temp: Threshold,
    pub memory: Threshold,
    pub crash_enabled: bool,
    /// The laptop battery at 15 and at 5 per cent (see `lowbattery`).
    pub battery_enabled: bool,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Config {
    pub alerts: AlertConfig,
    pub sounds_enabled: bool,
    pub sound_volume: f32,
    #[serde(serialize_with = "crate::paths::lossy_paths")]
    pub protected_paths: Vec<PathBuf>,
    pub ignored_log_keys: Vec<String>,
    /// "Reduce motion" in Settings: `None` follows the system's own preference; a saved choice wins.
    pub reduce_motion: Option<bool>,
    /// Settings → Look and motion → Sky. A name this version does not know reads as the default.
    #[serde(deserialize_with = "lenient")]
    pub sky_style: SkyStyle,
    /// The owner picked that sky. Every file names a sky, picked or not: first that was the aurora, then the lake. One of
    /// the two without this mark is the default of then, no choice, and gives way to the glass (`settled`). Set by
    /// `commands::keep_window_owned`, left out of the file when false.
    #[serde(deserialize_with = "lenient", skip_serializing_if = "std::ops::Not::not")]
    pub sky_chosen: bool,
    /// "Follow the time of day": the sky's tint follows the local clock (dawn, day, dusk, night).
    #[serde(deserialize_with = "lenient_true")]
    pub sky_follows_time: bool,
    /// "Keep the sky moving when Lunaris is in the background": while the window shows but another
    /// window has the focus the sky keeps moving (on) or holds still where it is (off).
    #[serde(deserialize_with = "lenient_true")]
    pub sky_background_motion: bool,
    /// "Ask wireless headsets for their battery": with HeadsetControl, when that is installed.
    #[serde(deserialize_with = "lenient_true")]
    pub ask_headsets: bool,
    /// What the mini window shows. Changed only from the mini window's own menu (`set_mini_view`).
    #[serde(deserialize_with = "lenient")]
    pub mini_view: MiniView,
    /// Without a tray: closing the window keeps Lunaris running (true) or quits it (false). `None` until the owner
    /// has answered the question the first such closing asks. Changed only through `commands_quit`.
    #[serde(deserialize_with = "lenient")]
    pub close_keeps_running: Option<bool>,
    /// Settings → Quiet hours.
    #[serde(deserialize_with = "lenient")]
    pub quiet: crate::quiet::Quiet,
}

/// The mini window's two looks.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum MiniView {
    /// Four small dials (processor, graphics card, memory, main drive).
    #[default]
    Dials,
    /// One moon lit as far as the processor is busy, the hottest part's temperature under it.
    Moon,
}

impl MiniView {
    pub fn from_name(name: &str) -> Option<MiniView> {
        match name {
            "dials" => Some(MiniView::Dials),
            "moon" => Some(MiniView::Moon),
            _ => None,
        }
    }
}

/// The sky behind the pages: one renderer, its layers switched by this.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum SkyStyle {
    /// The window is one pane of dark glass (renderer/js/glass): the desktop comes through it, blurred if the desktop blurs,
    /// and behind it a northern light that stands higher the busier the computer is.
    #[default]
    Glass,
    /// A painted lake at night (renderer/js/lake): blossoms before the moon, hills, water lilies.
    Lake,
    /// Ribbons of aurora, twinkling stars, the odd shooting star (the look of versions 4 to 13).
    Aurora,
    /// No ribbons, more stars, the odd shooting star.
    Stars,
    /// Two still colour clouds; the stars twinkle and nothing else moves.
    Nebula,
    /// One frame and no loop at all.
    Still,
}

/// A value that cannot be read (an unknown name from a newer version, a hand edit) becomes the
/// default instead of making the whole settings file unreadable.
pub(crate) fn lenient<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let v = serde_json::Value::deserialize(d)?;
    Ok(T::deserialize(v).unwrap_or_default())
}

/// The same for a switch that is on by default: anything but true or false is "on".
fn lenient_true<'de, D>(d: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = serde_json::Value::deserialize(d)?;
    Ok(v.as_bool().unwrap_or(true))
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(default)]
pub struct State {
    pub installed_at: i64,
    pub last_shown: i64,
    pub announced_crashes: Vec<String>,
    /// Crashes up to this time (seconds since 1970) count as announced, also when their ids are forgotten; 0 = none.
    pub crashes_told_to: i64,
    /// Whether the crashes that the version before this one remembered were looked through.
    pub crashes_taken_over: bool,
    pub mute_until: i64,
    /// When the laptop battery was last told to be low and to be nearly empty (seconds since 1970); 0 = not since it
    /// was last charged (see `lowbattery`).
    pub laptop_battery_told: [i64; 2],
    /// Set when `config.json` could not be used; kept across restarts until the owner clears it in Settings.
    pub settings_trouble: Option<String>,
    /// The last health verdict seen for each drive (by its short id): "healthy", "watch" or "replace".
    pub drive_verdicts: std::collections::BTreeMap<String, String>,
    /// What is remembered of the file systems' own error counters, by a salted hash of each (see `health::fscount`).
    pub fs_counts: std::collections::BTreeMap<String, crate::health::fscount::Remembered>,
    /// When Lunaris began to count free space as `df` does (what the owner can use); 0 before the first run that does,
    /// also after an older version ran, which drops this (see `Shared::space_since`).
    pub space_since: i64,
    /// Random, made once per install: drive ids are hashed with it so they cannot be tried back to a serial.
    pub install_salt: String,
    /// Units that Lunaris switched off (up to 0.1 only numbered copies like `example-runner@a1.service`): one that
    /// came with a package leaves no link behind, so this is how it stays in the list as "off". At most 64, strict names only.
    pub startup_off_instances: Vec<String>,
    /// The action log was looked through once for services that a version up to 0.1 switched off.
    pub startup_log_read: bool,
    /// Sensor drivers (module names) that were tried on this PC and showed nothing: not offered again on the Overview.
    pub sensor_drivers_tried: Vec<String>,
    /// The last time Lunaris saw each app's program running (row id → seconds). At most 2,000 entries.
    pub app_last_seen: std::collections::BTreeMap<String, i64>,
    /// Advice kinds the owner hid: kind → the time (seconds since 1970) it shows again; `i64::MAX` = for good.
    pub advice_hidden: std::collections::BTreeMap<String, i64>,
    /// How bad each hidden card was when it was hidden (1 usual, 2 worse); a worse card shows again at once.
    pub advice_hidden_level: std::collections::BTreeMap<String, u8>,
    /// What a hidden card spoke of (kind → ids, the fans that stood still); one that speaks of another shows again at once.
    pub advice_hidden_about: std::collections::BTreeMap<String, Vec<String>>,
    /// Fans the owner said may stand still, by chip and number, with the name they were shown under. At most 64.
    pub fans_left_alone: std::collections::BTreeMap<String, String>,
    /// The time of the newest package upgrade Lunaris has noted (for the after-update check); 0 before the first look.
    pub pkg_noted_tx: i64,
    /// An update whose after-update check has not been made yet.
    pub after_pending: Option<crate::updates::after::Pending>,
    /// The last after-update result (it is an Advice card for three days).
    pub after_result: Option<crate::updates::after::Done>,
    /// What waited for the quiet hours to end and is not yet summed up (see `quiet`).
    #[serde(deserialize_with = "lenient")]
    pub quiet_held: crate::quiet::Waiting,
    /// News of a failing drive that has not appeared yet. At most 20.
    #[serde(deserialize_with = "lenient")]
    pub drive_untold: Vec<crate::quiet::DriveNews>,

    // ---- Version 13: what was told, so that a restart repeats nothing (an older version drops all of it) ----
    /// What comes at most once a day, by a salted hash of each thing (see `told`). At most 200.
    #[serde(deserialize_with = "lenient")]
    pub told_lately: crate::told::Told,
    /// The heat that was told in the last hours, by a salted hash of each part.
    #[serde(deserialize_with = "lenient")]
    pub heat_told: std::collections::BTreeMap<String, crate::alerts::Kept>,
    /// The clock when these were last saved, to notice one that was changed since.
    #[serde(deserialize_with = "lenient")]
    pub told_clock: crate::told::Clock,
    /// Messages after an update that have not appeared yet. At most 5.
    #[serde(deserialize_with = "lenient")]
    pub notices_untold: Vec<crate::quiet::Notice>,
    /// The programs whose crashes were told lately (see `crashes::Lately`). At most 200.
    #[serde(deserialize_with = "lenient")]
    pub crashes_lately: std::collections::BTreeMap<String, (i64, i64)>,
    /// What is wrong with each drive of `drive_verdicts` that is not healthy, in the words of `verdict::troubles`.
    #[serde(deserialize_with = "lenient")]
    pub drive_troubles: std::collections::BTreeMap<String, Vec<String>>,
}

/// The longest mute on offer (the tray and Quick jump mute for an hour).
pub const LONGEST_MUTE_S: i64 = 3600;

impl State {
    /// When the mute ends, if alerts are muted at `now_s`. An end further ahead than any mute on offer comes from a
    /// clock that was set back (or a damaged file) and does not count.
    pub fn muted_until(&self, now_s: i64) -> Option<i64> {
        Some(self.mute_until).filter(|&u| now_s < u && u.saturating_sub(now_s) <= LONGEST_MUTE_S)
    }
}

/// Threshold as found in a file: any field may be missing.
#[derive(Deserialize, Default)]
#[serde(default)]
struct PartialThreshold {
    enabled: Option<bool>,
    notice: Option<f64>,
    alarm: Option<f64>,
    hold_secs: Option<u64>,
    own_notice: Option<bool>,
    own_alarm: Option<bool>,
}

impl PartialThreshold {
    /// Fill the gaps from that metric's own default.
    fn over(self, d: Threshold) -> Threshold {
        Threshold {
            enabled: self.enabled.unwrap_or(d.enabled),
            notice: self.notice.unwrap_or(d.notice),
            alarm: self.alarm.unwrap_or(d.alarm),
            hold_secs: self.hold_secs.unwrap_or(d.hold_secs),
            own_notice: self.own_notice.unwrap_or(d.own_notice),
            own_alarm: self.own_alarm.unwrap_or(d.own_alarm),
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct PartialAlerts {
    disk: PartialThreshold,
    cpu_temp: PartialThreshold,
    gpu_temp: PartialThreshold,
    drive_temp: PartialThreshold,
    memory: PartialThreshold,
    crash_enabled: Option<bool>,
    battery_enabled: Option<bool>,
}

impl From<PartialAlerts> for AlertConfig {
    fn from(p: PartialAlerts) -> Self {
        let d = AlertConfig::default();
        AlertConfig {
            disk: p.disk.over(d.disk),
            cpu_temp: p.cpu_temp.over(d.cpu_temp),
            gpu_temp: p.gpu_temp.over(d.gpu_temp),
            drive_temp: p.drive_temp.over(d.drive_temp),
            memory: p.memory.over(d.memory),
            crash_enabled: p.crash_enabled.unwrap_or(d.crash_enabled),
            battery_enabled: p.battery_enabled.unwrap_or(d.battery_enabled),
        }
    }
}

fn th(notice: f64, alarm: f64, hold_secs: u64) -> Threshold {
    Threshold { enabled: true, notice, alarm, hold_secs, own_notice: false, own_alarm: false }
}

impl Default for Threshold {
    fn default() -> Self {
        th(90.0, 98.0, 0)
    }
}

impl Default for AlertConfig {
    fn default() -> Self {
        AlertConfig {
            disk: th(90.0, 98.0, 0),
            cpu_temp: th(85.0, 95.0, 30),
            gpu_temp: th(80.0, 90.0, 30),
            drive_temp: th(70.0, 80.0, 30),
            memory: th(90.0, 97.0, 60),
            crash_enabled: true,
            battery_enabled: true,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            alerts: AlertConfig::default(),
            sounds_enabled: true,
            sound_volume: 0.6,
            protected_paths: Vec::new(),
            ignored_log_keys: Vec::new(),
            reduce_motion: None,
            sky_style: SkyStyle::Glass,
            sky_chosen: false,
            sky_follows_time: true,
            sky_background_motion: true,
            ask_headsets: true,
            mini_view: MiniView::Dials,
            close_keeps_running: None,
            quiet: Default::default(),
        }
    }
}

/// Files whose last read failed for a reason other than "not found" (for
/// example permission denied). The real file may hold the owner's settings, so
/// saving defaults over it is refused until a later read succeeds.
fn unreadable() -> &'static std::sync::Mutex<std::collections::HashSet<PathBuf>> {
    static SET: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> =
        std::sync::OnceLock::new();
    SET.get_or_init(Default::default)
}

fn set_unreadable(path: &Path, on: bool) {
    let mut set = unreadable().lock().unwrap_or_else(|e| e.into_inner());
    if on {
        set.insert(path.to_path_buf());
    } else {
        set.remove(path);
    }
}

/// Shown on Settings, Storage and Clean up while the owner's own protected
/// folders may be missing because `config.json` could not be used.
pub const SETTINGS_TROUBLE: &str = "Your settings file could not be read, so your own protected folders are not loaded. Open Settings to check them, then press \"Settings are fine\".";

fn load_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    load_json_checked(path).0
}

/// The value, and whether the file was there but could not be used (unreadable,
/// or damaged and set aside as `.bad`). A file that is simply missing is not trouble.
fn load_json_checked<T: serde::de::DeserializeOwned + Default>(path: &Path) -> (T, bool) {
    // A missing file gives defaults. Any other read error (permission denied, ...)
    // also gives defaults but marks the file not safe to save over. Only a file
    // that was read but fails to parse is set aside as `.bad`.
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            let trouble = e.kind() != std::io::ErrorKind::NotFound;
            set_unreadable(path, trouble);
            return (T::default(), trouble);
        }
    };
    set_unreadable(path, false);
    match serde_json::from_slice(&bytes) {
        Ok(v) => (v, false),
        Err(_) => {
            let mut bad = path.as_os_str().to_owned();
            bad.push(".bad");
            let _ = std::fs::rename(path, PathBuf::from(bad));
            (T::default(), true)
        }
    }
}

/// Write to a uniquely named temp file in the same folder, then rename over the
/// target. Saves are also serialised, so two at once cannot interleave.
fn save_json<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    static SAVE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = SAVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if unreadable().lock().unwrap_or_else(|e| e.into_inner()).contains(path) {
        anyhow::bail!("the existing file could not be read; not overwriting it");
    }
    let dir = path.parent().ok_or_else(|| anyhow::anyhow!("no parent folder"))?;
    std::fs::create_dir_all(dir)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.{}.tmp", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
    let tmp = PathBuf::from(tmp);
    let result = std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)
        .and_then(|_| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(result?)
}

pub fn load_config(p: &Paths) -> Config {
    settled(load_json(&p.config_dir.join("config.json")))
}

/// What a file says, as this version understands it. The file is not rewritten for it.
fn settled(mut c: Config) -> Config {
    if matches!(c.sky_style, SkyStyle::Aurora | SkyStyle::Lake) && !c.sky_chosen {
        c.sky_style = SkyStyle::default();
    }
    ordered(c)
}

/// A file with "not good" below "worth a look" (written by hand, or by an older version) is used the right way round.
/// The file is not rewritten for it. Of a heat level that is automatic the number says nothing: `heat::lines` sees to those.
fn ordered(mut c: Config) -> Config {
    use crate::alerts::Kind;
    let a = &mut c.alerts;
    let chosen = |kind, t: &Threshold| crate::heat::automatic(kind, t) == [false, false];
    let both = [true, true, chosen(Kind::CpuHot, &a.cpu_temp), chosen(Kind::GpuHot, &a.gpu_temp), chosen(Kind::DriveHot, &a.drive_temp)];
    for (t, both) in [&mut a.disk, &mut a.memory, &mut a.cpu_temp, &mut a.gpu_temp, &mut a.drive_temp].into_iter().zip(both) {
        if both && t.notice > t.alarm {
            std::mem::swap(&mut t.notice, &mut t.alarm);
            std::mem::swap(&mut t.own_notice, &mut t.own_alarm);
        }
    }
    c
}

/// The settings, and the plain-English trouble note when the file existed but
/// could not be used (so the owner's protected folders are not in the result).
pub fn load_config_checked(p: &Paths) -> (Config, Option<String>) {
    let (c, trouble) = load_json_checked(&p.config_dir.join("config.json"));
    (settled(c), trouble.then(|| SETTINGS_TROUBLE.to_string()))
}

pub fn save_config(p: &Paths, c: &Config) -> anyhow::Result<()> {
    save_json(&p.config_dir.join("config.json"), c)
}

pub fn load_state(p: &Paths) -> State {
    load_json(&p.state_dir.join("state.json"))
}

pub fn load_state_checked(p: &Paths) -> (State, bool) {
    load_json_checked(&p.state_dir.join("state.json"))
}

/// After the owner said the settings are fine: the set-aside file is kept as
/// `config.json.bad.seen` (replacing an older one) so it no longer counts.
pub fn mark_bad_seen(p: &Paths) {
    let bad = p.config_dir.join("config.json.bad");
    if bad.exists() {
        let _ = std::fs::rename(&bad, p.config_dir.join("config.json.bad.seen"));
    }
}

/// Everything the app needs at start-up: the settings, the state, and the
/// trouble note. Trouble is: the config was just found unusable; or an earlier
/// run recorded it and the owner has not cleared it; or the state file cannot be
/// read while a `config.json.bad` sits next to the config (we cannot know).
/// Any `config.json.bad` counts, whoever set the file aside, until "Settings are fine".
pub fn load_startup(p: &Paths) -> (Config, State, Option<String>) {
    let (cfg, cfg_trouble) = load_config_checked(p);
    let (state, _) = load_state_checked(p);
    let bad_exists = p.config_dir.join("config.json.bad").exists();
    // Any path that set the config aside (also `--test-alert`) leaves `config.json.bad`; that alone is trouble.
    let trouble = cfg_trouble
        .or_else(|| state.settings_trouble.clone())
        .or_else(|| bad_exists.then(|| SETTINGS_TROUBLE.to_string()));
    (cfg, state, trouble)
}

pub fn save_state(p: &Paths, s: &State) -> anyhow::Result<()> {
    save_json(&p.state_dir.join("state.json"), s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn defaults_match_spec() {
        let c = Config::default();
        let t = |n, a, h| Threshold { enabled: true, notice: n, alarm: a, hold_secs: h, own_notice: false, own_alarm: false };
        assert_eq!(c.alerts.disk, t(90.0, 98.0, 0));
        assert_eq!(c.alerts.cpu_temp, t(85.0, 95.0, 30));
        assert_eq!(c.alerts.gpu_temp, t(80.0, 90.0, 30));
        assert_eq!(c.alerts.drive_temp, t(70.0, 80.0, 30));
        assert_eq!(c.alerts.memory, t(90.0, 97.0, 60));
        assert!(c.alerts.crash_enabled && c.alerts.battery_enabled);
        assert!(c.sounds_enabled);
        assert_eq!(c.sound_volume, 0.6);
        assert!(c.protected_paths.is_empty() && c.ignored_log_keys.is_empty());
        assert_eq!(State::default().announced_crashes.len(), 0);
    }

    #[test]
    fn a_missing_config_is_fine_but_a_damaged_or_unreadable_one_is_trouble() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        assert_eq!(load_config_checked(&p), (Config::default(), None));
        let f = p.config_dir.join("config.json");
        write(&f, "{ not json");
        let (c, t) = load_config_checked(&p);
        assert_eq!((c, t.as_deref()), (Config::default(), Some(SETTINGS_TROUBLE)));
        assert!(p.config_dir.join("config.json.bad").exists());
        // after it was set aside the next start finds no file: the note comes from this start only
        assert_eq!(load_config_checked(&p).1, None);
        // unreadable (not damaged): trouble, and the file is left alone
        write(&f, "{}");
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(&f).is_err() {
            assert_eq!(load_config_checked(&p).1.as_deref(), Some(SETTINGS_TROUBLE));
            assert!(f.exists());
        }
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(load_config_checked(&p).1, None);
    }

    #[test]
    fn a_state_file_that_cannot_be_read_next_to_a_bad_config_is_trouble() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        write(&p.state_dir.join("state.json"), "{ broken");
        // state damaged but no .bad config: nothing to worry about
        assert_eq!(load_startup(&p).2, None);
        write(&p.state_dir.join("state.json"), "{ broken");
        write(&p.config_dir.join("config.json.bad"), "{}");
        assert_eq!(load_startup(&p).2.as_deref(), Some(SETTINGS_TROUBLE));
    }

    #[test]
    fn roundtrip_save_load() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        let mut c = Config { sound_volume: 0.25, ..Config::default() };
        c.alerts.memory.enabled = false;
        c.protected_paths.push(PathBuf::from("/keep/me"));
        c.ignored_log_keys.push("abc".into());
        save_config(&p, &c).unwrap();
        assert_eq!(load_config(&p), c);
        let s = State { installed_at: 5, last_shown: 6, announced_crashes: vec!["x".into()], crashes_told_to: 4, crashes_taken_over: true, startup_log_read: true, mute_until: 7, laptop_battery_told: [2, 3], settings_trouble: None, drive_verdicts: [("d1".to_string(), "watch".to_string())].into(), drive_troubles: [("d1".to_string(), vec!["bad sector found".to_string()])].into(), space_since: 8, fs_counts: [("0123456789".to_string(), crate::health::fscount::Remembered { base: 158, checked: true, seen: 168 })].into(), install_salt: "abc".into(), startup_off_instances: vec!["a@1.service".into()], sensor_drivers_tried: vec!["nct6775".into()], app_last_seen: [("pkg:x".to_string(), 7)].into(), advice_hidden: [("cleanable".to_string(), i64::MAX)].into(), advice_hidden_level: [("cleanable".to_string(), 1)].into(), advice_hidden_about: [("fan_stopped".to_string(), vec!["nct6799/fan2".to_string()])].into(), fans_left_alone: [("nct6799/fan3".to_string(), "Fan 3".to_string())].into(), pkg_noted_tx: 1_796_000_000, after_pending: Some(crate::updates::after::Pending { tx_s: 5, before: crate::updates::after::Before { failed: Some(vec!["a.service".into()]), crashes: vec!["x".into()] }, boot_after_s: Some(9) }), after_result: Some(crate::updates::after::Done { tx_s: 5, done_s: 9, new_failed: vec!["b.service".into()], new_crashes: vec![], failed_compared: true }), quiet_held: crate::quiet::Waiting { count: 2, named: 2, titles: vec!["A crashed".into()], ..Default::default() }, drive_untold: vec![crate::quiet::DriveNews { title: "t".into(), alarm: true, why: crate::messages::Shown::Muted, ..Default::default() }], told_lately: serde_json::from_str(r#"{"DiskFull:0123456789":{"at":[5,5],"room_ms":30000}}"#).unwrap(), heat_told: [("CpuHot:0123456789".to_string(), serde_json::from_str(r#"{"fired":[true,false],"sent":[4,null],"seen":5}"#).unwrap())].into(), told_clock: crate::told::Clock { boot: "ab".into(), wall_s: 5, up_s: 3 }, notices_untold: vec![crate::quiet::Notice { title: "t".into(), at: 5, ..Default::default() }], crashes_lately: [("0123456789".to_string(), (5, 1800))].into() };
        save_state(&p, &s).unwrap();
        assert_eq!(load_state(&p), s);
        let leftovers = std::fs::read_dir(&p.config_dir).unwrap().count();
        assert_eq!(leftovers, 1, "only config.json remains, no temp files");
    }

    #[test]
    fn a_state_file_from_before_the_after_update_check_still_loads() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        write(&p.state_dir.join("state.json"), r#"{"installed_at": 5, "install_salt": "abc"}"#);
        let s = load_state(&p);
        assert_eq!((s.installed_at, s.pkg_noted_tx, s.after_pending, s.after_result), (5, 0, None, None));
        // A half-filled pending record (an older or damaged file) loads with the gaps filled in.
        write(&p.state_dir.join("state.json"), r#"{"after_pending": {"tx_s": 7}, "after_result": {"tx_s": 7}}"#);
        let s = load_state(&p);
        assert_eq!(s.after_pending.unwrap().before.crashes.len(), 0);
        assert!(!s.after_result.unwrap().failed_compared);
    }

    #[test]
    fn unreadable_file_is_never_overwritten() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        let file = p.config_dir.join("config.json");
        write(&file, r#"{"sounds_enabled":false}"#);
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(&file).is_ok() {
            return; // running as a user that ignores permissions
        }
        assert_eq!(load_config(&p), Config::default());
        assert!(save_config(&p, &Config::default()).is_err());
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{"sounds_enabled":false}"#);
        // once the file reads again, saving works
        assert!(!load_config(&p).sounds_enabled);
        save_config(&p, &Config::default()).unwrap();
    }

    #[test]
    fn missing_file_is_safe_to_save() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        assert_eq!(load_config(&p), Config::default());
        save_config(&p, &Config::default()).unwrap();
    }

    #[test]
    fn concurrent_saves_do_not_collide() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        std::thread::scope(|s| {
            for i in 0..8 {
                let p = &p;
                s.spawn(move || {
                    for _ in 0..20 {
                        let c = Config { sound_volume: i as f32 / 10.0, ..Config::default() };
                        save_config(p, &c).unwrap();
                    }
                });
            }
        });
        let _ = load_config(&p);
        assert_eq!(std::fs::read_dir(&p.config_dir).unwrap().count(), 1);
    }

    #[test]
    fn partial_file_fills_defaults() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        write(&p.config_dir.join("config.json"), r#"{"sounds_enabled":false}"#);
        let c = load_config(&p);
        assert!(!c.sounds_enabled);
        assert_eq!(Config { sounds_enabled: true, ..c.clone() }, Config::default());
        write(&p.config_dir.join("config.json"), r#"{"alerts":{"disk":{"notice":50.0}}}"#);
        let c = load_config(&p);
        assert_eq!(c.alerts.disk.notice, 50.0);
        assert!(c.alerts.disk.enabled);
        assert_eq!(c.alerts.disk.hold_secs, 0);
        assert_eq!(c.alerts.cpu_temp, Config::default().alerts.cpu_temp);
    }

    #[test]
    fn levels_the_owner_chose_are_marked_and_the_version_before_can_read_the_file() {
        // The levels as version 0.1.0 reads them: an unknown field is passed over there.
        #[derive(Deserialize)]
        struct Before {
            notice: f64,
            alarm: f64,
        }
        let mut c = Config::default();
        assert!(!serde_json::to_string(&c).unwrap().contains("own"), "nothing new in the file until a level was changed");
        c.alerts.cpu_temp.own_notice = true;
        let v = serde_json::to_value(&c).unwrap();
        let b: Before = serde_json::from_value(v["alerts"]["cpu_temp"].clone()).unwrap();
        assert_eq!((b.notice, b.alarm), (85.0, 95.0));
        assert_eq!(serde_json::from_value::<Config>(v).unwrap(), c);
    }

    #[test]
    fn partial_threshold_object_keeps_that_metrics_defaults() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        write(
            &p.config_dir.join("config.json"),
            r#"{"alerts":{"cpu_temp":{"enabled":false},"memory":{"alarm":99.0}}}"#,
        );
        let c = load_config(&p);
        let t = |enabled, notice, alarm, hold_secs| Threshold { enabled, notice, alarm, hold_secs, own_notice: false, own_alarm: false };
        assert_eq!(c.alerts.cpu_temp, t(false, 85.0, 95.0, 30));
        assert_eq!(c.alerts.memory, t(true, 90.0, 99.0, 60));
        assert_eq!(c.alerts.gpu_temp, Config::default().alerts.gpu_temp);
    }

    #[test]
    fn corrupt_file_uses_defaults_and_keeps_bad_copy() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        write(&p.config_dir.join("config.json"), "{not json");
        assert_eq!(load_config(&p), Config::default());
        assert_eq!(std::fs::read_to_string(p.config_dir.join("config.json.bad")).unwrap(), "{not json");
        write(&p.state_dir.join("state.json"), "{not json");
        assert_eq!(load_state(&p), State::default());
        assert!(p.state_dir.join("state.json.bad").exists());
    }

    #[test]
    fn reduce_motion_follows_the_system_until_chosen_and_old_files_still_load() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        assert_eq!(Config::default().reduce_motion, None);
        // A settings file from before this field existed.
        write(&p.config_dir.join("config.json"), r#"{"sounds_enabled":false,"sound_volume":0.4,"protected_paths":[],"ignored_log_keys":[]}"#);
        let (c, trouble) = load_config_checked(&p);
        assert_eq!(trouble, None);
        assert_eq!(c.reduce_motion, None);
        assert!(!c.sounds_enabled);
        for v in [Some(true), Some(false), None] {
            save_config(&p, &Config { reduce_motion: v, ..Config::default() }).unwrap();
            assert_eq!(load_config(&p).reduce_motion, v);
        }
        write(&p.config_dir.join("config.json"), r#"{"reduce_motion":true}"#);
        assert_eq!(load_config(&p).reduce_motion, Some(true));
    }

    #[test]
    fn the_sky_is_the_glass_following_the_clock_until_chosen_and_odd_names_fall_back() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        let c = Config::default();
        assert_eq!((c.sky_style, c.sky_follows_time, c.sky_chosen), (SkyStyle::Glass, true, false));
        // A settings file from before these fields existed keeps everything else and gets the defaults.
        write(&p.config_dir.join("config.json"), r#"{"sounds_enabled":false,"reduce_motion":true}"#);
        let (c, trouble) = load_config_checked(&p);
        assert_eq!(trouble, None);
        assert_eq!((c.sky_style, c.sky_follows_time, c.sounds_enabled), (SkyStyle::Glass, true, false));
        // The aurora or the lake in a file of an earlier version is the default of then. Once picked, it stays.
        for (name, style) in [("aurora", SkyStyle::Aurora), ("lake", SkyStyle::Lake)] {
            write(&p.config_dir.join("config.json"), &format!(r#"{{"sky_style":"{name}","sounds_enabled":false}}"#));
            assert_eq!((load_config(&p).sky_style, load_config_checked(&p).0.sky_style), (SkyStyle::Glass, SkyStyle::Glass), "{name}");
            write(&p.config_dir.join("config.json"), &format!(r#"{{"sky_style":"{name}","sky_chosen":true}}"#));
            assert_eq!(load_config(&p).sky_style, style, "{name}, picked in an earlier version");
            save_config(&p, &Config { sky_style: style, sky_chosen: true, ..Config::default() }).unwrap();
            assert_eq!((load_config(&p).sky_style, load_config(&p).sky_chosen), (style, true), "{name}");
        }
        save_config(&p, &Config::default()).unwrap();
        assert!(!std::fs::read_to_string(p.config_dir.join("config.json")).unwrap().contains("sky_chosen"), "said only when it is so");
        for (name, style) in [("glass", SkyStyle::Glass), ("stars", SkyStyle::Stars), ("nebula", SkyStyle::Nebula), ("still", SkyStyle::Still)] {
            write(&p.config_dir.join("config.json"), &format!(r#"{{"sky_style":"{name}","sky_follows_time":false}}"#));
            let c = load_config(&p);
            assert_eq!((c.sky_style, c.sky_follows_time), (style, false), "{name}");
            save_config(&p, &c).unwrap();
            assert!(std::fs::read_to_string(p.config_dir.join("config.json")).unwrap().contains(&format!(r#""sky_style": "{name}""#)), "{name}");
        }
        // An unknown name or a wrong type is the default, never a damaged settings file.
        for odd in [r#""galaxy""#, "3", "null", r#"{"a":1}"#] {
            write(&p.config_dir.join("config.json"), &format!(r#"{{"sky_style":{odd},"sounds_enabled":false}}"#));
            let (c, trouble) = load_config_checked(&p);
            assert_eq!(trouble, None, "{odd}");
            assert_eq!((c.sky_style, c.sounds_enabled), (SkyStyle::Glass, false), "{odd}");
        }
        // The same for "follow the time of day": a hand edit like "yes" is on, not a damaged file.
        for odd in [r#""yes""#, "1", "null", "[]"] {
            write(&p.config_dir.join("config.json"), &format!(r#"{{"sky_follows_time":{odd},"sounds_enabled":false}}"#));
            let (c, trouble) = load_config_checked(&p);
            assert_eq!(trouble, None, "{odd}");
            assert_eq!((c.sky_follows_time, c.sounds_enabled), (true, false), "{odd}");
        }
    }

    #[test]
    fn the_sky_keeps_moving_in_the_background_until_turned_off() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        assert!(Config::default().sky_background_motion);
        // Missing (a settings file from before the switch) is on.
        write(&p.config_dir.join("config.json"), r#"{"sounds_enabled":false}"#);
        assert!(load_config(&p).sky_background_motion);
        write(&p.config_dir.join("config.json"), r#"{"sky_background_motion":false}"#);
        assert!(!load_config(&p).sky_background_motion);
        save_config(&p, &Config { sky_background_motion: false, ..Config::default() }).unwrap();
        assert!(!load_config(&p).sky_background_motion);
        // A hand edit of the wrong type is on, never a damaged settings file.
        for odd in [r#""no""#, "0", "null", "[]"] {
            write(&p.config_dir.join("config.json"), &format!(r#"{{"sky_background_motion":{odd},"sounds_enabled":false}}"#));
            let (c, trouble) = load_config_checked(&p);
            assert_eq!(trouble, None, "{odd}");
            assert_eq!((c.sky_background_motion, c.sounds_enabled), (true, false), "{odd}");
        }
    }

    #[test]
    fn headsets_are_asked_until_the_switch_is_turned_off() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        assert!(Config::default().ask_headsets);
        write(&p.config_dir.join("config.json"), r#"{"sounds_enabled":false}"#);
        assert!(load_config(&p).ask_headsets, "a settings file from before the switch");
        save_config(&p, &Config { ask_headsets: false, ..Config::default() }).unwrap();
        assert!(!load_config(&p).ask_headsets);
    }

    #[test]
    fn the_answer_about_closing_without_a_tray_is_kept_and_nonsense_asks_again() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        assert_eq!(load_config(&p).close_keeps_running, None, "a file from before this version, or none");
        for v in [Some(true), Some(false), None] {
            save_config(&p, &Config { close_keeps_running: v, ..Config::default() }).unwrap();
            assert_eq!(load_config(&p).close_keeps_running, v);
        }
        write(&p.config_dir.join("config.json"), r#"{"close_keeps_running":"yes","sounds_enabled":false}"#);
        let c = load_config(&p);
        assert_eq!((c.close_keeps_running, c.sounds_enabled), (None, false), "the rest is kept");
    }

    #[test]
    fn the_mini_window_shows_four_dials_until_the_moon_is_chosen() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        assert_eq!(Config::default().mini_view, MiniView::Dials);
        write(&p.config_dir.join("config.json"), r#"{"sounds_enabled":false}"#);
        assert_eq!(load_config(&p).mini_view, MiniView::Dials);
        write(&p.config_dir.join("config.json"), r#"{"mini_view":"moon"}"#);
        assert_eq!(load_config(&p).mini_view, MiniView::Moon);
        save_config(&p, &Config { mini_view: MiniView::Moon, ..Config::default() }).unwrap();
        assert_eq!(load_config(&p).mini_view, MiniView::Moon);
        write(&p.config_dir.join("config.json"), r#"{"mini_view":"orrery","sounds_enabled":false}"#);
        let (c, trouble) = load_config_checked(&p);
        assert_eq!((c.mini_view, c.sounds_enabled, trouble), (MiniView::Dials, false, None));
        assert_eq!(MiniView::from_name("moon"), Some(MiniView::Moon));
        assert_eq!(MiniView::from_name("dials"), Some(MiniView::Dials));
        assert_eq!(MiniView::from_name("Moon"), None);
    }

    #[test]
    fn a_pair_in_the_wrong_order_is_used_in_the_right_one_and_the_file_is_left_alone() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        let text = r#"{"alerts":{"disk":{"notice":99,"alarm":85},"memory":{"notice":98,"alarm":60},"cpu_temp":{"notice":99,"alarm":75,"own_notice":true,"own_alarm":true},"gpu_temp":{"notice":100,"alarm":90,"own_notice":true}}}"#;
        write(&p.config_dir.join("config.json"), text);
        for c in [load_config(&p), load_config_checked(&p).0] {
            assert_eq!((c.alerts.disk.notice, c.alerts.disk.alarm), (85.0, 99.0));
            assert_eq!((c.alerts.memory.notice, c.alerts.memory.alarm), (60.0, 98.0));
            assert_eq!((c.alerts.cpu_temp.notice, c.alerts.cpu_temp.alarm), (75.0, 99.0));
            assert!(c.alerts.cpu_temp.own_notice && c.alerts.cpu_temp.own_alarm);
            // One chosen, one automatic: the numbers stay, the levels in use are put right in heat::lines.
            assert_eq!((c.alerts.gpu_temp.notice, c.alerts.gpu_temp.alarm), (100.0, 90.0));
        }
        assert_eq!(std::fs::read_to_string(p.config_dir.join("config.json")).unwrap(), text);
    }
}
