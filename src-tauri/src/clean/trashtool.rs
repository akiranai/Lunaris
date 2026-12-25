//! Which program can empty the trash here, and exactly which trash folders it would empty. Nothing may be deleted for
//! good that the question did not show, so `trash-empty` comes first: it is handed the folders by name and touches no
//! other. `gio trash --empty` cannot be told what to take, so it is asked for the list of what is in the trash. That
//! also tells whether it works: `gio` is there with every GTK program, but its trash is a part of gvfs, which may be
//! missing.

use super::contents::holds;
use super::store::TrashPlaces;
use crate::runner::{capped_output, Runner};
use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(super) const MISSING: &str = "Emptying the trash needs the package gvfs or trash-cli, and neither works here. Nothing in it is lost; you can also empty it in your file manager.";
const MORE_THAN_ONE: &str = "There is something in the trash of more than one drive, and the program that is here can only empty all of them at once. With the package trash-cli, Lunaris can empty them one by one. You can also empty them in your file manager.";
const SLOW: &str = "The trash did not answer in time, so Lunaris cannot tell what would go. You can empty it in your file manager.";

/// gio may have to start its own helper first.
const ANSWER_LIMIT: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tool {
    /// `gio`, which empties every trash at once, and not `trash-empty`.
    pub gio: bool,
    /// The folders it empties, one after the other: what is shown is what goes. With `gio` it is one.
    pub dirs: Vec<PathBuf>,
    /// It may leave some of it alone, so the size is the most that goes.
    pub at_most: bool,
    /// Folders with something in them on drives that keep no owners, which it is not handed.
    pub left: Vec<PathBuf>,
}

impl Tool {
    /// The command line for one folder. `trash-empty` always gets one: without it, it empties every trash there is.
    pub fn argv(&self, dir: &Path) -> Vec<String> {
        if self.gio {
            return words(&["gio", "trash", "--empty"]);
        }
        vec!["trash-empty".into(), "-f".into(), format!("--trash-dir={}", dir.display())]
    }

    pub fn runs(&self) -> Vec<Vec<String>> {
        self.dirs.iter().map(|d| self.argv(d)).collect()
    }
}

fn words(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// "%20" and the like back to the characters they stand for.
fn unescape(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    out
}

/// The trash folders on other drives that `gio trash --list` names. It writes one line for each thing: the name of a
/// thing in the home trash as it is, and of any other its whole path, with `\` for every `/` (and escaped once more).
fn named_folders(list: &str) -> BTreeSet<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let folder = |line: &str| {
        let name = String::from_utf8(unescape(line.split('\t').next()?.strip_prefix("trash:///")?)).ok()?;
        let path = PathBuf::from(std::ffi::OsString::from_vec(unescape(&name.strip_prefix('\\').map(|n| format!("/{n}"))?.replace('\\', "/"))));
        let files = path.parent()?;
        (files.file_name()? == "files").then(|| files.parent().map(Path::to_path_buf)).flatten()
    };
    list.lines().filter_map(folder).collect()
}

/// The folder that everybody's trash on a drive lies in, for a trash that lies there.
fn shared_top(dir: &Path) -> Option<&Path> {
    dir.parent().filter(|p| p.file_name().is_some_and(|n| n == ".Trash"))
}

/// The top of the drive that a trash folder is for.
pub(super) fn drive_of(dir: &Path) -> &Path {
    shared_top(dir).unwrap_or(dir).parent().unwrap_or(dir)
}

/// Why a trash folder may not be emptied: only the owner may be able to change what is in it, or something could be
/// put there that the list did not show. The owner and the rights that the system tells are the ones it goes by, also
/// on a drive that keeps none and shows the ones it was mounted with. `.Trash` at the top of a drive is shared, and
/// counts only where nobody can remove what others put in it (the rule of the trash specification).
pub(super) fn unfit(dir: &Path, me: u32) -> Option<String> {
    let so = "so Lunaris will not empty the trash. You can empty it in your file manager.";
    let open = |p: &Path| format!("Other people could change what is in {}, {so}", p.display());
    let closed = |p: &Path| format!("Lunaris could not look at {}, {so}", p.display());
    // The tool is handed the name as text.
    if dir.to_str().is_none() {
        return Some(closed(dir));
    }
    if let Some(p) = shared_top(dir).filter(|p| !std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.mode() & 0o1000 != 0)) {
        return Some(open(p));
    }
    [dir.to_path_buf(), dir.join("files"), dir.join("info")].iter().find_map(|p| match std::fs::symlink_metadata(p) {
        Err(e) if p != dir && e.kind() == std::io::ErrorKind::NotFound => None,
        Ok(m) if m.is_dir() && m.uid() == me => (m.mode() & 0o022 != 0).then(|| open(p)),
        Ok(m) if m.is_dir() => Some(format!("{} belongs to someone else, {so}", p.display())),
        _ => Some(closed(p)),
    })
}

/// `trash-empty` is there and knows the two options it is started with (its older versions do not).
fn has_trash_empty(runner: &dyn Runner) -> bool {
    let Some(o) = runner.run_c_timeout(&words(&["trash-empty", "--help"]), ANSWER_LIMIT).ok().filter(|o| o.status == 0) else { return false };
    let help = String::from_utf8_lossy(&o.stdout).into_owned();
    let known: BTreeSet<&str> = help.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').collect();
    known.contains("-f") && known.contains("--trash-dir")
}

/// The program to use, or why the trash cannot be emptied from here. `own` is the home trash.
pub(super) fn find(runner: &dyn Runner, own: &Path, places: &TrashPlaces) -> Result<Tool, String> {
    // Only a folder with something in it matters; an empty trash is still shown as one.
    let one_at_least = |v: Vec<PathBuf>| if v.is_empty() { vec![own.to_path_buf()] } else { v };
    if has_trash_empty(runner) {
        let full: Vec<PathBuf> = places.look.iter().filter(|d| holds(d)).cloned().collect();
        // On a drive that keeps no owners anybody may be allowed to write. That says nothing about the other folders.
        let keeps_none = |d: &Path| places.no_owners.iter().any(|t| t == drive_of(d)) && d != own;
        let (left, full): (Vec<_>, Vec<_>) = full.into_iter().partition(|d| keeps_none(d) && unfit(d, places.me).is_some());
        if let Some(why) = full.iter().find_map(|d| unfit(d, places.me)).or_else(|| left.first().filter(|_| full.is_empty()).and_then(|d| unfit(d, places.me))) {
            return Err(why);
        }
        return Ok(Tool { gio: false, dirs: one_at_least(full), at_most: false, left });
    }
    let (list, whole) = match runner.run_c_timeout(&words(&["gio", "trash", "--list"]), ANSWER_LIMIT) {
        Ok(o) if o.status == 0 => (o.stdout, true),
        Ok(_) => return Err(MISSING.into()),
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => return Err(SLOW.into()),
        // A very full trash: the first part of the list shows that it works.
        Err(e) => match capped_output(e) {
            Ok(o) => (o.stdout, false),
            Err(_) => return Err(MISSING.into()),
        },
    };
    let named = named_folders(&String::from_utf8_lossy(&list));
    // Without the whole list any of the drives that are not looked at may be in the missing part.
    let far: Vec<PathBuf> = places.far.iter().filter(|f| !whole || named.iter().any(|n| n.starts_with(f))).cloned().collect();
    if !far.is_empty() {
        return Err(format!("There may be a trash on {} too, where Lunaris does not look, and it would be emptied as well. You can empty the trash in your file manager. With the package trash-cli, Lunaris can leave that one alone.", super::drives_named(&far)));
    }
    // It empties every trash there is, however long that takes. Only with nothing in the others is it certain what goes.
    let mut full: Vec<PathBuf> = places.look.iter().filter(|d| holds(d)).cloned().collect();
    full.extend(named.iter().filter(|n| !places.look.contains(n) && holds(n)).cloned());
    if full.len() > 1 {
        return Err(MORE_THAN_ONE.into());
    }
    if let Some(d) = full.first().filter(|d| whole && *d != own && !named.contains(*d)) {
        return Err(format!("The program that is here does not find the trash on {}. With the package trash-cli, Lunaris can empty it. You can also empty it in your file manager.", drive_of(d).display()));
    }
    if let Some(why) = full.iter().find_map(|d| unfit(d, places.me)) {
        return Err(why);
    }
    Ok(Tool { gio: true, dirs: one_at_least(full), at_most: !whole, left: vec![] })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    fn places(look: &[&str], far: &[&str]) -> TrashPlaces {
        TrashPlaces { look: look.iter().map(PathBuf::from).collect(), far: far.iter().map(PathBuf::from).collect(), ..Default::default() }
    }

    fn mode(p: &Path, mode: u32) {
        std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    }

    /// Trash folders with something in them (a name with a `-` at the end stays empty), below a temp folder.
    fn trashes(names: &[&str]) -> (tempfile::TempDir, Vec<PathBuf>) {
        let d = tempfile::tempdir().unwrap();
        let of = |n: &&str| {
            let t = d.path().join(n.trim_end_matches('-'));
            std::fs::create_dir_all(t.join("files")).unwrap();
            [&t, &t.join("files")].iter().for_each(|p| mode(p, 0o700));
            if !n.ends_with('-') {
                std::fs::write(t.join("files/a b.txt"), "x").unwrap();
            }
            t
        };
        let all = names.iter().map(of).collect();
        (d, all)
    }

    const HELP: &[u8] = b"usage: trash-empty [-h] [--version] [-v] [--trash-dir TRASH_DIR] [--all-users] [-i]\n                   [-f] [--dry-run]\n                   [days]\n";

    #[test]
    fn gio_without_gvfs_does_not_count_though_it_answers_for_its_version() {
        let r = FakeRunner::new().reply(&["gio", "version"], 0, b"2.90.2\n", b"").reply(&["gio", "trash", "--list"], 1, b"", b"gio: trash:: Operation not supported\n");
        assert_eq!(find(&r, Path::new("/h/u/Trash"), &places(&["/h/u/Trash"], &[])), Err(MISSING.into()));
        assert!(!r.calls().iter().any(|c| c.iter().any(|a| a == "--empty")), "looking empties nothing");
    }

    #[test]
    fn gio_is_used_only_when_exactly_one_trash_holds_anything() {
        // The way gio names a thing in the trash of a drive: `\mnt\big%20drive\.Trash-1000\files\a b.txt`.
        let named = |t: &Path| format!("trash:///{}\t/x\n", t.join("files/a%20b.txt").display().to_string().replace(' ', "%20").replace('%', "%25").replace('/', "%5C"));
        let gio = |list: String| FakeRunner::new().reply(&["gio", "trash", "--list"], 0, list.as_bytes(), b"");
        let home = "trash:///a%20b.txt\t/h/u/a b.txt\ntrash:///x%5Cy\t/h/u/x\\y\n".to_string();
        let (_d, t) = trashes(&["home", "big drive/.Trash-1000-", "sys/.Trash-1000-"]);
        let at = |look: &[PathBuf]| TrashPlaces { look: look.to_vec(), far: vec!["/mnt/nas".into()], ..Default::default() };
        let one = Tool { gio: true, dirs: vec![t[0].clone()], at_most: false, left: vec![] };
        assert_eq!(find(&gio(home.clone()), &t[0], &at(&t)).unwrap(), one);
        assert_eq!(one.runs(), [["gio", "trash", "--empty"]]);
        // Something in the trash of a drive as well, whether gio names it, Lunaris knows it, or both.
        std::fs::write(t[1].join("files/a b.txt"), "x").unwrap();
        for (list, look) in [(home.clone() + &named(&t[1]), &t[..]), (home.clone(), &t[..]), (home.clone() + &named(&t[1]), &t[..1])] {
            assert_eq!(find(&gio(list), &t[0], &at(look)), Err(MORE_THAN_ONE.into()));
        }
        assert!(MORE_THAN_ONE.contains("trash-cli"));
        // Only on the drive: it goes when gio finds it.
        std::fs::remove_file(t[0].join("files/a b.txt")).unwrap();
        assert_eq!(find(&gio(named(&t[1])), &t[0], &at(&t)).unwrap().dirs, [t[1].clone()]);
        assert!(find(&gio(String::new()), &t[0], &at(&t)).unwrap_err().contains("trash-cli"));
        mode(&t[1], 0o777);
        assert!(find(&gio(named(&t[1])), &t[0], &at(&t)).unwrap_err().starts_with("Other people could change what is in "));
        // One that is far away rules it out.
        let far = "trash:///%5Cmnt%5Cnas%5C.Trash-1000%5Cfiles%5Ca\t/x\n".to_string();
        assert!(find(&gio(far), &t[0], &at(&t)).unwrap_err().contains(" on /mnt/nas too"));
    }

    #[test]
    fn trash_empty_is_told_exactly_which_folder_and_comes_first() {
        let (d, t) = trashes(&["home trash", "usb/.Trash-1000", "gone/.Trash-1000-", "shared/.Trash/1000"]);
        mode(&d.path().join("shared/.Trash"), 0o1777);
        let r = FakeRunner::new().reply(&["gio"], 0, b"", b"").reply(&["trash-empty", "--help"], 0, HELP, b"");
        let of = |look: &[PathBuf]| find(&r, &t[0], &TrashPlaces { look: look.to_vec(), far: vec!["/mnt/nas".into()], ..Default::default() });
        let tool = of(&t).unwrap();
        assert_eq!((tool.gio, &tool.dirs), (false, &vec![t[0].clone(), t[1].clone(), t[3].clone()]), "one with nothing in it is not named");
        assert_eq!(tool.runs(), [&t[0], &t[1], &t[3]].map(|d| vec!["trash-empty".to_string(), "-f".into(), format!("--trash-dir={}", d.display())]), "one run for each, and one word also with a space in it");
        // Nothing in any of them: the home trash, by its name.
        assert_eq!(of(&t[2..3]).unwrap().runs(), [["trash-empty", "-f", &format!("--trash-dir={}", t[0].display())]]);
    }

    #[test]
    fn only_a_trash_that_nobody_else_can_change_is_fit() {
        let me = TrashPlaces::default().me;
        let (d, t) = trashes(&["usb/.Trash-1000", "shared/.Trash/1000"]);
        let top = d.path().join("shared/.Trash");
        mode(&top, 0o1777);
        assert_eq!((unfit(&t[0], me), unfit(&t[1], me)), (None, None));
        assert_eq!(unfit(&t[0], me + 1), Some(format!("{} belongs to someone else, so Lunaris will not empty the trash. You can empty it in your file manager.", t[0].display())));
        assert!(unfit(&d.path().join("gone"), me).unwrap().starts_with("Lunaris could not look at "));
        // A name that is not plain text would be handed over as another one.
        let odd = d.path().join(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"\xff/Trash"));
        std::fs::create_dir_all(&odd).unwrap();
        mode(&odd, 0o700);
        assert!(unfit(&odd, me).unwrap().starts_with("Lunaris could not look at "));
        for (p, bits) in [(t[0].clone(), 0o770), (t[0].join("files"), 0o702), (t[0].join("info"), 0o1777)] {
            std::fs::create_dir_all(&p).unwrap();
            mode(&p, bits);
            assert!(unfit(&t[0], me).unwrap().starts_with(&format!("Other people could change what is in {},", p.display())), "{bits:o}");
            mode(&p, 0o755);
            assert_eq!(unfit(&t[0], me), None);
        }
        // The shared folder above it: anybody may take out what is in it, or it is only a link to one.
        mode(&top, 0o777);
        assert!(unfit(&t[1], me).unwrap().contains(&*format!("in {},", top.display())));
        mode(&top, 0o1777);
        std::fs::create_dir(d.path().join("link")).unwrap();
        std::os::unix::fs::symlink(&top, d.path().join("link/.Trash")).unwrap();
        assert!(unfit(&d.path().join("link/.Trash/1000"), me).is_some());
    }

    #[test]
    fn a_drive_that_keeps_no_owners_goes_by_what_it_shows_and_is_left_out_when_anybody_may_write() {
        let (d, t) = trashes(&["home", "stick/.Trash-1000", "win/.Trash-1000"]);
        let r = FakeRunner::new().reply(&["trash-empty", "--help"], 0, HELP, b"");
        let of = |no_owners: &[&str], look: &[PathBuf]| find(&r, &t[0], &TrashPlaces { look: look.to_vec(), no_owners: no_owners.iter().map(|p| d.path().join(p)).collect(), ..Default::default() });
        // A stick as the desktops mount it: every file belongs to the one who plugged it in, and only that one may write.
        assert_eq!(of(&["stick", "win"], &t).unwrap().dirs, t);
        for p in [t[2].clone(), t[2].join("files")] {
            mode(&p, 0o777);
        }
        let tool = of(&["stick", "win"], &t).unwrap();
        assert_eq!((tool.dirs, tool.left), (t[..2].to_vec(), vec![t[2].clone()]));
        assert!(of(&["stick", "win"], &t[2..]).unwrap_err().starts_with("Other people could change"), "nothing else to empty");
        // On a drive that keeps owners, somebody made it so: nothing is emptied before that is looked into.
        assert!(of(&["stick"], &t).unwrap_err().starts_with("Other people could change"));
    }

    #[test]
    fn a_trash_empty_that_does_not_know_the_options_is_not_used() {
        let (d, t) = trashes(&["home"]);
        let there = places(&[t[0].to_str().unwrap()], &[]);
        for help in ["Usage: trash-empty [days]\n", "Usage: trash-empty [--trash-dir TRASH_DIR] [days]\n", "usage: trash-empty [-f] [days]\n"] {
            let r = FakeRunner::new().reply(&["trash-empty", "--help"], 0, help.as_bytes(), b"");
            assert_eq!(find(&r, d.path(), &there), Err(MISSING.into()), "{help}");
        }
    }

    #[test]
    fn a_trash_that_does_not_answer_is_not_called_a_missing_package() {
        struct Slow;
        impl Runner for Slow {
            fn run(&self, a: &[String]) -> std::io::Result<crate::runner::Output> {
                Err(if a[0] == "gio" { std::io::ErrorKind::TimedOut } else { std::io::ErrorKind::NotFound }.into())
            }
            fn stream(&self, _: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
                Err(std::io::ErrorKind::NotFound.into())
            }
        }
        assert_eq!(find(&Slow, Path::new("/h/u/Trash"), &places(&["/h/u/Trash"], &[])), Err(SLOW.into()));
    }

    #[test]
    fn neither_tool_is_nothing() {
        assert_eq!(find(&FakeRunner::new(), Path::new("/h/u/Trash"), &places(&["/h/u/Trash"], &[])), Err(MISSING.into()));
    }
}
