//! Mini mode: a second, small window with the four dials. It is made when asked for
//! (tray menu, the Overview's button, Ctrl+M) and closed again when the owner closes it;
//! it never opens by itself and holds no sampler of its own: it listens to the same
//! `sample` events as the main window.
//!
//! The decisions (which windows count as "showing", who gets the readings, the window
//! rule text) are plain functions and a small state, tested without a window.
//!
//! The two views (four dials, the moon) are two windows with their own title and size, because a
//! tiling compositor ignores the size a floating window asks for: the owner's window rules give
//! each title its size. Switching the view opens the other window first, then closes this one,
//! so "mini mode is on" never drops to off in between.

use crate::advice::AutoFormat;
use std::sync::Mutex;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

pub const LABEL: &str = "mini";
/// The moon view's window.
pub const MOON_LABEL: &str = "mini-moon";
/// Every mini window (only one is open at a time, except for a moment while switching).
pub const LABELS: [&str; 2] = [LABEL, MOON_LABEL];
/// The title a compositor rule matches (the class is the main window's too).
pub const TITLE: &str = "Lunaris mini";
/// The moon view's title, matched whole by its own rule.
pub const MOON_TITLE: &str = "Lunaris mini moon";
const WIDTH: f64 = 420.0;
const HEIGHT: f64 = 110.0;
/// The moon view: one moon with the hottest temperature under it, so a narrower, taller window.
const MOON_WIDTH: f64 = 200.0;
const MOON_HEIGHT: f64 = 156.0;

/// The window's size for a view (logical pixels).
pub fn size_for(view: crate::config::MiniView) -> (f64, f64) {
    match view {
        crate::config::MiniView::Dials => (WIDTH, HEIGHT),
        crate::config::MiniView::Moon => (MOON_WIDTH, MOON_HEIGHT),
    }
}

/// The window label and title of a view.
pub fn window_for(view: crate::config::MiniView) -> (&'static str, &'static str) {
    match view {
        crate::config::MiniView::Dials => (LABEL, TITLE),
        crate::config::MiniView::Moon => (MOON_LABEL, MOON_TITLE),
    }
}

/// The view saved in the settings (four dials when the settings cannot be read).
fn saved_view(app: &AppHandle) -> crate::config::MiniView {
    app.try_state::<std::sync::Arc<crate::hub::Shared>>()
        .map(|s| s.config.read().unwrap_or_else(|e| e.into_inner()).mini_view)
        .unwrap_or_default()
}

/// Which of the two windows are open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub main: bool,
    pub mini: bool,
    /// The main window is open and nobody can see it (`onscreen`): on a workspace that no screen shows, or behind another
    /// window in full screen. Everything rests as if it were closed, but nothing it holds is let go of.
    pub away: bool,
}

/// Where a new reading goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmitPlan {
    Nobody,
    /// Every window (the main window is showing, so it behaves as it always did).
    Everyone,
    /// Only the mini window: the hidden main window must not spend time drawing.
    MiniOnly,
}

impl Shown {
    /// Somebody can see the main window, as far as is known.
    pub fn main_seen(self) -> bool {
        self.main && !self.away
    }

    /// Whether there is a window that may ask for something. One that was just asked for before it went out of sight still
    /// gets its answer.
    pub fn open(self) -> bool {
        self.main || self.mini
    }

    /// What the main window's page is told: `shown`, `away` or `hidden`.
    pub fn word(self) -> &'static str {
        if self.main_seen() { "shown" } else if self.main { "away" } else { "hidden" }
    }

    /// The sampler runs at its quick pace while either window is on screen, and drops back to
    /// the slow hidden pace when both are out of sight.
    pub fn sampler_visible(self) -> bool {
        self.main_seen() || self.mini
    }

    pub fn emit_plan(self) -> EmitPlan {
        match (self.main_seen(), self.mini) {
            (true, _) => EmitPlan::Everyone,
            (false, true) => EmitPlan::MiniOnly,
            (false, false) => EmitPlan::Nobody,
        }
    }
}

/// The flags behind one lock. The lock is held only while the new state is handed to `apply`
/// (the sampler's flag: two atomics, nothing that calls back), so two threads cannot leave the
/// sampler with an older answer than the flags.
#[derive(Default)]
pub struct ViewState(Mutex<Shown>);

impl ViewState {
    pub fn new(main_shown: bool) -> Self {
        ViewState(Mutex::new(Shown { main: main_shown, ..Default::default() }))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shown> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn get(&self) -> Shown {
        *self.lock()
    }

    pub fn set_main(&self, v: bool, apply: impl FnOnce(Shown)) -> Shown {
        let mut g = self.lock();
        // Closed or just opened, nothing is known yet. One that was open stays where it is, seen or not.
        g.away &= v && g.main;
        g.main = v;
        apply(*g);
        *g
    }

    /// Whether the main window is out of sight while it is open. Answers whether that is new.
    pub fn set_away(&self, v: bool, apply: impl FnOnce(Shown)) -> bool {
        let mut g = self.lock();
        let new = g.main && g.away != v;
        if new {
            g.away = v;
            apply(*g);
        }
        new
    }

    pub fn set_mini(&self, v: bool, apply: impl FnOnce(Shown)) -> Shown {
        let mut g = self.lock();
        g.mini = v;
        apply(*g);
        *g
    }
}

// ---- the compositor rule shown in Settings ----

/// The window-rule text for the owner's desktop config. Lunaris only shows it.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct RuleText {
    /// "lua" or "conf" when the desktop's config was found; None when it was not (both are then shown).
    pub format: Option<&'static str>,
    /// One line per view (four dials, then the moon), joined by a line break.
    pub lua: String,
    pub conf: String,
    /// What the desktop's main config already has; None when it could not be read.
    pub status: Option<RuleStatus>,
}

pub fn rule_text(format: Option<AutoFormat>) -> RuleText {
    // Each title is matched whole, so the main window (also class "lunaris") is untouched, and
    // each view gets its own size: a tiling compositor ignores the size the window asks for.
    let views = [crate::config::MiniView::Dials, crate::config::MiniView::Moon];
    let lua = views
        .iter()
        .map(|&v| {
            let ((w, h), (label, title)) = (size_for(v), window_for(v));
            format!("hl.window_rule({{ name = \"lunaris-{label}\", match = {{ title = \"^{title}$\" }}, float = true, pin = true, no_initial_focus = true, size = \"{w} {h}\" }})")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let conf = views
        .iter()
        .map(|&v| {
            let ((w, h), (_, title)) = (size_for(v), window_for(v));
            format!("windowrule = float on, pin on, no_initial_focus on, size {w} {h}, match:title ^{title}$")
        })
        .collect::<Vec<_>>()
        .join("\n");
    RuleText { format: format.map(|f| if f == AutoFormat::Lua { "lua" } else { "conf" }), lua, conf, status: None }
}

/// What the desktop's config already says about the two mini windows (read-only, the main file only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleState {
    /// A rule for this title with a size.
    Sized,
    /// A rule for this title, but no size: the desktop decides it.
    NoSize,
    /// No rule for this title in the main config file.
    Missing,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct RuleStatus {
    pub dials: RuleState,
    pub moon: RuleState,
    /// The config pulls in other files, which are not read: a rule may be there.
    pub includes_unread: bool,
}

/// The rule parts that mention `title` (whole, as `^title$`): in Lua each `hl.window_rule(` call up
/// to its closing `})`, in the classic format each `windowrule` line. Commented-out text is skipped.
fn rule_parts(text: &str, lua: bool, title: &str) -> Vec<String> {
    let needle = format!("^{title}$");
    let mut out = Vec::new();
    if lua {
        let live: String = text.lines().map(|l| l.split("--").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
        for chunk in live.split("hl.window_rule(").skip(1) {
            let body = chunk.split("})").next().unwrap_or(chunk);
            if body.contains(&format!("\"{needle}\"")) || body.contains(&format!("'{needle}'")) {
                out.push(body.to_string());
            }
        }
    } else {
        for l in text.lines().map(|l| l.split('#').next().unwrap_or("").trim()) {
            if l.starts_with("windowrule") && l.split(',').any(|p| p.trim().strip_prefix("match:title").is_some_and(|t| t.trim() == needle)) {
                out.push(l.to_string());
            }
        }
    }
    out
}

fn state_of(parts: &[String], lua: bool) -> RuleState {
    if parts.is_empty() {
        return RuleState::Missing;
    }
    let sized = parts.iter().any(|p| {
        if lua {
            p.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == "size")
        } else {
            p.split(',').any(|e| {
                let e = e.trim();
                e.strip_prefix("windowrule").map(|r| r.trim_start().trim_start_matches('=').trim()).unwrap_or(e).starts_with("size ")
            })
        }
    });
    if sized { RuleState::Sized } else { RuleState::NoSize }
}

/// Whether the config text has a sized rule for each view's title. Pure: the caller reads the file.
pub fn rule_status(text: &str, lua: bool, includes_unread: bool) -> RuleStatus {
    RuleStatus {
        dials: state_of(&rule_parts(text, lua, TITLE), lua),
        moon: state_of(&rule_parts(text, lua, MOON_TITLE), lua),
        includes_unread,
    }
}

// ---- the window ----

fn views(app: &AppHandle) -> Option<std::sync::Arc<ViewState>> {
    app.try_state::<std::sync::Arc<ViewState>>().map(|s| s.inner().clone())
}

fn set_shown(app: &AppHandle, v: bool) {
    let sampler = app.try_state::<std::sync::Arc<crate::sampler::Sampler>>();
    let apply = |s: Shown| {
        if let Some(sp) = &sampler {
            sp.set_visible(s.sampler_visible());
        }
    };
    match views(app) {
        Some(vs) => {
            vs.set_mini(v, apply);
        }
        None => apply(Shown { mini: v, ..Default::default() }),
    }
}

/// The mini windows that exist now (by label).
fn open_labels(app: &AppHandle) -> Vec<&'static str> {
    LABELS.iter().copied().filter(|l| app.get_webview_window(l).is_some()).collect()
}

/// Whether "mini mode is on" should go off when the window `gone` is destroyed: only when no other
/// mini window is left (switching views opens the new one before the old one closes).
pub fn off_after_destroy(gone: &str, still_there: &[&str]) -> bool {
    !still_there.iter().any(|l| *l != gone)
}

pub fn is_open(app: &AppHandle) -> bool {
    LABELS.iter().any(|l| app.get_webview_window(l).is_some_and(|w| w.is_visible().unwrap_or(false)))
}

/// Builds the window of `view` (its own label, title and size). Never takes the keyboard focus on purpose.
fn build(app: &AppHandle, view: crate::config::MiniView) -> Result<(), String> {
    let (label, title) = window_for(view);
    let (width, height) = size_for(view);
    let built = WebviewWindowBuilder::new(app, label, WebviewUrl::App("mini.html".into()))
        .title(title)
        .inner_size(width, height)
        .resizable(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .transparent(true)
        .shadow(false)
        .focused(false)
        .visible(true)
        .build();
    match built {
        Ok(w) => {
            crate::engine::prefer_screen_rate(&w);
            let handle = app.clone();
            w.on_window_event(move |ev| {
                if matches!(ev, WindowEvent::Destroyed) && off_after_destroy(label, &open_labels(&handle)) {
                    set_shown(&handle, false);
                }
            });
            Ok(())
        }
        // Two asks at once: the other one made it.
        Err(_) if app.get_webview_window(label).is_some() => Ok(()),
        Err(e) => Err(format!("The small window could not be opened: {e}")),
    }
}

/// Opens the mini window in the saved view (or brings the open one back).
pub fn open(app: &AppHandle) -> Result<(), String> {
    if let Some(w) = open_labels(app).first().and_then(|l| app.get_webview_window(l)) {
        let _ = w.show();
        set_shown(app, true);
        return Ok(());
    }
    build(app, saved_view(app))?;
    set_shown(app, true);
    Ok(())
}

/// Shows `view` in place of the open mini window: the other window (title, size) is opened first,
/// then the old one is closed, so mini mode stays on throughout. Nothing when mini mode is closed
/// (the saved view is used the next time it opens) or the view is already on screen.
pub fn switch_view(app: &AppHandle, view: crate::config::MiniView) -> Result<(), String> {
    let (target, _) = window_for(view);
    let open_now = open_labels(app);
    if open_now.is_empty() {
        return Ok(());
    }
    if !open_now.contains(&target) {
        build(app, view)?;
        set_shown(app, true);
    }
    for l in open_now.into_iter().filter(|l| *l != target) {
        if let Some(w) = app.get_webview_window(l) {
            let _ = w.destroy();
        }
    }
    Ok(())
}

/// Closes (destroys) the mini window; a closed one costs nothing. Never quits the app.
pub fn close(app: &AppHandle) {
    for l in LABELS {
        if let Some(w) = app.get_webview_window(l) {
            let _ = w.destroy();
        }
    }
    set_shown(app, false);
}

pub fn toggle(app: &AppHandle) -> Result<(), String> {
    if is_open(app) {
        close(app);
        Ok(())
    } else {
        open(app)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn the_sampler_is_quick_while_either_window_shows_and_slow_when_both_are_away() {
        let s = |main, mini| Shown { main, mini, away: false }.sampler_visible();
        assert!(s(true, false));
        assert!(s(false, true));
        assert!(s(true, true));
        assert!(!s(false, false));
    }

    #[test]
    fn closing_one_window_keeps_the_sampler_quick_for_the_other() {
        let flag = AtomicBool::new(false);
        let apply = |s: Shown| flag.store(s.sampler_visible(), Ordering::SeqCst);
        let v = ViewState::new(false);
        v.set_mini(true, apply);
        assert!(flag.load(Ordering::SeqCst), "mini alone: quick");
        v.set_main(true, apply);
        v.set_mini(false, apply);
        assert!(flag.load(Ordering::SeqCst), "main still showing");
        v.set_main(false, apply);
        assert!(!flag.load(Ordering::SeqCst), "both away: slow again");
        assert_eq!(v.get(), Shown::default());
    }

    #[test]
    fn a_start_with_the_main_window_hidden_is_slow_until_something_opens() {
        assert_eq!(ViewState::new(false).get(), Shown::default());
        assert!(ViewState::new(true).get().main);
    }

    #[test]
    fn readings_go_to_everyone_while_the_main_window_shows_and_only_to_mini_otherwise() {
        assert_eq!(Shown { main: true, mini: true, away: false }.emit_plan(), EmitPlan::Everyone);
        assert_eq!(Shown { main: true, mini: false, away: false }.emit_plan(), EmitPlan::Everyone);
        assert_eq!(Shown { main: false, mini: true, away: false }.emit_plan(), EmitPlan::MiniOnly);
        assert_eq!(Shown { main: false, mini: false, away: false }.emit_plan(), EmitPlan::Nobody);
    }

    #[test]
    fn a_main_window_nobody_can_see_costs_what_a_closed_one_does() {
        let flag = AtomicBool::new(true);
        let apply = |s: Shown| flag.store(s.sampler_visible(), Ordering::SeqCst);
        let quick = || flag.load(Ordering::SeqCst);
        let v = ViewState::new(true);
        assert!(v.set_away(true, apply) && !quick());
        assert_eq!((v.get().word(), v.get().emit_plan(), v.get().open()), ("away", EmitPlan::Nobody, true));
        assert!(!v.set_away(true, apply), "told once");
        // The mini window has its own life.
        v.set_mini(true, apply);
        assert_eq!((quick(), v.get().emit_plan(), v.get().word()), (true, EmitPlan::MiniOnly, "away"));
        v.set_mini(false, apply);
        // Asked for from the tray while it is on another workspace: only the desktop knows whether it can be seen now.
        assert_eq!(v.set_main(true, apply).word(), "away");
        assert!(v.set_away(false, apply) && quick());
        assert_eq!((v.get().word(), v.get().emit_plan()), ("shown", EmitPlan::Everyone));
        // Closed while out of sight, and opened again: seen until something else is known.
        v.set_away(true, apply);
        assert_eq!(v.set_main(false, apply).word(), "hidden");
        assert!(!v.set_away(true, apply) && !v.set_away(false, apply), "a closed window is closed");
        assert_eq!(v.set_main(true, apply).word(), "shown");
        assert!(quick());
    }

    #[test]
    fn the_rule_matches_the_title_only_and_never_the_whole_class() {
        let r = rule_text(Some(AutoFormat::Lua));
        assert_eq!(r.format, Some("lua"));
        assert!(r.lua.starts_with("hl.window_rule({"));
        assert!(r.lua.contains("title = \"^Lunaris mini$\""));
        assert!(!r.lua.contains("class"), "the main window shares the class");
        for word in ["float = true", "pin = true", "no_initial_focus = true"] {
            assert!(r.lua.contains(word), "{word}");
        }
        assert!(r.conf.contains("match:title ^Lunaris mini$"));
        for word in ["float on", "pin on", "no_initial_focus on"] {
            assert!(r.conf.contains(word), "{word}");
        }
        assert_eq!(rule_text(Some(AutoFormat::Conf)).format, Some("conf"));
        assert_eq!(rule_text(None).format, None);
    }

    #[test]
    fn there_is_one_rule_per_view_each_with_that_views_title_and_size() {
        use crate::config::MiniView;
        let r = rule_text(Some(AutoFormat::Lua));
        let lua: Vec<&str> = r.lua.lines().collect();
        let conf: Vec<&str> = r.conf.lines().collect();
        assert_eq!((lua.len(), conf.len()), (2, 2));
        for (i, v) in [MiniView::Dials, MiniView::Moon].into_iter().enumerate() {
            let (w, h) = size_for(v);
            let (_, title) = window_for(v);
            assert!(lua[i].contains(&format!("title = \"^{title}$\"")), "{}", lua[i]);
            assert!(lua[i].contains(&format!("size = \"{w} {h}\"")), "{}", lua[i]);
            assert!(lua[i].ends_with(" })"));
            assert!(conf[i].contains(&format!("size {w} {h},")), "{}", conf[i]);
            assert!(conf[i].ends_with(&format!("match:title ^{title}$")), "{}", conf[i]);
        }
        assert_eq!(lua[0], "hl.window_rule({ name = \"lunaris-mini\", match = { title = \"^Lunaris mini$\" }, float = true, pin = true, no_initial_focus = true, size = \"420 110\" })");
        assert_eq!(lua[1], "hl.window_rule({ name = \"lunaris-mini-moon\", match = { title = \"^Lunaris mini moon$\" }, float = true, pin = true, no_initial_focus = true, size = \"200 156\" })");
        assert_eq!(conf[0], "windowrule = float on, pin on, no_initial_focus on, size 420 110, match:title ^Lunaris mini$");
        // Every line's own check finds itself sized.
        let s = rule_status(&r.lua, true, false);
        assert_eq!((s.dials, s.moon), (RuleState::Sized, RuleState::Sized));
        let s = rule_status(&r.conf, false, false);
        assert_eq!((s.dials, s.moon), (RuleState::Sized, RuleState::Sized));
    }

    #[test]
    fn the_config_check_tells_a_missing_rule_from_one_without_a_size() {
        let old_lua = "-- mini\nhl.window_rule({\n    name = \"lunaris-mini\",\n    match = { title = \"^Lunaris mini$\" },\n    float = true,\n})\n";
        let s = rule_status(old_lua, true, false);
        assert_eq!((s.dials, s.moon), (RuleState::NoSize, RuleState::Missing));
        let sized = "hl.window_rule({\n    match  = { title = \"^Lunaris mini$\" },\n    size   = \"420 110\",\n})\nhl.window_rule({ match = { title = '^Lunaris mini moon$' }, float = true })";
        let s = rule_status(sized, true, true);
        assert_eq!((s.dials, s.moon, s.includes_unread), (RuleState::Sized, RuleState::NoSize, true));
        // Commented out does not count; a rule for another title with a size lends nothing.
        let commented = "-- hl.window_rule({ match = { title = \"^Lunaris mini$\" }, size = \"1 1\" })\nhl.window_rule({ match = { class = \"^moonport$\" }, size = \"1100 720\" })";
        let s = rule_status(commented, true, false);
        assert_eq!((s.dials, s.moon), (RuleState::Missing, RuleState::Missing));
        // "max_size" is not "size".
        let s = rule_status("hl.window_rule({ match = { title = \"^Lunaris mini$\" }, max_size = \"9 9\" })", true, false);
        assert_eq!(s.dials, RuleState::NoSize);
        // The classic format: separate lines for one title add up.
        let conf = "windowrule = float on, pin on, match:title ^Lunaris mini$\nwindowrule = size 420 110, match:title ^Lunaris mini$\n# windowrule = size 1 1, match:title ^Lunaris mini moon$\nwindowrule = float on, match:title ^Lunaris mini moon$";
        let s = rule_status(conf, false, false);
        assert_eq!((s.dials, s.moon), (RuleState::Sized, RuleState::NoSize));
        assert_eq!(rule_status("", false, false).dials, RuleState::Missing);
    }

    #[test]
    fn each_view_has_its_own_window_and_title() {
        use crate::config::MiniView;
        assert_eq!(window_for(MiniView::Dials), ("mini", "Lunaris mini"));
        assert_eq!(window_for(MiniView::Moon), ("mini-moon", "Lunaris mini moon"));
        assert_eq!(LABELS, ["mini", "mini-moon"]);
    }

    #[test]
    fn switching_views_never_turns_mini_mode_off_in_between() {
        // Switching opens the new window, then closes the old one: when the old one's "destroyed"
        // arrives the new one exists, so mini mode stays on (the tray tick, the quick sampler).
        assert!(!off_after_destroy("mini", &["mini", "mini-moon"]));
        assert!(!off_after_destroy("mini-moon", &["mini"]));
        // The last mini window going (closed by the desktop, say) turns it off.
        assert!(off_after_destroy("mini", &["mini"]));
        assert!(off_after_destroy("mini-moon", &[]));
        // The state seen by the sampler and the tray across a switch: on, on, on.
        let flag = AtomicBool::new(false);
        let apply = |s: Shown| flag.store(s.sampler_visible(), Ordering::SeqCst);
        let v = ViewState::new(false);
        v.set_mini(true, apply); // the dials open
        v.set_mini(true, apply); // the moon is opened by the switch
        if off_after_destroy("mini", &["mini", "mini-moon"]) {
            v.set_mini(false, apply);
        }
        assert!(v.get().mini && flag.load(Ordering::SeqCst));
    }

    #[test]
    fn the_moon_view_is_a_smaller_taller_window_and_the_dials_keep_their_size() {
        use crate::config::MiniView;
        assert_eq!(size_for(MiniView::Dials), (420.0, 110.0));
        let (w, h) = size_for(MiniView::Moon);
        assert!(w < 420.0 && h > 110.0 && w >= 180.0 && h <= 180.0, "{w} x {h}");
    }

    #[test]
    fn the_window_has_the_title_the_rule_matches() {
        assert_eq!(TITLE, "Lunaris mini");
        assert!(rule_text(None).lua.contains(TITLE));
        assert!(rule_text(None).lua.contains(MOON_TITLE));
    }

    #[test]
    fn the_capability_file_gives_mini_only_what_it_needs() {
        let dir = env!("CARGO_MANIFEST_DIR");
        let text = std::fs::read_to_string(format!("{dir}/capabilities/mini.json")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["windows"], serde_json::json!(LABELS));
        let perms: Vec<&str> = v["permissions"].as_array().unwrap().iter().filter_map(|p| p.as_str()).collect();
        assert!(perms.contains(&"core:event:allow-listen") && perms.contains(&"core:event:allow-unlisten") && perms.contains(&"core:window:allow-start-dragging"));
        assert!(!perms.iter().any(|p| p.contains("emit") || p.ends_with(":default")), "the mini window may listen, not send: {perms:?}");
        assert!(!perms.iter().any(|p| p.starts_with("dialog:") || *p == "core:default"), "{perms:?}");
        // The main window's file must not name the mini window.
        let main = std::fs::read_to_string(format!("{dir}/capabilities/default.json")).unwrap();
        assert!(!main.contains("\"mini\"") && !main.contains("\"mini-moon\""));
        // The save dialog is opened by the program itself, never by the window.
        assert!(!main.contains("dialog:allow-save"));
    }
}
