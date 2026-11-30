import { listen } from "@tauri-apps/api/event";

void listen<string>("drop://message", ({ payload }) => {
  document.querySelector("#message")!.textContent = payload;
}, { target: "drop-hud" });
