import type { Glyph } from "./icons";
import { QUERY, type Entry } from "./launcher";

/** One thing the panel can do with a result. The first action of a result is what Return does. */
export interface Action {
  id: "primary" | "reveal" | "copy_path" | "copy_name" | "quit" | "copy" | "paste" | "pin" | "delete"
    | "save_snippet" | "edit_snippets" | "edit_quicklinks" | "paste_original";
  title: string;
  glyph: Glyph;
  /** The shortcut as shown, such as "⌘↵". Modifier symbols first, then one key. */
  keys?: string;
}

const paths: Action[] = [
  { id: "reveal", title: "Show in Finder", glyph: "folder", keys: "⌘↵" },
  { id: "copy_path", title: "Copy path", glyph: "copy", keys: "⌘⇧C" },
];

/** Every action for a result, the Return action first. */
export function actionsFor(entry: Entry): Action[] {
  switch (entry.kind) {
    case "app": return [
      { id: "primary", title: "Open", glyph: "open", keys: "↵" }, ...paths,
      { id: "quit", title: "Quit", glyph: "power" },
    ];
    case "file": return [
      { id: "primary", title: "Open", glyph: "open", keys: "↵" }, ...paths,
      { id: "copy_name", title: "Copy name", glyph: "text" },
    ];
    case "clip": return [
      { id: "primary", title: "Paste", glyph: "clipboard", keys: "↵" },
      { id: "copy", title: "Copy", glyph: "copy", keys: "⌘↵" },
      { id: "pin", title: entry.pinned ? "Unpin" : "Pin", glyph: "pin", keys: "⌘P" },
      { id: "save_snippet", title: "Save as snippet", glyph: "text", keys: "⌘S" },
      { id: "delete", title: "Delete", glyph: "trash", keys: "⌃X" },
    ];
    case "dictation": return [
      { id: "primary", title: "Paste", glyph: "clipboard", keys: "↵" },
      { id: "copy", title: "Copy", glyph: "copy", keys: "⌘↵" },
      // What was heard, before cleanup changed it.
      ...(entry.edited ? [{ id: "paste_original" as const, title: "Paste as heard", glyph: "mic" as const, keys: "⌘⇧↵" }] : []),
      { id: "save_snippet", title: "Save as snippet", glyph: "text", keys: "⌘S" },
      { id: "delete", title: "Delete", glyph: "trash", keys: "⌃X" },
    ];
    case "color": return [
      { id: "primary", title: "Copy", glyph: "copy", keys: "↵" },
      { id: "delete", title: "Delete", glyph: "trash", keys: "⌃X" },
    ];
    case "snippet": return [
      { id: "primary", title: "Paste", glyph: "clipboard", keys: "↵" },
      { id: "copy", title: "Copy", glyph: "copy", keys: "⌘↵" },
      { id: "edit_snippets", title: "Edit snippets…", glyph: "gear" },
    ];
    case "quicklink": return [
      { id: "primary", title: entry.url.includes(QUERY) && !entry.argument ? "Search…" : "Open", glyph: "open", keys: "↵" },
      { id: "copy", title: "Copy link", glyph: "copy", keys: "⌘↵" },
      { id: "edit_quicklinks", title: "Edit quicklinks…", glyph: "gear" },
    ];
    case "calculator": return [
      { id: "primary", title: "Copy result", glyph: "copy", keys: "↵" },
      { id: "paste", title: "Paste result", glyph: "clipboard", keys: "⌘↵" },
    ];
    case "process": return [{ id: "primary", title: "Force quit", glyph: "stop", keys: "↵" }];
    default: return [{ id: "primary", title: "Open", glyph: "open", keys: "↵" }];
  }
}

const modifiers = { "⌘": "metaKey", "⇧": "shiftKey", "⌃": "ctrlKey", "⌥": "altKey" } as const;

/** Whether a key press is the shortcut written as `keys`. */
export function pressed(keys: string, event: KeyboardEvent) {
  for (const [symbol, property] of Object.entries(modifiers)) {
    if (event[property] !== keys.includes(symbol)) return false;
  }
  const key = keys.replace(/[⌘⇧⌃⌥]/g, "");
  return key === "↵" ? event.key === "Enter" : event.key.toLowerCase() === key.toLowerCase();
}
