//! What kind of swap this PC has (so the window can say honestly what a big number means),
//! and which programs hold the most swapped memory. Everything is read from files the
//! owner's own programs expose without a password; nothing is run.

use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SwapKind {
    None,
    /// Compressed memory (zram): "swap" that never touches a drive.
    Zram,
    /// A partition on a drive.
    Disk,
    /// A swap file on a drive.
    File,
    /// More than one kind at once.
    Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SwapInfo {
    pub kind: SwapKind,
    /// Zram only: the size of what was swapped out, before compression (KB).
    pub zram_stored_kb: u64,
    /// Zram only: the memory that data takes after compression (KB).
    pub zram_used_kb: u64,
}

/// Kinds of the swap areas in `/proc/swaps` text: zram devices are named `/dev/zram*`, else the
/// kernel's own "partition" or "file" type says where it lives.
pub fn kind_of(swaps: &str) -> SwapKind {
    let mut kinds: Vec<SwapKind> = swaps
        .lines()
        .skip(1)
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            let (name, ty) = (w.next()?, w.next()?);
            Some(if name.starts_with("/dev/zram") {
                SwapKind::Zram
            } else if ty == "file" {
                SwapKind::File
            } else {
                SwapKind::Disk
            })
        })
        .collect();
    kinds.sort_by_key(|k| *k as u8);
    kinds.dedup();
    match kinds.as_slice() {
        [] => SwapKind::None,
        [k] => *k,
        _ => SwapKind::Mixed,
    }
}

/// Just the kind, for the sample (one small file).
pub fn kind_at(root: &Path) -> SwapKind {
    kind_of(&std::fs::read_to_string(root.join("proc/swaps")).unwrap_or_default())
}

pub fn info(root: &Path) -> SwapInfo {
    let kind = kind_of(&std::fs::read_to_string(root.join("proc/swaps")).unwrap_or_default());
    let (mut stored, mut used) = (0u64, 0u64);
    if matches!(kind, SwapKind::Zram | SwapKind::Mixed) {
        if let Ok(rd) = std::fs::read_dir(root.join("sys/block")) {
            for e in rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("zram")) {
                // mm_stat: orig_data_size compr_data_size mem_used_total ... (bytes)
                let Ok(t) = std::fs::read_to_string(e.path().join("mm_stat")) else { continue };
                let f: Vec<u64> = t.split_whitespace().filter_map(|x| x.parse().ok()).collect();
                if let (Some(o), Some(m)) = (f.first(), f.get(2)) {
                    stored += o / 1024;
                    used += m / 1024;
                }
            }
        }
    }
    SwapInfo { kind, zram_stored_kb: stored, zram_used_kb: used }
}

/// "Cached" plus "Buffers" from `/proc/meminfo`: memory holding copies of files, handed back when needed.
pub fn cached_kb(root: &Path) -> u64 {
    let text = std::fs::read_to_string(root.join("proc/meminfo")).unwrap_or_default();
    ["Cached", "Buffers"].iter().filter_map(|k| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(':')?.split_whitespace().next()?.parse::<u64>().ok())).sum()
}

/// The most pids looked at in one go.
pub const MAX_PIDS: usize = 2000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SwappedProgram {
    pub name: String,
    pub parts: usize,
    /// What the program has swapped out (compressed memory on zram), in KB.
    pub swapped_kb: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SwappedList {
    pub programs: Vec<SwappedProgram>,
    /// Only the first 2000 processes were looked at.
    pub cut_short: bool,
}

/// The owner's programs holding the most swapped memory, grouped by program name (the names every list uses). Reads
/// `/proc/<pid>/status` (`VmSwap`) of at most `MAX_PIDS` processes; other users' are skipped.
pub fn top_swapped(root: &Path, my_uid: u32, limit: usize, names: &crate::procs::Names) -> SwappedList {
    let mut groups: HashMap<String, (usize, u64)> = HashMap::new();
    let mut snap = None;
    let mut seen = 0usize;
    let mut cut_short = false;
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
            if seen >= MAX_PIDS {
                cut_short = true;
                break;
            }
            seen += 1;
            let Ok(status) = std::fs::read_to_string(e.path().join("status")) else { continue };
            let get = |k: &str| status.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(':')).map(str::trim);
            let uid: Option<u32> = get("Uid").and_then(|v| v.split_whitespace().next()?.parse().ok());
            let swap: u64 = get("VmSwap").and_then(|v| v.split_whitespace().next()?.parse().ok()).unwrap_or(0);
            if uid != Some(my_uid) || swap == 0 {
                continue;
            }
            // The look at who belongs to whom is only made when something is swapped out at all.
            let name = names.of(snap.get_or_insert_with(|| names.snapshot(root)), pid).or_else(|| get("Name").map(crate::procs::pretty)).unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let g = groups.entry(name).or_insert((0, 0));
            g.0 += 1;
            g.1 += swap;
        }
    }
    let mut programs: Vec<SwappedProgram> = groups.into_iter().map(|(name, (parts, swapped_kb))| SwappedProgram { name, parts, swapped_kb }).collect();
    programs.sort_by(|a, b| b.swapped_kb.cmp(&a.swapped_kb).then_with(|| a.name.cmp(&b.name)));
    programs.truncate(limit);
    SwappedList { programs, cut_short }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n";

    #[test]
    fn swap_kind_table() {
        let line = |n: &str, t: &str| format!("{n}\t\t{t}\t\t1000\t\t5\t\t-2\n");
        let t = [
            (String::new(), SwapKind::None),
            (HEAD.to_string(), SwapKind::None),
            (format!("{HEAD}{}", line("/dev/zram0", "partition")), SwapKind::Zram),
            (format!("{HEAD}{}", line("/dev/nvme0n1p3", "partition")), SwapKind::Disk),
            (format!("{HEAD}{}", line("/swapfile", "file")), SwapKind::File),
            (format!("{HEAD}{}{}", line("/dev/zram0", "partition"), line("/dev/zram1", "partition")), SwapKind::Zram),
            (format!("{HEAD}{}{}", line("/dev/zram0", "partition"), line("/dev/sda2", "partition")), SwapKind::Mixed),
        ];
        for (text, want) in t {
            assert_eq!(kind_of(&text), want, "{text:?}");
        }
    }

    #[test]
    fn zram_sizes_come_from_mm_stat() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("proc")).unwrap();
        std::fs::write(d.path().join("proc/swaps"), format!("{HEAD}/dev/zram0\t\tpartition\t\t100\t\t5\t\t100\n")).unwrap();
        std::fs::create_dir_all(d.path().join("sys/block/zram0")).unwrap();
        std::fs::create_dir_all(d.path().join("sys/block/nvme0n1")).unwrap();
        std::fs::write(d.path().join("sys/block/zram0/mm_stat"), "10485760 2097152 3145728 0 0 0 0 0\n").unwrap();
        assert_eq!(info(d.path()), SwapInfo { kind: SwapKind::Zram, zram_stored_kb: 10240, zram_used_kb: 3072 });
        assert_eq!(info(tempfile::tempdir().unwrap().path()).kind, SwapKind::None);
    }

    fn proc(root: &Path, pid: &str, uid: u32, name: &str, swap: Option<u64>) {
        let d = root.join(pid);
        std::fs::create_dir_all(&d).unwrap();
        let mut s = format!("Name:\t{name}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n");
        if let Some(k) = swap {
            s.push_str(&format!("VmSwap:\t{k} kB\n"));
        }
        std::fs::write(d.join("status"), s).unwrap();
    }

    #[test]
    fn top_swapped_groups_by_name_skips_others_and_sorts() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        proc(r, "10", 1000, "firefox", Some(500));
        proc(r, "11", 1000, "firefox", Some(300));
        proc(r, "12", 1000, "game-bin", Some(900));
        proc(r, "13", 1000, "idle", Some(0));
        proc(r, "14", 1000, "kthread", None);
        proc(r, "15", 0, "rootd", Some(99_999));
        std::fs::create_dir_all(r.join("self")).unwrap();
        let names = crate::procs::Names::default();
        let l = top_swapped(r, 1000, 5, &names);
        assert!(!l.cut_short);
        assert_eq!(l.programs, vec![SwappedProgram { name: "Game".into(), parts: 1, swapped_kb: 900 }, SwappedProgram { name: "Firefox".into(), parts: 2, swapped_kb: 800 }]);
        assert_eq!(top_swapped(r, 1000, 1, &names).programs.len(), 1);
    }

    #[test]
    fn swapped_programs_carry_the_names_of_the_other_lists() {
        let t = crate::procs::trees::Tree::load("steam-game");
        t.add("[5012] parent=5011 swap=300\ncomm=steamwebhelper\nexe=/home/maren/.local/share/Steam/steamrt64/steamwebhelper\n[5032] parent=5023 swap=900\ncomm=GameThread\nexe=/x/proton/files/bin/wine64-preloader\nargs=Z:\\g\\Example Racer\\Racer.exe\n[5030] parent=5023 swap=1\ncomm=wineserver\nexe=/x/proton/files/bin/wineserver\n");
        let l = top_swapped(t.path(), 1000, 5, &crate::procs::Names::default());
        assert_eq!(l.programs.iter().map(|p| (p.name.as_str(), p.parts, p.swapped_kb >> 10)).collect::<Vec<_>>(), [("Racer", 2, 901), ("Steam", 1, 300)]);
    }

    #[test]
    fn it_stops_after_two_thousand_processes() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..(MAX_PIDS + 50) {
            proc(d.path(), &(100 + i).to_string(), 1000, "p", Some(1));
        }
        let l = top_swapped(d.path(), 1000, 5, &crate::procs::Names::default());
        assert!(l.cut_short);
        assert_eq!(l.programs[0].parts, MAX_PIDS);
    }

    #[test]
    fn cached_adds_buffers() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("proc")).unwrap();
        std::fs::write(d.path().join("proc/meminfo"), "MemTotal: 1 kB\nBuffers:  100 kB\nCached:   900 kB\nSwapCached: 5 kB\n").unwrap();
        assert_eq!(cached_kb(d.path()), 1000);
    }
}
