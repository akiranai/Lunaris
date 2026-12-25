//! "Unlock more sensors": load the board's sensor driver until the next
//! restart through one password prompt, then look for new fan and voltage
//! readings for a few seconds. The "make it permanent" lines are only text for
//! the owner to copy; Lunaris never runs them and never writes system files.

use crate::actionlog::{self, ActionEntry};
use crate::elevate::{self, BoardDriver, Outcome};
use crate::gate::{self, GateGuard, GateRefusal, PromptGate};
use crate::paths::Paths;
use crate::runner::Runner;
use crate::sample::{board, hwmon};
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

/// How long Lunaris looks for new readings after the driver loaded: 10 looks, half a second apart.
pub const WATCH_LOOKS: u32 = 10;
pub const WATCH_EVERY: Duration = Duration::from_millis(500);

const MESSAGE_MAX: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TryOutcome {
    /// The driver loaded and this many new fans and named voltages appeared.
    Works { fans: usize, volts: usize },
    /// The driver runs the board's chip, but the chip shows no turning fan and no named voltage.
    NothingFound,
    /// The driver knows none of the chips on this board, so the system did not keep it loaded.
    NoChip,
    /// The chip is there, but the board's own firmware keeps it for itself.
    ChipKept,
    /// The driver found a chip of its kind, but does not know this board and shows nothing of it.
    BoardUnknown,
    /// The system said no; its own words, cleaned and shortened.
    Refused { message: String },
    PromptClosed,
    PasswordNotAccepted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TryStatus {
    Idle,
    /// The password window is (or may be) open.
    Prompting,
    /// The driver loaded; Lunaris is looking for readings.
    Looking,
    Finished { outcome: TryOutcome },
}

/// Remembers what the single "Try it now" is doing, for the window to ask about.
pub struct Unlocker {
    gate: PromptGate,
    status: Mutex<TryStatus>,
}

/// Proof that the gate is held and the state says "prompting".
pub struct Ticket(GateGuard, BoardDriver);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Unlocker {
    pub fn new(gate: PromptGate) -> Unlocker {
        Unlocker { gate, status: Mutex::new(TryStatus::Idle) }
    }

    pub fn status(&self) -> TryStatus {
        lock(&self.status).clone()
    }

    /// Takes the app's one prompt gate. Refused while another password action is
    /// going, while Lunaris is closing, or while an earlier try is still looking.
    pub fn begin(&self, driver: BoardDriver) -> Result<Ticket, String> {
        let guard = self.gate.try_begin(gate::SENSORS).map_err(|r| match r {
            GateRefusal::Closing => crate::lifecycle::CLOSING.to_string(),
            GateRefusal::Busy(h) if h == gate::SENSORS => "The sensor driver is already being tried.".to_string(),
            GateRefusal::Busy(h) => gate::busy_text(h),
        })?;
        let mut st = lock(&self.status);
        if matches!(*st, TryStatus::Prompting | TryStatus::Looking) {
            return Err("The sensor driver is already being tried.".to_string());
        }
        *st = TryStatus::Prompting;
        Ok(Ticket(guard, driver))
    }

    fn set(&self, s: TryStatus) {
        *lock(&self.status) = s;
    }

    /// One password prompt, one fixed driver. `wait` pauses between looks (a test passes a closure
    /// that changes the fixture tree). `note` is told whether the driver was tried in vain, before the window hears of
    /// the end. Blocking: call it from a worker thread, never from the window's.
    pub fn run(&self, ticket: Ticket, runner: &dyn Runner, p: &Paths, root: &Path, wait: &dyn Fn(), note: &dyn Fn(BoardDriver, bool)) -> TryOutcome {
        // If anything panics below, the page must not be left waiting for ever.
        struct Reset<'a>(&'a Unlocker, bool);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                if !self.1 {
                    self.0.set(TryStatus::Idle);
                }
            }
        }
        let mut reset = Reset(self, false);

        let (fans_before, volts_before) = (hwmon::fans(root).len(), hwmon::volts(root).len());
        let Ticket(guard, driver) = ticket;
        let ran = elevate::modprobe_board_sensors(driver, root).ok_or(std::io::ErrorKind::NotFound.into()).and_then(|argv| runner.run_to_files(&argv, &p.state_dir.join("run")));
        // The password child has exited (or never started): the gate opens now, before the short watch.
        drop(guard);

        let outcome = match ran {
            Err(_) => TryOutcome::Refused { message: "The command could not be started.".into() },
            Ok(o) => match elevate::outcome(&o) {
                Outcome::Cancelled => TryOutcome::PromptClosed,
                Outcome::NoAgent => TryOutcome::PasswordNotAccepted,
                // The kernel's own words for "none of my chips" and "in use by the firmware" (ENODEV and EBUSY).
                Outcome::Failed(_, err) if err.contains("No such device") => TryOutcome::NoChip,
                Outcome::Failed(_, err) if err.contains("resource busy") => TryOutcome::ChipKept,
                Outcome::Failed(_, err) => TryOutcome::Refused { message: clean_message(&err) },
                Outcome::Done => {
                    // Written before the short look: a quit during it must not leave a loaded driver unlogged.
                    let _ = actionlog::append(p, &ActionEntry { time: crate::now_s(), action: "sensor-driver".into(), target: target(driver), freed_bytes: 0, ok: true, message: "driver loaded".into() });
                    self.set(TryStatus::Looking);
                    watch(root, driver, (fans_before, volts_before), wait)
                }
            },
        };
        log_outcome(p, driver, &outcome);
        match outcome {
            TryOutcome::PromptClosed | TryOutcome::PasswordNotAccepted => {}
            _ => note(driver, !matches!(outcome, TryOutcome::Works { .. })),
        }
        self.set(TryStatus::Finished { outcome: outcome.clone() });
        reset.1 = true;
        outcome
    }
}

/// Looks now and then after each pause, until something new shows or the looks run out.
fn watch(root: &Path, driver: BoardDriver, before: (usize, usize), wait: &dyn Fn()) -> TryOutcome {
    let new = || (hwmon::fans(root).len().saturating_sub(before.0), hwmon::volts(root).len().saturating_sub(before.1));
    let mut seen = new();
    for _ in 0..WATCH_LOOKS {
        if seen != (0, 0) {
            break;
        }
        wait();
        seen = new();
    }
    match seen {
        (0, 0) if board::chip_is_read(root) => TryOutcome::NothingFound,
        (0, 0) if board::not_known_to(driver, root) => TryOutcome::BoardUnknown,
        // The driver stays loaded only when it found its chip; without readings of it, the system did not hand it over.
        (0, 0) => TryOutcome::ChipKept,
        (fans, volts) => TryOutcome::Works { fans, volts },
    }
}

/// The system's own words for the window: control characters out, line breaks and tabs as spaces, at most 300 characters.
pub fn clean_message(raw: &str) -> String {
    let s: String = raw.chars().filter_map(|c| if c == '\n' || c == '\r' || c == '\t' { Some(' ') } else if c.is_control() { None } else { Some(c) }).collect();
    s.trim().chars().take(MESSAGE_MAX).collect::<String>().trim_end().to_string()
}

fn target(driver: BoardDriver) -> String {
    format!("{} (until restart)", driver.module())
}

fn log_outcome(p: &Paths, driver: BoardDriver, o: &TryOutcome) {
    let (ok, message) = match o {
        TryOutcome::Works { fans, volts } => (true, format!("Loaded until the next restart; {fans} new fan reading(s) and {volts} new voltage reading(s) appeared.")),
        TryOutcome::NothingFound => (true, "Loaded, but no new fan or voltage readings appeared.".to_string()),
        TryOutcome::NoChip => (false, "The driver found no sensor chip it knows, so it was not loaded.".to_string()),
        TryOutcome::ChipKept => (false, "The board's firmware keeps the sensor chip for itself, so the driver shows nothing.".to_string()),
        TryOutcome::BoardUnknown => (false, "Loaded, but the driver does not know this board, so it shows nothing.".to_string()),
        TryOutcome::Refused { message } => (false, format!("The system refused to load the driver. {message}").trim().to_string()),
        TryOutcome::PromptClosed => (false, "The password window was closed. Nothing was changed.".to_string()),
        TryOutcome::PasswordNotAccepted => (false, "The password was not accepted, or no password window could be shown. Nothing was changed.".to_string()),
    };
    let _ = actionlog::append(p, &ActionEntry { time: crate::now_s(), action: "sensor-driver".into(), target: target(driver), freed_bytes: 0, ok, message });
}

// ---- What the panel shows ----

/// What is locked right now, and the copy-only lines. Nothing here is ever run by Lunaris.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UnlockInfo {
    pub fans: usize,
    /// Fans that are reported and stand still.
    pub fans_still: usize,
    pub volts: usize,
    /// The driver a press of the button would try; None when no driver could help here.
    pub offer: Option<&'static str>,
    /// Every driver that could help was tried here before and showed nothing.
    pub tried: bool,
    pub cpu_watts_locked: bool,
    /// There is no such reading on this computer, so there is nothing to unlock.
    pub cpu_watts_absent: bool,
    /// Only while one of the drivers is loaded.
    pub board_permanent: Option<String>,
    pub board_undo: String,
    pub watts_permanent: String,
    pub watts_undo: String,
    pub watts_note: String,
}

pub fn board_permanent_line(driver: BoardDriver) -> String {
    format!("echo {} | sudo tee /etc/modules-load.d/lunaris-sensors.conf", driver.module())
}

/// What the button tries next: a driver that was not tried yet, else the first one once more.
pub fn next_driver(root: &Path, tried: &[String]) -> Option<(BoardDriver, bool)> {
    let all = board::could_help(root);
    let fresh = board::not_in(all.clone(), tried);
    fresh.first().map(|d| (*d, false)).or_else(|| all.first().map(|d| (*d, true)))
}

pub const BOARD_UNDO_LINE: &str = "sudo rm /etc/modules-load.d/lunaris-sensors.conf";
pub const WATTS_PERMANENT_LINE: &str = "echo 'z /sys/class/powercap/intel-rapl:0/energy_uj 0444 root root -' | sudo tee /etc/tmpfiles.d/lunaris-power.conf && sudo systemd-tmpfiles --create /etc/tmpfiles.d/lunaris-power.conf";
pub const WATTS_UNDO_LINE: &str = "sudo rm /etc/tmpfiles.d/lunaris-power.conf";
pub const WATTS_NOTE: &str = "The trade-off: once this rule is in place, other programs you run can read the processor's power use too. The undo line takes effect after a restart.";

pub fn info(root: &Path, tried: &[String]) -> UnlockInfo {
    let locked = crate::sample::locked(root, &|| tried.to_vec());
    let watts = locked.iter().find(|l| l.id == "cpu_watts").map(|l| l.can_unlock);
    let next = next_driver(root, tried);
    let all = hwmon::all_fans(root);
    let turning = all.iter().filter(|f| f.rpm > 0).count();
    UnlockInfo {
        fans: turning,
        fans_still: all.len() - turning,
        volts: hwmon::volts(root).len(),
        offer: next.map(|(d, _)| d.module()),
        tried: next.is_some_and(|(_, before)| before),
        cpu_watts_locked: watts == Some(true),
        cpu_watts_absent: watts == Some(false),
        board_permanent: board::loaded(root).map(board_permanent_line),
        board_undo: BOARD_UNDO_LINE.to_string(),
        watts_permanent: WATTS_PERMANENT_LINE.to_string(),
        watts_undo: WATTS_UNDO_LINE.to_string(),
        watts_note: WATTS_NOTE.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;
    use crate::sample::testutil::*;
    use std::cell::{Cell, RefCell};

    const D: BoardDriver = BoardDriver::Nct6775;

    const PKEXEC_MODPROBE: &[&str] = &["/usr/bin/pkexec", "/usr/bin/modprobe", "--", "nct6775"];

    struct Rig {
        dir: tempfile::TempDir,
        gate: PromptGate,
        un: Unlocker,
    }

    fn rig() -> Rig {
        let gate = PromptGate::new();
        Rig { dir: tempfile::tempdir().unwrap(), un: Unlocker::new(gate.clone()), gate }
    }

    impl Rig {
        fn paths(&self) -> Paths {
            Paths::under(self.dir.path())
        }
        fn log(&self) -> String {
            std::fs::read_to_string(actionlog::log_path(&self.paths())).unwrap_or_default()
        }
        fn go(&self, r: &FakeRunner, root: &Path, wait: &dyn Fn()) -> TryOutcome {
            self.go_noted(r, root, wait).0
        }
        /// Also what was to be remembered of the driver.
        fn go_noted(&self, r: &FakeRunner, root: &Path, wait: &dyn Fn()) -> (TryOutcome, Vec<(BoardDriver, bool)>) {
            let t = self.un.begin(D).unwrap();
            let noted = RefCell::new(vec![]);
            let o = self.un.run(t, r, &self.paths(), root, wait, &|d, in_vain| noted.borrow_mut().push((d, in_vain)));
            (o, noted.into_inner())
        }
    }

    /// Checks, from inside the password command, that the gate is held by the sensor action.
    struct GateWatch<'a> {
        inner: FakeRunner,
        gate: &'a PromptGate,
        held_inside: std::sync::atomic::AtomicU8, // 0 not called, 1 held, 2 not held
    }
    impl Runner for GateWatch<'_> {
        fn run(&self, argv: &[String]) -> std::io::Result<crate::runner::Output> {
            self.held_inside.store(if self.gate.busy() == Some(gate::SENSORS) { 1 } else { 2 }, std::sync::atomic::Ordering::SeqCst);
            self.inner.run(argv)
        }
        fn stream(&self, argv: &[String]) -> std::io::Result<crate::runner::StreamHandle> {
            self.inner.stream(argv)
        }
    }

    fn pk(status: i32, err: &str) -> FakeRunner {
        FakeRunner::new().reply(PKEXEC_MODPROBE, status, b"", err.as_bytes())
    }

    /// The desktop tree plus the board chip appearing: the driver "loading".
    fn load_driver(root: &Path) {
        copy_tree(&fixture("sysroot-board/sys/class/hwmon/hwmon3"), &root.join("sys/class/hwmon/hwmon12"));
    }

    #[test]
    fn works_when_new_readings_appear_after_exit_zero() {
        let rig = rig();
        let t = temp_copy("sysroot-desktop");
        let looks = Cell::new(0);
        let (o, noted) = rig.go_noted(&pk(0, ""), t.path(), &|| {
            looks.set(looks.get() + 1);
            if looks.get() == 2 {
                load_driver(t.path());
            }
        });
        assert_eq!(o, TryOutcome::Works { fans: 4, volts: 4 });
        assert_eq!(looks.get(), 2, "stops looking as soon as something new shows");
        assert_eq!(rig.un.status(), TryStatus::Finished { outcome: o });
        assert_eq!(noted, [(D, false)], "it helps here, so it is offered again after a restart");
    }

    #[test]
    fn exit_zero_without_the_chip_showing_up_means_the_firmware_keeps_it() {
        let rig = rig();
        let t = temp_copy("sysroot-desktop");
        let looks = Cell::new(0);
        let (o, noted) = rig.go_noted(&pk(0, ""), t.path(), &|| looks.set(looks.get() + 1));
        assert_eq!(o, TryOutcome::ChipKept);
        assert_eq!(looks.get(), WATCH_LOOKS);
        assert_eq!(noted, [(D, true)]);
        // Another driver says so itself.
        let busy = pk(1, "modprobe: ERROR: could not insert 'nct6775': Device or resource busy\n");
        assert_eq!(rig.go(&busy, t.path(), &|| panic!("no looking")), TryOutcome::ChipKept);
    }

    #[test]
    fn a_board_the_driver_does_not_know_is_not_blamed_on_the_firmware() {
        let rig = rig();
        let t = temp_copy("sysroot-desktop");
        let r = FakeRunner::new().reply(&["/usr/bin/pkexec", "/usr/bin/modprobe", "--", "nct6683"], 0, b"", b"");
        // nct6683 finds its chip and stays loaded, and reads it only on boards it knows.
        let load = || put(t.path(), "sys/devices/platform/nct6683.2592/modalias", "platform:nct6683\n");
        let noted = RefCell::new(vec![]);
        let o = rig.un.run(rig.un.begin(BoardDriver::Nct6683).unwrap(), &r, &rig.paths(), t.path(), &load, &|d, in_vain| noted.borrow_mut().push((d, in_vain)));
        assert_eq!((o, noted.into_inner()), (TryOutcome::BoardUnknown, vec![(BoardDriver::Nct6683, true)]));
        assert!(rig.log().contains("does not know this board"), "{}", rig.log());
    }

    #[test]
    fn a_program_that_cannot_be_started_is_not_a_wrong_password() {
        let rig = rig();
        let t = temp_copy("sysroot-desktop");
        let gone = pk(127, "Error accessing /usr/bin/modprobe: No such file or directory\n");
        assert_eq!(rig.go(&gone, t.path(), &|| panic!("no looking")), TryOutcome::Refused { message: "Error accessing /usr/bin/modprobe: No such file or directory".into() });
        // Where it is somewhere else, that one is started; where it is nowhere, nothing is.
        std::fs::create_dir_all(t.path().join("usr/sbin")).unwrap();
        std::fs::rename(t.path().join("usr/bin/modprobe"), t.path().join("usr/sbin/modprobe")).unwrap();
        let r = FakeRunner::new().reply(&["/usr/bin/pkexec", "/usr/sbin/modprobe", "--", "nct6775"], 126, b"", b"");
        assert_eq!(rig.go(&r, t.path(), &|| {}), TryOutcome::PromptClosed);
        std::fs::remove_file(t.path().join("usr/sbin/modprobe")).unwrap();
        let r = FakeRunner::new();
        assert!(matches!(rig.go(&r, t.path(), &|| {}), TryOutcome::Refused { .. }) && r.calls().is_empty());
    }

    #[test]
    fn a_driver_that_knows_no_chip_here_is_told_apart_and_remembered() {
        let rig = rig();
        let t = temp_copy("sysroot-desktop");
        let (o, noted) = rig.go_noted(&pk(1, "modprobe: ERROR: could not insert 'nct6775': No such device\n"), t.path(), &|| panic!("no looking"));
        assert_eq!((o, noted), (TryOutcome::NoChip, vec![(D, true)]));
        assert!(rig.log().contains("no sensor chip it knows"));
        // Nothing was tried: nothing is remembered.
        assert!(rig.go_noted(&pk(126, ""), t.path(), &|| {}).1.is_empty() && rig.go_noted(&pk(127, ""), t.path(), &|| {}).1.is_empty());
    }

    #[test]
    fn readings_that_were_already_there_do_not_count_as_new() {
        let rig = rig();
        let t = temp_copy("sysroot-desktop");
        load_driver(t.path()); // the driver was loaded before the owner pressed the button
        let o = rig.go(&pk(0, ""), t.path(), &|| {});
        assert_eq!(o, TryOutcome::NothingFound);
    }

    #[test]
    fn exact_command_and_no_other_call() {
        let rig = rig();
        let t = temp_copy("sysroot-desktop");
        let r = pk(0, "");
        rig.go(&r, t.path(), &|| {});
        assert_eq!(r.calls(), vec![PKEXEC_MODPROBE.iter().map(|s| s.to_string()).collect::<Vec<_>>()]);
    }

    #[test]
    fn refused_shows_the_systems_text_cleaned_and_shortened() {
        let rig = rig();
        let t = temp_copy("sysroot-desktop");
        let raw = format!("modprobe: ERROR: could not insert 'nct6775': Key was rejected by service\n\x1b[31mred\x07\x00 {}\n", "x".repeat(400));
        let o = rig.go(&pk(1, &raw), t.path(), &|| panic!("no looking after a refusal"));
        let TryOutcome::Refused { message } = o else { panic!("{o:?}") };
        assert!(message.starts_with("modprobe: ERROR: could not insert 'nct6775': Key was rejected by service [31mred x"), "{message:?}");
        assert_eq!(message.chars().count(), 300);
        assert!(!message.chars().any(|c| c.is_control()));
    }

    #[test]
    fn refused_with_no_text_is_still_refused() {
        let rig = rig();
        let t = temp_copy("sysroot-desktop");
        assert_eq!(rig.go(&pk(1, ""), t.path(), &|| {}), TryOutcome::Refused { message: String::new() });
    }

    #[test]
    fn exit_126_and_127_are_the_prompt_closed_and_not_accepted() {
        let rig = rig();
        let t = temp_copy("sysroot-desktop");
        assert_eq!(rig.go(&pk(126, ""), t.path(), &|| panic!("no looking")), TryOutcome::PromptClosed);
        assert_eq!(rig.go(&pk(127, ""), t.path(), &|| panic!("no looking")), TryOutcome::PasswordNotAccepted);
    }

    #[test]
    fn a_command_that_cannot_start_is_refused_in_plain_words() {
        let rig = rig();
        let t = temp_copy("sysroot-desktop");
        let o = rig.go(&FakeRunner::new(), t.path(), &|| {});
        assert_eq!(o, TryOutcome::Refused { message: "The command could not be started.".into() });
    }

    #[test]
    fn gate_busy_refuses_try() {
        let rig = rig();
        let _other = rig.gate.try_begin(gate::CLEANUP).unwrap();
        let e = rig.un.begin(D).err().unwrap();
        assert!(e.contains("A cleanup is running"), "{e}");
        assert_eq!(rig.un.status(), TryStatus::Idle);
        drop(_other);
        rig.gate.set_closing();
        assert_eq!(rig.un.begin(D).err().unwrap(), crate::lifecycle::CLOSING);
    }

    #[test]
    fn a_second_try_is_refused_while_the_first_holds_the_gate_and_while_it_looks() {
        let rig = rig();
        let first = rig.un.begin(D).unwrap();
        assert!(rig.un.begin(D).err().unwrap().contains("already"));
        assert_eq!(rig.un.status(), TryStatus::Prompting);
        let t = temp_copy("sysroot-desktop");
        let rig_ref = &rig;
        let o = rig.un.run(first, &pk(0, ""), &rig.paths(), t.path(), &|| {
            // during the watch the gate is already open (the password child is gone), but a new try is still refused
            assert_eq!(rig_ref.gate.busy(), None);
            assert_eq!(rig_ref.un.status(), TryStatus::Looking);
            assert!(rig_ref.un.begin(D).is_err());
        }, &|_, _| {});
        assert_eq!(o, TryOutcome::ChipKept);
        assert!(rig.un.begin(D).is_ok(), "a new, explicit try is allowed once the last one is over");
    }

    #[test]
    fn the_gate_is_held_while_the_password_command_runs_and_released_after() {
        let rig = rig();
        let t = temp_copy("sysroot-desktop");
        let ticket = rig.un.begin(D).unwrap();
        let w = GateWatch { inner: pk(126, ""), gate: &rig.gate, held_inside: Default::default() };
        rig.un.run(ticket, &w, &rig.paths(), t.path(), &|| {}, &|_, _| {});
        assert_eq!(w.held_inside.load(std::sync::atomic::Ordering::SeqCst), 1, "the gate must be held while the password child runs");
        assert_eq!(rig.gate.busy(), None);
    }

    #[test]
    fn the_runner_is_called_once_for_a_closed_a_refused_and_a_wrong_password() {
        for (status, err) in [(126, ""), (127, ""), (1, "no good")] {
            let rig = rig();
            let t = temp_copy("sysroot-desktop");
            let r = pk(status, err);
            rig.go(&r, t.path(), &|| {});
            assert_eq!(r.calls().len(), 1, "exit {status}");
        }
    }

    #[test]
    fn every_outcome_is_logged() {
        let rig = rig();
        let t = temp_copy("sysroot-desktop");
        rig.go(&pk(126, ""), t.path(), &|| {});
        rig.go(&pk(1, "no good"), t.path(), &|| {});
        let log = rig.log();
        assert_eq!(log.lines().count(), 2);
        assert!(log.contains("sensor-driver") && log.contains("nct6775 (until restart)") && log.contains("closed") && log.contains("no good"), "{log}");
    }

    #[test]
    fn driver_loaded_is_logged_before_the_look_and_the_outcome_follows() {
        let rig = rig();
        let t = temp_copy("sysroot-desktop");
        let seen = RefCell::new(String::new());
        let ticket = rig.un.begin(D).unwrap();
        rig.un.run(ticket, &pk(0, ""), &rig.paths(), t.path(), &|| *seen.borrow_mut() = rig.log(), &|_, _| {});
        let during = seen.borrow().clone();
        assert!(during.contains("driver loaded") && during.lines().count() == 1, "{during}");
        let log = rig.log();
        assert_eq!(log.lines().count(), 2, "{log}");
        assert!(log.contains("keeps the sensor chip for itself"), "{log}");
    }

    #[test]
    fn clean_message_rules() {
        assert_eq!(clean_message("  a\tb\r\nc \x1b[0m\x00d  "), "a b  c [0md");
        assert_eq!(clean_message(&"é".repeat(301)).chars().count(), 300);
        assert_eq!(clean_message(""), "");
    }

    #[test]
    fn info_offers_the_next_driver_and_the_exact_copy_lines() {
        let t = temp_copy("sysroot-desktop");
        let i = info(t.path(), &[]);
        assert_eq!((i.offer, i.tried, i.board_permanent, i.cpu_watts_absent), (None, false, None, true), "nothing is known of the board");
        assert_eq!((i.fans, i.fans_still), (0, 0));
        put(t.path(), "sys/class/hwmon/hwmon5/fan1_input", "0\n");
        assert_eq!((info(t.path(), &[]).fans, info(t.path(), &[]).fans_still), (0, 1), "it stands still, which is a reading");
        std::fs::remove_file(t.path().join("sys/class/hwmon/hwmon5/fan1_input")).unwrap();
        put_board(t.path(), "7", "Micro-Star International Co., Ltd.");
        let at = |tried: &[&str]| info(t.path(), &tried.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!((at(&[]).offer, at(&[]).tried), (Some("nct6683"), false));
        assert_eq!((at(&["nct6683"]).offer, at(&["nct6683"]).tried), (Some("nct6775"), false));
        let both = at(&["nct6683", "nct6775"]);
        assert_eq!((both.offer, both.tried), (Some("nct6683"), true), "the owner may still ask for it");
        // The driver is loaded and its chip read: nothing to try, and the line that keeps it names that driver.
        load_driver(t.path());
        put(t.path(), "sys/module/nct6683/refcnt", "0\n");
        let i = info(t.path(), &[]);
        assert_eq!((i.offer, i.fans, i.volts), (None, 4, 4));
        assert_eq!(i.board_permanent.as_deref(), Some("echo nct6683 | sudo tee /etc/modules-load.d/lunaris-sensors.conf"));
        assert_eq!(i.board_undo, "sudo rm /etc/modules-load.d/lunaris-sensors.conf");
        assert_eq!(i.watts_permanent, "echo 'z /sys/class/powercap/intel-rapl:0/energy_uj 0444 root root -' | sudo tee /etc/tmpfiles.d/lunaris-power.conf && sudo systemd-tmpfiles --create /etc/tmpfiles.d/lunaris-power.conf");
        assert_eq!(i.watts_undo, "sudo rm /etc/tmpfiles.d/lunaris-power.conf");
    }
}
