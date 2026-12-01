use crate::{panel, settings, state::AppState};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio_util::sync::CancellationToken;

const RESULTS: usize = 12;
const HISTORY_LIMIT: usize = 2048;
const HISTORY_SETTING: &str = "launcher_choices";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    App,
    File,
}

#[derive(Clone, Eq, PartialEq, Serialize)]
pub struct Entry {
    kind: Kind,
    title: String,
    path: PathBuf,
    preferred: bool,
}

impl Entry {
    fn new(kind: Kind, path: PathBuf) -> Option<Self> {
        let name = match kind {
            Kind::App => path.file_stem()?,
            Kind::File => path.file_name()?,
        };
        path.to_str()?;
        let title = name.to_str()?.to_owned();
        Some(Self {
            kind,
            title,
            path,
            preferred: false,
        })
    }
}

/// What the user opened for a search, so that it comes first the next time.
#[derive(Deserialize, Serialize)]
struct Choice {
    kind: Kind,
    query: String,
    #[serde(flatten)]
    target: Target,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Target {
    /// An application or a file.
    Path(PathBuf),
    /// Something the panel lists itself, by the name it gives it: a command, a snippet,
    /// a quicklink. It is filed with the applications, since it is found by the same search.
    Entry(String),
}

#[derive(Default)]
pub struct Launcher {
    apps: Mutex<Vec<Entry>>,
    choices: Mutex<Vec<Choice>>,
    file_query: Mutex<Option<CancellationToken>>,
}

impl Launcher {
    pub fn load(store: &accio_core::store::Store) -> Result<Self> {
        let choices = store
            .setting(HISTORY_SETTING)?
            .map(|json| serde_json::from_str(&json))
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            choices: Mutex::new(choices),
            ..Self::default()
        })
    }

    fn preferred(&self, kind: Kind, query: &str) -> Option<PathBuf> {
        self.choices
            .lock()
            .unwrap()
            .iter()
            .find(|choice| choice.kind == kind && choice.query == query)
            .and_then(|choice| match &choice.target {
                Target::Path(path) => Some(path.clone()),
                Target::Entry(_) => None,
            })
    }

    /// The panel's own entries that were chosen, by the search they were chosen for.
    pub fn entries(&self) -> BTreeMap<String, String> {
        let choices = self.choices.lock().unwrap();
        choices
            .iter()
            .filter_map(|choice| match &choice.target {
                Target::Entry(entry) => Some((choice.query.clone(), entry.clone())),
                Target::Path(_) => None,
            })
            .collect()
    }

    fn remember(
        &self,
        store: &accio_core::store::Store,
        kind: Kind,
        query: String,
        target: Target,
    ) -> Result<()> {
        let saved = {
            let mut choices = self.choices.lock().unwrap();
            // One choice for each search: the latest.
            choices.retain(|choice| choice.kind != kind || choice.query != query);
            choices.insert(0, Choice { kind, query, target });
            choices.truncate(HISTORY_LIMIT);
            serde_json::to_string(&*choices)?
        };
        // Written without the lock, so that a search never waits for the disk.
        store.set_setting(HISTORY_SETTING, &saved)
    }
}

pub async fn refresh_apps(app: &AppHandle) {
    let state = app.state::<AppState>();
    if !state.preferences.lock().unwrap().navigation {
        state.launcher.apps.lock().unwrap().clear();
        return;
    }
    let local = tokio::task::spawn_blocking(standard_apps);
    let indexed = spotlight("kMDItemContentType == 'com.apple.application-bundle'", 4096).await;
    let mut paths = local.await.unwrap_or_default();
    paths.extend(indexed);
    let entries = tokio::task::spawn_blocking(move || {
        paths.retain(|path| is_app(path) && path.is_dir());
        let mut known = HashSet::new();
        paths.retain(|path| known.insert(path.canonicalize().unwrap_or_else(|_| path.clone())));
        paths.sort_unstable();
        paths
            .into_iter()
            .filter_map(|path| Entry::new(Kind::App, path))
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    let prefs = state.preferences.lock().unwrap();
    if prefs.navigation {
        let mut apps = state.launcher.apps.lock().unwrap();
        if *apps != entries {
            *apps = entries;
            drop(apps);
            drop(prefs);
            let _ = app.emit("launcher://apps", ());
        }
    }
}

fn standard_apps() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for folder in [
        "/Applications",
        "/System/Applications",
        "/System/Library/CoreServices/Applications",
    ] {
        collect_apps(Path::new(folder), 3, &mut paths);
    }
    if let Some(home) = std::env::var_os("HOME") {
        collect_apps(&PathBuf::from(home).join("Applications"), 3, &mut paths);
    }
    paths
}

fn collect_apps(folder: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if is_app(&path) && path.is_dir() {
            out.push(path);
        } else if depth > 0 && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            collect_apps(&path, depth - 1, out);
        }
    }
}

fn is_app(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
}

fn file_predicate(query: &str) -> String {
    let mut escaped = String::new();
    for ch in query.chars() {
        if matches!(ch, '\\' | '"' | '*' | '?') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    format!("kMDItemFSName == \"*{escaped}*\"cd")
}

async fn spotlight(query: &str, limit: usize) -> Vec<PathBuf> {
    let Ok(mut child) = tokio::process::Command::new("/usr/bin/mdfind")
        .args(["-0", query])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
    else {
        return Vec::new();
    };
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut paths = Vec::new();
    let mut bytes = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while paths.len() < limit {
        bytes.clear();
        match tokio::time::timeout_at(deadline, reader.read_until(0, &mut bytes)).await {
            Ok(Ok(n)) if n > 0 && bytes.pop() == Some(0) => {
                paths.push(PathBuf::from(OsString::from_vec(std::mem::take(
                    &mut bytes,
                ))));
            }
            _ => break,
        }
    }
    paths
}

fn normalize(query: &str) -> String {
    query.trim().to_lowercase()
}

fn quality(title: &str, query: &str, allow_subsequence: bool) -> Option<u8> {
    let title = title.to_lowercase();
    if title == query {
        Some(0)
    } else if title.starts_with(query) {
        Some(1)
    } else if title
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word.starts_with(query))
    {
        Some(2)
    } else if title.contains(query) {
        Some(3)
    } else if allow_subsequence {
        let mut remaining = title.chars();
        query
            .chars()
            .all(|ch| remaining.any(|candidate| candidate == ch))
            .then_some(4)
    } else {
        None
    }
}

#[tauri::command]
pub async fn launcher_search(
    state: State<'_, AppState>,
    kind: Kind,
    query: String,
) -> Result<Vec<Entry>, String> {
    let query = normalize(&query);
    if query.chars().count() > 160 {
        return Ok(Vec::new());
    }
    let enabled = |prefs: &settings::Preferences| match kind {
        Kind::App => prefs.navigation,
        Kind::File => prefs.file_search,
    };
    if !enabled(&state.preferences.lock().unwrap()) || (kind == Kind::File && query.is_empty()) {
        return Ok(Vec::new());
    }
    let cancel = CancellationToken::new();
    {
        let mut file_query = state.launcher.file_query.lock().unwrap();
        if let Some(previous) = file_query.take() {
            previous.cancel();
        }
        if kind == Kind::File {
            *file_query = Some(cancel.clone());
        }
    }
    let preferred = state.launcher.preferred(kind, &query);
    let mut entries = match kind {
        Kind::App => state.launcher.apps.lock().unwrap().clone(),
        Kind::File => {
            let predicate = file_predicate(&query);
            let paths = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Ok(Vec::new()),
                paths = spotlight(&predicate, 300) => paths,
            };
            paths
                .into_iter()
                .filter(|path| !is_app(path))
                .filter_map(|path| Entry::new(kind, path))
                .collect()
        }
    };
    if !enabled(&state.preferences.lock().unwrap()) {
        return Ok(Vec::new());
    }
    if kind == Kind::App
        && let Some(path) = &preferred
        && path.is_dir()
        && !entries.iter().any(|entry| &entry.path == path)
        && let Some(entry) = Entry::new(kind, path.clone())
    {
        entries.push(entry);
    }
    Ok(rank(entries, kind, &query, preferred.as_deref()))
}

fn rank(entries: Vec<Entry>, kind: Kind, query: &str, preferred: Option<&Path>) -> Vec<Entry> {
    let mut ranked: Vec<_> = entries
        .into_iter()
        .filter_map(|mut entry| {
            let chosen = preferred == Some(entry.path.as_path());
            entry.preferred = chosen;
            let score = quality(&entry.title, query, kind == Kind::App)
                // Spotlight already matched the filename, including diacritic-insensitive hits.
                .or((kind == Kind::File || chosen).then_some(5))?;
            Some((!chosen, score, entry))
        })
        .collect();
    ranked.sort_by(|a, b| {
        (a.0, a.1, a.2.title.len(), &a.2.title, &a.2.path).cmp(&(
            b.0,
            b.1,
            b.2.title.len(),
            &b.2.title,
            &b.2.path,
        ))
    });
    ranked
        .into_iter()
        .take(RESULTS)
        .map(|(_, _, entry)| entry)
        .collect()
}

#[tauri::command]
pub fn launcher_open(
    app: AppHandle,
    kind: Kind,
    query: String,
    path: PathBuf,
) -> Result<(), String> {
    let result = || -> Result<()> {
        let state = app.state::<AppState>();
        let allowed = {
            let prefs = state.preferences.lock().unwrap();
            match kind {
                Kind::App => prefs.navigation && is_app(&path) && path.is_dir(),
                Kind::File => prefs.file_search && !is_app(&path),
            }
        };
        ensure!(
            allowed && path.is_absolute() && path.exists(),
            "This item is no longer available"
        );
        let query = normalize(&query);
        ensure!(query.chars().count() <= 160, "Search is too long");
        app.opener().open_path(
            path.to_str().context("Unsupported filename encoding")?,
            None::<&str>,
        )?;
        if let Err(error) = state
            .launcher
            .remember(state.engine.store(), kind, query, Target::Path(path))
        {
            crate::diagnostics::log(
                &state.engine.config().home,
                &format!("Saving launcher choice: {error:#}"),
            );
        }
        if let Some(window) = app.get_webview_window("panel") {
            panel::hide(&window)?;
        }
        Ok(())
    };
    result().map_err(settings::message)
}

/// The user chose one of the panel's own entries for `query`.
#[tauri::command]
pub async fn launcher_chose(app: AppHandle, query: String, entry: String) -> Result<(), String> {
    let query = normalize(&query);
    if query.is_empty() || query.chars().count() > 160 || entry.is_empty() || entry.len() > 80 {
        return Err("Invalid choice".into());
    }
    // Saving writes to the index, which is no work for the main thread.
    tokio::task::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.launcher.remember(state.engine.store(), Kind::App, query, Target::Entry(entry))
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(settings::message)
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub fn copy_calculation(value: String) -> Result<(), String> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
    use objc2_foundation::NSString;

    // A result is a number, a date, a time or a measure: one short line.
    if value.is_empty() || value.len() > 80 || value.chars().any(char::is_control) {
        return Err("Invalid calculation".into());
    }
    let clipboard = NSPasteboard::generalPasteboard();
    clipboard.clearContents();
    if !clipboard.setString_forType(&NSString::from_str(&value), unsafe {
        NSPasteboardTypeString
    }) {
        return Err("Could not copy the result".into());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
pub fn copy_calculation(_value: String) -> Result<(), String> {
    Err("Copying calculator results requires macOS".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_match_prioritizes_prefix_and_supports_subsequence() {
        assert_eq!(quality("Goodnotes", "good", true), Some(1));
        assert_eq!(quality("PDF Goodnotes", "good", true), Some(2));
        assert_eq!(quality("Goodnotes", "gdn", true), Some(4));
        assert_eq!(quality("Goodnotes", "gdn", false), None);
    }

    #[test]
    fn opening_an_app_promotes_it_for_the_same_query_after_reload() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store =
            accio_core::store::Store::open(&directory.path().join("index.sqlite"), "test", 1)?;
        let choices = Launcher::load(&store)?;
        let goodnotes = PathBuf::from("/Applications/Goodnotes.app");
        let entries = ["Good", "Goodfood", "Goodnews", "Goodnotes"]
            .into_iter()
            .map(|name| {
                Entry::new(
                    Kind::App,
                    PathBuf::from(format!("/Applications/{name}.app")),
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        let before = rank(entries.clone(), Kind::App, "good", None);
        assert_eq!(before[3].path, goodnotes);
        choices.remember(&store, Kind::App, normalize(" GOOD "), Target::Path(goodnotes.clone()))?;
        let restored = Launcher::load(&store)?;
        let preferred = restored.preferred(Kind::App, "good").unwrap();
        assert_eq!(
            rank(entries, Kind::App, "good", Some(&preferred))[0].path,
            goodnotes
        );
        assert!(restored.preferred(Kind::File, "good").is_none());
        assert!(restored.preferred(Kind::App, "goo").is_none());
        Ok(())
    }

    #[test]
    fn spotlight_treats_user_metacharacters_as_literal() {
        assert_eq!(
            file_predicate(r#"a*"?"#),
            r#"kMDItemFSName == "*a\*\"\?*"cd"#
        );
    }

    #[test]
    fn a_chosen_command_is_remembered_in_place_of_the_app_chosen_before() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = accio_core::store::Store::open(&directory.path().join("index.sqlite"), "test", 1)?;
        // Choices saved before commands were remembered still load.
        store.set_setting(
            HISTORY_SETTING,
            r#"[{"kind":"app","query":"sett","path":"/System/Applications/System Settings.app"}]"#,
        )?;
        let launcher = Launcher::load(&store)?;
        assert_eq!(
            launcher.preferred(Kind::App, "sett"),
            Some(PathBuf::from("/System/Applications/System Settings.app"))
        );
        assert!(launcher.entries().is_empty());

        launcher.remember(&store, Kind::App, "sett".into(), Target::Entry("command:settings".into()))?;
        let reloaded = Launcher::load(&store)?;
        assert_eq!(reloaded.preferred(Kind::App, "sett"), None);
        assert_eq!(reloaded.entries().get("sett").map(String::as_str), Some("command:settings"));

        // And the other way round.
        let app = PathBuf::from("/Applications/Settings Helper.app");
        reloaded.remember(&store, Kind::App, "sett".into(), Target::Path(app.clone()))?;
        assert_eq!(reloaded.preferred(Kind::App, "sett"), Some(app));
        assert!(reloaded.entries().is_empty());
        Ok(())
    }
}
