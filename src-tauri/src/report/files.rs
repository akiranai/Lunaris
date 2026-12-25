//! Names of documents, photos, music and films in a log line, also without a leading slash (`Printing "Letter to
//! Anna.pdf"`, `Clients/offer 3.docx: Failed to copy`): what the file is called says what is in it. Pictures and
//! sounds that belong to programs and themes stay where their folder says so.

use super::private::{quote_closes, quote_end, replace_along, OPENING};
use regex::Regex;
use std::sync::OnceLock;

pub const FILE: &str = "[file name removed]";
pub const FOLDER: &str = "[folder]";

/// File types people make or keep (digits written as `#`, because a message pattern has none).
const OWN: &[&str] = &[
    "pdf", "odt", "ods", "odp", "odg", "ott", "doc", "docx", "docm", "dot", "dotx", "xls", "xlsx", "xlsm", "xlsb", "ppt", "pptx", "pps", "ppsx", "rtf", "epub", "mobi", "azw", "azw#", "djvu", "cbz", "cbr", "pages", "jpg", "jpeg", "jpe", "heic", "heif", "tif", "tiff", "raw", "cr#", "nef", "arw", "dng", "orf", "rw#", "raf",
    "psd", "xcf", "kra", "mp#", "m#a", "m#b", "flac", "aac", "opus", "wma", "aiff", "mid", "midi", "mkv", "avi", "mov", "webm", "m#v", "mpg", "mpeg", "wmv", "flv", "vob", "#gp", "mts", "m#ts", "srt", "vcf", "ics", "eml", "msg", "mbox", "pst", "kdbx", "kdb", "gpx", "kmz", "torrent", "xopp", "ofx", "gnucash", "dwg", "dxf",
    "stl", "indd", "eps", "tex", "bib",
];
/// Types that programs also carry around.
const SHARED: &[&str] = &["png", "gif", "svg", "webp", "avif", "bmp", "ogg", "oga", "ogv", "wav", "txt", "md", "csv", "tsv", "zip", "rar", "#z", "tar", "tgz", "iso", "blend", "ai", "note", "one"];
/// Folders whose files belong to programs.
const PROGRAMS: &[&str] = &["usr", "lib", "lib#", "share", "etc", "opt", "proc", "sys", "dev", "nix", "snap", "app", "boot", "icons", "hicolor", "themes", "theme", "assets", "resources", "resource", "res", "src", "sounds", "fonts", "pixmaps", "qml", "plugins", "modules", "locale", "ui", "gfx", "shaders", "textures"];

struct Patterns {
    mounted: Regex,
    labels: [Regex; 5],
    name: Regex,
    title: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| Patterns {
        mounted: Regex::new(r"(?:^|[^\w./~+%-]|file://)(/(?:mnt|srv)/)").expect("fixed pattern"),
        labels: [
            r#"\b(?:PART)?LABEL=(?:"([^"]+)"|'([^']+)'|([^\s"',;:)\]]+))"#,
            r#"/dev/disk/by-(?:part)?label/([^\s"',;:)\]]+)"#,
            r#"\(label (?:"([^"]+)"|([^()",]+))"#,
            r#"(?i)\b(?:volume|drive|disk|partition|filesystem) label[ \t]*[:=]?[ \t]*(?:is[ \t]+)?["']([^"']+)["']"#,
            // `mnt-anna.mount`, with the folders in it.
            r#"(?:^|[^\w.\\-])(?:mnt|srv|media)-([^\s"',;:()\[\]/]+?)\.(?:mount|automount|swap)\b"#,
        ]
        .map(|s| Regex::new(s).expect("fixed pattern")),
        // What a printer or a window says a document is called.
        title: Regex::new(r#"(?i)(\b(?:job-name|job-title|document-name|doc-name|title|document|filename|file-name|print job(?: \d+| <n>)?)[ \t]*[=:]?[ \t]*)(?:"[^"]+"|'[^']+')"#).expect("fixed pattern"),
        name: Regex::new(r"(?i)\.((?:[a-z0-9]|<n>){1,8})((?:\.(?:part|bak|tmp|crdownload|old|gz|xz|lock|kate-swp|swp))|~|#)?").expect("fixed pattern"),
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Type {
    Own,
    Shared,
}

fn type_of(ext: &str) -> Option<Type> {
    let e: String = ext.to_lowercase().replace("<n>", "#").chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect();
    if OWN.contains(&e.as_str()) {
        Some(Type::Own)
    } else {
        SHARED.contains(&e.as_str()).then_some(Type::Shared)
    }
}

/// The first document name's ending in `t` from `at` on: where the name ends, and its type.
fn next_end(t: &str, mut at: usize) -> Option<(usize, usize, Type)> {
    while let Some(c) = patterns().name.captures_at(t, at) {
        let (all, ext) = (c.get(0)?, c.get(1)?);
        at = all.start() + 1;
        // Not `x.pdfium`, and something must stand before the dot (`*.pdf` and ` .pdf` name no file).
        let named = t[..all.start()].chars().next_back().is_some_and(|c| c.is_alphanumeric() || ")]}_-'>!\u{2026}".contains(c));
        // `a.b.pdf` has a second dot: the last one counts.
        let more = t[all.end()..].starts_with(|c: char| c.is_alphanumeric() || c == '_') || (t[all.end()..].starts_with('.') && t[all.end() + 1..].starts_with(char::is_alphanumeric));
        if let Some(kind) = type_of(ext.as_str()).filter(|_| named && !more) {
            return Some((all.start(), all.end(), kind));
        }
    }
    None
}

/// Whether `name` (a whole file name) is a document's, a photo's or the like.
pub fn is_document(name: &str) -> bool {
    next_end(name.trim(), 0).is_some()
}

/// Whether a bare name of a type programs use too looks like somebody's own: `Zonneveld.txt`, not `config.txt` or
/// `README.md`.
fn own_name(name: &str) -> bool {
    const KNOWN: &[&str] = &["readme", "license", "licence", "copying", "changelog", "changes", "cmakelists", "news", "authors", "install", "notice", "contributing", "security", "preview", "icon", "logo", "default", "background"];
    let stem = name.split('.').next().unwrap_or("");
    let shout = stem.chars().all(|c| !c.is_lowercase());
    name.contains(' ') || (stem.starts_with(char::is_uppercase) && !shout && !KNOWN.iter().any(|k| stem.to_lowercase().starts_with(k)))
}

/// Whether a path without a leading slash belongs to a program (`icons/hicolor/x.png`, `qrc:/images/x.svg`).
fn of_a_program(path: &str) -> bool {
    let first = path.trim_start_matches("./").trim_start_matches('/').split('/').next().unwrap_or("").to_lowercase();
    first.ends_with("qrc:") || PROGRAMS.contains(&first.trim_end_matches(|c: char| c.is_ascii_digit())) || PROGRAMS.contains(&first.replace(|c: char| c.is_ascii_digit(), "#").as_str())
}

/// Words of log lines around a file name: a name with spaces starts after the last of them.
pub const AROUND: &[&str] = &[
    "a", "about", "access", "added", "after", "again", "all", "already", "an", "and/or", "are", "as", "at", "attachment", "attaching", "backup", "because", "been", "before", "but", "by", "can't", "cannot", "checksum", "close", "closed", "convert", "converted", "copied", "copy", "corrupt", "could", "couldn't", "create", "created", "delete", "deleted", "did", "document", "does", "doesn't", "download", "downloaded", "duplicate", "during", "empty", "error", "exists", "export", "exported", "failed", "failure", "fetch", "file", "files", "finished", "for", "found", "from", "has", "have", "ignored", "image", "import", "imported", "in", "index", "indexed", "info", "input",
    "into", "invalid", "is", "job", "load", "loaded", "missing", "move", "moved", "movie", "new", "no", "not", "of", "on", "open", "opened", "output", "page", "parse", "path", "photo", "picture", "play", "played", "print", "printed", "read", "received", "remove", "removed", "rename", "renamed", "save", "saved", "scan", "scanned", "send", "sent",
    "skip", "skipped", "song", "source", "stat", "started", "see", "view", "locate", "resolve", "handle", "process", "processed", "convert-to", "get", "got", "put", "extract", "extracted", "called", "named", "size", "damaged", "locked", "syncing", "target", "than", "thumbnail", "to", "track", "transfer", "trash", "trashed", "unable", "unreadable", "unsupported", "upload", "uploaded", "using", "video", "warning", "was", "while", "with", "write", "written", "wrote",
];

/// Where the unquoted name that ends at `end` starts, looking back no further than `from`. Names hold spaces, so
/// the words before it belong to it up to a word of the sentence. Only for files that are surely people's own; else
/// (and for a sentence word) the name is the one word.
fn start_of(t: &str, from: usize, end: usize, kind: Type) -> usize {
    let stop = |c: char| c.is_whitespace() || "\"'`=<|\u{201c}\u{201d}\u{2018}\u{2019}\u{ab}\u{bb}".contains(c);
    let word_start = |to: usize| t[from..to].char_indices().rev().find(|&(_, c)| stop(c)).map_or(from, |(i, c)| from + i + c.len_utf8());
    let mut start = word_start(end);
    let whole = |w: &str| w.starts_with(['/', '~']) || w.contains("://") || w.contains(":\\");
    let complete = whole(&t[start..end]);
    for _ in 0..if complete { 0 } else { 8 } {
        let Some(head) = t[from..start].strip_suffix(' ') else { break };
        let to = from + head.len();
        let w0 = word_start(to);
        let w = &t[w0..to];
        let plain = w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        let verb = plain.len() > 4 && plain.ends_with("ing") && w.starts_with(char::is_uppercase) && !w.contains('/');
        let slash = w.contains(['/', '\\']) && !w.ends_with(':');
        // `[Holiday plans.pdf]`: the bracket is the sentence's.
        if let Some(open) = w.strip_prefix(['[', '(']).filter(|o| !o.is_empty() && !o.contains([']', ')', ':', ',']) && !t[start..end].contains([']', ')'])) {
            start = to - open.len();
            break;
        }
        if w.is_empty() || w.ends_with([':', ',', ';', ']']) || w.starts_with(['[', '-']) && w.len() > 1 || verb || (AROUND.contains(&plain.as_str()) && !slash) || w.contains("removed]") {
            break;
        }
        // Whose name it is cannot be told for files programs have too: only words with a capital, or a folder.
        if kind == Type::Shared && !slash && !w.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit()) {
            break;
        }
        start = w0;
        if slash {
            // `/mnt/My Drive/x y.pdf`: the path starts at the word with the first slash; one more may stand before it.
            if whole(w) || w.starts_with('.') {
                break;
            }
        }
    }
    // An opening bracket belongs to the sentence unless it closes inside the name.
    while t[start..end].starts_with(['(', '[']) && !t[start..end].contains([')', ']']) {
        start += 1;
    }
    start
}

/// First words of a quoted text that is a sentence and no name.
const SAYS: &[&str] = &[
    "cannot", "can't", "could", "couldn't", "unable", "failed", "error", "warning", "opening", "reading", "loading", "saving", "writing", "printing", "copying", "moving", "deleting", "removing", "renaming", "converting", "uploading", "downloading", "processing", "parsing", "importing", "exporting", "indexing", "scanning", "sending", "receiving", "playing", "extracting", "creating", "closing", "accessing", "rendering",
    "generating", "decoding", "checking", "skipping", "ignoring",
];
/// Words behind a name with which a sentence goes on.
const GOES_ON: &[&str] = &["is", "was", "has", "had", "are", "were", "not", "failed", "could", "couldn't", "cannot", "can't", "does", "doesn't", "did", "didn't", "will", "exists", "missing", "because", "already", "skipped", "timed", "denied", "contains", "changed", "needs", "must"];
/// Words that stand between the start of such a sentence and the name in it, besides `AROUND`.
const BETWEEN: &[&str] = &["the", "this", "that", "render", "decode", "pages", "line", "document", "file", "user", "program", "unlink", "lstat", "chdir", "mkdir"];

/// Whether the quoted text from `from` to `to`, with a document's name that ends at `end`, is a sentence about it.
fn is_sentence(l: &str, from: usize, end: usize, to: usize) -> bool {
    let plain = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    let first = l[from..end].split_whitespace().next().map(plain).unwrap_or_default();
    // `okular: cannot open x.pdf`
    let second = l[from..end].split_whitespace().nth(1).map(plain).unwrap_or_default();
    let after = l[end..to].trim_start_matches(|c: char| c == '\\' || !c.is_alphanumeric() && !c.is_whitespace() && !":;,-(".contains(c));
    let says = |w: &str| SAYS.contains(&w);
    says(&first) || (says(&second) && l[from..end].split_whitespace().next().is_some_and(|w| w.ends_with(':'))) || after.starts_with([':', ';', ',']) || after.split_whitespace().next().is_some_and(|w| GOES_ON.contains(&plain(w).as_str()))
}

/// Where the name that ends at `end` starts in a sentence that starts at `from`: at the first word that is none of the
/// usual ones, so more is taken out than the name when the sentence has other words.
fn after_the_words(l: &str, from: usize, end: usize) -> usize {
    let mut at = from;
    loop {
        at += l[at..end].len() - l[at..end].trim_start_matches(|c: char| c == ' ' || c == '\\' || c == '(' || OPENING.contains(c)).len();
        // What this scrubber put in.
        if let Some(z) = l[at..end].strip_prefix('[').and_then(|r| r.find("removed]").filter(|&z| !r[..z].contains(']'))) {
            at += 1 + z + "removed]".len();
            continue;
        }
        let Some((w, rest)) = l[at..end].split_once(' ') else { return at };
        let plain = w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        let next = rest.split(' ').next().unwrap_or("").to_lowercase();
        let known = |w: &str| AROUND.contains(&w) || SAYS.contains(&w) || BETWEEN.contains(&w);
        let number = !plain.is_empty() && plain.bytes().all(|b| b.is_ascii_digit()) && ["of", "from", "in"].contains(&next.as_str());
        let program = w.ends_with(':') && SAYS.contains(&next.as_str());
        if w.contains(['/', '~']) || !(known(&plain) || number || program || w.is_empty()) {
            return at;
        }
        at += w.len();
    }
}

/// What a path or name with a document at its end is shown as: a folder path keeps two folders, any other name goes.
fn shown(path: &str) -> String {
    if let Some(at) = path.find("://") {
        // A web address keeps its host. (`file:///x` is a path.)
        let host = path[at + 3..].find('/').map(|i| at + 3 + i);
        if let Some(h) = host.filter(|&h| h > at + 3) {
            return format!("{}/\u{2026}", &path[..h]);
        }
    }
    if let Some(at) = path.find(":\\") {
        // `Z:\work\Acme\offer 3.docx`, also with doubled backslashes: two folders, as `cut_deep_paths` keeps.
        let (mut end, mut seen, mut after) = (at + 1, 0, false);
        for (i, c) in path[at + 1..].char_indices() {
            if c != '\\' {
                after = false;
                continue;
            }
            end = at + 2 + i;
            seen += i32::from(!after);
            after = true;
            if seen == 3 && !path[end..].starts_with('\\') {
                break;
            }
        }
        return format!("{}\u{2026}", &path[..end]);
    }
    let lead = if let Some(i) = path.find(":///") { i + 4 } else { usize::from(path.starts_with('/')) };
    if lead == 0 {
        return FILE.to_string();
    }
    let parts: Vec<&str> = path[lead..].split('/').collect();
    let keep = parts.len().saturating_sub(1).min(2);
    if keep == 0 { format!("{}{FILE}", &path[..lead]) } else { format!("{}{}/\u{2026}", &path[..lead], parts[..keep].join("/")) }
}

/// Paths under a home folder have their own rule, which keeps the first folder.
fn at_home(path: &str) -> bool {
    let p = path.find("://").map_or(path, |i| &path[i + 3..]);
    p.starts_with("~/") || p.starts_with("/home/")
}

/// Names of folders under `/mnt` and `/srv`, and of drives, that say nothing about a person, also with a number.
const PLAIN: &[&str] = &["data", "game", "games", "backup", "backups", "nas", "media", "storage", "disk", "disks", "drive", "drives", "usb", "ssd", "hdd", "share", "shares", "files", "steam", "www", "samba", "nfs", "http", "ftp"];
/// The same for the labels an installer gives, and the folders a drive without a name gets.
const PLAIN_LABELS: &[&str] = &["efi", "esp", "boot", "root", "home", "swap", "system", "cdrom", "dvd", "floppy", "sr", "zram"];

fn is_plain(name: &str, more: &[&str]) -> bool {
    let low = name.to_lowercase().replace("<n>", "");
    let stem = low.trim_end_matches(|c: char| c.is_ascii_digit() || " -_.".contains(c));
    stem.is_empty() || PLAIN.contains(&stem) || more.contains(&stem) || low.contains("[folder]") || low.starts_with(['[', '\u{2026}'])
}

/// Where the folder's name at the start of `rest` ends. `closer`: the sign that ends the path when it stands in quotes
/// or brackets; else a name with spaces goes on over words with a capital, and up to the next slash.
fn folder_end(rest: &str, closer: Option<usize>) -> usize {
    if let Some(z) = closer {
        return rest[..z].find('/').unwrap_or(z);
    }
    // A word of the path: `Anna's` is one, `anna:/data` and `anna,rw` are a folder and something else.
    let word_end = |s: &str| {
        let ends = |i: usize, c: char| {
            let next = &s[i + c.len_utf8()..];
            match c {
                '\'' => !next.starts_with(char::is_alphanumeric),
                ':' => next.starts_with('/'),
                ',' => ["rw", "ro", "no", "defaults", "relatime"].iter().any(|o| next.starts_with(o)) || next.split([',', ' ']).next().is_some_and(|o| o.contains('=')),
                '<' => !next.starts_with("n>"),
                '>' => !s[..i].ends_with("<n"),
                _ => c.is_whitespace() || "/\"`|".contains(c),
            }
        };
        s.char_indices().find(|&(i, c)| ends(i, c)).map_or(s.len(), |(i, _)| i)
    };
    let mut end = word_end(rest);
    if rest[end..].starts_with('/') {
        return end;
    }
    let plain = is_plain(rest[..end].trim_end_matches(|c: char| ".:,;)".contains(c)), &[]);
    let mut at = end;
    while let Some(w) = rest[at..].strip_prefix(' ').filter(|_| !rest[..at].ends_with([':', ',', ';', ')', '.'])) {
        let n = word_end(w);
        if n == 0 || w.starts_with(['[', '(', '-', '=']) {
            break;
        }
        at += 1 + n;
        if rest[at..].starts_with('/') {
            return at;
        }
        if plain || !w.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit()) {
            break;
        }
        end = at;
    }
    rest[..end].trim_end_matches(|c: char| ".:,;)".contains(c)).len()
}

/// The first folder under `/mnt` and `/srv`, drive labels and mount units: people call those after themselves or after
/// what is in them, so only common words stay.
pub fn cut_folders(l: &str) -> String {
    let p = patterns();
    let mut t = String::with_capacity(l.len());
    let mut last = 0;
    for m in p.mounted.captures_iter(l).filter_map(|c| c.get(1)) {
        if m.start() < last {
            continue;
        }
        let (before, rest) = (l[..m.start()].chars().next_back(), &l[m.end()..]);
        let closer = before.and_then(|c| match c {
            '(' => rest.find(')'),
            '[' => rest.find(']'),
            c if OPENING.contains(c) => quote_end(&l[..m.start()], rest, c).filter(|_| c.is_ascii()).or_else(|| quote_closes(rest, c)),
            _ => None,
        });
        let end = folder_end(rest, closer);
        if end > 0 && !is_plain(&rest[..end], &[]) {
            t.push_str(&l[last..m.end()]);
            t.push_str(FOLDER);
            last = m.end() + end;
        }
    }
    t.push_str(&l[last..]);
    for re in &p.labels {
        t = replace_along(&t, FOLDER, |l, at| {
            let v = re.captures_at(l, at)?.iter().skip(1).flatten().next()?;
            // In a unit's name `-` stands for the slash: the first folder counts.
            let first = if v.as_str().contains("\\x") || l[v.end()..].starts_with('.') { v.as_str().split('-').next().unwrap_or("") } else { v.as_str() };
            Some(if is_plain(first, PLAIN_LABELS) { Err(v.end()) } else { Ok((v.start(), v.end())) })
        });
    }
    t
}

/// `l` without the names of people's own files.
pub fn cut_files(l: &str) -> String {
    let mut out = String::with_capacity(l.len());
    let mut last = 0;
    let mut at = 0;
    // Behind the last closing quote: where the next one can open.
    let mut open = 0;
    // The last quoted sentence: where it starts and ends.
    let mut sentence = (0, 0);
    while let Some((dot, end, kind)) = next_end(l, at) {
        at = end;
        if dot < last {
            continue;
        }
        // Inside quotes: from quote to quote, also with a program's name after it (`x.pdf - Viewer`). When they hold a
        // sentence, the quotes inside it count.
        let mut quotes = quoted_around(l, last.max(open), dot);
        while let Some((from, to, _)) = quotes.filter(|q| is_sentence(l, q.0, end, q.1)) {
            sentence = (from, to);
            quotes = quoted_around(l, from, dot);
        }
        if let Some((from, to, past)) = quotes {
            let inner = &l[from..to];
            let whole = kind == Type::Own || l[end..to].trim().is_empty();
            if whole && !at_home(inner) && !(kind == Type::Shared && of_a_program(inner)) {
                out.push_str(&l[last..from]);
                out.push_str(&shown(inner));
                last = to;
                at = to;
                open = past;
                continue;
            }
            if whole {
                continue;
            }
        }
        let in_sentence = dot < sentence.1 && (kind == Type::Own || l[end..sentence.1].trim().is_empty());
        let from = if in_sentence { after_the_words(l, last.max(sentence.0), end) } else { start_of(l, last, end, kind) };
        let name = &l[from..end];
        let path = name.contains('/');
        // A file called after its own checksum says nothing.
        let word = name.rsplit(' ').next().unwrap_or(name);
        let sum = word.starts_with("hex>") || word.bytes().take_while(u8::is_ascii_hexdigit).count() >= 16;
        if sum || at_home(name) || name.contains("removed]") || (kind == Type::Shared && (if path { of_a_program(name) } else { !in_sentence && !own_name(name) })) {
            continue;
        }
        out.push_str(&l[last..from]);
        out.push_str(&shown(name));
        last = end;
    }
    out.push_str(&l[last..]);
    patterns().title.replace_all(&out, |c: &regex::Captures| {
        let v = &c[0][c[1].len()..];
        if v.contains("removed]") || v[1..].starts_with(['/', '~']) { c[0].to_string() } else { format!("{}{}{FILE}{}", &c[1], &v[..1], &v[..1]) }
    }).into_owned()
}

/// The text between the quotes that stand around `dot`, not before `from`: its start, its end, and the place behind the
/// closing quote.
fn quoted_around(l: &str, from: usize, dot: usize) -> Option<(usize, usize, usize)> {
    let mut at = from;
    while let Some((i, q)) = l[at..dot].char_indices().find(|(_, c)| OPENING.contains(*c)).map(|(i, c)| (at + i, c)) {
        let inner = i + q.len_utf8();
        // An apostrophe in a word opens nothing.
        if q == '\'' && l[..i].chars().next_back().is_some_and(char::is_alphanumeric) {
            at = inner;
            continue;
        }
        let plain = q.is_ascii();
        let close = if plain { quote_end(&l[..inner], &l[inner..], q) } else { quote_closes(&l[inner..], q) };
        let end = inner + close?;
        let past = end + l[end..].chars().next().map_or(0, char::len_utf8);
        if end > dot {
            // `\"`: the backslash belongs to the quote.
            return Some((inner, end - usize::from(plain && l[inner..end].ends_with('\\')), past));
        }
        at = past;
    }
    None
}
