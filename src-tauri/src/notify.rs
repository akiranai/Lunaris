//! Delivering alerts: a desktop notification, plus a sound for "not good".

use crate::alerts::{AlertEvent, Kind, Level};
use crate::config::{Config, State};
use crate::paths::Paths;
use crate::runner::Runner;
use std::path::{Path, PathBuf};

/// One thing the Overview says is worth a look.
#[derive(Clone, PartialEq, Debug, serde::Serialize)]
pub struct Look {
    pub id: String,
    pub text: String,
    pub page: String,
}

pub trait Notifier: Send + Sync {
    /// `silent`: the desktop is asked for no sound of its own. Returns whether the notification service took it.
    fn notify(&self, title: &str, body: &str, critical: bool, silent: bool) -> bool;
}

/// The desktop notification service, under the name "Lunaris".
pub struct DesktopNotifier;

impl Notifier for DesktopNotifier {
    fn notify(&self, title: &str, body: &str, critical: bool, silent: bool) -> bool {
        let mut n = notify_rust::Notification::new();
        n.appname("Lunaris").summary(title).body(body);
        n.urgency(if critical { notify_rust::Urgency::Critical } else { notify_rust::Urgency::Normal });
        if silent {
            n.hint(notify_rust::Hint::SuppressSound(true));
        }
        // No notification service running is not worth an error.
        n.show().is_ok()
    }
}

/// Which bundled sound belongs to a kind of alert.
pub fn sound_for(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::DiskFull => Some("disk"),
        Kind::CpuHot | Kind::GpuHot | Kind::DriveHot => Some("heat"),
        Kind::MemoryFull => Some("memory"),
        Kind::Crash | Kind::AfterUpdate => None,
        Kind::Health | Kind::LaptopBattery => Some("health"),
    }
}

/// A sound the owner put in `~/.config/lunaris/sounds` wins over the bundled one.
pub fn sound_path(name: &str, paths: &Paths, bundled_dir: &Path) -> PathBuf {
    let own = paths.config_dir.join("sounds").join(format!("{name}.wav"));
    if own.is_file() {
        own
    } else {
        bundled_dir.join(format!("{name}.wav"))
    }
}

/// The first folder that really holds sound files; an empty one must not hide the next.
fn first_with_sounds(candidates: &[PathBuf]) -> Option<PathBuf> {
    let has_wav = |d: &PathBuf| std::fs::read_dir(d).is_ok_and(|rd| rd.flatten().any(|e| e.path().extension().is_some_and(|x| x == "wav")));
    candidates.iter().find(|d| has_wav(d)).cloned()
}

/// Where the bundled sounds are: next to an installed copy, in the user's
/// share folder, or (development builds only) in the repository.
pub fn bundled_sounds_dir(paths: &Paths) -> PathBuf {
    let mut candidates = Vec::new();
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        candidates.push(dir.join("../share/lunaris/sounds"));
    }
    candidates.push(paths.home.join(".local/share/lunaris/sounds"));
    #[cfg(debug_assertions)]
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../packaging/sounds"));
    first_with_sounds(&candidates).unwrap_or_else(|| paths.home.join(".local/share/lunaris/sounds"))
}

#[allow(clippy::too_many_arguments)]
/// `quiet`: in the quiet hours nothing makes a sound, and news of a failing drive stays on the screen until seen.
/// Returns whether the notification appeared.
pub fn deliver(ev: &AlertEvent, cfg: &Config, state: &State, now_s: i64, quiet: bool, out: &dyn Notifier, runner: &dyn Runner, paths: &Paths, bundled: &Path) -> bool {
    if state.muted_until(now_s).is_some() {
        return false;
    }
    let alarm = ev.level == Level::Alarm;
    let shown = out.notify(&ev.title, &ev.body, alarm || (quiet && ev.kind == Kind::Health), quiet);
    // A drive getting worse always has its sound, also when it is "keep an eye on it".
    if !(alarm || ev.kind == Kind::Health) || !cfg.sounds_enabled || quiet {
        return shown;
    }
    if let Some(name) = sound_for(ev.kind) {
        let path = sound_path(name, paths, bundled);
        let argv: Vec<String> = ["pw-play".to_string(), "--volume".into(), cfg.sound_volume.to_string(), path.to_string_lossy().into_owned()].into();
        // A missing pw-play means silent alerts, not an error.
        let _ = runner.run(&argv);
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Rec(Mutex<Vec<(String, String, bool)>>);
    impl Notifier for Rec {
        fn notify(&self, t: &str, b: &str, c: bool, _: bool) -> bool {
            self.0.lock().unwrap().push((t.into(), b.into(), c));
            true
        }
    }

    fn ev(kind: Kind, level: Level) -> AlertEvent {
        AlertEvent { kind, level, subject: "x".into(), value: 99.0, title: "T".into(), body: "B".into() }
    }

    fn run(e: &AlertEvent, cfg: &Config, st: &State, now: i64, paths: &Paths) -> (Rec, FakeRunner) {
        let rec = Rec::default();
        let fr = FakeRunner::new().reply(&["pw-play"], 0, b"", b"");
        deliver(e, cfg, st, now, false, &rec, &fr, paths, Path::new("/bundled"));
        (rec, fr)
    }

    fn paths() -> (tempfile::TempDir, Paths) {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        (d, p)
    }

    #[test]
    fn muted_delivers_nothing() {
        let (_d, p) = paths();
        let st = State { mute_until: 1000, ..State::default() };
        let (rec, fr) = run(&ev(Kind::DiskFull, Level::Alarm), &Config::default(), &st, 999, &p);
        assert!(rec.0.lock().unwrap().is_empty());
        assert!(fr.calls().is_empty());
        let (rec, _) = run(&ev(Kind::DiskFull, Level::Alarm), &Config::default(), &st, 1000, &p);
        assert_eq!(rec.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn notice_has_no_sound() {
        let (_d, p) = paths();
        let (rec, fr) = run(&ev(Kind::DiskFull, Level::Notice), &Config::default(), &State::default(), 5, &p);
        assert_eq!(rec.0.lock().unwrap().as_slice(), [("T".to_string(), "B".to_string(), false)]);
        assert!(fr.calls().is_empty());
    }

    #[test]
    fn alarm_plays_matching_sound() {
        let (_d, p) = paths();
        let (rec, fr) = run(&ev(Kind::GpuHot, Level::Alarm), &Config::default(), &State::default(), 5, &p);
        assert!(rec.0.lock().unwrap()[0].2, "critical");
        assert_eq!(fr.calls(), vec![vec!["pw-play", "--volume", "0.6", "/bundled/heat.wav"]]);
    }

    #[test]
    fn sounds_disabled_still_notifies() {
        let (_d, p) = paths();
        let cfg = Config { sounds_enabled: false, ..Config::default() };
        let (rec, fr) = run(&ev(Kind::MemoryFull, Level::Alarm), &cfg, &State::default(), 5, &p);
        assert_eq!(rec.0.lock().unwrap().len(), 1);
        assert!(fr.calls().is_empty());
    }

    #[test]
    fn user_override_wins() {
        let (_d, p) = paths();
        let own = p.config_dir.join("sounds");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("disk.wav"), b"x").unwrap();
        assert_eq!(sound_path("disk", &p, Path::new("/b")), own.join("disk.wav"));
        assert_eq!(sound_path("heat", &p, Path::new("/b")), Path::new("/b/heat.wav"));
    }

    #[test]
    fn empty_sound_dir_does_not_shadow_the_next() {
        let d = tempfile::tempdir().unwrap();
        let (empty, full) = (d.path().join("empty"), d.path().join("full"));
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::create_dir_all(&full).unwrap();
        std::fs::write(full.join("disk.wav"), b"x").unwrap();
        assert_eq!(first_with_sounds(&[d.path().join("missing"), empty.clone(), full.clone()]), Some(full));
        assert_eq!(first_with_sounds(&[empty]), None);
    }

    #[test]
    fn crash_has_no_sound() {
        assert_eq!(sound_for(Kind::Crash), None);
        let (_d, p) = paths();
        let (rec, fr) = run(&ev(Kind::Crash, Level::Alarm), &Config::default(), &State::default(), 5, &p);
        assert_eq!(rec.0.lock().unwrap().len(), 1);
        assert!(fr.calls().is_empty());
        assert_eq!(sound_for(Kind::DiskFull), Some("disk"));
        assert_eq!(sound_for(Kind::CpuHot), Some("heat"));
        assert_eq!(sound_for(Kind::DriveHot), Some("heat"));
        assert_eq!(sound_for(Kind::MemoryFull), Some("memory"));
    }

    #[test]
    fn missing_pw_play_is_not_an_error() {
        let (_d, p) = paths();
        let rec = Rec::default();
        let fr = FakeRunner::new(); // every call fails with NotFound
        deliver(&ev(Kind::DiskFull, Level::Alarm), &Config::default(), &State::default(), 5, false, &rec, &fr, &p, Path::new("/b"));
        assert_eq!(rec.0.lock().unwrap().len(), 1);
        assert_eq!(fr.calls().len(), 1);
    }
}
