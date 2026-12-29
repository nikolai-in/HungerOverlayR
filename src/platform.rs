use winit::{event::MouseButton, event_loop::EventLoopProxy, window::Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HotkeyEvent {
    #[default]
    ToggleOverlay,
    ToggleClickThrough,
    ToggleMarkers,
    SyncJournal,
    ToggleItemPrices,
    ToggleQuickMap,
}

/// Win32 MOD_* modifier bits (as stored in prefs / passed to RegisterHotKey).
pub const KEY_MOD_ALT: u32 = 0x0001;
pub const KEY_MOD_CONTROL: u32 = 0x0002;
pub const KEY_MOD_SHIFT: u32 = 0x0004;
pub const KEY_MOD_WIN: u32 = 0x0008;

/// One bindable action: modifier bits + virtual-key code (vk 0 = unbound).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyBind {
    pub event: HotkeyEvent,
    pub modifiers: u32,
    pub vk: u32,
}

impl KeyBind {
    pub fn is_bound(&self) -> bool {
        self.vk != 0
    }
}

/// Whether a virtual-key code is a modifier (used when capturing a bind).
pub fn vk_is_modifier(vk: u16) -> bool {
    matches!(
        vk,
        0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0 | 0xA1 | 0xA2 | 0xA3 | 0xA4 | 0xA5
    )
}

/// Combine the currently-down keys into MOD_* bits.
pub fn modifiers_from_vks(down: &[u16]) -> u32 {
    let has = |vks: &[u16]| down.iter().any(|v| vks.contains(v));
    let mut mods = 0;
    if has(&[0x11, 0xA2, 0xA3]) {
        mods |= KEY_MOD_CONTROL;
    }
    if has(&[0x10, 0xA0, 0xA1]) {
        mods |= KEY_MOD_SHIFT;
    }
    if has(&[0x12, 0xA4, 0xA5]) {
        mods |= KEY_MOD_ALT;
    }
    if has(&[0x5B, 0x5C]) {
        mods |= KEY_MOD_WIN;
    }
    mods
}

/// Display name for a virtual-key code ("H", "F5", "Space", "VK2E"...).
pub fn vk_name(vk: u32) -> String {
    match vk {
        0x05 => "Mouse 4".to_string(),
        0x06 => "Mouse 5".to_string(),
        0x08 => "Backspace".to_string(),
        0x09 => "Tab".to_string(),
        0x0D => "Enter".to_string(),
        0x1B => "Esc".to_string(),
        0x20 => "Space".to_string(),
        0x21 => "PgUp".to_string(),
        0x22 => "PgDn".to_string(),
        0x23 => "End".to_string(),
        0x24 => "Home".to_string(),
        0x25 => "Left".to_string(),
        0x26 => "Up".to_string(),
        0x27 => "Right".to_string(),
        0x28 => "Down".to_string(),
        0x2D => "Insert".to_string(),
        0x2E => "Delete".to_string(),
        0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        0xBA => ";".to_string(),
        0xBB => "=".to_string(),
        0xBC => ",".to_string(),
        0xBD => "-".to_string(),
        0xBE => ".".to_string(),
        0xBF => "/".to_string(),
        0xC0 => "`".to_string(),
        0xDB => "[".to_string(),
        0xDC => "\\".to_string(),
        0xDD => "]".to_string(),
        0xDE => "'".to_string(),
        _ => format!("VK{vk:02X}"),
    }
}

/// Display name for a chord ("Ctrl+Shift+H"); empty when unbound.
pub fn chord_name(modifiers: u32, vk: u32) -> String {
    if vk == 0 {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    if modifiers & KEY_MOD_CONTROL != 0 {
        parts.push("Ctrl".to_string());
    }
    if modifiers & KEY_MOD_ALT != 0 {
        parts.push("Alt".to_string());
    }
    if modifiers & KEY_MOD_SHIFT != 0 {
        parts.push("Shift".to_string());
    }
    if modifiers & KEY_MOD_WIN != 0 {
        parts.push("Win".to_string());
    }
    parts.push(vk_name(vk));
    parts.join("+")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformEvent {
    Hotkey(HotkeyEvent),
    /// Tray icon left-click: toggle overlay visibility.
    TrayToggle,
    /// Tray context-menu Exit.
    TrayExit,
}

/// RAII handle for the single-instance mutex (0 = none / non-Windows).
/// Held for the process lifetime; dropping it releases the mutex.
pub struct SingleInstanceGuard(usize);

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if self.0 != 0 {
            native::close_handle(self.0);
        }
    }
}

/// Try to become the single running instance. `None` means another
/// instance already holds the mutex (its window has been brought to
/// the foreground and the caller should exit).
pub fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    native::acquire_single_instance().map(SingleInstanceGuard)
}

/// File a dev launch (`cargo run`) writes to ask the running instance
/// to exit gracefully so the new build can take over. The running
/// instance polls for it in its event loop and exits itself (and
/// deletes the file as an acknowledgement). A plain file is used
/// rather than `WM_CLOSE`/`TerminateProcess` because those are
/// blocked/denied when the running instance is elevated and the new
/// launch is not (UIPI / access denied), while a same-user file in
/// `%TEMP%` is readable across integrity levels. The build script
/// writes the same file before linking (see build.rs) so a rebuild
/// frees the exe for relinking. Keep the file name in sync with
/// build.rs.
pub fn replace_request_path() -> std::path::PathBuf {
    std::env::temp_dir().join("hunger-overlay-replace-request.txt")
}

/// Write a fresh replace request (nonce = pid + timestamp ms).
pub fn write_replace_request() {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let _ = std::fs::write(
        replace_request_path(),
        format!("{}:{millis}", std::process::id()),
    );
}

/// Current replace-request nonce, if a request file is present.
pub fn replace_request_nonce() -> Option<String> {
    let text = std::fs::read_to_string(replace_request_path()).ok()?;
    let nonce = text.trim().to_string();
    (!nonce.is_empty()).then_some(nonce)
}

/// Delete the replace-request file (acknowledgement by the instance
/// honouring it; also lets the build script's wait-for-exit poll end).
pub fn clear_replace_request() {
    let _ = std::fs::remove_file(replace_request_path());
}

static LOG_PATH: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Path of the diagnostic log file (set by `init_file_logging`).
pub fn log_file_path() -> Option<&'static std::path::Path> {
    LOG_PATH.get().map(|p| p.as_path())
}

static THREAD_NAMES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u32, String>>> =
    std::sync::OnceLock::new();

/// Name the current thread for the Debug window's per-thread CPU
/// readout (call at thread entry; main thread included).
pub fn register_thread_name(name: &str) {
    let tid = native::current_tid();
    if tid == 0 {
        return;
    }
    let map = THREAD_NAMES.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    if let Ok(mut m) = map.lock() {
        m.insert(tid, name.to_string());
    }
}

/// Registry name for a thread id ("thread {tid}" when unnamed).
pub fn thread_name(tid: u32) -> String {
    if let Some(map) = THREAD_NAMES.get() {
        if let Ok(m) = map.lock() {
            if let Some(name) = m.get(&tid) {
                return name.clone();
            }
        }
    }
    format!("thread {tid}")
}

/// Per-thread CPU seconds for this process: (os tid, cpu seconds).
pub fn thread_cpu_times() -> Vec<(u32, f64)> {
    native::thread_cpu_times()
}

/// Redirect stderr to `<settings dir>/overlay.log` (rotated to
/// `.old` past 512 KB) and chain a panic hook into it. The binary
/// is GUI-subsystem, so without this every `eprintln!` diagnostic
/// (and panic) vanishes. Must run before any other stderr use so
/// std's cached handle picks up the file. Fail-open: any error
/// just leaves stderr as-is.
pub fn init_file_logging() {
    let settings = crate::data_dir::settings_file();
    let Some(dir) = settings.parent() else {
        return;
    };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let path = dir.join("overlay.log");
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 512 * 1024 {
            let old = dir.join("overlay.log.old");
            let _ = std::fs::remove_file(&old);
            let _ = std::fs::rename(&path, &old);
        }
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    else {
        return;
    };
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        let handle = file.as_raw_handle();
        // Keep the File alive for the process lifetime (leaked on
        // purpose): the OS handle now backs stderr.
        let ok = native::redirect_stderr(handle as usize);
        std::mem::forget(file);
        if !ok {
            return;
        }
    }
    #[cfg(not(windows))]
    drop(file);
    let _ = LOG_PATH.set(path);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        eprintln!("PANIC: {info}");
        previous(info);
    }));
    eprintln!(
        "--- HUNGER Overlay v{} started ---",
        env!("CARGO_PKG_VERSION")
    );
}

/// Restrict platform mouse input to egui's five supported buttons.
/// Some mice report extra buttons beyond X1/X2; never pass those raw
/// indices on (egui-winit also drops them, but the main loop uses this
/// to tell "input we handled" from "input worth waking for").
pub fn egui_pointer_button(button: MouseButton) -> Option<egui::PointerButton> {
    match button {
        MouseButton::Left => Some(egui::PointerButton::Primary),
        MouseButton::Right => Some(egui::PointerButton::Secondary),
        MouseButton::Middle => Some(egui::PointerButton::Middle),
        MouseButton::Other(3) => Some(egui::PointerButton::Extra1),
        MouseButton::Other(4) => Some(egui::PointerButton::Extra2),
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

/// A curl invocation with `args` preloaded (hidden console window).
/// The single construction point for every curl call site:
/// GitHub API fetches and asset downloads (`updater`), the HEAD
/// size probe and the data-zip download (`data_dir`).
///
/// Exception, deliberately not using `.output()`/`.status()` here:
/// the data-zip download spawns curl and polls the destination
/// file's size while it runs (progress + resume-retry), so it
/// needs the live `Child` from this `Command` via `.spawn()`.
pub fn curl_command(args: &[&str]) -> std::process::Command {
    let mut command = hidden_command("curl.exe");
    command.args(args);
    command
}

/// Run curl to completion, capturing stdout/stderr and the exit
/// status for the caller to inspect.
pub fn curl_output(args: &[&str]) -> std::io::Result<std::process::Output> {
    curl_command(args).output()
}

#[cfg(windows)]
mod native {
    use std::{
        ffi::OsString,
        os::windows::ffi::OsStringExt,
        ptr::null_mut,
        sync::{
            mpsc::{self, SyncSender},
            Arc, Mutex,
        },
        thread::{self, JoinHandle},
        time::Duration,
    };

    use raw_window_handle::HasWindowHandle;
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, FILETIME, HANDLE, HINSTANCE, HWND,
            WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
            LPARAM, POINT, SIZE, WPARAM,
        },
        Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
            SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
        },
        System::{
            Console::{SetStdHandle, STD_ERROR_HANDLE},
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, Thread32First,
                Thread32Next, PROCESSENTRY32W, TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD,
                THREADENTRY32,
            },
            LibraryLoader::GetModuleHandleW,
            Threading::{
                CreateMutexW, GetCurrentProcessId, GetCurrentThreadId, GetThreadTimes, OpenProcess,
                OpenThread, TerminateProcess, WaitForSingleObject, PROCESS_TERMINATE,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT,
            },
            Shell::{
                Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
                NIM_SETVERSION, NOTIFYICONDATAW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
                DispatchMessageW, EnumWindows, FindWindowW, GetCursorPos, GetForegroundWindow,
                GetMessageW, GetTopWindow, GetWindow,
                GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
                GetWindowThreadProcessId, IsIconic, IsWindowVisible, LoadIconW, MessageBoxW,
                PeekMessageW, PostMessageW,
                PostQuitMessage, PostThreadMessageW, RegisterClassW, SetForegroundWindow,
                SetWindowLongPtrW, SetWindowPos, ShowWindow, TrackPopupMenu, UpdateLayeredWindow,
                GWLP_USERDATA, GWL_EXSTYLE, GW_HWNDNEXT, HWND_MESSAGE, HWND_TOPMOST,
                IDI_APPLICATION, MB_ICONINFORMATION, MB_OK, MF_STRING, MSG, PM_NOREMOVE,
                SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_RESTORE,
                SW_SHOW, SW_SHOWNOACTIVATE, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
                ULW_ALPHA, WM_CLOSE, WM_DESTROY, WM_HOTKEY, WM_LBUTTONUP, WM_NULL, WM_QUIT,
                WM_RBUTTONUP, WM_USER, WNDCLASSW, WS_EX_APPWINDOW, WS_EX_LAYERED,
                WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
            },
        },
    };

    use super::{chord_name, EventLoopProxy, HotkeyEvent, KeyBind, PlatformEvent, Window};

    const HOTKEY_IDS: [(i32, HotkeyEvent); 6] = [
        (1, HotkeyEvent::ToggleOverlay),
        (2, HotkeyEvent::ToggleClickThrough),
        (3, HotkeyEvent::ToggleMarkers),
        (4, HotkeyEvent::SyncJournal),
        (5, HotkeyEvent::ToggleItemPrices),
        (6, HotkeyEvent::ToggleQuickMap),
    ];

    fn hotkey_id(event: HotkeyEvent) -> i32 {
        HOTKEY_IDS
            .iter()
            .find(|(_, e)| *e == event)
            .map(|(id, _)| *id)
            .unwrap_or(0)
    }

    pub struct Hotkeys {
        thread_id: u32,
        thread: Option<JoinHandle<()>>,
        cmd_tx: mpsc::Sender<Vec<KeyBind>>,
        /// Human-readable per-bind registration failures (updated by the
        /// hotkey thread on every (re)registration; shown in Settings,
        /// since stderr is invisible in the GUI build).
        failures: Arc<Mutex<Vec<String>>>,
    }

    impl Hotkeys {
        pub fn start(
            proxy: EventLoopProxy<PlatformEvent>,
            binds: &[KeyBind],
        ) -> Result<Self, String> {
            let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
            let (cmd_tx, cmd_rx) = mpsc::channel::<Vec<KeyBind>>();
            let failures = Arc::new(Mutex::new(Vec::new()));
            let thread_failures = Arc::clone(&failures);
            let initial = binds.to_vec();
            let thread = thread::Builder::new()
                .name("hunger-overlay-hotkeys".to_string())
                .spawn(move || hotkey_thread(proxy, ready_tx, cmd_rx, initial, thread_failures))
                .map_err(|e| format!("couldn't start global hotkey thread: {e}"))?;
            match ready_rx.recv_timeout(Duration::from_secs(3)) {
                Ok(Ok(thread_id)) => Ok(Self {
                    thread_id,
                    thread: Some(thread),
                    cmd_tx,
                    failures,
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

        /// Current per-bind registration failures (empty when all bound
        /// chords registered successfully).
        pub fn failures(&self) -> Vec<String> {
            self.failures
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        }

        /// Replace the registered binds (unregisters all, registers the new
        /// set). Wakes the hotkey thread's message loop with WM_USER.
        pub fn set_binds(&self, binds: &[KeyBind]) {
            if self.cmd_tx.send(binds.to_vec()).is_ok() {
                unsafe {
                    let _ = PostThreadMessageW(self.thread_id, WM_USER, 0, 0);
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

    /// Currently-down virtual-key codes (for bind capture in the UI;
    /// includes mouse buttons so the quick-map hold key can be
    /// Mouse 4/5 — chord capture filters those out).
    pub fn pressed_vks() -> Vec<u16> {
        (0x01..=0xFE)
            .filter(|&vk| unsafe { GetAsyncKeyState(vk as i32) } < 0)
            .collect()
    }

    /// Global cursor position in physical screen coordinates.
    pub fn cursor_screen_pos() -> Option<(i32, i32)> {
        use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) } == 0 {
            None
        } else {
            Some((pt.x, pt.y))
        }
    }

    fn register_binds(binds: &[KeyBind], failures: &Arc<Mutex<Vec<String>>>) -> Vec<i32> {
        let mut registered = Vec::new();
        let mut errs = Vec::new();
        for bind in binds {
            if !bind.is_bound() {
                continue;
            }
            let id = hotkey_id(bind.event);
            let ok =
                unsafe { RegisterHotKey(null_mut(), id, bind.modifiers | MOD_NOREPEAT, bind.vk) };
            if ok == 0 {
                let msg = format!(
                    "{} couldn't be registered (Windows error {}) — another app may own it; that bind is inactive",
                    chord_name(bind.modifiers, bind.vk),
                    std::io::Error::last_os_error()
                );
                eprintln!("{msg}");
                errs.push(msg);
            } else {
                registered.push(id);
            }
        }
        *failures.lock().unwrap_or_else(|e| e.into_inner()) = errs;
        registered
    }

    fn unregister_binds(ids: &[i32]) {
        for &id in ids {
            unsafe {
                let _ = UnregisterHotKey(null_mut(), id);
            }
        }
    }

    fn hotkey_thread(
        proxy: EventLoopProxy<PlatformEvent>,
        ready: SyncSender<Result<u32, String>>,
        cmd_rx: mpsc::Receiver<Vec<KeyBind>>,
        initial: Vec<KeyBind>,
        failures: Arc<Mutex<Vec<String>>>,
    ) {
        super::register_thread_name("hotkeys");
        let thread_id = unsafe { GetCurrentThreadId() };
        let mut msg = MSG::default();
        unsafe {
            // Force creation of this thread's message queue before handing out its id.
            let _ = PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
        }

        let mut registered = register_binds(&initial, &failures);
        let any_bound = initial.iter().any(|b| b.is_bound());
        if any_bound && registered.is_empty() {
            let _ = ready.send(Err(
                "couldn't register any global hotkeys (they may be in use by another app)"
                    .to_string(),
            ));
            return;
        }
        if ready.send(Ok(thread_id)).is_err() {
            unregister_binds(&registered);
            return;
        }

        loop {
            let result = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
            if result <= 0 {
                break;
            }
            if msg.message == WM_USER {
                // Bind replacement requested: apply the latest set.
                let mut latest: Option<Vec<KeyBind>> = None;
                while let Ok(binds) = cmd_rx.try_recv() {
                    latest = Some(binds);
                }
                if let Some(binds) = latest {
                    unregister_binds(&registered);
                    registered = register_binds(&binds, &failures);
                }
            } else if msg.message == WM_HOTKEY {
                let event = HOTKEY_IDS
                    .iter()
                    .find(|(id, _)| *id == msg.wParam as i32)
                    .map(|(_, event)| *event);
                if let Some(event) = event {
                    if proxy.send_event(PlatformEvent::Hotkey(event)).is_err() {
                        break;
                    }
                }
            }
        }
        unregister_binds(&registered);
    }

    /// Toggle mouse pass-through. With `keep_noactivate` (exclusive
    /// fullscreen game), the interactive state keeps
    /// `WS_EX_NOACTIVATE`: mouse input still works, but clicking the
    /// panel no longer activates it — activation in exclusive mode
    /// makes the game lose foreground and reload its window. The
    /// caller activates explicitly only when a text field needs the
    /// keyboard (see `activate_window`).
    pub fn set_click_through(
        window: &Window,
        enabled: bool,
        keep_noactivate: bool,
    ) -> Result<(), String> {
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
            next &= !(WS_EX_TRANSPARENT as isize);
            if keep_noactivate {
                next |= WS_EX_NOACTIVATE as isize;
            } else {
                next &= !(WS_EX_NOACTIVATE as isize);
            }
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

    /// Show/hide the canvas window. With `activate=false` the show
    /// uses SW_SHOWNOACTIVATE: display-only states (hidden overlay
    /// with pinned windows, or the quick-map picture) must appear
    /// without stealing focus from the game. (winit's set_visible
    /// activates the window, and WS_EX_NOACTIVATE is only applied
    /// afterwards by the click-through toggle — too late.)
    pub fn set_window_visible(
        window: &Window,
        visible: bool,
        activate: bool,
    ) -> Result<(), String> {
        let raw = window
            .window_handle()
            .map_err(|e| format!("couldn't get overlay HWND: {e}"))?
            .as_raw();
        let hwnd = match raw {
            raw_window_handle::RawWindowHandle::Win32(handle) => handle.hwnd.get() as HWND,
            _ => return Err("overlay doesn't have a Win32 window handle".to_string()),
        };
        let cmd = if !visible {
            SW_HIDE
        } else if activate {
            SW_SHOW
        } else {
            SW_SHOWNOACTIVATE
        };
        unsafe {
            ShowWindow(hwnd, cmd);
        }
        Ok(())
    }

    /// Bring the window to the foreground and give it keyboard focus.
    /// Used sparingly (exclusive-fullscreen mode): only when a text
    /// field in the `WS_EX_NOACTIVATE` canvas actually needs keys.
    pub fn activate_window(window: &Window) -> Result<(), String> {
        let raw = window
            .window_handle()
            .map_err(|e| format!("couldn't get overlay HWND: {e}"))?
            .as_raw();
        let hwnd = match raw {
            raw_window_handle::RawWindowHandle::Win32(handle) => handle.hwnd.get() as HWND,
            _ => return Err("overlay doesn't have a Win32 window handle".to_string()),
        };
        unsafe {
            SetForegroundWindow(hwnd);
            windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd);
        }
        Ok(())
    }

    /// Extended styles the marker window must always carry: layered
    /// (per-pixel alpha presents), transparent + no-activate
    /// (click-through that never steals focus from the game), and
    /// tool-window (keeps the marker layer out of Alt-Tab and the
    /// taskbar). WS_EX_APPWINDOW must never be set alongside it —
    /// winit sets that bit at creation, and it forces the window
    /// back into Alt-Tab/taskbar regardless of the tool-window
    /// bit — so marker presents clear it (see
    /// `MARKER_FORBIDDEN_EXSTYLE`). Enforced here and on every
    /// present, because winit rewrites cached exstyles during
    /// show/resize.
    pub(crate) const MARKER_REQUIRED_EXSTYLE: isize = WS_EX_LAYERED as isize
        | WS_EX_TRANSPARENT as isize
        | WS_EX_NOACTIVATE as isize
        | WS_EX_TOOLWINDOW as isize;

    /// Extended styles the marker window must never carry.
    pub(crate) const MARKER_FORBIDDEN_EXSTYLE: isize = WS_EX_APPWINDOW as isize;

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
        let next = (current | MARKER_REQUIRED_EXSTYLE) & !MARKER_FORBIDDEN_EXSTYLE;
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
            let entry = slot
                .as_ref()
                .ok_or_else(|| "marker DIB cache unexpectedly empty".to_string())?;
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
            MARKER_REQUIRED_EXSTYLE,
            MARKER_FORBIDDEN_EXSTYLE,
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

    /// Whether the visible top-level window with the given whole
    /// title sits above `hwnd` in the global z-order. The fullscreen
    /// game re-raises itself inside the topmost band on focus
    /// regain / mode switches, which buries the (still topmost)
    /// marker layer beneath it; comparing against the game window
    /// detects that without touching z-order when nothing sank.
    pub fn named_window_above_hwnd(hwnd: usize, title: &str) -> bool {
        if hwnd == 0 {
            return false;
        }
        let Some(other) = find_window_hwnd(title) else {
            return false;
        };
        let other = other as usize;
        if other == hwnd {
            return false;
        }
        super::zorder_precedes(&zorder_top_level(), other, hwnd)
    }

    /// Top-level windows in z-order, topmost first (capped: the
    /// marker layer and the game are always near the top).
    fn zorder_top_level() -> Vec<usize> {
        let mut order = Vec::new();
        let mut cur = unsafe { GetTopWindow(null_mut()) };
        while !cur.is_null() && order.len() < 8192 {
            order.push(cur as usize);
            cur = unsafe { GetWindow(cur, GW_HWNDNEXT) };
        }
        order
    }

    /// HWND of the visible window with the given whole title
    /// (trimmed, case-insensitive), if any.
    fn find_window_hwnd(title: &str) -> Option<HWND> {
        struct Search {
            title: Vec<u16>,
            hwnd: Option<HWND>,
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
            if candidate != wanted {
                return 1;
            }
            search.hwnd = Some(hwnd);
            0
        }
        let mut search = Search {
            title: title.encode_utf16().collect(),
            hwnd: None,
        };
        unsafe {
            let _ = EnumWindows(Some(callback), &mut search as *mut Search as LPARAM);
        }
        search.hwnd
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
        present_hwnd(
            hwnd,
            rgba,
            width,
            height,
            position.x,
            position.y,
            MARKER_REQUIRED_EXSTYLE,
            MARKER_FORBIDDEN_EXSTYLE,
        )
    }

    /// Present the canvas (interactive panels) as a layered window.
    /// Same `UpdateLayeredWindow` path as the marker layer, but only
    /// `WS_EX_LAYERED` is enforced: the canvas toggles
    /// `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` itself for click-through
    /// (`set_click_through`), and forcing them here would make the
    /// panels permanently non-interactive. Used on AMD, where the GL
    /// swap chain is forced opaque (see `needs_layered_present`).
    pub fn present_canvas_layer(
        window: &Window,
        bgra: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        let hwnd = hwnd_of(window)
            .ok_or_else(|| "overlay window doesn't have a Win32 handle".to_string())?;
        let position = window
            .outer_position()
            .map_err(|error| format!("couldn't get overlay position: {error}"))?;
        present_hwnd(
            hwnd,
            bgra,
            width,
            height,
            position.x,
            position.y,
            WS_EX_LAYERED as isize,
            0,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn present_hwnd(
        hwnd: HWND,
        rgba: &[u8],
        width: u32,
        height: u32,
        dest_x: i32,
        dest_y: i32,
        required_style: isize,
        forbidden_style: isize,
    ) -> Result<(), String> {
        let required = width as usize * height as usize * 4;
        if width == 0 || height == 0 || rgba.len() < required {
            return Err("invalid layered framebuffer dimensions".to_string());
        }

        unsafe {
            // Winit may rewrite its cached HWND styles during show/resize
            // operations, so enforce the required layered styles at the
            // moment the native alpha surface is presented as well.
            let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if current & required_style != required_style
                || current & forbidden_style != 0
            {
                SetWindowLongPtrW(
                    hwnd,
                    GWL_EXSTYLE,
                    (current | required_style) & !forbidden_style,
                );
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
                    "couldn't get screen DC for layered window: {}",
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
                return Err(format!("couldn't present layered window: {error}"));
            }
        }
        Ok(())
    }

    pub fn foreground_window_title() -> Option<String> {
        unsafe {
            let hwnd = GetForegroundWindow();
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return None;
            }
            let mut buffer = vec![0u16; len as usize + 1];
            let got = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
            if got <= 0 {
                return None;
            }
            buffer.truncate(got as usize);
            Some(OsString::from_wide(&buffer).to_string_lossy().into_owned())
        }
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

    /// Physical screen rect (x, y, w, h) of the visible window with
    /// the given whole title (trimmed, case-insensitive), if any.
    pub fn find_window_rect(title: &str) -> Option<(i32, i32, i32, i32)> {
        struct Search {
            title: Vec<u16>,
            rect: Option<(i32, i32, i32, i32)>,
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
            if candidate != wanted {
                return 1;
            }
            let mut rect = windows_sys::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
                return 1;
            }
            search.rect = Some((
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
            ));
            0
        }
        let mut search = Search {
            title: title.encode_utf16().collect(),
            rect: None,
        };
        unsafe {
            let _ = EnumWindows(Some(callback), &mut search as *mut Search as LPARAM);
        }
        search.rect
    }

    pub fn close_handle(handle: usize) {
        if handle != 0 {
            unsafe {
                let _ = CloseHandle(handle as HANDLE);
            }
        }
    }

    /// Point stderr at an open file handle. Returns false on failure.
    pub fn redirect_stderr(handle: usize) -> bool {
        unsafe { SetStdHandle(STD_ERROR_HANDLE, handle as HANDLE) != 0 }
    }

    /// PIDs of other processes whose exe name looks like an overlay
    /// instance (`HungerOverlay.exe`, legacy
    /// `hunger-overlay-native.exe`, or an old versioned release
    /// asset such as `HungerOverlay-v0.9.2-windows-x64.exe` — a
    /// running release instance will NOT share a dev build's file
    /// name, so matching by exact name would miss it). Excludes this
    /// process. Used only as a terminate fallback for dev takeover.
    fn other_instance_pids() -> Vec<u32> {
        let mut out = Vec::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap.is_null() || snap == -1isize as HANDLE {
                return out;
            }
            let me = GetCurrentProcessId();
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    if entry.th32ProcessID != me {
                        let end = entry
                            .szExeFile
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(entry.szExeFile.len());
                        let name =
                            String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase();
                        if name.contains("hunger") && name.ends_with(".exe") {
                            out.push(entry.th32ProcessID);
                        }
                    }
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
        out
    }

    /// Wait for the instance currently holding the mutex to release
    /// it, then take over. `handle` is the existing-mutex handle from
    /// the initial `CreateMutexW` (which reported ALREADY_EXISTS);
    /// waiting on it is the only way to acquire ownership — polling
    /// `CreateMutexW` never succeeds while that handle is open,
    /// because it keeps the (possibly abandoned) mutex object alive
    /// and every poll just reports ALREADY_EXISTS again, even after
    /// the holder has died. Returns `handle` on acquisition, or
    /// `None` on timeout (15 s).
    ///
    /// Dev launches first ask the holder to exit itself: the
    /// replace-request file (works across integrity levels for the
    /// same user — see `write_replace_request`) plus a `WM_CLOSE`
    /// to its main window. At ~5 s, if it is still there, its
    /// process(es) are terminated — effective only at equal
    /// integrity, purely a fallback for a holder that cannot poll
    /// the request file (e.g. an older binary). The request file is
    /// rewritten at ~4 s in case the first write was missed. An
    /// update relaunch needs none of this: the old instance is
    /// already quitting on its own.
    fn wait_to_become_instance(
        handle: HANDLE,
        relaunching: bool,
        dev_launch: bool,
    ) -> Option<usize> {
        let dev_takeover = dev_launch && !relaunching;
        let mut old_pids: Vec<u32> = Vec::new();
        let mut old_hwnd: Option<HWND> = None;
        if dev_takeover {
            super::write_replace_request();
            unsafe {
                let title: Vec<u16> = "HUNGER Overlay\0".encode_utf16().collect();
                let hwnd = FindWindowW(null_mut(), title.as_ptr());
                if !hwnd.is_null() {
                    let mut pid: u32 = 0;
                    GetWindowThreadProcessId(hwnd, &mut pid);
                    if pid != 0 {
                        old_pids.push(pid);
                    }
                    // The main window's CloseRequested handler exits
                    // the event loop, flushing prefs/logs on the way.
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    old_hwnd = Some(hwnd);
                }
            }
            for pid in other_instance_pids() {
                if !old_pids.contains(&pid) {
                    old_pids.push(pid);
                }
            }
            eprintln!(
                "single-instance takeover: hwnd_found={} candidate_pids={old_pids:?}",
                old_hwnd.is_some()
            );
        }
        // 75 x 200 ms = 15 s for the holder to exit. Each iteration
        // waits briefly on the existing handle: WAIT_OBJECT_0 =
        // holder released it, WAIT_ABANDONED = holder died without
        // releasing (we now own it), WAIT_TIMEOUT = still held.
        for attempt in 0..75 {
            let waited = unsafe { WaitForSingleObject(handle, 200) };
            if waited == WAIT_OBJECT_0 || waited == WAIT_ABANDONED {
                eprintln!(
                    "single-instance takeover: acquired ({}) after {} ms",
                    if waited == WAIT_ABANDONED {
                        "abandoned"
                    } else {
                        "released"
                    },
                    (attempt + 1) * 200
                );
                return Some(handle as usize);
            }
            if waited == WAIT_TIMEOUT {
                // Still held; fall through to the timed actions below.
            } else {
                eprintln!("single-instance takeover: wait failed ({waited})");
                return None;
            }
            if dev_takeover && attempt == 9 {
                // One re-post in case the first WM_CLOSE landed
                // while the old instance was busy/modal.
                if let Some(hwnd) = old_hwnd {
                    unsafe {
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    }
                }
            }
            if dev_takeover && attempt == 25 {
                // ~5 s of grace ignored (the request-file poll tick
                // alone can be 2 s while hidden, plus teardown):
                // terminate fallback (only works at equal integrity;
                // denied otherwise, which the log line records).
                for pid in &old_pids {
                    let process = unsafe { OpenProcess(PROCESS_TERMINATE, 0, *pid) };
                    eprintln!(
                        "single-instance takeover: terminating pid {pid} (handle_null={})",
                        process.is_null()
                    );
                    if !process.is_null() {
                        unsafe {
                            TerminateProcess(process, 1);
                            CloseHandle(process);
                        }
                    }
                }
            }
            if dev_takeover && attempt == 20 {
                // Refresh the request in case the first write was
                // missed or consumed without exiting.
                super::write_replace_request();
            }
        }
        eprintln!("single-instance takeover: timed out (candidates={old_pids:?})");
        None
    }

    /// Take the single-instance mutex. `Some(handle)` (0 when the OS
    /// refused creation — fail open) when we are the instance;
    /// `None` when another instance already holds it (its window is
    /// foregrounded and the user informed).
    ///
    /// Two launches instead wait for the holder to release the mutex
    /// and take over:
    /// - relaunched-after-update (`--relaunched-after-update`): the
    ///   old instance spawned us and is itself quitting, so it
    ///   releases the mutex on exit — without waiting, the new
    ///   instance would bounce off "already running" while the old
    ///   instance is still shutting down.
    /// - dev launches (`cargo run`: debug builds, or runtime
    ///   `CARGO_PKG_NAME`/`CARGO_MANIFEST_DIR` in the environment):
    ///   ask the running instance to exit gracefully via the
    ///   replace-request file (see `write_replace_request`) and a
    ///   `WM_CLOSE`, force-terminating it at equal integrity only
    ///   if it ignores both for ~5 s, so rebuilding/re-running
    ///   replaces the stale instance instead of showing "already
    ///   running". The file signal is what makes this work when the
    ///   running instance is elevated and this launch is not.
    pub fn acquire_single_instance() -> Option<usize> {
        let name: Vec<u16> = "Local\\HungerOverlaySingleInstance\0"
            .encode_utf16()
            .collect();
        let handle = unsafe { CreateMutexW(null_mut(), 0, name.as_ptr()) };
        if handle.is_null() {
            return Some(0);
        }
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            let relaunching = std::env::args()
                .any(|arg| arg == crate::updater::RELAUNCH_AFTER_UPDATE_ARG);
            let dev_launch = cfg!(debug_assertions)
                || std::env::var_os("CARGO_PKG_NAME").is_some()
                || std::env::var_os("CARGO_MANIFEST_DIR").is_some();
            eprintln!(
                "single-instance: mutex held by another instance \
                 (relaunching={relaunching} dev_launch={dev_launch})"
            );
            if relaunching || dev_launch {
                // On success the returned handle IS `handle` (now
                // owned by this thread via the wait) — do not close it.
                if let Some(acquired) = wait_to_become_instance(handle, relaunching, dev_launch) {
                    return Some(acquired);
                }
                // Timed out: fall through to the foreground +
                // "already running" message below.
            }
            unsafe {
                let title: Vec<u16> = "HUNGER Overlay\0".encode_utf16().collect();
                let hwnd = FindWindowW(null_mut(), title.as_ptr());
                if !hwnd.is_null() {
                    if IsIconic(hwnd) != 0 {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(hwnd);
                }
                let text: Vec<u16> = "HUNGER Overlay is already running."
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                let caption: Vec<u16> = "HUNGER Overlay"
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                let _ = MessageBoxW(
                    null_mut(),
                    text.as_ptr(),
                    caption.as_ptr(),
                    MB_OK | MB_ICONINFORMATION,
                );
                let _ = CloseHandle(handle);
            }
            return None;
        }
        Some(handle as usize)
    }

    const TRAY_CALLBACK: u32 = WM_USER + 1;
    const TRAY_MENU_TOGGLE: usize = 1001;
    const TRAY_MENU_EXIT: usize = 1002;

    /// Spawn the tray icon thread: a message-only window owning a
    /// notify icon. Left-click toggles overlay visibility,
    /// right-click opens a small menu (Show/Hide, Exit). Events
    /// ride the same proxy as hotkeys.
    pub fn start_tray(proxy: EventLoopProxy<PlatformEvent>) -> JoinHandle<()> {
        thread::spawn(move || tray_thread(proxy))
    }

    unsafe extern "system" fn tray_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> windows_sys::Win32::Foundation::LRESULT {
        match msg {
            TRAY_CALLBACK => {
                let proxy = unsafe {
                    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                    if p == 0 {
                        null_mut()
                    } else {
                        p as *mut EventLoopProxy<PlatformEvent>
                    }
                };
                match lparam as u32 {
                    WM_LBUTTONUP => {
                        if !proxy.is_null() {
                            let _ = unsafe { &*proxy }.send_event(PlatformEvent::TrayToggle);
                        }
                    }
                    WM_RBUTTONUP => {
                        let mut pt = POINT { x: 0, y: 0 };
                        unsafe {
                            let _ = GetCursorPos(&mut pt);
                            // Required so the popup dismisses correctly.
                            let _ = SetForegroundWindow(hwnd);
                            let menu = CreatePopupMenu();
                            if !menu.is_null() {
                                let label: Vec<u16> =
                                    "Show/Hide overlay\0".encode_utf16().collect();
                                let _ =
                                    AppendMenuW(menu, MF_STRING, TRAY_MENU_TOGGLE, label.as_ptr());
                                let exit_label: Vec<u16> = "Exit\0".encode_utf16().collect();
                                let _ = AppendMenuW(
                                    menu,
                                    MF_STRING,
                                    TRAY_MENU_EXIT,
                                    exit_label.as_ptr(),
                                );
                                let cmd = TrackPopupMenu(
                                    menu,
                                    TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                                    pt.x,
                                    pt.y,
                                    0,
                                    hwnd,
                                    null_mut(),
                                );
                                let _ = DestroyMenu(menu);
                                let _ = PostMessageW(hwnd, WM_NULL, 0, 0);
                                if !proxy.is_null() {
                                    let proxy_ref = &*proxy;
                                    match cmd as usize {
                                        TRAY_MENU_TOGGLE => {
                                            let _ = proxy_ref.send_event(PlatformEvent::TrayToggle);
                                        }
                                        TRAY_MENU_EXIT => {
                                            let _ = proxy_ref.send_event(PlatformEvent::TrayExit);
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
                0
            }
            WM_DESTROY => {
                unsafe {
                    PostQuitMessage(0);
                }
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    fn tray_thread(proxy: EventLoopProxy<PlatformEvent>) {
        super::register_thread_name("tray");
        unsafe {
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
            let hinstance: HINSTANCE = GetModuleHandleW(null_mut());
            let class_name: Vec<u16> = "HungerOverlayTrayWindow\0".encode_utf16().collect();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(tray_wndproc),
                hInstance: hinstance,
                lpszClassName: class_name.as_ptr(),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return;
            }
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                hinstance,
                null_mut(),
            );
            if hwnd.is_null() {
                return;
            }
            // Leak the proxy into the window's user data for the
            // thread's lifetime (the thread is process-lifetime).
            let proxy_box = Box::new(proxy);
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                Box::leak(proxy_box) as *mut EventLoopProxy<PlatformEvent> as isize,
            );
            let mut data: NOTIFYICONDATAW = std::mem::zeroed();
            data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = hwnd;
            data.uID = 1;
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            data.uCallbackMessage = TRAY_CALLBACK;
            // Embedded app icon (resource id 1 via winresource);
            // fall back to the stock application icon. The cast is
            // MAKEINTRESOURCE(1): the integer *is* the resource id,
            // not a pointer — clippy's dangling-pointer suggestion
            // would change it to resource 2.
            #[allow(clippy::manual_dangling_ptr)]
            let mut hicon = LoadIconW(hinstance, 1 as *const u16);
            if hicon.is_null() {
                hicon = LoadIconW(null_mut(), IDI_APPLICATION);
            }
            data.hIcon = hicon;
            for (ch, slot) in "HUNGER Overlay".encode_utf16().zip(data.szTip.iter_mut()) {
                *slot = ch;
            }
            if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
                eprintln!(
                    "Tray icon install failed (GetLastError={:?})",
                    GetLastError()
                );
                return;
            }
            // NOTIFYICON_VERSION_4: callback lparam carries the
            // mouse message, wparam the icon id.
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
            eprintln!("Tray icon installed.");
            loop {
                let result = GetMessageW(&mut msg, null_mut(), 0, 0);
                if result <= 0 {
                    break;
                }
                let _ = DispatchMessageW(&msg);
            }
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        }
    }

    pub fn current_tid() -> u32 {
        unsafe { GetCurrentThreadId() }
    }

    /// (os tid, cpu seconds) for every thread of this process.
    pub fn thread_cpu_times() -> Vec<(u32, f64)> {
        let mut out = Vec::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snap.is_null() || snap == -1isize as HANDLE {
                return out;
            }
            let pid = GetCurrentProcessId();
            let mut entry = THREADENTRY32 {
                dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
                ..Default::default()
            };
            if Thread32First(snap, &mut entry) != 0 {
                loop {
                    if entry.th32OwnerProcessID == pid {
                        // THREAD_QUERY_LIMITED_INFORMATION (0x0040)
                        // suffices for GetThreadTimes.
                        let th = OpenThread(0x0040, 0, entry.th32ThreadID);
                        if !th.is_null() {
                            let (mut c, mut e, mut k, mut u) = (
                                FILETIME::default(),
                                FILETIME::default(),
                                FILETIME::default(),
                                FILETIME::default(),
                            );
                            if GetThreadTimes(th, &mut c, &mut e, &mut k, &mut u) != 0 {
                                let to_secs = |f: &FILETIME| {
                                    ((u64::from(f.dwHighDateTime) << 32)
                                        | u64::from(f.dwLowDateTime))
                                        as f64
                                        / 10_000_000.0
                                };
                                out.push((entry.th32ThreadID, to_secs(&k) + to_secs(&u)));
                            }
                            let _ = CloseHandle(th);
                        }
                    }
                    if Thread32Next(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
        out
    }
}

#[cfg(not(windows))]
mod native {
    use std::thread::{self, JoinHandle};

    use super::{EventLoopProxy, KeyBind, PlatformEvent, Window};

    pub struct Hotkeys;

    impl Hotkeys {
        pub fn start(
            _proxy: EventLoopProxy<PlatformEvent>,
            _binds: &[KeyBind],
        ) -> Result<Self, String> {
            Err("global hotkeys are only supported on Windows".to_string())
        }

        pub fn set_binds(&self, _binds: &[KeyBind]) {}

        pub fn failures(&self) -> Vec<String> {
            Vec::new()
        }
    }

    pub fn pressed_vks() -> Vec<u16> {
        Vec::new()
    }

    pub fn cursor_screen_pos() -> Option<(i32, i32)> {
        None
    }

    pub fn set_click_through(
        _window: &Window,
        _enabled: bool,
        _keep_noactivate: bool,
    ) -> Result<(), String> {
        Err("mouse click-through is only supported on Windows".to_string())
    }

    pub fn set_window_visible(
        _window: &Window,
        _visible: bool,
        _activate: bool,
    ) -> Result<(), String> {
        Err("window visibility control is only supported on Windows".to_string())
    }

    pub fn activate_window(_window: &Window) -> Result<(), String> {
        Err("window activation is only supported on Windows".to_string())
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

    pub fn present_canvas_layer(
        _window: &Window,
        _bgra: &[u8],
        _width: u32,
        _height: u32,
    ) -> Result<(), String> {
        Err("layered windows are only supported on Windows".to_string())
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

    pub fn named_window_above_hwnd(_hwnd: usize, _title: &str) -> bool {
        false
    }

    pub fn foreground_window_title() -> Option<String> {
        None
    }

    pub fn find_window_title(_title: &str) -> bool {
        false
    }

    pub fn find_window_rect(_title: &str) -> Option<(i32, i32, i32, i32)> {
        None
    }

    pub fn acquire_single_instance() -> Option<usize> {
        Some(0)
    }

    pub fn close_handle(_handle: usize) {}

    pub fn start_tray(_proxy: EventLoopProxy<PlatformEvent>) -> JoinHandle<()> {
        thread::spawn(|| {})
    }

    pub fn current_tid() -> u32 {
        0
    }

    pub fn thread_cpu_times() -> Vec<(u32, f64)> {
        Vec::new()
    }
}

pub use native::{cursor_screen_pos, pressed_vks, Hotkeys};

pub fn set_click_through(
    window: &Window,
    enabled: bool,
    keep_noactivate: bool,
) -> Result<(), String> {
    native::set_click_through(window, enabled, keep_noactivate)
}

pub fn set_window_visible(window: &Window, visible: bool, activate: bool) -> Result<(), String> {
    native::set_window_visible(window, visible, activate)
}

pub fn activate_window(window: &Window) -> Result<(), String> {
    native::activate_window(window)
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

/// Present BGRA canvas pixels onto the overlay window as a layered
/// window (see `present_marker_layer`). Only used where the GL swap
/// chain cannot composite alpha (AMD consumer drivers).
pub fn present_canvas_layer(
    window: &Window,
    bgra: &[u8],
    width: u32,
    height: u32,
) -> Result<(), String> {
    native::present_canvas_layer(window, bgra, width, height)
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

/// Raise the marker window (by raw HWND) to the top of the topmost
/// band, without activating it. Same TOPMOST insert as
/// `raise_overlay_hwnd`; used to recover the marker layer after
/// the fullscreen game has raised itself above it.
pub fn raise_marker_hwnd(hwnd: usize) -> Result<(), String> {
    native::raise_overlay_hwnd(hwnd)
}

/// Whether `a` appears before `b` in a topmost-first z-order list.
fn zorder_precedes(order: &[usize], a: usize, b: usize) -> bool {
    let pa = order.iter().position(|&hwnd| hwnd == a);
    let pb = order.iter().position(|&hwnd| hwnd == b);
    matches!((pa, pb), (Some(x), Some(y)) if x < y)
}

/// Whether the marker window (`marker_hwnd`) has sunk below the
/// game window in the global z-order. False when the game window
/// isn't found by title — recovery then relies on the raise on
/// marker show.
pub fn marker_below_game(marker_hwnd: usize, game_title: &str) -> bool {
    native::named_window_above_hwnd(marker_hwnd, game_title)
}

pub fn find_window_title(title: &str) -> bool {
    native::find_window_title(title)
}

/// Titles of the overlay's own OS windows (fullscreen canvas and the
/// in-game marker window), used by the quick-map foreground gate.
pub const OVERLAY_WINDOW_TITLES: [&str; 2] = ["HUNGER Overlay", "HUNGER Overlay Markers"];

/// Title of the currently foreground window, if any.
pub fn foreground_window_title() -> Option<String> {
    native::foreground_window_title()
}

/// Whether the game window or any overlay window is the foreground
/// (active) window — the quick map only triggers in that case, so
/// its hold/toggle keys do nothing in unrelated applications.
/// Always true on non-Windows (no foreground-window concept used).
pub fn foreground_is_game_or_overlay(game_title: &str) -> bool {
    #[cfg(windows)]
    {
        let Some(fg) = native::foreground_window_title() else {
            return false;
        };
        let fg = fg.trim().to_lowercase();
        !fg.is_empty()
            && (fg == game_title.trim().to_lowercase()
                || OVERLAY_WINDOW_TITLES
                    .iter()
                    .any(|t| fg == t.trim().to_lowercase()))
    }
    #[cfg(not(windows))]
    {
        let _ = game_title;
        true
    }
}

/// Spawn the system-tray icon thread (left-click toggles overlay
/// visibility; right-click menu: Show/Hide, Exit). The returned
/// handle may be dropped (the thread is process-lifetime).
pub fn start_tray(proxy: EventLoopProxy<PlatformEvent>) -> std::thread::JoinHandle<()> {
    native::start_tray(proxy)
}

/// Physical screen rect (x, y, w, h) of the named window, if found.
pub fn find_window_rect(title: &str) -> Option<(i32, i32, i32, i32)> {
    native::find_window_rect(title)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chord_names_and_modifier_detection() {
        assert_eq!(
            chord_name(KEY_MOD_CONTROL | KEY_MOD_SHIFT, 0x48),
            "Ctrl+Shift+H"
        );
        assert_eq!(chord_name(0, 0x20), "Space");
        assert_eq!(chord_name(KEY_MOD_WIN, 0x70), "Win+F1");
        assert_eq!(chord_name(KEY_MOD_CONTROL, 0), "");
        assert_eq!(vk_name(0xBD), "-");
        assert!(vk_is_modifier(0xA2));
        assert!(!vk_is_modifier(0x48));
        assert_eq!(
            modifiers_from_vks(&[0x11, 0x10, 0xA2]),
            KEY_MOD_CONTROL | KEY_MOD_SHIFT
        );
        assert_eq!(modifiers_from_vks(&[0x5B]), KEY_MOD_WIN);
    }

    #[test]
    fn ignores_mouse_button_indices_outside_egui_range() {
        assert_eq!(
            egui_pointer_button(MouseButton::Left),
            Some(egui::PointerButton::Primary)
        );
        assert_eq!(
            egui_pointer_button(MouseButton::Right),
            Some(egui::PointerButton::Secondary)
        );
        assert_eq!(
            egui_pointer_button(MouseButton::Middle),
            Some(egui::PointerButton::Middle)
        );
        assert_eq!(
            egui_pointer_button(MouseButton::Other(3)),
            Some(egui::PointerButton::Extra1)
        );
        assert_eq!(
            egui_pointer_button(MouseButton::Other(4)),
            Some(egui::PointerButton::Extra2)
        );
        assert_eq!(egui_pointer_button(MouseButton::Other(5)), None);
        assert_eq!(egui_pointer_button(MouseButton::Back), None);
        assert_eq!(egui_pointer_button(MouseButton::Forward), None);
    }
}
