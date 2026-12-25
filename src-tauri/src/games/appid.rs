//! The Steam app id of a game window, read from its process: `SteamAppId` or `SteamGameId` in the process's
//! environment, or `AppId=<n>` in its command line, looked for in the process and then its parents (at most
//! `MAX_WALK` levels). Only processes of the same owner are read (a process of someone else is left alone), each
//! file is read up to `MAX_READ` bytes, and nothing here is kept but the number. The walk runs once per session, on the
//! games worker (never on the sampler's thread).

use std::os::unix::fs::MetadataExt;
use std::path::Path;

pub const MAX_WALK: usize = 6;
const MAX_READ: u64 = 64 * 1024;

/// A real app id: digits, not zero and under 2147483648. (A non-Steam shortcut gets a number above that, shared by
/// everything it starts: not an id.)
fn real(v: &str) -> Option<String> {
    (!v.is_empty() && v.len() <= 10 && v.bytes().all(|b| b.is_ascii_digit()) && !super::summary::is_shortcut_number(v)).then(|| v.trim_start_matches('0').to_string())
}

fn read_capped(p: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(p).ok()?.take(MAX_READ).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// The id named in one process's environment or command line.
pub fn id_in(environ: &[u8], cmdline: &[u8]) -> Option<String> {
    for kv in environ.split(|b| *b == 0) {
        let s = String::from_utf8_lossy(kv);
        for key in ["SteamAppId=", "SteamGameId="] {
            if let Some(id) = s.strip_prefix(key).and_then(real) {
                return Some(id);
            }
        }
    }
    cmdline.split(|b| *b == 0).find_map(|a| String::from_utf8_lossy(a).strip_prefix("AppId=").and_then(real))
}

fn parent_of(root: &Path, pid: i64) -> Option<i64> {
    let stat = String::from_utf8_lossy(&read_capped(&root.join(pid.to_string()).join("stat"))?).into_owned();
    // "pid (comm) S ppid ...": the name may hold spaces and brackets, so count from the last ")".
    let after = &stat[stat.rfind(')')? + 1..];
    after.split_whitespace().nth(1)?.parse().ok().filter(|p| *p > 1)
}

/// The app id for a window's process: the process first, then up to five parents.
pub fn steam_app_id(root: &Path, pid: i64, my_uid: u32) -> Option<String> {
    let mut cur = pid;
    for _ in 0..MAX_WALK {
        if cur <= 1 {
            return None;
        }
        let dir = root.join(cur.to_string());
        // Only the owner's own processes.
        if std::fs::metadata(&dir).ok()?.uid() != my_uid {
            return None;
        }
        let env = read_capped(&dir.join("environ")).unwrap_or_default();
        let cmd = read_capped(&dir.join("cmdline")).unwrap_or_default();
        if let Some(id) = id_in(&env, &cmd) {
            return Some(id);
        }
        cur = parent_of(root, cur)?;
    }
    None
}

/// What the game's program is called to MangoHud (`<name>.conf` is the file it looks for).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Program {
    /// Cannot be told (no such process, someone else's, a launcher, a loader with no program named).
    #[default]
    Unknown,
    /// A name MangoHud would use that Lunaris does not put in a file name (a space-and-bracket name, non-ASCII).
    Odd,
    Name(String),
}

/// What one look at a game's process found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub app_id: Option<String>,
    pub program: Program,
}

fn windows_base(arg0: &str) -> &str {
    let base = arg0.rsplit(['\\', '/']).next().unwrap_or("");
    if base.len() > 4 && base.is_char_boundary(base.len() - 4) && base[base.len() - 4..].eq_ignore_ascii_case(".exe") { &base[..base.len() - 4] } else { base }
}

/// Launcher programs, as their Windows names in lower case. None of them is a game.
pub(crate) const LAUNCHER_PROGRAMS: [&str; 12] = ["battle.net", "battle.net launcher", "eadesktop", "ealauncher", "upc", "ubisoftconnect", "epicgameslauncher", "galaxyclient", "socialclubhelper", "riotclientservices", "riotclientux", "hyp"];

/// Whether the window's process is a launcher.
pub fn is_launcher(root: &Path, pid: i64, my_uid: u32) -> bool {
    matches!(program_of(root, pid, my_uid), Program::Name(n) if LAUNCHER_PROGRAMS.contains(&n.strip_prefix("wine-").unwrap_or(&n).to_ascii_lowercase().as_str()))
}

/// The program name for the process `pid` (a directory under `root`), the way MangoHud derives it: the
/// basename of the process's program file; only when that is the Wine loader (`wine-preloader` or
/// `wine64-preloader`) it is `wine-<the Windows program without .exe>`, the Windows program being the first
/// word of the loader's command line. Only a process of the same owner is read.
fn program_of(root: &Path, pid: i64, my_uid: u32) -> Program {
    if pid <= 1 {
        return Program::Unknown;
    }
    let dir = root.join(pid.to_string());
    if std::fs::metadata(&dir).ok().map(|m| m.uid()) != Some(my_uid) {
        return Program::Unknown;
    }
    let Ok(exe) = std::fs::read_link(dir.join("exe")) else { return Program::Unknown };
    let Some(base) = exe.file_name().map(|n| n.to_string_lossy().into_owned()) else { return Program::Unknown };
    let base = base.strip_suffix(" (deleted)").unwrap_or(&base).to_string();
    let name = if base == "wine-preloader" || base == "wine64-preloader" {
        let cmd = read_capped(&dir.join("cmdline")).unwrap_or_default();
        let arg0 = String::from_utf8_lossy(cmd.split(|b| *b == 0).next().unwrap_or(&[])).into_owned();
        let w = windows_base(&arg0);
        if w.is_empty() || w.to_ascii_lowercase().contains("preloader") {
            return Program::Unknown;
        }
        if !super::exe::valid_stem(w) {
            return Program::Odd;
        }
        format!("wine-{w}")
    } else {
        base
    };
    let bare = name.strip_prefix("wine-").unwrap_or(&name).to_ascii_lowercase();
    if super::exe::NOT_A_GAME.contains(&bare.as_str()) {
        return Program::Unknown;
    }
    if super::exe::valid_stem(&name) { Program::Name(name) } else { Program::Odd }
}

/// One look at a game's process, the only reader of the process list for a game: its program name (always)
/// and its Steam app id (when `want_app` says the walk up to the parents is wanted). Runs once per session on
/// the games worker.
pub fn inspect(root: &Path, pid: i64, my_uid: u32, want_app: bool) -> Seen {
    Seen { app_id: if want_app { steam_app_id(root, pid, my_uid) } else { None }, program: program_of(root, pid, my_uid) }
}

/// This process's owner.
pub fn my_uid() -> u32 {
    std::fs::metadata("/proc/self").map_or(u32::MAX, |m| m.uid())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc_dir(root: &Path, pid: i64, ppid: i64, comm: &str, environ: &str, cmdline: &str) {
        let d = root.join(pid.to_string());
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("stat"), format!("{pid} ({comm}) S {ppid} 1 1 0 -1 4194560")).unwrap();
        std::fs::write(d.join("environ"), environ.replace('|', "\0")).unwrap();
        std::fs::write(d.join("cmdline"), cmdline.replace('|', "\0")).unwrap();
    }

    #[test]
    fn the_environment_names_the_id() {
        assert_eq!(id_in(b"HOME=/x\0SteamAppId=1234\0", b""), Some("1234".into()));
        assert_eq!(id_in(b"SteamGameId=77\0", b""), Some("77".into()));
        assert_eq!(id_in(b"SteamAppId=0\0", b""), None, "zero is not an id");
        assert_eq!(id_in(b"SteamGameId=12345678901234567890\0", b""), None, "a shortcut's huge number is not an id");
        assert_eq!(id_in(b"SteamAppId=12ab\0", b""), None);
    }

    #[test]
    fn the_command_line_names_the_id() {
        assert_eq!(id_in(b"", b"reaper\0SteamLaunch\0AppId=5555\0--\0game.exe\0"), Some("5555".into()));
        assert_eq!(id_in(b"", b"game.exe\0AppId=\0"), None);
    }

    #[test]
    fn the_walk_looks_in_the_parents_and_is_bounded() {
        let d = tempfile::tempdir().unwrap();
        let me = my_uid();
        proc_dir(d.path(), 500, 400, "game.exe", "HOME=/x|", "game.exe");
        proc_dir(d.path(), 400, 300, "wine (odd) name", "A=b|", "wine");
        proc_dir(d.path(), 300, 200, "reaper", "SteamGameId=4242|", "reaper");
        assert_eq!(steam_app_id(d.path(), 500, me), Some("4242".into()));
        assert_eq!(steam_app_id(d.path(), 500, me.wrapping_add(1)), None, "not the owner's process");
        // a chain longer than the bound is not walked to its end
        let e = tempfile::tempdir().unwrap();
        for i in 0..10 {
            proc_dir(e.path(), 100 + i, 101 + i, "p", "A=b|", "p");
        }
        proc_dir(e.path(), 110, 1, "top", "SteamAppId=9|", "top");
        assert_eq!(steam_app_id(e.path(), 100, me), None);
        assert_eq!(steam_app_id(e.path(), 105, me), Some("9".into()));
        assert_eq!(steam_app_id(d.path(), 999, me), None, "no such process");
        assert_eq!(steam_app_id(d.path(), 1, me), None);
    }

    // ---- the program's name, as MangoHud looks for it ----

    use std::os::unix::fs::symlink;

    /// A process with an exe link and a command line (and the owner's own uid, being made by this test).
    fn proc_with(root: &Path, pid: i64, cmdline: &[u8], exe: Option<&str>) {
        let d = root.join(pid.to_string());
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("cmdline"), cmdline).unwrap();
        std::fs::write(d.join("environ"), b"").unwrap();
        std::fs::write(d.join("stat"), format!("{pid} (x) S 1 1 1")).unwrap();
        if let Some(e) = exe {
            symlink(e, d.join("exe")).unwrap();
        }
    }

    fn prog(root: &Path, pid: i64) -> Program {
        inspect(root, pid, my_uid(), false).program
    }

    #[test]
    fn a_native_game_is_named_by_its_program_file() {
        let d = tempfile::tempdir().unwrap();
        proc_with(d.path(), 4242, b"/games/example/example_linux\0--flag\0", Some("/games/example/example_linux"));
        assert_eq!(prog(d.path(), 4242), Program::Name("example_linux".into()));
    }

    #[test]
    fn wine_dash_is_used_only_when_the_program_file_is_the_wine_preloader() {
        let d = tempfile::tempdir().unwrap();
        proc_with(d.path(), 10, b"Z:\\steam\\steamapps\\common\\Example Racer\\Racer.exe\0", Some("/usr/lib/wine/wine64-preloader"));
        assert_eq!(prog(d.path(), 10), Program::Name("wine-Racer".into()));
        proc_with(d.path(), 11, b"C:\\Games\\other.EXE\0-windowed\0", Some("/x/wine-preloader"));
        assert_eq!(prog(d.path(), 11), Program::Name("wine-other".into()));
        // a command line that looks Windows-like on a program file that is not the preloader: MangoHud would look for the
        // program file's own name, so that is the name
        proc_with(d.path(), 12, b"/home/u/game.exe\0", Some("/x/wine64"));
        assert_eq!(prog(d.path(), 12), Program::Name("wine64".into()));
        proc_with(d.path(), 13, b"Z:\\g\\Game.exe\0", Some("/x/proton-run"));
        assert_eq!(prog(d.path(), 13), Program::Name("proton-run".into()));
        // the preloader with nothing that names the game: unknown
        proc_with(d.path(), 14, b"/usr/lib/wine/wine64-preloader\0", Some("/usr/lib/wine/wine64-preloader"));
        proc_with(d.path(), 15, b"\0", Some("/usr/lib/wine/wine-preloader"));
        assert_eq!((prog(d.path(), 14), prog(d.path(), 15)), (Program::Unknown, Program::Unknown));
    }

    #[test]
    fn launchers_are_not_a_game_and_names_lunaris_will_not_write_are_odd_not_unknown() {
        let d = tempfile::tempdir().unwrap();
        proc_with(d.path(), 20, b"gamescope\0", Some("/usr/bin/gamescope"));
        proc_with(d.path(), 23, b"Z:\\x\\steam.exe\0", Some("/x/wine64-preloader"));
        assert_eq!((prog(d.path(), 20), prog(d.path(), 23)), (Program::Unknown, Program::Unknown));
        proc_with(d.path(), 22, b"x\0", Some("/x/we ird;name"));
        proc_with(d.path(), 24, b"Z:\\x\\.hidden.exe\0", Some("/x/wine64-preloader"));
        proc_with(d.path(), 25, b"x\0", Some("/x/caf\u{e9} (1)"));
        for pid in [22, 24, 25] {
            assert_eq!(prog(d.path(), pid), Program::Odd, "{pid}");
        }
        for pid in [99, 1, 0, -4] {
            assert_eq!(prog(d.path(), pid), Program::Unknown, "{pid}");
        }
    }

    #[test]
    fn someone_elses_process_is_not_read_for_a_name_either() {
        let d = tempfile::tempdir().unwrap();
        proc_with(d.path(), 30, b"g\0", Some("/x/game"));
        assert_eq!(inspect(d.path(), 30, my_uid().wrapping_add(1), true), Seen::default());
    }

    #[test]
    fn one_look_gives_the_app_id_and_the_program_and_the_id_only_when_asked() {
        let d = tempfile::tempdir().unwrap();
        proc_with(d.path(), 500, b"Z:\\g\\Racer.exe\0", Some("/x/wine64-preloader"));
        std::fs::write(d.path().join("500/environ"), b"SteamAppId=4242\0").unwrap();
        let s = inspect(d.path(), 500, my_uid(), true);
        assert_eq!((s.app_id.as_deref(), s.program), (Some("4242"), Program::Name("wine-Racer".into())));
        let s = inspect(d.path(), 500, my_uid(), false);
        assert_eq!((s.app_id, s.program), (None, Program::Name("wine-Racer".into())));
    }
}
