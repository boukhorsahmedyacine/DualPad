use crate::config::PlayerSettings;
use crate::keyboard::KeyMap;
use crate::MAX_PLAYERS;
use serde::{Deserialize, Serialize};

pub const MAX_CUSTOM_PROFILES: usize = 32;
pub const MAX_PROFILE_IMPORT_BYTES: usize = 64 * 1024;
pub const MAX_PROFILE_ID_LEN: usize = 48;
pub const MAX_PROFILE_NAME_LEN: usize = 64;
pub const MAX_PROFILE_NAME_BYTES: usize = 256;
pub const MAX_PROFILE_DESC_LEN: usize = 240;
pub const MAX_PROFILE_DESC_BYTES: usize = 960;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ImportConflictPolicy {
    #[default]
    Reject,
    KeepBoth,
    Overwrite,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GameProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub built_in: bool,
    pub players: [PlayerSettings; MAX_PLAYERS],
}

impl GameProfile {
    pub fn validate(&self) -> Result<(), String> {
        let id = self.id.trim();
        if id.is_empty() || id.len() > MAX_PROFILE_ID_LEN {
            return Err(format!(
                "Profile id must be 1..={MAX_PROFILE_ID_LEN} characters"
            ));
        }
        if !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(
                "Profile id may only contain ASCII letters, digits, '-' or '_'".to_string(),
            );
        }
        let name = self.name.trim();
        let name_chars = name.chars().count();
        if name_chars == 0
            || name_chars > MAX_PROFILE_NAME_LEN
            || name.len() > MAX_PROFILE_NAME_BYTES
        {
            return Err(format!(
                "Profile name must be 1..={MAX_PROFILE_NAME_LEN} characters"
            ));
        }
        if name.chars().any(|c| c.is_control()) {
            return Err("Profile name may not contain control characters".to_string());
        }
        if self.description.chars().count() > MAX_PROFILE_DESC_LEN
            || self.description.len() > MAX_PROFILE_DESC_BYTES
        {
            return Err(format!(
                "Profile description must be at most {MAX_PROFILE_DESC_LEN} characters"
            ));
        }
        if self
            .description
            .chars()
            .any(|c| c.is_control() && !c.is_whitespace())
        {
            return Err("Profile description may not contain control characters".to_string());
        }
        for (idx, p) in self.players.iter().enumerate() {
            p.validate()
                .map_err(|e| format!("Profile P{}: {e}", idx + 1))?;
        }
        Ok(())
    }
}

/// Generate a globally unique, immutable custom profile identifier independent of the display name.
pub fn generate_custom_profile_id() -> String {
    let mut bytes = [0u8; 8];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut bytes);
    format!("prof-{}", hex::encode(bytes))
}

pub fn sanitize_profile_id(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else if ch.is_whitespace() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= MAX_PROFILE_ID_LEN {
            break;
        }
    }
    out.trim_matches('-').to_string()
}

fn make_player(
    _slot: usize,
    mode: &str,
    style: &str,
    deadzone: f32,
    trigger_threshold: u8,
    key_map: KeyMap,
) -> PlayerSettings {
    PlayerSettings {
        output_mode: mode.to_string(),
        style: style.to_string(),
        deadzone,
        right_deadzone: deadzone,
        trigger_threshold,
        rumble_enabled: true,
        rumble_intensity: 1.0,
        key_map,
    }
}

pub fn built_in_profiles(vigem_ok: bool) -> Vec<GameProfile> {
    let def_mode = if vigem_ok { "xbox" } else { "keyboard" };
    vec![
        GameProfile {
            id: "default".into(),
            name: "Default".into(),
            description: "Balanced 4-player setup using Xbox 360 controllers when ViGEmBus is ready (Keyboard fallback otherwise).".into(),
            built_in: true,
            players: std::array::from_fn(|i| {
                make_player(i + 1, def_mode, "ps", 0.12, 80, KeyMap::default_for_slot(i + 1))
            }),
        },
        GameProfile {
            id: "xbox-4p".into(),
            name: "Xbox 360 — Four Players".into(),
            description: "All four ports emulate Xbox 360 XInput controllers.".into(),
            built_in: true,
            players: std::array::from_fn(|i| {
                make_player(i + 1, "xbox", "xbox", 0.12, 80, KeyMap::default_for_slot(i + 1))
            }),
        },
        GameProfile {
            id: "ds4-4p".into(),
            name: "PlayStation 4 — Four Players".into(),
            description: "All four ports emulate DualShock 4 wired HID controllers via ViGEmBus (Sony VID 0x054C; PID 0x05C4 on P1/P3 and 0x09CC on P2/P4 — two supported PIDs, not four unique PIDs).".into(),
            built_in: true,
            players: std::array::from_fn(|i| {
                make_player(i + 1, "ds4", "ps", 0.12, 80, KeyMap::default_for_slot(i + 1))
            }),
        },
        GameProfile {
            id: "pes-compat".into(),
            name: "PES Compatibility Mode".into(),
            description: "Combines Xbox 360 and DualShock 4 virtual controllers (P1 Xbox, P2 DS4, P3 Xbox, P4 DS4) to improve differentiation in supported games.".into(),
            built_in: true,
            players: [
                make_player(1, "xbox", "xbox", 0.12, 80, KeyMap::player1_default()),
                make_player(2, "ds4", "ps", 0.12, 80, KeyMap::player2_default()),
                make_player(3, "xbox", "xbox", 0.12, 80, KeyMap::player3_default()),
                make_player(4, "ds4", "ps", 0.12, 80, KeyMap::player4_default()),
            ],
        },
        GameProfile {
            id: "fifa-football".into(),
            name: "FIFA / Football".into(),
            description: "Mixed Xbox/DS4 controllers with classic FIFA keyboard preset on Player 1.".into(),
            built_in: true,
            players: [
                make_player(1, "xbox", "xbox", 0.12, 75, KeyMap::fifa_preset()),
                make_player(2, "ds4", "ps", 0.12, 75, KeyMap::player2_default()),
                make_player(3, "xbox", "xbox", 0.12, 75, KeyMap::player3_default()),
                make_player(4, "ds4", "ps", 0.12, 75, KeyMap::player4_default()),
            ],
        },
        GameProfile {
            id: "blur-racing".into(),
            name: "Blur Racing".into(),
            description: "Lower stick deadzone and early trigger activation tuned for racing games.".into(),
            built_in: true,
            players: [
                make_player(1, "xbox", "xbox", 0.08, 60, KeyMap::blur_preset()),
                make_player(2, "ds4", "ps", 0.08, 60, KeyMap::player2_default()),
                make_player(3, "xbox", "xbox", 0.08, 60, KeyMap::player3_default()),
                make_player(4, "ds4", "ps", 0.08, 60, KeyMap::player4_default()),
            ],
        },
        GameProfile {
            id: "fighting-arcade".into(),
            name: "Fighting / Arcade".into(),
            description: "Crisp low-threshold fighting layout with dedicated arcade presets on P1 and P2.".into(),
            built_in: true,
            players: [
                make_player(1, "xbox", "ps", 0.10, 50, KeyMap::fighting_preset(1)),
                make_player(2, "ds4", "ps", 0.10, 50, KeyMap::fighting_preset(2)),
                make_player(3, "xbox", "ps", 0.10, 50, KeyMap::player3_default()),
                make_player(4, "ds4", "ps", 0.10, 50, KeyMap::player4_default()),
            ],
        },
        GameProfile {
            id: "keyboard-4p".into(),
            name: "Keyboard Multiplayer".into(),
            description: "All four ports drive non-conflicting keyboard presets without requiring ViGEmBus.".into(),
            built_in: true,
            players: std::array::from_fn(|i| {
                make_player(i + 1, "keyboard", "xbox", 0.14, 80, KeyMap::default_for_slot(i + 1))
            }),
        },
        GameProfile {
            id: "mixed-controllers".into(),
            name: "Mixed Controllers".into(),
            description: "P1 Xbox 360, P2 DualShock 4, P3 Keyboard, P4 Keyboard.".into(),
            built_in: true,
            players: [
                make_player(1, "xbox", "xbox", 0.12, 80, KeyMap::player1_default()),
                make_player(2, "ds4", "ps", 0.12, 80, KeyMap::player2_default()),
                make_player(3, "keyboard", "xbox", 0.14, 80, KeyMap::player3_default()),
                make_player(4, "keyboard", "xbox", 0.14, 80, KeyMap::player4_default()),
            ],
        },
    ]
}

pub fn all_profiles(custom: &[GameProfile], vigem_ok: bool) -> Vec<GameProfile> {
    let mut list = built_in_profiles(vigem_ok);
    for p in custom {
        let mut copy = p.clone();
        copy.built_in = false;
        list.push(copy);
    }
    list
}

pub fn find_profile(id: &str, custom: &[GameProfile], vigem_ok: bool) -> Option<GameProfile> {
    all_profiles(custom, vigem_ok)
        .into_iter()
        .find(|p| p.id == id)
}

pub fn is_built_in_id(id: &str) -> bool {
    matches!(
        id,
        "default"
            | "xbox-4p"
            | "ds4-4p"
            | "pes-compat"
            | "fifa-football"
            | "blur-racing"
            | "fighting-arcade"
            | "keyboard-4p"
            | "mixed-controllers"
    )
}

pub fn parse_import_profile(raw: &str) -> Result<GameProfile, String> {
    if raw.len() > MAX_PROFILE_IMPORT_BYTES {
        return Err(format!(
            "Profile JSON exceeds {MAX_PROFILE_IMPORT_BYTES} bytes"
        ));
    }
    let mut p: GameProfile = serde_json::from_str(raw).map_err(|e| format!("Invalid JSON: {e}"))?;
    p.built_in = false;
    let trimmed_id = p.id.trim();
    if trimmed_id.is_empty() || is_built_in_id(trimmed_id) {
        p.id = generate_custom_profile_id();
    } else {
        p.id = trimmed_id.to_string();
    }
    p.name = p.name.trim().to_string();
    p.validate()?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_nine_built_in_profiles_are_valid_and_pes_alternates() {
        let list = built_in_profiles(true);
        assert_eq!(list.len(), 9);
        for p in &list {
            assert!(p.validate().is_ok(), "profile {} invalid", p.id);
        }
        let pes = find_profile("pes-compat", &[], true).unwrap();
        assert_eq!(pes.players[0].output_mode, "xbox");
        assert_eq!(pes.players[1].output_mode, "ds4");
        assert_eq!(pes.players[2].output_mode, "xbox");
        assert_eq!(pes.players[3].output_mode, "ds4");
    }

    #[test]
    fn import_rejects_oversized_and_invalid_profiles() {
        let big = "a".repeat(MAX_PROFILE_IMPORT_BYTES + 1);
        assert!(parse_import_profile(&big).is_err());

        let mut p = find_profile("default", &[], true).unwrap();
        p.id = "my-custom".into();
        p.name = "My Custom".into();
        p.built_in = true;
        let json = serde_json::to_string(&p).unwrap();
        let imported = parse_import_profile(&json).unwrap();
        assert!(!imported.built_in);
        assert_eq!(imported.id, "my-custom");

        p.players[2].output_mode = "invalid".into();
        assert!(parse_import_profile(&serde_json::to_string(&p).unwrap()).is_err());
    }
}
