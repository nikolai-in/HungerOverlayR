// Supervisor worker: owns the frame-processing loop (grid scans,
// map tracking, Teach collection triggers) on its own thread.
// Split out of live_capture.rs; see that module for the public API.

use super::hover_teach::*;
use super::marker_images::*;
use super::video::run_video_replay;
use super::*;

pub(crate) struct Supervisor {
    pub(crate) title: String,
    pub(crate) data_dir: PathBuf,
    pub(crate) enabled: bool,
    pub(crate) config: Option<LiveBadgeConfig>,
    pub(crate) index: Option<IconIndex>,
    pub(crate) recogniser: Option<Recogniser>,
    /// Teach inbox store for unrecognised-icon collection.
    pub(crate) learn: LearnStore,
    /// Unknown cell key -> consecutive scans seen (u8::MAX = collected).
    pub(crate) collect_seen: HashMap<String, u8>,
    /// Hover-OCR state: attempted cell keys, last OCR time, lazy titles.
    pub(crate) hover_attempted: HashMap<String, Instant>,
    pub(crate) last_hover_ocr: Option<Instant>,
    /// Last OCR read per cell key (path + time); a name must be read
    /// twice in a row before it teaches/suggests (stability check).
    pub(crate) hover_reads: HashMap<String, (String, Instant)>,
    /// Hover reads waiting for the resting (unhighlighted) crop.
    pub(crate) pending_teach: Vec<PendingTeach>,
    pub(crate) item_titles: Option<Vec<(String, String)>>,
    pub(crate) capture_control: Option<CaptureHandle>,
    pub(crate) game_window: Option<GameWindow>,
    pub(crate) game_in_front: bool,
    pub(crate) front_candidate: Option<(bool, Instant)>,
    pub(crate) last_frame_at: Option<Instant>,
    /// Last grid search (full relayout or region search); drives the
    /// video-replay 1 s cadence and the live 10 s safety relayout.
    pub(crate) last_relayout: Option<Instant>,
    /// Scan throttle state (upstream scanDue): focused scans run at most
    /// every 100 ms while a menu is open, closed-world checks every
    /// 200 ms, background scans ~1/s. `None` = scan immediately.
    pub(crate) last_scan_at: Option<Instant>,
    pub(crate) inventory_open: bool,
    /// Change-detection state for region relayouts (upstream capture.js):
    /// luma samples at the last grid search / last check, and when the
    /// last check ran.
    pub(crate) luma_baseline: Option<Vec<u8>>,
    pub(crate) luma_previous: Option<Vec<u8>>,
    pub(crate) last_luma_check: Option<Instant>,
    pub(crate) last_start_attempt: Instant,
    pub(crate) video_path: Option<PathBuf>,
    pub(crate) video_stop: Option<Arc<AtomicBool>>,
    pub(crate) video_thread: Option<thread::JoinHandle<()>>,
    pub(crate) video_finished: bool,
    pub(crate) preview_generation: u64,
    pub(crate) preview: Arc<Mutex<Option<PreviewSnapshot>>>,
    pub(crate) video_control: Arc<Mutex<VideoControlInner>>,
    pub(crate) map_tracker: Option<MapTracker>,
    pub(crate) map_prepared: Option<BTreeMap<String, PreparedMap>>,
    pub(crate) map_data: Option<crate::quest_markers::QuestMarkersData>,
    pub(crate) map_load_rx: Option<
        mpsc::Receiver<(
            crate::quest_markers::QuestMarkersData,
            BTreeMap<String, PreparedMap>,
        )>,
    >,
    pub(crate) map_load_done: bool,
    pub(crate) map_was_open: bool,
    /// Last known player position + map slug for the quick map:
    /// (slug, map x, map y). Seeded from the fresh-open centre only
    /// when unknown for the map; the red player-marker detection is
    /// authoritative while the map is open.
    pub(crate) last_map_view: Option<(String, f64, f64)>,
    /// Uncorroborated player-marker candidate (slug, x, y).
    pub(crate) player_candidate: Option<(String, f64, f64)>,
    pub(crate) last_player_detect: Option<Instant>,
    /// Decoded marker thumbnails by site path (also caches failures):
    /// decoding the same item image on every frame was pure waste.
    pub(crate) marker_image_cache: MarkerImageCache,
    /// Resolved quest-marker image paths by (quest, sources, label) key:
    /// `quest_group_image` scans every item, so it runs once per distinct
    /// marker group, not per frame.
    pub(crate) quest_image_cache: QuestImageCache,
    pub(crate) quest_slug_cache: QuestSlugCache,
    pub(crate) tx: mpsc::SyncSender<LiveMessage>,
    pub(crate) status: Arc<Mutex<LiveCaptureStatus>>,
    pub(crate) controller: Arc<Mutex<MarkerController>>,
    /// Supervisor-owned debug accumulator, published to `debug_tx`.
    pub(crate) dbg: DebugStats,
    pub(crate) debug_tx: Arc<Mutex<DebugStats>>,
    /// Last timeout-branch debug publish (throttled to 4/s so an
    /// idle supervisor doesn't clone the cell list 60×/s).
    pub(crate) last_debug_publish: Option<Instant>,
    /// Capture forward interval shared with the frame handler
    /// (Settings → Capture rate; live-changeable).
    pub(crate) forward_interval_ms: Arc<AtomicU64>,
}

impl Supervisor {
    pub(crate) fn run(&mut self, rx: mpsc::Receiver<LiveMessage>, cmd_rx: mpsc::Receiver<LiveCaptureCommand>) {
        loop {
            while let Ok(command) = cmd_rx.try_recv() {
                self.handle_command(command);
            }
            self.poll_map_load();
            let message = match rx.recv_timeout(Duration::from_millis(16)) {
                Ok(message) => message,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if self.enabled
                        && self.capture_control.is_none()
                        && (self.config.is_some() || self.video_path.is_some())
                    {
                        self.try_start_capture();
                    }
                    if self.enabled {
                        self.check_stall();
                    }
                    if self
                        .last_debug_publish
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(250))
                    {
                        self.last_debug_publish = Some(Instant::now());
                        self.publish_debug();
                    }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };

            match message {
                LiveMessage::Closed => self.handle_closed(),
                LiveMessage::Frame(frame) => {
                    let mut latest = frame;
                    while let Ok(next) = rx.try_recv() {
                        match next {
                            LiveMessage::Frame(frame) => latest = frame,
                            LiveMessage::Closed => self.handle_closed(),
                        }
                    }
                    if self.enabled {
                        // A panic in frame processing (vision edge
                        // cases, bad index data) must not silently
                        // kill marking for the rest of the session:
                        // log it, reset the stateful trackers, and
                        // keep going (they rebuild on next frames).
                        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            self.process_frame(latest)
                        }))
                        .is_err();
                        if failed {
                            eprintln!(
                                "live capture: frame processing panicked; resetting recognition state"
                            );
                            self.recogniser = None;
                            self.map_tracker = None;
                            self.inventory_open = false;
                            self.map_was_open = false;
                            self.controller
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .clear();
                            self.set_status(
                                true,
                                true,
                                "Recovered from a processing error; recognition restarted",
                            );
                            self.publish_debug();
                        }
                    }
                }
            }
        }
    }

    fn handle_command(&mut self, command: LiveCaptureCommand) {
        match command {
            LiveCaptureCommand::Enable => {
                self.enabled = true;
                self.video_finished = false;
                // Start loading map pictures now, in the background, rather
                // than on the first map-open frame.
                self.ensure_maps();
                self.controller
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .set_enabled(true);
                self.ensure_index();
                if self.index.is_some() {
                    self.recogniser.get_or_insert_with(|| Recogniser::new(600));
                    if self.capture_control.is_none() {
                        self.try_start_capture();
                    }
                }
            }
            LiveCaptureCommand::Disable => {
                self.enabled = false;
                self.stop_capture();
                let mut controller = self.controller.lock().unwrap_or_else(|e| e.into_inner());
                controller.set_enabled(false);
                controller.clear();
                drop(controller);
                self.set_status(false, false, "In-game markers off");
            }
            LiveCaptureCommand::SetWindowTitle(title) => {
                if self.video_path.is_some() {
                    return; // window titles are meaningless in video replay mode
                }
                self.title = title;
                if self.enabled {
                    self.stop_capture();
                    self.try_start_capture();
                }
            }
            LiveCaptureCommand::SetConfig(config) => {
                self.config = Some(*config);
                if self.enabled && self.capture_control.is_none() {
                    self.ensure_index();
                    if self.index.is_some() {
                        self.recogniser.get_or_insert_with(|| Recogniser::new(600));
                        self.try_start_capture();
                    }
                }
            }
            LiveCaptureCommand::ReloadIndex => {
                self.index = None;
                self.ensure_index();
                // Fresh recogniser: its cache would otherwise keep
                // returning pre-teach Unknown results for taught cells.
                self.recogniser = None;
                if self.index.is_some() {
                    self.recogniser = Some(Recogniser::new(600));
                }
            }
            LiveCaptureCommand::SeedMapView(pos) => {
                self.last_map_view = pos;
                self.player_candidate = None;
            }
            LiveCaptureCommand::SetDataDir(dir) => {
                self.data_dir = dir.clone();
                self.learn = LearnStore::new(&dir);
                self.index = None;
                self.recogniser = None;
                self.map_data = None;
                self.map_prepared = None;
                self.map_load_rx = None;
                self.map_load_done = false;
                self.item_titles = None;
                self.marker_image_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clear();
                self.quest_image_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clear();
                self.quest_slug_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clear();
                if self.enabled {
                    self.ensure_maps();
                    self.ensure_index();
                    if self.index.is_some() {
                        self.recogniser.get_or_insert_with(|| Recogniser::new(600));
                    }
                }
            }
        }
    }

    fn ensure_index(&mut self) {
        if self.index.is_none() {
            match load_icon_index(&self.data_dir) {
                Some(mut index) => {
                    augment_learned(&mut index, &self.data_dir);
                    self.index = Some(index);
                }
                None => {
                    self.set_status(
                        self.enabled,
                        false,
                        "Icon index missing: data/icon-index.json not found",
                    );
                }
            }
        }
    }

    fn try_start_capture(&mut self) {
        if self.capture_control.is_some() {
            return;
        }
        if self.last_start_attempt.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.last_start_attempt = Instant::now();
        if self.video_path.is_some() {
            self.start_video_source();
            return;
        }
        match start_window_capture(&self.title, &self.tx, &self.forward_interval_ms) {
            Some((control, window)) => {
                self.capture_control = Some(control);
                self.game_window = Some(window);
                self.set_status(true, true, "Watching game window for inventory markers...");
            }
            None => {
                self.set_status(
                    true,
                    false,
                    format!("Looking for the game window titled \"{}\"...", self.title),
                );
            }
        }
    }

    fn start_video_source(&mut self) {
        if self.video_thread.is_some() || self.video_finished {
            return;
        }
        let Some(video_path) = self.video_path.clone() else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let tx = self.tx.clone();
        let control = Arc::clone(&self.video_control);
        match thread::Builder::new()
            .name("hunger-overlay-video-replay".to_string())
            .spawn(move || run_video_replay(video_path, tx, thread_stop, control))
        {
            Ok(handle) => {
                self.video_stop = Some(stop);
                self.video_thread = Some(handle);
                self.set_status(
                    true,
                    true,
                    format!(
                        "Replaying video {} ...",
                        self.video_path.as_ref().unwrap().display()
                    ),
                );
            }
            Err(_) => self.set_status(true, false, "Couldn't start the video replay thread."),
        }
    }

    fn stop_capture(&mut self) {
        *self.preview.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if let Some(stop) = self.video_stop.take() {
            stop.store(true, Ordering::SeqCst);
        }
        if let Some(handle) = self.video_thread.take() {
            let _ = handle.join();
        }
        #[cfg(windows)]
        if let Some(control) = self.capture_control.take() {
            let _ = control.stop();
        }
        #[cfg(not(windows))]
        {
            self.capture_control = None;
        }
        self.game_window = None;
    }

    fn handle_closed(&mut self) {
        // The capture session ended (game closed, window destroyed, or the
        // session was invalidated). Drop the dead control so the retry loop
        // in run() starts a fresh session.
        self.dbg.map_open = false;
        self.map_was_open = false;
        self.stop_capture();
        self.last_frame_at = None;
        self.front_candidate = None;
        self.controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        if self.video_path.is_some() {
            // Replay ended (or ffmpeg failed): don't let the retry loop
            // restart it until the user toggles markers off/on again.
            self.video_finished = true;
            if self.enabled {
                self.set_status(true, false, "Video replay finished.");
            }
            return;
        }
        if self.enabled {
            self.last_start_attempt = Instant::now() - Duration::from_secs(3);
            self.set_status(
                true,
                false,
                format!("Looking for the game window titled \"{}\"...", self.title),
            );
        }
    }

    fn check_stall(&mut self) {
        if self.video_path.is_some() {
            // A paused (or between-passes) replay is not a minimised game:
            // EOF/failure arrives as LiveMessage::Closed instead.
            return;
        }
        let Some(last) = self.last_frame_at else {
            return;
        };
        if last.elapsed() < Duration::from_secs(2) {
            return;
        }
        // Frames stopped (game minimised or not drawing): take stale badges
        // off screen, but keep the session; it resumes when drawing does.
        {
            let mut controller = self.controller.lock().unwrap_or_else(|e| e.into_inner());
            if controller.frame().is_some() {
                controller.clear();
                drop(controller);
                self.set_status(true, true, "Game minimised or not drawing; waiting...");
            }
        }
        if last.elapsed() >= Duration::from_secs(10) && self.capture_control.is_some() {
            // Long stall: if the game window is gone entirely, end the
            // session so the search for a (new) window can begin.
            if !crate::platform::find_window_title(&self.title) {
                self.stop_capture();
                self.last_frame_at = None;
                self.set_status(
                    true,
                    false,
                    format!("Looking for the game window titled \"{}\"...", self.title),
                );
            }
        }
    }

    /// Start loading quest-marker data + prepared grey map pictures on a
    /// background thread (decoding 4096px WebPs synchronously here froze
    /// frame processing — and, via the old bounded command channel, the UI
    /// thread too). Completion is picked up by `poll_map_load`.
    fn ensure_maps(&mut self) {
        if self.map_data.is_some() || self.map_load_rx.is_some() || self.map_load_done {
            return;
        }
        let data_dir = self.data_dir.clone();
        let (tx, rx) = mpsc::channel();
        self.map_load_rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(load_maps(&data_dir));
        });
    }

    fn poll_map_load(&mut self) {
        let Some(rx) = &self.map_load_rx else {
            return;
        };
        match rx.try_recv() {
            Ok((data, prepared)) => {
                self.map_load_rx = None;
                self.map_load_done = true;
                if !prepared.is_empty() {
                    self.map_data = Some(data);
                    self.map_prepared = Some(prepared);
                    self.map_tracker = Some(MapTracker::default());
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.map_load_rx = None;
                self.map_load_done = true;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    /// In-game map screen handling (inventory closed): track the map in the
    /// frame and publish quest/pin markers at screen positions. Returns
    /// `true` when the map is open (markers published or locating), `false`
    /// when the map is closed (caller falls back to the idle clear).
    fn process_map_frame(&mut self, frame: &Arc<OwnedFrame>, inputs: &MapFrameInputs) -> bool {
        self.ensure_maps();
        self.poll_map_load();
        let marker_image_cache = Arc::clone(&self.marker_image_cache);
        let quest_image_cache = Arc::clone(&self.quest_image_cache);
        let quest_slug_cache = Arc::clone(&self.quest_slug_cache);
        let pinned = &inputs.pinned_quests;
        let tracked = &inputs.tracked_quests;
        let done = &inputs.done_quests;
        let pins = &inputs.map_pins;
        let min_chance = inputs.min_chance;
        let hidden_items = &inputs.hidden_items;
        let marker_opacity = inputs.marker_opacity;
        let obj_done = &inputs.obj_done;
        let legend_position = inputs.legend_position;
        let hidden: std::collections::HashSet<&str> =
            hidden_items.iter().map(String::as_str).collect();
        // Cheap closed check first, at native resolution: the help-box
        // correlation only samples that corner (upstream's boxOpen), so a
        // closed map costs a few thousand samples instead of a full-frame
        // 720p downscale on every idle frame.
        {
            let full = VisionFrame::new(&frame.data, frame.width, frame.height);
            if !crate::vision::map_screen::map_screen_open(&full).open {
                self.map_was_open = false;
                if let Some(tracker) = self.map_tracker.as_mut() {
                    tracker.reset();
                }
                return false;
            }
        }
        let (slug, transform, quests_out, player_pos) = {
            let (tracker, prepared, data) = match (
                self.map_tracker.as_mut(),
                self.map_prepared.as_ref(),
                self.map_data.as_ref(),
            ) {
                (Some(t), Some(p), Some(d)) => (t, p, d),
                _ => return false,
            };
            // Track at ~540p (upstream uses 360p; 720p identifying proved
            // slow enough to notice): scale the transform back to full
            // frame below.
            let (small_data, small_w, small_h) = if frame.height > 540 {
                downscale_rgba(&frame.data, frame.width, frame.height, 540)
            } else {
                (frame.data.clone(), frame.width, frame.height)
            };
            let (scale_x, scale_y) = (
                frame.width as f64 / small_w.max(1) as f64,
                frame.height as f64 / small_h.max(1) as f64,
            );
            let vision = VisionFrame::new(&small_data, small_w, small_h);
            let step = tracker.step(&vision, prepared);
            let (slug, transform) = match step {
                TrackStep::Closed => {
                    self.map_was_open = false;
                    self.dbg.map_open = false;
                    self.dbg.map_slug = None;
                    self.dbg.map_markers = 0;
                    return false;
                }
                TrackStep::Lost { slug } => {
                    self.map_was_open = true;
                    self.dbg.map_open = true;
                    self.dbg.map_slug = slug;
                    self.clear_or_quickmap(
                        frame.width as i32,
                        frame.height as i32,
                        pinned,
                        tracked,
                        done,
                        pins,
                        min_chance,
                        hidden_items,
                        obj_done,
                    );
                    self.set_status(true, true, "In-game map open, locating...");
                    return true;
                }
                TrackStep::Open { slug, transform } => {
                    self.map_was_open = true;
                    let scaled = crate::vision::map_locate::MapTransform {
                        s: transform.s * scale_y,
                        ox: transform.ox * scale_x,
                        oy: transform.oy * scale_y,
                        score: transform.score,
                    };
                    // Seed a quick-map position only when none is known
                    // for this map (frame centre, assuming a
                    // player-centred open). The red player-marker
                    // detection below overrides it on the same frame
                    // when it succeeds.
                    let needs_seed = self.last_map_view.is_none()
                        || self
                            .last_map_view
                            .as_ref()
                            .is_some_and(|(known, _, _)| known != &slug);
                    if needs_seed && scaled.s > 0.0 {
                        self.last_map_view = Some((
                            slug.clone(),
                            (frame.width as f64 / 2.0 - scaled.ox) / scaled.s,
                            (frame.height as f64 / 2.0 - scaled.oy) / scaled.s,
                        ));
                    }
                    (slug, scaled)
                }
            };
            // Map Pin groups first (small coloured dots, number 0; each
            // pin coloured by its list position), quest markers on top —
            // same ordering as upstream questOverlay.
            let mut out: Vec<QuestMarker> = Vec::new();
            for g in crate::quest_markers::pinned_for(data, &slug, pins, min_chance, 60.0) {
                // Disabled (hidden) item pins draw nothing.
                if let Some(item_slug) = g.pin.strip_prefix("item:") {
                    if hidden.contains(item_slug) {
                        continue;
                    }
                }
                let (x, y) = to_screen(&transform, g.x, g.y);
                let image_rgba = g
                    .img
                    .as_deref()
                    .and_then(|p| cached_marker_image(&marker_image_cache, &self.data_dir, p));
                out.push(QuestMarker {
                    number: 0,
                    frame_x: x.round() as i32,
                    frame_y: y.round() as i32,
                    label: g.label.clone(),
                    count: g.spots.len() as i32,
                    image_rgba,
                    dimmed: false,
                    pin_idx: pins.iter().position(|p| p == &g.pin).unwrap_or(0),
                });
            }
            let numbered = crate::quest_markers::active_quests(Some(data), pinned, tracked, done);
            for g in crate::quest_markers::markers_for(
                data, &slug, &numbered, min_chance, 120.0, obj_done,
            ) {
                let (x, y) = to_screen(&transform, g.x, g.y);
                let label = crate::quest_markers::quest_group_label(data, &g);
                // Per-item disable (e.g. already collected): skip groups
                // whose resolved item slug is hidden.
                if !hidden.is_empty() {
                    if let Some(item_slug) = cached_quest_slug(&quest_slug_cache, data, &g, &label)
                    {
                        if hidden.contains(item_slug.as_str()) {
                            continue;
                        }
                    }
                }
                // Image for the toggle: the objective's actual item (never
                // the container the spot came from).
                let image_rgba = cached_quest_marker_image(
                    &quest_image_cache,
                    &marker_image_cache,
                    &self.data_dir,
                    data,
                    &g,
                    &label,
                );
                out.push(QuestMarker {
                    number: g.n as i32,
                    frame_x: x.round() as i32,
                    frame_y: y.round() as i32,
                    label,
                    count: g.spots.len() as i32,
                    image_rgba,
                    dimmed: g.dimmed,
                    pin_idx: 0,
                });
            }
            // Player position from the red triangle marker on the map
            // (our own markers excluded by proximity). Full resolution:
            // at tracking scale the triangle dilutes into parchment.
            let exclude: Vec<(i32, i32)> = out.iter().map(|q| (q.frame_x, q.frame_y)).collect();
            let player_pos = if self
                .last_player_detect
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(100))
            {
                self.last_player_detect = Some(Instant::now());
                detect_player_marker(&frame.data, frame.width, frame.height, &transform, &exclude)
            } else {
                None
            };
            (slug, transform, out, player_pos)
        };
        // Detected marker overrides the seed estimate. Near the known
        // origin it applies immediately; a far jump needs a second
        // agreeing detection (guards against stray red clusters).
        if let Some((px, py)) = player_pos {
            let near_known = self.last_map_view.as_ref().is_some_and(|(s, lx, ly)| {
                s == &slug && (px - lx).abs() < 600.0 && (py - ly).abs() < 600.0
            });
            let corroborated = self.player_candidate.as_ref().is_some_and(|(s, cx, cy)| {
                s == &slug && (px - cx).abs() < 120.0 && (py - cy).abs() < 120.0
            });
            if near_known || corroborated {
                self.last_map_view = Some((slug.clone(), px, py));
                self.player_candidate = None;
            } else {
                self.player_candidate = Some((slug.clone(), px, py));
            }
        }
        self.dbg.map_open = true;
        self.dbg.map_slug = Some(slug.clone());
        self.dbg.map_score = transform.score;
        self.dbg.map_scale = transform.s;
        self.dbg.map_markers = quests_out.len();
        self.dbg.player_found_recently = player_pos.is_some();
        let _ = (slug, transform);
        let count = quests_out.iter().filter(|q| q.number > 0).count();
        self.controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .publish(MarkerFrame {
                width: frame.width as i32,
                height: frame.height as i32,
                badges: Vec::new(),
                quests: quests_out,
                show_legends: inputs.show_legends,
                show_marker_images: inputs.show_images,
                marker_opacity,
                legend_position,
                badge_style: inputs.badge_style.clone(),
            });
        let message = if self.video_path.is_some() {
            format!("Video replay · map open · {count} quest markers")
        } else {
            format!("In-game map · {count} quest markers")
        };
        self.set_status(true, true, message);
        true
    }

    /// Clear the marker layer. (The quick map no longer travels
    /// through marker frames: it renders as the canvas loose-map
    /// picture, driven by the hold/toggle state in the UI loop.)
    #[allow(clippy::too_many_arguments, unused_variables)]
    fn clear_or_quickmap(
        &self,
        width: i32,
        height: i32,
        pinned: &[String],
        tracked: &[String],
        done: &[String],
        pins: &[String],
        min_chance: f64,
        hidden: &[String],
        obj_done: &[String],
    ) {
        self.controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    fn process_frame(&mut self, frame: OwnedFrame) {
        let started = Instant::now();
        self.process_frame_inner(frame);
        self.dbg.frames_processed += 1;
        self.dbg.last_process_ms = started.elapsed().as_secs_f64() * 1000.0;
        self.last_debug_publish = Some(Instant::now());
        self.publish_debug();
    }

    fn process_frame_inner(&mut self, frame: OwnedFrame) {
        let frame = Arc::new(frame);
        self.last_frame_at = Some(Instant::now());
        self.dbg.frame_width = frame.width;
        self.dbg.frame_height = frame.height;
        let (Some(index), Some(recogniser)) = (self.index.as_ref(), self.recogniser.as_mut())
        else {
            return;
        };
        let default_config;
        let config = match self.config.as_ref() {
            Some(config) => config,
            // Video replay without a quest database should still run the
            // recogniser (and report what it sees) with an empty badge set.
            None if self.video_path.is_some() => {
                default_config = LiveBadgeConfig {
                    badges: BTreeMap::new(),
                    kinds: MarkerKinds::default(),
                    ..Default::default()
                };
                &default_config
            }
            None => return,
        };
        if frame.data.len() < frame.width.saturating_mul(frame.height).saturating_mul(4) {
            return;
        }

        // Focus state, mirroring the Electron original: our own windows in
        // front don't count (the watcher leaves the state as it was), and a
        // change must persist briefly before it flips anything, so a single
        // flapping frame can't flash the marker layer on and off.
        #[cfg(windows)]
        let raw_in_front: Option<bool> = self.game_window.as_ref().and_then(|window| {
            let foreground = windows_capture::window::Window::foreground().ok()?;
            if &foreground == window {
                Some(true)
            } else if foreground.process_id().ok() == Some(std::process::id()) {
                None
            } else {
                Some(false)
            }
        });
        #[cfg(not(windows))]
        let raw_in_front: Option<bool> = Some(true);

        if let Some(raw) = raw_in_front {
            if raw == self.game_in_front {
                self.front_candidate = None;
            } else {
                let sustained = match self.front_candidate {
                    Some((candidate, since)) if candidate == raw => {
                        since.elapsed() >= Duration::from_millis(250)
                    }
                    _ => {
                        self.front_candidate = Some((raw, Instant::now()));
                        false
                    }
                };
                if sustained {
                    self.game_in_front = raw;
                    self.front_candidate = None;
                    if raw {
                        // Back in front: scan immediately, don't let the
                        // background throttle delay the first frame.
                        self.last_scan_at = None;
                    }
                }
            }
        }
        let foreground = self.game_in_front;

        {
            let mut controller = self.controller.lock().unwrap_or_else(|e| e.into_inner());
            controller.suppress(!foreground);
        }
        if !foreground {
            // Upstream scanDue: ~1 scan/s in the background, frames in
            // between are skipped unread (here: after the cheap focus
            // check above, before any scanning or status churn).
            if self.video_path.is_none()
                && self
                    .last_scan_at
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(950))
            {
                return;
            }
            self.last_scan_at = Some(Instant::now());
            self.set_status(true, true, "Waiting for the game window to be in front...");
            return;
        }

        // Fast path while the in-game map is open: skip the (expensive)
        // inventory recogniser entirely. A cheap native-res help-box
        // template check detects the map closing within one frame, so
        // markers clear immediately instead of lingering through a full
        // recogniser+locate cycle.
        if self.map_was_open {
            // Native-res help-box check (samples only that corner);
            // `process_map_frame` downscales only once the map is open.
            let full = VisionFrame::new(&frame.data, frame.width, frame.height);
            if !crate::vision::map_screen::map_screen_open(&full).open {
                self.map_was_open = false;
                self.dbg.map_open = false;
                self.dbg.map_markers = 0;
                if let Some(tracker) = self.map_tracker.as_mut() {
                    tracker.reset();
                }
                self.clear_or_quickmap(
                    frame.width as i32,
                    frame.height as i32,
                    &config.pinned_quests,
                    &config.tracked_quests,
                    &config.done_quests,
                    &config.map_pins,
                    config.min_chance,
                    &config.hidden_items,
                    &config.obj_done,
                );
                self.set_status(true, true, "Watching game window for inventory markers...");
                return;
            }
            let map_inputs = MapFrameInputs::from_config(config);
            let map_started = Instant::now();
            let map_handled = self.process_map_frame(&frame, &map_inputs);
            self.dbg.last_map_ms = map_started.elapsed().as_secs_f64() * 1000.0;
            self.dbg.map_open = map_handled || self.map_was_open;
            if !map_handled {
                // Maps not ready yet, or the map closed between the check
                // above and tracking proper: clear and resume next frame.
                self.map_was_open = false;
                self.clear_or_quickmap(
                    frame.width as i32,
                    frame.height as i32,
                    &map_inputs.pinned_quests,
                    &map_inputs.tracked_quests,
                    &map_inputs.done_quests,
                    &map_inputs.map_pins,
                    map_inputs.min_chance,
                    &map_inputs.hidden_items,
                    &map_inputs.obj_done,
                );
            }
            return;
        }

        // Scan-rate cap (upstream runs its capture stream at a fixed 5 fps;
        // we drain frames at capture rate, so throttle explicitly): while
        // a menu is open, scan at most every 100 ms; closed-world checks
        // every 200 ms. The map fast path above is exempt (close latency),
        // and video replay keeps its frame-for-frame behaviour.
        if self.video_path.is_none() {
            let interval = if self.inventory_open {
                Duration::from_millis(100)
            } else {
                Duration::from_millis(200)
            };
            if self.last_scan_at.is_some_and(|t| t.elapsed() < interval) {
                return;
            }
        }
        self.last_scan_at = Some(Instant::now());

        let vision_frame = VisionFrame::new(&frame.data, frame.width, frame.height);
        // Grid-search strategy, ported from upstream capture.js: sparse
        // luma samples (every 100 ms) are compared with the baseline taken
        // at the last grid search; a search runs only once the screen has
        // held still between two checks (settled — not while a container
        // opens or a tooltip follows the mouse), and then only in a crop
        // around the change (full relayout when most of the frame changed
        // or nothing matches the baseline). Between searches the layout
        // is reused and cells are re-read through the content cache.
        // A 10 s safety relayout covers anything the samples missed.
        let mut relayout = false;
        let mut region: Option<PartialRegion> = None;
        let mut fresh_samples: Option<Vec<u8>> = None;
        if self.video_path.is_some() {
            // Replay: keep the simple 1 s full-search cadence.
            relayout = self
                .last_relayout
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
        } else if !self.inventory_open {
            // First scan of a newly opened menu (the layout was cleared
            // while closed): search the whole frame.
            relayout = true;
        } else {
            let due_check = self
                .last_luma_check
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(100));
            if due_check {
                self.last_luma_check = Some(Instant::now());
                let samples = luma_samples(&frame);
                let (share, changed) = changed_area(
                    &samples,
                    self.luma_baseline.as_deref(),
                    frame.width,
                    frame.height,
                );
                let settled = self
                    .luma_previous
                    .as_ref()
                    .is_some_and(|p| changed_share(&samples, p) < 0.002);
                self.luma_previous = Some(samples.clone());
                fresh_samples = Some(samples);
                let whole = changed.is_some_and(|b| {
                    (b.w * b.h) as f64 > (frame.width * frame.height) as f64 * 0.4
                });
                // Scrolling never "settles", so a sustained large change
                // (a scroll/container opening in progress) forces a search
                // at most every 500 ms instead of waiting for stillness:
                // badges re-match mid-scroll rather than vanishing until
                // the scroll ends. Small changes (tooltip following the
                // mouse) still wait for settle.
                let scrolling = share >= 0.01
                    && self
                        .last_relayout
                        .is_some_and(|t| t.elapsed() >= Duration::from_millis(500));
                let ready = settled || scrolling;
                if share >= 1.0 || (ready && whole) {
                    relayout = true;
                } else if ready && share >= 0.002 {
                    if let Some(b) = changed {
                        // A cell and a bit of margin, so cells crossing the
                        // edge of the changed box are searched whole.
                        let m = ((frame.height as f64 / 1440.0) * 140.0).round() as usize;
                        let x = b.x.saturating_sub(m);
                        let y = b.y.saturating_sub(m);
                        let x1 = (b.x + b.w + m).min(frame.width);
                        let y1 = (b.y + b.h + m).min(frame.height);
                        region = Some(PartialRegion {
                            crop: RegionRect {
                                x,
                                y,
                                w: x1 - x,
                                h: y1 - y,
                            },
                            changed: b,
                        });
                    }
                }
            }
            if region.is_none()
                && !relayout
                && self
                    .last_relayout
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(10))
            {
                relayout = true;
            }
        }
        let searched = relayout || region.is_some();
        let scan_started = Instant::now();
        let result = recogniser.recognise(&vision_frame, index, false, relayout, region);
        self.dbg.last_scan_ms = scan_started.elapsed().as_secs_f64() * 1000.0;
        self.dbg.scans += 1;
        if relayout {
            self.dbg.relayouts += 1;
        }
        if region.is_some() {
            self.dbg.region_searches += 1;
        }
        let taken = recogniser.take_stats();
        self.dbg.recogniser_matched += taken.matched as u64;
        self.dbg.recogniser_reused += taken.reused as u64;
        self.dbg.recogniser_waited += taken.waited as u64;
        self.dbg.inventory_open = result.open;
        self.dbg.menu_sides = result.screen.sides;
        self.dbg.cells_item = result
            .cells
            .iter()
            .filter(|c| c.status == CellStatus::Item)
            .count();
        self.dbg.cells_shared = result
            .cells
            .iter()
            .filter(|c| c.status == CellStatus::Shared)
            .count();
        self.dbg.cells_unknown = result
            .cells
            .iter()
            .filter(|c| c.status == CellStatus::Unknown)
            .count();
        self.dbg.cells_empty = result
            .cells
            .iter()
            .filter(|c| c.status == CellStatus::Empty)
            .count();
        self.dbg.cells_pending = result
            .cells
            .iter()
            .filter(|c| c.status == CellStatus::Pending)
            .count();
        self.dbg.cells = result.cells.iter().take(400).map(debug_cell).collect();
        if searched {
            self.last_relayout = Some(Instant::now());
            if self.video_path.is_none() {
                self.luma_baseline =
                    Some(fresh_samples.take().unwrap_or_else(|| luma_samples(&frame)));
                self.last_luma_check = Some(Instant::now());
            }
        }
        if result.open {
            self.inventory_open = true;
        } else {
            self.inventory_open = false;
            self.luma_baseline = None;
            self.luma_previous = None;
            self.last_luma_check = None;
        }
        // Teach collection: crops of cells nobody could name, once they
        // have held still for a few scans (upstream capture.js). Wide
        // cells are included (upstream skips them): the square icon-box
        // crop fingerprints consistently with the square sampling the
        // matcher uses, which is how weapon slots become teachable.
        if result.open && config.collect_unknowns {
            // `result.open` is the menu_open back-button-box check: it
            // covers every inventory-like screen (inventory, stash,
            // workbench, loot containers…), not just one of them. The
            // cursor position lets collection skip highlighted cells.
            let cursor = self
                .game_window
                .as_ref()
                .and_then(|w| cursor_in_game_frame(w, frame.width, frame.height));
            let taught = collect_unknowns(
                &mut self.learn,
                &mut self.collect_seen,
                &mut self.pending_teach,
                cursor,
                &frame,
                &result.cells,
            );
            if !taught.is_empty() {
                if let Some(mut idx) = load_icon_index(&self.data_dir) {
                    augment_learned(&mut idx, &self.data_dir);
                    self.index = Some(idx);
                    self.recogniser = Some(Recogniser::new(600));
                }
                if hover_perf_enabled() {
                    eprintln!("[hover-ocr] applied pending teaches: {taught:?}");
                }
            }
        }
        if result.open && config.hover_ocr_teach && self.video_path.is_none() {
            maybe_hover_ocr_teach(
                &mut self.learn,
                &mut self.hover_attempted,
                &mut self.last_hover_ocr,
                &mut self.hover_reads,
                &mut self.pending_teach,
                &mut self.item_titles,
                &mut self.index,
                &mut self.recogniser,
                &self.data_dir,
                self.game_window.as_ref(),
                &frame,
                &result.cells,
            );
        }
        if self.video_path.is_some() {
            // Build the preview snapshot from disjoint field accesses so it
            // can happen while `index`/`recogniser`/`config` borrows are live.
            self.preview_generation += 1;
            let snapshot = PreviewSnapshot {
                frame: Arc::clone(&frame),
                generation: self.preview_generation,
                cells: result
                    .cells
                    .iter()
                    .map(|cell| PreviewCell {
                        x: cell.cell.x as i32,
                        y: cell.cell.y as i32,
                        w: cell.cell.w as i32,
                        h: cell.cell.h as i32,
                        recognised: matches!(cell.status, CellStatus::Item | CellStatus::Shared),
                    })
                    .collect(),
            };
            let preview_handle = Arc::clone(&self.preview);
            *preview_handle.lock().unwrap_or_else(|e| e.into_inner()) = Some(snapshot);
        }
        if !result.open {
            // Inventory closed: the in-game map may be open instead.
            let map_inputs = MapFrameInputs::from_config(config);
            let map_started = Instant::now();
            let map_handled = self.process_map_frame(&frame, &map_inputs);
            self.dbg.last_map_ms = map_started.elapsed().as_secs_f64() * 1000.0;
            self.dbg.map_open = map_handled || self.map_was_open;
            if map_handled {
                return;
            }
            self.clear_or_quickmap(
                frame.width as i32,
                frame.height as i32,
                &map_inputs.pinned_quests,
                &map_inputs.tracked_quests,
                &map_inputs.done_quests,
                &map_inputs.map_pins,
                map_inputs.min_chance,
                &map_inputs.hidden_items,
                &map_inputs.obj_done,
            );
            self.set_status(true, true, "Watching game window for inventory markers...");
            return;
        }

        // Badges from the currently published frame, by cell geometry: a
        // Pending cell (content changed, awaiting the two-scan debounce —
        // e.g. mid-scroll) keeps its previous badge instead of blinking
        // out until the new content settles and matches.
        let previous_badges: std::collections::HashMap<(i32, i32, i32, i32), ItemBadge> = self
            .controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .frame()
            .map(|f| {
                f.badges
                    .iter()
                    .map(|b| ((b.frame_x, b.frame_y, b.frame_w, b.frame_h), b.clone()))
                    .collect()
            })
            .unwrap_or_default();

        let mut badges = Vec::new();
        for cell in &result.cells {
            if cell.status == CellStatus::Pending {
                let key = (
                    cell.cell.x as i32,
                    cell.cell.y as i32,
                    cell.cell.w as i32,
                    cell.cell.h as i32,
                );
                if let Some(previous) = previous_badges.get(&key) {
                    badges.push(previous.clone());
                }
                continue;
            }
            if !matches!(cell.status, CellStatus::Item | CellStatus::Shared) {
                continue;
            }
            let paths: Vec<String> = cell.items.iter().map(|item| item.path.clone()).collect();
            if paths.is_empty() {
                continue;
            }
            let price = if config.show_item_prices {
                paths.iter().find_map(|p| config.prices.get(p).cloned())
            } else {
                None
            };
            let Some(resolved) = badge_for(&paths, &config.badges, &config.kinds) else {
                // No quest need for this cell: still show its sell
                // price as a price-only chip when prices are on.
                if let Some(price) = price {
                    badges.push(ItemBadge {
                        kind: BadgeKind::Price,
                        left: 0,
                        price: Some(price),
                        frame_x: cell.cell.x as i32,
                        frame_y: cell.cell.y as i32,
                        frame_w: cell.cell.w as i32,
                        frame_h: cell.cell.h as i32,
                    });
                }
                continue;
            };
            let kind = match resolved.kind.as_str() {
                "pinned" => BadgeKind::Pinned,
                "story" => BadgeKind::Story,
                "repeat" => BadgeKind::Repeat,
                _ => BadgeKind::Done,
            };
            let left = if kind == BadgeKind::Done {
                0
            } else {
                resolved
                    .text
                    .rsplit(' ')
                    .next()
                    .and_then(|s| s.parse::<i32>().ok())
                    .unwrap_or(0)
            };
            badges.push(ItemBadge {
                kind,
                left,
                price,
                frame_x: cell.cell.x as i32,
                frame_y: cell.cell.y as i32,
                frame_w: cell.cell.w as i32,
                frame_h: cell.cell.h as i32,
            });
        }

        let marker_frame = MarkerFrame {
            width: frame.width as i32,
            height: frame.height as i32,
            badges: badges.clone(),
            quests: Vec::new(),
            show_legends: config.show_legends,
            show_marker_images: config.show_marker_images,
            marker_opacity: config.marker_opacity,
            legend_position: config.legend_position,
            badge_style: config.badge_style.clone(),
        };
        self.dbg.badges_published = badges.len();
        self.controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .publish(marker_frame);
        let message = if self.video_path.is_some() {
            format!(
                "Video replay · {} cells · {} item badge{}",
                result.cells.len(),
                badges.len(),
                if badges.len() == 1 { "" } else { "s" }
            )
        } else {
            format!(
                "Watching game window · {} item badge{}",
                badges.len(),
                if badges.len() == 1 { "" } else { "s" }
            )
        };
        self.set_status(true, true, message);
    }

    fn set_status(&self, running: bool, game_found: bool, message: impl Into<String>) {
        let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
        status.running = running;
        status.game_found = game_found;
        status.message = message.into();
    }

    /// Refresh the cheap derived fields (ages, sizes, counters owned
    /// elsewhere) and publish a clone for the Debug window.
    fn publish_debug(&mut self) {
        let status = self
            .status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.dbg.enabled = self.enabled;
        self.dbg.game_found = status.game_found;
        self.dbg.status_message = status.message;
        self.dbg.last_frame_age_ms = self.last_frame_at.map(|t| t.elapsed().as_millis() as u64);
        self.dbg.index_icons = self.index.as_ref().map_or(0, |i| i.icons.len());
        self.dbg.index_built_at = self.index.as_ref().and_then(|i| i.built_at.clone());
        self.dbg.pending_teach = self.pending_teach.len();
        self.dbg.collect_tracked = self.collect_seen.len();
        self.dbg.hover_attempted = self.hover_attempted.len();
        self.dbg.maps_loaded = self.map_prepared.as_ref().map_or(0, |m| m.len());
        if let Some((slug, x, y)) = &self.last_map_view {
            self.dbg.player_slug = Some(slug.clone());
            self.dbg.player_x = *x;
            self.dbg.player_y = *y;
        } else {
            self.dbg.player_slug = None;
        }
        self.dbg.player_candidate = self.player_candidate.is_some();
        self.dbg.player_detect_age_ms = self
            .last_player_detect
            .map(|t| t.elapsed().as_millis() as u64);
        self.dbg.quick_map_active = self
            .config
            .as_ref()
            .is_some_and(|c| {
                c.quick_map_allowed && (c.quick_map_on || quick_hold_down(c.quick_map_hold_vk))
            });
        *self.debug_tx.lock().unwrap_or_else(|e| e.into_inner()) = self.dbg.clone();
    }
}


/// Sparse brightness samples of a frame (every 24 px), to tell cheaply
/// whether — and where — the screen changed. Port of upstream
/// scan.js `lumaSamples`.
pub(crate) fn luma_samples(frame: &OwnedFrame) -> Vec<u8> {
    const STEP: usize = 24;
    let (width, height) = (frame.width, frame.height);
    let mut out = Vec::with_capacity((width / STEP + 1) * (height / STEP + 1));
    let mut y = STEP / 2;
    while y < height {
        let mut x = STEP / 2;
        while x < width {
            let p = (y * width + x) * 4;
            let grey = if p + 2 < frame.data.len() {
                let r = frame.data[p] as u32;
                let g = frame.data[p + 1] as u32;
                let b = frame.data[p + 2] as u32;
                ((r * 77 + g * 150 + b * 29) >> 8) as u8
            } else {
                0
            };
            out.push(grey);
            x += STEP;
        }
        y += STEP;
    }
    out
}

/// Share of samples differing by more than `by` levels, and the rectangle
/// (frame pixels) around them. Port of upstream scan.js `changedArea` /
/// `changedShare`: sizes differing (or no baseline) reports share 1.
pub(crate) fn changed_area(
    a: &[u8],
    b: Option<&[u8]>,
    width: usize,
    height: usize,
) -> (f64, Option<RegionRect>) {
    const STEP: usize = 24;
    const BY: i32 = 20;
    let Some(b) = b else {
        return (
            1.0,
            Some(RegionRect {
                x: 0,
                y: 0,
                w: width,
                h: height,
            }),
        );
    };
    if a.len() != b.len() || a.is_empty() {
        return (
            1.0,
            Some(RegionRect {
                x: 0,
                y: 0,
                w: width,
                h: height,
            }),
        );
    }
    let cols = if width > STEP / 2 {
        (width - 1 - STEP / 2) / STEP + 1
    } else {
        0
    };
    if cols == 0 {
        return (
            1.0,
            Some(RegionRect {
                x: 0,
                y: 0,
                w: width,
                h: height,
            }),
        );
    }
    let (mut n, mut x0, mut y0, mut x1, mut y1) = (0usize, usize::MAX, usize::MAX, 0usize, 0usize);
    for (i, (&va, &vb)) in a.iter().zip(b).enumerate() {
        if (va as i32 - vb as i32).abs() <= BY {
            continue;
        }
        n += 1;
        let (c, r) = (i % cols, i / cols);
        x0 = x0.min(c);
        y0 = y0.min(r);
        x1 = x1.max(c);
        y1 = y1.max(r);
    }
    if n == 0 {
        return (0.0, None);
    }
    // A change can reach up to a sample spacing past the outermost
    // changed samples.
    let x = x0.saturating_sub(1) * STEP;
    let y = y0.saturating_sub(1) * STEP;
    let xe = ((x1 + 2) * STEP).min(width);
    let ye = ((y1 + 2) * STEP).min(height);
    (
        n as f64 / a.len() as f64,
        Some(RegionRect {
            x,
            y,
            w: xe.saturating_sub(x),
            h: ye.saturating_sub(y),
        }),
    )
}

pub(crate) fn changed_share(a: &[u8], b: &[u8]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 1.0;
    }
    let n = a
        .iter()
        .zip(b)
        .filter(|(&va, &vb)| (va as i32 - vb as i32).abs() > 20)
        .count();
    n as f64 / a.len() as f64
}
