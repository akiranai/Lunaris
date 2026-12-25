//! The fixed list of things the cleaner knows about (spec 7.5). Anything that
//! is not in this list is never offered. Protected folders are not catalog
//! entries: the preview lists them as information-only rows.

use crate::config::Config;
use crate::paths::Paths;
use crate::scan::{contains_protected, is_protected, protected_here};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    Leftover,
    Optional,
    /// The owner's own decision: does not come back by itself, so it is never ticked and never counted as safe.
    Choice,
    Protected,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Method {
    /// Remove what is inside these folders (the folders stay).
    RemoveContents { roots: Vec<PathBuf> },
    EmptyTrash,
    PaccacheOld,
    Orphans,
    /// Runtimes, languages and graphics parts that Flatpak lists as unused.
    FlatpakParts,
    JournalVacuum,
    /// Information only.
    None,
}

#[derive(Clone, Debug)]
pub struct CatalogEntry {
    pub id: &'static str,
    pub label: &'static str,
    pub explain: &'static str,
    pub tier: Tier,
    pub method: Method,
    /// Process names; while one is running the entry is disabled.
    pub busy_if_running: &'static [&'static str],
}

/// The protected folders of this computer plus the owner's additions.
pub fn protected_list(p: &Paths, cfg: &Config) -> Vec<PathBuf> {
    let mut v = protected_here(&p.home);
    v.extend(cfg.protected_paths.iter().cloned());
    v
}

/// The browser's plain name for "Close <browser> first."
pub fn busy_name(id: &str) -> &'static str {
    match id {
        "zen" => "Zen",
        "firefox" => "Firefox",
        "chromium" => "Chromium",
        "chrome" => "Chrome",
        "brave" => "Brave",
        _ => "the program",
    }
}

fn contents(p: &Paths, rel: &[&str]) -> Method {
    Method::RemoveContents { roots: rel.iter().map(|r| p.home.join(r)).collect() }
}

fn entry(id: &'static str, label: &'static str, explain: &'static str, tier: Tier, method: Method, busy: &'static [&'static str]) -> CatalogEntry {
    CatalogEntry { id, label, explain, tier, method, busy_if_running: busy }
}

/// Every entry the cleaner can offer on this machine's paths. A folder entry
/// whose folders are protected (built-in or added by the owner), or contain a
/// protected folder, is left out entirely.
pub fn catalog(p: &Paths, cfg: &Config) -> Vec<CatalogEntry> {
    use Tier::{Choice as C, Leftover as L, Optional as O};
    let c = |id, label, explain, tier, rel: &[&str], busy| entry(id, label, explain, tier, contents(p, rel), busy);
    let all = vec![
        entry("pkg-cache", "Old package versions", "Older copies of programs that stay on disk after updates. The two newest versions of each installed program are kept, so you can still go back.", L, Method::PaccacheOld, &[]),
        entry("orphans", "Packages nothing needs any more", "No other installed program needs these any more. You may still use some of them yourself, such as developer tools, so look through the list first and tick only what you do not need.", C, Method::Orphans, &[]),
        entry("flatpak-parts", "Flatpak parts no app uses", "Shared parts that came with Flatpak apps you no longer have, and older graphics parts. Flatpak gets them again by itself when an app needs them.", C, Method::FlatpakParts, &[]),
        c("aur-builds", "Build leftovers from community packages", "Source code and build folders that the package helpers paru and yay keep after installing community-made programs. They are downloaded again when needed.", L, &[".cache/paru/clone", ".cache/yay"], &[]),
        entry("journal", "System logs older than 4 weeks", "The size shown is the whole system log; only the part older than four weeks is removed.", L, Method::JournalVacuum, &[]),
        c("thumbnails", "Image preview thumbnails", "Small previews of your pictures made by the file manager. They are made again when you open a folder.", L, &[".cache/thumbnails"], &[]),
        entry("trash", "Trash", "The last place things can be brought back from, including what Lunaris moved there. Emptying it removes everything in it for good, on every drive.", C, Method::EmptyTrash, &[]),
        c("pip", "Python package downloads (pip)", "Packages pip downloaded earlier. They are downloaded again next time.", O, &[".cache/pip"], &[]),
        c("uv", "Python tool downloads (uv)", "Packages and Python versions that uv downloaded earlier.", O, &[".cache/uv"], &[]),
        c("pnpm", "JavaScript package downloads (pnpm)", "Packages pnpm downloaded earlier.", O, &[".cache/pnpm"], &[]),
        c("npm", "JavaScript package downloads (npm)", "Packages npm downloaded earlier.", O, &[".npm/_cacache"], &[]),
        c("go-build", "Go programming leftovers", "Compiled pieces of programs written in Go. The next build is slower while it fills up again.", O, &[".cache/go-build"], &[]),
        c("electron", "App framework downloads", "Runtime files that were downloaded for apps built with Electron.", O, &[".cache/electron"], &[]),
        c("playwright", "Test browser downloads", "Browsers that were downloaded for automated testing. They are downloaded again when needed.", O, &[".cache/ms-playwright"], &[]),
        c("debuginfod", "Crash-report helper downloads", "Extra information that was downloaded to explain program crashes.", O, &[".cache/debuginfod_client"], &[]),
        c("zen", "Zen browser cache", "Saved copies of web pages and pictures. Sites load a little slower at first afterwards.", O, &[".cache/zen"], &["zen", "zen-bin"]),
        c("firefox", "Firefox cache", "Saved copies of web pages and pictures. Sites load a little slower at first afterwards.", O, &[".cache/mozilla"], &["firefox"]),
        c("chromium", "Chromium cache", "Saved copies of web pages and pictures. Sites load a little slower at first afterwards.", O, &[".cache/chromium"], &["chromium"]),
        c("chrome", "Chrome cache", "Saved copies of web pages and pictures. Sites load a little slower at first afterwards.", O, &[".cache/google-chrome"], &["chrome", "google-chrome", "google-chrome-stable"]),
        c("brave", "Brave cache", "Saved copies of web pages and pictures. Sites load a little slower at first afterwards.", O, &[".cache/BraveSoftware"], &["brave", "brave-browser"]),
        c("spotify", "Spotify cache", "Songs Spotify saved for faster playing. They are downloaded again when played.", O, &[".cache/spotify"], &[]),
        c("gpu-shaders", "Game graphics cache", "Prepared graphics code for games. Games may stutter briefly while it is rebuilt.", O, &[".cache/nvidia"], &[]),
    ];
    let prot = protected_list(p, cfg);
    all.into_iter()
        .filter_map(|mut e| {
            if let Method::RemoveContents { roots } = &mut e.method {
                roots.retain(|r| !is_protected(r, &prot) && !contains_protected(r, &prot));
                if roots.is_empty() {
                    return None;
                }
            }
            Some(e)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat(cfg: &Config) -> Vec<CatalogEntry> {
        catalog(&Paths::under(std::path::Path::new("/h/u")), cfg)
    }

    #[test]
    fn ids_and_tiers_follow_the_spec() {
        let c = cat(&Config::default());
        let ids = |t: Tier| c.iter().filter(|e| e.tier == t).map(|e| e.id).collect::<Vec<_>>();
        assert_eq!(ids(Tier::Leftover), ["pkg-cache", "aur-builds", "journal", "thumbnails"]);
        assert_eq!(ids(Tier::Choice), ["orphans", "flatpak-parts", "trash"]);
        assert_eq!(
            ids(Tier::Optional),
            ["pip", "uv", "pnpm", "npm", "go-build", "electron", "playwright", "debuginfod", "zen", "firefox", "chromium", "chrome", "brave", "spotify", "gpu-shaders"]
        );
        assert!(ids(Tier::Protected).is_empty());
    }

    #[test]
    fn no_entry_can_reach_an_ai_model_folder() {
        let p = Paths::under(std::path::Path::new("/h/u"));
        let mut cfg = Config::default();
        cfg.protected_paths.push(PathBuf::from("/h/u/.cache/pip"));
        let prot = protected_list(&p, &cfg);
        for e in catalog(&p, &cfg) {
            if let Method::RemoveContents { roots } = e.method {
                for r in roots {
                    assert!(!is_protected(&r, &prot) && !contains_protected(&r, &prot), "{} reaches a protected folder", e.id);
                }
            }
        }
        // The owner's addition removed the entry completely.
        assert!(!catalog(&p, &cfg).iter().any(|e| e.id == "pip"));
    }

    #[test]
    fn aur_builds_has_two_roots_and_npm_is_the_cacache() {
        let c = cat(&Config::default());
        let roots = |id: &str| match &c.iter().find(|e| e.id == id).unwrap().method {
            Method::RemoveContents { roots } => roots.clone(),
            m => panic!("{m:?}"),
        };
        assert_eq!(roots("aur-builds"), [PathBuf::from("/h/u/.cache/paru/clone"), PathBuf::from("/h/u/.cache/yay")]);
        assert_eq!(roots("npm"), [PathBuf::from("/h/u/.npm/_cacache")]);
        assert_eq!(c.iter().find(|e| e.id == "zen").unwrap().busy_if_running, ["zen", "zen-bin"]);
        assert_eq!(c.iter().find(|e| e.id == "firefox").unwrap().busy_if_running, ["firefox"]);
    }
}
