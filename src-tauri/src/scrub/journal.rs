//! Asks the system's log for the kernel's lines about checks. Only reads; no password. `_TRANSPORT=kernel` and not `-k`,
//! which would leave out what was written before the last restart.

use super::lines::{self, Rec};
use super::run::Run;
use crate::runner::{capped_output, RunOpts, Runner, DEFAULT_MAX_OUTPUT};
use serde::Serialize;
use std::time::Duration;

const RAN: &str = "scrub: (started|finished|not finished) on devid";
const ALL: &str = "BTRFS|callbacks suppressed";
const MOUNTED: &str = "first mount of filesystem";
const LIMIT: Duration = Duration::from_secs(20);

/// Why the log said nothing at all. Then no check is known, which is not the same as that there was none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trouble {
    /// There is no `journalctl`: this system keeps its log another way.
    NoTool,
    /// This user may not read the system's part of the log.
    NotAllowed,
    /// It did not answer this time.
    Failed,
}

/// `pattern`: "" for every line.
fn ask(runner: &dyn Runner, words: &[String], pattern: &str) -> Result<(Vec<Rec>, bool), Trouble> {
    let base: Vec<String> = ["journalctl", "--no-pager", "-o", "json", "--output-fields=MESSAGE,_BOOT_ID", "_TRANSPORT=kernel"].iter().map(|s| s.to_string()).chain(words.iter().cloned()).collect();
    let run = |argv: &[String]| {
        let opts = RunOpts { stdin: &[], cwd: None, env: &[("LC_ALL", "C")], clear_env: false, timeout: LIMIT, cancel: None, max_output: DEFAULT_MAX_OUTPUT };
        runner.run_with(argv, &opts).map(|o| (o, false)).or_else(|e| capped_output(e).map(|o| (o, true))).map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { Trouble::NoTool } else { Trouble::Failed })
    };
    let with: Vec<String> = base.iter().cloned().chain(["--case-sensitive=yes".to_string(), format!("--grep={pattern}")]).collect();
    let (mut out, mut cut) = run(if pattern.is_empty() { &base } else { &with })?;
    // A `journalctl` that was built without patterns: all of the kernel's lines, then.
    if out.status != 0 && String::from_utf8_lossy(&out.stderr).contains("pattern matching") {
        (out, cut) = run(&base)?;
    }
    if crate::logs::is_permission_problem(&out.stderr) {
        return Err(Trouble::NotAllowed);
    }
    let recs = lines::records(&out.stdout);
    // With a pattern, "nothing found" is status 1 and no word about it.
    let err = String::from_utf8_lossy(&out.stderr);
    if recs.is_empty() && (err.contains("No journal files") || err.contains("Failed to ")) {
        return Err(Trouble::Failed);
    }
    Ok((recs, cut))
}

/// Where in the log its newest line is: to read on from there the next time.
pub fn newest(runner: &dyn Runner) -> Option<String> {
    ask(runner, &["-n".into(), "1".into()], "").ok()?.0.pop().map(|r| r.cursor).filter(|c| !c.is_empty())
}

/// Every beginning and end of a check from that place in the log on. Without one, or when the log does not know it any
/// more: since that moment.
pub fn ran(runner: &dyn Runner, from: Option<&str>, since: i64) -> Result<Vec<Rec>, Trouble> {
    let whole = || ask(runner, &[format!("--since=@{}", since.max(0))], RAN);
    let got = match from {
        Some(c) => ask(runner, &[format!("--cursor={c}")], RAN).or_else(|e| if e == Trouble::Failed { whole() } else { Err(e) }),
        None => whole(),
    };
    got.map(|r| r.0)
}

/// What the file systems wrote during a check, by its place in the log and by how long the PC had been on (the clock may
/// have been set in between); `true` when there was more than is read.
pub fn during(runner: &dyn Runner, run: &Run) -> Result<(Vec<Rec>, bool), Trouble> {
    let to = if run.open() { u64::MAX } else { run.ended().1 };
    let (mut recs, cut) = ask(runner, &[format!("--cursor={}", run.cursor), format!("_BOOT_ID={}", run.boot)], ALL)?;
    let cut = cut && recs.last().is_none_or(|r| r.up_us <= to);
    recs.retain(|r| r.boot == run.boot && (run.began_us..=to).contains(&r.up_us));
    Ok((recs, cut))
}

/// What was mounted from which device in that session.
#[derive(Clone, Debug, PartialEq)]
pub struct Mounted {
    pub up_us: u64,
    pub dev: String,
    pub uuid: String,
}

/// Every Btrfs file system that was mounted in that session. Empty when the kernel does not write it.
pub fn mounts(runner: &dyn Runner, boot: &str) -> Result<Vec<Mounted>, Trouble> {
    let (recs, _) = ask(runner, &[format!("_BOOT_ID={boot}")], MOUNTED)?;
    Ok(recs.iter().filter_map(|r| lines::mounted(&r.msg).map(|(d, u)| Mounted { up_us: r.up_us, dev: d.into(), uuid: u.into() })).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    const ASK: [&str; 6] = ["journalctl", "--no-pager", "-o", "json", "--output-fields=MESSAGE,_BOOT_ID", "_TRANSPORT=kernel"];

    fn line(t: i64, up: u64, msg: &str) -> String {
        format!("{}\n", serde_json::json!({ "__REALTIME_TIMESTAMP": (t * 1_000_000).to_string(), "__MONOTONIC_TIMESTAMP": up.to_string(), "_BOOT_ID": "b", "MESSAGE": msg }))
    }

    #[test]
    fn no_line_no_right_and_no_tool_are_three_things() {
        let said = |status, out: &str, err: &str| ran(&FakeRunner::new().reply(&ASK, status, out.as_bytes(), err.as_bytes()), None, 5);
        assert_eq!(said(1, "", ""), Ok(vec![]), "status 1 without a word: nothing matched");
        assert_eq!(said(0, &line(9, 1, "hello"), "").unwrap().len(), 1);
        let hint = "Hint: You are currently not seeing messages from other users and the system.\n";
        assert_eq!(said(1, "", hint), Err(Trouble::NotAllowed));
        assert_eq!(said(1, "", "No journal files were opened due to insufficient permissions.\n"), Err(Trouble::NotAllowed));
        assert_eq!(said(0, "", "No journal files were found.\n"), Err(Trouble::Failed));
        assert_eq!(ran(&FakeRunner::new(), None, 5), Err(Trouble::NoTool));
        assert_eq!(ran(&FakeRunner::new().hang(&["nothing"]), None, -5).map(|_| ()), Err(Trouble::NoTool));
    }

    #[test]
    fn a_tool_without_patterns_is_asked_again_for_everything() {
        let all: Vec<&str> = ASK.iter().copied().chain(["--since=@5"]).collect();
        let grep: Vec<&str> = all.iter().copied().chain(["--case-sensitive=yes"]).collect();
        let r = FakeRunner::new().reply(&grep, 1, b"", b"Compiled without pattern matching support\n").reply(&all, 0, line(9, 1, "BTRFS info (device dm-0): scrub: started on devid 1").as_bytes(), b"");
        assert_eq!(ran(&r, None, 5).unwrap().len(), 1);
        assert_eq!(r.calls().len(), 2);
    }

    #[test]
    fn a_checks_lines_are_cut_out_by_how_long_the_pc_was_on() {
        let text = [line(100, 10, "BTRFS a"), line(50, 20, "BTRFS b, the clock was set back"), line(101, 30, "BTRFS c"), line(102, 40, "BTRFS d")].concat();
        let r = FakeRunner::new().reply(&ASK, 0, text.as_bytes(), b"");
        let run = |ended| Run { cursor: "s=1".into(), dev: "dm-0".into(), boot: "b".into(), began: 100, began_us: 20, drives: [(1, ended)].into() };
        let (recs, cut) = during(&r, &run(Some((101, 30, 0)))).unwrap();
        assert_eq!((recs.len(), cut), (2, false));
        assert_eq!(during(&r, &run(None)).unwrap().0.len(), 3, "it runs: up to now");
        let argv = &r.calls()[0];
        assert!(argv.contains(&"_BOOT_ID=b".to_string()) && argv.contains(&"--cursor=s=1".to_string()), "{argv:?}");
        assert!(!argv.iter().any(|a| a == "-k" || a.starts_with("--since") || a.starts_with("--until")), "-k would leave out the sessions before this one, and the clock may have been wrong");
    }

    #[test]
    fn a_place_in_the_log_that_cannot_be_read_is_not_taken_for_nothing_found() {
        let all: Vec<&str> = ASK.iter().copied().chain(["--since=@5"]).collect();
        let r = FakeRunner::new().reply(&all, 0, line(9, 1, "BTRFS info (device dm-0): scrub: started on devid 1").as_bytes(), b"").reply(&ASK, 1, b"", b"Failed to seek to cursor: Invalid argument\n");
        assert_eq!(ran(&r, Some("x"), 5).unwrap().len(), 1, "asked again by the time");
        assert_eq!(newest(&r), None);
        let r = FakeRunner::new().reply(&ASK, 0, format!("{}\n", serde_json::json!({ "__REALTIME_TIMESTAMP": "1", "__MONOTONIC_TIMESTAMP": "1", "_BOOT_ID": "b", "MESSAGE": "hello", "__CURSOR": "s=9" })).as_bytes(), b"");
        assert_eq!(newest(&r).as_deref(), Some("s=9"));
        assert!(!r.calls()[0].iter().any(|a| a.starts_with("--grep")), "whatever the newest line says");
    }

    #[test]
    fn a_device_is_known_by_what_was_mounted_in_that_session() {
        let text = line(1, 1, "BTRFS info (device dm-0): first mount of filesystem 0f0e0d0c-1111-2222-3333-444455556666");
        let r = FakeRunner::new().reply(&ASK, 0, text.as_bytes(), b"");
        assert_eq!(mounts(&r, "b").unwrap(), vec![Mounted { up_us: 1, dev: "dm-0".into(), uuid: "0f0e0d0c-1111-2222-3333-444455556666".into() }]);
    }
}
