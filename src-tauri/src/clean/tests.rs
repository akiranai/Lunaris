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
    let lock = root.join("db.lck");
    Home { _d: d, p, lock }
}

fn fake() -> FakeRunner {
    FakeRunner::new()
        .reply(&["gio", "version"], 0, b"2.80\n", b"")
        .reply(&["paccache", "-dk2"], 0, &fx("paccache-dk2.txt"), b"")
        .reply(&["paccache", "-duk0"], 0, &fx("paccache-duk0.txt"), b"")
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
fn missing_folders_hidden() {
    let h = home();
    let p = prev(&h, &fake(), &[], &PreviewStore::new(PromptGate::new()));
    for gone in ["uv", "pnpm", "npm", "go-build", "spotify", "gpu-shaders", "zen", "brave"] {
        assert!(!p.items.iter().any(|i| i.id == gone), "{gone} should be hidden");
    }
    assert!(p.items.iter().any(|i| i.id == "aur-builds"));
}

#[test]
fn trash_is_hidden_without_a_tool() {
    let h = home();
    let r = FakeRunner::new();
    let p = prev(&h, &r, &[], &PreviewStore::new(PromptGate::new()));
    assert!(!p.items.iter().any(|i| i.id == "trash"));
    let r = FakeRunner::new().reply(&["trash-empty", "--version"], 0, b"", b"");
    let p = prev(&h, &r, &[], &PreviewStore::new(PromptGate::new()));
    assert_eq!(item(&p, "trash").commands, ["trash-empty -f"]);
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
    assert_eq!(o.commands, ["/usr/bin/pkexec /usr/bin/pacman -Rn --noconfirm -- lib32-barlib libfoo-extra zzz-old-tool gtk2-compat"]);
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
    assert_eq!(pkexec_calls(&r), vec![elevate::paccache_keep2(), elevate::paccache_uninstalled(), elevate::remove_packages(&names).unwrap(), elevate::vacuum_journal()]);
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
    let want = elevate::remove_packages(&["lib32-barlib".to_string(), "zzz-old-tool".to_string()]).unwrap();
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
        vec![elevate::paccache_keep2(), elevate::remove_packages(&names).unwrap()],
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
            Ok(crate::runner::Output { status: 0, stdout: vec![], stderr: vec![] })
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
        let evil = vec![Stored { id: "evil".into(), label: "evil".into(), tier: Tier::Optional, disabled: None, busy: &[], act: store::Act::Contents { roots: vec![root.clone()] } }];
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
    let res = run(&h, &p.token, &sel(&["trash"]), &store, &r).unwrap();
    assert!(res[0].ok);
    assert!(r.calls().contains(&vec!["gio".to_string(), "trash".to_string(), "--empty".to_string()]));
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
    let want: u64 = ["pkg-cache", "orphans", "aur-builds", "thumbnails", "trash"].iter().filter_map(|i| item(&p, i).size).sum();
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
fn absurd_sizes_saturate_instead_of_overflowing() {
    let h = home();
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
fn the_trash_size_is_marked_at_least_and_read_tools_run_in_the_c_locale() {
    let h = home();
    let r = fake();
    let store = PreviewStore::new(PromptGate::new());
    let p = prev(&h, &r, &[], &store);
    assert!(item(&p, "trash").at_least && !item(&p, "trash").upper_bound);
    assert!(!item(&p, "thumbnails").at_least);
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
    let (items, stored) = build_inner(&h.p, &Config::default(), &r, &[], &h.lock, &|_| true, true);
    assert!(!items.is_empty() && items.iter().all(|i| i.tier == Tier::Leftover), "{:?}", items.iter().map(|i| &i.id).collect::<Vec<_>>());
    assert_eq!(items.len(), stored.len());
    assert!(!items.iter().any(|i| i.id == "pip" || i.id == "firefox"));
    let (all, _) = build_inner(&h.p, &Config::default(), &r, &[], &h.lock, &|_| true, false);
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

// ---- game leftovers ----

fn fake_trash(p: &Path) -> Result<(), String> {
    fs::rename(p, format!("{}.trashed", p.display())).map_err(|e| e.to_string())
}

fn refusing_trash(_: &Path) -> Result<(), String> {
    Err("That item is on a different volume than your trash, so Lunaris cannot move it safely.".into())
}

/// A store whose process folder is an empty one (no real programs in the way) and whose trash is a rename.
fn gstore(proc: &Path, trash: fn(&Path) -> Result<(), String>) -> PreviewStore {
    PreviewStore::new(PromptGate::new()).with_hooks(store::Hooks { proc_root: proc.to_path_buf(), trash, scan_budget: std::time::Duration::from_secs(2) })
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
    let ids = ["game:shader:200", "game:proton:200"];
    let d = describe(&p.token, &sel(&ids), &store).unwrap();
    assert!(d[1].commands[0].starts_with("Move to the trash:") || d[0].commands[0].starts_with("Move to the trash:"));
    let r = run(&h, &p.token, &sel(&ids), &store, &fake()).unwrap();
    assert!(r.iter().all(|x| x.ok), "{r:?}");
    assert!(!s.join("steamapps/shadercache/200").exists(), "the shader cache is removed");
    assert!(!s.join("steamapps/compatdata/200").exists());
    assert!(s.join("steamapps/compatdata/200.trashed/pfx/drive_c/windows/a.dll").exists(), "the Proton folder was moved, not deleted");
    assert!(r.iter().find(|x| x.id == "game:proton:200").unwrap().message.contains("trash"));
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
    let store = PreviewStore::new(PromptGate::new()).with_hooks(store::Hooks { proc_root: pr.path().to_path_buf(), trash: fake_trash, scan_budget: std::time::Duration::ZERO });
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
        vec![Stored { id: "game:evil".into(), label: "x".into(), tier: Tier::Optional, disabled: None, busy: &[], act: store::Act::Games { folders: vec![store::GameFolder { appid: "1".into(), folder, base, manifest: None, to_trash: false, expect_removed: false }] } }]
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
    let store = PreviewStore::new(PromptGate::new()).with_hooks(store::Hooks { proc_root: pr.path().to_path_buf(), trash: fake_trash, scan_budget: std::time::Duration::ZERO });
    let p = prev(&h, &fake(), &[], &store);
    let r = run(&h, &p.token, &sel(&["game:shader:200"]), &store, &fake()).unwrap();
    assert!(r[0].skipped && r[0].message.contains("which games are running"), "{r:?}");
    assert!(s.join("steamapps/shadercache/200/a.bin").exists());
}
