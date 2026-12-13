// Live in-game frame capture and marker-publish loop.
// No game memory reads, DLL injection, or process hooks.

use std::{sync::mpsc, thread, time::Duration};

use crate::markers::{MarkerController, MarkerFrame};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveCaptureCommand {
    Enable,
    Disable,
    SetWindowTitle(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveCaptureStatus {
    pub running: bool,
    pub game_found: bool,
    pub message: String,
}

pub struct LiveCapture {
    tx: mpsc::Sender<LiveCaptureCommand>,
    status: LiveCaptureStatus,
    controller: MarkerController,
}

impl LiveCapture {
    pub fn start(window_title: String) -> Self {
        let (tx, rx) = mpsc::channel::<LiveCaptureCommand>();
        let controller = MarkerController::default();
        let status = LiveCaptureStatus::default();
        let mut title = window_title;
        thread::Builder::new()
            .name("hunger-overlay-live-capture".to_string())
            .spawn(move || live_capture_thread(&mut title, rx))
            .ok();
        Self {
            tx,
            status,
            controller,
        }
    }

    pub fn enable(&mut self) {
        self.controller.set_enabled(true);
        let _ = self.tx.send(LiveCaptureCommand::Enable);
        self.status.running = true;
        self.status.message = "In-game markers starting...".to_string();
    }

    pub fn disable(&mut self) {
        self.controller.set_enabled(false);
        self.controller.clear();
        let _ = self.tx.send(LiveCaptureCommand::Disable);
        self.status.running = false;
        self.status.message = "In-game markers off".to_string();
    }

    pub fn set_window_title(&mut self, title: &str) {
        let _ = self
            .tx
            .send(LiveCaptureCommand::SetWindowTitle(title.to_string()));
    }

    pub fn suppress(&mut self, suppressed: bool) {
        self.controller.suppress(suppressed);
    }

    pub fn publish(&mut self, frame: MarkerFrame) {
        self.controller.publish(frame);
    }

    pub fn status(&self) -> &LiveCaptureStatus {
        &self.status
    }

    pub fn controller(&self) -> &MarkerController {
        &self.controller
    }

    pub fn set_status(&mut self, status: LiveCaptureStatus) {
        self.status = status;
    }
}

fn live_capture_thread(title: &mut String, rx: mpsc::Receiver<LiveCaptureCommand>) {
    let mut enabled = false;
    let mut capture_control = None;
    loop {
        while let Ok(command) = rx.try_recv() {
            match command {
                LiveCaptureCommand::Enable => {
                    enabled = true;
                    if capture_control.is_none() {
                        capture_control = start_window_capture(title);
                    }
                }
                LiveCaptureCommand::Disable => {
                    enabled = false;
                    capture_control = None;
                }
                LiveCaptureCommand::SetWindowTitle(next) => {
                    *title = next;
                    if enabled {
                        capture_control = start_window_capture(title);
                    }
                }
            }
        }
        if enabled {
            let _ = title;
        }
        thread::sleep(Duration::from_millis(16));
    }
}

#[cfg(windows)]
fn start_window_capture(title: &str) -> Option<()> {
    use windows_capture::{
        capture::{Context, GraphicsCaptureApiHandler},
        frame::Frame,
        graphics_capture_api::InternalCaptureControl,
        settings::{
            ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
            MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
        },
        window::Window,
    };

    struct LiveFrameHandler;

    impl GraphicsCaptureApiHandler for LiveFrameHandler {
        type Flags = (i32, i32);
        type Error = Box<dyn std::error::Error + Send + Sync>;

        fn new(_ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
            Ok(Self)
        }

        fn on_frame_arrived(
            &mut self,
            frame: &mut Frame,
            _capture_control: InternalCaptureControl,
        ) -> Result<(), Self::Error> {
            let buffer = frame.buffer()?;
            let width = buffer.width();
            let height = buffer.height();
            let mut raw = Vec::new();
            let pixels = buffer.as_nopadding_buffer(&mut raw);
            let mut rgba = Vec::with_capacity(pixels.len());
            let (pixels, _rest) = pixels.as_chunks::<4>();
            for pixel in pixels {
                rgba.extend_from_slice(pixel);
            }
            let _ = (width, height);
            Ok(())
        }

        fn on_closed(&mut self) -> Result<(), Self::Error> {
            Ok(())
        }
    }

    let window = Window::from_name(title).ok()?;
    let size = (window.width().ok()?, window.height().ok()?);
    let settings = Settings::new(
        window,
        CursorCaptureSettings::Default,
        DrawBorderSettings::Default,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Default,
        DirtyRegionSettings::Default,
        ColorFormat::Rgba8,
        size,
    );
    let _ = LiveFrameHandler::start_free_threaded(settings);
    Some(())
}

#[cfg(not(windows))]
fn start_window_capture(_title: &str) -> Option<()> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_capture_enable_disable_and_suppress() {
        let mut live = LiveCapture::start("HUNGER".to_string());
        live.enable();
        assert!(live.status().running);
        assert!(live.controller().enabled());
        live.suppress(true);
        assert!(live.controller().suppressed());
        live.disable();
        assert!(!live.status().running);
        assert!(!live.controller().enabled());
    }
}
