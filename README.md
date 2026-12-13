# HUNGER Overlay — Rust port

A native Rust / Dear ImGui port of [HUNGER Overlay](https://github.com/CrimsonMods/HungerOverlay).
This repository is a new implementation; it does not change or replace the existing Electron app.

## Status

The native app now loads the existing local `data/db.json` and provides:

- Search across the game catalog with category filters, image thumbnails, and record detail views.
- Per-character quest progress from imported site progress and read-only game save files.
- Local quest done/pin controls and Items-to-Keep counts with editable carried stock.
- A map-data status view with captured map-image previews.
- Persistent local preferences, window bounds, font scale, and opacity.
- Resizable `300×360` minimum native overlay window with no fixed maximum size.
- Transparent, borderless, always-on-top native panel that can be dragged by its header and resized from its borders/corners.
- Windows global shortcuts: `Ctrl+Shift+H` show/hide and `Ctrl+Shift+L` mouse click-through.
- Exact-title game-window discovery for the Settings status view.
- Journal capture/OCR sync (Windows.Media.Ocr) from the Quests tab.
- Live in-game markers: `windows-capture` frames run through the icon recogniser, and Keep
  badges are drawn on a second transparent, click-through, always-on-top window over the
  primary display. Markers are suppressed while the game window is not in front.

Core Rust modules also cover map-response indexing, map/quest spot data, item icon recognition,
Journal text matching, Windows OCR integration, live Windows frame capture, marker state, and
updater version selection. Interactive map rendering and release packaging remain.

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
5. [x] Port font, opacity, transparent movable/resizable panel behavior, bounds persistence, OCR matching, and marker state.
6. [x] Connect icon recognition and the second marker window to live frame capture.
7. [ ] Finish interactive map rendering, performance validation, and Windows packaging.

The source Electron project remains the behavioral reference. Large generated/game datasets are
intentionally not copied into this initial scaffold.
