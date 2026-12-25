use crate::procs::trees::{asked, desk, names, row, Tree};
use crate::procs::{Book, Carried, EndResult, ProgramUse};

fn carried(v: &[Carried]) -> Vec<(&str, bool, bool)> {
    v.iter().map(|c| (c.name.as_str(), c.game, c.ends)).collect()
}

#[test]
fn a_game_is_its_own_row_and_steam_keeps_only_its_own_parts() {
    let t = Tree::load("steam-game");
    let v = t.rows();
    assert_eq!(names(&v), ["Racer", "Steam"]);
    let (game, steam) = (row(&v, "Racer"), row(&v, "Steam"));
    assert!(game.game && !steam.game);
    assert_eq!(game.pids, [5020, 5021, 5022, 5023, 5024, 5030, 5031, 5032, 5033]);
    assert_eq!(steam.pids, [5000, 5010, 5011, 5012, 5013, 5040]);
    assert_eq!(carried(&steam.carries), [("Racer", true, false)]);
    assert!(game.carries.is_empty());
    // The parts are named without what was typed or where they are.
    assert_eq!(game.part_names, ["CrashReportClient", "Racer", "proton", "pv-adverb", "reaper", "services", "srt-bwrap", "steam-launch-wr", "wineserver"]);
}

#[test]
fn closing_a_game_signals_the_game_only_and_closing_steam_not_the_game() {
    let t = Tree::load("steam-game");
    let v = t.rows();
    assert_eq!(asked(&t, row(&v, "Racer")), (EndResult::Ended, vec![5020, 5021, 5022, 5023, 5024, 5030, 5031, 5032, 5033]));
    assert_eq!(asked(&t, row(&v, "Steam")), (EndResult::Ended, vec![5000, 5010, 5011, 5012, 5013, 5040]));
}

#[test]
fn a_game_that_starts_after_the_question_changes_steams_fingerprint() {
    let t = Tree::load("steam-game");
    let with = row(&t.rows(), "Steam").clone();
    for p in 5020..=5033 {
        let _ = std::fs::remove_dir_all(t.path().join(p.to_string()));
    }
    let without = row(&t.rows(), "Steam").clone();
    assert_eq!(with.pids, without.pids);
    assert!(without.carries.is_empty());
    assert_ne!(with.fingerprint, without.fingerprint);
}

#[test]
fn a_launcher_inside_proton_and_its_game_are_two_rows() {
    let t = Tree::load("steam-launcher");
    let v = t.rows();
    assert_eq!(names(&v), ["Battle.net", "Quest", "Steam"]);
    let (l, g, s) = (row(&v, "Battle.net"), row(&v, "Quest"), row(&v, "Steam"));
    assert_eq!(g.pids, [5040, 5041, 5042], "the game, its helper and its crash reporter");
    assert_eq!(l.pids, [5021, 5023, 5030, 5031, 5032, 5033, 5034], "the launcher holds what both stand on");
    assert_eq!((l.game, g.game), (false, true));
    assert_eq!(carried(&l.carries), [("Quest", true, true)], "without Wine's server the game cannot go on");
    let mut c = carried(&s.carries);
    c.sort_unstable();
    assert_eq!(c, [("Battle.net", false, false), ("Quest", true, false)]);
    assert!(g.carries.is_empty());
    assert_eq!(asked(&t, g), (EndResult::Ended, vec![5040, 5041, 5042]));
    // Without a game there is only the launcher, under its own name.
    for p in 5040..=5042 {
        std::fs::remove_dir_all(t.path().join(p.to_string())).unwrap();
    }
    assert_eq!(names(&t.rows()), ["Battle.net", "Steam"]);
}

#[test]
fn gamescope_and_its_own_x_server_belong_to_the_game_and_the_browser_does_not() {
    let t = Tree::load("gamescope-game");
    let v = t.rows();
    assert_eq!(names(&v), ["Farm", "Firefox", "Steam"]);
    let g = row(&v, "Farm");
    assert_eq!(g.pids, [5015, 5016, 5021, 5030]);
    assert_eq!(carried(&g.carries), [("Firefox", false, false)], "it may not survive the window it is in");
    assert_eq!(asked(&t, g).0, EndResult::Ended);
    assert_eq!(row(&v, "Firefox").pids, [5040, 5041], "a browser the game opened for a link is not closed with it");
    // The session's own X server stays out of reach.
    let s = t.snap();
    let all = crate::procs::top(&s, &s, crate::procs::By::Cpu, 1000, 100);
    let x = all.iter().find(|r| r.pids == [1310] || r.pids.contains(&1310)).unwrap();
    assert!(x.critical);
    assert_eq!(asked(&t, x), (EndResult::NotAllowed, vec![]));
}

#[test]
fn steam_from_flatpak_and_its_game_are_two_rows_too() {
    let (g, s) = ("/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-com.valvesoftware.Steam-5000.scope", "/home/maren/.var/app/com.valvesoftware.Steam/.local/share/Steam");
    let t = Tree::of(&format!("[5000] parent=1300\ncomm=bwrap\nexe=/usr/bin/bwrap\ngroup={g}\n[5001] parent=5000\ncomm=steam\nexe={s}/ubuntu12_32/steam\ngroup={g}\n[5002] parent=5001\ncomm=reaper\nexe={s}/ubuntu12_32/reaper\nargs=x | SteamLaunch | AppId=1000002\ngroup={g}\n[5003] parent=5002 mem=90\ncomm=farm\nexe={s}/steamapps/common/Example Farm/farm\ngroup={g}\n"));
    let v = t.rows();
    assert_eq!(names(&v), ["Farm", "Steam"]);
    assert_eq!((row(&v, "Farm").pids.as_slice(), row(&v, "Steam").pids.as_slice()), (&[5002, 5003][..], &[5000, 5001][..]));
    assert_eq!(carried(&row(&v, "Steam").carries), [("Farm", true, false)]);
}

#[test]
fn an_x_server_outside_a_game_is_never_let_through() {
    // gamescope as somebody's whole session, and an X server that only sits somewhere below a game.
    let t = Tree::of("[5015] parent=1300\ncomm=gamescope-wl\nexe=/usr/bin/gamescope\n[5016] parent=5015\ncomm=Xwayland\nexe=/usr/bin/Xwayland\n");
    assert!(names(&t.rows()).is_empty(), "critical, so not offered");
    let t = Tree::load("steam-game");
    t.add("[5050] parent=5023\ncomm=Xwayland\nexe=/usr/bin/Xwayland\n");
    assert_eq!(names(&t.rows()), ["Steam"], "not started by gamescope: the whole row stays closed to closing");
}

#[test]
fn a_shortcut_to_a_browser_is_that_browser() {
    let t = Tree::of("[5010] parent=1300\ncomm=steam\nexe=/home/maren/.local/share/Steam/ubuntu12_32/steam\n[5021] parent=5010\ncomm=reaper\nexe=/home/maren/.local/share/Steam/ubuntu12_32/reaper\nargs=reaper | SteamLaunch | AppId=3000000002\n[5022] parent=5021\ncomm=firefox\nexe=/usr/lib/firefox/firefox\n");
    let v = t.rows();
    assert_eq!(names(&v), ["Firefox", "Steam"]);
    assert_eq!(row(&v, "Firefox").pids, [5021, 5022]);
}

#[test]
fn windows_programs_outside_steam_are_grouped_by_their_folder() {
    let t = Tree::load("wine-outside-steam");
    let v = t.rows();
    assert_eq!(names(&v), ["Example Tactics", "Heroic", "Lutris", "Paint", "Skies", "Wine", "Writer"]);
    let skies = row(&v, "Skies");
    assert_eq!((skies.game, skies.pids.as_slice()), (true, &[6003, 6004][..]));
    assert_eq!(carried(&row(&v, "Heroic").carries), [("Skies", true, false)]);
    let tactics = row(&v, "Example Tactics");
    assert_eq!((tactics.game, tactics.pids.as_slice()), (true, &[6101, 6102][..]));
    assert_eq!(carried(&row(&v, "Lutris").carries), [("Example Tactics", true, false)]);
    // Two programs in one Wine folder: closing one leaves the other, and the shared part says who hangs on it.
    let (w, p, shared) = (row(&v, "Writer"), row(&v, "Paint"), row(&v, "Wine"));
    assert_eq!((w.game, w.pids.as_slice(), p.pids.as_slice()), (false, &[6202][..], &[6203][..]));
    assert_eq!(shared.pids, [6200, 6201]);
    let mut c = carried(&shared.carries);
    c.sort_unstable();
    assert_eq!(c, [("Paint", false, true), ("Writer", false, true)]);
}

#[test]
fn a_service_with_its_scripts_and_jobs_is_one_row_that_cannot_be_closed() {
    let t = Tree::load("apps-and-services");
    let v = t.rows();
    let r = v.iter().find(|r| r.pids.contains(&7002)).unwrap();
    assert_eq!(r.pids, [7000, 7001, 7002, 7003, 7004]);
    assert!(r.service);
    assert_eq!(asked(&t, r), (EndResult::NotAllowed, vec![]));
}

#[test]
fn the_parts_of_a_flatpak_app_and_of_an_appimage_are_found_together() {
    let t = Tree::load("apps-and-services");
    let v = t.rows();
    let chat = row(&v, "Chat");
    assert_eq!(chat.pids, [7200, 7201, 7211]);
    assert!(!chat.service);
    let portal = v.iter().find(|r| r.pids == [7210]).unwrap();
    assert_eq!(asked(&t, portal), (EndResult::NotAllowed, vec![]), "Flatpak's own service stays closed to closing");
    assert_eq!(row(&v, "Example Notes").pids, [7300, 7301]);
}

#[test]
fn an_apps_crash_watcher_is_part_of_the_app() {
    let t = Tree::of("[10] parent=1300\ncomm=board\nexe=/opt/board/board\n[11] parent=1200\ncomm=chrome_crashpad\nexe=/opt/board/chrome_crashpad_handler\n[12] parent=1200\ncomm=chrome_crashpad\nexe=/opt/gone/chrome_crashpad_handler\n");
    let v = t.rows();
    assert_eq!(names(&v), ["Board", "Chrome_crashpad_handler"]);
    assert_eq!(row(&v, "Board").pids, [10, 11]);
}

#[test]
fn somebody_elses_processes_never_join_a_group_of_the_owner() {
    let t = Tree::load("steam-game");
    t.add("[5060] parent=5023 uid=1001\ncomm=other\nexe=/usr/bin/other\n[5061] parent=1 uid=1001\ncomm=steam\nexe=/home/holt/.local/share/Steam/ubuntu12_32/steam\n");
    let v = t.rows();
    assert!(!row(&v, "Racer").pids.contains(&5060));
    let mine: Vec<_> = v.iter().filter(|r| r.name == "Steam").map(|r| (r.mine, r.pids.contains(&5061))).collect();
    assert!(mine.contains(&(true, false)) && mine.contains(&(false, true)), "{mine:?}");
}

fn recorded() -> Vec<String> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/proc-trees");
    let mut files: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path().file_stem().unwrap().to_string_lossy().into_owned()).collect();
    files.sort();
    assert!(files.len() >= 12, "{files:?}");
    files
}

/// Every name the question says before `r` is closed.
fn said(r: &ProgramUse) -> Vec<&str> {
    r.carries.iter().chain(&r.also).map(|c| c.name.as_str()).chain([r.name.as_str()]).chain(r.inside.as_deref()).collect()
}

/// Whether `r` is an app like any other: its helpers are not named one by one.
fn ordinary(t: &Tree, r: &ProgramUse) -> bool {
    let s = t.snap();
    let launcher = r.pids.iter().any(|p| s.procs[p].who.steam || s.procs[p].who.wine || ["heroic", "legendary", "lutris"].contains(&s.procs[p].comm.as_str()));
    !r.game && !r.terminal && !launcher
}

/// What closing any row of the tree would end without the question naming it. `loose`: programs opened from somewhere,
/// which an ordinary app does not name.
fn unnamed(t: &Tree, what: &str, book: &mut Book, loose: &[u32]) -> Vec<String> {
    let mut wrong = Vec::new();
    for r in t.rows_with(book) {
        let names = said(&r);
        for pid in asked(t, &r).1 {
            let is = t.is(pid);
            let named = is == "-" || is.split(" or ").any(|is| names.iter().any(|n| n.eq_ignore_ascii_case(is)));
            if !named && !(loose.contains(&pid) && ordinary(t, &r)) {
                wrong.push(format!("{what}: closing {} would end {is} ({pid}); said: {names:?}", r.name));
            }
        }
    }
    wrong
}

/// The top process of a program as the installed version finds it.
fn installed_top(s: &crate::procs::ProcSnapshot, pid: u32) -> u32 {
    let mut cur = pid;
    for _ in 0..64 {
        let Some(p) = s.procs.get(&cur) else { break };
        let Some(up) = s.procs.get(&p.ppid) else { break };
        if p.ppid <= 1 || up.uid != p.uid || crate::procs::STOPPERS.contains(&up.comm.as_str()) {
            break;
        }
        cur = p.ppid;
    }
    cur
}

/// Two rows with one name whose processes the installed version showed as one program.
fn doubled(t: &Tree, what: &str, book: &mut Book) -> Vec<String> {
    let s = t.snap();
    let v = t.rows_with(book);
    let tops = |r: &ProgramUse| -> std::collections::BTreeSet<u32> { r.pids.iter().map(|p| installed_top(&s, *p)).collect() };
    let mut wrong = Vec::new();
    for (i, a) in v.iter().enumerate() {
        for b in v[i + 1..].iter().filter(|b| b.name == a.name && !tops(a).is_disjoint(&tops(b))) {
            wrong.push(format!("{what}: two rows are called {}: {:?} and {:?}", a.name, a.pids, b.pids));
        }
    }
    wrong
}

/// Every row of every recorded tree that can be closed: whatever would be signalled is the row's own, or the question
/// names it; and no program became two rows with one name.
#[test]
fn one_click_ends_only_what_the_question_names() {
    let d = tempfile::tempdir().unwrap();
    let mut wrong = Vec::new();
    for mut book in [Book::default(), desk(d.path())] {
        for f in recorded() {
            let t = Tree::load(&f);
            wrong.extend(unnamed(&t, &f, &mut book, &[]));
            wrong.extend(doubled(&t, &f, &mut book));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same with a browser, a terminal and programs nobody knows opened from any process, and after any process has
/// ended (what it had started then hangs below whatever is above it, as below Steam's wrapper).
#[test]
fn one_click_ends_only_what_the_question_names_wherever_things_hang() {
    let d = tempfile::tempdir().unwrap();
    let mut book = desk(d.path());
    let mut wrong = Vec::new();
    for f in recorded() {
        let t = Tree::load(&f);
        let pids: Vec<u32> = t.snap().procs.into_keys().filter(|p| t.path().join(p.to_string()).join("is").exists()).collect();
        for &pid in &pids {
            // What is started from a process sits in that one's group.
            let group = std::fs::read_to_string(t.path().join(format!("{pid}/cgroup"))).unwrap();
            let group = format!("group={}", group.trim().trim_start_matches("0::"));
            let new = [
                format!("[9100] parent={pid}\nis=Falkon\ncomm=falkon\nexe=/usr/bin/falkon"),
                "[9101] parent=9100\nis=Falkon\ncomm=falkon-helper\nexe=/usr/lib/falkon-helper".into(),
                format!("[9110] parent={pid}\nis=Foot\ncomm=foot\nexe=/usr/bin/foot"),
                "[9111] parent=9110\nis=-\ncomm=nu\nexe=/usr/bin/nu\nargs=nu".into(),
                "[9112] parent=9111\nis=Helix\ncomm=helix\nexe=/usr/bin/helix".into(),
                format!("[9120] parent={pid}\nis=Pastebox\ncomm=pastebox\nexe=/home/maren/apps/pastebox/pastebox"),
                format!("[9121] parent={pid}\nis=Syncthing\ncomm=syncthing\nexe=/usr/bin/syncthing"),
                format!("[9122] parent={pid}\nis=watch.py\ncomm=python3\nexe=/usr/bin/python3.14\nargs=python3 | /home/maren/tools/watch.py"),
            ];
            t.add(&new.map(|p| format!("{p}\n{group}\n")).concat());
            let at = format!("{f}, opened from {pid}");
            wrong.extend(unnamed(&t, &at, &mut book, &[9120, 9121, 9122]));
            wrong.extend(doubled(&t, &at, &mut book));
            // (None when gamescope is the desktop and was started for it.)
            let rows = t.rows_with(&mut book);
            let r: Vec<_> = rows.iter().filter(|r| r.pids.contains(&9100)).map(|r| (r.name.as_str(), r.pids.as_slice())).collect();
            if r.iter().any(|r| *r != ("Falkon", &[9100, 9101])) || (r.is_empty() && !f.starts_with("gamescope-s")) {
                wrong.push(format!("{at}: the browser has no row of its own: {r:?}"));
            }
            // A terminal says what was typed into it.
            if let Some(foot) = rows.iter().find(|r| r.pids.contains(&9110)) {
                if !said(foot).iter().any(|n| n.eq_ignore_ascii_case("helix")) {
                    wrong.push(format!("{at}: {} does not name the editor in it", foot.name));
                }
            }
            for p in [9100, 9101, 9110, 9111, 9112, 9120, 9121, 9122] {
                std::fs::remove_dir_all(t.path().join(p.to_string())).unwrap();
            }
        }
        for &pid in &pids {
            let t = Tree::load(&f);
            let up = t.snap().procs[&pid].ppid;
            std::fs::remove_dir_all(t.path().join(pid.to_string())).unwrap();
            for &p in pids.iter().filter(|p| **p != pid) {
                let stat = t.path().join(p.to_string()).join("stat");
                let s = std::fs::read_to_string(&stat).unwrap();
                std::fs::write(&stat, s.replacen(&format!(") S {pid} "), &format!(") S {up} "), 1)).unwrap();
            }
            let at = format!("{f}, {pid} ended");
            wrong.extend(unnamed(&t, &at, &mut book, &[]));
            wrong.extend(doubled(&t, &at, &mut book));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn by_desk(f: &str) -> (Tree, Vec<ProgramUse>) {
    let d = tempfile::tempdir().unwrap();
    let t = Tree::load(f);
    let v = t.rows_with(&mut desk(d.path()));
    (t, v)
}

fn also(r: &ProgramUse) -> Vec<&str> {
    r.also.iter().map(|c| c.name.as_str()).collect()
}

fn told(r: &ProgramUse) -> Vec<&str> {
    r.carries.iter().map(|c| c.name.as_str()).collect()
}

#[test]
fn an_app_the_desktop_runs_as_a_service_is_one_row_with_its_helpers() {
    let (t, v) = by_desk("app-services");
    assert_eq!(names(&v), ["Clangd", "Example Chat", "Firefox", "Kate", "Make"]);
    assert_eq!(told(row(&v, "Kate")), ["Firefox", "Make"]);
    let kate = row(&v, "Kate");
    assert_eq!(asked(&t, kate), (EndResult::Ended, vec![8000, 8001, 8002, 8006]));
    assert_eq!(row(&v, "Clangd").pids, [8003], "it left the editor's side and is not the editor");
    assert_eq!(row(&v, "Firefox").pids, [8004, 8005]);
    assert_eq!(row(&v, "Example Chat").pids, [8100, 8101, 8102], "the script and the app it starts are one");
    // Where a process does not say who it is, the one with a parent in the same group is not the app.
    let g = "group=/user.slice/user-1000.slice/user@1000.service/app.slice/app-org.kde.kate@1.service";
    let t = Tree::of(&format!("[10] parent=1200\ncomm=kate\nexe=/usr/bin/kate\n{g}\n[11] parent=10\ncomm=clangd\nexe=/usr/bin/clangd\n{g}\n[12] parent=11\ncomm=clangd\nexe=/usr/bin/clangd\n{g}\n"));
    let d = tempfile::tempdir().unwrap();
    let v = t.rows_with(&mut desk(d.path()));
    assert_eq!((names(&v), v[0].pids.as_slice()), (vec!["Kate"], &[10, 11, 12][..]));
}

#[test]
fn what_is_typed_into_a_flatpak_editors_shell_is_no_part_of_the_editor() {
    let (t, v) = by_desk("flatpak-editor");
    assert_eq!(names(&v), ["Cargo", "Code", "Vim"]);
    assert_eq!(asked(&t, row(&v, "Code")), (EndResult::Ended, vec![8200, 8201, 8202, 8203, 8204, 8210]));
    assert_eq!((row(&v, "Vim").pids.as_slice(), row(&v, "Cargo").pids.as_slice()), (&[8211][..], &[8212, 8213][..]));
    assert_eq!(told(row(&v, "Code")), ["Cargo", "Vim"], "it may take them along");
}

#[test]
fn a_game_without_a_wrapper_is_no_part_of_a_flatpak_steam_nor_of_heroic() {
    let (t, v) = by_desk("flatpak-steam");
    assert_eq!(names(&v), ["Farm", "Sailing", "Steam"]);
    let s = row(&v, "Sailing");
    assert_eq!((asked(&t, s).1.as_slice(), s.game), (&[8320, 8321][..], true));
    assert_eq!(asked(&t, row(&v, "Steam")).1, [8300, 8301, 8302]);
    assert_eq!(told(row(&v, "Steam")), ["Sailing", "Farm"]);
    let (t, v) = by_desk("heroic-native");
    assert_eq!(names(&v), ["Harbor", "Heroic"]);
    let (g, h) = (row(&v, "Harbor"), row(&v, "Heroic"));
    assert_eq!((asked(&t, g).1.as_slice(), g.game), (&[8403, 8404, 8405, 8406][..], true));
    assert_eq!(asked(&t, h).1, [8400, 8401, 8402, 8407]);
    assert_eq!((also(g), also(h), told(h)), (vec!["overlay.py"], vec!["Syncthing"], vec!["Harbor"]));
}

#[test]
fn steam_cannot_be_closed_whatever_starts_it_in_a_gamescope_desktop() {
    let t = Tree::load("gamescope-starters");
    let s = t.snap();
    let all = crate::procs::top(&s, &s, crate::procs::By::Cpu, 1000, 100);
    let steam = all.iter().find(|r| r.pids.contains(&5010)).unwrap();
    assert!(steam.critical);
    assert_eq!(asked(&t, steam), (EndResult::NotAllowed, vec![]));
    assert_eq!(asked(&t, row(&all, "Farm")), (EndResult::Ended, vec![5021, 5030]));
}

#[test]
fn a_game_names_the_programs_that_were_started_with_it() {
    let (t, v) = by_desk("game-with-programs");
    assert_eq!(names(&v), ["Racer", "Steam"]);
    let g = row(&v, "Racer");
    assert_eq!(asked(&t, g).1.len(), 13);
    // The biggest first; its own machinery, its anti-cheat and the script it was started with are not told, and a name
    // that holds somebody's words is not shown.
    assert_eq!(also(g), ["Syncthing", "Notes", "overlay.py", "Unpacker", "Python script", "backup.sh"]);
    assert!(also(row(&v, "Steam")).is_empty());
    // Once the game itself is over, the same is said.
    std::fs::remove_dir_all(t.path().join("5034")).unwrap();
    assert_eq!(also(&t.rows().into_iter().find(|r| r.pids.contains(&5021)).unwrap()), ["Syncthing", "Notes", "overlay.py", "Unpacker", "Python script", "backup.sh"]);
}

#[test]
fn a_terminal_names_what_was_started_in_it_and_not_what_that_started() {
    let t = Tree::load("terminal-jobs");
    let v = t.rows();
    let k = row(&v, "Kitty");
    assert!(k.terminal);
    let mut c = told(k);
    c.sort_unstable();
    assert_eq!(c, ["Python script", "build.sh", "cargo", "htop", "render.py", "rsync", "ssh", "sudo"]);
    assert_eq!(told(k)[0], "cargo", "the biggest first, with all its parts");
    assert_eq!(told(v.iter().find(|r| r.pids == [40]).unwrap()), ["btop"], "ending tmux itself ends what runs in it");
    // A build that goes on, and what is only shown by tmux, are no reason to ask again.
    let before = k.fingerprint.clone();
    std::fs::remove_dir_all(t.path().join("14")).unwrap();
    t.add("[60] parent=13\ncomm=rustc\nexe=/usr/bin/rustc\n[61] parent=25\ncomm=gcc\nexe=/usr/bin/gcc\n[62] parent=41\ncomm=ncdu\nexe=/usr/bin/ncdu\n[63] parent=12 mem=900\ncomm=ssh\nexe=/usr/bin/ssh\n");
    assert_eq!(row(&t.rows(), "Kitty").fingerprint, before);
    t.add("[64] parent=12\ncomm=ncdu\nexe=/usr/bin/ncdu\n");
    assert_ne!(row(&t.rows(), "Kitty").fingerprint, before);
}

#[test]
fn a_tool_left_under_a_games_title_is_named() {
    let t = Tree::load("trainer-after-game");
    let v = t.rows();
    let g = row(&v, "Example Tactics");
    assert_eq!((g.parts, g.inside.as_deref()), (3, Some("Trainer")));
    // While the game runs, its own program fits the title and the tool has a row of its own.
    t.add("[6102] parent=6101 mem=800\nis=Example Tactics\ncomm=tactics.exe\nexe=/x/bin/wine64-preloader\nargs=C:\\Tactics\\tactics.exe\nenv=WINEPREFIX=/home/maren/Games/tactics\n");
    let v = t.rows();
    let g = row(&v, "Example Tactics");
    assert_eq!((g.inside.as_deref(), told(g)), (None, vec!["Trainer"]));
    // The same without Wine.
    let t = Tree::load("native-games");
    assert_eq!(row(&t.rows(), "Example Farm").inside, None);
    std::fs::remove_dir_all(t.path().join("6103")).unwrap();
    t.add("[6110] parent=6101\nis=overlay.py\ncomm=python3\nexe=/usr/bin/python3.14\nargs=python3 | /home/maren/tools/overlay.py\n");
    assert_eq!(row(&t.rows(), "Example Farm").inside.as_deref(), Some("overlay.py"));
}

#[test]
fn a_browser_that_outlives_the_game_is_not_the_game() {
    let t = Tree::load("browser-after-game");
    let v = t.rows();
    assert_eq!(names(&v), ["Firefox", "Steam"]);
    let f = row(&v, "Firefox");
    assert_eq!((f.pids.as_slice(), f.game), (&[5021, 5040, 5041][..], false));
}

#[test]
fn a_terminal_started_from_steam_does_not_take_its_shells_and_programs_with_it() {
    let t = Tree::load("terminal-shortcut");
    let v = t.rows();
    assert_eq!(names(&v), ["Btop", "Cargo", "Example-render", "Fish", "Kitty", "Nvim", "Steam", "Tmux", "Zsh"]);
    let k = row(&v, "Kitty");
    assert_eq!((k.pids.as_slice(), k.game), (&[5021, 5022][..], false));
    assert_eq!(asked(&t, k), (EndResult::Ended, vec![5021, 5022]));
    // What runs in its window, and what else was started there, is named; its bare shells and tmux, which goes on, are not.
    assert_eq!(told(k), ["example-render", "cargo", "nvim"]);
    assert_eq!(row(&v, "Tmux").pids, [5030]);
    // The window closed, the job and tmux did not: still nobody's part, and not called after the terminal.
    for p in 5022..=5026 {
        std::fs::remove_dir_all(t.path().join(p.to_string())).unwrap();
    }
    let v = t.rows();
    assert_eq!(names(&v), ["Btop", "Example-render", "Fish", "Steam", "Tmux"]);
    assert_eq!(row(&v, "Example-render").pids, [5040]);
}

#[test]
fn a_browser_opened_by_a_game_without_wine_is_a_row_of_its_own() {
    let t = Tree::load("native-games");
    let v = t.rows();
    assert_eq!(names(&v), ["Chess", "Chromium", "Example Farm", "Firefox", "Lutris", "Steam"]);
    let farm = row(&v, "Example Farm");
    assert_eq!((farm.pids.as_slice(), farm.game), (&[6101, 6102, 6103][..], true));
    assert_eq!(carried(&farm.carries), [("Firefox", false, true)], "Lutris ends everything below its wrapper");
    let chess = row(&v, "Chess");
    assert_eq!((chess.pids.as_slice(), chess.game), (&[5021, 5022][..], true));
    assert_eq!(carried(&chess.carries), [("Chromium", false, false)]);
}

#[test]
fn a_wine_folder_that_two_games_share_belongs_to_neither() {
    for _ in 0..8 {
        let t = Tree::load("shared-wine-folder");
        let v = t.rows();
        assert_eq!(names(&v), ["Example Sailing", "Example Tactics", "Lutris", "Wine"]);
        let (a, b, w) = (row(&v, "Example Tactics"), row(&v, "Example Sailing"), row(&v, "Wine"));
        assert_eq!((a.pids.as_slice(), b.pids.as_slice(), w.pids.as_slice()), (&[6101, 6102][..], &[6201, 6202][..], &[6103, 6104][..]));
        assert_eq!(carried(&w.carries), [("Example Sailing", true, true), ("Example Tactics", true, true)], "the biggest first");
        // The first game's wrapper holds the server and ends it: the other game goes with it.
        assert_eq!(carried(&a.carries), [("Example Sailing", true, true)]);
        assert!(b.carries.is_empty());
        // The first wrapper is gone: the server hangs below the service manager, and is still nobody's.
        t.add("[6103] parent=1200\nis=-\ncomm=wineserver\nexe=/x/bin/wineserver\nenv=WINEPREFIX=/home/maren/Games/shared\n");
        t.add("[6104] parent=1200\nis=-\ncomm=services.exe\nexe=/x/bin/wine64-preloader\nargs=C:\\windows\\system32\\services.exe\nenv=WINEPREFIX=/home/maren/Games/shared\n");
        let v = t.rows();
        assert_eq!(row(&v, "Wine").pids, [6103, 6104]);
        assert!(row(&v, "Example Tactics").carries.is_empty());
        // With one game left the server is that game's.
        for p in [6101, 6102] {
            std::fs::remove_dir_all(t.path().join(p.to_string())).unwrap();
        }
        assert_eq!(row(&t.rows(), "Example Sailing").pids, [6103, 6104, 6201, 6202]);
    }
}

#[test]
fn two_games_on_one_drive_are_two_rows() {
    let t = Tree::load("games-on-a-drive");
    assert_eq!(names(&t.rows()), ["Heroic", "Overlay", "Seas", "Skies", "Voice", "Wine"]);
}

#[test]
fn steam_cannot_be_closed_when_the_whole_desktop_is_gamescope() {
    let t = Tree::load("gamescope-session");
    let s = t.snap();
    let all = crate::procs::top(&s, &s, crate::procs::By::Cpu, 1000, 100);
    let steam = all.iter().find(|r| r.pids.contains(&5010)).unwrap();
    assert!(steam.critical);
    assert_eq!(asked(&t, steam), (EndResult::NotAllowed, vec![]));
    // The game can: gamescope and Steam stay.
    assert_eq!(asked(&t, row(&all, "Farm")), (EndResult::Ended, vec![5021, 5030]));
}

#[test]
fn tools_in_a_games_wine_folder_are_named_before_the_game_closes() {
    let t = Tree::load("game-with-tools");
    let v = t.rows();
    assert_eq!(names(&v), ["Modkit", "Racer", "Steam", "Trainer", "Ubisoft Connect", "Wine"]);
    let g = row(&v, "Racer");
    assert_eq!(g.pids, [5021, 5023, 5034]);
    let mut c: Vec<_> = carried(&g.carries).iter().map(|c| c.0).collect();
    c.sort_unstable();
    assert_eq!(c, ["Modkit", "Trainer", "Ubisoft Connect"]);
    assert!(!row(&v, "Trainer").game, "it only says so");
    assert_eq!(asked(&t, row(&v, "Trainer")).1, [6300]);
}

#[test]
fn a_terminals_question_changes_with_what_is_named_only() {
    let t = Tree::of("[10] parent=1300\ncomm=kitty\nexe=/usr/bin/kitty\n[11] parent=10\ncomm=zsh\nexe=/usr/bin/zsh\nargs=zsh\n[12] parent=11\ncomm=nvim\nexe=/usr/bin/nvim\n[13] parent=11\ncomm=make\nexe=/usr/bin/make\n");
    let v = t.rows();
    assert_eq!(names(&v), ["Kitty", "Make", "Nvim", "Zsh"]);
    assert_eq!(carried(&row(&v, "Kitty").carries), [("make", false, false), ("nvim", false, false)]);
    let before = row(&v, "Kitty").fingerprint.clone();
    t.add("[14] parent=13\ncomm=gcc\nexe=/usr/bin/gcc\n[15] parent=11\ncomm=nvim\nexe=/usr/bin/nvim\n");
    assert_eq!(row(&t.rows(), "Kitty").fingerprint, before, "what a command starts, and one more of what is named already");
    t.add("[16] parent=11\ncomm=firefox\nexe=/usr/lib/firefox/firefox\n");
    assert_ne!(row(&t.rows(), "Kitty").fingerprint, before);
}

#[test]
fn a_browser_is_no_part_of_the_program_that_opened_it() {
    let t = Tree::of("[10] parent=1300\ncomm=chat\nexe=/opt/chat/chat\n[11] parent=10\ncomm=chat\nexe=/opt/chat/chat\n[12] parent=10\ncomm=chrome\nexe=/opt/google/chrome/chrome\n[13] parent=12\ncomm=chrome\nexe=/opt/google/chrome/chrome\n[14] parent=13\ncomm=nacl_helper\nexe=/opt/google/chrome/nacl_helper\n");
    let v = t.rows();
    assert_eq!(names(&v), ["Chat", "Chrome"]);
    assert_eq!((row(&v, "Chat").pids.as_slice(), row(&v, "Chrome").pids.as_slice()), (&[10, 11][..], &[12, 13, 14][..]));
    assert_eq!(carried(&row(&v, "Chat").carries), [("Chrome", false, false)]);
    // One that is just ending has no program file any more, and is no second browser.
    t.add("[15] parent=12\ncomm=chrome\n");
    assert_eq!(row(&t.rows(), "Chrome").pids, [12, 13, 14, 15]);
}

#[test]
fn a_crash_watcher_two_apps_could_have_started_is_neithers() {
    let t = Tree::of("[10] parent=1300\ncomm=one\nexe=/opt/both/one\n[11] parent=1300\ncomm=two\nexe=/opt/both/two\n[12] parent=1200\ncomm=chrome_crashpad\nexe=/opt/both/chrome_crashpad_handler\n");
    assert_eq!(names(&t.rows()), ["Chrome_crashpad_handler", "One", "Two"]);
}

#[test]
fn an_app_with_a_group_of_its_own_and_a_packed_app_are_no_part_of_the_game() {
    let s = "/home/maren/.local/share/Steam/ubuntu12_32";
    let apps = "/user.slice/user-1000.slice/user@1000.service/app.slice";
    let t = Tree::of(&format!("[5010] parent=1300\ncomm=steam\nexe={s}/steam\n[5021] parent=5010\ncomm=reaper\nexe={s}/reaper\nargs=reaper | SteamLaunch | AppId=3000000005 | -- | /home/maren/Apps/Farm-1.2.AppImage\n\
        [5022] parent=5021 mem=90\ncomm=farm\nexe=/tmp/.mount_FarmAb12Cd/farm\nenv=APPIMAGE=/home/maren/Apps/Farm-1.2.AppImage\n\
        [5030] parent=5022\ncomm=player\nexe=/usr/bin/player\ngroup={apps}/app-org.example.Player-5030.scope\n[5031] parent=5030\ncomm=player-helper\nexe=/usr/lib/player/player-helper\ngroup={apps}/app-org.example.Player-5030.scope\n\
        [5040] parent=5022\ncomm=bwrap\nexe=/usr/bin/bwrap\ngroup={apps}/app-flatpak-org.example.Chat-5040.scope\n[5041] parent=5040\ncomm=chat\nexe=/app/bin/chat\ngroup={apps}/app-flatpak-org.example.Chat-5040.scope\n\
        [5050] parent=5022\ncomm=notes\nexe=/tmp/.mount_NotesAb12Cd/notes\nenv=APPIMAGE=/home/maren/Apps/Example_Notes-2.1.AppImage\n"));
    let v = t.rows();
    assert_eq!(names(&v), ["Chat", "Example Notes", "Farm", "Player", "Steam"]);
    let farm = row(&v, "Farm");
    assert_eq!((farm.pids.as_slice(), farm.game), (&[5021, 5022][..], true), "what Steam was asked to start is the game");
    assert_eq!(carried(&farm.carries), [("Chat", false, false), ("Player", false, false), ("Example Notes", false, false)]);
    assert_eq!((row(&v, "Player").pids.as_slice(), row(&v, "Chat").pids.as_slice()), (&[5030, 5031][..], &[5040, 5041][..]));
}

#[test]
fn two_launchers_in_one_wine_folder_are_two_rows() {
    let w = "exe=/usr/bin/wine64-preloader";
    let t = Tree::of(&format!("[10] parent=1300\ncomm=a\n{w}\nargs=C:\\Program Files (x86)\\Battle.net\\Battle.net.exe\n[11] parent=1300\ncomm=b\n{w}\nargs=C:\\Program Files\\Riot Games\\Riot Client\\RiotClientServices.exe\n[12] parent=1200\ncomm=wineserver\nexe=/usr/bin/wineserver\n"));
    let v = t.rows();
    assert_eq!(names(&v), ["Battle.net", "Riot Client"]);
    assert_eq!(carried(&row(&v, "Battle.net").carries), [("Riot Client", false, true)]);
}

#[test]
fn a_gamescope_that_somebody_started_for_a_program_ends_with_it() {
    let t = Tree::of("[10] parent=1300\ncomm=gamescope-wl\nexe=/usr/bin/gamescope\n[11] parent=10\ncomm=sh\nexe=/usr/bin/dash\nargs=sh | /home/maren/x.sh\n[12] parent=11\ncomm=firefox\nexe=/usr/lib/firefox/firefox\n");
    let s = t.snap();
    let all = crate::procs::top(&s, &s, crate::procs::By::Cpu, 1000, 100);
    assert!(all.iter().find(|r| r.pids.contains(&12)).unwrap().critical, "as it was: all of it is one desktop");
}

#[test]
fn a_browser_that_a_game_brings_in_its_own_folder_is_the_games() {
    let t = Tree::load("gamescope-game");
    t.add("[5050] parent=5030\nis=Farm\ncomm=chrome\nexe=/games/steamapps/common/Example Farm/cef/chrome\n");
    assert!(row(&t.rows(), "Farm").pids.contains(&5050));
}

/// Odd shapes: parents that point at each other, a parent that is gone, everything at once. Every process has a row.
#[test]
fn every_process_has_exactly_one_row_whatever_the_tree_looks_like() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/proc-trees");
    let all: String = std::fs::read_dir(dir).unwrap().map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap() + "\n").collect();
    let t = Tree::of(&all);
    t.add("[9001] parent=9002\ncomm=a\nexe=/usr/bin/a\n[9002] parent=9001\ncomm=kitty\nexe=/usr/bin/kitty\n[9003] parent=9003\ncomm=b\nexe=/usr/bin/b\n[9004] parent=9999\ncomm=firefox\nexe=/usr/lib/firefox/firefox\n");
    let s = t.snap();
    let rows = crate::procs::top(&s, &s, crate::procs::By::Cpu, 1000, 10_000);
    let mut seen: Vec<u32> = rows.iter().flat_map(|r| r.pids.clone()).collect();
    seen.sort_unstable();
    let mut want: Vec<u32> = std::fs::read_dir(t.path()).unwrap().filter_map(|e| e.unwrap().file_name().to_str()?.parse().ok()).collect();
    want.sort_unstable();
    assert_eq!(seen, want);
}

#[test]
fn a_tool_that_outlives_the_game_keeps_its_own_name() {
    let t = Tree::load("game-with-tools");
    for p in [5033, 5034, 6300] {
        std::fs::remove_dir_all(t.path().join(p.to_string())).unwrap();
    }
    let v = t.rows();
    assert_eq!(names(&v), ["Game", "Modkit", "Steam"], "what is left of the game itself has no program");
    assert_eq!(asked(&t, row(&v, "Modkit")).1, [5032]);
    assert_eq!(carried(&row(&v, "Game").carries), [("Modkit", true, true)]);
}

#[test]
fn a_game_whose_starter_is_gone_is_still_the_game_of_its_shortcut() {
    // The shortcut starts launcher.exe, which starts the game from the same folder and ends.
    let (s, w) = ("/home/maren/.local/share/Steam", "exe=/home/maren/.local/share/Steam/steamapps/common/Proton/files/bin/wine64-preloader");
    let line = |exe: &str| format!("[5010] parent=1300\ncomm=steam\nexe={s}/ubuntu12_32/steam\n[5021] parent=5010\ncomm=reaper\nexe={s}/ubuntu12_32/reaper\nargs=reaper | SteamLaunch | AppId=3000000006 | -- | {s}/steamapps/common/Proton/proton | waitforexitandrun | {exe}\n");
    let game = |path: &str| format!("[5030] parent=5021\ncomm=x\n{w}\nargs={path}\n[5031] parent=5021\ncomm=y\n{w}\nargs=C:\\Program Files\\Modkit\\Modkit.exe\n");
    for (exe, path) in [("/mnt/games/Example Quest/launcher.exe", "Z:\\mnt\\games\\Example Quest\\bin\\Quest.exe"), ("/home/maren/pfx/drive_c/Program Files/Example Quest/launcher.exe", "C:\\Program Files\\Example Quest\\Quest.exe")] {
        let t = Tree::of(&(line(exe) + &game(path)));
        let v = t.rows();
        assert_eq!(names(&v), ["Modkit", "Quest", "Steam"], "{exe}");
        assert_eq!(row(&v, "Quest").pids, [5021, 5030]);
    }
}

#[test]
fn a_terminal_keeper_is_known_by_its_short_name_too() {
    let t = Tree::load("terminal-shortcut");
    t.add("[5050] parent=5021\nis=Screen-5.0.1\ncomm=screen\nexe=/usr/bin/screen-5.0.1\n[5051] parent=5050\nis=Zsh\ncomm=zsh\nexe=/usr/bin/zsh\n");
    assert!(names(&t.rows()).contains(&"Screen-5.0.1"));
    assert_eq!(row(&t.rows(), "Kitty").pids, [5021, 5022]);
}

#[test]
fn a_game_that_lost_steams_wrapper_is_no_part_of_steam() {
    let s = "/home/maren/.local/share/Steam";
    let t = Tree::of(&format!("[5010] parent=1300\ncomm=steam\nexe={s}/ubuntu12_32/steam\n[5030] parent=5010\ncomm=farm\nexe={s}/steamapps/common/Example Farm/farm\n[5031] parent=5030\ncomm=farm-sound\nexe={s}/steamapps/common/Example Farm/farm-sound\n[5040] parent=5010\ncomm=zenity\nexe=/usr/bin/zenity\n"));
    let v = t.rows();
    assert_eq!(names(&v), ["Farm", "Steam"]);
    assert_eq!((row(&v, "Farm").pids.as_slice(), row(&v, "Steam").pids.as_slice()), (&[5030, 5031][..], &[5010, 5040][..]));
    assert_eq!(carried(&row(&v, "Steam").carries), [("Farm", true, false)]);
}

/// Name, processes and what the question names, of every row, one line each.
fn whole(t: &Tree) -> Vec<String> {
    let mut v: Vec<String> = t.rows().iter().map(|r| format!("{} {:?} {:?}", r.name, r.pids, carried(&r.carries))).collect();
    v.sort();
    v
}

/// The processes come in another order at every look; the rows may not depend on it.
#[test]
fn every_look_at_the_same_processes_gives_the_same_rows() {
    for f in recorded() {
        let t = Tree::load(&f);
        let first = whole(&t);
        for _ in 0..12 {
            assert_eq!(whole(&t), first, "{f}");
        }
    }
}

#[test]
fn the_wrapper_on_top_keeps_what_its_own_line_says() {
    // The game is in no library, and only the first wrapper's line names it. The processes come in another order each time.
    let t = Tree::load("steam-game");
    for _ in 0..24 {
        t.add("[5032] parent=5023 mem=4000\nis=Racer\ncomm=GameThread\nexe=/x/proton/files/bin/wine64-preloader\nargs=Z:\\g\\Example Racer\\Racer.exe\nenv=WINEPREFIX=/home/maren/.local/share/Steam/steamapps/compatdata/1000001/pfx\n");
        assert_eq!(names(&t.rows()), ["Racer", "Steam"]);
    }
}

#[test]
fn helpers_that_left_an_app_and_say_nothing_do_not_take_its_name() {
    let g = |app: &str| format!("group=/user.slice/user-1000.slice/user@1000.service/app.slice/app-{app}");
    let (kate, chat) = (g("org.kde.kate@1.service"), g("gnome-example\\x2dchat-20.scope"));
    let t = Tree::of(&format!("[10] parent=1200\ncomm=kate\nexe=/usr/bin/kate\n{kate}\n[11] parent=1200\ncomm=clangd\nexe=/usr/bin/clangd\n{kate}\n[12] parent=1200\ncomm=ruff\nexe=/usr/bin/ruff\n{kate}\n\
        [20] parent=1300\ncomm=sh\nexe=/usr/bin/dash\nargs=/bin/sh | /usr/bin/example-chat\n{chat}\n[21] parent=20\ncomm=example-chat\nexe=/opt/chat/example-chat\n{chat}\n[22] parent=20\ncomm=syncthing\nexe=/usr/bin/syncthing\n{chat}\n"));
    let d = tempfile::tempdir().unwrap();
    let v = t.rows_with(&mut desk(d.path()));
    assert_eq!(names(&v), ["Clangd", "Example Chat", "Kate", "Ruff", "Syncthing"]);
    assert_eq!((row(&v, "Kate").pids.as_slice(), row(&v, "Example Chat").pids.as_slice()), (&[10][..], &[20, 21][..]));
}

#[test]
fn a_command_a_terminal_was_opened_for_is_named_too() {
    let t = Tree::of("[10] parent=1300\ncomm=ghostty\nexe=/usr/bin/ghostty\n[11] parent=10\ncomm=htop\nexe=/usr/bin/htop\n[12] parent=10\ncomm=nu\nexe=/usr/bin/nu\nargs=nu | -l\n[13] parent=12\ncomm=cargo\nexe=/usr/bin/cargo\n\
        [14] parent=12\ncomm=screen\nexe=/usr/bin/screen\n[15] parent=14\ncomm=screen\nexe=/usr/bin/screen\n[16] parent=15\ncomm=bash\nexe=/usr/bin/bash\nargs=/bin/bash\n[17] parent=16\ncomm=rsync\nexe=/usr/bin/rsync\n");
    let v = t.rows();
    assert_eq!(names(&v), ["Cargo", "Ghostty", "Htop", "Rsync", "Screen"]);
    assert_eq!(told(row(&v, "Ghostty")), ["cargo", "htop"], "what runs in screen goes on without the window");
    assert_eq!(asked(&t, row(&v, "Ghostty")).1, [10, 12]);
    assert_eq!(told(row(&v, "Screen")), ["rsync"]);
}

#[test]
fn a_game_heroic_from_flatpak_started_without_wine_is_a_row_of_its_own() {
    let g = "group=/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-com.heroicgameslauncher.hgl-10.scope";
    let t = Tree::of(&format!("[10] parent=1300\ncomm=bwrap\nexe=/usr/bin/bwrap\n{g}\n[11] parent=10\ncomm=heroic\nexe=/app/bin/heroic/heroic\n{g}\n[12] parent=11\ncomm=heroic\nexe=/app/bin/heroic/heroic\n{g}\n[13] parent=11\ncomm=legendary\nexe=/app/bin/heroic/resources/legendary\n{g}\n\
        [14] parent=13 mem=900\ncomm=harbor\nexe=/home/maren/Games/Heroic/Example Harbor/harbor\n{g}\n[15] parent=13 mem=800\ncomm=farm\nexe=/home/maren/Games/Heroic/Example Farm/farm\n{g}\n[16] parent=14\ncomm=curl\nexe=/usr/bin/curl\n{g}\n"));
    let v = t.rows();
    assert_eq!(names(&v), ["Farm", "Harbor", "Hgl"]);
    assert_eq!((row(&v, "Hgl").pids.as_slice(), row(&v, "Farm").pids.as_slice(), row(&v, "Harbor").pids.as_slice()), (&[10, 11, 12, 13][..], &[15][..], &[14, 16][..]));
    assert_eq!((told(row(&v, "Hgl")), also(row(&v, "Harbor")), also(row(&v, "Hgl"))), (vec!["Harbor", "Farm"], vec!["Curl"], vec![]));
}

#[test]
fn an_overlay_that_was_there_first_is_not_taken_for_the_game() {
    let t = Tree::load("trainer-after-game");
    t.add("[6106] parent=6101 mem=800\nis=Example Tactics\ncomm=tactics.exe\nexe=/x/bin/wine64-preloader\nargs=C:\\Tactics\\tactics.exe\nenv=WINEPREFIX=/home/maren/Games/tactics\n");
    let v = t.rows();
    let g = row(&v, "Example Tactics");
    assert_eq!((g.inside.as_deref(), told(g), row(&v, "Trainer").pids.as_slice()), (None, vec!["Trainer"], &[6105][..]));
    let t = Tree::load("native-games");
    t.add("[6101] parent=6100 start=6101\nis=-\ncomm=lutris-wrapper:\nexe=/usr/bin/python3.14\nargs=lutris-wrapper: Example Farm\n[6110] parent=6101 start=6101\nis=overlay.py\ncomm=python3\nexe=/usr/bin/python3.14\nargs=python3 | /home/maren/tools/overlay.py\n");
    let v = t.rows();
    let g = row(&v, "Example Farm");
    assert_eq!((g.inside.as_deref(), also(g)), (None, vec!["overlay.py"]));
}
