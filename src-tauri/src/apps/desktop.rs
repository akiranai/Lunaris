//! Launcher entries (`.desktop` files): name, the program they start, and
//! whether they are hidden. Odd files (no name, not UTF-8, program missing) are
//! read as far as they make sense and never stop the list.

use std::path::{Path, PathBuf};

/// A launcher file bigger than this is not read.
const MAX_FILE: u64 = 256 * 1024;
/// More files than this in one folder tree are ignored.
const MAX_FILES: usize = 5000;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub file: PathBuf,
    /// The file name without `.desktop` (the id the shell's usage record uses).
    pub id: String,
    pub name: String,
    /// The program the entry starts, as a full path; None when the line is missing or names nothing real.
    pub program: Option<PathBuf>,
    /// The id of the Steam game the entry starts (`steam steam://rungameid/<id>`).
    pub steam_game: Option<String>,
    /// The script or app folder an entry starts with a program that only runs others (`python /opt/x/app.py`).
    pub runs: Option<PathBuf>,
    /// The entry says it is a game.
    pub is_game: bool,
}

/// Programs that only host other programs: an entry that starts one of these
/// says nothing about which app is running.
const HOSTS: &[&str] = &[
    "kitty", "foot", "alacritty", "xterm", "konsole", "wezterm", "wezterm-gui", "gnome-terminal", "xdg-open", "gio", "gtk-launch", "flatpak", "wine", "steam", "python", "python3", "java",
    "node", "electron", "env", "sh", "bash", "zsh", "dash",
];

/// Splits an `Exec=` value into words: double quotes group, a backslash escapes.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut cur, mut quoted, mut any) = (String::new(), false, false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                    any = true;
                }
            }
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

/// A field code such as `%U`, `%f`, `%k` (but not `%%`).
fn is_field_code(w: &str) -> bool {
    w.len() == 2 && w.starts_with('%') && w.as_bytes()[1] != b'%'
}

fn is_assignment(w: &str) -> bool {
    w.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// The real program of an `Exec=` line, with wrappers (`env`, `sh -c "…"`) and
/// field codes dropped. A bare name is looked for in `path_dirs`.
pub fn program_of(exec: &str, path_dirs: &[PathBuf]) -> Option<PathBuf> {
    program_words(words(exec), path_dirs, 0)
}

fn program_words(mut w: Vec<String>, path_dirs: &[PathBuf], depth: usize) -> Option<PathBuf> {
    w.retain(|x| !is_field_code(x));
    let mut i = 0;
    loop {
        let first = w.get(i)?;
        let base = Path::new(first).file_name()?.to_str()?;
        if base == "env" {
            i += 1;
            while w.get(i).is_some_and(|x| x.starts_with('-') || is_assignment(x)) {
                i += 1;
            }
        } else if matches!(base, "sh" | "bash" | "zsh" | "dash") {
            // `sh -c "program args"`: look inside the string, once or twice, no deeper.
            let flag = w.get(i + 1)?;
            if flag != "-c" || depth >= 2 {
                return None;
            }
            return program_words(words(w.get(i + 2)?), path_dirs, depth + 1);
        } else if is_assignment(first) {
            i += 1;
        } else {
            break;
        }
    }
    let name = w.get(i)?;
    if name.contains("://") {
        return None;
    }
    let p = Path::new(name);
    if p.is_absolute() {
        return Some(p.to_path_buf());
    }
    if name.contains('/') {
        return None;
    }
    path_dirs.iter().map(|d| d.join(name)).find(|c| c.exists())
}

/// True for programs that only host others (terminals, openers, interpreters).
pub fn is_host(program: &Path) -> bool {
    program.file_name().and_then(|n| n.to_str()).is_some_and(|n| HOSTS.contains(&n) || n.starts_with("python"))
}

/// The first full path after a program that only runs others; none for terminals, whose arguments are commands.
fn hosted(exec: &str) -> Option<PathBuf> {
    let w = words(exec);
    let at = w.iter().position(|x| !is_assignment(x) && Path::new(x).file_name().is_some_and(|n| n != "env"))?;
    let host = Path::new(&w[at]).file_name()?.to_str()?;
    let runs_files = host.starts_with("python") || host.starts_with("electron") || matches!(host, "java" | "node" | "sh" | "bash");
    if !runs_files || w[at + 1..].iter().any(|x| x == "-c") {
        return None;
    }
    w[at + 1..].iter().find(|x| x.starts_with('/')).map(PathBuf::from)
}

fn steam_game(exec: &str) -> Option<String> {
    let at = exec.find("steam://rungameid/")? + "steam://rungameid/".len();
    let id: String = exec[at..].chars().take_while(char::is_ascii_digit).collect();
    (!id.is_empty()).then_some(id)
}

/// One launcher file. None when it is hidden, is not an application, or cannot be read at all.
pub fn parse(file: &Path, bytes: &[u8], path_dirs: &[PathBuf]) -> Option<Entry> {
    let text = String::from_utf8_lossy(bytes);
    let (mut in_main, mut name, mut exec, mut kind, mut is_game) = (false, None::<String>, None::<String>, None::<String>, false);
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        match k.trim() {
            "Name" if name.is_none() => name = Some(v.trim().to_string()),
            "Exec" if exec.is_none() => exec = Some(v.trim().to_string()),
            "Type" => kind = Some(v.trim().to_string()),
            "Categories" => is_game = v.split(';').any(|c| c.trim() == "Game"),
            "Hidden" | "NoDisplay" if v.trim().eq_ignore_ascii_case("true") => return None,
            _ => {}
        }
    }
    if kind.as_deref().is_some_and(|k| k != "Application") {
        return None;
    }
    let id = file.file_stem()?.to_string_lossy().into_owned();
    let name = name.map(|n| n.replace(char::is_control, "")).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| id.clone());
    let exec = exec.unwrap_or_default();
    let game = steam_game(&exec);
    let program = if game.is_some() { None } else { program_of(&exec, path_dirs).filter(|p| !is_host(p)) };
    let runs = if game.is_none() && program.is_none() { hosted(&exec) } else { None };
    Some(Entry { file: file.to_path_buf(), id, name, program, steam_game: game, runs, is_game })
}

/// Every launcher entry under `dir` (up to three folders deep), sorted by file name. A missing folder gives none.
pub fn read_dir(dir: &Path, path_dirs: &[PathBuf]) -> Vec<Entry> {
    let mut files = Vec::new();
    collect(dir, 0, &mut files);
    files.sort();
    files
        .into_iter()
        .filter_map(|f| {
            let meta = std::fs::metadata(&f).ok()?;
            if !meta.is_file() || meta.len() > MAX_FILE {
                return None;
            }
            parse(&f, &std::fs::read(&f).ok()?, path_dirs)
        })
        .collect()
}

fn collect(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if out.len() >= MAX_FILES {
            return;
        }
        let p = e.path();
        if p.extension().is_some_and(|x| x == "desktop") {
            out.push(p);
        } else if depth < 2 && e.file_type().is_ok_and(|t| t.is_dir()) {
            collect(&p, depth + 1, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/apps").join(name)
    }

    #[test]
    fn programs_without_their_wrappers() {
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(bin.join("example-tool"), "").unwrap();
        let dirs = vec![bin.clone()];
        let tool = Some(bin.join("example-tool"));
        assert_eq!(program_of("example-tool %U", &dirs), tool);
        assert_eq!(program_of("env FOO=1 BAR=2 example-tool --x %F", &dirs), tool);
        assert_eq!(program_of("/usr/bin/env -i FOO=1 /opt/ex/run %u", &dirs), Some("/opt/ex/run".into()));
        assert_eq!(program_of(r#"sh -c "example-tool --flag %U""#, &dirs), tool);
        assert_eq!(program_of(r#"bash -c 'x' "#, &dirs), None, "a quote the tokenizer does not group is not guessed at");
        assert_eq!(program_of(r#"/bin/sh -c "env A=1 /opt/ex/run""#, &dirs), Some("/opt/ex/run".into()));
        assert_eq!(program_of(r#""/opt/My App/run" %f"#, &dirs), Some("/opt/My App/run".into()));
        assert_eq!(program_of("FOO=1 /opt/ex/run", &dirs), Some("/opt/ex/run".into()));
        assert_eq!(program_of("missing-tool %U", &dirs), None);
        assert_eq!(program_of("", &dirs), None);
        assert_eq!(program_of("%U", &dirs), None);
        assert_eq!(program_of("sh script.sh", &dirs), None);
        assert_eq!(program_of("./relative/run", &dirs), None);
        assert_eq!(program_of("xdg-open https://example.org", &dirs), None);
        assert_eq!(program_of("/opt/ex/run 100%% sure", &dirs), Some("/opt/ex/run".into()));
    }

    #[test]
    fn nested_wrappers_stop_at_a_depth() {
        let w = r#"sh -c "sh -c \"sh -c \\\"/opt/x\\\"\"""#;
        assert_eq!(program_of(w, &[]), None);
    }

    #[test]
    fn what_a_host_runs_is_kept_apart_from_the_program() {
        let runs = |exec: &str| parse(Path::new("/x/a.desktop"), format!("[Desktop Entry]\nName=A\nExec={exec}\n").as_bytes(), &[]).unwrap().runs;
        assert_eq!(runs("python3 -u /opt/example/app.py %U"), Some("/opt/example/app.py".into()));
        assert_eq!(runs("env A=1 /usr/bin/java -Xmx2G -jar /opt/example/tool.jar"), Some("/opt/example/tool.jar".into()));
        for none in ["kitty -e /opt/example/x", "sh -c \"/opt/example/x\"", "/opt/example/run /home/maren/x", "steam steam://rungameid/5", ""] {
            assert_eq!(runs(none), None, "{none}");
        }
    }

    #[test]
    fn hosts_do_not_stand_for_an_app() {
        let e = parse(Path::new("/x/yazi.desktop"), b"[Desktop Entry]\nType=Application\nName=Yazi\nExec=kitty --class yazi -e yazi %u\n", &[]).unwrap();
        assert_eq!(e.program, None);
        let e = parse(Path::new("/x/g.desktop"), b"[Desktop Entry]\nName=Game\nExec=steam steam://rungameid/730\n", &[]).unwrap();
        assert_eq!((e.program, e.steam_game.as_deref()), (None, Some("730")));
        assert!(is_host(Path::new("/usr/bin/python3.12")));
    }

    #[test]
    fn parses_one_entry() {
        let e = parse(
            Path::new("/usr/share/applications/example-editor.desktop"),
            b"[Desktop Entry]\nType=Application\nName[de]=Beispiel\nName=Example Editor\nExec=/usr/bin/example-editor %F\n[Desktop Action new]\nName=New window\nExec=/usr/bin/other\n",
            &[],
        )
        .unwrap();
        assert_eq!((e.id.as_str(), e.name.as_str()), ("example-editor", "Example Editor"));
        assert_eq!(e.program, Some("/usr/bin/example-editor".into()));
        assert!(!e.is_game);
        let g = parse(Path::new("/x/chess.desktop"), b"[Desktop Entry]\nName=Chess\nExec=/usr/bin/chess\nCategories=GTK;Game;BoardGame;\n", &[]).unwrap();
        assert!(g.is_game);
    }

    #[test]
    fn hidden_and_not_applications_are_skipped() {
        let p = Path::new("/x/a.desktop");
        assert!(parse(p, b"[Desktop Entry]\nName=A\nNoDisplay=true\nExec=a\n", &[]).is_none());
        assert!(parse(p, b"[Desktop Entry]\nName=A\nHidden=true\nExec=a\n", &[]).is_none());
        assert!(parse(p, b"[Desktop Entry]\nName=A\nType=Link\nURL=x\n", &[]).is_none());
        assert!(parse(p, b"[Desktop Entry]\nName=A\nNoDisplay=false\nExec=/usr/bin/a\n", &[]).is_some());
    }

    #[test]
    fn odd_files_do_not_stop_the_list() {
        let es = read_dir(&fixture("user-applications"), &[]);
        let names: Vec<&str> = es.iter().map(|e| e.name.as_str()).collect();
        // no name: the file name stands in; non-UTF-8 bytes are replaced; the hidden one is gone
        assert!(names.contains(&"no-name-entry"), "{names:?}");
        assert!(names.iter().any(|n| n.starts_with("Odd Bytes")), "{names:?}");
        assert!(!names.contains(&"Hidden Thing"));
        let missing = es.iter().find(|e| e.name == "Program Gone").unwrap();
        assert_eq!(missing.program, Some("/nonexistent/example-gone".into()), "the path is kept even when the program is gone");
    }

    #[test]
    fn a_missing_folder_gives_nothing() {
        assert!(read_dir(Path::new("/nonexistent-folder-for-test"), &[]).is_empty());
    }

    #[test]
    fn a_huge_launcher_file_is_not_read() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("big.desktop"), vec![b'#'; 300 * 1024]).unwrap();
        std::fs::write(d.path().join("ok.desktop"), "[Desktop Entry]\nName=Ok\nExec=/usr/bin/ok\n").unwrap();
        let es = read_dir(d.path(), &[]);
        assert_eq!(es.len(), 1);
    }
}
