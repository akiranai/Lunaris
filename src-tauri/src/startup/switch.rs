//! Switching a background service or an autostart entry on or off for the next
//! login, with the same two steps as the rest of the app: `preview` stores
//! exactly what will be done and hands back a short-lived token; `confirm` takes
//! only that token (once), checks everything again, acts, and then reads the
//! state back from the system. Nothing is stopped, started, masked or deleted,
//! and no password is involved.

use super::autostart::{self, Reverse};
use super::units::{self, is_locked, valid_unit_name, UserUnit};
use crate::actionlog::{self, ActionEntry};
use crate::paths::Paths;
use crate::runner::Runner;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const TOKEN_LIFE: Duration = Duration::from_secs(120);
const MAX_PENDING: usize = 8;
pub const TAKES_EFFECT: &str = "This takes effect the next time you log in. It does not stop it now.";
pub const NO_SETTING: &str = "This service has no start-up setting, so switching it on would do nothing.";
pub const STAYS_LISTED: &str = "It stays in this list as switched off, so you can switch it back on here.";

/// Lunaris's own memory of the units it switched off (one that came with a package, or a numbered
/// copy, leaves no link behind, so without this it would vanish from the list). Names are checked on the way in and out.
pub trait Memory {
    fn instances(&self) -> Vec<String>;
    fn set_instances(&self, names: Vec<String>);
    /// Whether the action log was already looked through for what an older version switched off.
    fn log_read(&self) -> bool;
    fn set_log_read(&self);
}

/// For callers (and tests) that remember nothing.
pub struct NoMemory;
impl Memory for NoMemory {
    fn instances(&self) -> Vec<String> {
        vec![]
    }
    fn set_instances(&self, _: Vec<String>) {}
    fn log_read(&self) -> bool {
        true
    }
    fn set_log_read(&self) {}
}

/// What the checks and the switch need from the machine.
pub struct Env<'a> {
    pub paths: &'a Paths,
    pub system_autostart: &'a Path,
    pub runner: &'a dyn Runner,
    pub memory: &'a dyn Memory,
}

/// The rows as the service manager and Lunaris's memory show them now.
fn rows_now(env: &Env) -> Vec<UserUnit> {
    units::user_units(env.paths, env.runner, &env.memory.instances())
}

/// Keeps the remembered list true after a read-back: a unit that is off is remembered,
/// one that is on is forgotten.
fn remember(env: &Env, switched: &[String], now_on: bool) {
    let mut list = units::remembered_instances(&env.memory.instances());
    list.retain(|n| !switched.contains(n));
    if !now_on {
        list.extend(switched.iter().cloned());
    }
    env.memory.set_instances(units::remembered_instances(&list));
}

/// Up to 0.1 only numbered copies were remembered, so any other service that came with a package was missing from the
/// list once it was switched off. The action log knows them: this is done once, and again only when it cannot be read.
pub fn remember_from_log(env: &Env) {
    if env.memory.log_read() {
        return;
    }
    let Some(log) = crate::changes::timeline::read_actions_checked(env.paths) else { return };
    let mut off: Vec<String> = vec![];
    for a in log.iter().filter(|a| a.ok && matches!(a.action.as_str(), "startup-switch" | "startup-undo")) {
        off.retain(|n| !a.target.split(' ').any(|t| t == n));
        if a.message.to_lowercase().contains("switched off") {
            off.extend(a.target.split(' ').map(String::from));
        }
    }
    let known = env.memory.instances();
    off.retain(|n| !known.contains(n));
    off.extend(known);
    env.memory.set_instances(units::remembered_instances(&off));
    env.memory.set_log_read();
}

/// Forgets remembered units that are enabled again (switched on outside Lunaris).
pub fn forget_enabled(env: &Env, rows: &[UserUnit]) {
    let list = units::remembered_instances(&env.memory.instances());
    let kept: Vec<String> = list.iter().filter(|n| !rows.iter().any(|r| r.enabled && r.units.contains(n))).cloned().collect();
    if kept.len() != list.len() {
        env.memory.set_instances(kept);
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Plan {
    Units { row_id: String, on: bool, units: Vec<String> },
    Autostart { file: String, on: bool },
}

/// One of the owner's links as it was before a switch (where it was and what it pointed at).
#[derive(Clone, Debug, PartialEq)]
struct LinkRec {
    path: PathBuf,
    target: Option<PathBuf>,
}

struct Checked {
    plan: Plan,
    label: String,
    links: Vec<LinkRec>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SwitchPreview {
    pub token: String,
    pub label: String,
    pub on: bool,
    /// The service manager's units, or the start-up entry's file name.
    pub units: Vec<String>,
    /// The exact command (or file change), for the confirm dialog.
    pub command: String,
    pub effect: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Switched {
    pub label: String,
    pub on: bool,
    pub message: String,
    /// True only after a change that really happened.
    pub undo_available: bool,
}

enum Last {
    Units { row_id: String, label: String, units: Vec<String>, was_on: bool, links: Vec<LinkRec> },
    Autostart { label: String, reverse: Reverse, was_on: bool },
}

impl Last {
    /// "switched off example-updater": the change that Undo would take back.
    fn text(&self) -> String {
        let (label, was_on) = match self {
            Last::Units { label, was_on, .. } | Last::Autostart { label, was_on, .. } => (label, *was_on),
        };
        format!("switched {} {label}", if was_on { "off" } else { "on" })
    }
}

struct Pending {
    plan: Plan,
    label: String,
    at: Instant,
}

#[derive(Default)]
pub struct Switcher {
    pending: Mutex<HashMap<String, Pending>>,
    last: Mutex<Option<Last>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 128 random bits from the system; no fallback to anything guessable.
fn token() -> Option<String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// The exact argv of a service switch. `--` ends options so no name can act as one.
pub fn systemctl_argv(on: bool, units: &[String]) -> Vec<String> {
    let mut v: Vec<String> = ["systemctl", "--user", if on { "enable" } else { "disable" }, "--"].iter().map(|s| s.to_string()).collect();
    v.extend(units.iter().cloned());
    v
}

fn word(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn link_recs(row: &UserUnit) -> Vec<LinkRec> {
    row.owner_links.iter().map(|p| LinkRec { path: p.clone(), target: std::fs::read_link(p).ok() }).collect()
}

/// The same links, at the same places, pointing at the same things.
fn links_restored(links: &[LinkRec]) -> bool {
    links.iter().all(|l| match &l.target {
        Some(t) => std::fs::read_link(&l.path).is_ok_and(|now| &now == t),
        None => l.path.exists(),
    })
}

/// "Where it is linked now", in plain words, for a row as the system lists it after a switch.
fn linked_now(row_id: &str, env: &Env) -> String {
    let home = &env.paths.home;
    let show = |p: &Path| p.strip_prefix(home).map_or_else(|_| p.display().to_string(), |r| format!("~/{}", r.display()));
    let links = rows_now(env).into_iter().find(|r| r.id == row_id).map(|r| r.owner_links).unwrap_or_default();
    if links.is_empty() {
        return "It is not linked from any of your own folders now.".into();
    }
    let parts: Vec<String> = links
        .iter()
        .map(|l| match std::fs::read_link(l) {
            Ok(t) => format!("{} (pointing to {})", show(l), t.display()),
            Err(_) => show(l),
        })
        .collect();
    format!("It is linked from {} now.", parts.join(", "))
}

/// Every reason to say no, against the machine as it is now.
fn check(row_id: &str, on: bool, env: &Env) -> Result<Checked, String> {
    if let Some(file) = row_id.strip_prefix("autostart:") {
        if !units::autostart_honoured(env.runner) {
            return Err("This desktop does not start these entries, so a switch would do nothing.".into());
        }
        let personal = &env.paths.autostart_dir;
        let e = autostart::list(personal, env.system_autostart).into_iter().find(|e| e.file == file).ok_or("That start-up entry is no longer there.")?;
        if e.locked {
            return Err("The desktop needs this one, so it cannot be switched.".into());
        }
        if e.hidden == !on {
            return Err(format!("It is already {}.", word(on)));
        }
        return Ok(Checked { plan: Plan::Autostart { file: e.file, on }, label: e.name, links: vec![] });
    }
    if !row_id.starts_with("unit:") {
        return Err("That is not something Lunaris can switch.".into());
    }
    let row = rows_now(env).into_iter().find(|r| r.id == row_id).ok_or("That service is no longer listed.")?;
    if row.locked {
        return Err("The desktop needs this one, so it cannot be switched.".into());
    }
    if row.system_wide {
        return Err("The system switched this one on for everyone, so Lunaris cannot switch it from here.".into());
    }
    if row.no_setting {
        return Err(NO_SETTING.into());
    }
    if let Some(why) = row.no_switch {
        return Err(why);
    }
    if row.enabled == on {
        return Err(format!("It is already {}.", word(on)));
    }
    if row.units.is_empty() || !row.units.iter().all(|u| valid_unit_name(u) && !is_locked(u)) {
        return Err("That service has a name Lunaris will not hand to the system.".into());
    }
    let links = link_recs(&row);
    Ok(Checked { plan: Plan::Units { row_id: row.id.clone(), on, units: row.units }, label: row.label, links })
}

/// What the system says now: on or off. For service units this is the whole switch:
/// on only when every unit of it is listed, off as soon as none is.
fn state_now(row_id: &str, units: &[String], want_on: bool, env: &Env) -> bool {
    if let Some(file) = row_id.strip_prefix("autostart:") {
        return autostart::list(&env.paths.autostart_dir, env.system_autostart).into_iter().find(|e| e.file == file).is_some_and(|e| !e.hidden);
    }
    let Some(r) = rows_now(env).into_iter().find(|r| r.id == row_id) else { return false };
    if want_on { r.enabled && units.iter().all(|u| r.units.contains(u)) } else { r.enabled && units.iter().any(|u| r.units.contains(u)) }
}

fn row_id_of(plan: &Plan) -> String {
    match plan {
        Plan::Units { row_id, .. } => row_id.clone(),
        Plan::Autostart { file, .. } => format!("autostart:{file}"),
    }
}

fn describe(plan: &Plan) -> String {
    match plan {
        Plan::Units { on, units, .. } => systemctl_argv(*on, units).join(" "),
        Plan::Autostart { file, on } => {
            if *on {
                format!("Remove Hidden=true from ~/.config/autostart/{file}")
            } else {
                format!("Write Hidden=true into ~/.config/autostart/{file}")
            }
        }
    }
}

fn log_note(logged: &std::io::Result<()>) -> &'static str {
    if logged.is_err() { " The action log could not be written." } else { "" }
}

impl Switcher {
    pub fn preview(&self, row_id: &str, on: bool, env: &Env) -> Result<SwitchPreview, String> {
        let Checked { plan, label, .. } = check(row_id, on, env)?;
        let units = match &plan {
            Plan::Units { units, .. } => units.clone(),
            Plan::Autostart { file, .. } => vec![file.clone()],
        };
        let command = describe(&plan);
        let mut effect = TAKES_EFFECT.to_string();
        // Said where one may doubt it: the file is not one of the owner's own.
        let own = env.paths.home.join(".config/systemd/user");
        if matches!(&plan, Plan::Units { on: false, units, .. } if units.iter().any(|u| !own.join(u).is_file())) {
            effect.push(' ');
            effect.push_str(STAYS_LISTED);
        }
        let Some(t) = token() else { return Err("Lunaris could not make a safe request code, so it will not switch anything.".into()) };
        let mut g = lock(&self.pending);
        g.retain(|_, v| v.at.elapsed() < TOKEN_LIFE);
        if g.len() >= MAX_PENDING {
            return Err("Too many pending requests. Try again in a moment.".into());
        }
        g.insert(t.clone(), Pending { plan, label: label.clone(), at: Instant::now() });
        Ok(SwitchPreview { token: t, label, on, units, command, effect })
    }

    /// Takes the token (good once, even if this then fails), looks again, switches,
    /// reads the result back, logs. A confirm that fails also drops the older Undo:
    /// Undo only ever refers to the last change that really happened.
    pub fn confirm(&self, tok: &str, env: &Env, now: i64) -> Result<Switched, String> {
        let pending = lock(&self.pending).remove(tok);
        *lock(&self.last) = None;
        let Some(p) = pending.filter(|p| p.at.elapsed() < TOKEN_LIFE) else {
            return Err("That request has expired. Switch it again.".into());
        };
        let target = match &p.plan {
            Plan::Units { units, .. } => units.join(" "),
            Plan::Autostart { file, .. } => file.clone(),
        };
        let on = match &p.plan {
            Plan::Units { on, .. } | Plan::Autostart { on, .. } => *on,
        };
        let log = |ok: bool, message: String| actionlog::append(env.paths, &ActionEntry { time: now, action: "startup-switch".into(), target: target.clone(), freed_bytes: 0, ok, message });
        let refused = |m: String| {
            let logged = log(false, m.clone());
            Err(if logged.is_err() { format!("{m} The action log could not be written.") } else { m })
        };
        let fresh = match check(&row_id_of(&p.plan), on, env) {
            Ok(c) => c,
            Err(m) => return refused(m),
        };
        if fresh.plan != p.plan {
            return refused("That service changed since it was shown. Switch it again.".into());
        }
        let fresh_links = fresh.links.clone();
        let last = match &p.plan {
            Plan::Units { row_id, units, .. } => {
                let o = match env.runner.run(&systemctl_argv(on, units)) {
                    Ok(o) => o,
                    Err(_) => return refused("Lunaris could not start the program that makes the change.".into()),
                };
                if o.status != 0 {
                    let why = String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("").chars().take(160).collect::<String>();
                    return refused(format!("The system did not make the change. {why}").trim().to_string());
                }
                Last::Units { row_id: row_id.clone(), label: p.label.clone(), units: units.clone(), was_on: !on, links: fresh.links }
            }
            Plan::Autostart { file, .. } => match autostart::set_hidden(&env.paths.autostart_dir, env.system_autostart, file, !on) {
                Ok(reverse) => Last::Autostart { label: p.label.clone(), reverse, was_on: !on },
                Err(m) => return refused(m),
            },
        };
        // Exit status 0 is not proof: ask the system what it lists now.
        let plan_units: &[String] = match &p.plan {
            Plan::Units { units, .. } => units,
            Plan::Autostart { .. } => &[],
        };
        let now_state = state_now(&row_id_of(&p.plan), plan_units, on, env);
        if now_state != on {
            // The owner's own link is gone but a system-wide one keeps it starting: say both.
            let own_link_gone = !on && !fresh_links.is_empty() && fresh_links.iter().any(|l| std::fs::symlink_metadata(&l.path).is_err());
            return refused(if own_link_gone {
                "Your own start-up link for it was removed, but the system still starts it for everyone, so it stays on.".to_string()
            } else {
                format!("The system still lists it as {}.", word(now_state))
            });
        }
        if !plan_units.is_empty() {
            remember(env, plan_units, on);
        }
        let done = format!("Switched {} for the next login", word(on));
        let logged = log(true, done.clone());
        *lock(&self.last) = Some(last);
        Ok(Switched { label: p.label, on, message: format!("{done}.{}", log_note(&logged)), undo_available: true })
    }

    /// Reverses the last switch that really happened in this run, once, and checks the result.
    pub fn undo(&self, env: &Env, now: i64) -> Result<Switched, String> {
        let Some(last) = lock(&self.last).take() else { return Err("There is nothing to undo.".into()) };
        let (label, target, was_on, row_id) = match &last {
            Last::Units { label, units, was_on, row_id, .. } => (label.clone(), units.join(" "), *was_on, row_id.clone()),
            Last::Autostart { label, reverse, was_on } => (label.clone(), reverse.file.clone(), *was_on, format!("autostart:{}", reverse.file)),
        };
        // True once the system was asked and the read-back is not what it was before: asking
        // again would not help, so Undo is not offered a second time.
        let mut give_up = false;
        let result: Result<(), String> = match &last {
            Last::Units { units, links, .. } => {
                if !units.iter().all(|u| valid_unit_name(u) && !is_locked(u)) {
                    Err("That service has a name Lunaris will not hand to the system.".to_string())
                } else {
                    match env.runner.run(&systemctl_argv(was_on, units)) {
                        Ok(o) if o.status == 0 => {
                            let now_state = state_now(&row_id, units, was_on, env);
                            if now_state != was_on {
                                give_up = true;
                                Err(format!("The system still lists it as {}. Undo is not offered again.", word(now_state)))
                            } else if was_on && !links_restored(links) {
                                give_up = true;
                                Err(format!("The service is on again, but not through exactly the same links as before. {} Undo is not offered again.", linked_now(&row_id, env)))
                            } else {
                                remember(env, units, was_on);
                                Ok(())
                            }
                        }
                        _ => Err("The system did not make the change.".to_string()),
                    }
                }
            }
            Last::Autostart { reverse, .. } => autostart::reverse(&env.paths.autostart_dir, reverse).and_then(|()| {
                let s = state_now(&row_id, &[], was_on, env);
                if s == was_on { Ok(()) } else { Err(format!("The system still lists it as {}.", word(s))) }
            }),
        };
        let message = match &result {
            Ok(()) => format!("Put back: switched {} again for the next login", word(was_on)),
            Err(m) => m.clone(),
        };
        let logged = actionlog::append(env.paths, &ActionEntry { time: now, action: "startup-undo".into(), target, freed_bytes: 0, ok: result.is_ok(), message: message.clone() });
        match result {
            Ok(()) => Ok(Switched { label, on: was_on, message: format!("{message}.{}", log_note(&logged)), undo_available: false }),
            Err(m) => {
                // The command itself failed, so nothing changed: keep it so the owner can try again.
                // A restore that ran but did not read back as before is not kept (one attempt).
                if !give_up {
                    *lock(&self.last) = Some(last);
                }
                Err(format!("{m}{}", log_note(&logged)))
            }
        }
    }

    /// What Undo would take back, for the window ("switched off example-updater").
    pub fn undo_label(&self) -> Option<String> {
        lock(&self.last).as_ref().map(Last::text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::{FakeRunner, Output, StreamHandle};
    use std::collections::{BTreeSet, HashMap};

    const FIX: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/startup");
    const UNITFILES: &str = include_str!("../../tests/fixtures/startup/unitfiles-user.txt");

    struct World {
        _d: tempfile::TempDir,
        paths: Paths,
        sys: PathBuf,
        mem: crate::hub::Shared,
    }

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            if e.path().is_dir() {
                copy_dir(&e.path(), &to.join(e.file_name()));
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }

    fn world() -> World {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths::under(d.path());
        let u = paths.home.join(".config/systemd/user");
        copy_dir(&Path::new(FIX).join("unitdir"), &u);
        copy_dir(&Path::new(FIX).join("wants"), &u);
        copy_dir(&Path::new(FIX).join("autostart-user"), &paths.autostart_dir);
        let sys = d.path().join("etc-autostart");
        copy_dir(&Path::new(FIX).join("autostart-system"), &sys);
        let mem = crate::hub::Shared::new(paths.clone(), crate::config::Config::default(), crate::config::State::default(), None);
        World { _d: d, paths, sys, mem }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        /// enable and disable do what they say
        Works,
        /// every call answers 0 and changes nothing
        NoEffect,
        /// disable works; enable answers 0 and changes nothing
        EnableNoEffect,
        /// enable brings the links back, but pointing somewhere else
        WrongTarget,
        /// every disable/enable answers 1
        Fails,
        /// disable removes the owner's links but the system still lists the unit as enabled
        SystemLink,
    }

    /// A service manager in miniature: the listing and the links in the owner's
    /// folders change when enable/disable "work".
    struct Toggle {
        home: PathBuf,
        mode: Mode,
        honoured: bool,
        off: Mutex<BTreeSet<String>>,
        removed: Mutex<HashMap<String, (PathBuf, Option<PathBuf>)>>,
        calls: Mutex<Vec<Vec<String>>>,
    }

    impl Toggle {
        fn new(w: &World, mode: Mode) -> Toggle {
            Toggle { home: w.paths.home.clone(), mode, honoured: false, off: Mutex::default(), removed: Mutex::default(), calls: Mutex::default() }
        }
        fn honoured(mut self) -> Toggle {
            self.honoured = true;
            self
        }
        fn calls(&self) -> Vec<Vec<String>> {
            self.calls.lock().unwrap().clone()
        }
        fn verb_calls(&self, verb: &str) -> Vec<Vec<String>> {
            self.calls().into_iter().filter(|c| c.get(2).is_some_and(|x| x == verb)).collect()
        }
        fn wants_link(&self, unit: &str) -> Vec<PathBuf> {
            let base = self.home.join(".config/systemd/user");
            std::fs::read_dir(&base).unwrap().flatten().filter(|d| d.file_name().to_string_lossy().ends_with(".wants")).map(|d| d.path().join(unit)).filter(|p| std::fs::symlink_metadata(p).is_ok()).collect()
        }
    }

    fn ok(out: &str) -> std::io::Result<Output> {
        Ok(Output { status: 0, stdout: out.as_bytes().to_vec(), stderr: vec![] })
    }

    impl Runner for Toggle {
        fn run(&self, argv: &[String]) -> std::io::Result<Output> {
            self.calls.lock().unwrap().push(argv.to_vec());
            let a: Vec<&str> = argv.iter().map(String::as_str).collect();
            match a.as_slice() {
                // Which of these names have a unit file, own or from a package.
                ["systemctl", "--user", "list-unit-files", "--no-legend", "--", names @ ..] => {
                    let there = |n: &&&str| self.home.join(".config/systemd/user").join(n).exists() || self.home.join("usr/lib/systemd/user").join(n).exists();
                    let text: String = names.iter().filter(there).map(|n| format!("{n} disabled enabled\n")).collect();
                    Ok(Output { status: i32::from(text.is_empty()), stdout: text.into_bytes(), stderr: vec![] })
                }
                ["systemctl", "--user", "list-unit-files", ..] => {
                    let off = self.off.lock().unwrap();
                    let kept: String = UNITFILES.lines().filter(|l| !off.contains(l.split_whitespace().next().unwrap_or(""))).map(|l| format!("{l}\n")).collect();
                    ok(&kept)
                }
                ["systemctl", "--user", "list-units", ..] if self.honoured => ok("app-x@autostart.service loaded active running X\n"),
                ["systemctl", "--user", "list-units", ..] | ["systemd-analyze", ..] => ok(""),
                ["systemctl", "--user", verb @ ("enable" | "disable"), "--", units @ ..] => {
                    if self.mode == Mode::Fails {
                        return Ok(Output { status: 1, stdout: vec![], stderr: b"Failed to disable unit: boom\nmore".to_vec() });
                    }
                    if self.mode == Mode::NoEffect || (self.mode == Mode::EnableNoEffect && *verb == "enable") {
                        return ok("");
                    }
                    for u in units {
                        if *verb == "disable" {
                            if self.mode != Mode::SystemLink {
                                self.off.lock().unwrap().insert(u.to_string());
                            }
                            for p in self.wants_link(u) {
                                let t = std::fs::read_link(&p).ok();
                                std::fs::remove_file(&p).unwrap();
                                self.removed.lock().unwrap().insert(u.to_string(), (p, t));
                            }
                        } else {
                            self.off.lock().unwrap().remove(*u);
                            let back = self.removed.lock().unwrap().remove(*u);
                            let (path, target) = back.unwrap_or_else(|| (self.home.join(".config/systemd/user/default.target.wants").join(u), None));
                            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                            match (target, self.mode) {
                                (Some(_), Mode::WrongTarget) => std::os::unix::fs::symlink("/dev/null", &path).unwrap(),
                                (Some(t), _) => std::os::unix::fs::symlink(t, &path).unwrap(),
                                (None, _) => drop(std::fs::File::create(&path).unwrap()),
                            }
                        }
                    }
                    ok("")
                }
                _ => Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no fake reply")),
            }
        }

        fn stream(&self, _argv: &[String]) -> std::io::Result<StreamHandle> {
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no stream"))
        }
    }

    fn log_lines(w: &World) -> Vec<ActionEntry> {
        std::fs::read_to_string(actionlog::log_path(&w.paths)).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    /// The runner variant that answers like `base()` did: a static listing, no honoured autostart.
    fn static_runner() -> FakeRunner {
        FakeRunner::new().reply(&["systemctl", "--user", "list-unit-files"], 0, UNITFILES.as_bytes(), b"").reply(&["systemd-analyze"], 0, b"", b"").reply(&["systemctl", "--user", "list-units"], 0, b"", b"")
    }

    #[test]
    fn switch_argv_is_exact() {
        let u = vec!["a.timer".to_string(), "a@1.path".to_string()];
        assert_eq!(systemctl_argv(false, &u), ["systemctl", "--user", "disable", "--", "a.timer", "a@1.path"]);
        assert_eq!(systemctl_argv(true, &u)[2], "enable");
    }

    #[test]
    fn preview_names_the_units_and_the_exact_command_and_confirm_runs_it() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let p = sw.preview("unit:example-fixer", false, &env).unwrap();
        assert_eq!(p.units, vec!["example-fixer.timer", "example-fixer.path"]);
        assert_eq!(p.command, "systemctl --user disable -- example-fixer.timer example-fixer.path");
        assert_eq!(p.effect, "This takes effect the next time you log in. It does not stop it now.");
        assert!(r.verb_calls("disable").is_empty(), "a preview changes nothing");
        let d = sw.confirm(&p.token, &env, 100).unwrap();
        assert!(d.undo_available);
        assert_eq!(sw.undo_label().as_deref(), Some("switched off example-fixer"));
        assert_eq!(r.verb_calls("disable"), vec![systemctl_argv(false, &p.units)]);
        let log = log_lines(&w);
        assert_eq!((log.len(), log[0].ok, log[0].action.as_str()), (1, true, "startup-switch"));
        assert!(log[0].target.contains("example-fixer.timer"));
    }

    #[test]
    fn a_token_is_good_once_and_unknown_tokens_do_nothing() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let p = sw.preview("unit:example-fixer", false, &env).unwrap();
        sw.confirm(&p.token, &env, 1).unwrap();
        assert!(sw.confirm(&p.token, &env, 2).unwrap_err().contains("expired"));
        assert!(sw.confirm("00", &env, 3).is_err());
        assert_eq!(r.verb_calls("disable").len(), 1);
    }

    #[test]
    fn a_token_that_failed_is_still_spent_and_there_is_no_undo() {
        let w = world();
        let r = Toggle::new(&w, Mode::Fails);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let p = sw.preview("unit:example-fixer", false, &env).unwrap();
        let e = sw.confirm(&p.token, &env, 1).unwrap_err();
        assert!(e.contains("did not make the change") && e.contains("boom") && !e.contains("more"), "{e}");
        assert!(sw.undo_label().is_none());
        assert_eq!(sw.undo(&env, 2).unwrap_err(), "There is nothing to undo.");
        assert!(sw.confirm(&p.token, &env, 3).is_err());
        let log = log_lines(&w);
        assert_eq!((log.len(), log[0].ok), (1, false));
    }

    #[test]
    fn exit_status_zero_is_not_proof_the_system_is_read_back() {
        let w = world();
        let r = Toggle::new(&w, Mode::NoEffect);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let p = sw.preview("unit:example-fixer", false, &env).unwrap();
        let e = sw.confirm(&p.token, &env, 1).unwrap_err();
        assert_eq!(e, "The system still lists it as on.");
        assert!(sw.undo_label().is_none(), "no Undo for a change that did not happen");
        let log = log_lines(&w);
        assert_eq!((log.len(), log[0].ok, log[0].message.as_str()), (1, false, "The system still lists it as on."));
        // and the other way round: asked to switch on, still off
        let p = sw.preview("unit:example-off", true, &env).unwrap();
        assert_eq!(sw.confirm(&p.token, &env, 2).unwrap_err(), "The system still lists it as off.");
    }

    fn restart(w: &World) -> crate::hub::Shared {
        crate::hub::Shared::new(w.paths.clone(), crate::config::Config::default(), crate::config::load_state(&w.paths), None)
    }

    #[test]
    fn a_switched_off_pair_is_switched_on_together_without_undo() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let off = sw.preview("unit:example-fixer", false, &env).unwrap();
        sw.confirm(&off.token, &env, 1).unwrap();
        // A new Switcher: no Undo in memory.
        let sw2 = Switcher::default();
        let on = sw2.preview("unit:example-fixer", true, &env).unwrap();
        assert_eq!(on.units, vec!["example-fixer.timer", "example-fixer.path"]);
        assert_eq!(on.command, "systemctl --user enable -- example-fixer.timer example-fixer.path");
        sw2.confirm(&on.token, &env, 2).unwrap();
        assert_eq!(r.verb_calls("enable"), vec![systemctl_argv(true, &on.units)]);
        for u in &on.units {
            assert!(!r.wants_link(u).is_empty(), "{u} is on again");
        }
    }

    #[test]
    fn one_of_a_pair_coming_on_is_not_on() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let p = sw.preview("unit:example-fixer", false, &env).unwrap();
        sw.confirm(&p.token, &env, 1).unwrap();
        let wants = w.paths.home.join(".config/systemd/user/timers.target.wants");
        std::fs::create_dir_all(&wants).unwrap();
        drop(std::fs::File::create(wants.join("example-fixer.timer")).unwrap());
        r.off.lock().unwrap().remove("example-fixer.timer");
        let both = vec!["example-fixer.timer".to_string(), "example-fixer.path".to_string()];
        assert!(!state_now("unit:example-fixer", &both, true, &env), "only the timer is on");
        assert!(state_now("unit:example-fixer", &both, false, &env), "off needs both gone");
    }

    #[test]
    fn a_switched_off_numbered_copy_stays_listed_across_a_restart_and_switches_back_on() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let p = sw.preview("unit:example-runner@a1", false, &env).unwrap();
        assert!(p.effect.contains("It stays in this list as switched off, so you can switch it back on here."));
        assert!(!sw.preview("unit:example-fixer", false, &env).unwrap().effect.contains("stays in this list"));
        sw.confirm(&p.token, &env, 1).unwrap();
        assert_eq!(crate::config::load_state(&w.paths).startup_off_instances, vec!["example-runner@a1.service"]);
        // A restart: fresh memory from the same state file, new switcher (no Undo).
        let mem2 = restart(&w);
        let env2 = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &mem2 };
        let info = crate::startup::info(&w.paths, &r, &w.sys, &mem2, None);
        let row = info.services.iter().find(|x| x.id == "unit:example-runner@a1").expect("still listed");
        assert!(!row.enabled && row.units == vec!["example-runner@a1.service"]);
        let sw2 = Switcher::default();
        let on = sw2.preview("unit:example-runner@a1", true, &env2).unwrap();
        assert_eq!(on.command, "systemctl --user enable -- example-runner@a1.service");
        assert!(!on.effect.contains("stays in this list"));
        sw2.confirm(&on.token, &env2, 2).unwrap();
        assert!(crate::config::load_state(&w.paths).startup_off_instances.is_empty());
        let info = crate::startup::info(&w.paths, &r, &w.sys, &mem2, None);
        assert!(info.services.iter().find(|x| x.id == "unit:example-runner@a1").unwrap().enabled);
    }

    #[test]
    fn a_remembered_copy_found_enabled_is_forgotten_and_bad_names_are_dropped_on_load() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works);
        let st = crate::config::State {
            startup_off_instances: vec!["example-runner@a2.service".into(), "-x@1.service".into(), "a b@1.service".into(), "removed.service".into(), "x@.service".into()],
            ..Default::default()
        };
        crate::config::save_state(&w.paths, &st).unwrap();
        let mem = restart(&w);
        assert_eq!(mem.instances(), vec!["example-runner@a2.service", "removed.service"]);
        // a2 is enabled (its link exists), so the page forgets it.
        let info = crate::startup::info(&w.paths, &r, &w.sys, &mem, None);
        assert!(info.services.iter().find(|x| x.id == "unit:example-runner@a2").unwrap().enabled);
        assert_eq!(mem.instances(), vec!["removed.service"]);
        assert_eq!(crate::config::load_state(&w.paths).startup_off_instances, vec!["removed.service"]);
        assert!(!info.services.iter().any(|x| x.id == "unit:removed"), "its package is gone, so there is nothing to switch on");
    }

    #[test]
    fn undo_of_a_switch_off_forgets_the_copy_and_undoing_a_switch_on_remembers_it() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let p = sw.preview("unit:example-runner@a1", false, &env).unwrap();
        sw.confirm(&p.token, &env, 1).unwrap();
        assert_eq!(w.mem.instances().len(), 1);
        sw.undo(&env, 2).unwrap();
        assert!(w.mem.instances().is_empty());
        let p = sw.preview("unit:example-runner@a1", false, &env).unwrap();
        sw.confirm(&p.token, &env, 3).unwrap();
        let on = sw.preview("unit:example-runner@a1", true, &env).unwrap();
        sw.confirm(&on.token, &env, 4).unwrap();
        assert!(w.mem.instances().is_empty());
        sw.undo(&env, 5).unwrap();
        assert_eq!(w.mem.instances(), vec!["example-runner@a1.service"]);
    }

    #[test]
    fn a_system_link_that_keeps_it_on_is_named_when_the_owners_link_was_removed() {
        let w = world();
        let r = Toggle::new(&w, Mode::SystemLink);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let p = sw.preview("unit:example-fixer", false, &env).unwrap();
        let e = sw.confirm(&p.token, &env, 1).unwrap_err();
        assert!(e.contains("Your own start-up link for it was removed") && e.contains("the system still starts it"), "{e}");
        assert!(sw.undo_label().is_none());
        let log = log_lines(&w);
        assert_eq!((log.len(), log[0].ok), (1, false));
    }

    #[test]
    fn expired_tokens_are_refused() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let p = sw.preview("unit:example-fixer", false, &env).unwrap();
        lock(&sw.pending).get_mut(&p.token).unwrap().at = Instant::now() - TOKEN_LIFE - Duration::from_secs(1);
        assert!(sw.confirm(&p.token, &env, 1).unwrap_err().contains("expired"));
    }

    #[test]
    fn locked_system_unknown_and_unchanged_rows_get_no_preview() {
        let w = world();
        let r = static_runner();
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        assert!(sw.preview("unit:xdg-example", false, &env).unwrap_err().contains("cannot be switched"));
        for sysrow in ["unit:example-updater", "unit:portal-example"] {
            let e = sw.preview(sysrow, false, &env).unwrap_err();
            assert!(e.contains("switched this one on for everyone"), "{e}");
        }
        assert!(sw.preview("unit:nothing-like-it", false, &env).unwrap_err().contains("no longer listed"));
        assert!(sw.preview("unit:example-fixer", true, &env).unwrap_err().contains("already on"));
        assert!(sw.preview("unit:example-off", false, &env).unwrap_err().contains("already off"));
        for bad in ["", "unit:", "unit:a b", "unit:--now", "other:x", "autostart:../x.desktop"] {
            assert!(sw.preview(bad, false, &env).is_err(), "{bad}");
        }
        assert!(lock(&sw.pending).is_empty());
    }

    #[test]
    fn locked_and_system_rows_are_refused_at_confirm_too() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        for (row, text) in [("unit:xdg-example", "cannot be switched"), ("unit:example-updater", "for everyone")] {
            let units = vec![format!("{}.service", row.trim_start_matches("unit:"))];
            lock(&sw.pending).insert("t".into(), Pending { plan: Plan::Units { row_id: row.into(), on: false, units }, label: "x".into(), at: Instant::now() });
            let e = sw.confirm("t", &env, 1).unwrap_err();
            assert!(e.contains(text), "{e}");
        }
        assert!(r.verb_calls("disable").is_empty());
        let log = log_lines(&w);
        assert_eq!((log.len(), log.iter().all(|l| !l.ok)), (2, true));
    }

    #[test]
    fn a_unit_that_vanishes_between_preview_and_confirm_is_reported_and_logged() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let p = sw.preview("unit:example-runner@a1", false, &env).unwrap();
        std::fs::remove_file(w.paths.home.join(".config/systemd/user/default.target.wants/example-runner@a1.service")).unwrap();
        let e = sw.confirm(&p.token, &env, 1).unwrap_err();
        assert!(e.contains("no longer listed"), "{e}");
        assert!(r.verb_calls("disable").is_empty());
        assert!(sw.undo_label().is_none());
        assert!(!log_lines(&w)[0].ok);
    }

    #[test]
    fn switching_on_then_undo_restores() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let p = sw.preview("unit:example-off", true, &env).unwrap();
        assert_eq!(p.command, "systemctl --user enable -- example-off.service");
        sw.confirm(&p.token, &env, 1).unwrap();
        assert_eq!(sw.undo_label().as_deref(), Some("switched on example-off"));
        let u = sw.undo(&env, 2).unwrap();
        assert!(!u.undo_available && !u.on);
        assert_eq!(r.verb_calls("disable"), vec![systemctl_argv(false, &["example-off.service".to_string()])]);
        assert!(sw.undo_label().is_none());
        let log = log_lines(&w);
        assert_eq!(log.iter().map(|l| l.action.as_str()).collect::<Vec<_>>(), vec!["startup-switch", "startup-undo"]);
        assert!(log.iter().all(|l| l.ok));
    }

    #[test]
    fn an_undo_that_does_not_read_back_as_before_is_offered_only_once() {
        let w = world();
        let r = Toggle::new(&w, Mode::EnableNoEffect);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let p = sw.preview("unit:example-fixer", false, &env).unwrap();
        sw.confirm(&p.token, &env, 1).unwrap();
        // enable answers 0 but the system still lists it as off: not undone, and said so
        let e = sw.undo(&env, 2).unwrap_err();
        assert_eq!(e, "The system still lists it as off. Undo is not offered again.");
        assert!(sw.undo_label().is_none(), "one attempt only");
        assert_eq!(sw.undo(&env, 3).unwrap_err(), "There is nothing to undo.");
        let log = log_lines(&w);
        assert!(!log[1].ok && log[1].action == "startup-undo");
    }

    #[test]
    fn a_failing_undo_command_keeps_the_undo() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let p = sw.preview("unit:example-fixer", false, &env).unwrap();
        sw.confirm(&p.token, &env, 1).unwrap();
        let bad = Toggle::new(&w, Mode::Fails);
        let env2 = Env { paths: &w.paths, system_autostart: &w.sys, runner: &bad, memory: &w.mem };
        assert!(sw.undo(&env2, 2).unwrap_err().contains("did not make the change"));
        assert!(sw.undo_label().is_some());
    }

    #[test]
    fn a_failed_confirm_drops_the_older_undo() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let p = sw.preview("unit:example-fixer", false, &env).unwrap();
        sw.confirm(&p.token, &env, 1).unwrap();
        assert!(sw.undo_label().is_some());
        let p2 = sw.preview("unit:example-runner@a1", false, &env).unwrap();
        let bad = Toggle::new(&w, Mode::Fails);
        let env2 = Env { paths: &w.paths, system_autostart: &w.sys, runner: &bad, memory: &w.mem };
        assert!(sw.confirm(&p2.token, &env2, 2).is_err());
        assert!(sw.undo_label().is_none(), "Undo only refers to the last change that happened");
        assert_eq!(sw.undo(&env, 3).unwrap_err(), "There is nothing to undo.");
    }

    #[test]
    fn undo_brings_back_the_same_links_or_says_it_did_not() {
        for (mode, same) in [(Mode::Works, true), (Mode::WrongTarget, false)] {
            let w = world();
            let wants = w.paths.home.join(".config/systemd/user/default.target.wants/example-runner@a1.service");
            std::fs::remove_file(&wants).unwrap();
            std::os::unix::fs::symlink("../example-runner@.service", &wants).unwrap();
            let r = Toggle::new(&w, mode);
            let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
            let sw = Switcher::default();
            let p = sw.preview("unit:example-runner@a1", false, &env).unwrap();
            sw.confirm(&p.token, &env, 1).unwrap();
            assert!(std::fs::symlink_metadata(&wants).is_err(), "the link is gone after the switch");
            let res = sw.undo(&env, 2);
            if same {
                res.unwrap();
                assert_eq!(std::fs::read_link(&wants).unwrap(), Path::new("../example-runner@.service"));
            } else {
                let e = res.unwrap_err();
                assert!(e.contains("not through exactly the same links"), "{e}");
                assert!(e.contains("It is linked from ~/.config/systemd/user/default.target.wants/example-runner@a1.service (pointing to /dev/null) now."), "says where it is linked now: {e}");
                assert!(e.contains("Undo is not offered again."));
                assert!(sw.undo_label().is_none(), "no endless Undo");
            }
        }
    }

    #[test]
    fn a_service_with_no_start_up_setting_gets_no_switch() {
        let w = world();
        std::fs::write(w.paths.home.join(".config/systemd/user/example-inert.service"), "[Service]\nExecStart=/bin/true\n[Install]\n").unwrap();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        assert_eq!(sw.preview("unit:example-inert", true, &env).unwrap_err(), "This service has no start-up setting, so switching it on would do nothing.");
        assert!(r.verb_calls("enable").is_empty());
    }

    /// A service that a package brought and the owner switched on: only its link is in the owner's folder.
    fn package_service(w: &World, unit: &str, text: &str, link: &str) -> PathBuf {
        let file = w.paths.system_units[0].join(unit);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, text).unwrap();
        let l = w.paths.home.join(".config/systemd/user").join(link).join(unit);
        std::fs::create_dir_all(l.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&file, &l).unwrap();
        l
    }

    #[test]
    fn a_package_service_stays_listed_when_off_and_switches_back_on_after_a_restart() {
        let w = world();
        let link = package_service(&w, "example-sync.service", "[Install]\nWantedBy=default.target\n", "default.target.wants");
        let before = std::fs::read_link(&link).unwrap();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let off = sw.preview("unit:example-sync", false, &env).unwrap();
        assert!(off.effect.contains(STAYS_LISTED), "{}", off.effect);
        sw.confirm(&off.token, &env, 1).unwrap();
        assert!(std::fs::symlink_metadata(&link).is_err());
        // Undo puts it back.
        sw.undo(&env, 2).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), before);
        assert!(w.mem.instances().is_empty());
        // Off again, a restart, and back on without an Undo.
        let off = sw.preview("unit:example-sync", false, &env).unwrap();
        sw.confirm(&off.token, &env, 3).unwrap();
        let mem2 = restart(&w);
        let env2 = Env { memory: &mem2, ..env };
        let info = crate::startup::info(&w.paths, &r, &w.sys, &mem2, None);
        let row = info.services.iter().find(|x| x.id == "unit:example-sync").expect("still listed");
        assert!(!row.enabled && row.no_switch.is_none());
        let sw2 = Switcher::default();
        let on = sw2.preview("unit:example-sync", true, &env2).unwrap();
        assert_eq!(on.command, "systemctl --user enable -- example-sync.service");
        sw2.confirm(&on.token, &env2, 4).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), before);
    }

    #[test]
    fn what_an_older_version_switched_off_comes_back_into_the_list_once() {
        let w = world();
        for u in ["example-sync.service", "example-mail.service", "example-back.service", "example-again.service"] {
            std::fs::remove_file(package_service(&w, u, "[Install]\nWantedBy=default.target\n", "default.target.wants")).unwrap();
        }
        // Of these the first version kept only the numbered copy in its memory; the log has them all.
        let lines = [
            ("startup-switch", "example-sync.service", true, "Switched off for the next login"),
            ("startup-switch", "example-mail.service", true, "Switched off for the next login"),
            ("startup-switch", "example-mail.service", false, "The service manager did not make the change."),
            ("startup-switch", "example-back.service", true, "Switched off for the next login"),
            ("startup-undo", "example-back.service", true, "Put back: switched on again for the next login"),
            ("startup-switch", "example-again.service", true, "Switched on for the next login"),
            ("startup-undo", "example-again.service", true, "Put back: switched off again for the next login"),
            ("startup-switch", "Example Chat.desktop", true, "Switched off for the next login"),
            ("startup-switch", "-x.service", true, "Switched off for the next login"),
            ("startup-switch", "example-gone.service", true, "Switched off for the next login"),
            ("trash", "example-hand.service", true, "Switched off for the next login"),
        ];
        for (i, (action, target, ok, message)) in lines.iter().enumerate() {
            actionlog::append(&w.paths, &ActionEntry { time: i as i64, action: action.to_string(), target: target.to_string(), freed_bytes: 0, ok: *ok, message: message.to_string() }).unwrap();
        }
        w.mem.set_instances(vec!["example-runner@a9.service".into()]);
        let r = Toggle::new(&w, Mode::Works);
        let info = crate::startup::info(&w.paths, &r, &w.sys, &w.mem, None);
        let off: Vec<&str> = info.services.iter().filter(|x| !x.enabled).map(|x| x.label.as_str()).collect();
        for u in ["example-sync", "example-mail", "example-again"] {
            assert!(off.contains(&u), "{u}: {off:?}");
        }
        assert!(!off.iter().any(|u| ["example-back", "example-gone", "example-hand"].contains(u)), "{off:?}");
        assert_eq!(w.mem.instances(), ["example-sync.service", "example-mail.service", "example-again.service", "example-gone.service", "example-runner@a9.service"]);
        // Once: what is forgotten later stays forgotten, also after a restart.
        let mem2 = restart(&w);
        mem2.set_instances(vec![]);
        crate::startup::info(&w.paths, &r, &w.sys, &mem2, None);
        assert!(mem2.instances().is_empty());
    }

    #[test]
    fn a_log_that_cannot_be_read_is_tried_again_and_a_service_that_is_on_is_left_out() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works);
        let log = actionlog::log_path(&w.paths);
        std::fs::create_dir_all(&log).unwrap(); // a folder where the file should be
        crate::startup::info(&w.paths, &r, &w.sys, &w.mem, None);
        std::fs::remove_dir(&log).unwrap();
        // Switched off with Lunaris, and on again without it.
        actionlog::append(&w.paths, &ActionEntry { time: 1, action: "startup-switch".into(), target: "example-fixer.timer example-off.service".into(), freed_bytes: 0, ok: true, message: "Switched off for the next login".into() }).unwrap();
        crate::startup::info(&w.paths, &r, &w.sys, &w.mem, None);
        assert_eq!(w.mem.instances(), ["example-off.service"]);
    }

    #[test]
    fn only_what_was_switched_off_is_switched_back_on() {
        // The timer is on; its service could start at login too, but the owner has that off.
        let w = world();
        std::fs::write(w.paths.home.join(".config/systemd/user/example-fixer.service"), "[Service]\nExecStart=/bin/true\n[Install]\nWantedBy=default.target\n").unwrap();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let off = sw.preview("unit:example-fixer", false, &env).unwrap();
        sw.confirm(&off.token, &env, 1).unwrap();
        let on = Switcher::default().preview("unit:example-fixer", true, &env).unwrap();
        assert_eq!(on.units, off.units);
        assert_eq!(on.units, ["example-fixer.timer", "example-fixer.path"]);
    }

    #[test]
    fn a_service_that_could_not_be_put_back_or_is_also_started_for_everyone_gets_no_switch() {
        let w = world();
        package_service(&w, "example-hand.service", "[Service]\nExecStart=/bin/true\n", "default.target.wants");
        package_service(&w, "example-both.service", "[Install]\nWantedBy=default.target\n", "default.target.wants");
        // The package itself starts this one for everyone, and the socket that triggers another one.
        let all = w.paths.system_units[0].join("default.target.wants");
        std::fs::create_dir_all(&all).unwrap();
        std::os::unix::fs::symlink("../example-both.service", all.join("example-both.service")).unwrap();
        std::os::unix::fs::symlink("../example-fixer.socket", all.join("example-fixer.socket")).unwrap();
        // The owner's own copy of a file, off, but started by the system's link all the same.
        std::os::unix::fs::symlink("../example-off.service", all.join("example-off.service")).unwrap();
        let r = Toggle::new(&w, Mode::Works);
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        assert!(sw.preview("unit:example-hand", false, &env).unwrap_err().contains("could not put back"));
        for id in ["unit:example-both", "unit:example-fixer"] {
            assert!(sw.preview(id, false, &env).unwrap_err().contains("for everyone"), "{id}");
        }
        assert!(sw.preview("unit:example-off", true, &env).unwrap_err().contains("for everyone"));
        assert!(r.verb_calls("disable").is_empty() && r.verb_calls("enable").is_empty());
        // The list "What changed" is made from stays as it was: no line about something that did not change.
        let quiet = units::user_units_checked(&w.paths, &r, &[]).unwrap();
        assert!(!quiet.iter().find(|x| x.id == "unit:example-off").unwrap().enabled);
    }

    #[test]
    fn autostart_not_honoured_offers_no_switch() {
        let w = world();
        let r = static_runner();
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let e = sw.preview("autostart:example-chat.desktop", false, &env).unwrap_err();
        assert!(e.contains("does not start these"), "{e}");
        assert!(!std::fs::read_to_string(w.paths.autostart_dir.join("example-chat.desktop")).unwrap().contains("Hidden"));
    }

    #[test]
    fn autostart_switch_when_honoured_writes_an_override_and_undo_removes_it() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works).honoured();
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        let sw = Switcher::default();
        let original = std::fs::read(w.sys.join("example-tray.desktop")).unwrap();
        let p = sw.preview("autostart:example-tray.desktop", false, &env).unwrap();
        assert!(p.command.contains("Hidden=true") && p.command.contains("~/.config/autostart/example-tray.desktop"));
        assert!(!w.paths.autostart_dir.join("example-tray.desktop").exists(), "preview writes nothing");
        sw.confirm(&p.token, &env, 1).unwrap();
        assert_eq!(sw.undo_label().as_deref(), Some("switched off Example Tray"));
        assert!(std::fs::read_to_string(w.paths.autostart_dir.join("example-tray.desktop")).unwrap().contains("Hidden=true"));
        assert_eq!(std::fs::read(w.sys.join("example-tray.desktop")).unwrap(), original);
        sw.undo(&env, 2).unwrap();
        assert!(!w.paths.autostart_dir.join("example-tray.desktop").exists());
        assert_eq!(log_lines(&w).len(), 2);
    }

    #[test]
    fn locked_autostart_entries_have_no_switch() {
        let w = world();
        let r = Toggle::new(&w, Mode::Works).honoured();
        let env = Env { paths: &w.paths, system_autostart: &w.sys, runner: &r, memory: &w.mem };
        assert!(Switcher::default().preview("autostart:at-spi-example.desktop", false, &env).unwrap_err().contains("cannot be switched"));
    }
}
