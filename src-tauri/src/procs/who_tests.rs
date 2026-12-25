use super::*;

fn proc(root: &Path, pid: u32, comm: &str, exe: Option<&str>, args: &[&str], cgroup: &str, env: &[&str]) -> PathBuf {
    let d = root.join(pid.to_string());
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
    std::fs::write(d.join("cmdline"), args.iter().map(|a| format!("{a}\0")).collect::<String>()).unwrap();
    std::fs::write(d.join("cgroup"), cgroup).unwrap();
    std::fs::write(d.join("environ"), env.iter().map(|a| format!("{a}\0")).collect::<String>()).unwrap();
    if let Some(e) = exe {
        std::os::unix::fs::symlink(e, d.join("exe")).unwrap();
    }
    d
}

fn ident(comm: &str, exe: Option<&str>, args: &[&str], cgroup: &str, env: &[&str]) -> Ident {
    let t = tempfile::tempdir().unwrap();
    read(&proc(t.path(), 77, comm, exe, args, cgroup, env), 77, comm, true)
}

fn run(exe: &str, args: &[&str]) -> Ident {
    ident("x", Some(exe), args, "", &[])
}

#[test]
fn a_script_is_its_own_file_and_nothing_else_on_the_line() {
    let script = |exe: &str, args: &[&str]| run(exe, args).script.map(|p| p.to_string_lossy().into_owned());
    let py = "/usr/bin/python3.14";
    assert_eq!(script(py, &["python3", "-u", "/home/maren/tools/sync.py", "--token", "abc"]).as_deref(), Some("/home/maren/tools/sync.py"));
    assert_eq!(script(py, &["python", "sync.py", "x"]).as_deref(), Some("sync.py"));
    assert_eq!(script(py, &["python", "-X", "utf8", "sync.py"]).as_deref(), Some("sync.py"));
    assert_eq!(script(py, &["python", "-c", "print('secret')"]), None);
    assert_eq!(script(py, &["python", "-m", "http.server", "8000"]), None, "a module's name was typed");
    assert_eq!(script(py, &["python", "letter to a friend"]), None);
    assert_eq!(script("/usr/bin/node", &["node", "https://example.org/x.js"]), None);
    assert_eq!(script("/usr/bin/bash", &["/bin/bash", "/opt/example/run.sh"]).as_deref(), Some("/opt/example/run.sh"));
    assert_eq!(script("/usr/bin/bash", &["bash", "-c", "/opt/example/run.sh secret"]), None);
    assert_eq!(script("/usr/lib/jvm/java-21/bin/java", &["java", "-Xmx2G", "-jar", "/opt/example/tool.jar", "nogui"]).as_deref(), Some("/opt/example/tool.jar"));
    assert_eq!(script("/usr/lib/jvm/java-21/bin/java", &["java", "-cp", "/opt/a.jar", "org.example.Main"]), None);
    assert_eq!(script("/usr/bin/example-editor", &["example-editor", "/home/maren/diary.py"]), None, "a program that runs no scripts opened a file");
}

#[test]
fn hosts_have_a_plain_name() {
    for (exe, name) in [("/usr/bin/python3.14", "Python"), ("/usr/bin/bash", "Bash"), ("/usr/bin/dash", "Shell"), ("/usr/lib/electron39/electron", "Electron"), ("/usr/bin/node", "Node"), ("/usr/lib/jvm/x/bin/java", "Java")] {
        assert_eq!(run(exe, &["x"]).host.as_deref(), Some(name), "{exe}");
    }
    assert_eq!(run("/usr/bin/firefox", &["firefox"]).host, None);
    // npm writes its own title, with what was typed after it.
    let npm = ident("npm exec exampl", Some("/usr/bin/node"), &["npm exec example-tool@1.2 --key abc", "", ""], "", &[]);
    assert_eq!((npm.host.as_deref(), npm.script), (Some("npm"), None));
}

#[test]
fn a_script_is_shown_only_when_its_name_looks_like_a_programs() {
    let n = |p: &str| script_name(Path::new(p));
    assert_eq!(n("/home/maren/tools/sync_all-2.py").as_deref(), Some("sync_all-2.py"));
    for odd in ["/home/maren/Letter to Holt.py", "/tmp/tmpab12.sh", "/run/user/1000/x.sh", "/home/maren/.hidden.sh", "/home/maren/maren@example.org.py", "/home/maren/caf\u{e9}.py"] {
        assert_eq!(n(odd), None, "{odd}");
    }
    assert_eq!(n(&format!("/opt/{}.py", "a".repeat(60))), None);
}

#[test]
fn services_and_apps_come_from_the_control_group() {
    let u = |t: &str| unit_of(t).map(|u| (u.name, u.user));
    assert_eq!(u("0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-example\\x2drunner.slice/example-runner@lumen-1.service\n"), Some(("example-runner@lumen-1.service".into(), true)));
    assert_eq!(u("0::/system.slice/example.service/udev\n"), Some(("example.service".into(), false)), "a group below the service");
    for none in ["0::/user.slice/user-1000.slice/session-3.scope\n", "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-kitty-77.scope\n", "0::/user.slice/user-1000.slice/user@1000.service/init.scope\n", "0::/user.slice/user@1000.service/app.slice/app-org.example.Chat@autostart.service\n", ""] {
        assert_eq!(u(none), None, "{none}");
    }
    let a = |t: &str| app_in_cgroup(&format!("0::/user.slice/user@1000.service/app.slice/{t}\n"), 77);
    assert_eq!(a("app-gnome-google\\x2dchrome-77.scope").as_deref(), Some("gnome-google-chrome"));
    assert_eq!(a("app-org.example.Chat@1f2e.service").as_deref(), Some("org.example.Chat"));
    assert_eq!(a("app-org.example.Chat-76.scope"), None, "started by that app, not the app");
    assert_eq!(a("app-org.kde.konsole@1f2e.service"), None, "what a closed terminal left behind is not the terminal");
    assert_eq!(a("app-flatpak-org.example.Chat-77.scope"), None);
}

#[test]
fn steam_and_lutris_say_which_game_they_start() {
    let steam = "/home/maren/.local/share/Steam";
    let r = run(&format!("{steam}/steamrt64/reaper"), &[&format!("{steam}/steamrt64/reaper"), "SteamLaunch", "AppId=1000001", "--", "/x/proton"]);
    assert_eq!((r.launch, r.steam), (Some(Launch::Steam("1000001".into())), false));
    let quoted = run("/usr/bin/bash", &["sh", "-c", "reaper SteamLaunch AppId=1000001 -- x"]);
    assert_eq!(quoted.launch, None);
    let l = ident("lutris-wrapper:", Some("/usr/bin/python3.14"), &["lutris-wrapper: Example Racer"], "", &[]);
    assert_eq!(l.launch, Some(Launch::Lutris("Example Racer".into())));
    let plain = run("/usr/bin/python3.14", &["/usr/bin/python3", "/usr/share/lutris/bin/lutris-wrapper", "Example Racer", "0", "0", "/x/game"]);
    assert_eq!(plain.launch, Some(Launch::Lutris("Example Racer".into())));
}

#[test]
fn the_group_steam_puts_a_game_in_says_nothing_about_one_process() {
    let g = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-steam\\x2dapp1000001-77.scope\n";
    let firefox = ident("firefox", Some("/usr/lib/firefox/firefox"), &[], g, &[]);
    assert_eq!((firefox.launch, firefox.app), (None, None));
    let own = ident("steam", Some("/home/maren/.local/share/Steam/ubuntu12_32/steam"), &[], g, &[]);
    assert_eq!((own.launch, own.steam), (None, true));
}

#[test]
fn a_launch_keeps_the_names_of_the_files_on_its_line_and_no_folder() {
    let r = run("/x/Steam/ubuntu12_32/reaper", &["/x/reaper", "SteamLaunch", "AppId=3000000003", "--", "gamescope", "-W", "1920", "--", "/usr/bin/Kitty", "--hold"]);
    assert_eq!(r.asked, ["gamescope", "1920", "kitty"]);
    let r = run("/x/Steam/ubuntu12_32/reaper", &["/x/reaper", "SteamLaunch", "AppId=1000001", "--", "/x/proton", "waitforexitandrun", "Z:\\g\\Example Racer\\Racer.exe"]);
    assert_eq!(r.asked, ["proton", "waitforexitandrun", "racer.exe", "z:\\g\\example racer\\racer.exe"]);
}

#[test]
fn a_document_is_never_the_program() {
    let wine = |comm: &str, args: &[&str]| ident(comm, Some("/usr/bin/wine64-preloader"), args, "", &[]).windows;
    let letter = "C:\\users\\maren\\Love letter to Holt.txt";
    assert_eq!(wine("notepad.exe", &["notepad", letter]).as_deref(), Some("notepad"));
    assert_eq!(wine("notepad.exe", &["/usr/bin/wine", letter]).as_deref(), Some("notepad.exe"), "then the process says it");
    assert_eq!(wine("wine64-preloade", &["/usr/bin/wine", letter]), None);
    assert_eq!(wine("start", &["/usr/bin/wine", "C:\\users\\maren\\private.bat"]), None);
    assert_eq!(wine("x", &["wine", "notepad", letter]), None);
    assert_eq!(wine("x", &["C:\\Writer\\Writer.exe", letter]).as_deref(), Some("C:\\Writer\\Writer.exe"));
    assert_eq!(wine("x", &["/usr/bin/wine64", "Z:\\g\\Racer.exe", letter]).as_deref(), Some("Z:\\g\\Racer.exe"));
    assert_eq!(wine("x", &["my letter to holt", letter]), None);
}

#[test]
fn steams_own_files_are_told_from_what_it_starts() {
    let s = |p: &str| is_steam_file(&Path::new("/home/maren/.local/share/Steam").join(p));
    for own in ["steamrt64/steam", "steamrt64/steamwebhelper", "ubuntu12_32/steam", "ubuntu12_64/fossilize_replay", "steam.sh", "steamrt64/pv-runtime/x/srt-logger"] {
        assert!(s(own), "{own}");
    }
    for other in ["steamapps/common/Example Game/ubuntu12_32/game", "steamapps/common/SteamLinuxRuntime_4/pressure-vessel/bin/pv-adverb", "steamrt64/reaper", "ubuntu12_32/steam-launch-wrapper", "compatibilitytools.d/x/files/bin/wine64"] {
        assert!(!s(other), "{other}");
    }
    assert!(run("/usr/bin/bash", &["bash", "/home/maren/.local/share/Steam/steam.sh", "-x"]).steam);
}

#[test]
fn a_windows_program_is_named_by_its_own_file_and_its_prefix_is_kept() {
    let pre = "/x/Proton - Experimental/files/bin/wine64-preloader";
    let i = ident("CrBrowserMain", Some(pre), &["C:\\Program Files (x86)\\Battle.net\\Battle.net.exe", "--secret"], "", &["WINEPREFIX=/home/maren/pfx/", "SteamAppId=0", "SteamGameId=1000001", "HOME=/home/maren"]);
    assert_eq!(i.windows.as_deref(), Some("C:\\Program Files (x86)\\Battle.net\\Battle.net.exe"));
    assert_eq!((i.wine, i.gaming, i.prefix, i.steam_app.as_deref()), (true, true, Some("/home/maren/pfx".into()), Some("1000001")));
    let i = ident("Racer.exe", Some("/usr/bin/wine64-preloader"), &["/usr/bin/wine64", "Z:\\g\\Racer.exe"], "", &["STEAM_COMPAT_DATA_PATH=/x/compatdata/5"]);
    assert_eq!((i.windows.as_deref(), i.prefix), (Some("Z:\\g\\Racer.exe"), Some("/x/compatdata/5/pfx".into())));
    let office = ident("Writer.exe", Some("/usr/bin/wine-preloader"), &["C:\\Writer\\Writer.exe", "C:\\users\\maren\\diary.doc"], "", &[]);
    assert_eq!((office.gaming, office.windows.as_deref()), (false, Some("C:\\Writer\\Writer.exe")));
    let server = ident("wineserver", Some("/usr/bin/wineserver"), &["/usr/bin/wineserver"], "", &["WINEPREFIX=/p"]);
    assert_eq!((server.wine, server.windows, server.prefix), (true, None, Some("/p".into())));
}

#[test]
fn somebody_elses_environment_is_not_read() {
    let t = tempfile::tempdir().unwrap();
    let d = proc(t.path(), 9, "Racer.exe", Some("/usr/bin/wine64-preloader"), &["C:\\Racer.exe"], "", &["WINEPREFIX=/p"]);
    assert_eq!(read(&d, 9, "Racer.exe", false).prefix, None);
}

#[test]
fn launchers_their_games_and_windows_own_parts_are_told_apart() {
    let l = Part::Launcher;
    let t = [
        ("C:\\Program Files (x86)\\Battle.net\\Battle.net.exe", l("Battle.net")),
        ("C:\\ProgramData\\Battle.net\\Agent\\Agent.9999\\Agent.exe", l("Battle.net")),
        ("Z:\\home\\maren\\Downloads\\Battle.net-Setup.exe", l("Battle.net")),
        ("C:\\Program Files (x86)\\Example Quest\\_retail_\\Quest.exe", Part::Program),
        ("C:\\Program Files\\HoYoPlay\\1.5.0.0\\HYP.exe", l("HoYoPlay")),
        ("C:\\Program Files\\HoYoPlay\\games\\Example Journey game\\Journey.exe", Part::Program),
        ("C:\\Program Files (x86)\\Epic Games\\Launcher\\Engine\\Binaries\\Win64\\EpicWebHelper.exe", l("Epic Games Launcher")),
        ("C:\\Program Files\\Epic Games\\Example\\Example.exe", Part::Program),
        ("C:\\Program Files (x86)\\Ubisoft\\Ubisoft Game Launcher\\games\\Example\\Example.exe", Part::Program),
        ("C:\\Program Files (x86)\\Ubisoft\\Ubisoft Game Launcher\\upc.exe", l("Ubisoft Connect")),
        ("C:\\windows\\system32\\services.exe", Part::System),
        ("steam.exe", Part::System),
        ("C:\\Program Files (x86)\\Example Quest\\_retail_\\Utils\\BlizzardError.exe", Part::Helper),
        ("Z:\\g\\Example\\UnityCrashHandler64.exe", Part::Helper),
        ("C:\\users\\maren\\Temp\\is-AB1.tmp\\setup.exe", Part::Helper),
    ];
    for (p, want) in t {
        assert_eq!(part_of(p), want, "{p}");
    }
    // What the Games page takes for a launcher is one here too.
    for p in crate::games::appid::LAUNCHER_PROGRAMS {
        assert!(matches!(part_of(&format!("C:\\x\\{p}.exe")), Part::Launcher(_)), "{p}");
    }
    assert_eq!(windows_stem("Z:\\g\\Racer\\Binaries\\Win64\\Racer-Win64-Shipping.exe"), "Racer");
    assert_eq!(windows_stem("C:\\Example.EXE"), "Example");
}

#[test]
fn one_games_programs_share_their_folder() {
    let f = |p: &str| install_folder(p).to_lowercase();
    assert_eq!(f("C:\\Program Files (x86)\\Example Quest\\_retail_\\Quest.exe"), "example quest");
    assert_eq!(f("C:\\Program Files (x86)\\Example Quest\\_retail_\\Utils\\Voice.exe"), "example quest");
    assert_eq!(f("C:\\Games\\Example IV\\Example IV.exe"), "example iv");
    assert_eq!(f("Z:\\home\\maren\\Games\\Example IV\\x.exe"), "example iv");
    assert_eq!(f("C:\\Program Files\\HoYoPlay\\games\\Example Journey game\\Journey.exe"), "example journey game");
    assert_eq!(f("x.exe"), "");
    // Folders that hold others are nobody's: a mounted drive, somebody's own Windows folders, Steam's library at home.
    assert_eq!(f("Z:\\mnt\\games\\Example One\\bin\\one.exe"), "example one");
    assert_eq!(f("Z:\\run\\media\\maren\\Disk\\Example One\\one.exe"), "example one");
    assert_eq!(f("C:\\users\\maren\\AppData\\Local\\Example Voice\\Voice.exe"), "example voice");
    assert_eq!(f("Z:\\home\\maren\\.local\\share\\Steam\\steamapps\\common\\Example Racer\\Racer.exe"), "example racer");
    assert_eq!(f("Z:\\home\\maren\\.wine\\drive_c\\Program Files\\Example Game\\x.exe"), "example game");
    assert_eq!(f("C:\\users\\maren\\Downloads\\x.exe"), "");
    assert_eq!(install_folder("C:\\Program Files\\Example Game\\bin\\x.exe"), "Example Game");
}

#[test]
fn an_appimage_is_its_file_wherever_it_is_mounted() {
    let i = ident("example", Some("/tmp/.mount_ExampAb12Cd/usr/bin/example"), &["example"], "", &["APPIMAGE=/home/maren/Apps/Example-1.2-x86_64.AppImage"]);
    assert_eq!(i.appimage, Some("/home/maren/Apps/Example-1.2-x86_64.AppImage".into()));
    assert_eq!(run("/home/maren/Apps/Example-1.2-x86_64.AppImage", &["x"]).appimage, Some("/home/maren/Apps/Example-1.2-x86_64.AppImage".into()));
}

#[test]
fn a_name_the_kernel_cut_is_completed_from_the_first_word_only() {
    let i = ident("systemd-journal", None, &["/usr/lib/systemd/systemd-journald", "--x"], "", &[]);
    assert_eq!(i.full_name.as_deref(), Some("systemd-journald"));
    assert_eq!(ident("systemd-userwor", None, &["systemd-userwork: waiting..."], "", &[]).full_name.as_deref(), Some("systemd-userwork"));
    assert_eq!(ident("something-else-", None, &["/usr/bin/other"], "", &[]).full_name, None);
    assert_eq!(ident("short", None, &["/usr/bin/shorter"], "", &[]).full_name, None);
}

#[test]
fn programs_are_put_together_only_when_their_folders_say_so() {
    let same = |a: &str, b: &str| {
        assert_eq!(same_program(a, b), same_program(b, a), "{a} {b}");
        same_program(a, b)
    };
    // In a library of games the game's folder is known.
    assert!(same("Z:\\g\\steamapps\\common\\Example Racer\\Binaries\\Racer.exe", "S:\\common\\Example Racer\\Engine\\Sound.exe"));
    assert!(same("C:\\Games\\Example One\\bin\\one.exe", "C:\\Games\\Example One\\tools\\voice.exe"));
    assert!(!same("Z:\\mnt\\games\\Example One\\one.exe", "Z:\\mnt\\games\\Example Two\\two.exe"));
    // Elsewhere one has to lie in the other's folder: the first word may be a maker's, or somebody's own word for games.
    assert!(same("C:\\Program Files (x86)\\Example Quest\\Quest.exe", "c:/program files (x86)/example quest/Utils/Voice.exe"));
    assert!(!same("C:\\Program Files\\Example Maker\\Writer\\writer.exe", "C:\\Program Files\\Example Maker\\Paint\\paint.exe"));
    assert!(!same("D:\\Spiele\\Eins\\eins.exe", "D:\\Spiele\\Zwei\\zwei.exe"));
    assert!(same("D:\\Spiele\\Eins\\Eins.exe", "D:\\Spiele\\Eins\\Eins\\Binaries\\Win64\\Eins-Win64-Shipping.exe"));
    assert!(!same("D:\\Spiele\\tool.exe", "D:\\Spiele\\Eins\\eins.exe"));
    assert!(!same("D:\\Spiele\\tool.exe", "D:\\Spiele\\other.exe"));
    assert!(same("D:\\Racer\\Racer.exe", "D:\\Racer\\Racer\\Binaries\\Win64\\Racer-Win64-Shipping.exe"));
    assert!(same("C:\\Tactics\\launcher.exe", "C:\\Tactics\\tactics.exe"), "a name every program has");
    assert!(!same("C:\\users\\maren\\AppData\\Local\\One\\one.exe", "C:\\users\\maren\\AppData\\Roaming\\Two\\two.exe"));
    assert!(!same("C:\\users\\maren\\AppData\\Local\\One\\one.exe", "C:\\users\\maren\\AppData\\Local\\Two\\two.exe"));
    assert!(!same("C:\\Program Files\\Tool\\x.exe", "D:\\Tool\\y.exe"), "one word is not one folder");
    assert!(!same("C:\\users\\maren\\Downloads\\one.exe", "C:\\users\\maren\\Downloads\\two.exe"));
    assert!(!same("C:\\users\\maren\\Downloads\\launcher.exe", "C:\\users\\maren\\Downloads\\two.exe"));
    assert!(!same("Z:\\mnt\\one.exe", "Z:\\mnt\\two.exe") && !same("one.exe", "two.exe") && same("one.exe", "ONE.exe"));
    // The same folder as Linux and as Windows write it.
    assert!(same("/mnt/games/Example One/start.exe", "Z:\\mnt\\games\\Example One\\bin\\one.exe"));
    assert!(same("/home/maren/pfx/drive_c/Program Files/One/start.exe", "C:\\Program Files\\One\\one.exe"));
    for odd in ["", "\\", "C:", "C:\\", "x", "Z:\\mnt", "Z:\\run\\media", "Z:\\home\\maren"] {
        let _ = (same(odd, "C:\\x.exe"), install_folder(odd));
    }
}

#[test]
fn a_shell_somebody_types_in_is_told_from_one_that_runs_something() {
    let typed = |args: &[&str]| run("/usr/bin/bash", args).typed_in;
    assert!(typed(&["-bash"]) && typed(&["/bin/bash"]) && typed(&["bash", "--login"]) && typed(&["bash", "-l", "-i"]));
    assert!(!typed(&["bash", "-c", "x"]) && !typed(&["bash", "-lc", "x"]) && !typed(&["bash", "/home/maren/start.sh"]) && !typed(&["bash", "start.sh"]) && !typed(&[]));
    assert!(!run("/usr/bin/python3.14", &["python3"]).typed_in);
}
