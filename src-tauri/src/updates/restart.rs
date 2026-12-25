//! "Restart to finish the update": a running part is older than the installed one. Only cheap files are read (the
//! kernel's release and folder, the loaded graphics driver, the package database and log); no command is run.
//! Where something cannot be read, nothing is said about it.

use super::pacmanlog;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What still waits for a restart.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Need {
    /// The parts in plain words, the kernel and the graphics driver first.
    pub parts: Vec<&'static str>,
    pub kernel_gone: bool,
    pub driver_differs: bool,
}

impl Need {
    /// At most three names, then "and N more".
    pub fn text(&self) -> String {
        let p = &self.parts;
        let list = match p.len() {
            0 => String::new(),
            1 => p[0].to_string(),
            2 => format!("{} and {}", p[0], p[1]),
            3 => format!("{}, {} and {}", p[0], p[1], p[2]),
            n => format!("{}, {}, {} and {} more", p[0], p[1], p[2], n - 3),
        };
        format!("Restart the PC to finish the update of {list}.")
    }

    /// What may not work until then.
    pub fn until_then(&self) -> &'static str {
        match (self.driver_differs, self.kernel_gone) {
            (true, true) => "Until then, new games and programs that use the graphics card may fail to start, and newly plugged-in devices and some drives may not work.",
            (true, false) => "Until then, new games and programs that use the graphics card may fail to start.",
            (false, true) => "Until then, newly plugged-in devices and some drives may not work.",
            (false, false) => "Until then, the older versions stay in use.",
        }
    }

    /// 2: something may already not work.
    pub fn severity(&self) -> u8 {
        if self.kernel_gone || self.driver_differs { 2 } else { 1 }
    }
}

/// One line of the package log about one package: its version before and after.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub name: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

/// What the log says happened since the PC started. A line stamped before the start throws away what was
/// collected so far: the log is written in order, so a clock that ran ahead before the last restart cannot
/// pass old lines off as new. Lines from the future are not believed either.
pub fn events_since(text: &str, boot_s: i64, now_s: i64) -> Vec<Event> {
    let mut out = Vec::new();
    for line in text.lines() {
        let Some((stamp, rest)) = line.strip_prefix('[').and_then(|l| l.split_once("] [")) else { continue };
        let Some(t) = pacmanlog::parse_stamp(stamp) else { continue };
        if t <= boot_s {
            out.clear();
            continue;
        }
        let Some(msg) = rest.strip_prefix("ALPM] ").filter(|_| t <= now_s + 300) else { continue };
        let Some((verb, rest)) = msg.split_once(' ') else { continue };
        let Some((name, versions)) = rest.split_once(" (") else { continue };
        let Some(v) = versions.strip_suffix(')') else { continue };
        let (old, new) = match (verb, v.split_once(" -> ")) {
            ("upgraded" | "downgraded", Some((a, b))) => (Some(a), Some(b)),
            ("installed", None) => (None, Some(v)),
            ("removed", None) => (Some(v), None),
            // "reinstalled" at the same version changes nothing.
            _ => continue,
        };
        out.push(Event { name: name.to_string(), old: old.map(String::from), new: new.map(String::from) });
    }
    out
}

/// Everything the decision looks at.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// The running kernel's own files are no longer there (other kernels' are).
    pub kernel_gone: bool,
    /// The package the running kernel came from.
    pub kernel_package: Option<String>,
    /// The loaded NVIDIA driver's version, and the versions installed for programs to use.
    pub driver_loaded: Option<String>,
    pub driver_installed: Vec<String>,
    /// The installed packages (None: no package database).
    pub installed: Option<HashMap<String, String>>,
    /// The log since the start of the PC (None: no log, or the start is not known).
    pub events: Option<Vec<Event>>,
    pub cpu_vendor: Option<&'static str>,
    pub encrypted: bool,
}

/// The packages whose version differs from the one at the start of the PC. A package that was only installed
/// again, or changed and put back, is not among them; neither is one that was not there at the start.
fn changed(f: &Facts) -> BTreeMap<&str, bool> {
    let mut first: BTreeMap<&str, (&Option<String>, &Option<String>)> = BTreeMap::new();
    for e in f.events.iter().flatten() {
        first.entry(&e.name).and_modify(|v| v.1 = &e.new).or_insert((&e.old, &e.new));
    }
    first
        .into_iter()
        .filter_map(|(name, (at_boot, last))| {
            let at_boot = at_boot.as_ref()?;
            let now = match &f.installed {
                Some(i) => i.get(name),
                None => last.as_ref(),
            };
            (now != Some(at_boot)).then_some((name, now.is_some()))
        })
        .collect()
}

/// Core parts besides the kernel and the graphics driver, in the order they are named.
fn core_part(name: &str, f: &Facts) -> Option<(u8, &'static str)> {
    Some(match name {
        "amd-ucode" if f.cpu_vendor != Some("intel") => (2, "the processor's own code (microcode)"),
        "intel-ucode" if f.cpu_vendor != Some("amd") => (2, "the processor's own code (microcode)"),
        "linux-firmware-whence" => return None,
        n if n == "linux-firmware" || n.starts_with("linux-firmware-") => (3, "the device firmware"),
        "systemd" | "systemd-libs" => (4, "systemd"),
        "dbus" | "dbus-broker" => (5, "D-Bus"),
        "glibc" => (6, "the basic system library"),
        "mesa" => (7, "the graphics library (Mesa)"),
        "wayland" => (8, "Wayland"),
        "cryptsetup" if f.encrypted => (9, "disk encryption"),
        _ => return None,
    })
}

fn kernel_package_name(n: &str) -> bool {
    n == "linux" || (n.starts_with("linux-") && !n.starts_with("linux-firmware") && !n.starts_with("linux-api"))
}

pub fn decide(f: &Facts) -> Option<Need> {
    let changed = changed(f);
    let mut parts: BTreeMap<u8, &'static str> = BTreeMap::new();
    // With a log, missing files or another driver count only when a package changed since the start: otherwise
    // the PC started this way and another restart would not help.
    let since = |want: &dyn Fn(&str) -> bool| f.events.as_ref().is_none_or(|_| changed.keys().any(|n| want(n)));
    let kernel_gone = f.kernel_gone && since(&kernel_package_name);
    let driver_differs = f.driver_loaded.as_ref().is_some_and(|l| !f.driver_installed.is_empty() && !f.driver_installed.contains(l)) && since(&|n| n.contains("nvidia"));
    if kernel_gone || f.kernel_package.as_deref().is_some_and(|k| changed.get(k) == Some(&true)) {
        parts.insert(0, "the kernel");
    }
    if driver_differs {
        parts.insert(1, "the graphics driver");
    }
    for (name, still_here) in &changed {
        if let Some((order, word)) = core_part(name, f).filter(|_| *still_here) {
            parts.insert(order, word);
        }
    }
    (!parts.is_empty()).then(|| Need { parts: parts.into_values().collect(), kernel_gone, driver_differs })
}

// ---- reading the facts ----

/// The part before the package's own release number, without an epoch: `1:620.85.02-2` is `620.85.02`.
fn upstream(version: &str) -> &str {
    let v = version.split_once(':').map_or(version, |x| x.1);
    v.rsplit_once('-').map_or(v, |x| x.0)
}

fn first_word(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()?.split_whitespace().next().map(String::from)
}

/// Looks at the running system under `root` (`/`; a made-up one in tests).
pub struct RestartWatch {
    root: PathBuf,
    /// The log's and database's part of the facts, read again only when the log changed.
    cache: Mutex<Option<Cached>>,
}

type Cached = ((Option<(u64, i64)>, i64), Option<Vec<Event>>, Option<HashMap<String, String>>);

impl RestartWatch {
    pub fn new(root: PathBuf) -> RestartWatch {
        RestartWatch { root, cache: Mutex::new(None) }
    }

    fn at(&self, p: &str) -> PathBuf {
        self.root.join(p)
    }

    fn boot_s(&self, now_s: i64) -> Option<i64> {
        let text = std::fs::read_to_string(self.at("proc/stat")).ok()?;
        let b: i64 = text.lines().find_map(|l| l.strip_prefix("btime "))?.trim().parse().ok()?;
        (b > 1_000_000_000 && b <= now_s).then_some(b)
    }

    /// Whether the running kernel's folder is gone while other kernels' folders are there. A system that keeps
    /// no such folders, or a kernel that loads no modules, is left alone.
    fn kernel_gone(&self, release: &str) -> bool {
        let dirs = ["usr/lib/modules", "lib/modules"].map(|d| self.at(d));
        // A folder left over with only other things in it (a hand-built or DKMS module) is not the kernel's.
        let has_kernel = |d: PathBuf| d.join("modules.order").exists() || d.join("kernel").is_dir();
        if dirs.iter().any(|d| has_kernel(d.join(release))) {
            return false;
        }
        let others = dirs.iter().any(|d| std::fs::read_dir(d).is_ok_and(|r| r.flatten().any(|e| has_kernel(e.path()))));
        others && std::fs::read_to_string(self.at("proc/modules")).is_ok_and(|m| !m.trim().is_empty())
    }

    fn driver_libs(&self) -> Vec<String> {
        let mut out = Vec::new();
        for d in ["usr/lib", "usr/lib64", "usr/lib/x86_64-linux-gnu"] {
            for e in std::fs::read_dir(self.at(d)).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if let Some(v) = name.strip_prefix("libnvidia-ml.so.").filter(|v| v.contains('.')) {
                    out.push(v.to_string());
                }
            }
        }
        out
    }

    pub fn facts(&self, now_s: i64) -> Facts {
        let release = first_word(&self.at("proc/sys/kernel/osrelease"));
        let boot = self.boot_s(now_s);
        let log = self.at("var/log/pacman.log");
        let key = (pacmanlog::stamp_of(&log), boot.unwrap_or(0));
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if cache.as_ref().is_none_or(|c| c.0 != key) {
            let events = boot.and_then(|b| pacmanlog::read_tail(&log, pacmanlog::TAIL_BYTES).map(|t| events_since(&t, b, now_s)));
            *cache = Some((key, events, super::installed_versions(&self.at("var/lib/pacman/local"))));
        }
        let (events, installed) = cache.as_ref().map(|c| (c.1.clone(), c.2.clone())).unwrap_or_default();
        drop(cache);
        let driver_loaded = first_word(&self.at("sys/module/nvidia/version"));
        let mut driver_installed: Vec<String> = installed.iter().flatten().filter(|(n, _)| n.starts_with("nvidia") && n.ends_with("-utils")).map(|(_, v)| upstream(v).to_string()).collect();
        if driver_installed.is_empty() && driver_loaded.is_some() {
            driver_installed = self.driver_libs();
        }
        let cpu = std::fs::read_to_string(self.at("proc/cpuinfo")).unwrap_or_default();
        let cpu_vendor = if cpu.contains("AuthenticAMD") { Some("amd") } else if cpu.contains("GenuineIntel") { Some("intel") } else { None };
        let encrypted = std::fs::read_dir(self.at("sys/block")).into_iter().flatten().flatten().any(|e| first_word(&e.path().join("dm/uuid")).is_some_and(|u| u.starts_with("CRYPT-")));
        Facts {
            kernel_gone: release.as_deref().is_some_and(|r| self.kernel_gone(r)),
            kernel_package: release.as_deref().and_then(|r| first_word(&self.at("usr/lib/modules").join(r).join("pkgbase"))),
            driver_loaded,
            driver_installed,
            installed,
            events,
            cpu_vendor,
            encrypted,
        }
    }

    pub fn need(&self, now_s: i64) -> Option<Need> {
        decide(&self.facts(now_s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOT: i64 = 1_800_000_000;
    const NOW: i64 = BOOT + 90_000;
    const REL: &str = "7.4.0-1-example";

    fn stamp(t: i64) -> String {
        // UTC, from seconds since 1970.
        let (d, s) = (t.div_euclid(86_400), t.rem_euclid(86_400));
        let mut y = 1970;
        while pacmanlog::days_from_civil(y + 1, 1, 1) <= d {
            y += 1;
        }
        let mut m = 1;
        while m < 12 && pacmanlog::days_from_civil(y, m + 1, 1) <= d {
            m += 1;
        }
        format!("{y:04}-{m:02}-{:02}T{:02}:{:02}:{:02}+0000", d - pacmanlog::days_from_civil(y, m, 1) + 1, s / 3600, s / 60 % 60, s % 60)
    }

    struct Pc(tempfile::TempDir);

    impl Pc {
        /// A made-up PC with kernel, NVIDIA driver and a few packages, nothing changed since it started.
        fn new() -> Pc {
            let pc = Pc(tempfile::tempdir().unwrap());
            pc.write("proc/stat", &format!("cpu 1 2 3\nbtime {BOOT}\n"));
            pc.write("proc/sys/kernel/osrelease", &format!("{REL}\n"));
            pc.write("proc/modules", "snd 1 0\n");
            pc.write("proc/cpuinfo", "vendor_id : AuthenticAMD\n");
            pc.write(&format!("usr/lib/modules/{REL}/pkgbase"), "linux-example\n");
            pc.write(&format!("usr/lib/modules/{REL}/modules.order"), "");
            pc.write("sys/module/nvidia/version", "620.10.01\n");
            for p in ["linux-example-7.4.0-1", "nvidia-utils-620.10.01-2", "systemd-262-1", "mesa-1:26.3-1", "amd-ucode-20261124-1", "intel-ucode-20261124-1", "pipewire-1.6-1", "cryptsetup-2.8-1", "glibc-2.44-2"] {
                std::fs::create_dir_all(pc.0.path().join("var/lib/pacman/local").join(p)).unwrap();
            }
            pc.write("var/log/pacman.log", "");
            pc
        }
        fn write(&self, p: &str, text: &str) {
            let f = self.0.path().join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, text).unwrap();
        }
        fn log(&self, lines: &[(i64, &str)]) {
            self.write("var/log/pacman.log", &lines.iter().map(|(t, l)| format!("[{}] [ALPM] {l}\n", stamp(*t))).collect::<String>());
        }
        fn need(&self) -> Option<Need> {
            RestartWatch::new(self.0.path().to_path_buf()).need(NOW)
        }
    }

    #[test]
    fn an_untouched_pc_needs_no_restart() {
        assert_eq!(Pc::new().need(), None);
        assert_eq!(RestartWatch::new(PathBuf::from("/nonexistent")).need(NOW), None, "nothing readable, nothing said");
    }

    #[test]
    fn a_core_part_updated_since_the_start_is_named() {
        let pc = Pc::new();
        pc.log(&[(BOOT + 60, "upgraded systemd (261-1 -> 262-1)"), (BOOT + 60, "upgraded mesa (1:26.2-1 -> 1:26.3-1)"), (BOOT + 61, "upgraded pipewire (1.5-1 -> 1.6-1)")]);
        let n = pc.need().unwrap();
        assert_eq!(n.parts, ["systemd", "the graphics library (Mesa)"]);
        assert_eq!((n.severity(), n.until_then()), (1, "Until then, the older versions stay in use."));
        assert_eq!(n.text(), "Restart the PC to finish the update of systemd and the graphics library (Mesa).");
    }

    #[test]
    fn what_was_updated_before_the_start_needs_nothing() {
        let pc = Pc::new();
        pc.log(&[(BOOT - 60, "upgraded systemd (261-1 -> 262-1)")]);
        assert_eq!(pc.need(), None);
        // A clock that ran a day ahead before the restart: the line after it, stamped before the start, tells.
        pc.log(&[(BOOT + 40_000, "upgraded systemd (261-1 -> 262-1)"), (BOOT - 30, "installed example (1-1)")]);
        assert_eq!(pc.need(), None);
        pc.log(&[(NOW + 40_000, "upgraded systemd (261-1 -> 262-1)")]);
        assert_eq!(pc.need(), None, "a line from the future is not believed");
    }

    #[test]
    fn reinstalled_or_put_back_needs_nothing() {
        let pc = Pc::new();
        pc.log(&[(BOOT + 1, "reinstalled systemd (262-1)"), (BOOT + 2, "upgraded glibc (2.44-2 -> 2.45-1)"), (BOOT + 3, "downgraded glibc (2.45-1 -> 2.44-2)")]);
        assert_eq!(pc.need(), None);
        pc.log(&[(BOOT + 1, "installed wayland (1.26-1)")]);
        assert_eq!(pc.need(), None, "not there at the start");
    }

    #[test]
    fn parts_that_are_not_in_use_are_left_out() {
        let pc = Pc::new();
        pc.log(&[(BOOT + 1, "upgraded intel-ucode (1-1 -> 20261124-1)"), (BOOT + 1, "upgraded cryptsetup (2.7-1 -> 2.8-1)"), (BOOT + 1, "upgraded linux-other (1-1 -> 2-1)")]);
        assert_eq!(pc.need(), None, "another maker's microcode, no encrypted drive, another kernel");
        pc.write("sys/block/dm-0/dm/uuid", "CRYPT-LUKS2-x\n");
        pc.log(&[(BOOT + 1, "upgraded cryptsetup (2.7-1 -> 2.8-1)"), (BOOT + 1, "upgraded amd-ucode (1-1 -> 20261124-1)")]);
        assert_eq!(pc.need().unwrap().parts, ["the processor's own code (microcode)", "disk encryption"]);
    }

    #[test]
    fn a_kernel_whose_files_are_gone_is_the_stronger_case() {
        let pc = Pc::new();
        std::fs::remove_dir_all(pc.0.path().join("usr/lib/modules").join(REL)).unwrap();
        pc.write("usr/lib/modules/7.4.1-1-example/pkgbase", "linux-example\n");
        pc.write("usr/lib/modules/7.4.1-1-example/modules.order", "");
        std::fs::rename(pc.0.path().join("var/lib/pacman/local/linux-example-7.4.0-1"), pc.0.path().join("var/lib/pacman/local/linux-example-7.4.1-1")).unwrap();
        assert_eq!(pc.need(), None, "the PC started this way: another restart would not help");
        pc.log(&[(BOOT + 1, "upgraded linux-example (7.4.0-1 -> 7.4.1-1)")]);
        let n = pc.need().unwrap();
        assert_eq!((n.parts.clone(), n.severity()), (vec!["the kernel"], 2));
        assert_eq!(n.until_then(), "Until then, newly plugged-in devices and some drives may not work.");
        // Without a package log the missing files are enough.
        std::fs::remove_file(pc.0.path().join("var/log/pacman.log")).unwrap();
        assert!(pc.need().unwrap().kernel_gone);
    }

    #[test]
    fn a_kernel_folder_left_over_with_other_things_counts_as_gone() {
        let pc = Pc::new();
        let dir = pc.0.path().join("usr/lib/modules").join(REL);
        std::fs::remove_dir_all(&dir).unwrap();
        pc.write(&format!("usr/lib/modules/{REL}/updates/dkms/example.ko"), "");
        assert!(!RestartWatch::new(pc.0.path().to_path_buf()).facts(NOW).kernel_gone, "no other kernel's files: nothing is claimed");
        pc.write("usr/lib/modules/7.4.1-1-example/kernel/example.ko", "");
        std::fs::rename(pc.0.path().join("var/lib/pacman/local/linux-example-7.4.0-1"), pc.0.path().join("var/lib/pacman/local/linux-example-7.4.1-1")).unwrap();
        pc.log(&[(BOOT + 1, "upgraded linux-example (7.4.0-1 -> 7.4.1-1)")]);
        assert!(pc.need().unwrap().kernel_gone);
    }

    #[test]
    fn a_rebuilt_kernel_with_the_same_release_is_named_too() {
        let pc = Pc::new();
        pc.log(&[(BOOT + 1, "upgraded linux-example (7.4.0-0 -> 7.4.0-1)")]);
        let n = pc.need().unwrap();
        assert_eq!((n.parts.clone(), n.severity()), (vec!["the kernel"], 1));
    }

    #[test]
    fn another_graphics_driver_is_the_stronger_case() {
        let pc = Pc::new();
        std::fs::rename(pc.0.path().join("var/lib/pacman/local/nvidia-utils-620.10.01-2"), pc.0.path().join("var/lib/pacman/local/nvidia-utils-621.00.01-1")).unwrap();
        assert_eq!(pc.need(), None, "it differed already at the start");
        pc.log(&[(BOOT + 1, "upgraded nvidia-utils (620.10.01-2 -> 621.00.01-1)"), (BOOT + 1, "upgraded systemd (261-1 -> 262-1)"), (BOOT + 1, "upgraded mesa (1:26.2-1 -> 1:26.3-1)"), (BOOT + 1, "upgraded glibc (2.43-1 -> 2.44-2)")]);
        let n = pc.need().unwrap();
        assert_eq!(n.severity(), 2);
        assert_eq!(n.text(), "Restart the PC to finish the update of the graphics driver, systemd, the basic system library and 1 more.");
        assert_eq!(n.until_then(), "Until then, new games and programs that use the graphics card may fail to start.");
    }

    #[test]
    fn a_new_package_release_of_the_same_driver_needs_nothing() {
        let pc = Pc::new();
        pc.log(&[(BOOT + 1, "upgraded nvidia-utils (620.10.01-1 -> 620.10.01-2)")]);
        assert_eq!(pc.need(), None);
    }

    #[test]
    fn without_pacman_the_driver_library_tells_the_installed_version() {
        let pc = Pc::new();
        std::fs::remove_dir_all(pc.0.path().join("var")).unwrap();
        pc.write("usr/lib64/libnvidia-ml.so.620.10.01", "");
        assert_eq!(pc.need(), None);
        std::fs::remove_file(pc.0.path().join("usr/lib64/libnvidia-ml.so.620.10.01")).unwrap();
        pc.write("usr/lib64/libnvidia-ml.so.621.00.01", "");
        assert!(pc.need().unwrap().driver_differs);
    }
}
