//! "Does a start-up line for Lunaris exist?" A read-only look over the places the Startup
//! page already reads: the compositor's start-up lines, the autostart folders and the
//! owner's own user services. A line counts when it is not commented out and one of its
//! words is this program's installed path or the bare name `lunaris`. Nothing is written.

use super::{autostart, hypr, tilde, SYSTEM_AUTOSTART};
use crate::paths::Paths;
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Found {
    /// "desktop" (compositor line), "autostart" (entry in an autostart folder) or "service".
    pub kind: &'static str,
    /// Where it was found, with `~` for the home folder.
    pub place: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LineCheck {
    pub found: Option<Found>,
    /// The compositor config loads other files; those are not read.
    pub includes_unread: bool,
}

/// Whether one word of a command is this program: its installed path, or a path/name ending in `lunaris` (a full
/// path only when something is there).
fn is_me(word: &str, exe: Option<&Path>, home: &Path) -> bool {
    let w = word.trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | ')' | ',' | ';' | '{' | '}'));
    if w.is_empty() {
        return false;
    }
    let expanded = match ["~/", "$HOME/", "${HOME}/", "%h/"].iter().find_map(|h| w.strip_prefix(h)) {
        Some(rest) => home.join(rest),
        None => Path::new(w).to_path_buf(),
    };
    if exe.is_some_and(|e| crate::procs::clean_exe(e) == expanded) {
        return true;
    }
    // A line for a copy that is gone starts nothing.
    expanded.file_name().is_some_and(|n| n == "lunaris") && !expanded.is_dir() && (!expanded.is_absolute() || expanded.is_file())
}

/// Words that only wrap or start a command, matched whole (never as part of a longer word).
const WRAPPERS: [&str; 16] = ["exec", "exec-once", "exec_once", "exec_cmd", "hl.exec_cmd", "hl.dsp.exec_cmd", "hl.dsp.exec", "env", "sh", "bash", "-c", "setsid", "nohup", "uwsm", "app", "--"];

fn is_identifier(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|f| f.is_ascii_alphabetic() || f == '_') && c.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Drops `[workspace 1 silent]`-style rule prefixes.
fn without_brackets(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0u32;
    for c in text.chars() {
        match c {
            '[' => depth += 1,
            ']' if depth > 0 => depth -= 1,
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// The command word (the first word that is not a wrapper, a leading `name=value` assignment or a bracketed rule
/// prefix) must be this program; the name appearing elsewhere (`notify-send lunaris`) does not count.
fn mentions_me(text: &str, exe: Option<&Path>, home: &Path) -> bool {
    let text = without_brackets(text);
    for raw in text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | ';' | '"' | '\'')) {
        let w = raw.trim_matches(|c: char| matches!(c, '{' | '}'));
        if w.is_empty() || w == "=" {
            continue;
        }
        if WRAPPERS.contains(&w.to_ascii_lowercase().as_str()) {
            continue;
        }
        if let Some((name, value)) = w.split_once('=') {
            if WRAPPERS.contains(&name.to_ascii_lowercase().as_str()) {
                // `exec-once=lunaris`: the value is the command.
                if value.is_empty() {
                    continue;
                }
                return is_me(value, exe, home);
            }
            if is_identifier(name) {
                continue;
            }
        }
        return is_me(w, exe, home);
    }
    false
}

fn user_service(config_base: &Path, exe: Option<&Path>, home: &Path) -> Option<String> {
    let dir = config_base.join("systemd/user");
    let mut names: Vec<String> = std::fs::read_dir(&dir).ok()?.flatten().filter_map(|e| e.file_name().to_str().map(String::from)).filter(|n| n.ends_with(".service") && n.len() < 200).collect();
    names.sort();
    // Switched on = linked from some `*.wants` folder next to the unit file.
    let wanted: Vec<String> = std::fs::read_dir(&dir).ok()?.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".wants")).flat_map(|e| std::fs::read_dir(e.path()).into_iter().flatten().flatten().filter_map(|l| l.file_name().to_str().map(String::from))).collect();
    names.into_iter().filter(|n| wanted.contains(n)).find(|n| {
        let Ok(md) = std::fs::metadata(dir.join(n)) else { return false };
        if !md.is_file() || md.len() > 64 * 1024 {
            return false;
        }
        std::fs::read_to_string(dir.join(n)).is_ok_and(|t| t.lines().map(str::trim).filter(|l| l.starts_with("ExecStart")).any(|l| l.split_once('=').is_some_and(|(_, v)| mentions_me(v, exe, home))))
    })
}

/// `honoured`: whether this desktop starts autostart entries (None when not known yet). An entry
/// in an autostart folder only counts when it is, or might be, honoured: on a desktop that is known
/// not to start them it does nothing.
/// The first entry in `dir` that starts this program and is not switched off with `Hidden=true`.
fn autostart_entry(dir: &Path, exe: Option<&Path>, home: &Path) -> Option<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).ok()?.flatten().filter_map(|e| e.file_name().to_str().map(String::from)).filter(|n| autostart::valid_file_name(n)).collect();
    names.sort();
    names.into_iter().find(|n| {
        autostart::read_entry(&dir.join(n)).is_some_and(|t| autostart::key_of(&t, "Hidden").as_deref() != Some("true") && autostart::key_of(&t, "Exec").is_some_and(|x| mentions_me(&x, exe, home) && autostart::program_is_there(&x)))
    })
}

pub fn check(paths: &Paths, exe: Option<&Path>, honoured: Option<bool>, system_autostart: &Path) -> LineCheck {
    let config_base = paths.autostart_dir.parent().map(Path::to_path_buf).unwrap_or_else(|| paths.home.join(".config"));
    let mut includes_unread = false;
    if let Some(file) = hypr::find_config(&config_base) {
        if let Ok(r) = hypr::read_hypr_full(&file) {
            includes_unread = !r.includes.is_empty();
            if r.lines.iter().any(|l| mentions_me(&l.text, exe, &paths.home)) {
                return LineCheck { found: Some(Found { kind: "desktop", place: tilde(&file, &paths.home) }), includes_unread };
            }
        }
    }
    if honoured != Some(false) {
        // `list` leaves out Lunaris's own entry (the Settings switch writes it), so the folders are read here.
        for dir in [paths.autostart_dir.as_path(), system_autostart] {
            if let Some(name) = autostart_entry(dir, exe, &paths.home) {
                return LineCheck { found: Some(Found { kind: "autostart", place: tilde(&dir.join(name), &paths.home) }), includes_unread };
            }
        }
    }
    if let Some(n) = user_service(&config_base, exe, &paths.home) {
        return LineCheck { found: Some(Found { kind: "service", place: n }), includes_unread };
    }
    LineCheck { found: None, includes_unread }
}

pub fn check_real(paths: &Paths, honoured: Option<bool>) -> LineCheck {
    check(paths, crate::paths::own_program().as_deref(), honoured, Path::new(SYSTEM_AUTOSTART))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Home {
        d: tempfile::TempDir,
        p: Paths,
    }

    fn home(lua: Option<&str>) -> Home {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        std::fs::create_dir_all(d.path().join(".config/hypr")).unwrap();
        // This copy of the program, and another one.
        for dir in [".local/bin", "executables"] {
            std::fs::create_dir_all(d.path().join(dir)).unwrap();
            std::fs::write(d.path().join(dir).join("lunaris"), "").unwrap();
        }
        if let Some(l) = lua {
            std::fs::write(d.path().join(".config/hypr/hyprland.lua"), l).unwrap();
        }
        Home { d, p }
    }

    fn exe(h: &Home) -> std::path::PathBuf {
        h.d.path().join(".local/bin/lunaris")
    }

    fn run(h: &Home, honoured: Option<bool>) -> LineCheck {
        check(&h.p, Some(&exe(h)), honoured, &h.d.path().join("none"))
    }

    #[test]
    fn compositor_lines_table() {
        let cases: [(&str, bool); 19] = [
            ("hl.exec_cmd(\"~/.local/bin/lunaris --hidden\")\n", true),
            ("hl.exec_cmd(\"lunaris --hidden\")\n", true),
            ("hl.exec_cmd(\n  \"lunaris --hidden\"\n)\n", true),
            ("-- hl.exec_cmd(\"lunaris --hidden\")\n", false),
            ("hl.exec_cmd(\"lunaris-helper\")\n", false),
            ("hl.exec_cmd(\"example-bar\")\n", false),
            ("hl.exec_cmd(\"~/executables/lunaris --hidden\")\n", true),
            ("hl.exec_cmd(\"$HOME/executables/lunaris --hidden\")\n", true),
            ("hl.exec_cmd(\"$HOME/gone/lunaris --hidden\")\n", false),
            ("hl.exec_cmd(\"/opt/gone/bin/lunaris --hidden\")\n", false), // it starts nothing
            ("--[[\nhl.exec_cmd(\"lunaris\")\n]]\nhl.exec_cmd(\"x\")\n", false),
            ("hl.exec_cmd(\"env A=1 lunaris --hidden\") -- start\n", true),
            ("hl.exec_cmd(\"notify-send lunaris\")\n", false),
            ("hl.exec_cmd(\"sh -c 'echo lunaris'\")\n", false),
            ("hl.exec_cmd(\"foo=bar lunaris\")\n", true),
            ("hl.exec_cmd(\"[workspace 1 silent] lunaris --hidden\")\n", true),
            ("hl.exec_cmd(\"$MY_FOLDER/lunaris\")\n", true), // not known where that is
            ("hl.exec_cmd(\"uwsm app -- lunaris --hidden\")\n", true),
            ("hl.exec_cmd(\"/x/executables/other\")\n", false),
        ];
        for (lua, want) in cases {
            let h = home(Some(lua));
            assert_eq!(run(&h, Some(false)).found.is_some(), want, "{lua}");
        }
    }

    #[test]
    fn the_older_config_format_is_read_too() {
        let h = home(None);
        std::fs::write(h.d.path().join(".config/hypr/hyprland.conf"), "# exec-once = lunaris\nexec-once = ~/.local/bin/lunaris --hidden\n").unwrap();
        assert_eq!(run(&h, Some(false)).found.unwrap().kind, "desktop");
        std::fs::write(h.d.path().join(".config/hypr/hyprland.conf"), "# exec-once = lunaris\n").unwrap();
        assert!(run(&h, Some(false)).found.is_none());
        for (line, want) in [("exec-once=lunaris --hidden", true), ("exec-once = [workspace 1 silent] lunaris --hidden", true), ("exec-once = notify-send lunaris", false), ("exec-once = ~/executables/lunaris", true), ("exec-once = /x/executables/lunaris", false)] {
            std::fs::write(h.d.path().join(".config/hypr/hyprland.conf"), format!("{line}\n")).unwrap();
            assert_eq!(run(&h, Some(false)).found.is_some(), want, "{line}");
        }
    }

    #[test]
    fn an_autostart_entry_counts_only_where_the_desktop_honours_them() {
        let h = home(Some("hl.exec_cmd(\"example-bar\")\nrequire(\"other\")\n"));
        std::fs::create_dir_all(&h.p.autostart_dir).unwrap();
        std::fs::write(h.p.autostart_dir.join("lunaris.desktop"), format!("[Desktop Entry]\nExec={} --hidden\n", exe(&h).display())).unwrap();
        let none = run(&h, Some(false));
        assert!(none.found.is_none() && none.includes_unread);
        assert_eq!(run(&h, Some(true)).found.unwrap().kind, "autostart");
        assert_eq!(run(&h, None).found.unwrap().kind, "autostart");
        // As a version before 0.2 wrote it after an update, and one for a copy that is gone: they start nothing.
        for exec in [format!("\"{} (deleted)\" --hidden", exe(&h).display()), "/opt/gone/lunaris --hidden".to_string()] {
            std::fs::write(h.p.autostart_dir.join("lunaris.desktop"), format!("[Desktop Entry]\nExec={exec}\n")).unwrap();
            assert!(run(&h, Some(true)).found.is_none(), "{exec}");
        }
    }

    #[test]
    fn a_user_service_counts_only_when_switched_on() {
        let h = home(Some(""));
        let units = h.d.path().join(".config/systemd/user");
        std::fs::create_dir_all(units.join("default.target.wants")).unwrap();
        std::fs::write(units.join("lunaris.service"), "[Service]\nExecStart=%h/.local/bin/lunaris --hidden\n").unwrap();
        assert!(run(&h, Some(false)).found.is_none(), "present but not switched on");
        std::os::unix::fs::symlink(units.join("lunaris.service"), units.join("default.target.wants/lunaris.service")).unwrap();
        std::fs::write(units.join("lunaris.service"), "[Service]\nExecStart=%h/gone/lunaris --hidden\n").unwrap();
        assert!(run(&h, Some(false)).found.is_none(), "its program is gone");
        std::fs::write(units.join("lunaris.service"), "[Service]\nExecStart=%h/executables/lunaris --hidden\n").unwrap();
        let f = run(&h, Some(false)).found.unwrap();
        assert_eq!((f.kind, f.place.as_str()), ("service", "lunaris.service"));
    }

    #[test]
    fn checking_writes_nothing() {
        let h = home(Some("hl.exec_cmd(\"example-bar\")\n"));
        let f = h.d.path().join(".config/hypr/hyprland.lua");
        let before = std::fs::read(&f).unwrap();
        let _ = run(&h, Some(true));
        assert_eq!(std::fs::read(&f).unwrap(), before);
        assert_eq!(std::fs::read_dir(h.d.path().join(".config")).unwrap().count(), 1);
    }

    #[test]
    fn no_config_at_all_means_not_found() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        assert!(check(&p, None, None, &d.path().join("none")).found.is_none());
    }
}
