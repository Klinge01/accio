//! Puts text into the application the user was working in before the panel opened.
//! Pasting posts Command-V, which macOS only allows with the Accessibility permission;
//! without it the text is copied and the user pastes it.

use crate::{desktop, panel};
use anyhow::{Result, ensure};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicI32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};

/// Long enough for slow applications to read the clipboard before it is put back.
const RESTORE_AFTER: Duration = Duration::from_millis(300);
const ACTIVATION_TIMEOUT: Duration = Duration::from_millis(400);

static TARGET: AtomicI32 = AtomicI32::new(0);
static ASKED: AtomicBool = AtomicBool::new(false);
/// One paste at a time: two would restore each other's clipboard.
static TURN: Mutex<()> = Mutex::new(());

/// Called as the panel opens. One property read; nothing here may delay the window.
pub fn remember_target() {
    let pid = desktop::frontmost_pid();
    let own = pid as u32 == std::process::id();
    TARGET.store(if own { 0 } else { pid }, Ordering::Relaxed);
}

/// The application the panel was opened over, or 0 when there is none.
pub fn target() -> i32 {
    TARGET.load(Ordering::Relaxed)
}

/// Pastes `text` into the previous application and returns true, or copies it and
/// returns false when Accio may not post keystrokes. `keep` leaves the text on the
/// clipboard; otherwise the clipboard gets its earlier contents back.
///
/// Blocks for up to about half a second. Call it from a blocking thread.
pub fn deliver(app: &AppHandle, text: &str, keep: bool) -> Result<bool> {
    if !desktop::trusted(false) {
        ensure!(desktop::write(text, false), "Could not copy to the clipboard");
        if !ASKED.swap(true, Ordering::Relaxed) {
            desktop::trusted(true);
        }
        return Ok(false);
    }
    // The panel goes first: saving a clipboard that holds an image can take a while,
    // and so can waiting for an earlier paste to finish.
    if let Some(window) = app.get_webview_window("panel") {
        let _ = app.run_on_main_thread(move || {
            let _ = panel::hide(&window);
        });
    }
    let _turn = TURN.lock().unwrap();
    let saved = (!keep).then(desktop::snapshot);
    if !desktop::write(text, !keep) {
        if let Some(saved) = saved {
            desktop::restore(saved, -1);
        }
        anyhow::bail!("Could not write to the clipboard");
    }
    let written = desktop::change_count();
    let target = TARGET.load(Ordering::Relaxed);
    if target > 0 && desktop::activate(target) {
        let deadline = Instant::now() + ACTIVATION_TIMEOUT;
        while desktop::frontmost_pid() != target && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(8));
        }
    }
    // The newly active application needs a moment to make its text field first responder.
    thread::sleep(Duration::from_millis(40));
    desktop::post_paste();
    if let Some(saved) = saved {
        thread::sleep(RESTORE_AFTER);
        desktop::restore(saved, written);
    }
    Ok(true)
}

/// Replaces the last `erase` typed characters with `text` in the focused application.
/// Used by typed snippet keywords; runs on its own thread.
pub fn replace_typed(erase: usize, text: &str) {
    let _turn = TURN.lock().unwrap();
    let saved = desktop::snapshot();
    if !desktop::write(text, true) {
        desktop::restore(saved, -1);
        return;
    }
    let written = desktop::change_count();
    desktop::post_backspaces(erase);
    desktop::post_paste();
    thread::sleep(RESTORE_AFTER);
    desktop::restore(saved, written);
}
