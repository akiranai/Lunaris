//! "Flatpak parts no app uses": runtimes, languages and graphics parts that Flatpak itself lists as unused. The list
//! is Flatpak's (`library`); what is added here is only caution. Flatpak looks at the apps of one installation, or of
//! the system's and the owner's, but not at every app that may run on a part, and it removes an add-on part without
//! asking whether an app has it open. So whatever an app elsewhere or a running app may need is kept back, and nothing
//! is touched while Flatpak itself is at work.

mod library;

use crate::clean::Kept;
use crate::runner::Runner;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Starts Lunaris only to print the list. Not for people: the window calls it for itself.
pub const FLAG: &str = "--flatpak-parts";
const LIMIT: Duration = Duration::from_secs(20);
/// The most parts one removal carries.
const MOST: usize = 200;
const SMALL_FILE: u64 = 256 * 1024;

/// A folder Flatpak installs into.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub user: bool,
    /// The one that `--system` or `--user` means.
    pub main: bool,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub user: bool,
    /// `runtime/org.example.Platform/x86_64/50`, as Flatpak writes it.
    pub reference: String,
    pub title: Option<String>,
    pub version: Option<String>,
    /// Its files; some of them may be shared with parts that stay.
    pub size: u64,
    /// The folder its files are in.
    pub dir: PathBuf,
}

/// What the process with the library prints.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Found {
    /// False: no Flatpak here, or one without this list.
    pub library: bool,
    pub places: Vec<Place>,
    pub parts: Vec<Part>,
}

/// `lunaris --flatpak-parts`: the exit code.
pub fn print() -> i32 {
    match library::ask().map(|f| serde_json::to_string(&f)) {
        Ok(Ok(text)) => {
            println!("{text}");
            0
        }
        Ok(Err(e)) => {
            eprintln!("{e}");
            1
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

pub enum Listing {
    /// No Flatpak on this PC.
    Absent,
    Unread(String),
    Parts(Look),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    /// The biggest first.
    pub go: Vec<Part>,
    pub kept: Vec<Kept>,
    /// Flatpak is installing, updating or removing something.
    pub busy: bool,
    /// Other people's own apps on this PC cannot be looked at.
    pub others: bool,
}

const UNREAD: &str = "Lunaris could not read the list of unused Flatpak parts.";
pub const BUSY: &str = "Flatpak is installing, updating or removing something right now. Try again when it is done.";
const APPS_UNREAD: &str = "Lunaris could not read what one of your Flatpak apps needs, so it removes no parts.";

impl Part {
    /// `org.example.Platform`, `x86_64`, `50`.
    fn split(&self) -> Option<(&str, &str, &str)> {
        let mut it = self.reference.strip_prefix("runtime/")?.split('/');
        match (it.next(), it.next(), it.next(), it.next()) {
            (Some(id), Some(arch), Some(branch), None) => Some((id, arch, branch)),
            _ => None,
        }
    }

    /// What stands for it in the window: the same part can be there for everyone and for the owner alone.
    pub fn reference_key(&self) -> String {
        format!("{}:{}", if self.user { "user" } else { "system" }, self.reference)
    }

    /// Only a runtime or an add-on with a plain name: never an app, whatever the list says.
    fn valid(&self) -> bool {
        self.reference.strip_prefix("runtime/").is_some_and(|r| self.split().is_some() && crate::apps::remove::valid_flatpak_ref(r))
    }

    /// A name to read, with the version.
    pub fn name(&self) -> String {
        let Some((id, _, branch)) = self.split() else { return self.reference.clone() };
        let clean = |s: &Option<String>| s.as_deref().map(|s| crate::apps::clean_text(s, 80)).filter(|s| !s.is_empty());
        for (start, bits) in [("org.freedesktop.Platform.GL.nvidia-", ""), ("org.freedesktop.Platform.GL32.nvidia-", " (32-bit)")] {
            if let Some(v) = id.strip_prefix(start) {
                return format!("NVIDIA graphics driver {}{bits}", v.replace('-', "."));
            }
        }
        if let (Some(of), None) = (id.strip_suffix(".Locale"), clean(&self.title)) {
            return format!("Languages for {of} {branch}");
        }
        let name = clean(&self.title).unwrap_or_else(|| id.to_string());
        match clean(&self.version) {
            Some(v) if !name.contains(&v) => format!("{name} {v}"),
            None if clean(&self.title).is_none() => format!("{name} {branch}"),
            _ => name,
        }
    }

    /// What Flatpak calls it, for the small print under the name.
    pub fn technical(&self) -> String {
        self.split().map_or_else(|| self.reference.clone(), |(id, arch, branch)| format!("{id} {branch} ({arch})"))
    }
}

/// An installed app: what it runs on, and which add-ons it or its runtime can take.
struct App {
    user: bool,
    main: bool,
    id: String,
    runtime: String,
    points: HashSet<String>,
}

impl App {
    /// Whether it or its runtime has a place for this add-on.
    fn may_use(&self, id: &str) -> bool {
        self.points.iter().any(|p| id == p || id.strip_prefix(p.as_str()).is_some_and(|r| r.starts_with('.')))
    }
}

fn small(p: &Path) -> Option<String> {
    use std::io::Read;
    let mut s = String::new();
    std::fs::File::open(p).ok()?.take(SMALL_FILE).read_to_string(&mut s).ok()?;
    Some(s)
}

/// `key=` in `[section]`.
fn value<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut here = false;
    text.lines().map(str::trim).find_map(|l| {
        if let Some(s) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            here = s == section;
            return None;
        }
        l.split_once('=').filter(|(k, _)| here && k.trim() == key).map(|(_, v)| v.trim())
    })
}

fn points(text: &str) -> impl Iterator<Item = String> + '_ {
    text.lines().filter_map(|l| l.trim().strip_prefix("[Extension ")?.strip_suffix(']')).map(|s| s.split('@').next().unwrap_or(s).to_string())
}

fn folders(p: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(p).map_or(vec![], |d| d.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
}

/// Every installed app of these places. None when what one of them needs could not be read.
fn apps(places: &[Place]) -> Option<Vec<App>> {
    let mut out = vec![];
    for place in places {
        let at = place.path.join("app");
        if !at.try_exists().ok()? {
            continue;
        }
        std::fs::read_dir(&at).ok()?;
        for id in folders(&at) {
            // `current` is a link to the version that is started by default, which is there under its own name too.
            for version in folders(&id).iter().filter(|a| !a.is_symlink()).flat_map(|arch| folders(arch)) {
                if std::fs::symlink_metadata(version.join("active")).is_err() {
                    continue;
                }
                let text = small(&version.join("active/metadata"))?;
                let runtime = value(&text, "Application", "runtime")?.to_string();
                let mut points: HashSet<String> = points(&text).collect();
                points.extend(places.iter().filter_map(|p| small(&p.path.join("runtime").join(&runtime).join("active/metadata"))).flat_map(|t| self::points(&t).collect::<Vec<_>>()));
                out.push(App { user: place.user, main: place.main, id: id.file_name()?.to_string_lossy().into_owned(), runtime, points });
            }
        }
    }
    Some(out)
}

/// What the apps that run now have open: runtimes by their reference, and parts by `(id, commit)`.
#[derive(Default)]
struct Open(Vec<(String, String, String)>);

/// `root` is `/`. An app that ended without tidying up (its process is gone) does not count.
fn open_now(root: &Path, uid: u32) -> Open {
    let mut open = Open::default();
    for d in folders(&root.join(format!("run/user/{uid}/.flatpak"))) {
        let Some(text) = small(&d.join("info")) else { continue };
        if small(&d.join("pid")).and_then(|p| p.trim().parse::<u32>().ok()).is_some_and(|p| !root.join(format!("proc/{p}")).exists()) {
            continue;
        }
        let app = value(&text, "Application", "name").or(value(&text, "Runtime", "name")).unwrap_or("A Flatpak app").to_string();
        let get = |k| value(&text, "Instance", k).unwrap_or_default().to_string();
        let runtime = value(&text, "Application", "runtime").or(value(&text, "Runtime", "runtime")).unwrap_or_default();
        open.0.push((app.clone(), runtime.trim_start_matches("runtime/").to_string(), String::new()));
        for one in [get("runtime-extensions"), get("app-extensions")].join(";").split(';') {
            if let Some((id, commit)) = one.split_once('=') {
                open.0.push((app.clone(), id.to_string(), commit.to_string()));
            }
        }
    }
    open
}

impl Open {
    fn by(&self, part: &Part) -> Option<&str> {
        let (id, ..) = part.split()?;
        let whole = part.reference.strip_prefix("runtime/")?;
        let folder = part.dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.0.iter().find(|(_, what, commit)| what == whole || (what == id && (commit.len() < 8 || folder.starts_with(commit.as_str())))).map(|x| x.0.as_str())
    }
}

/// Why a part stays all the same.
fn needed(part: &Part, apps: &[App], open: &Open) -> Option<String> {
    let whole = part.reference.strip_prefix("runtime/")?;
    let (id, ..) = part.split()?;
    if let Some(app) = open.by(part) {
        return Some(format!("{app} is running and uses it"));
    }
    if let Some(a) = apps.iter().find(|a| a.runtime == whole) {
        return Some(format!("{} runs on it", a.id));
    }
    // Flatpak looked at the apps beside the part, and for the system's parts at the owner's own apps. The others may
    // take a part from here too, and which one is only decided when they start.
    let seen = |a: &App| if part.user { a.user } else { a.user || a.main };
    apps.iter().find(|a| !seen(a) && a.may_use(id)).map(|a| format!("{} may use it", a.id))
}

/// The version of an NVIDIA graphics part ("595-71-05").
fn nvidia(part: &Part) -> Option<Vec<u32>> {
    let v = part.split()?.0.strip_prefix("org.freedesktop.Platform.GL")?.trim_start_matches("32").strip_prefix(".nvidia-")?;
    numbers(v, '-')
}

fn numbers(v: &str, between: char) -> Option<Vec<u32>> {
    v.trim().split(between).map(|n| n.parse().ok()).collect()
}

/// Flatpak calls every NVIDIA part unused that is not for the driver that is loaded at this moment. After an update of
/// the driver and before the restart that is the wrong one, and with the driver switched off it is all of them, the
/// part for playing video included. The part of the driver that runs is only unused when no app is there to use it.
fn for_later(part: &Part, all: &[Part], apps: &[App], loaded: Option<&Vec<u32>>) -> Option<String> {
    let (id, ..) = part.split()?;
    if loaded.is_none() && id == "org.freedesktop.Platform.VAAPI.nvidia" {
        return Some("It belongs to the NVIDIA driver, which is not running right now".into());
    }
    let v = nvidia(part)?;
    match loaded {
        Some(l) if v > *l => Some("It is for a newer graphics driver than the one that runs now. That driver may only be waiting for a restart".into()),
        Some(l) if v == *l => apps.iter().find(|a| a.may_use(id)).map(|a| format!("It is for the graphics driver that runs now, and {} may use it", a.id)),
        Some(_) => None,
        None => (all.iter().filter_map(nvidia).max() == Some(v)).then(|| "The NVIDIA driver is not running right now, so its newest part stays".into()),
    }
}

/// Whether Flatpak is changing something: its own command, the helper that brings a download in, or a lock that is
/// held (a software centre uses the library, not the command).
fn busy(root: &Path, places: &[Place]) -> bool {
    use std::os::unix::fs::MetadataExt;
    const CHANGES: [&str; 7] = ["install", "update", "upgrade", "uninstall", "remove", "repair", "preinstall"];
    let base = |s: &str| s.rsplit('/').next().unwrap_or("").to_string();
    let at_work = folders(&root.join("proc")).iter().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().bytes().all(|b| b.is_ascii_digit()))).any(|p| {
        let line = std::fs::read(p.join("cmdline")).unwrap_or_default();
        let words: Vec<String> = line.split(|b| *b == 0).map(|w| String::from_utf8_lossy(w).into_owned()).collect();
        match base(&words[0]).as_str() {
            "revokefs-fuse" => true,
            "flatpak" => words[1..].iter().find(|w| !w.starts_with('-')).is_some_and(|w| CHANGES.contains(&w.as_str())),
            _ => false,
        }
    });
    let locks = std::fs::read_to_string(root.join("proc/locks")).unwrap_or_default();
    let held: HashSet<&str> = locks.lines().filter_map(|l| l.split_whitespace().find(|w| w.matches(':').count() == 2)?.rsplit(':').next()).collect();
    let locked = |p: &Path| std::fs::metadata(p).is_ok_and(|m| held.contains(m.ino().to_string().as_str()));
    at_work || places.iter().any(|p| locked(&p.path.join("lock")) || locked(&p.path.join("repo-lock")))
}

/// Whether somebody else on this PC has apps of their own, or may have (their folder cannot be looked into).
fn others(root: &Path, uid: u32) -> bool {
    let passwd = std::fs::read_to_string(root.join("etc/passwd")).unwrap_or_default();
    passwd.lines().any(|l| {
        let f: Vec<&str> = l.split(':').collect();
        let (Some(id), Some(home)) = (f.get(2).and_then(|i| i.parse::<u32>().ok()), f.get(5)) else { return false };
        let shell = f.get(6).map_or("", |s| s.trim().rsplit('/').next().unwrap_or(""));
        let home = root.join(home.trim_start_matches('/'));
        (1000..=59_999).contains(&id) && id != uid && !["nologin", "false"].contains(&shell) && home.is_dir() && home.join(".local/share/flatpak/app").try_exists().unwrap_or(true)
    })
}

/// The list, read now. `root` is `/`, `uid` the owner.
pub fn read(runner: &dyn Runner, root: &Path, uid: u32) -> Listing {
    let argv = ["/proc/self/exe", FLAG].map(String::from);
    let found: Found = match runner.run_c_timeout(&argv, LIMIT) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Listing::Absent,
        Ok(o) if o.status == 0 => match serde_json::from_slice(&o.stdout) {
            Ok(f) => f,
            Err(_) => return Listing::Unread(UNREAD.into()),
        },
        _ => return Listing::Unread(UNREAD.into()),
    };
    if !found.library {
        return Listing::Absent;
    }
    let mut look = Look { busy: busy(root, &found.places), ..Default::default() };
    let mut parts: Vec<Part> = found.parts.into_iter().filter(Part::valid).collect();
    if parts.is_empty() {
        return Listing::Parts(look);
    }
    let Some(apps) = apps(&found.places) else { return Listing::Unread(APPS_UNREAD.into()) };
    let open = open_now(root, uid);
    let driver = small(&root.join("sys/module/nvidia/version")).and_then(|v| numbers(&v, '.'));
    parts.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.reference.cmp(&b.reference)));
    for p in parts.clone() {
        match needed(&p, &apps, &open).or_else(|| for_later(&p, &parts, &apps, driver.as_ref())) {
            Some(reason) => look.kept.push(Kept { name: p.name(), reason }),
            None if look.go.len() < MOST => look.go.push(p),
            None => {}
        }
    }
    look.others = look.go.iter().any(|p| !p.user) && others(root, uid);
    Listing::Parts(look)
}

/// Removes exactly these: no list of its own, no related parts, no data, nothing forced. One command for the system's
/// and one for the owner's. `--noninteractive` also means that Flatpak asks for no password: it may, or it says no.
pub fn uninstall_argvs(parts: &[Part]) -> Vec<Vec<String>> {
    let one = |user: bool| {
        let refs: Vec<String> = parts.iter().filter(|p| p.user == user && p.valid()).map(|p| p.reference.clone()).collect();
        (!refs.is_empty()).then(|| ["flatpak", "uninstall", if user { "--user" } else { "--system" }, "--noninteractive", "-y", "--no-related", "--"].iter().map(|s| s.to_string()).chain(refs).collect())
    };
    [false, true].into_iter().filter_map(one).collect()
}

/// The files of the parts, to know afterwards how much came back. Flatpak keeps every file once and links to it, so a
/// file is only gone when no other part has it.
pub struct Files(HashMap<(u64, u64), OneFile>);

/// How many names a file has, its size on the drive, and how many of the names are in which part.
type OneFile = (u64, u64, HashMap<usize, u64>);

impl Files {
    pub fn of(parts: &[Part]) -> Files {
        use std::os::unix::fs::MetadataExt;
        let mut all: HashMap<(u64, u64), OneFile> = HashMap::new();
        for (i, p) in parts.iter().enumerate() {
            let mut left = vec![p.dir.clone()];
            while let Some(d) = left.pop() {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    let Ok(m) = std::fs::symlink_metadata(e.path()) else { continue };
                    if m.is_dir() {
                        left.push(e.path());
                    } else if m.is_file() {
                        *all.entry((m.dev(), m.ino())).or_insert_with(|| (m.nlink(), m.blocks() * 512, HashMap::new())).2.entry(i).or_default() += 1;
                    }
                }
            }
        }
        Files(all)
    }

    /// What is free once the parts with these places in the list are gone. One link more than theirs is Flatpak's store.
    pub fn freed(&self, gone: &[usize]) -> u64 {
        self.0.values().filter(|(links, _, by)| *links <= gone.iter().filter_map(|i| by.get(i)).sum::<u64>() + 1 && gone.iter().any(|i| by.contains_key(i))).fold(0u64, |a, f| a.saturating_add(f.1))
    }
}

#[cfg(test)]
pub(crate) mod tests;
