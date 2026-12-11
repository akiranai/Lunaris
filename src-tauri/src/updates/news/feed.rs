//! A small, forgiving reader for RSS 2.0 and Atom feeds. The text comes from the internet, so everything here is
//! bounded and nothing is trusted: no entity is ever defined or expanded beyond the plain predefined ones, markup in
//! descriptions is stripped to plain text, every field has a size limit, and a broken document gives fewer items,
//! never a panic.

use super::{https_host, Item};

/// Only this much of a document is looked at.
pub const MAX_DOC: usize = 512 * 1024;
const MAX_ITEMS: usize = 50;
const MAX_DEPTH: usize = 64;
const MAX_TOKENS: usize = 400_000;
/// Raw text kept per field before cleaning (a huge description must not grow memory).
const MAX_FIELD: usize = 60_000;
pub const TITLE_CHARS: usize = 200;
pub const EXCERPT_CHARS: usize = 600;
const MAX_LINK: usize = 500;

#[derive(Debug, PartialEq)]
enum Tok<'a> {
    Open { name: String, attrs: Vec<(String, String)>, empty: bool },
    Close(String),
    Text(&'a str),
    CData(&'a str),
}

fn is_name_end(c: char) -> bool {
    c.is_ascii_whitespace() || c == '/' || c == '>' || c == '='
}

/// Splits a document into tags and text. Comments, processing instructions and the DOCTYPE (with any entity
/// declarations in it) are skipped, never interpreted.
fn tokens(doc: &str) -> Vec<Tok<'_>> {
    let mut out = Vec::new();
    let mut i = 0;
    let b = doc.as_bytes();
    while i < b.len() && out.len() < MAX_TOKENS {
        if b[i] != b'<' {
            let end = doc[i..].find('<').map_or(b.len(), |p| i + p);
            out.push(Tok::Text(&doc[i..end]));
            i = end;
            continue;
        }
        let rest = &doc[i..];
        if rest.starts_with("<!--") {
            i = rest.find("-->").map_or(b.len(), |p| i + p + 3);
        } else if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let (text, adv) = body.find("]]>").map_or((body, body.len()), |p| (&body[..p], p + 3));
            out.push(Tok::CData(text));
            i += 9 + adv;
        } else if rest.starts_with("<?") {
            i = rest.find("?>").map_or(b.len(), |p| i + p + 2);
        } else if rest.starts_with("<!") {
            // A DOCTYPE: skip to its closing `>`, past an internal `[ ... ]` part and quoted text.
            let (mut depth, mut quote, mut j) = (0i32, None::<u8>, 2);
            let rb = rest.as_bytes();
            while j < rb.len() {
                let c = rb[j];
                match quote {
                    Some(q) => {
                        if c == q {
                            quote = None;
                        }
                    }
                    None => match c {
                        b'"' | b'\'' => quote = Some(c),
                        b'[' => depth += 1,
                        b']' => depth -= 1,
                        b'>' if depth <= 0 => break,
                        _ => {}
                    },
                }
                j += 1;
            }
            i += (j + 1).min(rest.len());
        } else if let Some(body) = rest.strip_prefix("</") {
            let end = body.find('>').unwrap_or(body.len());
            out.push(Tok::Close(body[..end].trim().to_ascii_lowercase()));
            i += 2 + (end + 1).min(body.len());
        } else {
            let (tok, used) = open_tag(&rest[1..]);
            if let Some(t) = tok {
                out.push(t);
            }
            i += 1 + used;
        }
    }
    out
}

/// One opening tag (after the `<`): its name and attributes, and how many bytes it used.
fn open_tag(s: &str) -> (Option<Tok<'static>>, usize) {
    let name_end = s.find(is_name_end).unwrap_or(s.len());
    let name = s[..name_end].to_ascii_lowercase();
    let mut attrs = Vec::new();
    let mut i = name_end;
    let sb = s.as_bytes();
    let mut empty = false;
    loop {
        while i < sb.len() && sb[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= sb.len() {
            return (None, s.len()); // never closed: the rest is junk
        }
        match sb[i] {
            b'>' => {
                i += 1;
                break;
            }
            b'/' => {
                empty = true;
                i += 1;
            }
            _ => {
                let key_end = s[i..].find(is_name_end).map_or(s.len(), |p| i + p).max(i + 1);
                let key = s[i..key_end].to_ascii_lowercase();
                i = key_end;
                while i < sb.len() && sb[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i < sb.len() && sb[i] == b'=' {
                    i += 1;
                    while i < sb.len() && sb[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    let (value, next) = if i < sb.len() && (sb[i] == b'"' || sb[i] == b'\'') {
                        let q = sb[i] as char;
                        match s[i + 1..].find(q) {
                            Some(p) => (&s[i + 1..i + 1 + p], i + 2 + p),
                            None => return (None, s.len()),
                        }
                    } else {
                        let end = s[i..].find(|c: char| c.is_ascii_whitespace() || c == '>').map_or(s.len(), |p| i + p);
                        (&s[i..end], end)
                    };
                    if attrs.len() < 16 {
                        attrs.push((key, decode_entities(&value[..value.len().min(MAX_LINK * 2)])));
                    }
                    i = next;
                } else if attrs.len() < 16 {
                    attrs.push((key, String::new()));
                }
            }
        }
    }
    if name.is_empty() {
        return (None, i);
    }
    (Some(Tok::Open { name, attrs, empty }), i)
}

/// `&lt; &gt; &amp; &quot; &apos;` and numeric references. Anything else (a custom entity from a DOCTYPE, say)
/// stays as written: nothing is ever expanded into more text than it was.
pub fn decode_entities(s: &str) -> String {
    decode_with(s, |_| None)
}

fn decode_with(s: &str, extra: impl Fn(&str) -> Option<&'static str>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let semi = rest.as_bytes()[..rest.len().min(12)].iter().position(|b| *b == b';').filter(|p| *p <= 10);
        let Some(p) = semi else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..p];
        let decoded: Option<String> = match name {
            "lt" => Some("<".into()),
            "gt" => Some(">".into()),
            "amp" => Some("&".into()),
            "quot" => Some("\"".into()),
            "apos" => Some("'".into()),
            _ => match name.strip_prefix('#') {
                Some(num) => {
                    let code = match num.strip_prefix(['x', 'X']) {
                        Some(h) => u32::from_str_radix(h, 16).ok(),
                        None => num.parse::<u32>().ok(),
                    };
                    code.and_then(char::from_u32).filter(|c| !c.is_control() || *c == '\n' || *c == '\t').map(String::from)
                }
                None => extra(name).map(String::from),
            },
        };
        match decoded {
            Some(d) => {
                out.push_str(&d);
                rest = &rest[p + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn html_entity(name: &str) -> Option<&'static str> {
    Some(match name {
        "nbsp" => " ",
        "hellip" => "…",
        "mdash" => "—",
        "ndash" => "–",
        "lsquo" | "rsquo" => "'",
        "ldquo" | "rdquo" => "\"",
        "copy" => "©",
        _ => return None,
    })
}

/// Markup removed, entities decoded once, whitespace collapsed, control characters dropped.
/// The result is always plain text.
pub fn plain_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(MAX_FIELD));
    let mut rest = s;
    while !rest.is_empty() && out.len() <= MAX_FIELD {
        let Some(p) = rest.find('<') else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        let is_tag = rest.as_bytes().get(1).is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'/' | b'!' | b'?'));
        if !is_tag {
            out.push('<');
            rest = &rest[1..];
            continue;
        }
        let end = rest.find('>').map_or(rest.len(), |e| e + 1);
        let tag = &rest[1..end];
        let closing = tag.starts_with('/');
        let name: String = tag.trim_start_matches('/').chars().take_while(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
        rest = &rest[end..];
        // A tag between words is a break; a tag inside a word run (emphasis, a link) is not.
        if !matches!(name.as_str(), "a" | "b" | "i" | "u" | "em" | "strong" | "code" | "span" | "small" | "sub" | "sup" | "tt" | "kbd" | "abbr") {
            out.push(' ');
        }
        if !closing && (name == "script" || name == "style") {
            // Everything up to the matching close tag is code, not text.
            let needle = format!("</{name}");
            rest = find_ci(rest, &needle).map_or("", |q| &rest[q..]);
        }
    }
    collapse(&decode_with(&out, html_entity))
}

/// The first place `needle` (lower case, ASCII) occurs in `hay`, ignoring ASCII case.
fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    (0..h.len().saturating_sub(n.len() - 1)).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

/// Whitespace runs become one space; control characters go; the ends are trimmed.
pub fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = true;
    for c in s.chars() {
        if c.is_whitespace() || c.is_control() {
            if !space {
                out.push(' ');
                space = true;
            }
        } else {
            out.push(c);
            space = false;
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// At most `max` characters; a cut text ends with an ellipsis that counts toward the limit.
pub fn limit_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
    t.truncate(t.trim_end().len());
    t.push('…');
    t
}

// ---- dates ----

fn month(name: &str) -> Option<i64> {
    const M: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let n = name.get(..3)?.to_ascii_lowercase();
    M.iter().position(|m| *m == n).map(|p| p as i64 + 1)
}

fn zone_offset(z: &str) -> Option<i64> {
    let z = z.trim();
    match z.to_ascii_uppercase().as_str() {
        "" | "Z" | "GMT" | "UT" | "UTC" => return Some(0),
        "EST" => return Some(-5 * 3600),
        "EDT" => return Some(-4 * 3600),
        "CST" => return Some(-6 * 3600),
        "CDT" => return Some(-5 * 3600),
        "MST" => return Some(-7 * 3600),
        "MDT" => return Some(-6 * 3600),
        "PST" => return Some(-8 * 3600),
        "PDT" => return Some(-7 * 3600),
        _ => {}
    }
    let sign = match z.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let digits: String = z[1..].chars().filter(|c| *c != ':').collect();
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m): (i64, i64) = (digits[..2].parse().ok()?, digits[2..].parse().ok()?);
    (h <= 14 && m <= 59).then_some(sign * (h * 3600 + m * 60))
}

fn clock(t: &str) -> Option<i64> {
    let mut p = t.split(':');
    let h: i64 = p.next()?.parse().ok()?;
    let m: i64 = p.next()?.parse().ok()?;
    let s: i64 = p.next().map_or(Some(0), |s| s.split('.').next()?.parse().ok())?;
    (h <= 23 && m <= 59 && s <= 60).then_some(h * 3600 + m * 60 + s)
}

/// RFC 822 (`Tue, 03 Dec 2026 14:00:00 +0000`) or ISO 8601 (`2026-12-03T14:00:00Z`, `2026-12-03`).
/// `None` for anything else and for years outside 1990..2100.
pub fn parse_date(text: &str) -> Option<i64> {
    let t = text.trim();
    if t.len() > 64 {
        return None;
    }
    let (y, mo, d, secs, off) = if t.as_bytes().get(4) == Some(&b'-') {
        let (date, time) = match t.find(['T', 't', ' ']) {
            Some(p) => (&t[..p], &t[p + 1..]),
            None => (t, ""),
        };
        let mut dp = date.split('-');
        let (y, mo, d): (i64, i64, i64) = (dp.next()?.parse().ok()?, dp.next()?.parse().ok()?, dp.next()?.parse().ok()?);
        let (clk, zone) = match time.find(['Z', 'z', '+', '-']) {
            Some(p) => (&time[..p], &time[p..]),
            None => (time, ""),
        };
        let secs = if clk.is_empty() { 0 } else { clock(clk)? };
        (y, mo, d, secs, zone_offset(zone)?)
    } else {
        let mut parts: Vec<&str> = t.split_whitespace().collect();
        if parts.first().is_some_and(|p| p.ends_with(',')) {
            parts.remove(0);
        }
        if parts.len() < 3 {
            return None;
        }
        let d: i64 = parts[0].parse().ok()?;
        let mo = month(parts[1])?;
        let y: i64 = parts[2].parse().ok()?;
        let y = if parts[2].len() == 2 { 2000 + y } else { y };
        let secs = parts.get(3).map_or(Some(0), |c| clock(c))?;
        (y, mo, d, secs, zone_offset(parts.get(4).copied().unwrap_or(""))?)
    };
    if !(1990..=2100).contains(&y) || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    Some(crate::updates::pacmanlog::days_from_civil(y, mo, d) * 86_400 + secs - off)
}

// ---- the document ----

#[derive(Default)]
struct Builder {
    title: String,
    link_text: String,
    link_href: Option<String>,
    description: String,
    summary: String,
    content: String,
    dates: Vec<String>,
}

fn push_capped(into: &mut String, add: &str) {
    if into.len() < MAX_FIELD {
        let room = MAX_FIELD - into.len();
        let mut end = add.len().min(room);
        while !add.is_char_boundary(end) {
            end -= 1;
        }
        into.push_str(&add[..end]);
    }
}

/// True only when the document's ROOT element is `rss`, `feed` or `rdf:rdf` (after an optional XML declaration,
/// comments, a DOCTYPE and whitespace). An HTML page, or a page that merely mentions such a tag, is not a feed.
pub fn looks_like_feed(doc: &str) -> bool {
    let mut end = doc.len().min(8192);
    while !doc.is_char_boundary(end) {
        end -= 1;
    }
    let head = doc[..end].trim_start_matches('\u{feff}');
    for t in tokens(head) {
        match t {
            Tok::Text(x) if x.trim().is_empty() => {}
            Tok::Open { name, .. } => return name == "rss" || name == "feed" || name == "rdf:rdf",
            _ => return false,
        }
    }
    false
}

/// Reads the items of an RSS 2.0 or Atom document. `feed_host` is the host of the feed's own address: a link is
/// kept only if it is an `https` link on that host.
pub fn parse_feed(source: &str, feed_host: &str, bytes: &[u8]) -> Vec<Item> {
    let bytes = &bytes[..bytes.len().min(MAX_DOC)];
    let doc = String::from_utf8_lossy(bytes);
    let mut items = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut overflow = 0usize;
    let mut cur: Option<(usize, Builder)> = None; // depth of the item element, and what was read of it
    for tok in tokens(&doc) {
        match tok {
            Tok::Open { name, attrs, empty } => {
                if let Some((d, b)) = cur.as_mut() {
                    // `<link href=...>` (Atom): the page, unless it says it is something else.
                    if name == "link" && stack.len() == *d + 1 {
                        let rel = attrs.iter().find(|(k, _)| k == "rel").map(|(_, v)| v.as_str());
                        if matches!(rel, None | Some("alternate")) && b.link_href.is_none() {
                            b.link_href = attrs.iter().find(|(k, _)| k == "href").map(|(_, v)| v.clone());
                        }
                    }
                }
                if empty {
                    continue;
                }
                if stack.len() >= MAX_DEPTH {
                    overflow += 1;
                    continue;
                }
                if cur.is_none() && (name == "item" || name == "entry") {
                    cur = Some((stack.len(), Builder::default()));
                }
                stack.push(name);
            }
            Tok::Close(name) => {
                if overflow > 0 && stack.last() != Some(&name) {
                    overflow -= 1;
                    continue;
                }
                let Some(pos) = stack.iter().rposition(|n| *n == name) else { continue };
                let closing_item = cur.as_ref().is_some_and(|(d, _)| *d == pos);
                stack.truncate(pos);
                overflow = 0;
                if closing_item {
                    if let Some((_, b)) = cur.take() {
                        if let Some(it) = finish(source, feed_host, b) {
                            items.push(it);
                        }
                        if items.len() >= MAX_ITEMS {
                            break;
                        }
                    }
                }
            }
            Tok::Text(t) | Tok::CData(t) => {
                let Some((d, b)) = cur.as_mut() else { continue };
                if stack.len() <= *d + 1 {
                    continue;
                }
                let raw = matches!(tok, Tok::Text(_));
                let field = stack[*d + 1].as_str();
                let text = if raw { decode_entities(t) } else { t.to_string() };
                // Directly inside the field, or deeper (markup that was not escaped).
                match field {
                    "title" => push_capped(&mut b.title, &text),
                    "link" if stack.len() == *d + 2 => push_capped(&mut b.link_text, &text),
                    "description" => push_capped(&mut b.description, &text),
                    "summary" => push_capped(&mut b.summary, &text),
                    "content:encoded" | "content" => push_capped(&mut b.content, &text),
                    "pubdate" | "published" | "updated" | "dc:date" | "date" if stack.len() == *d + 2 && b.dates.len() < 4 => {
                        b.dates.push(text.trim().chars().take(80).collect());
                    }
                    _ => {}
                }
            }
        }
    }
    items
}

fn finish(source: &str, feed_host: &str, b: Builder) -> Option<Item> {
    let title = limit_chars(&plain_text(&b.title), TITLE_CHARS);
    if title.is_empty() {
        return None;
    }
    let body = [&b.description, &b.summary, &b.content].into_iter().map(|s| plain_text(s)).find(|s| !s.is_empty()).unwrap_or_default();
    let link = [b.link_href.as_deref().unwrap_or(""), collapse(&b.link_text).as_str()]
        .into_iter()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .filter(|l| l.len() <= MAX_LINK && https_host(l).as_deref() == Some(feed_host))
        .map(String::from);
    let needs_action = super::needs_action(&title, &body);
    Some(Item { source: source.to_string(), date_s: b.dates.iter().find_map(|d| parse_date(d)), excerpt: limit_chars(&body, EXCERPT_CHARS), title, link, needs_action })
}
