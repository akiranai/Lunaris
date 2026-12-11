//! Runs a confirmed preview. The only inputs from the window are the token and
//! the ticks; paths, command lines and package names all come from what the
//! backend stored at preview time, and are checked again here.

use super::guard::{self, GuardError};
use super::store::{Act, Stored};
use super::{base_for, busy_name, protected_list, trash_size, ItemResult, PreviewStore, Selection, Tier, PACMAN_LOCK};
use crate::actionlog::{self, ActionEntry};
use crate::config::Config;
use crate::elevate::{self, Outcome};
use crate::paths::Paths;
use crate::runner::Runner;
use serde::Serialize;
use std::collections::HashSet;
use std::path::Path;

/// What one ticked item will run, in the words shown in the confirm dialog.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Described {
    pub id: String,
    pub commands: Vec<String>,
    pub prompts: u8,
}

struct PlanItem {
    st: Stored,
    /// The elevated command lines, in order (one password prompt each).
    steps: Vec<Vec<String>>,
    /// Orphans that will be removed.
    names: Vec<(String, u64)>,
}

const EXPIRED: &str = "That request has expired. Open Clean up again.";

fn plan(items: &[Stored], sel: &[Selection]) -> Result<Vec<PlanItem>, String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for s in sel {
        if !seen.insert(s.id.as_str()) {
            return Err("The same item was listed twice.".into());
        }
        let st = items.iter().find(|i| i.id == s.id).ok_or("That item was not in the list Lunaris showed.")?;
        if st.tier == Tier::Protected {
            return Err("A protected item cannot be cleaned.".into());
        }
        if let Some(why) = &st.disabled {
            return Err(format!("{}: {why}", st.label));
        }
        let mut names = Vec::new();
        let mut steps = Vec::new();
        match &st.act {
            Act::Orphans { names: all } => {
                if let Some(bad) = s.exclude.iter().find(|x| !all.iter().any(|(n, _)| n == *x)) {
                    return Err(format!("{bad} was not in the list of packages Lunaris showed."));
                }
                names = all.iter().filter(|(n, _)| !s.exclude.contains(n)).cloned().collect();
                if !names.is_empty() {
                    let list: Vec<String> = names.iter().map(|(n, _)| n.clone()).collect();
                    steps.push(elevate::remove_packages(&list).map_err(|_| "A package name was not in a form Lunaris accepts.".to_string())?);
                }
            }
            _ if !s.exclude.is_empty() => return Err("Only the package list has items that can be unticked.".into()),
            Act::PkgCache => steps = vec![elevate::paccache_keep2(), elevate::paccache_uninstalled()],
            Act::Journal => steps = vec![elevate::vacuum_journal()],
            Act::Contents { .. } | Act::Trash { .. } | Act::Games { .. } => {}
        }
        out.push(PlanItem { st: st.clone(), steps, names });
    }
    Ok(out)
}

/// The exact commands of a selection, checked like `execute` checks it, without consuming the token.
pub fn describe(token: &str, sel: &[Selection], store: &PreviewStore) -> Result<Vec<Described>, String> {
    let items = store.peek(token).ok_or(EXPIRED)?;
    Ok(plan(&items, sel)?
        .into_iter()
        .map(|pi| {
            let mut commands: Vec<String> = pi.steps.iter().map(|a| a.join(" ")).collect();
            if let Act::Trash { argv, .. } = &pi.st.act {
                commands.push(argv.join(" "));
            }
            if let Act::Games { folders } = &pi.st.act {
                commands.extend(folders.iter().map(|f| format!("{}: {}", if f.to_trash { "Move to the trash" } else { "Remove for good" }, f.folder.display())));
            }
            Described { id: pi.st.id, commands, prompts: pi.steps.len() as u8 }
        })
        .collect())
}

enum Step {
    Done,
    Skipped(String),
    /// pkexec said 127: the password was not accepted (three wrong tries), or
    /// no password window could be shown. No further password prompt in this run.
    NoPassword(String),
    Failed(String),
}

pub const NO_PASSWORD: &str = "The password was not accepted, or no password window could be shown, so this was skipped.";

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").chars().take(200).collect()
}

/// Runs one elevated command. Its output goes to files in the state folder, never
/// to pipes, so closing Lunaris cannot cut the command off half-way.
fn run_step(runner: &dyn Runner, p: &Paths, argv: &[String]) -> Step {
    match runner.run_to_files(argv, &p.state_dir.join("run")) {
        Err(_) => Step::Failed("The command could not be started.".into()),
        Ok(o) => match elevate::outcome(&o) {
            Outcome::Done => Step::Done,
            Outcome::Cancelled => Step::Skipped("The password window was closed, so this was skipped.".into()),
            Outcome::NoAgent => Step::NoPassword(NO_PASSWORD.into()),
            Outcome::Failed(code, err) => Step::Failed(format!("The command stopped with an error (code {code}). {}", first_line(&err)).trim().to_string()),
        },
    }
}

fn dry_saved(runner: &dyn Runner, flag: &str) -> Option<u64> {
    let argv: Vec<String> = ["paccache", flag].iter().map(|s| s.to_string()).collect();
    let o = runner.run_c_locale(&argv).ok()?;
    super::parse::dry_run(&String::from_utf8_lossy(&o.stdout)).map(|d| d.saved)
}

fn journal_bytes(runner: &dyn Runner) -> Option<u64> {
    let argv: Vec<String> = ["journalctl", "--disk-usage"].iter().map(|s| s.to_string()).collect();
    let o = runner.run_c_locale(&argv).ok()?;
    super::parse::journal_usage(&String::from_utf8_lossy(&o.stdout))
}

fn finish(id: &str, outs: &[(Step, u64)]) -> ItemResult {
    let freed = outs.iter().filter(|(s, _)| matches!(s, Step::Done)).fold(0u64, |a, o| a.saturating_add(o.1));
    let msgs = |pick: fn(&Step) -> Option<&str>| outs.iter().filter_map(|(s, _)| pick(s)).collect::<Vec<_>>().join(" ");
    let failed = msgs(|s| if let Step::Failed(m) = s { Some(m) } else { None });
    let skipped = msgs(|s| if let Step::Skipped(m) | Step::NoPassword(m) = s { Some(m) } else { None });
    let (ok, was_skipped, message) = if !failed.is_empty() {
        (false, false, failed)
    } else if !skipped.is_empty() {
        let part = if outs.iter().any(|(s, _)| matches!(s, Step::Done)) { " The other part finished." } else { "" };
        (false, true, format!("{skipped}{part}"))
    } else {
        (true, false, "Done.".to_string())
    };
    ItemResult { id: id.to_string(), ok, skipped: was_skipped, freed, message }
}

fn skip(id: &str, why: String) -> ItemResult {
    ItemResult { id: id.to_string(), ok: false, skipped: true, freed: 0, message: why }
}

fn run_contents(p: &Paths, cfg: &Config, id: &str, roots: &[std::path::PathBuf]) -> ItemResult {
    let prot = protected_list(p, cfg);
    // Everything is checked before the first removal.
    let mut live = Vec::new();
    for r in roots {
        match guard::check_root(r, &base_for(p, r), &prot) {
            Ok(_) => live.push(r),
            Err(GuardError::RootMissing) => {}
            Err(e) => return ItemResult { id: id.to_string(), ok: false, skipped: false, freed: 0, message: e.plain().to_string() },
        }
    }
    let (mut freed, mut failed, mut other) = (0u64, 0u64, 0u64);
    for r in live {
        match guard::remove_contents_report(r, &base_for(p, r), &prot) {
            Ok(x) => {
                freed = freed.saturating_add(x.freed);
                failed += x.failed;
                other += x.other_fs;
            }
            Err(e) => return ItemResult { id: id.to_string(), ok: false, skipped: false, freed, message: e.plain().to_string() },
        }
    }
    let things = |n: u64| format!("{n} {}", if n == 1 { "thing" } else { "things" });
    let mut note = String::new();
    if failed > 0 {
        note = format!("{} {} could not be removed.", if freed > 0 { "Partly done —" } else { "Nothing removed —" }, things(failed));
    }
    if other > 0 {
        note = format!("{note} {other} on another drive {} left alone.", if other == 1 { "was" } else { "were" }).trim().to_string();
    }
    // Anything that could not be removed is not "ok", even if space was freed (`freed` is kept).
    ItemResult { id: id.to_string(), ok: failed == 0, skipped: false, freed, message: if note.is_empty() { "Done.".into() } else { note } }
}

/// Game folders. Refused while the game (or anything else) uses the folder, or when a "no longer installed"
/// game is installed again; everything is read fresh here. Proton data goes to the trash and is refused when the
/// trash cannot take it (never deleted instead); shader caches are removed for good.
fn run_games(p: &Paths, cfg: &Config, store: &PreviewStore, id: &str, folders: &[super::store::GameFolder]) -> ItemResult {
    let hooks = store.hooks();
    let prot = protected_list(p, cfg);
    let (running, complete) = crate::gameleft::running_appids_within(&hooks.proc_root, hooks.scan_budget);
    if !complete {
        return skip(id, "Lunaris could not finish checking which games are running, so it left this alone.".into());
    }
    let roots = crate::gameleft::steam_roots(&p.home);
    let mut live = Vec::new();
    for f in folders {
        if running.contains(&f.appid) || f.manifest.as_deref().is_some_and(crate::gameleft::manifest_busy) {
            return skip(id, "That game is running, or Steam is working on it. Try again later.".into());
        }
        if f.expect_removed && crate::gameleft::installed_anywhere(&roots, &f.appid) {
            return skip(id, "That game is installed again, so Lunaris left it alone.".into());
        }
        match crate::gameleft::in_use(&f.folder, &hooks.proc_root, hooks.scan_budget) {
            crate::gameleft::InUse::No => {}
            crate::gameleft::InUse::Yes(who) => return skip(id, format!("{who} is using this folder. Close it and try again.")),
            crate::gameleft::InUse::TimedOut => return skip(id, "Lunaris could not finish checking whether a program uses this folder, so it left it alone.".into()),
        }
        // The folders above the game's own are looked at fresh: a link there is never followed.
        let is_link = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink());
        if is_link(&f.base) || f.base.parent().is_some_and(is_link) {
            return ItemResult { id: id.to_string(), ok: false, skipped: false, freed: 0, message: GuardError::RootIsSymlink.plain().to_string() };
        }
        match guard::check_root(&f.folder, &f.base, &prot) {
            Ok(_) => live.push(f),
            Err(GuardError::RootMissing) => {}
            Err(e) => return ItemResult { id: id.to_string(), ok: false, skipped: false, freed: 0, message: e.plain().to_string() },
        }
    }
    let (mut freed, mut failed, mut other, mut trashed) = (0u64, 0u64, 0u64, 0u64);
    for f in live {
        if f.to_trash {
            let size = guard::measure(&f.folder).total;
            match (hooks.trash)(&f.folder) {
                Ok(()) => trashed = trashed.saturating_add(size),
                Err(why) => return ItemResult { id: id.to_string(), ok: false, skipped: false, freed, message: format!("{why} Nothing was deleted instead.") },
            }
            continue;
        }
        match guard::remove_folder_report(&f.folder, &f.base, &prot) {
            Ok(x) => {
                freed = freed.saturating_add(x.freed);
                failed += x.failed;
                other += x.other_fs;
            }
            Err(e) => return ItemResult { id: id.to_string(), ok: false, skipped: false, freed, message: e.plain().to_string() },
        }
    }
    let mut note = String::new();
    if trashed > 0 {
        note = "Moved to the trash. Empty the trash to get the space back.".to_string();
    }
    if failed > 0 {
        note = format!("{} {failed} {} could not be removed.", if freed > 0 { "Partly done —" } else { "Nothing removed —" }, if failed == 1 { "thing" } else { "things" });
    }
    if other > 0 {
        note = format!("{note} {other} on another drive left alone.").trim().to_string();
    }
    ItemResult { id: id.to_string(), ok: failed == 0, skipped: false, freed, message: if note.is_empty() { "Done.".into() } else { note } }
}

/// The result, and whether pkexec said the password was not accepted (so no
/// later item of this run may ask again).
fn run_item(pi: &PlanItem, p: &Paths, cfg: &Config, runner: &dyn Runner, store: &PreviewStore) -> (ItemResult, bool) {
    let mut no_password = false;
    let r = run_item_inner(pi, p, cfg, runner, store, &mut no_password);
    (r, no_password)
}

fn run_item_inner(pi: &PlanItem, p: &Paths, cfg: &Config, runner: &dyn Runner, store: &PreviewStore, no_password: &mut bool) -> ItemResult {
    let id = pi.st.id.as_str();
    match &pi.st.act {
        Act::Contents { roots } => run_contents(p, cfg, id, roots),
        Act::Games { folders } => run_games(p, cfg, store, id, folders),
        Act::Trash { argv, dir } => {
            let before = trash_size(dir);
            let step = run_step_plain(runner, argv);
            let freed = before.saturating_sub(trash_size(dir));
            finish(id, &[(step, freed)])
        }
        Act::PkgCache => {
            let mut outs = Vec::new();
            for (argv, flag) in pi.steps.iter().zip(["-dk2", "-duk0"]) {
                let before = dry_saved(runner, flag);
                let step = run_step(runner, p, argv);
                // A closed or missing password window ends this item: no second prompt for it.
                *no_password |= matches!(step, Step::NoPassword(_));
                let stop = matches!(step, Step::Skipped(_) | Step::NoPassword(_));
                let freed = match (before, dry_saved(runner, flag)) {
                    (Some(b), Some(a)) => b.saturating_sub(a),
                    _ => 0,
                };
                outs.push((step, freed));
                if stop {
                    break;
                }
            }
            finish(id, &outs)
        }
        Act::Orphans { .. } => {
            if pi.steps.is_empty() {
                return skip(id, "Nothing was ticked, so nothing was removed.".into());
            }
            let sum: u64 = pi.names.iter().fold(0u64, |a, n| a.saturating_add(n.1));
            let step = run_step(runner, p, &pi.steps[0]);
            *no_password |= matches!(step, Step::NoPassword(_));
            let mut r = finish(id, &[(step, sum)]);
            if r.ok {
                r.message = "Done. The space freed is approximate.".into();
            }
            r
        }
        Act::Journal => {
            let before = journal_bytes(runner);
            let step = run_step(runner, p, &pi.steps[0]);
            *no_password |= matches!(step, Step::NoPassword(_));
            let freed = match (before, journal_bytes(runner)) {
                (Some(b), Some(a)) => b.saturating_sub(a),
                _ => 0,
            };
            finish(id, &[(step, freed)])
        }
    }
}

/// The trash tool is an ordinary program (no password).
fn run_step_plain(runner: &dyn Runner, argv: &[String]) -> Step {
    match runner.run(argv) {
        Ok(o) if o.status == 0 => Step::Done,
        Ok(o) => Step::Failed(format!("The trash tool stopped with an error. {}", first_line(&String::from_utf8_lossy(&o.stderr))).trim().to_string()),
        Err(_) => Step::Failed("The trash tool could not be started.".into()),
    }
}

fn rank(a: &Act) -> u8 {
    match a {
        Act::Contents { .. } | Act::Trash { .. } | Act::Games { .. } => 0,
        Act::PkgCache => 1,
        Act::Orphans { .. } => 2,
        Act::Journal => 3,
    }
}

fn log(p: &Paths, pi: &PlanItem, r: &ItemResult) {
    let target = match &pi.st.act {
        Act::Contents { roots } => format!("{}: {}", pi.st.id, roots.iter().map(|x| x.to_string_lossy()).collect::<Vec<_>>().join(", ")),
        Act::Games { folders } => format!("{}: {}", pi.st.id, folders.iter().map(|f| f.folder.to_string_lossy()).collect::<Vec<_>>().join(", ")),
        Act::Orphans { .. } => format!("{}: {}", pi.st.id, pi.names.iter().map(|n| n.0.as_str()).collect::<Vec<_>>().join(" ")),
        _ => pi.st.id.clone(),
    };
    let message = if r.skipped { format!("Skipped. {}", r.message) } else { r.message.clone() };
    let _ = actionlog::append(p, &ActionEntry { time: crate::now_s(), action: "clean".into(), target, freed_bytes: r.freed, ok: r.ok, message });
}

pub fn execute(token: &str, sel: &[Selection], store: &PreviewStore, p: &Paths, cfg: &Config, runner: &dyn Runner, running: &[String]) -> Result<Vec<ItemResult>, String> {
    execute_in(token, sel, store, p, cfg, runner, running, Path::new(PACMAN_LOCK))
}

/// Strictly one item after another; a prompt is answered or closed by the owner
/// and waited for, never timed out or killed.
#[allow(clippy::too_many_arguments)]
pub fn execute_in(token: &str, sel: &[Selection], store: &PreviewStore, p: &Paths, cfg: &Config, runner: &dyn Runner, running: &[String], lock: &Path) -> Result<Vec<ItemResult>, String> {
    // Busy first: a refused start must not use up the owner's preview.
    let _run = store.begin()?;
    let items = store.take(token).ok_or(EXPIRED)?;
    let mut plan = plan(&items, sel)?;
    plan.sort_by_key(|pi| rank(&pi.st.act));
    let mut results = Vec::new();
    let mut no_password = false;
    for pi in &plan {
        let busy = pi.st.busy.iter().any(|n| running.iter().any(|r| r == n));
        let game_busy = matches!(pi.st.act, Act::Games { .. }) && store.game_open();
        let elevated = matches!(pi.st.act, Act::PkgCache | Act::Orphans { .. } | Act::Journal);
        let r = if game_busy {
            skip(&pi.st.id, "A game is open right now. Try again when you have closed it.".into())
        } else if busy {
            skip(&pi.st.id, format!("Close {} first.", busy_name(&pi.st.id)))
        } else if matches!(pi.st.act, Act::PkgCache | Act::Orphans { .. }) && lock.exists() {
            skip(&pi.st.id, "The package manager is busy right now.".into())
        } else if elevated && no_password {
            skip(&pi.st.id, NO_PASSWORD.into())
        } else {
            let (r, refused) = run_item(pi, p, cfg, runner, store);
            no_password |= refused;
            r
        };
        log(p, pi, &r);
        results.push(r);
    }
    Ok(results)
}
