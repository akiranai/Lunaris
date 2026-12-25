use super::*;
use std::fs;
use std::os::unix::fs::symlink;
use tempfile::TempDir;

/// An invented Steam folder: one main library plus whatever a test adds.
struct Steam {
    _d: TempDir,
    root: PathBuf,
}

fn put(p: &Path, n: usize) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, vec![3u8; n]).unwrap();
}

fn steam() -> Steam {
    let d = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(d.path()).unwrap().join("Steam");
    fs::create_dir_all(root.join("steamapps")).unwrap();
    Steam { _d: d, root }
}

fn manifest(lib: &Path, appid: &str, name: &str, flags: u32) {
    let text = format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{appid}\"\n\t\"name\"\t\t\"{name}\"\n\t\"StateFlags\"\t\t\"{flags}\"\n}}\n");
    let f = lib.join(format!("steamapps/appmanifest_{appid}.acf"));
    fs::create_dir_all(f.parent().unwrap()).unwrap();
    fs::write(f, text).unwrap();
}

fn no_proc() -> PathBuf {
    PathBuf::from("/nonexistent-proc-for-tests")
}

fn row<'a>(f: &'a Found, appid: &str, kind: Kind) -> &'a Leftover {
    f.leftovers.iter().find(|l| l.appid == appid && l.kind == kind).unwrap_or_else(|| panic!("no {appid} {kind:?}"))
}

#[test]
fn classifies_installed_removed_shortcut_and_odd_folders() {
    let s = steam();
    manifest(&s.root, "100", "Installed Game", 4);
    put(&s.root.join("steamapps/shadercache/100/a.bin"), 5000);
    put(&s.root.join("steamapps/shadercache/200/a.bin"), 7000);
    put(&s.root.join("steamapps/compatdata/200/pfx/system.reg"), 3000);
    put(&s.root.join("steamapps/compatdata/3074417859/x"), 100);
    put(&s.root.join("steamapps/shadercache/notanid/x"), 100);
    // A shortcut the list names.
    let mut sc = b"\x00shortcuts\x00\x000\x00\x02appid\x00".to_vec();
    sc.extend_from_slice(&3_074_417_859u32.to_le_bytes());
    sc.extend_from_slice(b"\x01AppName\x00Some Launcher\x00\x08\x08");
    put(&s.root.join("userdata/42/config/shortcuts.vdf"), 0);
    fs::write(s.root.join("userdata/42/config/shortcuts.vdf"), sc).unwrap();
    let f = find(std::slice::from_ref(&s.root), &no_proc());
    assert_eq!(row(&f, "100", Kind::Shader).state, State::Installed);
    assert_eq!(row(&f, "100", Kind::Shader).name, "Installed Game");
    assert_eq!(row(&f, "200", Kind::Shader).state, State::Removed);
    assert_eq!(row(&f, "200", Kind::Shader).name, "Game number 200");
    assert_eq!(row(&f, "3074417859", Kind::Proton).state, State::Shortcut);
    assert_eq!(row(&f, "3074417859", Kind::Proton).name, "Some Launcher");
    assert_eq!(f.leftovers.iter().find(|l| l.appid == "notanid").unwrap().state, State::Unknown);
    assert!(row(&f, "200", Kind::Shader).size >= 7000);
}

#[test]
fn a_shortcut_without_a_name_is_kept_apart() {
    let s = steam();
    put(&s.root.join("steamapps/compatdata/4000000000/x"), 10);
    let f = find(std::slice::from_ref(&s.root), &no_proc());
    assert_eq!(row(&f, "4000000000", Kind::Proton).state, State::ShortcutUnknown);
}

#[test]
fn finds_games_in_a_second_library_and_marks_a_missing_one() {
    let s = steam();
    let other = s.root.parent().unwrap().join("Library2");
    fs::create_dir_all(other.join("steamapps")).unwrap();
    let gone = s.root.parent().unwrap().join("UnmountedDrive");
    let vdf = format!("\"libraryfolders\"\n{{\n\"0\"\n{{\n\"path\" \"{}\"\n}}\n\"1\"\n{{\n\"path\" \"{}\"\n\"apps\" {{ \"300\" \"1\" }}\n}}\n\"2\"\n{{\n\"path\" \"{}\"\n}}\n}}\n", s.root.display(), other.display(), gone.display());
    fs::write(s.root.join("steamapps/libraryfolders.vdf"), vdf).unwrap();
    manifest(&other, "300", "Far Game", 4);
    put(&other.join("steamapps/shadercache/300/a"), 4000);
    put(&s.root.join("steamapps/shadercache/301/a"), 4000);
    let f = find(std::slice::from_ref(&s.root), &no_proc());
    assert_eq!(f.libraries, 2);
    assert_eq!(f.libraries_missing, 1);
    assert!(f.unticked_because_missing, "a library with no game list is missing: nothing may look safe");
    assert_eq!(row(&f, "300", Kind::Shader).state, State::Installed);
    assert_eq!(row(&f, "300", Kind::Shader).base, other.join("steamapps/shadercache"));
    assert_eq!(row(&f, "301", Kind::Shader).state, State::Removed);
}

#[test]
fn a_game_listed_by_the_library_but_with_no_manifest_still_counts_as_installed() {
    let s = steam();
    let vdf = format!("\"libraryfolders\" {{ \"0\" {{ \"path\" \"{}\" \"apps\" {{ \"500\" \"9\" }} }} }}", s.root.display());
    fs::write(s.root.join("steamapps/libraryfolders.vdf"), vdf).unwrap();
    put(&s.root.join("steamapps/shadercache/500/a"), 10);
    let f = find(std::slice::from_ref(&s.root), &no_proc());
    assert_eq!(row(&f, "500", Kind::Shader).state, State::Installed);
}

#[test]
fn same_library_reached_twice_is_listed_once() {
    let s = steam();
    let link = s.root.parent().unwrap().join("SteamLink");
    symlink(&s.root, &link).unwrap();
    put(&s.root.join("steamapps/shadercache/700/a"), 10);
    let f = find(&[s.root.clone(), link], &no_proc());
    assert_eq!(f.leftovers.iter().filter(|l| l.appid == "700").count(), 1);
    assert_eq!(f.libraries, 1);
}

#[test]
fn a_game_folder_that_is_a_link_is_never_listed() {
    let s = steam();
    let outside = s.root.parent().unwrap().join("outside");
    put(&outside.join("precious.txt"), 100);
    fs::create_dir_all(s.root.join("steamapps/shadercache")).unwrap();
    symlink(&outside, s.root.join("steamapps/shadercache/800")).unwrap();
    let f = find(std::slice::from_ref(&s.root), &no_proc());
    assert!(f.leftovers.is_empty());
}

#[test]
fn sizes_do_not_follow_links_out_of_the_folder() {
    let s = steam();
    let outside = s.root.parent().unwrap().join("big");
    put(&outside.join("huge.bin"), 1_000_000);
    put(&s.root.join("steamapps/shadercache/900/a"), 100);
    symlink(&outside, s.root.join("steamapps/shadercache/900/link")).unwrap();
    let f = find(std::slice::from_ref(&s.root), &no_proc());
    assert!(row(&f, "900", Kind::Shader).size < 100_000);
}

#[test]
fn a_huge_folder_stops_measuring_and_says_at_least() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..30 {
        put(&d.path().join(format!("f{i}")), 1);
    }
    let w = size_capped(d.path(), 10);
    assert_eq!(w.entries, 10);
    assert!(w.at_least);
    let w = size_capped(d.path(), 100);
    assert_eq!(w.entries, 30);
    assert!(!w.at_least);
}

#[test]
fn saves_need_real_files_beyond_the_empty_prefix() {
    let d = tempfile::tempdir().unwrap();
    let prefix = d.path().join("200");
    // A fresh prefix: only Wine's own skeleton.
    put(&prefix.join("pfx/drive_c/users/steamuser/Desktop/desktop.ini"), 10);
    put(&prefix.join("pfx/drive_c/users/steamuser/AppData/Local/Temp/x.tmp"), 10);
    put(&prefix.join("pfx/drive_c/windows/system32/a.dll"), 1000);
    assert_eq!(saves_in(&prefix), None);
    // A save appears.
    put(&prefix.join("pfx/drive_c/users/steamuser/Documents/My Games/G/save1.sav"), 2048);
    put(&prefix.join("pfx/drive_c/users/steamuser/Saved Games/G/slot.dat"), 10);
    let s = saves_in(&prefix).unwrap();
    assert_eq!(s.files, 2);
    assert!(s.bytes >= 2048);
    assert!(!s.at_least);
    assert_eq!(saves_in(&d.path().join("nothing")), None);
}

#[test]
fn saves_are_not_counted_through_links() {
    let d = tempfile::tempdir().unwrap();
    let prefix = d.path().join("200");
    put(&d.path().join("elsewhere/save.sav"), 5000);
    fs::create_dir_all(prefix.join("pfx/drive_c/users/steamuser")).unwrap();
    symlink(d.path().join("elsewhere"), prefix.join("pfx/drive_c/users/steamuser/Documents")).unwrap();
    symlink(d.path().join("elsewhere/save.sav"), prefix.join("pfx/drive_c/users/steamuser/file.sav")).unwrap();
    assert_eq!(saves_in(&prefix), None);
}

#[test]
fn a_removed_game_with_saves_carries_them_and_an_installed_one_does_not_look() {
    let s = steam();
    manifest(&s.root, "100", "Installed", 4);
    put(&s.root.join("steamapps/compatdata/100/pfx/drive_c/users/steamuser/Documents/a.sav"), 100);
    put(&s.root.join("steamapps/compatdata/200/pfx/drive_c/users/steamuser/Documents/a.sav"), 100);
    put(&s.root.join("steamapps/compatdata/201/pfx/drive_c/windows/a.dll"), 100);
    let f = find(std::slice::from_ref(&s.root), &no_proc());
    assert!(row(&f, "100", Kind::Proton).saves.is_none());
    assert_eq!(row(&f, "200", Kind::Proton).saves.as_ref().map(|s| s.files), Some(1));
    assert!(row(&f, "201", Kind::Proton).saves.is_none());
}

#[test]
fn running_and_busy_games_are_marked() {
    let s = steam();
    manifest(&s.root, "10", "Running One", 4 | 64);
    manifest(&s.root, "11", "Updating", 4 | 1024);
    manifest(&s.root, "12", "Quiet", 4);
    manifest(&s.root, "13", "Launched", 4);
    for id in ["10", "11", "12", "13"] {
        put(&s.root.join(format!("steamapps/shadercache/{id}/a")), 10);
    }
    // A process whose command line names game 13, as Steam's launcher does.
    let proc = tempfile::tempdir().unwrap();
    put(&proc.path().join("4242/cmdline"), 0);
    fs::write(proc.path().join("4242/cmdline"), b"reaper\0SteamLaunch\0AppId=13\0--\0game\0").unwrap();
    fs::write(proc.path().join("self"), b"x").unwrap();
    let f = find(std::slice::from_ref(&s.root), proc.path());
    assert!(row(&f, "10", Kind::Shader).busy.as_deref().unwrap().contains("running"));
    assert!(row(&f, "11", Kind::Shader).busy.is_some());
    assert!(row(&f, "12", Kind::Shader).busy.is_none());
    assert!(row(&f, "13", Kind::Shader).busy.as_deref().unwrap().contains("running"));
}

#[test]
fn running_appids_ignores_odd_arguments() {
    let proc = tempfile::tempdir().unwrap();
    fs::create_dir_all(proc.path().join("1")).unwrap();
    fs::write(proc.path().join("1/cmdline"), b"x\0AppId=\0AppId=12x\0AppId=77\0").unwrap();
    assert_eq!(running_appids(proc.path()).0.into_iter().collect::<Vec<_>>(), vec!["77".to_string()]);
    assert!(running_appids(&no_proc()).0.is_empty());
}

#[test]
fn manifest_busy_reads_the_file_again() {
    let s = steam();
    manifest(&s.root, "5", "G", 4);
    let f = s.root.join("steamapps/appmanifest_5.acf");
    assert!(!manifest_busy(&f));
    manifest(&s.root, "5", "G", 4 | 64);
    assert!(manifest_busy(&f));
    assert!(!manifest_busy(&s.root.join("steamapps/appmanifest_6.acf")));
}

#[test]
fn damaged_manifests_and_library_files_do_not_stop_the_scan() {
    let s = steam();
    fs::write(s.root.join("steamapps/libraryfolders.vdf"), b"\"libraryfolders\" { \"0\" { \"path\" \"/ro").unwrap();
    fs::write(s.root.join("steamapps/appmanifest_19.acf"), [0xff, 0xfe, 0, 1, 2]).unwrap();
    manifest(&s.root, "10", "Fine", 4);
    put(&s.root.join("steamapps/shadercache/10/a"), 10);
    put(&s.root.join("steamapps/shadercache/19/a"), 10);
    let f = find(std::slice::from_ref(&s.root), &no_proc());
    assert_eq!(row(&f, "10", Kind::Shader).state, State::Installed);
    assert_eq!(row(&f, "19", Kind::Shader).state, State::Removed);
}

#[test]
fn no_steam_gives_nothing() {
    let d = tempfile::tempdir().unwrap();
    assert!(steam_roots(d.path()).is_empty());
    let f = find(&[], &no_proc());
    assert_eq!(f, Found::default());
}

#[test]
fn steam_roots_finds_the_usual_places_once() {
    let d = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(d.path()).unwrap();
    fs::create_dir_all(home.join(".local/share/Steam")).unwrap();
    fs::create_dir_all(home.join(".steam")).unwrap();
    symlink(home.join(".local/share/Steam"), home.join(".steam/steam")).unwrap();
    assert_eq!(steam_roots(&home), vec![home.join(".local/share/Steam")]);
}

#[test]
fn ids_below_ten_and_odd_names_are_unknown() {
    let s = steam();
    put(&s.root.join("steamapps/compatdata/0/x"), 10);
    put(&s.root.join("steamapps/compatdata/9/x"), 10);
    put(&s.root.join("steamapps/compatdata/10/x"), 10);
    let f = find(std::slice::from_ref(&s.root), &no_proc());
    assert_eq!(row(&f, "0", Kind::Proton).state, State::Unknown);
    assert_eq!(row(&f, "9", Kind::Proton).state, State::Unknown);
    assert_eq!(row(&f, "10", Kind::Proton).state, State::Removed);
}

#[test]
fn the_base_is_the_kind_folder_and_a_link_there_is_flagged() {
    let s = steam();
    put(&s.root.join("steamapps/compatdata/20/x"), 10);
    let real = s.root.parent().unwrap().join("real-shaders");
    put(&real.join("30/a"), 10);
    symlink(&real, s.root.join("steamapps/shadercache")).unwrap();
    let f = find(std::slice::from_ref(&s.root), &no_proc());
    assert_eq!(row(&f, "20", Kind::Proton).base, s.root.join("steamapps/compatdata"));
    assert!(!row(&f, "20", Kind::Proton).linked);
    assert!(row(&f, "30", Kind::Shader).linked);
}

#[test]
fn saves_also_come_from_program_data_and_new_top_level_folders() {
    let d = tempfile::tempdir().unwrap();
    let prefix = d.path().join("200");
    put(&prefix.join("pfx/drive_c/ProgramData/Microsoft/Windows/x.dat"), 10);
    put(&prefix.join("pfx/drive_c/ProgramData/Package Cache/vc/y.exe"), 10);
    put(&prefix.join("pfx/drive_c/windows/system32/a.dll"), 10);
    put(&prefix.join("pfx/drive_c/Program Files/Common/z.dll"), 10);
    assert_eq!(saves_in(&prefix), None);
    put(&prefix.join("pfx/drive_c/ProgramData/SomeGame/slot1.sav"), 10);
    assert_eq!(saves_in(&prefix).unwrap().files, 1);
    put(&prefix.join("pfx/drive_c/Games/Thing/progress.bin"), 10);
    put(&prefix.join("pfx/drive_c/Games/Thing/more.bin"), 10);
    assert_eq!(saves_in(&prefix).unwrap().files, 3);
}

#[test]
fn newest_processes_are_read_first_and_none_are_skipped() {
    let proc = tempfile::tempdir().unwrap();
    for pid in 1..=2500u32 {
        fs::create_dir_all(proc.path().join(pid.to_string())).unwrap();
    }
    fs::write(proc.path().join("2500/cmdline"), b"reaper\0AppId=4242\0").unwrap();
    fs::write(proc.path().join("1/cmdline"), b"AppId=7\0").unwrap();
    let (ids, complete) = running_appids(proc.path());
    assert!(complete);
    assert!(ids.contains("4242") && ids.contains("7"));
}

#[test]
fn in_use_looks_at_environment_cwd_exe_and_unreadable_command_lines() {
    use std::os::unix::fs::PermissionsExt;
    let proc = tempfile::tempdir().unwrap();
    let folder = proc.path().join("elsewhere/compatdata/200");
    fs::create_dir_all(&folder).unwrap();
    let budget = Duration::from_secs(5);
    assert_eq!(in_use(&folder, proc.path(), budget), InUse::No);
    let p1 = proc.path().join("11");
    fs::create_dir_all(&p1).unwrap();
    fs::write(p1.join("environ"), format!("WINEPREFIX={}/pfx\0", folder.display())).unwrap();
    assert!(matches!(in_use(&folder, proc.path(), budget), InUse::Yes(_)));
    // A prefix of another game is not this one (compatdata/2000 versus compatdata/200).
    fs::write(p1.join("environ"), format!("WINEPREFIX={}0/pfx\0", folder.display())).unwrap();
    assert_eq!(in_use(&folder, proc.path(), budget), InUse::No);
    let p2 = proc.path().join("12");
    fs::create_dir_all(&p2).unwrap();
    fs::write(p2.join("environ"), "").unwrap();
    fs::set_permissions(p2.join("environ"), fs::Permissions::from_mode(0o000)).unwrap();
    fs::write(p2.join("cmdline"), format!("x\0{}/pfx\0", folder.display())).unwrap();
    assert!(matches!(in_use(&folder, proc.path(), budget), InUse::Yes(_)));
    assert_eq!(in_use(&folder, proc.path(), Duration::ZERO), InUse::TimedOut);
}

#[test]
fn installed_anywhere_reads_every_library_fresh() {
    let s = steam();
    let other = s.root.parent().unwrap().join("Lib2");
    fs::create_dir_all(other.join("steamapps")).unwrap();
    let vdf = format!("\"libraryfolders\" {{ \"0\" {{ \"path\" \"{}\" }} \"1\" {{ \"path\" \"{}\" }} }}", s.root.display(), other.display());
    fs::write(s.root.join("steamapps/libraryfolders.vdf"), vdf).unwrap();
    let roots = vec![s.root.clone()];
    assert!(!installed_anywhere(&roots, "300"));
    manifest(&other, "300", "Far", 4);
    assert!(installed_anywhere(&roots, "300"));
}

#[test]
fn running_appids_says_so_when_it_ran_out_of_time() {
    let proc = tempfile::tempdir().unwrap();
    fs::create_dir_all(proc.path().join("5")).unwrap();
    let (_, complete) = running_appids_within(proc.path(), Duration::ZERO);
    assert!(!complete);
    assert!(running_appids_within(proc.path(), Duration::from_secs(5)).1);
}

#[test]
fn in_use_sees_a_prefix_reached_through_a_link_and_an_unresolvable_one() {
    let proc = tempfile::tempdir().unwrap();
    let real = proc.path().join("real/steamapps/compatdata/200");
    fs::create_dir_all(real.join("pfx")).unwrap();
    // The way Steam sets it: through an alias for the Steam folder.
    symlink(proc.path().join("real"), proc.path().join("alias")).unwrap();
    let p1 = proc.path().join("11");
    fs::create_dir_all(&p1).unwrap();
    fs::write(p1.join("environ"), format!("STEAM_COMPAT_DATA_PATH={}/steamapps/compatdata/200\0", proc.path().join("alias").display())).unwrap();
    let budget = Duration::from_secs(5);
    assert!(matches!(in_use(&real, proc.path(), budget), InUse::Yes(_)), "through a symlinked parent");
    // A value that no longer resolves, but names the same id under steamapps/compatdata.
    fs::write(p1.join("environ"), "WINEPREFIX=/gone/Steam/steamapps/compatdata/200/pfx\0").unwrap();
    assert!(matches!(in_use(&real, proc.path(), budget), InUse::Yes(_)));
    fs::write(p1.join("environ"), "WINEPREFIX=/gone/Steam/steamapps/compatdata/201/pfx\0").unwrap();
    assert_eq!(in_use(&real, proc.path(), budget), InUse::No);
    // A `..` that climbs out of the folder is not inside it.
    fs::write(p1.join("environ"), format!("WINEPREFIX={}/../201\0", real.display())).unwrap();
    assert_eq!(in_use(&real, proc.path(), budget), InUse::No);
    // The working folder through the alias.
    fs::remove_file(p1.join("environ")).unwrap();
    symlink(proc.path().join("alias/steamapps/compatdata/200/pfx"), p1.join("cwd")).unwrap();
    assert!(matches!(in_use(&real, proc.path(), budget), InUse::Yes(_)));
}

#[test]
fn a_linked_steamapps_makes_the_library_listed_only() {
    let s = steam();
    let real = s.root.parent().unwrap().join("real-steamapps");
    put(&real.join("shadercache/40/a"), 10);
    fs::remove_dir_all(s.root.join("steamapps")).unwrap();
    symlink(&real, s.root.join("steamapps")).unwrap();
    let f = find(std::slice::from_ref(&s.root), &no_proc());
    assert!(row(&f, "40", Kind::Shader).linked);
}

#[test]
fn a_games_folder_in_use_is_told_with_the_games_name() {
    let t = crate::procs::trees::Tree::load("wine-outside-steam");
    let folder = Path::new("/home/maren/Games/tactics");
    assert_eq!(in_use(folder, t.path(), Duration::from_secs(5)), InUse::Yes("Example Tactics".into()));
}

#[test]
fn one_games_name_comes_from_its_library_and_a_shortcuts_from_the_owners_list() {
    let home = tempfile::tempdir().unwrap();
    let steam = home.path().join(".local/share/Steam");
    fs::create_dir_all(steam.join("steamapps")).unwrap();
    fs::write(steam.join("steamapps/appmanifest_1000001.acf"), "\"AppState\" { \"appid\" \"1000001\" \"name\" \"Example Racer\" }").unwrap();
    fs::create_dir_all(steam.join("userdata/7/config")).unwrap();
    let mut b = b"\x00shortcuts\x00\x000\x00\x02appid\x00".to_vec();
    b.extend_from_slice(&3_000_000_001u32.to_le_bytes());
    b.extend_from_slice(b"\x01AppName\x00Example Launcher\x00\x08\x08");
    fs::write(steam.join("userdata/7/config/shortcuts.vdf"), b).unwrap();
    assert_eq!(library_name(home.path(), "1000001").as_deref(), Some("Example Racer"));
    assert_eq!(library_name(home.path(), "3000000001").as_deref(), Some("Example Launcher"));
    assert_eq!(library_name(home.path(), "1000002"), None);
    assert_eq!(library_name(home.path(), "0"), None);
}
