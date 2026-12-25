use super::run::tests::{one_file, Log};
use super::volumes::tests::{put, stats, tree, SALT, UUID};
use super::*;
use crate::runner::Output;
use lines::Rec;
use std::sync::atomic::{AtomicI64, Ordering};

const T: i64 = 1_798_118_503;
const DAY: i64 = 86_400;

/// A made-up PC: its log, its running programs, and a password window that does what the test says.
pub(crate) struct Pc {
    dir: tempfile::TempDir,
    log: Mutex<Vec<Rec>>,
    asked: Mutex<Vec<Vec<String>>>,
    /// What the password window and the tool behind it come to: status and error text.
    answer: Mutex<(i32, String)>,
    /// What the kernel writes when the tool was let in.
    then: Mutex<Vec<Rec>>,
    /// What `journalctl` says instead of an answer.
    mute: Mutex<Option<String>>,
    /// It does not answer when it is asked for this.
    no_answer_to: Mutex<Option<&'static str>>,
}

impl Pc {
    pub(crate) fn new() -> Arc<Pc> {
        let pc = Pc { dir: tempfile::tempdir().unwrap(), log: Default::default(), asked: Default::default(), answer: Default::default(), then: Default::default(), mute: Default::default(), no_answer_to: Default::default() };
        tree(pc.dir.path());
        for (f, text) in [("usr/bin/btrfs", ""), ("proc/1/comm", "systemd\n"), ("proc/sys/kernel/random/boot_id", "now\n")] {
            put(pc.dir.path(), f, text);
        }
        Arc::new(pc)
    }

    pub(crate) fn checks(self: &Arc<Pc>) -> Checks {
        self.with_gate(PromptGate::new())
    }

    fn with_gate(self: &Arc<Pc>, gate: PromptGate) -> Checks {
        let d = self.dir.path();
        let c = Checks::new(self.clone(), gate, Paths { home: "/home/maren".into(), ..Paths::under(&d.join("own")) }, SALT.into(), self.places(), d.into());
        // Its folders are not mounted here: "/" is the first in its list.
        Checks { hold: |at| if at == Path::new("/") { Ok((std::fs::File::open("/")?, 36)) } else { Err(std::io::ErrorKind::NotFound.into()) }, ..c }
    }

    pub(crate) fn says(&self, l: Log) {
        self.log.lock().unwrap().extend(l.0);
    }

    /// The folders the counters are read from.
    pub(crate) fn places(&self) -> Places {
        let d = self.dir.path();
        Places { btrfs: d.join("btrfs"), ext4: d.join("ext4"), block: d.join("block"), by_uuid: d.join("by-uuid"), mountinfo: d.join("mountinfo") }
    }

    /// One drive's five counters: failed writes, reads and flushes, damaged data, old data.
    pub(crate) fn counters(&self, id: u64, [wr, rd, flush, corrupt, gen]: [u64; 5]) {
        put(self.dir.path(), &format!("btrfs/{UUID}/devinfo/{id}/error_stats"), &format!("write_errs {wr}\nread_errs {rd}\nflush_errs {flush}\ncorruption_errs {corrupt}\ngeneration_errs {gen}\n"));
    }

    /// The file system is on a second drive as well.
    pub(crate) fn second_drive(&self) {
        for (f, text) in [("block/sdb/queue/x", ""), (&format!("btrfs/{UUID}/devices/sdb/x"), "")] {
            put(self.dir.path(), f, text);
        }
        self.counters(2, [0; 5]);
    }

    pub(crate) fn tool_runs(&self, yes: bool) {
        put(self.dir.path(), "proc/77/comm", if yes { "btrfs\n" } else { "other\n" });
        put(self.dir.path(), "proc/77/cmdline", "btrfs\0scrub\0start\0/\0");
    }

    fn restarted(&self) {
        put(self.dir.path(), "proc/sys/kernel/random/boot_id", "later\n");
        self.tool_runs(false);
    }

    pub(crate) fn counter(&self, n: u64) {
        put(self.dir.path(), &format!("btrfs/{UUID}/devinfo/1/error_stats"), &stats(n));
    }

    fn actions(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("own/.local/state/lunaris/actions.log")).unwrap_or_default()
    }
}

impl Runner for Pc {
    fn run(&self, argv: &[String]) -> std::io::Result<Output> {
        if argv[0] == "/usr/bin/pkexec" {
            self.asked.lock().unwrap().push(argv.to_vec());
            let (status, err) = self.answer.lock().unwrap().clone();
            if status == 0 {
                self.log.lock().unwrap().append(&mut self.then.lock().unwrap());
            }
            return Ok(Output { status, stdout: vec![], stderr: err.into_bytes() });
        }
        assert_eq!(argv[0], "journalctl", "nothing else is ever run");
        if let Some(err) = self.mute.lock().unwrap().clone() {
            return Ok(Output { status: 1, stdout: vec![], stderr: err.into_bytes() });
        }
        if lock(&self.no_answer_to).is_some_and(|w| argv.iter().any(|a| a.contains(w))) {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        let get = |k: &str| argv.iter().find_map(|a| a.strip_prefix(k));
        let number = |k: &str| get(k).map(|n| n.parse::<i64>().unwrap());
        let (since, until, boot) = (number("--since=@").unwrap_or(0), number("--until=@").unwrap_or(i64::MAX), get("_BOOT_ID="));
        let grep = regex::Regex::new(get("--grep=").unwrap_or("")).unwrap();
        let mut out = String::new();
        let log = self.log.lock().unwrap();
        // A line's place in the log. The real thing says "Failed to seek to cursor" to one it cannot read.
        let from = match get("--cursor=").map(|c| c.strip_prefix("line ").and_then(|n| n.parse::<usize>().ok())) {
            Some(None) => return Ok(Output { status: 1, stdout: vec![], stderr: b"Failed to seek to cursor: Invalid argument\n".to_vec() }),
            c => c.flatten().unwrap_or(0),
        };
        let from = if argv.iter().any(|a| a == "-n") { log.len().saturating_sub(1) } else { from };
        for (i, r) in log.iter().enumerate().skip(from).filter(|(_, r)| r.t >= since && r.t <= until && boot.is_none_or(|b| b == r.boot) && grep.is_match(&r.msg)) {
            out += &format!("{}\n", serde_json::json!({ "__REALTIME_TIMESTAMP": (r.t * 1_000_000).to_string(), "__MONOTONIC_TIMESTAMP": r.up_us.to_string(), "__CURSOR": format!("line {i}"), "_BOOT_ID": r.boot, "MESSAGE": r.msg }));
        }
        Ok(Output { status: i32::from(out.is_empty()), stdout: out.into_bytes(), stderr: vec![] })
    }

    fn stream(&self, _: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
        unreachable!()
    }

    fn run_with(&self, argv: &[String], _: &crate::runner::RunOpts) -> std::io::Result<Output> {
        self.run(argv)
    }
}

fn view(c: &Checks) -> View {
    let mut r = c.report();
    assert_eq!((r.checks.len(), r.trouble), (1, None));
    r.checks.remove(0)
}

/// A check that began and ended (in seconds after `T`) with this status.
pub(crate) fn ran(began: f64, ended: f64, status: i32) -> Log {
    let mut l = Log::default();
    l.began(began, 1).ended(ended, 1, status);
    l
}

/// The log's lines, some seconds later.
pub(crate) fn later(mut l: Log, s: i64) -> Log {
    for r in &mut l.0 {
        (r.t, r.up_us) = (r.t + s, r.up_us + s as u64 * 1_000_000);
    }
    l
}

#[test]
fn the_first_page_after_a_start_knows_the_last_check() {
    let pc = Pc::new();
    pc.says(one_file(153));
    let c = pc.checks();
    assert!(c.briefs().is_empty());
    c.before_counters(T + 7200);
    let b = c.briefs().into_values().next().expect("read before the first counters");
    assert_eq!((b.places, b.can), (5, true));
}

#[test]
fn the_check_that_was_run_before_lunaris_looked_is_shown_and_is_no_news() {
    let pc = Pc::new();
    pc.says(one_file(153));
    let c = pc.checks();
    c.refresh(T + 7200, true);
    let v = view(&c);
    assert_eq!((v.place.as_str(), v.main, v.can, v.why, v.running, v.disks.clone()), ("/", true, true, None, None, vec!["/dev/nvme0n1".to_string()]));
    let l = v.last.unwrap();
    assert_eq!((l.began, l.ended, l.took_s, l.end, l.left, l.ours), (T, T + 377, 377, End::Finished, 5, false));
    assert_eq!(l.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["/home/maren/films/Example.mkv"]);
    assert_eq!((l.unnamed, l.files_more, l.files[0].copies), (3, true, true));
    assert_eq!(v.finished.unwrap(), Check { ..c.report().checks[0].last.clone().unwrap() });
    c.look(None, |news| {
        assert!(news.values().all(|n| *n == News::default()), "{news:?}");
        ((), vec![])
    });
    assert_eq!(pc.actions(), "", "a check from before is no line under What changed");
    // It is kept when the log is trimmed and Lunaris restarted.
    pc.log.lock().unwrap().clear();
    let c = pc.checks();
    c.refresh(T + 90 * DAY, true);
    assert_eq!(view(&c).last.unwrap().left, 5);
}

#[test]
fn a_check_is_started_with_one_exact_command_and_does_not_keep_lunaris_open() {
    let pc = Pc::new();
    let gate = PromptGate::new();
    let c = pc.with_gate(gate.clone());
    c.refresh(T, true);
    let id = view(&c).id;
    let mut l = Log::default();
    l.began(60.0, 1);
    *pc.then.lock().unwrap() = l.0;
    pc.tool_runs(true);
    let o = c.start(&id, &|| T + 61, &|| {});
    assert_eq!((o.state, pc.asked.lock().unwrap().clone()), ("started", vec![["/usr/bin/pkexec", "/usr/bin/btrfs", "scrub", "start", "-c", "3", "/"].map(String::from).to_vec()]));
    assert_eq!(view(&c).running, Some(Running { since: T + 60, ours: true }));
    assert!(view(&c).last.is_none() && c.is_running());
    assert_eq!(gate.close_if_free(), Ok(()), "Lunaris may be closed while the check runs");
    // The next time Lunaris runs the check has ended, with one damaged file.
    pc.tool_runs(false);
    let mut done = later(one_file(168), 60);
    done.0.remove(0);
    pc.says(done);
    let c = pc.checks();
    c.refresh(T + 9000, true);
    let v = view(&c);
    assert_eq!((v.running, v.last.as_ref().map(|l| (l.ours, l.left, l.took_s))), (None, Some((true, 5, 377))));
    let log = pc.actions();
    assert!(log.contains("Started the check") && log.contains("Result: The check finished. It found damage in 5 places."), "{log}");
    assert!(!log.contains("Example.mkv") && !log.contains("maren"), "no file name leaves the page: {log}");
    c.refresh(T + 9600, true);
    assert_eq!(pc.actions(), log, "written down once");
}

#[test]
fn a_closed_password_window_is_no_error_and_every_refusal_changes_nothing() {
    let pc = Pc::new();
    let gate = PromptGate::new();
    let c = pc.with_gate(gate.clone());
    c.refresh(T, true);
    let id = view(&c).id;
    let try_with = |status, err: &str| {
        *pc.answer.lock().unwrap() = (status, err.into());
        c.start(&id, &|| T + 61, &|| {})
    };
    let o = try_with(126, "");
    assert_eq!((o.state, o.text.as_str()), ("closed", "The password window was closed. The check was not started."));
    assert_eq!(try_with(127, "Error executing command as another user: Not authorized").state, "refused");
    let o = try_with(1, "ERROR: scrubbing / failed for device id 1: ret=-1, errno=30 (Read-only file system)\n");
    assert!(o.state == "failed" && o.text.contains("Read-only file system") && o.text.ends_with("The check was not started."), "{}", o.text);
    assert_eq!(pc.asked.lock().unwrap().len(), 3);
    assert!(gate.busy().is_none() && view(&c).running.is_none());
    // Another password window is open, or Lunaris is closing: the system is not asked at all.
    let held = gate.try_begin(gate::MOUNTING).unwrap();
    assert_eq!(try_with(0, "").state, "busy");
    drop(held);
    // An id that is not in Lunaris's own list, and a path, start nothing.
    for odd in ["ffffffffff", "/", ""] {
        assert_eq!(c.start(odd, &|| T, &|| {}).state, "gone");
    }
    gate.set_closing();
    assert_eq!(try_with(0, "").state, "closing");
    assert_eq!(pc.asked.lock().unwrap().len(), 3);
}

#[test]
fn a_start_the_kernel_does_not_confirm_is_not_called_started() {
    let pc = Pc::new();
    let c = pc.checks();
    c.refresh(T, true);
    let waits = AtomicI64::new(0);
    let o = c.start(&view(&c).id, &|| T + 61, &|| {
        waits.fetch_add(1, Ordering::SeqCst);
    });
    assert_eq!((o.state, waits.into_inner()), ("unseen", i64::from(START_LOOKS) - 1));
}

#[test]
fn a_check_somebody_else_started_is_seen_and_can_be_stopped() {
    let pc = Pc::new();
    let c = pc.checks();
    c.refresh(T - 100, true);
    let id = view(&c).id;
    let mut l = Log::default();
    l.began(0.0, 1);
    pc.says(l);
    pc.tool_runs(true);
    assert_eq!(c.poll(T + 5).checks[0].running, Some(Running { since: T, ours: false }), "a program that checks is there: the log is read at once");
    assert_eq!(c.start(&id, &|| T + 6, &|| {}).state, "running", "a second one is not even asked for");
    assert!(pc.asked.lock().unwrap().is_empty());
    let mut l = Log::default();
    l.ended(20.0, 1, -125);
    *pc.then.lock().unwrap() = l.0;
    let o = c.stop(&id, &|| T + 21, &|| {});
    assert_eq!((o.state, pc.asked.lock().unwrap()[0][1..].join(" ")), ("stopped", "/usr/bin/btrfs scrub cancel /".to_string()));
    let l = view(&c).last.unwrap();
    assert_eq!((l.end, l.clean(), l.ours), (End::Stopped, false, false));
    assert!(view(&c).finished.is_none());
}

#[test]
fn a_check_the_pc_was_switched_off_in_was_cut_off_and_found_nothing_out() {
    let pc = Pc::new();
    let c = pc.checks();
    c.refresh(T - 100, true);
    let mut l = Log::default();
    l.began(0.0, 1).place(9.0, 4096, true);
    pc.says(l);
    pc.tool_runs(true);
    c.refresh(T + 10, true);
    assert!(c.is_running());
    pc.restarted();
    let c = pc.checks();
    c.refresh(T + 500, true);
    let l = view(&c).last.unwrap();
    assert_eq!((l.end, l.left, l.clean(), l.ended), (End::CutOff, 1, false, 0));
    // The log of that session is gone altogether: not known.
    let pc = Pc::new();
    let c = pc.checks();
    c.refresh(T - 100, true);
    let mut l = Log::default();
    l.began(0.0, 1);
    pc.says(l);
    pc.tool_runs(true);
    c.refresh(T + 10, true);
    pc.restarted();
    pc.log.lock().unwrap().clear();
    let c = pc.checks();
    c.refresh(T + 500, true);
    assert_eq!(view(&c).last.unwrap().end, End::Unknown);
}

#[test]
fn an_end_that_is_missing_is_not_known_and_is_taken_when_it_comes() {
    let pc = Pc::new();
    let c = pc.checks();
    let mut l = Log::default();
    l.began(0.0, 1);
    pc.says(l);
    c.refresh(T + 10, true);
    assert_eq!(view(&c).last.unwrap().end, End::Unknown, "nothing is running that could be checking");
    let mut l = Log::default();
    l.ended(400.0, 1, 0);
    pc.says(l);
    c.refresh(T + 4000, true);
    assert!(view(&c).last.unwrap().clean());
}

#[test]
fn a_device_name_of_an_earlier_session_is_only_believed_with_the_file_systems_id() {
    let pc = Pc::new();
    pc.says(ran(0.0, 400.0, 0));
    pc.restarted();
    // "dm-0" was some drive then; which one, the log does not say.
    let c = pc.checks();
    c.refresh(T + 500, true);
    assert!(view(&c).last.is_none());
    let named = |uuid: &str| {
        let pc = Pc::new();
        let mut l = Log::default();
        l.at("now", -3000.0, &format!("BTRFS info (device dm-0): first mount of filesystem {uuid}"));
        pc.says(l);
        pc.says(ran(0.0, 400.0, 0));
        pc.restarted();
        let c = pc.checks();
        c.refresh(T + 500, true);
        view(&c).last
    };
    assert!(named(UUID).unwrap().clean());
    assert!(named("ffffffff-1111-2222-3333-444455556666").is_none(), "another drive had the name");
}

#[test]
fn without_btrfs_the_log_is_not_read_and_without_the_log_or_the_tool_there_is_no_button() {
    let pc = Pc::new();
    std::fs::remove_dir_all(pc.dir.path().join("btrfs")).unwrap();
    *pc.mute.lock().unwrap() = Some("must not be asked".into());
    let c = pc.checks();
    c.refresh(T, true);
    assert_eq!((c.report(), c.due(1, T)), (Report::default(), None));

    let pc = Pc::new();
    *pc.mute.lock().unwrap() = Some("Hint: You are currently not seeing messages from other users and the system.".into());
    let c = pc.checks();
    c.refresh(T, true);
    let r = c.report();
    assert_eq!((r.trouble, r.checks[0].can, c.due(1, T)), (Some(Trouble::NotAllowed), false, None), "no reminder from what is not known");
    assert_eq!(c.start(&r.checks[0].id, &|| T, &|| {}).state, "failed");
    assert!(pc.asked.lock().unwrap().is_empty());

    let pc = Pc::new();
    std::fs::remove_file(pc.dir.path().join("usr/bin/btrfs")).unwrap();
    let c = pc.checks();
    c.refresh(T, true);
    assert_eq!((view(&c).can, view(&c).why, c.due(1, T)), (false, Some("no_tool"), None));
}

#[test]
fn the_reminder_comes_a_month_after_the_last_whole_check_and_not_to_a_new_owner() {
    let pc = Pc::new();
    let c = pc.checks();
    assert_eq!(c.due(1, T), None, "before the first look nothing is known");
    c.refresh(T, true);
    let due = |last| Some(Due { id: view(&c).id, last });
    assert_eq!(c.due(T - 2 * DAY, T), None, "new here");
    assert_eq!(c.due(T - 3 * DAY, T), due(None));
    assert_eq!(c.due(0, T), None);
    let mut l = Log::default();
    l.began(1000.0, 1);
    pc.says(l);
    pc.tool_runs(true);
    c.refresh(T + 1100, true);
    assert_eq!(c.due(1, T + 1100), None, "not while one runs");
    let mut l = Log::default();
    l.ended(1400.0, 1, 0);
    pc.says(l);
    pc.tool_runs(false);
    c.refresh(T + 1500, true);
    let ended = T + 1400;
    assert_eq!((c.due(1, ended + 30 * DAY - 1), c.due(1, ended + 30 * DAY)), (None, due(Some(ended))));
    // One that was stopped does not count as a check of the files.
    pc.says(later(ran(0.0, 5.0, -125), 29 * DAY));
    c.refresh(T + 29 * DAY + 10, true);
    assert_eq!(c.due(1, ended + 30 * DAY), due(Some(ended)));
    // A drive that holds neither the system nor the home folder is not reminded of.
    put(pc.dir.path(), "mountinfo", "36 1 0:30 / /mnt/old rw - btrfs /dev/mapper/example-root rw,subvolid=5,subvol=/\n50 1 8:1 / / rw - ext4 /dev/sda1 rw\n");
    c.refresh(ended + 31 * DAY, true);
    assert_eq!(c.due(1, ended + 31 * DAY), None);
    assert!(view(&c).can, "but it can be checked");
}

#[test]
fn the_damage_note_hears_what_the_last_check_said() {
    let pc = Pc::new();
    pc.says(one_file(153));
    let c = pc.checks();
    let brief = || c.briefs().into_values().next().unwrap();
    c.refresh(T + 1000, true);
    assert_eq!(brief(), Brief { pending: None, day: crate::updates::after::long_date(T + 377), places: 5, more: false, clean: false, can: true });
    // The file was put back: a whole check that began after the counter last rose finds nothing.
    pc.says(later(ran(0.0, 400.0, 0), 5000));
    c.refresh(T + 6000, true);
    assert!(brief().clean && brief().places == 0);
    assert_eq!(brief().pending, Some(Pending { over: true, others: None }), "until its look");
    // It rises again afterwards: that check says nothing about it.
    pc.counter(169);
    c.refresh(T + 7000, true);
    assert_eq!(Brief { pending: None, ..brief() }, Brief { can: true, ..Default::default() });
    // And neither does one the counter rose during, whatever it was that met the damage.
    let mut l = ran(0.0, 400.0, 0);
    let end = l.0.pop().unwrap();
    pc.says(later(l, 9000));
    pc.tool_runs(true);
    c.refresh(T + 9100, true);
    pc.counter(170);
    c.refresh(T + 9200, true);
    pc.says(later(Log(vec![end]), 9000));
    pc.tool_runs(false);
    c.refresh(T + 9500, true);
    assert!(view(&c).last.unwrap().clean() && !brief().clean);
}

#[test]
fn the_action_log_never_says_nothing_found_of_a_check_that_did_not_finish() {
    for end in [End::Stopped, End::Interrupted, End::Failed, End::CutOff, End::Partly, End::Unknown] {
        let t = result_text(&Check { end, ..Default::default() });
        assert!(!t.contains("nothing"), "{t}");
    }
    assert!(!result_text(&Check { end: End::Finished, more: true, ..Default::default() }).contains("nothing"));
    assert_eq!(result_text(&Check { end: End::Finished, ..Default::default() }), "The check finished and found nothing damaged.");
    assert_eq!(result_text(&Check { end: End::Stopped, left: 1, more: true, ..Default::default() }), "The check was stopped before the end. It found damage in at least 1 place.");
}

#[test]
fn what_a_check_found_is_looked_at_within_minutes_of_its_end() {
    let pc = Pc::new();
    let c = pc.checks();
    c.refresh(T - 100, true);
    let slept = std::cell::RefCell::new(Vec::new());
    let playing = std::cell::Cell::new(false);
    let hour = Duration::from_secs(3600);
    let rest = |at: &dyn Fn(usize)| {
        slept.borrow_mut().clear();
        c.rest(hour, &|d| { slept.borrow_mut().push(d); at(slept.borrow().len()) }, &|| T + 300 * slept.borrow().len() as i64, &|| playing.get());
        slept.borrow().iter().sum::<Duration>()
    };
    assert_eq!(rest(&|_| {}), hour, "nothing runs: the usual hour");
    // Started somewhere else in the first five minutes, with Lunaris's window closed, and over after twelve.
    let took = rest(&|n| match n {
        1 => {
            let mut l = Log::default();
            l.began(0.0, 1);
            pc.says(l);
            pc.tool_runs(true);
        }
        3 => {
            let mut l = Log::default();
            l.ended(720.0, 1, 0);
            pc.says(l);
            pc.tool_runs(false);
        }
        _ => {}
    });
    assert_eq!(took, Duration::from_secs(900));
    // One that began and ended between two looks.
    let short = |n: usize| if n == 2 { pc.says(later(ran(0.0, 60.0, 0), 5000)) };
    assert_eq!(rest(&short), Duration::from_secs(600));
    // While a game is open the log is left alone, and looked at when the hour is over.
    playing.set(true);
    let short = |n: usize| if n == 2 { pc.says(later(ran(0.0, 60.0, 0), 9000)) };
    assert_eq!(rest(&short), hour);
    playing.set(false);
    assert_eq!(rest(&|_| {}), Duration::from_secs(300));
}

#[test]
fn a_drive_that_is_unmounted_while_the_password_window_is_open_is_never_mixed_up_with_the_one_below() {
    let pc = Pc::new();
    let c = pc.checks();
    c.refresh(T, true);
    let id = view(&c).id;
    // The folder belongs to another drive by now, or to none, or cannot be opened.
    let c = Checks { hold: |_| Ok((std::fs::File::open("/")?, 42)), ..c };
    let o = c.start(&id, &|| T + 61, &|| {});
    assert_eq!((o.state, o.text.as_str()), ("failed", "This drive was unmounted or changed just now. Nothing was changed."));
    let c = Checks { hold: |_| Err(std::io::ErrorKind::NotFound.into()), ..c };
    assert_eq!(c.start(&id, &|| T + 61, &|| {}).state, "failed");
    assert!(pc.asked.lock().unwrap().is_empty(), "the system was not even asked");
    // The real thing, on a folder of this PC: it says which mount the folder is in, and holds it.
    let (_held, mount) = volumes::hold(Path::new("/proc")).unwrap();
    let list = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
    assert!(list.lines().any(|l| l.starts_with(&format!("{mount} ")) && l.split_whitespace().nth(4) == Some("/proc")));
    assert!(volumes::hold(Path::new("/nonexistent")).is_err());
}

#[test]
fn a_place_in_the_log_that_is_not_known_any_more_hides_no_check() {
    let pc = Pc::new();
    pc.says(one_file(163));
    let c = pc.checks();
    c.refresh(T + 4000, true);
    // The log was started again, or the file is damaged.
    lock(&c.state).book.volumes.values_mut().for_each(|k| k.cursor = Some("nonsense".into()));
    pc.says(later(ran(0.0, 60.0, -5), 9000));
    c.refresh(T + 9100, true);
    let v = view(&c);
    assert_eq!((v.last.unwrap().end, v.finished.unwrap().began), (End::Failed, T));
}

#[test]
fn a_check_whose_beginning_was_trimmed_from_the_log_is_not_forgotten() {
    let pc = Pc::new();
    let c = pc.checks();
    c.refresh(T - 100, true);
    let mut l = Log::default();
    l.began(0.0, 1);
    pc.says(l);
    pc.tool_runs(true);
    c.refresh(T + 10, true);
    pc.log.lock().unwrap().clear();
    c.refresh(T + 20, true);
    assert!(c.is_running(), "the tool is still at it");
    pc.tool_runs(false);
    c.refresh(T + 500, true);
    assert_eq!((c.is_running(), view(&c).last.unwrap().end), (false, End::Unknown));
}

#[test]
fn the_log_is_read_on_only_from_where_every_question_was_answered() {
    let pc = Pc::new();
    let c = pc.checks();
    c.refresh(T - 5000, true);
    // A check in a session that is over, on a drive only the line about its mounting tells; that question gets no answer.
    let mut l = Log::default();
    l.at("now", -3000.0, &format!("BTRFS info (device dm-0): first mount of filesystem {UUID}"));
    pc.says(l);
    pc.says(ran(0.0, 400.0, -5));
    pc.restarted();
    *pc.no_answer_to.lock().unwrap() = Some("first mount");
    c.refresh(T + 500, true);
    assert!(c.report().trouble == Some(Trouble::Failed));
    *pc.no_answer_to.lock().unwrap() = None;
    c.refresh(T + 600, true);
    assert_eq!(view(&c).last.unwrap().end, End::Failed);
}

#[test]
fn a_last_check_with_a_date_to_come_is_no_reason_to_wait_for_years() {
    let pc = Pc::new();
    let mut l = ran(0.0, 400.0, 0);
    l.0.iter_mut().for_each(|r| r.t += 3650 * DAY);
    pc.says(l);
    let c = pc.checks();
    c.refresh(T + 500, true);
    assert_eq!(c.due(1, T + 600), Some(Due { id: view(&c).id, last: None }));
}
