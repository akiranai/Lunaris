//! Which program a game is, as MangoHud names it (version 5, 7.1): the file name rules and the small private
//! file of learned names. MangoHud looks for `<program>.conf`; `appid.rs` reads the name from the game's own
//! process once per session (the one reader of the process list), and it is kept here under the game's final
//! key. The name is never taken from anything the window sends: it comes from `/proc`, then has to pass
//! `valid_stem`.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;

pub const FILE: &str = "game-programs.json";
const KEEP: usize = 200;
/// The longest settings file name (without `.conf`).
pub const STEM_MAX: usize = 60;
/// Programs that start a game but are not it: no settings file is made for these.
pub const NOT_A_GAME: [&str; 8] = ["gamescope", "gamescope-wl", "steam", "steamwebhelper", "reaper", "pressure-vessel", "python", "python3"];

/// Characters a program name may have to be used as a file name: letters, digits, space, `.`, `_`, `-`, `+`;
/// no separator, not starting with a dot or a space, not ending in a space, no `..`, at most `STEM_MAX`.
pub fn valid_stem(s: &str) -> bool {
    !s.is_empty()
        && s.chars().count() <= STEM_MAX
        && !s.starts_with(['.', ' '])
        && !s.ends_with(' ')
        && !s.contains("..")
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-' | '+'))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Entry {
    key: String,
    stem: String,
    seen_s: i64,
    /// The program has a name MangoHud would use that Lunaris will not put in a file name (`stem` is empty).
    #[serde(default)]
    odd: bool,
}

/// What is known about a game's program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Learned {
    Nothing,
    Name(String),
    Odd,
}

/// The learned names, in a small private file.
pub struct Store {
    path: std::path::PathBuf,
    list: Mutex<Vec<Entry>>,
}

impl Store {
    pub fn open(path: std::path::PathBuf) -> Store {
        let mut list: Vec<Entry> = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        list.retain(|e| (if e.odd { e.stem.is_empty() } else { valid_stem(&e.stem) }) && !e.key.is_empty() && e.key.len() <= 80);
        list.truncate(KEEP);
        Store { path, list: Mutex::new(list) }
    }

    pub fn learned(&self, key: &str) -> Learned {
        match self.list.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|e| e.key == key) {
            None => Learned::Nothing,
            Some(e) if e.odd => Learned::Odd,
            Some(e) => Learned::Name(e.stem.clone()),
        }
    }

    /// Every learned program and the key of its game.
    pub fn programs(&self) -> Vec<(String, String)> {
        self.list.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|e| !e.odd).map(|e| (e.key.clone(), e.stem.clone())).collect()
    }

    /// The settings-file name, when there is one Lunaris may write.
    pub fn get(&self, key: &str) -> Option<String> {
        match self.learned(key) {
            Learned::Name(s) => Some(s),
            _ => None,
        }
    }

    /// Keeps `stem` for `key` (validated again here). Written only when it changed.
    pub fn learn(&self, key: &str, stem: &str, now_s: i64) {
        if valid_stem(stem) {
            self.put(key, stem, false, now_s);
        }
    }

    /// Keeps what one look found: the latest look wins; `Unknown` changes nothing.
    pub fn learn_program(&self, key: &str, p: &super::appid::Program, now_s: i64) {
        match p {
            super::appid::Program::Name(s) => self.learn(key, s, now_s),
            super::appid::Program::Odd => self.put(key, "", true, now_s),
            super::appid::Program::Unknown => {}
        }
    }

    fn put(&self, key: &str, stem: &str, odd: bool, now_s: i64) {
        if key.is_empty() || key.len() > 80 {
            return;
        }
        let body = {
            let mut v = self.list.lock().unwrap_or_else(|e| e.into_inner());
            match v.iter_mut().find(|e| e.key == key) {
                Some(e) if e.stem == stem && e.odd == odd => return,
                Some(e) => {
                    e.stem = stem.to_string();
                    e.odd = odd;
                    e.seen_s = now_s;
                }
                None => v.push(Entry { key: key.to_string(), stem: stem.to_string(), seen_s: now_s, odd }),
            }
            v.sort_by_key(|e| std::cmp::Reverse(e.seen_s));
            v.truncate(KEEP);
            serde_json::to_vec(&*v).ok()
        };
        // Written with no lock held.
        if let Some(b) = body {
            let _ = crate::history::ring::save_bytes(&self.path, &b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_settings_file_name_has_no_separator_dot_start_or_odd_character() {
        for ok in ["hl2_linux", "wine-Example Game", "a", "Game-1.5+x", "wine-Game_2"] {
            assert!(valid_stem(ok), "{ok}");
        }
        for bad in ["", ".hidden", "a/b", "a\\b", "..", "a..b", " lead", "trail ", "a\nb", "a\0b", "caf\u{e9}", "a:b", "a*b", "a;b", &"x".repeat(STEM_MAX + 1)] {
            assert!(!valid_stem(bad), "{bad:?}");
        }
        assert!(valid_stem(&"x".repeat(STEM_MAX)));
    }

    #[test]
    fn the_names_are_kept_in_a_private_file_and_a_bad_one_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("s").join(FILE);
        let st = Store::open(f.clone());
        assert_eq!(st.get("steam:1"), None);
        st.learn("steam:1", "wine-Racer", 5);
        st.learn("steam:2", "../evil", 5);
        st.learn("steam:3", ".conf", 5);
        st.learn("", "ok", 5);
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        let again = Store::open(f.clone());
        assert_eq!(again.get("steam:1").as_deref(), Some("wine-Racer"));
        assert_eq!((again.get("steam:2"), again.get("steam:3")), (None, None));
        again.learn("steam:1", "wine-Racer2", 9);
        assert_eq!(Store::open(f.clone()).get("steam:1").as_deref(), Some("wine-Racer2"), "a changed name replaces the old one");
        // a damaged or hand-edited file cannot smuggle a bad name in
        std::fs::write(&f, r#"[{"key":"steam:9","stem":"../../x","seen_s":1},{"key":"steam:8","stem":"fine","seen_s":1},{"key":"steam:7","stem":"x","odd":true,"seen_s":1}]"#).unwrap();
        let s = Store::open(f);
        assert_eq!((s.get("steam:9"), s.get("steam:8").as_deref()), (None, Some("fine")));
        assert_eq!(s.learned("steam:7"), Learned::Nothing, "an odd entry that carries a name is refused");
    }

    #[test]
    fn the_latest_look_wins_unknown_changes_nothing_and_odd_is_kept_apart() {
        use super::super::appid::Program;
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join(FILE);
        let st = Store::open(f.clone());
        st.learn_program("k", &Program::Name("a".into()), 1);
        st.learn_program("k", &Program::Unknown, 2);
        assert_eq!(st.learned("k"), Learned::Name("a".into()));
        st.learn_program("k", &Program::Name("b".into()), 3);
        assert_eq!(st.get("k").as_deref(), Some("b"));
        st.learn_program("k", &Program::Odd, 4);
        assert_eq!((st.learned("k"), st.get("k")), (Learned::Odd, None));
        assert_eq!(Store::open(f).learned("k"), Learned::Odd, "kept across a restart");
    }

    #[test]
    fn the_list_is_bounded() {
        let d = tempfile::tempdir().unwrap();
        let st = Store::open(d.path().join(FILE));
        for i in 0..(KEEP as i64 + 30) {
            st.learn(&format!("steam:{i}"), "g", i);
        }
        assert_eq!(st.list.lock().unwrap().len(), KEEP);
        assert_eq!(st.get("steam:0"), None, "the oldest went");
    }
}
