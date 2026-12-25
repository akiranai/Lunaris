//! Everything Lunaris sent or held back, as lines of the action log, for History's "Messages". A line has the fields
//! of every action line, so that an older version still reads the file, and three more.

use crate::actionlog::{ActionEntry, ALERT_ACTION, MESSAGE_ACTION};
use crate::alerts::Level;
use crate::paths::Paths;
use serde::{Deserialize, Serialize};

/// How much is read at a time, from the end backwards, and how many messages are given at most.
const STEP: u64 = 1024 * 1024;
const MOST: usize = 500;

/// Shown, or why it was held back.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Shown {
    #[default]
    Yes,
    Quiet,
    Muted,
    Game,
}

impl Shown {
    fn word(self) -> &'static str {
        match self {
            Shown::Yes => "yes",
            Shown::Quiet => "quiet",
            Shown::Muted => "muted",
            Shown::Game => "game",
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Line {
    #[serde(flatten)]
    entry: ActionEntry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    level: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shown: Option<String>,
}

pub struct Said<'a> {
    pub time: i64,
    pub kind: &'a str,
    pub level: Level,
    pub title: &'a str,
    pub body: &'a str,
    pub shown: Shown,
}

/// Writes one message down. `mark`: an alert, which History marks on its time axis and "What changed" lists; the
/// other lines are only for the list of messages.
pub fn record(paths: &Paths, said: &Said, mark: bool) {
    let action = if mark { ALERT_ACTION } else { MESSAGE_ACTION };
    let entry = ActionEntry { time: said.time, action: action.into(), target: said.kind.into(), freed_bytes: 0, ok: true, message: said.title.into() };
    let level = if said.level == Level::Alarm { "alarm" } else { "notice" };
    let line = Line { entry, level: Some(level.into()), body: Some(said.body.into()), shown: Some(said.shown.word().into()) };
    let _ = crate::actionlog::append_line(paths, &line);
}

#[derive(Serialize, Debug)]
pub struct Message {
    pub t: i64,
    pub kind: String,
    pub level: Option<String>,
    pub title: String,
    pub body: Option<String>,
    pub page: &'static str,
    pub arg: Option<&'static str>,
    pub shown: String,
}

#[derive(Serialize, Default, Debug)]
pub struct Messages {
    /// When the oldest one given was said.
    pub since: Option<i64>,
    pub messages: Vec<Message>,
}

/// Where a click on a message of this kind goes.
fn page_of(kind: &str) -> (&'static str, Option<&'static str>) {
    match kind {
        "CpuHot" => ("history", Some("metric=cpu_temp")),
        "GpuHot" => ("history", Some("metric=gpu_temp")),
        "DriveHot" => ("history", Some("metric=drive_temp")),
        "MemoryFull" => ("history", Some("metric=mem_used")),
        "DiskFull" => ("storage", None),
        "Health" => ("drives", None),
        "Crash" => ("problems", Some("tab=logs")),
        "AfterUpdate" => ("problems", Some("tab=look")),
        "QuietSummary" => ("history", Some("tab=messages")),
        _ => ("overview", None),
    }
}

/// Adds the messages of one file to `out`, its newest first, until there are enough. Read from the end in steps:
/// thousands of removals may stand between two messages.
fn gather(path: &std::path::Path, out: &mut Vec<Line>) {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return };
    let mut end = f.metadata().map_or(0, |m| m.len());
    // The start of a line whose beginning is not read yet.
    let mut cut_off = Vec::new();
    while end > 0 && out.len() < MOST {
        let start = end.saturating_sub(STEP);
        let mut buf = vec![0; (end - start) as usize];
        if f.seek(SeekFrom::Start(start)).is_err() || f.read_exact(&mut buf).is_err() {
            return;
        }
        buf.append(&mut cut_off);
        let whole = if start == 0 { 0 } else { buf.iter().position(|&b| b == b'\n').map_or(buf.len(), |i| i + 1) };
        let lines = buf[whole..].split(|&b| b == b'\n').rev().filter_map(|l| std::str::from_utf8(l).ok());
        // Only lines that can be a message are taken apart.
        let found = lines
            .filter(|l| l.contains("\"action\":\"alert\"") || l.contains("\"action\":\"message\""))
            .filter_map(|l| serde_json::from_str::<Line>(l).ok())
            .filter(|l| l.entry.action == ALERT_ACTION || l.entry.action == MESSAGE_ACTION)
            .take(MOST - out.len());
        out.extend(found);
        buf.truncate(whole);
        cut_off = buf;
        end = start;
    }
}

/// Whether the older file is only a copy of how this one begins: a cut that was stopped half way.
fn same_start(a: &std::path::Path, b: &std::path::Path) -> bool {
    use std::io::Read;
    let head = |p: &std::path::Path| {
        let mut out = Vec::new();
        std::fs::File::open(p).and_then(|f| f.take(512).read_to_end(&mut out)).map(|_| out).ok()
    };
    head(a).is_some_and(|x| Some(x) == head(b))
}

/// The newest messages, newest first: from the log, then from its older part.
pub fn list(paths: &Paths) -> Messages {
    let log = crate::actionlog::log_path(paths);
    let older = paths.state_dir.join("actions.log.old");
    let mut lines = Vec::new();
    gather(&log, &mut lines);
    if !same_start(&log, &older) {
        gather(&older, &mut lines);
    }
    let mut messages: Vec<Message> = lines
        .into_iter()
        .map(|l| {
            let (page, arg) = page_of(&l.entry.target);
            Message { t: l.entry.time, level: l.level, title: l.entry.message, body: l.body, page, arg, shown: l.shown.unwrap_or_else(|| "yes".into()), kind: l.entry.target }
        })
        .collect();
    messages.sort_by_key(|m| std::cmp::Reverse(m.t));
    Messages { since: messages.last().map(|m| m.t), messages }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(time: i64, kind: &str, shown: Shown) -> Said<'_> {
        Said { time, kind, level: Level::Alarm, title: "Title", body: "Body", shown }
    }

    #[test]
    fn old_lines_and_new_ones_are_both_read_and_an_older_version_reads_the_new_ones() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        assert!(list(&p).messages.is_empty() && list(&p).since.is_none());
        // As version 11 wrote an alert, and a line that is no message.
        let old = r#"{"time":100,"action":"alert","target":"CpuHot","freed_bytes":0,"ok":true,"message":"Processor is running hot"}"#;
        std::fs::create_dir_all(&p.state_dir).unwrap();
        std::fs::write(crate::actionlog::log_path(&p), format!("{old}\n{{\"time\":101,\"action\":\"trash\",\"target\":\"/x\",\"freed_bytes\":0,\"ok\":true,\"message\":\"\"}}\ndamaged\n")).unwrap();
        record(&p, &said(200, "Health", Shown::Quiet), true);
        record(&p, &said(300, "Crash", Shown::Muted), false);
        let got = list(&p);
        assert_eq!(got.since, Some(100));
        let v = serde_json::to_value(&got).unwrap();
        assert_eq!(v["messages"][2], serde_json::json!({"t":100,"kind":"CpuHot","level":null,"title":"Processor is running hot","body":null,"page":"history","arg":"metric=cpu_temp","shown":"yes"}));
        assert_eq!(v["messages"][1], serde_json::json!({"t":200,"kind":"Health","level":"alarm","title":"Title","body":"Body","page":"drives","arg":null,"shown":"quiet"}));
        assert_eq!((v["messages"][0]["page"].as_str(), v["messages"][0]["shown"].as_str()), (Some("problems"), Some("muted")));
        let text = std::fs::read_to_string(crate::actionlog::log_path(&p)).unwrap();
        for line in text.lines().filter(|l| l.contains("\"shown\"")) {
            let e: ActionEntry = serde_json::from_str(line).unwrap();
            assert_eq!(e.message, "Title");
        }
        // "What changed" lists the alert and not the line that is only a message.
        let events = crate::changes::actions::action_events(&crate::changes::timeline::read_actions(&p), 0, 1000);
        assert_eq!(events.iter().filter(|e| e.t >= 200).map(|e| e.t).collect::<Vec<_>>(), [200]);
    }

    fn removed(p: &Paths, n: usize) {
        for i in 0..n {
            let e = ActionEntry { time: 1000, action: "trash".into(), target: format!("/home/maren/Pictures/2019/Holiday in the mountains/IMG_{i:05}.jpg"), freed_bytes: 0, ok: true, message: "Moved to the trash. 3.1 MB moved. No space is freed until the trash is emptied.".into() };
            crate::actionlog::append(p, &e).unwrap();
        }
    }

    #[test]
    fn a_big_clean_up_hides_no_message_not_even_behind_a_cut() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        record(&p, &said(10, "Health", Shown::Yes), true);
        removed(&p, 6000);
        record(&p, &said(2000, "Crash", Shown::Yes), true);
        assert_eq!(list(&p).messages.iter().map(|m| m.t).collect::<Vec<_>>(), [2000, 10]);
        // Past the size limit the first one moves to the older file.
        removed(&p, 40_000);
        assert!(p.state_dir.join("actions.log.old").is_file());
        assert_eq!(list(&p).messages.iter().map(|m| m.t).collect::<Vec<_>>(), [2000, 10]);
        // A cut that was stopped after writing the older file must not give the same lines twice.
        std::fs::copy(crate::actionlog::log_path(&p), p.state_dir.join("actions.log.old")).unwrap();
        assert_eq!(list(&p).messages.iter().filter(|m| m.t == 2000).count(), list(&p).messages.len());
    }

    #[test]
    fn only_the_newest_five_hundred_from_the_end_of_a_big_log_are_given() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        for t in 0..700 {
            record(&p, &said(t, "DiskFull", Shown::Yes), true);
        }
        let got = list(&p);
        assert_eq!((got.messages.len(), got.messages[0].t, got.since), (500, 699, Some(200)));
    }
}
