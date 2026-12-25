//! "What's using it right now": programs ranked by processor or memory use, and
//! asking one to close. Reads a /proc-shaped tree, so tests run on a fixture.
//! Who a process is: `who`; which belong together: `family`; what a program is called: `book`.

pub mod book;
pub mod family;
pub mod who;

use book::{Book, Named};
use family::Families;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use who::Ident;

/// A program that the question names before another one is closed.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Carried {
    pub name: String,
    pub game: bool,
    /// The desktop knows it as an app: named however long the list is.
    pub app: bool,
    /// It closes with it for certain (it lives inside it), not only perhaps.
    pub ends: bool,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct ProgramUse {
    /// Opaque token for this listing; the only thing `end_program` accepts.
    pub id: String,
    /// Stable between listings (the app-root pid), for the window to match rows.
    pub key: String,
    pub name: String,
    /// Number of processes folded into this row.
    pub parts: usize,
    #[serde(skip)]
    pub pids: Vec<u32>,
    /// Start time of each pid (parallel to `pids`), to spot a reused pid.
    #[serde(skip)]
    pub starts: Vec<u64>,
    /// Share of the whole machine, 0..100.
    pub cpu_pct: f32,
    /// Sum of PSS when readable, else RSS.
    pub mem_bytes: u64,
    /// True when the owner may end it from Lunaris.
    pub mine: bool,
    /// Part of the running desktop session; never endable from here.
    pub critical: bool,
    /// This row holds Lunaris itself (it closes through Quit, never from a list).
    pub own: bool,
    /// A fingerprint of the exact set of processes (with start times) folded into this row: the window compares it
    /// before closing, so what is ended is what the confirmation named.
    pub fingerprint: String,
    /// The distinct names of the parts (at most eight), for "It now has N parts: ...".
    pub part_names: Vec<String>,
    /// The program file's name (or short name) of the row's top process; for matching desktop entries. Not sent to the window.
    #[serde(skip)]
    pub exe: String,
    /// Busy now only: the desktop knows it as an app (it has a desktop entry) or it had a window earlier in this session.
    pub known_app: bool,
    /// A background service started by the user's service manager (not a launched app). Never closable here.
    pub service: bool,
    /// Busy now only (`busy::decorate`): graphics memory in use, bytes; `None` when it cannot be read.
    pub gpu_mem_bytes: Option<u64>,
    /// Busy now only: bytes read from / written to disk per second; `None` when it cannot be read.
    pub disk_read_bps: Option<u64>,
    pub disk_write_bps: Option<u64>,
    /// Busy now only: whether the program owns a window; `None` when the desktop cannot say.
    pub has_window: Option<bool>,
    /// A running game: what is not saved in it is lost when it closes.
    pub game: bool,
    /// The name to write down, where `name` is a script's own file (which only the screen should show).
    #[serde(skip)]
    pub kept_name: Option<String>,
    /// What runs from this program (the games started from a launcher), named before it is closed; the biggest first.
    pub carries: Vec<Carried>,
    /// Parts of this row that are programs of their own (what a game's start options bring along); the biggest first.
    pub also: Vec<Carried>,
    /// What really runs under the name a launcher gave this row, when that is another name.
    pub inside: Option<String>,
    /// A terminal or a shell somebody types in: what it carries are the commands that run in it.
    pub terminal: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum By {
    Cpu,
    Memory,
    /// The Busy now page's own listings (ordered like `Cpu`; the page sorts them itself).
    Busy,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EndResult {
    Ended,
    StillRunning,
    NotAllowed,
}

#[derive(Clone, Debug)]
struct Proc {
    ppid: u32,
    uid: u32,
    comm: String,
    exe_name: Option<String>,
    jiffies: u64,
    mem: u64,
    start: u64,
    who: Arc<Ident>,
    /// The first process of the group the desktop made for an app: the others in it are not that app.
    leads_app: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ProcSnapshot {
    procs: HashMap<u32, Proc>,
    total_jiffies: u64,
    self_pid: u32,
    /// Which processes belong together (a cheap snapshot only knows who is whose parent).
    families: Families,
}

impl ProcSnapshot {
    /// Every process name (the short name and the program file's name), for "is X running".
    pub fn running_names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.procs.values().flat_map(|p| [Some(p.comm.clone()), p.exe_name.clone()]).flatten().filter(|n| !n.is_empty()).collect();
        v.sort();
        v.dedup();
        v
    }
}

/// A running program as the Apps page sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct RunningProgram {
    pub path: PathBuf,
    /// Part of the running desktop (the same rule the Overview uses to protect it).
    pub desktop: bool,
}

/// Parents that end the walk up: the program below them is the "app root".
const STOPPERS: &[&str] = &[
    "systemd", "Hyprland", "hyprland", "bash", "zsh", "fish", "sh", "dash", "nu", "kitty", "foot", "alacritty", "wezterm", "wezterm-gui", "konsole",
    "gnome-terminal-", "xterm", "quickshell", "qs", "tmux", "tmux: server",
];

/// Executable names that are part of the running session.
const CRITICAL: &[&str] = &[
    "Hyprland", "hyprland", "sway", "river", "niri", "gnome-shell", "kwin_wayland", "kwin_x11", "Xwayland", "Xorg", "systemd", "(sd-pam)", "dbus-daemon",
    "dbus-broker", "dbus-broker-launch", "pipewire", "pipewire-pulse", "wireplumber", "quickshell", "qs", "greetd", "sddm", "gdm", "login",
    "hyprpolkitagent", "awww-daemon", "xembedsniproxy", "gnome-keyring-daemon", "ssh-agent", "gpg-agent", "hypridle", "hyprlock", "hyprpaper", "swww-daemon", "waybar", "mako", "swaync", "dunst",
    "xdg-document-portal", "xdg-permission-store", "dconf-service", "swayidle", "swaybg", "swayosd-server", "wlsunset", "gammastep", "hyprsunset", "kanshi",
    "wl-paste", "cliphist", "wl-clip-persist",
];

fn is_critical_name(n: &str) -> bool {
    CRITICAL.contains(&n) || n.starts_with("xdg-desktop-portal") || n.starts_with("at-spi") || n.starts_with("gvfsd") || (n.contains("polkit") && n.contains("agent"))
}

/// The kernel keeps only the first 15 bytes of a process name (`comm`).
const COMM_LEN: usize = 15;

fn truncated(n: &str) -> &str {
    let mut end = n.len().min(COMM_LEN);
    while !n.is_char_boundary(end) {
        end -= 1;
    }
    &n[..end]
}

/// Like `is_critical_name`, for a `comm` that may be cut to 15 characters:
/// also matches each critical name cut the same way, and the cut prefix entries.
#[cfg(test)]
pub(crate) fn is_critical_comm_pub(comm: &str) -> bool {
    is_critical_comm(comm)
}

fn is_critical_comm(comm: &str) -> bool {
    is_critical_name(comm)
        || CRITICAL.iter().any(|c| truncated(c) == comm)
        || comm.starts_with(truncated("xdg-desktop-portal"))
        // "polkit-gnome-authentication-agent-1" is cut before "agent"
        || (comm.len() >= COMM_LEN && comm.contains("polkit"))
}

pub(crate) fn page_size() -> u64 {
    // SAFETY: sysconf has no preconditions.
    let p = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if p > 0 { p as u64 } else { 4096 }
}

/// Reads every process under `root` (normally `/proc`).
pub fn snapshot(root: &Path) -> ProcSnapshot {
    snapshot_with(root, page_size(), std::process::id())
}

pub fn snapshot_with(root: &Path, page: u64, self_pid: u32) -> ProcSnapshot {
    let mine = uid_of(&root.join(self_pid.to_string()));
    let s = snapshot_using(root, page, self_pid, &mut |s| {
        let who = who::read(s.dir, s.pid, s.comm, mine == Some(s.uid));
        (who.exe_file(), pss_of(s.dir).unwrap_or(s.rss), Arc::new(who))
    });
    grouped(s, &|_| None)
}

/// Finds what belongs together, once per snapshot. `known`: what the desktop entries say of a process.
fn grouped(mut s: ProcSnapshot, known: &family::Known) -> ProcSnapshot {
    let outside = |p: &Proc| s.procs.get(&p.ppid).is_none_or(|up| up.who.app != p.who.app);
    let mut leads: Vec<u32> = s.procs.iter().filter(|(_, p)| p.who.app.is_some() && p.who.is_app != Some(false) && outside(p)).map(|x| *x.0).collect();
    // Where nothing says which one is the app it is the oldest; the others left its side.
    leads.sort_unstable_by_key(|p| (s.procs[p].who.is_app.is_none(), s.procs[p].start, *p));
    let mut taken = std::collections::HashSet::new();
    leads.retain(|p| taken.insert((s.procs[p].uid, s.procs[p].who.app.clone())) || s.procs[p].who.is_app == Some(true));
    for pid in leads {
        s.procs.entry(pid).and_modify(|p| p.leads_app = true);
    }
    s.families = Families::of(&s.procs, known);
    s
}

fn uid_of(dir: &Path) -> Option<u32> {
    std::fs::read_to_string(dir.join("status")).ok()?.lines().find_map(|l| l.strip_prefix("Uid:"))?.split_whitespace().next()?.parse().ok()
}

/// Like `snapshot_with`, without the expensive per-process memory walk: memory is the resident size.
/// For checks that only need to know who is who (ending a program).
pub fn snapshot_cheap(root: &Path, page: u64, self_pid: u32) -> ProcSnapshot {
    grouped(snapshot_using(root, page, self_pid, &mut |s| (exe_name_of(s.dir), s.rss, Arc::default())), &|_| None)
}

/// Per-process facts that are costly to read and change slowly, kept between two looks: the program file's name and
/// the precise (proportional) memory figure. An entry is read again after `SLOW_REFRESH` (staggered by pid so the
/// refreshes do not all land on one tick); the cheap resident size is read on every look. Small processes never
/// get the precise figure at all.
#[derive(Default)]
pub struct ProcCache {
    entries: HashMap<(u32, u64), SlowFacts>,
    /// Files read for the slow facts since the cache was made (for tests and the timing log).
    pub slow_reads: u64,
}

struct SlowFacts {
    who: Arc<Ident>,
    /// The short name `who` was read under: another one means the process became another program.
    comm: String,
    /// Read a second time: a process is often put in its own control group only after it started.
    settled: bool,
    pss: Option<u64>,
    at: std::time::Instant,
}

/// How long the slow facts of a process stay as read.
pub const SLOW_REFRESH: Duration = Duration::from_secs(10);
/// Below this resident size the resident figure is used as it is.
const PRECISE_FROM: u64 = 24 * 1024 * 1024;

pub fn snapshot_cached(root: &Path, page: u64, self_pid: u32, cache: &mut ProcCache) -> ProcSnapshot {
    grouped(ungrouped(root, page, self_pid, cache), &|_| None)
}

fn ungrouped(root: &Path, page: u64, self_pid: u32, cache: &mut ProcCache) -> ProcSnapshot {
    let now = std::time::Instant::now();
    let mut seen: HashMap<(u32, u64), SlowFacts> = HashMap::new();
    let mut reads = 0u64;
    let mine = uid_of(&root.join(self_pid.to_string()));
    let old = &mut cache.entries;
    let snap = snapshot_using(root, page, self_pid, &mut |s| {
        let jitter = Duration::from_millis(u64::from(s.pid % 10) * 1000);
        let read = || Arc::new(who::read(s.dir, s.pid, s.comm, mine == Some(s.uid)));
        let pss = || (s.rss >= PRECISE_FROM).then(|| pss_of(s.dir)).flatten();
        let facts = match old.remove(&(s.pid, s.start)) {
            Some(f) if f.comm != s.comm => {
                reads += 1;
                SlowFacts { who: read(), comm: s.comm.to_string(), settled: false, ..f }
            }
            Some(f) if now.duration_since(f.at) < SLOW_REFRESH + jitter => f,
            Some(f) => {
                reads += 1;
                // Only the program link says whether a known process is still the same program.
                let same = f.settled && std::fs::read_link(s.dir.join("exe")).ok().map(|p| clean_exe(&p)) == f.who.exe;
                SlowFacts { who: if same { f.who } else { read() }, comm: f.comm, settled: true, pss: pss(), at: now }
            }
            None => {
                reads += 1;
                SlowFacts { who: read(), comm: s.comm.to_string(), settled: false, pss: pss(), at: now }
            }
        };
        let out = (facts.who.exe_file(), facts.pss.unwrap_or(s.rss), facts.who.clone());
        seen.insert((s.pid, s.start), facts);
        out
    });
    cache.slow_reads += reads;
    cache.entries = seen;
    snap
}

/// What is read of every process on every look.
struct Look<'a> {
    pid: u32,
    dir: &'a Path,
    comm: &'a str,
    uid: u32,
    start: u64,
    /// The resident size in bytes.
    rss: u64,
}

type Lookup<'a> = dyn FnMut(&Look) -> (Option<String>, u64, Arc<Ident>) + 'a;

/// `lookup` gives the program file's name, the memory figure to use and who the process is.
fn snapshot_using(root: &Path, page: u64, self_pid: u32, lookup: &mut Lookup) -> ProcSnapshot {
    let mut procs = HashMap::new();
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
            if let Some(p) = read_proc_with(&e.path(), page, pid, lookup) {
                procs.insert(pid, p);
            }
        }
    }
    ProcSnapshot { procs, total_jiffies: read_total_jiffies(root), self_pid, families: Families::default() }
}

fn exe_name_of(dir: &Path) -> Option<String> {
    std::fs::read_link(dir.join("exe")).ok().and_then(|p| {
        let n = clean_exe(&p).file_name()?.to_string_lossy().into_owned();
        (!n.is_empty()).then_some(n)
    })
}

fn pss_of(dir: &Path) -> Option<u64> {
    std::fs::read_to_string(dir.join("smaps_rollup")).ok().and_then(|s| s.lines().find_map(|l| l.strip_prefix("Pss:")).and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())).map(|kb| kb * 1024)
}

fn read_total_jiffies(root: &Path) -> u64 {
    let Ok(s) = std::fs::read_to_string(root.join("stat")) else { return 0 };
    s.lines().next().filter(|l| l.starts_with("cpu ")).map_or(0, |l| l.split_whitespace().skip(1).take(8).filter_map(|n| n.parse::<u64>().ok()).sum())
}

#[cfg(test)]
fn read_proc(dir: &Path, page: u64) -> Option<Proc> {
    read_proc_with(dir, page, 0, &mut |s| (exe_name_of(s.dir), pss_of(s.dir).unwrap_or(s.rss), Arc::default()))
}

fn read_proc_cheap(dir: &Path, page: u64) -> Option<Proc> {
    read_proc_with(dir, page, 0, &mut |s| (exe_name_of(s.dir), s.rss, Arc::default()))
}

fn read_proc_with(dir: &Path, page: u64, pid: u32, lookup: &mut Lookup) -> Option<Proc> {
    let stat = std::fs::read_to_string(dir.join("stat")).ok()?;
    // The name sits in brackets and may itself contain spaces or brackets.
    let rest: Vec<&str> = stat[stat.rfind(')')? + 1..].split_whitespace().collect();
    let ppid = rest.get(1)?.parse().ok()?;
    let start = rest.get(19)?.parse().ok()?;
    let jiffies = rest.get(11)?.parse::<u64>().ok()? + rest.get(12)?.parse::<u64>().ok()?;
    let status = std::fs::read_to_string(dir.join("status")).ok()?;
    let uid = status.lines().find_map(|l| l.strip_prefix("Uid:"))?.split_whitespace().next()?.parse().ok()?;
    let comm = std::fs::read_to_string(dir.join("comm")).map_or_else(|_| String::new(), |s| s.trim_end().to_string());
    let rss = std::fs::read_to_string(dir.join("statm")).ok().and_then(|t| Some(t.split_whitespace().nth(1)?.parse::<u64>().ok()? * page));
    // Without statm (a kernel thread's file may be empty) the precise figure is the only one there is.
    let (exe_name, mem, who) = lookup(&Look { pid, dir, comm: &comm, uid, start, rss: rss.unwrap_or(0) });
    let mem = if rss.is_none() { mem.max(pss_of(dir)?) } else { mem };
    Some(Proc { ppid, uid, comm, exe_name, jiffies, mem, start, who, leads_app: false })
}

/// When a process started, to tell it from a later one with the same id.
pub(crate) fn start_of(root: &Path, pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(root.join(pid.to_string()).join("stat")).ok()?;
    stat[stat.rfind(')')? + 1..].split_whitespace().nth(19)?.parse().ok()
}

/// A program file's path without the " (deleted)" the kernel adds after an update replaced it.
pub(crate) fn clean_exe(p: &Path) -> PathBuf {
    PathBuf::from(p.to_string_lossy().trim_end_matches(" (deleted)").to_string())
}

/// Programs whose command line names the real program (a script or an app folder).
fn is_interpreter(name: &str) -> bool {
    ["python", "bash", "sh", "dash", "zsh", "node", "electron", "java", "perl", "ruby"].iter().any(|p| name == *p || (name.starts_with(p) && name[p.len()..].starts_with(|c: char| c.is_ascii_digit() || c == '.')))
}

/// The first full path on a command line that is not an option: the script or app an interpreter runs.
fn script_of(cmdline: &Path) -> Option<PathBuf> {
    let raw = std::fs::read(cmdline).ok()?;
    raw.split(|b| *b == 0).skip(1).take(8).filter_map(|a| std::str::from_utf8(a).ok()).find(|a| !a.starts_with('-') && !a.is_empty()).filter(|a| a.starts_with('/')).map(PathBuf::from)
}

/// What the once-a-minute "which apps are running" note needs, read with as few files as possible.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightScan {
    pub programs: Vec<RunningProgram>,
    /// Flatpak app ids that have a running process (from the process's control group).
    pub flatpaks: std::collections::BTreeSet<String>,
}

/// The Flatpak app id in a control-group line such as `0::/user.slice/.../app-flatpak-org.example.Chat-4242.scope`.
pub fn flatpak_id_in_cgroup(text: &str) -> Option<String> {
    let at = text.find("app-flatpak-")? + "app-flatpak-".len();
    let rest = &text[at..];
    let end = rest.find(['\n', '/']).unwrap_or(rest.len());
    let unit = rest[..end].strip_suffix(".scope").or_else(|| rest[..end].strip_suffix(".service"))?;
    // `<app id>-<number>`
    let (id, num) = unit.rsplit_once('-')?;
    (!id.is_empty() && !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit())).then(|| id.to_string())
}

/// Walks `root` (normally /proc) reading only the program link, the short name (for the
/// desktop rule), the control group, and the command line of interpreters. No stat, status or smaps.
pub fn light_scan(root: &Path, self_pid: u32) -> LightScan {
    // The processes above Lunaris (terminal, session): part of the desktop for this purpose.
    let mut ancestors = std::collections::HashSet::new();
    let mut cur = self_pid;
    for _ in 0..64 {
        let Ok(stat) = std::fs::read_to_string(root.join(cur.to_string()).join("stat")) else { break };
        let Some(ppid) = stat.rfind(')').and_then(|i| stat[i + 1..].split_whitespace().nth(1)?.parse::<u32>().ok()) else { break };
        if ppid < 1 || !ancestors.insert(ppid) {
            break;
        }
        cur = ppid;
    }
    let mut out: std::collections::BTreeMap<PathBuf, bool> = std::collections::BTreeMap::new();
    let mut flatpaks = std::collections::BTreeSet::new();
    let Ok(rd) = std::fs::read_dir(root) else { return LightScan::default() };
    for e in rd.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        let dir = e.path();
        if let Some(id) = std::fs::read_to_string(dir.join("cgroup")).ok().and_then(|t| flatpak_id_in_cgroup(&t)) {
            flatpaks.insert(id);
        }
        let Some(exe) = std::fs::read_link(dir.join("exe")).ok().map(|p| clean_exe(&p)).filter(|p| p.is_absolute()) else { continue };
        let name = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let comm = std::fs::read_to_string(dir.join("comm")).map_or_else(|_| String::new(), |s| s.trim_end().to_string());
        let desktop = ancestors.contains(&pid) || is_critical_name(&name) || is_critical_comm(&comm);
        let script = is_interpreter(&name).then(|| script_of(&dir.join("cmdline"))).flatten();
        for path in std::iter::once(exe).chain(script) {
            *out.entry(path).or_insert(false) |= desktop;
        }
    }
    LightScan { programs: out.into_iter().map(|(path, desktop)| RunningProgram { path, desktop }).collect(), flatpaks }
}

/// "firefox-bin" becomes "Firefox".
pub(crate) fn pretty(name: &str) -> String {
    let n = name.strip_suffix("-bin").filter(|n| !n.is_empty()).unwrap_or(name);
    let mut c = n.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().collect::<String>() + c.as_str())
}

impl ProcSnapshot {
    /// Every process above Lunaris: the terminal or session that launched it.
    fn ancestors_of_self(&self) -> std::collections::HashSet<u32> {
        let mut set = std::collections::HashSet::new();
        let mut cur = self.self_pid;
        for _ in 0..64 {
            match self.procs.get(&cur) {
                Some(p) if p.ppid >= 1 && set.insert(p.ppid) => cur = p.ppid,
                _ => break,
            }
        }
        set
    }

    /// The process that stands for the program `pid` belongs to, or `None` when it is not in this snapshot.
    pub(crate) fn root_of(&self, pid: u32) -> Option<u32> {
        self.families.lead_of(pid)
    }

    /// Whether the rows `a` and `b` (by key) belong to one game: one of them surely closes with the other, or `a` is what
    /// `b` was started from.
    pub(crate) fn runs_with(&self, a: u32, b: u32) -> bool {
        a == b || self.families.carried(a, b).is_some() || self.families.carried(b, a) == Some(true)
    }

    /// The X server gamescope brings along for one game is that game's, not the session's.
    fn is_games_own_x(&self, pid: u32) -> bool {
        let Some(p) = self.procs.get(&pid).filter(|p| p.comm == "Xwayland") else { return false };
        self.families.is_games_gamescope(p.ppid) && self.families.lead_of(p.ppid) == self.families.lead_of(pid)
    }

    /// Whether `pid` is what a gamescope that is somebody's whole desktop was started for (Steam, mostly): gamescope
    /// ends with it, and the session with gamescope.
    fn holds_the_desktop(&self, pid: u32) -> bool {
        let row = |p: &u32| self.families.lead_of(*p);
        let mut between: Vec<u32> = Vec::new();
        let mut cur = pid;
        for _ in 0..64 {
            let Some((up, p)) = self.procs.get(&cur).and_then(|p| Some((p.ppid, self.procs.get(&p.ppid)?))) else { return false };
            if p.comm.starts_with("gamescope") {
                // What stands in between only starts the next one: a script, or a part of gamescope's own row.
                let starts = |b: &u32| row(b) == row(&pid) || row(b) == row(&up) || family::around(&self.procs[b]);
                return !self.families.is_games_gamescope(up) && between.iter().all(starts);
            }
            between.push(up);
            cur = up;
        }
        false
    }

    /// What one process is called among a program's parts: a script or a Windows program by its own file.
    fn part_name(&self, p: &Proc) -> String {
        if let Some(w) = &p.who.windows {
            return who::windows_stem(w);
        }
        let Some(host) = &p.who.host else { return p.comm.clone() };
        // A script started by its own name gives the process that name, which may be the one that is not shown.
        p.who.script.as_deref().and_then(who::script_name).unwrap_or_else(|| host.clone())
    }

    fn is_self_tree(&self, pid: u32) -> bool {
        let mut cur = pid;
        for _ in 0..64 {
            if cur == self.self_pid {
                return true;
            }
            match self.procs.get(&cur) {
                Some(p) if p.ppid > 1 => cur = p.ppid,
                _ => return false,
            }
        }
        false
    }
}

/// Whether a control-group text (`/proc/<pid>/cgroup`) is that of a service (`.../something.service`: run by the
/// user's service manager or by the system), as opposed to something the owner launched (`app-*.scope`,
/// `app-*@autostart.service`, `session-N.scope`).
pub fn is_user_service(cgroup: &str) -> bool {
    cgroup.lines().filter_map(|l| l.strip_prefix("0::")).any(|path| {
        let last = path.rsplit('/').next().unwrap_or("");
        last.ends_with(".service") && !last.starts_with("app-") && !last.starts_with("user@") && !last.starts_with("session-")
    })
}

/// A short fingerprint (FNV-1a) of a set of (process id, start time) pairs, in order.
pub fn fingerprint(pids: &[(u32, u64)]) -> String {
    format!("{:016x}", fnv(pids.iter().flat_map(|(p, st)| p.to_le_bytes().into_iter().chain(st.to_le_bytes()))))
}

fn fnv(bytes: impl Iterator<Item = u8>) -> u64 {
    bytes.fold(0xcbf2_9ce4_8422_2325, |h: u64, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// `top_named` with the names the processes give by themselves.
pub fn top(prev: &ProcSnapshot, now: &ProcSnapshot, by: By, my_uid: u32, limit: usize) -> Vec<ProgramUse> {
    top_named(prev, now, by, my_uid, limit, &mut Book::default())
}

/// The busiest programs, folded by what belongs together (`family`) and called what `book` says. CPU comes from the
/// change between the two snapshots.
pub fn top_named(prev: &ProcSnapshot, now: &ProcSnapshot, by: By, my_uid: u32, limit: usize, book: &mut Book) -> Vec<ProgramUse> {
    let total_delta = now.total_jiffies.saturating_sub(prev.total_jiffies);
    let ancestors = now.ancestors_of_self();
    let gamescope = now.procs.values().any(|p| p.comm.starts_with("gamescope"));
    struct Acc { pids: Vec<(u32, u64)>, jiffies: u64, mem: u64, mine: bool, critical: bool, own: bool, names: Vec<String>, exe: String }
    let mut groups: HashMap<u32, Acc> = HashMap::new();
    for (&pid, p) in &now.procs {
        let root = now.families.lead_of(pid).unwrap_or(pid);
        let rp = &now.procs[&root];
        // A pid we did not see before (or that was reused) has no baseline: 0.
        let delta = prev.procs.get(&pid).filter(|o| o.start == p.start).map_or(0, |o| p.jiffies.saturating_sub(o.jiffies));
        let g = groups.entry(root).or_insert(Acc { pids: vec![], jiffies: 0, mem: 0, mine: rp.uid == my_uid, critical: false, own: false, names: vec![], exe: rp.exe_name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| rp.comm.clone()) });
        g.pids.push((pid, p.start));
        let part = now.part_name(p);
        if !part.is_empty() && !g.names.contains(&part) {
            g.names.push(part);
        }
        g.jiffies += delta;
        g.mem += p.mem;
        if now.is_self_tree(pid) {
            g.mine = false;
            g.own = true;
        }
        if ancestors.contains(&pid) || ((p.exe_name.as_deref().is_some_and(is_critical_name) || is_critical_comm(&p.comm)) && !now.is_games_own_x(pid)) || (gamescope && now.holds_the_desktop(pid)) {
            g.critical = true;
        }
    }
    let row_mem: HashMap<u32, u64> = groups.iter().map(|(lead, g)| (*lead, g.mem)).collect();
    let mut out: Vec<ProgramUse> = groups
        .into_iter()
        .map(|(root, mut g)| {
            g.pids.sort_unstable();
            g.names.sort();
            g.names.truncate(40);
            let cpu_pct = if total_delta == 0 { 0.0 } else { (g.jiffies as f64 / total_delta as f64 * 100.0) as f32 };
            ProgramUse {
                id: String::new(),
                key: root.to_string(),
                parts: g.pids.len(),
                pids: g.pids.iter().map(|x| x.0).collect(),
                starts: g.pids.iter().map(|x| x.1).collect(),
                cpu_pct,
                mem_bytes: g.mem,
                mine: g.mine,
                critical: g.critical,
                own: g.own,
                exe: g.exe,
                fingerprint: fingerprint(&g.pids),
                part_names: g.names,
                ..ProgramUse::default()
            }
        })
        .collect();
    out.sort_by(|a, b| {
        let ord = match by {
            By::Cpu | By::Busy => b.cpu_pct.total_cmp(&a.cpu_pct).then(b.mem_bytes.cmp(&a.mem_bytes)),
            By::Memory => b.mem_bytes.cmp(&a.mem_bytes).then(b.cpu_pct.total_cmp(&a.cpu_pct)),
        };
        ord.then_with(|| a.exe.cmp(&b.exe)).then_with(|| a.pids.cmp(&b.pids))
    });
    out.truncate(limit);
    book.refresh();
    for r in &mut out {
        let Ok(lead) = r.key.parse::<u32>() else { continue };
        // Only for the button: what may be ended is decided from a fresh read (`check_pid`).
        r.service = now.procs.get(&lead).is_some_and(|p| p.who.service);
        let named = book.name(now, lead);
        (r.name, r.known_app, r.game, r.kept_name) = (named.name, named.app, named.game, named.kept);
        let Some(f) = now.families.get(lead) else { continue };
        r.terminal = f.terminal;
        r.inside = book.inside(now, f, &r.name);
        let parts: Vec<(Named, u64)> = f.also.iter().filter_map(|(p, mem)| Some((book.part(now.procs.get(p)?), *mem))).collect();
        r.also = listed(&r.name, parts.into_iter().map(|(n, mem)| (n, true, mem)));
        if f.carries.is_empty() {
            continue;
        }
        let runs: Vec<(Named, bool, u64)> = f.carries.iter().map(|&(l, ends)| (if f.terminal { book.command(now, l) } else { book.name(now, l) }, ends, row_mem.get(&l).copied().unwrap_or(0))).collect();
        r.carries = listed(&r.name, runs.into_iter());
        // A game that starts or ends after the question was asked changes the fingerprint, so it is asked again. By name:
        // one more part of what the question names already is no reason to.
        let mut set: Vec<(u32, u64)> = r.pids.iter().copied().zip(r.starts.iter().copied()).collect();
        let mut told: Vec<(u32, u64)> = r.carries.iter().map(|c| (u32::from(c.ends), fnv(c.name.bytes()))).collect();
        told.sort_unstable();
        set.extend(told);
        r.fingerprint = fingerprint(&set);
    }
    out
}

/// What the question names, each name once, the biggest first. The row's own name is not said again.
fn listed(own: &str, all: impl Iterator<Item = (Named, bool, u64)>) -> Vec<Carried> {
    let mut v: Vec<(Carried, u64)> = Vec::new();
    for (n, ends, mem) in all.filter(|x| x.0.name != own) {
        match v.iter_mut().find(|x| x.0.name == n.name) {
            Some((c, m)) => {
                (c.game, c.app, c.ends) = (c.game || n.game, c.app || n.app, c.ends || ends);
                *m += mem;
            }
            None => v.push((Carried { name: n.name, game: n.game, app: n.app, ends }, mem)),
        }
    }
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.name.cmp(&b.0.name)));
    v.into_iter().map(|x| x.0).collect()
}

/// The one place that knows the programs of this computer: what is slow to read of a process, and what it is called.
/// Every list uses the same one, so a program has the same name everywhere and is looked up once.
#[derive(Default)]
pub struct Names {
    cache: Mutex<ProcCache>,
    book: Mutex<Book>,
}

fn held<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Names {
    pub fn new(book: Book) -> Names {
        Names { cache: Mutex::default(), book: Mutex::new(book) }
    }

    /// The names of this computer.
    pub fn real() -> &'static Arc<Names> {
        static REAL: OnceLock<Arc<Names>> = OnceLock::new();
        REAL.get_or_init(|| Arc::new(Names::new(Book::new(book::Places::real()))))
    }

    /// The names for a process folder: this computer's for `/proc`, none looked up for one a test made.
    pub fn for_root(root: &Path) -> Arc<Names> {
        if root == Path::new("/proc") { Names::real().clone() } else { Arc::default() }
    }

    pub fn set_games(&self, f: book::GameNames) {
        held(&self.book).set_games(f);
    }

    pub fn snapshot(&self, root: &Path) -> ProcSnapshot {
        self.snapshot_as(root, page_size(), std::process::id())
    }

    /// Two lists that look at the same moment take turns: the second finds everything read already.
    pub fn snapshot_as(&self, root: &Path, page: u64, self_pid: u32) -> ProcSnapshot {
        let s = ungrouped(root, page, self_pid, &mut held(&self.cache));
        let mut book = held(&self.book);
        book.refresh();
        grouped(s, &|w| book.knows(w))
    }

    pub fn top(&self, prev: &ProcSnapshot, now: &ProcSnapshot, by: By, my_uid: u32, limit: usize) -> Vec<ProgramUse> {
        top_named(prev, now, by, my_uid, limit, &mut held(&self.book))
    }

    /// What the program that `pid` belongs to is called.
    pub fn of(&self, snap: &ProcSnapshot, pid: u32) -> Option<String> {
        let mut book = held(&self.book);
        book.refresh();
        Some(book.name(snap, snap.root_of(pid)?).name).filter(|n| !n.is_empty())
    }

    pub fn slow_reads(&self) -> u64 {
        held(&self.cache).slow_reads
    }
}

/// A random token for one listing row; None when the system's random source
/// cannot be read (rows then have no id, so no "End this program" button).
pub fn random_id() -> Option<String> {
    id_from(|b| {
        use std::io::Read;
        std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(b))
    })
}

fn id_from(fill: impl FnOnce(&mut [u8]) -> std::io::Result<()>) -> Option<String> {
    let mut b = [0u8; 12];
    fill(&mut b).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Gives every row a fresh token.
pub fn label(rows: &mut [ProgramUse]) {
    for r in rows {
        r.id = random_id().unwrap_or_default();
    }
}

const LISTING_KEEP: usize = 2;
const LISTING_LIFE_S: u64 = 60;

/// The recent listings the window may act on, by token.
#[derive(Default)]
pub struct Store {
    listings: Vec<(By, u64, Vec<ProgramUse>)>,
}

impl Store {
    /// Remembers a listing; keeps the last two per kind.
    pub fn add(&mut self, by: By, now_s: u64, rows: Vec<ProgramUse>) {
        self.listings.retain(|l| now_s.saturating_sub(l.1) <= LISTING_LIFE_S);
        self.listings.push((by, now_s, rows));
        while self.listings.iter().filter(|l| l.0 == by).count() > LISTING_KEEP {
            if let Some(i) = self.listings.iter().position(|l| l.0 == by) {
                self.listings.remove(i);
            }
        }
    }

    pub fn find(&self, id: &str, now_s: u64) -> Option<&ProgramUse> {
        if id.is_empty() {
            return None;
        }
        self.listings.iter().rev().filter(|l| now_s.saturating_sub(l.1) <= LISTING_LIFE_S).find_map(|l| l.2.iter().find(|r| r.id == id))
    }
}

/// Asks the program in `group` (a row from a stored listing; `None` when the
/// token was unknown or expired) to close: SIGTERM, or SIGKILL when `force`.
/// Refuses, sending nothing, for an unknown group, a critical or not-mine
/// group, or any member that is pid 1, Lunaris's own, or owned by someone else.
pub fn end_program(group: Option<&ProgramUse>, force: bool, my_uid: u32, kill: &dyn Fn(u32, i32) -> bool, alive: &dyn Fn(u32) -> bool) -> EndResult {
    let wait = Duration::from_millis(if force { 1000 } else { 1500 });
    end_program_in(Path::new("/proc"), std::process::id(), group, force, my_uid, kill, alive, wait)
}

enum Check {
    Gone,
    Foreign,
    /// The control group could not be read, or it is a background service of the user's session: never ended from here.
    Refused,
    Ok,
}

/// Re-reads one pid: still the same process (start time) and still ours?
fn check_pid(root: &Path, pid: u32, start: u64, my_uid: u32) -> Check {
    match read_proc_cheap(&root.join(pid.to_string()), 4096) {
        None => Check::Gone,
        Some(p) if p.start != start => Check::Gone,
        Some(p) if p.uid != my_uid => Check::Foreign,
        // Decided from a fresh read of the control group, never from a flag a listing set. Fail closed.
        Some(_) => match std::fs::read_to_string(root.join(pid.to_string()).join("cgroup")) {
            Ok(t) if !is_user_service(&t) => Check::Ok,
            Ok(_) => Check::Refused,
            Err(_) if read_proc_cheap(&root.join(pid.to_string()), 4096).is_none() => Check::Gone,
            Err(_) => Check::Refused,
        },
    }
}

#[allow(clippy::too_many_arguments)]
pub fn end_program_in(root: &Path, self_pid: u32, group: Option<&ProgramUse>, force: bool, my_uid: u32, kill: &dyn Fn(u32, i32) -> bool, alive: &dyn Fn(u32) -> bool, wait: Duration) -> EndResult {
    let Some(g) = group else { return EndResult::NotAllowed };
    if g.critical || g.service || !g.mine || g.pids.len() != g.starts.len() {
        return EndResult::NotAllowed;
    }
    let snap = snapshot_cheap(root, 4096, self_pid);
    for (&pid, &start) in g.pids.iter().zip(&g.starts) {
        if pid <= 1 || snap.is_self_tree(pid) {
            return EndResult::NotAllowed;
        }
        if matches!(check_pid(root, pid, start, my_uid), Check::Foreign | Check::Refused) {
            return EndResult::NotAllowed;
        }
    }
    let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
    let mut sent = vec![];
    for (&pid, &start) in g.pids.iter().zip(&g.starts) {
        // Checked again right before signalling: the pid may have been reused.
        match check_pid(root, pid, start, my_uid) {
            Check::Ok => {
                kill(pid, sig);
                sent.push(pid);
            }
            Check::Gone => {}
            Check::Foreign | Check::Refused => return EndResult::NotAllowed,
        }
    }
    let step = Duration::from_millis(100);
    let mut waited = Duration::ZERO;
    loop {
        if sent.iter().all(|&p| !alive(p)) {
            return EndResult::Ended;
        }
        if waited >= wait {
            return EndResult::StillRunning;
        }
        std::thread::sleep(step.min(wait - waited));
        waited += step;
    }
}

/// The real signal sender.
pub fn real_kill(pid: u32, sig: i32) -> bool {
    // SAFETY: plain syscall with integer arguments.
    unsafe { libc::kill(pid as libc::pid_t, sig) == 0 }
}

/// True while the process exists and is not a zombie.
pub fn real_alive(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(s) => s.rfind(')').and_then(|i| s[i + 1..].split_whitespace().next().map(|st| st != "Z" && st != "X")).unwrap_or(false),
        Err(_) => false,
    }
}

#[cfg(test)]
pub(crate) mod trees;

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn fixture() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/proc-programs")
    }

    fn copy_tree(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            let (src, dst) = (e.path(), to.join(e.file_name()));
            let ft = e.file_type().unwrap();
            if ft.is_symlink() {
                std::os::unix::fs::symlink(std::fs::read_link(&src).unwrap(), &dst).unwrap();
            } else if ft.is_dir() {
                copy_tree(&src, &dst);
            } else {
                std::fs::copy(&src, &dst).unwrap();
            }
        }
    }

    fn snap(root: &Path) -> ProcSnapshot {
        snapshot_with(root, 4096, 4000)
    }

    fn find<'a>(v: &'a [ProgramUse], name: &str) -> &'a ProgramUse {
        v.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("no group {name} in {v:?}"))
    }

    #[test]
    fn groups_children_under_parent_app() {
        let s = snap(&fixture());
        let v = top(&s, &s, By::Memory, 1000, 50);
        let ff = find(&v, "Firefox");
        assert_eq!(ff.pids, vec![2000, 2001, 2002]);
        // 2000 uses PSS (123456 kB), the other two RSS pages at 4096 bytes.
        assert_eq!(ff.mem_bytes, 123_456 * 1024 + 40_000 * 4096 + 10_000 * 4096);
        assert!(ff.mine);
        // Terminal and shell are stoppers: cargo is its own root, rustc folds into it.
        assert_eq!(find(&v, "Cargo").pids, vec![2102, 2103]);
        assert_eq!(find(&v, "Kitty").pids, vec![2100]);
        assert_eq!(find(&v, "Zsh").pids, vec![2101]);
        // Memory order, biggest first (cargo + rustc outweigh Firefox).
        assert_eq!(v[0].name, "Cargo");
        assert_eq!(v[1].name, "Lunaris");
        assert_eq!(v[2].name, "Firefox");
    }

    #[test]
    fn foreign_and_own_groups_are_not_mine() {
        let s = snap(&fixture());
        let v = top(&s, &s, By::Cpu, 1000, 50);
        assert!(!find(&v, "Fakedaemon").mine);
        let l = find(&v, "Lunaris");
        assert_eq!(l.pids, vec![4000, 4001]);
        assert!(!l.mine);
    }

    #[test]
    fn cpu_pct_from_two_snapshots() {
        let tmp = tempfile::tempdir().unwrap();
        copy_tree(&fixture(), tmp.path());
        let prev = snap(tmp.path());
        // The machine did 400 more jiffies of work in total; Firefox's three
        // processes used 40 + 25 + 15 = 80 of them.
        std::fs::write(tmp.path().join("stat"), "cpu  4200 0 2200 3500 400 50 50 0 0 0\n").unwrap();
        let bump = |pid: u32, comm: &str, ppid: u32, ut: u64, st: u64| {
            std::fs::write(tmp.path().join(format!("{pid}/stat")), format!("{pid} ({comm}) S {ppid} 1 1 0 -1 0 0 0 0 0 {ut} {st} 0 0 20 0 1 0 5000 1 1\n")).unwrap();
        };
        bump(2000, "firefox", 1300, 440, 100);
        bump(2001, "Web Content", 2000, 325, 100);
        bump(2002, "WebExtensions", 2000, 115, 50);
        let now = snap(tmp.path());
        let v = top(&prev, &now, By::Cpu, 1000, 50);
        assert_eq!(v[0].name, "Firefox");
        assert!((v[0].cpu_pct - 20.0).abs() < 0.01, "got {}", v[0].cpu_pct);
        assert_eq!(find(&v, "Cargo").cpu_pct, 0.0);
        assert_eq!(top(&prev, &now, By::Cpu, 1000, 3).len(), 3);
    }

    #[test]
    fn identical_snapshots_give_zero_cpu_without_dividing_by_zero() {
        let s = snap(&fixture());
        assert!(top(&s, &s, By::Cpu, 1000, 5).iter().all(|p| p.cpu_pct == 0.0));
    }

    fn group_in(root: &Path, name: &str) -> ProgramUse {
        let s = snapshot_with(root, 4096, 4000);
        let mut v = top(&s, &s, By::Memory, 1000, 50);
        label(&mut v);
        v.into_iter().find(|p| p.name == name).unwrap_or_else(|| panic!("no group {name}"))
    }

    fn run_in(root: &Path, g: Option<&ProgramUse>, force: bool, alive_after: bool) -> (EndResult, Vec<(u32, i32)>) {
        let sent = RefCell::new(vec![]);
        let kill = |p: u32, s: i32| {
            sent.borrow_mut().push((p, s));
            true
        };
        let alive = |_p: u32| alive_after;
        let r = end_program_in(root, 4000, g, force, 1000, &kill, &alive, Duration::ZERO);
        let out = sent.borrow().clone();
        (r, out)
    }

    fn run(name: &str, force: bool, alive_after: bool) -> (EndResult, Vec<(u32, i32)>) {
        let g = group_in(&fixture(), name);
        run_in(&fixture(), Some(&g), force, alive_after)
    }

    fn custom(pids: &[u32], starts: &[u64], mine: bool) -> ProgramUse {
        ProgramUse { id: "x".into(), key: "k".into(), name: "T".into(), parts: pids.len(), pids: pids.to_vec(), starts: starts.to_vec(), mine, ..ProgramUse::default() }
    }

    #[test]
    fn end_refuses_foreign_uid() {
        // 2000 is the owner's, 3000 is root's: nothing is sent at all.
        let g = custom(&[2000, 3000], &[5000, 5000], true);
        let (r, sent) = run_in(&fixture(), Some(&g), false, false);
        assert_eq!(r, EndResult::NotAllowed);
        assert!(sent.is_empty());
        let (r, sent) = run("Fakedaemon", false, false); // root's, so not mine
        assert_eq!(r, EndResult::NotAllowed);
        assert!(sent.is_empty());
    }

    #[test]
    fn end_refuses_self_and_pid1() {
        for pids in [vec![1], vec![4000], vec![4001], vec![2000, 4001]] {
            let g = custom(&pids, &vec![5000; pids.len()], true);
            let (r, sent) = run_in(&fixture(), Some(&g), true, false);
            assert_eq!(r, EndResult::NotAllowed, "{pids:?}");
            assert!(sent.is_empty());
        }
        let (r, sent) = run("Lunaris", true, false);
        assert_eq!(r, EndResult::NotAllowed);
        assert!(sent.is_empty());
    }

    #[test]
    fn end_sends_term_then_reports_still_running() {
        let (r, sent) = run("Firefox", false, true);
        assert_eq!(r, EndResult::StillRunning);
        assert_eq!(sent, vec![(2000, libc::SIGTERM), (2001, libc::SIGTERM), (2002, libc::SIGTERM)]);
        let (r, _) = run("Firefox", false, false);
        assert_eq!(r, EndResult::Ended);
    }

    #[test]
    fn force_sends_kill() {
        let (r, sent) = run("Cargo", true, false);
        assert_eq!(r, EndResult::Ended);
        assert_eq!(sent, vec![(2102, libc::SIGKILL), (2103, libc::SIGKILL)]);
    }

    #[test]
    fn pids_that_are_already_gone_count_as_ended() {
        let g = custom(&[99999], &[5000], true);
        let (r, sent) = run_in(&fixture(), Some(&g), false, true);
        assert_eq!(r, EndResult::Ended);
        assert!(sent.is_empty());
    }

    #[test]
    fn reused_pid_is_not_signalled() {
        // 2001 now has a different start time than when it was listed.
        let g = custom(&[2000, 2001, 2002], &[5000, 4242, 5000], true);
        let (r, sent) = run_in(&fixture(), Some(&g), false, false);
        assert_eq!(r, EndResult::Ended);
        assert_eq!(sent, vec![(2000, libc::SIGTERM), (2002, libc::SIGTERM)]);
    }

    #[test]
    fn unknown_group_id_signals_nothing() {
        let mut store = Store::default();
        let mut v = top(&snap(&fixture()), &snap(&fixture()), By::Cpu, 1000, 50);
        label(&mut v);
        store.add(By::Cpu, 100, v);
        assert!(store.find("nope", 100).is_none());
        assert!(store.find("", 100).is_none());
        let (r, sent) = run_in(&fixture(), store.find("nope", 100), false, false);
        assert_eq!(r, EndResult::NotAllowed);
        assert!(sent.is_empty());
    }

    #[test]
    fn expired_listing_signals_nothing() {
        let mut store = Store::default();
        let mut v = top(&snap(&fixture()), &snap(&fixture()), By::Cpu, 1000, 50);
        label(&mut v);
        let id = v.iter().find(|p| p.name == "Firefox").unwrap().id.clone();
        store.add(By::Cpu, 100, v);
        assert!(store.find(&id, 160).is_some());
        assert!(store.find(&id, 161).is_none());
        let (r, sent) = run_in(&fixture(), store.find(&id, 161), false, false);
        assert_eq!(r, EndResult::NotAllowed);
        assert!(sent.is_empty());
    }

    #[test]
    fn store_keeps_only_the_last_two_listings_per_kind() {
        let mut store = Store::default();
        let mk = |n: &str| {
            let mut r = vec![custom(&[2000], &[5000], true)];
            r[0].id = n.into();
            r
        };
        store.add(By::Cpu, 1, mk("a"));
        store.add(By::Cpu, 2, mk("b"));
        store.add(By::Memory, 3, mk("m"));
        store.add(By::Cpu, 4, mk("c"));
        assert!(store.find("a", 4).is_none());
        assert!(store.find("b", 4).is_some() && store.find("c", 4).is_some() && store.find("m", 4).is_some());
    }

    #[test]
    fn compositor_group_is_critical_and_refused() {
        let g = group_in(&fixture(), "Hyprland");
        assert!(g.critical && g.mine);
        assert!(group_in(&fixture(), "Systemd").critical);
        assert!(!group_in(&fixture(), "Fakedaemon").mine);
        let (r, sent) = run_in(&fixture(), Some(&g), true, false);
        assert_eq!(r, EndResult::NotAllowed);
        assert!(sent.is_empty());
    }

    #[test]
    fn ancestor_of_lunaris_is_critical() {
        // Lunaris was started from the shell inside the kitty window.
        let tmp = tempfile::tempdir().unwrap();
        copy_tree(&fixture(), tmp.path());
        std::fs::write(tmp.path().join("4000/stat"), "4000 (lunaris) S 2101 1 1 0 -1 0 0 0 0 0 30 10 0 0 20 0 1 0 5000 1 1\n").unwrap();
        let (k, z, c) = (group_in(tmp.path(), "Kitty"), group_in(tmp.path(), "Zsh"), group_in(tmp.path(), "Cargo"));
        assert!(k.critical && z.critical);
        assert!(!c.critical, "a sibling of Lunaris is not an ancestor");
        let (r, sent) = run_in(tmp.path(), Some(&k), false, false);
        assert_eq!(r, EndResult::NotAllowed);
        assert!(sent.is_empty());
        // Not an ancestor in the plain fixture.
        assert!(!group_in(&fixture(), "Kitty").critical);
    }

    #[test]
    fn ordinary_app_not_critical() {
        for n in ["Firefox", "Cargo", "Kitty", "Zsh"] {
            assert!(!group_in(&fixture(), n).critical, "{n}");
        }
        assert!(is_critical_name("xdg-desktop-portal-gtk") && is_critical_name("polkit-gnome-authentication-agent-1"));
        assert!(!is_critical_name("firefox"));
    }

    #[test]
    fn no_random_source_means_no_id() {
        assert_eq!(id_from(|_| Err(std::io::Error::other("no urandom"))), None);
        let a = random_id().unwrap();
        assert_eq!(a.len(), 24);
        assert_ne!(Some(a), random_id());
    }

    #[test]
    fn long_critical_names_are_found_by_their_cut_comm() {
        assert!(is_critical_comm("gnome-keyring-d")); // gnome-keyring-daemon
        assert!(is_critical_comm("dbus-broker-lau")); // dbus-broker-launch
        assert!(is_critical_comm("xdg-desktop-por")); // xdg-desktop-portal-*
        assert!(is_critical_comm("polkit-gnome-au"));
        assert!(is_critical_comm("Hyprland"));
        assert!(!is_critical_comm("firefox"));
        assert!(!is_critical_comm("gnome-keyring")); // shorter than the cut: not the daemon
        assert!(!is_critical_comm("dbus-broker-x"));
    }

    #[test]
    fn groups_are_keyed_by_root_pid_not_name() {
        let tmp = tempfile::tempdir().unwrap();
        copy_tree(&fixture(), tmp.path());
        // A second, unrelated "cargo" run by the same user.
        let d = tmp.path().join("5000");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("stat"), "5000 (cargo) S 1300 1 1 0 -1 0 0 0 0 0 1 1 0 0 20 0 1 0 9000 1 1\n").unwrap();
        std::fs::write(d.join("status"), "Uid:\t1000\t1000\t1000\t1000\n").unwrap();
        std::fs::write(d.join("statm"), "1 1 0 0 0 0 0\n").unwrap();
        std::fs::write(d.join("comm"), "cargo\n").unwrap();
        let s = snap(tmp.path());
        let v = top(&s, &s, By::Memory, 1000, 50);
        assert_eq!(v.iter().filter(|p| p.name == "Cargo").count(), 2);
        let mut keys: Vec<_> = v.iter().map(|p| p.key.clone()).collect();
        keys.dedup();
        assert_eq!(keys.len(), v.len());
    }

    #[test]
    fn new_pid_contributes_no_cpu_on_first_sight() {
        let tmp = tempfile::tempdir().unwrap();
        copy_tree(&fixture(), tmp.path());
        let prev = snap(tmp.path());
        std::fs::write(tmp.path().join("stat"), "cpu  4400 0 2000 3500 400 50 50 0 0 0\n").unwrap();
        let d = tmp.path().join("5001");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("stat"), "5001 (newbie) S 1300 1 1 0 -1 0 0 0 0 0 300 0 0 0 20 0 1 0 9000 1 1\n").unwrap();
        std::fs::write(d.join("status"), "Uid:\t1000\t1000\t1000\t1000\n").unwrap();
        std::fs::write(d.join("statm"), "1 1 0 0 0 0 0\n").unwrap();
        std::fs::write(d.join("comm"), "newbie\n").unwrap();
        let v = top(&prev, &snap(tmp.path()), By::Cpu, 1000, 50);
        assert_eq!(find(&v, "Newbie").cpu_pct, 0.0);
    }

    #[test]
    fn stat_name_with_brackets_and_spaces_parses() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("77");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("stat"), "77 ((a) b)) S 5 1 1 0 -1 0 0 0 0 0 11 22 0 0 20 0 1 0 8123 1 1\n").unwrap();
        std::fs::write(d.join("status"), "Name:\t(a) b)\nUid:\t1000\t1000\t1000\t1000\n").unwrap();
        std::fs::write(d.join("statm"), "1 3 0 0 0 0 0\n").unwrap();
        std::fs::write(d.join("comm"), "(a) b)\n").unwrap();
        let p = read_proc(&d, 4096).expect("parses");
        assert_eq!((p.ppid, p.jiffies, p.start, p.mem, p.uid), (5, 33, 8123, 3 * 4096, 1000));
        assert_eq!(p.comm, "(a) b)");
    }

    #[test]
    fn pretty_names() {
        assert_eq!(pretty("firefox-bin"), "Firefox");
        assert_eq!(pretty("steam"), "Steam");
        assert_eq!(pretty("-bin"), "-bin");
        assert_eq!(pretty(""), "");
    }

    #[test]
    fn real_alive_sees_this_process_only() {
        assert!(real_alive(std::process::id()));
        assert!(!real_alive(u32::MAX - 1));
    }
    fn fake_proc(root: &Path, pid: u32, ppid: u32, comm: &str, exe: &str, cmdline: &[&str]) {
        let d = root.join(pid.to_string());
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("stat"), format!("{pid} ({comm}) S {ppid}{} 1 0 0", " 0".repeat(17))).unwrap();
        std::fs::write(d.join("status"), "Uid:\t1000\t1000\t1000\t1000\n").unwrap();
        std::fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
        std::fs::write(d.join("statm"), "100 100 0 0 0 0 0\n").unwrap();
        std::fs::write(d.join("cmdline"), cmdline.iter().map(|a| format!("{a}\0")).collect::<String>()).unwrap();
        std::os::unix::fs::symlink(exe, d.join("exe")).unwrap();
    }

    #[test]
    fn running_programs_name_the_file_the_script_and_the_desktop() {
        let tmp = tempfile::tempdir().unwrap();
        fake_proc(tmp.path(), 10, 1, "Hyprland", "/usr/bin/Hyprland", &["Hyprland"]);
        fake_proc(tmp.path(), 11, 1, "example-editor", "/usr/bin/example-editor", &["example-editor"]);
        fake_proc(tmp.path(), 12, 1, "python3", "/usr/bin/python3.12", &["python3", "-u", "/opt/example/tool.py", "--x"]);
        fake_proc(tmp.path(), 13, 1, "gone", "/usr/bin/gone (deleted)", &["gone"]);
        fake_proc(tmp.path(), 14, 1, "chat", "/app/bin/chat", &["chat"]);
        std::fs::write(tmp.path().join("14/cgroup"), "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-org.example.Chat-4242.scope\n").unwrap();
        let scan = light_scan(tmp.path(), 4000);
        assert_eq!(scan.flatpaks.iter().collect::<Vec<_>>(), vec!["org.example.Chat"]);
        let v = scan.programs;
        let get = |p: &str| v.iter().find(|r| r.path == Path::new(p)).map(|r| r.desktop);
        assert_eq!(get("/usr/bin/Hyprland"), Some(true));
        assert_eq!(get("/usr/bin/example-editor"), Some(false));
        assert_eq!(get("/usr/bin/python3.12"), Some(false));
        assert_eq!(get("/opt/example/tool.py"), Some(false), "the script an interpreter runs");
        assert_eq!(get("/usr/bin/gone"), Some(false), "the kernel's deleted marker is dropped");
    }

    #[test]
    fn flatpak_ids_in_control_groups() {
        let g = |s: &str| flatpak_id_in_cgroup(s);
        assert_eq!(g("0::/user.slice/app.slice/app-flatpak-org.example.Chat-4242.scope\n").as_deref(), Some("org.example.Chat"));
        assert_eq!(g("0::/app.slice/app-flatpak-org.example-app-with-dash-77.scope").as_deref(), Some("org.example-app-with-dash"));
        assert_eq!(g("0::/user.slice/app.slice/app-com.anthropic.Claude-63077.scope\n"), None);
        assert_eq!(g("0::/app.slice/app-flatpak-org.example.Chat.scope\n"), None);
        assert_eq!(g(""), None);
    }
}
