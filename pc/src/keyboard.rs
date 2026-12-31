use crate::vigem::GamepadReport;
use crate::MAX_PLAYERS;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const KEY_COUNT: usize = 25;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KeyMap {
    pub up: String,
    pub down: String,
    pub left: String,
    pub right: String,
    pub a: String, // Cross
    pub b: String, // Circle
    pub x: String, // Square
    pub y: String, // Triangle
    pub l1: String,
    pub r1: String,
    pub l2: String,
    pub r2: String,
    #[serde(default)]
    pub l3: String,
    #[serde(default)]
    pub r3: String,
    pub start: String,
    pub back: String,
    #[serde(default)]
    pub rs_up: String,
    #[serde(default)]
    pub rs_down: String,
    #[serde(default)]
    pub rs_left: String,
    #[serde(default)]
    pub rs_right: String,
    /// Independent D-pad bindings; when empty (`""`) on legacy configs, falls back to `up`/`down`/`left`/`right`.
    /// Set to `"Unbound"` or `"None"` to explicitly disable a D-pad direction.
    #[serde(default)]
    pub dpad_up: String,
    #[serde(default)]
    pub dpad_down: String,
    #[serde(default)]
    pub dpad_left: String,
    #[serde(default)]
    pub dpad_right: String,
    #[serde(default)]
    pub guide: String,
}

impl KeyMap {
    pub fn default_for_slot(slot: usize) -> Self {
        match slot {
            1 => Self::player1_default(),
            2 => Self::player2_default(),
            3 => Self::player3_default(),
            _ => Self::player4_default(),
        }
    }

    pub fn player1_default() -> Self {
        Self {
            up: "W".into(),
            down: "S".into(),
            left: "A".into(),
            right: "D".into(),
            a: "Space".into(),
            b: "K".into(),
            x: "J".into(),
            y: "I".into(),
            l1: "Q".into(),
            r1: "E".into(),
            l2: "LShift".into(),
            r2: "L".into(),
            l3: "Z".into(),
            r3: "X".into(),
            start: "Enter".into(),
            back: "Tab".into(),
            rs_up: "".into(),
            rs_down: "".into(),
            rs_left: "".into(),
            rs_right: "".into(),
            dpad_up: "".into(),
            dpad_down: "".into(),
            dpad_left: "".into(),
            dpad_right: "".into(),
            guide: "".into(),
        }
    }

    pub fn player2_default() -> Self {
        Self {
            up: "Up".into(),
            down: "Down".into(),
            left: "Left".into(),
            right: "Right".into(),
            a: "Numpad1".into(),
            b: "Numpad2".into(),
            x: "Numpad4".into(),
            y: "Numpad5".into(),
            l1: "Numpad7".into(),
            r1: "Numpad9".into(),
            l2: "Numpad0".into(),
            r2: "Numpad3".into(),
            l3: "Numpad6".into(),
            r3: "Numpad8".into(),
            start: "NumpadEnter".into(),
            back: "Backspace".into(),
            rs_up: "".into(),
            rs_down: "".into(),
            rs_left: "".into(),
            rs_right: "".into(),
            dpad_up: "".into(),
            dpad_down: "".into(),
            dpad_left: "".into(),
            dpad_right: "".into(),
            guide: "".into(),
        }
    }

    pub fn player3_default() -> Self {
        Self {
            up: "T".into(),
            down: "G".into(),
            left: "F".into(),
            right: "H".into(),
            a: "V".into(),
            b: "B".into(),
            x: "C".into(),
            y: "Y".into(),
            l1: "R".into(),
            r1: "U".into(),
            l2: "5".into(),
            r2: "6".into(),
            l3: "N".into(),
            r3: "M".into(),
            start: "7".into(),
            back: "8".into(),
            rs_up: "".into(),
            rs_down: "".into(),
            rs_left: "".into(),
            rs_right: "".into(),
            dpad_up: "".into(),
            dpad_down: "".into(),
            dpad_left: "".into(),
            dpad_right: "".into(),
            guide: "".into(),
        }
    }

    pub fn player4_default() -> Self {
        Self {
            up: "PageUp".into(),
            down: "PageDown".into(),
            left: "Home".into(),
            right: "End".into(),
            a: "O".into(),
            b: "P".into(),
            x: "Comma".into(),
            y: "Period".into(),
            l1: "BracketLeft".into(),
            r1: "BracketRight".into(),
            l2: "Minus".into(),
            r2: "Equal".into(),
            l3: "Semicolon".into(),
            r3: "Quote".into(),
            start: "9".into(),
            back: "0".into(),
            rs_up: "".into(),
            rs_down: "".into(),
            rs_left: "".into(),
            rs_right: "".into(),
            dpad_up: "".into(),
            dpad_down: "".into(),
            dpad_left: "".into(),
            dpad_right: "".into(),
            guide: "".into(),
        }
    }

    pub fn fifa_preset() -> Self {
        Self {
            up: "Up".into(),
            down: "Down".into(),
            left: "Left".into(),
            right: "Right".into(),
            a: "S".into(),
            b: "D".into(),
            x: "A".into(),
            y: "W".into(),
            l1: "Q".into(),
            r1: "E".into(),
            l2: "C".into(),
            r2: "LShift".into(),
            l3: "Z".into(),
            r3: "X".into(),
            start: "Esc".into(),
            back: "Tab".into(),
            rs_up: "I".into(),
            rs_down: "K".into(),
            rs_left: "J".into(),
            rs_right: "L".into(),
            dpad_up: "".into(),
            dpad_down: "".into(),
            dpad_left: "".into(),
            dpad_right: "".into(),
            guide: "".into(),
        }
    }

    pub fn blur_preset() -> Self {
        Self {
            up: "W".into(),
            down: "S".into(),
            left: "A".into(),
            right: "D".into(),
            a: "Space".into(),
            b: "LShift".into(),
            x: "LCtrl".into(),
            y: "E".into(),
            l1: "Q".into(),
            r1: "R".into(),
            l2: "S".into(),
            r2: "W".into(),
            l3: "F".into(),
            r3: "C".into(),
            start: "Esc".into(),
            back: "Tab".into(),
            rs_up: "".into(),
            rs_down: "".into(),
            rs_left: "".into(),
            rs_right: "".into(),
            dpad_up: "".into(),
            dpad_down: "".into(),
            dpad_left: "".into(),
            dpad_right: "".into(),
            guide: "".into(),
        }
    }

    pub fn fighting_preset(slot: usize) -> Self {
        if slot == 2 {
            Self {
                up: "Up".into(),
                down: "Down".into(),
                left: "Left".into(),
                right: "Right".into(),
                a: "Numpad1".into(),
                b: "Numpad2".into(),
                x: "Numpad4".into(),
                y: "Numpad5".into(),
                l1: "Numpad7".into(),
                r1: "Numpad8".into(),
                l2: "Numpad9".into(),
                r2: "Numpad3".into(),
                l3: "Numpad0".into(),
                r3: "Numpad6".into(),
                start: "NumpadEnter".into(),
                back: "Backspace".into(),
                rs_up: "".into(),
                rs_down: "".into(),
                rs_left: "".into(),
                rs_right: "".into(),
                dpad_up: "".into(),
                dpad_down: "".into(),
                dpad_left: "".into(),
                dpad_right: "".into(),
                guide: "".into(),
            }
        } else if slot == 1 {
            Self {
                up: "W".into(),
                down: "S".into(),
                left: "A".into(),
                right: "D".into(),
                a: "U".into(),
                b: "I".into(),
                x: "J".into(),
                y: "K".into(),
                l1: "O".into(),
                r1: "L".into(),
                l2: "Q".into(),
                r2: "E".into(),
                l3: "Z".into(),
                r3: "X".into(),
                start: "Enter".into(),
                back: "Tab".into(),
                rs_up: "".into(),
                rs_down: "".into(),
                rs_left: "".into(),
                rs_right: "".into(),
                dpad_up: "".into(),
                dpad_down: "".into(),
                dpad_left: "".into(),
                dpad_right: "".into(),
                guide: "".into(),
            }
        } else {
            Self::default_for_slot(slot)
        }
    }

    pub fn fields(&self) -> [(&'static str, &str); KEY_COUNT] {
        [
            ("up", &self.up),
            ("down", &self.down),
            ("left", &self.left),
            ("right", &self.right),
            ("a", &self.a),
            ("b", &self.b),
            ("x", &self.x),
            ("y", &self.y),
            ("l1", &self.l1),
            ("r1", &self.r1),
            ("l3", &self.l3),
            ("r3", &self.r3),
            ("l2", &self.l2),
            ("r2", &self.r2),
            ("start", &self.start),
            ("back", &self.back),
            ("rsUp", &self.rs_up),
            ("rsDown", &self.rs_down),
            ("rsLeft", &self.rs_left),
            ("rsRight", &self.rs_right),
            ("dpadUp", &self.dpad_up),
            ("dpadDown", &self.dpad_down),
            ("dpadLeft", &self.dpad_left),
            ("dpadRight", &self.dpad_right),
            ("guide", &self.guide),
        ]
    }

    pub fn compile(&self) -> CompiledKeyMap {
        let f = self.fields();
        let mut bindings = [None; KEY_COUNT];
        for (i, (_, name)) in f.iter().enumerate() {
            bindings[i] = key_name_to_binding(name);
        }
        // Preserve legacy behavior: when dpad_* is omitted/empty (""), inherit left-stick/main directional key.
        // Explicit "Unbound" / "None" leaves D-pad detached.
        let dpad_raw = [
            &self.dpad_up,
            &self.dpad_down,
            &self.dpad_left,
            &self.dpad_right,
        ];
        for idx in 0..4 {
            if dpad_raw[idx].trim().is_empty() {
                bindings[20 + idx] = bindings[idx];
            }
        }
        CompiledKeyMap { bindings }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KeyMapConflict {
    pub key: String,
    pub owners: Vec<String>,
}

/// Detect duplicate keyboard bindings across up to 4 players (ignores empty/unbound and
/// intentional self-fallback when `dpad*` is empty).
pub fn detect_keymap_conflicts(maps: &[&KeyMap; MAX_PLAYERS]) -> Vec<KeyMapConflict> {
    let mut by_binding: HashMap<KeyBinding, (String, Vec<String>)> = HashMap::new();
    for (p_idx, map) in maps.iter().enumerate() {
        for (field, raw) in map.fields() {
            if raw.trim().is_empty() || is_unbound_name(raw) {
                continue;
            }
            if let Some(binding) = key_name_to_binding(raw) {
                let owner = format!("P{}:{field}", p_idx + 1);
                by_binding
                    .entry(binding)
                    .or_insert_with(|| (raw.trim().to_string(), Vec::new()))
                    .1
                    .push(owner);
            }
        }
    }
    let mut conflicts: Vec<KeyMapConflict> = by_binding
        .into_values()
        .filter(|(_, owners)| owners.len() > 1)
        .map(|(key, owners)| KeyMapConflict { key, owners })
        .collect();
    conflicts.sort_by(|a, b| a.key.cmp(&b.key));
    conflicts
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyBinding {
    pub vk: u16,
    pub scan_override: Option<u16>,
    pub extended: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CompiledKeyMap {
    pub bindings: [Option<KeyBinding>; KEY_COUNT],
}

pub fn is_unbound_name(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("unbound")
}

pub fn is_valid_key_name(name: &str) -> bool {
    if name.len() > 24 {
        return false;
    }
    if is_unbound_name(name) {
        return true;
    }
    key_name_to_binding(name).is_some()
}

pub fn key_name_to_binding(name: &str) -> Option<KeyBinding> {
    if is_unbound_name(name) {
        return None;
    }
    let n = name.trim().to_ascii_uppercase();
    if n.len() == 1 {
        let ch = n.chars().next()?;
        if ch.is_ascii_alphanumeric() {
            return Some(KeyBinding {
                vk: ch as u16,
                scan_override: None,
                extended: false,
            });
        }
    }
    let (vk, scan_override, extended) = match n.as_str() {
        "SPACE" | " " => (0x20, None, false),
        "ENTER" | "RETURN" => (0x0D, None, false),
        // NumpadEnter shares VK_RETURN with main Enter on Windows; extended scan code 0x1C distinguishes it.
        "NUMPADENTER" => (0x0D, Some(0x1C), true),
        "TAB" => (0x09, None, false),
        "BACKSPACE" => (0x08, None, false),
        "ESC" | "ESCAPE" => (0x1B, None, false),
        "SHIFT" | "LSHIFT" | "SHIFTLEFT" => (0xA0, None, false),
        "RSHIFT" | "SHIFTRIGHT" => (0xA1, Some(0x36), false),
        "CTRL" | "LCTRL" | "CONTROLLEFT" => (0xA2, None, false),
        "RCTRL" | "CONTROLRIGHT" => (0xA3, Some(0x1D), true),
        "ALT" | "LALT" | "ALTLEFT" => (0xA4, None, false),
        "RALT" | "ALTRIGHT" => (0xA5, Some(0x38), true),
        // Extended navigation cluster (must carry KEYEVENTF_EXTENDEDKEY so arrows != numpad).
        "UP" | "ARROWUP" => (0x26, Some(0x48), true),
        "DOWN" | "ARROWDOWN" => (0x28, Some(0x50), true),
        "LEFT" | "ARROWLEFT" => (0x25, Some(0x4B), true),
        "RIGHT" | "ARROWRIGHT" => (0x27, Some(0x4D), true),
        "INSERT" => (0x2D, Some(0x52), true),
        "DELETE" | "DEL" => (0x2E, Some(0x53), true),
        "HOME" => (0x24, Some(0x47), true),
        "END" => (0x23, Some(0x4F), true),
        "PAGEUP" | "PGUP" => (0x21, Some(0x49), true),
        "PAGEDOWN" | "PGDN" => (0x22, Some(0x51), true),
        // Numpad digits & math operators (non-extended except NumpadDivide).
        "NUMPAD0" => (0x60, Some(0x52), false),
        "NUMPAD1" => (0x61, Some(0x4F), false),
        "NUMPAD2" => (0x62, Some(0x50), false),
        "NUMPAD3" => (0x63, Some(0x51), false),
        "NUMPAD4" => (0x64, Some(0x4B), false),
        "NUMPAD5" => (0x65, Some(0x4C), false),
        "NUMPAD6" => (0x66, Some(0x4D), false),
        "NUMPAD7" => (0x67, Some(0x47), false),
        "NUMPAD8" => (0x68, Some(0x48), false),
        "NUMPAD9" => (0x69, Some(0x49), false),
        "NUMPADADD" | "NUMPAD+" => (0x6B, Some(0x4E), false),
        "NUMPADSUBTRACT" | "NUMPAD-" => (0x6D, Some(0x4A), false),
        "NUMPADMULTIPLY" | "NUMPAD*" => (0x6A, Some(0x37), false),
        "NUMPADDIVIDE" | "NUMPAD/" => (0x6F, Some(0x35), true),
        "NUMPADDECIMAL" | "NUMPAD." => (0x6E, Some(0x53), false),
        "F1" => (0x70, None, false),
        "F2" => (0x71, None, false),
        "F3" => (0x72, None, false),
        "F4" => (0x73, None, false),
        "F5" => (0x74, None, false),
        "F6" => (0x75, None, false),
        "F7" => (0x76, None, false),
        "F8" => (0x77, None, false),
        "F9" => (0x78, None, false),
        "F10" => (0x79, None, false),
        "F11" => (0x7A, None, false),
        "F12" => (0x7B, None, false),
        ";" | "SEMICOLON" => (0xBA, None, false),
        "=" | "EQUAL" => (0xBB, None, false),
        "," | "COMMA" => (0xBC, None, false),
        "-" | "MINUS" => (0xBD, None, false),
        "." | "PERIOD" => (0xBE, None, false),
        "/" | "SLASH" => (0xBF, None, false),
        "`" | "BACKQUOTE" => (0xC0, None, false),
        "[" | "BRACKETLEFT" => (0xDB, None, false),
        "\\" | "BACKSLASH" => (0xDC, None, false),
        "]" | "BRACKETRIGHT" => (0xDD, None, false),
        "'" | "QUOTE" => (0xDE, None, false),
        _ => return None,
    };
    Some(KeyBinding {
        vk,
        scan_override,
        extended,
    })
}

/// Kept for convenience callers needing the Win32 virtual-key code only.
pub fn key_name_to_vk(name: &str) -> Option<u16> {
    key_name_to_binding(name).map(|b| b.vk)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub binding: KeyBinding,
    pub key_up: bool,
}

pub trait KeyboardBackend: Send + Sync {
    /// Inject the ordered slice of key events and return how many events succeeded.
    fn send_events(&self, events: &[KeyEvent]) -> Result<usize, String>;
}

#[cfg(windows)]
pub struct WinKeyboardBackend;

#[cfg(windows)]
impl WinKeyboardBackend {
    pub fn new() -> Self {
        Self
    }
}

#[cfg(windows)]
impl Default for WinKeyboardBackend {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(windows)]
pub fn build_win_input(ev: &KeyEvent) -> windows::Win32::UI::Input::KeyboardAndMouse::INPUT {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MAP_VIRTUAL_KEY_TYPE,
        VIRTUAL_KEY,
    };

    const MAPVK_VK_TO_VSC_EX: MAP_VIRTUAL_KEY_TYPE = MAP_VIRTUAL_KEY_TYPE(4);

    // SAFETY: MapVirtualKeyW is a pure Win32 lookup taking scalar arguments.
    let raw_scan = unsafe { MapVirtualKeyW(ev.binding.vk as u32, MAPVK_VK_TO_VSC_EX) };
    let scan = ev.binding.scan_override.unwrap_or((raw_scan & 0xFF) as u16);
    let extended =
        ev.binding.extended || (raw_scan & 0xFF00) == 0xE000 || (raw_scan & 0xFF00) == 0xE100;

    let mut flags = KEYBD_EVENT_FLAGS(0);
    if scan != 0 {
        flags |= KEYEVENTF_SCANCODE;
    }
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if ev.key_up {
        flags |= KEYEVENTF_KEYUP;
    }

    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: if scan != 0 {
                    VIRTUAL_KEY(0)
                } else {
                    VIRTUAL_KEY(ev.binding.vk)
                },
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

#[cfg(windows)]
impl KeyboardBackend for WinKeyboardBackend {
    fn send_events(&self, events: &[KeyEvent]) -> Result<usize, String> {
        use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT};

        if events.is_empty() {
            return Ok(0);
        }

        let mut inputs: Vec<INPUT> = Vec::with_capacity(events.len());
        for ev in events {
            inputs.push(build_win_input(ev));
        }

        // SAFETY: `inputs` is a valid contiguous array of initialized `INPUT` structs.
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) } as usize;
        if sent < inputs.len() {
            return Err(format!(
                "SendInput injected {sent}/{} keyboard events",
                inputs.len()
            ));
        }
        Ok(sent)
    }
}

#[cfg(not(windows))]
pub struct NoopKeyboardBackend;

#[cfg(not(windows))]
impl KeyboardBackend for NoopKeyboardBackend {
    fn send_events(&self, events: &[KeyEvent]) -> Result<usize, String> {
        Ok(events.len())
    }
}

pub const MAX_OBSERVED_KEY_EVENTS: usize = 64;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObservedKeyEvent {
    pub vk: u16,
    pub scan_override: Option<u16>,
    pub extended: bool,
    pub key_up: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObservableKeyboardSnapshot {
    pub events_sent_total: u64,
    pub key_down_count: u64,
    pub key_up_count: u64,
    pub os_held_keys: Vec<ObservedKeyEvent>,
    pub recent_events: Vec<ObservedKeyEvent>,
}

#[derive(Default)]
pub struct ObservableKeyboardState {
    events_sent_total: u64,
    key_down_count: u64,
    key_up_count: u64,
    os_held: std::collections::HashSet<KeyBinding>,
    recent: std::collections::VecDeque<ObservedKeyEvent>,
}

/// Test-only observable keyboard backend recording actual OS-level key-down/key-up injections
/// inside a bounded ring buffer. Never used by the production `dualpad-pc` binary.
pub struct ObservableKeyboardBackend {
    state: std::sync::Arc<std::sync::Mutex<ObservableKeyboardState>>,
}

impl ObservableKeyboardBackend {
    pub fn new() -> (
        std::sync::Arc<std::sync::Mutex<ObservableKeyboardState>>,
        Self,
    ) {
        let state = std::sync::Arc::new(std::sync::Mutex::new(ObservableKeyboardState::default()));
        (state.clone(), Self { state })
    }

    pub fn snapshot(
        state: &std::sync::Mutex<ObservableKeyboardState>,
    ) -> ObservableKeyboardSnapshot {
        let g = state.lock().unwrap();
        let mut os_held_keys: Vec<ObservedKeyEvent> = g
            .os_held
            .iter()
            .map(|b| ObservedKeyEvent {
                vk: b.vk,
                scan_override: b.scan_override,
                extended: b.extended,
                key_up: false,
            })
            .collect();
        os_held_keys.sort_by_key(|k| (k.vk, k.extended, k.scan_override));
        ObservableKeyboardSnapshot {
            events_sent_total: g.events_sent_total,
            key_down_count: g.key_down_count,
            key_up_count: g.key_up_count,
            os_held_keys,
            recent_events: g.recent.iter().cloned().collect(),
        }
    }

    pub fn reset_recent(state: &std::sync::Mutex<ObservableKeyboardState>) {
        state.lock().unwrap().recent.clear();
    }
}

impl KeyboardBackend for ObservableKeyboardBackend {
    fn send_events(&self, events: &[KeyEvent]) -> Result<usize, String> {
        let mut g = self.state.lock().unwrap();
        for ev in events {
            g.events_sent_total = g.events_sent_total.saturating_add(1);
            if ev.key_up {
                g.key_up_count = g.key_up_count.saturating_add(1);
                g.os_held.remove(&ev.binding);
            } else {
                g.key_down_count = g.key_down_count.saturating_add(1);
                g.os_held.insert(ev.binding);
            }
            if g.recent.len() >= MAX_OBSERVED_KEY_EVENTS {
                g.recent.pop_front();
            }
            g.recent.push_back(ObservedKeyEvent {
                vk: ev.binding.vk,
                scan_override: ev.binding.scan_override,
                extended: ev.binding.extended,
                key_up: ev.key_up,
            });
        }
        Ok(events.len())
    }
}

/// Shared host keyboard state coordinating all 4 players via reference counting.
/// Includes right-stick and trigger hysteresis so analog noise does not chatter keys.
pub struct SharedKeyboardState {
    backend: Box<dyn KeyboardBackend>,
    slot_held: [[Option<KeyBinding>; KEY_COUNT]; MAX_PLAYERS],
    rs_dir_active: [[bool; 4]; MAX_PLAYERS],
    lt_active: [bool; MAX_PLAYERS],
    rt_active: [bool; MAX_PLAYERS],
    active_counts: HashMap<KeyBinding, u8>,
}

impl SharedKeyboardState {
    pub fn new(backend: Box<dyn KeyboardBackend>) -> Self {
        Self {
            backend,
            slot_held: [[None; KEY_COUNT]; MAX_PLAYERS],
            rs_dir_active: [[false; 4]; MAX_PLAYERS],
            lt_active: [false; MAX_PLAYERS],
            rt_active: [false; MAX_PLAYERS],
            active_counts: HashMap::with_capacity(64),
        }
    }

    pub fn held_count(&self, binding: KeyBinding) -> u8 {
        self.active_counts.get(&binding).copied().unwrap_or(0)
    }

    pub fn active_bindings(&self) -> Vec<KeyBinding> {
        self.active_counts.keys().copied().collect()
    }

    pub fn apply_report(
        &mut self,
        slot_idx: usize,
        report: &GamepadReport,
        map: &CompiledKeyMap,
        deadzone: f32,
    ) -> Result<(), String> {
        self.apply_report_with_thresholds(slot_idx, report, map, deadzone, deadzone, 80)
    }

    pub fn apply_report_with_thresholds(
        &mut self,
        slot_idx: usize,
        report: &GamepadReport,
        map: &CompiledKeyMap,
        left_deadzone: f32,
        right_deadzone: f32,
        trigger_threshold: u8,
    ) -> Result<(), String> {
        if slot_idx >= MAX_PLAYERS {
            return Ok(());
        }
        let ldz = (left_deadzone.clamp(0.05, 0.45) * 32767.0) as i16;
        let r_enter = (right_deadzone.clamp(0.05, 0.45) * 32767.0) as i32;
        let r_exit = ((r_enter as f32) * 0.72) as i32;

        let prev_rs = self.rs_dir_active[slot_idx];
        let rs_up = if prev_rs[0] {
            report.thumb_ry as i32 > r_exit
        } else {
            report.thumb_ry as i32 > r_enter
        };
        let rs_down = if prev_rs[1] {
            (report.thumb_ry as i32) < -r_exit
        } else {
            (report.thumb_ry as i32) < -r_enter
        };
        let rs_left = if prev_rs[2] {
            (report.thumb_rx as i32) < -r_exit
        } else {
            (report.thumb_rx as i32) < -r_enter
        };
        let rs_right = if prev_rs[3] {
            report.thumb_rx as i32 > r_exit
        } else {
            report.thumb_rx as i32 > r_enter
        };
        self.rs_dir_active[slot_idx] = [rs_up, rs_down, rs_left, rs_right];

        let t_enter = trigger_threshold.clamp(10, 240);
        let t_exit = t_enter.saturating_sub(15);
        let lt_on = if self.lt_active[slot_idx] {
            report.left_trigger > t_exit
        } else {
            report.left_trigger > t_enter
        };
        let rt_on = if self.rt_active[slot_idx] {
            report.right_trigger > t_exit
        } else {
            report.right_trigger > t_enter
        };
        self.lt_active[slot_idx] = lt_on;
        self.rt_active[slot_idx] = rt_on;

        let b = report.buttons;
        let active = [
            report.thumb_ly > ldz,
            report.thumb_ly < -ldz,
            report.thumb_lx < -ldz,
            report.thumb_lx > ldz,
            (b & 0x1000) != 0,
            (b & 0x2000) != 0,
            (b & 0x4000) != 0,
            (b & 0x8000) != 0,
            (b & 0x0100) != 0,
            (b & 0x0200) != 0,
            (b & 0x0040) != 0,
            (b & 0x0080) != 0,
            lt_on,
            rt_on,
            (b & 0x0010) != 0,
            (b & 0x0020) != 0,
            rs_up,
            rs_down,
            rs_left,
            rs_right,
            (b & 0x0001) != 0,
            (b & 0x0002) != 0,
            (b & 0x0004) != 0,
            (b & 0x0008) != 0,
            (b & 0x0400) != 0,
        ];

        let mut desired = [None; KEY_COUNT];
        for i in 0..KEY_COUNT {
            if active[i] {
                desired[i] = map.bindings[i];
            }
        }
        self.apply_slot_desired(slot_idx, desired)
    }

    pub fn release_slot(&mut self, slot_idx: usize) -> Result<(), String> {
        if slot_idx >= MAX_PLAYERS {
            return Ok(());
        }
        self.rs_dir_active[slot_idx] = [false; 4];
        self.lt_active[slot_idx] = false;
        self.rt_active[slot_idx] = false;
        self.apply_slot_desired(slot_idx, [None; KEY_COUNT])
    }

    pub fn release_all(&mut self) -> Result<(), String> {
        let mut first_err = None;
        for slot in 0..MAX_PLAYERS {
            if let Err(e) = self.release_slot(slot) {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn apply_slot_desired(
        &mut self,
        slot_idx: usize,
        desired: [Option<KeyBinding>; KEY_COUNT],
    ) -> Result<(), String> {
        if self.slot_held[slot_idx] == desired {
            return Ok(());
        }

        let mut deltas: Vec<(KeyBinding, i32)> = Vec::new();
        for i in 0..KEY_COUNT {
            let prev = self.slot_held[slot_idx][i];
            let next = desired[i];
            if prev == next {
                continue;
            }
            if let Some(k) = prev {
                if let Some(entry) = deltas.iter_mut().find(|(b, _)| *b == k) {
                    entry.1 -= 1;
                } else {
                    deltas.push((k, -1));
                }
            }
            if let Some(k) = next {
                if let Some(entry) = deltas.iter_mut().find(|(b, _)| *b == k) {
                    entry.1 += 1;
                } else {
                    deltas.push((k, 1));
                }
            }
        }

        let mut os_events: Vec<KeyEvent> = Vec::new();
        let mut temp_counts = self.active_counts.clone();
        for &(k, delta) in &deltas {
            if delta == 0 {
                continue;
            }
            let old_c = temp_counts.get(&k).copied().unwrap_or(0) as i32;
            let new_c = (old_c + delta).max(0);
            if old_c > 0 && new_c == 0 {
                os_events.push(KeyEvent {
                    binding: k,
                    key_up: true,
                });
            } else if old_c == 0 && new_c > 0 {
                os_events.push(KeyEvent {
                    binding: k,
                    key_up: false,
                });
            }
            if new_c == 0 {
                temp_counts.remove(&k);
            } else {
                temp_counts.insert(k, new_c.min(u8::MAX as i32) as u8);
            }
        }

        if os_events.is_empty() {
            self.active_counts = temp_counts;
            self.slot_held[slot_idx] = desired;
            return Ok(());
        }

        match self.backend.send_events(&os_events) {
            Ok(sent) if sent >= os_events.len() => {
                self.active_counts = temp_counts;
                self.slot_held[slot_idx] = desired;
                Ok(())
            }
            Ok(sent) => {
                for ev in &os_events[..sent] {
                    if ev.key_up {
                        self.active_counts.remove(&ev.binding);
                    } else {
                        self.active_counts.insert(ev.binding, 1);
                    }
                }
                for i in 0..KEY_COUNT {
                    if let Some(k) = desired[i] {
                        if self.active_counts.contains_key(&k) {
                            self.slot_held[slot_idx][i] = Some(k);
                        } else {
                            self.slot_held[slot_idx][i] = None;
                        }
                    } else if let Some(k) = self.slot_held[slot_idx][i] {
                        if !self.active_counts.contains_key(&k) {
                            self.slot_held[slot_idx][i] = None;
                        }
                    }
                }
                Err(format!(
                    "Partial keyboard injection ({sent}/{})",
                    os_events.len()
                ))
            }
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct MockBackend {
        events: Arc<Mutex<Vec<KeyEvent>>>,
        fail_after: Option<usize>,
    }

    impl KeyboardBackend for MockBackend {
        fn send_events(&self, events: &[KeyEvent]) -> Result<usize, String> {
            let mut log = self.events.lock().unwrap();
            if let Some(limit) = self.fail_after {
                let n = limit.min(events.len());
                log.extend_from_slice(&events[..n]);
                return Ok(n);
            }
            log.extend_from_slice(events);
            Ok(events.len())
        }
    }

    #[test]
    fn extended_keys_and_numpad_are_distinct() {
        let up = key_name_to_binding("Up").unwrap();
        let np8 = key_name_to_binding("Numpad8").unwrap();
        assert!(up.extended);
        assert!(!np8.extended);
        assert_ne!(up, np8);

        let enter = key_name_to_binding("Enter").unwrap();
        let np_enter = key_name_to_binding("NumpadEnter").unwrap();
        assert!(!enter.extended);
        assert!(np_enter.extended);
        assert_eq!(np_enter.scan_override, Some(0x1C));
        assert_ne!(enter, np_enter);

        assert!(key_name_to_binding("Delete").unwrap().extended);
        assert!(key_name_to_binding("Insert").unwrap().extended);
        assert!(key_name_to_binding("Home").unwrap().extended);
        assert!(key_name_to_binding("End").unwrap().extended);
        assert!(key_name_to_binding("PageUp").unwrap().extended);
        assert!(key_name_to_binding("PageDown").unwrap().extended);
        assert!(key_name_to_binding("RCtrl").unwrap().extended);
        assert!(key_name_to_binding("RAlt").unwrap().extended);
        assert!(key_name_to_binding("NumpadDivide").unwrap().extended);
        assert!(!key_name_to_binding("LCtrl").unwrap().extended);
        assert!(!key_name_to_binding("LAlt").unwrap().extended);
    }

    #[test]
    fn all_four_default_presets_compile_with_zero_cross_player_conflicts() {
        let p1 = KeyMap::player1_default();
        let p2 = KeyMap::player2_default();
        let p3 = KeyMap::player3_default();
        let p4 = KeyMap::player4_default();
        for map in [
            &p1,
            &p2,
            &p3,
            &p4,
            &KeyMap::fifa_preset(),
            &KeyMap::blur_preset(),
            &KeyMap::fighting_preset(1),
            &KeyMap::fighting_preset(2),
        ] {
            for (_, v) in map.fields() {
                assert!(is_valid_key_name(v), "invalid preset key: {v}");
            }
        }
        let conflicts = detect_keymap_conflicts(&[&p1, &p2, &p3, &p4]);
        assert!(conflicts.is_empty(), "unexpected conflicts: {conflicts:?}");

        let p2c = p2.compile();
        for dir in 0..4 {
            let db = p2c.bindings[dir].unwrap();
            for (btn, slot) in p2c.bindings.iter().enumerate().take(16).skip(4) {
                if let Some(bb) = slot {
                    assert_ne!(db, *bb, "P2 dir {dir} collides with btn {btn}");
                }
            }
        }
    }

    #[test]
    fn shared_key_refcounting_across_four_players() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut kb = SharedKeyboardState::new(Box::new(MockBackend {
            events: log.clone(),
            fail_after: None,
        }));
        let mut maps = [
            KeyMap::player1_default(),
            KeyMap::player2_default(),
            KeyMap::player3_default(),
            KeyMap::player4_default(),
        ];
        for m in &mut maps {
            m.a = "Space".into();
        }
        let compiled: [CompiledKeyMap; MAX_PLAYERS] = std::array::from_fn(|i| maps[i].compile());
        let space = key_name_to_binding("Space").unwrap();

        let press_a = GamepadReport {
            buttons: 0x1000,
            ..Default::default()
        };
        for (i, c) in compiled.iter().enumerate() {
            kb.apply_report(i, &press_a, c, 0.12).unwrap();
            assert_eq!(kb.held_count(space), (i + 1) as u8);
        }
        assert_eq!(log.lock().unwrap().len(), 1);

        kb.release_slot(0).unwrap();
        kb.release_slot(1).unwrap();
        kb.release_slot(2).unwrap();
        assert_eq!(kb.held_count(space), 1);
        assert_eq!(log.lock().unwrap().len(), 1);

        kb.release_slot(3).unwrap();
        assert_eq!(kb.held_count(space), 0);
        let evs = log.lock().unwrap();
        assert_eq!(evs.len(), 2);
        assert!(!evs[0].key_up && evs[0].binding == space);
        assert!(evs[1].key_up && evs[1].binding == space);
    }

    #[test]
    fn right_stick_hysteresis_and_independent_dpad_and_guide() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut kb = SharedKeyboardState::new(Box::new(MockBackend {
            events: log.clone(),
            fail_after: None,
        }));
        let mut m = KeyMap::player1_default();
        m.rs_up = "I".into();
        m.rs_right = "L".into();
        m.dpad_up = "Up".into();
        m.dpad_down = "Unbound".into();
        m.guide = "G".into();
        let c = m.compile();
        let i_key = key_name_to_binding("I").unwrap();
        let l_key = key_name_to_binding("L").unwrap();
        let up_key = key_name_to_binding("Up").unwrap();
        let g_key = key_name_to_binding("G").unwrap();

        // Enter threshold (~0.20 * 32767 = 6553): 7000 turns on I & L.
        kb.apply_report_with_thresholds(
            0,
            &GamepadReport {
                thumb_rx: 7000,
                thumb_ry: 7000,
                buttons: 0x0001 | 0x0002 | 0x0400, // dpadUp + dpadDown(unbound) + guide
                ..Default::default()
            },
            &c,
            0.12,
            0.20,
            80,
        )
        .unwrap();
        assert_eq!(kb.held_count(i_key), 1);
        assert_eq!(kb.held_count(l_key), 1);
        assert_eq!(kb.held_count(up_key), 1);
        assert_eq!(kb.held_count(g_key), 1);

        // Between exit (~4718) and enter (6553): stays held (hysteresis).
        kb.apply_report_with_thresholds(
            0,
            &GamepadReport {
                thumb_rx: 5500,
                thumb_ry: 5500,
                ..Default::default()
            },
            &c,
            0.12,
            0.20,
            80,
        )
        .unwrap();
        assert_eq!(kb.held_count(i_key), 1);
        assert_eq!(kb.held_count(l_key), 1);
        assert_eq!(kb.held_count(up_key), 0);
        assert_eq!(kb.held_count(g_key), 0);

        // Drop below exit threshold: releases right stick keys.
        kb.apply_report_with_thresholds(0, &GamepadReport::default(), &c, 0.12, 0.20, 80)
            .unwrap();
        assert_eq!(kb.held_count(i_key), 0);
        assert_eq!(kb.held_count(l_key), 0);
    }

    #[test]
    fn partial_send_input_does_not_commit_unsent_keys() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut kb = SharedKeyboardState::new(Box::new(MockBackend {
            events: log.clone(),
            fail_after: Some(1),
        }));
        let c1 = KeyMap::player1_default().compile();
        let press_ab = GamepadReport {
            buttons: 0x3000,
            ..Default::default()
        };
        let res = kb.apply_report(0, &press_ab, &c1, 0.12);
        assert!(res.is_err());
        assert_eq!(kb.active_bindings().len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn windows_map_virtual_key_and_extended_flags_are_distinct() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            INPUT_KEYBOARD, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
        };

        let make = |name: &str, key_up: bool| {
            let binding = key_name_to_binding(name).unwrap_or_else(|| panic!("missing {name}"));
            let input = build_win_input(&KeyEvent { binding, key_up });
            assert_eq!(input.r#type, INPUT_KEYBOARD);
            // SAFETY: input.r#type == INPUT_KEYBOARD initializes the `ki` union field.
            let ki = unsafe { input.Anonymous.ki };
            (ki.wScan, ki.dwFlags.0)
        };

        let ext = KEYEVENTF_EXTENDEDKEY.0;
        let up = KEYEVENTF_KEYUP.0;
        let sc = KEYEVENTF_SCANCODE.0;

        for (ext_name, base_name) in [
            ("Up", "Numpad8"),
            ("Down", "Numpad2"),
            ("Left", "Numpad4"),
            ("Right", "Numpad6"),
            ("NumpadEnter", "Enter"),
            ("RCtrl", "LCtrl"),
            ("RAlt", "LAlt"),
        ] {
            let (e_scan_dn, e_flags_dn) = make(ext_name, false);
            let (b_scan_dn, b_flags_dn) = make(base_name, false);
            assert!(
                e_flags_dn & sc != 0 && b_flags_dn & sc != 0,
                "scan code flag missing for {ext_name} ({e_scan_dn:#x}) / {base_name} ({b_scan_dn:#x})"
            );
            assert!(
                e_flags_dn & ext != 0,
                "{ext_name} must set KEYEVENTF_EXTENDEDKEY"
            );
            assert!(
                b_flags_dn & ext == 0,
                "{base_name} must NOT set KEYEVENTF_EXTENDEDKEY"
            );
            assert_ne!((e_scan_dn, e_flags_dn & ext), (b_scan_dn, b_flags_dn & ext));

            let (e_scan_up, e_flags_up) = make(ext_name, true);
            let (b_scan_up, b_flags_up) = make(base_name, true);
            assert_eq!(e_scan_up, e_scan_dn);
            assert_eq!(b_scan_up, b_scan_dn);
            assert!(e_flags_up & ext != 0 && e_flags_up & up != 0);
            assert!(b_flags_up & ext == 0 && b_flags_up & up != 0);
        }

        for name in [
            "Insert",
            "Delete",
            "Home",
            "End",
            "PageUp",
            "PageDown",
            "NumpadDivide",
        ] {
            let (s_dn, f_dn) = make(name, false);
            let (s_up, f_up) = make(name, true);
            assert_ne!(s_dn, 0, "{name} should resolve to a non-zero scan code");
            assert_eq!(s_dn, s_up);
            assert!(f_dn & sc != 0 && f_dn & ext != 0 && f_dn & up == 0);
            assert!(f_up & sc != 0 && f_up & ext != 0 && f_up & up != 0);
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_send_input_executes_without_panic_and_reports_result() {
        let backend = WinKeyboardBackend::new();
        assert_eq!(backend.send_events(&[]).unwrap(), 0);
        let f24 = KeyBinding {
            vk: 0x87,
            scan_override: None,
            extended: false,
        };
        let res = backend.send_events(&[KeyEvent {
            binding: f24,
            key_up: true,
        }]);
        match res {
            Ok(n) => assert_eq!(n, 1),
            Err(e) => assert!(
                e.contains("SendInput injected"),
                "unexpected WinKeyboardBackend error: {e}"
            ),
        }
    }
}
