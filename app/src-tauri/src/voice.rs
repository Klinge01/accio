use crate::{panel, state::AppState, voice_worker::VoiceWorker};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::Serialize;
use serde_json::json;
use std::sync::{Arc, atomic::AtomicBool};
use std::{
    ffi::{CStr, CString, c_char},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_global_shortcut::ShortcutState;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct VoiceState {
    sequence: AtomicU64,
    held: Mutex<Option<HeldShortcut>>,
    playback: Mutex<Playback>,
    capture: Mutex<Option<Capture>>,
    stt: VoiceWorker,
    tts: VoiceWorker,
    warmed: Mutex<Option<(String, bool)>>,
}

struct Capture {
    id: u64,
    cancel: CancellationToken,
    partial: Arc<AtomicBool>,
}

impl VoiceState {
    fn cancel_capture(&self) {
        if let Some(capture) = self.capture.lock().unwrap().take() {
            capture.cancel.cancel();
        }
    }
}

struct HeldShortcut {
    ticket: u64,
    recording: Option<u64>,
    was_visible: bool,
}

#[derive(Default)]
struct Playback {
    latest: u64,
    stopped: u64,
    cancel: CancellationToken,
}

impl Playback {
    fn accept(&mut self, id: u64) -> bool {
        if id <= self.stopped || id < self.latest {
            return false;
        }
        if id != self.latest {
            self.cancel.cancel();
            self.cancel = CancellationToken::new();
            self.latest = id;
        }
        true
    }

    fn stop(&mut self, id: Option<u64>) {
        self.stopped = self.stopped.max(id.unwrap_or(self.latest));
        if self.stopped >= self.latest {
            self.cancel.cancel();
        }
    }
}

impl VoiceState {
    fn next(&self) -> u64 {
        self.sequence.fetch_add(1, Ordering::Relaxed) + 1
    }
}

#[derive(Clone, Serialize)]
struct VoiceEvent {
    id: u64,
    kind: &'static str,
    text: String,
    mode: Option<&'static str>,
}

fn emit(app: &AppHandle, id: u64, kind: &'static str, text: String, mode: Option<&'static str>) {
    if let Some(window) = app.get_webview_window("panel") {
        let _ = window.emit_to(
            "panel",
            "voice://capture",
            VoiceEvent {
                id,
                kind,
                text,
                mode,
            },
        );
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use std::sync::OnceLock;

    static APP: OnceLock<AppHandle> = OnceLock::new();

    unsafe extern "C" {
        fn accio_voice_start(
            id: u64,
            locale: *const c_char,
            hands_free: bool,
            mlx: bool,
            callback: extern "C" fn(u64, i32, *const c_char),
            audio: extern "C" fn(u64, *const f32, usize, u32, bool),
        );
        fn accio_voice_transcribed(id: u64, text: *const c_char, final_result: bool, error: bool);
        fn accio_voice_play(
            id: u64,
            samples: *const f32,
            count: usize,
            rate: u32,
            text: *const c_char,
        );
        fn accio_voice_record(
            id: u64,
            limit: f64,
            callback: extern "C" fn(u64, i32, *const c_char),
            audio: extern "C" fn(u64, *const f32, usize, u32, bool),
        );
        fn accio_voice_finish(id: u64);
        fn accio_voice_cancel();
        fn accio_voice_authorizing() -> bool;
        fn accio_voice_speak(id: u64, text: *const c_char, locale: *const c_char);
        fn accio_voice_stop_playback();
    }

    extern "C" fn event(id: u64, kind: i32, text: *const c_char) {
        let Some(app) = APP.get() else { return };
        if kind == 5 {
            if let Some(window) = app.get_webview_window("panel") {
                let _ = window.emit_to("panel", "voice://playback-idle", id);
            }
            return;
        }
        if kind == 6 {
            // The bridge holds the utterance string through this callback.
            let text = unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned();
            if let Some(window) = app.get_webview_window("panel") {
                let _ = window.emit_to("panel", "voice://playback-start", (id, text));
            }
            return;
        }
        let kind = match kind {
            0 => "listening",
            1 => "partial",
            2 => "final",
            3 => "error",
            4 => "cancelled",
            7 => "finalizing",
            _ => return,
        };
        // The Objective-C bridge calls back synchronously with a live, NUL-terminated string.
        let text = unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned();
        emit(app, id, kind, text, None);
    }

    extern "C" fn audio(id: u64, data: *const f32, count: usize, rate: u32, final_result: bool) {
        let Some(app) = APP.get() else { return };
        if rate == 0 || count > rate as usize * 45 || (count > 0 && data.is_null()) {
            return;
        }
        let state = app.state::<AppState>();
        let (cancel, partial) = {
            let capture = state.voice.capture.lock().unwrap();
            let Some(capture) = capture.as_ref().filter(|capture| capture.id == id) else {
                return;
            };
            if !final_result && capture.partial.swap(true, Ordering::AcqRel) {
                return;
            }
            (capture.cancel.clone(), capture.partial.clone())
        };
        // The native callback lends the capture snapshot only until it returns.
        let raw = if count == 0 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(data.cast::<u8>(), count * size_of::<f32>()) }
                .to_vec()
        };
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let state = app.state::<AppState>();
            let mut transcript = String::new();
            let result = state
                .voice
                .stt
                .request(
                    json!({"op": "stt", "rate": rate, "audio": BASE64.encode(raw)}),
                    cancel.clone(),
                    |event| {
                        if let Some(text) = event["text"].as_str() {
                            transcript = text.to_owned();
                        }
                    },
                )
                .await;
            if !final_result {
                partial.store(false, Ordering::Release);
            }
            if cancel.is_cancelled() {
                return;
            }
            if result.is_err() && !final_result {
                return;
            }
            let error = result.is_err();
            if let Err(reason) = result {
                transcript = format!("MLX transcription failed: {reason}");
            }
            let text = CString::new(transcript.replace('\0', "")).unwrap_or_default();
            let _ = app.run_on_main_thread(move || {
                unsafe { accio_voice_transcribed(id, text.as_ptr(), final_result, error) };
            });
        });
    }

    pub fn play(id: u64, samples: &[f32], rate: u32, text: &CStr) {
        unsafe { accio_voice_play(id, samples.as_ptr(), samples.len(), rate, text.as_ptr()) }
    }

    pub fn start(app: &AppHandle, id: u64, locale: &CStr, hands_free: bool, mlx: bool) {
        let _ = APP.set(app.clone());
        unsafe { accio_voice_start(id, locale.as_ptr(), hands_free, mlx, event, audio) }
    }

    pub fn record(
        id: u64,
        limit: Duration,
        event: extern "C" fn(u64, i32, *const c_char),
        audio: extern "C" fn(u64, *const f32, usize, u32, bool),
    ) {
        unsafe { accio_voice_record(id, limit.as_secs_f64(), event, audio) }
    }

    pub fn finish(id: u64) {
        unsafe { accio_voice_finish(id) }
    }
    pub fn cancel() {
        unsafe { accio_voice_cancel() }
    }
    pub fn authorizing() -> bool {
        unsafe { accio_voice_authorizing() }
    }
    pub fn speak(id: u64, text: &CStr, locale: &CStr) {
        unsafe { accio_voice_speak(id, text.as_ptr(), locale.as_ptr()) }
    }
    pub fn stop_playback() {
        unsafe { accio_voice_stop_playback() }
    }
}

#[cfg(not(target_os = "macos"))]
mod native {
    use super::*;
    pub fn start(app: &AppHandle, id: u64, _: &CStr, _: bool, _: bool) {
        emit(app, id, "error", "Voice chat requires macOS.".into(), None);
    }
    pub fn record(
        _: u64,
        _: Duration,
        _: extern "C" fn(u64, i32, *const c_char),
        _: extern "C" fn(u64, *const f32, usize, u32, bool),
    ) {
    }
    pub fn finish(_: u64) {}
    pub fn cancel() {}
    pub fn authorizing() -> bool {
        false
    }
    pub fn speak(_: u64, _: &CStr, _: &CStr) {}
    pub fn play(_: u64, _: &[f32], _: u32, _: &CStr) {}
    pub fn stop_playback() {}
}

fn locale(app: &AppHandle) -> CString {
    let state = app.state::<AppState>();
    let prefs = state.preferences.lock().unwrap();
    CString::new(preferred_locale(&prefs.voice_locale)).unwrap()
}

fn preferred_locale(locale: &str) -> &'static str {
    match locale {
        "de-DE" => "de-DE",
        "en-GB" => "en-GB",
        _ => "en-US",
    }
}

fn detected_locale(text: &str, preferred: &str) -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn accio_voice_language(text: *const c_char) -> i32;
        }
        let text = CString::new(text).ok()?;
        // The bridge consumes the string synchronously and uses a fresh recognizer.
        match unsafe { accio_voice_language(text.as_ptr()) } {
            1 => Some(if preferred == "en-GB" {
                "en-GB"
            } else {
                "en-US"
            }),
            2 => Some("de-DE"),
            _ => None,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (text, preferred);
        None
    }
}

pub fn answer_locale(question: &str, spoken: bool, preferred: &str) -> Option<&'static str> {
    detected_locale(question, preferred).or_else(|| spoken.then(|| preferred_locale(preferred)))
}

fn playback_locale(text: &str, answer: &str) -> &'static str {
    // A short heading, a filename, or a product name is weaker evidence than the question.
    let mut words = text
        .split_whitespace()
        .filter(|word| word.chars().any(char::is_alphabetic));
    if words.nth(3).is_some() {
        if let Some(locale) = detected_locale(text, answer) {
            return locale;
        }
    }
    preferred_locale(answer)
}

fn start(app: &AppHandle, id: u64, mode: &'static str) {
    emit(app, id, "starting", String::new(), Some(mode));
    let state = app.state::<AppState>();
    let (mlx, read_answers) = {
        let prefs = state.preferences.lock().unwrap();
        (prefs.voice_mlx, prefs.voice_read_answers)
    };
    state.voice.cancel_capture();
    let language = locale(app);
    if mlx {
        let cancel = CancellationToken::new();
        *state.voice.capture.lock().unwrap() = Some(Capture {
            id,
            cancel,
            partial: Arc::new(AtomicBool::new(false)),
        });
        let language = language.to_string_lossy().into_owned();
        let mut warmed = state.voice.warmed.lock().unwrap();
        let key = (language.clone(), read_answers);
        if warmed.as_ref() != Some(&key) {
            *warmed = Some(key);
            warm_models(app.clone(), language, read_answers);
        }
    }
    native::start(app, id, &language, mode == "conversation", mlx);
}

fn warm_models(handle: AppHandle, language: String, read_answers: bool) {
    tauri::async_runtime::spawn(async move {
        let state = handle.state::<AppState>();
        let stt = state.voice.stt.request(
            json!({"op": "prepare_stt"}),
            CancellationToken::new(),
            |_| {},
        );
        if read_answers {
            let tts = state.voice.tts.request(
                json!({"op": "prepare_tts", "locale": language}),
                CancellationToken::new(),
                |_| {},
            );
            let _ = tokio::join!(stt, tts);
        } else {
            let _ = stt.await;
        }
    });
}

pub fn authorizing() -> bool {
    native::authorizing()
}

/// Dictation into other apps shares the microphone with the panel's voice input: one
/// capture at a time, each ended through its own callbacks. Main thread only.
pub fn record(
    app: &AppHandle,
    id: u64,
    limit: Duration,
    event: extern "C" fn(u64, i32, *const c_char),
    audio: extern "C" fn(u64, *const f32, usize, u32, bool),
) {
    app.state::<AppState>().voice.cancel_capture();
    native::record(id, limit, event, audio);
}

/// An id for the next capture, unique across the panel's voice input and dictation.
pub fn next_id(app: &AppHandle) -> u64 {
    app.state::<AppState>().voice.next()
}

pub fn finish_recording(id: u64) {
    native::finish(id);
}

pub fn cancel_recording() {
    native::cancel();
}

/// Frees the speech models that nothing has used for `after`. The next dictation or
/// spoken answer loads its model again, which takes about two seconds.
pub fn unload_idle_models(state: &AppState, after: Duration) {
    state.voice.stt.unload_if_idle(after);
    state.voice.tts.unload_if_idle(after);
}

/// The local speech model, shared with the panel's voice input.
pub fn speech_worker(state: &AppState) -> &VoiceWorker {
    &state.voice.stt
}

/// Ends the panel's capture. A dictation into another app uses the same microphone
/// bridge and is not the panel's to end.
fn cancel_panel_capture(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.voice.cancel_capture();
    if !state.dictation.active() {
        native::cancel();
    }
}

pub fn dismiss(app: &AppHandle) {
    cancel_panel_capture(app);
    stop(app, None);
    if let Some(window) = app.get_webview_window("panel") {
        let _ = window.emit_to("panel", "voice://dismissed", ());
    }
}

fn stop(app: &AppHandle, id: Option<u64>) {
    let state = app.state::<AppState>();
    let mut playback = state.voice.playback.lock().unwrap();
    playback.stop(id);
    if id.is_none_or(|id| id >= playback.latest) {
        native::stop_playback();
    }
}

pub fn shortcut(app: &AppHandle, key: ShortcutState) {
    let state = app.state::<AppState>();
    if key == ShortcutState::Released {
        let held = state.voice.held.lock().unwrap().take();
        match held {
            Some(HeldShortcut {
                recording: Some(id),
                ..
            }) => native::finish(id),
            Some(HeldShortcut { was_visible: true, .. }) => {
                if let Some(window) = app.get_webview_window("panel")
                    && let Err(error) = panel::hide(&window)
                {
                    eprintln!("hiding launcher: {error}");
                }
            }
            _ => {}
        }
        return;
    }
    let ticket = state.voice.next();
    let was_visible = app.get_webview_window("panel")
        .is_some_and(|window| window.is_visible().unwrap_or(false));
    {
        let mut held = state.voice.held.lock().unwrap();
        if held.is_some() {
            return;
        }
        *held = Some(HeldShortcut {
            ticket,
            recording: None,
            was_visible,
        });
    }
    if !was_visible && let Err(error) = panel::show(app) {
        eprintln!("showing launcher: {error}");
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(210)).await;
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let state = handle.state::<AppState>();
            {
                let mut held = state.voice.held.lock().unwrap();
                let Some(held) = held.as_mut().filter(|held| held.ticket == ticket) else {
                    return;
                };
                held.recording = Some(ticket);
            }
            if let Err(error) = panel::show(&handle) {
                eprintln!("showing voice panel: {error}");
                return;
            }
            start(&handle, ticket, "shortcut");
        });
    });
}

fn panel_only(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "panel" {
        return Err("Voice controls belong to the chat panel.".into());
    }
    Ok(())
}

fn on_panel(
    window: WebviewWindow,
    action: impl FnOnce(WebviewWindow) + Send + 'static,
) -> Result<(), String> {
    panel_only(&window)?;
    window
        .clone()
        .run_on_main_thread(move || action(window))
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn voice_start(window: WebviewWindow, conversation: bool) -> Result<(), String> {
    on_panel(window, move |window| {
        if !window.is_visible().unwrap_or(false) {
            return;
        }
        let id = window.state::<AppState>().voice.next();
        start(
            window.app_handle(),
            id,
            if conversation {
                "conversation"
            } else {
                "dictation"
            },
        );
    })
}

#[tauri::command]
pub fn voice_finish(window: WebviewWindow, id: u64) -> Result<(), String> {
    on_panel(window, move |_| native::finish(id))
}

#[tauri::command]
pub fn voice_cancel(window: WebviewWindow) -> Result<(), String> {
    on_panel(window, |window| cancel_panel_capture(window.app_handle()))
}

#[tauri::command]
pub async fn voice_speak(
    window: WebviewWindow,
    id: u64,
    text: String,
    answer_locale: Option<String>,
) -> Result<(), String> {
    panel_only(&window)?;
    if text.len() > 2048 {
        return Err("Speech excerpt is too large.".into());
    }
    let text = text.replace('\0', "");
    if text.is_empty() || !window.is_visible().unwrap_or(false) {
        return Ok(());
    }
    let state = window.state::<AppState>();
    let (read_answers, mlx) = {
        let prefs = state.preferences.lock().unwrap();
        (prefs.voice_read_answers, prefs.voice_mlx)
    };
    if !read_answers {
        return Ok(());
    }
    let cancel = {
        let mut playback = state.voice.playback.lock().unwrap();
        if !playback.accept(id) {
            return Ok(());
        }
        playback.cancel.clone()
    };
    let fallback = locale(window.app_handle());
    let language = playback_locale(
        &text,
        answer_locale
            .as_deref()
            .unwrap_or_else(|| fallback.to_str().unwrap_or("en-US")),
    );
    if !mlx {
        return on_panel(window, move |_| {
            if !cancel.is_cancelled() {
                native::speak(
                    id,
                    &CString::new(text).unwrap_or_default(),
                    &CString::new(language).unwrap_or_default(),
                );
            }
        });
    }
    let mut first = Some(CString::new(text.as_str()).unwrap_or_default());
    let handle = window.app_handle().clone();
    let result = state
        .voice
        .tts
        .request(
            json!({"op": "tts", "text": text, "locale": language}),
            cancel.clone(),
            |event| {
                let Some(data) = event["audio"]
                    .as_str()
                    .and_then(|audio| BASE64.decode(audio).ok())
                else {
                    return;
                };
                let rate = event["rate"].as_u64().unwrap_or(0);
                if !(8000..=96000).contains(&rate)
                    || data.len() < 4
                    || !data.len().is_multiple_of(4)
                {
                    return;
                }
                let samples: Vec<_> = data
                    .chunks_exact(4)
                    .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
                    .collect();
                let caption = first.take().unwrap_or_default();
                let cancel = cancel.clone();
                let _ = handle.run_on_main_thread(move || {
                    if !cancel.is_cancelled() {
                        native::play(id, &samples, rate as u32, &caption);
                    }
                });
            },
        )
        .await;
    if cancel.is_cancelled() {
        return Ok(());
    }
    result.map_err(|error| format!("MLX playback failed: {error}"))
}

#[tauri::command]
pub fn voice_stop_playback(window: WebviewWindow, id: u64) -> Result<(), String> {
    on_panel(window, move |window| stop(window.app_handle(), Some(id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn detects_each_questions_language_independently_of_settings() {
        assert_eq!(
            answer_locale("What changed after the database migration?", true, "de-DE"),
            Some("en-US")
        );
        assert_eq!(
            answer_locale(
                "Was hat sich nach der Datenmigration geändert?",
                true,
                "en-US"
            ),
            Some("de-DE")
        );
        assert_eq!(
            answer_locale("How can I roll back the migration?", false, "en-GB"),
            Some("en-GB")
        );
        assert_eq!(
            playback_locale("Die Migration wurde erfolgreich abgeschlossen.", "en-US"),
            "de-DE"
        );
        assert_eq!(playback_locale("PostgreSQL", "de-DE"), "de-DE");
    }

    #[test]
    fn stopped_playback_cannot_queue_late_fragments() {
        let mut playback = Playback::default();
        assert!(playback.accept(1));
        playback.stop(Some(1));
        assert!(!playback.accept(1));
        assert!(playback.accept(2));
        assert!(!playback.accept(1));
        playback.stop(None);
        assert!(!playback.accept(2));
        playback.stop(Some(3));
        assert!(!playback.accept(3));
        assert!(playback.accept(4));
    }
}
