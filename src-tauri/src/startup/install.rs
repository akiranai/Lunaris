//! What switching a service off and on again would do to its links, worked out before anything is switched.
//! `systemctl disable` takes away every link to a unit in the owner's folder, hand-made ones too, and `enable` makes
//! only the links that the unit file's own install section names (systemctl(1): "the two commands are otherwise not
//! symmetric"). So a switch is offered only where the second brings back all that the first takes away.

use super::units::is_instance_name;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const OWN_WAY: &str = "It is set to start in a way that Lunaris could not put back, so it has no switch here.";
const LINKED: &str = "Its file is kept in another folder. Switching it off would take it out of this list for good, so it has no switch here.";
pub(super) const BLOCKED: &str = "It is blocked on this PC (\"masked\"), so it does not start, and it has no switch here.";
const NO_FILE: &str = "Its file is gone, so it does not start and there is nothing to switch.";

/// Folders of links that make units start.
pub(super) const LINK_FOLDERS: [&str; 3] = [".wants", ".requires", ".upholds"];

/// What the install section of a unit asks for.
#[derive(Debug, Default, PartialEq)]
struct Setting {
    /// The links `enable` makes, as paths below the owner's unit folder.
    links: BTreeSet<PathBuf>,
    /// Units that are switched along with it.
    also: Vec<String>,
    /// A name in it could not be worked out.
    unclear: bool,
}

/// `foo@.service` for `foo@1.service`, any other name as it is.
pub(super) fn file_name_of(unit: &str) -> String {
    match (is_instance_name(unit), unit.split_once('@'), unit.rsplit_once('.')) {
        (true, Some((template, _)), Some((_, kind))) => format!("{template}@.{kind}"),
        _ => unit.to_string(),
    }
}

/// The few stand-ins that are used in install sections; None when another one is left over.
fn expand(word: &str, unit: &str) -> Option<String> {
    let stem = unit.rsplit_once('.').map_or(unit, |(s, _)| s);
    let (prefix, instance) = stem.split_once('@').unwrap_or((stem, ""));
    let out = word.replace("%i", instance).replace("%p", prefix).replace("%n", unit).replace("%N", stem);
    (!out.contains('%')).then_some(out)
}

/// `texts`: the unit file, then its drop-ins.
fn setting_of(texts: &[String], unit: &str) -> Setting {
    let mut lists: [Vec<String>; 5] = Default::default();
    for t in texts {
        let mut in_install = false;
        for l in t.replace("\\\n", " ").lines().map(str::trim) {
            if l.starts_with('[') && l.ends_with(']') {
                in_install = l == "[Install]";
            }
            let Some((k, v)) = l.split_once('=').filter(|_| in_install) else { continue };
            let Some(i) = ["WantedBy", "RequiredBy", "UpheldBy", "Alias", "Also"].iter().position(|x| *x == k.trim()) else { continue };
            // An empty line takes back the ones before it.
            if v.trim().is_empty() {
                lists[i].clear();
            }
            lists[i].extend(v.split_whitespace().map(String::from));
        }
    }
    let mut s = Setting::default();
    for (i, list) in lists.iter().enumerate() {
        for w in list {
            match (expand(w, unit), LINK_FOLDERS.get(i)) {
                (None, _) => s.unclear = true,
                (Some(w), Some(folder)) => drop(s.links.insert(Path::new(&format!("{w}{folder}")).join(unit))),
                // Its own name again is no second one.
                (Some(w), None) if i == 3 => drop((w != unit).then(|| s.links.insert(w.into()))),
                (Some(w), None) => s.also.push(w),
            }
        }
    }
    s
}

fn small_text(p: &Path) -> Option<String> {
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= 256 * 1024).then(|| std::fs::read_to_string(p).ok()).flatten()
}

/// Its install section makes no links, and only names other units to switch along.
pub(super) fn only_names_others(file: &Path) -> bool {
    small_text(file).map(|t| setting_of(&[t], "")).is_some_and(|s| s.links.is_empty() && !s.unclear && !s.also.is_empty())
}

/// The unit's file and drop-ins. A file in a folder Lunaris does not know is found through the unit's own link.
fn texts_of(unit: &str, folders: &[PathBuf], links: &BTreeSet<PathBuf>) -> Option<Vec<String>> {
    let file = file_name_of(unit);
    let known = folders.iter().find_map(|d| small_text(&d.join(&file)));
    let mut out = vec![known.or_else(|| links.iter().find_map(|l| small_text(&folders.first()?.join(l))))?];
    for d in folders.iter().flat_map(|d| BTreeSet::from([d.join(format!("{file}.d")), d.join(format!("{unit}.d"))])) {
        let mut parts: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "conf")).collect();
        parts.sort();
        out.extend(parts.iter().filter_map(|p| small_text(p)));
    }
    Some(out)
}

/// Whether an entry in the owner's folder belongs to `unit`: by its name, or as a link that ends at it (`disable` goes
/// by both).
fn is_of(entry: &Path, unit: &str) -> bool {
    let named = |p: &Path| p.file_name().is_some_and(|f| f == unit);
    named(entry) || std::fs::read_link(entry).is_ok_and(|t| named(&t) || std::fs::canonicalize(entry).is_ok_and(|t| named(&t)))
}

/// The links to a unit in the owner's folder as they are now, as paths below it: the ones that make it start (also
/// under another name), and its other names.
fn links_now(own: &Path, unit: &str) -> BTreeSet<PathBuf> {
    let mut out = BTreeSet::new();
    for e in std::fs::read_dir(own).into_iter().flatten().flatten() {
        let name = e.file_name();
        if LINK_FOLDERS.iter().any(|f| name.to_string_lossy().ends_with(f)) {
            let inside = std::fs::read_dir(e.path()).into_iter().flatten().flatten().map(|l| l.path());
            out.extend(inside.filter(|l| is_of(l, unit)).filter_map(|l| l.strip_prefix(own).ok().map(PathBuf::from)));
        } else if name != *unit && is_of(&e.path(), unit) {
            out.insert(name.into());
        }
    }
    out
}

/// The file systemd takes for a unit: the first one, a numbered copy's own file before that of its template.
fn file_of(unit: &str, folders: &[PathBuf]) -> Option<PathBuf> {
    [unit.to_string(), file_name_of(unit)].iter().flat_map(|n| folders.iter().map(move |d| d.join(n))).find(|p| std::fs::symlink_metadata(p).is_ok())
}

/// A unit file that is empty or leads to /dev/null keeps the unit from ever starting (`systemctl mask`).
pub(super) fn is_blocked(unit: &str, folders: &[PathBuf]) -> bool {
    let Some(p) = file_of(unit, folders) else { return false };
    std::fs::canonicalize(&p).is_ok_and(|real| real == Path::new("/dev/null")) || std::fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() == 0)
}

/// Only a second name of another unit in these folders.
fn is_second_name(unit: &str, folders: &[PathBuf]) -> bool {
    let Some(real) = file_of(unit, folders).filter(|p| p.is_symlink()).and_then(|p| std::fs::canonicalize(p).ok()) else { return false };
    real.file_name().is_some_and(|f| f != unit && f != file_name_of(unit).as_str()) && folders.iter().filter_map(|d| std::fs::canonicalize(d).ok()).any(|d| real.parent() == Some(&d))
}

/// The unit file itself is only a link to a folder systemd does not look into: `disable` removes that link as well,
/// and then the service is not known any more.
fn file_is_elsewhere(unit: &str, folders: &[PathBuf]) -> bool {
    let Some(p) = folders.first().map(|own| own.join(unit)).filter(|p| std::fs::read_link(p).is_ok()) else { return false };
    std::fs::canonicalize(&p).is_ok_and(|real| !folders.iter().filter_map(|d| std::fs::canonicalize(d).ok()).any(|d| real.parent() == Some(&d)))
}

/// Why a row gets no switch, as one plain sentence; None when off and back on end where they began. `folders`: the
/// owner's unit folder first, then the others.
pub(super) fn why_no_switch(units: &[String], enabled: bool, folders: &[PathBuf]) -> Option<String> {
    let own = folders.first()?;
    if let Some(u) = units.iter().find(|u| is_blocked(u, folders)) {
        return Some(if units.len() == 1 { BLOCKED.into() } else { format!("A part of it, {u}, is blocked on this PC, so it has no switch here.") });
    }
    let (mut todo, mut seen) = (units.to_vec(), BTreeSet::new());
    while let Some(u) = todo.pop() {
        if !seen.insert(u.clone()) {
            continue;
        }
        let (mine, now) = (units.contains(&u), links_now(own, &u));
        let Some(texts) = texts_of(&u, folders, &now) else {
            if mine {
                return Some(NO_FILE.into());
            }
            continue;
        };
        let s = setting_of(&texts, &u);
        if !mine && !(s.links.is_empty() && now.is_empty()) {
            return Some(format!("It can only be switched together with {u}, so it has no switch here."));
        }
        if mine && enabled {
            if file_is_elsewhere(&u, folders) {
                return Some(LINKED.into());
            }
            if s.unclear || now != s.links || is_second_name(&u, folders) {
                return Some(OWN_WAY.into());
            }
        }
        todo.extend(s.also);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    const PLAIN: &str = "[Service]\nExecStart=/bin/true\n[Install]\nWantedBy=default.target\n";

    /// The owner's unit folder and the packages' one, in a temp folder.
    struct Pc(tempfile::TempDir);
    impl Pc {
        fn new() -> Pc {
            let pc = Pc(tempfile::tempdir().unwrap());
            pc.folders().iter().for_each(|d| fs::create_dir_all(d).unwrap());
            pc
        }
        fn folders(&self) -> [PathBuf; 2] {
            [self.0.path().join("own"), self.0.path().join("usr")]
        }
        fn package(&self, unit: &str, text: &str) -> &Pc {
            fs::create_dir_all(self.folders()[1].join(unit).parent().unwrap()).unwrap();
            fs::write(self.folders()[1].join(unit), text).unwrap();
            self
        }
        /// A link in the owner's folder to a package's file (or to `to`, when that is a full path).
        fn link(&self, at: &str, to: &str) -> &Pc {
            let l = self.folders()[0].join(at);
            fs::create_dir_all(l.parent().unwrap()).unwrap();
            symlink(self.folders()[1].join(to), l).unwrap();
            self
        }
        fn why(&self, units: &[&str], enabled: bool) -> Option<String> {
            why_no_switch(&units.iter().map(|u| u.to_string()).collect::<Vec<_>>(), enabled, &self.folders())
        }
    }

    #[test]
    fn a_package_service_as_enable_leaves_it_gets_its_switch() {
        let pc = Pc::new();
        pc.package("sync.service", PLAIN).link("default.target.wants/sync.service", "sync.service");
        assert_eq!(pc.why(&["sync.service"], true), None);
        assert_eq!(pc.why(&["sync.service"], false), None);
        // A numbered copy, through its template, with the number in the setting.
        pc.package("mount@.service", "[Install]\nWantedBy=%i.target\n").link("a1.target.wants/mount@a1.service", "mount@.service");
        assert_eq!(pc.why(&["mount@a1.service"], true), None);
        // More than one target, a line that goes on, and a setting that a drop-in adds.
        pc.package("two.service", "[Install]\nWantedBy=a.target \\\n  b.target\n").package("two.service.d/more.conf", "[Install]\nUpheldBy=c.target\n");
        for l in ["a.target.wants", "b.target.wants", "c.target.upholds"] {
            pc.link(&format!("{l}/two.service"), "two.service");
        }
        assert_eq!(pc.why(&["two.service"], true), None);
        // Its second name comes and goes with it.
        pc.package("alias.service", "[Install]\nWantedBy=default.target\nAlias=nick.service\n").link("default.target.wants/alias.service", "alias.service").link("nick.service", "alias.service");
        assert_eq!(pc.why(&["alias.service"], true), None);
    }

    #[test]
    fn links_that_enable_would_not_make_again_mean_no_switch() {
        let pc = Pc::new();
        // By hand, for a file with no install section.
        pc.package("static.service", "[Service]\nExecStart=/bin/true\n").link("default.target.wants/static.service", "static.service");
        assert_eq!(pc.why(&["static.service"], true).as_deref(), Some(OWN_WAY));
        // To another target than the file names (the package changed it, or by hand).
        pc.package("moved.service", PLAIN).link("graphical-session.target.wants/moved.service", "moved.service");
        assert_eq!(pc.why(&["moved.service"], true).as_deref(), Some(OWN_WAY));
        // One link more than the file names, and a second name made by hand.
        pc.package("more.service", PLAIN).link("default.target.wants/more.service", "more.service").link("x.target.wants/more.service", "more.service");
        assert_eq!(pc.why(&["more.service"], true).as_deref(), Some(OWN_WAY));
        pc.package("named.service", PLAIN).link("default.target.wants/named.service", "named.service").link("other.service", "named.service");
        assert_eq!(pc.why(&["named.service"], true).as_deref(), Some(OWN_WAY));
        // A stand-in Lunaris does not know.
        pc.package("odd.service", "[Install]\nWantedBy=%H.target\n").link("a.target.wants/odd.service", "odd.service");
        assert_eq!(pc.why(&["odd.service"], true).as_deref(), Some(OWN_WAY));
    }

    #[test]
    fn a_second_name_has_to_come_and_go_with_it() {
        const TWO: &str = "[Install]\nWantedBy=default.target\nAlias=nick.service same.service\n";
        let pc = Pc::new();
        pc.package("same.service", TWO).link("default.target.wants/same.service", "same.service");
        // Off and on would make a second name that was not there.
        assert_eq!(pc.why(&["same.service"], true).as_deref(), Some(OWN_WAY));
        pc.link("nick.service", "same.service");
        assert_eq!(pc.why(&["same.service"], true), None, "its own name again is no second one");
        // Started under its second name too, by hand: `disable` takes that link away, `enable` does not make it.
        for to in ["same.service", "../own/nick.service"] {
            let at = pc.folders()[0].join("x.target.wants/nick.service");
            pc.link("x.target.wants/nick.service", to);
            assert_eq!(pc.why(&["same.service"], true).as_deref(), Some(OWN_WAY), "{to}");
            assert_eq!(pc.why(&["nick.service"], true).as_deref(), Some(OWN_WAY), "the second name is no service of its own");
            fs::remove_file(at).unwrap();
        }
        assert_eq!(pc.why(&["same.service"], true), None);
        // Another numbered copy of the same template is another service.
        pc.package("copy@.service", PLAIN).link("default.target.wants/copy@1.service", "copy@.service").link("x.target.wants/copy@2.service", "copy@.service");
        assert_eq!(pc.why(&["copy@1.service"], true), None);
    }

    #[test]
    fn a_blocked_service_says_so() {
        let pc = Pc::new();
        pc.package("tool.service", PLAIN).link("default.target.wants/tool.service", "tool.service").link("tool.service", "/dev/null");
        assert_eq!(pc.why(&["tool.service"], true).as_deref(), Some(BLOCKED));
        // An empty file blocks as well, and one numbered copy can be blocked by itself.
        pc.package("void.service", "").link("default.target.wants/void.service", "void.service");
        assert_eq!(pc.why(&["void.service"], true).as_deref(), Some(BLOCKED));
        pc.package("copy@.service", PLAIN).link("default.target.wants/copy@1.service", "copy@.service").link("default.target.wants/copy@2.service", "copy@.service").link("copy@2.service", "/dev/null");
        assert_eq!((pc.why(&["copy@1.service"], true), pc.why(&["copy@2.service"], true).as_deref()), (None, Some(BLOCKED)));
        // Only one of the two in a row.
        pc.package("pair.service", PLAIN).package("pair.timer", "[Install]\nWantedBy=timers.target\n").link("timers.target.wants/pair.timer", "pair.timer").link("default.target.wants/pair.service", "pair.service").link("pair.service", "/dev/null");
        assert_eq!(pc.why(&["pair.timer", "pair.service"], true).as_deref(), Some("A part of it, pair.service, is blocked on this PC, so it has no switch here."));
    }

    #[test]
    fn a_file_that_is_only_linked_or_gone_means_no_switch() {
        let pc = Pc::new();
        let away = pc.0.path().join("dotfiles/tool.service");
        fs::create_dir_all(away.parent().unwrap()).unwrap();
        fs::write(&away, PLAIN).unwrap();
        pc.link("tool.service", away.to_str().unwrap()).link("default.target.wants/tool.service", away.to_str().unwrap());
        assert_eq!(pc.why(&["tool.service"], true).as_deref(), Some(LINKED));
        pc.link("default.target.wants/removed.service", "removed.service");
        assert_eq!(pc.why(&["removed.service"], true).as_deref(), Some(NO_FILE));
    }

    #[test]
    fn a_service_that_drags_another_along_gets_no_switch_unless_they_are_one_row() {
        let pc = Pc::new();
        pc.package("player.service", "[Install]\nWantedBy=default.target\nAlso=player.socket\n").package("player.socket", "[Install]\nWantedBy=sockets.target\n");
        pc.link("default.target.wants/player.service", "player.service").link("sockets.target.wants/player.socket", "player.socket");
        assert_eq!(pc.why(&["player.service", "player.socket"], true), None, "one row: both go and both come back");
        // Its socket is off: switching the service off and on would switch the socket on.
        fs::remove_file(pc.folders()[0].join("sockets.target.wants/player.socket")).unwrap();
        assert_eq!(pc.why(&["player.service"], true).as_deref(), Some("It can only be switched together with player.socket, so it has no switch here."));
        // One that is named but has nothing to switch changes nothing.
        pc.package("a.timer", "[Install]\nWantedBy=timers.target\nAlso=a.service\n").package("a.service", "[Service]\n").link("timers.target.wants/a.timer", "a.timer");
        assert_eq!(pc.why(&["a.timer"], true), None);
        // Two that name each other come to an end.
        pc.package("p.service", "[Install]\nWantedBy=d.target\nAlso=q.service\n").package("q.service", "[Install]\nWantedBy=d.target\nAlso=p.service\n");
        assert!(pc.why(&["p.service"], false).unwrap().contains("together with q.service"));
    }

    #[test]
    fn an_empty_line_takes_back_and_other_sections_do_not_count() {
        let s = setting_of(&["[Unit]\nWantedBy=x.target\n[Install]\nWantedBy=a.target\nWantedBy=\nWantedBy=b.target\n# Alias=z.service\n".into()], "u.service");
        assert_eq!(s.links, BTreeSet::from(["b.target.wants/u.service".into()]));
        assert!(!s.unclear && s.also.is_empty());
    }
}
