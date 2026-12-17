// Live in-game frame capture and marker-publish loop.
// No game memory reads, DLL injection, or process hooks.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    keep::{badge_for, ItemBadge as KeepItemBadge, MarkerKinds},
    markers::{
        BadgeKind, ItemBadge, MarkerController, MarkerFrame, QuestMarker, QuickMapFrame,
        QuickMapMarker,
    },
    vision::{
        icon_index::{
            augment_learned, fingerprint_png, load_icon_index, Fingerprint, IconIndex, LearnStore,
        },
        image::{sample_box, Frame as VisionFrame},
        map_locate::{prepare_map, to_screen, PreparedMap},
        map_track::{MapTracker, TrackStep},
        matching::{icon_box, looks_empty, score, N},
        recognise::{CellStatus, PartialRegion, RecognisedCell, Recogniser},
        screen::RegionRect,
    },
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveBadgeConfig {
    pub badges: BTreeMap<String, KeepItemBadge>,
    pub kinds: MarkerKinds,
    pub pinned_quests: Vec<String>,
    pub tracked_quests: Vec<String>,
    pub done_quests: Vec<String>,
    pub map_pins: Vec<String>,
    pub min_chance: f64,
    pub show_legends: bool,
    /// Legend anchor corner(s) from Settings.
    pub legend_position: crate::markers::LegendPosition,
    /// Quick map: hold-to-show virtual-key code (0 = unbound).
    pub quick_map_hold_vk: u32,
    /// Quick map toggle state (toggle mode): shown while true.
    pub quick_map_on: bool,
    /// Quick map opacity (0..1).
    pub quick_map_opacity: f32,
    pub show_marker_images: bool,
    /// Show sell prices on item badges (and price-only chips on every
    /// recognised item); `prices` maps item path → compact price text.
    pub show_item_prices: bool,
    pub prices: BTreeMap<String, String>,
    /// Keep crops of unrecognised cells in the Teach inbox (Settings).
    pub collect_unknowns: bool,
    /// Hover-OCR naming for Teach (Settings): read the tooltip name of
    /// the hovered unrecognised cell and suggest it in the Teach tab.
    pub hover_ocr_teach: bool,
    /// Item slugs whose pins/markers are disabled (Map tab Hide toggles,
    /// e.g. for items already collected).
    pub hidden_items: Vec<String>,
    /// Global marker opacity (0..1) from Settings.
    pub marker_opacity: f32,
    /// Completed objective keys: their spots stop drawing on the map.
    pub obj_done: Vec<String>,
}

/// Loose fingerprint similarity for matching a hovered (highlighted)
/// crop against resting crops / pending reads. Correlations between the
/// same icon highlighted vs resting land below the inbox dedupe
/// threshold (SAME = 0.93) but well above this.
const HOVER_MATCH: f64 = 0.80;
/// How long a hover-OCR read stays pending waiting for the cursor to
/// leave the cell (so the resting crop can be collected and named).
const PENDING_TTL: Duration = Duration::from_secs(600);

/// A hover-OCR name read while the cursor highlighted the cell, whose
/// canonical (resting) crop is not in the Teach inbox yet. Applied by
/// `collect_unknowns` when the steady resting crop is collected:
/// exact reads label it, weaker reads attach it as a suggestion.
/// The highlighted crop itself is never taught directly — its
/// fingerprint stops matching once the highlight goes away.
#[derive(Clone)]
struct PendingTeach {
    path: String,
    fingerprint: Fingerprint,
    exact: bool,
    at: Instant,
}

impl PendingTeach {
    fn matches(&self, fp: &Fingerprint) -> bool {
        score(&fp.vec, &self.fingerprint.vec, &self.fingerprint.w) >= HOVER_MATCH
            || score(&self.fingerprint.vec, &fp.vec, &fp.w) >= HOVER_MATCH
    }
}

#[derive(Clone, Debug)]
pub struct OwnedFrame {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

/// One recognised grid cell, reduced to plain coordinates for display.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewCell {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub recognised: bool,
}

/// Playback control state shared between the UI and the video replay
/// thread (pause/seek/loop requests in, position/duration out).
#[derive(Debug)]
struct VideoControlInner {
    paused: bool,
    loop_it: bool,
    seek: Option<f64>,
    position_secs: f64,
    duration_secs: Option<f64>,
}

/// Snapshot of video replay playback state for the UI.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoPlaybackState {
    pub position_secs: f64,
    pub duration_secs: Option<f64>,
    pub paused: bool,
    pub loop_it: bool,
}

/// Latest processed frame plus its recognised cells. Only populated in
/// video replay mode, where the UI shows it as a live preview; `generation`
/// increments per frame so callers can skip re-uploading unchanged frames.
#[derive(Clone, Debug)]
pub struct PreviewSnapshot {
    pub frame: Arc<OwnedFrame>,
    pub cells: Vec<PreviewCell>,
    pub generation: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LiveCaptureCommand {
    Enable,
    Disable,
    SetWindowTitle(String),
    SetConfig(Box<LiveBadgeConfig>),
    /// Re-read the icon index (incl. newly taught icons) and reset the
    /// recogniser cache, after a Teach-tab change.
    ReloadIndex,
    /// Seed the last-known player position (persisted quick-map
    /// position from a previous session) before any map is opened.
    SeedMapView(Option<(String, f64, f64)>),
}

/// Frame-channel messages (commands travel on their own unbounded channel
/// so UI sends never block behind a busy supervisor).
#[derive(Clone, Debug)]
enum LiveMessage {
    Frame(OwnedFrame),
    Closed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveCaptureStatus {
    pub running: bool,
    pub game_found: bool,
    pub message: String,
}

/// One recognised cell reduced to plain data for the Debug window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DebugCell {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// "item" | "shared" | "unknown" | "empty" | "pending"
    pub status: String,
    pub image: Option<String>,
    /// Item titles/paths the matched icon stands for.
    pub items: Vec<String>,
    pub score: f64,
    pub margin: f64,
    pub runner_up: Option<String>,
}

/// Point-in-time diagnostics snapshot published by the supervisor
/// thread for the Debug window (see `App::debug`). Cheap to clone:
/// updated at most once per processed frame / map step / scan, plus
/// a 16 ms timeout republish so ages stay live while idle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DebugStats {
    pub enabled: bool,
    pub game_found: bool,
    pub status_message: String,
    pub frame_width: usize,
    pub frame_height: usize,
    pub frames_processed: u64,
    /// Milliseconds since the last captured frame (None = never).
    pub last_frame_age_ms: Option<u64>,
    pub scans: u64,
    pub relayouts: u64,
    pub region_searches: u64,
    pub recogniser_matched: u64,
    pub recogniser_reused: u64,
    pub recogniser_waited: u64,
    pub last_scan_ms: f64,
    pub last_process_ms: f64,
    pub last_map_ms: f64,
    pub inventory_open: bool,
    pub menu_sides: [f64; 4],
    pub cells_item: usize,
    pub cells_shared: usize,
    pub cells_unknown: usize,
    pub cells_empty: usize,
    pub cells_pending: usize,
    pub badges_published: usize,
    pub index_icons: usize,
    pub index_built_at: Option<String>,
    pub pending_teach: usize,
    pub collect_tracked: usize,
    pub hover_attempted: usize,
    pub map_open: bool,
    pub map_slug: Option<String>,
    pub map_score: f64,
    pub map_scale: f64,
    pub map_markers: usize,
    pub maps_loaded: usize,
    pub player_slug: Option<String>,
    pub player_x: f64,
    pub player_y: f64,
    pub player_candidate: bool,
    pub player_found_recently: bool,
    pub player_detect_age_ms: Option<u64>,
    pub quick_map_active: bool,
    /// Last scan's cells (all statuses, capped).
    pub cells: Vec<DebugCell>,
}

fn debug_cell(cell: &RecognisedCell) -> DebugCell {
    let status = match cell.status {
        CellStatus::Item => "item",
        CellStatus::Shared => "shared",
        CellStatus::Unknown => "unknown",
        CellStatus::Empty => "empty",
        CellStatus::Pending => "pending",
    };
    DebugCell {
        x: cell.cell.x as i32,
        y: cell.cell.y as i32,
        w: cell.cell.w as i32,
        h: cell.cell.h as i32,
        status: status.to_string(),
        image: cell.image.clone(),
        items: cell
            .items
            .iter()
            .map(|i| {
                if i.title.is_empty() {
                    i.path.clone()
                } else {
                    format!("{} ({})", i.title, i.path)
                }
            })
            .collect(),
        score: cell.score,
        margin: cell.margin,
        runner_up: cell.runner_up.clone(),
    }
}

pub struct LiveCapture {
    // Commands travel on their own unbounded channel: sending one must
    // never block the UI thread while the supervisor is busy processing a
    // frame (map locate/decode can take seconds in debug builds).
    cmd_tx: mpsc::Sender<LiveCaptureCommand>,
    status: Arc<Mutex<LiveCaptureStatus>>,
    controller: Arc<Mutex<MarkerController>>,
    preview: Arc<Mutex<Option<PreviewSnapshot>>>,
    video_control: Arc<Mutex<VideoControlInner>>,
    debug: Arc<Mutex<DebugStats>>,
    /// Shared with the capture handler (Settings → Capture rate).
    forward_interval_ms: Arc<AtomicU64>,
}

impl LiveCapture {
    /// Set how often captured frames are forwarded to the
    /// supervisor (fps, clamped 1..30). Takes effect immediately,
    /// including mid-capture. Default 10 fps.
    pub fn set_capture_fps(&self, fps: u32) {
        let ms = 1000 / u64::from(fps.clamp(1, 30));
        self.forward_interval_ms.store(ms, Ordering::Relaxed);
    }

    /// Current capture forward rate in fps.
    pub fn capture_fps(&self) -> u32 {
        (1000 / self.forward_interval_ms.load(Ordering::Relaxed).max(1)) as u32
    }
    pub fn start(window_title: String, data_dir: PathBuf) -> Self {
        Self::start_inner(window_title, data_dir, None)
    }

    /// Test mode: replay a video file (via an ffmpeg subprocess) through the
    /// same frame pipeline, so markers/OCR behaviour can be exercised
    /// without the game running. See `run_video_replay` for the env knobs.
    pub fn start_video(video_path: PathBuf, data_dir: PathBuf) -> Self {
        Self::start_inner(String::new(), data_dir, Some(video_path))
    }

    fn start_inner(window_title: String, data_dir: PathBuf, video_path: Option<PathBuf>) -> Self {
        // Shallow on purpose: frames are 8 MB at 1080p and 33 MB at 4K, and
        // the supervisor always drains to the latest anyway — depth 64
        // could queue gigabytes at 4K and add seconds of stale-frame lag.
        let (tx, rx) = mpsc::sync_channel::<LiveMessage>(4);
        let (cmd_tx, cmd_rx) = mpsc::channel::<LiveCaptureCommand>();
        let status = Arc::new(Mutex::new(LiveCaptureStatus::default()));
        let controller = Arc::new(Mutex::new(MarkerController::default()));
        let debug = Arc::new(Mutex::new(DebugStats::default()));
        let thread_status = Arc::clone(&status);
        let thread_controller = Arc::clone(&controller);
        let thread_debug = Arc::clone(&debug);
        let preview = Arc::new(Mutex::new(None));
        let thread_preview = Arc::clone(&preview);
        let forward_interval_ms = Arc::new(AtomicU64::new(100));
        let thread_forward_interval = Arc::clone(&forward_interval_ms);
        let video_control = Arc::new(Mutex::new(VideoControlInner {
            paused: false,
            loop_it: std::env::var("HUNGER_VIDEO_LOOP").map_or(true, |value| value != "0"),
            seek: None,
            position_secs: 0.0,
            duration_secs: None,
        }));
        let thread_video_control = Arc::clone(&video_control);
        let handler_tx = tx.clone();
        thread::Builder::new()
            .name("hunger-overlay-live-capture".to_string())
            .spawn(move || {
                crate::platform::register_thread_name("capture supervisor");
                let mut supervisor = Supervisor {
                    title: window_title,
                    learn: LearnStore::new(&data_dir),
                    data_dir,
                    enabled: false,
                    config: None,
                    index: None,
                    recogniser: None,
                    collect_seen: HashMap::new(),
                    hover_attempted: HashMap::new(),
                    last_hover_ocr: None,
                    hover_reads: HashMap::new(),
                    pending_teach: Vec::new(),
                    item_titles: None,
                    capture_control: None,
                    game_window: None,
                    game_in_front: true,
                    front_candidate: None,
                    last_frame_at: None,
                    last_relayout: None,
                    last_scan_at: None,
                    inventory_open: false,
                    luma_baseline: None,
                    luma_previous: None,
                    last_luma_check: None,
                    last_start_attempt: Instant::now() - Duration::from_secs(3),
                    video_path,
                    video_stop: None,
                    video_thread: None,
                    video_finished: false,
                    preview_generation: 0,
                    preview: thread_preview,
                    video_control: thread_video_control,
                    map_tracker: None,
                    map_prepared: None,
                    map_data: None,
                    map_load_rx: None,
                    map_load_done: false,
                    map_was_open: false,
                    last_map_view: None,
                    player_candidate: None,
                    last_player_detect: None,
                    quickmap_cache: Arc::new(Mutex::new(None)),
                    marker_image_cache: Arc::new(Mutex::new(std::collections::HashMap::new())),
                    quest_image_cache: Arc::new(Mutex::new(std::collections::HashMap::new())),
                    quest_slug_cache: Arc::new(Mutex::new(std::collections::HashMap::new())),
                    tx: handler_tx,
                    status: thread_status,
                    controller: thread_controller,
                    dbg: DebugStats::default(),
                    debug_tx: thread_debug,
                    last_debug_publish: None,
                    forward_interval_ms: thread_forward_interval,
                };
                supervisor.run(rx, cmd_rx);
            })
            .ok();
        Self {
            cmd_tx,
            status,
            controller,
            preview,
            video_control,
            debug,
            forward_interval_ms,
        }
    }

    pub fn enable(&mut self) {
        self.controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_enabled(true);
        self.set_status(true, false, "In-game markers starting...");
        let _ = self.cmd_tx.send(LiveCaptureCommand::Enable);
    }

    pub fn disable(&mut self) {
        self.controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_enabled(false);
        self.controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        *self.preview.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.set_status(false, false, "In-game markers off");
        let _ = self.cmd_tx.send(LiveCaptureCommand::Disable);
    }

    pub fn set_window_title(&mut self, title: &str) {
        let _ = self
            .cmd_tx
            .send(LiveCaptureCommand::SetWindowTitle(title.to_string()));
    }

    pub fn set_config(&mut self, config: LiveBadgeConfig) {
        let _ = self
            .cmd_tx
            .send(LiveCaptureCommand::SetConfig(Box::new(config)));
    }

    pub fn reload_index(&mut self) {
        let _ = self.cmd_tx.send(LiveCaptureCommand::ReloadIndex);
    }

    /// Seed the quick-map player position (persisted from a
    /// previous session); real detections override it as usual.
    pub fn seed_map_view(&self, pos: Option<(String, f64, f64)>) {
        let _ = self.cmd_tx.send(LiveCaptureCommand::SeedMapView(pos));
    }

    /// Last known player position (slug, x, y, map currently open),
    /// from the published debug snapshot — cheap, no cell clone.
    pub fn player_pos(&self) -> Option<(String, f64, f64, bool)> {
        let d = self.debug.lock().unwrap_or_else(|e| e.into_inner());
        d.player_slug
            .clone()
            .map(|slug| (slug, d.player_x, d.player_y, d.map_open))
    }

    pub fn suppress(&mut self, suppressed: bool) {
        self.controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .suppress(suppressed);
    }

    pub fn status(&self) -> LiveCaptureStatus {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Cheap counters for sparkline history (no full clone).
    pub fn frames_processed(&self) -> u64 {
        self.debug
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .frames_processed
    }

    pub fn last_scan_ms(&self) -> f64 {
        self.debug
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_scan_ms
    }

    /// Latest diagnostics snapshot for the Debug window.
    pub fn debug_stats(&self) -> DebugStats {
        self.debug.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn controller_snapshot(&self) -> MarkerController {
        self.controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Latest frame + recognised cells in video replay mode (see
    /// `PreviewSnapshot`); `None` in window-capture mode or before the
    /// first replayed frame is processed.
    pub fn latest_preview(&self) -> Option<PreviewSnapshot> {
        self.preview
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Current video replay playback state (pause/position/duration/loop).
    pub fn video_playback(&self) -> VideoPlaybackState {
        let control = self.video_control.lock().unwrap_or_else(|e| e.into_inner());
        VideoPlaybackState {
            position_secs: control.position_secs,
            duration_secs: control.duration_secs,
            paused: control.paused,
            loop_it: control.loop_it,
        }
    }

    pub fn set_video_paused(&self, paused: bool) {
        self.video_control
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .paused = paused;
    }

    /// Restart the replay at `secs` (ffmpeg is respawned with `-ss`).
    pub fn seek_video(&self, secs: f64) {
        let mut control = self.video_control.lock().unwrap_or_else(|e| e.into_inner());
        control.seek = Some(secs.max(0.0));
        control.position_secs = secs.max(0.0);
    }

    pub fn set_video_loop(&self, loop_it: bool) {
        self.video_control
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .loop_it = loop_it;
    }

    pub fn visible_frame(&self) -> Option<MarkerFrame> {
        let controller = self.controller.lock().unwrap_or_else(|e| e.into_inner());
        if controller.enabled() && !controller.suppressed() {
            controller.frame().cloned()
        } else {
            None
        }
    }

    /// Whether a visible frame with any content exists, without
    /// cloning it (the main loop checks this every wake).
    pub fn visible_frame_nonempty(&self) -> bool {
        let controller = self.controller.lock().unwrap_or_else(|e| e.into_inner());
        controller.enabled()
            && !controller.suppressed()
            && controller.frame().is_some_and(|f| {
                !f.badges.is_empty() || !f.quests.is_empty() || f.quick_map.is_some()
            })
    }

    /// Generation of the stored marker frame (see
    /// `MarkerController::generation`).
    pub fn frame_generation(&self) -> u64 {
        self.controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .generation()
    }

    fn set_status(&mut self, running: bool, game_found: bool, message: impl Into<String>) {
        let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
        status.running = running;
        status.game_found = game_found;
        status.message = message.into();
    }
}

#[cfg(windows)]
type CaptureHandle = windows_capture::capture::CaptureControl<
    LiveFrameHandler,
    Box<dyn std::error::Error + Send + Sync>,
>;
#[cfg(windows)]
type GameWindow = windows_capture::window::Window;
#[cfg(not(windows))]
type CaptureHandle = ();
#[cfg(not(windows))]
type GameWindow = ();

/// Shared marker-image caches (Arc so they can be cloned out of the
/// supervisor before the tracker/data borrows in `process_map_frame`).
type MarkerImageCache = Arc<Mutex<std::collections::HashMap<String, Option<(Vec<u8>, u32, u32)>>>>;
type QuestImageCache = Arc<Mutex<std::collections::HashMap<String, Option<String>>>>;
type QuestSlugCache = Arc<Mutex<std::collections::HashMap<String, Option<String>>>>;

struct Supervisor {
    title: String,
    data_dir: PathBuf,
    enabled: bool,
    config: Option<LiveBadgeConfig>,
    index: Option<IconIndex>,
    recogniser: Option<Recogniser>,
    /// Teach inbox store for unrecognised-icon collection.
    learn: LearnStore,
    /// Unknown cell key -> consecutive scans seen (u8::MAX = collected).
    collect_seen: HashMap<String, u8>,
    /// Hover-OCR state: attempted cell keys, last OCR time, lazy titles.
    hover_attempted: HashMap<String, Instant>,
    last_hover_ocr: Option<Instant>,
    /// Last OCR read per cell key (path + time); a name must be read
    /// twice in a row before it teaches/suggests (stability check).
    hover_reads: HashMap<String, (String, Instant)>,
    /// Hover reads waiting for the resting (unhighlighted) crop.
    pending_teach: Vec<PendingTeach>,
    item_titles: Option<Vec<(String, String)>>,
    capture_control: Option<CaptureHandle>,
    game_window: Option<GameWindow>,
    game_in_front: bool,
    front_candidate: Option<(bool, Instant)>,
    last_frame_at: Option<Instant>,
    /// Last grid search (full relayout or region search); drives the
    /// video-replay 1 s cadence and the live 10 s safety relayout.
    last_relayout: Option<Instant>,
    /// Scan throttle state (upstream scanDue): focused scans run at most
    /// every 100 ms while a menu is open, closed-world checks every
    /// 200 ms, background scans ~1/s. `None` = scan immediately.
    last_scan_at: Option<Instant>,
    inventory_open: bool,
    /// Change-detection state for region relayouts (upstream capture.js):
    /// luma samples at the last grid search / last check, and when the
    /// last check ran.
    luma_baseline: Option<Vec<u8>>,
    luma_previous: Option<Vec<u8>>,
    last_luma_check: Option<Instant>,
    last_start_attempt: Instant,
    video_path: Option<PathBuf>,
    video_stop: Option<Arc<AtomicBool>>,
    video_thread: Option<thread::JoinHandle<()>>,
    video_finished: bool,
    preview_generation: u64,
    preview: Arc<Mutex<Option<PreviewSnapshot>>>,
    video_control: Arc<Mutex<VideoControlInner>>,
    map_tracker: Option<MapTracker>,
    map_prepared: Option<BTreeMap<String, PreparedMap>>,
    map_data: Option<crate::quest_markers::QuestMarkersData>,
    map_load_rx: Option<
        mpsc::Receiver<(
            crate::quest_markers::QuestMarkersData,
            BTreeMap<String, PreparedMap>,
        )>,
    >,
    map_load_done: bool,
    map_was_open: bool,
    /// Last known player position + map slug for the quick map:
    /// (slug, map x, map y). Seeded from the fresh-open centre only
    /// when unknown for the map; the red player-marker detection is
    /// authoritative while the map is open.
    last_map_view: Option<(String, f64, f64)>,
    /// Uncorroborated player-marker candidate (slug, x, y).
    player_candidate: Option<(String, f64, f64)>,
    last_player_detect: Option<Instant>,
    /// Cached quick-map frame by (map, position bucket, config).
    quickmap_cache: Arc<Mutex<Option<(String, QuickMapFrame)>>>,
    /// Decoded marker thumbnails by site path (also caches failures):
    /// decoding the same item image on every frame was pure waste.
    marker_image_cache: MarkerImageCache,
    /// Resolved quest-marker image paths by (quest, sources, label) key:
    /// `quest_group_image` scans every item, so it runs once per distinct
    /// marker group, not per frame.
    quest_image_cache: QuestImageCache,
    quest_slug_cache: QuestSlugCache,
    tx: mpsc::SyncSender<LiveMessage>,
    status: Arc<Mutex<LiveCaptureStatus>>,
    controller: Arc<Mutex<MarkerController>>,
    /// Supervisor-owned debug accumulator, published to `debug_tx`.
    dbg: DebugStats,
    debug_tx: Arc<Mutex<DebugStats>>,
    /// Last timeout-branch debug publish (throttled to 4/s so an
    /// idle supervisor doesn't clone the cell list 60×/s).
    last_debug_publish: Option<Instant>,
    /// Capture forward interval shared with the frame handler
    /// (Settings → Capture rate; live-changeable).
    forward_interval_ms: Arc<AtomicU64>,
}

impl Supervisor {
    fn run(&mut self, rx: mpsc::Receiver<LiveMessage>, cmd_rx: mpsc::Receiver<LiveCaptureCommand>) {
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
    fn process_map_frame(
        &mut self,
        frame: &Arc<OwnedFrame>,
        inputs: &(
            Vec<String>,
            Vec<String>,
            Vec<String>,
            Vec<String>,
            f64,
            bool,
            bool,
            Vec<String>,
            f32,
            Vec<String>,
            crate::markers::LegendPosition,
        ),
    ) -> bool {
        self.ensure_maps();
        self.poll_map_load();
        let marker_image_cache = Arc::clone(&self.marker_image_cache);
        let quest_image_cache = Arc::clone(&self.quest_image_cache);
        let quest_slug_cache = Arc::clone(&self.quest_slug_cache);
        let (
            pinned,
            tracked,
            done,
            pins,
            min_chance,
            _show_legends,
            _show_images,
            hidden_items,
            marker_opacity,
            obj_done,
            legend_position,
        ) = inputs;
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
                        *min_chance,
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
            // Map Pin groups first (small gold dots, number 0), quest markers
            // on top — same ordering as upstream questOverlay.
            let mut out: Vec<QuestMarker> = Vec::new();
            for g in crate::quest_markers::pinned_for(data, &slug, pins, *min_chance, 60.0) {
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
                });
            }
            let numbered = crate::quest_markers::active_quests(Some(data), pinned, tracked, done);
            for g in crate::quest_markers::markers_for(
                data,
                &slug,
                &numbered,
                *min_chance,
                120.0,
                obj_done,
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
                show_legends: inputs.5,
                show_marker_images: inputs.6,
                marker_opacity: *marker_opacity,
                legend_position: *legend_position,
                quick_map: self.build_quick_map(
                    pinned,
                    tracked,
                    done,
                    pins,
                    *min_chance,
                    hidden_items,
                    obj_done,
                ),
            });
        let message = if self.video_path.is_some() {
            format!("Video replay · map open · {count} quest markers")
        } else {
            format!("In-game map · {count} quest markers")
        };
        self.set_status(true, true, message);
        true
    }

    /// Quick-map content while the hold key is down: cropped map
    /// texture around the last known player position plus quest/pin
    /// markers inside it. Cached by (map, position bucket, config).
    #[allow(clippy::too_many_arguments)]
    fn build_quick_map(
        &self,
        pinned: &[String],
        tracked: &[String],
        done: &[String],
        pins: &[String],
        min_chance: f64,
        hidden: &[String],
        obj_done: &[String],
    ) -> Option<QuickMapFrame> {
        let config = self.config.as_ref()?;
        if !config.quick_map_on && !quick_hold_down(config.quick_map_hold_vk) {
            return None;
        }
        let (slug, player_x, player_y) = self.last_map_view.clone()?;
        let data = self.map_data.as_ref()?;
        let map = data.maps.iter().find(|m| m.slug == slug)?;
        let (map_w, map_h) = (map.w, map.h);
        let (crop_x, crop_y, side) = quick_crop_rect(map_w, map_h, player_x, player_y)?;
        let key = format!(
            "{slug}|{}|{}|{pinned:?}|{tracked:?}|{done:?}|{pins:?}|{hidden:?}|{obj_done:?}|{}",
            (crop_x / 64.0) as i32,
            (crop_y / 64.0) as i32,
            min_chance.to_bits()
        );
        {
            let cache = self
                .quickmap_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some((k, frame)) = &*cache {
                if *k == key {
                    return Some(frame.clone());
                }
            }
        }
        let image_rgba = map.image.as_deref().and_then(|site| {
            let file = crate::image_path::image_file(&self.data_dir.join("images"), site);
            let img = image::open(&file).ok()?;
            let (iw, ih) = (img.width() as f64, img.height() as f64);
            if iw <= 0.0 || ih <= 0.0 {
                return None;
            }
            let x0 = (crop_x / map_w * iw).max(0.0) as u32;
            let y0 = (crop_y / map_h * ih).max(0.0) as u32;
            let cw = ((side / map_w * iw) as u32).clamp(1, img.width().saturating_sub(x0));
            let ch = ((side / map_h * ih) as u32).clamp(1, img.height().saturating_sub(y0));
            let thumb = img
                .crop_imm(x0, y0, cw, ch)
                .thumbnail(1024, 1024)
                .to_rgba8();
            let (w, h) = thumb.dimensions();
            Some((thumb.into_raw(), w, h))
        });
        let mut markers = Vec::new();
        for g in crate::quest_markers::pinned_for(data, &slug, pins, min_chance, 60.0) {
            if let Some(item_slug) = g.pin.strip_prefix("item:") {
                if hidden.iter().any(|h| h == item_slug) {
                    continue;
                }
            }
            markers.push(QuickMapMarker {
                x: g.x,
                y: g.y,
                number: 0,
                dimmed: false,
            });
        }
        let numbered = crate::quest_markers::active_quests(Some(data), pinned, tracked, done);
        for g in
            crate::quest_markers::markers_for(data, &slug, &numbered, min_chance, 120.0, obj_done)
        {
            if !hidden.is_empty() {
                let label = crate::quest_markers::quest_group_label(data, &g);
                if let Some(item_slug) =
                    crate::quest_markers::quest_group_item_slug(data, &g, &label)
                {
                    if hidden.iter().any(|h| h == &item_slug) {
                        continue;
                    }
                }
            }
            markers.push(QuickMapMarker {
                x: g.x,
                y: g.y,
                number: g.n as i32,
                dimmed: g.dimmed,
            });
        }
        let frame = QuickMapFrame {
            title: map.name.clone(),
            image_rgba,
            crop_x,
            crop_y,
            crop_w: side,
            crop_h: side,
            player: Some((player_x, player_y)),
            markers,
            opacity: config.quick_map_opacity.clamp(0.05, 1.0),
        };
        *self
            .quickmap_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some((key, frame.clone()));
        Some(frame)
    }

    /// Publish an otherwise-empty frame carrying only the quick map
    /// (while held), else clear the marker layer.
    #[allow(clippy::too_many_arguments)]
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
        let (opacity, legends, legend_pos) = self
            .config
            .as_ref()
            .map(|c| (c.marker_opacity, c.show_legends, c.legend_position))
            .unwrap_or((1.0, true, crate::markers::LegendPosition::Default));
        let quick_map =
            self.build_quick_map(pinned, tracked, done, pins, min_chance, hidden, obj_done);
        let mut ctrl = self.controller.lock().unwrap_or_else(|e| e.into_inner());
        match quick_map {
            Some(quick_map) => ctrl.publish(MarkerFrame {
                width,
                height,
                badges: Vec::new(),
                quests: Vec::new(),
                show_legends: legends,
                show_marker_images: false,
                marker_opacity: opacity,
                legend_position: legend_pos,
                quick_map: Some(quick_map),
            }),
            None => ctrl.clear(),
        }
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
            let map_inputs = (
                config.pinned_quests.clone(),
                config.tracked_quests.clone(),
                config.done_quests.clone(),
                config.map_pins.clone(),
                config.min_chance,
                config.show_legends,
                config.show_marker_images,
                config.hidden_items.clone(),
                config.marker_opacity,
                config.obj_done.clone(),
                config.legend_position,
            );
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
                    &map_inputs.0,
                    &map_inputs.1,
                    &map_inputs.2,
                    &map_inputs.3,
                    map_inputs.4,
                    &map_inputs.7,
                    &map_inputs.9,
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
            let map_inputs = (
                config.pinned_quests.clone(),
                config.tracked_quests.clone(),
                config.done_quests.clone(),
                config.map_pins.clone(),
                config.min_chance,
                config.show_legends,
                config.show_marker_images,
                config.hidden_items.clone(),
                config.marker_opacity,
                config.obj_done.clone(),
                config.legend_position,
            );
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
                &map_inputs.0,
                &map_inputs.1,
                &map_inputs.2,
                &map_inputs.3,
                map_inputs.4,
                &map_inputs.7,
                &map_inputs.9,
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
                // No quest badge: still chip the cell with its price when
                // prices are on (any recognised, priced item).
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
            quick_map: self.build_quick_map(
                &config.pinned_quests,
                &config.tracked_quests,
                &config.done_quests,
                &config.map_pins,
                config.min_chance,
                &config.hidden_items,
                &config.obj_done,
            ),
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
            .is_some_and(|c| c.quick_map_on || quick_hold_down(c.quick_map_hold_vk));
        *self.debug_tx.lock().unwrap_or_else(|e| e.into_inner()) = self.dbg.clone();
    }
}

/// Flags handed to the capture handler: the frame channel plus the
/// live forward interval (Settings → Capture rate), shared so the
/// rate can change without restarting capture.
#[cfg(windows)]
struct FrameFlags {
    sender: mpsc::SyncSender<LiveMessage>,
    interval_ms: Arc<AtomicU64>,
}

#[cfg(windows)]
struct LiveFrameHandler {
    sender: mpsc::SyncSender<LiveMessage>,
    interval_ms: Arc<AtomicU64>,
    last_forward: Option<Instant>,
    /// Last full frame forwarded (the gate below forwards at most
    /// one full frame per heartbeat when no screen is open).
    last_full_forward: Option<Instant>,
    last_dims: (u32, u32),
}

/// Copy a capture buffer (full or cropped) into a packed RGBA Vec,
/// swapping BGRA→RGBA in place.
#[cfg(windows)]
fn packed_rgba(buffer: &windows_capture::frame::FrameBuffer<'_>) -> Vec<u8> {
    use windows_capture::settings::ColorFormat;
    // `as_nopadding_buffer` only fills our Vec on the padded path;
    // with no padding (the common case) it returns a slice of the
    // capture surface and leaves the Vec untouched — assuming the
    // Vec was filled sends empty frames and kills all markers.
    let mut raw = Vec::new();
    if buffer.has_padding() {
        let packed_len = buffer.as_nopadding_buffer(&mut raw).len();
        raw.truncate(packed_len);
    } else {
        raw.extend_from_slice(buffer.as_nopadding_buffer(&mut Vec::new()));
    }
    if buffer.color_format() == ColorFormat::Bgra8 {
        for chunk in raw.chunks_exact_mut(4) {
            chunk.swap(0, 2);
        }
    }
    raw
}

#[cfg(windows)]
impl windows_capture::capture::GraphicsCaptureApiHandler for LiveFrameHandler {
    type Flags = FrameFlags;
    type Error = Box<dyn std::error::Error + Send + Sync>;

    fn new(ctx: windows_capture::capture::Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self {
            sender: ctx.flags.sender,
            interval_ms: ctx.flags.interval_ms,
            last_forward: None,
            last_full_forward: None,
            last_dims: (0, 0),
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut windows_capture::frame::Frame,
        _capture_control: windows_capture::graphics_capture_api::InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        // Forward at the configured rate (default 10 fps), dropping
        // the rest before any copying: at 4K a frame is 33 MB, and
        // the supervisor scans at most every 100 ms anyway (upstream
        // caps its stream at 5 fps, and map tracking places fine at
        // 5 fps in the replay probe).
        let interval = Duration::from_millis(self.interval_ms.load(Ordering::Relaxed).max(10));
        if let Some(last) = self.last_forward {
            if last.elapsed() < interval {
                return Ok(());
            }
        }
        self.last_forward = Some(Instant::now());

        // Region gating (Electron-style): most of the time no
        // inventory/map screen is open and the supervisor would
        // only run its cheap closed-world checks on the frame.
        // Decide with two tiny GPU crops instead of copying the
        // whole frame: forward in full only when a screen is open
        // (or on a 1 s heartbeat / size change, so the supervisor's
        // stall detection and closed-world checks stay fed).
        // Crop failures fall back to forwarding.
        let (w, h) = (frame.width(), frame.height());
        let dims_changed = (w, h) != self.last_dims;
        let heartbeat_due = self
            .last_full_forward
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
        if !dims_changed && !heartbeat_due && !self.screen_open(frame, w, h) {
            return Ok(());
        }
        self.last_full_forward = Some(Instant::now());
        self.last_dims = (w, h);

        let buffer = frame.buffer()?;
        let width = buffer.width() as usize;
        let height = buffer.height() as usize;
        let raw = packed_rgba(&buffer);
        let _ = self.sender.try_send(LiveMessage::Frame(OwnedFrame {
            width,
            height,
            data: raw,
        }));
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        let _ = self.sender.try_send(LiveMessage::Closed);
        Ok(())
    }
}

#[cfg(windows)]
impl LiveFrameHandler {
    /// Cheap gate: is an inventory-type screen (BACK button) or the
    /// in-game map (help box) open? Both checks run on small GPU
    /// crops with frame offsets — the same region-frame support
    /// the supervisor's own checks use. Any crop failure forwards
    /// (returns true) rather than risking a missed screen.
    fn screen_open(&self, frame: &mut windows_capture::frame::Frame, w: u32, h: u32) -> bool {
        let (w, h) = (w as usize, h as usize);
        let r = crate::vision::screen::back_button_region(w, h);
        match frame.buffer_crop(
            r.x as u32,
            r.y as u32,
            (r.x + r.w) as u32,
            (r.y + r.h) as u32,
        ) {
            Ok(buf) => {
                let data = packed_rgba(&buf);
                let f = VisionFrame {
                    data: &data,
                    width: r.w,
                    height: r.h,
                    ox: r.x as isize,
                    oy: r.y as isize,
                    full_height: Some(h),
                };
                if crate::vision::screen::menu_open(&f).open {
                    return true;
                }
            }
            Err(_) => return true,
        }
        let (x0, y0, x1, y1) = crate::vision::map_screen::map_box_region(w, h);
        match frame.buffer_crop(x0 as u32, y0 as u32, x1 as u32, y1 as u32) {
            Ok(buf) => {
                let data = packed_rgba(&buf);
                let f = VisionFrame {
                    data: &data,
                    width: x1 - x0,
                    height: y1 - y0,
                    ox: x0 as isize,
                    oy: y0 as isize,
                    full_height: Some(h),
                };
                crate::vision::map_screen::map_screen_open(&f).open
            }
            Err(_) => true,
        }
    }
}

fn env_f64(name: &str, default: f64) -> f64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

/// Parse `<width>x<height>` from the first `Video:` stream in `ffmpeg -i`
/// output, e.g. `Stream #0:0: Video: hevc ..., 2560x1440, 60 fps, ...`.
fn parse_dimensions(info: &str) -> Option<(u32, u32)> {
    let video = info.split("Video:").nth(1)?;
    let bytes = video.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'x' {
            continue;
        }
        let height_start = i + 1;
        let mut j = height_start;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        let parsed = (|| {
            let width: u32 = video[start..i].parse().ok()?;
            let height: u32 = video[height_start..j].parse().ok()?;
            // Skip codec-tag hex like `0x31637668`: real dimensions are
            // plausible sizes followed by a separator (`, 60 fps` / ` SAR`).
            let separator_ok = matches!(bytes.get(j), Some(b',') | Some(b' '));
            (width >= 16 && height >= 16 && separator_ok).then_some((width, height))
        })();
        if let Some(dimensions) = parsed {
            return Some(dimensions);
        }
        i = j.max(i + 1);
    }
    None
}

/// Parse `Duration: HH:MM:SS.ss` from `ffmpeg -i` output.
fn parse_duration(info: &str) -> Option<f64> {
    let rest = info.split("Duration:").nth(1)?.trim_start();
    let mut parts = rest.split(':');
    let hours: f64 = parts.next()?.trim().parse().ok()?;
    let minutes: f64 = parts.next()?.trim().parse().ok()?;
    let seconds_text: String = parts
        .next()?
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let seconds: f64 = seconds_text.parse().ok()?;
    Some(hours * 3600.0 + minutes * 60.0 + seconds)
}

fn probe_info(ffmpeg: &PathBuf, video_path: &PathBuf) -> Option<(u32, u32, Option<f64>)> {
    use std::process::Stdio;
    let output = crate::platform::hidden_command(ffmpeg)
        .args(["-hide_banner", "-i"])
        .arg(video_path)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stderr);
    let (width, height) = parse_dimensions(&text)?;
    Some((width, height, parse_duration(&text)))
}

/// Replay thread: spawn ffmpeg decoding `video_path` to raw RGBA frames on
/// stdout and forward them as `LiveMessage::Frame`, paced to roughly
/// realtime (or `HUNGER_VIDEO_SPEED`). Loops by default
/// (`HUNGER_VIDEO_LOOP=0` plays once). Knobs: `FFMPEG` (path, default
/// `ffmpeg` on PATH), `HUNGER_VIDEO_FPS` (decoded frames per second,
/// default 10), `HUNGER_VIDEO_WIDTH` (downscale width, default native).
/// Sends `LiveMessage::Closed` when the replay ends or ffmpeg fails.
/// Sparse brightness samples of a frame (every 24 px), to tell cheaply
/// whether — and where — the screen changed. Port of upstream
/// scan.js `lumaSamples`.
fn luma_samples(frame: &OwnedFrame) -> Vec<u8> {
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
fn changed_area(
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

fn changed_share(a: &[u8], b: &[u8]) -> f64 {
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

/// Crops of unrecognised cells go to the Teach inbox once they have
/// looked the same for STEADY_SCANS scans (no tooltip/animation over
/// them), each only once. Port of upstream capture.js collectUnknown,
/// except wide cells are collected too (see call site).
///
/// Cells under the cursor are skipped: their highlighted crop differs
/// from the resting icon (duplicate inbox variants, and fingerprints
/// that stop matching once the highlight goes away). A steady resting
/// crop matching a pending hover read is named immediately (labelled
/// for exact reads, suggested otherwise). Returns item paths that were
/// auto-taught, so the caller can reload the matcher index.
fn collect_unknowns(
    learn: &mut LearnStore,
    seen: &mut HashMap<String, u8>,
    pending: &mut Vec<PendingTeach>,
    cursor: Option<(f32, f32)>,
    frame: &OwnedFrame,
    cells: &[RecognisedCell],
) -> Vec<String> {
    const STEADY_SCANS: u8 = 3;
    const SENT: u8 = u8::MAX;
    pending.retain(|p| p.at.elapsed() < PENDING_TTL);
    let mut taught = Vec::new();
    let mut now: HashSet<String> = HashSet::new();
    for cell in cells {
        if cell.status != CellStatus::Unknown {
            continue;
        }
        // Ignore empty slots that slipped past looks_empty in the
        // matcher (dim/flat cells): they must not pollute the inbox.
        if cell_looks_empty(frame, cell) {
            continue;
        }
        // Cursor on the cell: highlighted variant — wait for the
        // resting crop (hover OCR handles naming in the meantime).
        // Not inserted into `now`, so its steady counter restarts.
        if let Some((cx, cy)) = cursor {
            if cx >= cell.cell.x as f32
                && cx < (cell.cell.x + cell.cell.w) as f32
                && cy >= cell.cell.y as f32
                && cy < (cell.cell.y + cell.cell.h) as f32
            {
                continue;
            }
        }
        let Some(key) = &cell.key else { continue };
        now.insert(key.clone());
        if seen.get(key) == Some(&SENT) {
            continue;
        }
        let n = seen.get(key).copied().unwrap_or(0) + 1;
        if n >= STEADY_SCANS {
            if let Some(png) = crop_cell_png(frame, cell) {
                let hit = fingerprint_png(&png)
                    .and_then(|fp| pending.iter().position(|p| p.matches(&fp)));
                match hit {
                    Some(pos) => {
                        let p = pending.remove(pos);
                        let file = learn
                            .add_unknown(&png)
                            .or_else(|| learn.known_file_for(&png));
                        if let Some(file) = file {
                            if p.exact {
                                if learn.label(&file, &p.path).is_ok() {
                                    taught.push(p.path.clone());
                                }
                            } else {
                                learn.set_suggestion(&file, &p.path);
                            }
                        }
                    }
                    None => {
                        learn.add_unknown(&png);
                    }
                }
            }
            seen.insert(key.clone(), SENT);
        } else {
            seen.insert(key.clone(), n);
        }
    }
    seen.retain(|key, value| now.contains(key) || *value == SENT);
    if seen.len() > 2000 {
        seen.clear();
    }
    taught
}

/// PNG bytes of one cell's icon box (the same centred square the matcher
/// samples), for Teach collection / hover naming.
fn crop_cell_png(frame: &OwnedFrame, cell: &RecognisedCell) -> Option<Vec<u8>> {
    let b = icon_box(cell.cell, 0.0, 0.0, 1.0);
    let s = b.s.round() as i32;
    let x0 = (b.x.round() as i32).max(0);
    let y0 = (b.y.round() as i32).max(0);
    if s < 8 || x0 + s > frame.width as i32 || y0 + s > frame.height as i32 {
        return None;
    }
    let (w, h) = (s as u32, s as u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let src = (((y0 as usize + y as usize) * frame.width) + x0 as usize) * 4;
        let dst = (y * w * 4) as usize;
        let row = (w * 4) as usize;
        if src + row <= frame.data.len() && dst + row <= rgba.len() {
            rgba[dst..dst + row].copy_from_slice(&frame.data[src..src + row]);
        }
    }
    let img = image::ImageBuffer::<image::Rgba<u8>, Vec<u8>>::from_raw(w, h, rgba)?;
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(png)
}

/// Cursor position in frame coordinates (screen cursor − game window
/// origin), when inside the captured window.
/// Square quick-map crop (origin x/y + side, map coords) centred on
/// the player, clamped inside the map. Side is 42% of the smaller
/// map dimension.
fn quick_crop_rect(
    map_w: f64,
    map_h: f64,
    player_x: f64,
    player_y: f64,
) -> Option<(f64, f64, f64)> {
    let side_cap = map_w.min(map_h);
    if side_cap <= 0.0 {
        return None;
    }
    let side = (side_cap * 0.42).clamp(1.0, side_cap);
    let crop_x = (player_x - side / 2.0).clamp(0.0, (map_w - side).max(0.0));
    let crop_y = (player_y - side / 2.0).clamp(0.0, (map_h - side).max(0.0));
    Some((crop_x, crop_y, side))
}

/// Whether the quick-map hold key is currently down (polled, so it
/// works as press-and-hold rather than a registered hotkey toggle).
fn quick_hold_down(vk: u32) -> bool {
    #[cfg(windows)]
    {
        return vk != 0
            && unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk as i32)
            } < 0;
    }
    #[cfg(not(windows))]
    {
        let _ = vk;
        false
    }
}

/// Detect the player's red triangle marker on the in-game map screen
/// (small dark-red triangle; the map art itself is grayscale, and
/// our own bright markers are excluded by proximity). Returns the
/// player position in map coordinates via the inverse transform.
/// Runs at full frame resolution (the triangle is only ~16-24px and
/// dilutes into the parchment when downscaled).
fn detect_player_marker(
    rgba: &[u8],
    w: usize,
    h: usize,
    transform: &crate::vision::map_locate::MapTransform,
    exclude_full: &[(i32, i32)],
) -> Option<(f64, f64)> {
    fn is_marker_red(r: u8, g: u8, b: u8) -> bool {
        let (r, g, b) = (r as f32, g as f32, b as f32);
        // Dark maroon triangle; our bright salmon quest markers
        // (r>205) and gold pins (g too high) fall outside this.
        r >= 45.0 && r <= 205.0 && r > g * 1.32 && r > b * 1.32
    }
    if transform.s <= 0.0 || rgba.len() < w * h * 4 {
        return None;
    }
    let mut visited = vec![false; w * h];
    let mut best: Option<(f64, f64, usize)> = None;
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..w * h {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        let si = start * 4;
        if !is_marker_red(rgba[si], rgba[si + 1], rgba[si + 2]) {
            continue;
        }
        stack.clear();
        stack.push(start);
        let (mut count, mut sx, mut sy) = (0usize, 0f64, 0f64);
        let (mut minx, mut maxx, mut miny, mut maxy) = (usize::MAX, 0usize, usize::MAX, 0usize);
        while let Some(idx) = stack.pop() {
            let (x, y) = (idx % w, idx / w);
            count += 1;
            sx += x as f64;
            sy += y as f64;
            minx = minx.min(x);
            maxx = maxx.max(x);
            miny = miny.min(y);
            maxy = maxy.max(y);
            for (nx, ny) in [
                (x.wrapping_sub(1), y),
                (x + 1, y),
                (x, y.wrapping_sub(1)),
                (x, y + 1),
            ] {
                if nx >= w || ny >= h {
                    continue;
                }
                let nidx = ny * w + nx;
                if visited[nidx] {
                    continue;
                }
                visited[nidx] = true;
                let ni = nidx * 4;
                if is_marker_red(rgba[ni], rgba[ni + 1], rgba[ni + 2]) {
                    stack.push(nidx);
                }
            }
        }
        let bw = (maxx - minx + 1) as f64;
        let bh = (maxy - miny + 1) as f64;
        let fill = count as f64 / (bw * bh).max(1.0);
        if !(30..=2000).contains(&count) || bw > 110.0 || bh > 110.0 || fill < 0.30 {
            continue;
        }
        let (cx, cy) = (sx / count as f64, sy / count as f64);
        if exclude_full
            .iter()
            .any(|&(ex, ey)| (cx - ex as f64).hypot(cy - ey as f64) < 30.0)
        {
            continue;
        }
        if best.is_none_or(|(_, _, bc)| count > bc) {
            best = Some((cx, cy, count));
        }
    }
    let (cx, cy, _) = best?;
    Some((
        (cx - transform.ox) / transform.s,
        (cy - transform.oy) / transform.s,
    ))
}

#[cfg(windows)]
fn cursor_in_game_frame(window: &GameWindow, frame_w: usize, frame_h: usize) -> Option<(f32, f32)> {
    use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
    let rect = window.rect().ok()?;
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) } == 0 {
        return None;
    }
    let (x, y) = ((pt.x - rect.left) as f32, (pt.y - rect.top) as f32);
    (x >= 0.0 && y >= 0.0 && x < frame_w as f32 && y < frame_h as f32).then_some((x, y))
}

#[cfg(not(windows))]
fn cursor_in_game_frame(
    _window: &GameWindow,
    _frame_w: usize,
    _frame_h: usize,
) -> Option<(f32, f32)> {
    None
}

/// Whether a cell's icon box looks like an empty slot (dark and flat) —
/// such slots must not pollute the Teach inbox or trigger hover OCR.
fn cell_looks_empty(frame: &OwnedFrame, cell: &RecognisedCell) -> bool {
    let b = icon_box(cell.cell, 0.0, 0.0, 1.0);
    let view = VisionFrame::new(&frame.data, frame.width, frame.height);
    let vec = sample_box(&view, b.x, b.y, b.s, b.s, N);
    looks_empty(&vec)
}

/// Tooltip crop rect (x, y, w, h) anchored at the hovered CELL (the
/// game draws the tooltip at the cell's left edge, extending right and
/// down). Anchoring to the cursor instead missed the name on wide
/// 2-slot cells: the cursor can sit up to ~164px right of the tooltip's
/// left edge, outside a cursor-relative crop (measured on HungerStash:
/// Auster's name at x=243 with its cell spanning x=219..381).
/// Tooltip width/height in px at this frame height (1080p reference).
fn tooltip_extents(frame_h: usize) -> (i32, i32) {
    let scale = frame_h as f64 / 1080.0;
    (
        (460.0 * scale).round() as i32,
        (340.0 * scale).round() as i32,
    )
}

/// Keep only OCR lines whose centre lands in a real tooltip rect for
/// this cell (normal: right/down of the cell's top-left; flipped:
/// left/up of its bottom-right). The union crop is much larger than
/// either rect and includes gameplay beside/behind the panel; without
/// this filter that world text could false-match an item title.
fn lines_in_tooltip_zone(
    lines: &[crate::journal::OcrLine],
    crop_origin: (u32, u32),
    cell: &crate::vision::grid::Cell,
    frame_h: usize,
) -> Vec<crate::journal::OcrLine> {
    let (tw, th) = tooltip_extents(frame_h);
    let (cx, cy, cw, ch) = (cell.x as i32, cell.y as i32, cell.w as i32, cell.h as i32);
    let in_zone = |x: i32, y: i32| {
        (x >= cx && x <= cx + tw && y >= cy && y <= cy + th)
            || (x >= cx + cw - tw && x <= cx + cw && y >= cy + ch - th && y <= cy + ch)
    };
    lines
        .iter()
        .filter(|l| {
            let x = l.x + crop_origin.0 as i32 + l.w / 2;
            let y = l.y + crop_origin.1 as i32 + l.h / 2;
            in_zone(x, y)
        })
        .cloned()
        .collect()
}

pub fn tooltip_rect_for_cell(
    frame_w: usize,
    frame_h: usize,
    cell: &crate::vision::grid::Cell,
) -> Option<(u32, u32, u32, u32)> {
    // Cover both sides of the cell: the game anchors tooltips at the
    // cell's left edge extending right/down normally, but flips them
    // left/above near the right/bottom screen edges (e.g. toolbelt in
    // the bottom-right corner). One tooltip is on screen at a time, so
    // the larger union crop is safe for OCR matching — and
    // `lines_in_tooltip_zone` discards lines outside the two real
    // tooltip rects, so world text in the union doesn't false-match.
    let (tw, th) = tooltip_extents(frame_h);
    let x0 = (cell.x as i32 - tw).max(0);
    let y0 = (cell.y as i32 - th).max(0);
    let x1 = (cell.x as i32 + cell.w as i32 + tw).min(frame_w as i32);
    let y1 = (cell.y as i32 + cell.h as i32 + th).min(frame_h as i32);
    let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
    (w >= 16 && h >= 16).then_some((x0 as u32, y0 as u32, w, h))
}

/// Best item-title match for OCR lines: the title with the highest
/// similarity to any line, at >= 0.8. Returns (score, item path).
pub fn best_title_match_scored(
    lines: &[crate::journal::OcrLine],
    titles: &[(String, String)],
) -> Option<(f64, String)> {
    let mut best: Option<(f64, String)> = None;
    for line in lines {
        for (title, path) in titles {
            let score = crate::journal::similarity(&line.text, title);
            if score >= 0.8 && best.as_ref().is_none_or(|(b, _)| score > *b) {
                best = Some((score, path.clone()));
            }
        }
    }
    best
}

/// Best item-title match (path only); see `best_title_match_scored`.
pub fn best_title_match(
    lines: &[crate::journal::OcrLine],
    titles: &[(String, String)],
) -> Option<String> {
    best_title_match_scored(lines, titles).map(|(_, path)| path)
}

/// `HUNGER_PERF=1` diagnostics (hover OCR attempts/outcomes).
fn hover_perf_enabled() -> bool {
    static PERF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PERF.get_or_init(|| std::env::var("HUNGER_PERF").is_ok_and(|v| v == "1"))
}

/// Tooltip crop anchored at the hovered cell, written to a temp PNG
/// for OCR. Returns the path and the crop's frame origin (needed to
/// map OCR line boxes back to frame coordinates for zone filtering).
fn tooltip_png_path(
    frame: &OwnedFrame,
    cell: &crate::vision::grid::Cell,
) -> Option<(PathBuf, (u32, u32))> {
    let (x0, y0, w, h) = tooltip_rect_for_cell(frame.width, frame.height, cell)?;
    let img = image::ImageBuffer::<image::Rgba<u8>, Vec<u8>>::from_raw(
        frame.width as u32,
        frame.height as u32,
        frame.data.clone(),
    )?;
    let crop = image::DynamicImage::ImageRgba8(img).crop_imm(x0, y0, w, h);
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path =
        std::env::temp_dir().join(format!("hunger-hover-{}-{now_ms}.png", std::process::id()));
    crop.save(&path).ok()?;
    Some((path, (x0, y0)))
}

/// Hover naming: when the cursor sits on an unrecognised cell, OCR the
/// tooltip near it and match the read name against known item titles.
/// The caller only invokes this while an inventory-like screen is open
/// (menu_open back-button box: inventory/stash/workbench/loot…), lines
/// are filtered to the cell's tooltip zones, and a name must be read
/// twice in a row before it acts. Confirmed reads attach to the
/// resting inbox crop found by loose fingerprint match (taught
/// immediately at >= 0.99 + index reload, suggested otherwise); when
/// no resting crop exists yet the read is parked as pending and
/// applied by steady collection once the cursor leaves the cell —
/// the highlighted crop itself is never taught (its fingerprint stops
/// matching the resting icon). Throttled (OCR spawns PowerShell);
/// failed attempts (tooltip not rendered yet) retry next hover beat.
#[allow(clippy::too_many_arguments)]
fn maybe_hover_ocr_teach(
    learn: &mut LearnStore,
    attempted: &mut HashMap<String, Instant>,
    last_ocr: &mut Option<Instant>,
    reads: &mut HashMap<String, (String, Instant)>,
    pending: &mut Vec<PendingTeach>,
    item_titles: &mut Option<Vec<(String, String)>>,
    index: &mut Option<IconIndex>,
    recogniser: &mut Option<Recogniser>,
    data_dir: &Path,
    game_window: Option<&GameWindow>,
    frame: &Arc<OwnedFrame>,
    cells: &[RecognisedCell],
) {
    if last_ocr.is_some_and(|t| t.elapsed() < Duration::from_millis(800)) {
        return;
    }
    let Some(window) = game_window else { return };
    let Some((cx, cy)) = cursor_in_game_frame(window, frame.width, frame.height) else {
        return;
    };
    let Some(cell) = cells.iter().find(|c| {
        matches!(c.status, CellStatus::Unknown | CellStatus::Pending)
            && cx >= c.cell.x as f32
            && cx < (c.cell.x + c.cell.w) as f32
            && cy >= c.cell.y as f32
            && cy < (c.cell.y + c.cell.h) as f32
            && !cell_looks_empty(frame, c)
    }) else {
        return;
    };
    let Some(key) = cell.key.clone() else { return };
    // Retry quickly: the first attempt often lands before the tooltip
    // has rendered (hover delay), and must not consume the cell for
    // the whole hover. (2.5s retries sailed past typical hover times
    // when scanning a stash.)
    if attempted
        .get(&key)
        .is_some_and(|t| t.elapsed() < Duration::from_millis(800))
    {
        return;
    }
    attempted.insert(key.clone(), Instant::now());
    if attempted.len() > 2000 {
        attempted.clear();
    }
    *last_ocr = Some(Instant::now());
    pending.retain(|p| p.at.elapsed() < PENDING_TTL);

    // The held crop (highlighted variant) + its fingerprint. Dedup by
    // icon, not just cell key: the same item re-hovered elsewhere
    // (scroll/relayout changes the key) must not re-OCR once a resting
    // crop for it already carries a suggestion.
    let crop_png = crop_cell_png(frame, cell);
    let crop_fp = crop_png.as_deref().and_then(fingerprint_png);
    if let Some(png) = &crop_png {
        if let Some(file) = learn.known_file_for_threshold(png, HOVER_MATCH) {
            if learn.suggestion(&file).is_some() {
                return;
            }
        }
    }

    // Lazily load (title, path) pairs for items/gathering from db.json.
    if item_titles.is_none() {
        let titles = crate::db::Database::load_from_file(&data_dir.join("db.json")).map(|db| {
            db.records
                .iter()
                .filter(|r| r.section == "items" || r.section == "gathering")
                .map(|r| (r.title.clone(), r.path()))
                .collect::<Vec<_>>()
        });
        *item_titles = titles;
    }
    let Some(titles) = item_titles.as_ref() else {
        return;
    };
    let Some((png_path, origin)) = tooltip_png_path(frame, &cell.cell) else {
        return;
    };
    let lines = crate::ocr::ocr_png(&png_path).unwrap_or_default();
    let _ = std::fs::remove_file(&png_path);
    // Discard gameplay/world text elsewhere in the union crop: only
    // lines inside this cell's tooltip zones may name the item.
    let lines = lines_in_tooltip_zone(&lines, origin, &cell.cell, frame.height);
    let matched = best_title_match_scored(&lines, titles);
    if hover_perf_enabled() {
        eprintln!(
            "[hover-ocr] cell=({},{}) {}x{} wide={} cursor=({cx:.0},{cy:.0}) lines={} matched={matched:?}",
            cell.cell.x,
            cell.cell.y,
            cell.cell.w,
            cell.cell.h,
            cell.cell.wide,
            lines.len()
        );
    }
    let Some((score, path)) = matched else {
        reads.remove(&key);
        return;
    };
    // Stability: the same name must be read twice in a row (first
    // attempts land while the tooltip is still rendering, and
    // transient text must not teach). The next hover beat confirms.
    let confirmed = reads
        .get(&key)
        .is_some_and(|(p, t)| *p == path && t.elapsed() < Duration::from_secs(15));
    if !confirmed {
        reads.insert(key.clone(), (path, Instant::now()));
        return;
    }
    reads.remove(&key);
    let Some(png) = crop_png else { return };
    match learn.known_file_for_threshold(&png, HOVER_MATCH) {
        Some(file) => {
            if score >= 0.99 {
                // Exact read on the resting crop: teach it and reload
                // the matcher so this item badges/prices from the
                // next scan.
                if learn.label(&file, &path).is_ok() {
                    if let Some(mut idx) = load_icon_index(data_dir) {
                        augment_learned(&mut idx, data_dir);
                        *index = Some(idx);
                        *recogniser = Some(Recogniser::new(600));
                    }
                    if hover_perf_enabled() {
                        eprintln!("[hover-ocr] auto-taught {path} (score {score:.2})");
                    }
                }
            } else {
                learn.set_suggestion(&file, &path);
            }
        }
        None => {
            // No resting crop in the inbox yet: park the read. Steady
            // collection applies it to the unhighlighted crop it takes
            // after the cursor leaves this cell.
            if let Some(fp) = crop_fp {
                if !pending.iter().any(|p| p.path == path && p.matches(&fp)) {
                    pending.push(PendingTeach {
                        path: path.clone(),
                        fingerprint: fp,
                        exact: score >= 0.99,
                        at: Instant::now(),
                    });
                    if pending.len() > 32 {
                        pending.remove(0);
                    }
                }
            }
            if hover_perf_enabled() {
                eprintln!("[hover-ocr] pending {path} (score {score:.2})");
            }
        }
    }
}

/// Area-average (box) downscale of an RGBA frame to `target_h` rows (for
/// map tracking; the transform is scaled back by the caller). See
/// `vision::image::downscale_box`.
fn downscale_rgba(
    data: &[u8],
    width: usize,
    height: usize,
    target_h: usize,
) -> (Vec<u8>, usize, usize) {
    crate::vision::image::downscale_box(data, width, height, target_h)
}

/// Cached marker thumbnail by site path (failures cached too). The pixels
/// are cloned out of the cache — a decoded 96px thumbnail clone is far
/// cheaper than re-opening and decoding the source image per frame.
fn cached_marker_image(
    cache: &MarkerImageCache,
    data_dir: &Path,
    site_path: &str,
) -> Option<(Vec<u8>, u32, u32)> {
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cached) = guard.get(site_path) {
        return cached.clone();
    }
    let decoded = decode_marker_image(data_dir, site_path);
    guard.insert(site_path.to_string(), decoded.clone());
    decoded
}

/// Cached quest-marker image: `quest_group_image` scans the whole item
/// table, so resolve each distinct (quest, label, spot sources) group
/// once, then serve the decoded thumbnail from the marker cache.
/// Shared cache key for per-group quest resolutions (image path or slug).
fn quest_cache_key(group: &crate::quest_markers::QuestMarkerGroup, label: &str) -> String {
    let mut key = String::with_capacity(group.quest.len() + label.len() + 16);
    key.push_str(&group.quest);
    key.push('\0');
    key.push_str(label);
    for spot in &group.spots {
        key.push('\0');
        if let Some(source) = &spot.source {
            key.push_str(source);
        }
    }
    key
}

/// Cached resolved item slug for a quest marker group (for hidden-item
/// filtering; resolution scans the item table, so it runs once per group).
fn cached_quest_slug(
    cache: &QuestSlugCache,
    data: &crate::quest_markers::QuestMarkersData,
    group: &crate::quest_markers::QuestMarkerGroup,
    label: &str,
) -> Option<String> {
    let key = quest_cache_key(group, label);
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cached) = guard.get(&key) {
        return cached.clone();
    }
    let resolved = crate::quest_markers::quest_group_item_slug(data, group, label);
    guard.insert(key, resolved.clone());
    resolved
}

fn cached_quest_marker_image(
    quest_cache: &QuestImageCache,
    marker_cache: &MarkerImageCache,
    data_dir: &Path,
    data: &crate::quest_markers::QuestMarkersData,
    group: &crate::quest_markers::QuestMarkerGroup,
    label: &str,
) -> Option<(Vec<u8>, u32, u32)> {
    let key = quest_cache_key(group, label);
    let path = {
        let mut guard = quest_cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = guard.get(&key) {
            cached.clone()
        } else {
            let resolved = crate::quest_markers::quest_group_image(data, group, label);
            guard.insert(key, resolved.clone());
            resolved
        }
    };
    path.as_deref()
        .and_then(|p| cached_marker_image(marker_cache, data_dir, p))
}

/// Decode a marker thumbnail from data/images (hashed file name), resized
/// to at most 96px. `None` on any failure (wrong path, decode error).
fn decode_marker_image(data_dir: &Path, site_path: &str) -> Option<(Vec<u8>, u32, u32)> {
    let file = crate::image_path::image_file(&data_dir.join("images"), site_path);
    let img = image::open(&file).ok()?.thumbnail(96, 96).to_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

/// Load quest-marker data and prepare grey map pictures (2048px) for the
/// tracker, decoding the map WebPs in parallel. Runs on the loader thread.
fn load_maps(
    data_dir: &Path,
) -> (
    crate::quest_markers::QuestMarkersData,
    BTreeMap<String, PreparedMap>,
) {
    let raw_dir = data_dir.join("maps").join("raw");
    let Some(data) = crate::quest_markers::load_quest_markers(&raw_dir, &data_dir.join("db.json"))
    else {
        return (
            crate::quest_markers::QuestMarkersData::default(),
            BTreeMap::new(),
        );
    };
    let images_dir = data_dir.join("images");
    let prepared: BTreeMap<String, PreparedMap> = thread::scope(|scope| {
        let mut handles = Vec::new();
        for m in &data.maps {
            let Some(image_path) = &m.image else {
                continue;
            };
            let file = crate::image_path::image_file(&images_dir, image_path);
            let slug = m.slug.clone();
            let site_side = m.w.max(1.0);
            handles.push(scope.spawn(move || {
                let img = image::open(&file).ok()?;
                let grey = img
                    .resize_exact(2048, 2048, image::imageops::FilterType::Triangle)
                    .to_luma8();
                Some((slug, prepare_map(grey.as_raw(), 2048, site_side)))
            }));
        }
        handles
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect()
    });
    (data, prepared)
}

fn run_video_replay(
    video_path: PathBuf,
    tx: mpsc::SyncSender<LiveMessage>,
    stop: Arc<AtomicBool>,
    control: Arc<Mutex<VideoControlInner>>,
) {
    crate::platform::register_thread_name("video replay");
    let ffmpeg = std::env::var_os("FFMPEG").map_or_else(|| PathBuf::from("ffmpeg"), PathBuf::from);
    let fps = env_f64("HUNGER_VIDEO_FPS", 10.0).clamp(1.0, 60.0);
    let speed = env_f64("HUNGER_VIDEO_SPEED", 1.0).clamp(0.1, 8.0);
    let target_width = std::env::var("HUNGER_VIDEO_WIDTH")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|width| *width >= 160);

    let Some((src_w, src_h, duration)) = probe_info(&ffmpeg, &video_path) else {
        let _ = tx.try_send(LiveMessage::Closed);
        return;
    };
    if let Some(duration) = duration {
        control
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .duration_secs = Some(duration);
    }
    let (out_w, out_h) = match target_width {
        Some(width) => {
            let height = ((width as u64 * src_h as u64) / src_w as u64).max(1) as u32;
            (width, height)
        }
        None => (src_w, src_h),
    };
    let filters = match target_width {
        Some(_) => format!("fps={fps},scale={out_w}:{out_h},format=rgba"),
        None => format!("fps={fps},format=rgba"),
    };

    use std::io::Read;
    use std::process::Stdio;
    let mut pass_offset = 0.0f64;
    'pass: loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let mut command = crate::platform::hidden_command(&ffmpeg);
        command.args(["-v", "error"]);
        if pass_offset > 0.01 {
            command.args(["-ss", &format!("{pass_offset:.3}")]);
        }
        let mut child = match command
            .arg("-i")
            .arg(&video_path)
            .args([
                "-vf", &filters, "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(_) => break,
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            break;
        };
        let mut reader = std::io::BufReader::with_capacity(1 << 20, stdout);
        let frame_len = out_w as usize * out_h as usize * 4;
        let mut buffer = vec![0u8; frame_len];
        let interval = Duration::from_secs_f64(1.0 / (fps * speed));
        let started = Instant::now();
        let mut index: u64 = 0;
        let mut restart_offset: Option<f64> = None;
        loop {
            if stop.load(Ordering::SeqCst) {
                let _ = child.kill();
                break 'pass;
            }
            // Playback controls: seek restarts ffmpeg at the new offset
            // (checked even while paused); pause simply stops pulling
            // frames, backpressuring ffmpeg through the pipe.
            let (paused, seek) = {
                let mut state = control.lock().unwrap_or_else(|e| e.into_inner());
                (state.paused, state.seek.take())
            };
            if let Some(seek) = seek {
                pass_offset = seek.clamp(0.0, duration.unwrap_or(f64::MAX));
                control
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .position_secs = pass_offset;
                let _ = child.kill();
                restart_offset = Some(pass_offset);
                break;
            }
            if paused {
                thread::sleep(Duration::from_millis(40));
                continue;
            }
            if reader.read_exact(&mut buffer).is_err() {
                break;
            }
            if stop.load(Ordering::SeqCst) {
                let _ = child.kill();
                break 'pass;
            }
            let data = std::mem::replace(&mut buffer, vec![0u8; frame_len]);
            let _ = tx.try_send(LiveMessage::Frame(OwnedFrame {
                width: out_w as usize,
                height: out_h as usize,
                data,
            }));
            index += 1;
            control
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .position_secs = pass_offset + index as f64 / fps;
            let due = interval
                .checked_mul(index.min(u32::MAX as u64) as u32)
                .and_then(|offset| started.checked_add(offset));
            if let Some(due) = due {
                let now = Instant::now();
                if due > now {
                    thread::sleep(due - now);
                }
            }
        }
        let _ = child.wait();
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if let Some(offset) = restart_offset {
            pass_offset = offset;
            continue 'pass;
        }
        // Natural end of stream: loop from the start unless disabled.
        let loop_it = control.lock().unwrap_or_else(|e| e.into_inner()).loop_it;
        if !loop_it {
            break;
        }
        pass_offset = 0.0;
    }
    if !stop.load(Ordering::SeqCst) {
        let _ = tx.try_send(LiveMessage::Closed);
    }
}

#[cfg(windows)]
fn start_window_capture(
    title: &str,
    tx: &mpsc::SyncSender<LiveMessage>,
    interval_ms: &Arc<AtomicU64>,
) -> Option<(CaptureHandle, GameWindow)> {
    use windows_capture::{
        capture::GraphicsCaptureApiHandler,
        settings::{
            ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
            MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
        },
        window::Window,
    };

    // The game window title is "Hunger  " (trailing spaces), so exact
    // FindWindowW matching never succeeds; match trimmed titles instead,
    // like platform::find_window_title and the Electron original.
    let wanted = title.trim();
    let window = Window::enumerate().ok()?.into_iter().find(|w| {
        w.title()
            .map(|t| t.trim().eq_ignore_ascii_case(wanted))
            .unwrap_or(false)
    })?;
    let capture_window = window;
    let settings = Settings::new(
        window,
        CursorCaptureSettings::Default,
        DrawBorderSettings::WithoutBorder,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Default,
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        FrameFlags {
            sender: tx.clone(),
            interval_ms: Arc::clone(interval_ms),
        },
    );
    let control = LiveFrameHandler::start_free_threaded(settings).ok()?;
    Some((control, capture_window))
}

#[cfg(not(windows))]
fn start_window_capture(
    _title: &str,
    _tx: &mpsc::SyncSender<LiveMessage>,
    _interval_ms: &Arc<AtomicU64>,
) -> Option<(CaptureHandle, GameWindow)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_rect_flips_near_edges_and_title_match_tolerates_noise() {
        use crate::vision::grid::Cell;
        // Cell-anchored at 1080p: crop starts at the cell's top-left.
        let cell = Cell {
            x: 219,
            y: 206,
            w: 162,
            h: 77,
            wide: true,
        };
        assert_eq!(
            tooltip_rect_for_cell(1920, 1080, &cell),
            Some((0, 0, 841, 623))
        );
        // Bottom-right cell: crop still covers both sides, clamped.
        let corner = Cell {
            x: 1700,
            y: 950,
            w: 160,
            h: 80,
            wide: true,
        };
        assert_eq!(
            tooltip_rect_for_cell(1920, 1080, &corner),
            Some((1240, 610, 680, 470))
        );
        let titles = vec![
            (
                "Leather Helmet".to_string(),
                "/items/leather-helmet".to_string(),
            ),
            (
                "Leather Armour Plate".to_string(),
                "/items/leather-armour-plate".to_string(),
            ),
        ];
        let lines = vec![crate::journal::OcrLine {
            text: "Leathe Helmet".to_string(),
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        }];
        assert_eq!(
            best_title_match(&lines, &titles).as_deref(),
            Some("/items/leather-helmet")
        );
        assert_eq!(best_title_match(&[], &titles), None);
    }

    #[test]
    fn tooltip_zone_filter_keeps_only_real_tooltip_lines() {
        use crate::vision::grid::Cell;
        // Cell at (500,400) 80x80 on 1080p; union crop origin (40,60):
        // x0 = 500-460, y0 = 400-340.
        let cell = Cell {
            x: 500,
            y: 400,
            w: 80,
            h: 80,
            wide: false,
        };
        let origin = (40, 60);
        let line = |text: &str, fx: i32, fy: i32| crate::journal::OcrLine {
            text: text.to_string(),
            // Crop coords for a box centred at frame (fx, fy).
            x: fx - origin.0 as i32 - 10,
            y: fy - origin.1 as i32 - 5,
            w: 20,
            h: 10,
        };
        let lines = vec![
            // Normal tooltip zone (right/down of cell top-left).
            line("tooltip-name", 560, 450),
            // Flipped tooltip zone (left/up of cell bottom-right).
            line("flipped-name", 200, 200),
            // Gameplay text far from both zones.
            line("world-sign", 60, 80),
            line("hud-text", 1500, 900),
        ];
        let kept: Vec<String> = lines_in_tooltip_zone(&lines, origin, &cell, 1080)
            .into_iter()
            .map(|l| l.text)
            .collect();
        assert_eq!(kept, ["tooltip-name", "flipped-name"]);
        // Pending reads match their own fingerprint loosely.
        let fp = Fingerprint {
            vec: (0..N * N * 3).map(|i| (i % 251) as f32).collect(),
            w: vec![1.0; N * N],
        };
        let pending = PendingTeach {
            path: "/items/x".to_string(),
            fingerprint: fp.clone(),
            exact: true,
            at: Instant::now(),
        };
        assert!(pending.matches(&fp));
    }

    #[test]
    fn quick_crop_rect_centres_and_clamps() {
        let (x, y, side) = quick_crop_rect(4096.0, 4096.0, 2048.0, 2048.0).unwrap();
        assert!((side - 4096.0 * 0.42).abs() < 0.01);
        assert!((x - (2048.0 - side / 2.0)).abs() < 0.01);
        let (x, y, _) = quick_crop_rect(4096.0, 4096.0, 0.0, 0.0).unwrap();
        assert_eq!((x, y), (0.0, 0.0));
        assert_eq!(quick_crop_rect(0.0, 100.0, 0.0, 0.0), None);
    }

    #[test]
    fn player_marker_detection_finds_red_triangle() {
        let (w, h) = (1920usize, 1080usize);
        let mut frame = vec![0u8; w * h * 4];
        for i in 0..w * h {
            frame[i * 4] = 190;
            frame[i * 4 + 1] = 182;
            frame[i * 4 + 2] = 165;
            frame[i * 4 + 3] = 255;
        }
        // Dark-red triangle centred ~(960, 540).
        for y in 520i32..562 {
            let half = ((y - 520) as f64 * 0.55) as i32;
            for x in (960 - half)..=(960 + half) {
                let i = (y as usize * w + x as usize) * 4;
                frame[i] = 150;
                frame[i + 1] = 38;
                frame[i + 2] = 34;
            }
        }
        let transform = crate::vision::map_locate::MapTransform {
            s: 0.5,
            ox: 100.0,
            oy: 50.0,
            score: 1.0,
        };
        let pos = detect_player_marker(&frame, w, h, &transform, &[]).expect("marker detected");
        // Centre (960, ~548) -> map ((960-100)/0.5, (548-50)/0.5).
        assert!((pos.0 - 1720.0).abs() < 12.0, "x={}", pos.0);
        assert!((pos.1 - 996.0).abs() < 16.0, "y={}", pos.1);
        // Excluded when an overlay marker sits on it.
        assert!(detect_player_marker(&frame, w, h, &transform, &[(960, 545)]).is_none());
    }

    #[test]
    fn live_capture_enable_disable_and_suppress() {
        let mut live = LiveCapture::start("HUNGER".to_string(), std::env::temp_dir());
        live.enable();
        assert!(live.status().running);
        assert!(live.controller_snapshot().enabled());
        live.suppress(true);
        assert!(live.controller_snapshot().suppressed());
        assert!(live.visible_frame().is_none());
        live.disable();
        assert!(!live.status().running);
        assert!(!live.controller_snapshot().enabled());
    }

    #[test]
    fn capture_fps_roundtrips_and_clamps() {
        let live = LiveCapture::start("HUNGER".to_string(), std::env::temp_dir());
        assert_eq!(live.capture_fps(), 10);
        live.set_capture_fps(20);
        assert_eq!(live.capture_fps(), 20);
        live.set_capture_fps(5);
        assert_eq!(live.capture_fps(), 5);
        live.set_capture_fps(0);
        assert_eq!(live.capture_fps(), 1);
        live.set_capture_fps(999);
        assert_eq!(live.capture_fps(), 30);
    }

    #[test]
    fn parse_dimensions_from_ffmpeg_info() {
        let info = "Input #0, mov,mp4_from_search_index, from 'hunger.mp4':\n  \
            Stream #0:0[0x1](und): Video: hevc (Main 10) (hvc1 / 0x31637668), \
            yuv420p10le(tv, bt709), 2560x1440, 60 fps, 59.94 tbr, 60k tbn\n  \
            Stream #0:1(und): Audio: aac (LC), 48000 Hz, stereo";
        assert_eq!(parse_dimensions(info), Some((2560, 1440)));
        assert_eq!(parse_dimensions("Stream #0:1: Audio: aac, 48000 Hz"), None);
        assert_eq!(parse_dimensions(""), None);
        let with_duration = "  Duration: 00:00:22.87, start: 0.000000, bitrate: 15117 kb/s";
        let parsed = parse_duration(with_duration).expect("duration should parse");
        assert!((parsed - 22.87).abs() < 0.01, "got {parsed}");
        assert_eq!(parse_duration("no duration here"), None);
    }

    #[test]
    fn luma_samples_and_changed_area_find_the_changed_corner() {
        let (w, h) = (48usize, 48usize);
        let mut data = vec![0u8; w * h * 4];
        let frame = OwnedFrame {
            width: w,
            height: h,
            data: data.clone(),
        };
        let baseline = luma_samples(&frame);
        // 24px step starting at 12: samples at (12,12), (36,12), (12,36), (36,36).
        assert_eq!(baseline.len(), 4);
        assert_eq!(changed_area(&baseline, Some(&baseline), w, h), (0.0, None));
        // No baseline always reports a whole-frame change.
        assert_eq!(changed_area(&baseline, None, w, h).0, 1.0);

        let p = (12 * w + 12) * 4;
        data[p] = 255;
        data[p + 1] = 255;
        data[p + 2] = 255;
        data[p + 3] = 255;
        let changed = OwnedFrame {
            width: w,
            height: h,
            data,
        };
        let samples = luma_samples(&changed);
        assert_eq!(samples[0], 255);
        let (share, bx) = changed_area(&samples, Some(&baseline), w, h);
        assert_eq!(share, 0.25);
        // The changed sample's box extends one step past it, clamped to the frame.
        assert_eq!(
            bx,
            Some(RegionRect {
                x: 0,
                y: 0,
                w: 48,
                h: 48
            })
        );
        assert_eq!(changed_share(&samples, &baseline), 0.25);
        assert_eq!(changed_share(&samples, &samples), 0.0);
    }

    #[test]
    fn video_replay_enable_disable_does_not_hang() {
        let mut live = LiveCapture::start_video(
            std::env::temp_dir().join("ho-no-such-video.mp4"),
            std::env::temp_dir(),
        );
        live.enable();
        assert!(live.status().running);
        live.disable();
        assert!(!live.status().running);
    }

    #[test]
    fn visible_frame_requires_enabled_and_unsuppressed_controller() {
        let mut live = LiveCapture::start("HUNGER".to_string(), std::env::temp_dir());
        live.enable();
        let mut controller = live.controller.lock().unwrap_or_else(|e| e.into_inner());
        controller.publish(MarkerFrame {
            width: 1920,
            height: 1080,
            badges: vec![ItemBadge::default()],
            quests: Vec::new(),
            show_legends: true,
            show_marker_images: false,
            marker_opacity: 1.0,
            legend_position: Default::default(),
            quick_map: None,
        });
        drop(controller);
        assert!(live.visible_frame().is_some());
        live.suppress(true);
        assert!(live.visible_frame().is_none());
    }
}
