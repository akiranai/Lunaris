//! The commands of the drive conversion helper (version 5, stage 3): a file of their own so `commands.rs`
//! stays easy to merge. Each is registered in `lib.rs`'s handler list (a test checks that). The window never
//! sends a path or a device name: only a drive id from the last list, a step name and a short argument.

use crate::convert::view::View;
use crate::convert::{Candidates, CardView, Convert, Cx};
use crate::now_s;
use std::sync::Arc;
use tauri::State;

/// The system's own folder dialog, opened from here (never from the window).
struct PlaceDialog(tauri::AppHandle, std::path::PathBuf);

impl crate::dupes::FolderDialog for PlaceDialog {
    fn choose(&self) -> Option<std::path::PathBuf> {
        use tauri_plugin_dialog::DialogExt;
        // Called on a blocking task, as the blocking variant requires.
        self.0.dialog().file().set_title("Choose where the holding copy goes").set_directory(&self.1).blocking_pick_folder()?.into_path().ok()
    }
}

fn cx(shared: &crate::hub::Shared) -> Cx {
    // SAFETY: getuid and getgid take no arguments and cannot fail.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    Cx { now_s: now_s(), home: shared.paths.home.clone(), protected: crate::commands::protected_list(shared), uid, gid }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| format!("The drive conversion request stopped: {e}"))
}

/// The partitions that may be converted (a fresh look at the drive service).
#[tauri::command]
pub async fn convert_candidates(conv: State<'_, Arc<Convert>>) -> Result<Candidates, String> {
    let conv = conv.inner().clone();
    blocking(move || conv.candidates()).await
}

/// Starts a job for one drive of the last list. `id` is an opaque id, never a device name.
#[tauri::command]
pub async fn convert_choose(id: String, conv: State<'_, Arc<Convert>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<String, String> {
    let (conv, shared) = (conv.inner().clone(), shared.inner().clone());
    blocking(move || conv.choose(&id, &cx(&shared))).await?
}

/// Everything the page shows now: step, what exists where, the buttons that are allowed, progress.
#[tauri::command]
pub async fn convert_view(conv: State<'_, Arc<Convert>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<View, String> {
    let (conv, shared) = (conv.inner().clone(), shared.inner().clone());
    blocking(move || conv.view(&cx(&shared))).await
}

/// One button. The helper refuses any step the job does not offer right now.
#[tauri::command]
pub async fn convert_act(action: String, arg: String, app: tauri::AppHandle, conv: State<'_, Arc<Convert>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<String, String> {
    let (conv, shared) = (conv.inner().clone(), shared.inner().clone());
    shared.removal_gate().or_else(|e| if matches!(action.as_str(), "pause" | "cancel" | "abandon" | "forget") { Ok(()) } else { Err(e) })?;
    blocking(move || {
        let dialog = PlaceDialog(app, shared.paths.home.clone());
        conv.act(&action, &arg, &cx(&shared), &dialog)
    })
    .await?
}

/// Step 9: checks that the holding folder may go to the trash and returns a one-use token.
#[tauri::command]
pub async fn convert_trash_preview(conv: State<'_, Arc<Convert>>, tc: State<'_, Arc<crate::trashcan::Trashcan>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<crate::trashcan::BatchPreview, String> {
    let (conv, tc, shared) = (conv.inner().clone(), tc.inner().clone(), shared.inner().clone());
    shared.removal_gate()?;
    blocking(move || conv.trash_preview(&tc, &crate::commands::trash_env(&shared))).await?
}

/// Only the token comes back from the window. The trash is the only way the holding copy ever goes.
#[tauri::command]
pub async fn convert_trash_confirm(token: String, conv: State<'_, Arc<Convert>>, tc: State<'_, Arc<crate::trashcan::Trashcan>>, shared: State<'_, Arc<crate::hub::Shared>>) -> Result<String, String> {
    let (conv, tc, shared) = (conv.inner().clone(), tc.inner().clone(), shared.inner().clone());
    shared.removal_gate()?;
    blocking(move || {
        let _moving = crate::lifecycle::TRASH_MOVES.begin();
        conv.trash_confirm(&tc, &token, &crate::commands::trash_env(&shared), &crate::trashcan::RealTrasher, now_s())
    })
    .await?
}

/// For the Advice page: a conversion that is waiting, or nothing. Reads memory only.
#[tauri::command]
pub fn convert_card(conv: State<'_, Arc<Convert>>) -> Option<CardView> {
    conv.card()
}
