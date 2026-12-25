//! The Apps page's list: every app with its size, where it came from, when it
//! was last used and, where there is no remove button, why. Reading only; the
//! removal comes later and builds on `App` and `Inventory`.

pub mod desktop;
pub mod flatpak;
pub mod lastused;
pub mod leftovers;
pub mod pacdb;
pub mod protect;
pub mod remove;
pub mod steam;

use crate::paths::Paths;
use crate::runner::Runner;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// How many "big packages without a launcher" are listed.
pub const BIG_PACKAGES: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    System,
    Flatpak,
    Personal,
    Game,
    BigPackage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "t", rename_all = "snake_case")]
pub enum LastUsed {
    RunningNow,
    /// Seconds since 1970.
    At(i64),
    /// Nothing is known; Lunaris has been looking since this time (its install date).
    NotSeenSince(i64),
}

#[derive(Clone, Debug, Serialize)]
pub struct App {
    /// Stable row id: `pkg:<name>`, `flatpak:<app id>`, `personal:<file name>`, `game:<steam id>`
    /// (`unowned:<file name>` for a system launcher whose package could not be found).
    pub id: String,
    pub name: String,
    /// Launcher names grouped under the row.
    pub entries: Vec<String>,
    pub origin: Origin,
    pub package: Option<String>,
    pub flatpak_id: Option<String>,
    /// "system" or "user" for a Flatpak row (the removal needs it).
    pub flatpak_install: Option<String>,
    pub size: Option<u64>,
    pub last_used: LastUsed,
    /// How far back "last used" knowledge goes (seconds since 1970).
    pub known_since: i64,
    /// What `last_used` rests on: `running`, `launcher`, `seen`, `steam` or `none`.
    pub basis: String,
    /// The plain reason there is no remove button.
    pub locked: Option<String>,
    /// Resolved program paths, for matching running programs. Not sent to the window.
    #[serde(skip)]
    pub programs: Vec<PathBuf>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Inventory {
    pub apps: Vec<App>,
    pub read_at: i64,
    pub notes: Vec<String>,
    /// False when some package records could not be read fully: "required by" cannot be trusted, so
    /// every package-backed row is locked.
    pub trust_removal: bool,
    /// The name of every installed package (only some have a row), for "What changed?".
    #[serde(skip)]
    pub installed: Arc<BTreeSet<String>>,
    /// Ids (or their beginnings) that cannot be listed just now because a folder is on a drive that is not there.
    #[serde(skip)]
    pub away: BTreeSet<String>,
}

pub const RECORDS_UNREADABLE: &str = "Package records could not be read fully";

/// Where everything is read from (all injected, so tests use fixture folders).
pub struct Env {
    pub system_apps: PathBuf,
    /// The system folder's real name, as the package files list it.
    pub system_apps_listed: PathBuf,
    pub user_apps: PathBuf,
    pub pacman_db: PathBuf,
    /// The package manager's lock file: present while an install, update or removal is running.
    pub pacman_lock: PathBuf,
    pub steam_roots: Vec<PathBuf>,
    pub flatpak_dirs: Vec<PathBuf>,
    pub selene_file: PathBuf,
    pub path_dirs: Vec<PathBuf>,
    /// Lunaris's own record of seeing apps run (`State.app_last_seen`).
    pub seen: BTreeMap<String, i64>,
    pub installed_at: i64,
    /// Programs of running things the desktop itself needs.
    pub desktop_programs: Vec<PathBuf>,
    pub self_exe: Option<PathBuf>,
    /// Flatpak app ids that have a running process.
    pub running_flatpaks: Vec<String>,
}

/// How many "big packages" the list carries, and which.
#[derive(Clone, Copy, PartialEq)]
enum Big {
    /// The list: the biggest unlocked ones.
    TopUnlocked,
    /// Every owner-chosen package without a launcher, locked or not (for the fresh re-check).
    All,
}

impl Env {
    pub fn real(paths: &Paths, seen: BTreeMap<String, i64>, installed_at: i64, desktop_programs: Vec<PathBuf>) -> Env {
        let path_dirs = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).filter(|d| d.is_absolute()).collect()).unwrap_or_default();
        let share = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| paths.home.join(".local/share"));
        Env {
            system_apps: "/usr/share/applications".into(),
            system_apps_listed: "/usr/share/applications".into(),
            user_apps: share.join("applications"),
            pacman_db: "/var/lib/pacman/local".into(),
            pacman_lock: "/var/lib/pacman/db.lck".into(),
            steam_roots: vec![share.join("Steam"), paths.home.join(".steam/steam")],
            flatpak_dirs: vec!["/var/lib/flatpak".into(), share.join("flatpak")],
            selene_file: crate::theme::selene_file(paths),
            path_dirs,
            seen,
            installed_at,
            desktop_programs,
            self_exe: own_exe(std::env::current_exe().ok()),
            running_flatpaks: vec![],
        }
    }
}

/// The running program's own path. After an upgrade replaced the file, the kernel reads it as
/// "<path> (deleted)"; the owner lookup needs the real path.
fn own_exe(raw: Option<PathBuf>) -> Option<PathBuf> {
    raw.map(|p| crate::procs::clean_exe(&p))
}

fn is_lunaris(name: &str, programs: &[PathBuf], self_exe: Option<&Path>) -> bool {
    name == "lunaris" || programs.iter().any(|p| p.file_name().is_some_and(|n| n == "lunaris") || Some(p.as_path()) == self_exe)
}

/// Which launcher name stands for a package that has several: its own name first, then the shortest.
fn headline(pkg: &str, entries: &[&desktop::Entry]) -> String {
    entries.iter().min_by_key(|e| (e.id != pkg, !e.id.contains(pkg), e.id.len(), e.id.clone())).map(|e| e.name.clone()).unwrap_or_else(|| pkg.to_string())
}

struct Ctx<'a> {
    running: &'a [PathBuf],
    usage: BTreeMap<String, i64>,
    seen: &'a BTreeMap<String, i64>,
    now_s: i64,
    known_since: i64,
    self_exe: Option<&'a Path>,
}

impl Ctx<'_> {
    /// Last used for one row; the second value is what it rests on.
    fn last_used(&self, row_id: &str, launcher_ids: &[&str], programs: &[PathBuf], extra: Option<i64>, also_running: bool) -> (LastUsed, &'static str) {
        let running = also_running || lastused::is_running(programs, self.running);
        let launcher = launcher_ids.iter().filter_map(|i| lastused::believable(self.usage.get(*i).copied(), self.now_s)).max();
        let launcher = launcher.max(lastused::believable(extra, self.now_s));
        let seen = lastused::believable(self.seen.get(row_id).copied(), self.now_s);
        let basis = match (running, launcher, seen) {
            (true, ..) => "running",
            (_, Some(l), Some(s)) if s > l => "seen",
            (_, Some(_), _) => "launcher",
            (_, None, Some(_)) => "seen",
            _ => "none",
        };
        (lastused::merge(launcher, seen, running, self.known_since), basis)
    }
}

/// Reads every source and builds the list. Never fails: a source that cannot be read adds a note.
pub fn inventory(env: &Env, runner: &dyn Runner, running: &[PathBuf], now_s: i64) -> Inventory {
    build_rows(env, runner, running, now_s, Big::TopUnlocked)
}

/// The text when the row is not there any more.
pub const GONE: &str = "That app is no longer installed.";

/// Reads everything again and returns one row with a fresh `locked`, and whether the package records could be
/// trusted fully (`trust_removal`). The removal uses this right before acting, never a `locked` from the cached list.
pub fn fresh(app_id: &str, env: &Env, runner: &dyn Runner, running: &[PathBuf], now_s: i64) -> Result<(App, bool), String> {
    let inv = build_rows(env, runner, running, now_s, Big::All);
    let trust = inv.trust_removal;
    inv.apps.into_iter().find(|a| a.id == app_id).map(|a| (a, trust)).ok_or_else(|| GONE.to_string())
}

fn build_rows(env: &Env, runner: &dyn Runner, running: &[PathBuf], now_s: i64, big_mode: Big) -> Inventory {
    let mut notes = Vec::new();
    let known_since = if env.installed_at > 0 { env.installed_at } else { now_s };
    let ctx = Ctx { running, usage: lastused::launcher_usage(&env.selene_file), seen: &env.seen, now_s, known_since, self_exe: env.self_exe.as_deref() };
    let mut apps: Vec<App> = Vec::new();

    // ---- system launchers and their packages
    let system = desktop::read_dir(&env.system_apps, &env.path_dirs);
    let user = desktop::read_dir(&env.user_apps, &env.path_dirs);
    let mut db = pacdb::read(&env.pacman_db);
    let listed = |e: &desktop::Entry| -> String {
        let rel = e.file.strip_prefix(&env.system_apps).unwrap_or(&e.file);
        env.system_apps_listed.join(rel).to_string_lossy().into_owned()
    };
    let mut wanted: HashSet<String> = system.iter().map(listed).collect();
    wanted.extend(env.desktop_programs.iter().map(|p| p.to_string_lossy().into_owned()));
    wanted.extend(running.iter().map(|p| p.to_string_lossy().into_owned()));
    wanted.extend(env.self_exe.iter().map(|p| p.to_string_lossy().into_owned()));
    let owners = db.owners_of(&wanted);
    if db.pkgs.is_empty() {
        notes.push("The list of installed packages could not be read, so system apps cannot be matched to their packages.".to_string());
    } else if db.unreadable > 0 {
        notes.push("Some package records could not be read, so removing apps is switched off.".to_string());
    }
    let trust = db.unreadable == 0 && !db.pkgs.is_empty();
    // Packages that own a program that is running now (wrapper scripts, apps living under /opt).
    let running_pkgs: HashSet<&String> = running.iter().filter_map(|p| owners.get(&*p.to_string_lossy())).collect();
    // The package that owns the running Lunaris program, whatever its name.
    let lunaris_pkg: Option<&String> = env.self_exe.as_ref().and_then(|p| owners.get(&*p.to_string_lossy()));
    let required_by = db.required_by();
    let base = db.base_set();
    let desktop_pkgs: BTreeSet<String> = env.desktop_programs.iter().filter_map(|p| owners.get(&*p.to_string_lossy())).cloned().collect();
    let rule = |pkg: &str| protect::protected_reason(pkg, required_by.get(pkg).map_or(&[], Vec::as_slice), &base, &desktop_pkgs);

    let mut by_pkg: BTreeMap<String, Vec<&desktop::Entry>> = BTreeMap::new();
    for e in &system {
        match owners.get(&listed(e)) {
            Some(p) if db.pkgs.contains_key(p) => by_pkg.entry(p.clone()).or_default().push(e),
            _ => {
                let programs: Vec<PathBuf> = e.program.iter().cloned().collect();
                let (last_used, basis) = ctx.last_used(&format!("unowned:{}", file_name(&e.file)), &[&e.id], &programs, None, false);
                apps.push(App {
                    id: format!("unowned:{}", file_name(&e.file)),
                    name: e.name.clone(),
                    entries: vec![e.name.clone()],
                    origin: Origin::System,
                    package: None,
                    flatpak_id: None,
                    flatpak_install: None,
                    size: None,
                    last_used,
                    known_since,
                    basis: basis.to_string(),
                    locked: Some("Lunaris could not tell which package this belongs to".to_string()),
                    programs,
                });
            }
        }
    }
    for (pkg, entries) in &by_pkg {
        let p = &db.pkgs[pkg];
        let mut programs: Vec<PathBuf> = entries.iter().filter_map(|e| e.program.clone()).collect();
        programs.sort();
        programs.dedup();
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        let row_id = format!("pkg:{pkg}");
        let (last_used, basis) = ctx.last_used(&row_id, &ids, &programs, None, running_pkgs.contains(pkg));
        let mut names: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
        names.sort();
        names.dedup();
        let running_now = last_used == LastUsed::RunningNow;
        apps.push(App {
            id: row_id,
            name: headline(pkg, entries),
            entries: names,
            origin: Origin::System,
            package: Some(pkg.clone()),
            flatpak_id: None,
            flatpak_install: None,
            size: Some(p.size),
            last_used,
            known_since,
            basis: basis.to_string(),
            locked: protect::lock_reason(is_lunaris(pkg, &programs, ctx.self_exe) || lunaris_pkg == Some(pkg), running_now, rule(pkg)),
            programs,
        });
    }

    // ---- big packages without a launcher: chosen by the owner, the biggest that can be removed
    let mut big: Vec<&pacdb::Pkg> = db.pkgs.values().filter(|p| p.explicit && p.size > 0 && !by_pkg.contains_key(&p.name)).collect();
    big.sort_by(|a, b| b.size.cmp(&a.size).then(a.name.cmp(&b.name)));
    let mut listed_big = 0;
    for p in big {
        let row_id = format!("pkg:{}", p.name);
        let (last_used, basis) = ctx.last_used(&row_id, &[], &[], None, running_pkgs.contains(&p.name));
        let locked = protect::lock_reason(is_lunaris(&p.name, &[], ctx.self_exe) || lunaris_pkg == Some(&p.name), last_used == LastUsed::RunningNow, rule(&p.name));
        if big_mode == Big::TopUnlocked && (locked.is_some() || !trust) {
            continue;
        }
        if big_mode == Big::TopUnlocked && listed_big >= BIG_PACKAGES {
            break;
        }
        listed_big += 1;
        apps.push(App {
            id: row_id,
            name: p.name.clone(),
            entries: vec![],
            origin: Origin::BigPackage,
            package: Some(p.name.clone()),
            flatpak_id: None,
            flatpak_install: None,
            size: Some(p.size),
            last_used,
            known_since,
            basis: basis.to_string(),
            locked,
            programs: vec![],
        });
    }

    // ---- Flatpak
    match flatpak::list(runner) {
        flatpak::Listing::Apps(list) => {
            let mut done = HashSet::new();
            for f in list.into_iter().filter(|f| done.insert(f.id.clone())) {
                let programs: Vec<PathBuf> = env.flatpak_dirs.iter().map(|d| d.join("app").join(&f.id)).collect();
                let row_id = format!("flatpak:{}", f.id);
                let (last_used, basis) = ctx.last_used(&row_id, &[&f.id], &programs, None, env.running_flatpaks.contains(&f.id));
                let locked = protect::lock_reason(false, last_used == LastUsed::RunningNow, None);
                apps.push(App {
                    id: row_id,
                    name: f.name.clone(),
                    entries: vec![f.name],
                    origin: Origin::Flatpak,
                    package: None,
                    flatpak_id: Some(f.id),
                    flatpak_install: Some(f.installation),
                    size: f.size,
                    last_used,
                    known_since,
                    basis: basis.to_string(),
                    locked,
                    programs,
                });
            }
        }
        flatpak::Listing::Absent => {}
        flatpak::Listing::Failed => notes.push("The Flatpak list could not be read.".to_string()),
    }

    // ---- Steam games (and the launcher entries that start them)
    let games = steam::games(&env.steam_roots);
    let game_ids: HashSet<&str> = games.iter().map(|g| g.appid.as_str()).collect();
    for g in &games {
        let row_id = format!("game:{}", g.appid);
        let (last_used, basis) = ctx.last_used(&row_id, &[], &[], g.last_played, false);
        let mut entries: Vec<String> = user.iter().filter(|e| e.steam_game.as_deref() == Some(g.appid.as_str())).map(|e| e.name.clone()).collect();
        if entries.is_empty() {
            entries.push(g.name.clone());
        }
        apps.push(App {
            id: row_id,
            name: g.name.clone(),
            entries,
            origin: Origin::Game,
            package: None,
            flatpak_id: None,
            flatpak_install: None,
            size: Some(g.size),
            last_used,
            known_since,
            basis: if basis == "launcher" { "steam" } else { basis }.to_string(),
            locked: Some(protect::MANAGED_BY_STEAM.to_string()),
            programs: vec![],
        });
    }

    // ---- what cannot be listed just now (a drive that is not mounted)
    let mut away = BTreeSet::new();
    if steam::library_missing(&env.steam_roots) {
        away.insert("game:".to_string());
        // Their shortcuts stand in the list as personal launchers meanwhile.
        away.extend(user.iter().filter(|e| e.steam_game.as_deref().is_some_and(|g| !game_ids.contains(g))).map(|e| format!("personal:{}", file_name(&e.file))));
    }
    if env.flatpak_dirs.iter().any(|d| dangling(d)) {
        away.insert("flatpak:".to_string());
    }
    if dangling(&env.user_apps) {
        away.insert("personal:".to_string());
    }
    let linked = std::fs::read_dir(&env.user_apps).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| dangling(p));
    away.extend(linked.map(|p| format!("personal:{}", file_name(&p))));

    // ---- the owner's own launcher entries
    for e in user.iter().filter(|e| !e.steam_game.as_deref().is_some_and(|g| game_ids.contains(g))) {
        let programs: Vec<PathBuf> = e.program.iter().cloned().collect();
        let row_id = format!("personal:{}", file_name(&e.file));
        let (last_used, basis) = ctx.last_used(&row_id, &[&e.id], &programs, None, false);
        let size = std::fs::metadata(&e.file).ok().map(|m| m.len());
        apps.push(App {
            id: row_id,
            name: e.name.clone(),
            entries: vec![e.name.clone()],
            origin: Origin::Personal,
            package: None,
            flatpak_id: None,
            flatpak_install: None,
            size,
            last_used,
            known_since,
            basis: basis.to_string(),
            locked: protect::lock_reason(is_lunaris(&e.id, &programs, ctx.self_exe), last_used == LastUsed::RunningNow, None),
            programs,
        });
    }

    if !trust {
        for a in apps.iter_mut().filter(|a| a.package.is_some()) {
            a.locked = Some(RECORDS_UNREADABLE.to_string());
        }
    }
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.id.cmp(&b.id)));
    Inventory { apps, read_at: now_s, notes, trust_removal: trust, installed: Arc::new(db.pkgs.keys().cloned().collect()), away }
}

/// One line in the action log (a failed write is not an error for the caller: the action is done or refused either way).
pub(crate) fn log_action(p: &Paths, action: &str, target: String, freed_bytes: u64, ok: bool, message: String) {
    let _ = crate::actionlog::append(p, &crate::actionlog::ActionEntry { time: crate::now_s(), action: action.into(), target, freed_bytes, ok, message });
}

/// 128 random bits from the system; no fallback to anything guessable.
pub(crate) fn new_token() -> Option<String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Text from a program, made safe to show: no control characters, one line, at most `max` characters.
pub(crate) fn clean_text(s: &str, max: usize) -> String {
    let one: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let one = one.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= max {
        one
    } else {
        let cut: String = one.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

/// A link whose other end is not there.
fn dangling(p: &Path) -> bool {
    p.is_symlink() && !p.exists()
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The last list, kept so the once-a-minute "what is running" note has something to match against.
#[derive(Default)]
pub struct AppsCache {
    inv: Mutex<Option<Inventory>>,
    /// One build at a time.
    building: Mutex<()>,
}

impl AppsCache {
    pub fn get(&self) -> Option<Inventory> {
        self.inv.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set(&self, inv: Inventory) {
        *self.inv.lock().unwrap_or_else(|e| e.into_inner()) = Some(inv);
    }

    /// When the cached list was read.
    pub fn read_at(&self) -> Option<i64> {
        self.inv.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|i| i.read_at)
    }

    pub fn has(&self) -> bool {
        self.inv.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// Runs `f` on the cached apps (None when there is no list yet).
    pub fn with_apps<R>(&self, f: impl FnOnce(&[App]) -> R) -> Option<R> {
        self.inv.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|i| f(&i.apps))
    }

    /// Reads everything now (one read at a time) and keeps the answer.
    pub fn build(&self, shared: &crate::hub::Shared, runner: &dyn Runner, now_s: i64) -> Inventory {
        let _one = self.building.lock().unwrap_or_else(|e| e.into_inner());
        let (env, running) = live(shared);
        let inv = inventory(&env, runner, &running, now_s);
        *self.inv.lock().unwrap_or_else(|e| e.into_inner()) = Some(inv.clone());
        inv
    }

    /// The list as it is right now, for "What changed?": read on one thread that is last in line, so that nobody waits
    /// for it or notices it. `also` reads whatever else comes with packages. `None` when packages were being installed,
    /// updated or removed meanwhile.
    pub fn look_again<T: Send>(&self, live: impl FnOnce() -> (Env, Vec<PathBuf>) + Send, runner: &dyn Runner, also: impl FnOnce() -> T + Send, now_s: i64) -> Option<(Inventory, T)> {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(1).start_handler(|_| crate::dupes::be_gentle()).build().ok()?;
        let (inv, more) = pool.install(|| {
            let (env, running) = live();
            settled(&env, || (inventory(&env, runner, &running, now_s), also()))
        })?;
        let mut kept = self.inv.lock().unwrap_or_else(|e| e.into_inner());
        if kept.as_ref().is_none_or(|k| k.read_at <= now_s) {
            *kept = Some(inv.clone());
        }
        Some((inv, more))
    }
}

/// A lock file older than this was left behind by a run that was cut off.
const LOCK_LIVES: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// What `read` finds, unless packages were being changed meanwhile: an update takes a package's record away before it
/// writes the new one, so a list from in between has apps missing that never went. Flatpak swaps an app's version in one
/// step and puts the old one aside; its list leaves an app out when that happens just while it reads it.
fn settled<T>(env: &Env, read: impl FnOnce() -> T) -> Option<T> {
    let at = |p: &Path| std::fs::symlink_metadata(p).and_then(|m| m.modified()).ok();
    let locked = || at(&env.pacman_lock).is_some_and(|t| t.elapsed().is_ok_and(|age| age < LOCK_LIVES) || t.elapsed().is_err());
    let marks = || (locked(), at(&env.pacman_db), env.flatpak_dirs.iter().map(|d| at(&d.join(".removed"))).collect::<Vec<_>>());
    let before = marks();
    if before.0 {
        return None;
    }
    let got = read();
    (before == marks()).then_some(got)
}

/// The real places, and what is running right now (one light walk of /proc).
pub fn live(shared: &crate::hub::Shared) -> (Env, Vec<PathBuf>) {
    let (seen, installed_at) = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        (st.app_last_seen.clone(), st.installed_at)
    };
    live_with(&shared.paths, seen, installed_at)
}

/// The same for a caller that only needs the package rules, not when an app was last seen. (Tests use made-up records.)
#[cfg(not(test))]
pub(crate) fn live_packages(paths: &Paths) -> (Env, Vec<PathBuf>) {
    live_with(paths, BTreeMap::new(), 0)
}

fn live_with(paths: &Paths, seen: BTreeMap<String, i64>, installed_at: i64) -> (Env, Vec<PathBuf>) {
    let scan = crate::procs::light_scan(Path::new("/proc"), std::process::id());
    let running: Vec<PathBuf> = scan.programs.iter().map(|p| p.path.clone()).collect();
    let desktop: Vec<PathBuf> = scan.programs.iter().filter(|p| p.desktop).map(|p| p.path.clone()).collect();
    let mut env = Env::real(paths, seen, installed_at, desktop);
    env.running_flatpaks = scan.flatpaks.into_iter().collect();
    (env, running)
}

/// Resets the "a note is in flight" flag when the worker ends, even by a panic.
struct Flight(Arc<AtomicBool>);

impl Drop for Flight {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// The once-a-minute note of which known apps are running, hung on the sampler's own tick.
/// The sampler thread only decides; the work runs on a short worker thread, one at a time.
pub struct Noter {
    shared: Arc<crate::hub::Shared>,
    cache: Arc<AppsCache>,
    window_visible: Box<dyn Fn() -> bool + Send + Sync>,
    pacer: Arc<Mutex<lastused::Pacer>>,
    in_flight: Arc<AtomicBool>,
    /// True while a removal (or any password-asking job) holds the gate.
    gate_busy: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl Noter {
    pub fn new(shared: Arc<crate::hub::Shared>, cache: Arc<AppsCache>, window_visible: Box<dyn Fn() -> bool + Send + Sync>) -> Noter {
        Noter { shared, cache, window_visible, pacer: Arc::new(Mutex::new(lastused::Pacer::default())), in_flight: Arc::new(AtomicBool::new(false)), gate_busy: Arc::new(|| false) }
    }

    /// Says how to tell that the password gate is held (the daily list refresh waits then).
    pub fn with_gate_busy(mut self, f: impl Fn() -> bool + Send + Sync + 'static) -> Noter {
        self.gate_busy = Arc::new(f);
        self
    }

    /// Called on every sampler tick; acts at most once a minute.
    pub fn tick(&self, now_s: i64) {
        self.tick_with(now_s, || crate::procs::light_scan(Path::new("/proc"), std::process::id()).programs.into_iter().map(|p| p.path).collect());
    }

    pub fn tick_with(&self, now_s: i64, running: impl FnOnce() -> Vec<PathBuf> + Send + 'static) {
        if !self.pacer.lock().unwrap_or_else(|e| e.into_inner()).note_due(now_s) {
            return;
        }
        // The previous minute's work is still going: skip this minute.
        if self.in_flight.swap(true, Ordering::SeqCst) {
            return;
        }
        let guard = Flight(self.in_flight.clone());
        let (shared, cache, pacer, visible, busy) = (self.shared.clone(), self.cache.clone(), self.pacer.clone(), (self.window_visible)(), self.gate_busy.clone());
        std::thread::spawn(move || {
            let _guard = guard;
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| step(&shared, &cache, &pacer, visible, busy(), now_s, running)));
        });
    }

    /// At quit: whatever was noted since the last write goes to disk.
    pub fn flush(&self) {
        if self.pacer.lock().unwrap_or_else(|e| e.into_inner()).take_dirty() {
            self.shared.persist_state();
        }
    }

    #[cfg(test)]
    fn wait_idle(&self) {
        for _ in 0..500 {
            if !self.in_flight.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the note never finished");
    }
}

fn step(shared: &crate::hub::Shared, cache: &AppsCache, pacer: &Mutex<lastused::Pacer>, window_visible: bool, gate_busy: bool, now_s: i64, running: impl FnOnce() -> Vec<PathBuf>) {
    if !cache.has() {
        // Nothing to match against yet. While the window is hidden, read the list once an hour so
        // the notes can start; with the window open the Apps page reads it when it is opened.
        if !window_visible && !gate_busy && pacer.lock().unwrap_or_else(|e| e.into_inner()).build_due(now_s) {
            cache.build(shared, &crate::runner::RealRunner, now_s);
        }
        return;
    }
    // A day-old list is read again (once a day), so Advice never leans on a list that long outdated.
    if cache.read_at().is_some_and(|at| pacer.lock().unwrap_or_else(|e| e.into_inner()).refresh_due(now_s, at, gate_busy)) {
        cache.build(shared, &crate::runner::RealRunner, now_s);
    }
    let running = running();
    let mut seen = shared.state.lock().unwrap_or_else(|e| e.into_inner()).app_last_seen.clone();
    let changed = cache.with_apps(|apps| lastused::note_running(&mut seen, apps, &running, now_s)).unwrap_or(false);
    if changed {
        shared.state.lock().unwrap_or_else(|e| e.into_inner()).app_last_seen = seen;
    }
    let write = pacer.lock().unwrap_or_else(|e| e.into_inner()).persist_due(changed, now_s);
    if write {
        shared.persist_state();
    }
}

#[cfg(test)]
mod tests;
