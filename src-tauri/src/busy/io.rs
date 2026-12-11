//! Disk traffic per program from `/proc/<pid>/io` (readable for the owner's own processes only).

use crate::procs::ProgramUse;
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IoStat {
    /// The process's start time: a reused process id is a different process.
    pub start: u64,
    pub read: u64,
    pub write: u64,
}

pub type IoSnap = HashMap<u32, IoStat>;

/// `read_bytes` and `write_bytes` (what really went to or came from the drive) of a `/proc/<pid>/io` text.
pub fn parse_io(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.trim().parse::<u64>().ok());
    Some((field("read_bytes:")?, field("write_bytes:")?))
}

/// The counters of every process of every row that can be read; the others are simply missing.
pub fn read_all(root: &Path, rows: &[ProgramUse]) -> IoSnap {
    let mut out = IoSnap::new();
    for r in rows {
        for (&pid, &start) in r.pids.iter().zip(&r.starts) {
            let Ok(text) = std::fs::read_to_string(root.join(pid.to_string()).join("io")) else { continue };
            if let Some((read, write)) = parse_io(&text) {
                out.insert(pid, IoStat { start, read, write });
            }
        }
    }
    out
}

/// (read, write) bytes per second of one program. Only processes readable now AND at the first look
/// (same start time) count; `None` when there is no such process.
pub fn rates(prev: &IoSnap, now: &IoSnap, elapsed_s: f64, row: &ProgramUse) -> (Option<u64>, Option<u64>) {
    let secs = elapsed_s.max(0.05);
    let (mut read, mut write, mut any) = (0u64, 0u64, false);
    for pid in &row.pids {
        let (Some(n), Some(p)) = (now.get(pid), prev.get(pid)) else { continue };
        if n.start != p.start {
            continue;
        }
        any = true;
        read += n.read.saturating_sub(p.read);
        write += n.write.saturating_sub(p.write);
    }
    if !any {
        return (None, None);
    }
    (Some((read as f64 / secs) as u64), Some((write as f64 / secs) as u64))
}
