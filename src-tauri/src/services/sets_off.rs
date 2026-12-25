//! What a start sets off besides the unit itself. The system works a start out as a whole: what a unit needs or wants
//! comes along, and what those need, also through units that are on already; whatever cannot run beside any of them is
//! stopped, with everything that hangs on it. This follows the same lines through what `systemctl show` says of all
//! units. Pure, like `which`.

use super::which::Unit;
use std::collections::{HashMap, HashSet};

/// Every unit the service manager knows, by any of its names.
#[derive(Default)]
pub struct Units {
    all: Vec<Unit>,
    at: HashMap<String, usize>,
}

impl Units {
    pub fn add(&mut self, more: Vec<Unit>) {
        for u in more {
            let i = self.all.len();
            for n in std::iter::once(u.get("Id")).chain(u.list("Names")) {
                self.at.insert(n.to_string(), i);
            }
            self.all.push(u);
        }
    }

    pub fn get(&self, name: &str) -> Option<&Unit> {
        self.at.get(name).map(|i| &self.all[*i])
    }

    /// The units these lists of `u` name, as far as they are known.
    pub fn of<'a>(&'a self, u: &Unit, keys: &[&str]) -> Vec<&'a Unit> {
        keys.iter().flat_map(|k| u.list(k)).filter_map(|n| self.get(n)).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    /// The start brings it along, or something it brings along sets it off.
    Along,
    /// After a run without an error.
    Then,
    /// After a failure.
    Failed,
}

pub struct Extra<'a> {
    pub unit: &'a Unit,
    pub how: How,
    /// Every start on this PC brings it along, so it says nothing about this one.
    pub everyday: bool,
}

#[derive(Default)]
pub struct Sets<'a> {
    /// What is off now and may be started.
    pub starts: Vec<Extra<'a>>,
    /// What runs now and would be stopped.
    pub stops: Vec<&'a Unit>,
    /// Names nothing is known about: with one of these the answer is not complete.
    pub unseen: Vec<String>,
}

const PULLS: [&str; 4] = ["Requires", "BindsTo", "Wants", "Upholds"];
const NOT_BESIDE: [&str; 2] = ["Conflicts", "ConflictedBy"];
/// What goes down with a unit that is stopped.
const HANGS_ON: [&str; 5] = ["RequiredBy", "BoundBy", "RequisiteOf", "ConsistsOf", "PropagatesStopTo"];

pub fn is_on(u: &Unit) -> bool {
    !matches!(u.get("ActiveState"), "" | "inactive" | "failed" | "deactivating")
}

/// What the start of any ordinary service brings along: everything behind `basic.target`.
fn everyday(units: &Units) -> HashSet<&str> {
    let mut seen = HashSet::new();
    let mut left: Vec<&Unit> = units.get("basic.target").into_iter().collect();
    while let Some(u) = left.pop() {
        if seen.insert(u.get("Id")) {
            left.extend(units.of(u, &PULLS));
        }
    }
    seen
}

/// Whether there is something to say about it: a group, a device or a unit that is not there is not started.
fn counts(u: &Unit, everyday: bool) -> bool {
    let kind = u.get("Id").rsplit('.').next().unwrap_or("");
    // One of the everyday ones that its own conditions left out at the last start of anything is left out again.
    let left_out = everyday && u.get("ConditionResult") == "no" && !matches!(u.get("ConditionTimestampMonotonic"), "" | "0");
    !is_on(u) && u.get("LoadState") == "loaded" && !left_out && !matches!(kind, "slice" | "scope" | "device")
}

pub fn sets_off<'a>(units: &'a Units, root: &'a Unit) -> Sets<'a> {
    let every = everyday(units);
    let mut out = Sets::default();
    let mut seen = HashSet::new();
    // What comes along is worked through first: a unit that would be started either way comes along. The flag: what a
    // clock or a watcher starts is what it is there for, and is said in its own words (`which::may`).
    let mut left: [Vec<(&Unit, bool)>; 3] = [vec![(root, true)], vec![], vec![]];
    while let Some((i, (u, told))) = (0..3).find_map(|i| left[i].pop().map(|x| (i, x))) {
        let (id, how) = (u.get("Id"), [How::Along, How::Then, How::Failed][i]);
        // What is not there, or switched off for good, gets no start at all, so nothing follows from it.
        if !seen.insert(id) || (!told && u.get("LoadState") != "loaded") {
            continue;
        }
        let everyday = every.contains(id);
        if !told && counts(u, everyday) {
            out.starts.push(Extra { unit: u, how, everyday });
        }
        let is_root = std::ptr::eq(u, root);
        let mut roads: Vec<(&str, How)> = PULLS.map(|k| (k, how)).to_vec();
        // Only one that is started now can end, fail or set off another one because of it.
        if is_root || counts(u, everyday) {
            roads.extend([("Triggers", how), ("OnSuccess", if how == How::Failed { how } else { How::Then }), ("OnFailure", How::Failed)]);
        }
        for (key, how) in roads {
            for name in u.list(key) {
                match units.get(name) {
                    Some(x) => left[how as usize].push((x, is_root && key == "Triggers")),
                    None => out.unseen.push(name.to_string()),
                }
            }
        }
        for name in NOT_BESIDE.iter().flat_map(|k| u.list(k)) {
            match units.get(name) {
                Some(x) => stop(units, x, root, &mut out.stops),
                None => out.unseen.push(name.to_string()),
            }
        }
    }
    out
}

/// `x` and everything that is on and hangs on it.
fn stop<'a>(units: &'a Units, x: &'a Unit, root: &Unit, stops: &mut Vec<&'a Unit>) {
    let mut left = vec![x];
    while let Some(u) = left.pop() {
        if is_on(u) && !std::ptr::eq(u, root) && !stops.iter().any(|s| s.get("Id") == u.get("Id")) {
            stops.push(u);
            left.extend(units.of(u, &HANGS_ON));
        }
    }
}
