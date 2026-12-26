use crate::vigem::GamepadReport;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyMap {
    pub up: String,
    pub down: String,
    pub left: String,
    pub right: String,
    pub a: String,     // Cross
    pub b: String,     // Circle
    pub x: String,     // Square
    pub y: String,     // Triangle
    pub l1: String,
    pub r1: String,
    pub l2: String,
    pub r2: String,
    #[serde(default = "default_empty")]
    pub l3: String,
    #[serde(default = "default_empty")]
    pub r3: String,
    pub start: String,
    pub back: String,
}

fn default_empty() -> String {
    String::new()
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
}

#[derive(Default)]
pub struct KeyboardState {
    pressed_vks: HashSet<u16>,
}

pub fn key_name_to_vk(name: &str) -> Option<u16> {
    let n = name.trim().to_uppercase();
    if n.is_empty() || n == "NONE" || n == "UNBOUND" {
        return None;
    }
    if n.len() == 1 {
        let ch = n.chars().next()?;
        if ch.is_ascii_alphanumeric() {
            return Some(ch as u16);
        }
    }
    match n.as_str() {
        "SPACE" | " " => Some(0x20),
        "ENTER" | "RETURN" | "NUMPADENTER" => Some(0x0D),
        "TAB" => Some(0x09),
        "BACKSPACE" => Some(0x08),
        "ESC" | "ESCAPE" => Some(0x1B),
        "SHIFT" | "LSHIFT" | "SHIFTLEFT" => Some(0xA0),
        "RSHIFT" | "SHIFTRIGHT" => Some(0xA1),
        "CTRL" | "LCTRL" | "CONTROLLEFT" => Some(0xA2),
        "RCTRL" | "CONTROLRIGHT" => Some(0xA3),
        "ALT" | "LALT" | "ALTLEFT" => Some(0xA4),
        "RALT" | "ALTRIGHT" => Some(0xA5),
        "UP" | "ARROWUP" => Some(0x26),
        "DOWN" | "ARROWDOWN" => Some(0x28),
        "LEFT" | "ARROWLEFT" => Some(0x25),
        "RIGHT" | "ARROWRIGHT" => Some(0x27),
        "INSERT" => Some(0x2D),
        "DELETE" => Some(0x2E),
        "HOME" => Some(0x24),
        "END" => Some(0x23),
        "PAGEUP" => Some(0x21),
        "PAGEDOWN" => Some(0x22),
        "NUMPAD0" => Some(0x60),
        "NUMPAD1" => Some(0x61),
        "NUMPAD2" => Some(0x62),
        "NUMPAD3" => Some(0x63),
        "NUMPAD4" => Some(0x64),
        "NUMPAD5" => Some(0x65),
        "NUMPAD6" => Some(0x66),
        "NUMPAD7" => Some(0x67),
        "NUMPAD8" => Some(0x68),
        "NUMPAD9" => Some(0x69),
        "NUMPADADD" | "NUMPAD+" => Some(0x6B),
        "NUMPADSUBTRACT" | "NUMPAD-" => Some(0x6D),
        "NUMPADMULTIPLY" | "NUMPAD*" => Some(0x6A),
        "NUMPADDIVIDE" | "NUMPAD/" => Some(0x6F),
        "NUMPADDECIMAL" | "NUMPAD." => Some(0x6E),
        "F1" => Some(0x70),
        "F2" => Some(0x71),
        "F3" => Some(0x72),
        "F4" => Some(0x73),
        "F5" => Some(0x74),
        "F6" => Some(0x75),
        "F7" => Some(0x76),
        "F8" => Some(0x77),
        "F9" => Some(0x78),
        "F10" => Some(0x79),
        "F11" => Some(0x7A),
        "F12" => Some(0x7B),
        ";" | "SEMICOLON" => Some(0xBA),
        "=" | "EQUAL" => Some(0xBB),
        "," | "COMMA" => Some(0xBC),
        "-" | "MINUS" => Some(0xBD),
        "." | "PERIOD" => Some(0xBE),
        "/" | "SLASH" => Some(0xBF),
        "`" | "BACKQUOTE" => Some(0xC0),
        "[" | "BRACKETLEFT" => Some(0xDB),
        "\\" | "BACKSLASH" => Some(0xDC),
        "]" | "BRACKETRIGHT" => Some(0xDD),
        "'" | "QUOTE" => Some(0xDE),
        _ => None,
    }
}

impl KeyboardState {
    pub fn apply_report(&mut self, report: &GamepadReport, map: &KeyMap, deadzone: f32) {
        let mut desired: HashSet<u16> = HashSet::new();
        let dz = (deadzone.clamp(0.05, 0.5) * 32767.0) as i16;

        let mut check = |active: bool, key: &str| {
            if active {
                if let Some(vk) = key_name_to_vk(key) {
                    desired.insert(vk);
                }
            }
        };

        let b = report.buttons;
        check((b & 0x0001) != 0 || report.thumb_ly > dz, &map.up);
        check((b & 0x0002) != 0 || report.thumb_ly < -dz, &map.down);
        check((b & 0x0004) != 0 || report.thumb_lx < -dz, &map.left);
        check((b & 0x0008) != 0 || report.thumb_lx > dz, &map.right);
        check((b & 0x1000) != 0, &map.a);
        check((b & 0x2000) != 0, &map.b);
        check((b & 0x4000) != 0, &map.x);
        check((b & 0x8000) != 0, &map.y);
        check((b & 0x0100) != 0, &map.l1);
        check((b & 0x0200) != 0, &map.r1);
        check((b & 0x0040) != 0, &map.l3);
        check((b & 0x0080) != 0, &map.r3);
        check(report.left_trigger > 80, &map.l2);
        check(report.right_trigger > 80, &map.r2);
        check((b & 0x0010) != 0, &map.start);
        check((b & 0x0020) != 0, &map.back);

        self.sync_vks(desired);
    }

    pub fn release_all(&mut self) {
        self.sync_vks(HashSet::new());
    }

    #[cfg(windows)]
    fn sync_vks(&mut self, desired: HashSet<u16>) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
            KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MAPVK_VK_TO_VSC, VIRTUAL_KEY,
        };

        let mut inputs: Vec<INPUT> = Vec::new();

        for &vk in self.pressed_vks.difference(&desired) {
            let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(vk),
                        wScan: scan,
                        dwFlags: KEYEVENTF_KEYUP
                            | if scan != 0 {
                                KEYEVENTF_SCANCODE
                            } else {
                                Default::default()
                            },
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }

        for &vk in desired.difference(&self.pressed_vks) {
            let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(vk),
                        wScan: scan,
                        dwFlags: if scan != 0 {
                            KEYEVENTF_SCANCODE
                        } else {
                            Default::default()
                        },
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }

        if !inputs.is_empty() {
            unsafe {
                let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
            }
        }
        self.pressed_vks = desired;
    }

    #[cfg(not(windows))]
    fn sync_vks(&mut self, desired: HashSet<u16>) {
        self.pressed_vks = desired;
    }
}
