export type SearchKind = "app" | "file";
export interface PathEntry {
  kind: SearchKind;
  title: string;
  path: string;
  preferred?: boolean;
}
export type Entry = PathEntry | { kind: "command"; title: string; action: "notes" | "code" | "settings" }
  | { kind: "repo"; title: string; id: number }
  | { kind: "calculator"; title: string };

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
];

export function commandEntries(query: string): Entry[] {
  const text = query.toLowerCase();
  return commands.filter(({ title }) => title.toLowerCase().includes(text));
}

/** Evaluate arithmetic only. No code evaluation or implicit token concatenation. */
export function calculate(input: string): string | undefined {
  if (input.length > 160 || !/[+*/%^-]/.test(input)) return;
  const tokens = input.match(/\d+(?:\.\d*)?|\.\d+|[()+*/%^-]|[^\s]/g) ?? [];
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
