//! Network byte totals since boot.

use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NetCounters {
    pub rx: u64,
    pub tx: u64,
}

/// Received and sent bytes summed over every interface except loopback.
pub fn read_net(root: &Path) -> NetCounters {
    let text = fs::read_to_string(root.join("proc/net/dev")).unwrap_or_default();
    let mut n = NetCounters::default();
    for line in text.lines() {
        let Some((iface, rest)) = line.split_once(':') else { continue };
        if iface.trim() == "lo" {
            continue;
        }
        let f: Vec<&str> = rest.split_whitespace().collect();
        if f.len() < 9 {
            continue;
        }
        n.rx += f[0].parse::<u64>().unwrap_or(0);
        n.tx += f[8].parse::<u64>().unwrap_or(0);
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::testutil::*;

    #[test]
    fn sums_everything_but_loopback() {
        assert_eq!(read_net(&fixture("sysroot-desktop")), NetCounters { rx: 1980004210, tx: 80879676 });
        assert_eq!(read_net(&fixture("sysroot-minimal")), NetCounters::default());
        assert_eq!(read_net(tempfile::tempdir().unwrap().path()), NetCounters::default());
    }
}
