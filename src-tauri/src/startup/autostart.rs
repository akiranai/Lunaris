//! Desktop autostart entries: the personal ones and the system-wide ones.
//! The original is never edited or deleted; hiding writes a personal copy (or
//! sets one key in the owner's own file), atomically, and can be reversed.

use super::units::is_locked;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

const MAX_ENTRY_BYTES: u64 = 64 * 1024;
/// Lunaris's own entry belongs to the Settings page, not to this list.
const OWN_ENTRY: &str = "lunaris.desktop";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AutostartEntry {
    /// Row id in the window (`autostart:<file name>`).
    pub id: String,
    pub file: String,
    pub name: String,
    pub exec: String,
    /// Comes from the system-wide folder (and has no personal copy).
    pub system: bool,
    pub hidden: bool,
    pub locked: bool,
}

/// What a switch changed, so it can be put back.
#[derive(Clone, Debug, PartialEq)]
pub struct Reverse {
    pub file: String,
    /// The personal file as it was before; None when there was none (undo removes the copy made).
    pub prior: Option<Vec<u8>>,
}

pub fn valid_file_name(n: &str) -> bool {
    n.ends_with(".desktop") && n.len() <= 200 && !n.starts_with('.') && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@' | '+'))
}

pub(crate) fn read_entry(path: &Path) -> Option<String> {
    let md = std::fs::metadata(path).ok()?;
    if !md.is_file() || md.len() > MAX_ENTRY_BYTES {
        return None;
    }
    std::fs::read(path).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The value of `key` inside the `[Desktop Entry]` group.
pub(crate) fn key_of(text: &str, key: &str) -> Option<String> {
    let mut inside = false;
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            inside = l == "[Desktop Entry]";
        } else if inside {
            if let Some((k, v)) = l.split_once('=') {
                if k.trim() == key {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

/// The program that an `Exec` value starts, without its quotes, and what follows it.
pub(crate) fn program_of(exec: &str) -> Option<(String, String)> {
    // A backslash stands for itself only as two, in every value of such a file; then come the quotes of `Exec`.
    let (mut text, mut c) = (String::new(), exec.trim().chars());
    while let Some(ch) = c.next() {
        match (ch, if ch == '\\' { c.next() } else { None }) {
            ('\\', Some('s')) => text.push(' '),
            ('\\', Some('\\') | None) => text.push('\\'),
            ('\\', Some(other)) => text.extend(['\\', other]),
            _ => text.push(ch),
        }
    }
    let (mut program, mut quoted, mut c) = (String::new(), false, text.chars());
    while let Some(ch) = c.next() {
        match ch {
            '"' => quoted = !quoted,
            '\\' if quoted => program.push(c.next()?),
            ch if ch.is_whitespace() && !quoted => break,
            ch => program.push(ch),
        }
    }
    (!program.is_empty()).then(|| (program.replace("%%", "%"), c.as_str().trim().to_string()))
}

/// Whether an entry can start anything: a program named by its full path has to be there.
pub(crate) fn program_is_there(exec: &str) -> bool {
    program_of(exec).is_some_and(|(p, _)| !Path::new(&p).is_absolute() || Path::new(&p).is_file())
}

fn dir_files(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    rd.flatten().filter_map(|e| e.file_name().to_str().map(String::from)).filter(|n| valid_file_name(n) && n != OWN_ENTRY).collect()
}

pub fn list(personal: &Path, system: &Path) -> Vec<AutostartEntry> {
    let mut by_name: BTreeMap<String, bool> = BTreeMap::new();
    for n in dir_files(system) {
        by_name.insert(n, true);
    }
    for n in dir_files(personal) {
        by_name.insert(n, false);
    }
    let mut out = vec![];
    for (file, _) in by_name {
        let own = read_entry(&personal.join(&file));
        let sys = read_entry(&system.join(&file));
        let Some(text) = own.as_deref().or(sys.as_deref()) else { continue };
        let stem = file.trim_end_matches(".desktop");
        let cut = |s: String| s.chars().take(200).collect::<String>();
        out.push(AutostartEntry {
            id: format!("autostart:{file}"),
            name: cut(key_of(text, "Name").filter(|n| !n.is_empty()).unwrap_or_else(|| stem.to_string())),
            exec: cut(key_of(text, "Exec").unwrap_or_default()),
            system: own.is_none(),
            hidden: own.as_deref().is_some_and(|t| key_of(t, "Hidden").as_deref() == Some("true")),
            locked: is_locked(stem),
            file,
        });
    }
    out
}

/// `text` with `Hidden=true` in its `[Desktop Entry]` group, or with no `Hidden`
/// line at all (`hidden == false`). None when there is no such group.
fn with_hidden(text: &str, hidden: bool) -> Option<String> {
    let mut out: Vec<String> = vec![];
    let mut inside = false;
    let mut found_group = false;
    for l in text.lines() {
        let t = l.trim();
        let is_hidden_line = inside && t.split_once('=').is_some_and(|(k, _)| k.trim() == "Hidden");
        if t.starts_with('[') {
            inside = t == "[Desktop Entry]";
        }
        if is_hidden_line {
            continue;
        }
        out.push(l.to_string());
        if t == "[Desktop Entry]" && !found_group {
            found_group = true;
            if hidden {
                out.push("Hidden=true".into());
            }
        }
    }
    found_group.then(|| out.join("\n") + "\n")
}

fn write_atomic(dir: &Path, file: &str, bytes: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let fail = |_: std::io::Error| "Lunaris could not write the personal start-up entry.".to_string();
    std::fs::create_dir_all(dir).map_err(fail)?;
    use std::io::Write;
    let tmp = dir.join(format!("{file}.lunaris-tmp"));
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(bytes)?;
        // On disk before the rename, so a crash never leaves a half-written entry.
        f.sync_all()
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(fail(e));
    }
    let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644));
    std::fs::rename(&tmp, dir.join(file)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        fail(e)
    })
}

/// Hides or shows one entry by writing the personal file. The system-wide
/// original is only ever read.
pub fn set_hidden(personal: &Path, system: &Path, file: &str, hidden: bool) -> Result<Reverse, String> {
    if !valid_file_name(file) || file == OWN_ENTRY {
        return Err("That is not a start-up entry Lunaris can switch.".into());
    }
    let mine = personal.join(file);
    match std::fs::symlink_metadata(&mine) {
        Ok(m) if !m.is_file() => return Err("The personal entry is not a plain file, so Lunaris left it alone.".into()),
        _ => {}
    }
    // A personal file that is there must be read whole and be text; otherwise it is left alone.
    let prior = match std::fs::symlink_metadata(&mine) {
        Ok(m) => {
            let odd = || "The personal start-up entry could not be read as plain text, so Lunaris left it alone.".to_string();
            if m.len() > MAX_ENTRY_BYTES {
                return Err(odd());
            }
            let bytes = std::fs::read(&mine).map_err(|_| odd())?;
            String::from_utf8(bytes.clone()).map_err(|_| odd())?;
            Some(bytes)
        }
        Err(_) => None,
    };
    let base = match &prior {
        Some(b) => String::from_utf8_lossy(b).into_owned(),
        None if !hidden => return Err("That entry is already on.".into()),
        None => read_entry(&system.join(file)).ok_or("That start-up entry could not be read.")?,
    };
    let new = with_hidden(&base, hidden).ok_or("That start-up entry has no [Desktop Entry] section, so Lunaris left it alone.")?;
    write_atomic(personal, file, new.as_bytes())?;
    Ok(Reverse { file: file.to_string(), prior })
}

/// Puts the personal file back as it was (removing a copy Lunaris made).
pub fn reverse(personal: &Path, r: &Reverse) -> Result<(), String> {
    if !valid_file_name(&r.file) || r.file == OWN_ENTRY {
        return Err("That is not a start-up entry Lunaris can switch.".into());
    }
    match &r.prior {
        Some(b) => write_atomic(personal, &r.file, b),
        None => match std::fs::remove_file(personal.join(&r.file)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err("Lunaris could not remove the personal copy it made.".into()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIX: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/startup");

    fn dirs() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let (p, s) = (d.path().join("personal"), d.path().join("system"));
        for (from, to) in [("autostart-user", &p), ("autostart-system", &s)] {
            std::fs::create_dir_all(to).unwrap();
            for e in std::fs::read_dir(Path::new(FIX).join(from)).unwrap().flatten() {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
        (d, p, s)
    }

    #[test]
    fn lists_personal_and_system_entries_without_lunaris_itself() {
        let (_d, p, s) = dirs();
        let v = list(&p, &s);
        let names: Vec<(&str, &str, bool, bool)> = v.iter().map(|e| (e.file.as_str(), e.name.as_str(), e.system, e.locked)).collect();
        assert_eq!(names, vec![("at-spi-example.desktop", "Accessibility example", true, true), ("example-chat.desktop", "Example Chat", false, false), ("example-tray.desktop", "Example Tray", true, false)]);
        assert_eq!(v[1].exec, "example-chat --minimized");
        assert!(v.iter().all(|e| !e.hidden));
    }

    #[test]
    fn hiding_a_system_entry_writes_a_personal_copy_and_leaves_the_original() {
        let (_d, p, s) = dirs();
        let before = std::fs::read(s.join("example-tray.desktop")).unwrap();
        let r = set_hidden(&p, &s, "example-tray.desktop", true).unwrap();
        assert_eq!(std::fs::read(s.join("example-tray.desktop")).unwrap(), before, "original untouched");
        let copy = std::fs::read_to_string(p.join("example-tray.desktop")).unwrap();
        assert!(copy.contains("Hidden=true") && copy.contains("Exec=example-tray"));
        let e = list(&p, &s).into_iter().find(|e| e.file == "example-tray.desktop").unwrap();
        assert!(e.hidden && !e.system);
        assert!(!p.join("example-tray.desktop.lunaris-tmp").exists());
        reverse(&p, &r).unwrap();
        assert!(!p.join("example-tray.desktop").exists(), "the copy Lunaris made is removed");
    }

    #[test]
    fn a_personal_entry_gets_the_key_set_and_removed_never_deleted() {
        let (_d, p, s) = dirs();
        let orig = std::fs::read(p.join("example-chat.desktop")).unwrap();
        let r = set_hidden(&p, &s, "example-chat.desktop", true).unwrap();
        assert_eq!(r.prior.as_deref(), Some(orig.as_slice()));
        assert!(std::fs::read_to_string(p.join("example-chat.desktop")).unwrap().contains("Hidden=true"));
        // switching on again removes the key and keeps the file
        set_hidden(&p, &s, "example-chat.desktop", false).unwrap();
        let text = std::fs::read_to_string(p.join("example-chat.desktop")).unwrap();
        assert!(!text.contains("Hidden") && text.contains("Exec=example-chat --minimized"));
        // undo of the first change restores the bytes exactly
        reverse(&p, &r).unwrap();
        assert_eq!(std::fs::read(p.join("example-chat.desktop")).unwrap(), orig);
    }

    #[test]
    fn hidden_is_replaced_not_doubled() {
        let t = "[Desktop Entry]\nName=X\nHidden=false\nExec=x\n[Other]\nHidden=keep\n";
        let h = with_hidden(t, true).unwrap();
        assert_eq!(h.matches("Hidden=true").count(), 1);
        assert!(!h.contains("Hidden=false") && h.contains("Hidden=keep"));
        assert_eq!(with_hidden("Name=x\n", true), None);
    }

    #[test]
    fn switching_on_what_is_already_on_and_odd_names_are_refused() {
        let (_d, p, s) = dirs();
        assert!(set_hidden(&p, &s, "example-tray.desktop", false).unwrap_err().contains("already on"));
        for bad in ["../x.desktop", "lunaris.desktop", "a b.desktop", "x.txt", ".hidden.desktop", ""] {
            assert!(set_hidden(&p, &s, bad, true).is_err(), "{bad}");
        }
        assert!(set_hidden(&p, &s, "missing.desktop", true).is_err());
        assert!(!p.join("missing.desktop").exists());
    }

    #[test]
    fn a_personal_file_that_cannot_be_read_as_text_is_never_overwritten() {
        let (_d, p, s) = dirs();
        // over 64 KiB, not UTF-8, and an unreadable one (a directory with the name)
        let mut big = b"[Desktop Entry]\nName=Big\n".to_vec();
        big.resize(70 * 1024, b'#');
        let mut bad = b"[Desktop Entry]\nName=Bad\n".to_vec();
        bad.extend_from_slice(&[0xff, 0xfe, b'\n']);
        for (name, bytes) in [("example-chat.desktop", big), ("example-tray.desktop", bad)] {
            std::fs::write(p.join(name), &bytes).unwrap();
            let e = set_hidden(&p, &s, name, true).unwrap_err();
            assert!(e.contains("left it alone"), "{e}");
            assert_eq!(std::fs::read(p.join(name)).unwrap(), bytes, "{name} untouched");
        }
        assert!(std::fs::read_dir(&p).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".lunaris-tmp")));
    }

    #[test]
    fn the_written_entry_is_complete_and_leaves_no_temp_file() {
        let (_d, p, s) = dirs();
        set_hidden(&p, &s, "example-tray.desktop", true).unwrap();
        assert_eq!(std::fs::read_to_string(p.join("example-tray.desktop")).unwrap(), "[Desktop Entry]\nHidden=true\nType=Application\nName=Example Tray\nExec=example-tray\n");
        assert!(!p.join("example-tray.desktop.lunaris-tmp").exists());
    }

    #[test]
    fn a_personal_link_is_not_followed() {
        let (d, p, s) = dirs();
        let real = d.path().join("real.desktop");
        std::fs::write(&real, "[Desktop Entry]\nName=Real\n").unwrap();
        std::os::unix::fs::symlink(&real, p.join("linked.desktop")).unwrap();
        assert!(set_hidden(&p, &s, "linked.desktop", true).unwrap_err().contains("not a plain file"));
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "[Desktop Entry]\nName=Real\n");
    }
}
