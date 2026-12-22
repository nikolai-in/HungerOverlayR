# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [v0.9.5] - 2026-12-22

### Bug Fixes

- Fix blurry maps at small sizes with mipmapped texture filtering ([`ab7d6cb`](https://github.com/nikolai-in/HungerOverlayR/commit/ab7d6cb0993637f822319a4b0b56c18be1d503c6))

## [v0.9.4] - 2026-12-21

### Features

- Add slider snapping, game data date and download progress ([`85118d5`](https://github.com/nikolai-in/HungerOverlayR/commit/85118d5d21cfca1d63b30aa1c121337d3b98af98))


### Bug Fixes

- Fix map texture capped at 2048px when zoomed ([`f94b94e`](https://github.com/nikolai-in/HungerOverlayR/commit/f94b94e9094ab5a5e2b22f81d8c592c0cc134a5c))

- Fix release workflow: attach plain HungerOverlay.exe asset ([`9b66cdf`](https://github.com/nikolai-in/HungerOverlayR/commit/9b66cdfdfd8b9c9b70ede1df47da1f7c87a8143e))


### Other

- Release v0.9.4: version bump ([`9fac798`](https://github.com/nikolai-in/HungerOverlayR/commit/9fac7983ae1d808abecdd7379030e304ac16525e))

## [v0.9.3] - 2026-12-21

### Features

- Make sidebar anchored beside Map with per-quest hiding ([`5db82e8`](https://github.com/nikolai-in/HungerOverlayR/commit/5db82e8bfcaffa379ab5330ac3618822eb6e320e))

- Make bundled icons Font Awesome Pro jelly-fill ([`74fd9a1`](https://github.com/nikolai-in/HungerOverlayR/commit/74fd9a11cec8edf275ab77c3396a43715f8758e5))

- Make startup check for updates ([`c2017b6`](https://github.com/nikolai-in/HungerOverlayR/commit/c2017b68af3442dd0c9a7871cd3ca43b5fca1752))

- Show commit hash in dev-build version label ([`fb0d059`](https://github.com/nikolai-in/HungerOverlayR/commit/fb0d0593a6d08554059aa327222591a4871331f6))

- Add gathering-node sidecar info to map pin lines ([`b57ba9f`](https://github.com/nikolai-in/HungerOverlayR/commit/b57ba9f48a1912ff0982df45ddd9d571a335a5b2))

- Add build_icon_index example generating icons from a game dump ([`ab168aa`](https://github.com/nikolai-in/HungerOverlayR/commit/ab168aa64ce9f4868c8fda74867e9fda0fb93416))

- Add release-asset game data download with checksum verification ([`2804a3e`](https://github.com/nikolai-in/HungerOverlayR/commit/2804a3eed18e65e74cdec87c1ae505e1e806428c))

- Make cargo run replace the running instance via request file ([`2b73874`](https://github.com/nikolai-in/HungerOverlayR/commit/2b738746bb9e4ebec36829846fe0ce4ee70580f1))


### Bug Fixes

- Fix quick map triggering outside the game and overlay toggle repaint ([`6727878`](https://github.com/nikolai-in/HungerOverlayR/commit/6727878d9c932bdaffa01b83bf85dfc3cd5ce2d5))

- Fix image loads not appearing until mouse movement ([`fa53cc4`](https://github.com/nikolai-in/HungerOverlayR/commit/fa53cc49e623d9766117ea723fbabe63278f9ef0))

- Fix single-instance takeover wait: wait on existing mutex handle ([`be8f007`](https://github.com/nikolai-in/HungerOverlayR/commit/be8f007fb003a5b0c79c13810da63ccc88115a8e))

- Fix self-update relaunch and keep-old choice ([`c00a431`](https://github.com/nikolai-in/HungerOverlayR/commit/c00a431619042974400e5bc8be46a94d618f53cb))

- Fix release workflow: attach only this release's changelog section ([`133f652`](https://github.com/nikolai-in/HungerOverlayR/commit/133f6522596f1d5fdd6267f0a88cdc558bed9582))


### Documentation

- docs: document releasing the data zip and release-asset download ([`48c4be6`](https://github.com/nikolai-in/HungerOverlayR/commit/48c4be6727cc0674f72687c6f5f5f6045474db4e))


### Other

- Release v0.9.3: version bump ([`f7626e5`](https://github.com/nikolai-in/HungerOverlayR/commit/f7626e54d00ad42651892828d68bcb6657350414))

- Release as HungerOverlay.exe ([`a2d9f80`](https://github.com/nikolai-in/HungerOverlayR/commit/a2d9f802a6ed9fd8695cd56af8c10e6a28ac5323))

## [v0.9.2] - 2026-12-20

### Bug Fixes

- Fix title-bar icons ignoring opacity and duplicate Debug Open Teach IDs ([`8585e7a`](https://github.com/nikolai-in/HungerOverlayR/commit/8585e7ab55be2a12eb100c1c9c372c1b03c4443c))


### Other

- Release v0.9.2: version bump ([`6a4e67f`](https://github.com/nikolai-in/HungerOverlayR/commit/6a4e67f1a2a06d9d1be96a8bd2c66764f27736ae))

## [v0.9.1] - 2026-12-20

### Bug Fixes

- Fix AMD black overlay background: present canvas as layered window ([`7d4df65`](https://github.com/nikolai-in/HungerOverlayR/commit/7d4df6598d41b5821e28236c49a3e74ac042a5e9))


### Other

- Release v0.9.1: version bump ([`04be935`](https://github.com/nikolai-in/HungerOverlayR/commit/04be93550faa9577e3cab2e82ec54a26d0e475a0))

## [v0.9.0] - 2026-12-19

### Features

- Move version text into the launcher header ([`ecf4849`](https://github.com/nikolai-in/HungerOverlayR/commit/ecf48497093a25f877a43c748389ee7989b07a07))


### Chores

- ci: drop git-cliff GitHub metadata fetch that 403s in Actions ([`a14bb85`](https://github.com/nikolai-in/HungerOverlayR/commit/a14bb855198190ec47044f38ec738e670e95c02e))


### Other

- Release v0.9.0: version bump ([`e5225b6`](https://github.com/nikolai-in/HungerOverlayR/commit/e5225b6c1ce8c6df6ea309a6488788b14d5810f2))

- Store game data in %APPDATA% with download; fix multi-monitor pass-through ([`a6d8a92`](https://github.com/nikolai-in/HungerOverlayR/commit/a6d8a92f0effa6e2b31d81f1a529e4cb7f7af14e))

## [v0.8.1] - 2026-12-19

### Features

- Add FA exit icon to Exit buttons ([`a905623`](https://github.com/nikolai-in/HungerOverlayR/commit/a90562395c1eef86c10a804446f8d56d1b7aa79e))


### Bug Fixes

- Fix map opacity, quick-show focus steal, and map frame fit ([`41cbbdf`](https://github.com/nikolai-in/HungerOverlayR/commit/41cbbdf88db05f7199b7264df02f4de3faf00744))


### Other

- Release v0.8.1: version bump ([`95cae8b`](https://github.com/nikolai-in/HungerOverlayR/commit/95cae8b96c5997d965a55c604b5d8884fb7ce023))

- Stop map frame-fit oscillation ([`7034f66`](https://github.com/nikolai-in/HungerOverlayR/commit/7034f66acb67fa485481f018d12d7873b4e37942))

## [v0.8.0] - 2026-12-17

### Features

- Launcher auto-fit height, window minimums, centred glyphs, small-button fix\n\nLauncher redesigned as a compact menu: no section heading,\nleft-aligned icon+label buttons, Debug/Exit row aligned the\nsame way, version bottom-right. Its height auto-fits the\nmeasured content height every frame (width stays resizable),\nso no empty space is reserved below the buttons any more \n(saved 480px-tall bounds shrink to ~191px).\n\nEvery window gets a minimum size (300x220 generic, 340x280\nDetail, 520x460 Map, launcher width floor), enforced both as\nthe requested size and as resize constraints \n tiny saved bounds clamp up instead of opening unusably small.\n\nTitle glyphs: drawn at 1.15x centred in the reserved slot\nand vertically in the title bar (was 1.4x, off-centre). The\nFA thumbtack pin is centred in its 20x20 box both axes.\n\nSearch/Keep/Teach inputs and the Search category + character\npickers now span the full window width (set_next_item_width),\nremoving the dead space where their labels used to be.\nRemaining Segoe glyphs in row buttons replaced with FA\n(star, gear).\n\nSmall buttons (stock -/+/, Open, toolbar, row actions) now\nuse an explicit height with centred text alignment via a\nsmall_btn helper; ImGui's small_button rendered its text\nnoticeably low in the frame. ([`d2710bb`](https://github.com/nikolai-in/HungerOverlayR/commit/d2710bb8bbb7c77a98908919530127c4f91d62da))

- Launcher/map cleanup: FA icons, no shadows, pinned opacity, map redesign ([`ed53b04`](https://github.com/nikolai-in/HungerOverlayR/commit/ed53b0439b7146e190c4e3a188cb354bd17afe89))

- Make canvas rate and capture rate settings ([`02a535e`](https://github.com/nikolai-in/HungerOverlayR/commit/02a535ee297cbc925a18a3925dc65ea214ae1a4e))


### Bug Fixes

- Fix main-loop busy spin: throttle redraw requests to 16 ms ([`aa8a11a`](https://github.com/nikolai-in/HungerOverlayR/commit/aa8a11ab1ff1228796abe0c47d59b3a3e740c931))


### Other

- Release v0.8.0: README screenshots, version bump ([`13ca213`](https://github.com/nikolai-in/HungerOverlayR/commit/13ca21377246a4dd706ef5f3901ee09935a07351))

- Quick map uses the loose picture; title-bar-only dragging; zoom floor 100% ([`f9b0fb2`](https://github.com/nikolai-in/HungerOverlayR/commit/f9b0fb2e77b6355019acac67cad42acc96808c04))

- Pinned map becomes a loose picture while hidden ([`3beae56`](https://github.com/nikolai-in/HungerOverlayR/commit/3beae56af7f500a52d8e8096c1c56d5554c2622f))

- Remove window collapse arrow from title bars ([`a096344`](https://github.com/nikolai-in/HungerOverlayR/commit/a0963440dd8da31c1fcc38c218f862525b0cb90f))

- Panic guard, quick-map persistence, surface robustness, thread CPU, app icon, launcher/map redesign ([`cb5570b`](https://github.com/nikolai-in/HungerOverlayR/commit/cb5570bef81f693560e379a4ef31c82d8cbf4574))

- Panic guard, quick-map persistence, surface robustness, thread CPU, app icon ([`c637f6b`](https://github.com/nikolai-in/HungerOverlayR/commit/c637f6bac52ffa5ca90035a47361fe1d7a3562ca))

- Tray icon, Alt+1..7 view toggles, Debug sparklines ([`7a10c07`](https://github.com/nikolai-in/HungerOverlayR/commit/7a10c07b7109e53ba0e268e715fde592e87285e6))

- Region-gated capture forwarding: skip full-frame copies when closed ([`fe9cd02`](https://github.com/nikolai-in/HungerOverlayR/commit/fe9cd0227642cea9d28bd724410b0697e4bdb621))

- Canvas follows the game's monitor; skip static repaints ([`8738aa0`](https://github.com/nikolai-in/HungerOverlayR/commit/8738aa06bbbb0dc710afba5d0b26cda77bc4c3dd))

- Single-instance guard + file logging with Debug log tail ([`eb41ada`](https://github.com/nikolai-in/HungerOverlayR/commit/eb41ada58f8bbf8cf48e1cdc1f1b0895438688ee))

- Trim idle CPU: adaptive redraw rate, generation-gated marker clones, 10 fps capture forward ([`1669a96`](https://github.com/nikolai-in/HungerOverlayR/commit/1669a960491bc62158d11e6b0053b84ff3de0ae5))

- Pin windows, accent themes, launcher floor + game status, Debug window ([`1a8d7c7`](https://github.com/nikolai-in/HungerOverlayR/commit/1a8d7c7e33470e45823e2aea5295c7818a0c51f9))

- Decorated windows + redesigned launcher (status dashboard) ([`32889d9`](https://github.com/nikolai-in/HungerOverlayR/commit/32889d9426c63ab48a1d22e28adefee2a04d4290))

- Canvas windows: floating per-view windows in one fullscreen overlay surface ([`ef09bdf`](https://github.com/nikolai-in/HungerOverlayR/commit/ef09bdffaeb0c12ddc297fafa099efa594a105d4))

- Separate OS windows per view (launcher + Search/Quests/Keep/Map/Teach/Settings/Detail) ([`4f23e69`](https://github.com/nikolai-in/HungerOverlayR/commit/4f23e69207ddf495548f2155d5da67bd9910fc91))

- Quick map: press-and-hold (or toggle) large map overlay ([`3e74259`](https://github.com/nikolai-in/HungerOverlayR/commit/3e7425908553aaf7339362de7d663ad8e935e97c))

## [v0.7.0] - 2026-12-16

### Features

- Deduplicate taught icons: label-time merge + Teach cleanup button ([`b3ec262`](https://github.com/nikolai-in/HungerOverlayR/commit/b3ec262a9b771f592e237f3f3cbf558c6dd53083))

- UI review follow-ups: version in header, grouped Settings, scaled metrics, legend position, dimmed next stages ([`e59ed04`](https://github.com/nikolai-in/HungerOverlayR/commit/e59ed045ed8c754f701ae807ee1e9ea7246df066))

- UI review fixes: Map tab scroll area, essentials links, Teach ages, gathering slugs ([`64c0a7e`](https://github.com/nikolai-in/HungerOverlayR/commit/64c0a7e019f0bb1ef01486e2877fff17c33e8f69))


### Bug Fixes

- Fix hover-teach temporal issues: never teach the highlighted crop, confirm reads, zone-filter OCR ([`95f7318`](https://github.com/nikolai-in/HungerOverlayR/commit/95f7318376bf5df7cf9775deb96bd1ee74557145))

## [v0.6.0] - 2026-12-16

### Features

- Normalize combined objective keys so done objectives hide their map spots ([`56be20d`](https://github.com/nikolai-in/HungerOverlayR/commit/56be20d6b74e1f47e6438e535e55a70e85745393))

- Hide done objectives' map spots (with collect/inspect pairing) ([`44e6106`](https://github.com/nikolai-in/HungerOverlayR/commit/44e6106bd6cdf844c3491dc82bfcb5b89ead075e))


### Bug Fixes

- Fix staged-quest gating: collect objectives always active, case-insensitive kinds ([`6de6c4e`](https://github.com/nikolai-in/HungerOverlayR/commit/6de6c4e591fa23e1d670fabd181f76c81ed761d6))


### Other

- Remove stage gating from map markers (display-only staging) ([`63f46bc`](https://github.com/nikolai-in/HungerOverlayR/commit/63f46bccc037691fb68c9f0418e41b28c1eb5f26))

- Display staged quest objectives; drop quest ordering displays ([`78d0ba8`](https://github.com/nikolai-in/HungerOverlayR/commit/78d0ba8409d6f156d06cf9891b6ad119bd6e2183))

## [v0.5.0] - 2026-12-16

### Bug Fixes

- Fix hover OCR for wide (2-slot) weapons: cell-anchored union crop, fast retries, auto-teach exact reads ([`6bfacb1`](https://github.com/nikolai-in/HungerOverlayR/commit/6bfacb179ac0c8029f4425423fa0755f54a0f972))


### Other

- Hover-OCR Teach suggestions, quest priority labels, inbox aging (5 min), empty-slot filtering ([`fe8c1f9`](https://github.com/nikolai-in/HungerOverlayR/commit/fe8c1f95e5844d9939e2d89484f60c85cf9eebe7))

## [v0.4.0] - 2026-12-16

### Features

- Collapsible quest sections, objective checkboxes, marker opacity slider, resize grip/cursors ([`db30dac`](https://github.com/nikolai-in/HungerOverlayR/commit/db30dac134da2ce6502c61a27581401bf8fa434e))

- Quest list row buttons dead: selectable needs ALLOW_OVERLAP ([`55d86da`](https://github.com/nikolai-in/HungerOverlayR/commit/55d86daaeff1f2de82024a16514d54a3de84a068))

- Pin/unpin quest items from the Map tab (Quest items here) ([`7860066`](https://github.com/nikolai-in/HungerOverlayR/commit/7860066636503363b2fd02ff64092f5ccb7c92c9))

- Price digits at top-centre of item box on a translucent backdrop pill ([`84bfebf`](https://github.com/nikolai-in/HungerOverlayR/commit/84bfebfd23d7cf33671c55c28335297f49f929c5))

- Slimmer item badges; prices as coin-coloured digits instead of chips ([`6392e7d`](https://github.com/nikolai-in/HungerOverlayR/commit/6392e7d47efeba82c2bf3a29b88f83fcff9f8a20))

- Teach pipeline: collect unknown icons (incl. wide weapon slots) and learn them live ([`f0158f5`](https://github.com/nikolai-in/HungerOverlayR/commit/f0158f5aa8a8e35b6bfc75178552bbaa8c76648f))


### Bug Fixes

- Fix quest unpinning for game-tracked quests; add per-quest and per-item controls to quest detail ([`dd6c2ab`](https://github.com/nikolai-in/HungerOverlayR/commit/dd6c2abca422228d1898c0af5c0272f1fad2127a))

- Fix quest-row Unpin click-through; per-item pin disabling; explicit pins bypass chance filter ([`52b5fa7`](https://github.com/nikolai-in/HungerOverlayR/commit/52b5fa7f6598ff8408bce84f4a1d611f565dfe1c))

- Fix 4K scaling (font raster hidpi, panel/marker scaling) and surface hotkey failures ([`b20a899`](https://github.com/nikolai-in/HungerOverlayR/commit/b20a899243612c5dbd9ea158293bc095940d6285))


### Other

- Finish porting plan item 7 claims: update stale status texts ([`5a206c9`](https://github.com/nikolai-in/HungerOverlayR/commit/5a206c9b3bb676adfb50fd47d448962dcd680ffd))

- Recording-driven tracking tests and perf probe; fix cold map identify false positives ([`2f284eb`](https://github.com/nikolai-in/HungerOverlayR/commit/2f284eb706006fd7b7a925cda1b89ef935bced0e))

## [v0.3.0] - 2026-12-15

### Features

- Set up git-cliff changelogs for repo and releases ([`38a1cd9`](https://github.com/nikolai-in/HungerOverlayR/commit/38a1cd97bab6ae2e1bebad522e4ea3d4db932bcd))

- Add optional Toggle item prices hotkey bind ([`d0c9b09`](https://github.com/nikolai-in/HungerOverlayR/commit/d0c9b09a827d33cfa456f1ca52458249ce416328))

- Editable key binds plus two optional bindable actions ([`2d1b009`](https://github.com/nikolai-in/HungerOverlayR/commit/2d1b00904f475d867811c5dea882be0332910100))

- Show item prices on in-game badges (toggleable) ([`ccd6811`](https://github.com/nikolai-in/HungerOverlayR/commit/ccd68112c8c9583907d1f3fe062e0c3ae7784dac))

- Show drop-source containers for item pins with no fixed spots ([`5c024a1`](https://github.com/nikolai-in/HungerOverlayR/commit/5c024a148a62ab76220c35ecd740f86c3641724b))

- Journal sync off the UI thread; no visible console windows from subprocesses ([`ae181b8`](https://github.com/nikolai-in/HungerOverlayR/commit/ae181b8dea9f2128a63aca86583a9d122226efcb))

- Quest ID conflicts, 4K capture efficiency, drop OCR map button, add Exit ([`7740d0d`](https://github.com/nikolai-in/HungerOverlayR/commit/7740d0d57db62ba42b837bf9014a21a5151d992f))


### Bug Fixes

- Fix hotkey toggles while panel is hidden: poll live config in AboutToWait ([`e299ba7`](https://github.com/nikolai-in/HungerOverlayR/commit/e299ba73953b2a5a8a7834c6a8cb4363c1a611fb))

- Fix empty capture frames: as_nopadding_buffer does not fill the Vec without padding ([`e59fc73`](https://github.com/nikolai-in/HungerOverlayR/commit/e59fc732b1dde9ee5ad8b45fa14a3c834220b728))


### Performance

- Faster first map draw: box downscale, 540p tracking, identify retry throttle ([`a19127f`](https://github.com/nikolai-in/HungerOverlayR/commit/a19127f123e87958303dfd71d3ba7d23bf96fdef))

## [v0.2.2] - 2026-12-15

### Features

- Upstream-style scan driver: throttled scans, region relayouts, scroll-resilient badges ([`ba44272`](https://github.com/nikolai-in/HungerOverlayR/commit/ba442723bb2dc6a9b890ddbf6509d3b8792590bf))

- Launch without a console window (Windows GUI subsystem) ([`d5b384f`](https://github.com/nikolai-in/HungerOverlayR/commit/d5b384f8c2e8ebe437290b7cb21d1fb7c7c334ef))

- Show objective items on map markers; faster map recognition and close ([`6ca9920`](https://github.com/nikolai-in/HungerOverlayR/commit/6ca992058fa05dd1bc3740af6ab1d065ee1f8a75))

- Smaller label-less map markers with optional item images ([`ae5c558`](https://github.com/nikolai-in/HungerOverlayR/commit/ae5c55843a851b39ba5188aa71a9dce3980b11c4))

- Show one legend line per quest objective, not per quest ([`52fd08d`](https://github.com/nikolai-in/HungerOverlayR/commit/52fd08d443fb42d88e8cc49dbe99a8c1a5fda280))

- Add a Settings toggle for marker legends; polish badge legend spacing ([`9c60a02`](https://github.com/nikolai-in/HungerOverlayR/commit/9c60a0248717f85d7c0251627267d4a7b3f30e0a))

- Add legend for in-game item badges with outlined badge chips ([`3d777af`](https://github.com/nikolai-in/HungerOverlayR/commit/3d777af1be5406f9e280e3efbaf59c616b7ea8d0))

- Keep markers updating while the overlay panel is hidden ([`3ebaf2b`](https://github.com/nikolai-in/HungerOverlayR/commit/3ebaf2bbdf9c1af31340f9a6cf79a8330fa87c94))

- Stop marker toggles from freezing: async map loading, unbounded command channel ([`ea308f3`](https://github.com/nikolai-in/HungerOverlayR/commit/ea308f3680452892b92d8d754024ba09a1970232))

- Improve in-game marker readability: larger outlined markers, label pills, legend ([`1f89598`](https://github.com/nikolai-in/HungerOverlayR/commit/1f89598d9f83d6f862d7f86e5957ca5b60329fe4))

- Flatten marker draw data instead of sharing buffers via OwnedDrawData ([`ca14464`](https://github.com/nikolai-in/HungerOverlayR/commit/ca14464a0cf82ebab348850482a006d9d760baa2))


### Performance

- Speed up map tracking: caches, stationary skip, parallel coarse search ([`3f5794f`](https://github.com/nikolai-in/HungerOverlayR/commit/3f5794fa27a1f2599a50c7de62ba0257705c128d))

## [v0.2.1] - 2026-12-15

### Features

- Port in-game map tracking: screen detection, NCC locate, quest/pin markers ([`b94ce00`](https://github.com/nikolai-in/HungerOverlayR/commit/b94ce00ce1078d13714f0a369eb1b125e9b07c7a))

- Wire self-update check/download into Settings; fix video test frame race ([`3caf832`](https://github.com/nikolai-in/HungerOverlayR/commit/3caf83250fe105b1b844d89cd3f187e1324e257e))

- Load Segoe UI with symbol fallback so badge glyphs render ([`73647af`](https://github.com/nikolai-in/HungerOverlayR/commit/73647af855408490566a3576263893b6f409cdca))

## [v0.2.0] - 2026-12-14

### Features

- Give navigation, search input, and map combo distinct ImGui IDs ([`e7d7d43`](https://github.com/nikolai-in/HungerOverlayR/commit/e7d7d43bf8209d7ed653e5855480f90072728e2e))

- Update ImGui to git main (1.91.3) fixing the search-field assertion crash ([`1bf1784`](https://github.com/nikolai-in/HungerOverlayR/commit/1bf1784b45e258aa3ec2d31a00082988260f3963))

- Interactive map markers, Map Pins, and OCR map detection ([`7b0173d`](https://github.com/nikolai-in/HungerOverlayR/commit/7b0173d0afbb31050f5137664c16c598410b5e43))

- Show a loading state for map images instead of a false missing message ([`7ca9565`](https://github.com/nikolai-in/HungerOverlayR/commit/7ca9565bcfb157e822e02d6386b3f238b97f341a))

- Move marker GL render and readback to the presenter thread ([`a25df9e`](https://github.com/nikolai-in/HungerOverlayR/commit/a25df9edbdce797654c9024d3c5c65121dbf9141))

- Present marker layer from a worker thread instead of the UI thread ([`43dd8c9`](https://github.com/nikolai-in/HungerOverlayR/commit/43dd8c9b4f5d3b671d145794ea21949c1f163b1e))


### Bug Fixes

- Fix VM OpenGL startup, add video replay testing with preview and playback controls ([`ea86283`](https://github.com/nikolai-in/HungerOverlayR/commit/ea8628398f804809d85e23d9fc2f621889a7fefd))

- fix: keep overlay panel above marker layer ([`4fd1ac4`](https://github.com/nikolai-in/HungerOverlayR/commit/4fd1ac455638ea851b621beacd85415883c0a1ed))

- fix: make marker layer truly transparent and click-through ([`1b208c7`](https://github.com/nikolai-in/HungerOverlayR/commit/1b208c7fc41ca8ed190310e738bdd0e20df09167))


### Other

- Stop the Keep tab from freezing the overlay ([`08f8ab6`](https://github.com/nikolai-in/HungerOverlayR/commit/08f8ab64b3cb1d238b938dd5ea8df932635b97d9))

## [v0.0.1] - 2026-12-13

### Features

- feat: render live badges on second click-through marker window ([`e0c7162`](https://github.com/nikolai-in/HungerOverlayR/commit/e0c71623eda3967302d3151967878cac37a27d59))

- feat: connect live capture to item recognition markers ([`3899ad4`](https://github.com/nikolai-in/HungerOverlayR/commit/3899ad465e33fb8d244b22f3abd3b65fcba4f298))

- feat: add transparent in-game marker window model ([`878a5ef`](https://github.com/nikolai-in/HungerOverlayR/commit/878a5ef816da5e568fedd4a501a79af17b4c3fdd))

- feat: add live Windows frame capture path ([`1c16192`](https://github.com/nikolai-in/HungerOverlayR/commit/1c16192127932d8c5011041f83561dcdab59c961))

- feat: add resizable window opacity and font controls ([`04b19a7`](https://github.com/nikolai-in/HungerOverlayR/commit/04b19a7536488fc8c6fc9b424b51b5220ef52c6e))

- feat: add in-game marker state and geometry ([`158f7b2`](https://github.com/nikolai-in/HungerOverlayR/commit/158f7b27723a997beaf4198639381b272875f6e9))

- feat: add Windows capture and Journal OCR sync ([`9aa62f9`](https://github.com/nikolai-in/HungerOverlayR/commit/9aa62f9ffc358e3c97559ec7bb06a426bb4a9552))

- feat: add native overlay hotkeys and click-through ([`07ab388`](https://github.com/nikolai-in/HungerOverlayR/commit/07ab38868c3a9d95cd6f9571a116d4b246bbd175))

- feat: wire catalog quests and keep UI ([`a1c1a65`](https://github.com/nikolai-in/HungerOverlayR/commit/a1c1a65bd272096902a94dcd27d3f2e38857ef90))

- feat: port overlay data and progress core ([`588789e`](https://github.com/nikolai-in/HungerOverlayR/commit/588789eaee26bbfbaa9ea21c729fc6c37406fb80))


### Bug Fixes

- fix: restore main display size after marker frame ([`11a4145`](https://github.com/nikolai-in/HungerOverlayR/commit/11a414561fc5f91d30608b9ca544ec798eadc3f7))

- fix: periodically relayout grid so live cells match eagerly ([`5908969`](https://github.com/nikolai-in/HungerOverlayR/commit/590896946a4a4704aa13db55a84ff95b69b9bc4e))

- fix: capture without the Windows yellow border ([`1fbf2c2`](https://github.com/nikolai-in/HungerOverlayR/commit/1fbf2c2f239d892eb34d7138f05176519b4c74e7))

- fix: stabilise marker visibility across focus changes ([`58a591f`](https://github.com/nikolai-in/HungerOverlayR/commit/58a591fcb1843120fa8ec3fd97a428e4cc9ec248))

- fix: draw markers in a window and filter mouse buttons ([`f83eef4`](https://github.com/nikolai-in/HungerOverlayR/commit/f83eef4c3f5121734d51c2c2fc57738a9c2b524b))

- fix: match game window by trimmed title for capture ([`e9e3140`](https://github.com/nikolai-in/HungerOverlayR/commit/e9e3140fce3d8fd9725df1a7395a5b069e7041a6))

- fix: load Windows.Globalization.Language for OCR engine ([`a9c0cad`](https://github.com/nikolai-in/HungerOverlayR/commit/a9c0cad8ad68307508422061b0b12c742e8146a2))

- fix: share one ImGui context between panel and marker window ([`ed091a0`](https://github.com/nikolai-in/HungerOverlayR/commit/ed091a089c93476bad8ab58a9763a97721f03cac))

- fix: use client-local cursor coordinates for window gestures ([`d7644eb`](https://github.com/nikolai-in/HungerOverlayR/commit/d7644eb46eace5725fa1fd44ab807dea310f9053))

- fix: use live pointer tracking for overlay resize and drag ([`d090df8`](https://github.com/nikolai-in/HungerOverlayR/commit/d090df8ffc8a6b8a9ce66850a22ee513a298bb2d))

- fix: make overlay a transparent movable desktop panel ([`3ff1c27`](https://github.com/nikolai-in/HungerOverlayR/commit/3ff1c2746346254ffc800a90a0c5331a6d9f42f0))

- fix: make main overlay an opaque compact desktop panel ([`fa94c31`](https://github.com/nikolai-in/HungerOverlayR/commit/fa94c31f367b2d4419730e8eadb1424365caefa6))

- fix: render one opaque overlay-sized desktop window ([`3bb0ba8`](https://github.com/nikolai-in/HungerOverlayR/commit/3bb0ba86c806a1a2b88bf63d84b6ad1ae0999bb0))

- fix: render overlay directly in native desktop window ([`6436580`](https://github.com/nikolai-in/HungerOverlayR/commit/6436580f525fc335cc3c2189228f2783ff44b171))

- fix: restore main overlay to real desktop window ([`e070a3f`](https://github.com/nikolai-in/HungerOverlayR/commit/e070a3f406585e0d0bf68d1525b8599f99d613f8))

- fix: restore real-monitor overlay positioning ([`135a912`](https://github.com/nikolai-in/HungerOverlayR/commit/135a9126e5865a0fa5cd5f6bed3183db0f47094a))

- fix: keep overlay compact and scale map preview independently ([`d945522`](https://github.com/nikolai-in/HungerOverlayR/commit/d945522087e502b2b80e849d5f5d067ddad6b625))

- fix: Use real game title name ([`dd9dac4`](https://github.com/nikolai-in/HungerOverlayR/commit/dd9dac46e47f406ad780993b4f042476d9daee47))

- fix: guard ImGui mouse input and show data images ([`d7aa4d2`](https://github.com/nikolai-in/HungerOverlayR/commit/d7aa4d2a866ff59876f532ab864d699569196097))


### Documentation

- docs: mark native panel drag and resize complete ([`678927e`](https://github.com/nikolai-in/HungerOverlayR/commit/678927e4d0cf6905bc2669d492bbed44757c534d))

- docs: update native overlay port status ([`82e3f09`](https://github.com/nikolai-in/HungerOverlayR/commit/82e3f097080d03d58016a0777c56d28183aafe54))


### Chores

- ci: add Windows release workflow for tags ([`06488ff`](https://github.com/nikolai-in/HungerOverlayR/commit/06488ff523b57e5d88e53f1b2a6c8a4b910133ff))


### Other

- Initial commit ([`bc4daa9`](https://github.com/nikolai-in/HungerOverlayR/commit/bc4daa9542b5575c98fef821b559a430572ce794))

<!-- generated by git-cliff -->
