//! Clipboard history: the text the user copied recently, searchable from the panel.
//! Off unless the user turns it on. Text only, kept on this Mac in Accio's data folder.

use crate::{
    desktop::{self, Copied},
    paste, settings,
    state::AppState,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager, State};

/// macOS has no notification for clipboard changes, so every clipboard manager polls
/// the change counter. One tick is a single integer read; text is read only on a change.
const POLL: Duration = Duration::from_millis(500);
const UNPINNED_LIMIT: usize = 200;
const PINNED_LIMIT: usize = 50;
/// Larger copies are not history material, and skipping them bounds memory at about 16 MB.
const TEXT_LIMIT: usize = 64 * 1024;
const RESULTS: usize = 60;
const PREVIEW_CHARS: usize = 160;

#[derive(Clone, Deserialize, Serialize)]
struct Item {
    id: u64,
    text: String,
    pinned: bool,
    /// Seconds since 1970.
    at: u64,
    /// The application that was frontmost when the text was copied.
    app: Option<PathBuf>,
}

/// What the panel shows for one item. The full text stays here until it is pasted.
#[derive(Serialize)]
pub struct Clip {
    id: u64,
    title: String,
    pinned: bool,
    at: u64,
    app: Option<PathBuf>,
}

#[derive(Default)]
struct Items {
    /// Newest first.
    list: Vec<Item>,
    last_id: u64,
}

pub struct History {
    file: PathBuf,
    items: Mutex<Items>,
    /// Set by any change; the watcher thread writes the file, so no command waits on disk.
    dirty: AtomicBool,
    enabled: AtomicBool,
    /// Set when the user turns history off: the next watcher thread to look deletes the file.
    forget: AtomicBool,
    /// Bumped on every start and stop, which ends the watcher thread of an earlier start.
    generation: AtomicU64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

pub(crate) fn preview(text: &str) -> String {
    let mut title = String::with_capacity(PREVIEW_CHARS);
    let (mut space, mut length) = (false, 0);
    for ch in text.trim_start().chars() {
        if length >= PREVIEW_CHARS {
            title.push('…');
            break;
        }
        if ch.is_whitespace() {
            space = true;
            continue;
        }
        if space {
            title.push(' ');
            length += 1;
        }
        space = false;
        title.push(ch);
        length += 1;
    }
    title
}

/// Case-insensitive search without allocating for the usual ASCII query.
fn contains(text: &str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    if query.is_ascii() {
        let (text, query) = (text.as_bytes(), query.as_bytes());
        text.len() >= query.len()
            && text
                .windows(query.len())
                .any(|window| window.eq_ignore_ascii_case(query))
    } else {
        text.to_lowercase().contains(query)
    }
}

impl History {
    pub fn new(file: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            file,
            items: Mutex::default(),
            dirty: AtomicBool::new(false),
            enabled: AtomicBool::new(false),
            forget: AtomicBool::new(false),
            generation: AtomicU64::new(0),
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// Starts recording. The saved history is read on the watcher thread, so turning
    /// this on at launch costs the launch nothing.
    pub fn start(self: &Arc<Self>) {
        if self.enabled.swap(true, Ordering::Relaxed) {
            return;
        }
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let history = self.clone();
        let spawned = thread::Builder::new()
            .name("accio-clipboard".into())
            .spawn(move || history.watch(generation));
        if spawned.is_err() {
            self.enabled.store(false, Ordering::Relaxed);
        }
    }

    /// Stops recording and forgets everything, in memory and on disk.
    pub fn stop(&self) {
        self.enabled.store(false, Ordering::Relaxed);
        self.forget.store(true, Ordering::Relaxed);
        self.generation.fetch_add(1, Ordering::Relaxed);
        *self.items.lock().unwrap() = Items::default();
    }

    fn watch(&self, generation: u64) {
        let current = || self.generation.load(Ordering::Relaxed) == generation;
        if self.forget.swap(false, Ordering::Relaxed) {
            let _ = std::fs::remove_file(&self.file);
        } else if let Ok(saved) = std::fs::read(&self.file)
            && let Ok(list) = serde_json::from_slice::<Vec<Item>>(&saved)
            && current()
        {
            let mut items = self.items.lock().unwrap();
            items.last_id = list.iter().map(|item| item.id).max().unwrap_or(0);
            items.list = list;
        }
        // What was copied before this started is not recorded.
        let mut seen = desktop::change_count();
        while current() {
            thread::sleep(POLL);
            let count = desktop::change_count();
            if count != seen {
                seen = count;
                if let Copied::Text(text) = desktop::read(TEXT_LIMIT)
                    && self.record(text, desktop::frontmost_path())
                {
                    self.dirty.store(true, Ordering::Relaxed);
                }
            }
            if current() && self.dirty.swap(false, Ordering::Relaxed) {
                let _ = self.save();
            }
        }
        if self.forget.swap(false, Ordering::Relaxed) {
            let _ = std::fs::remove_file(&self.file);
        }
    }

    /// Puts `text` at the top. Returns false when nothing changed.
    fn record(&self, text: String, app: Option<PathBuf>) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        let mut items = self.items.lock().unwrap();
        let pinned = match items.list.iter().position(|item| item.text == text) {
            Some(0) => return false,
            Some(index) => items.list.remove(index).pinned,
            None => false,
        };
        items.last_id += 1;
        let id = items.last_id;
        items.list.insert(
            0,
            Item {
                id,
                text,
                pinned,
                at: now(),
                app,
            },
        );
        let mut unpinned = 0;
        items.list.retain(|item| {
            item.pinned || {
                unpinned += 1;
                unpinned <= UNPINNED_LIMIT
            }
        });
        true
    }

    fn save(&self) -> Result<()> {
        // Copy under the lock, serialize outside it: a search never waits on the encoding.
        let list = self.items.lock().unwrap().list.clone();
        let json = serde_json::to_vec(&list)?;
        drop(list);
        let partial = self.file.with_extension("json.partial");
        {
            use std::{fs::OpenOptions, io::Write};
            let mut options = OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                // Copied text can be private: readable by the user only.
                options.mode(0o600);
            }
            options.open(&partial)?.write_all(&json)?;
        }
        std::fs::rename(&partial, &self.file)?;
        Ok(())
    }

    /// Pinned items first, then newest first.
    fn search(&self, query: &str) -> Vec<Clip> {
        let query = query.trim().to_lowercase();
        let query = query.as_str();
        let items = self.items.lock().unwrap();
        let matching = |pinned: bool| {
            items
                .list
                .iter()
                .filter(move |item| item.pinned == pinned && contains(&item.text, query))
        };
        matching(true)
            .chain(matching(false))
            .take(RESULTS)
            .map(|item| Clip {
                id: item.id,
                title: preview(&item.text),
                pinned: item.pinned,
                at: item.at,
                app: item.app.clone(),
            })
            .collect()
    }

    fn text(&self, id: u64) -> Result<String> {
        self.items
            .lock()
            .unwrap()
            .list
            .iter()
            .find(|item| item.id == id)
            .map(|item| item.text.clone())
            .context("That item is no longer in the clipboard history")
    }

    fn pin(&self, id: u64, pinned: bool) -> Result<()> {
        let mut items = self.items.lock().unwrap();
        ensure!(
            !pinned || items.list.iter().filter(|item| item.pinned).count() < PINNED_LIMIT,
            "Unpin an item first: {PINNED_LIMIT} are pinned"
        );
        let item = items
            .list
            .iter_mut()
            .find(|item| item.id == id)
            .context("That item is no longer in the clipboard history")?;
        item.pinned = pinned;
        self.dirty.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn delete(&self, id: u64) {
        self.items.lock().unwrap().list.retain(|item| item.id != id);
        self.dirty.store(true, Ordering::Relaxed);
    }

    fn clear(&self) {
        self.items.lock().unwrap().list.clear();
        self.dirty.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
pub async fn clipboard_search(state: State<'_, AppState>, query: String) -> Result<Vec<Clip>, String> {
    if !state.clipboard.enabled() {
        return Err("Turn on clipboard history in Settings → Launcher.".into());
    }
    if query.chars().count() > 160 {
        return Ok(Vec::new());
    }
    Ok(state.clipboard.search(&query))
}

/// Pastes an item into the previous application. False means it was copied instead.
#[tauri::command]
pub async fn clipboard_paste(app: AppHandle, id: u64) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let text = app.state::<AppState>().clipboard.text(id)?;
        paste::deliver(&app, &text, true)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(settings::message)
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClipChange {
    Copy,
    Pin { pinned: bool },
    Delete,
    Snippet,
}

#[tauri::command]
pub async fn clipboard_change(app: AppHandle, id: u64, change: ClipChange) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<()> {
        let state = app.state::<AppState>();
        let history = &state.clipboard;
        match change {
            ClipChange::Copy => {
                ensure!(desktop::write(&history.text(id)?, false), "Could not copy to the clipboard");
            }
            ClipChange::Pin { pinned } => history.pin(id, pinned)?,
            ClipChange::Delete => history.delete(id),
            ClipChange::Snippet => {
                let text = history.text(id)?;
                crate::snippets::add(&app, preview(&text).chars().take(40).collect(), text)?;
            }
        }
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(settings::message)
}

#[tauri::command]
pub fn clear_clipboard(state: State<'_, AppState>) {
    state.clipboard.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history() -> (tempfile::TempDir, Arc<History>) {
        let folder = tempfile::tempdir().unwrap();
        let history = History::new(folder.path().join("clipboard.json"));
        (folder, history)
    }

    #[test]
    fn recopying_moves_an_item_to_the_top_and_keeps_its_pin() -> Result<()> {
        let (_folder, history) = history();
        assert!(history.record("first".into(), None));
        assert!(history.record("second".into(), None));
        assert!(!history.record("second".into(), None));
        assert!(!history.record("  \n".into(), None));
        let first = history.search("FIRST")[0].id;
        history.pin(first, true)?;
        assert!(history.record("first".into(), None));
        let all = history.search("");
        assert_eq!(all.len(), 2);
        assert!(all[0].pinned && all[0].title == "first");
        assert_eq!(history.text(all[1].id)?, "second");
        Ok(())
    }

    #[test]
    fn history_is_bounded_but_pins_survive() -> Result<()> {
        let (_folder, history) = history();
        history.record("keep me".into(), None);
        history.pin(history.search("keep")[0].id, true)?;
        for index in 0..UNPINNED_LIMIT + 25 {
            history.record(format!("item {index}"), None);
        }
        let items = history.items.lock().unwrap();
        assert_eq!(items.list.len(), UNPINNED_LIMIT + 1);
        assert!(items.list.iter().any(|item| item.text == "keep me"));
        assert!(!items.list.iter().any(|item| item.text == "item 0"));
        Ok(())
    }

    #[test]
    fn saved_history_is_private_and_reloads() -> Result<()> {
        let (_folder, history) = history();
        history.record("line one\n\tline   two".into(), Some("/Applications/Notes.app".into()));
        history.save()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(history.file.metadata()?.permissions().mode() & 0o777, 0o600);
        }
        let saved: Vec<Item> = serde_json::from_slice(&std::fs::read(&history.file)?)?;
        assert_eq!(saved[0].text, "line one\n\tline   two");
        assert_eq!(history.search("")[0].title, "line one line two");
        Ok(())
    }

    #[test]
    fn search_ignores_case_for_ascii_and_other_scripts() {
        assert!(contains("Grüße aus Wien", "grüße"));
        assert!(contains("Invoice INV-2041", "inv-20"));
        assert!(!contains("abc", "abcd"));
        assert!(contains("anything", ""));
    }
}
