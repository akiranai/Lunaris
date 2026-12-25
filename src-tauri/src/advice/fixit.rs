//! The fix-it assistant (version 5, 7.2). A built-in catalogue, as data: for each kind of Advice card that has a
//! known remedy, an entry that names the facts it needs and builds a guide from them: what Lunaris measured (the
//! card's own words, never filler) and ordered steps. A step is one of three things only: open a page, copy a
//! command, or start an action Lunaris already has (which keeps its own preview and confirm in the window).
//!
//! Nothing here runs anything. Commands to copy are fixed strings, or fixed strings with one word that came from
//! Lunaris's own readings and passed a strict check (a unit name, a program name); never anything the window
//! sends. An entry builds nothing when a fact it needs is missing, so the button is not offered then.

use super::{rules, Facts};
use serde::Serialize;

/// The pages a step can open: the same names the window's router knows (a test compares them with `route.js`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Overview,
    Problems,
    History,
    Games,
    Storage,
    Drives,
    Cleanup,
    Snapshots,
    Apps,
    Startup,
    Tools,
    Settings,
}

impl Page {
    pub const ALL: [Page; 12] = [Page::Overview, Page::Problems, Page::History, Page::Games, Page::Storage, Page::Drives, Page::Cleanup, Page::Snapshots, Page::Apps, Page::Startup, Page::Tools, Page::Settings];

    pub fn id(self) -> &'static str {
        match self {
            Page::Overview => "overview",
            Page::History => "history",
            Page::Games => "games",
            Page::Problems => "problems",
            Page::Storage => "storage",
            Page::Drives => "drives",
            Page::Cleanup => "cleanup",
            Page::Snapshots => "snapshots",
            Page::Apps => "apps",
            Page::Startup => "startup",
            Page::Tools => "tools",
            Page::Settings => "settings",
        }
    }
}

/// Actions Lunaris already has. Each is started in the window through that action's own preview and confirm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Switch a user service off for the next login (the Startup page's switch, with its preview and confirm).
    SwitchServiceOff { unit: String },
    /// Open Clean up with what it already ticks for you.
    OpenCleaner,
    /// Open the Apps list narrowed to apps not used in a while.
    OpenUnusedApps,
}

impl Action {
    fn id(&self) -> &'static str {
        match self {
            Action::SwitchServiceOff { .. } => "switch_service_off",
            Action::OpenCleaner => "open_cleaner",
            Action::OpenUnusedApps => "open_unused_apps",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    OpenPage { page: Page, arg: Option<String>, label: String },
    CopyCommand { text: String, label: String },
    DoAction { action: Action, label: String },
    /// Something only the owner can do away from the screen ("Unplug it"): text to read, no button.
    ByHand { text: String },
}

/// A step as the window gets it: plain fields, one kind each.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StepView {
    pub kind: &'static str,
    pub label: String,
    pub page: Option<&'static str>,
    pub arg: Option<String>,
    pub text: Option<String>,
    pub action: Option<&'static str>,
    pub unit: Option<String>,
}

impl Step {
    pub fn view(&self) -> StepView {
        let base = |kind, label: &String| StepView { kind, label: label.clone(), page: None, arg: None, text: None, action: None, unit: None };
        match self {
            Step::OpenPage { page, arg, label } => StepView { page: Some(page.id()), arg: arg.clone(), ..base("open_page", label) },
            Step::CopyCommand { text, label } => StepView { text: Some(text.clone()), ..base("copy_command", label) },
            Step::ByHand { text } => base("by_hand", text),
            Step::DoAction { action, label } => StepView { action: Some(action.id()), unit: if let Action::SwitchServiceOff { unit } = action { Some(unit.clone()) } else { None }, ..base("do_action", label) },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Guide {
    pub kind: &'static str,
    pub title: String,
    pub explanation: String,
    /// What Lunaris measured, as plain lines.
    pub facts: Vec<String>,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GuideView {
    pub kind: &'static str,
    pub title: String,
    pub explanation: String,
    pub facts: Vec<String>,
    pub steps: Vec<StepView>,
}

impl Guide {
    pub fn view(&self) -> GuideView {
        GuideView { kind: self.kind, title: self.title.clone(), explanation: self.explanation.clone(), facts: self.facts.clone(), steps: self.steps.iter().map(Step::view).collect() }
    }
}

pub struct Entry {
    pub kind: &'static str,
    /// The facts the guide is built from; none of them may be missing. (Names as in `Facts`.)
    pub needs: &'static [&'static str],
    pub build: fn(&Facts, i64) -> Option<Guide>,
}

// ---- checks for the one word that may come from a reading ----

/// A user-service name: letters, digits and `._@-`, no leading dash, ending in a unit type, at most 100 characters.
pub fn valid_unit(s: &str) -> bool {
    !s.is_empty() && s.len() <= 100 && !s.starts_with(['-', '.']) && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '@' | '-')) && [".service", ".timer", ".socket", ".path"].iter().any(|e| s.ends_with(e))
}

/// A program name: letters, digits and `._+-`, no leading dash or dot, at most 60 characters.
pub fn valid_word(s: &str) -> bool {
    !s.is_empty() && s.len() <= 60 && !s.starts_with(['-', '.']) && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

/// Tabs of a page, as the argument that opens them.
const LOGS: Option<&str> = Some("tab=logs");
const CHANGES: Option<&str> = Some("tab=changes");

pub(crate) fn page(page: Page, arg: Option<&str>, label: &str) -> Step {
    Step::OpenPage { page, arg: arg.map(str::to_string), label: label.to_string() }
}

pub(crate) fn copy(text: impl Into<String>, label: &str) -> Step {
    Step::CopyCommand { text: text.into(), label: label.to_string() }
}

pub(crate) fn act(action: Action, label: &str) -> Step {
    Step::DoAction { action, label: label.to_string() }
}

pub(crate) fn by_hand(text: &str) -> Step {
    Step::ByHand { text: text.to_string() }
}

/// Status, the last 50 lines and, only for the owner's own valid unit, the existing switch-off. A unit that is not
/// a plain unit name gives no steps at all.
pub(crate) fn service_steps(unit: &str, owner: bool) -> Vec<Step> {
    if !valid_unit(unit) {
        return Vec::new();
    }
    let scope = if owner { " --user" } else { "" };
    let mut steps = vec![copy(format!("systemctl{scope} status {unit}"), "See its state and its last lines"), copy(format!("journalctl{scope} -u {unit} -n 50 --no-pager"), "Read its last 50 log lines")];
    if owner {
        steps.push(act(Action::SwitchServiceOff { unit: unit.to_string() }, "Switch it off for the next login (you see a preview first)"));
    }
    steps
}

fn guide(kind: &'static str, title: &str, explanation: &str, facts: Vec<String>, steps: Vec<Step>) -> Guide {
    Guide { kind, title: title.to_string(), explanation: explanation.to_string(), facts, steps }
}

// ---- the entries ----

fn service_failed(f: &Facts, _now: i64) -> Option<Guide> {
    let card = rules::service_failed(f)?;
    let units: Vec<&String> = f.failed_owner?.iter().filter(|u| valid_unit(u)).collect();
    let unit = units.first()?;
    let mut steps = vec![page(Page::Problems, LOGS, "Read why it stopped in the logs")];
    steps.extend(service_steps(unit, true));
    steps.push(page(Page::Startup, None, "Open Startup"));
    Some(guide("service_failed", "A background service failed", "A service you switched on tried to run and stopped with an error, so whatever it was meant to do is not happening. Read why it stopped first. If you do not need it, switching it off stops it from failing at every login; you can switch it back on.", vec![card.text], steps))
}

fn log_errors(f: &Facts, _now: i64) -> Option<Guide> {
    let card = rules::log_errors(f)?;
    let steps = vec![
        page(Page::Problems, LOGS, "Look in the logs"),
        copy("systemctl --failed --no-pager", "List what failed"),
        copy("journalctl -b -p err -n 50 --no-pager", "Read the last 50 errors of this start-up"),
    ];
    Some(guide("log_errors", "Repeating errors or a failed service", "Something wrote the same error many times, or a service stopped with an error. \"From the logs\" on the Problems page groups the lines; the commands show the same thing in a terminal.", vec![card.text], steps))
}

fn crash_loop(f: &Facts, _now: i64) -> Option<Guide> {
    let card = rules::crash_loop(f)?;
    let program = card.text.split(" has crashed ").next().filter(|p| valid_word(p))?.to_string();
    let steps = vec![
        page(Page::Problems, LOGS, "See each crash in the logs"),
        copy(format!("coredumpctl list --no-pager {program}"), "List its crashes"),
        copy(format!("coredumpctl info {program}"), "Read the details of the newest one"),
        page(Page::Apps, Some(&format!("q={program}")), "Find it in Apps (to update or remove it)"),
    ];
    Some(guide("crash_loop", "A program keeps crashing", "A program that stops on its own several times in a day usually has a broken setting, a faulty add-on or a bad update. The crash details name what it was doing; a program's own settings folder is the first suspect.", vec![card.text], steps))
}

fn drive_full(f: &Facts, _now: i64) -> Option<Guide> {
    let card = rules::drive_full(f)?;
    let mut steps = vec![act(Action::OpenCleaner, "Open Clean up (it already ticks what is safe)"), page(Page::Storage, None, "See what takes the room in Storage"), act(Action::OpenUnusedApps, "See apps you have not used in a while")];
    if f.snapshots.is_some_and(|s| s.count > 0) {
        steps.push(page(Page::Snapshots, None, "Look at the snapshots, which take room too"));
    }
    Some(guide("drive_full", "A drive is nearly full", "A drive that is nearly full slows down, and updates can fail for lack of room. The quickest safe gain is what Clean up lists; after that, the biggest folders and apps you no longer use. Nothing is removed until you confirm.", vec![card.text], steps))
}

fn slow_start(f: &Facts, _now: i64) -> Option<Guide> {
    let card = rules::slow_start(f)?;
    let steps = vec![
        page(Page::Startup, None, "See what starts with the PC"),
        copy("systemd-analyze blame --no-pager", "List what took longest"),
        copy("systemd-analyze critical-chain --no-pager", "Show what the start-up waited for"),
    ];
    Some(guide("slow_start", "Start-up is slow", "Things that start with the PC make you wait. Startup lists them and lets you switch your own background services off; the commands show the same timings in a terminal. The disk-password wait is not counted.", vec![card.text], steps))
}

fn updates_waiting(f: &Facts, now: i64) -> Option<Guide> {
    let card = rules::updates_waiting(f, now)?;
    let cmd = card.copy.clone()?;
    let steps = vec![page(Page::Apps, None, "See which packages are waiting in Apps"), copy(cmd, "Run this in a terminal yourself to update")];
    Some(guide("updates_waiting", "Updates have been waiting", "Updates carry security fixes. Lunaris never installs anything: the command is shown for you to run yourself, in a terminal. If a snapshot tool is set up, a snapshot is a good habit just before.", vec![card.text], steps))
}

fn hot_hour(f: &Facts, now: i64) -> Option<Guide> {
    let card = rules::hot_hour(f, now)?;
    let steps = vec![page(Page::History, card.page_arg.as_deref(), "See when it was hot in History"), page(Page::Overview, None, "Check the fans and temperatures now"), page(Page::History, CHANGES, "See what changed around then")];
    Some(guide("hot_hour", "A part ran hot", "A part slows itself down when it gets too hot. History shows when it happened; the Overview shows what the fans do now. Dust and a blocked vent are the usual cause; Lunaris cannot tell which from here.", vec![card.text], steps))
}

fn temp_trend(f: &Facts, _now: i64) -> Option<Guide> {
    let card = rules::temp_trend(f)?;
    let steps = vec![page(Page::History, card.page_arg.as_deref(), "See the trend in History"), page(Page::Overview, None, "Check the fans and temperatures now"), page(Page::History, CHANGES, "See what changed in the last weeks")];
    Some(guide("temp_trend", "A part runs warmer than before", "This is compared with the computer's own earlier days, so it is a real change. Dust in the fans and vents, a fan that turns slower, or a warmer room are the usual causes. Lunaris cannot tell which.", vec![card.text], steps))
}

fn memory_pressure(f: &Facts, _now: i64) -> Option<Guide> {
    let card = rules::memory_pressure(f)?;
    let steps = vec![page(Page::Overview, None, "Open the Overview and its memory details"), page(Page::History, Some("metric=mem_full"), "See the days of pressure in History"), copy("free -h", "Show memory and swap in a terminal")];
    Some(guide("memory_pressure", "Memory is under real pressure", "Programs had to stop and wait for memory, which feels like stutter. A big swap number alone is not the problem here (swap is compressed memory). Closing the biggest programs, or adding memory, helps.", vec![card.text], steps))
}

fn game_hotter(f: &Facts, _now: i64) -> Option<Guide> {
    let card = rules::game_hotter(f)?;
    let g = f.game_hot?;
    let metric = if g.hotter.part == "processor" { "metric=cpu_temp" } else { "metric=gpu_temp" };
    let steps = vec![page(Page::Games, card.page_arg.as_deref(), "See its sessions in Games"), page(Page::History, Some(metric), "See the temperature in History"), page(Page::Overview, None, "Check the fans now")];
    Some(guide("game_hotter", "A game runs hotter than it did", "Compared with this game's own earlier sessions. A warmer room, dust, a fan that slowed down, old thermal paste or different game settings can all do this; Lunaris cannot tell which. Compare with another game: if it is warmer too, look at the computer; if not, at the game's settings.", vec![card.text], steps))
}

fn game_slower(f: &Facts, _now: i64) -> Option<Guide> {
    let card = rules::game_slower(f)?;
    let steps = vec![page(Page::Games, card.page_arg.as_deref(), "See its sessions in Games"), page(Page::History, CHANGES, "See what changed since it ran well"), page(Page::History, Some("metric=gpu_temp"), "See whether the graphics card ran hot")];
    Some(guide("game_slower", "A game runs slower than it did", "Compared with this game's own earlier sessions with the same overlay setting. A game or driver update, heat, a program running in the background or different settings can all do this; History shows, under What changed, the package updates since.", vec![card.text], steps))
}

fn battery_evening(f: &Facts, _now: i64) -> Option<Guide> {
    let card = rules::battery_evening(f)?;
    let steps = vec![page(Page::History, card.page_arg.as_deref(), "See its charge history")];
    Some(guide("battery_evening", "A wireless device will run out soon", "It will probably reach 10% before tomorrow noon. Putting it on charge tonight means it does not stop working while you use it. The history shows how fast it has been dropping.", vec![card.text], steps))
}

fn start_line(f: &Facts, _now: i64) -> Option<Guide> {
    let card = rules::start_line(f)?;
    let mut steps = vec![page(Page::Settings, Some("at=start"), "Open the Start with the PC settings")];
    if let Some(line) = card.copy.clone() {
        steps.push(copy(line, "Add this line to your desktop's config yourself"));
    }
    Some(guide("start_line", "Lunaris does not start with the PC", "Nothing in your desktop's start-up lines, autostart folders or user services starts Lunaris. Lunaris never edits your desktop's config: add the line yourself, then use Check again in Settings.", vec![card.why.clone()], steps))
}

fn fan_stopped(f: &Facts, _now: i64) -> Option<Guide> {
    let card = rules::fan_stopped(f)?;
    let steps = vec![
        page(Page::Overview, None, "See the speed of each fan on the Overview"),
        by_hand("Look into the case, without touching anything while the PC is on. If the fan turns, only its speed reading is wrong."),
        by_hand("If it stands still: shut the PC down and pull its power cable. Check that the fan's plug sits firmly, and that no cable or dust holds the fan."),
        by_hand("Start the PC again. If the fan still does not turn, try it on another fan connector. If it stands still there too, it needs to be replaced."),
    ];
    // Only of a button that the card has.
    let names: Vec<String> = card.fans.iter().map(|f| f.name.clone()).collect();
    let rest = match (names.len(), f.fans.map_or(0, |f| f.stopped.len())) {
        (0, _) => String::new(),
        (1, 1) => " If you unplugged it, or if it is meant to rest now, press \"It may rest\" on the card instead.".to_string(),
        (n, all) if n == all => " If you unplugged one, or if it is meant to rest now, press \"may rest\" for it on the card instead.".to_string(),
        _ => format!(" {}", rules::some_may_rest(&names)),
    };
    Some(guide("fan_stopped", "What to check", &format!("A fan that stops by itself is usually unplugged, blocked or worn out.{rest}"), vec![card.text], steps))
}

pub const CATALOGUE: &[Entry] = &[
    Entry { kind: "service_failed", needs: &["failed_owner"], build: service_failed },
    Entry { kind: "log_errors", needs: &["log"], build: log_errors },
    Entry { kind: "crash_loop", needs: &["crashes"], build: crash_loop },
    Entry { kind: "drive_full", needs: &["drives"], build: drive_full },
    Entry { kind: "slow_start", needs: &["boot"], build: slow_start },
    Entry { kind: "updates_waiting", needs: &["updates"], build: updates_waiting },
    Entry { kind: "hot_hour", needs: &["history"], build: hot_hour },
    Entry { kind: "temp_trend", needs: &["history"], build: temp_trend },
    Entry { kind: "memory_pressure", needs: &["pressure"], build: memory_pressure },
    Entry { kind: "game_hotter", needs: &["game_hot"], build: game_hotter },
    Entry { kind: "game_slower", needs: &["game_slow"], build: game_slower },
    Entry { kind: "battery_evening", needs: &["battery"], build: battery_evening },
    Entry { kind: "start_line", needs: &["start_line"], build: start_line },
    Entry { kind: "fan_stopped", needs: &["fans"], build: fan_stopped },
];

/// The guide for a kind of card, or `None` when it has no entry or a fact it needs is missing.
pub fn guide_for(kind: &str, f: &Facts, now_s: i64) -> Option<Guide> {
    CATALOGUE.iter().find(|e| e.kind == kind).and_then(|e| (e.build)(f, now_s))
}

// ---- "Explain this" ----

/// The most the copied text holds.
pub const EXPLAIN_MAX: usize = 4096;

/// Which log lines the Logs page already reads for this kind of card: `Some(source)` (None: no source filter).
pub fn log_query(kind: &str, f: &Facts) -> Option<Option<String>> {
    match kind {
        "service_failed" => f.failed_owner?.iter().find(|u| valid_unit(u)).map(|u| Some(u.trim_end_matches(".service").to_string())),
        "log_errors" => Some(f.log?.repeated.as_ref().map(|(s, _)| s.clone()).filter(|s| valid_word(s))),
        "crash_loop" => Some(Some("systemd-coredump".to_string())),
        _ => None,
    }
}

/// The longest a log line is in the copied text, in characters (cut after scrubbing).
pub const LINE_CHARS: usize = 300;

/// The distribution's name from the text of `/etc/os-release`: `PRETTY_NAME`, else `NAME`; nothing odd (a
/// control character, more than 60 characters) is passed on.
pub fn distro_name(os_release: &str) -> Option<String> {
    let get = |key: &str| os_release.lines().find_map(|l| l.trim().strip_prefix(key).and_then(|r| r.strip_prefix('=')).map(|v| v.trim().trim_matches(['"', '\'']).to_string()));
    get("PRETTY_NAME").into_iter().chain(get("NAME")).find(|n| !n.is_empty() && n.chars().count() <= 60 && !n.chars().any(char::is_control))
}

/// This system's distribution name, read from `/etc/os-release` (None when it says none).
pub fn distro_of_system() -> Option<String> {
    use std::io::Read;
    let mut s = String::new();
    std::fs::File::open("/etc/os-release").ok()?.take(8192).read_to_string(&mut s).ok()?;
    distro_name(&s)
}

/// One line of the log for the copied text: when, which program, and what it wrote.
pub struct LogLine {
    pub time: String,
    pub source: String,
    pub message: String,
}

/// The text to copy: the problem, what was measured and the log lines, scrubbed exactly as a question to Claude is,
/// and cut to `EXPLAIN_MAX` bytes. A log line is scrubbed whole and only then cut to `LINE_CHARS` characters,
/// and the whole text is cut last, so a name is never left half-removed by a cut. The closing words say only what
/// the scrubber does: it removes what it recognises, and the owner is asked to read the text first.
pub fn explain_text(g: &Guide, log_lines: &[LogLine], ctx: &crate::report::scrub::ScrubCtx, distro: Option<&str>) -> String {
    use crate::report::scrub::{message_for_claude, scrub_for_claude as scrub};
    let mut head = format!("Problem: {}\n{}\n\nWhat my computer's health tool measured:\n", g.title, g.explanation);
    for f in &g.facts {
        head.push_str(&format!("- {f}\n"));
    }
    let head = scrub(&head, ctx);
    let machine = distro.filter(|d| !d.is_empty() && d.chars().count() <= 60 && !d.chars().any(char::is_control)).map(|d| format!(" This is a {d} desktop.")).unwrap_or_default();
    let tail = format!("\nCould you tell me what is likely to cause this and what I should check first?{machine} Lunaris removed what it recognises (your user name, home folder, computer name, network addresses, serial numbers). Read it before you paste it anywhere.\n");
    let mut out = head;
    if !log_lines.is_empty() {
        out.push_str("\nRelevant log lines:\n");
        for l in log_lines {
            let whole = format!("{} {}: {}", l.time, scrub(&l.source, ctx), message_for_claude(&l.source, &l.message, ctx).after);
            let line: String = if whole.chars().count() > LINE_CHARS { whole.chars().take(LINE_CHARS).chain(std::iter::once('…')).collect() } else { whole };
            if out.len() + line.len() + 1 + tail.len() > EXPLAIN_MAX {
                out.push_str("(more lines were left out to keep this short)\n");
                break;
            }
            out.push_str(&line);
            out.push('\n');
        }
    }
    out.push_str(&tail);
    if out.len() > EXPLAIN_MAX {
        let mut cut = EXPLAIN_MAX - "\n(cut off)".len();
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out.push_str("\n(cut off)");
    }
    out
}

#[cfg(test)]
#[path = "fixit_tests.rs"]
mod tests;
