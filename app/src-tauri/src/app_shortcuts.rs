use crate::{diagnostics, settings, state::AppState};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use tauri_plugin_opener::OpenerExt;

#[derive(Clone, Serialize, Deserialize)]
pub struct AppShortcut {
    path: PathBuf,
    key: String,
}

fn parse(key: &str) -> Result<Shortcut> {
    let shortcut: Shortcut = key
        .parse()
        .context("Enter a shortcut such as F1 or Alt+Shift+Z")?;
    let function_key = (Code::F1 as u32..=Code::F20 as u32).contains(&(shortcut.key as u32));
    ensure!(
        function_key
            || shortcut
                .mods
                .intersects(Modifiers::SUPER | Modifiers::CONTROL | Modifiers::ALT),
        "Use F1–F20 or include Command, Control, or Option"
    );
    Ok(shortcut)
}

fn register(app: &AppHandle, binding: &AppShortcut, shortcut: Shortcut) -> Result<()> {
    let path = binding.path.clone();
    let bundle_id = bundle_identifier(&path);
    let held = AtomicBool::new(false);
    app.global_shortcut()
        .on_shortcut(shortcut, move |app, _, event| {
            if event.state == ShortcutState::Released {
                held.store(false, Ordering::Relaxed);
                return;
            }
            if held.swap(true, Ordering::Relaxed) {
                return;
            }
            let path = path.clone();
            let bundle_id = bundle_id.clone();
            let app = app.clone();
            let _ = app.clone().run_on_main_thread(move || {
                if let Err(error) = toggle(&app, &path, bundle_id.as_deref()) {
                    crate::tray::show_error(&app, format!("App shortcut: {error:#}"));
                }
            });
        })?;
    Ok(())
}

pub fn restore(app: &AppHandle) {
    let state = app.state::<AppState>();
    let preferences = state.preferences.lock().unwrap();
    for binding in &preferences.app_shortcuts {
        if let Err(error) = parse(&binding.key).and_then(|key| register(app, binding, key)) {
            diagnostics::log(
                &state.engine.config().home,
                &format!("Registering {}: {error:#}", binding.key),
            );
        }
    }
}

#[cfg(target_os = "macos")]
fn bundle_identifier(path: &Path) -> Option<String> {
    use objc2_foundation::{NSBundle, NSString};

    let bundle = NSBundle::bundleWithPath(&NSString::from_str(path.to_str()?))?;
    bundle.bundleIdentifier().map(|id| id.to_string())
}

#[cfg(not(target_os = "macos"))]
fn bundle_identifier(_path: &Path) -> Option<String> {
    None
}

#[cfg(target_os = "macos")]
fn toggle(app: &AppHandle, path: &Path, bundle_id: Option<&str>) -> Result<()> {
    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication, NSWorkspace};
    use objc2_foundation::NSString;

    let path = path.to_str().context("Unsupported app path")?;
    if let Some(bundle_id) = bundle_id {
        let id = NSString::from_str(bundle_id);
        let workspace = NSWorkspace::sharedWorkspace();
        let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&id);
        let current = workspace.frontmostApplication();
        if let Some(current) = current
            && current.bundleIdentifier().as_deref() == Some(&*id)
        {
            ensure!(
                current.hide() || process_visibility(current.processIdentifier(), false),
                "Could not hide the active application"
            );
            return Ok(());
        }
        let existing = running
            .iter()
            .find(|candidate| {
                candidate
                    .bundleURL()
                    .and_then(|url| url.path())
                    .is_some_and(|url| url.to_string() == path)
            })
            .or_else(|| running.firstObject());
        if let Some(existing) = existing {
            // Ask macOS to activate its most recent window without sending a reopen event.
            if existing.isHidden() && !existing.unhide() {
                process_visibility(existing.processIdentifier(), true);
            }
            // macOS 13 needs this flag for a background app. Newer versions ignore it.
            #[allow(deprecated)]
            let options = NSApplicationActivationOptions::ActivateIgnoringOtherApps;
            ensure!(
                existing.activateWithOptions(options),
                "Could not focus the running application"
            );
            return Ok(());
        }
    }
    ensure!(
        Path::new(path).is_dir(),
        "The application has moved or been removed"
    );
    app.opener().open_path(path, None::<&str>)?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn process_visibility(pid: i32, visible: bool) -> bool {
    #[repr(C)]
    struct ProcessSerialNumber {
        high: u32,
        low: u32,
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn GetProcessForPID(pid: i32, process: *mut ProcessSerialNumber) -> i32;
        fn ShowHideProcess(process: *const ProcessSerialNumber, visible: u8) -> i16;
    }

    // Some applications reject the AppKit request. The native process manager
    // can also change visibility without sending a keyboard or reopen event.
    let mut process = ProcessSerialNumber { high: 0, low: 0 };
    pid > 0
        && unsafe {
            GetProcessForPID(pid, &mut process) == 0
                && ShowHideProcess(&process, u8::from(visible)) == 0
        }
}

#[cfg(not(target_os = "macos"))]
fn toggle(_app: &AppHandle, _path: &Path, _bundle_id: Option<&str>) -> Result<()> {
    anyhow::bail!("Application shortcuts require macOS")
}

#[tauri::command]
pub async fn choose_shortcut_app(
    app: AppHandle,
    window: WebviewWindow,
) -> Result<Option<PathBuf>, String> {
    let path = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title("Choose an application")
            .set_parent(&window)
            .set_directory("/Applications")
            .add_filter("Applications", &["app"])
            .blocking_pick_file()
            .and_then(|file| file.into_path().ok())
    })
    .await
    .map_err(|error| error.to_string())?;
    Ok(path)
}

#[tauri::command]
pub fn set_app_shortcut(
    app: AppHandle,
    state: State<'_, AppState>,
    path: PathBuf,
    key: Option<String>,
) -> Result<(), String> {
    let change = || -> Result<()> {
        let path = if key.is_some() {
            let path = path
                .canonicalize()
                .context("The selected application is unavailable")?;
            ensure!(
                path.is_dir()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("app")),
                "Choose a macOS application"
            );
            path
        } else {
            path
        };
        let mut preferences = state.preferences.lock().unwrap();
        let prior = preferences
            .app_shortcuts
            .iter()
            .find(|binding| binding.path == path);
        let old = prior.map(|binding| parse(&binding.key)).transpose()?;
        let next = key.as_deref().map(parse).transpose()?;
        let manager = app.global_shortcut();
        if old == next && next.is_none_or(|shortcut| manager.is_registered(shortcut)) {
            return Ok(());
        }
        let mut updated = preferences.clone();
        updated.app_shortcuts.retain(|binding| binding.path != path);
        if let (Some(key), Some(next)) = (key, next) {
            ensure!(
                preferences.shortcut.parse::<Shortcut>().ok() != Some(next)
                    && !updated
                        .app_shortcuts
                        .iter()
                        .any(|binding| parse(&binding.key).ok() == Some(next)),
                "That shortcut is already assigned in Accio"
            );
            let binding = AppShortcut { path, key };
            register(&app, &binding, next).context(
                "Could not register this shortcut. Check whether macOS or another app uses it.",
            )?;
            updated.app_shortcuts.push(binding);
        }
        if let Err(error) = updated.save(state.engine.store()) {
            if let Some(next) = next {
                let _ = manager.unregister(next);
            }
            return Err(error);
        }
        if let Some(old) = old
            && next != Some(old)
            && manager.is_registered(old)
            && let Err(error) = manager.unregister(old)
        {
            let _ = preferences.save(state.engine.store());
            if let Some(next) = next {
                let _ = manager.unregister(next);
            }
            return Err(error.into());
        }
        *preferences = updated;
        Ok(())
    };
    change().map_err(settings::message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_bare_function_keys_while_protecting_typing() {
        assert!(parse("F1").is_ok());
        assert!(parse("F20").is_ok());
        assert!(parse("Alt+Shift+Z").is_ok());
        assert!(parse("Z").is_err());
        assert!(parse("Shift+Z").is_err());
    }
}
