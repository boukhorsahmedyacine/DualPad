use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupStatus {
    pub supported: bool,
    pub enabled: bool,
    pub command: Option<String>,
    pub message: Option<String>,
}

pub trait StartupManager: Send + Sync {
    fn status(&self) -> StartupStatus;
    fn set_enabled(&self, enabled: bool, start_minimized: bool) -> Result<StartupStatus, String>;
}

/// Format an executable startup command with proper quoting (handles spaces in paths).
pub fn format_startup_command(exe_path: &Path, start_minimized: bool) -> String {
    let p = exe_path.display().to_string();
    if start_minimized {
        format!("\"{p}\" --minimized")
    } else {
        format!("\"{p}\"")
    }
}

pub struct UnsupportedStartupManager;

impl StartupManager for UnsupportedStartupManager {
    fn status(&self) -> StartupStatus {
        StartupStatus {
            supported: false,
            enabled: false,
            command: None,
            message: Some("Start with Windows is available on Windows hosts only.".to_string()),
        }
    }

    fn set_enabled(&self, enabled: bool, _start_minimized: bool) -> Result<StartupStatus, String> {
        if enabled {
            Err("Start with Windows is only supported on Windows.".to_string())
        } else {
            Ok(self.status())
        }
    }
}

pub struct MockStartupManager {
    state: Mutex<(bool, Option<String>)>,
}

impl MockStartupManager {
    pub fn new() -> Self {
        Self {
            state: Mutex::new((false, None)),
        }
    }
}

impl Default for MockStartupManager {
    fn default() -> Self {
        Self::new()
    }
}

impl StartupManager for MockStartupManager {
    fn status(&self) -> StartupStatus {
        let g = self.state.lock().unwrap();
        StartupStatus {
            supported: true,
            enabled: g.0,
            command: g.1.clone(),
            message: None,
        }
    }

    fn set_enabled(&self, enabled: bool, start_minimized: bool) -> Result<StartupStatus, String> {
        let mut g = self.state.lock().unwrap();
        if enabled {
            let cmd = format_startup_command(
                Path::new(r"C:\Program Files\DualPad\dualpad-pc.exe"),
                start_minimized,
            );
            *g = (true, Some(cmd));
        } else {
            *g = (false, None);
        }
        Ok(StartupStatus {
            supported: true,
            enabled: g.0,
            command: g.1.clone(),
            message: None,
        })
    }
}

#[cfg(windows)]
pub struct WinStartupManager;

#[cfg(windows)]
impl WinStartupManager {
    const RUN_SUBKEY: &'static str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE_NAME: &'static str = "DualPad";

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

#[cfg(windows)]
impl StartupManager for WinStartupManager {
    fn status(&self) -> StartupStatus {
        use windows::core::PCWSTR;
        use windows::Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
            REG_VALUE_TYPE,
        };

        let subkey = Self::to_wide_null(Self::RUN_SUBKEY);
        let name = Self::to_wide_null(Self::VALUE_NAME);
        let mut hkey = HKEY::default();
        // SAFETY: Standard HKCU Run registry read with null-terminated UTF-16 buffers.
        let open_res = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                0,
                KEY_READ,
                &mut hkey,
            )
        };
        if open_res.is_err() {
            return StartupStatus {
                supported: true,
                enabled: false,
                command: None,
                message: None,
            };
        }

        let mut buf_bytes = vec![0u8; 2048];
        let mut data_len = buf_bytes.len() as u32;
        let mut val_type = REG_VALUE_TYPE(0);
        // SAFETY: `buf_bytes` is writable for `data_len` bytes and hkey is closed below.
        let q = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(name.as_ptr()),
                None,
                Some(&mut val_type),
                Some(buf_bytes.as_mut_ptr()),
                Some(&mut data_len),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if q.is_ok() && data_len >= 2 {
            let words_len = (data_len as usize) / 2;
            let mut words = Vec::with_capacity(words_len);
            for i in 0..words_len {
                words.push(u16::from_le_bytes([buf_bytes[i * 2], buf_bytes[i * 2 + 1]]));
            }
            let end = words.iter().position(|&c| c == 0).unwrap_or(words.len());
            let cmd = String::from_utf16_lossy(&words[..end]);
            StartupStatus {
                supported: true,
                enabled: !cmd.is_empty(),
                command: Some(cmd),
                message: None,
            }
        } else {
            StartupStatus {
                supported: true,
                enabled: false,
                command: None,
                message: None,
            }
        }
    }

    fn set_enabled(&self, enabled: bool, start_minimized: bool) -> Result<StartupStatus, String> {
        use windows::core::PCWSTR;
        use windows::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
            KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
        };

        let subkey = Self::to_wide_null(Self::RUN_SUBKEY);
        let name = Self::to_wide_null(Self::VALUE_NAME);
        let mut hkey = HKEY::default();
        // SAFETY: Standard per-user HKCU Run key mutation requiring zero admin privileges.
        let open_res = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                0,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            )
        };
        if open_res.is_err() {
            return Err(format!("Failed to open HKCU Run key: {open_res:?}"));
        }

        let res = if enabled {
            let exe = std::env::current_exe().map_err(|e| {
                unsafe {
                    let _ = RegCloseKey(hkey);
                }
                format!("Failed to locate current executable: {e}")
            })?;
            let cmd = format_startup_command(&exe, start_minimized);
            let wide = Self::to_wide_null(&cmd);
            let bytes =
                unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
            let s = unsafe { RegSetValueExW(hkey, PCWSTR(name.as_ptr()), 0, REG_SZ, Some(bytes)) };
            if s.is_ok() {
                Ok(cmd)
            } else {
                Err(format!("Failed to set startup entry: {s:?}"))
            }
        } else {
            let _ = unsafe { RegDeleteValueW(hkey, PCWSTR(name.as_ptr())) };
            Ok(String::new())
        };

        unsafe {
            let _ = RegCloseKey(hkey);
        }
        res.map(|cmd| StartupStatus {
            supported: true,
            enabled: enabled && !cmd.is_empty(),
            command: if enabled { Some(cmd) } else { None },
            message: None,
        })
    }
}

pub fn create_default_startup_manager() -> std::sync::Arc<dyn StartupManager> {
    #[cfg(windows)]
    {
        std::sync::Arc::new(WinStartupManager)
    }
    #[cfg(not(windows))]
    {
        std::sync::Arc::new(UnsupportedStartupManager)
    }
}

/// Probe whether an existing listener on `127.0.0.1:http_port` is genuinely a DualPad instance.
pub fn probe_existing_dualpad(http_port: u16) -> bool {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;

    let addr = SocketAddr::from(([127, 0, 0, 1], http_port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));
    let req = format!(
        "GET /api/info HTTP/1.1\r\nHost: 127.0.0.1:{http_port}\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut buf = Vec::with_capacity(1024);
    let _ = stream.read_to_end(&mut buf);
    let txt = String::from_utf8_lossy(&buf);
    txt.contains("\"app\":\"DualPad\"") || txt.contains("\"app\": \"DualPad\"")
}

/// Optional Windows single-instance named mutex guard.
pub struct SingleInstanceGuard {
    #[cfg(windows)]
    handle: windows::Win32::Foundation::HANDLE,
    pub already_running: bool,
}

#[cfg(windows)]
// SAFETY: Named mutex kernel handle is closed on Drop; no cross-thread unsynchronized access.
unsafe impl Send for SingleInstanceGuard {}

impl SingleInstanceGuard {
    pub fn acquire(name_suffix: &str) -> Self {
        #[cfg(windows)]
        {
            use windows::core::PCWSTR;
            use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
            use windows::Win32::System::Threading::CreateMutexW;

            let wide: Vec<u16> = format!("Local\\DualPad-{name_suffix}")
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: Null-terminated wide string passed to CreateMutexW.
            match unsafe { CreateMutexW(None, false, PCWSTR(wide.as_ptr())) } {
                Ok(h) => {
                    let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
                    Self {
                        handle: h,
                        already_running: already,
                    }
                }
                Err(_) => Self {
                    handle: windows::Win32::Foundation::HANDLE::default(),
                    already_running: false,
                },
            }
        }
        #[cfg(not(windows))]
        {
            let _ = name_suffix;
            Self {
                already_running: false,
            }
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        if !self.handle.is_invalid() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
}

/// Actions dispatched from the Windows system tray icon context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenDashboard,
    OpenTab(&'static str),
    ToggleStartup,
    ToggleMinimized,
    DisconnectAll,
    ExitApp,
}

#[cfg(windows)]
pub mod win_tray {
    use super::TrayAction;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, OnceLock};
    use tokio::sync::mpsc::UnboundedSender;
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
        DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, PostMessageW,
        PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
        TrackPopupMenu, TranslateMessage, HICON, MF_STRING, MSG, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
        TPM_RIGHTBUTTON, WM_APP, WM_COMMAND, WM_DESTROY, WM_LBUTTONDBLCLK, WM_RBUTTONUP, WNDCLASSW,
    };

    const WM_TRAY: u32 = WM_APP + 1;
    const TRAY_ICON_ID: u32 = 1001;
    const CMD_OPEN: usize = 10;
    const CMD_CONTROLLERS: usize = 11;
    const CMD_PROFILES: usize = 12;
    const CMD_DEVICES: usize = 13;
    const CMD_DIAG: usize = 14;
    const CMD_STARTUP: usize = 15;
    const CMD_MINIMIZED: usize = 16;
    const CMD_DISCONNECT_ALL: usize = 17;
    const CMD_EXIT: usize = 18;

    static TRAY_TX: OnceLock<UnboundedSender<TrayAction>> = OnceLock::new();
    static TASKBAR_CREATED_MSG: OnceLock<u32> = OnceLock::new();

    fn build_tray_icon() -> Option<HICON> {
        // Original 16x16 DualPad emerald/slate gamepad icon (AND mask all 0, XOR 16x16x1bpp? Use 32-bit DIB? CreateIcon uses 1bpp OR monochrome + color; simple crisp 1bpp mask + 4-byte aligned bitmap works cleanly).
        let w = 16i32;
        let h = 16i32;
        // All opaque except corners (0xFF = transparent in AND mask)
        let mut and_mask = [0u8; 32];
        and_mask[0] = 0b1100_0000;
        and_mask[1] = 0b0000_0011;
        and_mask[30] = 0b1100_0000;
        and_mask[31] = 0b0000_0011;
        // Simple high-contrast cyan/blue BGRA 16x16 pixels via 32bpp color plane
        let mut color = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                let border = x == 0 || x == 15 || y == 0 || y == 15;
                let dpad = (x == 4 && (5..=10).contains(&y)) || (y == 7 && (2..=6).contains(&x));
                let btns = (x == 11 && (y == 6 || y == 9)) || (y == 7 && (x == 10 || x == 12));
                if dpad || btns {
                    // Bright crisp white buttons
                    color[idx] = 255;
                    color[idx + 1] = 255;
                    color[idx + 2] = 255;
                    color[idx + 3] = 255;
                } else if border {
                    color[idx] = 230;
                    color[idx + 1] = 140;
                    color[idx + 2] = 30;
                    color[idx + 3] = 255;
                } else {
                    color[idx] = 180;
                    color[idx + 1] = 95;
                    color[idx + 2] = 18;
                    color[idx + 3] = 255;
                }
            }
        }
        // SAFETY: Buffers match 16x16 dimensions for 1bpp AND mask and 32bpp color plane.
        unsafe { CreateIcon(None, w, h, 1, 32, and_mask.as_ptr(), color.as_ptr()).ok() }
    }

    fn make_nid(hwnd: HWND, icon: HICON) -> NOTIFYICONDATAW {
        let mut tip = [0u16; 128];
        for (i, ch) in "DualPad v1.2 — 4-Player Gamepad Hub"
            .encode_utf16()
            .enumerate()
        {
            if i + 1 >= tip.len() {
                break;
            }
            tip[i] = ch;
        }
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: icon,
            szTip: tip,
            ..Default::default()
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let tc = TASKBAR_CREATED_MSG.get().copied().unwrap_or(0);
        if tc != 0 && msg == tc {
            if let Some(icon) = build_tray_icon() {
                let nid = make_nid(hwnd, icon);
                let _ = Shell_NotifyIconW(NIM_ADD, &nid);
                let _ = DestroyIcon(icon);
            }
            return LRESULT(0);
        }

        match msg {
            WM_TRAY => {
                let ev = (lparam.0 & 0xFFFF) as u32;
                if ev == WM_LBUTTONDBLCLK {
                    if let Some(tx) = TRAY_TX.get() {
                        let _ = tx.send(TrayAction::OpenDashboard);
                    }
                } else if ev == WM_RBUTTONUP {
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    if let Ok(menu) = CreatePopupMenu() {
                        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN, w!("Open DualPad"));
                        let _ = AppendMenuW(menu, MF_STRING, CMD_CONTROLLERS, w!("Controllers"));
                        let _ = AppendMenuW(menu, MF_STRING, CMD_PROFILES, w!("Game Profiles"));
                        let _ = AppendMenuW(menu, MF_STRING, CMD_DEVICES, w!("Windows Devices"));
                        let _ = AppendMenuW(menu, MF_STRING, CMD_DIAG, w!("Diagnostics"));
                        let _ = AppendMenuW(
                            menu,
                            MF_STRING,
                            CMD_STARTUP,
                            w!("Toggle Start with Windows"),
                        );
                        let _ = AppendMenuW(
                            menu,
                            MF_STRING,
                            CMD_MINIMIZED,
                            w!("Toggle Start Minimized"),
                        );
                        let _ = AppendMenuW(
                            menu,
                            MF_STRING,
                            CMD_DISCONNECT_ALL,
                            w!("Disconnect All Players"),
                        );
                        let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT, w!("Exit DualPad"));
                        let _ = SetForegroundWindow(hwnd);
                        let _ = TrackPopupMenu(
                            menu,
                            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
                            pt.x,
                            pt.y,
                            0,
                            hwnd,
                            None,
                        );
                        let _ = DestroyMenu(menu);
                    }
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                let cmd = wparam.0 & 0xFFFF;
                let action = match cmd {
                    CMD_OPEN => Some(TrayAction::OpenDashboard),
                    CMD_CONTROLLERS => Some(TrayAction::OpenTab("dashboard")),
                    CMD_PROFILES => Some(TrayAction::OpenTab("profiles")),
                    CMD_DEVICES => Some(TrayAction::OpenTab("devices")),
                    CMD_DIAG => Some(TrayAction::OpenTab("diagnostics")),
                    CMD_STARTUP => Some(TrayAction::ToggleStartup),
                    CMD_MINIMIZED => Some(TrayAction::ToggleMinimized),
                    CMD_DISCONNECT_ALL => Some(TrayAction::DisconnectAll),
                    CMD_EXIT => Some(TrayAction::ExitApp),
                    _ => None,
                };
                if let (Some(a), Some(tx)) = (action, TRAY_TX.get()) {
                    let _ = tx.send(a);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub struct TrayHandle {
        hwnd_raw: isize,
        stopped: Arc<AtomicBool>,
        join: Option<std::thread::JoinHandle<()>>,
    }

    impl TrayHandle {
        pub fn stop(&mut self) {
            if self.stopped.swap(true, Ordering::AcqRel) {
                return;
            }
            if self.hwnd_raw != 0 {
                // SAFETY: Posting WM_DESTROY to our own hidden tray window closes its message loop.
                unsafe {
                    let _ = PostMessageW(
                        HWND(self.hwnd_raw as *mut _),
                        WM_DESTROY,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }

    impl Drop for TrayHandle {
        fn drop(&mut self) {
            self.stop();
        }
    }

    pub fn spawn(tx: UnboundedSender<TrayAction>) -> Option<TrayHandle> {
        let _ = TRAY_TX.set(tx);
        let _ = TASKBAR_CREATED_MSG.set(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
        let (hwnd_tx, hwnd_rx) = std::sync::mpsc::channel::<isize>();
        let stopped = Arc::new(AtomicBool::new(false));
        let stop_clone = stopped.clone();

        let join = std::thread::Builder::new()
            .name("dualpad-tray".to_string())
            .spawn(move || {
                // SAFETY: Hidden window exclusively owned by this thread.
                unsafe {
                    let hinst = GetModuleHandleW(None).unwrap_or_default();
                    let cls = WNDCLASSW {
                        lpfnWndProc: Some(wnd_proc),
                        hInstance: hinst.into(),
                        lpszClassName: w!("DualPadTrayWnd"),
                        ..Default::default()
                    };
                    let _ = RegisterClassW(&cls);
                    let hwnd = match CreateWindowExW(
                        Default::default(),
                        w!("DualPadTrayWnd"),
                        w!("DualPad Tray"),
                        Default::default(),
                        0,
                        0,
                        0,
                        0,
                        None,
                        None,
                        hinst,
                        None,
                    ) {
                        Ok(h) => h,
                        Err(_) => {
                            let _ = hwnd_tx.send(0);
                            return;
                        }
                    };
                    let _ = hwnd_tx.send(hwnd.0 as isize);

                    let icon = build_tray_icon();
                    if let Some(ic) = icon {
                        let nid = make_nid(hwnd, ic);
                        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
                    }

                    let mut msg = MSG::default();
                    while !stop_clone.load(Ordering::Acquire)
                        && GetMessageW(&mut msg, None, 0, 0).as_bool()
                    {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }

                    let nid = NOTIFYICONDATAW {
                        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                        hWnd: hwnd,
                        uID: TRAY_ICON_ID,
                        ..Default::default()
                    };
                    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                    if let Some(ic) = icon {
                        let _ = DestroyIcon(ic);
                    }
                    let _ = DestroyWindow(hwnd);
                }
            })
            .ok()?;

        let hwnd_raw = hwnd_rx.recv().unwrap_or(0);
        Some(TrayHandle {
            hwnd_raw,
            stopped,
            join: Some(join),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_startup_paths_with_spaces() {
        let p = Path::new(r"C:\Users\Alice Smith\DualPad\dualpad-pc.exe");
        assert_eq!(
            format_startup_command(p, false),
            r#""C:\Users\Alice Smith\DualPad\dualpad-pc.exe""#
        );
        assert_eq!(
            format_startup_command(p, true),
            r#""C:\Users\Alice Smith\DualPad\dualpad-pc.exe" --minimized"#
        );
    }

    #[test]
    fn mock_startup_defaults_disabled_and_toggles_cleanly() {
        let m = MockStartupManager::new();
        assert!(!m.status().enabled);
        let on = m.set_enabled(true, true).unwrap();
        assert!(on.enabled);
        assert!(on.command.unwrap().contains("--minimized"));
        let off = m.set_enabled(false, false).unwrap();
        assert!(!off.enabled);
        assert!(off.command.is_none());
    }
}
