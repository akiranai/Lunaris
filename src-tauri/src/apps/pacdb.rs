//! The package database, read straight from its folder (no command, no password):
//! each package's `desc` for name, size, why it is installed and what it needs;
//! its `files` list only to find who owns a launcher or a program.

use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A `desc` bigger than this is not read.
const MAX_DESC: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pkg {
    pub name: String,
    /// The folder name in the database (`name-version`).
    pub dir: String,
    pub size: u64,
    /// Chosen by the owner (not pulled in as a helper).
    pub explicit: bool,
    pub depends: Vec<String>,
    /// What the package only suggests (`name: why` lines, reduced to the name).
    pub optdepends: Vec<String>,
    pub provides: Vec<String>,
    pub groups: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Db {
    root: PathBuf,
    pub pkgs: BTreeMap<String, Pkg>,
    /// Entries that could not be read.
    pub unreadable: usize,
    /// What a name stands for: a package of that name, or the packages that provide it.
    names: HashMap<String, Vec<String>>,
}

/// `foo>=1.2` -> `foo`, `libfoo.so=1-64` -> `libfoo.so`, `foo: why` -> `foo`.
pub fn bare_name(dep: &str) -> &str {
    let end = dep.find(['<', '>', '=', ':', ' ']).unwrap_or(dep.len());
    &dep[..end]
}

fn sections(text: &str) -> HashMap<&str, Vec<&str>> {
    let mut out: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut cur: Option<&str> = None;
    for line in text.lines() {
        let l = line.trim_end();
        if l.len() > 2 && l.starts_with('%') && l.ends_with('%') {
            cur = Some(&l[1..l.len() - 1]);
            out.entry(cur.unwrap_or_default()).or_default();
        } else if l.is_empty() {
            cur = None;
        } else if let Some(c) = cur {
            out.entry(c).or_default().push(l);
        }
    }
    out
}

/// libalpm writes a blank line after every section, the last one too, and every header whole. A record
/// that does not end that way was cut off (even inside a list of needs), and is not trusted.
fn complete(text: &str) -> bool {
    if !text.ends_with("\n\n") {
        return false;
    }
    let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
    !(last.starts_with('%') && !(last.len() > 2 && last.ends_with('%')))
}

/// One `desc` file. None when there is no usable name.
pub fn parse_desc(dir: &str, text: &str) -> Option<Pkg> {
    if !complete(text) {
        return None;
    }
    let s = sections(text);
    let one = |k: &str| s.get(k).and_then(|v| v.first()).copied();
    let name = one("NAME")?.trim().to_string();
    if name.is_empty() || name.contains('/') || name.starts_with('.') {
        return None;
    }
    // Every record has a version and (written much later) a validation line; one without them was
    // cut off, and is not trusted. (The size is not checked: meta packages have none.)
    if one("VERSION").is_none() || one("VALIDATION").is_none() {
        return None;
    }
    let list = |k: &str| s.get(k).map(|v| v.iter().map(|d| bare_name(d).to_string()).filter(|d| !d.is_empty()).collect::<Vec<_>>()).unwrap_or_default();
    Some(Pkg {
        name,
        dir: dir.to_string(),
        size: one("SIZE").and_then(|v| v.trim().parse().ok()).unwrap_or(0),
        explicit: one("REASON").is_none_or(|r| r.trim() != "1"),
        depends: list("DEPENDS"),
        optdepends: list("OPTDEPENDS"),
        provides: list("PROVIDES"),
        groups: s.get("GROUPS").map(|v| v.iter().map(|g| g.trim().to_string()).collect()).unwrap_or_default(),
    })
}

fn read_one(dir: &Path) -> Option<Pkg> {
    let desc = dir.join("desc");
    let meta = std::fs::metadata(&desc).ok()?;
    if !meta.is_file() || meta.len() > MAX_DESC {
        return None;
    }
    let bytes = std::fs::read(&desc).ok()?;
    parse_desc(dir.file_name()?.to_str()?, &String::from_utf8_lossy(&bytes))
}

/// Reads every package under `root` (normally `/var/lib/pacman/local`).
pub fn read(root: &Path) -> Db {
    let Ok(rd) = std::fs::read_dir(root) else { return Db { root: root.to_path_buf(), ..Db::default() } };
    let dirs: Vec<PathBuf> = rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect();
    let read: Vec<Option<Pkg>> = dirs.par_iter().map(|d| read_one(d)).collect();
    let unreadable = read.iter().filter(|p| p.is_none()).count();
    let mut pkgs = BTreeMap::new();
    for p in read.into_iter().flatten() {
        pkgs.entry(p.name.clone()).or_insert(p);
    }
    let mut names: HashMap<String, Vec<String>> = HashMap::new();
    for p in pkgs.values() {
        names.entry(p.name.clone()).or_default().push(p.name.clone());
        for v in &p.provides {
            names.entry(v.clone()).or_default().push(p.name.clone());
        }
    }
    Db { root: root.to_path_buf(), pkgs, unreadable, names }
}

impl Db {
    /// The installed packages a dependency name stands for (the package itself or whatever provides it).
    fn satisfied_by(&self, dep: &str) -> &[String] {
        self.names.get(dep).map_or(&[], Vec::as_slice)
    }

    /// For every package, the packages that need it (through names and provides). Only hard needs count.
    pub fn required_by(&self) -> HashMap<String, Vec<String>> {
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        for p in self.pkgs.values() {
            for d in &p.depends {
                for target in self.satisfied_by(d) {
                    if *target != p.name {
                        out.entry(target.clone()).or_default().push(p.name.clone());
                    }
                }
            }
        }
        for v in out.values_mut() {
            v.sort();
            v.dedup();
        }
        out
    }

    /// The `base` package and everything it needs, all the way down. Empty when `base` is not installed.
    pub fn base_set(&self) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut todo = vec!["base".to_string()];
        while let Some(n) = todo.pop() {
            let Some(p) = self.pkgs.get(&n) else { continue };
            if !seen.insert(n) {
                continue;
            }
            for d in &p.depends {
                todo.extend(self.satisfied_by(d).iter().cloned());
            }
        }
        seen
    }

    /// The files a package put on the computer, with their full paths. Empty when the list cannot be read.
    pub fn files_of(&self, name: &str) -> Vec<PathBuf> {
        let Some(bytes) = self.pkgs.get(name).and_then(|p| std::fs::read(self.root.join(&p.dir).join("files")).ok()) else { return Vec::new() };
        String::from_utf8_lossy(&bytes).lines().skip_while(|l| *l != "%FILES%").skip(1).take_while(|l| !l.is_empty()).map(|l| Path::new("/").join(l)).collect()
    }

    /// Which package owns each of the wanted files (paths as `/usr/share/applications/x.desktop`).
    /// Reads the `files` list of every package once, side by side. If two packages claim a file the
    /// one with the smaller name is taken, so the answer never depends on the order of reading.
    /// A `files` list that cannot be read counts into `unreadable`: the answer may miss an owner.
    pub fn owners_of(&mut self, wanted: &HashSet<String>) -> HashMap<String, String> {
        if wanted.is_empty() {
            return HashMap::new();
        }
        let want_rel: HashSet<&str> = wanted.iter().filter_map(|w| w.strip_prefix('/')).collect();
        let read: Vec<(Vec<(String, String)>, bool)> = self
            .pkgs
            .values()
            .collect::<Vec<_>>()
            .par_iter()
            .map(|p| match std::fs::read(self.root.join(&p.dir).join("files")) {
                Ok(bytes) => {
                    let text = String::from_utf8_lossy(&bytes);
                    (text.lines().filter(|l| want_rel.contains(l)).map(|l| (format!("/{l}"), p.name.clone())).collect::<Vec<_>>(), false)
                }
                Err(_) => (Vec::new(), true),
            })
            .collect();
        self.unreadable += read.iter().filter(|(_, bad)| *bad).count();
        let found = read.into_iter().flat_map(|(f, _)| f);
        let mut out: HashMap<String, String> = HashMap::new();
        for (file, pkg) in found {
            out.entry(file).and_modify(|cur| if pkg < *cur { *cur = pkg.clone() }).or_insert(pkg);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Db {
        read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/apps/pacman"))
    }

    #[test]
    fn bare_names() {
        assert_eq!(bare_name("foo>=1.2"), "foo");
        assert_eq!(bare_name("libfoo.so=1-64"), "libfoo.so");
        assert_eq!(bare_name("foo: for tabs"), "foo");
        assert_eq!(bare_name("plain"), "plain");
        assert_eq!(bare_name("a<2"), "a");
    }

    #[test]
    fn a_meta_package_has_no_size_but_a_cut_off_record_is_refused() {
        let ok = "%NAME%\nexample-meta\n\n%VERSION%\n1-1\n\n%VALIDATION%\npgp\n\n%DEPENDS%\nfoo\n\n";
        assert_eq!(parse_desc("example-meta-1-1", ok).unwrap().size, 0);
        assert!(parse_desc("x", "%NAME%\nx\n\n%VERSION%\n1-1\n\n%SIZE%\n5\n").is_none(), "no validation line: cut off");
        assert!(parse_desc("x", "%NAME%\nx\n").is_none());
    }

    #[test]
    fn a_record_cut_off_inside_a_list_or_a_header_is_not_trusted() {
        let whole = "%NAME%\nx\n\n%VERSION%\n1-1\n\n%VALIDATION%\npgp\n\n%DEPENDS%\nfoo\nbar\n\n";
        assert!(parse_desc("x", whole).is_some());
        // the last section stops mid-list: no closing blank line
        assert!(parse_desc("x", "%NAME%\nx\n\n%VERSION%\n1-1\n\n%VALIDATION%\npgp\n\n%DEPENDS%\nfoo\nba").is_none());
        assert!(parse_desc("x", "%NAME%\nx\n\n%VERSION%\n1-1\n\n%VALIDATION%\npgp\n\n%DEPENDS%\nfoo\n").is_none());
        // a header written only in part, then a blank line
        assert!(parse_desc("x", "%NAME%\nx\n\n%VERSION%\n1-1\n\n%VALIDATION%\npgp\n\n%PROVIDES").is_none());
        assert!(parse_desc("x", "%NAME%\nx\n\n%VERSION%\n1-1\n\n%VALIDATION%\npgp\n\n%PROVIDES\n\n").is_none());
        // and through the folder reader: it counts as unreadable, so removing is switched off
        let d = tempfile::tempdir().unwrap();
        let pk = d.path().join("cut-1-1");
        std::fs::create_dir(&pk).unwrap();
        std::fs::write(pk.join("desc"), "%NAME%\ncut\n\n%VERSION%\n1-1\n\n%VALIDATION%\npgp\n\n%DEPENDS%\nfoo\nba").unwrap();
        assert_eq!(read(d.path()).unreadable, 1);
    }

    #[test]
    fn reads_the_fixture_tree() {
        let db = fixture();
        let ed = &db.pkgs["example-editor"];
        assert_eq!(ed.size, 52_428_800);
        assert!(ed.explicit);
        assert_eq!(ed.depends, vec!["example-lib", "libexample.so", "sh"]);
        let lib = &db.pkgs["example-lib"];
        assert!(!lib.explicit, "REASON 1 is a helper");
        assert_eq!(lib.provides, vec!["libexample.so"]);
        assert!(db.pkgs["base"].explicit, "no REASON line means chosen");
        assert_eq!(db.unreadable, 0, "the clean fixture reads completely");
        // a damaged copy: garbage, an empty folder, and a record cut off before its size
        let d = tempfile::tempdir().unwrap();
        for src in ["pacman", "pacman-broken"] {
            for e in std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/apps").join(src)).unwrap().flatten() {
                let to = d.path().join(e.file_name());
                std::fs::create_dir(&to).unwrap();
                for f in std::fs::read_dir(e.path()).unwrap().flatten() {
                    std::fs::copy(f.path(), to.join(f.file_name())).unwrap();
                }
            }
        }
        let damaged = read(d.path());
        assert_eq!(damaged.unreadable, 3);
        assert!(!damaged.pkgs.contains_key("cutoff") && !damaged.pkgs.contains_key("broken"));
        assert_eq!(damaged.pkgs.len(), db.pkgs.len());
    }

    #[test]
    fn required_by_goes_through_provides_and_versions() {
        let db = fixture();
        let rb = db.required_by();
        // example-editor needs `libexample.so=1-64`, which example-lib provides; and `sh`, provided by example-shell
        assert_eq!(rb["example-lib"], vec!["example-editor", "example-plugin"]);
        assert_eq!(rb["example-shell"], vec!["base", "example-editor"]);
        assert!(!rb.contains_key("example-editor"));
        assert!(!rb.contains_key("example-viewer"));
        // a package never needs itself
        assert!(!rb.get("example-selfish").is_some_and(|v| v.contains(&"example-selfish".to_string())));
    }

    #[test]
    fn the_base_set_is_transitive() {
        let base = fixture().base_set();
        for n in ["base", "example-shell", "example-core", "example-libc"] {
            assert!(base.contains(n), "{n} missing from {base:?}");
        }
        assert!(!base.contains("example-editor"));
        assert!(!base.contains("example-plugin"));
    }

    #[test]
    fn an_absent_base_package_gives_an_empty_set() {
        let d = tempfile::tempdir().unwrap();
        assert!(read(d.path()).base_set().is_empty());
        assert!(read(&d.path().join("nope")).pkgs.is_empty());
    }

    #[test]
    fn finds_the_package_that_owns_a_file() {
        let mut db = fixture();
        let want: HashSet<String> = ["/usr/share/applications/example-editor.desktop", "/usr/share/applications/shared.desktop", "/usr/bin/example-viewer", "/usr/bin/unowned"].iter().map(|s| s.to_string()).collect();
        let o = db.owners_of(&want);
        assert_eq!(o["/usr/share/applications/example-editor.desktop"], "example-editor");
        assert_eq!(o["/usr/bin/example-viewer"], "example-viewer");
        assert_eq!(o["/usr/share/applications/shared.desktop"], "example-editor", "two claims: the smaller name wins");
        assert!(!o.contains_key("/usr/bin/unowned"));
        assert_eq!(db.unreadable, 0, "every list of the clean fixture reads");
    }

    #[test]
    fn an_unreadable_files_list_counts_as_unreadable() {
        let d = tempfile::tempdir().unwrap();
        for (n, files) in [("a", true), ("b", false)] {
            let pk = d.path().join(format!("{n}-1-1"));
            std::fs::create_dir(&pk).unwrap();
            std::fs::write(pk.join("desc"), format!("%NAME%\n{n}\n\n%VERSION%\n1-1\n\n%VALIDATION%\npgp\n\n%SIZE%\n5\n\n")).unwrap();
            if files {
                std::fs::write(pk.join("files"), format!("%FILES%\nusr/bin/{n}\n")).unwrap();
            }
        }
        let mut db = read(d.path());
        assert_eq!(db.unreadable, 0);
        let o = db.owners_of(&["/usr/bin/a".to_string()].into_iter().collect());
        assert_eq!(o["/usr/bin/a"], "a");
        assert_eq!(db.unreadable, 1, "b has no readable files list");
    }

    #[test]
    fn two_thousand_packages_in_well_under_a_second() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..2000 {
            let dir = d.path().join(format!("gen-pkg-{i}-1.0-1"));
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join("desc"), format!("%NAME%\ngen-pkg-{i}\n\n%VERSION%\n1.0-1\n\n%VALIDATION%\npgp\n\n%SIZE%\n{}\n\n%REASON%\n1\n\n%DEPENDS%\ngen-pkg-{}\nglibc>=2.0\n\n%PROVIDES%\nlibgen{i}.so=1-64\n\n", i * 1000, (i + 1) % 2000)).unwrap();
            let files: String = (0..400).map(|n| format!("usr/lib/gen{i}/file{n}\n")).collect();
            std::fs::write(dir.join("files"), format!("%FILES%\nusr/share/applications/gen{i}.desktop\n{files}")).unwrap();
        }
        let t = std::time::Instant::now();
        let mut db = read(d.path());
        let rb = db.required_by();
        let _ = db.base_set();
        let owners = db.owners_of(&["/usr/share/applications/gen1999.desktop".to_string()].into_iter().collect());
        let took = t.elapsed();
        assert_eq!(db.pkgs.len(), 2000);
        assert_eq!(rb["gen-pkg-5"], vec!["gen-pkg-4"]);
        assert_eq!(owners["/usr/share/applications/gen1999.desktop"], "gen-pkg-1999");
        assert!(took < std::time::Duration::from_secs(1), "took {took:?}");
    }
}
