use super::*;
use crate::procs::trees::{names, row, Tree};

fn write(p: PathBuf, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn entry(dir: &Path, id: &str, name: &str, exec: &str) {
    write(dir.join("apps").join(format!("{id}.desktop")), &format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n"));
}

/// Names from a folder of this test, never from this computer.
fn book(d: &Path) -> Book {
    Book::new(Places { apps: vec![d.join("apps")], path_dirs: vec![], user_units: vec![d.join("units")], system_units: vec![], home: Some(d.join("home")) })
}

#[test]
fn programs_carry_the_name_of_their_app_their_service_or_their_script() {
    let d = tempfile::tempdir().unwrap();
    entry(d.path(), "zen", "Zen Browser", "/opt/zen-browser-bin/zen-bin %u");
    entry(d.path(), "org.example.Chat", "Example Chat", "/usr/bin/flatpak run org.example.Chat");
    entry(d.path(), "example-board", "Example Board", "/usr/bin/example-board %U");
    write(d.path().join("units/example-runner@.service"), "[Unit]\nDescription=Example runner %i (Moonbase)\n[Service]\nExecStart=/home/maren/runner/run.sh\n");
    let t = Tree::load("apps-and-services");
    let v = t.rows_with(&mut book(d.path()));
    assert_eq!(names(&v), ["Example Board", "Example Chat", "Example Notes", "Example runner (Moonbase)", "Flatpak-portal", "Python script", "Zen Browser", "mapper.jar", "npm", "sync_all.py"]);
    assert!(row(&v, "Zen Browser").known_app && !row(&v, "sync_all.py").known_app);
    // Nothing of a command line but the script's own file, anywhere in what the window gets.
    let sent = serde_json::to_string(&v).unwrap();
    for secret in ["abc", "token", "secret", "Letter", "/home", "maren", "1.2"] {
        assert!(!sent.contains(secret), "{secret} in {sent}");
    }
}

#[test]
fn the_kernels_threads_are_one_row_called_linux() {
    let s = Tree::load("apps-and-services").snap();
    let v = crate::procs::top(&s, &s, crate::procs::By::Cpu, 1000, 100);
    let k = row(&v, KERNEL);
    assert_eq!((k.pids.as_slice(), k.mine), (&[2, 30, 31][..], false));
}

#[test]
fn a_service_without_a_usable_description_has_its_own_name() {
    let d = tempfile::tempdir().unwrap();
    let mut b = book(d.path());
    let mut name = |unit: &str| b.unit_name(&Unit { name: unit.into(), user: true });
    assert_eq!(name("example-sync.service").as_deref(), Some("Example-sync"));
    write(d.path().join("units/a.service"), "Description=/usr/bin/example --key abc\n");
    assert_eq!(name("a.service").as_deref(), Some("A"), "a command is not a description");
    write(d.path().join("units/b.service"), "Description=See https://example.org\n");
    assert_eq!(name("b.service").as_deref(), Some("B"));
    // Started from a command line: neither its name nor its description says anything.
    assert_eq!(name("run-u123.service"), None);
    assert_eq!(name("run-p100-i200.service"), None);
    assert_eq!(name("run-r0a1b2c3d.service"), None);
    assert_eq!(name("dbus-:1.2-org.example.x@0.service"), None);
    // Kept: the file is not read again.
    write(d.path().join("units/example-sync.service"), "Description=Other\n");
    assert_eq!(name("example-sync.service").as_deref(), Some("Example-sync"));
}

#[test]
fn two_apps_that_share_a_program_do_not_lend_it_their_name() {
    let d = tempfile::tempdir().unwrap();
    entry(d.path(), "office-writer", "Example Writer", "/usr/bin/office --writer");
    entry(d.path(), "office-calc", "Example Calc", "/usr/bin/office --calc");
    entry(d.path(), "browser", "Example Browser", "/usr/bin/browser");
    entry(d.path(), "browser-app-1", "Some Page", "/usr/bin/browser --app=1");
    let t = Tree::of("[10] parent=1300\ncomm=office\nexe=/usr/bin/office\n[11] parent=1300\ncomm=browser\nexe=/usr/bin/browser\n");
    assert_eq!(names(&t.rows_with(&mut book(d.path()))), ["Example Browser", "Office"]);
}

#[test]
fn an_app_is_found_by_its_desktop_group_and_what_it_started_is_not_it() {
    let d = tempfile::tempdir().unwrap();
    entry(d.path(), "org.example.Mail", "Example Mail", "/usr/bin/example-mail-wrapper");
    let g = "/user.slice/user-1000.slice/user@1000.service/app.slice/app-org.example.Mail-10.scope";
    let t = Tree::of(&format!("[10] parent=1300\ncomm=mail-main\nexe=/usr/lib/x/mail-main\ngroup={g}\n[12] parent=1200\ncomm=leftover\nexe=/usr/bin/leftover\ngroup={g}\n"));
    assert_eq!(names(&t.rows_with(&mut book(d.path()))), ["Example Mail", "Leftover"]);
}

#[test]
fn a_game_is_called_what_the_games_page_calls_it_then_what_its_library_calls_it() {
    let d = tempfile::tempdir().unwrap();
    let steam = d.path().join("home/.local/share/Steam");
    write(steam.join("steamapps/appmanifest_1000001.acf"), "\"AppState\"\n{\n\t\"appid\"\t\"1000001\"\n\t\"name\"\t\"Example Racer\"\n}\n");
    let t = Tree::load("steam-game");
    let mut b = book(d.path());
    let v = t.rows_with(&mut b);
    assert_eq!(names(&v), ["Example Racer", "Steam"]);
    assert_eq!(row(&v, "Steam").carries[0].name, "Example Racer");
    b.set_games(Box::new(|| vec![("steam:1000001".into(), "Example Racer Deluxe".into())]));
    assert_eq!(names(&t.rows_with(&mut b)), ["Example Racer Deluxe", "Steam"]);
    // Behind a shortcut the number says nothing, the program does.
    let t = Tree::load("steam-launcher");
    b.set_games(Box::new(|| vec![("quest".into(), "Example Quest Online".into())]));
    assert_eq!(names(&t.rows_with(&mut b)), ["Battle.net", "Example Quest Online", "Steam"]);
}

#[test]
fn a_windows_program_the_games_page_knows_is_a_game_however_it_was_started() {
    let t = Tree::load("wine-outside-steam");
    let mut b = Book::default();
    assert!(!row(&t.rows_with(&mut b), "Paint").game);
    b.set_games(Box::new(|| vec![("paint".into(), "Example Paint Party".into())]));
    let v = t.rows_with(&mut b);
    assert!(row(&v, "Example Paint Party").game);
    assert!(row(&v, "Wine").carries.iter().any(|c| c.game && c.name == "Example Paint Party"));
}

#[test]
fn a_program_file_that_only_says_launcher_gives_its_folders_name() {
    assert_eq!(windows_label("C:\\Games\\Example IV\\launcher.exe"), "Example IV");
    assert_eq!(windows_label("C:\\Games\\Example IV\\iv.exe"), "Iv");
    assert_eq!(windows_label("launcher.exe"), "Launcher");
}

#[test]
fn appimages_lose_their_version() {
    for (f, n) in [("Example_Notes-2.1.0-x86_64.AppImage", "Example Notes"), ("example-v3-linux.AppImage", "Example"), ("Example.AppImage", "Example"), ("2048.AppImage", "2048")] {
        assert_eq!(appimage_name(Path::new(f)), n);
    }
}

#[test]
fn what_an_electron_app_is_called_by_its_folder() {
    let f = |p: &str| app_folder(Path::new(p), "Electron");
    assert_eq!(f("/usr/lib/example-board/resources/app.asar").as_deref(), Some("example-board"));
    assert_eq!(f("/usr/lib/example/dist/main.js").as_deref(), Some("example"));
    assert_eq!(f("/opt/example").as_deref(), Some("example"));
    assert_eq!(f("app.js"), None);
    assert_eq!(app_folder(Path::new("/home/maren/tools/x.js"), "Node"), None, "a script's folder may be anybody's");
}

#[test]
fn a_known_program_costs_no_file() {
    let d = tempfile::tempdir().unwrap();
    entry(d.path(), "zen", "Zen Browser", "/opt/zen-browser-bin/zen-bin %u");
    let t = Tree::load("apps-and-services");
    let n = crate::procs::Names::new(book(d.path()));
    let look = || {
        let s = n.snapshot_as(t.path(), 4096, 4000);
        n.top(&s, &s, crate::procs::By::Cpu, 1000, 100)
    };
    let first = look();
    let reads = n.slow_reads();
    // Without the files a name comes from, every name stays.
    for f in ["exe", "cmdline", "environ"] {
        std::fs::remove_file(t.path().join("7500").join(f)).unwrap_or_else(|e| panic!("{f}: {e}"));
    }
    std::fs::remove_dir_all(d.path().join("apps")).unwrap();
    let again = look();
    assert_eq!(n.slow_reads(), reads);
    assert_eq!(names(&first).len(), names(&again).len());
    assert!(names(&again).contains(&"Zen Browser"));
}

#[test]
fn a_process_that_becomes_another_program_is_looked_at_again() {
    let t = Tree::of("[10] parent=1300\ncomm=sh\nexe=/usr/bin/bash\nargs=sh | -c | x\n");
    let n = crate::procs::Names::default();
    let look = || n.of(&n.snapshot_as(t.path(), 4096, 4000), 10);
    assert_eq!(look().as_deref(), Some("Bash"));
    t.add("[10] parent=1300\ncomm=example-editor\nexe=/usr/bin/example-editor\n");
    assert_eq!(look().as_deref(), Some("Example-editor"));
}

#[test]
fn an_app_the_desktop_knows_is_no_part_of_the_game_that_opened_it() {
    let d = tempfile::tempdir().unwrap();
    entry(d.path(), "example-voice", "Example Voice", "/opt/voice/Voice");
    entry(d.path(), "example-board", "Example Board", "/usr/bin/example-board %U");
    write(d.path().join("apps/farm.desktop"), "[Desktop Entry]\nName=Example Farm Deluxe\nExec=/home/maren/Games/farm/farm\nCategories=Game;\n");
    let t = Tree::load("native-games");
    t.add("[6110] parent=6103\nis=Example Voice\ncomm=Voice\nexe=/opt/voice/Voice\n[6111] parent=6110\nis=Example Voice\ncomm=Voice\nexe=/opt/voice/Voice\n[6112] parent=6110\nis=Example Voice\ncomm=helper\nexe=/opt/voice/lib/helper\n");
    t.add("[6120] parent=6103\nis=Example Board\ncomm=electron\nexe=/usr/lib/electron39/electron\nargs=electron | /usr/lib/example-board/app.asar\n[6121] parent=6120\nis=Example Board\ncomm=electron\nexe=/usr/lib/electron39/electron\nargs=electron | --type=zygote\n");
    let v = t.rows_with(&mut book(d.path()));
    assert_eq!(names(&v), ["Chess", "Chromium", "Example Board", "Example Farm", "Example Voice", "Firefox", "Lutris", "Steam"]);
    assert_eq!(row(&v, "Example Farm").pids, [6101, 6102, 6103], "an entry that says it is a game does not cut the game in two");
    assert_eq!((row(&v, "Example Voice").pids.as_slice(), row(&v, "Example Board").pids.as_slice()), (&[6110, 6111, 6112][..], &[6120, 6121][..]));
    // The game is over: what it opened is still not called after it.
    for p in [6103, 6104, 6105] {
        std::fs::remove_dir_all(t.path().join(p.to_string())).unwrap();
    }
    for (p, up) in [(6110, "6101"), (6120, "6101")] {
        let f = t.path().join(p.to_string()).join("stat");
        let s = std::fs::read_to_string(&f).unwrap().replace(" 6103 ", &format!(" {up} "));
        std::fs::write(&f, s).unwrap();
    }
    std::fs::remove_dir_all(t.path().join("6102")).unwrap();
    let v = t.rows_with(&mut book(d.path()));
    assert_eq!(names(&v), ["Chess", "Chromium", "Example Board", "Example Voice", "Lutris", "Steam"]);
    let first = row(&v, "Example Voice");
    assert_eq!((first.pids.as_slice(), first.game), (&[6101, 6110, 6111, 6112][..], false));
    assert_eq!(first.carries.iter().map(|c| (c.name.as_str(), c.ends)).collect::<Vec<_>>(), [("Example Board", true)], "Lutris's wrapper would end it too");
}

#[test]
fn a_description_with_a_computer_an_address_or_a_person_in_it_is_not_shown() {
    let d = tempfile::tempdir().unwrap();
    let mut b = book(&d.path().join("x"));
    b.places.user_units = vec![d.path().join("units")];
    b.places.home = Some("/home/maren".into());
    let mut name = |unit: &str, said: &str| {
        let file = unit.split_once('@').map_or(unit.to_string(), |(n, _)| format!("{n}@.service"));
        write(d.path().join("units").join(file), &format!("[Unit]\nDescription={said}\n"));
        b.unit_name(&Unit { name: unit.into(), user: true }).unwrap()
    };
    assert_eq!(name("a@maren.service", "Example sync for %i"), "Example sync");
    assert_eq!(name("a2@maren.service", "Example sync (%i)"), "Example sync");
    assert_eq!(name("a3@lumen-1.service", "Example runner %I - nightly"), "Example runner - nightly");
    assert_eq!(name("a4@maren.service", "%p"), "a4");
    assert_eq!(name("a5@maren.service", "%i"), "A5", "nothing is left, so its own name");
    assert_eq!(name("a6@maren.service", "Runs %n"), "Runs a6");
    for (i, said) in ["Tunnel to nas.example.org", "Tunnel to lumen-desk.local (backup)", "Copies to 192.0.2.7", "Copies to 192.0.2.7:8080", "Copies to [2001:db8::7]", "Tunnel to lumen-desk:22", "Backup for maren", "Backup for Maren's phone"].iter().enumerate() {
        assert_eq!(name(&format!("tunnel{i}.service"), said), format!("Tunnel{i}"), "{said}");
    }
    assert_eq!(name("ok1.service", "Example daemon 2.1, a small one."), "Example daemon 2.1, a small one.");
    assert_eq!(name("ok2.service", "Sound: the example server"), "Sound: the example server");
}

#[test]
fn a_part_is_never_called_by_a_name_that_is_not_shown() {
    // Started by its own name, a script gives its process that name.
    let t = Tree::of("[10] parent=1300\ncomm=Letter to Holt.\nexe=/usr/bin/python3.14\nargs=/usr/bin/python3 | /home/maren/Letter to Holt.py\n[11] parent=10\ncomm=Letter to Holt.\nexe=/usr/bin/python3.14\nargs=/usr/bin/python3 | /home/maren/tools/sync.py\n");
    let v = t.rows();
    assert_eq!((names(&v), v[0].part_names.clone()), (vec!["Python script"], vec!["Python".to_string(), "sync.py".to_string()]));
    assert!(!serde_json::to_string(&v).unwrap().contains("Letter"));
}

#[test]
fn a_document_is_not_a_programs_name() {
    let t = Tree::of("[10] parent=1300\ncomm=notepad.exe\nexe=/usr/bin/wine64-preloader\nargs=notepad | C:\\users\\maren\\Love letter to Holt.txt\n[11] parent=1300\ncomm=wine64-preloade\nexe=/usr/bin/wine64-preloader\nargs=/usr/bin/wine | C:\\users\\maren\\private plan.txt\n");
    let v = t.rows();
    let sent = serde_json::to_string(&v).unwrap();
    assert!(names(&v).contains(&"Notepad"), "{:?}", names(&v));
    assert!(!sent.contains("etter") && !sent.contains("plan"), "{sent}");
}
