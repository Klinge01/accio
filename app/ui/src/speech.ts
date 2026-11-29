import MarkdownIt from "markdown-it";

const inline = new MarkdownIt().disable(["html_block", "html_inline"]);

function plainText(markdown: string) {
  const cleaned = markdown
    .replace(/^\s*\((?:not in notes|not found in [^)]*)\)\s*/i, "")
    .replace(/\$\$[\s\S]*?\$\$|\$[^$\n]+\$/g, "")
    .replace(/\[\d+\](?!\()|【\d+】/g, "")
    .replace(/^\s*(?:#{1,6}\s+|>\s*|[-+*]\s+|\d+[.)]\s+)/, "");
  return inline.parseInline(cleaned, {})[0]?.children?.map((part) => {
    if (part.type === "code_inline" || part.type === "image") return "";
    return part.content;
  }).join("").replace(/https?:\/\/\S+/g, "").replace(/[*_~]+$/g, "").trim() ?? "";
}

/** Keep only the unspoken tail. Long clauses can start playing before the newline or answer end. */
export class SpeechChunks {
  private pending = "";
  private block: { fence: string; length: number } | "formula" | undefined;
  private startedLine = false;
  private skipTable = false;
  private tableHeader = "";

  constructor(private locale = "en-US") {}

  push(fragment: string, final = false): string[] {
    const spoken: string[] = [];
    this.pending += fragment;
    let newline: number;
    while ((newline = this.pending.indexOf("\n")) !== -1) {
      this.line(this.pending.slice(0, newline), spoken);
      this.pending = this.pending.slice(newline + 1);
      this.startedLine = false;
    }
    if (final) {
      this.line(this.pending, spoken);
      this.pending = "";
      if (this.tableHeader) this.add(this.tableHeader, spoken);
      this.tableHeader = "";
    } else if (this.canFlushTail()) {
      // Keep terminal punctuation until the next token so split citations, abbreviations,
      // and decimals can be interpreted with a little lookahead.
      const sentence = /[!?。！？](?=\s)|\.(?=\s+\p{Lu})/gu;
      let end = 0;
      for (const match of this.pending.matchAll(sentence)) {
        const prefix = this.pending.slice(end, match.index + 1);
        if (prefix.length < 10 || /\b(?:e\.g|i\.e|Dr|Mr|Ms|Prof|z\.\s?B|bzw|usw|bspw)\.$/i.test(prefix)) continue;
        if (!this.canSplit(prefix)) continue;
        this.add(prefix, spoken);
        end = match.index + 1;
      }
      this.consume(end);
      if (this.pending.length >= 175 && this.canFlushTail()) {
        const split = this.pending.slice(0, 175).search(/[,;:]\s+(?=[^,;:]*$)/);
        const boundary = split > 65 ? split + 1 : this.pending.lastIndexOf(" ", 155);
        if (boundary > 65 && this.canSplit(this.pending.slice(0, boundary))) {
          this.add(this.pending.slice(0, boundary), spoken);
          this.consume(boundary);
        }
      }
    }
    return spoken;
  }

  private consume(count: number) {
    if (!count) return;
    this.pending = this.pending.slice(count);
    this.startedLine = true;
  }

  private canSplit(prefix: string) {
    const parity = (character: string) => prefix.split(character).length % 2 === 1;
    return parity("`") && parity("$") && parity("[") === parity("]") && parity("(") === parity(")");
  }

  private canFlushTail() {
    return !this.block && !this.skipTable && !this.tableHeader && !this.pending.includes("|") && (this.startedLine || !/^\s*(?:[|`~$]|\\\[)/.test(this.pending));
  }

  private add(line: string, spoken: string[]) {
    const text = plainText(line);
    if (!/[\p{L}\p{N}]/u.test(text)) return;
    const letters = Array.from(text);
    for (let offset = 0; offset < letters.length;) {
      let end = Math.min(offset + 420, letters.length);
      if (end < letters.length) {
        const space = letters.lastIndexOf(" ", end);
        if (space > offset) end = space + 1;
      }
      spoken.push(letters.slice(offset, end).join("").trim());
      offset = end;
    }
  }

  private line(line: string, spoken: string[]) {
    const german = this.locale.startsWith("de");
    const tableDelimiter = /^\s*\|?\s*:?-{3,}:?\s*\|(?:\s*:?-{3,}:?\s*\|?)+\s*$/.test(line);
    if (this.tableHeader) {
      if (!tableDelimiter) this.add(this.tableHeader, spoken);
      this.tableHeader = "";
    }
    const fence = this.startedLine ? null : /^\s{0,3}(`{3,}|~{3,})(.*)$/.exec(line);
    if (typeof this.block === "object") {
      if (fence && fence[1][0] === this.block.fence && fence[1].length >= this.block.length && !fence[2].trim()) {
        this.block = undefined;
      }
      return;
    }
    if (this.block === "formula") {
      if (/\$\$|\\\]/.test(line)) this.block = undefined;
      return;
    }
    if (fence) {
      this.block = { fence: fence[1][0], length: fence[1].length };
      spoken.push(german ? "Den Code findest du im Chatfenster." : "See the panel for the code.");
      return;
    }
    if (!this.startedLine && /^\s*(?:\$\$|\\\[)/.test(line)) {
      if (!/(?:\$\$|\\\])/.test(line.trim().slice(2))) this.block = "formula";
      spoken.push(german ? "Die Formel findest du im Chatfenster." : "See the panel for the formula.");
      return;
    }
    const tableLine = !this.startedLine && /^\s*\|/.test(line);
    if (tableLine || tableDelimiter) {
      if (!this.skipTable) spoken.push(german ? "Die Tabelle findest du im Chatfenster." : "See the panel for the table.");
      this.skipTable = true;
      return;
    }
    if (this.skipTable && line.includes("|")) return;
    this.skipTable = false;
    if (!this.startedLine && line.includes("|")) {
      this.tableHeader = line;
      return;
    }
    this.add(line, spoken);
  }
}

/** Speech recognition can hear the Mac's speaker on devices without effective echo reduction. */
export function resemblesPlayback(transcript: string, playback: string[]): boolean {
  const words = normalize(transcript);
  if (!words) return true;
  return [...playback, playback.join(" ")].some((line) => {
    const spoken = normalize(line);
    return (` ${spoken} `).includes(` ${words} `);
  });
}

function normalize(text: string) {
  return text.toLocaleLowerCase().replace(/[^\p{L}\p{N}]+/gu, " ").trim();
}
