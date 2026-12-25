use super::*;
use crate::runner::FakeRunner;
use std::fs;

pub(crate) fn part(user: bool, reference: &str, title: Option<&str>, version: Option<&str>, size: u64, dir: &Path) -> Part {
    Part { user, reference: reference.into(), title: title.map(String::from), version: version.map(String::from), size, dir: dir.into() }
}

pub(crate) fn answers(f: &Found) -> FakeRunner {
    FakeRunner::new().reply(&["/proc/self/exe", FLAG], 0, serde_json::to_string(f).unwrap().as_bytes(), b"")
}

fn put(p: PathBuf, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

const C1: &str = "1111111111111111aaaaaaaaaaaaaaaa";
const C2: &str = "2222222222222222bbbbbbbbbbbbbbbb";

/// A made-up PC below a temp folder: the system's parts, and one app that runs on Platform 50.
struct Pc {
    dir: tempfile::TempDir,
}
impl Pc {
    fn new() -> Pc {
        let pc = Pc { dir: tempfile::tempdir().unwrap() };
        pc.app("sys", "org.example.Viewer", "org.example.Platform/x86_64/50");
        pc.runtime("sys", "org.example.Platform/x86_64/50", "org.example.Platform.GL");
        pc
    }
    fn at(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }
    fn app(&self, place: &str, id: &str, runtime: &str) {
        put(self.at(&format!("{place}/app/{id}/x86_64/stable/active/metadata")), &format!("[Application]\nname={id}\nruntime={runtime}\n\n[Extension {id}.Locale]\ndirectory=share\n"));
        std::os::unix::fs::symlink("x86_64/stable", self.at(&format!("{place}/app/{id}/current"))).unwrap();
    }
    fn runtime(&self, place: &str, r: &str, point: &str) {
        put(self.at(&format!("{place}/runtime/{r}/active/metadata")), &format!("[Runtime]\nname=x\n\n[Extension {point}@old]\nversions=50;1.4\n"));
    }
    fn found(&self, parts: Vec<Part>) -> Found {
        let place = |user, main, p: &str| Place { user, main, path: self.at(p) };
        Found { library: true, places: vec![place(false, true, "sys"), place(false, false, "extra"), place(true, true, "own")], parts }
    }
    fn part(&self, user: bool, r: &str, commit: &str) -> Part {
        part(user, &format!("runtime/{r}"), None, None, 100, &self.at(&format!("{}/runtime/{r}/{commit}", if user { "own" } else { "sys" })))
    }
    fn look(&self, parts: Vec<Part>) -> Look {
        match read(&answers(&self.found(parts)), self.dir.path(), 1000) {
            Listing::Parts(l) => l,
            Listing::Absent => panic!("absent"),
            Listing::Unread(w) => panic!("{w}"),
        }
    }
}
fn refs(l: &Look) -> Vec<&str> {
    l.go.iter().map(|p| p.reference.as_str()).collect()
}

#[test]
fn no_flatpak_is_no_row_and_no_answer_is_said() {
    let at = Path::new("/nowhere");
    assert!(matches!(read(&FakeRunner::new(), at, 1000), Listing::Absent));
    assert!(matches!(read(&answers(&Found::default()), at, 1000), Listing::Absent));
    for r in [FakeRunner::new().reply(&["/proc/self/exe"], 1, b"", b"boom"), FakeRunner::new().reply(&["/proc/self/exe"], 0, b"not json", b""), FakeRunner::new().reply(&["/proc/self/exe"], -1, b"", b"")] {
        assert!(matches!(read(&r, at, 1000), Listing::Unread(_)));
    }
}

#[test]
fn only_parts_with_a_plain_reference_are_taken() {
    let pc = Pc::new();
    let good = pc.part(false, "org.example.Old/x86_64/40", C1);
    let bad = ["app/org.example.Viewer/x86_64/stable", "runtime/org.example.Old", "runtime/--force/x86_64/1", "runtime/org.example.Old/x86_64/1/2", "runtime/org.example.O ld/x86_64/1", "org.example.Old/x86_64/40"];
    let mut all = vec![good.clone()];
    all.extend(bad.iter().map(|r| Part { reference: r.to_string(), ..good.clone() }));
    let l = pc.look(all);
    assert_eq!((l.go, l.kept, l.busy, l.others), (vec![good], vec![], false, false));
}

#[test]
fn what_an_app_runs_on_stays_whatever_the_list_says() {
    let pc = Pc::new();
    let l = pc.look(vec![pc.part(false, "org.example.Platform/x86_64/50", C1), pc.part(false, "org.example.Platform/x86_64/49", C1)]);
    assert_eq!(refs(&l), ["runtime/org.example.Platform/x86_64/49"]);
    assert_eq!(l.kept, [Kept { name: "org.example.Platform 50".into(), reason: "org.example.Viewer runs on it".into() }]);
    // An app whose needs cannot be read: nothing goes at all.
    fs::write(pc.at("sys/app/org.example.Viewer/x86_64/stable/active/metadata"), "[Application]\nname=x\n").unwrap();
    assert!(matches!(read(&answers(&pc.found(vec![pc.part(false, "org.example.Old/x86_64/40", C1)])), pc.dir.path(), 1000), Listing::Unread(w) if w == APPS_UNREAD));
}

#[test]
fn an_app_from_elsewhere_keeps_what_flatpak_did_not_look_at_for_it() {
    let pc = Pc::new();
    // The system's app may take the owner's graphics part, or the owner's languages for it.
    let l = pc.look(vec![pc.part(true, "org.example.Platform.GL.card-1/x86_64/1.4", C1), pc.part(true, "org.example.Viewer.Locale/x86_64/stable", C1), pc.part(true, "org.example.PlatformGLX/x86_64/1.4", C1), pc.part(false, "org.example.Platform.GL.card-1/x86_64/1.4", C1)]);
    assert_eq!(refs(&l), ["runtime/org.example.Platform.GL.card-1/x86_64/1.4", "runtime/org.example.PlatformGLX/x86_64/1.4"]);
    assert_eq!(l.go.iter().map(|p| p.user).collect::<Vec<_>>(), [false, true], "beside its own apps Flatpak looked itself");
    assert_eq!(l.kept.iter().map(|k| k.reason.as_str()).collect::<Vec<_>>(), ["org.example.Viewer may use it"; 2]);
    // One more installation of the system.
    pc.app("extra", "org.example.Far", "org.example.Base/x86_64/1");
    pc.runtime("extra", "org.example.Base/x86_64/1", "org.example.Base.GL");
    assert_eq!(pc.look(vec![pc.part(false, "org.example.Base.GL.card-1/x86_64/1.4", C1)]).kept[0].reason, "org.example.Far may use it");
}

#[test]
fn what_a_running_app_has_open_stays() {
    let pc = Pc::new();
    let info = format!("[Application]\nname=org.example.Gone\nruntime=runtime/org.example.Old/x86_64/40\n\n[Instance]\nruntime-extensions=org.example.Old.GL={C1};org.example.Old.Locale={C2}\napp-extensions=org.example.Gone.Codecs={C1}\n");
    put(pc.at("run/user/1000/.flatpak/77/info"), &info);
    fs::write(pc.at("run/user/1000/.flatpak/77/pid"), "4242").unwrap();
    let parts = || vec![pc.part(false, "org.example.Old/x86_64/40", C1), pc.part(false, "org.example.Old.GL/x86_64/40", C1), pc.part(false, "org.example.Old.GL/x86_64/39", C2), pc.part(false, "org.example.Old.Locale/x86_64/40", &format!("{C2}-en")), pc.part(false, "org.example.Gone.Codecs/x86_64/40", C1)];
    assert_eq!(pc.look(parts()).go.len(), 5, "its process is gone");
    fs::create_dir_all(pc.at("proc/4242")).unwrap();
    let l = pc.look(parts());
    assert_eq!(refs(&l), ["runtime/org.example.Old.GL/x86_64/39"], "another version of the same part is not open");
    assert!(l.kept.iter().all(|k| k.reason == "org.example.Gone is running and uses it"));
}

#[test]
fn a_graphics_part_stays_only_for_a_reason_that_is_true() {
    let pc = Pc::new();
    let gl = |v: &str| pc.part(false, &format!("org.freedesktop.Platform.GL.nvidia-{v}/x86_64/1.4"), C1);
    let video = || pc.part(false, "org.freedesktop.Platform.VAAPI.nvidia/x86_64/25.08", C1);
    let all = || vec![gl("595-71-05"), gl("620-85-02"), pc.part(false, "org.freedesktop.Platform.GL32.nvidia-620-85-02/x86_64/1.4", C1), gl("610-43-02"), video()];
    let gone = |l: &Look| l.go.iter().map(Part::name).collect::<Vec<_>>();
    let reason = |l: &Look, name: &str| l.kept.iter().find(|k| k.name == name).unwrap_or_else(|| panic!("{name} goes")).reason.clone();
    // The driver is off: Flatpak calls everything of it unused.
    let l = pc.look(all());
    assert_eq!(gone(&l), ["NVIDIA graphics driver 595.71.05", "NVIDIA graphics driver 610.43.02"]);
    assert!(reason(&l, "NVIDIA graphics driver 620.85.02").contains("not running right now"));
    assert!(reason(&l, "org.freedesktop.Platform.VAAPI.nvidia 25.08").contains("not running right now"));
    // The driver that runs, and no app that could use its part: Flatpak is right, and nothing is "newer".
    put(pc.at("sys/module/nvidia/version"), "610.43.02\n");
    let l = pc.look(all());
    assert_eq!(gone(&l), ["NVIDIA graphics driver 595.71.05", "NVIDIA graphics driver 610.43.02", "org.freedesktop.Platform.VAAPI.nvidia 25.08"]);
    // A newer one: a restart may be due, or the PC went back to an older driver. Lunaris does not know which.
    let r = reason(&l, "NVIDIA graphics driver 620.85.02");
    assert_eq!(r, "It is for a newer graphics driver than the one that runs now. That driver may only be waiting for a restart");
    fs::write(pc.at("sys/module/nvidia/version"), "630.10\n").unwrap();
    assert_eq!(gone(&pc.look(all())).len(), 5);
    // With an app that could use it, the part for the driver that runs stays.
    fs::write(pc.at("sys/module/nvidia/version"), "610.43.02\n").unwrap();
    pc.app("sys", "org.example.Game", "org.freedesktop.Platform/x86_64/25.08");
    pc.runtime("sys", "org.freedesktop.Platform/x86_64/25.08", "org.freedesktop.Platform.GL");
    let l = pc.look(all());
    assert_eq!(reason(&l, "NVIDIA graphics driver 610.43.02"), "It is for the graphics driver that runs now, and org.example.Game may use it");
    assert_eq!(gone(&l), ["NVIDIA graphics driver 595.71.05", "org.freedesktop.Platform.VAAPI.nvidia 25.08"]);
}

#[test]
fn flatpak_at_work_is_noticed() {
    let pc = Pc::new();
    let old = || vec![pc.part(false, "org.example.Old/x86_64/40", C1)];
    let cmd = |pid: u32, words: &str| put(pc.at(&format!("proc/{pid}/cmdline")), &words.replace(' ', "\0"));
    cmd(10, "/usr/bin/flatpak run org.example.Viewer");
    cmd(11, "flatpak list --app");
    cmd(12, "/usr/bin/example update");
    assert!(!pc.look(old()).busy);
    cmd(13, "/usr/bin/flatpak --system update -y");
    assert!(pc.look(old()).busy);
    fs::remove_dir_all(pc.at("proc/13")).unwrap();
    cmd(14, "revokefs-fuse --socket=3 /x /y");
    assert!(pc.look(old()).busy);
    fs::remove_dir_all(pc.at("proc/14")).unwrap();
    // A lock file alone is left over; one that somebody holds is not.
    use std::os::unix::fs::MetadataExt;
    put(pc.at("sys/lock"), "");
    assert!(!pc.look(old()).busy);
    let ino = fs::metadata(pc.at("sys/lock")).unwrap().ino();
    put(pc.at("proc/locks"), &format!("1: POSIX  ADVISORY  WRITE 10 00:1f:1 0 EOF\n2: FLOCK  ADVISORY  WRITE 13 00:2a:{ino} 0 EOF\n"));
    assert!(pc.look(old()).busy);
}

#[test]
fn other_people_on_this_pc_are_mentioned_only_when_there_are_some() {
    let pc = Pc::new();
    let look = |user: bool| pc.look(vec![pc.part(user, "org.example.Old/x86_64/40", C1)]).others;
    put(pc.at("etc/passwd"), "root:x:0:0::/root:/bin/bash\nmaren:x:1000:1000::/home/maren:/bin/bash\nold:x:1001:1001::/home/old:/usr/bin/nologin\nlena:x:1002:1002::/home/lena:/bin/bash\n");
    assert!(!look(false), "without a home folder there are no apps");
    fs::create_dir_all(pc.at("home/lena")).unwrap();
    assert!(!look(false));
    fs::create_dir_all(pc.at("home/lena/.local/share/flatpak/app")).unwrap();
    assert!(look(false));
    assert!(!look(true), "the owner's own parts are nobody else's");
}

#[test]
fn names_to_read() {
    let n = |r: &str, t: Option<&str>, v: Option<&str>| part(false, r, t, v, 0, Path::new("/x")).name();
    assert_eq!(n("runtime/org.freedesktop.Platform.GL.nvidia-595-71-05/x86_64/1.4", None, None), "NVIDIA graphics driver 595.71.05");
    assert_eq!(n("runtime/org.freedesktop.Platform.GL32.nvidia-595-71-05/x86_64/1.4", None, None), "NVIDIA graphics driver 595.71.05 (32-bit)");
    assert_eq!(n("runtime/org.gnome.Platform.Locale/x86_64/50", None, None), "Languages for org.gnome.Platform 50");
    assert_eq!(n("runtime/org.gnome.Platform/x86_64/50", Some("GNOME Application Platform version 50"), None), "GNOME Application Platform version 50");
    assert_eq!(n("runtime/org.freedesktop.Platform.GL.default/x86_64/25.08", Some("Mesa"), Some("26.0.8")), "Mesa 26.0.8");
    assert_eq!(n("runtime/org.example.Codecs/x86_64/2", None, None), "org.example.Codecs 2");
    assert_eq!(part(false, "runtime/org.example.Codecs/x86_64/2", None, None, 0, Path::new("/x")).technical(), "org.example.Codecs 2 (x86_64)");
}

#[test]
fn the_command_names_exactly_the_parts_and_nothing_wider() {
    let p = |user, r: &str| part(user, r, None, None, 0, Path::new("/x"));
    let all = [p(false, "runtime/org.example.Old/x86_64/40"), p(true, "runtime/org.example.Own/x86_64/1"), p(false, "runtime/org.example.Old.GL/x86_64/1.4"), p(false, "--unused")];
    let a = uninstall_argvs(&all);
    assert_eq!(a.iter().map(|v| v.join(" ")).collect::<Vec<_>>(), [
        "flatpak uninstall --system --noninteractive -y --no-related -- runtime/org.example.Old/x86_64/40 runtime/org.example.Old.GL/x86_64/1.4",
        "flatpak uninstall --user --noninteractive -y --no-related -- runtime/org.example.Own/x86_64/1",
    ]);
    assert!(!a.iter().flatten().any(|w| ["--unused", "--delete-data", "--force-remove", "--all"].contains(&w.as_str())));
    assert!(uninstall_argvs(&[]).is_empty());
}

#[test]
fn what_comes_back_counts_a_shared_file_only_when_nobody_has_it_any_more() {
    let d = tempfile::tempdir().unwrap();
    let at = |p: &str| d.path().join(p);
    for f in ["store", "a/files/sub", "b/files", "stays"] {
        fs::create_dir_all(at(f)).unwrap();
    }
    let add = |name: &str, kb: usize, places: &[&str]| {
        fs::write(at("store").join(name), vec![7u8; kb * 1024]).unwrap();
        for p in places {
            fs::hard_link(at("store").join(name), at(p).join(name)).unwrap();
        }
    };
    add("only-a", 64, &["a/files/sub"]);
    add("both", 32, &["a/files", "b/files"]);
    add("with-one-that-stays", 128, &["a/files", "stays"]);
    let f = Files::of(&[part(false, "runtime/org.example.A/x86_64/1", None, None, 0, &at("a")), part(false, "runtime/org.example.B/x86_64/1", None, None, 0, &at("b"))]);
    assert_eq!(f.freed(&[0]), 64 * 1024);
    assert_eq!(f.freed(&[0, 1]), 96 * 1024);
    assert_eq!(f.freed(&[1]), 0);
    assert_eq!(f.freed(&[]), 0);
}

/// Reads this PC's own list twice (the library, and the whole look); removes nothing.
#[test]
#[ignore]
fn on_this_computer() {
    let f = library::ask().unwrap();
    println!("library {} places {}", f.library, f.places.len());
    for p in &f.parts {
        println!("{:>12} {} | {} | {}", p.size, p.reference, p.name(), p.dir.is_dir());
    }
    let t = std::time::Instant::now();
    let r = answers(&f);
    if let Listing::Parts(l) = read(&r, Path::new("/"), unsafe { libc::getuid() }) {
        println!("go {} kept {:?} busy {} others {} in {:?}", l.go.len(), l.kept, l.busy, l.others, t.elapsed());
        let all: Vec<usize> = (0..l.go.len()).collect();
        println!("sizes {} would free {}", l.go.iter().map(|p| p.size).sum::<u64>(), Files::of(&l.go).freed(&all));
    }
}
