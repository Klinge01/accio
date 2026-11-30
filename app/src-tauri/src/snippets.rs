//! Snippets: text the user pastes often. Found by name in the panel, or, when the user
//! turns it on, expanded as soon as their keyword is typed in any application.

use crate::{
    desktop,
    library::{Library, Record},
    paste, settings,
    state::AppState,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager};

pub const SETTING: &str = "snippets";
const LIMIT: usize = 500;
const TEXT_LIMIT: usize = 20_000;
/// The longest keyword plus the character before it.
const TYPED_CHARS: usize = 33;

#[derive(Clone, Deserialize, Serialize)]
pub struct Snippet {
    #[serde(default)]
    pub id: u64,
    pub name: String,
    /// Typing this anywhere pastes the text. Empty for snippets used only from the panel.
    #[serde(default)]
    pub keyword: String,
    pub text: String,
}

impl Record for Snippet {
    fn id(&self) -> u64 {
        self.id
    }
    fn set_id(&mut self, id: u64) {
        self.id = id;
    }
}

fn check(others: &[Snippet], snippet: &Snippet) -> Result<()> {
    ensure!(others.len() < LIMIT, "Accio keeps up to {LIMIT} snippets");
    ensure!(
        (1..=80).contains(&snippet.name.chars().count()),
        "Give the snippet a name of up to 80 characters"
    );
    ensure!(!snippet.text.is_empty(), "Enter the text to paste");
    ensure!(
        snippet.text.chars().count() <= TEXT_LIMIT,
        "A snippet holds up to {TEXT_LIMIT} characters"
    );
    let keyword = &snippet.keyword;
    if !keyword.is_empty() {
        ensure!(
            (2..=32).contains(&keyword.len()) && keyword.bytes().all(|byte| byte.is_ascii_graphic()),
            "A keyword is 2 to 32 letters, digits or symbols, without spaces"
        );
        // A keyword inside another one would fire first and break the longer one.
        let clash = others
            .iter()
            .find(|other| !other.keyword.is_empty() && (other.keyword.ends_with(keyword) || keyword.ends_with(&other.keyword)));
        if let Some(other) = clash {
            anyhow::bail!("The keyword overlaps with {} ({})", other.name, other.keyword);
        }
    }
    Ok(())
}

fn tidy(mut snippet: Snippet) -> Snippet {
    snippet.name = snippet.name.trim().to_owned();
    snippet.keyword = snippet.keyword.trim().to_owned();
    snippet
}

/// What the panel needs to list snippets. The text itself is fetched when one is pasted.
pub fn views(snippets: &Library<Snippet>) -> Vec<Value> {
    snippets
        .all()
        .iter()
        .map(|snippet| {
            let preview: String = snippet
                .text
                .split_whitespace()
                .flat_map(|word| word.chars().chain([' ']))
                .take(120)
                .collect();
            json!({"id": snippet.id, "name": snippet.name, "keyword": snippet.keyword, "preview": preview.trim_end()})
        })
        .collect()
}

/// Fills `{date}`, `{time}` and `{clipboard}`.
fn render(text: &str) -> String {
    let mut rendered = text.to_owned();
    if rendered.contains("{clipboard}") {
        let copied = match desktop::read(TEXT_LIMIT * 4) {
            desktop::Copied::Text(text) => text,
            _ => String::new(),
        };
        rendered = rendered.replace("{clipboard}", &copied);
    }
    for (name, format) in [("{date}", c"%Y-%m-%d"), ("{time}", c"%H:%M")] {
        if rendered.contains(name) {
            rendered = rendered.replace(name, &local_time(format));
        }
    }
    rendered
}

#[cfg(target_os = "macos")]
fn local_time(format: &std::ffi::CStr) -> String {
    let mut text = [0_u8; 32];
    // SAFETY: `tm` is written by localtime_r before strftime reads it, and strftime
    // writes at most `text.len()` bytes and reports how many.
    let written = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        libc::strftime(text.as_mut_ptr().cast(), text.len(), format.as_ptr(), &tm)
    };
    String::from_utf8_lossy(&text[..written]).into_owned()
}

#[cfg(not(target_os = "macos"))]
fn local_time(_format: &std::ffi::CStr) -> String {
    String::new()
}

fn changed(app: &AppHandle) {
    sync(app);
    let _ = app.emit("launcher://preferences", ());
}

/// Saves copied text as a snippet without a keyword.
pub fn add(app: &AppHandle, name: String, text: String) -> Result<()> {
    let state = app.state::<AppState>();
    let snippet = tidy(Snippet {
        id: 0,
        name,
        keyword: String::new(),
        text,
    });
    state.snippets.put(state.engine.store(), None, snippet, check)?;
    changed(app);
    Ok(())
}

#[tauri::command]
pub async fn save_snippet(app: AppHandle, id: Option<u64>, snippet: Snippet) -> Result<u64, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let id = state
            .snippets
            .put(state.engine.store(), id, tidy(snippet), check)?;
        changed(&app);
        Ok(id)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(settings::message)
}

#[tauri::command]
pub async fn delete_snippet(app: AppHandle, id: u64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.snippets.remove(state.engine.store(), id)?;
        changed(&app);
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(settings::message)
}

/// Pastes a snippet into the previous application, or copies it (`paste: false`).
/// Returns false when the text was copied rather than pasted.
#[tauri::command]
pub async fn use_snippet(app: AppHandle, id: u64, paste: bool) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let snippet = app
            .state::<AppState>()
            .snippets
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("That snippet no longer exists"))?;
        let text = render(&snippet.text);
        if paste {
            return paste::deliver(&app, &text, false);
        }
        ensure!(desktop::write(&text, false), "Could not copy to the clipboard");
        Ok(false)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(settings::message)
}

// Typed keywords. The watcher sees key presses in every application, so it keeps as
// little as it can: the last few typed characters, in memory, cleared whenever the
// caret moves. Nothing typed is stored or logged.

struct Typed {
    recent: String,
    /// Keyword and snippet id.
    keywords: Vec<(String, u64)>,
}

static TYPED: Mutex<Typed> = Mutex::new(Typed {
    recent: String::new(),
    keywords: Vec::new(),
});
static APP: OnceLock<AppHandle> = OnceLock::new();
/// Serializes starting and stopping the watcher.
static SWITCH: Mutex<()> = Mutex::new(());

/// The snippet whose keyword `recent` now ends with. A keyword that starts with a letter
/// or digit only counts at the start of a word, so "brb" does not fire inside "herbrb".
fn completed(recent: &str, keywords: &[(String, u64)]) -> Option<(usize, u64)> {
    keywords.iter().find_map(|(keyword, id)| {
        let before = recent.strip_suffix(keyword.as_str())?;
        let word_start = !keyword.starts_with(|ch: char| ch.is_alphanumeric())
            || !before.ends_with(|ch: char| ch.is_alphanumeric());
        word_start.then_some((keyword.len(), *id))
    })
}

/// Runs on the watcher thread for every key press: it must return at once.
extern "C" fn on_key(kind: i32, chars: *const u16, length: i32) -> bool {
    // A panic must not cross into the bridge, so a poisoned lock just disables expansion.
    let Ok(mut typed) = TYPED.lock() else {
        return false;
    };
    match kind {
        0 if !chars.is_null() && length > 0 => {
            // SAFETY: the bridge passes `length` UTF-16 units that live through this call.
            let units = unsafe { std::slice::from_raw_parts(chars, length as usize) };
            typed.recent.extend(char::decode_utf16(units.iter().copied()).flatten());
        }
        1 => {
            typed.recent.pop();
            return false;
        }
        _ => {
            typed.recent.clear();
            return false;
        }
    }
    let excess = typed.recent.chars().count().saturating_sub(TYPED_CHARS);
    if excess > 0 {
        let cut = typed.recent.char_indices().nth(excess).map_or(0, |(at, _)| at);
        typed.recent.drain(..cut);
    }
    let Some((length, id)) = completed(&typed.recent, &typed.keywords) else {
        return false;
    };
    typed.recent.clear();
    drop(typed);
    // Keywords typed into Accio itself, such as in its settings, stay as typed.
    let Some(app) = APP.get().filter(|_| !desktop::app_active()) else {
        return false;
    };
    let Some(snippet) = app.state::<AppState>().snippets.get(id) else {
        return false;
    };
    // The last key is swallowed, so one character fewer is on screen.
    let _ = std::thread::Builder::new()
        .name("accio-expand".into())
        .spawn(move || paste::replace_typed(length - 1, &render(&snippet.text)));
    true
}

/// Starts or stops the watcher to match the preference and the saved keywords.
/// Returns whether it is watching.
pub fn sync(app: &AppHandle) -> bool {
    let _switch = SWITCH.lock().unwrap();
    let state = app.state::<AppState>();
    let keywords: Vec<_> = state
        .snippets
        .all()
        .into_iter()
        .filter(|snippet| !snippet.keyword.is_empty())
        .map(|snippet| (snippet.keyword, snippet.id))
        .collect();
    let wanted = state.preferences.lock().unwrap().snippet_expansion && !keywords.is_empty();
    {
        let mut typed = TYPED.lock().unwrap();
        typed.keywords = keywords;
        typed.recent.clear();
    }
    if !wanted {
        desktop::keys_stop();
        return false;
    }
    let _ = APP.set(app.clone());
    desktop::keys_start(on_key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(name: &str, keyword: &str) -> Snippet {
        Snippet {
            id: 0,
            name: name.into(),
            keyword: keyword.into(),
            text: "text".into(),
        }
    }

    #[test]
    fn keywords_fire_at_word_starts_and_symbols_fire_anywhere() {
        let keywords = vec![("brb".to_owned(), 1), (";sig".to_owned(), 2)];
        assert_eq!(completed("brb", &keywords), Some((3, 1)));
        assert_eq!(completed("ok brb", &keywords), Some((3, 1)));
        assert_eq!(completed("herbrb", &keywords), None);
        assert_eq!(completed("thanks;sig", &keywords), Some((4, 2)));
        assert_eq!(completed("br", &keywords), None);
    }

    #[test]
    fn rejects_keywords_that_would_shadow_each_other() {
        let saved = [snippet("Signature", ";sig")];
        assert!(check(&saved, &snippet("Mail", ";mail")).is_ok());
        assert!(check(&saved, &snippet("Long", "x;sig")).is_err());
        assert!(check(&saved, &snippet("Short", "ig")).is_err());
        assert!(check(&saved, &snippet("Spaced", "two words")).is_err());
        assert!(check(&saved, &snippet("Panel only", "")).is_ok());
        assert!(check(&saved, &snippet("", ";x")).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn fills_date_and_time() {
        let rendered = render("on {date} at {time}");
        assert_eq!(rendered.len(), "on 2026-01-01 at 12:00".len());
        assert!(!rendered.contains('{'));
    }
}
