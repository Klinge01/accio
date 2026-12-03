//! Moves and resizes the focused window of any application from the keyboard: halves,
//! quarters, thirds, maximize, centre, restore, and the next display.
//!
//! The four half actions chain. While the modifier keys of the shortcut stay down, a
//! second half combines with the first, so Left Half and then Bottom Half give the
//! bottom-left quarter. With several displays, Left Half and Right Half repeated on a
//! window that already is that half carry it on to the neighbouring display.
//!
//! Nothing here runs between presses. A press reads the displays on the main thread and
//! hands the rest to a worker thread, so an application that is slow to answer delays
//! neither the panel nor the other shortcuts.

use crate::{desktop, dictation, hotkeys, paste, settings, state::AppState};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Sender},
    },
    time::Duration,
};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

/// How far a frame may be off, in points, and still count as the same frame.
const TOLERANCE: f64 = 2.0;
/// The windows whose frame from before Accio moved them is remembered.
const REMEMBERED: usize = 64;
/// The share of the display a repeated half takes, in turn.
const CYCLE: [f64; 3] = [1.0 / 2.0, 2.0 / 3.0, 1.0 / 3.0];
const ACCESS: &str = "Allow Accio under Accessibility to move windows";

/// A frame in the coordinates windows use: points, origin at the top left of the main
/// display.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    fn close(self, other: Self) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() <= TOLERANCE;
        near(self.x, other.x) && near(self.y, other.y) && near(self.width, other.width) && near(self.height, other.height)
    }

    /// The part of this frame between two shares of its width and of its height, on
    /// whole points.
    fn part(self, across: (f64, f64), down: (f64, f64)) -> Self {
        let left = (self.x + self.width * across.0).round();
        let right = (self.x + self.width * across.1).round();
        let top = (self.y + self.height * down.0).round();
        let bottom = (self.y + self.height * down.1).round();
        Self { x: left, y: top, width: right - left, height: bottom - top }
    }

    fn overlap(self, other: Self) -> f64 {
        let across = (self.x + self.width).min(other.x + other.width) - self.x.max(other.x);
        let down = (self.y + self.height).min(other.y + other.height) - self.y.max(other.y);
        across.max(0.0) * down.max(0.0)
    }

    /// This frame moved, and shrunk if it must be, so that it lies inside `area`.
    fn inside(self, area: Self) -> Self {
        let width = self.width.min(area.width);
        let height = self.height.min(area.height);
        Self {
            x: self.x.clamp(area.x, area.x + area.width - width),
            y: self.y.clamp(area.y, area.y + area.height - height),
            width,
            height,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    LeftHalf,
    RightHalf,
    TopHalf,
    BottomHalf,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    FirstThird,
    CenterThird,
    LastThird,
    FirstTwoThirds,
    LastTwoThirds,
    Maximize,
    MaximizeHeight,
    Center,
    Restore,
    NextDisplay,
    PreviousDisplay,
}

/// Every action with its title and its shortcut out of the box, which is Rectangle's.
const ACTIONS: [(Action, &str, &str); 19] = [
    (Action::LeftHalf, "Left Half", "Control+Alt+ArrowLeft"),
    (Action::RightHalf, "Right Half", "Control+Alt+ArrowRight"),
    (Action::TopHalf, "Top Half", "Control+Alt+ArrowUp"),
    (Action::BottomHalf, "Bottom Half", "Control+Alt+ArrowDown"),
    (Action::TopLeft, "Top Left", "Control+Alt+U"),
    (Action::TopRight, "Top Right", "Control+Alt+I"),
    (Action::BottomLeft, "Bottom Left", "Control+Alt+J"),
    (Action::BottomRight, "Bottom Right", "Control+Alt+K"),
    (Action::FirstThird, "First Third", "Control+Alt+D"),
    (Action::CenterThird, "Centre Third", "Control+Alt+F"),
    (Action::LastThird, "Last Third", "Control+Alt+G"),
    (Action::FirstTwoThirds, "First Two Thirds", "Control+Alt+E"),
    (Action::LastTwoThirds, "Last Two Thirds", "Control+Alt+T"),
    (Action::Maximize, "Maximize", "Control+Alt+Enter"),
    (Action::MaximizeHeight, "Maximize Height", "Control+Alt+Shift+ArrowUp"),
    (Action::Center, "Centre", "Control+Alt+C"),
    (Action::Restore, "Restore", "Control+Alt+Backspace"),
    (Action::NextDisplay, "Next Display", "Control+Alt+Super+ArrowRight"),
    (Action::PreviousDisplay, "Previous Display", "Control+Alt+Super+ArrowLeft"),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Axis {
    Across,
    Down,
}

/// The left or top side of an axis, or its right or bottom side.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Side {
    Start,
    End,
}

impl Side {
    fn half(self) -> (f64, f64) {
        self.share(0.5)
    }

    /// The first or the last `share` of an axis.
    fn share(self, share: f64) -> (f64, f64) {
        match self {
            Self::Start => (0.0, share),
            Self::End => (1.0 - share, 1.0),
        }
    }

    fn opposite(self) -> Self {
        match self {
            Self::Start => Self::End,
            Self::End => Self::Start,
        }
    }
}

/// The sides the half actions of one chain have chosen so far.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Chain {
    across: Option<Side>,
    down: Option<Side>,
}

impl Action {
    /// The axis and side of a half action.
    fn half(self) -> Option<(Axis, Side)> {
        match self {
            Self::LeftHalf => Some((Axis::Across, Side::Start)),
            Self::RightHalf => Some((Axis::Across, Side::End)),
            Self::TopHalf => Some((Axis::Down, Side::Start)),
            Self::BottomHalf => Some((Axis::Down, Side::End)),
            _ => None,
        }
    }
}

const WHOLE: (f64, f64) = (0.0, 1.0);

/// Where a half action puts a window that is at `frame` on the display `from`: the
/// display, the frame and the chain after it. With the other axis chosen earlier in the
/// chain the result is a quarter. Alone, it is half the display.
///
/// A repeated half depends on the displays. With several, Left Half and Right Half on a
/// window that already is that half move it on to the neighbouring display, to the half
/// it comes in through. Otherwise the strip takes the next share in `CYCLE`.
fn half(areas: &[Rect], from: usize, frame: Rect, chain: Chain, axis: Axis, side: Side) -> (usize, Rect, Chain) {
    let area = areas[from];
    let next = match axis {
        Axis::Across => Chain { across: Some(side), ..chain },
        Axis::Down => Chain { down: Some(side), ..chain },
    };
    if let (Some(across), Some(down)) = (next.across, next.down) {
        return (from, area.part(across.half(), down.half()), next);
    }
    let strip = |area: Rect, side: Side, share: f64| match axis {
        Axis::Across => area.part(side.share(share), WHOLE),
        Axis::Down => area.part(WHOLE, side.share(share)),
    };
    if axis == Axis::Down || areas.len() < 2 {
        return (from, strip(area, side, following(frame, |share| strip(area, side, share))), next);
    }
    let here = strip(area, side, CYCLE[0]);
    match neighbour(areas, from, side == Side::End).filter(|_| frame.close(here)) {
        Some(to) => {
            let side = side.opposite();
            (to, strip(areas[to], side, CYCLE[0]), Chain { across: Some(side), down: None })
        }
        None => (from, here, next),
    }
}

/// The share after the one `frame` has now, or the first one.
fn following(frame: Rect, strip: impl Fn(f64) -> Rect) -> f64 {
    let now = CYCLE.iter().position(|share| frame.close(strip(*share)));
    now.map_or(CYCLE[0], |at| CYCLE[(at + 1) % CYCLE.len()])
}

/// Where an action that depends only on the display and the window's frame puts it.
fn placed(action: Action, area: Rect, frame: Rect) -> Option<Rect> {
    const FIRST: (f64, f64) = (0.0, 0.5);
    const SECOND: (f64, f64) = (0.5, 1.0);
    const THIRD: f64 = 1.0 / 3.0;
    Some(match action {
        Action::TopLeft => area.part(FIRST, FIRST),
        Action::TopRight => area.part(SECOND, FIRST),
        Action::BottomLeft => area.part(FIRST, SECOND),
        Action::BottomRight => area.part(SECOND, SECOND),
        Action::FirstThird => area.part((0.0, THIRD), WHOLE),
        Action::CenterThird => area.part((THIRD, 2.0 * THIRD), WHOLE),
        Action::LastThird => area.part((2.0 * THIRD, 1.0), WHOLE),
        Action::FirstTwoThirds => area.part((0.0, 2.0 * THIRD), WHOLE),
        Action::LastTwoThirds => area.part((THIRD, 1.0), WHOLE),
        Action::Maximize => area,
        Action::MaximizeHeight => Rect { y: area.y, height: area.height, ..frame }.inside(area),
        Action::Center => {
            let width = frame.width.min(area.width);
            let height = frame.height.min(area.height);
            Rect {
                x: (area.x + (area.width - width) / 2.0).round(),
                y: (area.y + (area.height - height) / 2.0).round(),
                width,
                height,
            }
        }
        _ => return None,
    })
}

/// The display that holds the largest part of `frame`.
fn display_of(areas: &[Rect], frame: Rect) -> usize {
    let mut best = (0, -1.0);
    for (index, area) in areas.iter().enumerate() {
        let shared = area.overlap(frame);
        if shared > best.1 {
            best = (index, shared);
        }
    }
    best.0
}

/// The display after `current`, or before it, going left to right and then top to bottom
/// and around. None with a single display.
fn neighbour(areas: &[Rect], current: usize, forward: bool) -> Option<usize> {
    if areas.len() < 2 {
        return None;
    }
    let mut order: Vec<usize> = (0..areas.len()).collect();
    order.sort_by(|a, b| (areas[*a].x, areas[*a].y).partial_cmp(&(areas[*b].x, areas[*b].y)).unwrap_or(std::cmp::Ordering::Equal));
    let at = order.iter().position(|index| *index == current)?;
    let step = if forward { 1 } else { order.len() - 1 };
    Some(order[(at + step) % order.len()])
}

/// `frame` at the same place and share of `to` as it has of `from`.
fn carried(frame: Rect, from: Rect, to: Rect) -> Rect {
    let across = ((frame.x - from.x) / from.width, (frame.x + frame.width - from.x) / from.width);
    let down = ((frame.y - from.y) / from.height, (frame.y + frame.height - from.y) / from.height);
    to.part(across, down).inside(to)
}

#[cfg(target_os = "macos")]
mod native {
    use super::Rect;
    use std::ffi::c_void;

    unsafe extern "C" {
        fn accio_window_focused(pid: i32) -> *mut c_void;
        fn accio_window_release(window: *mut c_void);
        fn accio_window_same(first: *mut c_void, second: *mut c_void) -> bool;
        fn accio_window_frame(window: *mut c_void, frame: *mut Rect) -> bool;
        fn accio_window_limits(window: *mut c_void) -> i32;
        fn accio_window_set_frame(window: *mut c_void, frame: Rect, resize: bool) -> bool;
        fn accio_window_areas(areas: *mut Rect, limit: i32) -> i32;
        fn accio_window_pointer_area(area: *mut Rect) -> bool;
        fn accio_window_refuse();
        fn accio_modifiers_next(handler: extern "C" fn());
    }

    /// One window of another application.
    pub struct Window(*mut c_void);

    // SAFETY: an accessibility element is an immutable handle. It may be used and
    // released from any thread.
    unsafe impl Send for Window {}

    impl Drop for Window {
        fn drop(&mut self) {
            // SAFETY: the pointer came retained from `accio_window_focused`.
            unsafe { accio_window_release(self.0) }
        }
    }

    impl Window {
        pub fn focused(pid: i32) -> Option<Self> {
            // SAFETY: returns a retained element or null.
            let window = unsafe { accio_window_focused(pid) };
            (!window.is_null()).then_some(Self(window))
        }

        pub fn same(&self, other: &Self) -> bool {
            // SAFETY: both pointers are live elements.
            unsafe { accio_window_same(self.0, other.0) }
        }

        pub fn frame(&self) -> Option<Rect> {
            let mut frame = Rect::default();
            // SAFETY: the bridge writes one frame through the pointer.
            unsafe { accio_window_frame(self.0, &mut frame) }.then_some(frame)
        }

        /// 0: movable and resizable. 1: movable only. 2: neither.
        pub fn limits(&self) -> i32 {
            // SAFETY: the pointer is a live element.
            unsafe { accio_window_limits(self.0) }
        }

        pub fn set_frame(&self, frame: Rect, resize: bool) -> bool {
            // SAFETY: the pointer is a live element.
            unsafe { accio_window_set_frame(self.0, frame, resize) }
        }
    }

    /// The usable area of each display. Main thread.
    pub fn areas() -> Vec<Rect> {
        let mut areas = [Rect::default(); 16];
        // SAFETY: the bridge writes at most 16 frames.
        let count = unsafe { accio_window_areas(areas.as_mut_ptr(), 16) };
        areas[..count.max(0) as usize].to_vec()
    }

    pub fn pointer_area() -> Option<Rect> {
        let mut area = Rect::default();
        // SAFETY: the bridge writes one frame through the pointer.
        unsafe { accio_window_pointer_area(&mut area) }.then_some(area)
    }

    pub fn refuse() {
        // SAFETY: plays the alert sound; no arguments.
        unsafe { accio_window_refuse() }
    }

    /// Calls `handler` once when a modifier key next changes. Main thread.
    pub fn modifiers_next(handler: extern "C" fn()) {
        // SAFETY: `handler` is a plain function that stays valid for the process lifetime.
        unsafe { accio_modifiers_next(handler) }
    }
}

#[cfg(not(target_os = "macos"))]
mod native {
    use super::Rect;

    pub struct Window;
    impl Window {
        pub fn focused(_pid: i32) -> Option<Self> { None }
        pub fn same(&self, _other: &Self) -> bool { false }
        pub fn frame(&self) -> Option<Rect> { None }
        pub fn limits(&self) -> i32 { 2 }
        pub fn set_frame(&self, _frame: Rect, _resize: bool) -> bool { false }
    }
    pub fn areas() -> Vec<Rect> { Vec::new() }
    pub fn pointer_area() -> Option<Rect> { None }
    pub fn refuse() {}
    pub fn modifiers_next(_handler: extern "C" fn()) {}
}

use native::Window;

/// The usable area of the display the mouse pointer is on. None where Accio cannot tell.
pub fn pointer_area() -> Option<Rect> {
    native::pointer_area()
}

/// A window Accio has moved.
struct Moved {
    /// Tells this stay of the window in the list from an earlier one.
    id: u64,
    window: Window,
    /// Its frame before Accio first moved it: what Restore brings back.
    original: Rect,
    /// The frame Accio last asked for, and the one the application settled on. A terminal
    /// rounds to whole character cells, so the two can differ.
    asked: Rect,
    settled: Rect,
    /// Where the last action meant the window to be. A window that cannot be resized was
    /// asked to go as near to that as its size allows.
    meant: Rect,
}

/// The half action a chain can continue from.
struct Link {
    moved: u64,
    chain: Chain,
    /// `CHANGES` at the press: the modifier keys have not changed while it still matches.
    changes: u64,
}

#[derive(Default)]
struct Worker {
    /// Oldest first.
    moved: Vec<Moved>,
    link: Option<Link>,
    ids: u64,
}

struct Press {
    action: Action,
    pid: i32,
    areas: Vec<Rect>,
    changes: u64,
}

/// How often a modifier key has changed while a chain was open.
static CHANGES: AtomicU64 = AtomicU64::new(0);

extern "C" fn modifiers_changed() {
    CHANGES.fetch_add(1, Ordering::Relaxed);
}

impl Worker {
    /// Carries out one press. False means there was nothing it could do.
    fn perform(&mut self, press: Press) -> bool {
        let link = self.link.take();
        let Some(window) = Window::focused(press.pid) else {
            return false;
        };
        let limits = window.limits();
        if limits == 2 || press.areas.is_empty() {
            return false;
        }
        let Some(frame) = window.frame() else {
            return false;
        };
        // A window that is still where Accio left it counts as being where Accio asked,
        // and keeps its remembered frame. One the user has moved since starts over. Within
        // an open chain the window is taken as untouched even if its application has not
        // finished the last move yet.
        let chained = |moved: &Moved| link.as_ref().is_some_and(|link| link.moved == moved.id && link.changes == press.changes);
        let known = self.moved.iter().position(|moved| moved.window.same(&window));
        let untouched = known.filter(|at| frame.close(self.moved[*at].settled) || chained(&self.moved[*at]));
        if press.action == Action::Restore {
            let Some(at) = untouched else {
                return false;
            };
            let moved = self.moved.remove(at);
            return window.set_frame(moved.original, limits == 0);
        }
        let mut moved = match (known, untouched) {
            (Some(at), Some(_)) => self.moved.remove(at),
            (stale, _) => {
                if let Some(at) = stale {
                    self.moved.remove(at);
                }
                self.ids += 1;
                Moved { id: self.ids, window, original: frame, asked: frame, settled: frame, meant: frame }
            }
        };
        // Where Accio asked it to be: in an open chain the window may not be there yet.
        let from = display_of(&press.areas, moved.asked);
        let mut area = press.areas[from];
        let target = if let Some((axis, side)) = press.action.half() {
            let chain = link
                .filter(|link| link.moved == moved.id && link.changes == press.changes)
                .map_or(Chain::default(), |link| link.chain);
            let (to, target, chain) = half(&press.areas, from, moved.meant, chain, axis, side);
            area = press.areas[to];
            self.link = Some(Link { moved: moved.id, chain, changes: press.changes });
            Some(target)
        } else if matches!(press.action, Action::NextDisplay | Action::PreviousDisplay) {
            neighbour(&press.areas, from, press.action == Action::NextDisplay).map(|to| {
                area = press.areas[to];
                carried(moved.asked, press.areas[from], area)
            })
        } else {
            placed(press.action, area, moved.asked)
        };
        let done = target.is_some_and(|meant| {
            let resize = limits == 0;
            let target = if resize { meant } else { Rect { width: frame.width, height: frame.height, ..meant }.inside(area) };
            if !moved.window.set_frame(target, resize) {
                return false;
            }
            let mut settled = moved.window.frame().unwrap_or(target);
            // An application with a minimum size may have left the window past the edge.
            let kept = settled.inside(area);
            if (kept.x, kept.y) != (settled.x, settled.y) && kept.width == settled.width && kept.height == settled.height {
                moved.window.set_frame(kept, false);
                settled = moved.window.frame().unwrap_or(kept);
            }
            moved.asked = target;
            moved.settled = settled;
            moved.meant = meant;
            true
        });
        // With one display, the display actions leave the window alone, silently.
        let quiet = target.is_none();
        self.moved.push(moved);
        if self.moved.len() > REMEMBERED {
            self.moved.remove(0);
        }
        done || quiet
    }
}

fn worker() -> &'static Sender<Press> {
    static WORKER: OnceLock<Sender<Press>> = OnceLock::new();
    WORKER.get_or_init(|| {
        let (sender, presses) = mpsc::channel::<Press>();
        let _ = std::thread::Builder::new().name("accio-windows".into()).spawn(move || {
            let mut worker = Worker::default();
            // Asleep until a press arrives.
            for press in presses {
                if !worker.perform(press) {
                    native::refuse();
                }
            }
        });
        sender
    })
}

/// Carries out `action` on the focused window of the application `pid`. Main thread.
pub fn run(app: &AppHandle, action: Action, pid: i32) {
    static ASKED: AtomicBool = AtomicBool::new(false);
    if !desktop::trusted(false) {
        if !ASKED.swap(true, Ordering::Relaxed) {
            desktop::trusted(true);
        }
        dictation::hud(app, ACCESS, false, Some(Duration::from_secs(5)));
        return;
    }
    if action.half().is_some() {
        // From this press until the modifier keys change, another half continues the chain.
        native::modifiers_next(modifiers_changed);
    }
    let press = Press { action, pid, areas: native::areas(), changes: CHANGES.load(Ordering::Relaxed) };
    let _ = worker().send(press);
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// The shortcut of each action. An action that is missing or empty has none.
    pub shortcuts: BTreeMap<Action, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            shortcuts: ACTIONS.iter().map(|(action, _, shortcut)| (*action, (*shortcut).to_owned())).collect(),
        }
    }
}

impl Settings {
    fn bound(&self) -> impl Iterator<Item = (Action, &str)> {
        self.shortcuts.iter().filter(|(_, key)| !key.is_empty()).map(|(action, key)| (*action, key.as_str()))
    }

    /// Whether a window action holds `shortcut`.
    pub fn uses(&self, shortcut: Shortcut) -> bool {
        self.enabled && self.bound().any(|(_, key)| hotkeys::parse(key).ok() == Some(shortcut))
    }

    /// Checks what changed against `before`: each new shortcut must be valid and free.
    /// `taken` tells whether the rest of Accio uses a shortcut.
    pub fn check(&self, before: &Self, taken: impl Fn(Shortcut) -> bool) -> Result<()> {
        for (action, key) in self.bound() {
            if before.shortcuts.get(&action).map(String::as_str) == Some(key) {
                continue;
            }
            let shortcut = hotkeys::parse(key)?;
            let twice = self.bound().any(|(other, key)| other != action && hotkeys::parse(key).ok() == Some(shortcut));
            ensure!(!twice && !taken(shortcut), "That shortcut is already assigned in Accio");
        }
        Ok(())
    }
}

/// What is registered with the system, and why an action's shortcut is not.
#[derive(Default)]
pub struct Windows {
    registered: Mutex<Vec<Shortcut>>,
    problems: Mutex<BTreeMap<Action, &'static str>>,
}

impl Windows {
    pub fn problems(&self) -> BTreeMap<Action, &'static str> {
        self.problems.lock().unwrap().clone()
    }
}

/// Registers the shortcuts in `settings` in place of the ones registered before. A
/// shortcut that cannot be registered is left out and noted. `taken` tells whether the
/// rest of Accio uses a shortcut: that use wins.
pub fn apply(app: &AppHandle, settings: &Settings, taken: impl Fn(Shortcut) -> bool) {
    let state = app.state::<AppState>();
    let manager = app.global_shortcut();
    let mut registered = state.windows.registered.lock().unwrap();
    for shortcut in registered.drain(..) {
        let _ = manager.unregister(shortcut);
    }
    let mut problems = BTreeMap::new();
    if settings.enabled {
        for (action, key) in settings.bound() {
            let problem = match hotkeys::parse(key) {
                Err(_) => Some("This is not a shortcut Accio can use."),
                Ok(shortcut) if taken(shortcut) || registered.contains(&shortcut) => {
                    Some("Not in use: another Accio shortcut has these keys.")
                }
                Ok(shortcut) => {
                    let listening = manager.on_shortcut(shortcut, move |app, _, event| {
                        if event.state != ShortcutState::Pressed {
                            return;
                        }
                        let app = app.clone();
                        let _ = app.clone().run_on_main_thread(move || run(&app, action, focused_app(&app)));
                    });
                    match listening {
                        Ok(()) => {
                            registered.push(shortcut);
                            None
                        }
                        Err(_) => Some("Not in use: macOS or another app has these keys."),
                    }
                }
            };
            if let Some(problem) = problem {
                problems.insert(action, problem);
            }
        }
    }
    *state.windows.problems.lock().unwrap() = problems;
}

/// The application whose window a shortcut acts on. The panel is not a window to arrange:
/// while it is open, that is the application under it.
fn focused_app(app: &AppHandle) -> i32 {
    let front = desktop::frontmost_pid();
    let panel_open = app.get_webview_window("panel").is_some_and(|panel| panel.is_visible().unwrap_or(false));
    match paste::target() {
        under if under != 0 && panel_open && front as u32 == std::process::id() => under,
        _ => front,
    }
}

pub fn restore(app: &AppHandle) {
    let state = app.state::<AppState>();
    let preferences = state.preferences.lock().unwrap();
    apply(app, &preferences.windows, |shortcut| preferences.others_use(shortcut));
}

/// Saves new window settings. A changed shortcut that cannot be registered is refused.
pub fn change(app: &AppHandle, preferences: &settings::Preferences, next: &Settings) -> Result<()> {
    let before = &preferences.windows;
    let taken = |shortcut| preferences.others_use(shortcut);
    next.check(before, taken)?;
    apply(app, next, taken);
    let problems = app.state::<AppState>().windows.problems();
    let failed = next
        .bound()
        .filter(|(action, key)| before.shortcuts.get(action).map(String::as_str) != Some(*key))
        .find_map(|(action, _)| problems.get(&action).copied());
    if let Some(problem) = failed.filter(|_| next.enabled) {
        apply(app, before, taken);
        bail!("{problem}");
    }
    Ok(())
}

/// The actions for Settings and the panel: id, title and default shortcut.
pub fn actions() -> Vec<serde_json::Value> {
    ACTIONS
        .iter()
        .map(|(action, title, shortcut)| serde_json::json!({"id": action, "title": title, "default": shortcut}))
        .collect()
}

/// A window action chosen in the panel: it applies to the application the panel covers.
#[tauri::command]
pub fn window_action(app: AppHandle, state: State<'_, AppState>, action: Action) -> Result<(), String> {
    if !state.preferences.lock().unwrap().windows.enabled {
        return Err("Window shortcuts are turned off in Settings → Windows.".into());
    }
    if let Some(panel) = app.get_webview_window("panel") {
        crate::panel::hide(&panel).map_err(|error| error.to_string())?;
    }
    let pid = match paste::target() {
        0 => desktop::frontmost_pid(),
        pid => pid,
    };
    run(&app, action, pid);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A display with a menu bar above and a Dock below, beside the main one.
    const AREA: Rect = Rect { x: 1512.0, y: 25.0, width: 1920.0, height: 1000.0 };

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect { x, y, width, height }
    }

    /// A half action with `AREA` as the only display.
    fn alone(frame: Rect, chain: Chain, axis: Axis, side: Side) -> (Rect, Chain) {
        let (_, frame, chain) = half(&[AREA], 0, frame, chain, axis, side);
        (frame, chain)
    }

    #[test]
    fn actions_place_windows_inside_the_usable_area() {
        let frame = rect(1600.0, 100.0, 800.0, 600.0);
        let at = |action| placed(action, AREA, frame).unwrap();
        assert_eq!(at(Action::Maximize), AREA);
        assert_eq!(at(Action::TopRight), rect(2472.0, 25.0, 960.0, 500.0));
        assert_eq!(at(Action::BottomLeft), rect(1512.0, 525.0, 960.0, 500.0));
        assert_eq!(at(Action::FirstThird), rect(1512.0, 25.0, 640.0, 1000.0));
        assert_eq!(at(Action::CenterThird), rect(2152.0, 25.0, 640.0, 1000.0));
        assert_eq!(at(Action::LastTwoThirds), rect(2152.0, 25.0, 1280.0, 1000.0));
        assert_eq!(at(Action::MaximizeHeight), rect(1600.0, 25.0, 800.0, 1000.0));
        assert_eq!(at(Action::Center), rect(2072.0, 225.0, 800.0, 600.0));
        // The thirds meet without a gap or an overlap, whatever the width.
        let odd = rect(0.0, 0.0, 1000.0, 700.0);
        let third = |action| placed(action, odd, odd).unwrap();
        assert_eq!(third(Action::FirstThird).width + third(Action::CenterThird).width + third(Action::LastThird).width, 1000.0);
        assert_eq!(third(Action::CenterThird).x, third(Action::FirstThird).width);
    }

    #[test]
    fn halves_chain_into_quarters_while_the_chain_is_open() {
        let frame = rect(1600.0, 100.0, 800.0, 600.0);
        let (left, chain) = alone(frame, Chain::default(), Axis::Across, Side::Start);
        assert_eq!(left, rect(1512.0, 25.0, 960.0, 1000.0));
        // Left, then Bottom: the bottom-left quarter.
        let (quarter, chain) = alone(left, chain, Axis::Down, Side::End);
        assert_eq!(quarter, rect(1512.0, 525.0, 960.0, 500.0));
        // Then Right, then Top: each replaces its own axis and keeps the other.
        let (quarter, chain) = alone(quarter, chain, Axis::Across, Side::End);
        assert_eq!(quarter, rect(2472.0, 525.0, 960.0, 500.0));
        let (quarter, chain) = alone(quarter, chain, Axis::Down, Side::Start);
        assert_eq!(quarter, rect(2472.0, 25.0, 960.0, 500.0));
        // The side that is already set changes nothing.
        assert_eq!(alone(quarter, chain, Axis::Down, Side::Start).0, quarter);
        // A fresh press on the same window is a plain half again.
        let (bottom, _) = alone(quarter, Chain::default(), Axis::Down, Side::End);
        assert_eq!(bottom, rect(1512.0, 525.0, 1920.0, 500.0));
    }

    #[test]
    fn repeating_a_half_cycles_its_share() {
        let frame = rect(1600.0, 100.0, 800.0, 600.0);
        let press = |frame, axis, side| alone(frame, Chain::default(), axis, side).0;
        let first = press(frame, Axis::Across, Side::End);
        let second = press(first, Axis::Across, Side::End);
        let third = press(second, Axis::Across, Side::End);
        assert_eq!(first, rect(2472.0, 25.0, 960.0, 1000.0));
        assert_eq!(second, rect(2152.0, 25.0, 1280.0, 1000.0));
        assert_eq!(third, rect(2792.0, 25.0, 640.0, 1000.0));
        assert_eq!(press(third, Axis::Across, Side::End), first);
        // The same along the height, and within a chain that has one side only.
        let top = press(frame, Axis::Down, Side::Start);
        assert_eq!(press(top, Axis::Down, Side::Start), rect(1512.0, 25.0, 1920.0, 667.0));
        let chain = Chain { across: Some(Side::End), down: None };
        assert_eq!(alone(first, chain, Axis::Across, Side::End).0, second);
        // The opposite side starts at a half.
        assert_eq!(press(second, Axis::Across, Side::Start), rect(1512.0, 25.0, 960.0, 1000.0));
    }

    #[test]
    fn a_repeated_left_or_right_half_moves_on_to_the_neighbouring_display() {
        let laptop = rect(0.0, 38.0, 1512.0, 900.0);
        let areas = [laptop, AREA];
        let left = |area: Rect| area.part((0.0, 0.5), WHOLE);
        let right = |area: Rect| area.part((0.5, 1.0), WHOLE);
        let press = |from, frame, side| half(&areas, from, frame, Chain::default(), Axis::Across, side);
        // Leftwards from the right display: its left half, the laptop's right half, the
        // laptop's left half, and around to the right half of the right display.
        let (at, frame, _) = press(1, rect(1600.0, 100.0, 800.0, 600.0), Side::Start);
        assert_eq!((at, frame), (1, left(AREA)));
        let (at, frame, chain) = press(at, frame, Side::Start);
        assert_eq!((at, frame), (0, right(laptop)));
        // The chain goes with the window: Bottom Half now gives the quarter it is in.
        let (below, quarter, _) = half(&areas, at, frame, chain, Axis::Down, Side::End);
        assert_eq!((below, quarter), (0, laptop.part((0.5, 1.0), (0.5, 1.0))));
        let (at, frame, _) = press(at, frame, Side::Start);
        assert_eq!((at, frame), (0, left(laptop)));
        let (at, frame, _) = press(at, frame, Side::Start);
        assert_eq!((at, frame), (1, right(AREA)));
        // Rightwards the other way round.
        let (at, frame, _) = press(at, frame, Side::End);
        assert_eq!((at, frame), (0, left(laptop)));
        assert_eq!(press(at, frame, Side::End).1, right(laptop));
        // With several displays a left or right half never steps its width.
        assert_eq!(press(1, AREA.part((0.0, 2.0 / 3.0), WHOLE), Side::Start).1, left(AREA));
        // A quarter stays on its display, and so do the top and bottom halves, which step.
        let quarter = Chain { across: Some(Side::Start), down: Some(Side::Start) };
        assert_eq!(half(&areas, 1, left(AREA), quarter, Axis::Across, Side::Start).0, 1);
        let top = AREA.part(WHOLE, (0.0, 0.5));
        let (at, taller, _) = half(&areas, 1, top, Chain::default(), Axis::Down, Side::Start);
        assert_eq!((at, taller), (1, rect(1512.0, 25.0, 1920.0, 667.0)));
    }

    #[test]
    fn windows_move_between_displays_at_the_same_share() {
        let laptop = rect(0.0, 38.0, 1512.0, 900.0);
        let areas = [laptop, AREA, rect(-1280.0, 0.0, 1280.0, 1024.0)];
        assert_eq!(display_of(&areas, rect(1400.0, 100.0, 800.0, 600.0)), 1);
        assert_eq!(display_of(&areas, rect(100.0, 100.0, 800.0, 600.0)), 0);
        // Left to right, and around.
        assert_eq!(neighbour(&areas, 0, true), Some(1));
        assert_eq!(neighbour(&areas, 1, true), Some(2));
        assert_eq!(neighbour(&areas, 0, false), Some(2));
        assert_eq!(neighbour(&areas[..1], 0, true), None);
        // The left half of one display is the left half of the other.
        let left = laptop.part((0.0, 0.5), WHOLE);
        assert_eq!(carried(left, laptop, AREA), rect(1512.0, 25.0, 960.0, 1000.0));
        // A window that hangs over the edge is brought inside.
        let over = rect(1400.0, 800.0, 400.0, 300.0);
        let inside = carried(over, laptop, AREA);
        assert!(inside.x + inside.width <= AREA.x + AREA.width && inside.y + inside.height <= AREA.y + AREA.height);
        assert_eq!(rect(3000.0, 0.0, 800.0, 2000.0).inside(AREA), rect(2632.0, 25.0, 800.0, 1000.0));
    }

    #[test]
    fn changed_shortcuts_are_checked_and_defaults_are_rectangles() {
        let defaults = Settings::default();
        assert_eq!(defaults.shortcuts.len(), ACTIONS.len());
        assert!(defaults.enabled && defaults.uses(hotkeys::parse("Control+Alt+ArrowLeft").unwrap()));
        assert!(defaults.bound().all(|(_, key)| hotkeys::parse(key).is_ok()));
        let with = |action, key: &str| {
            let mut settings = defaults.clone();
            settings.shortcuts.insert(action, key.into());
            settings
        };
        let free = |_| false;
        assert!(with(Action::Center, "Control+Alt+M").check(&defaults, free).is_ok());
        assert!(with(Action::Center, "").check(&defaults, free).is_ok());
        // Another window action, or the rest of Accio, already has the keys.
        assert!(with(Action::Center, "Control+Alt+ArrowLeft").check(&defaults, free).is_err());
        assert!(with(Action::Center, "Control+Alt+M").check(&defaults, |_| true).is_err());
        assert!(with(Action::Center, "M").check(&defaults, free).is_err());
        // What did not change is not checked again, so a clash from before does not block saving.
        assert!(defaults.check(&defaults, |_| true).is_ok());
        assert_eq!(serde_json::to_value(Action::FirstTwoThirds).unwrap(), "first_two_thirds");
    }
}
