use serde::Serialize;
#[cfg(windows)]
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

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

const _: () = assert!(std::mem::size_of::<GamepadReport>() == 12);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DriverState {
    Unavailable(String),
    Initializing,
    Ready,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ControllerReadyState {
    Unplugged,
    Initializing,
    Ready,
    Error(String),
}

pub type RumbleCallback = Arc<dyn Fn(usize, u8, u8) + Send + Sync>;
pub type SlotStateCallback = Arc<dyn Fn(usize, ControllerReadyState) + Send + Sync>;

pub trait GamepadOutput: Send + Sync {
    fn is_available(&self) -> bool;
    fn driver_state(&self) -> DriverState;
    fn slot_state(&self, slot: usize) -> ControllerReadyState;
    fn is_plugged(&self, slot: usize) -> bool;
    fn plug_in(&self, slot: usize) -> Result<(), String>;
    fn unplug(&self, slot: usize) -> Result<(), String>;
    fn submit_report(&self, slot: usize, report: GamepadReport) -> Result<(), String>;
    fn set_rumble_callback(&self, cb: RumbleCallback);
    fn set_slot_state_callback(&self, cb: SlotStateCallback);
    fn shutdown(&self);
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy)]
enum WorkerCmd {
    PlugIn,
    Unplug,
    Shutdown,
}

#[cfg(windows)]
#[derive(Default)]
struct WorkerQueue {
    cmds: VecDeque<WorkerCmd>,
    latest_report: Option<GamepadReport>,
    shutdown: bool,
}

/// Non-Windows placeholder so portable server logic, protocol tests, and CI compile cleanly
/// without falsely claiming ViGEmBus hardware support.
pub struct UnsupportedVigemManager {
    reason: String,
}

impl UnsupportedVigemManager {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl GamepadOutput for UnsupportedVigemManager {
    fn is_available(&self) -> bool {
        false
    }

    fn driver_state(&self) -> DriverState {
        DriverState::Unavailable(self.reason.clone())
    }

    fn slot_state(&self, _slot: usize) -> ControllerReadyState {
        ControllerReadyState::Unplugged
    }

    fn is_plugged(&self, _slot: usize) -> bool {
        false
    }

    fn plug_in(&self, _slot: usize) -> Result<(), String> {
        Err(self.reason.clone())
    }

    fn unplug(&self, _slot: usize) -> Result<(), String> {
        Ok(())
    }

    fn submit_report(&self, _slot: usize, _report: GamepadReport) -> Result<(), String> {
        Err(self.reason.clone())
    }

    fn set_rumble_callback(&self, _cb: RumbleCallback) {}

    fn set_slot_state_callback(&self, _cb: SlotStateCallback) {}

    fn shutdown(&self) {}
}

/// Deterministic mock backend for automated unit and integration tests.
pub struct MockVigemManager {
    available: bool,
    inner: Mutex<MockInner>,
    rumble_cb: Mutex<Option<RumbleCallback>>,
    state_cb: Mutex<Option<SlotStateCallback>>,
}

struct MockInner {
    driver_state: DriverState,
    plugged: [bool; 2],
    slot_states: [ControllerReadyState; 2],
    reports: [Vec<GamepadReport>; 2],
    plug_count: [u32; 2],
    unplug_count: [u32; 2],
    fail_plug: Option<String>,
    fail_report: Option<String>,
    plug_delay: std::time::Duration,
}

impl MockVigemManager {
    pub fn new(available: bool) -> Self {
        let driver_state = if available {
            DriverState::Ready
        } else {
            DriverState::Unavailable("Mock ViGEm unavailable".to_string())
        };
        Self {
            available,
            inner: Mutex::new(MockInner {
                driver_state,
                plugged: [false, false],
                slot_states: [
                    ControllerReadyState::Unplugged,
                    ControllerReadyState::Unplugged,
                ],
                reports: [Vec::new(), Vec::new()],
                plug_count: [0, 0],
                unplug_count: [0, 0],
                fail_plug: None,
                fail_report: None,
                plug_delay: std::time::Duration::ZERO,
            }),
            rumble_cb: Mutex::new(None),
            state_cb: Mutex::new(None),
        }
    }

    pub fn set_fail_plug(&self, err: Option<String>) {
        self.inner.lock().unwrap().fail_plug = err;
    }

    pub fn set_fail_report(&self, err: Option<String>) {
        self.inner.lock().unwrap().fail_report = err;
    }

    pub fn set_plug_delay(&self, delay: std::time::Duration) {
        self.inner.lock().unwrap().plug_delay = delay;
    }

    pub fn last_report(&self, slot: usize) -> Option<GamepadReport> {
        self.inner.lock().unwrap().reports[slot].last().copied()
    }

    pub fn report_count(&self, slot: usize) -> usize {
        self.inner.lock().unwrap().reports[slot].len()
    }

    pub fn plug_unplug_counts(&self, slot: usize) -> (u32, u32) {
        let g = self.inner.lock().unwrap();
        (g.plug_count[slot], g.unplug_count[slot])
    }

    pub fn inject_rumble(&self, slot: usize, large: u8, small: u8) {
        if let Some(cb) = self.rumble_cb.lock().unwrap().clone() {
            cb(slot, large, small);
        }
    }
}

impl GamepadOutput for MockVigemManager {
    fn is_available(&self) -> bool {
        self.available
    }

    fn driver_state(&self) -> DriverState {
        self.inner.lock().unwrap().driver_state.clone()
    }

    fn slot_state(&self, slot: usize) -> ControllerReadyState {
        self.inner
            .lock()
            .unwrap()
            .slot_states
            .get(slot)
            .cloned()
            .unwrap_or(ControllerReadyState::Unplugged)
    }

    fn is_plugged(&self, slot: usize) -> bool {
        self.inner
            .lock()
            .unwrap()
            .plugged
            .get(slot)
            .copied()
            .unwrap_or(false)
    }

    fn plug_in(&self, slot: usize) -> Result<(), String> {
        if slot >= 2 {
            return Err("Invalid slot".to_string());
        }
        let delay = self.inner.lock().unwrap().plug_delay;
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        let mut g = self.inner.lock().unwrap();
        if let Some(err) = g.fail_plug.clone() {
            g.slot_states[slot] = ControllerReadyState::Error(err.clone());
            g.driver_state = DriverState::Error(err.clone());
            let cb = self.state_cb.lock().unwrap().clone();
            drop(g);
            if let Some(cb) = cb {
                cb(slot, ControllerReadyState::Error(err.clone()));
            }
            return Err(err);
        }
        if !g.plugged[slot] {
            g.plugged[slot] = true;
            g.plug_count[slot] += 1;
        }
        g.slot_states[slot] = ControllerReadyState::Ready;
        let cb = self.state_cb.lock().unwrap().clone();
        drop(g);
        if let Some(cb) = cb {
            cb(slot, ControllerReadyState::Ready);
        }
        Ok(())
    }

    fn unplug(&self, slot: usize) -> Result<(), String> {
        if slot >= 2 {
            return Ok(());
        }
        let mut g = self.inner.lock().unwrap();
        if g.plugged[slot] {
            g.plugged[slot] = false;
            g.unplug_count[slot] += 1;
        }
        g.slot_states[slot] = ControllerReadyState::Unplugged;
        let cb = self.state_cb.lock().unwrap().clone();
        drop(g);
        if let Some(cb) = cb {
            cb(slot, ControllerReadyState::Unplugged);
        }
        Ok(())
    }

    fn submit_report(&self, slot: usize, report: GamepadReport) -> Result<(), String> {
        if slot >= 2 {
            return Ok(());
        }
        let mut g = self.inner.lock().unwrap();
        if let Some(err) = g.fail_report.clone() {
            g.slot_states[slot] = ControllerReadyState::Error(err.clone());
            let cb = self.state_cb.lock().unwrap().clone();
            drop(g);
            if let Some(cb) = cb {
                cb(slot, ControllerReadyState::Error(err.clone()));
            }
            return Err(err);
        }
        if !g.plugged[slot] {
            return Ok(());
        }
        g.reports[slot].push(report);
        Ok(())
    }

    fn set_rumble_callback(&self, cb: RumbleCallback) {
        *self.rumble_cb.lock().unwrap() = Some(cb);
    }

    fn set_slot_state_callback(&self, cb: SlotStateCallback) {
        *self.state_cb.lock().unwrap() = Some(cb);
    }

    fn shutdown(&self) {
        let _ = self.unplug(0);
        let _ = self.unplug(1);
    }
}

#[cfg(windows)]
mod win_vigem {
    use super::{
        ControllerReadyState, DriverState, GamepadOutput, GamepadReport, RumbleCallback,
        SlotStateCallback, WorkerCmd, WorkerQueue,
    };
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread::JoinHandle;
    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
        SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
        SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
    };
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_IO_PENDING, ERROR_OPERATION_ABORTED, GENERIC_READ,
        GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_NO_BUFFERING, FILE_FLAG_OVERLAPPED,
        FILE_FLAG_WRITE_THROUGH, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
    use windows::Win32::System::IO::{
        CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED,
    };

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
        IOCTL_VIGEM_BASE,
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
    struct XusbRequestNotification {
        size: u32,
        serial_no: u32,
        large_motor: u8,
        small_motor: u8,
        led_number: u8,
    }

    const _: () = assert!(size_of::<VigemCheckVersion>() == 8);
    const _: () = assert!(size_of::<VigemPluginTarget>() == 16);
    const _: () = assert!(size_of::<VigemUnplugTarget>() == 8);
    const _: () = assert!(size_of::<VigemWaitDeviceReady>() == 8);
    const _: () = assert!(size_of::<XusbSubmitReport>() == 20);
    const _: () = assert!(size_of::<XusbRequestNotification>() == 12);

    struct SendHandle(HANDLE);
    // SAFETY: Kernel file handles opened with FILE_FLAG_OVERLAPPED are process-wide and safe to
    // transfer across threads when each I/O operation uses its own OVERLAPPED and event object.
    unsafe impl Send for SendHandle {}
    // SAFETY: Concurrent overlapped DeviceIoControl calls with distinct OVERLAPPED structs are
    // supported by Windows on handles opened with FILE_FLAG_OVERLAPPED.
    unsafe impl Sync for SendHandle {}

    impl Drop for SendHandle {
        fn drop(&mut self) {
            // SAFETY: Handle is exclusively owned by SendHandle and closed once on drop.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    /// Reusable manual-reset Win32 event for overlapped I/O (avoids kernel handle churn per report).
    struct ManualResetEvent(HANDLE);

    impl ManualResetEvent {
        fn new() -> Result<Self, String> {
            // SAFETY: Creating an unnamed manual-reset initially non-signaled event.
            let h = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
                .map_err(|e| format!("CreateEventW failed: {e}"))?;
            Ok(Self(h))
        }

        fn reset(&self) -> Result<(), String> {
            // SAFETY: `self.0` is a valid event handle owned by `ManualResetEvent`.
            unsafe { ResetEvent(self.0) }.map_err(|e| format!("ResetEvent failed: {e}"))
        }
    }

    impl Drop for ManualResetEvent {
        fn drop(&mut self) {
            // SAFETY: `self.0` is uniquely owned and closed once.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    /// Execute an overlapped IOCTL with optional cancellation/timeout support.
    ///
    /// # Safety
    /// `in_ptr` must be valid for reads of `in_len` bytes, and if `out_ptr` is `Some`, it must be
    /// valid for writes of `out_len` bytes until the kernel I/O completes or is canceled below.
    #[allow(clippy::too_many_arguments)]
    unsafe fn ioctl_overlapped_cancellable(
        handle: HANDLE,
        ev: &ManualResetEvent,
        code: u32,
        in_ptr: *const c_void,
        in_len: u32,
        out_ptr: Option<*mut c_void>,
        out_len: u32,
        stop: Option<&AtomicBool>,
        timeout_ms: u32,
    ) -> Result<Option<u32>, String> {
        ev.reset()?;
        let mut ov = OVERLAPPED {
            hEvent: ev.0,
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

        if res.is_ok() {
            return Ok(Some(transferred));
        }

        let err = GetLastError();
        if err != ERROR_IO_PENDING {
            if err == ERROR_OPERATION_ABORTED {
                return Ok(None);
            }
            return Err(format!("DeviceIoControl 0x{code:X} failed: {err:?}"));
        }

        let mut waited_ms = 0u32;
        loop {
            if stop.map(|s| s.load(Ordering::Acquire)).unwrap_or(false) {
                let _ = CancelIoEx(handle, Some(&ov));
                let _ = GetOverlappedResult(handle, &ov, &mut transferred, true);
                return Ok(None);
            }
            let slice = if stop.is_some() {
                100u32
            } else {
                timeout_ms.min(5000)
            };
            match WaitForSingleObject(ev.0, slice) {
                WAIT_OBJECT_0 => {
                    if GetOverlappedResult(handle, &ov, &mut transferred, false).is_ok() {
                        return Ok(Some(transferred));
                    }
                    let done_err = GetLastError();
                    if done_err == ERROR_OPERATION_ABORTED {
                        return Ok(None);
                    }
                    return Err(format!("GetOverlappedResult failed: {done_err:?}"));
                }
                WAIT_TIMEOUT => {
                    waited_ms = waited_ms.saturating_add(slice);
                    if timeout_ms > 0 && waited_ms >= timeout_ms {
                        let _ = CancelIoEx(handle, Some(&ov));
                        let _ = GetOverlappedResult(handle, &ov, &mut transferred, true);
                        return Err(format!("IOCTL 0x{code:X} timed out after {timeout_ms}ms"));
                    }
                }
                other => {
                    let _ = CancelIoEx(handle, Some(&ov));
                    let _ = GetOverlappedResult(handle, &ov, &mut transferred, true);
                    return Err(format!("WaitForSingleObject returned {other:?}"));
                }
            }
        }
    }

    fn open_bus_handle() -> Result<HANDLE, String> {
        // SAFETY: All SetupAPI buffers are properly aligned and freed before returning.
        unsafe {
            let dev_info = SetupDiGetClassDevsW(
                Some(&GUID_DEVINTERFACE_BUSENUM_VIGEM),
                PCWSTR::null(),
                None,
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
            .map_err(|e| format!("SetupDiGetClassDevsW failed: {e}"))?;

            let mut iface_data = SP_DEVICE_INTERFACE_DATA {
                cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };

            let mut result_handle: Result<HANDLE, String> =
                Err("No ViGEmBus device interface found".to_string());
            let ev = match ManualResetEvent::new() {
                Ok(e) => e,
                Err(e) => {
                    let _ = SetupDiDestroyDeviceInfoList(dev_info);
                    return Err(e);
                }
            };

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

                // Allocate aligned storage (u64 alignment >= align_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>()).
                let words = (req_size as usize).div_ceil(size_of::<u64>()) + 2;
                let mut aligned_buf: Vec<u64> = vec![0u64; words];
                let detail = aligned_buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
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
                    result_handle = Err(format!("SetupDiGetDeviceInterfaceDetailW: {e}"));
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
                        match ioctl_overlapped_cancellable(
                            h,
                            &ev,
                            IOCTL_VIGEM_CHECK_VERSION,
                            &check as *const _ as *const c_void,
                            size_of::<VigemCheckVersion>() as u32,
                            None,
                            0,
                            None,
                            2000,
                        ) {
                            Ok(Some(_)) => {
                                result_handle = Ok(h);
                                break;
                            }
                            Ok(None) => {
                                let _ = CloseHandle(h);
                                result_handle = Err("Version check canceled".to_string());
                            }
                            Err(e) => {
                                let _ = CloseHandle(h);
                                result_handle = Err(format!("Version check failed: {e}"));
                            }
                        }
                    }
                    Ok(_) => {
                        result_handle =
                            Err("CreateFileW returned INVALID_HANDLE_VALUE".to_string());
                    }
                    Err(e) => {
                        result_handle = Err(format!("CreateFileW failed: {e}"));
                    }
                }
            }

            let _ = SetupDiDestroyDeviceInfoList(dev_info);
            result_handle
        }
    }

    struct SlotControl {
        queue: Arc<(Mutex<WorkerQueue>, Condvar)>,
        plugged: Arc<AtomicBool>,
        stop_rumble: Arc<AtomicBool>,
        state: Arc<Mutex<ControllerReadyState>>,
        worker_join: Mutex<Option<JoinHandle<()>>>,
        rumble_join: Mutex<Option<JoinHandle<()>>>,
    }

    pub struct WinVigemManager {
        handle: Arc<SendHandle>,
        driver_state: Arc<Mutex<DriverState>>,
        slots: [SlotControl; 2],
        rumble_cb: Arc<Mutex<Option<RumbleCallback>>>,
        state_cb: Arc<Mutex<Option<SlotStateCallback>>>,
        shutdown_done: AtomicBool,
    }

    impl WinVigemManager {
        pub fn connect() -> Result<Self, String> {
            let handle = Arc::new(SendHandle(open_bus_handle()?));
            let driver_state = Arc::new(Mutex::new(DriverState::Ready));
            let rumble_cb: Arc<Mutex<Option<RumbleCallback>>> = Arc::new(Mutex::new(None));
            let state_cb: Arc<Mutex<Option<SlotStateCallback>>> = Arc::new(Mutex::new(None));

            let make_slot = |slot_idx: usize| {
                let queue = Arc::new((Mutex::new(WorkerQueue::default()), Condvar::new()));
                let plugged = Arc::new(AtomicBool::new(false));
                let stop_rumble = Arc::new(AtomicBool::new(false));
                let state = Arc::new(Mutex::new(ControllerReadyState::Unplugged));

                let q_clone = queue.clone();
                let h_clone = handle.clone();
                let p_clone = plugged.clone();
                let s_clone = state.clone();
                let ds_clone = driver_state.clone();
                let scb_clone = state_cb.clone();
                let rcb_clone = rumble_cb.clone();
                let sr_clone = stop_rumble.clone();

                let set_state = {
                    let s = s_clone.clone();
                    let cb = scb_clone.clone();
                    move |new_state: ControllerReadyState| {
                        *s.lock().unwrap() = new_state.clone();
                        if let Some(f) = cb.lock().unwrap().clone() {
                            f(slot_idx, new_state);
                        }
                    }
                };

                let rumble_handle = handle.clone();
                let rumble_plugged = plugged.clone();
                let rumble_stop = stop_rumble.clone();
                let rumble_join = std::thread::Builder::new()
                    .name(format!("vigem-rumble-p{}", slot_idx + 1))
                    .spawn(move || {
                        let Ok(ev) = ManualResetEvent::new() else {
                            return;
                        };
                        let serial = (slot_idx + 1) as u32;
                        while !rumble_stop.load(Ordering::Acquire) {
                            if !rumble_plugged.load(Ordering::Acquire) {
                                std::thread::sleep(std::time::Duration::from_millis(80));
                                continue;
                            }
                            let mut notif = XusbRequestNotification {
                                size: size_of::<XusbRequestNotification>() as u32,
                                serial_no: serial,
                                large_motor: 0,
                                small_motor: 0,
                                led_number: 0,
                            };
                            // SAFETY: `notif` lives on this stack frame until the IOCTL completes or is canceled.
                            let res = unsafe {
                                ioctl_overlapped_cancellable(
                                    rumble_handle.0,
                                    &ev,
                                    IOCTL_XUSB_REQUEST_NOTIFICATION,
                                    &notif as *const _ as *const c_void,
                                    size_of::<XusbRequestNotification>() as u32,
                                    Some(&mut notif as *mut _ as *mut c_void),
                                    size_of::<XusbRequestNotification>() as u32,
                                    Some(&rumble_stop),
                                    0,
                                )
                            };
                            match res {
                                Ok(Some(_)) => {
                                    if let Some(cb) = rcb_clone.lock().unwrap().clone() {
                                        cb(slot_idx, notif.large_motor, notif.small_motor);
                                    }
                                }
                                Ok(None) => break,
                                Err(_) => {
                                    std::thread::sleep(std::time::Duration::from_millis(150));
                                }
                            }
                        }
                    })
                    .ok();

                let worker_join = std::thread::Builder::new()
                    .name(format!("vigem-worker-p{}", slot_idx + 1))
                    .spawn(move || {
                        let Ok(ev) = ManualResetEvent::new() else {
                            set_state(ControllerReadyState::Error(
                                "Failed to allocate worker event handle".to_string(),
                            ));
                            return;
                        };
                        let serial = (slot_idx + 1) as u32;
                        let (lock, cvar) = &*q_clone;
                        loop {
                            let (cmd, report) = {
                                let mut g = lock.lock().unwrap();
                                while g.cmds.is_empty() && g.latest_report.is_none() && !g.shutdown
                                {
                                    g = cvar.wait(g).unwrap();
                                }
                                if let Some(cmd) = g.cmds.pop_front() {
                                    (Some(cmd), None)
                                } else if let Some(rep) = g.latest_report.take() {
                                    (None, Some(rep))
                                } else if g.shutdown {
                                    (Some(WorkerCmd::Shutdown), None)
                                } else {
                                    (None, None)
                                }
                            };

                            if let Some(c) = cmd {
                                match c {
                                    WorkerCmd::PlugIn => {
                                        if p_clone.load(Ordering::Acquire) {
                                            set_state(ControllerReadyState::Ready);
                                            continue;
                                        }
                                        set_state(ControllerReadyState::Initializing);
                                        let plugin = VigemPluginTarget {
                                            size: size_of::<VigemPluginTarget>() as u32,
                                            serial_no: serial,
                                            target_type: TARGET_XBOX360_WIRED,
                                            vendor_id: 0x045E,
                                            product_id: 0x028E,
                                        };
                                        // SAFETY: `plugin` stays alive until overlapped IOCTL returns.
                                        let res = unsafe {
                                            ioctl_overlapped_cancellable(
                                                h_clone.0,
                                                &ev,
                                                IOCTL_VIGEM_PLUGIN_TARGET,
                                                &plugin as *const _ as *const c_void,
                                                size_of::<VigemPluginTarget>() as u32,
                                                None,
                                                0,
                                                None,
                                                5000,
                                            )
                                        };
                                        match res {
                                            Ok(Some(_)) => {
                                                let wait = VigemWaitDeviceReady {
                                                    size: size_of::<VigemWaitDeviceReady>() as u32,
                                                    serial_no: serial,
                                                };
                                                // SAFETY: `wait` stays alive until overlapped IOCTL returns.
                                                let wres = unsafe {
                                                    ioctl_overlapped_cancellable(
                                                        h_clone.0,
                                                        &ev,
                                                        IOCTL_VIGEM_WAIT_DEVICE_READY,
                                                        &wait as *const _ as *const c_void,
                                                        size_of::<VigemWaitDeviceReady>() as u32,
                                                        None,
                                                        0,
                                                        None,
                                                        5000,
                                                    )
                                                };
                                                if let Err(e) = wres {
                                                    // Attempt rollback unplug so no half-initialized device lingers.
                                                    let req = VigemUnplugTarget {
                                                        size: size_of::<VigemUnplugTarget>() as u32,
                                                        serial_no: serial,
                                                    };
                                                    // SAFETY: `req` lives until IOCTL finishes.
                                                    unsafe {
                                                        let _ = ioctl_overlapped_cancellable(
                                                            h_clone.0,
                                                            &ev,
                                                            IOCTL_VIGEM_UNPLUG_TARGET,
                                                            &req as *const _ as *const c_void,
                                                            size_of::<VigemUnplugTarget>() as u32,
                                                            None,
                                                            0,
                                                            None,
                                                            2000,
                                                        );
                                                    }
                                                    let msg = format!(
                                                        "ViGEm P{serial} readiness failed: {e}"
                                                    );
                                                    *ds_clone.lock().unwrap() =
                                                        DriverState::Error(msg.clone());
                                                    set_state(ControllerReadyState::Error(msg));
                                                } else {
                                                    p_clone.store(true, Ordering::Release);
                                                    *ds_clone.lock().unwrap() = DriverState::Ready;
                                                    set_state(ControllerReadyState::Ready);
                                                }
                                            }
                                            Ok(None) | Err(_) => {
                                                let msg = match res {
                                                    Err(e) => {
                                                        format!(
                                                            "ViGEm P{serial} plug-in failed: {e}"
                                                        )
                                                    }
                                                    _ => {
                                                        format!("ViGEm P{serial} plug-in canceled")
                                                    }
                                                };
                                                *ds_clone.lock().unwrap() =
                                                    DriverState::Error(msg.clone());
                                                set_state(ControllerReadyState::Error(msg));
                                            }
                                        }
                                    }
                                    WorkerCmd::Unplug => {
                                        if p_clone.load(Ordering::Acquire) {
                                            let req = VigemUnplugTarget {
                                                size: size_of::<VigemUnplugTarget>() as u32,
                                                serial_no: serial,
                                            };
                                            // SAFETY: `req` stays alive until overlapped IOCTL returns.
                                            let _ = unsafe {
                                                ioctl_overlapped_cancellable(
                                                    h_clone.0,
                                                    &ev,
                                                    IOCTL_VIGEM_UNPLUG_TARGET,
                                                    &req as *const _ as *const c_void,
                                                    size_of::<VigemUnplugTarget>() as u32,
                                                    None,
                                                    0,
                                                    None,
                                                    2000,
                                                )
                                            };
                                            p_clone.store(false, Ordering::Release);
                                        }
                                        set_state(ControllerReadyState::Unplugged);
                                    }
                                    WorkerCmd::Shutdown => {
                                        sr_clone.store(true, Ordering::Release);
                                        if p_clone.load(Ordering::Acquire) {
                                            let req = VigemUnplugTarget {
                                                size: size_of::<VigemUnplugTarget>() as u32,
                                                serial_no: serial,
                                            };
                                            // SAFETY: `req` stays alive until overlapped IOCTL returns.
                                            let _ = unsafe {
                                                ioctl_overlapped_cancellable(
                                                    h_clone.0,
                                                    &ev,
                                                    IOCTL_VIGEM_UNPLUG_TARGET,
                                                    &req as *const _ as *const c_void,
                                                    size_of::<VigemUnplugTarget>() as u32,
                                                    None,
                                                    0,
                                                    None,
                                                    2000,
                                                )
                                            };
                                            p_clone.store(false, Ordering::Release);
                                        }
                                        set_state(ControllerReadyState::Unplugged);
                                        break;
                                    }
                                }
                            } else if let Some(rep) = report {
                                if !p_clone.load(Ordering::Acquire) {
                                    continue;
                                }
                                let submit = XusbSubmitReport {
                                    size: size_of::<XusbSubmitReport>() as u32,
                                    serial_no: serial,
                                    report: rep,
                                };
                                // SAFETY: `submit` stays alive until overlapped IOCTL returns.
                                let res = unsafe {
                                    ioctl_overlapped_cancellable(
                                        h_clone.0,
                                        &ev,
                                        IOCTL_XUSB_SUBMIT_REPORT,
                                        &submit as *const _ as *const c_void,
                                        size_of::<XusbSubmitReport>() as u32,
                                        None,
                                        0,
                                        None,
                                        1000,
                                    )
                                };
                                if let Err(e) = res {
                                    let msg = format!("ViGEm P{serial} report error: {e}");
                                    *ds_clone.lock().unwrap() = DriverState::Error(msg.clone());
                                    set_state(ControllerReadyState::Error(msg));
                                }
                            }
                        }
                    })
                    .ok();

                SlotControl {
                    queue,
                    plugged,
                    stop_rumble,
                    state,
                    worker_join: Mutex::new(worker_join),
                    rumble_join: Mutex::new(rumble_join),
                }
            };

            let slots = [make_slot(0), make_slot(1)];
            Ok(Self {
                handle,
                driver_state,
                slots,
                rumble_cb,
                state_cb,
                shutdown_done: AtomicBool::new(false),
            })
        }
    }

    impl GamepadOutput for WinVigemManager {
        fn is_available(&self) -> bool {
            true
        }

        fn driver_state(&self) -> DriverState {
            self.driver_state.lock().unwrap().clone()
        }

        fn slot_state(&self, slot: usize) -> ControllerReadyState {
            self.slots
                .get(slot)
                .map(|s| s.state.lock().unwrap().clone())
                .unwrap_or(ControllerReadyState::Unplugged)
        }

        fn is_plugged(&self, slot: usize) -> bool {
            self.slots
                .get(slot)
                .map(|s| s.plugged.load(Ordering::Acquire))
                .unwrap_or(false)
        }

        fn plug_in(&self, slot: usize) -> Result<(), String> {
            let Some(sc) = self.slots.get(slot) else {
                return Err("Invalid player slot".to_string());
            };
            let (lock, cvar) = &*sc.queue;
            let mut g = lock.lock().unwrap();
            if g.shutdown {
                return Err("ViGEm manager is shutting down".to_string());
            }
            if g.cmds.len() < 16 {
                g.cmds.push_back(WorkerCmd::PlugIn);
            }
            cvar.notify_one();
            Ok(())
        }

        fn unplug(&self, slot: usize) -> Result<(), String> {
            let Some(sc) = self.slots.get(slot) else {
                return Err("Invalid player slot".to_string());
            };
            let (lock, cvar) = &*sc.queue;
            let mut g = lock.lock().unwrap();
            g.latest_report = None;
            if g.cmds.len() < 16 {
                g.cmds.push_back(WorkerCmd::Unplug);
            }
            cvar.notify_one();
            Ok(())
        }

        fn submit_report(&self, slot: usize, report: GamepadReport) -> Result<(), String> {
            let Some(sc) = self.slots.get(slot) else {
                return Ok(());
            };
            let (lock, cvar) = &*sc.queue;
            let mut g = lock.lock().unwrap();
            if g.shutdown {
                return Ok(());
            }
            g.latest_report = Some(report);
            cvar.notify_one();
            Ok(())
        }

        fn set_rumble_callback(&self, cb: RumbleCallback) {
            *self.rumble_cb.lock().unwrap() = Some(cb);
        }

        fn set_slot_state_callback(&self, cb: SlotStateCallback) {
            *self.state_cb.lock().unwrap() = Some(cb);
        }

        fn shutdown(&self) {
            if self.shutdown_done.swap(true, Ordering::AcqRel) {
                return;
            }
            for sc in &self.slots {
                sc.stop_rumble.store(true, Ordering::Release);
                let (lock, cvar) = &*sc.queue;
                let mut g = lock.lock().unwrap();
                g.latest_report = None;
                g.shutdown = true;
                g.cmds.push_back(WorkerCmd::Shutdown);
                cvar.notify_all();
            }
            for sc in &self.slots {
                if let Some(j) = sc.worker_join.lock().unwrap().take() {
                    let _ = j.join();
                }
                if let Some(j) = sc.rumble_join.lock().unwrap().take() {
                    let _ = j.join();
                }
            }
            let _ = &self.handle;
        }
    }

    impl Drop for WinVigemManager {
        fn drop(&mut self) {
            self.shutdown();
        }
    }
}

pub fn create_default_output() -> Arc<dyn GamepadOutput> {
    #[cfg(windows)]
    {
        match win_vigem::WinVigemManager::connect() {
            Ok(mgr) => Arc::new(mgr),
            Err(e) => Arc::new(UnsupportedVigemManager::new(format!(
                "ViGEmBus unavailable ({e})"
            ))),
        }
    }
    #[cfg(not(windows))]
    {
        Arc::new(UnsupportedVigemManager::new(
            "ViGEmBus is only supported on Windows",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_vigem_tracks_lifecycle_and_errors() {
        let mock = MockVigemManager::new(true);
        assert!(mock.is_available());
        mock.plug_in(0).unwrap();
        assert!(mock.is_plugged(0));
        assert_eq!(mock.slot_state(0), ControllerReadyState::Ready);

        let r = GamepadReport {
            buttons: 0x1000,
            ..Default::default()
        };
        mock.submit_report(0, r).unwrap();
        assert_eq!(mock.last_report(0), Some(r));

        mock.set_fail_report(Some("bus disconnected".into()));
        assert!(mock.submit_report(0, r).is_err());
        assert_eq!(
            mock.slot_state(0),
            ControllerReadyState::Error("bus disconnected".into())
        );

        mock.unplug(0).unwrap();
        assert!(!mock.is_plugged(0));
        assert_eq!(mock.plug_unplug_counts(0), (1, 1));
    }

    #[test]
    fn unsupported_manager_reports_unavailable() {
        let u = UnsupportedVigemManager::new("Linux host");
        assert!(!u.is_available());
        assert!(matches!(u.driver_state(), DriverState::Unavailable(_)));
        assert!(u.plug_in(0).is_err());
    }
}
