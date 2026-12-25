//! One summary line per finished game session, kept for a year (version 5, 6.1). The older state file of
//! twenty sessions stays as it is for the recap; this log is what the Games page and the "runs hotter than
//! before" flag read. Lines are plain JSON, one per line, in a file only the owner can read; the file is
//! rewritten whole (tmp, then rename) when a line is added, so it never grows past the limits below and a
//! cut-off or damaged line is simply dropped when it is read.
//!
//! Game titles are untrusted text: they are cut to 60 characters, stripped of control characters, shown with
//! `textContent` only, and never used in a path. The game key is a short plain string made from the Steam app
//! id, or from the title.

use super::{Record, NAME_CHARS};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const FILE: &str = "game-summaries.jsonl";
/// Lines older than this are dropped when the file is read or written.
pub const KEEP_S: i64 = 365 * 86_400;
/// At most this many lines are kept (the newest).
pub const MAX_LINES: usize = 4000;
/// A bigger file is read from its end only.
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const KEY_CHARS: usize = 70;
/// How many sessions of one game the page asks for at most.
pub const SESSIONS_CAP: usize = 400;

/// The last this-many sessions of a game are compared with the ones before them.
pub const HOT_RECENT: usize = 3;
/// A game needs at least this many earlier sessions (with that reading) before it can be flagged.
pub const HOT_MIN_EARLIER: usize = 6;
/// The last sessions' average temperature must be this many degrees above the earlier median (and every one
/// of the three above it) for the game to be flagged. Five degrees is more than the spread between two
/// ordinary sessions of the same game, and about what a warmer room or a slower fan makes.
pub const HOT_BY: f32 = 5.0;
/// Only sessions of at least this long are compared (menus and loading screens skew the average).
pub const HOT_MIN_SESSION_S: i64 = 15 * 60;
/// Advice speaks only of a game played within this long.
pub const HOT_RECENT_DAYS: i64 = 45;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub key: String,
    pub name: String,
    pub start_s: i64,
    pub duration_s: i64,
    pub cpu_avg: Option<f32>,
    pub cpu_peak: Option<f32>,
    pub gpu_avg: Option<f32>,
    pub gpu_peak: Option<f32>,
    pub mem_peak_kb: Option<u64>,
    pub vram_free_min_mb: Option<u64>,
    /// How many things the check before the session found (None: it was not made).
    pub start_findings: Option<u32>,
    /// Filled after the session from the game's own frame log, when the owner switched recording on.
    pub fps_avg: Option<f32>,
    pub fps_low1: Option<f32>,
    pub frametime_ms_p99: Option<f32>,
    /// Which overlay was set for the game when the session ended (0 off, 1 small, 2 full), so frame rates
    /// are compared only between sessions of the same kind. None: no overlay file of Lunaris's.
    pub overlay: Option<u8>,
    /// How many seconds of samples the frame figures rest on (None: no frame figures).
    pub fps_s: Option<u32>,
}

/// The key the Games page shows for a session recorded under `key` and `name`, as the other sessions in `lines`
/// give it (a game found by title joins a Steam key of the same name). The window sends this key.
pub fn canonical_key(lines: &[Line], key: &str, name: &str, at_s: i64) -> String {
    let probe = Line { key: key.to_string(), name: name.to_string(), start_s: at_s, ..Default::default() };
    let mut all: Vec<Line> = lines.to_vec();
    all.push(probe.clone());
    Canon::new(&all).of(&probe)
}

/// The canonical key of every line, in the order of `lines` (see `canonical_key`).
pub fn canon_keys(lines: &[Line]) -> Vec<String> {
    let canon = Canon::new(lines);
    lines.iter().map(|l| canon.of(l)).collect()
}

/// Every stored key whose sessions count as the game `key` (a canonical key or a stored one), newest session first.
/// `key` itself is always in the list. Per-game state that was filed under a stored key is found through this
/// list, so it follows the game when the canonical key moves.
pub fn stored_keys(lines: &[Line], key: &str) -> Vec<String> {
    let canon = Canon::new(lines);
    let mut wanted: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    wanted.insert(key.to_string());
    for l in lines.iter().filter(|l| l.key == key) {
        wanted.insert(canon.of(l));
    }
    let mut mine: Vec<&Line> = lines.iter().filter(|l| l.key == key || wanted.contains(&canon.of(l))).collect();
    mine.sort_by_key(|l| std::cmp::Reverse(l.start_s));
    let mut out: Vec<String> = Vec::new();
    // What was filed under a shortcut's number that several games share belongs to none of them.
    let shared = |k: &str| shortcut_key(k) && lines.iter().filter(|l| l.key == k && !super::is_launcher(&l.name)).map(|l| canon.of(l)).collect::<std::collections::BTreeSet<_>>().len() > 1;
    for l in mine {
        if !out.contains(&l.key) && (l.key == key || !shared(&l.key)) {
            out.push(l.key.clone());
        }
    }
    if !out.iter().any(|k| k == key) {
        out.push(key.to_string());
    }
    out
}

impl Line {
    pub fn end_s(&self) -> i64 {
        self.start_s + self.duration_s
    }
}

// ---- the key ----

/// The title as lower-case words joined by dashes: letters and digits only, at most 50 characters.
pub fn normalise(title: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in title.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            if gap && !out.is_empty() {
                out.push('-');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
        if out.chars().count() >= 50 {
            break;
        }
    }
    out
}

// Words that start a tail the title keeps changing (a chapter, a build) without the game being another game.
const TAIL_WORDS: [&str; 15] = ["chapter", "ch", "episode", "ep", "act", "part", "level", "stage", "mission", "season", "build", "version", "ver", "patch", "update"];

fn punct_trim(t: &str) -> &str {
    t.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | ':'))
}

fn is_sep(t: &str) -> bool {
    !t.is_empty() && t.chars().all(|c| matches!(c, '-' | '\u{2013}' | '\u{2014}' | '|' | '~' | '\u{b7}' | ':'))
}

/// `v1.4`, `1.4.2`, `v12`: a version. A bare number is not (it may be a sequel: "Portal 2").
fn is_version(t: &str) -> bool {
    let (had_v, rest) = match t.strip_prefix('v') {
        Some(r) => (true, r),
        None => (false, t),
    };
    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '.') && rest.chars().any(|c| c.is_ascii_digit()) && (had_v || rest.contains('.')) && !rest.starts_with('.') && !rest.ends_with('.')
}

fn is_number(t: &str) -> bool {
    (!t.is_empty() && t.len() <= 9 && t.bytes().all(|b| b.is_ascii_digit())) || matches!(t, "i" | "ii" | "iii" | "iv" | "v" | "vi" | "vii" | "viii" | "ix" | "x")
}

/// A frame counter at the end of a title ("- 60 fps", "(59.9 FPS)", "60fps", "- FPS: 60"), which changes all the time.
fn drop_frame_counter(toks: &mut Vec<String>) {
    let rate = |t: &str| !t.is_empty() && t.len() <= 6 && t.chars().all(|c| c.is_ascii_digit() || c == '.') && t.chars().any(|c| c.is_ascii_digit());
    let n = toks.len();
    let cut = if n >= 3 && ((toks[n - 1] == "fps" && rate(&toks[n - 2])) || (toks[n - 2] == "fps" && rate(&toks[n - 1]))) {
        2
    } else if n >= 2 && toks[n - 1].strip_suffix("fps").is_some_and(rate) {
        1
    } else {
        return;
    };
    toks.truncate(n - cut);
    while toks.len() > 1 && toks.last().is_some_and(|t| is_sep(t)) {
        toks.pop();
    }
}

/// The title without the tails that change inside one game, normalised. The pattern list, from the end of the
/// title: a dash or bar; a version (`v1.4`, `1.4.2`); a word of `TAIL_WORDS` with its number ("Chapter 2",
/// "build 12345"); and a whole " - Chapter 2" or " - v1.4" tail (everything from there on). A bare number
/// stays ("Portal 2" is another game than "Portal"). Never empty: a title that is only a tail keeps it.
pub fn title_base(title: &str) -> String {
    let mut toks: Vec<String> = title.split_whitespace().map(|t| punct_trim(t).to_lowercase()).filter(|t| !t.is_empty()).collect();
    if let Some(i) = (1..toks.len()).find(|&i| is_sep(&toks[i - 1]) && (TAIL_WORDS.contains(&toks[i].as_str()) || is_version(&toks[i]))) {
        toks.truncate(i - 1);
    }
    loop {
        let n = toks.len();
        if n >= 2 && (is_sep(&toks[n - 1]) || is_version(&toks[n - 1])) {
            toks.pop();
        } else if n >= 3 && is_number(&toks[n - 1]) && TAIL_WORDS.contains(&toks[n - 2].as_str()) {
            toks.truncate(n - 2);
        } else {
            break;
        }
    }
    drop_frame_counter(&mut toks);
    let base = normalise(&toks.join(" "));
    if base.is_empty() { normalise(title) } else { base }
}

/// A number a non-Steam shortcut gets (2147483648 and above), or none at all (0): shared by everything started
/// through it, so it names no game.
pub fn is_shortcut_number(n: &str) -> bool {
    !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<u64>().is_ok_and(|v| v == 0 || v >= 1 << 31)
}

/// A key kept by an earlier version under a shortcut's number: such a session is told apart by its name.
fn shortcut_key(key: &str) -> bool {
    key.strip_prefix("steam:").is_some_and(is_shortcut_number)
}

/// Whether a session counts by its title rather than by its stored key.
fn by_title(l: &Line) -> bool {
    l.key.starts_with("title:") || (shortcut_key(&l.key) && !title_base(&l.name).is_empty())
}

/// A key that stays the same for one game. `id` is what the session tracker called the game: the window class
/// (`steam_app_1234`), a shared class (`steam_proton`, `gamescope`) or `name:<game>` for a game the Apps page
/// knows. A Steam game is told apart by its app id; anything else by its title (a shared class names no game).
pub fn game_key(id: &str, title: &str) -> String {
    if let Some(n) = id.strip_prefix("steam_app_").filter(|n| !n.is_empty() && n.len() <= 10 && n.bytes().all(|b| b.is_ascii_digit()) && !is_shortcut_number(n)) {
        return format!("steam:{n}");
    }
    if let Some(n) = id.strip_prefix("name:") {
        let n = normalise(n);
        if !n.is_empty() {
            return format!("name:{n}");
        }
    }
    let t = title_base(title);
    format!("title:{}", if t.is_empty() { "unknown".to_string() } else { t })
}

fn clean_name(s: &str) -> String {
    let c: String = s.chars().filter(|c| !c.is_control()).collect();
    c.trim().chars().take(NAME_CHARS).collect()
}

fn clean_key(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric() || matches!(c, ':' | '-' | '_')).take(KEY_CHARS).collect()
}

/// The summary line of a finished session.
pub fn line_of(r: &Record) -> Line {
    Line {
        key: if r.key.is_empty() { game_key("", &r.name) } else { clean_key(&r.key) },
        name: clean_name(&r.name),
        start_s: r.start_s,
        duration_s: r.duration_s,
        cpu_avg: r.cpu_avg,
        cpu_peak: r.cpu_peak,
        gpu_avg: r.gpu_avg,
        gpu_peak: r.gpu_peak,
        mem_peak_kb: r.mem_peak_kb,
        vram_free_min_mb: r.vram_free_min_mb,
        start_findings: r.start_check.as_ref().map(|c| c.len().min(99) as u32),
        ..Default::default()
    }
}

// ---- the file ----

fn sane(f: Option<f32>) -> Option<f32> {
    f.filter(|v| v.is_finite() && (-60.0..=250.0).contains(v))
}

/// Cleans lines read from disk (or built from old state): drops what cannot be a session, trims texts, keeps
/// the newest `MAX_LINES` within a year, oldest first, and one line per (game, start).
pub fn tidy(mut v: Vec<Line>, now_s: i64) -> Vec<Line> {
    v.retain(|l| l.duration_s > 0 && l.start_s > 0 && l.start_s >= now_s - KEEP_S);
    for l in &mut v {
        l.name = clean_name(&l.name);
        l.key = if l.key.is_empty() { game_key("", &l.name) } else { clean_key(&l.key) };
        l.cpu_avg = sane(l.cpu_avg);
        l.cpu_peak = sane(l.cpu_peak);
        l.gpu_avg = sane(l.gpu_avg);
        l.gpu_peak = sane(l.gpu_peak);
        l.fps_avg = l.fps_avg.filter(|f| f.is_finite() && *f >= 0.0);
        l.fps_low1 = l.fps_low1.filter(|f| f.is_finite() && *f >= 0.0);
        l.frametime_ms_p99 = l.frametime_ms_p99.filter(|f| f.is_finite() && *f >= 0.0);
        l.fps_s = l.fps_s.filter(|s| *s <= 4 * 3600 + 600);
        l.overlay = l.overlay.filter(|o| *o <= 2);
    }
    v.sort_by(|a, b| a.start_s.cmp(&b.start_s).then_with(|| a.key.cmp(&b.key)));
    v.dedup_by(|a, b| a.start_s == b.start_s && a.key == b.key);
    let extra = v.len().saturating_sub(MAX_LINES);
    v.drain(..extra);
    v
}

/// What the file holds, tidied; `None` when the file does not exist (so the caller may migrate). An unreadable
/// or damaged file gives an empty list (damaged lines are dropped one by one).
pub fn load(path: &Path, now_s: i64) -> Option<Vec<Line>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().map_or(0, |m| m.len());
    let start = len.saturating_sub(MAX_FILE_BYTES);
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(start)).is_err() || f.take(MAX_FILE_BYTES).read_to_end(&mut buf).is_err() {
        return Some(Vec::new());
    }
    let text = String::from_utf8_lossy(&buf);
    // Read from the middle of the file: the first line is probably cut.
    let body = if start > 0 { text.split_once('\n').map_or("", |x| x.1) } else { &text };
    Some(tidy(body.lines().filter_map(|l| serde_json::from_str::<Line>(l).ok()).collect(), now_s))
}

pub fn save(path: &Path, lines: &[Line]) -> std::io::Result<()> {
    let mut body = Vec::new();
    for l in lines {
        serde_json::to_writer(&mut body, l).map_err(std::io::Error::other)?;
        body.push(b'\n');
    }
    crate::history::ring::save_bytes(path, &body).map(|_| ())
}

/// The lines for a first start of this version: the twenty sessions the older state file holds.
pub fn migrate(records: &[Record], now_s: i64) -> Vec<Line> {
    tidy(records.iter().map(line_of).collect(), now_s)
}

// ---- the page's numbers ----

/// Which key a line counts under. A game found only by its title is told apart by `title_base` (so an older
/// line kept as "game-chapter-2" counts with "game"), joins another title key when it is a whole-word prefix of
/// it (at least two words or ten characters: "Example Racer" and "Example Racer Deluxe" are one game, "Game"
/// and "Gamer Tools" are two), and joins the game of the same name that has a better key (a Steam app id).
/// Nothing is rewritten: the lines keep their stored keys and are mapped when read.
struct Canon {
    prefix: std::collections::BTreeMap<String, String>,
    by_name: std::collections::BTreeMap<String, (i64, String)>,
}

fn title_part(l: &Line) -> String {
    let n = if l.name == super::UNNAMED { String::new() } else { title_base(&l.name) };
    if by_title(l) && !n.is_empty() && l.key != "title:unknown" { n } else { l.key.strip_prefix("title:").unwrap_or("").to_string() }
}

/// The only words that may follow a title for it to be the same game: edition packaging. A sequel (a number or
/// a roman numeral), a remake or a remaster (`remastered`, `remake`, `redux`, `hd` are other products) and any
/// other word keep the two titles apart.
pub const EDITION_WORDS: [&str; 14] = ["deluxe", "ultimate", "gold", "complete", "definitive", "standard", "premium", "collectors", "collector", "edition", "goty", "game", "of", "the"];
// ("year" completes "game of the year")
const EDITION_YEAR: &str = "year";

fn word_prefix(short: &str, long: &str) -> bool {
    let (s, l): (Vec<&str>, Vec<&str>) = (short.split('-').collect(), long.split('-').collect());
    s.len() < l.len() && l[..s.len()] == s[..] && (s.len() >= 2 || short.chars().count() >= 10) && l[s.len()..].iter().all(|w| EDITION_WORDS.contains(w) || *w == EDITION_YEAR)
}

impl Canon {
    fn new(lines: &[Line]) -> Canon {
        let mut by_name: std::collections::BTreeMap<String, (i64, String)> = Default::default();
        for l in lines.iter().filter(|l| !by_title(l)) {
            let e = by_name.entry(title_base(&l.name)).or_insert((l.start_s, l.key.clone()));
            if l.start_s >= e.0 {
                *e = (l.start_s, l.key.clone());
            }
        }
        let mut titles: Vec<String> = lines.iter().filter(|l| by_title(l)).map(title_part).collect();
        titles.sort_by(|a, b| a.chars().count().cmp(&b.chars().count()).then_with(|| a.cmp(b)));
        titles.dedup();
        let mut prefix = std::collections::BTreeMap::new();
        for (i, t) in titles.iter().enumerate() {
            if let Some(root) = titles[..i].iter().find(|s| word_prefix(s, t)) {
                prefix.insert(t.clone(), root.clone());
            }
        }
        Canon { prefix, by_name }
    }

    fn of(&self, l: &Line) -> String {
        if !by_title(l) {
            return l.key.clone();
        }
        let mut t = title_part(l);
        if let Some(r) = self.prefix.get(&t) {
            t = r.clone();
        }
        self.by_name.iter().find(|(n, _)| **n == t).map(|(_, (_, k))| k.clone()).unwrap_or_else(|| format!("title:{t}"))
    }
}

fn group(lines: &[Line]) -> std::collections::BTreeMap<String, Vec<&Line>> {
    let canon = Canon::new(lines);
    let mut g: std::collections::BTreeMap<String, Vec<&Line>> = Default::default();
    for l in lines {
        g.entry(canon.of(l)).or_default().push(l);
    }
    for v in g.values_mut() {
        v.sort_by_key(|l| l.start_s);
    }
    g
}

pub fn median(mut v: Vec<f32>) -> Option<f32> {
    v.retain(|x| x.is_finite());
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    Some(if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 })
}

/// A game that runs clearly hotter than it did.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hotter {
    /// "graphics card" or "processor".
    pub part: &'static str,
    /// The average over the last sessions, and the median of the earlier ones.
    pub recent: f32,
    pub usual: f32,
    pub earlier: u32,
}

/// `sessions` oldest first. Each part (graphics card, processor) is judged on its own: the last three sessions
/// must each average above the earlier median, and their mean must be at least `HOT_BY` above it; at least
/// `HOT_MIN_EARLIER` earlier sessions must have that reading. The part with the bigger rise is reported.
pub fn runs_hotter(all: &[&Line]) -> Option<Hotter> {
    // Short sessions are mostly menus and loading: left out. The last three must come from two days at least.
    let long: Vec<&Line> = all.iter().filter(|l| l.duration_s >= HOT_MIN_SESSION_S).copied().collect();
    let sessions = &long[..];
    if sessions.len() < HOT_RECENT {
        return None;
    }
    let off = crate::timeutil::local_offset_s;
    let days: std::collections::BTreeSet<i64> = sessions[sessions.len() - HOT_RECENT..].iter().map(|l| crate::timeutil::day_of(l.start_s, &off)).collect();
    if days.len() < 2 {
        return None;
    }
    if sessions.len() < HOT_RECENT + HOT_MIN_EARLIER {
        return None;
    }
    let (earlier, recent) = sessions.split_at(sessions.len() - HOT_RECENT);
    let judge = |part: &'static str, avg: fn(&Line) -> Option<f32>| -> Option<Hotter> {
        let e: Vec<f32> = earlier.iter().filter_map(|l| avg(l)).collect();
        let r: Vec<f32> = recent.iter().filter_map(|l| avg(l)).collect();
        if e.len() < HOT_MIN_EARLIER || r.len() < HOT_RECENT {
            return None;
        }
        let usual = median(e.clone())?;
        let mean = r.iter().sum::<f32>() / r.len() as f32;
        (mean - usual >= HOT_BY && r.iter().all(|x| *x > usual)).then_some(Hotter { part, recent: mean, usual, earlier: e.len() as u32 })
    };
    let g = judge("graphics card", |l| l.gpu_avg);
    let c = judge("processor", |l| l.cpu_avg);
    match (g, c) {
        (Some(a), Some(b)) => Some(if b.recent - b.usual > a.recent - a.usual { b } else { a }),
        (a, b) => a.or(b),
    }
}

/// The earlier sessions with frame data that the last one is compared with.
pub const SLOW_PREVIOUS: usize = 5;
/// A session's frame figures count only when they rest on at least this many seconds of samples.
pub const SLOW_MIN_SAMPLES_S: u32 = 60;
/// The last session must average this much below the earlier median to be flagged.
pub const SLOW_BY: f32 = 0.15;

/// A game whose last session ran clearly slower than the five before it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Slower {
    pub last: f32,
    pub usual: f32,
    pub previous: u32,
    /// How far below, in per cent (0 to 100).
    pub below_pct: f32,
}

/// `sessions` oldest first. Only the newest session is judged, and only when it has frame data. It is compared
/// with the median average frame rate of the five sessions before it that also have frame data and were played
/// with the same overlay setting (the overlay itself costs a little, so like is compared with like). Fewer than
/// five such sessions: no judgement.
pub fn ran_slower(sessions: &[&Line]) -> Option<Slower> {
    let (last, earlier) = sessions.split_last()?;
    // Only sessions of 15 minutes or more, whose log held a minute or more of samples, are judged or compared
    // (a menu or a loading screen is not the game running).
    let usable = |l: &Line| l.duration_s >= HOT_MIN_SESSION_S && l.fps_s.is_some_and(|s| s >= SLOW_MIN_SAMPLES_S);
    if !usable(last) {
        return None;
    }
    let last_fps = last.fps_avg.filter(|f| *f > 0.0)?;
    let mut same: Vec<f32> = earlier.iter().rev().filter(|l| usable(l) && l.overlay == last.overlay).filter_map(|l| l.fps_avg).filter(|f| *f > 0.0).take(SLOW_PREVIOUS).collect();
    if same.len() < SLOW_PREVIOUS {
        return None;
    }
    let usual = median(std::mem::take(&mut same))?;
    (last_fps <= usual * (1.0 - SLOW_BY)).then(|| Slower { last: last_fps, usual, previous: SLOW_PREVIOUS as u32, below_pct: ((1.0 - last_fps / usual) * 100.0).clamp(0.0, 100.0) })
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GameRow {
    pub key: String,
    pub name: String,
    pub sessions: u32,
    pub hours: f32,
    pub hours_30d: f32,
    pub first_s: i64,
    pub last_s: i64,
    /// Typical (median) average temperatures over the sessions, where measured.
    pub cpu_typical: Option<f32>,
    pub gpu_typical: Option<f32>,
    pub hotter: Option<Hotter>,
    /// The median of the sessions' average frame rates, where recorded.
    pub fps_typical: Option<f32>,
    pub slower: Option<Slower>,
    /// The other keys this game's sessions are stored under (a link made from an older key still finds the game).
    pub aliases: Vec<String>,
    /// Hours per local week over the last 30 days (only the weeks with play), for the constellation.
    pub weeks_30d: Vec<super::pergame::WeekHours>,
    /// The hottest peak temperature (processor or graphics card) of the sessions of the last 30 days.
    pub hottest_30d: Option<f32>,
}

/// One row per game, the most recently played first.
pub fn list_games(lines: &[Line], now_s: i64) -> Vec<GameRow> {
    let since = now_s - 30 * 86_400;
    let mut rows: Vec<GameRow> = group(lines)
        .into_iter()
        .map(|(key, v)| {
            let newest = v.last().copied().expect("a group is never empty");
            let secs = |f: &dyn Fn(&&Line) -> bool| v.iter().filter(|l| f(l)).map(|l| l.duration_s).sum::<i64>() as f32 / 3600.0;
            let mut aliases: Vec<String> = Vec::new();
            for l in &v {
                if l.key != key && !aliases.contains(&l.key) {
                    aliases.push(l.key.clone());
                }
            }
            let recent: Vec<&Line> = v.iter().copied().filter(|l| l.end_s() >= since).collect();
            GameRow {
                weeks_30d: super::pergame::week_parts(&recent, &crate::timeutil::local_offset_s),
                hottest_30d: recent.iter().flat_map(|l| [l.cpu_peak, l.gpu_peak]).flatten().filter(|t| t.is_finite()).max_by(|a, b| a.total_cmp(b)),
                aliases,
                key,
                name: newest.name.clone(),
                sessions: v.len() as u32,
                hours: secs(&|_| true),
                hours_30d: secs(&|l| l.end_s() >= since),
                first_s: v[0].start_s,
                last_s: newest.end_s(),
                cpu_typical: median(v.iter().filter_map(|l| l.cpu_avg).collect()),
                gpu_typical: median(v.iter().filter_map(|l| l.gpu_avg).collect()),
                hotter: runs_hotter(&v),
                fps_typical: median(v.iter().filter_map(|l| l.fps_avg).collect()),
                slower: ran_slower(&v),
            }
        })
        .collect();
    rows.sort_by(|a, b| b.last_s.cmp(&a.last_s).then_with(|| a.key.cmp(&b.key)));
    rows
}

/// The sessions of one game, newest first (at most `SESSIONS_CAP`).
pub fn sessions_of(lines: &[Line], key: &str) -> Vec<Line> {
    // A stored key (from an older link) is resolved to the game it belongs to now.
    let canon = Canon::new(lines);
    let key = if lines.iter().any(|l| canon.of(l) == key) { key.to_string() } else { lines.iter().find(|l| l.key == key).map_or_else(|| key.to_string(), |l| canon.of(l)) };
    let mut v: Vec<Line> = group(lines).remove(&key).unwrap_or_default().into_iter().cloned().collect();
    v.reverse();
    v.truncate(SESSIONS_CAP);
    v
}

/// What Advice says about games that run hotter than before.
#[derive(Clone, Debug, PartialEq)]
pub struct HotFact {
    pub key: String,
    pub name: String,
    pub hotter: Hotter,
    /// How many other games are flagged too.
    pub others: u32,
}

/// The flagged game played most recently (within `HOT_RECENT_DAYS`), if any.
pub fn hot_fact(lines: &[Line], now_s: i64) -> Option<HotFact> {
    let flagged: Vec<GameRow> = list_games(lines, now_s).into_iter().filter(|r| r.hotter.is_some() && now_s - r.last_s <= HOT_RECENT_DAYS * 86_400).collect();
    let first = flagged.first()?;
    Some(HotFact { key: first.key.clone(), name: first.name.clone(), hotter: first.hotter.clone()?, others: flagged.len() as u32 - 1 })
}

/// What Advice says about a game that ran slower last time.
#[derive(Clone, Debug, PartialEq)]
pub struct SlowFact {
    pub key: String,
    pub name: String,
    pub slower: Slower,
}

/// The flagged game played most recently (within `HOT_RECENT_DAYS`), if any.
pub fn slow_fact(lines: &[Line], now_s: i64) -> Option<SlowFact> {
    list_games(lines, now_s).into_iter().find(|r| r.slower.is_some() && now_s - r.last_s <= HOT_RECENT_DAYS * 86_400).map(|r| SlowFact { key: r.key, name: r.name, slower: r.slower.expect("filtered") })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;

    fn line(key: &str, name: &str, day: i64, gpu: Option<f32>, cpu: Option<f32>) -> Line {
        Line { key: key.into(), name: name.into(), start_s: NOW - day * DAY, duration_s: 3600, gpu_avg: gpu, gpu_peak: gpu.map(|g| g + 5.0), cpu_avg: cpu, cpu_peak: cpu.map(|c| c + 5.0), ..Default::default() }
    }

    #[test]
    fn the_key_is_the_steam_app_id_else_the_normalised_title() {
        assert_eq!(game_key("steam_app_1234", "Anything"), "steam:1234");
        assert_eq!(game_key("steam_app_12x", "Example Racer"), "title:example-racer", "not an app id");
        assert_eq!(game_key("steam_app_", "Example Racer"), "title:example-racer");
        assert_eq!(game_key("steam_proton", "  Example  Racer™: Deluxe!! "), "title:example-racer-deluxe");
        assert_eq!(game_key("steam_proton", "EXAMPLE racer deluxe"), "title:example-racer-deluxe", "case and spacing do not matter");
        assert_eq!(game_key("gamescope", ""), "title:unknown");
        assert_eq!(game_key("name:Example Racer", "x"), "name:example-racer");
        // The shared class alone never names a game.
        assert_ne!(game_key("steam_proton", "A"), game_key("steam_proton", "B"));
    }

    #[test]
    fn a_key_is_short_and_has_no_path_characters() {
        let k = game_key("steam_proton", &format!("../../etc/passwd {}", "x".repeat(300)));
        assert!(k.chars().count() <= 60, "{k}");
        assert!(k.chars().all(|c| c.is_ascii_alphanumeric() || c == ':' || c == '-'), "{k}");
        let unicode = game_key("steam_proton", "ゲーム 夜");
        assert!(unicode.starts_with("title:"));
        assert!(clean_key("a/b\\c..d e").chars().all(|c| c.is_ascii_alphanumeric() || ":-_".contains(c)));
    }

    #[test]
    fn a_session_becomes_a_line_with_the_findings_count_and_empty_frame_fields() {
        let r = Record { key: "steam:7".into(), name: "Example Racer\u{7}".into(), start_s: NOW, duration_s: 900, gpu_avg: Some(70.0), start_check: Some(vec!["a".into(), "b".into()]), ..Default::default() };
        let l = line_of(&r);
        assert_eq!((l.key.as_str(), l.name.as_str(), l.start_findings), ("steam:7", "Example Racer", Some(2)));
        assert_eq!((l.fps_avg, l.fps_low1, l.frametime_ms_p99), (None, None, None));
        assert_eq!(line_of(&Record { name: "X".into(), start_s: 1, duration_s: 1, ..Default::default() }).start_findings, None);
    }

    #[test]
    fn the_file_round_trips_is_private_and_prunes_old_and_surplus_lines() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("s/g.jsonl");
        assert!(load(&f, NOW).is_none(), "no file yet");
        let old = line("title:old", "Old", 400, None, None);
        let new = line("steam:1", "New", 3, Some(60.0), None);
        save(&f, &[old, new.clone()]).unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(load(&f, NOW).unwrap(), vec![new.clone()], "a line over a year old is dropped");
        let many: Vec<Line> = (0..MAX_LINES as i64 + 50).map(|i| Line { start_s: NOW - 360 * DAY + i * 60, ..new.clone() }).collect();
        save(&f, &many).unwrap();
        let got = load(&f, NOW).unwrap();
        assert_eq!(got.len(), MAX_LINES);
        assert_eq!(got.last().unwrap().start_s, many.last().unwrap().start_s, "the newest are kept");
    }

    #[test]
    fn damage_and_odd_lines_are_dropped_one_by_one() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("g.jsonl");
        let good = serde_json::to_string(&line("steam:1", "A", 2, Some(60.0), None)).unwrap();
        std::fs::write(&f, format!("not json\n{good}\n{{\"start_s\":5}}\n{{\"key\":\"x\",\"start_s\":{},\"duration_s\":-3}}\n{{\"name\":\"B\",\"start_s\":{},\"duration_s\":60,\"gpu_avg\":1e30}}\n{}", NOW - 5, NOW - 4, &good[..20])).unwrap();
        let got = load(&f, NOW).unwrap();
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[1].key, "title:b", "a missing key is made from the title");
        assert_eq!(got[1].gpu_avg, None, "an absurd temperature is dropped");
        std::fs::write(&f, [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(load(&f, NOW).unwrap(), vec![]);
    }

    #[test]
    fn a_big_file_is_read_from_its_end_only() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("g.jsonl");
        let l = serde_json::to_string(&line("steam:1", "A", 2, Some(60.0), None)).unwrap();
        let n = (MAX_FILE_BYTES as usize / (l.len() + 1)) + 500;
        std::fs::write(&f, format!("{l}\n").repeat(n)).unwrap();
        assert_eq!(load(&f, NOW).unwrap().len(), 1, "all the same line: one is left, and nothing breaks");
    }

    #[test]
    fn the_twenty_old_sessions_are_migrated_by_title() {
        let rs: Vec<Record> = (0..3).map(|i| Record { name: "Example Racer".into(), start_s: NOW - i * DAY, duration_s: 600, gpu_peak: Some(70.0), ..Default::default() }).collect();
        let m = migrate(&rs, NOW);
        assert_eq!(m.len(), 3);
        assert!(m.iter().all(|l| l.key == "title:example-racer" && l.gpu_peak == Some(70.0)));
        assert!(m[0].start_s < m[2].start_s, "oldest first");
    }

    #[test]
    fn a_title_keyed_game_joins_the_steam_game_of_the_same_name() {
        let lines = vec![line("title:example-racer", "Example Racer", 30, Some(60.0), None), line("steam:9", "Example Racer", 1, Some(61.0), None), line("title:other", "Other", 2, None, None)];
        let rows = list_games(&lines, NOW);
        assert_eq!(rows.len(), 2);
        let r = rows.iter().find(|r| r.key == "steam:9").unwrap();
        assert_eq!((r.sessions, r.hours.round() as i32), (2, 2));
        assert_eq!(sessions_of(&lines, "steam:9").len(), 2);
        assert_eq!(r.aliases, ["title:example-racer"], "the older stored key is listed as another name of the game");
        assert_eq!(sessions_of(&lines, "title:example-racer").len(), 2, "a link made from the stored key still finds the game");
        assert!(sessions_of(&lines, "nothing:here").is_empty());
        assert_eq!(stored_keys(&lines, "steam:9"), ["steam:9", "title:example-racer"]);
        assert_eq!(stored_keys(&lines, "title:example-racer").len(), 2);
    }

    #[test]
    fn the_list_is_by_last_played_with_hours_and_the_last_30_days() {
        let lines = vec![line("steam:1", "A", 50, Some(60.0), Some(50.0)), line("steam:1", "A", 10, Some(70.0), Some(52.0)), line("steam:2", "B", 3, None, None), line("steam:3", "C", 20, None, None)];
        let rows = list_games(&lines, NOW);
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["B", "A", "C"]);
        let a = &rows[1];
        assert_eq!((a.sessions, a.hours, a.hours_30d), (2, 2.0, 1.0));
        assert_eq!((a.gpu_typical, a.cpu_typical), (Some(65.0), Some(51.0)));
        assert_eq!(rows[0].gpu_typical, None);
        assert!(list_games(&[], NOW).is_empty());
    }

    #[test]
    fn a_row_carries_the_last_30_days_by_week_and_the_hottest_peak() {
        let lines = vec![line("steam:1", "A", 50, Some(60.0), Some(50.0)), line("steam:1", "A", 10, Some(70.0), Some(52.0)), line("steam:1", "A", 9, Some(66.0), None)];
        let rows = list_games(&lines, NOW);
        let r = &rows[0];
        assert!(!r.weeks_30d.is_empty() && r.weeks_30d.len() <= 2);
        let hours: f32 = r.weeks_30d.iter().map(|w| w.hours).sum();
        assert_eq!(hours, r.hours_30d, "the weeks add up to the last 30 days");
        assert!(r.hottest_30d.is_some_and(|t| t >= 70.0), "the session of 50 days ago is not counted: {:?}", r.hottest_30d);
        let none = list_games(&[line("steam:2", "B", 50, None, None)], NOW);
        assert!(none[0].weeks_30d.is_empty() && none[0].hottest_30d.is_none());
    }

    fn series(early: &[f32], recent: &[f32]) -> Vec<Line> {
        let all: Vec<f32> = early.iter().chain(recent).copied().collect();
        let n = all.len() as i64;
        all.iter().enumerate().map(|(i, t)| line("steam:1", "A", n - i as i64, Some(*t), Some(50.0))).collect()
    }

    #[test]
    fn a_game_is_flagged_only_with_six_earlier_sessions_and_a_clear_rise_in_all_three() {
        let steady = [68.0, 70.0, 69.0, 71.0, 68.0, 70.0];
        let lines = series(&steady, &[76.0, 77.0, 78.0]);
        let h = runs_hotter(&group(&lines)["steam:1"]).unwrap();
        assert_eq!(h.part, "graphics card");
        assert_eq!((h.usual, h.earlier), (69.5, 6));
        assert!((h.recent - 77.0).abs() < 0.01);
        // five earlier sessions are not enough
        assert!(runs_hotter(&group(&series(&steady[..5], &[80.0, 80.0, 80.0]))["steam:1"]).is_none());
        // one of the three is not above the usual
        assert!(runs_hotter(&group(&series(&steady, &[69.0, 82.0, 84.0]))["steam:1"]).is_none());
        // a rise of 4.9 degrees is within the usual spread
        assert!(runs_hotter(&group(&series(&steady, &[74.4, 74.4, 74.4]))["steam:1"]).is_none());
        // exactly the threshold counts
        assert!(runs_hotter(&group(&series(&steady, &[74.5, 74.5, 74.5]))["steam:1"]).is_some());
    }

    #[test]
    fn the_processor_is_judged_too_and_a_part_without_readings_is_skipped() {
        let mut lines = series(&[60.0; 6], &[60.0; 3]);
        for (i, l) in lines.iter_mut().enumerate() {
            l.gpu_avg = None;
            l.cpu_avg = Some(if i >= 6 { 70.0 } else { 55.0 });
        }
        assert_eq!(runs_hotter(&group(&lines)["steam:1"]).unwrap().part, "processor");
        // readings missing in the recent sessions: no judgement
        let mut few = lines.clone();
        few[8].cpu_avg = None;
        assert!(runs_hotter(&group(&few)["steam:1"]).is_none());
    }

    #[test]
    fn advice_speaks_of_the_most_recently_played_flagged_game_within_45_days() {
        let steady = [68.0, 70.0, 69.0, 71.0, 68.0, 70.0];
        let lines = series(&steady, &[78.0, 78.0, 78.0]);
        let f = hot_fact(&lines, NOW).unwrap();
        assert_eq!((f.key.as_str(), f.others), ("steam:1", 0));
        assert!(hot_fact(&lines, NOW + 60 * DAY).is_none(), "not played for a long while");
        assert!(hot_fact(&[], NOW).is_none());
    }

    #[test]
    fn the_median_of_nothing_is_nothing() {
        assert_eq!(median(vec![]), None);
        assert_eq!(median(vec![f32::NAN]), None);
        assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(vec![4.0, 1.0]), Some(2.5));
    }

    fn fps_line(day: i64, fps: Option<f32>, overlay: Option<u8>) -> Line {
        Line { fps_avg: fps, fps_s: fps.map(|_| 600), overlay, ..line("steam:1", "A", day, None, None) }
    }

    fn fps_series(vals: &[(Option<f32>, Option<u8>)]) -> Vec<Line> {
        let n = vals.len() as i64;
        vals.iter().enumerate().map(|(i, (f, o))| fps_line(n - i as i64, *f, *o)).collect()
    }

    fn slow(lines: &[Line]) -> Option<Slower> {
        ran_slower(&group(lines)["steam:1"])
    }

    #[test]
    fn a_game_ran_slower_when_the_last_session_is_15_percent_under_the_median_of_the_five_before() {
        let five = [Some(80.0), Some(60.0), Some(70.0), Some(72.0), Some(68.0)].map(|f| (f, Some(0)));
        let mut v = five.to_vec();
        v.push((Some(59.5), Some(0)));
        let s = slow(&fps_series(&v)).unwrap();
        assert_eq!((s.usual, s.previous), (70.0, 5));
        assert!((s.last - 59.5).abs() < 0.01 && (s.below_pct - 15.0).abs() < 0.1, "{s:?}");
        // exactly 15 % counts, 14 % does not
        v[5].0 = Some(59.5);
        assert!(slow(&fps_series(&v)).is_some());
        v[5].0 = Some(60.2);
        assert!(slow(&fps_series(&v)).is_none());
    }

    #[test]
    fn slower_needs_five_earlier_sessions_with_frame_data_of_the_same_overlay_kind() {
        let base = [(Some(70.0), Some(2)); 5];
        let mut v = base.to_vec();
        v.push((Some(40.0), Some(2)));
        assert!(slow(&fps_series(&v)).is_some());
        // only four earlier ones
        assert!(slow(&fps_series(&v[1..])).is_none());
        // a session without frame data does not count towards the five
        let mut gap = base.to_vec();
        gap.insert(2, (None, Some(2)));
        gap.push((Some(40.0), Some(2)));
        assert!(slow(&fps_series(&gap)).is_some(), "six earlier sessions, five with data");
        gap.remove(0);
        assert!(slow(&fps_series(&gap)).is_none(), "now only four with data");
        // sessions played with another overlay setting are not compared
        let mut other = vec![(Some(70.0), Some(0)); 5];
        other.push((Some(40.0), Some(2)));
        assert!(slow(&fps_series(&other)).is_none());
        let mut mixed = vec![(Some(70.0), Some(0)), (Some(70.0), Some(2)), (Some(70.0), Some(2)), (Some(70.0), Some(2)), (Some(70.0), Some(2)), (Some(70.0), Some(2))];
        mixed.push((Some(40.0), Some(2)));
        assert!(slow(&fps_series(&mixed)).is_some(), "the one other kind is skipped, five of the same kind remain");
        // no overlay file of ours (None) is its own kind
        let mut none = vec![(Some(70.0), None); 5];
        none.push((Some(40.0), None));
        assert!(slow(&fps_series(&none)).is_some());
    }

    #[test]
    fn short_sessions_and_short_logs_are_not_judged_and_do_not_count_as_earlier_ones() {
        let mut v = fps_series(&[(Some(70.0), Some(1)), (Some(70.0), Some(1)), (Some(70.0), Some(1)), (Some(70.0), Some(1)), (Some(70.0), Some(1)), (Some(40.0), Some(1))]);
        assert!(slow(&v).is_some());
        // the last session was ten minutes (menus, a loading screen)
        v[5].duration_s = 10 * 60;
        assert!(slow(&v).is_none(), "ten minutes is not judged");
        v[5].duration_s = 15 * 60;
        assert!(slow(&v).is_some(), "fifteen minutes is");
        // the log behind the last session held under a minute of samples
        v[5].fps_s = Some(59);
        assert!(slow(&v).is_none());
        v[5].fps_s = Some(60);
        assert!(slow(&v).is_some());
        // an earlier short session or short log does not count among the five
        let mut w = v.clone();
        w[2].duration_s = 5 * 60;
        assert!(slow(&w).is_none(), "only four usable earlier sessions");
        let mut x = v.clone();
        x[3].fps_s = Some(10);
        assert!(slow(&x).is_none());
        // a line with frame figures but no note of how long (nothing writes this now) is not trusted
        let mut y = v.clone();
        y[4].fps_s = None;
        assert!(slow(&y).is_none());
    }

    #[test]
    fn only_the_last_session_is_judged_and_it_must_have_frame_data() {
        let mut v = vec![(Some(70.0), Some(1)); 5];
        v.push((Some(30.0), Some(1)));
        v.push((None, Some(1)));
        assert!(slow(&fps_series(&v)).is_none(), "the newest session has no frame data");
        let mut ok = vec![(Some(70.0), Some(1)); 6];
        ok.push((Some(65.0), Some(1)));
        assert!(slow(&fps_series(&ok)).is_none(), "a small dip is not enough");
        assert!(ran_slower(&[]).is_none());
    }

    #[test]
    fn advice_speaks_of_a_slower_game_played_within_45_days_and_the_list_shows_the_typical_rate() {
        let mut v = vec![(Some(70.0), Some(0)); 5];
        v.push((Some(40.0), Some(0)));
        let lines = fps_series(&v);
        let f = slow_fact(&lines, NOW).unwrap();
        assert_eq!((f.key.as_str(), f.slower.previous), ("steam:1", 5));
        assert!(slow_fact(&lines, NOW + 60 * DAY).is_none());
        assert!(slow_fact(&[], NOW).is_none());
        let row = &list_games(&lines, NOW)[0];
        assert_eq!(row.fps_typical, Some(70.0));
        assert!(list_games(&[line("steam:2", "B", 1, None, None)], NOW)[0].fps_typical.is_none());
    }

    #[test]
    fn frame_fields_survive_the_file_and_absurd_ones_are_dropped() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("g.jsonl");
        let ok = Line { fps_avg: Some(72.5), fps_low1: Some(55.0), frametime_ms_p99: Some(18.2), overlay: Some(1), ..line("steam:1", "A", 2, None, None) };
        let bad = Line { fps_avg: Some(-3.0), fps_low1: Some(f32::INFINITY), start_s: NOW - 5, ..line("steam:1", "A", 2, None, None) };
        save(&f, &[ok.clone(), bad]).unwrap();
        let got = load(&f, NOW).unwrap();
        assert_eq!(got[0], ok);
        assert_eq!((got[1].fps_avg, got[1].fps_low1), (None, None));
    }

    #[test]
    fn two_different_non_latin_titles_are_two_games() {
        let a = game_key("steam_proton", "ゲーム 夜");
        let b = game_key("steam_proton", "ゲーム 朝");
        assert_ne!(a, b);
        let lines: Vec<Line> = [("ゲーム 夜", &a), ("ゲーム 朝", &b)].iter().map(|(n, k)| Line { key: clean_key(k), name: n.to_string(), start_s: NOW - DAY, duration_s: 3600, ..Default::default() }).collect();
        assert_eq!(list_games(&lines, NOW).len(), 2, "the key survives the cleaning");
        assert_ne!(clean_key(&a), clean_key(&b));
        assert_ne!(game_key("steam_proton", "Игра один"), game_key("steam_proton", "Игра два"));
    }

    #[test]
    fn version_and_chapter_tails_are_one_game_and_a_longer_name_is_another() {
        for t in ["Game", "Game - Chapter 2", "Game v1.4", "Game 1.4.2", "Game (build 12345)", "Game \u{2013} Episode IV", "Game Chapter 3", "Game - v2"] {
            assert_eq!(game_key("steam_proton", t), "title:game", "{t}");
        }
        assert_ne!(game_key("steam_proton", "Portal 2"), game_key("steam_proton", "Portal"), "a sequel is another game");
        assert_eq!(game_key("x", "Chapter 2"), "title:chapter-2", "a title that is only a tail keeps it");
        assert_eq!(game_key("x", "Half-Life 2: Episode One"), "title:half-life-2-episode-one");
        // lines kept under old split keys count together, nothing rewritten
        let lines = vec![line("title:game", "Game", 5, None, None), line("title:game-chapter-2", "Game - Chapter 2", 3, None, None), line("title:game-v1-4", "Game v1.4", 2, None, None), line("title:gamer-tools", "Gamer Tools", 1, None, None)];
        let rows = list_games(&lines, NOW);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows.iter().find(|r| r.key == "title:game").unwrap().sessions, 3);
        assert_eq!(rows.iter().find(|r| r.key == "title:gamer-tools").unwrap().sessions, 1);
    }

    #[test]
    fn a_title_key_joins_another_when_it_is_a_whole_word_prefix_of_two_words_or_ten_characters() {
        let l = |k: &str, n: &str| line(k, n, 2, None, None);
        let rows = list_games(&[l("title:example-racer", "Example Racer"), l("title:example-racer-deluxe-edition", "Example Racer Deluxe Edition")], NOW);
        assert_eq!(rows.len(), 1, "two words");
        let rows = list_games(&[l("title:supergames", "Supergames"), l("title:supergames-deluxe", "Supergames Deluxe")], NOW);
        assert_eq!(rows.len(), 1, "ten characters");
        let rows = list_games(&[l("title:game", "Game"), l("title:game-of-war", "Game of War")], NOW);
        assert_eq!(rows.len(), 2, "one short word is not enough");
        let rows = list_games(&[l("title:example-racer", "Example Racer"), l("title:example-racers-club", "Example Racers Club")], NOW);
        assert_eq!(rows.len(), 2, "whole words only");
    }

    #[test]
    fn runs_hotter_needs_sessions_of_fifteen_minutes_on_two_different_days() {
        let mk = |n: usize, same_day: bool, dur: i64| -> Vec<Line> {
            (0..n)
                .map(|i| {
                    let hot = i >= n - 3;
                    let start = if same_day && hot { NOW - 10 * 3600 + (i as i64) * 3 * 3600 / 2 } else { NOW - (n as i64 - i as i64) * DAY };
                    Line { key: "steam:1".into(), name: "G".into(), start_s: start - start % DAY + 12 * 3600 + if same_day && hot { (i as i64 % 3) * 1800 } else { 0 }, duration_s: if hot { dur } else { 3600 }, gpu_avg: Some(if hot { 80.0 } else { 60.0 }), ..Default::default() }
                })
                .collect()
        };
        let flag = |v: &Vec<Line>| runs_hotter(&v.iter().collect::<Vec<_>>());
        assert!(flag(&mk(10, false, 3600)).is_some());
        assert!(flag(&mk(10, true, 3600)).is_none(), "three sessions on one day are one hot evening");
        assert!(flag(&mk(10, false, 600)).is_none(), "ten-minute sessions are menus");
    }

    #[test]
    fn a_sequel_a_remaster_or_any_other_tail_is_another_game_but_edition_words_are_not() {
        let rows = |a: (&str, &str), b: (&str, &str)| {
            let l = |k: &str, n: &str| line(k, n, 2, None, None);
            list_games(&[l(a.0, a.1), l(b.0, b.1)], NOW).len()
        };
        assert_eq!(rows(("title:dark-souls", "Dark Souls"), ("title:dark-souls-iii", "Dark Souls III")), 2);
        assert_eq!(rows(("title:half-life", "Half-Life"), ("title:half-life-2", "Half-Life 2")), 2);
        assert_eq!(rows(("title:borderlands", "Borderlands"), ("title:borderlands-2", "Borderlands 2")), 2);
        assert_eq!(rows(("title:example-racer", "Example Racer"), ("title:example-racer-remastered", "Example Racer Remastered")), 2);
        assert_eq!(rows(("title:example-racer", "Example Racer"), ("title:example-racer-hd", "Example Racer HD")), 2);
        assert_eq!(rows(("title:example-racer", "Example Racer"), ("title:example-racer-deluxe-edition", "Example Racer Deluxe Edition")), 1);
        assert_eq!(rows(("title:example-racer", "Example Racer"), ("title:example-racer-game-of-the-year-edition", "Example Racer Game of the Year Edition")), 1);
        assert_eq!(rows(("title:example-racer", "Example Racer"), ("title:example-racer-deluxe-2", "Example Racer Deluxe 2")), 2, "a number in the tail");
    }
}
