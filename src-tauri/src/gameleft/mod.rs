//! Game leftovers: shader caches and Proton data folders that Steam keeps per game, found in every Steam
//! library Lunaris can see (read-only; the removal itself goes through the cleaner's own flow). A folder is
//! named after the game's Steam id, and each is classed as: the game is installed, the game is no longer
//! installed, a non-Steam shortcut, or an id Lunaris cannot place. Nothing here writes, and nothing
//! follows a symlink.

pub mod vdf;

use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use vdf::Vdf;

const MAX_MANIFESTS: usize = 5000;
const MAX_FILE: u64 = 4 * 1024 * 1024;
/// A folder walk stops after this many entries and says "at least".
pub const WALK_CAP: u64 = 200_000;
/// Steam's ids for non-Steam shortcuts are 32-bit numbers with the top bit set.
const SHORTCUT_FROM: u64 = 2_147_483_648;
const NAME_CHARS: usize = 60;

/// Steam's `StateFlags` bits that matter here.
const FLAG_RUNNING: u32 = 64;
/// update running, update paused, update started, uninstalling, backup running, reconfiguring, validating,
/// adding files, preallocating, downloading, staging, committing, update stopping
const FLAGS_BUSY: u32 = 256 | 512 | 1024 | 2048 | 4096 | 65_536 | 131_072 | 262_144 | 524_288 | 1_048_576 | 2_097_152 | 4_194_304 | 8_388_608;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Shader,
    Proton,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// The game is installed (a manifest holds it, or a library's own list does).
    Installed,
    /// A Steam id with no installed game behind it.
    Removed,
    /// A non-Steam shortcut that Steam's shortcut list still names.
    Shortcut,
    /// A non-Steam shortcut id Lunaris cannot match to a name.
    ShortcutUnknown,
    /// A folder name that is not a game id (or an id below 10, which no Steam game has): listed only.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Saves {
    pub files: u64,
    pub bytes: u64,
    pub at_least: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Leftover {
    pub appid: String,
    pub name: String,
    pub kind: Kind,
    pub state: State,
    pub folder: PathBuf,
    /// The library's `steamapps` folder the folder sits in: the only place removal is allowed to reach.
    pub base: PathBuf,
    pub size: u64,
    pub size_at_least: bool,
    pub saves: Option<Saves>,
    /// Why this folder must not be touched right now (the game is running or Steam is working on it).
    pub busy: Option<String>,
    /// The manifest file of the game, when it has one (read again before anything is removed).
    pub manifest: Option<PathBuf>,
    /// The `shadercache` or `compatdata` folder itself is a link (or was reached through one): listed only.
    pub linked: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub leftovers: Vec<Leftover>,
    pub libraries: usize,
    /// Libraries Steam lists whose drive is not mounted (absent from this list).
    pub libraries_missing: usize,
    /// A missing library gave no list of its games, so a game there would look uninstalled: nothing is ticked for the owner.
    pub unticked_because_missing: bool,
}

// ---- Steam roots and libraries ----

/// The places Steam keeps its files: the usual folder, the older link to it, and the Flatpak one.
pub fn steam_roots(home: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = [".local/share/Steam", ".steam/steam", ".var/app/com.valvesoftware.Steam/.local/share/Steam"].iter().map(|r| home.join(r)).collect();
    let mut seen = BTreeSet::new();
    v.retain(|p| std::fs::symlink_metadata(p).is_ok() && std::fs::canonicalize(p).is_ok_and(|c| seen.insert(c)));
    v.into_iter().filter_map(|p| std::fs::canonicalize(p).ok()).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Library {
    pub path: PathBuf,
    pub present: bool,
    /// `steamapps` is itself a link: the library is listed, never offered.
    pub linked: bool,
    /// The game ids the library's own entry lists (None when the file does not give a list).
    pub listed_apps: Option<Vec<String>>,
}

fn is_dir_nofollow(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

fn read_small(p: &Path) -> Option<Vec<u8>> {
    let md = std::fs::metadata(p).ok()?;
    (md.is_file() && md.len() <= MAX_FILE).then(|| std::fs::read(p).ok()).flatten()
}

/// Every library of the Steam folders given: each root's own, plus every folder `libraryfolders.vdf` lists.
/// A listed library whose `steamapps` folder is not there (an unmounted drive) is marked absent.
pub fn libraries(roots: &[PathBuf]) -> Vec<Library> {
    let mut out: Vec<Library> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut add = |out: &mut Vec<Library>, path: PathBuf, apps: Option<Vec<String>>| {
        let present = path.join("steamapps").is_dir();
        let linked = present && !is_dir_nofollow(&path.join("steamapps"));
        let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen.insert(key) {
            // The same library listed twice: keep a list of games if either entry has one.
            if let (Some(l), Some(a)) = (out.iter_mut().find(|l| l.path == path || std::fs::canonicalize(&l.path).ok() == std::fs::canonicalize(&path).ok()), apps) {
                l.listed_apps.get_or_insert_with(Vec::new).extend(a);
            }
            return;
        }
        out.push(Library { path: std::fs::canonicalize(&path).unwrap_or(path), present, linked, listed_apps: apps });
    };
    for root in roots {
        add(&mut out, root.clone(), None);
        let text = ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"].iter().find_map(|f| read_small(&root.join(f)));
        let Some(text) = text else { continue };
        let v = vdf::parse(&String::from_utf8_lossy(&text));
        let Some(folders) = v.get("libraryfolders") else { continue };
        for (_, entry) in folders.entries() {
            let (path, apps) = match entry {
                Vdf::Str(p) => (Some(p.as_str()), None),
                Vdf::Map(_) => (entry.get("path").and_then(Vdf::str), entry.get("apps").map(|a| a.entries().iter().map(|e| e.0.clone()).collect::<Vec<_>>())),
            };
            if let Some(p) = path.filter(|p| Path::new(p).is_absolute()) {
                add(&mut out, PathBuf::from(p), apps);
            }
        }
    }
    out
}

struct Manifest {
    appid: String,
    name: String,
    flags: u32,
    file: PathBuf,
}

fn clean_name(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(NAME_CHARS).collect()
}

fn manifests(lib: &Library) -> Vec<Manifest> {
    let dir = lib.path.join("steamapps");
    let Ok(rd) = std::fs::read_dir(&dir) else { return vec![] };
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("appmanifest_") && n.ends_with(".acf"))).collect();
    files.sort();
    files.truncate(MAX_MANIFESTS);
    files
        .into_iter()
        .filter_map(|f| {
            let v = vdf::parse(&String::from_utf8_lossy(&read_small(&f)?));
            let st = v.get("AppState")?;
            let appid = st.get("appid").and_then(Vdf::str)?.trim().to_string();
            (!appid.is_empty() && appid.bytes().all(|b| b.is_ascii_digit())).then(|| Manifest { appid, name: clean_name(st.get("name").and_then(Vdf::str).unwrap_or("")), flags: st.get("StateFlags").and_then(Vdf::str).and_then(|s| s.trim().parse().ok()).unwrap_or(0), file: f })
        })
        .collect()
}

/// What the Steam library calls one game, or a shortcut the owner added.
pub fn library_name(home: &Path, id: &str) -> Option<String> {
    let roots = steam_roots(home);
    if crate::games::summary::is_shortcut_number(id) {
        return roots.iter().find_map(|r| shortcut_names(r).remove(id)).map(|n| clean_name(&n)).filter(|n| !n.is_empty());
    }
    let file = format!("appmanifest_{id}.acf");
    libraries(&roots).iter().filter(|l| l.present).find_map(|l| {
        let v = vdf::parse(&String::from_utf8_lossy(&read_small(&l.path.join("steamapps").join(&file))?));
        Some(clean_name(v.get("AppState")?.get("name").and_then(Vdf::str)?)).filter(|n| !n.is_empty())
    })
}

/// How long a "is it in use" look at the running programs may take before it gives up.
pub const SCAN_BUDGET: Duration = Duration::from_secs(2);

/// Every numeric entry of the process folder, newest (highest) first.
fn pids_newest_first(proc_root: &Path) -> Vec<(u64, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(proc_root) else { return vec![] };
    let mut v: Vec<(u64, PathBuf)> = rd.flatten().filter_map(|e| Some((e.file_name().to_str()?.parse::<u64>().ok()?, e.path()))).collect();
    v.sort_by_key(|p| std::cmp::Reverse(p.0));
    v
}

/// The ids of the games running now: every `AppId=<n>` on a command line (Steam starts a game through a launcher
/// that names it). Reads every process, newest first. The flag is false when the time budget ran out first: the
/// set is then incomplete, and callers must treat that as "cannot tell", never as "not running".
pub fn running_appids(proc_root: &Path) -> (BTreeSet<String>, bool) {
    running_appids_within(proc_root, SCAN_BUDGET)
}

pub fn running_appids_within(proc_root: &Path, budget: Duration) -> (BTreeSet<String>, bool) {
    let mut out = BTreeSet::new();
    let start = Instant::now();
    for (_, dir) in pids_newest_first(proc_root) {
        if start.elapsed() >= budget {
            return (out, false);
        }
        let Ok(raw) = std::fs::read(dir.join("cmdline")) else { continue };
        for arg in raw.split(|b| *b == 0) {
            if let Some(id) = arg.strip_prefix(b"AppId=").filter(|d| !d.is_empty() && d.iter().all(u8::is_ascii_digit)) {
                out.insert(String::from_utf8_lossy(id).into_owned());
            }
        }
    }
    (out, true)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InUse {
    No,
    /// A program uses the folder (its name, when known).
    Yes(String),
    /// The look did not finish in time: treated as "in use".
    TimedOut,
}

fn env_values(raw: &[u8]) -> Vec<PathBuf> {
    raw.split(|b| *b == 0)
        .filter_map(|kv| kv.strip_prefix(b"STEAM_COMPAT_DATA_PATH=").or_else(|| kv.strip_prefix(b"WINEPREFIX=")))
        .filter(|v| !v.is_empty())
        .map(|v| PathBuf::from(String::from_utf8_lossy(v).into_owned()))
        .collect()
}

/// Removes `.` and `..` words without touching the disk.
fn lexical(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

/// Whether `v` (an environment value, a working folder, a program path) is inside the folder. Steam usually sets
/// these through a link (`~/.steam/steam/...`), so the value is resolved first. A value that cannot be resolved
/// is compared as written and in its plain form, and also counts when it ends in `steamapps/compatdata/<id>` with
/// the folder's own id.
fn points_into(v: &Path, folder: &Path, canon: &Path) -> bool {
    if let Ok(c) = std::fs::canonicalize(v) {
        return c.starts_with(canon) || c.starts_with(folder);
    }
    let plain = lexical(v);
    if plain.starts_with(folder) || plain.starts_with(canon) {
        return true;
    }
    let Some(id) = folder.file_name() else { return false };
    let parts: Vec<_> = plain.components().map(|c| c.as_os_str()).collect();
    parts.windows(3).any(|w| w[0] == "steamapps" && (w[1] == "compatdata" || w[1] == "shadercache") && w[2] == id)
}

/// Whether any program uses `folder`: its environment names the folder as the compat data or the Wine prefix,
/// or its working folder or program file is inside it. Processes this account cannot read are refused only when
/// their command line mentions the folder. Reads every process, newest first, and gives up after `budget`.
pub fn in_use(folder: &Path, proc_root: &Path, budget: Duration) -> InUse {
    let start = Instant::now();
    let canon = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let needle = folder.to_string_lossy().into_owned();
    // The name every other list uses, so the owner knows what to close.
    let name_of = |dir: &Path| {
        let names = crate::procs::Names::for_root(proc_root);
        let pid = dir.file_name().and_then(|n| n.to_str()?.parse().ok());
        pid.and_then(|p| names.of(&names.snapshot(proc_root), p)).or_else(|| Some(std::fs::read_to_string(dir.join("comm")).ok()?.trim().to_string())).unwrap_or_else(|| "A program".to_string())
    };
    for (_, dir) in pids_newest_first(proc_root) {
        if start.elapsed() >= budget {
            return InUse::TimedOut;
        }
        let mut readable = false;
        if let Ok(raw) = std::fs::read(dir.join("environ")) {
            readable = true;
            if env_values(&raw).iter().any(|v| points_into(v, folder, &canon)) {
                return InUse::Yes(name_of(&dir));
            }
        }
        for link in ["cwd", "exe"] {
            if let Ok(t) = std::fs::read_link(dir.join(link)) {
                readable = true;
                if points_into(&t, folder, &canon) {
                    return InUse::Yes(name_of(&dir));
                }
            }
        }
        if !readable {
            if let Ok(cmd) = std::fs::read(dir.join("cmdline")) {
                if String::from_utf8_lossy(&cmd).contains(&needle) {
                    return InUse::Yes(name_of(&dir));
                }
            }
        }
    }
    InUse::No
}

/// Whether the game with this id is installed in any library now (a manifest, or a library's own list), read fresh.
pub fn installed_anywhere(roots: &[PathBuf], appid: &str) -> bool {
    let libs = libraries(roots);
    libs.iter().any(|l| l.listed_apps.iter().flatten().any(|a| a == appid))
        || libs.iter().filter(|l| l.present).any(|l| is_file_nofollow(&l.path.join("steamapps").join(format!("appmanifest_{appid}.acf"))))
}

fn is_file_nofollow(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

fn shortcut_names(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(root.join("userdata")) else { return out };
    for e in rd.flatten().take(20) {
        if let Some(bytes) = read_small(&e.path().join("config/shortcuts.vdf")) {
            for (id, name) in vdf::shortcut_names(&bytes) {
                out.entry(id.to_string()).or_insert(name);
            }
        }
    }
    out
}

// ---- measuring ----

#[derive(Default)]
struct Walk {
    bytes: u64,
    entries: u64,
    at_least: bool,
}

/// Sizes a folder by what is allocated on disk; reads metadata only, never follows a link, stops after `WALK_CAP` entries.
fn size_of(root: &Path) -> Walk {
    size_capped(root, WALK_CAP)
}

fn size_capped(root: &Path, cap: u64) -> Walk {
    use std::os::unix::fs::MetadataExt;
    let mut w = Walk::default();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            if w.entries >= cap {
                w.at_least = true;
                return w;
            }
            w.entries += 1;
            let Ok(md) = std::fs::symlink_metadata(e.path()) else { continue };
            w.bytes = w.bytes.saturating_add(md.blocks().saturating_mul(512));
            if md.is_dir() {
                stack.push(e.path());
            }
        }
    }
    w
}

/// Wine's own housekeeping inside a user's folder: not the game's.
fn skeleton(rel_lower: &str) -> bool {
    const IGNORED_FROM: [&str; 4] = ["appdata/local/temp/", "appdata/local/microsoft/", "appdata/roaming/microsoft/", "appdata/local/wine/"];
    rel_lower.rsplit('/').next() == Some("desktop.ini") || IGNORED_FROM.iter().any(|p| rel_lower.starts_with(p))
}

/// What Windows itself or an installer puts under `ProgramData`: not the game's.
fn program_data_skeleton(rel_lower: &str) -> bool {
    ["microsoft/", "package cache/", "packages/"].iter().any(|p| rel_lower.starts_with(p))
}

/// Top-level folders of a fresh `drive_c`.
const DEFAULT_DRIVE_C: [&str; 5] = ["windows", "program files", "program files (x86)", "programdata", "users"];

/// Counts regular files below `root` that `skip` (given the lowercase path relative to `root`) does not exclude.
/// Links are neither followed nor counted. Returns true when the entry cap was reached.
fn count_files(root: &Path, skip: &dyn Fn(&str) -> bool, s: &mut Saves, seen: &mut u64) -> bool {
    use std::os::unix::fs::MetadataExt;
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, rel)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            if *seen >= WALK_CAP {
                s.at_least = true;
                return true;
            }
            *seen += 1;
            let Ok(md) = std::fs::symlink_metadata(e.path()) else { continue };
            let rel_here = format!("{rel}{}", e.file_name().to_string_lossy().to_lowercase());
            if md.is_dir() {
                stack.push((e.path(), format!("{rel_here}/")));
            } else if md.is_file() && !skip(&rel_here) {
                s.files += 1;
                s.bytes = s.bytes.saturating_add(md.blocks().saturating_mul(512));
            }
        }
    }
    false
}

/// Regular files that look like something a game saved or set, in a Proton prefix: below `pfx/drive_c/users/*/`
/// beyond Wine's skeleton, below `pfx/drive_c/ProgramData` beyond Windows' and installers' own, and anywhere in a
/// top-level folder of `drive_c` that a fresh prefix does not have. Symlinks are neither followed nor counted.
/// None when there is nothing. (A note for the owner only; Proton folders are never ticked either way.)
pub fn saves_in(prefix: &Path) -> Option<Saves> {
    let c = prefix.join("pfx/drive_c");
    let mut s = Saves { files: 0, bytes: 0, at_least: false };
    let mut seen = 0u64;
    let mut capped = false;
    if let Ok(rd) = std::fs::read_dir(c.join("users")) {
        for user in rd.flatten().filter(|u| is_dir_nofollow(&u.path())) {
            capped = capped || count_files(&user.path(), &skeleton, &mut s, &mut seen);
        }
    }
    if let Ok(rd) = std::fs::read_dir(&c) {
        for e in rd.flatten().filter(|e| is_dir_nofollow(&e.path())) {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if capped {
                break;
            }
            if name == "programdata" {
                capped = count_files(&e.path(), &program_data_skeleton, &mut s, &mut seen);
            } else if !DEFAULT_DRIVE_C.contains(&name.as_str()) {
                capped = count_files(&e.path(), &|_| false, &mut s, &mut seen);
            }
        }
    }
    (s.files > 0).then_some(s)
}

// ---- finding ----

/// Everything found under the Steam folders given. `proc_root` is where the running programs are read (`/proc`).
pub fn find(roots: &[PathBuf], proc_root: &Path) -> Found {
    let libs = libraries(roots);
    let mut found = Found { libraries: libs.iter().filter(|l| l.present).count(), ..Default::default() };
    found.libraries_missing = libs.iter().filter(|l| !l.present).count();
    found.unticked_because_missing = libs.iter().any(|l| !l.present && l.listed_apps.is_none());
    let mut manifest_of: BTreeMap<String, Manifest> = BTreeMap::new();
    for lib in libs.iter().filter(|l| l.present) {
        for m in manifests(lib) {
            manifest_of.entry(m.appid.clone()).or_insert(m);
        }
    }
    let listed: BTreeSet<String> = libs.iter().flat_map(|l| l.listed_apps.iter().flatten().cloned()).collect();
    let mut shortcuts: BTreeMap<String, String> = BTreeMap::new();
    for r in roots {
        for (k, v) in shortcut_names(r) {
            shortcuts.entry(k).or_insert(v);
        }
    }
    let (running, scan_complete) = running_appids(proc_root);
    let mut seen_folders = BTreeSet::new();
    for lib in libs.iter().filter(|l| l.present) {
        for (sub, kind) in [("shadercache", Kind::Shader), ("compatdata", Kind::Proton)] {
            let base = lib.path.join("steamapps").join(sub);
            let linked = lib.linked || std::fs::symlink_metadata(&base).is_ok_and(|m| m.file_type().is_symlink());
            let Ok(rd) = std::fs::read_dir(&base) else { continue };
            let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| is_dir_nofollow(p)).collect();
            dirs.sort();
            for folder in dirs {
                let Some(id) = folder.file_name().and_then(|n| n.to_str()).map(String::from) else { continue };
                if !seen_folders.insert(std::fs::canonicalize(&folder).unwrap_or_else(|_| folder.clone())) {
                    continue;
                }
                // No Steam game has an id below 10 (compatdata/0 is some other tool's prefix).
                let numeric = !id.is_empty() && id.len() <= 10 && id.bytes().all(|b| b.is_ascii_digit()) && id.parse::<u64>().is_ok_and(|n| n >= 10);
                let manifest = manifest_of.get(&id);
                let (state, name) = if let Some(m) = manifest {
                    (State::Installed, if m.name.is_empty() { format!("Game number {id}") } else { m.name.clone() })
                } else if !numeric {
                    (State::Unknown, format!("Folder \"{}\"", clean_name(&id)))
                } else if listed.contains(&id) {
                    (State::Installed, format!("Game number {id}"))
                } else if id.parse::<u64>().is_ok_and(|n| n >= SHORTCUT_FROM) {
                    match shortcuts.get(&id) {
                        Some(n) => (State::Shortcut, clean_name(n)),
                        None => (State::ShortcutUnknown, "A non-Steam game shortcut".to_string()),
                    }
                } else {
                    (State::Removed, format!("Game number {id}"))
                };
                let busy = match manifest {
                    Some(m) if m.flags & FLAG_RUNNING != 0 => Some(format!("{name} is running.")),
                    Some(m) if m.flags & FLAGS_BUSY != 0 => Some("Steam is working on this game right now.".to_string()),
                    _ if running.contains(&id) => Some(format!("{name} is running.")),
                    _ if !scan_complete => Some("Lunaris could not finish checking which games are running.".to_string()),
                    _ => None,
                };
                let w = size_of(&folder);
                let saves = (kind == Kind::Proton && !matches!(state, State::Installed | State::Shortcut)).then(|| saves_in(&folder)).flatten();
                found.leftovers.push(Leftover { appid: id, name, kind, state, folder, base: base.clone(), linked, size: w.bytes, size_at_least: w.at_least, saves, busy, manifest: manifest.map(|m| m.file.clone()) });
            }
        }
    }
    found.leftovers.sort_by(|a, b| a.name.cmp(&b.name).then(a.appid.cmp(&b.appid)).then((a.kind as u8).cmp(&(b.kind as u8))));
    found
}

/// Whether a manifest (read again just before removal) says the game is running or Steam is busy with it.
pub fn manifest_busy(manifest: &Path) -> bool {
    let Some(bytes) = read_small(manifest) else { return false };
    let v = vdf::parse(&String::from_utf8_lossy(&bytes));
    let flags: u32 = v.get("AppState").and_then(|s| s.get("StateFlags")).and_then(Vdf::str).and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    flags & (FLAG_RUNNING | FLAGS_BUSY) != 0
}

#[cfg(test)]
mod tests;
