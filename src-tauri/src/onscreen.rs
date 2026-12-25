//! Whether anybody can see the main window. One on a workspace that is on no screen, or behind another window in full
//! screen, would cost as much as one in front of the owner: a program is not told about that. Hyprland can be asked, so
//! there Lunaris listens to its events (never on a clock) and rests while nobody can see it (`mini::Shown::away`).
//!
//! It only ever looks. Whenever something is not known (another desktop, no answer, an answer that makes no sense), the
//! window counts as seen: a sky that moves for nobody is a small waste, one that stands still in front of the owner is a
//! fault.

use serde_json::Value;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A burst of events (a workspace with ten windows moves to another screen) is one question.
const GATHER: Duration = Duration::from_millis(40);
/// So long nobody could see it before it rests: a workspace that still slides away, or one that is only passed by, changes
/// nothing. Coming back takes no such time.
const LINGER: Duration = Duration::from_secs(1);
/// How long the desktop may take to answer, and when it is asked again after it did not.
const ANSWER: Duration = Duration::from_secs(2);
const ASK_AGAIN: Duration = Duration::from_secs(30);
/// The pauses between two tries to listen, when the line was closed.
const PAUSE: Duration = Duration::from_secs(2);
const LONGEST_PAUSE: Duration = Duration::from_secs(300);
const MAX_ANSWER: u64 = 16 * 1024 * 1024;

/// Events that say nothing about what is on the screens, most of them very frequent. Any other one counts, also one a
/// later version brings.
const NOTHING: [&str; 14] = ["windowtitle", "windowtitlev2", "activewindow", "activewindowv2", "activelayout", "submap", "openlayer", "closelayer", "screencast", "screencastv2", "bell", "urgent", "custom", "lockgroups"];

/// Whether what can be seen may be different after this line of the event socket ("workspace>>3").
pub fn matters(line: &str) -> bool {
    line.split_once(">>").is_some_and(|(event, _)| !NOTHING.contains(&event))
}

/// Whether two workspaces are the same one, by the first of its marks that both have: from 0.57 on only numbered ones
/// have an `id`, before that none had an `address`. `None`: they have nothing to compare.
fn same(a: &Value, b: &Value) -> Option<bool> {
    ["address", "id", "name"].iter().find_map(|k| match (&a[*k], &b[*k]) {
        (Value::Null, _) | (_, Value::Null) => None,
        (x, y) => Some(x == y),
    })
}

/// 0: as it is; 1: as large as the workspace; 2 and 3: the whole screen. The oldest answers have a yes and a kind.
fn full(c: &Value) -> u64 {
    match (&c["fullscreen"], c["fullscreenMode"].as_u64()) {
        (Value::Bool(true), Some(1)) => 1,
        (Value::Bool(true), _) => 2,
        (n, _) => n.as_u64().unwrap_or(0),
    }
}

/// Whether this window hides every other one of its workspace. Hyprland fades those out for one in full screen, so it does
/// not matter how see-through that one is. It hides nothing while it is not drawn itself (a tab at the back of its group,
/// one on its way out), and the scrolling layout still calls a column full screen that was scrolled out of view.
fn covers(c: &Value) -> bool {
    full(c) > 0 && c["fullscreenHandler"].as_str().unwrap_or("default") == "default" && c["visible"] != Value::Bool(false) && ["hidden", "fakeFullscreen"].iter().all(|k| c[*k] != Value::Bool(true))
}

/// Whether a window of this program, the mini window left out, can be seen, by what `clients` and `monitors` say.
/// `None`: not known.
pub fn seen(clients: &str, monitors: &str, pid: u32) -> Option<bool> {
    let (clients, monitors): (Value, Value) = (serde_json::from_str(clients).ok()?, serde_json::from_str(monitors).ok()?);
    let clients: Vec<&Value> = clients.as_array()?.iter().filter(|c| c["mapped"] != Value::Bool(false)).collect();
    let monitors: Vec<&Value> = monitors.as_array()?.iter().filter(|m| m["disabled"] != Value::Bool(true)).collect();
    if monitors.is_empty() {
        return None;
    }
    let mut known = false;
    for own in clients.iter().filter(|c| c["pid"].as_u64() == Some(pid.into())) {
        if own["title"].as_str().is_some_and(|t| t == crate::mini::TITLE || t == crate::mini::MOON_TITLE) {
            continue;
        }
        known = true;
        if own["pinned"] == Value::Bool(true) {
            return Some(true);
        }
        // In full screen itself, or above the one that is: the desktop takes that word back from every window when one goes
        // full screen. Versions that do not say it: a floating one may be.
        let above = full(own) > 0 || ["allowedOverFullscreen", "overFullscreen"].iter().find_map(|k| own[*k].as_bool()).unwrap_or(own["floating"] == Value::Bool(true));
        for m in &monitors {
            let special = Some(&m["specialWorkspace"]).filter(|s| ["name", "address"].iter().any(|k| s[*k].as_str().is_some_and(|x| !x.is_empty())));
            let on_special = match special {
                Some(s) => same(&own["workspace"], s)?,
                None => false,
            };
            if !on_special && !same(&own["workspace"], &m["activeWorkspace"])? {
                continue;
            }
            // One on the special workspace over it does not count: this window is still drawn, and may show through.
            let mut covered = false;
            for c in clients.iter().filter(|c| !above && covers(c)) {
                covered |= same(&c["workspace"], &own["workspace"])?;
            }
            if !covered {
                return Some(true);
            }
        }
    }
    known.then_some(false)
}

/// The folder with the desktop's two sockets: one tells what happens, one answers questions.
pub struct Desk(PathBuf);

impl Desk {
    /// The desktop this program runs on, when it is Hyprland.
    pub fn here() -> Option<Desk> {
        let var = |k| std::env::var_os(k).filter(|v| !v.is_empty());
        let (dir, which) = (var("XDG_RUNTIME_DIR")?, var("HYPRLAND_INSTANCE_SIGNATURE")?);
        Some(Desk(PathBuf::from(dir).join("hypr").join(which)))
    }

    fn ask(&self, what: &str) -> std::io::Result<String> {
        let mut s = UnixStream::connect(self.0.join(".socket.sock"))?;
        s.set_read_timeout(Some(ANSWER))?;
        s.set_write_timeout(Some(ANSWER))?;
        s.write_all(what.as_bytes())?;
        let mut answer = String::new();
        s.take(MAX_ANSWER).read_to_string(&mut answer)?;
        Ok(answer)
    }

    /// Listens until the desktop closes the line, and calls `tell` with whether nobody can see the window. `open`: whether
    /// there is a window at all; without one nothing is asked.
    fn listen(&self, pid: u32, open: &dyn Fn() -> bool, tell: &dyn Fn(bool)) -> std::io::Result<()> {
        let mut line = UnixStream::connect(self.0.join(".socket2.sock"))?;
        let (mut buf, mut rest) = ([0u8; 4096], Vec::new());
        // When to ask next, and since when nobody can see it.
        let (mut due, mut unseen) = (Some(Instant::now()), None);
        loop {
            let now = Instant::now();
            if due.is_some_and(|t| t <= now) {
                due = None;
                let answer = if open() { self.ask("j/clients").and_then(|c| Ok(seen(&c, &self.ask("j/monitors")?, pid))) } else { Ok(None) };
                if let Ok(Some(false)) = answer {
                    let rests = *unseen.get_or_insert(now) + LINGER;
                    if rests <= now { tell(true) } else { due = Some(rests) }
                } else {
                    unseen = None;
                    due = answer.is_err().then_some(now + ASK_AGAIN);
                    tell(false);
                }
                continue;
            }
            line.set_read_timeout(due.map(|t| t.saturating_duration_since(now).max(Duration::from_millis(1))))?;
            match line.read(&mut buf) {
                Ok(0) => return Ok(()),
                Ok(n) => {
                    rest.extend_from_slice(&buf[..n]);
                    let end = rest.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
                    let any = String::from_utf8_lossy(&rest[..end]).lines().any(matters);
                    rest.drain(..end);
                    if any {
                        let soon = Instant::now() + GATHER;
                        due = Some(due.map_or(soon, |t| t.min(soon)));
                    }
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
                Err(e) => return Err(e),
            }
        }
    }

    /// Keeps listening on a thread of its own, which sleeps until something happens.
    pub fn watch(self, open: impl Fn() -> bool + Send + 'static, tell: impl Fn(bool) + Send + 'static) {
        let job = move || {
            let mut pause = PAUSE;
            loop {
                let began = Instant::now();
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.listen(std::process::id(), &open, &tell)));
                tell(false);
                pause = if began.elapsed() > LONGEST_PAUSE { PAUSE } else { (pause * 2).min(LONGEST_PAUSE) };
                std::thread::sleep(pause);
            }
        };
        let _ = std::thread::Builder::new().name("onscreen".into()).spawn(job);
    }
}

#[cfg(test)]
#[path = "onscreen_tests.rs"]
mod tests;
