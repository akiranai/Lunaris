use super::*;
use std::os::unix::net::UnixListener;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};

const ME: u32 = 4242;

/// The answers as three versions of Hyprland give them, cut to what tells anything here.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Version {
    V40,
    V50,
    V57,
}
use Version::*;
const ALL: [Version; 3] = [V40, V50, V57];

fn space(v: Version, name: &str) -> String {
    let special = name.starts_with("special");
    let id = name.parse::<i64>().unwrap_or(-name.bytes().map(i64::from).sum::<i64>());
    match (v, name) {
        (V57, "") => r#"{"address": "", "type": "", "name": ""}"#.into(),
        (V57, n) if n.parse::<i64>().is_ok() => format!(r#"{{"address": "{n}", "id": {n}, "type": "normal", "name": "{n}"}}"#),
        (V57, n) => format!(r#"{{"address": "{n}", "type": "{}", "name": "{n}"}}"#, if special { "special" } else { "named" }),
        (_, "") => r#"{"id": 0, "name": ""}"#.into(),
        (_, n) => format!(r#"{{"id": {id}, "name": "{n}"}}"#),
    }
}

#[derive(Clone)]
struct Win {
    pid: u32,
    title: &'static str,
    on: &'static str,
    full: u8,
    floating: bool,
    pinned: bool,
    above: bool,
    /// More fields; one that is there already is said anew.
    more: &'static str,
}

fn win(pid: u32, on: &'static str) -> Win {
    Win { pid, title: if pid == ME { "Lunaris" } else { "Example" }, on, full: 0, floating: false, pinned: false, above: false, more: "" }
}

fn clients(v: Version, all: &[Win]) -> String {
    let one = |w: &Win| {
        let full = match v {
            V40 => format!(r#""fullscreen": {}, "fullscreenMode": {}, "fakeFullscreen": false"#, w.full > 0, u8::from(w.full == 1)),
            V50 => format!(r#""fullscreen": {}, "fullscreenClient": {}"#, w.full, w.full),
            V57 => format!(r#""fullscreen": {}, "fullscreenClient": 0, "fullscreenHandler": "default", "allowedOverFullscreen": {}"#, w.full, w.above),
        };
        format!(r#"{{"address": "0x55d0c0de{:04x}", "mapped": true, "hidden": false, "workspace": {}, "floating": {}, "monitor": 0, "class": "example", "title": "{}", "pid": {}, "pinned": {}, {full}, "grouped": []{}}}"#, w.pid, space(v, w.on), w.floating, w.title, w.pid, w.pinned, w.more)
    };
    format!("[{}]", all.iter().map(one).collect::<Vec<_>>().join(", "))
}

/// The screens, each with the workspace on it and the special one that is open there ("" for none).
fn monitors(v: Version, all: &[(&str, &str)]) -> String {
    let one = |(i, (on, special)): (usize, &(&str, &str))| format!(r#"{{"id": {i}, "name": "DP-{i}", "activeWorkspace": {}, "specialWorkspace": {}, "focused": {}, "dpmsStatus": true, "disabled": false}}"#, space(v, on), space(v, special), i == 0);
    format!("[{}]", all.iter().enumerate().map(one).collect::<Vec<_>>().join(", "))
}

fn look(v: Version, w: &[Win], m: &[(&str, &str)]) -> Option<bool> {
    seen(&clients(v, w), &monitors(v, m), ME)
}

#[test]
fn a_window_is_seen_while_its_workspace_is_on_any_screen() {
    for v in ALL {
        let own = [win(ME, "3"), win(7, "1"), win(8, "3")];
        assert_eq!(look(v, &own, &[("3", "")]), Some(true), "{v:?}");
        assert_eq!(look(v, &own, &[("1", ""), ("3", "")]), Some(true), "on the other screen: {v:?}");
        assert_eq!(look(v, &own, &[("1", ""), ("2", "")]), Some(false), "{v:?}");
        let named = [win(ME, "music")];
        assert_eq!((look(v, &named, &[("music", "")]), look(v, &named, &[("1", "")])), (Some(true), Some(false)), "{v:?}");
        // A special workspace is seen while it is open, and hides nothing that lies under it.
        let special = [win(ME, "special:notes"), win(7, "1")];
        assert_eq!((look(v, &special, &[("1", "")]), look(v, &special, &[("1", "special:notes")]), look(v, &special, &[("1", "special:other")])), (Some(false), Some(true), Some(false)), "{v:?}");
        assert_eq!(look(v, &own, &[("3", "special:notes")]), Some(true), "{v:?}");
    }
}

#[test]
fn another_window_in_full_screen_covers_it_on_its_own_screen_only() {
    for v in ALL {
        let with = |other: Win| look(v, &[win(ME, "3"), other], &[("3", ""), ("1", "")]);
        for full in [1, 2] {
            assert_eq!(with(Win { full, ..win(7, "3") }), Some(false), "{full} {v:?}");
            assert_eq!(with(Win { full, ..win(7, "1") }), Some(true), "on the other screen: {full} {v:?}");
            assert_eq!(with(Win { full, ..win(7, "5") }), Some(true), "on no screen: {full} {v:?}");
        }
        assert_eq!(look(v, &[Win { full: 2, ..win(ME, "3") }, win(7, "3")], &[("3", "")]), Some(true), "Lunaris itself is in full screen: {v:?}");
        // One in full screen on the special workspace that lies over it may be see-through: only windows of its own
        // workspace are faded out for it.
        for full in [1, 2] {
            assert_eq!(look(v, &[win(ME, "3"), Win { full, ..win(7, "special:game") }], &[("3", "special:game")]), Some(true), "{full} {v:?}");
            assert_eq!(look(v, &[win(ME, "special:game"), Win { full, ..win(7, "special:game") }], &[("3", "special:game")]), Some(false), "{full} {v:?}");
        }
        assert_eq!(look(v, &[win(ME, "special:notes"), Win { full: 2, ..win(7, "3") }], &[("3", "special:notes")]), Some(true), "{v:?}");
        // Pinned: on every workspace, above all.
        assert_eq!(look(v, &[Win { pinned: true, floating: true, ..win(ME, "3") }, Win { full: 2, ..win(7, "1") }], &[("1", "")]), Some(true), "{v:?}");
    }
    // A floating one may lie above the window in full screen. Where that is not said, it counts as seen.
    let floats = |v, above| look(v, &[Win { floating: true, above, ..win(ME, "3") }, Win { full: 2, ..win(7, "3") }], &[("3", "")]);
    assert_eq!((floats(V57, true), floats(V57, false), floats(V50, false), floats(V40, false)), (Some(true), Some(false), Some(true), Some(true)));
}

#[test]
fn a_window_that_only_says_full_screen_hides_nothing() {
    let beside = |v, floating, full, more| look(v, &[Win { floating, ..win(ME, "3") }, Win { full, more, ..win(7, "3") }], &[("3", "")]);
    for full in [1, 2] {
        for floating in [false, true] {
            assert_eq!(beside(V57, floating, full, ""), Some(false), "the ordinary one does: {full}");
            // The scrolling layout keeps the word for a column that was scrolled out of view.
            assert_eq!(beside(V57, floating, full, r#", "fullscreenHandler": "scrolling""#), Some(true), "{full} {floating}");
            assert_eq!(beside(V57, floating, full, r#", "fullscreenHandler": "unknown""#), Some(true), "{full} {floating}");
        }
        for v in ALL {
            // A tab at the back of its group, or a window that another one swallowed.
            assert_eq!(beside(v, false, full, r#", "hidden": true"#), Some(true), "{full} {v:?}");
            // On its way out, or not there yet.
            assert_eq!(beside(v, false, full, r#", "mapped": false"#), Some(true), "{full} {v:?}");
        }
        assert_eq!(beside(V57, false, full, r#", "visible": false"#), Some(true), "{full}");
        assert_eq!(beside(V40, false, full, r#", "fakeFullscreen": true"#), Some(true), "{full}");
        // The desktop's own word that this window stays above, also for one that does not float.
        assert_eq!(look(V57, &[Win { above: true, ..win(ME, "3") }, Win { full, ..win(7, "3") }], &[("3", "")]), Some(true), "{full}");
    }
    // One that really covers it beside one that does not.
    let both = [win(ME, "3"), Win { full: 2, more: r#", "hidden": true"#, ..win(7, "3") }, Win { full: 2, ..win(8, "3") }];
    assert_eq!(look(V57, &both, &[("3", "")]), Some(false));
}

#[test]
fn the_mini_window_is_not_it_and_what_is_not_known_is_not_guessed() {
    for v in ALL {
        let mini = |title| Win { title, pinned: true, floating: true, ..win(ME, "1") };
        assert_eq!(look(v, &[mini("Lunaris mini"), win(ME, "3")], &[("1", "")]), Some(false), "{v:?}");
        assert_eq!(look(v, &[mini("Lunaris mini moon"), win(ME, "3")], &[("3", "")]), Some(true), "{v:?}");
        assert_eq!(look(v, &[mini("Lunaris mini")], &[("1", "")]), None, "only the mini window: {v:?}");
        assert_eq!(look(v, &[win(7, "1")], &[("1", "")]), None, "none of its own: {v:?}");
        // Two of its own: one that is seen is enough.
        assert_eq!(look(v, &[win(ME, "3"), win(ME, "1")], &[("1", "")]), Some(true), "{v:?}");
        assert_eq!(look(v, &[win(ME, "3")], &[]), None, "no screen at all: {v:?}");
    }
    let (c, m) = (clients(V57, &[win(ME, "3")]), monitors(V57, &[("1", "")]));
    for bad in ["", "unknown request", "{}", "null", "[1, 2"] {
        assert_eq!((seen(bad, &m, ME), seen(&c, bad, ME)), (None, None), "{bad}");
    }
    assert_eq!(seen(&c, r#"[{"id": 0, "name": "DP-1"}]"#, ME), None, "a screen that does not say what is on it");
    assert_eq!(seen(&c.replace("workspace", "place"), &m, ME), None, "a later version with other names");
    assert_eq!(seen(&c.replace(r#""mapped": true"#, r#""mapped": false"#), &m, ME), None, "not there yet");
    let off = m.replace(r#""disabled": false"#, r#""disabled": true"#);
    assert_eq!(seen(&c, &off, ME), None);
}

#[test]
fn only_events_about_windows_workspaces_and_screens_count() {
    for line in ["workspace>>3", "workspacev2>>3,3", "focusedmon>>DP-1,3", "activespecial>>special:notes,DP-1", "activespecial>>,DP-1", "moveworkspace>>3,DP-2", "openwindow>>55d0c0de,3,example,Example", "closewindow>>55d0c0de", "movewindow>>55d0c0de,4", "fullscreen>>1", "pin>>55d0c0de,1", "monitorremoved>>DP-2", "monitoraddedv2>>1,DP-2,Example", "configreloaded>>", "somethingnew>>1"] {
        assert!(matters(line), "{line}");
    }
    for line in ["windowtitle>>55d0c0de", "windowtitlev2>>55d0c0de,workspace>>3", "activewindow>>example,Example", "activewindowv2>>55d0c0de", "openlayer>>bar", "submap>>resize", "", "no event"] {
        assert!(!matters(line), "{line}");
    }
}

/// A stand-in for the desktop: it answers with what `now` says, counts the questions and sends events.
struct Stage {
    dir: tempfile::TempDir,
    now: Arc<Mutex<(String, String)>>,
    asked: Arc<Mutex<Vec<String>>>,
    events: UnixListener,
}

impl Stage {
    fn new() -> Stage {
        let dir = tempfile::tempdir().unwrap();
        let requests = UnixListener::bind(dir.path().join(".socket.sock")).unwrap();
        let events = UnixListener::bind(dir.path().join(".socket2.sock")).unwrap();
        let (now, asked) = (Arc::new(Mutex::new((String::new(), String::new()))), Arc::new(Mutex::new(Vec::new())));
        let (n, a) = (now.clone(), asked.clone());
        std::thread::spawn(move || {
            for mut s in requests.incoming().flatten() {
                let mut buf = [0u8; 1024];
                let len = s.read(&mut buf).unwrap_or(0);
                let what = String::from_utf8_lossy(&buf[..len]).into_owned();
                let (c, m) = n.lock().unwrap().clone();
                let _ = s.write_all(if what == "j/clients" { c } else { m }.as_bytes());
                a.lock().unwrap().push(what);
            }
        });
        Stage { dir, now, asked, events }
    }

    fn shows(&self, workspace: &str) {
        *self.now.lock().unwrap() = (clients(V57, &[win(ME, "3")]), monitors(V57, &[(workspace, "")]));
    }

    /// Listens like the real one; every word told comes with the time it took.
    fn listen(&self, open: Arc<Mutex<bool>>) -> (Receiver<bool>, UnixStream, std::thread::JoinHandle<bool>) {
        let (tx, rx) = channel();
        let desk = Desk(self.dir.path().into());
        let job = std::thread::spawn(move || desk.listen(ME, &|| *open.lock().unwrap(), &|v| tx.send(v).unwrap()).is_ok());
        (rx, self.events.accept().unwrap().0, job)
    }

    fn questions(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

const WAIT: Duration = Duration::from_secs(5);

#[test]
fn it_rests_a_moment_after_it_went_out_of_sight_and_is_back_at_once() {
    let stage = Stage::new();
    stage.shows("3");
    let (told, mut events, job) = stage.listen(Arc::new(Mutex::new(true)));
    assert_eq!(told.recv_timeout(WAIT), Ok(false), "asked once at the start");
    stage.shows("1");
    let t = Instant::now();
    events.write_all(b"workspace>>1\nworkspacev2>>1,1\n").unwrap();
    assert_eq!(told.recv_timeout(WAIT), Ok(true));
    assert!(t.elapsed() >= LINGER, "not while the workspace still slides away");
    stage.shows("3");
    let t = Instant::now();
    events.write_all(b"workspace>>3\nworkspacev2>>3,3\nfocusedmon>>DP-0,3\n").unwrap();
    assert_eq!(told.recv_timeout(WAIT), Ok(false));
    assert!(t.elapsed() < LINGER / 2, "{:?}", t.elapsed());
    // Passed by: away and back within the moment.
    stage.shows("1");
    events.write_all(b"workspace>>1\n").unwrap();
    std::thread::sleep(LINGER / 4);
    stage.shows("3");
    events.write_all(b"workspace>>3\n").unwrap();
    assert_eq!(told.recv_timeout(WAIT), Ok(false));
    assert!(told.recv_timeout(LINGER * 3 / 2).is_err(), "it never rested, and nothing is asked without an event");
    // The desktop ends.
    drop(events);
    assert!(job.join().unwrap());
}

#[test]
fn a_burst_is_one_question_and_the_frequent_events_are_none() {
    let stage = Stage::new();
    stage.shows("3");
    let open = Arc::new(Mutex::new(true));
    let (told, mut events, _job) = stage.listen(open.clone());
    assert_eq!(told.recv_timeout(WAIT), Ok(false));
    assert_eq!(*stage.asked.lock().unwrap(), ["j/clients", "j/monitors"], "it only ever looks");
    for i in 0..200 {
        events.write_all(format!("windowtitle>>55d0c0de\nwindowtitlev2>>55d0c0de,Example {i}\nactivewindow>>example,Example {i}\n").as_bytes()).unwrap();
    }
    assert!(told.recv_timeout(Duration::from_millis(300)).is_err());
    assert_eq!(stage.questions(), 2);
    // An event can come in two pieces.
    events.write_all(b"movewin").unwrap();
    events.write_all(b"dow>>55d0c0de,4\nmovewindow>>55d0c0df,4\ncreateworkspace>>4\n").unwrap();
    assert_eq!(told.recv_timeout(WAIT), Ok(false));
    assert!(stage.questions() <= 6, "{}", stage.questions());
    // Closed to the tray: there is nothing to ask about.
    std::thread::sleep(GATHER * 3);
    let before = stage.questions();
    *open.lock().unwrap() = false;
    events.write_all(b"workspace>>1\n").unwrap();
    assert!(told.recv_timeout(WAIT).is_ok_and(|v| !v));
    assert_eq!(stage.questions(), before);
}

#[test]
fn without_an_answer_the_window_counts_as_seen() {
    let stage = Stage::new();
    stage.shows("1");
    let (told, mut events, job) = stage.listen(Arc::new(Mutex::new(true)));
    assert_eq!(told.recv_timeout(WAIT), Ok(true));
    *stage.now.lock().unwrap() = ("unknown request".into(), "unknown request".into());
    events.write_all(b"workspace>>2\n").unwrap();
    assert_eq!(told.recv_timeout(WAIT), Ok(false));
    std::fs::remove_file(stage.dir.path().join(".socket.sock")).unwrap();
    events.write_all(b"workspace>>1\n").unwrap();
    assert_eq!(told.recv_timeout(WAIT), Ok(false));
    drop(events);
    assert!(job.join().unwrap());
    assert!(Desk("/nonexistent".into()).listen(ME, &|| true, &|_| panic!("nothing is known")).is_err());
}

/// What this PC's own desktop says of every window on it, by its number only. Asks two questions and changes nothing.
#[test]
#[ignore]
fn on_this_computer() {
    let Some(desk) = Desk::here() else { return println!("no Hyprland here") };
    let (c, m) = (desk.ask("j/clients").unwrap(), desk.ask("j/monitors").unwrap());
    let all: Vec<Value> = serde_json::from_str(&c).unwrap();
    for w in all {
        println!("workspace {} full {} -> {:?}", w["workspace"]["name"], w["fullscreen"], seen(&c, &m, w["pid"].as_u64().unwrap() as u32));
    }
}
