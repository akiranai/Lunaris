//! The commands of version 5, stage 2 (history): kept in a file of their own so `commands.rs` stays easy to
//! merge. Each is registered in `lib.rs`'s handler list (a test below checks that).

use crate::now_s;
use std::sync::Arc;
use tauri::State;

// ---- Games (6.1) ----

/// One row per game of the last year: hours, sessions, last played, typical temperatures, and whether it runs
/// hotter than before. Read from memory.
#[tauri::command]
pub fn games_list(games: State<'_, Arc<crate::games::Games>>) -> Vec<crate::games::summary::GameRow> {
    crate::games::summary::list_games(&games.summaries(), now_s())
}

/// Whether a fullscreen game can be seen on this desktop; `None` when that is not known yet.
#[tauri::command]
pub async fn games_can_see(games: State<'_, Arc<crate::games::Games>>) -> Result<Option<bool>, String> {
    let g = games.inner().clone();
    tauri::async_runtime::spawn_blocking(move || g.can_see(now_s())).await.map_err(|e| format!("Could not look: {e}"))
}

/// One game's sessions, newest first (at most 400). `key` is only compared with the keys already kept.
#[tauri::command]
pub fn game_sessions_of(key: String, games: State<'_, Arc<crate::games::Games>>) -> Vec<crate::games::summary::Line> {
    crate::games::summary::sessions_of(&games.summaries(), &key)
}

/// One game's own page (version 6): hours per week for a year, the sessions, the "since" comparison and, when
/// the newer sessions are clearly different, what happened in between. `key` is only compared with the keys
/// already kept. Reads the package and action logs, so it runs on a blocking task.
#[tauri::command]
pub async fn game_page(
    key: String,
    shared: State<'_, Arc<crate::hub::Shared>>,
    log: State<'_, Arc<crate::changes::ChangeLog>>,
    games: State<'_, Arc<crate::games::Games>>,
    tb: State<'_, Arc<crate::tempbase::TempBase>>,
) -> Result<crate::games::pergame::GamePage, String> {
    let (paths, log, lines, drifts) = (shared.paths.clone(), log.inner().clone(), games.summaries(), tb.events());
    tauri::async_runtime::spawn_blocking(move || {
        crate::games::pergame::build(&lines, &key, now_s(), &crate::timeutil::local_offset_s, |from, to| {
            crate::changes::timeline::between_checked(&paths, std::path::Path::new("/var/log/pacman.log"), &log, &drifts, from, to)
        })
    })
    .await
    .map_err(|e| format!("The game's page could not be built: {e}"))
}

// ---- The monthly letter (version 6) ----

#[derive(serde::Serialize)]
pub struct LetterStatus {
    /// The letter the Overview's quiet card is about (new, not opened, not put away), if any.
    pub card: Option<crate::letter::store::Info>,
    /// Every letter that can be read, newest first (History's "Letters").
    pub list: Vec<crate::letter::store::Info>,
}

/// The letters, and the card. The first time this is asked in a new month, the letter for the month that just
/// ended is written (from what Lunaris already keeps; a month with under seven days of data gets none). Reads
/// the package and action logs, so it runs on a blocking task. Nothing is notified or sounded.
#[tauri::command]
pub async fn letter_status(
    shared: State<'_, Arc<crate::hub::Shared>>,
    letters: State<'_, Arc<crate::letter::store::Letters>>,
    ledger: State<'_, Arc<crate::letter::store::Ledger>>,
    log: State<'_, Arc<crate::changes::ChangeLog>>,
    games: State<'_, Arc<crate::games::Games>>,
    tb: State<'_, Arc<crate::tempbase::TempBase>>,
) -> Result<LetterStatus, String> {
    // Only handles are taken here; the stores are copied inside, and only when a letter is actually due.
    let (paths, letters, ledger, log, games, tb) = (shared.paths.clone(), letters.inner().clone(), ledger.inner().clone(), log.inner().clone(), games.inner().clone(), tb.inner().clone());
    tauri::async_runtime::spawn_blocking(move || {
        // A monotonic clock, so a change of the wall clock cannot hurry or stop the waiting between tries.
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let mono = START.get_or_init(std::time::Instant::now).elapsed().as_secs();
        let off = crate::timeutil::local_offset_s;
        let now = now_s();
        crate::letter::ensure(
            &letters,
            now,
            mono,
            &off,
            |y, m| crate::letter::gather::gather(&paths, std::path::Path::new("/var/log/pacman.log"), &log, crate::letter::Inputs { lines: games.summaries(), days: tb.days(), free: ledger.days(), ..Default::default() }, y, m, &off),
            |l| letters.save(l),
        );
        let list = letters.list();
        LetterStatus { card: crate::letter::store::card_of(&list).cloned(), list }
    })
    .await
    .map_err(|e| format!("The letters could not be read: {e}"))
}

/// One letter, by its month ("2026-11"); opening it takes the card away.
#[tauri::command]
pub async fn letter_get(id: String, letters: State<'_, Arc<crate::letter::store::Letters>>) -> Result<Option<crate::letter::Letter>, String> {
    let letters = letters.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let l = letters.load(&id)?;
        let _ = letters.mark_opened(&id);
        Some(l)
    })
    .await
    .map_err(|e| format!("The letter could not be read: {e}"))
}

/// "Not now": the card for that month is gone for good (the letter stays under History).
#[tauri::command]
pub async fn letter_dismiss(id: String, letters: State<'_, Arc<crate::letter::store::Letters>>) -> Result<(), String> {
    let letters = letters.inner().clone();
    tauri::async_runtime::spawn_blocking(move || letters.dismiss(&id).map_err(|_| "Lunaris could not note that.".to_string()))
        .await
        .map_err(|e| format!("Lunaris could not note that: {e}"))?
}

// ---- What is normal (6.2) ----

/// The learned idle and load temperatures per part (once 14 days are known), or how many days each part has.
#[tauri::command]
pub fn temp_baseline(tb: State<'_, Arc<crate::tempbase::TempBase>>) -> crate::tempbase::View {
    tb.view(now_s())
}

// ---- Wireless battery history (6.3) ----

/// Every battery there is now, and the wireless devices that are gone but still have a log.
#[tauri::command]
pub fn battery_devices(log: State<'_, Arc<crate::batterylog::BatteryLog>>, sampler: State<'_, Arc<crate::sampler::Sampler>>) -> Vec<crate::batterylog::DeviceRow> {
    log.rows_now(&sampler.latest().map(|s| s.batteries).unwrap_or_default(), now_s())
}

/// The wireless USB devices that are connected but whose battery level nothing tells, each with the reason.
#[tauri::command]
pub async fn battery_unlisted(devices: State<'_, Arc<crate::devbat::Devices>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<Vec<crate::devbat::silent::Row>, String> {
    let (devices, ask) = (devices.inner().clone(), shared.config.read().unwrap_or_else(|e| e.into_inner()).ask_headsets);
    tauri::async_runtime::spawn_blocking(move || devices.unlisted(now_s(), ask)).await.map_err(|e| format!("The connected devices could not be read: {e}"))
}

/// One device's last 30 days, its charges, days per charge and the projection (None for an unknown key).
#[tauri::command]
pub fn battery_history(key: String, log: State<'_, Arc<crate::batterylog::BatteryLog>>) -> Option<crate::batterylog::History> {
    log.history(&key, now_s())
}

// ---- What changed? (6.4) ----

/// The events of the last `days` (1 to 30, default 14), newest first: package runs, apps and start-up entries,
/// what Lunaris did, alerts, crashes and failing services, drive steps, temperature drifts, game sessions and
/// off periods. Reads the package log and the action log, so it runs on a blocking task.
#[tauri::command]
pub async fn changes_timeline(
    days: Option<u32>,
    shared: State<'_, Arc<crate::hub::Shared>>,
    log: State<'_, Arc<crate::changes::ChangeLog>>,
    games: State<'_, Arc<crate::games::Games>>,
    tb: State<'_, Arc<crate::tempbase::TempBase>>,
) -> Result<crate::changes::timeline::Timeline, String> {
    // Copies are taken here, each under its own short lock; the reading below holds none.
    let (paths, log, lines, drifts) = (shared.paths.clone(), log.inner().clone(), games.summaries(), tb.events());
    tauri::async_runtime::spawn_blocking(move || crate::changes::timeline::build(&paths, std::path::Path::new("/var/log/pacman.log"), &log, &lines, &drifts, days, now_s()))
        .await
        .map_err(|e| format!("The change list could not be read: {e}"))
}

// ---- Game overlay and frame history (7.1) ----

fn overlay_of(games: &crate::games::Games) -> Result<Arc<crate::games::overlay::Overlay>, String> {
    games.overlay().cloned().ok_or_else(|| "The game overlay is not available.".to_string())
}

/// One game's overlay settings and what is at the place of its MangoHud file. `key` only names a game Lunaris
/// has learned; no path comes from the window.
#[tauri::command]
pub async fn game_overlay_view(key: String, games: State<'_, Arc<crate::games::Games>>) -> Result<crate::games::overlay::View, String> {
    let o = overlay_of(&games)?;
    tauri::async_runtime::spawn_blocking(move || o.view(&key)).await.map_err(|e| format!("Could not look: {e}"))
}

/// What a change would write or remove, exactly, with a code for confirming it.
#[tauri::command]
pub async fn game_overlay_preview(key: String, mode: crate::games::overlay::Mode, record: bool, games: State<'_, Arc<crate::games::Games>>) -> Result<crate::games::overlay::Preview, String> {
    let o = overlay_of(&games)?;
    tauri::async_runtime::spawn_blocking(move || o.preview(&key, mode, record, now_s())).await.map_err(|e| format!("Could not look: {e}"))?
}

/// Only the code comes back; what is written is what was previewed.
#[tauri::command]
pub async fn game_overlay_confirm(token: String, games: State<'_, Arc<crate::games::Games>>) -> Result<crate::games::overlay::View, String> {
    let o = overlay_of(&games)?;
    tauri::async_runtime::spawn_blocking(move || o.confirm(&token, now_s())).await.map_err(|e| format!("Could not write: {e}"))?
}

/// Opens the MangoHud settings folder (found by the backend) in the file manager.
#[tauri::command]
pub async fn game_overlay_open_folder(games: State<'_, Arc<crate::games::Games>>) -> Result<(), String> {
    let o = overlay_of(&games)?;
    tauri::async_runtime::spawn_blocking(move || {
        let argv = vec!["xdg-open".to_string(), o.folder_to_open().to_string_lossy().into_owned()];
        crate::runner::Runner::spawn_detached(&crate::runner::RealRunner, &argv).map_err(|_| "Lunaris could not open the file manager.".to_string())
    })
    .await
    .map_err(|e| format!("Could not open it: {e}"))?
}

// ---- Fix-it assistant (7.2) ----

/// The guided fix for a kind of Advice card, built from what Lunaris holds now (None when the kind has no entry
/// or a fact it needs is missing). The window sends only the kind, which is looked up in the built-in catalogue.
#[tauri::command]
pub async fn fixit_open(kind: String, app: tauri::AppHandle) -> Result<Option<crate::advice::fixit::GuideView>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let shared = app.try_state::<Arc<crate::hub::Shared>>()?;
        let now = now_s();
        let g = crate::advice::gather_now(&app, &shared, now);
        crate::advice::fixit::guide_for(&kind, &g.facts(), now).map(|g| g.view())
    })
    .await
    .map_err(|e| format!("The guide could not be built: {e}"))
}

#[derive(serde::Serialize)]
pub struct Explain {
    pub text: String,
    pub note: &'static str,
}

/// The text for "Explain this": the problem, the measured facts and the log lines the Logs page reads for that
/// card, scrubbed like the health report (a log line is scrubbed whole, then cut) and cut to about 4 KB. Nothing is sent anywhere.
#[tauri::command]
pub async fn fixit_explain(kind: String, app: tauri::AppHandle) -> Result<Option<Explain>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let shared = app.try_state::<Arc<crate::hub::Shared>>()?;
        let now = now_s();
        let g = crate::advice::gather_now(&app, &shared, now);
        let f = g.facts();
        let guide = crate::advice::fixit::guide_for(&kind, &f, now)?;
        let lines: Vec<crate::advice::fixit::LogLine> = match crate::advice::fixit::log_query(&kind, &f) {
            Some(source) => match crate::logs::raw(&crate::runner::RealRunner, crate::logs::Range::Today, crate::logs::MinLevel::Errors, source.as_deref(), None, None) {
                Ok(raw) => raw
                    .entries
                    .iter()
                    .take(25)
                    .map(|e| {
                        let t = e.time_us / 1_000_000;
                        let local = (t + crate::timeutil::local_offset_s(t)).rem_euclid(86_400);
                        let time = format!("{:02}:{:02}:{:02}", local / 3600, local % 3600 / 60, local % 60);
                        crate::advice::fixit::LogLine { time, source: e.source.clone(), message: e.message.clone() }
                    })
                    .collect(),
                Err(_) => Vec::new(),
            },
            None => Vec::new(),
        };
        let ctx = crate::report::scrub::ScrubCtx::from_system(&shared.paths.home);
        Some(Explain { text: crate::advice::fixit::explain_text(&guide, &lines, &ctx, crate::advice::fixit::distro_of_system().as_deref()), note: "Lunaris sends nothing anywhere. Copy this text and paste it into whatever assistant you like." })
    })
    .await
    .map_err(|e| format!("The text could not be built: {e}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_command_here_is_registered() {
        let dir = env!("CARGO_MANIFEST_DIR");
        let me = std::fs::read_to_string(format!("{dir}/src/commands_v5.rs")).unwrap();
        let lib = std::fs::read_to_string(format!("{dir}/src/lib.rs")).unwrap();
        let handler = lib.split("generate_handler![").nth(1).unwrap().split(']').next().unwrap().to_string();
        let code = me.split("#[cfg(test)]").next().unwrap();
        let mut seen = 0;
        let mut rest = code;
        while let Some(at) = rest.find("#[tauri::command") {
            rest = &rest[at + 1..];
            let after = rest.split("fn ").nth(1).unwrap();
            let name: String = after.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            assert!(handler.contains(&format!("commands_v5::{name}")), "{name} is not in generate_handler!");
            seen += 1;
        }
        assert!(seen >= 2);
    }
}
