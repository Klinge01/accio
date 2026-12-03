import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Chat, debounce, shouldShowCitations } from "./chat";
import { actionsFor, pressed, type Action } from "./actions";
import { calculate } from "./calculator";
import {
  ago, entryKey, localEntries, QUERY, route, snippetEntries,
  type Clip, type ColorView, type CommandAction, type DictationView, type Entry, type PathEntry, type ProcessMatch, type Quicklink,
  type SnippetView, type WindowAction,
} from "./launcher";
import { mountVoice } from "./voice";
import "../styles.css";
import { decorateResult, glyph, hydrateGlyphs } from "./icons";

hydrateGlyphs();

interface Citation {
  n: number;
  chunk_id: number;
  path: string;
  header: string;
  page: number | null;
  stale: boolean;
  /** Code hits: first line, and `path:line` relative to the repository. */
  line: number | null;
  location: string | null;
}

/** One question/answer pair in the visible (ephemeral) thread. */
interface TurnView {
  id: number;
  query: string;
  text: string;
  hits: Citation[];
  retrievalMs: number;
  root: HTMLElement;
  answer: HTMLElement;
  error: HTMLElement;
  sources: HTMLElement;
  sourceList: HTMLOListElement;
}

interface RequestEvent {
  request_id: number;
}

const form = document.querySelector<HTMLFormElement>("#ask-form")!;
const input = document.querySelector<HTMLInputElement>("#question")!;
const submit = document.querySelector<HTMLButtonElement>("#submit")!;
const launcher = document.querySelector<HTMLElement>("#launcher")!;
const results = document.querySelector<HTMLElement>("#launcher-results")!;
const launcherStatus = document.querySelector<HTMLElement>("#launcher-status")!;
const back = document.querySelector<HTMLButtonElement>("#back-to-launcher")!;
const launcherShortcuts = document.querySelector<HTMLElement>("#launcher-shortcuts")!;
const primaryLabel = document.querySelector<HTMLElement>("#primary-label")!;
const actionsButton = document.querySelector<HTMLButtonElement>("#actions-button")!;
const actionsMenu = document.querySelector<HTMLElement>("#actions")!;
const voiceControls = document.querySelector<HTMLElement>(".voice-controls")!;
const resetButton = document.querySelector<HTMLButtonElement>("#reset")!;
const scopeLabel = document.querySelector<HTMLElement>("#scope")!;
const microphone = document.querySelector<HTMLButtonElement>("#microphone")!;
const conversation = document.querySelector<HTMLElement>("#conversation")!;
const thread = document.querySelector<HTMLElement>("#thread")!;
const errorLine = document.querySelector<HTMLElement>("#error")!;
const timings = document.querySelector<HTMLElement>("#timings")!;

const chat = new Chat();
const turns = new Map<HTMLElement, TurnView>();
interface PanelOptions {
  navigation: boolean;
  file_search: boolean;
  active: number;
  total: number;
  reset_minutes: number;
  profiles: { id: number; name: string }[];
  repos: { id: number; name: string }[];
  code_scope: number | null;
  voice_read_answers: boolean;
  voice_locale: string;
  shortcut: string;
  clipboard: boolean;
  snippets: SnippetView[];
  quicklinks: Quicklink[];
  /** What was last opened for a search, of the entries the panel lists itself. */
  choices: Record<string, string>;
  /** The dictation shortcut, or empty when dictation is off. */
  dictation_shortcut: string;
  window_actions: WindowAction[];
}

const defaults: PanelOptions = {
  navigation: false, file_search: false, active: 0, total: 0, reset_minutes: 10, profiles: [], repos: [], code_scope: null,
  voice_read_answers: true, voice_locale: "en-US", shortcut: "Alt+Space", clipboard: false, snippets: [], quicklinks: [],
  dictation_shortcut: "", window_actions: [], choices: {},
};
let options = defaults;
async function refreshOptions() {
  options = { ...defaults, ...await invoke<Partial<PanelOptions>>("panel_options") };
  microphone.setAttribute("aria-description", `Hold ${options.shortcut} to dictate, then release to send.`);
  updateMode();
  if (mode !== "chat") searchLauncher();
}

function openSettings() {
  void invoke("open_settings").catch((error: unknown) => showError(String(error)));
}

let nextId = Date.now();
let current: TurnView | undefined;
let frame = 0;
let markdown: typeof import("./render").renderMarkdown | undefined;
let markdownLoading = false;
let mermaidLoaded: Promise<typeof import("mermaid")> | undefined;

function showError(message = "") {
  if (mode !== "chat") {
    launcherStatus.textContent = message;
    return;
  }
  errorLine.textContent = message;
  errorLine.hidden = !message;
}

function setStreaming(streaming: boolean) {
  current?.answer.setAttribute("aria-busy", String(streaming));
  if (mode !== "chat") return;
  submit.type = streaming ? "button" : "submit";
  submit.textContent = streaming ? "■" : "↵";
  submit.title = streaming ? "Stop answer" : "Send (Return)";
  submit.setAttribute("aria-label", submit.title);
}

let mode: "launcher" | "repos" | "processes" | "clipboard" | "snippets" | "dictations" | "colors" | "chat" = "launcher";
/** Past dictations, read when their list opens. There are few, so typing filters them here. */
let dictations: DictationView[] = [];
/** Picked colours, read when their list opens and filtered here like the dictations. */
let colors: ColorView[] = [];
/** The open action menu: the result it belongs to, its actions, and the highlighted one. */
let menu: { entry: Entry; actions: Action[]; index: number } | undefined;
let codeQuestion = "";
let entries: Entry[] = [];
let selected = 0;
let searchVersion = 0;
let pendingSearch: Promise<void> | undefined;
let confirmProcess: Extract<Entry, { kind: "process" }> | undefined;
let killingProcess = false;

function updateMode() {
  const inChat = mode === "chat";
  launcher.hidden = inChat;
  conversation.hidden = !inChat;
  voiceControls.hidden = !inChat;
  launcherShortcuts.hidden = inChat;
  microphone.hidden = mode !== "launcher" && !inChat;
  actionsButton.hidden = inChat || !entries.length;
  resetButton.hidden = !inChat;
  back.hidden = mode === "launcher";
  scopeLabel.hidden = !inChat;
  timings.hidden = !inChat;
  const repo = options.repos.find(({ id }) => id === options.code_scope);
  scopeLabel.textContent = repo ? `Code: ${repo.name}` : `${options.active} of ${options.total} sources`;
  input.placeholder = mode === "processes" ? "Find a process by name or PID…"
    : mode === "clipboard" ? "Search what you copied…"
    : mode === "snippets" ? "Search snippets…"
    : mode === "dictations" ? "Search what you dictated…"
    : mode === "colors" ? "Search picked colors…"
    : mode === "repos" ? "Choose a code repository…"
    : !inChat ? "Search apps and commands…"
    : repo ? `Ask about the ${repo.name} code…` : "Ask about your notes, or anything…";
  input.setAttribute("aria-label", inChat ? "Ask a question" : input.placeholder);
  if (inChat) {
    for (const attr of ["role", "aria-controls", "aria-expanded", "aria-activedescendant"]) input.removeAttribute(attr);
    setStreaming(!!current);
  } else {
    input.setAttribute("role", "combobox");
    input.setAttribute("aria-controls", results.id);
    input.setAttribute("aria-expanded", "true");
    submit.type = "submit";
    submit.textContent = "↵";
    submit.title = "Open (Return)";
    submit.setAttribute("aria-label", "Open selected result");
  }
}

function changeMode(next: typeof mode, value = "") {
  mode = next;
  closeActions();
  confirmProcess = undefined;
  if (next === "chat") loadChatRenderer();
  input.value = value;
  prefetch.cancel();
  updateMode();
  input.focus();
  searchLauncher();
}

/** The small label at the right of a row. */
function label(entry: Entry) {
  switch (entry.kind) {
    case "process": return `PID ${entry.identity.pid}`;
    case "app": return "Application";
    case "file": return entry.folder ? "Folder" : "File";
    case "repo": return "Repository";
    case "command": return "Command";
    case "calculator": return "Copy result";
    case "clip": return entry.pinned ? "Pinned" : ago(entry.at);
    case "dictation": return ago(entry.at);
    case "color": return ago(entry.at);
    case "snippet": return entry.keyword || "Snippet";
    case "quicklink": return "Quicklink";
  }
}

/** A row's second line: where a file is, what a snippet says, what a quicklink will look for,
 *  what day a calculated date falls on. */
function detail(entry: Entry) {
  if ("path" in entry) return entry.path;
  if (entry.kind === "snippet") return entry.preview;
  if (entry.kind === "calculator") return entry.note;
  if (entry.kind === "quicklink") return entry.argument || (entry.url.includes(QUERY) ? `${entry.keyword} …` : entry.url);
}

function renderResults(next: Entry[], status = "") {
  closeActions();
  entries = next;
  selected = 0;
  results.replaceChildren(...next.map((entry, index) => {
    const row = element("button", "launcher-result");
    row.type = "button";
    row.tabIndex = -1;
    row.id = `launcher-result-${index}`;
    row.setAttribute("role", "option");
    row.append(element("span", "", entry.title), element("small", "", label(entry)));
    const second = detail(entry);
    if (second) row.append(element("span", "path", second));
    decorateResult(row, entry);
    row.addEventListener("mousedown", (event) => event.preventDefault());
    row.addEventListener("click", () => void activate(entry).catch(launcherError));
    return row;
  }));
  launcherStatus.textContent = status;
  selectResult(0, false);
}

function selectResult(index: number, scroll = true) {
  actionsButton.hidden = mode === "chat" || !entries.length;
  if (!entries.length) {
    input.removeAttribute("aria-activedescendant");
    primaryLabel.textContent = "Open";
    return;
  }
  selected = (index + entries.length) % entries.length;
  primaryLabel.textContent = actionsFor(entries[selected])[0].title;
  if (confirmProcess && entries[selected] !== confirmProcess) {
    confirmProcess = undefined;
    launcherStatus.textContent = "";
  }
  for (const [i, row] of Array.from(results.children).entries()) {
    row.setAttribute("aria-selected", String(i === selected));
    row.toggleAttribute("data-confirm", !!confirmProcess && entries[i] === confirmProcess);
  }
  const active = results.children[selected];
  input.setAttribute("aria-activedescendant", active.id);
  if (scroll) active.scrollIntoView({ block: "nearest" });
}

function launcherError(error: unknown) {
  launcherStatus.textContent = String(error);
}

function searchLauncher() {
  const version = ++searchVersion;
  pendingSearch = undefined;
  if (mode === "chat") return;
  const text = input.value.trim();
  if (mode === "processes") {
    confirmProcess = undefined;
    renderResults([], "Looking up running processes…");
    pendingSearch = invoke<ProcessMatch[]>("search_processes", { query: text }).then((processes) => {
      if (version !== searchVersion) return;
      const matches: Entry[] = processes.map(({ name, identity }) => ({ kind: "process", title: name, identity }));
      renderResults(matches, matches.length ? "" : "No matching processes");
    }).catch((error: unknown) => { if (version === searchVersion) launcherError(error); });
    return;
  }
  if (mode === "clipboard") {
    // Keep the list on screen while typing; only a fresh visit starts empty.
    if (entries[0]?.kind !== "clip") renderResults([]);
    pendingSearch = invoke<Clip[]>("clipboard_search", { query: text }).then((clips) => {
      if (version !== searchVersion) return;
      renderResults(clips.map((clip) => ({ kind: "clip", ...clip })),
        clips.length ? "" : text ? "Nothing you copied matches" : "Text you copy appears here.");
    }).catch((error: unknown) => { if (version === searchVersion) renderResults([], String(error)); });
    return;
  }
  if (mode === "dictations") {
    const matching: Entry[] = dictations.filter(({ title }) => title.toLowerCase().includes(text.toLowerCase()))
      .map((dictation) => ({ kind: "dictation", ...dictation }));
    renderResults(matching, matching.length ? "" : dictations.length ? "No dictation matches"
      : `Nothing dictated yet. Hold ${options.dictation_shortcut || "the dictation shortcut"} in any app and speak.`);
    return;
  }
  if (mode === "colors") {
    const wanted = text.replace(/^#/, "").toLowerCase();
    const matching: Entry[] = colors.filter(({ title }) => title.toLowerCase().includes(wanted))
      .map((color) => ({ kind: "color", ...color }));
    renderResults(matching, matching.length ? "" : colors.length ? "No picked color matches"
      : "No colors picked yet. Open Pick Color and click anywhere on the screen.");
    return;
  }
  if (mode === "snippets") {
    const snippets = snippetEntries(text, options.snippets);
    renderResults(snippets, snippets.length ? "" : options.snippets.length ? "No matching snippet" : "Add snippets in Settings → Snippets.");
    return;
  }
  if (mode === "repos") {
    const repos: Entry[] = options.repos.filter(({ name }) => name.toLowerCase().includes(text.toLowerCase()))
      .map(({ name, id }) => ({ kind: "repo", title: name, id }));
    renderResults(repos, repos.length ? "" : options.repos.length ? "No matching repository" : "Add a code repository in Settings → Sources.");
    return;
  }
  if (text.startsWith("@")) {
    const target = scopePrefix(text);
    const code = /^@code(?:\s|$)/i.test(text);
    const entry: Entry = target?.id != null && target.kind === "repo"
      ? { kind: "repo", title: target.name, id: target.id }
      : { kind: "command", title: code ? "Accio Code" : "Accio Notes", action: code ? "code" : "notes" };
    renderResults(code || target ? [entry] : [], code || target ? "" : "Use @code, @notes, or a repository or profile name.");
    return;
  }
  // "/Users/…" or "~/Doc": a path. The desktop says what is there.
  const typed = /^[~/]/.test(text);
  const { kind, query, explicit } = route(text);
  const computed = explicit ? undefined : calculate(query);
  const local: { exact: Entry[]; others: Entry[] } = explicit ? { exact: [], others: [] } : localEntries(query, options);
  if (computed) local.exact.unshift({ kind: "calculator", title: computed.result, note: computed.note });
  const builtins = [...local.exact, ...local.others];
  const enabled = kind === "file" ? options.file_search : options.navigation;
  const search = computed === undefined && enabled && query.length <= 160 && (kind === "app" || query !== "");
  const hint = typed ? "" : explicit && !enabled ? (kind === "file" ? "Enable file search in Settings → Launcher." : "Enable navigation in Settings → Launcher.")
    : kind === "file" && !query ? "Type a filename after #."
    : query.length > 160 ? "Search is too long"
    : !text && !options.navigation ? "Enable application search in Settings → Launcher."
    : search ? (kind === "file" ? "Searching filenames…" : "")
    : builtins.length ? "" : "No matching command";
  renderResults(builtins, hint);
  // A path from "~" names no application.
  const apps = search && !text.startsWith("~");
  if (!apps && !typed) return;
  let paths: PathEntry[] = [];
  let places: PathEntry[] = [];
  let waiting = Number(apps) + Number(typed);
  /** Asks the desktop, and lists what has come back so far. A newer search drops the answer. */
  const lookup = async (command: string, args: Record<string, unknown>, keep: (found: PathEntry[]) => void) => {
    try {
      const found = await invoke<PathEntry[]>(command, args);
      if (version !== searchVersion) return;
      keep(found);
      waiting -= 1;
      const next = [
        ...places,
        ...paths.filter(({ preferred }) => preferred),
        ...(text === "" ? builtins : local.exact),
        ...paths.filter(({ preferred }) => !preferred),
        ...(text === "" ? [] : local.others),
      ];
      // A second answer must not move the selection off what the arrow keys chose meanwhile.
      const held = selected > 0 ? entries[selected] : undefined;
      renderResults(next, next.length || waiting ? "" : typed ? "No such file or folder" : kind === "file" ? "No matching filenames" : "No matching applications or commands");
      if (held && next.includes(held)) selectResult(next.indexOf(held));
    } catch (error) {
      if (version === searchVersion) launcherError(error);
    }
  };
  /** After a pause in the typing: reading a folder or asking Spotlight for every key is wasted work. */
  const paused = (work: () => Promise<void>) => new Promise<void>((resolve) => setTimeout(resolve, 90)).then(() => {
    if (version === searchVersion) return work();
  });
  const searching = () => lookup("launcher_search", { kind, query }, (found) => { paths = found; });
  const listing = () => lookup("launcher_places", { text }, (found) => { places = found; });
  pendingSearch = Promise.all([
    apps ? (kind === "file" ? paused(searching) : searching()) : undefined,
    typed ? paused(listing) : undefined,
  ]).then(() => undefined);
}

async function enterChat(id: number | null, query = "") {
  if (id !== options.code_scope) {
    reset();
    await useCodeScope(id);
  }
  changeMode("chat", query);
  void invoke("warm_answer_connection").catch(console.error);
}

async function enterCode(query = "") {
  if (options.repos.length === 1) {
    await enterChat(options.repos[0].id);
    if (query) await submitQuestion(query, false);
  } else {
    codeQuestion = query;
    changeMode("repos");
  }
}

/** Remembers that `entry` was opened for the text in the bar, so it is first the next time. */
function chose(entry: Entry) {
  const key = entryKey(entry);
  const query = route(input.value).query.trim().toLowerCase();
  // What follows a quicklink's keyword is not a search for the quicklink.
  if (mode !== "launcher" || !key || !query || (entry.kind === "quicklink" && entry.argument)) return;
  options.choices = { ...options.choices, [query]: key };
  void invoke("launcher_chose", { query, entry: key }).catch(console.error);
}

async function activate(entry: Entry, confirmedByReturn = false) {
  if (mode === "launcher" && input.value.trim().startsWith("@")) {
    await launchShortcut(input.value.trim());
    return;
  }
  chose(entry);
  if ("path" in entry && entry.typed !== undefined) {
    await invoke("open_place", { path: entry.path });
  } else if ("path" in entry) {
    const query = route(input.value).query;
    // The application is now what this search opens, not a command chosen before.
    if (entry.kind === "app") options.choices = { ...options.choices, [query.trim().toLowerCase()]: "" };
    await invoke("launcher_open", { kind: entry.kind, query, path: entry.path });
  } else if (entry.kind === "repo") {
    const query = codeQuestion;
    codeQuestion = "";
    await enterChat(entry.id);
    if (query) await submitQuestion(query, false);
  } else if (entry.kind === "process") {
    if (killingProcess) return;
    if (confirmProcess !== entry || !confirmedByReturn) {
      confirmProcess = entry;
      launcherStatus.textContent = `Force quit ${entry.title} (PID ${entry.identity.pid})? Press Return to confirm or Esc to cancel.`;
      selectResult(entries.indexOf(entry), false);
      input.focus();
      return;
    }
    confirmProcess = undefined;
    killingProcess = true;
    try {
      await invoke("kill_process", { identity: entry.identity });
      if (mode === "processes") {
        searchLauncher();
        await pendingSearch;
        if (mode === "processes") launcherStatus.textContent = `Terminated ${entry.title} (PID ${entry.identity.pid}).`;
      }
    } finally {
      killingProcess = false;
    }
  } else if (entry.kind === "calculator") {
    await invoke("copy_calculation", { value: entry.title });
    launcherStatus.textContent = "Copied result";
  } else if (entry.kind === "clip") {
    delivered(await invoke<boolean>("clipboard_paste", { id: entry.id }));
  } else if (entry.kind === "dictation") {
    delivered(await invoke<boolean>("use_dictation", { id: entry.id, original: false, paste: true }));
  } else if (entry.kind === "color") {
    await invoke("use_color", { id: entry.id });
  } else if (entry.kind === "snippet") {
    delivered(await invoke<boolean>("use_snippet", { id: entry.id, paste: true }));
  } else if (entry.kind === "quicklink") {
    if (entry.url.includes(QUERY) && !entry.argument.trim()) {
      // The keyword alone: wait for what to look for.
      input.value = `${entry.keyword} `;
      searchLauncher();
      launcherStatus.textContent = `Type what to look for in ${entry.title}, then press Return.`;
    } else {
      await invoke("open_quicklink", { id: entry.id, argument: entry.argument });
    }
  } else {
    if (entry.action === "window") await invoke("window_action", { action: entry.window });
    else await runCommand(entry.action);
  }
}

async function runCommand(action: CommandAction) {
  if (action === "notes") await enterChat(null);
  else if (action === "code") await enterCode();
  else if (action === "kill_process") changeMode("processes");
  else if (action === "clipboard") changeMode("clipboard");
  else if (action === "snippets") changeMode("snippets");
  else if (action === "dictations") {
    dictations = await invoke<DictationView[]>("dictation_history");
    changeMode("dictations");
  } else if (action === "paste_dictation") {
    delivered(await invoke<boolean>("use_dictation", { id: null, original: false, paste: true }));
  } else if (action === "pick_color") await invoke("pick_color");
  else if (action === "colors") {
    colors = await invoke<ColorView[]>("color_history");
    changeMode("colors");
  } else openSettings();
}

/** After a paste: the desktop hid the panel, or it could only copy and says why. */
function delivered(pasted: boolean) {
  if (!pasted) {
    launcherStatus.textContent = "Copied. To paste directly, allow Accio under System Settings → Privacy & Security → Accessibility.";
  }
}

async function copy(text: string, what: string) {
  await invoke("copy_text", { text });
  launcherStatus.textContent = `Copied ${what}`;
}

/** Searches again and keeps the selection where it was, after a result changed or went away. */
async function refreshResults() {
  const at = selected;
  searchLauncher();
  await pendingSearch;
  if (entries.length) selectResult(Math.min(at, entries.length - 1));
}

async function perform(entry: Entry, id: Action["id"]) {
  if (id === "primary") return activate(entry);
  if (id === "edit_snippets" || id === "edit_quicklinks") {
    return invoke("open_settings", { section: id === "edit_snippets" ? "Snippets" : "Quicklinks" });
  }
  if ("path" in entry) {
    if (id === "reveal") await invoke("reveal_path", { path: entry.path });
    else if (id === "copy_path") await copy(entry.path, "path");
    else if (id === "copy_name") await copy(entry.title, "name");
    else if (id === "quit") {
      await invoke("quit_app", { path: entry.path });
      launcherStatus.textContent = `Asked ${entry.title} to quit`;
    }
  } else if (entry.kind === "clip") {
    const change = id === "pin" ? { kind: "pin", pinned: !entry.pinned } : { kind: id === "save_snippet" ? "snippet" : id };
    await invoke("clipboard_change", { id: entry.id, change });
    if (id === "pin" || id === "delete") await refreshResults();
    else launcherStatus.textContent = id === "copy" ? "Copied" : "Saved to Snippets";
  } else if (entry.kind === "dictation") {
    if (id === "paste_original") {
      delivered(await invoke<boolean>("use_dictation", { id: entry.id, original: true, paste: true }));
    } else if (id === "copy") {
      await invoke("use_dictation", { id: entry.id, original: false, paste: false });
      launcherStatus.textContent = "Copied";
    } else {
      await invoke("change_dictation", { id: entry.id, change: id === "delete" ? "delete" : "snippet" });
      if (id === "delete") {
        dictations = dictations.filter((dictation) => dictation.id !== entry.id);
        await refreshResults();
      } else launcherStatus.textContent = "Saved to Snippets";
    }
  } else if (entry.kind === "color" && id === "delete") {
    await invoke("delete_color", { id: entry.id });
    colors = colors.filter((color) => color.id !== entry.id);
    await refreshResults();
  } else if (entry.kind === "snippet" && id === "copy") {
    await invoke("use_snippet", { id: entry.id, paste: false });
    launcherStatus.textContent = "Copied";
  } else if (entry.kind === "quicklink" && id === "copy") {
    await copy(entry.url.replace(QUERY, encodeURIComponent(entry.argument.trim())), "link");
  } else if (entry.kind === "calculator" && id === "paste") {
    delivered(await invoke<boolean>("paste_text", { text: entry.title }));
  }
}

function runAction(entry: Entry, action: Action) {
  closeActions();
  void perform(entry, action.id).catch(launcherError);
}

function closeActions() {
  if (!menu) return;
  menu = undefined;
  actionsMenu.hidden = true;
  actionsMenu.replaceChildren();
  actionsButton.setAttribute("aria-expanded", "false");
}

function highlightAction(index: number) {
  if (!menu) return;
  menu.index = (index + menu.actions.length) % menu.actions.length;
  for (const [at, item] of Array.from(actionsMenu.children).entries()) item.toggleAttribute("data-active", at === menu.index);
}

/** Opens the action menu for the selected result. */
function openActions() {
  const entry = entries[selected];
  if (mode === "chat" || !entry) return;
  const actions = actionsFor(entry);
  menu = { entry, actions, index: 0 };
  actionsMenu.replaceChildren(...actions.map((action, index) => {
    const item = element("button", "action");
    item.type = "button";
    item.tabIndex = -1;
    item.setAttribute("role", "menuitem");
    const keys = element("span", "keys");
    keys.append(...Array.from(action.keys ?? "", (key) => element("kbd", "", key)));
    item.append(glyph(action.glyph, 15), element("span", "", action.title), keys);
    item.addEventListener("mousedown", (event) => event.preventDefault());
    item.addEventListener("mousemove", () => highlightAction(index));
    item.addEventListener("click", () => runAction(entry, action));
    return item;
  }));
  actionsMenu.hidden = false;
  actionsButton.setAttribute("aria-expanded", "true");
  highlightAction(0);
}

async function launchShortcut(query: string) {
  const code = /^@code(?:\s+|$)/i.exec(query);
  if (code) {
    await enterCode(query.slice(code[0].length).trim());
    return;
  }
  const target = scopePrefix(query);
  if (!target) return;
  await enterChat(target.kind === "profile" ? null : target.id, query);
  await submitQuestion(query, false);
}

const prefetch = debounce((spoken = false) => {
  const query = input.value.trim();
  if (mode === "chat" && query && !query.startsWith("@") && !current) {
    void invoke("prefetch", { query, history: chat.recentTurns(), spoken }).catch(console.error);
  }
}, 150);

let voiceChat: Promise<void> | undefined;
function prepareVoiceChat() {
  if (voiceChat) return voiceChat;
  if (mode === "chat") return Promise.resolve();
  voiceChat = enterChat(null, input.value).finally(() => { voiceChat = undefined; });
  return voiceChat;
}

const voice = mountVoice({
  input,
  start: () => { void prepareVoiceChat().catch((error: unknown) => showError(String(error))); },
  prefetch: () => { void prepareVoiceChat().then(() => prefetch(true)).catch(console.error); },
  interrupt: cancelAnswer,
  submit: (query) => {
    void prepareVoiceChat().then(() => submitQuestion(query, true)).catch((error: unknown) => showError(String(error)));
  },
  error: showError,
  readAnswers: () => options.voice_read_answers,
  locale: () => options.voice_locale,
});

/** Retrieval that already ran while typing (prefetch cache hit) takes ~0 ms at send time. */
function retrievalLabel(ms: number) {
  return ms < 1 ? "retrieval prefetched" : `retrieval ${Math.round(ms)}ms`;
}

function element<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, text = "") {
  const node = document.createElement(tag);
  node.className = className;
  node.textContent = text;
  return node;
}

function createTurn(id: number, query: string): TurnView {
  for (const past of thread.querySelectorAll(".turn")) past.classList.add("past");
  const root = element("article", "turn");
  const question = element("div", "question", query);
  const answer = element("div", "markdown answer");
  const error = element("div", "turn-error");
  error.setAttribute("role", "alert");
  error.hidden = true;
  const sources = element("section", "sources");
  sources.setAttribute("aria-label", "Sources");
  sources.hidden = true;
  const sourceList = element("ol", "source-list");
  sources.append(element("h2", "", "Sources"), sourceList);
  root.append(question, answer, error, sources);
  thread.append(root);
  const turn = { id, query, text: "", hits: [], retrievalMs: 0, root, answer, error, sources, sourceList };
  turns.set(root, turn);
  root.scrollIntoView({ block: "start" });
  return turn;
}

function loadChatRenderer() {
  if (markdownLoading) return;
  markdownLoading = true;
  void Promise.all([import("./render"), import("katex/dist/katex.min.css")]).then(([renderer]) => {
    markdown = renderer.renderMarkdown;
    for (const turn of turns.values()) renderTurn(turn);
  }).catch(console.error);
}

function renderTurn(turn: TurnView) {
  const nearBottom = conversation.scrollHeight - conversation.scrollTop - conversation.clientHeight < 65;
  const hits = shouldShowCitations(turn.text, turn.hits.length) ? turn.hits : [];
  if (markdown) turn.answer.innerHTML = markdown(turn.text, hits.length);
  else turn.answer.textContent = turn.text;
  if (turn.sources.hidden !== (hits.length === 0) || turn.sourceList.childElementCount !== hits.length) {
    listCitations(turn, hits);
  }
  if (nearBottom) conversation.scrollTop = conversation.scrollHeight;
}

function renderCurrent() {
  frame = 0;
  if (current) renderTurn(current);
}

function flush() {
  if (frame) {
    cancelAnimationFrame(frame);
    renderCurrent();
  }
}

async function renderDiagrams(turn: TurnView) {
  if (!turn.answer.querySelector(".mermaid")) return;
  mermaidLoaded ??= import("mermaid").then((module) => {
    module.default.initialize({
      startOnLoad: false,
      securityLevel: "strict",
      theme: matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "default",
    });
    return module;
  });
  try {
    const { default: mermaid } = await mermaidLoaded;
    if (turn.root.isConnected) {
      await mermaid.run({ nodes: turn.answer.querySelectorAll<HTMLElement>(".mermaid"), suppressErrors: true });
    }
  } catch (error) {
    console.error("Rendering diagram", error);
  }
}

function listCitations(turn: TurnView, hits: Citation[]) {
  turn.sourceList.replaceChildren(...hits.map((hit) => {
    const item = document.createElement("li");
    const label = hit.location ? `[${hit.n}] ${hit.location} · ${hit.header}` : `[${hit.n}] ${hit.header}`;
    const button = element("button", "citation", label);
    button.type = "button";
    button.dataset.n = String(hit.n);
    button.title = hit.location ?? hit.path;
    item.append(button);
    if (hit.stale) item.append(element("span", "stale", "changed since ingest"));
    return item;
  }));
  turn.sources.hidden = hits.length === 0;
}

function finish(turn: TurnView) {
  if (current !== turn) return;
  flush();
  setStreaming(false);
  current = undefined;
}

function cancelAnswer() {
  if (!current) return;
  const turn = current;
  finish(turn);
  turn.root.classList.add("stopped");
  timings.textContent = "Stopped";
  void invoke("cancel_answer", { requestId: turn.id }).catch(console.error);
}

/** Switches the panel to a code repository, or back to notes with `null`. */
async function useCodeScope(id: number | null) {
  await invoke("use_code_scope", { id });
  await refreshOptions();
}

/** New chat. `toNotes`: an explicit ⌘N also leaves a code repository. */
function reset(toNotes = false) {
  if (toNotes) voice.cancel();
  if (toNotes && options.code_scope !== null) {
    void useCodeScope(null).catch((error: unknown) => showError(String(error)));
  }
  cancelAnswer();
  prefetch.cancel();
  chat.reset();
  turns.clear();
  thread.replaceChildren();
  input.value = "";
  timings.textContent = "";
  showError();
  input.focus();
}

function handleError(event: RequestEvent & { message: string }) {
  const turn = current;
  if (!turn || event.request_id !== turn.id) return;
  finish(turn);
  timings.textContent = "";
  voice.stopSpeaking();
  turn.error.textContent = event.message;
  turn.error.hidden = false;
}

type Target = { kind: "profile" | "repo"; id: number | null; name: string };

/** `@name` at the start of a question: a profile, a code repository, or `@notes`. */
function scopePrefix(query: string): Target | undefined {
  const lower = query.toLowerCase();
  if (/^@notes(?:\s|$)/.test(lower)) {
    return { kind: "repo", id: null, name: "notes" };
  }
  const targets: Target[] = [
    ...options.repos.map(({ id, name }) => ({ kind: "repo" as const, id, name })),
    ...options.profiles.map(({ id, name }) => ({ kind: "profile" as const, id, name })),
  ];
  return targets.filter(({ name }) => {
    const prefix = `@${name.toLowerCase()}`;
    return lower === prefix || lower.startsWith(`${prefix} `);
  }).sort((a, b) => b.name.length - a.name.length)[0];
}

let switchingProfile = false;
form.addEventListener("submit", (event) => {
  event.preventDefault();
  const query = input.value.trim();
  if (mode !== "chat") {
    const submittedVersion = searchVersion;
    const reviewed = confirmProcess;
    const activateSelection = async () => {
      if (query.startsWith("@") && mode === "launcher") return launchShortcut(query);
      await pendingSearch;
      if (submittedVersion !== searchVersion || input.value.trim() !== query) return;
      const entry = entries[selected];
      if (entry) await activate(entry, reviewed === entry);
    };
    void activateSelection().catch(launcherError);
    return;
  }
  if (!query) return;
  voice.cancel();
  if (/^@code(?:\s|$)/i.test(query)) {
    void launchShortcut(query).catch((error: unknown) => showError(String(error)));
  } else {
    void submitQuestion(query, false);
  }
});

async function submitQuestion(query: string, spoken: boolean) {
  if (!query || switchingProfile) return;
  const target = scopePrefix(query);
  if (target) {
    switchingProfile = true;
    cancelAnswer();
    try {
      if (target.kind === "profile") {
        if (options.code_scope !== null) await useCodeScope(null);
        await invoke("use_profile", { id: target.id });
      } else if (options.code_scope !== target.id) {
        await useCodeScope(target.id);
      }
      chat.reset();
      query = query.slice(target.name.length + 1).trim();
      input.value = query;
      if (!query) {
        timings.textContent = target.id === null ? "Back to notes" : `Using ${target.name}`;
        return;
      }
    } catch (error) {
      showError(String(error));
      return;
    } finally {
      switchingProfile = false;
    }
  }
  cancelAnswer();
  prefetch.cancel();
  showError();
  const id = ++nextId;
  const history = chat.recentTurns();
  const carry = chat.carry();
  voice.beginAnswer(id, spoken);
  current = createTurn(id, query);
  input.value = "";
  input.focus();
  timings.textContent = "Searching…";
  setStreaming(true);
  void invoke("ask", { query, history, requestId: id, carry, spoken })
    .catch((error: unknown) => handleError({ request_id: id, message: String(error) }));
}

submit.addEventListener("click", (event) => {
  if (current && submit.type === "button") {
    event.preventDefault();
    voice.stopSpeaking();
    cancelAnswer();
    input.focus();
  }
});
input.addEventListener("input", () => {
  closeActions();
  if (mode !== "chat") searchLauncher();
  else if (/^[#\/]/.test(input.value)) {
    const query = input.value;
    cancelAnswer();
    changeMode("launcher", query);
  } else prefetch();
});
input.addEventListener("keydown", (event) => {
  if (mode === "processes" && event.key === "Enter" && event.repeat) {
    event.preventDefault();
    return;
  }
  if (mode !== "chat" && (event.key === "ArrowDown" || event.key === "ArrowUp") && entries.length) {
    event.preventDefault();
    selectResult(selected + (event.key === "ArrowDown" ? 1 : -1));
    return;
  }
  // Tab completes a typed path to the selected file or folder.
  const place = mode === "launcher" && event.key === "Tab" && !event.shiftKey ? entries[selected] : undefined;
  if (place && "path" in place && place.typed) {
    event.preventDefault();
    input.value = place.typed;
    searchLauncher();
    return;
  }
  if (mode === "chat" && event.key === "Enter" && !event.isComposing && current && input.value.trim()) {
    event.preventDefault();
    cancelAnswer();
    form.requestSubmit();
  }
});
// The action menu and action shortcuts see keys first, before the input and the form.
document.addEventListener("keydown", (event) => {
  if (mode === "chat") return;
  const handled = () => { event.preventDefault(); event.stopPropagation(); };
  if (menu) {
    if (event.key === "Escape") { handled(); closeActions(); return; }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      handled();
      highlightAction(menu.index + (event.key === "ArrowDown" ? 1 : -1));
      return;
    }
    if (event.key === "Enter" && !event.metaKey && !event.ctrlKey) {
      handled();
      if (!event.repeat) runAction(menu.entry, menu.actions[menu.index]);
      return;
    }
  }
  if (!event.metaKey && !event.ctrlKey) return;
  if (pressed("⌘K", event)) {
    handled();
    if (menu) closeActions();
    else openActions();
    return;
  }
  const entry = entries[selected];
  const action = entry && actionsFor(entry).slice(1).find(({ keys }) => keys && pressed(keys, event));
  if (action) {
    handled();
    if (!event.repeat) runAction(entry, action);
  }
}, true);
document.addEventListener("mousedown", (event) => {
  if (menu && event.target instanceof Node && !actionsMenu.contains(event.target) && !actionsButton.contains(event.target)) closeActions();
});
actionsButton.addEventListener("mousedown", (event) => event.preventDefault());
actionsButton.addEventListener("click", () => {
  if (menu) closeActions();
  else openActions();
});
document.querySelector("#settings")!.addEventListener("click", openSettings);
resetButton.addEventListener("click", () => reset(true));
back.addEventListener("click", returnToLauncher);

function returnToLauncher() {
  voice.cancel();
  cancelAnswer();
  codeQuestion = "";
  changeMode("launcher");
}
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") {
    event.preventDefault();
    if (voice.active()) { voice.cancel(); cancelAnswer(); return; }
    if (confirmProcess) {
      confirmProcess = undefined;
      launcherStatus.textContent = "";
      selectResult(selected, false);
      return;
    }
    if (mode !== "launcher") { returnToLauncher(); return; }
    void invoke("hide_panel").catch((error: unknown) => showError(String(error)));
  }
  if (event.metaKey && event.key === ",") {
    event.preventDefault();
    openSettings();
  }
  if (event.metaKey && event.key.toLowerCase() === "n") {
    event.preventDefault();
    if (mode === "chat") reset(true);
  }
});

conversation.addEventListener("click", (event) => {
  if (!(event.target instanceof Element)) return;
  const root = event.target.closest<HTMLElement>(".turn");
  const turn = root ? turns.get(root) : undefined;
  const citation = event.target.closest<HTMLElement>("[data-n]");
  const hit = turn?.hits.find(({ n }) => n === Number(citation?.dataset.n));
  // Keep generated markdown links from navigating the panel away from the chat.
  if (citation || event.target.closest("a")) event.preventDefault();
  if (hit) {
    void invoke("open_citation", { path: hit.path, page: hit.page, line: hit.line })
      .catch((error: unknown) => showError(String(error)));
  }
});

void Promise.all([
  ...voice.subscriptions,
  listen("launcher://preferences", () => void refreshOptions().catch(console.error)),
  listen("launcher://apps", () => { if (mode === "launcher" && route(input.value).kind === "app") searchLauncher(); }),
  listen("sources://changed", () => void refreshOptions().catch(console.error)),
  listen<number | null>("scope://changed", ({ payload }) => {
    if (current?.id === payload) { voice.stopSpeaking(); cancelAnswer(); }
    prefetch.cancel();
    chat.reset();
    void refreshOptions().catch(console.error);
  }),
  listen<boolean>("drop://hover", ({ payload }) => {
    document.querySelector<HTMLElement>("#drop-overlay")!.hidden = !payload;
    if (payload) showError();
  }),
  listen<string>("drop://error", ({ payload }) => showError(payload)),
  listen<number>("panel://shown", ({ payload: hiddenMs }) => {
    document.querySelector<HTMLElement>("#drop-overlay")!.hidden = true;
    if (options.reset_minutes > 0 && hiddenMs > options.reset_minutes * 60_000) reset();
    changeMode("launcher");
  }),
  // A hotkey for a command. Pressing it again while that command is open closes the panel.
  listen<{ command: CommandAction; fresh: boolean }>("panel://command", ({ payload: { command, fresh } }) => {
    const opens = {
      clipboard: "clipboard", snippets: "snippets", dictations: "dictations", kill_process: "processes",
      notes: "chat", code: "chat", settings: "", paste_dictation: "", window: "", pick_color: "", colors: "colors",
    }[command];
    if (!fresh && mode === opens) void invoke("hide_panel").catch(launcherError);
    else void runCommand(command).catch(launcherError);
  }),
  listen<RequestEvent & { hits: Citation[]; retrieval_ms: number; provider: string; answer_locale: string | null }>("answer://meta", ({ payload }) => {
    if (!current || payload.request_id !== current.id) return;
    voice.setAnswerLocale(payload.request_id, payload.answer_locale);
    current.hits = payload.hits;
    current.retrievalMs = payload.retrieval_ms;
    timings.textContent = `${retrievalLabel(current.retrievalMs)} · Waiting for ${payload.provider}…`;
  }),
  listen<RequestEvent & { text: string }>("answer://token", ({ payload }) => {
    if (!current || payload.request_id !== current.id) return;
    current.text += payload.text;
    voice.speak(payload.request_id, payload.text);
    if (!frame) frame = requestAnimationFrame(renderCurrent);
  }),
  listen<RequestEvent & { ttft_ms: number; tok_per_s: number }>("answer://done", ({ payload }) => {
    const turn = current;
    if (!turn || payload.request_id !== turn.id) return;
    voice.speak(turn.id, "", true);
    finish(turn);
    renderTurn(turn);
    if (turn.text) {
      chat.push(turn.query, turn.text, turn.hits.map(({ chunk_id }) => chunk_id));
    } else {
      turn.error.textContent = "The model returned an empty answer";
      turn.error.hidden = false;
    }
    timings.textContent = `${retrievalLabel(turn.retrievalMs)} · ttft ${Math.round(payload.ttft_ms)}ms · ${Math.round(payload.tok_per_s)} tok/s`;
    void renderDiagrams(turn);
    prefetch();
  }),
  listen<RequestEvent & { message: string }>("answer://error", ({ payload }) => handleError(payload)),
]).catch((error: unknown) => showError(String(error)));

changeMode("launcher");
void refreshOptions().catch(console.error);
