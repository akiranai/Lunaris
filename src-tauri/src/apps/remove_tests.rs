use super::*;
use crate::apps::LastUsed;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;

const NOW: i64 = 1_791_000_000;
const PKEXEC: &str = "/usr/bin/pkexec";

fn fx() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/apps")
}

fn read(name: &str) -> String {
    std::fs::read_to_string(fx().join("remove").join(name)).unwrap()
}

fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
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

fn add_pkg(db: &std::path::Path, name: &str, size: u64, files: &[&str]) {
    let dir = db.join(format!("{name}-1-1"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("desc"), format!("%NAME%\n{name}\n\n%VERSION%\n1-1\n\n%SIZE%\n{size}\n\n%REASON%\n1\n\n%VALIDATION%\npgp\n\n")).unwrap();
    std::fs::write(dir.join("files"), format!("%FILES%\n{}\n", files.join("\n"))).unwrap();
}

// ---- a stand-in for the machine: package list, package manager, Flatpak, pkexec

type Hook = Box<dyn Fn(&[String]) + Send + Sync>;

struct Sim {
    installed: Mutex<BTreeSet<String>>,
    /// `pacman -Qq -- <name>` answers a different name (a provides alias): name -> stdout.
    qq_says: Mutex<HashMap<String, String>>,
    print: Mutex<HashMap<String, (i32, String, String)>>,
    /// What pkexec answers: exit status and error text.
    pk: Mutex<(i32, String)>,
    /// Which names pkexec really removes when it succeeds (None: all it was given).
    pk_removes: Mutex<Option<Vec<String>>>,
    flat_list: Mutex<String>,
    flat_uninstall: Mutex<(i32, String)>,
    flat_removes: Mutex<bool>,
    calls: Mutex<Vec<Vec<String>>>,
    hook: Mutex<Option<Hook>>,
}

impl Sim {
    fn new(installed: &[&str]) -> Sim {
        Sim {
            installed: Mutex::new(installed.iter().map(|s| s.to_string()).collect()),
            qq_says: Mutex::default(),
            print: Mutex::default(),
            pk: Mutex::new((0, String::new())),
            pk_removes: Mutex::new(None),
            flat_list: Mutex::new(String::new()),
            flat_uninstall: Mutex::new((0, String::new())),
            flat_removes: Mutex::new(true),
            calls: Mutex::default(),
            hook: Mutex::default(),
        }
    }

    fn print(&self, pkg: &str, status: i32, out: &str, err: &str) {
        self.print.lock().unwrap().insert(pkg.to_string(), (status, out.to_string(), err.to_string()));
    }

    fn calls(&self) -> Vec<Vec<String>> {
        self.calls.lock().unwrap().clone()
    }

    fn pkexec_calls(&self) -> Vec<Vec<String>> {
        self.calls().into_iter().filter(|c| c[0] == PKEXEC).collect()
    }

    fn flatpak_uninstalls(&self) -> Vec<Vec<String>> {
        self.calls().into_iter().filter(|c| c[0] == "flatpak" && c[1] == "uninstall").collect()
    }

    fn out(status: i32, out: &str, err: &str) -> io::Result<Output> {
        Ok(Output { status, stdout: out.as_bytes().to_vec(), stderr: err.as_bytes().to_vec() })
    }
}

impl Runner for Sim {
    fn run(&self, argv: &[String]) -> io::Result<Output> {
        self.calls.lock().unwrap().push(argv.to_vec());
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        match a.as_slice() {
            ["pacman", "-Qq", "--", name] => {
                if let Some(other) = self.qq_says.lock().unwrap().get(*name) {
                    Sim::out(0, other, "")
                } else if self.installed.lock().unwrap().contains(*name) {
                    Sim::out(0, &format!("{name}\n"), "")
                } else {
                    Sim::out(1, "", &format!("error: package '{name}' was not found\n"))
                }
            }
            ["pacman", "-Rs", "--print", "--print-format", "%n", "--", pkg] => match self.print.lock().unwrap().get(*pkg) {
                Some((s, o, e)) => Sim::out(*s, o, e),
                None => Sim::out(1, "", &format!("error: target not found: {pkg}\n")),
            },
            [PKEXEC, "/usr/bin/pacman", "-R", "--noconfirm", "--", names @ ..] => {
                let (status, err) = self.pk.lock().unwrap().clone();
                if status == 0 {
                    let only = self.pk_removes.lock().unwrap().clone();
                    let mut inst = self.installed.lock().unwrap();
                    for n in names {
                        if only.as_ref().is_none_or(|o| o.iter().any(|x| x == n)) {
                            inst.remove(*n);
                        }
                    }
                }
                Sim::out(status, "", &err)
            }
            ["flatpak", "list", ..] => Sim::out(0, &self.flat_list.lock().unwrap(), ""),
            ["flatpak", "uninstall", .., id] => {
                let (status, err) = self.flat_uninstall.lock().unwrap().clone();
                if status == 0 && *self.flat_removes.lock().unwrap() {
                    let kept: Vec<String> = self.flat_list.lock().unwrap().lines().filter(|l| !l.starts_with(id.split('/').next().unwrap_or(id))).map(String::from).collect();
                    *self.flat_list.lock().unwrap() = kept.join("\n");
                }
                Sim::out(status, "", &err)
            }
            _ => Err(io::Error::new(io::ErrorKind::NotFound, "no such program in the test")),
        }
    }

    fn run_to_files(&self, argv: &[String], _dir: &std::path::Path) -> io::Result<Output> {
        if let Some(h) = self.hook.lock().unwrap().as_ref() {
            h(argv);
        }
        self.run(argv)
    }

    fn stream(&self, _argv: &[String]) -> io::Result<crate::runner::StreamHandle> {
        Err(io::Error::other("no streams in the test"))
    }
}

#[derive(Default)]
struct FakeTrasher {
    trashed: RefCell<Vec<PathBuf>>,
    fail: bool,
}

impl Trasher for FakeTrasher {
    fn resolve(&self, path: &std::path::Path, _kind: NodeKind, _env: &TrashEnv) -> Result<PathBuf, String> {
        Ok(path.to_path_buf())
    }
    fn trash(&self, path: &std::path::Path) -> Result<(), String> {
        if self.fail {
            return Err("The trash said no.".into());
        }
        self.trashed.borrow_mut().push(path.to_path_buf());
        Ok(())
    }
}

struct Rig {
    d: tempfile::TempDir,
    env: Env,
    paths: Paths,
    sim: Arc<Sim>,
    running: Vec<PathBuf>,
    trouble: Arc<Mutex<Option<String>>>,
    trasher: FakeTrasher,
    tenv: TrashEnv,
    gate: PromptGate,
    rm: Arc<Remover>,
}

impl Rig {
    fn new() -> Rig {
        let d = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(d.path()).unwrap();
        let db = root.join("db");
        copy_tree(&fx().join("pacman"), &db);
        add_pkg(&db, "example-self", 1000, &["opt/lunaris-test/lunaris"]);
        for n in ["sudo", "webkit2gtk-4.1", "sof-firmware"] {
            add_pkg(&db, n, 1000, &[]);
        }
        let user = root.join("user-apps");
        copy_tree(&fx().join("user-applications"), &user);
        let env = Env {
            system_apps: fx().join("system-applications"),
            system_apps_listed: "/usr/share/applications".into(),
            user_apps: user,
            pacman_db: db,
            pacman_lock: root.join("db.lck"),
            steam_roots: vec![],
            flatpak_dirs: vec!["/var/lib/flatpak".into()],
            selene_file: fx().join("selene.json"),
            path_dirs: vec![],
            seen: BTreeMap::new(),
            installed_at: 1_700_000_000,
            desktop_programs: vec![],
            self_exe: Some("/opt/lunaris-test/lunaris".into()),
            running_flatpaks: vec![],
        };
        let all = ["base", "example-core", "example-editor", "example-lib", "example-libc", "example-plugin", "example-selfish", "example-shell", "example-viewer", "example-self", "sudo", "webkit2gtk-4.1", "sof-firmware"];
        let sim = Arc::new(Sim::new(&all));
        sim.print("example-editor", 0, &read("print-two.out"), "");
        sim.print("example-viewer", 0, &read("print-one.out"), "");
        let paths = Paths::under(&root.join("state"));
        let tenv = TrashEnv { home: root.clone(), protected: vec![], mounts: vec![] };
        Rig { d, env, paths, sim, running: vec![], trouble: Arc::default(), trasher: FakeTrasher::default(), tenv, gate: PromptGate::new(), rm: Arc::default() }
    }

    fn db(&self) -> PathBuf {
        self.env.pacman_db.clone()
    }

    fn with<R>(&self, f: impl FnOnce(&Ctx) -> R) -> R {
        let trouble = self.trouble.clone();
        let gate_fn = move || match trouble.lock().unwrap().clone() {
            Some(t) => Err(t),
            None => Ok(()),
        };
        let cx = Ctx { env: &self.env, runner: &*self.sim, running: &self.running, paths: &self.paths, removal_gate: &gate_fn, trasher: &self.trasher, trash_env: &self.tenv, now_s: NOW };
        f(&cx)
    }

    fn preview(&self, id: &str) -> Result<RemovePlan, String> {
        self.with(|cx| self.rm.preview(id, cx))
    }

    fn confirm(&self, token: &str) -> RemoveOutcome {
        self.with(|cx| self.rm.confirm(token, &self.gate, cx))
    }

    fn log(&self) -> String {
        std::fs::read_to_string(crate::actionlog::log_path(&self.paths)).unwrap_or_default()
    }

    fn editor(&self) -> RemovePlan {
        self.preview("pkg:example-editor").unwrap()
    }
}

fn names(p: &RemovePlan) -> Vec<&str> {
    p.packages.iter().map(|x| x.name.as_str()).collect()
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

// ======================================================= the package manager's answer

#[test]
fn the_print_answer_is_one_bare_name_per_line() {
    let ok = |t: &str| Output { status: 0, stdout: t.as_bytes().to_vec(), stderr: vec![] };
    assert_eq!(parse_print(&ok(&read("print-two.out"))).unwrap(), s(&["example-editor", "example-lib"]));
    assert_eq!(parse_print(&ok("a")).unwrap(), s(&["a"]), "a missing final newline is fine");
    for bad in ["", "\n", "a\n\nb\n", "a\n-Rdd\n", "a\nb c\n", "A\n", "a\n../x\n", "a;b\n", "a\na\n", "a \n", " a\n", "a\r\n", ":: removing a\n"] {
        assert_eq!(parse_print(&ok(bad)).unwrap_err(), NO_ANSWER, "{bad:?}");
    }
    assert!(parse_print(&Output { status: 0, stdout: vec![0xff, 0xfe, b'\n'], stderr: vec![] }).is_err());
}

#[test]
fn a_non_zero_answer_that_names_a_dependent_says_other_software_needs_this() {
    let needed = Output { status: 1, stdout: read("print-needed.out").into_bytes(), stderr: read("print-needed.err").into_bytes() };
    assert_eq!(parse_print(&needed).unwrap_err(), NEEDED);
    // the explanation alone on either stream is enough
    assert_eq!(parse_print(&Output { status: 1, stdout: vec![], stderr: b"removing x breaks dependency 'x' required by y".to_vec() }).unwrap_err(), NEEDED);
    let other = Output { status: 1, stdout: vec![], stderr: read("print-other.err").into_bytes() };
    let e = parse_print(&other).unwrap_err();
    assert!(e.starts_with(NO_ANSWER) && e.contains("unless you are root"), "{e}");
    let nf = Output { status: 1, stdout: vec![], stderr: read("print-notfound.err").into_bytes() };
    assert!(parse_print(&nf).unwrap_err().starts_with(NO_ANSWER));
}

// ======================================================= system preview

#[test]
fn the_preview_lists_the_app_first_then_helpers_with_sizes_and_the_exact_command() {
    let rig = Rig::new();
    let p = rig.editor();
    assert_eq!(names(&p), ["example-editor", "example-lib"]);
    assert_eq!(p.packages.iter().map(|x| x.is_helper).collect::<Vec<_>>(), [false, true]);
    assert_eq!(p.packages[0].size, Some(52_428_800));
    assert_eq!(p.packages[1].size, Some(3_000_000));
    assert_eq!(p.total, 55_428_800);
    assert_eq!(p.kind, PlanKind::System);
    assert!(p.asks_password && p.warnings.is_empty());
    assert_eq!(p.command_words, "/usr/bin/pkexec /usr/bin/pacman -R --noconfirm -- example-editor example-lib");
    assert_eq!(p.token.len(), 32);
}

#[test]
fn the_preview_asks_without_a_password_and_in_the_c_locale_shape() {
    let rig = Rig::new();
    rig.editor();
    let calls = rig.sim.calls();
    assert!(calls.contains(&s(&["pacman", "-Rs", "--print", "--print-format", "%n", "--", "example-editor"])));
    assert!(calls.contains(&s(&["pacman", "-Qq", "--", "example-lib"])), "every name is asked about exactly");
    assert!(rig.sim.pkexec_calls().is_empty(), "a preview never elevates");
    assert!(calls.iter().all(|c| c[0] != "sudo"));
}

#[test]
fn the_app_is_moved_to_the_front_when_the_manager_lists_it_later() {
    let rig = Rig::new();
    rig.sim.print("example-editor", 0, "example-lib\nexample-editor\n", "");
    let p = rig.editor();
    assert_eq!(names(&p), ["example-editor", "example-lib"]);
    assert!(p.packages[1].is_helper);
}

#[test]
fn packages_that_only_suggest_the_app_are_named_as_information() {
    let rig = Rig::new();
    // example-editor lists example-viewer as optional
    let p = rig.preview("pkg:example-viewer").unwrap();
    assert_eq!(p.suggested_by, ["example-editor"]);
    assert!(rig.editor().suggested_by.is_empty());
}

#[test]
fn a_helper_that_another_package_optionally_uses_is_named_as_information() {
    let rig = Rig::new();
    let dir = rig.db().join("example-other-1-1");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("desc"), "%NAME%\nexample-other\n\n%VERSION%\n1-1\n\n%SIZE%\n10\n\n%REASON%\n0\n\n%VALIDATION%\npgp\n\n%OPTDEPENDS%\nexample-lib: extra formats\nexample-editor: a plugin\n\n").unwrap();
    std::fs::write(dir.join("files"), "%FILES%\n").unwrap();
    rig.sim.installed.lock().unwrap().insert("example-other".into());
    let p = rig.editor();
    assert_eq!(names(&p), ["example-editor", "example-lib"]);
    assert_eq!(p.packages[1].optional_for, ["example-other"]);
    assert_eq!(p.packages[0].optional_for, ["example-other"]);
    assert!(rig.preview("pkg:example-viewer").unwrap().packages[0].optional_for.contains(&"example-editor".to_string()));
}

#[test]
fn more_than_fifteen_packages_get_a_warning_line() {
    let rig = Rig::new();
    let mut out = String::from("example-editor\n");
    for i in 0..16 {
        add_pkg(&rig.db(), &format!("helper-{i:02}"), 1000 + i, &[]);
        rig.sim.installed.lock().unwrap().insert(format!("helper-{i:02}"));
        out.push_str(&format!("helper-{i:02}\n"));
    }
    rig.sim.print("example-editor", 0, &out, "");
    let p = rig.editor();
    assert_eq!(p.packages.len(), 17);
    assert!(p.warnings.len() == 1 && p.warnings[0].contains("17 packages"), "{:?}", p.warnings);
    // fifteen exactly: no warning
    let rig = Rig::new();
    let mut out = String::from("example-editor\n");
    for i in 0..14 {
        add_pkg(&rig.db(), &format!("helper-{i:02}"), 1, &[]);
        rig.sim.installed.lock().unwrap().insert(format!("helper-{i:02}"));
        out.push_str(&format!("helper-{i:02}\n"));
    }
    rig.sim.print("example-editor", 0, &out, "");
    assert!(rig.editor().warnings.is_empty());
}

#[test]
fn a_list_past_the_cap_is_refused() {
    let rig = Rig::new();
    let mut out = String::from("example-editor\n");
    for i in 0..=crate::elevate::MAX_REMOVE_NAMES {
        add_pkg(&rig.db(), &format!("h{i}"), 1, &[]);
        rig.sim.installed.lock().unwrap().insert(format!("h{i}"));
        out.push_str(&format!("h{i}\n"));
    }
    rig.sim.print("example-editor", 0, &out, "");
    assert!(rig.preview("pkg:example-editor").unwrap_err().contains("far too many"));
}

#[test]
fn a_locked_row_or_unreadable_records_or_a_missing_row_refuse_before_anything_is_asked() {
    let rig = Rig::new();
    // the core package is needed by others
    assert!(rig.preview("pkg:example-core").unwrap_err().contains(protect::NEEDED_BY_OTHERS));
    // running now
    let mut rig2 = Rig::new();
    rig2.running = vec!["/usr/bin/example-editor".into()];
    assert!(rig2.preview("pkg:example-editor").unwrap_err().contains(protect::CLOSE_FIRST));
    // not in the list at all
    assert_eq!(rig.preview("pkg:nothing").unwrap_err(), GONE);
    // Steam games have no removal
    assert!(rig.preview("game:1").is_err());
    // records that could not be read fully
    let rig3 = Rig::new();
    let junk = rig3.db().join("junk-1-1");
    std::fs::create_dir_all(&junk).unwrap();
    std::fs::write(junk.join("desc"), "garbage").unwrap();
    assert!(rig3.preview("pkg:example-editor").unwrap_err().contains("could not be read"));
    for r in [&rig, &rig2, &rig3] {
        assert!(!r.sim.calls().iter().any(|c| c.get(1).is_some_and(|x| x == "-Rs")), "nothing was asked of the package manager");
    }
}

#[test]
fn the_settings_trouble_lock_stops_the_preview() {
    let rig = Rig::new();
    *rig.trouble.lock().unwrap() = Some("Settings could not be read.".into());
    assert_eq!(rig.editor_err(), "Settings could not be read.");
    assert!(rig.sim.calls().is_empty());
}

impl Rig {
    fn editor_err(&self) -> String {
        self.preview("pkg:example-editor").unwrap_err()
    }
}

#[test]
fn a_package_that_others_need_says_so() {
    let rig = Rig::new();
    rig.sim.print("example-editor", 1, &read("print-needed.out"), &read("print-needed.err"));
    assert_eq!(rig.editor_err(), NEEDED);
}

#[test]
fn an_odd_answer_refuses_the_whole_preview() {
    for bad in ["example-editor\n-Rdd\n", "example-editor\nsome words here\n", "", "example-editor\nexample-editor\n", "other-package\n"] {
        let rig = Rig::new();
        rig.sim.print("example-editor", 0, bad, "");
        assert!(rig.preview("pkg:example-editor").is_err(), "{bad:?}");
    }
}

#[test]
fn a_name_that_is_not_installed_refuses() {
    let rig = Rig::new();
    rig.sim.print("example-editor", 0, "example-editor\nexample-ghost\n", "");
    assert!(rig.editor_err().contains("example-ghost"));
    // listed and installed but missing from the records: refused too
    let rig = Rig::new();
    rig.sim.installed.lock().unwrap().insert("example-ghost".into());
    rig.sim.print("example-editor", 0, "example-editor\nexample-ghost\n", "");
    assert!(rig.editor_err().contains("package records"));
}

#[test]
fn every_helper_passes_the_protection_rules_one_by_one() {
    let try_helper = |helper: &str, f: &dyn Fn(&mut Rig)| -> String {
        let mut rig = Rig::new();
        f(&mut rig);
        rig.sim.print("example-editor", 0, &format!("example-editor\n{helper}\n"), "");
        rig.editor_err()
    };
    let nothing = |_: &mut Rig| {};
    // the base set
    assert!(try_helper("example-shell", &nothing).contains(protect::BASE_SYSTEM));
    // the fixed list: by name, by prefix, and the two added late
    assert!(try_helper("sudo", &nothing).contains(protect::SYSTEM_NEEDS));
    assert!(try_helper("webkit2gtk-4.1", &nothing).contains(protect::SYSTEM_NEEDS));
    assert!(try_helper("sof-firmware", &nothing).contains(protect::SYSTEM_NEEDS));
    // the desktop is using its program
    let e = try_helper("example-viewer", &|r| r.env.desktop_programs = vec!["/usr/bin/example-viewer".into()]);
    assert!(e.contains(protect::DESKTOP_IN_USE) && e.contains("example-viewer"), "{e}");
    // the owner of the running Lunaris program, whatever its name
    let e = try_helper("example-self", &nothing);
    assert!(e.contains(protect::LUNARIS_ITSELF), "{e}");
    // something it owns is running now
    let e = try_helper("example-viewer", &|r| r.running = vec!["/usr/bin/example-viewer".into()]);
    assert!(e.contains(protect::CLOSE_FIRST), "{e}");
    // and an ordinary helper is fine even though another package needs it (the manager's list decides that)
    let rig = Rig::new();
    assert!(rig.preview("pkg:example-editor").is_ok());
}

#[test]
fn a_protected_helper_names_itself_and_nothing_is_stored() {
    let rig = Rig::new();
    rig.sim.print("example-editor", 0, "example-editor\nsudo\n", "");
    let e = rig.editor_err();
    assert!(e.starts_with("sudo cannot be removed"), "{e}");
    assert!(rig.confirm("anything").eq(&RemoveOutcome::Refused(EXPIRED.into())));
}

// ======================================================= system confirm

#[test]
fn confirm_runs_exactly_the_stored_names_and_nothing_else() {
    let rig = Rig::new();
    let p = rig.editor();
    let out = rig.confirm(&p.token);
    assert_eq!(out, RemoveOutcome::Done { removed: s(&["example-editor", "example-lib"]), snapshot_note: false });
    let pk = rig.sim.pkexec_calls();
    assert_eq!(pk, [s(&[PKEXEC, "/usr/bin/pacman", "-R", "--noconfirm", "--", "example-editor", "example-lib"])]);
    assert_eq!(rig.rm.removed_names("pkg:example-editor"), Some(s(&["example-editor"])), "leftovers look for the app's own name only");
    let log = rig.log();
    assert!(log.contains("example-editor example-lib") && log.contains("\"ok\":true"), "{log}");
}

#[test]
fn the_snapshot_line_needs_snap_pac_installed_in_the_fresh_records() {
    let rig = Rig::new();
    add_pkg(&rig.db(), "snap-pac", 1000, &[]);
    rig.sim.installed.lock().unwrap().insert("snap-pac".into());
    let p = rig.editor();
    assert!(matches!(rig.confirm(&p.token), RemoveOutcome::Done { snapshot_note: true, .. }));
}

#[test]
fn the_gate_is_held_while_the_child_runs_and_freed_after() {
    let rig = Rig::new();
    let p = rig.editor();
    let seen: Arc<Mutex<Vec<Option<&'static str>>>> = Arc::default();
    let (g, sn) = (rig.gate.clone(), seen.clone());
    *rig.sim.hook.lock().unwrap() = Some(Box::new(move |_| sn.lock().unwrap().push(g.busy())));
    assert!(matches!(rig.confirm(&p.token), RemoveOutcome::Done { .. }));
    assert_eq!(*seen.lock().unwrap(), [Some(GATE_LABEL)]);
    assert_eq!(rig.gate.busy(), None, "dropped after the child exited");
}

#[test]
fn a_second_confirm_while_one_runs_is_turned_away_and_the_child_runs_once() {
    let rig = Rig::new();
    let p = rig.editor();
    let inside: Arc<Mutex<Vec<(bool, bool)>>> = Arc::default();
    let (gate, rm, tok, store) = (rig.gate.clone(), rig.rm.clone(), p.token.clone(), inside.clone());
    // from inside the runner (the child is running): the gate is taken, and the token is already spent
    *rig.sim.hook.lock().unwrap() = Some(Box::new(move |_| {
        let busy = matches!(gate.try_begin(GATE_LABEL), Err(GateRefusal::Busy(GATE_LABEL)));
        store.lock().unwrap().push((busy, rm.fresh_token(&tok)));
    }));
    assert!(matches!(rig.confirm(&p.token), RemoveOutcome::Done { .. }));
    assert_eq!(*inside.lock().unwrap(), [(true, false)]);
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Refused(EXPIRED.into()), "a second press after it is spent");
    assert_eq!(rig.sim.pkexec_calls().len(), 1);
}

#[test]
fn a_busy_gate_leaves_the_token_live() {
    let rig = Rig::new();
    let p = rig.editor();
    let other = rig.gate.try_begin(crate::gate::CLEANUP).unwrap();
    let out = rig.confirm(&p.token);
    assert!(matches!(&out, RemoveOutcome::Busy(t) if t.contains("cleanup")), "{out:?}");
    assert!(rig.sim.pkexec_calls().is_empty());
    assert!(rig.log().contains("Refused"));
    drop(other);
    assert!(matches!(rig.confirm(&p.token), RemoveOutcome::Done { .. }), "the same token still works");
}

#[test]
fn the_gate_is_taken_before_the_token_is_used_up_and_a_closing_app_starts_nothing() {
    let rig = Rig::new();
    let p = rig.editor();
    rig.gate.set_closing();
    assert!(matches!(rig.confirm(&p.token), RemoveOutcome::Refused(t) if t == crate::lifecycle::CLOSING));
    assert!(rig.sim.pkexec_calls().is_empty());
}

#[test]
fn a_token_works_once() {
    let rig = Rig::new();
    let p = rig.editor();
    assert!(matches!(rig.confirm(&p.token), RemoveOutcome::Done { .. }));
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Refused(EXPIRED.into()));
    assert_eq!(rig.sim.pkexec_calls().len(), 1);
}

#[test]
fn a_wrong_or_expired_token_does_nothing_and_is_logged() {
    let mut rig = Rig::new();
    let p = rig.editor();
    assert_eq!(rig.confirm("0123456789abcdef"), RemoveOutcome::Refused(EXPIRED.into()));
    assert_eq!(rig.confirm(""), RemoveOutcome::Refused(EXPIRED.into()));
    // a wrong guess does not spend the real token
    assert!(matches!(rig.confirm(&p.token), RemoveOutcome::Done { .. }));
    rig.rm = Arc::new(Remover::with_life(Duration::from_millis(0)));
    let p = rig.preview("pkg:example-viewer").unwrap();
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Refused(EXPIRED.into()));
    assert_eq!(rig.sim.pkexec_calls().len(), 1);
    assert!(rig.log().matches("Refused").count() >= 3);
}

#[test]
fn a_new_preview_replaces_the_old_plan() {
    let rig = Rig::new();
    let a = rig.editor();
    let b = rig.preview("pkg:example-viewer").unwrap();
    assert_eq!(rig.confirm(&a.token), RemoveOutcome::Refused(EXPIRED.into()));
    assert!(matches!(rig.confirm(&b.token), RemoveOutcome::Done { .. }));
    assert_eq!(rig.sim.pkexec_calls()[0][5..], ["example-viewer"]);
}

#[test]
fn closed_and_refused_password_windows_run_one_command_and_ask_no_more() {
    for (code, want) in [(126, RemoveOutcome::PromptClosed), (127, RemoveOutcome::PasswordNotAccepted)] {
        let rig = Rig::new();
        *rig.sim.pk.lock().unwrap() = (code, String::new());
        let p = rig.editor();
        assert_eq!(rig.confirm(&p.token), want);
        assert_eq!(rig.sim.pkexec_calls().len(), 1, "exactly one prompt");
        assert_eq!(rig.sim.calls().last().unwrap()[0], PKEXEC, "nothing is asked of the system afterwards");
        assert_eq!(rig.gate.busy(), None);
        assert_eq!(rig.rm.removed_names("pkg:example-editor"), None);
        assert!(rig.log().contains("\"ok\":false"));
    }
}

#[test]
fn the_package_managers_lock_file_stops_the_removal_and_spends_the_token() {
    let rig = Rig::new();
    let p = rig.editor();
    std::fs::write(&rig.env.pacman_lock, "").unwrap();
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Refused(PM_BUSY.into()));
    assert!(rig.sim.pkexec_calls().is_empty());
    std::fs::remove_file(&rig.env.pacman_lock).unwrap();
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Refused(EXPIRED.into()), "the token was spent");
    assert!(rig.log().contains("Another install or update"));
}

#[test]
fn a_dangling_lock_link_still_counts_as_a_lock() {
    let rig = Rig::new();
    let p = rig.editor();
    std::os::unix::fs::symlink("/nonexistent", &rig.env.pacman_lock).unwrap();
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Refused(PM_BUSY.into()));
}

#[test]
fn a_package_gone_since_the_preview_means_changed_and_nothing_runs() {
    let rig = Rig::new();
    let p = rig.editor();
    rig.sim.installed.lock().unwrap().remove("example-lib");
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Changed);
    assert!(rig.sim.pkexec_calls().is_empty());
    assert!(rig.log().contains("Something changed"));
}

#[test]
fn an_app_that_started_running_since_the_preview_is_refused_with_fresh_data() {
    let mut rig = Rig::new();
    let p = rig.editor();
    rig.running = vec!["/usr/bin/example-editor".into()];
    let out = rig.confirm(&p.token);
    assert!(matches!(&out, RemoveOutcome::Refused(t) if t.contains(protect::CLOSE_FIRST)), "{out:?}");
    assert!(rig.sim.pkexec_calls().is_empty());
}

#[test]
fn something_that_started_needing_the_app_since_the_preview_is_refused() {
    let rig = Rig::new();
    let p = rig.editor();
    let pk = rig.db().join("example-newcomer-1-1");
    std::fs::create_dir_all(&pk).unwrap();
    std::fs::write(pk.join("desc"), "%NAME%\nexample-newcomer\n\n%VERSION%\n1-1\n\n%VALIDATION%\npgp\n\n%SIZE%\n5\n\n%DEPENDS%\nexample-editor\n\n").unwrap();
    std::fs::write(pk.join("files"), "%FILES%\n").unwrap();
    let out = rig.confirm(&p.token);
    assert!(matches!(&out, RemoveOutcome::Refused(t) if t.contains(protect::NEEDED_BY_OTHERS)), "{out:?}");
    assert!(rig.sim.pkexec_calls().is_empty());
}

#[test]
fn unreadable_records_at_confirm_refuse() {
    let rig = Rig::new();
    let p = rig.editor();
    let junk = rig.db().join("junk-1-1");
    std::fs::create_dir_all(&junk).unwrap();
    std::fs::write(junk.join("desc"), "garbage").unwrap();
    let out = rig.confirm(&p.token);
    assert!(matches!(&out, RemoveOutcome::Refused(t) if t.contains("could not be read")), "{out:?}");
    assert!(rig.sim.pkexec_calls().is_empty());
}

#[test]
fn a_helper_that_became_protected_since_the_preview_is_refused_at_confirm() {
    let mut rig = Rig::new();
    let p = rig.editor();
    rig.env.desktop_programs = vec!["/usr/bin/example-lib-tool".into()];
    // example-lib now owns a program the desktop uses
    let lib_files = rig.db().join("example-lib-1.0-1/files");
    std::fs::write(&lib_files, "%FILES%\nusr/bin/example-lib-tool\n").unwrap();
    let out = rig.confirm(&p.token);
    assert!(matches!(&out, RemoveOutcome::Refused(t) if t.contains("example-lib") && t.contains(protect::DESKTOP_IN_USE)), "{out:?}");
    assert!(rig.sim.pkexec_calls().is_empty());
}

#[test]
fn the_settings_trouble_lock_stops_the_confirm_and_keeps_the_token() {
    let rig = Rig::new();
    let p = rig.editor();
    *rig.trouble.lock().unwrap() = Some("Settings could not be read.".into());
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Refused("Settings could not be read.".into()));
    assert!(rig.sim.pkexec_calls().is_empty());
    *rig.trouble.lock().unwrap() = None;
    assert!(matches!(rig.confirm(&p.token), RemoveOutcome::Done { .. }));
}

#[test]
fn a_failure_that_says_the_plan_no_longer_holds_is_changed_and_other_text_is_cleaned() {
    for text in ["error: target not found: example-lib", ":: removing example-lib breaks dependency 'example-lib' required by x", "error: failed to prepare transaction (could not satisfy dependencies)"] {
        let rig = Rig::new();
        *rig.sim.pk.lock().unwrap() = (1, text.into());
        *rig.sim.pk_removes.lock().unwrap() = Some(vec![]);
        let p = rig.editor();
        assert_eq!(rig.confirm(&p.token), RemoveOutcome::Changed, "{text}");
    }
    let rig = Rig::new();
    let long = format!("error:\u{7} {}\nsecond line\t{}", "x".repeat(200), "y".repeat(300));
    *rig.sim.pk.lock().unwrap() = (1, long);
    let p = rig.editor();
    let RemoveOutcome::Refused(t) = rig.confirm(&p.token) else { panic!("expected refused") };
    assert!(t.chars().count() <= 300 && !t.contains('\u{7}') && !t.contains('\n') && !t.contains('\t'), "{t:?}");
    // Lunaris says first what happened; the tool's own words come after it.
    assert!(t.starts_with("The package manager stopped with an error (code 1). error: xxx"), "{t}");
    // empty error text gets a plain line with the code
    let rig = Rig::new();
    *rig.sim.pk.lock().unwrap() = (3, String::new());
    let p = rig.editor();
    assert!(matches!(rig.confirm(&p.token), RemoveOutcome::Refused(t) if t.contains("code 3")));
}

#[test]
fn only_what_is_really_gone_is_reported_removed() {
    let rig = Rig::new();
    *rig.sim.pk_removes.lock().unwrap() = Some(s(&["example-editor"]));
    let p = rig.editor();
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Done { removed: s(&["example-editor"]), snapshot_note: false });
    // a non-zero exit after part of it went still reports what is gone
    let rig = Rig::new();
    *rig.sim.pk.lock().unwrap() = (1, "a hook failed".into());
    let p = rig.editor();
    // the simulator removes nothing on failure, so it is an ordinary refusal here
    assert!(matches!(rig.confirm(&p.token), RemoveOutcome::Refused(_)));
    // exit 0 but nothing gone: not claimed as done
    let rig = Rig::new();
    *rig.sim.pk_removes.lock().unwrap() = Some(vec![]);
    let p = rig.editor();
    assert!(matches!(rig.confirm(&p.token), RemoveOutcome::Refused(t) if t.contains("still installed")));
    assert_eq!(rig.rm.removed_names("pkg:example-editor"), None, "no leftovers step for an app that stayed");
}

#[test]
fn a_helper_gone_but_not_the_app_does_not_offer_leftovers() {
    let rig = Rig::new();
    *rig.sim.pk_removes.lock().unwrap() = Some(s(&["example-lib"]));
    let p = rig.editor();
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Done { removed: s(&["example-lib"]), snapshot_note: false });
    assert_eq!(rig.rm.removed_names("pkg:example-editor"), None);
}

// ======================================================= Flatpak

fn flatpak_rig() -> Rig {
    let rig = Rig::new();
    *rig.sim.flat_list.lock().unwrap() = "org.example.Viewer\tExample Viewer\t232.8 MB\tsystem\tx86_64\tstable\norg.example.Notes\tExample Notes\t1.2 GB\tuser\tx86_64\tstable".into();
    rig
}

#[test]
fn the_flatpak_ids_must_be_reverse_dns_only() {
    for ok in ["org.example.Viewer", "org.example.App-Extra_2", "a.b"] {
        assert!(valid_flatpak_id(ok), "{ok}");
    }
    for bad in ["", "--user", "-x.y", "a b.c", "org..x", ".org.x", "org.x.", "org", "a;b.c", "a/b.c", "a\nb.c", &format!("a.{}", "b".repeat(200))] {
        assert!(!valid_flatpak_id(bad), "{bad:?}");
    }
}

#[test]
fn the_flatpak_command_is_exact_and_not_elevated() {
    assert_eq!(flatpak_uninstall_argv("org.example.Viewer/x86_64/stable", "system").unwrap(), s(&["flatpak", "uninstall", "--noninteractive", "-y", "--system", "--", "org.example.Viewer/x86_64/stable"]));
    assert_eq!(flatpak_uninstall_argv("org.example.Notes", "user").unwrap(), s(&["flatpak", "uninstall", "--noninteractive", "-y", "--user", "--", "org.example.Notes"]));
    for bad in ["", "systemd", "--system", "both", "System"] {
        assert!(flatpak_uninstall_argv("org.example.Viewer", bad).is_err(), "{bad:?}");
    }
    assert!(flatpak_uninstall_argv("--user", "user").is_err());
    for bad in ["org.example.Viewer/x86_64", "org.example.Viewer//stable", "org.example.Viewer/-x/stable", "org.example.Viewer/x86_64/st able", "org.example.Viewer/x86_64/stable/extra", "/x86_64/stable", "org.example.Viewer/x86_64/../x"] {
        assert!(!valid_flatpak_ref(bad), "{bad}");
        assert!(flatpak_uninstall_argv(bad, "system").is_err(), "{bad}");
    }
}

#[test]
fn more_than_one_installed_version_of_an_app_is_refused() {
    let rig = flatpak_rig();
    *rig.sim.flat_list.lock().unwrap() = "org.example.Viewer\tExample Viewer\t232.8 MB\tsystem\tx86_64\tstable\norg.example.Viewer\tExample Viewer\t200 MB\tsystem\tx86_64\tbeta".into();
    assert_eq!(rig.preview("flatpak:org.example.Viewer").unwrap_err(), MULTI_VERSION);
    // the same id for the system and for the owner counts as more than one too
    *rig.sim.flat_list.lock().unwrap() = "org.example.Viewer\tExample Viewer\t232.8 MB\tsystem\tx86_64\tstable\norg.example.Viewer\tExample Viewer\t200 MB\tuser\tx86_64\tstable".into();
    assert_eq!(rig.preview("flatpak:org.example.Viewer").unwrap_err(), MULTI_VERSION);
    // a second version appearing after the preview: nothing is uninstalled
    let rig = flatpak_rig();
    let p = rig.preview("flatpak:org.example.Viewer").unwrap();
    rig.sim.flat_list.lock().unwrap().push_str("\norg.example.Viewer\tExample Viewer\t200 MB\tsystem\tx86_64\tbeta");
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Refused(MULTI_VERSION.into()));
    assert!(rig.sim.flatpak_uninstalls().is_empty());
}

#[test]
fn a_flatpak_branch_that_changed_since_the_preview_is_changed_not_uninstalled() {
    let rig = flatpak_rig();
    let p = rig.preview("flatpak:org.example.Viewer").unwrap();
    *rig.sim.flat_list.lock().unwrap() = "org.example.Viewer\tExample Viewer\t232.8 MB\tsystem\tx86_64\tbeta".into();
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Changed);
    assert!(rig.sim.flatpak_uninstalls().is_empty());
}

#[test]
fn a_list_without_arch_and_branch_falls_back_to_the_plain_id() {
    let rig = Rig::new();
    *rig.sim.flat_list.lock().unwrap() = "org.example.Viewer\tExample Viewer\t232.8 MB\tsystem".into();
    let p = rig.preview("flatpak:org.example.Viewer").unwrap();
    assert_eq!(p.command_words, "flatpak uninstall --noninteractive -y --system -- org.example.Viewer");
}

// ======================================================= a name that answers with a different name

#[test]
fn a_provides_alias_is_not_an_installed_package_at_preview() {
    let rig = Rig::new();
    // `pacman -Qq -- sh` answers with the package that provides it
    rig.sim.qq_says.lock().unwrap().insert("sh".into(), "bash\n".into());
    rig.sim.print("example-editor", 0, "example-editor\nsh\n", "");
    let e = rig.editor_err();
    assert!(e.contains("sh is not installed"), "{e}");
    assert!(rig.sim.pkexec_calls().is_empty());
}

#[test]
fn a_stored_name_that_now_answers_with_another_name_is_changed_and_nothing_runs() {
    let rig = Rig::new();
    let p = rig.editor();
    rig.sim.qq_says.lock().unwrap().insert("example-lib".into(), "other-package\n".into());
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Changed);
    assert!(rig.sim.pkexec_calls().is_empty());
}

// ======================================================= refusals before the token is used still name the plan

#[test]
fn busy_closing_and_settings_refusals_log_the_planned_names() {
    let rig = Rig::new();
    let p = rig.editor();
    let other = rig.gate.try_begin(crate::gate::CLEANUP).unwrap();
    rig.confirm(&p.token);
    drop(other);
    *rig.trouble.lock().unwrap() = Some("Settings could not be read.".into());
    rig.confirm(&p.token);
    *rig.trouble.lock().unwrap() = None;
    rig.gate.set_closing();
    rig.confirm(&p.token);
    let log = rig.log();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines.iter().all(|l| l.contains("\"target\":\"example-editor example-lib\"") && l.contains("Refused")), "{log}");
    // an unknown token has no plan to name
    let rig = Rig::new();
    rig.confirm("nope");
    assert!(rig.log().contains("(request not found)"));
}

#[test]
fn the_flatpak_preview_shows_the_one_app_and_says_shared_parts_stay() {
    let rig = flatpak_rig();
    let p = rig.preview("flatpak:org.example.Viewer").unwrap();
    assert_eq!((p.kind, names(&p), p.total), (PlanKind::Flatpak, vec!["org.example.Viewer"], 232_800_000));
    assert!(p.notes.iter().any(|n| n.contains("shared parts it used stay installed")));
    assert!(!p.asks_password && p.packages.iter().all(|x| !x.is_helper));
    assert_eq!(p.command_words, "flatpak uninstall --noninteractive -y --system -- org.example.Viewer/x86_64/stable");
    assert!(rig.sim.pkexec_calls().is_empty());
}

#[test]
fn the_flatpak_confirm_runs_as_the_owner_holding_the_gate_with_the_rows_installation() {
    let rig = flatpak_rig();
    let seen: Arc<Mutex<Vec<Option<&'static str>>>> = Arc::default();
    let (g, sn) = (rig.gate.clone(), seen.clone());
    *rig.sim.hook.lock().unwrap() = Some(Box::new(move |_| sn.lock().unwrap().push(g.busy())));
    let p = rig.preview("flatpak:org.example.Notes").unwrap();
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Done { removed: s(&["org.example.Notes"]), snapshot_note: false });
    assert_eq!(rig.sim.flatpak_uninstalls(), [s(&["flatpak", "uninstall", "--noninteractive", "-y", "--user", "--", "org.example.Notes/x86_64/stable"])]);
    assert!(rig.sim.pkexec_calls().is_empty(), "Flatpak is never run through pkexec");
    assert_eq!(*seen.lock().unwrap(), [Some(GATE_LABEL)]);
    assert_eq!(rig.gate.busy(), None);
    assert_eq!(rig.rm.removed_names("flatpak:org.example.Notes"), Some(s(&["org.example.Notes"])));
    assert!(rig.log().contains("(org.example.Notes)\""), "the log names the app and its id: {}", rig.log());
}

#[test]
fn a_flatpak_app_that_vanished_or_started_running_is_not_uninstalled() {
    let rig = flatpak_rig();
    let p = rig.preview("flatpak:org.example.Viewer").unwrap();
    *rig.sim.flat_list.lock().unwrap() = String::new();
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Changed);
    let mut rig = flatpak_rig();
    let p = rig.preview("flatpak:org.example.Viewer").unwrap();
    rig.env.running_flatpaks = vec!["org.example.Viewer".into()];
    assert!(matches!(rig.confirm(&p.token), RemoveOutcome::Refused(t) if t.contains(protect::CLOSE_FIRST)));
    assert!(rig.sim.flatpak_uninstalls().is_empty());
    // a running one cannot even be previewed
    assert!(rig.preview("flatpak:org.example.Viewer").is_err());
}

#[test]
fn a_flatpak_failure_is_a_plain_line_with_no_second_attempt() {
    let rig = flatpak_rig();
    *rig.sim.flat_uninstall.lock().unwrap() = (1, "error: Failed to uninstall: not authorized\u{1b}[0m".into());
    let p = rig.preview("flatpak:org.example.Viewer").unwrap();
    let RemoveOutcome::Refused(t) = rig.confirm(&p.token) else { panic!("refused expected") };
    assert!(t.contains("not authorized") && !t.contains('\u{1b}'), "{t}");
    assert_eq!(rig.sim.flatpak_uninstalls().len(), 1);
    assert_eq!(rig.gate.busy(), None);
    // success reported by Flatpak but the app is still listed: not claimed
    let rig = flatpak_rig();
    *rig.sim.flat_removes.lock().unwrap() = false;
    let p = rig.preview("flatpak:org.example.Viewer").unwrap();
    assert!(matches!(rig.confirm(&p.token), RemoveOutcome::Refused(t) if t.contains("still installed")));
}

// ======================================================= personal launcher

#[test]
fn the_personal_preview_says_only_the_launcher_goes() {
    let rig = Rig::new();
    let p = rig.preview("personal:example-tool.desktop").unwrap();
    assert_eq!((p.kind, names(&p)), (PlanKind::Personal, vec!["example-tool.desktop"]));
    assert_eq!(p.notes, ["Only the launcher entry goes to the trash. The program it points to is not touched."]);
    assert!(!p.asks_password && p.total > 0);
}

#[test]
fn the_personal_confirm_trashes_that_one_file_only() {
    let rig = Rig::new();
    let p = rig.preview("personal:example-tool.desktop").unwrap();
    assert_eq!(rig.confirm(&p.token), RemoveOutcome::Done { removed: s(&["example-tool.desktop"]), snapshot_note: false });
    assert_eq!(*rig.trasher.trashed.borrow(), [rig.env.user_apps.join("example-tool.desktop")]);
    assert!(rig.sim.pkexec_calls().is_empty() && rig.sim.flatpak_uninstalls().is_empty());
    // The program is still installed: no leftovers step for a launcher.
    assert_eq!(rig.rm.removed_names("personal:example-tool.desktop"), None);
}

#[test]
fn a_launcher_replaced_by_a_link_or_a_folder_is_not_moved() {
    for make in [0, 1] {
        let rig = Rig::new();
        let p = rig.preview("personal:example-tool.desktop").unwrap();
        let f = rig.env.user_apps.join("example-tool.desktop");
        std::fs::remove_file(&f).unwrap();
        if make == 0 {
            std::os::unix::fs::symlink("/usr/bin/true", &f).unwrap();
        } else {
            std::fs::create_dir(&f).unwrap();
        }
        let out = rig.confirm(&p.token);
        assert!(matches!(out, RemoveOutcome::Refused(_) | RemoveOutcome::Changed), "{out:?}");
        assert!(rig.trasher.trashed.borrow().is_empty());
    }
}

#[test]
fn a_trash_that_says_no_is_reported() {
    let mut rig = Rig::new();
    rig.trasher = FakeTrasher { fail: true, ..Default::default() };
    let p = rig.preview("personal:example-tool.desktop").unwrap();
    assert!(matches!(rig.confirm(&p.token), RemoveOutcome::Refused(t) if t.contains("trash said no")));
}

#[test]
fn a_running_personal_app_cannot_be_previewed() {
    let mut rig = Rig::new();
    rig.running = vec!["/opt/example/tool".into()];
    assert!(rig.preview("personal:example-tool.desktop").unwrap_err().contains(protect::CLOSE_FIRST));
}

#[test]
fn hostile_launcher_names_never_reach_the_file_system() {
    let app = |id: &str| App {
        id: id.into(),
        name: "x".into(),
        entries: vec![],
        origin: Origin::Personal,
        package: None,
        flatpak_id: None,
        flatpak_install: None,
        size: None,
        last_used: LastUsed::RunningNow,
        known_since: 0,
        basis: String::new(),
        locked: None,
        programs: vec![],
    };
    for bad in ["personal:../evil.desktop", "personal:a/b.desktop", "personal:", "personal:x", "personal:..", "personal:-x.desktop", "pkg:x.desktop"] {
        assert!(personal_file(&app(bad)).is_err(), "{bad}");
    }
    assert_eq!(personal_file(&app("personal:ok.desktop")).unwrap(), "ok.desktop");
}

// ======================================================= wire format

#[test]
fn the_outcomes_carry_a_kind_the_window_can_switch_on() {
    let j = |o: &RemoveOutcome| serde_json::to_value(o).unwrap();
    assert_eq!(j(&RemoveOutcome::PromptClosed), serde_json::json!({"kind": "prompt_closed"}));
    assert_eq!(j(&RemoveOutcome::PasswordNotAccepted), serde_json::json!({"kind": "password_not_accepted"}));
    assert_eq!(j(&RemoveOutcome::Changed), serde_json::json!({"kind": "changed"}));
    assert_eq!(j(&RemoveOutcome::Busy("b".into())), serde_json::json!({"kind": "busy", "t": "b"}));
    assert_eq!(j(&RemoveOutcome::Refused("r".into())), serde_json::json!({"kind": "refused", "t": "r"}));
    assert_eq!(j(&RemoveOutcome::Done { removed: s(&["a"]), snapshot_note: true }), serde_json::json!({"kind": "done", "t": {"removed": ["a"], "snapshot_note": true}}));
}

#[test]
fn the_temp_dir_is_held_for_the_whole_test() {
    let rig = Rig::new();
    assert!(rig.d.path().exists());
}
