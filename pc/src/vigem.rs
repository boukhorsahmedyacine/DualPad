use crate::MAX_PLAYERS;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const MAX_CONTROL_QUEUE: usize = 16;
pub const MAX_DIGITAL_QUEUE: usize = 64;

/// Virtual controller emulation target exposed via ViGEmBus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VirtualControllerKind {
    #[default]
    Xbox360,
    DualShock4,
}

impl VirtualControllerKind {
    pub fn as_mode_str(self) -> &'static str {
        match self {
            Self::Xbox360 => "xbox",
            Self::DualShock4 => "ds4",
        }
    }

    pub fn from_mode_str(s: &str) -> Option<Self> {
        match s {
            "xbox" => Some(Self::Xbox360),
            "ds4" => Some(Self::DualShock4),
            _ => None,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Xbox360 => "Xbox 360 (XInput)",
            Self::DualShock4 => "DualShock 4 (HID)",
        }
    }
}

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

/// Exact 10-byte match with ViGEmBus / ViGEmClient `DS4_REPORT` (natural C alignment = 2).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ds4Report {
    pub thumb_lx: u8,
    pub thumb_ly: u8,
    pub thumb_rx: u8,
    pub thumb_ry: u8,
    pub buttons: u16,
    pub special: u8,
    pub trigger_l: u8,
    pub trigger_r: u8,
    pub _pad: u8,
}

pub const DS4_DPAD_NORTH: u16 = 0;
pub const DS4_DPAD_NORTHEAST: u16 = 1;
pub const DS4_DPAD_EAST: u16 = 2;
pub const DS4_DPAD_SOUTHEAST: u16 = 3;
pub const DS4_DPAD_SOUTH: u16 = 4;
pub const DS4_DPAD_SOUTHWEST: u16 = 5;
pub const DS4_DPAD_WEST: u16 = 6;
pub const DS4_DPAD_NORTHWEST: u16 = 7;
pub const DS4_DPAD_NONE: u16 = 8;

pub const DS4_BTN_SQUARE: u16 = 1 << 4;
pub const DS4_BTN_CROSS: u16 = 1 << 5;
pub const DS4_BTN_CIRCLE: u16 = 1 << 6;
pub const DS4_BTN_TRIANGLE: u16 = 1 << 7;
pub const DS4_BTN_L1: u16 = 1 << 8;
pub const DS4_BTN_R1: u16 = 1 << 9;
pub const DS4_BTN_L2_DIG: u16 = 1 << 10;
pub const DS4_BTN_R2_DIG: u16 = 1 << 11;
pub const DS4_BTN_SHARE: u16 = 1 << 12;
pub const DS4_BTN_OPTIONS: u16 = 1 << 13;
pub const DS4_BTN_L3: u16 = 1 << 14;
pub const DS4_BTN_R3: u16 = 1 << 15;
pub const DS4_SPECIAL_PS: u8 = 1 << 0;

impl Default for Ds4Report {
    fn default() -> Self {
        Self {
            thumb_lx: 0x80,
            thumb_ly: 0x80,
            thumb_rx: 0x80,
            thumb_ry: 0x80,
            buttons: DS4_DPAD_NONE,
            special: 0,
            trigger_l: 0,
            trigger_r: 0,
            _pad: 0,
        }
    }
}

const _: () = assert!(std::mem::size_of::<Ds4Report>() == 10);
const _: () = assert!(std::mem::offset_of!(Ds4Report, buttons) == 4);
const _: () = assert!(std::mem::offset_of!(Ds4Report, special) == 6);
const _: () = assert!(std::mem::offset_of!(Ds4Report, trigger_l) == 7);
const _: () = assert!(std::mem::offset_of!(Ds4Report, trigger_r) == 8);

#[inline]
fn x_axis_to_ds4(x: i16) -> u8 {
    (((x as i32) + 32768) >> 8).clamp(0, 255) as u8
}

#[inline]
fn y_axis_to_ds4(y: i16) -> u8 {
    // Invert vertical axis: XInput +32767 is Up, DS4 0x00 is Up and 0xFF is Down.
    let inv = (-(y as i32)).clamp(-32768, 32767);
    ((inv + 32768) >> 8).clamp(0, 255) as u8
}

/// Convert canonical internal XInput-style `GamepadReport` into exact ViGEmBus `DS4_REPORT`.
pub fn gamepad_report_to_ds4(report: GamepadReport) -> Ds4Report {
    let b = report.buttons;
    let mut up = (b & 0x0001) != 0;
    let mut down = (b & 0x0002) != 0;
    let mut left = (b & 0x0004) != 0;
    let mut right = (b & 0x0008) != 0;
    if up && down {
        up = false;
        down = false;
    }
    if left && right {
        left = false;
        right = false;
    }
    let dpad = match (up, right, down, left) {
        (true, false, false, false) => DS4_DPAD_NORTH,
        (true, true, false, false) => DS4_DPAD_NORTHEAST,
        (false, true, false, false) => DS4_DPAD_EAST,
        (false, true, true, false) => DS4_DPAD_SOUTHEAST,
        (false, false, true, false) => DS4_DPAD_SOUTH,
        (false, false, true, true) => DS4_DPAD_SOUTHWEST,
        (false, false, false, true) => DS4_DPAD_WEST,
        (true, false, false, true) => DS4_DPAD_NORTHWEST,
        _ => DS4_DPAD_NONE,
    };

    let mut buttons = dpad;
    if (b & 0x1000) != 0 {
        buttons |= DS4_BTN_CROSS;
    }
    if (b & 0x2000) != 0 {
        buttons |= DS4_BTN_CIRCLE;
    }
    if (b & 0x4000) != 0 {
        buttons |= DS4_BTN_SQUARE;
    }
    if (b & 0x8000) != 0 {
        buttons |= DS4_BTN_TRIANGLE;
    }
    if (b & 0x0100) != 0 {
        buttons |= DS4_BTN_L1;
    }
    if (b & 0x0200) != 0 {
        buttons |= DS4_BTN_R1;
    }
    if report.left_trigger > 0 {
        buttons |= DS4_BTN_L2_DIG;
    }
    if report.right_trigger > 0 {
        buttons |= DS4_BTN_R2_DIG;
    }
    if (b & 0x0020) != 0 {
        buttons |= DS4_BTN_SHARE;
    }
    if (b & 0x0010) != 0 {
        buttons |= DS4_BTN_OPTIONS;
    }
    if (b & 0x0040) != 0 {
        buttons |= DS4_BTN_L3;
    }
    if (b & 0x0080) != 0 {
        buttons |= DS4_BTN_R3;
    }

    let mut special = 0u8;
    if (b & 0x0400) != 0 {
        special |= DS4_SPECIAL_PS;
    }

    Ds4Report {
        thumb_lx: x_axis_to_ds4(report.thumb_lx),
        thumb_ly: y_axis_to_ds4(report.thumb_ly),
        thumb_rx: x_axis_to_ds4(report.thumb_rx),
        thumb_ry: y_axis_to_ds4(report.thumb_ry),
        buttons,
        special,
        trigger_l: report.left_trigger,
        trigger_r: report.right_trigger,
        _pad: 0,
    }
}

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

/// Supported Sony wired DualShock 4 product IDs used by ViGEmBus.
/// Note: ViGEmBus supports two standard Sony wired DS4 PIDs (`0x05C4` Rev 1 and `0x09CC` Rev 2);
/// DualPad alternates between them across even/odd logical ports (P1/P3 -> 0x05C4, P2/P4 -> 0x09CC).
/// This does NOT represent four unique Sony product IDs.
pub const SONY_VID: u16 = 0x054C;
pub const DS4_PID_REV1: u16 = 0x05C4;
pub const DS4_PID_REV2: u16 = 0x09CC;

pub fn ds4_product_id_for_slot(slot: usize) -> u16 {
    if slot.is_multiple_of(2) {
        DS4_PID_REV1
    } else {
        DS4_PID_REV2
    }
}

pub trait GamepadOutput: Send + Sync {
    fn is_available(&self) -> bool;
    fn driver_state(&self) -> DriverState;
    fn slot_state(&self, slot: usize) -> ControllerReadyState;
    fn is_plugged(&self, slot: usize) -> bool;
    fn plug_in(&self, slot: usize) -> Result<(), String>;
    fn plug_in_kind(&self, slot: usize, _kind: VirtualControllerKind) -> Result<(), String> {
        self.plug_in(slot)
    }
    fn replace_controller(
        &self,
        slot: usize,
        generation: u64,
        kind: VirtualControllerKind,
    ) -> Result<(), String> {
        let _ = self.unplug_generation(slot, generation);
        self.plug_in_kind(slot, kind)
    }
    fn slot_kind(&self, _slot: usize) -> Option<VirtualControllerKind> {
        None
    }
    fn xinput_user_index(&self, _slot: usize) -> Option<u32> {
        None
    }
    fn queue_overflow_drops(&self, _slot: usize) -> u64 {
        0
    }
    fn queue_depth(&self, _slot: usize) -> usize {
        0
    }
    fn current_generation(&self, _slot: usize) -> u64 {
        0
    }
    fn wait_slot_settled(&self, slot: usize, _timeout: Duration) -> Result<(), String> {
        match self.slot_state(slot) {
            ControllerReadyState::Error(e) => Err(e),
            _ => Ok(()),
        }
    }
    fn unplug(&self, slot: usize) -> Result<(), String>;
    fn submit_report(&self, slot: usize, report: GamepadReport) -> Result<(), String>;
    fn begin_generation(&self, _slot: usize, _generation: u64) -> Result<(), String> {
        Ok(())
    }
    fn neutralize(&self, slot: usize, _generation: u64) -> Result<(), String> {
        self.submit_report(slot, GamepadReport::default())
    }
    fn unplug_generation(&self, slot: usize, _generation: u64) -> Result<(), String> {
        let _ = self.submit_report(slot, GamepadReport::default());
        self.unplug(slot)
    }
    fn submit_report_for_generation(
        &self,
        slot: usize,
        _generation: u64,
        report: GamepadReport,
    ) -> Result<(), String> {
        self.submit_report(slot, report)
    }
    fn set_rumble_callback(&self, cb: RumbleCallback);
    fn set_slot_state_callback(&self, cb: SlotStateCallback);
    fn shutdown(&self);
}

/// Low-level per-slot synchronous driver backend driven off dedicated worker threads.
pub trait SlotBackend: Send + Sync + 'static {
    type Ctx;
    fn create_slot_ctx(&self, slot: usize) -> Result<Self::Ctx, String>;
    fn plug_in(
        &self,
        slot: usize,
        ctx: &mut Self::Ctx,
        kind: VirtualControllerKind,
    ) -> Result<(), String>;
    fn unplug(&self, slot: usize, ctx: &mut Self::Ctx) -> Result<(), String>;
    fn submit_report(
        &self,
        slot: usize,
        ctx: &mut Self::Ctx,
        kind: VirtualControllerKind,
        report: GamepadReport,
    ) -> Result<(), String>;
    fn query_xinput_user_index(
        &self,
        _slot: usize,
        _ctx: &mut Self::Ctx,
        _kind: VirtualControllerKind,
    ) -> Option<u32> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ControlOp {
    PlugIn {
        gen: u64,
        kind: VirtualControllerKind,
    },
    Replace {
        gen: u64,
        kind: VirtualControllerKind,
    },
    Neutralize {
        gen: u64,
    },
    Unplug {
        gen: u64,
    },
}

#[derive(Debug, Clone, Copy)]
struct QueuedReport {
    gen: u64,
    report: GamepadReport,
}

#[derive(Default)]
struct SlotQueueState {
    generation: u64,
    control_cmds: VecDeque<ControlOp>,
    digital_reports: VecDeque<QueuedReport>,
    latest_analog: Option<QueuedReport>,
    last_enqueued: Option<GamepadReport>,
    overflow_drops: u64,
    busy: bool,
    shutdown: bool,
}

fn is_digital_transition(prev: Option<GamepadReport>, next: GamepadReport) -> bool {
    let Some(p) = prev else {
        return true;
    };
    next.buttons != p.buttons
        || (next.left_trigger > 0) != (p.left_trigger > 0)
        || (next.left_trigger >= 80) != (p.left_trigger >= 80)
        || (next.right_trigger > 0) != (p.right_trigger > 0)
        || (next.right_trigger >= 80) != (p.right_trigger >= 80)
}

struct QueuedSlot {
    queue: Arc<(Mutex<SlotQueueState>, Condvar)>,
    plugged: Arc<AtomicBool>,
    kind: Arc<Mutex<Option<VirtualControllerKind>>>,
    xinput_index: Arc<Mutex<Option<u32>>>,
    state: Arc<Mutex<ControllerReadyState>>,
    worker_join: Mutex<Option<JoinHandle<()>>>,
}

enum NextWork {
    Shutdown,
    Control(ControlOp),
    Report(GamepadReport),
}

/// Portable per-slot worker manager (4 independent threads) that preserves digital button/trigger
/// transitions in bounded FIFO queues, coalesces obsolete analog positions, enforces generation
/// ownership, supports live Xbox 360 / DualShock 4 replacement, and lets neutralize/unplug/shutdown
/// preempt stale gameplay reports.
pub struct QueuedVigemManager<B: SlotBackend> {
    driver_state: Arc<Mutex<DriverState>>,
    slots: [QueuedSlot; MAX_PLAYERS],
    rumble_cb: Arc<Mutex<Option<RumbleCallback>>>,
    state_cb: Arc<Mutex<Option<SlotStateCallback>>>,
    shutdown_done: AtomicBool,
    _backend_marker: std::marker::PhantomData<B>,
}

impl<B: SlotBackend> QueuedVigemManager<B> {
    pub fn new(backend: Arc<B>) -> Self {
        let driver_state = Arc::new(Mutex::new(DriverState::Ready));
        let rumble_cb: Arc<Mutex<Option<RumbleCallback>>> = Arc::new(Mutex::new(None));
        let state_cb: Arc<Mutex<Option<SlotStateCallback>>> = Arc::new(Mutex::new(None));

        let make_slot = |slot_idx: usize| {
            let queue = Arc::new((Mutex::new(SlotQueueState::default()), Condvar::new()));
            let plugged = Arc::new(AtomicBool::new(false));
            let kind_arc: Arc<Mutex<Option<VirtualControllerKind>>> = Arc::new(Mutex::new(None));
            let xinput_arc: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(None));
            let state = Arc::new(Mutex::new(ControllerReadyState::Unplugged));

            let q_clone = queue.clone();
            let p_clone = plugged.clone();
            let k_clone = kind_arc.clone();
            let xi_clone = xinput_arc.clone();
            let s_clone = state.clone();
            let ds_clone = driver_state.clone();
            let scb_clone = state_cb.clone();
            let backend_clone = backend.clone();

            let set_state = move |new_state: ControllerReadyState| {
                *s_clone.lock().unwrap() = new_state.clone();
                if let Some(f) = scb_clone.lock().unwrap().clone() {
                    f(slot_idx, new_state);
                }
            };

            let worker_join = std::thread::Builder::new()
                .name(format!("vigem-worker-p{}", slot_idx + 1))
                .spawn(move || {
                    let mut ctx = match backend_clone.create_slot_ctx(slot_idx) {
                        Ok(c) => c,
                        Err(e) => {
                            *ds_clone.lock().unwrap() = DriverState::Error(e.clone());
                            set_state(ControllerReadyState::Error(e));
                            return;
                        }
                    };
                    let mut active_kind = VirtualControllerKind::Xbox360;
                    let (lock, cvar) = &*q_clone;
                    loop {
                        let work = {
                            let mut g = lock.lock().unwrap();
                            g.busy = false;
                            cvar.notify_all();
                            loop {
                                if g.shutdown {
                                    g.busy = true;
                                    break NextWork::Shutdown;
                                }
                                if let Some(cmd) = g.control_cmds.pop_front() {
                                    let valid = match cmd {
                                        ControlOp::PlugIn { gen, .. } => gen >= g.generation,
                                        ControlOp::Replace { gen, .. } => gen >= g.generation,
                                        ControlOp::Neutralize { gen } => gen >= g.generation,
                                        ControlOp::Unplug { .. } => true,
                                    };
                                    if valid {
                                        g.busy = true;
                                        break NextWork::Control(cmd);
                                    }
                                    continue;
                                }
                                if let Some(rep) = g.digital_reports.pop_front() {
                                    if rep.gen == g.generation {
                                        g.busy = true;
                                        break NextWork::Report(rep.report);
                                    }
                                    continue;
                                }
                                if let Some(rep) = g.latest_analog.take() {
                                    if rep.gen == g.generation {
                                        g.busy = true;
                                        break NextWork::Report(rep.report);
                                    }
                                    continue;
                                }
                                g = cvar.wait(g).unwrap();
                            }
                        };

                        match work {
                            NextWork::Shutdown => {
                                if p_clone.load(Ordering::Acquire) {
                                    let _ = backend_clone.submit_report(
                                        slot_idx,
                                        &mut ctx,
                                        active_kind,
                                        GamepadReport::default(),
                                    );
                                    let _ = backend_clone.unplug(slot_idx, &mut ctx);
                                    p_clone.store(false, Ordering::Release);
                                }
                                *k_clone.lock().unwrap() = None;
                                *xi_clone.lock().unwrap() = None;
                                set_state(ControllerReadyState::Unplugged);
                                let mut g = lock.lock().unwrap();
                                g.busy = false;
                                cvar.notify_all();
                                break;
                            }
                            NextWork::Control(ControlOp::PlugIn { kind, .. }) => {
                                if p_clone.load(Ordering::Acquire) && active_kind == kind {
                                    set_state(ControllerReadyState::Ready);
                                    continue;
                                }
                                if p_clone.load(Ordering::Acquire) {
                                    let _ = backend_clone.submit_report(
                                        slot_idx,
                                        &mut ctx,
                                        active_kind,
                                        GamepadReport::default(),
                                    );
                                    let _ = backend_clone.unplug(slot_idx, &mut ctx);
                                    p_clone.store(false, Ordering::Release);
                                    *k_clone.lock().unwrap() = None;
                                    *xi_clone.lock().unwrap() = None;
                                }
                                set_state(ControllerReadyState::Initializing);
                                match backend_clone.plug_in(slot_idx, &mut ctx, kind) {
                                    Ok(()) => {
                                        active_kind = kind;
                                        *k_clone.lock().unwrap() = Some(kind);
                                        *xi_clone.lock().unwrap() = backend_clone
                                            .query_xinput_user_index(slot_idx, &mut ctx, kind);
                                        p_clone.store(true, Ordering::Release);
                                        *ds_clone.lock().unwrap() = DriverState::Ready;
                                        set_state(ControllerReadyState::Ready);
                                    }
                                    Err(msg) => {
                                        *ds_clone.lock().unwrap() = DriverState::Error(msg.clone());
                                        set_state(ControllerReadyState::Error(msg));
                                    }
                                }
                            }
                            NextWork::Control(ControlOp::Replace { kind, .. }) => {
                                set_state(ControllerReadyState::Initializing);
                                if p_clone.load(Ordering::Acquire) {
                                    let _ = backend_clone.submit_report(
                                        slot_idx,
                                        &mut ctx,
                                        active_kind,
                                        GamepadReport::default(),
                                    );
                                    if let Err(msg) = backend_clone.unplug(slot_idx, &mut ctx) {
                                        *ds_clone.lock().unwrap() = DriverState::Error(msg.clone());
                                        set_state(ControllerReadyState::Error(msg));
                                        p_clone.store(false, Ordering::Release);
                                        *k_clone.lock().unwrap() = None;
                                        *xi_clone.lock().unwrap() = None;
                                        continue;
                                    }
                                    p_clone.store(false, Ordering::Release);
                                    *k_clone.lock().unwrap() = None;
                                    *xi_clone.lock().unwrap() = None;
                                }
                                match backend_clone.plug_in(slot_idx, &mut ctx, kind) {
                                    Ok(()) => {
                                        active_kind = kind;
                                        *k_clone.lock().unwrap() = Some(kind);
                                        *xi_clone.lock().unwrap() = backend_clone
                                            .query_xinput_user_index(slot_idx, &mut ctx, kind);
                                        p_clone.store(true, Ordering::Release);
                                        *ds_clone.lock().unwrap() = DriverState::Ready;
                                        set_state(ControllerReadyState::Ready);
                                    }
                                    Err(msg) => {
                                        *ds_clone.lock().unwrap() = DriverState::Error(msg.clone());
                                        set_state(ControllerReadyState::Error(msg));
                                    }
                                }
                            }
                            NextWork::Control(ControlOp::Neutralize { .. }) => {
                                if p_clone.load(Ordering::Acquire) {
                                    if let Err(msg) = backend_clone.submit_report(
                                        slot_idx,
                                        &mut ctx,
                                        active_kind,
                                        GamepadReport::default(),
                                    ) {
                                        *ds_clone.lock().unwrap() = DriverState::Error(msg.clone());
                                        set_state(ControllerReadyState::Error(msg));
                                    }
                                }
                            }
                            NextWork::Control(ControlOp::Unplug { .. }) => {
                                if p_clone.load(Ordering::Acquire) {
                                    let _ = backend_clone.submit_report(
                                        slot_idx,
                                        &mut ctx,
                                        active_kind,
                                        GamepadReport::default(),
                                    );
                                    if let Err(msg) = backend_clone.unplug(slot_idx, &mut ctx) {
                                        *ds_clone.lock().unwrap() = DriverState::Error(msg.clone());
                                        set_state(ControllerReadyState::Error(msg));
                                    }
                                    p_clone.store(false, Ordering::Release);
                                }
                                *k_clone.lock().unwrap() = None;
                                *xi_clone.lock().unwrap() = None;
                                set_state(ControllerReadyState::Unplugged);
                            }
                            NextWork::Report(rep) => {
                                if !p_clone.load(Ordering::Acquire) {
                                    continue;
                                }
                                if let Err(msg) = backend_clone.submit_report(
                                    slot_idx,
                                    &mut ctx,
                                    active_kind,
                                    rep,
                                ) {
                                    *ds_clone.lock().unwrap() = DriverState::Error(msg.clone());
                                    set_state(ControllerReadyState::Error(msg));
                                }
                            }
                        }
                    }
                })
                .ok();

            QueuedSlot {
                queue,
                plugged,
                kind: kind_arc,
                xinput_index: xinput_arc,
                state,
                worker_join: Mutex::new(worker_join),
            }
        };

        let slots: [QueuedSlot; MAX_PLAYERS] = std::array::from_fn(make_slot);
        Self {
            driver_state,
            slots,
            rumble_cb,
            state_cb,
            shutdown_done: AtomicBool::new(false),
            _backend_marker: std::marker::PhantomData,
        }
    }

    pub fn plugged_atomic(&self, slot: usize) -> Option<Arc<AtomicBool>> {
        self.slots.get(slot).map(|s| s.plugged.clone())
    }

    pub fn kind_arc(&self, slot: usize) -> Option<Arc<Mutex<Option<VirtualControllerKind>>>> {
        self.slots.get(slot).map(|s| s.kind.clone())
    }

    pub fn rumble_cb_arc(&self) -> Arc<Mutex<Option<RumbleCallback>>> {
        self.rumble_cb.clone()
    }

    pub fn overflow_drops(&self, slot: usize) -> u64 {
        self.slots
            .get(slot)
            .map(|s| s.queue.0.lock().unwrap().overflow_drops)
            .unwrap_or(0)
    }

    pub fn generation(&self, slot: usize) -> u64 {
        self.slots
            .get(slot)
            .map(|s| s.queue.0.lock().unwrap().generation)
            .unwrap_or(0)
    }

    pub fn wait_idle(&self, slot: usize, timeout: Duration) -> bool {
        let Some(sc) = self.slots.get(slot) else {
            return true;
        };
        let (lock, cvar) = &*sc.queue;
        let deadline = Instant::now() + timeout;
        let mut g = lock.lock().unwrap();
        loop {
            let empty = !g.busy
                && g.control_cmds.is_empty()
                && g.digital_reports.is_empty()
                && g.latest_analog.is_none();
            if empty || (g.shutdown && !g.busy) {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (next_g, _) = cvar.wait_timeout(g, deadline - now).unwrap();
            g = next_g;
        }
    }

    fn push_control(g: &mut SlotQueueState, op: ControlOp) {
        if g.control_cmds.len() >= MAX_CONTROL_QUEUE {
            g.control_cmds.pop_front();
        }
        g.control_cmds.push_back(op);
    }
}

impl<B: SlotBackend> GamepadOutput for QueuedVigemManager<B> {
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

    fn slot_kind(&self, slot: usize) -> Option<VirtualControllerKind> {
        self.slots.get(slot).and_then(|s| *s.kind.lock().unwrap())
    }

    fn xinput_user_index(&self, slot: usize) -> Option<u32> {
        self.slots
            .get(slot)
            .and_then(|s| *s.xinput_index.lock().unwrap())
    }

    fn queue_overflow_drops(&self, slot: usize) -> u64 {
        self.overflow_drops(slot)
    }

    fn queue_depth(&self, slot: usize) -> usize {
        self.slots
            .get(slot)
            .map(|s| {
                let g = s.queue.0.lock().unwrap();
                g.control_cmds.len()
                    + g.digital_reports.len()
                    + usize::from(g.latest_analog.is_some())
            })
            .unwrap_or(0)
    }

    fn current_generation(&self, slot: usize) -> u64 {
        self.generation(slot)
    }

    fn wait_slot_settled(&self, slot: usize, timeout: Duration) -> Result<(), String> {
        let idle = self.wait_idle(slot, timeout);
        if !idle {
            return Err(format!(
                "Timed out waiting for P{} controller worker",
                slot + 1
            ));
        }
        match self.slot_state(slot) {
            ControllerReadyState::Error(e) => Err(e),
            _ => Ok(()),
        }
    }

    fn plug_in(&self, slot: usize) -> Result<(), String> {
        self.plug_in_kind(slot, VirtualControllerKind::Xbox360)
    }

    fn plug_in_kind(&self, slot: usize, kind: VirtualControllerKind) -> Result<(), String> {
        let Some(sc) = self.slots.get(slot) else {
            return Err("Invalid player slot".to_string());
        };
        let (lock, cvar) = &*sc.queue;
        let mut g = lock.lock().unwrap();
        if g.shutdown {
            return Err("ViGEm manager is shutting down".to_string());
        }
        let target_gen = g.generation;
        let current_kind = *sc.kind.lock().unwrap();
        let pending_plug_same_gen = g
            .control_cmds
            .iter()
            .any(|c| matches!(c, ControlOp::PlugIn { gen, kind: k } | ControlOp::Replace { gen, kind: k } if *gen == target_gen && *k == kind));
        let pending_unplug = g
            .control_cmds
            .iter()
            .any(|c| matches!(c, ControlOp::Unplug { .. }));
        if !pending_plug_same_gen
            && (!sc.plugged.load(Ordering::Acquire) || current_kind != Some(kind) || pending_unplug)
        {
            Self::push_control(
                &mut g,
                ControlOp::PlugIn {
                    gen: target_gen,
                    kind,
                },
            );
            cvar.notify_one();
        }
        Ok(())
    }

    fn replace_controller(
        &self,
        slot: usize,
        generation: u64,
        kind: VirtualControllerKind,
    ) -> Result<(), String> {
        let Some(sc) = self.slots.get(slot) else {
            return Err("Invalid player slot".to_string());
        };
        let (lock, cvar) = &*sc.queue;
        let mut g = lock.lock().unwrap();
        if g.shutdown {
            return Err("ViGEm manager is shutting down".to_string());
        }
        if generation < g.generation {
            return Ok(());
        }
        g.generation = generation;
        g.digital_reports.clear();
        g.latest_analog = None;
        g.last_enqueued = None;
        g.control_cmds.clear();
        Self::push_control(
            &mut g,
            ControlOp::Replace {
                gen: generation,
                kind,
            },
        );
        cvar.notify_one();
        Ok(())
    }

    fn unplug(&self, slot: usize) -> Result<(), String> {
        let next_gen = {
            let Some(sc) = self.slots.get(slot) else {
                return Err("Invalid player slot".to_string());
            };
            sc.queue.0.lock().unwrap().generation.wrapping_add(1)
        };
        self.unplug_generation(slot, next_gen)
    }

    fn submit_report(&self, slot: usize, report: GamepadReport) -> Result<(), String> {
        let Some(sc) = self.slots.get(slot) else {
            return Ok(());
        };
        let cur_gen = sc.queue.0.lock().unwrap().generation;
        self.submit_report_for_generation(slot, cur_gen, report)
    }

    fn begin_generation(&self, slot: usize, generation: u64) -> Result<(), String> {
        let Some(sc) = self.slots.get(slot) else {
            return Err("Invalid player slot".to_string());
        };
        let (lock, cvar) = &*sc.queue;
        let mut g = lock.lock().unwrap();
        if g.shutdown {
            return Err("ViGEm manager is shutting down".to_string());
        }
        if generation > g.generation {
            g.generation = generation;
            g.digital_reports.clear();
            g.latest_analog = None;
            g.last_enqueued = None;
            cvar.notify_one();
        }
        Ok(())
    }

    fn neutralize(&self, slot: usize, generation: u64) -> Result<(), String> {
        let Some(sc) = self.slots.get(slot) else {
            return Err("Invalid player slot".to_string());
        };
        let (lock, cvar) = &*sc.queue;
        let mut g = lock.lock().unwrap();
        if g.shutdown {
            return Ok(());
        }
        if generation < g.generation {
            return Ok(());
        }
        g.generation = generation;
        g.digital_reports.clear();
        g.latest_analog = None;
        g.last_enqueued = None;
        g.control_cmds
            .retain(|c| !matches!(c, ControlOp::Neutralize { .. }));
        Self::push_control(&mut g, ControlOp::Neutralize { gen: generation });
        cvar.notify_one();
        Ok(())
    }

    fn unplug_generation(&self, slot: usize, generation: u64) -> Result<(), String> {
        let Some(sc) = self.slots.get(slot) else {
            return Err("Invalid player slot".to_string());
        };
        let (lock, cvar) = &*sc.queue;
        let mut g = lock.lock().unwrap();
        if g.shutdown {
            return Ok(());
        }
        if generation < g.generation {
            return Ok(());
        }
        g.generation = generation;
        g.digital_reports.clear();
        g.latest_analog = None;
        g.last_enqueued = None;
        g.control_cmds
            .retain(|c| matches!(c, ControlOp::Unplug { .. }));
        if g.control_cmds.is_empty() {
            Self::push_control(&mut g, ControlOp::Unplug { gen: generation });
        }
        cvar.notify_one();
        Ok(())
    }

    fn submit_report_for_generation(
        &self,
        slot: usize,
        generation: u64,
        report: GamepadReport,
    ) -> Result<(), String> {
        let Some(sc) = self.slots.get(slot) else {
            return Ok(());
        };
        let (lock, cvar) = &*sc.queue;
        let mut g = lock.lock().unwrap();
        if g.shutdown || generation < g.generation {
            return Ok(());
        }
        if generation > g.generation {
            g.generation = generation;
            g.digital_reports.clear();
            g.latest_analog = None;
            g.last_enqueued = None;
        }
        if is_digital_transition(g.last_enqueued, report) {
            if g.digital_reports.len() >= MAX_DIGITAL_QUEUE {
                g.digital_reports.pop_front();
                g.overflow_drops = g.overflow_drops.saturating_add(1);
            }
            g.digital_reports.push_back(QueuedReport {
                gen: generation,
                report,
            });
            g.latest_analog = None;
        } else {
            g.latest_analog = Some(QueuedReport {
                gen: generation,
                report,
            });
        }
        g.last_enqueued = Some(report);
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
            let (lock, cvar) = &*sc.queue;
            let mut g = lock.lock().unwrap();
            g.shutdown = true;
            g.generation = g.generation.wrapping_add(1);
            g.control_cmds.clear();
            g.digital_reports.clear();
            g.latest_analog = None;
            g.last_enqueued = None;
            cvar.notify_all();
        }
        for sc in &self.slots {
            if let Some(j) = sc.worker_join.lock().unwrap().take() {
                let _ = j.join();
            }
        }
    }
}

impl<B: SlotBackend> Drop for QueuedVigemManager<B> {
    fn drop(&mut self) {
        self.shutdown();
    }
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
    plugged: [bool; MAX_PLAYERS],
    kinds: [Option<VirtualControllerKind>; MAX_PLAYERS],
    xinput_indices: [Option<u32>; MAX_PLAYERS],
    generations: [u64; MAX_PLAYERS],
    slot_states: [ControllerReadyState; MAX_PLAYERS],
    reports: [Vec<GamepadReport>; MAX_PLAYERS],
    ds4_reports: [Vec<Ds4Report>; MAX_PLAYERS],
    plug_count: [u32; MAX_PLAYERS],
    unplug_count: [u32; MAX_PLAYERS],
    fail_plug: Option<String>,
    fail_plug_slots: [Option<String>; MAX_PLAYERS],
    fail_report: Option<String>,
    plug_delay: Duration,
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
                plugged: [false; MAX_PLAYERS],
                kinds: [None; MAX_PLAYERS],
                xinput_indices: [None; MAX_PLAYERS],
                generations: [0; MAX_PLAYERS],
                slot_states: std::array::from_fn(|_| ControllerReadyState::Unplugged),
                reports: std::array::from_fn(|_| Vec::new()),
                ds4_reports: std::array::from_fn(|_| Vec::new()),
                plug_count: [0; MAX_PLAYERS],
                unplug_count: [0; MAX_PLAYERS],
                fail_plug: None,
                fail_plug_slots: std::array::from_fn(|_| None),
                fail_report: None,
                plug_delay: Duration::ZERO,
            }),
            rumble_cb: Mutex::new(None),
            state_cb: Mutex::new(None),
        }
    }

    pub fn set_fail_plug(&self, err: Option<String>) {
        self.inner.lock().unwrap().fail_plug = err;
    }

    pub fn set_fail_plug_slot(&self, slot: usize, err: Option<String>) {
        if slot < MAX_PLAYERS {
            self.inner.lock().unwrap().fail_plug_slots[slot] = err;
        }
    }

    pub fn set_fail_report(&self, err: Option<String>) {
        self.inner.lock().unwrap().fail_report = err;
    }

    pub fn set_plug_delay(&self, delay: Duration) {
        self.inner.lock().unwrap().plug_delay = delay;
    }

    pub fn last_report(&self, slot: usize) -> Option<GamepadReport> {
        self.inner.lock().unwrap().reports[slot].last().copied()
    }

    pub fn last_ds4_report(&self, slot: usize) -> Option<Ds4Report> {
        self.inner.lock().unwrap().ds4_reports[slot].last().copied()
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

    fn slot_kind(&self, slot: usize) -> Option<VirtualControllerKind> {
        self.inner
            .lock()
            .unwrap()
            .kinds
            .get(slot)
            .copied()
            .flatten()
    }

    fn xinput_user_index(&self, slot: usize) -> Option<u32> {
        self.inner
            .lock()
            .unwrap()
            .xinput_indices
            .get(slot)
            .copied()
            .flatten()
    }

    fn current_generation(&self, slot: usize) -> u64 {
        self.inner
            .lock()
            .unwrap()
            .generations
            .get(slot)
            .copied()
            .unwrap_or(0)
    }

    fn plug_in(&self, slot: usize) -> Result<(), String> {
        self.plug_in_kind(slot, VirtualControllerKind::Xbox360)
    }

    fn plug_in_kind(&self, slot: usize, kind: VirtualControllerKind) -> Result<(), String> {
        if slot >= MAX_PLAYERS {
            return Err("Invalid slot".to_string());
        }
        let delay = self.inner.lock().unwrap().plug_delay;
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        let mut g = self.inner.lock().unwrap();
        if let Some(err) = g
            .fail_plug
            .clone()
            .or_else(|| g.fail_plug_slots[slot].clone())
        {
            g.slot_states[slot] = ControllerReadyState::Error(err.clone());
            if g.fail_plug.is_some() {
                g.driver_state = DriverState::Error(err.clone());
            }
            let cb = self.state_cb.lock().unwrap().clone();
            drop(g);
            if let Some(cb) = cb {
                cb(slot, ControllerReadyState::Error(err.clone()));
            }
            return Err(err);
        }
        if g.plugged[slot] && g.kinds[slot] != Some(kind) {
            g.unplug_count[slot] += 1;
            g.plugged[slot] = false;
            g.kinds[slot] = None;
            g.xinput_indices[slot] = None;
        }
        if !g.plugged[slot] {
            g.plugged[slot] = true;
            g.kinds[slot] = Some(kind);
            g.xinput_indices[slot] = if kind == VirtualControllerKind::Xbox360 {
                // Allocate lowest unused simulated XInput slot (0..4).
                (0..MAX_PLAYERS as u32).find(|idx| !g.xinput_indices.contains(&Some(*idx)))
            } else {
                None
            };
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

    fn replace_controller(
        &self,
        slot: usize,
        generation: u64,
        kind: VirtualControllerKind,
    ) -> Result<(), String> {
        let _ = self.unplug_generation(slot, generation);
        self.plug_in_kind(slot, kind)
    }

    fn unplug(&self, slot: usize) -> Result<(), String> {
        if slot >= MAX_PLAYERS {
            return Ok(());
        }
        let mut g = self.inner.lock().unwrap();
        if g.plugged[slot] {
            g.plugged[slot] = false;
            g.kinds[slot] = None;
            g.xinput_indices[slot] = None;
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
        if slot >= MAX_PLAYERS {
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
        if g.kinds[slot] == Some(VirtualControllerKind::DualShock4) {
            g.ds4_reports[slot].push(gamepad_report_to_ds4(report));
        }
        Ok(())
    }

    fn begin_generation(&self, slot: usize, generation: u64) -> Result<(), String> {
        if slot < MAX_PLAYERS {
            let mut g = self.inner.lock().unwrap();
            if generation > g.generations[slot] {
                g.generations[slot] = generation;
            }
        }
        Ok(())
    }

    fn neutralize(&self, slot: usize, generation: u64) -> Result<(), String> {
        if slot < MAX_PLAYERS {
            let mut g = self.inner.lock().unwrap();
            if generation < g.generations[slot] {
                return Ok(());
            }
            g.generations[slot] = generation;
            if g.plugged[slot] {
                g.reports[slot].push(GamepadReport::default());
                if g.kinds[slot] == Some(VirtualControllerKind::DualShock4) {
                    g.ds4_reports[slot].push(Ds4Report::default());
                }
            }
        }
        Ok(())
    }

    fn unplug_generation(&self, slot: usize, generation: u64) -> Result<(), String> {
        if slot < MAX_PLAYERS {
            let mut g = self.inner.lock().unwrap();
            if generation < g.generations[slot] {
                return Ok(());
            }
            g.generations[slot] = generation;
            if g.plugged[slot] {
                g.reports[slot].push(GamepadReport::default());
                if g.kinds[slot] == Some(VirtualControllerKind::DualShock4) {
                    g.ds4_reports[slot].push(Ds4Report::default());
                }
            }
            drop(g);
            return self.unplug(slot);
        }
        Ok(())
    }

    fn submit_report_for_generation(
        &self,
        slot: usize,
        generation: u64,
        report: GamepadReport,
    ) -> Result<(), String> {
        if slot < MAX_PLAYERS {
            let mut g = self.inner.lock().unwrap();
            if generation < g.generations[slot] {
                return Ok(());
            }
            if generation > g.generations[slot] {
                g.generations[slot] = generation;
            }
        }
        self.submit_report(slot, report)
    }

    fn set_rumble_callback(&self, cb: RumbleCallback) {
        *self.rumble_cb.lock().unwrap() = Some(cb);
    }

    fn set_slot_state_callback(&self, cb: SlotStateCallback) {
        *self.state_cb.lock().unwrap() = Some(cb);
    }

    fn shutdown(&self) {
        for slot in 0..MAX_PLAYERS {
            let _ = self.unplug(slot);
        }
    }
}

#[cfg(any(test, feature = "test-harness"))]
pub const MAX_OBSERVED_RECENT: usize = 64;

#[cfg(any(test, feature = "test-harness"))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObservedOutputReport {
    pub kind: String,
    pub generation: u64,
    pub report: GamepadReport,
    pub ds4: Option<Ds4Report>,
    pub ds4_product_id: Option<u16>,
    pub is_neutral: bool,
}

#[cfg(any(test, feature = "test-harness"))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObservableSlotTelemetry {
    pub slot: usize,
    pub active_plugged: bool,
    pub active_kind: Option<String>,
    pub ds4_product_id: Option<u16>,
    pub xinput_user_index: Option<u32>,
    pub active_generation: u64,
    pub reports_submitted_total: u64,
    pub xbox_reports_submitted: u64,
    pub ds4_reports_submitted: u64,
    pub digital_transitions_observed: u64,
    pub neutralizations_observed: u64,
    pub plug_count: u64,
    pub unplug_count: u64,
    pub replace_count: u64,
    pub queue_depth: usize,
    pub queue_depth_max: usize,
    pub queue_overflow_drops: u64,
    pub rumble_inject_count: u64,
    pub last_rumble: [u8; 2],
    pub last_report: Option<GamepadReport>,
    pub last_ds4_report: Option<Ds4Report>,
    pub recent_reports: Vec<ObservedOutputReport>,
}

#[cfg(any(test, feature = "test-harness"))]
#[derive(Default)]
struct ObservableSlotState {
    plugged: bool,
    kind: Option<VirtualControllerKind>,
    xinput_idx: Option<u32>,
    reports_submitted_total: u64,
    xbox_reports_submitted: u64,
    ds4_reports_submitted: u64,
    digital_transitions_observed: u64,
    neutralizations_observed: u64,
    plug_count: u64,
    unplug_count: u64,
    replace_count: u64,
    queue_depth_max: usize,
    rumble_inject_count: u64,
    last_rumble: [u8; 2],
    last_report: Option<GamepadReport>,
    last_ds4_report: Option<Ds4Report>,
    recent: VecDeque<ObservedOutputReport>,
    fail_plug: Option<String>,
    fail_report: Option<String>,
    plug_delay: Duration,
    report_delay: Duration,
}

#[cfg(any(test, feature = "test-harness"))]
pub struct ObservableSlotBackend {
    slots: [Mutex<ObservableSlotState>; MAX_PLAYERS],
    xinput_alloc: Mutex<[Option<u32>; MAX_PLAYERS]>,
    gen_ref: [Mutex<u64>; MAX_PLAYERS],
}

#[cfg(any(test, feature = "test-harness"))]
impl ObservableSlotBackend {
    pub fn new(default_delay: Duration) -> Self {
        Self {
            slots: std::array::from_fn(|_| {
                Mutex::new(ObservableSlotState {
                    plug_delay: default_delay,
                    ..Default::default()
                })
            }),
            xinput_alloc: Mutex::new([None; MAX_PLAYERS]),
            gen_ref: std::array::from_fn(|_| Mutex::new(0)),
        }
    }

    fn record_generation(&self, slot: usize, generation: u64) {
        if slot < MAX_PLAYERS {
            let mut g = self.gen_ref[slot].lock().unwrap();
            if generation > *g {
                *g = generation;
            }
        }
    }
}

#[cfg(any(test, feature = "test-harness"))]
impl SlotBackend for ObservableSlotBackend {
    type Ctx = ();

    fn create_slot_ctx(&self, _slot: usize) -> Result<Self::Ctx, String> {
        Ok(())
    }

    fn plug_in(
        &self,
        slot: usize,
        _ctx: &mut Self::Ctx,
        kind: VirtualControllerKind,
    ) -> Result<(), String> {
        let (delay, fail) = {
            let g = self.slots[slot].lock().unwrap();
            (g.plug_delay, g.fail_plug.clone())
        };
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        if let Some(err) = fail {
            return Err(err);
        }
        let xi = if kind == VirtualControllerKind::Xbox360 {
            let mut alloc = self.xinput_alloc.lock().unwrap();
            let chosen = (0..MAX_PLAYERS as u32).find(|idx| !alloc.contains(&Some(*idx)));
            alloc[slot] = chosen;
            chosen
        } else {
            let mut alloc = self.xinput_alloc.lock().unwrap();
            alloc[slot] = None;
            None
        };
        let mut g = self.slots[slot].lock().unwrap();
        if g.plugged && g.kind != Some(kind) {
            g.replace_count = g.replace_count.saturating_add(1);
        }
        g.plugged = true;
        g.kind = Some(kind);
        g.xinput_idx = xi;
        g.plug_count = g.plug_count.saturating_add(1);
        Ok(())
    }

    fn unplug(&self, slot: usize, _ctx: &mut Self::Ctx) -> Result<(), String> {
        {
            let mut alloc = self.xinput_alloc.lock().unwrap();
            alloc[slot] = None;
        }
        let mut g = self.slots[slot].lock().unwrap();
        if g.plugged {
            g.unplug_count = g.unplug_count.saturating_add(1);
        }
        g.plugged = false;
        g.kind = None;
        g.xinput_idx = None;
        Ok(())
    }

    fn submit_report(
        &self,
        slot: usize,
        _ctx: &mut Self::Ctx,
        kind: VirtualControllerKind,
        report: GamepadReport,
    ) -> Result<(), String> {
        let (delay, fail) = {
            let g = self.slots[slot].lock().unwrap();
            (g.report_delay, g.fail_report.clone())
        };
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        if let Some(err) = fail {
            return Err(err);
        }
        let active_gen = *self.gen_ref[slot].lock().unwrap();
        let is_neutral = report == GamepadReport::default();
        let (ds4, ds4_pid) = if kind == VirtualControllerKind::DualShock4 {
            (
                Some(gamepad_report_to_ds4(report)),
                Some(ds4_product_id_for_slot(slot)),
            )
        } else {
            (None, None)
        };
        let mut g = self.slots[slot].lock().unwrap();
        g.reports_submitted_total = g.reports_submitted_total.saturating_add(1);
        match kind {
            VirtualControllerKind::Xbox360 => {
                g.xbox_reports_submitted = g.xbox_reports_submitted.saturating_add(1);
            }
            VirtualControllerKind::DualShock4 => {
                g.ds4_reports_submitted = g.ds4_reports_submitted.saturating_add(1);
            }
        }
        if is_digital_transition(g.last_report, report) {
            g.digital_transitions_observed = g.digital_transitions_observed.saturating_add(1);
        }
        if is_neutral {
            g.neutralizations_observed = g.neutralizations_observed.saturating_add(1);
        }
        g.last_report = Some(report);
        g.last_ds4_report = ds4;
        if g.recent.len() >= MAX_OBSERVED_RECENT {
            g.recent.pop_front();
        }
        g.recent.push_back(ObservedOutputReport {
            kind: kind.as_mode_str().to_string(),
            generation: active_gen,
            report,
            ds4,
            ds4_product_id: ds4_pid,
            is_neutral,
        });
        Ok(())
    }

    fn query_xinput_user_index(
        &self,
        slot: usize,
        _ctx: &mut Self::Ctx,
        kind: VirtualControllerKind,
    ) -> Option<u32> {
        if kind == VirtualControllerKind::Xbox360 {
            self.xinput_alloc.lock().unwrap()[slot]
        } else {
            None
        }
    }
}

/// Test-harness-only mixed Xbox 360 / DualShock 4 virtual output backed by 4 real independent
/// `QueuedVigemManager` worker threads and bounded observable telemetry ring buffers.
/// Never compiled into or selected by the production `dualpad-pc` binary.
#[cfg(any(test, feature = "test-harness"))]
pub struct ObservableMockVigem {
    backend: Arc<ObservableSlotBackend>,
    manager: QueuedVigemManager<ObservableSlotBackend>,
}

#[cfg(any(test, feature = "test-harness"))]
impl ObservableMockVigem {
    pub fn new(default_delay: Duration) -> Self {
        let backend = Arc::new(ObservableSlotBackend::new(default_delay));
        let manager = QueuedVigemManager::new(backend.clone());
        Self { backend, manager }
    }

    pub fn inject_rumble(&self, slot: usize, large: u8, small: u8) {
        if slot >= MAX_PLAYERS {
            return;
        }
        {
            let mut g = self.backend.slots[slot].lock().unwrap();
            g.rumble_inject_count = g.rumble_inject_count.saturating_add(1);
            g.last_rumble = [large, small];
        }
        if let Some(cb) = self.manager.rumble_cb_arc().lock().unwrap().clone() {
            cb(slot, large, small);
        }
    }

    pub fn set_slot_fault(
        &self,
        slot: usize,
        fail_plug: Option<String>,
        fail_report: Option<String>,
        delay_ms: Option<u64>,
    ) {
        if slot >= MAX_PLAYERS {
            return;
        }
        let mut g = self.backend.slots[slot].lock().unwrap();
        if let Some(fp) = fail_plug {
            g.fail_plug = if fp.is_empty() { None } else { Some(fp) };
        }
        if let Some(fr) = fail_report {
            g.fail_report = if fr.is_empty() { None } else { Some(fr) };
        }
        if let Some(ms) = delay_ms {
            let d = Duration::from_millis(ms.min(500));
            g.plug_delay = d;
            g.report_delay = d;
        }
    }

    pub fn reset_recent(&self) {
        for slot in &self.backend.slots {
            slot.lock().unwrap().recent.clear();
        }
    }

    pub fn wait_idle(&self, slot: usize, timeout: Duration) -> bool {
        self.manager.wait_idle(slot, timeout)
    }

    pub fn snapshot_telemetry(&self) -> [ObservableSlotTelemetry; MAX_PLAYERS] {
        std::array::from_fn(|slot| {
            let q_depth = self.manager.queue_depth(slot);
            let q_drops = self.manager.overflow_drops(slot);
            let active_gen = self.manager.generation(slot);
            let mut g = self.backend.slots[slot].lock().unwrap();
            if q_depth > g.queue_depth_max {
                g.queue_depth_max = q_depth;
            }
            let ds4_product_id = if g.kind == Some(VirtualControllerKind::DualShock4) {
                Some(ds4_product_id_for_slot(slot))
            } else {
                None
            };
            ObservableSlotTelemetry {
                slot: slot + 1,
                active_plugged: g.plugged,
                active_kind: g.kind.map(|k| k.as_mode_str().to_string()),
                ds4_product_id,
                xinput_user_index: g.xinput_idx,
                active_generation: active_gen,
                reports_submitted_total: g.reports_submitted_total,
                xbox_reports_submitted: g.xbox_reports_submitted,
                ds4_reports_submitted: g.ds4_reports_submitted,
                digital_transitions_observed: g.digital_transitions_observed,
                neutralizations_observed: g.neutralizations_observed,
                plug_count: g.plug_count,
                unplug_count: g.unplug_count,
                replace_count: g.replace_count,
                queue_depth: q_depth,
                queue_depth_max: g.queue_depth_max,
                queue_overflow_drops: q_drops,
                rumble_inject_count: g.rumble_inject_count,
                last_rumble: g.last_rumble,
                last_report: g.last_report,
                last_ds4_report: g.last_ds4_report,
                recent_reports: g.recent.iter().cloned().collect(),
            }
        })
    }
}

#[cfg(any(test, feature = "test-harness"))]
impl GamepadOutput for ObservableMockVigem {
    fn is_available(&self) -> bool {
        self.manager.is_available()
    }
    fn driver_state(&self) -> DriverState {
        self.manager.driver_state()
    }
    fn slot_state(&self, slot: usize) -> ControllerReadyState {
        self.manager.slot_state(slot)
    }
    fn is_plugged(&self, slot: usize) -> bool {
        self.manager.is_plugged(slot)
    }
    fn slot_kind(&self, slot: usize) -> Option<VirtualControllerKind> {
        self.manager.slot_kind(slot)
    }
    fn xinput_user_index(&self, slot: usize) -> Option<u32> {
        self.manager.xinput_user_index(slot)
    }
    fn queue_overflow_drops(&self, slot: usize) -> u64 {
        self.manager.queue_overflow_drops(slot)
    }
    fn queue_depth(&self, slot: usize) -> usize {
        self.manager.queue_depth(slot)
    }
    fn current_generation(&self, slot: usize) -> u64 {
        self.manager.current_generation(slot)
    }
    fn wait_slot_settled(&self, slot: usize, timeout: Duration) -> Result<(), String> {
        self.manager.wait_slot_settled(slot, timeout)
    }
    fn plug_in(&self, slot: usize) -> Result<(), String> {
        self.manager.plug_in(slot)
    }
    fn plug_in_kind(&self, slot: usize, kind: VirtualControllerKind) -> Result<(), String> {
        self.manager.plug_in_kind(slot, kind)
    }
    fn replace_controller(
        &self,
        slot: usize,
        generation: u64,
        kind: VirtualControllerKind,
    ) -> Result<(), String> {
        self.backend.record_generation(slot, generation);
        self.manager.replace_controller(slot, generation, kind)
    }
    fn unplug(&self, slot: usize) -> Result<(), String> {
        self.manager.unplug(slot)
    }
    fn submit_report(&self, slot: usize, report: GamepadReport) -> Result<(), String> {
        self.manager.submit_report(slot, report)
    }
    fn begin_generation(&self, slot: usize, generation: u64) -> Result<(), String> {
        self.backend.record_generation(slot, generation);
        self.manager.begin_generation(slot, generation)
    }
    fn neutralize(&self, slot: usize, generation: u64) -> Result<(), String> {
        self.backend.record_generation(slot, generation);
        self.manager.neutralize(slot, generation)
    }
    fn unplug_generation(&self, slot: usize, generation: u64) -> Result<(), String> {
        self.backend.record_generation(slot, generation);
        self.manager.unplug_generation(slot, generation)
    }
    fn submit_report_for_generation(
        &self,
        slot: usize,
        generation: u64,
        report: GamepadReport,
    ) -> Result<(), String> {
        self.backend.record_generation(slot, generation);
        let res = self
            .manager
            .submit_report_for_generation(slot, generation, report);
        let d = self.manager.queue_depth(slot);
        let mut g = self.backend.slots[slot].lock().unwrap();
        if d > g.queue_depth_max {
            g.queue_depth_max = d;
        }
        res
    }
    fn set_rumble_callback(&self, cb: RumbleCallback) {
        self.manager.set_rumble_callback(cb);
    }
    fn set_slot_state_callback(&self, cb: SlotStateCallback) {
        self.manager.set_slot_state_callback(cb);
    }
    fn shutdown(&self) {
        self.manager.shutdown();
    }
}

#[cfg(windows)]
mod win_vigem {
    use super::{
        ds4_product_id_for_slot, gamepad_report_to_ds4, ControllerReadyState, DriverState,
        Ds4Report, GamepadOutput, GamepadReport, QueuedVigemManager, RumbleCallback, SlotBackend,
        SlotStateCallback, VirtualControllerKind, SONY_VID,
    };
    use crate::MAX_PLAYERS;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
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
    const IOCTL_DS4_SUBMIT_REPORT: u32 = ctl_code(
        FILE_DEVICE_BUS_EXTENDER,
        IOCTL_VIGEM_BASE + 0x202,
        METHOD_BUFFERED,
        FILE_WRITE_DATA,
    );
    const IOCTL_DS4_REQUEST_NOTIFICATION: u32 = ctl_code(
        FILE_DEVICE_BUS_EXTENDER,
        IOCTL_VIGEM_BASE + 0x203,
        METHOD_BUFFERED,
        FILE_WRITE_DATA,
    );
    const IOCTL_XUSB_GET_USER_INDEX: u32 = ctl_code(
        FILE_DEVICE_BUS_EXTENDER,
        IOCTL_VIGEM_BASE + 0x206,
        METHOD_BUFFERED,
        FILE_READ_DATA | FILE_WRITE_DATA,
    );

    const VIGEM_COMMON_VERSION: u32 = 0x0001;
    const TARGET_XBOX360_WIRED: u32 = 0;
    const TARGET_DUALSHOCK4_WIRED: u32 = 2;

    const XBOX_VID: u16 = 0x045E;
    const XBOX_PID: u16 = 0x028E;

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

    #[repr(C)]
    struct XusbGetUserIndex {
        size: u32,
        serial_no: u32,
        user_index: u32,
    }

    #[repr(C)]
    struct Ds4OutputReport {
        small_motor: u8,
        large_motor: u8,
        red: u8,
        green: u8,
        blue: u8,
    }

    #[repr(C)]
    struct Ds4RequestNotification {
        size: u32,
        serial_no: u32,
        report: Ds4OutputReport,
    }

    #[repr(C)]
    struct Ds4SubmitReport {
        size: u32,
        serial_no: u32,
        report: Ds4Report,
    }

    const _: () = assert!(size_of::<VigemCheckVersion>() == 8);
    const _: () = assert!(size_of::<VigemPluginTarget>() == 16);
    const _: () = assert!(size_of::<VigemUnplugTarget>() == 8);
    const _: () = assert!(size_of::<VigemWaitDeviceReady>() == 8);
    const _: () = assert!(size_of::<XusbSubmitReport>() == 20);
    const _: () = assert!(size_of::<XusbRequestNotification>() == 12);
    const _: () = assert!(size_of::<XusbGetUserIndex>() == 12);
    const _: () = assert!(size_of::<Ds4OutputReport>() == 5);
    const _: () = assert!(size_of::<Ds4RequestNotification>() == 16);
    const _: () = assert!(size_of::<Ds4SubmitReport>() == 20);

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

    /// Reusable manual-reset Win32 event for overlapped I/O.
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

    struct WinVigemBackend {
        handle: Arc<SendHandle>,
    }

    impl SlotBackend for WinVigemBackend {
        type Ctx = ManualResetEvent;

        fn create_slot_ctx(&self, _slot: usize) -> Result<Self::Ctx, String> {
            ManualResetEvent::new()
        }

        fn plug_in(
            &self,
            slot: usize,
            ev: &mut Self::Ctx,
            kind: VirtualControllerKind,
        ) -> Result<(), String> {
            let serial = (slot + 1) as u32;
            let (target_type, vendor_id, product_id) = match kind {
                VirtualControllerKind::Xbox360 => (TARGET_XBOX360_WIRED, XBOX_VID, XBOX_PID),
                VirtualControllerKind::DualShock4 => (
                    TARGET_DUALSHOCK4_WIRED,
                    SONY_VID,
                    ds4_product_id_for_slot(slot),
                ),
            };
            let plugin = VigemPluginTarget {
                size: size_of::<VigemPluginTarget>() as u32,
                serial_no: serial,
                target_type,
                vendor_id,
                product_id,
            };
            // SAFETY: `plugin` stays alive until overlapped IOCTL returns.
            let res = unsafe {
                ioctl_overlapped_cancellable(
                    self.handle.0,
                    ev,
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
                            self.handle.0,
                            ev,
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
                        let req = VigemUnplugTarget {
                            size: size_of::<VigemUnplugTarget>() as u32,
                            serial_no: serial,
                        };
                        // SAFETY: `req` lives until rollback unplug completes.
                        unsafe {
                            let _ = ioctl_overlapped_cancellable(
                                self.handle.0,
                                ev,
                                IOCTL_VIGEM_UNPLUG_TARGET,
                                &req as *const _ as *const c_void,
                                size_of::<VigemUnplugTarget>() as u32,
                                None,
                                0,
                                None,
                                2000,
                            );
                        }
                        return Err(format!(
                            "ViGEm P{serial} ({}) readiness failed: {e}",
                            kind.display_name()
                        ));
                    }
                    Ok(())
                }
                Ok(None) => Err(format!("ViGEm P{serial} plug-in canceled")),
                Err(e) => Err(format!(
                    "ViGEm P{serial} ({}) plug-in failed: {e}",
                    kind.display_name()
                )),
            }
        }

        fn unplug(&self, slot: usize, ev: &mut Self::Ctx) -> Result<(), String> {
            let serial = (slot + 1) as u32;
            let req = VigemUnplugTarget {
                size: size_of::<VigemUnplugTarget>() as u32,
                serial_no: serial,
            };
            // SAFETY: `req` stays alive until overlapped IOCTL returns.
            unsafe {
                ioctl_overlapped_cancellable(
                    self.handle.0,
                    ev,
                    IOCTL_VIGEM_UNPLUG_TARGET,
                    &req as *const _ as *const c_void,
                    size_of::<VigemUnplugTarget>() as u32,
                    None,
                    0,
                    None,
                    2000,
                )
            }
            .map(|_| ())
        }

        fn submit_report(
            &self,
            slot: usize,
            ev: &mut Self::Ctx,
            kind: VirtualControllerKind,
            report: GamepadReport,
        ) -> Result<(), String> {
            let serial = (slot + 1) as u32;
            match kind {
                VirtualControllerKind::Xbox360 => {
                    let submit = XusbSubmitReport {
                        size: size_of::<XusbSubmitReport>() as u32,
                        serial_no: serial,
                        report,
                    };
                    // SAFETY: `submit` stays alive until overlapped IOCTL returns.
                    unsafe {
                        ioctl_overlapped_cancellable(
                            self.handle.0,
                            ev,
                            IOCTL_XUSB_SUBMIT_REPORT,
                            &submit as *const _ as *const c_void,
                            size_of::<XusbSubmitReport>() as u32,
                            None,
                            0,
                            None,
                            1000,
                        )
                    }
                    .map(|_| ())
                }
                VirtualControllerKind::DualShock4 => {
                    let submit = Ds4SubmitReport {
                        size: size_of::<Ds4SubmitReport>() as u32,
                        serial_no: serial,
                        report: gamepad_report_to_ds4(report),
                    };
                    // SAFETY: `submit` stays alive until overlapped IOCTL returns.
                    unsafe {
                        ioctl_overlapped_cancellable(
                            self.handle.0,
                            ev,
                            IOCTL_DS4_SUBMIT_REPORT,
                            &submit as *const _ as *const c_void,
                            size_of::<Ds4SubmitReport>() as u32,
                            None,
                            0,
                            None,
                            1000,
                        )
                    }
                    .map(|_| ())
                }
            }
        }

        fn query_xinput_user_index(
            &self,
            slot: usize,
            ev: &mut Self::Ctx,
            kind: VirtualControllerKind,
        ) -> Option<u32> {
            if kind != VirtualControllerKind::Xbox360 {
                return None;
            }
            let serial = (slot + 1) as u32;
            let mut req = XusbGetUserIndex {
                size: size_of::<XusbGetUserIndex>() as u32,
                serial_no: serial,
                user_index: 0,
            };
            // SAFETY: `req` stays alive until overlapped IOCTL completes.
            let res = unsafe {
                ioctl_overlapped_cancellable(
                    self.handle.0,
                    ev,
                    IOCTL_XUSB_GET_USER_INDEX,
                    &req as *const _ as *const c_void,
                    size_of::<XusbGetUserIndex>() as u32,
                    Some(&mut req as *mut _ as *mut c_void),
                    size_of::<XusbGetUserIndex>() as u32,
                    None,
                    1000,
                )
            };
            match res {
                Ok(Some(_)) if req.user_index < 4 => Some(req.user_index),
                _ => None,
            }
        }
    }

    pub struct WinVigemManager {
        inner: QueuedVigemManager<WinVigemBackend>,
        handle: Arc<SendHandle>,
        stop_rumble: [Arc<AtomicBool>; MAX_PLAYERS],
        rumble_joins: [Mutex<Option<JoinHandle<()>>>; MAX_PLAYERS],
        shutdown_done: AtomicBool,
    }

    impl WinVigemManager {
        pub fn connect() -> Result<Self, String> {
            let handle = Arc::new(SendHandle(open_bus_handle()?));
            let backend = Arc::new(WinVigemBackend {
                handle: handle.clone(),
            });
            let inner = QueuedVigemManager::new(backend);
            let rcb_arc = inner.rumble_cb_arc();

            let spawn_rumble = |slot_idx: usize| {
                let stop_rumble = Arc::new(AtomicBool::new(false));
                let rumble_handle = handle.clone();
                let rumble_plugged = inner
                    .plugged_atomic(slot_idx)
                    .expect("valid slot index 0..MAX_PLAYERS");
                let rumble_kind = inner
                    .kind_arc(slot_idx)
                    .expect("valid slot index 0..MAX_PLAYERS");
                let rumble_stop = stop_rumble.clone();
                let rcb_clone = rcb_arc.clone();

                let join = std::thread::Builder::new()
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
                            let cur_kind = *rumble_kind.lock().unwrap();
                            match cur_kind {
                                Some(VirtualControllerKind::Xbox360) => {
                                    let mut notif = XusbRequestNotification {
                                        size: size_of::<XusbRequestNotification>() as u32,
                                        serial_no: serial,
                                        large_motor: 0,
                                        small_motor: 0,
                                        led_number: 0,
                                    };
                                    // SAFETY: `notif` lives until overlapped IOCTL completes or cancels.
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
                                            if rumble_plugged.load(Ordering::Acquire) {
                                                if let Some(cb) = rcb_clone.lock().unwrap().clone()
                                                {
                                                    cb(
                                                        slot_idx,
                                                        notif.large_motor,
                                                        notif.small_motor,
                                                    );
                                                }
                                            }
                                        }
                                        Ok(None) => {
                                            if rumble_stop.load(Ordering::Acquire) {
                                                break;
                                            }
                                            std::thread::sleep(std::time::Duration::from_millis(
                                                80,
                                            ));
                                        }
                                        Err(_) => {
                                            std::thread::sleep(std::time::Duration::from_millis(
                                                150,
                                            ));
                                        }
                                    }
                                }
                                Some(VirtualControllerKind::DualShock4) => {
                                    let mut notif = Ds4RequestNotification {
                                        size: size_of::<Ds4RequestNotification>() as u32,
                                        serial_no: serial,
                                        report: Ds4OutputReport {
                                            small_motor: 0,
                                            large_motor: 0,
                                            red: 0,
                                            green: 0,
                                            blue: 0,
                                        },
                                    };
                                    // SAFETY: `notif` lives until overlapped IOCTL completes or cancels.
                                    // Note: DS4_OUTPUT_REPORT orders small_motor BEFORE large_motor.
                                    let res = unsafe {
                                        ioctl_overlapped_cancellable(
                                            rumble_handle.0,
                                            &ev,
                                            IOCTL_DS4_REQUEST_NOTIFICATION,
                                            &notif as *const _ as *const c_void,
                                            size_of::<Ds4RequestNotification>() as u32,
                                            Some(&mut notif as *mut _ as *mut c_void),
                                            size_of::<Ds4RequestNotification>() as u32,
                                            Some(&rumble_stop),
                                            0,
                                        )
                                    };
                                    match res {
                                        Ok(Some(_)) => {
                                            if rumble_plugged.load(Ordering::Acquire) {
                                                if let Some(cb) = rcb_clone.lock().unwrap().clone()
                                                {
                                                    cb(
                                                        slot_idx,
                                                        notif.report.large_motor,
                                                        notif.report.small_motor,
                                                    );
                                                }
                                            }
                                        }
                                        Ok(None) => {
                                            if rumble_stop.load(Ordering::Acquire) {
                                                break;
                                            }
                                            std::thread::sleep(std::time::Duration::from_millis(
                                                80,
                                            ));
                                        }
                                        Err(_) => {
                                            std::thread::sleep(std::time::Duration::from_millis(
                                                150,
                                            ));
                                        }
                                    }
                                }
                                None => {
                                    std::thread::sleep(std::time::Duration::from_millis(80));
                                }
                            }
                        }
                    })
                    .ok();
                (stop_rumble, Mutex::new(join))
            };

            type RumbleWorkerSlot = (Arc<AtomicBool>, Mutex<Option<JoinHandle<()>>>);
            let pairs: [RumbleWorkerSlot; MAX_PLAYERS] = std::array::from_fn(spawn_rumble);
            let mut stop_vec = Vec::with_capacity(MAX_PLAYERS);
            let mut join_vec = Vec::with_capacity(MAX_PLAYERS);
            for (s, j) in pairs {
                stop_vec.push(s);
                join_vec.push(j);
            }
            Ok(Self {
                inner,
                handle,
                stop_rumble: stop_vec.try_into().expect("MAX_PLAYERS"),
                rumble_joins: join_vec.try_into().expect("MAX_PLAYERS"),
                shutdown_done: AtomicBool::new(false),
            })
        }
    }

    impl GamepadOutput for WinVigemManager {
        fn is_available(&self) -> bool {
            self.inner.is_available()
        }

        fn driver_state(&self) -> DriverState {
            self.inner.driver_state()
        }

        fn slot_state(&self, slot: usize) -> ControllerReadyState {
            self.inner.slot_state(slot)
        }

        fn is_plugged(&self, slot: usize) -> bool {
            self.inner.is_plugged(slot)
        }

        fn slot_kind(&self, slot: usize) -> Option<VirtualControllerKind> {
            self.inner.slot_kind(slot)
        }

        fn xinput_user_index(&self, slot: usize) -> Option<u32> {
            self.inner.xinput_user_index(slot)
        }

        fn queue_overflow_drops(&self, slot: usize) -> u64 {
            self.inner.queue_overflow_drops(slot)
        }

        fn plug_in(&self, slot: usize) -> Result<(), String> {
            self.inner.plug_in(slot)
        }

        fn plug_in_kind(&self, slot: usize, kind: VirtualControllerKind) -> Result<(), String> {
            self.inner.plug_in_kind(slot, kind)
        }

        fn replace_controller(
            &self,
            slot: usize,
            generation: u64,
            kind: VirtualControllerKind,
        ) -> Result<(), String> {
            self.inner.replace_controller(slot, generation, kind)
        }

        fn unplug(&self, slot: usize) -> Result<(), String> {
            self.inner.unplug(slot)
        }

        fn submit_report(&self, slot: usize, report: GamepadReport) -> Result<(), String> {
            self.inner.submit_report(slot, report)
        }

        fn begin_generation(&self, slot: usize, generation: u64) -> Result<(), String> {
            self.inner.begin_generation(slot, generation)
        }

        fn neutralize(&self, slot: usize, generation: u64) -> Result<(), String> {
            self.inner.neutralize(slot, generation)
        }

        fn unplug_generation(&self, slot: usize, generation: u64) -> Result<(), String> {
            self.inner.unplug_generation(slot, generation)
        }

        fn submit_report_for_generation(
            &self,
            slot: usize,
            generation: u64,
            report: GamepadReport,
        ) -> Result<(), String> {
            self.inner
                .submit_report_for_generation(slot, generation, report)
        }

        fn set_rumble_callback(&self, cb: RumbleCallback) {
            self.inner.set_rumble_callback(cb);
        }

        fn set_slot_state_callback(&self, cb: SlotStateCallback) {
            self.inner.set_slot_state_callback(cb);
        }

        fn shutdown(&self) {
            if self.shutdown_done.swap(true, Ordering::AcqRel) {
                return;
            }
            for sr in &self.stop_rumble {
                sr.store(true, Ordering::Release);
            }
            self.inner.shutdown();
            for rj in &self.rumble_joins {
                if let Some(j) = rj.lock().unwrap().take() {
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

    type ReportLog = Arc<Mutex<[Vec<(VirtualControllerKind, GamepadReport)>; MAX_PLAYERS]>>;

    struct DelayedMockBackend {
        delay: Duration,
        log: ReportLog,
        plugs: Arc<Mutex<[Vec<VirtualControllerKind>; MAX_PLAYERS]>>,
        unplugs: Arc<Mutex<[u32; MAX_PLAYERS]>>,
        gate: Option<Arc<(Mutex<bool>, Condvar)>>,
    }

    impl DelayedMockBackend {
        fn new(delay: Duration) -> Self {
            Self {
                delay,
                log: Arc::new(Mutex::new(std::array::from_fn(|_| Vec::new()))),
                plugs: Arc::new(Mutex::new(std::array::from_fn(|_| Vec::new()))),
                unplugs: Arc::new(Mutex::new([0; MAX_PLAYERS])),
                gate: None,
            }
        }

        fn with_gate(delay: Duration, gate: Arc<(Mutex<bool>, Condvar)>) -> Self {
            Self {
                delay,
                log: Arc::new(Mutex::new(std::array::from_fn(|_| Vec::new()))),
                plugs: Arc::new(Mutex::new(std::array::from_fn(|_| Vec::new()))),
                unplugs: Arc::new(Mutex::new([0; MAX_PLAYERS])),
                gate: Some(gate),
            }
        }

        fn reports(&self, slot: usize) -> Vec<GamepadReport> {
            self.log.lock().unwrap()[slot]
                .iter()
                .map(|(_, r)| *r)
                .collect()
        }

        fn kinds_plugged(&self, slot: usize) -> Vec<VirtualControllerKind> {
            self.plugs.lock().unwrap()[slot].clone()
        }

        fn counts(&self, slot: usize) -> (u32, u32) {
            (
                self.plugs.lock().unwrap()[slot].len() as u32,
                self.unplugs.lock().unwrap()[slot],
            )
        }
    }

    impl SlotBackend for DelayedMockBackend {
        type Ctx = ();

        fn create_slot_ctx(&self, _slot: usize) -> Result<Self::Ctx, String> {
            Ok(())
        }

        fn plug_in(
            &self,
            slot: usize,
            _ctx: &mut Self::Ctx,
            kind: VirtualControllerKind,
        ) -> Result<(), String> {
            if !self.delay.is_zero() {
                std::thread::sleep(self.delay);
            }
            self.plugs.lock().unwrap()[slot].push(kind);
            Ok(())
        }

        fn unplug(&self, slot: usize, _ctx: &mut Self::Ctx) -> Result<(), String> {
            self.unplugs.lock().unwrap()[slot] += 1;
            Ok(())
        }

        fn submit_report(
            &self,
            slot: usize,
            _ctx: &mut Self::Ctx,
            kind: VirtualControllerKind,
            report: GamepadReport,
        ) -> Result<(), String> {
            if let Some(gate) = &self.gate {
                let (lock, cvar) = &**gate;
                let mut open = lock.lock().unwrap();
                while !*open {
                    open = cvar.wait(open).unwrap();
                }
            }
            if !self.delay.is_zero() {
                std::thread::sleep(self.delay);
            }
            self.log.lock().unwrap()[slot].push((kind, report));
            Ok(())
        }

        fn query_xinput_user_index(
            &self,
            slot: usize,
            _ctx: &mut Self::Ctx,
            kind: VirtualControllerKind,
        ) -> Option<u32> {
            if kind == VirtualControllerKind::Xbox360 {
                Some(slot as u32)
            } else {
                None
            }
        }
    }

    fn btn(buttons: u16) -> GamepadReport {
        GamepadReport {
            buttons,
            ..Default::default()
        }
    }

    #[test]
    fn ds4_report_neutral_axis_extremes_and_all_eight_dpad_directions() {
        let neutral = gamepad_report_to_ds4(GamepadReport::default());
        assert_eq!(neutral, Ds4Report::default());
        assert_eq!(neutral.thumb_lx, 0x80);
        assert_eq!(neutral.thumb_ly, 0x80);
        assert_eq!(neutral.buttons & 0x0F, DS4_DPAD_NONE);

        // Axis extremes with Y inversion: -32768 -> 0xFF, -32767 -> 0xFF, 0 -> 0x80, 32767 -> 0x00
        for (x, y, exp_x, exp_y) in [
            (-32768i16, -32768i16, 0x00u8, 0xFFu8),
            (-32767, -32767, 0x00, 0xFF),
            (0, 0, 0x80, 0x80),
            (32767, 32767, 0xFF, 0x00),
        ] {
            let d = gamepad_report_to_ds4(GamepadReport {
                thumb_lx: x,
                thumb_ly: y,
                thumb_rx: x,
                thumb_ry: y,
                ..Default::default()
            });
            assert_eq!(
                (d.thumb_lx, d.thumb_ly, d.thumb_rx, d.thumb_ry),
                (exp_x, exp_y, exp_x, exp_y)
            );
        }

        // All 8 D-pad HAT values + opposing direction cancel
        for (mask, hat) in [
            (0x0001u16, DS4_DPAD_NORTH),
            (0x0001 | 0x0008, DS4_DPAD_NORTHEAST),
            (0x0008, DS4_DPAD_EAST),
            (0x0002 | 0x0008, DS4_DPAD_SOUTHEAST),
            (0x0002, DS4_DPAD_SOUTH),
            (0x0002 | 0x0004, DS4_DPAD_SOUTHWEST),
            (0x0004, DS4_DPAD_WEST),
            (0x0001 | 0x0004, DS4_DPAD_NORTHWEST),
            (0x0001 | 0x0002, DS4_DPAD_NONE),
            (0x0004 | 0x0008, DS4_DPAD_NONE),
        ] {
            assert_eq!(gamepad_report_to_ds4(btn(mask)).buttons & 0x0F, hat);
        }

        // Golden face, shoulder, trigger, stick click, share/options, and PS button mapping
        let full = gamepad_report_to_ds4(GamepadReport {
            buttons: 0x1000
                | 0x2000
                | 0x4000
                | 0x8000
                | 0x0100
                | 0x0200
                | 0x0010
                | 0x0020
                | 0x0040
                | 0x0080
                | 0x0400,
            left_trigger: 120,
            right_trigger: 255,
            thumb_lx: 0,
            thumb_ly: 0,
            thumb_rx: 0,
            thumb_ry: 0,
        });
        assert_eq!(
            full.buttons,
            DS4_DPAD_NONE
                | DS4_BTN_CROSS
                | DS4_BTN_CIRCLE
                | DS4_BTN_SQUARE
                | DS4_BTN_TRIANGLE
                | DS4_BTN_L1
                | DS4_BTN_R1
                | DS4_BTN_L2_DIG
                | DS4_BTN_R2_DIG
                | DS4_BTN_SHARE
                | DS4_BTN_OPTIONS
                | DS4_BTN_L3
                | DS4_BTN_R3
        );
        assert_eq!(full.special, DS4_SPECIAL_PS);
        assert_eq!(full.trigger_l, 120);
        assert_eq!(full.trigger_r, 255);
    }

    #[test]
    fn four_independent_workers_and_live_xbox_ds4_replace() {
        let backend = Arc::new(DelayedMockBackend::new(Duration::from_millis(2)));
        let mgr = QueuedVigemManager::new(backend.clone());
        for s in 0..MAX_PLAYERS {
            let kind = if s % 2 == 0 {
                VirtualControllerKind::Xbox360
            } else {
                VirtualControllerKind::DualShock4
            };
            mgr.begin_generation(s, 1).unwrap();
            mgr.plug_in_kind(s, kind).unwrap();
        }
        for s in 0..MAX_PLAYERS {
            assert!(mgr.wait_idle(s, Duration::from_secs(2)));
            assert!(mgr.is_plugged(s));
        }
        assert_eq!(mgr.slot_kind(0), Some(VirtualControllerKind::Xbox360));
        assert_eq!(mgr.xinput_user_index(0), Some(0));
        assert_eq!(mgr.slot_kind(1), Some(VirtualControllerKind::DualShock4));
        assert_eq!(mgr.xinput_user_index(1), None);
        assert_eq!(mgr.slot_kind(2), Some(VirtualControllerKind::Xbox360));
        assert_eq!(mgr.slot_kind(3), Some(VirtualControllerKind::DualShock4));

        // Live replace P1 from Xbox360 -> DualShock4
        mgr.replace_controller(0, 2, VirtualControllerKind::DualShock4)
            .unwrap();
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));
        assert_eq!(mgr.slot_kind(0), Some(VirtualControllerKind::DualShock4));
        assert_eq!(
            backend.kinds_plugged(0),
            vec![
                VirtualControllerKind::Xbox360,
                VirtualControllerKind::DualShock4
            ]
        );
        assert_eq!(backend.counts(0), (2, 1));
        mgr.shutdown();
    }

    #[test]
    fn mock_vigem_tracks_lifecycle_and_errors() {
        let mock = MockVigemManager::new(true);
        assert!(mock.is_available());
        mock.plug_in(0).unwrap();
        assert!(mock.is_plugged(0));
        assert_eq!(mock.slot_state(0), ControllerReadyState::Ready);
        assert_eq!(mock.xinput_user_index(0), Some(0));

        mock.plug_in_kind(1, VirtualControllerKind::DualShock4)
            .unwrap();
        let r = btn(0x1000);
        mock.submit_report(0, r).unwrap();
        mock.submit_report(1, r).unwrap();
        assert_eq!(mock.last_report(0), Some(r));
        assert_eq!(
            mock.last_ds4_report(1).unwrap().buttons,
            DS4_DPAD_NONE | DS4_BTN_CROSS
        );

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

    #[test]
    fn delayed_worker_preserves_rapid_press_and_release() {
        let backend = Arc::new(DelayedMockBackend::new(Duration::from_millis(10)));
        let mgr = QueuedVigemManager::new(backend.clone());
        mgr.begin_generation(0, 1).unwrap();
        mgr.plug_in(0).unwrap();
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));

        mgr.submit_report_for_generation(0, 1, btn(0x1000)).unwrap();
        mgr.submit_report_for_generation(0, 1, btn(0x0000)).unwrap();
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));

        let seq: Vec<u16> = backend.reports(0).into_iter().map(|r| r.buttons).collect();
        assert_eq!(seq, vec![0x1000, 0x0000]);
        mgr.shutdown();
    }

    #[test]
    fn delayed_worker_preserves_multiple_quick_taps() {
        let backend = Arc::new(DelayedMockBackend::new(Duration::from_millis(6)));
        let mgr = QueuedVigemManager::new(backend.clone());
        mgr.begin_generation(0, 1).unwrap();
        mgr.plug_in(0).unwrap();
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));

        for _ in 0..5 {
            mgr.submit_report_for_generation(0, 1, btn(0x1000)).unwrap();
            mgr.submit_report_for_generation(0, 1, btn(0x0000)).unwrap();
        }
        assert!(mgr.wait_idle(0, Duration::from_secs(3)));

        let seq: Vec<u16> = backend.reports(0).into_iter().map(|r| r.buttons).collect();
        assert_eq!(
            seq,
            vec![0x1000, 0, 0x1000, 0, 0x1000, 0, 0x1000, 0, 0x1000, 0]
        );
        mgr.shutdown();
    }

    #[test]
    fn delayed_worker_preserves_simultaneous_button_combos() {
        let backend = Arc::new(DelayedMockBackend::new(Duration::from_millis(6)));
        let mgr = QueuedVigemManager::new(backend.clone());
        mgr.begin_generation(0, 1).unwrap();
        mgr.plug_in(0).unwrap();
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));

        let r1 = GamepadReport {
            buttons: 0x1000,
            right_trigger: 120,
            ..Default::default()
        };
        let r2 = GamepadReport {
            buttons: 0x1000 | 0x2000,
            left_trigger: 255,
            right_trigger: 120,
            ..Default::default()
        };
        let r3 = GamepadReport {
            buttons: 0x2000,
            left_trigger: 0,
            right_trigger: 0,
            ..Default::default()
        };
        let r4 = GamepadReport::default();
        for r in [r1, r2, r3, r4] {
            mgr.submit_report_for_generation(0, 1, r).unwrap();
        }
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));
        assert_eq!(backend.reports(0), vec![r1, r2, r3, r4]);
        mgr.shutdown();
    }

    #[test]
    fn delayed_worker_coalesces_analog_during_rapid_digital_transitions() {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let backend = Arc::new(DelayedMockBackend::with_gate(Duration::ZERO, gate.clone()));
        let mgr = QueuedVigemManager::new(backend.clone());
        mgr.begin_generation(0, 1).unwrap();
        mgr.plug_in(0).unwrap();
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));

        mgr.submit_report_for_generation(0, 1, btn(0x1000)).unwrap();
        for x in 1..=25i16 {
            mgr.submit_report_for_generation(
                0,
                1,
                GamepadReport {
                    buttons: 0x1000,
                    thumb_lx: x * 1000,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        mgr.submit_report_for_generation(
            0,
            1,
            GamepadReport {
                buttons: 0,
                thumb_lx: 26000,
                ..Default::default()
            },
        )
        .unwrap();
        for x in 1..=10i16 {
            mgr.submit_report_for_generation(
                0,
                1,
                GamepadReport {
                    buttons: 0,
                    thumb_lx: x * 500,
                    ..Default::default()
                },
            )
            .unwrap();
        }

        {
            let (lock, cvar) = &*gate;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));

        let reps = backend.reports(0);
        assert_eq!(reps.len(), 3);
        assert_eq!(reps[0].buttons, 0x1000);
        assert_eq!(reps[1].buttons, 0);
        assert_eq!(reps[1].thumb_lx, 26000);
        assert_eq!(reps[2].buttons, 0);
        assert_eq!(reps[2].thumb_lx, 5000);
        mgr.shutdown();
    }

    #[test]
    fn delayed_worker_player_swap_discards_pending_old_generation_reports() {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let backend = Arc::new(DelayedMockBackend::with_gate(Duration::ZERO, gate.clone()));
        let mgr = QueuedVigemManager::new(backend.clone());
        mgr.begin_generation(0, 1).unwrap();
        mgr.plug_in(0).unwrap();
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));

        mgr.submit_report_for_generation(0, 1, btn(0x1000)).unwrap();
        mgr.submit_report_for_generation(0, 1, btn(0x2000)).unwrap();
        mgr.neutralize(0, 2).unwrap();
        mgr.submit_report_for_generation(0, 1, btn(0x4000)).unwrap();
        mgr.submit_report_for_generation(0, 2, btn(0x8000)).unwrap();

        {
            let (lock, cvar) = &*gate;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));

        let reps: Vec<u16> = backend.reports(0).into_iter().map(|r| r.buttons).collect();
        assert!(!reps.contains(&0x4000));
        assert_eq!(*reps.last().unwrap(), 0x8000);
        assert!(reps.contains(&0x0000));
        mgr.shutdown();
    }

    #[test]
    fn delayed_worker_disconnect_preempts_queued_gameplay_reports() {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let backend = Arc::new(DelayedMockBackend::with_gate(Duration::ZERO, gate.clone()));
        let mgr = QueuedVigemManager::new(backend.clone());
        mgr.begin_generation(0, 1).unwrap();
        mgr.plug_in(0).unwrap();
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));

        for i in 0..10u16 {
            mgr.submit_report_for_generation(0, 1, btn(if i % 2 == 0 { 0x1000 } else { 0 }))
                .unwrap();
        }
        mgr.unplug_generation(0, 2).unwrap();

        {
            let (lock, cvar) = &*gate;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));

        assert!(!mgr.is_plugged(0));
        assert_eq!(backend.counts(0), (1, 1));
        assert_eq!(backend.reports(0).last(), Some(&GamepadReport::default()));
        mgr.shutdown();
    }

    #[test]
    fn delayed_worker_overload_bounds_queue_and_recovers_to_final_state() {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let backend = Arc::new(DelayedMockBackend::with_gate(Duration::ZERO, gate.clone()));
        let mgr = QueuedVigemManager::new(backend.clone());
        mgr.begin_generation(0, 1).unwrap();
        mgr.plug_in(0).unwrap();
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));

        for i in 0..200u16 {
            mgr.submit_report_for_generation(0, 1, btn(if i % 2 == 0 { 0x1000 } else { 0x2000 }))
                .unwrap();
        }
        mgr.submit_report_for_generation(0, 1, btn(0x0000)).unwrap();

        assert!(mgr.overflow_drops(0) > 0);
        {
            let (lock, cvar) = &*gate;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        assert!(mgr.wait_idle(0, Duration::from_secs(3)));

        let reps = backend.reports(0);
        assert!(reps.len() <= MAX_DIGITAL_QUEUE + 2);
        assert_eq!(reps.last().unwrap().buttons, 0x0000);
        mgr.shutdown();
    }

    #[test]
    fn delayed_worker_shutdown_does_not_wait_behind_queued_reports() {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let backend = Arc::new(DelayedMockBackend::with_gate(Duration::ZERO, gate.clone()));
        let mgr = QueuedVigemManager::new(backend.clone());
        mgr.begin_generation(0, 1).unwrap();
        mgr.plug_in(0).unwrap();
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));

        for i in 0..20u16 {
            mgr.submit_report_for_generation(0, 1, btn(if i % 2 == 0 { 0x1000 } else { 0 }))
                .unwrap();
        }
        let t0 = Instant::now();
        let gate_bg = gate.clone();
        let opener = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(25));
            let (lock, cvar) = &*gate_bg;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        });
        mgr.shutdown();
        opener.join().unwrap();

        assert!(t0.elapsed() < Duration::from_secs(1));
        assert!(!mgr.is_plugged(0));
        assert!(backend.reports(0).len() <= 2);
    }
}
