//! The timeline itself: the kept notes and the things read at the time of asking, merged, sorted and bounded.
//! Pure but for `read_actions`, which reads the end of the action log.

use super::*;
use crate::actionlog::{ActionEntry, ALERT_ACTION};

/// Events a window may hold at most.
pub const MAX_EVENTS: usize = 1500;
/// How much of the end of the action log is read.
const ACTION_TAIL: u64 = 1024 * 1024;
/// How much of the end of the package log is read.
pub const PKG_TAIL: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Default)]
pub struct Timeline {
    pub events: Vec<Event>,
    pub from_s: i64,
    pub to_s: i64,
    /// When the noting of apps, start-up, drive, power and crashes began (0: not yet).
    pub noting_since: i64,
    /// More events than fit: the oldest were left out.
    pub capped: bool,
}

/// The window's days, held to 1..=30.
pub fn clamp_days(days: Option<u32>) -> i64 {
    i64::from(days.unwrap_or(14)).clamp(1, MAX_WINDOW_DAYS)
}

fn base(name: &str) -> String {
    let n = name.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    cut(n, 60)
}

/// Package runs from the log's text: the transactions after one command, as one event.
pub fn package_runs(text: &str, from: i64, to: i64) -> Vec<Event> {
    #[derive(Default)]
    struct Run {
        t: i64,
        up: Vec<String>,
        inst: Vec<String>,
        rem: Vec<String>,
    }
    let mut out = Vec::new();
    let mut run = Run::default();
    let mut tx = Run::default();
    let flush = |run: &mut Run, out: &mut Vec<Event>| {
        let r = std::mem::take(run);
        if r.t == 0 || r.up.len() + r.inst.len() + r.rem.len() == 0 || r.t < from || r.t > to {
            return;
        }
        let word = |n: usize, w: &str| format!("{w} {n} package{}", if n == 1 { "" } else { "s" });
        let mut parts = Vec::new();
        if !r.up.is_empty() {
            parts.push(word(r.up.len(), "updated"));
        }
        if !r.inst.is_empty() {
            parts.push(word(r.inst.len(), "installed"));
        }
        if !r.rem.is_empty() {
            parts.push(word(r.rem.len(), "removed"));
        }
        let mut title = parts.join(", ");
        title[..1].make_ascii_uppercase();
        let names: Vec<String> = r.up.iter().chain(&r.inst).chain(&r.rem).cloned().collect();
        out.push(Event { t: r.t, kind: K_UPDATES.into(), title, detail: names_text(&names), page: if r.up.is_empty() { "apps".into() } else { "advice".into() }, arg: None });
    };
    for line in text.lines() {
        let Some(rest) = line.strip_prefix('[') else { continue };
        let Some((stamp, rest)) = rest.split_once("] [") else { continue };
        let Some((source, msg)) = rest.split_once("] ") else { continue };
        match source {
            "PACMAN" if msg.starts_with("Running ") => {
                flush(&mut run, &mut out);
                tx = Run::default();
            }
            "ALPM" if msg == "transaction started" => tx = Run::default(),
            "ALPM" if msg == "transaction completed" => {
                if let Some(t) = crate::updates::pacmanlog::parse_stamp(stamp) {
                    run.t = t;
                    run.up.append(&mut tx.up);
                    run.inst.append(&mut tx.inst);
                    run.rem.append(&mut tx.rem);
                }
            }
            "ALPM" => {
                let Some((verb, tail)) = msg.split_once(' ') else { continue };
                let name = cut(tail.split(' ').next().unwrap_or(""), 60);
                if name.is_empty() {
                    continue;
                }
                match verb {
                    "upgraded" | "downgraded" | "reinstalled" => tx.up.push(name),
                    "installed" => tx.inst.push(name),
                    "removed" => tx.rem.push(name),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    flush(&mut run, &mut out);
    out
}

/// The action log's lines in a window as events: alerts raised, and what Lunaris itself did.
pub fn action_events(entries: &[ActionEntry], from: i64, to: i64) -> Vec<Event> {
    entries
        .iter()
        .filter(|e| e.time >= from && e.time <= to)
        .map(|e| {
            if e.action == ALERT_ACTION {
                return Event { t: e.time, kind: K_ALERTS.into(), title: cut(&e.message, 120), detail: "An alert Lunaris raised.".into(), page: "history".into(), arg: None };
            }
            let what = match e.action.as_str() {
                "trash" | "leftover-trash" => "Moved to the trash",
                "clean" => "Cleaned",
                a => &cut(a, 30),
            };
            let (what, page) = (what.to_string(), if matches!(e.action.as_str(), "trash" | "leftover-trash" | "clean") { "cleanup" } else { "logs" });
            let title = if e.ok { format!("{what}: {}", base(&e.target)) } else { format!("{what} failed: {}", base(&e.target)) };
            let trashed = matches!(e.action.as_str(), "trash" | "leftover-trash");
            let detail = if e.ok && trashed {
                // An older version wrote the size of what it moved as if that was free.
                if e.freed_bytes > 0 { crate::actionlog::moved_text(e.freed_bytes) } else { e.message.split_once(". ").map_or(String::new(), |(_, size)| cut(size, 160)) }
            } else if e.ok && e.action == "clean" && e.freed_bytes == 0 && !e.message.starts_with("Done.") {
                // Nothing came back yet, or not known: the line says why.
                cut(&e.message, 160)
            } else if e.ok && e.freed_bytes > 0 { format!("Freed {}.", crate::size::bytes(e.freed_bytes)) } else if e.ok { String::new() } else { cut(&e.message, 160) };
            Event { t: e.time, kind: K_ACTIONS.into(), title, detail, page: page.into(), arg: None }
        })
        .collect()
}

/// The end of the action log (the last megabyte, from its first whole line).
pub fn read_actions(paths: &crate::paths::Paths) -> Vec<ActionEntry> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(crate::actionlog::log_path(paths)) else { return Vec::new() };
    let len = f.metadata().map_or(0, |m| m.len());
    let start = len.saturating_sub(ACTION_TAIL);
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(start)).is_err() || f.take(ACTION_TAIL).read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let body = if start > 0 { text.split_once('\n').map_or("", |x| x.1) } else { &text };
    body.lines().filter_map(|l| serde_json::from_str::<ActionEntry>(l).ok()).collect()
}

/// The action log's end like `read_actions`, but `None` when it is there and cannot be read (no file is empty).
pub fn read_actions_checked(paths: &crate::paths::Paths) -> Option<Vec<ActionEntry>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = match std::fs::File::open(crate::actionlog::log_path(paths)) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(Vec::new()),
        Err(_) => return None,
    };
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(ACTION_TAIL);
    let mut buf = Vec::new();
    f.seek(SeekFrom::Start(start)).ok()?;
    f.take(ACTION_TAIL).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let body = if start > 0 { text.split_once('\n').map_or("", |x| x.1) } else { &text };
    Some(body.lines().filter_map(|l| serde_json::from_str::<ActionEntry>(l).ok()).collect())
}

/// The package log's runs in a window; `None` when the log is there and cannot be read (a PC without one is empty).
pub fn package_runs_checked(pacman_log: &std::path::Path, from: i64, to: i64) -> Option<Vec<Event>> {
    if !pacman_log.exists() {
        return Some(Vec::new());
    }
    crate::updates::pacmanlog::read_tail(pacman_log, PKG_TAIL).map(|t| package_runs(&t, from, to))
}

/// What happened between two moments, for the "might be related" part of a game's page: the kept notes, the
/// package runs, what Lunaris did and the temperature drifts, newest first (game sessions are left out: they
/// are what is being compared). `None` when any of the sources could not be read.
pub fn between_checked(paths: &crate::paths::Paths, pacman_log: &std::path::Path, log: &ChangeLog, drifts: &[crate::tempbase::DriftEvent], from: i64, to: i64) -> Option<Vec<Event>> {
    let notes = log.notes_between_checked(from, to)?;
    let pkg = package_runs_checked(pacman_log, from, to)?;
    let actions = action_events(&read_actions_checked(paths)?, from, to);
    Some(merge(vec![pkg, notes, actions, drift_events(drifts, from, to)], from, to, 0).events)
}

pub fn game_events(lines: &[crate::games::summary::Line], from: i64, to: i64) -> Vec<Event> {
    // The link carries the key the Games page knows the game by (a stored key may be an older name of it).
    let canon = crate::games::summary::canon_keys(lines);
    lines
        .iter()
        .zip(canon)
        .filter(|(l, _)| l.start_s + l.duration_s >= from && l.start_s + l.duration_s <= to)
        .map(|(l, ck)| {
            let mut detail = String::new();
            if let Some(p) = l.cpu_peak {
                detail.push_str(&format!("The processor peaked at {p:.0} °C. "));
            }
            if let Some(p) = l.gpu_peak {
                detail.push_str(&format!("The graphics card peaked at {p:.0} °C."));
            }
            Event { t: l.start_s + l.duration_s, kind: K_GAMES.into(), title: format!("Played {} for {}", cut(&l.name, 60), crate::games::duration_text(l.duration_s)), detail: detail.trim().into(), page: "games".into(), arg: Some(format!("game={ck}")) }
        })
        .collect()
}

pub fn drift_events(drifts: &[crate::tempbase::DriftEvent], from: i64, to: i64) -> Vec<Event> {
    drifts
        .iter()
        .filter(|d| d.t >= from && d.t <= to)
        .map(|d| {
            let when = match d.kind {
                crate::tempbase::Kind::Idle => "when idle",
                crate::tempbase::Kind::Load => "under load",
            };
            Event {
                t: d.t,
                kind: K_TEMP.into(),
                title: format!("The {} began to run warmer {when}", d.part.name()),
                detail: format!("About {:.0} °C over the last week, against about {:.0} °C three weeks earlier.", d.now, d.then),
                page: "history".into(),
                arg: None,
            }
        })
        .collect()
}

/// Everything merged: newest first, bounded, in a window of at most 30 days.
pub fn merge(parts: Vec<Vec<Event>>, from: i64, to: i64, noting_since: i64) -> Timeline {
    let mut events: Vec<Event> = parts.into_iter().flatten().filter(|e| e.t >= from && e.t <= to).collect();
    events.sort_by(|a, b| b.t.cmp(&a.t).then_with(|| a.kind.cmp(&b.kind)).then_with(|| a.title.cmp(&b.title)));
    let capped = events.len() > MAX_EVENTS;
    events.truncate(MAX_EVENTS);
    Timeline { events, from_s: from, to_s: to, noting_since, capped }
}

/// The whole job (a blocking task's body): reads the package log and the action log, takes the kept notes,
/// the games and the drifts, and merges them.
pub fn build(paths: &crate::paths::Paths, pacman_log: &std::path::Path, log: &ChangeLog, games: &[crate::games::summary::Line], drifts: &[crate::tempbase::DriftEvent], days: Option<u32>, now_s: i64) -> Timeline {
    let to = now_s;
    let from = now_s - clamp_days(days) * 86_400;
    let pkg = crate::updates::pacmanlog::read_tail(pacman_log, PKG_TAIL).map(|t| package_runs(&t, from, to)).unwrap_or_default();
    let (notes, since) = log.notes_between(from, to);
    merge(vec![pkg, notes, action_events(&read_actions(paths), from, to), game_events(games, from, to), drift_events(drifts, from, to)], from, to, since)
}
