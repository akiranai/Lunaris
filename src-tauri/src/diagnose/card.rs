//! The verdict rules (`settle`) and the diagnosis card the window shows (`build_card`). Pure: no reading, no
//! running; everything comes in as data.

use super::timing::Timing;
use super::catalogue::Family;
use super::{FindingFacts, UsbFacts, Verdict};
use crate::advice::fixit::StepView;
use serde::Serialize;

fn level(v: Verdict) -> i32 {
    v as i32
}

fn from_level(n: i32) -> Verdict {
    match n {
        i32::MIN..=0 => Verdict::Harmless,
        1 => Verdict::Look,
        _ => Verdict::Attention,
    }
}

/// The family's verdict, moved by what is known and kept between its floor and ceiling. Start from the family's
/// verdict; one step up when it is still happening (last seen within ten minutes) or its count is rising (not for
/// a start-up-only message: being near boot makes anything recent); `raise_when_repeated` lifts it to "worth a look"
/// from five times or two bursts; `startup_only` goes up one step when it also came after start-up; a drive that
/// is not healthy makes it "needs attention"; one step down when it came once, over an hour ago. A service goes by how
/// often it failed instead: once is "worth a look" and more often "needs attention", however long ago. Then the floor
/// and ceiling: a family that can mean data loss has the floor "needs attention" and nothing lowers it.
pub fn settle(f: &Family, t: &Timing, facts: &FindingFacts) -> Verdict {
    let mut n = level(f.verdict);
    if (t.recent || t.rising) && !f.startup_only {
        n += 1;
    }
    if f.startup_only && t.after_startup {
        n += 1;
    }
    if f.raise_when_repeated && (t.count >= 5 || t.bursts.len() >= 2) {
        n = n.max(level(Verdict::Look));
    }
    if t.count == 1 && t.last_age_s > 3600 {
        n -= 1;
    }
    if facts.drives.iter().any(|d| d.health_ok == Some(false)) {
        n = level(Verdict::Attention);
    }
    // A kernel report from code that stores files sits next to data loss: never a built-in "harmless".
    if facts.kernel_origin.iter().any(|o| o.storage) {
        n = n.max(level(Verdict::Look));
    }
    if let Some(failures) = facts.failures {
        n = level(if failures > 1 || facts.held_back { Verdict::Attention } else { Verdict::Look });
    }
    n = n.clamp(level(f.floor), level(f.ceiling));
    from_level(n)
}

#[derive(Clone, Debug, Serialize)]
pub struct CardView {
    pub title: String,
    pub verdict: Option<Verdict>,
    pub what: String,
    pub impact: String,
    pub facts: Vec<String>,
    pub missing: Vec<String>,
    pub timing: String,
    pub steps: Vec<StepView>,
    pub samples: Vec<String>,
    pub can_ignore: bool,
}

fn clip(s: &str, n: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(n).collect()
}

fn times(n: u64) -> String {
    if n == 1 {
        "once".into()
    } else {
        format!("{n} times")
    }
}

/// The most damaged files the card names.
const DAMAGED_SHOWN: usize = 5;

/// A long name keeps its start and its end (where the file's own name is).
fn clip_middle(s: &str, n: usize) -> String {
    let c: Vec<char> = s.chars().filter(|c| !c.is_control()).collect();
    if c.len() <= n {
        return c.into_iter().collect();
    }
    let head = n / 3;
    format!("{}…{}", c[..head].iter().collect::<String>(), c[c.len() - (n - head - 1)..].iter().collect::<String>())
}

/// How many damaged files the log names, and the first few. "At least", because the kernel limits how often it writes.
fn damaged_lines(files: &[super::DamagedFile]) -> Vec<String> {
    let n = files.len();
    if n == 0 {
        return Vec::new();
    }
    let shown = if n > DAMAGED_SHOWN { " The newest five are listed here." } else { "" };
    let mut lines = vec![format!("The log names at least {n} damaged {}.{shown} The system limits how often it writes such lines, so there can be more.", if n == 1 { "file" } else { "files" })];
    for f in files.iter().take(DAMAGED_SHOWN) {
        let mut l = format!("Damaged file: {}.", clip_middle(&f.name, 180));
        match f.other_names {
            0 => {}
            1 => l.push_str(" The same file has one more name on the drive."),
            k => l.push_str(&format!(" The same file has {k} more names on the drive.")),
        }
        if f.in_use == Some(false) {
            l.push_str(" It was met in a part of the drive that is not in use now, such as an old snapshot.");
        }
        if f.replaced {
            l.push_str(" Another file is at that place now. If the old one was moved, or an old snapshot holds it, that copy is still damaged.");
        }
        lines.push(l);
    }
    lines
}

fn usb_lines(u: &UsbFacts) -> Vec<String> {
    let mut lines = Vec::new();
    for p in &u.ports {
        let mut l = format!("Socket {}: logged {}", clip(&p.name, 40), times(p.logged));
        if let Some(c) = p.over_current_count {
            l.push_str(&format!("; the socket's own counter has cut its power {} so far", times(c)));
        }
        l.push('.');
        lines.push(l);
    }
    for (a, b) in &u.one_hub_pairs {
        lines.push(format!("{} and {} are the same hub seen on two buses (one finding, not two), so the hub itself may be the cause.", clip(a, 40), clip(b, 40)));
    }
    // One occupant line per physical socket: the second name of a pair says the same thing.
    for p in &u.ports {
        if u.one_hub_pairs.iter().any(|(_, b)| *b == p.name) {
            continue;
        }
        match &p.occupant {
            Some(Some(name)) => lines.push(format!("In {}: {}.", clip(&p.name, 40), clip(name, 80))),
            Some(None) => lines.push(format!("Nothing is plugged into {}.", clip(&p.name, 40))),
            None => {}
        }
    }
    match (&u.hub_name, u.neighbours.is_empty()) {
        (Some(h), _) => lines.push(format!("The hub is called {}.", clip(h, 80))),
        (None, false) => lines.push(format!("Also on that hub: {}.", u.neighbours.iter().map(|n| clip(n, 80)).collect::<Vec<_>>().join(", "))),
        (None, true) => {}
    }
    lines
}

/// The card: plain words, the facts that were read, what could not be read, the timing sentence, the steps and up to
/// three sample lines. `f` is `None` for a message the catalogue does not know (then `verdict` is `None` too, or a
/// remembered verdict from elsewhere); a message can be put on the ignore list only when a built-in family judged
/// it harmless, it cannot mean data loss and it can never rise to "needs attention".
pub fn build_card(f: Option<&Family>, groups: &[crate::logs::GroupDetail], facts: &FindingFacts, verdict: Option<Verdict>, timing: String) -> CardView {
    let mut samples: Vec<String> = Vec::new();
    for s in groups.iter().flat_map(|g| g.samples.iter()) {
        let s = clip(s, 300);
        if samples.len() < 3 && !samples.contains(&s) {
            samples.push(s);
        }
    }
    let Some(f) = f else {
        return CardView {
            title: "A message Lunaris does not know".into(),
            verdict,
            what: "Lunaris does not recognise this message, and it does not guess what it means.".into(),
            impact: "Lunaris cannot say whether it matters. The lines below are what to look up.".into(),
            facts: Vec::new(),
            missing: Vec::new(),
            timing,
            steps: Vec::new(),
            samples,
            can_ignore: false,
        };
    };
    let mut lines = Vec::new();
    if let Some(u) = &facts.usb {
        lines.extend(usb_lines(u));
    }
    for d in &facts.drives {
        let mut l = format!("Drive {}", clip(&d.device, 40));
        if let Some(m) = &d.mount {
            l.push_str(&format!(", mounted at {}", clip(m, 80)));
        }
        if let Some(m) = &d.model {
            l.push_str(&format!(" ({})", clip(m, 60)));
        }
        match &d.health_word {
            Some(w) => l.push_str(&format!(": health reads as {}.", clip(w, 40))),
            None => l.push('.'),
        }
        lines.push(l);
    }
    lines.extend(damaged_lines(&facts.damaged));
    for p in facts.programs.iter().chain(facts.crashed.iter().filter(|c| !facts.programs.contains(c))) {
        let crashed = facts.crashed.contains(p);
        lines.push(format!("Program: {}{}.", clip(p, 60), if crashed { " (it is in the crash list)" } else { "" }));
    }
    for o in &facts.kernel_origin {
        let kind = super::fold::kind_of(o.driver.as_deref());
        lines.push(match (&o.driver, &o.function) {
            (Some(d), Some(func)) => format!("The report names {} ({kind}), in the part called {}.", clip(d, 40), clip(func, 80)),
            (Some(d), None) => format!("The report names {} ({kind}).", clip(d, 40)),
            (None, Some(func)) => format!("The report names the part called {}, in {kind}.", clip(func, 80)),
            (None, None) => continue,
        });
    }
    if facts.kernel_origin.iter().any(|o| o.storage) {
        lines.push("It came from code that stores files (a file system or a drive's driver), so Lunaris keeps it at least at \"worth a look\": back up what matters if it comes again.".to_string());
    }
    for (u, owner) in &facts.units {
        lines.push(format!("Service: {}{}.", clip(u, 100), if *owner { " (your own, not the system's)" } else { "" }));
    }
    if facts.held_back {
        lines.push("A service was started too often in a short time, so the system stopped starting it.".to_string());
    } else if let Some(n) = facts.failures.filter(|n| *n > 1) {
        lines.push(if facts.units.len() > 1 { format!("The one that failed most often failed {n} times.") } else { format!("It failed {n} times.") });
    }
    let impact = match (verdict, f.harmless_reason) {
        (Some(Verdict::Harmless), Some(why)) => format!("{why} {}", f.impact),
        _ => f.impact.to_string(),
    };
    CardView {
        title: f.title.to_string(),
        verdict,
        what: f.what.to_string(),
        impact,
        facts: lines,
        missing: facts.missing.iter().map(|m| clip(m, 200)).collect(),
        timing,
        steps: (f.steps)(facts).iter().map(|s| s.view()).collect(),
        samples,
        // Never for a message that can mean data loss, nor for one that can grow to "needs attention": ignoring it
        // at its quietest would hide its later, serious repeats too.
        can_ignore: verdict == Some(Verdict::Harmless) && !f.data_loss && f.ceiling != Verdict::Attention,
    }
}
