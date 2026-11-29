// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { mountVoice } from "./voice";

const ipc = vi.hoisted(() => ({
  events: new Map<string, (event: { payload: unknown }) => void>(),
  invoke: vi.fn(async (_command: string, _args?: Record<string, unknown>) => {}),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, callback: (event: { payload: unknown }) => void, options: { target: string }) => {
    if (options.target !== "panel") throw new Error("Voice events must target the panel.");
    ipc.events.set(name, callback);
    return () => ipc.events.delete(name);
  },
}));

function emit(name: string, payload?: unknown) { ipc.events.get(name)?.({ payload }); }
function capture(id: number, kind: string, text = "", mode: string | null = null) {
  emit("voice://capture", { id, kind, text, mode });
}

function panel() {
  document.body.innerHTML = `
    <button id="microphone"></button><button id="voice-conversation"></button>
    <button id="stop-speech" hidden></button><span id="voice-status"></span><input>
  `;
  const actions = {
    input: document.querySelector("input")!, prefetch: vi.fn(), interrupt: vi.fn(),
    submit: vi.fn(), error: vi.fn(), readAnswers: () => true, locale: () => "en-US",
  };
  return { actions, voice: mountVoice(actions) };
}

beforeEach(() => {
  ipc.invoke.mockClear();
  ipc.events.clear();
});
afterEach(() => vi.useRealTimers());

it("prefetches partials and submits a dictated final once", () => {
  const { actions } = panel();
  capture(1, "starting", "", "shortcut");
  capture(1, "listening");
  capture(1, "partial", "Find the report");
  expect(actions.input.value).toBe("Find the report");
  expect(actions.prefetch).toHaveBeenCalledOnce();
  capture(1, "final", "Find the report.");
  capture(1, "final", "Find the report.");
  expect(actions.submit.mock.calls).toEqual([["Find the report."]]);
});

it("rearms hands-free capture, ignores playback echo, and interrupts for a new question", async () => {
  vi.useFakeTimers();
  const { actions, voice } = panel();
  capture(1, "starting", "", "conversation");
  capture(1, "final", "What did the report say?");
  await vi.runOnlyPendingTimersAsync();
  expect(ipc.invoke).toHaveBeenCalledWith("voice_start", { conversation: true });

  capture(2, "starting", "", "conversation");
  voice.beginAnswer(20, true);
  voice.speak(20, "The report lists three findings. ", true);
  await Promise.resolve();
  expect(ipc.invoke).toHaveBeenCalledWith("voice_speak", { id: 20, text: "The report lists three findings.", answerLocale: "en-US" });
  emit("voice://playback-start", [20, "The report lists three findings."]);
  capture(2, "partial", "The report lists three findings");
  expect(actions.interrupt).not.toHaveBeenCalled();
  capture(2, "partial", "What are they?");
  expect(actions.interrupt).toHaveBeenCalledOnce();
  expect(ipc.invoke).toHaveBeenCalledWith("voice_stop_playback", { id: 20 });
});

it("drops pending recognition on panel dismiss and ignores its late final", async () => {
  vi.useFakeTimers();
  const { actions } = panel();
  actions.input.value = "Unfinished typed draft";
  capture(1, "starting", "", "conversation");
  capture(1, "partial", "Voice draft");
  emit("voice://dismissed");
  capture(1, "final", "Voice draft.");
  await vi.runOnlyPendingTimersAsync();
  expect(actions.input.value).toBe("Unfinished typed draft");
  expect(actions.submit).not.toHaveBeenCalled();
  expect(ipc.invoke).not.toHaveBeenCalledWith("voice_start", expect.anything());
});

it("uses the current answer language for playback and ignores stale language events", async () => {
  const { voice } = panel();
  voice.beginAnswer(21, true);
  voice.setAnswerLocale(21, "de-DE");
  voice.setAnswerLocale(20, "en-US");
  voice.speak(21, "Die Migration ist abgeschlossen.", true);
  await Promise.resolve();
  expect(ipc.invoke).toHaveBeenCalledWith("voice_speak", {
    id: 21, text: "Die Migration ist abgeschlossen.", answerLocale: "de-DE",
  });

  voice.beginAnswer(22, true);
  voice.setAnswerLocale(22, "en-US");
  voice.speak(22, "The migration is complete.", true);
  await Promise.resolve();
  expect(ipc.invoke).toHaveBeenCalledWith("voice_speak", {
    id: 22, text: "The migration is complete.", answerLocale: "en-US",
  });
});
