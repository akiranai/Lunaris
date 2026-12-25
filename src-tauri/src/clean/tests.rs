use super::*;
use crate::actionlog;
use crate::runner::FakeRunner;
use crate::gate::PromptGate;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn fx(name: &str) -> Vec<u8> {
    fs::read(format!("{}/tests/fixtures/pacman/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

struct Home {
    _d: TempDir,
    p: Paths,
    lock: PathBuf,
}

fn file(p: &Path, n: usize) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, vec![1u8; n]).unwrap();
    // As the desktops make a trash, whatever this PC's own setting for new folders is.
    if let Some(top) = p.ancestors().filter(|d| d.file_name().is_some_and(|n| n == "files" || n == "info")).last().filter(|d| d.to_string_lossy().contains("Trash")) {
        [top, top.parent().unwrap()].iter().for_each(|d| mode(d, 0o755));
    }
}

fn mode(p: &Path, mode: u32) {
    fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
}

fn home() -> Home {
    let d = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(d.path()).unwrap();
    let p = Paths::under(&root);
    file(&root.join(".cache/thumbnails/a.png"), 9000);
    file(&root.join(".cache/yay/pkg/src.tar"), 9000);
    file(&root.join(".cache/pip/http/x"), 5000);
    file(&root.join(".cache/mozilla/firefox/cache2/y"), 5000);
    file(&root.join(".cache/huggingface/hub/model.bin"), 10_000);
    file(&root.join(".local/share/Trash/files/old.txt"), 8000);
    file(&root.join(".local/share/Trash/info/old.txt.trashinfo"), 100);
    for name in ["lib32-barlib", "libfoo-extra", "zzz-old-tool", "gtk2-compat"] {
        record(&p, name, &format!("usr/bin/{name}"));
    }
    let lock = root.join("db.lck");
    Home { _d: d, p, lock }
}

/// A package record in the made-up home folder, as the package manager writes them.
fn record(p: &Paths, name: &str, owns: &str) {
    let dir = p.home.join(format!("package-records/{name}-1-1"));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("desc"), format!("%NAME%\n{name}\n\n%VERSION%\n1-1\n\n%REASON%\n1\n\n%VALIDATION%\npgp\n\n")).unwrap();
    fs::write(dir.join("files"), format!("%FILES%\n{owns}\n")).unwrap();
}

fn fake() -> FakeRunner {
    FakeRunner::new()
        .reply(&["gio", "trash", "--list"], 0, b"trash:///old.txt\t/home/maren/old.txt\n", b"")
        .reply(&["paccache", "-dk2"], 0, &fx("paccache-dk2.txt"), b"")
        .reply(&["paccache", "-duk0"], 0, &fx("paccache-duk0.txt"), b"")
        .reply(&["paccache", "-duk2"], 0, b"==> no candidate packages found for pruning\n", b"")
        .reply(&["pacman", "-Qdtq"], 0, &fx("qdtq.txt"), b"")
        .reply(&["pacman", "-Qi"], 0, &fx("qi.txt"), b"")
        .reply(&["journalctl", "--disk-usage"], 0, b"Archived and active journals take up 45.1M in the file system.\n", b"")
        .reply(&["/usr/bin/pkexec"], 0, b"", b"")
        .reply(&["gio", "trash", "--empty"], 0, b"", b"")
}

fn prev(h: &Home, r: &dyn Runner, running: &[&str], store: &PreviewStore) -> Preview {
    let running: Vec<String> = running.iter().map(|s| s.to_string()).collect();
    preview_with(&h.p, &Config::default(), r, &running, store, &h.lock, &|_| true).unwrap()
}

fn item<'a>(p: &'a Preview, id: &str) -> &'a ItemPreview {
    p.items.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no item {id}"))
}

fn sel(ids: &[&str]) -> Vec<Selection> {
    ids.iter().map(|i| Selection { id: i.to_string(), exclude: vec![] }).collect()
}

fn run(h: &Home, tok: &str, s: &[Selection], store: &PreviewStore, r: &dyn Runner) -> Result<Vec<ItemResult>, String> {
    execute_in(tok, s, store, &h.p, &Config::default(), r, &[], &h.lock)
}

fn pkexec_calls(r: &FakeRunner) -> Vec<Vec<String>> {
    r.calls().into_iter().filter(|c| c[0] == "/usr/bin/pkexec").collect()
}

#[test]
fn only_leftovers_ticked() {
    let h = home();
    let p = prev(&h, &fake(), &[], &PreviewStore::new(PromptGate::new()));
    for i in &p.items {
        assert_eq!(i.ticked_by_default, i.tier == Tier::Leftover, "{}", i.id);
    }
    assert!(item(&p, "thumbnails").ticked_by_default);
    assert!(!item(&p, "pip").ticked_by_default);
    assert_eq!(item(&p, "pip").tier, Tier::Optional);
}

#[test]
fn the_trash_is_never_ticked_and_never_counted_as_safe_to_clear() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let p = prev(&h, &fake(), &[], &store);
    let t = item(&p, "trash");
    assert!(!t.ticked_by_default && t.disabled_reason.is_none(), "it can be chosen, never by default");
    assert_ne!(t.tier, Tier::Leftover, "not under \"Safe to clear. Ticked for you.\"");
    assert!(t.explain.contains("last place") && t.explain.contains("Lunaris moved") && t.explain.contains("for good"), "{}", t.explain);
    // What the Overview and the advice call "safe to clear" is what is ticked, no more.
    let ticked: u64 = p.items.iter().filter(|i| i.ticked_by_default && !i.upper_bound).filter_map(|i| i.size).sum();
    assert_eq!(store.leftovers_counter().load(std::sync::atomic::Ordering::Relaxed), ticked);
    // Emptying the trash gives space back, but takes nothing off that figure.
    file(&h.p.home.join(".local/share/Trash/files/more"), 50_000);
    let p = prev(&h, &fake(), &[], &store);
    let r = run(&h, &p.token, &sel(&["trash", "thumbnails"]), &store, &EmptyingRunner(fake(), h.p.home.join(".local/share/Trash/files"))).unwrap();
    let freed = |id: &str| r.iter().find(|x| x.id == id).unwrap().freed;
    assert!(freed("trash") > 50_000 && freed("thumbnails") > 0, "{r:?}");
    assert_eq!(store.leftovers_counter().load(std::sync::atomic::Ordering::Relaxed), ticked - freed("thumbnails"));
}

/// Really empties the folder it is given when the trash tool is run.
struct EmptyingRunner(FakeRunner, PathBuf);
impl Runner for EmptyingRunner {
    fn run(&self, a: &[String]) -> std::io::Result<crate::runner::Output> {
        if a.last().is_some_and(|x| x == "--empty") {
            fs::remove_dir_all(&self.1)?;
            fs::create_dir(&self.1)?;
        }
        self.0.run(a)
    }
    fn stream(&self, a: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
        self.0.stream(a)
    }
}

#[test]
fn the_trash_is_emptied_before_anything_is_moved_into_it() {
    let (h, _s) = games_home();
    let pr = empty_proc();
    let store = gstore(pr.path(), fake_trash);
    let p = prev(&h, &fake(), &[], &store);
    // Ticked the other way round: a Proton folder that goes to the trash must still be there afterwards.
    let r = run(&h, &p.token, &sel(&["game:proton:200", "thumbnails", "trash"]), &store, &fake()).unwrap();
    assert_eq!(r[0].id, "trash", "{r:?}");
}

#[test]
fn missing_folders_hidden() {
    let h = home();
    let p = prev(&h, &fake(), &[], &PreviewStore::new(PromptGate::new()));
    for gone in ["uv", "pnpm", "npm", "go-build", "spotify", "gpu-shaders", "zen", "brave"] {
        assert!(!p.items.iter().any(|i| i.id == gone), "{gone} should be hidden");
    }
    assert!(p.items.iter().any(|i| i.id == "aur-builds"));
}

#[test]
fn without_a_tool_that_works_the_trash_row_says_what_is_missing() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    // gio is there, but not the part of it that knows the trash (gvfs).
    let r = FakeRunner::new().reply(&["gio", "version"], 0, b"2.80\n", b"").reply(&["gio", "trash", "--list"], 1, b"", b"gio: trash:: Operation not supported\n");
    let p = prev(&h, &r, &[], &store);
    let t = item(&p, "trash");
    let why = t.disabled_reason.as_deref().unwrap();
    assert!(why.contains("gvfs") && why.contains("trash-cli"), "{why}");
    assert!(t.size.unwrap() > 8000 && t.commands.is_empty());
    assert!(run(&h, &p.token, &sel(&["trash"]), &store, &r).is_err(), "it cannot be chosen");
    // The other tool is used when it is there, and told which folder.
    let r = r.reply(&["trash-empty", "--help"], 0, b"usage: trash-empty [--trash-dir TRASH_DIR] [-f]\n", b"");
    let p = prev(&h, &r, &[], &store);
    assert_eq!(item(&p, "trash").commands, [format!("trash-empty -f --trash-dir={}", h.p.home.join(".local/share/Trash").display())]);
    assert!(item(&p, "trash").disabled_reason.is_none());
    // Nothing in the trash and no tool: nothing to say.
    fs::remove_dir_all(h.p.home.join(".local/share/Trash/files")).unwrap();
    fs::remove_dir_all(h.p.home.join(".local/share/Trash/info")).unwrap();
    assert!(!prev(&h, &FakeRunner::new(), &[], &store).items.iter().any(|i| i.id == "trash"));
}

#[test]
fn the_trash_of_another_drive_is_in_the_size_exactly_when_the_tool_empties_it() {
    let h = home();
    let usb = h.p.home.join("usb/.Trash-1000");
    let store = trash_store(usb_trash);
    let home_only = trash_size(&[trash_dir(&h.p)]);
    let p = prev(&h, &fake(), &[], &store);
    assert_eq!((item(&p, "trash").size, item(&p, "trash").details.len(), item(&p, "trash").commands.len()), (Some(home_only), 1, 1));
    file(&usb.join("files/film.mkv"), 300_000);
    file(&usb.join("info/film.mkv.trashinfo"), 100);
    let both = trash_size(&[trash_dir(&h.p), usb.clone()]);
    assert!(both > home_only + 299_000);
    // gio empties every trash at once, for as long as that takes: with something in two of them it is not used.
    for list in ["trash:///old.txt\t/x\n".to_string(), gio_names(&usb.join("files/film.mkv"))] {
        let p = prev(&h, &fake().reply(&["gio", "trash", "--list"], 0, list.as_bytes(), b""), &[], &store);
        let t = item(&p, "trash");
        assert!(t.commands.is_empty() && t.disabled_reason.as_deref().unwrap().contains("trash-cli"), "{t:?}");
        assert_eq!((t.size, t.details.len()), (Some(both), 2));
    }
    // The other tool gets each by its name.
    let r = FakeRunner::new().reply(&["trash-empty", "--help"], 0, b"usage: trash-empty [--trash-dir TRASH_DIR] [-f]\n", b"");
    let p = prev(&h, &r, &[], &store);
    assert_eq!((item(&p, "trash").size, item(&p, "trash").commands.len()), (Some(both), 2));
    assert!(item(&p, "trash").commands[1].ends_with(&format!("--trash-dir={}", usb.display())));
    // Anybody may write on a drive that keeps no owners: its trash stays, is not in the size, and that is said.
    mode(&usb, 0o777);
    let open = trash_store(|p| store::TrashPlaces { no_owners: vec![p.home.join("usb")], ..usb_trash(p) });
    let p = prev(&h, &r, &[], &open);
    let t = item(&p, "trash");
    assert_eq!((t.size, t.commands.len(), t.disabled_reason.as_deref()), (Some(home_only), 1, None));
    assert!(t.explain.ends_with(&format!(" The trash on {} is left as it is, because other people could change what is in it.", h.p.home.join("usb").display())), "{}", t.explain);
}

#[test]
fn protected_rows_have_no_method() {
    let h = home();
    let p = prev(&h, &fake(), &[], &PreviewStore::new(PromptGate::new()));
    let prot: Vec<_> = p.items.iter().filter(|i| i.tier == Tier::Protected).collect();
    assert_eq!(prot.len(), 1, "only existing protected paths");
    assert!(prot[0].label.contains("huggingface"));
    assert!(!prot[0].ticked_by_default && prot[0].commands.is_empty() && prot[0].prompts == 0 && prot[0].details.is_empty());
    assert!(!prot[0].label.starts_with('/'), "no absolute home path shown");
}

#[test]
fn pacman_lock_disables_package_items() {
    let h = home();
    fs::write(&h.lock, "").unwrap();
    let p = prev(&h, &fake(), &[], &PreviewStore::new(PromptGate::new()));
    for id in ["pkg-cache", "orphans"] {
        assert_eq!(item(&p, id).disabled_reason.as_deref(), Some("The package manager is busy right now."));
        assert!(!item(&p, id).ticked_by_default);
    }
    assert!(item(&p, "journal").disabled_reason.is_none());
}

#[test]
fn running_browser_disables_its_cache() {
    let h = home();
    let p = prev(&h, &fake(), &["firefox"], &PreviewStore::new(PromptGate::new()));
    assert_eq!(item(&p, "firefox").disabled_reason.as_deref(), Some("Close Firefox first."));
    assert!(item(&p, "pip").disabled_reason.is_none());
}

#[test]
fn orphans_parsed_with_sizes() {
    let h = home();
    let p = prev(&h, &fake(), &[], &PreviewStore::new(PromptGate::new()));
    let o = item(&p, "orphans");
    let names: Vec<_> = o.details.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["lib32-barlib", "libfoo-extra", "zzz-old-tool", "gtk2-compat"], "largest first");
    assert_eq!(o.details[0].size, (1.25 * 1073741824.0) as u64);
    assert_eq!(o.size, Some(o.details.iter().map(|d| d.size).sum()));
    assert_eq!(o.commands, ["/usr/bin/pkexec /usr/bin/pacman -R --noconfirm -- lib32-barlib libfoo-extra zzz-old-tool gtk2-compat"]);
}

// ---- packages nothing needs: the Apps page's rules, looked at twice ----

#[test]
fn unneeded_packages_are_the_owners_choice_never_ticked() {
    let h = home();
    let p = prev(&h, &fake(), &[], &PreviewStore::new(PromptGate::new()));
    let o = item(&p, "orphans");
    assert!(!o.ticked_by_default && o.disabled_reason.is_none() && o.tier == Tier::Choice);
    assert!(o.explain.contains("developer tools"), "says that they may still be in use: {}", o.explain);
    assert!(o.kept.is_empty());
}

/// zzz-old-tool runs right now, gtk2-compat is a part of the running desktop.
fn busy_packages(p: &Paths) -> (crate::apps::Env, Vec<PathBuf>) {
    let (mut env, _) = store::test_packages(p);
    env.desktop_programs = vec!["/usr/bin/gtk2-compat".into()];
    env.self_exe = Some("/usr/bin/lunaris-by-another-name".into());
    (env, vec!["/usr/bin/zzz-old-tool".into(), "/usr/bin/lunaris-by-another-name".into()])
}

#[test]
fn a_package_the_apps_page_would_lock_is_kept_and_says_why() {
    use crate::apps::protect;
    let h = home();
    let listed = b"libfoo-extra\nzzz-old-tool\nlib32-barlib\ngtk2-compat\nsof-firmware\nlunaris-git\nno-record\n";
    record(&h.p, "sof-firmware", "usr/lib/firmware/sof");
    record(&h.p, "lunaris-git", "usr/bin/lunaris-by-another-name");
    record(&h.p, "needs-it", "usr/bin/needs-it");
    let desc = h.p.home.join("package-records/needs-it-1-1/desc");
    fs::write(&desc, fs::read_to_string(&desc).unwrap() + "%DEPENDS%\nlib32-barlib>=1\n\n").unwrap();
    let r = fake().reply(&["pacman", "-Qdtq"], 0, listed, b"");
    let store = PreviewStore::new(PromptGate::new()).with_hooks(store::Hooks { packages: busy_packages, ..Default::default() });
    let p = prev(&h, &r, &[], &store);
    let o = item(&p, "orphans");
    assert_eq!(o.details.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["libfoo-extra"]);
    let kept: Vec<(&str, &str)> = o.kept.iter().map(|k| (k.name.as_str(), k.reason.as_str())).collect();
    assert_eq!(
        kept,
        [
            ("zzz-old-tool", protect::CLOSE_FIRST),
            ("lib32-barlib", protect::NEEDED_BY_OTHERS),
            ("gtk2-compat", protect::DESKTOP_IN_USE),
            ("sof-firmware", protect::SYSTEM_NEEDS),
            ("lunaris-git", protect::LUNARIS_ITSELF),
            ("no-record", "Lunaris could not find its record"),
        ]
    );
    assert_eq!(o.commands, ["/usr/bin/pkexec /usr/bin/pacman -R --noconfirm -- libfoo-extra"]);
    assert_eq!(o.size, Some(o.details[0].size), "what stays is not counted");
    run(&h, &p.token, &sel(&["orphans"]), &store, &r).unwrap();
    assert_eq!(pkexec_calls(&r), vec![elevate::pacman_remove_exact(&["libfoo-extra".to_string()]).unwrap()]);
}

#[test]
fn a_list_where_everything_is_kept_offers_nothing() {
    let h = home();
    let r = fake().reply(&["pacman", "-Qdtq"], 0, b"gtk2-compat\n", b"");
    let store = PreviewStore::new(PromptGate::new()).with_hooks(store::Hooks { packages: busy_packages, ..Default::default() });
    let p = prev(&h, &r, &[], &store);
    let o = item(&p, "orphans");
    assert!(o.disabled_reason.is_some() && o.details.is_empty() && o.kept.len() == 1 && o.commands.is_empty(), "{o:?}");
}

#[test]
fn records_that_cannot_be_read_switch_the_package_row_off() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let good = prev(&h, &r, &[], &store);
    fs::write(h.p.home.join("package-records/zzz-old-tool-1-1/desc"), "%NAME%\nzzz-old").unwrap();
    let p = prev(&h, &r, &[], &store);
    assert!(item(&p, "orphans").disabled_reason.as_deref().unwrap().contains("could not be read"));
    // And when they became unreadable after the list was shown, nothing goes.
    let res = run(&h, &good.token, &sel(&["orphans"]), &store, &r).unwrap();
    assert!(res[0].skipped && res[0].message.contains("could not be read"), "{res:?}");
    fs::remove_dir_all(h.p.home.join("package-records")).unwrap();
    assert!(item(&prev(&h, &r, &[], &store), "orphans").disabled_reason.is_some(), "no records at all");
    assert!(pkexec_calls(&r).is_empty());
}

#[test]
fn at_confirm_only_what_is_on_both_lists_goes_and_the_rest_is_named() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let p = prev(&h, &fake(), &[], &store);
    // Since then something came to need libfoo-extra, and another package turned up that nobody agreed to.
    record(&h.p, "newcomer", "usr/bin/newcomer");
    let later = fake().reply(&["pacman", "-Qdtq"], 0, b"zzz-old-tool\nlib32-barlib\ngtk2-compat\nnewcomer\n", b"");
    let s = vec![Selection { id: "orphans".into(), exclude: vec!["gtk2-compat".into()] }];
    let res = run(&h, &p.token, &s, &store, &later).unwrap();
    assert_eq!(pkexec_calls(&later), vec![elevate::pacman_remove_exact(&["lib32-barlib".to_string(), "zzz-old-tool".to_string()]).unwrap()]);
    assert!(res[0].ok && res[0].message.contains("Left alone: libfoo-extra") && !res[0].message.contains("newcomer"), "{}", res[0].message);
    let sizes = |names: &[&str]| item(&p, "orphans").details.iter().filter(|d| names.contains(&d.name.as_str())).map(|d| d.size).sum::<u64>();
    assert_eq!(res[0].freed, sizes(&["lib32-barlib", "zzz-old-tool"]), "what stayed is not counted as freed");
}

#[test]
fn at_confirm_a_package_that_runs_by_then_is_left_and_an_unreadable_list_stops_everything() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let p = prev(&h, &fake(), &[], &store);
    let store = store.with_hooks(store::Hooks { packages: busy_packages, ..Default::default() });
    let r = fake();
    let res = run(&h, &p.token, &sel(&["orphans"]), &store, &r).unwrap();
    assert_eq!(pkexec_calls(&r), vec![elevate::pacman_remove_exact(&["lib32-barlib".to_string(), "libfoo-extra".to_string()]).unwrap()]);
    assert!(res[0].message.contains("zzz-old-tool (Close it first)"), "{}", res[0].message);
    // The package manager does not answer, or nothing of the list is left: no password window at all.
    for (status, text) in [(255, &b""[..]), (1, &b""[..]), (0, &b"zzz-old-tool\n"[..])] {
        let r = fake().reply(&["pacman", "-Qdtq"], status, text, b"");
        let p = prev(&h, &fake(), &[], &store);
        let res = run(&h, &p.token, &sel(&["orphans"]), &store, &r).unwrap();
        assert!(res[0].skipped && !res[0].ok && res[0].freed == 0, "{res:?}");
        assert!(pkexec_calls(&r).is_empty(), "{status}");
    }
}

#[test]
fn more_packages_than_one_removal_carries_asks_to_untick_some() {
    let h = home();
    let names: Vec<String> = (0..=elevate::MAX_REMOVE_NAMES).map(|i| format!("p{i}")).collect();
    names.iter().for_each(|n| record(&h.p, n, &format!("usr/bin/{n}")));
    let r = fake().reply(&["pacman", "-Qdtq"], 0, names.join("\n").as_bytes(), b"");
    let store = PreviewStore::new(PromptGate::new());
    let p = prev(&h, &r, &[], &store);
    assert_eq!(item(&p, "orphans").details.len(), names.len());
    let all = describe(&p.token, &sel(&["orphans"]), &store).unwrap_err();
    assert!(all.contains("Untick some"), "{all}");
    let one_less = vec![Selection { id: "orphans".into(), exclude: vec!["p7".into()] }];
    assert!(describe(&p.token, &one_less, &store).is_ok());
}

#[test]
fn pkg_cache_size_from_both_dry_runs_or_unknown() {
    let h = home();
    let p = prev(&h, &fake(), &[], &PreviewStore::new(PromptGate::new()));
    let expect = (312.57 * 1048576.0_f64).round() as u64 + (85.2 * 1048576.0_f64).round() as u64;
    assert_eq!(item(&p, "pkg-cache").size, Some(expect));
    let bad = fake().reply(&["paccache", "-duk0"], 0, b"garbage", b"");
    let p = prev(&h, &bad, &[], &PreviewStore::new(PromptGate::new()));
    let i = item(&p, "pkg-cache");
    assert_eq!(i.size, None, "unknown, not hidden and not guessed");
    assert!(i.disabled_reason.is_none());
}

#[test]
fn an_old_version_of_a_program_that_is_gone_is_counted_once() {
    let h = home();
    let dry = |n: u64, mib: &str| format!("==> finished dry run: {n} candidates (disk space saved: {mib} MiB)\n").into_bytes();
    let r = fake().reply(&["paccache", "-dk2"], 0, &dry(5, "3.5"), b"").reply(&["paccache", "-duk0"], 0, &dry(4, "2.25"), b"").reply(&["paccache", "-duk2"], 0, &dry(2, "1.5"), b"");
    let p = prev(&h, &r, &[], &PreviewStore::new(PromptGate::new()));
    let i = item(&p, "pkg-cache");
    assert_eq!(i.size, Some((4.25 * 1048576.0) as u64));
    let rows: Vec<(&str, u64)> = i.details.iter().map(|d| (d.name.as_str(), d.size)).collect();
    assert_eq!(rows, [("Older versions of installed programs (3 files)", 2 << 20), ("Programs that are no longer installed (4 files)", (2.25 * 1048576.0) as u64)]);
    // What is on both lists cannot be told: no guess.
    let r = r.reply(&["paccache", "-duk2"], 1, b"", b"error");
    let p = prev(&h, &r, &[], &PreviewStore::new(PromptGate::new()));
    assert_eq!((item(&p, "pkg-cache").size, item(&p, "pkg-cache").disabled_reason.as_deref()), (None, None));
}

fn shelf_on(at: &str) -> held::Kept {
    use std::os::unix::fs::MetadataExt;
    held::Kept { dev: fs::metadata(at).unwrap().dev(), shelf: "/nowhere/.snapshots".into(), newest_s: None }
}

fn log_lines(h: &Home) -> Vec<actionlog::ActionEntry> {
    fs::read_to_string(actionlog::log_path(&h.p)).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

#[test]
fn what_snapshots_may_still_hold_is_removed_but_not_called_freed() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new()).with_hooks(store::Hooks { snapshots: |_, _| Some(vec![shelf_on(&std::env::temp_dir().to_string_lossy())]), ..Default::default() });
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    assert_eq!((item(&p, "thumbnails").held, item(&p, "trash").held), (Held::May, Held::May));
    let before = store.leftovers_counter().load(std::sync::atomic::Ordering::Relaxed);
    let res = run(&h, &p.token, &sel(&["thumbnails"]), &store, &r).unwrap();
    assert_eq!((res[0].ok, res[0].freed > 0, res[0].held), (true, true, Held::May));
    assert_eq!(res[0].message, "Your snapshots may still hold it; if so, the space comes back as they are deleted.");
    let e = &log_lines(&h)[0];
    assert_eq!((e.freed_bytes, e.message.clone()), (0, format!("Removed {}. {}", crate::size::bytes(res[0].freed), res[0].message)));
    // The leftovers themselves are gone, whoever holds their space.
    assert_eq!(store.leftovers_counter().load(std::sync::atomic::Ordering::Relaxed), before - res[0].freed);
}

#[test]
fn a_folder_that_is_not_in_the_snapshots_comes_back_at_once() {
    let h = home();
    // Another subvolume has a device number of its own; and one without any snapshot holds nothing.
    let empty = h.p.home.join("no-snapshots");
    fs::write(&empty, "").unwrap();
    let mut elsewhere = shelf_on(&std::env::temp_dir().to_string_lossy());
    let act = store::Act::Contents { roots: vec![h.p.home.join(".cache/thumbnails")] };
    assert_eq!(held::held(&act, None, Some(std::slice::from_ref(&elsewhere))), Held::May);
    elsewhere.shelf = empty;
    assert_eq!(held::held(&act, None, Some(std::slice::from_ref(&elsewhere))), Held::No);
    elsewhere.shelf = "/nowhere/.snapshots".into();
    elsewhere.dev += 1;
    assert_eq!(held::held(&act, None, Some(&[elsewhere])), Held::No);
    assert_eq!(held::held(&act, None, Some(&[])), Held::No);
    // Not installed, or nothing there.
    for r in [FakeRunner::new(), FakeRunner::new().reply(&["snapper"], 0, br#"{"configs":[{"config":"root","subvolume":"/nowhere/at/all"}]}"#, b"")] {
        assert!(held::kept(&r, None).is_some_and(|k| k.is_empty()));
    }
}

#[test]
fn a_snapshot_tool_that_does_not_answer_is_not_known_to_hold_nothing() {
    assert!(held::kept(&crate::runner::Stuck, None).is_none(), "it took too long");
    for r in [FakeRunner::new().reply(&["snapper"], 0, b"garbage", b""), FakeRunner::new().reply(&["snapper"], 1, b"", b"no access")] {
        assert!(held::kept(&r, None).is_none());
    }
    let h = home();
    let act = store::Act::Contents { roots: vec![h.p.home.join(".cache/thumbnails")] };
    assert_eq!((held::not_known(&act, |_| true), held::not_known(&act, |_| false)), (Held::Unknown, Held::No), "only btrfs has snapshots");
    assert!(held::sentence(Held::Unknown).starts_with("Not known"));
    // The size of the log is not known either, and nothing waits for it for ever.
    assert_eq!(super::exec::journal_bytes(&crate::runner::Stuck), None);
}

#[test]
fn packages_older_than_the_newest_snapshot_are_known_to_be_in_it() {
    let h = home();
    let names: Vec<String> = ["libfoo-extra", "gtk2-compat"].map(String::from).into();
    let db = h.p.home.join("package-records");
    assert_eq!(held::installed_last(&db, &names), None, "a record without a date");
    for (n, at) in [("libfoo-extra", 100), ("gtk2-compat", 300)] {
        fs::write(db.join(format!("{n}-1-1/desc")), format!("%NAME%\n{n}\n\n%INSTALLDATE%\n{at}\n\n")).unwrap();
    }
    assert_eq!(held::installed_last(&db, &names), Some(300));
    assert_eq!(held::installed_last(&db, &["not-there".to_string()]), None);
    let act = store::Act::Orphans { names: vec![] };
    let shelf = |newest_s| [held::Kept { newest_s, ..shelf_on("/usr") }];
    assert_eq!(held::held(&act, Some(300), Some(&shelf(Some(301)))), Held::Yes);
    assert_eq!(held::held(&act, Some(300), Some(&shelf(Some(300)))), Held::May);
    assert_eq!(held::held(&act, Some(300), Some(&shelf(None))), Held::May);
    assert_eq!(held::held(&act, None, Some(&shelf(Some(301)))), Held::May);
}

#[test]
fn only_a_fresh_list_of_snapshots_counts_as_known() {
    let snap = |number, time_s| crate::snapshots::Snap { number, kind: crate::snapshots::SnapKind::Hourly, time_s, description: String::new(), pair: None, kept: false, locked: false, used_bytes: None };
    let l = crate::snapshots::Listing { config: "root".into(), configs: vec![], loaded_at: 1000, out_of_date: false, in_use_known: true, snaps: vec![snap(0, Some(999)), snap(4, Some(500)), snap(3, Some(700))] };
    assert_eq!(known_snapshots(Some(&l), 1500), Some(KnownSnapshots { config: "root".into(), newest_s: 700 }));
    assert_eq!(known_snapshots(Some(&l), 1000 + 3600), None);
    assert_eq!(known_snapshots(Some(&crate::snapshots::Listing { out_of_date: true, ..l.clone() }), 1500), None);
    assert_eq!(known_snapshots(Some(&crate::snapshots::Listing { snaps: vec![snap(0, Some(999))], ..l }), 1500), None);
    assert_eq!(known_snapshots(None, 1500), None);
}

#[test]
fn prompt_count_is_four_when_all_system_items_selected() {
    let h = home();
    let p = prev(&h, &fake(), &[], &PreviewStore::new(PromptGate::new()));
    let n: u8 = ["pkg-cache", "orphans", "journal"].iter().map(|i| item(&p, i).prompts).sum();
    assert_eq!(n, 4);
    assert_eq!(item(&p, "thumbnails").prompts + item(&p, "trash").prompts + item(&p, "aur-builds").prompts, 0);
    assert_eq!(item(&p, "pkg-cache").commands, ["/usr/bin/pkexec /usr/bin/paccache -rk2", "/usr/bin/pkexec /usr/bin/paccache -ruk0"]);
}

#[test]
fn execute_runs_exact_argv_in_order() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    // Ticked in the "wrong" order on purpose.
    let res = run(&h, &p.token, &sel(&["journal", "orphans", "pkg-cache"]), &store, &r).unwrap();
    let names = ["lib32-barlib", "libfoo-extra", "zzz-old-tool", "gtk2-compat"].map(String::from);
    assert_eq!(pkexec_calls(&r), vec![elevate::paccache_keep2(), elevate::paccache_uninstalled(), elevate::pacman_remove_exact(&names).unwrap(), elevate::vacuum_journal()]);
    assert_eq!(res.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["pkg-cache", "orphans", "journal"]);
    assert!(res.iter().all(|x| x.ok && !x.skipped), "{res:?}");
}

#[test]
fn execute_excludes_unticked_orphans() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    let s = vec![Selection { id: "orphans".into(), exclude: vec!["libfoo-extra".into(), "gtk2-compat".into()] }];
    let d = describe(&p.token, &s, &store).unwrap();
    run(&h, &p.token, &s, &store, &r).unwrap();
    let want = elevate::pacman_remove_exact(&["lib32-barlib".to_string(), "zzz-old-tool".to_string()]).unwrap();
    assert_eq!(pkexec_calls(&r), vec![want.clone()]);
    assert_eq!(d[0].commands, [want.join(" ")], "the dialog shows what will run");
    assert_eq!(d[0].prompts, 1);
}

#[test]
fn all_orphans_unticked_runs_nothing() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    let all: Vec<String> = item(&p, "orphans").details.iter().map(|d| d.name.clone()).collect();
    let res = run(&h, &p.token, &[Selection { id: "orphans".into(), exclude: all }], &store, &r).unwrap();
    assert!(pkexec_calls(&r).is_empty());
    assert!(res[0].skipped && !res[0].ok);
}

#[test]
fn orphan_name_not_in_preview_rejects_everything_before_anything_runs() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    let s = vec![
        Selection { id: "thumbnails".into(), exclude: vec![] },
        Selection { id: "orphans".into(), exclude: vec!["--force".into()] },
    ];
    assert!(run(&h, &p.token, &s, &store, &r).is_err());
    assert!(h.p.home.join(".cache/thumbnails/a.png").exists(), "nothing ran");
    assert!(pkexec_calls(&r).is_empty());
}

#[test]
fn cancelled_prompt_skips_and_continues() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake().reply(&["/usr/bin/pkexec", "/usr/bin/paccache", "-rk2"], 126, b"", b"").reply(&["/usr/bin/pkexec", "/usr/bin/pacman"], 127, b"", b"");
    let p = prev(&h, &r, &[], &store);
    let res = run(&h, &p.token, &sel(&["pkg-cache", "orphans", "journal"]), &store, &r).unwrap();
    let names = ["lib32-barlib", "libfoo-extra", "zzz-old-tool", "gtk2-compat"].map(String::from);
    assert_eq!(
        pkexec_calls(&r),
        vec![elevate::paccache_keep2(), elevate::pacman_remove_exact(&names).unwrap()],
        "no second prompt for the item whose first prompt was closed, and none after a refused password"
    );
    let pk = res.iter().find(|x| x.id == "pkg-cache").unwrap();
    assert!(pk.skipped && !pk.ok && pk.message.contains("closed"), "{pk:?}");
    let or = res.iter().find(|x| x.id == "orphans").unwrap();
    assert!(or.skipped && !or.ok && or.message.contains("password was not accepted"));
    let jn = res.iter().find(|x| x.id == "journal").unwrap();
    assert!(jn.skipped && !jn.ok && jn.message.contains("password was not accepted"), "{jn:?}");
}

#[test]
fn refused_password_skips_every_later_elevated_item_but_not_plain_ones() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake().reply(&["/usr/bin/pkexec", "/usr/bin/paccache"], 127, b"", b"");
    let p = prev(&h, &r, &[], &store);
    let res = run(&h, &p.token, &sel(&["thumbnails", "pkg-cache", "orphans", "journal"]), &store, &r).unwrap();
    assert_eq!(pkexec_calls(&r), vec![elevate::paccache_keep2()], "exactly one prompt in this run");
    for id in ["pkg-cache", "orphans", "journal"] {
        let x = res.iter().find(|x| x.id == id).unwrap();
        assert!(x.skipped && !x.ok && x.message.contains("password was not accepted"), "{x:?}");
    }
    assert!(res.iter().find(|x| x.id == "thumbnails").unwrap().ok);
    assert!(!h.p.home.join(".cache/thumbnails/a.png").exists());
}

#[test]
fn closing_the_password_window_still_lets_the_next_item_ask() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake().reply(&["/usr/bin/pkexec", "/usr/bin/paccache", "-rk2"], 126, b"", b"");
    let p = prev(&h, &r, &[], &store);
    let res = run(&h, &p.token, &sel(&["pkg-cache", "journal"]), &store, &r).unwrap();
    assert_eq!(pkexec_calls(&r), vec![elevate::paccache_keep2(), elevate::vacuum_journal()]);
    assert!(res.iter().find(|x| x.id == "journal").unwrap().ok);
}

#[test]
fn a_run_refused_because_something_else_is_busy_keeps_the_preview() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    let guard = store.begin().unwrap(); // another clean run is going
    assert!(run(&h, &p.token, &sel(&["thumbnails"]), &store, &r).is_err());
    assert!(store.peek(&p.token).is_some(), "the owner's preview was not used up");
    drop(guard);
    assert!(run(&h, &p.token, &sel(&["thumbnails"]), &store, &r).is_ok());
}

#[test]
fn elevated_commands_write_to_files_not_pipes() {
    // The fake runner records through `run_to_files`' default, so check the real path is the one used:
    // every pkexec call must have gone through run_to_files (the trait's only other route is `run`).
    struct Spy(std::sync::Mutex<Vec<(String, bool)>>);
    impl Runner for Spy {
        fn run(&self, a: &[String]) -> std::io::Result<crate::runner::Output> {
            self.0.lock().unwrap().push((a[0].clone(), false));
            Ok(crate::runner::Output { status: 0, stdout: if a[0] == "pacman" { fx("qdtq.txt") } else { vec![] }, stderr: vec![] })
        }
        fn run_to_files(&self, a: &[String], _: &Path) -> std::io::Result<crate::runner::Output> {
            self.0.lock().unwrap().push((a[0].clone(), true));
            Ok(crate::runner::Output { status: 0, stdout: vec![], stderr: vec![] })
        }
        fn stream(&self, _: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
            Err(std::io::Error::other("no"))
        }
    }
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let first = fake();
    let p = prev(&h, &first, &[], &store);
    let spy = Spy(Default::default());
    run(&h, &p.token, &sel(&["pkg-cache", "orphans", "journal"]), &store, &spy).unwrap();
    let calls = spy.0.lock().unwrap().clone();
    let pk: Vec<_> = calls.iter().filter(|c| c.0 == "/usr/bin/pkexec").collect();
    assert_eq!(pk.len(), 4);
    assert!(pk.iter().all(|c| c.1), "{calls:?}");
}

#[test]
fn second_pkg_cache_step_cancelled_keeps_the_first_result() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake().reply(&["/usr/bin/pkexec", "/usr/bin/paccache", "-ruk0"], 126, b"", b"");
    let p = prev(&h, &r, &[], &store);
    let res = run(&h, &p.token, &sel(&["pkg-cache"]), &store, &r).unwrap();
    assert_eq!(pkexec_calls(&r).len(), 2);
    assert!(res[0].skipped && res[0].message.contains("other part finished"));
}

#[test]
fn a_failed_command_is_reported_not_skipped() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake().reply(&["/usr/bin/pkexec", "/usr/bin/journalctl"], 1, b"", b"boom\nsecond line");
    let p = prev(&h, &r, &[], &store);
    let res = run(&h, &p.token, &sel(&["journal"]), &store, &r).unwrap();
    assert!(!res[0].ok && !res[0].skipped);
    assert!(res[0].message.contains("boom") && !res[0].message.contains("second line"));
}

#[test]
fn unknown_token_rejected() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    assert!(run(&h, "nope", &sel(&["thumbnails"]), &store, &fake()).is_err());
}

#[test]
fn token_single_use() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    assert!(run(&h, &p.token, &sel(&["thumbnails"]), &store, &r).is_ok());
    assert!(run(&h, &p.token, &sel(&["thumbnails"]), &store, &r).is_err());
    // Even a refused request spends the token.
    let p = prev(&h, &r, &[], &store);
    assert!(run(&h, &p.token, &sel(&["nonsense"]), &store, &r).is_err());
    assert!(run(&h, &p.token, &sel(&["thumbnails"]), &store, &r).is_err());
}

#[test]
fn id_not_in_preview_rejected() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    // `uv` is a real catalog id but its folder did not exist at preview time.
    assert!(run(&h, &p.token, &sel(&["uv"]), &store, &r).is_err());
    let p = prev(&h, &r, &[], &store);
    assert!(run(&h, &p.token, &sel(&["thumbnails", "thumbnails"]), &store, &r).is_err(), "twice");
}

#[test]
fn protected_id_rejected_and_ai_model_caches_cannot_be_removed_any_way() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let model = h.p.home.join(".cache/huggingface/hub/model.bin");
    for path in [".cache/huggingface", ".cache/whisper", ".cache/torch", ".ollama", ".cache/lm-studio", ".lmstudio"] {
        file(&h.p.home.join(path).join("m.bin"), 10);
    }
    // 1. The row id of a protected path.
    let p = prev(&h, &r, &[], &store);
    let prot_id = p.items.iter().find(|i| i.tier == Tier::Protected).unwrap().id.clone();
    assert!(run(&h, &p.token, &sel(&[&prot_id]), &store, &r).is_err());
    // 2. Ids that would name them in the catalog.
    for id in ["huggingface", "whisper", "torch", "ollama", "lm-studio", "lmstudio", ".cache/huggingface"] {
        let p = prev(&h, &r, &[], &store);
        assert!(run(&h, &p.token, &sel(&[id]), &store, &r).is_err(), "{id}");
    }
    // 3. An owner addition also takes a catalog entry out of reach.
    let mut cfg = Config::default();
    cfg.protected_paths.push(h.p.home.join(".cache/pip"));
    let p = preview_in(&h.p, &cfg, &r, &[], &store, &h.lock).unwrap();
    assert!(!p.items.iter().any(|i| i.id == "pip" && i.tier != Tier::Protected));
    assert!(execute_in(&p.token, &sel(&["pip"]), &store, &h.p, &cfg, &r, &[], &h.lock).is_err());
    // 4. Even a stored item that (wrongly) points at a model folder or at the cache folder
    //    is stopped by the root check, one root at a time, and nothing inside is touched.
    let cache = h.p.home.join(".cache");
    let models = [".cache/huggingface", ".cache/huggingface/hub", ".cache/whisper", ".cache/torch", ".ollama", ".cache/lm-studio", ".lmstudio"];
    for root in [cache.clone()].into_iter().chain(models.iter().map(|m| h.p.home.join(m))) {
        let evil = vec![Stored { id: "evil".into(), label: "evil".into(), tier: Tier::Optional, disabled: None, busy: &[], installed_last: None, act: store::Act::Contents { roots: vec![root.clone()] } }];
        let tok = store.put(evil).unwrap();
        let res = run(&h, &tok, &sel(&["evil"]), &store, &r).unwrap();
        assert!(!res[0].ok && !res[0].skipped, "{root:?}: {res:?}");
        let want = if root.starts_with(&cache) { guard::GuardError::Protected } else { guard::GuardError::OutsideRoot };
        assert_eq!(res[0].message, want.plain(), "{root:?} must be stopped by the root check itself, not merely fail halfway");
        assert_eq!(res[0].freed, 0);
    }
    assert!(model.exists());
    for path in [".cache/huggingface", ".cache/whisper", ".cache/torch", ".ollama", ".cache/lm-studio", ".lmstudio"] {
        assert!(h.p.home.join(path).join("m.bin").exists(), "{path}");
    }
    assert!(h.p.home.join(".cache/thumbnails/a.png").exists(), "a refused item removes nothing at all");
}

#[test]
fn remove_contents_items_really_free_space_and_keep_folders() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    let before = item(&p, "thumbnails").size.unwrap();
    assert!(before >= 8192);
    let res = run(&h, &p.token, &sel(&["thumbnails", "aur-builds"]), &store, &r).unwrap();
    assert!(res.iter().all(|x| x.ok && x.freed > 0), "{res:?}");
    assert!(h.p.home.join(".cache/thumbnails").is_dir());
    assert!(h.p.home.join(".cache/yay").is_dir());
    assert_eq!(fs::read_dir(h.p.home.join(".cache/thumbnails")).unwrap().count(), 0);
    assert!(h.p.home.join(".cache/pip/http/x").exists(), "unticked stays");
}

#[test]
fn trash_runs_the_stored_tool_and_says_so_in_the_commands() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    assert_eq!(item(&p, "trash").commands, ["gio trash --empty"]);
    let d = describe(&p.token, &sel(&["trash"]), &store).unwrap();
    assert_eq!((d[0].commands.clone(), d[0].prompts), (vec!["gio trash --empty".to_string()], 0));
    let shown = item(&p, "trash").size.unwrap();
    let r = EmptyingRunner(r, h.p.home.join(".local/share/Trash/files"));
    let res = run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap();
    let info = guard::measure(&h.p.home.join(".local/share/Trash/info")).total;
    assert!(res[0].ok && res[0].freed == shown - info, "what was shown is what went: {res:?}");
    assert!(r.0.calls().contains(&vec!["gio".to_string(), "trash".to_string(), "--empty".to_string()]));
}

#[test]
fn a_trash_tool_that_says_done_and_leaves_things_is_not_believed() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    let res = run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap();
    assert!(!res[0].ok && res[0].freed == 0, "{res:?}");
    assert_eq!(res[0].message, "1 thing could not be removed and is still in the trash.");
}

#[test]
fn execute_rechecks_lock_and_running_browser() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    fs::write(&h.lock, "").unwrap();
    let running = vec!["firefox".to_string()];
    let res = execute_in(&p.token, &sel(&["pkg-cache", "orphans", "firefox", "journal"]), &store, &h.p, &Config::default(), &r, &running, &h.lock).unwrap();
    let by = |id: &str| res.iter().find(|x| x.id == id).unwrap();
    assert!(by("pkg-cache").skipped && by("orphans").skipped && by("firefox").skipped);
    assert_eq!(by("firefox").message, "Close Firefox first.");
    assert!(by("journal").ok, "other items still run");
    assert_eq!(pkexec_calls(&r), vec![elevate::vacuum_journal()]);
    assert!(h.p.home.join(".cache/mozilla/firefox/cache2/y").exists());
}

#[test]
fn execute_refuses_while_another_run_or_password_prompt_is_in_flight() {
    let h = home();
    let gate = PromptGate::new();
    let store = PreviewStore::new(gate.clone());
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    let other_run = store.begin().unwrap(); // another clean run is going
    assert!(run(&h, &p.token, &sel(&["thumbnails"]), &store, &r).unwrap_err().contains("already running"));
    drop(other_run);
    let scan = gate.try_begin(crate::gate::SCAN).unwrap(); // the whole-drive scan holds the prompt
    assert!(run(&h, &p.token, &sel(&["thumbnails"]), &store, &r).unwrap_err().contains("whole-drive scan is running"));
    assert_eq!(gate.busy(), Some(crate::gate::SCAN), "a refusal does not touch the holder");
    // Busy is checked before the token is used: the same preview still works afterwards.
    drop(scan);
    assert!(run(&h, &p.token, &sel(&["thumbnails"]), &store, &r).is_ok());
    assert_eq!(gate.busy(), None, "and the gate is released after a run");
}

#[test]
fn results_written_to_action_log() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake().reply(&["/usr/bin/pkexec", "/usr/bin/journalctl"], 126, b"", b"");
    let p = prev(&h, &r, &[], &store);
    run(&h, &p.token, &sel(&["thumbnails", "journal", "firefox"]), &store, &r).unwrap();
    let text = fs::read_to_string(actionlog::log_path(&h.p)).unwrap();
    let es: Vec<actionlog::ActionEntry> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(es.len(), 3, "every item, skipped ones too");
    assert!(es.iter().all(|e| e.action == "clean"));
    let by = |t: &str| es.iter().find(|e| e.target.starts_with(t)).unwrap();
    assert!(by("thumbnails").ok && by("thumbnails").freed_bytes > 0);
    assert!(!by("journal").ok && by("journal").message.starts_with("Skipped"));
    assert!(by("firefox").ok);
}

#[test]
fn leftovers_total_ignores_journal_and_disabled_items() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let p = prev(&h, &fake(), &[], &store);
    let want: u64 = ["pkg-cache", "aur-builds", "thumbnails"].iter().filter_map(|i| item(&p, i).size).sum();
    assert_eq!(store.leftovers_counter().load(std::sync::atomic::Ordering::Relaxed), want);
    assert!(want > 0);
}

#[test]
fn partly_failed_removal_is_not_ok_and_keeps_the_freed_space() {
    use std::os::unix::fs::PermissionsExt;
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let locked = h.p.home.join(".cache/thumbnails/locked");
    file(&locked.join("stuck"), 4096);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    let p = prev(&h, &r, &[], &store);
    let res = run(&h, &p.token, &sel(&["thumbnails"]), &store, &r).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!res[0].ok && !res[0].skipped, "{res:?}");
    assert!(res[0].freed > 0);
    assert!(res[0].message.starts_with("Partly done — ") && res[0].message.contains("could not be removed"), "{}", res[0].message);
    let log = fs::read_to_string(actionlog::log_path(&h.p)).unwrap();
    assert!(log.contains("\"ok\":false"));
}

#[test]
fn what_went_is_written_down_when_only_a_part_did_and_what_changed_tells_it() {
    use std::os::unix::fs::PermissionsExt;
    let h = home();
    let store = PreviewStore::new(PromptGate::new()).with_hooks(store::Hooks { snapshots: |_, _| Some(vec![shelf_on(&std::env::temp_dir().to_string_lossy())]), ..Default::default() });
    let locked = h.p.home.join(".cache/thumbnails/locked");
    file(&locked.join("stuck"), 4096);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    let res = run(&h, &p.token, &sel(&["thumbnails"]), &store, &r).unwrap().remove(0);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    let entry = log_lines(&h).remove(0);
    let wrote = |held| format!("Removed {}. {} Partly done \u{2014} 1 thing could not be removed.", crate::size::bytes(res.freed), held::sentence(held));
    assert_eq!((entry.freed_bytes, entry.ok, entry.message.clone()), (0, false, wrote(Held::May)));
    for held in [Held::May, Held::Yes, Held::Unknown] {
        let e = actionlog::ActionEntry { message: wrote(held), ..entry.clone() };
        let told = crate::changes::actions::action_events(std::slice::from_ref(&e), e.time - 1, e.time + 1).remove(0);
        assert!(told.title.starts_with("Partly cleaned: "), "{}", told.title);
        assert_eq!(told.detail, wrote(held).replace("Partly done \u{2014} ", ""));
    }
}

#[test]
fn absurd_sizes_saturate_instead_of_overflowing() {
    let h = home();
    ["a", "b"].iter().for_each(|n| record(&h.p, n, "usr/bin/x"));
    let big = b"==> finished dry run: 5 candidates (disk space saved: 99999999999 PiB)\n";
    let qi = "Name : a\nInstalled Size  : 18446744073709551615 B\n\nName : b\nInstalled Size  : 18446744073709551615 B\n";
    let r = fake()
        .reply(&["paccache", "-dk2"], 0, big, b"")
        .reply(&["paccache", "-duk0"], 0, big, b"")
        .reply(&["pacman", "-Qdtq"], 0, b"a\nb\n", b"")
        .reply(&["pacman", "-Qi"], 0, qi.as_bytes(), b"");
    let p = prev(&h, &r, &[], &PreviewStore::new(PromptGate::new()));
    assert_eq!(item(&p, "pkg-cache").size, Some(u64::MAX));
    assert_eq!(item(&p, "orphans").size, Some(u64::MAX));
}

#[test]
fn expired_token_is_rejected_by_peek_take_and_execute() {
    let h = home();
    let store = PreviewStore::with_limits(std::time::Duration::from_millis(40), 4, PromptGate::new());
    let r = fake();
    let p = prev(&h, &r, &[], &store);
    assert!(store.peek(&p.token).is_some());
    std::thread::sleep(std::time::Duration::from_millis(80));
    assert!(store.peek(&p.token).is_none());
    assert!(describe(&p.token, &sel(&["thumbnails"]), &store).is_err());
    let before = r.calls().len();
    assert!(run(&h, &p.token, &sel(&["thumbnails", "journal"]), &store, &r).is_err());
    assert_eq!(r.calls().len(), before, "nothing ran");
    assert!(h.p.home.join(".cache/thumbnails/a.png").exists());
    let p = prev(&h, &r, &[], &store);
    std::thread::sleep(std::time::Duration::from_millis(80));
    assert!(store.take(&p.token).is_none());
}

#[test]
fn the_oldest_preview_is_evicted_past_the_cap() {
    let h = home();
    let store = PreviewStore::with_limits(std::time::Duration::from_secs(60), 2, PromptGate::new());
    let r = fake();
    let first = prev(&h, &r, &[], &store);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let second = prev(&h, &r, &[], &store);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let third = prev(&h, &r, &[], &store);
    assert!(store.peek(&first.token).is_none(), "the (cap+1)-th put evicts the oldest");
    assert!(store.peek(&second.token).is_some() && store.peek(&third.token).is_some());
}

/// A scan that stays "waiting for the password" until the sender is dropped.
struct GateRunner(std::sync::Mutex<Option<std::sync::mpsc::Receiver<Vec<u8>>>>);
struct ChanReader(std::sync::mpsc::Receiver<Vec<u8>>);
impl std::io::Read for ChanReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self.0.recv() {
            Ok(v) => {
                let n = v.len().min(buf.len());
                buf[..n].copy_from_slice(&v[..n]);
                Ok(n)
            }
            Err(_) => Ok(0),
        }
    }
}
impl Runner for GateRunner {
    fn run(&self, _: &[String]) -> std::io::Result<crate::runner::Output> {
        Err(std::io::Error::other("no"))
    }
    fn stream(&self, _: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
        let rx = self.0.lock().unwrap().take().ok_or_else(|| std::io::Error::other("used"))?;
        Ok(crate::runner::StreamHandle { reader: Box::new(ChanReader(rx)), wait: crate::runner::StreamWait::new(|| 0) })
    }
}

#[test]
fn cleanup_and_whole_drive_scan_exclude_each_other_as_wired_in_the_app() {
    use crate::scan::ScanState;
    use std::sync::Arc;
    let h = home();
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let gate = PromptGate::new();
    let scan = Arc::new(ScanState::new(Arc::new(GateRunner(std::sync::Mutex::new(Some(rx)))), gate.clone()));
    let store = PreviewStore::new(gate);
    let r = fake();
    let mounts = "/dev/a / btrfs rw 0 0\n";
    // A clean run in progress: the whole-drive scan is refused.
    let guard = store.begin().unwrap();
    assert!(scan.start_drive(Path::new("/"), mounts, h.p.home.clone(), vec![]).is_err());
    assert!(!scan.drive_pending());
    drop(guard);
    // A whole-drive scan waiting for its password: the clean run is refused, and nothing ran.
    scan.start_drive(Path::new("/"), mounts, h.p.home.clone(), vec![]).unwrap();
    assert!(scan.drive_pending());
    let p = prev(&h, &r, &[], &store);
    let before = r.calls().len();
    let err = run(&h, &p.token, &sel(&["thumbnails", "journal"]), &store, &r).unwrap_err();
    assert!(err.contains("whole-drive scan is running"), "{err}");
    assert_eq!(r.calls().len(), before);
    assert!(h.p.home.join(".cache/thumbnails/a.png").exists());
    // Once the scan has ended the clean run goes through.
    drop(tx);
    for _ in 0..200 {
        if !scan.drive_pending() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!scan.drive_pending());
    let p = prev(&h, &r, &[], &store);
    assert!(run(&h, &p.token, &sel(&["thumbnails"]), &store, &r).is_ok());
}

#[test]
fn a_missing_tool_disables_its_row_with_a_plain_reason() {
    let h = home();
    let r = fake();
    let store = PreviewStore::new(PromptGate::new());
    let old = |t: &str| t != "/usr/bin/paccache";
    let p = preview_with(&h.p, &Config::default(), &r, &[], &store, &h.lock, &old).unwrap();
    assert_eq!(item(&p, "pkg-cache").disabled_reason.as_deref(), Some("Needs the pacman-contrib package."));
    assert!(!item(&p, "pkg-cache").ticked_by_default);
    assert!(item(&p, "journal").disabled_reason.is_none());
    // and the backend refuses it too, not just the window
    assert!(run(&h, &p.token, &sel(&["pkg-cache"]), &store, &r).is_err());
    let no_journal = |t: &str| t != "/usr/bin/journalctl";
    let p = preview_with(&h.p, &Config::default(), &r, &[], &store, &h.lock, &no_journal).unwrap();
    assert!(item(&p, "journal").disabled_reason.as_deref().unwrap().contains("journalctl"));
    let no_pacman = |t: &str| t != "/usr/bin/pacman";
    let p = preview_with(&h.p, &Config::default(), &r, &[], &store, &h.lock, &no_pacman).unwrap();
    assert!(item(&p, "orphans").disabled_reason.as_deref().unwrap().contains("pacman"));
    let no_pkexec = |t: &str| t != "/usr/bin/pkexec";
    let p = preview_with(&h.p, &Config::default(), &r, &[], &store, &h.lock, &no_pkexec).unwrap();
    for id in ["pkg-cache", "orphans", "journal"] {
        assert!(item(&p, id).disabled_reason.as_deref().unwrap().contains("pkexec"), "{id}");
    }
    assert!(item(&p, "thumbnails").disabled_reason.is_none());
}

#[test]
fn parsed_read_only_tools_run_in_the_c_locale_and_pkexec_never_does() {
    struct Spy(std::sync::Mutex<Vec<(String, bool)>>, FakeRunner);
    impl Runner for Spy {
        fn run(&self, a: &[String]) -> std::io::Result<crate::runner::Output> {
            self.0.lock().unwrap().push((a[0].clone(), false));
            self.1.run(a)
        }
        fn run_env(&self, a: &[String], env: &[(&str, &str)]) -> std::io::Result<crate::runner::Output> {
            self.0.lock().unwrap().push((a[0].clone(), env.contains(&("LC_ALL", "C"))));
            self.1.run(a)
        }
        fn stream(&self, _: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
            Err(std::io::Error::other("no"))
        }
    }
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let spy = Spy(Default::default(), fake());
    let p = prev(&h, &spy, &[], &store);
    run(&h, &p.token, &sel(&["pkg-cache", "orphans", "journal"]), &store, &spy).unwrap();
    let calls = spy.0.lock().unwrap().clone();
    for (prog, c) in &calls {
        if matches!(prog.as_str(), "paccache" | "pacman" | "journalctl") {
            assert!(c, "{prog} was not run in the C locale");
        }
        if prog == "/usr/bin/pkexec" {
            assert!(!c);
        }
    }
    assert!(calls.iter().any(|c| c.0 == "paccache") && calls.iter().any(|c| c.0 == "journalctl"));
}

#[test]
fn the_hourly_measure_walks_only_the_leftover_rows() {
    let h = home();
    let r = fake();
    let (items, stored) = build(&h.p, &Config::default(), &r, &[], &h.lock, &|_| true, Look::Leftovers);
    assert!(!items.is_empty() && items.iter().all(|i| i.tier == Tier::Leftover), "{:?}", items.iter().map(|i| &i.id).collect::<Vec<_>>());
    assert_eq!(items.len(), stored.len());
    assert!(!items.iter().any(|i| i.id == "pip" || i.id == "firefox"));
    let (all, _) = build(&h.p, &Config::default(), &r, &[], &h.lock, &|_| true, Look::Everything(&store::Hooks::default()));
    assert!(all.iter().any(|i| i.tier == Tier::Optional) && all.iter().any(|i| i.tier == Tier::Protected));
    // same total as the full measure
    assert_eq!(leftovers_sum(&items), leftovers_sum(&all));
}

#[test]
fn nothing_new_starts_once_quit_was_requested() {
    let h = home();
    let r = fake();
    let gate = PromptGate::new();
    let store = PreviewStore::new(gate.clone());
    let p = prev(&h, &r, &[], &store);
    gate.set_closing();
    assert_eq!(run(&h, &p.token, &sel(&["thumbnails"]), &store, &r).unwrap_err(), "Lunaris is closing.");
    assert!(h.p.home.join(".cache/thumbnails/a.png").exists());
}

/// Wraps the fake and notes who holds the gate each time a command is received.
struct SpyRunner {
    inner: FakeRunner,
    gate: PromptGate,
    seen: std::sync::Mutex<Vec<Option<&'static str>>>,
}
impl SpyRunner {
    fn note(&self) {
        self.seen.lock().unwrap().push(self.gate.busy());
    }
}
impl Runner for SpyRunner {
    fn run(&self, argv: &[String]) -> std::io::Result<crate::runner::Output> {
        self.note();
        self.inner.run(argv)
    }
    fn run_env(&self, argv: &[String], env: &[(&str, &str)]) -> std::io::Result<crate::runner::Output> {
        self.note();
        self.inner.run_env(argv, env)
    }
    fn run_to_files(&self, argv: &[String], dir: &Path) -> std::io::Result<crate::runner::Output> {
        self.note();
        self.inner.run_to_files(argv, dir)
    }
    fn stream(&self, argv: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
        self.note();
        self.inner.stream(argv)
    }
}

#[test]
fn the_cleaner_holds_the_gate_for_the_whole_run_and_frees_it_after() {
    let h = home();
    let gate = PromptGate::new();
    let store = PreviewStore::new(gate.clone());
    let spy = SpyRunner { inner: fake(), gate: gate.clone(), seen: Default::default() };
    let p = prev(&h, &spy, &[], &store);
    spy.seen.lock().unwrap().clear();
    run(&h, &p.token, &sel(&["thumbnails", "journal", "pkg-cache", "trash"]), &store, &spy).unwrap();
    let seen = spy.seen.lock().unwrap().clone();
    assert!(!seen.is_empty(), "the run sent commands");
    assert!(seen.iter().all(|s| *s == Some(crate::gate::CLEANUP)), "gate held at every command: {seen:?}");
    assert_eq!(gate.busy(), None);
}

// ---- AI model files: no row can take one along ----

fn model(at: PathBuf) -> PathBuf {
    crate::scan::models::testing::model(&at, crate::scan::models::MODEL_MIN)
}

#[test]
fn a_row_whose_folder_holds_a_model_is_shown_but_cannot_be_ticked() {
    let h = home();
    let m = model(h.p.home.join(".cache/yay/pkg/base.safetensors"));
    let store = PreviewStore::new(PromptGate::new());
    let p = prev(&h, &fake(), &[], &store);
    let it = item(&p, "aur-builds");
    assert_eq!(it.disabled_reason.as_deref(), Some("This folder holds AI model files, so Lunaris will not clear it."));
    assert!(!it.ticked_by_default);
    assert!(run(&h, &p.token, &sel(&["aur-builds"]), &store, &fake()).is_err());
    assert!(m.exists());
    // One that came after the list was shown stops the row at the last look, before anything goes.
    let p = prev(&h, &fake(), &[], &store);
    let late = model(h.p.home.join(".cache/pip/http/late.pt"));
    let r = run(&h, &p.token, &sel(&["pip"]), &store, &fake()).unwrap();
    assert!(!r[0].ok && r[0].freed == 0 && r[0].message.contains("AI model files"), "{r:?}");
    assert!(late.exists() && h.p.home.join(".cache/pip/http/x").exists());
}

#[test]
fn a_trash_that_holds_a_model_is_not_emptied() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake();
    let early = prev(&h, &r, &[], &store);
    let m = model(h.p.home.join(".local/share/Trash/files/old project/base.ckpt"));
    // Put there after the list was shown.
    let res = run(&h, &early.token, &sel(&["trash"]), &store, &r).unwrap();
    assert!(res[0].skipped && res[0].message.contains("AI model files"), "{res:?}");
    assert!(!r.calls().iter().any(|c| c.last().is_some_and(|x| x == "--empty")), "the trash tool was not run");
    let p = prev(&h, &r, &[], &store);
    assert!(item(&p, "trash").disabled_reason.as_deref().unwrap().contains("AI model files"));
    assert!(run(&h, &p.token, &sel(&["trash"]), &store, &r).is_err());
    fs::remove_file(m).unwrap();
    assert!(item(&prev(&h, &r, &[], &store), "trash").disabled_reason.is_none());
}

/// Stand-ins for the trash tools that are really run (by `sh`), write down each argument they get, and empty what
/// the real ones would: `trash-empty` the folders named to it, or every trash there is when none is named. The file
/// `meanwhile` is what somebody else does right after the first folder was emptied.
struct Tools {
    dir: tempfile::TempDir,
    others: FakeRunner,
}
impl Tools {
    fn new(h: &Home, others: FakeRunner) -> Tools {
        let dir = tempfile::tempdir().unwrap();
        let script = format!(
            "for a in \"$@\"; do printf '[%s]' \"$a\"; done >> '{log}'; echo >> '{log}'
case \"$1\" in --help) echo 'usage: trash-empty [-h] [--trash-dir TRASH_DIR] [-i] [-f] [days]'; exit 0;; esac
named=0
for a in \"$@\"; do case \"$a\" in --trash-dir=*) named=1; rm -rf -- \"${{a#--trash-dir=}}\"/files/* \"${{a#--trash-dir=}}\"/info/*; [ ! -f '{dir}/meanwhile' ] || {{ . '{dir}/meanwhile'; rm '{dir}/meanwhile'; }};; esac; done
[ $named = 1 ] || rm -rf -- '{home}'/.local/share/Trash/files/* '{home}'/*/.Trash*/files/* '{home}'/*/.Trash/*/files/*
",
            dir = dir.path().display(),
            log = dir.path().join("log").display(),
            home = h.p.home.display()
        );
        fs::write(dir.path().join("trash-empty"), script).unwrap();
        Tools { dir, others }
    }
    /// What it was started with to delete something, one line for each time.
    fn deletions(&self) -> Vec<String> {
        fs::read_to_string(self.dir.path().join("log")).unwrap_or_default().lines().filter(|l| *l != "[--help]" && *l != "[--version]").map(String::from).collect()
    }
}
impl Runner for Tools {
    fn run(&self, a: &[String]) -> std::io::Result<crate::runner::Output> {
        if a[0] != "trash-empty" {
            return self.others.run(a);
        }
        let mut v = vec!["/bin/sh".to_string(), self.dir.path().join("trash-empty").display().to_string()];
        v.extend(a[1..].iter().cloned());
        crate::runner::RealRunner.run(&v)
    }
    fn stream(&self, a: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
        self.others.stream(a)
    }
}

fn usb_trash(p: &Paths) -> store::TrashPlaces {
    store::TrashPlaces { look: vec![trash_dir(p), p.home.join("usb/.Trash-1000")], ..Default::default() }
}

/// The line with which `gio trash --list` names a thing in a trash that is not the home one.
fn gio_names(file: &Path) -> String {
    format!("trash:///{}\t/x/there\n", file.display().to_string().replace('/', "%5C").replace(' ', "%2520"))
}

fn emptied(r: &FakeRunner) -> bool {
    r.calls().iter().any(|c| c.iter().any(|a| a == "--empty" || a == "-f"))
}

#[test]
fn the_trash_tool_is_never_started_without_a_folder_to_empty() {
    use std::os::unix::fs::PermissionsExt;
    let h = home();
    // The only trash is in a shared folder where anybody may remove what others put in: no tool may be sent there.
    let shared = h.p.home.join("usb/.Trash/1000");
    file(&shared.join("files/kept.txt"), 5000);
    fs::set_permissions(h.p.home.join("usb/.Trash"), fs::Permissions::from_mode(0o777)).unwrap();
    let store = trash_store(|p| store::TrashPlaces { look: vec![p.home.join("usb/.Trash/1000")], ..Default::default() });
    let r = Tools::new(&h, FakeRunner::new());
    let p = prev(&h, &r, &[], &store);
    let t = item(&p, "trash");
    assert!(t.commands.is_empty(), "{:?}", t.commands);
    let why = t.disabled_reason.as_deref().unwrap();
    assert!(!why.contains("gvfs"), "a tool is there: {why}");
    assert!(run(&h, &p.token, &sel(&["trash"]), &store, &r).is_err());
    assert_eq!(r.deletions(), [""; 0]);
    // The folder was fit when the list was made, and is not any more.
    fs::set_permissions(h.p.home.join("usb/.Trash"), fs::Permissions::from_mode(0o1777)).unwrap();
    let p = prev(&h, &r, &[], &store);
    assert_eq!(item(&p, "trash").commands, [format!("trash-empty -f --trash-dir={}", shared.display())]);
    fs::set_permissions(h.p.home.join("usb/.Trash"), fs::Permissions::from_mode(0o777)).unwrap();
    assert!(run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap()[0].skipped);
    assert_eq!(r.deletions(), [""; 0]);
    assert!(shared.join("files/kept.txt").exists() && h.p.home.join(".local/share/Trash/files/old.txt").exists());
}

#[test]
fn only_the_folders_that_were_shown_are_handed_to_the_trash_tool() {
    let h = home();
    let (store, r) = (trash_store(usb_trash), Tools::new(&h, FakeRunner::new()));
    let p = prev(&h, &r, &[], &store);
    // A drive with a trash of its own is plugged in while the question is open.
    let usb = h.p.home.join("usb/.Trash-1000");
    file(&usb.join("files/film.mkv"), 5000);
    let res = run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap();
    assert!(res[0].ok && res[0].freed > 8000, "{res:?}");
    assert_eq!(r.deletions(), [format!("[-f][--trash-dir={}]", h.p.home.join(".local/share/Trash").display())]);
    assert!(usb.join("files/film.mkv").exists() && !h.p.home.join(".local/share/Trash/files/old.txt").exists());
    // Shown this time: both are named, each as one argument.
    file(&h.p.home.join(".local/share/Trash/files/next.txt"), 10);
    let p = prev(&h, &r, &[], &store);
    assert_eq!(item(&p, "trash").commands, [&trash_dir(&h.p), &usb].map(|d| format!("trash-empty -f --trash-dir={}", d.display())));
    run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap();
    assert_eq!(r.deletions()[1..], [&trash_dir(&h.p), &usb].map(|d| format!("[-f][--trash-dir={}]", d.display())), "one after the other");
    assert!(!usb.join("files/film.mkv").exists());
}

/// The home trash and one on a drive, both shown, and what is put into the second while the first is emptied.
fn two_trashes(h: &Home) -> (PathBuf, PathBuf) {
    let usb = h.p.home.join("usb/.Trash-1000");
    file(&usb.join("files/film.mkv"), 5000);
    file(&usb.join("info/film.mkv.trashinfo"), 100);
    (trash_dir(&h.p), usb)
}

#[test]
fn two_trashes_on_one_drive_are_named_apart() {
    use std::os::unix::fs::PermissionsExt;
    let h = home();
    let (_, usb) = two_trashes(&h);
    let shared = h.p.home.join("usb/.Trash/1000");
    file(&shared.join("files/song.ogg"), 700);
    file(&shared.join("info/song.ogg.trashinfo"), 50);
    fs::set_permissions(h.p.home.join("usb/.Trash"), fs::Permissions::from_mode(0o1777)).unwrap();
    let store = trash_store(|p| store::TrashPlaces { look: vec![trash_dir(p), p.home.join("usb/.Trash-1000"), p.home.join("usb/.Trash/1000")], ..Default::default() });
    let r = Tools::new(&h, FakeRunner::new());
    let p = prev(&h, &r, &[], &store);
    file(&usb.join("files/letter.txt"), 10);
    let res = run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap();
    let say = format!("Emptied: the trash in your home folder, the trash {}. Not emptied: the trash {}. ", shared.display(), usb.display());
    assert!(res[0].message.starts_with(&say) && usb.join("files/film.mkv").exists(), "{res:?}");
}

fn last_log(h: &Home) -> ActionEntryView {
    let text = fs::read_to_string(actionlog::log_path(&h.p)).unwrap();
    let e: actionlog::ActionEntry = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    (e.ok, e.freed_bytes, e.message)
}
type ActionEntryView = (bool, u64, String);

#[test]
fn what_is_put_into_the_second_trash_while_the_first_is_emptied_stays() {
    let h = home();
    let (own, usb) = two_trashes(&h);
    let (store, r) = (trash_store(usb_trash), Tools::new(&h, FakeRunner::new()));
    let p = prev(&h, &r, &[], &store);
    let first = trash_size(std::slice::from_ref(&own));
    fs::write(r.dir.path().join("meanwhile"), format!("echo new > '{0}/files/letter.txt'; echo x > '{0}/info/letter.txt.trashinfo'\n", usb.display())).unwrap();
    let res = run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap();
    assert!(usb.join("files/letter.txt").exists() && usb.join("files/film.mkv").exists() && !own.join("files/old.txt").exists(), "{res:?}");
    assert_eq!(r.deletions(), [format!("[-f][--trash-dir={}]", own.display())]);
    assert!(!res[0].ok && !res[0].skipped && res[0].freed == first, "{res:?}");
    assert_eq!(res[0].message, format!("Emptied: the trash in your home folder. Not emptied: the trash on {}. It holds something now that this list did not show. Press \"Measure again\" to see it.", h.p.home.join("usb").display()));
    assert_eq!(last_log(&h), (false, first, res[0].message.clone()));
}

#[test]
fn what_is_trashed_while_that_trash_is_emptied_is_not_called_left_behind() {
    // The real tool leaves alone what got its record after the tool had read the list of records.
    let h = home();
    let (store, r) = (PreviewStore::new(PromptGate::new()), Tools::new(&h, FakeRunner::new()));
    let own = trash_dir(&h.p);
    let p = prev(&h, &r, &[], &store);
    let size = item(&p, "trash").size.unwrap();
    fs::write(r.dir.path().join("meanwhile"), format!("head -c 90000 /dev/zero > '{0}/files/letter.txt'; echo x > '{0}/info/letter.txt.trashinfo'\n", own.display())).unwrap();
    let res = run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap();
    assert_eq!((res[0].ok, res[0].freed, res[0].message.as_str()), (true, size, "Done."));
    assert!(own.join("files/letter.txt").exists());
}

#[test]
fn what_comes_in_at_the_end_of_the_last_look_is_seen() {
    type Change = fn(&Path);
    let changes: [(&str, Change); 5] = [
        ("a record", |t| file(&t.join("info/new.txt.trashinfo"), 10)),
        ("a thing without a record", |t| file(&t.join("files/new.txt"), 10)),
        ("into a folder that is in the trash", |t| file(&t.join("files/folder/new.txt"), 10)),
        ("other words in a file", |t| {
            fs::File::options().write(true).open(t.join("files/old.txt")).unwrap().set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
        }),
        ("a folder that others may change now", |t| mode(&t.join("files"), 0o777)),
    ];
    for (what, change) in changes {
        for gio in [false, true] {
            let h = home();
            let t = trash_dir(&h.p);
            file(&t.join("files/folder/a.txt"), 10);
            let r = Tools::new(&h, fake());
            let r: &dyn Runner = if gio { &r.others } else { &r };
            let store = PreviewStore::new(PromptGate::new());
            let p = prev(&h, r, &[], &store);
            let at = t.clone();
            contents::AFTER_THE_WALK.with(|f| f.set(Some(Box::new(move || change(&at)))));
            let res = run(&h, &p.token, &sel(&["trash"]), &store, r).unwrap();
            assert!(res[0].skipped && t.join("files/old.txt").exists() && t.join("files/folder/a.txt").exists(), "{what}, gio {gio}: {res:?}");
        }
    }
}

/// The real `trash-empty`, never without a folder below the made-up home, and with that home as its own. The second
/// is somebody at work while it runs the first time: waited for before the tool counts as done.
struct RealTool(PathBuf, std::sync::Mutex<Option<std::thread::JoinHandle<()>>>);
impl Runner for RealTool {
    fn run(&self, a: &[String]) -> std::io::Result<crate::runner::Output> {
        if a[0] != "trash-empty" {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        let named = a.iter().filter(|x| x.strip_prefix("--trash-dir=").is_some_and(|d| Path::new(d).starts_with(&self.0))).count();
        assert!(a[1..] == ["--help"] || (named > 0 && named + 2 == a.len() && a[1] == "-f"), "{a:?}");
        let (home, data) = (self.0.display().to_string(), self.0.join(".local/share").display().to_string());
        let done = crate::runner::RealRunner.run_env(a, &[("HOME", &home), ("XDG_DATA_HOME", &data)]);
        if a[1] == "-f" {
            if let Some(other) = self.1.lock().unwrap().take() {
                other.join().unwrap();
            }
        }
        done
    }
    fn stream(&self, _: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
        Err(std::io::ErrorKind::NotFound.into())
    }
}
/// `None`: the tool is not installed here, and there is nothing to try.
fn real_tool(h: &Home) -> Option<RealTool> {
    std::env::split_paths(&std::env::var_os("PATH")?).any(|d| d.join("trash-empty").is_file()).then(|| RealTool(h.p.home.clone(), Default::default()))
}

#[test]
fn the_real_tool_leaves_what_came_into_the_second_trash_meanwhile() {
    let h = home();
    let Some(r) = real_tool(&h) else { return };
    let (own, usb) = two_trashes(&h);
    for n in 0..3000 {
        file(&own.join(format!("files/{n}")), 1);
        file(&own.join(format!("info/{n}.trashinfo")), 1);
    }
    let store = trash_store(usb_trash);
    let p = prev(&h, &r, &[], &store);
    assert_eq!(item(&p, "trash").disabled_reason, None);
    let count = |d: &Path| fs::read_dir(d).map_or(0, |r| r.count());
    let (info, late) = (own.join("info"), usb.clone());
    let all = count(&info);
    *r.1.lock().unwrap() = Some(std::thread::spawn(move || {
        while count(&info) == all {
            std::thread::yield_now();
        }
        file(&late.join("info/letter.txt.trashinfo"), 10);
        file(&late.join("files/letter.txt"), 10);
    }));
    let res = run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap();
    assert!(usb.join("files/letter.txt").exists() && usb.join("files/film.mkv").exists(), "{res:?}");
    assert_eq!((count(&own.join("files")), count(&own.join("info"))), (0, 0));
    assert!(!res[0].ok && !res[0].skipped && res[0].message.starts_with("Emptied: the trash in your home folder. Not emptied:"), "{res:?}");
}

#[test]
fn the_real_tool_is_not_started_when_something_came_in_at_the_end_of_the_look() {
    let h = home();
    let Some(r) = real_tool(&h) else { return };
    let own = trash_dir(&h.p);
    let store = PreviewStore::new(PromptGate::new());
    let p = prev(&h, &r, &[], &store);
    let at = own.clone();
    contents::AFTER_THE_WALK.with(|f| {
        f.set(Some(Box::new(move || {
            file(&at.join("info/letter.txt.trashinfo"), 10);
            file(&at.join("files/letter.txt"), 10);
        })))
    });
    let res = run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap();
    assert!(own.join("files/letter.txt").exists() && own.join("files/old.txt").exists() && res[0].skipped, "{res:?}");
    // Shown, it goes.
    let p = prev(&h, &r, &[], &store);
    let res = run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap();
    assert_eq!((res[0].ok, res[0].message.as_str(), fs::read_dir(own.join("files")).unwrap().count()), (true, "Done.", 0));
}

#[test]
fn a_trash_that_others_can_change_is_not_emptied() {
    let change: [(&str, u32); 5] = [("", 0o775), ("", 0o757), ("files", 0o775), ("info", 0o777), ("info", 0o1777)];
    for (part, bits) in change {
        for gio in [false, true] {
            let h = home();
            let r = Tools::new(&h, fake());
            let r: &dyn Runner = if gio { &r.others } else { &r };
            let store = PreviewStore::new(PromptGate::new());
            let early = prev(&h, r, &[], &store);
            let at = if part.is_empty() { trash_dir(&h.p) } else { trash_dir(&h.p).join(part) };
            mode(&at, bits);
            assert!(run(&h, &early.token, &sel(&["trash"]), &store, r).unwrap()[0].skipped, "{part} {bits:o}");
            let p = prev(&h, r, &[], &store);
            let t = item(&p, "trash");
            assert_eq!(t.disabled_reason.as_deref(), Some(&*format!("Other people could change what is in {}, so Lunaris will not empty the trash. You can empty it in your file manager.", at.display())), "{part} {bits:o}");
            assert!(t.commands.is_empty() && t.size.unwrap() > 8000);
            assert!(trash_dir(&h.p).join("files/old.txt").exists());
        }
    }
}

#[test]
fn a_trash_with_more_in_it_than_was_shown_is_not_emptied() {
    type Change = fn(&Path);
    let changes: [(&str, Change); 5] = [
        ("a new thing", |t| file(&t.join("files/new.txt"), 10)),
        ("a new thing deep inside", |t| file(&t.join("files/folder/deep/new.txt"), 10)),
        ("a new record", |t| file(&t.join("info/new.txt.trashinfo"), 10)),
        ("another file under the same name", |t| {
            file(&t.join("other"), 8000);
            fs::rename(t.join("other"), t.join("files/old.txt")).unwrap();
        }),
        ("the same file with other words in it", |t| {
            let f = t.join("files/old.txt");
            fs::write(&f, vec![2u8; 8000]).unwrap();
            fs::File::options().write(true).open(&f).unwrap().set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
        }),
    ];
    for (what, change) in changes {
        for gio in [true, false] {
            let h = home();
            let t = h.p.home.join(".local/share/Trash");
            file(&t.join("files/folder/deep/a.txt"), 10);
            let store = PreviewStore::new(PromptGate::new());
            let r = Tools::new(&h, fake());
            let r: &dyn Runner = if gio { &r.others } else { &r };
            let p = prev(&h, r, &[], &store);
            change(&t);
            let res = run(&h, &p.token, &sel(&["trash"]), &store, r).unwrap();
            assert!(res[0].skipped && res[0].message.contains("did not show"), "{what}: {res:?}");
            assert!(t.join("files/folder/deep/a.txt").exists() && t.join("files/old.txt").exists(), "{what}");
        }
    }
    // Less than was shown is no reason.
    let h = home();
    let t = h.p.home.join(".local/share/Trash");
    file(&t.join("files/folder/a.txt"), 10);
    file(&t.join("files/folder/b.txt"), 10);
    let (store, r) = (PreviewStore::new(PromptGate::new()), Tools::new(&h, FakeRunner::new()));
    let p = prev(&h, &r, &[], &store);
    fs::remove_file(t.join("files/folder/b.txt")).unwrap();
    assert!(run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap()[0].ok);
}

#[test]
fn gio_is_not_started_when_another_trash_came_in_since() {
    let h = home();
    let store = trash_store(usb_trash);
    let p = prev(&h, &fake(), &[], &store);
    let film = h.p.home.join("usb/.Trash-1000/files/film.mkv");
    file(&film, 5000);
    let now = fake().reply(&["gio", "trash", "--list"], 0, format!("trash:///old.txt\t/x\n{}", gio_names(&film)).as_bytes(), b"");
    let res = run(&h, &p.token, &sel(&["trash"]), &store, &now).unwrap();
    assert!(res[0].skipped && res[0].message.contains("more than one drive"), "{res:?}");
    assert!(!emptied(&now));
    // The same when gio does not name it (yet).
    let p = {
        fs::rename(film.parent().unwrap(), h.p.home.join("away")).unwrap();
        prev(&h, &fake(), &[], &store)
    };
    fs::rename(h.p.home.join("away"), film.parent().unwrap()).unwrap();
    let now = fake();
    assert!(run(&h, &p.token, &sel(&["trash"]), &store, &now).unwrap()[0].skipped && !emptied(&now));
    // It comes in while the home trash is read.
    fs::remove_dir_all(film.parent().unwrap()).unwrap();
    let p = prev(&h, &fake(), &[], &store);
    let late = film.clone();
    contents::AFTER_THE_WALK.with(|f| f.set(Some(Box::new(move || file(&late, 10)))));
    let res = run(&h, &p.token, &sel(&["trash"]), &store, &now).unwrap();
    assert!(res[0].skipped && res[0].message.contains("changed") && !emptied(&now), "{res:?}");
}

#[test]
fn a_trash_that_gio_would_empty_on_a_far_away_drive_keeps_it_from_being_used() {
    let h = home();
    let store = trash_store(|p| store::TrashPlaces { look: vec![trash_dir(p)], far: vec!["/mnt/nas".into(), "/mnt/ssh".into()], ..Default::default() });
    let there = |file: &str| fake().reply(&["gio", "trash", "--list"], 0, gio_names(Path::new(file)).as_bytes(), b"");
    let shown = |r: &dyn Runner| item(&prev(&h, r, &[], &store), "trash").clone();
    let t = shown(&there("/mnt/nas/.Trash-1000/files/film.mkv"));
    let why = t.disabled_reason.as_deref().unwrap();
    assert!(why.contains("/mnt/nas") && !why.contains("/mnt/ssh") && t.commands.is_empty(), "{why}");
    // Nothing there: nothing would go that is not shown.
    let t = shown(&fake());
    assert!(t.disabled_reason.is_none() && !t.at_least, "{t:?}");
    // Something is put there while the question is open.
    let p = prev(&h, &fake(), &[], &store);
    let now = there("/mnt/ssh/.Trash-1000/files/a");
    let res = run(&h, &p.token, &sel(&["trash"]), &store, &now).unwrap();
    assert!(res[0].skipped && res[0].message.contains("/mnt/ssh") && !emptied(&now), "{res:?}");
    // The other tool can be told to leave it, and says so.
    let t = shown(&Tools::new(&h, there("/mnt/nas/.Trash-1000/files/film.mkv")));
    assert!(t.disabled_reason.is_none() && t.explain.ends_with(" A trash on /mnt/nas and /mnt/ssh is left as it is."), "{t:?}");
}

#[test]
fn a_very_full_trash_is_counted_by_lunaris_itself() {
    let h = home();
    let store = trash_store(usb_trash);
    file(&trash_dir(&h.p).join("files/film.mkv"), 300_000);
    // More than Lunaris keeps of an answer.
    let many = "trash:///some%20thing%20with%20a%20rather%20long%20name.txt\t/home/maren/there\n".repeat(60_000);
    let r = fake().reply(&["gio", "trash", "--list"], 0, many.as_bytes(), b"");
    let p = prev(&h, &r, &[], &store);
    let t = item(&p, "trash");
    assert_eq!((t.disabled_reason.as_deref(), t.upper_bound, t.size), (None, true, Some(trash_size(&usb_trash(&h.p).look))));
    assert_eq!(t.details.len(), 2);
    file(&trash_dir(&h.p).join("files/new.mkv"), 10);
    let res = run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap();
    assert!(res[0].skipped && res[0].message.contains("did not show") && !emptied(&r), "{res:?}");
    // As it was shown, it is emptied.
    fs::remove_file(trash_dir(&h.p).join("files/new.mkv")).unwrap();
    let p = prev(&h, &r, &[], &store);
    run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap();
    assert!(emptied(&r));
    // The trash of a drive may be named in the part that was cut off.
    let again = prev(&h, &r, &[], &store);
    file(&h.p.home.join("usb/.Trash-1000/files/film.mkv"), 10);
    assert!(run(&h, &again.token, &sel(&["trash"]), &store, &r).unwrap()[0].skipped);
    assert!(item(&prev(&h, &r, &[], &store), "trash").disabled_reason.as_deref().unwrap().contains("trash-cli"));
    // With a drive that is not looked at, nobody can tell what is in that part.
    fs::remove_dir_all(h.p.home.join("usb")).unwrap();
    let far = trash_store(|p| store::TrashPlaces { far: vec!["/mnt/nas".into()], ..usb_trash(p) });
    assert!(item(&prev(&h, &r, &[], &far), "trash").disabled_reason.as_deref().unwrap().contains("/mnt/nas"));
}

#[test]
fn a_trash_that_is_a_link_is_never_emptied() {
    for part in ["", "files", "info"] {
        for gio in [true, false] {
            let h = home();
            let (trash, away) = (h.p.home.join(".local/share/Trash"), h.p.home.join("precious"));
            for d in ["files", "info"] {
                file(&away.join(d).join("letter.txt"), 5000);
            }
            file(&away.join("letter.txt"), 5000);
            let r = Tools::new(&h, fake());
            let r: &dyn Runner = if gio { &r.others } else { &r };
            let store = PreviewStore::new(PromptGate::new());
            let early = prev(&h, r, &[], &store);
            let at = if part.is_empty() { trash.clone() } else { trash.join(part) };
            fs::rename(&at, h.p.home.join("moved")).unwrap();
            std::os::unix::fs::symlink(&away, &at).unwrap();
            // It became one after the list was shown.
            let res = run(&h, &early.token, &sel(&["trash"]), &store, r).unwrap();
            assert!(res[0].skipped && res[0].message.contains("is a link"), "{part}: {res:?}");
            let p = prev(&h, r, &[], &store);
            let t = item(&p, "trash");
            assert!(t.disabled_reason.as_deref().unwrap().contains("is a link") && t.size.is_none() && t.commands.is_empty(), "{part}: {t:?}");
            assert!(["files/letter.txt", "info/letter.txt", "letter.txt"].iter().all(|f| away.join(f).exists()), "{part}");
        }
    }
}

fn trash_store(trashes: fn(&Paths) -> store::TrashPlaces) -> PreviewStore {
    PreviewStore::new(PromptGate::new()).with_hooks(store::Hooks { trashes, ..Default::default() })
}

#[test]
fn another_trash_that_leads_nowhere_switches_the_trash_off_too() {
    let h = home();
    let store = trash_store(usb_trash);
    let why = || item(&prev(&h, &fake(), &[], &store), "trash").disabled_reason.clone();
    assert_eq!(why(), None, "a trash that is not there is no reason");
    fs::create_dir_all(h.p.home.join("usb")).unwrap();
    std::os::unix::fs::symlink(h.p.home.join("gone"), h.p.home.join("usb/.Trash-1000")).unwrap();
    assert!(why().unwrap().contains("usb/.Trash-1000 is a link"));
}

#[test]
fn a_list_of_drives_that_cannot_be_read_switches_the_trash_off() {
    let h = home();
    let r = fake();
    let unread = trash_store(|p| store::trash_places(None, store::TrashPlaces::default().me, trash_dir(p)));
    let ok = prev(&h, &r, &[], &trash_store(|p| store::trash_places(Some("/dev/a / ext4 rw 0 0\n"), store::TrashPlaces::default().me, trash_dir(p))));
    assert_eq!(item(&ok, "trash").disabled_reason, None);
    assert!(item(&prev(&h, &r, &[], &unread), "trash").disabled_reason.as_deref().unwrap().contains("could not read the list of drives"));
    let far = prev(&h, &r, &[], &trash_store(|p| store::trash_places(Some("nas:/x /mnt/nas nfs4 rw 0 0\nsrv:/z /mnt/ssh fuse.sshfs rw 0 0\n"), store::TrashPlaces::default().me, trash_dir(p))));
    assert_eq!(item(&far, "trash").disabled_reason, None, "gio names nothing there");
    let places = store::trash_places(Some("/dev/a /mnt/win fuseblk rw 0 0\n"), 1000, "/h/u/Trash".into());
    assert_eq!(places.look, ["/h/u/Trash", "/mnt/win/.Trash-1000", "/mnt/win/.Trash/1000"].map(PathBuf::from));
    assert_eq!((places.no_owners, places.me), (vec![PathBuf::from("/mnt/win")], 1000));
}

#[test]
fn a_removal_another_program_stands_in_the_way_of_says_so_first_and_the_technical_line_after() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let r = fake().reply(&["/usr/bin/pkexec", "/usr/bin/pacman"], 1, b"checking dependencies...\n:: removing libfoo-extra breaks dependency 'libfoo-extra' required by example-player\n", b"error: failed to prepare transaction (could not satisfy dependencies)\n");
    let p = prev(&h, &r, &[], &store);
    let res = run(&h, &p.token, &sel(&["orphans"]), &store, &r).unwrap();
    assert!(!res[0].ok && res[0].freed == 0);
    assert_eq!(res[0].message, "Another program needs one of these, so nothing was removed.\n:: removing libfoo-extra breaks dependency 'libfoo-extra' required by example-player");
    // One that dropped out is named in the sentence, not in the technical line.
    let p = prev(&h, &r, &[], &store);
    let res = run(&h, &p.token, &sel(&["orphans"]), &store, &fake().reply(&["pacman", "-Qdtq"], 0, b"libfoo-extra\n", b"").reply(&["/usr/bin/pkexec", "/usr/bin/pacman"], 1, b"", b"error: failed to prepare transaction (could not satisfy dependencies)\n")).unwrap();
    let (say, line) = res[0].message.split_once('\n').unwrap();
    assert!(say.starts_with("Another program needs one of these, so nothing was removed. Left alone: ") && say.contains("zzz-old-tool"), "{say}");
    assert_eq!(line, "error: failed to prepare transaction (could not satisfy dependencies)");
    // Any other trouble keeps its own words.
    let r = fake().reply(&["/usr/bin/pkexec", "/usr/bin/pacman"], 1, b"", b"error: failed to init transaction (unable to lock database)\n");
    let p = prev(&h, &r, &[], &store);
    let res = run(&h, &p.token, &sel(&["orphans"]), &store, &r).unwrap();
    assert!(res[0].message.starts_with("The command stopped with an error (code 1)."), "{res:?}");
}

#[test]
fn a_package_that_brought_a_model_file_is_kept() {
    let h = home();
    let m = model(h.p.home.join("opt/voice/en.onnx"));
    record(&h.p, "zzz-old-tool", &format!("usr/bin/zzz-old-tool\n{}", m.to_string_lossy().trim_start_matches('/')));
    let p = prev(&h, &fake(), &[], &PreviewStore::new(PromptGate::new()));
    let o = item(&p, "orphans");
    assert_eq!(o.kept.iter().map(|k| (k.name.as_str(), k.reason.as_str())).collect::<Vec<_>>(), [("zzz-old-tool", "It holds AI model files")]);
    assert!(!o.commands[0].contains("zzz-old-tool"));
}

#[test]
fn a_game_folder_that_holds_a_model_is_listed_only() {
    let (h, s) = games_home();
    let in_proton = model(s.join("steamapps/compatdata/200/pfx/drive_c/tts/voice.pth"));
    let in_shader = model(s.join("steamapps/shadercache/200/odd.gguf"));
    let pr = empty_proc();
    let store = gstore(pr.path(), fake_trash);
    let p = prev(&h, &fake(), &[], &store);
    for id in ["game:proton:200", "game:shader:200"] {
        let it = item(&p, id);
        assert_eq!(it.disabled_reason.as_deref(), Some("This folder holds AI model files, so Lunaris only lists it."), "{id}");
        assert!(!it.ticked_by_default, "{id}");
        assert!(run(&h, &p.token, &sel(&[id]), &store, &fake()).is_err(), "{id}");
    }
    assert!(in_proton.exists() && in_shader.exists());
    // One that appears between the list and the confirm.
    let p = prev(&h, &fake(), &[], &store);
    let late = model(s.join("steamapps/compatdata/300/pfx/late.gguf"));
    let r = run(&h, &p.token, &sel(&["game:proton:300"]), &store, &fake()).unwrap();
    assert!(!r[0].ok && r[0].message.contains("AI model files"), "{r:?}");
    assert!(late.exists());
}

// ---- game leftovers ----

fn fake_trash(p: &Path) -> Result<(), String> {
    fs::rename(p, format!("{}.trashed", p.display())).map_err(|e| e.to_string())
}

fn refusing_trash(_: &Path) -> Result<(), String> {
    Err("That item is on a different volume than your trash, so Lunaris cannot move it safely.".into())
}

/// A store whose process folder is an empty one (no real programs in the way) and whose trash is a rename.
fn gstore(proc: &Path, trash: fn(&Path) -> Result<(), String>) -> PreviewStore {
    PreviewStore::new(PromptGate::new()).with_hooks(store::Hooks { proc_root: proc.to_path_buf(), trash, scan_budget: std::time::Duration::from_secs(2), ..Default::default() })
}

fn empty_proc() -> TempDir {
    tempfile::tempdir().unwrap()
}

fn steam_home(h: &Home) -> PathBuf {
    let s = h.p.home.join(".local/share/Steam");
    fs::create_dir_all(s.join("steamapps")).unwrap();
    s
}

fn acf(s: &Path, appid: &str, name: &str, flags: u32) {
    let t = format!("\"AppState\"\n{{\n\"appid\" \"{appid}\"\n\"name\" \"{name}\"\n\"StateFlags\" \"{flags}\"\n}}\n");
    fs::write(s.join(format!("steamapps/appmanifest_{appid}.acf")), t).unwrap();
}

fn games_home() -> (Home, PathBuf) {
    let h = home();
    let s = steam_home(&h);
    acf(&s, "100", "Kept Game", 4);
    file(&s.join("steamapps/shadercache/100/a.bin"), 9000);
    file(&s.join("steamapps/compatdata/100/pfx/drive_c/users/steamuser/Documents/a.sav"), 100);
    file(&s.join("steamapps/shadercache/200/a.bin"), 20000);
    file(&s.join("steamapps/compatdata/200/pfx/drive_c/windows/a.dll"), 8000);
    file(&s.join("steamapps/compatdata/300/pfx/drive_c/users/steamuser/Documents/g/save.sav"), 3000);
    file(&s.join("steamapps/shadercache/300/a.bin"), 3000);
    (h, s)
}

#[test]
fn game_rows_follow_the_ticking_rules() {
    let (h, _s) = games_home();
    let p = prev(&h, &fake(), &[], &PreviewStore::new(PromptGate::new()));
    let sh_removed = item(&p, "game:shader:200");
    assert_eq!(sh_removed.tier, Tier::Leftover);
    assert!(sh_removed.ticked_by_default);
    assert!(!item(&p, "game:proton:200").ticked_by_default, "Proton folders are opt-in, whatever the saves check says");
    assert_eq!(item(&p, "game:proton:200").tier, Tier::Optional);
    assert!(item(&p, "game:proton:200").explain.contains("trash"));
    assert!(item(&p, "game:shader:200").explain.contains("for good"));
    // Saves inside: listed, not ticked.
    let with_saves = item(&p, "game:proton:300");
    assert!(!with_saves.ticked_by_default && with_saves.disabled_reason.is_none());
    assert!(with_saves.details.iter().any(|d| d.name.contains("saves")));
    // Installed game: shader cache tickable but never ticked; Proton data info only.
    let inst = item(&p, "game:shader:100");
    assert_eq!(inst.label, "Kept Game");
    assert!(!inst.ticked_by_default && inst.disabled_reason.is_none());
    assert!(item(&p, "game:proton:100").disabled_reason.is_some());
    // The old catalogue rows are unchanged.
    assert!(item(&p, "thumbnails").ticked_by_default);
}

#[test]
fn a_missing_library_ticks_nothing_among_the_games() {
    let (h, s) = games_home();
    let vdf = format!("\"libraryfolders\" {{ \"0\" {{ \"path\" \"{}\" }} \"1\" {{ \"path\" \"{}\" }} }}", s.display(), h.p.home.join("UnmountedDrive").display());
    fs::write(s.join("steamapps/libraryfolders.vdf"), vdf).unwrap();
    let p = prev(&h, &fake(), &[], &PreviewStore::new(PromptGate::new()));
    assert!(!item(&p, "game:shader:200").ticked_by_default);
    assert!(item(&p, "thumbnails").ticked_by_default);
}

#[test]
fn a_running_game_cannot_be_ticked_or_removed() {
    let (h, s) = games_home();
    acf(&s, "200", "Gone Game", 4 | 64);
    let store = PreviewStore::new(PromptGate::new());
    let p = prev(&h, &fake(), &[], &store);
    assert!(item(&p, "game:shader:200").disabled_reason.as_deref().unwrap().contains("running"));
    assert!(!item(&p, "game:shader:200").ticked_by_default);
    let r = run(&h, &p.token, &sel(&["game:shader:200"]), &store, &fake());
    assert!(r.is_err(), "a disabled row is refused outright: {r:?}");
    assert!(s.join("steamapps/shadercache/200/a.bin").exists());
}

#[test]
fn a_game_that_starts_after_the_preview_is_refused_at_removal() {
    let (h, s) = games_home();
    let store = PreviewStore::new(PromptGate::new());
    let p = prev(&h, &fake(), &[], &store);
    // The manifest changes between the preview and the confirm.
    acf(&s, "100", "Kept Game", 4 | 64);
    let r = run(&h, &p.token, &sel(&["game:shader:100"]), &store, &fake()).unwrap();
    assert!(r[0].skipped && !r[0].ok, "{r:?}");
    assert!(s.join("steamapps/shadercache/100/a.bin").exists());
}

#[test]
fn an_open_game_session_refuses_game_rows_at_both_steps() {
    let (h, s) = games_home();
    let store = PreviewStore::new(PromptGate::new());
    let p = prev(&h, &fake(), &[], &store);
    store.set_game_open(true);
    let r = run(&h, &p.token, &sel(&["game:shader:200", "thumbnails"]), &store, &fake()).unwrap();
    let game = r.iter().find(|x| x.id == "game:shader:200").unwrap();
    assert!(game.skipped && !game.ok);
    assert!(s.join("steamapps/shadercache/200/a.bin").exists());
    assert!(r.iter().find(|x| x.id == "thumbnails").unwrap().ok, "other rows are not held back");
    let p2 = prev(&h, &fake(), &[], &store);
    assert!(item(&p2, "game:shader:200").disabled_reason.is_some());
    assert!(!item(&p2, "game:shader:200").ticked_by_default);
}

#[test]
fn the_preview_lists_exactly_what_goes_proton_to_the_trash_shader_for_good() {
    let (h, s) = games_home();
    let pr = empty_proc();
    let store = gstore(pr.path(), fake_trash);
    let p = prev(&h, &fake(), &[], &store);
    assert_eq!(item(&p, "game:proton:200").commands[0], format!("Move to the trash: {}", s.join("steamapps/compatdata/200").display()));
    assert_eq!(item(&p, "game:shader:200").commands[0], format!("Remove for good: {}", s.join("steamapps/shadercache/200").display()));
    assert!(item(&p, "game:proton:200").to_trash && !item(&p, "game:shader:200").to_trash && !item(&p, "thumbnails").to_trash);
    let ids = ["game:shader:200", "game:proton:200"];
    let d = describe(&p.token, &sel(&ids), &store).unwrap();
    assert!(d[1].commands[0].starts_with("Move to the trash:") || d[0].commands[0].starts_with("Move to the trash:"));
    let r = run(&h, &p.token, &sel(&ids), &store, &fake()).unwrap();
    assert!(r.iter().all(|x| x.ok), "{r:?}");
    assert!(!s.join("steamapps/shadercache/200").exists(), "the shader cache is removed");
    assert!(!s.join("steamapps/compatdata/200").exists());
    assert!(s.join("steamapps/compatdata/200.trashed/pfx/drive_c/windows/a.dll").exists(), "the Proton folder was moved, not deleted");
    let moved = r.iter().find(|x| x.id == "game:proton:200").unwrap();
    assert!(moved.freed == 0 && moved.trashed > 0 && moved.message == actionlog::moved_text(moved.trashed), "{moved:?}");
    assert!(s.join("steamapps/shadercache").is_dir() && s.join("steamapps/compatdata").is_dir());
    assert!(s.join("steamapps/shadercache/100/a.bin").exists());
    assert!(s.join("steamapps/compatdata/300/pfx/drive_c/users/steamuser/Documents/g/save.sav").exists());
    assert!(s.join("steamapps/compatdata/100/pfx/drive_c/users/steamuser/Documents/a.sav").exists());
    assert!(h.p.home.join(".cache/thumbnails/a.png").exists(), "an unticked catalogue row stays");
}

#[test]
fn when_the_trash_cannot_take_a_proton_folder_it_is_refused_and_nothing_is_deleted() {
    let (h, s) = games_home();
    let pr = empty_proc();
    let store = gstore(pr.path(), refusing_trash);
    let p = prev(&h, &fake(), &[], &store);
    let r = run(&h, &p.token, &sel(&["game:proton:200"]), &store, &fake()).unwrap();
    assert!(!r[0].ok && !r[0].skipped, "{r:?}");
    assert!(r[0].message.contains("different volume") && r[0].message.contains("Nothing was deleted instead"));
    assert!(s.join("steamapps/compatdata/200/pfx/drive_c/windows/a.dll").exists());
}

#[test]
fn a_game_reinstalled_between_preview_and_confirm_is_left_alone() {
    let (h, s) = games_home();
    let pr = empty_proc();
    for how in ["manifest", "library list"] {
        let store = gstore(pr.path(), fake_trash);
        let p = prev(&h, &fake(), &[], &store);
        if how == "manifest" {
            acf(&s, "200", "Back Again", 4);
        } else {
            let vdf = format!("\"libraryfolders\" {{ \"0\" {{ \"path\" \"{}\" \"apps\" {{ \"200\" \"9\" }} }} }}", s.display());
            fs::write(s.join("steamapps/libraryfolders.vdf"), vdf).unwrap();
        }
        let r = run(&h, &p.token, &sel(&["game:shader:200", "game:proton:200"]), &store, &fake()).unwrap();
        assert!(r.iter().all(|x| x.skipped && !x.ok), "{how}: {r:?}");
        assert!(s.join("steamapps/shadercache/200/a.bin").exists() && s.join("steamapps/compatdata/200").is_dir(), "{how}");
        let _ = fs::remove_file(s.join("steamapps/appmanifest_200.acf"));
        let _ = fs::remove_file(s.join("steamapps/libraryfolders.vdf"));
    }
}

#[test]
fn odd_ids_are_listed_for_information_and_cannot_be_ticked() {
    let (h, s) = games_home();
    file(&s.join("steamapps/compatdata/0/pfx/system.reg"), 100);
    file(&s.join("steamapps/shadercache/7/a"), 100);
    file(&s.join("steamapps/compatdata/notanid/x"), 100);
    file(&s.join("steamapps/compatdata/3000000000/x"), 100);
    let pr = empty_proc();
    let store = gstore(pr.path(), fake_trash);
    let p = prev(&h, &fake(), &[], &store);
    for id in ["game:proton:0", "game:shader:7", "game:proton:notanid", "game:proton:3000000000"] {
        let it = item(&p, id);
        assert!(!it.ticked_by_default && it.disabled_reason.is_some(), "{id}");
        assert!(run(&h, &p.token, &sel(&[id]), &store, &fake()).is_err(), "{id} is refused by the plan");
    }
    assert!(s.join("steamapps/compatdata/0").is_dir());
}

#[test]
fn a_symlinked_kind_folder_makes_its_rows_information_only() {
    let (h, s) = games_home();
    let real = h.p.home.join("elsewhere-shaders");
    file(&real.join("500/a.bin"), 100);
    fs::remove_dir_all(s.join("steamapps/shadercache")).unwrap();
    std::os::unix::fs::symlink(&real, s.join("steamapps/shadercache")).unwrap();
    let pr = empty_proc();
    let store = gstore(pr.path(), fake_trash);
    let p = prev(&h, &fake(), &[], &store);
    let it = item(&p, "game:shader:500");
    assert!(it.disabled_reason.as_deref().unwrap().contains("link") && !it.ticked_by_default);
    assert!(run(&h, &p.token, &sel(&["game:shader:500"]), &store, &fake()).is_err());
    assert!(real.join("500/a.bin").exists());
    // The other kind is unaffected.
    assert!(item(&p, "game:proton:200").disabled_reason.is_none());
}

#[test]
fn a_program_using_the_prefix_blocks_removal_at_confirm() {
    let (h, s) = games_home();
    let folder = s.join("steamapps/compatdata/200");
    type Make = Box<dyn Fn(&Path)>;
    let cases: Vec<(&str, Make)> = vec![
        ("compat env", Box::new({ let f = folder.clone(); move |d| fs::write(d.join("environ"), format!("A=b\0STEAM_COMPAT_DATA_PATH={}\0", f.display())).unwrap() })),
        ("wineprefix env", Box::new({ let f = folder.clone(); move |d| fs::write(d.join("environ"), format!("WINEPREFIX={}/pfx\0", f.display())).unwrap() })),
        ("cwd", Box::new({ let f = folder.clone(); move |d| std::os::unix::fs::symlink(f.join("pfx"), d.join("cwd")).unwrap() })),
        ("exe", Box::new({ let f = folder.clone(); move |d| std::os::unix::fs::symlink(f.join("pfx/drive_c/windows/a.dll"), d.join("exe")).unwrap() })),
    ];
    for (name, make) in cases {
        let pr = empty_proc();
        let pid = pr.path().join("4321");
        fs::create_dir_all(&pid).unwrap();
        fs::write(pid.join("comm"), "wineserver\n").unwrap();
        make(&pid);
        let store = gstore(pr.path(), fake_trash);
        let p = prev(&h, &fake(), &[], &store);
        let r = run(&h, &p.token, &sel(&["game:proton:200"]), &store, &fake()).unwrap();
        assert!(r[0].skipped && !r[0].ok && r[0].message.contains("wineserver"), "{name}: {r:?}");
        assert!(folder.is_dir(), "{name}");
    }
}

#[test]
fn an_unreadable_process_blocks_only_when_its_command_line_names_the_folder() {
    use std::os::unix::fs::PermissionsExt;
    let (h, s) = games_home();
    let folder = s.join("steamapps/compatdata/200");
    for (mentions, want_skip) in [(true, true), (false, false)] {
        let pr = empty_proc();
        let pid = pr.path().join("77");
        fs::create_dir_all(&pid).unwrap();
        fs::write(pid.join("environ"), "").unwrap();
        fs::set_permissions(pid.join("environ"), fs::Permissions::from_mode(0o000)).unwrap();
        let cmd = if mentions { format!("proton\0run\0{}/pfx/x.exe\0", folder.display()) } else { "proton\0run\0other.exe\0".to_string() };
        fs::write(pid.join("cmdline"), cmd).unwrap();
        let store = gstore(pr.path(), fake_trash);
        let p = prev(&h, &fake(), &[], &store);
        let r = run(&h, &p.token, &sel(&["game:proton:200"]), &store, &fake()).unwrap();
        assert_eq!(r[0].skipped, want_skip, "{r:?}");
        if !want_skip {
            assert!(r[0].ok);
            fs::rename(format!("{}.trashed", folder.display()), &folder).unwrap();
        }
    }
}

#[test]
fn a_scan_that_runs_out_of_time_refuses() {
    let (h, s) = games_home();
    let pr = empty_proc();
    fs::create_dir_all(pr.path().join("5")).unwrap();
    let store = PreviewStore::new(PromptGate::new()).with_hooks(store::Hooks { proc_root: pr.path().to_path_buf(), trash: fake_trash, scan_budget: std::time::Duration::ZERO, ..Default::default() });
    let p = prev(&h, &fake(), &[], &store);
    let r = run(&h, &p.token, &sel(&["game:shader:200"]), &store, &fake()).unwrap();
    assert!(r[0].skipped && !r[0].ok && r[0].message.contains("could not finish"), "{r:?}");
    assert!(s.join("steamapps/shadercache/200/a.bin").exists());
}

#[test]
fn game_removal_never_follows_links_and_stays_in_its_folder() {
    let (h, s) = games_home();
    let outside = h.p.home.join("precious");
    file(&outside.join("keep.txt"), 100);
    symlink_dir(&outside, &s.join("steamapps/shadercache/200/link"));
    let store = PreviewStore::new(PromptGate::new());
    let p = prev(&h, &fake(), &[], &store);
    run(&h, &p.token, &sel(&["game:shader:200"]), &store, &fake()).unwrap();
    assert!(outside.join("keep.txt").exists());
    assert!(!s.join("steamapps/shadercache/200").exists());
}

#[test]
fn a_stored_game_item_pointing_elsewhere_is_stopped() {
    let (h, s) = games_home();
    let store = PreviewStore::new(PromptGate::new());
    let bad = |folder: PathBuf, base: PathBuf| {
        vec![Stored { id: "game:evil".into(), label: "x".into(), tier: Tier::Optional, disabled: None, busy: &[], installed_last: None, act: store::Act::Games { folders: vec![store::GameFolder { appid: "1".into(), folder, base, manifest: None, to_trash: false, expect_removed: false }] } }]
    };
    let cases = [
        (h.p.home.join(".cache/thumbnails"), s.join("steamapps/shadercache")),
        (h.p.home.join(".cache/huggingface"), h.p.home.join(".cache")),
        (s.join("steamapps/shadercache"), s.join("steamapps/shadercache")),
        (s.join("steamapps/compatdata/100"), s.join("steamapps/shadercache")),
    ];
    for (folder, base) in cases {
        let tok = store.put(bad(folder.clone(), base)).unwrap();
        let r = run(&h, &tok, &sel(&["game:evil"]), &store, &fake()).unwrap();
        assert!(!r[0].ok, "{folder:?}: {r:?}");
        assert_eq!(r[0].freed, 0);
    }
    assert!(h.p.home.join(".cache/thumbnails/a.png").exists());
    assert!(h.p.home.join(".cache/huggingface/hub/model.bin").exists());
    assert!(s.join("steamapps/compatdata/100").is_dir());
}

#[test]
fn a_protected_path_inside_steam_keeps_its_game_rows_out() {
    let (h, s) = games_home();
    let mut cfg = Config::default();
    cfg.protected_paths.push(s.join("steamapps/compatdata/300"));
    let store = PreviewStore::new(PromptGate::new());
    let p = preview_in(&h.p, &cfg, &fake(), &[], &store, &h.lock).unwrap();
    assert!(!p.items.iter().any(|i| i.id == "game:proton:300"));
    assert!(p.items.iter().any(|i| i.id == "game:proton:200"));
}

fn symlink_dir(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[test]
fn a_kind_folder_or_steamapps_turned_into_a_link_after_the_preview_is_refused() {
    let (h, s) = games_home();
    let pr = empty_proc();
    let store = gstore(pr.path(), fake_trash);
    let p = prev(&h, &fake(), &[], &store);
    let moved = h.p.home.join("moved-shaders");
    fs::rename(s.join("steamapps/shadercache"), &moved).unwrap();
    symlink_dir(&moved, &s.join("steamapps/shadercache"));
    let r = run(&h, &p.token, &sel(&["game:shader:200"]), &store, &fake()).unwrap();
    assert!(!r[0].ok, "{r:?}");
    assert!(moved.join("200/a.bin").exists());
}

#[test]
fn a_scan_for_running_games_that_runs_out_of_time_refuses() {
    let (h, s) = games_home();
    let pr = empty_proc();
    fs::create_dir_all(pr.path().join("5")).unwrap();
    // Budget zero: the very first look gives up, and the in-use check would also; the message is the running one.
    let store = PreviewStore::new(PromptGate::new()).with_hooks(store::Hooks { proc_root: pr.path().to_path_buf(), trash: fake_trash, scan_budget: std::time::Duration::ZERO, ..Default::default() });
    let p = prev(&h, &fake(), &[], &store);
    let r = run(&h, &p.token, &sel(&["game:shader:200"]), &store, &fake()).unwrap();
    assert!(r[0].skipped && r[0].message.contains("which games are running"), "{r:?}");
    assert!(s.join("steamapps/shadercache/200/a.bin").exists());
}

// ---- Flatpak parts ----

use crate::flatparts::{tests::part, Found, Place, FLAG};

/// A made-up Flatpak below the home folder: what it lists, and what its program does.
struct Flatpak {
    found: std::sync::Mutex<Found>,
    status: i32,
    said: &'static str,
    /// The references its program leaves where they are.
    leaves: Vec<&'static str>,
    calls: std::sync::Mutex<Vec<Vec<String>>>,
}

fn flatpak(h: &Home, refs: &[(&str, u64)]) -> Flatpak {
    let at = h.p.home.join("flatpak");
    let parts = refs.iter().map(|(r, size)| {
        let dir = at.join(format!("runtime/{r}/c1"));
        file(&dir.join("files/lib.so"), *size as usize);
        part(false, &format!("runtime/{r}"), None, None, *size, &dir)
    });
    let found = Found { library: true, parts: parts.collect(), places: vec![Place { user: false, main: true, path: at }] };
    Flatpak { found: found.into(), status: 0, said: "", leaves: vec![], calls: Default::default() }
}

impl Runner for Flatpak {
    fn run(&self, argv: &[String]) -> std::io::Result<crate::runner::Output> {
        let out = |status, stdout: Vec<u8>, err: &str| Ok(crate::runner::Output { status, stdout, stderr: err.as_bytes().to_vec() });
        if argv.get(1).is_some_and(|a| a == FLAG) {
            return out(0, serde_json::to_vec(&*self.found.lock().unwrap()).unwrap(), "");
        }
        if argv[0] != "flatpak" {
            return fake().run(argv);
        }
        self.calls.lock().unwrap().push(argv.to_vec());
        for p in self.found.lock().unwrap().parts.iter().filter(|p| argv.contains(&p.reference) && !self.leaves.iter().any(|l| p.reference.contains(l))) {
            fs::remove_dir_all(&p.dir).unwrap();
        }
        out(self.status, vec![], self.said)
    }
    fn stream(&self, _: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
        unreachable!()
    }
}

const PLATFORM: &str = "org.example.Platform/x86_64/40";
const GRAPHICS: &str = "org.freedesktop.Platform.GL.default/x86_64/25.08";

#[test]
fn flatpak_parts_are_the_owners_choice_and_the_sum_is_a_ceiling() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    assert!(!prev(&h, &fake(), &[], &store).items.iter().any(|i| i.id == "flatpak-parts"), "no Flatpak, no row");
    let f = flatpak(&h, &[(PLATFORM, 40_000), (GRAPHICS, 90_000)]);
    let p = prev(&h, &f, &[], &store);
    let i = item(&p, "flatpak-parts");
    assert_eq!((i.tier, i.ticked_by_default, i.size, i.upper_bound, i.prompts), (Tier::Choice, false, Some(130_000), true, 0));
    assert!(i.disabled_reason.is_none() && i.explain.ends_with("when an app needs them."));
    let d = &i.details[0];
    assert_eq!((d.name.as_str(), d.size, d.key.as_deref(), d.note.as_deref()), ("org.freedesktop.Platform.GL.default 25.08", 90_000, Some("system:runtime/org.freedesktop.Platform.GL.default/x86_64/25.08"), Some("org.freedesktop.Platform.GL.default 25.08 (x86_64)")));
    assert_eq!(i.commands, [format!("flatpak uninstall --system --noninteractive -y --no-related -- runtime/{GRAPHICS} runtime/{PLATFORM}")]);
    assert!(f.calls.lock().unwrap().is_empty(), "looking removes nothing");
    let none = flatpak(&h, &[]);
    assert_eq!(item(&prev(&h, &none, &[], &store), "flatpak-parts").disabled_reason.as_deref(), Some("Nothing to clean right now."));
    let odd = fake().reply(&["/proc/self/exe"], 1, b"", b"");
    assert!(item(&prev(&h, &odd, &[], &store), "flatpak-parts").disabled_reason.as_deref().unwrap().contains("could not read"));
}

#[test]
fn only_the_ticked_flatpak_parts_go() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let f = flatpak(&h, &[(PLATFORM, 40_000), (GRAPHICS, 90_000)]);
    let p = prev(&h, &f, &[], &store);
    let one = |exclude: &str| vec![Selection { id: "flatpak-parts".into(), exclude: vec![exclude.to_string()] }];
    assert!(describe(&p.token, &one("system:runtime/org.example.Other/x86_64/1"), &store).unwrap_err().contains("was not in the list"));
    let ticked = one(&format!("system:runtime/{GRAPHICS}"));
    let d = describe(&p.token, &ticked, &store).unwrap().remove(0);
    assert_eq!((d.commands, d.prompts), (vec![format!("flatpak uninstall --system --noninteractive -y --no-related -- runtime/{PLATFORM}")], 0));
    let r = run(&h, &p.token, &ticked, &store, &f).unwrap().remove(0);
    assert!(r.ok && r.message == "Done. The size is approximate." && r.freed >= 40_000 && r.freed < 90_000, "{r:?}");
    assert_eq!(f.calls.lock().unwrap().len(), 1);
    assert!(h.p.home.join(format!("flatpak/runtime/{GRAPHICS}/c1")).exists() && !h.p.home.join(format!("flatpak/runtime/{PLATFORM}/c1")).exists());
    let log = fs::read_to_string(actionlog::log_path(&h.p)).unwrap();
    assert!(log.contains(&format!("flatpak-parts: system:runtime/{PLATFORM}")) && !log.contains(GRAPHICS), "{log}");
}

#[test]
fn a_flatpak_part_that_is_needed_updated_or_in_the_middle_of_something_stays() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let f = flatpak(&h, &[(PLATFORM, 40_000), (GRAPHICS, 90_000), ("org.example.Codecs/x86_64/2", 5000)]);
    let p = prev(&h, &f, &[], &store);
    // Since the list was made: an app that runs on the platform, and a new version of the codecs.
    let meta = h.p.home.join("flatpak/app/org.example.Viewer/x86_64/stable/active/metadata");
    file(&meta, 1);
    fs::write(&meta, format!("[Application]\nname=org.example.Viewer\nruntime={PLATFORM}\n")).unwrap();
    f.found.lock().unwrap().parts[2].dir.set_file_name("c2");
    let r = run(&h, &p.token, &sel(&["flatpak-parts"]), &store, &f).unwrap().remove(0);
    assert!(r.ok, "{r:?}");
    assert_eq!(r.message, "Done. The size is approximate. Left alone: org.example.Codecs 2 (it is needed again, or already gone), org.example.Platform 40 (org.example.Viewer runs on it).");
    assert_eq!(f.calls.lock().unwrap()[0][7..], [format!("runtime/{GRAPHICS}")]);
    // Flatpak is at work: nothing is started.
    let hooks = store::Hooks { root: h.p.home.join("pc"), ..Default::default() };
    file(&hooks.root.join("proc/77/cmdline"), 1);
    let store = PreviewStore::new(PromptGate::new()).with_hooks(hooks.clone());
    let p = prev(&h, &f, &[], &store);
    fs::write(hooks.root.join("proc/77/cmdline"), "flatpak\0update\0").unwrap();
    let r = run(&h, &p.token, &sel(&["flatpak-parts"]), &store, &f).unwrap().remove(0);
    assert!(r.skipped && r.message.starts_with("Flatpak is installing"), "{r:?}");
    assert!(item(&prev(&h, &f, &[], &store), "flatpak-parts").disabled_reason.is_some());
    assert_eq!(f.calls.lock().unwrap().len(), 1);
}

#[test]
fn what_flatpak_did_not_remove_is_said() {
    let h = home();
    let store = PreviewStore::new(PromptGate::new());
    let go = |f: &Flatpak| {
        let p = prev(&h, f, &[], &store);
        run(&h, &p.token, &sel(&["flatpak-parts"]), &store, f).unwrap().remove(0)
    };
    let no = Flatpak { status: 1, said: "Info: applications using the runtime\nWarning: something\nError: Failed to uninstall org.example.Platform: Flatpak system operation Uninstall not allowed for user\nerror: There were one or more errors\n", leaves: vec!["org"], ..flatpak(&h, &[(PLATFORM, 40_000)]) };
    let r = go(&no);
    assert!(!r.ok && r.freed == 0);
    assert_eq!(r.message, "The system does not let this account remove parts that are installed for everyone. Nothing was removed.\nError: Failed to uninstall org.example.Platform: Flatpak system operation Uninstall not allowed for user");
    let half = Flatpak { status: 1, said: "error: boom", leaves: vec!["GL.default"], ..flatpak(&h, &[(PLATFORM, 40_000), (GRAPHICS, 90_000)]) };
    let r = go(&half);
    assert!(!r.ok && r.freed >= 40_000 && r.freed < 90_000);
    assert_eq!(r.message, "Flatpak stopped before it was done. 1 part is still there.\nerror: boom");
    // "Done" from the tool is not taken for it.
    let lies = Flatpak { leaves: vec!["org"], ..flatpak(&h, &[(PLATFORM, 40_000)]) };
    assert!(!go(&lies).ok);
    // With snapshots of the drive the space is not back yet, and the technical line stays last.
    let store = PreviewStore::new(PromptGate::new()).with_hooks(store::Hooks { snapshots: |_, _| Some(vec![shelf_on(&std::env::temp_dir().to_string_lossy())]), ..Default::default() });
    let half = Flatpak { status: 1, said: "error: boom", leaves: vec!["GL.default"], ..flatpak(&h, &[(PLATFORM, 40_000), (GRAPHICS, 90_000)]) };
    let p = prev(&h, &half, &[], &store);
    let r = run(&h, &p.token, &sel(&["flatpak-parts"]), &store, &half).unwrap().remove(0);
    assert_eq!(r.held, Held::May);
    assert_eq!(r.message, "Flatpak stopped before it was done. 1 part is still there. Your snapshots may still hold it; if so, the space comes back as they are deleted.\nerror: boom");
}
