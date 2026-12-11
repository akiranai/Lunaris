//! Processor load, model name and clock speed.

use super::read_u64;
use std::fs;
use std::path::Path;

/// Jiffy counters from `/proc/stat`: `(idle, total)` for the whole processor
/// and for every thread, in the order the kernel lists them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CpuTimes {
    all: (u64, u64),
    threads: Vec<(u64, u64)>,
}

impl CpuTimes {
    pub fn thread_count(&self) -> usize {
        self.threads.len()
    }
}

fn parse_line(line: &str) -> Option<(u64, u64)> {
    let v: Vec<u64> = line.split_whitespace().skip(1).take(8).map(|x| x.parse().unwrap_or(0)).collect();
    if v.len() < 4 {
        return None;
    }
    let idle = v[3] + v.get(4).copied().unwrap_or(0); // idle + iowait
    Some((idle, v.iter().sum()))
}

pub fn read_cpu_times(root: &Path) -> CpuTimes {
    let text = fs::read_to_string(root.join("proc/stat")).unwrap_or_default();
    let mut out = CpuTimes::default();
    for line in text.lines() {
        let Some(tag) = line.split_whitespace().next() else { continue };
        if tag == "cpu" {
            out.all = parse_line(line).unwrap_or_default();
        } else if tag.starts_with("cpu") && tag[3..].bytes().all(|b| b.is_ascii_digit()) {
            out.threads.push(parse_line(line).unwrap_or_default());
        }
    }
    out
}

fn pct(prev: (u64, u64), now: (u64, u64)) -> f32 {
    let total = now.1.saturating_sub(prev.1);
    if total == 0 {
        return 0.0;
    }
    let idle = now.0.saturating_sub(prev.0).min(total);
    (100.0 * (total - idle) as f64 / total as f64) as f32
}

/// Busy percentage between two snapshots: overall, then one per thread.
pub fn load_pct(prev: &CpuTimes, now: &CpuTimes) -> (f32, Vec<f32>) {
    let per = prev.threads.iter().zip(&now.threads).map(|(a, b)| pct(*a, *b)).collect();
    (pct(prev.all, now.all), per)
}

pub fn cpu_model(root: &Path) -> String {
    fs::read_to_string(root.join("proc/cpuinfo"))
        .ok()
        .and_then(|t| {
            t.lines()
                .find(|l| l.starts_with("model name"))
                .and_then(|l| l.split_once(':'))
                .map(|(_, v)| v.trim().to_string())
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown processor".to_string())
}

/// Mean current clock over all threads, in MHz.
pub fn cpu_freq_mhz(root: &Path) -> Option<f32> {
    let dir = root.join("sys/devices/system/cpu");
    let khz: Vec<u64> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.strip_prefix("cpu").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        })
        .filter_map(|e| read_u64(&e.path().join("cpufreq/scaling_cur_freq")))
        .collect();
    if khz.is_empty() {
        return None;
    }
    Some((khz.iter().sum::<u64>() as f64 / khz.len() as f64 / 1000.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::testutil::*;

    #[test]
    fn model_from_cpuinfo() {
        assert_eq!(cpu_model(&fixture("sysroot-desktop")), "AMD Ryzen 7 7800X3D 8-Core Processor");
        assert_eq!(cpu_model(&fixture("sysroot-minimal")), "Minimal Test CPU");
        assert_eq!(cpu_model(tempfile::tempdir().unwrap().path()), "Unknown processor");
    }

    #[test]
    fn freq_is_mean_in_mhz() {
        // 5235190, 5245624, 5251133, 5235485 kHz
        let f = cpu_freq_mhz(&fixture("sysroot-desktop")).unwrap();
        assert!((f - 5241.858).abs() < 0.01, "{f}");
        assert_eq!(cpu_freq_mhz(&fixture("sysroot-minimal")), None);
    }

    #[test]
    fn reads_one_entry_per_thread() {
        let t = read_cpu_times(&fixture("sysroot-desktop"));
        assert_eq!(t.threads.len(), 4);
        // idle = 19911759 + 18921, total = sum of the first eight counters
        assert_eq!(t.all, (19930680, 2579020 + 9439 + 114550 + 19911759 + 18921 + 69886 + 15269));
        assert_eq!(read_cpu_times(tempfile::tempdir().unwrap().path()), CpuTimes::default());
    }

    #[test]
    fn load_pct_between_two_snapshots() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "proc/stat", "cpu  100 0 100 700 100 0 0 0\ncpu0 50 0 50 300 0 0 0 0\ncpu1 50 0 50 400 100 0 0 0\n");
        let a = read_cpu_times(dir.path());
        // cpu0: +60 busy +40 idle; cpu1: +0 busy +100 idle (iowait counts as idle)
        put(dir.path(), "proc/stat", "cpu  160 0 100 800 140 0 0 0\ncpu0 110 0 50 340 0 0 0 0\ncpu1 50 0 50 400 200 0 0 0\n");
        let b = read_cpu_times(dir.path());
        let (all, per) = load_pct(&a, &b);
        assert_eq!(per, vec![60.0, 0.0]);
        assert_eq!(all, 30.0); // 60 busy of 200 ticks
        // identical snapshots: no elapsed time, no load
        assert_eq!(load_pct(&a, &a), (0.0, vec![0.0, 0.0]));
    }
}
