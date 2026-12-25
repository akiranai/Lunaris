//! What a look reads: the installed apps, the start-up entries, the failing services, the crash
//! list and the History readings. Runs on the changes worker only; anything it cannot read is `None` (kept
//! as the last baseline), never "empty".

use super::Observed;
use crate::history::Point;
use crate::runner::Runner;
use std::collections::BTreeMap;

/// How many crashes of the last 90 days are kept in one look (the newest).
const MAX_CRASHES: usize = 100;
const PACKAGE_LOG: &str = "/var/log/pacman.log";

/// The apps, but only when the whole list was read: a list built with a failed package or Flatpak read is
/// partial, and a partial list would read as "apps gone".
pub fn apps_checked(inv: &crate::apps::Inventory) -> Option<BTreeMap<String, String>> {
    let whole = inv.trust_removal && inv.notes.iter().all(|n| !n.contains("could not be read"));
    let m: BTreeMap<String, String> = inv.apps.iter().map(|a| (a.id.clone(), a.name.clone())).collect();
    (whole && !m.is_empty()).then_some(m)
}

/// The start-up entries and their state; `None` when the unit listing failed.
pub fn startup_checked(paths: &crate::paths::Paths, runner: &dyn Runner) -> Option<BTreeMap<String, (String, bool)>> {
    let mut startup: BTreeMap<String, (String, bool)> = BTreeMap::new();
    for u in crate::startup::units::user_units_checked(paths, runner, &[])? {
        startup.insert(u.id, (u.label, u.enabled));
    }
    for e in crate::startup::autostart::list(&paths.autostart_dir, std::path::Path::new(crate::startup::SYSTEM_AUTOSTART)) {
        startup.insert(e.id, (e.name, !e.hidden));
    }
    Some(startup)
}

/// `apps` and `startup` come from one look at a moment when no packages were being changed (`AppsCache::look_again`).
pub fn observe(runner: &dyn Runner, apps: Option<crate::apps::Inventory>, startup: Option<BTreeMap<String, (String, bool)>>, points: Vec<Point>, total_bytes: Option<u64>, now_s: i64) -> Observed {
    let (apps, installed, away) = match apps {
        Some(inv) => (apps_checked(&inv), (!inv.installed.is_empty()).then(|| (*inv.installed).clone()), inv.away.clone()),
        None => (None, None, Default::default()),
    };
    // `None` unless both scopes were read: "could not look" must never read as "nothing is failing".
    let units = crate::logs::failed_units_checked(runner);
    let failed = units.as_ref().map(|v| v.iter().map(|u| u.name.clone()).collect::<Vec<_>>());
    let described = units.into_iter().flatten().map(|u| (u.name, u.description)).collect();
    let mut crashes: Vec<_> = crate::crashes::list_crashes(runner).into_iter().filter(|c| c.time_s >= now_s - super::KEEP_S).collect();
    crashes.sort_by_key(|c| std::cmp::Reverse(c.time_s));
    crashes.truncate(MAX_CRASHES);
    Observed { apps, startup, failed, described, installed, away, package_log: Some(PACKAGE_LOG.into()), crashes, points, total_bytes }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    const FAILED3: &[u8] = br#"[{"unit":"a.service","description":"A"},{"unit":"b.service","description":"B"},{"unit":"c.service","description":"C"}]"#;
    const SYS: [&str; 4] = ["systemctl", "--failed", "--output=json", "--no-pager"];
    const USR: [&str; 5] = ["systemctl", "--user", "--failed", "--output=json", "--no-pager"];
    const LIST: [&str; 5] = ["systemctl", "--user", "list-unit-files", "--state=enabled", "--no-legend"];

    fn good() -> FakeRunner {
        FakeRunner::new().reply(&SYS, 0, FAILED3, b"").reply(&USR, 0, b"[]", b"").reply(&LIST, 0, b"sync.service enabled enabled\nvpn.service enabled enabled\n", b"")
    }

    #[test]
    fn a_failed_read_keeps_the_snapshot_and_the_next_good_read_notes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::paths::Paths::under(dir.path());
        let log = crate::changes::ChangeLog::open(dir.path().join("c.json"), 1_800_000_000);
        let off = |_: i64| 0;
        let look = |r: &FakeRunner, t: i64| log.absorb(observe(r, None, startup_checked(&paths, r), vec![], None, t), t, &off);
        look(&good(), 1_800_000_000);
        assert!(log.notes_between(0, i64::MAX).0.is_empty(), "the first look is the baseline");
        look(&FakeRunner::new(), 1_800_001_800);
        look(&good(), 1_800_003_600);
        assert!(log.notes_between(0, i64::MAX).0.is_empty(), "nothing changed, nothing is noted: {:?}", log.notes_between(0, i64::MAX).0);
    }

    #[test]
    fn one_scope_failing_does_not_flap_and_the_blame_tool_is_never_run() {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::paths::Paths::under(dir.path());
        let log = crate::changes::ChangeLog::open(dir.path().join("c.json"), 1_800_000_000);
        let off = |_: i64| 0;
        let both = good();
        log.absorb(observe(&both, None, startup_checked(&paths, &both), vec![], None, 1_800_000_000), 1_800_000_000, &off);
        let system_only = FakeRunner::new().reply(&SYS, 0, FAILED3, b"").reply(&LIST, 0, b"sync.service enabled enabled\n", b"");
        let o = observe(&system_only, None, startup_checked(&paths, &system_only), vec![], None, 1_800_001_800);
        assert!(o.failed.is_none(), "the user scope could not be read");
        log.absorb(o, 1_800_001_800, &off);
        log.absorb(observe(&both, None, startup_checked(&paths, &both), vec![], None, 1_800_003_600), 1_800_003_600, &off);
        // a good listing that really lost an entry is a change, once
        let titles: Vec<String> = log.notes_between(0, i64::MAX).0.into_iter().map(|e| e.title).collect();
        assert!(titles.is_empty() || titles.iter().all(|t| t.contains("vpn")), "{titles:?}");
        assert!(!both.calls().iter().any(|c| c.first().is_some_and(|x| x == "systemd-analyze")), "no blame");
        let no_list = FakeRunner::new().reply(&SYS, 0, FAILED3, b"").reply(&USR, 0, b"[]", b"");
        assert!(startup_checked(&paths, &no_list).is_none(), "a failed listing is unknown, not empty");
    }

    #[test]
    fn a_partial_app_list_is_unknown_and_writes_no_notes() {
        let app = |id: &str| crate::apps::App { id: id.into(), name: id.into(), entries: vec![], origin: crate::apps::Origin::System, package: None, flatpak_id: None, flatpak_install: None, size: None, last_used: crate::apps::LastUsed::NotSeenSince(0), known_since: 0, basis: String::new(), locked: None, programs: vec![] };
        let whole = crate::apps::Inventory { apps: vec![app("pkg:a"), app("pkg:b")], read_at: 1, notes: vec![], trust_removal: true, installed: Default::default(), away: Default::default() };
        assert_eq!(apps_checked(&whole).unwrap().len(), 2);
        let partial = crate::apps::Inventory { apps: vec![app("pkg:a")], notes: vec!["The Flatpak list could not be read.".into()], ..whole.clone() };
        assert!(apps_checked(&partial).is_none());
        let untrusted = crate::apps::Inventory { trust_removal: false, ..whole.clone() };
        assert!(apps_checked(&untrusted).is_none());
        let dir = tempfile::tempdir().unwrap();
        let log = crate::changes::ChangeLog::open(dir.path().join("c.json"), 1_800_000_000);
        let off = |_: i64| 0;
        for (inv, t) in [(&whole, 1_800_000_000), (&partial, 1_800_001_800), (&whole, 1_800_003_600)] {
            log.absorb(crate::changes::Observed { apps: apps_checked(inv), ..Default::default() }, t, &off);
        }
        assert!(log.notes_between(0, i64::MAX).0.is_empty(), "no 'app gone' and no 'new app' from a partial read");
    }
}
