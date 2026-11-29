# Voice chat implementation plan

1. Add a macOS Objective-C bridge for Speech and AVFoundation, first-use authorization, on-device recognition, partial/final callbacks, speech endpointing, and local synthesis. Add the macOS privacy descriptions and audio entitlement.
2. Connect the Tauri panel and global shortcut to the native bridge. Keep session IDs on callbacks, stop capture on panel dismissal, and wire voice settings into the existing preferences store.
3. Route voice turns through existing prefetch and ask commands. Add accessible panel controls, conversation rearming, interruption, and streaming Markdown-to-speech.
4. Run native build checks, Rust and frontend tests, packaging checks, and a press/hold, English/German, and speaker/headphone smoke test where hardware access is available.
