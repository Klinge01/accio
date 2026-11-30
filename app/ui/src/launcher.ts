export type SearchKind = "app" | "file";
export interface PathEntry {
  kind: SearchKind;
  title: string;
  path: string;
  preferred?: boolean;
}
export interface ProcessIdentity { pid: number; started_s: number; started_us: number }
export interface ProcessMatch { name: string; identity: ProcessIdentity }

/** A snippet as the panel lists it. The full text stays in the desktop until it is pasted. */
export interface SnippetView { id: number; name: string; keyword: string; preview: string }
export interface Quicklink { id: number; name: string; keyword: string; url: string }
/** One clipboard history item: a one-line preview, when it was copied, and in which app. */
export interface Clip { id: number; title: string; pinned: boolean; at: number; app: string | null }

/** One past dictation: a one-line preview, when it was spoken, and whether cleanup changed it. */
export interface DictationView { id: number; title: string; at: number; edited: boolean }

export type CommandAction = "notes" | "code" | "settings" | "kill_process" | "clipboard" | "snippets"
  | "dictations" | "paste_dictation" | "window";
/** A window action on offer: its id for the desktop, and its title. */
export interface WindowAction { id: string; title: string }
/** `window` is the window action a "window" command carries out. */
export type Entry = PathEntry | { kind: "command"; title: string; action: CommandAction; window?: string }
  | { kind: "repo"; title: string; id: number }
  | { kind: "calculator"; title: string }
  | { kind: "process"; title: string; identity: ProcessIdentity }
  | ({ kind: "clip" } & Clip)
  | ({ kind: "dictation" } & DictationView)
  | { kind: "snippet"; title: string; id: number; keyword: string; preview: string }
  /** `argument` is what was typed after the keyword. */
  | { kind: "quicklink"; title: string; id: number; keyword: string; url: string; argument: string };

export function route(input: string) {
  const text = input.trim();
  const prefix = text[0];
  return {
    kind: prefix === "#" ? "file" as const : "app" as const,
    query: prefix === "#" || prefix === "/" ? text.slice(1).trim() : text,
    explicit: prefix === "#" || prefix === "/",
  };
}

const commands: Entry[] = [
  { kind: "command", title: "Accio Notes", action: "notes" },
  { kind: "command", title: "Accio Code", action: "code" },
  { kind: "command", title: "Accio Settings", action: "settings" },
  { kind: "command", title: "Kill Process", action: "kill_process" },
  { kind: "command", title: "Clipboard History", action: "clipboard" },
  { kind: "command", title: "Snippets", action: "snippets" },
  { kind: "command", title: "Dictation History", action: "dictations" },
  { kind: "command", title: "Paste Last Dictation", action: "paste_dictation" },
];

export function commandEntries(query: string): Entry[] {
  const text = query.toLowerCase();
  return commands.filter(({ title }) => title.toLowerCase().includes(text));
}

/** Marks where a quicklink's address takes the text typed after its keyword. */
export const QUERY = "{query}";

function snippetEntry({ id, name, keyword, preview }: SnippetView): Entry {
  return { kind: "snippet", title: name, id, keyword, preview };
}

/** Snippets for the Snippets list: everything, narrowed by name, keyword or text. */
export function snippetEntries(query: string, snippets: SnippetView[]): Entry[] {
  const text = query.trim().toLowerCase();
  return snippets
    .filter(({ name, keyword, preview }) => !text || name.toLowerCase().includes(text)
      || keyword.toLowerCase().includes(text) || preview.toLowerCase().includes(text))
    .map(snippetEntry);
}

export interface Library { snippets: SnippetView[]; quicklinks: Quicklink[]; window_actions?: WindowAction[] }

/**
 * What the launcher can answer without asking the desktop: commands, quicklinks and
 * snippets. `exact` entries are what the query names outright, such as a command's full
 * title or a quicklink keyword; they rank above applications. `others` rank below.
 */
export function localEntries(query: string, { snippets, quicklinks, window_actions = [] }: Library) {
  const text = query.trim().toLowerCase();
  const exact: Entry[] = [];
  const others: Entry[] = [];
  for (const command of commandEntries(query.trim())) {
    (text && command.title.toLowerCase() === text ? exact : others).push(command);
  }
  if (!text) return { exact, others };
  // Window actions are many, so they show only for a query that names them.
  for (const { id, title } of window_actions) {
    const name = title.toLowerCase();
    if (name.includes(text)) (name === text ? exact : others).push({ kind: "command", title, action: "window", window: id });
  }
  const [, head = "", argument = ""] = /^(\S+)\s*(.*)$/s.exec(query.trim()) ?? [];
  const keyword = head.toLowerCase();
  for (const { id, name, keyword: own, url } of quicklinks) {
    const entry = { kind: "quicklink" as const, title: name, id, keyword: own, url };
    if (own === keyword) exact.push({ ...entry, argument });
    else if (!argument && (own.startsWith(text) || name.toLowerCase().startsWith(text))) others.push({ ...entry, argument: "" });
  }
  for (const snippet of snippets) {
    if (snippet.keyword && snippet.keyword.toLowerCase() === text) exact.push(snippetEntry(snippet));
    else if (text.length > 1 && (snippet.name.toLowerCase().includes(text) || snippet.keyword.toLowerCase().startsWith(text))) {
      others.push(snippetEntry(snippet));
    }
  }
  return { exact, others };
}

/** "now", "5 min", "3 h" or "2 d" since `seconds` (Unix time). */
export function ago(seconds: number, now = Date.now() / 1000) {
  const minutes = Math.max(0, Math.floor((now - seconds) / 60));
  return minutes < 1 ? "now" : minutes < 60 ? `${minutes} min` : minutes < 1440 ? `${Math.floor(minutes / 60)} h` : `${Math.floor(minutes / 1440)} d`;
}

/** Evaluate arithmetic only. No code evaluation or implicit token concatenation. */
export function calculate(input: string): string | undefined {
  if (input.length > 160) return;
  const text = input.trim().replaceAll("×", "*").replaceAll("÷", "/").replaceAll("−", "-");
  const explicit = text.startsWith("=");
  let expressionText = explicit ? text.slice(1) : text;
  if (!explicit && !/[+*/%^-]/.test(expressionText)) return;
  const percent = /^(.+?)%\s+of\s+(.+)$/i.exec(expressionText);
  if (percent) expressionText = `(${percent[1]}) / 100 * (${percent[2]})`;
  const tokens = expressionText.match(/(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?|[()+*/%^-]|[^\s]/gi) ?? [];
  let cursor = 0;

  function take(token: string) {
    if (tokens[cursor] !== token) return false;
    cursor += 1;
    return true;
  }

  function atom(): number {
    if (take("(")) {
      const value = expression();
      return take(")") ? value : NaN;
    }
    const token = tokens[cursor++];
    return token !== undefined && /^\d|^\.\d/.test(token) ? Number(token) : NaN;
  }

  function signed(): number {
    if (take("+")) return signed();
    if (take("-")) return -signed();
    const base = atom();
    return take("^") ? base ** signed() : base;
  }

  function product(): number {
    let value = signed();
    while (cursor < tokens.length) {
      if (take("*")) value *= signed();
      else if (take("/")) value /= signed();
      else if (take("%")) value %= signed();
      else break;
    }
    return value;
  }

  function expression(): number {
    let value = product();
    while (cursor < tokens.length) {
      if (take("+")) value += product();
      else if (take("-")) value -= product();
      else break;
    }
    return value;
  }

  const value = expression();
  if (cursor === tokens.length && Number.isFinite(value)) return String(Number(value.toPrecision(14)));
}
