# HUNGER Overlay — Rust port

A native Rust / [egui](https://github.com/emilk/egui) port of [HUNGER Overlay](https://github.com/CrimsonMods/HungerOverlay).
This repository is a new implementation; it does not change or replace the existing Electron app.

## Status

The native app now loads local game data — the HungerMine split files (`items.json`, `quests.json`, … plus `icons/`) when present, else the legacy companion `data/db.json` — and provides:

- Search across the game catalog with category filters, image thumbnails, and record detail views.
- Per-character quest progress from imported site progress and read-only game save files.
- Local quest done/pin controls and Items-to-Keep counts with editable carried stock.
- An interactive Map tab (quest markers, gold Map Pins, per-item pin/hide, drop-chance filter, zoom/pan) plus live in-game map tracking that places the same markers over the game's own map screen. Dungeon maps (The Undercroft, Jacques Folly, The Pit) from hunger-maps.com are bundled as a sidecar; their community loot POIs are merged into the regular container/item spot indexes (keyed by dungeon slug, elevation kept), and quest spots that sit underground are mirrored onto the dungeon charts via a fitted overworld→chart transform (the overworld keeps its own spots) — so search pins and quest markers work on both maps with no separate POI layer. Refresh with `cargo run --release --example fetch_dungeon_maps` before packaging the data zip.
- Persistent local preferences, window bounds, font scale, and opacity.
- Resizable windows with per-window minimum sizes (the launcher auto-fits its height to its content); no fixed maximum size.
- Transparent, borderless, always-on-top native panel that can be dragged by its header and resized from its borders/corners.
- Windows global shortcuts (editable in Settings → Key binds; defaults `Ctrl+Shift+H` show/hide and `Ctrl+Shift+L` mouse click-through).
- Exact-title game-window discovery for the Settings status view.
- Journal capture/OCR sync (Windows.Media.Ocr) from the Quests tab.
- Teach tab: unrecognised icons (including wide weapon slots, whose site pictures are 3D renders excluded from the built-in index) are collected from live play; naming a crop there teaches the matcher that item permanently.
- Live in-game markers: `windows-capture` frames run through the icon recogniser, and Keep
  badges are drawn on a second transparent, click-through, always-on-top window over the
  primary display. Markers are suppressed while the game window is not in front.
- Pinnable windows: pinned views stay on screen while the overlay is hidden (under a
  separate pinned opacity, click-through), and a pinned Map sheds its chrome into a loose
  borderless picture of the map and markers. The press-and-hold/toggle quick map shows
  the same picture. A tray icon toggles visibility.

Core Rust modules also cover map-response indexing, map/quest spot data, item icon recognition,
Journal text matching, Windows OCR integration, live Windows frame capture, marker state, and
updater version selection. Interactive map rendering, in-game map tracking, recording-driven
performance validation, and Windows release packaging (zip/exe + in-app self-update) are done.

The intended safety model stays the same as the original: an ordinary topmost window, no process
injection, no DLL loading into the game, and no game-memory reads.

## Screenshots

Captured during video test runs (fullscreen playback of the recordings with the live
marker pipeline running, exactly as over the game):

![Search and launcher over gameplay](docs/screenshots/search-gameplay.png)
*Catalog search over gameplay, with the launcher menu.*

![Stash item badges](docs/screenshots/stash-badges.png)
*Live item badges over the stash: sell prices, quest stars, and remaining counts.*

![In-game map markers](docs/screenshots/in-game-map.png)
*Quest markers, item thumbnails, and pins over the game's own map screen.*

![Map window](docs/screenshots/map-window.png)
*The Map tab: quest markers and gold pins on the captured map image.*

![Items to Keep](docs/screenshots/keep.png)
*Items-to-Keep list with carried-stock counters.*

## Run

Requires a recent stable Rust toolchain and a working graphics driver:

```powershell
cargo run
```

Game data (HungerMine split JSONs + `icons/`, or legacy `db.json` + hashed `images/`, plus map data) lives in `%APPDATA%\hunger-overlay-r\data` by
default — its own folder, separate from the Electron overlay's `%APPDATA%\hunger-overlay`,
so the two apps never collide over the data tree. On first run under the new folder, your
user files (settings, progress, Teach icons) are copied over from the old shared folder;
game data itself re-seeds instead of being copied. A release zip's bundled `data/` is copied
there on first run (and refreshed on version bump); with no data found anywhere, the app
downloads the newest published release's `hunger-overlay-data.zip` asset in the background
(falling back to the upstream HungerOverlay repo until a release carries one) — or use
**Settings → Game data → Download game data** anytime to refresh it (your progress/teach
files are kept). `HUNGER_OVERLAY_DATA` still overrides the location for development. See
[Releasing](#releasing) for how the data zip is published, and
[docs/DATABASE.md](docs/DATABASE.md) for the current dual-format database layout, seeding, and known gaps.

### Virtual machines and software rendering

The egui renderer needs OpenGL 3.0 or newer (3.3 core preferred; 3.0 compatibility is
requested as a fallback). A Windows guest on a basic display adapter — the default VGA device
in many VM setups — only gets OpenGL 1.1, which used to fail inside `glow` with
`Get parameter string 0x8B8C failed`. The app now detects that case and exits with a message
naming the OpenGL version it found.

To run it in a VM anyway:

- Give the guest a 3D-capable GPU driver (GPU passthrough, or a hypervisor 3D driver that
  exposes OpenGL 3.x). Changing a Proxmox VGA model to virtio-gpu/QXL/SPICE usually is not
  enough on its own: those provide a display device, and a Windows guest typically still ends
  up on Microsoft's OpenGL 1.1 basic driver.
- Or use Mesa3D's software rasterizer (llvmpipe): download the x64 Mesa3D-for-Windows build
  and either copy its `opengl32.dll` (plus any companion DLLs) next to the executable — for
  `cargo run` that is `target\debug\opengl32.dll` — or point glutin at it:

  ```powershell
  $env:GLUTIN_WGL_OPENGL_DLL = "C:\path\to\mesa\opengl32.dll"
  cargo run
  ```

  Rendering is then done on the CPU, which is plenty for this UI while testing, though the
  live-capture marker path will be noticeably slower than on real hardware.

### Testing with a video replay (no game needed)

Set `HUNGER_VIDEO_REPLAY` to a gameplay recording (e.g. an `.mp4` of a session) and the live
marker pipeline is fed by an ffmpeg subprocess instead of capturing the game window. Play the
same video fullscreen and the marker layer draws over it exactly as it would over the game;
the Settings status line reports `Video replay · N cells · M item badges`.

```powershell
$env:FFMPEG = "C:\path\to\ffmpeg.exe"        # or put ffmpeg on PATH
$env:HUNGER_VIDEO_REPLAY = "C:\path\to\session.mp4"
cargo run
# then enable "In-game item markers" in Settings
```

Optional knobs: `HUNGER_VIDEO_FPS` (frames fed to the recogniser per second, default 10),
`HUNGER_VIDEO_SPEED` (replay speed multiplier, default 1), `HUNGER_VIDEO_WIDTH` (downscale
the video to this width, default native), `HUNGER_VIDEO_LOOP=0` (play once instead of
looping). `tests/video_pipeline.rs` exercises the same path automatically when recordings
(`../HungerStash.mp4`, `../HungerMaps.mp4`; override with `HUNGER_STASH_VIDEO` /
`HUNGER_MAPS_VIDEO`) and ffmpeg are available. The heavier sequential tracking and
performance tests are `#[ignore]`d; run them with:

```powershell
cargo test --release --test video_pipeline -- --ignored --nocapture
# or probe interactively:
cargo run --release --example perf_replay -- stash   # or: maps
```

The initial target is Windows. The game must run in borderless-windowed or windowed mode for the
overlay and screen capture to appear above it (exclusive fullscreen hides both).

## Releasing

Releases are tag-driven (`.github/workflows/release.yml`): bump `version` in
`Cargo.toml`, then push a `vX.Y.Z` tag. CI builds the exe and a portable zip
(exe only — game data ships as the separate data zip below) and publishes both
to the GitHub release with git-cliff notes.

Game data itself is **never committed to this repo**. After the workflow publishes the
release, upload the data zip as a release asset under the stable name the in-app
downloader looks for (re-upload with `--clobber` to refresh):

```powershell
# Stage a folder containing data/ in the merged layout: the HungerMine
# split JSONs + icons/ + maps/*.json from ../HungerMine/data, plus the
# legacy sidecars from your local data dir (db.json, icon-index.json,
# gathering-nodes.json, images/, maps/raw + points + dungeon POIs).
# Exclude progress.json, journal-progress.json and the icons/ teach state.
tar -a -cf hunger-overlay-data.zip -C <stage-root> hunger-overlay-data
gh release upload vX.Y.Z hunger-overlay-data.zip --clobber
```

The in-app downloader (**Settings → Game data → Download game data**, and the automatic
first-run fetch) finds the asset on the newest published release that has one, verifies
its SHA-256 digest from the GitHub API, and falls back to the previous release's data
(then to the upstream repo archive) when the newest release has no data asset yet.
Optional before zipping: refresh `icon-index.json` from a local game-dump export with
`cargo run --release --example build_icon_index -- --props <dir> --textures <dir> --verify`
(repeat `--props`/`--textures` for multiple export folders; see the example's header).
Also refresh the dungeon-map sidecar (charts + POIs from hunger-maps.com, by Warhogy —
keep the `source` attribution in `dungeons.json`) with
`cargo run --release --example fetch_dungeon_maps -- --data <stage-root>/data`.

## Porting plan

1. [x] Establish the egui UI and native window lifecycle (Dear ImGui was replaced by egui; the fullscreen-canvas window model, damage-tracked repaints, and marker worker thread are unchanged).
2. [x] Port the data model and local search against `data/db.json`.
3. [x] Port quest/item progress and local preference persistence.
4. [x] Add exact-title window discovery, global hotkeys, and click-through behavior.
5. [x] Port font, opacity, transparent movable/resizable panel behavior, bounds persistence, OCR matching, and marker state.
6. [x] Connect icon recognition and the second marker window to live frame capture.
7. [x] Finish interactive map rendering, performance validation, and Windows packaging.

The source Electron project remains the behavioral reference. Large generated/game datasets are
intentionally not copied into this initial scaffold.

## Changelog

`CHANGELOG.md` is generated from the git history with
[git-cliff](https://git-cliff.org) using the configuration in `cliff.toml`
(grouping is by subject-line patterns, since commit messages are freeform).
Regenerate it with:

```powershell
git-cliff --output CHANGELOG.md
```

Tagged releases use the same configuration to produce their GitHub release
notes (see `.github/workflows/release.yml`).
