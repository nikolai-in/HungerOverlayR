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
    markers::{BadgeKind, ItemBadge, MarkerController, MarkerFrame, QuestMarker},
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

pub mod hover_teach;
mod marker_images;
mod supervisor;
mod video;

use supervisor::Supervisor;
pub use hover_teach::{best_title_match, best_title_match_scored, tooltip_rect_for_cell};
pub(crate) use hover_teach::quick_hold_down;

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
    /// Foreground gate snapshot from the UI side: the game or an
    /// overlay window was active when the config was pushed.
    pub quick_map_allowed: bool,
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
    /// In-game badge appearance (Marker Editor).
    pub badge_style: crate::markers::BadgeStyle,
}

/// The `LiveBadgeConfig` slices `process_map_frame` needs. Named
/// fields instead of an anonymous tuple threaded through the
/// supervisor's frame handlers.
#[derive(Clone)]
struct MapFrameInputs {
    pinned_quests: Vec<String>,
    tracked_quests: Vec<String>,
    done_quests: Vec<String>,
    map_pins: Vec<String>,
    min_chance: f64,
    show_legends: bool,
    show_images: bool,
    hidden_items: Vec<String>,
    marker_opacity: f32,
    obj_done: Vec<String>,
    legend_position: crate::markers::LegendPosition,
    badge_style: crate::markers::BadgeStyle,
}

impl MapFrameInputs {
    fn from_config(config: &LiveBadgeConfig) -> Self {
        Self {
            pinned_quests: config.pinned_quests.clone(),
            tracked_quests: config.tracked_quests.clone(),
            done_quests: config.done_quests.clone(),
            map_pins: config.map_pins.clone(),
            min_chance: config.min_chance,
            show_legends: config.show_legends,
            show_images: config.show_marker_images,
            hidden_items: config.hidden_items.clone(),
            marker_opacity: config.marker_opacity,
            obj_done: config.obj_done.clone(),
            legend_position: config.legend_position,
            badge_style: config.badge_style.clone(),
        }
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
    /// Point the supervisor at a different data folder (after a
    /// game-data download into %APPDATA%): caches are dropped and
    /// the icon index/maps reload from the new folder.
    SetDataDir(PathBuf),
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

    /// Repoint the supervisor at a new data folder (after a
    /// game-data download); index/maps reload from there.
    pub fn set_data_dir(&self, dir: PathBuf) {
        let _ = self.cmd_tx.send(LiveCaptureCommand::SetDataDir(dir));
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
            && controller
                .frame()
                .is_some_and(|f| !f.badges.is_empty() || !f.quests.is_empty())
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
        for chunk in raw.as_chunks_mut::<4>().0 {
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
    use super::hover_teach::{detect_player_marker, lines_in_tooltip_zone, PendingTeach};
    use super::supervisor::{changed_area, changed_share, luma_samples};
    use super::video::{parse_dimensions, parse_duration};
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
            badge_style: Default::default(),
        });
        drop(controller);
        assert!(live.visible_frame().is_some());
        live.suppress(true);
        assert!(live.visible_frame().is_none());
    }
}
