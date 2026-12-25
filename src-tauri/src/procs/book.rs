//! What a program is called: the one place that names one, for every list. In this order: what a game is called on
//! the Games page, in its Steam library or by the launcher that started it; the app's name from its desktop entry; a
//! service's own description when it only runs a script; the script's file name; and only then the process's name.
//! What was looked up is kept, so a program that is already known costs no file.

use super::family::{self, Family, Kind};
use super::who::{self, says_nothing, Ident, Launch, Unit};
use super::{pretty, Proc, ProcSnapshot};
use crate::apps::desktop::{self, Entry};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// The name of everything the kernel runs by itself.
pub const KERNEL: &str = "Linux itself";
const NAME_CHARS: usize = 60;
/// The app folders are looked at again this often (their dates; the files only when one changed).
const LOOK_EVERY: Duration = Duration::from_secs(60);
/// More kept answers than this are thrown away and looked up again.
const KEEP: usize = 1000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    /// The desktop knows it as an app, or it is a game.
    pub app: bool,
    pub game: bool,
    /// What to write down instead, where `name` is a file of the owner's that only the screen should show.
    pub kept: Option<String>,
}

/// An app the desktop knows.
fn app(name: String) -> Named {
    Named { name, app: true, ..Named::default() }
}

fn plain(name: String) -> Named {
    Named { name, ..Named::default() }
}

/// Where names are looked for. Empty in tests: nothing of this computer is read.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// Folders with desktop entries, the owner's own first.
    pub apps: Vec<PathBuf>,
    pub path_dirs: Vec<PathBuf>,
    /// Folders with service files: the owner's services, and the system's.
    pub user_units: Vec<PathBuf>,
    pub system_units: Vec<PathBuf>,
    /// The home folder, for the Steam libraries.
    pub home: Option<PathBuf>,
}

impl Places {
    pub fn real() -> Places {
        let list = |k: &str, or: &str| -> Vec<PathBuf> {
            let v = std::env::var_os(k).filter(|v| !v.is_empty()).unwrap_or_else(|| or.into());
            std::env::split_paths(&v).filter(|d| d.is_absolute()).collect()
        };
        let home = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute());
        let mut data: Vec<PathBuf> = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|d| d.is_absolute()).or_else(|| home.as_ref().map(|h| h.join(".local/share"))).into_iter().collect();
        data.extend(home.iter().map(|h| h.join(".local/share/flatpak/exports/share")));
        data.extend(list("XDG_DATA_DIRS", "/usr/local/share:/usr/share"));
        data.extend(["/usr/share", "/var/lib/flatpak/exports/share", "/var/lib/snapd/desktop"].map(PathBuf::from));
        let mut apps: Vec<PathBuf> = Vec::new();
        for d in data.into_iter().map(|d| d.join("applications")) {
            if !apps.contains(&d) {
                apps.push(d);
            }
        }
        let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|d| d.is_absolute()).or_else(|| home.as_ref().map(|h| h.join(".config")));
        let user_units = config.iter().map(|c| c.join("systemd/user")).chain(["/etc/systemd/user", "/usr/local/lib/systemd/user", "/usr/lib/systemd/user"].map(PathBuf::from)).collect();
        let system_units = ["/etc/systemd/system", "/usr/local/lib/systemd/system", "/usr/lib/systemd/system"].map(PathBuf::from).to_vec();
        Places { apps, path_dirs: list("PATH", ""), user_units, system_units, home }
    }
}

/// The desktop entries, found by the program they start or by their id. A key that two different apps share finds none.
#[derive(Default)]
struct Apps {
    by_path: HashMap<PathBuf, Option<String>>,
    by_file: HashMap<String, Option<String>>,
    by_id: HashMap<String, String>,
    /// The names of those that are games.
    games: HashSet<String>,
}

/// Keeps `name` for a key; when it is taken by another app, the one whose id is the program's own name wins.
fn note<K: std::hash::Hash + Eq>(m: &mut HashMap<K, (Option<String>, bool)>, k: K, name: &str, own: bool) {
    match m.get_mut(&k) {
        None => {
            m.insert(k, (Some(name.to_string()), own));
        }
        Some((Some(n), _)) if n == name => {}
        Some((_, true)) if !own => {}
        Some(x) => *x = if own && !x.1 { (Some(name.to_string()), true) } else { (None, x.1) },
    }
}

impl Apps {
    fn of(entries: &[Entry]) -> Apps {
        let (mut paths, mut files, mut by_id, mut games) = (HashMap::new(), HashMap::new(), HashMap::new(), HashSet::new());
        for e in entries {
            let name = crate::apps::clean_text(&e.name, NAME_CHARS);
            let id = e.id.to_lowercase();
            if name.is_empty() {
                continue;
            }
            by_id.entry(id.clone()).or_insert_with(|| name.clone());
            if e.is_game {
                games.insert(name.clone());
            }
            // `runs`: the script or app folder that a program such as Python or Electron is started with.
            for p in e.program.iter().chain(&e.runs) {
                let Some(file) = who::file_name(p).map(|f| f.to_lowercase()) else { continue };
                let own = id == file || id.rsplit('.').next() == Some(&file);
                note(&mut paths, p.clone(), &name, own);
                if let Some(real) = std::fs::canonicalize(p).ok().filter(|r| r != p) {
                    note(&mut paths, real, &name, own);
                }
                note(&mut files, file, &name, own);
            }
        }
        Apps { by_path: paths.into_iter().map(|(k, v)| (k, v.0)).collect(), by_file: files.into_iter().map(|(k, v)| (k, v.0)).collect(), by_id, games }
    }

    fn path(&self, p: &Path) -> Option<String> {
        self.by_path.get(p).cloned().flatten()
    }

    fn file(&self, f: &str) -> Option<String> {
        self.by_file.get(&f.to_lowercase()).cloned().flatten()
    }

    fn id(&self, id: &str) -> Option<String> {
        self.by_id.get(&id.to_lowercase()).cloned()
    }
}

/// The app's folder of an Electron app and the like, or the script: what a desktop entry may know.
fn entry_of<'a>(apps: &'a Apps, w: &Ident) -> Option<&'a Option<String>> {
    let file = |f: String| apps.by_file.get(&f.to_lowercase());
    if let Some(host) = &w.host {
        let s = w.script.as_deref()?;
        return apps.by_path.get(s).or_else(|| file(app_folder(s, host)?));
    }
    let exe = w.appimage.as_deref().or(w.exe.as_deref())?;
    apps.by_path.get(exe).or_else(|| file(who::file_name(exe)?))
}

/// Names the Games page knows: `steam:<number>`, or the program's file name in lower case, and the game's name.
pub type GameNames = Box<dyn Fn() -> Vec<(String, String)> + Send + Sync>;

#[derive(Default)]
pub struct Book {
    places: Places,
    apps: Apps,
    /// The dates of the app folders when they were read, and when that was last checked.
    read_at: Option<(Instant, Vec<Option<SystemTime>>)>,
    units: HashMap<(String, bool), Option<String>>,
    games_from: Option<GameNames>,
    games: HashMap<String, String>,
    steam: HashMap<String, (Option<String>, Instant)>,
}

impl Book {
    pub fn new(places: Places) -> Book {
        Book { places, ..Book::default() }
    }

    pub fn set_games(&mut self, f: GameNames) {
        self.games_from = Some(f);
        self.read_at = None;
    }

    /// Once a minute: the names from the Games page, and the desktop entries when a folder changed.
    pub fn refresh(&mut self) {
        if self.read_at.as_ref().is_some_and(|(at, _)| at.elapsed() < LOOK_EVERY) {
            return;
        }
        if let Some(f) = &self.games_from {
            self.games = f().into_iter().collect();
        }
        let dates: Vec<Option<SystemTime>> = self.places.apps.iter().map(|d| std::fs::metadata(d).and_then(|m| m.modified()).ok()).collect();
        if self.read_at.as_ref().is_none_or(|(_, old)| *old != dates) {
            let entries: Vec<Entry> = self.places.apps.iter().flat_map(|d| desktop::read_dir(d, &self.places.path_dirs)).collect();
            self.apps = Apps::of(&entries);
            self.units.clear();
        }
        self.read_at = Some((Instant::now(), dates));
    }

    /// What the desktop entries say of a process: the app's name (empty when several share the program) and whether it is a game.
    pub(super) fn knows(&self, p: &Proc) -> Option<(&str, bool)> {
        let w: &Ident = &p.who;
        let by_id = |id: &Option<String>| id.as_ref().and_then(|i| self.apps.by_id.get(&i.to_lowercase()));
        let name = match by_id(&w.flatpak) {
            Some(n) => Some(n),
            None => entry_of(&self.apps, w).map(Option::as_ref).or_else(|| by_id(&w.app).filter(|_| p.leads_app).map(Some))?,
        };
        Some((name.map_or("", String::as_str), name.is_some_and(|n| self.apps.games.contains(n))))
    }

    /// What one part of a program is called when it is told by itself.
    pub(super) fn part(&mut self, p: &Proc) -> Named {
        match &p.who.windows {
            Some(w) => plain(windows_label(w)),
            None => self.process(p),
        }
    }

    /// What really runs under a launcher's title, when no program of it fits the title: the game is over and a tool that
    /// was started with it is not, or the title says something else.
    pub(super) fn inside(&mut self, snap: &ProcSnapshot, f: &Family, title: &str) -> Option<String> {
        let launch = matches!(&f.kind, Kind::Run { launch: Some(Launch::Lutris(_)), whole: true, .. }) || matches!(&f.kind, Kind::Run { launch: Some(Launch::Steam(n)), whole: true, .. } if crate::games::summary::is_shortcut_number(n));
        if !launch {
            return None;
        }
        let names: Vec<String> = f.faces.iter().filter_map(|p| Some(self.part(snap.procs.get(p)?).name)).collect();
        if names.iter().any(|n| who::fits(n, title)) { None } else { names.into_iter().next() }
    }

    /// The name of what runs in a terminal: a command as it is typed, an app by its name.
    pub(super) fn command(&mut self, snap: &ProcSnapshot, lead: u32) -> Named {
        let mut n = self.name(snap, lead);
        if let Some(p) = snap.procs.get(&lead).filter(|p| !n.app && !n.game && p.who.host.is_none() && !p.who.wine) {
            n.name = p.exe_name.clone().filter(|e| !e.is_empty()).or_else(|| p.who.full_name.clone()).unwrap_or_else(|| p.comm.clone());
        }
        n
    }

    /// What the family led by `lead` is called.
    pub fn name(&mut self, snap: &ProcSnapshot, lead: u32) -> Named {
        let Some(p) = snap.procs.get(&lead) else { return Named::default() };
        let Some(f) = snap.families.get(lead) else { return self.process(p) };
        match &f.kind {
            Kind::Plain => self.process(p),
            Kind::Kernel => plain(KERNEL.into()),
            Kind::Steam => app("Steam".into()),
            Kind::Launcher(n) => app((*n).to_string()),
            Kind::Wine => plain("Wine".into()),
            Kind::Flatpak(id) => match self.apps.id(id) {
                Some(n) => app(n),
                None => app(pretty(id.rsplit('.').find(|w| !matches!(w.to_lowercase().as_str(), "desktop" | "app" | "client")).unwrap_or(id))),
            },
            Kind::AppImage(file) => app(self.apps.path(file).unwrap_or_else(|| appimage_name(file))),
            Kind::Run { launch, game, whole } => self.run(snap, f, launch.as_ref(), *game, *whole),
        }
    }

    fn run(&mut self, snap: &ProcSnapshot, f: &Family, launch: Option<&Launch>, game: bool, whole: bool) -> Named {
        let named = |name: String| Named { name, app: game, game, kept: None };
        let faces: Vec<&Proc> = f.faces.iter().filter_map(|p| snap.procs.get(p)).collect();
        let id = match launch {
            Some(Launch::Steam(n)) if whole => Some(n.clone()),
            // A tool may say it is the game (its number is only a word in its environment): the library knows better.
            _ => faces.iter().filter(|p| p.who.windows.as_deref().is_some_and(who::in_library)).find_map(|p| p.who.steam_app.clone()),
        };
        let shortcut = id.as_deref().is_some_and(crate::games::summary::is_shortcut_number);
        if let Some(n) = id.as_ref().filter(|_| !shortcut) {
            if let Some(name) = self.games.get(&format!("steam:{n}")).cloned().or_else(|| self.steam_name(n)) {
                return named(name);
            }
        }
        let file = |p: &Proc| p.who.windows.as_deref().map(|w| windows_file(w).to_lowercase()).or_else(|| p.exe_name.as_ref().map(|e| e.to_lowercase()));
        if let Some(n) = faces.iter().filter_map(|p| file(p)).filter(|k| !says_nothing(k)).find_map(|k| self.games.get(&k)) {
            // Played before: a game, however it was started.
            return Named { name: n.clone(), app: true, game: true, kept: None };
        }
        if whole {
            if let Some(Launch::Lutris(t)) = launch {
                return named(t.clone());
            }
            if let Some(n) = id.as_ref().filter(|n| shortcut && *n != "0").and_then(|n| self.steam_name(n)) {
                return named(n);
            }
        }
        if let Some(w) = faces.iter().find_map(|p| p.who.windows.as_deref()) {
            return named(windows_label(w));
        }
        // A game without a Windows program: its own one, not the pieces Steam puts around it.
        match faces.iter().find(|p| !family::around(p)) {
            Some(p) => named(self.process(p).name),
            None => named("Game".into()),
        }
    }

    /// One process by itself.
    fn process(&mut self, p: &Proc) -> Named {
        let w: &Ident = &p.who;
        let by_group = |b: &Book| w.app.as_deref().filter(|_| p.leads_app).and_then(|id| b.apps.id(id));
        if let Some(host) = &w.host {
            let script = w.script.as_deref();
            if let Some(n) = script.and_then(|s| self.apps.path(s).or_else(|| self.apps.file(&who::file_name(s)?))) {
                return app(n);
            }
            // Electron and the like run an app's folder: the folder's name is the app's.
            if let Some(folder) = script.and_then(|s| app_folder(s, host)) {
                return match self.apps.file(&folder).or_else(|| self.apps.id(&folder)) {
                    Some(n) => app(n),
                    None => Named { kept: Some(a_script(host)), ..app(pretty(&folder)) },
                };
            }
            if let Some(n) = by_group(self) {
                return app(n);
            }
            if let Some(n) = w.unit.as_ref().and_then(|u| self.unit_name(u)) {
                return plain(n);
            }
            // A name with an ending is a file's and stays as it is.
            if let Some(n) = script.and_then(who::script_name) {
                return Named { kept: Some(a_script(host)), ..plain(if n.contains('.') { n } else { pretty(&n) }) };
            }
            return plain(match script {
                Some(_) => a_script(host),
                None if p.exe_name.as_deref().is_some_and(is_shell) => pretty(p.exe_name.as_deref().unwrap_or(&p.comm)),
                None => host.clone(),
            });
        }
        if let Some(n) = w.exe.as_deref().and_then(|e| self.apps.path(e)).or_else(|| by_group(self)).or_else(|| self.apps.file(p.exe_name.as_deref()?)) {
            return app(n);
        }
        plain(pretty(p.exe_name.as_deref().filter(|n| !n.is_empty()).or(w.full_name.as_deref()).unwrap_or(&p.comm)))
    }

    /// What a service says it is; its own name when it says nothing.
    fn unit_name(&mut self, u: &Unit) -> Option<String> {
        let key = (u.name.clone(), u.user);
        if let Some(n) = self.units.get(&key) {
            return n.clone();
        }
        if self.units.len() > KEEP {
            self.units.clear();
        }
        let n = self.read_unit(u);
        self.units.insert(key, n.clone());
        n
    }

    fn read_unit(&self, u: &Unit) -> Option<String> {
        let stem = u.name.strip_suffix(".service")?;
        // Started from a command line or by the message bus: its name says nothing, and its description is the command.
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit());
        if stem.starts_with("dbus-:") || stem.strip_prefix("run-").is_some_and(|r| digits(r.trim_start_matches(['u', 'r', 'p']).split('-').next().unwrap_or(""))) {
            return None;
        }
        let name = stem.split('@').next().unwrap_or(stem);
        let files = [Some(u.name.clone()), stem.contains('@').then(|| format!("{name}@.service"))];
        let dirs = if u.user { &self.places.user_units } else { &self.places.system_units };
        let said = files.iter().flatten().flat_map(|f| dirs.iter().map(move |d| d.join(f))).find_map(|f| {
            let text = std::fs::read_to_string(f).ok()?;
            let line = text.lines().map(str::trim).filter_map(|l| l.strip_prefix("Description=")).next_back()?.trim().to_string();
            // What stands for `%i` is often a person or a computer.
            let line = tidy(&["%i", "%I"].iter().fold(line, |l, k| l.replace(k, "")).replace("%p", name).replace("%n", name).replace("%N", name));
            // A description with a path or an address in it is somebody's command, not a name.
            (!line.is_empty() && !line.contains(['%', '/', '@']) && !self.tells_too_much(&line)).then(|| crate::apps::clean_text(&line, NAME_CHARS))
        });
        said.or_else(|| Some(crate::apps::clean_text(&pretty(name), NAME_CHARS)))
    }

    /// Whether a description names a computer (`nas.example.org`, `desk:22`), an address, or the owner.
    fn tells_too_much(&self, line: &str) -> bool {
        let owner = self.places.home.as_deref().and_then(who::file_name).map(|u| u.to_lowercase()).filter(|u| u.len() > 1);
        let word = |w: &str| {
            let w = w.trim_matches(|c: char| !c.is_alphanumeric() && c != ':');
            let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            let port = w.rsplit_once(':').is_some_and(|(host, n)| !host.is_empty() && digits(n));
            let parts: Vec<&str> = w.split(':').next().unwrap_or(w).split('.').collect();
            let host = parts.len() > 1 && parts.iter().all(|p| !p.is_empty()) && (parts.last().is_some_and(|l| l.len() > 1 && l.chars().all(char::is_alphabetic)) || (parts.len() == 4 && parts.iter().all(|p| digits(p))));
            port || host || w.matches(':').count() > 1
        };
        line.split_whitespace().any(word) || owner.is_some_and(|o| line.to_lowercase().split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_').any(|w| w == o))
    }

    /// A game's name in the Steam library, or a shortcut's. An unknown one is asked for again after a minute.
    fn steam_name(&mut self, id: &str) -> Option<String> {
        if let Some((n, at)) = self.steam.get(id) {
            if n.is_some() || at.elapsed() < LOOK_EVERY {
                return n.clone();
            }
        }
        let n = self.places.home.as_deref().and_then(|h| crate::gameleft::library_name(h, id));
        self.steam.insert(id.to_string(), (n.clone(), Instant::now()));
        n
    }
}

/// A description after something was taken out of it: no empty brackets, no double spaces, nothing left hanging.
fn tidy(line: &str) -> String {
    let line = ["()", "[]", "''", "\"\"", "<>"].iter().fold(line.to_string(), |l, k| l.replace(k, ""));
    let mut words: Vec<&str> = line.split_whitespace().collect();
    while words.last().is_some_and(|w| matches!(w.to_lowercase().as_str(), "for" | "of" | "on" | "to" | "at" | "in" | "by" | "as" | "with" | "from" | "user" | "instance") || w.chars().all(|c| !c.is_alphanumeric())) {
        words.pop();
    }
    words.join(" ").trim_end_matches([':', ',', '-']).trim_end().to_string()
}

fn a_script(host: &str) -> String {
    format!("{host} {}", if matches!(host, "Java" | "Electron" | "Mono" | "Dotnet") { "program" } else { "script" })
}

fn is_shell(f: &str) -> bool {
    matches!(f, "bash" | "zsh" | "fish" | "ksh" | "nu" | "pwsh")
}

/// The app's folder, when what a host runs is an app and not a script: `example` for `/usr/lib/example/app.asar`.
fn app_folder(script: &Path, host: &str) -> Option<String> {
    let file = who::file_name(script)?;
    let from = if file.ends_with(".asar") || file.ends_with(".asar.unpacked") {
        script.parent()?
    } else if host == "Electron" && script.is_absolute() {
        if script.extension().is_some() { script.parent()? } else { script }
    } else {
        return None;
    };
    from.ancestors().filter_map(who::file_name).find(|n| !matches!(n.as_str(), "resources" | "app" | "dist" | "lib" | "out" | "build" | "src" | "bin" | "main")).filter(|n| !matches!(n.as_str(), "usr" | "opt" | "home" | "share"))
}

/// `Example` for `Example-1.2.3-x86_64.AppImage`.
fn appimage_name(file: &Path) -> String {
    let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut words: Vec<&str> = Vec::new();
    for w in stem.split(['-', '_', ' ']) {
        let version = w.trim_start_matches(['v', 'V']).starts_with(|c: char| c.is_ascii_digit());
        if !words.is_empty() && (version || matches!(w.to_lowercase().as_str(), "x86" | "amd64" | "aarch64" | "arm64" | "linux" | "x64")) {
            break;
        }
        words.push(w);
    }
    let name = crate::apps::clean_text(&words.join(" "), NAME_CHARS);
    if name.is_empty() { "AppImage".into() } else { pretty(&name) }
}

/// The program's file without `.exe`, whole, as the Games page notes it.
fn windows_file(path: &str) -> &str {
    let base = path.rsplit(['\\', '/']).next().unwrap_or("");
    let cut = base.len().saturating_sub(4);
    if base.is_char_boundary(cut) && base[cut..].eq_ignore_ascii_case(".exe") { &base[..cut] } else { base }
}

/// A Windows program by its file; by its folder when the file says nothing ("launcher.exe").
fn windows_label(path: &str) -> String {
    let stem = who::windows_stem(path);
    let folder = who::install_folder(path);
    crate::apps::clean_text(&if says_nothing(&stem) && !folder.is_empty() { folder } else { pretty(&stem) }, NAME_CHARS)
}

#[cfg(test)]
#[path = "book_tests.rs"]
mod tests;
