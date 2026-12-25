//! The Logs page: journal queries, grouping of repeated errors, failed services.

use crate::crashes::Crash;
use crate::runner::Runner;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Most different messages listed (the kernel's and everybody else's, errors and warnings, each for themselves), and the
/// most lines asked of `journalctl` at a time.
pub const SUMMARY_LIMIT: usize = 5000;
/// Most different messages listed of one program, its errors and its warnings each for themselves; further ones are only
/// counted (`LeftOut`), except those the check can explain. So a program with a new text in every line hides nothing else.
const PER_SOURCE: usize = 500;
/// Lines of one message kept whole; the rest of them are only counted.
const PER_MESSAGE: usize = 500;
/// Most lines looked at, whatever is in them.
const READ_LIMIT: usize = 100_000;
/// After this long no further part of the log is asked for, except for the serious lines before that place.
const READ_MORE_FOR: std::time::Duration = std::time::Duration::from_secs(2);
/// Longest any part after the first may take.
const LATER_PART_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);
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
            // Any program can call itself "kernel"; only the kernel's own lines come in this way.
            let kernel = text_field(&d, "_TRANSPORT").as_deref() == Some("kernel");
            let name = |k: &str| text_field(&d, k).filter(|n| kernel || n != "kernel");
            let source = name("SYSLOG_IDENTIFIER").or_else(|| name("_COMM")).unwrap_or_else(|| if kernel { "kernel" } else { "unknown" }.to_string());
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
/// message changes. Three more numbers stay because they change what the line means: error 28 (no room left), that a
/// request to a drive carried no data, and that the processor could not repair an error (bit 61 of a bank's status).
pub fn normalize_for(source: &str, msg: &str) -> String {
    if source != "kernel" {
        return normalize_plain(msg);
    }
    if let Some(c) = warning_site().captures(msg) {
        let rest = c.get(3).map_or(String::new(), |m| normalize_plain(m.as_str()));
        let head = normalize_plain(&c[1]);
        return if rest.is_empty() { format!("{head} {}", &c[2]) } else { format!("{head} {} {rest}", &c[2]) };
    }
    let norm = normalize_plain(msg);
    if msg.contains("aborted (error -28)") || msg.contains("aborted (-28)") {
        return norm.replace("aborted (error -<n>)", "aborted (-ENOSPC)").replace("aborted (-<n>)", "aborted (-ENOSPC)");
    }
    if msg.starts_with("EXT4-fs ") && msg.ends_with(" with error 28") {
        return norm.replace(" with error <n>", " with error ENOSPC");
    }
    if msg.contains("critical target error, ") && msg.contains(" phys_seg 0 ") {
        return norm.replace(" phys_seg <n> ", " phys_seg 0 ");
    }
    if msg.starts_with("mce: [Hardware Error]: CPU ") {
        let status = msg.rsplit(' ').next().and_then(|s| u64::from_str_radix(s, 16).ok()).unwrap_or(0);
        if let (true, Some((head, _))) = (status & 1 << 61 != 0, norm.rsplit_once(' ')) {
            return format!("{head} <uncorrected>");
        }
    }
    norm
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
    let norms: Vec<String> = entries.iter().map(|e| normalize_for(&e.source, &e.message)).collect();
    group_normed(entries, &norms, ignored)
}

fn group_normed(entries: &[LogEntry], norms: &[String], ignored: &[String]) -> Vec<Group> {
    let mut by_key: HashMap<String, Group> = HashMap::new();
    for (e, norm) in entries.iter().zip(norms) {
        let key = format!("{}\u{1f}{norm}", e.source);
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
/// How many damaged files one group remembers (the card names a few and gives the number).
pub const MAX_FILES: usize = 500;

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
    /// The damaged files the lines name, newest first, each once (see `named_file`).
    pub files: Vec<NamedFile>,
    /// Set for a line that is part of a longer report another line starts (see `Tag::PartOf`): the id of what it belongs to.
    pub part_of: Option<&'static str>,
}

/// A file a Btrfs line calls damaged: `… root 256 inode 42 offset 0 … (path: srv/data.bin)`. The path starts at the top
/// of that root (a subvolume or a snapshot), not at `/`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct NamedFile {
    pub device: String,
    pub root: u64,
    pub inode: u64,
    pub path: String,
}

pub fn named_file(message: &str) -> Option<NamedFile> {
    static R: OnceLock<Regex> = OnceLock::new();
    if !message.starts_with("BTRFS ") {
        return None;
    }
    let re = R.get_or_init(|| Regex::new(r"^BTRFS [a-z]+ \(device ([A-Za-z0-9-]+)[^)]*\): .{0,20}(?:checksum|i/o) error at logical .*? root (\d+),? inode (\d+) .*?\(path: (.+)$").expect("fixed pattern"));
    let c = re.captures(message)?;
    let path = c[4].strip_suffix(')').unwrap_or(&c[4]);
    Some(NamedFile { device: c[1].to_string(), root: c[2].parse().ok()?, inode: c[3].parse().ok()?, path: path.to_string() })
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

fn variant_patterns() -> &'static [Regex; 5] {
    static P: OnceLock<[Regex; 5]> = OnceLock::new();
    P.get_or_init(|| {
        [
            Regex::new(r"^(\S+\.[a-z]+): (?:Failed with result|Main process exited|Start request repeated|Scheduled restart job|[\w-]+ operation timed out|Watchdog timeout)").expect("fixed pattern"),
            Regex::new(r"^(?:Failed to start|Timed out starting) (\S.*?)\.?$").expect("fixed pattern"),
            Regex::new(r"\busb (usb\d+-port\d+|\d+-\d+(?:\.\d+)*(?:-port\d+)?)\b").expect("fixed pattern"),
            Regex::new(r"\b(ata\d+(?:\.\d+)?)\b").expect("fixed pattern"),
            Regex::new(r"\b(nvme\d+n\d+(?:p\d+)?|mmcblk\d+(?:p\d+)?|(?:sd|vd)[a-z]{1,2}\d*|dm-\d+|md\d+)\b").expect("fixed pattern"),
        ]
    })
}

/// The subject token normalize blanks out: USB port/device (`6-4-port2`, `3-1.2`), block device (`sda1`,
/// `nvme0n1p2`, `mmcblk0p1`, `dm-0`), ATA link (`ata3`, `ata3.00`), or the service that failed (`backup@1.service`, or the
/// words it is called with).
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
        named: std::collections::HashSet<NamedFile>,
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
                files: Vec::new(),
                part_of,
            },
            variants: HashMap::new(),
            named: Default::default(),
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
            if e.source == "kernel" && a.d.files.len() < MAX_FILES {
                if let Some(f) = named_file(&e.message).filter(|f| a.named.insert(f.clone())) {
                    a.d.files.push(f);
                }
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
    /// When capped: everything from this time on was looked at (`None` when that is not known).
    pub since_us: Option<i64>,
    pub left_out: Option<LeftOut>,
    pub readable: bool,
    pub note: Option<String>,
}

/// Lines that are counted but not listed: their programs wrote too many different ones.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LeftOut {
    pub lines: u64,
    /// How many programs, and the one with the most of them.
    pub programs: usize,
    pub program: String,
}

/// The only fields the check reads (see `parse_journal`). `journalctl` always adds `__CURSOR`,
/// `__REALTIME_TIMESTAMP`, `__MONOTONIC_TIMESTAMP` and `_BOOT_ID`, which give the "Show in the log" cursor and every
/// time the timing and burst rules use. Asking for less keeps a busy period's read well under the size cap.
pub const CHECK_FIELDS: &str = "--output-fields=MESSAGE,PRIORITY,SYSLOG_IDENTIFIER,_COMM,_TRANSPORT";
/// The most bytes the check keeps of its journal read (every other command keeps `runner::DEFAULT_MAX_OUTPUT`).
pub const CHECK_MAX_OUTPUT: u64 = 32 * 1024 * 1024;
/// The check's own time limit for its read; a runner with a tighter limit (`WithTimeout`) keeps its own.
const CHECK_READ_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);
/// The same for the Logs page, where somebody waits for it.
const PAGE_READ_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// One read of the log. Output past `max_output` stops the command there: the lines that arrived whole are kept, and
/// `true` says so.
fn read_journal(runner: &dyn Runner, argv: &[String], timeout: std::time::Duration, max_output: u64) -> std::io::Result<(crate::runner::Output, bool)> {
    let opts = crate::runner::RunOpts { stdin: &[], cwd: None, env: &[("LC_ALL", "C")], clear_env: false, timeout, cancel: None, max_output };
    runner.run_with(argv, &opts).map(|o| (o, false)).or_else(|e| crate::runner::capped_output(e).map(|o| (o, true)))
}

/// Whether this is a line the kernel's firewall wrote about one packet: `<any prefix>IN=eth0 OUT= MAC=… SRC=…`
/// (`nf_log_syslog.c`), whichever program set the firewall up.
pub fn packet_line(source: &str, message: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    source == "kernel" && message.contains(" OUT=") && R.get_or_init(|| Regex::new(r"IN=\S* OUT=\S* (?:PHYSIN=|PHYSOUT=|MAC|SRC=|ARP )").expect("fixed pattern")).is_match(message)
}

/// The further lines of a message that came more than `PER_MESSAGE` times: when, how serious, and about what.
#[derive(Default)]
struct More {
    times_us: Vec<i64>,
    priority: u8,
    variants: HashMap<String, u64>,
}

/// What a read of the log gave, newest first: the lines kept whole with their normalised messages, and by group key what
/// was only counted (a key in `more` always has lines in `entries` too).
#[derive(Default)]
struct LogRead {
    entries: Vec<LogEntry>,
    norms: Vec<String>,
    more: HashMap<String, More>,
    lines: usize,
    /// Older lines were left unread, and the time from which on all were looked at.
    cut: bool,
    since_us: Option<i64>,
    /// Lines whose message is not listed (see `PER_SOURCE`), by program.
    left_out: HashMap<String, u64>,
    /// How often each listed message came.
    seen: HashMap<String, usize>,
    /// The different messages listed, by program (`""`: all but the kernel's) and whether they are errors.
    listed: HashMap<(String, bool), usize>,
    packets: usize,
}

impl LogRead {
    fn take(&mut self, e: LogEntry) {
        self.lines += 1;
        let norm = normalize_for(&e.source, &e.message);
        let key = format!("{}\u{1f}{norm}", e.source);
        let kernel = e.source == "kernel";
        if !self.seen.contains_key(&key) {
            let error = e.priority <= 3;
            let listed = |who: &str| self.listed.get(&(who.to_string(), error)).copied().unwrap_or(0);
            let full = if kernel { listed("kernel") >= SUMMARY_LIMIT } else { listed(&e.source) >= PER_SOURCE || listed("") >= SUMMARY_LIMIT };
            // What the check can explain is never left out.
            if full && crate::diagnose::catalogue::family_of(&e.source, &norm).is_none() {
                *self.left_out.entry(e.source).or_insert(0) += 1;
                return;
            }
            for who in [Some(e.source.as_str()), (!kernel).then_some("")].into_iter().flatten() {
                *self.listed.entry((who.to_string(), error)).or_insert(0) += 1;
            }
        }
        let n = self.seen.entry(key.clone()).or_insert(0);
        *n += 1;
        let packet = packet_line(&e.source, &e.message);
        self.packets += usize::from(packet);
        // The kernel's own lines are all kept: a report has many, and they mean nothing without its first one.
        if (kernel && !packet) || *n <= CHECK_SAMPLES || (if packet { self.packets } else { *n }) <= PER_MESSAGE {
            self.norms.push(norm);
            self.entries.push(e);
            return;
        }
        let m = self.more.entry(key).or_insert_with(|| More { priority: u8::MAX, ..Default::default() });
        m.times_us.push(e.time_us);
        m.priority = m.priority.min(e.priority);
        if let Some(v) = variant_of(&e.message) {
            *m.variants.entry(v).or_insert(0) += 1;
        }
    }

    fn left_out(&self) -> Option<LeftOut> {
        let (program, _) = self.left_out.iter().max_by_key(|(name, n)| (**n, std::cmp::Reverse(name.as_str())))?;
        Some(LeftOut { lines: self.left_out.values().sum(), programs: self.left_out.len(), program: program.clone() })
    }
}

enum NoRead {
    Permission,
    /// The command ended with an error; what it wrote.
    Failed(Vec<u8>),
    NotRun,
}

/// When `range` starts, for the reads that go on from a place in the log: `journalctl` takes a time or a place, not both.
fn period_start_us(range: Range) -> Option<i64> {
    let now = crate::now_s();
    match range {
        Range::LastHour => Some((now - 3600) * 1_000_000),
        Range::Today => Some(local_midnight_s(now) * 1_000_000),
        Range::ThisBoot | Range::PreviousBoot => None,
    }
}

/// `argv` starting at the line `cursor` instead (itself included). A period's start is left to the caller.
fn from_cursor(argv: &[String], cursor: &str) -> Vec<String> {
    let mut a = argv.to_vec();
    if let Some(i) = a.iter().position(|x| x == "--since") {
        a.drain(i..i + 2);
    }
    a.splice(1..1, ["--cursor".to_string(), cursor.to_string()]);
    a
}

/// From `cursor` on back: the lines of `argv` that are more serious than its least serious ones, and of those the kernel's
/// (not the firewall's, which can be thousands).
fn serious_argvs(argv: &[String], cursor: &str) -> Vec<Vec<String>> {
    let a = from_cursor(argv, cursor);
    let Some((i, p)) = a.iter().position(|x| x == "-p").and_then(|i| Some((i, a.get(i + 1)?.parse::<u8>().ok().filter(|p| *p > 0)?))) else { return Vec::new() };
    let (mut worse, mut kernel) = (a.clone(), a);
    worse[i + 1] = (p - 1).to_string();
    kernel.drain(i..i + 2);
    kernel.extend(["--grep".to_string(), "^(?!.* OUT=)".to_string(), "_TRANSPORT=kernel".to_string(), format!("PRIORITY={p}")]);
    vec![worse, kernel]
}

/// `argv` without its `--grep`; `None` when it has none.
fn without_grep(argv: &[String]) -> Option<Vec<String>> {
    let i = argv.iter().position(|x| x == "--grep")?;
    let mut a = argv.to_vec();
    a.drain(i..i + 2);
    Some(a)
}

/// Reads the log for `argv` (newest first, `SUMMARY_LIMIT` lines at a time) back to its end, or to `start_us`. Nothing
/// that floods it hides the rest: a message keeps `PER_MESSAGE` lines whole, all of the firewall's together the same, a
/// program lists `PER_SOURCE` different ones. It stops after `READ_LIMIT` lines or `READ_MORE_FOR` and then says so, and
/// looks at the newest serious lines before that place (`serious_argvs`).
fn read_lines(runner: &dyn Runner, argv: &[String], range: Range, timeout: std::time::Duration, max_output: u64) -> Result<LogRead, NoRead> {
    read_lines_for(runner, argv, period_start_us(range), timeout, max_output, READ_MORE_FOR)
}

fn read_lines_for(runner: &dyn Runner, argv: &[String], start_us: Option<i64>, timeout: std::time::Duration, max_output: u64, more_for: std::time::Duration) -> Result<LogRead, NoRead> {
    let started = std::time::Instant::now();
    let mut r = LogRead::default();
    let mut from: Option<String> = None;
    loop {
        let read = match &from {
            None => read_journal(runner, argv, timeout, max_output),
            Some(c) => read_journal(runner, &from_cursor(argv, c), timeout.min(LATER_PART_LIMIT), max_output),
        };
        let (out, cut) = match read {
            Ok((out, _)) if from.is_none() && is_permission_problem(&out.stderr) => return Err(NoRead::Permission),
            Ok((out, cut)) if out.status == 0 || cut => (out, cut),
            // What was read before stays, and says how far back it goes.
            _ if from.is_some() => {
                r.cut = true;
                return Ok(r);
            }
            Ok((out, _)) => return Err(NoRead::Failed(out.stderr)),
            Err(_) => return Err(NoRead::NotRun),
        };
        let page = parse_journal(&out.stdout, MAX_MESSAGE);
        let full = cut || page.len() >= SUMMARY_LIMIT;
        let next = page.last().map(|e| e.cursor.clone()).filter(|c| cursor_ok(c) && from.as_ref() != Some(c));
        for e in page {
            if from.as_ref() == Some(&e.cursor) {
                continue;
            }
            if from.is_some() && start_us.is_some_and(|s| e.time_us < s) {
                r.since_us = None;
                return Ok(r);
            }
            r.since_us = Some(e.time_us);
            r.take(e);
        }
        if !full {
            r.since_us = None;
            return Ok(r);
        }
        if cut || next.is_none() || r.lines + SUMMARY_LIMIT > READ_LIMIT || started.elapsed() >= more_for {
            r.cut = true;
            for argv in next.iter().flat_map(|c| serious_argvs(argv, c)) {
                let read = |argv: &[String]| read_journal(runner, argv, timeout.min(LATER_PART_LIMIT), max_output).ok().map(|(out, _)| out);
                let Some(mut out) = read(&argv) else { continue };
                // A `journalctl` built without patterns: better with the firewall's lines than not at all.
                if let Some(plain) = without_grep(&argv).filter(|_| out.status != 0 && String::from_utf8_lossy(&out.stderr).contains("pattern matching")) {
                    let Some(again) = read(&plain) else { continue };
                    out = again;
                }
                for e in parse_journal(&out.stdout, MAX_MESSAGE).into_iter().filter(|e| next.as_ref() != Some(&e.cursor) && start_us.is_none_or(|s| e.time_us >= s)) {
                    r.take(e);
                }
            }
            let mut both: Vec<(LogEntry, String)> = r.entries.into_iter().zip(r.norms).collect();
            both.sort_by_key(|(e, _)| std::cmp::Reverse(e.time_us));
            (r.entries, r.norms) = both.into_iter().unzip();
            return Ok(r);
        }
        from = next;
    }
}

/// Adds what was only counted to the groups made of the kept lines. A message left out of them (ignored) stays left out.
fn add_more(groups: &mut [GroupDetail], more: HashMap<String, More>) {
    for (key, m) in more {
        // A line of a kernel report can be in two groups (its own, and a report's): the larger one takes the rest.
        let Some(g) = groups.iter_mut().filter(|g| g.key == key).max_by_key(|g| g.count) else { continue };
        g.count += m.times_us.len() as u64;
        g.priority = g.priority.min(m.priority);
        g.times_us.extend(m.times_us);
        g.times_us.sort_unstable();
        (g.first_us, g.last_us) = (g.times_us[0], g.times_us[g.times_us.len() - 1]);
        for (v, n) in m.variants {
            match g.variants.iter_mut().find(|(name, _)| *name == v) {
                Some(have) => have.1 += n,
                None => g.variants.push((v, n)),
            }
        }
        g.variants.sort_by(|x, y| y.1.cmp(&x.1).then_with(|| x.0.cmp(&y.0)));
        g.variants.truncate(MAX_VARIANTS);
    }
}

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
    match read_lines(runner, &argv, range, CHECK_READ_LIMIT, max_output) {
        Ok(read) => {
            c.lines = read.lines;
            c.since_us = read.since_us;
            c.capped = read.cut;
            c.left_out = read.left_out();
            let tags = tagger(&read.entries, &read.norms, ignored);
            (c.groups, c.ignored_groups) = group_detail_tagged(&read.entries, &read.norms, &tags, ignored);
            add_more(&mut c.groups, read.more);
        }
        Err(NoRead::Permission) => c.readable = false,
        Err(NoRead::Failed(stderr)) => c.note = Some(trouble(range, &stderr)),
        Err(NoRead::NotRun) => c.note = Some("The log could not be read just now.".into()),
    }
    c
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct FailedUnit {
    pub name: String,
    pub scope: String,
    pub description: String,
    /// Only for an earlier session: what its log says happened.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub past: Option<PastFail>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct PastFail {
    /// "start": it did not start. "slow": it took too long and was ended. "limit": it was started too often.
    /// "memory": it ran out of memory. "hung": it stopped answering. "resources": the system could not give it what it
    /// needs. "error": it stopped with an error.
    pub how: &'static str,
    /// The last time, and how many times in all.
    pub last_us: i64,
    pub count: u64,
    /// The log has it starting once more after the last time.
    pub again: bool,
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

pub(crate) fn failed_scope(runner: &dyn Runner, scope: &str) -> Option<Vec<FailedUnit>> {
    let mut argv = vec!["systemctl".to_string()];
    if scope == "user" {
        argv.push("--user".into());
    }
    argv.extend(["--failed", "--output=json", "--no-pager"].map(String::from));
    let out = runner.run_c_locale(&argv).ok()?;
    let rows = serde_json::from_slice::<Vec<UnitRow>>(&out.stdout).ok()?;
    Some(rows.into_iter().map(|r| FailedUnit { name: r.unit, scope: scope.into(), description: r.description, past: None }).collect())
}

/// The same, but `None` unless both scopes ran and their answers parsed: "could not look" is not "nothing failed".
pub fn failed_units_checked(runner: &dyn Runner) -> Option<Vec<FailedUnit>> {
    let mut all = failed_scope(runner, "system")?;
    all.extend(failed_scope(runner, "user")?);
    Some(all)
}

// The service manager's own marks for these events (`systemd/sd-messages.h`); its words differ between versions.
const START_JOB_ENDED: &str = "be02cf6855d2428ba40df7e9d022f03d";
const FAILED_RESULT: &str = "d9b373ed55a64feb8242e02dbe79a49c";
const UNIT_STARTED: &str = "39f53479d3a045ac8e11786248231fbf";
const COREDUMP: &str = "fc2e22bc6ee647b6b90729ab34a250b1";
const PAST_FIELDS: &str = "--output-fields=MESSAGE_ID,MESSAGE,UNIT,USER_UNIT,_UID,_PID,JOB_RESULT,UNIT_RESULT,COREDUMP_EXE,COREDUMP_PID,COREDUMP_SIGNAL";
/// Most events read of an earlier session: a unit that fails every minute for a month leaves room for the others.
const PAST_LIMIT: usize = 50_000;
/// Most units looked up a second time (for their description, and whether they started again).
const PAST_LOOKED_UP: usize = 40;

#[derive(Default)]
struct Past {
    failed: Vec<FailedUnit>,
    crashes: Vec<Crash>,
    /// There were more events than were read: the oldest are not in it.
    cut: bool,
}

/// Hands every event to `each`, newest first. `None` when the log could not be read, `true` when there were more than
/// `limit` (or more than fits).
fn past_events(runner: &dyn Runner, matches: Vec<String>, limit: usize, mut each: impl FnMut(&serde_json::Value)) -> Option<bool> {
    let mut argv: Vec<String> = ["journalctl", "-b", "-1", "-o", "json", "--no-pager", "-r", "-n", &limit.to_string(), PAST_FIELDS].map(String::from).into();
    argv.extend(matches);
    let (out, cut) = read_journal(runner, &argv, PAGE_READ_LIMIT, CHECK_MAX_OUTPUT).ok().filter(|(o, cut)| (o.status == 0 || *cut) && !is_permission_problem(&o.stderr))?;
    let mut n = 0;
    for e in out.stdout.split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice(l).ok()) {
        n += 1;
        each(&e);
    }
    Some(cut || n >= limit)
}

fn text<'a>(e: &'a serde_json::Value, field: &str) -> &'a str {
    e[field].as_str().unwrap_or_default()
}

/// The scope and name of the unit an event is about: the system's from the service manager itself, one's own from the
/// account `uid`. Anybody else's, and what another program wrote, is left out.
fn unit_of(e: &serde_json::Value, uid: u32) -> Option<(&'static str, String)> {
    if !text(e, "UNIT").is_empty() && text(e, "_PID") == "1" {
        return Some(("system", text(e, "UNIT").to_string()));
    }
    (!text(e, "USER_UNIT").is_empty() && text(e, "_UID") == uid.to_string()).then(|| ("user", text(e, "USER_UNIT").to_string()))
}

/// "Started example.service - Example job." without the first word, the name and the full stop.
fn description_in(message: &str, name: &str) -> String {
    let m = message.strip_prefix("Failed to start ").or_else(|| message.strip_prefix("Started ")).unwrap_or_default();
    let m = m.strip_suffix('.').unwrap_or(m);
    let m = m.strip_prefix(name).map_or(m, |r| r.strip_prefix(" - ").unwrap_or(r));
    m.trim().to_string()
}

/// What failed and what crashed in the session before this one, from that session's own log. `None` when it could not
/// be read. A start that only waited for something else, and a drive that never turned up, are not services that failed.
fn past_session(runner: &dyn Runner, uid: u32, limit: usize) -> Option<Past> {
    let mut p = Past::default();
    let wanted = vec![format!("MESSAGE_ID={START_JOB_ENDED}"), "+".into(), format!("MESSAGE_ID={FAILED_RESULT}"), "+".into(), format!("MESSAGE_ID={COREDUMP}")];
    // Newest first: the first event met for a unit is its last one.
    p.cut = past_events(runner, wanted, limit, |e| {
        let at: i64 = text(e, "__REALTIME_TIMESTAMP").parse().unwrap_or(0);
        let id = text(e, "MESSAGE_ID");
        if id == COREDUMP {
            p.crashes.push(Crash { id: format!("{at}-{}", text(e, "COREDUMP_PID")), time_s: at / 1_000_000, exe: text(e, "COREDUMP_EXE").into(), signal: text(e, "COREDUMP_SIGNAL").parse().map(crate::crashes::signal_name).unwrap_or_default() });
            return;
        }
        let job = id == START_JOB_ENDED;
        let how = match (job, text(e, "JOB_RESULT"), text(e, "UNIT_RESULT")) {
            (true, "failed" | "timeout" | "assert", _) => "start",
            (true, ..) => return,
            (false, _, "timeout") => "slow",
            (false, _, "start-limit-hit" | "unit-start-limit-hit" | "trigger-limit-hit") => "limit",
            (false, _, "oom-kill") => "memory",
            (false, _, "watchdog") => "hung",
            (false, _, "resources") => "resources",
            _ => "error",
        };
        let Some((scope, name)) = unit_of(e, uid).filter(|(_, n)| !n.ends_with(".device")) else { return };
        let i = p.failed.iter().position(|f| f.scope == scope && f.name == name).unwrap_or_else(|| {
            p.failed.push(FailedUnit { name: name.clone(), scope: scope.into(), description: String::new(), past: Some(PastFail { how, last_us: at, count: 0, again: false }) });
            p.failed.len() - 1
        });
        if job {
            p.failed[i].description = description_in(text(e, "MESSAGE"), &name);
        } else if let Some(f) = &mut p.failed[i].past {
            // A start that failed logs both events; this one is there for every failure.
            f.count += 1;
        }
    })?;
    if p.failed.is_empty() {
        return Some(p);
    }
    let named = |scope: &str, field: &str| -> Vec<String> {
        let units: Vec<String> = p.failed.iter().take(PAST_LOOKED_UP).filter(|f| f.scope == scope).map(|f| format!("{field}={}", f.name)).collect();
        if units.is_empty() { units } else { [vec![format!("MESSAGE_ID={UNIT_STARTED}")], units].concat() }
    };
    let (system, user) = (named("system", "UNIT"), named("user", "USER_UNIT"));
    let or = if system.is_empty() || user.is_empty() { vec![] } else { vec!["+".to_string()] };
    // Without an answer nothing is said about a later start.
    past_events(runner, [system, or, user].concat(), limit, |e| {
        let Some((scope, name)) = unit_of(e, uid) else { return };
        let Some(f) = p.failed.iter_mut().find(|f| f.scope == scope && f.name == name) else { return };
        if f.description.is_empty() {
            f.description = description_in(text(e, "MESSAGE"), &name);
        }
        if let Some(past) = &mut f.past {
            past.again |= text(e, "__REALTIME_TIMESTAMP").parse::<i64>().is_ok_and(|t| t > past.last_us);
        }
    });
    for past in p.failed.iter_mut().filter_map(|f| f.past.as_mut()) {
        past.count = past.count.max(1);
    }
    Some(p)
}

/// Why `journalctl` gave nothing: no session before this one, or the log could not be read.
fn trouble(range: Range, stderr: &[u8]) -> String {
    let none = range == Range::PreviousBoot && String::from_utf8_lossy(stderr).to_lowercase().contains("boot");
    if none { "There is no earlier session in the log.".into() } else { "The log could not be read just now.".into() }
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
/// included) and walks toward older ones, so callers drop the first row; the last hour and today then need their start
/// watched by the caller, because `journalctl` takes a time or a place to start from, not both.
pub fn journal_argv(range: Range, min: MinLevel, source: Option<&str>, search: Option<&str>, limit: usize, before_cursor: Option<&str>) -> Vec<String> {
    let mut a: Vec<String> = vec!["journalctl".into()];
    let push = |a: &mut Vec<String>, items: &[&str]| a.extend(items.iter().map(|s| s.to_string()));
    match range {
        Range::ThisBoot => push(&mut a, &["-b", "0"]),
        Range::PreviousBoot => push(&mut a, &["-b", "-1"]),
        Range::LastHour | Range::Today if before_cursor.is_some() => {}
        Range::LastHour => push(&mut a, &["--since", "-1h"]),
        Range::Today => push(&mut a, &["--since", "today"]),
    }
    match min {
        MinLevel::Errors => push(&mut a, &["-p", "3"]),
        MinLevel::Warnings => push(&mut a, &["-p", "4"]),
        MinLevel::Everything => {}
    }
    if let Some(src) = source.filter(|s| !s.is_empty() && !s.starts_with('-')) {
        // Not `-k`, which leaves out what the kernel wrote before the last restart.
        if src == "kernel" {
            a.push("_TRANSPORT=kernel".into());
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
    /// False when the crashes could not be listed: an empty list then says nothing.
    pub crashes_known: bool,
    pub failed: Vec<FailedUnit>,
    /// The scopes ("system", "user") whose services could not be asked.
    pub failed_unread: Vec<&'static str>,
    /// An earlier session had more failures and crashes than were read: the oldest are not in the two lists.
    pub past_cut: bool,
    pub groups: Vec<Group>,
    /// Different messages left out because the owner chose to ignore them.
    pub ignored: usize,
    pub truncated: bool,
    /// When truncated: everything from this time on was looked at.
    pub since_us: Option<i64>,
    pub left_out: Option<LeftOut>,
    pub readable: bool,
    pub note: Option<String>,
}

pub(crate) fn is_permission_problem(stderr: &[u8]) -> bool {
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
        // Told by that session's own log, not by the clock (`past_session`).
        Range::PreviousBoot => false,
    }
}

/// Everything "What went wrong" shows. `boot_s` is when this boot started.
pub fn summary(runner: &dyn Runner, range: Range, ignored: &[String], now_s: i64, boot_s: i64) -> Summary {
    summary_at(runner, range, ignored, now_s, boot_s, local_midnight_s(now_s))
}

/// `summary` with local midnight given (so it can be tested in any time zone).
pub fn summary_at(runner: &dyn Runner, range: Range, ignored: &[String], now_s: i64, boot_s: i64, midnight_s: i64) -> Summary {
    let mut s = Summary { crashes: Vec::new(), crashes_known: true, failed: Vec::new(), failed_unread: Vec::new(), past_cut: false, groups: Vec::new(), ignored: 0, truncated: false, since_us: None, left_out: None, readable: true, note: None };
    if range == Range::PreviousBoot {
        // SAFETY: `getuid` only returns a number.
        match past_session(runner, unsafe { libc::getuid() }, PAST_LIMIT) {
            Some(p) => (s.crashes, s.failed, s.past_cut) = (p.crashes, p.failed, p.cut),
            None => (s.crashes_known, s.failed_unread) = (false, vec!["system", "user"]),
        }
    } else {
        let listed = crate::crashes::list_crashes_checked(runner);
        s.crashes_known = listed.is_some();
        s.crashes = listed.unwrap_or_default().into_iter().filter(|c| crash_in_range(c, range, now_s, boot_s, midnight_s)).collect();
        for scope in ["system", "user"] {
            match failed_scope(runner, scope) {
                Some(rows) => s.failed.extend(rows),
                None => s.failed_unread.push(scope),
            }
        }
    }
    s.crashes.sort_by_key(|c| std::cmp::Reverse(c.time_s));
    let argv = journal_argv(range, MinLevel::Errors, None, None, SUMMARY_LIMIT, None);
    match read_lines(runner, &argv, range, PAGE_READ_LIMIT, CHECK_MAX_OUTPUT) {
        Ok(read) => {
            s.since_us = read.since_us;
            s.truncated = read.cut;
            s.left_out = read.left_out();
            s.groups = group_normed(&read.entries, &read.norms, ignored);
            for g in &mut s.groups {
                if let Some(m) = read.more.get(&g.key) {
                    g.count += m.times_us.len() as u64;
                    g.priority = g.priority.min(m.priority);
                    g.first_us = m.times_us.iter().copied().fold(g.first_us, i64::min);
                }
            }
            if !ignored.is_empty() {
                s.ignored = group_normed(&read.entries, &read.norms, &[]).len() - s.groups.len();
            }
        }
        Err(NoRead::Permission) => s.readable = false,
        Err(NoRead::Failed(stderr)) => s.note = Some(trouble(range, &stderr)),
        Err(NoRead::NotRun) => s.note = Some("The log could not be read just now.".into()),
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
    /// Why there are no lines, when that is not simply "nothing matches".
    pub note: Option<String>,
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
    let (out, cut) = read_journal(runner, &argv, PAGE_READ_LIMIT, CHECK_MAX_OUTPUT).map_err(|e| format!("Could not read the log: {e}"))?;
    if is_permission_problem(&out.stderr) {
        return Ok(Raw { entries: Vec::new(), next_cursor: None, readable: false, note: None });
    }
    if out.status != 0 && !cut {
        // A search without a match ends like this too, without a word.
        let note = (!out.stderr.trim_ascii().is_empty()).then(|| trouble(range, &out.stderr));
        return Ok(Raw { entries: Vec::new(), next_cursor: None, readable: true, note });
    }
    let mut entries = parse_journal(&out.stdout, MAX_MESSAGE);
    if before_cursor.is_some() && !entries.is_empty() {
        entries.remove(0);
        if let Some(start) = period_start_us(range) {
            entries.truncate(entries.iter().position(|e| e.time_us < start).unwrap_or(entries.len()));
        }
    }
    let more = entries.len() > PAGE;
    entries.truncate(PAGE);
    let next_cursor = more.then(|| entries.last().map(|e| e.cursor.clone())).flatten();
    Ok(Raw { entries, next_cursor, readable: true, note: None })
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
    let read = |argv: &[String]| -> Result<Vec<LogEntry>, String> {
        read_journal(runner, argv, PAGE_READ_LIMIT, CHECK_MAX_OUTPUT).map(|(o, _)| parse_journal(&o.stdout, MAX_MESSAGE)).map_err(|e| format!("Could not read the log: {e}"))
    };
    let mut before = read(&b)?;
    let mut after = read(&a)?;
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
        // A service by its own name: the pattern makes `backup@1` and `backup@2` one message.
        assert_eq!(v("backup@1.service: Failed with result 'exit-code'.").as_deref(), Some("backup@1.service"));
        assert_eq!(v("dev-sda1.swap: Failed with result 'timeout'.").as_deref(), Some("dev-sda1.swap"));
        assert_eq!(v("Failed to start Example job 2.").as_deref(), Some("Example job 2"));
        assert_eq!(v("example: Failed with nothing"), None);
        assert_eq!(v("checking the md5sum of example.bin"), None);
        assert_eq!(v("Failed to apply scheduling attributes to thread 4242: Operation not permitted"), None);
    }

    #[test]
    fn a_checksum_line_names_its_file_and_a_group_keeps_every_name() {
        let line = |root: u64, inode: u64, path: &str| format!("BTRFS warning (device dm-0): scrub: checksum error at logical 123456 on dev /dev/mapper/example-root, physical 654321 root {root} inode {inode} offset 0 length 4096 links 1 (path: {path})");
        let f = named_file(&line(256, 42, "home/maren/notes (old).txt")).unwrap();
        assert_eq!((f.device.as_str(), f.root, f.inode, f.path.as_str()), ("dm-0", 256, 42, "home/maren/notes (old).txt"));
        // The wording of other kernels, and a device with its state behind it.
        let f = named_file("BTRFS warning (device sda2 state C): checksum error at logical 1 mirror 1 root 5 inode 7 offset 0 length 4096 links 1 (path: a.bin)").unwrap();
        assert_eq!((f.device.as_str(), f.root, f.inode, f.path.as_str()), ("sda2", 5, 7, "a.bin"));
        assert_eq!(named_file("BTRFS warning (device sda2): csum failed root 5 ino 7 off 0 csum 0x1 expected csum 0x2 mirror 1"), None);
        // Names that differ only in their numbers share one group; more of them are kept than there are samples.
        let e: Vec<LogEntry> = (0..9).map(|i| entry("kernel", &line(256, 100 + i, &format!("photos/IMG_{i:04}.jpg")), i as i64)).collect();
        let (g, _) = group_detail(&e, &[]);
        assert_eq!((g.len(), g[0].samples.len(), g[0].files.len()), (1, 3, 9));
        // The same line again adds nothing, and only the kernel is believed.
        let twice = [e[0].clone(), LogEntry { time_us: 99, ..e[0].clone() }, LogEntry { source: "example-app".into(), ..e[1].clone() }];
        let (g, _) = group_detail(&twice, &[]);
        assert_eq!(g.iter().map(|g| g.files.len()).sum::<usize>(), 1);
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

    /// One journal line as `journalctl -o json` writes it.
    fn json(cursor: &str, t: i64, source: &str, msg: &str) -> String {
        let by = if source == "kernel" { "kernel" } else { "journal" };
        format!("{}\n", serde_json::json!({"__CURSOR": cursor, "__REALTIME_TIMESTAMP": t.to_string(), "PRIORITY": "4", "SYSLOG_IDENTIFIER": source, "_TRANSPORT": by, "MESSAGE": msg}))
    }

    fn blocked(i: usize) -> String {
        let proto = if i.is_multiple_of(3) { "UDP" } else { "TCP" };
        json(&format!("f{i}"), 1_000_000 - i as i64, "kernel", &format!("[UFW BLOCK] IN=eth0 OUT= MAC=00:11:22:33:44:55 SRC=192.0.2.{} DST=192.0.2.1 LEN=40 TTL=50 PROTO={proto} SPT={i} DPT=443", i % 250))
    }

    #[test]
    fn a_busy_firewall_neither_uses_up_the_limit_nor_vanishes() {
        // The newest 5,000 lines are all the firewall's; what else happened is older.
        let first: String = (0..5000).map(blocked).collect();
        let second: String = (4999..5100).map(blocked).collect::<String>() + &json("x1", 500, "example-sync", "the copy failed");
        let r = FakeRunner::new().reply(&["journalctl"], 0, first.as_bytes(), b"").reply(&["journalctl", "--cursor", "f4999"], 0, second.as_bytes(), b"");
        let c = check_read(&r, Range::ThisBoot, &[]);
        assert!(!c.capped && c.since_us.is_none(), "everything was looked at");
        assert_eq!(c.lines, 5101, "the row the second read starts at is counted once");
        assert!(c.groups.iter().any(|g| g.source == "example-sync" && g.count == 1));
        let fw: Vec<&GroupDetail> = c.groups.iter().filter(|g| g.source == "kernel").collect();
        assert_eq!(fw.iter().map(|g| g.count).sum::<u64>(), 5100, "every block is counted");
        assert_eq!(fw.iter().map(|g| g.times_us.len()).sum::<usize>(), 5100);
        for g in &fw {
            assert!(g.times_us.windows(2).all(|w| w[0] <= w[1]));
            assert_eq!((g.first_us, g.last_us), (g.times_us[0], *g.times_us.last().unwrap()));
        }
        // The keys are what they always were: an ignored one stays ignored, however often it came.
        let keys: Vec<String> = fw.iter().map(|g| g.key.clone()).collect();
        let c = check_read(&r, Range::ThisBoot, &keys);
        assert_eq!((c.groups.len(), c.ignored_groups), (1, keys.len()));
        // The same for the page's own list, whatever program is the noisy one.
        let noisy = |i: usize| json(&format!("n{i}"), 1_000_000 - i as i64, "example-app", &format!("could not read item {i}"));
        let (a, b) = ((0..5000).map(noisy).collect::<String>(), (4999..7000).map(noisy).collect::<String>() + &json("x1", 500, "example-sync", "the copy failed"));
        let r = FakeRunner::new().reply(&["journalctl"], 0, a.as_bytes(), b"").reply(&["journalctl", "--cursor", "n4999"], 0, b.as_bytes(), b"");
        let sm = summary(&r, Range::ThisBoot, &[], 0, 0);
        assert!(!sm.truncated && sm.since_us.is_none());
        assert_eq!(sm.groups.iter().map(|g| (g.source.as_str(), g.count, g.first_us)).collect::<Vec<_>>(), vec![("example-app", 7000, 1_000_000 - 6999), ("example-sync", 1, 500)]);
        assert_eq!(summary(&r, Range::ThisBoot, &[sm.groups[0].key.clone()], 0, 0).ignored, 1);
    }

    #[test]
    fn a_read_that_stops_early_says_from_when_on_it_looked() {
        // A second read that fails leaves what the first one gave, and says how far back that goes.
        let first: String = (0..5000).map(blocked).collect();
        let r = FakeRunner::new().reply(&["journalctl"], 0, first.as_bytes(), b"").reply(&["journalctl", "--cursor"], 1, b"", b"boom");
        let c = check_read(&r, Range::ThisBoot, &[]);
        assert_eq!((c.lines, c.capped, c.since_us, c.note), (5000, true, Some(1_000_000 - 4999), None));
    }

    /// A made-up journal that answers as the real program does (`the_real_journalctl_takes_every_query` compares them).
    #[derive(Default)]
    struct Journal {
        /// Oldest first: time, boot (0 or -1), priority, program (`kernel` writes as the kernel), message.
        lines: Vec<(i64, i64, u8, &'static str, String)>,
        calls: std::sync::Mutex<Vec<Vec<String>>>,
        /// Built without PCRE2: `--grep` is refused.
        no_patterns: bool,
    }

    impl Journal {
        fn of(mut lines: Vec<(i64, i64, u8, &'static str, String)>) -> Journal {
            lines.sort_by_key(|l| l.0);
            Journal { lines, ..Default::default() }
        }
        fn asked(&self) -> Vec<Vec<String>> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl Runner for Journal {
        fn run(&self, argv: &[String]) -> std::io::Result<crate::runner::Output> {
            self.calls.lock().unwrap().push(argv.to_vec());
            let done = |status, stdout: String, stderr: &str| Ok(crate::runner::Output { status, stdout: stdout.into_bytes(), stderr: stderr.as_bytes().to_vec() });
            if argv[0] != "journalctl" {
                return done(0, "[]".into(), "");
            }
            if crate::runner::journalctl_refuses(argv) {
                return done(1, String::new(), "Please specify only one of --since=, --cursor=, --cursor-file=, and --after-cursor=.");
            }
            if self.no_patterns && argv.iter().any(|a| a == "--grep") {
                return done(1, String::new(), "Compiled without pattern matching support");
            }
            let now = crate::now_s();
            let mut no_packets = false;
            let (mut since, mut from, mut boot, mut worst, mut n, mut tag, mut fields) = (i64::MIN, self.lines.len(), None, 7u8, usize::MAX, None, Vec::new());
            let mut words = argv[1..].iter().map(String::as_str);
            while let Some(w) = words.next() {
                match w {
                    "--since" => since = 1_000_000 * if words.next() == Some("today") { local_midnight_s(now) } else { now - 3600 },
                    "--cursor" => from = words.next().unwrap()[1..].parse::<usize>().unwrap() + 1,
                    "-b" => boot = Some(words.next().unwrap().parse::<i64>().unwrap()),
                    "-p" => worst = words.next().unwrap().parse().unwrap(),
                    "-n" => n = words.next().unwrap().parse().unwrap(),
                    "-t" => tag = words.next(),
                    "--grep" => {
                        assert_eq!(words.next(), Some("^(?!.* OUT=)"), "the one pattern known here");
                        no_packets = true;
                    }
                    "-o" => assert_eq!(words.next(), Some("json")),
                    "-r" | "--no-pager" => {}
                    w if w.starts_with("--output-fields=") => {}
                    w => fields.push(w.split_once('=').unwrap_or_else(|| panic!("{w}: not known here"))),
                }
            }
            let fits = |(_, b, p, source, m): &(i64, i64, u8, &'static str, String)| {
                !(no_packets && m.contains(" OUT=")) && boot.is_none_or(|x| x == *b) && *p <= worst && tag.is_none_or(|t| t == *source) && fields.iter().all(|(k, v)| if *k == "PRIORITY" { *v == p.to_string() } else { *k == "_TRANSPORT" && *v == "kernel" && *source == "kernel" })
            };
            let rows = self.lines[..from].iter().enumerate().rev().take_while(|(_, l)| l.0 >= since).filter(|(_, l)| fits(l)).take(n);
            done(0, rows.map(|(i, (t, _, p, source, m))| {
                let by = if *source == "kernel" { "kernel" } else { "journal" };
                format!("{}\n", serde_json::json!({"__CURSOR": format!("i{i}"), "__REALTIME_TIMESTAMP": t.to_string(), "PRIORITY": p.to_string(), "SYSLOG_IDENTIFIER": source, "_TRANSPORT": by, "MESSAGE": m}))
            }).collect(), "")
        }
        fn stream(&self, _: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
            unreachable!()
        }
    }

    const BROKEN: &str = "BTRFS critical (device dm-0): corrupt leaf: root=5 block=1 slot=1, bad key order";

    /// A word of its own for each number: letters only, so that it stays in the pattern.
    fn word(i: usize) -> String {
        (0..5).map(|n| (b'g' + (i / 11usize.pow(n) % 11) as u8) as char).collect()
    }

    /// `n` lines of one program from `at` on, a microsecond apart.
    fn flood(at: i64, n: usize, p: u8, source: &'static str, text: impl Fn(usize) -> String) -> Vec<(i64, i64, u8, &'static str, String)> {
        (0..n).map(|i| (at + i as i64, 0, p, source, text(i))).collect()
    }

    fn block(i: usize) -> String {
        format!("[UFW BLOCK] IN=eth0 OUT= MAC=00:11:22:33:44:55 SRC=192.0.2.{} DST=192.0.2.1 LEN=40 TTL=50 PROTO=TCP SPT={i} DPT=443", i % 250)
    }

    #[test]
    fn today_and_the_last_hour_are_read_to_their_start_behind_a_busy_firewall() {
        let (now, midnight) = (crate::now_s() * 1_000_000, local_midnight_s(crate::now_s()) * 1_000_000);
        // (the period, its start, where the firewall's 6,000 lines begin)
        for (range, start, busy) in [(Range::Today, midnight, midnight + 100), (Range::LastHour, now - 3_600_000_000, now - 1_000_000_000)] {
            let mut lines = flood(busy, 6000, 4, "kernel", block);
            // A little inside the period: the hour's own start moves while the test runs.
            lines.push((start + if range == Range::Today { 1 } else { 60_000_000 }, 0, 2, "kernel", BROKEN.into()));
            lines.push((start - 60_000_000, -1, 2, "kernel", "BTRFS critical (device dm-9): from before".into()));
            let j = Journal::of(lines);
            let c = check_read(&j, range, &[]);
            assert_eq!((c.lines, c.capped, c.since_us), (6001, false, None), "{range:?}");
            assert!(c.groups.iter().any(|g| g.samples == [BROKEN]), "{range:?}: the older, serious line is there");
            assert!(!c.groups.iter().any(|g| g.norm.contains("from before")), "{range:?}: nothing from before the period");
            // "What went wrong" reads the errors in the same way.
            let mut lines = flood(busy, 6000, 3, "example-app", |i| format!("could not read item {i}"));
            lines.push((start + if range == Range::Today { 1 } else { 60_000_000 }, 0, 2, "kernel", BROKEN.into()));
            lines.push((start - 60_000_000, -1, 2, "kernel", "from before".into()));
            let s = summary(&Journal::of(lines), range, &[], crate::now_s(), 0);
            assert!(!s.truncated && s.note.is_none());
            assert_eq!(s.groups.iter().map(|g| (g.source.as_str(), g.count)).collect::<Vec<_>>(), [("example-app", 6000), ("kernel", 1)], "{range:?}");
        }
    }

    #[test]
    fn a_kernel_warning_behind_a_cut_read_is_found_also_where_journalctl_knows_no_patterns() {
        const DAMAGED: &str = "BTRFS warning (device dm-9): csum failed root 5 ino 257 off 0 csum 0x1 expected csum 0x2 mirror 1";
        let now = crate::now_s() * 1_000_000;
        // Without patterns the last look brings the firewall's lines as well, so only so many of them can be passed.
        for (no_patterns, packets) in [(false, 12_000), (true, 7_000)] {
            let mut lines = flood(now - 1_000_000_000, packets, 4, "kernel", block);
            lines.push((now - 2_000_000_000, 0, 4, "kernel", DAMAGED.into()));
            let j = Journal { no_patterns, ..Journal::of(lines) };
            let Ok(r) = read_lines_for(&j, &check_argv(Range::ThisBoot), None, std::time::Duration::from_secs(5), 64 << 20, std::time::Duration::ZERO) else { panic!("not read") };
            assert!(r.cut && r.entries.iter().any(|e| e.message == DAMAGED), "no patterns: {no_patterns}");
        }
    }

    #[test]
    fn every_page_of_the_plain_log_of_today_can_be_read() {
        let midnight = local_midnight_s(crate::now_s()) * 1_000_000;
        let mut lines = flood(midnight, 250, 3, "example-app", |i| format!("line {i}"));
        lines.push((midnight - 1, -1, 3, "example-app", "yesterday".into()));
        let j = Journal::of(lines);
        let page = |from: Option<&str>| raw(&j, Range::Today, MinLevel::Errors, None, None, from).unwrap();
        let a = page(None);
        assert_eq!(a.entries.len(), PAGE);
        let b = page(a.next_cursor.as_deref());
        assert_eq!(b.note, None);
        assert_eq!((b.entries.len(), b.next_cursor.clone()), (50, None), "yesterday's line is not on the page and makes no further one");
        assert_eq!(b.entries.last().unwrap().message, "line 0");
        // The kernel's lines of today are those of every start-up today, not only of this one (`-k` means this one).
        let j = Journal::of(vec![(midnight + 5, 0, 3, "kernel", "now".into()), (midnight + 1, -1, 3, "kernel", "before the restart".into()), (midnight + 3, 0, 3, "example-app", "not the kernel".into())]);
        let k = raw(&j, Range::Today, MinLevel::Errors, Some("kernel"), None, None).unwrap();
        assert_eq!(k.entries.iter().map(|e| e.message.as_str()).collect::<Vec<_>>(), ["now", "before the restart"]);
    }

    #[test]
    fn a_program_with_a_new_text_in_every_line_hides_nothing_older() {
        for (p, flooder) in [(4, "example-app"), (3, "example-app"), (4, "kernel")] {
            let mut lines = flood(1_000_000, 6000, p, flooder, |i| format!("step {} failed", word(i)));
            lines.push((10, 0, 2, "kernel", BROKEN.into()));
            lines.push((11, 0, 3, "example-sync", "the copy failed".into()));
            lines.push((12, 0, 4, "kernel", "usb 1-2: device not responding".into()));
            // The flooding program's own error is not one of its thousands of warnings.
            lines.push((13, 0, p - 1, flooder, "the database is damaged".into()));
            let c = check_read(&Journal::of(lines), Range::ThisBoot, &[]);
            let has = |text: &str| c.groups.iter().any(|g| g.samples.iter().any(|s| s.contains(text)));
            assert!(has("corrupt leaf") && has("the copy failed"), "{flooder} {p}");
            // A warning of the kernel can only be left out by thousands of its own.
            assert!(has("not responding") || flooder == "kernel", "{flooder} {p}");
            assert!(has("database is damaged") || p == 3, "{flooder} {p}");
            // What is not listed is told, and the numbers add up.
            let left = c.left_out.clone().unwrap();
            assert_eq!((left.program.as_str(), left.programs), (flooder, 1));
            assert_eq!(c.groups.iter().map(|g| g.count).sum::<u64>() + left.lines, 6004);
            assert_eq!((c.lines, c.capped), (6004, false));
        }
        // Twelve such programs at once: the same, and the list stays short enough to show.
        const TWELVE: [&str; 12] = ["a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8", "a9", "a10", "a11", "a12"];
        let mut lines: Vec<_> = TWELVE.iter().enumerate().flat_map(|(n, s)| flood(1_000_000 * (n as i64 + 1), 1000, 4, s, |i| format!("step {} failed", word(i)))).collect();
        lines.push((11, 0, 3, "example-sync", "the copy failed".into()));
        let c = check_read(&Journal::of(lines), Range::ThisBoot, &[]);
        assert!(c.groups.iter().any(|g| g.source == "example-sync"));
        assert!(c.groups.len() <= SUMMARY_LIMIT + 1);
        assert_eq!(c.left_out.map(|l| (l.programs, l.lines)), Some((12, 12 * 1000 - 5000)));
    }

    #[test]
    fn a_message_the_check_knows_is_never_left_out_for_unknown_ones() {
        for p in [3, 4] {
            let mut lines = flood(1_000_000, 700, p, "systemd", |i| format!("{}.example: an odd remark", word(i)));
            lines.push((10, 0, p, "systemd", "nftables.service: Failed with result 'exit-code'.".into()));
            lines.push((11, 0, p, "systemd", "Failed to mount /home.".into()));
            lines.push((12, 0, p, "systemd", "one more odd remark".into()));
            let c = check_read(&Journal::of(lines), Range::ThisBoot, &[]);
            let has = |text: &str| c.groups.iter().any(|g| g.samples.iter().any(|s| s.contains(text)));
            assert!(has("nftables.service") && has("Failed to mount /home"), "{p}");
            assert!(!has("one more odd"), "{p}");
            assert_eq!(c.left_out.map(|l| l.lines), Some(201), "{p}: only unknown ones are left out");
        }
    }

    #[test]
    fn where_a_read_has_to_stop_the_serious_lines_before_that_are_still_looked_at() {
        // Every read stops after its first part here, as after two seconds.
        let mut lines = flood(1_000_000, 6000, 4, "example-app", |i| format!("could not read item {i}"));
        lines.push((10, 0, 2, "kernel", BROKEN.into()));
        lines.push((11, 0, 3, "example-sync", "the copy failed".into()));
        lines.push((12, 0, 4, "kernel", "usb 1-2: device not responding".into()));
        lines.push((13, 0, 4, "example-sync", "a remark".into()));
        lines.push((14, -1, 0, "kernel", "from the session before".into()));
        let j = Journal::of(lines);
        let r = read_lines_for(&j, &check_argv(Range::ThisBoot), None, CHECK_READ_LIMIT, CHECK_MAX_OUTPUT, std::time::Duration::ZERO).ok().unwrap();
        assert!(r.cut, "the two-second stop is told like every other limit");
        assert_eq!(r.since_us, Some(1_000_000 + 1000), "it looked at everything from here on");
        let older: Vec<&str> = r.entries.iter().filter(|e| e.time_us < 1_000_000).map(|e| e.message.as_str()).collect();
        assert_eq!(older, ["usb 1-2: device not responding", "the copy failed", BROKEN]);
        assert!(r.entries.windows(2).all(|w| w[0].time_us >= w[1].time_us), "newest first, as the folding needs it");
        assert_eq!(r.entries.len(), r.norms.len());
        assert_eq!(j.asked().len(), 3);
        // Behind the place where it stopped, the firewall goes on for longer than one query gives.
        let lines = flood(1_000_000, 12_000, 4, "kernel", block).into_iter().chain([(10, 0, 4, "kernel", "BTRFS warning (device dm-0): csum failed root 256 ino 42 off 0 csum 0x1 expected csum 0x2 mirror 1".to_string())]).collect();
        let r = read_lines_for(&Journal::of(lines), &check_argv(Range::ThisBoot), None, CHECK_READ_LIMIT, CHECK_MAX_OUTPUT, std::time::Duration::ZERO).ok().unwrap();
        assert!(r.cut && r.entries.iter().any(|e| e.message.contains("csum failed")));
        // The same within a period: nothing from before it.
        let j = Journal::of(flood(1_000_000, 6000, 4, "example-app", |i| format!("could not read item {i}")).into_iter().chain([(10, 0, 2, "kernel", BROKEN.to_string())]).collect());
        let r = read_lines_for(&j, &check_argv(Range::ThisBoot), Some(500), CHECK_READ_LIMIT, CHECK_MAX_OUTPUT, std::time::Duration::ZERO).ok().unwrap();
        assert!(r.cut && r.entries.iter().all(|e| e.time_us >= 500));
    }

    #[test]
    fn a_kernel_report_that_comes_very_often_keeps_its_first_lines() {
        // 700 times the same warning, each with another caller below it.
        let lines: Vec<_> = (0..700).flat_map(|i| {
            let at = 1_000_000 + 10_000_000 * i as i64;
            [(at, 0, 4, "kernel", "WARNING: CPU: 1 PID: 2 at drivers/example/example.c:12 example_wait+0x1/0x2 [example]".to_string()), (at + 1, 0, 4, "kernel", format!("{}_call+0x1/0x2", word(i)))]
        }).collect();
        let c = check_read_tagged(&Journal::of(lines), Range::ThisBoot, &[], &crate::diagnose::fold::tags);
        assert!(c.groups.iter().all(|g| g.part_of != Some(crate::diagnose::fold::PIECES)), "no line without the one that starts its report");
        assert_eq!(c.groups.iter().filter(|g| g.part_of.is_none()).map(|g| g.count).collect::<Vec<_>>(), [700]);
    }

    #[test]
    fn only_the_kernel_itself_writes_as_the_kernel() {
        let line = |fields: serde_json::Value| {
            let mut d = serde_json::json!({"__CURSOR": "a", "__REALTIME_TIMESTAMP": "5", "PRIORITY": "4", "MESSAGE": "one"});
            d.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
            parse_journal(d.to_string().as_bytes(), MAX_MESSAGE)[0].source.clone()
        };
        assert_eq!(line(serde_json::json!({"_TRANSPORT": "kernel", "SYSLOG_IDENTIFIER": "kernel"})), "kernel");
        assert_eq!(line(serde_json::json!({"_TRANSPORT": "kernel"})), "kernel");
        // `logger -t kernel "…"`, or a program that calls itself that: anybody may write such a line.
        assert_eq!(line(serde_json::json!({"_TRANSPORT": "syslog", "SYSLOG_IDENTIFIER": "kernel", "_COMM": "logger"})), "logger");
        assert_eq!(line(serde_json::json!({"_TRANSPORT": "journal", "SYSLOG_IDENTIFIER": "kernel", "_COMM": "kernel"})), "unknown");
        assert_eq!(line(serde_json::json!({"SYSLOG_IDENTIFIER": "kernel"})), "unknown");
        assert_eq!(line(serde_json::json!({"_TRANSPORT": "stdout", "_COMM": "kernel"})), "unknown");
        // What the service manager writes at the very start comes in the same way and keeps its name.
        assert_eq!(line(serde_json::json!({"_TRANSPORT": "kernel", "SYSLOG_IDENTIFIER": "systemd"})), "systemd");
    }

    /// Answers every query with the next 5,000 lines of a firewall that never stops.
    struct Endless(std::sync::atomic::AtomicUsize);
    impl Runner for Endless {
        fn run(&self, _: &[String]) -> std::io::Result<crate::runner::Output> {
            let page = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(crate::runner::Output { status: 0, stdout: (page * 5000..(page + 1) * 5000).map(blocked).collect::<String>().into_bytes(), stderr: Vec::new() })
        }
        fn stream(&self, _: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
            unreachable!()
        }
    }

    #[test]
    fn a_read_has_an_end_however_long_the_log_is() {
        let r = Endless(Default::default());
        let c = check_read(&r, Range::ThisBoot, &[]);
        assert!(c.capped && c.since_us.is_some());
        assert!((5000..=READ_LIMIT).contains(&c.lines), "{}", c.lines);
        assert!(r.0.load(std::sync::atomic::Ordering::SeqCst) <= READ_LIMIT / SUMMARY_LIMIT);
    }

    #[test]
    fn the_damaged_files_are_all_named_however_often_the_line_came() {
        // 600 lines about one file, then 20 about others: the others are older and must still be named.
        let line = |i: usize, inode: usize| json(&format!("b{i}"), 10_000 - i as i64, "kernel", &format!("BTRFS warning (device dm-0): checksum error at logical 1 on dev /dev/mapper/example, physical 2 root 256 inode {inode} offset 0 length 4096 links 1 (path: file{inode}.bin)"));
        let all: String = (0..600).map(|i| line(i, 1)).chain((600..620).map(|i| line(i, i))).collect();
        let c = check_read(&FakeRunner::new().reply(&["journalctl"], 0, all.as_bytes(), b""), Range::ThisBoot, &[]);
        assert_eq!(c.groups.iter().map(|g| (g.count, g.files.len())).collect::<Vec<_>>(), vec![(620, 21)]);
    }

    #[test]
    fn only_the_kernels_own_packet_lines_are_the_firewalls() {
        for m in ["[UFW BLOCK] IN=eth0 OUT= MAC= SRC=192.0.2.7 DST=192.0.2.1", "filter_IN_public_REJECT: IN=wlan0 OUT= MAC=", "IN= OUT=eth0 SRC=192.0.2.1 DST=192.0.2.7", "my own words IN=br0 OUT=eth0 PHYSIN=x SRC="] {
            assert!(packet_line("kernel", m), "{m}");
            assert!(!packet_line("example-app", m), "{m}");
        }
        for m in ["usb 1-2: IN=1", "BTRFS error (device dm-0): IN=x", "example: OUT= IN=", "example:BEGIN=eth0 OUT="] {
            assert!(!packet_line("kernel", m), "{m}");
        }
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
        // Error 28 is a full drive, and "phys_seg 0" a request without data: not the same message as any other number.
        assert_eq!(k("BTRFS error (device dm-0): Transaction 7 aborted (error -28)"), "BTRFS error (device dm-<n>): Transaction <n> aborted (-ENOSPC)");
        assert_eq!(k("BTRFS error (device dm-0): Transaction 28 aborted (error -5)"), "BTRFS error (device dm-<n>): Transaction <n> aborted (error -<n>)");
        assert_eq!(k("critical target error, dev sdb, sector 0 op 0x1:(WRITE) flags 0x800 phys_seg 0 prio class 0"), "critical target error, dev sdb, sector <n> op <hex>:(WRITE) flags <hex> phys_seg 0 prio class <n>");
        // Only the kernel's: no other program's key changes.
        let line = "WARNING: config.c:123 at load+0x1/0x2";
        assert_eq!(normalize_for("example-app", line), "WARNING: config.c:<n> at load+<hex>/<hex>");
        assert_eq!(normalize_for("example-app", line), normalize(line));
        assert_eq!(group(&[entry("example-app", line, 1)], &[])[0].key, format!("example-app\u{1f}{}", normalize(line)));
    }

    #[test]
    fn an_error_the_processor_could_not_repair_is_a_message_of_its_own() {
        let norm = |status: &str| normalize_for("kernel", &format!("mce: [Hardware Error]: CPU 3: Machine Check: 0 Bank 5: {status}"));
        assert_eq!(norm("bea0000000000108"), "mce: [Hardware Error]: CPU <n>: Machine Check: <n> Bank <n>: <uncorrected>");
        // Repaired errors, and any other line, keep the key they always had.
        for quiet in ["9c2040000000011b", "8000000000000000", "no status"] {
            assert_eq!(norm(quiet), normalize(&format!("mce: [Hardware Error]: CPU 3: Machine Check: 0 Bank 5: {quiet}")), "{quiet}");
        }
        assert_eq!(normalize_for("example-app", "mce: [Hardware Error]: CPU 3: Machine Check: 0 Bank 5: bea0000000000108"), "mce: [Hardware Error]: CPU <n>: Machine Check: <n> Bank <n>: <hex>");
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
        assert_eq!(d, s(&["journalctl", "-b", "-1", "-p", "3", "_TRANSPORT=kernel", "--cursor", "s=abc;i=1", "-o", "json", "--no-pager", "-n", "202", "-r"]));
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

    fn event(us: i64, id: &str, fields: &[(&str, &str)]) -> String {
        let mut o = serde_json::Map::new();
        for (k, v) in [("__REALTIME_TIMESTAMP", us.to_string().as_str()), ("MESSAGE_ID", id)].iter().chain(fields) {
            o.insert(k.to_string(), serde_json::Value::String(v.to_string()));
        }
        format!("{}\n", serde_json::Value::Object(o))
    }

    /// An earlier session as its log has it (newest first, like `-r`), for the account with number 1234.
    fn past_events() -> String {
        [
            event(9_000_000, FAILED_RESULT, &[("UNIT", "user@1234.service"), ("_PID", "1"), ("UNIT_RESULT", "timeout"), ("MESSAGE", "user@1234.service: Failed with result 'timeout'.")]),
            event(8_000_000, START_JOB_ENDED, &[("UNIT", "example-sync.service"), ("_PID", "1"), ("JOB_TYPE", "start"), ("JOB_RESULT", "failed"), ("MESSAGE", "Failed to start example-sync.service - Example sync job.")]),
            event(7_999_000, FAILED_RESULT, &[("UNIT", "example-sync.service"), ("_PID", "1"), ("UNIT_RESULT", "exit-code"), ("MESSAGE", "example-sync.service: Failed with result 'exit-code'.")]),
            event(7_000_000, FAILED_RESULT, &[("USER_UNIT", "example-portal.service"), ("_PID", "900"), ("_UID", "1234"), ("UNIT_RESULT", "signal"), ("MESSAGE", "example-portal.service: Failed with result 'signal'.")]),
            // Somebody else's, a job that was only tidied away, one that waited for another, and a device: not services that failed here.
            event(6_000_000, FAILED_RESULT, &[("USER_UNIT", "example-greeter.service"), ("_PID", "800"), ("_UID", "960"), ("UNIT_RESULT", "exit-code"), ("MESSAGE", "x")]),
            event(5_000_000, START_JOB_ENDED, &[("UNIT", "dev-sda1.device"), ("_PID", "1"), ("JOB_TYPE", "start"), ("JOB_RESULT", "collected"), ("MESSAGE", "Unnecessary job was removed for /dev/sda1.")]),
            event(4_000_000, START_JOB_ENDED, &[("UNIT", "games.mount"), ("_PID", "1"), ("JOB_TYPE", "start"), ("JOB_RESULT", "dependency"), ("MESSAGE", "Dependency failed for /games.")]),
            event(3_500_000, START_JOB_ENDED, &[("UNIT", "dev-sdb1.device"), ("_PID", "1"), ("JOB_TYPE", "start"), ("JOB_RESULT", "timeout"), ("MESSAGE", "Timed out waiting for device /dev/sdb1.")]),
            // Not written by the service manager.
            event(3_000_000, FAILED_RESULT, &[("UNIT", "made-up.service"), ("_PID", "4242"), ("UNIT_RESULT", "exit-code"), ("MESSAGE", "x")]),
            event(2_000_000, FAILED_RESULT, &[("USER_UNIT", "example-portal.service"), ("_PID", "900"), ("_UID", "1234"), ("UNIT_RESULT", "signal"), ("MESSAGE", "x")]),
            event(1_000_000, COREDUMP, &[("COREDUMP_EXE", "/usr/bin/example-app"), ("COREDUMP_PID", "77"), ("COREDUMP_SIGNAL", "11"), ("MESSAGE", "Process 77 (example-app) dumped core.")]),
        ]
        .concat()
    }

    fn started() -> String {
        [
            event(7_500_000, UNIT_STARTED, &[("USER_UNIT", "example-portal.service"), ("_UID", "1234"), ("_PID", "900"), ("MESSAGE", "Started example-portal.service - Example portal.")]),
            event(500_000, UNIT_STARTED, &[("UNIT", "user@1234.service"), ("_PID", "1"), ("MESSAGE", "Started User Manager for UID 1234.")]),
        ]
        .concat()
    }

    fn past_runner(events: &str) -> FakeRunner {
        let events = events.to_string();
        let started = started();
        FakeRunner::new()
            .reply(&["journalctl", "-b", "-1", "-o"], 0, events.as_bytes(), b"")
            .reply(&["journalctl", "-b", "-1", "-o", "json", "--no-pager", "-r", "-n", "50000", PAST_FIELDS, "MESSAGE_ID=39f53479d3a045ac8e11786248231fbf"], 0, started.as_bytes(), b"")
            .reply(&["journalctl", "-b", "-1", "-p"], 0, b"", b"")
    }

    #[test]
    fn an_earlier_session_names_what_failed_and_crashed_in_it_from_its_own_log() {
        let r = past_runner(&past_events());
        let p = past_session(&r, 1234, PAST_LIMIT).unwrap();
        let rows: Vec<(&str, &str, &str, PastFail)> = p.failed.iter().map(|f| (f.name.as_str(), f.scope.as_str(), f.description.as_str(), f.past.unwrap())).collect();
        assert_eq!(
            rows,
            [
                ("user@1234.service", "system", "User Manager for UID 1234", PastFail { how: "slow", last_us: 9_000_000, count: 1, again: false }),
                ("example-sync.service", "system", "Example sync job", PastFail { how: "start", last_us: 8_000_000, count: 1, again: false }),
                ("example-portal.service", "user", "Example portal", PastFail { how: "error", last_us: 7_000_000, count: 2, again: true }),
            ]
        );
        assert_eq!(p.crashes, [Crash { id: "1000000-77".into(), time_s: 1, exe: "/usr/bin/example-app".into(), signal: "SIGSEGV".into() }]);
        // Everything is asked of that session only.
        assert!(r.calls().iter().all(|c| c[..3] == ["journalctl", "-b", "-1"]), "{:?}", r.calls());
        assert!(r.calls()[1].contains(&"UNIT=example-sync.service".to_string()) && r.calls()[1].contains(&"USER_UNIT=example-portal.service".to_string()));
    }

    #[test]
    fn a_service_that_hit_a_limit_did_not_stop_with_an_error() {
        for (result, how) in [("start-limit-hit", "limit"), ("unit-start-limit-hit", "limit"), ("trigger-limit-hit", "limit"), ("oom-kill", "memory"), ("watchdog", "hung"), ("resources", "resources"), ("timeout", "slow"), ("exit-code", "error"), ("signal", "error"), ("core-dump", "error"), ("a new word", "error")] {
            let r = past_runner(&event(1_000_000, FAILED_RESULT, &[("UNIT", "example-sync.service"), ("_PID", "1"), ("UNIT_RESULT", result), ("MESSAGE", "x")]));
            assert_eq!(past_session(&r, 1234, PAST_LIMIT).unwrap().failed[0].past.unwrap().how, how, "{result}");
        }
    }

    #[test]
    fn a_session_without_failures_is_known_to_have_none_and_an_unread_one_is_not_known() {
        let r = past_runner("");
        let sm = summary(&r, Range::PreviousBoot, &[], 1_800_000_000, 1_700_000_000);
        assert!(sm.failed.is_empty() && sm.crashes.is_empty() && sm.failed_unread.is_empty() && sm.crashes_known && sm.note.is_none());
        assert_eq!(r.calls().len(), 2, "nothing to look up when nothing failed");
        assert!(!r.calls().iter().any(|c| c[0] != "journalctl"), "what fails now says nothing about then");
        // Its errors can be read, the rest cannot.
        let r = FakeRunner::new().reply(&["journalctl", "-b", "-1", "-p"], 0, b"", b"");
        let sm = summary(&r, Range::PreviousBoot, &[], 1_800_000_000, 1_700_000_000);
        assert_eq!((sm.failed_unread, sm.crashes_known, sm.note), (vec!["system", "user"], false, None));
    }

    #[test]
    fn a_unit_that_fails_every_minute_does_not_push_another_out() {
        let fail = |at: i64, unit: &str| event(at, FAILED_RESULT, &[("UNIT", unit), ("_PID", "1"), ("UNIT_RESULT", "exit-code"), ("MESSAGE", "x")]);
        let mut events: Vec<String> = (1..=6000).rev().map(|i| fail(i * 60_000_000, "example-loop.service")).collect();
        events.push(fail(2_000_000, "example-sync.service"));
        events.push(event(1_000_000, COREDUMP, &[("COREDUMP_EXE", "/usr/bin/example-app"), ("COREDUMP_PID", "77"), ("COREDUMP_SIGNAL", "11"), ("MESSAGE", "x")]));
        let r = past_runner(&events.concat());
        let p = past_session(&r, 1234, PAST_LIMIT).unwrap();
        assert_eq!(p.failed.iter().map(|f| (f.name.as_str(), f.past.unwrap().count)).collect::<Vec<_>>(), [("example-loop.service", 6000), ("example-sync.service", 1)]);
        assert_eq!((p.crashes.len(), p.cut), (1, false));
        let asked: usize = r.calls()[0].iter().skip_while(|a| *a != "-n").nth(1).unwrap().parse().unwrap();
        assert!(asked >= 50_000, "{asked}");
        // More than that is not read, and it is known.
        assert!(past_session(&r, 1234, events.len()).unwrap().cut);
    }

    #[test]
    fn a_log_that_does_not_answer_in_time_is_not_known() {
        use crate::runner::Stuck;
        assert!(past_session(&Stuck, 1234, PAST_LIMIT).is_none());
        let sm = summary(&Stuck, Range::PreviousBoot, &[], 5, 0);
        assert_eq!((sm.failed_unread, sm.crashes_known, sm.note.as_deref()), (vec!["system", "user"], false, Some("The log could not be read just now.")));
        assert!(raw(&Stuck, Range::Today, MinLevel::Errors, None, None, None).is_err());
        assert!(context(&Stuck, "s=abc;i=1").is_err());
    }

    #[test]
    fn what_could_not_be_looked_at_is_told_apart_from_nothing() {
        let sys = ["systemctl", "--failed"];
        let r = FakeRunner::new().reply(&["journalctl"], 0, b"", b"").reply(&sys, 0, b"[]", b"").reply(&["coredumpctl"], 1, b"", b"No coredumps found.\n");
        let sm = summary(&r, Range::ThisBoot, &[], 5, 0);
        assert_eq!((sm.failed.len(), sm.failed_unread, sm.crashes_known), (0, vec!["user"], true));
        let r = FakeRunner::new().reply(&["journalctl"], 0, b"", b"");
        let sm = summary(&r, Range::ThisBoot, &[], 5, 0);
        assert_eq!((sm.failed_unread, sm.crashes_known), (vec!["system", "user"], false));
    }

    #[test]
    fn errors_that_are_all_ignored_are_counted_so_none_is_not_said_of_them() {
        let r = full_runner();
        let keys: Vec<String> = summary(&r, Range::ThisBoot, &[], 1_800_000_000, 0).groups.into_iter().map(|g| g.key).collect();
        let sm = summary(&r, Range::ThisBoot, &keys, 1_800_000_000, 0);
        assert_eq!((sm.groups.len(), sm.ignored), (0, keys.len()));
        assert_eq!(summary(&r, Range::ThisBoot, &[], 1_800_000_000, 0).ignored, 0);
    }

    #[test]
    fn a_log_page_that_could_not_be_read_says_so_and_a_search_without_a_match_does_not() {
        let page = |status, err: &[u8], range, search| raw(&FakeRunner::new().reply(&["journalctl"], status, b"", err), range, MinLevel::Errors, None, search, None).unwrap().note;
        assert_eq!(page(1, b"", Range::Today, Some("zzz")), None);
        assert_eq!(page(1, b"Failed to open files: Input/output error", Range::Today, None).as_deref(), Some("The log could not be read just now."));
        assert_eq!(page(1, b"No journal boot entry found for the specified boot (-1).", Range::PreviousBoot, None).as_deref(), Some("There is no earlier session in the log."));
        assert_eq!(page(1, b"Failed to open files: Input/output error", Range::PreviousBoot, None).as_deref(), Some("The log could not be read just now."));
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

    /// Asks the real program with every kind of query there is, for three lines each: it refuses none, and it does refuse
    /// what the made-up ones in these tests refuse. Run with `cargo test -- --ignored real_journal`.
    #[test]
    #[ignore]
    fn the_real_journalctl_takes_every_query_real_journal() {
        let ask = |argv: &[String]| {
            let few: Vec<String> = argv.iter().enumerate().map(|(i, a)| if i > 0 && argv[i - 1] == "-n" { "3".into() } else { a.clone() }).collect();
            let o = crate::runner::RealRunner.run_c_locale(&few).unwrap();
            (o.status, parse_journal(&o.stdout, MAX_MESSAGE), String::from_utf8_lossy(&o.stderr).into_owned())
        };
        let newest = ask(&journal_argv(Range::ThisBoot, MinLevel::Everything, None, None, 3, None)).1.remove(0).cursor;
        let mut all = vec![context_argv(&newest).0, context_argv(&newest).1];
        for range in [Range::ThisBoot, Range::LastHour, Range::Today, Range::PreviousBoot] {
            all.push(check_argv(range));
            all.push(from_cursor(&check_argv(range), &newest));
            all.extend(serious_argvs(&check_argv(range), &newest));
            for min in [MinLevel::Errors, MinLevel::Warnings, MinLevel::Everything] {
                all.extend(serious_argvs(&journal_argv(range, min, None, None, SUMMARY_LIMIT, None), &newest));
                for source in [None, Some("kernel"), Some("systemd")] {
                    for search in [None, Some("a")] {
                        all.extend([None, Some(newest.as_str())].map(|from| journal_argv(range, min, source, search, PAGE, from)));
                    }
                }
            }
        }
        for argv in &all {
            let (status, _, said) = ask(argv);
            // Without a match it can end with 1, but then it has nothing to say.
            assert!(!crate::runner::journalctl_refuses(argv) && (status == 0 || said.trim().is_empty()), "{argv:?}: {said}");
        }
        for place in ["--cursor", "--after-cursor"] {
            let both = s(&["journalctl", "--since", "today", place, &newest, "-n", "3"]);
            assert!(crate::runner::journalctl_refuses(&both) && ask(&both).0 == 1);
        }
        // `-k` alone means this start-up; the match does not.
        assert!(all.iter().all(|a| !a.contains(&"-k".to_string())));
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
