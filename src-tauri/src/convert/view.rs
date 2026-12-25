//! What the window is told: one plain structure with the words already written. The window decides nothing;
//! it shows these lines, draws the buttons in `actions`, and sends back only a button's name.

use super::fsview::{self, gib};
use super::model::*;
use super::reformat::Plan;
use crate::paths::tilde;
use serde::Serialize;
use std::path::Path;

/// Control and direction-changing characters out (a label must not be able to reorder the words around it),
/// cut to `max` characters.
pub fn plain(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control() && !matches!(*c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')).take(max).collect::<String>().trim().to_string()
}

pub const WINDOWS_DIRTY: &str = "Windows did not shut this drive down cleanly (it may be hibernated, or Windows\u{2019} Fast Startup left it half-open). Start Windows once and shut it down fully \u{2014} not hibernate, not Fast Startup \u{2014} or run Windows\u{2019} disk check on the drive, then try again. Lunaris will not try to repair or force it.";
/// What no file keeps on the way (the things Lunaris can list by name are listed).
pub const LOSSES: &str = "For every file, Windows permissions, the hidden and read-only marks, the creation date and alternate data streams (extra data Windows can attach to a file) are not carried over. Files get your user as owner and keep the date they were last changed.";
pub const NOT_CONNECTED: &str = "The drive is not connected, or it is in another dock or adapter than before. Connect it the way it was and this page carries on from here. Nothing was changed.";
pub const NO_SERVICE: &str = "Lunaris could not ask the system\u{2019}s drive service, so it cannot tell whether the drive is connected. Nothing was changed.";

#[derive(Clone, Debug, Serialize)]
pub struct ActionView {
    pub id: &'static str,
    pub label: String,
    pub primary: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProgressView {
    pub phase: &'static str,
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct WhereNow {
    pub source: String,
    pub holding: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct MeasureView {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    pub largest: Vec<Big>,
    pub steam_note: Option<String>,
    pub skipped: Vec<SkipView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SkipView {
    pub cat: &'static str,
    pub title: String,
    pub count: u64,
    pub sample: Vec<String>,
    /// The owner has ticked this at exactly this count.
    pub accepted: bool,
    /// Needs a tick before the erase step is shown (shown only after a clean check).
    pub needs_tick: bool,
    pub tick_text: String,
    /// What a tick is bound to: this exact list (a decimal string; the window sends it back unchanged).
    pub ticket: String,
    /// Blocks the erase step and cannot be ticked away.
    pub blocking: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProposalView {
    pub id: String,
    pub name: String,
    pub place: String,
    pub free: u64,
    pub need: u64,
    pub ok: bool,
    pub why: String,
    pub short_by: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DiffView {
    pub what: &'static str,
    pub rel: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReportView {
    pub files: u64,
    pub bytes: u64,
    pub diffs_total: u64,
    pub diffs: Vec<DiffView>,
    pub file: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReformatView {
    pub fs: String,
    pub other_fs: &'static str,
    /// The plain summary above the commands: which drive, that it erases, and what holds the copy.
    pub summary: Vec<String>,
    pub plan: Option<Plan>,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct View {
    pub has_job: bool,
    /// The job file could not be read (the text says so); the only action is to set it aside.
    pub damaged: Option<String>,
    pub step: u8,
    pub state: &'static str,
    pub title: String,
    pub paragraphs: Vec<String>,
    /// A line about the drive not being usable right now (not connected, a different drive, dirty).
    pub blocked: Option<String>,
    pub running: bool,
    pub paused: bool,
    pub interrupted: bool,
    pub progress: Option<ProgressView>,
    pub where_now: Option<WhereNow>,
    pub actions: Vec<ActionView>,
    pub measure: Option<MeasureView>,
    pub proposals: Option<Vec<ProposalView>>,
    pub report: Option<ReportView>,
    pub reformat: Option<ReformatView>,
    /// Why the work stopped by itself (room running out, a write failing), in plain words.
    pub error: Option<String>,
    /// The sentence about what just happened.
    pub notice: String,
    pub label: String,
    pub drive: String,
    pub fs_type: String,
    pub size_bytes: u64,
    pub connection: Connection,
}

impl View {
    pub fn none() -> View {
        View {
            has_job: false,
            damaged: None,
            step: 1,
            state: "none",
            title: String::new(),
            paragraphs: Vec::new(),
            blocked: None,
            running: false,
            paused: false,
            interrupted: false,
            progress: None,
            where_now: None,
            actions: Vec::new(),
            measure: None,
            proposals: None,
            report: None,
            reformat: None,
            error: None,
            notice: String::new(),
            label: String::new(),
            drive: String::new(),
            fs_type: String::new(),
            size_bytes: 0,
            connection: Connection::Unknown,
        }
    }
}

/// Everything the text depends on.
pub struct Facts<'a> {
    pub job: &'a Job,
    pub conn: &'a Connection,
    pub run: Run,
    pub progress: Option<ProgressView>,
    pub error: Option<String>,
    pub proposals: Option<Vec<ProposalView>>,
    pub reformat: Option<ReformatView>,
    pub home: &'a Path,
    pub acts: Vec<Act>,
}

/// 1234567 as "1,234,567".
pub fn digits(n: u64) -> String {
    let t = n.to_string();
    let mut out = String::new();
    for (i, c) in t.chars().enumerate() {
        if i > 0 && (t.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn n(count: u64, one: &str, many: &str) -> String {
    format!("{} {}", digits(count), if count == 1 { one } else { many })
}

fn skip_title(c: Cat) -> &'static str {
    match c {
        Cat::Links => "Links and junctions",
        Cat::Special => "Special files (pipes, sockets, device files)",
        Cat::Names => "Names or paths the new format cannot hold",
        Cat::Unreadable => "Files and folders Lunaris could not read",
    }
}

fn skip_words(c: Cat, count: u64) -> String {
    match c {
        Cat::Links => format!("I understand that {} will not be copied and will be gone when the drive is erased.", n(count, "link", "links")),
        Cat::Special => format!("I understand that {} will not be copied and will be gone when the drive is erased.", n(count, "special file", "special files")),
        Cat::Names => format!("I understand that {} cannot be copied and will be gone when the drive is erased.", n(count, "file or folder with a name or path that is too long", "files or folders with names or paths that are too long")),
        Cat::Unreadable => format!("I understand that {} could not be read, so it has NOT been copied, and it will be gone when the drive is erased.", n(count, "file or folder", "files and folders")),
    }
}

/// The words for a folder that could not be read to the end.
pub fn incomplete_words(name: &str) -> String {
    let shown = if name == "/" { "the top of the drive".to_string() } else { format!("the folder {}", plain(name, 200)) };
    format!("Lunaris could not read all of {shown}; there may be files in it that were not copied. Run Windows\u{2019} disk check on this drive, or copy that folder by hand, then check again.")
}

fn skip_views(job: &Job, s: &Skipped, tick: bool) -> Vec<SkipView> {
    let mut v: Vec<SkipView> = ALL_CATS
        .into_iter()
        .filter(|c| s.list(*c).count > 0)
        .map(|c| {
            let l = s.list(c);
            SkipView {
                cat: c.name(),
                title: skip_title(c).to_string(),
                count: l.count,
                sample: l.sample.iter().map(|x| plain(x, 200)).collect(),
                accepted: job.accepted.get(c) == Some(l.ticket()),
                needs_tick: tick,
                tick_text: skip_words(c, l.count),
                ticket: l.ticket().to_string(),
                blocking: false,
            }
        })
        .collect();
    if s.incomplete.count > 0 {
        let l = &s.incomplete;
        v.push(SkipView {
            cat: "incomplete",
            title: "Folders Lunaris could not read completely".into(),
            count: l.count,
            sample: l.sample.iter().map(|x| incomplete_words(x)).collect(),
            accepted: false,
            needs_tick: false,
            tick_text: String::new(),
            ticket: String::new(),
            blocking: true,
        });
    }
    v
}

fn measure_view(job: &Job, m: &Measure, tick: bool) -> MeasureView {
    let skipped = if let (true, Some(v)) = (tick, job.verify.as_ref()) { skip_views(job, &v.skipped, true) } else { skip_views(job, &m.skipped, false) };
    MeasureView {
        files: m.files,
        dirs: m.dirs,
        bytes: m.bytes,
        largest: m.largest.iter().map(|b| Big { rel: plain(&b.rel, 200), size: b.size }).collect(),
        steam_note: m.steam_bytes.filter(|b| *b > 0).map(|b| format!("A Steam library (a steamapps folder) takes {} of this. Games can usually be downloaded again faster than they can be copied twice, so you may prefer to leave them out: remove them in Steam first, then measure again.", gib(b))),
        skipped,
    }
}

fn kind_words(k: DiffKind) -> &'static str {
    match k {
        DiffKind::Missing => "not in the copy",
        DiffKind::Extra => "in the copy but not on the drive",
        DiffKind::Size => "different size",
        DiffKind::Content => "same size, different content",
        DiffKind::UnreadableSource => "could not be read on the drive",
        DiffKind::UnreadableCopy => "could not be read in the copy",
        DiffKind::Kind => "a file on one side, a folder on the other",
        DiffKind::Moving => "changed while it was being checked",
    }
}

fn report_view(r: &Report, home: &Path) -> ReportView {
    ReportView {
        files: r.files_compared,
        bytes: r.bytes_compared,
        diffs_total: r.diffs_total,
        diffs: r.diffs.iter().take(12).map(|d| DiffView { what: kind_words(d.kind), rel: plain(&d.rel, 200) }).collect(),
        file: r.file.as_ref().map(|f| tilde(Path::new(f), home)),
    }
}

fn holding_path(job: &Job, home: &Path) -> String {
    job.holding.as_ref().map(|h| tilde(Path::new(&h.folder), home)).unwrap_or_default()
}

fn counts_line(c: &Counters) -> String {
    format!("{} of {} files", digits(c.files_done), digits(c.files_total))
}

/// "What exists where": two plain lines, always shown.
pub fn where_now(job: &Job, run: Run, home: &Path) -> WhereNow {
    let path = holding_path(job, home);
    let s = job.state;
    let after = job.state_is_after_reformat();
    let total = job.measure.as_ref().map(|m| format!("all {} ({})", n(m.files, "file", "files"), gib(m.bytes)));
    let erased_end = matches!(s, State::Cancelled | State::Abandoned) && matches!(job.ended_at, Some(State::Reformatted | State::CopyingBack | State::VerifyingBack | State::VerifyBackFailed | State::VerifiedBack));
    let source = if erased_end {
        "The drive was erased. Files may be only partly back on it.".to_string()
    } else if matches!(s, State::Cancelled | State::Abandoned) && job.erase_unsure {
        "If you ran the commands, the drive has been erased. Lunaris could not tell, and did not change it.".to_string()
    } else if after {
        match s {
            State::Reformatted => "The drive was erased and has a new filesystem. It is empty.".to_string(),
            State::CopyingBack | State::VerifyingBack | State::VerifyBackFailed => format!("The drive has a new filesystem. Files are being copied back onto it ({}).", counts_line(&job.counters)),
            _ => "The drive has its new filesystem and the files are on it.".to_string(),
        }
    } else if s == State::AwaitingReformat {
        "Unless you have already run the commands, the drive still holds everything. Lunaris has not changed it and will not. Erasing is your step.".to_string()
    } else {
        // After the commands were shown once, a later look cannot rule out that the owner copied and ran them.
        let unless = if job.reformat_shown_s.is_some() { "Unless you ran commands you copied earlier, the" } else { "The" };
        match total {
            Some(t) => format!("{unless} drive still holds {t}. Lunaris has only read from it."),
            None => format!("{unless} drive still holds everything. Lunaris has only read from it."),
        }
    };
    let verified = job.holding.as_ref().and_then(|h| h.verified.as_ref());
    let holding = match (&job.holding, s) {
        (None, _) => "No copy exists yet.".to_string(),
        (Some(_), State::DestinationChosen) => format!("An empty folder is ready at {path}. No files have been copied yet."),
        (Some(_), State::Copying) => format!("A partial copy ({}) is being written to {path}.", counts_line(&job.counters)),
        (Some(_), State::Copied) => format!("A full copy is at {path}. It has not been checked yet."),
        (Some(_), State::Verifying) => format!("A full copy is at {path}. It is being checked against the drive."),
        (Some(_), State::VerifyFailed) => format!("A copy is at {path}, but the check found differences, so it cannot be trusted yet."),
        (Some(_), State::Cancelled | State::Abandoned) if job.erase_unsure || matches!(job.ended_at, Some(State::Reformatted | State::CopyingBack | State::VerifyingBack | State::VerifyBackFailed | State::VerifiedBack)) => format!("The holding copy at {path} may be the only complete copy of your files. Lunaris leaves it there."),
        (Some(_), State::Cancelled | State::Abandoned) => match verified {
            Some(v) => format!("A copy of {} ({}) was checked on {} and is at {path}. Lunaris leaves it there.", n(v.files, "file", "files"), gib(v.bytes), fsview::date_text(v.at_s)),
            None => format!("A partial or unchecked copy may be at {path}. It is NOT a verified copy. Lunaris leaves it there."),
        },
        (Some(_), State::Done) => match job.finish {
            Some(Finish::Trashed) => format!("The holding copy was moved to the trash from {path}. You can still restore it from the trash until you empty it."),
            Some(Finish::LeftInPlace) => format!("The holding copy is still at {path}. Lunaris could not move it to the trash and did not delete it."),
            _ => format!("The holding copy is kept at {path}."),
        },
        (Some(_), _) => match verified {
            Some(v) => format!("A copy of {} ({}) was checked on {} and is at {path}. Lunaris checks it again before the erase step.", n(v.files, "file", "files"), gib(v.bytes), fsview::date_text(v.at_s)),
            None => format!("A copy is at {path}."),
        },
    };
    let _ = run;
    WhereNow { source, holding }
}

fn blocked_text(conn: &Connection, state: State) -> Option<String> {
    match conn {
        Connection::Unknown => Some(NO_SERVICE.to_string()),
        Connection::NotConnected => Some(NOT_CONNECTED.to_string()),
        Connection::Different { why } => Some(format!("{why} Lunaris will not go on like this. Nothing was changed.")),
        Connection::Connected { read_only: true, .. } if !matches!(state, State::VerifiedBack | State::Done) => Some(WINDOWS_DIRTY.to_string()),
        Connection::Connected { .. } => None,
    }
}

fn label_of(a: Act, state: State, fs_other: &str) -> (String, bool) {
    match a {
        Act::Mount => (if state == State::Chosen { "Open the drive" } else { "Open the drive again" }.into(), true),
        Act::Measure => (if state == State::Measured { "Measure again" } else { "Measure what is on it" }.into(), state != State::Measured),
        Act::PickDest => ("Use this place".into(), true),
        Act::PickCustom => ("Choose another folder\u{2026}".into(), false),
        Act::Copy => ("Copy, then check".into(), true),
        Act::Pause => ("Pause".into(), false),
        Act::Resume => ("Continue".into(), true),
        Act::Verify => ("Check the copy".into(), state != State::Verified),
        Act::Recopy => ("Copy the missing files again".into(), true),
        Act::Accept => ("Accept".into(), false),
        Act::ShowReformat => (if state == State::AwaitingReformat { format!("Show the {fs_other} commands instead") } else { "Show me what to do next".into() }, state != State::AwaitingReformat),
        Act::CheckReformat => ("I\u{2019}ve done it \u{2014} check".into(), true),
        Act::BackMount => ("Open the new drive".into(), true),
        Act::BackStart => ("Copy the files back, then check".into(), true),
        Act::BackRecopy => ("Copy the missing files again".into(), true),
        Act::BackVerify => ("Check again".into(), false),
        Act::Trash => ("Move the holding copy to the trash\u{2026}".into(), true),
        Act::Keep => ("Keep the holding copy".into(), false),
        Act::Cancel => ("Stop and leave things as they are".into(), false),
        Act::StopHelper => ("Stop using the helper \u{2014} I\u{2019}ll copy the rest back myself".into(), false),
        Act::Abandon => ("Stop here\u{2026}".into(), false),
        Act::Forget => ("Close this".into(), true),
    }
}

pub fn build(f: &Facts) -> View {
    let job = f.job;
    let s = job.state;
    let h = holding_path(job, f.home);
    let size = gib(job.source.size_bytes);
    let drive = plain(&job.drive_model, 60);
    let label = if plain(&job.label, 40).is_empty() { "the drive".to_string() } else { format!("\u{201c}{}\u{201d}", plain(&job.label, 40)) };
    let running = f.run != Run::Idle;
    let interrupted = s.is_working() && !running;
    // (Known only while the drive is seen: a job from an older version learns it then.)
    let lost = job.source.lost_by_erase().filter(|_| f.conn.usable());
    let mut p: Vec<String> = Vec::new();
    let title: String;
    let mut tick = false;
    match s {
        State::Chosen => {
            title = "Open the drive".into();
            p.push(format!("You chose {label} ({drive}, {size}, {}). Lunaris will mount it so it can read it; the system may ask for your password. Nothing on the drive is changed.", job.source.fs_type));
            if let Some(why) = lost {
                p.push(format!("{why}, so Lunaris cannot recognise it any more once you erase it. Lunaris can copy and check your files and show the commands; you would then copy the files back yourself."));
            }
        }
        State::SourceMounted | State::Measured => {
            title = if s == State::SourceMounted { "Measure what is on the drive".into() } else { "Choose where the copy goes".into() };
            match &job.measure {
                None => p.push("The drive is open for reading. Lunaris will count the files and look for anything that cannot be carried over: links, special files, names that are too long, and files it cannot read. It only reads.".into()),
                Some(m) => {
                    p.push(format!("{} in {} take {}.", n(m.files, "file", "files"), n(m.dirs, "folder", "folders"), gib(m.bytes)));
                    if m.skipped.total() > 0 {
                        p.push(format!("{} cannot be carried over (listed below). They are reported, never followed.", n(m.skipped.total(), "thing", "things")));
                    }
                    if s == State::Measured {
                        p.push("The copy goes into a holding folder that Lunaris makes on a different drive, one with room for the files plus a tenth more and 5 GB to spare. Pick a place below.".into());
                    }
                }
            }
            p.push(LOSSES.into());
        }
        State::DestinationChosen => {
            title = "Ready to copy".into();
            let m = job.measure.as_ref();
            p.push(format!("Lunaris will copy {} ({}) into {h}. The drive is only read. Each file is written under a temporary name and moved into place when whole, with its date kept.", m.map_or("the files".into(), |m| n(m.files, "file", "files")), m.map_or(String::new(), |m| gib(m.bytes))));
        }
        State::Copying => {
            title = if f.run == Run::Paused { "Copying \u{2014} paused".into() } else if interrupted { "Copying \u{2014} stopped".into() } else { "Copying".into() };
            p.push(format!("Copying into {h}. If you cancel, the part already copied stays there; Lunaris will say so."));
            if interrupted {
                p.push("Lunaris or the computer was restarted while copying. Press Continue: files already copied are kept and the rest is copied.".into());
            }
        }
        State::Copied => {
            title = "Check the copy".into();
            p.push("The copy is finished and on the disk. Next Lunaris reads every file again from the drive and from the copy and compares them. Nothing is trusted until then.".into());
        }
        State::Verifying => {
            title = if interrupted { "Checking \u{2014} stopped".into() } else { "Checking the copy".into() };
            p.push("Reading every file from both sides and comparing size and SHA-256, and comparing the lists of names both ways.".into());
            if interrupted {
                p.push("Lunaris or the computer was restarted during the check. Press Continue to check again from the start.".into());
            }
        }
        State::Verified => {
            title = "The copy was checked".into();
            let r = job.verify.as_ref();
            if let Some(r) = r {
                p.push(format!("Lunaris read every file from the drive and from the copy: {} ({}) are identical, and no name is missing or extra.", n(r.files_compared, "file", "files"), gib(r.bytes_compared)));
            }
            let missing = job.accepted.missing(&r.map(|r| r.skipped.clone()).unwrap_or_default());
            if r.is_some_and(|r| r.skipped.total() > 0) {
                tick = true;
                p.push("Some things on the drive were not copied. Read each list and tick each kind you accept losing. The erase step stays hidden until you have.".into());
            }
            if job.may_show_reformat().is_ok() {
                p.push(format!("The copy was checked on {}. Right before the erase step Lunaris checks the drive and the copy again, and only then shows you the commands; it never runs them.", job.holding.as_ref().and_then(|h| h.verified.as_ref()).map_or_else(|| "an earlier day".to_string(), |v| fsview::date_text(v.at_s))));
            } else if missing.is_empty() {
                p.push("The copy needs another look before the next step.".into());
            }
        }
        State::VerifyFailed => {
            title = "The check found differences".into();
            let r = job.verify.as_ref();
            p.push(format!("The copy does not match the drive: {}. Lunaris will not show the erase step until it does.", r.map_or("it differs".into(), |r| n(r.diffs_total, "difference", "differences"))));
            p.push("\u{201c}Copy the missing files again\u{201d} copies what is missing or different once more, then checks everything again. If the same files fail again, stop and look at them yourself.".into());
            if r.is_some_and(|r| r.skipped.total() + r.skipped.incomplete.count > 0) {
                tick = true;
            }
            for w in r.iter().flat_map(|r| r.skipped.incomplete.sample.iter()).take(5) {
                p.push(incomplete_words(w));
            }
        }
        State::AwaitingReformat => {
            title = "Your turn: erase and format the drive".into();
            p.push("Lunaris does not run any of these commands. Copy each one into a terminal yourself, in order, after checking that it is the right drive.".into());
            if let Some(why) = lost {
                p.push(format!("{why}, so Lunaris cannot recognise it once you erase it. Copy your files back yourself then, from {h}, and press \u{201c}Stop here\u{201d}."));
            }
        }
        State::Reformatted => {
            title = "The drive has a new filesystem".into();
            let fs = job.new_fs.as_ref().map_or("a Linux filesystem", |x| x.fs_type.as_str());
            p.push(format!("Lunaris sees {fs} on the same partition. Next it opens the new drive and copies the files back from the holding copy, then checks them the same way."));
            p.push(LOSSES.into());
        }
        State::CopyingBack => {
            title = if f.run == Run::Paused { "Copying back \u{2014} paused".into() } else if interrupted { "Copying back \u{2014} stopped".into() } else { "Copying the files back".into() };
            p.push(format!("Copying from {h} onto the new drive. The holding copy is only read."));
            if interrupted {
                p.push("Lunaris or the computer was restarted. Press Continue: files already copied back are kept.".into());
            }
        }
        State::VerifyingBack => {
            title = if interrupted { "Checking \u{2014} stopped".into() } else { "Checking the files on the drive".into() };
            p.push("Reading every file from the holding copy and from the drive and comparing them.".into());
        }
        State::VerifyBackFailed => {
            title = "The files on the drive differ from the copy".into();
            p.push(format!("{} found. The holding copy was not touched and was checked clean earlier; \u{201c}Copy the missing files again\u{201d} repairs the drive.", job.back_report.as_ref().map_or("Differences".into(), |r| n(r.diffs_total, "difference", "differences"))));
        }
        State::VerifiedBack => {
            title = "The files are back, and checked".into();
            if let Some(r) = &job.back_report {
                p.push(format!("{} ({}) are on the new drive and identical to the holding copy.", n(r.files_compared, "file", "files"), gib(r.bytes_compared)));
            }
            p.push(format!("The holding copy at {h} still exists. You can move it to the trash (you can restore it from there until the trash is emptied) or keep it. Lunaris never deletes it for good."));
        }
        State::Done => {
            title = "All done".into();
            p.push("The drive has its new format and your files are on it, checked.".into());
        }
        State::Cancelled | State::Abandoned => {
            title = if s == State::Cancelled { "Stopped".into() } else { "Stopped here".into() };
            let at = job.ended_at.unwrap_or(State::Chosen);
            if matches!(at, State::Reformatted | State::CopyingBack | State::VerifyingBack | State::VerifyBackFailed | State::VerifiedBack) {
                p.push(format!("The drive was erased before you stopped. The holding copy at {h} is now the only complete copy of your files; copy the rest back yourself. Lunaris did not delete anything and will not."));
            } else if job.holding.is_none() {
                p.push("Nothing was copied and nothing on the drive was changed.".into());
            } else if job.erase_unsure {
                p.push(format!("If you ran the commands, the holding copy at {h} is now the only copy of your files. Lunaris could not tell whether the drive is still as it was, and changed nothing. Lunaris keeps a note of where the holding copy is."));
            } else if at == State::AwaitingReformat {
                p.push("The copy was checked and Lunaris saw the drive still has its old format. Nothing is erased unless you run the commands yourself.".into());
            } else {
                p.push("The drive was only read and is untouched. The holding folder keeps what was copied so far; it may be incomplete.".into());
            }
        }
    }
    if matches!(s, State::Verifying | State::Verified | State::VerifyFailed | State::AwaitingReformat) {
        p.push("From now on, do not save anything to this drive, and close programs that use it.".into());
    }
    if matches!(s, State::Reformatted | State::CopyingBack | State::VerifyingBack | State::VerifyBackFailed) {
        p.push(format!("The drive was erased. The holding copy at {h} is now the only complete copy of your files. Stopping a copy only pauses it; to leave the helper, use \u{201c}Stop using the helper\u{201d}, which leaves everything in place."));
    }
    let proposals = f.proposals.clone().filter(|_| matches!(s, State::Measured | State::DestinationChosen));
    let measure = job.measure.as_ref().map(|m| measure_view(job, m, tick));
    let report = match s {
        State::Verified | State::VerifyFailed => job.verify.as_ref().map(|r| report_view(r, f.home)),
        State::VerifyBackFailed | State::VerifiedBack => job.back_report.as_ref().map(|r| report_view(r, f.home)),
        _ => None,
    };
    let other = if job.reformat_fs.as_deref() == Some("ext4") { "btrfs" } else { "ext4" };
    let actions = f
        .acts
        .iter()
        .filter(|a| !matches!(a, Act::PickDest | Act::Accept))
        .map(|a| {
            let (mut label, mut primary) = label_of(*a, s, other);
            // The commands are hidden until a final check has just passed: one button does both.
            if *a == Act::ShowReformat && s == State::AwaitingReformat && f.reformat.as_ref().is_some_and(|r| r.plan.is_none()) {
                label = "Check once more and show the commands".into();
                primary = true;
            }
            ActionView { id: a.name(), label, primary }
        })
        .collect();
    View {
        has_job: true,
        damaged: None,
        step: s.step(),
        state: s.name(),
        title,
        paragraphs: p,
        blocked: if s.is_terminal() { None } else { blocked_text(f.conn, s) },
        running,
        paused: f.run == Run::Paused,
        interrupted,
        progress: f.progress.clone().filter(|p| running || p.phase == "rechecking"),
        where_now: Some(where_now(job, f.run, f.home)),
        actions,
        measure,
        proposals,
        report,
        reformat: f.reformat.clone().filter(|_| s == State::AwaitingReformat),
        error: f.error.clone(),
        notice: job.note.clone(),
        label: plain(&job.label, 40),
        drive,
        fs_type: job.source.fs_type.clone(),
        size_bytes: job.source.size_bytes,
        connection: f.conn.clone(),
    }
}

/// The words above the commands: which drive, that this erases it, and what holds the verified copy.
/// Shown instead of the commands when no final check has passed in the last minute.
pub const FINAL_HIDDEN: &str = "The commands are hidden. Lunaris shows them only right after it has checked the drive and the holding copy once more, and only for a minute. Press \u{201c}Check once more and show the commands\u{201d}.";

pub fn reformat_view(job: &Job, plan: Result<Plan, String>, fs: &str, home: &Path, final_ok: bool) -> ReformatView {
    let drive = plain(&job.drive_model, 60);
    let label = plain(&job.label, 40);
    let mut summary = vec![
        format!("The drive: {}{}{} \u{2014} {} ({}).", if drive.is_empty() { "unnamed drive" } else { &drive }, if label.is_empty() { "" } else { ", named \u{201c}" }, if label.is_empty() { String::new() } else { format!("{label}\u{201d}") }, gib(job.source.size_bytes), job.source.fs_type),
        "Running the commands below ERASES everything on this partition. It cannot be undone.".to_string(),
    ];
    if let Some(v) = job.holding.as_ref().and_then(|h| h.verified.as_ref().map(|v| (h, v))).filter(|_| final_ok) {
        summary.push(format!("Lunaris holds a verified copy of {} ({}) at {}.", n(v.1.files, "file", "files"), gib(v.1.bytes), tilde(Path::new(&v.0.folder), home)));
    }
    if let Some(r) = job.verify.as_ref().filter(|r| r.skipped.total() > 0) {
        summary.push(format!("{} that could not be copied are NOT in that copy; you accepted losing them.", n(r.skipped.total(), "thing", "things")));
    }
    summary.push(LOSSES.to_string());
    let (plan, problem) = match plan {
        Ok(p) => (Some(p), None),
        Err(e) => (None, Some(e)),
    };
    ReformatView { fs: fs.to_string(), other_fs: if fs == "ext4" { "btrfs" } else { "ext4" }, summary, plan, problem }
}

/// Why a step is not available: the drive's state when that is the reason, else a plain line.
pub fn blocked_or_refusal(conn: &Connection, state: State) -> String {
    blocked_text(conn, state).unwrap_or_else(|| "That step is not available right now.".to_string())
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
