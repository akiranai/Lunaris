//! Memory and swap use, from `/proc/meminfo`.

use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mem {
    pub total_kb: u64,
    /// Total minus what the kernel calls available (so caches do not count as used).
    pub used_kb: u64,
    pub swap_total_kb: u64,
    pub swap_used_kb: u64,
}

pub fn read_mem(root: &Path) -> Mem {
    let text = fs::read_to_string(root.join("proc/meminfo")).unwrap_or_default();
    let get = |key: &str| -> u64 {
        text.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
            .and_then(|v| v.split_whitespace().next()?.parse().ok())
            .unwrap_or(0)
    };
    let total = get("MemTotal");
    let swap_total = get("SwapTotal");
    Mem {
        total_kb: total,
        used_kb: total.saturating_sub(get("MemAvailable")),
        swap_total_kb: swap_total,
        swap_used_kb: swap_total.saturating_sub(get("SwapFree")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::testutil::*;

    #[test]
    fn desktop_values() {
        assert_eq!(
            read_mem(&fixture("sysroot-desktop")),
            Mem {
                total_kb: 31983196,
                used_kb: 31983196 - 10575576,
                swap_total_kb: 31982588,
                swap_used_kb: 31982588 - 30260096
            }
        );
    }

    #[test]
    fn no_swap_and_missing_file() {
        let m = read_mem(&fixture("sysroot-minimal"));
        assert_eq!((m.total_kb, m.used_kb, m.swap_total_kb, m.swap_used_kb), (4000000, 3000000, 0, 0));
        assert_eq!(read_mem(tempfile::tempdir().unwrap().path()), Mem::default());
    }
}
