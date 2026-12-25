//! What Lunaris did, as its action log has it, in plain words. Every action the program can write has its words here
//! and opens the page it belongs to; an action that is not here (a newer version wrote it) is told in readable words.
//! Pure. The log itself keeps the exact words, for whoever needs them.

use super::{cut, unit_label, Event, K_ACTIONS, K_ALERTS};
use crate::actionlog::{ActionEntry, ALERT_ACTION, MESSAGE_ACTION};

/// A line about a start is only left out when the line about its end follows within this long (a password window can
/// stay open for a while).
const SAME_RUN_S: i64 = 3600;
/// What the log has in the place of a name when there was none.
const NO_NAME: [&str; 6] = ["(leftovers)", "(request not found)", "(settings)", "(waiting)", "(closing)", "unknown drive"];
const EXACT_WORDS: &str = "The exact words are in the action log.";

/// The log's lines in a window: alerts raised, and what Lunaris itself did.
pub fn action_events(entries: &[ActionEntry], from: i64, to: i64) -> Vec<Event> {
    let ended = |i: usize| entries[i + 1..].iter().any(|n| n.action == entries[i].action && n.target == entries[i].target && (0..=SAME_RUN_S).contains(&(n.time - entries[i].time)));
    let told = |(i, e): (usize, &ActionEntry)| -> Option<Event> {
        if e.time < from || e.time > to || e.action == MESSAGE_ACTION || (is_start(e) && ended(i)) {
            return None;
        }
        if e.action == ALERT_ACTION {
            return Some(Event { t: e.time, kind: K_ALERTS.into(), title: cut(&e.message, 120), detail: "An alert Lunaris raised.".into(), page: alert_page(&e.target).0.into(), arg: alert_page(&e.target).1.map(str::to_string) });
        }
        let (title, detail, (page, arg)) = words(e);
        Some(Event { t: e.time, kind: K_ACTIONS.into(), title, detail, page: page.into(), arg: (!arg.is_empty()).then(|| arg.into()) })
    };
    entries.iter().enumerate().filter_map(told).collect()
}

/// Written before the work itself; the line that says how it went follows.
fn is_start(e: &ActionEntry) -> bool {
    match e.action.as_str() {
        "mount" | "unmount" => e.ok && e.message.starts_with("Asked the system to "),
        "sensor-driver" => e.message == "driver loaded",
        crate::services::ACTION => e.message == crate::services::ASKED,
        _ => false,
    }
}

/// Heat and memory are on History's graphs, with a mark at the alert; the others have a page of their own.
fn alert_page(kind: &str) -> (&'static str, Option<&'static str>) {
    match kind {
        "Crash" => ("problems", Some("tab=logs")),
        "Health" => ("drives", None),
        "DiskFull" => ("storage", None),
        "AfterUpdate" => ("problems", Some("tab=look")),
        _ => ("history", None),
    }
}

/// The last part of a path, or the name itself.
fn base(name: &str) -> String {
    cut(name.trim_end_matches('/').rsplit('/').next().unwrap_or(""), 60)
}

/// Without what the title says already: "Refused", "Skipped", or that nothing (or only a part) was removed.
fn bare(message: &str) -> &str {
    const LEADS: [&str; 7] = ["Refused by Lunaris: ", "Refused: ", "Refused. ", "Skipped. ", "Partly done \u{2014} ", "Nothing removed \u{2014} ", "Duplicate finder skipped it: "];
    LEADS.iter().find_map(|p| message.strip_prefix(p)).unwrap_or(message)
}

/// The log's message as a sentence for the window: without the leading "Refused" (the title says that it did not work)
/// and the system's error number.
fn sentence(message: &str) -> String {
    let m = bare(message);
    let m = m.split(" (os error ").next().unwrap_or(m).trim();
    let mut s = cut(m, 200);
    if s.chars().count() < cut(m, 201).chars().count() {
        s.push('…');
    }
    let Some(first) = s.chars().next() else { return s };
    s = first.to_uppercase().chain(s.chars().skip(1)).collect();
    if !s.ends_with(['.', '!', '?', '…']) {
        s.push('.');
    }
    s
}

/// Whether a sentence holds another program's own words: they come after a colon, or are a system error's name.
fn is_foreign(s: &str) -> bool {
    const OURS: [&str; 3] = [" cannot be removed: ", "Left alone: ", "Not known: "];
    s.contains("::") || s.contains("GDBus") || (s.contains(": ") && !OURS.iter().any(|o| s.contains(o)))
}

/// Like `sentence`, for a message that may carry another program's own words: Lunaris's first sentence stays, the rest
/// is in the log. They follow after a colon, on a line of their own, or after a sentence that announces an error.
fn own_words(message: &str) -> String {
    // The last one is how an older version wrote it.
    const ANNOUNCES: [&str; 3] = ["stopped with an error", "The system did not make the change.", "The service manager did not make the change."];
    let m = bare(message);
    if let Some((_, why @ "something is still using it")) = m.split_once(": ") {
        return sentence(why);
    }
    let (first, more) = m.split_once('\n').unwrap_or((m, ""));
    let mut parts = first.split_inclusive(". ").map(str::trim).filter(|p| !p.is_empty()).peekable();
    let mut own = None;
    let mut foreign = !more.trim().is_empty();
    while let Some(p) = parts.next() {
        if is_foreign(p) {
            foreign = true;
            break;
        }
        own = own.or(Some(p));
        if ANNOUNCES.iter().any(|a| p.contains(a)) {
            foreign |= parts.peek().is_some();
            break;
        }
    }
    let own = own.or(m.contains(" Nothing was changed.").then_some("Nothing was changed."));
    match own {
        _ if !foreign => sentence(first),
        Some(own) => format!("{} {EXACT_WORDS}", sentence(own)),
        None => EXACT_WORDS.into(),
    }
}

/// What a clean-up that did not finish did all the same ("Freed 2.10 GB."), and the rest of its message.
fn part_done(e: &ActionEntry) -> (String, &str) {
    let mut rest = e.message.strip_prefix("Skipped. ").unwrap_or(&e.message);
    let mut did = if e.freed_bytes > 0 { format!("Freed {}. ", crate::size::bytes(e.freed_bytes)) } else { String::new() };
    let a_size = |s: &str| s.starts_with(|c: char| c.is_ascii_digit());
    // What snapshots may still hold is logged as removed, with a sentence about them.
    for (starts, ends) in [("Removed ", "as they are deleted. "), ("", "No space is freed until the trash is emptied. ")] {
        if let Some(i) = rest.strip_prefix(starts).filter(|r| a_size(r)).and_then(|_| rest.find(ends)) {
            did.push_str(&rest[..i + ends.len()]);
            rest = &rest[i + ends.len()..];
        }
    }
    (did, rest)
}

fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// "3 new fan readings and 8 new voltage readings appeared.", from the two numbers in the line.
fn new_readings(message: &str) -> String {
    let n: Vec<usize> = message.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse().ok()).collect();
    let part = |i: usize, one: &str| n.get(i).filter(|n| **n > 0).map(|n| count(*n, one));
    let parts: Vec<String> = [part(0, "new fan reading"), part(1, "new voltage reading")].into_iter().flatten().collect();
    if parts.is_empty() { String::new() } else { format!("{} appeared. ", parts.join(" and ")) }
}

/// What was cleaned, by the name the Clean up page gives it.
fn cleaned_name(target: &str) -> String {
    if target.starts_with('/') {
        return base(target);
    }
    if target.starts_with(crate::clean::games::PREFIX) {
        return "Files of a Steam game".into();
    }
    let id = target.split(':').next().unwrap_or("");
    let known = crate::clean::catalog::catalog(&crate::paths::Paths::under(std::path::Path::new("/")), &Default::default());
    known.iter().find(|e| e.id == id).map_or_else(|| readable(id), |e| e.label.to_string())
}

/// The app a removal was about: "Example App (org.example.App)", a package with the ones that went with it, a Flatpak
/// reference, or the file of a menu entry.
fn app_name(target: &str) -> String {
    if NO_NAME.contains(&target) {
        return String::new();
    }
    if let Some(file) = target.strip_suffix(".desktop") {
        return base(file);
    }
    if let Some((name, _)) = target.strip_suffix(')').and_then(|t| t.rsplit_once(" (")) {
        return cut(name, 60);
    }
    cut(target.split([' ', '/']).next().unwrap_or(""), 60)
}

/// The start-up entries a switch was about: "example-fixer" for `example-fixer.timer example-fixer.path`.
fn startup_name(target: &str) -> String {
    if let Some(file) = target.strip_suffix(".desktop") {
        return base(file);
    }
    let mut names: Vec<String> = target.split(' ').map(unit_label).collect();
    names.dedup();
    cut(&names.join(", "), 60)
}

/// "example-sync_job" → "Example sync job".
fn readable(code: &str) -> String {
    let s = cut(&code.replace(['-', '_', '.', ':'], " "), 60);
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

type Link = (&'static str, &'static str);

/// The title, the detail and the page (with its argument) for one action.
fn words(e: &ActionEntry) -> (String, String, Link) {
    let (ok, message) = (e.ok, e.message.as_str());
    // "Moved to the trash: films", or only "…to the trash" when the log had no name.
    let of = |what: &str, name: String| if name.is_empty() || NO_NAME.contains(&name.as_str()) { what.to_string() } else { format!("{what}: {name}") };
    let failed = |what: &str, name: String, link: Link| (of(what, name), own_words(message), link);
    match e.action.as_str() {
        "trash" | "leftover-trash" => {
            let link = ("cleanup", "");
            if !ok {
                return failed("Not moved to the trash", base(&e.target), link);
            }
            // An older version wrote the size of what it moved as if that was free.
            let size = if e.freed_bytes > 0 { crate::actionlog::moved_text(e.freed_bytes) } else { message.split_once(". ").map_or(String::new(), |(_, size)| cut(size, 160)) };
            (of("Moved to the trash", base(&e.target)), size, link)
        }
        "clean" => {
            let (name, link) = (cleaned_name(&e.target), ("cleanup", ""));
            if !ok || message.starts_with("Skipped. ") {
                let (did, rest) = part_done(e);
                let other_part = rest.split_once("The other part finished.");
                if did.is_empty() && other_part.is_none() && !rest.starts_with("Partly done") {
                    return failed("Not cleaned", name, link);
                }
                let why = match other_part {
                    Some((w, after)) if w.starts_with("The password window was closed") => format!("The password window was closed before the rest.{after}"),
                    Some((_, after)) => format!("The password was not accepted for the rest, or no password window could be shown.{after}"),
                    // "Nothing was changed" is about the item that failed, not about what went before it.
                    None => own_words(rest).replace("Nothing was changed. ", ""),
                };
                return (if e.target == "trash" { "Partly emptied the trash".into() } else { of("Partly cleaned", name) }, format!("{did}{why}"), link);
            }
            let detail = if e.freed_bytes > 0 { format!("Freed {}.", crate::size::bytes(e.freed_bytes)) } else if message.starts_with("Done.") { String::new() } else { cut(message, 160) };
            (if e.target == "trash" { "Emptied the trash".into() } else { of("Cleaned", name) }, detail, link)
        }
        "app-remove" => {
            // A menu entry goes to the trash alone; the program it starts stays.
            let (link, entry) = (("apps", ""), e.target.ends_with(".desktop"));
            if !ok {
                return failed(if entry { "Menu entry not removed" } else { "App not removed" }, app_name(&e.target), link);
            }
            if entry {
                return (of("Moved a menu entry to the trash", app_name(&e.target)), "The program itself was not touched.".into(), link);
            }
            let gone: Vec<&str> = message.strip_prefix("Removed: ").unwrap_or("").split(' ').filter(|n| !n.is_empty()).collect();
            // A list of packages is asked for as a whole; what is still there is said.
            let asked: Vec<&str> = if gone.is_empty() || e.target.contains(['/', '(']) { vec![] } else { e.target.split(' ').collect() };
            let names = |what: &str, v: Vec<&str>| (!v.is_empty()).then(|| format!("{what}: {}.", super::names_text(&v.iter().map(|n| cut(n, 60)).collect::<Vec<_>>())));
            let left = names("Still installed", asked.iter().copied().filter(|n| !gone.contains(n)).collect());
            let (what, went) = if asked.first().is_none_or(|app| gone.contains(app)) { ("Removed an app", names("Removed with it", gone.into_iter().skip(1).collect())) } else { ("Partly removed an app", names("Removed", gone)) };
            (of(what, app_name(&e.target)), [went, left].into_iter().flatten().collect::<Vec<_>>().join(" "), link)
        }
        "mount" | "unmount" => {
            let (did, not) = if e.action == "mount" { ("Mounted a drive", "Drive not mounted") } else { ("Unmounted a drive", "Drive not unmounted") };
            let link = ("storage", "at=mounts");
            if !ok && matches!(bare(message).trim_end_matches('.'), "It was already mounted" | "It is already mounted" | "It was not mounted" | "It is not mounted") {
                return (of(if e.action == "mount" { "Drive was already mounted" } else { "Drive was not mounted" }, cut(&e.target, 60)), String::new(), link);
            }
            if !ok {
                return (of(not, cut(&e.target, 60)), own_words(message), link);
            }
            if is_start(e) {
                return (of(if e.action == "mount" { "Asked to mount a drive" } else { "Asked to unmount a drive" }, cut(&e.target, 60)), "How it ended was not written down.".into(), link);
            }
            (of(did, cut(&e.target, 60)), String::new(), link)
        }
        crate::convert::ACTION => ("Converting a drive".into(), sentence(message), ("tools", "convert")),
        "selftest" => {
            let (model, link) = (cut(&e.target, 60), ("drives", ""));
            if let Some(result) = message.strip_prefix("Result: ") {
                return (of(if ok { "Drive self-test ended" } else { "A drive self-test found a problem" }, model), sentence(result), link);
            }
            match message {
                "Started the short test" => (of("Started a short drive self-test", model), String::new(), link),
                "Started the long test" => (of("Started a long drive self-test", model), String::new(), link),
                "Stopped the test" => (of("Stopped a drive self-test", model), String::new(), link),
                crate::health::selftest::GONE_TEXT => (of("Drive self-test no longer followed", model), sentence(message), link),
                m if m.contains("stop the test") => (of("Drive self-test not stopped", model), own_words(message), link),
                _ => (of("Drive self-test not started", model), own_words(message), link),
            }
        }
        crate::scrub::ACTION => {
            let (place, link) = (cut(&e.target, 60), ("drives", ""));
            if let Some(result) = message.strip_prefix("Result: ") {
                return (of(if ok { "A check of the files ended" } else { "A check of the files found damage" }, place), sentence(result), link);
            }
            match (message, message.strip_prefix("Not started. "), message.strip_prefix("Not stopped. ")) {
                ("Started the check", ..) => (of("Started a check of the files", place), String::new(), link),
                ("Stopped the check", ..) => (of("Stopped the check of the files", place), String::new(), link),
                (_, _, Some(why)) => (of("Check of the files not stopped", place), own_words(why), link),
                (_, why, _) => (of("Check of the files not started", place), own_words(why.unwrap_or(message)), link),
            }
        }
        "startup-switch" | "startup-undo" => {
            let (name, link) = (startup_name(&e.target), ("startup", ""));
            let back = e.action == "startup-undo";
            if !ok {
                return failed(if back { "Start-up entry not put back" } else { "Start-up entry not switched" }, name, link);
            }
            let low = message.to_lowercase();
            let what = match (low.contains("switched on"), low.contains("switched off"), back) {
                (true, _, false) => "Switched on at start-up",
                (_, true, false) => "Switched off at start-up",
                (true, _, true) => "Put back, on at start-up",
                (_, true, true) => "Put back, off at start-up",
                _ => "Changed a start-up entry",
            };
            (of(what, name), String::new(), link)
        }
        "snapshot-delete" => {
            let link = ("snapshots", "");
            let numbers: Vec<String> = e.target.split_once(": ").map_or("", |x| x.1).split(' ').filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).map(str::to_string).collect();
            let what = match numbers.as_slice() {
                [] => "snapshots".to_string(),
                [one] => format!("snapshot {one}"),
                many => format!("{} snapshots", many.len()),
            };
            // The tool deletes one after the other: when it stops with an error, the first ones may be gone.
            if !ok && numbers.len() > 1 && message.starts_with("The snapshot tool stopped with an error") {
                return (format!("Deleting {what} did not finish"), format!("Some of them may be gone; the Snapshots page shows what is left. {EXACT_WORDS}"), link);
            }
            if !ok {
                return failed(&format!("Could not delete {what}"), String::new(), link);
            }
            (format!("Deleted {what}"), if numbers.len() > 1 { format!("Numbers {}.", super::names_text(&numbers)) } else { String::new() }, link)
        }
        "snapshot-create" => {
            let named = e.target.split_once(": ").map_or("", |x| x.1);
            let (name, number) = named.strip_suffix(')').and_then(|t| t.rsplit_once(" (number ")).unwrap_or((named, ""));
            let link = ("snapshots", "");
            if !ok {
                return failed("Snapshot not taken", cut(name, 60), link);
            }
            (of("Took a snapshot", cut(name, 60)), if number.parse::<u64>().is_ok() { format!("It is number {number}.") } else { String::new() }, link)
        }
        "sensor-driver" => {
            let (what, not) = ("Unlocked the motherboard's fan speeds and voltages", "Fan speeds and voltages not unlocked");
            let link = ("tools", "at=unlock");
            if !ok {
                // What stands after the first sentence of a refusal is the system's own words.
                let detail = if message.starts_with("The system refused to load the driver.") { format!("The system did not allow it. {EXACT_WORDS}") } else { sentence(message) };
                return (not.into(), detail, link);
            }
            if message.contains("no new ") {
                return ("Tried to unlock the motherboard's fan speeds and voltages".into(), "No new readings appeared.".into(), link);
            }
            (what.into(), format!("{}It lasts until the next restart.", new_readings(message)), link)
        }
        crate::services::ACTION => {
            let (name, link) = (app_name(&e.target), ("problems", "tab=logs"));
            if is_start(e) {
                return (of("Asked the system to start a service again", name), "How it went was not written down.".into(), link);
            }
            let asked = |how: &str| (of("Asked the system to start a service again", name.clone()), how.to_string(), link);
            if message.starts_with("The system was asked to start it") {
                return asked("Lunaris could not see how that went.");
            }
            if message.starts_with("It is still starting") {
                return asked("It was still starting a few seconds later.");
            }
            // One that failed again was started all the same.
            let started = ok || message.starts_with("It failed again");
            (of(if started { "Started a service again" } else { "Service not started" }, name), own_words(message), link)
        }
        "report" => {
            let link = ("tools", "at=report");
            if ok { (of("Saved a health report", base(&e.target)), String::new(), link) } else { failed("Health report not saved", base(&e.target), link) }
        }
        "update check" => ("Could not check for package updates".into(), format!("If this keeps happening, restart the PC. {EXACT_WORDS}"), ("apps", "")),
        "game-overlay-write" | "game-overlay-remove" => {
            let file = base(&e.target);
            let game = file.strip_suffix(".conf").unwrap_or(&file);
            let game = game.strip_prefix("wine-").unwrap_or(game).to_string();
            let link = ("games", "");
            let what = match (e.action == "game-overlay-write", ok) {
                (true, true) => "Saved the overlay settings of a game",
                (true, false) => "Overlay settings of a game not saved",
                (false, true) => "Removed the overlay settings of a game",
                (false, false) => "Overlay settings of a game not removed",
            };
            (of(what, game), if ok { String::new() } else { own_words(message) }, link)
        }
        other => {
            let name = readable(other);
            let name = if name.is_empty() { "Something Lunaris did".to_string() } else { name };
            (if ok { name } else { format!("{name}: did not work") }, sentence(message), ("settings", "at=log"))
        }
    }
}
