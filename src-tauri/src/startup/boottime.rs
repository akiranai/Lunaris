//! What the start costs in time: `systemd-analyze` (the total and its stages)
//! and `systemd-analyze blame` (what each unit took). Text in, numbers out.

use serde::Serialize;
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BootTime {
    pub total_ms: u64,
    pub firmware_ms: Option<u64>,
    pub loader_ms: Option<u64>,
    pub kernel_ms: Option<u64>,
    /// The early stage before the system proper (the initrd): where a disk-password screen waits.
    pub early_ms: Option<u64>,
    pub userspace_ms: Option<u64>,
    pub password_wait_likely: bool,
}

/// An early stage longer than this is almost certainly somebody typing a password.
const PASSWORD_WAIT_MS: u64 = 30_000;

/// One word of a duration: `1min`, `55.697s`, `425ms`, `12us`, `2h`.
fn word_ms(w: &str) -> Option<f64> {
    let cut = w.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
    let (num, unit) = w.split_at(cut);
    let n: f64 = num.parse().ok()?;
    let per_ms = match unit {
        "us" | "µs" => 0.001,
        "ms" => 1.0,
        "s" => 1000.0,
        "min" => 60_000.0,
        "h" => 3_600_000.0,
        "d" => 86_400_000.0,
        "w" => 604_800_000.0,
        "month" => 2_629_800_000.0,
        "y" => 31_557_600_000.0,
        _ => return None,
    };
    n.is_finite().then_some(n * per_ms)
}

/// "1min 55.6s" to milliseconds; every word must be a duration word.
fn duration_ms(text: &str) -> Option<u64> {
    let mut total = 0.0;
    let mut any = false;
    for w in text.split_whitespace() {
        total += word_ms(w)?;
        any = true;
    }
    (any && total < 1e13).then(|| total.round() as u64)
}

/// The first "Startup finished in …" line. Every stage is optional.
pub fn parse_analyze(text: &str) -> Option<BootTime> {
    let line = text.lines().find_map(|l| l.trim().strip_prefix("Startup finished in "))?;
    let (stages, total) = match line.split_once('=') {
        Some((s, t)) => (s, duration_ms(t)),
        None => (line, None),
    };
    let mut b = BootTime::default();
    let mut sum = 0u64;
    let mut seen = false;
    for part in stages.split('+') {
        let part = part.trim();
        let Some((dur, rest)) = part.split_once('(') else { continue };
        let Some(label) = rest.strip_suffix(')') else { continue };
        let Some(ms) = duration_ms(dur) else { continue };
        let slot = match label.trim() {
            "firmware" => &mut b.firmware_ms,
            "loader" => &mut b.loader_ms,
            "kernel" => &mut b.kernel_ms,
            "initrd" => &mut b.early_ms,
            "userspace" => &mut b.userspace_ms,
            _ => continue,
        };
        *slot = Some(ms);
        sum = sum.saturating_add(ms);
        seen = true;
    }
    b.total_ms = total.or(seen.then_some(sum))?;
    b.password_wait_likely = b.early_ms.is_some_and(|e| e > PASSWORD_WAIT_MS);
    Some(b)
}

/// `systemd-analyze blame`: the time each unit took. A line is a duration (one
/// or more words) followed by the unit's name; anything else is skipped.
pub fn parse_blame(text: &str) -> HashMap<String, u64> {
    let mut out = HashMap::new();
    for l in text.lines() {
        let words: Vec<&str> = l.split_whitespace().collect();
        let Some((name, dur)) = words.split_last() else { continue };
        if dur.is_empty() || !name.contains('.') {
            continue;
        }
        if let Some(ms) = duration_ms(&dur.join(" ")) {
            out.insert((*name).to_string(), ms);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: &str = include_str!("../../tests/fixtures/startup/analyze-long.txt");
    const SHORT: &str = include_str!("../../tests/fixtures/startup/analyze-short.txt");
    const NO_FW: &str = include_str!("../../tests/fixtures/startup/analyze-no-firmware.txt");

    #[test]
    fn the_long_early_stage_is_called_a_password_wait() {
        let b = parse_analyze(LONG).unwrap();
        assert_eq!(b.total_ms, 137_500);
        assert_eq!(b.firmware_ms, Some(8_700));
        assert_eq!(b.loader_ms, Some(5_400));
        assert_eq!(b.kernel_ms, Some(1_700));
        assert_eq!(b.early_ms, Some(115_600));
        assert_eq!(b.userspace_ms, Some(5_900));
        assert!(b.password_wait_likely);
    }

    #[test]
    fn a_short_early_stage_is_no_password_wait() {
        let b = parse_analyze(SHORT).unwrap();
        assert_eq!((b.total_ms, b.early_ms), (15_200, Some(2_500)));
        assert!(!b.password_wait_likely);
    }

    #[test]
    fn every_stage_is_optional() {
        let b = parse_analyze(NO_FW).unwrap();
        assert_eq!((b.total_ms, b.firmware_ms, b.loader_ms, b.early_ms), (6_000, None, None, None));
        assert_eq!((b.kernel_ms, b.userspace_ms), (Some(1_200), Some(4_800)));
        assert!(!b.password_wait_likely);
    }

    #[test]
    fn no_total_falls_back_to_the_sum_and_junk_is_none() {
        let b = parse_analyze("Startup finished in 1.0s (kernel) + 2.0s (userspace)").unwrap();
        assert_eq!(b.total_ms, 3_000);
        assert_eq!(parse_analyze(""), None);
        assert_eq!(parse_analyze("Failed to connect to bus"), None);
        assert_eq!(parse_analyze("Startup finished in soon (kernel) = later"), None);
        assert_eq!(parse_analyze("Startup finished in 1.0s (mystery)"), None);
    }

    #[test]
    fn durations_with_many_words_and_small_units() {
        assert_eq!(duration_ms("1min 55.697s"), Some(115_697));
        assert_eq!(duration_ms("2h 3min 4s"), Some(7_384_000));
        assert_eq!(duration_ms("425ms"), Some(425));
        assert_eq!(duration_ms("12us"), Some(0));
        assert_eq!(duration_ms("5 parsecs"), None);
        assert_eq!(duration_ms(""), None);
    }

    #[test]
    fn blame_lines_become_milliseconds_by_unit_name() {
        let m = parse_blame(include_str!("../../tests/fixtures/startup/blame-user.txt"));
        assert_eq!(m["example-updater.service"], 3_729);
        assert_eq!(m["portal-example.service"], 425);
        assert_eq!(m["example-runner@a1.service"], 98);
        let sys = parse_blame(include_str!("../../tests/fixtures/startup/blame-system.txt"));
        assert_eq!(sys["dev-sda.device"], 116_067);
        assert_eq!(sys["example-daemon.timer"], 120);
        assert!(parse_blame("garbage line\n\n  \nnot a duration x.service\n").is_empty());
    }
}
