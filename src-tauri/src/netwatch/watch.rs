//! The running tally behind the Network page: bytes per program since the page was opened.

use super::parse::{parse_ss, Conn};
use crate::procs::Names;
use crate::runner::Runner;
use serde::Serialize;
use std::collections::hash_map::{DefaultHasher, Entry};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Mutex;

pub const OTHER: &str = "Other programs (not yours)";
const MAX_ROWS: usize = 100;
const MAX_REMOTES: usize = 40;
pub const NO_SS: &str = "Lunaris could not find the tool it uses to list connections (ss), so this page cannot show programs.";
pub const SS_FAILED: &str = "The system could not list the connections just now. Lunaris will try again.";
const SS: &str = "/usr/bin/ss";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProgramRow {
    pub name: String,
    /// True for the row that gathers connections ss gives no program name.
    pub other: bool,
    pub received: u64,
    pub sent: u64,
    pub connections: u32,
    /// Where its connections go right now (address and port). Live only: dropped with the next answer.
    pub remotes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct View {
    pub available: bool,
    pub note: Option<String>,
    /// When counting began (seconds since 1970).
    pub since_s: i64,
    pub rows: Vec<ProgramRow>,
}

#[derive(Default)]
struct State {
    /// Per connection (a hash of its two ends, so no address is kept): the counters at the last look.
    last: HashMap<u64, (u64, u64)>,
    totals: HashMap<String, (u64, u64)>,
    since_s: i64,
    started: bool,
    /// The names of the processes that hold connections, looked up once (with the start time, as an id is used again).
    names: HashMap<u32, (u64, String)>,
}

#[derive(Default)]
pub struct Watch {
    inner: Mutex<State>,
}

fn key(c: &Conn) -> u64 {
    let mut h = DefaultHasher::new();
    c.local.hash(&mut h);
    c.remote.hash(&mut h);
    h.finish()
}

impl Watch {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Forgets everything (the page was closed).
    pub fn close(&self) {
        *self.state() = State::default();
    }

    /// Looks at the connections now. `reset` (the page just opened) starts a new count at zero.
    pub fn poll(&self, runner: &dyn Runner, names: &Names, proc_root: &Path, reset: bool, now_s: i64) -> View {
        let argv = vec![SS.to_string(), "-Htinp".to_string()];
        let out = match runner.run(&argv) {
            Ok(o) if o.status == 0 => o,
            Ok(_) => return self.unavailable(SS_FAILED, true, now_s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return self.unavailable(NO_SS, false, now_s),
            Err(_) => return self.unavailable(SS_FAILED, true, now_s),
        };
        let mut conns = parse_ss(&String::from_utf8_lossy(&out.stdout));
        self.name_programs(&mut conns, names, proc_root);
        self.update(&conns, reset, now_s)
    }

    /// Calls every program what the other lists call it, so the parts of one app are one row here too. The processes
    /// are only looked at when one holds a connection that was not there before. A name stays as it is while the
    /// process runs: what was counted under it would otherwise be split over two rows.
    fn name_programs(&self, conns: &mut [Conn], names: &Names, proc_root: &Path) {
        let mut known = std::mem::take(&mut self.state().names);
        let mut kept: HashMap<u32, (u64, String)> = HashMap::new();
        let mut snap = None;
        for c in conns.iter_mut().filter(|c| !c.is_loopback()) {
            let Some(pid) = c.pid else { continue };
            if let Entry::Vacant(e) = kept.entry(pid) {
                let Some(start) = crate::procs::start_of(proc_root, pid) else { continue };
                let old = known.remove(&pid).filter(|k| k.0 == start).map(|k| k.1);
                let Some(name) = old.or_else(|| names.of(snap.get_or_insert_with(|| names.snapshot(proc_root)), pid)) else { continue };
                e.insert((start, name));
            }
            c.program = kept.get(&pid).map(|k| k.1.clone());
        }
        self.state().names = kept;
    }

    fn unavailable(&self, note: &str, available: bool, now_s: i64) -> View {
        let since = self.state().since_s;
        View { available, note: Some(note.to_string()), since_s: if since == 0 { now_s } else { since }, rows: Vec::new() }
    }

    /// Adds what the connections moved since the last look. The first look after a reset only sets the baseline.
    pub fn update(&self, conns: &[Conn], reset: bool, now_s: i64) -> View {
        let mut g = self.state();
        if reset || !g.started {
            *g = State { since_s: now_s, names: std::mem::take(&mut g.names), ..State::default() };
        }
        let baseline = !g.started;
        g.started = true;
        let mut seen: HashSet<u64> = HashSet::new();
        let mut live: HashMap<String, (u32, Vec<String>)> = HashMap::new();
        for c in conns.iter().filter(|c| !c.is_loopback()) {
            let k = key(c);
            seen.insert(k);
            let name = c.program.clone().unwrap_or_else(|| OTHER.to_string());
            let now = (c.sent, c.received);
            let (ds, dr) = match g.last.get(&k) {
                // A counter that went down means the connection is a new one on the same ends: count it whole.
                Some(&(s, r)) => (if now.0 >= s { now.0 - s } else { now.0 }, if now.1 >= r { now.1 - r } else { now.1 }),
                None if baseline => (0, 0),
                None => now,
            };
            g.last.insert(k, now);
            let t = g.totals.entry(name.clone()).or_default();
            t.0 = t.0.saturating_add(ds);
            t.1 = t.1.saturating_add(dr);
            let l = live.entry(name).or_default();
            l.0 += 1;
            if l.1.len() < MAX_REMOTES {
                l.1.push(c.remote.clone());
            }
        }
        // A connection that closed stays counted in the totals; only its marker goes.
        g.last.retain(|k, _| seen.contains(k));
        let mut rows: Vec<ProgramRow> = g
            .totals
            .iter()
            .map(|(n, &(sent, received))| (n, sent, received))
            .filter_map(|(n, sent, received)| {
                let l = live.get(n);
                (sent + received > 0 || l.is_some()).then(|| ProgramRow { name: n.clone(), other: n == OTHER, received, sent, connections: l.map_or(0, |x| x.0), remotes: l.map(|x| x.1.clone()).unwrap_or_default() })
            })
            .collect();
        for (n, l) in &live {
            if !g.totals.contains_key(n) {
                rows.push(ProgramRow { name: n.clone(), other: n == OTHER, received: 0, sent: 0, connections: l.0, remotes: l.1.clone() });
            }
        }
        rows.sort_by(|a, b| (b.received + b.sent).cmp(&(a.received + a.sent)).then_with(|| a.name.cmp(&b.name)));
        rows.truncate(MAX_ROWS);
        View { available: true, note: None, since_s: g.since_s, rows }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    fn c(prog: Option<&str>, local: &str, remote: &str, sent: u64, received: u64) -> Conn {
        Conn { program: prog.map(String::from), pid: None, local: local.into(), remote: remote.into(), sent, received }
    }

    fn row<'a>(v: &'a View, name: &str) -> &'a ProgramRow {
        v.rows.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no row {name}"))
    }

    #[test]
    fn the_first_look_is_the_baseline_and_later_looks_add_the_difference() {
        let w = Watch::default();
        let v = w.update(&[c(Some("a"), "192.0.2.1:1", "198.51.100.1:443", 1000, 5000)], true, 100);
        assert_eq!((row(&v, "a").sent, row(&v, "a").received, row(&v, "a").connections), (0, 0, 1));
        let v = w.update(&[c(Some("a"), "192.0.2.1:1", "198.51.100.1:443", 1500, 9000)], false, 105);
        assert_eq!((row(&v, "a").sent, row(&v, "a").received), (500, 4000));
        assert_eq!(v.since_s, 100);
    }

    #[test]
    fn a_connection_that_closes_keeps_its_bytes_and_one_that_opens_counts_whole() {
        let w = Watch::default();
        w.update(&[c(Some("a"), "192.0.2.1:1", "198.51.100.1:443", 10, 10)], true, 1);
        w.update(&[c(Some("a"), "192.0.2.1:1", "198.51.100.1:443", 110, 210)], false, 6);
        let v = w.update(&[c(Some("a"), "192.0.2.1:2", "198.51.100.2:443", 30, 40)], false, 11);
        assert_eq!((row(&v, "a").sent, row(&v, "a").received, row(&v, "a").connections), (130, 240, 1));
        let v = w.update(&[], false, 16);
        assert_eq!((row(&v, "a").sent, row(&v, "a").received, row(&v, "a").connections), (130, 240, 0));
    }

    #[test]
    fn a_counter_that_goes_down_is_counted_from_zero_again() {
        let w = Watch::default();
        w.update(&[c(Some("a"), "192.0.2.1:1", "198.51.100.1:443", 500, 500)], true, 1);
        let v = w.update(&[c(Some("a"), "192.0.2.1:1", "198.51.100.1:443", 20, 30)], false, 6);
        assert_eq!((row(&v, "a").sent, row(&v, "a").received), (20, 30));
    }

    #[test]
    fn programs_without_a_name_share_one_row_and_loopback_is_left_out() {
        let w = Watch::default();
        w.update(&[], true, 1);
        let v = w.update(
            &[c(None, "192.0.2.1:1", "198.51.100.1:1", 5, 6), c(None, "192.0.2.1:2", "198.51.100.1:2", 7, 8), c(Some("x"), "127.0.0.1:1", "127.0.0.1:2", 99, 99)],
            false,
            6,
        );
        assert_eq!(v.rows.len(), 1);
        let o = row(&v, OTHER);
        assert!(o.other);
        assert_eq!((o.sent, o.received, o.connections), (12, 14, 2));
    }

    #[test]
    fn rows_are_sorted_by_total_and_remotes_are_only_the_live_ones() {
        let w = Watch::default();
        w.update(&[c(Some("small"), "192.0.2.1:1", "198.51.100.1:1", 0, 0), c(Some("big"), "192.0.2.1:2", "198.51.100.2:2", 0, 0)], true, 1);
        let v = w.update(&[c(Some("small"), "192.0.2.1:1", "198.51.100.1:1", 1, 1), c(Some("big"), "192.0.2.1:2", "198.51.100.2:2", 100, 100)], false, 6);
        assert_eq!(v.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["big", "small"]);
        assert_eq!(row(&v, "big").remotes, ["198.51.100.2:2"]);
        let v = w.update(&[], false, 11);
        assert!(v.rows.iter().all(|r| r.remotes.is_empty()));
    }

    #[test]
    fn a_reset_starts_a_new_count_and_close_forgets_everything() {
        let w = Watch::default();
        let k = c(Some("a"), "192.0.2.1:1", "198.51.100.1:1", 10, 10);
        w.update(std::slice::from_ref(&k), true, 1);
        w.update(&[c(Some("a"), "192.0.2.1:1", "198.51.100.1:1", 60, 60)], false, 6);
        let v = w.update(&[c(Some("a"), "192.0.2.1:1", "198.51.100.1:1", 70, 70)], true, 50);
        assert_eq!((row(&v, "a").sent, v.since_s), (0, 50));
        w.close();
        assert!(w.state().last.is_empty() && w.state().totals.is_empty());
    }

    #[test]
    fn no_address_is_kept_between_looks() {
        let w = Watch::default();
        w.update(&[c(Some("a"), "192.0.2.1:1", "198.51.100.1:1", 1, 1)], true, 1);
        let g = w.state();
        assert_eq!(g.last.len(), 1);
        assert!(g.totals.keys().all(|n| !n.contains("198.51")));
    }

    #[test]
    fn programs_have_the_names_of_the_other_lists_and_their_parts_are_one_row() {
        let t = crate::procs::trees::Tree::load("steam-launcher");
        let ss = |held: &[(u32, &str)]| held.iter().enumerate().map(|(i, (pid, comm))| format!("ESTAB 0 0 192.0.2.1:{i} 198.51.100.1:443 users:((\"{comm}\",pid={pid},fd=1))\n\t cubic bytes_sent:10 bytes_received:20\n")).collect::<String>();
        let (w, names) = (Watch::default(), Names::default());
        let poll = |held: &[(u32, &str)], reset| w.poll(&FakeRunner::new().reply(&["/usr/bin/ss"], 0, ss(held).as_bytes(), b""), &names, t.path(), reset, 1);
        let called = |v: &View| v.rows.iter().map(|r| (r.name.clone(), r.connections)).collect::<Vec<_>>();
        let v = poll(&[(5033, "CrBrowserMain"), (5034, "Agent.exe"), (5010, "steam"), (5040, "Quest.exe")], true);
        assert_eq!(called(&v), [("Battle.net".into(), 2), ("Quest".into(), 1), ("Steam".into(), 1)]);
        // Known processes cost no second look, and a gone one keeps the name `ss` gave.
        let reads = names.slow_reads();
        let v = poll(&[(5033, "CrBrowserMain"), (5010, "steam"), (9999, "gone")], false);
        assert_eq!(names.slow_reads(), reads);
        assert!(called(&v).contains(&("gone".into(), 1)), "{:?}", called(&v));
    }

    #[test]
    fn it_runs_ss_with_a_fixed_command_and_says_so_when_ss_is_missing_or_fails() {
        let text = b"ESTAB 0 0 192.0.2.1:1 198.51.100.1:443 users:((\"a\",pid=1,fd=1))\n\t cubic bytes_sent:5 bytes_received:6\n";
        let r = FakeRunner::new().reply(&["/usr/bin/ss"], 0, text, b"");
        let w = Watch::default();
        let (n, p) = (Names::default(), Path::new("/nonexistent"));
        let v = w.poll(&r, &n, p, true, 10);
        assert!(v.available && v.rows.len() == 1);
        assert_eq!(r.calls(), vec![vec!["/usr/bin/ss".to_string(), "-Htinp".to_string()]]);
        let none = w.poll(&FakeRunner::new(), &n, p, false, 11);
        assert!(!none.available);
        assert_eq!(none.note.as_deref(), Some(NO_SS));
        let bad = w.poll(&FakeRunner::new().reply(&["/usr/bin/ss"], 1, b"", b"boom"), &n, p, false, 12);
        assert!(bad.available);
        assert_eq!(bad.note.as_deref(), Some(SS_FAILED));
    }
}
