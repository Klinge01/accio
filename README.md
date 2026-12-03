# Accio

Accio is a keyboard-first macOS launcher with chat for your notes and code. Press
⌥Space to search installed apps, find a filename, run a calculation, or open an Accio
command. **Accio Notes** searches your Obsidian vaults, PDFs, Office files and images,
then streams an answer with clickable sources. **Accio Code** opens chat for an indexed
repository. Coding agents can search repositories through Accio's MCP tool.

It also covers the small tools that usually come as separate apps:

- [clipboard history](#clipboard-history), [snippets](#snippets),
  [quicklinks](#quicklinks) and a [color picker](#pick-a-color) in the launcher;
- [hotkeys](#hotkeys) for apps, folders, files and Accio commands;
- [window management](#move-windows) with Rectangle's shortcuts;
- [dictation into any app](#dictate-into-any-app), with a speech model on your Mac;
- [voice chat](#voice-chat) with your notes.

Each of these is a switch in Settings. What you leave off costs nothing.

## How fast with models loaded

Measured on a MacBook with an M4 and 32 GB, on a real index of 19,129 chunks
(445 files: Markdown, PDFs, Office files, images):

| Step | Time |
|---|---|
| Embed the question (on the GPU) | 9–14 ms |
| Vector + keyword search, fusion | < 10 ms |
| Retrieval while you type | usually done before you press Return |
| First token from Groq (`openai/gpt-oss-20b`) | ~260–600 ms |

## How it works

```text
your folders ──► accio-ingest (Python, runs only during ingestion)
                   Markdown (Obsidian-aware), PDF (text or Markdown mode, OCR for scans),
                   docx/pptx/xlsx, doc/ppt, HTML pages, images (Apple Vision OCR)
                 ──► chunks ──► embedding helper (EmbeddingGemma on the GPU via MLX)
                 ──► SQLite (FTS5 keyword index + vectors)

question ──► + German/English translation (local, CPU) ──► embed both (GPU)
         ──► binary-quantized vector search + BM25 per wording ──► fusion, copies merged ──► top 8
         ──► similarity gate ("not in notes", exact key-term matches pass) ──► Groq, streamed
         ──► panel with sources
```

- **One resident Rust process** (Tauri) owns the index, search and the Groq client.
- **The Python model helper** warms in the background by default and stays in memory.
  Enable **Eco Mode** in Settings → Launcher to start it on demand, unload its models
  after five minutes without model work, and stop it after 30 minutes. The next notes
  or code search reloads the models it needs.
- A **parser worker** runs only while a folder is being ingested.
- **Retrieval while typing:** after you enter notes or code chat, search starts 150 ms
  after your last keystroke. Launcher queries use the local app catalog or Spotlight.
- **German ⇄ English:** each question is also searched in the other language, translated
  locally by opus-mt (~50–100 ms on the CPU), so English questions find German notes and
  the other way round.
- **Copies count once:** the same file in several folders yields one result, not three.
- **Incremental ingestion:** re-ingest only parses files whose content changed. Nothing is
  ingested automatically; you add folders and re-ingest from the menu bar.
- **Conversations** stay in memory only. Follow-up questions keep the notes from the
  previous answer in view. ⌘N or 10 minutes hidden clears them.

Design and decisions: [docs/superpowers/specs/2026-11-25-accio-design.md](docs/superpowers/specs/2026-11-25-accio-design.md).

## What leaves your Mac

| Where | What | When |
|---|---|---|
| Groq | your question, the conversation, and up to 8 note excerpts | every question |
| Hugging Face | nothing of yours; model downloads only (embedding, translation) | first use |
| Groq | what you dictated, as text, and your vocabulary list | each dictation, when cleanup is on |
| Groq | the recording of a dictation | only if you choose Groq Whisper for speech recognition |
| The site a quicklink points to | what you typed after its keyword | when you open that quicklink |

Parsing, OCR, embeddings, search and the index stay on your Mac
(`~/Library/Application Support/accio/`). So do the clipboard history, snippets, typed
keywords, dictation history, picked colors and everything about your windows. If some sources must never reach a cloud model,
see the roadmap item on sensitive sources.

## Requirements

- macOS 13+ on Apple Silicon (MLX and Apple Vision are required)
- [uv](https://docs.astral.sh/uv/) (`brew install uv`): Accio runs its local models with it
- A [Groq](https://console.groq.com) API key, for written answers (code search for agents
  works without one)
- Optional: LibreOffice for legacy `.ppt` files (`brew install --cask libreoffice`)

## Install

1. Download `Accio_<version>_aarch64.dmg` from
   [Releases](https://github.com/Klinge01/accio/releases) and drag Accio to Applications.
2. The app is not notarized. Clear the download quarantine once:

   ```bash
   xattr -cr /Applications/Accio.app
   ```

3. Open Accio. Paste your Groq key under Settings → Model (it is stored in the Keychain).

macOS asks for two permissions when a feature first needs them: the microphone for voice
and dictation, and [Accessibility](#accessibility-permission) for pasting, the dictation
key, typed snippet keywords and moving windows.

The first start sets up Accio's Python environment and downloads the models (1–2 GB in
total, a few minutes), so the menu-bar icon takes a while to appear. Later starts take a
few seconds. The environment lives in `~/Library/Application Support/accio/python`.

### Build from source

Also needs Rust (stable), Node.js 20+ and the Tauri CLI
(`cargo install tauri-cli --version "^2" --locked`).

```bash
git clone https://github.com/Klinge01/accio.git
cd accio
scripts/package-macos.sh --no-dmg  # without --no-dmg it also builds the DMG
rm -rf /Applications/Accio.app && cp -R dist/Accio.app /Applications/
open /Applications/Accio.app
```

Pushing a tag `v<version>` builds the DMG on GitHub Actions and attaches it to a release.
For development, `cargo tauri dev` in `app/src-tauri` runs the Python helpers from the
checkout and reads a `.env` there (see `.env.example`).

## Use the launcher

Press **⌥Space** to open Accio. Use **↑/↓** to select, **Return** to open, and **Esc** to
go back or close the launcher. **⌘K** lists everything else you can do with the selected
result. **⌘,** opens Settings.

| Type | Action |
|---|---|
| `good` or `/good` | Find and open installed apps |
| `#quarterly report` | Find a file or folder by filename |
| `~/Documents/report.pdf` or `/Applications` | Open a path. A file opens in its app, a folder in a new Finder window. **Tab** completes the selected suggestion |
| `320.74 + 20%` or `30.11.2026 + 5 days` | [Calculate](#calculator) locally. Return copies the result |
| `gh tauri` | Open a quicklink: here, a GitHub search for "tauri" |
| `Clipboard History` | Find text you copied earlier. Return pastes it where you were typing |
| `Snippets`, or a snippet's name | Paste a saved piece of text |
| `Dictation History` | Paste something you dictated earlier, cleaned up or as heard |
| `Pick Color` | [Pick a color](#pick-a-color) anywhere on screen. It is copied as `#FF8800` |
| `Color History` | Copy a color you picked earlier |
| `Left Half`, `Maximize`, … | Move the window you came from. See [Move windows](#move-windows) |
| `Kill Process` | Find a process by name or PID and confirm to force quit it |
| `Accio Notes` or `@notes` | Ask your notes |
| `Accio Code` or `@code` | Choose an indexed repository and ask about its code |
| `Accio Settings` | Open Settings |

In **Settings → Launcher**, turn on **Enable navigation** for app search and **Enable
file search** for filenames. Both are off by default. Accio discovers apps automatically
and uses the macOS Spotlight index for filenames. If Spotlight excludes a location,
its files will be absent from results. App and filename searches work without adding
sources or ingesting file contents.

After you open a result, Accio remembers the choice locally for the same search. For
example, open Goodnotes from the results for `good` and it appears first the next time.
This holds for commands, snippets and quicklinks too: open Accio Settings from the results
for `sett` and it is first from then on.

A path starts with `/` or `~`. While you type it, Accio lists what the last part could
become, folders first; **Tab** writes the selected one into the bar, so you can walk down
folder by folder. A path pasted from a terminal works as it is, with quotes or `\ ` for
spaces. To open a folder in a window of its own every time, Accio asks Finder directly, and
macOS asks once whether Accio may control Finder. Without that permission the folder still
opens, in a window Finder picks.

### Actions

**⌘K** opens the actions for the selected result. Each also has its own shortcut, which
works without opening the menu.

| Result | Actions |
|---|---|
| App or file | Show in Finder (**⌘Return**), copy path (**⌘⇧C**), quit the app, copy the filename |
| Copied text | Copy (**⌘Return**), pin (**⌘P**), save as snippet (**⌘S**), delete (**⌃X**) |
| Dictation | Copy (**⌘Return**), paste as heard (**⌘⇧Return**), save as snippet (**⌘S**), delete (**⌃X**) |
| Snippet or quicklink | Copy (**⌘Return**), edit in Settings |
| Picked color | Delete (**⌃X**) |
| Calculation | Paste the result (**⌘Return**) |

### Calculator

Type a calculation and the result is the first row. It is worked out on your Mac. A comma
works as the decimal separator too, so `320,74` is `320.74`; in a function, separate the
arguments with `;` or a comma and a space.

| Type | Result |
|---|---|
| `(72 + 18) / 3`, `2^10`, `sqrt(2)`, `round(3.456; 2)` | Arithmetic, with `pi`, `e`, `min`, `max`, `abs`, `floor`, `ceil`, `ln`, `log`, `sin`, `cos`, `tan` |
| `320.74 + 20%`, `200 - 15%`, `15% of 60`, `20% off 80` | Percentages of the number before them |
| `50 is what % of 200`, `50 / 200 in %` | A share, as a percentage |
| `30.11.2026 + 5 days`, `today + 3 weeks`, `31.1.2027 + 1 month` | A date, with its weekday. Dates are `30.11.2026`, `30.11.` or `2026-11-30` |
| `24.12.2026 - today`, `days until 24.12.2026`, `weeks since 1.1.2026` | The time between two dates |
| `weekday of 24.12.2026`, `week of today` | The day of the week, and the ISO week number |
| `14:30 + 45 min`, `17:00 - 08:15`, `1h 30min + 50min` | Times of day and lengths of time |
| `5 km in mi`, `70 kg in lb`, `20 °C in °F`, `3 GB in MB`, `1500 kWh in MWh` | Units of length, mass, temperature, time, data, volume, area, speed, energy and power |

Text that only names a value, such as `42` or `today`, is searched for as usual. Put `=`
in front to see it as a result: `= today`. Currencies are not converted, because the
rates would have to come from the network.

### Clipboard history

Turn on **Clipboard history** in **Settings → Launcher**. Accio then keeps the last 200
pieces of text you copy, in its data folder on this Mac. Pinned items stay until you
unpin them. Items that password managers mark as secret are not recorded, and neither is
text over 64 KB. Images and files are not kept. Turning the setting off deletes the
history.

### Pick a color

**Pick Color** opens the magnifier of macOS. Move it over any pixel on any display and
click: Accio copies the color as hex, such as `#FF8800`, and a note at the top of the
screen shows what was copied. **Esc** cancels. The value is the color in sRGB.

The magnifier is the system's own. Accio does not read the screen and needs no screen
recording permission; it learns only the color you clicked. That is also why the hex code
appears after the click and not while you move.

**Color History** lists the last 50 picked colors with a swatch. Type part of a hex code
to narrow the list, press Return to copy one again, and **⌃X** to delete it. Both commands
can have a [hotkey](#hotkeys); the one for Pick Color opens the magnifier without the
panel.

### Snippets

Add snippets in **Settings → Snippets**. Find one by name in the launcher and press
Return to paste it. `{date}`, `{time}` and `{clipboard}` in a snippet are filled in as it
is pasted.

With **Expand keywords as you type** on, typing a snippet's keyword in any app replaces
it with the text. For this Accio watches key presses. It keeps the last 33 typed
characters in memory to recognise a keyword, and stores or sends nothing. Give keywords
a leading symbol, such as `;sig`, so ordinary words do not trigger them.

### Quicklinks

A quicklink is a keyword and an address. Type the keyword and what to look for, such as
`gh tauri`, and press Return. `{query}` in the address is replaced by what you typed.
Edit the list in **Settings → Quicklinks**; it starts with Google (`g`), GitHub (`gh`),
YouTube (`yt`), Wikipedia (`w`) and Maps (`maps`).

### Accessibility permission

Four things work only when Accio is listed under **System Settings → Privacy & Security
→ Accessibility**, because macOS lets no other app press keys, watch keys or move
windows:

- pasting for you (clipboard history, snippets, dictation). Without the permission Accio
  copies the text and you press ⌘V;
- a single key as the dictation key, such as Right Option;
- expanding snippet keywords as you type;
- moving windows.

macOS ties the permission to the app's signature. The downloaded app and a plain local
build are ad-hoc signed, so after every update macOS treats Accio as a new app: remove
the old Accio entry from the list and add the new one. If you build Accio yourself, run
`scripts/setup-signing.sh` once to avoid that. It creates a self-signed certificate in
your login keychain, `scripts/package-macos.sh` signs with it from then on, and the
permissions carry over from build to build.

### Hotkeys

In **Settings → Shortcut & panel → Hotkeys**, choose an application, a folder, a file
or an Accio command, press a shortcut such as `F1` or `⌥⌘D`, and save it.

- **Application:** launches the app if needed. For a running app it asks macOS to focus
  the most recently active window. Press it while the app is frontmost to hide it, and
  again to bring it back.
- **Folder or file:** opens the folder in Finder, or the file in its application.
- **Accio command:** opens the panel on that command, such as Clipboard History.
  Pressing it again closes the panel.

If the top row sends media controls, hold Fn or enable standard function keys
in macOS Keyboard settings.

### Kill Process

Open **Kill Process** and type a name or PID. Press Return on a process to review
the selection, then Return again to force quit it. Escape cancels the confirmation.
The command shows processes owned by your user and checks the selected process
again before sending the signal.

## Move windows

Accio moves the window you are working in from the keyboard, with the shortcuts
[Rectangle](https://rectangleapp.com) uses:

| Shortcut | Window goes to |
| --- | --- |
| ⌃⌥← ⌃⌥→ ⌃⌥↑ ⌃⌥↓ | the left, right, top or bottom half |
| ⌃⌥U ⌃⌥I ⌃⌥J ⌃⌥K | a quarter |
| ⌃⌥D ⌃⌥F ⌃⌥G | the first, centre or last third |
| ⌃⌥E ⌃⌥T | the first or last two thirds |
| ⌃⌥↩ ⌃⌥⇧↑ ⌃⌥C | the whole display, its full height, its centre |
| ⌃⌥⌘→ ⌃⌥⌘← | the next or previous display |
| ⌃⌥⌫ | where it was before Accio moved it |

Halves combine while you keep ⌃⌥ down: ⌃⌥← and then ↓ gives the bottom-left quarter, and →
after that the bottom-right one.

Pressing the same half again depends on your displays. With two or more, ⌃⌥← on a window
that already is the left half moves it to the right half of the display to the left, and
⌃⌥→ the other way, around all displays. With one display, and for the top and bottom
halves, it steps through half, two thirds and one third of the display.

Change or clear the shortcuts under **Settings → Windows**. The actions are also in the
panel: type "left half". Moving windows needs the Accessibility permission. Quit other
window tools that use the same shortcuts, or both will act on each press.

## Dictate into any app

Hold **⌃⌥Space** in any app, speak, and release. Accio pastes what you said where the
cursor is. A short tap keeps listening until you press the shortcut again, and **Esc**
cancels. A black tab below the notch, at the top of the screen, shows what Accio is doing.
It appears as soon as the key is understood and says "Starting microphone…" until the
microphone is open: a fraction of a second as a rule, longer when Bluetooth headphones
first have to switch to their microphone. Speak once it says "Listening…" and the start
sound has played.

The dictation key can also be one key held on its own: **Right Option**, **Right Command**
or **Fn**. Such a key dictates only when nothing else is pressed with it, so Option-L still
types as usual, and it needs the Accessibility permission.

Everything is under **Settings → Voice → Dictation into other apps**:

- **Speech recognition:** the model on this Mac by default, so the audio stays here and
  dictation works offline. Groq Whisper is faster on long dictation (about 0.6 s instead of
  1.5 s for half a minute of speech) and uploads the recording. If Groq cannot be reached,
  the local model takes over.
- **Clean up what I said:** removes filler words and false starts and fixes punctuation,
  without answering or rewriting what you dictated. It runs on Groq when you have a Groq
  key, otherwise on your answer provider. If it fails or takes more than 8 seconds, Accio
  pastes the words as heard.
- **Vocabulary:** names and terms to spell exactly. Cleanup gets the list, and so does
  Groq Whisper.
- **Written language:** speak one language and paste another.
- **Cleanup instructions:** replace the built-in instructions with your own.

Dictation is audio and text only. Accio takes no screenshots and reads nothing from the
screen, the window title or the app you dictate into, so nothing of that can reach a
model. It needs the microphone and, to paste, the Accessibility permission.

The last 30 dictations are kept as text on this Mac. **Paste Last Dictation** pastes the
newest again, and **Dictation History** lists them; both can have a hotkey. No audio is
stored.

The cleanup instructions are adapted from [FreeFlow](https://github.com/zachlatta/freeflow)
(MIT).

## Ask your notes

- **Add a folder:** menu bar icon → Add folder… → choose *Plain text* for fast PDF extraction
  or *Markdown* to preserve tables. Progress appears in the menu.
- **Ask:** open **Accio Notes**, type your question, and press Return. Click a citation to
  open its source. Markdown citations open in Obsidian.
- **Follow up:** keep asking in the same chat. **⌘N** starts a new notes conversation.
- **Re-ingest:** only changed files are processed. *Force rebuild* re-processes everything.
  *Failed files* lists what could not be parsed.

## Code repositories (for you and for coding agents)

Accio can also index a git repository's code, so that you and coding agents can ask how
it works ("which payment providers are implemented?", "wo wird der
Warenkorb gespeichert?") and get file:line answers in a fraction of a second.

- **Add:** menu bar → *Add code repository…*, pick any folder inside the repository.
  - Indexes Java, JS/TS, Vue, Python, SQL, and README/CONTEXT/AGENTS/CLAUDE files.
  - Indexes YAML and properties files that configure the application: Spring's
    `application*` and `bootstrap*`, and anything in a `config`, `conf`, `settings` or
    `resources` folder. CI and compose files are left out.
  - Skips tests, build output, dependencies, generated files, and files over 512 KB.
  - Adjust what's included under Settings → Sources → Subfolders.
- **How it is cut:** at code structure, not every N characters.
  - Java: one outline per class (annotations, extends/implements, fields, enum constants,
    method signatures), plus one piece per non-trivial method.
  - Vue, JS and Python: by declaration.
  - SQL: by statement, naming the tables.
- **Never mixed into notes:** code repositories don't appear in normal questions.
- **Ask in the panel:** open **Accio Code**, type `@code` followed by your question, or
  target a repo directly with `@<repo name>` (for example `@shop how is a refund
  processed?`). `@notes` or ⌘N returns to notes. Sources open at their line in your
  editor (`ACCIO_CODE_EDITOR`).
- **Coding agents:** register the MCP server that ships inside the app, once:

  ```bash
  claude mcp add accio --scope user -- /Applications/Accio.app/Contents/MacOS/accio-mcp
  # Codex (~/.codex/config.toml):
  # [mcp_servers.accio]
  # command = "/Applications/Accio.app/Contents/MacOS/accio-mcp"
  ```

  The agent gets one tool, `code_search`, for the repository it runs in (worktrees map
  to their main checkout):
  - *search* (default): ranked matches by meaning, with file:line and code lines;
    `context=N` shows N current lines per hit.
  - *usages*: every line mentioning an exact identifier or string, tests included,
    complete and unranked (for refactors and "who uses X").
  - `path` (folder prefix) and `kind` (code, sql, config, test, doc) narrow both. `accio-mcp` holds no model: it asks the running
  app over `~/Library/Application Support/accio/accio.sock`, so any number of agent
  sessions share one embedding helper. To make agents reach for it first, add a line
  like this to the repository's CLAUDE.md or AGENTS.md: *"For questions about how the
  code works or where something lives, call `code_search` first, then read the files it
  points to."*
- **Stays current by itself:** a search starts a background re-index of changed files
  when the last check is over a minute old. Hits from files changed since indexing are
  marked.
- **Measure it:** `eval/code/` has a question set, a retrieval check (`recall.py`) and an
  A/B harness that runs Claude Code with and without the tool (`ab.py`).

## Configuration

`.env` in the repository root (and optionally `~/Library/Application Support/accio/.env`,
which overrides it):

| Key | Default | Meaning |
|---|---|---|
| `GROQ_API_KEY` | none | Required for answers |
| `GROQ_MODEL` | `openai/gpt-oss-20b` | Any Groq chat model |
| `ACCIO_MIN_SIMILARITY` | `0.30` | Below this best-match similarity, a question counts as "not in notes" unless notes contain its key terms. Settings → Search overrides it |
| `ACCIO_TRANSLATE` | `1` | `0` turns off searching the German/English translation of each question |
| `ACCIO_CODE_EDITOR` | `zed` | Opens code citations at their line: `zed`, `idea`, `cursor` or `code` |
| `ACCIO_CAPTION` | `0` | `1` adds local image captions (~11–27 s per image; see NOTICE for the model license) |
| `ACCIO_HOME` | `~/Library/Application Support/accio` | Index and model cache |

On Groq's free tier (8,000 tokens per minute) a question with notes costs about 2,400 tokens,
so expect roughly three such questions per minute.

## Voice chat

Hold the panel shortcut (Option–Space by default), speak, then release to send. You can also click the microphone to start and stop dictation, or turn on **Conversation mode** for hands-free turns. In **Settings → Voice**, choose the speech language and whether to read answers aloud.

Accio uses local MLX speech models by default. Setup downloads the selected models once. English playback uses Kokoro, and German playback uses Qwen3-TTS. Turn off **Use local MLX speech models** in **Settings → Voice** to use macOS speech and its installed Dictation languages and voices. Microphone audio stays on the Mac. Submitted transcripts use your configured answer provider.

## Development

```bash
(cd ingest && uv run pytest -q)                     # parsers, OCR, embed helper protocol
cargo test -p accio-core --features testutil        # store, search, ingestion, prompt, Groq client
cargo test -p accio                                 # the app: launcher, dictation, windows, settings
(cd app/ui && npx vitest run && npx tsc --noEmit)   # panel rendering and chat state
```

Useful tools, all against your real index:

```bash
cargo run -p accio-core --release --example ask -- "question" [--no-llm]
cargo run -p accio-core --release --example ingest_source -- <folder> [--force]
cargo run -p accio-core --release --bin eval -- eval/questions.jsonl   # recall@8 and latency
```

Layout: `crates/core` (Rust engine), `crates/mcp` (the tool for coding agents),
`app/src-tauri` (menu bar app; `native/` holds the small Objective-C bridges to macOS),
`app/ui` (panel and settings), `ingest` (Python parsers and model helpers), `docs`
(specs, plans, roadmap).

## Status

Experimental, built for and tested on one Mac. It works end to end there; expect rough
edges anywhere else.

What's next: [docs/ROADMAP.md](docs/ROADMAP.md). The open item there is sensitive sources
via [inumaki](https://github.com/Klinge01/inumaki), for folders that must never reach a
cloud model.

## The name

*Accio* is the summoning charm from the Harry Potter books: say it, and the thing you want
flies into your hand. This project is not affiliated with or endorsed by the rights
holders. See [NOTICE](NOTICE).

## License

Apache-2.0, see [LICENSE](LICENSE). Model weights are downloaded at first use under their own
licenses, listed in [NOTICE](NOTICE).
