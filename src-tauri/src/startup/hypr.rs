//! The program-launch lines of the Hyprland config, read-only. Nothing in the
//! file is ever executed, expanded or written; the lines are only text.

use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const NAME_MAX: usize = 60;
const MAX_INCLUDES: usize = 20;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HyprLine {
    pub line_no: u32,
    pub name: String,
    /// What it does, in a few words, when that is known or when another line starts the same program. Never holds the
    /// value of an option: those can be private.
    pub what: Option<String>,
    /// The line as written in the file (trimmed, without a comment).
    pub text: String,
}

/// The name of a launch the config puts together itself, or that no program can be read from.
pub const UNNAMED: &str = "A command Lunaris cannot name";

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

/// The lines of a Lua text without their comments: `-- …`, and `--[[ … ]]` of any level (`--[=[ … ]=]`), over lines too.
fn lua_code(text: &str) -> Vec<String> {
    // What closes a long bracket (`[[`, `[=[`, …) at the start of `s`.
    let closes = |s: &str| {
        let r = s.strip_prefix('[')?;
        let level = r.len() - r.trim_start_matches('=').len();
        r[level..].starts_with('[').then(|| format!("]{}]", "=".repeat(level)))
    };
    let mut block: Option<String> = None;
    let clean = |line: &str| {
        let (mut code, mut rest) = (String::new(), line);
        loop {
            if let Some(end) = &block {
                let Some(at) = rest.find(end.as_str()) else { break };
                rest = &rest[at + end.len()..];
                block = None;
            }
            let own = code_part(rest);
            code.push_str(own);
            if own.len() == rest.len() {
                break;
            }
            // A comment: the rest of the line, or up to the end of its block.
            rest = &rest[own.len() + 2..];
            block = closes(rest);
            if block.is_none() {
                break;
            }
            code.push(' ');
        }
        code.trim().to_string()
    };
    text.lines().map(clean).collect()
}

/// Names the config gives to texts (`local terminal = "…"`); None when it is set more than once, or not to a text.
type Names = HashMap<String, Option<String>>;

/// A text put together from quoted parts and names (`terminal .. " -e x"`), and what follows it. A name that is not known
/// stays, as `$name`.
fn lua_text<'a>(mut s: &'a str, names: &Names) -> Option<(String, &'a str)> {
    let mut out = String::new();
    while out.len() <= MAX_JOIN_BYTES {
        s = s.trim_start();
        if let Some((t, rest)) = quoted_arg(s) {
            out.push_str(&t);
            s = rest;
        } else {
            let end = s.find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.').unwrap_or(s.len());
            let name = s[..end].trim_end_matches('.');
            match names.get(name) {
                _ if name.is_empty() => return None,
                _ if name.starts_with(|c: char| c.is_ascii_digit()) => out.push_str(name),
                Some(Some(t)) => out.push_str(t),
                _ => out.push_str(&format!("${name}")),
            }
            s = &s[name.len()..];
        }
        s = s.trim_start();
        let Some(more) = s.strip_prefix("..") else { return Some((out, s)) };
        s = more;
    }
    None
}

fn lua_names(lines: &[String]) -> Names {
    let mut names = Names::new();
    for l in lines {
        let Some((name, value)) = l.strip_prefix("local ").unwrap_or(l).split_once('=') else { continue };
        let name = name.split('<').next().unwrap_or("").trim();
        if name.is_empty() || value.starts_with('=') || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let text = match lua_text(value, &names) {
            // A field of a table, not a name of its own.
            Some((_, rest)) if rest.starts_with(',') => continue,
            Some((t, "" | ";")) => Some(t),
            _ => None,
        };
        names.entry(name.to_string()).and_modify(|t| *t = t.take().filter(|t| Some(t) == text.as_ref())).or_insert(text);
    }
    names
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
    let mut found = Vec::new();
    // What is commented out does not start: left out, as a line and in a block.
    let lines = lua_code(text);
    let names = lua_names(&lines);
    for (i, code) in lines.iter().enumerate() {
        let line_no = (i + 1) as u32;
        for call in ["require", "dofile"] {
            if let Some(p) = code.find(&format!("{call}(")).or_else(|| code.find(&format!("{call} \""))) {
                let after = code[p + call.len()..].trim_start_matches(['(', ' ']);
                if let Some((name, _)) = quoted_arg(after) {
                    push_include(&mut out.includes, name);
                }
            }
        }
        let mut from = 0;
        while let Some(p) = code[from..].find("hl.exec_cmd(") {
            let start = from + p + "hl.exec_cmd(".len();
            let mut after = code[start..].to_string();
            let mut shown = code.to_string();
            let mut next_from = start;
            // The call goes on over more lines: join them up to its closing parenthesis.
            if closing_paren(&after).is_none() {
                let mut used = 0;
                while used < MAX_JOIN_LINES && after.len() < MAX_JOIN_BYTES {
                    let Some(more) = lines.get(i + 1 + used) else { break };
                    let part = more.as_str();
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
                    shown = code.to_string();
                }
            }
            let cmd = match lua_text(&after, &names) {
                Some((cmd, rest)) if rest.starts_with([')', ',']) => {
                    if next_from != code.len() {
                        next_from = code.len() - rest.len();
                    }
                    cmd
                }
                _ => {
                    if next_from != code.len() {
                        next_from = start;
                    }
                    String::new()
                }
            };
            let text: String = shown.chars().take(MAX_JOIN_BYTES).collect();
            found.push((line_no, cmd, text, false));
            from = next_from;
        }
    }
    out.lines = told(found);
    out
}

/// The part of a line of the older format before its `#` comment (`##` is one written `#`).
fn conf_code(line: &str) -> &str {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match (b[i], b.get(i + 1)) {
            (b'#', Some(b'#')) => i += 2,
            (b'#', _) => return line[..i].trim(),
            _ => i += 1,
        }
    }
    line.trim()
}

/// A text of the older format with the names set so far (`$terminal = …`) put in, the longest name first, as Hyprland does.
fn with_names(text: &str, names: &[(String, String)]) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.find('$').filter(|_| out.len() <= MAX_JOIN_BYTES) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (put, len) = names.iter().filter(|(n, _)| rest[1..].starts_with(n.as_str())).max_by_key(|(n, _)| n.len()).map_or(("$", 1), |(n, v)| (v.as_str(), n.len() + 1));
        out.push_str(put);
        rest = &rest[len..];
    }
    out + rest
}

fn parse_conf(text: &str) -> HyprRead {
    let mut out = HyprRead::default();
    let mut names: Vec<(String, String)> = Vec::new();
    let mut found = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        // A line that is commented out does not start anything: left out.
        let code = conf_code(raw);
        let Some((key, value)) = code.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        if let Some(name) = key.strip_prefix('$').filter(|n| !n.is_empty()) {
            let value = with_names(value, &names);
            names.retain(|(n, _)| n != name);
            names.push((name.to_string(), value));
        } else if ["exec-once", "execr-once", "exec", "execr"].contains(&key) && !value.is_empty() {
            found.push(((i + 1) as u32, with_names(value, &names), code.to_string(), !key.ends_with("-once")));
        } else if key == "source" && !value.is_empty() {
            push_include(&mut out.includes, value.to_string());
        }
    }
    out.lines = told(found);
    out
}

/// The launches found (line, command, the line's text, whether it runs at every reload too) with their names, and words that
/// tell alike ones apart.
fn told(found: Vec<(u32, String, String, bool)>) -> Vec<HyprLine> {
    let lines: Vec<Line> = found.iter().map(|(_, cmd, ..)| line_of(cmd)).collect();
    let named: Vec<Vec<String>> = lines.iter().map(Line::names).collect();
    let what = |i: usize, again: bool| {
        let doing = once(lines[i].programs.iter().filter_map(Started::doing));
        // Options are only told of a line with one program: else nobody knows whose they are.
        let own: Vec<String> = if named[i].len() == 1 && doing.is_empty() {
            let alike: Vec<Vec<String>> = named.iter().zip(&lines).filter(|(n, _)| **n == named[i]).map(|(_, l)| l.options()).collect();
            lines[i].options().into_iter().filter(|o| !alike.iter().all(|a| a.contains(o))).take(3).collect()
        } else {
            vec![]
        };
        let calls = crate::changes::names_text(&lines[i].calls);
        let parts = [
            (!doing.is_empty()).then(|| doing.join(" and ")),
            (!own.is_empty()).then(|| format!("with {}", own.join(" "))),
            (!calls.is_empty()).then(|| if named[i].is_empty() { format!("named {calls} in your Hyprland settings") } else { format!("also starts what is named {calls} in your Hyprland settings") }),
            again.then(|| "starts again each time the config is reloaded".to_string()),
        ];
        Some(parts.into_iter().flatten().collect::<Vec<_>>().join("; ")).filter(|w| !w.is_empty())
    };
    let whats: Vec<Option<String>> = found.iter().enumerate().map(|(i, f)| what(i, f.3)).collect();
    let name = |n: &[String]| if n.is_empty() { UNNAMED.to_string() } else { crate::changes::names_text(n) };
    found.into_iter().zip(named.iter().zip(whats)).map(|((line_no, _, text, _), (n, what))| HyprLine { line_no, name: name(n), what, text }).collect()
}

/// The same texts, each once, in their order.
fn once(texts: impl Iterator<Item = String>) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for t in texts {
        if !v.contains(&t) {
            v.push(t);
        }
    }
    v
}

// ---- naming ----

/// What stands before a statement.
#[derive(Clone, Copy, PartialEq)]
enum Before {
    /// Nothing, `;`, `&` or `&&`: it runs on its own, or after the one before.
    Next,
    /// `|`: it only works on what the one before says.
    Pipe,
    /// `||`: it steps in when the one before did not work.
    Or,
}

/// Splits shell-looking text into statements (on unquoted `;`, `&&`, `||`, `|`, and round brackets around a whole one)
/// of words, honouring quotes. Nothing is expanded or run.
fn statements(s: &str) -> Vec<(Before, Vec<String>)> {
    let mut stmts = vec![];
    let mut before = Before::Next;
    let mut brackets = 0u32;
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
            // `2>&1` and `&>file` send words elsewhere; they do not end a statement.
            (None, '&') if cur.ends_with('>') || it.peek() == Some(&'>') => {
                if !cur.ends_with('>') {
                    end_word(&mut cur, &mut has, &mut words);
                }
                cur.push(c);
                has = true;
            }
            // `(sleep 2; program) &`: what is in the brackets is read like the rest.
            (None, '(') if !has => brackets += 1,
            (None, ')') if brackets > 0 => {
                brackets -= 1;
                end_word(&mut cur, &mut has, &mut words);
            }
            (None, ';' | '&' | '|' | '\n') => {
                end_word(&mut cur, &mut has, &mut words);
                let twice = matches!(c, '&' | '|') && it.next_if_eq(&c).is_some();
                if !words.is_empty() {
                    stmts.push((before, std::mem::take(&mut words)));
                }
                before = match c {
                    '|' if twice => Before::Or,
                    '|' => Before::Pipe,
                    _ => Before::Next,
                };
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
        stmts.push((before, words));
    }
    stmts
}

/// What one line starts.
#[derive(Default)]
struct Line {
    programs: Vec<Started>,
    /// Only told when the line has nothing else.
    minor: Vec<Started>,
    /// Names the config or a shell puts a program in for, which Lunaris cannot look up.
    calls: Vec<String>,
}

impl Line {
    fn names(&self) -> Vec<String> {
        let told = if self.programs.is_empty() && self.calls.is_empty() { &self.minor } else { &self.programs };
        once(told.iter().map(|s| s.name.clone()))
    }

    fn options(&self) -> Vec<String> {
        once(self.programs.iter().chain(&self.minor).flat_map(Started::options))
    }
}

/// A program a line starts, and the words after it.
struct Started {
    name: String,
    args: Vec<String>,
}

impl Started {
    /// What it does, for the few programs whose name says nothing and that are often there twice.
    fn doing(&self) -> Option<String> {
        if self.name != "wl-paste" {
            return None;
        }
        let at = |short: &str, long: &str| self.args.iter().position(|a| a == short || a == long);
        let to = self.args.get(at("-w", "--watch")? + 1)?;
        let to = to.rsplit('/').next().filter(|p| is_name(p) && !SHELLS.contains(p)).unwrap_or("a script");
        let kind = at("-t", "--type").and_then(|i| self.args.get(i + 1)).map(String::as_str).or_else(|| self.args.iter().find_map(|a| a.strip_prefix("--type=")));
        let copied = match kind {
            Some(k) if k.starts_with("image") => "copied pictures",
            Some(k) if k.starts_with("text") => "copied text",
            Some(_) => "one kind of copied content",
            None => "everything you copy",
        };
        let copied = if at("-p", "--primary").is_some() { "text you select" } else { copied };
        Some(format!("passes {copied} on to {to}"))
    }

    /// The options by name only (`--quiet`, `-d`), never what is set with them.
    fn options(&self) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for a in self.args.iter().take_while(|a| *a != "--") {
            let o = a.split('=').next().unwrap_or("");
            let long = o.strip_prefix("--").is_some_and(|n| !n.is_empty() && n.len() <= 30 && n.chars().all(|c| c.is_ascii_lowercase() || c == '-'));
            let short = o.len() == 2 && o.starts_with('-') && o.ends_with(|c: char| c.is_ascii_alphabetic());
            if (long || short) && !v.iter().any(|x| x == o) {
                v.push(o.to_string());
            }
        }
        v
    }
}

const SHELLS: [&str; 5] = ["bash", "sh", "zsh", "dash", "fish"];
/// Words in front of the program that is really started, each with its options that take a value of their own.
const WRAPPERS: [(&str, &[&str]); 19] = [
    ("env", &["-u", "--unset", "-C", "--chdir"]),
    ("exec", &["-a"]),
    ("command", &[]),
    ("nohup", &[]),
    ("setsid", &[]),
    ("nice", &["-n", "--adjustment"]),
    ("ionice", &["-c", "--class", "-n", "--classdata", "-p", "--pid", "-P", "--pgid", "-u", "--uid"]),
    ("systemd-run", &SYSTEMD_RUN),
    ("systemd-cat", &["-t", "--identifier", "-p", "--priority", "--stderr-priority", "--level-prefix", "--namespace"]),
    ("uwsm", &APP_UNIT),
    ("uwsm-app", &APP_UNIT),
    ("app2unit", &APP_UNIT),
    ("if", &[]),
    ("elif", &[]),
    ("then", &[]),
    ("else", &[]),
    ("do", &[]),
    ("!", &[]),
    ("{", &[]),
];
const APP_UNIT: [&str; 7] = ["-s", "-t", "-a", "-u", "-d", "-p", "-S"];
#[rustfmt::skip]
const SYSTEMD_RUN: [&str; 33] = [
    "-u", "--unit", "-p", "--property", "-E", "--setenv", "-M", "--machine", "-H", "--host", "-C", "--capsule", "--slice", "--description", "--working-directory", "--root-directory",
    "--uid", "--gid", "--nice", "--service-type", "--expand-environment", "--job-mode", "--background", "--output", "--on-active", "--on-boot", "--on-startup", "--on-unit-active",
    "--on-unit-inactive", "--on-calendar", "--timer-property", "--path-property", "--socket-property",
];
/// Statements that only wait, look or tidy up before the program that is meant.
const NOT_IT: [&str; 21] = ["sleep", "pkill", "killall", "pgrep", "pidof", "which", "type", "hash", "[", "[[", "test", "true", "wait", "export", "cd", "until", "while", "for", "fi", "done", "}"];
/// Programs that only pass on what another one says.
const FILTERS: [&str; 16] = ["grep", "rg", "sed", "awk", "gawk", "jq", "tr", "cut", "head", "tail", "sort", "uniq", "tee", "cat", "xargs", "logger"];
/// Small helpers that only get something ready: told when there is nothing else on the line.
const MINOR: [&str; 8] = ["mkdir", "rm", "cp", "ln", "touch", "kill", "echo", "printf"];

fn is_name(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && !s.chars().any(|c| matches!(c, '$' | '`' | '(' | ')' | '{' | '}' | '<' | '>' | '='))
}

/// The names of the programs a launch command starts, or None when nothing sensible comes out.
pub fn name_of(cmd: &str) -> Option<String> {
    Some(line_of(cmd).names()).filter(|n| !n.is_empty()).map(|n| crate::changes::names_text(&n))
}

fn line_of(cmd: &str) -> Line {
    // `[workspace 1 silent] program`: rules for its window (a shell's own `[ … ]` has a space after the bracket).
    let ruled = cmd.trim_start().strip_prefix('[').filter(|r| !r.starts_with([' ', '['])).and_then(|r| r.split_once(']'));
    let mut line = Line::default();
    read_into(&mut line, ruled.map_or(cmd, |r| r.1), 0);
    line
}

/// A setting in front of a program, like `QT_SCALE_FACTOR=1`.
fn is_setting(w: &str) -> bool {
    w.split_once('=').is_some_and(|(k, _)| !k.is_empty() && !k.starts_with(|c: char| c.is_ascii_digit()) && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// `name` of a word that is only `$name` or `${name}`.
fn called(w: &str) -> Option<&str> {
    let n = w.strip_prefix('$')?;
    let n = n.strip_prefix('{').and_then(|n| n.strip_suffix('}')).unwrap_or(n);
    (n.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))).then_some(n)
}

/// The place of the script (or, for Python, the module) an interpreter is asked to run; None when it is given code or nothing.
fn script_at(base: &str, args: &[String]) -> Option<usize> {
    let shell = SHELLS.contains(&base);
    if !shell && !base.starts_with("python") && !["node", "perl", "ruby", "lua"].contains(&base) {
        return None;
    }
    let mut i = 0;
    while let Some(o) = args.get(i).filter(|o| o.starts_with('-')) {
        if !shell && (o == "-c" || o == "-e") {
            return None;
        }
        i += if ["-O", "-o", "--rcfile", "--init-file", "-W", "-X"].contains(&o.as_str()) { 2 } else { 1 };
    }
    args.get(i).filter(|x| x.rsplit('/').next().is_some_and(|b| is_name(b) || called(b).is_some())).map(|_| i)
}

/// The place of the app in `flatpak … run … org.example.App …`.
fn flatpak_app_at(args: &[String]) -> Option<usize> {
    let is_id = |x: &str| x.split('.').count() >= 3 && x.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')) && !x.starts_with('-');
    let run = args.iter().position(|x| x == "run")?;
    // These options have such a name as their value.
    let value = |i: usize| ["--runtime", "--talk-name", "--own-name", "--system-talk-name", "--system-own-name"].contains(&args[i - 1].as_str());
    (run + 1..args.len()).find(|&i| is_id(&args[i]) && !value(i))
}

fn read_into(out: &mut Line, cmd: &str, depth: u8) {
    if depth > 3 {
        return;
    }
    let count = |l: &Line| l.programs.len() + l.calls.len();
    // How much was found before this row of `&&` and `||`, and before this `if`; and whether its `else` is left out.
    let (mut row, mut branch, mut other_way) = (count(out), count(out), false);
    // Whether the program in front of a `|` only passes something on, so that the one behind it is the one that is meant.
    let mut passes_on = false;
    'stmt: for (before, words) in statements(cmd) {
        let head = words.first().map_or("", String::as_str);
        match head {
            "if" => branch = count(out),
            "else" | "elif" => other_way = count(out) > branch,
            "fi" => other_way = false,
            _ => {}
        }
        if before == Before::Next {
            row = count(out);
        }
        if before != Before::Pipe {
            passes_on = false;
        }
        if other_way || (before == Before::Pipe && !passes_on) || (before == Before::Or && count(out) > row) {
            continue;
        }
        let mut w = words.as_slice();
        // Wrappers and set-up words in front of the program.
        while let Some(first) = w.first().map(String::as_str) {
            if is_setting(first) {
                w = &w[1..];
                continue;
            }
            let Some((name, valued)) = WRAPPERS.iter().find(|(n, _)| *n == first.rsplit('/').next().unwrap_or(first)) else { break };
            // `uwsm app -- program` starts a program; its other commands (`uwsm finalize …`) are its own work.
            if *name == "uwsm" {
                if w.get(1).is_none_or(|x| x != "app") {
                    break;
                }
                w = &w[1..];
            }
            w = &w[1..];
            while let Some(o) = w.first().filter(|o| o.starts_with('-')) {
                // `command -v program` only asks whether the program is there.
                if *name == "command" && (o == "-v" || o == "-V") {
                    continue 'stmt;
                }
                w = &w[if valued.contains(&o.as_str()) { 2.min(w.len()) } else { 1 }..];
                if o == "--" {
                    break;
                }
            }
        }
        let Some(prog) = w.first() else { continue };
        if NOT_IT.contains(&prog.as_str()) {
            continue;
        }
        let mut base = prog.rsplit('/').next().unwrap_or(prog);
        // `tail -f levels | grep on | wob`
        let only_passes = FILTERS.contains(&base) || MINOR.contains(&base);
        if before == Before::Pipe && (only_passes || (SHELLS.contains(&base) && script_at(base, &w[1..]).is_none())) {
            continue;
        }
        passes_on = only_passes;
        let mut args = &w[1..];
        if SHELLS.contains(&base) {
            if let Some(inner) = w.iter().position(|x| x == "-c" || x == "-lc" || x == "-ic").and_then(|p| w.get(p + 1)) {
                read_into(out, inner, depth + 1);
                continue;
            }
        }
        // `systemctl --user start example.service`: what is started is the service.
        if base == "systemctl" {
            if let Some(p) = w.iter().position(|x| x == "start" || x == "restart").filter(|p| w[p + 1..].iter().any(|x| is_name(x))) {
                out.programs.extend(w[p + 1..].iter().filter(|x| is_name(x)).map(|unit| Started { name: crate::changes::unit_label(unit).chars().take(NAME_MAX).collect(), args: vec![] }));
                continue;
            }
        }
        // A script and a Flatpak app go by their own names: the program that runs them says nothing.
        if let Some(i) = if base == "flatpak" { flatpak_app_at(args) } else { script_at(base, args) } {
            base = args[i].rsplit('/').next().unwrap_or(&args[i]);
            args = &args[i + 1..];
        }
        if is_name(base) {
            let s = Started { name: base.chars().take(NAME_MAX).collect(), args: args.to_vec() };
            // What an `if` asks is only a look, too.
            if MINOR.contains(&base) || head == "if" || head == "elif" { &mut out.minor } else { &mut out.programs }.push(s);
        } else if let Some(n) = called(base) {
            let n: String = n.chars().take(NAME_MAX).collect();
            if !out.calls.contains(&n) {
                out.calls.push(n);
            }
        }
    }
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
            ("tail -f /tmp/levels | wob", Some("tail, wob")),
            ("tail -f /tmp/levels | grep on | wob", Some("tail, wob")),
            ("example-watch | grep on | example-filter", Some("example-watch")),
            ("echo 40 | example-light", Some("example-light")),
            ("example-get | sh", Some("example-get")),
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
            // A look whether the program is there is not the program, and an option never is one.
            ("sh -c 'command -v example-input >/dev/null && exec example-input -d --replace'", Some("example-input")),
            ("command -v example-input > /dev/null 2>&1 && example-input -d", Some("example-input")),
            ("sh -c 'if command -v example-input &>/dev/null; then example-input; fi'", Some("example-input")),
            ("which example-input || pgrep -x example-input || example-input &", Some("example-input")),
            ("command -v example-input", None),
            ("command -p example-input", Some("example-input")),
            ("exec -a other example-shell", Some("example-shell")),
            ("setsid -f example-shell", Some("example-shell")),
            ("nice -n 10 example-shell", Some("example-shell")),
            ("env -u DISPLAY -i FOO=1 example-shell -x", Some("example-shell")),
            ("/usr/bin/env example-shell", Some("example-shell")),
            ("uwsm app -- example-shell --flag", Some("example-shell")),
            ("uwsm-app -s b -- example-shell", Some("example-shell")),
            ("systemd-run --user --scope -p MemoryMax=1G example-shell", Some("example-shell")),
            ("systemctl --user start example-agent.service", Some("example-agent")),
            ("systemctl --user import-environment DISPLAY", Some("systemctl")),
            ("[workspace 1 silent] example-chat --start", Some("example-chat")),
            ("[float; size 40% 40%] bash -c 'sleep 1; example-chat'", Some("example-chat")),
            ("--flag", None),
            // Every program on the line, each once; not what only filters, looks, tidies up or steps in for another.
            ("waybar & hyprpaper & firefox", Some("waybar, hyprpaper, firefox")),
            ("bash -c 'example-one & example-two --x'; example-one", Some("example-one, example-two")),
            ("example-one; sleep 3; example-one", Some("example-one")),
            ("example-list | example-filter && example-two", Some("example-list, example-two")),
            ("example-one || example-instead; example-two", Some("example-one, example-two")),
            ("if example-check; then example-one; else example-two; example-three; fi; example-four", Some("example-one, example-four")),
            ("if example-a; then true; elif example-b; then example-one; else example-two; fi", Some("example-one")),
            ("(sleep 2; example-one) & example-two", Some("example-one, example-two")),
            ("if pgrep -x example-one; then true; else example-one; fi", Some("example-one")),
            ("mkdir -p ~/x && kill 12; example-one", Some("example-one")),
            ("mkdir -p ~/x", Some("mkdir")),
            ("a1 & a2 & a3 & a4 & a5 & a6 & a7", Some("a1, a2, a3, a4, a5, a6 and 1 more")),
            // A Flatpak app and a script go by their own names.
            ("flatpak run org.example.Chat", Some("org.example.Chat")),
            ("/usr/bin/flatpak --user run --branch=stable --command example-x --env=A=b.c.d org.example.Mail --quiet", Some("org.example.Mail")),
            ("flatpak update", Some("flatpak")),
            ("bash ~/.config/example/start.sh --now", Some("start.sh")),
            ("sh -x \"$HOME/bin/wall.sh\"", Some("wall.sh")),
            ("python3 -u /opt/example/tray.py", Some("tray.py")),
            ("python -m example_module --x", Some("example_module")),
            ("bash", Some("bash")),
            // Only `uwsm app` starts another program, and long options have values too.
            ("uwsm finalize EXAMPLE_VAR", Some("uwsm")),
            ("uwsm app -d 'some words' -p Nice=5 -S both example-shell", Some("example-shell")),
            ("systemd-run --unit foo example-shell", Some("example-shell")),
            ("systemd-run --user --slice app.slice --property Nice=5 --setenv A=b --description 'some words' example-shell", Some("example-shell")),
            ("systemd-run --unit=foo --collect example-shell", Some("example-shell")),
            ("systemd-cat --identifier foo --priority info example-shell", Some("example-shell")),
            ("nice --adjustment 5 ionice --class 3 --classdata 7 example-shell", Some("example-shell")),
        ];
        for (cmd, want) in cases {
            assert_eq!(name_of(cmd).as_deref(), *want, "{cmd}");
        }
    }

    #[test]
    fn lua_fixture_lines_in_file_order() {
        let r = read_hypr_full(&fixture("hyprland.lua")).unwrap();
        let got: Vec<(u32, &str)> = r.lines.iter().map(|l| (l.line_no, l.name.as_str())).collect();
        // Lines 11 and 18 are commented out: nothing starts there.
        assert_eq!(got, vec![(5, "example-bar"), (8, "example-shell"), (9, "example-daemon"), (10, "example-tool"), (12, "example-dup"), (13, UNNAMED), (14, "example-single"), (20, "example-last")]);
        assert_eq!(r.lines[0].text, "hl.exec_cmd(\"example-bar --flag value\")");
        assert_eq!(r.includes, vec!["example.keys", "example.rules"]);
    }

    #[test]
    fn old_format_fixture() {
        let r = read_hypr_full(&fixture("hyprland.conf")).unwrap();
        let got: Vec<(u32, &str)> = r.lines.iter().map(|l| (l.line_no, l.name.as_str())).collect();
        // Line 6 is an `exec` line: it starts at sign-in too, and at every reload.
        assert_eq!(got, vec![(3, "example-bar"), (4, "example-shell"), (6, "example-every-reload")]);
        assert_eq!(r.lines.iter().map(|l| l.what.as_deref()).collect::<Vec<_>>(), [None, None, Some("starts again each time the config is reloaded")]);
        assert_eq!(r.includes, vec!["~/.config/hypr/extra.conf"]);
    }

    #[test]
    fn what_is_switched_off_is_left_out_in_both_formats() {
        let names = |r: HyprRead| r.lines.into_iter().map(|l| (l.line_no, l.name)).collect::<Vec<_>>();
        let lua = "-- hl.exec_cmd(\"off-line\")\n---[[ hl.exec_cmd(\"off-too\")\nhl.exec_cmd(\"on-one\") --[[ from here\nhl.exec_cmd(\"off-block\")\nstill off ]] hl.exec_cmd(\"on-two\")\n--[[ hl.exec_cmd(\"off-short\") ]]\nhl.exec_cmd(\"on-three -- '--[[' \")\nhl.exec_cmd(\"on-four\")\n";
        assert_eq!(names(parse_lua(lua)), [(3, "on-one".to_string()), (5, "on-two".into()), (7, "on-three".into()), (8, "on-four".into())]);
        let conf = "#exec-once = off-one\n  # exec-once = off-two\nexec-once = on-one # exec-once = off-three\nexec-once = # off-four\nexec-once = on-two '##colour'\n#source = ~/off.conf\n";
        let r = parse_conf(conf);
        assert_eq!(r.includes, Vec::<String>::new());
        assert_eq!(r.lines[0].text, "exec-once = on-one");
        assert_eq!(names(r), [(3, "on-one".to_string()), (5, "on-two".into())]);
    }

    #[test]
    fn alike_entries_say_what_they_do_and_never_what_an_option_is_set_to() {
        let conf = "exec-once = wl-paste --type text --watch cliphist store\nexec-once = [workspace 1 silent] wl-paste --type image/png --watch /usr/bin/cliphist store\nexec-once = bash -c 'wl-paste -p -w example-sync'\nexec-once = wl-paste --watch sh -c 'example-private'\n\
                    exec-once = example-chat --tray --account=maren@example.org\nexec-once = example-chat --account maren2 --token s3cret -q -pHidden\nexec-once = example-same maren\nexec-once = example-same films\nexec-once = example-alone --quiet\n";
        let lua: String = conf.lines().map(|l| format!("hl.exec_cmd({:?})\n", l.trim_start_matches("exec-once = "))).collect();
        let want = [
            ("wl-paste", Some("passes copied text on to cliphist")),
            ("wl-paste", Some("passes copied pictures on to cliphist")),
            ("wl-paste", Some("passes text you select on to example-sync")),
            ("wl-paste", Some("passes everything you copy on to a script")),
            ("example-chat", Some("with --tray")),
            ("example-chat", Some("with --token -q")),
            // Nothing that may be said tells these apart: the page shows their line numbers.
            ("example-same", None),
            ("example-same", None),
            ("example-alone", None),
        ];
        for r in [parse_conf(conf), parse_lua(&lua)] {
            let got: Vec<(&str, Option<&str>)> = r.lines.iter().map(|l| (l.name.as_str(), l.what.as_deref())).collect();
            assert_eq!(got, want);
            assert!(r.lines.iter().all(|l| !["maren", "s3cret", "Hidden", "example.org"].iter().any(|p| format!("{:?}{}", l.what, l.name).contains(p))));
        }
    }

    #[test]
    fn every_kind_of_start_line_of_the_older_format_is_listed() {
        let conf = "exec-once = a-one\nexecr-once = a-two\nexec = a-three --tray\nexec = a-three --quiet\nexecr = a-four\nexec-shutdown = a-five\nexecute = a-six\n";
        let r = parse_conf(conf);
        let got: Vec<(&str, Option<&str>)> = r.lines.iter().map(|l| (l.name.as_str(), l.what.as_deref())).collect();
        let again = "starts again each time the config is reloaded";
        assert_eq!(got, [("a-one", None), ("a-two", None), ("a-three", Some(&*format!("with --tray; {again}"))), ("a-three", Some(&*format!("with --quiet; {again}"))), ("a-four", Some(again))]);
    }

    #[test]
    fn a_name_the_config_gives_a_program_is_looked_up() {
        let conf = "$terminal = example-term --private s3cret\n$menu = $terminal -e example-menu\n$dir = ~/.config/example\nexec-once = $terminal\nexec-once = $menu\nexec-once = bash $dir/wall.sh\nexec-once = $browser --x\nexec-once = ${chat}\nexec-once = a-one & $other\nexec-once = $terminal2\n$terminal = example-later\nexec-once = $terminal\n";
        let r = parse_conf(conf);
        let got: Vec<(&str, Option<&str>)> = r.lines.iter().map(|l| (l.name.as_str(), l.what.as_deref())).collect();
        assert_eq!(
            got,
            [
                ("example-term", None),
                ("example-term", Some("with -e")),
                ("wall.sh", None),
                (UNNAMED, Some("named browser in your Hyprland settings")),
                (UNNAMED, Some("named chat in your Hyprland settings")),
                ("a-one", Some("also starts what is named other in your Hyprland settings")),
                // Hyprland puts `$terminal` in here as well: what is left is one word.
                ("example-term", None),
                ("example-later", None),
            ]
        );
        assert_eq!(r.lines[0].text, "exec-once = $terminal", "the line stays as it is written");
        assert!(!format!("{got:?}").contains("s3cret"));
        let lua = "local terminal = \"example-term\"\nlocal menu = terminal .. \" -e example-menu\"\nlocal home = os.getenv(\"HOME\")\nlocal bar = \"a-one\"\nif laptop then bar = \"a-two\" end\nbar = \"a-two\"\nhl.exec_cmd(terminal)\nhl.exec_cmd(menu, { workspace = 1 })\nhl.exec_cmd(home .. \"/bin/wall.sh\")\nhl.exec_cmd(bar)\nhl.exec_cmd(apps.chat)\nhl.exec_cmd(\"example-three \" .. home)\nhl.exec_cmd(find(\"x\"))\n";
        let r = parse_lua(lua);
        let got: Vec<(&str, Option<&str>)> = r.lines.iter().map(|l| (l.name.as_str(), l.what.as_deref())).collect();
        assert_eq!(got, [("example-term", None), ("example-term", Some("with -e")), ("wall.sh", None), (UNNAMED, Some("named bar in your Hyprland settings")), (UNNAMED, Some("named apps.chat in your Hyprland settings")), ("example-three", None), (UNNAMED, None)]);
    }

    #[test]
    fn a_lua_comment_ends_where_it_ends() {
        let names = |t: &str| parse_lua(t).lines.into_iter().map(|l| (l.line_no, l.name, l.text)).collect::<Vec<_>>();
        let on = |n: u32, name: &str| (n, name.to_string(), format!("hl.exec_cmd(\"{name}\")"));
        assert_eq!(names("--[[ note ]] hl.exec_cmd(\"a-one\")\n--[==[ note ]] ]=] ]==] hl.exec_cmd(\"a-two\") --[[ x ]] -- hl.exec_cmd(\"off\")\n"), [on(1, "a-one"), on(2, "a-two")]);
        assert_eq!(names("--[=[\nhl.exec_cmd(\"off-one\")\n]]\nhl.exec_cmd(\"off-two\")\n]=] hl.exec_cmd(\"a-one\")\n--[ [ not a block\nhl.exec_cmd(\"a-two\")\n---[[ nor this\nhl.exec_cmd(\"a-three\")\n"), [on(5, "a-one"), on(7, "a-two"), on(9, "a-three")]);
        assert_eq!(names("hl.exec_cmd(--[[ why ]] \"a-one\")\nhl.exec_cmd(\n--[[ hl.exec_cmd(\"off\")\n]]\n\"a-two\")\n").into_iter().map(|l| (l.0, l.1)).collect::<Vec<_>>(), [(1, "a-one".to_string()), (2, "a-two".into())]);
    }

    #[test]
    fn pictures_and_text_passed_on_from_one_line_are_both_told() {
        let r = parse_conf("exec-once = wl-paste --type text --watch cliphist store & wl-paste --type image --watch cliphist store\n");
        assert_eq!((r.lines[0].name.as_str(), r.lines[0].what.as_deref()), ("wl-paste", Some("passes copied text on to cliphist and passes copied pictures on to cliphist")));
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
        assert_eq!(names, vec!["a-one", "a-two", UNNAMED, "example-esc", "bad-utf"]);
        assert_eq!((r[0].line_no, r[1].line_no), (1, 1));
    }

    #[test]
    fn a_call_in_an_inline_comment_is_ignored() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("hyprland.lua");
        std::fs::write(&f, "local x = 1 -- hl.exec_cmd(\"in-comment\")\nhl.exec_cmd(\"real -- not-a-comment\") -- hl.exec_cmd(\"also-comment\")\n-- hl.exec_cmd(\"whole-line-off\")\n").unwrap();
        let r = read_hypr(&f).unwrap();
        let got: Vec<(u32, &str)> = r.iter().map(|l| (l.line_no, l.name.as_str())).collect();
        assert_eq!(got, vec![(2, "real")]);
        assert_eq!(r[0].text, "hl.exec_cmd(\"real -- not-a-comment\")");
    }

    #[test]
    fn a_multi_line_call_is_joined_and_numbered_by_its_first_line() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("hyprland.lua");
        std::fs::write(&f, "local a = 1\nhl.exec_cmd(\n    \"example-multi --flag\" -- note\n)\nhl.exec_cmd(\"after\")\n").unwrap();
        let r = read_hypr(&f).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].line_no, r[0].name.as_str()), (2, "example-multi"));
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
    fn a_very_long_name_is_cut_and_a_command_put_together_by_the_config_says_so() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("hyprland.lua");
        std::fs::write(&f, format!("hl.exec_cmd(\"{0}\")\nhl.exec_cmd(f({0}))\n", "x".repeat(200))).unwrap();
        let r = read_hypr(&f).unwrap();
        assert_eq!((r[0].name.chars().count(), r[1].name.as_str()), (60, UNNAMED));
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
