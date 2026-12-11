//! Memory pressure, from the kernel's pressure-stall file (`/proc/pressure/memory`, one small
//! read). "some" is the share of time at least one program waited for memory; "full" is the
//! share of time every program was stuck waiting at once. Both are averages the kernel keeps
//! over 10 and 60 seconds, in percent.
//!
//! The levels are Lunaris's own reading of the kernel's pressure-stall documentation, which
//! calls pressure notable when programs lose a few percent of their time to waiting, and
//! offers 10 % of the time as a typical "something is wrong" level for `some`:
//! - **real**: `full` is at least 5 % over the last minute AND at least 5 % over the last ten
//!   seconds. Both must hold, so a single blip (a big program starting, a burst of 10 s) is
//!   not enough: it has to have lasted most of a minute and still be going on.
//! - **some** ("busy"): `some` is at least 10 % over the last minute, or `full` is at least 1 %.
//! - **none**: anything below that, or no reading (the kernel can be built without it).

use serde::Serialize;
use std::path::Path;

pub const REAL_FULL_PCT: f32 = 5.0;
pub const BUSY_SOME_PCT: f32 = 10.0;
pub const BUSY_FULL_PCT: f32 = 1.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Pressure {
    pub some_avg10: f32,
    pub some_avg60: f32,
    pub full_avg10: f32,
    pub full_avg60: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    None,
    Some,
    Real,
}

pub fn parse(text: &str) -> Option<Pressure> {
    let field = |kind: &str, key: &str| -> Option<f32> {
        let line = text.lines().find(|l| l.split_whitespace().next() == Some(kind))?;
        let v: f32 = line.split_whitespace().find_map(|w| w.strip_prefix(key)?.strip_prefix('='))?.parse().ok()?;
        v.is_finite().then_some(v.clamp(0.0, 100.0))
    };
    Some(Pressure { some_avg10: field("some", "avg10")?, some_avg60: field("some", "avg60")?, full_avg10: field("full", "avg10")?, full_avg60: field("full", "avg60")? })
}

pub fn read(root: &Path) -> Option<Pressure> {
    parse(&std::fs::read_to_string(root.join("proc/pressure/memory")).ok()?)
}

pub fn level(p: Option<&Pressure>) -> Level {
    let Some(p) = p else { return Level::None };
    if p.full_avg60 >= REAL_FULL_PCT && p.full_avg10 >= REAL_FULL_PCT {
        Level::Real
    } else if p.some_avg60 >= BUSY_SOME_PCT || p.full_avg60 >= BUSY_FULL_PCT {
        Level::Some
    } else {
        Level::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "some avg10=0.50 avg60=1.25 avg300=0.80 total=123456\nfull avg10=0.00 avg60=0.10 avg300=0.05 total=2345\n";

    fn p(s10: f32, s60: f32, f10: f32, f60: f32) -> Pressure {
        Pressure { some_avg10: s10, some_avg60: s60, full_avg10: f10, full_avg60: f60 }
    }

    #[test]
    fn parses_the_kernels_file_and_refuses_garbage() {
        assert_eq!(parse(FILE), Some(p(0.5, 1.25, 0.0, 0.1)));
        assert_eq!(parse(""), None);
        assert_eq!(parse("some avg10=x avg60=1 total=1\nfull avg10=0 avg60=0 total=1\n"), None);
        assert_eq!(parse("some avg10=0 avg60=0 total=1\n"), None, "full missing");
        assert_eq!(parse("some avg10=500 avg60=0 total=1\nfull avg10=-3 avg60=0 total=1\n"), Some(p(100.0, 0.0, 0.0, 0.0)));
    }

    #[test]
    fn missing_file_is_no_reading() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(read(d.path()), None);
        std::fs::create_dir_all(d.path().join("proc/pressure")).unwrap();
        std::fs::write(d.path().join("proc/pressure/memory"), FILE).unwrap();
        assert_eq!(read(d.path()), Some(p(0.5, 1.25, 0.0, 0.1)));
    }

    #[test]
    fn level_table() {
        // (some10, some60, full10, full60, level, why)
        let table = [
            (0.0, 0.0, 0.0, 0.0, Level::None, "idle"),
            (0.5, 1.2, 0.0, 0.1, Level::None, "this PC's usual"),
            (30.0, 9.9, 0.0, 0.5, Level::None, "a short burst of waiting"),
            (5.0, 10.0, 0.0, 0.0, Level::Some, "some for a minute"),
            (0.0, 2.0, 0.0, 1.0, Level::Some, "a little full"),
            (80.0, 40.0, 60.0, 4.9, Level::Some, "full over the minute is still below real: a blip in the ten seconds"),
            (80.0, 40.0, 4.9, 30.0, Level::Some, "the minute was bad but it has eased"),
            (20.0, 20.0, 5.0, 5.0, Level::Real, "sustained full"),
            (90.0, 90.0, 60.0, 50.0, Level::Real, "badly stuck"),
        ];
        for (s10, s60, f10, f60, want, why) in table {
            assert_eq!(level(Some(&p(s10, s60, f10, f60))), want, "{why}");
        }
        assert_eq!(level(None), Level::None);
    }
}
