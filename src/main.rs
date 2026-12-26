// GUI subsystem: launching the overlay must not open a console window
// (stderr diagnostics are simply dropped when there is no terminal).
#![cfg_attr(windows, windows_subsystem = "windows")]

use hunger_overlay_native::{
    app::{App, ViewKind},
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
    dpi::{LogicalSize, PhysicalPosition},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    monitor::MonitorHandle,
    window::{Window, WindowAttributes, WindowLevel},
};

/// Set the shared ImGui IO display size from a specific window.
/// WinitPlatform::prepare_frame derives it from its own stored
/// window (the last attached), which is wrong for multi-window use.
fn set_display_size_for_window(imgui: &mut Context, window: &Window) {
    let scale = window.scale_factor().max(0.01) as f32;
    let inner = window.inner_size();
    let io = imgui.io_mut();
    io.display_size = [inner.width as f32 / scale, inner.height as f32 / scale];
    io.display_framebuffer_scale = [scale, scale];
}

/// Whether the canvas is in its interactive (60 fps) mode: a mouse
/// button is held, or input arrived very recently (dragging,
/// typing, scrolling). Extracted from the `AboutToWait` handler so
/// the cadence decision is unit-testable.
fn is_interacting(mouse_button_down: bool, since_last_input: Duration) -> bool {
    mouse_button_down || since_last_input < Duration::from_millis(750)
}

/// How long the event loop sleeps until the next tick. Visible and
/// dynamic: the adaptive redraw interval. Visible but static
/// (damage tracking): wake only for polls. Hidden with the marker
/// layer or quick map up: 10 Hz so hold/release feels responsive.
/// Otherwise idle slowly (2 s). Pure; see the `AboutToWait` handler.
fn redraw_delay(
    visible: bool,
    dynamic: bool,
    redraw_interval: Duration,
    marker_or_quickmap_active: bool,
) -> Duration {
    if visible {
        if dynamic {
            redraw_interval
        } else {
            Duration::from_millis(50)
        }
    } else if marker_or_quickmap_active {
        Duration::from_millis(100)
    } else {
        Duration::from_secs(2)
    }
}

/// Side-effecting damage checks, in evaluation order. The handler
/// supplies them as a closure so `should_redraw` stays pure while
/// preserving the original lazy consumption semantics: a check runs
/// only when every cheaper/purer signal before it was false (e.g.
/// `take_ui_dirty` is not consumed on a tick that is already dynamic
/// from input, so the flag survives to force a repaint next tick).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DamageCheck {
    UiDirty,
    ImageResults,
    UpdateTagChanged,
}

/// Pure snapshot of everything the redraw decision reads except the
/// three side-effecting checks (see `DamageCheck`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RedrawState {
    visible: bool,
    redraw_interval: Duration,
    marker_or_quickmap_active: bool,
    interacting: bool,
    mouse_moved: bool,
    became_visible: bool,
    images_inflight: bool,
    generation_changed: bool,
    display_changed: bool,
    always_dynamic: bool,
    want_text_input: bool,
}

/// The full damage-tracking decision: returns `(delay, dynamic)`
/// where `dynamic` says whether anything could have changed since
/// the last presented canvas frame (and `delay` is how long the
/// loop sleeps — see `redraw_delay`). The checks in `side` are
/// consulted lazily, in `DamageCheck` declaration order, only
/// until the first one (or an earlier pure signal) fires.
fn should_redraw(
    state: RedrawState,
    mut side: impl FnMut(DamageCheck) -> bool,
) -> (Duration, bool) {
    let dynamic = state.interacting
        || state.mouse_moved
        || state.became_visible
        || side(DamageCheck::UiDirty)
        || side(DamageCheck::ImageResults)
        || state.images_inflight
        || side(DamageCheck::UpdateTagChanged)
        || state.generation_changed
        || state.display_changed
        || state.always_dynamic
        || state.want_text_input;
    let delay = redraw_delay(
        state.visible,
        dynamic,
        state.redraw_interval,
        state.marker_or_quickmap_active,
    );
    (delay, dynamic)
}

fn main() {
    // Diagnostics first (the GUI subsystem drops stderr otherwise),
    // so single-instance takeover diagnostics land in the log file
    // too. Then single instance (a second launch foregrounds the
    // existing overlay and exits — or, for dev/update relaunches,
    // takes over from it; see acquire_single_instance).
    platform::init_file_logging();
    let _single_instance = match platform::acquire_single_instance() {
        Some(guard) => guard,
        None => return,
    };
    platform::register_thread_name("main");
    let initial_app = App::load();
    let initial_font_scale = initial_app.font_scale();
    let initial_bounds = initial_app.saved_bounds();
    let (event_loop, window, mut surface, gl_context, config) = create_window(initial_bounds);
    // Canvas (and marker layer below) follow the game's monitor.
    let mut canvas_rect = game_monitor_rect(&window, initial_app.game_window_title());
    apply_logical_rect(&window, canvas_rect);
    let event_proxy = event_loop.create_proxy();
    let _tray = platform::start_tray(event_proxy.clone());
    let (mut platform, mut imgui) = initialize_imgui(&window);
    let gl = unsafe {
        glow::Context::from_loader_function_cstr(|name| {
            gl_context.display().get_proc_address(name).cast()
        })
    };
    let mut renderer =
        AutoRenderer::new(gl, &mut imgui).expect("failed to initialize ImGui renderer");
    let gl_for_ui = renderer.gl_context().clone();
    // AMD consumer drivers force the WGL swap chain opaque (cleared
    // alpha-0 pixels present as black), so on AMD the canvas bypasses
    // `swap_buffers` and is presented like the marker layer instead:
    // render, read back, `UpdateLayeredWindow` with per-pixel alpha.
    // See `gl_context::needs_layered_present`.
    let (gl_vendor, gl_renderer) = unsafe {
        (
            gl_for_ui.get_parameter_string(glow::VENDOR),
            gl_for_ui.get_parameter_string(glow::RENDERER),
        )
    };
    let mut use_layered_canvas = cfg!(windows)
        && hunger_overlay_native::gl_context::needs_layered_present(&gl_vendor, &gl_renderer);
    eprintln!(
        "OpenGL vendor: {gl_vendor} renderer: {gl_renderer} layered canvas present: {use_layered_canvas}"
    );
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
    // Same 1px inset as the canvas (avoid exact-fullscreen
    // detection by the game/DWM).
    let marker_bounds = (
        marker_bounds.0 + 1,
        marker_bounds.1 + 1,
        marker_bounds.2.saturating_sub(2).max(1),
        marker_bounds.3.saturating_sub(2).max(1),
    );
    let (marker_window, marker_surface, marker_context) =
        hunger_overlay_native::in_game_window::create_marker_surface(&event_loop, marker_bounds);
    let marker_window_id = marker_window.id();
    // Dear ImGui allows only one global context, so markers are drawn as a
    // second frame of the main context; the resulting draw data is flattened
    // into owned buffers and handed to the marker worker thread, which owns the marker GL
    // context and does the render + readback + layered present off the
    // event-loop thread (see spawn_marker_worker).
    let (font_rgba, font_width, font_height) = {
        let atlas = imgui.fonts().build_rgba32_texture();
        (atlas.data.to_vec(), atlas.width, atlas.height)
    };
    let marker_worker_tx = spawn_marker_worker(
        marker_context,
        marker_surface,
        font_rgba,
        font_width,
        font_height,
    );
    let mut marker_size = (marker_bounds.2, marker_bounds.3);
    let mut last_marker_render = Instant::now() - Duration::from_secs(1);
    // Last canvas redraw request (throttles the AboutToWait loop to
    // ~60 fps; requesting every wake defeats WaitUntil because the
    // redraw event wakes the loop instantly and resets the deadline
    // — that spun the main thread at a full core, ~165 fps).
    let mut last_redraw_at = Instant::now() - Duration::from_millis(16);
    // Last canvas input event (mouse/key/wheel/resize): while recent
    // (or a button is held) the canvas redraws at 60 fps, otherwise
    // at 30 fps — panel content is static when the player is in the
    // game, and halving the present rate halves that cost.
    let mut last_input_at = Instant::now() - Duration::from_secs(10);
    // Damage-tracking state for skipping static-canvas repaints:
    // marker generation + mouse position as of the last presented
    // canvas frame, and previous-tick canvas visibility.
    let mut last_canvas_generation: Option<u64> = None;
    let mut last_mouse_pos: [f32; 2] = [-1.0, -1.0];
    let mut prev_visible = true;
    let mut prev_activate = true;
    // Display size as of the last presented canvas frame (a size
    // change — startup resize, monitor move — must repaint even
    // when nothing else changed; the first frames can legitimately
    // present empty while the surface is still 0-sized).
    let mut last_canvas_display: [f32; 2] = [0.0, 0.0];
    // Modifier state as of the last ModifiersChanged event (for
    // Alt+digit view toggles; live GetAsyncKeyState races keyup).
    let mut modifiers = winit::keyboard::ModifiersState::empty();
    // Last marker frame handed to the presenter. Skipping unchanged frames
    // avoids a Mesa render + 14MB readback + GDI present 10x/second.
    let mut last_presented_marker_frame: Option<hunger_overlay_native::markers::MarkerFrame> = None;
    // Generation of that frame: lets the tick skip cloning the
    // marker frame entirely when nothing changed.
    let mut last_presented_generation: Option<u64> = None;
    let mut marker_worker_dead = false;
    if let Err(error) = platform::set_marker_passthrough(&marker_window) {
        eprintln!("Couldn't make marker window transparent and click-through: {error}");
    }
    let mut marker_visible = false;
    let initial_binds = app.key_binds();
    let hotkeys = match platform::Hotkeys::start(event_proxy, &initial_binds) {
        Ok(hotkeys) => {
            eprintln!("Registered global hotkeys.");
            Some(hotkeys)
        }
        Err(error) => {
            eprintln!("Global hotkeys unavailable: {error}");
            app.set_hotkey_failures(vec![format!("Global hotkeys unavailable: {error}")]);
            None
        }
    };
    if app.click_through_enabled() {
        if let Err(error) = platform::set_click_through(&window, true) {
            eprintln!("Couldn't enable click-through: {error}");
        }
    }
    let mut visible = true;
    // Reused BGRA readback buffer for layered canvas presents (AMD).
    let mut canvas_pixels: Vec<u8> = Vec::new();
    let mut canvas_layer_logged = false;
    // Replace-request file nonce already present at startup is
    // stale (from a previous dev run) and must not make this
    // instance exit; only a fresh write after startup counts.
    let mut seen_replace_nonce = platform::replace_request_nonce();
    let mut last_ignore_cursor = false;
    let mut last_frame = Instant::now();
    let mut last_game_window_check = Instant::now() - Duration::from_secs(3);

    #[allow(deprecated)]
    event_loop
        .run(move |event, target| {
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
                        // The surface itself is owned by the marker worker.
                        let _ = marker_worker_tx
                            .try_send(MarkerWorkerMsg::Resize(size.width, size.height));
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
                    // Visibility/activation is reconciled in
                    // AboutToWait (display-only states such as the
                    // quick map must show without activating).
                    app.toggle_ui_hidden();
                }
                Event::UserEvent(PlatformEvent::Hotkey(HotkeyEvent::ToggleClickThrough)) => {
                    app.toggle_click_through();
                    let enabled = app.click_through_enabled();
                    let _ = app.take_click_through_changed();
                    if let Err(error) = platform::set_click_through(&window, enabled) {
                        eprintln!("Couldn't change click-through: {error}");
                    }
                }
                Event::UserEvent(PlatformEvent::Hotkey(HotkeyEvent::ToggleMarkers)) => {
                    app.toggle_markers_bind();
                }
                Event::UserEvent(PlatformEvent::Hotkey(HotkeyEvent::SyncJournal)) => {
                    // Sync runs on its own thread now; safe from here too.
                    if app.ui_hidden() {
                        app.set_ui_hidden(false);
                    }
                    visible = app.canvas_visible();
                    window.set_visible(visible);
                    app.sync_journal();
                }
                Event::UserEvent(PlatformEvent::Hotkey(HotkeyEvent::ToggleItemPrices)) => {
                    app.toggle_item_prices_bind();
                }
                Event::UserEvent(PlatformEvent::Hotkey(HotkeyEvent::ToggleQuickMap)) => {
                    app.toggle_quick_map_bind();
                }
                Event::UserEvent(PlatformEvent::TrayToggle) => {
                    app.toggle_ui_hidden();
                }
                Event::UserEvent(PlatformEvent::TrayExit) => {
                    app.request_quit();
                }
                Event::AboutToWait => {
                    // Adaptive canvas rate: 60 fps while interacting
                    // (recent input or a button held — dragging,
                    // typing, scrolling), 30 fps when idle. While the
                    // panel is hidden the marker layer may still be
                    // up, so stay responsive at the marker cadence;
                    // only idle slowly when neither needs updates.
                    let interacting = is_interacting(
                        imgui.io().mouse_down.iter().any(|d| *d),
                        last_input_at.elapsed(),
                    );
                    let redraw_interval =
                        Duration::from_millis(app.canvas_redraw_ms(interacting));
                    // Damage tracking: skip repainting a static
                    // canvas entirely (wake only for polls) when
                    // nothing could have changed since the last
                    // frame — no input/mouse motion, marker frame
                    // generation unchanged, no async completion
                    // pending, and no always-dynamic content (Debug
                    // open, bind capture, video preview).
                    let generation = app.live_frame_generation();
                    let mouse_pos = imgui.io().mouse_pos;
                    let became_visible = app.canvas_visible() && !prev_visible;
                    // Hidden with markers/quick map up: poll at
                    // 10 Hz so hold/release feels responsive even
                    // with the canvas otherwise hidden (the
                    // short-circuit keeps the hold-key poll lazy
                    // while markers already keep the loop awake).
                    // This is a pure poll (key state + foreground
                    // checks), so reading it before the damage
                    // checks below cannot change their outcomes.
                    let marker_or_quickmap_active =
                        marker_visible || app.quick_map_active_now();
                    let (delay, dynamic) = should_redraw(
                        RedrawState {
                            visible,
                            redraw_interval,
                            marker_or_quickmap_active,
                            interacting,
                            mouse_moved: mouse_pos != last_mouse_pos,
                            became_visible,
                            images_inflight: images.has_inflight(),
                            generation_changed: last_canvas_generation != Some(generation),
                            display_changed: imgui.io().display_size != last_canvas_display,
                            always_dynamic: app.canvas_always_dynamic(),
                            want_text_input: imgui.io().want_text_input,
                        },
                        |check| match check {
                            DamageCheck::UiDirty => app.take_ui_dirty(),
                            DamageCheck::ImageResults => images.poll_results() > 0,
                            DamageCheck::UpdateTagChanged => app.update_tag_changed(),
                        },
                    );
                    target.set_control_flow(ControlFlow::WaitUntil(Instant::now() + delay));
                    // Hidden panel gets no draws, so poll here too: applies
                    // dirty badge config (e.g. hotkey toggles pressed while
                    // hidden) and completed journal syncs.
                    app.poll_live();
                    app.poll_journal_sync();
                    if let Some(hotkeys) = &hotkeys {
                        app.set_hotkey_failures(hotkeys.failures());
                    }
                    // Dev takeover signal: a cargo run launch (or its
                    // build script, before relinking) writes the
                    // replace-request file; exit gracefully so the
                    // new instance can take the single-instance mutex.
                    // Works regardless of integrity level (same-user
                    // file in %TEMP%), unlike WM_CLOSE/TerminateProcess.
                    {
                        let nonce = platform::replace_request_nonce();
                        if nonce != seen_replace_nonce {
                            let fresh = nonce.is_some();
                            seen_replace_nonce = nonce;
                            if fresh {
                                eprintln!(
                                    "single-instance: replace requested via request file; exiting"
                                );
                                platform::clear_replace_request();
                                app.flush_prefs();
                                target.exit();
                                return;
                            }
                        }
                    }
                    if app.take_quit_requested() {
                        app.flush_prefs();
                        target.exit();
                        return;
                    }
                    if app.take_hide_requested() {
                        app.set_ui_hidden(true);
                    }
                    // Recomputed every tick: unpinning/closing the
                    // last pinned window while hidden must also drop
                    // the OS canvas, not just skip drawing it.
                    visible = app.canvas_visible();
                    prev_visible = visible;
                    let activate = !app.ui_hidden() && !app.quick_map_active_now();
                    if window.is_visible() != Some(visible)
                        || (visible && activate != prev_activate)
                    {
                        // Display-only states (overlay hidden with
                        // pinned/quick-map picture) must appear
                        // without activating: focus stays in the game.
                        // The activate half also re-runs when only the
                        // activation state changed (e.g. toggling the
                        // overlay while the quick map keeps the canvas
                        // visible); the hotkey handlers rely on this
                        // instead of toggling visibility directly.
                        if let Err(error) =
                            platform::set_window_visible(&window, visible, activate)
                        {
                            eprintln!("Couldn't toggle canvas visibility: {error}");
                        }
                    }
                    prev_activate = activate;
                    if app.take_bindings_changed() {
                        if let Some(hotkeys) = &hotkeys {
                            hotkeys.set_binds(&app.key_binds());
                        }
                    }
                    let _ = app.take_click_through_changed();
                    // Cursor pass-through for the fullscreen canvas:
                    // ignore the mouse unless it is over a drawn
                    // window (polled, since ignored windows receive
                    // no events to re-enable themselves with).
                    // Pinned windows are display-only while hidden:
                    // the whole canvas ignores the mouse then.
                    let ignore_cursor = if app.click_through_enabled()
                        || app.ui_hidden()
                        || app.quick_map_active_now()
                    {
                        true
                    } else {
                        match platform::cursor_screen_pos() {
                            Some((px, py)) => {
                                // Hit-test in physical pixels: the
                                // cursor may be on a monitor with a
                                // different DPI scale than the canvas
                                // monitor (dividing by the canvas
                                // scale misplaced it there).
                                let scale = window.scale_factor().max(0.01) as f32;
                                let origin_px = window
                                    .outer_position()
                                    .map(|p| (p.x as f32, p.y as f32))
                                    .unwrap_or((0.0, 0.0));
                                !app.cursor_in_ui_physical(
                                    px as f32,
                                    py as f32,
                                    origin_px,
                                    scale,
                                )
                            }
                            None => false,
                        }
                    };
                    if ignore_cursor != last_ignore_cursor {
                        if let Err(error) = platform::set_click_through(&window, ignore_cursor) {
                            eprintln!("Couldn't toggle canvas pass-through: {error}");
                        }
                        last_ignore_cursor = ignore_cursor;
                    }
                    if last_game_window_check.elapsed() >= Duration::from_secs(2) {
                        let title = app.game_window_title().to_string();
                        app.set_game_window_found(platform::find_window_title(&title));
                        // Follow the game to another monitor (canvas
                        // and marker layer both move; the marker
                        // surface resizes via its Resized event).
                        let desired = game_monitor_rect(&window, &title);
                        if desired != canvas_rect {
                            canvas_rect = desired;
                            apply_logical_rect(&window, desired);
                            apply_logical_rect(&marker_window, desired);
                        }
                        last_game_window_check = Instant::now();
                    }
                    let font_scale = app.font_scale();
                    imgui.io_mut().font_global_scale =
                        (1.0 / platform.hidpi_factor()) as f32 * font_scale;
                    apply_scaled_panel_style(&mut imgui, font_scale);
                    // Markers are independent of panel visibility: hiding the
                    // panel (Ctrl+Shift+H) keeps the marker layer drawing.
                    let desired_marker_visible = app.live_marker_nonempty();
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
                            last_presented_generation = None;
                        }
                        marker_visible = desired_marker_visible;
                    }
                    if platform.prepare_frame(imgui.io_mut(), &window).is_ok() {
                        set_display_size_for_window(&mut imgui, &window);
                        // Throttle redraw requests to the adaptive
                        // interval: when a request is skipped, the
                        // WaitUntil deadline set above is what wakes
                        // us next, instead of the redraw event waking
                        // us instantly and resetting the deadline
                        // forever (busy spin). Marker-layer presents
                        // are built below regardless of canvas
                        // visibility, so a hidden canvas needs no
                        // redraw requests at all.
                        if visible && dynamic && last_redraw_at.elapsed() >= redraw_interval {
                            window.request_redraw();
                            last_redraw_at = Instant::now();
                            // Only consume the generation/display when
                            // the frame will actually have drawn into a
                            // real surface (a 0-sized startup frame
                            // must not freeze the canvas empty).
                            let disp = imgui.io().display_size;
                            if disp[0] > 0.0 && disp[1] > 0.0 {
                                last_canvas_generation = Some(generation);
                                last_canvas_display = disp;
                            }
                        }
                    }
                    // Marker jobs are built here on the launcher
                    // context (regardless of panel visibility), at the
                    // same 100ms present cadence as before.
                    if marker_visible && last_marker_render.elapsed() >= Duration::from_millis(100)
                    {
                        let generation = app.live_frame_generation();
                        let _ = gl_context.make_current(&surface);
                        // Skip the clone + full-frame compare when the
                        // generation says the presented frame is current.
                        if last_presented_generation != Some(generation) {
                        if let Some(frame) = app.live_visible_frame() {
                            if last_presented_marker_frame.as_ref() != Some(&frame) {
                                last_marker_render = Instant::now();
                                let [mw, mh] = [marker_size.0 as f32, marker_size.1 as f32];
                                let main_display_size = imgui.io().display_size;
                                imgui.io_mut().display_size = [mw, mh];
                                let prev_font_scale = boost_marker_font(&mut imgui, mh);
                                let marker_ui = imgui.frame();
                                draw_markers(marker_ui, &frame);
                                let marker_draw_data = imgui.render();
                                let flat_marker_frame =
                                    flatten_draw_data(marker_draw_data, take_marker_images());
                                imgui.io_mut().display_size = main_display_size;
                                imgui.io_mut().font_global_scale = prev_font_scale;
                                if let Some(flat_marker_frame) = flat_marker_frame {
                                    let (dest_x, dest_y) = marker_window
                                        .outer_position()
                                        .map(|position| (position.x, position.y))
                                        .unwrap_or((0, 0));
                                    let job = MarkerWorkerJob {
                                        hwnd: platform::window_hwnd(&marker_window).unwrap_or(0),
                                        overlay_hwnd: platform::window_hwnd(&window).unwrap_or(0),
                                        x: dest_x,
                                        y: dest_y,
                                        width: marker_size.0,
                                        height: marker_size.1,
                                        frame: flat_marker_frame,
                                    };
                                    match marker_worker_tx.try_send(MarkerWorkerMsg::Draw(job)) {
                                        Ok(()) => {
                                            last_presented_marker_frame = Some(frame.clone());
                                            last_presented_generation = Some(generation);
                                        }
                                        Err(mpsc::TrySendError::Full(_)) => {
                                            // Worker behind; retry next tick.
                                        }
                                        Err(mpsc::TrySendError::Disconnected(_)) => {
                                            if !marker_worker_dead {
                                                eprintln!(
                                                    "Marker presenter thread stopped; marker drawing disabled."
                                                );
                                                marker_worker_dead = true;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        }
                    }
                    last_mouse_pos = mouse_pos;
                }
                Event::WindowEvent {
                    event: WindowEvent::RedrawRequested,
                    ..
                } => {
                    if let Err(error) = gl_context.make_current(&surface) {
                        eprintln!("Couldn't make main context current: {error}");
                        return;
                    }
                    set_display_size_for_window(&mut imgui, &window);
                    let [width, height] = imgui.io().display_size;
                    // Self-heal surface size: compare against the
                    // surface's OWN reported size (not a tracked
                    // guess) — a resize event can be missed or
                    // coalesced during startup monitor/DPI
                    // transitions, leaving the surface at its
                    // initial 360x520 while the window is
                    // fullscreen; panels then clip outside the
                    // framebuffer and damage-skipping can freeze
                    // that empty frame on screen.
                    let inner = window.inner_size();
                    if (surface.width() != Some(inner.width)
                        || surface.height() != Some(inner.height))
                        && inner.width > 0
                        && inner.height > 0
                    {
                        if let (Some(w), Some(h)) =
                            (NonZeroU32::new(inner.width), NonZeroU32::new(inner.height))
                        {
                            surface.resize(&gl_context, w, h);
                        }
                    }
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
                    app.draw_canvas(ui, &gl_for_ui, &mut images);
                    platform.prepare_render(ui, &window);
                    let draw_data = imgui.render();
                    if let Err(error) = renderer.render(draw_data) {
                        eprintln!("ImGui render error: {error}");
                        target.exit();
                        return;
                    }
                    if use_layered_canvas && inner.width > 0 && inner.height > 0 {
                        // AMD: the swap chain would present the cleared
                        // (0,0,0,0) background as opaque black. Read the
                        // premultiplied framebuffer back (the ImGui
                        // renderer blends SRC_ALPHA over a transparent
                        // clear, so the result is premultiplied alpha,
                        // which is what `UpdateLayeredWindow` expects)
                        // and present it as a layered window instead of
                        // swapping. See `needs_layered_present`.
                        let needed = inner.width as usize * inner.height as usize * 4;
                        if canvas_pixels.len() < needed {
                            canvas_pixels.resize(needed, 0);
                        }
                        unsafe {
                            renderer
                                .gl_context()
                                .pixel_store_i32(glow::PACK_ALIGNMENT, 1);
                            renderer.gl_context().read_pixels(
                                0,
                                0,
                                inner.width as i32,
                                inner.height as i32,
                                glow::BGRA,
                                glow::UNSIGNED_BYTE,
                                glow::PixelPackData::Slice(Some(&mut canvas_pixels[..needed])),
                            );
                        }
                        match platform::present_canvas_layer(
                            &window,
                            &canvas_pixels[..needed],
                            inner.width,
                            inner.height,
                        ) {
                            Ok(()) => {
                                if !canvas_layer_logged {
                                    canvas_layer_logged = true;
                                    let transparent = canvas_pixels[..needed]
                                        .as_chunks::<4>().0.iter()
                                        .filter(|px| px[3] == 0)
                                        .count();
                                    eprintln!(
                                        "Canvas layered present ok: {}x{} ({transparent} transparent pixels)",
                                        inner.width, inner.height
                                    );
                                }
                            }
                            Err(error) => {
                                eprintln!(
                                    "Canvas layered present failed ({error}); falling back to GL swap"
                                );
                                use_layered_canvas = false;
                                if let Err(error) = surface.swap_buffers(&gl_context) {
                                    eprintln!("OpenGL buffer swap failed: {error}");
                                    target.exit();
                                }
                            }
                        }
                    } else if let Err(error) = surface.swap_buffers(&gl_context) {
                        eprintln!("OpenGL buffer swap failed: {error}");
                        target.exit();
                    }
                }
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => {
                    app.flush_prefs();
                    target.exit()
                }
                Event::WindowEvent {
                    event: WindowEvent::Resized(size),
                    ..
                } => {
                    last_input_at = Instant::now();
                    if let (Some(width), Some(height)) =
                        (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                    {
                        // Recreate the surface instead of resizing:
                        // on this WGL/VM stack resize() can leave the
                        // swapchain at its initial 360x520 (panels
                        // clip outside it and damage-skipping then
                        // freezes the empty frame). A fresh surface
                        // at the new size always matches the window.
                        if let Ok(handle) = window.window_handle() {
                            let attrs = SurfaceAttributesBuilder::<WindowSurface>::new()
                                .with_srgb(Some(true))
                                .build(handle.as_raw(), width, height);
                            match unsafe {
                                gl_context.display().create_window_surface(&config, &attrs)
                            } {
                                Ok(new_surface) => {
                                    surface = new_surface;
                                    let _ = gl_context.make_current(&surface);
                                }
                                Err(error) => {
                                    eprintln!(
                                        "Couldn't recreate canvas surface on resize: {error}"
                                    );
                                }
                            }
                        }
                    }
                    platform.handle_event(imgui.io_mut(), &window, &event);
                }
                Event::WindowEvent {
                    event: WindowEvent::MouseInput { button, .. },
                    ..
                } if platform::imgui_mouse_button(button).is_none() => {
                    last_input_at = Instant::now();
                }
                Event::WindowEvent {
                    event: WindowEvent::ModifiersChanged(m),
                    ..
                } => {
                    modifiers = m.state();
                    last_input_at = Instant::now();
                }
                event => {
                    last_input_at = Instant::now();
                    // Alt+1..7 toggles view windows (grid order:
                    // Search, Quests, Keep, Map, Teach, Settings,
                    // Debug). Consumed before ImGui sees the key.
                    let mut handled = false;
                    if let Event::WindowEvent {
                        event:
                            WindowEvent::KeyboardInput {
                                event: key, ..
                            },
                        ..
                    } = &event
                    {
                        use winit::event::ElementState;
                        use winit::keyboard::{Key, KeyCode, NativeKey, PhysicalKey};
                        if key.state == ElementState::Pressed
                            && modifiers.contains(winit::keyboard::ModifiersState::ALT)
                        {
                            let from_code = |digit: u8| match digit {
                                1 => Some(ViewKind::Search),
                                2 => Some(ViewKind::Quests),
                                3 => Some(ViewKind::Keep),
                                4 => Some(ViewKind::Map),
                                5 => Some(ViewKind::Teach),
                                6 => Some(ViewKind::Settings),
                                7 => Some(ViewKind::Debug),
                                _ => None,
                            };
                            let from_vk = |vk: u32| {
                                if (0x31..=0x37).contains(&vk) {
                                    from_code((vk - 0x30) as u8)
                                } else {
                                    None
                                }
                            };
                            let kind = match key.physical_key {
                                PhysicalKey::Code(KeyCode::Digit1)
                                | PhysicalKey::Code(KeyCode::Numpad1) => from_code(1),
                                PhysicalKey::Code(KeyCode::Digit2)
                                | PhysicalKey::Code(KeyCode::Numpad2) => from_code(2),
                                PhysicalKey::Code(KeyCode::Digit3)
                                | PhysicalKey::Code(KeyCode::Numpad3) => from_code(3),
                                PhysicalKey::Code(KeyCode::Digit4)
                                | PhysicalKey::Code(KeyCode::Numpad4) => from_code(4),
                                PhysicalKey::Code(KeyCode::Digit5)
                                | PhysicalKey::Code(KeyCode::Numpad5) => from_code(5),
                                PhysicalKey::Code(KeyCode::Digit6)
                                | PhysicalKey::Code(KeyCode::Numpad6) => from_code(6),
                                PhysicalKey::Code(KeyCode::Digit7)
                                | PhysicalKey::Code(KeyCode::Numpad7) => from_code(7),
                                // No scan code (synthetic/keybd_event
                                // chords): fall through to the logical
                                // key, which carries the VK code.
                                _ => match &key.logical_key {
                                    Key::Character(c) => {
                                        c.parse::<u8>().ok().and_then(from_code)
                                    }
                                    Key::Unidentified(NativeKey::Windows(vk)) => {
                                        from_vk(u32::from(*vk))
                                    }
                                    _ => None,
                                },
                            };
                            if let Some(kind) = kind {
                                app.toggle_view(kind);
                                handled = true;
                            }
                        }
                    }
                    if !handled {
                        platform.handle_event(imgui.io_mut(), &window, &event);
                    }
                }
            }
        })
        .expect("winit event loop failed");
}

fn build_gl_window(
    event_loop: &EventLoop<PlatformEvent>,
    title: &str,
    decorated: bool,
    size_logical: (f64, f64),
) -> (Window, Surface<WindowSurface>, glutin::config::Config) {
    let attributes = WindowAttributes::default()
        .with_title(title.to_string())
        .with_inner_size(LogicalSize::new(size_logical.0, size_logical.1))
        .with_transparent(true)
        .with_decorations(decorated)
        .with_resizable(true)
        .with_window_level(WindowLevel::AlwaysOnTop);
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
                    .expect("no compatible OpenGL config")
            },
        )
        .expect("failed to create native window");
    let window = window.expect("window creation returned no window");
    // Size the window to the primary monitor BEFORE creating the
    // GL surface: a swapchain born at the initial small size can
    // get stuck presenting at that size after later resizes on
    // some WGL/VM stacks (panels clip outside it). create_window
    // re-applies the rect (idempotent) and may move us to the
    // game's monitor, which goes through the resize path.
    let (_areas, primary) = monitor_areas(&window);
    apply_logical_rect(&window, primary);
    let raw_window = window
        .window_handle()
        .expect("failed to get native window handle")
        .as_raw();
    // NB: compute the surface size from the requested rect, not
    // window.inner_size() — right after request_inner_size the
    // cached inner size can still report the initial small size,
    // and a surface born at that size can get stuck presenting
    // its initial region even after later resizes.
    let scale = window.scale_factor().max(0.01);
    let size = winit::dpi::PhysicalSize::new(
        (primary.width as f64 * scale).round().max(1.0) as u32,
        (primary.height as f64 * scale).round().max(1.0) as u32,
    );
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
    (window, surface, config)
}

fn apply_logical_rect(window: &Window, rect: hunger_overlay_native::window_bounds::Rect) {
    let scale = window.scale_factor().max(0.01);
    window.set_outer_position(PhysicalPosition::new(
        (rect.x as f64 * scale).round() as i32,
        (rect.y as f64 * scale).round() as i32,
    ));
    let _ = window.request_inner_size(LogicalSize::new(
        rect.width.max(1) as f64,
        rect.height.max(1) as f64,
    ));
}

fn monitor_areas(
    window: &Window,
) -> (
    Vec<hunger_overlay_native::window_bounds::Rect>,
    hunger_overlay_native::window_bounds::Rect,
) {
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
    (areas, primary)
}

fn create_window(
    saved_bounds: Option<hunger_overlay_native::window_bounds::Rect>,
) -> (
    EventLoop<PlatformEvent>,
    Window,
    Surface<WindowSurface>,
    PossiblyCurrentContext,
    glutin::config::Config,
) {
    let event_loop = EventLoop::<PlatformEvent>::with_user_event()
        .build()
        .expect("failed to create event loop");
    let (window, surface, config) =
        build_gl_window(&event_loop, platform::OVERLAY_WINDOW_TITLES[0], false, (360.0, 520.0));
    // One GL context shared by every overlay window's surface (and
    // the single ImGui context): made current on whichever surface
    // is drawn next. Created here on the launcher surface.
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
    eprintln!("OpenGL context (HUNGER Overlay): {gl_version}");
    // The panel is a fullscreen canvas: floating windows live
    // inside it (see App::draw_canvas), so the OS window itself is
    // fixed to the primary monitor and not resizable. The legacy
    // saved panel bounds now seed the launcher window's rect.
    let (_areas, primary) = monitor_areas(&window);
    let _ = saved_bounds;
    apply_logical_rect(&window, primary);
    window.set_resizable(false);
    (event_loop, window, surface, context, config)
}

/// Logical rect of the monitor the named game window sits on
/// (by its centre), falling back to the primary monitor. The
/// canvas (and marker layer) follow the game to secondary
/// displays instead of being pinned to the primary.
fn game_monitor_rect(
    window: &Window,
    game_title: &str,
) -> hunger_overlay_native::window_bounds::Rect {
    // Inset by 1px per side: a borderless topmost window exactly
    // covering the monitor reads as exclusive fullscreen to the
    // game/DWM (flip-model conflicts, black screens); 2px smaller
    // avoids exact-cover detection at no visual cost.
    fn inset1(
        mut r: hunger_overlay_native::window_bounds::Rect,
    ) -> hunger_overlay_native::window_bounds::Rect {
        r.x += 1;
        r.y += 1;
        r.width = (r.width - 2).max(1);
        r.height = (r.height - 2).max(1);
        r
    }
    if let Some((gx, gy, gw, gh)) = platform::find_window_rect(game_title) {
        let (cx, cy) = (gx + gw / 2, gy + gh / 2);
        for monitor in window.available_monitors() {
            let p = monitor.position();
            let s = monitor.size();
            if cx >= p.x && cx < p.x + s.width as i32 && cy >= p.y && cy < p.y + s.height as i32 {
                return inset1(logical_monitor_rect(&monitor));
            }
        }
    }
    inset1(
        window
            .primary_monitor()
            .map(|monitor| logical_monitor_rect(&monitor))
            .unwrap_or(hunger_overlay_native::window_bounds::Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            }),
    )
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

/// One draw command flattened from ImGui: clip rect + index range into the
/// owning list's idx buffer (vertex offset applies via base-vertex draws).
#[derive(Clone, Copy, Debug)]
struct FlatDrawCmd {
    clip_rect: [f32; 4],
    elem_count: u32,
    idx_offset: u32,
    vtx_offset: u32,
    texture_id: usize,
}

/// TextureId base for marker item images: BASE + slot indexes into
/// `FlatDrawFrame::images`; any other id renders with the font texture.
const MARKER_IMAGE_TEXTURE_BASE: usize = 0x4000_0000;

#[derive(Clone, Debug)]
struct FlatImage {
    hash: u64,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
}

thread_local! {
    /// Images collected while building the marker ImGui frame on the UI
    /// thread, taken by `flatten_draw_data` right after `imgui.render()`.
    static MARKER_FRAME_IMAGES: std::cell::RefCell<Vec<FlatImage>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn marker_image_slot(rgba: &[u8], width: u32, height: u32) -> usize {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |b: u8| {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for b in width.to_le_bytes() {
        mix(b);
    }
    for b in height.to_le_bytes() {
        mix(b);
    }
    for chunk in rgba.chunks(8) {
        for &b in chunk {
            mix(b);
        }
    }
    MARKER_FRAME_IMAGES.with(|images| {
        let mut images = images.borrow_mut();
        if let Some(slot) = images.iter().position(|img| img.hash == hash) {
            slot
        } else {
            images.push(FlatImage {
                hash,
                rgba: rgba.to_vec(),
                width,
                height,
            });
            images.len() - 1
        }
    })
}

fn take_marker_images() -> Vec<FlatImage> {
    MARKER_FRAME_IMAGES.with(|images| std::mem::take(&mut *images.borrow_mut()))
}

#[derive(Clone, Debug, Default)]
struct FlatDrawList {
    vtx: Vec<imgui::DrawVert>,
    idx: Vec<imgui::DrawIdx>,
    cmds: Vec<FlatDrawCmd>,
}

/// A marker frame flattened into owned buffers on the main thread, safe to
/// render on the worker thread. (imgui::OwnedDrawData must NOT be used for
/// this: ImDrawList_CloneOutput shallow-copies the vertex/index/command
/// buffers, so the "owned" copy shares memory with the live frame —
/// reading it from the worker while the next frame rewrites those buffers
/// races, and dropping it frees buffers the live frame still uses.)
#[derive(Clone, Debug, Default)]
struct FlatDrawFrame {
    lists: Vec<FlatDrawList>,
    images: Vec<FlatImage>,
    display_pos: [f32; 2],
    display_size: [f32; 2],
    framebuffer_scale: [f32; 2],
}

fn flatten_draw_data(draw_data: &imgui::DrawData, images: Vec<FlatImage>) -> Option<FlatDrawFrame> {
    if draw_data.draw_lists_count() == 0 {
        return None;
    }
    Some(FlatDrawFrame {
        images,
        display_pos: draw_data.display_pos,
        display_size: draw_data.display_size,
        framebuffer_scale: draw_data.framebuffer_scale,
        lists: draw_data
            .draw_lists()
            .map(|list| FlatDrawList {
                vtx: list.vtx_buffer().to_vec(),
                idx: list.idx_buffer().to_vec(),
                cmds: list
                    .commands()
                    .filter_map(|command| match command {
                        imgui::DrawCmd::Elements { count, cmd_params } => Some(FlatDrawCmd {
                            clip_rect: cmd_params.clip_rect,
                            elem_count: count as u32,
                            idx_offset: cmd_params.idx_offset as u32,
                            vtx_offset: cmd_params.vtx_offset as u32,
                            texture_id: cmd_params.texture_id.id(),
                        }),
                        _ => None,
                    })
                    .collect(),
            })
            .collect(),
    })
}

/// One marker draw job for the worker thread: flattened draw data (owned
/// copies, safe to render off-thread) plus where to present it.
struct MarkerWorkerJob {
    hwnd: usize,
    overlay_hwnd: usize,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    frame: FlatDrawFrame,
}

enum MarkerWorkerMsg {
    Draw(MarkerWorkerJob),
    Resize(u32, u32),
}

type GlProgram = <glow::Context as HasContext>::Program;
type GlBuffer = <glow::Context as HasContext>::Buffer;
type GlTexture = <glow::Context as HasContext>::Texture;
type GlVertexArray = <glow::Context as HasContext>::VertexArray;
type GlUniformLocation = <glow::Context as HasContext>::UniformLocation;

// GLSL 1.30 shaders: accepted by every context we accept (>= 3.0), including
// 3.3 core contexts, and enough for ImGui's textured triangles.
const MARKER_VERTEX_SRC: &str = r#"
attribute vec2 position;
attribute vec2 uv;
attribute vec4 color;
uniform mat4 matrix;
varying vec2 fragment_uv;
varying vec4 fragment_color;
vec4 srgb_to_linear(vec4 srgb_color) {
    vec3 srgb = srgb_color.rgb;
    vec3 selector = ceil(srgb - 0.04045);
    vec3 less_than_branch = srgb / 12.92;
    vec3 greater_than_branch = pow((srgb + 0.055) / 1.055, vec3(2.4));
    return vec4(mix(less_than_branch, greater_than_branch, selector), srgb_color.a);
}
void main() {
    fragment_uv = uv;
    fragment_color = srgb_to_linear(color);
    gl_Position = matrix * vec4(position.xy, 0, 1);
}
"#;

const MARKER_FRAGMENT_SRC: &str = r#"
uniform sampler2D tex;
varying vec2 fragment_uv;
varying vec4 fragment_color;
vec4 linear_to_srgb(vec4 linear_color) {
    vec3 linear = linear_color.rgb;
    vec3 selector = ceil(linear - 0.0031308);
    vec3 less_than_branch = linear * 12.92;
    vec3 greater_than_branch = 1.055 * pow(linear, vec3(1.0 / 2.4)) - 0.055;
    return vec4(mix(less_than_branch, greater_than_branch, selector), linear_color.a);
}
void main() {
    gl_FragColor = linear_to_srgb(texture2D(tex, fragment_uv.st) * fragment_color);
}
"#;

fn bytes_of<T>(slice: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(slice.as_ptr().cast::<u8>(), std::mem::size_of_val(slice)) }
}

/// Minimal ImGui draw-list renderer for the marker worker thread. The main
/// thread owns the single ImGui context, so this renders flattened draw
/// data with the same semantics as imgui-glow-renderer
/// (ortho projection, scissor clip rects, sRGB output) but only needs the
/// font atlas texture — marker frames never use custom textures.
struct MarkerGpuRenderer {
    gl: glow::Context,
    program: GlProgram,
    vbo: GlBuffer,
    ebo: GlBuffer,
    vao: GlVertexArray,
    font_texture: GlTexture,
    matrix_location: GlUniformLocation,
    base_vertex: bool,
    image_textures: std::cell::RefCell<std::collections::HashMap<u64, GlTexture>>,
}

impl MarkerGpuRenderer {
    fn new(gl: glow::Context, font_rgba: &[u8], font_w: u32, font_h: u32) -> Option<Self> {
        use imgui_glow_renderer::versions::GlVersion;
        let base_vertex = GlVersion::read(&gl) >= GlVersion::gl(3, 2);
        unsafe {
            let vertex_shader = gl.create_shader(glow::VERTEX_SHADER).ok()?;
            gl.shader_source(vertex_shader, MARKER_VERTEX_SRC);
            gl.compile_shader(vertex_shader);
            if !gl.get_shader_compile_status(vertex_shader) {
                eprintln!(
                    "Marker vertex shader failed: {}",
                    gl.get_shader_info_log(vertex_shader)
                );
                return None;
            }
            let fragment_shader = gl.create_shader(glow::FRAGMENT_SHADER).ok()?;
            gl.shader_source(fragment_shader, MARKER_FRAGMENT_SRC);
            gl.compile_shader(fragment_shader);
            if !gl.get_shader_compile_status(fragment_shader) {
                eprintln!(
                    "Marker fragment shader failed: {}",
                    gl.get_shader_info_log(fragment_shader)
                );
                return None;
            }
            let program = gl.create_program().ok()?;
            gl.attach_shader(program, vertex_shader);
            gl.attach_shader(program, fragment_shader);
            gl.bind_attrib_location(program, 0, "position");
            gl.bind_attrib_location(program, 1, "uv");
            gl.bind_attrib_location(program, 2, "color");
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                eprintln!(
                    "Marker program link failed: {}",
                    gl.get_program_info_log(program)
                );
                return None;
            }
            gl.detach_shader(program, vertex_shader);
            gl.detach_shader(program, fragment_shader);
            gl.delete_shader(vertex_shader);
            gl.delete_shader(fragment_shader);
            let matrix_location = gl.get_uniform_location(program, "matrix")?;
            let texture_location = gl.get_uniform_location(program, "tex")?;
            gl.uniform_1_i32(Some(&texture_location), 0);

            let vao = gl.create_vertex_array().ok()?;
            gl.bind_vertex_array(Some(vao));
            let vbo = gl.create_buffer().ok()?;
            let ebo = gl.create_buffer().ok()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));
            let stride = std::mem::size_of::<imgui::DrawVert>() as i32;
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(
                0,
                2,
                glow::FLOAT,
                false,
                stride,
                std::mem::offset_of!(imgui::DrawVert, pos) as i32,
            );
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(
                1,
                2,
                glow::FLOAT,
                false,
                stride,
                std::mem::offset_of!(imgui::DrawVert, uv) as i32,
            );
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(
                2,
                4,
                glow::UNSIGNED_BYTE,
                true,
                stride,
                std::mem::offset_of!(imgui::DrawVert, col) as i32,
            );

            let font_texture = gl.create_texture().ok()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(font_texture));
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_S,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_T,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::SRGB8_ALPHA8 as i32,
                font_w as i32,
                font_h as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(font_rgba)),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);

            gl.active_texture(glow::TEXTURE0);
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func_separate(
                glow::SRC_ALPHA,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
            );
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::STENCIL_TEST);
            gl.enable(glow::SCISSOR_TEST);

            Some(Self {
                gl,
                program,
                vbo,
                ebo,
                vao,
                font_texture,
                matrix_location,
                base_vertex,
                image_textures: std::cell::RefCell::new(std::collections::HashMap::new()),
            })
        }
    }

    /// Texture for a draw command: the font atlas for normal ids, or a
    /// worker-owned upload of the corresponding marker image (cached by
    /// content hash; marker item images are created on this context because
    /// main-context textures cannot be sampled across contexts).
    fn texture_for(&self, frame: &FlatDrawFrame, texture_id: usize) -> Option<GlTexture> {
        if texture_id < MARKER_IMAGE_TEXTURE_BASE {
            return Some(self.font_texture);
        }
        let image = frame.images.get(texture_id - MARKER_IMAGE_TEXTURE_BASE)?;
        {
            let cache = self.image_textures.borrow();
            if let Some(texture) = cache.get(&image.hash) {
                return Some(*texture);
            }
        }
        let gl = &self.gl;
        let texture = unsafe { gl.create_texture().ok()? };
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_S,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_T,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                image.width as i32,
                image.height as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&image.rgba)),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
        let mut cache = self.image_textures.borrow_mut();
        if cache.len() >= 1024 {
            cache.clear();
        }
        cache.insert(image.hash, texture);
        Some(texture)
    }

    fn render(&self, job: &MarkerWorkerJob) {
        let draw_data = &job.frame;
        let fb_width = draw_data.display_size[0] * draw_data.framebuffer_scale[0];
        let fb_height = draw_data.display_size[1] * draw_data.framebuffer_scale[1];
        if !(fb_width > 0.0 && fb_height > 0.0) {
            return;
        }
        let gl = &self.gl;
        let [left, top] = draw_data.display_pos;
        let right = left + draw_data.display_size[0];
        let bottom = top + draw_data.display_size[1];
        let matrix: [f32; 16] = [
            2.0 / (right - left),
            0.0,
            0.0,
            0.0,
            0.0,
            2.0 / (top - bottom),
            0.0,
            0.0,
            0.0,
            0.0,
            -1.0,
            0.0,
            (right + left) / (left - right),
            (top + bottom) / (bottom - top),
            0.0,
            1.0,
        ];
        let index_type = if std::mem::size_of::<imgui::DrawIdx>() == 2 {
            glow::UNSIGNED_SHORT
        } else {
            glow::UNSIGNED_INT
        };
        unsafe {
            gl.viewport(0, 0, fb_width as i32, fb_height as i32);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.use_program(Some(self.program));
            gl.uniform_matrix_4_f32_slice(Some(&self.matrix_location), false, &matrix);
            gl.bind_vertex_array(Some(self.vao));
            gl.bind_texture(glow::TEXTURE_2D, Some(self.font_texture));

            for draw_list in &draw_data.lists {
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
                gl.buffer_data_u8_slice(
                    glow::ARRAY_BUFFER,
                    bytes_of(&draw_list.vtx),
                    glow::STREAM_DRAW,
                );
                gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(self.ebo));
                gl.buffer_data_u8_slice(
                    glow::ELEMENT_ARRAY_BUFFER,
                    bytes_of(&draw_list.idx),
                    glow::STREAM_DRAW,
                );
                for command in &draw_list.cmds {
                    let count = command.elem_count as usize;
                    if count == 0 {
                        continue;
                    }
                    let clip_off = draw_data.display_pos;
                    let scale = draw_data.framebuffer_scale;
                    let clip_x1 = (command.clip_rect[0] - clip_off[0]) * scale[0];
                    let clip_y1 = (command.clip_rect[1] - clip_off[1]) * scale[1];
                    let clip_x2 = (command.clip_rect[2] - clip_off[0]) * scale[0];
                    let clip_y2 = (command.clip_rect[3] - clip_off[1]) * scale[1];
                    if clip_x1 >= fb_width || clip_y1 >= fb_height || clip_x2 < 0.0 || clip_y2 < 0.0
                    {
                        continue;
                    }
                    let Some(texture) = self.texture_for(draw_data, command.texture_id) else {
                        continue;
                    };
                    gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                    gl.scissor(
                        clip_x1 as i32,
                        (fb_height - clip_y2) as i32,
                        (clip_x2 - clip_x1) as i32,
                        (clip_y2 - clip_y1) as i32,
                    );
                    if self.base_vertex {
                        gl.draw_elements_base_vertex(
                            glow::TRIANGLES,
                            count as i32,
                            index_type,
                            (command.idx_offset as usize * std::mem::size_of::<imgui::DrawIdx>())
                                as i32,
                            command.vtx_offset as i32,
                        );
                    } else {
                        // No glDrawElementsBaseVertex (<3.2): bake the vertex
                        // offset into a temporary index buffer for this command.
                        let start = command.idx_offset as usize;
                        let Some(range) = draw_list.idx.get(start..start + count) else {
                            continue;
                        };
                        let adjusted: Vec<imgui::DrawIdx> = range
                            .iter()
                            .map(|index| (*index as u32 + command.vtx_offset) as imgui::DrawIdx)
                            .collect();
                        gl.buffer_data_u8_slice(
                            glow::ELEMENT_ARRAY_BUFFER,
                            bytes_of(&adjusted),
                            glow::STREAM_DRAW,
                        );
                        gl.draw_elements(glow::TRIANGLES, count as i32, index_type, 0);
                    }
                }
            }
        }
    }
}

/// Owns the marker GL context and everything expensive about drawing markers
/// — GL render, BGRA readback, DIB copy/`UpdateLayeredWindow` present, and
/// the overlay z-order raise — on a dedicated thread, coalescing to the
/// newest queued draw job. The event-loop thread only builds the marker
/// ImGui frame and flattens its draw data, so overlay clicks stay
/// responsive while markers are being drawn under software rendering.
fn spawn_marker_worker(
    context: glutin::context::NotCurrentContext,
    surface: Surface<WindowSurface>,
    font_rgba: Vec<u8>,
    font_w: u32,
    font_h: u32,
) -> mpsc::SyncSender<MarkerWorkerMsg> {
    let (tx, rx) = mpsc::sync_channel::<MarkerWorkerMsg>(2);
    thread::spawn(move || {
        platform::register_thread_name("marker presenter");
        let context = match context.make_current(&surface) {
            Ok(context) => context,
            Err(error) => {
                eprintln!("Couldn't make marker context current on worker thread: {error}");
                return;
            }
        };
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| {
                context.display().get_proc_address(name).cast()
            })
        };
        let Some(renderer) = MarkerGpuRenderer::new(gl, &font_rgba, font_w, font_h) else {
            eprintln!("Couldn't initialize the marker GPU renderer on the worker thread");
            return;
        };
        let mut pixels: Vec<u8> = Vec::new();
        let mut pending_resize: Option<(u32, u32)> = None;
        while let Ok(mut msg) = rx.recv() {
            let mut job: Option<MarkerWorkerJob> = None;
            loop {
                match msg {
                    MarkerWorkerMsg::Resize(width, height) => {
                        pending_resize = Some((width, height))
                    }
                    MarkerWorkerMsg::Draw(draw) => job = Some(draw),
                }
                match rx.try_recv() {
                    Ok(next) => msg = next,
                    Err(_) => break,
                }
            }
            if let Some((width, height)) = pending_resize.take() {
                if let (Some(width), Some(height)) =
                    (NonZeroU32::new(width), NonZeroU32::new(height))
                {
                    surface.resize(&context, width, height);
                }
            }
            let Some(job) = job else {
                continue;
            };
            if job.hwnd == 0 {
                continue;
            }
            renderer.render(&job);
            let needed = job.width as usize * job.height as usize * 4;
            if pixels.len() < needed {
                pixels.resize(needed, 0);
            }
            unsafe {
                renderer.gl.read_pixels(
                    0,
                    0,
                    job.width as i32,
                    job.height as i32,
                    glow::BGRA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelPackData::Slice(Some(&mut pixels[..needed])),
                );
            }
            match platform::present_marker_layer_hwnd(
                job.hwnd,
                &pixels[..needed],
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

/// Marker text is drawn in physical display pixels (unlike the panel's
/// logical coords), so boost the font by display height: at 4K the
/// panel's font_global_scale (user/hidpi) would render badge text at
/// half the relative size. Returns the previous scale to restore after
/// `imgui.render()`.
fn boost_marker_font(imgui: &mut imgui::Context, marker_h: f32) -> f32 {
    let prev = imgui.io().font_global_scale;
    let boost = (marker_h / 1080.0).clamp(1.0, 2.0);
    if boost != 1.0 {
        imgui.io_mut().font_global_scale = prev * boost;
    }
    prev
}

/// Scale a colour's alpha by `factor` (marker opacity slider).
fn with_alpha(color: [f32; 4], factor: f32) -> [f32; 4] {
    [
        color[0],
        color[1],
        color[2],
        (color[3] * factor).clamp(0.0, 1.0),
    ]
}

/// Effective marker opacity for a frame (unset/legacy 0 means opaque).
fn effective_marker_opacity(frame: &hunger_overlay_native::markers::MarkerFrame) -> f32 {
    let opacity = frame.marker_opacity;
    if opacity <= 0.0 {
        1.0
    } else {
        opacity.clamp(0.05, 1.0)
    }
}

/// Colour for a price token by coin initial: copper/silver/gold.
fn coin_color(coin: char) -> [f32; 4] {
    match coin {
        'g' => [0.98, 0.80, 0.35, 1.0],
        's' => [0.88, 0.90, 0.94, 1.0],
        'c' => [0.85, 0.55, 0.30, 1.0],
        _ => [1.0, 1.0, 1.0, 1.0],
    }
}

/// Total width of a price string drawn by `draw_price_digits`.
fn price_digits_width(ui: &imgui::Ui, price: &str) -> f32 {
    let parts = hunger_overlay_native::markers::parse_price_parts(price);
    if parts.is_empty() {
        return 0.0;
    }
    let tokens_w: f32 = parts
        .iter()
        .map(|(amount, coin)| ui.calc_text_size(format!("{amount}{coin}"))[0])
        .sum();
    tokens_w + 3.0 * (parts.len() - 1) as f32
}

/// Draw a compact price (`"3g 23s 7c"`) as coin-coloured digit tokens
/// with a dark shadow (readable over any cell art), starting at `x`.
/// Returns the x just past the last token.
fn draw_price_digits(
    ui: &imgui::Ui,
    draw_list: &imgui::DrawListMut<'_>,
    mut x: f32,
    y: f32,
    price: &str,
    opacity: f32,
) -> f32 {
    for (amount, coin) in hunger_overlay_native::markers::parse_price_parts(price) {
        let token = format!("{amount}{coin}");
        draw_list.add_text([x + 1.0, y + 1.0], [0.0, 0.0, 0.0, 0.7 * opacity], &token);
        draw_list.add_text([x, y], with_alpha(coin_color(coin), opacity), &token);
        x += ui.calc_text_size(&token)[0] + 3.0;
    }
    x
}

fn draw_markers_inner(
    ui: &imgui::Ui,
    frame: &hunger_overlay_native::markers::MarkerFrame,
    display_size: [f32; 2],
    draw_list: &imgui::DrawListMut<'_>,
) {
    let sx = display_size[0] / frame.width as f32;
    let sy = display_size[1] / frame.height as f32;
    let mo = effective_marker_opacity(frame);
    MARKER_FRAME_IMAGES.with(|images| images.borrow_mut().clear());

    // Slim badge strip along the cell's bottom edge: a chip only as wide
    // as the quest text (bottom-left). The price is drawn as coloured
    // digits at the top-centre of the item on a translucent dark backdrop
    // pill (bare digits were hard to read over bright item art).
    let text_h = ui.calc_text_size("Ag")[1];
    for badge in &frame.badges {
        let x = badge.frame_x as f32 * sx;
        let y = badge.frame_y as f32 * sy;
        let cell_w = badge.frame_w as f32 * sx;
        let cell_h = badge.frame_h as f32 * sy;
        let chip_h = (text_h + 4.0).min((cell_h * 0.4).max(10.0));
        let top = y + cell_h - chip_h;
        if badge.kind != hunger_overlay_native::markers::BadgeKind::Price {
            let label = badge.text();
            let chip_w = ui.calc_text_size(&label)[0] + 8.0;
            draw_list
                .add_rect(
                    [x - 1.0, top - 1.0],
                    [x + chip_w + 1.0, top + chip_h + 1.0],
                    [0.08, 0.08, 0.08, 0.9 * mo],
                )
                .rounding(3.0)
                .filled(true)
                .build();
            draw_list
                .add_rect(
                    [x, top],
                    [x + chip_w, top + chip_h],
                    with_alpha(badge.kind.color(), mo),
                )
                .rounding(2.0)
                .filled(true)
                .build();
            draw_list.add_text([x + 5.0, top + 3.0], [0.0, 0.0, 0.0, 0.55 * mo], &label);
            draw_list.add_text([x + 4.0, top + 2.0], [1.0, 1.0, 1.0, mo], &label);
        }
        if let Some(price) = &badge.price {
            let w = price_digits_width(ui, price);
            if w > 0.0 {
                // Top-centre of the item box, on a translucent backdrop.
                let start_x = x + (cell_w - w) / 2.0;
                let text_y = y + 3.0;
                draw_list
                    .add_rect(
                        [start_x - 5.0, text_y - 2.0],
                        [start_x + w + 5.0, text_y + text_h + 2.0],
                        [0.02, 0.02, 0.03, 0.55 * mo],
                    )
                    .rounding(5.0)
                    .filled(true)
                    .build();
                draw_price_digits(ui, draw_list, start_x, text_y, price, mo);
            }
        }
    }

    for quest in &frame.quests {
        let center = [quest.frame_x as f32 * sx, quest.frame_y as f32 * sy];
        // Compact markers with no text labels; the legend maps numbers to
        // quests, and the optional item image sits beside the marker.
        let radius = (display_size[1] * 0.009).max(7.0);
        let draw_image = |draw_list: &imgui::DrawListMut<'_>| {
            if !frame.show_marker_images {
                return;
            }
            let img_mo = if quest.dimmed { mo * 0.45 } else { mo };
            let Some((rgba, iw, ih)) = &quest.image_rgba else {
                return;
            };
            if *iw == 0 || *ih == 0 {
                return;
            }
            let side = (radius * 3.0).clamp(20.0, 36.0);
            let scale = side / (*iw).max(*ih) as f32;
            let (w, h) = (*iw as f32 * scale, *ih as f32 * scale);
            let flip = center[0] > display_size[0] * 0.62;
            let min = if flip {
                [center[0] - radius - 6.0 - w, center[1] - h / 2.0]
            } else {
                [center[0] + radius + 6.0, center[1] - h / 2.0]
            };
            let max = [min[0] + w, min[1] + h];
            draw_list
                .add_rect(
                    [min[0] - 2.0, min[1] - 2.0],
                    [max[0] + 2.0, max[1] + 2.0],
                    [0.08, 0.08, 0.08, 0.85 * img_mo],
                )
                .rounding(4.0)
                .filled(true)
                .build();
            let slot = marker_image_slot(rgba, *iw, *ih);
            draw_list
                .add_image(
                    imgui::TextureId::new(MARKER_IMAGE_TEXTURE_BASE + slot),
                    min,
                    max,
                )
                .col([1.0, 1.0, 1.0, img_mo])
                .build();
        };
        if quest.number == 0 {
            // Map Pin spot (item/container): small outlined gold dot.
            draw_list
                .add_circle(center, radius * 0.7 + 1.5, [0.08, 0.08, 0.08, 0.9 * mo])
                .filled(true)
                .build();
            draw_list
                .add_circle(center, radius * 0.7, with_alpha([0.96, 0.79, 0.4, 1.0], mo))
                .filled(true)
                .build();
            draw_list
                .add_circle(
                    center,
                    radius * 0.28,
                    with_alpha([0.12, 0.09, 0.02, 1.0], mo),
                )
                .filled(true)
                .build();
            draw_image(draw_list);
            continue;
        }
        let palette = hunger_overlay_native::quest_markers::PALETTE;
        // Upcoming-stage spots draw grayed out and translucent (the
        // number stays full-strength so the quest is still identifiable).
        let (color, alpha_mo) = if quest.dimmed {
            ([0.52, 0.52, 0.55, 1.0], mo * 0.45)
        } else {
            (
                palette[(quest.number.max(1) as usize - 1) % palette.len()],
                mo,
            )
        };
        // Dark outline + shadowed white number so markers stay readable on
        // the pale parchment map at any palette colour.
        draw_list
            .add_circle(center, radius + 2.0, [0.08, 0.08, 0.08, 0.92 * alpha_mo])
            .filled(true)
            .build();
        draw_list
            .add_circle(center, radius, with_alpha(color, alpha_mo))
            .filled(true)
            .build();
        let number = quest.number.to_string();
        let text_size = ui.calc_text_size(&number);
        let text_pos = [
            center[0] - text_size[0] / 2.0,
            center[1] - text_size[1] / 2.0,
        ];
        draw_list.add_text(
            [text_pos[0] + 1.0, text_pos[1] + 1.0],
            [0.0, 0.0, 0.0, 0.85 * mo],
            &number,
        );
        draw_list.add_text(text_pos, [1.0, 1.0, 1.0, mo], &number);
        draw_image(draw_list);
    }

    if frame.show_legends {
        let (badge_corner, quest_corner) = legend_corners(frame.legend_position);
        let same = badge_corner == quest_corner;
        let top = matches!(badge_corner, LegendCorner::TopLeft | LegendCorner::TopRight);
        // Stack the two legends when they share a corner: at the top
        // the badge legend goes first; at the bottom the quest legend
        // hugs the corner and the badge legend sits above it.
        let mut badge_h = 0.0;
        let mut quest_h = 0.0;
        if same && !top && !frame.quests.is_empty() {
            quest_h = draw_quest_legend(ui, frame, display_size, draw_list, quest_corner, 0.0);
        }
        if !frame.badges.is_empty() {
            let offset = if same && !top && quest_h > 0.0 {
                quest_h + 8.0
            } else {
                0.0
            };
            badge_h = draw_badge_legend(ui, frame, display_size, draw_list, badge_corner, offset);
        }
        if !frame.quests.is_empty() && (!same || top) {
            let offset = if same && badge_h > 0.0 {
                badge_h + 8.0
            } else {
                0.0
            };
            draw_quest_legend(ui, frame, display_size, draw_list, quest_corner, offset);
        }
    }
}

/// Screen corner a legend docks to (Settings: legend position).
#[derive(Clone, Copy, PartialEq, Eq)]
enum LegendCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// (badge-legend corner, quest-legend corner) for a position setting.
fn legend_corners(
    position: hunger_overlay_native::markers::LegendPosition,
) -> (LegendCorner, LegendCorner) {
    use hunger_overlay_native::markers::LegendPosition;
    match position {
        LegendPosition::Default => (LegendCorner::TopRight, LegendCorner::BottomRight),
        LegendPosition::TopLeft => (LegendCorner::TopLeft, LegendCorner::TopLeft),
        LegendPosition::TopRight => (LegendCorner::TopRight, LegendCorner::TopRight),
        LegendPosition::BottomLeft => (LegendCorner::BottomLeft, LegendCorner::BottomLeft),
        LegendPosition::BottomRight => (LegendCorner::BottomRight, LegendCorner::BottomRight),
    }
}

/// Top-left origin of a legend box docked at `corner`, pushed
/// `stack_offset` px away from the corner along the stacking axis.
fn legend_origin(
    corner: LegendCorner,
    display_size: [f32; 2],
    width: f32,
    height: f32,
    stack_offset: f32,
) -> [f32; 2] {
    let margin = 16.0;
    let x = match corner {
        LegendCorner::TopLeft | LegendCorner::BottomLeft => margin,
        LegendCorner::TopRight | LegendCorner::BottomRight => display_size[0] - width - margin,
    };
    let y = match corner {
        LegendCorner::TopLeft | LegendCorner::TopRight => margin + stack_offset,
        LegendCorner::BottomLeft | LegendCorner::BottomRight => {
            display_size[1] - height - margin - stack_offset
        }
    };
    [x, y]
}

/// Legend explaining the item badge colours/text, docked at `corner`
/// (pushed `stack_offset` px from it when stacked). Returns its height.
fn draw_badge_legend(
    ui: &imgui::Ui,
    frame: &hunger_overlay_native::markers::MarkerFrame,
    display_size: [f32; 2],
    draw_list: &imgui::DrawListMut<'_>,
    corner: LegendCorner,
    stack_offset: f32,
) -> f32 {
    use hunger_overlay_native::markers::BadgeKind;
    let mo = effective_marker_opacity(frame);
    let mut lines: Vec<(BadgeKind, String)> = Vec::new();
    for kind in [
        BadgeKind::Pinned,
        BadgeKind::Story,
        BadgeKind::Repeat,
        BadgeKind::Done,
        BadgeKind::Price,
    ] {
        if frame.badges.iter().any(|b| b.kind == kind) {
            let text = match kind {
                BadgeKind::Pinned => "★ n — pinned quest, n left to carry".to_string(),
                BadgeKind::Story => "n — story quest, n left to carry".to_string(),
                BadgeKind::Repeat => "R n — repeatable quest, n left to carry".to_string(),
                BadgeKind::Done => "✓ — you carry enough".to_string(),
                BadgeKind::Price => "3c — base sell price (c/s/g)".to_string(),
            };
            lines.push((kind, text));
        }
    }
    let (pad, line_h, title_h) = (12.0f32, 21.0f32, 22.0f32);
    let text_w = lines
        .iter()
        .map(|(_, text)| ui.calc_text_size(text)[0])
        .fold(0.0f32, f32::max);
    let width = pad * 2.0 + 36.0 + text_w;
    let height = pad * 2.0 + title_h + lines.len() as f32 * line_h;
    let [x0, y0] = legend_origin(corner, display_size, width, height, stack_offset);
    draw_list
        .add_rect(
            [x0, y0],
            [x0 + width, y0 + height],
            [0.04, 0.04, 0.05, 0.82 * mo],
        )
        .rounding(6.0)
        .filled(true)
        .build();
    draw_list.add_text(
        [x0 + pad, y0 + pad * 0.7],
        [0.96, 0.79, 0.4, mo],
        "Item badges",
    );
    for (i, (kind, text)) in lines.iter().enumerate() {
        let y = y0 + pad + title_h + i as f32 * line_h;
        let swatch = [x0 + pad, y + 1.0];
        draw_list
            .add_rect(
                [swatch[0] - 1.0, swatch[1] - 1.0],
                [swatch[0] + 27.0, swatch[1] + line_h - 4.0],
                [0.08, 0.08, 0.08, 0.9 * mo],
            )
            .rounding(3.0)
            .filled(true)
            .build();
        if *kind == BadgeKind::Price {
            // Price swatch mirrors the in-cell rendering: dark chip with
            // coin-coloured digits (no coloured background).
            draw_list
                .add_rect(
                    swatch,
                    [swatch[0] + 25.0, swatch[1] + line_h - 5.0],
                    [0.05, 0.05, 0.06, 0.9 * mo],
                )
                .rounding(3.0)
                .filled(true)
                .build();
            draw_price_digits(ui, draw_list, swatch[0] + 3.0, swatch[1], "9c", mo);
        } else {
            draw_list
                .add_rect(
                    swatch,
                    [swatch[0] + 25.0, swatch[1] + line_h - 5.0],
                    with_alpha(kind.color(), mo),
                )
                .rounding(3.0)
                .filled(true)
                .build();
            let sample = kind.text(3);
            draw_list.add_text(
                [swatch[0] + 3.0, swatch[1] + 1.0],
                [0.0, 0.0, 0.0, 0.55 * mo],
                &sample,
            );
            draw_list.add_text([swatch[0] + 2.0, swatch[1]], [1.0, 1.0, 1.0, mo], &sample);
        }
        draw_list.add_text([x0 + pad + 40.0, y + 2.0], [1.0, 1.0, 1.0, mo], text);
    }
    height
}

/// Legend mapping marker colours/numbers to quests and pins, docked
/// at `corner` (pushed `stack_offset` px from it when stacked).
/// Returns its height.
fn draw_quest_legend(
    ui: &imgui::Ui,
    frame: &hunger_overlay_native::markers::MarkerFrame,
    display_size: [f32; 2],
    draw_list: &imgui::DrawListMut<'_>,
    corner: LegendCorner,
    stack_offset: f32,
) -> f32 {
    let palette = hunger_overlay_native::quest_markers::PALETTE;
    let mut lines: Vec<([f32; 4], String)> = Vec::new();
    let mut quests: Vec<_> = frame.quests.iter().filter(|q| q.number > 0).collect();
    quests.sort_by_key(|q| q.number);
    // One legend line per distinct (quest number, objective label): a quest
    // with several collect objectives (e.g. 5x Damp Rag *and* 20x Saltpetre)
    // needs a line per objective, not just the first spot's label.
    let mut seen_quests = std::collections::HashSet::new();
    for q in quests {
        if !seen_quests.insert((q.number, q.label.clone(), q.dimmed)) {
            continue;
        }
        // Upcoming-stage lines get a gray swatch and a suffix, matching
        // the grayed-out markers on the map.
        let color = if q.dimmed {
            [0.55, 0.55, 0.58, 1.0]
        } else {
            palette[(q.number.max(1) as usize - 1) % palette.len()]
        };
        let suffix = if q.dimmed { " (next stage)" } else { "" };
        lines.push((color, format!("{}. {}{}", q.number, q.label, suffix)));
    }
    let mut seen_pins = std::collections::HashSet::new();
    for q in frame.quests.iter().filter(|q| q.number == 0) {
        if !seen_pins.insert(q.label.clone()) {
            continue;
        }
        let text = if q.count > 1 {
            format!("{} · {}", q.label, q.count)
        } else {
            q.label.clone()
        };
        lines.push(([0.96, 0.79, 0.4, 1.0], text));
    }
    const MAX_LINES: usize = 12;
    let total = lines.len();
    lines.truncate(MAX_LINES);
    if total > MAX_LINES {
        lines.push((
            [0.75, 0.75, 0.75, 1.0],
            format!("+{} more", total - MAX_LINES),
        ));
    }

    let (pad, line_h, title_h) = (10.0f32, 18.0f32, 20.0f32);
    let text_w = lines
        .iter()
        .map(|(_, text)| ui.calc_text_size(text)[0])
        .fold(0.0f32, f32::max);
    let width = pad * 2.0 + 22.0 + text_w;
    let height = pad * 2.0 + title_h + lines.len() as f32 * line_h;
    let [x0, y0] = legend_origin(corner, display_size, width, height, stack_offset);
    let mo = effective_marker_opacity(frame);
    draw_list
        .add_rect(
            [x0, y0],
            [x0 + width, y0 + height],
            [0.04, 0.04, 0.05, 0.78 * mo],
        )
        .rounding(6.0)
        .filled(true)
        .build();
    draw_list.add_text([x0 + pad, y0 + pad * 0.6], [0.96, 0.79, 0.4, mo], "Markers");
    for (i, (color, text)) in lines.iter().enumerate() {
        let y = y0 + pad + title_h + i as f32 * line_h;
        let dot = [x0 + pad + 6.0, y + line_h / 2.0];
        draw_list
            .add_circle(dot, 6.5, [0.08, 0.08, 0.08, 0.9 * mo])
            .filled(true)
            .build();
        draw_list
            .add_circle(dot, 5.0, with_alpha(*color, mo))
            .filled(true)
            .build();
        draw_list.add_text([x0 + pad + 18.0, y + 2.0], [1.0, 1.0, 1.0, mo], text);
    }
    height
}

/// Scale panel layout metrics with the font-size setting: scaling
/// glyphs alone (font_global_scale) left paddings/spacings fixed, so
/// extreme sizes distorted the layout (cramped at 1.75x, airy at 0.75x).
/// Base values mirror `initialize_imgui` / ImGui defaults at scale 1.
fn apply_scaled_panel_style(imgui: &mut Context, scale: f32) {
    let style = imgui.style_mut();
    let s = |v: f32| v * scale;
    style.window_padding = [s(10.0), s(8.0)];
    style.frame_padding = [s(7.0), s(4.0)];
    style.cell_padding = [s(4.0), s(2.0)];
    style.item_spacing = [s(6.0), s(5.0)];
    style.item_inner_spacing = [s(4.0), s(4.0)];
    style.indent_spacing = s(21.0);
    style.scrollbar_size = s(14.0);
    style.grab_min_size = s(10.0);
}

fn initialize_imgui(window: &Window) -> (WinitPlatform, Context) {
    let mut imgui = Context::create();
    imgui.set_ini_filename(None);
    // Windows move by their title bars only. The default (false)
    // lets a drag on any empty space move the window — which
    // fought map panning (dragging the map moved its window).
    imgui.io_mut().config_windows_move_from_title_bar_only = true;

    let mut platform = WinitPlatform::new(&mut imgui);
    // Default (true scale factor), not Rounded: the canvas display size
    // is set from the true scale in set_display_size_for_window, and
    // Rounded would convert CursorMoved positions with round(scale)
    // instead — at 125%/150% scaling ImGui would hit-test clicks at
    // phys/round(scale) while panels draw at phys/scale, so clicks
    // landed offset from (often far from) the widget under the cursor.
    platform.attach_window(imgui.io_mut(), window, HiDpiMode::Default);
    // Rasterise the atlas at hidpi size: font_global_scale is
    // user_scale/hidpi (see below), which keeps logical text size right
    // only if glyphs were rasterised at 15*hidpi — at 15px flat, 200%
    // scaling rendered text at a fixed 15 physical px (tiny on 4K).
    let font_px = 15.0 * platform.hidpi_factor() as f32;
    // Prefer Segoe UI when available: the embedded default font lacks the
    // ★/✓/≥/— glyphs the UI uses (they rendered as "?"), and Segoe UI itself
    // lacks some symbols (✓) that Segoe UI Symbol provides as a fallback.
    // Falls back to the embedded font on systems without Segoe UI.
    static SEGOE_UI: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    static SEGOE_SYM: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    let mut font_sources: Vec<FontSource> = Vec::new();
    if let Some(data) = SEGOE_UI.get_or_init(|| std::fs::read(r"C:\Windows\Fonts\segoeui.ttf").ok())
    {
        font_sources.push(FontSource::TtfData {
            data,
            size_pixels: font_px,
            config: None,
        });
        if let Some(sym) =
            SEGOE_SYM.get_or_init(|| std::fs::read(r"C:\Windows\Fonts\seguisym.ttf").ok())
        {
            font_sources.push(FontSource::TtfData {
                data: sym,
                size_pixels: font_px,
                config: Some(imgui::FontConfig {
                    glyph_ranges: imgui::FontGlyphRanges::from_slice(&[
                        0x2013, 0x2014, 0x2022, 0x2022, 0x2190, 0x21FF, 0x2265, 0x2265, 0x2300,
                        0x23FF, 0x25A0, 0x25FF, 0x2600, 0x26FF, 0x2700, 0x27BF, 0,
                    ]),
                    ..Default::default()
                }),
            });
        }
    }
    // Font Awesome Pro jelly-fill icons (bundled) for view/pin
    // glyphs, which read far better than the small Segoe UI Symbol
    // shapes. The whole private-use range is included so newly used
    // glyphs render instead of falling back to '?'.
    static FA_JELLY: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let fa = FA_JELLY.get_or_init(|| include_bytes!("../assets/fa.ttf").to_vec());
    font_sources.push(FontSource::TtfData {
        data: fa,
        size_pixels: font_px,
        config: Some(imgui::FontConfig {
            glyph_ranges: imgui::FontGlyphRanges::from_slice(&[0xF000, 0xF8FF, 0]),
            ..Default::default()
        }),
    });
    if font_sources.is_empty() {
        font_sources.push(FontSource::DefaultFontData { config: None });
    }
    imgui.fonts().add_font(&font_sources);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redraw_delay_matrix() {
        let interval = Duration::from_millis(16);
        // Visible + dynamic: adaptive interval, whatever the
        // marker layer is doing.
        assert_eq!(redraw_delay(true, true, interval, false), interval);
        assert_eq!(redraw_delay(true, true, interval, true), interval);
        // Visible + static (damage tracking): poll-only cadence.
        assert_eq!(
            redraw_delay(true, false, interval, false),
            Duration::from_millis(50)
        );
        assert_eq!(
            redraw_delay(true, false, interval, true),
            Duration::from_millis(50)
        );
        // Hidden but markers/quick map up: 10 Hz responsiveness.
        assert_eq!(
            redraw_delay(false, true, interval, true),
            Duration::from_millis(100)
        );
        assert_eq!(
            redraw_delay(false, false, interval, true),
            Duration::from_millis(100)
        );
        // Hidden and idle: slow polls only.
        assert_eq!(
            redraw_delay(false, false, interval, false),
            Duration::from_secs(2)
        );
        assert_eq!(
            redraw_delay(false, true, interval, false),
            Duration::from_secs(2)
        );
    }

    #[test]
    fn interacting_window() {
        assert!(is_interacting(true, Duration::from_secs(10)));
        assert!(is_interacting(false, Duration::from_millis(749)));
        assert!(!is_interacting(false, Duration::from_millis(750)));
        assert!(!is_interacting(false, Duration::from_secs(10)));
    }

    fn base_state() -> RedrawState {
        RedrawState {
            visible: true,
            redraw_interval: Duration::from_millis(16),
            marker_or_quickmap_active: false,
            interacting: false,
            mouse_moved: false,
            became_visible: false,
            images_inflight: false,
            generation_changed: false,
            display_changed: false,
            always_dynamic: false,
            want_text_input: false,
        }
    }

    #[test]
    fn should_redraw_decision_matrix() {
        let never = |_: DamageCheck| false;
        // Static visible canvas: not dynamic, poll cadence.
        let (delay, dynamic) = should_redraw(base_state(), never);
        assert!(!dynamic);
        assert_eq!(delay, Duration::from_millis(50));
        // Any pure signal makes it dynamic at the redraw interval.
        for mutate in [
            |s: &mut RedrawState| s.interacting = true,
            |s: &mut RedrawState| s.mouse_moved = true,
            |s: &mut RedrawState| s.became_visible = true,
            |s: &mut RedrawState| s.images_inflight = true,
            |s: &mut RedrawState| s.generation_changed = true,
            |s: &mut RedrawState| s.display_changed = true,
            |s: &mut RedrawState| s.always_dynamic = true,
            |s: &mut RedrawState| s.want_text_input = true,
        ] {
            let mut s = base_state();
            mutate(&mut s);
            let (delay, dynamic) = should_redraw(s, never);
            assert!(dynamic);
            assert_eq!(delay, Duration::from_millis(16));
        }
        // Hidden + idle: 2 s. Hidden + markers: 100 ms (dynamic or not).
        let mut s = base_state();
        s.visible = false;
        assert_eq!(should_redraw(s, never), (Duration::from_secs(2), false));
        s.marker_or_quickmap_active = true;
        assert_eq!(
            should_redraw(s, never),
            (Duration::from_millis(100), false)
        );
    }

    #[test]
    fn should_redraw_side_checks_are_lazy_and_ordered() {
        use std::cell::RefCell;
        // Interacting: no side check runs at all (flags survive).
        let seen = RefCell::new(Vec::new());
        let mut s = base_state();
        s.interacting = true;
        let (_, dynamic) = should_redraw(s, |c| {
            seen.borrow_mut().push(c);
            true
        });
        assert!(dynamic);
        assert!(seen.borrow().is_empty());
        // UiDirty fires first and short-circuits the rest.
        let seen = RefCell::new(Vec::new());
        let (_, dynamic) = should_redraw(base_state(), |c| {
            seen.borrow_mut().push(c);
            c == DamageCheck::UiDirty
        });
        assert!(dynamic);
        assert_eq!(*seen.borrow(), [DamageCheck::UiDirty]);
        // All side checks false + inflight true: UiDirty and
        // ImageResults run, UpdateTagChanged does not.
        let seen = RefCell::new(Vec::new());
        let mut s = base_state();
        s.images_inflight = true;
        let (_, dynamic) = should_redraw(s, |c| {
            seen.borrow_mut().push(c);
            false
        });
        assert!(dynamic);
        assert_eq!(
            *seen.borrow(),
            [DamageCheck::UiDirty, DamageCheck::ImageResults]
        );
        // Nothing fires: all three run in order, result static.
        let seen = RefCell::new(Vec::new());
        let (delay, dynamic) = should_redraw(base_state(), |c| {
            seen.borrow_mut().push(c);
            false
        });
        assert!(!dynamic);
        assert_eq!(delay, Duration::from_millis(50));
        assert_eq!(
            *seen.borrow(),
            [
                DamageCheck::UiDirty,
                DamageCheck::ImageResults,
                DamageCheck::UpdateTagChanged
            ]
        );
    }
}
