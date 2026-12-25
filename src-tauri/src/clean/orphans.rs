//! "Packages nothing needs any more": which of them may go. The rules are the ones the Apps page uses
//! (`apps::remove::Facts`), so what is locked there is kept here.

use crate::apps::remove::Facts;
use crate::apps::RECORDS_UNREADABLE;
use crate::elevate;
use crate::runner::Runner;
use crate::scan::models::Models;
use serde::Serialize;

/// A package on the list that stays, and why.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Kept {
    pub name: String,
    pub reason: String,
}

/// The packages that came in as helpers and that no installed package needs, read now. None when the
/// package manager could not be asked.
pub(super) fn listed(runner: &dyn Runner) -> Option<Vec<String>> {
    match super::run_text(runner, &["pacman", "-Qdtq"]) {
        // 1 with nothing printed: there are none.
        Some((0 | 1, t)) => Some(t.lines().map(str::trim).filter(|n| elevate::valid_package_name(n)).map(String::from).collect()),
        _ => None,
    }
}

/// Splits `names` into what may go and what is kept. Refuses the whole list when the package records cannot be
/// trusted: a rule that cannot be checked is not taken as passed.
pub(super) fn sort_out(names: Vec<String>, facts: &Facts) -> Result<(Vec<String>, Vec<Kept>), String> {
    if !names.is_empty() && !facts.trusted() {
        return Err(format!("{RECORDS_UNREADABLE}, so Lunaris will not remove any packages."));
    }
    let (mut go, mut kept) = (Vec::new(), Vec::new());
    for name in names {
        match facts.refusal(&name, false) {
            Some(reason) => kept.push(Kept { name, reason: reason.to_string() }),
            None if !facts.knows(&name) => kept.push(Kept { name, reason: "Lunaris could not find its record".into() }),
            None => match facts.models(&name) {
                Models::None => go.push(name),
                Models::Some => kept.push(Kept { name, reason: "It holds AI model files".into() }),
                Models::CannotTell => kept.push(Kept { name, reason: "Lunaris cannot tell whether it holds AI model files".into() }),
            },
        }
    }
    Ok((go, kept))
}
