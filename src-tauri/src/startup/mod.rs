//! The Startup page: everything that starts with the PC in one list, what the
//! start costs in time, and a reversible switch for the owner's own background
//! services. Nothing here edits the Hyprland config or any system file.

pub mod autostart;
pub mod boottime;
pub mod found;
pub mod hypr;
mod install;
pub mod switch;
pub mod units;

use crate::paths::Paths;
use crate::runner::Runner;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Where the system-wide autostart entries live (read-only).
pub const SYSTEM_AUTOSTART: &str = "/etc/xdg/autostart";

#[derive(Clone, Debug, Serialize)]
pub struct DesktopGroup {
    /// The config file, shown with `~` for the home folder; None when there is none.
    pub file: Option<String>,
    pub lines: Vec<hypr::HyprLine>,
    pub includes: Vec<String>,
    /// Why there is nothing to list (missing, huge, not a file).
    pub problem: Option<String>,
    pub can_edit: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct AutostartGroup {
    pub honoured: bool,
    pub entries: Vec<autostart::AutostartEntry>,
}

#[derive(Clone, Debug, Serialize)]
pub struct StartupInfo {
    pub boot: Option<boottime::BootTime>,
    pub desktop: DesktopGroup,
    pub services: Vec<units::UserUnit>,
    pub autostart: AutostartGroup,
    pub system: Vec<units::SystemService>,
    /// What Undo would take back, like "switched off example-updater"; None when there is nothing to undo.
    pub undo_label: Option<String>,
}

/// The home folder written as `~`, for showing a path without the owner's name in it.
pub fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

fn config_base(paths: &Paths) -> PathBuf {
    paths.autostart_dir.parent().map(Path::to_path_buf).unwrap_or_else(|| paths.home.join(".config"))
}

fn desktop_group(paths: &Paths) -> DesktopGroup {
    let Some(file) = hypr::find_config(&config_base(paths)) else {
        return DesktopGroup { file: None, lines: vec![], includes: vec![], problem: Some("No Hyprland config file was found, so there is nothing to list here.".into()), can_edit: false };
    };
    let shown = Some(tilde(&file, &paths.home));
    match hypr::read_hypr_full(&file) {
        Ok(r) => DesktopGroup { file: shown, lines: r.lines, includes: r.includes, problem: None, can_edit: true },
        Err(m) => DesktopGroup { file: shown, lines: vec![], includes: vec![], problem: Some(m), can_edit: false },
    }
}

pub fn info(paths: &Paths, runner: &dyn Runner, system_autostart: &Path, memory: &dyn switch::Memory, undo_label: Option<String>) -> StartupInfo {
    let boot = {
        let argv = vec!["systemd-analyze".to_string()];
        runner.run_c_locale(&argv).ok().filter(|o| o.status == 0).and_then(|o| boottime::parse_analyze(&String::from_utf8_lossy(&o.stdout)))
    };
    let honoured = units::autostart_honoured(runner);
    let env = switch::Env { paths, system_autostart, runner, memory };
    switch::remember_from_log(&env);
    let services = units::user_units(paths, runner, &memory.instances());
    // A remembered service that is on again (switched on outside Lunaris) is no longer "remembered as off".
    switch::forget_enabled(&env, &services);
    StartupInfo {
        boot,
        desktop: desktop_group(paths),
        services,
        autostart: AutostartGroup { honoured, entries: autostart::list(&paths.autostart_dir, system_autostart) },
        system: units::system_services(runner),
        undo_label,
    }
}

/// The fixed command that opens the config at a line: `zeditor file:line`, else
/// `zed file:line` when one is on the PATH, else `xdg-open file`.
pub fn editor_argv(file: &Path, line: u32, on_path: &dyn Fn(&str) -> bool) -> Vec<String> {
    let f = file.to_string_lossy();
    for editor in ["zeditor", "zed"] {
        if on_path(editor) {
            return vec![editor.to_string(), format!("{f}:{line}")];
        }
    }
    vec!["xdg-open".to_string(), f.into_owned()]
}

pub fn program_on_path(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| std::fs::metadata(d.join(name)).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)))
}

/// "Open in editor": the file is the one the backend found; the window names only a line,
/// which must be one of the lines that were listed.
pub fn open_in_editor(paths: &Paths, line_no: u32, runner: &dyn Runner, on_path: &dyn Fn(&str) -> bool) -> Result<(), String> {
    let file = hypr::find_config(&config_base(paths)).ok_or("No Hyprland config file was found.")?;
    let lines = hypr::read_hypr(&file)?;
    if !lines.iter().any(|l| l.line_no == line_no) {
        return Err("That line is no longer in the file.".into());
    }
    runner.spawn_detached(&editor_argv(&file, line_no, on_path)).map_err(|_| "Lunaris could not open an editor.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    #[test]
    fn editor_argv_is_fixed_and_one_element_per_argument() {
        let f = Path::new("/c/hypr/hyprland.lua");
        let has = |names: &'static [&'static str]| move |n: &str| names.contains(&n);
        assert_eq!(editor_argv(f, 12, &has(&["zeditor", "zed"])), ["zeditor", "/c/hypr/hyprland.lua:12"]);
        assert_eq!(editor_argv(f, 12, &has(&["zed"])), ["zed", "/c/hypr/hyprland.lua:12"]);
        assert_eq!(editor_argv(f, 12, &has(&[])), ["xdg-open", "/c/hypr/hyprland.lua"]);
        let spaced = Path::new("/c d/h;x.lua");
        assert_eq!(editor_argv(spaced, 1, &has(&["zed"])), ["zed", "/c d/h;x.lua:1"]);
    }

    fn paths_with_config(lua: &str) -> (tempfile::TempDir, Paths) {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        std::fs::create_dir_all(d.path().join(".config/hypr")).unwrap();
        std::fs::write(d.path().join(".config/hypr/hyprland.lua"), lua).unwrap();
        (d, p)
    }

    #[test]
    fn open_in_editor_uses_the_backends_file_and_a_listed_line_only() {
        let (d, p) = paths_with_config("-- x\nhl.exec_cmd(\"example-bar\")\n");
        let r = FakeRunner::new().reply(&["zeditor"], 0, b"", b"");
        open_in_editor(&p, 2, &r, &|n| n == "zeditor").unwrap();
        let want = d.path().join(".config/hypr/hyprland.lua").to_string_lossy().into_owned();
        assert_eq!(r.calls(), vec![vec!["zeditor".to_string(), format!("{want}:2")]]);
        assert!(open_in_editor(&p, 1, &r, &|_| true).unwrap_err().contains("no longer"));
        assert!(open_in_editor(&p, 99, &r, &|_| true).is_err());
        assert_eq!(r.calls().len(), 1);
    }

    #[test]
    fn open_in_editor_without_a_config_does_nothing() {
        let d = tempfile::tempdir().unwrap();
        let r = FakeRunner::new();
        assert!(open_in_editor(&Paths::under(d.path()), 1, &r, &|_| true).is_err());
        assert!(r.calls().is_empty());
    }

    #[test]
    fn the_page_data_survives_a_missing_config_and_dead_commands() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        let i = info(&p, &FakeRunner::new(), &d.path().join("none"), &switch::NoMemory, None);
        assert!(i.boot.is_none() && i.desktop.file.is_none() && i.desktop.problem.is_some() && !i.autostart.honoured);
        assert!(i.services.is_empty() && i.system.is_empty() && i.undo_label.is_none());
    }

    #[test]
    fn a_config_that_cannot_be_read_says_so_and_nothing_else_breaks() {
        let (d, p) = paths_with_config("");
        std::fs::write(d.path().join(".config/hypr/hyprland.lua"), vec![b'-'; 2 * 1024 * 1024 + 1]).unwrap();
        let r = FakeRunner::new().reply(&["systemd-analyze"], 0, include_bytes!("../../tests/fixtures/startup/analyze-long.txt"), b"");
        let i = info(&p, &r, &d.path().join("none"), &switch::NoMemory, None);
        assert!(i.desktop.problem.as_deref().unwrap().contains("larger than 2 MB"));
        assert_eq!(i.desktop.file.as_deref(), Some("~/.config/hypr/hyprland.lua"));
        assert!(i.boot.unwrap().password_wait_likely);
    }

    #[test]
    fn the_config_file_is_byte_identical_after_info_and_open_in_editor() {
        let lua = "-- generic\nhl.exec_cmd(\"example-bar\")\nhl.exec_cmd(\n  \"example-two\"\n)\n";
        let (d, p) = paths_with_config(lua);
        let file = d.path().join(".config/hypr/hyprland.lua");
        let before = (std::fs::read(&file).unwrap(), std::fs::metadata(&file).unwrap().modified().unwrap());
        let r = FakeRunner::new().reply(&["zeditor"], 0, b"", b"");
        let i = info(&p, &r, &d.path().join("none"), &switch::NoMemory, None);
        assert_eq!(i.desktop.lines.len(), 2);
        open_in_editor(&p, 2, &r, &|n| n == "zeditor").unwrap();
        open_in_editor(&p, 3, &r, &|n| n == "zeditor").unwrap();
        let after = (std::fs::read(&file).unwrap(), std::fs::metadata(&file).unwrap().modified().unwrap());
        assert_eq!(before, after);
        let names: Vec<String> = std::fs::read_dir(file.parent().unwrap()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["hyprland.lua"], "no other file appears next to it");
    }

    #[test]
    fn tilde_hides_the_home_folder() {
        assert_eq!(tilde(Path::new("/h/u/.config/a"), Path::new("/h/u")), "~/.config/a");
        assert_eq!(tilde(Path::new("/etc/x"), Path::new("/h/u")), "/etc/x");
    }
}
