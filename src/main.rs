// GUI subsystem: launching the overlay must not open a console window
// (stderr diagnostics are simply dropped when there is no terminal).
#![cfg_attr(windows, windows_subsystem = "windows")]

use hunger_overlay_native::{
    app::{App, ViewKind},
    platform::{self, HotkeyEvent, PlatformEvent},
};

use std::{
    collections::HashMap,
    num::NonZeroU32,
    sync::{mpsc, Arc},
    thread,
    time::{Duration, Instant},
};

use egui::{Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Vec2};
use glow::HasContext;
use glutin::{
    config::{ConfigTemplateBuilder, GlConfig},
    context::{NotCurrentGlContext, PossiblyCurrentContext, PossiblyCurrentGlContext},
    display::{GetGlDisplay, GlDisplay},
    surface::{GlSurface, Surface, SurfaceAttributesBuilder, WindowSurface},
};
use raw_window_handle::HasWindowHandle;
use winit::{
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    monitor::MonitorHandle,
    window::{Window, WindowAttributes, WindowLevel},
};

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
    /// egui asked for a repaint after the last presented frame
    /// (animations, cursor blink, spinner): force one more frame.
    egui_wants_repaint: bool,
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
        || state.want_text_input
        || state.egui_wants_repaint;
    let delay = redraw_delay(
        state.visible,
        dynamic,
        state.redraw_interval,
        state.marker_or_quickmap_active,
    );
    (delay, dynamic)
}

/// Install the UI fonts on an egui context: Segoe UI as the primary
/// proportional/monospace face when available (the embedded default
/// font lacks the ★/✓/≥/— glyphs the UI uses), Segoe UI Symbol as
/// a fallback for symbols Segoe UI lacks (✓), and the bundled
/// Font Awesome font for the private-use view/pin glyphs. Falls
/// back to egui's defaults on systems without Segoe UI.
fn install_fonts(ctx: &egui::Context) {
    fn insert(ctx: &egui::Context, name: &str, data: egui::FontData, priority: egui::FontPriority) {
        ctx.add_font(egui::FontInsert::new(
            name,
            data,
            vec![
                egui::InsertFontFamily {
                    family: FontFamily::Proportional,
                    priority,
                },
                egui::InsertFontFamily {
                    family: FontFamily::Monospace,
                    priority,
                },
            ],
        ));
    }
    if let Ok(data) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        insert(
            ctx,
            "SegoeUI",
            egui::FontData::from_owned(data),
            egui::FontPriority::Highest,
        );
        if let Ok(sym) = std::fs::read(r"C:\Windows\Fonts\seguisym.ttf") {
            insert(
                ctx,
                "SegoeUISymbol",
                egui::FontData::from_owned(sym),
                egui::FontPriority::Lowest,
            );
        }
    }
    // Material Symbols Outlined (bundled): the v1 icon set.
    // Referenced by PUA codepoint (see ViewKind::glyph).
    insert(
        ctx,
        "MaterialSymbols",
        egui::FontData::from_static(include_bytes!("../assets/material-symbols-outlined.ttf")),
        egui::FontPriority::Lowest,
    );
    insert(
        ctx,
        "FontAwesome",
        egui::FontData::from_static(include_bytes!("../assets/fa.ttf")),
        egui::FontPriority::Lowest,
    );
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
    let initial_bounds = initial_app.saved_bounds();
    let (event_loop, window, mut surface, gl_context, config) = create_window(initial_bounds);
    // The canvas spans the whole virtual desktop (every monitor),
    // so the shell panel can be dragged onto a secondary display
    // while the game runs on the primary. The marker layer below
    // still follows the game's monitor (`marker_rect`, synced in
    // the poll below). `canvas_rect` is in physical pixels.
    let mut canvas_rect = virtual_desktop_rect(&window);
    apply_physical_rect(&window, canvas_rect);
    let event_proxy = event_loop.create_proxy();
    let _tray = platform::start_tray(event_proxy.clone());
    let gl = Arc::new(unsafe {
        glow::Context::from_loader_function_cstr(|name| {
            gl_context.display().get_proc_address(name).cast()
        })
    });
    let mut painter = egui_glow::Painter::new(gl.clone(), "", None, false)
        .expect("failed to initialize egui glow painter");
    // egui context + winit state. Font sizes/spacing scale with the
    // Font size setting inside `draw_canvas` (per-frame style), so
    // the context itself only needs fonts installed once.
    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let mut egui_state = egui_winit::State::new(
        ctx.clone(),
        egui::ViewportId::ROOT,
        &window,
        Some(window.scale_factor() as f32),
        None,
        Some(painter.max_texture_side()),
    );
    // AMD consumer drivers force the WGL swap chain opaque (cleared
    // alpha-0 pixels present as black), so on AMD the canvas bypasses
    // `swap_buffers` and is presented like the marker layer instead:
    // render, read back, `UpdateLayeredWindow` with per-pixel alpha.
    // See `gl_context::needs_layered_present`.
    let (gl_vendor, gl_renderer) = unsafe {
        (
            gl.get_parameter_string(glow::VENDOR),
            gl.get_parameter_string(glow::RENDERER),
        )
    };
    let mut use_layered_canvas = cfg!(windows)
        && hunger_overlay_native::gl_context::needs_layered_present(&gl_vendor, &gl_renderer);
    eprintln!(
        "OpenGL vendor: {gl_vendor} renderer: {gl_renderer} layered canvas present: {use_layered_canvas}"
    );
    let mut images = hunger_overlay_native::ui_images::UiImages::default();
    let mut app = initial_app;
    app.set_game_rect_local(game_rect_local(
        &window,
        canvas_rect,
        app.game_window_title(),
    ));
    // Logical rect the marker window was last synced to (None =
    // never synced; the first poll applies the game's monitor).
    let mut marker_rect: Option<hunger_overlay_native::window_bounds::Rect> = None;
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
    // Marker frames are plain data (badges/quests/legends), so the
    // worker thread runs its own egui context + painter and draws
    // them directly (see spawn_marker_worker).
    let marker_worker_tx = spawn_marker_worker(marker_context, marker_surface);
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
    let mut last_mouse_pos: Option<Pos2> = None;
    // Canvas mouse press since the last redraw: in exclusive mode
    // the canvas stays WS_EX_NOACTIVATE, so OS activation happens
    // only when the press lands in a text field (checked post-pass).
    let mut canvas_mouse_pressed = false;
    let mut canvas_os_focused = false;
    // Exclusive mode: once shown, the marker window stays shown
    // (empty frames present transparent) instead of toggling —
    // show/hide churn over an FSO game forces swapchain reloads.
    let mut marker_was_shown = false;
    let mut prev_visible = true;
    let mut prev_activate = true;
    // Display size (points) as of the last presented canvas frame
    // (a size change — startup resize, monitor move — must repaint
    // even when nothing else changed; the first frames can
    // legitimately present empty while the surface is still
    // 0-sized).
    let mut last_canvas_display = Vec2::ZERO;
    // egui asked for another repaint after the last presented
    // frame (animation/cursor blink): force one more frame, then
    // clear (the next frame's output re-arms it if still needed).
    let mut egui_wants_repaint = false;
    // Modifier state as of the last ModifiersChanged event (for
    // Alt+digit view toggles; live GetAsyncKeyState races keyup).
    let mut modifiers = winit::keyboard::ModifiersState::empty();
    // Last marker frame handed to the presenter. Skipping unchanged
    // frames avoids a full marker render + readback 10x/second.
    let mut last_presented_marker_frame: Option<hunger_overlay_native::markers::MarkerFrame> = None;
    // Generation of that frame: lets the tick skip cloning the
    // marker frame entirely when nothing changed.
    let mut last_presented_generation: Option<u64> = None;
    // Quest marker (index into the presented frame's quests)
    // the cursor hovered at the last sent job, for the map
    // hover tooltip; a change re-sends the same frame.
    let mut last_hover: Option<usize> = None;
    let mut marker_worker_dead = false;
    if let Err(error) = platform::set_marker_passthrough(&marker_window) {
        eprintln!("Couldn't make marker window transparent and click-through: {error}");
    }
    let mut marker_visible = false;
    let mut last_marker_zorder_check = Instant::now() - Duration::from_millis(500);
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
        if let Err(error) = platform::set_click_through(&window, true, app.exclusive_mode()) {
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
    let mut last_game_window_check = Instant::now() - Duration::from_secs(3);

    #[allow(deprecated)]
    event_loop
        .run(move |event, target| {
            match event {
                Event::WindowEvent {
                    window_id,
                    event: marker_event,
                } if window_id == marker_window_id => match marker_event {
                    // Marker frames are rendered by the marker worker
                    // thread; nothing to do here.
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
                Event::NewEvents(_) => {}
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
                    if let Err(error) =
                        platform::set_click_through(&window, enabled, app.exclusive_mode())
                    {
                        eprintln!("Couldn't change click-through: {error}");
                    }
                }
                Event::UserEvent(PlatformEvent::Hotkey(HotkeyEvent::ToggleMarkers)) => {
                    app.toggle_markers_bind();
                }
                Event::UserEvent(PlatformEvent::Hotkey(HotkeyEvent::SyncJournal)) => {
                    // Sync runs on its own thread and completion is
                    // polled from the tick, so it works while hidden:
                    // don't pop the overlay out just to sync.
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
                        ctx.input(|i| i.pointer.any_down()),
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
                    let mouse_pos = ctx.input(|i| i.pointer.latest_pos());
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
                    let ppp_now = egui_winit::pixels_per_point(&ctx, &window).max(0.01);
                    let inner_now = window.inner_size();
                    let cur_display = Vec2::new(
                        inner_now.width as f32 / ppp_now,
                        inner_now.height as f32 / ppp_now,
                    );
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
                            display_changed: cur_display != last_canvas_display,
                            always_dynamic: app.canvas_always_dynamic(),
                            want_text_input: ctx.egui_wants_keyboard_input(),
                            egui_wants_repaint,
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
                        if let Err(error) = platform::set_click_through(
                            &window,
                            ignore_cursor,
                            app.exclusive_mode(),
                        ) {
                            eprintln!("Couldn't toggle canvas pass-through: {error}");
                        }
                        last_ignore_cursor = ignore_cursor;
                    }
                    if last_game_window_check.elapsed() >= Duration::from_secs(2) {
                        let title = app.game_window_title().to_string();
                        app.set_game_window_found(platform::find_window_title(&title));
                        // The canvas always spans the virtual
                        // desktop (it resized/repositioned only when
                        // the display layout changes, so the shell
                        // can rest on any monitor); the marker layer
                        // follows the game to its monitor (its
                        // surface resizes via its Resized event).
                        let desired_canvas = virtual_desktop_rect(&window);
                        if desired_canvas != canvas_rect {
                            canvas_rect = desired_canvas;
                            apply_physical_rect(&window, desired_canvas);
                        }
                        app.set_game_rect_local(game_rect_local(&window, canvas_rect, &title));
                        let desired_marker = game_monitor_rect(&window, &title);
                        if marker_rect != Some(desired_marker) {
                            marker_rect = Some(desired_marker);
                            apply_logical_rect(&marker_window, desired_marker);
                        }
                        last_game_window_check = Instant::now();
                    }
                    // Markers are independent of panel visibility: hiding the
                    // panel (Ctrl+Shift+H) keeps the marker layer drawing.
                    // In exclusive mode the marker window stays shown
                    // once first shown (empty frames present
                    // transparent): toggling a fullscreen layered
                    // window over an FSO game makes it reload.
                    let desired_marker_visible = app.live_marker_nonempty()
                        || (app.exclusive_mode() && marker_was_shown);
                    if desired_marker_visible != marker_visible {
                        if desired_marker_visible {
                            // Winit may rewrite cached window styles during
                            // show/hide, so restore click-through BEFORE the
                            // marker layer becomes visible.
                            if let Err(error) = platform::set_marker_passthrough(&marker_window) {
                                eprintln!("Couldn't restore marker passthrough: {error}");
                            }
                            marker_was_shown = true;
                        }
                        // SW_SHOWNOACTIVATE path: the marker window must
                        // never activate (winit's set_visible would).
                        if let Err(error) =
                            platform::set_window_visible(&marker_window, desired_marker_visible, false)
                        {
                            eprintln!("Couldn't toggle marker visibility: {error}");
                        }
                        if desired_marker_visible {
                            if let Err(error) = platform::raise_overlay_above_marker(&window) {
                                eprintln!("Couldn't keep overlay above marker layer: {error}");
                            }
                        } else {
                            last_presented_marker_frame = None;
                            last_presented_generation = None;
                            last_hover = None;
                        }
                        marker_visible = desired_marker_visible;
                    }
                    // The fullscreen game can re-raise itself above
                    // the marker layer inside the topmost band (focus
                    // regain, mode switches, loading screens) — and in
                    // exclusive mode the marker window stays shown
                    // forever, so the raise-on-show above never runs
                    // again and the markers stay buried. Poll the
                    // z-order a few times a second and re-raise only
                    // when the marker layer actually sank below the
                    // game (no z-order churn in the normal case),
                    // then put the canvas back above the markers.
                    if marker_visible
                        && last_marker_zorder_check.elapsed() >= Duration::from_millis(500)
                    {
                        last_marker_zorder_check = Instant::now();
                        if let Some(marker_hwnd) = platform::window_hwnd(&marker_window) {
                            if platform::marker_below_game(marker_hwnd, app.game_window_title())
                            {
                                if let Err(error) = platform::raise_marker_hwnd(marker_hwnd) {
                                    eprintln!("Couldn't re-raise marker layer: {error}");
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
                    // Throttle redraw requests to the adaptive
                    // interval: when a request is skipped, the
                    // WaitUntil deadline set above is what wakes
                    // us next, instead of the redraw event waking
                    // us instantly and resetting the deadline
                    // forever (busy spin). Marker-layer jobs are
                    // sent below regardless of canvas visibility,
                    // so a hidden canvas needs no redraw requests.
                    if visible && dynamic && last_redraw_at.elapsed() >= redraw_interval {
                        window.request_redraw();
                        last_redraw_at = Instant::now();
                        // Only consume the generation/display when
                        // the frame will actually have drawn into a
                        // real surface (a 0-sized startup frame
                        // must not freeze the canvas empty).
                        if cur_display.x > 0.0 && cur_display.y > 0.0 {
                            last_canvas_generation = Some(generation);
                            last_canvas_display = cur_display;
                            egui_wants_repaint = false;
                        }
                    }
                    // Marker jobs are built here (regardless of
                    // panel visibility), at the same 100ms present
                    // cadence as before.
                    if marker_visible && last_marker_render.elapsed() >= Duration::from_millis(100)
                    {
                        let generation = app.live_frame_generation();
                        // Send a job when the frame changed, or
                        // when only the hovered map marker did
                        // (tooltip show/hide on a static frame).
                        let dest = marker_window
                            .outer_position()
                            .map(|position| (position.x, position.y))
                            .unwrap_or((0, 0));
                        let mut send: Option<(
                            hunger_overlay_native::markers::MarkerFrame,
                            Option<usize>,
                            Option<u64>,
                        )> = None;
                        // Skip the clone when the generation says
                        // the presented frame is current.
                        if last_presented_generation != Some(generation) {
                            match app.live_visible_frame() {
                                Some(frame) => {
                                    if last_presented_marker_frame.as_ref() != Some(&frame) {
                                        let hover = hovered_marker(&frame, dest, marker_size);
                                        send = Some((frame, hover, Some(generation)));
                                    }
                                }
                                None => {
                                    // Frame cleared/suppressed/disabled:
                                    // present an empty frame once so the
                                    // surface clears. In borderless the
                                    // window hides anyway; in exclusive
                                    // mode it stays shown, so without
                                    // this the last frame's markers would
                                    // linger on screen indefinitely.
                                    if let Some(prev) = &last_presented_marker_frame {
                                        if !prev.badges.is_empty() || !prev.quests.is_empty() {
                                            let mut empty = prev.clone();
                                            empty.badges.clear();
                                            empty.quests.clear();
                                            send = Some((empty, None, Some(generation)));
                                        } else {
                                            last_presented_generation = Some(generation);
                                        }
                                    } else {
                                        last_presented_generation = Some(generation);
                                    }
                                }
                            }
                        }
                        if send.is_none() {
                            if let Some(frame) = &last_presented_marker_frame {
                                let hover = hovered_marker(frame, dest, marker_size);
                                if hover != last_hover {
                                    send = Some((frame.clone(), hover, None));
                                }
                            }
                        }
                        if let Some((frame, hover, gen)) = send {
                            last_marker_render = Instant::now();
                            let job = MarkerWorkerJob {
                                hwnd: platform::window_hwnd(&marker_window).unwrap_or(0),
                                // Exclusive mode: skip the per-present
                                // TOPMOST raise of the canvas (z-order
                                // churn over the game); the raise on
                                // marker show (above) is enough there.
                                overlay_hwnd: if app.exclusive_mode() {
                                    0
                                } else {
                                    platform::window_hwnd(&window).unwrap_or(0)
                                },
                                x: dest.0,
                                y: dest.1,
                                width: marker_size.0,
                                height: marker_size.1,
                                frame: frame.clone(),
                                hover,
                                font_scale: app.font_scale(),
                            };
                            match marker_worker_tx.try_send(MarkerWorkerMsg::Draw(job)) {
                                Ok(()) => {
                                    last_presented_marker_frame = Some(frame);
                                    if let Some(gen) = gen {
                                        last_presented_generation = Some(gen);
                                    }
                                    last_hover = hover;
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
                    painter.clear([inner.width, inner.height], [0.0, 0.0, 0.0, 0.0]);
                    let raw_input = egui_state.take_egui_input(&window);
                    let full_output = ctx.run_pass(raw_input, |ctx| {
                        app.draw_canvas(ctx, &mut images, &mut egui_state)
                    });
                    // Exclusive mode: the canvas stays
                    // WS_EX_NOACTIVATE, so clicks don't activate it
                    // (the game would lose foreground and reload its
                    // window). Activate only when this press landed
                    // keyboard focus in a widget (text field), which
                    // needs real key events to reach the panel.
                    if app.exclusive_mode() && canvas_mouse_pressed {
                        let focused = ctx.memory(|m| m.focused().is_some());
                        if focused && !canvas_os_focused {
                            let _ = platform::activate_window(&window);
                        }
                    }
                    canvas_mouse_pressed = false;
                    let egui::FullOutput {
                        shapes,
                        mut textures_delta,
                        pixels_per_point: ppp,
                        platform_output,
                        viewport_output,
                        ..
                    } = full_output;
                    let primitives = ctx.tessellate(shapes, ppp);
                    egui_state.handle_platform_output(&window, platform_output);
                    painter.paint_and_update_textures(
                        [inner.width, inner.height],
                        ppp,
                        &primitives,
                        &mut textures_delta,
                    );
                    if let Some(out) = viewport_output.get(&egui::ViewportId::ROOT) {
                        if out.repaint_delay < Duration::from_secs(60) {
                            egui_wants_repaint = true;
                        }
                    }
                    if use_layered_canvas && inner.width > 0 && inner.height > 0 {
                        // AMD: the swap chain would present the cleared
                        // (0,0,0,0) background as opaque black. Read the
                        // premultiplied framebuffer back (egui blends
                        // premultiplied alpha, which is what
                        // `UpdateLayeredWindow` expects) and present it
                        // as a layered window instead of swapping. See
                        // `needs_layered_present`.
                        let needed = inner.width as usize * inner.height as usize * 4;
                        if canvas_pixels.len() < needed {
                            canvas_pixels.resize(needed, 0);
                        }
                        unsafe {
                            let gl = painter.gl();
                            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
                            gl.read_pixels(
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
                    let _ = egui_state.on_window_event(&window, &WindowEvent::Resized(size));
                }
                Event::WindowEvent {
                    event: WindowEvent::MouseInput { button, .. },
                    ..
                } if platform::egui_pointer_button(button).is_none() => {
                    last_input_at = Instant::now();
                }
                Event::WindowEvent {
                    event: WindowEvent::ModifiersChanged(m),
                    ..
                } => {
                    modifiers = m.state();
                    last_input_at = Instant::now();
                    let _ = egui_state
                        .on_window_event(&window, &WindowEvent::ModifiersChanged(m));
                }
                event => {
                    last_input_at = Instant::now();
                    // Alt+1..7 toggles view windows (grid order:
                    // Search, Quests, Keep, Map, Teach, Settings,
                    // Debug). Consumed before egui sees the key.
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
                        if let Event::WindowEvent {
                            window_id,
                            event: window_event,
                        } = &event
                        {
                            if *window_id == window.id() {
                                match window_event {
                                    WindowEvent::Focused(f) => canvas_os_focused = *f,
                                    WindowEvent::MouseInput {
                                        state: winit::event::ElementState::Pressed,
                                        ..
                                    } => canvas_mouse_pressed = true,
                                    _ => {}
                                }
                                let _ = egui_state.on_window_event(&window, window_event);
                            }
                        }
                    }
                }
            }
        })
        .expect("winit event loop failed");
}

/// One marker draw job for the worker thread: the frame to draw
/// (plain data, safe to send off-thread) plus where to present it.
struct MarkerWorkerJob {
    hwnd: usize,
    overlay_hwnd: usize,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    frame: hunger_overlay_native::markers::MarkerFrame,
    /// Quest marker index (into `frame.quests`) under the
    /// cursor, for the hover tooltip.
    hover: Option<usize>,
    font_scale: f32,
}

// The Draw variant carries a whole MarkerFrame (incl. badge
// format strings); frames are cloned per draw regardless, so
// boxing the enum variant would save nothing measurable.
#[allow(clippy::large_enum_variant)]
enum MarkerWorkerMsg {
    Draw(MarkerWorkerJob),
    Resize(u32, u32),
}

/// FNV-1a hash of an RGBA thumbnail, for the worker's texture cache.
fn marker_image_hash(rgba: &[u8], width: u32, height: u32) -> u64 {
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
    hash
}

/// Owns the marker GL context and everything expensive about drawing markers
/// — egui pass, GL render, BGRA readback, DIB copy/`UpdateLayeredWindow`
/// present, and the overlay z-order raise — on a dedicated thread,
/// coalescing to the newest queued draw job. The event-loop thread only
/// sends the latest `MarkerFrame`, so overlay clicks stay responsive
/// while markers are being drawn under software rendering.
fn spawn_marker_worker(
    context: glutin::context::NotCurrentContext,
    surface: Surface<WindowSurface>,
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
        let gl = Arc::new(unsafe {
            glow::Context::from_loader_function_cstr(|name| {
                context.display().get_proc_address(name).cast()
            })
        });
        let mut painter = match egui_glow::Painter::new(gl.clone(), "", None, false) {
            Ok(painter) => painter,
            Err(error) => {
                eprintln!("Couldn't initialize the marker egui painter: {error}");
                return;
            }
        };
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let mut image_cache: HashMap<u64, egui::TextureHandle> = HashMap::new();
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
            if job.hwnd == 0 || job.width == 0 || job.height == 0 {
                continue;
            }
            painter.clear([job.width, job.height], [0.0, 0.0, 0.0, 0.0]);
            let mut raw_input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    Pos2::ZERO,
                    Vec2::new(job.width as f32, job.height as f32),
                )),
                ..Default::default()
            };
            // Points are physical pixels here (no native window
            // scale to derive it from): pin ppp to 1 via viewport info.
            raw_input.viewports.insert(
                egui::ViewportId::ROOT,
                egui::ViewportInfo {
                    native_pixels_per_point: Some(1.0),
                    ..Default::default()
                },
            );
            let frame = job.frame.clone();
            let font_scale = job.font_scale;
            let hover = job.hover;
            let full_output = ctx.run_pass(raw_input, |ctx| {
                draw_markers(ctx, &frame, hover, font_scale, &mut image_cache);
            });
            let egui::FullOutput {
                shapes,
                mut textures_delta,
                ..
            } = full_output;
            let primitives = ctx.tessellate(shapes, 1.0);
            // Clear first (like the canvas path): egui only emits a
            // Clear primitive for layers explicitly cleared, and
            // without this an empty frame would read back the
            // previous frame's pixels (stale markers on a surface
            // that stays visible in exclusive mode).
            painter.clear([job.width, job.height], [0.0, 0.0, 0.0, 0.0]);
            painter.paint_and_update_textures(
                [job.width, job.height],
                1.0,
                &primitives,
                &mut textures_delta,
            );
            let needed = job.width as usize * job.height as usize * 4;
            if pixels.len() < needed {
                pixels.resize(needed, 0);
            }
            unsafe {
                gl.read_pixels(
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

fn draw_markers(
    ctx: &egui::Context,
    frame: &hunger_overlay_native::markers::MarkerFrame,
    hover: Option<usize>,
    font_scale: f32,
    image_cache: &mut HashMap<u64, egui::TextureHandle>,
) {
    if frame.width <= 0 || frame.height <= 0 {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::background());
    draw_markers_on(&painter, ctx, frame, hover, font_scale, image_cache);
}

/// Quest marker under the global cursor, in frame coordinates:
/// screen cursor minus the marker layer's origin, scaled from
/// job pixels to frame pixels (1:1 in the usual case).
fn hovered_marker(
    frame: &hunger_overlay_native::markers::MarkerFrame,
    dest: (i32, i32),
    job_size: (u32, u32),
) -> Option<usize> {
    if job_size.0 == 0 || job_size.1 == 0 || frame.width <= 0 || frame.height <= 0 {
        return None;
    }
    let (cx, cy) = platform::cursor_screen_pos()?;
    let fx = (cx - dest.0) as f32 * frame.width as f32 / job_size.0 as f32;
    let fy = (cy - dest.1) as f32 * frame.height as f32 / job_size.1 as f32;
    hunger_overlay_native::markers::hovered_quest(frame, fx, fy)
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

/// Marker text size in (physical) points: the panel's base size
/// scaled by the user's font scale and boosted for tall displays
/// (at 4K the panel's relative size would render badge text at
/// half size, since markers are drawn in physical pixels).
fn marker_font(painter: &egui::Painter, display_h: f32, font_scale: f32) -> FontId {
    let boost = (display_h / 1080.0).clamp(1.0, 2.0);
    let _ = painter;
    // Base 13 (not the panel's old 15): egui's line height at a
    // given nominal size runs taller than ImGui's text height,
    // which made badge chips visibly larger than the original.
    FontId::new(
        13.0 * boost * font_scale.clamp(0.75, 1.75),
        FontFamily::Proportional,
    )
}

fn marker_text_size(painter: &egui::Painter, text: &str, font: &FontId) -> Vec2 {
    painter
        .layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE)
        .size()
}

fn c32a(color: [f32; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    )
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

/// Total width of a price string drawn by `draw_price_digits`.
fn price_digits_width(painter: &egui::Painter, font: &FontId, price: &str) -> f32 {
    let parts = hunger_overlay_native::markers::parse_price_parts(price);
    if parts.is_empty() {
        return 0.0;
    }
    let tokens_w: f32 = parts
        .iter()
        .map(|(amount, coin)| marker_text_size(painter, &format!("{amount}{coin}"), font).x)
        .sum();
    tokens_w + 3.0 * (parts.len() - 1) as f32
}

/// Draw a compact price (`"3g 23s 7c"`) as coin-coloured digit tokens
/// with a dark shadow (readable over any cell art), starting at `x`.
/// Returns the x just past the last token.
#[allow(clippy::too_many_arguments)]
/// A customised Price-kind colour (Marker Editor) tints all
/// price digits monochrome; the default colour keeps the
/// per-coin colours (g/s/c).
fn price_color_override(
    style: &hunger_overlay_native::markers::BadgeStyle,
) -> Option<[f32; 4]> {
    use hunger_overlay_native::markers::BadgeKind;
    let c = style.colors[BadgeKind::Price.idx()];
    let d = BadgeKind::Price.color();
    if c == [d[0], d[1], d[2]] {
        None
    } else {
        Some([c[0], c[1], c[2], 1.0])
    }
}

fn draw_price_digits(
    painter: &egui::Painter,
    font: &FontId,
    mut x: f32,
    y: f32,
    price: &str,
    opacity: f32,
    color_override: Option<[f32; 4]>,
) -> f32 {
    for (amount, coin) in hunger_overlay_native::markers::parse_price_parts(price) {
        let token = format!("{amount}{coin}");
        painter.text(
            Pos2::new(x + 1.0, y + 1.0),
            Align2::LEFT_TOP,
            &token,
            font.clone(),
            c32a([0.0, 0.0, 0.0, 0.7 * opacity]),
        );
        painter.text(
            Pos2::new(x, y),
            Align2::LEFT_TOP,
            &token,
            font.clone(),
            c32a(with_alpha(color_override.unwrap_or_else(|| coin_color(coin)), opacity)),
        );
        x += marker_text_size(painter, &token, font).x + 3.0;
    }
    x
}

fn draw_markers_on(
    painter: &egui::Painter,
    ctx: &egui::Context,
    frame: &hunger_overlay_native::markers::MarkerFrame,
    hover: Option<usize>,
    font_scale: f32,
    image_cache: &mut HashMap<u64, egui::TextureHandle>,
) {
    // Display size in points == physical pixels (pixels_per_point 1).
    let display_size = Vec2::new(frame.width as f32, frame.height as f32);
    if display_size.x <= 0.0 || display_size.y <= 0.0 {
        return;
    }
    let sx = display_size.x / frame.width as f32;
    let sy = display_size.y / frame.height as f32;
    let mo = effective_marker_opacity(frame);
    let style = &frame.badge_style;
    let base_font = marker_font(painter, display_size.y, font_scale);
    let font = FontId::new(
        base_font.size * style.text_scale.clamp(0.6, 2.0),
        base_font.family.clone(),
    );
    // Prices scale independently of badge text.
    let price_font = FontId::new(
        base_font.size * style.price_scale.clamp(0.6, 2.0),
        base_font.family.clone(),
    );
    let price_text_h = marker_text_size(painter, "Ag", &price_font).y;
    let price_override = price_color_override(style);

    // Slim badge chip only as wide as the quest text, anchored
    // within the cell per the style (default bottom-left). The
    // price is drawn as coloured digits anchored per the style
    // (default top-centre) on a translucent dark backdrop pill
    // (bare digits were hard to read over bright item art).
    let text_h = marker_text_size(painter, "Ag", &font).y;
    for badge in &frame.badges {
        let x = badge.frame_x as f32 * sx;
        let y = badge.frame_y as f32 * sy;
        let cell_w = badge.frame_w as f32 * sx;
        let cell_h = badge.frame_h as f32 * sy;
        let chip_h = (text_h + 4.0).min((cell_h * 0.4).max(10.0));
        if badge.kind != hunger_overlay_native::markers::BadgeKind::Price {
            let label = style.label(badge.kind, badge.left);
            let chip_w = marker_text_size(painter, &label, &font).x + 8.0 * style.text_scale.clamp(0.6, 2.0);
            let chip_x = match style.anchor {
                hunger_overlay_native::markers::BadgeAnchor::BottomLeft
                | hunger_overlay_native::markers::BadgeAnchor::TopLeft => x,
                hunger_overlay_native::markers::BadgeAnchor::BottomRight
                | hunger_overlay_native::markers::BadgeAnchor::TopRight => x + cell_w - chip_w,
                hunger_overlay_native::markers::BadgeAnchor::TopCenter => x + (cell_w - chip_w) / 2.0,
            };
            let chip_y = match style.anchor {
                hunger_overlay_native::markers::BadgeAnchor::BottomLeft
                | hunger_overlay_native::markers::BadgeAnchor::BottomRight => {
                    y + cell_h - chip_h
                }
                hunger_overlay_native::markers::BadgeAnchor::TopLeft
                | hunger_overlay_native::markers::BadgeAnchor::TopRight
                | hunger_overlay_native::markers::BadgeAnchor::TopCenter => y,
            };
            // Fine offset (Marker Editor drag), clamped in-cell.
            let chip_x =
                (chip_x + style.badge_offset[0] * cell_w).clamp(x, (x + cell_w - chip_w).max(x));
            let chip_y =
                (chip_y + style.badge_offset[1] * cell_h).clamp(y, (y + cell_h - chip_h).max(y));
            if style.backdrop {
                painter.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(chip_x - 1.0, chip_y - 1.0),
                        Vec2::new(chip_w + 2.0, chip_h + 2.0),
                    ),
                    CornerRadius::same(3),
                    c32a([0.08, 0.08, 0.08, 0.9 * mo]),
                );
            }
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(chip_x, chip_y), Vec2::new(chip_w, chip_h)),
                CornerRadius::same(2),
                c32a(with_alpha(style.color_for(badge.kind), mo)),
            );
            if style.shadow {
                painter.text(
                    Pos2::new(chip_x + 5.0, chip_y + 3.0),
                    Align2::LEFT_TOP,
                    &label,
                    font.clone(),
                    c32a([0.0, 0.0, 0.0, 0.55 * mo]),
                );
            }
            painter.text(
                Pos2::new(chip_x + 4.0, chip_y + 2.0),
                Align2::LEFT_TOP,
                &label,
                font.clone(),
                c32a([1.0, 1.0, 1.0, mo]),
            );
        }
        if let Some(price) = &badge.price {
            let w = price_digits_width(painter, &price_font, price);
            if w > 0.0 {
                let pill_w = w + 10.0;
                let pill_h = price_text_h + 4.0;
                let (pill_x, pill_y) = match style.price_anchor {
                    hunger_overlay_native::markers::PriceAnchor::TopCenter => {
                        (x + (cell_w - pill_w) / 2.0, y + 1.0)
                    }
                    hunger_overlay_native::markers::PriceAnchor::TopLeft => (x + 1.0, y + 1.0),
                    hunger_overlay_native::markers::PriceAnchor::TopRight => {
                        (x + cell_w - pill_w - 1.0, y + 1.0)
                    }
                    hunger_overlay_native::markers::PriceAnchor::BottomCenter => {
                        (x + (cell_w - pill_w) / 2.0, y + cell_h - pill_h - 1.0)
                    }
                    hunger_overlay_native::markers::PriceAnchor::BottomLeft => {
                        (x + 1.0, y + cell_h - pill_h - 1.0)
                    }
                    hunger_overlay_native::markers::PriceAnchor::BottomRight => {
                        (x + cell_w - pill_w - 1.0, y + cell_h - pill_h - 1.0)
                    }
                };
                let (pill_x, pill_y) = (
                    (pill_x + style.price_offset[0] * cell_w)
                        .clamp(x, (x + cell_w - pill_w).max(x)),
                    (pill_y + style.price_offset[1] * cell_h)
                        .clamp(y, (y + cell_h - pill_h).max(y)),
                );
                if style.price_backdrop {
                    painter.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(pill_x, pill_y),
                            Vec2::new(pill_w, pill_h),
                        ),
                        CornerRadius::same(5),
                        c32a([0.02, 0.02, 0.03, 0.55 * mo]),
                    );
                }
                draw_price_digits(
                    painter,
                    &price_font,
                    pill_x + 5.0,
                    pill_y + 2.0,
                    price,
                    mo,
                    price_override,
                );
            }
        }
    }

    for quest in &frame.quests {
        let center = Pos2::new(quest.frame_x as f32 * sx, quest.frame_y as f32 * sy);
        // Compact markers with no text labels; the legend maps numbers to
        // quests. With item icons on, a resolved item icon replaces
        // the marker itself (centred chip); unresolved markers draw
        // as usual. Returns true when the icon was drawn.
        let radius = (display_size.y * 0.009).max(7.0);
        let mut draw_image = |painter: &egui::Painter| -> bool {
            if !frame.show_marker_images {
                return false;
            }
            let img_mo = if quest.dimmed { mo * 0.45 } else { mo };
            let Some((rgba, iw, ih)) = &quest.image_rgba else {
                return false;
            };
            if *iw == 0 || *ih == 0 {
                return false;
            }
            let side = (radius * 3.0).clamp(20.0, 36.0);
            let scale = side / (*iw).max(*ih) as f32;
            let (w, h) = (*iw as f32 * scale, *ih as f32 * scale);
            let min = Pos2::new(center.x - w / 2.0, center.y - h / 2.0);
            let max = Pos2::new(min.x + w, min.y + h);
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(min.x - 2.0, min.y - 2.0),
                    Pos2::new(max.x + 2.0, max.y + 2.0),
                ),
                CornerRadius::same(4),
                c32a([0.08, 0.08, 0.08, 0.85 * img_mo]),
            );
            let hash = marker_image_hash(rgba, *iw, *ih);
            let handle = image_cache.entry(hash).or_insert_with(|| {
                let pixels: Vec<Color32> = rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|px| Color32::from_rgba_unmultiplied(px[0], px[1], px[2], px[3]))
                    .collect();
                ctx.load_texture(
                    format!("marker-img-{hash:x}"),
                    egui::ColorImage::new([*iw as usize, *ih as usize], pixels),
                    egui::TextureOptions::LINEAR,
                )
            });
            painter.image(
                handle.id(),
                Rect::from_min_max(min, max),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                c32a([1.0, 1.0, 1.0, img_mo]),
            );
            true
        };
        if draw_image(painter) {
            continue;
        }
        if quest.number == 0 {
            // Map Pin spot (item/container): small outlined dot in
            // this pin's own colour (see quest_markers::pin_color).
            painter.circle_filled(
                center,
                radius * 0.7 + 1.5,
                c32a([0.08, 0.08, 0.08, 0.9 * mo]),
            );
            painter.circle_filled(
                center,
                radius * 0.7,
                c32a(with_alpha(
                    hunger_overlay_native::quest_markers::pin_color(quest.pin_idx),
                    mo,
                )),
            );
            painter.circle_filled(
                center,
                radius * 0.28,
                c32a(with_alpha([0.12, 0.09, 0.02, 1.0], mo)),
            );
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
        painter.circle_filled(
            center,
            radius + 2.0,
            c32a([0.08, 0.08, 0.08, 0.92 * alpha_mo]),
        );
        painter.circle_filled(center, radius, c32a(with_alpha(color, alpha_mo)));
        let number = quest.number.to_string();
        painter.text(
            Pos2::new(center.x + 1.0, center.y + 1.0),
            Align2::CENTER_CENTER,
            &number,
            font.clone(),
            c32a([0.0, 0.0, 0.0, 0.85 * mo]),
        );
        painter.text(
            center,
            Align2::CENTER_CENTER,
            &number,
            font.clone(),
            c32a([1.0, 1.0, 1.0, mo]),
        );
    }

    // Hover tooltip for the in-game map marker under the cursor
    // (index computed presenter-side; see hovered_marker).
    if let Some(quest) = hover.and_then(|i| frame.quests.get(i)) {
        draw_marker_tooltip(painter, &font, frame, quest, display_size, mo);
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
            quest_h = draw_quest_legend(painter, &font, frame, display_size, quest_corner, 0.0);
        }
        if !frame.badges.is_empty() {
            let offset = if same && !top && quest_h > 0.0 {
                quest_h + 8.0
            } else {
                0.0
            };
            badge_h = draw_badge_legend(painter, &font, frame, display_size, badge_corner, offset);
        }
        if !frame.quests.is_empty() && (!same || top) {
            let offset = if same && badge_h > 0.0 {
                badge_h + 8.0
            } else {
                0.0
            };
            draw_quest_legend(painter, &font, frame, display_size, quest_corner, offset);
        }
    }
}

/// Hover tooltip for one in-game map marker: a white ring on
/// the marker plus a legend-styled box above it (below when
/// there is no room above) naming the quest/pin, mirroring the
/// quest legend's line format.
fn draw_marker_tooltip(
    painter: &egui::Painter,
    font: &FontId,
    frame: &hunger_overlay_native::markers::MarkerFrame,
    quest: &hunger_overlay_native::markers::QuestMarker,
    display_size: Vec2,
    mo: f32,
) {
    let palette = hunger_overlay_native::quest_markers::PALETTE;
    let (color, title): ([f32; 4], String) = if quest.number > 0 {
        let color = if quest.dimmed {
            [0.55, 0.55, 0.58, 1.0]
        } else {
            palette[(quest.number.max(1) as usize - 1) % palette.len()]
        };
        let suffix = if quest.dimmed { " (next stage)" } else { "" };
        (color, format!("{}. {}{}", quest.number, quest.label, suffix))
    } else {
        (
            hunger_overlay_native::quest_markers::pin_color(quest.pin_idx),
            quest.label.clone(),
        )
    };
    let sub: Option<String> = if quest.count > 1 {
        Some(format!("{} spots", quest.count))
    } else {
        None
    };

    let center = Pos2::new(
        quest.frame_x as f32 * (display_size.x / frame.width.max(1) as f32),
        quest.frame_y as f32 * (display_size.y / frame.height.max(1) as f32),
    );
    let radius = (display_size.y * 0.009).max(7.0);
    painter.circle_stroke(
        center,
        radius + 4.0,
        egui::Stroke::new(2.0, c32a([1.0, 1.0, 1.0, 0.9 * mo])),
    );

    let ls = frame.badge_style.legend_scale.clamp(0.7, 1.8);
    let lfont = FontId::new(font.size * ls, font.family.clone());
    let pad = 8.0 * ls;
    let line_h = marker_text_size(painter, "Ag", &lfont).y;
    let dot_w = 18.0 * ls;
    let text_w = marker_text_size(painter, &title, &lfont)
        .x
        .max(sub.as_deref().map_or(0.0, |s| marker_text_size(painter, s, &lfont).x));
    let width = pad * 2.0 + dot_w + text_w;
    let height =
        pad * 2.0 + line_h * if sub.is_some() { 2.0 } else { 1.0 } + if sub.is_some() { 2.0 } else { 0.0 };
    let x0 = (center.x - width / 2.0).clamp(4.0, (display_size.x - width - 4.0).max(4.0));
    let above = center.y - radius - 10.0 - height;
    let y0 = if above >= 4.0 {
        above
    } else {
        (center.y + radius + 12.0).min((display_size.y - height - 4.0).max(4.0))
    };

    painter.rect_filled(
        Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(width, height)),
        CornerRadius::same(6),
        c32a([0.04, 0.04, 0.05, frame.badge_style.legend_alpha.clamp(0.0, 1.0) * mo]),
    );
    painter.rect_stroke(
        Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(width, height)),
        CornerRadius::same(6),
        egui::Stroke::new(1.0, c32a([1.0, 1.0, 1.0, 0.25 * mo])),
        egui::StrokeKind::Inside,
    );
    let dot = Pos2::new(x0 + pad + 5.0 * ls, y0 + pad + line_h / 2.0);
    painter.circle_filled(dot, 6.5 * ls, c32a([0.08, 0.08, 0.08, 0.9 * mo]));
    painter.circle_filled(dot, 5.0 * ls, c32a(with_alpha(color, mo)));
    painter.text(
        Pos2::new(x0 + pad + dot_w, y0 + pad - 1.0),
        Align2::LEFT_TOP,
        &title,
        lfont.clone(),
        c32a([1.0, 1.0, 1.0, mo]),
    );
    if let Some(sub) = &sub {
        painter.text(
            Pos2::new(x0 + pad + dot_w, y0 + pad + line_h + 1.0),
            Align2::LEFT_TOP,
            sub,
            lfont,
            c32a([0.72, 0.72, 0.74, mo]),
        );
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
    display_size: Vec2,
    width: f32,
    height: f32,
    stack_offset: f32,
) -> Pos2 {
    let margin = 16.0;
    let x = match corner {
        LegendCorner::TopLeft | LegendCorner::BottomLeft => margin,
        LegendCorner::TopRight | LegendCorner::BottomRight => display_size.x - width - margin,
    };
    let y = match corner {
        LegendCorner::TopLeft | LegendCorner::TopRight => margin + stack_offset,
        LegendCorner::BottomLeft | LegendCorner::BottomRight => {
            display_size.y - height - margin - stack_offset
        }
    };
    Pos2::new(x, y)
}

/// Legend explaining the item badge colours/text, docked at `corner`
/// (pushed `stack_offset` px from it when stacked). Returns its height.
fn draw_badge_legend(
    painter: &egui::Painter,
    font: &FontId,
    frame: &hunger_overlay_native::markers::MarkerFrame,
    display_size: Vec2,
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
            let style = &frame.badge_style;
            let text = match kind {
                BadgeKind::Pinned => {
                    format!("{} — pinned quest, n left to carry", style.label(kind, 3))
                }
                BadgeKind::Story => {
                    format!("{} — story quest, n left to carry", style.label(kind, 3))
                }
                BadgeKind::Repeat => {
                    format!("{} — repeatable quest, n left to carry", style.label(kind, 3))
                }
                BadgeKind::Done => format!("{} — you carry enough", style.label(kind, 0)),
                BadgeKind::Price => "3c — base sell price (c/s/g)".to_string(),
            };
            lines.push((kind, text));
        }
    }
    let ls = frame.badge_style.legend_scale.clamp(0.7, 1.8);
    let lfont = FontId::new(font.size * ls, font.family.clone());
    let (pad, line_h, title_h) = (12.0 * ls, 21.0 * ls, 22.0 * ls);
    let text_w = lines
        .iter()
        .map(|(_, text)| marker_text_size(painter, text, &lfont).x)
        .fold(0.0f32, f32::max);
    let width = pad * 2.0 + 36.0 * ls + text_w;
    let height = pad * 2.0 + title_h + lines.len() as f32 * line_h;
    let o = legend_origin(corner, display_size, width, height, stack_offset);
    let (x0, y0) = (o.x, o.y);
    painter.rect_filled(
        Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(width, height)),
        CornerRadius::same(6),
        c32a([0.04, 0.04, 0.05, frame.badge_style.legend_alpha.clamp(0.0, 1.0) * mo]),
    );
    painter.text(
        Pos2::new(x0 + pad, y0 + pad * 0.7),
        Align2::LEFT_TOP,
        "Item badges",
        lfont.clone(),
        c32a([0.96, 0.79, 0.4, mo]),
    );
    for (i, (kind, text)) in lines.iter().enumerate() {
        let y = y0 + pad + title_h + i as f32 * line_h;
        let swatch = Pos2::new(x0 + pad, y + 1.0);
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(swatch.x - 1.0, swatch.y - 1.0),
                Pos2::new(swatch.x + 27.0 * ls, swatch.y + line_h - 4.0),
            ),
            CornerRadius::same(3),
            c32a([0.08, 0.08, 0.08, 0.9 * mo]),
        );
        if *kind == BadgeKind::Price {
            // Price swatch mirrors the in-cell rendering: dark chip with
            // coin-coloured digits (no coloured background).
            painter.rect_filled(
                Rect::from_min_max(swatch, Pos2::new(swatch.x + 25.0 * ls, swatch.y + line_h - 5.0)),
                CornerRadius::same(3),
                c32a([0.05, 0.05, 0.06, 0.9 * mo]),
            );
            draw_price_digits(
                painter,
                &lfont,
                swatch.x + 3.0,
                swatch.y,
                "9c",
                mo,
                price_color_override(&frame.badge_style),
            );
        } else {
            painter.rect_filled(
                Rect::from_min_max(swatch, Pos2::new(swatch.x + 25.0 * ls, swatch.y + line_h - 5.0)),
                CornerRadius::same(3),
                c32a(with_alpha(frame.badge_style.color_for(*kind), mo)),
            );
            let sample = frame.badge_style.label(*kind, 3);
            painter.text(
                Pos2::new(swatch.x + 3.0, swatch.y + 1.0),
                Align2::LEFT_TOP,
                &sample,
                lfont.clone(),
                c32a([0.0, 0.0, 0.0, 0.55 * mo]),
            );
            painter.text(
                Pos2::new(swatch.x + 2.0, swatch.y),
                Align2::LEFT_TOP,
                &sample,
                lfont.clone(),
                c32a([1.0, 1.0, 1.0, mo]),
            );
        }
        painter.text(
            Pos2::new(x0 + pad + 40.0 * ls, y + 2.0),
            Align2::LEFT_TOP,
            text,
            lfont.clone(),
            c32a([1.0, 1.0, 1.0, mo]),
        );
    }
    height
}

/// Legend mapping marker colours/numbers to quests and pins, docked
/// at `corner` (pushed `stack_offset` px from it when stacked).
/// Returns its height.
fn draw_quest_legend(
    painter: &egui::Painter,
    font: &FontId,
    frame: &hunger_overlay_native::markers::MarkerFrame,
    display_size: Vec2,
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
        if !seen_pins.insert((q.label.clone(), q.pin_idx)) {
            continue;
        }
        let text = if q.count > 1 {
            format!("{} · {}", q.label, q.count)
        } else {
            q.label.clone()
        };
        lines.push((
            hunger_overlay_native::quest_markers::pin_color(q.pin_idx),
            text,
        ));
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

    let ls = frame.badge_style.legend_scale.clamp(0.7, 1.8);
    let lfont = FontId::new(font.size * ls, font.family.clone());
    let (pad, line_h, title_h) = (10.0 * ls, 18.0 * ls, 20.0 * ls);
    let text_w = lines
        .iter()
        .map(|(_, text)| marker_text_size(painter, text, &lfont).x)
        .fold(0.0f32, f32::max);
    let width = pad * 2.0 + 22.0 * ls + text_w;
    let height = pad * 2.0 + title_h + lines.len() as f32 * line_h;
    let o = legend_origin(corner, display_size, width, height, stack_offset);
    let (x0, y0) = (o.x, o.y);
    let mo = effective_marker_opacity(frame);
    painter.rect_filled(
        Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(width, height)),
        CornerRadius::same(6),
        c32a([0.04, 0.04, 0.05, frame.badge_style.legend_alpha.clamp(0.0, 1.0) * mo]),
    );
    painter.text(
        Pos2::new(x0 + pad, y0 + pad * 0.6),
        Align2::LEFT_TOP,
        "Markers",
        lfont.clone(),
        c32a([0.96, 0.79, 0.4, mo]),
    );
    for (i, (color, text)) in lines.iter().enumerate() {
        let y = y0 + pad + title_h + i as f32 * line_h;
        let dot = Pos2::new(x0 + pad + 6.0 * ls, y + line_h / 2.0);
        painter.circle_filled(dot, 6.5 * ls, c32a([0.08, 0.08, 0.08, 0.9 * mo]));
        painter.circle_filled(dot, 5.0 * ls, c32a(with_alpha(*color, mo)));
        painter.text(
            Pos2::new(x0 + pad + 18.0 * ls, y + 2.0),
            Align2::LEFT_TOP,
            text,
            lfont.clone(),
            c32a([1.0, 1.0, 1.0, mo]),
        );
    }
    height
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

/// Move/size a window to a physical-pixel rect (the canvas, whose
/// rect spans monitors that may sit at negative coordinates and
/// different scales — a single logical conversion cannot express
/// it, and the framebuffer is device pixels either way).
fn apply_physical_rect(window: &Window, rect: hunger_overlay_native::window_bounds::Rect) {
    window.set_outer_position(PhysicalPosition::new(rect.x, rect.y));
    let _ = window.request_inner_size(PhysicalSize::new(
        rect.width.max(1) as u32,
        rect.height.max(1) as u32,
    ));
}

fn physical_monitor_rect(monitor: &MonitorHandle) -> hunger_overlay_native::window_bounds::Rect {
    let position = monitor.position();
    let size = monitor.size();
    hunger_overlay_native::window_bounds::Rect {
        x: position.x,
        y: position.y,
        width: size.width as i32,
        height: size.height as i32,
    }
}

/// Physical rect covering every connected monitor (the virtual
/// desktop bounding box), inset by 1px. The transparent canvas
/// spans this so the shell panel inside it can be dragged onto
/// any display; with one monitor it is that monitor's rect, as
/// before. Mixed-DPI setups share the canvas window's single DPI
/// (DWM bitmap-scales the mismatched region), the usual spanning
/// window trade-off.
fn virtual_desktop_rect(window: &Window) -> hunger_overlay_native::window_bounds::Rect {
    use hunger_overlay_native::window_bounds::{inset_by_one, union_of};
    let rects: Vec<_> = window
        .available_monitors()
        .map(|monitor| physical_monitor_rect(&monitor))
        .collect();
    union_of(&rects).map(inset_by_one).unwrap_or_else(|| {
        inset_by_one(
            window
                .primary_monitor()
                .map(|monitor| physical_monitor_rect(&monitor))
                .unwrap_or(hunger_overlay_native::window_bounds::Rect {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                }),
        )
    })
}

/// The game monitor's rect in canvas points (canvas physical
/// origin/size → egui points via the canvas window's scale), for
/// keeping the loose quick-map picture over the game while the
/// shell rests on another display.
fn game_rect_local(
    window: &Window,
    canvas_physical: hunger_overlay_native::window_bounds::Rect,
    game_title: &str,
) -> Option<Rect> {
    let game = game_monitor_rects(window, game_title).0;
    let scale = window.scale_factor().max(0.01) as f32;
    Some(Rect::from_min_size(
        Pos2::new(
            (game.x - canvas_physical.x) as f32 / scale,
            (game.y - canvas_physical.y) as f32 / scale,
        ),
        Vec2::new(game.width as f32 / scale, game.height as f32 / scale),
    ))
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
    let (window, surface, config) = build_gl_window(
        &event_loop,
        platform::OVERLAY_WINDOW_TITLES[0],
        false,
        (360.0, 520.0),
    );
    // One GL context shared by every overlay window's surface (and
    // the single egui painter): made current on whichever surface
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
    // glow/egui-glow would otherwise panic on a null
    // GL_SHADING_LANGUAGE_VERSION string ("Get parameter string 0x8B8C
    // failed"). This exits with a message explaining the VM options.
    let gl_version = hunger_overlay_native::gl_context::require_supported_version(|name| {
        context.display().get_proc_address(name).cast()
    });
    eprintln!("OpenGL context (HUNGER Overlay): {gl_version}");
    // The panel is a fullscreen canvas: floating windows live
    // inside it (see App::draw_canvas). The OS window starts on
    // the primary monitor (sized for the GL surface) and is then
    // stretched over the whole virtual desktop by the caller, so
    // the panel can be dragged onto a secondary display. The
    // legacy saved panel bounds seed nothing here.
    let (_areas, primary) = monitor_areas(&window);
    let _ = saved_bounds;
    apply_logical_rect(&window, primary);
    window.set_resizable(false);
    (event_loop, window, surface, context, config)
}

/// `(physical, logical)` rect of the monitor the named game
/// window sits on (by its centre), falling back to the primary
/// monitor, both inset by 1px (a borderless topmost window exactly
/// covering the monitor reads as exclusive fullscreen to the
/// game/DWM; 2px smaller avoids exact-cover detection at no
/// visual cost). The marker layer follows the game with the
/// logical rect; the canvas no longer follows it (it spans every
/// monitor — see `virtual_desktop_rect`).
fn game_monitor_rects(
    window: &Window,
    game_title: &str,
) -> (
    hunger_overlay_native::window_bounds::Rect,
    hunger_overlay_native::window_bounds::Rect,
) {
    use hunger_overlay_native::window_bounds::inset_by_one;
    let both = |monitor: &MonitorHandle| {
        (
            inset_by_one(physical_monitor_rect(monitor)),
            inset_by_one(logical_monitor_rect(monitor)),
        )
    };
    if let Some((gx, gy, gw, gh)) = platform::find_window_rect(game_title) {
        let (cx, cy) = (gx + gw / 2, gy + gh / 2);
        for monitor in window.available_monitors() {
            let p = monitor.position();
            let s = monitor.size();
            if cx >= p.x && cx < p.x + s.width as i32 && cy >= p.y && cy < p.y + s.height as i32 {
                return both(&monitor);
            }
        }
    }
    window
        .primary_monitor()
        .map(|monitor| both(&monitor))
        .unwrap_or_else(|| {
            let fallback = hunger_overlay_native::window_bounds::Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            };
            (inset_by_one(fallback), inset_by_one(fallback))
        })
}

/// Logical rect of the game's monitor (see `game_monitor_rects`).
fn game_monitor_rect(
    window: &Window,
    game_title: &str,
) -> hunger_overlay_native::window_bounds::Rect {
    game_monitor_rects(window, game_title).1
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

#[cfg(test)]
mod tests {
    use super::*;
    use hunger_overlay_native::markers::{MarkerFrame, QuestMarker};

    #[test]
    fn marker_hover_tooltip_draws() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let frame = MarkerFrame {
            width: 800,
            height: 600,
            quests: vec![
                QuestMarker {
                    number: 2,
                    frame_x: 400,
                    frame_y: 300,
                    label: "Tissue and Blood".into(),
                    count: 3,
                    ..Default::default()
                },
                QuestMarker {
                    number: 0,
                    frame_x: 60,
                    frame_y: 40,
                    label: "Silver Dish".into(),
                    count: 1,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        // Hovered (tooltip drawn for marker 0) and unhovered
        // passes both produce shapes without panicking; a
        // hover index past the end is ignored.
        for hover in [Some(0), Some(1), Some(99), None] {
            let mut cache: HashMap<u64, egui::TextureHandle> = HashMap::new();
            let mut out = ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(800.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ctx| draw_markers(ctx, &frame, hover, 1.0, &mut cache),
            );
            assert!(!out.shapes.is_empty(), "hover={hover:?}");
            out.textures_delta.clear();
        }
    }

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
            egui_wants_repaint: false,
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
            |s: &mut RedrawState| s.egui_wants_repaint = true,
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
        assert_eq!(should_redraw(s, never), (Duration::from_millis(100), false));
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
