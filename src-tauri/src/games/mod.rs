//! Game session recap (spec 6.7). A tracker looks at the windows (`hyprctl clients -j` and `monitors -j`,
//! read only, on a worker, never on the sampler thread) and at the sampler's readings; a game session is the
//! time any game window is fullscreen on a workspace that is on show (the focus may be on another screen). A session ends after two minutes without one, and is kept only if it lasted
//! at least five minutes. The last twenty are kept in a small file.
//!
//! Nothing here can raise a notification, play a sound or show anything: the module has no access to the
//! alert hub except one "a game is open" flag it sets (so other quiet notices wait). A test reads this
//! source to keep it that way.

pub mod appid;
pub mod exe;
pub mod frames;
pub mod overlay;
pub mod pergame;
pub mod summary;

use crate::runner::Runner;
use crate::sample::gpu::GpuKind;
use crate::sample::Sample;
use crate::worker::{self, Flight};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

pub const PROBE_EVERY_S: i64 = 60;
pub const PROBE_EVERY_OPEN_S: i64 = 30;
/// After this many failed probes in a row with no session open, probing slows right down.
pub const FAILS_BEFORE_SLOW: u32 = 5;
pub const PROBE_EVERY_SLOW_S: i64 = 600;
/// A session ends after this long without seeing its game fullscreen.
pub const GAP_S: i64 = 120;
/// A session shorter than this is dropped.
pub const MIN_S: i64 = 300;
pub const KEEP: usize = 20;
pub const NAME_CHARS: usize = 60;
/// The recap card is shown for sessions that ended within this long.
pub const CARD_WINDOW_S: i64 = 86_400;
/// The compositor's tool, by its full path: never found through a search path.
pub const HYPRCTL: &str = "/usr/bin/hyprctl";
pub const FILE: &str = "game-sessions.json";

// ---- reading the window ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub class: String,
    pub title: String,
    /// 0 none, 1 maximized, 2 fullscreen (Hyprland's own numbers).
    pub fullscreen: u8,
    /// The window's process (Hyprland's `pid`), where it said one.
    pub pid: Option<i64>,
}

/// One window of `hyprctl clients -j`, with where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Client {
    pub window: Window,
    pub workspace: i64,
}

/// `hyprctl clients -j`: a list of windows. `None` when the text is not such a list. A window that is not
/// mapped or is hidden is left out.
pub fn parse_clients(text: &str) -> Option<Vec<Client>> {
    let v: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    let list = v.as_array()?;
    Some(
        list.iter()
            .filter(|c| c.get("mapped").and_then(|m| m.as_bool()).unwrap_or(true) && !c.get("hidden").and_then(|m| m.as_bool()).unwrap_or(false))
            .filter_map(|c| {
                let class = c.get("class")?.as_str()?.to_string();
                let window = Window { class, title: c.get("title").and_then(|t| t.as_str()).unwrap_or("").to_string(), fullscreen: c.get("fullscreen").and_then(|f| f.as_u64()).unwrap_or(0).min(9) as u8, pid: c.get("pid").and_then(|p| p.as_i64()).filter(|p| *p > 1) };
                Some(Client { window, workspace: c.get("workspace")?.get("id")?.as_i64()? })
            })
            .collect(),
    )
}

/// `hyprctl monitors -j`: the workspaces currently on show (each monitor's active one, and a special
/// workspace that is open on it). `None` when the text is not a list of monitors.
pub fn parse_shown(text: &str) -> Option<Vec<i64>> {
    let v: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    let mut ids = Vec::new();
    for m in v.as_array()? {
        if let Some(id) = m.get("activeWorkspace").and_then(|w| w.get("id")).and_then(|i| i.as_i64()) {
            ids.push(id);
        }
        let special = m.get("specialWorkspace");
        if special.and_then(|w| w.get("name")).and_then(|n| n.as_str()).is_some_and(|n| !n.is_empty()) {
            if let Some(id) = special.and_then(|w| w.get("id")).and_then(|i| i.as_i64()) {
                ids.push(id);
            }
        }
    }
    Some(ids)
}

/// The game, if any window on a shown workspace is one. `keep` (the game of the open session) wins when
/// two games are fullscreen at once, so the session does not flip between them.
pub fn pick_game(clients: &[Client], shown: &[i64], known: &[KnownGame], keep: Option<&str>) -> Option<Game> {
    pick_game_pid(clients, shown, known, keep).map(|x| x.0)
}

/// Like `pick_game`, with the process of the game's window (0 when unknown).
pub fn pick_game_pid(clients: &[Client], shown: &[i64], known: &[KnownGame], keep: Option<&str>) -> Option<(Game, i64)> {
    let found: Vec<(Game, i64)> = clients.iter().filter(|c| shown.contains(&c.workspace)).filter_map(|c| recognise(&c.window, known).map(|g| { let p = g.pid.unwrap_or(0); (g, p) })).collect();
    keep.and_then(|k| found.iter().find(|g| g.0.id == k)).or(found.first()).cloned()
}

/// A game the Apps page lists: its name and the program (executable or launcher) names it is known by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownGame {
    pub name: String,
    pub programs: Vec<String>,
}

/// A game being played: `id` tells two games apart, `name` is what is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Game {
    pub id: String,
    pub name: String,
    /// The window's process, for reading the Steam app id once per session.
    pub pid: Option<i64>,
}

fn cut(s: &str) -> String {
    let clean: String = s.chars().filter(|c| !c.is_control()).collect();
    clean.trim().chars().take(NAME_CHARS).collect()
}

/// What a shortcut's game is called while its window has no title.
pub(crate) const UNNAMED: &str = "Unnamed game";

/// Launchers, by the name their window carries. A launcher is never a game: it holds nothing back and has no hours.
const LAUNCHERS: [&str; 15] = ["battle-net", "battle-net-login", "ea", "ea-app", "ea-desktop", "ubisoft-connect", "uplay", "epic-games-launcher", "epic-games-store", "gog-galaxy", "rockstar-games-launcher", "rockstar-games-social-club", "riot-client", "hoyoplay", "amazon-games"];

fn is_launcher(name: &str) -> bool {
    LAUNCHERS.contains(&summary::title_base(name).as_str())
}

/// The window class of a game started through a shortcut: its number is shared by all that is started through it.
fn shortcut_class(id: &str) -> Option<&str> {
    let class = id.split('#').next().unwrap_or(id);
    class.strip_prefix("steam_app_").filter(|n| summary::is_shortcut_number(n)).map(|_| class)
}

/// Whether a window is a game: fullscreen (1 or 2), not a launcher, and either a Steam or Proton game, gamescope, or something the Apps
/// page already lists as a game (by its name in the class or the title).
pub fn recognise(w: &Window, known: &[KnownGame]) -> Option<Game> {
    if w.fullscreen != 1 && w.fullscreen != 2 {
        return None;
    }
    let class = w.class.trim();
    if is_launcher(&w.title) {
        return None;
    }
    let shown = |fallback: &str| {
        let t = cut(&w.title);
        if t.is_empty() { cut(fallback) } else { t }
    };
    // A shortcut's games are told apart by their process, which stays while the title changes.
    if shortcut_class(class).is_some() {
        return Some(Game { id: format!("{class}#{}", w.pid.unwrap_or(0)), name: shown(UNNAMED), pid: w.pid });
    }
    if class.starts_with("steam_app_") || class == "steam_proton" || class == "gamescope" {
        return Some(Game { id: class.to_string(), name: shown(class), pid: w.pid });
    }
    let (c, t) = (class.to_lowercase(), w.title.trim().to_lowercase());
    // The window must be that game's own: its class holds one of the program names the Apps page knows, or
    // its title IS the game's name. A title that merely mentions the name (a video, a web page) is not enough.
    known
        .iter()
        .filter(|k| k.name.chars().count() >= 4 && !is_launcher(&k.name))
        .find(|k| t == k.name.trim().to_lowercase() || k.programs.iter().any(|p| p.chars().count() >= 4 && c.contains(&p.to_lowercase())))
        .map(|k| Game { id: format!("name:{}", k.name.to_lowercase()), name: cut(&k.name), pid: w.pid })
}

// ---- the record ----

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// Which game this is (a Steam app id, else the title), for the year of summaries; empty in older files.
    pub key: String,
    pub name: String,
    pub start_s: i64,
    pub duration_s: i64,
    pub cpu_peak: Option<f32>,
    pub cpu_avg: Option<f32>,
    pub gpu_peak: Option<f32>,
    pub gpu_avg: Option<f32>,
    pub mem_peak_kb: Option<u64>,
    pub vram_free_min_mb: Option<u64>,
    /// Frame rate from the game's own overlay log, read after the session ended (None: not recorded).
    pub fps_avg: Option<f32>,
    pub fps_low1: Option<f32>,
    /// What the before-you-play check found when the session opened, as plain lines (None: it was not made;
    /// empty: all clear). Shown only in the recap, never during the game.
    pub start_check: Option<Vec<String>>,
}

impl Record {
    pub fn end_s(&self) -> i64 {
        self.start_s + self.duration_s
    }
}

/// What one sampler reading adds to a session.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub cpu_temp: Option<f32>,
    pub gpu_temp: Option<f32>,
    pub mem_used_kb: Option<u64>,
    pub vram_free_mb: Option<u64>,
}

/// The reading in a sample: the hottest graphics card, and the free video memory of the one with the most. While the
/// only separate card sleeps there is none: the little a built-in chip has would pass for it. A card that sleeps
/// beside a separate one that is awake is not the one the game runs on.
pub fn reading_of(s: &Sample) -> Reading {
    let gpu_temp = s.gpus.iter().filter_map(|g| g.temp_c).fold(None, |a: Option<f32>, t| Some(a.map_or(t, |x| x.max(t))));
    let big = s.gpus.iter().filter(|g| g.vram_total_mb.is_some_and(|t| t > 0)).max_by_key(|g| g.vram_total_mb);
    Reading {
        cpu_temp: s.cpu.temp_c,
        gpu_temp,
        mem_used_kb: Some(s.mem.used_kb).filter(|m| *m > 0),
        vram_free_mb: big.filter(|b| b.kind == GpuKind::Discrete || !s.gpus.iter().any(|g| g.asleep && g.kind == GpuKind::Discrete)).and_then(|g| Some(g.vram_total_mb?.saturating_sub(g.vram_used_mb?))),
    }
}

#[derive(Default)]
struct Sum {
    peak: Option<f32>,
    total: f64,
    secs: f64,
}

impl Sum {
    /// `secs`: for how long the reading stands.
    fn add(&mut self, v: Option<f32>, secs: f64) {
        if let Some(v) = v.filter(|v| v.is_finite()) {
            self.peak = Some(self.peak.map_or(v, |p| p.max(v)));
            self.total += v as f64 * secs;
            self.secs += secs;
        }
    }
    fn avg(&self) -> Option<f32> {
        (self.secs > 0.0).then(|| (self.total / self.secs) as f32)
    }
}

struct Open {
    game: Game,
    /// The Steam app id read from the game's process (once), which names the game better than its title.
    app_id: Option<String>,
    start_s: i64,
    last_seen_s: i64,
    cpu: Sum,
    gpu: Sum,
    mem_peak_kb: Option<u64>,
    vram_free_min_mb: Option<u64>,
    start_check: Option<Vec<String>>,
    /// What one look at the game's process found its program to be.
    program: appid::Program,
}

impl Open {
    /// The key and name this session is recorded under. Without a title the program names it; without either it
    /// stands alone, so that two games nobody can name never become one.
    fn key_and_name(&self) -> (String, String) {
        let name = match &self.program {
            appid::Program::Name(p) if self.game.name == UNNAMED => cut(p.strip_prefix("wine-").unwrap_or(p)),
            _ => self.game.name.clone(),
        };
        let key = match &self.app_id {
            Some(a) => format!("steam:{a}"),
            None if name == UNNAMED => format!("title:unnamed-{}", self.start_s),
            None => summary::game_key(&self.game.id, &name),
        };
        (key, name)
    }
}

/// The pure session logic, on an injected clock.
#[derive(Default)]
pub struct Tracker {
    open: Option<Open>,
    /// When the last reading was.
    fed_ms: Option<i64>,
}

impl Tracker {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// When the open session began: tells a new session from the one before.
    fn open_since(&self) -> Option<i64> {
        self.open.as_ref().map(|o| o.start_s)
    }

    fn open_id(&self) -> Option<String> {
        self.open.as_ref().map(|o| o.game.id.clone())
    }

    fn close(&mut self) -> Option<Record> {
        let o = self.open.take()?;
        let duration = o.last_seen_s - o.start_s;
        let (key, name) = o.key_and_name();
        (duration >= MIN_S).then(|| Record {
            key,
            name,
            start_s: o.start_s,
            duration_s: duration,
            cpu_peak: o.cpu.peak,
            cpu_avg: o.cpu.avg(),
            gpu_peak: o.gpu.peak,
            gpu_avg: o.gpu.avg(),
            mem_peak_kb: o.mem_peak_kb,
            vram_free_min_mb: o.vram_free_min_mb,
            fps_avg: None,
            fps_low1: None,
            start_check: o.start_check,
        })
    }

    /// One look at the window. `Some(game)`: a game is fullscreen now. `None`: it is not, or the look failed
    /// (a failed look counts as "not seen", so a session ends only after two minutes of it).
    /// Returns a record when a session ended and was long enough.
    pub fn observe(&mut self, now_s: i64, game: Option<Game>) -> Option<Record> {
        match game {
            Some(g) => {
                // A shortcut's game that restarted itself (a new process, the same name) is still the same game.
                let named = |old: &Game| old.name != UNNAMED && g.name != UNNAMED;
                let same_name = |old: &Game| summary::title_base(&old.name) == summary::title_base(&g.name);
                let restarted = |old: &Game| shortcut_class(&g.id).is_some() && shortcut_class(&old.id) == shortcut_class(&g.id) && named(old) && same_name(old);
                // With no process number a shortcut's games share one id: two different names are two games.
                let other = |old: &Game| shortcut_class(&g.id).is_some() && g.pid.is_none() && named(old) && !same_name(old);
                if let Some(o) = self.open.as_mut().filter(|o| (o.game.id == g.id && !other(&o.game)) || restarted(&o.game)) {
                    // The first real title that appears is the game's name from then on.
                    if o.game.name == UNNAMED {
                        o.game.name = g.name.clone();
                    }
                    o.game.id = g.id.clone();
                    o.game.pid = g.pid;
                    o.last_seen_s = now_s;
                    return None;
                }
                // Another game straight after: the earlier session ends where it was last seen.
                let finished = self.close();
                self.open = Some(Open { game: g, app_id: None, start_s: now_s, last_seen_s: now_s, cpu: Sum::default(), gpu: Sum::default(), mem_peak_kb: None, vram_free_min_mb: None, start_check: None, program: appid::Program::Unknown });
                finished
            }
            None if self.open.as_ref().is_some_and(|o| now_s - o.last_seen_s >= GAP_S) => self.close(),
            None => None,
        }
    }

    /// Keeps what the start check found with the open session of `id` (ignored when that session is gone).
    pub fn set_start_check(&mut self, id: &str, lines: Vec<String>) {
        if let Some(o) = self.open.as_mut().filter(|o| o.game.id == id) {
            o.start_check = Some(lines);
        }
    }

    /// The window's process of the open session `id`, and whether its Steam app id is still to be looked for.
    fn look_at(&self, id: &str) -> Option<(i64, bool)> {
        let o = self.open.as_ref().filter(|o| o.game.id == id)?;
        let want = o.app_id.is_none() && !o.game.id.starts_with("steam_app_");
        Some((o.game.pid.filter(|p| *p > 1)?, want))
    }

    /// The key and name the open session `id` will be recorded under (the Steam app id once it is known).
    fn final_key(&self, id: &str) -> Option<(String, String)> {
        let o = self.open.as_ref().filter(|o| o.game.id == id)?;
        Some(o.key_and_name())
    }

    /// Keeps what the program of the open session `id` was found to be.
    pub fn set_program(&mut self, id: &str, program: &appid::Program) {
        if let Some(o) = self.open.as_mut().filter(|o| o.game.id == id) {
            o.program = program.clone();
        }
    }

    /// The open session's start, key and program: a title that appears later moves the key.
    fn keyed(&self) -> Option<(i64, String, appid::Program)> {
        self.open.as_ref().map(|o| (o.start_s, o.key_and_name().0, o.program.clone()))
    }

    /// Keeps the app id read for the open session of `id` (ignored when that session is gone).
    pub fn set_app_id(&mut self, id: &str, app: String) {
        if let Some(o) = self.open.as_mut().filter(|o| o.game.id == id) {
            o.app_id = Some(app);
        }
    }

    /// A sampler reading (while a session is open).
    pub fn feed(&mut self, t_ms: i64, r: Reading) {
        let secs = crate::sampler::stands_for(&mut self.fed_ms, t_ms);
        let Some(o) = self.open.as_mut() else { return };
        o.cpu.add(r.cpu_temp, secs);
        o.gpu.add(r.gpu_temp, secs);
        o.mem_peak_kb = o.mem_peak_kb.max(r.mem_used_kb);
        o.vram_free_min_mb = match (o.vram_free_min_mb, r.vram_free_mb) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
}

// ---- the small file ----

pub fn load_records(path: &std::path::Path) -> Vec<Record> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let mut v: Vec<Record> = serde_json::from_str(&text).unwrap_or_default();
    v.retain(|r| r.duration_s > 0 && r.start_s > 0);
    for r in &mut v {
        r.name = cut(&r.name);
    }
    v.sort_by_key(|r| std::cmp::Reverse(r.start_s));
    v.truncate(KEEP);
    v
}

pub fn save_records(path: &std::path::Path, records: &[Record]) -> std::io::Result<()> {
    let body = serde_json::to_vec(&records[..records.len().min(KEEP)]).map_err(std::io::Error::other)?;
    crate::history::ring::save_bytes(path, &body).map(|_| ())
}

// ---- the plain words of a recap ----

pub fn duration_text(s: i64) -> String {
    let m = (s + 30) / 60;
    if m >= 60 { format!("{} h {:02} min", m / 60, m % 60) } else { format!("{m} min") }
}

pub fn recap_text(r: &Record, cpu_limit: Option<f64>, gpu_limit: Option<f64>) -> String {
    let mut t = format!("{} was played for {}.", r.name, duration_text(r.duration_s));
    let temp = |label: &str, avg: Option<f32>, peak: Option<f32>| match (avg, peak) {
        (Some(a), Some(p)) => Some(format!(" The {label} averaged {a:.0} °C and peaked at {p:.0} °C.")),
        _ => None,
    };
    if let Some(x) = temp("processor", r.cpu_avg, r.cpu_peak) {
        t.push_str(&x);
    }
    if let Some(x) = temp("graphics card", r.gpu_avg, r.gpu_peak) {
        t.push_str(&x);
    }
    if let Some(m) = r.mem_peak_kb {
        t.push_str(&format!(" Memory in use peaked at {:.1} GB.", m as f64 / 1_048_576.0));
    }
    if let Some(v) = r.vram_free_min_mb {
        t.push_str(&format!(" The least free video memory was {:.1} GB.", v as f64 / 1024.0));
    }
    if let (Some(a), Some(l)) = (r.fps_avg, r.fps_low1) {
        t.push_str(&format!(" It averaged {a:.0} frames per second, and {l:.0} for its slowest 1 % of samples."));
        if r.duration_s > frames::LOG_SECONDS {
            t.push_str(" Frame rate is measured for the first 4 hours of a session.");
        }
    }
    if let Some(lines) = &r.start_check {
        if lines.is_empty() {
            t.push_str(" When you started: all clear.");
        } else {
            t.push_str(&format!(" When you started: {}", lines.join(" ")));
        }
    }
    // A judgement only when a temperature went over its alert level.
    for (label, peak, limit) in [("processor", r.cpu_peak, cpu_limit), ("graphics card", r.gpu_peak, gpu_limit)] {
        if let (Some(p), Some(l)) = (peak, limit) {
            if p as f64 > l {
                t.push_str(&format!(" The {label} reached {p:.0} °C, above its alert level of {l:.0} °C."));
            }
        }
    }
    t
}

// ---- the worker ----

type NamesFn = Arc<dyn Fn() -> Vec<KnownGame> + Send + Sync>;
type OpenFn = Arc<dyn Fn(bool) + Send + Sync>;
/// Run once on the worker when a session opens: the plain lines of the start check (None when it could not run).
/// Gets the process of the game's window, when it is known.
type StartCheckFn = Arc<dyn Fn(Option<u32>) -> Option<Vec<String>> + Send + Sync>;

/// A finished session whose frame log is waiting to be read.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct PendingFrames {
    /// The key the overlay knows the game by (the one the window shows).
    key: String,
    /// The key the session was recorded under (to find its summary line).
    rec_key: String,
    start_s: i64,
    end_s: i64,
    /// Where the game's previous session ended.
    floor_s: i64,
}

pub const PENDING_FILE: &str = "game-frames-pending.json";
const PENDING_MAX: usize = 20;

/// The waiting reads kept from the last run (those of the last week, at most `PENDING_MAX`).
fn load_pending(path: &std::path::Path, now_s: i64) -> Vec<PendingFrames> {
    let mut v: Vec<PendingFrames> = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    v.retain(|p| !p.key.is_empty() && p.key.len() <= 80 && p.rec_key.len() <= 80 && now_s - p.end_s < frames::SWEEP_AFTER_S);
    v.truncate(PENDING_MAX);
    v
}

fn save_pending(path: &std::path::Path, list: &[PendingFrames]) -> std::io::Result<()> {
    let body = serde_json::to_vec(&list[..list.len().min(PENDING_MAX)]).map_err(std::io::Error::other)?;
    crate::history::ring::save_bytes(path, &body).map(|_| ())
}

/// A pending read is given up on after this long.
const FRAMES_GIVE_UP_S: i64 = 6 * 3600;

#[derive(Default)]
struct Pace {
    last: Option<i64>,
    fails: u32,
}

pub struct Games {
    runner: Arc<dyn Runner>,
    names: NamesFn,
    on_open: OpenFn,
    start_check: StartCheckFn,
    path: PathBuf,
    tracker: Mutex<Tracker>,
    records: Mutex<Vec<Record>>,
    /// The year of one-line summaries (version 5), and the file they live in.
    lines: Arc<Mutex<Vec<summary::Line>>>,
    lines_path: PathBuf,
    pace: Mutex<Pace>,
    /// The in-game overlay's files and frame logs (None in tests that do not need it).
    overlay: Option<Arc<overlay::Overlay>>,
    /// Sessions whose frame logs still have to be read (in memory only; read when no game is open).
    frames_pending: Mutex<Vec<PendingFrames>>,
    pending_path: PathBuf,
    flight: Arc<AtomicBool>,
    /// When the last look was made (any outcome); the hub asks for a fresh one before a quiet notice.
    last_probe_s: AtomicI64,
    off: AtomicBool,
    /// A look has succeeded since the start: this desktop can say which window is fullscreen.
    seen_ok: AtomicBool,
    gate_busy: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl Games {
    pub fn new(runner: Arc<dyn Runner>, path: PathBuf, names: impl Fn() -> Vec<KnownGame> + Send + Sync + 'static, on_open: impl Fn(bool) + Send + Sync + 'static) -> Games {
        let records = load_records(&path);
        // The summary log sits next to the state file. The first time, it is made from the twenty sessions
        // the state file holds, so nothing is lost.
        let lines_path = path.with_file_name(summary::FILE);
        let pending_path = path.with_file_name(PENDING_FILE);
        let now = crate::now_s();
        let lines = summary::load(&lines_path, now).unwrap_or_else(|| {
            let migrated = summary::migrate(&records, now);
            if !migrated.is_empty() {
                let _ = summary::save(&lines_path, &migrated);
            }
            migrated
        });
        Games { lines: Arc::new(Mutex::new(lines)), lines_path, runner, names: Arc::new(names), on_open: Arc::new(on_open), start_check: Arc::new(|_| None), path, tracker: Mutex::new(Tracker::default()), records: Mutex::new(records), pace: Mutex::new(Pace::default()), overlay: None, frames_pending: Mutex::new(load_pending(&pending_path, now)), pending_path, flight: Arc::new(AtomicBool::new(false)), last_probe_s: AtomicI64::new(i64::MIN), off: AtomicBool::new(false), seen_ok: AtomicBool::new(false), gate_busy: Arc::new(|| false) }
    }

    pub fn with_gate_busy(mut self, f: impl Fn() -> bool + Send + Sync + 'static) -> Games {
        self.gate_busy = Arc::new(f);
        self
    }

    /// The check made once when a session opens, kept with the session for its recap. It runs on the probe
    /// worker with no lock held, never on the sampler thread.
    pub fn with_start_check(mut self, f: impl Fn(Option<u32>) -> Option<Vec<String>> + Send + Sync + 'static) -> Games {
        self.start_check = Arc::new(f);
        self
    }

    /// The overlay and frame-history part: the program of each game is learned, and finished logs are read.
    pub fn with_overlay(mut self, o: Arc<overlay::Overlay>) -> Games {
        // The overlay files a game's state under a stored session key and finds it again through the summaries.
        o.follow_lines(self.lines.clone());
        self.overlay = Some(o);
        self
    }

    pub fn overlay(&self) -> Option<&Arc<overlay::Overlay>> {
        self.overlay.as_ref()
    }

    pub fn is_open(&self) -> bool {
        self.tracker.lock().unwrap_or_else(|e| e.into_inner()).is_open()
    }

    /// Every summary line of the last year, oldest first.
    pub fn summaries(&self) -> Vec<summary::Line> {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn recent(&self) -> Vec<Record> {
        self.records.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// What the played games are called here, for the app's other lists: under `steam:<number>`, and under the file
    /// name of the game's program in lower case (left out when two games share it).
    pub fn known_names(&self) -> Vec<(String, String)> {
        // Oldest first and the open session last: the newest name stays.
        let open = { let t = self.tracker.lock().unwrap_or_else(|e| e.into_inner()); t.open_id().and_then(|id| t.final_key(&id)) };
        let by_key: HashMap<String, String> = self.summaries().into_iter().map(|l| (l.key, l.name)).chain(open).filter(|(_, n)| !n.trim().is_empty() && n != UNNAMED).collect();
        let mut by_program: HashMap<String, Option<String>> = HashMap::new();
        for (key, stem) in self.overlay.iter().flat_map(|o| o.exes.programs()) {
            let Some(name) = by_key.get(&key) else { continue };
            by_program.entry(stem.strip_prefix("wine-").unwrap_or(&stem).to_lowercase()).and_modify(|n| if n.as_ref() != Some(name) { *n = None }).or_insert_with(|| Some(name.clone()));
        }
        let programs: Vec<(String, String)> = by_program.into_iter().filter_map(|(k, n)| Some((k, n?))).collect();
        by_key.into_iter().filter(|(k, _)| k.starts_with("steam:")).chain(programs).collect()
    }

    /// The newest session that ended within a day (for the recap card).
    pub fn latest_within_a_day(&self, now_s: i64) -> Option<Record> {
        self.recent().into_iter().find(|r| r.end_s() <= now_s && now_s - r.end_s() <= CARD_WINDOW_S)
    }

    /// Every sampler reading: only adds numbers to an open session (a lock and a few comparisons).
    pub fn feed(&self, s: &Sample) {
        let mut t = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        if t.is_open() {
            t.feed(s.t_ms, reading_of(s));
        }
    }

    fn gap(&self, open: bool) -> i64 {
        let fails = self.pace.lock().unwrap_or_else(|e| e.into_inner()).fails;
        if open {
            PROBE_EVERY_OPEN_S
        } else if fails >= FAILS_BEFORE_SLOW {
            PROBE_EVERY_SLOW_S
        } else {
            PROBE_EVERY_S
        }
    }

    /// Called on every sampler tick: only decides, on the injected clock; the probe runs on one worker.
    pub fn tick(self: &Arc<Self>, now_s: i64) {
        if self.off.load(Ordering::Relaxed) {
            return;
        }
        let gap = self.gap(self.is_open());
        {
            let mut p = self.pace.lock().unwrap_or_else(|e| e.into_inner());
            if !worker::every(&mut p.last, now_s, gap) {
                return;
            }
        }
        // While a password window is open nothing runs; the turn is kept.
        if (self.gate_busy)() {
            self.pace.lock().unwrap_or_else(|e| e.into_inner()).last = None;
            return;
        }
        let Some(flight) = Flight::take(&self.flight) else { return };
        let me = self.clone();
        worker::spawn("game-probe", move || {
            let _flight = flight;
            me.probe(now_s);
        });
    }

    /// The hub is about to send a quiet notice: make sure the last look is not older than `max_age_s`
    /// (a game started a moment ago is then known). Runs on the caller's worker, never on the sampler
    /// thread, and holds no lock while hyprctl runs. A look that cannot run changes nothing.
    pub fn refresh_if_stale(&self, now_s: i64, max_age_s: i64) {
        let last = self.last_probe_s.load(Ordering::SeqCst);
        if self.off.load(Ordering::Relaxed) || (last != i64::MIN && now_s >= last && now_s - last < max_age_s) || (self.gate_busy)() {
            return;
        }
        let Some(_flight) = Flight::take(&self.flight) else {
            // A look is running right now: wait a moment for it (no lock held), it is as good as ours.
            for _ in 0..40 {
                if !self.flight.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            return;
        };
        self.probe(now_s);
    }

    /// Whether a fullscreen game can be seen on this desktop (only Hyprland says so). Looks once when nobody has yet;
    /// `None` when that cannot be done just now. Runs on the caller's worker.
    pub fn can_see(&self, now_s: i64) -> Option<bool> {
        if !self.seen_ok.load(Ordering::Relaxed) {
            self.refresh_if_stale(now_s, PROBE_EVERY_S);
        }
        if self.seen_ok.load(Ordering::Relaxed) {
            Some(true)
        } else {
            (self.off.load(Ordering::Relaxed) || self.last_probe_s.load(Ordering::SeqCst) != i64::MIN).then_some(false)
        }
    }

    /// One look (called on the worker).
    pub fn probe(&self, now_s: i64) {
        let cmd = |what: &str| self.runner.run(&[HYPRCTL.to_string(), what.into(), "-j".into()]);
        let seen = match cmd("clients") {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // No Hyprland tools here: this feature stays silently off.
                self.off.store(true, Ordering::Relaxed);
                return;
            }
            Err(_) => None,
            Ok(o) if o.status == 0 => parse_clients(&String::from_utf8_lossy(&o.stdout)).and_then(|clients| match cmd("monitors") {
                Ok(m) if m.status == 0 => parse_shown(&String::from_utf8_lossy(&m.stdout)).map(|shown| (clients, shown)),
                _ => None,
            }),
            Ok(_) => None,
        };
        if seen.is_some() {
            self.seen_ok.store(true, Ordering::Relaxed);
        }
        {
            let mut p = self.pace.lock().unwrap_or_else(|e| e.into_inner());
            p.fails = if seen.is_some() { 0 } else { p.fails.saturating_add(1) };
        }
        // `seen`: None = the look failed (counts as "not seen"); Some = every window and the workspaces on show.
        let keep = self.tracker.lock().unwrap_or_else(|e| e.into_inner()).open_id();
        let picked = seen.and_then(|(mut clients, shown)| {
            // A launcher window under another title ("Friends", settings) is known by its program.
            clients.retain(|c| !(matches!(c.window.fullscreen, 1 | 2) && shown.contains(&c.workspace) && c.window.pid.is_some_and(|p| appid::is_launcher(&self.proc_dir(), p, appid::my_uid()))));
            let any_fullscreen = clients.iter().any(|c| matches!(c.window.fullscreen, 1 | 2) && shown.contains(&c.workspace));
            let names = if any_fullscreen { (self.names)() } else { Vec::new() };
            pick_game_pid(&clients, &shown, &names, keep.as_deref())
        });
        let game = picked.map(|p| p.0);
        let (finished, open, opened) = {
            let mut t = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            let before = t.open_since();
            let was = t.keyed();
            let f = t.observe(now_s, game);
            // The same session under a new key: its program is learned there too.
            if let (Some((s, old, _)), Some((s2, key, program)), Some(o)) = (was, t.keyed(), &self.overlay) {
                if s == s2 && old != key {
                    o.learn(&key, &program, now_s);
                }
            }
            let after = t.open_since().and_then(|s| (Some(s) != before).then(|| t.open_id()).flatten());
            // A session that began with this look (a first one, or another game straight after).
            (f, t.is_open(), after)
        };
        if let Some(r) = finished {
            // The one-line summary (kept for a year): added and written outside every lock but the one that holds the list.
            let mut line = summary::line_of(&r);
            if let Some(o) = &self.overlay {
                // Which overlay was on, so a later comparison is between like and like; and a log to read. The
                // overlay files a game under a stored session key and finds it through the summaries, so the key
                // the session was recorded under is the one to ask with.
                let skey = line.key.clone();
                line.overlay = o.active_mode(&skey);
                if o.recording(&skey) || o.log_dir(&skey).is_some_and(|d| d.is_dir()) {
                    // Where this game's previous session ended: a log from before that is not this session's.
                    let same = {
                        let l = self.lines.lock().unwrap_or_else(|e| e.into_inner());
                        summary::stored_keys(&l, &skey)
                    };
                    let floor_s = self.lines.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|l| same.contains(&l.key) && l.start_s < r.start_s).map(summary::Line::end_s).max().unwrap_or(0);
                    self.frames_pending.lock().unwrap_or_else(|e| e.into_inner()).push(PendingFrames { key: skey.clone(), rec_key: skey, start_s: r.start_s, end_s: r.end_s(), floor_s });
                    self.save_pending();
                }
            }
            let lines = {
                let mut v = self.lines.lock().unwrap_or_else(|e| e.into_inner());
                v.push(line);
                *v = summary::tidy(std::mem::take(&mut *v), now_s);
                v.clone()
            };
            let _ = summary::save(&self.lines_path, &lines);
            let snapshot = {
                let mut v = self.records.lock().unwrap_or_else(|e| e.into_inner());
                v.insert(0, r);
                v.truncate(KEEP);
                v.clone()
            };
            // Written outside every lock; a failed write only means the list is lost at the next restart.
            let _ = save_records(&self.path, &snapshot);
        }
        // Frame logs of finished sessions are read only while no game is open.
        if !open {
            self.read_pending_frames(now_s);
        }
        // The hub hears at once; the start check (which reads the processes and may take a second) comes after,
        // with no lock held, and only its result goes back into the session.
        self.last_probe_s.store(now_s, Ordering::SeqCst);
        (self.on_open)(open);
        if let Some(id) = &opened {
            // Once per session, no lock held: one look at the game's own process says which Steam game it is
            // and which program it is (the name MangoHud's settings file is called after). The program is
            // learned under the key the session will be recorded under, as the window shows it.
            let look = self.tracker.lock().unwrap_or_else(|e| e.into_inner()).look_at(id);
            if let Some((pid, want_app)) = look {
                let seen = appid::inspect(&self.proc_dir(), pid, appid::my_uid(), want_app);
                let fin = {
                    let mut t = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(app) = seen.app_id {
                        t.set_app_id(id, app);
                    }
                    t.set_program(id, &seen.program);
                    t.final_key(id)
                };
                if let (Some(o), Some((key, _name))) = (&self.overlay, fin) {
                    o.learn(&key, &seen.program, now_s);
                }
            }
        }
        if let Some(id) = opened {
            let pid = self.tracker.lock().unwrap_or_else(|e| e.into_inner()).look_at(&id).and_then(|l| u32::try_from(l.0).ok());
            if let Some(lines) = (self.start_check)(pid) {
                self.tracker.lock().unwrap_or_else(|e| e.into_inner()).set_start_check(&id, lines);
            }
        }
    }

    /// Reads the logs of finished sessions (on the probe worker, no lock held while a file is read) and puts
    /// the numbers into the summary line and the recap. A log still being written waits for a later look; the
    /// list of waiting reads is kept in a small file, so quitting Lunaris does not lose them.
    fn read_pending_frames(&self, now_s: i64) {
        let Some(o) = &self.overlay else { return };
        let mut todo: Vec<PendingFrames> = std::mem::take(&mut *self.frames_pending.lock().unwrap_or_else(|e| e.into_inner()));
        if todo.is_empty() {
            return;
        }
        // Oldest first, so a log is offered to the session it began in before a later one.
        todo.sort_by_key(|p| p.start_s);
        let mut again = Vec::new();
        for p in todo {
            match o.read_session(&p.key, p.start_s, p.end_s, p.floor_s, now_s) {
                overlay::Outcome::Done(stats) => self.put_frames(&p, stats),
                overlay::Outcome::Wait if now_s - p.end_s < FRAMES_GIVE_UP_S => again.push(p),
                _ => {}
            }
        }
        *self.frames_pending.lock().unwrap_or_else(|e| e.into_inner()) = again;
        self.save_pending();
        o.sweep(now_s);
    }

    fn save_pending(&self) {
        let list = self.frames_pending.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if list.is_empty() && !self.pending_path.exists() {
            return;
        }
        let _ = save_pending(&self.pending_path, &list);
    }

    /// The key the window shows for a game recorded under `key` (the overlay is looked up by it).
    pub fn canon_key(&self, key: &str, name: &str, at_s: i64) -> String {
        let lines = self.lines.lock().unwrap_or_else(|e| e.into_inner());
        summary::canonical_key(&lines, key, name, at_s)
    }

    /// The process list's folder: `/proc`, or where a test put one.
    fn proc_dir(&self) -> PathBuf {
        self.overlay.as_ref().map_or_else(|| PathBuf::from("/proc"), |o| o.proc_root().to_path_buf())
    }

    fn put_frames(&self, p: &PendingFrames, s: frames::Stats) {
        let lines = {
            let mut v = self.lines.lock().unwrap_or_else(|e| e.into_inner());
            let Some(l) = v.iter_mut().find(|l| l.key == p.rec_key && l.start_s == p.start_s) else { return };
            l.fps_s = Some((s.rows as i64 * frames::LOG_INTERVAL_MS / 1000).clamp(0, u32::MAX as i64) as u32);
            l.fps_avg = Some(s.fps_avg);
            l.fps_low1 = Some(s.fps_low1);
            l.frametime_ms_p99 = Some(s.frametime_ms_p99);
            v.clone()
        };
        let _ = summary::save(&self.lines_path, &lines);
        let snapshot = {
            let mut v = self.records.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(r) = v.iter_mut().find(|r| r.key == p.rec_key && r.start_s == p.start_s) {
                r.fps_avg = Some(s.fps_avg);
                r.fps_low1 = Some(s.fps_low1);
            }
            v.clone()
        };
        let _ = save_records(&self.path, &snapshot);
    }

    #[cfg(test)]
    fn wait_idle(&self) {
        for _ in 0..500 {
            if !self.flight.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the probe never finished");
    }
}

#[cfg(test)]
mod tests;
