import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { resemblesPlayback, SpeechChunks } from "./speech";

interface CaptureEvent {
  id: number;
  kind: "starting" | "finalizing" | "listening" | "partial" | "final" | "cancelled" | "error";
  mode: "shortcut" | "dictation" | "conversation" | null;
  text: string;
}

interface VoiceActions {
  input: HTMLInputElement;
  prefetch: () => void;
  start?: () => void;
  interrupt: () => void;
  submit: (text: string) => void;
  error: (text: string) => void;
  readAnswers: () => boolean;
  locale: () => string;
}

export function mountVoice(actions: VoiceActions) {
  const mic = document.querySelector<HTMLButtonElement>("#microphone")!;
  const conversation = document.querySelector<HTMLButtonElement>("#voice-conversation")!;
  const stop = document.querySelector<HTMLButtonElement>("#stop-speech")!;
  const status = document.querySelector<HTMLElement>("#voice-status")!;
  let capture: { id: number; mode: NonNullable<CaptureEvent["mode"]>; interrupted: boolean; echoed: string[] } | undefined;
  let lastCapture = 0;
  let enabled = false;
  let requesting = false;
  let rearm: ReturnType<typeof setTimeout> | undefined;
  let speaker: { id: number; chunks: SpeechChunks; locale: string; queue: Promise<unknown> } | undefined;
  let recent: { text: string; until: number }[] = [];
  let draft = "";
  let voiceDraft = "";

  function update(message = "") {
    mic.setAttribute("aria-pressed", String(Boolean(capture && capture.mode !== "conversation")));
    mic.title = capture && capture.mode !== "conversation" ? "Send voice question" : "Dictate a question";
    mic.setAttribute("aria-label", mic.title);
    conversation.setAttribute("aria-pressed", String(enabled));
    status.textContent = message;
  }

  function stopSpeaking() {
    const id = speaker?.id;
    speaker = undefined;
    recent = recent.map((line) => ({ ...line, until: Math.min(line.until, performance.now() + 350) }));
    stop.hidden = true;
    if (id !== undefined) void invoke("voice_stop_playback", { id }).catch(console.error);
  }

  function restoreDraft() {
    if (voiceDraft && actions.input.value === voiceDraft) actions.input.value = draft;
    voiceDraft = "";
  }

  function forgetCapture() {
    clearTimeout(rearm);
    enabled = false;
    requesting = false;
    capture = undefined;
    restoreDraft();
    update();
  }

  function cancel() {
    forgetCapture();
    stopSpeaking();
    void invoke("voice_cancel").catch(console.error);
  }

  async function start(handsFree: boolean) {
    if (requesting || capture) return;
    requesting = true;
    actions.error("");
    update("Starting microphone…");
    try {
      await invoke("voice_start", { conversation: handsFree });
    } catch (error) {
      forgetCapture();
      actions.error(String(error));
    }
  }

  function echo(text: string) {
    const time = performance.now();
    recent = recent.filter(({ until }) => until > time);
    return enabled && recent.length > 0 && resemblesPlayback(text, recent.map(({ text }) => text));
  }

  function onCapture({ id, kind, mode, text }: CaptureEvent) {
    if (kind === "starting" && id > lastCapture && mode) {
      lastCapture = id;
      requesting = false;
      restoreDraft();
      draft = actions.input.value;
      enabled = mode === "conversation";
      capture = { id, mode, interrupted: false, echoed: [] };
      if (!enabled) {
        stopSpeaking();
        actions.interrupt();
      }
      actions.start?.();
      actions.error("");
      update("Starting microphone…");
      return;
    }
    if (capture?.id !== id) return;
    if (kind === "finalizing") { update(text); return; }
    if (kind === "listening") {
      update(enabled ? "Conversation on · listening" : "Listening…");
      return;
    }
    if (kind === "partial") {
      if (echo(text)) {
        capture.echoed = [...capture.echoed, text].slice(-8);
        return;
      }
      if (enabled && !capture.interrupted && text.trim().split(/\s+/).length > 1) {
        capture.interrupted = true;
        stopSpeaking();
        actions.interrupt();
      }
      voiceDraft = text;
      actions.input.value = text;
      actions.prefetch();
      return;
    }

    const heardEcho = capture.echoed;
    capture = undefined;
    requesting = false;
    if (kind === "error") {
      forgetCapture();
      actions.error(text);
    } else if (kind === "cancelled") {
      forgetCapture();
      if (text) update(text);
    } else {
      restoreDraft();
      if (text.trim() && !echo(text) && !resemblesPlayback(text, heardEcho)) actions.submit(text.trim());
      update(enabled ? "Conversation on" : text.trim() ? "" : "No speech heard");
      if (enabled) rearm = setTimeout(() => {
        if (enabled) void start(true);
      }, text.trim() ? 0 : 180);
    }
  }

  mic.addEventListener("click", () => {
    if (enabled) {
      cancel();
      return;
    }
    if (capture) {
      update("Finishing dictation…");
      void invoke("voice_finish", { id: capture.id }).catch((error: unknown) => actions.error(String(error)));
    } else {
      void start(false);
    }
  });
  conversation.addEventListener("click", () => {
    if (enabled || capture) {
      cancel();
    } else {
      enabled = true;
      void start(true);
    }
  });
  stop.addEventListener("click", stopSpeaking);
  const subscriptions = [
    listen<CaptureEvent>("voice://capture", ({ payload }) => onCapture(payload), { target: "panel" }),
    listen<[number, string]>("voice://playback-start", ({ payload: [id, text] }) => {
      if (speaker?.id !== id) return;
      const time = performance.now();
      recent.push({ text, until: time + Math.max(1500, text.split(/\s+/).length * 550 + 700) });
      recent = recent.filter(({ until }) => until > time).slice(-12);
      stop.hidden = false;
    }, { target: "panel" }),
    listen<number>("voice://playback-idle", ({ payload }) => {
      if (speaker?.id !== payload) return;
      stop.hidden = true;
      recent = recent.map((line) => ({ ...line, until: Math.min(line.until, performance.now() + 550) }));
    }, { target: "panel" }),
    listen("voice://dismissed", () => {
      forgetCapture();
      speaker = undefined;
      recent = [];
      stop.hidden = true;
    }, { target: "panel" }),
  ];

  return {
    subscriptions,
    cancel,
    stopSpeaking,
    active: () => Boolean(capture || enabled || requesting || !stop.hidden),
    beginAnswer(id: number, spoken: boolean) {
      stopSpeaking();
      if (spoken && actions.readAnswers()) {
        const locale = actions.locale();
        speaker = { id, locale, chunks: new SpeechChunks(locale), queue: Promise.resolve() };
      }
    },
    setAnswerLocale(id: number, locale: string | null) {
      if (speaker?.id !== id || !locale || speaker.locale === locale) return;
      speaker.locale = locale;
      speaker.chunks = new SpeechChunks(locale);
    },
    speak(id: number, fragment: string, done = false) {
      if (speaker?.id !== id) return;
      const output = speaker;
      for (const text of output.chunks.push(fragment, done)) {
        output.queue = output.queue.then(() => {
          if (speaker === output) {
            stop.hidden = false;
            return invoke("voice_speak", { id, text, answerLocale: output.locale });
          }
        }).catch((error: unknown) => actions.error(String(error)));
      }
    },
  };
}
