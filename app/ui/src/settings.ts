import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./settings.css";
import { entryGlyph, pathIcon, sectionGlyph, tile } from "./icons";

const providers = {
  groq: "Groq API",
  anthropic: "Anthropic API",
  open_ai: "OpenAI API",
  claude_code: "Claude Code on this Mac",
  codex: "Codex on this Mac",
  mlx: "Local model (MLX)",
} as const;
type Provider = keyof typeof providers;

interface Preferences {
  voice_locale: string;
  voice_read_answers: boolean;
  voice_mlx: boolean;
  provider: Provider;
  models: Record<string, string>;
  min_similarity: number;
  excerpts: number;
  memory: number;
  prefetch: boolean;
  eco_mode: boolean;
  navigation: boolean;
  file_search: boolean;
  clipboard_history: boolean;
  snippet_expansion: boolean;
  shortcut: string;
  hotkeys: (Target & { key: string })[];
  dictation: Dictation;
  windows: Windows;
  panel_width: number;
  panel_height: number;
  reset_minutes: number;
  default_profile: number | null;
}

/** Window actions: whether their shortcuts are on, and the shortcut of each action by id. */
interface Windows { enabled: boolean; shortcuts: Record<string, string> }

/** Dictation into other apps. `language` and `output_language` are ISO codes, or empty. */
interface Dictation {
  enabled: boolean;
  shortcut: string;
  engine: "local" | "groq";
  model: string;
  language: string;
  output_language: string;
  cleanup: boolean;
  cleanup_model: string;
  prompt: string;
  vocabulary: string;
  sounds: boolean;
}

/** What a hotkey opens: an application, folder or file by path, or a panel command. */
type Target = { path: string } | { command: string };
interface Snippet { id: number; name: string; keyword: string; text: string }
interface Quicklink { id: number; name: string; keyword: string; url: string }

interface Source {
  id: number;
  kind: "Notes" | "Code";
  path: string;
  enabled: boolean;
  is_file: boolean;
  captions: boolean | null;
  pdf_mode: "Text" | "Markdown";
  status: string | { Failed: string };
  last_ingested_at: number | null;
  file_count: number;
  failed_count: number;
  size: number;
}

interface Profile { id: number; name: string; sources: number[] }
interface Snapshot {
  preferences: Preferences;
  sources: Source[];
  profiles: Profile[];
  index_path: string;
  index_size: number;
  embedder: string;
  launch_status: number;
  snippets: Snippet[];
  quicklinks: Quicklink[];
  /** Whether macOS lets Accio post keystrokes, which pasting and keyword expansion need. */
  accessibility: boolean;
  /** The built-in cleanup instructions, shown when the user wants to adapt them. */
  dictation_prompt: string;
  /** Spoken languages on offer, as [ISO code, name]. */
  dictation_languages: [string, string][];
  window_actions: { id: string; title: string; default: string }[];
  /** Why an action's shortcut is not in use, by action id. */
  window_problems: Record<string, string>;
}

const sections = ["Model", "Sources", "Profiles", "Launcher", "Snippets", "Quicklinks", "Windows", "Search", "Shortcut & panel", "Voice", "Privacy", "Data"] as const;
type Section = typeof sections[number];

const nav = document.querySelector("nav")!;
const heading = document.querySelector("h1")!;
const notice = document.querySelector<HTMLParagraphElement>("#notice")!;
const content = document.querySelector<HTMLElement>("#content")!;
let snapshot: Snapshot;
let current: Section = "Model";
let version = 0;

function node<K extends keyof HTMLElementTagNameMap>(tag: K, text?: string) {
  const element = document.createElement(tag);
  if (text !== undefined) element.textContent = text;
  return element;
}

function status(text = "", error = false) {
  notice.textContent = text;
  notice.hidden = !text;
  notice.classList.toggle("error", error);
}

function fail(error: unknown) { status(String(error), true); }

function button(text: string, action: () => void | Promise<void>) {
  const control = node("button", text);
  control.type = "button";
  control.onclick = async () => {
    control.disabled = true;
    status();
    try { await action(); } catch (error) { fail(error); }
    finally { control.disabled = false; }
  };
  return control;
}

function field(title: string, control: HTMLElement) {
  const label = node("label");
  label.className = "field";
  label.append(node("span", title), control);
  return label;
}

function checkbox(text: string, checked: boolean, change: (checked: boolean) => Promise<void>) {
  const input = node("input");
  input.type = "checkbox";
  input.checked = checked;
  input.onchange = async () => {
    input.disabled = true;
    status();
    try { await change(input.checked); }
    catch (error) { input.checked = !input.checked; fail(error); }
    finally { input.disabled = false; }
  };
  const label = node("label");
  label.className = "checkbox";
  label.append(input, node("span", text));
  return label;
}

function select(value: string, options: [string, string][]) {
  const control = node("select");
  for (const [key, title] of options) {
    const option = node("option", title);
    option.value = key;
    control.append(option);
  }
  control.value = value;
  return control;
}

function number(value: number, min: number, max: number) {
  const input = node("input");
  input.type = "number";
  input.min = String(min);
  input.max = String(max);
  input.value = String(value);
  return input;
}

function row(...children: Node[]) {
  const result = node("div");
  result.className = "row";
  result.append(...children);
  return result;
}

function hint(text: string) {
  const paragraph = node("p", text);
  paragraph.className = "hint";
  return paragraph;
}

async function load() {
  snapshot = await invoke<Snapshot>("settings_snapshot");
}

async function update(change: Record<string, unknown>) {
  await invoke("change_preference", { change });
}

function render(section = current, clearStatus = true) {
  current = section;
  version += 1;
  if (clearStatus) status();
  heading.textContent = section;
  content.replaceChildren();
  for (const control of nav.querySelectorAll("button")) {
    if (control.textContent === section) control.setAttribute("aria-current", "page");
    else control.removeAttribute("aria-current");
  }
  switch (section) {
    case "Model": renderModel(); break;
    case "Sources": renderSources(); break;
    case "Profiles": renderProfiles(); break;
    case "Launcher": renderLauncher(); break;
    case "Snippets": renderSnippets(); break;
    case "Quicklinks": renderQuicklinks(); break;
    case "Windows": renderWindows(); break;
    case "Search": renderSearch(); break;
    case "Voice": renderVoice(); break;
    case "Shortcut & panel": renderPanel(); break;
    case "Privacy": renderPrivacy(); break;
    case "Data": renderData(); break;
  }
}

function renderModel() {
  const revision = version;
  const prefs = snapshot.preferences;
  const provider = prefs.provider;
  const model = prefs.models[provider] ?? "";
  const providerPicker = select(provider, Object.entries(providers));
  providerPicker.onchange = async () => {
    try {
      await update({ kind: "provider", provider: providerPicker.value });
      await load();
      if (current === "Model") render();
    } catch (error) { providerPicker.value = provider; fail(error); }
  };
  const controls = node("div");
  content.append(field("Provider", providerPicker), controls);
  const cli = provider === "claude_code" || provider === "codex";
  const keyProvider = !cli && provider !== "mlx";
  if (cli) {
    controls.append(hint("For personal use on this Mac. Starts your signed-in CLI for each question."));
  }
  if (provider === "mlx") {
    controls.append(hint("Uses an MLX server on 127.0.0.1:8080. Start it with mlx_lm.server --host 127.0.0.1."));
  }

  const modelInput = node("input");
  modelInput.value = model;
  modelInput.placeholder = cli ? "CLI default" : "Select or enter a model ID";
  modelInput.setAttribute("list", "models");
  const modelList = node("datalist");
  modelList.id = "models";
  const setModels = (models: string[]) => {
    modelList.replaceChildren(...models.map((id) => {
      const option = node("option");
      option.value = id;
      return option;
    }));
  };
  modelInput.onchange = async () => {
    const value = modelInput.value.trim();
    try {
      await update({ kind: "model", provider, model: value });
      prefs.models[provider] = value;
    } catch (error) { fail(error); }
  };
  controls.append(field("Model", modelInput), modelList);
  {
    const refresh = async () => {
      const models = await invoke<string[]>("provider_models", { provider });
      if (version === revision) setModels(models);
    };
    controls.append(button("Refresh model list", refresh));
    void refresh().catch(() => {});
  }

  if (keyProvider) {
    const key = node("input");
    key.type = "password";
    key.autocomplete = "off";
    key.placeholder = "Enter a new key";
    const result = node("p");
    result.className = "hint";
    result.setAttribute("role", "status");
    const test = button("Test & store key", async () => {
      modelInput.disabled = true;
      key.disabled = true;
      result.textContent = "Testing…";
      try {
        const response = await invoke<{ ttft_ms: number; models: string[]; model: string }>(
          "test_api_key", { provider, key: key.value, model: modelInput.value },
        );
        setModels(response.models);
        modelInput.value = response.model;
        prefs.models[provider] = response.model;
        key.value = "";
        result.textContent = `Stored in Keychain · first token in ${Math.round(response.ttft_ms)} ms`;
      } catch (error) {
        result.textContent = "";
        throw error;
      } finally {
        modelInput.disabled = false;
        key.disabled = false;
      }
    });
    controls.append(field("API key", key), test, result);
  }
}

const nameOf = (path: string) => path.split("/").filter(Boolean).at(-1) ?? path;
const bytes = (size: number) => size < 1024 * 1024
  ? `${Math.round(size / 1024)} KB`
  : `${(size / (1024 * 1024)).toFixed(1)} MB`;

function sourceStatus(source: Source) {
  if (typeof source.status !== "string") return source.status.Failed;
  if (source.status !== "Idle") return source.status === "Running" ? "Indexing…" : source.status;
  if (!source.last_ingested_at) return "Never indexed";
  const minutes = Math.max(0, Math.floor((Date.now() / 1000 - source.last_ingested_at) / 60));
  const when = minutes < 1 ? "just now" : minutes < 60 ? `${minutes} min ago`
    : minutes < 1440 ? `${Math.floor(minutes / 60)} h ago` : `${Math.floor(minutes / 1440)} d ago`;
  return `Indexed ${when} · ${source.file_count} files · ${bytes(source.size)}`;
}

async function sourceChange(id: number, change: Record<string, unknown>) {
  await invoke("change_source", { id, change });
  await refreshSources();
}

async function folders(parent: HTMLElement, source: Source, path = "") {
  const entries = await invoke<[string, string, boolean][]>("source_folders", { id: source.id, path });
  parent.replaceChildren();
  if (!entries.length) parent.append(hint("No subfolders"));
  for (const [name, childPath, excluded] of entries) {
    const details = node("details");
    const summary = node("summary", name);
    const nested = node("div");
    nested.className = "folder";
    details.append(summary, nested);
    details.ontoggle = async () => {
      if (!details.open || nested.childElementCount) return;
      const include = checkbox("Include folder", !excluded, async (checked) => {
        await sourceChange(source.id, { kind: "exclude", path: childPath, excluded: !checked });
      });
      const children = node("div");
      nested.append(include, children);
      try { await folders(children, source, childPath); } catch (error) { fail(error); }
    };
    parent.append(details);
  }
}

const sourceCards = new Map<number, HTMLElement>();

function syncSourceList(list: HTMLElement) {
  const present = new Set(snapshot.sources.map(({ id }) => id));
  for (const [id, card] of sourceCards) {
    if (!present.has(id)) { card.remove(); sourceCards.delete(id); }
  }
  list.querySelector(".empty")?.remove();
  if (!snapshot.sources.length) {
    const empty = hint("Add a folder or a file to start indexing your notes.");
    empty.classList.add("empty");
    list.append(empty);
  }
  for (const source of snapshot.sources) {
    let card = sourceCards.get(source.id);
    if (!card) {
      card = createSourceCard(source);
      list.append(card);
      sourceCards.set(source.id, card);
    }
    card.classList.toggle("disabled-source", !source.enabled);
    card.querySelector<HTMLElement>(".source-status")!.textContent = sourceStatus(source);
    const enabled = card.querySelector<HTMLInputElement>(".use-source input")!;
    if (!enabled.disabled) enabled.checked = source.enabled;
    const active = source.status === "Running" || source.status === "Queued";
    card.querySelectorAll<HTMLButtonElement>("[data-idle]").forEach((control) => { control.hidden = active; });
    card.querySelector<HTMLButtonElement>("[data-cancel]")!.hidden = !active;
    const failed = card.querySelector<HTMLButtonElement>("[data-failed]")!;
    failed.hidden = source.failed_count === 0;
    failed.textContent = `Failed files (${source.failed_count})`;
  }
}

function createSourceCard(source: Source) {
  const card = node("section");
  card.className = "source-card";
  const title = node("h2", nameOf(source.path));
  const path = hint(source.path);
  const sourceState = hint("");
  sourceState.classList.add("source-status");
  const enabled = checkbox("Use in answers", source.enabled, (value) =>
    sourceChange(source.id, { kind: "enabled", enabled: value }));
  enabled.classList.add("use-source");
  const isCode = source.kind === "Code";
  if (isCode) {
    // Code repositories never join note answers; they are asked with @name.
    enabled.hidden = true;
    enabled.querySelector("input")!.disabled = true;
    title.textContent = `${nameOf(source.path)} · code`;
  }
  const reingest = button("Re-ingest", () => sourceChange(source.id, { kind: "reingest", force: false }));
  const force = button("Force rebuild", () => sourceChange(source.id, { kind: "reingest", force: true }));
  reingest.dataset.idle = "";
  force.dataset.idle = "";
  const cancel = button("Cancel ingestion", () => sourceChange(source.id, { kind: "cancel" }));
  cancel.dataset.cancel = "";
  const remove = button("Remove", async () => {
    if (await confirmAction(`Remove ${nameOf(source.path)} and its index?`)) {
      await sourceChange(source.id, { kind: "remove" });
    }
  });
  const failedList = node("ul");
  failedList.hidden = true;
  const failures = button("", async () => {
    if (!failedList.hidden) { failedList.hidden = true; return; }
    const files = await invoke<{ path: string; error: string }[]>("failed_files", { id: source.id });
    failedList.replaceChildren(...files.map(({ path, error }) => node("li", `${nameOf(path)} · ${error}`)));
    failedList.hidden = false;
  });
  failures.dataset.failed = "";
  card.append(title, path, sourceState, enabled, row(reingest, force, cancel, remove, failures), failedList);
  if (isCode) {
    card.append(hint(`Ask about it in the panel with @${nameOf(source.path)}. Coding agents search it through accio-mcp. Tests, build output and dependencies are excluded; adjust under Subfolders.`));
  }
  if (!isCode && (!source.is_file || source.path.toLowerCase().endsWith(".pdf"))) {
    const mode = select(source.pdf_mode, [["Text", "Plain text"], ["Markdown", "Markdown"]]);
    mode.onchange = async () => {
      try { await sourceChange(source.id, { kind: "pdf", markdown: mode.value === "Markdown" }); }
      catch (error) { mode.value = source.pdf_mode; fail(error); }
    };
    card.append(field("PDF extraction", mode));
  }
  if (!isCode && (!source.is_file || /\.(png|jpe?g|heic|webp)$/i.test(source.path))) {
    card.append(checkbox("Generate image captions", source.captions ?? false, (value) =>
      sourceChange(source.id, { kind: "captions", enabled: value })));
  }
  if (!source.is_file) {
    const tree = node("details");
    const children = node("div");
    children.className = "folder";
    tree.append(node("summary", "Subfolders"), children);
    tree.ontoggle = () => {
      if (tree.open && !children.childElementCount) void folders(children, source).catch(fail);
    };
    card.append(tree);
  }
  return card;
}

async function confirmAction(message: string) {
  const dialog = node("dialog");
  const cancel = button("Cancel", () => dialog.close());
  cancel.autofocus = true;
  dialog.append(node("p", message), row(cancel, button("Confirm", () => dialog.close("yes"))));
  document.body.append(dialog);
  return new Promise<boolean>((resolve) => {
    dialog.addEventListener("close", () => {
      resolve(dialog.returnValue === "yes");
      dialog.remove();
    }, { once: true });
    dialog.showModal();
  });
}

function renderSources() {
  sourceCards.clear();
  const list = node("div");
  list.id = "source-list";
  content.append(row(
    button("Add folder…", () => invoke("pick_source", { files: false })),
    button("Add files…", () => invoke("pick_source", { files: true })),
    button("Add code repository…", () => invoke("pick_code_repository")),
  ), list);
  syncSourceList(list);
}

async function refreshSources() {
  await load();
  const list = document.querySelector<HTMLElement>("#source-list");
  if (list) syncSourceList(list);
}

function renderProfiles() {
  const prefs = snapshot.preferences;
  const profileOptions: [string, string][] = snapshot.profiles.map(({ id, name }) => [String(id), name]);
  const defaultProfile = select(String(prefs.default_profile ?? ""), [["", "None"], ...profileOptions]);
  defaultProfile.onchange = () => {
    void update({ kind: "default_profile", id: Number(defaultProfile.value) || null })
      .then(load).catch(fail);
  };
  const add = node("input");
  add.placeholder = "Profile name";
  add.setAttribute("aria-label", "Profile name");
  const create = button("Create from enabled sources", async () => {
    await invoke("save_profile", { id: null, name: add.value,
      sources: snapshot.sources.filter(({ enabled }) => enabled).map(({ id }) => id) });
    await load();
    render();
  });
  content.append(field("Default at launch", defaultProfile), row(add, create),
    hint("Type @ followed by a profile name in the chat panel to switch to it."));
  for (const profile of snapshot.profiles) {
    const card = node("section");
    card.className = "source-card";
    const name = node("input");
    name.value = profile.name;
    const members = new Set(profile.sources);
    async function save() {
      await invoke("save_profile", { id: profile.id, name: name.value, sources: [...members] });
      profile.name = name.value.trim();
      const option = [...defaultProfile.options].find(({ value }) => value === String(profile.id));
      if (option) option.textContent = profile.name;
    }
    name.onchange = () => { void save().catch(fail); };
    const details = node("details");
    details.append(node("summary", "Sources in this profile"));
    for (const source of snapshot.sources) {
      details.append(checkbox(nameOf(source.path), members.has(source.id), async (checked) => {
        if (checked) members.add(source.id);
        else members.delete(source.id);
        try { await save(); }
        catch (error) {
          if (checked) members.delete(source.id);
          else members.add(source.id);
          throw error;
        }
      }));
    }
    card.append(field("Name", name), details, row(button("Use profile", async () => {
      await invoke("use_profile", { id: profile.id });
      status(`Using ${profile.name}`);
    }), button("Delete", async () => {
      if (!await confirmAction(`Delete ${profile.name}?`)) return;
      await invoke("delete_profile", { id: profile.id });
      await load();
      render();
    })));
    content.append(card);
  }
}

function renderLauncher() {
  const prefs = snapshot.preferences;
  content.append(
    checkbox("Enable navigation", prefs.navigation, (enabled) => update({ kind: "navigation", enabled })),
    hint("Find and open installed apps by name. Type / to search only applications."),
    checkbox("Enable file search", prefs.file_search, (enabled) => update({ kind: "file_search", enabled })),
    hint("Type # before a filename to search the macOS Spotlight index."),
    checkbox("Clipboard history", prefs.clipboard_history, async (enabled) => {
      await update({ kind: "clipboard_history", enabled });
      prefs.clipboard_history = enabled;
    }),
    hint("Keeps the last 200 pieces of text you copy, on this Mac. Open it with the Clipboard History command, or give it a hotkey under Shortcut & panel. Items that password managers mark as secret are skipped. Turning this off deletes the history."),
    row(button("Clear clipboard history…", async () => {
      if (!await confirmAction("Delete everything in the clipboard history, pinned items included?")) return;
      await invoke("clear_clipboard");
      status("Clipboard history cleared");
    })),
    ...pasteAccess(),
    checkbox("Eco Mode", prefs.eco_mode, (enabled) => update({ kind: "eco_mode", enabled })),
    hint("Release notes models after 5 minutes idle and stop their helper after 30 minutes. The next notes search takes longer.")
  );
}

/** Shown until macOS lets Accio paste: what is missing, and a button that asks for it. */
function pasteAccess() {
  if (snapshot.accessibility) return [];
  return [
    hint("Accio pastes for you once it has the Accessibility permission. Until then it copies, and you press ⌘V."),
    row(button("Allow pasting…", async () => {
      const allowed = await invoke<boolean>("request_accessibility");
      status(allowed ? "Accio can paste now." : "Turn on Accio under System Settings → Privacy & Security → Accessibility.");
      await load();
      if (allowed) render(current, false);
    })),
  ];
}

/** A collapsible card for one saved item, or for adding a new one. */
function itemCard(options: {
  title: string; keyword?: string; open: boolean; saveLabel: string;
  fields: [string, HTMLInputElement | HTMLTextAreaElement][];
  save: () => Promise<unknown>; remove?: () => Promise<unknown>;
}) {
  const card = node("details");
  card.className = "source-card item";
  card.open = options.open;
  const summary = node("summary", options.title);
  if (options.keyword) summary.append(node("kbd", options.keyword));
  const reload = async (action: () => Promise<unknown>) => {
    await action();
    await load();
    render();
  };
  const controls = [button(options.saveLabel, () => reload(options.save))];
  const { remove } = options;
  if (remove) {
    controls.push(button("Delete", async () => {
      if (await confirmAction(`Delete ${options.title}?`)) await reload(remove);
    }));
  }
  card.append(summary, ...options.fields.map(([title, control]) => field(title, control)), row(...controls));
  return card;
}

function textInput(value: string, placeholder: string) {
  const input = node("input");
  input.value = value;
  input.placeholder = placeholder;
  input.spellcheck = false;
  return input;
}

function snippetCard(snippet?: Snippet) {
  const name = textInput(snippet?.name ?? "", "Email signature");
  const keyword = textInput(snippet?.keyword ?? "", ";sig (optional)");
  const text = node("textarea");
  text.value = snippet?.text ?? "";
  text.placeholder = "The text to paste";
  return itemCard({
    title: snippet?.name ?? "New snippet", keyword: snippet?.keyword, open: !snippet && !snapshot.snippets.length,
    saveLabel: snippet ? "Save" : "Add snippet",
    fields: [["Name", name], ["Keyword", keyword], ["Text", text]],
    save: () => invoke("save_snippet", { id: snippet?.id ?? null, snippet: { name: name.value, keyword: keyword.value, text: text.value } }),
    remove: snippet && (() => invoke("delete_snippet", { id: snippet.id })),
  });
}

function renderSnippets() {
  const prefs = snapshot.preferences;
  content.append(
    hint("Text you paste often. Find a snippet by name in the panel and press Return to paste it where you were typing. {date}, {time} and {clipboard} are filled in as it is pasted."),
    checkbox("Expand keywords as you type", prefs.snippet_expansion, async (enabled) => {
      try { await update({ kind: "snippet_expansion", enabled }); }
      finally { await load(); }
      prefs.snippet_expansion = enabled;
    }),
    hint("Type a snippet's keyword in any app and it turns into the text. For this Accio watches key presses; it keeps the last few characters in memory and stores nothing. A keyword that starts with a symbol, such as ;sig, never fires by accident."),
    ...pasteAccess(),
    snippetCard(), ...snapshot.snippets.map(snippetCard));
}

function quicklinkCard(link?: Quicklink) {
  const name = textInput(link?.name ?? "", "GitHub");
  const keyword = textInput(link?.keyword ?? "", "gh");
  const url = textInput(link?.url ?? "", "https://github.com/search?q={query}");
  return itemCard({
    title: link?.name ?? "New quicklink", keyword: link?.keyword, open: !link && !snapshot.quicklinks.length,
    saveLabel: link ? "Save" : "Add quicklink",
    fields: [["Name", name], ["Keyword", keyword], ["Address", url]],
    save: () => invoke("save_quicklink", { id: link?.id ?? null, link: { name: name.value, keyword: keyword.value, url: url.value } }),
    remove: link && (() => invoke("delete_quicklink", { id: link.id })),
  });
}

function renderQuicklinks() {
  content.append(
    hint("Type a keyword and what to look for, such as gh accio, and press Return. {query} in the address is replaced by what you typed. An address without {query} just opens. App addresses such as obsidian:// work too."),
    quicklinkCard(), ...snapshot.quicklinks.map(quicklinkCard));
}

function renderSearch() {
  const prefs = snapshot.preferences;
  const slider = node("input");
  slider.type = "range";
  slider.min = "0";
  slider.max = "100";
  slider.value = String(Math.round((1 - prefs.min_similarity) * 100));
  const excerpts = number(prefs.excerpts, 1, 10);
  const memory = number(prefs.memory, 0, 6);
  let prefetch = prefs.prefetch;
  async function save() {
    if (!excerpts.checkValidity() || !memory.checkValidity()) throw new Error("Check the number of excerpts and turns.");
    await update({ kind: "search", similarity: 1 - slider.valueAsNumber / 100,
      excerpts: excerpts.valueAsNumber, memory: memory.valueAsNumber, prefetch });
  }
  for (const control of [slider, excerpts, memory]) control.onchange = () => { void save().catch(fail); };
  content.append(field("Match notes", row(node("span", "Stricter"), slider, node("span", "Looser"))),
    field("Excerpts sent", excerpts), field("Conversation memory (turns)", memory),
    checkbox("Retrieve while typing", prefetch, async (value) => {
      prefetch = value;
      try { await save(); } catch (error) { prefetch = !value; throw error; }
    }));
}

function renderVoice() {
  const prefs = snapshot.preferences;
  const language = select(prefs.voice_locale, [
    ["en-US", "English (US)"], ["en-GB", "English (UK)"], ["de-DE", "Deutsch (Deutschland)"],
  ]);
  let readAnswers = prefs.voice_read_answers;
  let mlx = prefs.voice_mlx;
  const save = () => update({ kind: "voice", locale: language.value, read_answers: readAnswers, mlx });
  language.onchange = () => void save().catch(fail);
  content.append(field("Preferred speech language", language), checkbox("Read answers to voice questions", readAnswers, async (value) => {
    readAnswers = value;
    try { await save(); } catch (error) { readAnswers = !value; throw error; }
  }), checkbox("Use local MLX speech models", mlx, async (value) => {
    mlx = value;
    try { await save(); } catch (error) { mlx = !value; throw error; }
  }), hint("Replies follow the question’s language. This preference sets Apple dictation and the fallback for ambiguous speech."), hint("MLX models download once on first use."), hint("Speech recognition and playback run on your Mac. Submitted text uses your selected answer provider."),
  hint(`Hold ${prefs.shortcut} to dictate, or use Conversation mode in the chat panel.`), renderDictation());
}

function textArea(value: string, placeholder: string) {
  const area = node("textarea");
  area.value = value;
  area.placeholder = placeholder;
  area.spellcheck = false;
  return area;
}

function renderDictation() {
  const revision = version;
  const settings = { ...snapshot.preferences.dictation };
  /** Saves one change; on failure the caller puts its control back. */
  const save = async (change: Partial<Dictation>) => {
    await update({ kind: "dictation", settings: { ...settings, ...change } });
    Object.assign(settings, change);
    snapshot.preferences.dictation = { ...settings };
  };
  const onChange = <C extends HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>(
    control: C, key: keyof Dictation, restore: () => void,
  ) => {
    control.onchange = () => void save({ [key]: control.value }).catch((error: unknown) => { restore(); fail(error); });
    return control;
  };
  const toggle = (title: string, key: "enabled" | "cleanup" | "sounds") =>
    checkbox(title, settings[key], (checked) => save({ [key]: checked }));

  // One key held on its own, in place of a key combination.
  const keys: [string, string][] = [["RightOption", "Right Option"], ["RightCommand", "Right Command"], ["Fn", "Fn (Globe)"]];
  const alone = () => keys.some(([value]) => value === settings.shortcut) ? settings.shortcut : "";
  const shortcut = textInput(alone() ? "" : settings.shortcut, "Press a shortcut");
  shortcut.onkeydown = (event) => {
    const pressed = pressedShortcut(event);
    if (!pressed) return;
    event.preventDefault();
    shortcut.value = pressed;
    shortcut.dispatchEvent(new Event("change"));
  };
  onChange(shortcut, "shortcut", () => { shortcut.value = alone() ? "" : settings.shortcut; });
  const combination = field("Shortcut", shortcut);
  const key = select(alone(), [["", "A key combination"], ...keys]);
  const showCombination = () => { combination.hidden = key.value !== ""; };
  key.onchange = () => {
    showCombination();
    if (!key.value) {
      // Nothing changes until a combination is pressed.
      shortcut.value = "";
      shortcut.focus();
      return;
    }
    void save({ shortcut: key.value }).catch((error: unknown) => {
      key.value = alone();
      showCombination();
      fail(error);
    });
  };
  showCombination();

  const languages = snapshot.dictation_languages;
  const engine = onChange(select(settings.engine, [
    ["local", "On this Mac (audio stays here)"], ["groq", "Groq Whisper (audio is uploaded)"],
  ]), "engine", () => { engine.value = settings.engine; });
  const model = onChange(select(settings.model, [
    ["whisper-large-v3-turbo", "whisper-large-v3-turbo (fastest)"], ["whisper-large-v3", "whisper-large-v3 (most accurate)"],
  ]), "model", () => { model.value = settings.model; });
  const spoken = onChange(select(settings.language, [["", "Detect automatically"], ...languages]),
    "language", () => { spoken.value = settings.language; });
  const written = onChange(select(settings.output_language, [["", "Same as spoken"], ...languages]),
    "output_language", () => { written.value = settings.output_language; });

  const provider = hint("");
  provider.setAttribute("role", "status");
  void invoke<{ groq: boolean; cleaner: string | null }>("dictation_status").then(({ groq, cleaner }) => {
    if (version !== revision) return;
    provider.textContent = [
      cleaner
        ? `Cleanup runs on ${cleaner}. It is sent what you said and your vocabulary, and nothing else: no screenshots, no window titles, no text from the app you dictate into.`
        : "No fast model is set up for cleanup, so text is pasted as heard. Add a Groq API key under Model.",
      settings.engine === "groq" && !groq ? "Groq Whisper needs a Groq API key under Model. Until then the model on this Mac is used." : "",
    ].filter(Boolean).join(" ");
  }).catch(fail);

  const vocabulary = onChange(textArea(settings.vocabulary, "Accio, PostgreSQL, Søren"),
    "vocabulary", () => { vocabulary.value = settings.vocabulary; });
  const prompt = onChange(textArea(settings.prompt, "Leave empty to use the built-in instructions."),
    "prompt", () => { prompt.value = settings.prompt; });
  prompt.rows = 8;
  const instructions = node("details");
  instructions.append(node("summary", "Cleanup instructions"),
    hint("Your own instructions replace the built-in ones. Start from the built-in text to adapt it."), prompt,
    row(button("Start from the built-in instructions", () => {
      prompt.value = snapshot.dictation_prompt;
      prompt.focus();
    }), button("Use the built-in instructions", async () => {
      await save({ prompt: "" });
      prompt.value = "";
    })));

  const block = node("div");
  block.append(node("h2", "Dictation into other apps"),
    toggle("Dictate into other apps", "enabled"),
    hint("Hold the key in any app, speak, and release: the text is pasted where the cursor is. A short tap keeps listening until you press again. Esc cancels."),
    field("Dictation key", key), combination,
    hint("A single key dictates only when held on its own: with another key, as in Option-L, it types as usual. It needs the Accessibility permission. For Fn, set “Press 🌐 key to” to “Do Nothing” in System Settings → Keyboard."),
    field("Speech recognition", engine), field("Groq speech model", model),
    field("Spoken language", spoken), field("Written language", written),
    toggle("Play a sound when recording starts and stops", "sounds"),
    toggle("Clean up what I said", "cleanup"),
    hint("Removes filler words and false starts and fixes punctuation, without changing what you meant. Off pastes the words as heard."),
    provider, field("Vocabulary", vocabulary),
    hint("Names and terms to spell exactly, separated by commas or lines."),
    instructions, ...pasteAccess(),
    hint("The last 30 dictations are kept on this Mac as text, for Paste Last Dictation and Dictation History. No audio is stored."));
  return block;
}

const commandTitles: Record<string, string> = {
  clipboard: "Clipboard History", snippets: "Snippets", notes: "Accio Notes", code: "Accio Code", kill_process: "Kill Process",
  dictations: "Dictation History", paste_dictation: "Paste Last Dictation",
  pick_color: "Pick Color", colors: "Color History",
};
const isApp = (path: string) => /\.app$/i.test(path);
const targetTitle = (target: Target) => "path" in target
  ? nameOf(target.path).replace(/\.app$/i, "")
  : commandTitles[target.command] ?? target.command;
const sameTarget = (a: Target, b: Target) => "path" in a ? "path" in b && a.path === b.path : "command" in b && a.command === b.command;
const targetIcon = (target: Target) => "path" in target
  ? pathIcon(target.path, isApp(target.path) ? "app" : "folder")
  : tile(entryGlyph({ kind: "command", action: target.command }), 14);

const editingKeys = ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Enter", "Backspace", "Delete", "Space"];

/**
 * Writes a pressed combination the way the desktop reads it, such as Alt+Shift+Z.
 * `editing` also takes arrows, Return, Delete and Space, for fields nobody types in.
 */
function pressedShortcut(event: KeyboardEvent, editing = false) {
  const functionKey = /^F(?:[1-9]|1[0-9]|20)$/.test(event.key);
  const typed = /^(?:Key([A-Z])|Digit([0-9]))$/.exec(event.code);
  const named = typed ? typed[1] ?? typed[2] : editing && editingKeys.includes(event.code) ? event.code : undefined;
  // event.code names the physical key, so Option-Z stays Z instead of becoming Ω.
  const key = functionKey ? event.key : event.ctrlKey || event.altKey || event.metaKey ? named : undefined;
  if (!key) return;
  return [event.ctrlKey && "Control", event.altKey && "Alt", event.shiftKey && "Shift", event.metaKey && "Super", key]
    .filter(Boolean).join("+");
}

const keySymbols: Record<string, string> = {
  Control: "⌃", Alt: "⌥", Shift: "⇧", Super: "⌘", ArrowLeft: "←", ArrowRight: "→", ArrowUp: "↑", ArrowDown: "↓",
  Enter: "↩", Backspace: "⌫", Delete: "⌦",
};
/** A saved shortcut as macOS writes it: Control+Alt+ArrowLeft becomes ⌃⌥←. */
const shortcutSymbols = (shortcut: string) => shortcut.split("+").map((part) => keySymbols[part] ?? part).join("");

function renderWindows() {
  const settings = snapshot.preferences.windows;
  const save = async (next: Windows) => {
    await update({ kind: "windows", settings: next });
    await load();
    render(current, false);
  };
  const bind = (id: string, shortcut: string) => save({ ...settings, shortcuts: { ...settings.shortcuts, [id]: shortcut } });
  const rows = snapshot.window_actions.flatMap(({ id, title }) => {
    const shortcut = settings.shortcuts[id] ?? "";
    const key = node("input");
    key.readOnly = true;
    key.value = shortcutSymbols(shortcut);
    key.placeholder = "No shortcut";
    key.setAttribute("aria-label", `Shortcut for ${title}. Press a key combination to change it.`);
    key.onkeydown = (event) => {
      const pressed = pressedShortcut(event, true);
      if (!pressed) return;
      event.preventDefault();
      status();
      void bind(id, pressed).catch(fail);
    };
    const item = row(node("span", title), key, button("Clear", () => bind(id, "")));
    item.classList.add("hotkey", "window-action");
    const problem = settings.enabled && shortcut ? snapshot.window_problems[id] : undefined;
    return problem ? [item, hint(problem)] : [item];
  });
  content.append(
    checkbox("Move windows with shortcuts", settings.enabled, (enabled) => save({ ...settings, enabled })),
    hint("Each shortcut moves the window you are working in. Keep the modifier keys down and press a second half to combine the two: Left Half, then Bottom Half, is the bottom-left quarter. With several displays, pressing Left Half or Right Half again moves the window on to the next display; otherwise a repeated half steps through half, two thirds and one third."),
    hint("To change a shortcut, click it and press the new combination. The actions are also in the panel: type their name."),
    ...rows,
    row(button("Restore default shortcuts", () => save({
      ...settings, shortcuts: Object.fromEntries(snapshot.window_actions.map((action) => [action.id, action.default])),
    }))),
    ...pasteAccess(),
    hint("Another window tool with the same shortcuts, such as Rectangle, would act on every press too. Quit it, or turn this off."),
  );
}

function renderHotkeys() {
  const editor = node("div");
  let target: Target | undefined;
  const chosen = node("span", "Choose what the hotkey opens.");
  const key = node("input");
  key.placeholder = "Press a shortcut";
  key.onkeydown = (event) => {
    const shortcut = pressedShortcut(event);
    if (!shortcut) return;
    event.preventDefault();
    key.value = shortcut;
  };
  const choose = (next: Target) => {
    target = next;
    chosen.replaceChildren(targetIcon(next), node("span", targetTitle(next)));
    key.value = snapshot.preferences.hotkeys.find((binding) => sameTarget(binding, next))?.key ?? "";
    key.focus();
  };
  const save = button("Save hotkey", async () => {
    if (!target || !key.value.trim()) throw new Error("Choose what to open and press a shortcut.");
    await invoke("set_hotkey", { target, key: key.value.trim() });
    await load();
    render();
  });
  const pick = (title: string, kind: "app" | "folder" | "file") => button(title, async () => {
    const path = await invoke<string | null>("choose_hotkey_target", { kind });
    if (path) choose({ path });
  });
  const command = select("", [["", "Accio command…"], ...Object.entries(commandTitles)]);
  command.setAttribute("aria-label", "Accio command");
  command.onchange = () => {
    if (command.value) choose({ command: command.value });
    command.value = "";
  };
  chosen.className = "hotkey-target";
  const rows = snapshot.preferences.hotkeys.map((binding) => {
    const bound: Target = "path" in binding ? { path: binding.path } : { command: binding.command };
    const title = node("span", targetTitle(bound));
    if ("path" in bound) title.title = bound.path;
    const item = row(targetIcon(bound), title, node("kbd", binding.key),
      button("Edit", () => choose(bound)),
      button("Remove", async () => {
        await invoke("set_hotkey", { target: bound, key: null });
        await load();
        render();
      }));
    item.classList.add("hotkey");
    return item;
  });
  editor.append(node("h2", "Hotkeys"),
    hint("One key for an app, a folder, a file or an Accio command. An app's hotkey also hides it again; a folder opens in Finder. Use F1–F20 on their own or any key with Control, Option or Command. If macOS uses the top row for media controls, hold Fn or enable standard function keys."),
    ...rows, row(pick("Application…", "app"), pick("Folder…", "folder"), pick("File…", "file"), command),
    row(chosen), row(field("Shortcut", key), save));
  return editor;
}

function renderPanel() {
  const prefs = snapshot.preferences;
  const shortcut = node("input");
  shortcut.value = prefs.shortcut;
  shortcut.onchange = async () => {
    try { await update({ kind: "shortcut", value: shortcut.value }); }
    catch (error) { fail(error); }
  };
  const width = number(prefs.panel_width, 480, 1600);
  const height = number(prefs.panel_height, 320, 1000);
  const reset = number(prefs.reset_minutes, 0, 120);
  async function save() {
    if ([width, height, reset].some((input) => !input.checkValidity())) throw new Error("Check the panel dimensions and reset time.");
    await update({ kind: "panel", width: width.valueAsNumber, height: height.valueAsNumber,
      reset_minutes: reset.valueAsNumber });
  }
  for (const control of [width, height, reset]) control.onchange = () => { void save().catch(fail); };
  const login = checkbox("Launch at login", [1, 2].includes(snapshot.launch_status), async (enabled) => {
    const value = await invoke<number>("launch_at_login", { enabled });
    if (value === 2) status("Allow Accio in System Settings under Login Items.");
  });
  if (snapshot.launch_status < 0 || snapshot.launch_status === 3) {
    login.querySelector("input")!.disabled = true;
    login.title = "Launch at login requires an installed Accio.app bundle.";
  }
  content.append(field("Global shortcut", shortcut), hint("For example, Alt+Space or Control+Shift+A."),
    field("Width (points)", width), field("Height (points)", height), field("Reset after hidden (minutes)", reset),
    hint("Set reset time to 0 to keep the conversation until you clear it."), login, renderHotkeys());
}

function renderPrivacy() {
  const prompt = node("pre");
  prompt.hidden = true;
  content.append(button("Inspect last prompt", async () => {
    const messages = await invoke<{ role: string; content: string }[]>("last_prompt");
    prompt.textContent = messages.length
      ? messages.map(({ role, content }) => `[${role}]\n${content}`).join("\n\n")
      : "No question has been sent in this session.";
    prompt.hidden = false;
  }), prompt);
}

function renderData() {
  const helper = hint(snapshot.embedder);
  void invoke<{ running: boolean; memory: number | null }>("embedding_status").then(({ running, memory }) => {
    helper.textContent = `${snapshot.embedder} · ${running && memory !== null ? `running · ${bytes(memory)} resident memory` : "memory unavailable"}`;
  }).catch(fail);
  content.append(node("h2", "Index"), hint(snapshot.index_path), hint(bytes(snapshot.index_size)),
    row(button("Reveal index", () => invoke("reveal_index")), button("Clear index…", async () => {
      if (!await confirmAction("Clear indexed excerpts for all sources? You can re-ingest them from Sources.")) return;
      await invoke("clear_index");
      await load();
      render();
    })),
    node("h2", "Embedding helper"), helper,
    button("Reveal logs", () => invoke("reveal_logs")));
}

for (const section of sections) {
  const control = button(section, async () => {
    await load();
    render(section);
  });
  control.prepend(tile(sectionGlyph(section), 14));
  nav.append(control);
}

let refreshTimer: ReturnType<typeof setTimeout>;
void listen("sources://changed", () => {
  if (current !== "Sources") return;
  clearTimeout(refreshTimer);
  refreshTimer = setTimeout(() => void refreshSources().catch(fail), 100);
});
/** The section another window asked for, such as "Edit snippets…" in the panel. */
async function requested() {
  const section = await invoke<string | null>("take_settings_section");
  return sections.find((known) => known === section);
}
void listen("settings://section", async () => {
  const section = await requested();
  if (!section) return;
  await load();
  render(section);
});
void load().then(async () => render(await requested() ?? current)).catch(fail);
