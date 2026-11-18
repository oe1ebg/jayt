//! The native dialogs of the application (production behaviour). The end-to-end build replaces this module with
//! `e2e_hook`, which has the same functions (see `lib.rs`). All of them block: call them from inside `blocking`.

use std::path::PathBuf;

use tauri::{AppHandle, Runtime};
use tauri_plugin_dialog::DialogExt;

/// The "open" dialog; `None` when the user cancels.
pub fn pick_file<R: Runtime>(
    app: &AppHandle<R>,
    title: Option<String>,
) -> Result<Option<PathBuf>, String> {
    let mut dialog = app.dialog().file();
    if let Some(title) = title {
        dialog = dialog.set_title(title);
    }
    let Some(chosen) = dialog.blocking_pick_file() else {
        return Ok(None);
    };
    chosen.into_path().map(Some).map_err(|e| e.to_string())
}

/// The "choose a folder" dialog; `None` when the user cancels.
pub fn pick_folder<R: Runtime>(app: &AppHandle<R>, title: &str) -> Result<Option<PathBuf>, String> {
    let Some(chosen) = app.dialog().file().set_title(title).blocking_pick_folder() else {
        return Ok(None);
    };
    chosen.into_path().map(Some).map_err(|e| e.to_string())
}

/// The "save" dialog with a suggested file name; `None` when the user cancels.
pub fn pick_save<R: Runtime>(
    app: &AppHandle<R>,
    suggested_name: &str,
) -> Result<Option<PathBuf>, String> {
    let Some(chosen) = app
        .dialog()
        .file()
        .set_file_name(suggested_name)
        .blocking_save_file()
    else {
        return Ok(None);
    };
    chosen.into_path().map(Some).map_err(|e| e.to_string())
}
