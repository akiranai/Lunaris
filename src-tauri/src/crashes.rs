//! Program crashes, as recorded by systemd's `coredumpctl`.

use crate::config::State;
use crate::runner::Runner;
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Crash {
    /// "<time in microseconds>-<pid>": stable and unique.
    pub id: String,
    pub time_s: i64,
    /// Program path as recorded (may be empty when unknown).
    pub exe: String,
    /// Signal name, e.g. "SIGSEGV".
    pub signal: String,
}

impl Crash {
    /// Just the program's file name, for display.
    pub fn program(&self) -> &str {
        let n = self.exe.rsplit('/').next().unwrap_or("");
        if n.is_empty() {
            "a program"
        } else {
            n
        }
    }
}

#[derive(Deserialize)]
struct Row {
    time: i64,
    pid: i64,
    sig: Option<i64>,
    exe: Option<String>,
}

pub(crate) fn signal_name(n: i64) -> String {
    match n {
        4 => "SIGILL".into(),
        6 => "SIGABRT".into(),
        7 => "SIGBUS".into(),
        8 => "SIGFPE".into(),
        11 => "SIGSEGV".into(),
        n => format!("signal {n}"),
    }
}

/// Every crash `coredumpctl` lists; empty when it is missing or fails.
pub fn list_crashes(runner: &dyn Runner) -> Vec<Crash> {
    list_crashes_checked(runner).unwrap_or_default()
}

/// The same, but `None` when `coredumpctl` is missing or fails. It also "fails" when it has no crash to list, and says so.
pub fn list_crashes_checked(runner: &dyn Runner) -> Option<Vec<Crash>> {
    let argv: Vec<String> = ["coredumpctl", "list", "--json=short", "--no-pager"].map(String::from).into();
    let out = runner.run_c_locale(&argv).ok()?;
    let Ok(rows) = serde_json::from_slice::<Vec<Row>>(&out.stdout) else { return String::from_utf8_lossy(&out.stderr).contains("No coredumps found").then(Vec::new) };
    let crash = |r: Row| Crash { id: format!("{}-{}", r.time, r.pid), time_s: r.time / 1_000_000, exe: r.exe.unwrap_or_default(), signal: r.sig.map(signal_name).unwrap_or_default() };
    Some(rows.into_iter().map(crash).collect())
}

/// Crashes after the install time that have not been announced yet.
pub fn new_crashes(all: &[Crash], state: &State) -> Vec<Crash> {
    all.iter().filter(|c| c.time_s > state.installed_at && !state.announced_crashes.contains(&c.id)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    const FIXTURE: &[u8] = include_bytes!("../tests/fixtures/coredumpctl-list.json");

    fn runner() -> FakeRunner {
        FakeRunner::new().reply(&["coredumpctl"], 0, FIXTURE, b"")
    }

    #[test]
    fn parses_coredumpctl_fixture() {
        let r = runner();
        let c = list_crashes(&r);
        assert_eq!(r.calls(), vec![vec!["coredumpctl", "list", "--json=short", "--no-pager"]]);
        assert_eq!(c.len(), 4);
        assert_eq!(c[0], Crash { id: "1796000000000000-1000".into(), time_s: 1_796_000_000, exe: "/usr/bin/example-daemon".into(), signal: "SIGABRT".into() });
        assert_eq!(c[2].signal, "SIGSEGV");
        assert_eq!(c[2].program(), "python3.14");
        assert_eq!(c[3].exe, "");
        assert_eq!(c[3].program(), "a program");
    }

    #[test]
    fn failure_or_garbage_is_empty() {
        assert!(list_crashes(&FakeRunner::new()).is_empty());
        assert!(list_crashes(&FakeRunner::new().reply(&["coredumpctl"], 1, b"not json", b"")).is_empty());
        // Only "there are none" is known to be none.
        assert_eq!(list_crashes_checked(&FakeRunner::new()), None);
        assert_eq!(list_crashes_checked(&FakeRunner::new().reply(&["coredumpctl"], 1, b"", b"Failed to open the journal")), None);
        assert_eq!(list_crashes_checked(&FakeRunner::new().reply(&["coredumpctl"], 1, b"", b"No coredumps found.\n")), Some(vec![]));
    }

    #[test]
    fn old_and_announced_crashes_filtered() {
        let all = list_crashes(&runner());
        let st = State { installed_at: 1_796_000_000 + 86_400, announced_crashes: vec![all[2].id.clone()], ..State::default() };
        // c[0] and c[1] are not after installed_at (c[1] equals it); c[2] announced.
        let n = new_crashes(&all, &st);
        assert_eq!(n.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["1796300000000000-1010"]);
    }
}
