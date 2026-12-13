use hunger_overlay_native::{
    app::App,
    platform::{self, HotkeyEvent, PlatformEvent},
};

use std::{
    num::NonZeroU32,
    time::{Duration, Instant},
};

use glow::HasContext;
use glutin::{
    config::{ConfigTemplateBuilder, GlConfig},
    context::{ContextAttributesBuilder, NotCurrentGlContext, PossiblyCurrentContext},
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
    window::{Window, WindowAttributes, WindowLevel},
};

fn main() {
    let initial_app = App::load();
    let initial_bounds = initial_app.saved_bounds();
    let initial_opacity = initial_app.opacity();
    let initial_font_scale = initial_app.font_scale();
    let (event_loop, window, surface, gl_context) = create_window(initial_bounds, initial_opacity);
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
    let initial_opacity = app.opacity();
    window.set_transparent(true);
    let _ = initial_opacity;
    if app.click_through_enabled() {
        if let Err(error) = platform::set_click_through(&window, true) {
            eprintln!("Couldn't enable click-through: {error}");
        }
    }
    let mut visible = true;
    let mut window_opacity = app.opacity();
    let mut last_frame = Instant::now();
    let mut last_game_window_check = Instant::now() - Duration::from_secs(3);

    #[allow(deprecated)]
    event_loop
        .run(move |event, target| match event {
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
                window_opacity = app.opacity();
                imgui.io_mut().font_global_scale =
                    (1.0 / platform.hidpi_factor()) as f32 * font_scale;
                if platform.prepare_frame(imgui.io_mut(), &window).is_ok() && visible {
                    window.request_redraw();
                }
            }
            Event::WindowEvent {
                event: WindowEvent::RedrawRequested,
                ..
            } => {
                let [width, height] = imgui.io().display_size;
                unsafe {
                    renderer.gl_context().viewport(
                        0,
                        0,
                        width.max(1.0) as i32,
                        height.max(1.0) as i32,
                    );
                    renderer
                        .gl_context()
                        .clear_color(0.0, 0.0, 0.0, window_opacity);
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
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => target.exit(),
            Event::WindowEvent {
                event: WindowEvent::Moved(pos),
                ..
            } => {
                let size = window.inner_size();
                app.save_bounds(hunger_overlay_native::window_bounds::Rect {
                    x: pos.x,
                    y: pos.y,
                    width: (size.width as i32).clamp(300, 1600),
                    height: (size.height as i32).clamp(360, 1000),
                });
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(size),
                ..
            } => {
                if let (Some(width), Some(height)) =
                    (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                {
                    surface.resize(&gl_context, width, height);
                    let pos = window
                        .outer_position()
                        .unwrap_or(PhysicalPosition::new(0, 0));
                    app.save_bounds(hunger_overlay_native::window_bounds::Rect {
                        x: pos.x,
                        y: pos.y,
                        width: size.width as i32,
                        height: size.height as i32,
                    });
                }
                platform.handle_event(imgui.io_mut(), &window, &event);
            }
            event => platform.handle_event(imgui.io_mut(), &window, &event),
        })
        .expect("winit event loop failed");
}

fn create_window(
    saved_bounds: Option<hunger_overlay_native::window_bounds::Rect>,
    _initial_opacity: f32,
) -> (
    EventLoop<PlatformEvent>,
    Window,
    Surface<WindowSurface>,
    PossiblyCurrentContext,
) {
    let event_loop = EventLoop::<PlatformEvent>::with_user_event()
        .build()
        .expect("failed to create event loop");
    let (initial_width, initial_height) = saved_bounds
        .map(|b| (b.width as f64, b.height as f64))
        .unwrap_or((360.0, 520.0));
    let initial_width = initial_width.clamp(360.0, 1600.0);
    let initial_height = initial_height.clamp(520.0, 1000.0);
    let attributes = WindowAttributes::default()
        .with_title("HUNGER Overlay")
        .with_inner_size(LogicalSize::new(initial_width, initial_height))
        .with_min_inner_size(LogicalSize::new(300.0, 360.0))
        .with_max_inner_size(LogicalSize::new(1600.0, 1000.0))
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
    if let Some(bounds) = saved_bounds {
        window.set_outer_position(PhysicalPosition::new(bounds.x, bounds.y));
    } else if let Some(monitor) = window.current_monitor() {
        let origin = monitor.position();
        let size = monitor.size();
        window.set_outer_position(PhysicalPosition::new(
            origin.x + size.width as i32 - 380,
            origin.y + 80,
        ));
    }

    let raw_window = window
        .window_handle()
        .expect("failed to get native window handle")
        .as_raw();
    let context_attributes = ContextAttributesBuilder::new().build(Some(raw_window));
    let not_current = unsafe {
        config
            .display()
            .create_context(&config, &context_attributes)
            .expect("failed to create OpenGL context")
    };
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

    (event_loop, window, surface, context)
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
        style.colors[StyleColor::WindowBg as usize] = [0.055, 0.06, 0.065, 0.94];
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
