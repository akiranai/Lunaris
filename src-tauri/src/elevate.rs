//! The only place that builds `pkexec` command lines. Every function here is a
//! pure argv builder (or classifies a finished command); nothing here runs
//! anything. Every program is an absolute path and no argument ever passes
//! through a shell.

use crate::runner::Output;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub enum ElevateError {
    BadName(String),
    BadMount(PathBuf),
    /// More names than one removal may carry.
    TooMany(usize),
}

/// What `find -printf` prints per entry: type, blocks, inode, links, device,
/// change time, path; NUL after each record. `find` itself reads the escapes.
/// The only way `pkexec` is ever named: an absolute path, so a planted program
/// earlier in `PATH` can never be the one that asks for the password.
pub const PKEXEC: &str = "/usr/bin/pkexec";

pub const FIND_FORMAT: &str = "%y\\t%b\\t%i\\t%n\\t%D\\t%T@\\t%p\\0";

fn argv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

pub fn paccache_keep2() -> Vec<String> {
    argv(&[PKEXEC, "/usr/bin/paccache", "-rk2"])
}

pub fn paccache_uninstalled() -> Vec<String> {
    argv(&[PKEXEC, "/usr/bin/paccache", "-ruk0"])
}

pub fn vacuum_journal() -> Vec<String> {
    argv(&[PKEXEC, "/usr/bin/journalctl", "--vacuum-time=4weeks"])
}

/// `^[a-z0-9@_+][a-z0-9@._+-]*$`
pub(crate) fn valid_package_name(n: &str) -> bool {
    let mut it = n.bytes();
    let first = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'@' | b'_' | b'+');
    match it.next() {
        Some(b) if first(b) => {}
        _ => return false,
    }
    it.all(|b| first(b) || matches!(b, b'.' | b'-'))
}

/// The most packages one removal may carry (a longer list is refused at the preview).
pub const MAX_REMOVE_NAMES: usize = 200;

/// Removes exactly the named packages: no recursion, no dependency override, no configuration
/// backup flag. The names come from the stored plan, each already confirmed as installed.
pub fn pacman_remove_exact(names: &[String]) -> Result<Vec<String>, ElevateError> {
    if names.is_empty() {
        return Err(ElevateError::BadName(String::new()));
    }
    if names.len() > MAX_REMOVE_NAMES {
        return Err(ElevateError::TooMany(names.len()));
    }
    if let Some(bad) = names.iter().find(|n| !valid_package_name(n)) {
        return Err(ElevateError::BadName(bad.clone()));
    }
    let mut v = argv(&[PKEXEC, "/usr/bin/pacman", "-R", "--noconfirm", "--"]);
    v.extend(names.iter().cloned());
    Ok(v)
}

/// Starts one of the system's units, without waiting for it to be up. `--` ends the options, so no name can act as one.
pub fn service_start(name: &str) -> Result<Vec<String>, ElevateError> {
    service(&["--no-block", "--no-ask-password", "start", "--"], name)
}

/// Clears the mark that keeps a unit from starting again after it was started too often.
pub fn service_reset(name: &str) -> Result<Vec<String>, ElevateError> {
    service(&["--no-ask-password", "reset-failed", "--"], name)
}

fn service(what: &[&str], name: &str) -> Result<Vec<String>, ElevateError> {
    if !crate::services::valid_name(name) {
        return Err(ElevateError::BadName(name.to_string()));
    }
    let mut v = argv(&[PKEXEC, "/usr/bin/systemctl"]);
    v.extend(argv(what));
    v.push(name.to_string());
    Ok(v)
}

fn clean_absolute(p: &Path) -> bool {
    p.is_absolute() && p.components().all(|c| !matches!(c, Component::ParentDir | Component::CurDir))
}

/// `find -path` reads its argument as a glob; make it match literally.
fn glob_escape(p: &Path) -> String {
    let s = p.to_string_lossy();
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '*' | '?' | '[' | ']' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// The whole-drive scan. `mount` must be one of `known_mounts` (the app's own
/// list), never typed text; `prune` are mount points inside it to skip.
pub fn find_scan(mount: &Path, known_mounts: &[PathBuf], prune: &[PathBuf]) -> Result<Vec<String>, ElevateError> {
    // Exact spelling only: "/./" or "/mnt//data" would make find print paths
    // that no longer match the prune patterns. The argv gets the app's own
    // spelling from the list, never the caller's.
    let known = known_mounts.iter().find(|k| k.as_os_str() == mount.as_os_str());
    let Some(known) = known.filter(|_| clean_absolute(mount)) else {
        return Err(ElevateError::BadMount(mount.to_path_buf()));
    };
    if let Some(bad) = prune.iter().find(|p| !clean_absolute(p)) {
        return Err(ElevateError::BadMount(bad.clone()));
    }
    let mut v = argv(&[PKEXEC, "/usr/bin/find"]);
    v.push(known.to_string_lossy().into_owned());
    v.push("(".into());
    for p in prune {
        v.extend(["-path".to_string(), glob_escape(p), "-o".to_string()]);
    }
    v.extend(argv(&["-name", ".snapshots", ")", "-prune", "-o", "-printf", FIND_FORMAT]));
    Ok(v)
}

/// The tool's own list of configurations is the only source of `config`; a name
/// that is not in it, is empty or could pass for an option is refused.
fn snapper_config<'a>(config: &'a str, known: &[String]) -> Result<&'a str, ElevateError> {
    if config.is_empty() || config.starts_with('-') || !known.iter().any(|k| k == config) {
        return Err(ElevateError::BadName(config.to_string()));
    }
    Ok(config)
}

fn snapper_base(config: &str) -> Vec<String> {
    argv(&[PKEXEC, "/usr/bin/snapper", "--jsonout", "-c", config])
}

/// Lists the snapshots of one configuration, without the slow used-space figures.
pub fn snapper_list(config: &str, known: &[String]) -> Result<Vec<String>, ElevateError> {
    let config = snapper_config(config, known)?;
    let mut v = snapper_base(config);
    v.extend(argv(&["list", "--disable-used-space"]));
    Ok(v)
}

/// Deletes the numbered snapshots; the numbers come after `--`.
pub fn snapper_delete(config: &str, known: &[String], numbers: &[u64]) -> Result<Vec<String>, ElevateError> {
    let config = snapper_config(config, known)?;
    if numbers.is_empty() {
        return Err(ElevateError::BadName(String::new()));
    }
    let mut v = argv(&[PKEXEC, "/usr/bin/snapper", "-c", config, "delete", "--"]);
    v.extend(numbers.iter().map(|n| n.to_string()));
    Ok(v)
}

/// Takes a snapshot that the tool never cleans up by itself, and prints its number.
/// The text must pass the same character rule the window shows and may not start with `-`.
pub fn snapper_create(config: &str, known: &[String], description: &str) -> Result<Vec<String>, ElevateError> {
    let config = snapper_config(config, known)?;
    if description.starts_with('-') || !crate::snapshots::description_ok(description) {
        return Err(ElevateError::BadName(description.to_string()));
    }
    let mut v = argv(&[PKEXEC, "/usr/bin/snapper", "-c", config, "create", "--print-number", "--description"]);
    v.push(description.to_string());
    Ok(v)
}

/// The board's sensor drivers Lunaris may ask for, loaded until the next restart. The names are
/// fixed here; nothing from the window ever reaches this command line. Both come with the kernel
/// and load only when they find a chip they know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoardDriver {
    Nct6775,
    Nct6683,
}

impl BoardDriver {
    pub const ALL: [BoardDriver; 2] = [BoardDriver::Nct6775, BoardDriver::Nct6683];

    pub fn module(self) -> &'static str {
        match self {
            BoardDriver::Nct6775 => "nct6775",
            BoardDriver::Nct6683 => "nct6683",
        }
    }
}

/// The two places the program that loads drivers is in: on Arch-based systems, and on Debian and Ubuntu.
const MODPROBE: [&str; 2] = ["/usr/bin/modprobe", "/usr/sbin/modprobe"];

fn modprobe_with(program: &'static str, driver: BoardDriver) -> Vec<String> {
    argv(&[PKEXEC, program, "--", driver.module()])
}

/// None when the program is in neither place below `root`.
pub fn modprobe_board_sensors(driver: BoardDriver, root: &std::path::Path) -> Option<Vec<String>> {
    MODPROBE.into_iter().find(|p| root.join(p.trim_start_matches('/')).exists()).map(|p| modprobe_with(p, driver))
}

/// The two places the Btrfs tool is in, by distribution.
const BTRFS: [&str; 2] = ["/usr/bin/btrfs", "/usr/sbin/btrfs"];

/// The Btrfs tool below `root`; None when it is not installed.
pub fn btrfs_tool(root: &Path) -> Option<&'static str> {
    BTRFS.into_iter().find(|p| root.join(p.trim_start_matches('/')).exists())
}

/// `mount` must be spelled exactly as in `known` (the app's own list of mounted Btrfs file systems).
fn btrfs_scrub(tool: &'static str, words: &[&str], mount: &str, known: &[String]) -> Result<Vec<String>, ElevateError> {
    let own = known.iter().find(|k| *k == mount).filter(|k| clean_absolute(Path::new(k)) && !k.contains(char::is_control));
    let own = own.ok_or_else(|| ElevateError::BadMount(PathBuf::from(mount)))?;
    let mut v = argv(&[PKEXEC, tool, "scrub"]);
    v.extend(argv(words));
    v.push(own.clone());
    Ok(v)
}

/// Starts the check of every file. Without `-B`: the tool leaves a process of its own behind that does the work and
/// comes back at once, so the check neither keeps Lunaris open nor ends with it. `-c 3`: only when the drive has
/// nothing else to do.
pub fn btrfs_scrub_start(tool: &'static str, mount: &str, known: &[String]) -> Result<Vec<String>, ElevateError> {
    btrfs_scrub(tool, &["start", "-c", "3"], mount, known)
}

pub fn btrfs_scrub_cancel(tool: &'static str, mount: &str, known: &[String]) -> Result<Vec<String>, ElevateError> {
    btrfs_scrub(tool, &["cancel"], mount, known)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// The password window was dismissed (pkexec exit 126).
    Cancelled,
    /// pkexec exit 127: no password window could be shown, or the password was
    /// not accepted (three wrong tries end this way too).
    NoAgent,
    Failed(i32, String),
}

/// pkexec also ends with 127 when the program is not there or cannot be run, and says so in words of its own.
fn never_started(said: &[u8]) -> bool {
    let said = String::from_utf8_lossy(said);
    ["Cannot run program ", "Error accessing /", "Error executing /"].iter().any(|k| said.contains(k))
}

pub fn outcome(o: &Output) -> Outcome {
    match o.status {
        0 => Outcome::Done,
        126 => Outcome::Cancelled,
        127 if !never_started(&o.stderr) => Outcome::NoAgent,
        n => Outcome::Failed(n, String::from_utf8_lossy(&o.stderr).trim().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }
    fn names(v: &[&str]) -> Vec<String> {
        s(v)
    }
    fn p(x: &str) -> PathBuf {
        PathBuf::from(x)
    }

    #[test]
    fn exact_argv_paccache_and_journal() {
        assert_eq!(paccache_keep2(), s(&["/usr/bin/pkexec", "/usr/bin/paccache", "-rk2"]));
        assert_eq!(paccache_uninstalled(), s(&["/usr/bin/pkexec", "/usr/bin/paccache", "-ruk0"]));
        assert_eq!(vacuum_journal(), s(&["/usr/bin/pkexec", "/usr/bin/journalctl", "--vacuum-time=4weeks"]));
    }

    #[test]
    fn a_service_is_one_argument_after_the_options() {
        assert_eq!(service_start("example-sync@a\\x2db.service").unwrap(), s(&["/usr/bin/pkexec", "/usr/bin/systemctl", "--no-block", "--no-ask-password", "start", "--", "example-sync@a\\x2db.service"]));
        assert_eq!(service_reset("example-sync.service").unwrap(), s(&["/usr/bin/pkexec", "/usr/bin/systemctl", "--no-ask-password", "reset-failed", "--", "example-sync.service"]));
        for bad in ["", "--now", "-x.service", "a b.service", "a;b.service", "a\nb.service", "a/b.service", "a$b.service", "*.service", "a?.service", "example-sync", ".service", "poweroff"] {
            assert!(service_start(bad).is_err() && service_reset(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn rejects_package_named_dash_dash_force() {
        assert_eq!(pacman_remove_exact(&names(&["--force"])), Err(ElevateError::BadName("--force".into())));
        assert!(pacman_remove_exact(&names(&["ok", "-x"])).is_err());
    }

    #[test]
    fn rejects_package_with_space_or_semicolon() {
        for bad in ["a b", "a;b", "a\nb", "Upper", "", ".hidden", "a/b", "a$b"] {
            assert!(pacman_remove_exact(&names(&[bad])).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn exact_argv_pacman_remove_exact() {
        assert_eq!(
            pacman_remove_exact(&names(&["example-editor", "example-lib"])).unwrap(),
            s(&["/usr/bin/pkexec", "/usr/bin/pacman", "-R", "--noconfirm", "--", "example-editor", "example-lib"])
        );
        assert!(pacman_remove_exact(&names(&["lib32-bar_2+x@1.0"])).is_ok());
    }

    #[test]
    fn pacman_remove_exact_refuses_hostile_names_and_bad_lists() {
        assert_eq!(pacman_remove_exact(&[]), Err(ElevateError::BadName(String::new())));
        for bad in ["-Rdd", "--nodeps", "a b", "a;b", "../x", "", "-R", "--", "A", "a\nb", "a/b"] {
            assert!(pacman_remove_exact(&names(&["fine", bad])).is_err(), "{bad:?}");
            assert!(pacman_remove_exact(&names(&[bad])).is_err(), "{bad:?}");
        }
        let many: Vec<String> = (0..MAX_REMOVE_NAMES).map(|i| format!("p{i}")).collect();
        assert!(pacman_remove_exact(&many).is_ok());
        let too: Vec<String> = (0..=MAX_REMOVE_NAMES).map(|i| format!("p{i}")).collect();
        assert_eq!(pacman_remove_exact(&too), Err(ElevateError::TooMany(MAX_REMOVE_NAMES + 1)));
    }

    #[test]
    fn the_exact_removal_never_carries_a_forbidden_flag() {
        let v = pacman_remove_exact(&names(&["a"])).unwrap();
        for flag in ["-Rs", "-Rns", "-Rn", "-Rdd", "-Rc", "-d", "-dd", "-c", "-s", "-n", "--nodeps", "--force", "--cascade", "--recursive", "--nosave"] {
            assert!(!v.contains(&flag.to_string()), "{flag}");
        }
        assert_eq!(v[2], "-R");
    }

    #[test]
    fn rejects_empty_list() {
        assert!(pacman_remove_exact(&[]).is_err());
    }

    #[test]
    fn exact_argv_find_scan() {
        let known = [p("/"), p("/mnt/data")];
        let v = find_scan(&p("/"), &known, &[p("/proc"), p("/boot")]).unwrap();
        assert_eq!(
            v,
            s(&[
                "/usr/bin/pkexec", "/usr/bin/find", "/", "(", "-path", "/proc", "-o", "-path", "/boot", "-o", "-name", ".snapshots", ")",
                "-prune", "-o", "-printf", "%y\\t%b\\t%i\\t%n\\t%D\\t%T@\\t%p\\0"
            ])
        );
        let none = find_scan(&p("/mnt/data"), &known, &[]).unwrap();
        assert_eq!(&none[2..], &s(&["/mnt/data", "(", "-name", ".snapshots", ")", "-prune", "-o", "-printf", FIND_FORMAT])[..]);
    }

    #[test]
    fn find_scan_escapes_glob_characters_in_prune() {
        let v = find_scan(&p("/"), &[p("/")], &[p("/mnt/we[ir]d*")]).unwrap();
        assert_eq!(v[5], "/mnt/we\\[ir\\]d\\*");
    }

    #[test]
    fn rejects_mount_not_in_known_list() {
        assert_eq!(find_scan(&p("/etc"), &[p("/")], &[]), Err(ElevateError::BadMount(p("/etc"))));
    }

    #[test]
    fn rejects_mount_with_dot_or_double_slash() {
        let known = [p("/"), p("/mnt/data")];
        for bad in ["/./", "/mnt//data", "/mnt/data/", "//", "/mnt/./data"] {
            assert_eq!(find_scan(&p(bad), &known, &[]), Err(ElevateError::BadMount(p(bad))), "{bad:?}");
        }
    }

    #[test]
    fn rejects_relative_or_dotdot_mount() {
        for bad in ["mnt/data", "/mnt/../etc", "", "-printf"] {
            assert!(find_scan(&p(bad), &[p(bad), p("/")], &[]).is_err(), "{bad:?}");
        }
        assert!(find_scan(&p("/"), &[p("/")], &[p("../x")]).is_err());
    }

    fn known() -> Vec<String> {
        s(&["root", "home"])
    }

    #[test]
    fn exact_argv_snapper_list() {
        assert_eq!(snapper_list("root", &known()).unwrap(), s(&["/usr/bin/pkexec", "/usr/bin/snapper", "--jsonout", "-c", "root", "list", "--disable-used-space"]));
    }

    #[test]
    fn exact_argv_snapper_delete_puts_numbers_after_dashes() {
        assert_eq!(
            snapper_delete("home", &known(), &[12, 13, 400]).unwrap(),
            s(&["/usr/bin/pkexec", "/usr/bin/snapper", "-c", "home", "delete", "--", "12", "13", "400"])
        );
        assert!(snapper_delete("root", &known(), &[]).is_err());
    }

    #[test]
    fn exact_argv_snapper_create() {
        assert_eq!(
            snapper_create("root", &known(), "Before the big change").unwrap(),
            s(&["/usr/bin/pkexec", "/usr/bin/snapper", "-c", "root", "create", "--print-number", "--description", "Before the big change"])
        );
    }

    #[test]
    fn snapper_config_must_be_one_the_tool_listed_and_not_an_option() {
        for bad in ["etc", "", "-c", "--config=x", "Root", "root "] {
            assert!(snapper_list(bad, &known()).is_err(), "{bad:?}");
            assert!(snapper_delete(bad, &known(), &[1]).is_err(), "{bad:?}");
            assert!(snapper_create(bad, &known(), "x").is_err(), "{bad:?}");
        }
        // Even a listed name that looks like an option is refused.
        assert!(snapper_list("-x", &s(&["-x"])).is_err());
    }

    #[test]
    fn snapper_description_may_not_start_with_a_dash_or_break_the_rule() {
        for bad in ["-x", "--help", "a;b", "a\nb", "", "x\"y"] {
            assert!(snapper_create("root", &known(), bad).is_err(), "{bad:?}");
        }
        assert!(snapper_create("root", &known(), &"a".repeat(61)).is_err());
    }

    #[test]
    fn exact_argv_modprobe_board_sensors() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(modprobe_board_sensors(BoardDriver::Nct6775, d.path()), None, "it is in neither place");
        for (at, driver, name) in [("usr/sbin", BoardDriver::Nct6683, "nct6683"), ("usr/bin", BoardDriver::Nct6775, "nct6775")] {
            std::fs::create_dir_all(d.path().join(at)).unwrap();
            std::fs::write(d.path().join(at).join("modprobe"), "").unwrap();
            assert_eq!(modprobe_board_sensors(driver, d.path()).unwrap(), s(&["/usr/bin/pkexec", &format!("/{at}/modprobe"), "--", name]));
        }
    }

    #[test]
    fn no_argv_contains_sh() {
        let mut all = vec![paccache_keep2(), paccache_uninstalled(), vacuum_journal()];
        all.push(pacman_remove_exact(&names(&["a", "b"])).unwrap());
        all.push(find_scan(&p("/"), &[p("/")], &[p("/proc")]).unwrap());
        all.push(snapper_list("root", &known()).unwrap());
        all.push(snapper_delete("root", &known(), &[3]).unwrap());
        all.push(snapper_create("root", &known(), "x").unwrap());
        all.extend(MODPROBE.iter().flat_map(|m| BoardDriver::ALL.map(|d| modprobe_with(m, d))));
        all.push(service_start("example-sync.service").unwrap());
        all.push(service_reset("example-sync.service").unwrap());
        all.extend(BTRFS.iter().flat_map(|t| [btrfs_scrub_start(t, "/", &names(&["/"])).unwrap(), btrfs_scrub_cancel(t, "/", &names(&["/"])).unwrap()]));
        const TOOLS: [&str; 10] = ["/usr/bin/systemctl", "/usr/bin/btrfs", "/usr/sbin/btrfs", "/usr/bin/paccache", "/usr/bin/pacman", "/usr/bin/journalctl", "/usr/bin/find", "/usr/bin/snapper", "/usr/bin/modprobe", "/usr/sbin/modprobe"];
        const SHELLS: [&str; 8] = ["sh", "bash", "dash", "zsh", "ksh", "fish", "busybox", "env"];
        for v in all {
            assert_eq!(v[0], "/usr/bin/pkexec", "{v:?}");
            assert!(TOOLS.contains(&v[1].as_str()), "tool not in the allow-list: {}", v[1]);
            for (i, a) in v.iter().enumerate() {
                let base = a.rsplit('/').next().unwrap_or(a);
                assert!(!SHELLS.contains(&base), "shell-like element {a:?} in {v:?}");
                // `-c` only as snapper's own `-c <known config>` or as the fixed idle class of a check, never a shell's.
                if a == "-c" && BTRFS.contains(&v[1].as_str()) {
                    assert_eq!(v[2..6], names(&["scrub", "start", "-c", "3"]), "{v:?}");
                } else if a == "-c" && i > 0 {
                    assert_eq!(v[1], "/usr/bin/snapper", "{v:?}");
                    assert!(known().contains(v.get(i + 1).expect("a config follows -c")), "{v:?}");
                }
            }
        }
    }

    #[test]
    fn a_check_of_the_files_names_one_mount_of_the_apps_own_list_exactly() {
        let known = names(&["/", "/mnt/my data"]);
        assert_eq!(btrfs_scrub_start(BTRFS[0], "/mnt/my data", &known).unwrap(), s(&["/usr/bin/pkexec", "/usr/bin/btrfs", "scrub", "start", "-c", "3", "/mnt/my data"]));
        assert_eq!(btrfs_scrub_cancel(BTRFS[1], "/", &known).unwrap(), s(&["/usr/bin/pkexec", "/usr/sbin/btrfs", "scrub", "cancel", "/"]));
        for bad in ["/home", "/mnt/my data/", "//", "/./", "", "-B", "/mnt"] {
            assert!(btrfs_scrub_start(BTRFS[0], bad, &known).is_err() && btrfs_scrub_cancel(BTRFS[0], bad, &known).is_err(), "{bad:?}");
        }
        // Not even from the list when it is no clean absolute path.
        for odd in ["-B", "mnt", "/a/../b", "/a\nb"] {
            assert!(btrfs_scrub_start(BTRFS[0], odd, &names(&[odd])).is_err(), "{odd:?}");
        }
        let d = tempfile::tempdir().unwrap();
        assert_eq!(btrfs_tool(d.path()), None);
        std::fs::create_dir_all(d.path().join("usr/sbin")).unwrap();
        std::fs::write(d.path().join("usr/sbin/btrfs"), "").unwrap();
        assert_eq!(btrfs_tool(d.path()), Some("/usr/sbin/btrfs"));
    }

    #[test]
    fn outcome_maps_126_and_127() {
        let o = |status, err: &str| Output { status, stdout: vec![], stderr: err.as_bytes().to_vec() };
        assert_eq!(outcome(&o(0, "")), Outcome::Done);
        assert_eq!(outcome(&o(126, "")), Outcome::Cancelled);
        assert_eq!(outcome(&o(127, "")), Outcome::NoAgent);
        for said in ["Not authorized\n\nThis incident has been reported.", "No authentication agent found."] {
            assert_eq!(outcome(&o(127, &format!("Error executing command as another user: {said}\n"))), Outcome::NoAgent);
        }
        // The same number when the program itself cannot be started: that has nothing to do with the password.
        for said in ["Error accessing /usr/bin/x: No such file or directory", "Cannot run program x: No such file or directory", "Error executing /usr/bin/x: Permission denied"] {
            assert_eq!(outcome(&o(127, &format!("{said}\n"))), Outcome::Failed(127, said.into()));
        }
        assert_eq!(outcome(&o(2, " boom\n")), Outcome::Failed(2, "boom".into()));
    }
}
