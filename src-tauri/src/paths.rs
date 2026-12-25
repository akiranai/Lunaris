use std::path::{Path, PathBuf};

/// For fields shown to the window or saved as JSON: a path that is not valid
/// UTF-8 is written with replacement characters instead of failing the whole value.
pub fn lossy_path<S: serde::Serializer>(p: &Path, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&p.to_string_lossy())
}

pub fn lossy_paths<S: serde::Serializer>(v: &[PathBuf], s: S) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeSeq;
    let mut seq = s.serialize_seq(Some(v.len()))?;
    for p in v {
        seq.serialize_element(&*p.to_string_lossy())?;
    }
    seq.end()
}

/// `~` for the home folder (and `~/rest` below it), so no real home path is shown or sent anywhere.
pub fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rel) if rel.as_os_str().is_empty() => "~".to_string(),
        Ok(rel) => format!("~/{}", rel.to_string_lossy()),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

pub const NO_HOME: &str = "Lunaris needs your home folder, but the HOME setting is missing or is not a full path, so it cannot start.";

/// The home folder from the HOME variable: absolute, not empty, not `/`.
pub fn home_from(var: Option<std::ffi::OsString>) -> Result<PathBuf, String> {
    match var {
        Some(v) if !v.is_empty() && Path::new(&v).is_absolute() && Path::new(&v) != Path::new("/") => Ok(PathBuf::from(v)),
        _ => Err(NO_HOME.to_string()),
    }
}

/// The running program's own path. After an update replaced the file, the kernel reads it as "<path> (deleted)";
/// what is written down or looked for is the path itself.
pub fn own_program() -> Option<PathBuf> {
    std::env::current_exe().ok().map(|p| crate::procs::clean_exe(&p))
}

#[derive(Clone, Debug)]
pub struct Paths {
    pub home: PathBuf,
    pub config_dir: PathBuf,
    pub state_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub autostart_dir: PathBuf,
    /// Where unit files of background services lie that are not the owner's own (systemd.unit(5)).
    pub system_units: Vec<PathBuf>,
}

impl Paths {
    /// Real locations, honouring the XDG variables. `main` has already refused
    /// to start without a usable HOME (`try_from_env`).
    pub fn from_env() -> Paths {
        Paths::try_from_env().unwrap_or_else(|_| Paths::under(Path::new("/nonexistent-home")))
    }

    /// Like `from_env`, but a missing, empty or relative HOME is an error with
    /// a plain message: `/` is never treated as the home folder.
    pub fn try_from_env() -> Result<Paths, String> {
        let home = home_from(std::env::var_os("HOME"))?;
        let xdg = |var: &str, fallback: &str| -> PathBuf {
            match std::env::var_os(var) {
                Some(v) if !v.is_empty() && Path::new(&v).is_absolute() => PathBuf::from(v),
                _ => home.join(fallback),
            }
        };
        let config_base = xdg("XDG_CONFIG_HOME", ".config");
        Ok(Paths {
            config_dir: config_base.join("lunaris"),
            state_dir: xdg("XDG_STATE_HOME", ".local/state").join("lunaris"),
            cache_dir: xdg("XDG_CACHE_HOME", ".cache").join("lunaris"),
            autostart_dir: config_base.join("autostart"),
            system_units: ["/etc", "/run", "/usr/local/share", "/usr/share", "/usr/local/lib", "/usr/lib"].iter().map(|d| Path::new(d).join("systemd/user")).collect(),
            home,
        })
    }

    /// Everything under `root`, laid out like a home folder (for tests).
    pub fn under(root: &Path) -> Paths {
        Paths {
            home: root.to_path_buf(),
            config_dir: root.join(".config/lunaris"),
            state_dir: root.join(".local/state/lunaris"),
            cache_dir: root.join(".cache/lunaris"),
            autostart_dir: root.join(".config/autostart"),
            system_units: vec![root.join("usr/lib/systemd/user")],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_must_be_a_full_path_and_never_the_root() {
        let v = |s: &str| Some(std::ffi::OsString::from(s));
        assert_eq!(home_from(v("/home/demo")).unwrap(), PathBuf::from("/home/demo"));
        for bad in [None, v(""), v("relative/home"), v("~"), v("/")] {
            assert_eq!(home_from(bad.clone()), Err(NO_HOME.to_string()), "{bad:?}");
        }
    }

    #[test]
    fn a_non_utf8_path_serialises_lossily_instead_of_failing() {
        use std::os::unix::ffi::OsStrExt;
        #[derive(serde::Serialize)]
        struct T {
            #[serde(serialize_with = "lossy_path")]
            one: PathBuf,
            #[serde(serialize_with = "lossy_paths")]
            many: Vec<PathBuf>,
        }
        let bad = PathBuf::from(std::ffi::OsStr::from_bytes(b"/mnt/d\xffisk"));
        let j = serde_json::to_string(&T { one: bad.clone(), many: vec![bad, PathBuf::from("/ok")] }).unwrap();
        assert_eq!(j, "{\"one\":\"/mnt/d\u{fffd}isk\",\"many\":[\"/mnt/d\u{fffd}isk\",\"/ok\"]}");
    }

    #[test]
    fn under_is_inside_root() {
        let p = Paths::under(Path::new("/tmp/x"));
        assert_eq!(p.config_dir, Path::new("/tmp/x/.config/lunaris"));
        assert!(p.state_dir.starts_with("/tmp/x"));
        assert!(p.autostart_dir.starts_with("/tmp/x"));
    }
}
