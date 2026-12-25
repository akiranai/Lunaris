//! The in-game overlay and the frame-rate history (version 5, 7.1). Lunaris does not draw over games: it uses
//! MangoHud, which reads a settings file named after the program (`~/.config/MangoHud/<program>.conf`, for a
//! Windows program `wine-<program>.conf`). Lunaris writes only such a per-game file, and only one it made
//! itself: the first line is a marker comment. A file without the marker is the owner's: it is never changed,
//! never removed, never replaced, and a link is treated as the owner's too. Every write or removal is previewed
//! (the exact text and the path) and needs a click; the window only ever names the game by its key, and the file
//! name comes from what the backend learned about the game's program (`exe.rs`).
//!
//! Neither MangoHud.conf nor Steam's launch options are ever edited. Where a game needs a launch option to load
//! MangoHud, the text is shown for the owner to copy.
//!
//! Frame logging is MangoHud's own: the per-game file points `output_folder` at a folder of ours, one folder
//! per game; after the session has ended `frames.rs` reads the finished log and the raw files are deleted.

use super::exe;
use super::frames;
use crate::paths::Paths;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const FILE: &str = "game-overlay.json";
/// The first line of every file Lunaris writes; a file that does not start with this is not Lunaris's.
pub const MARKER: &str = "# Written by Lunaris";
pub const FOLDER: &str = "mangologs";
const MAX_SETTINGS: usize = 400;
const PREVIEW_LIFE_S: i64 = 300;
const MAX_PENDING: usize = 8;
const MARKER_READ: u64 = 512;
/// A log whose file was written to this recently may still be open in the game.
pub const STILL_OPEN_S: i64 = 60;
/// A log written up to this long after the session's last sighting still belongs to it.
pub const LOG_AFTER_S: i64 = 1800;
/// A log may begin this long before Lunaris saw the session start (the first look comes up to a minute late).
pub const LOG_BEFORE_S: i64 = 60;
/// The most of the owner's global settings that are copied (lines, and bytes read).
const GLOBAL_LINES: usize = 300;
const GLOBAL_READ: u64 = 64 * 1024;
const GLOBAL_LINE_MAX: usize = 300;

pub const NO_PROGRAM: &str = "Play it once with Lunaris running first, so Lunaris can see which program this game is.";
pub const ODD_PROGRAM: &str = "This game's program name has characters Lunaris won't put in a file name";
pub const FOREIGN: &str = "You already have your own MangoHud settings for this game; Lunaris leaves them alone.";
pub const FOLDER_LINK: &str = "Your MangoHud folder is a link to somewhere else; Lunaris won't write through it";
pub const FOLDER_ODD: &str = "Something that is not a folder is where your MangoHud folder should be; Lunaris won't write there";
pub const NAME_HINT: &str = "If the overlay doesn't appear, tell Lunaris the name MangoHud shows in its log folder";
pub const STEAM_WHERE: &str = "In Steam: right-click the game, choose Properties, then General, and paste this into Launch Options. Lunaris never edits Steam's settings.";
pub const GAMESCOPE_NOTE: &str = "If the game already starts through gamescope, use gamescope's own --mangoapp option instead of putting mangohud in front. Lunaris cannot check whether this game's settings file is used then.";
pub const LAUNCH: &str = "mangohud %command%";
/// What the owner must know before a per-game file is written: it takes the place of MangoHud.conf.
pub const REPLACES_NOTE: &str = "MangoHud uses this file instead of your MangoHud.conf for this game. Lunaris copied your current settings into it; later changes to MangoHud.conf won't reach this game until you press Refresh.";
pub const CHANGED_NOTE: &str = "You changed this file; this will replace your changes.";
pub const CONFIGFILE_NOTE: &str = "MANGOHUD_CONFIGFILE is set on this setup, so MangoHud reads that one file and ignores per-game files: the overlay settings here will have no effect.";

/// Options Lunaris sets itself: never copied from the owner's settings.
pub const LUNARIS_KEYS: [&str; 5] = ["output_folder", "autostart_log", "log_duration", "log_interval", "no_display"];
/// What "full" adds (and so removes from the copy, to be written once, by Lunaris).
pub const FULL_KEYS: [&str; 6] = ["frametime", "frame_timing", "gpu_stats", "gpu_temp", "cpu_stats", "cpu_temp"];
/// The options that decide WHAT the overlay shows. "Small" copies none of these (so it really is small whatever
/// the owner's global settings show) and "full" keeps them (adding its own on top). Everything not listed here
/// or in `LUNARIS_KEYS` (colours, fonts, `position`, `fps_limit`, `toggle_hud`, `toggle_logging`, ...) is a
/// non-display option and is copied in every mode.
pub const DISPLAY_KEYS: &[&str] = &[
    "full", "preset", "fps", "fps_only", "frametime", "frame_timing", "histogram", "frame_count", "show_fps_limit", "gpu_stats", "gpu_temp", "gpu_junction_temp", "gpu_mem_temp",
    "gpu_core_clock", "gpu_mem_clock", "gpu_power", "gpu_fan", "gpu_name", "gpu_voltage", "gpu_load_change", "gpu_load_value", "gpu_load_color", "cpu_stats", "cpu_temp", "cpu_power", "cpu_mhz",
    "cpu_load_change", "cpu_load_value", "cpu_load_color", "core_load", "core_load_change", "core_bars", "ram", "vram", "swap", "procmem", "procmem_shared", "procmem_virt", "io_read", "io_write",
    "io_stats", "battery", "battery_icon", "battery_watt", "battery_time", "device_battery", "device_battery_icon", "wine", "winesync", "exec", "exec_name", "fsr", "hdr", "refresh_rate", "resolution",
    "engine_version", "vulkan_driver", "gamemode", "version", "time", "time_no_label",
    // from MangoHud.conf.example: everything else that draws something on the HUD
    "media_player", "custom_text", "custom_text_center", "network", "throttling_status", "throttling_status_graph", "fan", "present_mode", "arch", "gpu_efficiency", "gpu_list", "gpu_power_limit",
    "cpu_efficiency", "core_type", "display_server", "dynamic_frame_timing", "fcat", "fex_stats", "flip_efficiency", "fps_metrics", "frame_timing_detailed", "graphs", "proc_vram",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Off,
    Small,
    Full,
}

impl Mode {
    pub fn code(self) -> u8 {
        match self {
            Mode::Off => 0,
            Mode::Small => 1,
            Mode::Full => 2,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setting {
    pub mode: Mode,
    pub record: bool,
    /// SHA-256 of the text Lunaris last wrote for this game (to tell, later, whether the owner edited the file).
    pub hash: Option<String>,
}

/// What is at the place the settings file would be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum File {
    /// The program of this game has not been seen yet.
    NoProgram,
    /// The program has a name Lunaris will not put in a file name.
    OddProgram,
    /// The MangoHud folder (or the config folder above it) is a link, or not a folder: nothing is written there.
    FolderBlocked { stem: String, path: PathBuf, why: &'static str },
    Free { stem: String, path: PathBuf },
    Ours { stem: String, path: PathBuf },
    /// Something else is there (or a link, or a file with another name for it): the owner's.
    Foreign { stem: String, path: PathBuf },
}

impl File {
    fn state(&self) -> &'static str {
        match self {
            File::NoProgram => "no_program",
            File::OddProgram => "odd_program",
            File::FolderBlocked { .. } => "folder_link",
            File::Free { .. } => "none",
            File::Ours { .. } => "ours",
            File::Foreign { .. } => "foreign",
        }
    }
}

/// A folder name for a game's logs: `g-` and 12 hex characters of the SHA-256 of its key (so two keys never
/// share a folder, whatever characters they hold, and no part of a key becomes a path).
pub fn key_dir(key: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    if key.is_empty() {
        return None;
    }
    let h = Sha256::digest(key.as_bytes());
    Some(format!("g-{}", h.iter().take(6).map(|b| format!("{b:02x}")).collect::<String>()))
}

fn hash_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn key_of(line: &str) -> Option<&str> {
    let k = line.split('=').next()?.trim();
    (!k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).then_some(k)
}

/// The text of a per-game file. `global` is the owner's current active MangoHud.conf lines: they are copied in
/// (MangoHud uses the first settings file it finds and merges nothing, so a per-game file that held only
/// Lunaris's lines would drop every setting the owner has), without the options Lunaris sets itself; "small"
/// copies only the non-display ones.
pub fn render(mode: Mode, record: bool, log_dir: &str, global: &[String]) -> String {
    let drop = |k: &str| -> bool {
        LUNARIS_KEYS.contains(&k)
            || k == "fps_only"
            || match mode {
                Mode::Off => false,
                Mode::Full => FULL_KEYS.contains(&k),
                Mode::Small => FULL_KEYS.contains(&k) || DISPLAY_KEYS.contains(&k),
            }
    };
    let kept: Vec<&String> = global.iter().filter(|l| key_of(l).is_some_and(|k| !drop(k))).collect();
    let has_position = kept.iter().any(|l| key_of(l) == Some("position"));
    let mut s = String::new();
    s.push_str("# Written by Lunaris. Lunaris may change or remove this file.\n");
    s.push_str("# To keep your own version, delete this first line: Lunaris then leaves the file alone.\n");
    s.push_str("# MangoHud uses this file instead of your MangoHud.conf for this game; the options below were copied from it.\n");
    if !kept.is_empty() {
        s.push_str("# From your MangoHud.conf:\n");
        for l in kept {
            s.push_str(l);
            s.push('\n');
        }
    }
    s.push_str("# Added by Lunaris:\n");
    match mode {
        Mode::Off => s.push_str("# Overlay: off. The file is here for the frame-rate history only.\nno_display\n"),
        Mode::Small => {
            s.push_str("# Overlay: small (frame rate only).\nfps_only\n");
            if !has_position {
                s.push_str("position=top-left\n");
            }
        }
        Mode::Full => {
            s.push_str("# Overlay: full (frame rate, frame-time graph, temperatures).\nframetime\nframe_timing\ngpu_stats\ngpu_temp\ncpu_stats\ncpu_temp\n");
            if !has_position {
                s.push_str("position=top-left\n");
            }
        }
    }
    if record {
        s.push_str("# Frame-rate history: MangoHud logs, Lunaris reads the log after the session and deletes it.\n");
        s.push_str(&format!("output_folder={log_dir}\nautostart_log=20\nlog_duration=14400\nlog_interval=50\n"));
    }
    s
}

/// What was copied from the owner's MangoHud.conf.
pub struct GlobalRead {
    pub lines: Vec<String>,
    /// The file was cut, held lines that could not be read, or could not be read at all.
    pub incomplete: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View {
    pub key: String,
    pub mode: Mode,
    pub record: bool,
    /// "no_program", "odd_program", "folder_link", "none", "ours" or "foreign".
    pub state: &'static str,
    /// The settings file's name and its place (home as `~`), when the program is known.
    pub conf_name: Option<String>,
    pub path: Option<String>,
    /// The MangoHud program was found on this PC.
    pub installed: bool,
    /// Set when MangoHud is already switched on for every game (the reason, in words).
    pub everywhere: Option<String>,
    /// Set when MANGOHUD_CONFIGFILE makes MangoHud ignore per-game files.
    pub config_file_note: Option<String>,
    pub launch: &'static str,
    pub launch_where: &'static str,
    pub gamescope_note: &'static str,
    /// The line shown beside the file name.
    pub name_hint: &'static str,
    /// What the file does to the owner's MangoHud.conf (shown with the file).
    pub replaces: &'static str,
    /// The marked file differs from what Lunaris last wrote (the owner edited it).
    pub changed: bool,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Preview {
    /// None when nothing would change (or when it can only be done by hand).
    pub token: Option<String>,
    /// "write", "remove", "nothing" or "by_hand" (the text is for the owner to put in place).
    pub action: &'static str,
    pub path: String,
    /// The exact text, home written as `~`.
    pub content: String,
    /// The marked file was changed by the owner since Lunaris wrote it: this replaces their changes.
    pub changed: bool,
    pub note: String,
}

struct Pending {
    key: String,
    setting: Setting,
    remove: bool,
    stem: String,
    content: String,
    at: i64,
}

/// What reading a session's logs came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Done(frames::Stats),
    /// Logs were read but held too little.
    Empty,
    /// Nothing there for this session.
    None,
    /// A log is still being written: try again later.
    Wait,
}

type EnvFn = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;
type OffFn = Box<dyn Fn(i64) -> i64 + Send + Sync>;

pub struct Overlay {
    paths: Paths,
    config_root: PathBuf,
    /// The process list's folder (`/proc`).
    proc_root: PathBuf,
    etc_root: PathBuf,
    env: EnvFn,
    off: OffFn,
    pub exes: exe::Store,
    settings_path: PathBuf,
    settings: Mutex<BTreeMap<String, Setting>>,
    pending: Mutex<HashMap<String, Pending>>,
    /// The session summaries (shared with `Games`): a game's state is filed under a stored session key, and the
    /// summaries say which stored keys are the same game now. Read for a moment, never held over other work.
    lines: std::sync::OnceLock<std::sync::Arc<Mutex<Vec<super::summary::Line>>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn token() -> Option<String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// What is where the MangoHud folder should be.
enum Folder {
    /// A real folder, and nothing above it is a link.
    Real,
    /// Not there yet (the config folder above is real or missing too): it will be made.
    Absent,
    Blocked(&'static str),
}

impl Overlay {
    pub fn new(paths: &Paths) -> Overlay {
        let config_root = paths.config_dir.parent().map(Path::to_path_buf).unwrap_or_else(|| paths.home.join(".config"));
        let settings_path = paths.state_dir.join(FILE);
        let mut settings: BTreeMap<String, Setting> = std::fs::read_to_string(&settings_path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        settings.retain(|k, _| key_dir(k).is_some() && k.len() <= 80);
        while settings.len() > MAX_SETTINGS {
            settings.pop_first();
        }
        Overlay {
            config_root,
            proc_root: PathBuf::from("/proc"),
            etc_root: PathBuf::from("/"),
            env: Box::new(|k| std::env::var(k).ok()),
            off: Box::new(crate::timeutil::local_offset_s),
            exes: exe::Store::open(paths.state_dir.join(exe::FILE)),
            settings_path,
            settings: Mutex::new(settings),
            pending: Mutex::new(HashMap::new()),
            lines: std::sync::OnceLock::new(),
            paths: paths.clone(),
        }
    }

    /// Lets the overlay find a game's state under any key the game is stored by.
    pub fn follow_lines(&self, lines: std::sync::Arc<Mutex<Vec<super::summary::Line>>>) {
        let _ = self.lines.set(lines);
    }

    /// The keys that name this game: every stored key of its sessions, newest first, then `key` itself.
    fn same_game(&self, key: &str) -> Vec<String> {
        match self.lines.get() {
            Some(l) => super::summary::stored_keys(&lock(l), key),
            None => vec![key.to_string()],
        }
    }

    /// The key the game's overlay settings are filed under now (None: none yet).
    fn settings_key(&self, key: &str) -> Option<String> {
        let keys = self.same_game(key);
        let m = lock(&self.settings);
        keys.into_iter().find(|k| m.contains_key(k))
    }

    /// The key a NEW setting is filed under: the newest stored session key of the game.
    fn new_key(&self, key: &str) -> String {
        self.same_game(key).into_iter().next().unwrap_or_else(|| key.to_string())
    }

    /// For tests: where the process list and `/etc` are, the environment and the time zone.
    #[cfg(test)]
    pub fn with_roots(mut self, proc_root: &Path, etc_root: &Path, env: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Overlay {
        self.proc_root = proc_root.to_path_buf();
        self.etc_root = etc_root.to_path_buf();
        self.env = Box::new(env);
        self.off = Box::new(|_| 0);
        self
    }

    pub fn proc_root(&self) -> &Path {
        &self.proc_root
    }

    pub fn mangohud_dir(&self) -> PathBuf {
        self.config_root.join("MangoHud")
    }

    pub fn logs_root(&self) -> PathBuf {
        self.paths.state_dir.join(FOLDER)
    }

    /// Where this game's frame logs go: the folder its marked file points at (when that is one of ours), else the
    /// folder of the key its settings are filed under (or will be).
    pub fn log_dir(&self, key: &str) -> Option<PathBuf> {
        if let File::Ours { path, .. } = self.file_state(key) {
            if let Some(d) = self.log_dir_in_file(&path) {
                return Some(d);
            }
        }
        key_dir(&self.settings_key(key).unwrap_or_else(|| self.new_key(key))).map(|d| self.logs_root().join(d))
    }

    /// The folder named by `output_folder=` in a marked file, only when it is exactly `<logs>/g-<12 hex>`.
    fn log_dir_in_file(&self, path: &Path) -> Option<PathBuf> {
        let text = Self::read_small(path, GLOBAL_READ)?;
        let dir = text.lines().find_map(|l| l.strip_prefix("output_folder="))?;
        let dir = PathBuf::from(dir.trim());
        let name = dir.file_name()?.to_str()?;
        let hex = name.strip_prefix("g-")?;
        (dir.parent()? == self.logs_root() && hex.len() == 12 && hex.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())).then_some(dir)
    }

    fn tilde(&self, text: &str) -> String {
        let home = self.paths.home.to_string_lossy();
        if home.len() > 1 { text.replace(&*home, "~") } else { text.to_string() }
    }

    /// What the owner chose for this game (Off when nothing is filed under any of its keys).
    pub fn setting(&self, key: &str) -> Setting {
        match self.settings_key(key) {
            Some(k) => lock(&self.settings).get(&k).cloned().unwrap_or_default(),
            None => Setting::default(),
        }
    }

    /// What the choice is, with the marked file as the truth: when the file on disk says something else than the
    /// settings do (they were lost or filed under a key that moved), the file wins, so the panel never shows Off
    /// while a file of Lunaris's is switched on.
    fn effective(&self, key: &str, path: &Path) -> Setting {
        let mut st = self.setting(key);
        if let Some((mode, record)) = Self::choice_in_file(path) {
            st.mode = mode;
            st.record = record;
        }
        st
    }

    /// The overlay and recording choice a marked file states (from the lines Lunaris wrote into it).
    fn choice_in_file(path: &Path) -> Option<(Mode, bool)> {
        let text = Self::read_small(path, GLOBAL_READ)?;
        let mode = text.lines().find_map(|l| {
            let w = l.strip_prefix("# Overlay: ")?;
            if w.starts_with("off") {
                Some(Mode::Off)
            } else if w.starts_with("small") {
                Some(Mode::Small)
            } else if w.starts_with("full") {
                Some(Mode::Full)
            } else {
                None
            }
        })?;
        let record = text.lines().any(|l| l.starts_with("autostart_log="));
        Some((mode, record))
    }

    // ---- the program of a game ----

    /// Keeps what one look at the game's process found, under the game's final key (the latest look wins).
    pub fn learn(&self, key: &str, program: &super::appid::Program, now_s: i64) {
        self.exes.learn_program(key, program, now_s);
    }

    /// What is known about the game's program, under any key the game is stored by (the newest session's first).
    fn learned(&self, key: &str) -> exe::Learned {
        for k in self.same_game(key) {
            match self.exes.learned(&k) {
                exe::Learned::Nothing => {}
                found => return found,
            }
        }
        exe::Learned::Nothing
    }

    // ---- what is on disk ----

    fn first_line_is_ours(path: &Path) -> bool {
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        let mut buf = Vec::new();
        let Ok(f) = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path) else { return false };
        if f.take(MARKER_READ).read_to_end(&mut buf).is_err() {
            return false;
        }
        buf.starts_with(MARKER.as_bytes())
    }

    /// The MangoHud folder must be a real folder, and so must the config folder above it: neither may be a link
    /// (a dotfiles tool often makes them links), because a write would go wherever the link leads.
    fn folder(&self) -> Folder {
        match std::fs::symlink_metadata(&self.config_root) {
            Ok(m) if m.file_type().is_symlink() => return Folder::Blocked(FOLDER_LINK),
            Ok(m) if !m.is_dir() => return Folder::Blocked(FOLDER_ODD),
            _ => {}
        }
        match std::fs::symlink_metadata(self.mangohud_dir()) {
            Err(_) => Folder::Absent,
            Ok(m) if m.file_type().is_symlink() => Folder::Blocked(FOLDER_LINK),
            Ok(m) if m.is_dir() => Folder::Real,
            Ok(_) => Folder::Blocked(FOLDER_ODD),
        }
    }

    pub fn file_state(&self, key: &str) -> File {
        let stem = match self.learned(key) {
            exe::Learned::Nothing => return File::NoProgram,
            exe::Learned::Odd => return File::OddProgram,
            exe::Learned::Name(s) if exe::valid_stem(&s) => s,
            exe::Learned::Name(_) => return File::NoProgram,
        };
        let path = self.mangohud_dir().join(format!("{stem}.conf"));
        match self.folder() {
            Folder::Blocked(why) => return File::FolderBlocked { stem, path, why },
            Folder::Absent => return File::Free { stem, path },
            Folder::Real => {}
        }
        use std::os::unix::fs::MetadataExt;
        match std::fs::symlink_metadata(&path) {
            Err(_) => File::Free { stem, path },
            // Ours only when it is a plain file with one name (a second hard link would change the other name
            // too) and it carries the marker.
            Ok(m) if m.is_file() && m.nlink() == 1 && Self::first_line_is_ours(&path) => File::Ours { stem, path },
            Ok(_) => File::Foreign { stem, path },
        }
    }

    /// The overlay mode while the game's settings file is Lunaris's own (None when it is not, or absent).
    pub fn active_mode(&self, key: &str) -> Option<u8> {
        match self.file_state(key) {
            File::Ours { path, .. } => Some(self.effective(key, &path).mode.code()),
            _ => None,
        }
    }

    /// Whether Lunaris asked MangoHud to log this game's frames (what the marked file on disk says).
    pub fn recording(&self, key: &str) -> bool {
        match self.file_state(key) {
            File::Ours { path, .. } => self.effective(key, &path).record,
            _ => false,
        }
    }

    fn read_small(p: &Path, cap: u64) -> Option<String> {
        use std::io::Read;
        let mut s = String::new();
        std::fs::File::open(p).ok()?.take(cap).read_to_string(&mut s).ok()?;
        Some(s)
    }

    /// The value the environment would give `var` for a game started from the owner's session, and where it
    /// was found: Lunaris's own environment first, else the last assignment in `environment.d`, else in
    /// `/etc/environment`.
    fn lookup(&self, var: &str) -> Option<(String, &'static str)> {
        if let Some(v) = (self.env)(var) {
            return Some((v, "is set where Lunaris runs"));
        }
        let last = |text: &str| -> Option<String> {
            text.lines().rev().find_map(|l| l.trim().trim_start_matches("export ").trim().strip_prefix(var).and_then(|r| r.strip_prefix('=')).map(|v| v.trim().trim_matches(['"', '\'']).to_string()))
        };
        if let Ok(rd) = std::fs::read_dir(self.config_root.join("environment.d")) {
            let mut files: Vec<PathBuf> = rd.flatten().take(50).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "conf")).collect();
            files.sort();
            if let Some(v) = files.iter().rev().find_map(|p| Self::read_small(p, 65_536).and_then(|t| last(&t))) {
                return Some((v, "is set in your session settings (environment.d)"));
            }
        }
        Self::read_small(&self.etc_root.join("etc/environment"), 65_536).and_then(|t| last(&t)).map(|v| (v, "is set in /etc/environment"))
    }

    /// Whether MangoHud is switched on for every game by the owner's own settings, as far as that can be seen
    /// reliably: `MANGOHUD=1` in the environment Lunaris runs in, in `environment.d`, or in `/etc/environment`.
    /// The nearest setting wins, so an explicit `MANGOHUD=0` there means no.
    pub fn everywhere(&self) -> Option<String> {
        let (v, from) = self.lookup("MANGOHUD")?;
        (v == "1").then(|| format!("MANGOHUD=1 {from}, so MangoHud is probably loaded for every Vulkan game, Proton games included."))
    }

    /// Set when `MANGOHUD_CONFIGFILE` makes MangoHud read one file and no per-game file.
    pub fn config_file_note(&self) -> Option<String> {
        self.lookup("MANGOHUD_CONFIGFILE").filter(|(v, _)| !v.is_empty()).map(|_| CONFIGFILE_NOTE.to_string())
    }

    /// The owner's global MangoHud settings, active lines only (read-only, bounded). Read as bytes and cut at a
    /// line boundary; a line that is not valid UTF-8 is skipped. A link to a dotfiles tool's file is read;
    /// nothing is ever written through it.
    pub fn global_read(&self) -> GlobalRead {
        use std::io::Read;
        let path = self.mangohud_dir().join("MangoHud.conf");
        let mut raw = Vec::new();
        let opened = std::fs::File::open(&path);
        let Ok(f) = opened else {
            // No file is fine; a file that is there and cannot be read is not.
            return GlobalRead { lines: Vec::new(), incomplete: std::fs::symlink_metadata(&path).is_ok() };
        };
        if f.take(GLOBAL_READ + 1).read_to_end(&mut raw).is_err() {
            return GlobalRead { lines: Vec::new(), incomplete: true };
        }
        let mut incomplete = false;
        if raw.len() as u64 > GLOBAL_READ {
            raw.truncate(GLOBAL_READ as usize);
            let at = raw.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
            raw.truncate(at);
            incomplete = true;
        }
        let mut lines = Vec::new();
        for l in raw.split(|b| *b == b'\n') {
            let Ok(l) = std::str::from_utf8(l) else {
                incomplete = true;
                continue;
            };
            let l = l.trim();
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            if l.chars().count() > GLOBAL_LINE_MAX || l.chars().any(char::is_control) || key_of(l).is_none() {
                continue;
            }
            if lines.len() >= GLOBAL_LINES {
                incomplete = true;
                break;
            }
            lines.push(l.to_string());
        }
        GlobalRead { lines, incomplete }
    }

    pub fn global_options(&self) -> Vec<String> {
        self.global_read().lines
    }

    fn file_hash(path: &Path) -> Option<String> {
        use std::io::Read;
        let mut b = Vec::new();
        std::fs::File::open(path).ok()?.take(GLOBAL_READ * 4).read_to_end(&mut b).ok()?;
        Some(hash_hex(&b))
    }

    /// Whether the marked file differs from what Lunaris last wrote (false when it never noted a hash).
    fn edited(&self, key: &str, path: &Path) -> bool {
        match (self.setting(key).hash, Self::file_hash(path)) {
            (Some(was), Some(now)) => was != now,
            (Some(_), None) => true,
            _ => false,
        }
    }

    /// The `mangohud` program in the usual places or on the session's search path (a look at the file only).
    fn installed(&self) -> bool {
        let own = (self.env)("PATH").unwrap_or_default();
        let usual = ["usr/bin", "usr/local/bin"].map(|d| self.etc_root.join(d));
        std::env::split_paths(&own).filter(|d| d.is_absolute()).chain(usual).any(|d| d.join("mangohud").is_file())
    }

    pub fn view(&self, key: &str) -> View {
        let file = self.file_state(key);
        let st = match &file {
            File::Ours { path, .. } => self.effective(key, path),
            _ => self.setting(key),
        };
        let (conf_name, path) = match &file {
            File::NoProgram | File::OddProgram => (None, None),
            File::FolderBlocked { stem, path, .. } | File::Free { stem, path } | File::Ours { stem, path } | File::Foreign { stem, path } => (Some(format!("{stem}.conf")), Some(self.tilde(&path.to_string_lossy()))),
        };
        let changed = matches!(&file, File::Ours { path, .. } if self.edited(key, path));
        let note = match &file {
            File::NoProgram => NO_PROGRAM.to_string(),
            File::OddProgram => ODD_PROGRAM.to_string(),
            File::FolderBlocked { why, .. } => (*why).to_string(),
            File::Foreign { .. } => FOREIGN.to_string(),
            File::Free { .. } => String::new(),
            File::Ours { .. } => REPLACES_NOTE.to_string(),
        };
        // What the owner chose is only shown as set while the file is ours; otherwise it is Off.
        let shown = if matches!(file, File::Ours { .. }) { st } else { Setting::default() };
        View { key: key.to_string(), mode: shown.mode, record: shown.record, state: file.state(), conf_name, path, installed: self.installed(), everywhere: self.everywhere(), config_file_note: self.config_file_note(), launch: LAUNCH, launch_where: STEAM_WHERE, gamescope_note: GAMESCOPE_NOTE, name_hint: NAME_HINT, replaces: REPLACES_NOTE, changed, note }
    }

    // ---- preview and write ----

    pub fn preview(&self, key: &str, mode: Mode, record: bool, now_s: i64) -> Result<Preview, String> {
        let file = self.file_state(key);
        let (stem, path, ours, blocked) = match file {
            File::NoProgram => return Err(NO_PROGRAM.to_string()),
            File::OddProgram => return Err(ODD_PROGRAM.to_string()),
            File::Foreign { .. } => return Err(FOREIGN.to_string()),
            File::FolderBlocked { stem, path, why } => (stem, path, false, Some(why)),
            File::Free { stem, path } => (stem, path, false, None),
            File::Ours { stem, path } => (stem, path, true, None),
        };
        let shown_path = self.tilde(&path.to_string_lossy());
        let off = mode == Mode::Off && !record;
        if off && !ours {
            return Ok(Preview { token: None, action: "nothing", path: shown_path, content: String::new(), changed: false, note: "There is no overlay file for this game, so there is nothing to change.".into() });
        }
        let log_dir = self.log_dir(key).ok_or("This game has no usable key.")?;
        let global = self.global_read();
        let content = if off { String::new() } else { render(mode, record, &log_dir.to_string_lossy(), &global.lines) };
        let partial = (!off && global.incomplete).then(|| format!("Your MangoHud.conf could not be read fully; {} lines were copied.", global.lines.len()));
        if let Some(why) = blocked {
            // Nothing is written; the text is shown for the owner to put in place by hand.
            return Ok(Preview { token: None, action: "by_hand", path: shown_path.clone(), content: self.tilde(&content), changed: false, note: format!("{}{why}. If you want this overlay, copy the text below into {shown_path} yourself. {REPLACES_NOTE}", partial.map(|p| format!("{p} ")).unwrap_or_default()) });
        }
        let changed = ours && self.edited(key, &path);
        if ours && !off && std::fs::read_to_string(&path).is_ok_and(|t| t == content) {
            return Ok(Preview { token: None, action: "nothing", path: shown_path, content: self.tilde(&content), changed: false, note: "The file already says this.".into() });
        }
        let t = token().ok_or("Lunaris could not make a safe request code, so it will not change anything.")?;
        {
            let mut p = lock(&self.pending);
            p.retain(|_, v| now_s - v.at <= PREVIEW_LIFE_S);
            while p.len() >= MAX_PENDING {
                let oldest = p.iter().min_by_key(|(_, v)| v.at).map(|(k, _)| k.clone());
                match oldest {
                    Some(k) => p.remove(&k),
                    None => break,
                };
            }
            let hash = (!off).then(|| hash_hex(content.as_bytes()));
            p.insert(t.clone(), Pending { key: key.to_string(), setting: Setting { mode, record, hash }, remove: off, stem, content: content.clone(), at: now_s });
        }
        let mut note = if off {
            "Lunaris will remove this file, which it made. Your own MangoHud.conf is not touched.".to_string()
        } else {
            format!("Lunaris will write this file, which is only for this game. Your own MangoHud.conf is not touched. ~ stands for your home folder (the file holds the full path). {REPLACES_NOTE}")
        };
        if let Some(p) = &partial {
            note = format!("{p} {note}");
        }
        if changed {
            note = format!("{CHANGED_NOTE} {note}");
        }
        Ok(Preview { token: Some(t), action: if off { "remove" } else { "write" }, path: shown_path, content: self.tilde(&content), changed, note })
    }

    fn log_action(&self, action: &str, target: &str, ok: bool, message: String, now_s: i64) {
        let _ = crate::actionlog::append(&self.paths, &crate::actionlog::ActionEntry { time: now_s, action: action.into(), target: self.tilde(target), freed_bytes: 0, ok, message });
    }

    /// Takes the token (once), looks at the folder and the file again, then writes or removes it.
    pub fn confirm(&self, token: &str, now_s: i64) -> Result<View, String> {
        let p = lock(&self.pending).remove(token).filter(|p| now_s - p.at <= PREVIEW_LIFE_S).ok_or("That request has expired. Open the preview again.")?;
        // The same program must still be the one the preview named, and the folder still a real one.
        let file = self.file_state(&p.key);
        let (stem, path, ours) = match file {
            File::Free { stem, path } => (stem, path, false),
            File::Ours { stem, path } => (stem, path, true),
            File::FolderBlocked { why, .. } => return Err(why.to_string()),
            File::Foreign { .. } => return Err(FOREIGN.to_string()),
            File::NoProgram => return Err(NO_PROGRAM.to_string()),
            File::OddProgram => return Err(ODD_PROGRAM.to_string()),
        };
        if stem != p.stem {
            return Err("The game's program changed since the preview. Open the preview again.".into());
        }
        let target = path.to_string_lossy().into_owned();
        if p.remove {
            if !ours {
                return Err("There is no file of Lunaris's to remove.".into());
            }
            return match std::fs::remove_file(&path) {
                Ok(()) => {
                    self.log_action("game-overlay-remove", &target, true, "Removed the per-game MangoHud file Lunaris had written.".into(), now_s);
                    self.keep(&p.key, Setting::default());
                    Ok(self.view(&p.key))
                }
                Err(e) => {
                    self.log_action("game-overlay-remove", &target, false, format!("Could not remove it: {e}"), now_s);
                    Err("Lunaris could not remove the file.".into())
                }
            };
        }
        if p.setting.record {
            if let Some(d) = self.log_dir(&p.key) {
                use std::os::unix::fs::DirBuilderExt;
                if std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&d).is_err() {
                    return Err("Lunaris could not make the folder for the frame logs.".into());
                }
            }
        }
        if let Some(dir) = path.parent() {
            if std::fs::create_dir_all(dir).is_err() {
                return Err("Lunaris could not make the MangoHud folder.".into());
            }
        }
        // The folder is looked at once more, now that it exists: a real folder or nothing is written.
        if let Folder::Blocked(why) = self.folder() {
            return Err(why.to_string());
        }
        match crate::history::ring::save_bytes(&path, p.content.as_bytes()) {
            Ok(_) => {
                self.log_action("game-overlay-write", &target, true, format!("Wrote the per-game MangoHud file (overlay {:?}, frame history {}).", p.setting.mode, if p.setting.record { "on" } else { "off" }), now_s);
                self.keep(&p.key, p.setting);
                Ok(self.view(&p.key))
            }
            Err(e) => {
                self.log_action("game-overlay-write", &target, false, format!("Could not write it: {e}"), now_s);
                Err("Lunaris could not write the file.".into())
            }
        }
    }

    fn keep(&self, key: &str, s: Setting) {
        // Filed under the stored session key (the one the game has now, or the one it already has settings under).
        let filed = self.settings_key(key);
        let at = filed.clone().unwrap_or_else(|| self.new_key(key));
        let body = {
            let mut m = lock(&self.settings);
            if s == Setting::default() {
                m.remove(&at);
            } else {
                m.insert(at, s);
            }
            while m.len() > MAX_SETTINGS {
                m.pop_first();
            }
            serde_json::to_vec(&*m).ok()
        };
        if let Some(b) = body {
            let _ = crate::history::ring::save_bytes(&self.settings_path, &b);
        }
    }

    // ---- after a session ----

    /// Reads the finished logs of one session (never while a game is open: the caller checks) and deletes them.
    /// A log belongs to the session when the time in its FILE NAME (when MangoHud began it) lies in
    /// `[max(start - 60 s, floor), end]`, `floor` being where the game's previous session ended; the file's own
    /// time only has to be sane (not before it began, not long after the session). A log that was read is deleted,
    /// so it can belong to one session only.
    pub fn read_session(&self, key: &str, start_s: i64, end_s: i64, floor_s: i64, now_s: i64) -> Outcome {
        let Some(dir) = self.log_dir(key) else { return Outcome::None };
        let from = (start_s - LOG_BEFORE_S).max(floor_s);
        let all = frames::list_logs_with(&dir, &*self.off);
        let mine: Vec<&frames::Found> = all.iter().filter(|f| f.stamp_s >= from && f.stamp_s <= end_s && f.mtime_s >= f.stamp_s - 120 && f.mtime_s <= end_s + LOG_AFTER_S).collect();
        let eligible: Vec<&frames::Found> = mine.iter().copied().filter(|f| now_s - f.mtime_s >= STILL_OPEN_S).collect();
        if eligible.is_empty() {
            return if mine.is_empty() { Outcome::None } else { Outcome::Wait };
        }
        let paths: Vec<PathBuf> = eligible.iter().map(|f| f.path.clone()).collect();
        let stats = frames::stats_of_files(&paths);
        for f in &eligible {
            frames::delete_log(&dir, f);
        }
        stats.map_or(Outcome::Empty, Outcome::Done)
    }

    /// Removes logs older than a week from every game's folder.
    pub fn sweep(&self, now_s: i64) -> usize {
        frames::sweep(&self.logs_root(), now_s)
    }

    /// The folder to show when the owner has settings of their own there (derived here, never given by the window).
    pub fn folder_to_open(&self) -> PathBuf {
        let d = self.mangohud_dir();
        if d.is_dir() { d } else { self.config_root.clone() }
    }
}

#[cfg(test)]
#[path = "overlay_tests.rs"]
mod tests;
