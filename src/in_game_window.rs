// Native always-on-top, borderless, transparent and click-through marker window.
// The window's lifetime is controlled by MarkerController.

use glutin::{
    config::{ConfigTemplateBuilder, GlConfig},
    context::{NotCurrentContext, NotCurrentGlContext, PossiblyCurrentGlContext},
    display::{GetGlDisplay, GlDisplay},
    surface::{Surface, SurfaceAttributesBuilder, WindowSurface},
};
use raw_window_handle::HasWindowHandle;
use winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    event_loop::EventLoop,
    window::{Window, WindowAttributes, WindowLevel},
};

use crate::{marker_surface::MarkerSurfaceOptions, markers::MarkerFrame, platform::PlatformEvent};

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
        .with_title(crate::platform::OVERLAY_WINDOW_TITLES[1])
        .with_inner_size(PhysicalSize::new(w, h))
        .with_position(PhysicalPosition::new(x, y))
        .with_visible(false)
        .with_transparent(true)
        .with_active(false)
        .with_decorations(false)
        .with_resizable(false)
        .with_window_level(WindowLevel::AlwaysOnTop)
}

/// Creates the marker window and its GL surface, returning the context
/// *not current* so the marker presenter thread can own it (make it current
/// there). The version guard runs against a briefly-current context first.
pub fn create_marker_surface(
    event_loop: &EventLoop<PlatformEvent>,
    bounds: (i32, i32, u32, u32),
) -> (Window, Surface<WindowSurface>, NotCurrentContext) {
    let attributes = create_marker_attributes(bounds);
    let (window, config) = glutin_winit::DisplayBuilder::new()
        .with_window_attributes(Some(attributes))
        .build(
            event_loop,
            ConfigTemplateBuilder::new().with_alpha_size(8),
            |configs| {
                configs
                    .reduce(|best, current| {
                        if current.num_samples() < best.num_samples() {
                            current
                        } else {
                            best
                        }
                    })
                    .expect("no compatible OpenGL config for marker window")
            },
        )
        .expect("failed to create marker window");
    let window = window.expect("marker window creation returned no window");
    let raw_window = window
        .window_handle()
        .expect("failed to get marker window handle")
        .as_raw();
    let not_current =
        crate::gl_context::create_context_with_fallbacks(&config.display(), &config, raw_window)
            .expect(
                "failed to create marker OpenGL context (tried 3.3 core, then 3.0 compatibility)",
            );
    let (_, _, width, height) = bounds;
    let surface_attributes = SurfaceAttributesBuilder::<WindowSurface>::new()
        .with_srgb(Some(true))
        .build(
            raw_window,
            std::num::NonZeroU32::new(width.max(1)).unwrap(),
            std::num::NonZeroU32::new(height.max(1)).unwrap(),
        );
    let surface = unsafe {
        config
            .display()
            .create_window_surface(&config, &surface_attributes)
            .expect("failed to create marker OpenGL surface")
    };
    let context = not_current
        .make_current(&surface)
        .expect("failed to make marker OpenGL context current");
    // Same <3.0 guard as the main window (see `create_window` in main.rs).
    let _ = crate::gl_context::require_supported_version(|name| {
        context.display().get_proc_address(name).cast()
    });
    let not_current = context
        .make_not_current()
        .expect("failed to make marker OpenGL context not current");
    (window, surface, not_current)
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
            show_legends: true,
            show_marker_images: false,
            marker_opacity: 1.0,
            legend_position: Default::default(),
            badge_style: Default::default(),
        };
        let surface = InGameMarkerWindow::new(frame, (0, 0, 1920, 1080));
        assert_eq!(surface.bounds(), (0, 0, 1920, 1080));
        assert!(surface.options().click_through);
    }
}
