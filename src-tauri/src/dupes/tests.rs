use super::find::{find, Progress};
use super::*;
use crate::scan::Entry;
use crate::trashcan::{Env, Tree, Trasher};
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

fn limits() -> Limits {
    Limits { min_size: 100, max_files: MAX_FILES, pause: Duration::ZERO }
}

fn put(dir: &Path, name: &str, byte: u8, len: usize) -> PathBuf {
    let p = dir.join(name);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, vec![byte; len]).unwrap();
    p
}

fn run(root: &Path, protected: &[PathBuf], l: &Limits) -> find::Found {
    find(root, protected, &Trashes::default(), l, &AtomicBool::new(false), &Progress::default())
}

fn names(g: &Group) -> Vec<String> {
    g.copies.iter().map(|c| c.path.file_name().unwrap().to_string_lossy().into_owned()).collect()
}

#[test]
fn identical_files_are_grouped_and_the_biggest_waste_comes_first() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "a/photo.raw", 1, 5000);
    put(t.path(), "b/photo-copy.raw", 1, 5000);
    put(t.path(), "c/photo-copy2.raw", 1, 5000);
    put(t.path(), "a/song.flac", 2, 9000);
    put(t.path(), "b/song.flac", 2, 9000);
    put(t.path(), "a/unique.bin", 3, 7000);
    let f = run(t.path(), &[], &limits());
    assert_eq!(f.groups.len(), 2);
    // 5000 x 2 extra = 10,000 beats 9000 x 1.
    assert_eq!((f.groups[0].size, f.groups[0].copies.len(), f.groups[0].wasted()), (5000, 3, 10_000));
    assert_eq!((f.groups[1].size, f.groups[1].wasted()), (9000, 9000));
    assert_eq!(names(&f.groups[1]), ["song.flac", "song.flac"]);
    assert_eq!(f.groups[0].hash.len(), 64);
    assert!(!f.capped && !f.cancelled);
}

#[test]
fn small_files_are_not_looked_at() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "a", 1, 50);
    put(t.path(), "b", 1, 50);
    assert!(run(t.path(), &[], &limits()).groups.is_empty());
    // The real limit is 1 MiB.
    put(t.path(), "c", 7, (MIN_SIZE - 1) as usize);
    put(t.path(), "d", 7, (MIN_SIZE - 1) as usize);
    assert!(run(t.path(), &[], &Limits { pause: Duration::ZERO, ..Limits::default() }).groups.is_empty());
    put(t.path(), "e", 7, MIN_SIZE as usize);
    put(t.path(), "f", 7, MIN_SIZE as usize);
    assert_eq!(run(t.path(), &[], &Limits { pause: Duration::ZERO, ..Limits::default() }).groups.len(), 1);
}

#[test]
fn hard_links_are_one_file_not_duplicates() {
    let t = tempfile::tempdir().unwrap();
    let a = put(t.path(), "a/big.iso", 4, 6000);
    fs::hard_link(&a, t.path().join("b-link.iso")).unwrap();
    fs::create_dir_all(t.path().join("c")).unwrap();
    fs::hard_link(&a, t.path().join("c/another-link.iso")).unwrap();
    assert!(run(t.path(), &[], &limits()).groups.is_empty(), "three names for one file");
    // A real copy next to them is a duplicate, and the group holds one of the linked names plus the copy.
    put(t.path(), "d/copy.iso", 4, 6000);
    let f = run(t.path(), &[], &limits());
    assert_eq!(f.groups.len(), 1);
    assert_eq!(f.groups[0].copies.len(), 2);
}

#[test]
fn same_size_but_different_content_is_not_a_duplicate_even_when_the_start_matches() {
    let t = tempfile::tempdir().unwrap();
    let mut a = vec![9u8; 200_000];
    let mut b = a.clone();
    a[150_000] = 1;
    b[150_000] = 2;
    fs::write(t.path().join("a.bin"), &a).unwrap();
    fs::write(t.path().join("b.bin"), &b).unwrap();
    fs::write(t.path().join("c.bin"), vec![8u8; 200_000]).unwrap();
    assert!(run(t.path(), &[], &limits()).groups.is_empty());
    fs::write(t.path().join("d.bin"), &a).unwrap();
    let f = run(t.path(), &[], &limits());
    assert_eq!(f.groups.len(), 1);
    assert_eq!(names(&f.groups[0]), ["a.bin", "d.bin"]);
}

#[test]
fn links_are_never_followed_and_a_loop_cannot_hang_the_walk() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "d/one", 5, 4000);
    put(t.path(), "d/two", 5, 4000);
    symlink(t.path().join("d/one"), t.path().join("d/link-to-one")).unwrap();
    symlink(t.path(), t.path().join("d/loop")).unwrap();
    symlink("..", t.path().join("d/up")).unwrap();
    // A link to a folder outside the scanned one, holding a third copy.
    let outside = tempfile::tempdir().unwrap();
    put(outside.path(), "third", 5, 4000);
    symlink(outside.path(), t.path().join("d/out")).unwrap();
    let f = run(&t.path().join("d"), &[], &limits());
    assert_eq!(f.groups.len(), 1);
    assert_eq!(f.groups[0].copies.len(), 2, "neither the link to a file nor the folder links add copies");
}

#[test]
fn an_unreadable_file_is_left_out_and_counted() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "a", 6, 3000);
    let b = put(t.path(), "b", 6, 3000);
    put(t.path(), "c", 6, 3000);
    fs::set_permissions(&b, fs::Permissions::from_mode(0o000)).unwrap();
    let f = run(t.path(), &[], &limits());
    assert_eq!(f.groups.len(), 1);
    assert_eq!(names(&f.groups[0]), ["a", "c"]);
    assert_eq!(f.unreadable, 1);
    fs::set_permissions(&b, fs::Permissions::from_mode(0o644)).unwrap();
}

#[test]
fn the_file_limit_stops_the_walk_and_says_so() {
    let t = tempfile::tempdir().unwrap();
    for i in 0..8 {
        put(t.path(), &format!("f{i}"), 1, 3000);
    }
    let f = run(t.path(), &[], &Limits { max_files: 5, ..limits() });
    assert!(f.capped);
    assert!(f.groups.iter().map(|g| g.copies.len()).sum::<usize>() <= 5);
    assert!(!run(t.path(), &[], &limits()).capped);
}

#[test]
fn protected_folders_are_skipped() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "docs/a", 1, 3000);
    put(t.path(), "models/b", 1, 3000);
    put(t.path(), "models/deep/c", 1, 3000);
    let f = run(t.path(), &[t.path().join("models")], &limits());
    assert!(f.groups.is_empty(), "the one copy outside the protected folder has no twin");
}

// ---- the trash: a copy in it is on its way out, so it is neither looked at nor counted on ----

#[test]
fn a_copy_in_the_trash_is_not_a_copy() {
    let t = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(t.path()).unwrap();
    put(&home, "Documents/photo.raw", 1, 5000);
    put(&home, ".local/share/Trash/files/photo.raw", 1, 5000);
    let store = Arc::new(DupeStore::default());
    store.start(&home, &home, vec![], limits()).unwrap();
    store.wait_until_idle();
    assert_eq!(store.results(&home).total_groups, 0, "the real file has no other copy to keep");
    assert_eq!(store.status(&home).files_found, 1, "the trash is not even walked");
    // Picking the trash itself is refused too: every file in it would look like a spare copy.
    let err = store.start(&home.join(".local/share/Trash"), &home, vec![], limits()).unwrap_err();
    assert!(err.contains("in the trash"), "{err}");
    assert!(store.start(&home.join(".local/share/Trash/files"), &home, vec![], limits()).is_err());
}

#[test]
fn a_copy_in_the_trash_can_never_be_the_one_that_stays() {
    let t = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(t.path()).unwrap().join("home");
    let real = put(&home, "Documents/photo.raw", 1, 5000);
    put(&home, ".local/share/Trash/files/photo.raw", 1, 5000);
    let store = DupeStore::default();
    // Findings that hold a trashed copy anyway (it was moved there while the check ran, say).
    store.install_for_test(run(&home, &[], &limits()));
    let (env, state) = (Env::new(home.clone(), vec![], ""), tempfile::tempdir().unwrap());
    let paths = crate::paths::Paths::under(state.path());
    let one = vec![real.to_string_lossy().into_owned()];
    let err = store.remove_preview(&one, &env, &NullTree).unwrap_err();
    assert!(err.contains("in the trash"), "{err}");
    // The trashed copy itself cannot be picked either.
    let trashed = vec![home.join(".local/share/Trash/files/photo.raw").to_string_lossy().into_owned()];
    assert!(store.remove_preview(&trashed, &env, &NullTree).unwrap_err().contains("already in the trash"));
    // A request made before that is looked at again when it is confirmed.
    store.state().pending = Some(remove::Pending::for_test("tok", vec![real.clone()]));
    let done = store.remove_confirm("tok", &env, &NullTree, &MoveTrasher(home.join("moved")), &paths, 1_800_000_000).unwrap();
    assert_eq!((done.moved, done.skipped.len()), (0, 1));
    assert!(done.skipped[0].reason.contains("no other copy"), "{}", done.skipped[0].reason);
    assert!(real.exists());
}

#[test]
fn model_files_are_never_listed_as_duplicates() {
    use crate::scan::models::{testing::model, MODEL_MIN};
    let t = tempfile::tempdir().unwrap();
    model(&t.path().join("a/base.gguf"), MODEL_MIN);
    model(&t.path().join("b/base-copy.gguf"), MODEL_MIN);
    model(&t.path().join("a/film.mkv"), 5000);
    model(&t.path().join("b/film.mkv"), 5000);
    let f = run(t.path(), &[], &limits());
    assert_eq!(f.groups.iter().map(names).collect::<Vec<_>>(), [["film.mkv", "film.mkv"]]);
}

#[test]
fn nothing_of_a_model_store_is_listed_as_a_duplicate() {
    let t = tempfile::tempdir().unwrap();
    let a = crate::scan::models::testing::store(&t.path().join("hub/models--a--b"));
    let b = crate::scan::models::testing::store(&t.path().join("hub/models--a--c"));
    fs::copy(a.join("blobs/0a1b"), t.path().join("copy.bin")).unwrap();
    for root in [t.path().to_path_buf(), a.clone(), b.join("blobs"), t.path().join("hub")] {
        assert!(run(&root, &[], &limits()).groups.is_empty(), "{root:?}");
    }
    fs::copy(a.join("blobs/0a1b"), t.path().join("copy-2.bin")).unwrap();
    assert_eq!(names(&run(t.path(), &[], &limits()).groups[0]), ["copy-2.bin", "copy.bin"]);
}

#[test]
fn cancel_stops_between_chunks_and_throws_the_findings_away() {
    let t = tempfile::tempdir().unwrap();
    for i in 0..4 {
        put(t.path(), &format!("big{i}"), 1, 6 << 20);
    }
    let home = t.path().to_path_buf();
    let store = Arc::new(DupeStore::default());
    // The pause makes the check slow enough to catch.
    store.start(&home, &home, vec![], Limits { min_size: 100, max_files: MAX_FILES, pause: Duration::from_millis(100) }).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    store.cancel();
    store.wait_until_idle();
    let s = store.status(&home);
    assert_eq!(s.state, "cancelled");
    assert_eq!(s.groups, 0);
    assert!(store.results(&home).groups.is_empty());
    // Cancelling before the work begins is the same.
    let c = AtomicBool::new(true);
    assert!(find(t.path(), &[], &Trashes::default(), &limits(), &c, &Progress::default()).cancelled);
}

// ---- starting: the folder is checked whoever asks ----

struct Dialog(Option<PathBuf>);
impl FolderDialog for Dialog {
    fn choose(&self) -> Option<PathBuf> {
        self.0.clone()
    }
}

#[test]
fn a_cancelled_folder_dialog_starts_nothing() {
    let t = tempfile::tempdir().unwrap();
    let store = Arc::new(DupeStore::default());
    assert_eq!(store.pick_and_start(&Dialog(None), t.path(), vec![], limits()), Ok(false));
    assert_eq!(store.status(t.path()).state, "idle");
}

#[test]
fn only_a_real_unprotected_folder_inside_home_is_accepted() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    fs::create_dir_all(home.join("stuff")).unwrap();
    fs::create_dir_all(home.join("models/inner")).unwrap();
    let outside = t.path().join("elsewhere");
    fs::create_dir_all(&outside).unwrap();
    symlink(&outside, home.join("sneaky")).unwrap();
    symlink(&home, outside.join("back")).unwrap();
    let prot = vec![home.join("models")];
    assert!(validate_root(&home.join("stuff"), &home, &prot).is_ok());
    assert!(validate_root(&home, &home, &prot).is_ok());
    assert_eq!(validate_root(&outside, &home, &prot), Err(NOT_INSIDE_HOME.to_string()));
    assert_eq!(validate_root(&home.join("sneaky"), &home, &prot), Err(A_LINK.to_string()));
    assert_eq!(validate_root(&home.join("models"), &home, &prot), Err(PROTECTED.to_string()));
    assert_eq!(validate_root(&home.join("models/inner"), &home, &prot), Err(PROTECTED.to_string()));
    assert_eq!(validate_root(Path::new("relative"), &home, &prot), Err(NOT_A_FOLDER.to_string()));
    assert_eq!(validate_root(&home.join("missing"), &home, &prot), Err(NOT_A_FOLDER.to_string()));
    assert_eq!(validate_root(&outside.join("back/stuff"), &home, &prot).unwrap(), fs::canonicalize(home.join("stuff")).unwrap());
    let f = put(&home, "file.txt", 1, 10);
    assert_eq!(validate_root(&f, &home, &prot), Err(NOT_A_FOLDER.to_string()));
}

#[test]
fn a_second_check_is_refused_while_one_runs() {
    let t = tempfile::tempdir().unwrap();
    for i in 0..3 {
        put(t.path(), &format!("big{i}"), 1, 6 << 20);
    }
    let store = Arc::new(DupeStore::default());
    store.start(t.path(), t.path(), vec![], Limits { min_size: 100, max_files: MAX_FILES, pause: Duration::from_millis(100) }).unwrap();
    assert_eq!(store.start(t.path(), t.path(), vec![], limits()), Err(BUSY.to_string()));
    assert_eq!(store.pick_and_start(&Dialog(Some(t.path().to_path_buf())), t.path(), vec![], limits()), Err(BUSY.to_string()));
    store.cancel();
    store.wait_until_idle();
}

// ---- removing ----

struct NullTree;
impl Tree for NullTree {
    fn lookup(&self, _: &Path) -> Option<Entry> {
        None
    }
    fn forget(&self, _: &Path) {}
}

/// "Trashes" by renaming into a folder of the test, after the same real-file-system checks as the real one.
struct MoveTrasher(PathBuf);
impl Trasher for MoveTrasher {
    fn resolve(&self, path: &Path, kind: crate::scan::NodeKind, env: &Env) -> Result<PathBuf, String> {
        crate::trashcan::resolve_real(path, kind, env)
    }
    fn trash(&self, path: &Path) -> Result<(), String> {
        fs::create_dir_all(&self.0).map_err(|e| e.to_string())?;
        let n = fs::read_dir(&self.0).unwrap().count();
        fs::rename(path, self.0.join(format!("{n}-{}", path.file_name().unwrap().to_string_lossy()))).map_err(|e| e.to_string())
    }
}

struct World {
    _t: tempfile::TempDir,
    home: PathBuf,
    state: tempfile::TempDir,
    store: Arc<DupeStore>,
    env: Env,
    trash: PathBuf,
}

impl World {
    /// A home with a group of three copies (`a`, `b`, `c`) and a group of two (`x`, `y`), already checked.
    fn new() -> World {
        let t = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(t.path()).unwrap().join("home");
        for n in ["a", "b", "c"] {
            put(&home, &format!("d/{n}"), 1, 5000);
        }
        put(&home, "d/x", 2, 4000);
        put(&home, "e/y", 2, 4000);
        let store = Arc::new(DupeStore::default());
        store.start(&home, &home, vec![], limits()).unwrap();
        store.wait_until_idle();
        let env = Env::new(home.clone(), vec![], "");
        let trash = home.parent().unwrap().join("trash");
        World { _t: t, home, state: tempfile::tempdir().unwrap(), store, env, trash }
    }
    fn p(&self, rel: &str) -> String {
        self.home.join(rel).to_string_lossy().into_owned()
    }
    fn preview(&self, rel: &[&str]) -> Result<RemovePreview, String> {
        self.store.remove_preview(&rel.iter().map(|r| self.p(r)).collect::<Vec<_>>(), &self.env, &NullTree)
    }
    fn confirm(&self, tok: &str) -> Result<RemoveDone, String> {
        self.store.remove_confirm(tok, &self.env, &NullTree, &MoveTrasher(self.trash.clone()), &crate::paths::Paths::under(self.state.path()), 1_800_000_000)
    }
    fn log(&self) -> String {
        fs::read_to_string(crate::actionlog::log_path(&crate::paths::Paths::under(self.state.path()))).unwrap_or_default()
    }
}

#[test]
fn removing_extra_copies_moves_them_to_the_trash_keeps_one_and_logs_it() {
    let w = World::new();
    let r = w.store.results(&w.home);
    assert_eq!(r.total_groups, 2);
    assert_eq!(r.groups[0].copies.len(), 3, "the group with the most waste first");
    let pv = w.preview(&["d/b", "d/c"]).unwrap();
    assert_eq!((pv.files.len(), pv.total_bytes, pv.groups), (2, 10_000, 1));
    let done = w.confirm(&pv.token).unwrap();
    assert_eq!((done.moved, done.freed_bytes), (2, 10_000));
    assert!(done.skipped.is_empty());
    assert!(w.home.join("d/a").exists() && !w.home.join("d/b").exists() && !w.home.join("d/c").exists());
    assert_eq!(fs::read_dir(&w.trash).unwrap().count(), 2);
    assert_eq!(w.log().lines().filter(|l| l.contains("\"ok\":true")).count(), 2);
    // The group with a single copy left is no longer a duplicate; the other group is untouched.
    assert_eq!(w.store.results(&w.home).total_groups, 1);
    assert_eq!(w.store.status(&w.home).groups, 1);
}

#[test]
fn the_backend_never_lets_every_copy_of_a_group_go() {
    let w = World::new();
    assert_eq!(w.preview(&["d/a", "d/b", "d/c"]), Err(remove::KEEP_ONE.to_string()));
    assert_eq!(w.preview(&["d/x", "e/y"]), Err(remove::KEEP_ONE.to_string()));
    // Two groups at once, each keeping one, is fine.
    assert!(w.preview(&["d/a", "d/b", "d/x"]).is_ok());
    assert!(w.home.join("d/a").exists() && w.home.join("d/x").exists(), "a refused preview moves nothing");
}

#[test]
fn the_last_copy_is_protected_even_when_the_others_were_removed_since() {
    let w = World::new();
    let first = w.preview(&["d/a", "d/b"]).unwrap();
    w.confirm(&first.token).unwrap();
    // Only c is left of the group: it is no longer a duplicate and cannot be selected at all.
    assert!(w.preview(&["d/c"]).is_err());
    assert!(w.home.join("d/c").exists());
}

#[test]
fn the_last_copy_is_protected_when_the_kept_one_vanishes_before_the_confirm() {
    let w = World::new();
    let pv = w.preview(&["d/b", "d/c"]).unwrap();
    // After the preview, the only copy that was to stay is deleted by someone else.
    fs::remove_file(w.home.join("d/a")).unwrap();
    let done = w.confirm(&pv.token).unwrap();
    assert_eq!(done.moved, 0);
    assert_eq!(done.skipped.len(), 2);
    assert!(done.skipped[0].reason.contains("no other copy"));
    assert!(w.home.join("d/b").exists() && w.home.join("d/c").exists(), "both survive");
}

#[test]
fn a_file_changed_between_the_check_and_the_confirm_is_skipped_and_reported() {
    let w = World::new();
    let pv = w.preview(&["d/b", "d/c"]).unwrap();
    // Same size, different content.
    fs::write(w.home.join("d/b"), vec![9u8; 5000]).unwrap();
    let done = w.confirm(&pv.token).unwrap();
    assert_eq!(done.moved, 1);
    assert_eq!(done.skipped.len(), 1);
    assert_eq!(done.skipped[0].name, "b");
    assert!(done.skipped[0].reason.contains("changed"));
    assert!(w.home.join("d/b").exists() && !w.home.join("d/c").exists());
    assert!(w.log().contains("Duplicate finder skipped it"));
}

#[test]
fn a_file_replaced_by_a_hard_link_or_a_bigger_file_is_skipped() {
    let w = World::new();
    let pv = w.preview(&["d/b", "d/c"]).unwrap();
    fs::remove_file(w.home.join("d/b")).unwrap();
    fs::hard_link(w.home.join("d/a"), w.home.join("d/b")).unwrap();
    fs::write(w.home.join("d/c"), vec![1u8; 5001]).unwrap();
    let done = w.confirm(&pv.token).unwrap();
    assert_eq!(done.moved, 0);
    assert_eq!(done.skipped.len(), 2);
    assert!(w.home.join("d/a").exists() && w.home.join("d/b").exists() && w.home.join("d/c").exists());
}

#[test]
fn a_changed_keeper_means_nothing_of_the_group_is_moved() {
    let w = World::new();
    let pv = w.preview(&["d/a", "d/b"]).unwrap();
    fs::write(w.home.join("d/c"), vec![0u8; 5000]).unwrap();
    let done = w.confirm(&pv.token).unwrap();
    assert_eq!(done.moved, 0);
    assert!(done.skipped.iter().all(|s| s.reason.contains("no other copy")));
}

#[test]
fn only_files_of_the_findings_can_be_selected_and_the_token_is_good_once() {
    let w = World::new();
    put(&w.home, "d/other.txt", 3, 10);
    assert!(w.preview(&["d/other.txt"]).is_err());
    assert!(w.preview(&[]).is_err());
    assert!(w.store.remove_preview(&["relative/a".into()], &w.env, &NullTree).is_err());
    assert!(w.preview(&["d/b", "d/b"]).is_err(), "the same file twice");
    let pv = w.preview(&["d/b"]).unwrap();
    assert!(w.confirm("not-the-token").is_err());
    assert_eq!(w.confirm(&pv.token), Err(remove::EXPIRED.to_string()), "a wrong try used it up");
    let pv = w.preview(&["d/b"]).unwrap();
    assert_eq!(w.confirm(&pv.token).unwrap().moved, 1);
    assert_eq!(w.confirm(&pv.token), Err(remove::EXPIRED.to_string()));
}

#[test]
fn a_new_check_or_leaving_the_page_cancels_a_waiting_request() {
    let w = World::new();
    let pv = w.preview(&["d/b"]).unwrap();
    w.store.clear();
    assert_eq!(w.confirm(&pv.token), Err(remove::EXPIRED.to_string()));
    assert!(w.home.join("d/b").exists());
    assert_eq!(w.store.status(&w.home).state, "idle");
    assert!(w.preview(&["d/b"]).is_err(), "no finished check any more");
}

#[test]
fn protected_files_and_files_outside_home_cannot_be_selected() {
    let w = World::new();
    let mut env = Env::new(w.home.clone(), vec![w.home.join("e")], "");
    let err = w.store.remove_preview(&[w.p("d/x")], &env, &NullTree);
    assert!(err.is_ok(), "d/x is not in a protected folder");
    let err = w.store.remove_preview(&[w.p("e/y")], &env, &NullTree).unwrap_err();
    assert!(err.contains("protected"), "{err}");
    env.home = w.home.join("d");
    let err = w.store.remove_preview(&[w.p("e/y")], &env, &NullTree).unwrap_err();
    assert!(err.contains("outside your home"), "{err}");
}

#[test]
fn status_reports_progress_and_plain_notes() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "only", 1, 3000);
    let store = Arc::new(DupeStore::default());
    store.start(t.path(), t.path(), vec![], limits()).unwrap();
    store.wait_until_idle();
    let s = store.status(t.path());
    assert_eq!((s.state, s.groups, s.wasted_bytes), ("done", 0, 0));
    assert_eq!(s.note.as_deref(), Some(NOTHING));
    assert_eq!(s.folder, "~");
    assert_eq!(s.files_found, 1);
}

// ---- fix round: a FIFO swapped in must not hang the worker ----

fn promptly<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(3)).ok()
}

#[test]
fn a_fifo_swapped_in_after_the_walk_is_refused_without_blocking() {
    let t = tempfile::tempdir().unwrap();
    let p = put(t.path(), "victim", 1, 4000);
    let md = fs::symlink_metadata(&p).unwrap();
    fs::remove_file(&p).unwrap();
    let c = std::ffi::CString::new(p.to_string_lossy().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o644) }, 0);
    let p2 = p.clone();
    let id = (std::os::unix::fs::MetadataExt::dev(&md), std::os::unix::fs::MetadataExt::ino(&md));
    let r = promptly(move || matches!(find::hash_file(&p2, None, 4000, Some(id), &AtomicBool::new(false), None, Duration::ZERO), find::Hashed::Unreadable));
    assert_eq!(r, Some(true), "the open must return at once and the file must be refused");
}

// ---- fix round: one index, own counters, symlinked home, links, display paths ----

fn synthetic(groups: usize, per: usize) -> find::Found {
    let groups = (0..groups)
        .map(|g| Group {
            size: 1_000_000 + g as u64,
            hash: format!("{g:064x}"),
            copies: (0..per).map(|c| find::Copy { path: PathBuf::from(format!("/h/g{g}/c{c}")), size: 1_000_000 + g as u64, mtime_s: 1, atime_s: 1, dev: 1, ino: (g * per + c) as u64, nlink: 1, on_disk: None }).collect(),
        })
        .collect();
    find::Found { groups, ..Default::default() }
}

#[test]
fn copies_that_are_the_same_blocks_free_nothing_and_what_is_not_known_is_a_ceiling() {
    let group = |on: &[Option<(u64, bool)>]| {
        let mut g = synthetic(1, on.len()).groups.remove(0);
        g.copies.iter_mut().zip(on).for_each(|(c, o)| c.on_disk = o.map(|(place, alone)| blocks::OnDisk { place, alone }));
        g
    };
    let told = |g: &Group| (g.wasted() / g.size, g.at_most());
    assert_eq!(told(&group(&[Some((1, true)), Some((2, true)), Some((3, true))])), (2, false));
    assert_eq!(told(&group(&[Some((1, false)), Some((1, false))])), (0, false), "one set of blocks: nothing to free");
    assert_eq!(told(&group(&[Some((1, false)), Some((1, false)), Some((2, true))])), (1, true));
    assert_eq!(told(&group(&[Some((1, true)), None])), (1, true));
    assert_eq!(told(&group(&[None, None])), (1, true));
    let mut g = group(&[Some((1, true)), Some((2, true))]);
    g.copies[1].nlink = 2;
    assert_eq!(told(&g), (1, true), "another name for it exists elsewhere");
}

#[test]
fn each_copy_says_whether_its_drive_notes_when_it_is_opened() {
    let store = DupeStore::default();
    store.install_for_test(synthetic(1, 2));
    let opens = crate::scan::OpenTimes::parse("1 0 8:0 / / rw,relatime - ext4 /dev/r rw\n2 1 8:1 / /h/g0/c1 rw,noatime - btrfs /dev/a rw\n");
    let r = store.results_with(Path::new("/h"), &opens);
    assert_eq!(r.groups[0].copies.iter().map(|c| c.opened_known).collect::<Vec<_>>(), [true, false]);
}

#[test]
fn looking_up_two_thousand_paths_among_fifty_thousand_copies_builds_the_index_once() {
    let store = DupeStore::default();
    store.install_for_test(synthetic(10_000, 5));
    assert_eq!(store.index_builds.load(Ordering::Relaxed), 1);
    let env = Env::new(PathBuf::from("/h"), vec![], "");
    let tree = DupTree { store: &store, scan: &NullTree, protected: &env.protected };
    let start = std::time::Instant::now();
    for g in 0..2000 {
        assert!(tree.lookup(Path::new(&format!("/h/g{g}/c1"))).is_some());
    }
    assert!(start.elapsed() < Duration::from_secs(2), "lookups must not scan the findings");
    assert_eq!(store.index_builds.load(Ordering::Relaxed), 1, "no lookup builds an index");
    // Forgetting keeps it in step without a rebuild.
    tree.forget(Path::new("/h/g0/c0"));
    assert!(tree.lookup(Path::new("/h/g0/c0")).is_none());
    assert!(tree.lookup(Path::new("/h/g0/c1")).is_some());
    for c in 1..4 {
        tree.forget(Path::new(&format!("/h/g0/c{c}")));
    }
    assert!(tree.lookup(Path::new("/h/g0/c4")).is_none(), "a group with one copy left is gone");
    assert_eq!(store.results(Path::new("/h")).total_groups, 9_999);
    assert_eq!(store.index_builds.load(Ordering::Relaxed), 1);
}

#[test]
fn a_big_preview_walks_the_findings_once_not_once_per_file() {
    let store = DupeStore::default();
    store.install_for_test(synthetic(10_000, 5));
    let env = Env::new(PathBuf::from("/h"), vec![], "");
    let raw: Vec<String> = (0..2000).map(|g| format!("/h/g{g}/c1")).collect();
    let start = std::time::Instant::now();
    // The files are not real, so the shared checks refuse at some point; what matters is the work done before.
    let _ = store.remove_preview(&raw, &env, &NullTree);
    assert!(start.elapsed() < Duration::from_secs(2));
    assert_eq!(store.index_builds.load(Ordering::Relaxed), 1);
}

#[test]
fn an_old_worker_cannot_touch_the_counters_of_a_newer_check() {
    let t = tempfile::tempdir().unwrap();
    let store = Arc::new(DupeStore::default());
    let old = store.progress_handle();
    store.clear();
    put(t.path(), "a", 1, 3000);
    store.start(t.path(), t.path(), vec![], limits()).unwrap();
    store.wait_until_idle();
    let before = store.status(t.path());
    old.found.store(999, Ordering::Relaxed);
    old.bytes.store(999, Ordering::Relaxed);
    old.unreadable.store(999, Ordering::Relaxed);
    let after = store.status(t.path());
    assert_eq!((before.files_found, before.bytes_hashed), (after.files_found, after.bytes_hashed));
    assert_eq!(after.files_found, 1);
    // A new check also starts from zero, whatever the last one counted.
    store.start(t.path(), t.path(), vec![], limits()).unwrap();
    store.wait_until_idle();
    assert!(!Arc::ptr_eq(&old, &store.progress_handle()));
}

#[test]
fn a_home_reached_through_a_link_works_and_shows_a_tilde() {
    let t = tempfile::tempdir().unwrap();
    let real = fs::canonicalize(t.path()).unwrap().join("var-home-me");
    fs::create_dir_all(&real).unwrap();
    let link = fs::canonicalize(t.path()).unwrap().join("home-me");
    symlink(&real, &link).unwrap();
    for n in ["a", "b"] {
        put(&link, &format!("d/{n}"), 3, 5000);
    }
    let store = Arc::new(DupeStore::default());
    store.start(&link.join("d"), &link, vec![], limits()).unwrap();
    store.wait_until_idle();
    assert_eq!(store.status(&link).folder, "~/d");
    let r = store.results(&link);
    assert_eq!(r.groups[0].copies[0].folder, "~/d");
    assert!(r.groups[0].copies[0].path.starts_with(&link), "paths stay in the owner's spelling of home");
    // Picking the folder by its real place gives the same findings.
    store.start(&real.join("d"), &link, vec![], limits()).unwrap();
    store.wait_until_idle();
    assert!(store.results(&link).groups[0].copies[0].path.starts_with(&link));
    let env = Env::new(link.clone(), vec![], "");
    let state = tempfile::tempdir().unwrap();
    let trash = real.parent().unwrap().join("trash");
    let target = link.join("d/b").to_string_lossy().into_owned();
    let pv = store.remove_preview(std::slice::from_ref(&target), &env, &NullTree).unwrap();
    assert_eq!(pv.files[0].path, "~/d/b", "the dialog shows a tilde, never the home path");
    let done = store.remove_confirm(&pv.token, &env, &NullTree, &MoveTrasher(trash), &crate::paths::Paths::under(state.path()), 1_800_000_000).unwrap();
    assert_eq!(done.moved, 1);
    assert!(real.join("d/a").exists() && !real.join("d/b").exists());
}

#[test]
fn a_file_with_another_name_elsewhere_frees_nothing_and_says_so() {
    let w = World::new();
    // d/c also has a name outside the checked folder: moving this one does not give space back.
    fs::hard_link(w.home.join("d/c"), w.home.parent().unwrap().join("other-name")).unwrap();
    let store = Arc::new(DupeStore::default());
    store.start(&w.home.join("d"), &w.home, vec![], limits()).unwrap();
    store.wait_until_idle();
    let pv = store.remove_preview(&[w.p("d/b"), w.p("d/c")], &w.env, &NullTree).unwrap();
    let c = pv.files.iter().find(|f| f.path.ends_with("/c")).unwrap();
    let b = pv.files.iter().find(|f| f.path.ends_with("/b")).unwrap();
    assert!(c.shared && c.frees == 0 && !b.shared && b.frees == 5000);
    assert_eq!(pv.total_bytes, 5000);
    let done = store.remove_confirm(&pv.token, &w.env, &NullTree, &MoveTrasher(w.trash.clone()), &crate::paths::Paths::under(w.state.path()), 1_800_000_000).unwrap();
    assert_eq!((done.moved, done.freed_bytes), (2, 5000));
    assert_eq!(done.shared, ["c"]);
}

#[test]
fn a_fifo_in_place_of_a_copy_at_confirm_is_skipped_promptly() {
    let w = World::new();
    let pv = w.preview(&["d/b", "d/c"]).unwrap();
    fs::remove_file(w.home.join("d/b")).unwrap();
    let c = std::ffi::CString::new(w.home.join("d/b").to_string_lossy().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o644) }, 0);
    let tok = pv.token.clone();
    let done = promptly(move || {
        let w = w;
        let d = w.confirm(&tok).unwrap();
        (d.moved, d.skipped.len(), w.home.join("d/b").exists())
    });
    assert_eq!(done, Some((1, 1, true)));
}

// ---- the page going away ----

/// A dialog that is answered only after the page was left (the owner switched page, then picked a folder).
struct LateDialog(Arc<DupeStore>, PathBuf);
impl FolderDialog for LateDialog {
    fn choose(&self) -> Option<PathBuf> {
        self.0.clear();
        Some(self.1.clone())
    }
}

#[test]
fn a_folder_picked_after_the_page_was_left_starts_nothing() {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), "a", 1, 5000);
    put(t.path(), "b", 1, 5000);
    let store = Arc::new(DupeStore::default());
    let r = store.pick_and_start(&LateDialog(store.clone(), t.path().to_path_buf()), t.path(), vec![], limits());
    assert_eq!(r, Err("The page was closed, so nothing was checked.".to_string()));
    assert_eq!(store.status(t.path()).state, "idle");
    assert!(!store.running());
    // The next click on the page works as before.
    assert_eq!(store.pick_and_start(&Dialog(Some(t.path().to_path_buf())), t.path(), vec![], limits()), Ok(true));
    store.wait_until_idle();
}

#[test]
fn a_long_hide_cancels_a_running_check_and_drops_the_findings() {
    let t = tempfile::tempdir().unwrap();
    for i in 0..3 {
        put(t.path(), &format!("big{i}"), 1, 6 << 20);
    }
    let store = Arc::new(DupeStore::default());
    assert!(!store.drop_everything(), "nothing to drop");
    store.start(t.path(), t.path(), vec![], Limits { min_size: 100, max_files: MAX_FILES, pause: Duration::from_millis(100) }).unwrap();
    assert!(store.drop_everything());
    assert_eq!(store.status(t.path()).state, "idle");
    store.wait_until_idle();
    // Findings of a finished check go too.
    store.start(t.path(), t.path(), vec![], limits()).unwrap();
    store.wait_until_idle();
    assert_eq!(store.status(t.path()).state, "done");
    assert!(store.drop_everything());
    assert_eq!(store.results(t.path()).total_groups, 0);
    assert_eq!(store.status(t.path()).state, "idle");
}
