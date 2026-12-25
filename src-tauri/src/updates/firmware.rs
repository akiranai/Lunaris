//! Firmware updates that fwupd knows of. Shown only: `fwupdmgr get-updates` and `get-remotes` read what is on
//! this PC already; nothing is downloaded or installed. No id or serial number of a device is read out of the
//! answer. An answer that cannot be understood is "not known", never "nothing waiting".

use crate::runner::{RunOpts, Runner, DEFAULT_MAX_OUTPUT};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const FWUPDMGR: &str = "/usr/bin/fwupdmgr";
pub const FILE: &str = "firmware.json";
/// Opening Updates asks again after this long.
pub const OPEN_EVERY_S: i64 = 3600;
/// The card asks on its own this often; after an answer that told nothing, a day.
pub const CARD_EVERY_S: i64 = 7 * 86_400;
const RETRY_S: i64 = 86_400;
/// The first look for the card waits this long after start-up.
pub const FIRST_AFTER_S: i64 = 360;
/// A list older than this is said to be old.
pub const OLD_S: i64 = 30 * 86_400;
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub device: String,
    pub installed: Option<String>,
    pub new: String,
    pub what: Option<String>,
    pub urgency: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// The answer and the date of its list were read.
    Ok,
    /// No firmware list has ever been downloaded.
    NoList,
    NotKnown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub state: State,
    pub items: Vec<Item>,
    /// The date of the list the answer is from.
    pub list_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View {
    #[serde(flatten)]
    pub answer: Answer,
    /// The list is more than 30 days old.
    pub old: bool,
}

fn clean(v: Option<&Value>, max: usize) -> Option<String> {
    let s: String = v?.as_str()?.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// The waiting updates, or `None` when the answer does not have the expected shape.
pub fn parse_updates(text: &str) -> Option<Vec<Item>> {
    let v: Value = serde_json::from_str(text).ok()?;
    if v.get("Error").is_some() {
        return None;
    }
    let mut out = Vec::new();
    for d in v.get("Devices")?.as_array()?.iter().take(50) {
        let newest = d.get("Releases")?.as_array()?.first()?;
        out.push(Item {
            device: clean(d.get("Name"), 80)?,
            installed: clean(d.get("Version"), 60),
            new: clean(newest.get("Version"), 60)?,
            what: clean(d.get("Summary"), 140).or_else(|| clean(newest.get("Summary"), 140)),
            urgency: clean(newest.get("Urgency"), 10).filter(|u| ["low", "medium", "high", "critical"].contains(&u.as_str())),
        });
    }
    Some(out)
}

#[derive(Debug, PartialEq)]
pub enum List {
    At(i64),
    Never,
    /// No list that is downloaded is switched on, or the answer was not understood.
    Unknown,
}

/// The date of the newest downloaded list among those switched on.
pub fn parse_list(text: &str, now_s: i64) -> List {
    let Some(remotes) = serde_json::from_str::<Value>(text).ok().and_then(|v| v.get("Remotes")?.as_array().cloned()) else { return List::Unknown };
    let downloaded: Vec<&Value> = remotes.iter().filter(|r| r.get("Kind").and_then(Value::as_str) == Some("download") && r.get("Enabled").and_then(Value::as_bool) == Some(true)).collect();
    if downloaded.is_empty() {
        return List::Unknown;
    }
    // A list never fetched has no time, or all bits set.
    let newest = downloaded.iter().filter_map(|r| r.get("Mtime").and_then(Value::as_i64)).filter(|t| *t > 0 && *t <= now_s + 86_400).max();
    newest.map_or(List::Never, List::At)
}

fn answer(items: Option<Vec<Item>>, list: List) -> Answer {
    let list_at = match list {
        List::At(t) => Some(t),
        _ => None,
    };
    match items {
        None => Answer { state: State::NotKnown, items: Vec::new(), list_at },
        Some(items) if !items.is_empty() => Answer { state: State::Ok, items, list_at },
        Some(items) => {
            let state = match list {
                List::At(_) => State::Ok,
                List::Never => State::NoList,
                List::Unknown => State::NotKnown,
            };
            Answer { state, items, list_at }
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Kept {
    asked_at: i64,
    /// The times of fwupd's history and list files when it was asked: a change makes the answer stale.
    stamp: Vec<i64>,
    answer: Answer,
}

pub struct Firmware {
    program: PathBuf,
    watched: Vec<PathBuf>,
    file: PathBuf,
    runner: Arc<dyn Runner>,
    kept: Mutex<Option<Kept>>,
    /// Held while fwupd is being asked, so that two never ask at once.
    asking: Mutex<()>,
    first_tick: Mutex<Option<i64>>,
    flight: Arc<AtomicBool>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Firmware {
    /// `fwupd_state` is fwupd's own folder (`/var/lib/fwupd`); `file` keeps the last answer.
    pub fn new(program: PathBuf, fwupd_state: PathBuf, file: PathBuf, runner: Arc<dyn Runner>) -> Firmware {
        let kept = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok());
        let watched = vec![fwupd_state.join("pending.db"), fwupd_state.join("metadata/lvfs/firmware.xml.zst")];
        Firmware { program, watched, file, runner, kept: Mutex::new(kept), asking: Mutex::new(()), first_tick: Mutex::new(None), flight: Arc::default() }
    }

    fn here(&self) -> bool {
        self.program.exists()
    }

    fn stamp(&self) -> Vec<i64> {
        self.watched.iter().map(|p| super::pacmanlog::stamp_of(p).map_or(0, |s| s.1)).collect()
    }

    fn run(&self, args: &[&str]) -> Option<String> {
        let argv: Vec<String> = std::iter::once(self.program.to_string_lossy().into_owned()).chain(args.iter().map(|a| a.to_string())).collect();
        let env = [("LC_ALL", "C.UTF-8")];
        let o = self.runner.run_with(&argv, &RunOpts { stdin: &[], cwd: None, env: &env, clear_env: false, timeout: TIMEOUT, cancel: None, max_output: DEFAULT_MAX_OUTPUT }).ok()?;
        // 2 is fwupd's "nothing to do"; the answer is still read from what it printed.
        (o.status == 0 || o.status == 2).then(|| String::from_utf8_lossy(&o.stdout).into_owned())
    }

    fn ask(&self, now_s: i64) {
        let items = self.run(&["get-updates", "--json", "--no-metadata-check", "--no-unreported-check", "--no-remote-check", "--no-authenticate"]).and_then(|t| parse_updates(&t));
        let list = self.run(&["get-remotes", "--json", "--no-unreported-check", "--no-remote-check"]).map_or(List::Unknown, |t| parse_list(&t, now_s));
        // Taken after asking: fwupd may create its files while it answers.
        let kept = Kept { asked_at: now_s, stamp: self.stamp(), answer: answer(items, list) };
        // Losing the file only means asking again.
        let _ = serde_json::to_vec(&kept).map_err(std::io::Error::other).and_then(|b| std::fs::write(&self.file, b));
        *lock(&self.kept) = Some(kept);
    }

    /// The kept answer, when it still holds: not older than `max_age`, and fwupd's files as they were.
    fn kept(&self, now_s: i64, max_age: i64) -> Option<Answer> {
        let stamp = self.stamp();
        lock(&self.kept).as_ref().filter(|k| now_s >= k.asked_at && now_s - k.asked_at < max_age && k.stamp == stamp).map(|k| k.answer.clone())
    }

    /// For the Updates part (call from a worker): asks at most once an hour, and not while `blocked` (a game).
    /// `None`: this PC has no fwupd.
    pub fn view(&self, now_s: i64, blocked: bool) -> Option<View> {
        if !self.here() {
            return None;
        }
        let _one = lock(&self.asking);
        if !blocked && self.kept(now_s, OPEN_EVERY_S).is_none() {
            self.ask(now_s);
        }
        let answer = self.kept(now_s, CARD_EVERY_S + RETRY_S).unwrap_or(Answer { state: State::NotKnown, items: Vec::new(), list_at: None });
        let old = answer.list_at.is_some_and(|t| now_s - t > OLD_S);
        Some(View { answer, old })
    }

    /// Whether the weekly look is due.
    fn due(&self, now_s: i64) -> bool {
        let first = *lock(&self.first_tick).get_or_insert(now_s);
        if now_s >= first && now_s - first < FIRST_AFTER_S {
            return false;
        }
        match self.kept(now_s, CARD_EVERY_S) {
            None => true,
            Some(a) => a.state != State::Ok && self.kept(now_s, RETRY_S).is_none(),
        }
    }

    /// Called on every sampler tick.
    pub fn tick(self: &Arc<Self>, now_s: i64, blocked: bool) {
        if blocked || !self.here() || !self.due(now_s) {
            return;
        }
        let Some(flight) = crate::worker::Flight::take(&self.flight) else { return };
        let me = self.clone();
        crate::worker::spawn("firmware-check", move || {
            let _flight = flight;
            let _one = lock(&me.asking);
            me.ask(now_s);
        });
    }

    /// For the card: the devices an update waits for, from an answer that still holds. Runs nothing.
    pub fn waiting(&self, now_s: i64) -> Vec<String> {
        if !self.here() {
            return Vec::new();
        }
        self.kept(now_s, CARD_EVERY_S + RETRY_S).map(|a| a.items.into_iter().map(|i| i.device).collect()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    const NOW: i64 = 1_800_000_000;
    const ONE: &str = r#"{"Devices":[{"Name":"Example SSD","DeviceId":"abc123","Serial":"S3CR3T","Guid":["g"],"Version":"1.0","Summary":"NVM Express solid state drive","Releases":[{"Version":"1.2","Summary":"later","Urgency":"high"},{"Version":"1.1"}]}]}"#;
    const NONE: &str = "{\n  \"Devices\": [\n  ]\n}\n";

    fn remotes(mtime: i64) -> String {
        format!(r#"{{"Remotes":[{{"Id":"vendor-directory","Kind":"directory","Enabled":true,"Mtime":{NOW}}},{{"Id":"lvfs-testing","Kind":"download","Enabled":false,"Mtime":{NOW}}},{{"Id":"lvfs","Kind":"download","Enabled":true,"Mtime":{mtime}}}]}}"#)
    }

    #[test]
    fn an_update_is_read_without_ids_or_serial_numbers() {
        let items = parse_updates(ONE).unwrap();
        assert_eq!(items, [Item { device: "Example SSD".into(), installed: Some("1.0".into()), new: "1.2".into(), what: Some("NVM Express solid state drive".into()), urgency: Some("high".into()) }]);
        let out = serde_json::to_string(&items).unwrap();
        assert!(!out.contains("abc123") && !out.contains("S3CR3T"));
    }

    #[test]
    fn what_cannot_be_understood_is_not_known_never_nothing() {
        for bad in ["", "No updates available", "{}", r#"{"Devices":{}}"#, r#"{"Devices":[{"Name":"x"}]}"#, r#"{"Devices":[{"Releases":[{"Version":"1"}]}]}"#, r#"{"Error":{"Message":"x"},"Devices":[]}"#] {
            assert_eq!(parse_updates(bad), None, "{bad}");
            assert_eq!(answer(parse_updates(bad), List::At(NOW)).state, State::NotKnown);
        }
        assert_eq!(answer(parse_updates(NONE), List::Unknown).state, State::NotKnown);
    }

    #[test]
    fn the_date_of_the_list_comes_from_the_downloaded_lists_that_are_on() {
        assert_eq!(parse_list(&remotes(NOW - 100), NOW), List::At(NOW - 100));
        assert_eq!(parse_list(&remotes(-1), NOW), List::Never);
        assert_eq!(parse_list(r#"{"Remotes":[]}"#, NOW), List::Unknown);
        assert_eq!(parse_list("nonsense", NOW), List::Unknown);
        assert_eq!(answer(parse_updates(NONE), List::Never).state, State::NoList, "no list was ever fetched: nothing is claimed");
    }

    struct Pc {
        dir: tempfile::TempDir,
        fw: Arc<Firmware>,
    }

    fn pc(updates: &str, status: i32) -> Pc {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("fwupdmgr");
        std::fs::write(&program, "").unwrap();
        let p = program.to_str().unwrap();
        let runner = FakeRunner::new()
            .reply(&[p, "get-updates", "--json", "--no-metadata-check", "--no-unreported-check", "--no-remote-check", "--no-authenticate"], status, updates.as_bytes(), b"")
            .reply(&[p, "get-remotes", "--json", "--no-unreported-check", "--no-remote-check"], 0, remotes(NOW - 40 * 86_400).as_bytes(), b"");
        let fw = Arc::new(Firmware::new(program, dir.path().to_path_buf(), dir.path().join(FILE), Arc::new(runner)));
        Pc { dir, fw }
    }

    #[test]
    fn the_view_says_an_old_list_is_old_and_the_answer_is_kept() {
        let t = pc(ONE, 0);
        let v = t.fw.view(NOW, false).unwrap();
        assert_eq!((v.answer.state, v.answer.items.len(), v.old), (State::Ok, 1, true));
        assert_eq!(t.fw.waiting(NOW), ["Example SSD"]);
        let again = Firmware::new(t.dir.path().join("fwupdmgr"), t.dir.path().to_path_buf(), t.dir.path().join(FILE), Arc::new(FakeRunner::new()));
        assert_eq!(again.waiting(NOW + 3 * 86_400), ["Example SSD"], "still known after Lunaris starts again");
        assert!(again.waiting(NOW + 9 * 86_400).is_empty(), "too old to speak of");
        // fwupd did something since (an update, a new list): the answer no longer holds.
        std::fs::write(t.dir.path().join("pending.db"), "x").unwrap();
        assert!(again.waiting(NOW + 60).is_empty());
        std::fs::remove_file(t.dir.path().join("fwupdmgr")).unwrap();
        assert!(t.fw.view(NOW, false).is_none(), "no fwupd, no part");
    }

    #[test]
    fn nothing_is_asked_during_a_game() {
        let t = pc(ONE, 0);
        assert_eq!(t.fw.view(NOW, true).unwrap().answer.state, State::NotKnown);
        t.fw.tick(NOW, true);
        t.fw.tick(NOW + 1000, true);
        assert!(t.fw.waiting(NOW + 1000).is_empty());
    }

    #[test]
    fn the_weekly_look_waits_after_start_up_and_asks_again_a_day_after_no_answer() {
        let t = pc(ONE, 0);
        assert!(!t.fw.due(NOW));
        assert!(t.fw.due(NOW + FIRST_AFTER_S));
        t.fw.ask(NOW + FIRST_AFTER_S);
        assert!(!t.fw.due(NOW + CARD_EVERY_S));
        assert!(t.fw.due(NOW + FIRST_AFTER_S + CARD_EVERY_S));
        let t = pc("garbage", 1);
        t.fw.due(NOW);
        t.fw.ask(NOW);
        assert!(!t.fw.due(NOW + RETRY_S - 1));
        assert!(t.fw.due(NOW + RETRY_S));
    }

    /// fwupd that writes its history file while it answers, as on a first look.
    struct Writes(FakeRunner, PathBuf);
    impl Runner for Writes {
        fn run(&self, argv: &[String]) -> std::io::Result<crate::runner::Output> {
            self.0.run(argv)
        }
        fn run_with(&self, argv: &[String], opts: &RunOpts) -> std::io::Result<crate::runner::Output> {
            std::fs::write(&self.1, "x")?;
            self.0.run_with(argv, opts)
        }
        fn stream(&self, argv: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
            self.0.stream(argv)
        }
    }

    #[test]
    fn an_answer_is_kept_when_fwupd_writes_its_files_while_asked() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("fwupdmgr");
        std::fs::write(&program, "").unwrap();
        let p = program.to_str().unwrap();
        let fake = FakeRunner::new()
            .reply(&[p, "get-updates", "--json", "--no-metadata-check", "--no-unreported-check", "--no-remote-check", "--no-authenticate"], 0, ONE.as_bytes(), b"")
            .reply(&[p, "get-remotes", "--json", "--no-unreported-check", "--no-remote-check"], 0, remotes(NOW).as_bytes(), b"");
        let runner = Writes(fake, dir.path().join("pending.db"));
        let fw = Firmware::new(program, dir.path().to_path_buf(), dir.path().join(FILE), Arc::new(runner));
        assert_eq!(fw.view(NOW, false).unwrap().answer.state, State::Ok);
        assert_eq!(fw.waiting(NOW), ["Example SSD"]);
    }
}
