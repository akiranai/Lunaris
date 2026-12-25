//! One pure function per rule of the spec's table (6.3). Each looks at one part
//! of `Facts`, says nothing when that part is absent (`None`), and never acts.

use super::fanwatch::{StoppedFan, HOT_C, PROCESSOR, WARM_FOR_S};
use super::{Card, CardFan, Facts};
use crate::apps::LastUsed;
use crate::health::Verdict;
use crate::size::bytes as size;

pub const FULL_PCT: f64 = 85.0;
/// A drive this full is "worse": a card hidden before shows again.
pub const SEVERE_FULL_PCT: f64 = 95.0;
pub const CLEANABLE_OVER: u64 = 5_000_000_000;
pub const BIG_APP: u64 = 500_000_000;
pub const UNUSED_DAYS: i64 = 90;
pub const REPEATS_OVER: u64 = 50;
pub const SLOW_START_MS: u64 = 30_000;
pub const HOT_HOURS: f32 = 1.0;
pub const MEMORY_PCT: f32 = 90.0;
pub const TREND_DEGREES: f32 = 8.0;
pub const TREND_DAYS: f32 = 3.0;
pub const SNAPS_OVER: usize = 50;
pub const SNAP_BYTES_OVER: u64 = 50_000_000_000;

const DAY: i64 = 86_400;

fn card(kind: &'static str, text: String, why: &str, page: &'static str, page_arg: Option<&str>, button: &'static str) -> Card {
    Card { kind, text, why: why.to_string(), page, page_arg: page_arg.map(str::to_string), button, copy: None, extra: None, can_hide_for_good: !super::hide::safety(kind), hide_days: (super::hide::not_now_s(kind, 1) / super::hide::DAY_S) as u32, severity: 1, covers: Vec::new(), about: Vec::new(), help: false, fans: Vec::new() }
}

fn hours(h: f32) -> String {
    if h < 1.5 { "about an hour".into() } else { format!("about {:.0} hours", h) }
}

fn when(last_s: Option<i64>, now_s: i64) -> &'static str {
    match last_s.map(|t| now_s - t) {
        Some(d) if d < DAY => "most recently today",
        Some(d) if d < 2 * DAY => "most recently yesterday",
        Some(_) => "most recently a few days ago",
        None => "",
    }
}

/// A drive is over 85 % full (at 95 % the card counts as worse than before).
pub fn drive_full(f: &Facts) -> Option<Card> {
    let drives = f.drives?;
    let mut full: Vec<(f64, String, String, u64)> = drives
        .iter()
        .filter_map(|d| Some((d.used_pct()?, d.mount.to_string_lossy().into_owned(), crate::alerts::disk_name(&d.mount.to_string_lossy()), d.avail_bytes)))
        .filter(|(pct, ..)| *pct > FULL_PCT)
        .collect();
    full.sort_by(|a, b| b.0.total_cmp(&a.0));
    if full.is_empty() {
        return None;
    }
    let mut text = full.iter().map(|(pct, _, name, free)| format!("{name} is {pct:.0}% full, with {} free.", size(*free))).collect::<Vec<_>>().join(" ");
    if let Some(c) = f.cleanable.filter(|c| *c > 0) {
        text.push_str(&format!(" Clean up could free about {}.", size(c)));
    }
    let mut c = card("drive_full", text, "A drive that is nearly full slows down, and updates can fail for lack of room.", "cleanup", None, "Open Clean up");
    c.severity = if full[0].0 >= SEVERE_FULL_PCT { 2 } else { 1 };
    c.covers = full.into_iter().map(|x| x.1).collect();
    Some(c)
}

/// Safe-to-clear items total over 5 GB.
pub fn cleanable(f: &Facts) -> Option<Card> {
    let total = f.cleanable.filter(|c| *c > CLEANABLE_OVER)?;
    Some(card("cleanable", format!("Clean up can safely clear about {}.", size(total)), "These are caches and leftovers; the programs make them again if they need them.", "cleanup", None, "Open Clean up"))
}

/// A drive's own verdict is worse than healthy (what its file systems counted is `file_errors`).
pub fn drive_verdict(f: &Facts) -> Option<Card> {
    let drives = f.verdicts?;
    let mut worse: Vec<_> = drives.iter().filter(|d| matches!(d.own().0, Verdict::Watch | Verdict::Replace)).collect();
    if worse.is_empty() {
        return None;
    }
    worse.sort_by_key(|d| std::cmp::Reverse(d.own().0.rank()));
    let text = worse.iter().map(|d| format!("{}: {}. {}", d.model, d.own().0.words(), d.own().1)).collect::<Vec<_>>().join(" ");
    let mut c = card("drive_verdict", text, "Back up what matters to you; the Drives page has the details behind this.", "drives", None, "Open Drives");
    c.severity = if worse.iter().any(|d| d.own().0 == Verdict::Replace) { 2 } else { 1 };
    c.covers = worse.iter().map(|d| d.id.clone()).collect();
    Some(c)
}

/// The file systems on a drive counted errors the owner has not checked yet, or more than when they were checked. One
/// command to copy, for the worst of them; Lunaris never runs it.
pub fn file_errors(f: &Facts) -> Option<Card> {
    use crate::health::fscount::Level;
    let mut open: Vec<_> = f.verdicts?.iter().flat_map(|d| d.files.iter().filter(|c| c.level != Level::Quiet).map(move |c| (d, c))).collect();
    open.sort_by_key(|(_, c)| std::cmp::Reverse((c.level, c.total())));
    let risen = open.first()?.1.level == Level::Risen;
    let covers = open.iter().map(|(d, _)| d.id.clone()).collect();
    // A volume on several drives is on each of their cards, but is one thing to say.
    let mut said: Vec<&str> = Vec::new();
    open.retain(|(_, c)| c.parts.first().is_some_and(|(k, _)| !said.contains(&k.as_str()) && { said.push(k); true }));
    let text = open.iter().map(|(d, c)| format!("{}: {} {}", d.model, c.line, c.note)).collect::<Vec<_>>().join(" ");
    let command = open.iter().find_map(|(_, c)| c.command.clone());
    let how = match command.as_deref() {
        Some(c) if c.contains("btrfs") => "The command below checks every file on the drive. It only reads, changes nothing and may take a while. If it reports uncorrectable errors, the logs name the files. It counts damaged spots again, so the number can rise.",
        None if open.iter().any(|(_, c)| c.check.as_ref().is_some_and(|k| k.places > 0)) => "The Drives page names the damaged files where the system gave their names, and says how to get good copies back. Then check again there.",
        None if open.iter().any(|(_, c)| c.check.as_ref().is_some_and(|k| k.can)) => "The Drives page has a button that checks every file on the drive and then names the damaged ones.",
        Some(_) => "Unmount the drive in Storage first; the command below then checks it. It only reads, changes nothing and may take a while.",
        None => "The Drives page says how it can be checked.",
    };
    let mut c = card("file_errors", text, &format!("Some files there may be damaged. {how} When you have looked into it, press \"I checked this drive\" on the Drives page."), "drives", None, "Open Drives");
    c.copy = command;
    c.severity = if risen { 2 } else { 1 };
    c.covers = covers;
    Some(c)
}

/// The files on the main drive were not checked for a month, or no check is known. Silent while something is wrong with
/// them already: `file_errors` says so and names the same button.
pub fn files_check(f: &Facts, now_s: i64) -> Option<Card> {
    use crate::health::fscount::Level;
    let due = f.files_due?;
    if f.verdicts.unwrap_or_default().iter().flat_map(|d| &d.files).any(|c| c.level != Level::Quiet && c.volume.as_ref() == Some(&due.id)) {
        return None;
    }
    let text = match due.last {
        Some(t) => format!("The files on your main drive were last checked for damage {} days ago.", (now_s - t).max(0) / DAY),
        None => "Lunaris does not know when all the files on your main drive were last checked for damage.".into(),
    };
    Some(card("files_check", text, "A check reads every file and finds a damaged one before you need it. You start it on the Drives page; it asks for your password.", "drives", None, "Open Drives"))
}

/// Apps over 500 MB not used in 3 months, only where what Lunaris has seen covers 3 months.
pub fn apps_unused(f: &Facts, now_s: i64) -> Option<Card> {
    let inv = f.inventory?;
    let cutoff = now_s - UNUSED_DAYS * DAY;
    let list: Vec<u64> = inv
        .apps
        .iter()
        .filter(|a| a.locked.is_none() && a.size.is_some_and(|s| s > BIG_APP) && a.known_since <= cutoff)
        .filter(|a| match a.last_used {
            LastUsed::RunningNow => false,
            LastUsed::At(t) => t < cutoff,
            LastUsed::NotSeenSince(t) => t <= cutoff,
        })
        .filter_map(|a| a.size)
        .collect();
    if list.is_empty() {
        return None;
    }
    let total: u64 = list.iter().sum();
    let text = format!("{} app{} over 500 MB {} not been used in 3 months, {} in all.", list.len(), if list.len() == 1 { "" } else { "s" }, if list.len() == 1 { "has" } else { "have" }, size(total));
    Some(card("apps_unused", text, "Removing what you no longer use frees room. You see the whole list before anything is removed.", "apps", Some("unused"), "Open Apps"))
}

/// The same error over 50 times a day, or a service that failed.
pub fn log_errors(f: &Facts) -> Option<Card> {
    let l = f.log?;
    let repeated = l.repeated.as_ref().filter(|(_, n)| *n > REPEATS_OVER);
    let text = match (l.failed.first(), repeated) {
        (Some(name), Some((src, n))) => format!("{name} failed, and {src} reported the same error {n} times today."),
        (Some(name), None) if l.failed.len() > 1 => format!("{name} and {} more service{} failed.", l.failed.len() - 1, if l.failed.len() == 2 { "" } else { "s" }),
        (Some(name), None) => format!("The service {name} failed."),
        (None, Some((src, n))) => format!("{src} reported the same error {n} times today."),
        (None, None) => return None,
    };
    Some(card("log_errors", text, "Something may not be working as it should; the logs show what was written and when.", "problems", Some("tab=logs"), "Look in the logs"))
}

/// Start-up (not counting the disk-password wait) takes over 30 seconds.
pub fn slow_start(f: &Facts) -> Option<Card> {
    let b = f.boot.filter(|b| b.measured_ms > SLOW_START_MS)?;
    let mut text = format!("Starting the PC takes about {} seconds.", (b.measured_ms as f64 / 1000.0).round() as u64);
    if let Some((name, ms)) = &b.slowest {
        text.push_str(&format!(" The slowest item is {name}, at about {} seconds.", (*ms as f64 / 1000.0).round() as u64));
    }
    Some(card("slow_start", text, "Things that start with the PC make you wait; Startup lets you switch some of them off.", "startup", None, "Open Startup"))
}

/// A background service the owner switched on has failed.
pub fn service_failed(f: &Facts) -> Option<Card> {
    let names = f.failed_owner?;
    let first = names.first()?;
    let text = if names.len() == 1 { format!("The background service {first}, which you switched on, has failed.") } else { format!("{first} and {} more background services you switched on have failed.", names.len() - 1) };
    Some(card("service_failed", text, "It is not doing its job. Startup shows it. What its log says is on Problems, under From the logs.", "startup", None, "Open Startup"))
}

/// The processor or graphics card ran above its alert level for over an hour in the last week.
pub fn hot_hour(f: &Facts, now_s: i64) -> Option<Card> {
    let h = f.history?;
    let mut parts = Vec::new();
    let mut metric = None;
    for (name, id, level, hrs, last) in [("processor", "cpu_temp", h.cpu_level, h.cpu_hours, h.cpu_last_s), ("graphics card", "gpu_temp", h.gpu_level, h.gpu_hours, h.gpu_last_s)] {
        if let Some(level) = level.filter(|_| hrs > HOT_HOURS) {
            parts.push(format!("The {name} ran above its alert level ({level:.0} °C) for {} in the last week, {}.", hours(hrs), when(last, now_s)));
            // History opens on the first reading that was hot.
            metric.get_or_insert(id);
        }
    }
    let arg = format!("metric={}", metric?);
    Some(card("hot_hour", parts.join(" "), "A part slows itself down when it gets too hot. Dust and a blocked vent are the usual cause. History shows when it happened.", "history", Some(&arg), "Open History"))
}

/// Memory was over 90 % full for over an hour in the last week.
pub fn memory_hour(f: &Facts, now_s: i64) -> Option<Card> {
    let h = f.history?;
    if h.mem_hours <= HOT_HOURS {
        return None;
    }
    let text = format!("Memory was over {MEMORY_PCT:.0}% full for {} in the last week, {}.", hours(h.mem_hours), when(h.mem_last_s, now_s));
    Some(card("memory_hour", text, "When memory runs out the computer slows down or closes programs. History shows when it happened.", "history", Some("metric=mem_used"), "Open History"))
}

/// Memory was under real pressure (programs stuck waiting for it) on three or more of the last seven days.
pub fn memory_pressure(f: &Facts) -> Option<Card> {
    let p = f.pressure?;
    let mut text = format!("Memory was under real pressure on {} of the last 7 days.", p.days);
    if !p.top.is_empty() {
        text.push_str(&format!(" The programs holding the most swapped memory now: {}.", p.top.join(", ")));
    }
    Some(card("memory_pressure", text, "Real pressure means programs had to stop and wait for memory, which feels like stutter. Closing the biggest ones, or adding memory, helps. A large swap number on its own is not a problem.", "history", Some("metric=mem_full"), "Open History"))
}

/// A wireless device is projected to reach 10 per cent before tomorrow noon, and it is evening (the log, the
/// projection and "once per cycle" are in `batterylog`; this only words it). No notification: the card is all.
pub fn battery_evening(f: &Facts) -> Option<Card> {
    let e = f.battery?.first()?;
    let off = crate::timeutil::local_offset_s;
    let more = f.battery.map_or(0, |b| b.len() - 1);
    let also = match more {
        0 => String::new(),
        1 => " One more device is low too.".to_string(),
        n => format!(" {n} more devices are low too."),
    };
    let text = format!(
        "{} is at {}% and has been using about {:.0} points a day, so it will probably reach 10% {}. Putting it on charge tonight means it does not stop working while you use it.{also}",
        e.label,
        e.level,
        e.per_day,
        crate::batterylog::when_text(e.t_low_s, crate::now_s(), &off)
    );
    Some(card("battery_evening", text, "This is a guess from how fast the battery has been dropping lately, so \"probably\" and \"about\". Lunaris shows it once for each charge and does not notify.", "history", Some(&format!("battery={}", e.key)), "See the charge history"))
}

/// "Running warmer than before". Two sources, one card. When Lunaris has learned the daily idle and load
/// temperatures well enough to compare (version 5: at least 14 days, and the last seven days against the
/// seven that ended three weeks earlier), it speaks of any part that is 6 °C or more warmer, and says nothing
/// otherwise. Until then the older comparison stands: this week's typical processor temperature is 8 °C or more
/// above the first days on record.
pub fn temp_trend(f: &Facts) -> Option<Card> {
    if let Some(b) = f.baseline.filter(|b| b.judged) {
        let text = crate::tempbase::drift_text(&b.drifts)?;
        let metric = format!("metric={}", b.drifts[0].part.metric_id());
        return Some(card("temp_trend", text, "Compared with this computer's own earlier days, idle with idle and under heavy load (70 per cent or more) with the same, and only when each week has at least five such days. This can be a false alarm: a warmer room, for example the change of season, raises temperatures by several degrees all by itself; Lunaris does not read the room.", "history", Some(&metric), "Open History"));
    }
    let h = f.history?;
    if h.covers_days < TREND_DAYS {
        return None;
    }
    let (now, then) = (h.cpu_typical?, h.cpu_baseline?);
    if now - then < TREND_DEGREES {
        return None;
    }
    let text = format!("The processor typically ran at {now:.0} °C this week, against {then:.0} °C in the first days Lunaris watched. Dust or a fan may be the cause.");
    Some(card("temp_trend", text, "A computer that runs warmer than it used to often needs its fans and vents cleaned.", "history", Some("metric=cpu_temp"), "Open History"))
}

/// Readings are locked, and unlocking can actually help: the processor power reading has its copy-only line,
/// and fans and voltages only when there is a driver that could show them and was not tried in vain.
pub fn sensors_locked(f: &Facts) -> Option<Card> {
    let can = |id: &str| f.locked.is_some_and(|l| l.iter().any(|l| l.can_unlock && l.id == id));
    let (fans, volts, watts) = (can("fans"), can("board_volts"), can("cpu_watts"));
    let words: Vec<&str> = [(fans, "fan"), (volts, "voltage"), (watts, "processor power")].iter().filter(|(on, _)| *on).map(|(_, w)| *w).collect();
    let text = match words.as_slice() {
        [] => return None,
        [one] => format!("The {one} readings are locked on this computer."),
        [rest @ .., last] => format!("The {} and {last} readings are locked on this computer.", rest.join(", ")),
    };
    let why = if fans || volts { "Loading a sensor driver may show what the board measures. It asks for your password once, and lasts until the next restart." } else { "Lunaris has a line that unlocks it. You paste it into a terminal yourself." };
    Some(card("sensors_locked", text, why, "tools", Some("unlock"), "Unlock more sensors"))
}

/// A snapshot list loaded this session holds over 50, or over 50 GB that deleting would free.
pub fn snapshots(f: &Facts) -> Option<Card> {
    let s = f.snapshots?;
    if s.count <= SNAPS_OVER && s.freeable_bytes <= SNAP_BYTES_OVER {
        return None;
    }
    let text = format!("{} snapshots are kept, and deleting the ones you do not need could free about {}.", s.count, size(s.freeable_bytes));
    Some(card("snapshots", text, "Snapshots take room on the drive. The Snapshots page lists them; nothing is deleted without you choosing.", "snapshots", None, "Open Snapshots"))
}

/// "Start with the PC" is on but this desktop does not start it. The line to add is copy-only:
/// Lunaris shows it and never writes it.
pub fn autostart(f: &Facts) -> Option<Card> {
    let a = f.autostart?;
    let (text, why) = match &a.line {
        Some(_) => ("\"Start with the PC\" is on, but this desktop does not start Lunaris by itself. To make it start, add this line to your desktop's config yourself.", "Lunaris only shows the line; it never changes your desktop's own settings."),
        None => ("\"Start with the PC\" is on, but this desktop does not start Lunaris by itself.", "Add Lunaris to your desktop's own start-up list; Lunaris does not change your desktop's settings."),
    };
    let mut c = card("autostart", text.to_string(), why, "settings", None, "Open Settings");
    c.copy = a.line.clone();
    Some(c)
}

/// No start-up line for Lunaris exists. Silent while the older "Start with the PC does nothing here" card
/// speaks (that one already shows the line). The line is copy-only: Lunaris never writes it.
pub fn start_line(f: &Facts) -> Option<Card> {
    let a = f.start_line?;
    if f.autostart.is_some() {
        return None;
    }
    let mut why = String::from(match &a.line {
        Some(_) => "Nothing in your desktop's start-up lines, autostart folders or user services starts it. Add this line to your desktop's config yourself; Lunaris only shows it and never edits that file.",
        None => "Nothing in your desktop's start-up lines, autostart folders or user services starts it. Add Lunaris to your desktop's own start-up list; Lunaris does not change your desktop's settings.",
    });
    if a.includes_unread {
        why.push_str(" Lunaris reads only the main config file, not the files it loads, so use Check again after adding the line.");
    }
    let mut c = card("start_line", "Lunaris does not start with the PC.".to_string(), &why, "settings", Some("at=start"), "Open Settings");
    c.copy = a.line.clone();
    Some(c)
}

fn fan_names(labels: &[String]) -> String {
    match labels {
        [one] => format!("The fan \"{one}\""),
        [first, rest @ ..] => format!("The fan \"{first}\" and {} more", rest.len()),
        [] => String::new(),
    }
}

/// "Fan 2", "Fan 2 and Fan 3", "Fan 2, Fan 3 and 2 more".
fn plain_names(fans: &[&StoppedFan]) -> String {
    match fans {
        [] => String::new(),
        [one] => one.label.clone(),
        [a, b] => format!("{} and {}", a.label, b.label),
        [a, b, rest @ ..] => format!("{}, {} and {} more", a.label, b.label, rest.len()),
    }
}

/// "24 December 2026", for a local day (days since 1970).
fn date_of(day: i64) -> String {
    let (y, m, d) = crate::letter::months::civil_from_days(day);
    format!("{d} {} {y}", crate::letter::store::month_name(m))
}

/// A fan stands still that was turning. The tracker decides which one that is said of, in two ways.
/// In the heat: one named for the processor when that is hot, any other when the processor is very hot, at a heat it
/// was seen turning at, or after a quarter of an hour in the warmth. Of several fans only what is true of each is said.
/// Whatever the heat: one that turned every day before.
pub fn fan_stopped(f: &Facts) -> Option<Card> {
    let stopped = &f.fans?.stopped;
    let first = stopped.first()?;
    let (hot, cool): (Vec<&StoppedFan>, Vec<&StoppedFan>) = stopped.iter().partition(|s| s.hot);
    let (text, why) = if stopped.iter().all(|s| s.always) {
        always_turned(&stopped.iter().collect::<Vec<_>>())
    } else {
        let (text, why) = stopped_in_heat(&hot);
        let more = if cool.len() == 1 { "is not turning either" } else { "are not turning either" };
        (if cool.is_empty() { text } else { format!("{text} {} {more}.", plain_names(&cool)) }, why)
    };
    let fans = stopped.iter().filter(|s| may_rest(s)).map(|s| CardFan { id: s.id.clone(), name: s.label.clone(), button: if stopped.len() == 1 { "It may rest".into() } else { format!("\"{}\" may rest", s.label) }, again: format!("{} stays at {:.0} °C or more for a minute", s.again.0, s.again.1.ceil()) }).collect();
    // Put away for a day, the card comes back at once when it gets to the next of these.
    let severity = if stopped.iter().any(|s| s.at_top) { 3 } else if first.hot { 2 } else if first.named { 1 } else { 0 };
    let about = stopped.iter().map(|s| s.id.clone()).collect();
    Some(Card { fans, about, severity, ..card("fan_stopped", text, &why, "overview", None, "Open the Overview") })
}

/// In the heat only a fan that may be one that rests: not the processor's, and none in a heat in which it would be told
/// anyway. While it is cool any of them may have been unplugged, or may rest from now on.
fn may_rest(s: &StoppedFan) -> bool {
    !s.hot || !s.named && !s.at_top
}

fn always_turned(stopped: &[&StoppedFan]) -> (String, String) {
    let first = stopped[0];
    let (are, have, they) = if stopped.len() == 1 { ("is", "has", "It") } else { ("are", "have", "They") };
    let before = match first.last_day {
        None if stopped.iter().all(|s| s.last_day.is_none()) => format!("{they} {have} turned every day until now."),
        Some(d) if stopped.iter().all(|s| s.last_day == Some(d)) => format!("{they} turned every day until {}.", date_of(d)),
        _ => format!("{they} turned every day before."),
    };
    let mut part = first.part.chars();
    let heat = match part.next() {
        None => String::new(),
        Some(_) if first.temp_c <= HOT_C => " Nothing is too hot yet.".to_string(),
        Some(c) => format!(" {}{} is at {:.0} °C.", c.to_uppercase(), part.as_str(), first.temp_c),
    };
    let own = if !stopped.iter().any(|s| s.named) { "" } else if stopped.len() == 1 { "It probably cools the processor, so look at it soon. " } else { "One of them probably cools the processor, so look at it soon. " };
    // Only of a button that is there: a fan that is told in any case has none.
    let resting: Vec<String> = stopped.iter().filter(|s| may_rest(s)).map(|s| s.label.clone()).collect();
    let rest = match (resting.len(), stopped.len()) {
        (0, _) => "A fan that has stopped can let a part overheat.".to_string(),
        (1, 1) => "If you unplugged it, or it is meant to rest now, press \"It may rest\". If not, it may have come loose, be blocked or be worn out.".to_string(),
        (n, all) if n == all => "If you unplugged them, or they are meant to rest now, press \"may rest\" for each. If not, they may have come loose, be blocked or be worn out.".to_string(),
        _ => format!("{} A fan that has come loose, is blocked or is worn out can let a part overheat.", some_may_rest(&resting)),
    };
    (format!("{} {are} not turning. {before}{heat}", plain_names(stopped)), format!("{own}{rest}"))
}

/// Of a card on which not every fan has the button: what it is for, with the names of those that have it.
pub fn some_may_rest(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => format!("If you unplugged {one}, or it is meant to rest now, press \"may rest\" for it."),
        [first @ .., last] => format!("If you unplugged {} or {last}, or one of them is meant to rest now, press \"may rest\" for it.", first.join(", ")),
    }
}

fn stopped_in_heat(stopped: &[&StoppedFan]) -> (String, String) {
    let first = stopped[0];
    let labels: Vec<String> = stopped.iter().map(|s| s.label.clone()).collect();
    let (part, temp, names) = (&first.part, first.temp_c, fan_names(&labels));
    let one = stopped.len() == 1;
    let (reads, has, was, it) = if one { ("reads", "has", "it was", "it is") } else { ("read", "have", "they were", "they are") };
    let check = format!("{} can let a part overheat. Check that {it} plugged in and turning.", if one { "A fan that has stopped" } else { "Fans that have stopped" });
    if stopped.iter().all(|s| s.long_rest && s.part == *part) {
        let text = format!("{names} {has} stood still for {} minutes or more in all, with {part} above {HOT_C:.0} °C. Earlier {was} turning.", WARM_FOR_S / 60);
        let rest = if one { "If this one should be turning, check that it is plugged in. Lunaris does not know which part it cools." } else { "If these should be turning, check that they are plugged in. Lunaris does not know which parts they cool." };
        (text, if stopped.iter().any(|s| s.named) { check } else { format!("Some fans rest on purpose until it gets warmer. {rest}") })
    } else if first.named && one && part == PROCESSOR {
        (format!("{names} reads 0 while {part}, which it probably sits next to, is at {temp:.0} °C."), format!("{check} The pairing is a guess from the fan's name."))
    } else if stopped.iter().any(|s| s.named || s.very_hot || s.long_rest) {
        (format!("{names} {reads} 0 while {part} is at {temp:.0} °C. Earlier {was} turning."), format!("{check} Lunaris does not know which {} cool{}.", if one { "part this fan" } else { "parts these fans" }, if one { "s" } else { "" }))
    } else {
        (format!("{names} {reads} 0 while {part} is at {temp:.0} °C. Earlier {was} turning at that heat."), format!("{check} Some fans stand still on purpose."))
    }
}

/// A fan has run near full speed for ten minutes while every part is cool.
pub fn fan_loud(f: &Facts) -> Option<Card> {
    let loud = &f.fans?.loud;
    loud.first()?;
    let text = format!("{} has run near full speed for ten minutes while everything is cool.", fan_names(loud));
    Some(card("fan_loud", text, "Nothing is wrong right now, but dust or a fan curve set very high can make a computer louder than it needs to be.", "overview", None, "Open the Overview"))
}

fn days(secs: i64) -> String {
    let d = secs / DAY;
    format!("{d} day{}", if d == 1 { "" } else { "s" })
}

/// Package updates have waited more than 14 days (counted from when Lunaris first saw them waiting, or
/// from the last system update, whichever shows the longer wait), and at least one waits now.
pub fn updates_waiting(f: &Facts, now_s: i64) -> Option<Card> {
    let u = f.updates.filter(|u| u.count > 0)?;
    let limit = crate::updates::WAITED_DAYS * DAY;
    let waited = u.waiting_since.filter(|t| *t <= now_s).map(|t| now_s - t);
    let since_update = u.last_update_s.filter(|t| *t <= now_s).map(|t| now_s - t);
    if !(waited.is_some_and(|w| w > limit) || since_update.is_some_and(|w| w > limit)) {
        return None;
    }
    let n = u.count;
    let mut text = format!("{n} update{} {} waiting.", if n == 1 { "" } else { "s" }, if n == 1 { "is" } else { "are" });
    if let Some(w) = waited.filter(|w| *w > limit) {
        text.push_str(&format!(" {} been waiting for about {}.", if n == 1 { "It has" } else { "They have" }, days(w)));
    }
    if let Some(l) = since_update {
        text.push_str(&format!(" The last system update was {} ago.", days(l)));
    }
    let mut c = card("updates_waiting", text, "Updates carry security fixes. Lunaris never installs anything; the Apps page lists them and shows the command to run yourself.", "apps", None, "Open Apps");
    c.copy = Some(u.command.clone());
    Some(c)
}

/// What the after-update check found, for three days after it was made. Plain words; it never says "your
/// update broke something", only what is new since.
pub fn after_update(f: &Facts, now_s: i64) -> Option<Card> {
    let a = f.after?;
    let d = &a.done;
    if d.done_s > now_s || now_s - d.done_s > crate::updates::after::CARD_LIFE_S {
        return None;
    }
    let date = crate::updates::after::long_date(d.tx_s);
    const MAX: usize = 5;
    let list = |v: &[String]| -> String {
        let shown = v.iter().take(MAX).cloned().collect::<Vec<_>>().join(", ");
        if v.len() > MAX { format!("{shown} and {} more", v.len() - MAX) } else { shown }
    };
    let mut parts = Vec::new();
    if !d.new_failed.is_empty() {
        parts.push(format!("{} {} failing that was not failing before: {}.", d.new_failed.len(), if d.new_failed.len() == 1 { "service is" } else { "services are" }, list(&d.new_failed)));
    }
    if !d.new_crashes.is_empty() {
        parts.push(format!("{} since: {}.", if d.new_crashes.len() == 1 { "A program has crashed" } else { "Programs have crashed" }, list(&d.new_crashes)));
    }
    let nothing = parts.is_empty();
    let text = if nothing {
        let mut t = format!("Since the update on {date}: nothing new is failing.");
        if !d.failed_compared {
            t.push_str(" (Failed services were not compared, because Lunaris was not running when the update was made.)");
        }
        t
    } else {
        format!("Since the update on {date}: {}", parts.join(" "))
    };
    let (page, button, arg) = ("problems", "Look in the logs", Some("tab=logs"));
    let mut c = card("after_update", text, "Lunaris compared what fails now with what failed just before the update. It looks again only once after each update.", page, arg, button);
    if let Some((pre, post, _)) = &a.snapshot {
        c.extra = Some(super::Extra { text: format!("A snapshot was taken just before this update (number {pre}) and one just after (number {post}). If something broke, you can go back to the earlier one."), page: "snapshots", page_arg: None, button: "Open Snapshots" });
    }
    Some(c)
}

/// The last game session, for a day after it ended: plain numbers, and a judgement only when a temperature
/// passed its alert level. Never while a game is fullscreen.
pub fn game_recap(f: &Facts) -> Option<Card> {
    let g = f.game.filter(|g| !g.open)?;
    let text = crate::games::recap_text(&g.record, g.cpu_limit, g.gpu_limit);
    let arg = Some(g.key.as_str()).filter(|k| !k.is_empty()).map(|k| format!("game={k}"));
    Some(card("game_recap", text, "These are the numbers Lunaris saw while the game was fullscreen. Every game's sessions of the last year are on the Games page.", "games", arg.as_deref(), "Open Games"))
}

/// A game's last three sessions averaged clearly hotter than its own earlier ones (see `games::summary::runs_hotter`).
/// The words name the part and both figures, and the usual causes without saying which one it is.
pub fn game_hotter(f: &Facts) -> Option<Card> {
    let g = f.game_hot?;
    let h = &g.hotter;
    let more = match g.others {
        0 => String::new(),
        1 => " One other game does too.".to_string(),
        n => format!(" {n} other games do too."),
    };
    let text = format!("{} has been running hotter lately: the {} averaged {:.0} °C over its last {} sessions, against a usual {:.0} °C in the {} before.{more} A warmer room, dust, a fan that has slowed down, old thermal paste or different game settings can all do this; Lunaris cannot tell which.", g.name, h.part, h.recent, crate::games::summary::HOT_RECENT, h.usual, h.earlier);
    Some(card("game_hotter", text, "Compared with the same game's own earlier sessions, so a game that is simply heavier does not count.", "games", Some(&format!("game={}", g.key)), "Open Games"))
}

/// A game's last session averaged clearly fewer frames per second than the five before it (see `games::summary::ran_slower`).
pub fn game_slower(f: &Facts) -> Option<Card> {
    let g = f.game_slow?;
    let s = &g.slower;
    let text = format!("{} ran slower last time: {:.0} frames per second on average, against a usual {:.0} over the {} sessions before ({:.0}% lower). A game or driver update, heat, a background program or different game settings can all do this; Lunaris cannot tell which.", g.name, s.last, s.usual, s.previous, s.below_pct);
    Some(card("game_slower", text, "Compared with the same game's own earlier sessions that were played with the same overlay setting, using the frame rate its own overlay logged.", "games", Some(&format!("game={}", g.key)), "Open Games"))
}

/// Programs that crashed this many times today are "keeping on" crashing.
pub const CRASH_LOOP_TIMES: usize = 3;

/// One program crashed three or more times today (from the same Logs summary the Logs page shows).
pub fn crash_loop(f: &Facts) -> Option<Card> {
    let crashes = f.crashes?;
    let mut count: std::collections::BTreeMap<&str, (usize, &str)> = Default::default();
    for (program, signal) in crashes {
        let e = count.entry(program.as_str()).or_insert((0, signal.as_str()));
        e.0 += 1;
    }
    let (program, (n, signal)) = count.into_iter().filter(|(p, (n, _))| *n >= CRASH_LOOP_TIMES && *p != "a program").max_by_key(|(p, (n, _))| (*n, std::cmp::Reverse(*p)))?;
    let why = crate::crashes::signal_sentence(signal);
    let text = format!("{program} has crashed {n} times today.{}{why}", if why.is_empty() { "" } else { " " });
    Some(card("crash_loop", text, "A program that keeps stopping on its own usually has a broken setting, a bad update or a failing add-on. The logs list each crash.", "problems", Some("tab=logs"), "Look in the logs"))
}

// ---- Version 12: restart, settings files left by updates, firmware ----

/// A running part is older than the installed one (`updates::restart` decides). No button to restart.
pub fn restart_needed(f: &Facts) -> Option<Card> {
    let n = f.restart?;
    let mut c = card("restart_needed", n.text(), n.until_then(), "apps", Some("updates"), "Open Apps");
    c.severity = n.severity();
    c.can_hide_for_good = !super::hide::day_only(c.kind, c.severity);
    c.hide_days = (super::hide::not_now_s(c.kind, c.severity) / super::hide::DAY_S) as u32;
    Some(c)
}

pub fn settings_files(f: &Facts) -> Option<Card> {
    let n = f.settings_files.filter(|n| *n > 0)?;
    let text = if n == 1 { "1 settings file is waiting after updates.".to_string() } else { format!("{n} settings files are waiting after updates.") };
    Some(card("settings_files", text, "An update left new settings beside yours, or set yours aside. The Apps page lists each file and what differs; Lunaris changes none of them.", "apps", Some("updates"), "Open Apps"))
}

pub fn firmware_update(f: &Facts) -> Option<Card> {
    let text = match f.firmware? {
        [] => return None,
        [one] => format!("A firmware update is waiting for {one}."),
        [first, rest @ ..] => format!("Firmware updates are waiting for {first} and {} more.", rest.len()),
    };
    Some(card("firmware_update", text, "The Apps page shows the versions and the command to run yourself. Keep the PC on power while it installs.", "apps", Some("updates"), "Open Apps"))
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
