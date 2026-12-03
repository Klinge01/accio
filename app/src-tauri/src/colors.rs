//! Pick Color: the loupe of macOS picks a colour anywhere on screen. Accio copies it as
//! text, such as "#FF8800", and keeps the last ones in a history.
//!
//! The loupe is the system's. Accio never reads the screen and needs no permission for
//! this; it learns only the colour that was clicked.

use crate::{
    desktop, diagnostics, dictation,
    library::{Library, Record},
    panel, settings,
    state::AppState,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager, State};

pub const SETTING: &str = "colors";
/// Picked colours kept.
const HISTORY: usize = 50;
/// How long the note with the copied colour stays.
const NOTE: Duration = Duration::from_secs(2);

/// One picked colour.
#[derive(Clone, Deserialize, Serialize)]
pub struct Picked {
    #[serde(default)]
    id: u64,
    /// As it is copied: "#FF8800".
    hex: String,
    /// Seconds since 1970.
    at: u64,
}

impl Record for Picked {
    fn id(&self) -> u64 {
        self.id
    }
    fn set_id(&mut self, id: u64) {
        self.id = id;
    }
}

fn hex(red: u8, green: u8, blue: u8) -> String {
    format!("#{red:02X}{green:02X}{blue:02X}")
}

/// Puts `hex` at the top of the history. A colour picked before moves up; it is not
/// listed twice.
fn remember(history: &Library<Picked>, store: &accio_core::store::Store, hex: String) -> Result<()> {
    if let Some(earlier) = history.all().iter().find(|picked| picked.hex == hex) {
        history.remove(store, earlier.id)?;
    }
    let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs());
    history.push(store, Picked { id: 0, hex, at }, HISTORY)?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn show_loupe(done: extern "C" fn(bool, i32, i32, i32)) {
    unsafe extern "C" {
        fn accio_color_pick(done: extern "C" fn(bool, i32, i32, i32));
    }
    // SAFETY: `done` is a plain function that stays valid for the process lifetime.
    unsafe { accio_color_pick(done) }
}

#[cfg(not(target_os = "macos"))]
fn show_loupe(done: extern "C" fn(bool, i32, i32, i32)) {
    done(false, 0, 0, 0);
}

static APP: OnceLock<AppHandle> = OnceLock::new();
/// The loupe is open. A second request while it is would get the first one's colour too.
static PICKING: AtomicBool = AtomicBool::new(false);

/// Opens the loupe. The colour the user clicks is copied and remembered; Escape leaves
/// everything as it was. Any thread.
pub fn pick(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window("panel") {
            let _ = panel::hide(&window);
        }
        if !PICKING.swap(true, Ordering::Relaxed) {
            show_loupe(picked);
        }
    });
}

/// The loupe closed. Main thread.
extern "C" fn picked(picked: bool, red: i32, green: i32, blue: i32) {
    PICKING.store(false, Ordering::Relaxed);
    let Some(app) = APP.get() else {
        return;
    };
    if !picked {
        return;
    }
    let hex = hex(red as u8, green as u8, blue as u8);
    if !desktop::write(&hex, false) {
        return dictation::hud(app, "Could not copy the color", false, Some(NOTE));
    }
    dictation::hud(app, &format!("{hex} copied"), false, Some(NOTE));
    // The history is saved to disk: not on this thread.
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        if let Err(error) = remember(&state.colors, state.engine.store(), hex) {
            diagnostics::log(&state.engine.config().home, &format!("Saving the picked colour: {error:#}"));
        }
    });
}

#[tauri::command]
pub fn pick_color(app: AppHandle) {
    pick(&app);
}

/// The picked colours for the panel, newest first.
#[tauri::command]
pub fn color_history(state: State<'_, AppState>) -> Vec<Value> {
    let mut colors = state.colors.all();
    colors.reverse();
    colors.iter().map(|color| json!({"id": color.id, "title": color.hex, "at": color.at})).collect()
}

/// Copies a colour from the history again and closes the panel.
#[tauri::command]
pub async fn use_color(app: AppHandle, id: u64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<()> {
        let color = app.state::<AppState>().colors.get(id).context("That color is no longer in the history")?;
        ensure!(desktop::write(&color.hex, false), "Could not copy to the clipboard");
        if let Some(window) = app.get_webview_window("panel") {
            let _ = app.run_on_main_thread(move || {
                let _ = panel::hide(&window);
            });
        }
        dictation::hud(&app, &format!("{} copied", color.hex), false, Some(NOTE));
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(settings::message)
}

/// Takes one colour out of the history.
#[tauri::command]
pub async fn delete_color(app: AppHandle, id: u64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.colors.remove(state.engine.store(), id)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(settings::message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_is_written_as_upper_case_hex() {
        assert_eq!(hex(255, 136, 0), "#FF8800");
        assert_eq!(hex(0, 0, 0), "#000000");
        assert_eq!(hex(10, 11, 12), "#0A0B0C");
    }

    #[test]
    fn a_colour_picked_again_moves_to_the_top_and_the_oldest_drop_out() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = accio_core::store::Store::open(&directory.path().join("index.sqlite"), "test", 1)?;
        let history: Library<Picked> = Library::load(&store, SETTING, Vec::new)?;
        for color in ["#FF8800", "#112233", "#FF8800"] {
            remember(&history, &store, color.into())?;
        }
        let listed = |history: &Library<Picked>| history.all().iter().map(|picked| picked.hex.clone()).collect::<Vec<_>>();
        assert_eq!(listed(&history), ["#112233", "#FF8800"]);
        for index in 0..HISTORY {
            remember(&history, &store, hex(index as u8, 0, 0))?;
        }
        assert_eq!(history.all().len(), HISTORY);
        assert!(!listed(&history).contains(&"#FF8800".to_owned()));
        // What was saved is what a restart reads.
        let reloaded: Library<Picked> = Library::load(&store, SETTING, Vec::new)?;
        assert_eq!(listed(&reloaded), listed(&history));
        Ok(())
    }
}
