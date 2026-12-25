//! A log message as people see it, before anything private is looked for in it: colours and window titles for a
//! terminal are gone, every kind of line break and space is a plain one, and characters that show nothing are gone. The
//! rules of the scrubber look at words, so a break must never join two words and a colour must never hide one.

use super::scrub::is_hidden;
use regex::Regex;
use std::sync::OnceLock;

/// Stands where something without a width was taken out. It may have stood between two words or inside one, so a line
/// with such places is read both ways (see `readings`).
const GAP: char = '\u{0}';

struct Patterns {
    title: Regex,
    colour: Regex,
    spelled: Regex,
    charset: Regex,
    bare: Regex,
    unit: Regex,
    written: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| {
        let re = |s: &str| Regex::new(s).expect("fixed pattern");
        // The escape character itself, and the ways logs write it out.
        const WRITTEN: &str = r"(?:\\+x1[bB]|\\+0?33|\\+e|\\+u001[bB]|\\+u\{1[bB]\}|#033|\^\[|\x{241b})";
        let end = format!(r"(?:\x07|\x{{9c}}|\x1b\\|{WRITTEN}\\+|\\+a\b|\\+x07|\\+0?07|#007|\^G|$)");
        Patterns {
            // Window titles, links and other strings for the terminal: up to their end mark or the end of the line.
            title: re(&format!(r"(?m)(?:\x1b[\]PX^_]|[\x{{9d}}\x{{90}}\x{{98}}\x{{9e}}\x{{9f}}]|{WRITTEN}\]\d)[^\n]*?{end}")),
            colour: re(r"(?:\x1b\[|\x{9b})(?:<n>|[0-?])*[ -/]*([@-~])"),
            spelled: re(&format!(r"{WRITTEN}\[(?:<n>|[0-?])*([mKJHfABCDEFGhl])")),
            charset: re(r"\x1b(?:[ -/]+[0-~]|[78=>])"),
            // `[31m` whose escape character was lost on the way.
            bare: re(r"\[(?:\d{1,3}|<n>)(?:;(?:\d{1,3}|<n>))*m|\[[0-2]K"),
            unit: re(r"^(?:\]|,|(?:s|in|ins|b|bps|hz|v|a|w|m|l|ah|wh)(?:[^A-Za-z]|$))"),
            // Line breaks and tabs written out as text (`\n`, `#012`).
            written: re(r"\\+[nrt]|#01[1235]|\\+x0[aAdD9]|\\+u000[aAdD9]|\\+01[125]"),
        }
    })
}

/// Terminal sequences out: a colour leaves a `GAP`, a jump of the cursor a space.
fn without_colours(raw: &str) -> String {
    let p = patterns();
    let gap = GAP.to_string();
    let t = p.title.replace_all(raw, gap.as_str());
    let moved = |c: &regex::Captures| if matches!(&c[1], "m" | "K" | "h" | "l") { GAP } else { ' ' }.to_string();
    let t = p.colour.replace_all(&t, moved);
    let t = p.spelled.replace_all(&t, moved);
    p.charset.replace_all(&t, gap.as_str()).into_owned()
}

/// The same for sequences whose escape character is missing; `[10ms]` and `[5m]` are none.
fn without_bare_colours(t: &str) -> String {
    let p = patterns();
    if !p.bare.is_match(t) {
        return t.to_string();
    }
    let mut out = String::with_capacity(t.len());
    let mut last = 0;
    // `[5m ago]` is a time: a single digit before a space stays (the space parts the words anyway).
    let time = |m: &regex::Match| p.unit.is_match(&t[m.end()..]) || (m.len() == 3 && !m.as_str().starts_with("[0") && t[m.end()..].starts_with(' '));
    for m in p.bare.find_iter(t).filter(|m| !time(m)) {
        out.push_str(&t[last..m.start()]);
        out.push(GAP);
        last = m.end();
    }
    out.push_str(&t[last..]);
    out
}

/// `raw` with plain spaces and `\n` as its only breaks, `GAP`s where characters that show nothing were, and whether
/// hidden characters (not colours or control characters) were among them.
fn plain(raw: &str) -> (String, bool) {
    let t = without_colours(&raw.replace(GAP, " "));
    let mut out = String::with_capacity(t.len());
    let mut hidden = false;
    let mut it = t.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\r' if it.peek() == Some(&'\n') => {}
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => out.push('\n'),
            '\u{1c}'..='\u{1f}' => out.push(' '),
            // One step back: what stood there is printed over.
            '\u{8}' if !out.ends_with('\n') => {
                out.pop();
            }
            c if c.is_whitespace() => out.push(' '),
            c if is_hidden(c) => {
                hidden = true;
                out.push(GAP);
            }
            c if c.is_control() => out.push(GAP),
            c => out.push(c),
        }
    }
    (without_bare_colours(&out), hidden)
}

/// One line of a message, and what stood between it and the next (`"\n"`, or the break as it was written, `\n`).
pub struct Piece {
    text: String,
    pub end: String,
}

/// A message in its lines, and whether hidden characters were in it.
pub fn pieces(raw: &str) -> (Vec<Piece>, bool) {
    let (t, hidden) = plain(raw);
    let mut out: Vec<Piece> = Vec::new();
    for l in t.split('\n') {
        let mut last = 0;
        for m in patterns().written.find_iter(l) {
            // `C:\new` and `\\nas\rest` are paths.
            let word = l[last..m.start()].rfind([' ', '"', '\'']).map_or(&l[last..m.start()], |i| &l[last + i + 1..m.start()]);
            let path = word.contains(":\\") || word.starts_with("\\\\") || (word.len() == 2 && word.ends_with(':')) || (word.is_empty() && m.as_str().starts_with("\\\\"));
            if path {
                continue;
            }
            out.push(Piece { text: l[last..m.start()].to_string(), end: m.as_str().to_string() });
            last = m.end();
        }
        out.push(Piece { text: l[last..].to_string(), end: "\n".into() });
    }
    if let Some(p) = out.last_mut() {
        p.end.clear();
    }
    (out, hidden)
}

impl Piece {
    /// The line without its gaps; and, when letters stood on both sides of one, the line with a space there as well.
    pub fn readings(&self) -> (String, Option<String>) {
        let joined: String = self.text.chars().filter(|c| *c != GAP).collect();
        if joined.len() == self.text.len() {
            return (joined, None);
        }
        let mut apart = String::with_capacity(self.text.len());
        let mut before = None;
        let mut gap = false;
        for c in self.text.chars() {
            if c == GAP {
                gap = true;
                continue;
            }
            if gap && c.is_alphanumeric() && before.is_some_and(char::is_alphanumeric) {
                apart.push(' ');
            }
            gap = false;
            apart.push(c);
            before = Some(c);
        }
        let differs = apart != joined;
        (joined, differs.then_some(apart))
    }

    /// Whether something without a width stood in the line.
    pub fn had_gaps(&self) -> bool {
        self.text.contains(GAP)
    }
}

/// `raw` as one line of plain text, and whether hidden characters were in it.
pub fn one_line(raw: &str) -> (String, bool) {
    let (t, hidden) = plain(raw);
    (t.chars().filter(|c| *c != GAP).map(|c| if c == '\n' { ' ' } else { c }).collect(), hidden)
}
