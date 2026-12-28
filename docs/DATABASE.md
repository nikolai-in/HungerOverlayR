# Game database situation

_Last verified against commit `9e24f9f220c252fdaa067620f071e48d3fcbb8a0`
("Synthesize container drops from HungerMine spawner loot joins", 2026-12-29).
If the loader or data layout changes, update this file and the commit
reference together._

The overlay consumes game data in **two layouts**, and prefers the new
one whenever both are present:

| | Legacy (companion) | HungerMine (current) |
|---|---|---|
| Source | hunger-companion.com scrape (`CrimsonMods/HungerOverlay` data) | Direct game-file export (`../HungerMine/data`, FModel → `extract/transform.mjs`) |
| Catalog | Single `data/db.json` (~20 MB, 1,389 records, 12 sections) | Split files: `items.json`, `quests.json`, `recipes.json`, … (2,077 synthesized records, 14 sections) |
| Images | `data/images/<sha1(site_path)><ext>` hashed files | `data/icons/<TextureName>.png` plain files (+ `icons.json` texture→path map) |
| Maps | `data/maps/raw/expedition/*`, `data/maps/points/*`, dungeon sidecars (`pois/`, `dungeons.json`, `routes.json`) | `data/maps/Map01..03.json` (world-cm points), `maps-img/*.png`, `quest-points.json`, `map-textures.json` — **not yet consumed** (see below) |
| Icon recogniser | `data/icon-index.json` (fingerprints + item refs) | Same file; augmented from HungerMine textures by `build_mine_icon_index` |

## Loading

- `Database::load_from_dir(dir)` (`src/db.rs`) is the single entry
  point: if `dir/items.json` exists it loads the HungerMine layout via
  `src/mine_db.rs`, otherwise it falls back to `dir/db.json`.
  `has_game_data(dir)` is the corresponding presence check. A user
  setting (**Settings → Game data → "Prefer legacy data"**, persisted
  as `prefer_legacy_data`, default off) flips the preference via
  `load_from_dir_pref`; the catalog reloads immediately on toggle.
- `mine_db` synthesizes the legacy `Record` shape (sections, facts,
  objectives, rewards, tabs) from the split files, so search, detail
  views, quest progress, Items-to-Keep, and the icon recogniser work
  unchanged. Two compatibility rules matter:
  - **Legacy slugs**: record ids/urls and quest ids are re-derived
    from display names in the companion site's slug style
    (`legacy_slug`: accents transliterated, apostrophe → hyphen, so
    "Gardon's Gambit" → `gardon-s-gambit`), *not* HungerMine's own
    slugs (`gardons-gambit`). Validated against legacy `db.json`:
    quests 99/99, items 506/508 (two items carry site-specific
    suffixes neither rule reproduces). This keeps existing progress
    keys, keep-list paths, and map spot keys valid across formats.
  - **Objective keys** keep the legacy `slug|target` token form
    (`slug|ID_…`, `slug|Character.NPC.…`, `slug|BP_…_C`, plus a
    `slug|#n` token), so game-save/map-spot/progress matching is
    unchanged.
- Per-file parse failures degrade to an empty section; list files use
  a per-entry fallback so one odd entry can't sink a whole file.

## Data directory resolution (`src/data_dir.rs`)

Order (simplified): `$HUNGER_OVERLAY_DATA` → HungerMine sibling seed →
`%APPDATA%\hunger-overlay-r\data` → dev layouts (`./data`,
`../HungerOverlay/data`, `../HungerMine/data`, exe-relative) → bundled
`<exe>/data` → `%APPDATA%` path (empty; the in-app download fills it).

Seeding into `%APPDATA%\hunger-overlay-r\data` preserves user files
(progress, Teach icons, settings) and merges layouts:

- **Bundled release data** (`seed_data`, stamp `.seed-version`): copies
  the exe-adjacent `data/` once per app version.
- **HungerMine sibling** (`seed_mine_data`, stamp `.hungermine-stamp`):
  in a dev checkout, copies the split JSONs + `icons/` from
  `../HungerMine/data` (or `$HUNGER_MINE_DATA`) once per HungerMine
  manifest `generatedAt`. Legacy sidecars already in `%APPDATA%`
  (`db.json`, hashed `images/`, `maps/`, `icon-index.json`) are kept.
- **Download** (`download_game_data`): Settings → Game data fetches
  the `hunger-overlay-data.zip` release asset (SHA-256 verified),
  falling back to the newest release that has one, then to the
  upstream Electron repo archive. User files are never overwritten.

The published v1.2.0 data zip is the **merged layout**: legacy
sidecars (`db.json`, `icon-index.json`, `gathering-nodes.json`,
hashed `images/`, `maps/`) plus HungerMine split JSONs and `icons/`,
excluding user state (`progress.json`, `journal-progress.json`, Teach
inbox/learned/ignored trees).

## Icon index (`data/icon-index.json`)

449 shipped icons (717 item refs, all 708 legacy items) augmented to
**496 icons** with 47 HungerMine-texture icons covering 63 previously
missing items, via `examples/build_mine_icon_index.rs` (dedupe by
covered name and by identical fingerprint — duplicate entries for the
same item create margin-0 ties in the matcher). `examples/build_icon_index.rs`
remains the FModel-dump path to the same format. 40 HungerMine items
are still not in the index: 35 have no texture (`icon: null`) to
fingerprint from, so live-crop teaching (hover OCR / Teach tab) is
the only coverage path for those.

## Known gaps / not yet ported

- **Maps**: the Map tab, quest markers, in-game map tracking, and
  dungeon charts still run on the legacy companion sidecars
  (`maps/raw`, `maps/points`, POI sidecars, `gathering-nodes.json`).
  HungerMine's `maps/*.json` points, `quest-points.json`,
  `crossings.json`, and `map-textures.json` affines (world cm →
  `maps-img` pixels) are in the data dir but unused — porting
  `quest_markers` to them is the main remaining migration.
- **Containers**: catalog records are still title/facts only, but
  map drops are synthesized (`load_hungermine_container_drops` in
  `quest_markers.rs`, mine DB only): per-class `loot[]` joins in
  `containers.json` (precomputed per-opening chances), spawner
  spots from `maps/Map0*.json` projected through `map-textures.json`
  affines onto the companion map slugs. Class-derived container
  labels are functional (e.g. "MedicalChest 01a"), and the same
  physical containers also exist as companion entries — pin search
  may list both. Verified: Arsenic best drop 10.49%/opening (legacy
  tabs: 10.51%), Flour top drop 48.49% in both layouts.
- **Quest reputation rewards** are not serialized in the game data
  HungerMine exports (granted by native quest code), so they are
  absent vs. the companion scrape.
- New sections with no legacy counterpart: `skins` (195),
  `mastery` (149) — searchable like the rest.

## Key commits

- `a9af20a` — dual-format loader (`mine_db`), APPDATA seeding.
- `04d6d8c` + tag `v1.2.0` — version bump; merged-layout data zip
  uploaded as the `hunger-overlay-data.zip` release asset.
- `59bbd33` — HungerMine icon-index builder; legacy-slug derivation.
- `10e0de4` / `92762c6` — recognition threshold tuning; hover
  auto-teach replay test + Teach-tab pending suggestions.
- `3f21cc2`, `59eccbd` — exclusive-fullscreen focus/stale-marker fixes.
- `83f3cf6` — revert of the grid-presence menu-detection fallback
  (`3eaa6fd`), which false-opened on world/map frames and broke map
  rendering; do not re-add without evidence from the Debug view.
- `69ce390` — all catalog items pin-able (seed recipes, drop the
  spotless-item filter).
- `9e24f9f` — HungerMine container-drop synthesis (this document's
  reference HEAD).
