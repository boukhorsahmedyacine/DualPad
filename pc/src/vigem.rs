use serde::Serialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const MAX_CONTROL_QUEUE: usize = 16;
pub const MAX_DIGITAL_QUEUE: usize = 64;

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
    fn plug_in(&self, slot: usize, ctx: &mut Self::Ctx) -> Result<(), String>;
    fn unplug(&self, slot: usize, ctx: &mut Self::Ctx) -> Result<(), String>;
    fn submit_report(
        &self,
        slot: usize,
        ctx: &mut Self::Ctx,
        report: GamepadReport,
    ) -> Result<(), String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ControlOp {
    PlugIn { gen: u64 },
    Neutralize { gen: u64 },
    Unplug { gen: u64 },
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
    state: Arc<Mutex<ControllerReadyState>>,
    worker_join: Mutex<Option<JoinHandle<()>>>,
}

enum NextWork {
    Shutdown,
    Control(ControlOp),
    Report(GamepadReport),
}

/// Portable per-slot worker manager that preserves digital button/trigger transitions in bounded
/// FIFO queues, coalesces obsolete analog positions, enforces session/generation ownership, and
/// lets neutralize/unplug/shutdown preempt stale gameplay reports.
pub struct QueuedVigemManager<B: SlotBackend> {
    driver_state: Arc<Mutex<DriverState>>,
    slots: [QueuedSlot; 2],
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
            let state = Arc::new(Mutex::new(ControllerReadyState::Unplugged));

            let q_clone = queue.clone();
            let p_clone = plugged.clone();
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
                                        ControlOp::PlugIn { gen } => gen >= g.generation,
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
                                        GamepadReport::default(),
                                    );
                                    let _ = backend_clone.unplug(slot_idx, &mut ctx);
                                    p_clone.store(false, Ordering::Release);
                                }
                                set_state(ControllerReadyState::Unplugged);
                                let mut g = lock.lock().unwrap();
                                g.busy = false;
                                cvar.notify_all();
                                break;
                            }
                            NextWork::Control(ControlOp::PlugIn { .. }) => {
                                if p_clone.load(Ordering::Acquire) {
                                    set_state(ControllerReadyState::Ready);
                                    continue;
                                }
                                set_state(ControllerReadyState::Initializing);
                                match backend_clone.plug_in(slot_idx, &mut ctx) {
                                    Ok(()) => {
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
                                        GamepadReport::default(),
                                    );
                                    if let Err(msg) = backend_clone.unplug(slot_idx, &mut ctx) {
                                        *ds_clone.lock().unwrap() = DriverState::Error(msg.clone());
                                        set_state(ControllerReadyState::Error(msg));
                                    }
                                    p_clone.store(false, Ordering::Release);
                                }
                                set_state(ControllerReadyState::Unplugged);
                            }
                            NextWork::Report(rep) => {
                                if !p_clone.load(Ordering::Acquire) {
                                    continue;
                                }
                                if let Err(msg) =
                                    backend_clone.submit_report(slot_idx, &mut ctx, rep)
                                {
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
                state,
                worker_join: Mutex::new(worker_join),
            }
        };

        let slots = [make_slot(0), make_slot(1)];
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

    fn plug_in(&self, slot: usize) -> Result<(), String> {
        let Some(sc) = self.slots.get(slot) else {
            return Err("Invalid player slot".to_string());
        };
        let (lock, cvar) = &*sc.queue;
        let mut g = lock.lock().unwrap();
        if g.shutdown {
            return Err("ViGEm manager is shutting down".to_string());
        }
        let target_gen = g.generation;
        let pending_plug_same_gen = g
            .control_cmds
            .iter()
            .any(|c| matches!(c, ControlOp::PlugIn { gen } if *gen == target_gen));
        let pending_unplug = g
            .control_cmds
            .iter()
            .any(|c| matches!(c, ControlOp::Unplug { .. }));
        if !pending_plug_same_gen && (!sc.plugged.load(Ordering::Acquire) || pending_unplug) {
            Self::push_control(&mut g, ControlOp::PlugIn { gen: target_gen });
            cvar.notify_one();
        }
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
            // Newer digital report carries newer analog axes too.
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
    plugged: [bool; 2],
    generations: [u64; 2],
    slot_states: [ControllerReadyState; 2],
    reports: [Vec<GamepadReport>; 2],
    plug_count: [u32; 2],
    unplug_count: [u32; 2],
    fail_plug: Option<String>,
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
                plugged: [false, false],
                generations: [0, 0],
                slot_states: [
                    ControllerReadyState::Unplugged,
                    ControllerReadyState::Unplugged,
                ],
                reports: [Vec::new(), Vec::new()],
                plug_count: [0, 0],
                unplug_count: [0, 0],
                fail_plug: None,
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

    pub fn set_fail_report(&self, err: Option<String>) {
        self.inner.lock().unwrap().fail_report = err;
    }

    pub fn set_plug_delay(&self, delay: Duration) {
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

    fn begin_generation(&self, slot: usize, generation: u64) -> Result<(), String> {
        if slot < 2 {
            let mut g = self.inner.lock().unwrap();
            if generation > g.generations[slot] {
                g.generations[slot] = generation;
            }
        }
        Ok(())
    }

    fn neutralize(&self, slot: usize, generation: u64) -> Result<(), String> {
        if slot < 2 {
            let mut g = self.inner.lock().unwrap();
            if generation < g.generations[slot] {
                return Ok(());
            }
            g.generations[slot] = generation;
            if g.plugged[slot] {
                g.reports[slot].push(GamepadReport::default());
            }
        }
        Ok(())
    }

    fn unplug_generation(&self, slot: usize, generation: u64) -> Result<(), String> {
        if slot < 2 {
            let mut g = self.inner.lock().unwrap();
            if generation < g.generations[slot] {
                return Ok(());
            }
            g.generations[slot] = generation;
            if g.plugged[slot] {
                g.reports[slot].push(GamepadReport::default());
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
        if slot < 2 {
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
        let _ = self.unplug(0);
        let _ = self.unplug(1);
    }
}

#[cfg(windows)]
mod win_vigem {
    use super::{
        ControllerReadyState, DriverState, GamepadOutput, GamepadReport, QueuedVigemManager,
        RumbleCallback, SlotBackend, SlotStateCallback,
    };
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

    struct WinVigemBackend {
        handle: Arc<SendHandle>,
    }

    impl SlotBackend for WinVigemBackend {
        type Ctx = ManualResetEvent;

        fn create_slot_ctx(&self, _slot: usize) -> Result<Self::Ctx, String> {
            ManualResetEvent::new()
        }

        fn plug_in(&self, slot: usize, ev: &mut Self::Ctx) -> Result<(), String> {
            let serial = (slot + 1) as u32;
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
                        return Err(format!("ViGEm P{serial} readiness failed: {e}"));
                    }
                    Ok(())
                }
                Ok(None) => Err(format!("ViGEm P{serial} plug-in canceled")),
                Err(e) => Err(format!("ViGEm P{serial} plug-in failed: {e}")),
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
            report: GamepadReport,
        ) -> Result<(), String> {
            let serial = (slot + 1) as u32;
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
    }

    pub struct WinVigemManager {
        inner: QueuedVigemManager<WinVigemBackend>,
        handle: Arc<SendHandle>,
        stop_rumble: [Arc<AtomicBool>; 2],
        rumble_joins: [Mutex<Option<JoinHandle<()>>>; 2],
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
                    .expect("valid slot index 0..2");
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
                                    if rumble_plugged.load(Ordering::Acquire) {
                                        if let Some(cb) = rcb_clone.lock().unwrap().clone() {
                                            cb(slot_idx, notif.large_motor, notif.small_motor);
                                        }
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
                (stop_rumble, Mutex::new(join))
            };

            let (sr0, rj0) = spawn_rumble(0);
            let (sr1, rj1) = spawn_rumble(1);
            Ok(Self {
                inner,
                handle,
                stop_rumble: [sr0, sr1],
                rumble_joins: [rj0, rj1],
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

        fn plug_in(&self, slot: usize) -> Result<(), String> {
            self.inner.plug_in(slot)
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

    struct DelayedMockBackend {
        delay: Duration,
        log: Arc<Mutex<[Vec<GamepadReport>; 2]>>,
        plugs: Arc<Mutex<[u32; 2]>>,
        unplugs: Arc<Mutex<[u32; 2]>>,
        gate: Option<Arc<(Mutex<bool>, Condvar)>>,
    }

    impl DelayedMockBackend {
        fn new(delay: Duration) -> Self {
            Self {
                delay,
                log: Arc::new(Mutex::new([Vec::new(), Vec::new()])),
                plugs: Arc::new(Mutex::new([0, 0])),
                unplugs: Arc::new(Mutex::new([0, 0])),
                gate: None,
            }
        }

        fn with_gate(delay: Duration, gate: Arc<(Mutex<bool>, Condvar)>) -> Self {
            Self {
                delay,
                log: Arc::new(Mutex::new([Vec::new(), Vec::new()])),
                plugs: Arc::new(Mutex::new([0, 0])),
                unplugs: Arc::new(Mutex::new([0, 0])),
                gate: Some(gate),
            }
        }

        fn reports(&self, slot: usize) -> Vec<GamepadReport> {
            self.log.lock().unwrap()[slot].clone()
        }

        fn counts(&self, slot: usize) -> (u32, u32) {
            (
                self.plugs.lock().unwrap()[slot],
                self.unplugs.lock().unwrap()[slot],
            )
        }
    }

    impl SlotBackend for DelayedMockBackend {
        type Ctx = ();

        fn create_slot_ctx(&self, _slot: usize) -> Result<Self::Ctx, String> {
            Ok(())
        }

        fn plug_in(&self, slot: usize, _ctx: &mut Self::Ctx) -> Result<(), String> {
            if !self.delay.is_zero() {
                std::thread::sleep(self.delay);
            }
            self.plugs.lock().unwrap()[slot] += 1;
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
            self.log.lock().unwrap()[slot].push(report);
            Ok(())
        }
    }

    fn btn(buttons: u16) -> GamepadReport {
        GamepadReport {
            buttons,
            ..Default::default()
        }
    }

    #[test]
    fn mock_vigem_tracks_lifecycle_and_errors() {
        let mock = MockVigemManager::new(true);
        assert!(mock.is_available());
        mock.plug_in(0).unwrap();
        assert!(mock.is_plugged(0));
        assert_eq!(mock.slot_state(0), ControllerReadyState::Ready);

        let r = btn(0x1000);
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

        // Flood analog updates while holding A, then release A, then flood analog updates again.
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

        // Open gate and let worker drain.
        {
            let (lock, cvar) = &*gate;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));

        let reps = backend.reports(0);
        // Should deliver: A press, A release (with lx=26000), and final coalesced analog (lx=5000).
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
        // Swap advances generation to 2 and neutralizes.
        mgr.neutralize(0, 2).unwrap();
        // Late packet tagged with old generation 1 must be ignored.
        mgr.submit_report_for_generation(0, 1, btn(0x4000)).unwrap();
        // New owner input under generation 2 must succeed.
        mgr.submit_report_for_generation(0, 2, btn(0x8000)).unwrap();

        {
            let (lock, cvar) = &*gate;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        assert!(mgr.wait_idle(0, Duration::from_secs(2)));

        let reps: Vec<u16> = backend.reports(0).into_iter().map(|r| r.buttons).collect();
        // Only Neutralize + new gen 2 report should have been submitted (maybe first gen 1 if already popped).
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
        // Disconnect preempts pending queue with Unplug.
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
        // Open gate asynchronously right after starting shutdown so the single in-flight item returns.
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
        // Only at most the single already-in-flight report + shutdown neutral ran.
        assert!(backend.reports(0).len() <= 2);
    }
}
