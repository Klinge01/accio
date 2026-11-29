//! Finder icons for launcher results, served to the webview as `icon://localhost/?path=…`.

use crate::state::AppState;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::SystemTime,
};
use tauri::{
    Manager, Runtime, UriSchemeContext, UriSchemeResponder,
    http::{Request, Response, StatusCode, header},
};

/// Rows draw icons at 30 points; 64 pixels keeps them sharp on Retina displays.
const PIXELS: i32 = 64;
const CACHE_LIMIT: usize = 512;

type Cached = (Option<SystemTime>, Arc<[u8]>);
static CACHE: LazyLock<Mutex<HashMap<PathBuf, Cached>>> = LazyLock::new(Default::default);

pub fn serve<R: Runtime>(
    context: UriSchemeContext<'_, R>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let enabled = context
        .app_handle()
        .try_state::<AppState>()
        .is_some_and(|state| {
            let prefs = state.preferences.lock().unwrap();
            prefs.navigation || prefs.file_search
        });
    let path = enabled
        .then(|| requested_path(request.uri().query()))
        .flatten();
    tauri::async_runtime::spawn_blocking(move || {
        let response = match path.and_then(|path| png(&path)) {
            Some(bytes) => Response::builder()
                .header(header::CONTENT_TYPE, "image/png")
                .header(header::CACHE_CONTROL, "private, max-age=300")
                .body(bytes.to_vec()),
            None => Response::builder()
                .status(StatusCode::NOT_FOUND)
                .body(Vec::new()),
        };
        responder.respond(response.expect("static response headers"));
    });
}

fn requested_path(query: Option<&str>) -> Option<PathBuf> {
    let (_, value) =
        url::form_urlencoded::parse(query?.as_bytes()).find(|(key, _)| key == "path")?;
    let path = PathBuf::from(value.into_owned());
    (path.is_absolute() && path.exists()).then_some(path)
}

/// The icon as PNG. Re-rendered when the item changes on disk, such as an app update.
fn png(path: &Path) -> Option<Arc<[u8]>> {
    let modified = std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok();
    if let Some((at, bytes)) = CACHE.lock().unwrap().get(path)
        && *at == modified
    {
        return Some(bytes.clone());
    }
    let bytes: Arc<[u8]> = render(path)?.into();
    let mut cache = CACHE.lock().unwrap();
    if cache.len() >= CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(path.to_owned(), (modified, bytes.clone()));
    Some(bytes)
}

#[cfg(target_os = "macos")]
fn render(path: &Path) -> Option<Vec<u8>> {
    use std::{
        ffi::{CString, c_char, c_int, c_void},
        os::unix::ffi::OsStrExt,
    };

    unsafe extern "C" {
        fn accio_icon_png(path: *const c_char, pixels: c_int, length: *mut usize) -> *mut u8;
        fn free(pointer: *mut c_void);
    }

    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut length = 0;
    // SAFETY: `path` is NUL-terminated and outlives the call. A non-null result is a
    // malloc'd buffer of `length` bytes that this function copies and then frees.
    unsafe {
        let bytes = accio_icon_png(path.as_ptr(), PIXELS, &mut length);
        if bytes.is_null() {
            return None;
        }
        let png = std::slice::from_raw_parts(bytes, length).to_vec();
        free(bytes.cast());
        Some(png)
    }
}

#[cfg(not(target_os = "macos"))]
fn render(_path: &Path) -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_names_an_existing_absolute_path() {
        assert_eq!(
            requested_path(Some("path=%2FSystem%2FLibrary%2FCoreServices")),
            Some(PathBuf::from("/System/Library/CoreServices"))
        );
        assert_eq!(requested_path(Some("path=System%2FLibrary")), None);
        assert_eq!(requested_path(Some("path=%2Fno%2Fsuch%2Fitem.app")), None);
        assert_eq!(requested_path(Some("other=%2FSystem")), None);
        assert_eq!(requested_path(None), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn renders_a_cached_png_for_an_application() {
        let finder = Path::new("/System/Library/CoreServices/Finder.app");
        let first = png(finder).expect("Finder has an icon");
        assert!(first.starts_with(b"\x89PNG\r\n\x1a\n"));
        // Width and height sit at fixed offsets in the leading IHDR chunk.
        assert_eq!(first[16..24], [0, 0, 0, 64, 0, 0, 0, 64]);
        assert!(Arc::ptr_eq(&first, &png(finder).unwrap()));
    }
}
