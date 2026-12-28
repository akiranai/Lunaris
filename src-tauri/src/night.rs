//! The desktop shell's painted night. Beside its settings the shell keeps a folder `night/` with the pictures of the
//! lake (renderer/js/lake) in the colours of the palette in use, one WebP file for each name of `PICTURES`, and a
//! `night.json` that names the night's colours. The lake takes those pictures in place of its own. Only these files are
//! read, nothing is written, and it is all of them or none: half a set would mix two nights.

use crate::paths::Paths;
use base64::Engine;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The names of the pictures, the same as in renderer/js/lake/lake-model.js.
pub const PICTURES: [&str; 17] = [
    "sky", "moon", "aurora-1", "aurora-2", "aurora-3", "clouds-high", "shore-left", "shore-right", "path-1", "path-2", "path-3",
    "lilies-left", "lilies-right", "branch", "petal-1", "petal-2", "petal-3",
];
/// The colours the window asks for by name, `#rrggbb` each.
const COLOURS: [&str; 8] = ["top", "low", "haze", "middle", "light", "warm", "aurora-low", "aurora-high"];

/// The largest file and the largest set that are read (the shell's own are under 200 KiB and under 1 MiB).
const MAX_FILE: u64 = 2 << 20;
const MAX_ALL: usize = 8 << 20;

/// What the window gets: every picture written out as a `data:` address, which its content rules already allow.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Night {
    /// Another one whenever a picture or a colour is another: the same night is not put up twice.
    pub id: String,
    pub pictures: BTreeMap<&'static str, String>,
    pub colours: BTreeMap<&'static str, String>,
}

/// Where the shell keeps its night: in the folder of its settings file.
pub fn folder(p: &Paths) -> PathBuf {
    crate::theme::selene_file(p).with_file_name("night")
}

/// A whole WebP file: its own header says how long it is, so one that is still being written is not taken.
fn is_webp(b: &[u8]) -> bool {
    b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" && {
        let said = u64::from(u32::from_le_bytes([b[4], b[5], b[6], b[7]])) + 8;
        b.len() as u64 == said
    }
}

/// At most `max` bytes of a regular file; None for anything else (missing, folder, pipe, larger).
fn read_bounded(path: &Path, max: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    std::fs::File::open(path).ok()?.take(max + 1).read_to_end(&mut buf).ok()?;
    (buf.len() as u64 <= max).then_some(buf)
}

/// `#rrggbb` as it stands, nothing else.
fn colour(v: Option<&serde_json::Value>) -> Option<String> {
    let s = v?.as_str()?;
    (s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.to_string())
}

/// The shell's night, or None when it keeps none or a picture is missing or no picture.
pub fn load(p: &Paths) -> Option<Night> {
    use sha2::Digest;
    let dir = folder(p);
    let mut sum = sha2::Sha256::new();
    let mut pictures = BTreeMap::new();
    let mut all = 0;
    for name in PICTURES {
        let bytes = read_bounded(&dir.join(format!("{name}.webp")), MAX_FILE).filter(|b| is_webp(b))?;
        all += bytes.len();
        if all > MAX_ALL {
            return None;
        }
        sum.update(name);
        sum.update(&bytes);
        pictures.insert(name, format!("data:image/webp;base64,{}", base64::engine::general_purpose::STANDARD.encode(&bytes)));
    }
    let said = read_bounded(&dir.join("night.json"), 1 << 16).and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    let colours: BTreeMap<_, _> = COLOURS.iter().filter_map(|&k| Some((k, colour(said.as_ref()?.get("colours")?.get(k))?))).collect();
    for (k, v) in &colours {
        sum.update(format!("{k}{v}"));
    }
    let id = sum.finalize().iter().take(12).map(|b| format!("{b:02x}")).collect();
    Some(Night { id, pictures, colours })
}

/// Of every file its time of last write and size; None while one is missing.
type Stamp = Option<Vec<(SystemTime, u64)>>;

fn stamp(dir: &Path) -> Stamp {
    PICTURES.iter().map(|n| format!("{n}.webp")).chain(["night.json".to_string()]).map(|n| {
        let m = std::fs::metadata(dir.join(&n));
        // The colours may be missing, the pictures not.
        if n == "night.json" && m.is_err() {
            return Some((SystemTime::UNIX_EPOCH, 0));
        }
        let m = m.ok()?;
        Some((m.modified().ok()?, m.len()))
    }).collect()
}

/// Notices another night. The shell writes the files one after another, so a change counts only when the next look
/// finds the folder as the last one did.
pub struct Watch {
    dir: PathBuf,
    told: Stamp,
    last: Stamp,
}

impl Watch {
    pub fn new(p: &Paths) -> Watch {
        let dir = folder(p);
        let now = stamp(&dir);
        Watch { dir, told: now.clone(), last: now }
    }

    /// One look: whether there is another night than the last time this said so.
    pub fn changed(&mut self) -> bool {
        let now = stamp(&self.dir);
        let rests = now == self.last;
        let other = rests && now != self.told;
        if other {
            self.told = now.clone();
        }
        self.last = now;
        other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The smallest file that says it is a WebP picture, with `more` to tell one from another.
    fn webp(more: &[u8]) -> Vec<u8> {
        let mut b = b"RIFF\0\0\0\0WEBPVP8 ".to_vec();
        b.extend_from_slice(more);
        let said = (b.len() as u32 - 8).to_le_bytes();
        b[4..8].copy_from_slice(&said);
        b
    }

    fn night() -> (tempfile::TempDir, Paths, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        let dir = folder(&p);
        std::fs::create_dir_all(&dir).unwrap();
        for n in PICTURES {
            std::fs::write(dir.join(format!("{n}.webp")), webp(n.as_bytes())).unwrap();
        }
        (d, p, dir)
    }

    #[test]
    fn it_stands_beside_the_shells_settings() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        assert_eq!(folder(&p).parent(), crate::theme::selene_file(&p).parent());
        assert_eq!(load(&p), None, "a desktop without it");
    }

    #[test]
    fn a_whole_set_comes_as_addresses_the_window_may_open() {
        let (_d, p, dir) = night();
        let n = load(&p).unwrap();
        assert_eq!(n.pictures.len(), PICTURES.len());
        assert!(n.pictures.values().all(|v| v.starts_with("data:image/webp;base64,UklGR")));
        assert!(n.colours.is_empty(), "no night.json, no colours");
        std::fs::write(dir.join("night.json"), r##"{"colours":{"top":"#05071c","low":"red","haze":"#4a55c8","aurora-low":"#2fb4c8","shade":"#ffffff"}}"##).unwrap();
        let m = load(&p).unwrap();
        assert_eq!(m.colours.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>(), ["aurora-low #2fb4c8", "haze #4a55c8", "top #05071c"], "only the ones asked for, only colours");
        assert_ne!(m.id, n.id);
        assert_eq!(load(&p).unwrap().id, m.id, "the same night, the same name");
        std::fs::write(dir.join("moon.webp"), webp(b"another moon")).unwrap();
        assert_ne!(load(&p).unwrap().id, m.id);
    }

    #[test]
    fn half_a_set_is_none() {
        let (_d, p, dir) = night();
        let moon = dir.join("moon.webp");
        for (what, bytes) in [("no picture", b"<svg/>".to_vec()), ("still being written", webp(b"moon")[..14].to_vec()), ("empty", vec![]), ("too large", webp(&vec![0; MAX_FILE as usize]))] {
            std::fs::write(&moon, bytes).unwrap();
            assert_eq!(load(&p), None, "{what}");
        }
        std::fs::remove_file(&moon).unwrap();
        assert_eq!(load(&p), None, "missing");
        std::fs::create_dir(&moon).unwrap();
        assert_eq!(load(&p), None, "a folder");
    }

    #[test]
    fn a_change_is_told_once_and_only_when_the_folder_rests() {
        let (_d, p, dir) = night();
        let mut w = Watch::new(&p);
        assert!(!w.changed());
        std::fs::write(dir.join("sky.webp"), webp(b"another sky")).unwrap();
        assert!(!w.changed(), "it may still be written");
        std::fs::write(dir.join("moon.webp"), webp(b"and another moon")).unwrap();
        assert!(!w.changed());
        assert!(w.changed());
        assert!(!w.changed(), "told once");
        std::fs::write(dir.join("night.json"), "{}").unwrap();
        assert!(!w.changed());
        assert!(w.changed(), "the colours count too");
        std::fs::remove_file(dir.join("branch.webp")).unwrap();
        assert!(!w.changed());
        assert!(w.changed(), "gone: the window goes back to its own pictures");
        std::fs::remove_file(dir.join("sky.webp")).unwrap();
        assert!(!w.changed());
        assert!(!w.changed(), "still none");
    }

    #[test]
    fn the_names_are_the_ones_the_window_asks_for() {
        let js = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../renderer/js/lake/lake-model.js")).unwrap();
        let list = js.split("export const PICTURES = [").nth(1).and_then(|s| s.split(']').next()).unwrap();
        let names: Vec<_> = list.split('\'').skip(1).step_by(2).collect();
        assert_eq!(names, PICTURES);
    }
}
