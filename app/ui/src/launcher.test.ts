// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";
import panel from "../index.html?raw";
import { actionsFor, pressed } from "./actions";
import { entryGlyph } from "./icons";
import { ago, localEntries, route, type Quicklink, type SnippetView } from "./launcher";

const ipc = vi.hoisted(() => ({
  invoke: vi.fn<(command: string, args?: Record<string, unknown>) => Promise<unknown>>(),
  state: {
    navigation: true, file_search: true, code_scope: null as number | null,
    snippets: [] as SnippetView[], quicklinks: [] as Quicklink[],
  },
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

beforeEach(() => {
  vi.resetModules();
  ipc.invoke.mockReset();
  ipc.state.navigation = true;
  ipc.state.file_search = true;
  ipc.state.code_scope = null;
  ipc.state.snippets = [{ id: 3, name: "Signature", keyword: ";sig", preview: "Kind regards" }];
  ipc.state.quicklinks = [{ id: 2, name: "GitHub", keyword: "gh", url: "https://github.com/search?q={query}" }];
  document.body.innerHTML = new DOMParser().parseFromString(panel, "text/html").body.innerHTML;
  Element.prototype.scrollIntoView = vi.fn();
  ipc.invoke.mockImplementation(async (command, args) => {
    if (command === "panel_options") return {
      active: 1, total: 1, reset_minutes: 10, profiles: [],
      repos: [{ id: 42, name: "Web App" }, { id: 43, name: "API" }],
      voice_read_answers: false, voice_locale: "en-US", shortcut: "Alt+Space",
      ...ipc.state,
    };
    if (command === "search_processes" && args?.query === "49") return [
      { name: "sample", identity: { pid: 49, started_s: 10, started_us: 45 } },
    ];
    if (command === "launcher_search" && args?.query === "good") return [
      { kind: "app", title: "Goodfood", path: "/Applications/Goodfood.app" },
      { kind: "app", title: "Goodnotes", path: "/Applications/Goodnotes.app" },
    ];
    if (command === "launcher_search" && args?.query === "sett") return [
      { kind: "app", title: "System Settings", path: "/System/Applications/System Settings.app" },
    ];
    if (command === "launcher_places" && args?.text === "~/Do") return [
      { kind: "file", title: "Documents", path: "/Users/me/Documents", folder: true, typed: "~/Documents/" },
      { kind: "file", title: "do.txt", path: "/Users/me/do.txt", folder: false, typed: "~/do.txt" },
    ];
    if (command === "launcher_places" && args?.text === "~/Documents/") return [
      { kind: "file", title: "Documents", path: "/Users/me/Documents", folder: true, typed: "~/Documents/" },
      { kind: "file", title: "report.pdf", path: "/Users/me/Documents/report.pdf", folder: false, typed: "~/Documents/report.pdf" },
    ];
    if (command === "launcher_search" && args?.kind === "file") return [
      { kind: "file", title: "report.pdf", path: "/Documents/report.pdf" },
    ];
    if (command === "clipboard_search") return [
      { id: 7, title: "hello world", pinned: false, at: Date.now() / 1000 - 180, app: "/Applications/Notes.app" },
    ];
    if (command === "clipboard_paste") return false;
    if (command === "dictation_history") return [
      { id: 5, title: "Reply to Anna that the deploy is done.", at: Date.now() / 1000 - 30, edited: true },
      { id: 4, title: "git status", at: Date.now() / 1000 - 4000, edited: false },
    ];
    if (command === "use_dictation") return true;
    if (command === "color_history") return [
      { id: 9, title: "#FF8800", at: Date.now() / 1000 - 30 },
      { id: 8, title: "#112233", at: Date.now() / 1000 - 4000 },
    ];
    if (command === "use_code_scope") ipc.state.code_scope = args?.id as number | null;
    return [];
  });
});

function type(value: string) {
  const input = document.querySelector<HTMLInputElement>("#question")!;
  input.value = value;
  input.dispatchEvent(new Event("input"));
  return input;
}

function submit() {
  document.querySelector("form")!.dispatchEvent(new Event("submit", { cancelable: true }));
}

it("opens a keyboard-selected application without invoking retrieval", async () => {
  await import("./main");
  const input = type("/good");
  await vi.waitFor(() => expect(document.querySelector("#launcher-results")?.textContent).toContain("Goodnotes"));
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", cancelable: true }));
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("launcher_open", {
    kind: "app", query: "good", path: "/Applications/Goodnotes.app",
  }));
  expect(ipc.invoke.mock.calls.map(([command]) => command)).not.toContain("prefetch");
});

it("lists what a typed path could be, completes it with Tab and opens it", async () => {
  await import("./main");
  const results = () => [...document.querySelectorAll("#launcher-results .launcher-result")].map((row) => row.textContent);
  const input = type("~/Do");
  await vi.waitFor(() => expect(results()).toHaveLength(2));
  expect(results()[0]).toContain("Documents");
  expect(results()[0]).toContain("Folder");
  expect(results()[1]).toContain("do.txt");
  // Tab writes the selected folder into the bar, which lists what is in it.
  const tab = new KeyboardEvent("keydown", { key: "Tab", cancelable: true, bubbles: true });
  input.dispatchEvent(tab);
  expect(tab.defaultPrevented).toBe(true);
  expect(input.value).toBe("~/Documents/");
  await vi.waitFor(() => expect(results()[1]).toContain("report.pdf"));
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", cancelable: true }));
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("open_place", { path: "/Users/me/Documents/report.pdf" }));
  expect(ipc.invoke.mock.calls.map(([command]) => command)).not.toContain("launcher_open");
  // Text that is no path asks for no places, and Tab is left alone.
  ipc.invoke.mockClear();
  type("good");
  await vi.waitFor(() => expect(results().join()).toContain("Goodnotes"));
  expect(ipc.invoke.mock.calls.map(([command]) => command)).not.toContain("launcher_places");
  const plain = new KeyboardEvent("keydown", { key: "Tab", cancelable: true, bubbles: true });
  input.dispatchEvent(plain);
  expect(plain.defaultPrevented).toBe(false);
});

it("puts a command first for the search it was chosen for", async () => {
  await import("./main");
  const first = () => document.querySelector("#launcher-results .launcher-result")?.textContent;
  const input = type("sett");
  await vi.waitFor(() => expect(first()).toContain("System Settings"));
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", cancelable: true }));
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("launcher_chose", { query: "sett", entry: "command:settings" }));
  type("sett");
  expect(first()).toContain("Accio Settings");
  // It is still first once the applications have arrived.
  await vi.waitFor(() => expect(document.querySelector("#launcher-results")?.textContent).toContain("System Settings"));
  expect(first()).toContain("Accio Settings");
  // Opening the application for the same search takes the place back.
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", cancelable: true }));
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("launcher_open", expect.objectContaining({ query: "sett" })));
  type("sett");
  await vi.waitFor(() => expect(first()).toContain("System Settings"));
});

it("routes # to filenames and handles Return during the debounce", async () => {
  await import("./main");
  type("#report");
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("launcher_open", {
    kind: "file", query: "report", path: "/Documents/report.pdf",
  }));
  expect(ipc.invoke).toHaveBeenCalledWith("launcher_search", { kind: "file", query: "report" });
});

it("keeps optional system searches gated while leaving Accio Notes available", async () => {
  ipc.state.navigation = false;
  ipc.state.file_search = false;
  await import("./main");
  type("#report");
  expect(document.querySelector("#launcher-status")?.textContent).toContain("Enable file search");
  type("Accio Notes");
  submit();
  await vi.waitFor(() => expect(document.querySelector<HTMLElement>("#conversation")?.hidden).toBe(false));
  expect(ipc.invoke.mock.calls.map(([command]) => command)).not.toContain("launcher_search");
});

it("routes @code through the repository picker and submits the pending question in that scope", async () => {
  await import("./main");
  type("@code Where are sessions stored?");
  submit();
  await vi.waitFor(() => expect(document.querySelector("#launcher-results")?.textContent).toContain("Web App"));
  type("API");
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("ask", expect.objectContaining({
    query: "Where are sessions stored?",
  })));
  expect(ipc.invoke).toHaveBeenCalledWith("use_code_scope", { id: 43 });
});

it("parses launcher prefixes", () => {
  expect(route("  # quarter report  ")).toEqual({ kind: "file", query: "quarter report", explicit: true });
  expect(route("/Good")).toEqual({ kind: "app", query: "Good", explicit: true });
});


it("copies command-bar calculations without starting launcher search", async () => {
  await import("./main");
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("launcher_search", { kind: "app", query: "" }));
  ipc.invoke.mockClear();
  type("15% of 60");
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("copy_calculation", { value: "9" }));
  expect(ipc.invoke.mock.calls.map(([command]) => command)).not.toContain("launcher_search");
  // A date is copied as shown, and its row says which day of the week it is.
  type("30.11.2026 + 5 days");
  expect(document.querySelector("#launcher-results")?.textContent).toContain("Saturday");
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("copy_calculation", { value: "5.12.2026" }));
});

it("finds a process by PID and requires a separate confirmation", async () => {
  await import("./main");
  type("Kill Process");
  submit();
  await vi.waitFor(() => expect(document.querySelector<HTMLInputElement>("#question")?.placeholder).toContain("PID"));
  type("49");
  await vi.waitFor(() => expect(document.querySelector("#launcher-results")?.textContent).toContain("PID 49"));
  submit();
  await vi.waitFor(() => expect(document.querySelector("#launcher-status")?.textContent).toContain("Force quit sample"));
  expect(ipc.invoke.mock.calls.map(([command]) => command)).not.toContain("kill_process");
  const input = document.querySelector<HTMLInputElement>("#question")!;
  const heldReturn = new KeyboardEvent("keydown", { key: "Enter", repeat: true, cancelable: true });
  expect(input.dispatchEvent(heldReturn)).toBe(false);
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("kill_process", {
    identity: { pid: 49, started_s: 10, started_us: 45 },
  }));
});


it("does not treat queued submissions as confirmation before process results appear", async () => {
  await import("./main");
  type("Kill Process");
  submit();
  await vi.waitFor(() => expect(document.querySelector<HTMLInputElement>("#question")?.placeholder).toContain("PID"));
  type("49");
  submit();
  submit();
  await vi.waitFor(() => expect(document.querySelector("#launcher-status")?.textContent).toContain("Force quit sample"));
  expect(ipc.invoke.mock.calls.map(([command]) => command)).not.toContain("kill_process");
});

it("marks the process awaiting confirmation and clears the mark on Escape", async () => {
  await import("./main");
  type("Kill Process");
  submit();
  await vi.waitFor(() => expect(document.querySelector<HTMLInputElement>("#question")?.placeholder).toContain("PID"));
  type("49");
  await vi.waitFor(() => expect(document.querySelector("#launcher-results")?.textContent).toContain("PID 49"));
  const row = document.querySelector<HTMLElement>(".launcher-result")!;
  expect(row.dataset.kind).toBe("process");
  expect(row.querySelector(".icon.tile svg")).not.toBeNull();
  expect(row.hasAttribute("data-confirm")).toBe(false);
  submit();
  await vi.waitFor(() => expect(row.hasAttribute("data-confirm")).toBe(true));
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true }));
  expect(row.hasAttribute("data-confirm")).toBe(false);
  expect(ipc.invoke.mock.calls.map(([command]) => command)).not.toContain("kill_process");
});

const ready = () => vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("launcher_search", { kind: "app", query: "" }));
const results = () => document.querySelector("#launcher-results")!;
const status = () => document.querySelector("#launcher-status")!.textContent;
const commands = () => ipc.invoke.mock.calls.map(([command]) => command);

it("opens a quicklink with what follows its keyword, and waits when nothing follows", async () => {
  await import("./main");
  await ready();
  const input = type("gh");
  await vi.waitFor(() => expect(results().textContent).toContain("GitHub"));
  submit();
  await vi.waitFor(() => expect(input.value).toBe("gh "));
  expect(commands()).not.toContain("open_quicklink");
  type("gh tauri window effects");
  expect(document.querySelector(".launcher-result .path")?.textContent).toBe("tauri window effects");
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("open_quicklink", { id: 2, argument: "tauri window effects" }));
});

it("pastes a snippet found by its keyword", async () => {
  await import("./main");
  await ready();
  type(";sig");
  await vi.waitFor(() => expect(results().textContent).toContain("Kind regards"));
  expect(document.querySelector("#primary-label")?.textContent).toBe("Paste");
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("use_snippet", { id: 3, paste: true }));
});

it("lists copied text with the app it came from and says when it could only copy", async () => {
  await import("./main");
  type("Clipboard History");
  submit();
  await vi.waitFor(() => expect(results().textContent).toContain("hello world"));
  const row = document.querySelector<HTMLElement>(".launcher-result")!;
  expect(row.querySelector("img")?.getAttribute("src")).toContain(encodeURIComponent("/Applications/Notes.app"));
  expect(row.querySelector("small")?.textContent).toBe("3 min");
  expect(row.title).toBe("");
  type("hello");
  expect(ipc.invoke).toHaveBeenLastCalledWith("clipboard_search", { query: "hello" });
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("clipboard_paste", { id: 7 }));
  await vi.waitFor(() => expect(status()).toContain("Accessibility"));
});

it("offers actions for the selected result from a menu and by shortcut", async () => {
  await import("./main");
  const input = type("/good");
  await vi.waitFor(() => expect(results().textContent).toContain("Goodnotes"));
  const menu = document.querySelector<HTMLElement>("#actions")!;
  const press = (init: KeyboardEventInit) => input.dispatchEvent(new KeyboardEvent("keydown", { cancelable: true, bubbles: true, ...init }));
  press({ key: "k", metaKey: true });
  expect(menu.hidden).toBe(false);
  expect(Array.from(menu.children, (item) => item.querySelector("span")?.textContent)).toEqual(["Open", "Show in Finder", "Copy path", "Quit"]);
  press({ key: "Escape" });
  expect(menu.hidden).toBe(true);
  expect(commands()).not.toContain("hide_panel");
  press({ key: "k", metaKey: true });
  press({ key: "ArrowDown" });
  expect(results().children[0].getAttribute("aria-selected")).toBe("true");
  press({ key: "Enter" });
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("reveal_path", { path: "/Applications/Goodfood.app" }));
  expect(menu.hidden).toBe(true);
  expect(commands()).not.toContain("launcher_open");
  press({ key: "C", metaKey: true, shiftKey: true });
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("copy_text", { text: "/Applications/Goodfood.app" }));
  await vi.waitFor(() => expect(status()).toBe("Copied path"));
});

it("ranks what a query names outright above what it merely matches", () => {
  const library = {
    snippets: [{ id: 1, name: "Address", keyword: "addr", preview: "1 Main St" }],
    quicklinks: [{ id: 2, name: "GitHub", keyword: "gh", url: "https://github.com/search?q={query}" }],
  };
  expect(localEntries("", library)).toMatchObject({ exact: [], others: { length: 10 } });
  expect(localEntries("gh rust", library).exact).toMatchObject([{ kind: "quicklink", id: 2, argument: "rust" }]);
  expect(localEntries("git", library)).toMatchObject({ exact: [], others: [{ kind: "quicklink", argument: "" }] });
  expect(localEntries("git hub", library).others).toEqual([]);
  expect(localEntries("ADDR", library).exact).toMatchObject([{ kind: "snippet", id: 1 }]);
  expect(localEntries("addre", library).others).toMatchObject([{ kind: "snippet", id: 1 }]);
  expect(localEntries("snippets", library).exact).toMatchObject([{ kind: "command", action: "snippets" }]);
  // What was opened for a search before counts as named by it, however the search is typed.
  expect(localEntries("sett", library).exact).toEqual([]);
  const chosen = localEntries(" Sett", { ...library, choices: { sett: "command:settings", hist: "snippet:1" } });
  expect(chosen.exact).toMatchObject([{ kind: "command", action: "settings" }]);
  expect(chosen.others).not.toContainEqual(expect.objectContaining({ action: "settings" }));
});

it("offers window actions only to a query that names them", () => {
  const library = {
    snippets: [], quicklinks: [],
    window_actions: [{ id: "left_half", title: "Left Half" }, { id: "top_left", title: "Top Left" }],
  };
  expect(localEntries("", library).others).toHaveLength(10);
  expect(localEntries("left", library).others).toMatchObject([
    { kind: "command", action: "window", window: "left_half" }, { kind: "command", action: "window", window: "top_left" },
  ]);
  expect(localEntries("Left Half", library).exact).toEqual([{ kind: "command", title: "Left Half", action: "window", window: "left_half" }]);
  expect(entryGlyph({ kind: "command", action: "window" })).toBe("window");
});

it("reads shortcuts as written and labels a quicklink that still needs its query", () => {
  const key = (init: KeyboardEventInit) => new KeyboardEvent("keydown", init);
  expect(pressed("⌘↵", key({ key: "Enter", metaKey: true }))).toBe(true);
  expect(pressed("⌘↵", key({ key: "Enter" }))).toBe(false);
  expect(pressed("⌘P", key({ key: "p", metaKey: true, shiftKey: true }))).toBe(false);
  expect(pressed("⌃X", key({ key: "x", ctrlKey: true }))).toBe(true);
  const link = { kind: "quicklink" as const, title: "GitHub", id: 2, keyword: "gh", url: "https://github.com/search?q={query}" };
  expect(actionsFor({ ...link, argument: "" })[0].title).toBe("Search…");
  expect(actionsFor({ ...link, argument: "rust" })[0].title).toBe("Open");
  expect(actionsFor({ kind: "clip", id: 1, title: "x", pinned: true, at: 0, app: null }).map(({ title }) => title))
    .toEqual(["Paste", "Copy", "Unpin", "Save as snippet", "Delete"]);
  expect([ago(100, 130), ago(100, 400), ago(0, 7300), ago(0, 200000)]).toEqual(["now", "5 min", "2 h", "2 d"]);
});

it("opens the colour loupe, and lists picked colours to copy again or delete", async () => {
  await import("./main");
  type("Pick Color");
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("pick_color"));
  const input = type("Color History");
  submit();
  await vi.waitFor(() => expect(results().textContent).toContain("#FF8800"));
  expect(Array.from(document.querySelectorAll<HTMLElement>(".launcher-result .swatch"), (swatch) => swatch.style.background))
    .toEqual(["rgb(255, 136, 0)", "rgb(17, 34, 51)"]);
  expect(Array.from(document.querySelectorAll(".launcher-result small"), (label) => label.textContent)).toEqual(["now", "1 h"]);
  // With or without the "#", in either case.
  type("#1122");
  expect(results().children.length).toBe(1);
  type("ff88");
  expect(results().textContent).toContain("#FF8800");
  expect(ipc.invoke.mock.calls.filter(([command]) => command === "color_history").length).toBe(1);
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("use_color", { id: 9 }));
  type("");
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "x", ctrlKey: true, cancelable: true, bubbles: true }));
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("delete_color", { id: 9 }));
  await vi.waitFor(() => expect(results().children.length).toBe(1));
  expect(results().textContent).toContain("#112233");
});

it("pastes past dictations, as cleaned or as heard, and the latest one by command", async () => {
  await import("./main");
  const input = type("Dictation History");
  submit();
  await vi.waitFor(() => expect(results().textContent).toContain("Reply to Anna"));
  expect(results().children.length).toBe(2);
  expect(Array.from(document.querySelectorAll(".launcher-result small"), (label) => label.textContent)).toEqual(["now", "1 h"]);
  type("git");
  expect(results().children.length).toBe(1);
  expect(ipc.invoke.mock.calls.filter(([command]) => command === "dictation_history").length).toBe(1);
  expect(actionsFor({ kind: "dictation", id: 4, title: "git status", at: 0, edited: false }).map(({ id }) => id))
    .not.toContain("paste_original");
  type("");
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", metaKey: true, shiftKey: true, cancelable: true, bubbles: true }));
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("use_dictation", { id: 5, original: true, paste: true }));
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("use_dictation", { id: 5, original: false, paste: true }));
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true }));
  type("Paste Last Dictation");
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("use_dictation", { id: null, original: false, paste: true }));
});
