use super::*;
use std::os::unix::fs::PermissionsExt;

const T0: i64 = 1_800_000_000;
const KEY: &str = "steam:1234";

struct Rig {
    d: tempfile::TempDir,
    paths: Paths,
    o: Overlay,
}

fn rig() -> Rig {
    rig_env(|_| None)
}

fn rig_env(env: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Rig {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::under(d.path());
    let o = Overlay::new(&paths).with_roots(&d.path().join("procroot"), &d.path().join("etcroot"), env);
    Rig { d, paths, o }
}

impl Rig {
    fn conf(&self, stem: &str) -> PathBuf {
        self.paths.home.join(".config/MangoHud").join(format!("{stem}.conf"))
    }
    fn know(&self, stem: &str) {
        self.o.exes.learn(KEY, stem, T0);
    }
    fn write(&self, stem: &str, text: &str) {
        std::fs::create_dir_all(self.conf(stem).parent().unwrap()).unwrap();
        std::fs::write(self.conf(stem), text).unwrap();
    }
    fn apply(&self, mode: Mode, record: bool) -> Result<View, String> {
        let p = self.o.preview(KEY, mode, record, T0)?;
        self.o.confirm(p.token.as_deref().ok_or("nothing to do")?, T0 + 5)
    }
}

#[test]
fn whether_mangohud_is_installed_is_looked_up_and_not_assumed() {
    let r = rig();
    assert!(!r.o.view(KEY).installed, "nothing there");
    let bin = r.d.path().join("etcroot/usr/bin");
    std::fs::create_dir_all(bin.join("mangohud")).unwrap();
    assert!(!r.o.view(KEY).installed, "a folder of that name is not the program");
    std::fs::remove_dir(bin.join("mangohud")).unwrap();
    std::fs::write(bin.join("mangohud"), "").unwrap();
    assert!(r.o.view(KEY).installed);
    // Elsewhere, when the session's own search path has it.
    let own = tempfile::tempdir().unwrap();
    std::fs::write(own.path().join("mangohud"), "").unwrap();
    let path = format!("relative::{}", own.path().display());
    assert!(rig_env(move |k| (k == "PATH").then(|| path.clone())).o.view(KEY).installed);
}

#[test]
fn the_file_text_per_mode_uses_only_verified_options_and_starts_with_the_marker() {
    let small = render(Mode::Small, false, "/x", &[]);
    let full = render(Mode::Full, false, "/x", &[]);
    let off_rec = render(Mode::Off, true, "/logs/g", &[]);
    for t in [&small, &full, &off_rec] {
        assert!(t.starts_with(MARKER), "{t}");
    }
    assert!(small.lines().any(|l| l == "fps_only") && !small.contains("output_folder"));
    for opt in ["frametime", "frame_timing", "gpu_stats", "gpu_temp", "cpu_stats", "cpu_temp", "position=top-left"] {
        assert!(full.lines().any(|l| l == opt), "{opt}");
    }
    assert!(!full.contains("fps_only"));
    assert!(off_rec.lines().any(|l| l == "no_display"), "recording with the overlay off hides the display");
    for opt in ["output_folder=/logs/g", "autostart_log=20", "log_duration=14400", "log_interval=50"] {
        assert!(off_rec.lines().any(|l| l == opt), "{opt}");
    }
    // every non-comment line is `option` or `option=value`
    for l in full.lines().chain(off_rec.lines()).filter(|l| !l.starts_with('#')) {
        assert!(l.chars().all(|c| c.is_ascii_alphanumeric() || "_=-./".contains(c)), "{l}");
    }
}

#[test]
fn a_game_whose_program_is_unknown_gets_the_play_it_once_note_and_nothing_is_written() {
    let r = rig();
    let v = r.o.view(KEY);
    assert_eq!((v.state, v.note.as_str()), ("no_program", NO_PROGRAM));
    assert!(r.o.preview(KEY, Mode::Small, false, T0).unwrap_err().contains("Play it once"));
    assert!(!r.paths.home.join(".config/MangoHud").exists());
}

#[test]
fn a_write_is_previewed_with_home_as_tilde_then_written_private_with_the_marker_and_logged() {
    let r = rig();
    r.know("wine-Racer");
    let p = r.o.preview(KEY, Mode::Full, true, T0).unwrap();
    assert_eq!(p.action, "write");
    assert_eq!(p.path, "~/.config/MangoHud/wine-Racer.conf");
    assert!(p.content.contains(&format!("output_folder=~/.local/state/lunaris/mangologs/{}", key_dir(KEY).unwrap())), "{}", p.content);
    assert!(!p.content.contains(r.paths.home.to_str().unwrap()) && !p.path.contains(r.paths.home.to_str().unwrap()));
    assert!(!r.conf("wine-Racer").exists(), "a preview writes nothing");
    let v = r.o.confirm(p.token.as_deref().unwrap(), T0 + 1).unwrap();
    assert_eq!((v.state, v.mode, v.record), ("ours", Mode::Full, true));
    let text = std::fs::read_to_string(r.conf("wine-Racer")).unwrap();
    assert!(text.starts_with(MARKER) && text.contains(&format!("output_folder={}", r.o.log_dir(KEY).unwrap().display())));
    assert_eq!(std::fs::metadata(r.conf("wine-Racer")).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(r.o.log_dir(KEY).unwrap().is_dir(), "the log folder is made for a recording game");
    let log = std::fs::read_to_string(crate::actionlog::log_path(&r.paths)).unwrap();
    assert!(log.contains("game-overlay-write") && log.contains("~/.config/MangoHud/wine-Racer.conf") && !log.contains(r.paths.home.to_str().unwrap()), "{log}");
    // the same again: nothing to do; the settings were kept
    assert_eq!(r.o.preview(KEY, Mode::Full, true, T0).unwrap().action, "nothing");
    let kept = Overlay::new(&r.paths).setting(KEY);
    assert_eq!((kept.mode, kept.record), (Mode::Full, true));
    assert!(kept.hash.is_some(), "the hash of what was written is kept");
    assert_eq!(r.o.active_mode(KEY), Some(2));
    assert!(r.o.recording(KEY));
}

#[test]
fn a_file_without_the_marker_is_never_changed_or_removed() {
    let r = rig();
    r.know("example_linux");
    for own in ["fps_only\n", "", "  # Written by Lunaris (indented, so not the marker)\n", "x# Written by Lunaris\n"] {
        r.write("example_linux", own);
        let v = r.o.view(KEY);
        assert_eq!((v.state, v.note.as_str()), ("foreign", FOREIGN));
        for (m, rec) in [(Mode::Small, false), (Mode::Off, false), (Mode::Full, true)] {
            assert_eq!(r.o.preview(KEY, m, rec, T0).unwrap_err(), FOREIGN);
        }
        assert_eq!(std::fs::read_to_string(r.conf("example_linux")).unwrap(), own);
        assert_eq!(r.o.active_mode(KEY), None);
    }
}

#[test]
fn a_link_is_the_owners_even_when_it_points_at_a_marked_file() {
    let r = rig();
    r.know("g");
    r.write("real", &render(Mode::Small, false, "/x", &[]));
    std::os::unix::fs::symlink(r.conf("real"), r.conf("g")).unwrap();
    assert_eq!(r.o.view(KEY).state, "foreign");
    assert!(r.o.preview(KEY, Mode::Off, false, T0).is_err());
    assert!(r.conf("real").exists());
}

#[test]
fn a_file_the_owner_took_over_after_the_preview_is_not_overwritten() {
    let r = rig();
    r.know("g");
    let p = r.o.preview(KEY, Mode::Small, false, T0).unwrap();
    r.write("g", "my own settings\n");
    assert_eq!(r.o.confirm(p.token.as_deref().unwrap(), T0 + 1).unwrap_err(), FOREIGN);
    assert_eq!(std::fs::read_to_string(r.conf("g")).unwrap(), "my own settings\n");
    // and the same for removing: ours, previewed for removal, then taken over
    r.o.exes.learn(KEY, "h", T0);
    r.apply(Mode::Small, false).unwrap();
    let off = r.o.preview(KEY, Mode::Off, false, T0).unwrap();
    assert_eq!(off.action, "remove");
    std::fs::write(r.conf("h"), "mine now\n").unwrap();
    assert!(r.o.confirm(off.token.as_deref().unwrap(), T0 + 2).is_err());
    assert_eq!(std::fs::read_to_string(r.conf("h")).unwrap(), "mine now\n");
}

#[test]
fn off_with_no_recording_removes_only_a_marked_file_and_logs_it() {
    let r = rig();
    r.know("wine-Racer");
    r.apply(Mode::Small, true).unwrap();
    assert!(r.conf("wine-Racer").exists());
    let p = r.o.preview(KEY, Mode::Off, false, T0).unwrap();
    assert_eq!((p.action, p.content.as_str()), ("remove", ""));
    let v = r.o.confirm(p.token.as_deref().unwrap(), T0 + 1).unwrap();
    assert_eq!((v.state, v.mode, v.record), ("none", Mode::Off, false));
    assert!(!r.conf("wine-Racer").exists());
    assert!(std::fs::read_to_string(crate::actionlog::log_path(&r.paths)).unwrap().contains("game-overlay-remove"));
    // nothing there now: nothing to do, and no token
    let again = r.o.preview(KEY, Mode::Off, false, T0).unwrap();
    assert_eq!((again.action, again.token), ("nothing", None));
    // the owner's general file is never in play
    r.write("MangoHud", "my general settings\n");
    assert_eq!(std::fs::read_to_string(r.conf("MangoHud")).unwrap(), "my general settings\n");
}

#[test]
fn recording_with_the_overlay_off_is_a_file_that_hides_the_display() {
    let r = rig();
    r.know("g");
    r.apply(Mode::Off, true).unwrap();
    let t = std::fs::read_to_string(r.conf("g")).unwrap();
    assert!(t.lines().any(|l| l == "no_display") && t.contains("autostart_log"));
    assert_eq!((r.o.active_mode(KEY), r.o.recording(KEY)), (Some(0), true));
}

#[test]
fn a_token_is_good_once_and_only_for_a_while() {
    let r = rig();
    r.know("g");
    let p = r.o.preview(KEY, Mode::Small, false, T0).unwrap();
    let t = p.token.unwrap();
    assert!(r.o.confirm("0000", T0).is_err());
    r.o.confirm(&t, T0 + 1).unwrap();
    assert!(r.o.confirm(&t, T0 + 2).unwrap_err().contains("expired"));
    let p2 = r.o.preview(KEY, Mode::Full, false, T0).unwrap();
    assert!(r.o.confirm(p2.token.as_deref().unwrap(), T0 + PREVIEW_LIFE_S + 1).is_err());
}

#[test]
fn a_changed_program_between_preview_and_confirm_stops_the_write() {
    let r = rig();
    r.know("g");
    let p = r.o.preview(KEY, Mode::Small, false, T0).unwrap();
    r.o.exes.learn(KEY, "other", T0 + 1);
    assert!(r.o.confirm(p.token.as_deref().unwrap(), T0 + 2).unwrap_err().contains("changed"));
    assert!(!r.conf("g").exists() && !r.conf("other").exists());
}

#[test]
fn the_window_never_supplies_a_path_a_key_only_names_a_folder_by_its_hash() {
    let d = key_dir("steam:1234").unwrap();
    assert!(d.starts_with("g-") && d.len() == 14 && d[2..].bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()), "{d}");
    assert_eq!(d, key_dir("steam:1234").unwrap(), "stable");
    assert_ne!(key_dir("title:\u{30b2}\u{30fc}\u{30e0} \u{591c}"), key_dir("title:\u{30b2}\u{30fc}\u{30e0} \u{671d}"), "two non-Latin titles are two folders");
    assert_ne!(key_dir("steam:1234"), key_dir("steam_1234"), "no folding of punctuation");
    assert_eq!(key_dir(""), None);
    let r = rig();
    let dir = r.o.log_dir("title:../../x").unwrap();
    assert!(dir.starts_with(r.o.logs_root()) && dir.parent() == Some(r.o.logs_root().as_path()));
    assert!(!dir.to_string_lossy().contains(".."));
}

#[test]
fn already_loaded_for_every_game_is_noticed_only_where_it_can_be_seen() {
    assert_eq!(rig().o.everywhere(), None);
    assert!(rig_env(|k| (k == "MANGOHUD").then(|| "1".to_string())).o.everywhere().unwrap().contains("MANGOHUD=1"));
    assert_eq!(rig_env(|k| (k == "MANGOHUD").then(|| "0".to_string())).o.everywhere(), None);
    let r = rig();
    let envd = r.paths.home.join(".config/environment.d");
    std::fs::create_dir_all(&envd).unwrap();
    std::fs::write(envd.join("games.conf"), "# comment\nMANGOHUD=0\n").unwrap();
    assert_eq!(r.o.everywhere(), None);
    std::fs::write(envd.join("games.conf"), "export MANGOHUD=1\n").unwrap();
    assert!(r.o.everywhere().unwrap().contains("environment.d"));
    let r2 = rig();
    std::fs::create_dir_all(r2.d.path().join("etcroot/etc")).unwrap();
    std::fs::write(r2.d.path().join("etcroot/etc/environment"), "FOO=1\nMANGOHUD=\"1\"\n").unwrap();
    assert!(r2.o.everywhere().unwrap().contains("/etc/environment"));
    // the view carries the launch option and where it goes
    let v = r.o.view(KEY);
    assert_eq!(v.launch, "mangohud %command%");
    assert!(v.launch_where.contains("Launch Options") && v.everywhere.is_some());
}

// ---- frame logs ----

fn log_text(rows: usize, ft: f64) -> String {
    let mut s = String::from("os,cpu,gpu\nx,y,z\nfps,frametime,elapsed\n");
    for i in 0..rows {
        s.push_str(&format!("{:.1},{ft:.3},{}\n", 1000.0 / ft, i));
    }
    s
}

fn put_log(r: &Rig, name: &str, text: &str, age_s: i64) -> PathBuf {
    let dir = r.o.log_dir(KEY).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs((T0 - age_s) as u64);
    std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
    p
}

#[test]
fn the_finished_log_of_a_session_is_read_and_deleted_and_others_are_left() {
    let r = rig();
    let (start, end) = (T0 - 7200, T0 - 3600);
    let mine = put_log(&r, &stamp_name(T0 - 7100), &log_text(400, 10.0), 3600 + 120);
    let mine_sum = put_log(&r, &stamp_name(T0 - 7100).replace(".csv", "_summary.csv"), "x", 3600 + 120);
    let before = put_log(&r, &stamp_name(T0 - 86_400 * 2), &log_text(400, 50.0), 86_400 * 2);
    let foreign = r.o.log_dir(KEY).unwrap().join("notes.csv");
    std::fs::write(&foreign, "x").unwrap();
    // another game's log (another folder) is not looked at
    let other_dir = r.o.log_dir("steam:9").unwrap();
    std::fs::create_dir_all(&other_dir).unwrap();
    let other = other_dir.join("h_2026-12-10_21-00-00.csv");
    std::fs::write(&other, "x").unwrap();
    let Outcome::Done(s) = r.o.read_session(KEY, start, end, 0, T0) else { panic!("no stats") };
    assert!((s.fps_avg - 100.0).abs() < 0.1 && s.rows == 400);
    assert!(!mine.exists() && !mine_sum.exists(), "read, then deleted");
    assert!(before.exists() && foreign.exists() && other.exists());
    assert_eq!(r.o.read_session(KEY, start, end, 0, T0), Outcome::None, "nothing left for this session");
}

#[test]
fn a_log_written_a_moment_ago_waits_and_one_with_too_little_is_empty() {
    let r = rig();
    let fresh = put_log(&r, &stamp_name(T0 - 1000), &log_text(400, 10.0), 10);
    assert_eq!(r.o.read_session(KEY, T0 - 3600, T0 - 20, 0, T0), Outcome::Wait);
    assert!(fresh.exists(), "a log that may still be open is not touched");
    let tiny = put_log(&r, &stamp_name(T0 - 1500), &log_text(5, 10.0), 600);
    assert_eq!(r.o.read_session(KEY, T0 - 3600, T0 - 500, 0, T0), Outcome::Empty);
    assert!(!tiny.exists());
}

#[test]
fn old_logs_are_swept_whatever_happened() {
    let r = rig();
    let p = put_log(&r, "g_2026-12-01_21-00-00.csv", "x", 0);
    assert_eq!(r.o.sweep(T0), 0);
    assert_eq!(r.o.sweep(T0 + frames::SWEEP_AFTER_S + 5), 1);
    assert!(!p.exists());
}

#[test]
fn the_latest_look_names_the_program_and_an_odd_name_gets_its_own_message() {
    use super::super::appid::Program;
    let r = rig();
    assert_eq!(r.o.view(KEY).state, "no_program");
    r.o.learn(KEY, &Program::Name("old".into()), T0);
    r.o.learn(KEY, &Program::Name("wine-Racer".into()), T0 + 5);
    let v = r.o.view(KEY);
    assert_eq!((v.state, v.conf_name.as_deref()), ("none", Some("wine-Racer.conf")));
    assert_eq!(v.name_hint, "If the overlay doesn't appear, tell Lunaris the name MangoHud shows in its log folder");
    r.o.learn(KEY, &Program::Unknown, T0 + 9);
    assert_eq!(r.o.view(KEY).conf_name.as_deref(), Some("wine-Racer.conf"), "a look that finds nothing changes nothing");
    r.o.learn(KEY, &Program::Odd, T0 + 10);
    let v = r.o.view(KEY);
    assert_eq!((v.state, v.note.as_str()), ("odd_program", "This game's program name has characters Lunaris won't put in a file name"));
    assert!(!v.note.contains("Play it once"));
    assert_eq!(r.o.preview(KEY, Mode::Small, false, T0).unwrap_err(), ODD_PROGRAM);
}

// ---- C1: links ----

const LINK_LINE: &str = "Your MangoHud folder is a link to somewhere else; Lunaris won't write through it";

#[test]
fn a_mangohud_folder_that_is_a_link_is_never_written_through() {
    let r = rig();
    r.know("g");
    let real = r.d.path().join("dotfiles/MangoHud");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::create_dir_all(r.paths.home.join(".config")).unwrap();
    std::os::unix::fs::symlink(&real, r.paths.home.join(".config/MangoHud")).unwrap();
    let p = r.o.preview(KEY, Mode::Small, false, T0).unwrap();
    assert!(p.token.is_none(), "no token: nothing can be written");
    assert_eq!(p.action, "by_hand");
    assert!(p.note.contains(LINK_LINE), "{}", p.note);
    assert!(p.content.starts_with(MARKER) && p.content.contains("fps_only"), "the text to copy by hand is shown");
    assert_eq!(r.o.view(KEY).state, "folder_link");
    assert!(std::fs::read_dir(&real).unwrap().next().is_none(), "nothing was written in the real folder");
}

#[test]
fn a_folder_that_became_a_link_between_preview_and_confirm_stops_the_write() {
    let r = rig();
    r.know("g");
    let p = r.o.preview(KEY, Mode::Small, false, T0).unwrap();
    let real = r.d.path().join("elsewhere");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::create_dir_all(r.paths.home.join(".config")).unwrap();
    std::os::unix::fs::symlink(&real, r.paths.home.join(".config/MangoHud")).unwrap();
    assert_eq!(r.o.confirm(p.token.as_deref().unwrap(), T0 + 1).unwrap_err(), LINK_LINE);
    assert!(std::fs::read_dir(&real).unwrap().next().is_none());
}

#[test]
fn a_config_folder_that_is_a_link_is_refused_too() {
    let r = rig();
    r.know("g");
    let real = r.d.path().join("cfg-real");
    std::fs::create_dir_all(real.join("MangoHud")).unwrap();
    std::os::unix::fs::symlink(&real, r.paths.home.join(".config")).unwrap();
    assert_eq!(r.o.preview(KEY, Mode::Small, false, T0).unwrap().action, "by_hand");
    assert!(std::fs::read_dir(real.join("MangoHud")).unwrap().next().is_none());
}

#[test]
fn a_temp_file_or_link_of_the_owners_in_the_folder_is_not_touched_and_a_hardlinked_file_is_not_ours() {
    let r = rig();
    r.know("g");
    r.write("keep", "mine\n");
    // the old fixed temp name as a link to the owner's file
    std::os::unix::fs::symlink(r.conf("keep"), r.conf("g").with_extension("conf.tmp")).unwrap();
    r.apply(Mode::Small, false).unwrap();
    assert_eq!(std::fs::read_to_string(r.conf("keep")).unwrap(), "mine\n");
    // a marked file with a second hard link is the owner's (changing it would change the other name too)
    std::fs::hard_link(r.conf("g"), r.conf("g2")).unwrap();
    assert_eq!(r.o.view(KEY).state, "foreign");
    assert!(r.o.preview(KEY, Mode::Off, false, T0).is_err());
    assert!(r.conf("g").exists() && r.conf("g2").exists());
    // no temp file is left behind
    let tmp: Vec<_> = std::fs::read_dir(r.conf("g").parent().unwrap()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".tmp") && n != "g.conf.tmp").collect();
    assert!(tmp.is_empty(), "{tmp:?}");
}

// ---- I1: the file replaces MangoHud.conf, so it carries the owner's options ----

fn lines(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

const GLOBAL: [&str; 14] = ["toggle_hud=Shift_R+F12", "toggle_logging=Shift_L+F2", "fps_limit=144", "position=bottom-right", "font_size=24", "text_color=FFFFFF", "gpu_name", "ram", "core_load", "fps", "histogram", "output_folder=/home/x/logs", "log_duration=30", "fps_only"];

#[test]
fn the_display_and_non_display_lists_do_not_overlap_and_name_the_options_that_matter() {
    for k in LUNARIS_KEYS.iter().chain(FULL_KEYS.iter()) {
        assert!(k.chars().all(|c| c.is_ascii_lowercase() || c == '_'));
    }
    let mut seen = std::collections::HashSet::new();
    for &k in DISPLAY_KEYS {
        assert!(seen.insert(k), "{k} twice");
        assert!(!LUNARIS_KEYS.contains(&k), "{k} is Lunaris's own, not a display option");
    }
    for k in FULL_KEYS {
        assert!(DISPLAY_KEYS.contains(&k), "{k}: what full adds is a display option");
    }
    for k in ["toggle_hud", "toggle_logging", "fps_limit", "position", "font_size", "text_color", "background_alpha", "round_corners", "output_file"] {
        assert!(!DISPLAY_KEYS.contains(&k), "{k} is not a display option");
    }
    for k in ["gpu_name", "ram", "core_load", "fps", "histogram", "fps_only", "full", "gpu_stats", "media_player", "custom_text", "custom_text_center", "network", "throttling_status", "throttling_status_graph", "fan", "present_mode", "arch", "gpu_efficiency"] {
        assert!(DISPLAY_KEYS.contains(&k), "{k}");
    }
}

#[test]
fn full_adds_its_lines_on_top_of_the_owners_options_once_and_leaves_their_position_alone() {
    let t = render(Mode::Full, false, "/x", &lines(&GLOBAL));
    for kept in ["toggle_hud=Shift_R+F12", "toggle_logging=Shift_L+F2", "fps_limit=144", "position=bottom-right", "font_size=24", "text_color=FFFFFF", "gpu_name", "ram", "core_load", "fps", "histogram"] {
        assert_eq!(t.lines().filter(|l| *l == kept).count(), 1, "{kept}\n{t}");
    }
    for added in FULL_KEYS {
        assert_eq!(t.lines().filter(|l| *l == added).count(), 1, "{added} once");
    }
    assert!(!t.contains("position=top-left"), "their position stays");
    for gone in ["output_folder=/home/x/logs", "log_duration=30", "fps_only"] {
        assert!(!t.lines().any(|l| l == gone), "{gone}");
    }
    assert!(t.starts_with(MARKER));
    assert!(render(Mode::Full, false, "/x", &lines(&["font_size=20"])).lines().any(|l| l == "position=top-left"), "no position of theirs: Lunaris's default");
}

#[test]
fn small_is_really_small_whatever_the_global_file_shows_but_keeps_the_non_display_options() {
    let t = render(Mode::Small, false, "/x", &lines(&GLOBAL));
    for gone in ["gpu_name", "ram", "core_load", "fps", "histogram", "frametime"] {
        assert!(!t.lines().any(|l| l == gone), "{gone} would make small big\n{t}");
    }
    for kept in ["toggle_hud=Shift_R+F12", "toggle_logging=Shift_L+F2", "fps_limit=144", "position=bottom-right", "font_size=24", "text_color=FFFFFF"] {
        assert!(t.lines().any(|l| l == kept), "{kept}");
    }
    assert_eq!(t.lines().filter(|l| *l == "fps_only").count(), 1);
    assert!(!t.contains("output_folder=/home/x") && !t.contains("log_duration=30"));
}

#[test]
fn off_with_recording_is_their_options_plus_no_display_and_lunaris_own_logging_lines() {
    let t = render(Mode::Off, true, "/logs/g", &lines(&GLOBAL));
    for kept in ["toggle_hud=Shift_R+F12", "gpu_name", "ram", "position=bottom-right"] {
        assert!(t.lines().any(|l| l == kept), "{kept}");
    }
    assert_eq!(t.lines().filter(|l| *l == "no_display").count(), 1);
    assert!(t.lines().any(|l| l == "output_folder=/logs/g") && t.lines().any(|l| l == "log_duration=14400"));
    assert!(!t.contains("log_duration=30") && !t.contains("/home/x/logs") && !t.lines().any(|l| l == "fps_only"));
}

#[test]
fn the_global_file_is_read_as_active_lines_only_and_bounded() {
    let r = rig();
    assert!(r.o.global_options().is_empty(), "no file, no options");
    let mut text = String::from("# a comment\n\n   \ntoggle_hud=F12\n  fps_limit=60  \nbad key=1\n$(evil)=1\nexec=echo hi\nctrl\u{7}char\n");
    text.push_str(&"x".repeat(400));
    text.push('\n');
    r.write("MangoHud", &text);
    assert_eq!(r.o.global_options(), lines(&["toggle_hud=F12", "fps_limit=60", "exec=echo hi"]));
    // lines and bytes are bounded
    let many: String = (0..2000).map(|i| format!("opt{i}=1\n")).collect();
    r.write("MangoHud", &many);
    assert_eq!(r.o.global_options().len(), GLOBAL_LINES);
    let huge: String = (0..30_000).map(|i| format!("o{i}\n")).collect();
    r.write("MangoHud", &huge);
    assert!(r.o.global_options().len() <= GLOBAL_LINES);
}

#[test]
fn the_preview_copies_the_global_options_and_says_the_file_replaces_the_global_one() {
    let r = rig();
    r.know("g");
    r.write("MangoHud", "toggle_hud=F12\nfont_size=30\n# off\n");
    let p = r.o.preview(KEY, Mode::Full, false, T0).unwrap();
    assert!(p.content.contains("toggle_hud=F12") && p.content.contains("font_size=30"), "{}", p.content);
    assert!(p.note.contains("MangoHud uses this file instead of your MangoHud.conf for this game. Lunaris copied your current settings into it; later changes to MangoHud.conf won't reach this game until you press Refresh."), "{}", p.note);
    r.o.confirm(p.token.as_deref().unwrap(), T0 + 1).unwrap();
    let v = r.o.view(KEY);
    assert_eq!(v.note, REPLACES_NOTE);
    assert!(v.replaces.contains("instead of your MangoHud.conf"));
    // the owner's general file itself was not touched
    assert_eq!(std::fs::read_to_string(r.conf("MangoHud")).unwrap(), "toggle_hud=F12\nfont_size=30\n# off\n");
}

#[test]
fn refresh_is_the_same_preview_and_picks_up_a_changed_global_file() {
    let r = rig();
    r.know("g");
    r.write("MangoHud", "font_size=30\n");
    r.apply(Mode::Full, false).unwrap();
    assert_eq!(r.o.preview(KEY, Mode::Full, false, T0).unwrap().action, "nothing", "nothing new to copy");
    r.write("MangoHud", "font_size=30\ntoggle_hud=F9\n");
    let p = r.o.preview(KEY, Mode::Full, false, T0).unwrap();
    assert_eq!(p.action, "write");
    assert!(p.content.contains("toggle_hud=F9") && !p.changed, "a refresh is not the owner's edit");
    r.o.confirm(p.token.as_deref().unwrap(), T0 + 1).unwrap();
    assert!(std::fs::read_to_string(r.conf("g")).unwrap().contains("toggle_hud=F9"));
    assert_eq!(r.o.preview(KEY, Mode::Full, false, T0).unwrap().action, "nothing");
}

#[test]
fn an_edit_of_the_marked_file_is_warned_about_before_it_is_replaced_or_removed() {
    let r = rig();
    r.know("g");
    r.apply(Mode::Small, false).unwrap();
    assert!(!r.o.view(KEY).changed);
    let p = r.o.preview(KEY, Mode::Full, false, T0).unwrap();
    assert!(!p.changed && !p.note.contains(CHANGED_NOTE), "an untouched file is replaced without the warning");
    // the owner edits it, keeping the marker line
    let mut text = std::fs::read_to_string(r.conf("g")).unwrap();
    text.push_str("my_extra_option=1\n");
    std::fs::write(r.conf("g"), text).unwrap();
    assert!(r.o.view(KEY).changed);
    let p = r.o.preview(KEY, Mode::Full, false, T0).unwrap();
    assert!(p.changed && p.note.starts_with("You changed this file; this will replace your changes."), "{}", p.note);
    let off = r.o.preview(KEY, Mode::Off, false, T0).unwrap();
    assert!(off.action == "remove" && off.changed && off.note.contains(CHANGED_NOTE));
    // writing it again clears the warning
    r.o.confirm(p.token.as_deref().unwrap(), T0 + 1).unwrap();
    assert!(!r.o.view(KEY).changed);
    // a file from before the hash was noted (no hash kept) is not accused of anything
    let mut s = r.o.setting(KEY);
    s.hash = None;
    r.o.keep(KEY, s);
    let mut text = std::fs::read_to_string(r.conf("g")).unwrap();
    text.push_str("more=1\n");
    std::fs::write(r.conf("g"), text).unwrap();
    assert!(!r.o.view(KEY).changed);
}

// ---- I3: a log belongs to one session, by the time in its name ----

#[test]
fn logs_are_matched_by_the_time_in_their_name_so_two_close_sessions_do_not_mix() {
    let r = rig();
    let (s1, e1) = (T0 - 5000, T0 - 4000);
    let (s2, e2) = (T0 - 3500, T0 - 2500);
    // the stamps are UTC in the test rig
    let name = stamp_name;
    let l1 = put_log(&r, &name(T0 - 4900), &log_text(400, 10.0), 4000);
    let l2 = put_log(&r, &name(T0 - 3400), &log_text(400, 20.0), 2500);
    let Outcome::Done(a) = r.o.read_session(KEY, s1, e1, 0, T0) else { panic!("first") };
    assert!((a.fps_avg - 100.0).abs() < 0.1, "the first session got only its own log: {a:?}");
    assert!(!l1.exists() && l2.exists(), "the later session's log is left for it");
    let Outcome::Done(b) = r.o.read_session(KEY, s2, e2, e1, T0) else { panic!("second") };
    assert!((b.fps_avg - 50.0).abs() < 0.1, "{b:?}");
    assert!(!l2.exists());
}

#[test]
fn a_log_that_began_before_the_session_window_or_before_the_previous_sessions_end_is_not_taken() {
    let r = rig();
    let name = stamp_name;
    let early = put_log(&r, &name(T0 - 5000 - 120), &log_text(400, 10.0), 4000);
    assert_eq!(r.o.read_session(KEY, T0 - 5000, T0 - 4000, 0, T0), Outcome::None, "more than a minute before the start");
    let just = put_log(&r, &name(T0 - 5000 - 30), &log_text(400, 10.0), 4000);
    assert_eq!(r.o.read_session(KEY, T0 - 5000, T0 - 4000, T0 - 5000 - 10, T0), Outcome::None, "before the previous session ended");
    assert!(matches!(r.o.read_session(KEY, T0 - 5000, T0 - 4000, 0, T0), Outcome::Done(_)), "within the minute before the start");
    assert!(early.exists() && !just.exists());
    // a log that began after the session ended is for another session
    let late = put_log(&r, &name(T0 - 3900), &log_text(400, 10.0), 3000);
    assert_eq!(r.o.read_session(KEY, T0 - 5000, T0 - 4000, 0, T0), Outcome::None);
    assert!(late.exists());
    // a file whose own time is long after the session (copied in later) is not trusted either
    let odd = put_log(&r, &name(T0 - 4500), &log_text(400, 10.0), 100);
    assert_eq!(r.o.read_session(KEY, T0 - 5000, T0 - 4000, 0, T0), Outcome::None);
    assert!(odd.exists());
}

fn stamp_name(t: i64) -> String {
    frames::utc_log_name("g", t)
}

// ---- M6: MANGOHUD=0 and MANGOHUD_CONFIGFILE ----

#[test]
fn an_explicit_off_and_the_last_assignment_win_and_a_config_file_means_per_game_files_are_ignored() {
    let r = rig();
    let envd = r.paths.home.join(".config/environment.d");
    std::fs::create_dir_all(&envd).unwrap();
    std::fs::write(envd.join("10-a.conf"), "MANGOHUD=1\n").unwrap();
    assert!(r.o.everywhere().unwrap().contains("environment.d"));
    std::fs::write(envd.join("20-b.conf"), "MANGOHUD=0\n").unwrap();
    assert_eq!(r.o.everywhere(), None, "a later file turns it off again");
    std::fs::write(envd.join("20-b.conf"), "MANGOHUD=0\nMANGOHUD=1\n").unwrap();
    assert!(r.o.everywhere().is_some(), "the last line of a file wins");
    // Lunaris's own environment is the nearest word
    let o = rig_env(|k| (k == "MANGOHUD").then(|| "0".to_string()));
    let envd2 = o.paths.home.join(".config/environment.d");
    std::fs::create_dir_all(&envd2).unwrap();
    std::fs::write(envd2.join("a.conf"), "MANGOHUD=1\n").unwrap();
    assert_eq!(o.o.everywhere(), None);
    // the config file
    assert_eq!(r.o.view(KEY).config_file_note, None);
    let c = rig_env(|k| (k == "MANGOHUD_CONFIGFILE").then(|| "/home/x/mh.conf".to_string()));
    let note = c.o.view(KEY).config_file_note.unwrap();
    assert!(note.contains("per-game files") && note.contains("no effect"), "{note}");
    std::fs::write(envd.join("30-c.conf"), "MANGOHUD_CONFIGFILE=/x/y\n").unwrap();
    assert!(r.o.config_file_note().is_some());
}

#[test]
fn a_conf_that_could_not_be_copied_fully_is_said_so_in_the_preview() {
    let r = rig();
    r.know("g");
    // complete: no note
    r.write("MangoHud", "font_size=20\n");
    assert!(!r.o.preview(KEY, Mode::Small, false, T0).unwrap().note.contains("could not be read fully"));
    // a line that is not valid UTF-8 is skipped and said
    std::fs::write(r.conf("MangoHud"), b"font_size=20\ntext=\xff\xfe\nfps_limit=60\n").unwrap();
    let p = r.o.preview(KEY, Mode::Small, false, T0).unwrap();
    assert!(p.note.starts_with("Your MangoHud.conf could not be read fully; 2 lines were copied."), "{}", p.note);
    assert!(p.content.contains("fps_limit=60") && !p.content.contains('\u{fffd}'));
    // a file over the byte bound is cut at a line boundary
    let big: String = (0..20_000).map(|i| format!("opt{i}=1\n")).collect();
    r.write("MangoHud", &big);
    let g = r.o.global_read();
    assert!(g.incomplete && !g.lines.is_empty() && g.lines.iter().all(|l| l.ends_with("=1")), "no half line");
    // unreadable although present: nothing copied, and it says so
    std::fs::write(r.conf("MangoHud"), "x=1\n").unwrap();
    std::fs::set_permissions(r.conf("MangoHud"), std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    if std::fs::File::open(r.conf("MangoHud")).is_err() {
        let p = r.o.preview(KEY, Mode::Small, false, T0).unwrap();
        assert!(p.note.contains("could not be read fully; 0 lines were copied."), "{}", p.note);
    }
}

#[test]
fn precedence_of_mangohud_settings_env_then_environment_d_then_etc() {
    // /etc says on, environment.d says off: the nearer (environment.d) wins
    let r = rig();
    std::fs::create_dir_all(r.d.path().join("etcroot/etc")).unwrap();
    std::fs::write(r.d.path().join("etcroot/etc/environment"), "MANGOHUD=1\nMANGOHUD_CONFIGFILE=/etc/x.conf\n").unwrap();
    assert!(r.o.everywhere().unwrap().contains("/etc/environment"));
    assert!(r.o.config_file_note().is_some());
    let envd = r.paths.home.join(".config/environment.d");
    std::fs::create_dir_all(&envd).unwrap();
    std::fs::write(envd.join("a.conf"), "MANGOHUD=0\nMANGOHUD_CONFIGFILE=\n").unwrap();
    assert_eq!(r.o.everywhere(), None);
    assert_eq!(r.o.config_file_note(), None, "an empty setting nearer in turns the config file off");
    // the environment Lunaris runs in beats both
    let e = rig_env(|k| (k == "MANGOHUD").then(|| "1".to_string()));
    std::fs::create_dir_all(e.paths.home.join(".config/environment.d")).unwrap();
    std::fs::write(e.paths.home.join(".config/environment.d/a.conf"), "MANGOHUD=0\n").unwrap();
    assert!(e.o.everywhere().unwrap().contains("where Lunaris runs"));
}
