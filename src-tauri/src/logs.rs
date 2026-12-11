//! The Logs page: journal queries, grouping of repeated errors, failed services.

use crate::crashes::Crash;
use crate::runner::Runner;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Most entries read for "What went wrong".
pub const SUMMARY_LIMIT: usize = 5000;
/// Entries per page of the raw log.
pub const PAGE: usize = 200;
const MAX_MESSAGE: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Range {
    ThisBoot,
    LastHour,
    Today,
    PreviousBoot,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MinLevel {
    Errors,
    Warnings,
    Everything,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct LogEntry {
    pub cursor: String,
    pub time_us: i64,
    pub priority: u8,
    pub source: String,
    pub message: String,
}

fn message_text(v: Option<&serde_json::Value>, max: usize) -> String {
    use serde_json::Value;
    let text = match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => {
            let bytes: Vec<u8> = a.iter().filter_map(|b| b.as_u64().map(|n| n as u8)).collect();
            match String::from_utf8(bytes.clone()) {
                Ok(s) => s,
                Err(_) => {
                    let hex: Vec<String> = bytes.iter().take(16).map(|b| format!("{b:02x}")).collect();
                    format!("[binary data, {} bytes: {}]", bytes.len(), hex.join(" "))
                }
            }
        }
        _ => String::new(),
    };
    if text.len() <= max {
        return text;
    }
    let mut cut = max;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}… (cut off)", &text[..cut])
}

fn text_field(d: &serde_json::Value, k: &str) -> Option<String> {
    d.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(String::from)
}

/// Entries from `journalctl -o json` output (one object per line, in the
/// order given). Lines that are not valid entries are skipped.
pub fn parse_journal(json_lines: &[u8], max_message: usize) -> Vec<LogEntry> {
    json_lines
        .split(|b| *b == b'\n')
        .filter_map(|line| {
            let d: serde_json::Value = serde_json::from_slice(line).ok()?;
            let time_us = text_field(&d, "__REALTIME_TIMESTAMP")?.parse().ok()?;
            let priority = text_field(&d, "PRIORITY").and_then(|p| p.parse().ok()).unwrap_or(6);
            let source = text_field(&d, "SYSLOG_IDENTIFIER")
                .or_else(|| text_field(&d, "_COMM"))
                .or_else(|| (text_field(&d, "_TRANSPORT").as_deref() == Some("kernel")).then(|| "kernel".to_string()))
                .unwrap_or_else(|| "unknown".to_string());
            Some(LogEntry {
                cursor: text_field(&d, "__CURSOR").unwrap_or_default(),
                time_us,
                priority,
                source,
                message: message_text(d.get("MESSAGE"), max_message),
            })
        })
        .collect()
}

/// Pattern, placeholder, and whether a match must mix digits and hex letters to count
/// (a pure digit run is just a number and gets `<n>` later).
struct Patterns(Vec<(Regex, &'static str, bool)>);

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| {
        let r = |re: &str, to: &'static str| (Regex::new(re).expect("fixed pattern"), to, false);
        Patterns(vec![
            r(r"\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:[.,]\d+)?(?:Z|[+-]\d{2}:?\d{2})?", "<time>"),
            r(r"\b[A-Z][a-z]{2} [ \d]\d \d{2}:\d{2}:\d{2}\b", "<time>"),
            r(r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b", "<id>"),
            r(r"\b0[xX][0-9a-fA-F]+\b", "<hex>"),
            (Regex::new(r"\b[0-9a-fA-F]{8,}\b").expect("fixed pattern"), "<hex>", true),
            r(r"(?i)\b(?:[0-9a-f]{2}[:-]){5}[0-9a-f]{2}\b", "<addr>"),
            r(r"\b\d{1,3}(?:\.\d{1,3}){3}\b", "<addr>"),
            r(r"(?i)\b(?:[0-9a-f]{1,4}(?::[0-9a-f]{1,4}){2,7}|[0-9a-f]{1,4}(?::[0-9a-f]{1,4})*::(?:[0-9a-f]{1,4}(?::[0-9a-f]{1,4})*)?)", "<addr>"),
            r(r"\d+", "<n>"),
        ])
    })
}

fn warning_site() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?s)^(WARNING: (?:CPU: \d+ PID: \d+ at )?)([A-Za-z0-9_./+-]+:\d+)(\s.*)?$").expect("fixed pattern"))
}

/// The message with everything that varies from one occurrence to the next
/// (times, ids, numbers, addresses) replaced by a placeholder.
pub fn normalize(msg: &str) -> String {
    normalize_plain(msg)
}

/// `normalize` for a message from `source`: what every group key is made of. A kernel warning keeps its source place
/// (`file.c:123`), so two warnings in one function at different lines are different messages; no other source's
/// message changes.
pub fn normalize_for(source: &str, msg: &str) -> String {
    if source != "kernel" {
        return normalize_plain(msg);
    }
    if let Some(c) = warning_site().captures(msg) {
        let rest = c.get(3).map_or(String::new(), |m| normalize_plain(m.as_str()));
        let head = normalize_plain(&c[1]);
        return if rest.is_empty() { format!("{head} {}", &c[2]) } else { format!("{head} {} {rest}", &c[2]) };
    }
    normalize_plain(msg)
}

fn normalize_plain(msg: &str) -> String {
    let mut s = msg.to_string();
    for (re, to, needs_digit) in &patterns().0 {
        s = re
            .replace_all(&s, |c: &regex::Captures| {
                let m = &c[0];
                let mixed = m.bytes().any(|b| b.is_ascii_digit()) && m.bytes().any(|b| b.is_ascii_alphabetic());
                if *needs_digit && !mixed {
                    m.to_string()
                } else {
                    to.to_string()
                }
            })
            .into_owned();
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Group {
    pub key: String,
    pub source: String,
    pub sample: String,
    pub count: u64,
    pub first_us: i64,
    pub last_us: i64,
    pub priority: u8,
    pub last_cursor: String,
}

/// Collapse entries that differ only in numbers etc.; newest group first.
pub fn group(entries: &[LogEntry], ignored: &[String]) -> Vec<Group> {
    let mut by_key: HashMap<String, Group> = HashMap::new();
    for e in entries {
        let key = format!("{}\u{1f}{}", e.source, normalize_for(&e.source, &e.message));
        if ignored.contains(&key) {
            continue;
        }
        let g = by_key.entry(key.clone()).or_insert_with(|| Group {
            key,
            source: e.source.clone(),
            sample: e.message.clone(),
            count: 0,
            first_us: e.time_us,
            last_us: i64::MIN,
            priority: e.priority,
            last_cursor: String::new(),
        });
        g.count += 1;
        g.first_us = g.first_us.min(e.time_us);
        g.priority = g.priority.min(e.priority);
        if e.time_us > g.last_us {
            g.last_us = e.time_us;
            g.sample = e.message.clone();
            g.last_cursor = e.cursor.clone();
        }
    }
    let mut v: Vec<Group> = by_key.into_values().collect();
    v.sort_by_key(|g| (std::cmp::Reverse(g.last_us), g.key.clone()));
    v
}

pub const CHECK_SAMPLES: usize = 3;
pub const MAX_VARIANTS: usize = 16;

/// A group with everything a diagnosis needs: every time, a few distinct raw lines and the subject names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GroupDetail {
    pub key: String,
    pub source: String,
    pub norm: String,
    pub count: u64,
    pub first_us: i64,
    pub last_us: i64,
    pub priority: u8,
    pub last_cursor: String,
    pub times_us: Vec<i64>,
    pub samples: Vec<String>,
    pub variants: Vec<(String, u64)>,
    /// Set for a line that is part of a longer report another line starts (see `Tag::PartOf`): the id of what it belongs to.
    pub part_of: Option<&'static str>,
}

/// What the check makes of one entry before grouping (see `diagnose::fold`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    /// A message of its own.
    Own,
    /// A line of a longer report that belongs to the finding with this id; grouped apart from the same line elsewhere.
    PartOf(&'static str),
    /// A line of a report whose first line is on the ignore list: left out with it.
    Skip,
}

fn variant_patterns() -> &'static [Regex; 3] {
    static P: OnceLock<[Regex; 3]> = OnceLock::new();
    P.get_or_init(|| {
        [
            Regex::new(r"\busb (usb\d+-port\d+|\d+-\d+(?:\.\d+)*(?:-port\d+)?)\b").expect("fixed pattern"),
            Regex::new(r"\b(ata\d+(?:\.\d+)?)\b").expect("fixed pattern"),
            Regex::new(r"\b(nvme\d+n\d+(?:p\d+)?|mmcblk\d+(?:p\d+)?|(?:sd|vd)[a-z]{1,2}\d*|dm-\d+|md\d+)\b").expect("fixed pattern"),
        ]
    })
}

/// The subject token normalize blanks out: USB port/device (`6-4-port2`, `3-1.2`), block device (`sda1`,
/// `nvme0n1p2`, `mmcblk0p1`, `dm-0`), ATA link (`ata3`, `ata3.00`).
pub fn variant_of(message: &str) -> Option<String> {
    variant_patterns().iter().find_map(|re| re.captures(message).map(|c| c[1].to_string()))
}

/// Same keys, ignore rule and order as `group`; also returns how many groups were ignored.
pub fn group_detail(entries: &[LogEntry], ignored: &[String]) -> (Vec<GroupDetail>, usize) {
    let norms: Vec<String> = entries.iter().map(|e| normalize_for(&e.source, &e.message)).collect();
    group_detail_tagged(entries, &norms, &vec![Tag::Own; entries.len()], ignored)
}

/// `group_detail` with each entry's normalised message (`norms`) and tag given: a `PartOf` line groups apart from the
/// same line elsewhere (its `key` stays the message's own), a `Skip` line is left out.
pub fn group_detail_tagged(entries: &[LogEntry], norms: &[String], tags: &[Tag], ignored: &[String]) -> (Vec<GroupDetail>, usize) {
    struct Acc {
        d: GroupDetail,
        variants: HashMap<String, u64>,
    }
    let mut by_key: HashMap<(Option<&'static str>, String), Acc> = HashMap::new();
    let mut ignored_keys: std::collections::HashSet<String> = std::collections::HashSet::new();
    // Each entry's group, kept for the samples pass so nothing is normalised twice (`None`: ignored or skipped).
    let mut keys: Vec<Option<(Option<&'static str>, String)>> = Vec::with_capacity(entries.len());
    for (i, e) in entries.iter().enumerate() {
        let norm = norms[i].clone();
        let key = format!("{}\u{1f}{}", e.source, norm);
        if ignored.contains(&key) {
            ignored_keys.insert(key);
            keys.push(None);
            continue;
        }
        let part_of = match tags.get(i).copied().unwrap_or(Tag::Own) {
            Tag::Own => None,
            Tag::PartOf(id) => Some(id),
            // Part of a report whose first line is ignored: counted with the ignored ones.
            Tag::Skip => {
                ignored_keys.insert(format!("{key}\u{1e}skipped"));
                keys.push(None);
                continue;
            }
        };
        keys.push(Some((part_of, key.clone())));
        let a = by_key.entry((part_of, key.clone())).or_insert_with(|| Acc {
            d: GroupDetail {
                key,
                source: e.source.clone(),
                norm,
                count: 0,
                first_us: e.time_us,
                last_us: i64::MIN,
                priority: e.priority,
                last_cursor: String::new(),
                times_us: Vec::new(),
                samples: Vec::new(),
                variants: Vec::new(),
                part_of,
            },
            variants: HashMap::new(),
        });
        let d = &mut a.d;
        d.count += 1;
        d.first_us = d.first_us.min(e.time_us);
        d.priority = d.priority.min(e.priority);
        if e.time_us > d.last_us {
            d.last_us = e.time_us;
            d.last_cursor = e.cursor.clone();
        }
        d.times_us.push(e.time_us);
        if let Some(v) = variant_of(&e.message) {
            *a.variants.entry(v).or_insert(0) += 1;
        }
    }
    // Samples: distinct raw messages, newest first, from entries sorted newest first.
    let mut newest: Vec<usize> = (0..entries.len()).collect();
    newest.sort_by_key(|&i| std::cmp::Reverse(entries[i].time_us));
    for i in newest {
        let e = &entries[i];
        if let Some(a) = keys[i].as_ref().and_then(|k| by_key.get_mut(k)) {
            if a.d.samples.len() < CHECK_SAMPLES && !a.d.samples.contains(&e.message) {
                a.d.samples.push(e.message.clone());
            }
        }
    }
    let mut v: Vec<GroupDetail> = by_key
        .into_values()
        .map(|mut a| {
            a.d.times_us.sort_unstable();
            let mut vs: Vec<(String, u64)> = a.variants.into_iter().collect();
            vs.sort_by(|x, y| y.1.cmp(&x.1).then_with(|| x.0.cmp(&y.0)));
            vs.truncate(MAX_VARIANTS);
            a.d.variants = vs;
            a.d
        })
        .collect();
    v.sort_by_key(|g| (std::cmp::Reverse(g.last_us), g.key.clone(), g.part_of));
    (v, ignored_keys.len())
}

#[derive(Clone, Debug, Default)]
pub struct CheckRead {
    pub groups: Vec<GroupDetail>,
    pub ignored_groups: usize,
    pub lines: usize,
    pub capped: bool,
    pub readable: bool,
    pub note: Option<String>,
}

/// The only fields the check reads (see `parse_journal`). `journalctl` always adds `__CURSOR`,
/// `__REALTIME_TIMESTAMP`, `__MONOTONIC_TIMESTAMP` and `_BOOT_ID`, which give the "Show in the log" cursor and every
/// time the timing and burst rules use. Asking for less keeps a busy period's read well under the size cap.
pub const CHECK_FIELDS: &str = "--output-fields=MESSAGE,PRIORITY,SYSLOG_IDENTIFIER,_COMM,_TRANSPORT";
/// The most bytes the check keeps of its journal read (every other command keeps `runner::DEFAULT_MAX_OUTPUT`).
pub const CHECK_MAX_OUTPUT: u64 = 32 * 1024 * 1024;
/// The check's own time limit for its read; a runner with a tighter limit (`WithTimeout`) keeps its own.
const CHECK_READ_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// The check's `journalctl` line: the log page's warnings query, asking only for `CHECK_FIELDS`.
pub fn check_argv(range: Range) -> Vec<String> {
    let mut a = journal_argv(range, MinLevel::Warnings, None, None, SUMMARY_LIMIT, None);
    a.insert(a.len() - 1, CHECK_FIELDS.to_string());
    a
}

/// Warnings and worse for `range`, grouped with detail. Permission, status and note as in `summary_at`.
pub fn check_read(runner: &dyn Runner, range: Range, ignored: &[String]) -> CheckRead {
    check_read_with(runner, check_argv(range), range, ignored, CHECK_MAX_OUTPUT)
}

/// Tags every entry before grouping: given the entries (in the journal's order), their normalised messages and the
/// ignore list.
pub type Tagger<'a> = &'a dyn Fn(&[LogEntry], &[String], &[String]) -> Vec<Tag>;

/// `check_read` with every entry tagged by `tagger` before grouping (see `group_detail_tagged`).
pub fn check_read_tagged(runner: &dyn Runner, range: Range, ignored: &[String], tagger: Tagger) -> CheckRead {
    check_read_inner(runner, check_argv(range), range, ignored, CHECK_MAX_OUTPUT, tagger)
}

/// `check_read` with the command and the size cap given. Output past `max_output` stops the command there: the lines
/// that arrived whole are checked and the read says `capped` (the window says older lines were not checked).
pub(crate) fn check_read_with(runner: &dyn Runner, argv: Vec<String>, range: Range, ignored: &[String], max_output: u64) -> CheckRead {
    check_read_inner(runner, argv, range, ignored, max_output, &|e, _, _| vec![Tag::Own; e.len()])
}

fn check_read_inner(runner: &dyn Runner, argv: Vec<String>, range: Range, ignored: &[String], max_output: u64, tagger: Tagger) -> CheckRead {
    let mut c = CheckRead { readable: true, ..Default::default() };
    let opts = crate::runner::RunOpts { stdin: &[], cwd: None, env: &[("LC_ALL", "C")], clear_env: false, timeout: CHECK_READ_LIMIT, cancel: None, max_output };
    let (got, cut) = match runner.run_with(&argv, &opts) {
        Ok(out) => (Ok(out), false),
        Err(e) => match crate::runner::capped_output(e) {
            Ok(kept) => (Ok(kept), true),
            Err(e) => (Err(e), false),
        },
    };
    match got {
        Ok(out) if is_permission_problem(&out.stderr) => c.readable = false,
        Ok(out) if out.status != 0 && !cut => {
            c.note = Some(if range == Range::PreviousBoot {
                "There is no earlier session in the log.".into()
            } else {
                "The log could not be read just now.".into()
            });
        }
        Ok(out) => {
            let entries = parse_journal(&out.stdout, MAX_MESSAGE);
            c.lines = entries.len();
            c.capped = cut || c.lines >= SUMMARY_LIMIT;
            let norms: Vec<String> = entries.iter().map(|e| normalize_for(&e.source, &e.message)).collect();
            let tags = tagger(&entries, &norms, ignored);
            let (groups, n) = group_detail_tagged(&entries, &norms, &tags, ignored);
            c.groups = groups;
            c.ignored_groups = n;
        }
        Err(_) => c.note = Some("The log could not be read just now.".into()),
    }
    c
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct FailedUnit {
    pub name: String,
    pub scope: String,
    pub description: String,
}

#[derive(Deserialize)]
struct UnitRow {
    unit: String,
    #[serde(default)]
    description: String,
}

/// Services that failed to start, system first, then the user's own. A scope that could not be read is left out.
pub fn failed_units(runner: &dyn Runner) -> Vec<FailedUnit> {
    let mut all = Vec::new();
    for scope in ["system", "user"] {
        if let Some(rows) = failed_scope(runner, scope) {
            all.extend(rows);
        }
    }
    all
}

fn failed_scope(runner: &dyn Runner, scope: &str) -> Option<Vec<FailedUnit>> {
    let mut argv = vec!["systemctl".to_string()];
    if scope == "user" {
        argv.push("--user".into());
    }
    argv.extend(["--failed", "--output=json", "--no-pager"].map(String::from));
    let out = runner.run_c_locale(&argv).ok()?;
    let rows = serde_json::from_slice::<Vec<UnitRow>>(&out.stdout).ok()?;
    Some(rows.into_iter().map(|r| FailedUnit { name: r.unit, scope: scope.into(), description: r.description }).collect())
}

/// The same, but `None` unless both scopes ran and their answers parsed: "could not look" is not "nothing failed".
pub fn failed_units_checked(runner: &dyn Runner) -> Option<Vec<FailedUnit>> {
    let mut all = failed_scope(runner, "system")?;
    all.extend(failed_scope(runner, "user")?);
    Some(all)
}

/// Backslash-escape every character that means something in a regular expression.
fn escape_regex(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if "\\^$.|?*+()[]{}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Whether a cursor from the window may be passed to `journalctl`: not empty,
/// not an option, and no whitespace or control characters.
fn cursor_ok(c: &str) -> bool {
    !c.is_empty() && !c.starts_with('-') && !c.chars().any(|ch| ch.is_whitespace() || ch.is_control())
}

/// The `journalctl` command line for a query. Every value is its own entry;
/// nothing goes through a shell. `before_cursor` starts at that entry (itself
/// included) and walks toward older ones, so callers drop the first row.
pub fn journal_argv(range: Range, min: MinLevel, source: Option<&str>, search: Option<&str>, limit: usize, before_cursor: Option<&str>) -> Vec<String> {
    let mut a: Vec<String> = vec!["journalctl".into()];
    let push = |a: &mut Vec<String>, items: &[&str]| a.extend(items.iter().map(|s| s.to_string()));
    match range {
        Range::ThisBoot => push(&mut a, &["-b", "0"]),
        Range::LastHour => push(&mut a, &["--since", "-1h"]),
        Range::Today => push(&mut a, &["--since", "today"]),
        Range::PreviousBoot => push(&mut a, &["-b", "-1"]),
    }
    match min {
        MinLevel::Errors => push(&mut a, &["-p", "3"]),
        MinLevel::Warnings => push(&mut a, &["-p", "4"]),
        MinLevel::Everything => {}
    }
    if let Some(src) = source.filter(|s| !s.is_empty() && !s.starts_with('-')) {
        if src == "kernel" {
            a.push("-k".into());
        } else {
            push(&mut a, &["-t", src]);
        }
    }
    if let Some(text) = search.filter(|s| !s.is_empty()) {
        // `-g` takes a regular expression; escape it so the text is found as typed.
        push(&mut a, &["-g", &escape_regex(text), "--case-sensitive=false"]);
    }
    if let Some(c) = before_cursor {
        push(&mut a, &["--cursor", c]);
    }
    push(&mut a, &["-o", "json", "--no-pager", "-n", &limit.min(SUMMARY_LIMIT).to_string(), "-r"]);
    a
}

/// 21 rows each way from the cursor: the entry and 20 older (newest first),
/// and the entry and 20 newer (oldest first).
pub fn context_argv(cursor: &str) -> (Vec<String>, Vec<String>) {
    let base = |reverse: bool| {
        let mut a: Vec<String> = ["journalctl", "--cursor", cursor, "-o", "json", "--no-pager", "-n", "21"].map(String::from).into();
        if reverse {
            a.push("-r".into());
        }
        a
    };
    (base(true), base(false))
}

#[derive(Serialize)]
pub struct Summary {
    pub crashes: Vec<Crash>,
    pub failed: Vec<FailedUnit>,
    pub groups: Vec<Group>,
    pub truncated: bool,
    pub readable: bool,
    pub note: Option<String>,
}

fn is_permission_problem(stderr: &[u8]) -> bool {
    let t = String::from_utf8_lossy(stderr).to_lowercase();
    t.contains("permission") || t.contains("not seeing messages") || t.contains("access denied")
}

/// Local midnight at or before `now_s`, as `journalctl --since today` counts "today".
pub fn local_midnight_s(now_s: i64) -> i64 {
    // SAFETY: `localtime_r` and `mktime` only read and write the structs we hand them.
    unsafe {
        let t: libc::time_t = now_s as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return now_s - now_s.rem_euclid(86_400);
        }
        tm.tm_hour = 0;
        tm.tm_min = 0;
        tm.tm_sec = 0;
        tm.tm_isdst = -1;
        let m = libc::mktime(&mut tm);
        if m == -1 { now_s - now_s.rem_euclid(86_400) } else { m as i64 }
    }
}

fn crash_in_range(c: &Crash, range: Range, now_s: i64, boot_s: i64, midnight_s: i64) -> bool {
    match range {
        Range::ThisBoot => c.time_s >= boot_s,
        Range::LastHour => c.time_s >= now_s - 3600,
        Range::Today => c.time_s >= midnight_s,
        Range::PreviousBoot => c.time_s < boot_s,
    }
}

/// Everything "What went wrong" shows. `boot_s` is when this boot started.
pub fn summary(runner: &dyn Runner, range: Range, ignored: &[String], now_s: i64, boot_s: i64) -> Summary {
    summary_at(runner, range, ignored, now_s, boot_s, local_midnight_s(now_s))
}

/// `summary` with local midnight given (so it can be tested in any time zone).
pub fn summary_at(runner: &dyn Runner, range: Range, ignored: &[String], now_s: i64, boot_s: i64, midnight_s: i64) -> Summary {
    let mut crashes: Vec<Crash> = crate::crashes::list_crashes(runner).into_iter().filter(|c| crash_in_range(c, range, now_s, boot_s, midnight_s)).collect();
    crashes.sort_by_key(|c| std::cmp::Reverse(c.time_s));
    let failed = if range == Range::PreviousBoot { Vec::new() } else { failed_units(runner) };
    let mut s = Summary { crashes, failed, groups: Vec::new(), truncated: false, readable: true, note: None };
    let argv = journal_argv(range, MinLevel::Errors, None, None, SUMMARY_LIMIT, None);
    match runner.run_c_locale(&argv) {
        Ok(out) if is_permission_problem(&out.stderr) => s.readable = false,
        Ok(out) if out.status != 0 => {
            s.note = Some(if range == Range::PreviousBoot {
                "There is no earlier session in the log.".into()
            } else {
                "The log could not be read just now.".into()
            });
        }
        Ok(out) => {
            let entries = parse_journal(&out.stdout, MAX_MESSAGE);
            s.truncated = entries.len() >= SUMMARY_LIMIT;
            s.groups = group(&entries, ignored);
        }
        Err(_) => s.note = Some("The log could not be read just now.".into()),
    }
    if !s.readable {
        s.crashes.clear();
        s.failed.clear();
    }
    s
}

#[derive(Serialize)]
pub struct Raw {
    pub entries: Vec<LogEntry>,
    pub next_cursor: Option<String>,
    pub readable: bool,
}

/// One page of the plain log, newest first. Pages chain with `--cursor <c> -r`:
/// the query starts at the last row shown (included, so it is dropped) and
/// reads PAGE + 2 rows, the extra one telling whether older rows remain.
pub fn raw(runner: &dyn Runner, range: Range, min: MinLevel, source: Option<&str>, search: Option<&str>, before_cursor: Option<&str>) -> Result<Raw, String> {
    if source.is_some_and(|s| s.starts_with('-')) {
        return Err("That program name is not valid.".into());
    }
    if before_cursor.is_some_and(|c| !cursor_ok(c)) {
        return Err("That place in the log is not valid.".into());
    }
    let argv = journal_argv(range, min, source, search, PAGE + 2, before_cursor);
    let out = runner.run_c_locale(&argv).map_err(|e| format!("Could not read the log: {e}"))?;
    if is_permission_problem(&out.stderr) {
        return Ok(Raw { entries: Vec::new(), next_cursor: None, readable: false });
    }
    if out.status != 0 {
        return Ok(Raw { entries: Vec::new(), next_cursor: None, readable: true });
    }
    let mut entries = parse_journal(&out.stdout, MAX_MESSAGE);
    if before_cursor.is_some() && !entries.is_empty() {
        entries.remove(0);
    }
    let more = entries.len() > PAGE;
    entries.truncate(PAGE);
    let next_cursor = more.then(|| entries.last().map(|e| e.cursor.clone())).flatten();
    Ok(Raw { entries, next_cursor, readable: true })
}

#[derive(Serialize)]
pub struct Context {
    pub before: Vec<LogEntry>,
    pub entry: Option<LogEntry>,
    pub after: Vec<LogEntry>,
}

/// The entry at `cursor` with up to 20 lines each side, oldest first.
pub fn context(runner: &dyn Runner, cursor: &str) -> Result<Context, String> {
    if !cursor_ok(cursor) {
        return Err("That log entry is not valid.".into());
    }
    let (b, a) = context_argv(cursor);
    let read = |argv: &[String]| -> Vec<LogEntry> {
        runner.run_c_locale(argv).map(|o| parse_journal(&o.stdout, MAX_MESSAGE)).unwrap_or_default()
    };
    let mut before = read(&b);
    let mut after = read(&a);
    let entry = if before.is_empty() { None } else { Some(before.remove(0)) };
    if !after.is_empty() {
        after.remove(0);
    }
    before.reverse();
    Ok(Context { before, entry, after })
}

/// When this boot started, in seconds since 1970 (0 when unknown).
pub fn boot_time_s(now_s: i64) -> i64 {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|t| t.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()))
        .map_or(0, |up| now_s - up as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    const ERRORS: &[u8] = include_bytes!("../tests/fixtures/journal/errors.jsonl");
    const FAILED_SYSTEM: &[u8] = include_bytes!("../tests/fixtures/journal/failed-system.json");
    const FAILED_USER: &[u8] = include_bytes!("../tests/fixtures/journal/failed-user.json");
    const COREDUMPS: &[u8] = include_bytes!("../tests/fixtures/journal/coredumps.json");

    fn entry(source: &str, msg: &str, t: i64) -> LogEntry {
        LogEntry { cursor: format!("c{t}"), time_us: t, priority: 3, source: source.into(), message: msg.into() }
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    const WARNINGS: &[u8] = include_bytes!("../tests/fixtures/journal/warnings.jsonl");

    #[test]
    fn detail_groups_match_the_existing_grouping() {
        for data in [ERRORS, WARNINGS] {
            let entries = parse_journal(data, MAX_MESSAGE);
            let plain = group(&entries, &[]);
            let (detail, ignored) = group_detail(&entries, &[]);
            assert_eq!(ignored, 0);
            assert_eq!(plain.len(), detail.len());
            for (g, d) in plain.iter().zip(&detail) {
                assert_eq!((&g.key, g.count, g.first_us, g.last_us, g.priority, &g.last_cursor), (&d.key, d.count, d.first_us, d.last_us, d.priority, &d.last_cursor));
                assert_eq!(g.source, d.source);
                assert_eq!(d.key, format!("{}\u{1f}{}", d.source, d.norm));
                assert_eq!(d.times_us.len() as u64, d.count);
            }
        }
    }

    #[test]
    fn the_two_bus_ports_are_one_group_with_two_variants() {
        let (detail, _) = group_detail(&parse_journal(WARNINGS, MAX_MESSAGE), &[]);
        let g = detail.iter().find(|d| d.norm.contains("over-current")).unwrap();
        assert_eq!(g.count, 12);
        assert_eq!(g.variants, vec![("6-4-port2".to_string(), 7), ("7-4-port2".to_string(), 5)]);
        assert_eq!(g.times_us.len(), 12);
        assert!(g.times_us.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn samples_are_distinct_newest_first_and_at_most_three() {
        let entries = parse_journal(WARNINGS, MAX_MESSAGE);
        let (detail, _) = group_detail(&entries, &[]);
        for d in &detail {
            assert!((1..=CHECK_SAMPLES).contains(&d.samples.len()), "{}", d.key);
            let mut u = d.samples.clone();
            u.sort();
            u.dedup();
            assert_eq!(u.len(), d.samples.len());
            let newest = entries.iter().filter(|e| format!("{}\u{1f}{}", e.source, normalize_for(&e.source, &e.message)) == d.key).max_by_key(|e| e.time_us).unwrap();
            assert_eq!(d.samples[0], newest.message);
        }
        let g = detail.iter().find(|d| d.norm.contains("over-current")).unwrap();
        let mut got = g.samples.clone();
        got.sort();
        assert_eq!(got, vec!["usb 6-4-port2: over-current condition", "usb 7-4-port2: over-current condition"]);
        let same: Vec<LogEntry> = (0..50).map(|i| entry("foo", "same line", i)).collect();
        assert_eq!(group_detail(&same, &[]).0[0].samples, vec!["same line"]);
        let five: Vec<LogEntry> = (1..=5).map(|i| entry("foo", &format!("failed at step x{i}y"), i)).collect();
        let d = &group_detail(&five, &[]).0[0];
        assert_eq!(d.samples, vec!["failed at step x5y", "failed at step x4y", "failed at step x3y"]);
    }

    #[test]
    fn tagged_lines_group_apart_and_skipped_ones_are_left_out() {
        let es = vec![entry("kernel", "Call Trace:", 4), entry("kernel", "Call Trace:", 3), entry("kernel", "Call Trace:", 2), entry("kernel", "Call Trace:", 1), entry("kernel", "x said 5", 0)];
        let norms: Vec<String> = es.iter().map(|e| normalize(&e.message)).collect();
        let tags = [Tag::PartOf("oom"), Tag::PartOf("kernel_warning"), Tag::PartOf("oom"), Tag::Skip, Tag::Own];
        let (g, ignored) = group_detail_tagged(&es, &norms, &tags, &[]);
        assert_eq!(ignored, 1, "a skipped line counts with the ignored ones");
        let parts: Vec<(Option<&str>, u64)> = g.iter().map(|d| (d.part_of, d.count)).collect();
        assert_eq!(parts, vec![(Some("oom"), 2), (Some("kernel_warning"), 1), (None, 1)]);
        assert!(g.iter().filter(|d| d.part_of.is_some()).all(|d| d.key == "kernel\u{1f}Call Trace:"), "the key stays the message's own");
        // Untagged, it is the plain grouping.
        assert_eq!(group_detail_tagged(&es, &norms, &[Tag::Own; 5], &[]).0, group_detail(&es, &[]).0);
    }

    #[test]
    fn ignored_keys_leave_warnings_out_too() {
        let entries = parse_journal(WARNINGS, MAX_MESSAGE);
        let (all, none) = group_detail(&entries, &[]);
        assert_eq!(none, 0);
        let key = "example-sync\u{1f}this message is on the ignore list".to_string();
        assert!(all.iter().any(|d| d.key == key));
        let (rest, ignored) = group_detail(&entries, std::slice::from_ref(&key));
        assert_eq!(ignored, 1);
        assert!(rest.iter().all(|d| d.key != key));
        assert_eq!(rest.len() + 1, all.len());
    }

    #[test]
    fn variant_of_finds_only_subject_tokens() {
        let v = |m: &str| variant_of(m);
        assert_eq!(v("usb 6-4-port2: over-current condition").as_deref(), Some("6-4-port2"));
        assert_eq!(v("usb usb6-port3: over-current condition").as_deref(), Some("usb6-port3"), "the root hub's own form");
        assert_eq!(v("usb 3-1.2: device descriptor read/64, error -71").as_deref(), Some("3-1.2"));
        assert_eq!(v("BTRFS error (device nvme0n1p2): bdev /dev/nvme0n1p2 errs: wr 1").as_deref(), Some("nvme0n1p2"));
        assert_eq!(v("I/O error, dev sda, sector 123456 op 0x0:(READ)").as_deref(), Some("sda"));
        assert_eq!(v("ata3.00: failed command: READ FPDMA QUEUED").as_deref(), Some("ata3.00"));
        assert_eq!(v("blk_update_request: I/O error, dev mmcblk0p1, sector 8").as_deref(), Some("mmcblk0p1"));
        assert_eq!(v("device-mapper: error on dm-0").as_deref(), Some("dm-0"));
        assert_eq!(v("Buffer I/O error on dev vda1, logical block 1234").as_deref(), Some("vda1"));
        assert_eq!(v("I/O error, dev md127, sector 8").as_deref(), Some("md127"));
        assert_eq!(v("checking the md5sum of example.bin"), None);
        assert_eq!(v("Failed to apply scheduling attributes to thread 4242: Operation not permitted"), None);
    }

    #[test]
    fn check_read_reads_warnings_and_says_when_capped() {
        let r = FakeRunner::new().reply(&["journalctl"], 0, WARNINGS, b"");
        let c = check_read(&r, Range::Today, &[]);
        assert!(c.readable && !c.capped && c.note.is_none());
        assert_eq!(c.lines, 36);
        let argv = r.calls().into_iter().find(|c| c[0] == "journalctl").unwrap();
        assert_eq!(argv, check_argv(Range::Today));
        let joined = argv.join(" ");
        assert!(joined.contains("-p 4") && joined.contains("-n 5000"), "{joined}");
        assert!(argv.contains(&CHECK_FIELDS.to_string()), "{joined}");
        // The check asks only for the fields it reads; the log page's own query is unchanged.
        assert!(!journal_argv(Range::Today, MinLevel::Warnings, None, None, SUMMARY_LIMIT, None).join(" ").contains("--output-fields"));
        // In the C locale, like every parsed query.
        let (_, env) = r.envs().into_iter().last().unwrap();
        assert_eq!(env, vec![("LC_ALL".to_string(), "C".to_string())]);

        let line = "{\"__CURSOR\":\"a\",\"__REALTIME_TIMESTAMP\":\"5\",\"PRIORITY\":\"4\",\"SYSLOG_IDENTIFIER\":\"foo\",\"MESSAGE\":\"one\"}\n";
        let r = FakeRunner::new().reply(&["journalctl"], 0, line.repeat(5000).as_bytes(), b"");
        let c = check_read(&r, Range::ThisBoot, &[]);
        assert!(c.capped);
        assert_eq!(c.lines, 5000);

        let r = FakeRunner::new().reply(&["journalctl"], 1, b"", b"Hint: not seeing messages from other users. Permission denied");
        assert!(!check_read(&r, Range::ThisBoot, &[]).readable);

        let r = FakeRunner::new().reply(&["journalctl"], 1, b"", b"boom");
        let c = check_read(&r, Range::ThisBoot, &[]);
        assert!(c.readable);
        assert_eq!(c.note, summary(&r, Range::ThisBoot, &[], 0, 0).note);
        let r = FakeRunner::new().reply(&["journalctl"], 1, b"", b"No journal boot entry");
        assert_eq!(check_read(&r, Range::PreviousBoot, &[]).note, summary(&r, Range::PreviousBoot, &[], 0, 0).note);
    }

    #[test]
    fn a_read_over_the_size_cap_keeps_its_lines_and_says_capped() {
        // More bytes than the check keeps: the lines that fit are checked and the cap is said, not "could not be read".
        let line = "{\"__CURSOR\":\"a\",\"__REALTIME_TIMESTAMP\":\"5\",\"PRIORITY\":\"4\",\"SYSLOG_IDENTIFIER\":\"foo\",\"MESSAGE\":\"one\"}\n";
        let all = line.repeat(100);
        let r = FakeRunner::new().reply(&["journalctl"], 0, all.as_bytes(), b"");
        let c = check_read_with(&r, check_argv(Range::ThisBoot), Range::ThisBoot, &[], (line.len() * 40 + 10) as u64);
        assert!(c.readable && c.capped && c.note.is_none(), "{:?}", c.note);
        assert_eq!(c.lines, 40, "the cut half line is dropped, the whole ones kept");
        assert_eq!(c.groups.len(), 1);
        assert_eq!(CHECK_MAX_OUTPUT, 32 * 1024 * 1024);
    }

    #[test]
    fn a_real_child_writing_past_the_cap_reaches_the_check_as_capped_lines() {
        // A real process through the same wrapper the check uses: 2 MB of journal lines, 256 KB kept.
        use crate::diagnose::facts::WithTimeout;
        let line = r#"{"__CURSOR":"a","__REALTIME_TIMESTAMP":"1796861883000000","PRIORITY":"4","SYSLOG_IDENTIFIER":"example-app","MESSAGE":"one thing went wrong"}"#;
        let argv: Vec<String> = ["sh", "-c", &format!("yes '{line}' | head -c 2000000")].iter().map(|s| s.to_string()).collect();
        let runner = WithTimeout { inner: &crate::runner::RealRunner, limit: std::time::Duration::from_secs(10) };
        let t = std::time::Instant::now();
        let c = check_read_with(&runner, argv, Range::ThisBoot, &[], 256 * 1024);
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
        assert!(c.readable && c.capped && c.note.is_none(), "{:?}", c.note);
        assert_eq!(c.lines, 256 * 1024 / (line.len() + 1));
        assert_eq!(c.groups.len(), 1);
        assert_eq!(c.groups[0].source, "example-app");
    }

    #[test]
    fn the_check_fields_hold_everything_the_check_reads() {
        // A fixture cut down to exactly what `--output-fields` gives (journalctl always adds the four `__`/`_BOOT_ID`
        // fields): the grouping, times, sources and cursors are the same as from the full lines.
        let keep = ["__CURSOR", "__REALTIME_TIMESTAMP", "__MONOTONIC_TIMESTAMP", "_BOOT_ID"];
        let asked: Vec<&str> = CHECK_FIELDS.trim_start_matches("--output-fields=").split(',').collect();
        let mut cut = Vec::new();
        for line in WARNINGS.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
            let v: serde_json::Value = serde_json::from_slice(line).unwrap();
            let o: serde_json::Map<String, serde_json::Value> = v.as_object().unwrap().iter().filter(|(k, _)| keep.contains(&k.as_str()) || asked.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
            cut.extend(serde_json::to_vec(&o).unwrap());
            cut.push(b'\n');
        }
        assert!(cut.len() < WARNINGS.len(), "some field was dropped");
        let full = parse_journal(WARNINGS, MAX_MESSAGE);
        let part = parse_journal(&cut, MAX_MESSAGE);
        let pick = |e: &LogEntry| (e.cursor.clone(), e.time_us, e.priority, e.source.clone(), e.message.clone());
        assert_eq!(full.iter().map(pick).collect::<Vec<_>>(), part.iter().map(pick).collect::<Vec<_>>());
        let (a, na) = group_detail(&full, &[]);
        let (b, nb) = group_detail(&part, &[]);
        assert_eq!(na, nb);
        let sum = |g: &GroupDetail| (g.key.clone(), g.source.clone(), g.count, g.first_us, g.last_us, g.last_cursor.clone(), g.times_us.clone(), g.samples.clone(), g.variants.clone(), g.priority);
        assert_eq!(a.iter().map(sum).collect::<Vec<_>>(), b.iter().map(sum).collect::<Vec<_>>());
    }

    #[test]
    fn a_kernel_warning_keeps_its_source_line_in_the_pattern() {
        let k = |m: &str| normalize_for("kernel", m);
        assert_eq!(k("WARNING: CPU: 3 PID: 1234 at drivers/gpu/drm/i915/x.c:1234 drm_wait_one_vblank+0x1a/0x50"), "WARNING: CPU: <n> PID: <n> at drivers/gpu/drm/i915/x.c:1234 drm_wait_one_vblank+<hex>/<hex>");
        assert_eq!(k("WARNING: nvidia-drm/nvidia-drm-crtc.h:123 at f+0x1/0x2 [nvidia_drm], CPU#3: kworker/u64:7/1234"), "WARNING: nvidia-drm/nvidia-drm-crtc.h:123 at f+<hex>/<hex> [nvidia_drm], CPU#<n>: kworker/u<n>:<n>/<n>");
        assert_eq!(k("WARNING: the example setting is old, 3 times"), "WARNING: the example setting is old, <n> times");
        // Only the kernel's: no other program's key changes.
        let line = "WARNING: config.c:123 at load+0x1/0x2";
        assert_eq!(normalize_for("example-app", line), "WARNING: config.c:<n> at load+<hex>/<hex>");
        assert_eq!(normalize_for("example-app", line), normalize(line));
        assert_eq!(group(&[entry("example-app", line, 1)], &[])[0].key, format!("example-app\u{1f}{}", normalize(line)));
    }

    #[test]
    fn normalize_collapses_numbers_pids_hex_addresses() {
        let a = normalize("usb 6-4-port2: over-current condition");
        let b = normalize("usb 7-4-port2: over-current condition");
        assert_eq!(a, b);
        assert_eq!(a, "usb <n>-<n>-port<n>: over-current condition");
        let e = parse_journal(ERRORS, 4096);
        let usb: Vec<_> = e.iter().filter(|x| x.message.contains("over-current")).collect();
        assert!(usb.len() > 3);
        assert!(usb.iter().all(|x| normalize(&x.message).starts_with("usb")));
        assert_eq!(normalize("sshd[4242]: failed from 192.168.1.20 port 5000"), "sshd[<n>]: failed from <addr> port <n>");
        assert_eq!(normalize("link aa:bb:cc:00:11:22 up"), "link <addr> up");
        assert_eq!(normalize("route fe80::1c2d:3e4f:5a6b:7c8d gone"), "route <addr> gone");
        assert_eq!(normalize("[GPU ID 0x00000100] timeout"), "[GPU ID <hex>] timeout");
        assert_eq!(normalize("object deadbeef12 lost"), "object <hex> lost");
        assert_eq!(normalize("size 123456789012 bytes"), "size <n> bytes");
        assert_eq!(normalize("object 0xdeadbeef lost"), "object <hex> lost");
        assert_eq!(normalize("id 123e4567-e89b-12d3-a456-426614174000 gone"), "id <id> gone");
        assert_eq!(normalize("at 2026-12-08T10:11:12+01:00 and Dec  8 10:11:12 done"), "at <time> and <time> done");
        assert_eq!(normalize("  a \t b\n c  "), "a b c");
    }

    #[test]
    fn group_counts_and_first_last() {
        let e = parse_journal(ERRORS, 4096);
        let g = group(&e, &[]);
        let usb = g.iter().find(|x| x.sample.contains("over-current")).unwrap();
        assert_eq!(usb.source, "kernel");
        assert!(usb.count >= 10);
        let times: Vec<i64> = e.iter().filter(|x| x.source == "kernel" && normalize(&x.message) == normalize(&usb.sample)).map(|x| x.time_us).collect();
        assert_eq!(times.len() as u64, usb.count);
        assert_eq!(usb.first_us, *times.iter().min().unwrap());
        assert_eq!(usb.last_us, *times.iter().max().unwrap());
        assert_eq!(usb.key, format!("kernel\u{1f}{}", normalize(&usb.sample)));
        assert!(g.windows(2).all(|w| w[0].last_us >= w[1].last_us));
        let total: u64 = g.iter().map(|x| x.count).sum();
        assert_eq!(total, e.len() as u64);
        let last = e.iter().find(|x| x.time_us == usb.last_us).unwrap();
        assert_eq!(usb.last_cursor, last.cursor);
    }

    #[test]
    fn group_keeps_most_serious_priority_and_separates_sources() {
        let mut a = entry("x", "boom 1", 1);
        a.priority = 4;
        let b = entry("x", "boom 2", 2);
        let c = entry("y", "boom 3", 3);
        let g = group(&[a, b, c], &[]);
        assert_eq!(g.len(), 2);
        let x = g.iter().find(|g| g.source == "x").unwrap();
        assert_eq!((x.count, x.priority, x.sample.as_str()), (2, 3, "boom 2"));
    }

    #[test]
    fn ignored_groups_dropped() {
        let e = parse_journal(ERRORS, 4096);
        let all = group(&e, &[]);
        let key = all[0].key.clone();
        let rest = group(&e, std::slice::from_ref(&key));
        assert_eq!(rest.len(), all.len() - 1);
        assert!(rest.iter().all(|g| g.key != key));
    }

    #[test]
    fn parse_skips_invalid_line_and_keeps_rest() {
        let data = b"{\"__CURSOR\":\"a\",\"__REALTIME_TIMESTAMP\":\"5\",\"PRIORITY\":\"3\",\"SYSLOG_IDENTIFIER\":\"foo\",\"MESSAGE\":\"one\"}\nnot json at all\n\n{\"__CURSOR\":\"b\",\"__REALTIME_TIMESTAMP\":\"6\",\"PRIORITY\":\"4\",\"_COMM\":\"bar\",\"MESSAGE\":\"two\"}\n{\"__CURSOR\":\"c\",\"__REALTIME_TIMESTAMP\":\"7\",\"PRIORITY\":\"6\",\"_TRANSPORT\":\"kernel\",\"MESSAGE\":null}\n";
        let e = parse_journal(data, 4096);
        assert_eq!(e.len(), 3);
        assert_eq!((e[0].source.as_str(), e[0].message.as_str(), e[0].time_us, e[0].priority), ("foo", "one", 5, 3));
        assert_eq!(e[1].source, "bar");
        assert_eq!(e[2].source, "kernel");
    }

    #[test]
    fn parse_truncates_multi_megabyte_message() {
        let big = "é".repeat(2_000_000);
        let line = format!("{{\"__CURSOR\":\"a\",\"__REALTIME_TIMESTAMP\":\"5\",\"PRIORITY\":\"3\",\"SYSLOG_IDENTIFIER\":\"foo\",\"MESSAGE\":\"{big}\"}}\n");
        let e = parse_journal(line.as_bytes(), 4096);
        assert_eq!(e.len(), 1);
        assert!(e[0].message.len() < 4096 + 64);
        assert!(e[0].message.starts_with("éé"));
        assert!(e[0].message.ends_with("(cut off)"));
    }

    #[test]
    fn parse_handles_message_as_byte_array() {
        let data = b"{\"__CURSOR\":\"a\",\"__REALTIME_TIMESTAMP\":\"5\",\"PRIORITY\":\"3\",\"SYSLOG_IDENTIFIER\":\"foo\",\"MESSAGE\":[255,254,0,65]}\n{\"__CURSOR\":\"b\",\"__REALTIME_TIMESTAMP\":\"6\",\"PRIORITY\":\"3\",\"SYSLOG_IDENTIFIER\":\"foo\",\"MESSAGE\":[104,105]}\n";
        let e = parse_journal(data, 4096);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].message, "[binary data, 4 bytes: ff fe 00 41]");
        assert_eq!(e[1].message, "hi");
    }

    #[test]
    fn journal_argv_exact() {
        let a = journal_argv(Range::ThisBoot, MinLevel::Errors, None, None, 5000, None);
        assert_eq!(a, s(&["journalctl", "-b", "0", "-p", "3", "-o", "json", "--no-pager", "-n", "5000", "-r"]));
        let b = journal_argv(Range::LastHour, MinLevel::Warnings, None, None, 50, None);
        assert_eq!(b, s(&["journalctl", "--since", "-1h", "-p", "4", "-o", "json", "--no-pager", "-n", "50", "-r"]));
        let c = journal_argv(Range::Today, MinLevel::Everything, None, None, 9999, None);
        assert_eq!(c, s(&["journalctl", "--since", "today", "-o", "json", "--no-pager", "-n", "5000", "-r"]));
        let d = journal_argv(Range::PreviousBoot, MinLevel::Errors, Some("kernel"), None, 202, Some("s=abc;i=1"));
        assert_eq!(d, s(&["journalctl", "-b", "-1", "-p", "3", "-k", "--cursor", "s=abc;i=1", "-o", "json", "--no-pager", "-n", "202", "-r"]));
        let e = journal_argv(Range::ThisBoot, MinLevel::Everything, Some("sshd"), None, 10, None);
        assert_eq!(e[1..5], s(&["-b", "0", "-t", "sshd"])[..]);
    }

    #[test]
    fn search_text_is_single_argv_entry_even_with_spaces_and_dashes() {
        let a = journal_argv(Range::ThisBoot, MinLevel::Errors, None, Some("--vacuum-size=1 ; rm -rf"), 10, None);
        let i = a.iter().position(|x| x == "-g").unwrap();
        assert_eq!(a[i + 1], "--vacuum-size=1 ; rm -rf");
        assert_eq!(a[i + 2], "--case-sensitive=false");
        assert_eq!(a.iter().filter(|x| x.contains("vacuum")).count(), 1);
    }

    #[test]
    fn search_text_is_escaped_so_it_is_found_literally() {
        let g = |t: &str| {
            let a = journal_argv(Range::ThisBoot, MinLevel::Errors, None, Some(t), 10, None);
            a[a.iter().position(|x| x == "-g").unwrap() + 1].clone()
        };
        assert_eq!(g("["), "\\[");
        assert_eq!(g("a.b"), "a\\.b");
        assert_eq!(g("f(x)"), "f\\(x\\)");
        assert_eq!(g("a\\b"), "a\\\\b");
        assert_eq!(g("plain words-1"), "plain words-1");
        let re = regex::Regex::new(&g("[.(\\")).unwrap();
        assert!(re.is_match("x [.(\\ y") && !re.is_match("x a b c"));
    }

    #[test]
    fn bad_cursors_are_refused_without_running_anything() {
        let r = FakeRunner::new();
        for c in ["", "-x", "s=a b", "s=a\nb", "s=a\u{7}b", "\t"] {
            assert!(raw(&r, Range::ThisBoot, MinLevel::Errors, None, None, Some(c)).is_err(), "{c:?}");
        }
        assert!(r.calls().is_empty());
        let r = FakeRunner::new().reply(&["journalctl"], 0, b"", b"");
        assert!(raw(&r, Range::ThisBoot, MinLevel::Errors, None, None, Some("s=abc;i=1;b=2")).is_ok());
    }

    #[test]
    fn source_starting_with_dash_is_ignored() {
        let a = journal_argv(Range::ThisBoot, MinLevel::Errors, Some("--output=export"), None, 10, None);
        assert!(!a.iter().any(|x| x.contains("export")));
        assert!(!a.contains(&"-t".to_string()));
    }

    #[test]
    fn context_argv_exact() {
        let (before, after) = context_argv("s=abc;i=1");
        assert_eq!(before, s(&["journalctl", "--cursor", "s=abc;i=1", "-o", "json", "--no-pager", "-n", "21", "-r"]));
        assert_eq!(after, s(&["journalctl", "--cursor", "s=abc;i=1", "-o", "json", "--no-pager", "-n", "21"]));
    }

    #[test]
    fn failed_units_from_fixtures() {
        let r = FakeRunner::new()
            .reply(&["systemctl", "--failed", "--output=json", "--no-pager"], 0, FAILED_SYSTEM, b"")
            .reply(&["systemctl", "--user", "--failed", "--output=json", "--no-pager"], 0, FAILED_USER, b"");
        let f = failed_units(&r);
        assert_eq!(f.len(), 4);
        assert_eq!((f[0].name.as_str(), f[0].scope.as_str(), f[0].description.as_str()), ("example-sync.service", "system", "Example sync job"));
        assert_eq!(f[2].scope, "user");
        assert!(r.calls().contains(&s(&["systemctl", "--user", "--failed", "--output=json", "--no-pager"])));
    }

    #[test]
    fn failed_units_checked_is_none_unless_both_scopes_were_read() {
        let sys = ["systemctl", "--failed", "--output=json", "--no-pager"];
        let usr = ["systemctl", "--user", "--failed", "--output=json", "--no-pager"];
        let both = FakeRunner::new().reply(&sys, 0, FAILED_SYSTEM, b"").reply(&usr, 0, FAILED_USER, b"");
        assert_eq!(failed_units_checked(&both).unwrap().len(), 4);
        assert!(failed_units_checked(&FakeRunner::new()).is_none(), "no systemctl");
        let one = FakeRunner::new().reply(&sys, 0, FAILED_SYSTEM, b"");
        assert!(failed_units_checked(&one).is_none(), "the user scope could not be read");
        assert_eq!(failed_units(&one).len(), 2, "the loose reader still gives what it has");
        let junk = FakeRunner::new().reply(&sys, 0, FAILED_SYSTEM, b"").reply(&usr, 1, b"Failed to connect to bus", b"");
        assert!(failed_units_checked(&junk).is_none());
        let empty = FakeRunner::new().reply(&sys, 0, b"[]", b"").reply(&usr, 0, b"[]", b"");
        assert_eq!(failed_units_checked(&empty), Some(vec![]), "a good read of nothing is nothing");
    }

    #[test]
    fn failed_units_survive_missing_systemctl() {
        assert!(failed_units(&FakeRunner::new()).is_empty());
    }

    fn full_runner() -> FakeRunner {
        FakeRunner::new()
            .reply(&["journalctl"], 0, ERRORS, b"")
            .reply(&["coredumpctl"], 0, COREDUMPS, b"")
            .reply(&["systemctl", "--failed"], 0, FAILED_SYSTEM, b"")
            .reply(&["systemctl", "--user"], 0, FAILED_USER, b"")
    }

    #[test]
    fn summary_collects_the_three_blocks() {
        let r = full_runner();
        let sm = summary(&r, Range::ThisBoot, &[], 1_800_000_000, 0);
        assert!(sm.readable);
        assert!(!sm.truncated);
        assert_eq!(sm.failed.len(), 4);
        assert!(!sm.crashes.is_empty());
        assert!(sm.groups.iter().any(|g| g.count > 10));
        let argv = r.calls().into_iter().find(|c| c[0] == "journalctl").unwrap();
        assert_eq!(argv, journal_argv(Range::ThisBoot, MinLevel::Errors, None, None, 5000, None));
    }

    #[test]
    fn summary_filters_crashes_by_range() {
        let r = full_runner();
        let all = summary(&r, Range::ThisBoot, &[], 1_800_000_000, 0).crashes;
        let first = all.iter().map(|c| c.time_s).min().unwrap();
        let after_first = summary(&r, Range::ThisBoot, &[], 1_800_000_000, first + 1).crashes;
        assert_eq!(after_first.len(), all.len() - 1);
        let prev = summary(&r, Range::PreviousBoot, &[], 1_800_000_000, first + 1).crashes;
        assert_eq!(prev.len(), 1);
        let last = all.iter().map(|c| c.time_s).max().unwrap();
        assert_eq!(summary(&r, Range::LastHour, &[], last + 60, 0).crashes.len(), 1);
        assert!(!summary_at(&r, Range::Today, &[], last + 60, 0, last - 100).crashes.is_empty());
        assert_eq!(summary(&r, Range::ThisBoot, &[], last + 60, 0).crashes[0].time_s, last);
    }

    #[test]
    fn today_starts_at_local_midnight_not_utc_midnight() {
        let r = full_runner();
        let last = summary(&r, Range::ThisBoot, &[], 1_900_000_000, 0).crashes.iter().map(|c| c.time_s).max().unwrap();
        // Local midnight just after the crash: it is "yesterday"; just before it: "today".
        assert!(summary_at(&r, Range::Today, &[], last + 60, 0, last + 1).crashes.iter().all(|c| c.time_s > last));
        assert!(summary_at(&r, Range::Today, &[], last + 60, 0, last).crashes.iter().any(|c| c.time_s == last));
        // The real conversion: at or before now, less than a day and a bit back (DST), and a multiple of 15 min from the UTC grid.
        let now = 1_796_300_000;
        let m = local_midnight_s(now);
        assert!(m <= now && now - m < 86_400 + 3_600);
        assert_eq!(m.rem_euclid(900), 0);
    }

    #[test]
    fn unreadable_journal_sets_readable_false() {
        let r = FakeRunner::new().reply(&["journalctl"], 1, b"", b"Hint: You are currently not seeing messages from other users. Permission denied");
        let sm = summary(&r, Range::ThisBoot, &[], 0, 0);
        assert!(!sm.readable);
        assert!(sm.groups.is_empty());
    }

    #[test]
    fn insufficient_permissions_with_exit_zero_is_unreadable_too() {
        let r = FakeRunner::new().reply(&["journalctl"], 0, b"", b"No journal files were opened due to insufficient permissions.");
        assert!(!summary(&r, Range::ThisBoot, &[], 0, 0).readable);
    }

    #[test]
    fn missing_previous_boot_is_an_empty_summary_with_a_note() {
        let r = FakeRunner::new().reply(&["journalctl"], 1, b"", b"No journal boot entry found for the specified boot (-1).");
        let sm = summary(&r, Range::PreviousBoot, &[], 0, 0);
        assert!(sm.readable);
        assert!(sm.groups.is_empty() && sm.failed.is_empty());
        assert!(sm.note.unwrap().contains("earlier"));
    }

    #[test]
    fn ignored_keys_hide_groups_in_summary() {
        let r = full_runner();
        let all = summary(&r, Range::ThisBoot, &[], 1_800_000_000, 0);
        let key = all.groups[0].key.clone();
        let some = summary(&r, Range::ThisBoot, std::slice::from_ref(&key), 1_800_000_000, 0);
        assert!(some.groups.iter().all(|g| g.key != key));
    }

    #[test]
    fn truncated_when_the_cap_is_reached() {
        let line = "{\"__CURSOR\":\"a\",\"__REALTIME_TIMESTAMP\":\"5\",\"PRIORITY\":\"3\",\"SYSLOG_IDENTIFIER\":\"foo\",\"MESSAGE\":\"one\"}\n";
        let data = line.repeat(5000);
        let r = FakeRunner::new().reply(&["journalctl"], 0, data.as_bytes(), b"");
        assert!(summary(&r, Range::ThisBoot, &[], 0, 0).truncated);
    }

    fn lines(n: usize) -> Vec<u8> {
        (0..n)
            .map(|i| format!("{{\"__CURSOR\":\"c{i}\",\"__REALTIME_TIMESTAMP\":\"{}\",\"PRIORITY\":\"3\",\"SYSLOG_IDENTIFIER\":\"foo\",\"MESSAGE\":\"m{i}\"}}\n", 1000 - i))
            .collect::<String>()
            .into_bytes()
    }

    #[test]
    fn raw_first_page_asks_for_one_extra_row_and_reports_more() {
        let r = FakeRunner::new().reply(&["journalctl"], 0, &lines(PAGE + 2), b"");
        let p = raw(&r, Range::ThisBoot, MinLevel::Errors, None, None, None).unwrap();
        assert_eq!(p.entries.len(), PAGE);
        assert_eq!(p.next_cursor.as_deref(), Some("c199"));
        let argv = &r.calls()[0];
        assert_eq!(argv, &journal_argv(Range::ThisBoot, MinLevel::Errors, None, None, PAGE + 2, None));
        assert!(argv.contains(&"202".to_string()));
    }

    #[test]
    fn raw_later_page_drops_the_cursor_row_and_ends_cleanly() {
        let r = FakeRunner::new().reply(&["journalctl"], 0, &lines(5), b"");
        let p = raw(&r, Range::ThisBoot, MinLevel::Errors, None, None, Some("c0")).unwrap();
        let got: Vec<&str> = p.entries.iter().map(|e| e.cursor.as_str()).collect();
        assert_eq!(got, ["c1", "c2", "c3", "c4"]);
        assert_eq!(p.next_cursor, None);
        assert!(r.calls()[0].windows(2).any(|w| w == ["--cursor", "c0"]));
    }

    #[test]
    fn raw_rejects_dash_source_and_flags_unreadable() {
        let r = FakeRunner::new();
        assert!(raw(&r, Range::ThisBoot, MinLevel::Errors, Some("-x"), None, None).is_err());
        assert!(r.calls().is_empty());
        let r = FakeRunner::new().reply(&["journalctl"], 1, b"", b"Permission denied");
        assert!(!raw(&r, Range::ThisBoot, MinLevel::Errors, None, None, None).unwrap().readable);
    }

    #[test]
    fn context_returns_twenty_each_side_in_time_order() {
        let before = lines(21); // entry c0 (newest) then 20 older
        let after: Vec<u8> = (0..21)
            .map(|i| format!("{{\"__CURSOR\":\"a{i}\",\"__REALTIME_TIMESTAMP\":\"{}\",\"PRIORITY\":\"6\",\"SYSLOG_IDENTIFIER\":\"foo\",\"MESSAGE\":\"a{i}\"}}\n", 1000 + i))
            .collect::<String>()
            .into_bytes();
        let (b_argv, a_argv) = context_argv("X");
        let r = FakeRunner::new().reply(&b_argv.iter().map(String::as_str).collect::<Vec<_>>(), 0, &before, b"").reply(&a_argv.iter().map(String::as_str).collect::<Vec<_>>(), 0, &after, b"");
        let c = context(&r, "X").unwrap();
        assert_eq!(c.entry.as_ref().unwrap().cursor, "c0");
        assert_eq!(c.before.len(), 20);
        assert!(c.before.windows(2).all(|w| w[0].time_us < w[1].time_us));
        assert_eq!(c.after.len(), 20);
        assert_eq!(c.after[0].cursor, "a1");
        assert!(context(&r, "--vacuum").is_err());
    }

    /// Needs a readable journal; run with `cargo test -- --ignored real_journal`.
    #[test]
    #[ignore]
    fn real_journal_pages_do_not_overlap() {
        let r = crate::runner::RealRunner;
        let a = raw(&r, Range::ThisBoot, MinLevel::Errors, None, None, None).unwrap();
        assert!(a.readable);
        let cur = a.next_cursor.clone().expect("more than one page of errors");
        let b = raw(&r, Range::ThisBoot, MinLevel::Errors, None, None, Some(&cur)).unwrap();
        assert_eq!(a.entries.len(), PAGE);
        assert!(b.entries.first().unwrap().time_us <= a.entries.last().unwrap().time_us);
        assert!(!b.entries.iter().any(|e| e.cursor == a.entries.last().unwrap().cursor));
        assert!(a.entries.iter().all(|x| !b.entries.iter().any(|y| y.cursor == x.cursor)));
        let c = context(&r, &a.entries[3].cursor).unwrap();
        assert_eq!(c.entry.unwrap().cursor, a.entries[3].cursor);
        let k = raw(&r, Range::PreviousBoot, MinLevel::Everything, Some("kernel"), Some("usb"), None).unwrap();
        assert!(k.entries.iter().all(|e| e.source == "kernel"));
    }
}
