# Window management

Date: 2026-11-30. Status: draft for approval.

## Intent

Accio moves and resizes the focused window of any app from the keyboard, so no separate
window tool is needed. It does what Rectangle's keyboard actions do, and adds one thing
Rectangle lacks and Windows has: arrows that combine while the modifiers stay down, so
⌃⌥← followed by ↓ puts the window in the bottom-left quarter.

## Goals

- Rectangle's keyboard actions, with Rectangle's default shortcuts, so existing habits carry
  over.
- Chaining: while the modifiers stay held, a second arrow combines with the first.
- Every action can also be run from the panel by typing its name.
- Shortcuts are editable in Settings.

## Non-goals

- Snapping by dragging a window to a screen edge. It needs a watcher on every mouse drag,
  which costs CPU while idle.
- Gaps between windows, "larger"/"smaller", "almost maximize".
- Automatic tiling, saved layouts for several apps, moving windows between Spaces.

## Anti-goals

- A window must never end up off-screen or unreachable.
- A hung target app must never freeze Accio's panel or its other hotkeys.
- Nothing runs outside a window action and the chain it opens: no timers, no polling, no
  watcher on keys or the mouse.
- Windows never move without a key press or a panel command.

## Actions and default shortcuts

"Usable area" is the screen without the menu bar and the Dock. The screen is the one that
holds the largest part of the window.

| Action | Result | Default |
| --- | --- | --- |
| Left Half, Right Half | half the usable area, full height | ⌃⌥← ⌃⌥→ |
| Top Half, Bottom Half | half the usable area, full width | ⌃⌥↑ ⌃⌥↓ |
| Top Left, Top Right, Bottom Left, Bottom Right | a quarter | ⌃⌥U ⌃⌥I ⌃⌥J ⌃⌥K |
| First Third, Centre Third, Last Third | a third of the width, full height | ⌃⌥D ⌃⌥F ⌃⌥G |
| First Two Thirds, Last Two Thirds | two thirds of the width, full height | ⌃⌥E ⌃⌥T |
| Maximize | the whole usable area (not macOS full screen) | ⌃⌥↩ |
| Maximize Height | full height, width and horizontal position kept | ⌃⌥⇧↑ |
| Centre | size kept, centred in the usable area | ⌃⌥C |
| Restore | the size and position before Accio first moved the window | ⌃⌥⌫ |
| Next Display, Previous Display | same relative position and size on the other display | ⌃⌥⌘→ ⌃⌥⌘← |

### Repeating a half

Pressing Left Half when the window already is the left half makes it two thirds, then one
third, then half again. Right Half does the same from the right edge, and Top Half and
Bottom Half do the same with the height. This is Rectangle's default. Whether the window "already is" a shape is decided from its current frame, within a
few points, not from memory.

### Chaining

The four half actions chain. A chain is a horizontal side (none, left, right) and a vertical
side (none, top, bottom).

- A fresh press starts a chain with only its own side set: Left Half gives the left half.
- A press that continues the chain sets its own axis and keeps the other one. Left then
  Bottom gives the bottom-left quarter; Right after that gives bottom-right; Top after that
  gives top-right.
- A press continues the chain only if all of these hold: the previous window action was a
  half action, the focused window is the same one, and the modifier keys have not changed
  since that press. Otherwise it is a fresh press.
- Pressing the side that is already set, with the other axis empty, is "repeating a half"
  above. With the other axis set, it changes nothing.

Chaining is defined on the actions, not on arrow keys, so it survives rebinding.

"Modifiers have not changed" is observed directly: a half action starts listening for the
next modifier-key event, and the first one ends both the chain and the listening. Nothing
listens outside an open chain. (macOS also reports the time since the last modifier event,
which would need no listener, but measured here it is only accurate to about a second.)

## Restore

Before Accio moves a window for the first time, it remembers the window's frame. Restore
puts it back and forgets it. If the user has moved or resized the window by hand since
Accio's last move, the frame at the next action becomes the new remembered frame. The memory
is in RAM only, holds the most recent 64 windows, and is gone when Accio quits.

## Displays

Next and Previous Display order the displays left to right, then top to bottom, and wrap
around. The window keeps its position and size relative to the usable area. With one
display they do nothing.

## When it cannot act

- No Accessibility permission: the status pill says so, and macOS is asked for it once per
  launch, as pasting already does.
- No focused window, a window in macOS full screen, or a window that cannot be resized or
  moved: nothing happens, with the system alert sound.
- An app that enforces a minimum size: Accio sets what the app accepts, then moves the
  window so it stays inside the usable area.
- An app that does not answer within one second: the action is given up.

## Settings → Windows

- One switch: "Move windows with shortcuts". On by default.
- One row per action with its shortcut. Click a row and press a combination to change it;
  a clear button removes it. "Restore defaults" resets all rows.
- A shortcut already used by the panel, the dictation key, a hotkey or another window action
  is refused with the message Accio already uses for that.
- A shortcut macOS or another app holds is reported on its row; the others still work.
- On first start with this feature, a default that collides with a shortcut already set in
  Accio loses: that window action starts without a shortcut, and its row says why.

Accio does not look for other window managers. If Rectangle or a similar tool runs with the
same shortcuts, both act on each press; the README says to quit the other tool or turn this
switch off.

The shortcut field has to accept arrows, Return and Delete, which today's recorder does not.

## Panel

Each action is a panel command ("Left Half", "Next Display", …). They appear when the query
matches, not in the empty list. The panel hides first; the action then applies to the app
that was in front before the panel opened.

## Approaches

For chaining:

1. **While held (chosen).** Combine only while the modifiers stay down. Keeps every
   Rectangle action reachable and never guesses.
2. By window position, as Windows does. Rejected: a plain top or bottom half is unreachable
   from a snapped window, which breaks Rectangle parity.
3. By time, combining within about a second. Rejected: it guesses, and guesses wrong in
   both directions.

For moving windows there is one sensible way: the macOS Accessibility API, under the
permission Accio already asks for. Global shortcuts trigger it.

## Structure

- `app/src-tauri/native/window.m`: talks to the Accessibility API and AppKit only. Focused
  window of a process, read and write its frame, whether it is full screen, the usable
  areas of the displays.
- `app/src-tauri/src/window.rs`: every decision. Pure functions from (action, usable area,
  current frame, chain) to a frame; the chain; the restore memory; settings; registering
  shortcuts; the panel command.
- Settings UI section, panel commands and icons in `app/ui`.

## Performance

- The work for one press runs off the main thread, with a one-second limit on each
  Accessibility call.
- Accio's own share of a press, without the target app's time, stays under 10 ms.
- No cost while idle. Shortcuts are registered with the system only while the switch is on.

## Testing

Unit tests cover the frame for every action on a display with a menu bar and Dock offset,
chain sequences, repeating a half, moving between displays of different sizes, and the
restore rules. Moving real windows needs hands: it is checked by the user after install.

## Left to the builder

- Tolerance for "already is this shape".
- How windows are told apart for the chain and the restore memory.
- Working around apps that animate or resist frame changes.
- Icons and the exact wording of status messages.
