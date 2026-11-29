# Accio voice chat

Tap the configured panel shortcut to toggle the panel. Hold it to dictate, then release to send. The microphone button starts and ends dictation. Conversation mode stays active while the panel is open and sends an utterance after a short pause. New speech interrupts the current reply. Voice questions read answers aloud by default. Users can turn playback off and choose an English or German speech locale in Settings.

## Audio and latency

Use the macOS Speech and AVFoundation frameworks on the app's main thread. Capture microphone buffers directly into an on-device recognition request. Send only transcript updates across the Tauri bridge. The panel runs its existing retrieval prefetch for partial transcripts when enabled. At the end of an utterance, submit the final result, with a short grace period and fallback to the latest partial. Conversation mode uses input level, recognizer partials, and a silence timer for end-of-turn detection. It enables Apple voice processing when available to reduce speaker feedback.

Use a single AVSpeechSynthesizer with the selected locale. Start speaking when the answer stream contains a complete sentence or a sufficiently long phrase. The panel retains the full Markdown answer. Speech omits citations and points back to the panel for code, tables, and displayed formulas. Cancellation stops queued speech and invalidates old callbacks.

## Privacy and lifecycle

Prompt for microphone and speech recognition access on first use. Require on-device support for the selected locale. Languages without local recognition assets must first be added in macOS Dictation settings. Audio stays in memory and on the Mac. A submitted transcript follows the ordinary question path through the configured answer provider. Closing the panel, resetting chat, or turning conversation mode off releases the microphone and stops playback. Permission, audio device, and locale errors appear in the panel. Typing remains available.

Voice input and output use the selected locale for each session. Mixed-language recognition and alternative speech engines are outside this change.

## MLX quality update

The default Apple Silicon path uses a resident MLX worker for capture and a separate one for playback. The workers load models on demand and warm while the microphone is active. Parakeet transcribes English and German. Kokoro renders English, and Qwen3-TTS streams German audio. The native engine sends periodic in-memory audio snapshots and one final snapshot over private process pipes. The local playback queue accepts PCM as the model produces it and discards fragments after cancellation. The Apple recognizer and synthesizer remain selectable in Voice settings.

Run the model comparison with `uv run --project ingest python scripts/bench-voice.py MODEL`, where MODEL is `parakeet`, `whisper`, `kokoro`, or `qwen`. Add `--with mlx-whisper` after `uv run` for the Whisper benchmark. The benchmark uses synthetic utterances and reports model load, first audio, and warm inference separately. It does not measure accent accuracy or microphone-to-answer latency.

On the development Mac, Parakeet decoded the three warm clips in 89–115 ms. Whisper Turbo took 1.97–2.03 s, with better spellings of “PostgreSQL” and “Rebase” in this small set. Both returned the expected German sentence. Warm Kokoro generated 4.22 s of English audio in 0.97 s. The Accio helper’s buffered Qwen path returned first German audio in 2.27 s and produced 5.12 s of audio in 4.68 s.

## Acceptance

Quick tap, hold-to-send, microphone controls, and hands-free turns work through the existing panel. Test cancellations, denied access, late recognizer events, empty speech, audio feedback, and typed chat. Verify sentence playback starts before answer completion, and measure capture startup, release-to-submit, and first-text-to-playback on hardware where permissions are available.
