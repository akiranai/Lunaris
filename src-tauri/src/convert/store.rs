//! The job's file: `<state folder>/convert-job.json`, private to the owner (mode 0600), written to a new
//! file and renamed over the old one so a crash never leaves half a job. A file that cannot be read is set
//! aside, never deleted: it may be the only note of where a holding copy is.

use super::model::{Job, JOB_VERSION};
use crate::paths::Paths;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

pub const FILE: &str = "convert-job.json";

pub fn path(paths: &Paths) -> PathBuf {
    paths.state_dir.join(FILE)
}

/// What the file holds.
#[derive(Debug, PartialEq)]
pub enum Loaded {
    Nothing,
    Job(Box<Job>),
    /// The file exists but cannot be understood (damaged, or written by a newer Lunaris).
    Damaged(String),
}

pub fn load(paths: &Paths) -> Loaded {
    let p = path(paths);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::Nothing,
        Err(e) => return Loaded::Damaged(format!("the saved job could not be read ({})", e.kind())),
    };
    match serde_json::from_str::<Job>(&text) {
        Ok(j) if j.version == JOB_VERSION => Loaded::Job(Box::new(j)),
        Ok(_) => Loaded::Damaged("the saved job was written by another version of Lunaris".into()),
        Err(_) => Loaded::Damaged("the saved job is damaged".into()),
    }
}

/// Saves the job. The new file is synced before it replaces the old one.
pub fn save(paths: &Paths, job: &Job) -> std::io::Result<()> {
    std::fs::create_dir_all(&paths.state_dir)?;
    let p = path(paths);
    let tmp = p.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(job).map_err(std::io::Error::other)?;
    let _ = std::fs::remove_file(&tmp);
    {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &p)?;
    if let Ok(d) = std::fs::File::open(&paths.state_dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Removes the file (only when the owner forgets a finished job).
pub fn clear(paths: &Paths) -> std::io::Result<()> {
    match std::fs::remove_file(path(paths)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Sets an unreadable file aside (`.damaged`), so a new job can start and the old note is still there.
pub fn set_aside(paths: &Paths) -> std::io::Result<()> {
    let p = path(paths);
    if p.exists() {
        std::fs::rename(&p, p.with_extension("json.damaged"))?;
    }
    Ok(())
}

// ---- past conversions: the note of where a holding copy is ----

pub const PAST_FILE: &str = "convert-past.json";
const PAST_MAX: usize = 20;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Past {
    pub ended_s: i64,
    pub label: String,
    pub folder: String,
    pub erase_possible: bool,
    /// The folder could not be seen when the job was closed (for example its drive was unplugged).
    #[serde(default)]
    pub unreachable: bool,
}

/// What the starting page shows for one past conversion.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct PastView {
    pub date: String,
    pub label: String,
    pub folder: String,
    pub exists: bool,
    pub note: String,
}

/// The saved list. A file that cannot be understood is renamed `convert-past.json.damaged-<date>` (never overwritten,
/// never deleted: it may hold the only note of a holding copy) and the list starts empty; `past_notice` then says so.
pub fn load_past(paths: &Paths) -> Vec<Past> {
    read_past(paths).unwrap_or_default()
}

/// `Err` only when the file exists but cannot be read at all (then nothing may be saved over it).
fn read_past(paths: &Paths) -> std::io::Result<Vec<Past>> {
    let p = paths.state_dir.join(PAST_FILE);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            set_past_aside(paths);
            return Ok(Vec::new());
        }
        Err(e) => return Err(e),
    };
    match serde_json::from_str::<Vec<Past>>(&text) {
        Ok(v) => Ok(v),
        Err(_) => {
            set_past_aside(paths);
            Ok(Vec::new())
        }
    }
}

/// Renames a damaged past list to a name nothing else has.
fn set_past_aside(paths: &Paths) {
    let p = paths.state_dir.join(PAST_FILE);
    let day = super::fsview::date_text(crate::now_s());
    for n in 0..1000 {
        let name = if n == 0 { format!("{PAST_FILE}.damaged-{day}") } else { format!("{PAST_FILE}.damaged-{day}-{n}") };
        let to = paths.state_dir.join(name);
        if std::fs::symlink_metadata(&to).is_err() {
            let _ = std::fs::rename(&p, to);
            return;
        }
    }
}

/// A plain line when a damaged list was set aside (empty when none was).
pub fn past_notice(paths: &Paths) -> String {
    let prefix = format!("{PAST_FILE}.damaged-");
    let mut names: Vec<String> = std::fs::read_dir(&paths.state_dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with(&prefix)).collect();
    names.sort();
    match names.last() {
        Some(n) => format!("Lunaris could not read its list of past conversions. The old file was set aside, not deleted, as {n} in its state folder; the list below starts again from here."),
        None => String::new(),
    }
}

fn save_past(paths: &Paths, list: &[Past]) -> std::io::Result<()> {
    std::fs::create_dir_all(&paths.state_dir)?;
    let p = paths.state_dir.join(PAST_FILE);
    let tmp = p.with_extension("json.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    f.write_all(serde_json::to_string_pretty(list).map_err(std::io::Error::other)?.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, &p)?;
    std::fs::File::open(&paths.state_dir)?.sync_all()
}

/// Keeps a line about the job's holding copy, whether or not the folder can be seen right now (its drive may be
/// unplugged: that is when the note matters most). `Err` means the note was NOT saved; the caller must not close the job.
pub fn remember_past(paths: &Paths, job: &Job, now_s: i64) -> std::io::Result<()> {
    let Some(h) = job.holding.as_ref() else { return Ok(()) };
    let reachable = std::fs::symlink_metadata(&h.folder).is_ok();
    let erase_possible = job.erase_unsure || matches!(job.ended_at, Some(s) if s.is_after_erase()) || job.state_is_after_reformat();
    let mut list = read_past(paths)?;
    let was_erased = list.iter().any(|p| p.folder == h.folder && p.erase_possible);
    list.retain(|p| p.folder != h.folder);
    list.insert(0, Past { ended_s: now_s, label: job.label.clone(), folder: h.folder.clone(), erase_possible: erase_possible || was_erased, unreachable: !reachable });
    // The cap drops the oldest plain notes only; a note that says the holding copy may be the only copy stays.
    while list.len() > PAST_MAX {
        match list.iter().rposition(|p| !p.erase_possible) {
            Some(i) => {
                list.remove(i);
            }
            None => break,
        }
    }
    save_past(paths, &list)
}

pub fn past_views(paths: &Paths) -> Vec<PastView> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    load_past(paths)
        .into_iter()
        .map(|p| {
            let exists = std::fs::symlink_metadata(&p.folder).is_ok();
            let mut note = if p.erase_possible { "The drive was erased: this may be the only copy of those files.".to_string() } else { "Lunaris left it there.".to_string() };
            if !exists {
                note.push_str(if p.unreachable { " The folder cannot be seen right now (it was not reachable when this was closed either; its drive may be unplugged)." } else { " The folder is not there right now." });
            } else if p.unreachable {
                note.push_str(" It was not reachable when this was closed, but it can be seen now.");
            }
            PastView { date: super::fsview::date_text(p.ended_s), label: super::view::plain(&p.label, 60), folder: crate::paths::tilde(std::path::Path::new(&p.folder), &home), exists, note }
        })
        .collect()
}
