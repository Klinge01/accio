//! What the panel's action menu (Command-K) can do with a result besides opening it.

use crate::{desktop, panel, paste, settings};
use anyhow::{Result, ensure};
use std::path::PathBuf;
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

const TEXT_LIMIT: usize = 100_000;

#[tauri::command]
pub fn reveal_path(app: AppHandle, path: PathBuf) -> Result<(), String> {
    let reveal = || -> Result<()> {
        ensure!(path.is_absolute() && path.exists(), "This item is no longer available");
        if let Some(window) = app.get_webview_window("panel") {
            panel::hide(&window)?;
        }
        app.opener().reveal_item_in_dir(&path)?;
        Ok(())
    };
    reveal().map_err(settings::message)
}

#[tauri::command]
pub fn copy_text(text: String) -> Result<(), String> {
    if text.is_empty() || text.len() > TEXT_LIMIT || !desktop::write(&text, false) {
        return Err("Could not copy to the clipboard".into());
    }
    Ok(())
}

/// Pastes into the previous application. False means the text was copied instead.
#[tauri::command]
pub async fn paste_text(app: AppHandle, text: String) -> Result<bool, String> {
    if text.is_empty() || text.len() > TEXT_LIMIT {
        return Err("Nothing to paste".into());
    }
    tauri::async_runtime::spawn_blocking(move || paste::deliver(&app, &text, true))
        .await
        .map_err(|error| error.to_string())?
        .map_err(settings::message)
}

#[tauri::command]
pub fn quit_app(path: PathBuf) -> Result<(), String> {
    if desktop::quit_app(&path) == 0 {
        return Err("That application is not running".into());
    }
    Ok(())
}

/// Shows the macOS prompt for the Accessibility permission. Returns whether Accio has it.
#[tauri::command]
pub fn request_accessibility() -> bool {
    desktop::trusted(true)
}
