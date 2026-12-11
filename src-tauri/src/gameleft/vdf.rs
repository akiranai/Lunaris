//! A small, tolerant reader for Valve's text key-value format (`libraryfolders.vdf`, `appmanifest_*.acf`) and
//! for the names in the binary `shortcuts.vdf`. Anything it cannot read is skipped, never an error: a damaged
//! file gives what could be read before the damage.

#[derive(Clone, Debug, PartialEq)]
pub enum Vdf {
    Str(String),
    Map(Vec<(String, Vdf)>),
}

impl Vdf {
    /// A key's value in a map (keys are compared without regard to case, as Steam does).
    pub fn get(&self, key: &str) -> Option<&Vdf> {
        match self {
            Vdf::Map(m) => m.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v),
            Vdf::Str(_) => None,
        }
    }

    pub fn str(&self) -> Option<&str> {
        match self {
            Vdf::Str(s) => Some(s),
            Vdf::Map(_) => None,
        }
    }

    pub fn entries(&self) -> &[(String, Vdf)] {
        match self {
            Vdf::Map(m) => m,
            Vdf::Str(_) => &[],
        }
    }
}

enum Tok {
    Text(String),
    Open,
    Close,
}

fn tokens(text: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '{' => out.push(Tok::Open),
            '}' => out.push(Tok::Close),
            '"' => {
                let mut s = String::new();
                while let Some(c) = it.next() {
                    match c {
                        '"' => break,
                        '\\' => match it.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some(e) => s.push(e),
                            None => break,
                        },
                        c => s.push(c),
                    }
                }
                out.push(Tok::Text(s));
            }
            '/' if it.peek() == Some(&'/') => {
                for c in it.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn map(toks: &mut std::iter::Peekable<std::vec::IntoIter<Tok>>, depth: u32) -> Vec<(String, Vdf)> {
    let mut out = Vec::new();
    while let Some(t) = toks.next() {
        match t {
            Tok::Close if depth == 0 => {}
            Tok::Close => break,
            Tok::Open => {
                // A block with no key: read and drop it.
                if depth < 32 {
                    let _ = map(toks, depth + 1);
                }
            }
            Tok::Text(key) => match toks.peek() {
                Some(Tok::Open) => {
                    toks.next();
                    let v = if depth < 32 { map(toks, depth + 1) } else { Vec::new() };
                    out.push((key, Vdf::Map(v)));
                }
                Some(Tok::Text(_)) => {
                    if let Some(Tok::Text(v)) = toks.next() {
                        out.push((key, Vdf::Str(v)));
                    }
                }
                _ => {}
            },
        }
    }
    out
}

/// The whole text as one map (the file's top-level keys). Never fails.
pub fn parse(text: &str) -> Vdf {
    let mut toks = tokens(text).into_iter().peekable();
    Vdf::Map(map(&mut toks, 0))
}

/// Names of non-Steam shortcuts from the binary `shortcuts.vdf`: (appid as Steam writes the folder names, name).
/// A tolerant scan for the `appid` and `AppName` fields of each entry; anything else is ignored.
pub fn shortcut_names(bytes: &[u8]) -> Vec<(u32, String)> {
    const APPID: &[u8] = b"\x02appid\x00";
    const NAME: &[u8] = b"\x01AppName\x00";
    const NAME_LOWER: &[u8] = b"\x01appname\x00";
    let find = |from: usize, pat: &[u8]| bytes.get(from..).and_then(|b| b.windows(pat.len()).position(|w| w.eq_ignore_ascii_case(pat))).map(|p| p + from);
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(p) = find(at, APPID) {
        let id_at = p + APPID.len();
        let Some(raw) = bytes.get(id_at..id_at + 4) else { break };
        let id = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
        let next = find(id_at + 4, APPID).unwrap_or(bytes.len());
        // The name belongs to this entry only when it comes before the next entry's id.
        let name_at = [NAME, NAME_LOWER].iter().filter_map(|pat| find(id_at + 4, pat).map(|q| (q, pat.len()))).min_by_key(|x| x.0).filter(|(q, _)| *q < next);
        if let Some((q, len)) = name_at {
            let start = q + len;
            let end = bytes[start..].iter().position(|b| *b == 0).map_or(bytes.len(), |e| start + e);
            let name: String = String::from_utf8_lossy(&bytes[start..end]).chars().filter(|c| !c.is_control()).take(60).collect();
            if !name.trim().is_empty() {
                out.push((id, name.trim().to_string()));
            }
        }
        at = id_at + 4;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nested_maps_strings_escapes_and_comments() {
        let v = parse("// top\n\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"/data/Steam\"\n\t\t\"label\" \"a \\\"quoted\\\" one\"\n\t\t\"apps\" { \"10\" \"5\" \"20\" \"6\" }\n\t}\n}\n");
        let lib = v.get("LibraryFolders").unwrap().get("0").unwrap();
        assert_eq!(lib.get("path").and_then(Vdf::str), Some("/data/Steam"));
        assert_eq!(lib.get("label").and_then(Vdf::str), Some("a \"quoted\" one"));
        assert_eq!(lib.get("apps").unwrap().entries().iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), vec!["10", "20"]);
    }

    #[test]
    fn damaged_text_gives_what_came_before_and_never_panics() {
        let cases = ["", "{", "}", "\"a\"", "\"a\" {", "\"a\" { \"b\" \"c\"", "\"a\" { \"b\" { \"c\" ", "\u{0}\u{1}garbage \"x\" \"y\" }}}} \"z\" \"w\"", "\"unterminated"];
        for c in cases {
            let _ = parse(c);
        }
        assert_eq!(parse("\"a\" { \"b\" \"c\"").get("a").and_then(|a| a.get("b")).and_then(Vdf::str), Some("c"));
        assert_eq!(parse("\"x\" \"y\" }}}} \"z\" \"w\"").get("z").and_then(Vdf::str), Some("w"));
        let deep = "\"a\" {".repeat(100);
        let _ = parse(&deep);
    }

    fn shortcut(id: i32, name: &str) -> Vec<u8> {
        let mut b = b"\x00".to_vec();
        b.extend_from_slice(b"0\x00\x02appid\x00");
        b.extend_from_slice(&id.to_le_bytes());
        b.extend_from_slice(b"\x01AppName\x00");
        b.extend_from_slice(name.as_bytes());
        b.extend_from_slice(b"\x00\x01Exe\x00\"/x/y\"\x00\x08");
        b
    }

    #[test]
    fn shortcut_names_come_from_the_binary_file() {
        let mut bytes = b"\x00shortcuts\x00".to_vec();
        bytes.extend(shortcut(-1_220_549_437, "Example Launcher"));
        bytes.extend(shortcut(5, "Second"));
        // An entry without a name does not steal the next one's.
        bytes.extend_from_slice(b"\x00\x02appid\x00\x07\x00\x00\x00\x08");
        bytes.extend(shortcut(9, "Last"));
        let got = shortcut_names(&bytes);
        assert_eq!(got, vec![(3_074_417_859, "Example Launcher".to_string()), (5, "Second".to_string()), (9, "Last".to_string())]);
        assert!(shortcut_names(b"").is_empty());
        assert!(shortcut_names(b"\x02appid\x00\x01").is_empty(), "cut off in the id");
        assert!(shortcut_names(&[0xff; 64]).is_empty());
    }
}
