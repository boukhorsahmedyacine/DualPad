use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DetectedWindowsDevice {
    pub id: String,
    pub name: String,
    pub controller_type: String, // "xbox360" | "ds4" | "hid" | "unknown"
    pub dualpad_port: Option<u8>,
    pub windows_index: Option<u32>,
    pub xinput_user_index: Option<u32>,
    pub connected: bool,
    pub origin: String, // "virtual" | "physical" | "unknown"
    pub readiness: String,
    pub driver_status: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceScanSnapshot {
    pub supported: bool,
    pub platform: String,
    pub devices: Vec<DetectedWindowsDevice>,
    pub last_refresh_epoch_ms: u64,
    pub message: Option<String>,
}

pub trait DeviceScanner: Send + Sync {
    fn scan(&self) -> DeviceScanSnapshot;
    fn open_joy_cpl(&self) -> Result<(), String>;
    fn is_supported(&self) -> bool;
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Non-Windows placeholder that honestly reports unsupported platform status.
pub struct UnsupportedDeviceScanner;

impl DeviceScanner for UnsupportedDeviceScanner {
    fn scan(&self) -> DeviceScanSnapshot {
        DeviceScanSnapshot {
            supported: false,
            platform: std::env::consts::OS.to_string(),
            devices: Vec::new(),
            last_refresh_epoch_ms: now_ms(),
            message: Some(
                "Windows controller enumeration (XInput / SetupAPI / HID) is available on Windows hosts only."
                    .to_string(),
            ),
        }
    }

    fn open_joy_cpl(&self) -> Result<(), String> {
        Err("joy.cpl is only available on Windows".to_string())
    }

    fn is_supported(&self) -> bool {
        false
    }
}

/// Deterministic mock scanner for CI tests.
pub struct MockDeviceScanner {
    snapshot: Mutex<DeviceScanSnapshot>,
    joy_cpl_calls: Mutex<u32>,
}

impl MockDeviceScanner {
    pub fn new(devices: Vec<DetectedWindowsDevice>) -> Self {
        Self {
            snapshot: Mutex::new(DeviceScanSnapshot {
                supported: true,
                platform: "mock-windows".to_string(),
                devices,
                last_refresh_epoch_ms: now_ms(),
                message: None,
            }),
            joy_cpl_calls: Mutex::new(0),
        }
    }

    pub fn set_devices(&self, devices: Vec<DetectedWindowsDevice>) {
        let mut g = self.snapshot.lock().unwrap();
        g.devices = devices;
        g.last_refresh_epoch_ms = now_ms();
    }

    pub fn joy_cpl_calls(&self) -> u32 {
        *self.joy_cpl_calls.lock().unwrap()
    }
}

impl DeviceScanner for MockDeviceScanner {
    fn scan(&self) -> DeviceScanSnapshot {
        let mut g = self.snapshot.lock().unwrap();
        g.last_refresh_epoch_ms = now_ms();
        g.clone()
    }

    fn open_joy_cpl(&self) -> Result<(), String> {
        *self.joy_cpl_calls.lock().unwrap() += 1;
        Ok(())
    }

    fn is_supported(&self) -> bool {
        true
    }
}

/// Debounced wrapper preventing rapid controller state flips from thrashing SetupAPI/XInput.
pub struct CachedDeviceScanner {
    inner: Arc<dyn DeviceScanner>,
    min_interval: Duration,
    cache: Mutex<Option<(Instant, DeviceScanSnapshot)>>,
}

impl CachedDeviceScanner {
    pub fn new(inner: Arc<dyn DeviceScanner>, min_interval: Duration) -> Self {
        Self {
            inner,
            min_interval,
            cache: Mutex::new(None),
        }
    }

    pub fn scan_force(&self, force: bool) -> DeviceScanSnapshot {
        if !force {
            if let Some((at, ref snap)) = *self.cache.lock().unwrap() {
                if at.elapsed() < self.min_interval {
                    return snap.clone();
                }
            }
        }
        let fresh = self.inner.scan();
        *self.cache.lock().unwrap() = Some((Instant::now(), fresh.clone()));
        fresh
    }

    pub fn latest_cached(&self) -> Option<DeviceScanSnapshot> {
        self.cache.lock().unwrap().as_ref().map(|(_, s)| s.clone())
    }

    pub fn open_joy_cpl(&self) -> Result<(), String> {
        self.inner.open_joy_cpl()
    }

    pub fn is_supported(&self) -> bool {
        self.inner.is_supported()
    }
}

#[cfg(windows)]
pub struct WinDeviceScanner;

#[cfg(windows)]
impl DeviceScanner for WinDeviceScanner {
    fn scan(&self) -> DeviceScanSnapshot {
        use windows::Win32::Devices::DeviceAndDriverInstallation::{
            SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
            SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
            SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
        };
        use windows::Win32::Devices::HumanInterfaceDevice::HidD_GetHidGuid;
        use windows::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};

        let mut devices = Vec::new();
        let mut xinput_count = 0u32;

        // 1. Enumerate live XInput user slots 0..3.
        for user_idx in 0..4u32 {
            let mut state = XINPUT_STATE::default();
            // SAFETY: XInputGetState writes a plain XINPUT_STATE struct for indices 0..4.
            let status = unsafe { XInputGetState(user_idx, &mut state) };
            if status == 0 {
                xinput_count += 1;
                devices.push(DetectedWindowsDevice {
                    id: format!("xinput-{user_idx}"),
                    name: format!("XInput Controller #{}", user_idx + 1),
                    controller_type: "xbox360".to_string(),
                    dualpad_port: None,
                    windows_index: Some(user_idx),
                    xinput_user_index: Some(user_idx),
                    connected: true,
                    origin: "unknown".to_string(),
                    readiness: "ready".to_string(),
                    driver_status: "XInput active".to_string(),
                    error: None,
                });
            }
        }

        // 2. Enumerate present HID interfaces matching known Sony DS4 VID/PID or ViGEm XInput markers.
        // SAFETY: HidD_GetHidGuid and SetupAPI calls use properly aligned buffers and destroy dev_info.
        unsafe {
            let hid_guid = HidD_GetHidGuid();
            if let Ok(dev_info) = SetupDiGetClassDevsW(
                Some(&hid_guid),
                windows::core::PCWSTR::null(),
                None,
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            ) {
                let mut iface_data = SP_DEVICE_INTERFACE_DATA {
                    cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                    ..Default::default()
                };
                let mut idx = 0u32;
                let mut hid_gamepads = 0u32;
                while SetupDiEnumDeviceInterfaces(dev_info, None, &hid_guid, idx, &mut iface_data)
                    .is_ok()
                {
                    idx += 1;
                    let mut req_size = 0u32;
                    let _ = SetupDiGetDeviceInterfaceDetailW(
                        dev_info,
                        &iface_data,
                        None,
                        0,
                        Some(&mut req_size),
                        None,
                    );
                    if req_size == 0 || req_size > 4096 {
                        continue;
                    }
                    let words = (req_size as usize).div_ceil(std::mem::size_of::<u64>()) + 2;
                    let mut buf = vec![0u64; words];
                    let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
                    #[cfg(target_pointer_width = "64")]
                    {
                        (*detail).cbSize = 8;
                    }
                    #[cfg(target_pointer_width = "32")]
                    {
                        (*detail).cbSize = 6;
                    }
                    if SetupDiGetDeviceInterfaceDetailW(
                        dev_info,
                        &iface_data,
                        Some(detail),
                        req_size,
                        None,
                        None,
                    )
                    .is_ok()
                    {
                        let p = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
                        let mut len = 0usize;
                        while *p.add(len) != 0 && len < 512 {
                            len += 1;
                        }
                        let path = String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
                            .to_ascii_lowercase();
                        let is_ds4 = path.contains("vid_054c")
                            && (path.contains("pid_05c4") || path.contains("pid_09cc"));
                        if is_ds4 {
                            let pid_label = if path.contains("pid_09cc") {
                                "0x09CC"
                            } else {
                                "0x05C4"
                            };
                            devices.push(DetectedWindowsDevice {
                                id: format!("hid-ds4-{hid_gamepads}"),
                                name: format!("DualShock 4 HID ({pid_label})"),
                                controller_type: "ds4".to_string(),
                                dualpad_port: None,
                                windows_index: Some(hid_gamepads),
                                xinput_user_index: None,
                                connected: true,
                                origin: "unknown".to_string(),
                                readiness: "ready".to_string(),
                                driver_status: "HID interface present".to_string(),
                                error: None,
                            });
                            hid_gamepads += 1;
                        }
                    }
                }
                let _ = SetupDiDestroyDeviceInfoList(dev_info);
            }
        }

        let msg = if devices.is_empty() {
            Some("No XInput or DualShock 4 HID devices currently detected by Windows.".to_string())
        } else {
            Some(format!(
                "Detected {} controller interface(s) ({xinput_count} XInput). Note: game recognition may still vary by title.",
                devices.len()
            ))
        };

        DeviceScanSnapshot {
            supported: true,
            platform: "windows".to_string(),
            devices,
            last_refresh_epoch_ms: now_ms(),
            message: msg,
        }
    }

    fn open_joy_cpl(&self) -> Result<(), String> {
        std::process::Command::new("control.exe")
            .arg("joy.cpl")
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed to launch joy.cpl: {e}"))
    }

    fn is_supported(&self) -> bool {
        true
    }
}

pub fn create_default_scanner() -> Arc<dyn DeviceScanner> {
    #[cfg(windows)]
    {
        Arc::new(WinDeviceScanner)
    }
    #[cfg(not(windows))]
    {
        Arc::new(UnsupportedDeviceScanner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_scanner_and_debounce_work() {
        let mock = Arc::new(MockDeviceScanner::new(vec![DetectedWindowsDevice {
            id: "xinput-0".into(),
            name: "Xbox 360 Virtual".into(),
            controller_type: "xbox360".into(),
            dualpad_port: Some(1),
            windows_index: Some(0),
            xinput_user_index: Some(0),
            connected: true,
            origin: "virtual".into(),
            readiness: "ready".into(),
            driver_status: "ViGEmBus".into(),
            error: None,
        }]));
        let cached = CachedDeviceScanner::new(mock.clone(), Duration::from_secs(10));
        let s1 = cached.scan_force(false);
        assert_eq!(s1.devices.len(), 1);
        mock.set_devices(Vec::new());
        // Debounced call returns cached snapshot
        assert_eq!(cached.scan_force(false).devices.len(), 1);
        // Forced refresh sees update
        assert_eq!(cached.scan_force(true).devices.len(), 0);
        cached.open_joy_cpl().unwrap();
        assert_eq!(mock.joy_cpl_calls(), 1);
    }

    #[test]
    fn unsupported_scanner_reports_non_windows() {
        let s = UnsupportedDeviceScanner;
        assert!(!s.is_supported());
        assert!(!s.scan().supported);
        assert!(s.open_joy_cpl().is_err());
    }
}
