use serde::Serialize;

/// Standard Xbox 360 / XInput report layout (exact 12-byte match with ViGEmBus XUSB_REPORT)
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GamepadReport {
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub thumb_lx: i16,
    pub thumb_ly: i16,
    pub thumb_rx: i16,
    pub thumb_ry: i16,
}

#[cfg(windows)]
mod win_vigem {
    use super::GamepadReport;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::Mutex;
    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
        SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
        SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
    };
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE,
        INVALID_HANDLE_VALUE,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_NO_BUFFERING, FILE_FLAG_OVERLAPPED,
        FILE_FLAG_WRITE_THROUGH, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::{DeviceIoControl, GetOverlappedResult, OVERLAPPED};
    use windows::Win32::System::Threading::CreateEventW;

    // {96E42B22-F5E9-42F8-B043-ED0F932F014F}
    const GUID_DEVINTERFACE_BUSENUM_VIGEM: GUID = GUID::from_values(
        0x96E42B22,
        0xF5E9,
        0x42F8,
        [0xB0, 0x43, 0xED, 0x0F, 0x93, 0x2F, 0x01, 0x4F],
    );

    const fn ctl_code(device_type: u32, function: u32, method: u32, access: u32) -> u32 {
        (device_type << 16) | (access << 14) | (function << 2) | method
    }

    const FILE_DEVICE_BUS_EXTENDER: u32 = 0x2A;
    const METHOD_BUFFERED: u32 = 0;
    const FILE_READ_DATA: u32 = 1;
    const FILE_WRITE_DATA: u32 = 2;
    const IOCTL_VIGEM_BASE: u32 = 0x801;

    const IOCTL_VIGEM_PLUGIN_TARGET: u32 = ctl_code(
        FILE_DEVICE_BUS_EXTENDER,
        IOCTL_VIGEM_BASE + 0x000,
        METHOD_BUFFERED,
        FILE_WRITE_DATA,
    );
    const IOCTL_VIGEM_UNPLUG_TARGET: u32 = ctl_code(
        FILE_DEVICE_BUS_EXTENDER,
        IOCTL_VIGEM_BASE + 0x001,
        METHOD_BUFFERED,
        FILE_WRITE_DATA,
    );
    const IOCTL_VIGEM_CHECK_VERSION: u32 = ctl_code(
        FILE_DEVICE_BUS_EXTENDER,
        IOCTL_VIGEM_BASE + 0x002,
        METHOD_BUFFERED,
        FILE_WRITE_DATA,
    );
    const IOCTL_VIGEM_WAIT_DEVICE_READY: u32 = ctl_code(
        FILE_DEVICE_BUS_EXTENDER,
        IOCTL_VIGEM_BASE + 0x003,
        METHOD_BUFFERED,
        FILE_WRITE_DATA,
    );
    const IOCTL_XUSB_REQUEST_NOTIFICATION: u32 = ctl_code(
        FILE_DEVICE_BUS_EXTENDER,
        IOCTL_VIGEM_BASE + 0x200,
        METHOD_BUFFERED,
        FILE_READ_DATA | FILE_WRITE_DATA,
    );
    const IOCTL_XUSB_SUBMIT_REPORT: u32 = ctl_code(
        FILE_DEVICE_BUS_EXTENDER,
        IOCTL_VIGEM_BASE + 0x201,
        METHOD_BUFFERED,
        FILE_WRITE_DATA,
    );

    const VIGEM_COMMON_VERSION: u32 = 0x0001;
    const TARGET_XBOX360_WIRED: u32 = 0;

    #[repr(C)]
    struct VigemCheckVersion {
        size: u32,
        version: u32,
    }

    #[repr(C)]
    struct VigemPluginTarget {
        size: u32,
        serial_no: u32,
        target_type: u32,
        vendor_id: u16,
        product_id: u16,
    }

    #[repr(C)]
    struct VigemUnplugTarget {
        size: u32,
        serial_no: u32,
    }

    #[repr(C)]
    struct VigemWaitDeviceReady {
        size: u32,
        serial_no: u32,
    }

    #[repr(C)]
    struct XusbSubmitReport {
        size: u32,
        serial_no: u32,
        report: GamepadReport,
    }

    #[repr(C)]
    pub struct XusbRequestNotification {
        pub size: u32,
        pub serial_no: u32,
        pub large_motor: u8,
        pub small_motor: u8,
        pub led_number: u8,
    }

    /// Perform an overlapped DeviceIoControl call (matching official ViGEmClient.cpp)
    unsafe fn ioctl_overlapped(
        handle: HANDLE,
        code: u32,
        in_ptr: *const c_void,
        in_len: u32,
        out_ptr: Option<*mut c_void>,
        out_len: u32,
    ) -> Result<u32, String> {
        let ev = CreateEventW(None, false, false, PCWSTR::null())
            .map_err(|e| format!("CreateEventW failed: {}", e))?;
        let mut ov = OVERLAPPED {
            hEvent: ev,
            ..Default::default()
        };
        let mut transferred = 0u32;

        let res = DeviceIoControl(
            handle,
            code,
            Some(in_ptr),
            in_len,
            out_ptr,
            out_len,
            Some(&mut transferred),
            Some(&mut ov),
        );

        let final_res = if res.is_ok() {
            Ok(transferred)
        } else {
            let err = GetLastError();
            if err == ERROR_IO_PENDING {
                if GetOverlappedResult(handle, &ov, &mut transferred, true).is_ok() {
                    Ok(transferred)
                } else {
                    Err(format!("GetOverlappedResult failed: {:?}", GetLastError()))
                }
            } else {
                Err(format!("DeviceIoControl 0x{:X} failed: {:?}", code, err))
            }
        };

        let _ = CloseHandle(ev);
        final_res
    }

    pub struct VigemBus {
        handle: HANDLE,
        plugged: Mutex<[bool; 2]>,
    }

    unsafe impl Send for VigemBus {}
    unsafe impl Sync for VigemBus {}

    fn open_bus_handle() -> Result<HANDLE, String> {
        unsafe {
            let dev_info = SetupDiGetClassDevsW(
                Some(&GUID_DEVINTERFACE_BUSENUM_VIGEM),
                PCWSTR::null(),
                None,
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
            .map_err(|e| format!("SetupDiGetClassDevsW failed: {}", e))?;

            let mut iface_data = SP_DEVICE_INTERFACE_DATA {
                cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };

            let mut result_handle: Result<HANDLE, String> =
                Err("No ViGEmBus device interface found".to_string());

            let mut idx = 0u32;
            while SetupDiEnumDeviceInterfaces(
                dev_info,
                None,
                &GUID_DEVINTERFACE_BUSENUM_VIGEM,
                idx,
                &mut iface_data,
            )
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
                if req_size == 0 {
                    continue;
                }

                let mut buf = vec![0u8; req_size as usize + 16];
                let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
                #[cfg(target_pointer_width = "64")]
                {
                    (*detail).cbSize = 8;
                }
                #[cfg(target_pointer_width = "32")]
                {
                    (*detail).cbSize = 6;
                }

                if let Err(e) = SetupDiGetDeviceInterfaceDetailW(
                    dev_info,
                    &iface_data,
                    Some(detail),
                    req_size,
                    None,
                    None,
                ) {
                    result_handle = Err(format!("SetupDiGetDeviceInterfaceDetailW: {}", e));
                    continue;
                }

                let path_ptr = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
                let flags = FILE_ATTRIBUTE_NORMAL
                    | FILE_FLAG_NO_BUFFERING
                    | FILE_FLAG_WRITE_THROUGH
                    | FILE_FLAG_OVERLAPPED;

                match CreateFileW(
                    PCWSTR(path_ptr),
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    flags,
                    None,
                ) {
                    Ok(h) if h != INVALID_HANDLE_VALUE => {
                        let check = VigemCheckVersion {
                            size: size_of::<VigemCheckVersion>() as u32,
                            version: VIGEM_COMMON_VERSION,
                        };
                        match ioctl_overlapped(
                            h,
                            IOCTL_VIGEM_CHECK_VERSION,
                            &check as *const _ as *const c_void,
                            size_of::<VigemCheckVersion>() as u32,
                            None,
                            0,
                        ) {
                            Ok(_) => {
                                result_handle = Ok(h);
                                break;
                            }
                            Err(e) => {
                                let _ = CloseHandle(h);
                                result_handle = Err(format!("Version check failed: {}", e));
                            }
                        }
                    }
                    Ok(_) => {
                        result_handle = Err("CreateFileW returned INVALID_HANDLE_VALUE".to_string());
                    }
                    Err(e) => {
                        result_handle = Err(format!("CreateFileW failed: {}", e));
                    }
                }
            }

            let _ = SetupDiDestroyDeviceInfoList(dev_info);
            result_handle
        }
    }

    impl VigemBus {
        pub fn connect() -> Result<Self, String> {
            let handle = open_bus_handle()?;
            Ok(Self {
                handle,
                plugged: Mutex::new([false, false]),
            })
        }

        pub fn plug_in(&self, slot: usize) -> Result<(), String> {
            if slot >= 2 {
                return Err("Invalid player slot".to_string());
            }
            let mut guard = self.plugged.lock().unwrap();
            if guard[slot] {
                return Ok(());
            }
            let serial = (slot + 1) as u32;
            let plugin = VigemPluginTarget {
                size: size_of::<VigemPluginTarget>() as u32,
                serial_no: serial,
                target_type: TARGET_XBOX360_WIRED,
                vendor_id: 0x045E,
                product_id: 0x028E,
            };
            unsafe {
                ioctl_overlapped(
                    self.handle,
                    IOCTL_VIGEM_PLUGIN_TARGET,
                    &plugin as *const _ as *const c_void,
                    size_of::<VigemPluginTarget>() as u32,
                    None,
                    0,
                )
                .map_err(|e| format!("ViGEm plug_in P{} failed: {}", serial, e))?;

                let wait = VigemWaitDeviceReady {
                    size: size_of::<VigemWaitDeviceReady>() as u32,
                    serial_no: serial,
                };
                let _ = ioctl_overlapped(
                    self.handle,
                    IOCTL_VIGEM_WAIT_DEVICE_READY,
                    &wait as *const _ as *const c_void,
                    size_of::<VigemWaitDeviceReady>() as u32,
                    None,
                    0,
                );
            }
            guard[slot] = true;
            Ok(())
        }

        pub fn unplug(&self, slot: usize) {
            if slot >= 2 {
                return;
            }
            let mut guard = self.plugged.lock().unwrap();
            if !guard[slot] {
                return;
            }
            let serial = (slot + 1) as u32;
            let req = VigemUnplugTarget {
                size: size_of::<VigemUnplugTarget>() as u32,
                serial_no: serial,
            };
            unsafe {
                let _ = ioctl_overlapped(
                    self.handle,
                    IOCTL_VIGEM_UNPLUG_TARGET,
                    &req as *const _ as *const c_void,
                    size_of::<VigemUnplugTarget>() as u32,
                    None,
                    0,
                );
            }
            guard[slot] = false;
        }

        pub fn is_plugged(&self, slot: usize) -> bool {
            self.plugged
                .lock()
                .map(|g| g.get(slot).copied().unwrap_or(false))
                .unwrap_or(false)
        }

        pub fn submit_report(&self, slot: usize, report: GamepadReport) -> Result<(), String> {
            if slot >= 2 || !self.is_plugged(slot) {
                return Ok(());
            }
            let serial = (slot + 1) as u32;
            let submit = XusbSubmitReport {
                size: size_of::<XusbSubmitReport>() as u32,
                serial_no: serial,
                report,
            };
            unsafe {
                ioctl_overlapped(
                    self.handle,
                    IOCTL_XUSB_SUBMIT_REPORT,
                    &submit as *const _ as *const c_void,
                    size_of::<XusbSubmitReport>() as u32,
                    None,
                    0,
                )
                .map_err(|e| format!("submit_report failed: {}", e))?;
            }
            Ok(())
        }

        pub fn wait_rumble_once(&self, slot: usize) -> Option<(u8, u8)> {
            if slot >= 2 || !self.is_plugged(slot) {
                return None;
            }
            let serial = (slot + 1) as u32;
            let mut notif = XusbRequestNotification {
                size: size_of::<XusbRequestNotification>() as u32,
                serial_no: serial,
                large_motor: 0,
                small_motor: 0,
                led_number: 0,
            };
            unsafe {
                if ioctl_overlapped(
                    self.handle,
                    IOCTL_XUSB_REQUEST_NOTIFICATION,
                    &notif as *const _ as *const c_void,
                    size_of::<XusbRequestNotification>() as u32,
                    Some(&mut notif as *mut _ as *mut c_void),
                    size_of::<XusbRequestNotification>() as u32,
                )
                .is_ok()
                {
                    return Some((notif.large_motor, notif.small_motor));
                }
            }
            None
        }
    }

    impl Drop for VigemBus {
        fn drop(&mut self) {
            self.unplug(0);
            self.unplug(1);
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(windows)]
pub use win_vigem::VigemBus;
