//! Steam games, from the library's own manifest files (`appmanifest_*.acf`).

use std::path::{Path, PathBuf};

const MAX_MANIFESTS: usize = 5000;
const MAX_FILE: u64 = 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub appid: String,
    pub name: String,
    pub size: u64,
    /// Steam's own record of the last time it was played (seconds); None when it never was.
    pub last_played: Option<i64>,
}

/// Steam's own tools show up as "games" in the library; they are not.
fn is_tool(name: &str) -> bool {
    ["Steam Linux Runtime", "Proton", "Steamworks Common Redistributables", "Steam Controller Configs"].iter().any(|p| name.starts_with(p))
}

/// The quoted pairs of one manifest, first occurrence of each key wins.
fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|l| {
        let mut q = l.split('"');
        let (_, k, _, v) = (q.next()?, q.next()?, q.next()?, q.next()?);
        (k == key).then_some(v)
    })
}

pub fn parse_manifest(text: &str) -> Option<Game> {
    let appid = value(text, "appid")?.trim().to_string();
    if appid.is_empty() || !appid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let name = value(text, "name")?.trim().to_string();
    // StateFlags bit 4: fully installed.
    let flags: u32 = value(text, "StateFlags").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    if name.is_empty() || is_tool(&name) || flags & 4 == 0 {
        return None;
    }
    Some(Game {
        appid,
        name,
        size: value(text, "SizeOnDisk").and_then(|v| v.trim().parse().ok()).unwrap_or(0),
        last_played: value(text, "LastPlayed").and_then(|v| v.trim().parse::<i64>().ok()).filter(|t| *t > 0),
    })
}

/// The library folders Steam lists (`libraryfolders.vdf`) next to its main one.
fn library_paths(steamapps: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(steamapps.join("libraryfolders.vdf")) else { return vec![] };
    text.lines()
        .filter_map(|l| {
            let mut q = l.split('"');
            let (_, k, _, v) = (q.next()?, q.next()?, q.next()?, q.next()?);
            (k == "path" && Path::new(v).is_absolute()).then(|| PathBuf::from(v).join("steamapps"))
        })
        .collect()
}

/// Whether a library Steam knows of cannot be seen just now (a drive that is not mounted).
pub fn library_missing(steam_roots: &[PathBuf]) -> bool {
    steam_roots.iter().any(|root| (root.is_symlink() && !root.exists()) || library_paths(&root.join("steamapps")).iter().any(|d| !d.is_dir()))
}

/// Every installed game under the given Steam folders (and the libraries they list). Absent folders give none.
pub fn games(steam_roots: &[PathBuf]) -> Vec<Game> {
    let mut apps_dirs: Vec<PathBuf> = Vec::new();
    for root in steam_roots {
        let main = root.join("steamapps");
        for d in std::iter::once(main.clone()).chain(library_paths(&main)) {
            let key = std::fs::canonicalize(&d).unwrap_or(d.clone());
            if d.is_dir() && !apps_dirs.iter().any(|x| std::fs::canonicalize(x).unwrap_or(x.clone()) == key) {
                apps_dirs.push(d);
            }
        }
    }
    let mut out: Vec<Game> = Vec::new();
    let mut seen = 0;
    for dir in apps_dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("appmanifest_") && n.ends_with(".acf"))).collect();
        files.sort();
        for f in files {
            seen += 1;
            if seen > MAX_MANIFESTS {
                return out;
            }
            if std::fs::metadata(&f).map(|m| m.len() > MAX_FILE).unwrap_or(true) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&f) else { continue };
            if let Some(g) = parse_manifest(&String::from_utf8_lossy(&bytes)) {
                if !out.iter().any(|x| x.appid == g.appid) {
                    out.push(g);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy_tree(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            let t = to.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                copy_tree(&e.path(), &t);
            } else {
                std::fs::write(&t, std::fs::read(e.path()).unwrap()).unwrap();
            }
        }
    }

    #[test]
    fn reads_games_from_every_library_and_skips_tools() {
        let fx = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/apps");
        let d = tempfile::tempdir().unwrap();
        copy_tree(&fx.join("steam"), &d.path().join("steam"));
        copy_tree(&fx.join("steam-second"), &d.path().join("steam-second"));
        let vdf = d.path().join("steam/steamapps/libraryfolders.vdf");
        let text = std::fs::read_to_string(&vdf).unwrap().replace("@ROOT@", &d.path().to_string_lossy());
        std::fs::write(&vdf, text).unwrap();
        let mut g = games(&[d.path().join("steam"), d.path().join("steam")]);
        g.sort_by(|a, b| a.appid.cmp(&b.appid));
        let names: Vec<(&str, &str, u64, Option<i64>)> = g.iter().map(|x| (x.appid.as_str(), x.name.as_str(), x.size, x.last_played)).collect();
        assert_eq!(
            names,
            vec![
                ("1000001", "Example Game", 4_294_967_296, Some(1_780_000_000)),
                ("1000002", "Example Puzzle", 524_288_000, None),
                ("1000004", "Example Racer", 1_073_741_824, Some(1_790_000_000)),
            ]
        );
    }

    #[test]
    fn absent_steam_gives_no_rows() {
        assert!(games(&[PathBuf::from("/nonexistent-steam-for-test")]).is_empty());
        assert!(games(&[]).is_empty());
    }

    #[test]
    fn a_listed_library_that_is_not_there_is_told() {
        let d = tempfile::tempdir().unwrap();
        let apps = d.path().join("steam/steamapps");
        std::fs::create_dir_all(&apps).unwrap();
        let list = |p: &Path| std::fs::write(apps.join("libraryfolders.vdf"), format!("\t\"path\"\t\t\"{}\"\n", p.display())).unwrap();
        list(&d.path().join("steam"));
        let roots = [d.path().join("steam"), d.path().join("no-steam")];
        assert!(!library_missing(&roots), "a root that was never there is not a missing library");
        list(&d.path().join("drive-not-there"));
        assert!(library_missing(&roots));
    }

    #[test]
    fn odd_manifests() {
        assert_eq!(parse_manifest("garbage"), None);
        assert_eq!(parse_manifest("\"AppState\"\n{\n\t\"appid\"\t\t\"12x\"\n\t\"name\"\t\t\"X\"\n\t\"StateFlags\"\t\t\"4\"\n}"), None);
        assert_eq!(parse_manifest("\"appid\"\t\"5\"\n\"name\"\t\"\"\n\"StateFlags\"\t\"4\"\n"), None);
        let g = parse_manifest("\"appid\"\t\"5\"\n\"name\"\t\"Five\"\n\"StateFlags\"\t\"4\"\n").unwrap();
        assert_eq!((g.size, g.last_played), (0, None));
    }
}
