//! The clipboard, synthetic keystrokes and the typed-keyword watcher (`native/desktop.m`).

/// What the clipboard held when it was read.
pub enum Copied {
    Text(String),
    /// A secret, a transient item, or text over the size limit. Never recorded.
    Skipped,
    Nothing,
}

/// Called on the watcher's own thread for each key press. See `native/desktop.m`.
pub type KeyHandler = extern "C" fn(kind: i32, chars: *const u16, length: i32) -> bool;
/// Called on the watcher's thread when the watched modifier key goes down (1) or up (0),
/// and when another key is pressed while it is down (2).
pub type ModifierHandler = extern "C" fn(kind: i32);

#[cfg(target_os = "macos")]
mod native {
    use super::{Copied, KeyHandler, ModifierHandler};
    use std::{
        ffi::{CStr, CString, c_char, c_int, c_long, c_void},
        os::unix::ffi::OsStrExt,
        path::{Path, PathBuf},
    };

    unsafe extern "C" {
        fn accio_clipboard_change_count() -> c_long;
        fn accio_clipboard_text(limit: usize, skipped: *mut bool) -> *mut c_char;
        fn accio_clipboard_write(text: *const c_char, transient: bool) -> bool;
        fn accio_clipboard_snapshot() -> *mut c_void;
        fn accio_clipboard_restore(snapshot: *mut c_void, expected: c_long);
        fn accio_accessibility_trusted(prompt: bool) -> bool;
        fn accio_post_paste();
        fn accio_post_backspaces(count: c_int);
        fn accio_frontmost_pid() -> c_int;
        fn accio_frontmost_path() -> *mut c_char;
        fn accio_app_active() -> bool;
        fn accio_activate_pid(pid: c_int) -> bool;
        fn accio_quit_app(path: *const c_char) -> c_int;
        fn accio_keys_start(handler: KeyHandler) -> bool;
        fn accio_keys_stop();
        fn accio_modifier_watch(key: c_int, mask: u64, handler: ModifierHandler) -> bool;
        fn accio_audio_flac(samples: *const f32, count: usize, length: *mut usize) -> *mut u8;
        fn accio_audio_cue(name: *const c_char);
        fn accio_badge_show(message: *const c_char, recording: bool);
        fn accio_badge_hide();
        fn free(pointer: *mut c_void);
    }

    /// 16 kHz mono samples as a FLAC file, the smallest thing a speech API accepts.
    pub fn flac(samples: &[f32]) -> Option<Vec<u8>> {
        let mut length = 0;
        // SAFETY: `samples` outlives the call. A non-null result is a malloc'd buffer of
        // `length` bytes that is copied and freed here.
        unsafe {
            let bytes = accio_audio_flac(samples.as_ptr(), samples.len(), &mut length);
            if bytes.is_null() {
                return None;
            }
            let file = std::slice::from_raw_parts(bytes, length).to_vec();
            free(bytes.cast());
            Some(file)
        }
    }

    /// Plays a system alert sound, such as "Tink", without waiting for it.
    pub fn cue(name: &CStr) {
        // SAFETY: `name` is NUL-terminated and outlives the call.
        unsafe { accio_audio_cue(name.as_ptr()) }
    }

    /// Takes ownership of a malloc'd C string from the bridge.
    unsafe fn owned(text: *mut c_char) -> Option<String> {
        if text.is_null() {
            return None;
        }
        // SAFETY: the bridge returns NUL-terminated UTF-8 that this function frees once.
        unsafe {
            let value = CStr::from_ptr(text).to_string_lossy().into_owned();
            free(text.cast());
            Some(value)
        }
    }

    pub fn change_count() -> i64 {
        // SAFETY: no arguments; the bridge drains its own autorelease pool.
        unsafe { accio_clipboard_change_count() as i64 }
    }

    pub fn read(limit: usize) -> Copied {
        let mut skipped = false;
        // SAFETY: `skipped` outlives the call and the result is freed by `owned`.
        match unsafe { owned(accio_clipboard_text(limit, &mut skipped)) } {
            Some(text) => Copied::Text(text),
            None if skipped => Copied::Skipped,
            None => Copied::Nothing,
        }
    }

    pub fn write(text: &str, transient: bool) -> bool {
        let Ok(text) = CString::new(text.replace('\0', "")) else {
            return false;
        };
        // SAFETY: `text` is NUL-terminated and outlives the call.
        unsafe { accio_clipboard_write(text.as_ptr(), transient) }
    }

    /// The clipboard's full contents, held until `restore`.
    pub struct Snapshot(*mut c_void);
    // SAFETY: the pointer is an owned, immutable array that only `restore` touches.
    unsafe impl Send for Snapshot {}

    pub fn snapshot() -> Snapshot {
        // SAFETY: returns a retained object that `restore` releases exactly once.
        Snapshot(unsafe { accio_clipboard_snapshot() })
    }

    pub fn restore(snapshot: Snapshot, expected: i64) {
        // SAFETY: `snapshot` came from `accio_clipboard_snapshot` and is consumed here.
        unsafe { accio_clipboard_restore(snapshot.0, expected as c_long) }
    }

    pub fn trusted(prompt: bool) -> bool {
        // SAFETY: plain query; with `prompt` macOS shows its own permission dialog.
        unsafe { accio_accessibility_trusted(prompt) }
    }

    pub fn post_paste() {
        // SAFETY: posts two key events; no pointers involved.
        unsafe { accio_post_paste() }
    }

    pub fn post_backspaces(count: usize) {
        // SAFETY: as above.
        unsafe { accio_post_backspaces(count.min(64) as c_int) }
    }

    pub fn frontmost_pid() -> i32 {
        // SAFETY: plain query.
        unsafe { accio_frontmost_pid() }
    }

    pub fn frontmost_path() -> Option<PathBuf> {
        // SAFETY: the result is freed by `owned`.
        unsafe { owned(accio_frontmost_path()) }.map(PathBuf::from)
    }

    pub fn app_active() -> bool {
        // SAFETY: plain query.
        unsafe { accio_app_active() }
    }

    pub fn activate(pid: i32) -> bool {
        // SAFETY: plain call; an unknown pid returns false.
        unsafe { accio_activate_pid(pid) }
    }

    pub fn quit_app(path: &Path) -> usize {
        let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
            return 0;
        };
        // SAFETY: `path` is NUL-terminated and outlives the call.
        unsafe { accio_quit_app(path.as_ptr()).max(0) as usize }
    }

    /// Shows `message` in the status tab at the top of the display, with a dot while the
    /// microphone is live. Main thread.
    pub fn badge_show(message: &CStr, recording: bool) {
        // SAFETY: the bridge copies the string before it returns.
        unsafe { accio_badge_show(message.as_ptr(), recording) }
    }

    /// Main thread.
    pub fn badge_hide() {
        // SAFETY: takes no arguments; hides the tab if it exists.
        unsafe { accio_badge_hide() }
    }

    pub fn keys_start(handler: KeyHandler) -> bool {
        // SAFETY: `handler` is a plain function that stays valid for the process lifetime.
        unsafe { accio_keys_start(handler) }
    }

    pub fn keys_stop() {
        // SAFETY: stops watching typed keys; the bridge ends its thread when nothing is watched.
        unsafe { accio_keys_stop() }
    }

    /// Watches one modifier key, given as its key code and the flag it sets while down,
    /// or none for `None`. Returns whether the watcher runs: it needs Accessibility.
    pub fn watch_modifier(key: Option<(i32, u64)>, handler: ModifierHandler) -> bool {
        let (code, mask) = key.unwrap_or((0, 0));
        // SAFETY: `handler` is a plain function that stays valid for the process lifetime.
        unsafe { accio_modifier_watch(code, mask, handler) }
    }
}

#[cfg(not(target_os = "macos"))]
mod native {
    use super::{Copied, KeyHandler, ModifierHandler};
    use std::path::{Path, PathBuf};

    pub struct Snapshot;
    pub fn change_count() -> i64 { 0 }
    pub fn read(_limit: usize) -> Copied { Copied::Nothing }
    pub fn write(_text: &str, _transient: bool) -> bool { false }
    pub fn snapshot() -> Snapshot { Snapshot }
    pub fn restore(_snapshot: Snapshot, _expected: i64) {}
    pub fn trusted(_prompt: bool) -> bool { false }
    pub fn post_paste() {}
    pub fn post_backspaces(_count: usize) {}
    pub fn frontmost_pid() -> i32 { 0 }
    pub fn frontmost_path() -> Option<PathBuf> { None }
    pub fn app_active() -> bool { false }
    pub fn activate(_pid: i32) -> bool { false }
    pub fn quit_app(_path: &Path) -> usize { 0 }
    pub fn keys_start(_handler: KeyHandler) -> bool { false }
    pub fn keys_stop() {}
    pub fn watch_modifier(_key: Option<(i32, u64)>, _handler: ModifierHandler) -> bool { false }
    pub fn badge_show(_message: &std::ffi::CStr, _recording: bool) {}
    pub fn badge_hide() {}
    pub fn flac(_samples: &[f32]) -> Option<Vec<u8>> { None }
    pub fn cue(_name: &std::ffi::CStr) {}
}

pub use native::*;
