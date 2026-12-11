//! The owner's background services (user units), the system's enabled services
//! (show-only), and the lock list. A "row" is one service together with the
//! timer or watcher that triggers it, so they are switched together.

use super::boottime::parse_blame;
use crate::runner::Runner;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UserUnit {
    /// The row's id in the window (`unit:<name without kind>`).
    pub id: String,
    /// The service and the timer / watcher that triggers it (the ones that are switched).
    pub units: Vec<String>,
    pub label: String,
    pub enabled: bool,
    /// The session cannot do without it: shown with a lock, never switched.
    pub locked: bool,
    /// On because of system-wide links (not the owner's own): shown with a note, never switched.
    pub system_wide: bool,
    /// Has an install section without any start-up line (WantedBy, RequiredBy, Also): switching it on would do nothing, so it gets no switch.
    pub no_setting: bool,
    pub cost_ms: Option<u64>,
    /// The owner's own links that make it start (kept in the backend; never sent to the window).
    #[serde(skip)]
    pub owner_links: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SystemService {
    pub name: String,
    pub cost_ms: Option<u64>,
}

const KINDS: [&str; 4] = ["service", "timer", "path", "socket"];

/// What the session cannot do without: sound, secrets, the session's own helpers.
const LOCKED_PREFIXES: [&str; 8] = ["pipewire", "wireplumber", "xdg-", "dbus", "gnome-keyring", "p11-kit", "dconf", "at-spi"];

fn row_of(stem: &str) -> String {
    format!("unit:{stem}")
}

/// A name that is safe to hand to `systemctl` (one argv element, no option look-alike).
pub fn valid_unit_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 255 && !n.starts_with('-') && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '_' | '.' | ':' | '-'))
}

pub fn is_locked(name: &str) -> bool {
    LOCKED_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// How many switched-off numbered copies Lunaris remembers.
pub const MAX_REMEMBERED: usize = 64;

/// A numbered copy of a template (`foo@1.service`) with a name that is safe to hand to `systemctl`.
pub fn is_instance_name(n: &str) -> bool {
    valid_unit_name(n) && split_kind(n).is_some_and(|(stem, _)| stem.split_once('@').is_some_and(|(t, i)| !t.is_empty() && !i.is_empty()))
}

/// Only names that pass the checks, each once, the newest `MAX_REMEMBERED` of them.
pub fn remembered_instances(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for n in names {
        if is_instance_name(n) && !out.contains(n) {
            out.push(n.clone());
        }
    }
    let extra = out.len().saturating_sub(MAX_REMEMBERED);
    out.drain(..extra);
    out
}

/// `("foo@1", "service")` for `foo@1.service`; None for names of another kind.
fn split_kind(unit: &str) -> Option<(&str, &str)> {
    let (stem, kind) = unit.rsplit_once('.')?;
    (!stem.is_empty() && KINDS.contains(&kind)).then_some((stem, kind))
}

fn run_text(runner: &dyn Runner, argv: &[&str]) -> Option<String> {
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    let o = runner.run_c_locale(&argv).ok()?;
    (o.status == 0).then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// First column of each line of `list-unit-files --no-legend`.
fn first_columns(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter_map(|l| l.split_whitespace().next())
}

/// Folders of links the service manager keeps for the owner: `*.wants` and `*.requires`.
fn wants_links(dir: &Path) -> BTreeMap<String, Vec<PathBuf>> {
    let mut out: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for d in rd.flatten() {
        let n = d.file_name().to_string_lossy().into_owned();
        if !(n.ends_with(".wants") || n.ends_with(".requires")) {
            continue;
        }
        let Ok(inner) = std::fs::read_dir(d.path()) else { continue };
        for e in inner.flatten() {
            let u = e.file_name().to_string_lossy().into_owned();
            if split_kind(&u).is_some() && valid_unit_name(&u) {
                out.entry(u).or_default().push(e.path());
            }
        }
    }
    for v in out.values_mut() {
        v.sort();
    }
    out
}

/// Whether `enable` could do anything for a unit file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Install {
    /// No install section at all.
    Missing,
    /// An install section, but no WantedBy / RequiredBy / Also line in it.
    NoSetting,
    Ready,
}

pub(super) fn install_state(text: &str) -> Install {
    let (mut in_install, mut found, mut has_section) = (false, false, false);
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') && l.ends_with(']') {
            in_install = l == "[Install]";
            has_section |= in_install;
        } else if in_install {
            if let Some((k, v)) = l.split_once('=') {
                if matches!(k.trim(), "WantedBy" | "RequiredBy" | "Also") && !v.trim().is_empty() {
                    found = true;
                }
            }
        }
    }
    match (has_section, found) {
        (false, _) => Install::Missing,
        (true, false) => Install::NoSetting,
        (true, true) => Install::Ready,
    }
}

/// Unit files the owner has in their own folder, with whether they can be enabled
/// (a template has no instance; a file without an install section cannot be enabled).
fn own_unit_files(dir: &Path) -> BTreeMap<String, Install> {
    let mut out = BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let u = e.file_name().to_string_lossy().into_owned();
        let Some((stem, _)) = split_kind(&u) else { continue };
        if !valid_unit_name(&u) || stem.ends_with('@') {
            continue;
        }
        let md = e.metadata();
        if !md.as_ref().is_ok_and(|m| m.is_file() && m.len() <= 256 * 1024) {
            continue;
        }
        let state = std::fs::read_to_string(e.path()).map_or(Install::Missing, |t| install_state(&t));
        out.insert(u, state);
    }
    out
}

/// The owner's background services as rows: what `list-unit-files` says is
/// enabled, plus the numbered copies found in the manager's own folders, plus the
/// owner's own switched-off ones (so they can be switched back on), plus the numbered
/// copies Lunaris itself switched off earlier (`remembered`), which would otherwise
/// leave no trace once their link is gone.
pub fn user_units(home: &Path, runner: &dyn Runner, remembered: &[String]) -> Vec<UserUnit> {
    user_units_inner(home, runner, remembered, true).0
}

/// For a periodic look: no `systemd-analyze blame` (the heaviest call, and the cost is not wanted), and `None`
/// when the unit listing itself could not be read (the rows would be missing the system-wide ones).
pub fn user_units_checked(home: &Path, runner: &dyn Runner, remembered: &[String]) -> Option<Vec<UserUnit>> {
    let (rows, listed) = user_units_inner(home, runner, remembered, false);
    listed.then_some(rows)
}

fn user_units_inner(home: &Path, runner: &dyn Runner, remembered: &[String], blame: bool) -> (Vec<UserUnit>, bool) {
    let dir = home.join(".config/systemd/user");
    let listed_text = run_text(runner, &["systemctl", "--user", "list-unit-files", "--state=enabled", "--no-legend"]);
    let listed_ok = listed_text.is_some();
    let listed = listed_text.unwrap_or_default();
    let mut enabled: BTreeSet<String> = first_columns(&listed).filter(|u| split_kind(u).is_some() && valid_unit_name(u) && !split_kind(u).is_some_and(|(s, _)| s.ends_with('@'))).map(String::from).collect();
    let links = wants_links(&dir);
    enabled.extend(links.keys().filter(|u| !split_kind(u).is_some_and(|(s, _)| s.ends_with('@'))).cloned());
    let own = own_unit_files(&dir);
    let cost = if blame { run_text(runner, &["systemd-analyze", "--user", "blame"]).map(|t| parse_blame(&t)).unwrap_or_default() } else { Default::default() };

    let mut rows: BTreeMap<String, UserUnit> = BTreeMap::new();
    for u in &enabled {
        let Some((stem, _)) = split_kind(u) else { continue };
        let r = rows.entry(row_of(stem)).or_insert_with(|| UserUnit { id: row_of(stem), units: vec![], label: stem.to_string(), enabled: true, locked: is_locked(stem), system_wide: false, no_setting: false, cost_ms: None, owner_links: vec![] });
        r.units.push(u.clone());
        match links.get(u) {
            Some(l) => r.owner_links.extend(l.iter().cloned()),
            None => r.system_wide = true,
        }
    }
    // The owner's own files that are off: only whole rows that are not enabled at all.
    for (u, state) in &own {
        let Some((stem, _)) = split_kind(u) else { continue };
        if *state == Install::Missing || enabled.contains(u) {
            continue;
        }
        let id = row_of(stem);
        match rows.get_mut(&id) {
            // A partner that is off while its twin is on is not a row of its own;
            // a partner that is off together with its twin is switched with it.
            Some(r) if !r.enabled => {
                if !r.units.contains(u) {
                    r.units.push(u.clone());
                }
                r.no_setting &= *state == Install::NoSetting;
            }
            Some(_) => {}
            None => {
                let r = rows.entry(id.clone()).or_insert_with(|| UserUnit { id, units: vec![], label: stem.to_string(), enabled: false, locked: is_locked(stem), system_wide: false, no_setting: false, cost_ms: None, owner_links: vec![] });
                r.no_setting = *state == Install::NoSetting;
                r.units.push(u.clone());
            }
        }
    }
    for u in remembered_instances(remembered) {
        let Some((stem, _)) = split_kind(&u) else { continue };
        if enabled.contains(&u) {
            continue;
        }
        let id = row_of(stem);
        match rows.get_mut(&id) {
            Some(r) if !r.enabled => {
                if !r.units.contains(&u) {
                    r.units.push(u.clone());
                }
            }
            Some(_) => {}
            None => {
                rows.insert(id.clone(), UserUnit { id, units: vec![u.clone()], label: stem.to_string(), enabled: false, locked: is_locked(stem), system_wide: false, no_setting: false, cost_ms: None, owner_links: vec![] });
            }
        }
    }
    for r in rows.values_mut() {
        r.units.sort_by_key(|u| split_kind(u).and_then(|(_, k)| KINDS.iter().position(|x| *x == k)).unwrap_or(9));
        // What the service and its partners added, whether or not each one is switched here.
        let stem = r.id.trim_start_matches("unit:");
        let costs: Vec<u64> = KINDS.iter().filter_map(|k| cost.get(&format!("{stem}.{k}")).copied()).collect();
        r.cost_ms = (!costs.is_empty()).then(|| costs.iter().sum());
    }
    (rows.into_values().collect(), listed_ok)
}

/// Whether this desktop really starts autostart entries. Conservative: only when
/// the user manager's autostart target is active, or an `app-…@autostart.service`
/// is active or has run this session. Anything unclear means "no".
pub fn autostart_honoured(runner: &dyn Runner) -> bool {
    if run_text(runner, &["systemctl", "--user", "is-active", "xdg-desktop-autostart.target"]).is_some_and(|t| t.trim() == "active") {
        return true;
    }
    let Some(text) = run_text(runner, &["systemctl", "--user", "list-units", "app-*@autostart.service", "--all", "--no-legend"]) else { return false };
    let mut idle = vec![];
    for l in text.lines() {
        let cols: Vec<&str> = l.split_whitespace().map(|c| c.trim_start_matches(['●', '*'])).filter(|c| !c.is_empty()).collect();
        let (Some(unit), Some(active)) = (cols.first(), cols.get(2)) else { continue };
        if !(unit.starts_with("app-") && unit.ends_with("@autostart.service") && valid_unit_name(unit)) {
            continue;
        }
        if *active == "active" || *active == "activating" {
            return true;
        }
        idle.push(unit.to_string());
    }
    // Not active now: it counts if it ran earlier this session (its main process was started).
    idle.iter().take(8).any(|u| {
        run_text(runner, &["systemctl", "--user", "show", "-p", "ExecMainStartTimestampMonotonic", "--value", "--", u]).is_some_and(|t| t.trim().parse::<u64>().is_ok_and(|n| n > 0))
    })
}

/// Enabled system services, for the picture (never switched).
pub fn system_services(runner: &dyn Runner) -> Vec<SystemService> {
    let listed = run_text(runner, &["systemctl", "list-unit-files", "--state=enabled", "--no-legend"]).unwrap_or_default();
    let cost = run_text(runner, &["systemd-analyze", "blame"]).map(|t| parse_blame(&t)).unwrap_or_default();
    let mut v: Vec<SystemService> = first_columns(&listed)
        .filter(|u| matches!(split_kind(u), Some((s, "service" | "timer")) if !s.ends_with('@')))
        .map(|u| SystemService { name: u.to_string(), cost_ms: cost.get(u).copied() })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v.dedup_by(|a, b| a.name == b.name);
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    const UNITFILES: &str = include_str!("../../tests/fixtures/startup/unitfiles-user.txt");
    const FIX: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/startup");

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            let t = to.join(e.file_name());
            if e.path().is_dir() {
                copy_dir(&e.path(), &t);
            } else {
                std::fs::copy(e.path(), t).unwrap();
            }
        }
    }

    /// A temp home with the fixture's unit files and wants folders in place.
    fn home() -> tempfile::TempDir {
        let h = tempfile::tempdir().unwrap();
        let u = h.path().join(".config/systemd/user");
        copy_dir(&Path::new(FIX).join("unitdir"), &u);
        copy_dir(&Path::new(FIX).join("wants"), &u);
        h
    }

    fn runner() -> FakeRunner {
        FakeRunner::new()
            .reply(&["systemctl", "--user", "list-unit-files"], 0, UNITFILES.as_bytes(), b"")
            .reply(&["systemd-analyze", "--user", "blame"], 0, include_bytes!("../../tests/fixtures/startup/blame-user.txt"), b"")
            .reply(&["systemctl", "list-unit-files"], 0, include_bytes!("../../tests/fixtures/startup/unitfiles-system.txt"), b"")
            .reply(&["systemd-analyze", "blame"], 0, include_bytes!("../../tests/fixtures/startup/blame-system.txt"), b"")
    }

    fn row<'a>(rows: &'a [UserUnit], stem: &str) -> &'a UserUnit {
        rows.iter().find(|r| r.id == format!("unit:{stem}")).unwrap_or_else(|| panic!("no row {stem}: {rows:?}"))
    }

    #[test]
    fn instances_from_the_wants_folders_are_found() {
        let h = home();
        let rows = user_units(h.path(), &runner(), &[]);
        assert_eq!(row(&rows, "example-runner@a1").units, vec!["example-runner@a1.service"]);
        assert_eq!(row(&rows, "example-runner@a2").units, vec!["example-runner@a2.service"]);
        assert!(row(&rows, "example-runner@a1").enabled);
        assert_eq!(row(&rows, "example-runner@a1").cost_ms, Some(98));
        assert_eq!(row(&rows, "example-runner@a2").cost_ms, None);
    }

    #[test]
    fn service_timer_and_watcher_are_one_row() {
        let h = home();
        let rows = user_units(h.path(), &runner(), &[]);
        let r = row(&rows, "example-fixer");
        assert_eq!(r.units, vec!["example-fixer.timer", "example-fixer.path"]);
        assert!(r.enabled && !r.locked);
        assert_eq!(rows.iter().filter(|r| r.label == "example-fixer").count(), 1);
    }

    #[test]
    fn locked_rows_are_the_fixed_list() {
        let h = home();
        let rows = user_units(h.path(), &runner(), &[]);
        let r = row(&rows, "sound-example");
        assert!(!r.locked, "an unrelated name is not locked");
        assert!(row(&rows, "xdg-example").locked);
        for n in ["pipewire-pulse", "wireplumber", "xdg-desktop-portal", "dbus-broker", "gnome-keyring-daemon", "p11-kit-server", "dconf", "at-spi-dbus-bus"] {
            assert!(is_locked(n), "{n}");
        }
        for n in ["example-fixer", "mako", "github-runner@x", "pipe"] {
            assert!(!is_locked(n), "{n}");
        }
    }

    #[test]
    fn an_own_unit_that_is_off_is_a_row_that_can_be_switched_on() {
        let h = home();
        let rows = user_units(h.path(), &runner(), &[]);
        let r = row(&rows, "example-off");
        assert!(!r.enabled);
        assert_eq!(r.units, vec!["example-off.service"]);
        assert!(!rows.iter().any(|r| r.id == "unit:static-only"), "no install section: cannot be switched");
        assert!(!rows.iter().any(|r| r.label.ends_with('@')), "a template is not a row");
    }

    #[test]
    fn an_install_section_without_a_start_up_line_means_no_setting() {
        assert_eq!(install_state("[Unit]\nDescription=x\n[Service]\nExecStart=/bin/x\n"), Install::Missing);
        assert_eq!(install_state("[Service]\nExecStart=/bin/x\n[Install]\n"), Install::NoSetting);
        assert_eq!(install_state("[Install]\n# WantedBy=default.target\nAlias=x.service\n"), Install::NoSetting);
        assert_eq!(install_state("[Install]\nWantedBy=\n"), Install::NoSetting);
        assert_eq!(install_state("[Service]\nWantedBy=default.target\n[Install]\n"), Install::NoSetting, "a line in another section does not count");
        assert_eq!(install_state("[Install]\nWantedBy=default.target\n"), Install::Ready);
        assert_eq!(install_state("[Install]\nRequiredBy=a.target\n"), Install::Ready);
        assert_eq!(install_state("[Install]\nAlso=b.socket\n"), Install::Ready);
    }

    #[test]
    fn an_own_unit_with_an_empty_install_section_is_a_row_marked_no_setting() {
        let h = home();
        std::fs::write(h.path().join(".config/systemd/user/example-inert.service"), "[Service]\nExecStart=/bin/true\n\n[Install]\n").unwrap();
        let rows = user_units(h.path(), &runner(), &[]);
        let r = row(&rows, "example-inert");
        assert!(r.no_setting && !r.enabled);
        assert!(!row(&rows, "example-off").no_setting);
    }

    #[test]
    fn costs_are_summed_over_a_row_and_absent_when_unknown() {
        let h = home();
        let rows = user_units(h.path(), &runner(), &[]);
        assert_eq!(row(&rows, "example-updater").cost_ms, Some(3_729), "a timer-only row still shows what its service took");
    }

    #[test]
    fn failing_commands_leave_only_what_the_folders_show() {
        let h = home();
        let rows = user_units(h.path(), &FakeRunner::new(), &[]);
        assert!(rows.iter().all(|r| r.cost_ms.is_none()));
        assert!(rows.iter().any(|r| r.id == "unit:example-runner@a1"));
    }

    #[test]
    fn remembered_names_are_checked_deduplicated_and_capped_at_64() {
        let many: Vec<String> = (0..80).map(|i| format!("x@{i}.service")).collect();
        let kept = remembered_instances(&many);
        assert_eq!(kept.len(), MAX_REMEMBERED);
        assert_eq!(kept.last().unwrap(), "x@79.service");
        assert_eq!(kept[0], "x@16.service");
        let mixed: Vec<String> = ["a@1.service", "a@1.service", "-a@2.service", "b.service", "a@.service", "@1.service", "c@1.txt", "d@3.timer", "e f@1.service"].map(String::from).to_vec();
        assert_eq!(remembered_instances(&mixed), vec!["a@1.service", "d@3.timer"]);
    }

    #[test]
    fn a_switched_off_pair_keeps_both_units_in_its_row() {
        let h = home();
        let off = FakeRunner::new().reply(&["systemctl", "--user", "list-unit-files"], 0, b"", b"");
        for l in ["default.target.wants/example-fixer.path", "timers.target.wants/example-fixer.timer"] {
            std::fs::remove_file(h.path().join(".config/systemd/user").join(l)).unwrap();
        }
        let rows = user_units(h.path(), &off, &[]);
        let r = row(&rows, "example-fixer");
        assert!(!r.enabled);
        assert_eq!(r.units, vec!["example-fixer.timer", "example-fixer.path"]);
    }

    #[test]
    fn unit_name_validation() {
        for ok in ["a.service", "github-runner@a1.service", "x_y:z.timer"] {
            assert!(valid_unit_name(ok), "{ok}");
        }
        for bad in ["", "-x.service", "a b.service", "a;b.service", "a/b.service", "$(x).service", "a\n.service", "ä.service"] {
            assert!(!valid_unit_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn autostart_honoured_table() {
        const A: &str = "app-example-chat@autostart.service loaded active running Example Chat\n";
        const LOADED_ONLY: &str = "app-example-chat@autostart.service loaded inactive dead Example Chat\n";
        const BULLET_FAILED: &str = "\u{25cf} app-example-chat@autostart.service loaded failed failed Example Chat\n";
        // (is-active reply, list-units reply, show reply, honoured, why)
        type Reply = Option<(i32, &'static str)>;
        let cases: &[(Reply, Option<&str>, Reply, bool, &str)] = &[
            (Some((0, "active\n")), None, None, true, "the autostart target is active"),
            (Some((3, "inactive\n")), Some(""), None, false, "target inactive, no units"),
            (None, Some(A), None, true, "a unit is active"),
            (None, Some(LOADED_ONLY), Some((0, "0\n")), false, "loaded only: never ran"),
            (None, Some(LOADED_ONLY), Some((0, "123456789\n")), true, "inactive but it ran this session"),
            (None, Some(BULLET_FAILED), Some((0, "5000\n")), true, "failed after running counts as run"),
            (None, Some(LOADED_ONLY), Some((1, "")), false, "cannot tell: not honoured"),
            (None, Some(LOADED_ONLY), Some((0, "garbage\n")), false, "unparsable: not honoured"),
            (None, Some("app-x@autostart.service loaded\n"), None, false, "short line"),
            (None, Some("something-else.service loaded active running X\n"), None, false, "not an autostart unit"),
            (Some((3, "failed\n")), None, None, false, "list-units failing: not honoured"),
            (None, None, None, false, "nothing answers"),
        ];
        for (isact, list, show, want, why) in cases {
            let mut r = FakeRunner::new();
            if let Some((st, out)) = isact {
                r = r.reply(&["systemctl", "--user", "is-active"], *st, out.as_bytes(), b"");
            }
            if let Some(out) = list {
                r = r.reply(&["systemctl", "--user", "list-units"], 0, out.as_bytes(), b"");
            }
            if let Some((st, out)) = show {
                r = r.reply(&["systemctl", "--user", "show"], *st, out.as_bytes(), b"");
            }
            assert_eq!(autostart_honoured(&r), *want, "{why}");
        }
    }

    #[test]
    fn only_rows_with_links_in_the_owners_folder_are_switchable() {
        let h = home();
        let rows = user_units(h.path(), &runner(), &[]);
        for id in ["example-updater", "portal-example", "xdg-example"] {
            let r = row(&rows, id);
            assert!(r.system_wide && r.owner_links.is_empty(), "{id}");
        }
        let fixer = row(&rows, "example-fixer");
        assert!(!fixer.system_wide);
        let names: Vec<String> = fixer.owner_links.iter().map(|p| p.strip_prefix(h.path()).unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec![".config/systemd/user/default.target.wants/example-fixer.path", ".config/systemd/user/timers.target.wants/example-fixer.timer"]);
        assert!(!row(&rows, "example-runner@a1").system_wide);
        assert!(!row(&rows, "example-off").system_wide, "an off row of the owner's is switchable");
    }

    #[test]
    fn the_window_never_gets_the_link_paths() {
        let h = home();
        let rows = user_units(h.path(), &runner(), &[]);
        let json = serde_json::to_string(&rows).unwrap();
        assert!(!json.contains("owner_links") && !json.contains(h.path().to_str().unwrap()));
        assert!(json.contains("system_wide"));
    }

    #[test]
    fn system_services_are_listed_with_their_cost() {
        let v = system_services(&runner());
        let names: Vec<&str> = v.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["example-daemon.service", "example-daemon.timer", "example-network.service"]);
        assert_eq!(v[2].cost_ms, Some(2_100));
        assert_eq!(v[0].cost_ms, Some(900));
    }
}
