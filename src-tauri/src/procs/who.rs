//! Who a process is, from the few files that say so: its program file, its control group, its command line
//! (for a script, a Windows program or a game Steam started) and, for the owner's Windows programs, AppImages and
//! apps that run as services, two or three values of its environment. Read once per process and kept (see `book`). Nothing typed on a command
//! line is kept but the script's or the program's own file, and the file names on the line Steam starts a game with
//! (never shown: they say which program was asked for).

use std::path::{Path, PathBuf};

/// The longest file that is read here.
const MAX_READ: u64 = 128 * 1024;
/// The longest file name of a script that is shown.
const SCRIPT_CHARS: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    /// The service's name with its ending, for example `example-sync@home.service`.
    pub name: String,
    /// Run by the owner's own service manager, not by the system's.
    pub user: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Launch {
    /// Steam started this game (its number in Steam).
    Steam(String),
    /// Lutris started this game (the name it has there).
    Lutris(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ident {
    pub exe: Option<PathBuf>,
    /// The program is one that runs others (Python, a shell, Electron, Java): what to call it when nothing better is known.
    pub host: Option<String>,
    /// The file such a program runs.
    pub script: Option<PathBuf>,
    /// A shell that somebody types in: it was given neither a script nor a command.
    pub typed_in: bool,
    /// The service it runs in.
    pub unit: Option<Unit>,
    /// Its control group is a service's (`is_user_service`).
    pub service: bool,
    /// The app the desktop made the control group for (the id of its desktop entry).
    pub app: Option<String>,
    /// Whether this very process is that app and not only in its group; `None` when nothing says so.
    pub is_app: Option<bool>,
    pub flatpak: Option<String>,
    pub appimage: Option<PathBuf>,
    pub launch: Option<Launch>,
    /// The files on the command line of a launch, in lower case (what was to be started is one of them), and a
    /// Windows program's whole path.
    pub asked: Vec<String>,
    /// Part of the Steam program itself, not of a game.
    pub steam: bool,
    /// A program that starts games (Steam, Heroic, Lutris and the like).
    pub launcher: bool,
    /// Runs Windows programs (Wine or Proton): the program, as Windows writes it, unless it is Wine's own server.
    pub wine: bool,
    pub windows: Option<String>,
    /// The folder a Windows program lives in (its "C: drive"); programs that share one belong together.
    pub prefix: Option<PathBuf>,
    /// The game's number in Steam, from its environment.
    pub steam_app: Option<String>,
    /// Started the way games are (Proton, or a game launcher's own mark).
    pub gaming: bool,
    /// The whole name, where the kernel cut it to 15 characters and the program file cannot be seen.
    pub full_name: Option<String>,
}

impl Ident {
    pub fn exe_file(&self) -> Option<String> {
        self.exe.as_deref().and_then(file_name)
    }
}

pub(crate) fn file_name(p: &Path) -> Option<String> {
    Some(p.file_name()?.to_string_lossy().into_owned()).filter(|n| !n.is_empty())
}

fn read_capped(p: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(p).ok()?.take(MAX_READ).read_to_end(&mut buf).ok()?;
    Some(buf)
}

// ---- control groups ----

/// The service in a control group's text, also when the process sits in a group below it. An app that the desktop
/// started as a service (`app-….service`) and the owner's service manager are none.
pub fn unit_of(cgroup: &str) -> Option<Unit> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    let parts: Vec<&str> = path.split('/').collect();
    let at = parts.iter().rposition(|p| p.ends_with(".service") && !p.starts_with("user@") && !p.starts_with("session-"))?;
    (!parts[at].starts_with("app-")).then(|| Unit { name: unescape(parts[at]), user: parts[..at].iter().any(|p| p.starts_with("user@")) })
}

/// systemd writes odd characters as `\x2d`.
pub(crate) fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = (b[i] == b'\\' && b.get(i + 1) == Some(&b'x')).then(|| s.get(i + 2..i + 4)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(c) => {
                out.push(c);
                i += 4;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Terminals: what still runs in their group after they closed is not them.
const TERMINALS: &[&str] = &["kitty", "konsole", "terminal", "foot", "alacritty", "ghostty", "wezterm", "ptyxis", "console", "xterm", "tilix", "terminator", "yakuake", "tmux"];

/// The id of the desktop entry `pid` was started from, as the desktop writes it into the control group:
/// `app-example-<pid>.scope`, or `app-example@….service`. The number of a scope has to be this very process: what
/// an app starts sits in the same group, and is not that app.
pub fn app_in_cgroup(cgroup: &str, pid: u32) -> Option<String> {
    let last = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?.rsplit('/').next()?;
    let body = last.strip_prefix("app-").filter(|b| !b.starts_with("flatpak-"))?;
    let id = if let Some(scope) = body.strip_suffix(".scope") {
        scope.rsplit_once('-').filter(|(_, n)| *n == pid.to_string())?.0
    } else {
        let id = body.strip_suffix(".service")?.split('@').next()?;
        let low = id.to_lowercase();
        if TERMINALS.iter().any(|t| low.contains(t)) {
            return None;
        }
        id
    };
    // Steam's own group for a game (`app-steam-app<number>-…`) names no app: everything a game opened is in it.
    Some(unescape(id)).filter(|i| !i.is_empty() && !i.starts_with("steam-app"))
}

// ---- command lines ----

/// Programs that run others and are not in `is_interpreter` (which the Apps page uses too).
const MORE_HOSTS: &[&str] = &["fish", "ksh", "lua", "luajit", "php", "mono", "dotnet", "deno", "bun", "gjs", "gjs-console", "pwsh"];

/// Shells that are not told apart from other programs by name, only asked whether somebody types in them.
const MORE_SHELLS: &[&str] = &["nu", "tcsh", "csh", "elvish"];

/// A shell that was given neither a script nor a command.
fn typed_in(args: &[String]) -> bool {
    args.first().is_some_and(|a| !a.is_empty()) && args.iter().skip(1).all(|a| a.is_empty() || (a.starts_with('-') && !(a.contains('c') && !a.starts_with("--"))))
}

/// "Python" for `python3.14`; `None` for a program that is not a host of others.
fn host_name(file: &str) -> Option<String> {
    if !super::is_interpreter(file) && !MORE_HOSTS.contains(&file) {
        return None;
    }
    let base = file.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    Some(super::pretty(match base {
        "sh" | "dash" => "shell",
        "gjs-console" => "gjs",
        b => b,
    }))
}

const SCRIPT_ENDINGS: &[&str] = &["py", "pyw", "sh", "bash", "zsh", "fish", "js", "mjs", "cjs", "ts", "rb", "pl", "lua", "jar", "php", "asar", "exe", "dll"];

/// The file a host runs: the first word that is not an option. Code given on the command line, a module's name or an
/// address is not a file, and nothing else on the line is looked at.
fn script_in(args: &[String], host: &str) -> Option<PathBuf> {
    let mut it = args.iter().skip(1).take(12);
    if host == "Java" {
        it.by_ref().find(|a| *a == "-jar")?;
    }
    while let Some(a) = it.next() {
        match a.as_str() {
            "" => {}
            "-c" | "-e" | "-m" | "-p" | "--eval" | "--print" | "-E" => return None,
            "-r" | "--require" | "--import" | "-W" | "-X" | "--loader" => {
                it.next();
            }
            a if a.starts_with('-') => {}
            a => {
                let p = Path::new(a);
                let ending = p.extension().and_then(|e| e.to_str()).is_some_and(|e| SCRIPT_ENDINGS.contains(&e.to_ascii_lowercase().as_str()));
                return (!a.contains("://") && (p.is_absolute() || ending)).then(|| p.to_path_buf());
            }
        }
    }
    None
}

/// What a script is called on screen: its own file name, when it looks like a program's name. A name with other
/// characters is more likely about somebody, and one in a folder for temporary files says nothing.
pub fn script_name(p: &Path) -> Option<String> {
    let n = file_name(p)?;
    let plain = n.chars().count() <= SCRIPT_CHARS && !n.starts_with('.') && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'));
    (plain && !["/tmp", "/var/tmp", "/dev", "/proc", "/run"].iter().any(|d| p.starts_with(d))).then_some(n)
}

/// `SteamLaunch AppId=<n>` as two words of a command line: Steam's own way to start a game. (A shell line that only
/// quotes it has it as one word.)
fn steam_launch(args: &[String]) -> Option<String> {
    let i = args.iter().take(24).position(|a| a == "SteamLaunch")?;
    args.get(i + 1)?.strip_prefix("AppId=").filter(|n| !n.is_empty() && n.len() <= 10 && n.bytes().all(|b| b.is_ascii_digit())).map(String::from)
}

/// The files named on such a line, after Steam's own part of it; a Windows program with its folders too.
fn asked_files(args: &[String]) -> Vec<String> {
    let words = || args.iter().skip_while(|a| *a != "SteamLaunch").skip(2).take(64).filter(|a| !a.starts_with('-') && a.len() <= 1024);
    let mut v: Vec<String> = words().filter_map(|a| a.rsplit(['/', '\\']).next()).filter(|n| !n.is_empty() && n.len() <= 120).map(str::to_lowercase).collect();
    v.extend(words().filter(|a| without_exe(a).is_some()).map(|a| windows_spelling(a)));
    v.dedup();
    v
}

const LUTRIS: &str = "lutris-wrapper";

/// The game's name on the command line of Lutris's own wrapper, which it writes as `lutris-wrapper: Example Game`.
fn lutris_launch(args: &[String]) -> Option<String> {
    let title = match args.first()?.strip_prefix("lutris-wrapper: ") {
        Some(t) => t,
        None => {
            let i = args.iter().take(4).position(|a| a.rsplit('/').next() == Some(LUTRIS))?;
            args.get(i + 1)?
        }
    };
    Some(crate::apps::clean_text(title, 60)).filter(|t| !t.is_empty())
}

/// Whether a file belongs to the Steam program: in one of the folders it runs from, not in a library (games, Proton
/// and the runtimes games use are under `steamapps`), and not one of the two that start games.
fn is_steam_file(p: &Path) -> bool {
    let part = |n: &str| p.components().any(|c| c.as_os_str() == n);
    let file = file_name(p).unwrap_or_default();
    if part("steamapps") || part("compatibilitytools.d") || file == "reaper" || file == "steam-launch-wrapper" {
        return false;
    }
    ["steamrt64", "ubuntu12_32", "ubuntu12_64"].iter().any(|d| part(d)) || (file == "steam.sh" && p.is_absolute())
}

/// Programs that start games, by their file, their script or its folder, and by the last word of their Flatpak id.
const GAME_LAUNCHERS: &[&str] = &["steam", "lutris", "heroic", "hgl", "legendary", "gogdl", "nile", "bottles", "itch", "prismlauncher", "multimc", "polymc", "minigalaxy", "rare", "faugus-launcher", "gamehub"];

fn starts_games(id: &Ident) -> bool {
    let known = |n: String| GAME_LAUNCHERS.contains(&n.to_lowercase().as_str());
    let stem = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().into_owned());
    let packed = || id.flatpak.as_deref().and_then(|f| f.rsplit('.').next()).map(String::from).is_some_and(known) && id.exe.as_deref().is_some_and(|e| e.starts_with("/app"));
    let appimage = || id.appimage.as_deref().and_then(stem).and_then(|s| s.split(['-', '_', ' ']).next().map(String::from)).is_some_and(known);
    match &id.host {
        // An Electron app is known by the folder its `app.asar` is in.
        Some(_) => id.script.as_deref().is_some_and(|s| stem(s).is_some_and(known) || (s.extension().is_some_and(|e| e == "asar") && s.ancestors().skip(1).take(2).filter_map(file_name).any(known))),
        None => id.exe_file().is_some_and(known) || appimage() || packed(),
    }
}

/// Whether a file is a part of Wine, Proton, Steam's runtime or what another launcher runs games in.
pub fn is_runtime(p: &Path) -> bool {
    let low = p.to_string_lossy().to_lowercase();
    ["/steamapps/common/steamlinuxruntime", "/steamapps/common/proton", "/steamapps/common/steamworks", "/compatibilitytools.d/", "/pressure-vessel/", "/share/umu/", "/lutris/runners/", "/lutris/runtime/", "/share/lutris/", "/heroic/tools/", "/bottles/runners/"].iter().any(|d| low.contains(d))
        || is_steam_file(p)
}

// ---- Windows programs ----

fn is_wine_file(n: &str) -> bool {
    let n = n.strip_suffix("-preloader").unwrap_or(n);
    matches!(n, "wine" | "wine64" | "wineserver" | "wineserver64" | "wineserver32" | "wineloader" | "wine-staging" | "wine-stable" | "wine-development")
}

/// `x` for `x.exe`; `None` for a file of another kind.
fn without_exe(a: &str) -> Option<&str> {
    let cut = a.len().checked_sub(4).filter(|c| *c > 0 && a.is_char_boundary(*c))?;
    a[cut..].eq_ignore_ascii_case(".exe").then(|| &a[..cut])
}

fn is_windows_path(a: &str) -> bool {
    let a = a.trim_start_matches("\\??\\").trim_matches('"');
    let b = a.as_bytes();
    (b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')) || without_exe(a).is_some()
}

/// The Windows program on a command line: its first word, or an `.exe` right after the Wine program itself. Any other
/// word may be a document (`notepad C:\…\letter.txt`) and is not looked at.
fn windows_program(args: &[String]) -> Option<String> {
    let clean = |a: &str| a.trim_start_matches("\\??\\").trim_matches('"').to_string();
    let first = args.first().map(|a| clean(a)).filter(|a| !a.is_empty())?;
    if first.starts_with('/') || is_wine_file(&first) {
        return args.get(1).map(|a| clean(a)).filter(|a| without_exe(a).is_some());
    }
    let bare = first.len() <= 60 && first.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    (is_windows_path(&first) || bare).then_some(first)
}

/// `Racer` for `C:\Games\Racer\Racer-Win64-Shipping.exe`.
pub fn windows_stem(path: &str) -> String {
    let base = path.rsplit(['\\', '/']).next().unwrap_or("");
    let base = without_exe(base).unwrap_or(base);
    for tail in ["-Win64-Shipping", "-Win32-Shipping", "-WinGDK-Shipping"] {
        if let Some(b) = base.strip_suffix(tail).filter(|b| !b.is_empty()) {
            return b.to_string();
        }
    }
    base.to_string()
}

/// What a Windows program is to its neighbours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Windows' own services, as Wine brings them.
    System,
    /// A game launcher (its name).
    Launcher(&'static str),
    /// A crash reporter, an anti-cheat, an installer's temporary part: belongs to a game but does not name it.
    Helper,
    Program,
}

/// Launchers that run as Windows programs: name, the folders that are theirs, their programs.
const LAUNCHERS: &[(&str, &[&str], &[&str])] = &[
    ("Battle.net", &["\\battle.net\\"], &["battle.net"]),
    ("EA app", &["\\ea desktop\\"], &["eadesktop", "ealauncher", "eabackgroundservice"]),
    ("Ubisoft Connect", &["\\ubisoft game launcher\\"], &["upc", "ubisoftconnect", "uplaywebcore"]),
    ("Epic Games Launcher", &["\\epic games\\launcher\\", "\\epic online services\\"], &["epicgameslauncher", "epicwebhelper"]),
    ("GOG Galaxy", &["\\gog galaxy\\", "\\gog.com\\galaxy\\"], &["galaxyclient"]),
    ("Rockstar Games Launcher", &["\\rockstar games\\launcher\\", "\\rockstar games\\social club\\"], &["socialclubhelper", "rockstarservice"]),
    ("Riot Client", &["\\riot client\\"], &["riotclientservices", "riotclientux", "riotclientcrashhandler"]),
    ("HoYoPlay", &["\\hoyoplay\\"], &["hyp"]),
    ("Amazon Games", &["\\amazon games\\app\\"], &["amazon games"]),
];

const SYSTEM: &[&str] = &["services", "winedevice", "plugplay", "svchost", "explorer", "rpcss", "tabtip", "conhost", "start", "steam", "wineboot", "winemenubuilder", "rundll32", "regsvr32", "msiexec", "cmd", "dllhost", "wmiprvse", "xalia", "winedbg", "iexplore", "powershell"];

/// Belongs to whatever game it runs beside, wherever it lies.
pub fn is_games_helper(path: &str) -> bool {
    let stem = windows_stem(path).to_lowercase();
    HELPERS.iter().any(|h| stem.contains(h))
}

const HELPERS: &[&str] = &["crashhandler", "crashreport", "crashpad", "crashsender", "blizzarderror", "easyanticheat", "beservice", "battleye", "start_protected_game", "vcredist", "vc_redist", "dxsetup", "dotnetfx", "msedgewebview2", "microsoftedgeupdate"];

pub fn part_of(path: &str) -> Part {
    let low = format!("\\{}", path.replace('/', "\\").to_lowercase());
    let stem = windows_stem(&low);
    for (name, folders, programs) in LAUNCHERS {
        // A game the launcher keeps in its own folder (`…\HoYoPlay\games\…`) is a game.
        let inside = |f: &&str| low.find(*f).is_some_and(|i| !low[i + f.len()..].starts_with("games\\"));
        if programs.iter().any(|p| stem == *p || stem.strip_prefix(p).is_some_and(|r| r.starts_with([' ', '-', '_']))) || folders.iter().any(inside) {
            return Part::Launcher(name);
        }
    }
    if low.contains(":\\windows\\") || SYSTEM.contains(&stem.as_str()) {
        Part::System
    } else if HELPERS.iter().any(|h| stem.contains(h)) || low.contains("\\temp\\") {
        Part::Helper
    } else {
        Part::Program
    }
}

/// Libraries of games: every folder in one is a game.
const LIBRARIES: &[&str] = &["games", "common", "riot games", "rockstar games", "epic games", "ubisoft", "ea games", "electronic arts", "origin games", "gog games", "amazon games"];
/// Where Windows programs are installed: a folder in it is a program's, or a maker's with several programs.
const INSTALLED: &[&str] = &["program files", "program files (x86)", "programdata", "programs", "local", "locallow", "roaming", "hoyoplay", "ubisoft game launcher", "gog galaxy", "windowsapps", "opt", "share", "lib", "lib64", "libexec"];
/// Folders that hold anything.
const HOLDERS: &[&str] = &[
    "apps", "applications", "software", "tools", "srv", "var", "usr", "bin", "sbin", "data", ".local", "library", "steamlibrary", "steamapps", "my games", "saved games", "roms", "downloads", "desktop", "documents", "my documents", "appdata", "temp", "tmp",
];

/// How much the folder above a program's says.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Trust {
    Nothing,
    Installed,
    Library,
}

/// Where in the folders of a path the first one is that does not only hold others (past the end when a program lies in
/// one that does), and what the one above it says.
fn install_at(dirs: &[&str]) -> (usize, Trust) {
    let low: Vec<String> = dirs.iter().map(|d| d.to_lowercase()).collect();
    if let Some(at) = low.windows(2).rposition(|w| w[0] == "steamapps" && w[1] == "common") {
        return (at + 2, Trust::Library);
    }
    let mut i = low.iter().rposition(|d| d == "drive_c").map_or(0, |at| at + 1);
    let mut trust = Trust::Nothing;
    while let Some(d) = low.get(i) {
        (i, trust) = match d.as_str() {
            // The next word is somebody's name, or where a drive is mounted.
            "home" | "users" | "mnt" => (i + 2, Trust::Nothing),
            "media" => (i + 3, Trust::Nothing),
            "run" if low.get(i + 1).is_some_and(|x| x == "media") => (i + 4, Trust::Nothing),
            // `~/Games/Heroic/Example Game`
            "heroic" if i > 0 && low[i - 1] == "games" => (i + 1, Trust::Library),
            d if LIBRARIES.contains(&d) => (i + 1, Trust::Library),
            d if INSTALLED.contains(&d) => (i + 1, Trust::Installed),
            d if HOLDERS.contains(&d) => (i + 1, Trust::Nothing),
            _ => break,
        };
    }
    (i.min(dirs.len()), trust)
}

/// A path in one spelling: the way Linux writes a file and the way Windows does are the same file.
fn windows_spelling(path: &str) -> String {
    let path = path.replace('/', "\\").to_lowercase();
    match path.rsplit_once("\\drive_c\\") {
        Some((_, inside)) => format!("c:\\{inside}"),
        None if path.starts_with('\\') => format!("z:{path}"),
        None => path,
    }
}

/// A file name that many programs have: it says what the program does, not which one it is.
pub fn says_nothing(stem: &str) -> bool {
    matches!(stem.to_lowercase().as_str(), "launcher" | "game" | "start" | "main" | "client" | "setup" | "update" | "updater" | "patcher" | "play" | "app" | "bootstrapper")
}

/// Whether two Windows programs are parts of one. In a library of games they are when they share the game's folder.
/// Elsewhere the first folder may be a maker's or anybody's word for "games", so one has to lie in the other's folder;
/// and in a folder nothing is known about, their names have to fit as well. In doubt they are two.
pub fn same_program(a: &str, b: &str) -> bool {
    let (a, b) = (windows_spelling(a), windows_spelling(b));
    if a == b {
        return true;
    }
    let split = |p: &str| -> Vec<String> { p.split('\\').filter(|x| !x.is_empty()).map(String::from).collect() };
    let (a, b) = (split(&a), split(&b));
    let (Some((a_file, a_dirs)), Some((b_file, b_dirs))) = (a.split_last(), b.split_last()) else { return false };
    let place = |dirs: &[String]| {
        let drive = usize::from(dirs.first().is_some_and(|d| d.ends_with(':')));
        let (at, trust) = install_at(&dirs[drive..].iter().map(String::as_str).collect::<Vec<_>>());
        (drive + at, trust)
    };
    let ((a_at, a_trust), (b_at, b_trust)) = (place(a_dirs), place(b_dirs));
    // Proton shows a Steam library as a drive of its own as well (`S:\common\…`): the game's folder is the same.
    if a_trust == Trust::Library && b_trust == Trust::Library && a_at < a_dirs.len() && b_at < b_dirs.len() {
        let steam = |d: &[String], at: usize| at > 1 && d[at - 1] == "common" && (d[at - 2] == "steamapps" || d[at - 2] == "s:");
        return a_dirs[..=a_at] == b_dirs[..=b_at] || (steam(a_dirs, a_at) && steam(b_dirs, b_at) && a_dirs[a_at] == b_dirs[b_at]);
    }
    let (outer, inner, at, trust) = if a_dirs.len() <= b_dirs.len() { (a_dirs, b_dirs, a_at, a_trust) } else { (b_dirs, a_dirs, b_at, b_trust) };
    if !inner.starts_with(outer) || at >= outer.len() {
        return false;
    }
    let (x, y) = (windows_stem(a_file), windows_stem(b_file));
    let fit = says_nothing(&x) || says_nothing(&y) || x.starts_with(&y) || y.starts_with(&x);
    trust > Trust::Nothing || outer.len() > at + 1 || fit
}

/// Whether a file lies in the folder of `program`, or below it, or in one program with it. A folder that only holds
/// programs (`/usr/bin`, somebody's home) is nobody's.
pub fn lies_with(part: &str, program: &str) -> bool {
    let whole = windows_spelling(program);
    let Some((folder, _)) = whole.rsplit_once('\\') else { return same_program(part, program) };
    let dirs: Vec<&str> = folder.split('\\').filter(|d| !d.is_empty() && !d.ends_with(':')).collect();
    same_program(part, program) || (install_at(&dirs).0 < dirs.len() && windows_spelling(part).starts_with(&format!("{folder}\\")))
}

/// Whether a program's name fits what a launcher calls the game: `eldenring` and "Elden Ring".
pub fn fits(name: &str, title: &str) -> bool {
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let (n, t) = (plain(name), plain(title));
    !n.is_empty() && !t.is_empty() && (t.contains(&n) || n.contains(&t))
}

/// The folder a program was installed to, as one word (`Example Game` for `C:\Program Files\Example Game\bin\x.exe`);
/// empty for a program that has none of its own.
pub fn install_folder(path: &str) -> String {
    let path = path.replace('/', "\\");
    let parts: Vec<&str> = path.split('\\').filter(|p| !p.is_empty() && !p.ends_with(':')).collect();
    let Some((_, dirs)) = parts.split_last() else { return String::new() };
    dirs.get(install_at(dirs).0).map_or_else(String::new, |d| (*d).to_string())
}

/// Whether a Windows program lies in a Steam library (which Proton also shows as the drive `S:`).
pub fn in_library(path: &str) -> bool {
    let low = path.replace('/', "\\").to_lowercase();
    low.contains("\\steamapps\\common\\") || low.starts_with("s:\\common\\")
}

/// The few values of an environment that say where a Windows program lives and who started it.
fn from_environ(raw: &[u8], id: &mut Ident) {
    let mut compat = None;
    for kv in raw.split(|b| *b == 0) {
        let Ok(s) = std::str::from_utf8(kv) else { continue };
        let Some((k, v)) = s.split_once('=').filter(|x| !x.1.is_empty()) else { continue };
        match k {
            "WINEPREFIX" => id.prefix = Some(PathBuf::from(v)),
            "STEAM_COMPAT_DATA_PATH" => compat = Some(Path::new(v).join("pfx")),
            "SteamAppId" | "SteamGameId" => {
                if id.steam_app.is_none() && v != "0" && v.len() <= 10 && v.bytes().all(|b| b.is_ascii_digit()) {
                    id.steam_app = Some(v.to_string());
                }
            }
            "PROTONPATH" | "UMU_ID" | "HEROIC_APP_NAME" | "LUTRIS_GAME_UUID" => id.gaming = true,
            _ => {}
        }
    }
    id.gaming |= compat.is_some();
    // Proton sets both; the compat folder is only where the prefix is not named.
    id.prefix = id.prefix.take().or(compat);
    if let Some(c) = id.prefix.as_ref().and_then(|p| std::fs::canonicalize(p).ok()) {
        id.prefix = Some(c);
    }
}

/// Where a mounted or unpacked AppImage runs from.
fn in_appimage(exe: &Path) -> bool {
    let s = exe.to_string_lossy();
    s.contains("/.mount_") || s.contains("/appimage_extracted_")
}

/// The full name of a program whose file cannot be seen, from the first word of its command line; only when it goes
/// on where the kernel cut the short name.
fn uncut(comm: &str, arg0: &str) -> Option<String> {
    let base = arg0.rsplit('/').next()?.split([' ', ':']).next()?;
    (comm.len() >= super::COMM_LEN && base.len() > comm.len() && base.len() <= 60 && base.starts_with(comm)).then(|| base.to_string())
}

/// Reads who the process in `dir` is. `mine`: it is the owner's own (only then its environment is looked at).
pub fn read(dir: &Path, pid: u32, comm: &str, mine: bool) -> Ident {
    let exe = std::fs::read_link(dir.join("exe")).ok().map(|p| super::clean_exe(&p)).filter(|p| p.file_name().is_some());
    let cgroup = std::fs::read_to_string(dir.join("cgroup")).unwrap_or_default();
    let mut id = Ident { unit: unit_of(&cgroup), service: super::is_user_service(&cgroup), app: app_in_cgroup(&cgroup, pid), flatpak: super::flatpak_id_in_cgroup(&cgroup), ..Ident::default() };
    let file = exe.as_deref().and_then(file_name);
    // A command line is read only where it says more than the program's file does.
    let wants = match &file {
        None => comm.len() >= super::COMM_LEN || host_name(comm).is_some() || cgroup.contains(".service"),
        Some(f) => host_name(f).is_some() || MORE_SHELLS.contains(&f.as_str()) || is_wine_file(f) || f == "reaper" || f == "steam-launch-wrapper",
    } || comm == "reaper"
        || comm.starts_with(LUTRIS)
        || comm.to_ascii_lowercase().ends_with(".exe");
    let raw = if wants { read_capped(&dir.join("cmdline")).unwrap_or_default() } else { Vec::new() };
    let args: Vec<String> = raw.split(|b| *b == 0).map(|a| String::from_utf8_lossy(a).into_owned()).collect();
    let arg0 = args.first().map(String::as_str).unwrap_or_default();

    id.launch = steam_launch(&args).map(Launch::Steam).or_else(|| lutris_launch(&args).map(Launch::Lutris));
    let wine_file = file.as_deref().is_some_and(is_wine_file);
    if wine_file || is_windows_path(arg0) {
        id.wine = true;
        if !file.as_deref().is_some_and(|f| f.starts_with("wineserver")) {
            id.windows = windows_program(&args).or_else(|| without_exe(comm).map(|_| comm.to_string()));
        }
        id.gaming = exe.as_deref().is_some_and(|e| e.to_string_lossy().to_lowercase().contains("proton"));
    } else {
        let host = file.clone().or_else(|| file_name(Path::new(arg0))).and_then(|f| host_name(&f));
        if let Some(h) = &host {
            id.script = script_in(&args, h);
            // `npm exec …`: a program that wrote its own title. Only its first word is its name.
            let title = arg0.split_once(' ').map(|t| t.0).filter(|t| id.script.is_none() && t.len() >= 2 && t.len() <= 20 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
            id.host = Some(title.map_or_else(|| h.clone(), String::from));
            id.typed_in = matches!(h.as_str(), "Bash" | "Shell" | "Zsh" | "Fish" | "Ksh") && typed_in(&args);
        } else if file.is_none() {
            id.full_name = uncut(comm, arg0);
        } else if file.as_deref().is_some_and(|f| MORE_SHELLS.contains(&f)) {
            id.typed_in = typed_in(&args);
        }
    }
    // The group Steam puts a game in says nothing about a single process: whatever the game opened is in it too.
    if matches!(id.launch, Some(Launch::Steam(_))) {
        id.asked = asked_files(&args);
    }
    let steam_script = id.script.as_deref().is_some_and(is_steam_file);
    id.steam = id.launch.is_none() && !id.wine && (steam_script || exe.as_deref().is_some_and(is_steam_file));
    if exe.as_deref().is_some_and(|e| e.extension().is_some_and(|x| x.eq_ignore_ascii_case("appimage"))) {
        id.appimage = exe.clone();
    }
    let mounted = exe.as_deref().is_some_and(in_appimage);
    let as_service = id.app.is_some() && cgroup.trim_end().ends_with(".service");
    // (The number in a scope's name has been checked by `app_in_cgroup`.)
    id.is_app = (id.app.is_some() && !as_service).then_some(true);
    if mine && (id.wine || mounted || as_service) {
        let env = read_capped(&dir.join("environ")).unwrap_or_default();
        // Which process of a service is the app itself; what it started has the same value.
        let first = env.split(|b| *b == 0).filter_map(|kv| std::str::from_utf8(kv).ok()?.strip_prefix("SYSTEMD_EXEC_PID=")).next();
        if as_service {
            id.is_app = first.map(|n| n == pid.to_string());
        }
        if id.wine {
            from_environ(&env, &mut id);
        } else if mounted {
            id.appimage = env.split(|b| *b == 0).filter_map(|kv| std::str::from_utf8(kv).ok()?.strip_prefix("APPIMAGE=")).map(PathBuf::from).find(|p| p.is_absolute());
        }
    }
    id.exe = exe;
    id.launcher = id.launch.is_none() && !id.wine && (id.steam || starts_games(&id));
    id
}

#[cfg(test)]
#[path = "who_tests.rs"]
mod tests;
