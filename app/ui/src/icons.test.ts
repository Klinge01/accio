// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";

type Icons = typeof import("./icons");
let icons: Icons;

beforeEach(async () => {
  vi.resetModules();
  icons = await import("./icons");
});

function decorated(entry: Parameters<Icons["decorateResult"]>[1]) {
  const row = document.createElement("button");
  row.append(document.createElement("span"));
  icons.decorateResult(row, entry);
  return row;
}

it("addresses Finder icons by an encoded path", () => {
  expect(icons.iconUrl("/Applications/Visual Studio Code.app"))
    .toBe("icon://localhost/?path=%2FApplications%2FVisual%20Studio%20Code.app");
  expect(icons.iconUrl("/tmp/a&b=c#d.txt")).toBe("icon://localhost/?path=%2Ftmp%2Fa%26b%3Dc%23d.txt");
});

it("draws a distinct glyph for each built-in result and a spark for unknown ones", () => {
  const drawn = [
    { kind: "command", action: "notes" }, { kind: "command", action: "code" },
    { kind: "command", action: "settings" }, { kind: "command", action: "kill_process" },
    { kind: "command", action: "clipboard" }, { kind: "command", action: "snippets" },
    { kind: "command", action: "dictations" }, { kind: "dictation" },
    { kind: "command", action: "pick_color" }, { kind: "command", action: "colors" },
    { kind: "repo" }, { kind: "calculator" }, { kind: "process" }, { kind: "quicklink" },
  ].map(icons.entryGlyph);
  expect(new Set(drawn).size).toBe(drawn.length);
  expect(drawn).not.toContain("spark");
  expect(icons.entryGlyph({ kind: "command", action: "added later" })).toBe("spark");
  expect(icons.entryGlyph({ kind: "added later" })).toBe("spark");
});

it("leads an application row with its Finder icon and keeps the path as a tooltip", () => {
  const row = decorated({ kind: "app", path: "/Applications/Goodnotes.app" });
  const image = row.firstElementChild!.querySelector("img")!;
  expect(image.getAttribute("src")).toBe(icons.iconUrl("/Applications/Goodnotes.app"));
  expect(row.dataset.kind).toBe("app");
  expect(row.title).toBe("/Applications/Goodnotes.app");
  expect(row.firstElementChild!.classList.contains("tile")).toBe(false);
});

it("leads a picked colour with the colour itself, and never with text that is not a colour", () => {
  const swatch = decorated({ kind: "color", title: "#FF8800" }).firstElementChild as HTMLElement;
  expect(swatch.matches(".icon.swatch")).toBe(true);
  expect(swatch.style.background).toBe("rgb(255, 136, 0)");
  const odd = decorated({ kind: "color", title: "url(https://example.com/x)" }).firstElementChild as HTMLElement;
  expect(odd.matches(".icon.tile")).toBe(true);
  expect(odd.style.background).toBe("");
});

it("leads a command row with a drawn tile", () => {
  const row = decorated({ kind: "command", action: "notes" });
  expect(row.firstElementChild!.matches(".icon.tile")).toBe(true);
  expect(row.firstElementChild!.querySelector("svg path")).not.toBeNull();
  expect(row.title).toBe("");
});

it("falls back to a drawn tile when an icon cannot load, including on later rows", () => {
  const first = decorated({ kind: "file", path: "/Documents/report.pdf" });
  first.querySelector("img")!.dispatchEvent(new Event("error"));
  expect(first.firstElementChild!.matches(".icon.tile")).toBe(true);
  expect(first.querySelector("img")).toBeNull();
  const again = decorated({ kind: "file", path: "/Documents/report.pdf" });
  expect(again.querySelector("img")).toBeNull();
  expect(again.firstElementChild!.querySelector("svg")).not.toBeNull();
});

it("moves a loaded icon to the newest row instead of loading it again", () => {
  const before = decorated({ kind: "app", path: "/Applications/Goodnotes.app" });
  const image = before.querySelector("img");
  const after = decorated({ kind: "app", path: "/Applications/Goodnotes.app" });
  expect(after.querySelector("img")).toBe(image);
});

it("fills glyph placeholders in static markup and gives every settings section a mark", () => {
  document.body.innerHTML = '<span data-glyph="gear" data-size="14"></span><span data-glyph="nonsense"></span>';
  icons.hydrateGlyphs();
  const [gear, unknown] = document.body.children;
  expect(gear.querySelector("svg")?.getAttribute("width")).toBe("14");
  expect(gear.querySelector("path")?.getAttribute("d")).not.toContain("NaN");
  expect(unknown.childElementCount).toBe(0);
  const sections = ["Model", "Sources", "Profiles", "Launcher", "Snippets", "Quicklinks", "Search", "Shortcut & panel", "Voice", "Privacy", "Data"];
  expect(new Set(sections.map(icons.sectionGlyph)).size).toBe(sections.length);
});

it("leads a clipboard item with the app it was copied in, without a path tooltip", () => {
  const row = decorated({ kind: "clip", app: "/Applications/Notes.app" });
  expect(row.querySelector("img")?.getAttribute("src")).toBe(icons.iconUrl("/Applications/Notes.app"));
  expect(row.title).toBe("");
  expect(decorated({ kind: "clip", app: null }).firstElementChild!.matches(".icon.tile")).toBe(true);
});
