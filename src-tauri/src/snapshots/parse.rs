//! Reads what `snapper --jsonout list` prints. Tolerant of extra keys, missing
//! keys and numbers written as text; refuses (with one plain line) anything it
//! cannot be sure about, because a wrong snapshot number could be deleted.

use super::{Snap, SnapKind};
use serde_json::Value;
use std::collections::HashMap;

pub const NOT_UNDERSTOOD: &str = "Lunaris could not understand what the snapshot tool printed, so it shows nothing.";

const MAX_DESCRIPTION: usize = 200;

fn number(v: Option<&Value>) -> Option<u64> {
    match v? {
        Value::Number(n) => n.as_u64().or_else(|| n.as_f64().filter(|f| *f >= 0.0 && f.fract() == 0.0 && *f < 9e15).map(|f| f as u64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn flag(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => matches!(s.trim().to_ascii_lowercase().as_str(), "yes" | "true" | "+" | "1"),
        _ => false,
    }
}

fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// One line of plain text: control characters become spaces, long ones are cut.
fn tidy(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(MAX_DESCRIPTION).collect::<String>().trim().to_string()
}

/// "YYYY-MM-DD HH:MM:SS" in the machine's local time, as seconds since 1970.
pub(crate) fn local_epoch(s: &str) -> Option<i64> {
    let (d, t) = s.trim().split_once(' ')?;
    let n = |p: &str| p.trim().parse::<i32>().ok();
    let mut dp = d.split('-');
    let (y, mo, da) = (n(dp.next()?)?, n(dp.next()?)?, n(dp.next()?)?);
    let mut tp = t.trim().split(':');
    let (h, mi, se) = (n(tp.next()?)?, n(tp.next()?)?, n(tp.next()?)?);
    if dp.next().is_some() || tp.next().is_some() || !(1970..=9999).contains(&y) || !(1..=12).contains(&mo) || !(1..=31).contains(&da) || !(0..=23).contains(&h) || !(0..=59).contains(&mi) || !(0..=60).contains(&se) {
        return None;
    }
    // SAFETY: `tm` is plain data; mktime only reads and normalises it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = y - 1900;
    tm.tm_mon = mo - 1;
    tm.tm_mday = da;
    tm.tm_hour = h;
    tm.tm_min = mi;
    tm.tm_sec = se;
    tm.tm_isdst = -1;
    let t = unsafe { libc::mktime(&mut tm) };
    // A day that does not exist (31 February) is moved by mktime: refuse it.
    (t != -1 && tm.tm_mday == da && tm.tm_mon == mo - 1).then_some(t as i64)
}

struct Raw {
    snap: Snap,
    is_pre: bool,
    is_post: bool,
    pre_number: Option<u64>,
    /// The row carries a `default` or an `active` key at all.
    has_in_use_key: bool,
}

fn entry(v: &Value) -> Option<Raw> {
    let o = v.as_object()?;
    let num = number(o.get("number"))?;
    let typ = text(o.get("type")).to_ascii_lowercase();
    let cleanup = text(o.get("cleanup")).to_ascii_lowercase();
    let description = tidy(&text(o.get("description")));
    let important = o.get("userdata").and_then(|u| u.as_object()).is_some_and(|u| flag(u.get("important")));
    let user = text(o.get("user"));
    // The table: pre/post by type; number 0 is the current system; "timeline" cleanup is Hourly;
    // exactly "boot" made by root is At start-up; an empty clean-up with a description that is
    // not "boot" is Made by you; everything else is Other with the tool's own word.
    let kind = match typ.as_str() {
        "pre" => SnapKind::PreUpdate,
        "post" => SnapKind::PostUpdate,
        "single" if num == 0 => SnapKind::Other("current system".into()),
        "single" if cleanup == "timeline" => SnapKind::Hourly,
        "single" if description == "boot" && user == "root" => SnapKind::Boot,
        "single" if cleanup.is_empty() && !description.is_empty() && description != "boot" => SnapKind::Manual,
        "single" if !cleanup.is_empty() => SnapKind::Other(cleanup.clone()),
        "single" | "" => SnapKind::Other("single".into()),
        other => SnapKind::Other(tidy(other)),
    };
    let date = text(o.get("date"));
    let snap = Snap {
        number: num,
        kind,
        time_s: local_epoch(&date),
        description,
        pair: None,
        kept: important || cleanup.is_empty(),
        locked: num == 0 || flag(o.get("default")) || flag(o.get("active")),
        used_bytes: number(o.get("used-space")),
    };
    Some(Raw { snap, is_pre: typ == "pre", is_post: typ == "post", pre_number: number(o.get("pre-number")), has_in_use_key: o.contains_key("default") || o.contains_key("active") })
}

/// What a list says, and whether it said which snapshot is in use at all.
pub struct Parsed {
    pub snaps: Vec<Snap>,
    /// False when no row has a `default` or `active` key: then nothing can be told to be in use.
    pub in_use_known: bool,
}

pub fn parse_list(json: &str) -> Result<Vec<Snap>, String> {
    parse_listing(json).map(|p| p.snaps)
}

pub fn parse_listing(json: &str) -> Result<Parsed, String> {
    let fail = || NOT_UNDERSTOOD.to_string();
    let top: Value = serde_json::from_str(json.trim()).map_err(|_| fail())?;
    let items = match &top {
        Value::Array(a) => a,
        // `-c <name>` prints one key; its name is whatever the tool calls the config.
        Value::Object(m) if m.len() == 1 => m.values().next().and_then(|v| v.as_array()).ok_or_else(fail)?,
        _ => return Err(fail()),
    };
    let mut raws = Vec::with_capacity(items.len());
    for it in items {
        raws.push(entry(it).ok_or_else(fail)?);
    }
    let mut at: HashMap<u64, usize> = HashMap::new();
    for (i, r) in raws.iter().enumerate() {
        if at.insert(r.snap.number, i).is_some() {
            return Err(fail());
        }
    }
    // Pair a post with its pre only when that number really is a pre in this list.
    let mut links = Vec::new();
    for r in raws.iter().filter(|r| r.is_post) {
        if let Some(p) = r.pre_number.and_then(|p| at.get(&p).map(|i| (p, *i))).filter(|(_, i)| raws[*i].is_pre) {
            links.push((r.snap.number, p.0, p.1));
        }
    }
    links.sort();
    for (post, pre, pre_i) in links {
        raws[at[&post]].snap.pair = Some(pre);
        // A pre with several posts points at the lowest; the others still point back at it.
        raws[pre_i].snap.pair.get_or_insert(post);
    }
    let in_use_known = raws.iter().any(|r| r.has_in_use_key);
    let mut out: Vec<Snap> = raws.into_iter().map(|r| r.snap).collect();
    out.sort_by_key(|s| s.number);
    Ok(Parsed { snaps: out, in_use_known })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASIC: &str = include_str!("../../tests/fixtures/snapper/list-basic.json");

    fn by(v: &[Snap], n: u64) -> &Snap {
        v.iter().find(|s| s.number == n).unwrap()
    }

    #[test]
    fn basic_list_kinds_pairs_and_flags() {
        let v = parse_list(BASIC).unwrap();
        assert_eq!(v.len(), 10);
        assert!(by(&v, 0).locked);
        assert_eq!(by(&v, 0).time_s, None);
        assert_eq!(by(&v, 1).kind, SnapKind::Manual);
        assert!(by(&v, 1).kept, "important=yes");
        assert!(by(&v, 2).locked && !by(&v, 2).kept, "default+active, cleanup number");
        assert_eq!((by(&v, 10).kind.clone(), by(&v, 10).pair, by(&v, 10).kept), (SnapKind::PreUpdate, Some(11), false));
        assert_eq!((by(&v, 11).kind.clone(), by(&v, 11).pair), (SnapKind::PostUpdate, Some(10)));
        assert_eq!(by(&v, 12).kind, SnapKind::Hourly);
        assert_eq!(by(&v, 13).kind, SnapKind::Boot);
        let m = by(&v, 14);
        assert_eq!((m.kind.clone(), m.kept, m.description.as_str()), (SnapKind::Manual, true, "Before the big change"));
        assert_eq!((by(&v, 15).kind.clone(), by(&v, 15).pair), (SnapKind::PreUpdate, None), "orphan pre");
        assert_eq!(by(&v, 16).kind, SnapKind::Other("number".into()));
        assert!(v.windows(2).all(|w| w[0].number < w[1].number));
    }

    #[test]
    fn unknown_type_other_with_its_own_label_and_size_and_other_config_name() {
        let v = parse_list(include_str!("../../tests/fixtures/snapper/list-unknown-type.json")).unwrap();
        assert_eq!(by(&v, 5).kind, SnapKind::Other("mystery".into()));
        assert_eq!(by(&v, 5).used_bytes, Some(1_048_576));
    }

    fn kind_of(j: &str) -> SnapKind {
        parse_list(&format!("[{j}]")).unwrap().remove(0).kind
    }

    #[test]
    fn kind_table() {
        use SnapKind::*;
        let other = |l: &str| Other(l.into());
        assert_eq!(kind_of(r#"{"number":3,"type":"pre"}"#), PreUpdate);
        assert_eq!(kind_of(r#"{"number":3,"type":"post"}"#), PostUpdate);
        assert_eq!(kind_of(r#"{"number":0,"type":"single","description":"current"}"#), other("current system"));
        assert_eq!(kind_of(r#"{"number":3,"type":"single","cleanup":"timeline","description":"timeline"}"#), Hourly);
        assert_eq!(kind_of(r#"{"number":3,"type":"single","cleanup":"number","description":"boot","user":"root"}"#), Boot);
        assert_eq!(kind_of(r#"{"number":3,"type":"single","cleanup":"","description":"boot","user":"root"}"#), Boot);
        // Unsure: not made by root, or user not printed, or not exactly "boot".
        assert_eq!(kind_of(r#"{"number":3,"type":"single","cleanup":"number","description":"boot","user":"alice"}"#), other("number"));
        assert_eq!(kind_of(r#"{"number":3,"type":"single","cleanup":"number","description":"boot"}"#), other("number"));
        assert_eq!(kind_of(r#"{"number":3,"type":"single","cleanup":"","description":"boot","user":"alice"}"#), other("single"));
        assert_eq!(kind_of(r#"{"number":3,"type":"single","cleanup":"number","description":"Boot","user":"root"}"#), other("number"));
        assert_eq!(kind_of(r#"{"number":3,"type":"single","cleanup":"","description":"Boot","user":"root"}"#), Manual);
        assert_eq!(kind_of(r#"{"number":3,"type":"single","cleanup":"","description":"before X","user":"alice"}"#), Manual);
        assert_eq!(kind_of(r#"{"number":3,"type":"single","cleanup":"","description":""}"#), other("single"));
        assert_eq!(kind_of(r#"{"number":3,"type":"single","cleanup":"number","description":"x"}"#), other("number"));
        assert_eq!(kind_of(r#"{"number":3,"type":"weird"}"#), other("weird"));
    }

    #[test]
    fn active_and_default_each_lock_their_own_row() {
        let p = parse_listing(r#"[{"number":1,"type":"single","active":true},{"number":2,"type":"single","default":true},{"number":3,"type":"single","active":false,"default":false}]"#).unwrap();
        assert!(p.in_use_known);
        assert_eq!(p.snaps.iter().map(|s| s.locked).collect::<Vec<_>>(), vec![true, true, false]);
        let only_active = parse_listing(r#"[{"number":1,"type":"single","active":"yes"},{"number":2,"type":"single"}]"#).unwrap();
        assert!(only_active.in_use_known && only_active.snaps[0].locked && !only_active.snaps[1].locked);
        let only_default = parse_listing(r#"[{"number":1,"type":"single"},{"number":2,"type":"single","default":true}]"#).unwrap();
        assert!(only_default.in_use_known && !only_default.snaps[0].locked && only_default.snaps[1].locked);
    }

    #[test]
    fn without_either_key_in_use_is_not_known() {
        let p = parse_listing(r#"[{"number":0,"type":"single"},{"number":1,"type":"single"}]"#).unwrap();
        assert!(!p.in_use_known);
        assert!(parse_listing(include_str!("../../tests/fixtures/snapper/list-basic.json")).unwrap().in_use_known);
        assert!(parse_listing("[]").map(|p| !p.in_use_known).unwrap(), "an empty list says nothing about it");
    }

    #[test]
    fn empty_list_is_fine() {
        assert_eq!(parse_list(include_str!("../../tests/fixtures/snapper/list-empty.json")).unwrap(), vec![]);
    }

    #[test]
    fn numbers_as_text_and_missing_keys() {
        let v = parse_list(include_str!("../../tests/fixtures/snapper/list-strings.json")).unwrap();
        let s = by(&v, 7);
        assert_eq!((s.used_bytes, s.locked, s.kept, s.kind.clone()), (Some(2048), false, true, SnapKind::Manual));
        assert!(s.time_s.is_some());
    }

    #[test]
    fn garbage_is_refused_with_the_plain_line() {
        for bad in ["", "No permissions.", "{", "[1,2]", r#"{"root":{}}"#, r#"{"a":[],"b":[]}"#, r#"{"root":[{"type":"single"}]}"#, r#"{"root":[{"number":-1}]}"#, r#"{"root":[{"number":1},{"number":1}]}"#, "null", r#"{"root":[{"number":"x"}]}"#] {
            assert_eq!(parse_list(bad), Err(NOT_UNDERSTOOD.to_string()), "{bad:?}");
        }
    }

    #[test]
    fn a_post_whose_pre_is_missing_or_not_a_pre_stays_alone() {
        let v = parse_list(r#"[{"number":5,"type":"post","pre-number":4},{"number":6,"type":"post","pre-number":7},{"number":7,"type":"single","cleanup":"number"}]"#).unwrap();
        assert!(v.iter().all(|s| s.pair.is_none()));
    }

    #[test]
    fn control_characters_and_length_in_descriptions() {
        let long = "x".repeat(500);
        let j = format!(r#"[{{"number":3,"type":"single","description":"a\u0007b\nc {long}"}}]"#);
        let d = parse_list(&j).unwrap()[0].description.clone();
        assert!(d.starts_with("a b c x") && d.chars().count() <= MAX_DESCRIPTION && !d.contains('\n'));
    }

    #[test]
    fn local_time_round_trips_through_the_local_clock() {
        let t = local_epoch("2026-12-02 10:00:30").unwrap();
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let tt = t as libc::time_t;
        unsafe { libc::localtime_r(&tt, &mut tm) };
        assert_eq!((tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec), (2026, 12, 2, 10, 0, 30));
        for bad in ["", "2026-12-02", "2026-13-02 10:00:00", "2026-02-31 10:00:00", "2026-12-02 25:00:00", "x y"] {
            assert_eq!(local_epoch(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn three_thousand_entries() {
        let mut j = String::from("{\"root\":[");
        for i in 0..3000u32 {
            if i > 0 {
                j.push(',');
            }
            if i % 2 == 0 {
                j.push_str(&format!(r#"{{"number":{},"type":"pre","pre-number":null,"date":"2026-11-01 10:00:00","cleanup":"number","description":"pacman"}}"#, i + 1));
            } else {
                j.push_str(&format!(r#"{{"number":{},"type":"post","pre-number":{},"date":"2026-11-01 10:05:00","cleanup":"number","description":"pacman"}}"#, i + 1, i));
            }
        }
        j.push_str("]}");
        let v = parse_list(&j).unwrap();
        assert_eq!(v.len(), 3000);
        assert!(v.iter().all(|s| s.pair.is_some()));
    }
}
