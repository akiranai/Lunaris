//! The Snapshots page: list the btrfs snapshots made by `snapper`, delete chosen
//! ones, take a new one. Every action asks for the password through the app's
//! one prompt gate; the list lives in memory only.

mod parse;
mod rules;
mod store;
#[cfg(test)]
mod tests;

pub use parse::{parse_list, parse_listing, Parsed, NOT_UNDERSTOOD};
pub use rules::{check_delete, description_ok, leaves_none};
pub use store::{Listing, SnapStore};

use crate::actionlog::{self, ActionEntry};
use crate::elevate::{self, Outcome};
use crate::hub::Shared;
use crate::paths::Paths;
use crate::runner::Runner;
use serde::Serialize;
use store::DeletePlan;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SnapKind {
    PreUpdate,
    PostUpdate,
    Hourly,
    Boot,
    Manual,
    /// With the tool's own label.
    Other(String),
}

impl SnapKind {
    /// A short stable id for the window's colours and filters.
    pub fn id(&self) -> &'static str {
        match self {
            SnapKind::PreUpdate => "pre",
            SnapKind::PostUpdate => "post",
            SnapKind::Hourly => "hourly",
            SnapKind::Boot => "boot",
            SnapKind::Manual => "manual",
            SnapKind::Other(_) => "other",
        }
    }

    /// In plain words.
    pub fn label(&self) -> String {
        match self {
            SnapKind::PreUpdate => "Before a system update".into(),
            SnapKind::PostUpdate => "After a system update".into(),
            SnapKind::Hourly => "Hourly".into(),
            SnapKind::Boot => "At start-up".into(),
            SnapKind::Manual => "Made by you".into(),
            SnapKind::Other(l) => format!("Other ({l})"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snap {
    pub number: u64,
    pub kind: SnapKind,
    /// Seconds since 1970; none when the tool printed no usable date.
    pub time_s: Option<i64>,
    pub description: String,
    /// The other half of a before/after pair, when it is in the list.
    pub pair: Option<u64>,
    /// Marked important or without automatic clean-up: the system never removes it by itself.
    pub kept: bool,
    /// The current system (0), the one in use, or the one the system starts from.
    pub locked: bool,
    pub used_bytes: Option<u64>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SnapView {
    pub number: u64,
    pub kind: &'static str,
    pub label: String,
    pub time_s: Option<i64>,
    pub description: String,
    pub pair: Option<u64>,
    pub kept: bool,
    pub locked: bool,
    pub used_bytes: Option<u64>,
}

impl From<&Snap> for SnapView {
    fn from(s: &Snap) -> SnapView {
        SnapView { number: s.number, kind: s.kind.id(), label: s.kind.label(), time_s: s.time_s, description: s.description.clone(), pair: s.pair, kept: s.kept, locked: s.locked, used_bytes: s.used_bytes }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct ListingView {
    pub config: String,
    pub configs: Vec<String>,
    pub loaded_at: i64,
    pub out_of_date: bool,
    /// Why deleting is switched off for this list, in plain words; none when it is on.
    pub delete_off: Option<String>,
    pub snaps: Vec<SnapView>,
}

impl From<&Listing> for ListingView {
    fn from(l: &Listing) -> ListingView {
        ListingView { config: l.config.clone(), configs: l.configs.clone(), loaded_at: l.loaded_at, out_of_date: l.out_of_date, delete_off: (!l.in_use_known && !l.snaps.is_empty()).then(|| NO_IN_USE.to_string()), snaps: l.snaps.iter().map(SnapView::from).collect() }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct DeleteRow {
    #[serde(flatten)]
    pub snap: SnapView,
    /// The partner that goes along, when this row was not ticked itself or has one.
    pub together_with: Option<u64>,
}

#[derive(Serialize, Clone, Debug)]
pub struct DeletePreview {
    pub token: String,
    pub config: String,
    pub rows: Vec<DeleteRow>,
    /// The exact command, as it will run.
    pub command: String,
    /// How many password prompts the whole action asks.
    pub prompts: u8,
    pub leaves_none: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct DeleteDone {
    pub deleted: Vec<u64>,
    pub listing: ListingView,
}

#[derive(Serialize, Clone, Debug)]
pub struct CreateDone {
    pub number: Option<u64>,
    /// None when no list was loaded yet.
    pub listing: Option<ListingView>,
    pub message: String,
}

pub const CLOSED: &str = "The password window was closed. Nothing was changed.";
pub const NO_PASSWORD: &str = "The password was not accepted, or no password window could be shown. Nothing was changed.";
pub const NO_IN_USE: &str = "Lunaris could not tell which snapshot is in use, so deleting is off.";
pub const STALE: &str = "The list is out of date. Press Refresh first.";
const EXPIRED: &str = "That request has expired. Press Delete selected again.";
const NO_LIST: &str = "Show the snapshots first.";

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").chars().take(200).collect()
}

/// The configuration names the tool itself lists; no password needed.
pub fn configs(runner: &dyn Runner) -> Result<Vec<String>, String> {
    let argv: Vec<String> = ["snapper", "--jsonout", "list-configs"].iter().map(|s| s.to_string()).collect();
    let o = runner.run_c_timeout(&argv, std::time::Duration::from_secs(10)).map_err(|e| {
        if e.kind() == std::io::ErrorKind::TimedOut { "The snapshot tool (snapper) did not answer in time." } else { "The snapshot tool (snapper) could not be started. Is it installed?" }.to_string()
    })?;
    let bad = || "The snapshot tool did not say which configurations exist.".to_string();
    if o.status != 0 {
        return Err(bad());
    }
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).map_err(|_| bad())?;
    let names: Vec<String> = v.get("configs").and_then(|c| c.as_array()).ok_or_else(bad)?.iter().filter_map(|c| c.get("config")?.as_str().map(String::from)).collect();
    if names.is_empty() {
        return Err("The snapshot tool has no configuration, so there are no snapshots to show.".into());
    }
    Ok(names)
}

fn log(p: &Paths, action: &str, target: String, ok: bool, message: String) {
    let _ = actionlog::append(p, &ActionEntry { time: crate::now_s(), action: action.into(), target, freed_bytes: 0, ok, message });
}

/// Writes a refused attempt to the action log and hands the message back.
fn refused(p: &Paths, action: &str, target: String, message: impl Into<String>) -> String {
    let m = message.into();
    log(p, action, target, false, format!("Refused. {m}"));
    m
}

/// How one elevated snapper command ended.
enum Ran {
    Done(crate::runner::Output),
    /// The password window was closed.
    Closed,
    /// pkexec said 127: password not accepted, or no window could be shown.
    NoPassword,
    /// The tool itself stopped with an error, or could not start.
    Failed(String),
}

impl Ran {
    /// The plain line for everything that is not `Done`.
    fn message(&self) -> String {
        match self {
            Ran::Done(_) => String::new(),
            Ran::Closed => CLOSED.into(),
            Ran::NoPassword => NO_PASSWORD.into(),
            Ran::Failed(m) => m.clone(),
        }
    }
}

/// Runs one elevated snapper command; its output goes to files, never to pipes.
fn run_elevated(runner: &dyn Runner, p: &Paths, argv: &[String]) -> Ran {
    run_elevated_keep(runner, p, argv, None)
}

/// How much of the list the app keeps: room for about 5000 snapshots.
pub const LIST_KEEP: u64 = 4 * 1024 * 1024;
pub const TOO_MANY: &str = "There are too many snapshots to show here.";

fn run_elevated_keep(runner: &dyn Runner, p: &Paths, argv: &[String], keep: Option<u64>) -> Ran {
    let dir = p.state_dir.join("run");
    let ran = match keep {
        Some(k) => runner.run_to_files_keep(argv, &dir, k),
        None => runner.run_to_files(argv, &dir),
    };
    let Ok(o) = ran else {
        return Ran::Failed("The snapshot tool could not be started.".into());
    };
    match elevate::outcome(&o) {
        Outcome::Done => Ran::Done(o),
        Outcome::Cancelled => Ran::Closed,
        Outcome::NoAgent => Ran::NoPassword,
        Outcome::Failed(code, err) => Ran::Failed(format!("The snapshot tool stopped with an error (code {code}). {}", first_line(&err)).trim().to_string()),
    }
}

/// One password prompt. A closed or refused prompt leaves what was shown as it was.
pub fn load(store: &SnapStore, p: &Paths, runner: &dyn Runner, config: Option<&str>) -> Result<ListingView, String> {
    let known = configs(runner)?;
    let config = config.map(String::from).unwrap_or_else(|| known[0].clone());
    let argv = elevate::snapper_list(&config, &known).map_err(|_| "That is not one of the snapshot configurations.".to_string())?;
    let _run = store.begin()?;
    let o = match run_elevated_keep(runner, p, &argv, Some(LIST_KEEP)) {
        Ran::Done(o) => o,
        other => return Err(other.message()),
    };
    // Output that fills the kept room was probably cut: a cut list must never be parsed.
    if o.stdout.len() as u64 >= LIST_KEEP {
        return Err(TOO_MANY.into());
    }
    let parsed = parse_listing(&String::from_utf8_lossy(&o.stdout))?;
    let l = Listing { config, configs: known, loaded_at: crate::now_s(), out_of_date: false, in_use_known: parsed.in_use_known, snaps: parsed.snaps };
    let view = ListingView::from(&l);
    store.set_cache(l);
    Ok(view)
}

pub fn cached(store: &SnapStore) -> Option<ListingView> {
    store.cached().as_ref().map(ListingView::from)
}

fn plan_rows(l: &Listing, numbers: &[u64]) -> Vec<DeleteRow> {
    numbers
        .iter()
        .filter_map(|n| l.snaps.iter().find(|s| s.number == *n))
        .map(|s| DeleteRow { snap: SnapView::from(s), together_with: s.pair.filter(|q| numbers.contains(q)) })
        .collect()
}

fn numbers_text(numbers: &[u64]) -> String {
    numbers.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(" ")
}

/// Checks the ticks against the loaded list, adds pair partners, stores the plan.
pub fn delete_preview(store: &SnapStore, shared: &Shared, wanted: &[u64]) -> Result<DeletePreview, String> {
    shared.removal_gate()?;
    let l = store.cached().ok_or(NO_LIST)?;
    if l.out_of_date {
        return Err(STALE.into());
    }
    if !l.in_use_known {
        return Err(NO_IN_USE.into());
    }
    let numbers = check_delete(&l.snaps, wanted)?;
    let argv = elevate::snapper_delete(&l.config, &l.configs, &numbers).map_err(|_| "That is not one of the snapshot configurations.".to_string())?;
    let none = leaves_none(&l.snaps, &numbers);
    let rows = plan_rows(&l, &numbers);
    let command = argv.join(" ");
    let plan = DeletePlan { config: l.config.clone(), numbers, argv };
    let token = store.put(plan).ok_or("Lunaris could not make a safe request code, so nothing was prepared.")?;
    Ok(DeletePreview { token, config: l.config, rows, command, prompts: 1, leaves_none: none })
}

/// Acts only on the stored plan. The gate is taken before the token is used up, and
/// whether the extra tick is needed is worked out again from the list as it is now.
pub fn delete_confirm(store: &SnapStore, shared: &Shared, runner: &dyn Runner, token: &str, accept_leaves_none: bool) -> Result<DeleteDone, String> {
    const ACT: &str = "snapshot-delete";
    let p = &shared.paths;
    let named = || store.peek(token).map_or_else(|| "(request not found)".to_string(), |pl| format!("{}: {}", pl.config, numbers_text(&pl.numbers)));
    shared.removal_gate().map_err(|e| refused(p, ACT, named(), e))?;
    let _run = store.begin().map_err(|e| refused(p, ACT, named(), e))?;
    let plan = store.peek(token).ok_or_else(|| refused(p, ACT, "(request not found)".into(), EXPIRED))?;
    let target = format!("{}: {}", plan.config, numbers_text(&plan.numbers));
    // The list may have been reloaded since the preview: it must still say the same.
    let current = store.cached().filter(|l| l.config == plan.config).ok_or_else(|| refused(p, ACT, target.clone(), "The list was reloaded since. Press Delete selected again."))?;
    if current.out_of_date {
        return Err(refused(p, ACT, target, STALE));
    }
    if !current.in_use_known {
        return Err(refused(p, ACT, target, NO_IN_USE));
    }
    if check_delete(&current.snaps, &plan.numbers).as_deref() != Ok(plan.numbers.as_slice()) {
        return Err(refused(p, ACT, target, "The list has changed since the preview. Press Delete selected again."));
    }
    if leaves_none(&current.snaps, &plan.numbers) && !accept_leaves_none {
        return Err(refused(p, ACT, target, "This would delete every snapshot you could go back to. Tick the extra box to confirm that."));
    }
    let plan = store.take(token).ok_or_else(|| refused(p, ACT, target.clone(), EXPIRED))?;
    match run_elevated(runner, p, &plan.argv) {
        Ran::Done(_) => {
            log(p, ACT, target, true, "Deleted.".into());
            store.update_cache(|l| l.snaps.retain(|s| !plan.numbers.contains(&s.number)));
            let listing = store.cached().as_ref().map(ListingView::from).ok_or(NO_LIST)?;
            Ok(DeleteDone { deleted: plan.numbers, listing })
        }
        ran => {
            let e = ran.message();
            log(p, ACT, target, false, e.clone());
            if let Ran::Failed(_) = ran {
                // The tool may have removed some before it stopped; only a new load can tell.
                store.update_cache(|l| l.out_of_date = true);
                return Err(format!("{e} Some snapshots may have been deleted: press Refresh."));
            }
            Err(e)
        }
    }
}

/// One prompt; the new snapshot is kept until the owner deletes it.
pub fn create(store: &SnapStore, p: &Paths, runner: &dyn Runner, description: &str) -> Result<CreateDone, String> {
    const ACT: &str = "snapshot-create";
    if !description_ok(description) || description.starts_with('-') {
        let shown: String = description.chars().filter(|c| !c.is_control()).take(80).collect();
        return Err(refused(p, ACT, format!("description: {shown}"), "Use letters, digits, spaces and . , - _ only (up to 60 characters), and do not start with a dash."));
    }
    let (known, config) = match store.cached() {
        Some(l) => (l.configs, l.config),
        None => {
            let k = configs(runner)?;
            let c = k[0].clone();
            (k, c)
        }
    };
    let target = format!("{config}: {description}");
    let argv = elevate::snapper_create(&config, &known, description).map_err(|_| refused(p, ACT, target.clone(), "That is not a description Lunaris can pass on."))?;
    let _run = store.begin().map_err(|e| refused(p, ACT, target.clone(), e))?;
    let o = match run_elevated(runner, p, &argv) {
        Ran::Done(o) => o,
        other => {
            let e = other.message();
            log(p, ACT, target, false, e.clone());
            return Err(e);
        }
    };
    let number = String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok();
    let mut added = false;
    if let Some(n) = number {
        store.update_cache(|l| {
            if l.config == config && !l.snaps.iter().any(|s| s.number == n) {
                l.snaps.push(Snap { number: n, kind: SnapKind::Manual, time_s: Some(crate::now_s()), description: description.trim().to_string(), pair: None, kept: true, locked: false, used_bytes: None });
                l.snaps.sort_by_key(|s| s.number);
                added = true;
            }
        });
    }
    if !added {
        store.update_cache(|l| l.out_of_date = true);
    }
    let (ok_msg, listing) = (if added { "Snapshot taken." } else { "Snapshot taken, but the list is out of date — press Refresh." }, cached(store));
    log(p, ACT, format!("{target} (number {})", number.map_or("unknown".into(), |n| n.to_string())), true, ok_msg.into());
    Ok(CreateDone { number, listing, message: ok_msg.into() })
}
