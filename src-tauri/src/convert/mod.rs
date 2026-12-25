//! The drive conversion helper (version 5, Storage): a guided way to move the contents of a Windows-format
//! partition off, let the owner format it themselves, and move the contents back.
//!
//! THE RULE ABOVE ALL: Lunaris never formats, erases, repartitions or force-unmounts anything, and never
//! deletes the owner's files on the drive. It only reads the drive, writes into a holding folder it made,
//! checks, and SHOWS commands. Nothing suggests erasing before two checked places hold the data.
//!
//! The pieces: `model` (the job and what may follow what, pure), `store` (the private job file), `ident` (who
//! the partition is), `fsview` (file systems behind a trait, the rules for where the copy may go), `engine`
//! (measure, copy, check), `reformat` (the commands, shown as text, and noticing that they were run), `view`
//! (the words), and this file: the service that ties them to the drive service and runs the workers.

pub mod engine;
pub mod fsview;
pub mod ident;
pub mod model;
pub mod reformat;
pub mod store;
pub mod view;
mod work;
#[cfg(test)]
mod testsupport;

use crate::actionlog::{self, ActionEntry};
use crate::dupes::FolderDialog;
use crate::health::udisks;
use crate::mounting::system::real_drives;
use crate::mounting::{is_allowed_mount, is_core_mount, Block, Detailed, Kind, Mounting, SystemUse};
use crate::paths::{tilde, Paths};
use crate::trashcan::{Env as TrashEnv, Tree, Trasher, Trashcan};
use engine::{Ctl, Progress};
use fsview::{FsView, MountLine, Place, PlaceCtx};
use ident::{identity_of, locate, Located};
use model::*;
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use view::{ProposalView, View, NOT_CONNECTED, NO_SERVICE, WINDOWS_DIRTY};

/// The `action` of a line in the action log. Lines hold counts and sizes, never a file name.
pub const ACTION: &str = "drive conversion";

/// Folder in which holding copies are made, below the place the owner or Lunaris chose.
pub const HOLDING_DIR: &str = "Lunaris holding";
/// Inside a holding folder: the copy of the drive, and the working folder for files being written.
pub const FILES_DIR: &str = "files";
const WORK_DIR: &str = ".partial";

#[derive(Clone)]
/// What the commands know about the owner and the moment.
pub struct Cx {
    pub now_s: i64,
    pub home: PathBuf,
    pub protected: Vec<PathBuf>,
    pub uid: u32,
    pub gid: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    Measure,
    Copy,
    Verify,
    CopyBack,
    VerifyBack,
}

/// How the copy engine is tuned (the tests make it eager).
#[derive(Clone, Copy)]
pub struct Tuning {
    pub recheck_bytes: u64,
    pub reserve: u64,
    /// How long a look at the drive may be reused by the view.
    pub view_age: Duration,
    /// Tests only: temp folders cannot be under `/run/media`, so any mount counts as a place Lunaris may use.
    #[cfg(test)]
    pub test_any_mount: bool,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning { recheck_bytes: 64 << 20, reserve: 256 << 20, view_age: Duration::from_secs(5), #[cfg(test)] test_any_mount: false }
    }
}

/// A fresh look at the drive.
#[derive(Clone)]
struct Fresh {
    conn: Connection,
    /// Where it is mounted (a place Lunaris may use), when it is.
    mount: Option<PathBuf>,
    device: String,
    block: Option<Block>,
    /// The whole drive the partition is on, as the service lists it (the block itself when there is no partition table).
    disk: Option<Block>,
    kind: Option<Kind>,
    id: String,
}

impl Fresh {
    fn of(conn: Connection) -> Fresh {
        Fresh { conn, mount: None, device: String::new(), block: None, disk: None, kind: None, id: String::new() }
    }
}

struct St {
    job: Option<Job>,
    damaged: Option<String>,
    run: Run,
    ctl: Arc<Ctl>,
    gen: u64,
    work: Option<Work>,
    error: Option<String>,
    issued: Vec<(String, PathBuf)>,
    fresh: Option<(Instant, Fresh)>,
    saved_at: Instant,
    /// When (and for which job) the final check before the commands last passed. Never saved: a restart forgets it.
    final_ok: Option<(Instant, i64, String)>,
}

/// How long a passed final check lets the commands stay on screen.
pub const FINAL_FOR: Duration = Duration::from_secs(60);

pub struct Convert {
    paths: Paths,
    salt: String,
    mounting: Arc<Mounting>,
    fs: Arc<dyn FsView>,
    tune: Tuning,
    st: Mutex<St>,
    prog: Arc<Progress>,
    acting: Mutex<()>,
    /// The final check before the commands is walking the drive and the copy (it can be stopped, not paused).
    final_running: std::sync::atomic::AtomicBool,
    final_cancel: std::sync::atomic::AtomicBool,
    final_walked: std::sync::atomic::AtomicU64,
}

/// The saved facts of an interrupted job, for the Advice card.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CardView {
    pub step: u8,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Candidate {
    pub id: String,
    pub title: String,
    pub drive: String,
    pub fs: String,
    pub size_bytes: u64,
    pub mounted: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Candidates {
    pub rows: Vec<Candidate>,
    pub note: String,
    /// A job exists and is not finished: starting another is refused.
    pub job_waiting: bool,
    /// Conversions that ended while a holding copy existed: where it is and whether it still does.
    pub past: Vec<store::PastView>,
    /// Says so when a damaged list of past conversions was set aside (empty otherwise).
    pub past_notice: String,
}

fn lock(m: &Mutex<St>) -> MutexGuard<'_, St> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Lowest priority for the processor and the disk: this reads and writes a lot, and the computer stays usable.
fn be_gentle() {
    // SAFETY: only changes the calling thread's own priorities; a failure leaves the normal ones.
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS, tid, 10);
        libc::syscall(libc::SYS_ioprio_set, 1, 0, (2 << 13) | 7);
    }
}

fn eligible_fs(t: &str) -> bool {
    matches!(t, "ntfs" | "ntfs3" | "exfat" | "vfat")
}

fn dirty_words(why: &str) -> bool {
    let low = why.to_lowercase();
    ["hibernat", "unclean", "dirty", "fast restart", "fast boot", "fast startup", "not cleanly", "windows cache", "windows"].iter().any(|k| low.contains(k))
}

impl Convert {
    pub fn new(paths: Paths, salt: String, mounting: Arc<Mounting>, fs: Arc<dyn FsView>) -> Arc<Convert> {
        Convert::with_tuning(paths, salt, mounting, fs, Tuning::default())
    }

    pub fn with_tuning(paths: Paths, salt: String, mounting: Arc<Mounting>, fs: Arc<dyn FsView>, tune: Tuning) -> Arc<Convert> {
        let (job, damaged) = match store::load(&paths) {
            store::Loaded::Nothing => (None, None),
            store::Loaded::Job(j) => (Some(*j), None),
            store::Loaded::Damaged(why) => (None, Some(why)),
        };
        Arc::new(Convert {
            paths,
            salt,
            mounting,
            fs,
            tune,
            st: Mutex::new(St { job, damaged, run: Run::Idle, ctl: Arc::new(Ctl::default()), gen: 0, work: None, error: None, issued: Vec::new(), fresh: None, saved_at: Instant::now(), final_ok: None }),
            final_running: std::sync::atomic::AtomicBool::new(false),
            final_cancel: std::sync::atomic::AtomicBool::new(false),
            final_walked: std::sync::atomic::AtomicU64::new(0),
            prog: Arc::new(Progress::default()),
            acting: Mutex::new(()),
        })
    }

    fn st(&self) -> MutexGuard<'_, St> {
        lock(&self.st)
    }

    fn log(&self, now_s: i64, ok: bool, message: String) {
        let _ = actionlog::append(&self.paths, &ActionEntry { time: now_s, action: ACTION.into(), target: "drive conversion".into(), freed_bytes: 0, ok, message });
    }

    /// Saves the job; a failure to save is told to the owner (the job would not survive a restart).
    fn save(&self, st: &mut St) {
        st.saved_at = Instant::now();
        if let Some(j) = &st.job {
            if store::save(&self.paths, j).is_err() {
                st.error = Some("Lunaris could not save the state of this job. If the computer restarts now, it may not remember where it was.".into());
            }
        }
    }

    // ---- looking at the drive ----

    /// A fresh look at the partition the job is about, from the drive service.
    fn look(&self, job: &Job) -> Fresh {
        let Some(list) = self.mounting.detailed() else { return Fresh::of(Connection::Unknown) };
        let blocks: Vec<Block> = list.iter().map(|d| d.block.clone()).collect();
        let id = job.current_identity();
        let post = job.state_is_after_reformat();
        let found = locate(&id, &blocks, &self.salt);
        if let Located::Same(b) = found {
            self.learn(job, b);
        }
        // The old filesystem is still somewhere: what Lunaris took for the erased drive may be another one.
        if post && blocks.iter().any(|b| b.has_filesystem && b.uuid == job.source.uuid) {
            return Fresh::of(Connection::Different { why: "A drive with the old id of this job is connected, so Lunaris cannot be sure which drive was erased. Disconnect the one you do not mean, then try again.".into() });
        }
        let disk_of = |b: &Block| b.drives.first().filter(|_| b.direct).and_then(|n| blocks.iter().find(|o| o.device.strip_prefix("/dev/") == Some(n.as_str()))).cloned();
        match found {
            Located::Absent => Fresh::of(Connection::NotConnected),
            Located::Mismatch(why) => Fresh::of(Connection::Different { why }),
            Located::Unsure if job.state == State::AwaitingReformat => Fresh::of(Connection::Different { why: reformat::UNSURE.into() }),
            Located::Unsure => Fresh::of(Connection::Different { why: "Lunaris cannot tell whether this is the drive you chose. If yours is not connected, connect it.".into() }),
            Located::Changed(b) => {
                if job.state == State::AwaitingReformat {
                    Fresh { conn: Connection::Connected { mounted: false, read_only: false }, mount: None, device: b.device.clone(), block: Some(b.clone()), disk: disk_of(b), kind: None, id: String::new() }
                } else {
                    Fresh::of(Connection::Different { why: "The drive's format or id is not what it was when you chose it.".into() })
                }
            }
            Located::Same(b) => {
                let d = list.iter().find(|d| d.block.path == b.path);
                // (After the erase the job's own new filesystem may be in the system's table: only files are written then.)
                if let Some(d) = d.filter(|d| d.on_root_drive && !post) {
                    return Fresh::of(Connection::Different { why: if d.system_known { "The running system uses this drive now." } else { "Lunaris cannot tell whether the running system uses this drive." }.into() });
                }
                let kind = d.and_then(|d| d.kind);
                let mount = d.and_then(|d| self.usable_mount(d, post));
                if d.is_some_and(|d| !d.block.mount_points.is_empty() && mount.is_none()) {
                    return Fresh::of(Connection::Different { why: "The drive is mounted in a place Lunaris does not use (or as part of the system). Unmount it, or let Lunaris open it.".into() });
                }
                let ro = mount.as_ref().is_some_and(|m| self.fs.mounts().iter().any(|l| &l.point == m && l.read_only));
                Fresh {
                    conn: Connection::Connected { mounted: mount.is_some(), read_only: ro },
                    mount,
                    device: b.device.clone(),
                    block: Some(b.clone()),
                    disk: disk_of(b),
                    kind,
                    id: d.map(|d| d.id.clone()).unwrap_or_default(),
                }
            }
        }
    }

    /// Keeps what a look adds to what is known about the job's drive (see `ident::learn`); saved only when it is new.
    fn learn(&self, job: &Job, same: &Block) {
        let mut st = self.st();
        let Some(j) = st.job.as_mut().filter(|j| j.id == job.id) else { return };
        let before = j.source.clone();
        ident::learn(&mut j.source, same, &self.salt);
        if j.source != before {
            self.save(&mut st);
        }
    }

    #[cfg(test)]
    fn test_any(&self, kind: Option<Kind>) -> bool {
        self.tune.test_any_mount && matches!(kind, Some(Kind::BySystem))
    }

    #[cfg(not(test))]
    fn test_any(&self, _kind: Option<Kind>) -> bool {
        false
    }

    /// The folder a drive is mounted at that Lunaris may use: for the Windows-format drive only the places the
    /// mounting rules allow; for the new filesystem also a mount the system made (the owner may have listed it), but
    /// never as one of the folders that are the system.
    fn usable_mount(&self, d: &Detailed, post_reformat: bool) -> Option<PathBuf> {
        let any = self.test_any(d.kind);
        let ok = match d.kind {
            Some(Kind::Unmount) => true,
            Some(Kind::Startup | Kind::BySystem) => post_reformat || any,
            Some(Kind::System) => post_reformat && !d.block.mount_points.iter().any(|m| is_core_mount(m)),
            _ => false,
        };
        if !ok {
            return None;
        }
        d.block.mount_points.iter().find(|m| (post_reformat || any || is_allowed_mount(m)) && !m.contains('\u{fffd}') && Path::new(m).is_absolute()).map(PathBuf::from)
    }

    /// The cached look, or a new one when it is older than `max_age` (never while a worker runs).
    fn fresh_cached(&self, job: &Job, max_age: Duration) -> Fresh {
        {
            let st = self.st();
            if let Some((at, f)) = &st.fresh {
                if at.elapsed() < max_age || st.run != Run::Idle {
                    return f.clone();
                }
            }
        }
        let f = self.look(job);
        self.st().fresh = Some((Instant::now(), f.clone()));
        f
    }

    // ---- choosing the drive ----

    /// The partitions that may be converted. A fresh read of the drive service; ids are the mounting module's own.
    pub fn candidates(&self) -> Candidates {
        let job_waiting = self.st().job.as_ref().is_some_and(|j| !j.state.is_terminal());
        let Some(list) = self.mounting.detailed() else {
            return Candidates { rows: Vec::new(), note: NO_SERVICE.into(), job_waiting, past: store::past_views(&self.paths), past_notice: store::past_notice(&self.paths) };
        };
        let mut rows = Vec::new();
        let (mut hidden, mut reasons) = (0, Vec::new());
        for d in list.iter().filter(|d| eligible_fs(&d.block.fs_type) && d.block.has_filesystem) {
            match self.why_not(d) {
                None => rows.push(Candidate {
                    id: d.id.clone(),
                    title: view::plain(&d.block.label, 40).chars().collect::<String>(),
                    drive: view::plain(&d.block.drive_model, 60),
                    fs: d.block.fs_type.clone(),
                    size_bytes: d.block.size_bytes,
                    mounted: !d.block.mount_points.is_empty(),
                }),
                Some(why) => {
                    hidden += 1;
                    if !reasons.contains(&why) {
                        reasons.push(why);
                    }
                }
            }
        }
        for r in &mut rows {
            if r.title.is_empty() {
                r.title = format!("{} partition", r.fs.to_uppercase());
            }
        }
        let mut note = if rows.is_empty() { "No Windows-format partition (NTFS, exFAT or FAT32) that Lunaris can convert is connected.".to_string() } else { String::new() };
        if hidden > 0 {
            note = format!("{note} {hidden} {}Windows-format {} not offered: {}.", if rows.is_empty() { "" } else { "more " }, if hidden == 1 { "partition is" } else { "partitions are" }, reasons.join("; ")).trim().to_string();
        }
        Candidates { rows, note, job_waiting, past: store::past_views(&self.paths), past_notice: store::past_notice(&self.paths) }
    }

    /// Why a partition cannot be converted, in words that end "it is ...".
    fn why_not(&self, d: &Detailed) -> Option<&'static str> {
        let b = &d.block;
        if d.on_root_drive {
            return Some(if d.system_known { "on a drive the running system uses" } else { "on a drive Lunaris cannot tell from the running system\u{2019}s" });
        }
        if b.crypto_backing.is_some() || b.usage == "crypto" {
            return Some("encrypted");
        }
        // (`NotAsked`: made-up blocks in the tests.)
        if !b.direct && b.system != SystemUse::NotAsked {
            return Some("inside LVM, RAID or a disk image");
        }
        if b.fstab || d.kind == Some(Kind::Startup) {
            return Some("mounted by the system at start-up");
        }
        if !d.fstab_readable {
            return Some("not safe to judge, because the system\u{2019}s list of mounts could not be read");
        }
        if matches!(d.kind, Some(Kind::System | Kind::BySystem)) {
            return Some("mounted by the system");
        }
        if b.uuid.is_empty() {
            return Some("without an id Lunaris could know it by");
        }
        if !matches!(d.kind, Some(Kind::Mount | Kind::Unmount)) || b.size_bytes == 0 || b.usage != "filesystem" || b.md_member || b.hint_ignore || !safe_device_name(&b.device) {
            return Some("of a kind Lunaris does not handle");
        }
        None
    }

    /// Starts a job for the partition the owner picked (by the id of the last list).
    pub fn choose(&self, id: &str, cx: &Cx) -> Result<String, String> {
        let _g = self.acting_lock()?;
        {
            let st = self.st();
            if st.damaged.is_some() {
                return Err("A saved job could not be read. Set it aside first.".into());
            }
            if st.job.as_ref().is_some_and(|j| !j.state.is_terminal()) {
                return Err("A drive conversion is already in progress. Finish or stop it first.".into());
            }
            if st.run != Run::Idle {
                return Err("Something is still running.".into());
            }
        }
        let list = self.mounting.detailed().ok_or_else(|| NO_SERVICE.to_string())?;
        let d = list.iter().find(|d| d.id == id).ok_or("That drive is not listed any more. Look at the list again.")?;
        if !eligible_fs(&d.block.fs_type) {
            return Err("Lunaris cannot convert that drive: it has no Windows format (NTFS, exFAT or FAT32).".into());
        }
        if let Some(why) = self.why_not(d) {
            return Err(format!("Lunaris cannot convert that drive: it is {why}."));
        }
        let ident = identity_of(&d.block, &self.salt);
        let job_id = udisks::short_id(&format!("{}:{}", ident.uuid, cx.now_s), "", &format!("convert-job:{}", self.salt));
        let job = Job::new(job_id, ident, view::plain(&d.block.label, 40), view::plain(&d.block.drive_model, 60), cx.now_s);
        self.log(cx.now_s, true, format!("Chose a {} partition of {} to convert", d.block.fs_type, fsview::gib(d.block.size_bytes)));
        let mut st = self.st();
        st.job = Some(job);
        st.error = None;
        st.fresh = None;
        st.gen += 1;
        self.save(&mut st);
        Ok("Chosen. The next step opens the drive for reading.".into())
    }

    // ---- the window's view ----

    pub fn view(&self, cx: &Cx) -> View {
        let job = {
            let mut st = self.st();
            if let Some(why) = &st.damaged {
                let mut v = View::none();
                v.damaged = Some(format!("Lunaris could not read the saved drive conversion ({why}). The file is kept, not deleted. Your files on the drive and in any holding folder are untouched."));
                return v;
            }
            // Progress of a running job is saved now and then, so a restart shows roughly where it was.
            let running = st.run != Run::Idle;
            if running && st.saved_at.elapsed() > Duration::from_secs(10) {
                let c = self.counters_now();
                if let Some(j) = st.job.as_mut() {
                    j.counters = c;
                }
                self.save(&mut st);
            }
            match st.job.clone() {
                None => return View::none(),
                Some(j) => j,
            }
        };
        let (run, error) = {
            let st = self.st();
            (st.run, st.error.clone())
        };
        let fresh = if job.state.is_terminal() { Fresh::of(Connection::Unknown) } else { self.fresh_cached(&job, self.tune.view_age) };
        // (The look may have learned something about the drive.)
        let job = self.st().job.clone().unwrap_or(job);
        let mut acts = offered(&job, &fresh.conn, run);
        if self.final_running.load(Ordering::Relaxed) {
            acts = vec![Act::Cancel];
        }
        let final_running = self.final_running.load(Ordering::Relaxed);
        let progress = if final_running { Some(view::ProgressView { phase: "rechecking", files_done: self.final_walked.load(Ordering::Relaxed), files_total: 0, bytes_done: 0, bytes_total: 0, current: String::new() }) } else { (run != Run::Idle).then(|| self.progress_view()) };
        let proposals = (matches!(job.state, State::Measured | State::DestinationChosen) && run == Run::Idle).then(|| self.proposals(&job, &fresh, cx));
        let mut reformat = None;
        if job.state == State::AwaitingReformat {
            let fs = job.reformat_fs.clone().unwrap_or_else(|| "btrfs".into());
            // The commands exist in the view only while a final check passed a moment ago, in this run of the program.
            // It is also dropped the moment the fresh look no longer finds exactly the same partition.
            if !matches!(fresh.conn, Connection::Connected { .. }) {
                self.st().final_ok = None;
            }
            let fresh_check = self.final_valid(&job.id);
            let plan = if fresh_check { self.commands_plan(&job, &fresh, &fs, cx) } else { Err(view::FINAL_HIDDEN.to_string()) };
            reformat = Some(view::reformat_view(&job, plan, &fs, &cx.home, fresh_check));
        }
        let mut v = view::build(&view::Facts { job: &job, conn: &fresh.conn, run, progress, error, proposals, reformat, home: &cx.home, acts });
        if let Some(ps) = &v.proposals {
            if ps.is_empty() {
                v.paragraphs.push("No other drive with a Linux format is connected, so there is nowhere to put a copy. Connect or mount a drive with room (or use your home folder if it has room) and look again.".into());
            } else if !ps.iter().any(|p| p.ok) {
                let best = ps.iter().filter_map(|p| p.short_by).min();
                v.paragraphs.push(match best {
                    Some(b) => format!("No place has enough room. The best one is short by {}. Free up space there, or choose another folder, and Lunaris will look again. Nothing was copied.", fsview::gib(b)),
                    None => "None of these places can be used. Choose another folder. Nothing was copied.".into(),
                });
            }
        }
        v
    }

    /// The commands, built only for the recorded filesystem id on the partition the fresh look found, and only when
    /// the by-uuid link really points at that partition's device file.
    fn commands_plan(&self, job: &Job, fresh: &Fresh, fs: &str, cx: &Cx) -> Result<reformat::Plan, String> {
        let lfs = reformat::LinuxFs::from_name(fs).ok_or("Lunaris writes the commands for btrfs or ext4 only.")?;
        let Some(b) = fresh.block.as_ref().filter(|_| matches!(fresh.conn, Connection::Connected { .. })) else { return Err(NOT_CONNECTED.to_string()) };
        if b.uuid != job.source.uuid {
            return Err("The partition now carries a different filesystem id than the one Lunaris checked. It may have been changed, so Lunaris shows no erase commands for it.".into());
        }
        let link = PathBuf::from(format!("/dev/disk/by-uuid/{}", b.uuid));
        match (self.fs.resolve(&link), self.fs.resolve(Path::new(&b.device))) {
            (Some(a), Some(d)) if a == d => {}
            _ => return Err("The system\u{2019}s id link for this drive does not point at the drive Lunaris sees, so Lunaris shows no erase commands. Look at the drive in your file manager or with lsblk, then press the button again.".into()),
        }
        reformat::plan(&b.device, lfs, b, fresh.disk.as_ref(), cx.uid, cx.gid, job.source.weak_serial)
    }

    fn counters_now(&self) -> Counters {
        Counters {
            files_done: self.prog.files.load(Ordering::Relaxed),
            files_total: self.prog.files_total.load(Ordering::Relaxed),
            bytes_done: self.prog.bytes.load(Ordering::Relaxed),
            bytes_total: self.prog.bytes_total.load(Ordering::Relaxed),
        }
    }

    fn progress_view(&self) -> view::ProgressView {
        let c = self.counters_now();
        view::ProgressView {
            phase: match self.prog.phase.load(Ordering::Relaxed) {
                0 => "reading",
                1 => "copying",
                _ => "checking",
            },
            files_done: c.files_done,
            files_total: c.files_total,
            bytes_done: c.bytes_done,
            bytes_total: c.bytes_total,
            current: self.prog.current(),
        }
    }

    // ---- where the copy goes ----

    fn need(job: &Job) -> u64 {
        fsview::needed_bytes(job.measure.as_ref().map_or(0, |m| m.bytes))
    }

    fn place_ctx<'a>(&'a self, job: &Job, fresh: &'a Fresh, cx: &'a Cx) -> PlaceCtx<'a> {
        PlaceCtx {
            fs: &*self.fs,
            source_dev: fresh.mount.as_ref().and_then(|m| self.fs.dev_of(m)),
            source_mount: fresh.mount.as_deref(),
            source_device: &fresh.device,
            source_drives: fresh.block.as_ref().map(|b| real_drives(&b.drives)).unwrap_or_default(),
            protected: &cx.protected,
            need: Self::need(job),
        }
    }

    /// The places that could hold the copy, each with the reason when it cannot. Issues ids for the window to send back.
    fn proposals(&self, job: &Job, fresh: &Fresh, cx: &Cx) -> Vec<ProposalView> {
        let pcx = self.place_ctx(job, fresh, cx);
        let mut cands: Vec<(String, PathBuf)> = vec![("Your home folder".to_string(), cx.home.clone())];
        for m in self.fs.mounts() {
            let p = m.point.to_string_lossy().into_owned();
            if is_allowed_mount(&p) && !cands.iter().any(|(_, c)| c == &m.point) {
                let name = m.point.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(p);
                cands.push((format!("The drive \u{201c}{}\u{201d}", view::plain(&name, 40)), m.point.clone()));
            }
        }
        let mut issued = Vec::new();
        let mut out: Vec<ProposalView> = cands
            .into_iter()
            .map(|(name, path)| {
                let id = udisks::short_id(&path.to_string_lossy(), "", &format!("convert-place:{}", self.salt));
                issued.push((id.clone(), path.clone()));
                let (ok, why, free, short_by) = match fsview::validate_place(&path, &pcx) {
                    Ok(pl) => (true, format!("{} free on a {} drive.", fsview::gib(pl.free), pl.fstype), pl.free, None),
                    Err(r) => (false, r.text, self.fs.free_bytes(&path).unwrap_or(0), r.short_by),
                };
                ProposalView { id, name, place: tilde(&path, &cx.home), free, need: pcx.need, ok, why, short_by }
            })
            .collect();
        out.sort_by(|a, b| b.ok.cmp(&a.ok).then(b.free.cmp(&a.free)));
        self.st().issued = issued;
        out
    }

    /// Makes `<place>/Lunaris holding/<label>-<date>/files` and records it in the job.
    fn make_holding(&self, job: &mut Job, place: &Place, cx: &Cx) -> Result<(), String> {
        let base = place.dir.join(HOLDING_DIR);
        std::fs::create_dir_all(&base).map_err(|e| format!("Lunaris could not make its holding folder there ({}).", e.kind()))?;
        let name = fsview::holding_name_at(&job.label, cx.now_s);
        let mut folder = None;
        for i in 1..30 {
            let cand = base.join(if i == 1 { name.clone() } else { format!("{name}-{i}") });
            match std::fs::create_dir(&cand) {
                Ok(()) => {
                    folder = Some(cand);
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("Lunaris could not make a holding folder there ({}).", e.kind())),
            }
        }
        let folder = folder.ok_or("Lunaris could not find a free name for the holding folder.")?;
        // The holding folder is private to the owner.
        std::fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(0o700)).map_err(|e| format!("Lunaris could not make a private holding folder there ({}).", e.kind()))?;
        std::fs::create_dir(folder.join(FILES_DIR)).map_err(|e| format!("Lunaris could not make a holding folder there ({}).", e.kind()))?;
        // A folder chosen before and never filled is removed again (empty folders only, never anything else).
        if let Some(old) = job.holding.take() {
            let o = PathBuf::from(&old.folder);
            let _ = std::fs::remove_dir(o.join(FILES_DIR));
            let _ = std::fs::remove_dir(&o);
        }
        job.holding = Some(Holding { folder: folder.to_string_lossy().into_owned(), on_mount: place.mount_point.to_string_lossy().into_owned(), verified: None });
        Ok(())
    }

    // ---- the buttons ----

    /// One button. `name` must be one the job offers right now; `arg` is the proposal id, a format name or a
    /// category, depending on the button. Returns the sentence to show.
    pub fn act(self: &Arc<Self>, name: &str, arg: &str, cx: &Cx, dialog: &dyn FolderDialog) -> Result<String, String> {
        // The final check before the commands can be stopped (not paused); both answers say what is true.
        if self.final_running.load(Ordering::SeqCst) {
            return match name {
                "cancel" => {
                    self.final_cancel.store(true, Ordering::SeqCst);
                    Ok("Stopping the final check. Nothing was changed; the commands stay hidden.".into())
                }
                "pause" => Err("The final check cannot be paused; stop it instead. Nothing was changed.".into()),
                _ => Err("The final check is still running. Wait for it, or stop it.".into()),
            };
        }
        let _g = self.acting_lock()?;
        if self.st().damaged.is_some() {
            return if name == "forget" {
                let mut st = self.st();
                let _ = store::set_aside(&self.paths);
                st.damaged = None;
                Ok("Set aside.".into())
            } else {
                Err("A saved job could not be read. Set it aside first.".into())
            };
        }
        let act = Act::from_name(name).ok_or("Lunaris does not know that step.")?;
        let Some(job) = self.st().job.clone() else { return Err("There is no drive conversion in progress.".into()) };
        let run = self.st().run;
        let needs_look = !matches!(act, Act::Pause | Act::Cancel | Act::Forget | Act::Abandon) && run == Run::Idle;
        let fresh = if needs_look { self.look(&job) } else { self.fresh_cached(&job, Duration::from_secs(3600)) };
        // (The look may have learned something about the drive.)
        let Some(job) = self.st().job.clone() else { return Err("There is no drive conversion in progress.".into()) };
        let allowed = offered(&job, &fresh.conn, run);
        if !allowed.contains(&act) {
            return Err(view::blocked_or_refusal(&fresh.conn, job.state));
        }
        let text = match act {
            Act::Mount => self.do_mount(&job, cx)?,
            Act::Measure => self.start_work(Work::Measure, &job, &fresh, cx, HashSet::new(), false)?,
            Act::PickDest => self.do_pick(&job, &fresh, cx, Some(arg), dialog)?,
            Act::PickCustom => self.do_pick(&job, &fresh, cx, None, dialog)?,
            Act::Copy => self.start_work(Work::Copy, &job, &fresh, cx, HashSet::new(), false)?,
            Act::Pause => {
                self.set_pause(true)?;
                "Paused. Nothing is lost; press Continue when you like.".to_string()
            }
            Act::Resume => {
                if run == Run::Paused {
                    self.set_pause(false)?;
                    "Continuing.".to_string()
                } else {
                    let w = match job.state {
                        State::Copying => Work::Copy,
                        State::Verifying => Work::Verify,
                        State::CopyingBack => Work::CopyBack,
                        _ => Work::VerifyBack,
                    };
                    self.start_work(w, &job, &fresh, cx, HashSet::new(), false)?
                }
            }
            Act::Verify => self.start_work(Work::Verify, &job, &fresh, cx, HashSet::new(), false)?,
            Act::Recopy => {
                let (force, all) = Self::force_from(job.verify.as_ref());
                self.start_work(Work::Copy, &job, &fresh, cx, force, all)?
            }
            Act::Accept => self.do_accept(arg, cx)?,
            Act::ShowReformat => self.do_show_reformat(&job, &fresh, arg, cx)?,
            Act::CheckReformat => self.do_check_reformat(&job, cx)?,
            Act::BackMount => self.do_back_mount(&job, cx)?,
            Act::BackStart => self.do_back_start(&job, &fresh, cx)?,
            Act::BackRecopy => {
                let (force, all) = Self::force_from(job.back_report.as_ref());
                self.start_work(Work::CopyBack, &job, &fresh, cx, force, all)?
            }
            Act::BackVerify => self.start_work(Work::VerifyBack, &job, &fresh, cx, HashSet::new(), false)?,
            Act::Trash => return Err("Use the trash question for this step.".into()),
            Act::Keep => {
                let mut st = self.st();
                let j = st.job.as_mut().ok_or("There is no job.")?;
                j.finish = Some(Finish::Kept);
                j.apply(Event::Finished, cx.now_s);
                j.note = "The holding copy stays where it is.".into();
                self.save(&mut st);
                self.log(cx.now_s, true, "Finished; the holding copy was kept".into());
                "The holding copy stays where it is. Nothing was deleted.".to_string()
            }
            Act::Cancel => {
                self.st().ctl.cancel.store(true, Ordering::SeqCst);
                self.st().ctl.pause.store(false, Ordering::SeqCst);
                "Stopping\u{2026} what is already copied stays where it is.".to_string()
            }
            Act::Abandon => {
                // Stopping while the commands are showing: the owner may already have run them. Look first; only a
                // drive that is seen with its old format and id lets the "untouched" wording stand.
                let unsure = self.erase_unsure_now(&job);
                let mut st = self.st();
                let j = st.job.as_mut().ok_or("There is no job.")?;
                j.erase_unsure = unsure;
                j.apply(Event::Abandon, cx.now_s);
                j.note = "You stopped here.".into();
                self.save(&mut st);
                self.log(cx.now_s, true, format!("Stopped at the {} step; nothing was deleted", st.job.as_ref().and_then(|j| j.ended_at).map_or("first", |s| s.name())));
                if unsure { "Stopped. Nothing was deleted. If you ran the commands, the holding copy is now the only copy; the box shows where it is.".to_string() } else { "Stopped. Nothing was deleted; the box shows what exists where.".to_string() }
            }
            Act::StopHelper => {
                let mut st = self.st();
                let j = st.job.as_mut().ok_or("There is no job.")?;
                let at = j.holding.as_ref().map(|h| tilde(Path::new(&h.folder), &cx.home)).unwrap_or_default();
                j.apply(Event::Abandon, cx.now_s);
                j.note = format!("You stopped using the helper after the drive was erased. The holding copy at {at} is now the only complete copy of your files.");
                self.save(&mut st);
                self.log(cx.now_s, true, "Stopped using the helper after the drive was erased; the holding copy was left in place".into());
                format!("Stopped. Everything stays where it is. The holding copy at {at} is the only complete copy: copy the rest back yourself.")
            }
            Act::Forget => {
                let mut st = self.st();
                // The note of where a holding copy is never goes away with the job: it moves to the past list.
                // If the note cannot be saved, nothing is closed.
                if let Some(j) = st.job.as_ref() {
                    if let Err(e) = store::remember_past(&self.paths, j, cx.now_s) {
                        return Err(format!("Lunaris could not save the note of where the holding copy is ({}), so it did not close this. Nothing was changed; try again.", e.kind()));
                    }
                }
                let _ = store::clear(&self.paths);
                st.job = None;
                st.gen += 1;
                st.error = None;
                st.fresh = None;
                "Closed.".to_string()
            }
        };
        self.st().fresh = None;
        Ok(text)
    }

    /// Whenever the erase commands have ever been shown for this job (or are showing), Lunaris cannot know the
    /// owner did not copy and run them. Look at the drive first: only an old filesystem that is positively still
    /// there lets the calm wording stand. A job whose commands were never shown is never "unsure".
    pub(super) fn erase_unsure_now(&self, job: &Job) -> bool {
        if job.state != State::AwaitingReformat && job.reformat_shown_s.is_none() {
            return false;
        }
        match self.mounting.detailed() {
            None => true,
            Some(list) => {
                let blocks: Vec<Block> = list.iter().map(|d| d.block.clone()).collect();
                !matches!(reformat::detect(&job.source, &blocks, &self.salt), reformat::Detect::NotYet)
            }
        }
    }

    /// One step at a time. A step that panicked poisoned this lock; that must not lock the helper for good.
    fn acting_lock(&self) -> Result<MutexGuard<'_, ()>, String> {
        match self.acting.try_lock() {
            Ok(g) => Ok(g),
            Err(std::sync::TryLockError::Poisoned(p)) => Ok(p.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => Err("Another step is still being set up. Wait a moment.".to_string()),
        }
    }

    /// For "Ready to play?": the part of the conversion that is using the drives right now (None when nothing
    /// runs, when it only reads to measure, or when it is paused), and how far it is. One short lock, nothing read.
    pub fn busy(&self) -> Option<(crate::ready::ConvStep, Option<u8>)> {
        use crate::ready::ConvStep;
        let (work, run) = {
            let st = self.st();
            (st.work, st.run)
        };
        if run != Run::Running {
            return None;
        }
        let step = match work? {
            Work::Measure => return None,
            Work::Copy => ConvStep::Copy,
            Work::Verify | Work::VerifyBack => ConvStep::Check,
            Work::CopyBack => ConvStep::CopyBack,
        };
        let c = self.counters_now();
        let pct = (c.bytes_total > 0).then(|| (c.bytes_done.min(c.bytes_total) as u128 * 100 / c.bytes_total as u128) as u8);
        Some((step, pct))
    }

    /// Pause (`true`) or continue (`false`) the worker. Decided under one lock: a worker that has just finished
    /// must not be turned into a "running" state with nothing running.
    pub(super) fn set_pause(&self, on: bool) -> Result<(), String> {
        let mut st = self.st();
        if st.work.is_none() || st.run == Run::Idle {
            return Err("Nothing is running right now.".into());
        }
        st.ctl.pause.store(on, Ordering::SeqCst);
        st.run = if on { Run::Paused } else { Run::Running };
        Ok(())
    }

    /// Has the final check passed within the last minute for this job (and in this run of the program)?
    pub(super) fn final_valid(&self, job_id: &str) -> bool {
        // Two clocks: the monotonic one stops while the computer sleeps, the wall clock does not (and may jump).
        let wall = crate::now_s();
        self.st().final_ok.as_ref().is_some_and(|(t, w, id)| id == job_id && t.elapsed() < FINAL_FOR && (0..=FINAL_FOR.as_secs() as i64 + 5).contains(&(wall - w)))
    }

    /// Tests: the final check of the copy is no longer fresh.
    #[cfg(test)]
    pub(super) fn expire_final_check(&self) {
        self.st().final_ok = None;
    }

    fn force_from(r: Option<&Report>) -> (HashSet<String>, bool) {
        let Some(r) = r else { return (HashSet::new(), true) };
        let set: HashSet<String> = r.diffs.iter().filter(|d| !matches!(d.kind, DiffKind::Extra)).map(|d| d.rel.clone()).collect();
        (set, r.diffs_total as usize > r.diffs.len())
    }

    /// Opens the source through the existing mounting flow, or uses it when it is already mounted in an allowed place.
    fn ensure_mounted(&self, job: &Job, cx: &Cx) -> Result<PathBuf, String> {
        let post = job.state_is_after_reformat();
        let fresh = self.look(job);
        match &fresh.conn {
            Connection::Connected { mounted: true, read_only, .. } => {
                if *read_only {
                    return Err(WINDOWS_DIRTY.into());
                }
                return fresh.mount.ok_or_else(|| "The drive is not mounted in a place Lunaris uses.".to_string());
            }
            Connection::Connected { .. } => {}
            c => return Err(view::blocked_or_refusal(c, job.state)),
        }
        if fresh.kind != Some(Kind::Mount) {
            return Err("The system lists this drive in a way Lunaris will not mount.".into());
        }
        let out = self.mounting.mount(&fresh.id, cx.now_s);
        match out.state {
            "mounted" => {}
            "refused" | "busy" | "closing" | "gone" => return Err(out.text),
            _ => {
                let mut t = out.text.clone();
                if dirty_words(&out.text) || (!post && matches!(job.source.fs_type.as_str(), "ntfs" | "ntfs3")) {
                    t = format!("{t} {WINDOWS_DIRTY}");
                }
                return Err(t);
            }
        }
        let again = self.look(job);
        match (&again.conn, again.mount) {
            (Connection::Connected { read_only: true, .. }, _) => Err(WINDOWS_DIRTY.into()),
            (Connection::Connected { mounted: true, .. }, Some(m)) => Ok(m),
            _ => Err("The drive did not show up mounted in a place Lunaris uses.".into()),
        }
    }

    fn do_mount(&self, job: &Job, cx: &Cx) -> Result<String, String> {
        let m = self.ensure_mounted(job, cx)?;
        let mut st = self.st();
        let j = st.job.as_mut().ok_or("There is no job.")?;
        if j.state == State::Chosen {
            j.apply(Event::Mounted, cx.now_s);
        }
        j.note = format!("The drive is open for reading at {}.", view::plain(&m.to_string_lossy(), 200));
        let t = j.note.clone();
        self.save(&mut st);
        self.log(cx.now_s, true, "The drive is open for reading".into());
        Ok(t)
    }

    fn do_pick(&self, job: &Job, fresh: &Fresh, cx: &Cx, id: Option<&str>, dialog: &dyn FolderDialog) -> Result<String, String> {
        let chosen: PathBuf = match id {
            Some(id) => self.st().issued.iter().find(|(i, _)| i == id).map(|(_, p)| p.clone()).ok_or("That place is not in the list any more. Look at the list again.")?,
            // The system's own folder window, opened from here: the window never sends a path.
            None => match dialog.choose() {
                Some(p) => p,
                None => return Ok("No folder was chosen. Nothing was changed.".into()),
            },
        };
        let place = fsview::validate_place(&chosen, &self.place_ctx(job, fresh, cx)).map_err(|r| r.text)?;
        let mut j = job.clone();
        self.make_holding(&mut j, &place, cx)?;
        j.apply(Event::DestinationPicked, cx.now_s);
        j.note = "The holding folder is ready.".into();
        let folder = j.holding.as_ref().map(|h| tilde(Path::new(&h.folder), &cx.home)).unwrap_or_default();
        let mut st = self.st();
        if let Some(now) = &st.job {
            j.source = now.source.clone();
        }
        st.job = Some(j);
        self.save(&mut st);
        self.log(cx.now_s, true, format!("Chose a holding place on a {} drive with {} free", place.fstype, fsview::gib(place.free)));
        Ok(format!("The holding folder is ready: {folder}."))
    }
}

fn safe_device_name(d: &str) -> bool {
    reformat::safe_device(d)
}
#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests_fix.rs"]
mod fixtests;

#[cfg(test)]
#[path = "tests_identity.rs"]
mod identitytests;
