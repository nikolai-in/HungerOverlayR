use hunger_overlay_native::{
    app::App,
    platform::{self, HotkeyEvent, PlatformEvent},
};

use std::{
    num::NonZeroU32,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use glow::HasContext;
use glutin::{
    config::{ConfigTemplateBuilder, GlConfig},
    context::{NotCurrentGlContext, PossiblyCurrentContext, PossiblyCurrentGlContext},
    display::{GetGlDisplay, GlDisplay},
    surface::{GlSurface, Surface, SurfaceAttributesBuilder, WindowSurface},
};
use imgui::{Context, FontSource, StyleColor};
use imgui_glow_renderer::AutoRenderer;
use imgui_winit_support::{winit, HiDpiMode, WinitPlatform};
use raw_window_handle::HasWindowHandle;
use winit::{
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{ElementState, Event, MouseButton, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    monitor::MonitorHandle,
    window::{Window, WindowAttributes, WindowLevel},
};

struct PointerGesture {
    edges: hunger_overlay_native::window_bounds::ResizeEdges,
    start_cursor: (i32, i32),
    start_bounds: hunger_overlay_native::window_bounds::Rect,
    drag_offset: Option<(i32, i32)>,
}

fn main() {
    let initial_app = App::load();
    let initial_font_scale = initial_app.font_scale();
    let initial_bounds = initial_app.saved_bounds();
    let (event_loop, window, surface, gl_context) = create_window(initial_bounds);
    let event_proxy = event_loop.create_proxy();
    let (mut platform, mut imgui) = initialize_imgui(&window);
    let gl = unsafe {
        glow::Context::from_loader_function_cstr(|name| {
            gl_context.display().get_proc_address(name).cast()
        })
    };
    let mut renderer =
        AutoRenderer::new(gl, &mut imgui).expect("failed to initialize ImGui renderer");
    let gl_for_ui = renderer.gl_context().clone();
    let mut images = hunger_overlay_native::ui_images::UiImages::default();
    let mut app = initial_app;
    imgui.io_mut().font_global_scale = (1.0 / platform.hidpi_factor()) as f32 * initial_font_scale;
    let marker_bounds = window
        .current_monitor()
        .map(|monitor| {
            let position = monitor.position();
            let size = monitor.size();
            (position.x, position.y, size.width, size.height)
        })
        .or_else(|| {
            window.primary_monitor().map(|monitor| {
                let position = monitor.position();
                let size = monitor.size();
                (position.x, position.y, size.width, size.height)
            })
        })
        .unwrap_or((0, 0, 1920, 1080));
    let (marker_window, marker_surface, marker_context) =
        hunger_overlay_native::in_game_window::create_marker_surface(&event_loop, marker_bounds);
    let marker_window_id = marker_window.id();
    // Dear ImGui allows only one global context, so markers are drawn as a
    // second frame of the main context and rendered into the marker GL
    // context with its own renderer (its own copy of the font atlas).
    let marker_gl = unsafe {
        glow::Context::from_loader_function_cstr(|name| {
            marker_context.display().get_proc_address(name).cast()
        })
    };
    let mut marker_renderer =
        AutoRenderer::new(marker_gl, &mut imgui).expect("failed to initialize marker renderer");
    let mut marker_size = (marker_bounds.2, marker_bounds.3);
    let mut last_marker_render = Instant::now() - Duration::from_secs(1);
    // Last marker frame actually presented to the layered window. Skipping
    // unchanged frames avoids a Mesa render + 14MB readback + GDI present
    // on the UI thread 10x/second, which starves click handling.
    let mut last_presented_marker_frame: Option<hunger_overlay_native::markers::MarkerFrame> = None;
    // Reused BGRA readback buffer + the presenter thread that owns the
    // costly DIB copy / UpdateLayeredWindow work (see spawn_marker_presenter).
    let mut marker_pixels: Vec<u8> = Vec::new();
    let marker_present_tx = spawn_marker_presenter();
    if let Err(error) = platform::set_marker_passthrough(&marker_window) {
        eprintln!("Couldn't make marker window transparent and click-through: {error}");
    }
    let mut marker_visible = false;
    let _hotkeys = match platform::Hotkeys::start(event_proxy) {
        Ok(hotkeys) => {
            eprintln!("Registered Ctrl+Shift+H and Ctrl+Shift+L.");
            Some(hotkeys)
        }
        Err(error) => {
            eprintln!("Global hotkeys unavailable: {error}");
            None
        }
    };
    if app.click_through_enabled() {
        if let Err(error) = platform::set_click_through(&window, true) {
            eprintln!("Couldn't enable click-through: {error}");
        }
    }
    let mut visible = true;
    let mut last_frame = Instant::now();
    let mut cursor_pos: Option<(i32, i32)> = None;
    let mut pointer_down = false;
    let mut pointer_gesture: Option<PointerGesture> = None;
    let mut pending_bounds: Option<hunger_overlay_native::window_bounds::Rect> = None;
    let mut last_bounds_save = Instant::now() - Duration::from_secs(1);
    let mut last_game_window_check = Instant::now() - Duration::from_secs(3);

    #[allow(deprecated)]
    event_loop
        .run(move |event, target| {
            if let Event::WindowEvent {
                event: window_event,
                ..
            } = &event
            {
                match window_event {
                    WindowEvent::CursorMoved { position, .. } => {
                        // Winit cursor positions are relative to the client area.
                        let local_cursor = (position.x.round() as i32, position.y.round() as i32);
                        cursor_pos = Some(local_cursor);
                        if pointer_down && !app.click_through_enabled() {
                            let screen_cursor = window
                                .outer_position()
                                .map(|outer| (outer.x + local_cursor.0, outer.y + local_cursor.1))
                                .unwrap_or(local_cursor);
                            if let Some(gesture) = &pointer_gesture {
                                if gesture.edges.any() {
                                    let scale = window.scale_factor().max(0.01);
                                    let min_width = (300.0 * scale).ceil() as i32;
                                    let min_height = (360.0 * scale).ceil() as i32;
                                    let bounds =
                                        hunger_overlay_native::window_bounds::resized_bounds(
                                            gesture.start_bounds,
                                            gesture.start_cursor,
                                            screen_cursor,
                                            gesture.edges,
                                            min_width,
                                            min_height,
                                        );
                                    window.set_outer_position(PhysicalPosition::new(
                                        bounds.x, bounds.y,
                                    ));
                                    let _ = window.request_inner_size(PhysicalSize::new(
                                        bounds.width.max(1) as u32,
                                        bounds.height.max(1) as u32,
                                    ));
                                } else if let Some(offset) = gesture.drag_offset {
                                    window.set_outer_position(PhysicalPosition::new(
                                        screen_cursor.0 - offset.0,
                                        screen_cursor.1 - offset.1,
                                    ));
                                }
                            }
                        }
                    }
                    WindowEvent::MouseInput {
                        state,
                        button: MouseButton::Left,
                        ..
                    } => {
                        pointer_down = *state == ElementState::Pressed;
                        if pointer_down {
                            if !app.click_through_enabled() {
                                if let Some(cursor) = cursor_pos {
                                    if let Ok(outer) = window.outer_position() {
                                        let scale = window.scale_factor().max(0.01);
                                        let inner = window.inner_size();
                                        // cursor_pos is already client-local.
                                        let local_x = cursor.0;
                                        let local_y = cursor.1;
                                        let threshold = (8.0 * scale).ceil() as i32;
                                        let edges =
                                            hunger_overlay_native::window_bounds::resize_edges(
                                                local_x,
                                                local_y,
                                                inner.width,
                                                inner.height,
                                                threshold,
                                            );
                                        let start_bounds =
                                            hunger_overlay_native::window_bounds::Rect {
                                                x: outer.x,
                                                y: outer.y,
                                                width: inner.width as i32,
                                                height: inner.height as i32,
                                            };
                                        let drag_offset = if edges.any() {
                                            None
                                        } else if local_y <= (34.0 * scale).ceil() as i32 {
                                            Some((local_x, local_y))
                                        } else {
                                            None
                                        };
                                        pointer_gesture = if edges.any() || drag_offset.is_some() {
                                            Some(PointerGesture {
                                                edges,
                                                start_cursor: (
                                                    outer.x + cursor.0,
                                                    outer.y + cursor.1,
                                                ),
                                                start_bounds,
                                                drag_offset,
                                            })
                                        } else {
                                            None
                                        };
                                    }
                                }
                            }
                        } else {
                            pointer_gesture = None;
                            if let Some(bounds) = pending_bounds.take() {
                                app.save_bounds(bounds);
                                last_bounds_save = Instant::now();
                            }
                        }
                    }
                    _ => {}
                }
            }
            match event {
                Event::WindowEvent {
                    window_id,
                    event: marker_event,
                } if window_id == marker_window_id => match marker_event {
                    // Marker frames are rendered from the main window's
                    // redraw (single ImGui context); nothing to do here.
                    WindowEvent::RedrawRequested => {}
                    WindowEvent::Resized(size) => {
                        marker_size = (size.width, size.height);
                        if let (Some(width), Some(height)) =
                            (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                        {
                            marker_surface.resize(&marker_context, width, height);
                        }
                    }
                    WindowEvent::CloseRequested => {
                        marker_visible = false;
                        marker_window.set_visible(false);
                    }
                    _ => {}
                },
                Event::NewEvents(_) => {
                    let now = Instant::now();
                    imgui
                        .io_mut()
                        .update_delta_time(now.duration_since(last_frame));
                    last_frame = now;
                }
                Event::UserEvent(PlatformEvent::Hotkey(HotkeyEvent::ToggleOverlay)) => {
                    visible = !visible;
                    window.set_visible(visible);
                }
                Event::UserEvent(PlatformEvent::Hotkey(HotkeyEvent::ToggleClickThrough)) => {
                    app.toggle_click_through();
                    let enabled = app.click_through_enabled();
                    let _ = app.take_click_through_changed();
                    if let Err(error) = platform::set_click_through(&window, enabled) {
                        eprintln!("Couldn't change click-through: {error}");
                    }
                }
                Event::AboutToWait => {
                    let delay = if visible {
                        Duration::from_millis(16)
                    } else {
                        Duration::from_secs(2)
                    };
                    target.set_control_flow(ControlFlow::WaitUntil(Instant::now() + delay));
                    if last_game_window_check.elapsed() >= Duration::from_secs(2) {
                        let title = app.game_window_title().to_string();
                        app.set_game_window_found(platform::find_window_title(&title));
                        last_game_window_check = Instant::now();
                    }
                    let font_scale = app.font_scale();
                    imgui.io_mut().font_global_scale =
                        (1.0 / platform.hidpi_factor()) as f32 * font_scale;
                    if let Some(bounds) = pending_bounds {
                        if last_bounds_save.elapsed() >= Duration::from_millis(250) {
                            app.save_bounds(bounds);
                            pending_bounds = None;
                            last_bounds_save = Instant::now();
                        }
                    }
                    let desired_marker_visible = visible
                        && app
                            .live_visible_frame()
                            .is_some_and(|f| !f.badges.is_empty() || !f.quests.is_empty());
                    if desired_marker_visible != marker_visible {
                        if desired_marker_visible {
                            // Winit may rewrite cached window styles during
                            // show/hide, so restore click-through BEFORE the
                            // marker layer becomes visible.
                            if let Err(error) = platform::set_marker_passthrough(&marker_window) {
                                eprintln!("Couldn't restore marker passthrough: {error}");
                            }
                        }
                        marker_window.set_visible(desired_marker_visible);
                        if desired_marker_visible {
                            if let Err(error) = platform::raise_overlay_above_marker(&window) {
                                eprintln!("Couldn't keep overlay above marker layer: {error}");
                            }
                        } else {
                            last_presented_marker_frame = None;
                        }
                        marker_visible = desired_marker_visible;
                    }
                    if platform.prepare_frame(imgui.io_mut(), &window).is_ok() && visible {
                        window.request_redraw();
                    }
                }
                Event::WindowEvent {
                    event: WindowEvent::RedrawRequested,
                    ..
                } => {
                    if let Err(error) = gl_context.make_current(&surface) {
                        eprintln!("Couldn't make main context current: {error}");
                        return;
                    }
                    let [width, height] = imgui.io().display_size;
                    unsafe {
                        renderer.gl_context().viewport(
                            0,
                            0,
                            width.max(1.0) as i32,
                            height.max(1.0) as i32,
                        );
                        renderer.gl_context().clear_color(0.0, 0.0, 0.0, 0.0);
                        renderer.gl_context().clear(glow::COLOR_BUFFER_BIT);
                    }

                    let ui = imgui.frame();
                    app.draw(ui, &gl_for_ui, &mut images);
                    if app.take_quit_requested() {
                        target.exit();
                        return;
                    }
                    if app.take_hide_requested() {
                        visible = false;
                        window.set_visible(false);
                        return;
                    }
                    platform.prepare_render(ui, &window);
                    if let Some(enabled) = app.take_click_through_changed() {
                        if let Err(error) = platform::set_click_through(&window, enabled) {
                            eprintln!("Couldn't change click-through: {error}");
                        }
                    }
                    let draw_data = imgui.render();
                    if let Err(error) = renderer.render(draw_data) {
                        eprintln!("ImGui render error: {error}");
                        target.exit();
                        return;
                    }
                    if let Err(error) = surface.swap_buffers(&gl_context) {
                        eprintln!("OpenGL buffer swap failed: {error}");
                        target.exit();
                    }
                    if marker_visible && last_marker_render.elapsed() >= Duration::from_millis(100)
                    {
                        if let Some(frame) = app.live_visible_frame() {
                            if last_presented_marker_frame.as_ref() == Some(&frame) {
                                // Already on the layered surface (e.g. paused
                                // video): skip render/readback/present so the
                                // event loop stays responsive to clicks.
                            } else {
                                last_marker_render = Instant::now();
                                let [mw, mh] = [marker_size.0 as f32, marker_size.1 as f32];
                                // The marker frame needs the marker window's size,
                                // but display_size is shared with the main panel:
                                // restore it right after rendering the marker
                                // frame so the next main frame is unaffected.
                                let main_display_size = imgui.io().display_size;
                                imgui.io_mut().display_size = [mw, mh];
                                let marker_ui = imgui.frame();
                                draw_markers(marker_ui, &frame);
                                let marker_draw_data = imgui.render();
                                // Empty DrawData has a null CmdLists array and
                                // crashes the glow renderer; skip it.
                                if marker_draw_data.draw_lists_count() > 0
                                    && marker_context.make_current(&marker_surface).is_ok()
                                {
                                    unsafe {
                                        marker_renderer.gl_context().viewport(
                                            0,
                                            0,
                                            mw.max(1.0) as i32,
                                            mh.max(1.0) as i32,
                                        );
                                        marker_renderer
                                            .gl_context()
                                            .clear_color(0.0, 0.0, 0.0, 0.0);
                                        marker_renderer.gl_context().clear(glow::COLOR_BUFFER_BIT);
                                    }
                                    if let Err(error) = marker_renderer.render(marker_draw_data) {
                                        eprintln!("Marker render error: {error}");
                                    } else {
                                        let needed = marker_size.0 as usize
                                            * marker_size.1 as usize
                                            * 4;
                                        if marker_pixels.len() < needed {
                                            marker_pixels.resize(needed, 0);
                                        }
                                        unsafe {
                                            marker_renderer.gl_context().read_pixels(
                                                0,
                                                0,
                                                marker_size.0 as i32,
                                                marker_size.1 as i32,
                                                // BGRA matches the DIB section
                                                // layout directly, so presenting
                                                // is a row memcpy, not a per-pixel
                                                // swizzle over every pixel.
                                                glow::BGRA,
                                                glow::UNSIGNED_BYTE,
                                                glow::PixelPackData::Slice(
                                                    &mut marker_pixels[..needed],
                                                ),
                                            );
                                        }
                                        // Hand the DIB copy + UpdateLayeredWindow
                                        // present to the presenter thread so this
                                        // event-loop thread stays responsive to
                                        // clicks while markers are being drawn.
                                        let (dest_x, dest_y) = marker_window
                                            .outer_position()
                                            .map(|position| (position.x, position.y))
                                            .unwrap_or((0, 0));
                                        let job = MarkerPresentJob {
                                            hwnd: platform::window_hwnd(&marker_window)
                                                .unwrap_or(0),
                                            overlay_hwnd: platform::window_hwnd(&window)
                                                .unwrap_or(0),
                                            pixels: std::mem::take(&mut marker_pixels),
                                            width: marker_size.0,
                                            height: marker_size.1,
                                            x: dest_x,
                                            y: dest_y,
                                        };
                                        match marker_present_tx.try_send(job) {
                                            Ok(()) => {
                                                last_presented_marker_frame =
                                                    Some(frame.clone());
                                            }
                                            Err(mpsc::TrySendError::Full(job)) => {
                                                // Presenter is behind; drop this
                                                // frame (the next tick retries,
                                                // since it isn't marked presented).
                                                marker_pixels = job.pixels;
                                            }
                                            Err(mpsc::TrySendError::Disconnected(job)) => {
                                                marker_pixels = job.pixels;
                                                if let Err(error) = platform::present_marker_layer(
                                                    &marker_window,
                                                    &marker_pixels,
                                                    marker_size.0,
                                                    marker_size.1,
                                                ) {
                                                    eprintln!(
                                                        "Marker layer update failed: {error}"
                                                    );
                                                } else {
                                                    last_presented_marker_frame =
                                                        Some(frame.clone());
                                                }
                                                if let Err(error) =
                                                    platform::raise_overlay_above_marker(&window)
                                                {
                                                    eprintln!(
                                                        "Couldn't keep overlay above marker layer: {error}"
                                                    );
                                                }
                                            }
                                        }
                                    }
                                }
                                imgui.io_mut().display_size = main_display_size;
                            }
                        }
                    }
                }
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => target.exit(),
                Event::WindowEvent {
                    event: WindowEvent::Moved(pos),
                    ..
                } => {
                    pending_bounds = Some(logical_bounds(&window, pos, window.inner_size()));
                }
                Event::WindowEvent {
                    event: WindowEvent::Resized(size),
                    ..
                } => {
                    if let (Some(width), Some(height)) =
                        (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                    {
                        surface.resize(&gl_context, width, height);
                        if let Ok(pos) = window.outer_position() {
                            pending_bounds = Some(logical_bounds(&window, pos, size));
                        }
                    }
                    platform.handle_event(imgui.io_mut(), &window, &event);
                }
                Event::WindowEvent {
                    event: WindowEvent::MouseInput { button, .. },
                    ..
                } if platform::imgui_mouse_button(button).is_none() => {}
                event => platform.handle_event(imgui.io_mut(), &window, &event),
            }
        })
        .expect("winit event loop failed");
}

fn create_window(
    saved_bounds: Option<hunger_overlay_native::window_bounds::Rect>,
) -> (
    EventLoop<PlatformEvent>,
    Window,
    Surface<WindowSurface>,
    PossiblyCurrentContext,
) {
    let event_loop = EventLoop::<PlatformEvent>::with_user_event()
        .build()
        .expect("failed to create event loop");
    let attributes = WindowAttributes::default()
        .with_title("HUNGER Overlay")
        .with_inner_size(LogicalSize::new(360.0, 520.0))
        .with_transparent(true)
        .with_decorations(false)
        .with_resizable(true)
        .with_window_level(WindowLevel::AlwaysOnTop);
    let (window, config) = glutin_winit::DisplayBuilder::new()
        .with_window_attributes(Some(attributes))
        .build(
            &event_loop,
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
                    .expect("no compatible OpenGL config")
            },
        )
        .expect("failed to create native window");
    let window = window.expect("window creation returned no window");
    let areas: Vec<hunger_overlay_native::window_bounds::Rect> = window
        .available_monitors()
        .map(|monitor| logical_monitor_rect(&monitor))
        .collect();
    let primary = window
        .primary_monitor()
        .map(|monitor| logical_monitor_rect(&monitor))
        .unwrap_or_else(|| {
            areas
                .first()
                .copied()
                .unwrap_or(hunger_overlay_native::window_bounds::Rect {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                })
        });
    let fallback_areas = [primary];
    let work_areas: &[hunger_overlay_native::window_bounds::Rect] = if areas.is_empty() {
        &fallback_areas
    } else {
        &areas
    };
    let picked =
        hunger_overlay_native::window_bounds::pick_bounds(saved_bounds, work_areas, primary);
    let picked_width = picked.width.max(300);
    let picked_height = picked.height.max(360);
    let scale = window.scale_factor().max(0.01);
    window.set_outer_position(PhysicalPosition::new(
        (picked.x as f64 * scale).round() as i32,
        (picked.y as f64 * scale).round() as i32,
    ));
    let _ = window.request_inner_size(LogicalSize::new(picked_width as f64, picked_height as f64));

    let raw_window = window
        .window_handle()
        .expect("failed to get native window handle")
        .as_raw();
    let not_current = hunger_overlay_native::gl_context::create_context_with_fallbacks(
        &config.display(),
        &config,
        raw_window,
    )
    .expect("failed to create OpenGL context (tried 3.3 core, then 3.0 compatibility)");
    let size = window.inner_size();
    let surface_attributes = SurfaceAttributesBuilder::<WindowSurface>::new()
        .with_srgb(Some(true))
        .build(
            raw_window,
            NonZeroU32::new(size.width.max(1)).unwrap(),
            NonZeroU32::new(size.height.max(1)).unwrap(),
        );
    let surface = unsafe {
        config
            .display()
            .create_window_surface(&config, &surface_attributes)
            .expect("failed to create OpenGL surface")
    };
    let context = not_current
        .make_current(&surface)
        .expect("failed to make OpenGL context current");
    // Reject OpenGL <3.0 contexts (e.g. a VM's basic display adapter) here:
    // glow/imgui-glow-renderer would otherwise panic on a null
    // GL_SHADING_LANGUAGE_VERSION string ("Get parameter string 0x8B8C
    // failed"). This exits with a message explaining the VM options.
    let gl_version = hunger_overlay_native::gl_context::require_supported_version(|name| {
        context.display().get_proc_address(name).cast()
    });
    eprintln!("OpenGL context: {gl_version}");

    (event_loop, window, surface, context)
}

fn logical_monitor_rect(monitor: &MonitorHandle) -> hunger_overlay_native::window_bounds::Rect {
    let scale = monitor.scale_factor().max(0.01);
    let position = monitor.position();
    let size = monitor.size();
    hunger_overlay_native::window_bounds::Rect {
        x: (position.x as f64 / scale).round() as i32,
        y: (position.y as f64 / scale).round() as i32,
        width: (size.width as f64 / scale).round() as i32,
        height: (size.height as f64 / scale).round() as i32,
    }
}

fn logical_bounds(
    window: &Window,
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
) -> hunger_overlay_native::window_bounds::Rect {
    let scale = window.scale_factor().max(0.01);
    hunger_overlay_native::window_bounds::Rect {
        x: (position.x as f64 / scale).round() as i32,
        y: (position.y as f64 / scale).round() as i32,
        width: (size.width as f64 / scale).round() as i32,
        height: (size.height as f64 / scale).round() as i32,
    }
}

/// One rendered marker frame for the presenter thread: BGRA pixels plus the
/// HWNDs (as `usize`) to present onto and to keep the overlay above.
struct MarkerPresentJob {
    hwnd: usize,
    overlay_hwnd: usize,
    pixels: Vec<u8>,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
}

/// Owns the expensive half of marker presentation — the DIB row copy and
/// `UpdateLayeredWindow` — on a dedicated thread, coalescing to the newest
/// queued job. The event-loop thread only builds the ImGui marker frame,
/// renders it to the marker GL context, and reads pixels back, so overlay
/// clicks stay responsive while markers are being drawn (they were starved
/// when all of this ran synchronously in `RedrawRequested`).
fn spawn_marker_presenter() -> mpsc::SyncSender<MarkerPresentJob> {
    let (tx, rx) = mpsc::sync_channel::<MarkerPresentJob>(2);
    thread::spawn(move || {
        while let Ok(mut job) = rx.recv() {
            while let Ok(newer) = rx.try_recv() {
                job = newer;
            }
            if job.hwnd == 0 {
                continue;
            }
            match platform::present_marker_layer_hwnd(
                job.hwnd,
                &job.pixels,
                job.width,
                job.height,
                job.x,
                job.y,
            ) {
                Ok(()) => {
                    if job.overlay_hwnd != 0 {
                        if let Err(error) = platform::raise_overlay_hwnd(job.overlay_hwnd) {
                            eprintln!("Couldn't keep overlay above marker layer: {error}");
                        }
                    }
                }
                Err(error) => eprintln!("Marker layer update failed: {error}"),
            }
        }
    });
    tx
}

fn draw_markers(ui: &imgui::Ui, frame: &hunger_overlay_native::markers::MarkerFrame) {
    let display_size = ui.io().display_size;
    if frame.width <= 0 || frame.height <= 0 || display_size[0] <= 0.0 || display_size[1] <= 0.0 {
        return;
    }
    // Draw inside a real (invisible) window: a frame with no window at all
    // produces empty DrawData, which crashes the glow renderer.
    ui.window("##markers")
        .position([0.0, 0.0], imgui::Condition::Always)
        .size(display_size, imgui::Condition::Always)
        .flags(
            imgui::WindowFlags::NO_BACKGROUND
                | imgui::WindowFlags::NO_TITLE_BAR
                | imgui::WindowFlags::NO_INPUTS
                | imgui::WindowFlags::NO_SAVED_SETTINGS
                | imgui::WindowFlags::NO_FOCUS_ON_APPEARING,
        )
        .build(|| {
            let draw_list = ui.get_window_draw_list();
            draw_markers_inner(ui, frame, display_size, &draw_list);
        });
}

fn draw_markers_inner(
    ui: &imgui::Ui,
    frame: &hunger_overlay_native::markers::MarkerFrame,
    display_size: [f32; 2],
    draw_list: &imgui::DrawListMut<'_>,
) {
    let sx = display_size[0] / frame.width as f32;
    let sy = display_size[1] / frame.height as f32;
    let _ = ui;

    for badge in &frame.badges {
        let x = badge.frame_x as f32 * sx;
        let y = badge.frame_y as f32 * sy;
        let w = (badge.frame_w as f32 * sx).max(18.0);
        let h = (badge.frame_h as f32 * sy * 0.28).max(14.0);
        let top = y + (badge.frame_h as f32 * sy * 0.70).max(0.0);
        draw_list
            .add_rect([x, top], [x + w, top + h], badge.kind.color())
            .rounding(3.0)
            .filled(true)
            .build();
        draw_list.add_text([x + 3.0, top + 2.0], [1.0, 1.0, 1.0, 1.0], badge.text());
    }

    for quest in &frame.quests {
        let center = [quest.frame_x as f32 * sx, quest.frame_y as f32 * sy];
        let radius = (display_size[1] * 0.011).max(8.0);
        let palette = hunger_overlay_native::quest_markers::PALETTE;
        let color = palette[(quest.number.max(1) as usize - 1) % palette.len()];
        draw_list
            .add_circle(center, radius, color)
            .filled(true)
            .build();
        draw_list.add_text(
            [center[0] - 4.0, center[1] - 7.0],
            [0.0, 0.0, 0.0, 1.0],
            quest.number.to_string(),
        );
        if !quest.label.is_empty() {
            let label = if quest.count > 1 {
                format!("{} · {}", quest.label, quest.count)
            } else {
                quest.label.clone()
            };
            draw_list.add_text(
                [center[0] + radius + 3.0, center[1] - 7.0],
                [1.0, 1.0, 1.0, 1.0],
                label,
            );
        }
    }
}

fn initialize_imgui(window: &Window) -> (WinitPlatform, Context) {
    let mut imgui = Context::create();
    imgui.set_ini_filename(None);

    let mut platform = WinitPlatform::new(&mut imgui);
    platform.attach_window(imgui.io_mut(), window, HiDpiMode::Rounded);
    imgui
        .fonts()
        .add_font(&[FontSource::DefaultFontData { config: None }]);
    {
        let style = imgui.style_mut();
        style.window_rounding = 8.0;
        style.frame_rounding = 4.0;
        style.window_border_size = 1.0;
        style.window_padding = [10.0, 8.0];
        style.frame_padding = [7.0, 4.0];
        style.item_spacing = [6.0, 5.0];
        style.colors[StyleColor::WindowBg as usize] = [0.055, 0.06, 0.065, 1.0];
        style.colors[StyleColor::TitleBg as usize] = [0.045, 0.05, 0.055, 1.0];
        style.colors[StyleColor::TitleBgActive as usize] = [0.045, 0.05, 0.055, 1.0];
        style.colors[StyleColor::Border as usize] = [0.17, 0.18, 0.19, 1.0];
        style.colors[StyleColor::FrameBg as usize] = [0.09, 0.10, 0.11, 1.0];
        style.colors[StyleColor::FrameBgHovered as usize] = [0.13, 0.15, 0.17, 1.0];
        style.colors[StyleColor::Button as usize] = [0.11, 0.12, 0.13, 1.0];
        style.colors[StyleColor::ButtonHovered as usize] = [0.19, 0.21, 0.23, 1.0];
        style.colors[StyleColor::ButtonActive as usize] = [0.24, 0.29, 0.33, 1.0];
    }
    imgui.io_mut().font_global_scale = (1.0 / platform.hidpi_factor()) as f32;

    (platform, imgui)
}
