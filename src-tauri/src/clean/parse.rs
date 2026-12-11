//! Readers for the dry-run output of the system tools. Anything that does not
//! match gives `None`, and the item is then shown with an unknown size.

use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DryRun {
    pub count: u64,
    pub saved: u64,
}

fn unit(u: &str) -> Option<u64> {
    Some(match u {
        "" | "B" => 1,
        "K" | "KiB" => 1 << 10,
        "M" | "MiB" => 1 << 20,
        "G" | "GiB" => 1 << 30,
        "T" | "TiB" => 1 << 40,
        "P" | "PiB" => 1 << 50,
        _ => return None,
    })
}

/// "12.5" and "KiB" to bytes (decimal comma accepted).
fn to_bytes(num: &str, u: &str) -> Option<u64> {
    let n: f64 = num.replace(',', ".").parse().ok()?;
    let m = unit(u)?;
    (n.is_finite() && n >= 0.0).then(|| (n * m as f64).round() as u64)
}

/// `paccache -d...`: "finished dry run: N candidates (disk space saved: X MiB)",
/// or "no candidate packages found for pruning".
pub fn dry_run(text: &str) -> Option<DryRun> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"finished dry run: (\d+) candidates? \(disk space saved: ([0-9][0-9.,]*) ?([A-Za-z]*)\)").unwrap());
    if let Some(c) = re.captures(text) {
        return Some(DryRun { count: c[1].parse().ok()?, saved: to_bytes(&c[2], &c[3])? });
    }
    text.contains("no candidate packages found for pruning").then_some(DryRun { count: 0, saved: 0 })
}

/// `pacman -Qi a b c`: package name to "Installed Size".
pub fn installed_sizes(text: &str) -> HashMap<String, u64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^([0-9][0-9.,]*) ?([A-Za-z]+)$").unwrap());
    let mut out = HashMap::new();
    for block in text.split("\n\n") {
        let (mut name, mut size) = (None, None);
        for line in block.lines() {
            let Some((k, v)) = line.split_once(" : ").or_else(|| line.split_once(':').map(|(k, v)| (k, v.trim_start()))) else { continue };
            match k.trim() {
                "Name" => name = Some(v.trim().to_string()),
                "Installed Size" => size = re.captures(v.trim()).and_then(|c| to_bytes(&c[1], &c[2])),
                _ => {}
            }
        }
        if let (Some(n), Some(s)) = (name, size) {
            out.insert(n, s);
        }
    }
    out
}

/// `journalctl --disk-usage`: "Archived and active journals take up 45.1M in the file system."
pub fn journal_usage(text: &str) -> Option<u64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"take up ([0-9][0-9.,]*) ?([A-Za-z]*) in the file system").unwrap());
    let c = re.captures(text)?;
    to_bytes(&c[1], &c[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx(name: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/pacman/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn dry_run_fixtures() {
        let a = dry_run(&fx("paccache-dk2.txt")).unwrap();
        assert_eq!((a.count, a.saved), (14, (312.57 * 1048576.0_f64).round() as u64));
        let b = dry_run(&fx("paccache-duk0.txt")).unwrap();
        assert_eq!(b.count, 3);
        assert_eq!(dry_run("==> no candidate packages found for pruning\n"), Some(DryRun { count: 0, saved: 0 }));
        assert_eq!(dry_run("==> finished dry run: 1 candidates (disk space saved: 0 B)"), Some(DryRun { count: 1, saved: 0 }));
    }

    #[test]
    fn dry_run_garbage_is_unknown() {
        assert_eq!(dry_run(""), None);
        assert_eq!(dry_run("==> finished dry run: many candidates (disk space saved: lots)"), None);
        assert_eq!(dry_run("==> finished dry run: 2 candidates (disk space saved: 5 parsecs)"), None);
    }

    #[test]
    fn installed_sizes_fixture() {
        let m = installed_sizes(&fx("qi.txt"));
        assert_eq!(m.len(), 4);
        assert_eq!(m["libfoo-extra"], (12.5 * 1048576.0) as u64);
        assert_eq!(m["zzz-old-tool"], 860160);
        assert_eq!(m["lib32-barlib"], (1.25 * 1073741824.0) as u64);
        assert_eq!(m["gtk2-compat"], 512);
    }

    #[test]
    fn journal_usage_reads_units() {
        assert_eq!(journal_usage("Archived and active journals take up 45.1M in the file system.\n"), Some((45.1 * 1048576.0_f64).round() as u64));
        assert_eq!(journal_usage("Archived and active journals take up 1.2G in the file system."), Some((1.2 * 1073741824.0_f64).round() as u64));
        assert_eq!(journal_usage("take up 0B in the file system"), Some(0));
        assert_eq!(journal_usage("nothing here"), None);
    }
}
