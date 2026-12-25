//! The check of the files on a Btrfs drive: every file is read and compared with its checksum (Btrfs calls it "scrub").
//! What is known without a password comes from the system's log, whoever started the check. Lunaris starts or stops one
//! only after a click, a question and the system's password window, and never by itself. A check runs in the
//! background as a process of the system's own tool: Lunaris may be closed meanwhile and finds the result in the log.
//!
//! What a check found is told by the notice about the drive's counters (`health::fscount`); see `book` for how the two
//! stay one. File names stay on the Drives page and in the private file: never in a notice, a card, the action log, the
//! health report or a question to Claude. (`report::scrub` is something else: it takes private words out of a text.)

pub mod book;
pub mod journal;
pub mod lines;
pub mod run;
pub mod volumes;

use crate::actionlog::{self, ActionEntry};
use crate::elevate;
use crate::gate::{self, GateRefusal, PromptGate};
use crate::health::fscount::Places;
use crate::health::selftest::Outcome;
use crate::paths::Paths;
use crate::runner::Runner;
use book::{Book, Check, Counts, News};
use journal::{Mounted, Trouble};
use run::{End, Found, Id, Run};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use volumes::Volume;

pub const ACTION: &str = "files-check";
/// How far back the log is read the first time.
const LOOK_BACK_S: i64 = 100 * 86_400;
/// The Drives page asks for news every ten seconds; without a check running, the log is read this often.
const IDLE: Duration = Duration::from_secs(60);
/// After a start: this many looks, one second apart, for the kernel's word that the check has begun.
pub const START_LOOKS: u32 = 10;
pub const START_EVERY: Duration = Duration::from_secs(1);
/// While a check runs, Lunaris looks this often whether it has ended.
pub const WATCH_EVERY: Duration = Duration::from_secs(300);
/// The reminder comes this long after the last finished check...
const REMIND_AFTER_S: i64 = 30 * 86_400;
/// ... and when none is known, only once Lunaris has been here this long.
const NEW_HERE_S: i64 = 3 * 86_400;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Running {
    pub since: i64,
    pub ours: bool,
}

/// One file system as the Drives page shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View {
    pub id: String,
    pub place: String,
    /// The drives it is on ("/dev/nvme0n1").
    pub disks: Vec<String>,
    pub main: bool,
    /// A check can be started here; when not, why: "no_tool", or "read_only" (it is mounted for reading only).
    pub can: bool,
    pub why: Option<&'static str>,
    pub running: Option<Running>,
    /// The last check ended a moment ago, and what the counters say after it was not looked at yet.
    pub unlooked: bool,
    pub last: Option<Check>,
    pub finished: Option<Check>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    /// The log could not be read: nothing newer than what is kept is known, and no check can be started.
    pub trouble: Option<Trouble>,
    pub checks: Vec<View>,
}

/// A check that moves the counters just now, or did and was not looked at yet: what they rose by may be old damage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    pub over: bool,
    /// The counters at the last look, but for the one of damaged data. When one of these rose it is no old damage.
    pub others: Option<u64>,
}

/// What the damage note and the damage card of a drive say of the checks (see `fscount::FsCount`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Brief {
    pub pending: Option<Pending>,
    /// "24 December 2026": when the check that left damage behind, or the one that found none, ended.
    pub day: String,
    pub places: usize,
    pub more: bool,
    /// A whole check found nothing, and the counter stands where it stood before that check began.
    pub clean: bool,
    /// The Drives page has the button.
    pub can: bool,
}

/// The reminder: the main drive's files were last checked then (None: no check is known).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Due {
    /// Which file system (see `Volume::key`).
    pub id: String,
    pub last: Option<i64>,
}

#[derive(Default)]
struct State {
    book: Book,
    now: Vec<Now>,
    trouble: Option<Trouble>,
    read: Option<Instant>,
}

struct Now {
    volume: Volume,
    running: Option<i64>,
}

pub struct Checks {
    runner: Arc<dyn Runner>,
    gate: PromptGate,
    paths: Paths,
    salt: String,
    places: Places,
    /// Where the tool and `/proc` are looked for ("/", or a test's folder).
    root: PathBuf,
    /// One reading of the log at a time. Never taken while `state` is held.
    turn: Mutex<()>,
    state: Mutex<State>,
    /// How many checks ended since Lunaris was started.
    over: AtomicU64,
    /// Opens a folder (see `volumes::hold`; a test's folders are not mounted).
    hold: fn(&Path) -> std::io::Result<(std::fs::File, u64)>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the tool is checking files right now; `None` when other users' programs are hidden here.
fn checking(proc: &Path) -> Option<bool> {
    std::fs::read(proc.join("1/comm")).ok()?;
    let is = |dir: PathBuf| {
        if std::fs::read_to_string(dir.join("comm")).is_ok_and(|c| c.trim() == "btrfs") {
            let cmd = std::fs::read(dir.join("cmdline")).unwrap_or_default();
            // The tool takes any clear beginning of a word: "btrfs sc start".
            return cmd.split(|b| *b == 0).skip(1).find(|w| !w.starts_with(b"-")).is_some_and(|w| !w.is_empty() && b"scrub".starts_with(w));
        }
        false
    };
    Some(std::fs::read_dir(proc).ok()?.flatten().filter(|e| e.file_name().as_encoded_bytes().iter().all(u8::is_ascii_digit)).any(|e| is(e.path())))
}

/// What one reading of the log says of one check.
struct Step {
    id: Id,
    cursor: String,
    began: i64,
    ended: i64,
    took_s: u64,
    /// None: it runs.
    end: Option<End>,
    /// None: its lines were not read this time.
    found: Option<Found>,
    drives: usize,
}

impl Checks {
    pub fn new(runner: Arc<dyn Runner>, gate: PromptGate, paths: Paths, salt: String, places: Places, root: PathBuf) -> Checks {
        let book = Book::load(&paths.state_dir.join(book::FILE));
        Checks { runner, gate, paths, salt, places, root, turn: Mutex::new(()), state: Mutex::new(State { book, ..Default::default() }), over: AtomicU64::new(0), hold: volumes::hold }
    }

    fn boot(&self) -> String {
        std::fs::read_to_string(self.root.join("proc/sys/kernel/random/boot_id")).unwrap_or_default().trim().replace('-', "")
    }

    /// Reads the log for what is new and keeps it. `deep`: also what a check that still runs has found so far. Without a
    /// Btrfs file system the log is not read at all.
    pub fn refresh(&self, now_s: i64, deep: bool) {
        let _turn = lock(&self.turn);
        let volumes = volumes::list(&self.places, &self.salt, &self.paths.home);
        let mut st = lock(&self.state);
        if volumes.is_empty() {
            (st.now, st.trouble, st.read) = (Vec::new(), None, Some(Instant::now()));
            return;
        }
        let book = st.book.clone();
        drop(st);
        // Asked before the log is read: a check that ends in between has its end in there then.
        let (alive, boot) = (checking(&self.root.join("proc")), self.boot());
        let newest = journal::newest(&*self.runner);
        let got = self.steps(&volumes, &book, &boot, alive, now_s, deep);
        st = lock(&self.state);
        st.read = Some(Instant::now());
        let steps = match got {
            Ok(s) => s,
            Err(t) => {
                st.trouble = Some(t);
                let old = std::mem::take(&mut st.now);
                let ran = |v: &Volume| old.iter().find(|n| n.volume.key == v.key).and_then(|n| n.running);
                st.now = volumes.into_iter().map(|volume| Now { running: ran(&volume), volume }).collect();
                return;
            }
        };
        st.trouble = None;
        let mut now = Vec::new();
        for (volume, steps) in volumes.into_iter().zip(steps) {
            let k = st.book.volumes.entry(volume.key.clone()).or_default();
            // Where the log is read on from: the beginning of a check that is not over, or else its end as of now.
            let (mut running, mut from) = (None, None);
            for s in steps {
                let ours = k.asked.is_some_and(|(from, to)| s.began >= from - 1 && s.began <= to + 15);
                if let Some(f) = &s.found {
                    k.met(&s.id, ours, f, s.end.is_some());
                }
                // What the counters stood at before it: from when it was first seen, or from the look before that.
                let total = k.open.as_ref().filter(|o| o.id == s.id).map_or_else(|| (k.seen != 0).then_some(k.total), |o| o.total);
                // No end in this session's log, and nothing that checks: the end may still come for a while.
                let wait = s.end == Some(End::Unknown) && s.id.0 == boot && now_s - s.began < 2 * 86_400;
                k.open = (s.end.is_none() || wait).then(|| book::Open { id: s.id.clone(), began: s.began, total });
                if k.open.is_some() {
                    from = from.or(Some(s.cursor)).filter(|c| !c.is_empty());
                }
                let Some(end) = s.end else {
                    running = Some(s.began);
                    continue;
                };
                let found = s.found.unwrap_or_default();
                let check = Check { id: s.id, began: s.began, ended: s.ended, took_s: s.took_s, end, ours, drives: s.drives, of: volume.ids.len().max(s.drives), total: total.filter(|t| *t == volume.total()), ..Default::default() }.with(&found);
                let new = k.seen != 0 && k.last.as_ref().is_none_or(|l| (&l.id, l.end) != (&check.id, check.end));
                if new {
                    k.ended = Some(Instant::now());
                    self.over.fetch_add(1, Ordering::Relaxed);
                }
                if new && ours {
                    let time = if check.ended > 0 { check.ended } else { now_s };
                    self.log(time, volume.place(), !check.damaged(), format!("Result: {}", result_text(&check)));
                }
                k.record(check, &found);
            }
            k.total = volume.total();
            k.cursor = from.or_else(|| newest.clone()).or(k.cursor.take());
            k.seen = now_s;
            now.push(Now { volume, running });
        }
        st.now = now;
        let old = |k: &book::Kept| now_s - k.seen > 86_400;
        if st.book.differs(&book) || book.volumes.values().any(old) {
            let _ = st.book.save(&self.paths.state_dir.join(book::FILE));
        }
    }

    /// For each file system, what the log has on checks that are not written down yet.
    fn steps(&self, volumes: &[Volume], book: &Book, boot: &str, alive: Option<bool>, now_s: i64, deep: bool) -> Result<Vec<Vec<Step>>, Trouble> {
        // Read on from where each was last read: one that was not mounted for a while has a place of its own in the log.
        let from = |v: &Volume| book.volumes.get(&v.key).and_then(|k| k.cursor.clone());
        let mut reads: BTreeMap<Option<String>, Vec<Run>> = BTreeMap::new();
        for v in volumes {
            if let std::collections::btree_map::Entry::Vacant(e) = reads.entry(from(v)) {
                let recs = journal::ran(&*self.runner, e.key().as_deref(), now_s - LOOK_BACK_S)?;
                e.insert(run::runs(&recs));
            }
        }
        let mut sessions: BTreeMap<String, Vec<Mounted>> = BTreeMap::new();
        for r in reads.values().flatten() {
            if !sessions.contains_key(&r.boot) {
                sessions.insert(r.boot.clone(), journal::mounts(&*self.runner, &r.boot)?);
            }
        }
        // A name like "dm-0" can be another drive after a restart, or after one was unplugged.
        let whose = |r: &Run| {
            let open = |v: &Volume| book.volumes.get(&v.key).and_then(|k| k.open.as_ref()).is_some_and(|o| o.id == r.id());
            if let Some(i) = volumes.iter().position(open) {
                return Some(i);
            }
            let there = &sessions[&r.boot];
            match there.iter().filter(|m| m.dev == r.dev && m.up_us <= r.began_us).max_by_key(|m| m.up_us) {
                Some(m) => volumes.iter().position(|v| v.uuid == m.uuid),
                None if r.boot == boot => volumes.iter().position(|v| v.devices.contains(&r.dev)),
                None => None,
            }
        };
        let mut out = Vec::new();
        for (n, v) in volumes.iter().enumerate() {
            let runs: Vec<&Run> = reads[&from(v)].iter().filter(|r| whose(r) == Some(n)).collect();
            let kept = book.volumes.get(&v.key);
            let last = kept.and_then(|k| k.last.as_ref());
            let ends: Vec<Option<End>> = runs.iter().enumerate().map(|(i, r)| run::end_of(r, boot, i + 1 == runs.len(), alive, &v.ids)).collect();
            // At the first look the newest few, and the last that finished: older ones say nothing more.
            let (few, whole) = (if kept.is_none_or(|k| k.seen == 0) { runs.len().saturating_sub(4) } else { 0 }, ends.iter().rposition(|e| *e == Some(End::Finished)));
            // The order is that of the log. The clock may have been wrong at any of them.
            let known = last.and_then(|l| runs.iter().position(|r| r.id() == l.id));
            let mut steps = Vec::new();
            if let Some(o) = kept.and_then(|k| k.open.as_ref()).filter(|o| !runs.iter().any(|r| r.id() == o.id)) {
                // It ran when Lunaris last looked, and that part of the log is gone.
                let runs_on = o.id.0 == boot && alive != Some(false);
                steps.push(Step { id: o.id.clone(), cursor: String::new(), began: o.began, ended: 0, took_s: 0, end: (!runs_on).then_some(End::Unknown), found: None, drives: 0 });
            }
            for (i, r) in runs.iter().enumerate() {
                let new = match (last, known) {
                    (Some(l), Some(at)) => i > at || (i == at && l.end == End::Unknown),
                    // Its lines are gone from the log, or before the place it was read on from.
                    (Some(l), None) => r.boot != l.id.0 || r.began_us > l.id.1,
                    (None, _) => true,
                };
                if !new || (i < few && Some(i) != whole) {
                    continue;
                }
                let (ended, ended_us) = r.ended();
                let found = if ends[i].is_none() && !deep {
                    None
                } else {
                    let (recs, cut) = journal::during(&*self.runner, r)?;
                    Some(run::found(&recs, &r.dev, v.ids.len() > 1, &|n| v.part_at(n), cut))
                };
                steps.push(Step { id: r.id(), cursor: r.cursor.clone(), began: r.began, ended, took_s: ended_us.saturating_sub(r.began_us) / 1_000_000, end: ends[i], found, drives: r.drives.len() });
            }
            out.push(steps);
        }
        Ok(out)
    }

    fn can(&self, st: &State, v: &Volume) -> (bool, Option<&'static str>) {
        let why = if elevate::btrfs_tool(&self.root).is_none() { Some("no_tool") } else if v.start_at().is_none() { Some("read_only") } else { None };
        (why.is_none() && st.trouble.is_none(), why)
    }

    pub fn report(&self) -> Report {
        let st = lock(&self.state);
        let view = |n: &Now| {
            let (can, why) = self.can(&st, &n.volume);
            let k = st.book.volumes.get(&n.volume.key);
            let ours = |t: i64| k.and_then(|k| k.asked).is_some_and(|(from, to)| t >= from - 1 && t <= to + 15);
            View {
                id: n.volume.key.clone(),
                place: n.volume.place().into(),
                disks: n.volume.disks.iter().map(|d| format!("/dev/{d}")).collect(),
                main: n.volume.main,
                can,
                why,
                running: n.running.map(|since| Running { since, ours: ours(since) }),
                unlooked: k.is_some_and(book::Kept::unlooked),
                last: k.and_then(|k| k.last.clone()),
                finished: k.and_then(|k| k.finished().cloned()),
            }
        };
        Report { trouble: st.trouble, checks: st.now.iter().map(view).collect() }
    }

    /// For the open Drives page: reads the log only when a check runs, one may have been started elsewhere, or the last
    /// look is a while ago.
    pub fn poll(&self, now_s: i64) -> Report {
        let (running, late) = {
            let st = lock(&self.state);
            (st.now.iter().any(|n| n.running.is_some()), st.read.is_none_or(|r| r.elapsed() >= IDLE))
        };
        if running || late || (!lock(&self.state).now.is_empty() && checking(&self.root.join("proc")) == Some(true)) {
            self.refresh(now_s, false);
        }
        self.report()
    }

    /// Before the counters are read for the page: a check that was started a moment ago, wherever, moves them already. The
    /// log is read only while the system's tool is checking something, and once after the start, so that the page never
    /// asks for a check whose result is there.
    pub fn before_counters(&self, now_s: i64) {
        let never = lock(&self.state).read.is_none();
        if never || checking(&self.root.join("proc")) == Some(true) {
            self.refresh(now_s, false);
        }
    }

    /// The wait between two looks at the drives' health: cut short when a check has ended, whoever started it, so that what
    /// it found is told within minutes. The log is asked every five minutes, which takes about 25 milliseconds; while
    /// a game is open (`busy`) only when a check was already running before it.
    pub fn rest(&self, all: Duration, sleep: &dyn Fn(Duration), clock: &dyn Fn() -> i64, busy: &dyn Fn() -> bool) {
        let over = || self.over.load(Ordering::Relaxed);
        let (before, mut left) = (over(), all);
        while !left.is_zero() {
            let nap = left.min(WATCH_EVERY);
            sleep(nap);
            left -= nap;
            let there = {
                let st = lock(&self.state);
                !st.now.is_empty() && st.trouble.is_none()
            };
            if self.is_running() || (there && !busy()) {
                self.refresh(clock(), false);
            }
            if over() != before {
                return;
            }
        }
    }

    pub fn is_running(&self) -> bool {
        lock(&self.state).now.iter().any(|n| n.running.is_some())
    }

    /// Lets `f` look at the counters with what is new in the checks, and writes down for each file system whether the owner
    /// was told. `counts`: what they say; `None` when it is the reading of the look before (it had to wait), which nothing
    /// is quiet in any more. Never reads the log.
    pub fn look<R>(&self, counts: Option<&BTreeMap<String, Counts>>, f: impl FnOnce(&BTreeMap<String, News>) -> (R, Vec<(String, bool)>)) -> R {
        let mut st = lock(&self.state);
        let before = st.book.clone();
        let now = |k: &str| counts.and_then(|c| c.get(k));
        let news = st.book.volumes.iter().map(|(k, v)| (k.clone(), v.news(now(k)))).collect();
        let (r, came) = f(&news);
        for (key, told) in came {
            if let Some(k) = st.book.volumes.get_mut(&key) {
                k.looked(now(&key), told);
            }
        }
        if st.book.differs(&before) {
            let _ = st.book.save(&self.paths.state_dir.join(book::FILE));
        }
        r
    }

    /// The owner said "I checked this drive" while the counters said this: a check may add nothing quietly for what is in
    /// them. The log has to be read before (`refresh`), and the counters before that.
    pub fn used_up(&self, counts: &BTreeMap<String, Counts>) {
        let mut st = lock(&self.state);
        for (key, now) in counts {
            if let Some(k) = st.book.volumes.get_mut(key) {
                k.used_up(now);
            }
        }
        let _ = st.book.save(&self.paths.state_dir.join(book::FILE));
    }

    /// What the damage note of each file system has to know, by its key.
    pub fn briefs(&self) -> BTreeMap<String, Brief> {
        let st = lock(&self.state);
        let one = |n: &Now| {
            let k = st.book.volumes.get(&n.volume.key)?;
            let (can, _) = self.can(&st, &n.volume);
            let day = |c: &Check| crate::updates::after::long_date(if c.ended > 0 { c.ended } else { c.began });
            let over = n.running.is_none();
            let pending = (!over || k.unlooked()).then(|| Pending { over, others: k.stood.map(|c| c[1].saturating_add(c[2])) });
            let brief = match (k.damage(), k.finished()) {
                (Some(c), _) => Brief { pending, day: day(c), places: c.open_places().max(usize::from(c.own)), more: c.more, clean: false, can },
                (None, Some(c)) if c.clean() && c.total == Some(k.total) => Brief { pending, day: day(c), clean: true, can, ..Default::default() },
                _ => Brief { pending, can, ..Default::default() },
            };
            Some((n.volume.key.clone(), brief))
        };
        st.now.iter().filter_map(one).collect()
    }

    /// The monthly reminder: only for the drive with the system or the home folder, only where a check can be started and
    /// the log can be read, and not while one runs.
    pub fn due(&self, installed_at: i64, now_s: i64) -> Option<Due> {
        let st = lock(&self.state);
        let one = |n: &Now| {
            let k = st.book.volumes.get(&n.volume.key).filter(|k| k.seen > 0)?;
            if !n.volume.main || n.running.is_some() || !self.can(&st, &n.volume).0 {
                return None;
            }
            // A date to come is from a clock that was wrong: when it was is not known.
            match k.finished().map(|c| c.ended).filter(|t| *t <= now_s + 86_400) {
                Some(t) => (now_s - t >= REMIND_AFTER_S).then(|| Due { id: n.volume.key.clone(), last: Some(t) }),
                None => (installed_at > 0 && now_s - installed_at >= NEW_HERE_S).then(|| Due { id: n.volume.key.clone(), last: None }),
            }
        };
        st.now.iter().filter_map(one).min_by_key(|d| d.last)
    }

    fn log(&self, time: i64, place: &str, ok: bool, message: String) {
        let target = if place == "/" { "main drive" } else { place };
        let _ = actionlog::append(&self.paths, &ActionEntry { time, action: ACTION.into(), target: target.into(), freed_bytes: 0, ok, message });
    }

    /// Starts a check after the owner's click and question. The system asks for the password in its own window. Blocking:
    /// call it from a worker thread. `wait` pauses between the looks for the kernel's word that it began.
    pub fn start(&self, id: &str, clock: &dyn Fn() -> i64, wait: &dyn Fn()) -> Outcome {
        self.change(id, true, clock, wait)
    }

    /// Stops the check that runs. The next one starts from the beginning.
    pub fn stop(&self, id: &str, clock: &dyn Fn() -> i64, wait: &dyn Fn()) -> Outcome {
        self.change(id, false, clock, wait)
    }

    fn change(&self, id: &str, start: bool, clock: &dyn Fn() -> i64, wait: &dyn Fn()) -> Outcome {
        let held = match self.gate.try_begin(gate::FILES_CHECK) {
            Ok(g) => g,
            Err(GateRefusal::Busy(h)) => return Outcome::new("busy", gate::busy_text(h)),
            Err(GateRefusal::Closing) => return Outcome::new("closing", "Lunaris is closing, so nothing was started."),
        };
        self.refresh(clock(), false);
        let last = |st: &State| st.book.volumes.get(id).and_then(|k| k.last.as_ref()).map(|l| l.id.clone());
        let (volume, running, trouble, before) = {
            let st = lock(&self.state);
            let Some(n) = st.now.iter().find(|n| n.volume.key == id) else { return Outcome::new("gone", "That drive is not listed any more.") };
            (n.volume.clone(), n.running.is_some(), st.trouble, last(&st))
        };
        if trouble.is_some() {
            return Outcome::new("failed", "The system's log could not be read just now, and Lunaris would not find the result. Nothing was changed.");
        }
        match (start, running) {
            (true, true) => return Outcome::new("running", "A check is already running."),
            (false, false) => return Outcome::new("stopped", "The check has already ended."),
            _ => {}
        }
        // The place comes from the list that was read this moment, never from the window.
        let known: Vec<String> = volume.mounts.iter().map(|m| m.at.clone()).collect();
        let Some(tool) = elevate::btrfs_tool(&self.root) else { return Outcome::new("failed", "The tool that checks the files (btrfs) is not installed. Nothing was changed.") };
        let at = if start { volume.start_at() } else { Some(volume.place()) };
        let Some(argv) = at.and_then(|m| if start { elevate::btrfs_scrub_start(tool, m, &known) } else { elevate::btrfs_scrub_cancel(tool, m, &known) }.ok()) else {
            return Outcome::new("failed", "This drive is mounted for reading only, so its files cannot be checked from here. Nothing was changed.");
        };
        // The system's tool would check whatever lies in this folder when the password was typed. So it is made sure now
        // that it still is this drive, and the folder is held open: nobody can unmount it until the tool has begun.
        let at = &argv[argv.len() - 1];
        let Some(_held_open) = (self.hold)(Path::new(at)).ok().filter(|(_, mount)| volume.is_mount(&self.places, *mount, at)) else {
            return Outcome::new("failed", "This drive was unmounted or changed just now. Nothing was changed.");
        };
        let asked = clock();
        let ran = self.runner.run_to_files(&argv, &self.paths.state_dir.join("run"));
        // The password window is gone, and the check is a process of its own: Lunaris may be closed from here on.
        drop(held);
        let (now_s, place) = (clock(), volume.place());
        let not = if start { "The check was not started." } else { "The check goes on." };
        let failed = |state, text: String| {
            self.log(now_s, place, false, format!("{} {text}", if start { "Not started." } else { "Not stopped." }));
            Outcome::new(state, format!("{text} {not}"))
        };
        match ran.map(|o| elevate::outcome(&o)) {
            Err(_) => return failed("failed", "The command could not be started.".into()),
            Ok(elevate::Outcome::Cancelled) => return failed("closed", "The password window was closed.".into()),
            Ok(elevate::Outcome::NoAgent) => return failed("refused", "The password was not accepted, or no password window could be shown.".into()),
            Ok(elevate::Outcome::Failed(_, err)) if start && err.contains("already running") => {
                self.refresh(now_s, false);
                return Outcome::new("running", "A check is already running.");
            }
            Ok(elevate::Outcome::Failed(_, err)) if !start && err.contains("not running") => {
                self.refresh(now_s, true);
                return Outcome::new("stopped", "The check has already ended.");
            }
            Ok(elevate::Outcome::Failed(_, err)) => return failed("failed", format!("The system said: {}.", crate::sensors_unlock::clean_message(&err).trim_end_matches('.'))),
            Ok(elevate::Outcome::Done) => {}
        }
        self.log(now_s, place, true, if start { "Started the check" } else { "Stopped the check" }.into());
        if start {
            let mut st = lock(&self.state);
            st.book.volumes.entry(volume.key.clone()).or_default().asked = Some((asked, now_s));
            let _ = st.book.save(&self.paths.state_dir.join(book::FILE));
        }
        for i in 0..START_LOOKS {
            if i > 0 {
                wait();
            }
            self.refresh(clock(), false);
            let st = lock(&self.state);
            let runs = st.now.iter().any(|n| n.volume.key == id && n.running.is_some());
            let over = last(&st) != before;
            if start && (runs || over) {
                return Outcome::new("started", "The check has started. You can close Lunaris meanwhile; the result will be here.");
            }
            if !start && !runs {
                return Outcome::new("stopped", "The check was stopped.");
            }
        }
        if start {
            Outcome::new("unseen", "The system took the request, but did not say that the check has begun. Look again in a minute.")
        } else {
            Outcome::new("unseen", "The system was asked to stop the check. That can take a moment.")
        }
    }
}

/// How a check ended, for the action log: numbers only, no file names.
fn result_text(c: &Check) -> String {
    let places = |n: usize| format!("{}{n} place{}", if c.more { "at least " } else { "" }, if n == 1 { "" } else { "s" });
    let found = match (c.left, c.repaired) {
        (0, 0) if c.own => " It found damage in the file system's own records.".to_string(),
        (0, 0) => String::new(),
        (0, r) => format!(" It found and repaired damage in {}.", places(r)),
        (l, 0) => format!(" It found damage in {}.", places(l)),
        (l, r) => format!(" It found damage in {}; {r} were repaired.", places(l + r)),
    };
    let how = match c.end {
        End::Finished if c.clean() => return "The check finished and found nothing damaged.".into(),
        End::Finished if found.is_empty() => return "The check finished, but the system also wrote something about it that Lunaris cannot place.".into(),
        End::Finished => "The check finished.",
        End::Stopped => "The check was stopped before the end.",
        End::Interrupted => "The system stopped the check before the end.",
        End::Failed => "An error ended the check before the end.",
        End::CutOff => "The PC went off before the check ended.",
        End::Partly => "Not every drive was checked.",
        End::Unknown => "It is not known how the check ended.",
    };
    format!("{how}{found}")
}

#[cfg(test)]
#[path = "tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "told_tests.rs"]
mod told_tests;
