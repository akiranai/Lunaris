//! The one place that knows what scan is current, whether one is running, and
//! how to stop one. A whole-drive scan sits behind a password prompt, so the
//! rules here are strict: nothing is ever signalled or killed, a second
//! elevated scan is never started while one is pending, and cancelling only
//! ever discards the results (and closes the pipe once data has started).

use super::{parse_find_stream_into, scan_streaming, Listing, Node, ScanOptions, TreeStore};
use super::mounts::{known_mounts, parse_mounts, prune_list};
use crate::elevate::{find_scan, outcome, Outcome};
use crate::gate::{self, GateGuard, GateRefusal, PromptGate};
use crate::runner::{Output, Runner, StreamHandle, StreamWait};
use serde::Serialize;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub const OTHER_PASSWORD_JOB: &str = "A cleanup is running right now. Wait for it to finish, then scan the drive.";
pub const DRIVE_BUSY: &str = "A whole-drive scan is already waiting for your password or still running.";

/// What the owner is told when the gate refuses a whole-drive scan.
fn refusal_message(r: GateRefusal) -> String {
    match r {
        GateRefusal::Closing => crate::lifecycle::CLOSING.to_string(),
        GateRefusal::Busy(h) if h == gate::SCAN => DRIVE_BUSY.to_string(),
        GateRefusal::Busy(h) if h == gate::CLEANUP => OTHER_PASSWORD_JOB.to_string(),
        GateRefusal::Busy(h) => gate::busy_text(h),
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ScanStatus {
    pub scanning: bool,
    pub files: u64,
    pub bytes: u64,
    /// "home" or "drive": which map the listings come from.
    pub mode: String,
    pub waiting_for_password: bool,
    /// A plain-English note about the last scan that did not go through.
    pub notice: Option<String>,
    /// The home map on screen came from a scan that was stopped half-way.
    pub stopped: bool,
    /// Where the current map starts ("" before the first scan); listings begin here.
    pub root: String,
}

struct DriveRun {
    discard: Arc<AtomicBool>,
    /// The live map of this run has replaced the previous one.
    installed: bool,
}

struct Inner {
    store: Option<Arc<TreeStore>>,
    mode: &'static str,
    /// What the live whole-drive map replaced, to be put back on discard.
    prev: Option<(Option<Arc<TreeStore>>, &'static str)>,
    home_cancel: Arc<AtomicBool>,
    gen: u64,
    running: bool,
    /// Present from the moment pkexec is asked for until its thread has ended.
    drive: Option<DriveRun>,
    notice: Option<String>,
    /// A home scan was cancelled while it was still walking.
    stopped: bool,
}

pub struct ScanState {
    runner: Arc<dyn Runner>,
    inner: Mutex<Inner>,
    files: AtomicU64,
    bytes: AtomicU64,
    /// True from the start of a whole-drive scan until its first data or exit.
    waiting: Arc<AtomicBool>,
    /// The one gate for every password-asking job; a whole-drive scan holds it
    /// (through its ticket) until its pkexec child has been waited for.
    gate: PromptGate,
    /// When the window was hidden (None while it is showing).
    hidden_since: Mutex<Option<std::time::Instant>>,
}

pub struct DriveTicket {
    gen: u64,
    discard: Arc<AtomicBool>,
    /// Declared last and dropped with the ticket, which the scan thread keeps
    /// until after `run_drive` (child waited for, pending cleared), also on a panic.
    _gate: GateGuard,
}

fn lock(m: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct EndGuard<'a> {
    state: &'a ScanState,
    t: &'a DriveTicket,
}

impl Drop for EndGuard<'_> {
    fn drop(&mut self) {
        self.state.end_drive(self.t);
    }
}

/// Holds the child's wait handle. If the scan thread unwinds (a panic) before
/// the normal wait, dropping this waits for the child to exit, so the "password
/// prompt pending" flag is never cleared while pkexec may still be prompting.
/// It only waits; it never kills or signals.
struct ChildGuard(Option<StreamWait>);

impl ChildGuard {
    fn finish(&mut self) -> i32 {
        self.0.take().map_or(-1, StreamWait::wait)
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// Ends the stream (without touching the process) once the scan was discarded
/// and the password has been answered; until then it keeps reading.
struct DriveReader {
    inner: Box<dyn Read + Send>,
    discard: Arc<AtomicBool>,
    waiting: Arc<AtomicBool>,
}

impl Read for DriveReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.discard.load(Ordering::SeqCst) && !self.waiting.load(Ordering::SeqCst) {
            return Ok(0);
        }
        let n = self.inner.read(buf)?;
        if n > 0 {
            self.waiting.store(false, Ordering::SeqCst);
        }
        Ok(n)
    }
}

impl ScanState {
    pub fn new(runner: Arc<dyn Runner>, gate: PromptGate) -> ScanState {
        ScanState {
            runner,
            inner: Mutex::new(Inner {
                store: None,
                mode: "home",
                prev: None,
                home_cancel: Arc::new(AtomicBool::new(false)),
                gen: 0,
                running: false,
                drive: None,
                notice: None,
                stopped: false,
            }),
            files: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            waiting: Arc::new(AtomicBool::new(false)),
            gate,
            hidden_since: Mutex::new(None),
        }
    }

    /// The window was hidden (`true`) or shown (`false`); the stored map is let go after a long absence.
    pub fn window_hidden(&self, hidden: bool) {
        let mut h = self.hidden_since.lock().unwrap_or_else(|e| e.into_inner());
        if hidden {
            h.get_or_insert_with(std::time::Instant::now);
        } else {
            *h = None;
        }
    }

    /// How long the window has been hidden (None while it is showing).
    pub fn hidden_for(&self, now: std::time::Instant) -> Option<std::time::Duration> {
        self.hidden_since.lock().unwrap_or_else(|e| e.into_inner()).map(|t| now.saturating_duration_since(t))
    }

    /// Drops the stored map when the window has been hidden long enough and
    /// nothing needs it (see `lifecycle::should_drop_tree`). Afterwards the
    /// Storage page is as on the first visit. True when it dropped.
    pub fn drop_stale_tree(&self, now: std::time::Instant, trash_token_live: bool) -> bool {
        let hidden_for = self.hidden_for(now);
        let mut g = lock(&self.inner);
        let busy = g.running || g.drive.is_some();
        if !crate::lifecycle::should_drop_tree(hidden_for, g.store.is_some(), busy, trash_token_live) {
            return false;
        }
        g.store = None;
        g.prev = None;
        g.mode = "home";
        g.stopped = false;
        g.notice = None;
        self.reset_counters();
        true
    }

    /// True from the start of a whole-drive scan until it has ended.
    pub fn drive_pending(&self) -> bool {
        lock(&self.inner).drive.is_some()
    }

    pub fn status(&self) -> ScanStatus {
        let g = lock(&self.inner);
        ScanStatus {
            scanning: g.running,
            files: self.files.load(Ordering::Relaxed),
            bytes: self.bytes.load(Ordering::Relaxed),
            mode: g.mode.to_string(),
            waiting_for_password: g.drive.is_some() && self.waiting.load(Ordering::SeqCst),
            notice: g.notice.clone(),
            stopped: g.stopped && g.mode == "home",
            root: g.store.as_ref().map(|s| s.root_path().to_string_lossy().into_owned()).unwrap_or_default(),
        }
    }

    pub fn list(&self, path: &Path, max: usize) -> Option<Listing> {
        let store = lock(&self.inner).store.clone()?;
        store.list(path, max)
    }

    /// The biggest files of the finished home scan (or why there are none yet).
    pub fn big_view(&self, home: &Path) -> super::BigView {
        let (store, running) = {
            let g = lock(&self.inner);
            (g.store.clone(), g.running)
        };
        let big = store.filter(|_| self.status_mode_is_home()).and_then(|s| s.big_files());
        super::big_view(big.as_ref(), running, home, super::OpenTimes::here(home).noted(home))
    }

    fn status_mode_is_home(&self) -> bool {
        lock(&self.inner).mode == "home"
    }

    /// The entry for exactly this path in the current map (never the
    /// "smaller items" row), or None when the map does not hold it.
    pub fn lookup(&self, path: &Path) -> Option<super::Entry> {
        let parent = path.parent()?;
        self.list(parent, usize::MAX)?.entries.into_iter().find(|e| e.bucket_count == 0 && e.path == path)
    }

    /// Forgets a trashed path in the current map.
    pub fn forget(&self, path: &Path) {
        let store = lock(&self.inner).store.clone();
        if let Some(s) = store {
            s.remove(path);
        }
    }

    /// Puts the previous map back if the live whole-drive map replaced it.
    fn undo_install(g: &mut Inner) {
        if let Some(d) = g.drive.as_mut() {
            if d.installed {
                if let Some((s, m)) = g.prev.take() {
                    g.store = s;
                    g.mode = m;
                }
                d.installed = false;
            }
        }
    }

    fn discard_drive(g: &mut Inner) {
        if let Some(d) = g.drive.as_ref() {
            d.discard.store(true, Ordering::SeqCst);
        }
        Self::undo_install(g);
    }

    /// Stops what is running. A home scan stops walking and keeps what it has.
    /// A whole-drive scan is discarded: the previous map comes back; nothing
    /// is closed while the password window may still be open, and nothing is
    /// ever killed.
    pub fn cancel(&self) {
        let mut g = lock(&self.inner);
        g.home_cancel.store(true, Ordering::SeqCst);
        // Only a home walk that was still going leaves a map with missing sizes.
        if g.running && g.drive.is_none() {
            g.stopped = true;
        }
        let had_drive = g.drive.is_some();
        Self::discard_drive(&mut g);
        g.running = false;
        drop(g);
        if had_drive {
            // A live whole-drive map may just have been let go.
            crate::memtrim::trim_later();
        }
    }

    fn reset_counters(&self) {
        self.files.store(0, Ordering::Relaxed);
        self.bytes.store(0, Ordering::Relaxed);
    }

    /// Scans the home folder on a background thread, replacing the current map.
    pub fn start_home(self: &Arc<Self>, home: PathBuf, protected: Vec<PathBuf>) {
        let store = Arc::new(TreeStore::new(home.clone(), protected.clone()));
        let cancel = Arc::new(AtomicBool::new(false));
        let gen = {
            let mut g = lock(&self.inner);
            g.home_cancel.store(true, Ordering::SeqCst);
            Self::discard_drive(&mut g);
            g.home_cancel = cancel.clone();
            g.gen += 1;
            if g.store.is_some() {
                crate::memtrim::trim_later();
            }
            g.store = Some(store.clone());
            g.mode = "home";
            g.prev = None;
            g.running = true;
            g.notice = None;
            g.stopped = false;
            self.reset_counters();
            g.gen
        };
        let me = self.clone();
        std::thread::spawn(move || {
            let big = Arc::new(super::BigCollector::new(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64), protected).without_trash(super::Trashes::here(&home)).with_opens(super::OpenTimes::here(&home)));
            let opts = ScanOptions { root: home, skip_names: vec![".snapshots".into()], same_device_only: false, skip_mounts: vec![], big: Some(big.clone()) };
            scan_streaming(
                &opts,
                &|n: Node| store.put_top_level(n),
                &|p| {
                    if !cancel.load(Ordering::Relaxed) {
                        me.files.store(p.files, Ordering::Relaxed);
                        me.bytes.store(p.bytes, Ordering::Relaxed);
                    }
                },
                &cancel,
            );
            // A stopped scan saw only part of the folder: it keeps no lists, so none can mislead.
            if !cancel.load(Ordering::Relaxed) {
                store.set_big(big.finish());
            }
            store.finish();
            let mut g = lock(&me.inner);
            if g.gen == gen {
                g.running = false;
            }
        });
    }

    /// Starts the whole-drive scan of `mount` (which must be a real mount from
    /// `mounts_text`) on a background thread.
    pub fn start_drive(self: &Arc<Self>, mount: &Path, mounts_text: &str, home: PathBuf, protected: Vec<PathBuf>) -> Result<(), String> {
        let mounts = parse_mounts(mounts_text);
        let argv = find_scan(mount, &known_mounts(&mounts), &prune_list(mount, &mounts))
            .map_err(|_| "That drive is not one Lunaris can scan.".to_string())?;
        let ticket = self.begin_drive()?;
        let me = self.clone();
        let mount = mount.to_path_buf();
        std::thread::spawn(move || me.run_drive(&ticket, &argv, &mount, &home, protected));
        Ok(())
    }

    fn begin_drive(&self) -> Result<DriveTicket, String> {
        // The gate is taken before the scan is recorded as pending; while it is
        // held (until the ticket is dropped) no second pkexec can start.
        let gate = self.gate.try_begin(gate::SCAN).map_err(refusal_message)?;
        let mut g = lock(&self.inner);
        g.home_cancel.store(true, Ordering::SeqCst);
        g.gen += 1;
        let discard = Arc::new(AtomicBool::new(false));
        g.drive = Some(DriveRun { discard: discard.clone(), installed: false });
        g.running = true;
        g.notice = None;
        self.waiting.store(true, Ordering::SeqCst);
        self.reset_counters();
        Ok(DriveTicket { gen: g.gen, discard, _gate: gate })
    }

    fn end_drive(&self, t: &DriveTicket) {
        let mut g = lock(&self.inner);
        g.drive = None;
        self.waiting.store(false, Ordering::SeqCst);
        if g.gen == t.gen {
            g.running = false;
        }
    }

    /// Makes the live whole-drive map the current one, unless discarded.
    fn install(&self, t: &DriveTicket, store: &Arc<TreeStore>) {
        let mut g = lock(&self.inner);
        Self::install_locked(&mut g, t, store);
    }

    fn install_locked(g: &mut Inner, t: &DriveTicket, store: &Arc<TreeStore>) {
        if t.discard.load(Ordering::SeqCst) {
            return;
        }
        let Some(d) = g.drive.as_mut() else { return };
        if d.installed {
            return;
        }
        d.installed = true;
        g.prev = Some((g.store.take(), g.mode));
        g.store = Some(store.clone());
        g.mode = "drive";
    }

    /// Runs the whole-drive scan to its end on the calling (background) thread.
    fn run_drive(&self, t: &DriveTicket, argv: &[String], mount: &Path, home: &Path, protected: Vec<PathBuf>) {
        // Runs on unwind too, so a panic can never leave the scan "pending".
        let _end = EndGuard { state: self, t };
        self.drive_inner(t, argv, mount, home, protected);
    }

    fn drive_inner(&self, t: &DriveTicket, argv: &[String], mount: &Path, home: &Path, protected: Vec<PathBuf>) {
        let StreamHandle { reader, wait } = match self.runner.stream(argv) {
            Ok(h) => h,
            Err(_) => {
                lock(&self.inner).notice = Some("The whole-drive scan could not be started.".into());
                return;
            }
        };
        // Declared before anything that can panic, so it drops (and waits) last
        // among them and always before the end guard in `run_drive` clears the flag.
        let mut child = ChildGuard(Some(wait));
        let reader = DriveReader { inner: reader, discard: t.discard.clone(), waiting: self.waiting.clone() };
        let store = Arc::new(TreeStore::new(mount.to_path_buf(), protected).with_view_only_outside(home.to_path_buf()));
        let mut on_top = |n: Node| {
            self.install(t, &store);
            store.put_top_level(n);
        };
        let stats = parse_find_stream_into(reader, mount, Some(&mut on_top), &|p| {
            if !t.discard.load(Ordering::Relaxed) {
                self.files.store(p.files, Ordering::Relaxed);
                self.bytes.store(p.bytes, Ordering::Relaxed);
            }
        });
        // The reader is gone (pipe closed); only now wait for the process.
        let status = child.finish();
        self.waiting.store(false, Ordering::SeqCst);
        if t.discard.load(Ordering::SeqCst) {
            return;
        }
        if stats.read_error {
            let mut g = lock(&self.inner);
            Self::undo_install(&mut g);
            g.notice = Some("The whole-drive scan stopped early, so its results were not kept.".into());
            return;
        }
        if stats.parsed == 0 {
            let note = match outcome(&Output { status, stdout: Vec::new(), stderr: Vec::new() }) {
                Outcome::Cancelled => "The password window was closed, so the whole-drive scan did not run.",
                Outcome::NoAgent => "The password was not accepted, or no password window could be shown, so the whole-drive scan did not run.",
                _ => "The whole-drive scan stopped before it found anything.",
            };
            lock(&self.inner).notice = Some(note.into());
            return;
        }
        store.finish();
        // Done: the previous map is no longer needed.
        let mut g = lock(&self.inner);
        Self::install_locked(&mut g, t, &store);
        if !t.discard.load(Ordering::SeqCst) {
            g.prev = None;
            if let Some(d) = g.drive.as_mut() {
                d.installed = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::{FakeRunner, StreamWait};
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::time::{Duration, Instant};

    const MOUNTS: &str = "/dev/a / btrfs rw 0 0\nproc /proc proc rw 0 0\n";

    fn rec(kind: &str, blocks: u64, ino: u64, path: &str) -> Vec<u8> {
        let mut v = format!("{kind}\t{blocks}\t{ino}\t1\t54\t1700000000.0\t{path}").into_bytes();
        v.push(0);
        v
    }

    fn chunk1() -> Vec<u8> {
        let mut s = rec("d", 8, 1, "/");
        s.extend(rec("d", 8, 2, "/a"));
        s.extend(rec("f", 8, 3, "/a/x"));
        s.extend(rec("f", 8, 4, "/b")); // completes /a
        s
    }

    /// A stream that blocks like a password prompt until data is sent.
    struct Chan {
        rx: Receiver<Vec<u8>>,
        left: Vec<u8>,
        closed: Arc<AtomicBool>,
    }
    impl Read for Chan {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.left.is_empty() {
                match self.rx.recv() {
                    Ok(v) => self.left = v,
                    Err(_) => return Ok(0),
                }
            }
            let n = self.left.len().min(buf.len());
            buf[..n].copy_from_slice(&self.left[..n]);
            self.left.drain(..n);
            Ok(n)
        }
    }
    impl Drop for Chan {
        fn drop(&mut self) {
            self.closed.store(true, Ordering::SeqCst);
        }
    }

    struct GateRunner {
        slot: Mutex<Option<Chan>>,
    }
    impl Runner for GateRunner {
        fn run(&self, _: &[String]) -> io::Result<Output> {
            Err(io::Error::other("unused"))
        }
        fn stream(&self, _: &[String]) -> io::Result<StreamHandle> {
            let c = self.slot.lock().unwrap().take().expect("one stream only");
            Ok(StreamHandle { reader: Box::new(c), wait: StreamWait::new(|| 0) })
        }
    }

    fn gate() -> (Arc<ScanState>, Sender<Vec<u8>>, Arc<AtomicBool>) {
        let (tx, rx) = channel();
        let closed = Arc::new(AtomicBool::new(false));
        let r = GateRunner { slot: Mutex::new(Some(Chan { rx, left: Vec::new(), closed: closed.clone() })) };
        let st = Arc::new(ScanState::new(Arc::new(r), PromptGate::new()));
        lock(&st.inner).store = Some(Arc::new(TreeStore::new(PathBuf::from("/prev"), vec![])));
        (st, tx, closed)
    }

    fn until(what: &str, f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(5), "timed out: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn start(st: &Arc<ScanState>) -> std::thread::JoinHandle<()> {
        let t = st.begin_drive().unwrap();
        let me = st.clone();
        std::thread::spawn(move || me.run_drive(&t, &["/usr/bin/pkexec".to_string()], Path::new("/"), Path::new("/h/u"), vec![]))
    }

    fn current_root(st: &ScanState) -> PathBuf {
        lock(&st.inner).store.as_ref().unwrap().list(Path::new("/prev"), 1).map(|_| PathBuf::from("/prev")).unwrap_or_else(|| PathBuf::from("/"))
    }

    /// A stream whose reader panics and whose child "exits" only when released.
    struct PanicRunner {
        release: Mutex<Option<Receiver<()>>>,
        waited: Arc<AtomicBool>,
    }
    struct Boom;
    impl Read for Boom {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("parser blew up");
        }
    }
    impl Runner for PanicRunner {
        fn run(&self, _: &[String]) -> io::Result<Output> {
            Err(io::Error::other("unused"))
        }
        fn stream(&self, _: &[String]) -> io::Result<StreamHandle> {
            let rx = self.release.lock().unwrap().take().unwrap();
            let waited = self.waited.clone();
            Ok(StreamHandle {
                reader: Box::new(Boom),
                wait: StreamWait::new(move || {
                    let _ = rx.recv(); // blocks like a still-open password prompt
                    waited.store(true, Ordering::SeqCst);
                    0
                }),
            })
        }
    }

    #[test]
    fn a_panic_waits_for_the_child_before_clearing_the_pending_flag() {
        let (tx, rx) = channel();
        let waited = Arc::new(AtomicBool::new(false));
        let st = Arc::new(ScanState::new(Arc::new(PanicRunner { release: Mutex::new(Some(rx)), waited: waited.clone() }), PromptGate::new()));
        let h = start(&st);
        std::thread::sleep(Duration::from_millis(150)); // the panic has happened by now
        assert!(st.drive_pending(), "still pending while the child lives");
        assert_eq!(st.gate.busy(), Some(gate::SCAN), "the gate is held while the child lives");
        assert_eq!(st.begin_drive().err().as_deref(), Some(DRIVE_BUSY), "no second pkexec can start");
        assert!(!waited.load(Ordering::SeqCst));
        tx.send(()).unwrap(); // the child exits
        assert!(h.join().is_err(), "the thread did panic");
        assert!(waited.load(Ordering::SeqCst));
        assert!(!st.drive_pending());
        assert_eq!(st.gate.busy(), None, "released once the child was waited for");
        assert!(!st.status().scanning);
        assert!(st.begin_drive().is_ok());
    }

    #[test]
    fn drive_scan_fills_the_map_and_marks_outside_home_view_only() {
        let f = FakeRunner::new().reply(&["/usr/bin/pkexec", "/usr/bin/find"], 0, &chunk1(), b"");
        let st = Arc::new(ScanState::new(Arc::new(f), PromptGate::new()));
        let t = st.begin_drive().unwrap();
        assert!(st.status().waiting_for_password);
        let argv = find_scan(Path::new("/"), &[PathBuf::from("/")], &[]).unwrap();
        st.run_drive(&t, &argv, Path::new("/"), Path::new("/h/u"), vec![]);
        let s = st.status();
        assert_eq!((s.mode.as_str(), s.scanning, s.waiting_for_password, s.notice), ("drive", false, false, None));
        let l = st.list(Path::new("/"), 10).unwrap();
        assert!(!l.scanning);
        assert_eq!(l.total, (8 + 8 + 8 + 8) * 512 - 8 * 512);
        assert!(l.entries.iter().all(|e| e.view_only));
    }

    #[test]
    fn nothing_parsed_keeps_the_previous_map_with_a_plain_message() {
        for (code, want) in [(126, "The password window was closed, so the whole-drive scan did not run."), (127, "The password was not accepted, or no password window could be shown, so the whole-drive scan did not run.")] {
            let f = FakeRunner::new().reply(&["/usr/bin/pkexec"], code, b"", b"");
            let st = Arc::new(ScanState::new(Arc::new(f), PromptGate::new()));
            lock(&st.inner).store = Some(Arc::new(TreeStore::new(PathBuf::from("/prev"), vec![])));
            let t = st.begin_drive().unwrap();
            st.run_drive(&t, &["/usr/bin/pkexec".into()], Path::new("/"), Path::new("/h"), vec![]);
            let s = st.status();
            assert_eq!((s.mode.as_str(), s.notice.as_deref(), s.scanning), ("home", Some(want), false));
            assert_eq!(current_root(&st), PathBuf::from("/prev"));
        }
    }

    #[test]
    fn second_whole_drive_scan_is_refused_while_pending() {
        let (st, tx, _closed) = gate();
        let h = start(&st);
        assert_eq!(st.begin_drive().err().as_deref(), Some(DRIVE_BUSY));
        let ok = st.start_drive(Path::new("/"), MOUNTS, PathBuf::from("/h"), vec![]);
        assert_eq!(ok.err().as_deref(), Some(DRIVE_BUSY));
        drop(tx);
        h.join().unwrap();
        assert!(st.begin_drive().is_ok());
    }

    #[test]
    fn whole_drive_scan_is_refused_while_a_cleanup_runs() {
        let (st, _tx, _closed) = gate();
        let held = st.gate.try_begin(gate::CLEANUP).unwrap();
        assert_eq!(st.begin_drive().err().as_deref(), Some(OTHER_PASSWORD_JOB));
        assert!(!st.drive_pending());
        drop(held);
        assert!(st.begin_drive().is_ok());
        assert!(st.drive_pending());
    }

    #[test]
    fn a_normal_scan_holds_the_gate_while_its_child_is_alive_and_frees_it_after() {
        struct Spy {
            gate: PromptGate,
            at_wait: Arc<Mutex<Vec<Option<&'static str>>>>,
        }
        impl Runner for Spy {
            fn run(&self, _: &[String]) -> io::Result<Output> {
                Err(io::Error::other("unused"))
            }
            fn stream(&self, _: &[String]) -> io::Result<StreamHandle> {
                let (gate, seen) = (self.gate.clone(), self.at_wait.clone());
                Ok(StreamHandle {
                    reader: Box::new(io::Cursor::new(chunk1())),
                    wait: StreamWait::new(move || {
                        seen.lock().unwrap().push(gate.busy()); // the child is still "alive" here
                        0
                    }),
                })
            }
        }
        let gate = PromptGate::new();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let st = Arc::new(ScanState::new(Arc::new(Spy { gate: gate.clone(), at_wait: seen.clone() }), gate.clone()));
        let h = start(&st);
        h.join().unwrap();
        assert_eq!(*seen.lock().unwrap(), vec![Some(gate::SCAN)]);
        assert_eq!(gate.busy(), None);
        assert_eq!(st.status().mode, "drive");
    }

    #[test]
    fn other_holders_of_the_gate_get_a_plain_refusal() {
        let (st, _tx, _closed) = gate();
        let _held = st.gate.try_begin("something else").unwrap();
        assert_eq!(st.begin_drive().err().as_deref(), Some(gate::busy_text("something else").as_str()));
    }

    #[test]
    fn cancel_before_first_record_closes_nothing_and_discards_later() {
        let (st, tx, closed) = gate();
        let h = start(&st);
        assert!(st.status().waiting_for_password);
        st.cancel();
        std::thread::sleep(Duration::from_millis(150));
        assert!(!h.is_finished());
        assert!(!closed.load(Ordering::SeqCst), "the stream must stay open while the password window may be open");
        assert!(st.begin_drive().is_err(), "still pending: no second pkexec");
        tx.send(chunk1()).unwrap();
        h.join().unwrap();
        assert!(closed.load(Ordering::SeqCst));
        let s = st.status();
        assert_eq!((s.mode.as_str(), s.scanning, s.waiting_for_password), ("home", false, false));
        assert_eq!(current_root(&st), PathBuf::from("/prev"));
        drop(tx);
    }

    #[test]
    fn cancel_after_first_record_closes_the_pipe_and_restores_the_map() {
        let (st, tx, closed) = gate();
        let h = start(&st);
        tx.send(chunk1()).unwrap();
        until("map goes live", || st.status().mode == "drive");
        assert!(!st.status().waiting_for_password);
        st.cancel();
        assert_eq!(st.status().mode, "home");
        assert_eq!(current_root(&st), PathBuf::from("/prev"));
        tx.send(rec("f", 8, 9, "/c")).unwrap();
        h.join().unwrap();
        assert!(closed.load(Ordering::SeqCst), "reader dropped so find ends by itself");
        assert_eq!(current_root(&st), PathBuf::from("/prev"));
        drop(tx);
    }

    #[test]
    fn home_scan_discards_a_pending_drive_scan_without_closing_it() {
        let (st, tx, closed) = gate();
        let h = start(&st);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("f.txt"), b"hello").unwrap();
        st.start_home(dir.path().to_path_buf(), vec![]);
        until("home scan done", || !st.status().scanning);
        assert!(!closed.load(Ordering::SeqCst));
        assert!(st.list(dir.path(), 10).unwrap().entries.iter().any(|e| e.name == "f.txt"));
        tx.send(chunk1()).unwrap();
        h.join().unwrap();
        assert!(closed.load(Ordering::SeqCst));
        assert_eq!(st.status().mode, "home");
        assert!(st.list(dir.path(), 10).is_some());
        drop(tx);
    }

    #[test]
    fn panicking_drive_thread_clears_pending() {
        struct Boom;
        impl Read for Boom {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                panic!("reader exploded");
            }
        }
        struct PanicRunner;
        impl Runner for PanicRunner {
            fn run(&self, _: &[String]) -> io::Result<Output> {
                Err(io::Error::other("unused"))
            }
            fn stream(&self, _: &[String]) -> io::Result<StreamHandle> {
                Ok(StreamHandle { reader: Box::new(Boom), wait: StreamWait::new(|| 0) })
            }
        }
        let st = Arc::new(ScanState::new(Arc::new(PanicRunner), PromptGate::new()));
        let t = st.begin_drive().unwrap();
        let me = st.clone();
        let r = std::thread::spawn(move || me.run_drive(&t, &["/usr/bin/pkexec".to_string()], Path::new("/"), Path::new("/h"), vec![])).join();
        assert!(r.is_err());
        let s = st.status();
        assert_eq!((s.scanning, s.waiting_for_password), (false, false));
        assert!(st.begin_drive().is_ok());
    }

    #[test]
    fn read_error_keeps_the_previous_map() {
        struct Fail(Vec<u8>);
        impl Read for Fail {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                if self.0.is_empty() {
                    return Err(io::Error::other("broken pipe"));
                }
                let n = b.len().min(self.0.len());
                b[..n].copy_from_slice(&self.0[..n]);
                self.0.drain(..n);
                Ok(n)
            }
        }
        struct R(Vec<u8>);
        impl Runner for R {
            fn run(&self, _: &[String]) -> io::Result<Output> {
                Err(io::Error::other("unused"))
            }
            fn stream(&self, _: &[String]) -> io::Result<StreamHandle> {
                Ok(StreamHandle { reader: Box::new(Fail(self.0.clone())), wait: StreamWait::new(|| 0) })
            }
        }
        let st = Arc::new(ScanState::new(Arc::new(R(chunk1())), PromptGate::new()));
        lock(&st.inner).store = Some(Arc::new(TreeStore::new(PathBuf::from("/prev"), vec![])));
        let t = st.begin_drive().unwrap();
        st.run_drive(&t, &["/usr/bin/pkexec".to_string()], Path::new("/"), Path::new("/h"), vec![]);
        let s = st.status();
        assert_eq!(s.mode, "home");
        assert_eq!(s.notice.as_deref(), Some("The whole-drive scan stopped early, so its results were not kept."));
        assert_eq!(current_root(&st), PathBuf::from("/prev"));
    }

    #[test]
    fn stopped_home_scan_is_reported_until_a_new_scan_starts() {
        let st = Arc::new(ScanState::new(Arc::new(FakeRunner::new()), PromptGate::new()));
        st.cancel();
        assert!(!st.status().stopped, "nothing was running");
        lock(&st.inner).running = true;
        st.cancel();
        assert!(st.status().stopped);
        let dir = tempfile::tempdir().unwrap();
        st.start_home(dir.path().to_path_buf(), vec![]);
        assert!(!st.status().stopped);
        until("home scan done", || !st.status().scanning);
        assert!(!st.status().stopped);
    }

    #[test]
    fn cancelling_a_pending_drive_scan_does_not_mark_the_map_stopped() {
        let (st, tx, _closed) = gate();
        let h = start(&st);
        st.cancel();
        assert!(!st.status().stopped);
        tx.send(chunk1()).unwrap();
        h.join().unwrap();
        assert!(!st.status().stopped);
        drop(tx);
    }

    #[test]
    fn status_names_the_root_of_the_current_map() {
        let st = Arc::new(ScanState::new(Arc::new(FakeRunner::new()), PromptGate::new()));
        assert_eq!(st.status().root, "");
        let dir = tempfile::tempdir().unwrap();
        st.start_home(dir.path().to_path_buf(), vec![]);
        assert_eq!(st.status().root, dir.path().to_string_lossy());
        until("home scan done", || !st.status().scanning);
    }

    #[test]
    fn lookup_finds_exact_entries_only() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("d")).unwrap();
        std::fs::write(dir.path().join("d/f.txt"), b"hello").unwrap();
        let st = Arc::new(ScanState::new(Arc::new(FakeRunner::new()), PromptGate::new()));
        st.start_home(dir.path().to_path_buf(), vec![]);
        until("home scan done", || !st.status().scanning);
        assert!(st.lookup(&dir.path().join("d/f.txt")).is_some());
        assert!(st.lookup(&dir.path().join("d")).is_some());
        assert!(st.lookup(&dir.path().join("d/nope")).is_none());
        assert!(st.lookup(Path::new("")).is_none());
    }

    #[test]
    fn a_long_hidden_window_lets_go_of_the_map_but_never_during_a_scan_or_a_trash_preview() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a"), b"x").unwrap();
        let st = Arc::new(ScanState::new(Arc::new(FakeRunner::new()), PromptGate::new()));
        st.start_home(t.path().to_path_buf(), vec![]);
        for _ in 0..500 {
            if !st.status().scanning {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!st.status().root.is_empty());
        let later = Instant::now() + Duration::from_secs(660);
        assert!(!st.drop_stale_tree(later, false), "the window is showing");
        st.window_hidden(true);
        assert!(!st.drop_stale_tree(Instant::now() + Duration::from_secs(60), false), "not long enough");
        assert!(!st.drop_stale_tree(later, true), "a trash preview is waiting");
        assert!(st.list(t.path(), 10).is_some());
        assert!(st.drop_stale_tree(later, false));
        assert!(st.status().root.is_empty() && st.list(t.path(), 10).is_none(), "as on the first visit");
        assert!(!st.drop_stale_tree(later, false), "nothing left to drop");
        // a pending whole-drive scan is never touched
        let st2 = Arc::new(ScanState::new(Arc::new(FakeRunner::new()), PromptGate::new()));
        st2.start_home(t.path().to_path_buf(), vec![]);
        for _ in 0..500 {
            if !st2.status().scanning {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        st2.window_hidden(true);
        st2.begin_drive().unwrap();
        assert!(!st2.drop_stale_tree(later, false));
        st2.window_hidden(false);
        assert!(!st2.drop_stale_tree(later, false));
    }

    #[test]
    fn no_whole_drive_scan_starts_once_quit_was_requested() {
        let gate = PromptGate::new();
        let st = Arc::new(ScanState::new(Arc::new(FakeRunner::new()), gate.clone()));
        gate.set_closing();
        assert_eq!(st.start_drive(Path::new("/"), MOUNTS, PathBuf::from("/h"), vec![]).unwrap_err(), "Lunaris is closing.");
        assert!(!st.drive_pending());
    }

    #[test]
    fn rejects_unknown_mount_before_asking_for_a_password() {
        let f = Arc::new(FakeRunner::new());
        let st = Arc::new(ScanState::new(f.clone(), PromptGate::new()));
        assert!(st.start_drive(Path::new("/etc"), MOUNTS, PathBuf::from("/h"), vec![]).is_err());
        assert!(f.calls().is_empty());
        assert!(!st.status().scanning);
    }

    #[test]
    fn a_finished_home_scan_gives_the_lists_and_a_trashed_file_leaves_them() {
        let st = Arc::new(ScanState::new(Arc::new(FakeRunner::new()), PromptGate::new()));
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("models")).unwrap();
        std::fs::write(dir.path().join("a.bin"), vec![1u8; 200_000]).unwrap();
        std::fs::write(dir.path().join("b.bin"), vec![1u8; 100_000]).unwrap();
        std::fs::write(dir.path().join("models/w.bin"), vec![1u8; 900_000]).unwrap();
        assert!(!st.big_view(dir.path()).ready, "nothing is listed before a scan");
        st.start_home(dir.path().to_path_buf(), vec![dir.path().join("models")]);
        until("home scan done", || !st.status().scanning);
        let v = st.big_view(dir.path());
        assert!(v.ready);
        assert_eq!(v.largest.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["a.bin", "b.bin"]);
        assert_eq!(v.largest[0].folder, "~");
        st.forget(&dir.path().join("a.bin"));
        assert_eq!(st.big_view(dir.path()).largest.len(), 1);
    }

    #[test]
    fn a_model_file_anywhere_is_measured_and_marked_but_never_listed_as_a_big_file() {
        use crate::scan::models::{testing::model, MODEL_MIN};
        let st = Arc::new(ScanState::new(Arc::new(FakeRunner::new()), PromptGate::new()));
        let dir = tempfile::tempdir().unwrap();
        let m = model(&dir.path().join("Projects/art/base.SAFETENSORS"), MODEL_MIN);
        // Some of it is really on the disk, so it would be on the list by its size.
        std::io::Write::write_all(&mut std::fs::OpenOptions::new().write(true).open(&m).unwrap(), &vec![1u8; 300_000]).unwrap();
        std::fs::write(dir.path().join("Projects/a.bin"), vec![1u8; 200_000]).unwrap();
        std::fs::create_dir(dir.path().join("Other")).unwrap();
        st.start_home(dir.path().to_path_buf(), vec![]);
        until("home scan done", || !st.status().scanning);
        assert_eq!(st.big_view(dir.path()).largest.iter().map(|r| r.name.clone()).collect::<Vec<_>>(), ["a.bin"]);
        for p in ["Projects", "Projects/art", "Projects/art/base.SAFETENSORS"] {
            assert!(st.lookup(&dir.path().join(p)).unwrap().models, "{p}");
        }
        assert!(!st.lookup(&dir.path().join("Other")).unwrap().models && !st.lookup(&dir.path().join("Projects/a.bin")).unwrap().models);
    }

    #[test]
    fn nothing_of_a_model_store_is_listed_and_all_of_it_is_marked() {
        let st = Arc::new(ScanState::new(Arc::new(FakeRunner::new()), PromptGate::new()));
        let dir = tempfile::tempdir().unwrap();
        crate::scan::models::testing::store(&dir.path().join("ai/hub/models--a--b"));
        std::fs::write(dir.path().join("ai/a.bin"), vec![1u8; 200_000]).unwrap();
        st.start_home(dir.path().to_path_buf(), vec![]);
        until("home scan done", || !st.status().scanning);
        assert_eq!(st.big_view(dir.path()).largest.iter().map(|r| r.name.clone()).collect::<Vec<_>>(), ["a.bin"]);
        for p in ["ai", "ai/hub", "ai/hub/models--a--b", "ai/hub/models--a--b/blobs", "ai/hub/models--a--b/blobs/0a1b"] {
            assert!(st.lookup(&dir.path().join(p)).unwrap().models, "{p}");
        }
        assert!(!st.lookup(&dir.path().join("ai/a.bin")).unwrap().models);
    }

    #[test]
    fn what_is_in_the_trash_is_measured_but_not_in_the_big_file_lists() {
        let st = Arc::new(ScanState::new(Arc::new(FakeRunner::new()), PromptGate::new()));
        let dir = tempfile::tempdir().unwrap();
        let trash = dir.path().join(".local/share/Trash/files");
        std::fs::create_dir_all(&trash).unwrap();
        std::fs::write(dir.path().join("a.bin"), vec![1u8; 200_000]).unwrap();
        std::fs::write(trash.join("thrown-away.bin"), vec![1u8; 900_000]).unwrap();
        st.start_home(dir.path().to_path_buf(), vec![]);
        until("home scan done", || !st.status().scanning);
        assert_eq!(st.big_view(dir.path()).largest.iter().map(|r| r.name.clone()).collect::<Vec<_>>(), ["a.bin"]);
        assert!(st.lookup(&trash.join("thrown-away.bin")).is_some_and(|e| e.size >= 900_000), "the map still counts it");
    }
}
