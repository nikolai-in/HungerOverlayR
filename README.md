# HUNGER Overlay — Rust port

A native Rust / Dear ImGui port of [HUNGER Overlay](https://github.com/CrimsonMods/HungerOverlay).
This repository is a new implementation; it does not change or replace the existing Electron app.

## Status

The native app now loads the existing local `data/db.json` and provides:

- Search across the game catalog with category filters, image thumbnails, and record detail views.
- Per-character quest progress from imported site progress and read-only game save files.
- Local quest done/pin controls and Items-to-Keep counts with editable carried stock.
- A map-data status view with captured map-image previews.
- Persistent local preferences and quest progress.
- Windows global shortcuts: `Ctrl+Shift+H` show/hide and `Ctrl+Shift+L` mouse click-through.
- Exact-title game-window discovery for the Settings status view.

Core Rust modules also cover map-response indexing, map/quest spot data, item icon recognition,
Journal text matching, and updater version selection. The live screen capture pipeline, Windows
OCR invocation, marker drawing over the game, interactive map UI, and release packaging are
**not** active yet.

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

1. [x] Establish the Dear ImGui UI and native window lifecycle.
2. [x] Port the data model and local search against `data/db.json`.
3. [x] Port quest/item progress and local preference persistence.
4. [x] Add exact-title window discovery, global hotkeys, and click-through behavior.
5. [ ] Connect screen capture, OCR, image recognition, and the in-game marker layer.
6. [ ] Finish interactive map rendering, performance validation, and Windows packaging.

The source Electron project remains the behavioral reference. Large generated/game datasets are
intentionally not copied into this initial scaffold.
