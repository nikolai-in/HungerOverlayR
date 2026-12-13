# HUNGER Overlay — Rust port

A native Rust / Dear ImGui port of [HUNGER Overlay](https://github.com/CrimsonMods/HungerOverlay).
This repository is a new implementation; it does not change or replace the existing Electron app.

## Status

The native app now loads the existing local `data/db.json` and provides:

- Search across the game catalog with category filters and record detail views.
- Per-character quest progress from imported site progress and read-only game save files.
- Local quest done/pin controls and Items-to-Keep counts with editable carried stock.
- A map-data status view based on captured quest/map files.
- Persistent local preferences and quest progress.

Core Rust modules also cover map-response indexing, map/quest spot data, item icon recognition,
Journal text matching, and updater version selection. The live screen capture pipeline, Windows
OCR invocation, global hotkeys, marker drawing over the game, interactive map UI, and release
packaging are **not** active yet.

The intended safety model stays the same as the original: an ordinary topmost window, no process
injection, no DLL loading into the game, and no game-memory reads.

## Run

Requires a recent stable Rust toolchain and a working graphics driver:

```powershell
cargo run
```

The initial target is Windows. Borderless-windowed mode will be needed for an overlay to appear
above the game once the native overlay/window integration is implemented.

## Porting plan

1. Establish the Dear ImGui UI and native window lifecycle.
2. Port the data model and local search against `data/db.json`.
3. Port settings and quest/item progress persistence.
4. Add safe game-window discovery, global hotkeys, and click-through behavior.
5. Port screen capture, image recognition, and in-game quest/item markers.
6. Validate performance and package a portable Windows build.

The source Electron project remains the behavioral reference. Large generated/game datasets are
intentionally not copied into this initial scaffold.
