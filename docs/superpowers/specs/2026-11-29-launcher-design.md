# Accio launcher design

## Panel behavior

Every hotkey opening starts at a command launcher. The existing panel opens on
key-down, and holding the shortcut still enters dictation. Keep the panel webview
available for fast reopening. Load the settings window, Markdown renderer, code
highlighting and formula rendering when first used.

The root input handles applications and built-in commands. `/name` restricts it to
applications, `#name` searches filenames, and `@code` selects code chat. With one
indexed repository, code chat opens directly. With several, the picker keeps any
question after `@code` until the user selects a repo. Keep `@repo`, `@profile` and
`@notes` for direct navigation. Arrow keys and mouse clicks select results, and
Return activates a selection. A calculation runs locally and Return copies its value.

The launcher never starts notes retrieval while the user types an app or filename.
When they enter chat, the existing prefetch, answer streaming, citations and follow-up
behavior apply. The MCP server continues to use the existing shared retrieval engine.

## App and filename lookup

**Enable navigation** and **Enable file search** default off. Navigation collects app
bundles from standard Applications folders and from Spotlight, refreshing in the
background. Search ranks names from the in-memory catalog. Exact and prefix matches
outrank more general app matches. Filename search queries Spotlight's
`kMDItemFSName` attribute. The OS maintains that index as files change. Accio issues
bounded queries and discards superseded results. Settings must honor the user's
Spotlight exclusions and permissions.

A recursive disk crawler would duplicate Spotlight's index and incur additional
disk access, storage and lifecycle work. Reusing Spotlight makes newly indexed files
available without an Accio ingestion job. It also means filenames on unindexed
volumes or in excluded locations are unavailable through this launcher.

After a successful launch, save the selected path for the normalized query and result
type. Promote that path to the top on repeat searches. Store at most 2,048 choices in
Accio's local database. Query text and paths stay local.

## Model residency

**Eco Mode** defaults off. The desktop starts the embedding model and both configured
translation directions in the background, so the panel can show as they load. Keep
the models warm in normal mode. With Eco Mode enabled, start on demand at launch,
release weights after five idle minutes and exit the helper after 30 idle minutes.
Switching Eco Mode off warms the helper in the background again. The timeout never
interrupts an in-flight model request.

## Verification

Exercise app ranking and persisted selections, filename matching, disabled settings,
arrow keys and Return, the repository picker, and the calculator. Verify note and code
queries use the existing engine. For native performance, measure shortcut key-down
to focused panel and compare repeated app and Spotlight queries on the same Mac.
Measure warm and idle model memory separately from the panel processes.
