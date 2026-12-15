use winit::{event::MouseButton, event_loop::EventLoopProxy, window::Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyEvent {
    ToggleOverlay,
    ToggleClickThrough,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformEvent {
    Hotkey(HotkeyEvent),
}

/// Restrict platform mouse input to ImGui's five supported button indices.
/// Some mice report extra buttons beyond X1/X2; never pass those raw indices to Dear ImGui.
pub fn imgui_mouse_button(button: MouseButton) -> Option<imgui::MouseButton> {
    match button {
        MouseButton::Left => Some(imgui::MouseButton::Left),
        MouseButton::Right => Some(imgui::MouseButton::Right),
        MouseButton::Middle => Some(imgui::MouseButton::Middle),
        MouseButton::Other(3) => Some(imgui::MouseButton::Extra1),
        MouseButton::Other(4) => Some(imgui::MouseButton::Extra2),
        _ => None,
    }
}

/// A `Command` for a console child process (powershell/curl/ffmpeg) that
/// must not flash a console window on screen. Our binary is a GUI-subsystem
/// app, so without `CREATE_NO_WINDOW` every console child allocates its
/// own visible console window for its lifetime.
pub fn hidden_command<S: AsRef<std::ffi::OsStr>>(program: S) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW
        command.creation_flags(0x0800_0000);
    }
    command
}

#[cfg(windows)]
mod native {
    use std::{
        ffi::OsString,
        os::windows::ffi::OsStringExt,
        ptr::null_mut,
        sync::mpsc::{self, SyncSender},
        thread::{self, JoinHandle},
        time::Duration,
    };

    use raw_window_handle::HasWindowHandle;
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, POINT, SIZE},
        Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
            SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
        },
        System::Threading::GetCurrentThreadId,
        UI::{
            Input::KeyboardAndMouse::{
                RegisterHotKey, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_H, VK_L,
            },
            WindowsAndMessaging::{
                EnumWindows, GetMessageW, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
                IsWindowVisible, PeekMessageW, PostThreadMessageW, SetWindowLongPtrW, SetWindowPos,
                UpdateLayeredWindow, GWL_EXSTYLE, HWND_TOPMOST, MSG, PM_NOREMOVE, SWP_FRAMECHANGED,
                SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, ULW_ALPHA, WM_HOTKEY, WM_QUIT,
                WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
            },
        },
    };

    use super::{EventLoopProxy, HotkeyEvent, PlatformEvent, Window};

    const HOTKEY_TOGGLE: i32 = 1;
    const HOTKEY_CLICK_THROUGH: i32 = 2;
    pub struct Hotkeys {
        thread_id: u32,
        thread: Option<JoinHandle<()>>,
    }

    impl Hotkeys {
        pub fn start(proxy: EventLoopProxy<PlatformEvent>) -> Result<Self, String> {
            let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
            let thread = thread::Builder::new()
                .name("hunger-overlay-hotkeys".to_string())
                .spawn(move || hotkey_thread(proxy, ready_tx))
                .map_err(|e| format!("couldn't start global hotkey thread: {e}"))?;
            match ready_rx.recv_timeout(Duration::from_secs(3)) {
                Ok(Ok(thread_id)) => Ok(Self {
                    thread_id,
                    thread: Some(thread),
                }),
                Ok(Err(message)) => {
                    let _ = thread.join();
                    Err(message)
                }
                Err(e) => {
                    let _ = thread.join();
                    Err(format!("global hotkey thread didn't start: {e}"))
                }
            }
        }
    }

    impl Drop for Hotkeys {
        fn drop(&mut self) {
            unsafe {
                // The worker initializes its message queue before reporting its thread id.
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn hotkey_thread(proxy: EventLoopProxy<PlatformEvent>, ready: SyncSender<Result<u32, String>>) {
        let thread_id = unsafe { GetCurrentThreadId() };
        let mut msg = MSG::default();
        unsafe {
            // Force creation of this thread's message queue before handing out its id.
            let _ = PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
        }

        let modifiers = MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT;
        let toggle_ok =
            unsafe { RegisterHotKey(null_mut(), HOTKEY_TOGGLE, modifiers, VK_H as u32) };
        if toggle_ok == 0 {
            let _ = ready.send(Err(format!(
                "couldn't register Ctrl+Shift+H (Windows error {})",
                std::io::Error::last_os_error()
            )));
            return;
        }
        let click_ok =
            unsafe { RegisterHotKey(null_mut(), HOTKEY_CLICK_THROUGH, modifiers, VK_L as u32) };
        if click_ok == 0 {
            unsafe {
                let _ = UnregisterHotKey(null_mut(), HOTKEY_TOGGLE);
            }
            let _ = ready.send(Err(format!(
                "couldn't register Ctrl+Shift+L (Windows error {})",
                std::io::Error::last_os_error()
            )));
            return;
        }
        if ready.send(Ok(thread_id)).is_err() {
            unsafe {
                let _ = UnregisterHotKey(null_mut(), HOTKEY_TOGGLE);
                let _ = UnregisterHotKey(null_mut(), HOTKEY_CLICK_THROUGH);
            }
            return;
        }

        loop {
            let result = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
            if result <= 0 {
                break;
            }
            if msg.message == WM_HOTKEY {
                let event = match msg.wParam as i32 {
                    HOTKEY_TOGGLE => Some(HotkeyEvent::ToggleOverlay),
                    HOTKEY_CLICK_THROUGH => Some(HotkeyEvent::ToggleClickThrough),
                    _ => None,
                };
                if let Some(event) = event {
                    if proxy.send_event(PlatformEvent::Hotkey(event)).is_err() {
                        break;
                    }
                }
            }
        }
        unsafe {
            let _ = UnregisterHotKey(null_mut(), HOTKEY_TOGGLE);
            let _ = UnregisterHotKey(null_mut(), HOTKEY_CLICK_THROUGH);
        }
    }

    pub fn set_click_through(window: &Window, enabled: bool) -> Result<(), String> {
        let raw = window
            .window_handle()
            .map_err(|e| format!("couldn't get overlay HWND: {e}"))?
            .as_raw();
        let hwnd = match raw {
            raw_window_handle::RawWindowHandle::Win32(handle) => handle.hwnd.get() as HWND,
            _ => return Err("overlay doesn't have a Win32 window handle".to_string()),
        };
        let current = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        let mut next = current | WS_EX_LAYERED as isize;
        if enabled {
            next |= (WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) as isize;
        } else {
            next &= !((WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) as isize);
        }
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            if SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            ) == 0
            {
                return Err(format!(
                    "couldn't update overlay window style: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }
        Ok(())
    }

    /// Configure the marker HWND as a layered, non-activating, mouse-
    /// transparent surface. Its pixels are presented using UpdateLayeredWindow
    /// with per-pixel alpha, not by swapping the OpenGL window buffer.
    pub fn set_marker_passthrough(window: &Window) -> Result<(), String> {
        let raw = window
            .window_handle()
            .map_err(|e| format!("couldn't get marker HWND: {e}"))?
            .as_raw();
        let hwnd = match raw {
            raw_window_handle::RawWindowHandle::Win32(handle) => handle.hwnd.get() as HWND,
            _ => return Err("marker window doesn't have a Win32 handle".to_string()),
        };
        let current = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        let next = current
            | WS_EX_LAYERED as isize
            | WS_EX_TRANSPARENT as isize
            | WS_EX_NOACTIVATE as isize;
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            if SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            ) == 0
            {
                return Err(format!(
                    "couldn't apply marker click-through style: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }
        Ok(())
    }

    pub fn raise_overlay_above_marker(window: &Window) -> Result<(), String> {
        let raw = window
            .window_handle()
            .map_err(|e| format!("couldn't get overlay HWND: {e}"))?
            .as_raw();
        let hwnd = match raw {
            raw_window_handle::RawWindowHandle::Win32(handle) => handle.hwnd.get() as HWND,
            _ => return Err("overlay doesn't have a Win32 handle".to_string()),
        };
        unsafe {
            if SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            ) == 0
            {
                return Err(format!(
                    "couldn't keep overlay above marker layer: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }
        Ok(())
    }

    /// Cached memory DC + DIB section for `present_marker_layer`, kept alive
    /// between presents (thread-local to the presenting thread) and recreated
    /// only when the marker window or size changes. Allocating a ~14MB DIB and
    /// fresh GDI handles for every marker frame starved click handling
    /// under software rendering.
    struct MarkerDibCache {
        hwnd: usize,
        width: u32,
        height: u32,
        memory_dc: HDC,
        bitmap: HBITMAP,
        old_bitmap: HGDIOBJ,
        bits: *mut u8,
    }

    std::thread_local! {
        static MARKER_DIB: std::cell::RefCell<Option<MarkerDibCache>> =
            const { std::cell::RefCell::new(None) };
    }

    fn marker_dib(hwnd: HWND, width: u32, height: u32) -> Result<(HDC, *mut u8), String> {
        MARKER_DIB.with(|cache| {
            let mut slot = cache.borrow_mut();
            let reuse = slot.as_ref().is_some_and(|entry| {
                entry.hwnd == hwnd as usize && entry.width == width && entry.height == height
            });
            if !reuse {
                if let Some(old) = slot.take() {
                    unsafe {
                        SelectObject(old.memory_dc, old.old_bitmap);
                        DeleteObject(old.bitmap as HGDIOBJ);
                        DeleteDC(old.memory_dc);
                    }
                }
                let memory_dc = unsafe { CreateCompatibleDC(null_mut()) };
                if memory_dc.is_null() {
                    return Err(format!(
                        "couldn't create marker memory DC: {}",
                        std::io::Error::last_os_error()
                    ));
                }
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width as i32,
                        biHeight: -(height as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB,
                        biSizeImage: (width as usize * height as usize * 4) as u32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = null_mut();
                let bitmap = unsafe {
                    CreateDIBSection(memory_dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0)
                };
                if bitmap.is_null() || bits.is_null() {
                    unsafe {
                        DeleteDC(memory_dc);
                    }
                    return Err(format!(
                        "couldn't create marker DIB: {}",
                        std::io::Error::last_os_error()
                    ));
                }
                let old_bitmap = unsafe { SelectObject(memory_dc, bitmap as HGDIOBJ) };
                *slot = Some(MarkerDibCache {
                    hwnd: hwnd as usize,
                    width,
                    height,
                    memory_dc,
                    bitmap,
                    old_bitmap,
                    bits: bits.cast::<u8>(),
                });
            }
            let entry = slot.as_ref().expect("dib cache populated above");
            Ok((entry.memory_dc, entry.bits))
        })
    }

    fn hwnd_of(window: &Window) -> Option<HWND> {
        let raw = window.window_handle().ok()?.as_raw();
        match raw {
            raw_window_handle::RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
            _ => None,
        }
    }

    /// Raw HWND of a winit window as a `usize`, for handing to the marker
    /// presenter thread (USER calls on an HWND are thread-agnostic).
    pub fn window_hwnd(window: &Window) -> Option<usize> {
        hwnd_of(window).map(|hwnd| hwnd as usize)
    }

    pub fn present_marker_layer_hwnd(
        hwnd: usize,
        rgba: &[u8],
        width: u32,
        height: u32,
        dest_x: i32,
        dest_y: i32,
    ) -> Result<(), String> {
        if hwnd == 0 {
            return Err("invalid marker HWND".to_string());
        }
        present_hwnd(
            hwnd as *mut std::ffi::c_void,
            rgba,
            width,
            height,
            dest_x,
            dest_y,
        )
    }

    pub fn raise_overlay_hwnd(hwnd: usize) -> Result<(), String> {
        if hwnd == 0 {
            return Err("invalid overlay HWND".to_string());
        }
        let hwnd = hwnd as *mut std::ffi::c_void;
        unsafe {
            if SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            ) == 0
            {
                return Err(format!(
                    "couldn't keep overlay above marker layer: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }
        Ok(())
    }

    pub fn present_marker_layer(
        window: &Window,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        let hwnd = hwnd_of(window)
            .ok_or_else(|| "marker window doesn't have a Win32 handle".to_string())?;
        let position = window
            .outer_position()
            .map_err(|error| format!("couldn't get marker position: {error}"))?;
        present_hwnd(hwnd, rgba, width, height, position.x, position.y)
    }

    fn present_hwnd(
        hwnd: HWND,
        rgba: &[u8],
        width: u32,
        height: u32,
        dest_x: i32,
        dest_y: i32,
    ) -> Result<(), String> {
        let required = width as usize * height as usize * 4;
        if width == 0 || height == 0 || rgba.len() < required {
            return Err("invalid marker framebuffer dimensions".to_string());
        }

        unsafe {
            // Winit may rewrite its cached HWND styles during show/resize
            // operations, so enforce the layered passthrough styles at the
            // moment the native alpha surface is presented as well.
            let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let required_style =
                WS_EX_LAYERED as isize | WS_EX_TRANSPARENT as isize | WS_EX_NOACTIVATE as isize;
            if current & required_style != required_style {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, current | required_style);
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }

            let (memory_dc, bits) = marker_dib(hwnd, width, height)?;
            let target = std::slice::from_raw_parts_mut(bits, required);
            // Callers hand us BGRA readback (matching the 32bpp DIB layout),
            // so presenting is a row flip + memcpy, no per-pixel swizzle.
            let row_bytes = width as usize * 4;
            for y in 0..height as usize {
                let source_y = height as usize - y - 1;
                let src = &rgba[source_y * row_bytes..(source_y + 1) * row_bytes];
                target[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(src);
            }

            let destination = POINT {
                x: dest_x,
                y: dest_y,
            };
            let size = SIZE {
                cx: width as i32,
                cy: height as i32,
            };
            let source = POINT { x: 0, y: 0 };
            let screen_dc = GetDC(std::ptr::null_mut());
            if screen_dc.is_null() {
                return Err(format!(
                    "couldn't get screen DC for marker layer: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let result = UpdateLayeredWindow(
                hwnd,
                screen_dc,
                &destination,
                &size,
                memory_dc,
                &source,
                0,
                &blend,
                ULW_ALPHA,
            );
            let update_error = if result == 0 {
                Some(std::io::Error::last_os_error())
            } else {
                None
            };
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            // The memory DC/DIB stay cached for the next present.
            if let Some(error) = update_error {
                return Err(format!("couldn't present marker layer: {error}"));
            }
        }
        Ok(())
    }

    pub fn find_window_title(title: &str) -> bool {
        struct Search {
            title: Vec<u16>,
            found: bool,
        }
        unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> i32 {
            let search = unsafe { &mut *(lparam as *mut Search) };
            if unsafe { IsWindowVisible(hwnd) } == 0 {
                return 1;
            }
            let len = unsafe { GetWindowTextLengthW(hwnd) };
            if len <= 0 {
                return 1;
            }
            let mut buffer = vec![0u16; len as usize + 1];
            let got = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
            if got <= 0 {
                return 1;
            }
            buffer.truncate(got as usize);
            let candidate = OsString::from_wide(&buffer)
                .to_string_lossy()
                .trim()
                .to_lowercase();
            let wanted = String::from_utf16_lossy(&search.title)
                .trim()
                .to_lowercase();
            if candidate == wanted {
                search.found = true;
                0
            } else {
                1
            }
        }

        let mut search = Search {
            title: title.encode_utf16().collect(),
            found: false,
        };
        unsafe {
            let _ = EnumWindows(Some(callback), &mut search as *mut Search as LPARAM);
        }
        search.found
    }
}

#[cfg(not(windows))]
mod native {
    use super::{EventLoopProxy, PlatformEvent, Window};

    pub struct Hotkeys;

    impl Hotkeys {
        pub fn start(_proxy: EventLoopProxy<PlatformEvent>) -> Result<Self, String> {
            Err("global hotkeys are only supported on Windows".to_string())
        }
    }

    pub fn set_click_through(_window: &Window, _enabled: bool) -> Result<(), String> {
        Err("mouse click-through is only supported on Windows".to_string())
    }

    pub fn set_marker_passthrough(_window: &Window) -> Result<(), String> {
        Err("marker click-through is only supported on Windows".to_string())
    }

    pub fn raise_overlay_above_marker(_window: &Window) -> Result<(), String> {
        Err("overlay z-order is only supported on Windows".to_string())
    }

    pub fn present_marker_layer(
        _window: &Window,
        _rgba: &[u8],
        _width: u32,
        _height: u32,
    ) -> Result<(), String> {
        Err("marker layers are only supported on Windows".to_string())
    }

    pub fn window_hwnd(_window: &Window) -> Option<usize> {
        None
    }

    pub fn present_marker_layer_hwnd(
        _hwnd: usize,
        _rgba: &[u8],
        _width: u32,
        _height: u32,
        _dest_x: i32,
        _dest_y: i32,
    ) -> Result<(), String> {
        Err("marker layers are only supported on Windows".to_string())
    }

    pub fn raise_overlay_hwnd(_hwnd: usize) -> Result<(), String> {
        Err("overlay z-order is only supported on Windows".to_string())
    }

    pub fn find_window_title(_title: &str) -> bool {
        false
    }
}

pub use native::Hotkeys;

pub fn set_click_through(window: &Window, enabled: bool) -> Result<(), String> {
    native::set_click_through(window, enabled)
}

pub fn set_marker_passthrough(window: &Window) -> Result<(), String> {
    native::set_marker_passthrough(window)
}

pub fn raise_overlay_above_marker(window: &Window) -> Result<(), String> {
    native::raise_overlay_above_marker(window)
}

pub fn present_marker_layer(
    window: &Window,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<(), String> {
    native::present_marker_layer(window, rgba, width, height)
}

/// Raw HWND of a window as `usize` (0/`None` when unavailable), for handing
/// windows to background threads such as the marker presenter.
pub fn window_hwnd(window: &Window) -> Option<usize> {
    native::window_hwnd(window)
}

/// Present BGRA pixels onto a layered window by HWND (see
/// `present_marker_layer`), callable from any thread.
pub fn present_marker_layer_hwnd(
    hwnd: usize,
    rgba: &[u8],
    width: u32,
    height: u32,
    dest_x: i32,
    dest_y: i32,
) -> Result<(), String> {
    native::present_marker_layer_hwnd(hwnd, rgba, width, height, dest_x, dest_y)
}

/// `raise_overlay_above_marker` by raw HWND, callable from any thread.
pub fn raise_overlay_hwnd(hwnd: usize) -> Result<(), String> {
    native::raise_overlay_hwnd(hwnd)
}

pub fn find_window_title(title: &str) -> bool {
    native::find_window_title(title)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_mouse_button_indices_outside_imgui_range() {
        assert_eq!(
            imgui_mouse_button(MouseButton::Left),
            Some(imgui::MouseButton::Left)
        );
        assert_eq!(
            imgui_mouse_button(MouseButton::Right),
            Some(imgui::MouseButton::Right)
        );
        assert_eq!(
            imgui_mouse_button(MouseButton::Middle),
            Some(imgui::MouseButton::Middle)
        );
        assert_eq!(
            imgui_mouse_button(MouseButton::Other(3)),
            Some(imgui::MouseButton::Extra1)
        );
        assert_eq!(
            imgui_mouse_button(MouseButton::Other(4)),
            Some(imgui::MouseButton::Extra2)
        );
        assert_eq!(imgui_mouse_button(MouseButton::Other(5)), None);
        assert_eq!(imgui_mouse_button(MouseButton::Back), None);
        assert_eq!(imgui_mouse_button(MouseButton::Forward), None);
    }
}
