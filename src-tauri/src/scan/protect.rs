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
