mod actions;
mod clipboard;
mod colors;
mod commands;
mod desktop;
mod diagnostics;
mod dictation;
mod drop_target;
mod hotkeys;
mod icons;
mod launcher;
mod library;
mod panel;
mod paste;
mod places;
mod processes;
mod quicklinks;
mod settings;
mod snippets;
mod state;
mod tray;
mod voice;
mod voice_worker;
mod window;

use accio_core::{
    code::CodeService, config::Config, engine::Engine, ingest::IngestManager, lang::Lang,
    models::SidecarEmbedder,
};
use state::AppState;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{ActivationPolicy, AppHandle, Manager, WindowEvent};

const MODEL_RELEASE_AFTER: Duration = Duration::from_secs(5 * 60);
const MODEL_HELPER_STOP_AFTER: Duration = Duration::from_secs(30 * 60);
const MODEL_IDLE_CHECK_INTERVAL: Duration = Duration::from_secs(15);

fn warm_models(app: AppHandle) {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let engine = &state.engine;
        if state.preferences.lock().unwrap().eco_mode {
            return;
        }
        if let Err(error) = engine.embedder().embed_query("warm up") {
            diagnostics::log(&engine.config().home, &format!("Warming embedding model: {error:#}"));
        }
        if engine.config().translate {
            for (text, target) in [("hello", Lang::De), ("hallo", Lang::En)] {
                if state.preferences.lock().unwrap().eco_mode {
                    break;
                }
                let _ = engine.embedder().translate(text, target);
            }
        }
    });
}

/// Apps launched from Finder/launchd get PATH=/usr/bin:/bin:/usr/sbin:/sbin, so `uv`
/// (ingestion worker) and `soffice` (.ppt conversion) would not resolve. Append the
/// usual user tool dirs. Must run before any thread is spawned.
fn extend_path() {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<_> = std::env::split_paths(&current).collect();
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let extra = [
        Some("/opt/homebrew/bin".into()),
        Some("/usr/local/bin".into()),
        home.as_ref().map(|h| h.join(".local/bin")),
        home.as_ref().map(|h| h.join(".cargo/bin")),
        Some("/Applications/LibreOffice.app/Contents/MacOS".into()),
    ];
    for dir in extra.into_iter().flatten() {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    if let Ok(path) = std::env::join_paths(dirs) {
        // SAFETY: called first thing in main, before any other thread exists.
        unsafe { std::env::set_var("PATH", path) };
    }
    // A packaged app's helper project sits in the read-only bundle; uv keeps its
    // environment in Accio's data folder instead.
    if std::env::var_os("UV_PROJECT_ENVIRONMENT").is_none()
        && let Some(env) = accio_core::config::bundled_python_env()
    {
        // SAFETY: as above, no other thread exists yet.
        unsafe { std::env::set_var("UV_PROJECT_ENVIRONMENT", env) };
    }
}

fn main() {
    extend_path();
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--accio-hash-worker")
    {
        if let Err(error) = accio_core::worker::serve_hash_worker() {
            eprintln!("hash worker: {error:#}");
            std::process::exit(1);
        }
        return;
    }
    let mut app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .register_asynchronous_uri_scheme_protocol("icon", icons::serve)
        .invoke_handler(tauri::generate_handler![
            commands::ask,
            voice::voice_start,
            voice::voice_finish,
            voice::voice_cancel,
            voice::voice_speak,
            voice::voice_stop_playback,
            commands::prefetch,
            commands::warm_answer_connection,
            commands::cancel_answer,
            commands::open_citation,
            commands::use_code_scope,
            commands::hide_panel,
            settings::open_settings,
            launcher::launcher_search,
            launcher::launcher_open,
            launcher::launcher_chose,
            places::launcher_places,
            places::open_place,
            launcher::copy_calculation,
            hotkeys::choose_hotkey_target,
            hotkeys::set_hotkey,
            actions::reveal_path,
            actions::copy_text,
            actions::paste_text,
            actions::quit_app,
            actions::request_accessibility,
            clipboard::clipboard_search,
            clipboard::clipboard_paste,
            clipboard::clipboard_change,
            clipboard::clear_clipboard,
            snippets::save_snippet,
            snippets::delete_snippet,
            snippets::use_snippet,
            quicklinks::save_quicklink,
            quicklinks::delete_quicklink,
            quicklinks::open_quicklink,
            settings::take_settings_section,
            settings::dictation_status,
            dictation::dictation_history,
            dictation::use_dictation,
            dictation::change_dictation,
            window::window_action,
            processes::search_processes,
            processes::kill_process,
            colors::pick_color,
            colors::color_history,
            colors::use_color,
            colors::delete_color,
            settings::panel_options,
            settings::settings_snapshot,
            settings::change_preference,
            settings::provider_models,
            settings::test_api_key,
            settings::change_source,
            settings::source_folders,
            settings::failed_files,
            settings::pick_source,
            settings::pick_code_repository,
            settings::save_profile,
            settings::delete_profile,
            settings::use_profile,
            settings::last_prompt,
            settings::reveal_index,
            settings::reveal_logs,
            settings::embedding_status,
            settings::clear_index,
            settings::launch_at_login,
        ])
        .setup(|app| {
            let cfg = Config::load()?;
            diagnostics::log(&cfg.home, "Accio started");
            let embedder = Arc::new(SidecarEmbedder::lazy(cfg.embed_cmd.clone()));
            let engine = Engine::new(cfg, embedder.clone())?;
            let preferences = settings::Preferences::load(engine.store(), engine.config())?;
            let provider = preferences
                .answer_provider(engine.config())
                .unwrap_or_else(|error| {
                    diagnostics::log(
                        &engine.config().home,
                        &format!("Cannot load provider key: {error:#}"),
                    );
                    preferences.provider_without_key()
                });
            if let Some(id) = preferences.default_profile {
                engine.store().apply_profile(id)?;
                engine.reload_index()?;
            }
            engine.set_search_options(preferences.min_similarity, preferences.excerpts);
            let shortcut = preferences.shortcut.parse()?;
            if let Some(window) = app.get_webview_window("panel") {
                window.set_size(tauri::LogicalSize::new(
                    preferences.panel_width,
                    preferences.panel_height,
                ))?;
            }
            let handle = app.handle().clone();
            let ingest = IngestManager::with_hash_worker(
                engine.clone(),
                Arc::new(move |event| tray::on_ingest(&handle, event)),
                Some(std::env::current_exe()?),
            );
            let code = CodeService::new(engine.clone(), ingest.clone());
            let socket = engine.config().socket_path();
            if let Err(error) = accio_core::socket::serve(&socket, code.clone()) {
                diagnostics::log(
                    &engine.config().home,
                    &format!("Code search for agents unavailable: {error:#}"),
                );
            }
            let launcher = launcher::Launcher::load(engine.store()).unwrap_or_else(|error| {
                diagnostics::log(&engine.config().home, &format!("Loading launcher choices: {error:#}"));
                launcher::Launcher::default()
            });
            let log = |what: &str, error: anyhow::Error| {
                diagnostics::log(&engine.config().home, &format!("Loading {what}: {error:#}"));
            };
            let snippets = library::Library::load(engine.store(), snippets::SETTING, Vec::new)
                .unwrap_or_else(|error| {
                    log("snippets", error);
                    library::Library::with(snippets::SETTING, Vec::new())
                });
            let quicklinks = quicklinks::load(engine.store()).unwrap_or_else(|error| {
                log("quicklinks", error);
                library::Library::with(quicklinks::SETTING, quicklinks::starters())
            });
            let dictations = library::Library::load(engine.store(), dictation::SETTING, Vec::new)
                .unwrap_or_else(|error| {
                    log("dictation history", error);
                    library::Library::with(dictation::SETTING, Vec::new())
                });
            let colors = library::Library::load(engine.store(), colors::SETTING, Vec::new).unwrap_or_else(|error| {
                log("picked colours", error);
                library::Library::with(colors::SETTING, Vec::new())
            });
            let clipboard = clipboard::History::new(engine.config().home.join("clipboard.json"));
            if preferences.clipboard_history {
                clipboard.start();
            }
            app.manage(AppState {
                dictation: dictation::Dictation::new(dictations),
                clipboard,
                snippets,
                quicklinks,
                colors,
                settings_section: Mutex::new(None),
                windows: Default::default(),
                engine,
                launcher,
                ingest,
                code,
                provider: Mutex::new(provider),
                preferences: Mutex::new(preferences),
                last_prompt: Mutex::new(Vec::new()),
                scope_change: Mutex::new(()),
                answer_cancel: Mutex::new(None),
                hidden_at: Mutex::new(Some(Instant::now())),
                tray: Mutex::new(Default::default()),
                voice: Default::default(),
            });
            tray::install(app.handle())?;
            if let Err(error) = settings::register_shortcut(app.handle(), shortcut) {
                tray::show_error(
                    app.handle(),
                    format!("Registering the panel shortcut: {error}"),
                );
            }
            hotkeys::restore(app.handle());
            dictation::restore(app.handle());
            window::restore(app.handle());
            snippets::sync(app.handle());
            let handle = app.handle().clone();
            warm_models(handle.clone());
            tauri::async_runtime::spawn(async move {
                let mut apps_refresh = tokio::time::interval(Duration::from_secs(60));
                let mut idle_check = tokio::time::interval(MODEL_IDLE_CHECK_INTERVAL);
                loop {
                    tokio::select! {
                        _ = apps_refresh.tick() => launcher::refresh_apps(&handle).await,
                        _ = idle_check.tick() => {
                            let state = handle.state::<AppState>();
                            let eco_mode = state.preferences.lock().unwrap().eco_mode;
                            // Speech models reload while the user is still speaking, so
                            // they are never worth keeping in memory all day.
                            if !state.dictation.active() {
                                let idle = if eco_mode { MODEL_RELEASE_AFTER } else { MODEL_HELPER_STOP_AFTER };
                                voice::unload_idle_models(&state, idle);
                            }
                            if eco_mode {
                                let embedder = embedder.clone();
                                let handle = handle.clone();
                                let _ = tokio::task::spawn_blocking(move || {
                                    let state = handle.state::<AppState>();
                                    let eco_mode = state.preferences.lock().unwrap().eco_mode;
                                    if eco_mode {
                                        embedder.unload_if_idle(MODEL_RELEASE_AFTER, MODEL_HELPER_STOP_AFTER);
                                    }
                                }).await;
                            }
                        }
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "settings"
                && let WindowEvent::CloseRequested { api, .. } = event
            {
                api.prevent_close();
                let _ = window.hide();
            }
            if window.label() == "drop-hud"
                && let WindowEvent::DragDrop(event) = event
            {
                match event {
                    tauri::DragDropEvent::Enter { .. } => {
                        drop_target::mark_hud(window.app_handle());
                    }
                    tauri::DragDropEvent::Leave => {
                        drop_target::hide_hud_after(window.app_handle(), std::time::Duration::ZERO)
                    }
                    tauri::DragDropEvent::Drop { paths, .. } => {
                        drop_target::hide_hud_after(window.app_handle(), std::time::Duration::ZERO);
                        drop_target::drop_paths(
                            window.app_handle(),
                            paths.clone(),
                            drop_target::Origin::Tray,
                        );
                    }
                    _ => {}
                }
            }
            if window.label() == "panel"
                && let Some(panel) = window.get_webview_window("panel")
            {
                match event {
                    WindowEvent::Focused(false) if !voice::authorizing() => {
                        let _ = panel::hide(&panel);
                    }
                    WindowEvent::DragDrop(event) => {
                        use tauri::{DragDropEvent, Emitter};
                        match event {
                            DragDropEvent::Enter { .. } => {
                                let _ = panel.emit("drop://hover", true);
                            }
                            DragDropEvent::Leave => {
                                let _ = panel.emit("drop://hover", false);
                            }
                            DragDropEvent::Drop { paths, .. } => {
                                let _ = panel.emit("drop://hover", false);
                                drop_target::drop_paths(
                                    window.app_handle(),
                                    paths.clone(),
                                    drop_target::Origin::Panel,
                                );
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("starting accio");
    // A background application before its windows exist. macOS keeps a window that was
    // made by a regular application out of the Space of an application in full screen
    // for good, so the launcher would open unseen on the desktop behind it.
    app.set_activation_policy(ActivationPolicy::Accessory);
    app.run(|app, event| {
        // Leave an empty write-ahead log behind, so the next launch has none to replay.
        if let tauri::RunEvent::Exit = event
            && let Some(state) = app.try_state::<AppState>()
        {
            let _ = state.engine.store().checkpoint();
        }
    });
}
