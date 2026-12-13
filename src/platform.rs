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
        Foundation::{HWND, LPARAM},
        System::Threading::GetCurrentThreadId,
        UI::{
            Input::KeyboardAndMouse::{
                RegisterHotKey, ReleaseCapture, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT,
                MOD_SHIFT, VK_H, VK_L,
            },
            WindowsAndMessaging::{
                EnumWindows, GetMessageW, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
                IsWindowVisible, PeekMessageW, PostThreadMessageW, SendMessageW, SetWindowLongPtrW,
                SetWindowPos, GWL_EXSTYLE, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION,
                HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_TOPMOST, MSG, PM_NOREMOVE,
                SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WM_HOTKEY,
                WM_NCLBUTTONDOWN, WM_QUIT, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
            },
        },
    };

    use super::{EventLoopProxy, HotkeyEvent, PlatformEvent, Window};
    use crate::window_bounds::ResizeEdges;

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

    fn start_native_frame_action(window: &Window, hit_code: u32) -> Result<(), String> {
        let raw = window
            .window_handle()
            .map_err(|e| format!("couldn't get overlay HWND: {e}"))?
            .as_raw();
        let hwnd = match raw {
            raw_window_handle::RawWindowHandle::Win32(handle) => handle.hwnd.get() as HWND,
            _ => return Err("overlay doesn't have a Win32 window handle".to_string()),
        };
        unsafe {
            let _ = ReleaseCapture();
            SendMessageW(hwnd, WM_NCLBUTTONDOWN, hit_code as usize, 0isize);
        }
        Ok(())
    }

    pub fn start_native_drag(window: &Window) -> Result<(), String> {
        start_native_frame_action(window, HTCAPTION)
    }

    pub fn start_native_resize(window: &Window, edges: ResizeEdges) -> Result<(), String> {
        let hit_code = match (edges.left, edges.right, edges.top, edges.bottom) {
            (true, _, true, _) => HTTOPLEFT,
            (_, true, true, _) => HTTOPRIGHT,
            (true, _, _, true) => HTBOTTOMLEFT,
            (_, true, _, true) => HTBOTTOMRIGHT,
            (true, _, _, _) => HTLEFT,
            (_, true, _, _) => HTRIGHT,
            (_, _, true, _) => HTTOP,
            (_, _, _, true) => HTBOTTOM,
            (false, false, false, false) => return Ok(()),
        };
        start_native_frame_action(window, hit_code)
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
    use crate::window_bounds::ResizeEdges;

    pub struct Hotkeys;

    impl Hotkeys {
        pub fn start(_proxy: EventLoopProxy<PlatformEvent>) -> Result<Self, String> {
            Err("global hotkeys are only supported on Windows".to_string())
        }
    }

    pub fn start_native_drag(_window: &Window) -> Result<(), String> {
        Err("native window dragging is only supported on Windows".to_string())
    }

    pub fn start_native_resize(_window: &Window, _edges: ResizeEdges) -> Result<(), String> {
        Err("native window resizing is only supported on Windows".to_string())
    }

    pub fn set_click_through(_window: &Window, _enabled: bool) -> Result<(), String> {
        Err("mouse click-through is only supported on Windows".to_string())
    }

    pub fn find_window_title(_title: &str) -> bool {
        false
    }
}

pub use native::Hotkeys;

pub fn start_native_drag(window: &Window) -> Result<(), String> {
    native::start_native_drag(window)
}

pub fn start_native_resize(
    window: &Window,
    edges: crate::window_bounds::ResizeEdges,
) -> Result<(), String> {
    native::start_native_resize(window, edges)
}

pub fn set_click_through(window: &Window, enabled: bool) -> Result<(), String> {
    native::set_click_through(window, enabled)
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
