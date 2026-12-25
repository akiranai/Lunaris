use super::*;
use std::sync::atomic::Ordering;
use crate::runner::FakeRunner;

fn recheck(app_id: &str, env: &Env, runner: &dyn Runner, running: &[PathBuf], now_s: i64) -> Result<App, String> {
    fresh(app_id, env, runner, running, now_s).map(|(a, _)| a)
}

const NOW: i64 = 1_791_000_000;

fn fx() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/apps")
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let t = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &t);
        } else {
            std::fs::write(&t, std::fs::read(e.path()).unwrap()).unwrap();
        }
    }
}

fn env() -> Env {
    Env {
        system_apps: fx().join("system-applications"),
        system_apps_listed: "/usr/share/applications".into(),
        user_apps: fx().join("user-applications"),
        pacman_db: fx().join("pacman"),
        pacman_lock: fx().join("no-such-lock"),
        steam_roots: vec![],
        flatpak_dirs: vec!["/var/lib/flatpak".into()],
        selene_file: fx().join("selene.json"),
        path_dirs: vec![],
        seen: BTreeMap::new(),
        installed_at: 1_700_000_000,
        desktop_programs: vec![],
        self_exe: Some("/opt/lunaris-test/lunaris".into()),
        running_flatpaks: vec![],
    }
}

fn no_flatpak() -> FakeRunner {
    FakeRunner::new()
}

fn app<'a>(inv: &'a Inventory, id: &str) -> &'a App {
    inv.apps.iter().find(|a| a.id == id).unwrap_or_else(|| panic!("no row {id}; have {:?}", inv.apps.iter().map(|a| &a.id).collect::<Vec<_>>()))
}

#[test]
fn several_launchers_of_one_package_are_one_row() {
    let inv = inventory(&env(), &no_flatpak(), &[], NOW);
    let ed = app(&inv, "pkg:example-editor");
    assert_eq!(ed.origin, Origin::System);
    assert_eq!(ed.name, "Example Editor");
    assert_eq!(ed.entries, vec!["Example Editor", "Example Editor (Safe Mode)", "Shared Helper"]);
    assert_eq!(ed.package.as_deref(), Some("example-editor"));
    assert_eq!(ed.size, Some(52_428_800));
    assert_eq!(ed.programs, vec![PathBuf::from("/usr/bin/example-editor")], "wrappers are dropped and duplicates folded");
    assert_eq!(inv.apps.iter().filter(|a| a.id == "pkg:example-editor").count(), 1);
    assert!(!inv.apps.iter().any(|a| a.name == "Hidden One"));
}

#[test]
fn the_shared_launcher_goes_to_one_package_only() {
    let inv = inventory(&env(), &no_flatpak(), &[], NOW);
    let n = inv.apps.iter().filter(|a| a.entries.contains(&"Shared Helper".to_string())).count();
    assert_eq!(n, 1);
    assert!(app(&inv, "pkg:example-editor").entries.contains(&"Shared Helper".to_string()), "smaller package name wins");
}

#[test]
fn a_launcher_nobody_owns_is_shown_as_unknown_and_locked() {
    let inv = inventory(&env(), &no_flatpak(), &[], NOW);
    let o = app(&inv, "unowned:orphan.desktop");
    assert_eq!((o.package.clone(), o.origin), (None, Origin::System));
    assert!(o.locked.as_deref().unwrap().contains("could not tell"));
}

#[test]
fn protection_reasons_come_out_per_row() {
    let inv = inventory(&env(), &no_flatpak(), &[], NOW);
    assert_eq!(app(&inv, "pkg:example-core").locked.as_deref(), Some(protect::NEEDED_BY_OTHERS), "base needs it");
    assert_eq!(app(&inv, "pkg:example-editor").locked, None);
    assert_eq!(app(&inv, "pkg:example-viewer").locked, None, "only suggested by the editor: not protected");
    // the desktop is using the viewer's program right now
    let mut e = env();
    e.desktop_programs = vec!["/usr/bin/example-viewer".into()];
    let inv = inventory(&e, &no_flatpak(), &["/usr/bin/example-viewer".into()], NOW);
    assert_eq!(app(&inv, "pkg:example-viewer").locked.as_deref(), Some(protect::CLOSE_FIRST), "running comes before the desktop rule");
    let inv = inventory(&e, &no_flatpak(), &[], NOW);
    assert_eq!(app(&inv, "pkg:example-viewer").locked.as_deref(), Some(protect::DESKTOP_IN_USE));
}

#[test]
fn running_now_wins_and_closes_the_remove_button() {
    let inv = inventory(&env(), &no_flatpak(), &["/usr/bin/example-editor".into()], NOW);
    let ed = app(&inv, "pkg:example-editor");
    assert_eq!(ed.last_used, LastUsed::RunningNow);
    assert_eq!(ed.basis, "running");
    assert_eq!(ed.locked.as_deref(), Some(protect::CLOSE_FIRST));
}

#[test]
fn a_package_called_lunaris_is_protected_first() {
    let d = tempfile::tempdir().unwrap();
    let pk = d.path().join("db/lunaris-1-1");
    std::fs::create_dir_all(&pk).unwrap();
    std::fs::write(pk.join("desc"), "%NAME%\nlunaris\n\n%VERSION%\n1-1\n\n%VALIDATION%\npgp\n\n%SIZE%\n5\n\n").unwrap();
    std::fs::write(pk.join("files"), "%FILES%\nusr/share/applications/lunaris.desktop\n").unwrap();
    let apps = d.path().join("apps");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(apps.join("lunaris.desktop"), "[Desktop Entry]\nName=Lunaris\nExec=/usr/bin/lunaris\n").unwrap();
    let mut e = env();
    e.pacman_db = d.path().join("db");
    e.system_apps = apps;
    e.user_apps = d.path().join("none");
    // running as well: the Lunaris reason still comes first
    let inv = inventory(&e, &no_flatpak(), &["/usr/bin/lunaris".into()], NOW);
    assert_eq!(app(&inv, "pkg:lunaris").locked.as_deref(), Some(protect::LUNARIS_ITSELF));
}

#[test]
fn personal_entries_and_games_are_never_protected_by_package_rules() {
    let mut e = env();
    let d = tempfile::tempdir().unwrap();
    copy_tree(&fx().join("steam"), &d.path().join("steam"));
    copy_tree(&fx().join("steam-second"), &d.path().join("steam-second"));
    let vdf = d.path().join("steam/steamapps/libraryfolders.vdf");
    std::fs::write(&vdf, std::fs::read_to_string(&vdf).unwrap().replace("@ROOT@", &d.path().to_string_lossy())).unwrap();
    e.steam_roots = vec![d.path().join("steam")];
    let inv = inventory(&e, &no_flatpak(), &[], NOW);
    // "systemd-helper" matches the system list by name, but it is a personal launcher
    let p = app(&inv, "personal:systemd-helper.desktop");
    assert_eq!((p.origin, p.locked.clone()), (Origin::Personal, None));
    assert!(protect::system_needs("systemd-helper"));
    assert!(p.size.is_some(), "the size of the launcher file");
    // games: only Steam's reason, never a package reason
    let g = app(&inv, "game:1000001");
    assert_eq!((g.origin, g.locked.as_deref()), (Origin::Game, Some(protect::MANAGED_BY_STEAM)));
    assert_eq!(g.size, Some(4_294_967_296));
    assert_eq!(g.last_used, LastUsed::At(1_780_000_000));
    assert_eq!(g.basis, "steam");
    assert_eq!(g.package, None);
    // the launcher that starts the game is listed inside it, not as a second row
    assert_eq!(g.entries, vec!["Example Game"]);
    assert!(!inv.apps.iter().any(|a| a.id == "personal:example-game.desktop"));
    assert_eq!(app(&inv, "game:1000002").last_used, LastUsed::NotSeenSince(1_700_000_000));
    assert!(inv.apps.iter().any(|a| a.id == "game:1000004"), "a second library folder counts");
    assert!(!inv.apps.iter().any(|a| a.id == "game:1070560"), "Steam's own runtimes are not games");
}

#[test]
fn a_personal_entry_that_is_running_is_closed_first() {
    let inv = inventory(&env(), &no_flatpak(), &["/opt/example/tool".into()], NOW);
    let t = app(&inv, "personal:example-tool.desktop");
    assert_eq!(t.last_used, LastUsed::RunningNow);
    assert_eq!(t.locked.as_deref(), Some(protect::CLOSE_FIRST));
}

#[test]
fn big_packages_without_a_launcher() {
    let inv = inventory(&env(), &no_flatpak(), &[], NOW);
    let plugin = app(&inv, "pkg:example-plugin");
    assert_eq!(plugin.origin, Origin::BigPackage);
    assert!(plugin.entries.is_empty());
    assert_eq!(plugin.locked, None, "nothing needs the plugin");
    // helpers pulled in by other packages are not listed, nor are packages that already have a row
    assert!(!inv.apps.iter().any(|a| a.id == "pkg:example-lib"));
    assert!(!inv.apps.iter().any(|a| a.id == "pkg:example-editor" && a.origin == Origin::BigPackage));
    assert!(inv.apps.iter().filter(|a| a.origin == Origin::BigPackage).count() <= BIG_PACKAGES);
    // a locked package (the base set needs example-core... here: the shell is needed by others) is not listed
    assert!(!inv.apps.iter().any(|a| a.origin == Origin::BigPackage && a.locked.is_some()), "only unlocked packages are listed");
    assert!(!inv.apps.iter().any(|a| a.id == "pkg:example-shell"));
}

#[test]
fn only_the_twenty_biggest_are_listed() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..30 {
        let pk = d.path().join(format!("db/big{i}-1-1"));
        std::fs::create_dir_all(&pk).unwrap();
        std::fs::write(pk.join("desc"), format!("%NAME%\nbig{i}\n\n%VERSION%\n1-1\n\n%VALIDATION%\npgp\n\n%SIZE%\n{}\n\n", (i + 1) * 1000)).unwrap();
        std::fs::write(pk.join("files"), "%FILES%\n").unwrap();
    }
    let mut e = env();
    e.pacman_db = d.path().join("db");
    e.system_apps = d.path().join("none");
    e.user_apps = d.path().join("none");
    let inv = inventory(&e, &no_flatpak(), &[], NOW);
    assert_eq!(inv.apps.len(), BIG_PACKAGES);
    assert!(inv.apps.iter().any(|a| a.id == "pkg:big29"));
    assert!(!inv.apps.iter().any(|a| a.id == "pkg:big9"));
}

#[test]
fn last_used_from_the_launcher_and_from_lunaris() {
    let mut e = env();
    // the launcher says 1_790_000_000 for example-editor (milliseconds in the file)
    let inv = inventory(&e, &no_flatpak(), &[], NOW);
    let ed = app(&inv, "pkg:example-editor");
    assert_eq!((ed.last_used, ed.basis.as_str()), (LastUsed::At(1_790_000_000), "launcher"));
    assert_eq!(app(&inv, "pkg:example-viewer").last_used, LastUsed::NotSeenSince(1_700_000_000));
    assert_eq!(app(&inv, "pkg:example-viewer").basis, "none");
    assert_eq!(app(&inv, "pkg:example-viewer").known_since, 1_700_000_000);
    // Lunaris saw it more recently
    e.seen.insert("pkg:example-editor".into(), 1_790_500_000);
    e.seen.insert("pkg:example-viewer".into(), 1_790_400_000);
    let inv = inventory(&e, &no_flatpak(), &[], NOW);
    assert_eq!((app(&inv, "pkg:example-editor").last_used, app(&inv, "pkg:example-editor").basis.as_str()), (LastUsed::At(1_790_500_000), "seen"));
    assert_eq!(app(&inv, "pkg:example-viewer").last_used, LastUsed::At(1_790_400_000));
    // a time in the future is ignored (the clock of one of the records is wrong)
    e.seen.insert("pkg:example-viewer".into(), NOW + 99_999);
    let inv = inventory(&e, &no_flatpak(), &[], NOW);
    assert_eq!(app(&inv, "pkg:example-viewer").last_used, LastUsed::NotSeenSince(1_700_000_000));
}

#[test]
fn without_a_launcher_record_file_there_is_just_lunaris_s_record() {
    let mut e = env();
    e.selene_file = fx().join("no-such-settings.json");
    let inv = inventory(&e, &no_flatpak(), &[], NOW);
    assert_eq!(app(&inv, "pkg:example-editor").last_used, LastUsed::NotSeenSince(1_700_000_000));
}

#[test]
fn flatpak_apps_are_rows_and_a_missing_tool_is_silent() {
    let list = std::fs::read(fx().join("flatpak-list.txt")).unwrap();
    let r = FakeRunner::new().reply(&["flatpak", "list"], 0, &list, b"");
    let inv = inventory(&env(), &r, &["/var/lib/flatpak/app/org.example.Notes/x86_64/stable/abc/files/bin/notes".into()], NOW);
    let v = app(&inv, "flatpak:org.example.Viewer");
    assert_eq!(v.flatpak_install.as_deref(), Some("system"));
    assert_eq!(app(&inv, "flatpak:org.example.Notes").flatpak_install.as_deref(), Some("user"));
    assert_eq!((v.origin, v.size, v.flatpak_id.as_deref()), (Origin::Flatpak, Some(232_800_000), Some("org.example.Viewer")));
    assert_eq!(v.last_used, LastUsed::At(1_780_000_000), "the launcher's record is keyed by the flatpak id");
    assert_eq!(v.locked, None);
    let n = app(&inv, "flatpak:org.example.Notes");
    assert_eq!((n.last_used, n.locked.as_deref()), (LastUsed::RunningNow, Some(protect::CLOSE_FIRST)));
    assert!(!inventory(&env(), &no_flatpak(), &[], NOW).notes.iter().any(|n| n.contains("Flatpak")));
    let bad = FakeRunner::new().reply(&["flatpak"], 1, b"", b"x");
    assert!(inventory(&env(), &bad, &[], NOW).notes.contains(&"The Flatpak list could not be read.".to_string()));
}

fn damaged_db(dir: &Path) -> PathBuf {
    let db = dir.join("db");
    for src in ["pacman", "pacman-broken"] {
        for e in std::fs::read_dir(fx().join(src)).unwrap().flatten() {
            let to = db.join(e.file_name());
            std::fs::create_dir_all(&to).unwrap();
            for f in std::fs::read_dir(e.path()).unwrap().flatten() {
                std::fs::copy(f.path(), to.join(f.file_name())).unwrap();
            }
        }
    }
    db
}

#[test]
fn an_absent_package_database_is_a_note_not_a_failure() {
    let mut e = env();
    e.pacman_db = fx().join("does-not-exist");
    let inv = inventory(&e, &no_flatpak(), &[], NOW);
    assert!(inv.notes.iter().any(|n| n.contains("package")), "{:?}", inv.notes);
    assert!(inv.apps.iter().any(|a| a.id.starts_with("unowned:")), "launchers still listed, as unknown");
    assert!(!inv.trust_removal);
}

#[test]
fn damaged_package_records_switch_removal_off_for_every_package_row() {
    let clean = inventory(&env(), &no_flatpak(), &[], NOW);
    assert!(clean.trust_removal);
    let d = tempfile::tempdir().unwrap();
    let mut e = env();
    e.pacman_db = damaged_db(d.path());
    let inv = inventory(&e, &no_flatpak(), &[], NOW);
    assert!(!inv.trust_removal);
    assert!(inv.notes.contains(&"Some package records could not be read, so removing apps is switched off.".to_string()), "{:?}", inv.notes);
    let backed: Vec<&App> = inv.apps.iter().filter(|a| a.package.is_some()).collect();
    assert!(!backed.is_empty());
    for a in backed {
        assert_eq!(a.locked.as_deref(), Some(RECORDS_UNREADABLE), "{}", a.id);
    }
    // rows that are not package-backed keep their own rules
    assert_eq!(app(&inv, "personal:systemd-helper.desktop").locked, None);
    // and a fresh re-check says the same
    let again = recheck("pkg:example-editor", &e, &no_flatpak(), &[], NOW).unwrap();
    assert_eq!(again.locked.as_deref(), Some(RECORDS_UNREADABLE));
}

#[test]
fn row_ids_are_unique_and_the_list_is_sorted_by_name() {
    let inv = inventory(&env(), &no_flatpak(), &[], NOW);
    let ids: HashSet<&String> = inv.apps.iter().map(|a| &a.id).collect();
    assert_eq!(ids.len(), inv.apps.len());
    let names: Vec<String> = inv.apps.iter().map(|a| a.name.to_lowercase()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
    assert_eq!(inv.read_at, NOW);
}

#[test]
fn the_window_gets_plain_json() {
    let inv = inventory(&env(), &no_flatpak(), &["/usr/bin/example-editor".into()], NOW);
    let j = serde_json::to_value(&inv).unwrap();
    let ed = j["apps"].as_array().unwrap().iter().find(|a| a["id"] == "pkg:example-editor").unwrap();
    assert_eq!(ed["origin"], "system");
    assert_eq!(ed["last_used"], serde_json::json!({"kind": "running_now"}));
    assert!(ed.get("programs").is_none(), "program paths stay in the backend");
    let v = j["apps"].as_array().unwrap().iter().find(|a| a["id"] == "pkg:example-viewer").unwrap();
    assert_eq!(v["last_used"], serde_json::json!({"kind": "not_seen_since", "t": 1_700_000_000}));
}

fn noter(dir: &Path, visible: bool) -> (Noter, std::sync::Arc<AppsCache>, std::sync::Arc<crate::hub::Shared>) {
    let shared = std::sync::Arc::new(crate::hub::Shared::new(Paths::under(dir), crate::config::Config::default(), crate::config::State { installed_at: 1_700_000_000, ..Default::default() }, None));
    let cache = std::sync::Arc::new(AppsCache::default());
    (Noter::new(shared.clone(), cache.clone(), Box::new(move || visible)), cache, shared)
}

#[test]
fn the_minute_note_writes_the_state_file_at_most_every_ten_minutes() {
    let d = tempfile::tempdir().unwrap();
    let (n, cache, shared) = noter(d.path(), true);
    cache.set(inventory(&env(), &no_flatpak(), &[], 1000)); // read just before the ticks below
    let running = || vec![PathBuf::from("/usr/bin/example-viewer")];
    let on_disk = || crate::config::load_state(&shared.paths).app_last_seen.get("pkg:example-viewer").copied();
    n.tick_with(1000, running);
    n.wait_idle();
    assert_eq!(shared.state.lock().unwrap().app_last_seen.get("pkg:example-viewer"), Some(&1000));
    assert_eq!(on_disk(), Some(1000), "the first note is written");
    // every tick of the sampler comes here; only one a minute does anything
    let looked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let l = looked.clone();
    n.tick_with(1030, move || {
        l.fetch_add(1, Ordering::SeqCst);
        vec![]
    });
    n.wait_idle();
    assert_eq!(looked.load(Ordering::SeqCst), 0, "no second look inside a minute");
    n.tick_with(1060, running);
    n.wait_idle();
    assert_eq!(shared.state.lock().unwrap().app_last_seen.get("pkg:example-viewer"), Some(&1060));
    assert_eq!(on_disk(), Some(1000), "not written again within ten minutes");
    n.flush();
    assert_eq!(on_disk(), Some(1060), "written at quit");
    n.flush();
}

#[test]
fn a_slow_note_is_not_doubled_and_a_panic_frees_the_flag() {
    let d = tempfile::tempdir().unwrap();
    let (n, cache, _shared) = noter(d.path(), true);
    cache.set(inventory(&env(), &no_flatpak(), &[], 1000)); // read just before the ticks below
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let looked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let l = looked.clone();
    n.tick_with(1000, move || {
        l.fetch_add(1, Ordering::SeqCst);
        let _ = rx.recv(); // the first note is still busy
        vec![]
    });
    // the next minute comes while it is busy: skipped, not queued
    let l2 = looked.clone();
    n.tick_with(1060, move || {
        l2.fetch_add(10, Ordering::SeqCst);
        vec![]
    });
    tx.send(()).unwrap();
    n.wait_idle();
    assert_eq!(looked.load(Ordering::SeqCst), 1);
    // a note that panics still lets the next minute run
    n.tick_with(1120, || panic!("a bad reading"));
    n.wait_idle();
    let l3 = looked.clone();
    n.tick_with(1180, move || {
        l3.fetch_add(100, Ordering::SeqCst);
        vec![]
    });
    n.wait_idle();
    assert_eq!(looked.load(Ordering::SeqCst), 101);
}

#[test]
fn without_a_list_the_note_does_nothing_while_the_window_is_open() {
    let d = tempfile::tempdir().unwrap();
    let (n, cache, shared) = noter(d.path(), true);
    let looked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let l = looked.clone();
    n.tick_with(1000, move || {
        l.fetch_add(1, Ordering::SeqCst);
        vec![]
    });
    n.wait_idle();
    assert_eq!(looked.load(Ordering::SeqCst), 0, "no list, nothing to match");
    assert!(!cache.has());
    assert!(shared.state.lock().unwrap().app_last_seen.is_empty());
}

#[test]
fn a_state_file_with_too_many_remembered_apps_is_trimmed_on_load() {
    let d = tempfile::tempdir().unwrap();
    let st = crate::config::State { app_last_seen: (0..2500).map(|i| (format!("pkg:{i}"), 1000 + i)).collect(), ..Default::default() };
    let shared = crate::hub::Shared::new(Paths::under(d.path()), crate::config::Config::default(), st, None);
    assert_eq!(shared.state.lock().unwrap().app_last_seen.len(), lastused::MAX_SEEN);
    assert_eq!(crate::config::load_state(&shared.paths).app_last_seen.len(), lastused::MAX_SEEN);
}

#[test]
fn the_package_that_owns_the_running_lunaris_is_locked_whatever_its_name() {
    let d = tempfile::tempdir().unwrap();
    for (name, files) in [("lunaris-bin", "%FILES%\nopt/lunaris-test/lunaris\nusr/share/applications/example-lunaris.desktop\n"), ("quiet-pkg", "%FILES%\nusr/bin/quiet\n")] {
        let pk = d.path().join(format!("db/{name}-1-1"));
        std::fs::create_dir_all(&pk).unwrap();
        std::fs::write(pk.join("desc"), format!("%NAME%\n{name}\n\n%VERSION%\n1-1\n\n%VALIDATION%\npgp\n\n%SIZE%\n{}\n\n", if name == "quiet-pkg" { 50 } else { 9999 })).unwrap();
        std::fs::write(pk.join("files"), files).unwrap();
    }
    let apps = d.path().join("apps");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(apps.join("example-lunaris.desktop"), "[Desktop Entry]\nName=Some Window\nExec=/opt/other/thing\n").unwrap();
    let mut e = env();
    e.pacman_db = d.path().join("db");
    e.system_apps = apps;
    e.user_apps = d.path().join("none");
    // with a launcher under another name
    let inv = inventory(&e, &no_flatpak(), &[], NOW);
    assert_eq!(app(&inv, "pkg:lunaris-bin").locked.as_deref(), Some(protect::LUNARIS_ITSELF));
    // without a launcher it is not listed (locked), but the fresh check says why
    std::fs::remove_file(e.system_apps.join("example-lunaris.desktop")).unwrap();
    let inv = inventory(&e, &no_flatpak(), &[], NOW);
    assert!(!inv.apps.iter().any(|a| a.id == "pkg:lunaris-bin"));
    assert!(inv.apps.iter().any(|a| a.id == "pkg:quiet-pkg"));
    let r = recheck("pkg:lunaris-bin", &e, &no_flatpak(), &[], NOW).unwrap();
    assert_eq!((r.origin, r.locked.as_deref()), (Origin::BigPackage, Some(protect::LUNARIS_ITSELF)));
}

#[test]
fn a_program_that_belongs_to_the_package_counts_as_running() {
    // the launcher points at /usr/bin/example-editor, the real program lives under /opt
    let inv = inventory(&env(), &no_flatpak(), &["/opt/example/real-editor".into()], NOW);
    let ed = app(&inv, "pkg:example-editor");
    assert_eq!((ed.last_used, ed.locked.as_deref()), (LastUsed::RunningNow, Some(protect::CLOSE_FIRST)));
    assert_eq!(app(&inv, "pkg:example-viewer").last_used, LastUsed::NotSeenSince(1_700_000_000));
}

#[test]
fn a_flatpak_app_with_a_process_in_its_control_group_is_running() {
    let list = std::fs::read(fx().join("flatpak-list.txt")).unwrap();
    let r = FakeRunner::new().reply(&["flatpak", "list"], 0, &list, b"");
    let mut e = env();
    e.running_flatpaks = vec!["org.example.Viewer".into()];
    let inv = inventory(&e, &r, &[], NOW);
    let v = app(&inv, "flatpak:org.example.Viewer");
    assert_eq!((v.last_used, v.locked.as_deref()), (LastUsed::RunningNow, Some(protect::CLOSE_FIRST)));
    assert_eq!(app(&inv, "flatpak:org.example.Notes").locked, None);
}

#[test]
fn a_fresh_recheck_catches_what_changed_since_the_cached_list() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("db");
    copy_tree(&fx().join("pacman"), &db);
    let mut e = env();
    e.pacman_db = db.clone();
    let cached = inventory(&e, &no_flatpak(), &[], NOW);
    assert_eq!(app(&cached, "pkg:example-viewer").locked, None);
    // 1. it started running since
    let r = recheck("pkg:example-viewer", &e, &no_flatpak(), &["/usr/bin/example-viewer".into()], NOW).unwrap();
    assert_eq!(r.locked.as_deref(), Some(protect::CLOSE_FIRST));
    // 2. something installed since now needs it
    let pk = db.join("example-newcomer-1-1");
    std::fs::create_dir_all(&pk).unwrap();
    std::fs::write(pk.join("desc"), "%NAME%\nexample-newcomer\n\n%VERSION%\n1-1\n\n%VALIDATION%\npgp\n\n%SIZE%\n5\n\n%DEPENDS%\nexample-viewer\n\n").unwrap();
    std::fs::write(pk.join("files"), "%FILES%\n").unwrap();
    let r = recheck("pkg:example-viewer", &e, &no_flatpak(), &[], NOW).unwrap();
    assert_eq!(r.locked.as_deref(), Some(protect::NEEDED_BY_OTHERS));
    // 3. a row that is gone
    assert!(recheck("pkg:nothing-here", &e, &no_flatpak(), &[], NOW).is_err());
    // a locked big package can be re-checked too
    assert_eq!(recheck("pkg:example-selfish", &e, &no_flatpak(), &[], NOW).unwrap().origin, Origin::BigPackage);
}

#[test]
fn a_flatpak_id_that_is_a_prefix_of_another_is_not_running_by_the_others_control_group() {
    let list = b"org.example.App\tExample App\t1.0 MB\tuser\norg.example.AppExtra\tExample Extra\t1.0 MB\tuser\n";
    let r = FakeRunner::new().reply(&["flatpak", "list"], 0, list, b"");
    let mut e = env();
    let cg = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-org.example.AppExtra-4242.scope\n";
    e.running_flatpaks = crate::procs::flatpak_id_in_cgroup(cg).into_iter().collect();
    let inv = inventory(&e, &r, &[], NOW);
    assert_eq!(app(&inv, "flatpak:org.example.App").locked, None);
    assert_ne!(app(&inv, "flatpak:org.example.App").last_used, LastUsed::RunningNow);
    assert_eq!(app(&inv, "flatpak:org.example.AppExtra").last_used, LastUsed::RunningNow);
}

#[test]
fn the_running_programs_own_path_is_cleaned_of_the_deleted_mark() {
    assert_eq!(own_exe(Some("/usr/bin/lunaris (deleted)".into())), Some(PathBuf::from("/usr/bin/lunaris")));
    assert_eq!(own_exe(Some("/usr/bin/lunaris".into())), Some(PathBuf::from("/usr/bin/lunaris")));
    assert_eq!(own_exe(None), None);
}

/// A PC of its own, on which packages come and go.
fn own_pc(d: &Path) -> impl Fn() -> (Env, Vec<PathBuf>) + '_ {
    copy_tree(&fx().join("pacman"), &d.join("db"));
    move || (Env { pacman_db: d.join("db"), pacman_lock: d.join("db.lck"), ..env() }, vec![])
}

fn put_package(d: &Path, name: &str) {
    let pk = d.join(format!("db/{name}-1-1"));
    std::fs::create_dir_all(&pk).unwrap();
    std::fs::write(pk.join("desc"), format!("%NAME%\n{name}\n\n%VERSION%\n1-1\n\n%VALIDATION%\npgp\n\n%SIZE%\n9999999\n\n")).unwrap();
    std::fs::write(pk.join("files"), "%FILES%\nusr/bin/example-new\n").unwrap();
}

#[test]
fn what_changed_hears_of_an_app_at_its_next_look_also_while_the_window_is_open() {
    let d = tempfile::tempdir().unwrap();
    let live = own_pc(d.path());
    let cache = AppsCache::default();
    let log = crate::changes::ChangeLog::open(d.path().join("changes.json"), NOW);
    let paths = Paths::under(d.path());
    // A service whose unit file, and an entry whose file, belong to that package.
    let look = |t: i64| {
        let starts = || {
            let there = d.path().join("db/example-new-1-1").exists();
            let units: &[u8] = if there { b"example-new.service enabled enabled\nsync.service enabled enabled\n" } else { b"sync.service enabled enabled\n" };
            crate::changes::gather::startup_checked(&paths, &FakeRunner::new().reply(&["systemctl", "--user", "list-unit-files", "--state=enabled", "--no-legend"], 0, units, b""))
        };
        let (apps, startup) = cache.look_again(&live, &no_flatpak(), starts, t).unzip();
        let there = apps.is_some();
        log.absorb(crate::changes::gather::observe(&FakeRunner::new(), apps, startup.flatten(), vec![], None, t), t, &|_| 0);
        (there, log.notes_between(t, t + 1).0.into_iter().map(|e| e.title).collect::<Vec<_>>())
    };
    const HALF: i64 = 1800;
    assert_eq!(look(NOW), (true, vec![]), "the first one is only remembered");
    put_package(d.path(), "example-new");
    assert_eq!(look(NOW + HALF), (true, vec!["New app: example-new".to_string(), "Start-up entry added: example-new".to_string()]));
    // An update takes a package's record away and writes the new one later. A look that falls in between says nothing.
    std::fs::write(d.path().join("db.lck"), "").unwrap();
    std::fs::remove_dir_all(d.path().join("db/example-new-1-1")).unwrap();
    assert_eq!(look(NOW + 2 * HALF), (false, vec![]));
    assert!(cache.get().unwrap().installed.contains("example-new"), "the list of before stays");
    put_package(d.path(), "example-new");
    std::fs::remove_file(d.path().join("db.lck")).unwrap();
    assert_eq!(look(NOW + 3 * HALF), (true, vec![]), "it was never gone");
    std::fs::remove_dir_all(d.path().join("db/example-new-1-1")).unwrap();
    assert_eq!(look(NOW + 4 * HALF), (true, vec!["App gone: example-new".to_string(), "Start-up entry removed: example-new".to_string()]));
    // The update begins after the apps were read, while the start-up entries are.
    assert!(cache.look_again(&live, &no_flatpak(), || std::fs::write(d.path().join("db.lck"), "").unwrap(), NOW + 5 * HALF).is_none());
}

#[test]
fn a_list_read_while_packages_change_is_not_used() {
    let d = tempfile::tempdir().unwrap();
    let (env, _) = own_pc(d.path())();
    let lock = &env.pacman_lock;
    assert_eq!(settled(&env, || 1), Some(1));
    // It began, or was all over, while the list was read.
    assert_eq!(settled(&env, || std::fs::write(lock, "").unwrap()), None);
    assert_eq!(settled(&env, || 1), None);
    std::fs::remove_file(lock).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(settled(&env, || put_package(d.path(), "example-new")), None);
    // Flatpak puts the version it has replaced aside: a list from that moment can lack the app.
    let env = Env { flatpak_dirs: vec![d.path().join("flatpak"), d.path().join("none")], ..env };
    std::fs::create_dir_all(d.path().join("flatpak/.removed")).unwrap();
    assert_eq!(settled(&env, || 1), Some(1));
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(settled(&env, || std::fs::create_dir(d.path().join("flatpak/.removed/example-old")).unwrap()), None);
    let lock = &env.pacman_lock;
    // One that a run left behind when it was cut off does not switch this off for good.
    std::fs::write(lock, "").unwrap();
    std::fs::File::options().write(true).open(lock).unwrap().set_modified(std::time::SystemTime::now() - 2 * LOCK_LIVES).unwrap();
    assert_eq!(settled(&env, || 1), Some(1));
}

#[test]
fn a_quiet_look_does_not_write_over_a_newer_list() {
    let d = tempfile::tempdir().unwrap();
    let live = own_pc(d.path());
    let cache = AppsCache::default();
    cache.set(inventory(&live().0, &no_flatpak(), &[], NOW + 5));
    assert!(cache.look_again(&live, &no_flatpak(), || (), NOW).is_some());
    assert_eq!(cache.read_at(), Some(NOW + 5), "the Apps page read it again meanwhile");
    assert!(cache.look_again(&live, &no_flatpak(), || (), NOW + 60).is_some());
    assert_eq!(cache.read_at(), Some(NOW + 60));
}
