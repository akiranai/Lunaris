//! Is this error a problem? (version 7). The built-in catalogue of log-message families (`catalogue`), the verdict
//! words and the read-only facts a family's plain steps are built from. Nothing here runs anything.

pub mod card;
pub mod catalogue;
pub mod facts;
pub mod fold;
pub mod timing;

#[cfg(test)]
mod check_tests;
#[cfg(test)]
mod facts_tests;

use crate::health::DriveHealth;
use crate::logs::{self, GroupDetail, Range};
use crate::runner::Runner;
use card::{build_card, settle, CardView};
use catalogue::{family_of, Family};
use facts::{FactSources, Wants};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use timing::{timing, timing_line};

/// How much a message matters. Declared from least to most so the order is the severity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Harmless,
    Look,
    Attention,
}

/// The four piles the window sorts findings into.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Pile {
    Attention,
    Look,
    Harmless,
    Unsure,
}

impl From<Verdict> for Pile {
    fn from(v: Verdict) -> Pile {
        match v {
            Verdict::Attention => Pile::Attention,
            Verdict::Look => Pile::Look,
            Verdict::Harmless => Pile::Harmless,
        }
    }
}

/// What a family needs read about the system before its steps can be built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    Usb,
    Drive,
    Program,
    Service,
}

#[derive(Clone, Debug, Default)]
pub struct FindingFacts {
    pub usb: Option<UsbFacts>,
    pub drives: Vec<DriveFacts>,
    pub programs: Vec<String>,
    pub crashed: Vec<String>,
    /// Service names with whether each is the owner's own (user) service.
    pub units: Vec<(String, bool)>,
    /// How often the service that failed most often failed; `None` when no line tells.
    pub failures: Option<u64>,
    /// The system stopped starting a service because it was started too often.
    pub held_back: bool,
    /// Which graphics driver the line named (`amdgpu`, `i915`, `nouveau`, `nvidia`), when it could be told.
    pub gpu_driver: Option<String>,
    /// For a kernel report: the driver and the function its first line (or its `RIP:` line) names.
    pub kernel_origin: Vec<KernelOrigin>,
    /// The damaged files the lines name, each once.
    pub damaged: Vec<DamagedFile>,
    /// Facts that could not be read, in plain words.
    pub missing: Vec<String>,
}

/// A file the kernel called damaged, by the best of its names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DamagedFile {
    pub name: String,
    /// How many other names the same file has on the drive.
    pub other_names: usize,
    /// Whether a part of the drive that is mounted now holds it (a snapshot is not); `None` when that is not known.
    pub in_use: Option<bool>,
    /// Another file is now at each of its names in a mounted part of the drive.
    pub replaced: bool,
}

/// Where a kernel report says it happened: a driver (module) name and a function name, each a plain word.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KernelOrigin {
    pub driver: Option<String>,
    pub function: Option<String>,
    /// File-system, block-layer, storage-driver or page-cache code: next to data loss, never settled harmless.
    pub storage: bool,
}

#[derive(Clone, Debug, Default)]
pub struct UsbPort {
    pub name: String,
    pub logged: u64,
    pub over_current_count: Option<u64>,
    /// Unknown (`None`), empty (`Some(None)`) or the name of what is plugged in.
    pub occupant: Option<Option<String>>,
}

#[derive(Clone, Debug, Default)]
pub struct UsbFacts {
    pub ports: Vec<UsbPort>,
    pub hub_name: Option<String>,
    pub neighbours: Vec<String>,
    pub one_hub_pairs: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct DriveFacts {
    pub device: String,
    pub mount: Option<String>,
    pub model: Option<String>,
    pub health_word: Option<String>,
    pub health_ok: Option<bool>,
}

// ---- Check everything ----

/// Where a check reads the machine from (all of it read-only), and what the Drives page already knows.
pub struct CheckEnv {
    /// `/sys/bus/usb/devices`.
    pub usb_root: PathBuf,
    /// `/proc/self/mountinfo`.
    pub mountinfo: PathBuf,
    /// `/sys/block`: where a device-mapper volume is named.
    pub block_root: PathBuf,
    pub drives: Vec<DriveHealth>,
    pub home: PathBuf,
    /// When this boot started, in seconds since 1970: the same base as the journal's times. 0 when unknown.
    pub boot_s: i64,
}

/// One thing the check found: a whole family (all its groups) or one group the catalogue does not know.
#[derive(Clone)]
pub struct Finding {
    pub id: String,
    pub family: Option<&'static Family>,
    pub groups: Vec<GroupDetail>,
    pub verdict: Option<Verdict>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub attention: usize,
    pub look: usize,
    pub harmless: usize,
    pub unsure: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct FindingView {
    /// The family id, or `u<n>` for the n-th group of this check that no family knows.
    pub id: String,
    pub pile: Pile,
    /// Who judged it: `lunaris`, `none`, or `claude` (a message no family knows, placed by a remembered answer).
    pub by: &'static str,
    pub title: String,
    /// The title is a cleaned, clipped excerpt of the message itself (a message no family knows), not Lunaris's words.
    pub title_is_line: bool,
    /// Harmless only: why it is harmless, in plain words.
    pub reason: Option<String>,
    pub count: u64,
    pub first_us: i64,
    pub last_us: i64,
    pub source: String,
    /// The gravest of its lines, as the journal counts (0 to 7, 0 the worst).
    pub priority: u8,
    pub sample: String,
    pub last_cursor: String,
    /// Every group key of this finding (for the ignore list).
    pub keys: Vec<String>,
    pub card: CardView,
    /// Claude's remembered answers about this finding's messages (empty unless the owner asked). Beside the verdict, never instead of it.
    pub opinions: Vec<crate::ask::run::Opinion>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CheckView {
    pub check_id: u64,
    pub counts: Counts,
    pub ignored: usize,
    pub capped: bool,
    /// When capped: everything from this time on was looked at, and from before it at most the newest serious lines.
    pub since_us: Option<i64>,
    pub left_out: Option<logs::LeftOut>,
    pub lines: usize,
    pub readable: bool,
    pub note: Option<String>,
    pub findings: Vec<FindingView>,
}

pub(crate) fn pile_rank(p: Pile) -> u8 {
    match p {
        Pile::Attention => 0,
        Pile::Look => 1,
        Pile::Harmless => 2,
        Pile::Unsure => 3,
    }
}

fn plain(s: &str, n: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(n).collect()
}

/// The title of a message no family knows: an excerpt of its newest line, numbers kept.
fn unknown_title(groups: &[GroupDetail]) -> String {
    let newest = groups.iter().max_by_key(|g| g.last_us);
    fold::excerpt(newest.and_then(|g| g.samples.first()).map_or("", String::as_str))
}

/// "The firewall blocked 4,262 connection attempts": the number is what this message has to say.
fn firewall_title(n: u64) -> String {
    let digits = n.to_string();
    let spaced: String = digits.char_indices().flat_map(|(i, c)| (i > 0 && (digits.len() - i).is_multiple_of(3)).then_some(',').into_iter().chain([c])).collect();
    format!("The firewall blocked {spaced} connection attempt{}", if n == 1 { "" } else { "s" })
}

/// Warnings and worse of `range`, sorted into piles: one finding per family (all its groups), one per group no
/// family knows; facts are read only for what the found families need, and only once. Sorted by pile, then newest
/// last seen first. Runs commands only through `runner` (give it a time limit) and holds no lock. Time: the first part
/// of the log gets the runner's own limit, further parts 2 s and one last of 5 s, the serious lines before a stop two of
/// 5 s, and each fact command (crash list, failed system and user services) at most `FACT_LIMIT`, so with a 20 s runner
/// the worst case is 20 + 7 + 10 + 3 * 5 = 52 s, and one more for a look at where damaged files were.
pub fn check(runner: &dyn Runner, env: &CheckEnv, range: Range, ignored: &[String], now_s: i64, off: &dyn Fn(i64) -> i64) -> (CheckView, Vec<Finding>) {
    let read = logs::check_read_tagged(runner, range, ignored, &fold::tags);
    let mut view = CheckView { check_id: 0, counts: Counts::default(), ignored: read.ignored_groups, capped: read.capped, since_us: read.since_us, left_out: read.left_out.clone(), lines: read.lines, readable: read.readable, note: read.note.clone(), findings: Vec::new() };
    if !read.readable {
        return (view, Vec::new());
    }
    // Sort the groups into findings. `check_read` hands them newest first.
    let mut findings: Vec<Finding> = Vec::new();
    let mut at: HashMap<&'static str, usize> = HashMap::new();
    let mut parts: Vec<GroupDetail> = Vec::new();
    for (n, g) in read.groups.into_iter().enumerate() {
        if g.part_of.is_some() {
            parts.push(g);
            continue;
        }
        match family_of(&g.source, &g.norm) {
            Some(f) => match at.get(f.id) {
                Some(&i) => findings[i].groups.push(g),
                None => {
                    at.insert(f.id, findings.len());
                    findings.push(Finding { id: f.id.to_string(), family: Some(f), groups: vec![g], verdict: None });
                }
            },
            None => findings.push(Finding { id: format!("u{n}"), family: None, groups: vec![g], verdict: None }),
        }
    }
    // The body lines of a kernel report go with the finding its first line made, in the order they were written; body
    // lines whose first line is not here go together into one entry.
    parts.sort_by(|a, b| a.first_us.cmp(&b.first_us).then_with(|| a.key.cmp(&b.key)));
    for g in parts {
        let i = match g.part_of.and_then(|id| at.get(id).copied()) {
            Some(i) => i,
            None => *at.entry(fold::PIECES).or_insert_with(|| {
                findings.push(Finding { id: fold::PIECES.to_string(), family: None, groups: Vec::new(), verdict: None });
                findings.len() - 1
            }),
        };
        findings[i].groups.push(g);
    }
    // Unknown messages that would read the same (same title, same source) show once, their counts summed.
    let mut same: HashMap<(String, String), usize> = HashMap::new();
    let mut merged: Vec<Finding> = Vec::with_capacity(findings.len());
    for f in findings {
        if f.family.is_none() && f.id != fold::PIECES {
            let key = (unknown_title(&f.groups), f.groups.first().map_or(String::new(), |g| g.source.clone()));
            if let Some(&i) = same.get(&key) {
                let into: &mut Finding = &mut merged[i];
                into.groups.extend(f.groups);
                continue;
            }
            same.insert(key, merged.len());
        }
        merged.push(f);
    }
    let mut findings = merged;
    // Facts: read once, only what the found families ask for.
    let wants = Wants::of(findings.iter().filter_map(|f| f.family));
    let sources = FactSources::read(runner, &env.usb_root, &env.mountinfo, &env.block_root, &env.home, env.drives.clone(), wants);
    let startup_end_us = env.boot_s.saturating_add(300).saturating_mul(1_000_000);
    let mut views: Vec<FindingView> = Vec::new();
    for f in &mut findings {
        // What counts: a family's own lines (a report's body is part of it, not more of it); every line of the rest.
        let counted: Vec<&GroupDetail> = f.groups.iter().filter(|g| f.family.is_none() || g.part_of.is_none()).collect();
        let folded: u64 = f.groups.iter().filter(|g| f.family.is_some() && g.part_of.is_some()).map(|g| g.count).sum();
        let mut times: Vec<i64> = counted.iter().flat_map(|g| g.times_us.iter().copied()).collect();
        times.sort_unstable();
        let mut t = timing(&times, now_s, env.boot_s);
        if f.family.is_some_and(|fam| fam.startup_only) {
            // A start-up message counts as "after start-up" only by this boot's own lines. An earlier boot's lines say
            // nothing about this boot, and an unknown boot time never lowers anything. "Previous session" has no
            // known start time for that session (`boot_s` is this boot's), so it is kept as "after start-up": the
            // conservative choice, which can only show a start-up message one step higher, never hide one.
            t.after_startup = env.boot_s <= 0 || range == Range::PreviousBoot || times.iter().any(|&x| x > startup_end_us);
        }
        let mut facts = f.family.map(|fam| sources.facts_for(fam, &f.groups)).unwrap_or_default();
        // A device name of an earlier start-up can have been another drive's.
        if range != Range::ThisBoot && (range == Range::PreviousBoot || env.boot_s <= 0 || f.groups.iter().any(|g| !g.files.is_empty() && g.first_us < env.boot_s.saturating_mul(1_000_000))) {
            facts.damaged.iter_mut().for_each(|d| d.replaced = false);
        }
        f.verdict = f.family.map(|fam| settle(fam, &t, &facts));
        let mut card = build_card(f.family, &f.groups, &facts, f.verdict, timing_line(&t, now_s, off));
        let count: u64 = counted.iter().map(|g| g.count).sum();
        // Their lines are addresses and nothing else: left out here.
        let firewall = f.id == "firewall_block" || f.id == "firewall_out";
        let (title, title_is_line) = match f.family {
            Some(_) if f.id == "firewall_block" => (firewall_title(count), false),
            Some(fam) => (fam.title.to_string(), false),
            None if f.id == fold::PIECES => (fold::PIECES_TITLE.to_string(), false),
            None => (unknown_title(&f.groups), true),
        };
        if f.family.is_none() || firewall {
            card.title = title.clone();
        }
        if firewall {
            card.samples.clear();
            card.facts.push("There may have been more: many firewalls write down only a few in a minute.".to_string());
            card.facts.push("The addresses in these lines are left out here. \"Show in the log\" opens the lines themselves.".to_string());
        }
        if f.id == fold::PIECES {
            card.what = fold::PIECES_WHAT.to_string();
            card.impact = fold::PIECES_IMPACT.to_string();
        }
        if folded > 0 {
            let lines = if folded == 1 { "line" } else { "lines" };
            let first = if fold::is_report(&f.id) { format!("The kernel's report around it ran to {folded} more {lines} (such as the list of programs and their memory, or the chain of function calls).") } else { format!("The log has {folded} more {lines} with details of it.") };
            card.facts.push(format!("{first} They are part of this finding, not separate messages; \"Show in the log\" opens them."));
        }
        let pile = f.verdict.map_or(Pile::Unsure, Pile::from);
        let newest = counted.iter().copied().max_by_key(|g| g.last_us);
        let mut sources_seen: Vec<&str> = counted.iter().map(|g| g.source.as_str()).collect();
        sources_seen.sort_unstable();
        sources_seen.dedup();
        let source = match sources_seen.as_slice() {
            [one] => plain(one, 80),
            _ => "several programs".to_string(),
        };
        let mut seen: HashSet<&str> = HashSet::new();
        let keys: Vec<String> = counted.iter().filter(|g| seen.insert(g.key.as_str())).map(|g| g.key.clone()).collect();
        views.push(FindingView {
            id: f.id.clone(),
            pile,
            by: if f.family.is_some() { "lunaris" } else { "none" },
            title,
            title_is_line,
            reason: if pile == Pile::Harmless { f.family.and_then(|fam| fam.harmless_reason).map(str::to_string) } else { None },
            count,
            first_us: counted.iter().map(|g| g.first_us).min().unwrap_or(0),
            last_us: counted.iter().map(|g| g.last_us).max().unwrap_or(0),
            source,
            priority: counted.iter().map(|g| g.priority).min().unwrap_or(7),
            sample: newest.filter(|_| !firewall).and_then(|g| g.samples.first()).map(|s| plain(s, 300)).unwrap_or_default(),
            last_cursor: newest.map(|g| g.last_cursor.clone()).unwrap_or_default(),
            keys,
            card,
            opinions: Vec::new(),
        });
    }
    let mut order: Vec<usize> = (0..views.len()).collect();
    order.sort_by_key(|&i| (pile_rank(views[i].pile), std::cmp::Reverse(views[i].last_us)));
    let mut counts = Counts::default();
    for v in &views {
        match v.pile {
            Pile::Attention => counts.attention += 1,
            Pile::Look => counts.look += 1,
            Pile::Harmless => counts.harmless += 1,
            Pile::Unsure => counts.unsure += 1,
        }
    }
    let (mut sorted_views, mut sorted_findings) = (Vec::new(), Vec::new());
    let mut views: Vec<Option<FindingView>> = views.into_iter().map(Some).collect();
    let mut findings: Vec<Option<Finding>> = findings.into_iter().map(Some).collect();
    for i in order {
        sorted_views.extend(views[i].take());
        sorted_findings.extend(findings[i].take());
    }
    view.counts = counts;
    view.findings = sorted_views;
    (view, sorted_findings)
}

/// The latest check's findings, kept so a later step can look one up by id. One check at a time; an older check's
/// ids stop working as soon as a newer one is kept.
#[derive(Default)]
pub struct CheckStore {
    slot: Mutex<Option<(u64, Vec<Finding>)>>,
    last: AtomicU64,
    busy: AtomicBool,
}

impl CheckStore {
    /// Starts a check: its number, or `None` while another is still running.
    pub fn begin(&self) -> Option<u64> {
        if self.busy.swap(true, Ordering::SeqCst) {
            return None;
        }
        Some(self.last.fetch_add(1, Ordering::SeqCst) + 1)
    }

    pub fn keep(&self, id: u64, f: Vec<Finding>) {
        *self.slot.lock().unwrap_or_else(|e| e.into_inner()) = Some((id, f));
    }

    pub fn end(&self) {
        self.busy.store(false, Ordering::SeqCst);
    }

    /// The findings of check `id` named in `ids` (in the order asked; unknown ids skipped), or `None` unless `id` is
    /// the latest kept check.
    pub fn findings(&self, id: u64, ids: &[String]) -> Option<Vec<Finding>> {
        let slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        let (kept, all) = slot.as_ref()?;
        if *kept != id {
            return None;
        }
        Some(ids.iter().filter_map(|i| all.iter().find(|f| f.id == *i).cloned()).collect())
    }
}
