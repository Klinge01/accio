//! Dictation into whichever app has the keyboard: hold the shortcut, speak, release, and
//! the text is pasted at the cursor. A short tap keeps listening until the next press.
//!
//! What leaves this Mac is decided here and nowhere else: the audio, only when the user
//! chose the hosted speech engine, and the transcript with the user's vocabulary, when
//! cleanup runs on a hosted model. Nothing is read from the screen or the target app.

use crate::{
    clipboard, desktop, diagnostics, hotkeys,
    library::{Library, Record},
    paste, settings, snippets,
    state::AppState,
    voice,
};
use accio_core::{
    dictation::{self as text, Cleaned, Cleanup},
    llm::{Groq, Provider},
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    ffi::{CStr, c_char},
    future::Future,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut, ShortcutState};
use tokio_util::sync::CancellationToken;

pub const SETTING: &str = "dictations";
/// The longest single dictation. At 16 kHz this is 11 MB of samples.
const LIMIT: Duration = Duration::from_secs(180);
/// A press shorter than this is a tap: keep listening until the next press.
const TAP: Duration = Duration::from_millis(350);
/// What the tab says while a dictation that a tap started is recording.
const LATCHED: &str = "Listening. Press again to finish.";
/// Cleanup that takes longer than this loses to the raw transcript.
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(8);
const HISTORY: usize = 30;
/// How long a modifier key must stay down, alone, before dictation starts. A key
/// combination typed with it, such as Option-L, arrives sooner and starts nothing.
const HOLD: Duration = Duration::from_millis(150);
const ACCESS: &str = "Allow Accio under System Settings → Privacy & Security → Accessibility, then choose this key again.";

/// One key that starts dictation when held on its own, in place of a key combination.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Modifier {
    RightOption,
    RightCommand,
    Function,
}

impl Modifier {
    /// The modifier a saved shortcut names, if it names one.
    fn named(shortcut: &str) -> Option<Self> {
        match shortcut {
            "RightOption" => Some(Self::RightOption),
            "RightCommand" => Some(Self::RightCommand),
            "Fn" => Some(Self::Function),
            _ => None,
        }
    }

    /// The key code, and the flag the key sets while it is down.
    fn key(self) -> (i32, u64) {
        match self {
            Self::RightOption => (61, 0x40),
            Self::RightCommand => (54, 0x10),
            Self::Function => (63, 0x80_0000),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::RightOption => "Right Option",
            Self::RightCommand => "Right Command",
            Self::Function => "Fn",
        }
    }
}

/// What starts dictation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Trigger {
    Shortcut(Shortcut),
    Modifier(Modifier),
}

impl Trigger {
    fn shortcut(self) -> Option<Shortcut> {
        match self {
            Self::Shortcut(shortcut) => Some(shortcut),
            Self::Modifier(_) => None,
        }
    }

    fn modifier(self) -> Option<(i32, u64)> {
        match self {
            Self::Shortcut(_) => None,
            Self::Modifier(modifier) => Some(modifier.key()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    /// The speech model on this Mac. Audio never leaves it.
    #[default]
    Local,
    /// Groq's hosted Whisper: faster on long dictation, and the audio is uploaded.
    Groq,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub shortcut: String,
    pub engine: Engine,
    /// The hosted speech model.
    pub model: String,
    /// ISO code of the spoken language, or empty to detect it.
    pub language: String,
    /// ISO code of the language to write, or empty for the spoken one.
    pub output_language: String,
    pub cleanup: bool,
    /// The model that cleans up, when cleanup runs on Groq.
    pub cleanup_model: String,
    /// The user's cleanup instructions, or empty for the default.
    pub prompt: String,
    pub vocabulary: String,
    pub sounds: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            shortcut: "Control+Alt+Space".into(),
            engine: Engine::Local,
            model: "whisper-large-v3-turbo".into(),
            language: String::new(),
            output_language: String::new(),
            cleanup: true,
            cleanup_model: "openai/gpt-oss-20b".into(),
            prompt: String::new(),
            vocabulary: String::new(),
            sounds: true,
        }
    }
}

impl Settings {
    pub fn check(&self) -> Result<Trigger> {
        let known = |code: &str| code.is_empty() || text::language_name(code).is_some();
        ensure!(known(&self.language) && known(&self.output_language), "Unsupported language");
        let model = |id: &str| !id.is_empty() && id.len() <= 100 && !id.starts_with('-');
        ensure!(model(&self.model) && model(&self.cleanup_model), "Enter a model ID");
        ensure!(
            self.prompt.len() <= 20_000 && self.vocabulary.len() <= 20_000,
            "The instructions and the vocabulary hold up to 20,000 characters each"
        );
        match Modifier::named(&self.shortcut) {
            Some(modifier) => Ok(Trigger::Modifier(modifier)),
            None => hotkeys::parse(&self.shortcut).map(Trigger::Shortcut),
        }
    }

    /// What starts dictation now, or nothing while it is turned off.
    pub fn trigger(&self) -> Option<Trigger> {
        self.enabled.then(|| self.check().ok()).flatten()
    }

    /// The trigger as shown to the user.
    pub fn shortcut_title(&self) -> &str {
        match Modifier::named(&self.shortcut) {
            Some(modifier) => modifier.title(),
            None => &self.shortcut,
        }
    }
}

/// One finished dictation, as pasted and as heard.
#[derive(Clone, Deserialize, Serialize)]
pub struct Entry {
    #[serde(default)]
    id: u64,
    text: String,
    raw: String,
    /// Seconds since 1970.
    at: u64,
}

impl Record for Entry {
    fn id(&self) -> u64 {
        self.id
    }
    fn set_id(&mut self, id: u64) {
        self.id = id;
    }
}

struct Session {
    id: u64,
    pressed: Instant,
    /// A tap started it: it runs until the next press.
    latched: bool,
    /// The microphone is open. Until then nothing that is said is recorded.
    live: bool,
    /// The recording arrived, so the Final event that follows is not silence.
    heard: bool,
    /// Recording is over; the text is on its way.
    working: bool,
    cancel: CancellationToken,
}

/// Where a press of the modifier key stands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Press {
    Up,
    /// Down for less than `HOLD`. The number tells one press from the next.
    Waiting(u64),
    /// Down, and dictation answered it.
    Down,
    /// Down with another key: a key combination, which is not for dictation.
    Combo,
}

pub struct Dictation {
    session: Mutex<Option<Session>>,
    press: Mutex<Press>,
    /// The shortcut is down. Some keyboards repeat the press while it is held.
    held: AtomicBool,
    /// The Groq connection, kept so the upload after a recording finds it open.
    client: Mutex<Option<Groq>>,
    pub history: Library<Entry>,
}

impl Dictation {
    pub fn new(history: Library<Entry>) -> Self {
        Self {
            session: Mutex::new(None),
            press: Mutex::new(Press::Up),
            held: AtomicBool::new(false),
            client: Mutex::new(None),
            history,
        }
    }

    /// A dictation is recording or being processed.
    pub fn active(&self) -> bool {
        self.session.lock().unwrap().is_some()
    }

    /// Called when the Groq key changes.
    pub fn forget_client(&self) {
        *self.client.lock().unwrap() = None;
    }
}

static APP: OnceLock<AppHandle> = OnceLock::new();

enum Outcome {
    Inserted,
    /// Accio may not paste: the text is on the clipboard.
    Copied,
    Nothing(&'static str),
    Cancelled,
}

fn settings_of(app: &AppHandle) -> Settings {
    app.state::<AppState>().preferences.lock().unwrap().dictation.clone()
}

/// Counts what the status tab was asked to do, so that a timed hide leaves a newer
/// message alone.
static TAB: AtomicU64 = AtomicU64::new(0);

/// The status tab: a black shape that hangs from the top of the display, below the notch.
/// It is drawn natively and never takes the keyboard, so the app being dictated into
/// keeps it. `lasting` hides it again after that time.
pub(crate) fn hud(app: &AppHandle, message: &str, recording: bool, lasting: Option<Duration>) {
    let turn = TAB.fetch_add(1, Ordering::Relaxed) + 1;
    let Ok(message) = std::ffi::CString::new(message) else {
        return;
    };
    // AppKit work; this is also called from worker threads.
    let _ = app.run_on_main_thread(move || desktop::badge_show(&message, recording));
    if let Some(time) = lasting {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(time).await;
            let _ = app.run_on_main_thread(move || {
                if TAB.load(Ordering::Relaxed) == turn {
                    desktop::badge_hide();
                }
            });
        });
    }
}

fn hide_hud(app: &AppHandle) {
    TAB.fetch_add(1, Ordering::Relaxed);
    let _ = app.run_on_main_thread(desktop::badge_hide);
}

fn cue(app: &AppHandle, name: &CStr) {
    if settings_of(app).sounds {
        desktop::cue(name);
    }
}

fn escape() -> Shortcut {
    Shortcut::new(None, Code::Escape)
}

/// Escape cancels, but only while a dictation is in progress: the key belongs to
/// whichever app is in front the rest of the time.
fn watch_escape(app: &AppHandle, watch: bool) {
    let shortcuts = app.global_shortcut();
    if !watch {
        if shortcuts.is_registered(escape()) {
            let _ = shortcuts.unregister(escape());
        }
        return;
    }
    let _ = shortcuts.on_shortcut(escape(), |app, _, event| {
        if event.state == ShortcutState::Pressed {
            let app = app.clone();
            let _ = app.clone().run_on_main_thread(move || cancel(&app));
        }
    });
}

fn register(app: &AppHandle, shortcut: Shortcut) -> Result<()> {
    app.global_shortcut().on_shortcut(shortcut, |app, _, event| {
        let pressed = event.state == ShortcutState::Pressed;
        let app = app.clone();
        let _ = app.clone().run_on_main_thread(move || key(&app, pressed));
    })?;
    Ok(())
}

/// Makes `after` what starts dictation, in place of `before`.
pub fn apply(app: &AppHandle, before: Option<Trigger>, after: Option<Trigger>) -> Result<()> {
    let _ = APP.set(app.clone());
    let manager = app.global_shortcut();
    let old = before.and_then(Trigger::shortcut);
    let new = after.and_then(Trigger::shortcut);
    if let Some(shortcut) = new.filter(|shortcut| !manager.is_registered(*shortcut)) {
        register(app, shortcut)
            .context("Could not register this shortcut. Check whether macOS or another app uses it.")?;
    }
    let key = after.and_then(Trigger::modifier);
    // Asked for only when the key is newly chosen, so other settings save without it.
    let allowed = key.is_none() || before == after || desktop::trusted(true);
    if !(allowed && desktop::watch_modifier(key, on_modifier)) && key.is_some() && before != after {
        desktop::watch_modifier(before.and_then(Trigger::modifier), on_modifier);
        bail!(ACCESS);
    }
    if let Some(shortcut) = old.filter(|shortcut| Some(*shortcut) != new && manager.is_registered(*shortcut)) {
        let _ = manager.unregister(shortcut);
    }
    Ok(())
}

pub fn restore(app: &AppHandle) {
    let settings = settings_of(app);
    let Some(trigger) = settings.trigger() else {
        return;
    };
    let state = app.state::<AppState>();
    let home = &state.engine.config().home;
    match trigger {
        Trigger::Shortcut(shortcut) => {
            if let Err(error) = register(app, shortcut) {
                diagnostics::log(home, &format!("Registering the dictation shortcut {}: {error:#}", settings.shortcut));
            }
        }
        Trigger::Modifier(modifier) => {
            let _ = APP.set(app.clone());
            if !desktop::watch_modifier(Some(modifier.key()), on_modifier) {
                diagnostics::log(home, &format!("The dictation key {} waits for the Accessibility permission", modifier.title()));
                await_access(app.clone());
            }
        }
    }
}

/// Starts the key watchers once macOS lets Accio watch keys. The permission is tied to
/// the app's signature, so a new build starts without it. Polls only until then.
fn await_access(app: AppHandle) {
    static WAITING: AtomicBool = AtomicBool::new(false);
    if WAITING.swap(true, Ordering::Relaxed) {
        return;
    }
    let _ = std::thread::Builder::new().name("accio-access".into()).spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(3));
            let key = settings_of(&app).trigger().and_then(Trigger::modifier);
            if key.is_none() {
                break;
            }
            if desktop::trusted(false) {
                desktop::watch_modifier(key, on_modifier);
                snippets::sync(&app);
                break;
            }
        }
        WAITING.store(false, Ordering::Relaxed);
    });
}

/// The modifier key went down (1) or up (0), or another key joined it (2). Watcher thread.
extern "C" fn on_modifier(kind: i32) {
    let Some(app) = APP.get() else { return };
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || modifier(&handle, kind));
}

/// Turns presses of the modifier key into the presses `key` expects. Main thread.
fn modifier(app: &AppHandle, kind: i32) {
    static PRESSES: AtomicU64 = AtomicU64::new(0);
    let state = app.state::<AppState>();
    let dictation = &state.dictation;
    let session = dictation.session.lock().unwrap().as_ref().map(|session| (session.latched, session.working));
    let mut press = dictation.press.lock().unwrap();
    let next = advance(*press, kind, session, || PRESSES.fetch_add(1, Ordering::Relaxed));
    *press = next.0;
    drop(press);
    match next.1 {
        Step::Nothing => {}
        Step::Wait(number) => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(HOLD).await;
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    let state = handle.state::<AppState>();
                    let mut press = state.dictation.press.lock().unwrap();
                    if *press == Press::Waiting(number) {
                        *press = Press::Down;
                        drop(press);
                        key(&handle, true);
                    }
                });
            });
        }
        Step::Press => key(app, true),
        Step::Release => key(app, false),
        Step::Tap => {
            key(app, true);
            key(app, false);
        }
        Step::Cancel => cancel(app),
        Step::Forget => dictation.held.store(false, Ordering::Relaxed),
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Step {
    Nothing,
    /// Start dictation if the key is still down, alone, after `HOLD`.
    Wait(u64),
    Press,
    Release,
    /// Pressed and released at once: dictation starts and keeps listening.
    Tap,
    /// The key turned out to be part of a key combination.
    Cancel,
    /// The press that `key` saw is over without a release it should act on.
    Forget,
}

/// What an event from the modifier key does. `session` is the dictation in progress, as
/// (latched, working).
fn advance(press: Press, kind: i32, session: Option<(bool, bool)>, number: impl FnOnce() -> u64) -> (Press, Step) {
    match (kind, press) {
        (1, Press::Up) => match session {
            // Pressed again: the dictation that a tap started ends now.
            Some((true, false)) => (Press::Down, Step::Press),
            Some(_) => (Press::Combo, Step::Nothing),
            None => {
                let number = number();
                (Press::Waiting(number), Step::Wait(number))
            }
        },
        (2, Press::Waiting(_)) => (Press::Combo, Step::Nothing),
        // Only a dictation that is being held is given up: one ended by this press goes on.
        (2, Press::Down) if session == Some((false, false)) => (Press::Combo, Step::Cancel),
        (2, Press::Down) => (Press::Combo, Step::Nothing),
        (0, Press::Waiting(_)) => (Press::Up, Step::Tap),
        (0, Press::Down) => (Press::Up, Step::Release),
        (0, Press::Combo) => (Press::Up, Step::Forget),
        _ => (press, Step::Nothing),
    }
}

/// The shortcut went down or up. Main thread.
fn key(app: &AppHandle, pressed: bool) {
    let state = app.state::<AppState>();
    let dictation = &state.dictation;
    if pressed == dictation.held.swap(pressed, Ordering::Relaxed) {
        return;
    }
    let mut session = dictation.session.lock().unwrap();
    let finish = match (session.as_mut(), pressed) {
        (None, true) => {
            drop(session);
            return begin(app);
        }
        (Some(current), true) if current.latched && !current.working => current.id,
        (Some(current), false) if !current.latched && !current.working => {
            if current.pressed.elapsed() < TAP {
                current.latched = true;
                let live = current.live;
                drop(session);
                // Before the microphone is open, the tab goes on saying so.
                if live {
                    hud(app, LATCHED, true, None);
                }
                return;
            }
            current.id
        }
        _ => return,
    };
    // The bridge answers on this thread before it returns, and the answer takes the lock.
    drop(session);
    voice::finish_recording(finish);
}

fn begin(app: &AppHandle) {
    // The tab comes first: it is what tells the user the key was understood, and nothing
    // before it may wait on a lock. It says "Listening" once the microphone is open, which
    // takes seconds over Bluetooth; the bridge reports that as event 0.
    hud(app, "Starting microphone…", false, None);
    let _ = APP.set(app.clone());
    let state = app.state::<AppState>();
    let settings = settings_of(app);
    let id = voice::next_id(app);
    *state.dictation.session.lock().unwrap() = Some(Session {
        id,
        pressed: Instant::now(),
        latched: false,
        live: false,
        heard: false,
        working: false,
        cancel: CancellationToken::new(),
    });
    watch_escape(app, true);
    voice::record(app, id, LIMIT, on_event, on_audio);
    // Get the engine ready while the user is still speaking.
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match settings.engine {
            Engine::Groq => {
                if let Some(groq) = client(&app).await {
                    groq.warm().await;
                }
            }
            Engine::Local => {
                let state = app.state::<AppState>();
                let _ = voice::speech_worker(&state)
                    .request(json!({"op": "prepare_stt"}), CancellationToken::new(), |_| {})
                    .await;
            }
        }
    });
}

/// Escape, or the same from elsewhere. Main thread.
fn cancel(app: &AppHandle) {
    let state = app.state::<AppState>();
    let working = match state.dictation.session.lock().unwrap().as_ref() {
        Some(session) => {
            session.cancel.cancel();
            session.working
        }
        None => return watch_escape(app, false),
    };
    if !working {
        // The bridge reports Cancelled, which ends the session.
        voice::cancel_recording();
    }
}

fn end(app: &AppHandle, id: u64) -> bool {
    let state = app.state::<AppState>();
    let mut session = state.dictation.session.lock().unwrap();
    if session.as_ref().is_none_or(|current| current.id != id) {
        return false;
    }
    *session = None;
    drop(session);
    watch_escape(app, false);
    true
}

/// Capture events from the bridge: 0 the microphone is open, 2 final, 3 failed,
/// 4 cancelled, 7 recording over. Main thread.
extern "C" fn on_event(id: u64, kind: i32, message: *const c_char) {
    let Some(app) = APP.get() else { return };
    let (heard, working, live, latched, cancelled) = {
        let state = app.state::<AppState>();
        let mut session = state.dictation.session.lock().unwrap();
        match session.as_mut().filter(|current| current.id == id) {
            Some(current) => {
                let live = current.live;
                current.live |= kind == 0;
                (current.heard, current.working, live, current.latched, current.cancel.is_cancelled())
            }
            None => return,
        }
    };
    match kind {
        0 => {
            // The sound is the signal to speak, so it waits for the microphone as well.
            cue(app, c"Tink");
            hud(app, if latched { LATCHED } else { "Listening…" }, true, None);
        }
        7 => {
            cue(app, c"Pop");
            hud(app, "Transcribing…", false, None);
        }
        2 if !heard => {
            end(app, id);
            hud(app, "No speech heard", false, Some(Duration::from_millis(1500)));
        }
        3 => {
            // SAFETY: the bridge passes a NUL-terminated string that lives through this call.
            let reason = unsafe { CStr::from_ptr(message) }.to_string_lossy().into_owned();
            end(app, id);
            cue(app, c"Basso");
            hud(app, &reason, false, Some(Duration::from_secs(5)));
        }
        4 if !working => {
            end(app, id);
            if live || cancelled {
                hide_hud(app);
            } else {
                // Released before the microphone was open: nothing was recorded.
                hud(app, "The microphone was not ready yet", false, Some(Duration::from_millis(2000)));
            }
        }
        _ => {}
    }
}

/// The finished recording, 16 kHz mono, lent until this returns. Main thread.
extern "C" fn on_audio(id: u64, data: *const f32, count: usize, _rate: u32, _last: bool) {
    let Some(app) = APP.get() else { return };
    if data.is_null() || count == 0 {
        return;
    }
    let cancel = {
        let state = app.state::<AppState>();
        let mut session = state.dictation.session.lock().unwrap();
        let Some(current) = session.as_mut().filter(|current| current.id == id) else {
            return;
        };
        current.heard = true;
        current.working = true;
        current.cancel.clone()
    };
    // SAFETY: the bridge passes `count` samples that live through this call.
    let samples: Arc<[f32]> = unsafe { std::slice::from_raw_parts(data, count) }.into();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let outcome = process(&app, samples, &cancel).await;
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || conclude(&handle, id, outcome));
    });
}

fn conclude(app: &AppHandle, id: u64, outcome: Result<Outcome>) {
    if !end(app, id) {
        return;
    }
    let brief = Some(Duration::from_millis(1500));
    match outcome {
        Ok(Outcome::Inserted | Outcome::Cancelled) => hide_hud(app),
        Ok(Outcome::Copied) => hud(app, "Copied. Press ⌘V to paste.", false, Some(Duration::from_secs(3))),
        Ok(Outcome::Nothing(why)) => hud(app, why, false, brief),
        Err(error) => {
            let reason = format!("{error:#}");
            diagnostics::log(&app.state::<AppState>().engine.config().home, &format!("Dictation: {reason}"));
            cue(app, c"Basso");
            hud(app, &reason, false, Some(Duration::from_secs(5)));
        }
    }
}

/// `work`, unless the user cancels first.
async fn unless_cancelled<T>(cancel: &CancellationToken, work: impl Future<Output = T>) -> Option<T> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => None,
        result = work => Some(result),
    }
}

async fn process(app: &AppHandle, samples: Arc<[f32]>, cancel: &CancellationToken) -> Result<Outcome> {
    let settings = settings_of(app);
    let terms = text::vocabulary(&settings.vocabulary);
    let Some(heard) = unless_cancelled(cancel, transcribe(app, &settings, &terms, samples, cancel)).await else {
        return Ok(Outcome::Cancelled);
    };
    let raw = text::tidy(&heard?);
    if raw.is_empty() {
        return Ok(Outcome::Nothing("No speech heard"));
    }
    let Some(refined) = unless_cancelled(cancel, refine(app, &settings, &terms, &raw, cancel)).await else {
        return Ok(Outcome::Cancelled);
    };
    let Some(cleaned) = refined else {
        return Ok(Outcome::Nothing("Only filler. Nothing inserted."));
    };
    // The window goes before the paste, which waits to give the clipboard back.
    hide_hud(app);
    let inserted = text::insertion(&cleaned);
    let handle = app.clone();
    let pasted = tauri::async_runtime::spawn_blocking(move || {
        let pasted = insert(&inserted);
        let state = handle.state::<AppState>();
        let entry = Entry { id: 0, text: cleaned, raw, at: now() };
        if let Err(error) = state.dictation.history.push(state.engine.store(), entry, HISTORY) {
            diagnostics::log(&state.engine.config().home, &format!("Saving dictation: {error:#}"));
        }
        pasted
    })
    .await??;
    Ok(if pasted { Outcome::Inserted } else { Outcome::Copied })
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Pastes at the cursor of the frontmost app, or copies when Accio may not paste.
/// Blocks for the paste and the clipboard restore.
fn insert(text: &str) -> Result<bool> {
    if desktop::trusted(false) {
        paste::replace_typed(0, text);
        return Ok(true);
    }
    ensure!(desktop::write(text, false), "Could not copy to the clipboard");
    Ok(false)
}

/// The Groq client, when the user has a Groq key. Kept for its open connection.
async fn client(app: &AppHandle) -> Option<Groq> {
    let state = app.state::<AppState>();
    if let Some(groq) = state.dictation.client.lock().unwrap().clone() {
        return Some(groq);
    }
    let handle = app.clone();
    let key = tauri::async_runtime::spawn_blocking(move || settings::groq_key(&handle))
        .await
        .ok()??;
    let groq = Groq::new(Some(key), String::new());
    *state.dictation.client.lock().unwrap() = Some(groq.clone());
    Some(groq)
}

async fn transcribe(
    app: &AppHandle,
    settings: &Settings,
    terms: &[String],
    samples: Arc<[f32]>,
    cancel: &CancellationToken,
) -> Result<String> {
    if settings.engine == Engine::Groq {
        match hosted(app, settings, terms, samples.clone()).await {
            Ok(text) => return Ok(text),
            // Offline or over a limit: the model on this Mac still works.
            Err(error) => diagnostics::log(
                &app.state::<AppState>().engine.config().home,
                &format!("Hosted transcription failed, using the local model: {error:#}"),
            ),
        }
    }
    // The local engine never falls back to the hosted one: its audio stays here.
    local(app, &samples, cancel).await
}

async fn hosted(app: &AppHandle, settings: &Settings, terms: &[String], samples: Arc<[f32]>) -> Result<String> {
    let groq = client(app).await.context("Add a Groq API key in Settings → Model")?;
    let file = tauri::async_runtime::spawn_blocking(move || desktop::flac(&samples))
        .await?
        .context("Could not encode the recording")?;
    let language = (!settings.language.is_empty()).then_some(settings.language.as_str());
    let hint = text::whisper_hint(terms);
    let heard = groq
        .transcribe(file, "audio/flac", &settings.model, language, hint.as_deref())
        .await?;
    Ok(if text::imagined(&heard.text, heard.no_speech) {
        String::new()
    } else {
        heard.text
    })
}

async fn local(app: &AppHandle, samples: &[f32], cancel: &CancellationToken) -> Result<String> {
    // SAFETY: f32 has no padding and any byte pattern is a valid u8.
    let bytes = unsafe { std::slice::from_raw_parts(samples.as_ptr().cast::<u8>(), std::mem::size_of_val(samples)) };
    let request = json!({"op": "stt", "rate": 16000, "audio": BASE64.encode(bytes)});
    let state = app.state::<AppState>();
    let mut heard = String::new();
    voice::speech_worker(&state)
        .request(request, cancel.clone(), |event| {
            if let Some(text) = event["text"].as_str() {
                heard = text.to_owned();
            }
        })
        .await
        .context("The speech model on this Mac failed")?;
    Ok(heard)
}

/// The model that cleans up: Groq when there is a key, because it answers in a few
/// hundred milliseconds, otherwise the answer provider. Command-line providers take
/// seconds to start, so they never clean up.
async fn cleaner(app: &AppHandle, settings: &Settings) -> Option<Groq> {
    if let Some(groq) = client(app).await {
        return Some(groq.with_model(settings.cleanup_model.clone()));
    }
    let provider = app.state::<AppState>().provider.lock().unwrap().clone();
    let usable = !matches!(provider.provider(), Provider::ClaudeCode | Provider::Codex)
        && (provider.has_key() || !provider.provider().requires_key());
    usable.then_some(provider)
}

/// The text to paste for `raw`, or None when the dictation was only filler. Any failure
/// of the cleanup pastes what was heard.
async fn refine(
    app: &AppHandle,
    settings: &Settings,
    terms: &[String],
    raw: &str,
    cancel: &CancellationToken,
) -> Option<String> {
    let output = text::language_name(&settings.output_language).filter(|_| settings.output_language != settings.language);
    if !settings.cleanup && output.is_none() {
        return Some(raw.to_owned());
    }
    let Some(model) = cleaner(app, settings).await else {
        return Some(raw.to_owned());
    };
    let messages = match output {
        Some(language) if !settings.cleanup => text::translation_messages(raw, language),
        _ => text::cleanup_messages(
            raw,
            &Cleanup {
                prompt: &settings.prompt,
                vocabulary: terms,
                spoken: text::language_name(&settings.language),
                output,
            },
        ),
    };
    hud(app, if settings.cleanup { "Cleaning up…" } else { "Translating…" }, false, None);
    let mut reply = String::new();
    let answered = tokio::time::timeout(
        CLEANUP_TIMEOUT,
        model.with_temperature(0.0).stream(messages, cancel.clone(), |token| reply.push_str(token)),
    )
    .await;
    if !matches!(answered, Ok(Ok(_))) {
        return Some(raw.to_owned());
    }
    match text::cleaned(raw, &reply, output.is_some()) {
        Cleaned::Text(cleaned) => Some(cleaned),
        Cleaned::Nothing => None,
        Cleaned::Rejected => Some(raw.to_owned()),
    }
}

/// Pastes the latest dictation again at the cursor. For the hotkey; main thread.
pub fn paste_last(app: &AppHandle) {
    let Some(entry) = app.state::<AppState>().dictation.history.all().pop() else {
        return hud(app, "Nothing dictated yet", false, Some(Duration::from_millis(1500)));
    };
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if matches!(insert(&text::insertion(&entry.text)), Ok(false)) {
            hud(&app, "Copied. Press ⌘V to paste.", false, Some(Duration::from_secs(3)));
        }
    });
}

/// The history for the panel, newest first: a one-line preview of each dictation.
#[tauri::command]
pub fn dictation_history(state: State<'_, AppState>) -> Vec<Value> {
    let mut entries = state.dictation.history.all();
    entries.reverse();
    entries
        .iter()
        .map(|entry| {
            json!({"id": entry.id, "title": clipboard::preview(&entry.text), "at": entry.at, "edited": entry.text != entry.raw})
        })
        .collect()
}

/// Pastes a dictation into the app the panel was opened from (`paste`), or copies it.
/// `id` null means the latest; `original` the transcript before cleanup. Returns false
/// when the text was copied rather than pasted.
#[tauri::command]
pub async fn use_dictation(app: AppHandle, id: Option<u64>, original: bool, paste: bool) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let history = &app.state::<AppState>().dictation.history;
        let entry = match id {
            Some(id) => history.get(id),
            None => history.all().pop(),
        }
        .context("Nothing dictated yet")?;
        let chosen = if original { entry.raw } else { entry.text };
        if paste {
            return paste::deliver(&app, &text::insertion(&chosen), false);
        }
        ensure!(desktop::write(&chosen, false), "Could not copy to the clipboard");
        Ok(false)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(settings::message)
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryChange {
    Delete,
    Snippet,
}

/// Changes one history entry, or with `id` null deletes them all.
#[tauri::command]
pub async fn change_dictation(app: AppHandle, id: Option<u64>, change: EntryChange) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<()> {
        let state = app.state::<AppState>();
        let history = &state.dictation.history;
        match (id, change) {
            (Some(id), EntryChange::Delete) => history.remove(state.engine.store(), id),
            (None, EntryChange::Delete) => history.clear(state.engine.store()),
            (Some(id), EntryChange::Snippet) => {
                let entry = history.get(id).context("That dictation is no longer in the history")?;
                snippets::add(&app, clipboard::preview(&entry.text).chars().take(40).collect(), entry.text)
            }
            (None, EntryChange::Snippet) => bail!("Choose a dictation"),
        }
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(settings::message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_modifier_key_dictates_alone_and_stays_out_of_key_combinations() {
        let number = || 7;
        // Held alone: dictation starts after the wait and ends on release.
        assert_eq!(advance(Press::Up, 1, None, number), (Press::Waiting(7), Step::Wait(7)));
        assert_eq!(advance(Press::Down, 0, Some((false, false)), number), (Press::Up, Step::Release));
        // Tapped: it starts at once and keeps listening; the next press ends it.
        assert_eq!(advance(Press::Waiting(7), 0, None, number), (Press::Up, Step::Tap));
        assert_eq!(advance(Press::Up, 1, Some((true, false)), number), (Press::Down, Step::Press));
        // Option-L typed quickly starts nothing, and the release does nothing either.
        assert_eq!(advance(Press::Waiting(7), 2, None, number), (Press::Combo, Step::Nothing));
        assert_eq!(advance(Press::Combo, 0, None, number), (Press::Up, Step::Forget));
        // Typed slowly, it gives up the dictation that had started.
        assert_eq!(advance(Press::Down, 2, Some((false, false)), number), (Press::Combo, Step::Cancel));
        // A key after the press that ended a latched dictation leaves the text alone.
        assert_eq!(advance(Press::Down, 2, Some((true, false)), number), (Press::Combo, Step::Nothing));
        assert_eq!(advance(Press::Down, 2, Some((true, true)), number), (Press::Combo, Step::Nothing));
        // While text is on its way, the key starts nothing new.
        assert_eq!(advance(Press::Up, 1, Some((false, true)), number), (Press::Combo, Step::Nothing));
    }

    #[test]
    fn defaults_keep_audio_on_this_mac_and_settings_are_checked() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(settings.enabled && settings.cleanup);
        assert_eq!(settings.engine, Engine::Local);
        assert!(settings.check().is_ok());
        let with = |change: fn(&mut Settings)| {
            let mut settings = Settings::default();
            change(&mut settings);
            settings.check()
        };
        assert!(with(|settings| settings.shortcut = "D".into()).is_err());
        assert_eq!(
            with(|settings| settings.shortcut = "RightOption".into()).ok(),
            Some(Trigger::Modifier(Modifier::RightOption))
        );
        assert!(with(|settings| settings.shortcut = "F6".into()).is_ok());
        assert!(with(|settings| settings.language = "xx".into()).is_err());
        assert!(with(|settings| settings.output_language = "de".into()).is_ok());
        assert!(with(|settings| settings.model = String::new()).is_err());
        assert_eq!(
            serde_json::from_str::<Settings>(r#"{"engine":"groq"}"#).unwrap().engine,
            Engine::Groq
        );
    }

    #[test]
    fn history_keeps_the_newest_dictations() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let store = accio_core::store::Store::open(&folder.path().join("index.sqlite"), "test", 1)?;
        let history: Library<Entry> = Library::load(&store, SETTING, Vec::new)?;
        for index in 0..HISTORY + 5 {
            history.push(&store, Entry { id: 0, text: format!("Text {index}."), raw: format!("text {index}"), at: 1 }, HISTORY)?;
        }
        let reloaded: Library<Entry> = Library::load(&store, SETTING, Vec::new)?;
        let entries = reloaded.all();
        assert_eq!(entries.len(), HISTORY);
        assert_eq!(entries.last().unwrap().text, format!("Text {}.", HISTORY + 4));
        assert_eq!(entries[0].text, "Text 5.");
        reloaded.clear(&store)?;
        assert!(Library::<Entry>::load(&store, SETTING, Vec::new)?.all().is_empty());
        Ok(())
    }
}
