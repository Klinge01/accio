//! Quicklinks: a keyword that opens an address, with what follows the keyword filled in.
//! `gh accio` opens a GitHub search for "accio".

use crate::{
    library::{Library, Record},
    panel, settings,
    state::AppState,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;

pub const SETTING: &str = "quicklinks";
/// Replaced by the text typed after the keyword.
const PLACEHOLDER: &str = "{query}";
const LIMIT: usize = 200;

#[derive(Clone, Deserialize, Serialize)]
pub struct Quicklink {
    #[serde(default)]
    pub id: u64,
    pub name: String,
    pub keyword: String,
    pub url: String,
}

impl Record for Quicklink {
    fn id(&self) -> u64 {
        self.id
    }
    fn set_id(&mut self, id: u64) {
        self.id = id;
    }
}

/// A first set, so the feature is not an empty list. Each one can be edited or removed.
pub fn starters() -> Vec<Quicklink> {
    [
        ("Google", "g", "https://www.google.com/search?q={query}"),
        ("GitHub", "gh", "https://github.com/search?q={query}"),
        ("YouTube", "yt", "https://www.youtube.com/results?search_query={query}"),
        ("Wikipedia", "w", "https://en.wikipedia.org/w/index.php?search={query}"),
        ("Maps", "maps", "https://maps.apple.com/?q={query}"),
    ]
    .into_iter()
    .zip(1..)
    .map(|((name, keyword, url), id)| Quicklink {
        id,
        name: name.into(),
        keyword: keyword.into(),
        url: url.into(),
    })
    .collect()
}

impl Quicklink {
    /// The address to open for `argument`, percent-encoded into the placeholder.
    fn target(&self, argument: &str) -> Result<String> {
        let argument = argument.trim();
        ensure!(
            !argument.is_empty() || !self.url.contains(PLACEHOLDER),
            "Type what to look for after {}",
            self.keyword
        );
        let encoded: String = url::form_urlencoded::byte_serialize(argument.as_bytes()).collect();
        // `+` only means a space inside a query string; `%20` is right everywhere.
        let address = self.url.replace(PLACEHOLDER, &encoded.replace('+', "%20"));
        url::Url::parse(&address).context("This quicklink's address is not valid")?;
        Ok(address)
    }
}

fn check(others: &[Quicklink], link: &Quicklink) -> Result<()> {
    ensure!(others.len() < LIMIT, "Accio keeps up to {LIMIT} quicklinks");
    ensure!(
        (1..=60).contains(&link.name.chars().count()),
        "Give the quicklink a name of up to 60 characters"
    );
    ensure!(
        (1..=32).contains(&link.keyword.chars().count()) && !link.keyword.contains(char::is_whitespace),
        "A keyword is up to 32 characters without spaces"
    );
    ensure!(
        !others.iter().any(|other| other.keyword == link.keyword),
        "Another quicklink already uses {}",
        link.keyword
    );
    ensure!(link.url.len() <= 2000, "The address is too long");
    let parsed = url::Url::parse(&link.url.replace(PLACEHOLDER, "x"))
        .context("Enter a full address, such as https://example.com/search?q={query}")?;
    ensure!(
        !matches!(parsed.scheme(), "javascript" | "data" | "vbscript"),
        "That kind of address cannot be opened"
    );
    Ok(())
}

fn tidy(mut link: Quicklink) -> Quicklink {
    link.name = link.name.trim().to_owned();
    link.keyword = link.keyword.trim().to_lowercase();
    link.url = link.url.trim().to_owned();
    link
}

pub fn load(store: &accio_core::store::Store) -> Result<Library<Quicklink>> {
    Library::load(store, SETTING, starters)
}

#[tauri::command]
pub async fn save_quicklink(app: AppHandle, id: Option<u64>, link: Quicklink) -> Result<u64, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let id = state
            .quicklinks
            .put(state.engine.store(), id, tidy(link), check)?;
        let _ = app.emit("launcher://preferences", ());
        Ok(id)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(settings::message)
}

#[tauri::command]
pub async fn delete_quicklink(app: AppHandle, id: u64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.quicklinks.remove(state.engine.store(), id)?;
        let _ = app.emit("launcher://preferences", ());
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(settings::message)
}

#[tauri::command]
pub async fn open_quicklink(app: AppHandle, id: u64, argument: String) -> Result<(), String> {
    let address = || -> Result<String> {
        ensure!(argument.chars().count() <= 500, "That is too long to search for");
        app.state::<AppState>()
            .quicklinks
            .get(id)
            .context("That quicklink no longer exists")?
            .target(&argument)
    };
    let address = address().map_err(settings::message)?;
    // Hide first: the browser coming forward is the answer, the panel must not cover it.
    if let Some(window) = app.get_webview_window("panel") {
        let _ = app.run_on_main_thread(move || {
            let _ = panel::hide(&window);
        });
    }
    tauri::async_runtime::spawn_blocking(move || app.opener().open_url(address, None::<&str>))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_the_argument_as_a_safe_address_part() -> Result<()> {
        let links = starters();
        let github = links.iter().find(|link| link.keyword == "gh").unwrap();
        assert_eq!(
            github.target(" rust & c++ / tauri ")?,
            "https://github.com/search?q=rust%20%26%20c%2B%2B%20%2F%20tauri"
        );
        assert!(github.target("  ").is_err());
        let fixed = Quicklink {
            id: 9,
            name: "Inbox".into(),
            keyword: "in".into(),
            url: "https://mail.example.com/inbox".into(),
        };
        assert_eq!(fixed.target("")?, "https://mail.example.com/inbox");
        Ok(())
    }

    #[test]
    fn accepts_app_addresses_and_rejects_script_ones() {
        let link = |keyword: &str, url: &str| Quicklink {
            id: 0,
            name: "Link".into(),
            keyword: keyword.into(),
            url: url.into(),
        };
        let saved = starters();
        assert!(check(&saved, &link("ob", "obsidian://search?query={query}")).is_ok());
        assert!(check(&saved, &link("js", "javascript:alert({query})")).is_err());
        assert!(check(&saved, &link("gh", "https://example.com")).is_err());
        assert!(check(&saved, &link("two words", "https://example.com")).is_err());
        assert!(check(&saved, &link("x", "example.com/{query}")).is_err());
    }
}
