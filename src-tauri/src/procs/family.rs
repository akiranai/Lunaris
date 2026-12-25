//! Which processes belong together. A program is everything below its top process, as before; what is new is that a
//! game is told apart from the launcher that started it (Steam, Lutris, Battle.net inside Proton), that the parts of
//! one Windows program, Flatpak app or AppImage are found together wherever they hang, and that a launcher knows
//! which games run from it. Pure: from the processes of one look, nothing is read here.

use super::who::{self, Ident, Launch, Part};
use super::{is_critical_comm, Proc, STOPPERS};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

/// How far up the parents are followed.
const DEPTH: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A program: its top process says who it is.
    Plain,
    Kernel,
    Steam,
    Flatpak(String),
    AppImage(PathBuf),
    /// Something a game launcher or Wine runs. `whole`: everything that was started together, so what the launcher
    /// calls it is its name.
    Run { launch: Option<Launch>, game: bool, whole: bool },
    /// A game launcher that is itself a Windows program.
    Launcher(&'static str),
    /// Wine's own services, shared by several programs.
    Wine,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Family {
    pub kind: Kind,
    /// The process that stands for it (its id names the row, and stays while it runs).
    pub lead: u32,
    /// The processes that may say what it is called, the biggest first (a game's own programs).
    pub faces: Vec<u32>,
    /// The leads of what runs from this one, and whether it closes with it for certain (it lives inside it) or only
    /// may (it was started by it).
    pub carries: Vec<(u32, bool)>,
    /// For a game or a launcher: its parts that are neither its own nor what games run in, and their memory. They end
    /// with it.
    pub also: Vec<(u32, u64)>,
    /// A terminal, or a shell somebody types in.
    pub terminal: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Families {
    of: HashMap<u32, u32>,
    by_lead: HashMap<u32, Family>,
    /// Every gamescope that a launcher started for one game.
    nested: HashSet<u32>,
}

/// The owner and the service: processes are only ever put together within one.
type Realm = (u32, Option<String>);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Top(u32),
    Kernel,
    Steam(Realm),
    Flatpak(Realm, String),
    AppImage(Realm, PathBuf),
    Session(Realm, Launch),
    Prefix(Realm, Option<PathBuf>),
}

/// Programs that are nobody's part, whoever started them: web browsers, terminals, what keeps terminals running, and
/// editors. (Every other app is known by its desktop entry or by the group the desktop made for it.)
const BROWSERS: &[&str] = &["firefox", "firefox-bin", "firefox-esr", "librewolf", "waterfox", "zen", "zen-bin", "chrome", "google-chrome", "chromium", "brave", "vivaldi-bin", "opera", "msedge", "epiphany", "falkon"];
const TERMINALS: &[&str] = &[
    "kitty", "konsole", "foot", "footclient", "alacritty", "ghostty", "wezterm-gui", "ptyxis", "ptyxis-agent", "kgx", "gnome-terminal-server", "xfce4-terminal", "mate-terminal", "lxterminal", "qterminal", "xterm", "uxterm", "urxvt", "st", "tilix", "terminator", "yakuake",
    "tmux", "screen", "zellij", "dtach", "abduco", "wezterm-mux-server",
];
const EDITORS: &[&str] = &["vi", "vim", "gvim", "nvim", "nano", "emacs", "helix", "hx", "micro", "kak", "code", "code-oss", "codium", "zed", "zed-editor", "zeditor", "kate", "kwrite", "gedit", "gnome-text-editor", "mousepad", "xed", "geany", "sublime_text"];

/// Those of the terminals that keep what runs in them when their window closes.
const KEEPERS: &[&str] = &["tmux", "screen", "zellij", "dtach", "abduco"];
/// What draws web pages, reports crashes or talks to the desktop for a program: a part of it, wherever it lies.
const WEB_HELPERS: &[&str] = &["WebKitNetworkProcess", "WebKitWebProcess", "WebKitGPUProcess", "QtWebEngineProcess", CRASH_WATCHER, "xdg-dbus-proxy"];

/// The crash watcher that Chromium-based apps start: it leaves its app's side at once, but lives in its folder.
const CRASH_WATCHER: &str = "chrome_crashpad_handler";

fn file(p: &Proc) -> &str {
    p.exe_name.as_deref().unwrap_or(&p.comm)
}

/// By its file or its short name (GNU screen's file carries its version).
fn is_in(list: &[&str], p: &Proc) -> bool {
    list.contains(&file(p)) || list.contains(&p.comm.as_str())
}

/// A shell that runs something it was given.
fn runs_a_script(p: &Proc) -> bool {
    !p.who.typed_in && p.who.host.as_deref().is_some_and(|h| matches!(h, "Bash" | "Shell" | "Zsh" | "Fish" | "Ksh"))
}

/// The machinery around a game: what starts it, holds it and shows it, but is not it.
pub(super) fn around(p: &Proc) -> bool {
    let script = || p.who.script.as_deref().and_then(who::file_name).is_some_and(|s| matches!(s.as_str(), "proton" | "umu-run" | "umu_run.py" | "lutris-wrapper"));
    let f = file(p);
    p.who.launch.is_some()
        || runs_a_script(p)
        || script()
        || ["srt-", "pv-", "pressure-vessel", "steam-runtime-"].iter().any(|s| f.starts_with(s))
        || matches!(f, "bwrap" | "reaper" | "steam-launch-wrapper" | "gamescope" | "gamescope-wl" | "Xwayland" | "gamescopereaper" | "mangoapp" | "env" | "systemd-inhibit")
}

/// What the desktop entries say of a process: the app's name and whether it is a game, or nothing.
pub(super) type Known<'a> = dyn Fn(&Proc) -> Option<(&'a str, bool)> + 'a;

struct Tree<'a> {
    procs: &'a HashMap<u32, Proc>,
    /// The top process of everything a launcher started, and what it was asked to start.
    tops: HashMap<u32, (Launch, &'a [String])>,
    /// Apps of their own.
    apps: HashSet<u32>,
    /// Those of them that are not the Flatpak app whose group they sit in.
    foreign: HashSet<u32>,
    /// What a launcher started without a wrapper of its own (or the wrapper is gone), and whether it is a game.
    left: HashMap<u32, bool>,
    /// The scripts that started such a game: they are its machinery, not the launcher's.
    brings: HashMap<u32, u32>,
    /// An app and the script the desktop started it with.
    wraps: HashMap<u32, u32>,
}

impl Families {
    /// The family of `pid`: its lead.
    pub fn lead_of(&self, pid: u32) -> Option<u32> {
        self.of.get(&pid).copied()
    }

    pub fn get(&self, lead: u32) -> Option<&Family> {
        self.by_lead.get(&lead)
    }

    /// The game or program `lead` was noted to carry `other`: whether, and whether it surely closes with it.
    pub fn carried(&self, lead: u32, other: u32) -> Option<bool> {
        self.by_lead.get(&lead)?.carries.iter().find(|c| c.0 == other).map(|c| c.1)
    }

    /// Whether this is the gamescope around one game, and not one that is somebody's whole desktop.
    pub fn is_games_gamescope(&self, pid: u32) -> bool {
        self.nested.contains(&pid)
    }

    pub(super) fn of(procs: &HashMap<u32, Proc>, known: &Known) -> Families {
        let mut t = Tree { procs, tops: HashMap::new(), apps: HashSet::new(), foreign: HashSet::new(), left: HashMap::new(), brings: HashMap::new(), wraps: HashMap::new() };
        t.find_tops();
        t.find_apps(known);
        let mut groups: HashMap<Key, Vec<u32>> = HashMap::new();
        // What a launcher started, and what of it is not a part of the game.
        let mut sessions: HashMap<Key, (Vec<u32>, Vec<u32>)> = HashMap::new();
        let mut loose: Vec<u32> = Vec::new();
        for &pid in procs.keys() {
            match t.session(pid) {
                Some((key, own)) => {
                    let s = sessions.entry(key).or_default();
                    if own { s.1.push(pid) } else { s.0.push(pid) }
                }
                None => loose.push(pid),
            }
        }
        let mut cut: HashSet<u32> = t.apps.clone();
        for (key, (parts, mut others)) in sessions {
            let parts = t.sort_session(parts, &mut others, &mut groups);
            cut.extend(others);
            if !parts.is_empty() {
                groups.insert(key, parts);
            }
        }
        let mut strays: Vec<u32> = Vec::new();
        for pid in loose {
            let key = t.key(pid);
            if key == Key::Top(pid) && procs[&pid].exe_name.as_deref() == Some(CRASH_WATCHER) {
                strays.push(pid);
                continue;
            }
            groups.entry(key).or_default().push(pid);
        }
        for pid in strays {
            let folder = |p: &u32| procs[p].who.exe.as_deref().and_then(|e| e.parent());
            let apps: Vec<&Key> = groups.iter().filter(|(k, v)| matches!(k, Key::Top(_)) && v.iter().any(|p| folder(p).is_some() && folder(p) == folder(&pid) && t.realm(*p) == t.realm(pid))).map(|x| x.0).collect();
            // Two apps that share a folder (Electron's): it may be either's.
            let app = if let [one] = apps[..] { one.clone() } else { Key::Top(pid) };
            groups.entry(app).or_default().push(pid);
        }
        let shared = t.share_wine(&mut groups);
        let mut out = Families { nested: procs.iter().filter(|(p, x)| x.comm.starts_with("gamescope") && t.session(**p).is_some()).map(|x| *x.0).collect(), ..Families::default() };
        for (key, mut pids) in groups {
            pids.sort_by_key(|p| (procs[p].start, *p));
            let alone = !matches!(&key, Key::Prefix(..)) || !shared.contains_key(&key);
            t.split(key, pids, alone, &mut out);
        }
        // Whatever runs in a Wine folder ends with Wine's server.
        for users in shared.into_values() {
            let Some(base) = users.iter().find(|p| is_wines_own(&procs[p].who)).map(|p| out.of[p]) else { continue };
            let on_it: HashSet<u32> = users.iter().map(|p| out.of[p]).filter(|l| *l != base).collect();
            let Some(f) = out.by_lead.get_mut(&base) else { continue };
            f.carries.retain(|c| !on_it.contains(&c.0));
            f.carries.extend(on_it.into_iter().map(|l| (l, true)));
        }
        t.connect(&cut, &mut out);
        t.note_parts(&mut out);
        out
    }

    fn add(&mut self, kind: Kind, lead: u32, pids: &[u32], faces: Vec<u32>, carries: Vec<(u32, bool)>) {
        for p in pids {
            self.of.insert(*p, lead);
        }
        self.by_lead.insert(lead, Family { kind, lead, faces, carries, also: vec![], terminal: false });
    }
}

impl Tree<'_> {
    /// The parent, while it is a process of the same owner.
    fn parent(&self, pid: u32) -> Option<u32> {
        let p = self.procs.get(&pid)?;
        (p.ppid > 1 && self.procs.get(&p.ppid)?.uid == p.uid).then_some(p.ppid)
    }

    fn realm(&self, pid: u32) -> Realm {
        let p = &self.procs[&pid];
        (p.uid, p.who.unit.as_ref().map(|u| u.name.clone()))
    }

    fn find_tops(&mut self) {
        // The oldest first, so that every look finds the same.
        let mut launches: Vec<_> = self.procs.iter().filter_map(|(pid, p)| Some((p.start, *pid, p.who.launch.as_ref()?, p))).collect();
        launches.sort_unstable_by_key(|x| (x.0, x.1));
        for (_, pid, l, p) in launches {
            self.tops.insert(pid, (l.clone(), &p.who.asked));
            if !matches!(l, Launch::Steam(_)) {
                continue;
            }
            // What stands between Steam and the game (gamescope, an overlay, a script from the launch options) is the game's.
            let mut cur = pid;
            // The highest script right above the wrapper: still the game's when Steam itself is gone.
            let mut script = pid;
            for _ in 0..DEPTH {
                let Some(up) = self.parent(cur) else { break };
                let w = &self.procs[&up].who;
                if w.steam {
                    self.tops.entry(cur).or_insert_with(|| (l.clone(), &p.who.asked));
                    script = pid;
                    break;
                }
                if script == cur && runs_a_script(&self.procs[&up]) {
                    script = up;
                }
                // Another wrapper finds its own way up, and its own line says what it starts.
                if w.launch.is_some() {
                    break;
                }
                cur = up;
            }
            if script != pid {
                self.tops.entry(script).or_insert_with(|| (l.clone(), &p.who.asked));
            }
        }
    }

    fn find_apps(&mut self, known: &Known) {
        for (&pid, p) in self.procs {
            let w = &p.who;
            // A packed app (Flatpak, AppImage) is known by its package, whatever part of it this is.
            if (w.flatpak.is_some() || w.appimage.is_some()) && !w.steam && known(p).is_none_or(|k| !k.1) {
                self.apps.insert(pid);
            }
            // (A process that is ending has no file any more: it goes with the one that started it.)
            if w.exe.is_none() || w.steam || w.wine || around(p) {
                continue;
            }
            // The desktop starts an app in a group of its own; what the app starts there is not one more app.
            let listed = !self.is_games_own(w) && [BROWSERS, TERMINALS, EDITORS].iter().any(|l| is_in(l, p));
            let named = || !self.is_games_own(w) && known(p).map_or(p.leads_app, |k| !k.1);
            let left = self.left(pid);
            if left.is_some() || listed || named() {
                self.apps.insert(pid);
            }
            if left.is_some() || (listed && !w.exe.as_deref().is_some_and(|e| e.starts_with("/app"))) {
                self.foreign.insert(pid);
            }
            if let Some((game, scripts)) = left {
                self.left.insert(pid, game);
                for s in scripts.into_iter().filter(|_| game) {
                    let first = self.brings.entry(s).or_insert(pid);
                    *first = (*first).min(pid);
                }
            }
            // The script an app is started with is that app, when the app is what the group is named after.
            if let Some((up, q)) = self.parent(pid).map(|up| (up, &self.procs[&up])).filter(|(_, q)| q.leads_app && runs_a_script(q)) {
                let id = q.who.app.as_deref().unwrap_or_default().to_lowercase();
                let same = known(p).zip(known(q)).is_some_and(|(a, b)| a.0 == b.0 && !a.0.is_empty());
                if same || id == file(p).to_lowercase() || id.rsplit('.').next() == Some(file(p).to_lowercase().as_str()) {
                    self.wraps.insert(pid, up);
                }
            }
        }
    }

    /// The file that says where a program belongs: the Windows program, the script, or the program itself.
    fn path(&self, pid: u32) -> String {
        let w = &self.procs[&pid].who;
        w.windows.clone().or_else(|| w.script.as_deref().or(w.exe.as_deref()).map(|p| p.to_string_lossy().into_owned())).unwrap_or_default()
    }

    /// A program that hangs below a game launcher without a wrapper: no part of the launcher. Either the wrapper ended
    /// before it (Steam) or there never is one (Heroic). What a launcher itself runs is its own or the system's. The
    /// answer: whether it is a game, and the scripts that started it.
    fn left(&self, pid: u32) -> Option<(bool, Vec<u32>)> {
        let exe = self.procs[&pid].who.exe.as_deref()?;
        let system = ["/usr", "/bin", "/sbin", "/lib", "/lib64", "/app", "/nix", "/gnu"].iter().any(|d| exe.starts_with(d));
        if system || who::is_runtime(exe) || self.tops.contains_key(&pid) {
            return None;
        }
        // The scripts right above it, and then the launcher's own programs (Heroic's `legendary`).
        let (mut scripts, mut helpers) = (Vec::new(), Vec::new());
        let mut cur = pid;
        for _ in 0..DEPTH {
            let up = self.parent(cur).filter(|u| !self.tops.contains_key(u))?;
            let q = &self.procs[&up];
            if q.who.launcher {
                let own = |p: u32| {
                    let w = &self.procs[&p].who;
                    (w.appimage.is_some() && w.appimage == q.who.appimage) || who::lies_with(&self.path(p), &self.path(up))
                };
                let game = !q.who.steam || self.is_games_own(&self.procs[&pid].who);
                return (q.who.steam && helpers.is_empty() || !q.who.steam && !own(pid) && helpers.iter().all(|h| own(*h))).then_some((game, scripts));
            }
            if !around(q) {
                helpers.push(up);
            } else if helpers.is_empty() {
                scripts.push(up);
            }
            cur = up;
        }
        None
    }

    /// The program that `pid` is part of though it runs in the group of a Flatpak app: something that is not the app's,
    /// or what somebody typed into a shell inside it.
    fn out_of_package(&self, pid: u32) -> Option<u32> {
        let package = &self.procs[&pid].who.flatpak;
        let mut found: Option<u32> = None;
        let mut cur = pid;
        for _ in 0..DEPTH {
            if self.foreign.contains(&cur) {
                match found {
                    Some(a) if !self.same_app(a, cur) => break,
                    _ => found = Some(cur),
                }
            }
            let Some(up) = self.parent(cur).filter(|u| self.procs[u].who.flatpak == *package) else { break };
            if self.is_command(cur) {
                return found.or(Some(cur));
            }
            cur = up;
        }
        found
    }

    /// Whether one of two processes of apps is only a part of the other's app: the same program, or one from its folder.
    fn same_app(&self, a: u32, b: u32) -> bool {
        let (a, b) = (&self.procs[&a].who, &self.procs[&b].who);
        let folder = |w: &Ident| w.exe.as_deref().and_then(|e| e.parent()).filter(|d| !d.file_name().is_none_or(|n| matches!(n.to_str(), Some("bin" | "sbin" | "lib" | "libexec")))).map(PathBuf::from);
        a.script == b.script && a.exe.is_some() && (a.exe == b.exe || (a.host.is_none() && folder(a).is_some() && folder(a) == folder(b)))
    }

    /// What a launcher started that `pid` is below of, and whether an app of its own stands in between.
    fn session(&self, pid: u32) -> Option<(Key, bool)> {
        if self.tops.is_empty() {
            return None;
        }
        let mut cur = pid;
        let mut apps: Vec<u32> = Vec::new();
        for _ in 0..DEPTH {
            if let Some((l, asked)) = self.tops.get(&cur) {
                let top = &self.procs[&cur].who;
                // The very program the launcher was asked to start is the game, unless it is one that never is.
                let other = |a: &u32| {
                    let p = &self.procs[a];
                    let w = &p.who;
                    let never = [BROWSERS, TERMINALS, EDITORS].iter().any(|l| is_in(l, p));
                    let packed_alike = (w.flatpak.is_some() && w.flatpak == top.flatpak) || (w.appimage.is_some() && w.appimage == top.appimage);
                    let names = [w.exe_file(), w.script.as_deref().and_then(who::file_name), w.appimage.as_deref().and_then(who::file_name), w.flatpak.clone()];
                    never || !(packed_alike || names.iter().flatten().any(|n| asked.contains(&n.to_lowercase())))
                };
                return Some((Key::Session(self.realm(pid), l.clone()), apps.iter().any(other)));
            }
            let w = &self.procs.get(&cur)?.who;
            if w.steam {
                return None;
            }
            if self.apps.contains(&cur) {
                apps.push(cur);
            }
            cur = self.parent(cur)?;
        }
        None
    }

    /// One session: the apps in it get groups of their own (`others`), and what is left is the game. When nothing but
    /// machinery is left (the game is over, or there never was one) it goes to the first app it stands above.
    fn sort_session(&self, mut parts: Vec<u32>, others: &mut Vec<u32>, groups: &mut HashMap<Key, Vec<u32>>) -> Vec<u32> {
        let asked = parts.iter().filter_map(|p| self.tops.get(p)).flat_map(|t| t.1).any(|a| TERMINALS.contains(&a.as_str()));
        // A program that belongs to no game's folder may be a job somebody started in a terminal: when a terminal was
        // what the launcher started, or when one was open before it. A shell to type in is never the game's.
        let since = others.iter().map(|p| &self.procs[p]).filter(|p| is_in(TERMINALS, p)).map(|p| p.start).min();
        let job = |p: &Proc| p.who.typed_in || ((asked || since.is_some_and(|s| p.start > s)) && !around(p) && !self.is_games_own(&p.who));
        let jobs: HashSet<u32> = parts.iter().copied().filter(|p| job(&self.procs[p])).collect();
        parts.retain(|p| !jobs.contains(p));
        for pid in others.iter() {
            groups.entry(self.key(*pid)).or_default().push(*pid);
        }
        for &pid in &jobs {
            let mut top = pid;
            for _ in 0..DEPTH {
                let Some(up) = self.parent(top).filter(|u| jobs.contains(u) && !self.procs[u].who.typed_in) else { break };
                top = up;
            }
            groups.entry(Key::Top(top)).or_default().push(pid);
        }
        others.extend(jobs);
        let first = others.iter().copied().min_by_key(|p| (self.procs[p].start, *p));
        let Some(app) = first.filter(|_| parts.iter().all(|p| around(&self.procs[p]))) else { return parts };
        let to = groups.iter().find(|(_, v)| v.contains(&app)).map_or(Key::Top(app), |x| x.0.clone());
        let mut above: HashSet<u32> = HashSet::new();
        let mut cur = app;
        while let Some(up) = self.parent(cur).filter(|u| above.insert(*u)) {
            cur = up;
        }
        for pid in parts {
            // A script beside the app is a job of its own; gamescope's X server and the like are not.
            let key = if above.contains(&pid) || !runs_a_script(&self.procs[&pid]) || self.tops.contains_key(&pid) { to.clone() } else { Key::Top(pid) };
            groups.entry(key).or_default().push(pid);
        }
        Vec::new()
    }

    /// Wine folders that more than one program uses: Wine's server and services become a group of their own there, whoever
    /// started them. The answer: per such group, every Windows process in the folder.
    fn share_wine(&self, groups: &mut HashMap<Key, Vec<u32>>) -> HashMap<Key, Vec<u32>> {
        type Folder<'a> = (u32, &'a Option<PathBuf>);
        let mut users: HashMap<Folder, HashMap<Key, Vec<u32>>> = HashMap::new();
        for (key, pids) in groups.iter().filter(|g| matches!(g.0, Key::Session(..) | Key::Prefix(..))) {
            for pid in pids.iter().filter(|p| self.procs[p].who.wine) {
                let p = &self.procs[pid];
                users.entry((p.uid, &p.who.prefix)).or_default().entry(key.clone()).or_default().push(*pid);
            }
        }
        let mut shared = HashMap::new();
        for ((uid, folder), by) in users {
            let mut games: Vec<&Key> = by.keys().filter(|k| matches!(k, Key::Session(..))).collect();
            let of_nobody: Vec<&Key> = by.keys().filter(|k| matches!(k, Key::Prefix(..))).collect();
            let alone = of_nobody.iter().flat_map(|k| &by[*k]).all(|p| is_wines_own(&self.procs[p].who));
            if games.is_empty() || (of_nobody.is_empty() && games.len() == 1) {
                continue;
            }
            if games.len() == 1 && alone {
                // Only the server hangs elsewhere: it is the one game's, when the folder says so.
                if folder.is_some() {
                    for k in of_nobody {
                        let more = groups.remove(k).unwrap_or_default();
                        groups.entry(games[0].clone()).or_default().extend(more);
                    }
                }
                continue;
            }
            let own = Key::Prefix((uid, None), folder.clone());
            games.extend(of_nobody.into_iter().filter(|k| **k != own));
            for k in games {
                let Some(v) = groups.get_mut(k) else { continue };
                let (wines, rest): (Vec<u32>, Vec<u32>) = v.iter().partition(|p| self.procs[p].who.prefix == *folder && is_wines_own(&self.procs[p].who));
                *v = rest;
                groups.entry(own.clone()).or_default().extend(wines);
            }
            shared.insert(own, by.into_values().flatten().collect());
        }
        groups.retain(|_, v| !v.is_empty());
        shared
    }

    /// A game's own program: a Windows one, or one from a Steam library that is not part of Steam's runtimes.
    fn is_games_own(&self, w: &Ident) -> bool {
        w.wine || w.exe.as_deref().is_some_and(|e| {
            let s = e.to_string_lossy();
            s.contains("/steamapps/common/") && !s.contains("/SteamLinuxRuntime") && !s.contains("/common/Proton")
        })
    }

    /// The group a process names by itself, wherever it hangs.
    fn own_key(&self, pid: u32) -> Option<Key> {
        let w = &self.procs[&pid].who;
        if w.wine {
            Some(Key::Prefix(self.realm(pid), w.prefix.clone()))
        } else if let Some(id) = &w.flatpak {
            Some(Key::Flatpak(self.realm(pid), id.clone()))
        } else if w.steam {
            Some(Key::Steam(self.realm(pid)))
        } else {
            w.appimage.as_ref().map(|a| Key::AppImage(self.realm(pid), a.clone()))
        }
    }

    fn key(&self, pid: u32) -> Key {
        let p = &self.procs[&pid];
        if (pid == 2 || p.ppid == 2) && self.procs.get(&2).is_some_and(|k| k.comm == "kthreadd") {
            return Key::Kernel;
        }
        if let Some(game) = self.brings.get(&pid) {
            return Key::Top(*game);
        }
        match self.own_key(pid) {
            Some(k @ Key::Flatpak(..)) => return self.out_of_package(pid).map_or(k, Key::Top),
            Some(k) => return k,
            None => {}
        }
        let mut cur = pid;
        // The app of its own that this process is part of: the nearest one, up to that app's first process.
        let mut app = self.apps.contains(&pid).then_some(pid);
        for _ in 0..DEPTH {
            let Some(up) = self.parent(cur) else { break };
            let (c, q) = (&self.procs[&cur], &self.procs[&up]);
            // A shell ends the way up, unless it is a service's own script: that is one thing with what it runs.
            let one_service = c.who.unit.is_some() && c.who.unit == q.who.unit && q.who.host.is_some();
            if self.wraps.get(&cur) == Some(&up) {
                (app, cur) = (Some(up), up);
                continue;
            }
            if (STOPPERS.contains(&q.comm.as_str()) || self.is_command(cur)) && !one_service {
                break;
            }
            match self.own_key(up) {
                Some(_) if app.is_some() => break,
                Some(_) => return self.key(up),
                None => {}
            }
            if let (Some(game), None) = (self.brings.get(&up), app) {
                return Key::Top(*game);
            }
            if self.apps.contains(&up) {
                match app {
                    Some(a) if !self.same_app(a, up) => break,
                    _ => app = Some(up),
                }
            }
            cur = up;
        }
        Key::Top(app.unwrap_or(cur))
    }

    /// One group becomes one family, or a base that others stand on: a launcher and its games, a game and the tools
    /// that run with it, Wine and the programs in it. `alone`: nothing outside the group uses its Wine folder.
    fn split(&self, key: Key, pids: Vec<u32>, alone: bool, out: &mut Families) {
        let lead = pids[0];
        let launch = match key {
            Key::Top(top) if self.left.get(&top) == Some(&true) => return out.add(Kind::Run { launch: None, game: true, whole: true }, top, &pids, vec![top], vec![]),
            Key::Top(top) => return out.add(Kind::Plain, top, &pids, vec![top], vec![]),
            Key::Kernel => return out.add(Kind::Kernel, 2, &pids, vec![], vec![]),
            Key::Steam(_) => return out.add(Kind::Steam, lead, &pids, vec![], vec![]),
            Key::Flatpak(_, id) => return out.add(Kind::Flatpak(id), lead, &pids, vec![], vec![]),
            Key::AppImage(_, file) => return out.add(Kind::AppImage(file), lead, &pids, vec![], vec![]),
            Key::Session(_, l) => Some(l),
            Key::Prefix(..) => None,
        };
        // A game Steam knows. A shortcut's number says nothing about what runs behind it.
        let in_steam = matches!(&launch, Some(Launch::Steam(n)) if !crate::games::summary::is_shortcut_number(n));
        let who = |p: &u32| &self.procs[p].who;
        // Beside a game that was started by a launcher, what somebody started in its Wine folder is a tool.
        let game = launch.is_some() || (alone && pids.iter().any(|p| who(p).gaming || who(p).steam_app.is_some()));
        let path = |p: &u32| who(p).windows.as_deref().unwrap_or_default();
        // The programs, in the order they were started, each with all its processes.
        let (mut launchers, mut programs, mut helpers) = (Vec::new(), Vec::<Vec<u32>>::new(), Vec::new());
        for pid in &pids {
            let Some(w) = &who(pid).windows else { continue };
            match who::part_of(w) {
                Part::Launcher(name) => launchers.push((name, *pid)),
                Part::Program => match programs.iter_mut().find(|v| v.iter().any(|q| who::same_program(path(q), w))) {
                    Some(v) => v.push(*pid),
                    None => programs.push(vec![*pid]),
                },
                Part::Helper => helpers.push(*pid),
                Part::System => {}
            }
        }
        let biggest = |mut v: Vec<u32>| {
            v.sort_by_key(|p| (std::cmp::Reverse(self.procs[p].mem), *p));
            v
        };
        // The folder of what was started: Steam's library says which it is, or the line it was started with. Where
        // neither can (Lutris), it is the program that came first. It stays the same for as long as that program runs.
        let asked: Vec<&String> = pids.iter().filter_map(|p| self.tops.get(p)).flat_map(|t| t.1).collect();
        let meant = |p: &u32| {
            let w = path(p);
            (in_steam && who::in_library(w)) || asked.iter().any(|a| w.to_lowercase().rsplit(['\\', '/']).next() == Some(a.as_str()) || (a.contains('\\') && who::same_program(a, w)))
        };
        let told = in_steam || asked.iter().any(|a| a.ends_with(".exe"));
        // What a launcher calls the game may fit one of them.
        let title = match &launch {
            Some(Launch::Lutris(t)) => t.clone(),
            _ => String::new(),
        };
        let fits = |v: &Vec<u32>| v.iter().any(|p| who::fits(&who::windows_stem(path(p)), &title));
        let main = programs.iter().position(|v| if told { v.iter().any(meant) } else { fits(v) }).or_else(|| (!told && !programs.is_empty()).then_some(0));
        let main = main.filter(|_| if launch.is_some() { in_steam || launchers.is_empty() } else { alone && launchers.is_empty() && programs.len() == 1 });
        let faces = main.map(|m| programs.remove(m));
        // Beside a game from Steam another folder's program is a tool; where the game is not found it may be the game.
        let tools = in_steam && faces.is_some();
        // Its own store launcher is what a game from Steam brings along; anywhere else the launcher is what was started.
        let base = launchers.first().map(|l| l.0).filter(|_| !in_steam);
        let brought: Vec<&'static str> = { let mut v: Vec<_> = launchers.iter().map(|l| l.0).filter(|n| Some(*n) != base).collect(); v.sort_unstable(); v.dedup(); v };
        if programs.is_empty() && brought.is_empty() {
            let kind = match base {
                Some(name) => Kind::Launcher(name),
                None if launch.is_none() && faces.is_none() => Kind::Wine,
                None => Kind::Run { launch, game, whole: true },
            };
            let faces = faces.map_or_else(|| self.without_wine(&pids, &asked, in_steam, &title), biggest);
            return out.add(kind, lead, &pids, faces, vec![]);
        }
        let mut taken: HashSet<u32> = HashSet::new();
        let mut carries = Vec::new();
        let sure = pids.iter().any(|p| is_wines_own(who(p)));
        for mut own in programs {
            let faces = biggest(own.clone());
            own.extend(helpers.iter().filter(|h| !taken.contains(h) && faces.iter().any(|p| who::lies_with(path(h), path(p)))));
            own.sort_by_key(|p| (self.procs[p].start, *p));
            taken.extend(&own);
            carries.push((own[0], sure));
            let kind = Kind::Run { launch: launch.clone().filter(|_| !in_steam), game: !tools && (game || !launchers.is_empty()), whole: false };
            out.add(kind, own[0], &own, faces, vec![]);
        }
        for name in brought {
            let own: Vec<u32> = launchers.iter().filter(|l| l.0 == name).map(|l| l.1).collect();
            taken.extend(&own);
            carries.push((own[0], sure));
            out.add(Kind::Launcher(name), own[0], &own, vec![], vec![]);
        }
        let rest: Vec<u32> = pids.into_iter().filter(|p| !taken.contains(p)).collect();
        let Some(&lead) = rest.first() else { return };
        let kind = match base {
            Some(name) => Kind::Launcher(name),
            _ if launch.is_some() => Kind::Run { launch, game, whole: true },
            _ => Kind::Wine,
        };
        out.add(kind, lead, &rest, faces.map(biggest).unwrap_or_default(), carries);
    }

    /// The game among what a launcher started, where it is no Windows program: what the launcher was asked to start, what
    /// lies in Steam's library, what fits the title, or else what came first. Nothing when the game is over.
    fn without_wine(&self, pids: &[u32], asked: &[&String], in_steam: bool, title: &str) -> Vec<u32> {
        let w = |p: &u32| &self.procs[p].who;
        let may: Vec<u32> = pids.iter().copied().filter(|p| !w(p).wine && !around(&self.procs[p]) && w(p).exe.is_some() && !who::is_runtime(self.path(*p).as_ref()) && !is_in(WEB_HELPERS, &self.procs[p])).collect();
        let name = |p: &u32| who::file_name(self.path(*p).as_ref()).unwrap_or_default().to_lowercase();
        let main = may.iter().find(|p| asked.iter().any(|a| **a == name(p)))
            .or_else(|| may.iter().find(|p| self.is_games_own(w(p))))
            .or_else(|| may.iter().find(|p| who::fits(&name(p), title)))
            .or_else(|| may.first().filter(|_| !in_steam));
        main.map(|m| [*m].into_iter().chain(may.iter().copied().filter(|p| p != m && w(p).script.is_none() && who::lies_with(&self.path(*p), &self.path(*m)))).collect()).unwrap_or_default()
    }

    /// Notes which rows are terminals and, for games and what starts them, the parts that are neither theirs nor what
    /// games run in: they end with them, so the question names them.
    fn note_parts(&self, out: &mut Families) {
        let mut rows: HashMap<u32, Vec<u32>> = HashMap::new();
        for (&pid, &lead) in &out.of {
            rows.entry(lead).or_default().push(pid);
        }
        let parents: HashSet<u32> = self.procs.values().map(|p| p.ppid).collect();
        for (lead, mut pids) in rows {
            let Some(f) = out.by_lead.get_mut(&lead) else { continue };
            let packed = matches!(f.kind, Kind::Flatpak(_) | Kind::AppImage(_));
            f.terminal = matches!(f.kind, Kind::Plain) && (self.procs[&lead].who.typed_in || is_in(TERMINALS, &self.procs[&lead])) || packed && pids.iter().any(|p| is_in(TERMINALS, &self.procs[p]));
            let starts_games = |p: &u32| self.procs[p].who.launcher;
            match f.kind {
                Kind::Steam | Kind::Launcher(_) | Kind::Wine | Kind::Run { game: true, .. } => {}
                Kind::Plain | Kind::Flatpak(_) | Kind::AppImage(_) if pids.iter().any(starts_games) => {}
                _ => continue,
            }
            pids.sort_by_key(|p| (self.procs[p].start, *p));
            // What the row is: the game's own programs, or the launcher's.
            let own: Vec<u32> = if f.faces.is_empty() || matches!(f.kind, Kind::Plain) { pids.iter().copied().filter(starts_games).collect() } else { f.faces.clone() };
            // What a script started is why the script is there.
            let mut above: HashSet<u32> = HashSet::new();
            for p in pids.iter().filter(|p| own.contains(p) || **p == lead || self.procs[p].who.wine || self.procs[p].who.launch.is_some()) {
                let mut cur = *p;
                while let Some(up) = self.parent(cur).filter(|u| above.insert(*u)) {
                    cur = up;
                }
            }
            let mut found: Vec<(u32, u64)> = Vec::new();
            for pid in pids {
                let p = &self.procs[&pid];
                if self.is_part(pid, &own, &above, parents.contains(&pid)) {
                    continue;
                }
                // The helpers of such a program are not told beside it.
                let its = |q: &u32| p.who.script.is_none() && self.procs[q].who.script.is_none() && (self.same_app(*q, pid) || (p.who.host.is_none() && who::lies_with(&self.path(pid), &self.path(*q))));
                match found.iter_mut().find(|x| its(&x.0)) {
                    Some(x) => x.1 += p.mem,
                    None => found.push((pid, p.mem)),
                }
            }
            f.also = found;
        }
    }

    /// Whether a process is a part of the game or launcher that `own` are the programs of, or of what games run in.
    fn is_part(&self, pid: u32, own: &[u32], above: &HashSet<u32>, has_children: bool) -> bool {
        let p = &self.procs[&pid];
        let w = &p.who;
        // One that is ending has neither a file nor memory any more.
        if own.contains(&pid) || w.launch.is_some() || w.steam || w.typed_in || (w.exe.is_none() && p.mem == 0) {
            return true;
        }
        let path = self.path(pid);
        let in_folder = || own.iter().any(|o| who::lies_with(&path, &self.path(*o)));
        if w.wine {
            // Only a tool that was unpacked to a folder for temporary files is told by nobody else.
            return w.windows.as_deref().is_none_or(|x| who::part_of(x) != Part::Helper || who::is_games_helper(x)) || in_folder();
        }
        let packed = || own.iter().chain(above).any(|o| {
            let q = &self.procs[o].who;
            (w.appimage.is_some() && w.appimage == q.appimage) || (w.flatpak.is_some() && w.flatpak == q.flatpak && w.exe.as_deref().is_some_and(|e| e.starts_with("/app")))
        });
        let runtime = || !path.is_empty() && who::is_runtime(path.as_ref());
        if runs_a_script(p) {
            return above.contains(&pid) || (w.script.is_none() && has_children) || (w.script.is_some() && (runtime() || in_folder())) || packed();
        }
        // Electron's helpers carry no app of their own.
        let engine = || w.host.as_deref() == Some("Electron") && w.script.is_none();
        around(p) || is_in(WEB_HELPERS, p) || runtime() || in_folder() || packed() || engine()
    }

    /// Whether a shell somebody types in, or a terminal itself, started this directly. What that starts in turn is not
    /// one: a build would change the answer every second.
    fn is_command(&self, pid: u32) -> bool {
        let p = &self.procs[&pid];
        let Some(q) = self.procs.get(&p.ppid).filter(|q| q.who.typed_in || is_in(TERMINALS, q)) else { return false };
        let ending = p.who.exe.is_none() && p.mem == 0;
        // Some terminals keep a helper of their own beside the shells.
        let its_own = self.same_app(pid, p.ppid) || (!q.who.typed_in && (file(p).starts_with(file(q)) || (file(p) == "kitten" && file(q) == "kitty")));
        !p.who.typed_in && !ending && !its_own
    }

    /// Notes, for every program that others hang below, which of them were started from it: the games, the apps (`cut`)
    /// that have a row of their own, and the commands in a terminal. Bare shells are not told.
    fn connect(&self, cut: &HashSet<u32>, out: &mut Families) {
        let commands: HashSet<u32> = self.procs.keys().copied().filter(|p| self.is_command(*p)).collect();
        let told: HashSet<u32> = cut.iter().chain(&commands).map(|p| out.of[p]).filter(|l| !self.procs[l].who.typed_in).collect();
        let keeper = |p: u32| is_in(KEEPERS, &self.procs[&p]);
        let mut found: BTreeMap<u32, BTreeMap<u32, bool>> = BTreeMap::new();
        for (&pid, &lead) in &out.of {
            if matches!(out.by_lead[&lead].kind, Kind::Kernel) || (matches!(out.by_lead[&lead].kind, Kind::Plain) && !told.contains(&lead)) {
                continue;
            }
            let mut cur = pid;
            // tmux and the like go on without the window they are shown in, and so does what runs in them.
            let mut kept = keeper(pid);
            for i in 0..DEPTH {
                // (A command that runs as somebody else, as below `sudo`, ends with the terminal too.)
                let typed = (i == 0 && commands.contains(&pid)).then(|| self.procs[&pid].ppid);
                let Some(up) = typed.or_else(|| self.parent(cur)) else { break };
                if is_critical_comm(&self.procs[&up].comm) {
                    break;
                }
                let above = out.of[&up];
                // Lutris's wrapper ends everything below it when it is asked to end.
                let ends = matches!(self.procs[&up].who.launch, Some(Launch::Lutris(_)));
                if above != lead && (ends || !kept) {
                    *found.entry(above).or_default().entry(lead).or_default() |= ends;
                }
                kept |= keeper(up);
                cur = up;
            }
        }
        // What runs inside a launcher closes with it, so it hangs on whatever the launcher hangs on. A Wine that several
        // programs share is told by them.
        let shared: HashSet<u32> = out.by_lead.values().filter(|f| f.kind == Kind::Wine && !f.carries.is_empty()).map(|f| f.lead).collect();
        let inner: HashMap<u32, Vec<u32>> = out.by_lead.values().map(|f| (f.lead, f.carries.iter().filter(|c| c.1).map(|c| c.0).collect())).collect();
        for (above, below) in found {
            let mut all: BTreeMap<u32, bool> = BTreeMap::new();
            for (b, ends) in below {
                for x in inner[&b].iter().copied().chain([b]).filter(|x| *x != above && !shared.contains(x)) {
                    *all.entry(x).or_default() |= ends;
                }
            }
            let Some(f) = out.by_lead.get_mut(&above) else { continue };
            // A game does not count what it is made of: a launcher that lives in the same Wine folder is above it.
            let known: HashSet<u32> = f.carries.iter().map(|c| c.0).collect();
            f.carries.extend(all.into_iter().filter(|b| !known.contains(&b.0)));
        }
        for f in out.by_lead.values_mut() {
            let lead = f.lead;
            // Two halves of one Wine folder are often each other's parent: only the launcher carries the game.
            f.carries.retain(|c| !inner.get(&c.0).is_some_and(|v| v.contains(&lead)));
            f.carries.sort_unstable();
        }
    }
}

/// Wine's server and Windows' own services: they serve every program in their Wine folder.
fn is_wines_own(w: &Ident) -> bool {
    w.wine && w.windows.as_deref().is_none_or(|p| who::part_of(p) == Part::System)
}

#[cfg(test)]
#[path = "family_tests.rs"]
mod tests;
