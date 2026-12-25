//! Clean up (spec 7.5). `preview` measures what could go and hands back a
//! token; `execute` takes only that token plus the owner's ticks and acts on
//! what the backend stored at preview time. Nothing here builds a `pkexec`
//! command line (that is `elevate`), and nothing is removed except through
//! `guard`.

pub(crate) mod catalog;
mod contents;
mod exec;
pub(crate) mod games;
pub mod guard;
mod held;
mod orphans;
mod parse;
mod store;
mod trashtool;

pub use catalog::{busy_name, catalog, protected_list, CatalogEntry, Method, Tier};
pub use exec::{describe, execute, execute_in, Described};
pub use held::{known as known_snapshots, Held, Known as KnownSnapshots};
pub use orphans::Kept;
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
    /// What stands for it when it is unticked, where that is not the name (the Flatpak parts only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Small print under the name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Detail {
    pub fn new(name: String, size: u64) -> Detail {
        Detail { name, size, key: None, note: None }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ItemPreview {
    pub id: String,
    pub label: String,
    pub explain: String,
    pub tier: Tier,
    pub size: Option<u64>,
    /// The size is the most that could go (the system log, a very full trash).
    pub upper_bound: bool,
    /// The size is a floor: at least this much goes (a game folder that is too big to measure to the end).
    pub at_least: bool,
    /// It goes to the trash: no space comes back before that is emptied.
    pub to_trash: bool,
    /// Whether snapshots still hold what goes, so that no space comes back yet.
    pub held: Held,
    pub details: Vec<Detail>,
    /// Packages or Flatpak parts of the list that stay, each with the reason (these two rows only).
    pub kept: Vec<Kept>,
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
    /// What was unticked in a list: package names, or the references of Flatpak parts.
    #[serde(default)]
    pub exclude: Vec<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ItemResult {
    pub id: String,
    pub ok: bool,
    pub skipped: bool,
    /// What was removed for good. The space is back only when `held` says so.
    pub freed: u64,
    pub held: Held,
    /// What went to the trash: nothing is free before that is emptied.
    pub trashed: u64,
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

pub(crate) fn trash_size(dirs: &[PathBuf]) -> u64 {
    dirs.iter().flat_map(|d| [d.join("files"), d.join("info")]).fold(0u64, |a, d| a.saturating_add(guard::measure(&d).total))
}

/// Where a trash folder really is. `Ok(None)`: it is not there, or this person may not go there (nor may the trash
/// tool, which runs as the same person). `Err`: it is there, but where it leads cannot be found out.
fn real_place(dir: &Path) -> Result<Option<PathBuf>, ()> {
    use std::io::ErrorKind::{NotADirectory, NotFound, PermissionDenied};
    match std::fs::symlink_metadata(dir) {
        Err(e) if matches!(e.kind(), NotFound | NotADirectory | PermissionDenied) => Ok(None),
        Err(_) => Err(()),
        Ok(_) => std::fs::canonicalize(dir).map(Some).map_err(|_| ()),
    }
}

/// "/mnt/nas, /mnt/ssh and 2 more"; empty when there are none.
fn drives_named(far: &[PathBuf]) -> String {
    let mut v: Vec<String> = far.iter().take(3).map(|p| p.to_string_lossy().into_owned()).collect();
    if far.len() > 3 {
        v.push(format!("{} more", far.len() - 3));
    }
    let Some(last) = v.pop() else { return String::new() };
    if v.is_empty() { last } else { format!("{} and {last}", v.join(", ")) }
}

/// The drives Lunaris does not look into, for a tool that empties only the folders it is given.
fn left_sentence(far: &[PathBuf]) -> String {
    match drives_named(far).as_str() {
        "" => String::new(),
        names => format!(" A trash on {names} is left as it is."),
    }
}

/// The drives whose trash the tool is not handed, since they keep no owners and anybody may write there.
fn open_sentence(left: &[PathBuf]) -> String {
    match drives_named(&left.iter().map(|d| trashtool::drive_of(d).to_path_buf()).collect::<Vec<_>>()).as_str() {
        "" => String::new(),
        names => format!(" The trash on {names} is left as it is, because other people could change what is in it."),
    }
}

/// One of these trash folders is a link: said in place of a size, since the tools would delete what it leads to.
fn trash_link(dirs: &[PathBuf]) -> Option<String> {
    contents::link_in(dirs).map(|l| format!("{} is a link to another place, so Lunaris will not empty the trash: what is there would be deleted. You can empty it in your file manager.", l.display()))
}

const CANNOT_TELL_WHAT: &str = "Lunaris could not look at everything in the trash, so it cannot tell what would go. You can empty it in your file manager.";

/// Why the trash folders `dirs` may not be emptied: the tools leave nothing out, so one AI model file in any trash
/// keeps them all.
fn trash_refused(at: &store::TrashPlaces, dirs: &[PathBuf]) -> Option<String> {
    use crate::scan::models::{models_in, Models};
    if at.unread {
        return Some("Lunaris could not read the list of drives, so it cannot tell what else would be emptied. You can empty the trash in your file manager.".into());
    }
    if let Some(why) = trash_link(&at.look).or_else(|| trash_link(dirs)) {
        return Some(why);
    }
    let (mut seen, mut real): (Vec<Models>, Vec<PathBuf>) = (Vec::new(), Vec::new());
    for d in at.look.iter().chain(dirs).flat_map(|d| [d.clone(), d.join("files")]) {
        match real_place(&d) {
            Ok(Some(r)) if real.iter().any(|done| r.starts_with(done)) => {}
            Ok(Some(r)) => {
                seen.push(models_in(&r));
                real.push(r);
            }
            Ok(None) => {}
            Err(()) => seen.push(Models::CannotTell),
        }
    }
    if seen.contains(&Models::Some) {
        return Some("The trash holds AI model files, so Lunaris will not empty it. Take them out first, or empty it in your file manager.".into());
    }
    if seen.contains(&Models::CannotTell) {
        return Some("Lunaris could not look at everything in the trash, so it cannot tell whether AI model files are in there. You can empty it in your file manager.".into());
    }
    None
}

const OTHERS_FLATPAK: &str = " Somebody else on this PC may have apps of their own that use some of these; Lunaris cannot see that.";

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
    let mut v: Vec<Detail> = children.into_iter().take(MAX_DETAILS).map(|(path, size)| Detail::new(show(p, &path), size)).collect();
    if more > 0 {
        v.push(Detail::new(format!("… and {more} more"), rest));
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
        to_trash: false,
        held: Held::No,
        details: vec![],
        kept: vec![],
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

/// How much to look at.
#[derive(Clone, Copy)]
enum Look<'a> {
    /// Just the rows of the Leftover tier (the hourly "worth a look" number needs nothing else, and the
    /// optional caches can be big).
    Leftovers,
    Everything(&'a store::Hooks),
}

/// `have` says whether a program exists at an absolute path (the real file system in the app).
/// Measures and returns the rows plus what `execute` may later act on.
fn build(p: &Paths, cfg: &Config, runner: &dyn Runner, running: &[String], lock: &Path, have: &dyn Fn(&str) -> bool, look: Look) -> (Vec<ItemPreview>, Vec<Stored>) {
    let prot = protected_list(p, cfg);
    let locked = lock.exists();
    let mut items = Vec::new();
    let mut stored = Vec::new();
    for e in catalog(p, cfg) {
        if matches!(look, Look::Leftovers) && e.tier != Tier::Leftover {
            continue;
        }
        let mut it = base_item(&e);
        let mut st = Stored::new(&it, e.busy_if_running);
        let busy = e.busy_if_running.iter().find(|n| running.iter().any(|r| r == **n)).map(|_| format!("Close {} first.", busy_name(e.id)));
        match &e.method {
            Method::RemoveContents { roots } => {
                // A folder that holds an AI model file is shown with the reason, and the row cannot be ticked.
                let mut models = None;
                let good: Vec<PathBuf> = roots
                    .iter()
                    .filter(|r| match guard::check_root(r, &base_for(p, r), &prot) {
                        Err(e @ guard::GuardError::HoldsModels) => {
                            models = Some(e.plain().to_string());
                            true
                        }
                        other => other.is_ok(),
                    })
                    .cloned()
                    .collect();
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
                it.disabled_reason = models.or(busy);
                st.act = Act::Contents { roots: good };
            }
            Method::EmptyTrash => {
                let Look::Everything(hooks) = look else { continue };
                let places = (hooks.trashes)(p);
                if !places.look.iter().any(|d| d.is_dir()) {
                    continue;
                }
                let linked = trash_link(&places.look);
                match trashtool::find(runner, &trash_dir(p), &places) {
                    _ if linked.is_some() => it.disabled_reason = linked,
                    Ok(t) => {
                        // Remembered before it is measured: what comes in between is shown but not agreed to.
                        match (trash_refused(&places, &t.dirs), contents::contents(&t.dirs)) {
                            (None, Some(shown)) => st.act = Act::Trash { tool: t.clone(), shown: shown.into() },
                            (why, _) => it.disabled_reason = why.or_else(|| Some(CANNOT_TELL_WHAT.into())),
                        }
                        it.size = Some(trash_size(&t.dirs));
                        it.upper_bound = t.at_most;
                        it.details = details_from(p, t.dirs.iter().flat_map(|d| guard::measure(&d.join("files")).children).collect());
                        it.commands = t.runs().iter().map(|a| join(a)).collect();
                        if !t.gio {
                            it.explain.push_str(&left_sentence(&places.far));
                            it.explain.push_str(&open_sentence(&t.left));
                        }
                    }
                    Err(_) if trash_size(&places.look) == 0 => continue,
                    Err(why) => {
                        it.size = Some(trash_size(&places.look));
                        it.details = details_from(p, places.look.iter().flat_map(|d| guard::measure(&d.join("files")).children).collect());
                        it.disabled_reason = Some(why);
                    }
                }
            }
            Method::PaccacheOld => {
                let a = run_text(runner, &["paccache", "-dk2"]).and_then(|(_, t)| parse::dry_run(&t));
                let b = run_text(runner, &["paccache", "-duk0"]).and_then(|(_, t)| parse::dry_run(&t));
                // The first list also has old versions of programs that are gone, and the second has every version of those.
                let both = match (a, b) {
                    (Some(a), Some(b)) if a.count > 0 && b.count > 0 => run_text(runner, &["paccache", "-duk2"]).and_then(|(_, t)| parse::dry_run(&t)),
                    _ => Some(parse::DryRun { count: 0, saved: 0 }),
                };
                let a = a.zip(both).map(|(a, x)| parse::DryRun { count: a.count.saturating_sub(x.count), saved: a.saved.saturating_sub(x.saved) });
                it.size = a.zip(b).map(|(a, b)| a.saved.saturating_add(b.saved));
                if let (Some(a), Some(b)) = (a, b) {
                    if a.count > 0 {
                        it.details.push(Detail::new(format!("Older versions of installed programs ({} files)", a.count), a.saved));
                    }
                    if b.count > 0 {
                        it.details.push(Detail::new(format!("Programs that are no longer installed ({} files)", b.count), b.saved));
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
                let Look::Everything(hooks) = look else { continue };
                let list = orphans::listed(runner);
                let sorted = match &list {
                    Some(names) if !names.is_empty() => {
                        let (env, running) = (hooks.packages)(p);
                        orphans::sort_out(names.clone(), &crate::apps::remove::Facts::read(&env, &running))
                    }
                    _ => Ok((vec![], vec![])),
                };
                let (names, trouble) = match sorted {
                    Ok((go, kept)) => {
                        it.kept = kept;
                        (go, None)
                    }
                    Err(why) => (vec![], Some(why)),
                };
                let mut sizes = std::collections::HashMap::new();
                if !names.is_empty() {
                    st.installed_last = held::installed_last(&(hooks.packages)(p).0.pacman_db, &names);
                    let mut argv = vec!["pacman".to_string(), "-Qi".to_string()];
                    argv.extend(names.iter().cloned());
                    if let Ok(o) = runner.run_c_locale(&argv) {
                        sizes = parse::installed_sizes(&String::from_utf8_lossy(&o.stdout));
                    }
                }
                let mut pairs: Vec<(String, Option<u64>)> = names.iter().map(|n| (n.clone(), sizes.get(n).copied())).collect();
                pairs.sort_by(|a, b| b.1.unwrap_or(0).cmp(&a.1.unwrap_or(0)).then_with(|| a.0.cmp(&b.0)));
                it.size = if list.is_none() || pairs.iter().any(|p| p.1.is_none()) { None } else { Some(pairs.iter().fold(0u64, |a, p| a.saturating_add(p.1.unwrap_or(0)))) };
                it.details = pairs.iter().map(|(n, s)| Detail::new(n.clone(), s.unwrap_or(0))).collect();
                let ordered: Vec<String> = pairs.iter().map(|p| p.0.clone()).collect();
                if let Ok(argv) = elevate::pacman_remove_exact(&ordered) {
                    it.commands = vec![join(&argv)];
                }
                it.prompts = 1;
                if list.is_none() {
                    it.disabled_reason = Some("Lunaris could not read the list of unneeded packages.".into());
                } else if trouble.is_some() {
                    it.disabled_reason = trouble;
                } else if names.is_empty() {
                    it.disabled_reason = Some("Nothing to clean right now.".into());
                }
                if locked {
                    it.disabled_reason = Some("The package manager is busy right now.".into());
                }
                st.act = Act::Orphans { names: pairs.into_iter().map(|(n, s)| (n, s.unwrap_or(0))).collect() };
            }
            Method::FlatpakParts => {
                let Look::Everything(hooks) = look else { continue };
                let parts = match crate::flatparts::read(runner, &hooks.root, unsafe { libc::getuid() }) {
                    crate::flatparts::Listing::Absent => continue,
                    crate::flatparts::Listing::Unread(why) => {
                        it.disabled_reason = Some(why);
                        vec![]
                    }
                    crate::flatparts::Listing::Parts(l) => {
                        it.kept = l.kept;
                        // Parts share files with each other and with ones that stay: the sum is the most that can come back.
                        it.size = Some(l.go.iter().fold(0u64, |a, p| a.saturating_add(p.size)));
                        it.upper_bound = true;
                        if l.others {
                            it.explain.push_str(OTHERS_FLATPAK);
                        }
                        if l.busy {
                            it.disabled_reason = Some(crate::flatparts::BUSY.into());
                        } else if l.go.is_empty() {
                            it.disabled_reason = Some("Nothing to clean right now.".into());
                        }
                        l.go
                    }
                };
                it.details = parts.iter().map(|p| Detail { name: p.name(), size: p.size, key: Some(p.reference_key()), note: Some(p.technical()) }).collect();
                it.commands = crate::flatparts::uninstall_argvs(&parts).iter().map(|a| join(a)).collect();
                st.act = Act::FlatpakParts { parts };
            }
            Method::JournalVacuum => {
                it.size = exec::journal_bytes(runner);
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
    if matches!(look, Look::Everything(_)) {
        let found = crate::gameleft::find(&crate::gameleft::steam_roots(&p.home), Path::new("/proc"));
        for (mut it, mut st) in games::rows(&found, false) {
            if let Act::Games { folders } = &st.act {
                // Held to the library's own shadercache or compatdata folder, and never a protected path.
                match folders.iter().find_map(|f| guard::check_root(&f.folder, &f.base, &prot).err()) {
                    None => {}
                    Some(guard::GuardError::HoldsModels) => {
                        it.disabled_reason = Some("This folder holds AI model files, so Lunaris only lists it.".into());
                        it.ticked_by_default = false;
                        st.disabled = it.disabled_reason.clone();
                    }
                    Some(_) => continue,
                }
            }
            items.push(it);
            stored.push(st);
        }
    }
    for path in prot.iter().filter(|_| matches!(look, Look::Everything(_))) {
        if std::fs::symlink_metadata(path).is_err() {
            continue;
        }
        let id = format!("protected:{}", path.to_string_lossy());
        if items.iter().any(|i| i.id == id) {
            continue;
        }
        items.push(ItemPreview {
            id,
            label: crate::paths::tilde(path, &p.home),
            explain: "Kept safe: Lunaris never removes this.".into(),
            tier: Tier::Protected,
            size: None,
            upper_bound: false,
            at_least: false,
            to_trash: false,
            held: Held::No,
            details: vec![],
            kept: vec![],
            commands: vec![],
            prompts: 0,
            disabled_reason: None,
            ticked_by_default: false,
        });
    }
    (items, stored)
}

/// What is safe to clear: the rows ticked by default with a known size, except the
/// system log (its size is a ceiling, not a promise).
fn leftovers_sum(items: &[ItemPreview]) -> u64 {
    items.iter().filter(|i| i.ticked_by_default && !i.upper_bound).filter_map(|i| i.size).fold(0u64, u64::saturating_add)
}

/// Used by the "worth a look" line, without making a token.
pub fn leftovers_bytes(p: &Paths, cfg: &Config, runner: &dyn Runner) -> u64 {
    leftovers_sum(&build(p, cfg, runner, &[], Path::new(PACMAN_LOCK), &|t| Path::new(t).exists(), Look::Leftovers).0)
}

pub fn preview(p: &Paths, cfg: &Config, runner: &dyn Runner, running: &[String], store: &PreviewStore) -> Result<Preview, String> {
    preview_in(p, cfg, runner, running, store, Path::new(PACMAN_LOCK))
}

pub fn preview_in(p: &Paths, cfg: &Config, runner: &dyn Runner, running: &[String], store: &PreviewStore, lock: &Path) -> Result<Preview, String> {
    preview_with(p, cfg, runner, running, store, lock, &|t| Path::new(t).exists())
}

pub(crate) fn preview_with(p: &Paths, cfg: &Config, runner: &dyn Runner, running: &[String], store: &PreviewStore, lock: &Path, have: &dyn Fn(&str) -> bool) -> Result<Preview, String> {
    let (mut items, mut stored) = build(p, cfg, runner, running, lock, have, Look::Everything(store.hooks()));
    if store.game_open() {
        // A game session is open: its folders are looked at, not offered.
        for (it, st) in items.iter_mut().zip(stored.iter_mut()).filter(|(it, _)| it.id.starts_with(games::PREFIX)) {
            it.disabled_reason.get_or_insert_with(|| "A game is open right now. Try again when you have closed it.".to_string());
            it.ticked_by_default = false;
            st.disabled = it.disabled_reason.clone();
        }
    }
    let kept = (store.hooks().snapshots)(runner, store.snapshots().as_ref());
    for (it, st) in items.iter_mut().filter(|i| i.tier != Tier::Protected).filter_map(|i| stored.iter().find(|s| s.id == i.id).map(|s| (i, s))) {
        it.held = held::held(&st.act, st.installed_last, kept.as_deref());
    }
    store.leftovers_counter().store(leftovers_sum(&items), std::sync::atomic::Ordering::Relaxed);
    let token = store.put(stored).ok_or("Lunaris could not make a safe request code, so it will not clean anything.")?;
    Ok(Preview { token, items })
}

#[cfg(test)]
mod tests;
