//! AI model files, wherever they are. They are big, slow to fetch again and sometimes not to be had again, so
//! Lunaris never offers one for removal and never moves a folder that holds one.

use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// A file this big with one of the endings below is a model file.
pub const MODEL_MIN: u64 = 100_000_000;
const ENDINGS: [&str; 7] = ["safetensors", "gguf", "ggml", "ckpt", "pt", "pth", "onnx"];

pub const IS_MODEL: &str = "This is an AI model file, so Lunaris will not move it.";
pub const HOLDS_MODELS: &str = "This folder holds AI model files, so Lunaris will not move it.";
pub const CANNOT_TELL: &str = "Lunaris could not look at everything inside, so it cannot tell whether AI model files are in there. It will not move this.";

/// The name ends like a model file's (capitals do not matter).
pub fn has_model_name(path: &Path) -> bool {
    let name = path.file_name().map(OsStrExt::as_bytes).unwrap_or_default();
    let Some(dot) = name.iter().rposition(|b| *b == b'.') else { return false };
    ENDINGS.iter().any(|e| name[dot + 1..].eq_ignore_ascii_case(e.as_bytes()))
}

/// A model file by its name and its size in bytes.
pub fn is_model_file(path: &Path, size: u64) -> bool {
    size >= MODEL_MIN && has_model_name(path)
}

/// The size that counts: how long the file is, or what it takes on the disk when that is more.
pub fn size_of(md: &std::fs::Metadata) -> u64 {
    md.len().max(md.blocks() * 512)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Models {
    None,
    Some,
    /// A folder inside, or the size of a file with a model's name, could not be read.
    CannotTell,
}

/// What one file is, looked at now.
/// A link with a model's name counts as the file it leads to.
pub fn model_at(path: &Path) -> Models {
    if !has_model_name(path) {
        return Models::None;
    }
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() && is_model_file(path, size_of(&m)) => Models::Some,
        Ok(_) => Models::None,
        Err(_) => Models::CannotTell,
    }
}

const STORE: [&str; 3] = ["blobs", "snapshots", "refs"];

/// A folder with `blobs`, `snapshots` and `refs` side by side. The models in `blobs` have no ending to know them by.
pub fn is_store(dir: &Path) -> bool {
    STORE.iter().all(|n| std::fs::symlink_metadata(dir.join(n)).is_ok_and(|m| !m.is_file()))
}

/// True for a store of models as the Hugging Face tools keep them, and for everything in it.
pub fn in_store(path: &Path) -> bool {
    path.ancestors().any(is_store)
}

/// Looks through the real folder now (or at the one file). A link to a folder is never followed, and only a file
/// with a model's name is looked at more closely, so this is quick.
pub fn models_in(path: &Path) -> Models {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Models::None,
        Err(_) => return Models::CannotTell,
        Ok(_) if in_store(path) => return Models::Some,
        Ok(m) if !m.is_dir() => return model_at(path),
        Ok(_) => {}
    }
    let mut answer = Models::None;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let rd = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                answer = Models::CannotTell;
                continue;
            }
        };
        let mut of_store = 0;
        for entry in rd {
            let Ok((entry, kind)) = entry.and_then(|e| e.file_type().map(|t| (e, t))) else {
                answer = Models::CannotTell;
                continue;
            };
            of_store += usize::from(!kind.is_file() && STORE.iter().any(|n| entry.file_name() == *n));
            if of_store == STORE.len() {
                return Models::Some;
            }
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() || kind.is_symlink() {
                match model_at(&entry.path()) {
                    Models::None => {}
                    Models::Some => return Models::Some,
                    Models::CannotTell => answer = Models::CannotTell,
                }
            }
        }
    }
    answer
}

#[cfg(test)]
pub mod testing {
    use std::path::{Path, PathBuf};
    /// A file of `size` bytes that takes no room on the disk.
    pub fn model(at: &Path, size: u64) -> PathBuf {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::File::create(at).unwrap().set_len(size).unwrap();
        at.to_path_buf()
    }

    /// A store as the Hugging Face tools make it; the model in it is only 300 KB, and known by nothing but its place.
    pub fn store(at: &Path) -> PathBuf {
        for d in ["blobs", "refs", "snapshots/c0ffee"] {
            std::fs::create_dir_all(at.join(d)).unwrap();
        }
        std::fs::write(at.join("blobs/0a1b"), vec![1u8; 300_000]).unwrap();
        std::fs::write(at.join("refs/main"), "c0ffee").unwrap();
        std::os::unix::fs::symlink("../../blobs/0a1b", at.join("snapshots/c0ffee/x.safetensors")).unwrap();
        at.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::model;
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn a_model_file_is_known_by_its_ending_and_its_size() {
        for n in ["a.safetensors", "b.gguf", "c.ggml", "d.ckpt", "e.pt", "f.pth", "g.onnx", "H.SafeTensors", "I.GGUF", ".gguf", "llama-7b.Q4_K_M.gguf"] {
            assert!(is_model_file(&Path::new("/h/u/anywhere").join(n), MODEL_MIN), "{n}");
            assert!(!is_model_file(&Path::new("/h/u/anywhere").join(n), MODEL_MIN - 1), "{n}: a small one can be made again");
        }
        for n in ["a.iso", "b.pts", "c.ptx", "gguf", "d.gguf.txt", "e.gguf.part", "safetensors", "f.bin"] {
            assert!(!is_model_file(&Path::new("/h/u").join(n), 1 << 40), "{n}");
        }
    }

    #[test]
    fn a_folder_is_looked_through_all_the_way_down_without_following_links() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("d");
        std::fs::create_dir_all(d.join("a/b/c")).unwrap();
        let small = model(&d.join("a/small.gguf"), MODEL_MIN - 1);
        model(&t.path().join("elsewhere/big.gguf"), MODEL_MIN);
        symlink(&small, d.join("a/link-to-small.gguf")).unwrap();
        symlink(t.path().join("elsewhere"), d.join("a/folder-link")).unwrap();
        assert_eq!(models_in(&d), Models::None);
        let big = model(&d.join("a/b/c/Big.GGUF"), MODEL_MIN);
        assert_eq!(models_in(&d), Models::Some);
        assert_eq!(models_in(&big), Models::Some, "one file");
        assert_eq!(models_in(&d.join("not-there")), Models::None);
    }

    #[test]
    fn a_link_with_a_models_name_counts_as_the_file_it_leads_to() {
        let t = tempfile::tempdir().unwrap();
        let blob = model(&t.path().join("elsewhere/0a1b2c"), MODEL_MIN);
        let d = t.path().join("d/in");
        std::fs::create_dir_all(&d).unwrap();
        symlink(&blob, d.join("plain-name")).unwrap();
        assert_eq!(models_in(&t.path().join("d")), Models::None);
        symlink(&blob, d.join("x.safetensors")).unwrap();
        assert_eq!(models_in(&t.path().join("d")), Models::Some);
        assert_eq!(models_in(&d.join("x.safetensors")), Models::Some, "the link itself");
    }

    #[test]
    fn a_size_that_cannot_be_read_is_not_taken_for_small() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("d");
        std::fs::create_dir_all(&d).unwrap();
        // The drive with the model is not connected.
        symlink(t.path().join("not-connected/x.gguf"), d.join("x.gguf")).unwrap();
        assert_eq!(models_in(&d), Models::CannotTell);
        // A folder that lists its names but does not let anyone look at the files.
        let listed = t.path().join("listed");
        model(&listed.join("y.gguf"), MODEL_MIN);
        std::fs::set_permissions(&listed, std::fs::Permissions::from_mode(0o444)).unwrap();
        let seen = (models_in(&listed), model_at(&listed.join("y.gguf")));
        std::fs::set_permissions(&listed, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(seen, (Models::CannotTell, Models::CannotTell));
        assert_eq!(models_in(&listed), Models::Some);
    }

    #[test]
    fn a_store_of_blobs_snapshots_and_refs_is_protected_as_a_whole() {
        let t = tempfile::tempdir().unwrap();
        let store = testing::store(&t.path().join("ai/hub/models--a--b"));
        for p in ["", "blobs", "blobs/0a1b", "snapshots", "snapshots/c0ffee/x.safetensors", "refs/main"] {
            assert!(in_store(&store.join(p)), "{p}");
            assert_eq!(models_in(&store.join(p)), Models::Some, "{p}");
        }
        assert_eq!(models_in(&t.path().join("ai")), Models::Some, "a folder above it holds it");
        assert!(!in_store(&t.path().join("ai/hub")));
        // Two of the three are not a store.
        std::fs::create_dir_all(t.path().join("other/blobs")).unwrap();
        std::fs::create_dir_all(t.path().join("other/refs")).unwrap();
        assert!(!in_store(&t.path().join("other/blobs/a")));
        assert_eq!(models_in(&t.path().join("other")), Models::None);
    }

    #[test]
    fn a_folder_that_cannot_be_read_is_not_taken_for_empty() {
        let t = tempfile::tempdir().unwrap();
        let shut = t.path().join("d/shut");
        std::fs::create_dir_all(&shut).unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
        let before = models_in(&t.path().join("d"));
        model(&t.path().join("d/x.onnx"), MODEL_MIN);
        let after = models_in(&t.path().join("d"));
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!((before, after), (Models::CannotTell, Models::Some));
    }
}
