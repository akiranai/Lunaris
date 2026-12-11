//! Clean up (spec 7.5). `preview` measures what could go and hands back a
//! token; `execute` takes only that token plus the owner's ticks and acts on
//! what the backend stored at preview time. Nothing here builds a `pkexec`
//! command line (that is `elevate`), and nothing is removed except through
//! `guard`.

mod catalog;
mod exec;
mod games;
pub mod guard;
mod parse;
mod store;

pub use catalog::{busy_name, catalog, protected_list, CatalogEntry, Method, Tier};
pub use exec::{describe, execute, execute_in, Described};
pub use store::PreviewStore;

use crate::config::Config;
use crate::elevate;
use crate::paths::Paths;
use crate::runner::Runner;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use store::{Act, Stored};

pub const PACMAN_LOCK: &str = "/var/lib/pacman/db.lck";
const MAX_DETAILS: usize = 40;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Detail {
    pub name: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ItemPreview {
    pub id: String,
    pub label: String,
    pub explain: String,
    pub tier: Tier,
    pub size: Option<u64>,
    /// The size is the most that could go (the system log).
    pub upper_bound: bool,
    /// The size is a floor: at least this much goes (the trash of every drive is emptied).
    pub at_least: bool,
    pub details: Vec<Detail>,
    /// The exact commands the item runs, as shown to the owner.
    pub commands: Vec<String>,
    /// Password prompts this item causes when everything in it is ticked.
    pub prompts: u8,
    pub disabled_reason: Option<String>,
    pub ticked_by_default: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Preview {
    pub token: String,
    pub items: Vec<ItemPreview>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Selection {
    pub id: String,
    /// Package names unticked in the "Packages nothing needs" list.
    #[serde(default)]
    pub exclude: Vec<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ItemResult {
    pub id: String,
    pub ok: bool,
    pub skipped: bool,
    pub freed: u64,
    pub message: String,
}

/// Folders under `~/.npm` are held to `~/.npm`; everything else to `~/.cache`.
pub(crate) fn base_for(p: &Paths, root: &Path) -> PathBuf {
    let npm = p.home.join(".npm");
    if root.starts_with(&npm) {
        npm
    } else {
        p.home.join(".cache")
    }
}

/// Where the freedesktop trash lives for this home folder.
fn trash_dir(p: &Paths) -> PathBuf {
    let real_home = std::env::var_os("HOME").map(PathBuf::from);
    let xdg = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|v| v.is_absolute());
    match xdg {
        Some(x) if real_home.as_deref() == Some(p.home.as_path()) => x.join("Trash"),
        _ => p.home.join(".local/share/Trash"),
    }
}

pub(crate) fn trash_size(dir: &Path) -> u64 {
    guard::measure(&dir.join("files")).total.saturating_add(guard::measure(&dir.join("info")).total)
}

/// The trash tool this system has: `gio` first, else `trash-empty`.
fn trash_argv(runner: &dyn Runner) -> Option<Vec<String>> {
    let works = |argv: &[&str]| runner.run(&argv.iter().map(|s| s.to_string()).collect::<Vec<_>>()).is_ok_and(|o| o.status == 0);
    if works(&["gio", "version"]) {
        Some(["gio", "trash", "--empty"].iter().map(|s| s.to_string()).collect())
    } else if works(&["trash-empty", "--version"]) {
        Some(["trash-empty", "-f"].iter().map(|s| s.to_string()).collect())
    } else {
        None
    }
}

fn run_text(runner: &dyn Runner, argv: &[&str]) -> Option<(i32, String)> {
    let v: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    runner.run_c_locale(&v).ok().map(|o| (o.status, String::from_utf8_lossy(&o.stdout).into_owned()))
}

fn show(p: &Paths, path: &Path) -> String {
    match path.strip_prefix(&p.home) {
        Ok(rel) => rel.to_string_lossy().into_owned(),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

fn details_from(p: &Paths, mut children: Vec<(PathBuf, u64)>) -> Vec<Detail> {
    children.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let rest: u64 = children.iter().skip(MAX_DETAILS).fold(0u64, |a, c| a.saturating_add(c.1));
    let more = children.len().saturating_sub(MAX_DETAILS);
    let mut v: Vec<Detail> = children.into_iter().take(MAX_DETAILS).map(|(path, size)| Detail { name: show(p, &path), size }).collect();
    if more > 0 {
        v.push(Detail { name: format!("… and {more} more"), size: rest });
    }
    v
}

fn base_item(e: &CatalogEntry) -> ItemPreview {
    ItemPreview {
        id: e.id.to_string(),
        label: e.label.to_string(),
        explain: e.explain.to_string(),
        tier: e.tier,
        size: None,
        upper_bound: false,
        at_least: false,
        details: vec![],
        commands: vec![],
        prompts: 0,
        disabled_reason: None,
        ticked_by_default: false,
    }
}

fn join(argv: &[String]) -> String {
    argv.join(" ")
}

/// The programs a row needs, by absolute path (`pkexec` for every row that asks for a password).
fn missing_tool(method: &Method, have: &dyn Fn(&str) -> bool) -> Option<&'static str> {
    let (tool, why) = match method {
        Method::PaccacheOld => ("/usr/bin/paccache", "Needs the pacman-contrib package."),
        Method::Orphans => ("/usr/bin/pacman", "Needs the pacman program, which was not found."),
        Method::JournalVacuum => ("/usr/bin/journalctl", "Needs journalctl (systemd), which was not found."),
        _ => return None,
    };
    if !have(tool) {
        Some(why)
    } else if !have(elevate::PKEXEC) {
        Some("Needs polkit (pkexec) to ask for your password, which was not found.")
    } else {
        None
    }
}

/// `have` says whether a program exists at an absolute path (the real file system in the app).
/// Measures everything and returns the rows plus what `execute` may later act on.
pub(crate) fn build_with(p: &Paths, cfg: &Config, runner: &dyn Runner, running: &[String], lock: &Path, have: &dyn Fn(&str) -> bool) -> (Vec<ItemPreview>, Vec<Stored>) {
    build_inner(p, cfg, runner, running, lock, have, false)
}

/// `leftovers_only`: measure just the rows of the Leftover tier (the hourly
/// "worth a look" number needs nothing else, and the optional caches can be big).
fn build_inner(p: &Paths, cfg: &Config, runner: &dyn Runner, running: &[String], lock: &Path, have: &dyn Fn(&str) -> bool, leftovers_only: bool) -> (Vec<ItemPreview>, Vec<Stored>) {
    let prot = protected_list(p, cfg);
    let locked = lock.exists();
    let mut items = Vec::new();
    let mut stored = Vec::new();
    for e in catalog(p, cfg) {
        if leftovers_only && e.tier != Tier::Leftover {
            continue;
        }
        let mut it = base_item(&e);
        let mut st = Stored::new(&it, e.busy_if_running);
        let busy = e.busy_if_running.iter().find(|n| running.iter().any(|r| r == **n)).map(|_| format!("Close {} first.", busy_name(e.id)));
        match &e.method {
            Method::RemoveContents { roots } => {
                let good: Vec<PathBuf> = roots.iter().filter(|r| guard::check_root(r, &base_for(p, r), &prot).is_ok()).cloned().collect();
                if good.is_empty() {
                    continue;
                }
                let (mut total, mut kids) = (0u64, Vec::new());
                for r in &good {
                    let m = guard::measure(r);
                    total = total.saturating_add(m.total);
                    kids.extend(m.children);
                }
                it.size = Some(total);
                it.details = details_from(p, kids);
                it.disabled_reason = busy;
                st.act = Act::Contents { roots: good };
            }
            Method::EmptyTrash => {
                let dir = trash_dir(p);
                let Some(argv) = trash_argv(runner).filter(|_| dir.is_dir()) else { continue };
                it.size = Some(trash_size(&dir));
                it.at_least = true;
                it.details = details_from(p, guard::measure(&dir.join("files")).children);
                it.commands = vec![join(&argv)];
                st.act = Act::Trash { argv, dir };
            }
            Method::PaccacheOld => {
                let a = run_text(runner, &["paccache", "-dk2"]).and_then(|(_, t)| parse::dry_run(&t));
                let b = run_text(runner, &["paccache", "-duk0"]).and_then(|(_, t)| parse::dry_run(&t));
                it.size = a.zip(b).map(|(a, b)| a.saved.saturating_add(b.saved));
                if let (Some(a), Some(b)) = (a, b) {
                    if a.count > 0 {
                        it.details.push(Detail { name: format!("Older versions of installed programs ({} files)", a.count), size: a.saved });
                    }
                    if b.count > 0 {
                        it.details.push(Detail { name: format!("Programs that are no longer installed ({} files)", b.count), size: b.saved });
                    }
                    if a.count == 0 && b.count == 0 {
                        it.disabled_reason = Some("Nothing to clean right now.".into());
                    }
                }
                it.commands = vec![join(&elevate::paccache_keep2()), join(&elevate::paccache_uninstalled())];
                it.prompts = 2;
                st.act = Act::PkgCache;
                if locked {
                    it.disabled_reason = Some("The package manager is busy right now.".into());
                }
            }
            Method::Orphans => {
                let list = run_text(runner, &["pacman", "-Qdtq"]);
                let names: Vec<String> = match &list {
                    Some((0 | 1, t)) => t.lines().map(str::trim).filter(|n| !n.is_empty() && elevate::remove_packages(&[n.to_string()]).is_ok()).map(String::from).collect(),
                    _ => vec![],
                };
                let mut sizes = std::collections::HashMap::new();
                if !names.is_empty() {
                    let mut argv = vec!["pacman".to_string(), "-Qi".to_string()];
                    argv.extend(names.iter().cloned());
                    if let Ok(o) = runner.run_c_locale(&argv) {
                        sizes = parse::installed_sizes(&String::from_utf8_lossy(&o.stdout));
                    }
                }
                let mut pairs: Vec<(String, Option<u64>)> = names.iter().map(|n| (n.clone(), sizes.get(n).copied())).collect();
                pairs.sort_by(|a, b| b.1.unwrap_or(0).cmp(&a.1.unwrap_or(0)).then_with(|| a.0.cmp(&b.0)));
                it.size = if list.is_none() || pairs.iter().any(|p| p.1.is_none()) { None } else { Some(pairs.iter().fold(0u64, |a, p| a.saturating_add(p.1.unwrap_or(0)))) };
                it.details = pairs.iter().map(|(n, s)| Detail { name: n.clone(), size: s.unwrap_or(0) }).collect();
                let ordered: Vec<String> = pairs.iter().map(|p| p.0.clone()).collect();
                if let Ok(argv) = elevate::remove_packages(&ordered) {
                    it.commands = vec![join(&argv)];
                }
                it.prompts = 1;
                if list.is_none() {
                    it.disabled_reason = Some("Lunaris could not read the list of unneeded packages.".into());
                } else if names.is_empty() {
                    it.disabled_reason = Some("Nothing to clean right now.".into());
                }
                if locked {
                    it.disabled_reason = Some("The package manager is busy right now.".into());
                }
                st.act = Act::Orphans { names: pairs.into_iter().map(|(n, s)| (n, s.unwrap_or(0))).collect() };
            }
            Method::JournalVacuum => {
                it.size = run_text(runner, &["journalctl", "--disk-usage"]).and_then(|(_, t)| parse::journal_usage(&t));
                it.upper_bound = true;
                it.commands = vec![join(&elevate::vacuum_journal())];
                it.prompts = 1;
                st.act = Act::Journal;
            }
            Method::None => continue,
        }
        if let Some(why) = missing_tool(&e.method, have) {
            it.disabled_reason = Some(why.into());
        }
        if it.disabled_reason.is_none() && it.tier == Tier::Leftover && it.size != Some(0) {
            it.ticked_by_default = true;
        }
        st.disabled = it.disabled_reason.clone();
        stored.push(st);
        items.push(it);
    }
    if !leftovers_only {
        let found = crate::gameleft::find(&crate::gameleft::steam_roots(&p.home), Path::new("/proc"));
        for (it, st) in games::rows(&found, false) {
            if let Act::Games { folders } = &st.act {
                // Held to the library's own shadercache or compatdata folder, and never a protected path.
                if folders.iter().any(|f| guard::check_root(&f.folder, &f.base, &prot).is_err()) {
                    continue;
                }
            }
            items.push(it);
            stored.push(st);
        }
    }
    for path in prot.iter().filter(|_| !leftovers_only) {
        if std::fs::symlink_metadata(path).is_err() {
            continue;
        }
        let id = format!("protected:{}", path.to_string_lossy());
        if items.iter().any(|i| i.id == id) {
            continue;
        }
        items.push(ItemPreview {
            id,
            label: format!("~/{}", show(p, path)),
            explain: "Kept safe: Lunaris never removes this.".into(),
            tier: Tier::Protected,
            size: None,
            upper_bound: false,
            at_least: false,
            details: vec![],
            commands: vec![],
            prompts: 0,
            disabled_reason: None,
            ticked_by_default: false,
        });
    }
    (items, stored)
}

/// What the leftovers use: ticked-by-default rows with a known size, except the
/// system log (its size is a ceiling, not a promise).
fn leftovers_sum(items: &[ItemPreview]) -> u64 {
    items.iter().filter(|i| i.tier == Tier::Leftover && i.disabled_reason.is_none() && !i.upper_bound).filter_map(|i| i.size).fold(0u64, u64::saturating_add)
}

/// Used by the "worth a look" line, without making a token.
pub fn leftovers_bytes(p: &Paths, cfg: &Config, runner: &dyn Runner) -> u64 {
    leftovers_sum(&build_inner(p, cfg, runner, &[], Path::new(PACMAN_LOCK), &|t| Path::new(t).exists(), true).0)
}

pub fn preview(p: &Paths, cfg: &Config, runner: &dyn Runner, running: &[String], store: &PreviewStore) -> Result<Preview, String> {
    preview_in(p, cfg, runner, running, store, Path::new(PACMAN_LOCK))
}

pub fn preview_in(p: &Paths, cfg: &Config, runner: &dyn Runner, running: &[String], store: &PreviewStore, lock: &Path) -> Result<Preview, String> {
    preview_with(p, cfg, runner, running, store, lock, &|t| Path::new(t).exists())
}

pub(crate) fn preview_with(p: &Paths, cfg: &Config, runner: &dyn Runner, running: &[String], store: &PreviewStore, lock: &Path, have: &dyn Fn(&str) -> bool) -> Result<Preview, String> {
    let (mut items, mut stored) = build_with(p, cfg, runner, running, lock, have);
    if store.game_open() {
        // A game session is open: its folders are looked at, not offered.
        for (it, st) in items.iter_mut().zip(stored.iter_mut()).filter(|(it, _)| it.id.starts_with(games::PREFIX)) {
            it.disabled_reason.get_or_insert_with(|| "A game is open right now. Try again when you have closed it.".to_string());
            it.ticked_by_default = false;
            st.disabled = it.disabled_reason.clone();
        }
    }
    store.leftovers_counter().store(leftovers_sum(&items), std::sync::atomic::Ordering::Relaxed);
    let token = store.put(stored).ok_or("Lunaris could not make a safe request code, so it will not clean anything.")?;
    Ok(Preview { token, items })
}

#[cfg(test)]
mod tests;
