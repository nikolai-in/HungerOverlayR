// Live in-game frame capture and marker-publish loop.
// No game memory reads, DLL injection, or process hooks.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use crate::{
    keep::{badge_for, ItemBadge as KeepItemBadge, MarkerKinds},
    markers::{BadgeKind, ItemBadge, MarkerController, MarkerFrame},
    vision::{
        icon_index::{load_icon_index, IconIndex},
        image::Frame as VisionFrame,
        recognise::{CellStatus, Recogniser},
    },
};

#[derive(Clone, Debug, PartialEq)]
pub struct LiveBadgeConfig {
    pub badges: BTreeMap<String, KeepItemBadge>,
    pub kinds: MarkerKinds,
}

#[derive(Clone, Debug)]
pub struct OwnedFrame {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LiveCaptureCommand {
    Enable,
    Disable,
    SetWindowTitle(String),
    SetConfig(Box<LiveBadgeConfig>),
}

#[derive(Clone, Debug)]
enum LiveMessage {
    Command(LiveCaptureCommand),
    Frame(OwnedFrame),
    Closed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveCaptureStatus {
    pub running: bool,
    pub game_found: bool,
    pub message: String,
}

pub struct LiveCapture {
    tx: mpsc::SyncSender<LiveMessage>,
    status: Arc<Mutex<LiveCaptureStatus>>,
    controller: Arc<Mutex<MarkerController>>,
}

impl LiveCapture {
    pub fn start(window_title: String, data_dir: PathBuf) -> Self {
        let (tx, rx) = mpsc::sync_channel::<LiveMessage>(64);
        let status = Arc::new(Mutex::new(LiveCaptureStatus::default()));
        let controller = Arc::new(Mutex::new(MarkerController::default()));
        let thread_status = Arc::clone(&status);
        let thread_controller = Arc::clone(&controller);
        let handler_tx = tx.clone();
        thread::Builder::new()
            .name("hunger-overlay-live-capture".to_string())
            .spawn(move || {
                let mut supervisor = Supervisor {
                    title: window_title,
                    data_dir,
                    enabled: false,
                    config: None,
                    index: None,
                    recogniser: None,
                    capture_control: None,
                    game_window: None,
                    game_in_front: true,
                    front_candidate: None,
                    last_frame_at: None,
                    last_relayout: None,
                    last_start_attempt: Instant::now() - Duration::from_secs(3),
                    tx: handler_tx,
                    status: thread_status,
                    controller: thread_controller,
                };
                supervisor.run(rx);
            })
            .ok();
        Self {
            tx,
            status,
            controller,
        }
    }

    pub fn enable(&mut self) {
        self.controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_enabled(true);
        self.set_status(true, false, "In-game markers starting...");
        let _ = self
            .tx
            .send(LiveMessage::Command(LiveCaptureCommand::Enable));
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
        self.set_status(false, false, "In-game markers off");
        let _ = self
            .tx
            .send(LiveMessage::Command(LiveCaptureCommand::Disable));
    }

    pub fn set_window_title(&mut self, title: &str) {
        let _ = self
            .tx
            .send(LiveMessage::Command(LiveCaptureCommand::SetWindowTitle(
                title.to_string(),
            )));
    }

    pub fn set_config(&mut self, config: LiveBadgeConfig) {
        let _ = self
            .tx
            .send(LiveMessage::Command(LiveCaptureCommand::SetConfig(
                Box::new(config),
            )));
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

    pub fn controller_snapshot(&self) -> MarkerController {
        self.controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn visible_frame(&self) -> Option<MarkerFrame> {
        let controller = self.controller.lock().unwrap_or_else(|e| e.into_inner());
        if controller.enabled() && !controller.suppressed() {
            controller.frame().cloned()
        } else {
            None
        }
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

struct Supervisor {
    title: String,
    data_dir: PathBuf,
    enabled: bool,
    config: Option<LiveBadgeConfig>,
    index: Option<IconIndex>,
    recogniser: Option<Recogniser>,
    capture_control: Option<CaptureHandle>,
    game_window: Option<GameWindow>,
    game_in_front: bool,
    front_candidate: Option<(bool, Instant)>,
    last_frame_at: Option<Instant>,
    last_relayout: Option<Instant>,
    last_start_attempt: Instant,
    tx: mpsc::SyncSender<LiveMessage>,
    status: Arc<Mutex<LiveCaptureStatus>>,
    controller: Arc<Mutex<MarkerController>>,
}

impl Supervisor {
    fn run(&mut self, rx: mpsc::Receiver<LiveMessage>) {
        loop {
            let message = match rx.recv_timeout(Duration::from_millis(16)) {
                Ok(message) => message,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if self.enabled && self.capture_control.is_none() && self.config.is_some() {
                        self.try_start_capture();
                    }
                    if self.enabled {
                        self.check_stall();
                    }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };

            match message {
                LiveMessage::Command(command) => self.handle_command(command),
                LiveMessage::Closed => self.handle_closed(),
                LiveMessage::Frame(frame) => {
                    let mut latest = frame;
                    while let Ok(next) = rx.try_recv() {
                        match next {
                            LiveMessage::Frame(frame) => latest = frame,
                            LiveMessage::Command(command) => self.handle_command(command),
                            LiveMessage::Closed => self.handle_closed(),
                        }
                    }
                    if self.enabled {
                        self.process_frame(latest);
                    }
                }
            }
        }
    }

    fn handle_command(&mut self, command: LiveCaptureCommand) {
        match command {
            LiveCaptureCommand::Enable => {
                self.enabled = true;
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
        }
    }

    fn ensure_index(&mut self) {
        if self.index.is_none() {
            match load_icon_index(&self.data_dir) {
                Some(index) => {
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
        match start_window_capture(&self.title, &self.tx) {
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

    fn stop_capture(&mut self) {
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
        self.stop_capture();
        self.last_frame_at = None;
        self.front_candidate = None;
        self.controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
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

    fn process_frame(&mut self, frame: OwnedFrame) {
        self.last_frame_at = Some(Instant::now());
        let (Some(index), Some(recogniser), Some(config)) = (
            self.index.as_ref(),
            self.recogniser.as_mut(),
            self.config.as_ref(),
        ) else {
            return;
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
                }
            }
        }
        let foreground = self.game_in_front;

        {
            let mut controller = self.controller.lock().unwrap_or_else(|e| e.into_inner());
            controller.suppress(!foreground);
        }
        if !foreground {
            self.set_status(true, true, "Waiting for the game window to be in front...");
            return;
        }

        let vision_frame = VisionFrame::new(&frame.data, frame.width, frame.height);
        // Re-search the grid about once a second, like the Electron scanner:
        // a relayout scan matches changed cells eagerly, while cheap re-reads
        // in between reuse the cache. Without it the layout (and pending
        // two-scan debounce) never refreshes on live, animated frames.
        let relayout = self
            .last_relayout
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
        if relayout {
            self.last_relayout = Some(Instant::now());
        }
        let result = recogniser.recognise(&vision_frame, index, false, relayout, None);
        if !result.open {
            self.controller
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            self.set_status(true, true, "Watching game window for inventory markers...");
            return;
        }

        let mut badges = Vec::new();
        for cell in &result.cells {
            if !matches!(cell.status, CellStatus::Item | CellStatus::Shared) {
                continue;
            }
            let paths: Vec<String> = cell.items.iter().map(|item| item.path.clone()).collect();
            if paths.is_empty() {
                continue;
            }
            let Some(resolved) = badge_for(&paths, &config.badges, &config.kinds) else {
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
        };
        self.controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .publish(marker_frame);
        self.set_status(
            true,
            true,
            format!(
                "Watching game window · {} item badge{}",
                badges.len(),
                if badges.len() == 1 { "" } else { "s" }
            ),
        );
    }

    fn set_status(&self, running: bool, game_found: bool, message: impl Into<String>) {
        let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
        status.running = running;
        status.game_found = game_found;
        status.message = message.into();
    }
}

#[cfg(windows)]
struct LiveFrameHandler {
    sender: mpsc::SyncSender<LiveMessage>,
}

#[cfg(windows)]
impl windows_capture::capture::GraphicsCaptureApiHandler for LiveFrameHandler {
    type Flags = mpsc::SyncSender<LiveMessage>;
    type Error = Box<dyn std::error::Error + Send + Sync>;

    fn new(ctx: windows_capture::capture::Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self { sender: ctx.flags })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut windows_capture::frame::Frame,
        _capture_control: windows_capture::graphics_capture_api::InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        use windows_capture::settings::ColorFormat;

        let buffer = frame.buffer()?;
        let width = buffer.width() as usize;
        let height = buffer.height() as usize;
        let color_format = buffer.color_format();
        let mut raw = Vec::new();
        let pixels = buffer.as_nopadding_buffer(&mut raw).to_vec();
        let (chunks, _rest) = pixels.as_chunks::<4>();
        let mut rgba = Vec::with_capacity(chunks.len() * 4);
        for pixel in chunks {
            match color_format {
                ColorFormat::Bgra8 => {
                    rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]])
                }
                _ => rgba.extend_from_slice(pixel),
            }
        }
        let _ = self.sender.try_send(LiveMessage::Frame(OwnedFrame {
            width,
            height,
            data: rgba,
        }));
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        let _ = self.sender.try_send(LiveMessage::Closed);
        Ok(())
    }
}

#[cfg(windows)]
fn start_window_capture(
    title: &str,
    tx: &mpsc::SyncSender<LiveMessage>,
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
        tx.clone(),
    );
    let control = LiveFrameHandler::start_free_threaded(settings).ok()?;
    Some((control, capture_window))
}

#[cfg(not(windows))]
fn start_window_capture(
    _title: &str,
    _tx: &mpsc::SyncSender<LiveMessage>,
) -> Option<(CaptureHandle, GameWindow)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn visible_frame_requires_enabled_and_unsuppressed_controller() {
        let mut live = LiveCapture::start("HUNGER".to_string(), std::env::temp_dir());
        live.enable();
        let mut controller = live.controller.lock().unwrap_or_else(|e| e.into_inner());
        controller.publish(MarkerFrame {
            width: 1920,
            height: 1080,
            badges: vec![ItemBadge::default()],
            quests: Vec::new(),
        });
        drop(controller);
        assert!(live.visible_frame().is_some());
        live.suppress(true);
        assert!(live.visible_frame().is_none());
    }
}
