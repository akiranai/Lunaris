//! Test help: recorded process trees. `tests/fixtures/proc-trees/<name>.txt` holds the processes of one situation as
//! they were seen on a real computer, with made-up names, numbers and paths; `Tree` writes them out as a `/proc`.
//! A process is a line `[id] parent=… start=… mem=…` (memory in MiB) and lines `comm=`, `exe=`, `args=a | b`,
//! `group=`, `env=A=1 | B=2` below it. `is=` says what a person would call it (`-`: machinery around a game or an app;
//! `A or B`: B when the part that says A is gone). The session's own processes are always there: the owner's service
//! manager (1200), the desktop (1300) and Lunaris (4000).

use super::*;

pub struct Tree {
    pub dir: tempfile::TempDir,
}

const SESSION: &str = "/user.slice/user-1000.slice/session-3.scope";
const BASE: &str = "
[1] parent=0 uid=0
comm=systemd
group=/init.scope
[2] parent=0 uid=0
comm=kthreadd
group=/
[1200] parent=1
comm=systemd
exe=/usr/lib/systemd/systemd
group=/user.slice/user-1000.slice/user@1000.service/init.scope
[1300] parent=1200
comm=Hyprland
exe=/usr/bin/Hyprland
[4000] parent=1300
comm=lunaris
exe=/usr/bin/lunaris
";

impl Tree {
    pub fn load(name: &str) -> Tree {
        let f = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/proc-trees").join(format!("{name}.txt"));
        Tree::of(&std::fs::read_to_string(&f).unwrap_or_else(|e| panic!("{}: {e}", f.display())))
    }

    pub fn of(text: &str) -> Tree {
        let t = Tree { dir: tempfile::tempdir().unwrap() };
        std::fs::write(t.path().join("stat"), "cpu  1000 0 0 0 0 0 0 0\n").unwrap();
        t.add(BASE);
        t.add(text);
        t
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn add(&self, text: &str) {
        let mut block: Vec<&str> = Vec::new();
        for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).chain(["[end]"]) {
            if l.starts_with('[') && !block.is_empty() {
                self.write(&std::mem::take(&mut block));
            }
            block.push(l);
        }
    }

    fn write(&self, block: &[&str]) {
        let (pid, rest) = block[0].strip_prefix('[').and_then(|l| l.split_once(']')).unwrap();
        let num = |k: &str, or: u64| rest.split_whitespace().find_map(|w| w.strip_prefix(k)?.strip_prefix('=')).map_or(or, |v| v.parse().unwrap());
        let get = |k: &str| block[1..].iter().find_map(|l| l.strip_prefix(k)?.strip_prefix('='));
        let list = |k: &str| get(k).map(|v| v.split(" | ").map(|a| format!("{a}\0")).collect::<String>()).unwrap_or_default();
        let (ppid, uid, comm) = (num("parent", 1300), num("uid", 1000), get("comm").unwrap());
        let d = self.path().join(pid);
        std::fs::create_dir_all(&d).unwrap();
        let w = |f: &str, t: String| std::fs::write(d.join(f), t).unwrap();
        w("stat", format!("{pid} ({comm}) S {ppid} {pid} {pid} 0 -1 4194304 100 0 0 0 {} 0 0 0 20 0 1 0 {} 1000000 1000\n", num("cpu", 0), num("start", pid.parse().unwrap())));
        w("status", format!("Name:\t{comm}\nState:\tS (sleeping)\nPid:\t{pid}\nPPid:\t{ppid}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\nVmSwap:\t{} kB\n", num("swap", 0) * 1024));
        w("comm", format!("{comm}\n"));
        w("statm", format!("1000 {} 1 1 0 1 0\n", num("mem", 1) * 256));
        w("cgroup", format!("0::{}\n", get("group").unwrap_or(SESSION)));
        w("cmdline", list("args"));
        w("environ", list("env"));
        if let Some(is) = get("is") {
            w("is", is.to_string());
        }
        let _ = std::fs::remove_file(d.join("exe"));
        if let Some(e) = get("exe") {
            std::os::unix::fs::symlink(e, d.join("exe")).unwrap();
        }
    }

    /// What a person would call this process.
    pub fn is(&self, pid: u32) -> String {
        std::fs::read_to_string(self.path().join(pid.to_string()).join("is")).unwrap_or_else(|_| panic!("{pid} has no is="))
    }

    pub fn snap(&self) -> ProcSnapshot {
        snapshot_with(self.path(), 4096, 4000)
    }

    pub fn rows(&self) -> Vec<ProgramUse> {
        self.rows_with(&mut Book::default())
    }

    /// The rows without the session's own, by name.
    pub fn rows_with(&self, book: &mut Book) -> Vec<ProgramUse> {
        book.refresh();
        let s = grouped(self.snap(), &|w| book.knows(w));
        let mut v = top_named(&s, &s, By::Cpu, 1000, 100, book);
        v.retain(|r| !r.critical && !r.own && r.name != book::KERNEL);
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }
}

/// A name book with the desktop entries of the apps in the recorded trees, written to `dir`.
pub fn desk(dir: &Path) -> Book {
    for (id, name, exec, kind) in [
        ("org.kde.kate", "Kate", "/usr/bin/kate %U", "Utility"),
        ("example-chat", "Example Chat", "/usr/bin/example-chat", "Network"),
        ("com.example.Code", "Code", "/usr/bin/flatpak run com.example.Code", "Development"),
        ("com.valvesoftware.Steam", "Steam", "/usr/bin/flatpak run com.valvesoftware.Steam", "Network;Game"),
        ("firefox", "Firefox", "/usr/lib/firefox/firefox %u", "Network"),
        ("vim", "Vim", "/usr/bin/vim %F", "Utility"),
    ] {
        std::fs::write(dir.join(format!("{id}.desktop")), format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nCategories={kind};\n")).unwrap();
    }
    Book::new(book::Places { apps: vec![dir.to_path_buf()], ..book::Places::default() })
}

pub fn names(v: &[ProgramUse]) -> Vec<&str> {
    v.iter().map(|r| r.name.as_str()).collect()
}

pub fn row<'a>(v: &'a [ProgramUse], name: &str) -> &'a ProgramUse {
    v.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no row {name} in {:?}", names(v)))
}

/// What asking a row to close would signal.
pub fn asked(t: &Tree, r: &ProgramUse) -> (EndResult, Vec<u32>) {
    let sent = std::cell::RefCell::new(vec![]);
    let kill = |p: u32, _: i32| {
        sent.borrow_mut().push(p);
        true
    };
    let out = end_program_in(t.path(), 4000, Some(r), false, 1000, &kill, &|_| false, Duration::ZERO);
    (out, sent.into_inner())
}
