# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [v0.3.0] - 2026-12-15

### Features

- Set up git-cliff changelogs for repo and releases ([`1853732`](https://github.com/nikolai-in/HungerOverlayR/commit/1853732e9d914b64557fe167d8a034618f7c2490))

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
