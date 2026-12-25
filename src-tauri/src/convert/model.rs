//! The drive conversion job as data: what it is, what may follow what, and what may be offered when.
//! Everything here is pure (no files, no drive service) so the whole table can be tested.
//!
//! The job is a state machine. Its state is saved to a private file after every change (see `store`),
//! so it survives a restart of Lunaris or the PC. A state in which a worker was running (copying, checking)
//! simply stays that state after a restart: nothing is running then, and the window offers "Continue".

use serde::{Deserialize, Serialize};

pub const JOB_VERSION: u32 = 1;

/// Where the job stands. Nothing about a state is stored in the state itself; the facts are in `Job`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Chosen,
    SourceMounted,
    Measured,
    DestinationChosen,
    Copying,
    Copied,
    Verifying,
    Verified,
    VerifyFailed,
    AwaitingReformat,
    Reformatted,
    CopyingBack,
    VerifyingBack,
    VerifiedBack,
    VerifyBackFailed,
    Done,
    Cancelled,
    Abandoned,
}

pub const ALL_STATES: [State; 18] = [
    State::Chosen,
    State::SourceMounted,
    State::Measured,
    State::DestinationChosen,
    State::Copying,
    State::Copied,
    State::Verifying,
    State::Verified,
    State::VerifyFailed,
    State::AwaitingReformat,
    State::Reformatted,
    State::CopyingBack,
    State::VerifyingBack,
    State::VerifiedBack,
    State::VerifyBackFailed,
    State::Done,
    State::Cancelled,
    State::Abandoned,
];

impl State {
    pub fn is_terminal(self) -> bool {
        matches!(self, State::Done | State::Cancelled | State::Abandoned)
    }

    /// The drive had been erased (or the copy back had started) when the job was stopped from this state.
    pub fn is_after_erase(self) -> bool {
        matches!(self, State::Reformatted | State::CopyingBack | State::VerifyingBack | State::VerifyBackFailed | State::VerifiedBack)
    }

    /// A state in which a worker does the job's work (it may have been interrupted by a restart).
    pub fn is_working(self) -> bool {
        matches!(self, State::Copying | State::Verifying | State::CopyingBack | State::VerifyingBack)
    }

    /// The word the window uses for it.
    pub fn name(self) -> &'static str {
        match self {
            State::Chosen => "chosen",
            State::SourceMounted => "source_mounted",
            State::Measured => "measured",
            State::DestinationChosen => "destination_chosen",
            State::Copying => "copying",
            State::Copied => "copied",
            State::Verifying => "verifying",
            State::Verified => "verified",
            State::VerifyFailed => "verify_failed",
            State::AwaitingReformat => "awaiting_reformat",
            State::Reformatted => "reformatted",
            State::CopyingBack => "copying_back",
            State::VerifyingBack => "verifying_back",
            State::VerifiedBack => "verified_back",
            State::VerifyBackFailed => "verify_back_failed",
            State::Done => "done",
            State::Cancelled => "cancelled",
            State::Abandoned => "abandoned",
        }
    }

    /// The place in the window's list of nine steps (1 to 9).
    pub fn step(self) -> u8 {
        match self {
            State::Chosen => 2,
            State::SourceMounted => 3,
            State::Measured => 4,
            State::DestinationChosen | State::Copying => 5,
            State::Copied | State::Verifying | State::Verified | State::VerifyFailed => 6,
            State::AwaitingReformat => 7,
            State::Reformatted | State::CopyingBack | State::VerifyingBack | State::VerifyBackFailed => 8,
            State::VerifiedBack | State::Done | State::Cancelled | State::Abandoned => 9,
        }
    }
}

/// Things that happen to a job. The service checks the facts first; this table only says what may follow what.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Event {
    Mounted,
    Measured,
    DestinationPicked,
    CopyStarted,
    CopyFinished,
    VerifyStarted,
    VerifyClean,
    VerifyDirty,
    Recopy,
    ReformatShown,
    HoldingChanged,
    ReformatDetected,
    BackStarted,
    BackCopied,
    BackClean,
    BackDirty,
    BackRecopy,
    BackVerifyStarted,
    Finished,
    Cancel,
    Abandon,
}

pub const ALL_EVENTS: [Event; 21] = [
    Event::Mounted,
    Event::Measured,
    Event::DestinationPicked,
    Event::CopyStarted,
    Event::CopyFinished,
    Event::VerifyStarted,
    Event::VerifyClean,
    Event::VerifyDirty,
    Event::Recopy,
    Event::ReformatShown,
    Event::HoldingChanged,
    Event::ReformatDetected,
    Event::BackStarted,
    Event::BackCopied,
    Event::BackClean,
    Event::BackDirty,
    Event::BackRecopy,
    Event::BackVerifyStarted,
    Event::Finished,
    Event::Cancel,
    Event::Abandon,
];

/// The one table of what may follow what. `None`: not allowed.
pub fn next(state: State, ev: Event) -> Option<State> {
    use Event::*;
    use State::*;
    if state.is_terminal() {
        return None;
    }
    match (state, ev) {
        // After the drive was erased the holding copy is the only whole copy: stopping a worker only pauses it.
        (Reformatted | CopyingBack | VerifyingBack | VerifyBackFailed, Cancel) => None,
        (_, Cancel) => Some(Cancelled),
        (_, Abandon) => Some(Abandoned),
        (Chosen, Event::Mounted) => Some(SourceMounted),
        (SourceMounted, Event::Measured) => Some(State::Measured),
        (State::Measured, DestinationPicked) | (DestinationChosen, DestinationPicked) => Some(DestinationChosen),
        (DestinationChosen, CopyStarted) => Some(Copying),
        (Copying, CopyFinished) => Some(Copied),
        (Copied, VerifyStarted) | (Verified, VerifyStarted) | (VerifyFailed, VerifyStarted) => Some(Verifying),
        (Verifying, VerifyClean) => Some(Verified),
        (Verifying, VerifyDirty) => Some(VerifyFailed),
        (VerifyFailed, Recopy) => Some(Copying),
        (Verified, ReformatShown) => Some(AwaitingReformat),
        (AwaitingReformat, HoldingChanged) | (Verified, HoldingChanged) => Some(Copied),
        (AwaitingReformat, ReformatDetected) => Some(Reformatted),
        (Reformatted, BackStarted) => Some(CopyingBack),
        (CopyingBack, BackCopied) => Some(VerifyingBack),
        (VerifyingBack, BackClean) => Some(VerifiedBack),
        (VerifyingBack, BackDirty) => Some(VerifyBackFailed),
        (VerifyBackFailed, BackRecopy) => Some(CopyingBack),
        (VerifyBackFailed, BackVerifyStarted) => Some(VerifyingBack),
        (VerifiedBack, Finished) => Some(Done),
        _ => None,
    }
}

// ---- who the source is ----

/// Who a partition is. Captured when the owner chooses it and checked against fresh data at every later step.
/// Holds no serial number: `drive_key` is a salted hash of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub uuid: String,
    pub size_bytes: u64,
    pub drive_key: String,
    pub part_number: u32,
    pub part_offset: u64,
    pub fs_type: String,
    /// The drive reported no serial number, or one that is no more than a maker's filler (its key rests on that or on
    /// the model; UUID, size and position still count).
    pub weak_serial: bool,
    /// A salted hash of the partition's own id in the drive's partition table, which stays when the partition is
    /// formatted. Empty when there is none, and in a job saved before it was recorded.
    #[serde(default)]
    pub part_key: String,
}

impl Identity {
    /// Why the drive cannot be told from every other one once it is erased and its filesystem id is gone; `None` when
    /// it can. Both are needed: a card reader or dock reports its own serial number for whatever is put in it.
    pub fn lost_by_erase(&self) -> Option<&'static str> {
        if self.weak_serial {
            Some("This drive has no serial number of its own")
        } else if self.part_key.is_empty() {
            Some("This partition has no id that stays when it is formatted")
        } else {
            None
        }
    }
}

// ---- what was found on the drive ----

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipList {
    pub count: u64,
    /// An order-independent fingerprint of every name added (not only the sample): a tick is bound to it.
    #[serde(default)]
    pub fp: u64,
    /// The first few names (relative to the drive), for the lists the owner reads.
    pub sample: Vec<String>,
}

pub const SAMPLE_MAX: usize = 30;

fn name_fp(rel: &str) -> u64 {
    use sha2::{Digest, Sha256};
    let h = Sha256::digest(rel.as_bytes());
    u64::from_le_bytes([h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]])
}

impl SkipList {
    /// What a tick is bound to: the exact list (its names and its count), not only how long it is.
    pub fn ticket(&self) -> u64 {
        self.fp.wrapping_add(self.count.wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }

    pub fn add(&mut self, rel: &str) {
        self.count += 1;
        self.fp = self.fp.wrapping_add(name_fp(rel));
        if self.sample.len() < SAMPLE_MAX {
            self.sample.push(rel.to_string());
        }
    }
}

/// What cannot be carried over. Reported, never followed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    /// Links and junctions.
    pub links: SkipList,
    /// Pipes, sockets and device files.
    pub special: SkipList,
    /// Names the target cannot hold, and paths that are too long.
    pub names: SkipList,
    /// Files that could not be read (a kind the owner may accept losing, with a tick of its own).
    pub unreadable: SkipList,
    /// Folders that could not be listed completely: there may be files in them that were never seen. Never tickable.
    #[serde(default)]
    pub incomplete: SkipList,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cat {
    Links,
    Special,
    Names,
    Unreadable,
}

pub const ALL_CATS: [Cat; 4] = [Cat::Links, Cat::Special, Cat::Names, Cat::Unreadable];

impl Cat {
    pub fn name(self) -> &'static str {
        match self {
            Cat::Links => "links",
            Cat::Special => "special",
            Cat::Names => "names",
            Cat::Unreadable => "unreadable",
        }
    }

    pub fn from_name(s: &str) -> Option<Cat> {
        ALL_CATS.into_iter().find(|c| c.name() == s)
    }
}

impl Skipped {
    pub fn list(&self, c: Cat) -> &SkipList {
        match c {
            Cat::Links => &self.links,
            Cat::Special => &self.special,
            Cat::Names => &self.names,
            Cat::Unreadable => &self.unreadable,
        }
    }

    pub fn list_mut(&mut self, c: Cat) -> &mut SkipList {
        match c {
            Cat::Links => &mut self.links,
            Cat::Special => &mut self.special,
            Cat::Names => &mut self.names,
            Cat::Unreadable => &mut self.unreadable,
        }
    }

    pub fn total(&self) -> u64 {
        ALL_CATS.iter().map(|c| self.list(*c).count).sum()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Big {
    pub rel: String,
    pub size: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Measure {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    pub largest: Vec<Big>,
    /// Bytes under a `steamapps` folder, when there is one.
    pub steam_bytes: Option<u64>,
    pub skipped: Skipped,
}

// ---- where the copy lives ----

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holding {
    /// `<place>/Lunaris holding/<label>-<date>`; everything below it is Lunaris's own.
    pub folder: String,
    /// The mount point of the drive it is on (for the text "on <drive>").
    pub on_mount: String,
    /// Set when a full check found the copy equal to the drive.
    pub verified: Option<Verified>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verified {
    pub files: u64,
    pub bytes: u64,
    pub at_s: i64,
    /// Fingerprints of the names, sizes and dates seen at the check: the drive's and the copy's. The final check
    /// before the commands, and the check before copying back, recompute them from the disk.
    #[serde(default)]
    pub src_meta: String,
    #[serde(default)]
    pub hold_meta: String,
    /// The holding place: its filesystem id, and the device and inode of the `files` folder.
    #[serde(default)]
    pub hold_fs_id: String,
    #[serde(default)]
    pub hold_root_dev: u64,
    #[serde(default)]
    pub hold_root_ino: u64,
}

// ---- what a check found ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffKind {
    /// On the drive, not in the copy.
    Missing,
    /// In the copy, not on the drive.
    Extra,
    /// Different sizes.
    Size,
    /// Same size, different content.
    Content,
    /// A file or folder on the drive could not be read during the check.
    UnreadableSource,
    /// A file or folder of the copy could not be read during the check.
    UnreadableCopy,
    /// A file and a folder (or the other way round) at the same place.
    Kind,
    /// The drive or the copy changed while it was being checked.
    Moving,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diff {
    pub kind: DiffKind,
    pub rel: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub files_compared: u64,
    pub dirs_compared: u64,
    pub bytes_compared: u64,
    /// Files and bytes found on the drive during the check (used again right before the reformat step).
    pub source_files: u64,
    pub source_bytes: u64,
    pub diffs_total: u64,
    /// The first few differences (`MAX_DIFFS`); the report file lists more.
    pub diffs: Vec<Diff>,
    pub skipped: Skipped,
    pub at_s: i64,
    /// Where the full report was written (shown with `~`), when it could be.
    pub file: Option<String>,
    /// SHA-256 over the sorted (path, kind, size, date) of each side, and the same with each file's content hash.
    #[serde(default)]
    pub src_meta: String,
    #[serde(default)]
    pub hold_meta: String,
    #[serde(default)]
    pub src_content: String,
    #[serde(default)]
    pub hold_content: String,
}

pub const MAX_DIFFS: usize = 2000;

impl Report {
    pub fn clean(&self) -> bool {
        self.diffs_total == 0 && self.skipped.incomplete.count == 0
    }
}

/// What the owner has said they accept losing, by category: the ticket of the exact list they were shown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accepted {
    pub links: Option<u64>,
    pub special: Option<u64>,
    pub names: Option<u64>,
    pub unreadable: Option<u64>,
}

impl Accepted {
    pub fn get(&self, c: Cat) -> Option<u64> {
        match c {
            Cat::Links => self.links,
            Cat::Special => self.special,
            Cat::Names => self.names,
            Cat::Unreadable => self.unreadable,
        }
    }

    pub fn set(&mut self, c: Cat, n: Option<u64>) {
        match c {
            Cat::Links => self.links = n,
            Cat::Special => self.special = n,
            Cat::Names => self.names = n,
            Cat::Unreadable => self.unreadable = n,
        }
    }

    /// Categories with something in them that the owner has not accepted at exactly that count.
    pub fn missing(&self, skipped: &Skipped) -> Vec<Cat> {
        ALL_CATS.into_iter().filter(|c| skipped.list(*c).count > 0 && self.get(*c) != Some(skipped.list(*c).ticket())).collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counters {
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewFs {
    pub uuid: String,
    pub fs_type: String,
}

/// How the holding copy ended up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Finish {
    Trashed,
    Kept,
    /// The trash could not take it; it was left where it is.
    LeftInPlace,
}

/// The whole job, as saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub version: u32,
    pub id: String,
    pub created_s: i64,
    pub updated_s: i64,
    pub state: State,
    /// For `Cancelled` and `Abandoned`: the state it was in.
    pub ended_at: Option<State>,
    pub source: Identity,
    pub label: String,
    pub drive_model: String,
    pub measure: Option<Measure>,
    pub holding: Option<Holding>,
    pub counters: Counters,
    pub verify: Option<Report>,
    pub accepted: Accepted,
    pub reformat_shown_s: Option<i64>,
    /// `btrfs` or `ext4`: what the shown commands make.
    pub reformat_fs: Option<String>,
    pub new_fs: Option<NewFs>,
    pub back_report: Option<Report>,
    /// The holding copy was wanted back on the new drive (a copy-back finished and was checked).
    pub finish: Option<Finish>,
    /// The last thing worth saying, in plain words.
    pub note: String,
    /// The job was stopped while the commands were showing and Lunaris could not tell that the drive was left
    /// alone: it may have been erased.
    #[serde(default)]
    pub erase_unsure: bool,
}

impl Job {
    pub fn new(id: String, source: Identity, label: String, drive_model: String, now_s: i64) -> Job {
        Job {
            version: JOB_VERSION,
            id,
            created_s: now_s,
            updated_s: now_s,
            state: State::Chosen,
            ended_at: None,
            source,
            label,
            drive_model,
            measure: None,
            holding: None,
            counters: Counters::default(),
            verify: None,
            accepted: Accepted::default(),
            reformat_shown_s: None,
            reformat_fs: None,
            new_fs: None,
            back_report: None,
            finish: None,
            note: String::new(),
            erase_unsure: false,
        }
    }

    /// Applies an event; returns whether it was allowed. `Cancel` and `Abandon` remember where the job was.
    pub fn apply(&mut self, ev: Event, now_s: i64) -> bool {
        let Some(to) = next(self.state, ev) else { return false };
        if matches!(ev, Event::Cancel | Event::Abandon) {
            self.ended_at = Some(self.state);
        }
        self.state = to;
        self.updated_s = now_s;
        true
    }

    /// May the commands for erasing the drive be shown? Only when a full check found the copy equal to the
    /// drive, and the owner has accepted everything that could not be carried over.
    pub fn may_show_reformat(&self) -> Result<(), String> {
        if !matches!(self.state, State::Verified | State::AwaitingReformat) {
            return Err("The copy has not been checked yet.".into());
        }
        let ok = self.holding.as_ref().is_some_and(|h| h.verified.is_some());
        let rep = self.verify.as_ref();
        if !ok || !rep.is_some_and(Report::clean) {
            return Err("The copy has not been checked clean yet.".into());
        }
        let missing = self.accepted.missing(&rep.map(|r| r.skipped.clone()).unwrap_or_default());
        if !missing.is_empty() {
            return Err("Some things on the drive cannot be copied. Read the list and tick each kind before going on.".into());
        }
        Ok(())
    }

    /// The identity to compare fresh data with: the new filesystem's once the drive was reformatted.
    pub fn current_identity(&self) -> Identity {
        match (&self.new_fs, self.state_is_after_reformat()) {
            (Some(n), true) => Identity { uuid: n.uuid.clone(), fs_type: n.fs_type.clone(), ..self.source.clone() },
            _ => self.source.clone(),
        }
    }

    pub fn state_is_after_reformat(&self) -> bool {
        matches!(self.state, State::Reformatted | State::CopyingBack | State::VerifyingBack | State::VerifiedBack | State::VerifyBackFailed | State::Done)
            || (matches!(self.state, State::Cancelled | State::Abandoned) && self.ended_at.is_some_and(|s| matches!(s, State::Reformatted | State::CopyingBack | State::VerifyingBack | State::VerifiedBack | State::VerifyBackFailed)))
    }
}

// ---- what is offered when ----

/// How the drive looks right now, from a fresh look at the drive service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Connection {
    /// The service could not be asked.
    Unknown,
    NotConnected,
    /// Something else is at that place, or the drive's facts changed; the text says what.
    Different { why: String },
    Connected { mounted: bool, read_only: bool },
}

impl Connection {
    pub fn usable(&self) -> bool {
        matches!(self, Connection::Connected { read_only: false, .. })
    }

    pub fn mounted(&self) -> bool {
        matches!(self, Connection::Connected { mounted: true, read_only: false })
    }
}

/// What the owner may be offered. Anything not in the list is refused by the service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    Mount,
    Measure,
    PickDest,
    PickCustom,
    Copy,
    Pause,
    Resume,
    Verify,
    Recopy,
    Accept,
    ShowReformat,
    CheckReformat,
    BackMount,
    BackStart,
    BackRecopy,
    BackVerify,
    Trash,
    Keep,
    Cancel,
    Abandon,
    /// After the drive was erased: stop using the helper (the owner copies the rest back by hand).
    StopHelper,
    Forget,
}

impl Act {
    pub fn name(self) -> &'static str {
        match self {
            Act::Mount => "mount",
            Act::Measure => "measure",
            Act::PickDest => "pick_dest",
            Act::PickCustom => "pick_custom",
            Act::Copy => "copy",
            Act::Pause => "pause",
            Act::Resume => "resume",
            Act::Verify => "verify",
            Act::Recopy => "recopy",
            Act::Accept => "accept",
            Act::ShowReformat => "show_reformat",
            Act::CheckReformat => "check_reformat",
            Act::BackMount => "back_mount",
            Act::BackStart => "back_start",
            Act::BackRecopy => "back_recopy",
            Act::BackVerify => "back_verify",
            Act::Trash => "trash",
            Act::Keep => "keep",
            Act::Cancel => "cancel",
            Act::Abandon => "abandon",
            Act::StopHelper => "stop_helper",
            Act::Forget => "forget",
        }
    }

    pub fn from_name(s: &str) -> Option<Act> {
        ALL_ACTS.into_iter().find(|a| a.name() == s)
    }
}

pub const ALL_ACTS: [Act; 22] = [
    Act::Mount,
    Act::Measure,
    Act::PickDest,
    Act::PickCustom,
    Act::Copy,
    Act::Pause,
    Act::Resume,
    Act::Verify,
    Act::Recopy,
    Act::Accept,
    Act::ShowReformat,
    Act::CheckReformat,
    Act::BackMount,
    Act::BackStart,
    Act::BackRecopy,
    Act::BackVerify,
    Act::Trash,
    Act::Keep,
    Act::Cancel,
    Act::Abandon,
    Act::StopHelper,
    Act::Forget,
];

/// What a worker is doing right now (none after a restart).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Run {
    Idle,
    Running,
    Paused,
}

/// The actions that make sense for this job now. This is the only list the service accepts actions from.
/// The drive being absent never loses anything: it only switches off what needs the drive.
pub fn offered(job: &Job, conn: &Connection, run: Run) -> Vec<Act> {
    use Act::*;
    let mut v: Vec<Act> = Vec::new();
    let s = job.state;
    if s.is_terminal() {
        return vec![Forget];
    }
    let here = conn.mounted();
    let present = conn.usable();
    let idle = run == Run::Idle;
    let mut add = |ok: bool, a: Act| {
        if ok {
            v.push(a);
        }
    };
    match s {
        State::Chosen => add(present && idle, Mount),
        State::SourceMounted => {
            add(here && idle, Measure);
            add(present && !here && idle, Mount);
        }
        State::Measured => {
            add(idle, PickDest);
            add(idle, PickCustom);
            add(here && idle, Measure);
        }
        State::DestinationChosen => {
            add(here && idle, Copy);
            add(idle, PickDest);
            add(idle, PickCustom);
        }
        State::Copying | State::VerifyingBack | State::Verifying | State::CopyingBack => {
            add(run == Run::Running, Pause);
            let can_go = match s {
                State::Copying | State::Verifying => here,
                _ => present,
            };
            // After a restart nothing runs: "Continue" starts the same work again; a paused worker carries on.
            add(run == Run::Paused || (idle && can_go), Resume);
        }
        State::Copied => {
            add(here && idle, Verify);
            add(present && !here && idle, Mount);
        }
        State::Verified => {
            add(!job.accepted.missing(&job.verify.as_ref().map(|r| r.skipped.clone()).unwrap_or_default()).is_empty(), Accept);
            // The commands need the drive open: its contents are compared with what was checked, right then.
            add(here && job.may_show_reformat().is_ok() && idle, ShowReformat);
            add(here && idle, Verify);
            add(present && !here && idle, Mount);
        }
        State::VerifyFailed => {
            add(here && idle, Recopy);
            add(here && idle, Verify);
            add(present && !here && idle, Mount);
        }
        State::AwaitingReformat => {
            add(idle, CheckReformat);
            // The commands are shown again (or the other format picked) only after a final check of both copies.
            add(here && idle && job.may_show_reformat().is_ok(), ShowReformat);
            add(present && !here && idle, Mount);
        }
        State::Reformatted => {
            add(present && !here && idle, BackMount);
            add(here && idle, BackStart);
        }
        State::VerifyBackFailed => {
            add(here && idle, BackRecopy);
            add(here && idle, BackVerify);
        }
        State::VerifiedBack => {
            add(idle, Trash);
            add(idle, Keep);
        }
        State::Done | State::Cancelled | State::Abandoned => {}
    }
    // Stopping: while something runs, Cancel stops the work (leaving whatever exists); at rest, Abandon ends the job.
    // Either keeps every file where it is.
    // After the drive was erased only an explicit "stop using the helper" ends the job, and Cancel only pauses.
    let erased = matches!(s, State::Reformatted | State::CopyingBack | State::VerifyingBack | State::VerifyBackFailed);
    if run == Run::Idle {
        v.push(if erased { StopHelper } else { Abandon });
    } else {
        v.push(Cancel);
    }
    v
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
