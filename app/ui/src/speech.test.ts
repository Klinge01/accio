import { expect, it } from "vitest";
import { resemblesPlayback, SpeechChunks } from "./speech";

it("starts a sentence while tokens are still arriving, then flushes the tail once", () => {
  const chunks = new SpeechChunks();
  expect(chunks.push("There's a direct answer.")).toEqual([]);
  expect(chunks.push(" The next part")).toEqual(["There's a direct answer."]);
  expect(chunks.push(" is short. [1]", true)).toEqual(["The next part is short."]);
});

it("skips fences and display math split across tokens", () => {
  const chunks = new SpeechChunks();
  expect(chunks.push("Results\n``")).toEqual(["Results"]);
  expect(chunks.push("`python\nprint('secret')\n```\n$$\nE = mc^2\n$$\n"))
    .toEqual(["See the panel for the code.", "See the panel for the formula."]);
  expect(chunks.push("Read **this** 【2】, and omit `inline_code` and $2x$.", true))
    .toEqual(["Read this , and omit  and ."]);
});

it("suppresses table headers and cells, with a German cue", () => {
  const chunks = new SpeechChunks("de-DE");
  expect(chunks.push("Name | Wert\n")).toEqual([]);
  expect(chunks.push("--- | ---\nA | 2\n\nAlles klar.", true))
    .toEqual(["Die Tabelle findest du im Chatfenster.", "Alles klar."]);
});

it("bounds speech chunks without splitting Unicode characters", () => {
  const chunks = new SpeechChunks();
  const text = "Ä🤝".repeat(450);
  const output = chunks.push(text, true);
  expect(output.join("")).toBe(text);
  expect(output.every((part) => Array.from(part).length <= 420)).toBe(true);
});

it("recognizes echo across multiple spoken phrases", () => {
  const playback = ["The first note.", "The second note."];
  expect(resemblesPlayback("FIRST note the second", playback)).toBe(true);
  expect(resemblesPlayback("What about the third note?", playback)).toBe(false);
});
