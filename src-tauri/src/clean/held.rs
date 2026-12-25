//! Whether snapshots still hold what a clean-up removes. On a btrfs drive a snapshot keeps the files of its own
//! subvolume: removing them there gives the space back only when the last snapshot that has them is gone. A folder
//! that is a subvolume of its own (often `/home` or `/var/cache`) is not in the snapshots of the one around it.

use super::store::Act;
use crate::runner::Runner;
use serde::Serialize;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Held {
    /// No snapshots there: the space comes back at once.
    #[default]
    No,
    /// There are snapshots there, but Lunaris may not look into them without a password.
    May,
    Yes,
    /// The snapshot tool gave no answer, so not even that is known.
    Unknown,
}

/// What the owner loaded on the Snapshots page a short while ago.
#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    pub config: String,
    /// When the newest snapshot was taken.
    pub newest_s: i64,
}

/// A subvolume that has snapshots.
#[derive(Clone, Debug)]
pub(crate) struct Kept {
    /// The device number of its files: every btrfs subvolume has its own.
    pub dev: u64,
    /// The folder its snapshots are in.
    pub shelf: PathBuf,
    pub newest_s: Option<i64>,
}

const LOADED_LATELY_S: i64 = 3600;
/// The tool may have to start a helper of its own first.
const ANSWER_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// What a loaded list says, while it is fresh enough to rely on.
pub fn known(l: Option<&crate::snapshots::Listing>, now_s: i64) -> Option<Known> {
    let l = l.filter(|l| !l.out_of_date && (0..LOADED_LATELY_S).contains(&(now_s - l.loaded_at)))?;
    let newest_s = l.snaps.iter().filter(|s| s.number != 0).filter_map(|s| s.time_s).max()?;
    Some(Known { config: l.config.clone(), newest_s })
}

fn on_btrfs(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    const BTRFS: i64 = 0x9123_683E;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return false };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid C string and `st` a zeroed statfs the call fills in.
    unsafe { libc::statfs(c.as_ptr(), &mut st) == 0 && st.f_type as i64 == BTRFS }
}

/// The subvolumes the snapshot tool looks after, as it lists them without a password. None without the tool, and
/// `None` when it is there and did not answer.
pub(crate) fn kept(runner: &dyn Runner, known: Option<&Known>) -> Option<Vec<Kept>> {
    let argv: Vec<String> = ["snapper", "--jsonout", "list-configs"].map(String::from).into();
    let o = match runner.run_c_timeout(&argv, ANSWER_LIMIT) {
        Ok(o) if o.status == 0 => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(vec![]),
        _ => return None,
    };
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).ok()?;
    let rows = v["configs"].as_array()?.iter();
    let kept = rows
        .filter_map(|r| {
            let at = Path::new(r["subvolume"].as_str()?);
            let dev = std::fs::metadata(at).ok()?.dev();
            on_btrfs(at).then(|| Kept { dev, shelf: at.join(".snapshots"), newest_s: known.filter(|k| r["config"] == k.config.as_str()).map(|k| k.newest_s) })
        })
        .collect();
    Some(kept)
}

/// The folders an item removes from for good (what goes to the trash is not removed yet).
fn places(act: &Act) -> Vec<&Path> {
    match act {
        Act::Contents { roots } => roots.iter().map(PathBuf::as_path).collect(),
        Act::Trash { tool, .. } => tool.dirs.iter().map(PathBuf::as_path).collect(),
        Act::PkgCache => vec![Path::new("/var/cache/pacman/pkg")],
        Act::Orphans { .. } => vec![Path::new("/usr")],
        // The part's own folder is gone afterwards; the one they are all in ("…/runtime") stays.
        Act::FlatpakParts { parts } => parts.iter().filter_map(|p| p.dir.ancestors().nth(4)).collect::<std::collections::BTreeSet<_>>().into_iter().collect(),
        Act::Journal => vec![Path::new("/var/log/journal")],
        Act::Games { folders } => folders.iter().filter(|f| !f.to_trash).map(|f| f.base.as_path()).collect(),
    }
}

/// What is said without the tool's answer: only a btrfs drive can have such snapshots.
pub(crate) fn not_known(act: &Act, btrfs: impl Fn(&Path) -> bool) -> Held {
    if places(act).into_iter().any(btrfs) { Held::Unknown } else { Held::No }
}

/// `installed_last`: when the newest of the packages to remove was installed. A snapshot taken after that has them all.
pub(crate) fn held(act: &Act, installed_last: Option<i64>, kept: Option<&[Kept]>) -> Held {
    let Some(kept) = kept else { return not_known(act, on_btrfs) };
    if kept.is_empty() {
        return Held::No;
    }
    let mut all = Held::No;
    for dev in places(act).into_iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.dev()) {
        // A btrfs folder without anything in it has the size 0. That can be seen even where the list cannot be read.
        let Some(k) = kept.iter().find(|k| k.dev == dev && !std::fs::metadata(&k.shelf).is_ok_and(|m| m.len() == 0)) else { continue };
        if matches!(act, Act::Orphans { .. }) && installed_last.zip(k.newest_s).is_some_and(|(i, n)| i < n) {
            return Held::Yes;
        }
        all = Held::May;
    }
    all
}

/// When the newest of these packages was installed, from the package manager's own records. `None` if one does not say.
pub(crate) fn installed_last(db: &Path, names: &[String]) -> Option<i64> {
    let mut left: std::collections::HashSet<&str> = names.iter().map(String::as_str).collect();
    let mut last = None;
    for e in std::fs::read_dir(db).ok()?.flatten() {
        // "name-version-release"; a name may have dashes of its own.
        let folder = e.file_name().to_string_lossy().into_owned();
        let Some(name) = folder.rsplitn(3, '-').nth(2).filter(|n| left.contains(n)) else { continue };
        let desc = std::fs::read_to_string(e.path().join("desc")).ok()?;
        let at: i64 = desc.lines().skip_while(|l| *l != "%INSTALLDATE%").nth(1)?.trim().parse().ok()?;
        last = last.max(Some(at));
        left.remove(name);
    }
    last.filter(|_| left.is_empty())
}

/// What a result says about the space; empty when it is back.
pub(crate) fn sentence(h: Held) -> &'static str {
    match h {
        Held::No => "",
        Held::May => "Your snapshots may still hold it; if so, the space comes back as they are deleted.",
        Held::Yes => "Your snapshots still hold it; the space comes back as they are deleted.",
        Held::Unknown => "Not known: whether your snapshots still hold it. If so, the space comes back as they are deleted.",
    }
}
