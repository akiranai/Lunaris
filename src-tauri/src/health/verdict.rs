//! The verdict on one drive: pure rules over what the drive reported (spec 6.1).

use serde::Serialize;

/// Ordered worse to the right; `Unknown` stands apart and is never "healthy".
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Healthy,
    Watch,
    /// The files on the drive are in trouble (see `fscount`); a drive's own report never gives this one.
    Attention,
    Replace,
    Unknown,
}

impl Verdict {
    /// 0 healthy, 1 watch, 2 attention, 3 replace. `Unknown` has no place in the order.
    pub fn rank(self) -> Option<u8> {
        match self {
            Verdict::Healthy => Some(0),
            Verdict::Watch => Some(1),
            Verdict::Attention => Some(2),
            Verdict::Replace => Some(3),
            Verdict::Unknown => None,
        }
    }

    /// How the verdict is written in the saved state.
    pub fn saved(self) -> &'static str {
        match self {
            Verdict::Healthy => "healthy",
            Verdict::Watch => "watch",
            Verdict::Attention => "attention",
            Verdict::Replace => "replace",
            Verdict::Unknown => "unknown",
        }
    }

    pub fn from_saved(s: &str) -> Verdict {
        match s {
            "healthy" => Verdict::Healthy,
            "watch" => Verdict::Watch,
            "attention" => Verdict::Attention,
            "replace" => Verdict::Replace,
            _ => Verdict::Unknown,
        }
    }

    /// The words the owner reads.
    pub fn words(self) -> &'static str {
        match self {
            Verdict::Healthy => "healthy",
            Verdict::Watch => "keep an eye on it",
            Verdict::Attention => "needs attention",
            Verdict::Replace => "replace soon, back up now",
            Verdict::Unknown => "unknown",
        }
    }

    /// Sort key for the page: the worst first, "unknown" above "healthy" so it is seen.
    pub fn severity(self) -> u8 {
        match self {
            Verdict::Healthy => 0,
            Verdict::Unknown => 1,
            Verdict::Watch => 2,
            Verdict::Attention => 3,
            Verdict::Replace => 4,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DriveKind {
    Nvme,
    Sata,
    #[default]
    Other,
}

impl DriveKind {
    pub fn name(self) -> &'static str {
        match self {
            DriveKind::Nvme => "NVMe",
            DriveKind::Sata => "SATA",
            DriveKind::Other => "Other",
        }
    }
}

/// What the drive reported. Every `None` means "not reported", never zero.
#[derive(Clone, Default, Debug)]
pub struct RawDrive {
    pub kind: DriveKind,
    /// The drive has a health interface that has been read at least once.
    pub has_health: bool,
    /// SATA: the drive's own "I am failing" flag.
    pub failing: Option<bool>,
    /// NVMe: the critical-warning flags that are set; `None` when the list could not be read.
    pub critical_warnings: Option<Vec<String>>,
    /// NVMe: the detailed log could be read (it holds the error counters).
    pub attributes_read: bool,
    pub wear_pct: Option<u8>,
    pub spare_pct: Option<u8>,
    pub spare_threshold_pct: Option<u8>,
    pub media_errors: Option<u64>,
    pub bad_sectors: Option<u64>,
    pub attributes_failing: Option<u64>,
    pub attributes_failed_in_past: Option<u64>,
    /// Time above the drive's WARNING temperature: shown, never part of the verdict.
    pub warning_temp_minutes: Option<u64>,
    /// Time above the drive's CRITICAL temperature: this one counts.
    pub critical_temp_minutes: Option<u64>,
    /// Days since the drive's health data was refreshed.
    pub reading_age_days: Option<u64>,
    /// The drive's own last self-test result (a status word such as `success` or `error_read`).
    pub selftest: Option<String>,
}

/// A reading older than this many days is called out; older than `STALE_DAYS` it proves nothing.
pub const OLD_DAYS: u64 = 7;
pub const STALE_DAYS: u64 = 30;

/// Spare space this many points above its threshold is "getting low".
const SPARE_MARGIN: u8 = 10;

/// What an NVMe critical-warning flag means: only "temperature" is a Watch; every
/// data-integrity flag, and any flag not known here, is Replace (fail safe).
pub fn warning_is_only_heat(w: &str) -> bool {
    w == "temperature"
}

fn warning_words(w: &str) -> String {
    match w {
        "spare" => "spare space low".into(),
        "degraded" => "reliability reduced".into(),
        "readonly" => "switched itself to read-only".into(),
        "volatile_mem" => "its memory backup failed".into(),
        "pmr_readonly" => "persistent memory is read-only".into(),
        other => other.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').take(40).collect::<String>().replace('_', " "),
    }
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The verdict and one line of reason (lower case start; the window capitalises it).
pub fn verdict(d: &RawDrive) -> (Verdict, String) {
    if !d.has_health {
        return (Verdict::Unknown, "this drive gives no health data".into());
    }
    let mut replace: Vec<String> = Vec::new();
    let mut watch: Vec<String> = Vec::new();

    if let Some(w) = d.critical_warnings.as_ref() {
        let serious: Vec<String> = w.iter().filter(|x| !warning_is_only_heat(x)).map(|x| warning_words(x)).collect();
        if !serious.is_empty() {
            replace.push(format!("the drive reports a critical warning ({})", serious.join(", ")));
        }
        if w.iter().any(|x| warning_is_only_heat(x)) {
            watch.push("the drive says it is too hot right now".into());
        }
    }
    if d.failing == Some(true) {
        replace.push("the drive says it is failing".into());
    }
    if let Some(n) = d.media_errors.filter(|n| *n > 0) {
        replace.push(format!("{} (the drive could not keep some data intact)", plural(n, "media error", "media errors")));
    }
    if let (Some(s), Some(t)) = (d.spare_pct, d.spare_threshold_pct) {
        if s <= t {
            replace.push(format!("spare space is down to its limit ({s} % left)"));
        } else if s <= t.saturating_add(SPARE_MARGIN) {
            watch.push(format!("spare space is getting low ({s} % left)"));
        }
    }
    if let Some(w) = d.wear_pct {
        if w >= 100 {
            replace.push(format!("{w} % of its rated life used"));
        } else if w >= 80 {
            watch.push(format!("{w} % of its rated life used"));
        }
    }
    if let Some(n) = d.bad_sectors.filter(|n| *n > 0) {
        watch.push(plural(n, "bad sector found", "bad sectors found"));
    }
    if d.attributes_failing.unwrap_or(0) > 0 {
        watch.push("one of its own health checks is failing".into());
    } else if d.attributes_failed_in_past.unwrap_or(0) > 0 {
        watch.push("one of its own health checks failed in the past".into());
    }
    if let Some(m) = d.critical_temp_minutes.filter(|m| *m > 0) {
        watch.push(format!("it has spent {} above its critical temperature", plural(m, "minute", "minutes")));
    }
    if let Some(why) = d.selftest.as_deref().and_then(super::selftest::failure_reason) {
        watch.push(format!("its last self-test failed ({why})"));
    }
    let old = d.reading_age_days.filter(|a| *a > OLD_DAYS).map(|a| format!("; this reading is {a} days old"));
    let old = old.unwrap_or_default();

    if !replace.is_empty() {
        return (Verdict::Replace, format!("{}{old}", replace.join("; ")));
    }
    if !watch.is_empty() {
        return (Verdict::Watch, format!("{}{old}", watch.join("; ")));
    }
    if d.reading_age_days.is_some_and(|a| a > STALE_DAYS) {
        return (Verdict::Unknown, format!("no recent health data (the last reading is {} days old)", d.reading_age_days.unwrap_or(0)));
    }
    // Nothing wrong was seen; that only counts as healthy when the drive really answered.
    let answered = match d.kind {
        DriveKind::Nvme => d.critical_warnings.is_some() && d.attributes_read,
        DriveKind::Sata => d.failing.is_some(),
        DriveKind::Other => false,
    };
    if !answered {
        return (Verdict::Unknown, "the drive only gave part of its health data".into());
    }
    match d.wear_pct {
        Some(w) => (Verdict::Healthy, format!("no warnings, no errors, {w} % of its rated life used{old}")),
        None => (Verdict::Healthy, format!("no warnings, no errors; wear is not reported by this drive{old}")),
    }
}

/// What is wrong, taken from a `verdict`'s line of reason: one name for each trouble in it, without its numbers and
/// without the age of the reading. More of the same has the same name, anything else another one.
pub fn troubles(reason: &str) -> Vec<String> {
    const WARNING: &str = "the drive reports a critical warning (";
    let name = |part: &str| {
        let words = part.split_whitespace().map(|w| w.trim_matches(|c: char| c.is_ascii_digit() || c == '%'));
        let one = |w| match w {
            "errors" => "error",
            "sectors" => "sector",
            "minutes" => "minute",
            w => w,
        };
        words.filter(|w| !w.is_empty()).map(one).collect::<Vec<&str>>().join(" ")
    };
    let mut out: Vec<String> = Vec::new();
    for part in reason.split("; ").filter(|p| !p.starts_with("this reading is ")) {
        match part.strip_prefix(WARNING).and_then(|w| w.strip_suffix(')')) {
            Some(flags) => out.extend(flags.split(", ").map(|f| format!("warning: {f}"))),
            None => out.push(name(part)),
        }
    }
    out
}

/// The troubles of `now` that `known` does not have. One of the drive's own checks that failed in the past, fails or has
/// recovered is one trouble: many a drive has a temperature check that does so on every warm day, and a check that matters
/// makes the drive say that it is failing.
pub fn fresh(known: &[String], now: &[String]) -> Vec<String> {
    let own_check = |t: &String| t.starts_with("one of its own health checks ");
    now.iter().filter(|t| !known.contains(t) && !(own_check(t) && known.iter().any(own_check))).cloned().collect()
}

/// This trouble is known from the numbers a drive gives on a call of their own (see `DriveHealth::partial`): without them
/// it is not over.
pub fn of_numbers(trouble: &str) -> bool {
    trouble.starts_with("warning: ") || ["rated life", "spare space", "media error", "critical temperature", "too hot right now"].iter().any(|w| trouble.contains(w))
}

/// The same line of reason with these troubles first; the age of the reading stays last.
pub fn first(reason: &str, these: &[String]) -> String {
    let mut parts: Vec<&str> = reason.split("; ").collect();
    parts.sort_by_key(|p| if p.starts_with("this reading is ") { 2 } else { u8::from(!troubles(p).iter().any(|t| these.contains(t))) });
    parts.join("; ")
}

#[cfg(test)]
mod tests {
    /// Every trouble a drive can report, alone and in pairs: each has a name of its own, whatever its numbers are.
    #[test]
    fn every_trouble_has_a_name_of_its_own_that_no_number_changes() {
        type Set = fn(&mut RawDrive, u64);
        type Change = dyn Fn(&mut RawDrive, u64);
        type Trouble = (&'static str, Box<Change>);
        fn boxed(f: Set) -> Box<Change> {
            Box::new(f)
        }
        let warn = |d: &mut RawDrive, w: &str| d.critical_warnings.get_or_insert_with(Vec::new).push(w.into());
        // Two numbers of the same trouble each time: 0 and 1.
        let all: Vec<Trouble> = {
            let mut v: Vec<Trouble> = vec![
                ("failing", boxed(|d, _| d.failing = Some(true))),
                ("media errors", boxed(|d, n| d.media_errors = Some(1 + n * 41))),
                ("spare at its limit", boxed(|d, n| (d.spare_pct, d.spare_threshold_pct) = (Some(9 + n as u8), Some(10)))),
                ("spare low", boxed(|d, n| (d.spare_pct, d.spare_threshold_pct) = (Some(15 + n as u8), Some(10)))),
                ("wear", boxed(|d, n| d.wear_pct = Some(80 + n as u8 * 7))),
                ("bad sectors", boxed(|d, n| d.bad_sectors = Some(1 + n * 4))),
                ("own check failing", boxed(|d, n| d.attributes_failing = Some(1 + n))),
                ("own check failed once", boxed(|d, n| d.attributes_failed_in_past = Some(1 + n))),
                ("critical temperature", boxed(|d, n| d.critical_temp_minutes = Some(1 + n * 9))),
            ];
            for w in ["temperature", "spare", "degraded", "readonly", "volatile_mem", "pmr_readonly", "new_flag"] {
                v.push((w, Box::new(move |d, _| warn(d, w))));
            }
            for t in ["fatal", "error_unknown", "error_electrical", "error_servo", "error_read", "error_handling"] {
                v.push((t, Box::new(move |d, _| d.selftest = Some(t.into()))));
            }
            v
        };
        let base = || RawDrive { has_health: true, ..Default::default() };
        let named = |d: &RawDrive| troubles(&verdict(d).1);
        let mut names = std::collections::BTreeMap::new();
        for (what, set) in &all {
            let of = |n: u64, age: Option<u64>| {
                let mut d = RawDrive { reading_age_days: age, ..base() };
                set(&mut d, n);
                named(&d)
            };
            let name = of(0, None);
            assert_eq!(name.len(), 1, "{what}: {name:?}");
            assert_eq!((&of(1, None), &of(0, Some(9)), &of(1, Some(12))), (&name, &name, &name), "{what}: other numbers, an older reading");
            assert!(names.insert(name[0].clone(), what).is_none(), "{what} has the name of another one: {name:?}");
        }
        assert_eq!(names.len(), 22);
        // What a drive says without the call for its numbers.
        let told = |n: &String| ["self-test", "own health checks", "bad sector", "says it is failing"].iter().any(|w| n.contains(w));
        assert!(names.keys().all(|n| of_numbers(n) != told(n)), "{names:?}");
        // Together they are both, unless the worse one is all that is said.
        for (i, (a, set_a)) in all.iter().enumerate() {
            for (b, set_b) in &all[i + 1..] {
                let (mut one, mut two, mut both) = (base(), base(), base());
                set_a(&mut one, 0);
                set_b(&mut two, 0);
                set_a(&mut both, 0);
                set_b(&mut both, 0);
                let apart: std::collections::BTreeSet<String> = named(&one).into_iter().chain(named(&two)).collect();
                let together = named(&both);
                assert!(!together.is_empty() && together.iter().all(|t| apart.contains(t)), "{a} and {b}: {together:?}");
            }
        }
        assert_eq!(troubles("no warnings, no errors, 6 % of its rated life used").len(), 1, "never without a name");
    }

    use super::*;

    fn nvme() -> RawDrive {
        RawDrive {
            kind: DriveKind::Nvme,
            has_health: true,
            critical_warnings: Some(vec![]),
            attributes_read: true,
            wear_pct: Some(6),
            spare_pct: Some(100),
            spare_threshold_pct: Some(10),
            media_errors: Some(0),
            warning_temp_minutes: Some(0),
            ..RawDrive::default()
        }
    }
    fn sata() -> RawDrive {
        RawDrive { kind: DriveKind::Sata, has_health: true, failing: Some(false), wear_pct: Some(2), bad_sectors: Some(0), attributes_failing: Some(0), attributes_failed_in_past: Some(0), ..RawDrive::default() }
    }
    fn v(d: &RawDrive) -> Verdict {
        verdict(d).0
    }

    #[test]
    fn a_new_trouble_is_named_first_and_a_check_that_comes_and_goes_is_one() {
        let drive = |r: RawDrive| verdict(&RawDrive { reading_age_days: Some(9), ..r }).1;
        let worn = RawDrive { wear_pct: Some(85), ..nvme() };
        let both = drive(RawDrive { selftest: Some("error_read".into()), ..worn.clone() });
        let new = fresh(&troubles(&drive(worn)), &troubles(&both));
        assert_eq!(new, ["its last self-test failed (some data could not be read)"]);
        assert_eq!(first(&both, &new), "its last self-test failed (some data could not be read); 85 % of its rated life used; this reading is 9 days old");
        assert!(fresh(&new, &new).is_empty());
        let (failing, past) = (RawDrive { attributes_failing: Some(1), ..sata() }, RawDrive { attributes_failed_in_past: Some(1), ..sata() });
        let (failing, past) = (troubles(&drive(failing)), troubles(&drive(past)));
        assert_eq!((fresh(&failing, &past).len(), fresh(&past, &failing).len(), fresh(&new, &past).len(), fresh(&new, &failing).len()), (0, 0, 1, 1));
    }

    #[test]
    fn a_failed_self_test_worsens_the_verdict_and_says_why() {
        let failed = |code: &str| RawDrive { selftest: Some(code.into()), ..nvme() };
        for code in ["fatal", "error_unknown", "error_electrical", "error_servo", "error_read", "error_handling"] {
            let (verdict, why) = verdict(&failed(code));
            assert_eq!(verdict, Verdict::Watch, "{code}");
            assert!(why.contains("its last self-test failed"), "{why}");
        }
        assert!(verdict(&failed("error_read")).1.contains("some data could not be read"));
        // A test that passed, was stopped, is running or is unknown changes nothing.
        for code in ["success", "inprogress", "aborted", "interrupted", "unknown", "newword"] {
            assert_eq!(v(&failed(code)), Verdict::Healthy, "{code}");
        }
        // It adds to what is already wrong instead of replacing it, and never lowers a Replace.
        let worn = RawDrive { wear_pct: Some(85), selftest: Some("error_read".into()), ..nvme() };
        assert!(verdict(&worn).1.contains("85 %") && verdict(&worn).1.contains("self-test"));
        let dead = RawDrive { failing: Some(true), ..failed("error_read") };
        assert_eq!(v(&dead), Verdict::Replace);
    }

    #[test]
    fn a_clean_drive_is_healthy() {
        assert_eq!(v(&nvme()), Verdict::Healthy);
        assert_eq!(v(&sata()), Verdict::Healthy);
    }

    #[test]
    fn wear_boundaries_79_80_99_100() {
        let at = |w| RawDrive { wear_pct: Some(w), ..nvme() };
        assert_eq!(v(&at(79)), Verdict::Healthy);
        assert_eq!(v(&at(80)), Verdict::Watch);
        assert_eq!(v(&at(99)), Verdict::Watch);
        assert_eq!(v(&at(100)), Verdict::Replace);
        assert_eq!(v(&at(255)), Verdict::Replace);
        assert_eq!(verdict(&at(80)).1, "80 % of its rated life used");
    }

    #[test]
    fn spare_space_against_its_threshold() {
        let at = |s| RawDrive { spare_pct: Some(s), ..nvme() };
        assert_eq!(v(&at(21)), Verdict::Healthy);
        assert_eq!(v(&at(20)), Verdict::Watch);
        assert_eq!(v(&at(11)), Verdict::Watch);
        assert_eq!(v(&at(10)), Verdict::Replace);
        assert_eq!(v(&at(0)), Verdict::Replace);
        let no_threshold = RawDrive { spare_threshold_pct: None, spare_pct: Some(5), ..nvme() };
        assert_eq!(v(&no_threshold), Verdict::Healthy);
    }

    #[test]
    fn media_errors_zero_and_one() {
        assert_eq!(v(&RawDrive { media_errors: Some(0), ..nvme() }), Verdict::Healthy);
        let (verdict, why) = verdict(&RawDrive { media_errors: Some(1), ..nvme() });
        assert_eq!(verdict, Verdict::Replace);
        assert!(why.contains("1 media error"), "{why}");
    }

    #[test]
    fn critical_warning_and_failing_flag_mean_replace() {
        assert_eq!(v(&RawDrive { critical_warnings: Some(vec!["spare".into()]), ..nvme() }), Verdict::Replace);
        assert_eq!(v(&RawDrive { failing: Some(true), ..sata() }), Verdict::Replace);
    }

    #[test]
    fn bad_sectors_and_failed_attributes_on_sata_mean_watch() {
        assert_eq!(v(&RawDrive { bad_sectors: Some(1), ..sata() }), Verdict::Watch);
        assert_eq!(v(&RawDrive { attributes_failed_in_past: Some(1), ..sata() }), Verdict::Watch);
        assert_eq!(v(&RawDrive { attributes_failing: Some(1), ..sata() }), Verdict::Watch);
    }

    #[test]
    fn only_critical_temperature_time_changes_the_verdict() {
        assert_eq!(v(&RawDrive { warning_temp_minutes: Some(2), critical_temp_minutes: Some(0), ..nvme() }), Verdict::Healthy);
        assert_eq!(v(&RawDrive { warning_temp_minutes: Some(5000), ..nvme() }), Verdict::Healthy);
        let (verdict, why) = verdict(&RawDrive { critical_temp_minutes: Some(1), ..nvme() });
        assert_eq!(verdict, Verdict::Watch);
        assert_eq!(why, "it has spent 1 minute above its critical temperature");
        assert!(verdict_text(&RawDrive { critical_temp_minutes: Some(3), ..nvme() }).contains("3 minutes above its critical temperature"));
        assert_eq!(v(&RawDrive { warning_temp_minutes: None, critical_temp_minutes: None, ..nvme() }), Verdict::Healthy);
    }

    fn verdict_text(d: &RawDrive) -> String {
        verdict(d).1
    }

    #[test]
    fn critical_warning_flags_table() {
        let flag = |f: &str| v(&RawDrive { critical_warnings: Some(vec![f.into()]), ..nvme() });
        assert_eq!(flag("temperature"), Verdict::Watch);
        assert_eq!(verdict_text(&RawDrive { critical_warnings: Some(vec!["temperature".into()]), ..nvme() }), "the drive says it is too hot right now");
        for f in ["spare", "degraded", "readonly", "volatile_mem", "pmr_readonly", "something_new"] {
            assert_eq!(flag(f), Verdict::Replace, "{f}");
        }
        // Heat together with a data-integrity flag is Replace.
        assert_eq!(v(&RawDrive { critical_warnings: Some(vec!["temperature".into(), "spare".into()]), ..nvme() }), Verdict::Replace);
    }

    #[test]
    fn old_readings_are_called_out_and_very_old_ones_are_not_healthy() {
        let at = |days| RawDrive { reading_age_days: Some(days), ..nvme() };
        assert_eq!(verdict_text(&at(7)), "no warnings, no errors, 6 % of its rated life used");
        let (x, why) = verdict(&at(8));
        assert_eq!(x, Verdict::Healthy);
        assert!(why.ends_with("this reading is 8 days old"), "{why}");
        assert_eq!(v(&at(30)), Verdict::Healthy);
        let (x, why) = verdict(&at(31));
        assert_eq!(x, Verdict::Unknown);
        assert!(why.contains("no recent health data"), "{why}");
        // A bad sign on an old reading still shows, with the age.
        let (x, why) = verdict(&RawDrive { reading_age_days: Some(40), media_errors: Some(1), ..nvme() });
        assert_eq!(x, Verdict::Replace);
        assert!(why.contains("40 days old"), "{why}");
    }

    #[test]
    fn unknown_is_never_healthy() {
        assert_eq!(v(&RawDrive::default()), Verdict::Unknown);
        // Health interface present but the drive only half answered.
        assert_eq!(v(&RawDrive { attributes_read: false, ..nvme() }), Verdict::Unknown);
        assert_eq!(v(&RawDrive { critical_warnings: None, ..nvme() }), Verdict::Unknown);
        assert_eq!(v(&RawDrive { failing: None, ..sata() }), Verdict::Unknown);
        assert_eq!(v(&RawDrive { kind: DriveKind::Other, has_health: true, ..RawDrive::default() }), Verdict::Unknown);
        // ...but a bad sign still shows even when the rest is missing.
        assert_eq!(v(&RawDrive { attributes_read: false, critical_warnings: Some(vec!["spare".into()]), ..nvme() }), Verdict::Replace);
    }

    #[test]
    fn no_wear_can_still_be_healthy_and_says_not_reported() {
        let (verdict, why) = verdict(&RawDrive { wear_pct: None, ..sata() });
        assert_eq!(verdict, Verdict::Healthy);
        assert!(why.contains("not reported"), "{why}");
    }

    #[test]
    fn the_worst_finding_decides_and_all_reasons_are_given() {
        let d = RawDrive { wear_pct: Some(85), media_errors: Some(2), ..nvme() };
        let (verdict, why) = verdict(&d);
        assert_eq!(verdict, Verdict::Replace);
        assert!(why.contains("media error"), "{why}");
    }

    #[test]
    fn saved_names_round_trip_and_unknown_has_no_rank() {
        for x in [Verdict::Healthy, Verdict::Watch, Verdict::Attention, Verdict::Replace, Verdict::Unknown] {
            assert_eq!(Verdict::from_saved(x.saved()), x);
        }
        assert_eq!(Verdict::from_saved("junk"), Verdict::Unknown);
        assert_eq!(Verdict::Unknown.rank(), None);
        assert!(Verdict::Healthy.rank() < Verdict::Watch.rank() && Verdict::Watch.rank() < Verdict::Replace.rank());
    }
}
