//! Settings files left by updates: `*.pacnew` and `*.pacsave` under `/etc`. Lunaris reads and compares; it
//! changes none of them.

use crate::runner::Runner;
use serde::Serialize;
use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The plain comparison for the terminal. pacdiff opens a vi-style editor unless another program is named.
pub const COMMAND: &str = "DIFFPROG='diff -u --color=auto' pacdiff --sudo --backup --find";

const MAX_DEPTH: usize = 8;
const MAX_ENTRIES: usize = 30_000;
const MAX_FILES: usize = 200;
const MAX_BYTES: u64 = 256 * 1024;
const MAX_LINES: usize = 3000;
/// The most lines of a comparison shown.
const SHOWN_LINES: usize = 400;
const AROUND: usize = 3;
/// The card looks at the files at most this often.
pub const EVERY_S: i64 = 86_400;
/// The first look for the card waits this long after start-up.
pub const FIRST_AFTER_S: i64 = 360;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// `.pacnew`: the new version's file.
    New,
    /// `.pacsave`: kept when a package was removed.
    Saved,
}

/// The settings file a left file belongs to, and what kind it is.
pub fn split_name(name: &str) -> Option<(&str, Kind)> {
    if let Some(base) = name.strip_suffix(".pacnew") {
        return (!base.is_empty()).then_some((base, Kind::New));
    }
    let name = match name.rsplit_once('.') {
        Some((rest, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && rest.ends_with(".pacsave") => rest,
        _ => name,
    };
    name.strip_suffix(".pacsave").filter(|b| !b.is_empty()).map(|b| (b, Kind::Saved))
}

/// Plain advice for a new version's file, by the settings file's path under `/etc`; true when the advice is
/// simply to keep yours.
pub fn advice(base: &str) -> (&'static str, bool) {
    let name = base.rsplit('/').next().unwrap_or(base);
    match base {
        _ if name.contains("mirrorlist") => ("Keep yours. A mirror list is your own choice, or kept up to date by a tool.", true),
        "locale.gen" => ("Keep yours: it holds the languages you switched on.", true),
        "resolv.conf" => ("Keep yours: it is normally written by your network tools.", true),
        "passwd" | "group" | "shadow" | "gshadow" => ("Never take the new one over yours: you could lose your accounts and not get in.", true),
        "sudoers" => ("Never take the new one over yours: you could lose the right to administer this PC.", true),
        _ if base.starts_with("sudoers.d/") => ("Never take the new one over yours: you could lose the right to administer this PC.", true),
        "fstab" | "crypttab" => ("Never take the new one over yours: your PC may not start.", true),
        "pacman.conf" => ("Keep yours, and copy over any new option you want. The new one does not have your own choices.", false),
        "makepkg.conf" => ("Keep your own choices; copy over any new option you want.", false),
        "mkinitcpio.conf" | "default/grub" | "default/limine" | "limine.conf" => ("Do not take the new one over yours without comparing them: your PC may not start.", false),
        _ if base.starts_with("mkinitcpio.d/") => ("Do not take the new one over yours without comparing them: your PC may not start.", false),
        _ => ("Look at what differs before you choose.", false),
    }
}

const SAVED_WHAT: &str = "Your earlier settings, set aside when an app was removed or stopped using this file";
const SAVED_ADVICE: &str = "Nothing is done with it. Keep it until you are sure you do not want those settings.";
const DROPPED_ADVICE: &str = "An update stopped using this file, so these settings no longer count. See whether you still need any of them.";
const UNTOLD_ADVICE: &str = "Nothing is done with it. Keep it until you are sure you do not want those settings. Not counted in the suggestion: the package log does not say which of the two happened.";

/// What the package log says about one left file: when it was last announced, and whether that was while a
/// package was updated (true) or removed (false).
#[derive(Clone, Copy)]
struct Told {
    at: i64,
    by_update: Option<bool>,
}

fn told(log: &str) -> HashMap<&str, Told> {
    let mut out: HashMap<&str, Told> = HashMap::new();
    let mut pending: Vec<&str> = Vec::new();
    for line in log.lines() {
        let Some((stamp, rest)) = line.strip_prefix('[').and_then(|l| l.split_once("] [ALPM] ")) else { continue };
        if let Some(w) = rest.strip_prefix("warning: ") {
            let file = w.split_once(" installed as ").or_else(|| w.split_once(" saved as ")).map(|x| x.1);
            if let (Some(file), Some(at)) = (file, super::pacmanlog::parse_stamp(stamp)) {
                out.insert(file, Told { at, by_update: None });
                pending.push(file);
            }
            continue;
        }
        // The package's own line comes after the warnings about its files.
        let by_update = match rest.split(' ').next() {
            Some("upgraded" | "downgraded" | "reinstalled") => Some(true),
            Some("removed") => Some(false),
            Some("installed" | "transaction") => None,
            _ => continue,
        };
        for file in pending.drain(..) {
            if let Some(t) = out.get_mut(file) {
                t.by_update = by_update;
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Left {
    pub path: String,
    /// When the file was put there.
    pub at_s: i64,
    pub kind: Kind,
    /// The package the settings file belongs to.
    pub owner: Option<String>,
    pub what: &'static str,
    pub advice: &'static str,
    pub keep_yours: bool,
    /// Whether the card counts it.
    #[serde(skip)]
    counted: bool,
}

/// The left files under `etc`, newest first, and whether some folder could not be looked into. Links are not
/// followed.
fn walk(etc: &Path) -> (Vec<(PathBuf, i64, Kind)>, bool) {
    let (mut out, mut unread, mut seen) = (Vec::new(), false, 0);
    let mut todo = vec![(etc.to_path_buf(), 0)];
    while let Some((dir, depth)) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            unread = true;
            continue;
        };
        for e in entries {
            seen += 1;
            if seen > MAX_ENTRIES || out.len() >= MAX_FILES {
                return (out, true);
            }
            let Ok(e) = e else {
                unread = true;
                continue;
            };
            let Ok(md) = std::fs::symlink_metadata(e.path()) else {
                unread = true;
                continue;
            };
            if md.is_dir() {
                if depth < MAX_DEPTH {
                    todo.push((e.path(), depth + 1));
                } else {
                    unread = true;
                }
            } else if md.is_file() {
                if let Some((_, kind)) = e.file_name().to_str().and_then(split_name) {
                    out.push((e.path(), md.mtime(), kind));
                }
            }
        }
    }
    (out, unread)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DiffLine {
    /// "+" only in the file in use, "-" only in the left file, " " the same, "…" lines left out.
    pub mark: char,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Diff {
    Same,
    Lines { lines: Vec<DiffLine>, cut: bool, kind: Kind },
    /// One plain sentence why there is no comparison.
    Note { text: &'static str },
}

fn note(text: &'static str) -> Diff {
    Diff::Note { text }
}

fn read_text(path: &Path) -> Result<String, Diff> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::PermissionDenied => note("Only the administrator can read this file."),
        std::io::ErrorKind::NotFound => note("There is no current file to compare it with."),
        _ => note("This file could not be read."),
    };
    let md = std::fs::symlink_metadata(path).map_err(failed)?;
    if md.file_type().is_symlink() {
        return Err(note("The current file is a link to another place, so Lunaris does not compare them."));
    }
    if !md.is_file() {
        return Err(note("This file could not be read."));
    }
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).map_err(failed)?;
    let mut bytes = Vec::new();
    f.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(failed)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(note("This file is too long to compare here."));
    }
    let text = String::from_utf8(bytes).ok().filter(|t| !t.contains('\0')).ok_or_else(|| note("This is not a text file."))?;
    if text.lines().count() > MAX_LINES {
        return Err(note("This file is too long to compare here."));
    }
    Ok(text)
}

fn shown(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(400).collect()
}

/// The changed lines with a few unchanged ones around them; at most 400 lines.
pub fn compare(minus: &str, plus: &str) -> (Vec<DiffLine>, bool) {
    let a: Vec<&str> = minus.lines().collect();
    let b: Vec<&str> = plus.lines().collect();
    // Longest common lines, from the end, so that the walk below goes forward.
    let w = b.len() + 1;
    let mut t = vec![0u16; (a.len() + 1) * w];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            t[i * w + j] = if a[i] == b[j] { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) };
        }
    }
    let mut all: Vec<(char, &str)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            all.push((' ', a[i]));
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || t[(i + 1) * w + j] >= t[i * w + j + 1]) {
            all.push(('-', a[i]));
            i += 1;
        } else {
            all.push(('+', b[j]));
            j += 1;
        }
    }
    let mut keep = vec![false; all.len()];
    for (at, _) in all.iter().enumerate().filter(|(_, l)| l.0 != ' ') {
        let end = (at + AROUND + 1).min(all.len());
        keep[at.saturating_sub(AROUND)..end].iter_mut().for_each(|k| *k = true);
    }
    let mut out = Vec::new();
    let mut gap = false;
    for (at, (mark, text)) in all.iter().enumerate() {
        if !keep[at] {
            gap = true;
            continue;
        }
        if out.len() >= SHOWN_LINES {
            return (out, true);
        }
        if gap && !out.is_empty() {
            out.push(DiffLine { mark: '…', text: String::new() });
        }
        gap = false;
        out.push(DiffLine { mark: *mark, text: shown(text) });
    }
    (out, false)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View {
    pub files: Vec<Left>,
    /// Some folder under /etc could not be looked into.
    pub unread: bool,
    /// The command to copy (None where pacdiff is not installed).
    pub command: Option<&'static str>,
}

/// The last look, and the package log's size and time then.
type Looked = Option<(Option<(u64, i64)>, Scan)>;

struct Scan {
    at: i64,
    files: Vec<Left>,
    unread: bool,
}

pub struct LeftFiles {
    etc: PathBuf,
    pacman: PathBuf,
    pacdiff: PathBuf,
    log: PathBuf,
    runner: Arc<dyn Runner>,
    cache: Mutex<Looked>,
    flight: Arc<AtomicBool>,
    first_tick: Mutex<Option<i64>>,
}

impl LeftFiles {
    pub fn new(etc: PathBuf, pacman: PathBuf, pacdiff: PathBuf, log: PathBuf, runner: Arc<dyn Runner>) -> LeftFiles {
        LeftFiles { etc, pacman, pacdiff, log, runner, cache: Mutex::new(None), flight: Arc::default(), first_tick: Mutex::new(None) }
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, Looked> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn owner(&self, settings_file: &str) -> Option<String> {
        let argv = [self.pacman.to_string_lossy().into_owned(), "-Qqo".into(), settings_file.to_string()];
        let o = self.runner.run_c_timeout(&argv, Duration::from_secs(10)).ok().filter(|o| o.status == 0)?;
        String::from_utf8_lossy(&o.stdout).split_whitespace().next().map(String::from)
    }

    fn scan(&self, now_s: i64) {
        let stamp = super::pacmanlog::stamp_of(&self.log);
        let (found, unread) = walk(&self.etc);
        let log = super::pacmanlog::read_tail(&self.log, super::pacmanlog::TAIL_BYTES).unwrap_or_default();
        let told = told(&log);
        let mut files: Vec<Left> = found
            .into_iter()
            .filter_map(|(path, own_s, kind)| {
                let text = path.to_str()?.to_string();
                let settings = path.file_name()?.to_str().and_then(split_name)?.0;
                let settings = path.with_file_name(settings);
                let base = settings.strip_prefix(&self.etc).ok()?.to_string_lossy().into_owned();
                // The file's own time is when the package was built; pacman's log says when it was put here.
                let line = told.get(text.as_str());
                let (what, (advice, keep_yours), counted) = match (kind, line.and_then(|t| t.by_update)) {
                    (Kind::New, _) => ("The new version's settings; yours are still in use", advice(&base), true),
                    (Kind::Saved, Some(true)) => (SAVED_WHAT, (DROPPED_ADVICE, false), true),
                    (Kind::Saved, Some(false)) => (SAVED_WHAT, (SAVED_ADVICE, false), false),
                    (Kind::Saved, None) => (SAVED_WHAT, (UNTOLD_ADVICE, false), false),
                };
                let at_s = line.map_or(own_s, |t| t.at);
                Some(Left { path: text, at_s, kind, owner: self.owner(settings.to_str()?), what, advice, keep_yours, counted })
            })
            .collect();
        files.sort_by(|a, b| b.at_s.cmp(&a.at_s).then_with(|| a.path.cmp(&b.path)));
        *self.cache() = Some((stamp, Scan { at: now_s, files, unread }));
    }

    /// Whether this PC has pacman at all.
    pub fn here(&self) -> bool {
        self.pacman.exists()
    }

    /// For the Updates part (call from a worker): looks anew when it is opened (`fresh`) or a package
    /// changed since the last look.
    pub fn view(&self, now_s: i64, fresh: bool) -> Option<View> {
        if !self.here() {
            return None;
        }
        let stamp = super::pacmanlog::stamp_of(&self.log);
        if fresh || self.cache().as_ref().is_none_or(|c| c.0 != stamp) {
            self.scan(now_s);
        }
        let c = self.cache();
        let (_, s) = c.as_ref()?;
        // Gone since the look (dealt with in a terminal): no longer listed.
        let files = s.files.iter().filter(|f| still_there(&f.path)).cloned().collect();
        Some(View { files, unread: s.unread, command: self.pacdiff.exists().then_some(COMMAND) })
    }

    /// Called on every sampler tick: a look on a worker, some minutes after the start and then once a day.
    pub fn tick(self: &Arc<Self>, now_s: i64, blocked: bool) {
        let first = *self.first_tick.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(now_s);
        let early = now_s >= first && now_s - first < FIRST_AFTER_S;
        if early || blocked || !self.here() || self.cache().as_ref().is_some_and(|c| now_s - c.1.at < EVERY_S && now_s >= c.1.at) {
            return;
        }
        let Some(flight) = crate::worker::Flight::take(&self.flight) else { return };
        let me = self.clone();
        crate::worker::spawn("settings-files", move || {
            let _flight = flight;
            me.scan(now_s);
        });
    }

    /// For the card: how many files wait after updates, when at least one asks for more than keeping yours.
    /// From the last look, without the files that are gone since.
    pub fn waiting(&self) -> Option<usize> {
        let c = self.cache();
        let counted: Vec<&Left> = c.as_ref()?.1.files.iter().filter(|f| f.counted && still_there(&f.path)).collect();
        counted.iter().any(|f| !f.keep_yours).then_some(counted.len())
    }

    /// The comparison for one file of the list just made; any other path is refused.
    pub fn diff(&self, path: &str) -> Result<Diff, String> {
        let kind = self.cache().as_ref().and_then(|c| c.1.files.iter().find(|f| f.path == path).map(|f| f.kind)).ok_or("That file is not in the list. Open the page again.")?;
        let path = Path::new(path);
        // Still a plain file under /etc, reached through no link.
        let plain = std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file());
        let inside = no_link_between(&self.etc, path);
        let settings = path.file_name().and_then(|n| n.to_str()).and_then(split_name).map(|(b, _)| path.with_file_name(b));
        let (Some(settings), true, true) = (settings, plain, inside) else { return Err("That file is not there any more. Open the page again.".into()) };
        let current = match read_text(&settings) {
            Ok(t) => t,
            Err(d) => return Ok(d),
        };
        let other = match read_text(path) {
            Ok(t) => t,
            Err(d) => return Ok(d),
        };
        if current == other {
            return Ok(Diff::Same);
        }
        // The same way round as the terminal (`diff -u <left file> <settings file>`): "+" is the one in use.
        let (lines, cut) = compare(&other, &current);
        Ok(if lines.is_empty() { note("They differ only in how the lines end.") } else { Diff::Lines { lines, cut, kind } })
    }
}

fn still_there(path: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

/// Whether the file's folder is under `etc` and no link lies between the two.
fn no_link_between(etc: &Path, file: &Path) -> bool {
    let Some(dir) = file.parent() else { return false };
    let (Ok(rel), Ok(real_etc), Ok(real_dir)) = (dir.strip_prefix(etc), etc.canonicalize(), dir.canonicalize()) else { return false };
    real_dir == real_etc.join(rel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    struct Pc(tempfile::TempDir);

    impl Pc {
        fn new() -> Pc {
            let pc = Pc(tempfile::tempdir().unwrap());
            std::fs::create_dir_all(pc.0.path().join("etc")).unwrap();
            pc.write("pacman", "");
            pc
        }
        fn path(&self, p: &str) -> PathBuf {
            self.0.path().join(p)
        }
        fn write(&self, p: &str, text: &str) {
            std::fs::create_dir_all(self.path(p).parent().unwrap()).unwrap();
            std::fs::write(self.path(p), text).unwrap();
        }
        fn files(&self) -> Arc<LeftFiles> {
            let pacman = self.path("pacman");
            let owned = self.path("etc/pacman.conf");
            let runner = FakeRunner::new().reply(&[pacman.to_str().unwrap(), "-Qqo", owned.to_str().unwrap()], 0, b"pacman\n", b"");
            Arc::new(LeftFiles::new(self.path("etc"), pacman, self.path("pacdiff"), self.path("log"), Arc::new(runner)))
        }
    }

    #[test]
    fn the_three_shapes_of_name_are_known_and_nothing_else() {
        assert_eq!(split_name("pacman.conf.pacnew"), Some(("pacman.conf", Kind::New)));
        assert_eq!(split_name("a.pacsave"), Some(("a", Kind::Saved)));
        assert_eq!(split_name("a.pacsave.2"), Some(("a", Kind::Saved)));
        for other in ["a.conf", ".pacnew", "a.pacnew.bak", "a.pacsave.", "a.2", "a.pacorig"] {
            assert_eq!(split_name(other), None, "{other}");
        }
    }

    #[test]
    fn the_list_names_owner_kind_and_advice() {
        let pc = Pc::new();
        pc.write("etc/pacman.conf.pacnew", "a\n");
        pc.write("etc/pacman.d/mirrorlist.pacnew", "b\n");
        pc.write("etc/app/app.conf.pacsave.1", "c\n");
        std::os::unix::fs::symlink(pc.path("pacman"), pc.path("etc/link.pacnew")).unwrap();
        let f = pc.files();
        let v = f.view(100, true).unwrap();
        assert_eq!((v.files.len(), v.unread, v.command), (3, false, None), "a link is not a file of the list; no pacdiff, no command");
        let by = |end: &str| v.files.iter().find(|x| x.path.ends_with(end)).unwrap();
        assert_eq!(by("pacman.conf.pacnew").owner.as_deref(), Some("pacman"));
        assert!(!by("pacman.conf.pacnew").keep_yours);
        assert!(by("mirrorlist.pacnew").keep_yours);
        assert_eq!((by("app.conf.pacsave.1").what, by("app.conf.pacsave.1").owner.clone()), (SAVED_WHAT, None));
        assert_eq!(f.waiting(), Some(2), "the kept-back file is not one that waits after an update");
        std::fs::remove_file(pc.path("etc/pacman.conf.pacnew")).unwrap();
        assert_eq!(f.waiting(), None, "only the mirror list is left: keep yours");
        pc.write("pacdiff", "");
        assert_eq!(f.view(200, false).unwrap().command, Some(COMMAND));
    }

    #[test]
    fn no_pacman_no_part_and_an_unreadable_folder_is_said() {
        let pc = Pc::new();
        std::fs::remove_file(pc.path("pacman")).unwrap();
        assert_eq!(pc.files().view(1, true), None);
        assert_eq!(pc.files().waiting(), None, "no card from no look");
        use std::os::unix::fs::PermissionsExt;
        let pc = Pc::new();
        pc.write("etc/secret/x.pacnew", "");
        std::fs::set_permissions(pc.path("etc/secret"), std::fs::Permissions::from_mode(0o0)).unwrap();
        let v = pc.files().view(1, true).unwrap();
        std::fs::set_permissions(pc.path("etc/secret"), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(v.unread && v.files.is_empty());
    }

    #[test]
    fn a_comparison_is_given_only_for_a_listed_plain_file() {
        use std::os::unix::fs::PermissionsExt;
        let pc = Pc::new();
        pc.write("etc/a.conf", "one\ntwo\n");
        pc.write("etc/a.conf.pacnew", "one\nthree\n");
        pc.write("etc/b.conf", "x\n");
        pc.write("etc/b.conf.pacnew", "x\n");
        pc.write("etc/c.conf.pacsave", "x\n");
        pc.write("etc/d/e.conf.pacnew", "x\n");
        pc.write("secret", "s\n");
        let f = pc.files();
        let p = |n: &str| pc.path(n).to_str().unwrap().to_string();
        assert!(f.diff(&p("etc/a.conf.pacnew")).is_err(), "no list yet");
        f.view(1, true).unwrap();
        assert!(f.diff(&p("secret")).is_err());
        assert!(f.diff(&p("etc/a.conf")).is_err());
        let Diff::Lines { lines, cut, .. } = f.diff(&p("etc/a.conf.pacnew")).unwrap() else { panic!() };
        assert_eq!((lines.iter().map(|l| format!("{}{}", l.mark, l.text)).collect::<Vec<_>>(), cut), (vec![" one".to_string(), "-three".into(), "+two".into()], false));
        assert_eq!(f.diff(&p("etc/b.conf.pacnew")).unwrap(), Diff::Same);
        assert_eq!(f.diff(&p("etc/c.conf.pacsave")).unwrap(), note("There is no current file to compare it with."));
        std::fs::set_permissions(pc.path("etc/a.conf"), std::fs::Permissions::from_mode(0o0)).unwrap();
        assert_eq!(f.diff(&p("etc/a.conf.pacnew")).unwrap(), note("Only the administrator can read this file."));
        std::fs::remove_file(pc.path("etc/a.conf")).unwrap();
        std::os::unix::fs::symlink(pc.path("secret"), pc.path("etc/a.conf")).unwrap();
        assert!(matches!(f.diff(&p("etc/a.conf.pacnew")).unwrap(), Diff::Note { .. }), "a link is not followed");
        // Swapped for a link, or its folder for one, after the list was made.
        std::fs::remove_file(pc.path("etc/b.conf.pacnew")).unwrap();
        std::os::unix::fs::symlink(pc.path("secret"), pc.path("etc/b.conf.pacnew")).unwrap();
        assert!(f.diff(&p("etc/b.conf.pacnew")).is_err());
        std::fs::rename(pc.path("etc/d"), pc.path("moved")).unwrap();
        std::os::unix::fs::symlink(pc.path("moved"), pc.path("etc/d")).unwrap();
        assert!(f.diff(&p("etc/d/e.conf.pacnew")).is_err());
    }

    #[test]
    fn a_long_comparison_is_cut_at_400_lines_and_far_apart_changes_leave_a_gap() {
        let a: String = (0..600).map(|i| format!("a{i}\n")).collect();
        let (lines, cut) = compare("", &a);
        assert_eq!((lines.len(), cut), (400, true));
        let base: Vec<String> = (0..40).map(|i| format!("l{i}")).collect();
        let mut other = base.clone();
        other[2] = "x".into();
        other[30] = "y".into();
        let (lines, _) = compare(&base.join("\n"), &other.join("\n"));
        assert_eq!(lines.iter().filter(|l| l.mark == '…').count(), 1);
    }

    fn wait(f: &Arc<LeftFiles>) {
        for _ in 0..500 {
            if !f.flight.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_cards_look_waits_after_start_up_and_then_is_once_a_day() {
        let pc = Pc::new();
        let f = pc.files();
        f.tick(1000, false);
        wait(&f);
        assert!(f.cache().is_none(), "not right at start-up");
        f.tick(1000 + FIRST_AFTER_S, true);
        assert!(f.cache().is_none(), "not while blocked");
        let first = 1000 + FIRST_AFTER_S;
        f.tick(first, false);
        wait(&f);
        pc.write("etc/z.conf.pacnew", "");
        f.tick(first + EVERY_S - 1, false);
        wait(&f);
        assert_eq!(f.waiting(), None);
        f.tick(first + EVERY_S, false);
        wait(&f);
        assert_eq!(f.waiting(), Some(1));
    }

    #[test]
    fn the_command_keeps_a_copy_of_what_it_replaces() {
        assert!(COMMAND.contains("pacdiff --sudo --backup "), "{COMMAND}");
    }

    #[test]
    fn a_file_dealt_with_since_the_look_leaves_the_list() {
        let pc = Pc::new();
        pc.write("etc/a.conf.pacnew", "");
        pc.write("etc/b.conf.pacnew", "");
        let f = pc.files();
        assert_eq!(f.view(1, true).unwrap().files.len(), 2);
        std::fs::remove_file(pc.path("etc/a.conf.pacnew")).unwrap();
        assert_eq!(f.view(2, false).unwrap().files.len(), 1);
    }

    #[test]
    fn the_date_is_the_package_logs_else_the_files_own() {
        let pc = Pc::new();
        pc.write("etc/a.conf.pacnew", "");
        pc.write("etc/b.conf.pacnew", "");
        let own = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000);
        std::fs::File::options().write(true).open(pc.path("etc/b.conf.pacnew")).unwrap().set_modified(own).unwrap();
        let a = pc.path("etc/a.conf");
        pc.write("log", &format!("[2026-01-01T00:00:00+0000] [ALPM] warning: {0} installed as {0}.pacnew\n[2026-02-01T00:00:00+0000] [ALPM] warning: {0} installed as {0}.pacnew\n", a.display()));
        let v = pc.files().view(5, true).unwrap();
        let at = |n: &str| v.files.iter().find(|x| x.path.ends_with(n)).unwrap().at_s;
        assert_eq!((at("a.conf.pacnew"), at("b.conf.pacnew")), (1_769_904_000, 1_000_000));
    }

    #[test]
    fn settings_an_update_set_aside_are_counted_and_a_removed_apps_are_not() {
        let pc = Pc::new();
        for f in ["etc/dropped.pacsave", "etc/gone.pacsave", "etc/silent.pacsave"] {
            pc.write(f, "x\n");
        }
        let line = |f: &str| format!("[2026-01-01T00:00:00+0000] [ALPM] warning: {0} saved as {0}.pacsave\n", pc.path(f).display());
        pc.write("log", &format!("{}[2026-01-01T00:00:01+0000] [ALPM] upgraded app (1-1 -> 2-1)\n{}[2026-01-01T00:00:02+0000] [ALPM] removed other (1-1)\n", line("etc/dropped"), line("etc/gone")));
        let f = pc.files();
        let v = f.view(5, true).unwrap();
        let by = |n: &str| v.files.iter().find(|x| x.path.ends_with(n)).unwrap();
        for x in &v.files {
            assert_eq!(x.what, "Your earlier settings, set aside when an app was removed or stopped using this file");
        }
        assert_eq!(by("dropped.pacsave").advice, "An update stopped using this file, so these settings no longer count. See whether you still need any of them.");
        assert_eq!(by("gone.pacsave").advice, SAVED_ADVICE);
        assert!(by("silent.pacsave").advice.ends_with("Not counted in the suggestion: the package log does not say which of the two happened."));
        assert_eq!(f.waiting(), Some(1), "only the one an update set aside");
    }
}
