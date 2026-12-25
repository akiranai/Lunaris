//! Runs a confirmed preview. The only inputs from the window are the token and
//! the ticks; paths, command lines and package names all come from what the
//! backend stored at preview time, and are checked again here.

use super::contents::Contents;
use super::guard::{self, GuardError};
use super::held::{self, Held};
use super::store::{Act, Stored};
use super::trashtool::Tool;
use super::{base_for, busy_name, contents, orphans, protected_list, trashtool, ItemResult, PreviewStore, Selection, Tier, PACMAN_LOCK};
use crate::actionlog::{self, ActionEntry};
use crate::config::Config;
use crate::elevate::{self, ElevateError, Outcome};
use crate::flatparts::{self, Part};
use crate::paths::Paths;
use crate::runner::Runner;
use crate::scan::models::{models_in, Models, CANNOT_TELL};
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
    /// Flatpak parts that will be removed.
    parts: Vec<Part>,
}

const EXPIRED: &str = "That list is no longer current, so nothing was cleaned.";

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
        let mut parts = Vec::new();
        match &st.act {
            Act::Orphans { names: all } => {
                if let Some(bad) = s.exclude.iter().find(|x| !all.iter().any(|(n, _)| n == *x)) {
                    return Err(format!("{bad} was not in the list of packages Lunaris showed."));
                }
                names = all.iter().filter(|(n, _)| !s.exclude.contains(n)).cloned().collect();
                if !names.is_empty() {
                    let list: Vec<String> = names.iter().map(|(n, _)| n.clone()).collect();
                    steps.push(elevate::pacman_remove_exact(&list).map_err(|e| match e {
                        ElevateError::TooMany(_) => format!("Lunaris removes at most {} packages at once. Untick some of them.", elevate::MAX_REMOVE_NAMES),
                        _ => "A package name was not in a form Lunaris accepts.".to_string(),
                    })?);
                }
            }
            Act::FlatpakParts { parts: all } => {
                if let Some(bad) = s.exclude.iter().find(|x| !all.iter().any(|p| p.reference_key() == **x)) {
                    return Err(format!("{bad} was not in the list of Flatpak parts Lunaris showed."));
                }
                parts = all.iter().filter(|p| !s.exclude.contains(&p.reference_key())).cloned().collect();
            }
            _ if !s.exclude.is_empty() => return Err("Only the lists of packages and Flatpak parts have items that can be unticked.".into()),
            Act::PkgCache => steps = vec![elevate::paccache_keep2(), elevate::paccache_uninstalled()],
            Act::Journal => steps = vec![elevate::vacuum_journal()],
            Act::Contents { .. } | Act::Trash { .. } | Act::Games { .. } => {}
        }
        out.push(PlanItem { st: st.clone(), steps, names, parts });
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
            if let Act::Trash { tool, .. } = &pi.st.act {
                commands.extend(tool.runs().iter().map(|a| a.join(" ")));
            }
            commands.extend(flatparts::uninstall_argvs(&pi.parts).iter().map(|a| a.join(" ")));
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

/// The line in which pacman says that something else needs a package. It checks this before it removes anything.
fn needed_line(o: &crate::runner::Output) -> Option<String> {
    let text = format!("{}\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    ["breaks dependency", "could not satisfy dependencies"].iter().find_map(|k| text.lines().find(|l| l.contains(k))).map(|l| first_line(l.trim()))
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
            Outcome::Failed(..) if needed_line(&o).is_some() => Step::Failed(format!("Another program needs one of these, so nothing was removed.\n{}", needed_line(&o).unwrap_or_default())),
            Outcome::Failed(code, err) => Step::Failed(format!("The command stopped with an error (code {code}). {}", first_line(&err)).trim().to_string()),
        },
    }
}

fn dry_saved(runner: &dyn Runner, flag: &str) -> Option<u64> {
    let argv: Vec<String> = ["paccache", flag].iter().map(|s| s.to_string()).collect();
    let o = runner.run_c_locale(&argv).ok()?;
    super::parse::dry_run(&String::from_utf8_lossy(&o.stdout)).map(|d| d.saved)
}

/// How big the system log is. `None`: not known.
pub(super) fn journal_bytes(runner: &dyn Runner) -> Option<u64> {
    let argv: Vec<String> = ["journalctl", "--disk-usage"].iter().map(|s| s.to_string()).collect();
    let o = runner.run_c_timeout(&argv, std::time::Duration::from_secs(20)).ok()?;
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
    ItemResult { id: id.to_string(), ok, skipped: was_skipped, freed, held: Held::No, trashed: 0, message }
}

fn skip(id: &str, why: String) -> ItemResult {
    ItemResult { id: id.to_string(), ok: false, skipped: true, freed: 0, held: Held::No, trashed: 0, message: why }
}

fn run_contents(p: &Paths, cfg: &Config, id: &str, roots: &[std::path::PathBuf]) -> ItemResult {
    let prot = protected_list(p, cfg);
    // Everything is checked before the first removal.
    let mut live = Vec::new();
    for r in roots {
        match guard::check_root(r, &base_for(p, r), &prot) {
            Ok(_) => live.push(r),
            Err(GuardError::RootMissing) => {}
            Err(e) => return ItemResult { id: id.to_string(), ok: false, skipped: false, freed: 0, held: Held::No, trashed: 0, message: e.plain().to_string() },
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
            Err(e) => return ItemResult { id: id.to_string(), ok: false, skipped: false, freed, held: Held::No, trashed: 0, message: e.plain().to_string() },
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
    ItemResult { id: id.to_string(), ok: failed == 0, skipped: false, freed, held: Held::No, trashed: 0, message: if note.is_empty() { "Done.".into() } else { note } }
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
            return ItemResult { id: id.to_string(), ok: false, skipped: false, freed: 0, held: Held::No, trashed: 0, message: GuardError::RootIsSymlink.plain().to_string() };
        }
        match guard::check_root(&f.folder, &f.base, &prot) {
            Ok(_) => live.push(f),
            Err(GuardError::RootMissing) => {}
            Err(e) => return ItemResult { id: id.to_string(), ok: false, skipped: false, freed: 0, held: Held::No, trashed: 0, message: e.plain().to_string() },
        }
    }
    let (mut freed, mut failed, mut other, mut trashed) = (0u64, 0u64, 0u64, 0u64);
    for f in live {
        if f.to_trash {
            if models_in(&f.folder) == Models::CannotTell {
                return ItemResult { freed, trashed, ..skip(id, CANNOT_TELL.into()) };
            }
            let size = guard::measure(&f.folder).total;
            match (hooks.trash)(&f.folder) {
                Ok(()) => trashed = trashed.saturating_add(size),
                Err(why) => return ItemResult { id: id.to_string(), ok: false, skipped: false, freed, held: Held::No, trashed, message: format!("{why} Nothing was deleted instead.") },
            }
            continue;
        }
        match guard::remove_folder_report(&f.folder, &f.base, &prot) {
            Ok(x) => {
                freed = freed.saturating_add(x.freed);
                failed += x.failed;
                other += x.other_fs;
            }
            Err(e) => return ItemResult { id: id.to_string(), ok: false, skipped: false, freed, held: Held::No, trashed, message: e.plain().to_string() },
        }
    }
    let mut note = String::new();
    if trashed > 0 {
        note = actionlog::moved_text(trashed);
    }
    if failed > 0 {
        note = format!("{} {failed} {} could not be removed.", if freed > 0 { "Partly done —" } else { "Nothing removed —" }, if failed == 1 { "thing" } else { "things" });
    }
    if other > 0 {
        note = format!("{note} {other} on another drive left alone.").trim().to_string();
    }
    ItemResult { id: id.to_string(), ok: failed == 0, skipped: false, freed, held: Held::No, trashed, message: if note.is_empty() { "Done.".into() } else { note } }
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
        Act::Trash { tool, shown } => run_trash(p, runner, store, id, tool, shown),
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
            // Read again: only what the owner said yes to and what is still on the list, by the same rules, goes.
            let Some(now) = orphans::listed(runner) else {
                return skip(id, "Lunaris could not read the list of unneeded packages again, so nothing was removed.".into());
            };
            let (still, needed): (Vec<String>, Vec<String>) = pi.names.iter().map(|n| n.0.clone()).partition(|n| now.contains(n));
            let (env, running) = (store.hooks().packages)(p);
            let (go, kept) = match orphans::sort_out(still, &crate::apps::remove::Facts::read(&env, &running)) {
                Ok(x) => x,
                Err(why) => return skip(id, why),
            };
            let left = left_alone(&needed, &kept);
            let Ok(argv) = elevate::pacman_remove_exact(&go) else {
                return skip(id, format!("Nothing was removed.{left}"));
            };
            let sum = pi.names.iter().filter(|n| go.contains(&n.0)).fold(0u64, |a, n| a.saturating_add(n.1));
            let step = run_step(runner, p, &argv);
            *no_password |= matches!(step, Step::NoPassword(_));
            let mut r = finish(id, &[(step, sum)]);
            if r.ok {
                r.message = "Done. The size is approximate.".into();
            }
            // A technical line stays last, on its own.
            r.message = match r.message.split_once('\n') {
                Some((say, line)) => format!("{say}{left}\n{line}"),
                None => format!("{}{left}", r.message),
            };
            r
        }
        Act::FlatpakParts { .. } => run_flatparts(pi, p, runner, store),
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

/// Flatpak parts: the list is read once more, and only what was ticked and is still on it goes.
fn run_flatparts(pi: &PlanItem, p: &Paths, runner: &dyn Runner, store: &PreviewStore) -> ItemResult {
    let id = pi.st.id.as_str();
    if pi.parts.is_empty() {
        return skip(id, "Nothing was ticked, so nothing was removed.".into());
    }
    let now = match flatparts::read(runner, &store.hooks().root, unsafe { libc::getuid() }) {
        flatparts::Listing::Parts(l) if l.busy => return skip(id, flatparts::BUSY.into()),
        flatparts::Listing::Parts(l) => l,
        _ => return skip(id, "Lunaris could not read the list of unused Flatpak parts again, so nothing was removed.".into()),
    };
    // The same part in the same version: one that was updated since is not what was shown.
    let (go, not): (Vec<&Part>, Vec<&Part>) = pi.parts.iter().partition(|x| now.go.iter().any(|n| n.user == x.user && n.reference == x.reference && n.dir == x.dir));
    let go: Vec<Part> = go.into_iter().cloned().collect();
    let (kept, other): (Vec<&Part>, Vec<&Part>) = not.into_iter().partition(|x| now.kept.iter().any(|k| k.name == x.name()));
    let kept: Vec<orphans::Kept> = now.kept.iter().filter(|k| kept.iter().any(|x| x.name() == k.name)).cloned().collect();
    let left = left_alone(&other.iter().map(|x| x.name()).collect::<Vec<_>>(), &kept);
    if go.is_empty() {
        return skip(id, format!("Nothing was removed.{left}"));
    }
    let files = flatparts::Files::of(&go);
    let mut said = None;
    for argv in flatparts::uninstall_argvs(&go) {
        match runner.run_to_files(&argv, &p.state_dir.join("run")) {
            Ok(o) if o.status == 0 => {}
            // It tells what it is doing on the same stream, so the line with the error is looked for. A system in
            // another language has it in that language: then the plain sentence stays general and the line explains.
            Ok(o) => {
                let text = String::from_utf8_lossy(&o.stderr).trim().to_string();
                let line = text.lines().find(|l| l.to_lowercase().starts_with("error")).map_or_else(|| first_line(&text), first_line);
                said = said.or(Some(line));
            }
            Err(_) => said = said.or(Some("The command could not be started.".into())),
        }
    }
    // What the tool says is one thing; what is gone is looked at.
    let (gone, stays): (Vec<usize>, Vec<usize>) = (0..go.len()).partition(|i| !go[*i].dir.exists());
    let refused = said.as_deref().is_some_and(|s| s.contains("not allowed for user"));
    let why = if refused { "The system does not let this account remove parts that are installed for everyone." } else { "Flatpak stopped before it was done." };
    let line = said.filter(|s| !s.is_empty()).map_or(String::new(), |s| format!("\n{s}"));
    let (ok, message) = match (gone.len(), stays.len()) {
        (_, 0) => (true, format!("Done. The size is approximate.{left}")),
        (0, _) => (false, format!("{why} Nothing was removed.{left}{line}")),
        (_, n) => (false, format!("{why} {n} {} still there.{left}{line}", if n == 1 { "part is" } else { "parts are" })),
    };
    ItemResult { id: id.to_string(), ok, skipped: false, freed: files.freed(&gone), held: Held::No, trashed: 0, message }
}

/// The ticked packages or parts that did not go after all, in words (empty when there are none).
fn left_alone(needed: &[String], kept: &[orphans::Kept]) -> String {
    const NAMED: usize = 12;
    let mut v: Vec<String> = needed.iter().map(|n| format!("{n} (it is needed again, or already gone)")).collect();
    v.extend(kept.iter().map(|k| format!("{} ({})", k.name, k.reason)));
    let more = v.len().saturating_sub(NAMED);
    v.truncate(NAMED);
    match (v.is_empty(), more) {
        (true, _) => String::new(),
        (_, 0) => format!(" Left alone: {}.", v.join(", ")),
        _ => format!(" Left alone: {}, and {more} more.", v.join(", ")),
    }
}

const NOT_SHOWN: &str = "It holds something now that this list did not show. Press \"Measure again\" to see it.";
const CHANGED: &str = "It changed after this list was made. Press \"Measure again\" to see it.";
const NOT_THERE: &str = "It is not there any more.";

/// What became of one trash folder.
enum Emptied {
    Yes,
    /// Nothing was started for it.
    LeftAlone(String),
    /// The tool ran, and this went wrong or stayed.
    Partly(String),
}

/// Empties the trash folders that were shown, one after the other: each is looked at again right before the tool is
/// started for it, since the ones before it can take a long time. One with something in it that was not shown stays.
fn run_trash(p: &Paths, runner: &dyn Runner, store: &PreviewStore, id: &str, was: &Tool, shown: &Contents) -> ItemResult {
    let own = super::trash_dir(p);
    let places = || (store.hooks().trashes)(p);
    let not_emptied = |why: &str| skip(id, format!("The trash was not emptied. {why}"));
    let now = places();
    if let Some(why) = super::trash_refused(&now, &was.dirs) {
        return not_emptied(&why);
    }
    match trashtool::find(runner, &own, &now) {
        Ok(t) if t.gio == was.gio => {}
        Ok(_) => return not_emptied(CHANGED),
        Err(why) => return not_emptied(&why),
    }
    let (mut freed, mut all) = (0u64, Vec::new());
    for d in &was.dirs {
        let (gone, how) = empty_one(runner, was, d, &own, &places, shown);
        freed = freed.saturating_add(gone);
        all.push((d, how));
    }
    let untouched = all.iter().all(|(_, how)| matches!(how, Emptied::LeftAlone(_)));
    let message = match all.as_slice() {
        [(_, Emptied::LeftAlone(why))] => return not_emptied(why),
        [(_, Emptied::Partly(why))] => why.clone(),
        _ if all.iter().all(|(_, how)| matches!(how, Emptied::Yes)) => "Done.".into(),
        _ => {
            let named = |d: &Path| match trashtool::drive_of(d) {
                _ if d == own => "the trash in your home folder".to_string(),
                // A drive can have two: one of its owner's and a shared one.
                drive if was.dirs.iter().filter(|o| **o != own && trashtool::drive_of(o) == drive).count() > 1 => format!("the trash {}", d.display()),
                drive => format!("the trash on {}", drive.display()),
            };
            let yes: Vec<String> = all.iter().filter(|(_, how)| matches!(how, Emptied::Yes)).map(|(d, _)| named(d)).collect();
            let mut say = if yes.is_empty() { vec![] } else { vec![format!("Emptied: {}.", yes.join(", "))] };
            say.extend(all.iter().filter_map(|(d, how)| match how {
                Emptied::Yes => None,
                Emptied::LeftAlone(why) => Some(format!("Not emptied: {}. {why}", named(d))),
                Emptied::Partly(why) => Some(format!("Not all emptied: {}. {why}", named(d))),
            }));
            say.join(" ")
        }
    };
    if untouched {
        return skip(id, message);
    }
    ItemResult { id: id.to_string(), ok: message == "Done.", skipped: false, freed, held: Held::No, trashed: 0, message }
}

fn empty_one(runner: &dyn Runner, tool: &Tool, dir: &Path, own: &Path, places: &dyn Fn() -> super::store::TrashPlaces, shown: &Contents) -> (u64, Emptied) {
    let left = |why: &str| (0, Emptied::LeftAlone(why.to_string()));
    let me = places().me;
    let top = contents::top(dir);
    if !dir.exists() {
        return left(NOT_THERE);
    }
    if let Some(why) = super::trash_link(&[dir.to_path_buf()]).or_else(|| trashtool::unfit(dir, me)) {
        return left(&why);
    }
    match contents::contents(&[dir.to_path_buf()]) {
        None => return left(super::CANNOT_TELL_WHAT),
        Some(now) if !now.within(shown) => return left(NOT_SHOWN),
        Some(_) => {}
    }
    let (before, _) = shown.still_in(dir);
    // `gio` takes every trash there is: asked once more what it would find, and nothing may be in the others.
    if tool.gio && trashtool::find(runner, own, &places()).as_ref() != Ok(tool) {
        return left(CHANGED);
    }
    // The last look, right before the tool. What was read above still holds when the top is as it was before that.
    if contents::top(dir) != top || (tool.gio && places().look.iter().any(|d| d != dir && contents::holds(d))) {
        return left(CHANGED);
    }
    let step = run_step_plain(runner, &tool.argv(dir));
    let (after, stays) = shown.still_in(dir);
    // The tools can say "done" and still leave something behind.
    let how = match step {
        Step::Failed(why) | Step::Skipped(why) | Step::NoPassword(why) => Emptied::Partly(why),
        Step::Done if stays == 1 => Emptied::Partly("1 thing could not be removed and is still in the trash.".into()),
        Step::Done if stays > 1 => Emptied::Partly(format!("{stays} things could not be removed and are still in the trash.")),
        Step::Done => Emptied::Yes,
    };
    (before.saturating_sub(after), how)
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
        // Before the game folders: a Proton folder this same run moves to the trash must still be there afterwards.
        Act::Trash { .. } => 0,
        Act::Contents { .. } | Act::Games { .. } => 1,
        Act::PkgCache => 2,
        // It asks no password, so it does not wait behind the ones that do.
        Act::FlatpakParts { .. } => 1,
        Act::Orphans { .. } => 3,
        Act::Journal => 4,
    }
}

fn log(p: &Paths, pi: &PlanItem, r: &ItemResult) {
    let target = match &pi.st.act {
        Act::Contents { roots } => format!("{}: {}", pi.st.id, roots.iter().map(|x| x.to_string_lossy()).collect::<Vec<_>>().join(", ")),
        Act::Games { folders } => format!("{}: {}", pi.st.id, folders.iter().map(|f| f.folder.to_string_lossy()).collect::<Vec<_>>().join(", ")),
        Act::Orphans { .. } => format!("{}: {}", pi.st.id, pi.names.iter().map(|n| n.0.as_str()).collect::<Vec<_>>().join(" ")),
        Act::FlatpakParts { .. } => format!("{}: {}", pi.st.id, pi.parts.iter().map(|x| x.reference_key()).collect::<Vec<_>>().join(" ")),
        _ => pi.st.id.clone(),
    };
    // What went is written down when only a part did, too.
    let message = match r.held {
        Held::No if !r.ok && r.trashed > 0 => format!("{} {}", actionlog::moved_text(r.trashed), r.message),
        Held::No => r.message.clone(),
        _ if r.ok => format!("Removed {}. {}", crate::size::bytes(r.freed), r.message),
        h => format!("Removed {}. {} {}", crate::size::bytes(r.freed), held::sentence(h), r.message.replace(&format!(" {}", held::sentence(h)), "")),
    };
    let message = if r.skipped { format!("Skipped. {message}") } else { message };
    let _ = actionlog::append(p, &ActionEntry { time: crate::now_s(), action: "clean".into(), target, freed_bytes: if r.held == Held::No { r.freed } else { 0 }, ok: r.ok, message });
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
    let kept = (store.hooks().snapshots)(runner, store.snapshots().as_ref());
    for pi in &plan {
        let busy = pi.st.busy.iter().any(|n| running.iter().any(|r| r == n));
        let game_busy = matches!(pi.st.act, Act::Games { .. }) && store.game_open();
        let elevated = matches!(pi.st.act, Act::PkgCache | Act::Orphans { .. } | Act::Journal);
        let mut r = if game_busy {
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
        // Looked at after the removal: the package manager may have had a snapshot taken just before it.
        r.held = if r.freed > 0 { held::held(&pi.st.act, pi.st.installed_last, kept.as_deref()) } else { Held::No };
        if r.held != Held::No {
            let why = held::sentence(r.held);
            r.message = match r.message.strip_prefix("Done.") {
                Some(rest) => format!("{why}{rest}"),
                // A technical line stays last, on its own.
                None => match r.message.split_once('\n') {
                    Some((say, line)) => format!("{say} {why}\n{line}"),
                    None => format!("{} {why}", r.message),
                },
            };
        }
        log(p, pi, &r);
        // What was just freed no longer counts as clearable (the figure Advice and the Overview read).
        if pi.st.tier == Tier::Leftover && !matches!(pi.st.act, Act::Journal) {
            store.note_freed(r.freed);
        }
        results.push(r);
    }
    Ok(results)
}
