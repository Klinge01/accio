//! Global hotkeys beyond the panel's own: one key for an application (pressing it again
//! hides the app), for a folder or file, or for a panel command such as clipboard history.

use crate::{diagnostics, panel, settings, state::AppState};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use tauri_plugin_opener::OpenerExt;

/// A panel command a hotkey can open directly.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Clipboard,
    Snippets,
    Notes,
    Code,
    KillProcess,
    /// Opens the dictation history in the panel.
    Dictations,
    /// Pastes the latest dictation again, without opening the panel.
    PasteDictation,
    /// Opens the colour loupe, without opening the panel.
    PickColor,
    /// Opens the picked colours in the panel.
    Colors,
}

/// Saved as `{"path": …}` or `{"command": …}` beside the key.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Target {
    Path { path: PathBuf },
    Command { command: Command },
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Hotkey {
    #[serde(flatten)]
    target: Target,
    key: String,
}

pub(crate) fn parse(key: &str) -> Result<Shortcut> {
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

impl Hotkey {
    pub(crate) fn uses(&self, shortcut: Shortcut) -> bool {
        parse(&self.key).ok() == Some(shortcut)
    }
}

fn is_app(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
}

fn register(app: &AppHandle, binding: &Hotkey, shortcut: Shortcut) -> Result<()> {
    let target = binding.target.clone();
    let bundle_id = match &target {
        Target::Path { path } if is_app(path) => bundle_identifier(path),
        _ => None,
    };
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
            let target = target.clone();
            let bundle_id = bundle_id.clone();
            let app = app.clone();
            let _ = app.clone().run_on_main_thread(move || {
                if let Err(error) = run(&app, &target, bundle_id.as_deref()) {
                    crate::tray::show_error(&app, format!("Hotkey: {error:#}"));
                }
            });
        })?;
    Ok(())
}

fn run(app: &AppHandle, target: &Target, bundle_id: Option<&str>) -> Result<()> {
    match target {
        Target::Path { path } if is_app(path) => toggle(app, path, bundle_id),
        Target::Path { path } => {
            ensure!(path.exists(), "{} has moved or been removed", path.display());
            // A folder opens in Finder; a file opens in its application.
            app.opener()
                .open_path(path.to_str().context("Unsupported path")?, None::<&str>)?;
            Ok(())
        }
        Target::Command { command: Command::PasteDictation } => {
            crate::dictation::paste_last(app);
            Ok(())
        }
        Target::Command { command: Command::PickColor } => {
            crate::colors::pick(app);
            Ok(())
        }
        Target::Command { command } => {
            let Some(window) = app.get_webview_window("panel") else {
                return Ok(());
            };
            let fresh = !window.is_visible()?;
            panel::show(app)?;
            // After `panel://shown`, which resets the panel to the launcher.
            window.emit("panel://command", serde_json::json!({"command": command, "fresh": fresh}))?;
            Ok(())
        }
    }
}

pub fn restore(app: &AppHandle) {
    let state = app.state::<AppState>();
    let preferences = state.preferences.lock().unwrap();
    for binding in &preferences.hotkeys {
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

/// Lets the user pick what a hotkey opens: an application, a folder, or a file.
#[tauri::command]
pub async fn choose_hotkey_target(
    app: AppHandle,
    window: WebviewWindow,
    kind: String,
) -> Result<Option<PathBuf>, String> {
    let path = tauri::async_runtime::spawn_blocking(move || {
        let dialog = app.dialog().file().set_parent(&window);
        let chosen = match kind.as_str() {
            "folder" => dialog.set_title("Choose a folder").blocking_pick_folder(),
            "file" => dialog.set_title("Choose a file").blocking_pick_file(),
            _ => dialog
                .set_title("Choose an application")
                .set_directory("/Applications")
                .add_filter("Applications", &["app"])
                .blocking_pick_file(),
        };
        chosen.and_then(|file| file.into_path().ok())
    })
    .await
    .map_err(|error| error.to_string())?;
    Ok(path)
}

/// Assigns `key` to `target`, or removes the target's hotkey when `key` is null.
#[tauri::command]
pub fn set_hotkey(
    app: AppHandle,
    state: State<'_, AppState>,
    target: Target,
    key: Option<String>,
) -> Result<(), String> {
    let change = || -> Result<()> {
        let target = match target {
            Target::Path { path } if key.is_some() => Target::Path {
                path: path
                    .canonicalize()
                    .context("The selected item is unavailable")?,
            },
            other => other,
        };
        let mut preferences = state.preferences.lock().unwrap();
        let prior = preferences
            .hotkeys
            .iter()
            .find(|binding| binding.target == target);
        let old = prior.map(|binding| parse(&binding.key)).transpose()?;
        let next = key.as_deref().map(parse).transpose()?;
        let manager = app.global_shortcut();
        if old == next && next.is_none_or(|shortcut| manager.is_registered(shortcut)) {
            return Ok(());
        }
        let mut updated = preferences.clone();
        updated.hotkeys.retain(|binding| binding.target != target);
        if let (Some(key), Some(next)) = (key, next) {
            ensure!(
                preferences.shortcut.parse::<Shortcut>().ok() != Some(next)
                    && preferences.dictation.shortcut.parse::<Shortcut>().ok() != Some(next)
                    && !preferences.windows.uses(next)
                    && !updated
                        .hotkeys
                        .iter()
                        .any(|binding| parse(&binding.key).ok() == Some(next)),
                "That shortcut is already assigned in Accio"
            );
            let binding = Hotkey { target, key };
            register(&app, &binding, next).context(
                "Could not register this shortcut. Check whether macOS or another app uses it.",
            )?;
            updated.hotkeys.push(binding);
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

    #[test]
    fn reads_hotkeys_saved_before_folders_and_commands_existed() -> Result<()> {
        let saved: Vec<Hotkey> = serde_json::from_str(
            r#"[{"path":"/Applications/Notes.app","key":"F5"},{"command":"clipboard","key":"Alt+Super+V"}]"#,
        )?;
        assert_eq!(
            saved[0].target,
            Target::Path {
                path: "/Applications/Notes.app".into()
            }
        );
        assert_eq!(
            saved[1].target,
            Target::Command {
                command: Command::Clipboard
            }
        );
        assert_eq!(
            serde_json::to_string(&saved[1])?,
            r#"{"command":"clipboard","key":"Alt+Super+V"}"#
        );
        // The names Settings sends for the colour commands.
        let colors: Vec<Hotkey> = serde_json::from_str(r#"[{"command":"pick_color","key":"F6"},{"command":"colors","key":"F7"}]"#)?;
        assert_eq!(colors[0].target, Target::Command { command: Command::PickColor });
        assert_eq!(colors[1].target, Target::Command { command: Command::Colors });
        Ok(())
    }
}
