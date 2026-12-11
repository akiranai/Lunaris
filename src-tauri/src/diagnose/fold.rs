//! Kernel reports fold into one finding each (version 7). When the kernel runs out of memory or hits a warning or a
//! fault it writes a report of dozens of lines (a memory table, a list of programs, a chain of function calls). Only
//! the report's first line says what happened; the rest is its body. `tags` walks the entries once, in time order,
//! and marks each body line as part of the report its first line started, so the body never becomes rows of its own.
//! Body lines seen without their first line fold into one "pieces of a kernel report" entry.
//!
//! A line that matches a family of its own always keeps it: folding only ever takes lines no family knows (and the
//! repeat lines of the same out-of-memory report). A report lasts while its lines keep coming within `BURST_US` of
//! each other, and at most `MAX_REPORT_LINES` lines.

use super::catalogue::family_of;
use super::KernelOrigin;
use crate::logs::{LogEntry, Tag};
use regex::{Regex, RegexSet};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// The id of the entry that holds body lines whose report start is not in the log read.
pub const PIECES: &str = "kernel_pieces";
pub const PIECES_TITLE: &str = "Pieces of a kernel report";
pub const PIECES_WHAT: &str = "These lines are parts of a longer report the kernel (the core of the system) writes when something goes wrong, such as the chain of function calls that led there or a table of memory use. The line that starts the report is not among the warnings of this time, so Lunaris cannot say what the report was about.";
pub const PIECES_IMPACT: &str = "On their own these lines do not say whether it matters. \"Show in the log\" opens them with the lines around them, where the start of the report may be.";
/// A report's lines come within this of each other (the kernel writes a report in one go).
pub const BURST_US: i64 = 2_000_000;
/// The most lines one report takes (an out-of-memory report lists every program, so it can be long).
pub const MAX_REPORT_LINES: usize = 1000;
/// The longest excerpt of a message shown as a title, in characters (an ellipsis follows when cut).
pub const EXCERPT_CHARS: usize = 90;

/// Body shapes, on the normalised message: lines of a warning or fault trace and of an out-of-memory report.
const PIECE_PATTERNS: &[&str] = &[
    r"^Call Trace:$",
    r"^</?(?:TASK|IRQ|NMI|SOFTIRQ)>$",
    r"^(?:\? )?[\w.<>]+\+<hex>/<hex>(?: \[[\w<>-]+\])?$",
    r"^(?:RAX|RBX|RCX|RDX|RSI|RDI|RBP|RSP|RIP|R<n>|FS|GS|CS|DS|ES|CR<n>|DR<n>|ORIG_RAX|EFLAGS): ",
    r"^Hardware name: ",
    r"^Tainted: ",
    r"^Not tainted ",
    r"^CPU: <n> (?:UID: <n> )?PID: <n> Comm: ",
    r"^Modules linked in:",
    r"^-+\[ (?:cut here|end trace)",
    r"^Workqueue: ",
    r"^Code: ",
    r"^(?:hardirqs|softirqs) last (?:en|dis)abled at ",
    r"^irq event stamp: ",
    r"^Mem-Info:$",
    r"^active_anon:<n> ",
    r"^(?:unevictable|slab_reclaimable|sec_pagetables|mapped|free|kernel_stack|shmem|pagetables):<n>",
    r"^Node <n> (?:\S+ free:|\S+: <n>\*|hugepages_total=|active_anon:)",
    r"^lowmem_reserve\[\]:",
    r"^<n> total pagecache pages$",
    r"^<n> pages (?:RAM|reserved|cma reserved|hwpoisoned|in swap cache|HighMem/MovableOnly)$",
    r"^(?:Total|Free) swap = ",
    r"^Swap cache stats: ",
    r"^Tasks state \(memory values in pages\):$",
    r"^\[ pid \] uid tgid ",
    r"^\[ ?<n>\](?: -?<n>){4,} \S+$",
    r"^Memory cgroup stats for ",
    r"^(?:memory|memory\+swap|kmem|swap): usage <n>kB",
    // Fault dumps (x86-64).
    r"^PKRU: ",
    r"^#PF: ",
    r"^PGD ",
    r"^note: \S+ exited with ",
    r"^Kernel Offset: ",
    // Hung-task reports.
    r#"^"echo <n> > /proc/sys/kernel/hung_task_timeout_secs" disables this message\.$"#,
    r"^task:\S+ state:",
];

struct Res {
    pieces: RegexSet,
    cut_here: Regex,
    end_trace: Regex,
    oom_start: Regex,
}

fn res() -> &'static Res {
    static R: OnceLock<Res> = OnceLock::new();
    R.get_or_init(|| Res {
        pieces: RegexSet::new(PIECE_PATTERNS).expect("fixed pattern"),
        cut_here: Regex::new(r"^-+\[ cut here \]-+$").expect("fixed pattern"),
        end_trace: Regex::new(r"^-+\[ end trace ").expect("fixed pattern"),
        oom_start: Regex::new(r"^\S+ invoked oom-killer: ").expect("fixed pattern"),
    })
}

/// Whether a normalised kernel line has the shape of a report's body.
pub fn is_piece(norm: &str) -> bool {
    res().pieces.is_match(norm)
}

/// The families whose first line starts a report with a trace.
const HEADERS: &[&str] = &["kernel_warning", "kernel_fault", "hung_task"];

/// After a fault's `BUG: …` (or `kernel BUG at …`) line the kernel writes its `Oops:` line: the same fault.
fn second_line_of_a_fault(first: &str, next: &str) -> bool {
    let bug = first.starts_with("BUG: ") || first.starts_with("watchdog: BUG: ") || first.starts_with("kernel BUG at ");
    bug && (next.starts_with("Oops: ") || next.starts_with("invalid opcode: ") || next.starts_with("general protection fault"))
}

struct Open<'a> {
    /// The finding the report belongs to; `None` after a "cut here" line until its first line comes.
    target: Option<&'static str>,
    /// Its first line is on the ignore list: its body is left out with it.
    skip: bool,
    last_us: i64,
    lines: usize,
    /// Body lines after "cut here" while the first line is still to come.
    pending: Vec<usize>,
    /// The line counted for this report: its first line, or the first out-of-memory line.
    counted: Option<&'a str>,
    /// A fault's second first-line shape already joined it.
    joined: bool,
}

fn close(open: &mut Option<Open>, out: &mut [Tag]) {
    if let Some(o) = open.take() {
        for p in o.pending {
            out[p] = Tag::PartOf(PIECES);
        }
    }
}

fn start<'a>(open: &mut Option<Open<'a>>, out: &mut [Tag], target: Option<&'static str>, skip: bool, t: i64) {
    close(open, out);
    *open = Some(Open { target, skip, last_us: t, lines: 0, pending: Vec::new(), counted: None, joined: false });
}

/// One tag per entry (same order as `entries`). `norms` are the entries' normalised messages; `ignored` the ignore
/// list (a report whose first line is ignored has its body skipped). Only body-shaped lines (`is_piece`) are ever
/// folded; any other line stays a message of its own, inside a report or not. One pass in time order; families are
/// looked up once per distinct message.
pub fn tags(entries: &[LogEntry], norms: &[String], ignored: &[String]) -> Vec<Tag> {
    let n = entries.len();
    let mut out = vec![Tag::Own; n];
    // journalctl -r hands them newest first: walk oldest first, keeping the journal's order for equal times.
    let newest_first = n > 1 && entries[0].time_us >= entries[n - 1].time_us;
    let mut order: Vec<usize> = if newest_first { (0..n).rev().collect() } else { (0..n).collect() };
    order.sort_by_key(|&i| entries[i].time_us);
    let r = res();
    let ignored_kernel: HashSet<&str> = ignored.iter().filter_map(|k| k.strip_prefix("kernel\u{1f}")).collect();
    let mut fams: HashMap<&str, Option<&'static str>> = HashMap::new();
    let mut open: Option<Open> = None;
    for i in order {
        let e = &entries[i];
        if e.source != "kernel" {
            continue;
        }
        let norm = norms[i].as_str();
        let t = e.time_us;
        if open.as_ref().is_some_and(|o| t.saturating_sub(o.last_us) > BURST_US || o.lines >= MAX_REPORT_LINES) {
            close(&mut open, &mut out);
        }
        if r.cut_here.is_match(norm) {
            start(&mut open, &mut out, None, false, t);
            if let Some(o) = open.as_mut() {
                o.pending.push(i);
                o.lines = 1;
            }
            continue;
        }
        let fam = *fams.entry(norm).or_insert_with(|| family_of("kernel", norm).map(|f| f.id));
        match fam {
            Some(id) if HEADERS.contains(&id) => {
                let skip = ignored_kernel.contains(norm);
                match open.as_mut() {
                    // "BUG: …" then "Oops: …": one fault, one count. Any other first line is a report of its own.
                    Some(o) if id == "kernel_fault" && o.target == Some(id) && !o.joined && o.counted.is_some_and(|first| second_line_of_a_fault(first, norm)) => {
                        o.last_us = t;
                        o.lines += 1;
                        o.joined = true;
                        out[i] = if o.skip { Tag::Skip } else { Tag::PartOf(id) };
                    }
                    Some(o) if o.target.is_none() => {
                        o.target = Some(id);
                        o.skip = skip;
                        o.last_us = t;
                        o.counted = Some(norm);
                        for p in std::mem::take(&mut o.pending) {
                            out[p] = if skip { Tag::Skip } else { Tag::PartOf(id) };
                        }
                    }
                    _ => {
                        start(&mut open, &mut out, Some(id), skip, t);
                        if let Some(o) = open.as_mut() {
                            o.counted = Some(norm);
                        }
                    }
                }
            }
            Some("oom") => {
                let same_report = open.as_ref().is_some_and(|o| o.target == Some("oom") && o.counted != Some(norm));
                if !same_report {
                    start(&mut open, &mut out, Some("oom"), false, t);
                }
                if let Some(o) = open.as_mut() {
                    o.last_us = t;
                    match o.counted {
                        None => o.counted = Some(norm),
                        Some(_) => out[i] = Tag::PartOf("oom"),
                    }
                }
            }
            // Another family's line keeps its family, whatever report is open.
            Some(_) => {}
            None if r.oom_start.is_match(norm) => {
                start(&mut open, &mut out, Some("oom"), false, t);
                out[i] = Tag::PartOf("oom");
            }
            // Only a body-shaped line is ever folded; anything else stays its own row.
            None if is_piece(norm) => match open.as_mut() {
                Some(o) => {
                    o.last_us = t;
                    o.lines += 1;
                    match o.target {
                        None => o.pending.push(i),
                        Some(_) if o.skip => out[i] = Tag::Skip,
                        Some(id) => out[i] = Tag::PartOf(id),
                    }
                    if r.end_trace.is_match(norm) {
                        close(&mut open, &mut out);
                    }
                }
                None => out[i] = Tag::PartOf(PIECES),
            },
            None => {}
        }
    }
    close(&mut open, &mut out);
    out
}

/// A message as a title: control and hidden characters removed, white space collapsed, cut to `EXCERPT_CHARS` with an
/// ellipsis.
pub fn excerpt(raw: &str) -> String {
    let visible: String = raw.chars().filter_map(|c| if matches!(c, '\t' | '\n' | '\r') { Some(' ') } else if c.is_control() { None } else { Some(c) }).collect();
    let (clean, _) = crate::report::scrub::strip_hidden(&visible);
    let words = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() {
        return "(an empty message)".to_string();
    }
    if words.chars().count() > EXCERPT_CHARS {
        words.chars().take(EXCERPT_CHARS).chain(std::iter::once('…')).collect()
    } else {
        words
    }
}

fn origin_res() -> &'static [Regex; 3] {
    static R: OnceLock<[Regex; 3]> = OnceLock::new();
    R.get_or_init(|| {
        [
            Regex::new(r"^WARNING: (?:CPU: \d+ PID: \d+ at )?(\S+?):\d+(?: at)? ([A-Za-z0-9_.]+)\+0x[0-9a-fA-F]+/0x[0-9a-fA-F]+(?: \[([A-Za-z0-9_-]+)\])?").expect("fixed pattern"),
            Regex::new(r"^RIP: [0-9a-fA-F]+:([A-Za-z0-9_.]+)\+0x[0-9a-fA-F]+/0x[0-9a-fA-F]+(?: \[([A-Za-z0-9_-]+)\])?").expect("fixed pattern"),
            Regex::new(r"^kernel BUG at (\S+?):\d+").expect("fixed pattern"),
        ]
    })
}

fn word(s: &str, max: usize, extra: &[char]) -> Option<String> {
    (!s.is_empty() && s.chars().count() <= max && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || extra.contains(&c))).then(|| s.to_string())
}

/// The driver a source path belongs to: the folder of a file under `drivers/` or `sound/`, the file system or network
/// part under `fs/` or `net/`, an out-of-tree module's own folder; `None` for the kernel's core folders.
fn driver_of_path(p: &str) -> Option<String> {
    let parts: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() < 2 {
        return None;
    }
    let pick = match parts[0] {
        "drivers" | "sound" => parts[parts.len() - 2],
        "fs" | "net" => parts[1],
        "kernel" | "mm" | "arch" | "block" | "lib" | "include" | "init" | "ipc" | "security" | "crypto" | "virt" | "io_uring" => return None,
        first => first,
    };
    word(pick, 40, &['-', '.'])
}

/// Whether a source path, module or function belongs to code that stores files (file systems, the block layer,
/// storage drivers, the page cache): a warning there sits next to data loss.
fn storage_code(path: Option<&str>, module: Option<&str>, function: Option<&str>) -> bool {
    const PATHS: &[&str] = &[
        "fs/", "block/", "drivers/nvme/", "drivers/ata/", "drivers/scsi/", "drivers/md/", "drivers/usb/storage/", "drivers/mmc/", "drivers/block/", "drivers/nvdimm/",
        "mm/filemap", "mm/page-writeback", "mm/readahead", "mm/truncate", "mm/swap", "mm/vmscan", "mm/shmem",
    ];
    const NAMES: &[&str] = &["btrfs", "ext4", "xfs", "f2fs", "nvme", "ahci", "libata", "scsi", "bcachefs", "zfs", "jbd2"];
    const PREFIXES: &[&str] = &["dm_", "dm-", "md_", "md-", "spl_", "spl-", "blk_", "bio_", "submit_bio", "usb_stor"];
    let in_path = path.is_some_and(|p| PATHS.iter().any(|x| p.starts_with(x)));
    let named = |w: &str| {
        let w = w.to_lowercase();
        // Whole name parts only: `nvme_core` is storage, `nvmem_read` is not.
        w.split(['_', '-', '.']).any(|part| NAMES.contains(&part)) || PREFIXES.iter().any(|x| w.starts_with(x)) || w == "spl" || w == "md"
    };
    in_path || module.is_some_and(named) || function.is_some_and(named)
}

/// Where a report line (its first line, a `RIP:` line or a `kernel BUG at` line, numbers kept) says it happened.
pub fn origin_of(raw: &str) -> Option<KernelOrigin> {
    let [warn, rip, bug] = origin_res();
    let module = |m: Option<regex::Match>| m.and_then(|m| word(&m.as_str().replace('_', "-"), 40, &['-']));
    if let Some(c) = warn.captures(raw) {
        let driver = module(c.get(3)).or_else(|| driver_of_path(&c[1]));
        let storage = storage_code(Some(&c[1]), c.get(3).map(|m| m.as_str()), Some(&c[2]));
        return Some(KernelOrigin { driver, function: word(&c[2], 80, &['.']), storage });
    }
    if let Some(c) = rip.captures(raw) {
        let storage = storage_code(None, c.get(2).map(|m| m.as_str()), Some(&c[1]));
        return Some(KernelOrigin { driver: module(c.get(2)), function: word(&c[1], 80, &['.']), storage });
    }
    bug.captures(raw).map(|c| KernelOrigin { driver: driver_of_path(&c[1]), function: None, storage: storage_code(Some(&c[1]), None, None) })
}

/// What kind of driver a name is, in plain words.
pub fn kind_of(driver: Option<&str>) -> &'static str {
    let Some(d) = driver.map(str::to_lowercase) else {
        return "a part of the kernel itself";
    };
    let has = |list: &[&str]| list.iter().any(|k| d.contains(k));
    let starts = |list: &[&str]| list.iter().any(|k| d.starts_with(k));
    if has(&["nvidia", "amdgpu", "radeon", "i915", "nouveau", "drm"]) || d == "xe" {
        "the graphics driver"
    } else if has(&["iwl", "ath", "rtw", "mt76", "rtl8", "r8169", "e1000", "igb", "igc", "cfg80211", "mac80211", "wireless", "bluetooth", "btusb", "wifi"]) || starts(&["net", "bt"]) {
        "a network or Bluetooth driver"
    } else if has(&["usb", "xhci", "ehci", "ohci", "thunderbolt"]) {
        "the USB driver"
    } else if has(&["snd", "sound", "hda"]) || starts(&["sof"]) {
        "the sound driver"
    } else if has(&["btrfs", "ext4", "xfs", "f2fs", "nfs", "fuse", "ntfs", "vfat"]) {
        "the file system code"
    } else if starts(&["nvme", "ata", "ahci", "scsi", "sd-mod", "mmc", "dm-", "md"]) {
        "a storage driver"
    } else {
        "a driver"
    }
}

#[cfg(test)]
#[path = "fold_tests.rs"]
mod tests;
