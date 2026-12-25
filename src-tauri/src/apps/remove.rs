//! Removing an app: system packages (with the helpers only it needed), Flatpak apps and the owner's
//! own launcher entries. Two steps. `preview` asks the package manager (no password) what would go,
//! checks every name on the list, and stores the plan with a single-use token. `confirm` takes only
//! the token, looks at everything again, and acts on the stored plan and nothing else.
//!
//! Safety rules this file keeps (each has a test):
//! - the row is read again at preview and at confirm; a locked row, an unreadable package record or a
//!   missing row refuses; the cached list is never trusted;
//! - every package on the list, helpers too, passes the protection rules one by one;
//! - the only elevated command is `elevate::pacman_remove_exact` on the stored names;
//! - the shared password gate is taken before the token is used up and held until the child exits;
//! - nothing is ever killed or timed out; exit 126/127 end the action with no second prompt.

use super::{fresh, pacdb, protect, App, Env, Origin, GONE, RECORDS_UNREADABLE};
use crate::elevate::{self, Outcome};
use crate::gate::{self, GateRefusal, PromptGate};
use crate::paths::Paths;
use crate::runner::{Output, Runner};
use crate::scan::models::{has_model_name, model_at, Models};
use crate::scan::NodeKind;
use crate::trashcan::{Env as TrashEnv, Trasher};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The label the shared password gate shows for this action.
pub const GATE_LABEL: &str = "Removing an app";
const ACT: &str = "app-remove";
const TOKEN_LIFE: Duration = Duration::from_secs(300);
/// A removal list longer than this gets an extra warning line.
pub const LONG_LIST: usize = 15;

pub const EXPIRED: &str = "That request has expired. Preview the removal again.";
pub const PM_BUSY: &str = "Another install or update is running. Try again when it has finished.";
pub const NEEDED: &str = "Other installed software needs this.";
const NO_ANSWER: &str = "Lunaris could not read the package manager's answer, so nothing was prepared.";
const NO_ASK: &str = "Lunaris could not ask the package manager, so nothing was prepared.";

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PlanPkg {
    pub name: String,
    pub size: Option<u64>,
    pub is_helper: bool,
    /// Installed packages (not in this plan) that list this one as an optional extra. Information only.
    pub optional_for: Vec<String>,
}

/// Which installed packages outside the plan only suggest `name` (at most 20, sorted).
fn optional_users(db: &pacdb::Db, plan: &[String], name: &str) -> Vec<String> {
    let mut v: Vec<String> = db.pkgs.values().filter(|p| !plan.contains(&p.name) && p.optdepends.iter().any(|o| o == name)).map(|p| p.name.clone()).collect();
    v.truncate(20);
    v
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PlanKind {
    System,
    Flatpak,
    Personal,
}

#[derive(Clone, Debug, Serialize)]
pub struct RemovePlan {
    pub token: String,
    pub app_id: String,
    pub app_name: String,
    pub kind: PlanKind,
    /// The app first, then its helpers.
    pub packages: Vec<PlanPkg>,
    pub total: u64,
    /// Installed packages that only suggest this one (information only).
    pub suggested_by: Vec<String>,
    pub warnings: Vec<String>,
    /// Plain lines about what stays (shared Flatpak parts, the program a launcher points to).
    pub notes: Vec<String>,
    /// What will run, shown as text.
    pub command_words: String,
    pub asks_password: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "kind", content = "t", rename_all = "snake_case")]
pub enum RemoveOutcome {
    Done { removed: Vec<String>, snapshot_note: bool },
    PromptClosed,
    PasswordNotAccepted,
    /// The system differs from the preview: nothing was removed; preview again.
    Changed,
    Busy(String),
    Refused(String),
}

enum Target {
    System { names: Vec<String> },
    /// `reference` is what `flatpak uninstall` gets: the id, or `id/arch/branch` when the list said so. `name` is only for
    /// the action log, where the id alone would say little.
    Flatpak { name: String, id: String, install: String, reference: String },
    Personal { file: String },
}

struct Stored {
    at: Instant,
    app_id: String,
    target: Target,
    /// The names folders left behind are looked for under (the app's own, never a helper's).
    leftover_names: Vec<String>,
}

/// What `preview` and `confirm` need from the machine; all injected so tests use temp folders.
pub struct Ctx<'a> {
    pub env: &'a Env,
    pub runner: &'a dyn Runner,
    /// Programs running right now.
    pub running: &'a [PathBuf],
    pub paths: &'a Paths,
    /// `hub::Shared::removal_gate`: refuses while the settings could not be read.
    pub removal_gate: &'a dyn Fn() -> Result<(), String>,
    pub trasher: &'a dyn Trasher,
    pub trash_env: &'a TrashEnv,
    pub now_s: i64,
}

/// The one live plan, and which apps were removed in this session (for the leftovers step).
pub struct Remover {
    life: Duration,
    pending: Mutex<Option<(String, Stored)>>,
    removed: Mutex<HashMap<String, Vec<String>>>,
}

impl Default for Remover {
    fn default() -> Self {
        Remover::with_life(TOKEN_LIFE)
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `pacman -Qq -- <name>`: Some(true) installed, Some(false) not installed, None when it could not be asked.
fn installed(runner: &dyn Runner, name: &str) -> Option<bool> {
    if !elevate::valid_package_name(name) {
        return Some(false);
    }
    let argv: Vec<String> = ["pacman", "-Qq", "--", name].iter().map(|s| s.to_string()).collect();
    let o = runner.run_c_locale(&argv).ok()?;
    if o.status == 0 {
        Some(String::from_utf8_lossy(&o.stdout).trim() == name)
    } else if String::from_utf8_lossy(&o.stderr).contains("was not found") {
        Some(false)
    } else {
        None
    }
}

/// Reverse-DNS characters only, with at least one dot; never something that could pass for an option.
pub fn valid_flatpak_id(id: &str) -> bool {
    let ok = id.len() <= 200 && id.contains('.') && !id.starts_with(['.', '-']) && !id.ends_with('.') && !id.contains("..");
    ok && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// A Flatpak reference: the app id, or `id/arch/branch`.
pub fn valid_flatpak_ref(r: &str) -> bool {
    let seg = |x: &str| !x.is_empty() && x.len() <= 64 && !x.starts_with('-') && x.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    let parts: Vec<&str> = r.split('/').collect();
    match parts.as_slice() {
        [id] => valid_flatpak_id(id),
        [id, arch, branch] => valid_flatpak_id(id) && seg(arch) && seg(branch),
        _ => false,
    }
}

pub const MULTI_VERSION: &str = "More than one version of this app is installed; remove it with the Flatpak tool.";

/// The one installed reference of this app id. Refuses when the id is installed more than once
/// (several branches, or both for the system and for the owner), so the removal can only mean one thing.
fn flatpak_ref(runner: &dyn Runner, id: &str, install: &str) -> Result<String, String> {
    let super::flatpak::Listing::Apps(list) = super::flatpak::list(runner) else { return Err("Lunaris could not read the Flatpak list.".into()) };
    let mut same = list.iter().filter(|f| f.id == id);
    let (Some(f), None) = (same.next(), same.next()) else {
        return Err(if list.iter().any(|f| f.id == id) { MULTI_VERSION.to_string() } else { GONE.to_string() });
    };
    if f.installation != install {
        return Err(GONE.into());
    }
    let reference = if f.arch.is_empty() || f.branch.is_empty() { id.to_string() } else { format!("{id}/{}/{}", f.arch, f.branch) };
    if valid_flatpak_ref(&reference) { Ok(reference) } else { Err("That is not a Flatpak reference Lunaris can pass on.".into()) }
}

/// `flatpak uninstall` as the owner: no `pkexec`; Flatpak may show its own prompt.
pub fn flatpak_uninstall_argv(reference: &str, install: &str) -> Result<Vec<String>, String> {
    if !valid_flatpak_ref(reference) {
        return Err("That is not a Flatpak app id Lunaris can pass on.".into());
    }
    let place = match install {
        "system" => "--system",
        "user" => "--user",
        _ => return Err("Lunaris could not tell whether this Flatpak app is installed for the system or only for you.".into()),
    };
    Ok(["flatpak", "uninstall", "--noninteractive", "-y", place, "--", reference].iter().map(|s| s.to_string()).collect())
}

/// What the package manager printed for `pacman -Rs --print --print-format %n -- <pkg>`: one bare name
/// per line, nothing else. Any other line refuses the whole answer. A non-zero exit means the
/// removal would break something (the lines are then explanations, not names).
pub fn parse_print(o: &Output) -> Result<Vec<String>, String> {
    let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    if o.status != 0 {
        let all = format!("{out}\n{err}").to_lowercase();
        return Err(if all.contains("required by") || all.contains("breaks dependency") { NEEDED.to_string() } else { format!("{NO_ANSWER} ({})", super::clean_text(&err, 120)) });
    }
    let text = std::str::from_utf8(&o.stdout).map_err(|_| NO_ANSWER.to_string())?;
    let body = text.strip_suffix('\n').unwrap_or(text);
    let names: Vec<String> = body.split('\n').map(str::to_string).collect();
    let mut seen = HashSet::new();
    if body.is_empty() || names.iter().any(|n| !elevate::valid_package_name(n) || !seen.insert(n.clone())) {
        return Err(NO_ANSWER.to_string());
    }
    Ok(names)
}

/// Fresh facts about the package database, for the protection rules (this page's, and the package row of Clean up).
pub(crate) struct Facts {
    db: pacdb::Db,
    required_by: HashMap<String, Vec<String>>,
    base: BTreeSet<String>,
    desktop_pkgs: BTreeSet<String>,
    running_pkgs: HashSet<String>,
    lunaris_pkg: Option<String>,
}

impl Facts {
    pub(crate) fn read(env: &Env, running: &[PathBuf]) -> Facts {
        let mut db = pacdb::read(&env.pacman_db);
        let mut wanted: HashSet<String> = env.desktop_programs.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        wanted.extend(running.iter().map(|p| p.to_string_lossy().into_owned()));
        wanted.extend(env.self_exe.iter().map(|p| p.to_string_lossy().into_owned()));
        let owners = db.owners_of(&wanted);
        let owner = |p: &PathBuf| owners.get(&*p.to_string_lossy()).cloned();
        Facts {
            required_by: db.required_by(),
            base: db.base_set(),
            desktop_pkgs: env.desktop_programs.iter().filter_map(owner).collect(),
            running_pkgs: running.iter().filter_map(owner).collect(),
            lunaris_pkg: env.self_exe.as_ref().and_then(owner),
            db,
        }
    }

    /// Every record was read: only then can the rules be relied on.
    pub(crate) fn trusted(&self) -> bool {
        self.db.unreadable == 0 && !self.db.pkgs.is_empty()
    }

    /// There is a record of a package of this name.
    pub(crate) fn knows(&self, name: &str) -> bool {
        self.db.pkgs.contains_key(name)
    }

    /// Whether the package put an AI model file on the computer (one that is gone by now does not count).
    pub(crate) fn models(&self, name: &str) -> Models {
        let gone = |f: &PathBuf| std::fs::symlink_metadata(f).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        let seen: Vec<Models> = self.db.files_of(name).iter().filter(|f| has_model_name(f) && !gone(f)).map(|f| model_at(f)).collect();
        *[Models::Some, Models::CannotTell].iter().find(|m| seen.contains(m)).unwrap_or(&Models::None)
    }

    /// Why this one package may not be removed, if so. A helper is by definition not needed by
    /// other software once the app is gone, so for helpers only the "needed by" rule is skipped
    /// (the package manager's own list already left out anything something else needs).
    pub(crate) fn refusal(&self, name: &str, is_helper: bool) -> Option<&'static str> {
        if name == "lunaris" || self.lunaris_pkg.as_deref() == Some(name) {
            return Some(protect::LUNARIS_ITSELF);
        }
        if self.running_pkgs.contains(name) {
            return Some(protect::CLOSE_FIRST);
        }
        let needed: &[String] = if is_helper { &[] } else { self.required_by.get(name).map_or(&[], Vec::as_slice) };
        protect::protected_reason(name, needed, &self.base, &self.desktop_pkgs)
    }
}

fn refused_name(name: &str, why: &str) -> String {
    format!("{name} cannot be removed: {why}. Nothing was prepared.")
}

impl Remover {
    pub fn with_life(life: Duration) -> Remover {
        Remover { life, pending: Mutex::default(), removed: Mutex::default() }
    }

    /// The names folders may be left under, for an app removed in this session (never from the window).
    pub fn removed_names(&self, app_id: &str) -> Option<Vec<String>> {
        lock(&self.removed).get(app_id).cloned()
    }

    fn put(&self, s: Stored) -> Option<String> {
        let t = super::new_token()?;
        *lock(&self.pending) = Some((t.clone(), s));
        Some(t)
    }

    /// What the stored plan would remove, for the log line of a refusal that comes before the token is used.
    fn shown(&self, token: &str) -> Option<String> {
        lock(&self.pending).as_ref().filter(|(t, _)| t == token).map(|(_, s)| match &s.target {
            Target::System { names } => names.join(" "),
            Target::Flatpak { name, reference, .. } => format!("{name} ({reference})"),
            Target::Personal { file } => file.clone(),
        })
    }

    fn fresh_token(&self, token: &str) -> bool {
        lock(&self.pending).as_ref().is_some_and(|(t, s)| t == token && s.at.elapsed() < self.life)
    }

    fn take(&self, token: &str) -> Option<Stored> {
        let mut g = lock(&self.pending);
        match g.take() {
            Some((t, s)) if t == token => (s.at.elapsed() < self.life).then_some(s),
            other => {
                *g = other;
                None
            }
        }
    }

    /// Reads the row again; refuses a missing row, unreadable package records and any lock.
    fn vet(app_id: &str, cx: &Ctx) -> Result<App, String> {
        let (app, trust) = fresh(app_id, cx.env, cx.runner, cx.running, cx.now_s)?;
        if !trust {
            return Err(format!("{RECORDS_UNREADABLE}, so removing apps is switched off."));
        }
        if let Some(why) = &app.locked {
            return Err(format!("{why}. Lunaris will not remove this."));
        }
        Ok(app)
    }

    pub fn preview(&self, app_id: &str, cx: &Ctx) -> Result<RemovePlan, String> {
        (cx.removal_gate)()?;
        let app = Self::vet(app_id, cx)?;
        let (plan, stored) = match app.origin {
            Origin::System | Origin::BigPackage => preview_system(&app, cx)?,
            Origin::Flatpak => preview_flatpak(&app, cx)?,
            Origin::Personal => preview_personal(&app, cx)?,
            Origin::Game => return Err(protect::MANAGED_BY_STEAM.to_string()),
        };
        let token = self.put(stored).ok_or("Lunaris could not make a safe request code, so nothing was prepared.")?;
        Ok(RemovePlan { token, ..plan })
    }

    /// Acts only on the stored plan. Order: the settings lock, the token (looked at, not used up), the
    /// shared password gate, then the token is used up; from there every outcome is logged.
    pub fn confirm(&self, token: &str, gate: &PromptGate, cx: &Ctx) -> RemoveOutcome {
        let log = |target: String, ok: bool, message: String| super::log_action(cx.paths, ACT, target, 0, ok, message);
        if let Err(e) = (cx.removal_gate)() {
            log(self.shown(token).unwrap_or_else(|| "(settings)".into()), false, format!("Refused. {e}"));
            return RemoveOutcome::Refused(e);
        }
        if !self.fresh_token(token) {
            log("(request not found)".into(), false, format!("Refused. {EXPIRED}"));
            return RemoveOutcome::Refused(EXPIRED.into());
        }
        // Held until this function returns, so until the child has ended.
        let _guard = match gate.try_begin(GATE_LABEL) {
            Ok(g) => g,
            Err(GateRefusal::Busy(h)) => {
                let t = gate::busy_text(h);
                log(self.shown(token).unwrap_or_else(|| "(waiting)".into()), false, format!("Refused. {t}"));
                return RemoveOutcome::Busy(t);
            }
            Err(GateRefusal::Closing) => {
                log(self.shown(token).unwrap_or_else(|| "(closing)".into()), false, format!("Refused. {}", crate::lifecycle::CLOSING));
                return RemoveOutcome::Refused(crate::lifecycle::CLOSING.into());
            }
        };
        let Some(plan) = self.take(token) else {
            log("(request not found)".into(), false, format!("Refused. {EXPIRED}"));
            return RemoveOutcome::Refused(EXPIRED.into());
        };
        let (shown, outcome) = match &plan.target {
            Target::System { names } => (names.join(" "), run_system(&plan, names, cx)),
            Target::Flatpak { name, id, install, reference } => (format!("{name} ({id})"), run_flatpak(&plan, id, install, reference, cx)),
            Target::Personal { file } => (file.clone(), run_personal(&plan, file, cx)),
        };
        let (ok, message) = match &outcome {
            RemoveOutcome::Done { removed, .. } => (true, format!("Removed: {}", removed.join(" "))),
            RemoveOutcome::PromptClosed => (false, "The password window was closed. Nothing was removed.".into()),
            RemoveOutcome::PasswordNotAccepted => (false, "The password was not accepted. Nothing was removed.".into()),
            RemoveOutcome::Changed => (false, "Refused. Something changed since the preview.".into()),
            RemoveOutcome::Busy(t) | RemoveOutcome::Refused(t) => (false, format!("Refused. {t}")),
        };
        log(shown, ok, message);
        if let RemoveOutcome::Done { removed, .. } = &outcome {
            let app_gone = match &plan.target {
                Target::System { names } => removed.contains(&names[0]),
                // A launcher entry is not the program: its folders belong to something still installed.
                Target::Personal { .. } => false,
                Target::Flatpak { .. } => true,
            };
            if app_gone {
                lock(&self.removed).insert(plan.app_id.clone(), plan.leftover_names.clone());
            }
        }
        outcome
    }
}

fn preview_system(app: &App, cx: &Ctx) -> Result<(RemovePlan, Stored), String> {
    let pkg = app.package.clone().ok_or("Lunaris could not tell which package this is.")?;
    if !elevate::valid_package_name(&pkg) {
        return Err("That package name is not one Lunaris can pass on.".into());
    }
    let ask: Vec<String> = ["pacman", "-Rs", "--print", "--print-format", "%n", "--", &pkg].iter().map(|s| s.to_string()).collect();
    let o = cx.runner.run_c_locale(&ask).map_err(|_| NO_ASK.to_string())?;
    let mut names = parse_print(&o)?;
    // The app first, then its helpers in the order the package manager gave them.
    let at = names.iter().position(|n| *n == pkg).ok_or(NO_ANSWER)?;
    let first = names.remove(at);
    names.insert(0, first);
    for n in &names {
        match installed(cx.runner, n) {
            Some(true) => {}
            Some(false) => return Err(format!("{n} is not installed any more. Read the list again.")),
            None => return Err(NO_ASK.into()),
        }
    }
    let facts = Facts::read(cx.env, cx.running);
    for (i, n) in names.iter().enumerate() {
        if let Some(why) = facts.refusal(n, i > 0) {
            return Err(refused_name(n, why));
        }
    }
    let mut packages = Vec::new();
    for (i, n) in names.iter().enumerate() {
        let p = facts.db.pkgs.get(n).ok_or_else(|| format!("{n} is not in the package records. Read the list again."))?;
        packages.push(PlanPkg { name: n.clone(), size: Some(p.size), is_helper: i > 0, optional_for: optional_users(&facts.db, &names, n) });
    }
    let argv = elevate::pacman_remove_exact(&names).map_err(|e| match e {
        elevate::ElevateError::TooMany(_) => "This would remove far too many packages for Lunaris to do in one go. Nothing was prepared.".to_string(),
        _ => "Lunaris could not build a safe command for this list.".to_string(),
    })?;
    let mut suggested_by: Vec<String> = facts.db.pkgs.values().filter(|p| !names.contains(&p.name) && p.optdepends.contains(&pkg)).map(|p| p.name.clone()).collect();
    suggested_by.truncate(20);
    let mut warnings = Vec::new();
    if names.len() > LONG_LIST {
        warnings.push(format!("This removes {} packages, more than usual. Read the whole list before you go on.", names.len()));
    }
    let total = packages.iter().filter_map(|p| p.size).sum();
    let plan = RemovePlan {
        token: String::new(),
        app_id: app.id.clone(),
        app_name: app.name.clone(),
        kind: PlanKind::System,
        packages,
        total,
        suggested_by,
        warnings,
        notes: vec![],
        command_words: argv.join(" "),
        asks_password: true,
    };
    let stored = Stored { at: Instant::now(), app_id: app.id.clone(), leftover_names: vec![pkg], target: Target::System { names } };
    Ok((plan, stored))
}

fn preview_flatpak(app: &App, cx: &Ctx) -> Result<(RemovePlan, Stored), String> {
    let id = app.flatpak_id.clone().ok_or("Lunaris could not tell which Flatpak app this is.")?;
    let install = app.flatpak_install.clone().unwrap_or_default();
    let reference = flatpak_ref(cx.runner, &id, &install)?;
    let argv = flatpak_uninstall_argv(&reference, &install)?;
    let plan = RemovePlan {
        token: String::new(),
        app_id: app.id.clone(),
        app_name: app.name.clone(),
        kind: PlanKind::Flatpak,
        packages: vec![PlanPkg { name: id.clone(), size: app.size, is_helper: false, optional_for: vec![] }],
        total: app.size.unwrap_or(0),
        suggested_by: vec![],
        warnings: vec![],
        notes: vec!["Only this one app is removed. The shared parts it used stay installed.".into()],
        command_words: argv.join(" "),
        asks_password: false,
    };
    Ok((plan, Stored { at: Instant::now(), app_id: app.id.clone(), leftover_names: vec![id.clone()], target: Target::Flatpak { name: app.name.clone(), id, install, reference } }))
}

/// The launcher file name of a personal row: plain, ends in `.desktop`, no folder parts.
fn personal_file(app: &App) -> Result<String, String> {
    let file = app.id.strip_prefix("personal:").unwrap_or_default();
    let plain = !file.is_empty() && file.ends_with(".desktop") && !file.contains(['/', '\0']) && file != "." && file != ".." && !file.starts_with('-');
    if plain {
        Ok(file.to_string())
    } else {
        Err("That launcher file name is not one Lunaris will move.".into())
    }
}

/// The launcher is a regular file directly in the owner's launcher folder, and not a link.
fn personal_path(file: &str, env: &Env) -> Result<PathBuf, String> {
    let path = env.user_apps.join(file);
    if path.parent() != Some(env.user_apps.as_path()) {
        return Err("That launcher is not directly in your launcher folder.".into());
    }
    match std::fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() => Ok(path),
        Ok(_) => Err("That launcher is not an ordinary file (it is a link or a folder), so Lunaris will not move it.".into()),
        Err(_) => Err("That launcher file is no longer there.".into()),
    }
}

fn preview_personal(app: &App, cx: &Ctx) -> Result<(RemovePlan, Stored), String> {
    let file = personal_file(app)?;
    personal_path(&file, cx.env)?;
    let plan = RemovePlan {
        token: String::new(),
        app_id: app.id.clone(),
        app_name: app.name.clone(),
        kind: PlanKind::Personal,
        packages: vec![PlanPkg { name: file.clone(), size: app.size, is_helper: false, optional_for: vec![] }],
        total: app.size.unwrap_or(0),
        suggested_by: vec![],
        warnings: vec![],
        notes: vec!["Only the launcher entry goes to the trash. The program it points to is not touched.".into()],
        command_words: format!("Move {file} to the trash"),
        asks_password: false,
    };
    Ok((plan, Stored { at: Instant::now(), app_id: app.id.clone(), leftover_names: vec![], target: Target::Personal { file } }))
}

/// Which of the names are really gone now (asked one by one; anything unclear counts as still there).
fn gone(runner: &dyn Runner, names: &[String]) -> Vec<String> {
    names.iter().filter(|n| installed(runner, n) == Some(false)).cloned().collect()
}

/// The package manager's text when the plan no longer holds (something it listed is gone, or something needs it).
fn plan_no_longer_holds(text: &str) -> bool {
    let t = text.to_lowercase();
    ["target not found", "breaks dependency", "required by", "could not satisfy dependencies", "failed to prepare transaction", "not installed"].iter().any(|k| t.contains(k))
}

fn text_of(o: &Output) -> String {
    format!("{} {}", String::from_utf8_lossy(&o.stderr), String::from_utf8_lossy(&o.stdout))
}

/// The row read again, right before acting.
fn recheck_row(plan: &Stored, cx: &Ctx) -> Result<App, RemoveOutcome> {
    match fresh(&plan.app_id, cx.env, cx.runner, cx.running, cx.now_s) {
        Ok((_, false)) => Err(RemoveOutcome::Refused(format!("{RECORDS_UNREADABLE}, so removing apps is switched off."))),
        Ok((a, true)) => match &a.locked {
            Some(why) => Err(RemoveOutcome::Refused(format!("{why}. Lunaris will not remove this."))),
            None => Ok(a),
        },
        Err(e) if e == GONE => Err(RemoveOutcome::Changed),
        Err(e) => Err(RemoveOutcome::Refused(e)),
    }
}

fn run_system(plan: &Stored, names: &[String], cx: &Ctx) -> RemoveOutcome {
    use RemoveOutcome::*;
    if std::fs::symlink_metadata(&cx.env.pacman_lock).is_ok() {
        return Refused(PM_BUSY.into());
    }
    for n in names {
        match installed(cx.runner, n) {
            Some(true) => {}
            Some(false) => return Changed,
            None => return Refused(NO_ASK.into()),
        }
    }
    let app = match recheck_row(plan, cx) {
        Ok(a) => a,
        Err(o) => return o,
    };
    if app.package.as_deref() != names.first().map(String::as_str) {
        return Changed;
    }
    let facts = Facts::read(cx.env, cx.running);
    for (i, n) in names.iter().enumerate() {
        if let Some(why) = facts.refusal(n, i > 0) {
            return Refused(refused_name(n, why));
        }
        if !facts.db.pkgs.contains_key(n) {
            return Changed;
        }
    }
    let snapshot_note = facts.db.pkgs.contains_key("snap-pac");
    let Ok(argv) = elevate::pacman_remove_exact(names) else { return Refused("Lunaris could not build a safe command for this list.".into()) };
    let Ok(o) = cx.runner.run_to_files(&argv, &cx.paths.state_dir.join("run")) else { return Refused("Lunaris could not start the package manager.".into()) };
    match elevate::outcome(&o) {
        Outcome::Cancelled => PromptClosed,
        Outcome::NoAgent => PasswordNotAccepted,
        Outcome::Done => {
            let removed = gone(cx.runner, names);
            if removed.is_empty() {
                Refused("The package manager finished, but the packages are still installed.".into())
            } else {
                Done { removed, snapshot_note }
            }
        }
        Outcome::Failed(code, err) => {
            let removed = gone(cx.runner, names);
            if !removed.is_empty() {
                return Done { removed, snapshot_note };
            }
            if plan_no_longer_holds(&text_of(&o)) {
                return Changed;
            }
            Refused(format!("The package manager stopped with an error (code {code}). {}", super::clean_text(&err, 240)).trim_end().to_string())
        }
    }
}

fn run_flatpak(plan: &Stored, id: &str, install: &str, reference: &str, cx: &Ctx) -> RemoveOutcome {
    use RemoveOutcome::*;
    let app = match recheck_row(plan, cx) {
        Ok(a) => a,
        Err(o) => return o,
    };
    if app.origin != Origin::Flatpak || app.flatpak_id.as_deref() != Some(id) || app.flatpak_install.as_deref() != Some(install) {
        return Changed;
    }
    // Still exactly the one reference that was previewed.
    match flatpak_ref(cx.runner, id, install) {
        Ok(r) if r == reference => {}
        Ok(_) => return Changed,
        Err(e) if e == GONE => return Changed,
        Err(e) => return Refused(e),
    }
    let argv = match flatpak_uninstall_argv(reference, install) {
        Ok(a) => a,
        Err(e) => return Refused(e),
    };
    let Ok(o) = cx.runner.run_to_files(&argv, &cx.paths.state_dir.join("run")) else { return Refused("Lunaris could not start Flatpak.".into()) };
    if o.status != 0 {
        if text_of(&o).to_lowercase().contains("not installed") {
            return Changed;
        }
        return Refused(format!("Flatpak stopped with an error (code {}). {}", o.status, super::clean_text(&text_of(&o), 240)).trim_end().to_string());
    }
    match super::flatpak::list(cx.runner) {
        super::flatpak::Listing::Apps(list) if list.iter().any(|f| f.id == id) => Refused("Flatpak finished, but the app is still installed.".into()),
        _ => Done { removed: vec![id.to_string()], snapshot_note: false },
    }
}

fn run_personal(plan: &Stored, file: &str, cx: &Ctx) -> RemoveOutcome {
    use RemoveOutcome::*;
    let app = match recheck_row(plan, cx) {
        Ok(a) => a,
        Err(o) => return o,
    };
    if app.origin != Origin::Personal || personal_file(&app).as_deref() != Ok(file) {
        return Changed;
    }
    let path = match personal_path(file, cx.env) {
        Ok(p) => p,
        Err(e) => return Refused(e),
    };
    let real = match cx.trasher.resolve(&path, NodeKind::File, cx.trash_env) {
        Ok(r) => r,
        Err(e) => return Refused(e),
    };
    match cx.trasher.trash(&real) {
        Ok(()) => Done { removed: vec![file.to_string()], snapshot_note: false },
        Err(e) => Refused(e),
    }
}

#[cfg(test)]
#[path = "remove_tests.rs"]
mod tests;
