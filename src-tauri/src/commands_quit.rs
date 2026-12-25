//! Quitting, and closing the window on a desktop without a tray: when to ask, and what the answers do. The decisions
//! are plain functions in `lifecycle`; whether there is a tray is `traylook`'s.

use crate::lifecycle::{self, HiddenStart, OnClose};
use crate::runner::RealRunner;
use crate::traylook::{look, Tray};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

/// The window has put the question about closing on screen.
#[derive(Default)]
pub struct QuestionUp(AtomicBool);

/// How long the window has to show the question. When it does not (its page is stuck), closing hides it as ever and
/// Quit quits, so that both always do something.
const QUESTION_WAIT: Duration = Duration::from_secs(3);

fn conversion(app: &AppHandle) -> Option<(crate::ready::ConvStep, Option<u8>)> {
    app.try_state::<Arc<crate::convert::Convert>>().and_then(|c| c.busy())
}

/// Whether the page said within `limit` that the question is on screen.
fn shown_within(up: &AtomicBool, limit: Duration) -> bool {
    let since = Instant::now();
    while !up.load(Ordering::SeqCst) {
        if since.elapsed() >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

/// Brings the window up (it may be minimised) and lets its page ask. False when the page did not. Waits, so never on
/// the main thread.
fn ask_in_window(app: &AppHandle, question: &str) -> bool {
    let up = app.state::<QuestionUp>();
    up.0.store(false, Ordering::SeqCst);
    crate::show_main(app);
    let _ = app.emit(question, ());
    shown_within(&up.0, QUESTION_WAIT)
}

/// Quit without a question of its own (the tray's Quit, a kept "quit"): asks in the window when a drive is being
/// copied or a question to Claude is under way, because that would stop halfway.
pub fn quit_or_ask(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let halfway = conversion(&app).is_some() || crate::asking(&app);
        if !halfway || !ask_in_window(&app, "quit-asked") {
            crate::request_quit(&app);
        }
    });
}

/// The window's close button. With a tray it hides at once, as ever.
pub fn close_window(app: &AppHandle) {
    let tray = app.state::<Arc<Tray>>().inner().clone();
    if tray.there() == Some(true) {
        return crate::hide_main(app);
    }
    let app = app.clone();
    std::thread::spawn(move || {
        tray.note(look(&RealRunner), Instant::now());
        let keeps = app.state::<Arc<crate::hub::Shared>>().config.read().unwrap_or_else(|e| e.into_inner()).close_keeps_running;
        match lifecycle::on_close(tray.there(), tray.gone_for(Instant::now()), keeps) {
            OnClose::Hide => crate::hide_main(&app),
            OnClose::Quit => quit_or_ask(&app),
            OnClose::Ask => {
                if !ask_in_window(&app, "close-asked") {
                    crate::hide_main(&app);
                }
            }
        }
    });
}

/// Looks for the tray after the start: every five seconds until there is one, for a minute at most. Started hidden on
/// a desktop that has none, Lunaris would be out of sight altogether, so the window opens then (not for who chose that).
pub fn watch_start(app: AppHandle) {
    std::thread::spawn(move || {
        let started = Instant::now();
        let tray = app.state::<Arc<Tray>>().inner().clone();
        let mut opened = false;
        loop {
            tray.note(look(&RealRunner), Instant::now());
            opened |= app.try_state::<Arc<crate::mini::ViewState>>().is_some_and(|v| v.get().main);
            let waited = started.elapsed();
            let playing = waited >= lifecycle::TRAY_WAIT
                && app.try_state::<Arc<crate::games::Games>>().is_some_and(|g| {
                    g.refresh_if_stale(crate::now_s(), 10);
                    // Which window is fullscreen is only known under Hyprland; a game Steam started, everywhere.
                    g.is_open() || !crate::gameleft::running_appids(std::path::Path::new("/proc")).0.is_empty()
                });
            let keeps = app.state::<Arc<crate::hub::Shared>>().config.read().unwrap_or_else(|e| e.into_inner()).close_keeps_running;
            match lifecycle::hidden_start(tray.there(), tray.ever(), waited, opened, playing, keeps) {
                HiddenStart::Wait => std::thread::sleep(Duration::from_secs(if playing { 30 } else { 5 })),
                HiddenStart::Done => return,
                HiddenStart::ShowWindow => return crate::show_main_quietly(&app),
            }
        }
    });
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| format!("Lunaris stopped halfway: {e}"))
}

/// Whether this desktop has a tray; `None` when it cannot be told.
#[tauri::command]
pub async fn tray_there(tray: State<'_, Arc<Tray>>) -> Result<Option<bool>, String> {
    let t = tray.inner().clone();
    blocking(move || {
        if t.there() != Some(true) {
            t.note(look(&RealRunner), Instant::now());
        }
        // A bar that restarts is back in a moment: the words about the tray stay.
        if t.gone_for(Instant::now()).is_some_and(|d| d < lifecycle::TRAY_WAIT) { None } else { t.there() }
    })
    .await
}

/// What is going on right now that quitting would wait for or pause, in plain words.
#[tauri::command]
pub fn quit_note(app: AppHandle) -> Option<String> {
    lifecycle::quit_note(crate::gate_busy(&app), lifecycle::TRASH_MOVES.busy(), crate::asking(&app), conversion(&app))
}

/// The answer "Quit" to the question in the window. Waits for what must not be cut short.
#[tauri::command]
pub fn quit_app(app: AppHandle) {
    crate::request_quit(&app);
}

#[tauri::command]
pub fn close_dialog_up(up: State<'_, QuestionUp>) {
    up.0.store(true, Ordering::SeqCst);
}

/// "When I close the window without a tray": saved under the one save lock, like the mini window's view.
fn save_keeps(shared: &crate::hub::Shared, keep: bool) -> Result<(), String> {
    let _saving = crate::commands::save_lock();
    let mut c = shared.config.read().unwrap_or_else(|e| e.into_inner()).clone();
    c.close_keeps_running = Some(keep);
    crate::config::save_config(&shared.paths, &c).map_err(|e| format!("Could not save the settings: {e}"))?;
    shared.config.write().unwrap_or_else(|e| e.into_inner()).close_keeps_running = Some(keep);
    Ok(())
}

/// Settings' switch for that answer.
#[tauri::command]
pub async fn set_close_keeps(keep: bool, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<(), String> {
    let sh = shared.inner().clone();
    blocking(move || save_keeps(&sh, keep)).await?
}

/// The answer to the question when the window was closed: kept, then done. An answer that could not be saved is still
/// done; the next closing asks again.
#[tauri::command]
pub async fn close_answer(keep: bool, app: AppHandle, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<(), String> {
    let sh = shared.inner().clone();
    if let Err(e) = blocking(move || save_keeps(&sh, keep)).await? {
        eprintln!("lunaris: {e}");
    }
    if keep {
        crate::hide_main(&app);
    } else {
        crate::request_quit(&app);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_does_not_answer_is_not_waited_for() {
        let up = AtomicBool::new(false);
        let since = Instant::now();
        assert!(!shown_within(&up, Duration::from_millis(120)), "it is stuck: the question never came up");
        assert!(since.elapsed() < Duration::from_secs(2));
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(60));
                up.store(true, Ordering::SeqCst);
            });
            assert!(shown_within(&up, Duration::from_secs(20)));
        });
    }

    #[test]
    fn the_answer_is_saved_and_leaves_the_other_settings_alone() {
        let d = tempfile::tempdir().unwrap();
        let p = crate::paths::Paths::under(d.path());
        let sh = crate::hub::Shared::new(p.clone(), crate::config::Config { sounds_enabled: false, ..Default::default() }, Default::default(), None);
        save_keeps(&sh, true).unwrap();
        let c = crate::config::load_config(&p);
        assert_eq!((c.close_keeps_running, c.sounds_enabled), (Some(true), false));
        assert_eq!(sh.config.read().unwrap().close_keeps_running, Some(true));
    }
}
