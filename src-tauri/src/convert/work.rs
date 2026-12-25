//! The steps that need the file system or a worker thread: starting workers, the checks before the erase
//! step, the copy back, and the trash offer. All of them re-check who the drive is on fresh data first.

use super::engine::{self, CopyEnd, CopyEnv, Ctl, StopWhy, VerifyEnd, VerifyEnv};
use super::fsview::gib;
use super::model::*;
use super::reformat::{self, Detect, LinuxFs};
use super::view::{plain, NOT_CONNECTED};
use super::*;
use crate::scan::{contains_protected, is_protected, Entry, NodeKind};
use crate::trashcan::{BatchDone, BatchPreview};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

/// Where a worker reads and writes.
struct Plan {
    src: PathBuf,
    dst: PathBuf,
    temp: PathBuf,
    ignore_top: Vec<String>,
    /// The event that starts it from the job's present state.
    start: Option<Event>,
}

/// Said when the final check was stopped by the owner: nothing changed.
/// Clears a flag when it goes out of scope, a panic included.
struct ClearOnDrop<'a>(&'a std::sync::atomic::AtomicBool);

impl Drop for ClearOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub const FINAL_STOPPED: &str = "The final check was stopped. Nothing was changed; the commands stay hidden.";

fn dest_full_text(free: u64, need: u64) -> String {
    format!("The place being filled is running out of room ({} free, about {} still needed). Make room there (empty the trash, or remove something else), then press Continue. Nothing was lost: what is already copied stays.", gib(free), gib(need))
}

impl Convert {
    fn holding_files(job: &Job) -> Result<PathBuf, String> {
        let h = job.holding.as_ref().ok_or("There is no holding folder yet.")?;
        let p = Path::new(&h.folder).join(FILES_DIR);
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
            Ok(p)
        } else {
            Err("The holding folder is not there any more. Lunaris will not go on without it.".into())
        }
    }

    fn plan_for(w: Work, job: &Job, fresh: &Fresh) -> Result<Plan, String> {
        let st = job.state;
        let mount = || fresh.mount.clone().ok_or_else(|| NOT_CONNECTED.to_string());
        let ev = |a: State, b: Event| (st == a).then_some(b);
        Ok(match w {
            Work::Measure => Plan { src: mount()?, dst: PathBuf::new(), temp: PathBuf::new(), ignore_top: Vec::new(), start: None },
            Work::Copy => {
                let files = Self::holding_files(job)?;
                let temp = files.parent().map(|p| p.join(WORK_DIR)).unwrap_or_default();
                Plan { src: mount()?, dst: files, temp, ignore_top: Vec::new(), start: ev(State::DestinationChosen, Event::CopyStarted).or(ev(State::VerifyFailed, Event::Recopy)) }
            }
            Work::Verify => Plan { src: mount()?, dst: Self::holding_files(job)?, temp: PathBuf::new(), ignore_top: Vec::new(), start: [State::Copied, State::Verified, State::VerifyFailed].contains(&st).then_some(Event::VerifyStarted) },
            Work::CopyBack => {
                let m = mount()?;
                let temp = m.join(engine::work_name(&job.id));
                Plan { src: Self::holding_files(job)?, dst: m, temp, ignore_top: engine::ignored_top(&job.id), start: ev(State::Reformatted, Event::BackStarted).or(ev(State::VerifyBackFailed, Event::BackRecopy)) }
            }
            Work::VerifyBack => Plan { src: Self::holding_files(job)?, dst: mount()?, temp: PathBuf::new(), ignore_top: engine::ignored_top(&job.id), start: ev(State::VerifyBackFailed, Event::BackVerifyStarted) },
        })
    }

    /// Bytes of the drive's files that the holding copy already holds in a form the copy will keep.
    fn already_there(&self, plan: &Plan, force: &HashSet<String>, force_all: bool) -> u64 {
        if force_all {
            return 0;
        }
        let (s, d) = (engine::manifest(&*self.fs, &plan.src, &[]), engine::manifest(&*self.fs, &plan.dst, &[]));
        let there: std::collections::HashMap<&Path, &engine::Row> = d.rows.iter().filter(|r| r.kind == b'f').map(|r| (r.rel.as_path(), r)).collect();
        s.rows.iter().filter(|r| r.kind == b'f' && !force.contains(r.rel.to_string_lossy().as_ref())).filter(|r| there.get(r.rel.as_path()).is_some_and(|o| o.size == r.size && o.mtime == r.mtime)).map(|r| r.size).sum()
    }

    /// Starts a worker. The job's state has already been checked against `offered`.
    pub(super) fn start_work(self: &Arc<Self>, w: Work, job: &Job, fresh: &Fresh, cx: &Cx, force: HashSet<String>, force_all: bool) -> Result<String, String> {
        let plan = Self::plan_for(w, job, fresh)?;
        if matches!(w, Work::CopyBack | Work::VerifyBack) {
            // The holding copy is the only whole copy now: it has to be exactly what was checked.
            self.holding_unchanged(job).map_err(|e| format!("{e} Lunaris will not use it. Nothing was changed."))?;
        }
        if w == Work::Copy {
            // What is already validly in the holding copy (same name, size and date, and not asked for again) needs no room.
            let need = job.measure.as_ref().map_or(0, |m| m.bytes).saturating_sub(self.already_there(&plan, &force, force_all));
            let at = plan.dst.parent().unwrap_or(&plan.dst);
            if self.fs.free_bytes(at).is_some_and(|f| f < need.saturating_add(self.tune.reserve)) {
                return Err(dest_full_text(self.fs.free_bytes(at).unwrap_or(0), need));
            }
        }
        let (ctl, gen) = {
            let mut st = self.st();
            if st.run != Run::Idle {
                return Err("Something is already running.".into());
            }
            let j = st.job.as_mut().ok_or("There is no job.")?;
            if let Some(ev) = plan.start {
                if !j.apply(ev, cx.now_s) {
                    return Err("That step is not available right now.".into());
                }
            }
            j.note.clear();
            st.run = Run::Running;
            st.work = Some(w);
            st.error = None;
            st.gen += 1;
            st.ctl = Arc::new(Ctl::default());
            self.save(&mut st);
            (st.ctl.clone(), st.gen)
        };
        let words = match w {
            Work::Measure => "Started measuring the drive",
            Work::Copy => "Started copying to the holding folder",
            Work::Verify => "Started checking the copy",
            Work::CopyBack => "Started copying the files back",
            Work::VerifyBack => "Started checking the files on the drive",
        };
        self.log(cx.now_s, true, words.into());
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("lunaris-convert".into()).spawn(move || {
            be_gentle();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.run_work(w, plan, ctl, gen, force, force_all)));
            me.leave(gen, r.is_err());
        });
        if spawned.is_err() {
            self.leave(gen, true);
            return Err("Lunaris could not start the work.".into());
        }
        Ok(format!("{words}."))
    }

    /// A worker ended (however): nothing runs now. A panic is told in plain words; the job keeps its state.
    fn leave(&self, gen: u64, panicked: bool) {
        let mut st = self.st();
        if st.gen != gen {
            return;
        }
        st.run = Run::Idle;
        st.work = None;
        if panicked {
            st.error = Some("The work stopped unexpectedly. Nothing was deleted. You can continue.".into());
        }
        st.fresh = None;
    }

    fn now() -> i64 {
        crate::now_s()
    }

    /// Changes the job if this worker is still the current one; saves.
    fn edit<R>(&self, gen: u64, f: impl FnOnce(&mut Job) -> R) -> Option<R> {
        let mut st = self.st();
        if st.gen != gen {
            return None;
        }
        let r = st.job.as_mut().map(f);
        self.save(&mut st);
        r
    }

    fn stop_with(&self, gen: u64, text: String) {
        let c = self.counters_now();
        let mut st = self.st();
        if st.gen != gen {
            return;
        }
        if let Some(j) = st.job.as_mut() {
            j.counters = c;
        }
        st.error = Some(text);
        self.save(&mut st);
    }

    pub(super) fn cancelled(&self, gen: u64) {
        let now = Self::now();
        let job = self.st().job.clone();
        let unsure = job.as_ref().is_some_and(|j| self.erase_unsure_now(j));
        let done = self.edit(gen, |j| {
            let ended = j.apply(Event::Cancel, now);
            if ended {
                j.erase_unsure = unsure;
            }
            // After the drive was erased, stopping only pauses: the job stays where it is and Continue picks it up.
            j.note = if ended { "You stopped it. Nothing was deleted; the box shows what exists where.".into() } else { "Paused. Nothing was deleted. Press Continue to go on from here.".into() };
            if ended {
                j.counters = Counters::default();
            }
            ended
        });
        if done == Some(true) {
            self.log(now, true, "Stopped by you; nothing was deleted".into());
        } else {
            self.log(now, true, "Paused by you after the drive was erased; nothing was deleted".into());
        }
    }

    fn run_work(self: &Arc<Self>, w: Work, p: Plan, ctl: Arc<Ctl>, gen: u64, force: HashSet<String>, force_all: bool) {
        let Some(job) = self.st().job.clone() else { return };
        let (files, bytes) = job.measure.as_ref().map_or((0, 0), |m| (m.files, m.bytes));
        match w {
            Work::Measure => {
                self.prog.reset(0, 0, 0);
                // Names Lunaris and a new Linux drive keep for themselves at the top: refuse before anything is copied.
                if let Ok(top) = self.fs.list(&p.src) {
                    let clash: Vec<String> = top.ents.iter().filter(|e| engine::is_reserved(&e.name)).map(|e| plain(&e.name.to_string_lossy(), 60)).collect();
                    if !clash.is_empty() {
                        return self.stop_with(gen, format!("The top of this drive has {} named {}. Lunaris and the new Linux format use names like that themselves, so a copy back could mix them up. Rename it (in Windows, or here after mounting) or copy it by hand and take it off the drive, then measure again. Nothing was changed.", if clash.len() == 1 { "a folder or file" } else { "folders or files" }, clash.join(", ")));
                    }
                }
                let Some(m) = engine::measure(&*self.fs, &p.src, &ctl, &self.prog) else { return self.cancelled(gen) };
                let now = Self::now();
                let (nf, nb, skipped) = (m.files, m.bytes, m.skipped.total());
                self.edit(gen, |j| {
                    j.counters = Counters { files_done: 0, files_total: m.files, bytes_done: 0, bytes_total: m.bytes };
                    j.measure = Some(m);
                    if j.state == State::SourceMounted {
                        j.apply(Event::Measured, now);
                    }
                    j.note = "Measured.".into();
                });
                self.log(now, true, format!("Measured {nf} files, {}, {skipped} that cannot be carried over", gib(nb)));
            }
            Work::Copy | Work::CopyBack => {
                let back = w == Work::CopyBack;
                self.prog.reset(files, bytes, 1);
                let env = CopyEnv { fs: &*self.fs, ctl: &ctl, prog: &self.prog, force: &force, force_all, temp: &p.temp, recheck_bytes: self.tune.recheck_bytes, reserve: self.tune.reserve, file_mode: if back { 0o644 } else { 0o600 }, keep_existing: back };
                match engine::copy_tree(&p.src, &p.dst, &env) {
                    CopyEnd::Cancelled => {
                        if back {
                            engine::clear_work_dir(&p.temp);
                        }
                        self.cancelled(gen)
                    }
                    CopyEnd::Stopped(why) => self.stop_with(
                        gen,
                        match why {
                            StopWhy::DestFull { free, need } => dest_full_text(free, need),
                            StopWhy::WriteFailed(t) => format!("{t} Nothing was deleted. Fix the problem there and press Continue."),
                        },
                    ),
                    CopyEnd::Done(stats) => {
                        if back {
                            engine::clear_work_dir(&p.temp);
                        }
                        let now = Self::now();
                        let ev = if back { Event::BackCopied } else { Event::CopyFinished };
                        let ok = self.edit(gen, |j| {
                            j.counters = Counters { files_done: files, files_total: files, bytes_done: bytes, bytes_total: bytes };
                            j.apply(ev, now)
                        });
                        self.log(now, true, format!("Copied {} files ({} already there)", stats.files_copied, stats.files_kept));
                        if ok == Some(true) {
                            self.check_phase(&p, &ctl, gen, back, true);
                        }
                    }
                }
            }
            Work::Verify | Work::VerifyBack => self.check_phase(&p, &ctl, gen, w == Work::VerifyBack, false),
        }
    }

    /// The check: every file from both sides, then the verdict. `chain`: the copy just finished, so the state
    /// still has to move on to "checking".
    fn check_phase(&self, p: &Plan, ctl: &Ctl, gen: u64, back: bool, chain: bool) {
        let now = Self::now();
        // After a first copy the state still has to move from "copied" to "checking"; a copy back goes straight on.
        if chain && !back && self.edit(gen, |j| j.apply(Event::VerifyStarted, now)) != Some(true) {
            return;
        }
        let Some(job) = self.st().job.clone() else { return };
        let (files, bytes) = job.measure.as_ref().map_or((0, 0), |m| (m.files, m.bytes));
        self.prog.reset(files, bytes.saturating_mul(2), 2);
        let ig: Vec<&str> = p.ignore_top.iter().map(String::as_str).collect();
        let env = VerifyEnv { fs: &*self.fs, ctl, prog: &self.prog, ignore_top: &ig, now_s: now };
        // The names, sizes and dates on both sides before and after: a drive or copy that moves under the check is not a pass.
        let before = (engine::manifest(&*self.fs, &p.src, &[]).fingerprint(), engine::manifest(&*self.fs, &p.dst, &ig).fingerprint());
        let mut report = match engine::verify_tree(&p.src, &p.dst, &env) {
            VerifyEnd::Cancelled => return self.cancelled(gen),
            VerifyEnd::Done(r) => r,
        };
        let (ms, md) = (engine::manifest(&*self.fs, &p.src, &[]), engine::manifest(&*self.fs, &p.dst, &ig));
        report.src_meta = ms.fingerprint();
        report.hold_meta = md.fingerprint();
        // After a long copy back the holding copy must still be what was checked before it was trusted.
        let holding_moved = back && job.holding.as_ref().and_then(|h| h.verified.as_ref()).is_none_or(|v| v.hold_meta != before.0);
        if holding_moved || (report.src_meta.clone(), report.hold_meta.clone()) != before {
            report.diffs_total += 1;
            report.diffs.push(Diff { kind: DiffKind::Moving, rel: "(while checking)".into() });
        }
        let root = std::fs::metadata(&p.dst).ok();
        let (hold_fs_id, hold_dev, hold_ino) = (self.fs.fs_id(&p.dst).unwrap_or_default(), root.as_ref().map_or(0, MetadataExt::dev), root.as_ref().map_or(0, MetadataExt::ino));
        report.file = self.write_report(&job, &report, back).map(|p| p.to_string_lossy().into_owned());
        let clean = report.clean();
        let (report_src, report_hold) = (report.src_meta.clone(), report.hold_meta.clone());
        let (rf, rb, dt, sk) = (report.files_compared, report.bytes_compared, report.diffs_total, report.skipped.total());
        self.edit(gen, |j| {
            j.counters = Counters { files_done: files, files_total: files, bytes_done: bytes, bytes_total: bytes };
            if back {
                j.back_report = Some(report);
                j.apply(if clean { Event::BackClean } else { Event::BackDirty }, now);
                j.note = if clean { "The files on the drive match the holding copy.".into() } else { "The files on the drive differ from the holding copy.".into() };
            } else {
                j.verify = Some(report);
                if clean {
                    if let Some(h) = j.holding.as_mut() {
                        h.verified = Some(Verified { files: rf, bytes: rb, at_s: now, src_meta: report_src.clone(), hold_meta: report_hold.clone(), hold_fs_id: hold_fs_id.clone(), hold_root_dev: hold_dev, hold_root_ino: hold_ino });
                    }
                } else if let Some(h) = j.holding.as_mut() {
                    h.verified = None;
                }
                j.apply(if clean { Event::VerifyClean } else { Event::VerifyDirty }, now);
                j.note = if clean { "The copy matches the drive.".into() } else { "The copy does not match the drive.".into() };
            }
        });
        let what = if back { "the files on the drive" } else { "the copy" };
        self.log(now, clean, format!("Checked {what}: {rf} files compared, {dt} differences, {sk} things not carried over"));
    }

    /// Writes the check's report next to the holding folder (private to the owner). `None` when it could not be written.
    fn write_report(&self, job: &Job, r: &Report, back: bool) -> Option<PathBuf> {
        let folder = PathBuf::from(&job.holding.as_ref()?.folder);
        let name = folder.file_name()?.to_string_lossy().into_owned();
        let path = folder.with_file_name(format!("{name}-{}-report.txt", if back { "copy-back" } else { "check" }));
        let mut t = String::new();
        t.push_str(&format!("Lunaris drive conversion: {} report\n\n", if back { "copy-back check" } else { "copy check" }));
        t.push_str(&format!("Files compared (size and SHA-256, read from both sides): {} ({} bytes)\n", r.files_compared, r.bytes_compared));
        t.push_str(&format!("Fingerprint of the drive's names, sizes and dates: {}\n", r.src_meta));
        t.push_str(&format!("Fingerprint of the copy's names, sizes and dates: {}\n", r.hold_meta));
        t.push_str(&format!("Fingerprint of the drive's file contents: {}\n", r.src_content));
        t.push_str(&format!("Fingerprint of the copy's file contents: {}\n", r.hold_content));
        t.push_str(&format!("Differences: {}\n", r.diffs_total));
        for d in &r.diffs {
            t.push_str(&format!("  {:?}: {}\n", d.kind, plain(&d.rel, 400)));
        }
        if r.diffs_total as usize > r.diffs.len() {
            t.push_str(&format!("  ... and {} more\n", r.diffs_total as usize - r.diffs.len()));
        }
        t.push_str("\nNot carried over (reported, never followed):\n");
        t.push_str(&format!("  folders not read completely: {}\n", r.skipped.incomplete.count));
        for s in &r.skipped.incomplete.sample {
            t.push_str(&format!("    {}\n", plain(s, 400)));
        }
        for c in ALL_CATS {
            let l = r.skipped.list(c);
            t.push_str(&format!("  {}: {}\n", c.name(), l.count));
            for s in &l.sample {
                t.push_str(&format!("    {}\n", plain(s, 400)));
            }
        }
        let tmp = path.with_extension("txt.tmp");
        let _ = std::fs::remove_file(&tmp);
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).ok()?;
        f.write_all(t.as_bytes()).ok()?;
        f.sync_all().ok()?;
        std::fs::rename(&tmp, &path).ok()?;
        Some(path)
    }

    // ---- the owner's decisions ----

    pub(super) fn do_accept(&self, arg: &str, cx: &Cx) -> Result<String, String> {
        let (cat, ticket) = arg.split_once(':').ok_or("Lunaris did not understand that tick.")?;
        let cat = Cat::from_name(cat).ok_or("Lunaris did not understand that tick (some things cannot be ticked away).")?;
        let ticket: u64 = ticket.parse().map_err(|_| "Lunaris did not understand that tick.")?;
        let mut st = self.st();
        let j = st.job.as_mut().ok_or("There is no job.")?;
        let (now, count) = j.verify.as_ref().map_or((0, 0), |r| (r.skipped.list(cat).ticket(), r.skipped.list(cat).count));
        if !matches!(j.state, State::Verified | State::VerifyFailed) || count == 0 || now != ticket {
            return Err("The list changed since you read it. Read it again before ticking.".into());
        }
        j.accepted.set(cat, Some(ticket));
        j.updated_s = cx.now_s;
        self.save(&mut st);
        self.log(cx.now_s, true, format!("Accepted not carrying over {count} items of one kind"));
        Ok("Noted.".into())
    }

    /// Is the holding copy still exactly what was checked: the same folder on the same file system, and the same
    /// names, sizes and dates throughout? Cheap (no hashing). `Err` says what differs.
    fn holding_unchanged(&self, job: &Job) -> Result<(PathBuf, engine::Manifest), String> {
        let h = job.holding.as_ref().ok_or("There is no holding copy.")?;
        let v = h.verified.as_ref().filter(|v| !v.hold_meta.is_empty() && !v.src_meta.is_empty()).ok_or("The copy has no complete check on record.")?;
        let files = Self::holding_files(job)?;
        let root = std::fs::metadata(&files).map_err(|_| "The holding folder cannot be read.".to_string())?;
        if (root.dev(), root.ino()) != (v.hold_root_dev, v.hold_root_ino) || self.fs.fs_id(&files).unwrap_or_default() != v.hold_fs_id {
            return Err("The holding folder is not the one that was checked (it was replaced or moved).".into());
        }
        let tick = |_: u64| {
            if self.final_running.load(Ordering::Relaxed) {
                self.final_walked.fetch_add(1, Ordering::Relaxed);
                return !self.final_cancel.load(Ordering::Relaxed);
            }
            true
        };
        let m = engine::manifest_with(&*self.fs, &files, &[], &tick);
        if m.stopped {
            return Err(FINAL_STOPPED.into());
        }
        if m.incomplete > 0 || m.fingerprint() != v.hold_meta {
            return Err("The holding copy is not what was checked (files were added, removed or changed). It must be checked again.".into());
        }
        Ok((files, m))
    }

    /// The final check before the commands (and again after any pause): the drive is open, still holds exactly
    /// what was checked, the holding copy is still exactly what was checked, and it has been written to the disk.
    /// `Ok`: the commands may be shown for a minute. `Err((true, ..))`: things changed, the job goes back to be checked.
    fn final_check(&self, job: &Job, fresh: &Fresh) -> Result<(), (bool, String)> {
        let Some(mount) = fresh.mount.as_ref().filter(|_| matches!(fresh.conn, Connection::Connected { mounted: true, .. })) else {
            return Err((false, "The drive has to be open (mounted) so Lunaris can compare it with the copy one more time. Open it first.".into()));
        };
        let (files, hold) = self.holding_unchanged(job).map_err(|e| (true, e))?;
        let v = job.holding.as_ref().and_then(|h| h.verified.as_ref()).ok_or((true, "The copy has not been checked.".to_string()))?;
        let tick = |_: u64| {
            self.final_walked.fetch_add(1, Ordering::Relaxed);
            !self.final_cancel.load(Ordering::Relaxed)
        };
        let src = engine::manifest_with(&*self.fs, mount, &[], &tick);
        if src.stopped {
            return Err((false, FINAL_STOPPED.into()));
        }
        if src.incomplete > 0 {
            return Err((true, "Lunaris could not read all of the drive now. It must be checked again.".into()));
        }
        if src.fingerprint() != v.src_meta {
            let (new, changed, gone) = engine::differences(&src, &hold);
            let links = if new + changed + gone == 0 { " (links or special files on the drive differ)" } else { "" };
            return Err((true, format!("Things changed since the check: {new} new, {changed} changed{}{links}.", if gone > 0 { format!(", {gone} gone") } else { String::new() })));
        }
        self.fs.sync(&files).map_err(|e| (false, format!("The system could not confirm that the holding copy is written to the disk ({}). Lunaris will not show the erase step.", e.kind())))?;
        Ok(())
    }

    pub(super) fn do_show_reformat(&self, job: &Job, fresh: &Fresh, arg: &str, cx: &Cx) -> Result<String, String> {
        let fs = if arg.is_empty() { job.reformat_fs.clone().unwrap_or_else(|| "btrfs".into()) } else { arg.to_string() };
        let lfs = LinuxFs::from_name(&fs).ok_or("Lunaris writes the commands for btrfs or ext4 only.")?;
        job.may_show_reformat()?;
        let _ = lfs;
        // The commands need a sane device name, the recorded id and a by-uuid link that points at this partition.
        self.commands_plan(job, fresh, &fs, cx)?;
        self.final_cancel.store(false, Ordering::SeqCst);
        self.final_walked.store(0, Ordering::SeqCst);
        self.final_running.store(true, Ordering::SeqCst);
        let mut checked = {
            // Cleared however this ends, a panic included (a stuck flag would lock the helper until a restart).
            let _clear = ClearOnDrop(&self.final_running);
            self.final_check(job, fresh)
        };
        // A Stop that arrived after the last step of the walk still counts: fail closed, the pass is thrown away.
        if checked.is_ok() && self.final_cancel.load(Ordering::SeqCst) {
            checked = Err((false, FINAL_STOPPED.into()));
        }
        if let Err((changed, why)) = checked {
            let mut st = self.st();
            st.final_ok = None;
            let earlier = if job.reformat_shown_s.is_some() { " Do not run commands you copied earlier: they were for a copy that has changed." } else { "" };
            if why == FINAL_STOPPED {
                return Err(format!("{why}{earlier}"));
            }
            if let Some(j) = st.job.as_mut().filter(|_| changed) {
                if j.apply(Event::HoldingChanged, cx.now_s) {
                    j.note = why.clone();
                    if let Some(h) = j.holding.as_mut() {
                        h.verified = None;
                    }
                }
            }
            self.save(&mut st);
            self.log(cx.now_s, false, "The erase step was not shown: the final check did not pass".into());
            return Err(format!("{why} The erase step stays hidden until the check passes.{earlier}"));
        }
        let mut st = self.st();
        st.final_ok = Some((Instant::now(), crate::now_s(), job.id.clone()));
        let j = st.job.as_mut().ok_or("There is no job.")?;
        j.reformat_fs = Some(fs.clone());
        if j.state == State::Verified {
            j.apply(Event::ReformatShown, cx.now_s);
            j.reformat_shown_s = Some(cx.now_s);
        }
        j.note = format!("The commands for {fs} are below. Lunaris does not run them.");
        let t = j.note.clone();
        self.save(&mut st);
        self.log(cx.now_s, true, format!("Showed the commands for {fs} (not run)"));
        Ok(t)
    }

    pub(super) fn do_check_reformat(&self, job: &Job, cx: &Cx) -> Result<String, String> {
        let Some(list) = self.mounting.detailed() else { return Err(NO_SERVICE.into()) };
        let blocks: Vec<Block> = list.iter().map(|d| d.block.clone()).collect();
        match reformat::detect(&job.source, &blocks, &self.salt) {
            Detect::Reformatted { uuid, fs_type } => {
                let mut st = self.st();
                let j = st.job.as_mut().ok_or("There is no job.")?;
                j.new_fs = Some(NewFs { uuid, fs_type: fs_type.clone() });
                j.apply(Event::ReformatDetected, cx.now_s);
                j.note = format!("The drive now holds a new {fs_type} filesystem.");
                let t = j.note.clone();
                self.save(&mut st);
                self.log(cx.now_s, true, format!("Found a new {fs_type} filesystem on the drive"));
                Ok(t)
            }
            Detect::NotYet => Err("Nothing has changed yet: the drive still has its old format and id. Run the commands in a terminal, then check again. If you already ran the commands, stop and check which drive they ran on.".into()),
            Detect::Explain(t) | Detect::Unknown(t) => Err(t),
        }
    }

    pub(super) fn do_back_mount(&self, job: &Job, cx: &Cx) -> Result<String, String> {
        let m = self.ensure_mounted(job, cx)?;
        let mut st = self.st();
        if let Some(j) = st.job.as_mut() {
            j.note = format!("The new drive is open at {}.", plain(&m.to_string_lossy(), 200));
        }
        let t = st.job.as_ref().map(|j| j.note.clone()).unwrap_or_default();
        self.save(&mut st);
        self.log(cx.now_s, true, "The new drive is open".into());
        Ok(t)
    }

    pub(super) fn do_back_start(self: &Arc<Self>, job: &Job, fresh: &Fresh, cx: &Cx) -> Result<String, String> {
        let mount = fresh.mount.clone().ok_or(NOT_CONNECTED)?;
        let want = job.new_fs.as_ref().map(|n| n.fs_type.clone()).unwrap_or_default();
        let line = self.fs.mounts().into_iter().find(|l: &MountLine| l.point == mount);
        if line.as_ref().is_none_or(|l| l.fstype != want) {
            return Err(format!("The drive is open, but not as {want}. Lunaris copies back only onto the filesystem it saw you make."));
        }
        if !self.fs.owner_can_write(&mount) {
            return Err(format!("The new drive\u{2019}s top folder belongs to the system\u{2019}s administrator, so Lunaris cannot write there yet. Run this once in a terminal, then press the button again:  sudo chown {}:{} {}", cx.uid, cx.gid, reformat::shell_quote(&mount.to_string_lossy())));
        }
        if job.state == State::Reformatted {
            let listing = self.fs.list(&mount).map_err(|_| "Lunaris could not look inside the new drive.".to_string())?;
            if listing.incomplete || !listing.bad.is_empty() || !listing.bad_files.is_empty() {
                return Err("Lunaris could not read everything on the new drive, so it cannot tell that it is empty. Nothing was changed.".into());
            }
            let ig = engine::ignored_top(&job.id);
            let there: Vec<String> = listing.ents.iter().map(|e| e.name.clone()).filter(|n| !ig.iter().any(|i| std::ffi::OsStr::new(i) == n)).map(|n| plain(&n.to_string_lossy(), 60)).collect();
            if !there.is_empty() {
                let shown: Vec<&str> = there.iter().take(6).map(String::as_str).collect();
                let more = if there.len() > shown.len() { format!(" and {} more", there.len() - shown.len()) } else { String::new() };
                return Err(format!("The new drive is not empty: it holds {}{more}. Lunaris copies back only onto an empty drive and never replaces anything. If these are yours, move them somewhere else (or tell Lunaris to stop using the helper and copy by hand), then press the button again.", shown.join(", ")));
            }
        }
        // The holding copy is now the only whole copy: it must still be exactly what was checked.
        self.holding_unchanged(job).map_err(|e| format!("{e} Lunaris will not copy from it. Nothing was changed."))?;
        self.start_work(Work::CopyBack, job, fresh, cx, HashSet::new(), false)
    }

    // ---- the end: the holding copy ----

    pub fn trash_preview(&self, tc: &Trashcan, env: &TrashEnv) -> Result<BatchPreview, String> {
        let (path, files, bytes) = self.holding_for_trash()?;
        let tree = HoldingTree { path: path.clone(), files, bytes, protected: env.protected.clone() };
        let known: HashSet<PathBuf> = [path.clone()].into_iter().collect();
        tc.preview_batch(&[path.to_string_lossy().into_owned()], &known, env, &tree)
    }

    pub fn trash_confirm(&self, tc: &Trashcan, token: &str, env: &TrashEnv, trasher: &dyn Trasher, now_s: i64) -> Result<String, String> {
        let (path, files, bytes) = self.holding_for_trash()?;
        let tree = HoldingTree { path, files, bytes, protected: env.protected.clone() };
        let done: BatchDone = tc.confirm_batch(token, env, &tree, trasher, &self.paths, now_s)?;
        let mut st = self.st();
        let j = st.job.as_mut().ok_or("There is no job.")?;
        let text = if done.moved == 1 {
            j.finish = Some(Finish::Trashed);
            "The holding copy is in the trash. You can still restore it from there until the trash is emptied.".to_string()
        } else {
            j.finish = Some(Finish::LeftInPlace);
            format!("The trash could not take the holding copy{}. It stays where it is; Lunaris did not delete anything.", done.failed.first().map(|f| format!(" ({})", f.why)).unwrap_or_default())
        };
        j.apply(Event::Finished, now_s);
        j.note = text.clone();
        self.save(&mut st);
        self.log(now_s, done.moved == 1, if done.moved == 1 { "Finished; the holding copy went to the trash".into() } else { "Finished; the trash could not take the holding copy, so it was left in place".into() });
        Ok(text)
    }

    fn holding_for_trash(&self) -> Result<(PathBuf, u64, u64), String> {
        let st = self.st();
        let j = st.job.as_ref().ok_or("There is no job.")?;
        if j.state != State::VerifiedBack || st.run != Run::Idle {
            return Err("The holding copy can be moved to the trash only after the files on the drive were checked.".into());
        }
        let h = j.holding.as_ref().ok_or("There is no holding copy.")?;
        let v = h.verified.as_ref().ok_or("The holding copy was never checked, so Lunaris will not move it.")?;
        Ok((PathBuf::from(&h.folder), v.files, v.bytes))
    }

    /// The Advice card: a conversion that is waiting.
    pub fn card(&self) -> Option<CardView> {
        let st = self.st();
        let j = st.job.as_ref().filter(|j| !j.state.is_terminal())?;
        Some(CardView { step: j.state.step(), text: format!("A drive conversion is waiting at step {} of 9.", j.state.step()) })
    }
}

/// The holding folder as the trash checks see it: one folder, known.
struct HoldingTree {
    path: PathBuf,
    files: u64,
    bytes: u64,
    protected: Vec<PathBuf>,
}

impl Tree for HoldingTree {
    fn lookup(&self, path: &Path) -> Option<Entry> {
        (path == self.path).then(|| Entry {
            name: self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            path: self.path.clone(),
            kind: NodeKind::Dir,
            size: self.bytes,
            files: self.files,
            mtime_s: 0,
            protected: is_protected(&self.path, &self.protected),
            holds_protected: contains_protected(&self.path, &self.protected),
            // The real folder is looked through right before the move.
            models: false,
            unreadable: false,
            snapshot_stub: false,
            bucket_count: 0,
            view_only: false,
        })
    }

    fn forget(&self, _path: &Path) {}
}
