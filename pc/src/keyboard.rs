use crate::vigem::GamepadReport;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const KEY_COUNT: usize = 16;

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
}

impl KeyMap {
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
        ]
    }

    pub fn compile(&self) -> CompiledKeyMap {
        let f = self.fields();
        let mut bindings = [None; KEY_COUNT];
        for (i, (_, name)) in f.iter().enumerate() {
            bindings[i] = key_name_to_binding(name);
        }
        CompiledKeyMap { bindings }
    }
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

/// Shared host keyboard state coordinating both Player 1 and Player 2 via reference counting.
/// Zero heap allocations occur in the steady-state report path when keys do not change.
pub struct SharedKeyboardState {
    backend: Box<dyn KeyboardBackend>,
    slot_held: [[Option<KeyBinding>; KEY_COUNT]; 2],
    active_counts: HashMap<KeyBinding, u8>,
}

impl SharedKeyboardState {
    pub fn new(backend: Box<dyn KeyboardBackend>) -> Self {
        Self {
            backend,
            slot_held: [[None; KEY_COUNT]; 2],
            active_counts: HashMap::with_capacity(32),
        }
    }

    pub fn held_count(&self, binding: KeyBinding) -> u8 {
        self.active_counts.get(&binding).copied().unwrap_or(0)
    }

    pub fn active_bindings(&self) -> Vec<KeyBinding> {
        self.active_counts.keys().copied().collect()
    }

    /// Compute desired key states from a report using a pre-compiled key map.
    /// Digital thresholds match standard gameplay triggers and directional sticks.
    pub fn apply_report(
        &mut self,
        slot_idx: usize,
        report: &GamepadReport,
        map: &CompiledKeyMap,
        deadzone: f32,
    ) -> Result<(), String> {
        if slot_idx >= 2 {
            return Ok(());
        }
        let dz = (deadzone.clamp(0.05, 0.45) * 32767.0) as i16;
        let b = report.buttons;
        let active = [
            (b & 0x0001) != 0 || report.thumb_ly > dz,
            (b & 0x0002) != 0 || report.thumb_ly < -dz,
            (b & 0x0004) != 0 || report.thumb_lx < -dz,
            (b & 0x0008) != 0 || report.thumb_lx > dz,
            (b & 0x1000) != 0,
            (b & 0x2000) != 0,
            (b & 0x4000) != 0,
            (b & 0x8000) != 0,
            (b & 0x0100) != 0,
            (b & 0x0200) != 0,
            (b & 0x0040) != 0,
            (b & 0x0080) != 0,
            report.left_trigger > 80,
            report.right_trigger > 80,
            (b & 0x0010) != 0,
            (b & 0x0020) != 0,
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
        if slot_idx >= 2 {
            return Ok(());
        }
        self.apply_slot_desired(slot_idx, [None; KEY_COUNT])
    }

    pub fn release_all(&mut self) -> Result<(), String> {
        let mut first_err = None;
        if let Err(e) = self.release_slot(0) {
            first_err = Some(e);
        }
        if let Err(e) = self.release_slot(1) {
            if first_err.is_none() {
                first_err = Some(e);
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

        // Compute ref-count deltas for this slot's transition (previous -> desired).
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

        // Build OS events only when global count crosses 0 <-> >0.
        let mut os_events: Vec<KeyEvent> = Vec::new();
        // Track proposed new active_counts without mutating until backend confirms.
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

        let res = self.backend.send_events(&os_events);
        match res {
            Ok(sent) if sent >= os_events.len() => {
                self.active_counts = temp_counts;
                self.slot_held[slot_idx] = desired;
                Ok(())
            }
            Ok(sent) => {
                // Partial injection: only commit the OS transitions actually delivered.
                for ev in &os_events[..sent] {
                    if ev.key_up {
                        self.active_counts.remove(&ev.binding);
                    } else {
                        self.active_counts.insert(ev.binding, 1);
                    }
                }
                // Clear slot_held for uncommitted keydowns so next report retries them.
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
            Err(e) => {
                // Do not record failed events as pressed/released.
                Err(e)
            }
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
                if n < events.len() {
                    return Ok(n);
                }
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
    fn all_presets_compile_without_invalid_keys_and_p2_does_not_collide() {
        for map in [
            KeyMap::player1_default(),
            KeyMap::player2_default(),
            KeyMap::fifa_preset(),
            KeyMap::blur_preset(),
        ] {
            for (_, v) in map.fields() {
                assert!(is_valid_key_name(v), "invalid preset key: {v}");
            }
        }
        let p2 = KeyMap::player2_default().compile();
        // Arrow Up/Down/Left/Right (0..4) must differ from Numpad bindings (4..16)
        for dir in 0..4 {
            let db = p2.bindings[dir].unwrap();
            for (btn, slot) in p2.bindings.iter().enumerate().skip(4) {
                if let Some(bb) = slot {
                    assert_ne!(db, *bb, "P2 dir {dir} collides with btn {btn}");
                }
            }
        }
    }

    #[test]
    fn shared_key_refcounting_across_both_players() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut kb = SharedKeyboardState::new(Box::new(MockBackend {
            events: log.clone(),
            fail_after: None,
        }));
        let mut m1 = KeyMap::player1_default();
        m1.a = "Space".into();
        let mut m2 = KeyMap::player2_default();
        m2.a = "Space".into();
        let c1 = m1.compile();
        let c2 = m2.compile();
        let space = key_name_to_binding("Space").unwrap();

        let press_a = GamepadReport {
            buttons: 0x1000,
            ..Default::default()
        };
        let neutral = GamepadReport::default();

        kb.apply_report(0, &press_a, &c1, 0.12).unwrap();
        assert_eq!(kb.held_count(space), 1);
        kb.apply_report(1, &press_a, &c2, 0.12).unwrap();
        assert_eq!(kb.held_count(space), 2);
        // Only ONE keydown emitted
        assert_eq!(log.lock().unwrap().len(), 1);

        // P1 releases Space -> must stay held because P2 still holds it!
        kb.apply_report(0, &neutral, &c1, 0.12).unwrap();
        assert_eq!(kb.held_count(space), 1);
        assert_eq!(log.lock().unwrap().len(), 1);

        // P2 releases Space -> finally emit keyup
        kb.release_slot(1).unwrap();
        assert_eq!(kb.held_count(space), 0);
        let evs = log.lock().unwrap();
        assert_eq!(evs.len(), 2);
        assert!(!evs[0].key_up && evs[0].binding == space);
        assert!(evs[1].key_up && evs[1].binding == space);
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

        // Every extended vs non-extended pair must produce distinct (scan, extended_flag) tuples.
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

            // Extended bit must be preserved on key-up as well.
            let (e_scan_up, e_flags_up) = make(ext_name, true);
            let (b_scan_up, b_flags_up) = make(base_name, true);
            assert_eq!(e_scan_up, e_scan_dn);
            assert_eq!(b_scan_up, b_scan_dn);
            assert!(e_flags_up & ext != 0 && e_flags_up & up != 0);
            assert!(b_flags_up & ext == 0 && b_flags_up & up != 0);
        }

        // Navigation cluster & Numpad Divide must all carry KEYEVENTF_EXTENDEDKEY on down & up.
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
            assert!(
                f_dn & sc != 0 && f_dn & ext != 0 && f_dn & up == 0,
                "{name} down flags mismatch: {f_dn:#x}"
            );
            assert!(
                f_up & sc != 0 && f_up & ext != 0 && f_up & up != 0,
                "{name} up flags mismatch: {f_up:#x}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_send_input_executes_without_panic_and_reports_result() {
        let backend = WinKeyboardBackend::new();
        assert_eq!(backend.send_events(&[]).unwrap(), 0);
        // Send a harmless key-up for F24 (unassigned on standard desktops).
        // On interactive desktops SendInput returns Ok(1); in locked/Session 0 CI runners
        // Windows may legitimately return 0 (Err("SendInput injected 0/1 ...")).
        let f24_up = KeyEvent {
            binding: KeyBinding {
                vk: 0x87,
                scan_override: None,
                extended: false,
            },
            key_up: true,
        };
        match backend.send_events(&[f24_up]) {
            Ok(n) => assert_eq!(n, 1),
            Err(e) => assert!(
                e.contains("SendInput injected"),
                "unexpected Win32 keyboard error: {e}"
            ),
        }
    }
}
