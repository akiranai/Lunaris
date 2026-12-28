//! Following the desktop shell's look. Reads the shell's settings file (never
//! writes it) and maps its palette onto the handful of colour roles Lunaris uses.

use crate::paths::Paths;
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Theme {
    pub bg: String,
    pub bg_glow: String,
    pub panel: String,
    pub text: String,
    pub muted: String,
    pub accent: String,
    pub series: [String; 6],
    pub font_serif: String,
    pub font_sans: String,
    pub font_mono: String,
}

/// The built-in Observatory look.
pub fn builtin() -> Theme {
    let s = |x: &str| x.to_string();
    Theme {
        bg: s("#060818"),
        bg_glow: s("#141d44"),
        panel: s("#0c1230"),
        text: s("#f5ede4"),
        muted: s("#9985bd"),
        accent: s("#e2b96a"),
        series: ["#e2b96a", "#b0adff", "#7fdcb0", "#d4899a", "#8fd0ff", "#6abfbf"].map(s),
        font_serif: s("DM Serif Display"),
        font_sans: s("DM Sans"),
        font_mono: s("DM Mono"),
    }
}

/// `#rgb` or `#rrggbb`, nothing else (no alpha: the contrast check must see the real colour).
fn parse_hex(c: &str) -> Option<(u8, u8, u8)> {
    let h = c.strip_prefix('#')?;
    if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |s: &str| u8::from_str_radix(s, 16).ok();
    match h.len() {
        3 => {
            let d = |i: usize| byte(&h[i..=i]).map(|v| v * 17);
            Some((d(0)?, d(1)?, d(2)?))
        }
        6 => Some((byte(&h[0..2])?, byte(&h[2..4])?, byte(&h[4..6])?)),
        _ => None,
    }
}

fn luminance((r, g, b): (u8, u8, u8)) -> f64 {
    let ch = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
}

/// WCAG contrast ratio between two colours (1.0 to 21.0). An unreadable
/// colour counts as no contrast at all.
pub fn contrast(a: &str, b: &str) -> f64 {
    let (Some(a), Some(b)) = (parse_hex(a), parse_hex(b)) else {
        return 1.0;
    };
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// A colour exactly as the renderer will accept it, or None.
fn colour(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?;
    parse_hex(s).map(|_| s.to_string())
}

/// A font family name that is safe to hand to CSS: letters, digits, spaces and `-_.+`.
fn font(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?.trim();
    let ok = !s.is_empty() && s.len() <= 60 && s.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '+'));
    ok.then(|| s.to_string())
}

/// The colour tokens the shell currently applies: the active theme-mode
/// palette's overrides, or none (the shell then uses its own built-in values).
fn tokens(json: &Value) -> Option<&serde_json::Map<String, Value>> {
    if let Some(m) = json.get("paletteTokens").and_then(Value::as_object) {
        if !m.is_empty() {
            return Some(m);
        }
    }
    let name = json.get("activePalette")?.as_str()?;
    let p = json.get("palettes")?.as_array()?.iter().find(|p| p.get("name").and_then(Value::as_str) == Some(name))?;
    if p.get("mode").and_then(Value::as_str) != Some("theme") {
        return None;
    }
    p.get("tokens")?.as_object()
}

/// 70 % of `a` over `b`, as `#rrggbb`: as light as the look's own small words (#a5a9c6), which stand on the sky too.
fn mix(a: &str, b: &str) -> Option<String> {
    let (a, b) = (parse_hex(a)?, parse_hex(b)?);
    let m = |x: u8, y: u8| (f64::from(x) * 0.7 + f64::from(y) * 0.3).round() as u8;
    Some(format!("#{:02x}{:02x}{:02x}", m(a.0, b.0), m(a.1, b.1), m(a.2, b.2)))
}

/// Maps the shell's settings onto a theme. Each field falls back to the
/// built-in value on its own. A palette whose text or accent would be hard to
/// read on its background is not used at all.
///
/// Mapping: void is the background, indigo the glow, midnight the panels,
/// moonstone the text, `accent` the accent; the chart colours are gold,
/// magenta, aurora, rose, cyan and teal; muted text is the text colour mixed
/// into the background (only when the palette overrides colours). Fonts come
/// from `fontSerif`, `fontSans`, `fontMono`.
pub fn from_selene(json: &Value) -> Option<Theme> {
    json.as_object()?;
    let mut t = builtin();
    let toks = tokens(json);
    let tok = |k: &str| colour(toks.and_then(|m| m.get(k)));
    let set = |dst: &mut String, v: Option<String>| {
        if let Some(v) = v {
            *dst = v;
        }
    };
    set(&mut t.bg, tok("void"));
    set(&mut t.bg_glow, tok("indigo"));
    set(&mut t.panel, tok("midnight"));
    set(&mut t.text, tok("moonstone"));
    set(&mut t.accent, colour(json.get("accent")));
    for (i, k) in ["gold", "magenta", "aurora", "rose", "cyan", "teal"].iter().enumerate() {
        set(&mut t.series[i], tok(k));
    }
    if toks.is_some() {
        if let Some(m) = mix(&t.text, &t.bg) {
            t.muted = m;
        }
    }
    set(&mut t.font_serif, font(json.get("fontSerif")));
    set(&mut t.font_sans, font(json.get("fontSans")));
    set(&mut t.font_mono, font(json.get("fontMono")));
    if contrast(&t.text, &t.bg) < 4.5 || contrast(&t.accent, &t.bg) < 3.0 {
        return None;
    }
    Some(t)
}

/// Where the shell keeps its settings (next to Lunaris's own config folder).
pub fn selene_file(p: &Paths) -> PathBuf {
    p.config_dir.parent().map_or_else(|| p.home.join(".config"), Path::to_path_buf).join("selene/selene.json")
}

/// At most 1 MiB of a regular file; None for anything else (folder, pipe, missing, too big).
fn read_bounded(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    const MAX: u64 = 1 << 20;
    let f = std::fs::File::open(path).ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    f.take(MAX + 1).read_to_end(&mut buf).ok()?;
    (buf.len() as u64 <= MAX).then_some(buf)
}

/// The shell's theme, or the built-in one when the file is missing, unreadable or unusable.
pub fn load(p: &Paths) -> Theme {
    let Some(bytes) = read_bounded(&selene_file(p)) else {
        return builtin();
    };
    serde_json::from_slice::<Value>(&bytes).ok().and_then(|j| from_selene(&j)).unwrap_or_else(builtin)
}

/// Change marker for a file: time of last write and size, so a rewrite that
/// lands in the same clock tick but has a different length is still noticed.
fn file_stamp(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// Re-reads the shell's file when it changes (checked every 3 s) and calls
/// `on_change` with the new theme. `also` is called at every look, for what else
/// the shell may have changed. Runs forever on its own thread.
pub fn watch(p: Paths, on_change: impl Fn(&Theme) + Send + 'static, mut also: impl FnMut() + Send + 'static) {
    std::thread::spawn(move || {
        let file = selene_file(&p);
        let stamp = || file_stamp(&file);
        let (mut seen, mut last) = (stamp(), load(&p));
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3));
            also();
            let now = stamp();
            if now == seen {
                continue;
            }
            seen = now;
            let t = load(&p);
            if t != last {
                on_change(&t);
                last = t;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn minimal() -> Value {
        json!({
            "accent": "#44aa88",
            "activePalette": "Dusk",
            "fontSerif": "Test Serif", "fontSans": "Test Sans", "fontMono": "Test Mono",
            "paletteTokens": {},
            "palettes": [{"name": "Dusk", "mode": "theme", "accent": "#44aa88", "tokens": {
                "void": "#101018", "indigo": "#202030", "midnight": "#181828", "moonstone": "#eeeeee",
                "gold": "#aa8844", "magenta": "#aa44aa", "aurora": "#44aa44", "rose": "#aa4466", "cyan": "#44aaee", "teal": "#44aaaa"
            }}]
        })
    }

    #[test]
    fn builtin_matches_constants() {
        let t = builtin();
        assert_eq!((t.bg.as_str(), t.bg_glow.as_str(), t.panel.as_str()), ("#060818", "#141d44", "#0c1230"));
        assert_eq!((t.text.as_str(), t.muted.as_str(), t.accent.as_str()), ("#f5ede4", "#9985bd", "#e2b96a"));
        assert_eq!(t.series.join(" "), "#e2b96a #b0adff #7fdcb0 #d4899a #8fd0ff #6abfbf");
        assert_eq!((t.font_serif.as_str(), t.font_sans.as_str()), ("DM Serif Display", "DM Sans"));
        assert!(contrast(&t.text, &t.bg) >= 4.5 && contrast(&t.accent, &t.bg) >= 3.0);
    }

    #[test]
    fn maps_minimal_selene_file() {
        let t = from_selene(&minimal()).unwrap();
        assert_eq!((t.bg.as_str(), t.bg_glow.as_str(), t.panel.as_str(), t.text.as_str()), ("#101018", "#202030", "#181828", "#eeeeee"));
        assert_eq!(t.accent, "#44aa88");
        assert_eq!(t.series.join(" "), "#aa8844 #aa44aa #44aa44 #aa4466 #44aaee #44aaaa");
        assert_eq!((t.font_serif.as_str(), t.font_sans.as_str(), t.font_mono.as_str()), ("Test Serif", "Test Sans", "Test Mono"));
        assert_ne!(t.muted, builtin().muted);
        assert!(contrast(&t.muted, &t.bg) > 3.0);
    }

    /// They stand straight on the sky: a palette must not make them darker than the look's own (#a5a9c6 on #0b0e20).
    #[test]
    fn small_words_of_a_palette_are_as_light_as_the_own() {
        let own = contrast("#a5a9c6", "#0b0e20");
        for (void, moonstone) in [("#060818", "#f5ede4"), ("#0a0a16", "#f4eefb"), ("#140a0c", "#f6e9e3"), ("#05101a", "#e8f2f8"), ("#04120c", "#eefaf0")] {
            let t = from_selene(&json!({"paletteTokens": {"void": void, "moonstone": moonstone, "crystal": "#e65b5b"}})).unwrap();
            let c = contrast(&t.muted, &t.bg);
            assert!(c > own * 0.94 && c < contrast(&t.text, &t.bg) * 0.75, "{void} {moonstone}: {} has {c:.2}, the own {own:.2}", t.muted);
        }
    }

    #[test]
    fn applied_tokens_win_over_palette_list() {
        let mut j = minimal();
        j["paletteTokens"] = json!({"void": "#000000"});
        assert_eq!(from_selene(&j).unwrap().bg, "#000000");
    }

    #[test]
    fn missing_keys_fall_back_per_field() {
        let b = builtin();
        let t = from_selene(&json!({"accent": "#44aa88"})).unwrap();
        assert_eq!(t.accent, "#44aa88");
        assert_eq!((t.bg.clone(), t.text.clone(), t.muted.clone(), t.series.clone(), t.font_sans.clone()), (b.bg.clone(), b.text.clone(), b.muted.clone(), b.series.clone(), b.font_sans.clone()));
        let mut j = minimal();
        j["palettes"][0]["tokens"].as_object_mut().unwrap().remove("void");
        j["fontSans"] = json!("Bad\"; x{");
        let t = from_selene(&j).unwrap();
        assert_eq!(t.bg, b.bg);
        assert_eq!(t.panel, "#181828");
        assert_eq!(t.font_sans, b.font_sans);
        j["accent"] = json!("red");
        assert_eq!(from_selene(&j).unwrap().accent, b.accent);
    }

    #[test]
    fn low_contrast_theme_rejected() {
        let mut j = minimal();
        j["palettes"][0]["tokens"]["moonstone"] = json!("#181820");
        assert!(from_selene(&j).is_none());
        let mut j = minimal();
        j["accent"] = json!("#101020");
        assert!(from_selene(&j).is_none());
    }

    #[test]
    fn garbage_file_gives_builtin() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        assert_eq!(load(&p), builtin());
        let f = selene_file(&p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        for text in ["{not json", "[1,2]", "null", ""] {
            std::fs::write(&f, text).unwrap();
            assert_eq!(load(&p), builtin(), "{text}");
        }
        std::fs::write(&f, serde_json::to_vec(&minimal()).unwrap()).unwrap();
        assert_eq!(load(&p).bg, "#101018");
        assert!(from_selene(&json!("text")).is_none());
    }

    #[test]
    fn oversized_file_and_folder_give_builtin() {
        let d = tempfile::tempdir().unwrap();
        let p = Paths::under(d.path());
        let f = selene_file(&p);
        std::fs::create_dir_all(&f).unwrap(); // a folder where the file should be
        assert_eq!(load(&p), builtin());
        std::fs::remove_dir(&f).unwrap();
        let pad = " ".repeat(1 << 20);
        std::fs::write(&f, format!("{{\"accent\":\"#44aa88\"{pad}}}")).unwrap();
        assert_eq!(load(&p), builtin());
        std::fs::write(&f, r##"{"accent":"#44aa88"}"##).unwrap();
        assert_eq!(load(&p).accent, "#44aa88");
    }

    #[test]
    fn stamp_changes_with_size_even_when_the_time_is_the_same() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("t.json");
        std::fs::write(&f, "{}").unwrap();
        let t = std::fs::metadata(&f).unwrap().modified().unwrap();
        let a = file_stamp(&f).unwrap();
        std::fs::write(&f, "{\"a\":1}").unwrap();
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(t).unwrap();
        let b = file_stamp(&f).unwrap();
        assert_eq!(a.0, b.0, "same modification time");
        assert_ne!(a, b);
        assert_eq!(file_stamp(&d.path().join("missing")), None);
    }

    #[test]
    fn contrast_black_white_is_21() {
        assert!((contrast("#000000", "#ffffff") - 21.0).abs() < 1e-9);
        assert!((contrast("#fff", "#000") - 21.0).abs() < 1e-9);
        assert!((contrast("#123456", "#123456") - 1.0).abs() < 1e-9);
        assert_eq!(contrast("nope", "#ffffff"), 1.0);
        assert_eq!(contrast("#000000ff", "#ffffff"), 1.0);
    }

    #[test]
    fn hex_validation() {
        for ok in ["#abc", "#aabbcc"] {
            assert!(parse_hex(ok).is_some(), "{ok}");
        }
        for bad in ["#aabbccdd", "abc", "#abcd", "#ggg", "#é12", "rgb(1,2,3)", "#aabbcc;x", ""] {
            assert!(parse_hex(bad).is_none(), "{bad}");
        }
    }
}
