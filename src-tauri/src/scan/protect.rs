//! Protected paths: the owner's AI-model folders cannot be removed from the window.

use std::path::{Component, Path, PathBuf};

/// Folders under the home folder that hold downloaded AI models.
pub fn builtin_protected(home: &Path) -> Vec<PathBuf> {
    [
        ".cache/huggingface",
        ".cache/whisper",
        ".cache/torch",
        ".ollama",
        ".cache/lm-studio",
        ".lmstudio",
    ]
    .iter()
    .map(|p| home.join(p))
    .collect()
}

/// The settings that say where a model program keeps its files, and the folders of programs that may not be there.
const NAMED_BY: [&str; 3] = ["HF_HOME", "HF_HUB_CACHE", "OLLAMA_MODELS"];
const WHEN_THERE: [&str; 3] = [".local/share/nomic.ai", ".local/share/Jan", "jan"];

/// `named` are the values of `NAMED_BY` that are set. One that is not a plain full path, or that is the home folder
/// or lies above it, says nothing useful and is left out: it would protect everything.
fn also_protected(home: &Path, named: &[std::ffi::OsString], there: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for v in named {
        let p: PathBuf = match Path::new(v).strip_prefix("~") {
            Ok(rest) => home.join(rest).components().collect(),
            Err(_) => Path::new(v).components().collect(),
        };
        if p.is_absolute() && !p.components().any(|c| c == Component::ParentDir) && !home.starts_with(&p) && !out.contains(&p) {
            out.push(p);
        }
    }
    out.extend(WHEN_THERE.iter().map(|p| home.join(p)).filter(|p| there(p)));
    out
}

/// Everything that is protected on this computer now, without the owner's own additions.
pub fn protected_here(home: &Path) -> Vec<PathBuf> {
    let named: Vec<std::ffi::OsString> = NAMED_BY.iter().filter_map(std::env::var_os).collect();
    let mut v = builtin_protected(home);
    v.extend(also_protected(home, &named, &|p| p.is_dir()).into_iter().filter(|p| !v.contains(p)).collect::<Vec<_>>());
    v
}

/// Purely lexical clean-up: drops `.`, resolves `..` against the preceding
/// component, ignores trailing slashes. Never touches the file system.
fn normalise(p: &Path) -> Vec<Component<'_>> {
    let mut out: Vec<Component> = Vec::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => match out.last() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                // `/..` is `/`.
                Some(Component::RootDir) | Some(Component::Prefix(_)) => {}
                // Leading `..` of a relative path stays.
                _ => out.push(c),
            },
            _ => out.push(c),
        }
    }
    out
}

/// True when `path` is at or inside any protected path (lexical comparison,
/// whole components only, so `.cache/huggingface2` is not protected).
/// Callers must pass absolute paths: a relative candidate never matches.
pub fn is_protected(path: &Path, protected: &[PathBuf]) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let cand = normalise(path);
    protected.iter().any(|p| {
        let prot = normalise(p);
        !prot.is_empty() && cand.len() >= prot.len() && cand[..prot.len()] == prot[..]
    })
}

/// True when some protected path lies strictly inside `path`, so removing
/// `path` would take it along. Same lexical rules; absolute paths only.
pub fn contains_protected(path: &Path, protected: &[PathBuf]) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let cand = normalise(path);
    protected.iter().any(|p| {
        let prot = normalise(p);
        prot.len() > cand.len() && prot[..cand.len()] == cand[..]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prot() -> Vec<PathBuf> {
        builtin_protected(Path::new("/h/u"))
    }

    #[test]
    fn builtin_list() {
        let p = prot();
        assert_eq!(p.len(), 6);
        assert!(p.contains(&PathBuf::from("/h/u/.cache/huggingface")));
        assert!(p.contains(&PathBuf::from("/h/u/.lmstudio")));
    }

    #[test]
    fn folders_named_by_model_programs_and_the_ones_that_are_there_count_too() {
        let home = Path::new("/h/u");
        let list = |named: &[&str], there: &[&str]| also_protected(home, &named.iter().map(std::ffi::OsString::from).collect::<Vec<_>>(), &|p| there.iter().any(|t| Path::new(t) == p));
        assert_eq!(list(&["/data/hf", "~/models/ollama", "/h/u/hub/"], &[]), ["/data/hf", "/h/u/models/ollama", "/h/u/hub"].map(PathBuf::from));
        assert!(list(&["", "relative/hf", "/data/../hf", "/", "/h", "/h/u", "/h/u/", "~", "~/"], &[]).is_empty());
        assert_eq!(list(&[], &["/h/u/.local/share/nomic.ai", "/h/u/.local/share/Jan", "/h/u/jan"]), ["/h/u/.local/share/nomic.ai", "/h/u/.local/share/Jan", "/h/u/jan"].map(PathBuf::from));
        assert_eq!(list(&[], &["/h/u/jan"]), [PathBuf::from("/h/u/jan")]);
    }

    #[test]
    fn is_protected_blocks_dotdot_tricks() {
        let p = prot();
        assert!(is_protected(Path::new("/h/u/.cache/huggingface"), &p));
        assert!(is_protected(Path::new("/h/u/.cache/huggingface/"), &p));
        assert!(is_protected(Path::new("/h/u/.cache/huggingface/hub/m.bin"), &p));
        assert!(is_protected(Path::new("/h/u/a/../.cache/huggingface"), &p));
        assert!(is_protected(Path::new("/h/u/x/./../.ollama/models/../models"), &p));
        assert!(is_protected(Path::new("/h/u/.cache/huggingface/hub/../../huggingface/x"), &p));
        assert!(is_protected(Path::new("/h/u/./.cache//huggingface"), &p));
        assert!(is_protected(Path::new("/../h/u/.ollama"), &p));
        // Leaving the protected folder through `..` is not protected.
        assert!(!is_protected(Path::new("/h/u/.cache/huggingface/.."), &p));
        assert!(!is_protected(Path::new("/h/u/.cache/huggingface/../other"), &p));
        // Shared prefix only.
        assert!(!is_protected(Path::new("/h/u/.cache/huggingface2"), &p));
        assert!(!is_protected(Path::new("/h/u/.ollama-old/x"), &p));
        assert!(!is_protected(Path::new("/h/u/.cache"), &p));
        assert!(!is_protected(Path::new("/h/u"), &p));
        assert!(!is_protected(Path::new("/other/.cache/huggingface"), &p));
        assert!(!is_protected(Path::new("/h/u/x"), &[]));
    }

    #[test]
    fn contains_protected_for_ancestors_only() {
        let p = prot();
        assert!(contains_protected(Path::new("/h/u/.cache"), &p));
        assert!(contains_protected(Path::new("/h/u"), &p));
        assert!(contains_protected(Path::new("/h/u/x/../.cache/"), &p));
        assert!(contains_protected(Path::new("/"), &p));
        assert!(!contains_protected(Path::new("/h/u/.cache/huggingface"), &p));
        assert!(!contains_protected(Path::new("/h/u/.cache/huggingface/hub"), &p));
        assert!(!contains_protected(Path::new("/h/u/.cache2"), &p));
        assert!(!contains_protected(Path::new("/h/u/.cache/huggingface2"), &p));
        assert!(!contains_protected(Path::new("/h/u/docs"), &p));
        assert!(!contains_protected(Path::new(".cache"), &p));
    }

    #[test]
    fn relative_candidate_never_matches() {
        let p = prot();
        assert!(!is_protected(Path::new(".cache/huggingface"), &p));
        assert!(!is_protected(Path::new("h/u/.cache/huggingface"), &p));
        let rel = vec![PathBuf::from("rel/prot")];
        assert!(!is_protected(Path::new("rel/prot/x"), &rel));
    }

    #[test]
    fn owner_additions_and_unnormalised_entries() {
        let p = vec![PathBuf::from("/h/u/models/")];
        assert!(is_protected(Path::new("/h/u/models/a"), &p));
        let p = vec![PathBuf::from("/h/u/a/../keep")];
        assert!(is_protected(Path::new("/h/u/keep/x"), &p));
    }
}
