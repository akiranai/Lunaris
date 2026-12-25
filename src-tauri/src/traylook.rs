//! Whether this desktop has a tray: the program that keeps the tray icons (on the session bus: the
//! StatusNotifierWatcher) and something that shows them (a host). Asked when it matters, never on a timer that stays.

use crate::runner::Runner;
use serde_json::Value;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
/// How the programs that show the icons name themselves (their process number follows).
const HOSTS: [&str; 2] = ["org.kde.StatusNotifierHost", "org.freedesktop.StatusNotifierHost"];
/// The programs KDE's own watcher lives in.
const KDE_DAEMONS: [&str; 2] = ["org.kde.kded6", "org.kde.kded5"];

/// What is known so far in this run.
#[derive(Default)]
pub struct Tray(Mutex<Seen>);

#[derive(Default)]
struct Seen {
    there: Option<bool>,
    /// It was there at some moment of this run.
    ever: bool,
    gone_at: Option<Instant>,
}

impl Tray {
    fn lock(&self) -> MutexGuard<'_, Seen> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What a look, or the tray icon itself, found; `None` (it could not be told) changes nothing.
    pub fn note(&self, there: Option<bool>, now: Instant) {
        let mut s = self.lock();
        match there {
            Some(true) => *s = Seen { there, ever: true, gone_at: None },
            Some(false) => {
                if s.ever && s.gone_at.is_none() {
                    s.gone_at = Some(now);
                }
                s.there = there;
            }
            None => {}
        }
    }

    pub fn there(&self) -> Option<bool> {
        self.lock().there
    }

    pub fn ever(&self) -> bool {
        self.lock().ever
    }

    /// How long a tray that was there in this run has been away.
    pub fn gone_for(&self, now: Instant) -> Option<Duration> {
        self.lock().gone_at.map(|t| now.saturating_duration_since(t))
    }
}

/// The longest a whole look may take: closing the window waits for it, and a session bus can stay silent.
const LOOK_LIMIT: Duration = Duration::from_secs(3);

/// One answer from the session bus, in the time that is left.
fn ask(r: &dyn Runner, until: Instant, what: &[&str]) -> Option<Value> {
    let left = until.checked_duration_since(Instant::now())?;
    let argv: Vec<String> = ["/usr/bin/busctl", "--user", "--json=short", "--timeout=2", "--auto-start=no"].iter().chain(what).map(|s| s.to_string()).collect();
    let o = r.run_c_timeout(&argv, left).ok().filter(|o| o.status == 0)?;
    let v: Value = serde_json::from_slice(&o.stdout).ok()?;
    // A call answers with a list of its results, a property with its value.
    Some(v["data"].as_array().map_or_else(|| v["data"].clone(), |a| a.first().cloned().unwrap_or(Value::Null)))
}

/// Looks now (a few short questions). `None` when the bus cannot be asked: that is not "no tray".
pub fn look(r: &dyn Runner) -> Option<bool> {
    let until = Instant::now() + LOOK_LIMIT;
    let bus = |what: &[&str]| ask(r, until, &[&["call", "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus"], what].concat());
    let names = bus(&["ListNames"])?;
    let names: Vec<&str> = names.as_array()?.iter().filter_map(Value::as_str).collect();
    if !names.contains(&WATCHER) {
        return Some(false);
    }
    if names.iter().any(|n| HOSTS.iter().any(|h| n.starts_with(h))) {
        return Some(true);
    }
    if !ask(r, until, &["get-property", WATCHER, "/StatusNotifierWatcher", WATCHER, "IsStatusNotifierHostRegistered"])?.as_bool()? {
        return Some(false);
    }
    // KDE's own watcher always says that something shows the icons. It also runs on other desktops once a KDE program was
    // started, and some bars there have no name of their own: it cannot be told. (GNOME's extension tells the truth.)
    let owner = |name: &str| bus(&["GetNameOwner", "s", name])?.as_str().map(String::from);
    for kde in KDE_DAEMONS.iter().filter(|d| names.contains(d)) {
        if owner(kde)? == owner(WATCHER)? {
            return None;
        }
    }
    Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    const HEAD: [&str; 5] = ["/usr/bin/busctl", "--user", "--json=short", "--timeout=2", "--auto-start=no"];
    const BUS: [&str; 4] = ["call", "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus"];

    /// A session bus with these names; `host`: what the watcher says of a host; `owners`: whose a name is.
    fn bus(names: &[&str], host: Option<bool>, owners: &[(&str, &str)]) -> FakeRunner {
        let argv = |w: &[&str]| HEAD.iter().chain(w).map(|s| s.to_string()).collect::<Vec<_>>();
        let add = |f: FakeRunner, w: Vec<String>, v: serde_json::Value| f.reply(&w.iter().map(String::as_str).collect::<Vec<_>>(), 0, v.to_string().as_bytes(), b"");
        let mut f = add(FakeRunner::new(), argv(&[&BUS[..], &["ListNames"]].concat()), serde_json::json!({"type": "as", "data": [names]}));
        if let Some(h) = host {
            f = add(f, argv(&["get-property"]), serde_json::json!({"type": "b", "data": h}));
        }
        for (n, o) in owners {
            f = add(f, argv(&[&BUS[..], &["GetNameOwner", "s", n]].concat()), serde_json::json!({"type": "s", "data": [o]}));
        }
        f
    }

    #[test]
    fn a_tray_needs_its_keeper_and_something_that_shows_it() {
        // A bar that is both, by its host's own name on the bus.
        assert_eq!(look(&bus(&[":1.2", WATCHER, "org.kde.StatusNotifierHost-2792-1"], None, &[])), Some(true));
        assert_eq!(look(&bus(&[WATCHER, "org.freedesktop.StatusNotifierHost-77"], None, &[])), Some(true));
        // No such name (GNOME's extension has none): what the watcher says counts.
        assert_eq!(look(&bus(&[WATCHER], Some(true), &[(WATCHER, ":1.9")])), Some(true));
        assert_eq!(look(&bus(&[WATCHER], Some(false), &[])), Some(false));
        assert_eq!(look(&bus(&["org.example.Other", "org.kde.StatusNotifierHost-5"], None, &[])), Some(false), "nobody keeps the icons");
        // KDE's own watcher says "yes" also with nothing there to show the icons.
        for kded in ["org.kde.kded6", "org.kde.kded5"] {
            assert_eq!(look(&bus(&[WATCHER, kded], Some(true), &[(WATCHER, ":1.9"), (kded, ":1.9")])), None, "{kded}");
            assert_eq!(look(&bus(&[WATCHER, kded], Some(true), &[(WATCHER, ":1.9"), (kded, ":1.4")])), Some(true), "{kded} runs, but another program keeps the icons");
            assert_eq!(look(&bus(&[WATCHER, kded], Some(true), &[(WATCHER, ":1.9")])), None, "{kded}: not certain is never \"none\"");
        }
        assert_eq!(look(&bus(&[WATCHER], None, &[])), None);
        assert_eq!(look(&FakeRunner::new().reply(&["/usr/bin/busctl"], 0, b"junk", b"")), None);
        assert_eq!(look(&FakeRunner::new().reply(&["/usr/bin/busctl"], 1, b"", b"Failed to connect to bus")), None);
    }

    /// A bus where every answer takes as long as it may (at most a tenth of a second here).
    struct Slow(Mutex<Vec<Duration>>);

    impl Runner for Slow {
        fn run(&self, argv: &[String]) -> std::io::Result<crate::runner::Output> {
            panic!("{argv:?} has no time limit");
        }
        fn stream(&self, argv: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
            panic!("{argv:?} has no time limit");
        }
        fn run_with(&self, _: &[String], opts: &crate::runner::RunOpts) -> std::io::Result<crate::runner::Output> {
            self.0.lock().unwrap().push(opts.timeout);
            std::thread::sleep(Duration::from_millis(100));
            let names = serde_json::json!({"type": "as", "data": [[WATCHER]]}).to_string();
            Ok(crate::runner::Output { status: 0, stdout: names.into_bytes(), stderr: vec![] })
        }
    }

    #[test]
    fn the_whole_look_has_one_time_limit() {
        assert_eq!(look(&crate::runner::Stuck), None);
        let slow = Slow(Mutex::default());
        look(&slow);
        let given = slow.0.lock().unwrap().clone();
        assert!(given.len() >= 2 && given[0] <= LOOK_LIMIT && given.windows(2).all(|w| w[1] + Duration::from_millis(90) <= w[0]), "each question gets only what is left: {given:?}");
    }

    #[test]
    fn it_remembers_when_a_tray_that_was_there_left() {
        let (t, now, s) = (Tray::default(), Instant::now(), Duration::from_secs);
        assert_eq!((t.there(), t.ever(), t.gone_for(now)), (None, false, None));
        t.note(Some(false), now);
        assert_eq!((t.there(), t.ever(), t.gone_for(now + s(9))), (Some(false), false, None), "never there: it did not leave");
        t.note(Some(true), now + s(10));
        t.note(Some(false), now + s(20));
        t.note(Some(false), now + s(25));
        t.note(None, now + s(26));
        assert_eq!((t.there(), t.ever(), t.gone_for(now + s(50))), (Some(false), true, Some(s(30))), "counted from when it left");
        t.note(Some(true), now + s(51));
        assert_eq!((t.there(), t.gone_for(now + s(52))), (Some(true), None));
    }
}
