// Native always-on-top, borderless, transparent and click-through marker window.
// The window's lifetime is controlled by MarkerController.

use winit::{
    dpi::{LogicalSize, PhysicalPosition},
    window::{WindowAttributes, WindowLevel},
};

use crate::{marker_surface::MarkerSurfaceOptions, markers::MarkerFrame};

pub struct InGameMarkerWindow {
    options: MarkerSurfaceOptions,
    frame: Option<MarkerFrame>,
    bounds: (i32, i32, u32, u32),
}

impl InGameMarkerWindow {
    pub fn new(frame: MarkerFrame, bounds: (i32, i32, u32, u32)) -> Self {
        Self {
            options: MarkerSurfaceOptions::default(),
            frame: Some(frame),
            bounds,
        }
    }

    pub fn options(&self) -> MarkerSurfaceOptions {
        self.options
    }

    pub fn bounds(&self) -> (i32, i32, u32, u32) {
        self.bounds
    }

    pub fn frame(&self) -> Option<&MarkerFrame> {
        self.frame.as_ref()
    }

    pub fn set_frame(&mut self, frame: MarkerFrame) {
        self.frame = Some(frame);
    }

    pub fn clear(&mut self) {
        self.frame = None;
    }
}

pub fn create_marker_attributes(bounds: (i32, i32, u32, u32)) -> WindowAttributes {
    let (x, y, w, h) = bounds;
    WindowAttributes::default()
        .with_title("HUNGER Overlay Markers")
        .with_inner_size(LogicalSize::new(w as f64, h as f64))
        .with_position(PhysicalPosition::new(x, y))
        .with_transparent(true)
        .with_decorations(false)
        .with_resizable(false)
        .with_window_level(WindowLevel::AlwaysOnTop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_window_starts_at_the_requested_display_bounds() {
        let frame = MarkerFrame {
            width: 1920,
            height: 1080,
            badges: Vec::new(),
            quests: Vec::new(),
        };
        let surface = InGameMarkerWindow::new(frame, (0, 0, 1920, 1080));
        assert_eq!(surface.bounds(), (0, 0, 1920, 1080));
        assert!(surface.options().click_through);
    }
}
