// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";
import panel from "../index.html?raw";
import { calculate, route } from "./launcher";

const ipc = vi.hoisted(() => ({
  invoke: vi.fn<(command: string, args?: Record<string, unknown>) => Promise<unknown>>(),
  state: { navigation: true, file_search: true, code_scope: null as number | null },
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

beforeEach(() => {
  vi.resetModules();
  ipc.invoke.mockReset();
  ipc.state.navigation = true;
  ipc.state.file_search = true;
  ipc.state.code_scope = null;
  document.body.innerHTML = new DOMParser().parseFromString(panel, "text/html").body.innerHTML;
  Element.prototype.scrollIntoView = vi.fn();
  ipc.invoke.mockImplementation(async (command, args) => {
    if (command === "panel_options") return {
      active: 1, total: 1, reset_minutes: 10, profiles: [],
      repos: [{ id: 42, name: "Web App" }, { id: 43, name: "API" }],
      voice_read_answers: false, voice_locale: "en-US", shortcut: "Alt+Space",
      ...ipc.state,
    };
    if (command === "search_processes" && args?.query === "49") return [
      { name: "sample", identity: { pid: 49, started_s: 10, started_us: 45 } },
    ];
    if (command === "launcher_search" && args?.query === "good") return [
      { kind: "app", title: "Goodfood", path: "/Applications/Goodfood.app" },
      { kind: "app", title: "Goodnotes", path: "/Applications/Goodnotes.app" },
    ];
    if (command === "launcher_search" && args?.kind === "file") return [
      { kind: "file", title: "report.pdf", path: "/Documents/report.pdf" },
    ];
    if (command === "use_code_scope") ipc.state.code_scope = args?.id as number | null;
    return [];
  });
});

function type(value: string) {
  const input = document.querySelector<HTMLInputElement>("#question")!;
  input.value = value;
  input.dispatchEvent(new Event("input"));
  return input;
}

function submit() {
  document.querySelector("form")!.dispatchEvent(new Event("submit", { cancelable: true }));
}

it("opens a keyboard-selected application without invoking retrieval", async () => {
  await import("./main");
  const input = type("/good");
  await vi.waitFor(() => expect(document.querySelector("#launcher-results")?.textContent).toContain("Goodnotes"));
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", cancelable: true }));
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("launcher_open", {
    kind: "app", query: "good", path: "/Applications/Goodnotes.app",
  }));
  expect(ipc.invoke.mock.calls.map(([command]) => command)).not.toContain("prefetch");
});

it("routes # to filenames and handles Return during the debounce", async () => {
  await import("./main");
  type("#report");
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("launcher_open", {
    kind: "file", query: "report", path: "/Documents/report.pdf",
  }));
  expect(ipc.invoke).toHaveBeenCalledWith("launcher_search", { kind: "file", query: "report" });
});

it("keeps optional system searches gated while leaving Accio Notes available", async () => {
  ipc.state.navigation = false;
  ipc.state.file_search = false;
  await import("./main");
  type("#report");
  expect(document.querySelector("#launcher-status")?.textContent).toContain("Enable file search");
  type("Accio Notes");
  submit();
  await vi.waitFor(() => expect(document.querySelector<HTMLElement>("#conversation")?.hidden).toBe(false));
  expect(ipc.invoke.mock.calls.map(([command]) => command)).not.toContain("launcher_search");
});

it("routes @code through the repository picker and submits the pending question in that scope", async () => {
  await import("./main");
  type("@code Where are sessions stored?");
  submit();
  await vi.waitFor(() => expect(document.querySelector("#launcher-results")?.textContent).toContain("Web App"));
  type("API");
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("ask", expect.objectContaining({
    query: "Where are sessions stored?",
  })));
  expect(ipc.invoke).toHaveBeenCalledWith("use_code_scope", { id: 43 });
});

it("parses launcher prefixes and calculates without evaluating arbitrary text", () => {
  expect(route("  # quarter report  ")).toEqual({ kind: "file", query: "quarter report", explicit: true });
  expect(route("/Good")).toEqual({ kind: "app", query: "Good", explicit: true });
  expect(calculate("(12 + 8) / 4")).toBe("5");
  expect(calculate("2^3^2")).toBe("512");
  expect(calculate("-2^2")).toBe("-4");
  expect(calculate("1 / 0")).toBeUndefined();
  expect(calculate("1 2 + 3")).toBeUndefined();
  expect(calculate("alert(1+2)")).toBeUndefined();
});


it("copies command-bar calculations without starting launcher search", async () => {
  await import("./main");
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("launcher_search", { kind: "app", query: "" }));
  ipc.invoke.mockClear();
  type("15% of 60");
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("copy_calculation", { value: "9" }));
  expect(ipc.invoke.mock.calls.map(([command]) => command)).not.toContain("launcher_search");
  expect(calculate("= 1e3 ÷ 2")).toBe("500");
  expect(calculate("6 × (2 − 1)")).toBe("6");
});

it("finds a process by PID and requires a separate confirmation", async () => {
  await import("./main");
  type("Kill Process");
  submit();
  await vi.waitFor(() => expect(document.querySelector<HTMLInputElement>("#question")?.placeholder).toContain("PID"));
  type("49");
  await vi.waitFor(() => expect(document.querySelector("#launcher-results")?.textContent).toContain("PID 49"));
  submit();
  await vi.waitFor(() => expect(document.querySelector("#launcher-status")?.textContent).toContain("Force quit sample"));
  expect(ipc.invoke.mock.calls.map(([command]) => command)).not.toContain("kill_process");
  const input = document.querySelector<HTMLInputElement>("#question")!;
  const heldReturn = new KeyboardEvent("keydown", { key: "Enter", repeat: true, cancelable: true });
  expect(input.dispatchEvent(heldReturn)).toBe(false);
  submit();
  await vi.waitFor(() => expect(ipc.invoke).toHaveBeenCalledWith("kill_process", {
    identity: { pid: 49, started_s: 10, started_us: 45 },
  }));
});


it("does not treat queued submissions as confirmation before process results appear", async () => {
  await import("./main");
  type("Kill Process");
  submit();
  await vi.waitFor(() => expect(document.querySelector<HTMLInputElement>("#question")?.placeholder).toContain("PID"));
  type("49");
  submit();
  submit();
  await vi.waitFor(() => expect(document.querySelector("#launcher-status")?.textContent).toContain("Force quit sample"));
  expect(ipc.invoke.mock.calls.map(([command]) => command)).not.toContain("kill_process");
});

it("marks the process awaiting confirmation and clears the mark on Escape", async () => {
  await import("./main");
  type("Kill Process");
  submit();
  await vi.waitFor(() => expect(document.querySelector<HTMLInputElement>("#question")?.placeholder).toContain("PID"));
  type("49");
  await vi.waitFor(() => expect(document.querySelector("#launcher-results")?.textContent).toContain("PID 49"));
  const row = document.querySelector<HTMLElement>(".launcher-result")!;
  expect(row.dataset.kind).toBe("process");
  expect(row.querySelector(".icon.tile svg")).not.toBeNull();
  expect(row.hasAttribute("data-confirm")).toBe(false);
  submit();
  await vi.waitFor(() => expect(row.hasAttribute("data-confirm")).toBe(true));
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true }));
  expect(row.hasAttribute("data-confirm")).toBe(false);
  expect(ipc.invoke.mock.calls.map(([command]) => command)).not.toContain("kill_process");
});
