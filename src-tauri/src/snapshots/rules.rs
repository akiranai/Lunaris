//! What may be deleted and what may be typed. Enforced here in the backend, so
//! a window that sends something odd cannot get past it.

use super::Snap;
use std::collections::{BTreeSet, HashMap};

/// Letters, digits, space and `. , - _`; 1 to 60 characters, not only spaces.
pub fn description_ok(s: &str) -> bool {
    let n = s.chars().count();
    (1..=60).contains(&n) && s.chars().any(|c| c != ' ') && s.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | ',' | '-' | '_'))
}

/// The ticked numbers plus every pair partner, ascending. Refuses anything that
/// was not in the loaded list, the current system, the snapshot in use or the
/// one the system starts from (also when it only comes along as a partner).
pub fn check_delete(all: &[Snap], wanted: &[u64]) -> Result<Vec<u64>, String> {
    if wanted.is_empty() {
        return Err("Nothing was ticked.".into());
    }
    let by: HashMap<u64, &Snap> = all.iter().map(|s| (s.number, s)).collect();
    let mut set: BTreeSet<u64> = BTreeSet::new();
    for n in wanted {
        let s = by.get(n).ok_or_else(|| format!("Snapshot {n} is not in the list Lunaris loaded."))?;
        if s.locked {
            return Err(format!("Snapshot {n} cannot be deleted: it is the current system, the one in use, or the one the system starts from."));
        }
        set.insert(*n);
    }
    // Pairs go together: follow the links in both directions until nothing new joins.
    let mut todo: Vec<u64> = set.iter().copied().collect();
    while let Some(n) = todo.pop() {
        let mut near: Vec<u64> = by[&n].pair.into_iter().collect();
        near.extend(all.iter().filter(|s| s.pair == Some(n)).map(|s| s.number));
        for m in near {
            let Some(s) = by.get(&m) else { continue };
            if s.locked {
                return Err(format!("Snapshot {n} belongs together with snapshot {m}, which cannot be deleted."));
            }
            if set.insert(m) {
                todo.push(m);
            }
        }
    }
    Ok(set.into_iter().collect())
}

/// Whether deleting `numbers` would leave nothing the owner could go back to: no
/// DELETABLE snapshot remains. The current system (0) and the locked ones (in use,
/// or the one the system starts from) do not count as something left.
pub fn leaves_none(all: &[Snap], numbers: &[u64]) -> bool {
    all.iter().filter(|s| s.number != 0 && !s.locked).all(|s| numbers.contains(&s.number))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshots::SnapKind;

    fn snap(number: u64, pair: Option<u64>, locked: bool) -> Snap {
        Snap { number, kind: SnapKind::Manual, time_s: Some(1), description: String::new(), pair, kept: false, locked, used_bytes: None }
    }

    fn list() -> Vec<Snap> {
        vec![snap(0, None, true), snap(1, None, false), snap(2, Some(3), false), snap(3, Some(2), false), snap(4, None, true), snap(5, None, false)]
    }

    #[test]
    fn pair_is_added_to_the_selection() {
        assert_eq!(check_delete(&list(), &[3]).unwrap(), vec![2, 3]);
        assert_eq!(check_delete(&list(), &[2, 1]).unwrap(), vec![1, 2, 3]);
        assert_eq!(check_delete(&list(), &[3, 2, 3]).unwrap(), vec![2, 3], "duplicates are harmless");
    }

    #[test]
    fn pair_link_found_even_when_only_the_other_side_points() {
        let mut l = list();
        l[3].pair = None; // 3 no longer points back; 2 still points at 3
        assert_eq!(check_delete(&l, &[3]).unwrap(), vec![2, 3]);
    }

    #[test]
    fn orphan_half_deletes_alone() {
        let l = vec![snap(0, None, true), snap(8, None, false), snap(9, None, false)];
        assert_eq!(check_delete(&l, &[8]).unwrap(), vec![8]);
    }

    #[test]
    fn zero_active_default_refused() {
        assert!(check_delete(&list(), &[0]).is_err());
        assert!(check_delete(&list(), &[4]).is_err());
        assert!(check_delete(&list(), &[1, 4]).is_err(), "one bad number refuses the whole selection");
    }

    #[test]
    fn partner_that_is_locked_refuses() {
        let mut l = list();
        l[3].locked = true;
        assert!(check_delete(&l, &[2]).is_err());
    }

    #[test]
    fn number_not_in_list_refused() {
        assert!(check_delete(&list(), &[99]).is_err());
        assert!(check_delete(&list(), &[]).is_err());
    }

    #[test]
    fn leaves_none_needs_the_extra_tick() {
        let l = vec![snap(0, None, true), snap(1, None, false), snap(2, Some(3), false), snap(3, Some(2), false)];
        assert!(leaves_none(&l, &[1, 2, 3]));
        assert!(!leaves_none(&l, &[2, 3]));
        assert!(leaves_none(&list(), &[1, 2, 3, 5]), "the one in use (locked) is not something to go back to");
        assert!(!leaves_none(&list(), &[1, 2, 3]), "5 stays");
    }

    #[test]
    fn description_rule() {
        let ok = ["Before the big change", "a", "x.y,z-w_1", "Über Straße", &"a".repeat(60)];
        let bad = ["", " ", "   ", "a;b", "a\nb", "a/b", "a'b", "a\"b", "a$b", "a`b", "a\\b", "a(b)", "a&b", "a|b", "a*b", "a\tb", &"a".repeat(61)];
        for g in ok {
            assert!(description_ok(g), "{g:?}");
        }
        for b in bad {
            assert!(!description_ok(b), "{b:?}");
        }
    }
}
