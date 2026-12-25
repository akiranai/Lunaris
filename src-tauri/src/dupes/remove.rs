//! Removing the extra copies. Two steps like every removal in Lunaris: `preview` checks the request and
//! hands back a short-lived token; `confirm` takes only that token, looks at the files again (same size,
//! same whole-file hash, and a copy that stays) and moves each one that still qualifies to the trash through
//! `trashcan::move_checked`, the same last step the Storage page uses.

use super::find::{hash_file, Copy, Hashed};
use super::{DupeStore, Group};
use crate::actionlog::{self, ActionEntry};
use crate::paths::Paths;
use crate::scan::{is_in_trash, Entry, NodeKind};
use crate::trashcan::{self, Env, Tree, Trasher};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

const TOKEN_LIFE: Duration = Duration::from_secs(120);
const MAX_FILES: usize = 2000;

pub const EXPIRED: &str = "That request has expired. Tick the files again.";
pub const KEEP_ONE: &str = "Every copy in a group was ticked. Lunaris always keeps one, so nothing was changed.";
pub const KEEP_NOT_TRASH: &str = "The only copy left would be one that is in the trash, so nothing was changed.";

pub struct Pending {
    token: String,
    paths: Vec<PathBuf>,
    gen: u64,
    at: Instant,
}

#[cfg(test)]
impl Pending {
    pub fn for_test(token: &str, paths: Vec<PathBuf>) -> Pending {
        Pending { token: token.into(), paths, gen: 0, at: Instant::now() }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PreviewFile {
    /// For showing only (home written as `~`); the backend keeps the real paths under the token.
    pub path: String,
    pub size: u64,
    /// Space this file gives back: its size, or nothing when it has another name outside the checked folder.
    pub frees: u64,
    pub shared: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RemovePreview {
    pub token: String,
    pub files: Vec<PreviewFile>,
    /// What the files give back together (files with another name elsewhere count nothing).
    pub total_bytes: u64,
    /// How many groups lose copies (each keeps at least one).
    pub groups: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Skipped {
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RemoveDone {
    pub moved: u32,
    pub freed_bytes: u64,
    /// Moved files that freed nothing by themselves: another name for the file exists elsewhere.
    pub shared: Vec<String>,
    pub skipped: Vec<Skipped>,
    pub note: Option<String>,
}

fn token() -> Option<String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The findings as the shared trash checks see them: a copy is an entry; trashing one forgets it here
/// and in the Storage page's map.
pub struct DupTree<'a> {
    pub store: &'a DupeStore,
    pub scan: &'a dyn Tree,
    pub protected: &'a [PathBuf],
}

impl Tree for DupTree<'_> {
    fn lookup(&self, path: &Path) -> Option<Entry> {
        let g = self.store.state();
        let (_, c) = DupeStore::find_copy(&g, path)?;
        Some(Entry {
            name: name_of(&c.path),
            path: c.path.clone(),
            kind: NodeKind::File,
            size: c.size,
            files: 1,
            mtime_s: c.mtime_s,
            protected: crate::scan::is_protected(&c.path, self.protected),
            holds_protected: false,
            models: crate::scan::models::is_model_file(&c.path, c.size),
            unreadable: false,
            snapshot_stub: false,
            bucket_count: 0,
            view_only: false,
        })
    }

    fn forget(&self, path: &Path) {
        self.store.forget_copy(path);
        self.scan.forget(path);
    }
}

/// Is this file, right now, still the one the scan saw (same inode, size) with the same whole-file hash?
/// Returns how many names it has now.
fn still_identical(c: &Copy, group: &Group) -> Result<u64, String> {
    let md = std::fs::symlink_metadata(&c.path).map_err(|_| "it is no longer there".to_string())?;
    if !md.is_file() {
        return Err("it is no longer an ordinary file".into());
    }
    if md.len() != group.size || md.dev() != c.dev || md.ino() != c.ino {
        return Err("it changed since the check".into());
    }
    let never = AtomicBool::new(false);
    match hash_file(&c.path, None, group.size, Some((c.dev, c.ino)), &never, None, Duration::ZERO) {
        Hashed::Done(h) if h == group.hash => Ok(md.nlink()),
        Hashed::Done(_) => Err("its content changed since the check".into()),
        _ => Err("it could not be read".into()),
    }
}

impl DupeStore {
    /// Checks the request and keeps it under a one-use token. Every rule is enforced here, not in the window:
    /// only files of the current findings, never every copy of a group, and the shared trash checks.
    pub fn remove_preview(&self, raw: &[String], env: &Env, scan: &dyn Tree) -> Result<RemovePreview, String> {
        if raw.is_empty() {
            return Err("Tick at least one file first.".into());
        }
        if raw.len() > MAX_FILES {
            return Err("That is too many files at once. Tick fewer.".into());
        }
        let tree = DupTree { store: self, scan, protected: &env.protected };
        let trashes = env.trashes();
        let (paths, files, groups, gen) = {
            let g = self.state();
            if g.state != super::State::Done {
                return Err("There is no finished check to remove files from.".into());
            }
            let mut seen: HashSet<&str> = HashSet::new();
            let mut per_group: HashMap<usize, usize> = HashMap::new();
            let mut paths = Vec::new();
            let mut files = Vec::new();
            for r in raw {
                if !seen.insert(r.as_str()) {
                    return Err("The same file was ticked twice.".into());
                }
                let p = PathBuf::from(r);
                let Some((id, c)) = Self::find_copy(&g, &p) else {
                    return Err("One of those files is not in the check's results, so Lunaris will not move it.".into());
                };
                *per_group.entry(id).or_default() += 1;
                // Another name for the file outside the checked folder: moving this one frees nothing.
                let shared = std::fs::symlink_metadata(&p).map_or(c.nlink > 1, |m| m.nlink() > 1);
                files.push(PreviewFile { path: crate::paths::tilde(&p, &env.home), size: c.size, frees: if shared { 0 } else { c.size }, shared });
                paths.push(p);
            }
            let ticked: HashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
            for (id, n) in &per_group {
                if g.groups.get(id).is_none_or(|grp| *n >= grp.copies.len()) {
                    return Err(KEEP_ONE.into());
                }
                // A copy in the trash is on its way out: it cannot be the one that stays.
                if g.groups.get(id).is_none_or(|grp| !grp.copies.iter().any(|c| !ticked.contains(c.path.as_path()) && !is_in_trash(&c.path, &trashes))) {
                    return Err(KEEP_NOT_TRASH.into());
                }
            }
            (paths, files, per_group.len() as u32, g.gen)
        };
        for p in &paths {
            // The shared rules: inside home, not protected, not a drive, in the findings.
            trashcan::check(&p.to_string_lossy(), env, &tree).map_err(|m| format!("{}: {m}", name_of(p)))?;
        }
        let Some(t) = token() else { return Err("Lunaris could not make a safe request code, so it will not move anything.".into()) };
        let total_bytes = files.iter().map(|f| f.frees).sum();
        self.state().pending = Some(Pending { token: t.clone(), paths, gen, at: Instant::now() });
        Ok(RemovePreview { token: t, files, total_bytes, groups })
    }

    /// Takes the token (good once, even if this then fails), looks at every file again and moves to the
    /// trash only those that are still identical copies with another identical copy staying.
    pub fn remove_confirm(&self, tok: &str, env: &Env, scan: &dyn Tree, trasher: &dyn Trasher, paths: &Paths, now: i64) -> Result<RemoveDone, String> {
        let (selected, groups) = {
            let mut g = self.state();
            let p = match g.pending.take() {
                Some(p) if p.token == tok && p.at.elapsed() < TOKEN_LIFE && p.gen == g.gen && g.state == super::State::Done => p,
                _ => return Err(EXPIRED.into()),
            };
            // The group of every selected file, copied now: the findings change as files move.
            let mut order: Vec<usize> = Vec::new();
            for path in &p.paths {
                let Some((id, _)) = Self::find_copy(&g, path) else { return Err(EXPIRED.into()) };
                if !order.contains(&id) {
                    order.push(id);
                }
            }
            let groups: Vec<Group> = order.iter().filter_map(|id| g.groups.get(id).cloned()).collect();
            (p.paths, groups)
        };
        let tree = DupTree { store: self, scan, protected: &env.protected };
        let trashes = env.trashes();
        let want: HashSet<&Path> = selected.iter().map(PathBuf::as_path).collect();
        let (mut moved, mut freed) = (0u32, 0u64);
        let mut shared: Vec<String> = Vec::new();
        let mut skipped: Vec<Skipped> = Vec::new();
        let mut log_trouble = false;
        let skip = |path: &Path, reason: String, skipped: &mut Vec<Skipped>| {
            let logged = actionlog::append(paths, &ActionEntry { time: now, action: "trash".into(), target: path.to_string_lossy().into_owned(), freed_bytes: 0, ok: false, message: format!("Duplicate finder skipped it: {reason}") });
            skipped.push(Skipped { name: name_of(path), reason });
            logged.is_err()
        };
        for grp in &groups {
            let mine: Vec<&Copy> = grp.copies.iter().filter(|c| want.contains(c.path.as_path())).collect();
            // A copy that stays must still be there with the same content, and not in the trash: otherwise nothing of this group goes.
            let keeper = grp.copies.iter().filter(|c| !want.contains(c.path.as_path()) && !is_in_trash(&c.path, &trashes)).any(|c| still_identical(c, grp).is_ok());
            for c in mine {
                if !keeper {
                    log_trouble |= skip(&c.path, "no other copy with the same content is left to keep".into(), &mut skipped);
                    continue;
                }
                let links = match still_identical(c, grp) {
                    Ok(n) => n,
                    Err(why) => {
                        log_trouble |= skip(&c.path, why, &mut skipped);
                        continue;
                    }
                };
                match trashcan::move_checked(&c.path, env, &tree, trasher, paths, now) {
                    Ok(d) => {
                        moved += 1;
                        if links > 1 {
                            shared.push(name_of(&c.path));
                        } else {
                            freed += d.size;
                        }
                        log_trouble |= d.note.is_some();
                    }
                    // move_checked has already written its own log line.
                    Err(m) => skipped.push(Skipped { name: name_of(&c.path), reason: m }),
                }
            }
        }
        let note = log_trouble.then(|| "Some lines could not be written to the action log.".to_string());
        Ok(RemoveDone { moved, freed_bytes: freed, shared, skipped, note })
    }
}
