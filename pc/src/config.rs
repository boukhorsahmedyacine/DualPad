use crate::keyboard::{is_valid_key_name, KeyMap};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

pub const SETTINGS_SCHEMA_VERSION: u32 = 2;
pub const MAX_DEADZONE: f32 = 0.45;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSettings {
    pub output_mode: String, // "xbox" | "keyboard"
    pub style: String,       // "ps" | "xbox"
    pub deadzone: f32,
    pub rumble_enabled: bool,
    pub key_map: KeyMap,
}

impl PlayerSettings {
    pub fn default_for_slot(slot: usize, vigem_ok: bool) -> Self {
        Self {
            output_mode: if vigem_ok {
                "xbox".to_string()
            } else {
                "keyboard".to_string()
            },
            style: "ps".to_string(),
            deadzone: 0.12,
            rumble_enabled: true,
            key_map: if slot == 1 {
                KeyMap::player1_default()
            } else {
                KeyMap::player2_default()
            },
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.output_mode != "xbox" && self.output_mode != "keyboard" {
            return Err("outputMode must be 'xbox' or 'keyboard'".to_string());
        }
        if self.style != "ps" && self.style != "xbox" {
            return Err("style must be 'ps' or 'xbox'".to_string());
        }
        if !self.deadzone.is_finite() || !(0.0..=MAX_DEADZONE).contains(&self.deadzone) {
            return Err(format!("deadzone must be between 0.0 and {MAX_DEADZONE}"));
        }
        validate_key_map(&self.key_map)
    }
}

pub fn validate_key_map(km: &KeyMap) -> Result<(), String> {
    for (field, val) in km.fields() {
        if !is_valid_key_name(val) {
            return Err(format!("Invalid key binding '{val}' for '{field}'"));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedSettings {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub players: [PlayerSettings; 2],
}

fn default_schema_version() -> u32 {
    SETTINGS_SCHEMA_VERSION
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedDeviceRecord {
    pub device_id_hex: String,
    pub device_name: String,
    pub device_key_hex: String,
    pub last_slot: u8,
    pub style: String,
    pub paired_at_epoch_s: u64,
    #[serde(default)]
    pub manually_disconnected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PersistedDevices {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub devices: HashMap<String, PairedDeviceRecord>,
}

pub struct LoadResult {
    pub settings: [PlayerSettings; 2],
    pub notice: Option<String>,
}

pub fn resolve_config_dir() -> PathBuf {
    if let Ok(override_dir) = std::env::var("DUALPAD_CONFIG_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            if !local.trim().is_empty() {
                return PathBuf::from(local).join("DualPad");
            }
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg).join("dualpad");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home).join(".config").join("dualpad");
            }
        }
    }
    PathBuf::from(".")
}

pub fn settings_path_in(dir: &Path) -> PathBuf {
    dir.join("dualpad_settings.json")
}

pub fn devices_path_in(dir: &Path) -> PathBuf {
    dir.join("dualpad_devices.json")
}

pub fn is_valid_apk_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("apk"))
            .unwrap_or(false)
}

fn is_unsigned_apk_name(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.to_ascii_lowercase().contains("unsigned"))
        .unwrap_or(false)
}

/// Discover an installable DualPad APK from explicit override, executable-relative package
/// layout (`windows/dualpad-pc.exe` + `android/DualPad.apk`), or working-directory fallbacks.
/// Unsigned APKs are never auto-selected unless explicitly passed via `env_override`.
pub fn resolve_apk_path_from(
    env_override: Option<&str>,
    exe_path: Option<&Path>,
    cwd: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(raw) = env_override {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let explicit = PathBuf::from(trimmed);
            if is_valid_apk_file(&explicit) {
                return Some(explicit);
            }
            return None;
        }
    }

    const APK_NAMES: [&str; 4] = [
        "DualPad.apk",
        "DualPad-v1.1.0-beta.1.apk",
        "DualPad-v1.1.0.apk",
        "DualPad-v1.1.0-dev-signed.apk",
    ];

    let mut candidates = Vec::new();
    if let Some(exe) = exe_path {
        if let Some(dir) = exe.parent() {
            for name in APK_NAMES {
                candidates.push(dir.join(name));
            }
            if let Some(parent) = dir.parent() {
                for name in APK_NAMES {
                    candidates.push(parent.join("android").join(name));
                }
                for name in APK_NAMES {
                    candidates.push(parent.join(name));
                }
            }
        }
    }
    if let Some(cur) = cwd {
        for name in APK_NAMES {
            candidates.push(cur.join(name));
        }
        for name in APK_NAMES {
            candidates.push(cur.join("android").join(name));
        }
        for name in APK_NAMES {
            candidates.push(cur.join("..").join(name));
        }
        for dist_dir in ["DualPad-v1.1.0-beta.1", "DualPad-v1.1.0"] {
            for name in APK_NAMES {
                candidates.push(cur.join("dist").join(dist_dir).join("android").join(name));
            }
        }
    }

    candidates
        .into_iter()
        .find(|p| is_valid_apk_file(p) && !is_unsigned_apk_name(p))
}

pub fn resolve_apk_path() -> Option<PathBuf> {
    let env_val = std::env::var("DUALPAD_APK_PATH").ok();
    let exe = std::env::current_exe().ok();
    let cwd = std::env::current_dir().ok();
    resolve_apk_path_from(env_val.as_deref(), exe.as_deref(), cwd.as_deref())
}

pub fn legacy_settings_path() -> Option<PathBuf> {
    let exe_candidate = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("dualpad_settings.json")));
    if let Some(ref p) = exe_candidate {
        if p.exists() {
            return exe_candidate;
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        let cwd_candidate = cwd.join("dualpad_settings.json");
        if cwd_candidate.exists() {
            return Some(cwd_candidate);
        }
    }
    exe_candidate
}

pub fn atomic_write_file(
    target: &Path,
    content: &[u8],
    restrict_perms: bool,
) -> Result<(), String> {
    use std::io::Write;
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config dir {}: {e}", parent.display()))?;
        }
    }
    let tmp = target.with_extension("json.tmp");
    {
        let mut f = std::fs::File::create(&tmp)
            .map_err(|e| format!("Failed to create temp file {}: {e}", tmp.display()))?;
        f.write_all(content)
            .map_err(|e| format!("Failed to write temp file {}: {e}", tmp.display()))?;
        f.sync_all()
            .map_err(|e| format!("Failed to sync temp file {}: {e}", tmp.display()))?;
    }

    #[cfg(unix)]
    if restrict_perms {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = restrict_perms;

    std::fs::rename(&tmp, target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Failed to replace {}: {e}", target.display())
    })
}

fn parse_and_validate_settings(raw: &str, vigem_ok: bool) -> Result<[PlayerSettings; 2], String> {
    let mut parsed: PersistedSettings = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    for p in &mut parsed.players {
        p.validate()?;
        if !vigem_ok {
            p.output_mode = "keyboard".to_string();
        }
    }
    Ok(parsed.players)
}

/// Load settings from `config_dir`, migrating a legacy v1.0 file if present without deleting it.
pub fn load_settings_with_migration(
    config_dir: &Path,
    legacy_path: Option<&Path>,
    vigem_ok: bool,
) -> LoadResult {
    let target = settings_path_in(config_dir);
    if target.exists() {
        match std::fs::read_to_string(&target) {
            Ok(raw) => match parse_and_validate_settings(&raw, vigem_ok) {
                Ok(settings) => {
                    return LoadResult {
                        settings,
                        notice: None,
                    };
                }
                Err(e) => {
                    let backup = target.with_extension("json.corrupt");
                    let _ = std::fs::copy(&target, &backup);
                    return LoadResult {
                        settings: [
                            PlayerSettings::default_for_slot(1, vigem_ok),
                            PlayerSettings::default_for_slot(2, vigem_ok),
                        ],
                        notice: Some(format!(
                            "Corrupt settings ({e}); backed up to {} and loaded defaults",
                            backup.display()
                        )),
                    };
                }
            },
            Err(e) => {
                return LoadResult {
                    settings: [
                        PlayerSettings::default_for_slot(1, vigem_ok),
                        PlayerSettings::default_for_slot(2, vigem_ok),
                    ],
                    notice: Some(format!("Could not read settings ({e}); loaded defaults")),
                };
            }
        }
    }

    // Attempt safe migration from legacy executable-adjacent (or cwd) dualpad_settings.json
    if let Some(leg) = legacy_path {
        if leg.exists() && leg != target {
            match std::fs::read_to_string(leg) {
                Ok(raw) => match parse_and_validate_settings(&raw, vigem_ok) {
                    Ok(settings) => {
                        let payload = PersistedSettings {
                            schema_version: SETTINGS_SCHEMA_VERSION,
                            players: settings.clone(),
                        };
                        match serde_json::to_vec_pretty(&payload) {
                            Ok(json) => {
                                if let Err(e) = atomic_write_file(&target, &json, false) {
                                    return LoadResult {
                                        settings,
                                        notice: Some(format!(
                                            "Loaded legacy settings from {} (migration write failed: {e})",
                                            leg.display()
                                        )),
                                    };
                                }
                            }
                            Err(e) => {
                                return LoadResult {
                                    settings,
                                    notice: Some(format!(
                                        "Loaded legacy settings from {} (migration serialize failed: {e})",
                                        leg.display()
                                    )),
                                };
                            }
                        }
                        return LoadResult {
                            settings,
                            notice: Some(format!(
                                "Migrated legacy v1.0 settings from {} to {} (original preserved)",
                                leg.display(),
                                target.display()
                            )),
                        };
                    }
                    Err(e) => {
                        return LoadResult {
                            settings: [
                                PlayerSettings::default_for_slot(1, vigem_ok),
                                PlayerSettings::default_for_slot(2, vigem_ok),
                            ],
                            notice: Some(format!(
                                "Skipped corrupt/invalid legacy settings at {} ({e}); original preserved and defaults loaded",
                                leg.display()
                            )),
                        };
                    }
                },
                Err(e) => {
                    return LoadResult {
                        settings: [
                            PlayerSettings::default_for_slot(1, vigem_ok),
                            PlayerSettings::default_for_slot(2, vigem_ok),
                        ],
                        notice: Some(format!(
                            "Could not read legacy settings at {} ({e}); loaded defaults",
                            leg.display()
                        )),
                    };
                }
            }
        }
    }

    LoadResult {
        settings: [
            PlayerSettings::default_for_slot(1, vigem_ok),
            PlayerSettings::default_for_slot(2, vigem_ok),
        ],
        notice: None,
    }
}

pub fn load_paired_devices(config_dir: &Path) -> HashMap<String, PairedDeviceRecord> {
    let path = devices_path_in(config_dir);
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(parsed) = serde_json::from_str::<PersistedDevices>(&raw) {
            return parsed.devices;
        }
    }
    HashMap::new()
}

pub fn save_paired_devices(
    config_dir: &Path,
    devices: &HashMap<String, PairedDeviceRecord>,
) -> Result<(), String> {
    let payload = PersistedDevices {
        schema_version: SETTINGS_SCHEMA_VERSION,
        devices: devices.clone(),
    };
    let json = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
    atomic_write_file(&devices_path_in(config_dir), &json, true)
}

enum PersistJob {
    Settings(Box<[PlayerSettings; 2]>),
    Devices(HashMap<String, PairedDeviceRecord>),
    Flush(tokio::sync::oneshot::Sender<()>),
}

/// Serialized async config writer ensuring older writes never overwrite newer snapshots and disk
/// I/O never happens while holding gameplay mutexes.
#[derive(Clone)]
pub struct ConfigWriter {
    tx: mpsc::UnboundedSender<PersistJob>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl ConfigWriter {
    pub fn spawn(config_dir: PathBuf) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<PersistJob>();
        let last_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let err_clone = last_error.clone();

        tokio::spawn(async move {
            while let Some(job) = rx.recv().await {
                let mut latest_settings = None;
                let mut latest_devices = None;
                let mut flushes = Vec::new();

                let push =
                    |j: PersistJob,
                     ls: &mut Option<[PlayerSettings; 2]>,
                     ld: &mut Option<HashMap<String, PairedDeviceRecord>>,
                     fl: &mut Vec<tokio::sync::oneshot::Sender<()>>| match j {
                        PersistJob::Settings(s) => *ls = Some(*s),
                        PersistJob::Devices(d) => *ld = Some(d),
                        PersistJob::Flush(ch) => fl.push(ch),
                    };

                push(job, &mut latest_settings, &mut latest_devices, &mut flushes);
                while let Ok(next) = rx.try_recv() {
                    push(
                        next,
                        &mut latest_settings,
                        &mut latest_devices,
                        &mut flushes,
                    );
                }

                if let Some(settings) = latest_settings {
                    let dir = config_dir.clone();
                    let err_ref = err_clone.clone();
                    let res = tokio::task::spawn_blocking(move || {
                        let payload = PersistedSettings {
                            schema_version: SETTINGS_SCHEMA_VERSION,
                            players: settings,
                        };
                        let json = serde_json::to_vec_pretty(&payload)
                            .map_err(|e| format!("Failed to serialize settings: {e}"))?;
                        atomic_write_file(&settings_path_in(&dir), &json, false)
                    })
                    .await
                    .unwrap_or_else(|e| Err(format!("Writer task failed: {e}")));
                    *err_ref.lock().unwrap() = res.err();
                }

                if let Some(devices) = latest_devices {
                    let dir = config_dir.clone();
                    let err_ref = err_clone.clone();
                    let res =
                        tokio::task::spawn_blocking(move || save_paired_devices(&dir, &devices))
                            .await
                            .unwrap_or_else(|e| Err(format!("Devices writer task failed: {e}")));
                    if let Err(e) = res {
                        *err_ref.lock().unwrap() = Some(e);
                    }
                }

                for ch in flushes {
                    let _ = ch.send(());
                }
            }
        });

        Self { tx, last_error }
    }

    pub fn save_settings(&self, settings: [PlayerSettings; 2]) {
        let _ = self.tx.send(PersistJob::Settings(Box::new(settings)));
    }

    pub fn save_devices(&self, devices: HashMap<String, PairedDeviceRecord>) {
        let _ = self.tx.send(PersistJob::Devices(devices));
    }

    pub async fn flush(&self) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if self.tx.send(PersistJob::Flush(tx)).is_ok() {
            let _ = rx.await;
        }
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().unwrap().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("dualpad-cfg-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn validates_settings_strictly() {
        let mut s = PlayerSettings::default_for_slot(1, true);
        assert!(s.validate().is_ok());

        s.output_mode = "bluetooth".into();
        assert!(s.validate().is_err());
        s.output_mode = "keyboard".into();

        s.deadzone = 0.80;
        assert!(s.validate().is_err());
        s.deadzone = f32::NAN;
        assert!(s.validate().is_err());
        s.deadzone = 0.25;

        s.key_map.a = "<img src=x onerror=alert(1)>".into();
        assert!(s.validate().is_err());
        s.key_map.a = "".into(); // explicit unbound allowed
        assert!(s.validate().is_ok());
    }

    #[test]
    fn migrates_legacy_settings_and_preserves_original() {
        let dir = temp_dir("migrate");
        let legacy_dir = temp_dir("legacy");
        let legacy_file = legacy_dir.join("dualpad_settings.json");
        let legacy_json = serde_json::json!({
            "players": [
                {
                    "outputMode": "keyboard",
                    "style": "xbox",
                    "deadzone": 0.22,
                    "rumbleEnabled": false,
                    "keyMap": KeyMap::fifa_preset()
                },
                {
                    "outputMode": "xbox",
                    "style": "ps",
                    "deadzone": 0.15,
                    "rumbleEnabled": true,
                    "keyMap": KeyMap::player2_default()
                }
            ]
        });
        let raw = serde_json::to_string_pretty(&legacy_json).unwrap();
        std::fs::write(&legacy_file, &raw).unwrap();

        let loaded = load_settings_with_migration(&dir, Some(&legacy_file), true);
        assert_eq!(loaded.settings[0].style, "xbox");
        assert!((loaded.settings[0].deadzone - 0.22).abs() < 0.001);
        assert!(!loaded.settings[0].rumble_enabled);
        assert!(settings_path_in(&dir).exists());
        assert!(legacy_file.exists());
        assert_eq!(std::fs::read_to_string(&legacy_file).unwrap(), raw);
        assert!(loaded.notice.unwrap().contains("Migrated legacy"));

        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(legacy_dir);
    }

    #[test]
    fn corrupt_settings_backs_up_and_loads_defaults() {
        let dir = temp_dir("corrupt");
        let path = settings_path_in(&dir);
        std::fs::write(&path, "{not valid json").unwrap();

        let loaded = load_settings_with_migration(&dir, None, false);
        assert_eq!(loaded.settings[0].output_mode, "keyboard");
        assert!(path.with_extension("json.corrupt").exists());
        assert!(loaded.notice.unwrap().contains("Corrupt settings"));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn resolve_apk_path_discovers_extracted_package_layout_without_env() {
        let root = temp_dir("pkg-layout");
        let win_dir = root.join("DualPad-v1.1.0").join("windows");
        let android_dir = root.join("DualPad-v1.1.0").join("android");
        let unrelated_cwd = root.join("unrelated-cwd");
        std::fs::create_dir_all(&win_dir).unwrap();
        std::fs::create_dir_all(&android_dir).unwrap();
        std::fs::create_dir_all(&unrelated_cwd).unwrap();

        let fake_exe = win_dir.join("dualpad-pc.exe");
        std::fs::write(&fake_exe, b"exe").unwrap();

        // Unsigned APK must NOT be auto-selected without DUALPAD_APK_PATH override.
        let unsigned_apk = android_dir.join("DualPad-v1.1.0-unsigned.apk");
        std::fs::write(&unsigned_apk, b"unsigned").unwrap();
        assert_eq!(
            resolve_apk_path_from(None, Some(&fake_exe), Some(&unrelated_cwd)),
            None
        );
        // Explicit env override still works for testing/custom paths.
        assert_eq!(
            resolve_apk_path_from(
                Some(unsigned_apk.to_str().unwrap()),
                Some(&fake_exe),
                Some(&unrelated_cwd)
            ),
            Some(unsigned_apk.clone())
        );

        // Testing package DualPad.apk in sibling android/ directory is discovered automatically.
        let testing_apk = android_dir.join("DualPad.apk");
        std::fs::write(&testing_apk, b"dev-signed-apk").unwrap();
        assert_eq!(
            resolve_apk_path_from(None, Some(&fake_exe), Some(&unrelated_cwd)),
            Some(testing_apk.clone())
        );

        // Versioned dev-signed APK name also works if DualPad.apk is absent.
        std::fs::remove_file(&testing_apk).unwrap();
        let ver_apk = android_dir.join("DualPad-v1.1.0-dev-signed.apk");
        std::fs::write(&ver_apk, b"dev-signed-ver").unwrap();
        assert_eq!(
            resolve_apk_path_from(None, Some(&fake_exe), Some(&unrelated_cwd)),
            Some(ver_apk)
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn legacy_migration_handles_missing_l3_r3_and_reports_corrupt_legacy_notice() {
        let dir = temp_dir("mig-v10-min");
        let legacy_dir = temp_dir("legacy-v10-min");
        let legacy_file = legacy_dir.join("dualpad_settings.json");

        // v1.0 schema omits schemaVersion and l3/r3 fields.
        let legacy_raw = r#"{
          "players": [
            {
              "outputMode": "keyboard",
              "style": "xbox",
              "deadzone": 0.18,
              "rumbleEnabled": true,
              "keyMap": {
                "up": "W", "down": "S", "left": "A", "right": "D",
                "a": "Space", "b": "K", "x": "J", "y": "I",
                "l1": "Q", "r1": "E", "l2": "LShift", "r2": "L",
                "start": "Enter", "back": "Tab"
              }
            },
            {
              "outputMode": "xbox",
              "style": "ps",
              "deadzone": 0.12,
              "rumbleEnabled": false,
              "keyMap": {
                "up": "Up", "down": "Down", "left": "Left", "right": "Right",
                "a": "Numpad1", "b": "Numpad2", "x": "Numpad4", "y": "Numpad5",
                "l1": "Numpad7", "r1": "Numpad9", "l2": "Numpad0", "r2": "Numpad3",
                "start": "NumpadEnter", "back": "Backspace"
              }
            }
          ]
        }"#;
        std::fs::write(&legacy_file, legacy_raw).unwrap();
        let loaded = load_settings_with_migration(&dir, Some(&legacy_file), true);
        assert_eq!(loaded.settings[0].key_map.l3, "");
        assert_eq!(loaded.settings[0].key_map.r3, "");
        assert_eq!(loaded.settings[0].style, "xbox");
        assert!(loaded.notice.unwrap().contains("Migrated legacy"));
        assert_eq!(std::fs::read_to_string(&legacy_file).unwrap(), legacy_raw);

        // Corrupt legacy file surfaces an explicit notice and stays untouched.
        let dir2 = temp_dir("mig-v10-bad");
        std::fs::write(&legacy_file, "{bad legacy json").unwrap();
        let bad = load_settings_with_migration(&dir2, Some(&legacy_file), false);
        assert_eq!(bad.settings[0].output_mode, "keyboard");
        assert!(bad
            .notice
            .unwrap()
            .contains("Skipped corrupt/invalid legacy"));
        assert_eq!(
            std::fs::read_to_string(&legacy_file).unwrap(),
            "{bad legacy json"
        );

        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(dir2);
        let _ = std::fs::remove_dir_all(legacy_dir);
    }
}
