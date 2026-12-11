//! The program-launch lines of the Hyprland config, read-only. Nothing in the
//! file is ever executed, expanded or written; the lines are only text.

use serde::Serialize;
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const NAME_MAX: usize = 60;
const MAX_INCLUDES: usize = 20;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HyprLine {
    pub line_no: u32,
    pub name: String,
    /// The line as written in the file (trimmed).
    pub text: String,
    /// Commented out in the config.
    pub off: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct HyprRead {
    pub lines: Vec<HyprLine>,
    /// Other files the config pulls in (their names as written); they are not read.
    pub includes: Vec<String>,
}

/// The main config file: the Lua one when there is one, else the older format.
pub fn find_config(config_base: &Path) -> Option<PathBuf> {
    ["hypr/hyprland.lua", "hypr/hyprland.conf"].iter().map(|r| config_base.join(r)).find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file()))
}

pub fn read_hypr(config_file: &Path) -> Result<Vec<HyprLine>, String> {
    read_hypr_full(config_file).map(|r| r.lines)
}

/// Reads through a symlink (the file may live in another project) but never writes.
pub fn read_hypr_full(config_file: &Path) -> Result<HyprRead, String> {
    let text = read_config_text(config_file)?;
    let lua = config_file.extension().is_some_and(|e| e == "lua");
    Ok(if lua { parse_lua(&text) } else { parse_conf(&text) })
}

/// The config file's text with the same care (a regular file, at most 2 MB), for the read-only
/// checks that need more than the launch lines (the mini window's rules). Never writes.
pub fn read_config_text(config_file: &Path) -> Result<String, String> {
    let md = std::fs::metadata(config_file).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "The Hyprland config file was not found.".to_string(),
        _ => "The Hyprland config file could not be read.".to_string(),
    })?;
    if !md.is_file() {
        return Err("The Hyprland config is not a regular file, so Lunaris did not read it.".into());
    }
    if md.len() > MAX_BYTES {
        return Err("The Hyprland config is larger than 2 MB, so Lunaris did not read it.".into());
    }
    let bytes = std::fs::read(config_file).map_err(|_| "The Hyprland config file could not be read.".to_string())?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The other files a config's text pulls in (not read).
pub fn includes_of(text: &str, lua: bool) -> Vec<String> {
    if lua { parse_lua(text).includes } else { parse_conf(text).includes }
}

fn push_include(inc: &mut Vec<String>, name: String) {
    if !name.is_empty() && !inc.contains(&name) && inc.len() < MAX_INCLUDES {
        inc.push(name);
    }
}

/// The first quoted string right after `open`, as written between the quotes.
fn quoted_arg(rest: &str) -> Option<(String, &str)> {
    let rest = rest.trim_start();
    let q = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let mut out = String::new();
    let mut chars = rest[1..].char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some((_, 'n')) => out.push('\n'),
                Some((_, 't')) => out.push('\t'),
                Some((_, e)) => out.push(e),
                None => return None,
            },
            c if c == q => return Some((out, &rest[1 + i + 1..])),
            c => out.push(c),
        }
    }
    None
}

/// The part of a Lua line before a `--` comment that starts outside any string.
fn code_part(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut esc = false;
    let b: Vec<(usize, char)> = line.char_indices().collect();
    for (k, &(i, c)) in b.iter().enumerate() {
        if let Some(q) = quote {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == q {
                quote = None;
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        } else if c == '-' && b.get(k + 1).is_some_and(|&(_, n)| n == '-') {
            return &line[..i];
        }
    }
    line
}

/// Where the call that began with depth 1 closes: the byte index of its `)`.
fn closing_paren(s: &str) -> Option<usize> {
    let mut depth = 1i32;
    let mut quote: Option<char> = None;
    let mut esc = false;
    for (i, c) in s.char_indices() {
        if let Some(q) = quote {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

const MAX_JOIN_LINES: usize = 20;
const MAX_JOIN_BYTES: usize = 4096;

fn parse_lua(text: &str) -> HyprRead {
    let mut out = HyprRead::default();
    let lines: Vec<&str> = text.lines().collect();
    let mut in_block = false;
    for (i, raw) in lines.iter().enumerate() {
        let line_no = (i + 1) as u32;
        let t = raw.trim();
        let was_in_block = in_block;
        if in_block {
            if t.contains("]]") {
                in_block = false;
            }
        } else if t.starts_with("--[[") && !t.contains("]]") {
            in_block = true;
        }
        let off = was_in_block || t.starts_with("--");
        // A live line only counts what comes before an inline `--` comment.
        let code = if off { t.trim_start_matches('-').trim_start_matches('[').trim() } else { code_part(t).trim_end() };
        for call in ["require", "dofile"] {
            if let Some(p) = code.find(&format!("{call}(")).or_else(|| code.find(&format!("{call} \""))) {
                if !off {
                    let after = code[p + call.len()..].trim_start_matches(['(', ' ']);
                    if let Some((name, _)) = quoted_arg(after) {
                        push_include(&mut out.includes, name);
                    }
                }
            }
        }
        let mut from = 0;
        while let Some(p) = code[from..].find("hl.exec_cmd(") {
            let start = from + p + "hl.exec_cmd(".len();
            let mut after = code[start..].to_string();
            let mut shown = t.to_string();
            let mut next_from = start;
            // The call goes on over more lines: join them up to its closing parenthesis.
            if !off && closing_paren(&after).is_none() {
                let mut used = 0;
                while used < MAX_JOIN_LINES && after.len() < MAX_JOIN_BYTES {
                    let Some(more) = lines.get(i + 1 + used) else { break };
                    let part = code_part(more.trim()).trim();
                    used += 1;
                    after.push(' ');
                    after.push_str(part);
                    shown.push(' ');
                    shown.push_str(part);
                    if closing_paren(&after).is_some() {
                        break;
                    }
                }
                if closing_paren(&after).is_some() {
                    next_from = code.len();
                } else {
                    // An unclosed call ends at its own line: what follows is parsed on its own,
                    // so a later call is never shown twice (once inside this one).
                    after = code[start..].to_string();
                    shown = t.to_string();
                }
            }
            let name = match quoted_arg(&after) {
                Some((cmd, rest)) if rest.trim_start().starts_with(')') || rest.trim_start().starts_with(',') => {
                    if next_from != code.len() {
                        next_from = code.len() - rest.len();
                    }
                    name_of(&cmd).unwrap_or_else(|| cap(t))
                }
                _ => {
                    if next_from != code.len() {
                        next_from = start;
                    }
                    cap(t)
                }
            };
            let text: String = shown.chars().take(MAX_JOIN_BYTES).collect();
            out.lines.push(HyprLine { line_no, name, text, off });
            from = next_from;
        }
    }
    out
}

fn parse_conf(text: &str) -> HyprRead {
    let mut out = HyprRead::default();
    for (i, raw) in text.lines().enumerate() {
        let t = raw.trim();
        let off = t.starts_with('#');
        let code = t.trim_start_matches('#').trim_start();
        let Some((key, value)) = code.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        if key == "exec-once" && !value.is_empty() {
            out.lines.push(HyprLine { line_no: (i + 1) as u32, name: name_of(value).unwrap_or_else(|| cap(t)), text: t.to_string(), off });
        } else if key == "source" && !off && !value.is_empty() {
            push_include(&mut out.includes, value.to_string());
        }
    }
    out
}

fn cap(s: &str) -> String {
    s.trim().chars().take(NAME_MAX).collect()
}

// ---- naming ----

/// Splits shell-looking text into statements (on unquoted `;`, `&&`, `||`, `|`)
/// of words, honouring quotes. Nothing is expanded or run.
fn statements(s: &str) -> Vec<Vec<String>> {
    let mut stmts = vec![];
    let mut words: Vec<String> = vec![];
    let mut cur = String::new();
    let mut has = false;
    let mut quote: Option<char> = None;
    let mut it = s.chars().peekable();
    let end_word = |cur: &mut String, has: &mut bool, words: &mut Vec<String>| {
        if *has {
            words.push(std::mem::take(cur));
            *has = false;
        }
    };
    while let Some(c) = it.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => {
                if let Some(n) = it.next() {
                    cur.push(n);
                }
            }
            (Some(_), c) => cur.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                has = true;
            }
            (None, '\\') => {
                if let Some(n) = it.next() {
                    cur.push(n);
                    has = true;
                }
            }
            (None, ';' | '&' | '|') => {
                end_word(&mut cur, &mut has, &mut words);
                if matches!(c, '&' | '|') && it.peek() == Some(&c) {
                    it.next();
                }
                if !words.is_empty() {
                    stmts.push(std::mem::take(&mut words));
                }
            }
            (None, c) if c.is_whitespace() => end_word(&mut cur, &mut has, &mut words),
            (None, c) => {
                cur.push(c);
                has = true;
            }
        }
    }
    end_word(&mut cur, &mut has, &mut words);
    if !words.is_empty() {
        stmts.push(words);
    }
    stmts
}

/// The program's own name for a launch command, or None when nothing sensible comes out.
pub fn name_of(cmd: &str) -> Option<String> {
    name_in(cmd, 0)
}

fn name_in(cmd: &str, depth: u8) -> Option<String> {
    if depth > 3 {
        return None;
    }
    'stmt: for words in statements(cmd) {
        let mut w = words.as_slice();
        // Wrappers and set-up words in front of the program.
        loop {
            match w.first().map(String::as_str) {
                Some("env" | "exec" | "nohup" | "setsid" | "command") => w = &w[1..],
                Some(x) if x.contains('=') && !x.starts_with('/') && !x.starts_with('$') && x.split('=').next().is_some_and(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) => w = &w[1..],
                Some(x) if x.starts_with('-') && w.len() > 1 && words.first().is_some_and(|f| f == "env") => w = &w[1..],
                _ => break,
            }
        }
        let Some(prog) = w.first() else { continue };
        if matches!(prog.as_str(), "sleep" | "pkill" | "killall" | "[" | "[[" | "test" | "true" | "wait" | "export" | "cd") {
            continue;
        }
        let base = prog.rsplit('/').next().unwrap_or(prog);
        if matches!(base, "bash" | "sh" | "zsh" | "dash") {
            if let Some(p) = w.iter().position(|x| x == "-c" || x == "-lc" || x == "-ic") {
                if let Some(inner) = w.get(p + 1) {
                    if let Some(n) = name_in(inner, depth + 1) {
                        return Some(n);
                    }
                    continue 'stmt;
                }
            }
        }
        if base.is_empty() || base.chars().any(|c| matches!(c, '$' | '`' | '(' | ')' | '{' | '}' | '<' | '>')) {
            continue;
        }
        return Some(base.chars().take(NAME_MAX).collect());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(n: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/startup").join(n)
    }

    #[test]
    fn naming_table() {
        let cases: &[(&str, Option<&str>)] = &[
            ("example-shell -c demo -n", Some("example-shell")),
            ("example-bar --flag value", Some("example-bar")),
            ("env FOO=bar example-shell -c demo", Some("example-shell")),
            ("FOO=1 BAR=2 example-shell", Some("example-shell")),
            ("exec example-shell", Some("example-shell")),
            ("sleep 2; example-daemon --quiet", Some("example-daemon")),
            ("sleep 2 && example-daemon", Some("example-daemon")),
            ("bash -c 'sleep 2; exec example-daemon --quiet'", Some("example-daemon")),
            ("sh -c '[ -x \"$HOME/bin/example-tool\" ] && exec \"$HOME/bin/example-tool\"'", Some("example-tool")),
            ("pkill example-dup; example-dup --fresh", Some("example-dup")),
            ("/usr/lib/example/helper-agent --x", Some("helper-agent")),
            ("bash -c \"bash -c 'example-deep'\"", Some("example-deep")),
            ("sleep 5", None),
            ("", None),
            ("$(whoami)", None),
            ("bash -c 'sleep 1'", None),
        ];
        for (cmd, want) in cases {
            assert_eq!(name_of(cmd).as_deref(), *want, "{cmd}");
        }
    }

    #[test]
    fn lua_fixture_lines_in_file_order() {
        let r = read_hypr_full(&fixture("hyprland.lua")).unwrap();
        let got: Vec<(u32, &str, bool)> = r.lines.iter().map(|l| (l.line_no, l.name.as_str(), l.off)).collect();
        assert_eq!(
            got,
            vec![
                (5, "example-bar", false),
                (8, "example-shell", false),
                (9, "example-daemon", false),
                (10, "example-tool", false),
                (11, "example-old-thing", true),
                (12, "example-dup", false),
                (13, "hl.exec_cmd(build_command(\"x\"))", false),
                (14, "example-single", false),
                (18, "example-in-block", true),
                (20, "example-last", false),
            ]
        );
        assert_eq!(r.lines[0].text, "hl.exec_cmd(\"example-bar --flag value\")");
        assert_eq!(r.includes, vec!["example.keys", "example.rules"]);
    }

    #[test]
    fn old_format_fixture() {
        let r = read_hypr_full(&fixture("hyprland.conf")).unwrap();
        let got: Vec<(u32, &str, bool)> = r.lines.iter().map(|l| (l.line_no, l.name.as_str(), l.off)).collect();
        assert_eq!(got, vec![(3, "example-bar", false), (4, "example-shell", false), (5, "example-off", true)]);
        assert_eq!(r.includes, vec!["~/.config/hypr/extra.conf"]);
    }

    #[test]
    fn a_config_without_launches_is_an_empty_list() {
        assert_eq!(read_hypr(&fixture("hyprland-nothing.lua")).unwrap(), vec![]);
    }

    #[test]
    fn two_calls_on_one_line_and_odd_arguments() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("hyprland.lua");
        let mut bytes = b"hl.exec_cmd(\"a-one\"); hl.exec_cmd(\"a-two\")\nhl.exec_cmd(\"unterminated\nhl.exec_cmd(\"example-esc \\\"a b\\\"\")\n\xff\xfe ".to_vec();
        bytes.extend_from_slice(b"hl.exec_cmd(\"bad-utf\")\n");
        std::fs::write(&f, bytes).unwrap();
        let r = read_hypr(&f).unwrap();
        let names: Vec<&str> = r.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, vec!["a-one", "a-two", "hl.exec_cmd(\"unterminated", "example-esc", "bad-utf"]);
        assert_eq!((r[0].line_no, r[1].line_no), (1, 1));
    }

    #[test]
    fn a_call_in_an_inline_comment_is_ignored() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("hyprland.lua");
        std::fs::write(&f, "local x = 1 -- hl.exec_cmd(\"in-comment\")\nhl.exec_cmd(\"real -- not-a-comment\") -- hl.exec_cmd(\"also-comment\")\n-- hl.exec_cmd(\"whole-line-off\")\n").unwrap();
        let r = read_hypr(&f).unwrap();
        let got: Vec<(u32, &str, bool)> = r.iter().map(|l| (l.line_no, l.name.as_str(), l.off)).collect();
        assert_eq!(got, vec![(2, "real", false), (3, "whole-line-off", true)]);
    }

    #[test]
    fn a_multi_line_call_is_joined_and_numbered_by_its_first_line() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("hyprland.lua");
        std::fs::write(&f, "local a = 1\nhl.exec_cmd(\n    \"example-multi --flag\" -- note\n)\nhl.exec_cmd(\"after\")\n").unwrap();
        let r = read_hypr(&f).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].line_no, r[0].name.as_str(), r[0].off), (2, "example-multi", false));
        assert_eq!(r[0].text, "hl.exec_cmd( \"example-multi --flag\" )");
        assert_eq!((r[1].line_no, r[1].name.as_str()), (5, "after"));
    }

    #[test]
    fn a_call_that_never_closes_is_capped_and_still_listed() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("hyprland.lua");
        let mut body = String::from("hl.exec_cmd(\n");
        for _ in 0..200 {
            body.push_str(&format!("{}\n", "x".repeat(100)));
        }
        std::fs::write(&f, body).unwrap();
        let r = read_hypr(&f).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].line_no, 1);
        assert!(r[0].text.len() <= 4096 + 4 && r[0].name.chars().count() <= 60);
    }

    #[test]
    fn an_unclosed_call_ends_at_its_line_and_a_later_call_is_listed_once() {
        let r = parse_lua("hl.exec_cmd(\nhl.exec_cmd(\"later-one\")\nhl.exec_cmd(\"last-one\")\n");
        let got: Vec<(u32, &str)> = r.lines.iter().map(|l| (l.line_no, l.name.as_str())).collect();
        assert_eq!(got.len(), 3, "{got:?}");
        assert_eq!(r.lines[0].text, "hl.exec_cmd(");
        assert_eq!(&got[1..], &[(2, "later-one"), (3, "last-one")]);
        assert_eq!(r.lines.iter().filter(|l| l.text.contains("later-one")).count(), 1);
        // Two openers on one line, the first never closed: both are found once.
        let r2 = parse_lua("hl.exec_cmd(\"a-one\" hl.exec_cmd(\"b-two\")\n");
        assert_eq!(r2.lines.len(), 2, "{:?}", r2.lines);
    }

    #[test]
    fn a_very_long_unnameable_line_is_cut() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("hyprland.lua");
        std::fs::write(&f, format!("hl.exec_cmd(f({}))\n", "x".repeat(200))).unwrap();
        assert_eq!(read_hypr(&f).unwrap()[0].name.chars().count(), 60);
    }

    #[test]
    fn missing_huge_and_non_file_configs_say_so() {
        let d = tempfile::tempdir().unwrap();
        assert!(read_hypr(&d.path().join("none.lua")).unwrap_err().contains("not found"));
        assert!(read_hypr(d.path()).unwrap_err().contains("not a regular file"));
        let big = d.path().join("big.lua");
        std::fs::write(&big, vec![b'-'; 2 * 1024 * 1024 + 1]).unwrap();
        assert!(read_hypr(&big).unwrap_err().contains("larger than 2 MB"));
    }

    #[test]
    fn a_symlinked_config_is_read_through_and_left_alone() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("elsewhere.lua");
        std::fs::write(&real, "hl.exec_cmd(\"example-bar\")\n").unwrap();
        let hypr = d.path().join("hypr");
        std::fs::create_dir(&hypr).unwrap();
        std::os::unix::fs::symlink(&real, hypr.join("hyprland.lua")).unwrap();
        let found = find_config(d.path()).unwrap();
        assert_eq!(read_hypr(&found).unwrap()[0].name, "example-bar");
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "hl.exec_cmd(\"example-bar\")\n");
        assert!(std::fs::symlink_metadata(&found).unwrap().file_type().is_symlink());
    }

    #[test]
    fn the_lua_config_wins_over_the_old_one() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("hypr")).unwrap();
        assert_eq!(find_config(d.path()), None);
        std::fs::write(d.path().join("hypr/hyprland.conf"), "").unwrap();
        assert!(find_config(d.path()).unwrap().ends_with("hyprland.conf"));
        std::fs::write(d.path().join("hypr/hyprland.lua"), "").unwrap();
        assert!(find_config(d.path()).unwrap().ends_with("hyprland.lua"));
    }
}
