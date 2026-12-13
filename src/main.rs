mod app;
mod catalog;
mod data_dir;
mod db;
mod focus;
mod game_saves;
mod image_path;
mod journal;
mod keep;
mod map_capture;
mod progress;
mod quest_markers;
mod updater;
mod vision;
mod window_bounds;

use std::{num::NonZeroU32, time::Instant};

use glow::HasContext;
use glutin::{
    config::{ConfigTemplateBuilder, GlConfig},
    context::{ContextAttributesBuilder, NotCurrentGlContext, PossiblyCurrentContext},
    display::{GetGlDisplay, GlDisplay},
    surface::{GlSurface, Surface, SurfaceAttributesBuilder, WindowSurface},
};
use imgui::{Context, FontSource};
use imgui_glow_renderer::AutoRenderer;
use imgui_winit_support::{winit, HiDpiMode, WinitPlatform};
use raw_window_handle::HasWindowHandle;
use winit::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::EventLoop,
    window::{Window, WindowAttributes, WindowLevel},
};

fn main() {
    let (event_loop, window, surface, gl_context) = create_window();
    let (mut platform, mut imgui) = initialize_imgui(&window);
    let gl = unsafe {
        glow::Context::from_loader_function_cstr(|name| {
            gl_context.display().get_proc_address(name).cast()
        })
    };
    let mut renderer =
        AutoRenderer::new(gl, &mut imgui).expect("failed to initialize ImGui renderer");
    let mut app = app::App::default();
    let mut last_frame = Instant::now();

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
            Event::AboutToWait => {
                if platform.prepare_frame(imgui.io_mut(), &window).is_ok() {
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
                    renderer.gl_context().clear_color(0.0, 0.0, 0.0, 0.0);
                    renderer.gl_context().clear(glow::COLOR_BUFFER_BIT);
                }

                let ui = imgui.frame();
                app.draw(ui);
                platform.prepare_render(ui, &window);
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
                event: WindowEvent::Resized(size),
                ..
            } => {
                if let (Some(width), Some(height)) =
                    (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                {
                    surface.resize(&gl_context, width, height);
                }
                platform.handle_event(imgui.io_mut(), &window, &event);
            }
            event => platform.handle_event(imgui.io_mut(), &window, &event),
        })
        .expect("winit event loop failed");
}

fn create_window() -> (
    EventLoop<()>,
    Window,
    Surface<WindowSurface>,
    PossiblyCurrentContext,
) {
    let event_loop = EventLoop::new().expect("failed to create event loop");
    let attributes = WindowAttributes::default()
        .with_title("HUNGER Overlay — Rust")
        .with_inner_size(LogicalSize::new(1000.0, 720.0))
        .with_transparent(true)
        .with_decorations(false)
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
    imgui.io_mut().font_global_scale = (1.0 / platform.hidpi_factor()) as f32;

    (platform, imgui)
}
