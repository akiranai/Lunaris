//! Flatpak apps, from `flatpak list --app`. No Flatpak on the machine means no rows and no note.

use crate::runner::Runner;

#[derive(Clone, Debug, PartialEq)]
pub struct FlatApp {
    pub id: String,
    pub name: String,
    pub size: Option<u64>,
    /// "system" or "user".
    pub installation: String,
    /// Empty when the list did not say.
    pub arch: String,
    pub branch: String,
}

pub enum Listing {
    Apps(Vec<FlatApp>),
    /// The tool is not installed.
    Absent,
    /// The tool ran but did not give a list.
    Failed,
}

/// "232.8 MB", "1.2 GB", "12 bytes" (Flatpak writes decimal units).
pub fn parse_size(s: &str) -> Option<u64> {
    let s = s.replace('\u{a0}', " ");
    let (n, unit) = s.trim().split_once(' ')?;
    let n: f64 = n.replace(',', ".").parse().ok()?;
    let mult = match unit.trim() {
        "bytes" | "byte" | "B" => 1.0,
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    (n >= 0.0).then_some((n * mult) as u64)
}

fn looks_like_an_id(s: &str) -> bool {
    s.contains('.') && !s.starts_with('.') && !s.ends_with('.') && s.len() <= 200 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

pub fn parse(text: &str) -> Vec<FlatApp> {
    text.lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            let id = c.first()?.trim();
            if !looks_like_an_id(id) {
                return None;
            }
            let name = c.get(1).map(|n| n.trim()).filter(|n| !n.is_empty()).unwrap_or(id).to_string();
            Some(FlatApp { id: id.to_string(), name, size: c.get(2).and_then(|s| parse_size(s)), installation: c.get(3).map_or("system", |s| s.trim()).to_string(), arch: c.get(4).map_or("", |s| s.trim()).to_string(), branch: c.get(5).map_or("", |s| s.trim()).to_string() })
        })
        .collect()
}

pub fn list(runner: &dyn Runner) -> Listing {
    let argv: Vec<String> = ["flatpak", "list", "--app", "--columns=application,name,size,installation,arch,branch"].iter().map(|s| s.to_string()).collect();
    match runner.run_c_locale(&argv) {
        Ok(o) if o.status == 0 => Listing::Apps(parse(&String::from_utf8_lossy(&o.stdout))),
        Ok(_) => Listing::Failed,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Listing::Absent,
        Err(_) => Listing::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    #[test]
    fn sizes() {
        assert_eq!(parse_size("232.8 MB"), Some(232_800_000));
        assert_eq!(parse_size("1.2 GB"), Some(1_200_000_000));
        assert_eq!(parse_size("12 bytes"), Some(12));
        assert_eq!(parse_size("3.0\u{a0}kB"), Some(3000));
        assert_eq!(parse_size("lots"), None);
        assert_eq!(parse_size(""), None);
    }

    #[test]
    fn parses_the_fixture() {
        let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/apps/flatpak-list.txt")).unwrap();
        let apps = parse(&text);
        let rows: Vec<(&str, &str, Option<u64>, &str)> = apps.iter().map(|a| (a.id.as_str(), a.name.as_str(), a.size, a.installation.as_str())).collect();
        assert_eq!(
            rows,
            vec![
                ("org.example.Viewer", "Example Viewer", Some(232_800_000), "system"),
                ("org.example.Notes", "Example Notes", Some(1_200_000_000), "user"),
                ("org.example.Tiny", "Tiny", Some(12), "user"),
                ("org.example.Odd", "Odd Size", None, "system"),
            ]
        );
    }

    #[test]
    fn arch_and_branch_are_read_when_the_list_gives_them() {
        let a = parse("org.example.Viewer\tExample Viewer\t1.0 MB\tsystem\tx86_64\tstable\norg.example.Old\tOld\t1.0 MB\tuser\n");
        assert_eq!((a[0].arch.as_str(), a[0].branch.as_str()), ("x86_64", "stable"));
        assert_eq!((a[1].arch.as_str(), a[1].branch.as_str()), ("", ""));
    }

    #[test]
    fn asks_in_the_c_locale_and_reads_the_answer() {
        let r = FakeRunner::new().reply(&["flatpak", "list", "--app"], 0, b"org.example.Viewer\tExample Viewer\t1.0 MB\tsystem\n", b"");
        let Listing::Apps(a) = list(&r) else { panic!("expected apps") };
        assert_eq!(a.len(), 1);
        assert_eq!(r.calls()[0][..3], ["flatpak", "list", "--app"]);
    }

    #[test]
    fn a_failing_tool_is_a_note_and_a_missing_one_is_not() {
        let r = FakeRunner::new().reply(&["flatpak"], 1, b"", b"boom");
        assert!(matches!(list(&r), Listing::Failed));
        // the fake runner's "no such program" answer
        let none = FakeRunner::new();
        assert!(matches!(list(&none), Listing::Absent));
    }
}
