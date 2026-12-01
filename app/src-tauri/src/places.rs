//! Paths typed into the launcher: "/Users/…", "~/Doc". The launcher offers the path itself
//! when it exists, and what else in its folder the last part could become.

use crate::{diagnostics, panel, settings, state::AppState};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    collections::BinaryHeap,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

/// As many as the launcher lists.
const LIMIT: usize = 12;

/// One file or folder, shaped like the launcher's other file results.
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct Place {
    kind: &'static str,
    title: String,
    path: PathBuf,
    folder: bool,
    /// How to write it in the launcher: what Tab completes to. A folder ends in a slash,
    /// so that typing on from there lists what is in it.
    typed: String,
}

impl Place {
    fn new(path: PathBuf, folder: bool, home: &Path, tilde: bool) -> Option<Self> {
        let title = match path.file_name() {
            Some(name) => name.to_str()?.to_owned(),
            None => "/".to_owned(),
        };
        let mut typed = match path.strip_prefix(home) {
            Ok(rest) if tilde => Path::new("~").join(rest).to_str()?.to_owned(),
            _ => path.to_str()?.to_owned(),
        };
        if folder && !typed.ends_with('/') {
            typed.push('/');
        }
        Some(Self { kind: "file", title, path, folder, typed })
    }
}

/// The path that `text` names, and whether it was written from "~". Text that does not
/// start at the root or at the home folder is not a path.
fn expand(text: &str, home: &Path) -> Option<(PathBuf, bool)> {
    if let Some(rest) = text.strip_prefix('~') {
        // "~" alone is the home folder with its contents, like "~/".
        let rest = rest.strip_prefix('/').or(rest.is_empty().then_some(""))?;
        return Some((home.join(rest), true));
    }
    text.starts_with('/').then(|| (PathBuf::from(text), false))
}

/// `text` without the backslashes a shell puts before spaces and the like.
fn unescaped(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        plain.push(if letter == '\\' { letters.next().unwrap_or(letter) } else { letter });
    }
    plain
}

/// A path as typed, in two: the folder up to the last slash, and what follows it. The text
/// decides, not the file system, so that "Documents/." asks for hidden files in Documents.
fn parts(path: &Path) -> Option<(&Path, &str)> {
    let whole = path.to_str()?;
    let slash = whole.rfind('/')?;
    Some((Path::new(&whole[..=slash]), &whole[slash + 1..]))
}

/// What the launcher lists for `text`: the path itself if it exists, then the entries of
/// its folder that the last part of the path begins, then those that contain it. After a
/// slash, everything in the folder. Reads one folder, so not for the main thread. Gives up
/// with nothing once `stale` says the answer is no longer wanted.
fn places(text: &str, home: &Path, stale: impl Fn() -> bool) -> Vec<Place> {
    let text = text.trim();
    // A path copied from a terminal comes in quotes or with escaped spaces.
    let text = ['"', '\'']
        .iter()
        .find_map(|quote| text.strip_prefix(*quote)?.strip_suffix(*quote))
        .unwrap_or(text);
    let Some((mut path, tilde)) = expand(text, home) else {
        return Vec::new();
    };
    if text.contains('\\')
        && !path.exists()
        && let Some((plain, _)) = expand(&unescaped(text), home)
        && parts(&plain).is_some_and(|(folder, _)| folder.exists())
    {
        path = plain;
    }
    let Some((folder, start)) = parts(&path) else {
        return Vec::new();
    };
    let listing = start.is_empty();
    let start = start.to_lowercase();

    let mut found = Vec::new();
    // "." and ".." begin the names of hidden files here.
    if !matches!(start.as_str(), "." | "..")
        && let Ok(details) = std::fs::metadata(&path)
    {
        found.extend(Place::new(path.clone(), details.is_dir(), home, tilde));
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return found;
    };
    // The best few, worst on top. Each: only contains the typed part rather than beginning
    // with it, is a file rather than a folder, its name for sorting, where it is.
    let room = LIMIT.saturating_sub(found.len());
    let mut best: BinaryHeap<(bool, bool, String, PathBuf)> = BinaryHeap::with_capacity(room + 1);
    for (number, entry) in entries.flatten().enumerate() {
        // A folder can hold many thousands of entries.
        if number % 256 == 255 && stale() {
            return Vec::new();
        }
        let Some(name) = entry.file_name().to_str().map(str::to_lowercase) else {
            continue;
        };
        // Hidden files show only when asked for by their dot.
        if name.starts_with('.') && !start.starts_with('.') {
            continue;
        }
        let within = !name.starts_with(&start);
        if (within && !name.contains(&start)) || (!listing && name == start && !found.is_empty()) {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        // A link counts as what it leads to.
        let is_folder = if kind.is_symlink() { entry.path().is_dir() } else { kind.is_dir() };
        best.push((within, !is_folder, name, entry.path()));
        if best.len() > room {
            best.pop();
        }
    }
    found.extend(
        best.into_sorted_vec()
            .into_iter()
            .filter_map(|(_, file, _, path)| Place::new(path, !file, home, tilde)),
    );
    found
}

#[tauri::command]
pub async fn launcher_places(text: String) -> Vec<Place> {
    if text.len() > 1024 {
        return Vec::new();
    }
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    // Only the latest text typed is worth an answer.
    static LATEST: AtomicU64 = AtomicU64::new(0);
    let number = LATEST.fetch_add(1, Ordering::Relaxed) + 1;
    // A folder on a network volume can take its time; nothing else waits for it here.
    tokio::task::spawn_blocking(move || places(&text, &home, || LATEST.load(Ordering::Relaxed) != number))
        .await
        .unwrap_or_default()
}

/// Whether Finder shows this folder as one file, as it does an application.
#[cfg(target_os = "macos")]
fn package(path: &Path) -> bool {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::NSString;
    path.to_str()
        .is_some_and(|path| NSWorkspace::sharedWorkspace().isFilePackageAtPath(&NSString::from_str(path)))
}

#[cfg(not(target_os = "macos"))]
fn package(_: &Path) -> bool {
    false
}

/// Has Finder open a window of its own for `folder`. Opening a folder the ordinary way
/// brings forward a window that already shows it, so Finder is asked directly; macOS
/// lets Accio do that once the user has allowed it to control Finder.
async fn finder_window(folder: &Path) -> Result<()> {
    let output = tokio::process::Command::new("/usr/bin/osascript")
        .args([
            "-e", "on run argv",
            "-e", "tell application \"Finder\"",
            "-e", "make new Finder window to (POSIX file (item 1 of argv) as alias)",
            "-e", "activate",
            "-e", "end tell",
            "-e", "end run",
        ])
        // Handed over as an argument, so nothing in the name is read as script.
        .arg(folder)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .context("start osascript")?;
    ensure!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr).trim().to_owned());
    Ok(())
}

/// Opens a typed path: a file in its default app, a folder in a new Finder window.
#[tauri::command]
pub fn open_place(app: AppHandle, path: PathBuf) -> Result<(), String> {
    let open = || -> Result<()> {
        ensure!(path.is_absolute() && path.exists(), "This item is no longer available");
        let name = path.to_str().context("Unsupported filename encoding")?.to_owned();
        if let Some(window) = app.get_webview_window("panel") {
            panel::hide(&window)?;
        }
        if !path.is_dir() || package(&path) {
            app.opener().open_path(name, None::<&str>)?;
            return Ok(());
        }
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(error) = finder_window(&path).await {
                let state = app.state::<AppState>();
                diagnostics::log(&state.engine.config().home, &format!("Opening a new Finder window: {error:#}"));
                // Without the permission the folder still opens, in a window Finder picks.
                let _ = app.opener().open_path(name, None::<&str>);
            }
        });
        Ok(())
    };
    open().map_err(settings::message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(places: &[Place]) -> Vec<&str> {
        places.iter().map(|place| place.typed.as_str()).collect()
    }

    #[test]
    fn a_typed_path_offers_itself_and_what_its_last_part_could_become() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path().canonicalize().unwrap();
        for folder in ["Documents", "Downloads", "My Folder", ".config", "Notes/old docs"] {
            std::fs::create_dir_all(home.join(folder)).unwrap();
        }
        for file in ["do.txt", "Documents/report.pdf", "Documents/.hidden", "Notes/todo.md"] {
            std::fs::write(home.join(file), "").unwrap();
        }
        let root = home.to_str().unwrap();

        // Folders that begin with the typed part come first, then files, then the rest.
        assert_eq!(typed(&places("~/Do", &home, || false)), ["~/Documents/", "~/Downloads/", "~/do.txt"]);
        assert_eq!(typed(&places("~/do", &home, || false)), ["~/Documents/", "~/Downloads/", "~/do.txt"]);
        assert_eq!(typed(&places("~/Notes/do", &home, || false)), ["~/Notes/old docs/", "~/Notes/todo.md"]);
        // The path itself is first when it exists, whatever else begins the same way.
        let exact = places("~/Documents", &home, || false);
        assert_eq!(typed(&exact), ["~/Documents/"]);
        assert_eq!((exact[0].title.as_str(), exact[0].folder, &exact[0].path), ("Documents", true, &home.join("Documents")));
        assert_eq!(typed(&places("~/do.txt", &home, || false)), ["~/do.txt"]);
        // After a slash: the folder, then everything in it that is not hidden.
        assert_eq!(typed(&places("~/Documents/", &home, || false)), ["~/Documents/", "~/Documents/report.pdf"]);
        // A dot asks for hidden files; names that only contain one follow, as with any text.
        assert_eq!(typed(&places("~/Documents/.", &home, || false)), ["~/Documents/.hidden", "~/Documents/report.pdf"]);
        assert_eq!(typed(&places("~/Documents/.h", &home, || false)), ["~/Documents/.hidden"]);
        assert_eq!(
            typed(&places("~", &home, || false)),
            ["~/", "~/Documents/", "~/Downloads/", "~/My Folder/", "~/Notes/", "~/do.txt"]
        );
        // A path from the root is completed as one from the root.
        assert_eq!(typed(&places(&format!("{root}/My"), &home, || false)), [format!("{root}/My Folder/")]);
        // As a terminal writes it.
        assert_eq!(typed(&places("~/My\\ Folder", &home, || false)), ["~/My Folder/"]);
        assert_eq!(typed(&places("'~/My Folder'", &home, || false)), ["~/My Folder/"]);
        assert_eq!(typed(&places("~/Notes/old\\ d", &home, || false)), ["~/Notes/old docs/"]);

        assert!(places("~/Nowhere/x", &home, || false).is_empty());
        assert!(places("~other/x", &home, || false).is_empty());
        assert!(places("Documents", &home, || false).is_empty());
        assert!(places("", &home, || false).is_empty());
    }

    #[test]
    fn a_long_folder_is_cut_to_what_the_launcher_lists() {
        let home = tempfile::tempdir().unwrap();
        for number in 0..40 {
            std::fs::write(home.path().join(format!("file{number:02}")), "").unwrap();
        }
        let listed = places("~/", home.path(), || false);
        assert_eq!(listed.len(), LIMIT);
        assert_eq!(listed[1].title, "file00");
        assert_eq!(listed[LIMIT - 1].title, "file10");
        // An answer nobody waits for any more is not finished.
        for number in 40..300 {
            std::fs::write(home.path().join(format!("file{number:03}")), "").unwrap();
        }
        assert!(places("~/", home.path(), || true).is_empty());
    }
}
