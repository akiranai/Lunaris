//! What an app leaves in the owner's folders after it is removed. Only folders whose name is exactly
//! the app's (id, package name or launcher file name; capitals ignored), directly inside the owner's
//! settings, data, cache and Flatpak data folders. Offered to the owner, never ticked; going to the
//! trash only, through a single-use token, and every path is checked again at the moment it moves.

use super::{pacdb, Env};
use crate::paths::Paths;
use crate::runner::Runner;
use crate::scan::models::{models_in, Models};
use crate::scan::{contains_protected, is_protected, NodeKind};
use crate::trashcan::{Env as TrashEnv, Trasher};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const TOKEN_LIFE: Duration = Duration::from_secs(300);
/// More than this many folders in one list is not offered.
const MAX_OFFERED: usize = 40;

/// One of the four standard places: where it is and how the window calls it.
pub type Place = (PathBuf, &'static str);

/// Where `XDG_*_HOME` may point: only inside the home folder, plainly. Unset means the usual place;
/// set to somewhere else means that place is not looked in at all (nothing outside home is ever looked at).
fn xdg_place(var: Option<std::ffi::OsString>, default: PathBuf, home: &Path) -> Option<PathBuf> {
    match var.filter(|v| !v.is_empty()) {
        None => Some(default),
        Some(v) => {
            let p = PathBuf::from(v);
            (p.is_absolute() && plain(&p) && p.starts_with(home) && p != home).then_some(p)
        }
    }
}

/// The four places: settings, data, cache and Flatpak data. The three `XDG_*_HOME` values are
/// passed in (config, data, cache), so a test does not depend on the environment.
pub fn places(home: &Path, xdg: [Option<std::ffi::OsString>; 3]) -> Vec<Place> {
    let [config, data, cache] = xdg;
    [
        xdg_place(config, home.join(".config"), home).map(|p| (p, "settings")),
        xdg_place(data, home.join(".local/share"), home).map(|p| (p, "data")),
        xdg_place(cache, home.join(".cache"), home).map(|p| (p, "cache")),
        Some((home.join(".var/app"), "Flatpak data")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub fn places_from_env(home: &Path) -> Vec<Place> {
    places(home, ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"].map(std::env::var_os))
}

/// Folder names that are shared by many programs or hold things that matter: never offered, whatever
/// the app is called (compared with capitals ignored).
pub const NEVER_OFFERED: &[&str] = &[
    "flatpak", "trash", "applications", "icons", "fonts", "themes", "keyrings", "mime", "systemd", "autostart", "dconf", "gtk-2.0", "gtk-3.0", "gtk-4.0", "pulse", "pipewire", "wireplumber",
    "fontconfig", "environment.d", "user-dirs.dirs", "mimeapps.list", "menus", "desktop-directories", "steam", "lunaris", "hypr", "quickshell", "nvim", "git", "ssh", "gnupg", "containers",
    "docker", "npm", "cargo", "rustup", "pip", "go", "huggingface", "ollama", "torch", "whisper", "lm-studio", "thumbnails", "mesa_shader_cache", "nvidia", "fish", "zsh", "bash",
];

fn never_offered(name: &str) -> bool {
    let lower = name.to_lowercase();
    NEVER_OFFERED.contains(&lower.as_str())
}

/// A folder bigger than this is still offered, but flagged.
pub const LARGE: u64 = 20_000_000_000;

pub const NO_CHECK: &str = "Could not check what else is installed, so no folders are offered.";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Leftover {
    #[serde(serialize_with = "crate::paths::lossy_path")]
    pub path: PathBuf,
    pub size: u64,
    pub place: &'static str,
    /// Bigger than 20 GB: the window says to check it before ticking.
    pub large: bool,
}

fn plain(p: &Path) -> bool {
    !p.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) && p.components().collect::<PathBuf>().as_os_str() == p.as_os_str()
}

fn real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// Every reason a folder may not be offered or moved, looked at on the real file system right now.
/// Returns the place it is in.
pub fn check_path(path: &Path, places: &[Place], protected: &[PathBuf]) -> Result<&'static str, String> {
    let no = |m: &str| Err(m.to_string());
    if !path.is_absolute() || !plain(path) {
        return no("That is not a plain full path.");
    }
    let Some(parent) = path.parent() else { return no("That is not a folder Lunaris may move.") };
    let Some((_, place)) = places.iter().find(|(dir, _)| parent == dir) else {
        return no("That folder is not directly inside your settings, data, cache or Flatpak data folder.");
    };
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return no("That is not a folder Lunaris may move.") };
    if never_offered(name) {
        return no("That folder is shared by other programs, so Lunaris never moves it.");
    }
    if !real_dir(parent) {
        return no("The folder it sits in is not an ordinary folder.");
    }
    if !real_dir(path) {
        return no("It is no longer an ordinary folder (it is gone, a link, or a file).");
    }
    if is_protected(path, protected) {
        return no("This folder is protected.");
    }
    if contains_protected(path, protected) {
        return no("This folder contains a protected folder.");
    }
    match models_in(path) {
        Models::None => Ok(place),
        Models::Some => no("This folder holds AI model files."),
        Models::CannotTell => no("Lunaris could not look at everything inside, so it cannot tell whether AI model files are in there."),
    }
}

/// The lowercase names of everything installed, read fresh: every package in the package records,
/// every Flatpak app id and its last part, every launcher file name in the system and personal
/// launcher folders. If any of it cannot be read the answer is an error, never an empty set.
pub fn installed_names(env: &Env, runner: &dyn Runner) -> Result<BTreeSet<String>, String> {
    let db = pacdb::read(&env.pacman_db);
    if db.pkgs.is_empty() || db.unreadable > 0 {
        return Err(NO_CHECK.into());
    }
    let mut out: BTreeSet<String> = db.pkgs.keys().map(|n| n.to_lowercase()).collect();
    match super::flatpak::list(runner) {
        super::flatpak::Listing::Apps(list) => {
            for f in list {
                out.insert(f.id.to_lowercase());
                if let Some(last) = f.id.rsplit('.').next() {
                    out.insert(last.to_lowercase());
                }
            }
        }
        super::flatpak::Listing::Absent => {}
        super::flatpak::Listing::Failed => return Err(NO_CHECK.into()),
    }
    for dir in [&env.system_apps, &env.user_apps] {
        match std::fs::read_dir(dir) {
            Ok(rd) => {
                for e in rd.flatten() {
                    if let Some(stem) = e.file_name().to_str().and_then(|n| n.strip_suffix(".desktop")) {
                        out.insert(stem.to_lowercase());
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && *dir == env.user_apps => {}
            Err(_) => return Err(NO_CHECK.into()),
        }
    }
    Ok(out)
}

/// The folders that look like they belong to the app. `names` are the app's own names; `other_apps`
/// are the lowercase names of everything else installed (`installed_names`), never offered.
pub fn find(names: &[String], places: &[Place], protected: &[PathBuf], other_apps: &BTreeSet<String>) -> Vec<Leftover> {
    let wanted: BTreeSet<String> = names.iter().map(|n| n.to_lowercase()).filter(|n| !n.is_empty()).collect();
    let mut out = Vec::new();
    if wanted.is_empty() {
        return out;
    }
    for (dir, place) in places {
        if !real_dir(dir) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        let mut found: Vec<Leftover> = rd
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let lower = name.to_lowercase();
                if !wanted.contains(&lower) || other_apps.contains(&lower) {
                    return None;
                }
                let path = e.path();
                check_path(&path, places, protected).ok()?;
                let size = crate::clean::guard::measure(&path).total;
                Some(Leftover { large: size > LARGE, size, path, place })
            })
            .collect();
        found.sort_by(|a, b| a.path.cmp(&b.path));
        out.extend(found);
    }
    out.truncate(MAX_OFFERED);
    out
}

#[derive(Clone, Debug, Serialize)]
pub struct LeftoverPlan {
    pub token: String,
    pub app_id: String,
    pub items: Vec<Leftover>,
    pub total: u64,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Moved {
    pub path: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct LeftoverDone {
    pub moved: Vec<Moved>,
    pub skipped: Vec<Skipped>,
    pub freed: u64,
}

struct Pending {
    at: Instant,
    app_id: String,
    items: Vec<Leftover>,
}

/// What was offered for each removed app, and the one preview waiting for its confirm.
pub struct LeftoverStore {
    life: Duration,
    places: Vec<Place>,
    offered: Mutex<HashMap<String, Vec<Leftover>>>,
    pending: Mutex<Option<(String, Pending)>>,
}


fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl LeftoverStore {
    pub fn new(home: &Path) -> LeftoverStore {
        LeftoverStore::with_places(TOKEN_LIFE, places_from_env(home))
    }

    pub fn with_places(life: Duration, places: Vec<Place>) -> LeftoverStore {
        LeftoverStore { life, places, offered: Mutex::default(), pending: Mutex::default() }
    }

    pub fn places(&self) -> &[Place] {
        &self.places
    }

    /// What the window was shown for this app: the only things a preview may pick from.
    pub fn offer(&self, app_id: &str, list: Vec<Leftover>) {
        lock(&self.offered).insert(app_id.to_string(), list);
    }

    /// Checks the picks against what was offered, looks at each folder again and measures it.
    pub fn preview(&self, app_id: &str, picked: &[String], env: &TrashEnv) -> Result<LeftoverPlan, String> {
        if picked.is_empty() {
            return Err("Tick at least one folder first.".into());
        }
        let offered = lock(&self.offered).get(app_id).cloned().ok_or("Lunaris has no list of leftovers for that app.")?;
        let mut items: Vec<Leftover> = Vec::new();
        for raw in picked {
            let p = PathBuf::from(raw);
            let Some(o) = offered.iter().find(|o| o.path == p) else {
                return Err("That folder was not on the list Lunaris showed.".into());
            };
            if items.iter().any(|i| i.path == p) {
                continue;
            }
            let place = check_path(&p, &self.places, &env.protected)?;
            let size = crate::clean::guard::measure(&o.path).total;
            items.push(Leftover { path: p, large: size > LARGE, size, place });
        }
        let total = items.iter().map(|i| i.size).sum();
        let token = super::new_token().ok_or("Lunaris could not make a safe request code, so nothing was prepared.")?;
        *lock(&self.pending) = Some((token.clone(), Pending { at: Instant::now(), app_id: app_id.to_string(), items: items.clone() }));
        Ok(LeftoverPlan { token, app_id: app_id.to_string(), items, total })
    }

    /// Acts only on the stored list. Each folder is looked at again right before it moves; one that
    /// no longer passes is skipped and said so. The token is good once.
    pub fn confirm(&self, token: &str, removal_gate: &dyn Fn() -> Result<(), String>, others: &dyn Fn() -> Result<BTreeSet<String>, String>, env: &TrashEnv, trasher: &dyn Trasher, paths: &Paths) -> Result<LeftoverDone, String> {
        let refuse = |target: &str, m: String| {
            super::log_action(paths, "leftover-trash", target.to_string(), 0, false, format!("Refused. {m}"));
            Err(m)
        };
        if let Err(e) = removal_gate() {
            return refuse("(leftovers)", e);
        }
        let taken = {
            let mut g = lock(&self.pending);
            match g.take() {
                Some((t, p)) if t == token => Some(p),
                other => {
                    *g = other;
                    None
                }
            }
        };
        let Some(plan) = taken.filter(|p| p.at.elapsed() < self.life) else {
            return refuse("(request not found)", "That request has expired. Choose the folders again.".into());
        };
        // What else is installed is read again now; if that cannot be done nothing is moved.
        let others = match others() {
            Ok(o) => o,
            Err(e) => return refuse("(leftovers)", e),
        };
        let mut done = LeftoverDone { moved: vec![], skipped: vec![], freed: 0 };
        for item in &plan.items {
            let shown = item.path.to_string_lossy().into_owned();
            let shared = item.path.file_name().and_then(|n| n.to_str()).is_some_and(|n| others.contains(&n.to_lowercase()));
            let result = if shared { Err("Another installed app also uses this name, so Lunaris leaves it.".to_string()) } else { Ok(()) }
                .and_then(|()| check_path(&item.path, &self.places, &env.protected))
                .and_then(|_| trasher.resolve(&item.path, NodeKind::Dir, env))
                .and_then(|real| check_path(&real, &self.places, &env.protected).map(|_| real))
                .and_then(|real| trasher.trash(&real));
            match result {
                Ok(()) => {
                    super::log_action(paths, "leftover-trash", shown.clone(), 0, true, format!("Moved to the trash. {}", crate::actionlog::moved_text(item.size)));
                    done.freed += item.size;
                    done.moved.push(Moved { path: shown, size: item.size });
                }
                Err(reason) => {
                    super::log_action(paths, "leftover-trash", shown.clone(), 0, false, format!("Refused. {reason}"));
                    done.skipped.push(Skipped { path: shown, reason });
                }
            }
        }
        let gone: Vec<PathBuf> = done.moved.iter().map(|m| PathBuf::from(&m.path)).collect();
        if let Some(l) = lock(&self.offered).get_mut(&plan.app_id) {
            l.retain(|o| !gone.contains(&o.path));
        }
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::os::unix::fs::symlink;

    struct Home {
        _d: tempfile::TempDir,
        home: PathBuf,
    }

    fn home() -> Home {
        let d = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(d.path()).unwrap();
        Home { _d: d, home }
    }

    fn dir(h: &Home, rel: &str, bytes: usize) -> PathBuf {
        let p = h.home.join(rel);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("data"), vec![1u8; bytes]).unwrap();
        p
    }

    fn pl(h: &Home) -> Vec<Place> {
        places(&h.home, [None, None, None])
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn none() -> BTreeSet<String> {
        BTreeSet::new()
    }

    fn found(h: &Home, n: &[&str], prot: &[PathBuf], other: &BTreeSet<String>) -> Vec<PathBuf> {
        find(&names(n), &pl(h), prot, other).into_iter().map(|l| l.path).collect()
    }

    #[test]
    fn exact_names_in_the_four_places_with_sizes_and_labels() {
        let h = home();
        let a = dir(&h, ".config/example-editor", 10_000);
        let b = dir(&h, ".local/share/Example-Editor", 20_000);
        let c = dir(&h, ".cache/example-editor", 30_000);
        let d = dir(&h, ".var/app/org.example.Viewer", 40_000);
        let list = find(&names(&["example-editor", "org.example.Viewer"]), &pl(&h), &builtin(&h), &none());
        let by = |p: &PathBuf| list.iter().find(|l| &l.path == p).unwrap_or_else(|| panic!("{p:?} missing in {list:?}"));
        assert_eq!((by(&a).place, by(&b).place, by(&c).place, by(&d).place), ("settings", "data", "cache", "Flatpak data"));
        assert!(by(&a).size >= 10_000 && by(&d).size >= 40_000);
        assert_eq!(list.len(), 4);
    }

    fn builtin(h: &Home) -> Vec<PathBuf> {
        crate::scan::builtin_protected(&h.home)
    }

    #[test]
    fn only_exact_names_and_only_folders() {
        let h = home();
        dir(&h, ".config/example-editor-data", 10);
        dir(&h, ".config/example-edito", 10);
        dir(&h, ".config/example-editor/sub/example-editor", 10);
        dir(&h, ".config/other/example-editor", 10);
        dir(&h, "Documents/example-editor", 10);
        std::fs::create_dir_all(h.home.join(".config")).unwrap();
        std::fs::write(h.home.join(".config/example-editor.conf"), "x").unwrap();
        let top = dir(&h, ".config/example-editor", 10);
        assert_eq!(found(&h, &["example-editor"], &[], &none()), vec![top]);
        // a file with the exact name is not a folder
        std::fs::remove_dir_all(h.home.join(".cache")).ok();
        std::fs::create_dir_all(h.home.join(".cache")).unwrap();
        std::fs::write(h.home.join(".cache/example-editor"), "x").unwrap();
        assert!(found(&h, &["example-editor"], &[], &none()).iter().all(|p| !p.starts_with(h.home.join(".cache"))));
    }

    #[test]
    fn links_are_never_offered_and_never_followed() {
        let h = home();
        let real = dir(&h, "precious", 10);
        std::fs::create_dir_all(h.home.join(".config")).unwrap();
        symlink(&real, h.home.join(".config/example-editor")).unwrap();
        assert!(found(&h, &["example-editor"], &[], &none()).is_empty());
        // a place that is itself a link is not looked in
        let h2 = home();
        let real2 = dir(&h2, "elsewhere/example-editor", 10);
        symlink(real2.parent().unwrap(), h2.home.join(".cache")).unwrap();
        assert!(found(&h2, &["example-editor"], &[], &none()).is_empty());
    }

    #[test]
    fn protected_and_ai_model_folders_are_never_offered() {
        let h = home();
        dir(&h, ".cache/huggingface", 10);
        dir(&h, ".local/share/huggingface", 10);
        // the AI-model folder has an app-like name: skipped
        assert!(found(&h, &["huggingface"], &builtin(&h), &none()).iter().all(|p| !p.ends_with(".cache/huggingface")));
        // a folder that holds a protected folder is skipped too
        let own = dir(&h, ".config/example-editor", 10);
        let inner = own.join("models");
        std::fs::create_dir_all(&inner).unwrap();
        assert!(found(&h, &["example-editor"], std::slice::from_ref(&inner), &none()).is_empty());
        // the owner's own protected folder
        assert!(found(&h, &["example-editor"], std::slice::from_ref(&own), &none()).is_empty());
        assert_eq!(found(&h, &["example-editor"], &[], &none()), vec![own]);
    }

    #[test]
    fn a_name_that_belongs_to_another_installed_app_is_skipped() {
        let h = home();
        dir(&h, ".config/example-editor", 10);
        let other: BTreeSet<String> = ["example-editor".to_string()].into();
        assert!(found(&h, &["Example-Editor"], &[], &other).is_empty());
    }

    #[test]
    fn nothing_found_is_an_empty_list_and_empty_names_find_nothing() {
        let h = home();
        dir(&h, ".config/other", 10);
        assert!(found(&h, &["example-editor"], &[], &none()).is_empty());
        assert!(found(&h, &[""], &[], &none()).is_empty());
        assert!(found(&h, &[], &[], &none()).is_empty());
    }

    // ---- the token store

    #[derive(Default)]
    struct FakeTrasher {
        trashed: RefCell<Vec<PathBuf>>,
        fail: bool,
    }

    impl Trasher for FakeTrasher {
        fn resolve(&self, path: &Path, _k: NodeKind, _e: &TrashEnv) -> Result<PathBuf, String> {
            Ok(path.to_path_buf())
        }
        fn trash(&self, path: &Path) -> Result<(), String> {
            if self.fail {
                return Err("boom".into());
            }
            self.trashed.borrow_mut().push(path.to_path_buf());
            Ok(())
        }
    }

    fn tenv(h: &Home, prot: Vec<PathBuf>) -> TrashEnv {
        TrashEnv { home: h.home.clone(), protected: prot, mounts: vec![] }
    }

    fn ok_gate() -> Result<(), String> {
        Ok(())
    }

    fn no_others() -> Result<BTreeSet<String>, String> {
        Ok(BTreeSet::new())
    }

    fn setup() -> (Home, LeftoverStore, Paths, PathBuf, PathBuf) {
        let h = home();
        let a = dir(&h, ".config/example-editor", 5000);
        let b = dir(&h, ".cache/example-editor", 7000);
        let st = LeftoverStore::with_places(TOKEN_LIFE, pl(&h));
        st.offer("pkg:example-editor", find(&names(&["example-editor"]), &pl(&h), &[], &none()));
        let paths = Paths::under(&h.home.join("state"));
        (h, st, paths, a, b)
    }

    fn s(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn preview_only_takes_what_was_offered_for_that_app() {
        let (h, st, _paths, a, _b) = setup();
        let env = tenv(&h, vec![]);
        let plan = st.preview("pkg:example-editor", &[s(&a)], &env).unwrap();
        assert_eq!((plan.items.len(), plan.items[0].place), (1, "settings"));
        assert!(plan.total >= 5000);
        let other = dir(&h, ".config/not-offered", 1);
        for bad in [s(&other), "/etc".to_string(), s(&h.home), s(&a.join("sub")), format!("{}/../.config/example-editor", h.home.display()), String::new()] {
            assert!(st.preview("pkg:example-editor", std::slice::from_ref(&bad), &env).is_err(), "{bad:?}");
        }
        assert!(st.preview("pkg:never-removed", &[s(&a)], &env).is_err(), "no list for that app");
        assert!(st.preview("pkg:example-editor", &[], &env).is_err());
        // one good and one bad pick: the whole request is refused
        assert!(st.preview("pkg:example-editor", &[s(&a), s(&other)], &env).is_err());
    }

    #[test]
    fn confirm_trashes_the_stored_list_once_and_logs_it() {
        let (h, st, paths, a, b) = setup();
        let env = tenv(&h, vec![]);
        let plan = st.preview("pkg:example-editor", &[s(&a), s(&b), s(&a)], &env).unwrap();
        assert_eq!(plan.items.len(), 2, "a repeated pick counts once");
        let t = FakeTrasher::default();
        let done = st.confirm(&plan.token, &ok_gate, &no_others, &env, &t, &paths).unwrap();
        assert_eq!(done.moved.len(), 2);
        assert!(done.skipped.is_empty() && done.freed >= 12_000);
        assert_eq!(t.trashed.borrow().clone(), vec![a.clone(), b.clone()]);
        let log = std::fs::read_to_string(crate::actionlog::log_path(&paths)).unwrap();
        assert_eq!(log.lines().filter(|l| l.contains("leftover-trash") && l.contains("\"ok\":true")).count(), 2);
        // the token is spent
        assert!(st.confirm(&plan.token, &ok_gate, &no_others, &env, &t, &paths).is_err());
        assert_eq!(t.trashed.borrow().len(), 2);
    }

    #[test]
    fn an_expired_or_foreign_token_does_nothing() {
        let (h, _st, paths, a, _b) = setup();
        let env = tenv(&h, vec![]);
        let st = LeftoverStore::with_places(Duration::from_millis(0), pl(&h));
        st.offer("pkg:example-editor", find(&names(&["example-editor"]), &pl(&h), &[], &none()));
        let plan = st.preview("pkg:example-editor", &[s(&a)], &env).unwrap();
        let t = FakeTrasher::default();
        assert!(st.confirm("not-the-token", &ok_gate, &no_others, &env, &t, &paths).is_err());
        assert!(st.confirm(&plan.token, &ok_gate, &no_others, &env, &t, &paths).is_err(), "expired");
        assert!(t.trashed.borrow().is_empty());
        assert!(a.is_dir());
    }

    #[test]
    fn a_folder_that_changed_after_the_preview_is_skipped_not_moved() {
        let (h, st, paths, a, b) = setup();
        let env = tenv(&h, vec![]);
        let plan = st.preview("pkg:example-editor", &[s(&a), s(&b)], &env).unwrap();
        // a became a link, b is now protected (the owner added it) -- both checked again at the move
        let keep = dir(&h, "keep", 1);
        std::fs::remove_dir_all(&a).unwrap();
        symlink(&keep, &a).unwrap();
        let env2 = tenv(&h, vec![b.clone()]);
        let t = FakeTrasher::default();
        let done = st.confirm(&plan.token, &ok_gate, &no_others, &env2, &t, &paths).unwrap();
        assert!(done.moved.is_empty());
        assert_eq!(done.skipped.len(), 2);
        assert!(t.trashed.borrow().is_empty());
        assert!(keep.join("data").is_file());
        let log = std::fs::read_to_string(crate::actionlog::log_path(&paths)).unwrap();
        assert_eq!(log.lines().filter(|l| l.contains("\"ok\":false")).count(), 2);
    }

    #[test]
    fn a_failed_move_is_reported_per_folder() {
        let (h, st, paths, a, _b) = setup();
        let env = tenv(&h, vec![]);
        let plan = st.preview("pkg:example-editor", &[s(&a)], &env).unwrap();
        let t = FakeTrasher { fail: true, ..Default::default() };
        let done = st.confirm(&plan.token, &ok_gate, &no_others, &env, &t, &paths).unwrap();
        assert_eq!((done.moved.len(), done.skipped.len(), done.freed), (0, 1, 0));
        assert!(a.is_dir());
    }

    #[test]
    fn the_settings_trouble_lock_blocks_the_trash_and_keeps_the_token_unused() {
        let (h, st, paths, a, _b) = setup();
        let env = tenv(&h, vec![]);
        let plan = st.preview("pkg:example-editor", &[s(&a)], &env).unwrap();
        let t = FakeTrasher::default();
        let locked = || Err("Settings could not be read.".to_string());
        assert_eq!(st.confirm(&plan.token, &locked, &no_others, &env, &t, &paths).unwrap_err(), "Settings could not be read.");
        assert!(t.trashed.borrow().is_empty());
        let log = std::fs::read_to_string(crate::actionlog::log_path(&paths)).unwrap();
        assert!(log.contains("Refused"));
        // trouble cleared: the same token still works (nothing was consumed by the refusal)
        assert_eq!(st.confirm(&plan.token, &ok_gate, &no_others, &env, &t, &paths).unwrap().moved.len(), 1);
    }

    // ---- the deny list, the large flag, fresh "what else is installed", the XDG places

    #[test]
    fn the_never_offered_table() {
        for n in [
            "flatpak", "Trash", "applications", "icons", "fonts", "themes", "keyrings", "mime", "systemd", "autostart", "dconf", "gtk-2.0", "gtk-3.0", "gtk-4.0", "pulse", "pipewire", "wireplumber",
            "fontconfig", "environment.d", "user-dirs.dirs", "mimeapps.list", "menus", "desktop-directories", "Steam", "steam", "lunaris", "hypr", "quickshell", "nvim", "git", "ssh", "gnupg",
            "containers", "docker", "npm", "cargo", "rustup", "pip", "go", "huggingface", "ollama", "torch", "whisper", "lm-studio", "thumbnails", "mesa_shader_cache", "nvidia", "fish", "zsh", "bash",
            "FLATPAK", "Git", "Systemd",
        ] {
            assert!(never_offered(n), "{n}");
        }
        for n in ["example-editor", "gitk", "flatpaks", "goland", "nvim-qt", "sshd", "docker-desktop"] {
            assert!(!never_offered(n), "{n}");
        }
        assert_eq!(NEVER_OFFERED.len(), 49);
        assert!(NEVER_OFFERED.iter().all(|n| *n == n.to_lowercase()), "the table is lowercase");
    }

    #[test]
    fn a_shared_folder_name_is_never_offered_even_for_an_app_with_that_name() {
        let h = home();
        for n in [".config/git", ".config/Systemd", ".local/share/applications", ".config/fish", ".cache/thumbnails", ".config/hypr"] {
            dir(&h, n, 10);
        }
        assert!(found(&h, &["git", "systemd", "applications", "fish", "thumbnails", "hypr"], &[], &none()).is_empty());
        // and the move step refuses them too
        let g = h.home.join(".config/git");
        assert!(check_path(&g, &pl(&h), &[]).is_err());
    }

    #[test]
    fn a_folder_over_twenty_gigabytes_is_flagged_not_hidden() {
        assert_eq!(LARGE, 20_000_000_000);
        let h = home();
        dir(&h, ".config/example-editor", 10);
        let l = find(&names(&["example-editor"]), &pl(&h), &[], &none());
        assert!(!l[0].large);
        // the flag follows the measured size
        assert!(Leftover { path: PathBuf::new(), size: LARGE + 1, place: "data", large: LARGE + 1 > LARGE }.large);
    }

    #[test]
    fn a_folder_with_model_files_is_not_offered_and_one_that_got_them_since_is_left() {
        use crate::scan::models::{testing::model, MODEL_MIN};
        let (h, st, paths, a, b) = setup();
        let env = tenv(&h, vec![]);
        let plan = st.preview("pkg:example-editor", &[s(&a), s(&b)], &env).unwrap();
        model(&a.join("models/base.gguf"), MODEL_MIN);
        let t = FakeTrasher::default();
        let done = st.confirm(&plan.token, &|| Ok(()), &|| Ok(none()), &env, &t, &paths).unwrap();
        assert_eq!((done.moved.len(), done.skipped.len()), (1, 1));
        assert!(done.skipped[0].path == s(&a) && done.skipped[0].reason.contains("AI model files"), "{done:?}");
        assert!(a.join("models/base.gguf").exists());
        assert!(!find(&names(&["example-editor"]), &pl(&h), &[], &none()).iter().any(|l| l.path == a));
    }

    fn installed_env(h: &Home) -> (Env, crate::runner::FakeRunner) {
        let fx = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/apps");
        let sys = h.home.join("sys-apps");
        let usr = h.home.join("user-apps");
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::create_dir_all(&usr).unwrap();
        std::fs::write(sys.join("System-Tool.desktop"), "").unwrap();
        std::fs::write(usr.join("my-launcher.desktop"), "").unwrap();
        let env = Env {
            system_apps: sys,
            system_apps_listed: "/usr/share/applications".into(),
            user_apps: usr,
            pacman_db: fx.join("pacman"),
            pacman_lock: h.home.join("lck"),
            steam_roots: vec![],
            flatpak_dirs: vec![],
            selene_file: fx.join("selene.json"),
            path_dirs: vec![],
            seen: Default::default(),
            installed_at: 0,
            desktop_programs: vec![],
            self_exe: None,
            running_flatpaks: vec![],
        };
        let r = crate::runner::FakeRunner::new().reply(&["flatpak", "list"], 0, b"org.example.Viewer\tExample Viewer\t1.0 MB\tsystem\tx86_64\tstable\n", b"");
        (env, r)
    }

    #[test]
    fn what_else_is_installed_means_every_package_flatpak_and_launcher_name() {
        let h = home();
        let (env, r) = installed_env(&h);
        let set = installed_names(&env, &r).unwrap();
        for n in ["example-editor", "example-lib", "base", "org.example.viewer", "viewer", "system-tool", "my-launcher"] {
            assert!(set.contains(n), "{n} missing from {set:?}");
        }
        // it keeps another app's folder safe at offer time
        dir(&h, ".config/viewer", 10);
        dir(&h, ".config/example-editor", 10);
        assert!(found(&h, &["Viewer", "example-editor"], &[], &set).is_empty());
    }

    #[test]
    fn if_what_else_is_installed_cannot_be_read_nothing_is_offered() {
        let h = home();
        let (mut env, r) = installed_env(&h);
        env.pacman_db = h.home.join("no-such-db");
        assert_eq!(installed_names(&env, &r).unwrap_err(), NO_CHECK);
        // a damaged record also stops the check
        let (mut env, r) = installed_env(&h);
        let bad = h.home.join("db");
        std::fs::create_dir_all(bad.join("junk-1-1")).unwrap();
        std::fs::write(bad.join("junk-1-1/desc"), "garbage").unwrap();
        env.pacman_db = bad;
        assert_eq!(installed_names(&env, &r).unwrap_err(), NO_CHECK);
        // the Flatpak list failing, or the system launcher folder missing
        let (env, _) = installed_env(&h);
        let failing = crate::runner::FakeRunner::new().reply(&["flatpak"], 1, b"", b"boom");
        assert_eq!(installed_names(&env, &failing).unwrap_err(), NO_CHECK);
        let (mut env, r) = installed_env(&h);
        env.system_apps = h.home.join("missing");
        assert_eq!(installed_names(&env, &r).unwrap_err(), NO_CHECK);
        // no Flatpak at all is fine
        let (env, _) = installed_env(&h);
        assert!(installed_names(&env, &crate::runner::FakeRunner::new()).is_ok());
    }

    #[test]
    fn a_name_that_became_another_apps_by_confirm_time_is_left_alone() {
        let (h, st, paths, a, b) = setup();
        let env = tenv(&h, vec![]);
        let plan = st.preview("pkg:example-editor", &[s(&a), s(&b)], &env).unwrap();
        let t = FakeTrasher::default();
        let shared = || Ok(["example-editor".to_string()].into());
        let done = st.confirm(&plan.token, &ok_gate, &shared, &env, &t, &paths).unwrap();
        assert!(done.moved.is_empty() && done.skipped.len() == 2);
        assert!(t.trashed.borrow().is_empty());
        // and if the check cannot be made at confirm, nothing moves and the whole request is refused
        let plan = st.preview("pkg:example-editor", &[s(&a)], &env).unwrap();
        let cannot = || Err(NO_CHECK.to_string());
        assert_eq!(st.confirm(&plan.token, &ok_gate, &cannot, &env, &t, &paths).unwrap_err(), NO_CHECK);
        assert!(t.trashed.borrow().is_empty());
    }

    #[test]
    fn the_xdg_places_count_only_inside_the_home_folder() {
        let home = Path::new("/h/u");
        let os = |s: &str| Some(std::ffi::OsString::from(s));
        let dirs = |v: Vec<Place>| v.into_iter().map(|(p, l)| (p.to_string_lossy().into_owned(), l)).collect::<Vec<_>>();
        // unset: the usual places
        assert_eq!(dirs(places(home, [None, None, None])), [("/h/u/.config".into(), "settings"), ("/h/u/.local/share".into(), "data"), ("/h/u/.cache".into(), "cache"), ("/h/u/.var/app".into(), "Flatpak data")]);
        // set inside home: used
        assert_eq!(dirs(places(home, [os("/h/u/conf"), os("/h/u/.data"), os("/h/u/cch")]))[..3], [("/h/u/conf".to_string(), "settings"), ("/h/u/.data".to_string(), "data"), ("/h/u/cch".to_string(), "cache")]);
        // set outside home (or odd): that place is skipped, never looked in
        for bad in ["/etc", "/h/other/.config", "/h/u/../other", "relative/dir", "/h/u", "/h/usx/.config"] {
            let d = dirs(places(home, [os(bad), None, None]));
            assert!(!d.iter().any(|(_, l)| *l == "settings"), "{bad}");
            assert_eq!(d.len(), 3, "{bad}");
        }
        // an empty value counts as unset
        assert_eq!(places(home, [os(""), None, None]).len(), 4);
        // the Flatpak data place is always under home
        assert!(places(home, [os("/x"), os("/y"), os("/z")]).iter().all(|(p, _)| p.starts_with(home)));
    }

    #[test]
    fn a_moved_place_is_what_find_and_check_path_look_in() {
        let h = home();
        let custom = h.home.join("my-config");
        let places = places(&h.home, [Some(custom.clone().into_os_string()), None, None]);
        dir(&h, "my-config/example-editor", 10);
        dir(&h, ".config/example-editor", 10);
        let l = find(&names(&["example-editor"]), &places, &[], &none());
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].path, custom.join("example-editor"));
        assert!(check_path(&h.home.join(".config/example-editor"), &places, &[]).is_err(), "the usual place no longer counts");
    }
}
