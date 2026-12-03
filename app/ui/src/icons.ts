/** Accio's own glyph set, drawn on a 24-point grid with one stroke weight. */

/** A gear with six teeth around (12, 12). */
function gear() {
  const point = (radius: number, degrees: number) => {
    const angle = (degrees * Math.PI) / 180;
    return `${(12 + radius * Math.sin(angle)).toFixed(2)} ${(12 - radius * Math.cos(angle)).toFixed(2)}`;
  };
  let path = "";
  for (let tooth = 0; tooth < 6; tooth += 1) {
    const at = tooth * 60;
    path += `${tooth ? "L" : "M"}${point(6.7, at - 19)}L${point(9.2, at - 11)}L${point(9.2, at + 11)}`
      + `L${point(6.7, at + 19)}A6.7 6.7 0 0 1 ${point(6.7, at + 41)}`;
  }
  return `<path d="${path}Z"/><circle cx="12" cy="12" r="2.7"/>`;
}

const glyphs = {
  search: '<circle cx="11" cy="11" r="6.5"/><path d="m16 16 4.5 4.5"/>',
  spark: '<path d="M12 3.5c.6 4.6 3.4 7.4 8.5 8.5-5.1 1.1-7.9 3.9-8.5 8.5-.6-4.6-3.4-7.4-8.5-8.5 5.1-1.1 7.9-3.9 8.5-8.5Z"/>',
  notes: '<path d="M7 3.5h7.5L19 8v11.5a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1v-15a1 1 0 0 1 1-1Z"/><path d="M14.5 3.5V8H19M9 12.5h6M9 16h4"/>',
  code: '<path d="m8 7.5-5 4.5 5 4.5M16 7.5l5 4.5-5 4.5M13.5 5l-3 14"/>',
  gear: gear(),
  calculator: '<rect x="5.5" y="3.5" width="13" height="17" rx="2.5"/><path d="M8.5 7.5h7"/>'
    + '<path d="M8.75 12h.01M12 12h.01M15.25 12h.01M8.75 16h.01M12 16h.01M15.25 16h.01" stroke-width="2"/>',
  branch: '<circle cx="7" cy="6" r="2.2"/><circle cx="7" cy="18" r="2.2"/><circle cx="17" cy="8" r="2.2"/>'
    + '<path d="M7 8.2v7.6M17 10.2c0 3-3.5 3.6-10 3.8"/>',
  stop: '<circle cx="12" cy="12" r="8.5"/><path d="m9 9 6 6M15 9l-6 6"/>',
  pulse: '<path d="M3 12h4l2.5-6 4 12 2.5-6h5"/>',
  app: '<rect x="4.5" y="4.5" width="6" height="6" rx="1.8"/><rect x="13.5" y="4.5" width="6" height="6" rx="1.8"/>'
    + '<rect x="4.5" y="13.5" width="6" height="6" rx="1.8"/><rect x="13.5" y="13.5" width="6" height="6" rx="1.8"/>',
  file: '<path d="M7 3.5h7.5L19 8v11.5a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1v-15a1 1 0 0 1 1-1Z"/><path d="M14.5 3.5V8H19"/>',
  folder: '<path d="M3.5 7A1.5 1.5 0 0 1 5 5.5h4l2 2.5h8a1.5 1.5 0 0 1 1.5 1.5v8A1.5 1.5 0 0 1 19 19H5a1.5 1.5 0 0 1-1.5-1.5Z"/>',
  layers: '<path d="M12 3.5 20.5 8 12 12.5 3.5 8Z"/><path d="M3.5 12 12 16.5 20.5 12M3.5 16 12 20.5 20.5 16"/>',
  bar: '<rect x="3" y="7.5" width="18" height="9" rx="4.5"/><path d="M7.5 12h.01" stroke-width="2"/><path d="M11 12h6"/>',
  sliders: '<path d="M4 7h9M17 7h3M4 12h3M11 12h9M4 17h11M19 17h1"/><circle cx="15" cy="7" r="2"/>'
    + '<circle cx="9" cy="12" r="2"/><circle cx="17" cy="17" r="2"/>',
  keyboard: '<rect x="2.5" y="6" width="19" height="12" rx="2.5"/>'
    + '<path d="M6.5 10h.01M10.2 10h.01M13.8 10h.01M17.5 10h.01" stroke-width="2"/><path d="M8 14.2h8"/>',
  wave: '<path d="M4 10.5v3M8 7.5v9M12 4.5v15M16 7.5v9M20 10.5v3"/>',
  shield: '<path d="M12 3.5 5 6v5.5c0 4.3 2.9 7.6 7 9 4.1-1.4 7-4.7 7-9V6Z"/>',
  database: '<ellipse cx="12" cy="6.5" rx="7" ry="3"/>'
    + '<path d="M5 6.5v11c0 1.7 3.1 3 7 3s7-1.3 7-3v-11M5 12c0 1.7 3.1 3 7 3s7-1.3 7-3"/>',
  back: '<path d="M10.5 6.5 5 12l5.5 5.5M5.5 12H19"/>',
  clipboard: '<path d="M9 5H7.5A1.5 1.5 0 0 0 6 6.5v12A1.5 1.5 0 0 0 7.5 20h9a1.5 1.5 0 0 0 1.5-1.5v-12A1.5 1.5 0 0 0 16.5 5H15"/>'
    + '<rect x="9" y="3.2" width="6" height="3.6" rx="1.2"/><path d="M9.5 11.5h5M9.5 15h3"/>',
  text: '<path d="M4.5 7h8M4.5 12h5.5M4.5 17h7.5"/><path d="M17.5 5.5v13M15.5 5.5h4M15.5 18.5h4"/>',
  link: '<path d="M10.5 13.5a3.6 3.6 0 0 0 5.1 0l3-3a3.6 3.6 0 0 0-5.1-5.1l-1.2 1.2"/>'
    + '<path d="M13.5 10.5a3.6 3.6 0 0 0-5.1 0l-3 3a3.6 3.6 0 0 0 5.1 5.1l1.2-1.2"/>',
  pin: '<path d="M9 4.5h6l-1 5 3 3.5H7l3-3.5Z"/><path d="M12 13v6.5"/>',
  trash: '<path d="M5 7h14M10 7V5a1 1 0 0 1 1-1h2a1 1 0 0 1 1 1v2M7 7l.8 11.5a1.5 1.5 0 0 0 1.5 1.5h5.4a1.5 1.5 0 0 0 1.5-1.5L17 7'
    + 'M10.5 11v5M13.5 11v5"/>',
  copy: '<rect x="8.5" y="8.5" width="11" height="11" rx="2.2"/>'
    + '<path d="M15.5 8.5V6.7a2.2 2.2 0 0 0-2.2-2.2H6.7a2.2 2.2 0 0 0-2.2 2.2v6.6a2.2 2.2 0 0 0 2.2 2.2h1.8"/>',
  power: '<path d="M12 4v7"/><path d="M7.2 7.2a7 7 0 1 0 9.6 0"/>',
  mic: '<rect x="9" y="3" width="6" height="11.5" rx="3"/><path d="M5.5 11v1a6.5 6.5 0 0 0 13 0v-1M12 18.5v2.5M9 21h6"/>',
  window: '<rect x="3.5" y="5" width="17" height="14" rx="2.5"/><path d="M12 5v14M12 12h8.5"/>',
  dropper: '<path d="m13.5 7.5 3 3M11 10l-6 6-1 4 4-1 6-6M12.5 6.5l2-2a2.1 2.1 0 0 1 3 0l2 2a2.1 2.1 0 0 1 0 3l-2 2Z"/>',
  swatches: '<rect x="4" y="4" width="7" height="7" rx="2"/><rect x="13" y="4" width="7" height="7" rx="2"/><rect x="4" y="13" width="7" height="7" rx="2"/><circle cx="16.5" cy="16.5" r="3.5"/>',
  open: '<path d="M9 5H6.5A1.5 1.5 0 0 0 5 6.5v11A1.5 1.5 0 0 0 6.5 19h11a1.5 1.5 0 0 0 1.5-1.5V15M13 5h6v6M19 5l-8 8"/>',
} as const;

export type Glyph = keyof typeof glyphs;

export function glyph(name: Glyph, size = 18) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  for (const [attribute, value] of Object.entries({
    viewBox: "0 0 24 24", width: size, height: size, fill: "none", stroke: "currentColor",
    "stroke-width": 1.6, "stroke-linecap": "round", "stroke-linejoin": "round", "aria-hidden": "true",
  })) svg.setAttribute(attribute, String(value));
  svg.innerHTML = glyphs[name];
  return svg;
}

/** A glyph on a graphite tile, the mark for things that have no Finder icon. */
export function tile(name: Glyph, size = 18) {
  const frame = document.createElement("span");
  frame.className = "icon tile";
  frame.append(glyph(name, size));
  return frame;
}

/** Fills `<span data-glyph="name">` placeholders in static markup. */
export function hydrateGlyphs(root: ParentNode = document) {
  for (const slot of root.querySelectorAll<HTMLElement>("[data-glyph]")) {
    const name = slot.dataset.glyph ?? "";
    if (name in glyphs) slot.replaceChildren(glyph(name as Glyph, Number(slot.dataset.size) || 18));
  }
}

export interface IconEntry {
  kind: string;
  path?: string;
  action?: string;
  /** The application a clipboard item was copied in. */
  app?: string | null;
  /** For a colour, the colour itself, such as "#FF8800". */
  title?: string;
}

const commandGlyphs: Record<string, Glyph> = {
  notes: "notes", code: "code", settings: "gear", kill_process: "stop", clipboard: "clipboard", snippets: "text",
  dictations: "wave", paste_dictation: "mic", window: "window", pick_color: "dropper", colors: "swatches",
};
const kindGlyphs: Record<string, Glyph> = {
  app: "app", file: "file", repo: "branch", calculator: "calculator", process: "pulse",
  clip: "clipboard", snippet: "text", quicklink: "link", dictation: "mic",
};

/** The drawn glyph for a result. Unknown kinds and commands get the Accio spark. */
export function entryGlyph(entry: IconEntry): Glyph {
  return (entry.kind === "command" ? commandGlyphs[entry.action ?? ""] : kindGlyphs[entry.kind]) ?? "spark";
}

const sectionGlyphs: Record<string, Glyph> = {
  Model: "spark", Sources: "folder", Profiles: "layers", Launcher: "bar", Search: "sliders",
  "Shortcut & panel": "keyboard", Voice: "wave", Privacy: "shield", Data: "database",
  Snippets: "text", Quicklinks: "link", Windows: "window",
};

export function sectionGlyph(section: string): Glyph {
  return sectionGlyphs[section] ?? "gear";
}

/** The desktop serves the Finder icon of an app or file from this address. */
export function iconUrl(path: string) {
  return `icon://localhost/?path=${encodeURIComponent(path)}`;
}

/** Loaded icons stay attached to their element, so retyping a query never flashes blank rows. */
const images = new Map<string, HTMLImageElement>();

/** The Finder icon of an app or file, or a drawn tile if it cannot load. */
export function pathIcon(path: string, fallback: Glyph) {
  const frame = document.createElement("span");
  frame.className = "icon";
  let image = images.get(path);
  if (!image) {
    if (images.size >= 256) images.clear();
    image = document.createElement("img");
    image.alt = "";
    image.draggable = false;
    image.decoding = "async";
    image.src = iconUrl(path);
    images.set(path, image);
  }
  const drawn = () => {
    frame.classList.add("tile");
    frame.replaceChildren(glyph(fallback));
  };
  if (image.dataset.failed) drawn();
  else {
    // A reused image reports to the row that currently shows it.
    image.onerror = () => {
      image.dataset.failed = "true";
      drawn();
    };
    frame.append(image);
  }
  return frame;
}

/** Leads a launcher row with its icon: the real one for apps and files, a drawn one otherwise. */
export function decorateResult(row: HTMLElement, entry: IconEntry) {
  row.dataset.kind = entry.kind;
  if (entry.kind === "color" && /^#[0-9a-f]{6}$/i.test(entry.title ?? "")) {
    const swatch = document.createElement("span");
    swatch.className = "icon swatch";
    swatch.style.background = entry.title!;
    row.prepend(swatch);
    return;
  }
  if (entry.path) row.title = entry.path;
  const source = entry.path ?? entry.app;
  row.prepend(source ? pathIcon(source, entryGlyph(entry)) : tile(entryGlyph(entry)));
}
