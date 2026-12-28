use crate::config::{
    load_paired_devices, load_settings_with_migration, ConfigWriter, PairedDeviceRecord,
    PlayerSettings,
};
use crate::deadzone::apply_radial_deadzone;
use crate::keyboard::{CompiledKeyMap, KeyboardBackend, SharedKeyboardState};
use crate::network::get_network_interfaces;
use crate::protocol::{
    decode_disconnect, decode_input_report, decode_ping, decode_style_update,
    encode_disconnect_notice, encode_pair_ack, encode_pong, encode_status_event, format_qr_uri,
    manual_auth_key, parse_header, parse_pair_req_unverified, peek_session_id, verify_tag,
    wrap_device_key, wrap_session_key, DisconnectNoticePacket, PairAck, PairReq, PairStatus,
    PongPacket, ProtocolError, StatusEventPacket, DISC_REASON_USER_EXIT, MSG_DISCONNECT,
    MSG_INPUT_REPORT, MSG_PAIR_REQ, MSG_PING, MSG_STYLE_UPDATE, NOTICE_DEVICE_FORGOTTEN,
    NOTICE_MANUAL_DISCONNECT, NOTICE_SERVER_SHUTDOWN, NOTICE_SESSION_EXPIRED,
    PAIR_FLAG_USER_INITIATED, PAIR_MODE_MANUAL, PAIR_MODE_QR, PAIR_MODE_RECONNECT,
    PONG_FLAG_INPUT_STALE, PONG_FLAG_XBOX_READY, STATUS_FLAG_RUMBLE_VALID,
    STATUS_FLAG_SLOT_CHANGED, STATUS_FLAG_STYLE_CHANGED, STYLE_PS, STYLE_UNCHANGED, STYLE_XBOX,
};
use crate::vigem::{ControllerReadyState, DriverState, GamepadOutput, GamepadReport};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use tokio::net::UdpSocket;
use tokio::sync::broadcast;

pub const DEFAULT_INPUT_FRESHNESS_TIMEOUT: Duration = Duration::from_millis(300);
pub const DEFAULT_SESSION_TIMEOUT: Duration = Duration::from_secs(10);
pub const RUMBLE_REFRESH_INTERVAL: Duration = Duration::from_millis(1500);
pub const TEST_RUMBLE_DURATION: Duration = Duration::from_millis(350);
pub const QR_INVITE_TTL: Duration = Duration::from_secs(120);
pub const MANUAL_CODE_TTL: Duration = Duration::from_secs(120);
pub const PENDING_APPROVAL_TTL: Duration = Duration::from_secs(60);
pub const APPROVED_CACHE_TTL: Duration = Duration::from_secs(15);
pub const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(60);
pub const RATE_LIMIT_MAX_ATTEMPTS: usize = 10;
pub const MAX_QR_INVITES: usize = 8;
pub const MAX_PENDING_APPROVALS: usize = 8;
pub const MAX_APPROVED_CACHE: usize = 16;
pub const MAX_MANUAL_FAILURES: u32 = 5;
pub const APK_SHARE_DURATION: Duration = Duration::from_secs(600);

fn epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    rand::rngs::OsRng.fill_bytes(&mut out);
    out
}

fn random_u64() -> u64 {
    loop {
        let val = rand::rngs::OsRng.next_u64();
        if val != 0 {
            return val;
        }
    }
}

fn random_manual_code() -> String {
    let n = rand::rngs::OsRng.next_u32() % 1_000_000;
    format!("{n:06}")
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSnapshot {
    pub slot: usize, // 1 or 2
    pub connected: bool,
    pub connection_state: String,
    pub device_id: String,
    pub device_name: String,
    pub addr: String,
    pub virtual_plugged: bool,
    pub controller_state: String,
    pub input_stale: bool,
    pub packets_per_sec: u32,
    pub dup_packets: u64,
    pub ooo_packets: u64,
    pub rumble_active: bool,
    pub last_error: Option<String>,
    pub settings: PlayerSettings,
    pub report: GamepadReport,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingApprovalView {
    pub request_id: String,
    pub device_id: String,
    pub device_name: String,
    pub addr: String,
    pub pref_slot: u8,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedDeviceView {
    pub device_id: String,
    pub device_name: String,
    pub last_slot: u8,
    pub style: String,
    pub connected: bool,
    pub active_slot: Option<usize>,
    pub paired_at_epoch_s: u64,
    pub manually_disconnected: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QrInviteResponse {
    pub invite_id: String,
    pub qr_uri: String,
    pub pref_slot: u8,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualCodeResponse {
    pub code: String,
    pub host: String,
    pub udp_port: u16,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkShareStatus {
    pub enabled: bool,
    pub apk_available: bool,
    pub apk_url: String,
    pub sha256: Option<String>,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone)]
pub struct ActiveSession {
    pub session_id: u64,
    pub session_key: [u8; 32],
    pub device_id: [u8; 16],
    pub device_name: String,
    pub addr: SocketAddr,
    pub last_activity_at: Instant,
    pub last_input_at: Instant,
    pub last_ping_at: Option<Instant>,
    pub last_input_seq: u32,
    pub last_ctrl_seq: u32,
    pub server_seq: u32,
}

struct PlayerSlot {
    session: Option<ActiveSession>,
    output_gen: u64,
    settings: PlayerSettings,
    compiled_map: CompiledKeyMap,
    report: GamepadReport,
    input_stale: bool,
    connection_state: String,
    packets_this_sec: u32,
    packets_per_sec: u32,
    dup_packets: u64,
    ooo_packets: u64,
    rumble_active: bool,
    game_rumble_large: u8,
    game_rumble_small: u8,
    last_rumble_tx_at: Option<Instant>,
    test_rumble_until: Option<Instant>,
    last_error: Option<String>,
    controller_state: ControllerReadyState,
}

impl PlayerSlot {
    fn new(settings: PlayerSettings) -> Self {
        let compiled_map = settings.key_map.compile();
        Self {
            session: None,
            output_gen: 1,
            settings,
            compiled_map,
            report: GamepadReport::default(),
            input_stale: false,
            connection_state: "waiting".to_string(),
            packets_this_sec: 0,
            packets_per_sec: 0,
            dup_packets: 0,
            ooo_packets: 0,
            rumble_active: false,
            game_rumble_large: 0,
            game_rumble_small: 0,
            last_rumble_tx_at: None,
            test_rumble_until: None,
            last_error: None,
            controller_state: ControllerReadyState::Unplugged,
        }
    }
}

struct QrInvite {
    secret: [u8; 32],
    pref_slot: u8,
    expires_at: Instant,
    used: bool,
}

struct ManualCodeState {
    auth_key: [u8; 32],
    expires_at: Instant,
    failures: u32,
}

struct PendingApproval {
    request_id: String,
    device_id: [u8; 16],
    device_name: String,
    from: SocketAddr,
    pref_slot: u8,
    initial_style: u8,
    client_nonce: [u8; 16],
    req_tag: [u8; 16],
    auth_key: [u8; 32],
    expires_at: Instant,
}

struct ApprovedCacheEntry {
    device_id: [u8; 16],
    client_nonce: [u8; 16],
    req_tag: [u8; 16],
    packet: [u8; crate::protocol::PAIR_ACK_LEN],
    expires_at: Instant,
}

struct PairingStore {
    qr_invites: HashMap<u64, QrInvite>,
    manual_code: Option<ManualCodeState>,
    pending_approvals: HashMap<String, PendingApproval>,
    approved_cache: Vec<ApprovedCacheEntry>,
    paired_devices: HashMap<String, PairedDeviceRecord>,
    rate_limits: HashMap<IpAddr, VecDeque<Instant>>,
    legacy_client_warning: Option<String>,
    system_notice: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSettingsPatch {
    pub output_mode: Option<String>,
    pub style: Option<String>,
    pub deadzone: Option<f32>,
    pub rumble_enabled: Option<bool>,
    pub key_map: Option<crate::keyboard::KeyMap>,
}

/// Shared application state.
/// Lock order invariant: `slots` -> `keyboard` -> `pairing`.
/// NEVER hold any mutex across `vigem.*` calls, network sends, or disk I/O.
pub struct AppState {
    pub http_port: u16,
    pub udp_port: u16,
    pub apk_port: u16,
    pub admin_token: String,
    pub config_dir: PathBuf,
    pub apk_path: Option<PathBuf>,
    pub input_freshness_timeout: Duration,
    pub session_timeout: Duration,
    pub vigem: Arc<dyn GamepadOutput>,
    pub config_writer: ConfigWriter,
    slots: Mutex<[PlayerSlot; 2]>,
    keyboard: Mutex<SharedKeyboardState>,
    pairing: Mutex<PairingStore>,
    pub selected_ip: RwLock<String>,
    cached_active_ip: RwLock<String>,
    apk_sha256: RwLock<Option<String>>,
    apk_share_until: RwLock<Option<Instant>>,
    pub udp_socket: Arc<UdpSocket>,
    pub ws_tx: broadcast::Sender<String>,
    shutdown_flag: std::sync::atomic::AtomicBool,
}

impl AppState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        http_port: u16,
        udp_port: u16,
        apk_port: u16,
        config_dir: PathBuf,
        legacy_settings: Option<PathBuf>,
        apk_path: Option<PathBuf>,
        vigem: Arc<dyn GamepadOutput>,
        kb_backend: Box<dyn KeyboardBackend>,
        udp_socket: Arc<UdpSocket>,
    ) -> Arc<Self> {
        let vigem_ok = vigem.is_available();
        let loaded =
            load_settings_with_migration(&config_dir, legacy_settings.as_deref(), vigem_ok);
        let devices = load_paired_devices(&config_dir);
        let config_writer = ConfigWriter::spawn(config_dir.clone());
        let (ws_tx, _) = broadcast::channel::<String>(64);
        let admin_token = hex::encode(random_bytes::<32>());
        let initial_ip = get_network_interfaces()
            .first()
            .map(|i| i.address.clone())
            .unwrap_or_else(|| "127.0.0.1".to_string());
        let initial_sha256 = apk_path
            .as_ref()
            .filter(|p| p.is_file())
            .and_then(|p| crate::network::file_sha256_hex(p).ok());
        let rt_handle = tokio::runtime::Handle::try_current().ok();

        let state = Arc::new(Self {
            http_port,
            udp_port,
            apk_port,
            admin_token,
            config_dir,
            apk_path,
            input_freshness_timeout: DEFAULT_INPUT_FRESHNESS_TIMEOUT,
            session_timeout: DEFAULT_SESSION_TIMEOUT,
            vigem: vigem.clone(),
            config_writer,
            slots: Mutex::new([
                PlayerSlot::new(loaded.settings[0].clone()),
                PlayerSlot::new(loaded.settings[1].clone()),
            ]),
            keyboard: Mutex::new(SharedKeyboardState::new(kb_backend)),
            pairing: Mutex::new(PairingStore {
                qr_invites: HashMap::new(),
                manual_code: None,
                pending_approvals: HashMap::new(),
                approved_cache: Vec::new(),
                paired_devices: devices,
                rate_limits: HashMap::new(),
                legacy_client_warning: None,
                system_notice: loaded.notice,
            }),
            selected_ip: RwLock::new(String::new()),
            cached_active_ip: RwLock::new(initial_ip),
            apk_sha256: RwLock::new(initial_sha256),
            apk_share_until: RwLock::new(None),
            udp_socket,
            ws_tx,
            shutdown_flag: std::sync::atomic::AtomicBool::new(false),
        });

        let rt_handle_ctrl = rt_handle.clone();
        // Wire driver callbacks using the captured Tokio Handle so OS rumble threads can spawn tasks.
        let st_rumble = Arc::downgrade(&state);
        vigem.set_rumble_callback(Arc::new(move |slot_idx, large, small| {
            if let Some(st) = st_rumble.upgrade() {
                if let Some(handle) = rt_handle.as_ref() {
                    handle.spawn(async move {
                        st.handle_rumble_event(slot_idx, large, small).await;
                    });
                }
            }
        }));

        let st_ctrl = Arc::downgrade(&state);
        vigem.set_slot_state_callback(Arc::new(move |slot_idx, cstate| {
            if let Some(st) = st_ctrl.upgrade() {
                let stop_notify = {
                    let mut g = st.slots.lock().unwrap();
                    if slot_idx < 2 {
                        let lost = matches!(
                            cstate,
                            ControllerReadyState::Unplugged | ControllerReadyState::Error(_)
                        );
                        if let ControllerReadyState::Error(ref msg) = cstate {
                            g[slot_idx].last_error = Some(msg.clone());
                        }
                        g[slot_idx].controller_state = cstate;
                        if lost
                            && (g[slot_idx].rumble_active
                                || g[slot_idx].game_rumble_large > 0
                                || g[slot_idx].game_rumble_small > 0
                                || g[slot_idx].test_rumble_until.is_some())
                        {
                            Self::clear_rumble_state(&mut g[slot_idx]);
                            g[slot_idx].session.as_mut().map(|sess| {
                                sess.server_seq = sess.server_seq.wrapping_add(1);
                                let pkt = encode_status_event(
                                    &StatusEventPacket {
                                        session_id: sess.session_id,
                                        server_seq: sess.server_seq,
                                        assigned_slot: (slot_idx + 1) as u8,
                                        large_motor: 0,
                                        small_motor: 0,
                                        style_update: STYLE_UNCHANGED,
                                        event_flags: STATUS_FLAG_RUMBLE_VALID,
                                    },
                                    &sess.session_key,
                                );
                                (sess.addr, pkt)
                            })
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                };
                if let Some((addr, pkt)) = stop_notify {
                    if let Some(handle) = rt_handle_ctrl.as_ref() {
                        let sock = st.udp_socket.clone();
                        handle.spawn(async move {
                            let _ = sock.send_to(&pkt, addr).await;
                        });
                    }
                }
                st.broadcast_state();
            }
        }));

        state
    }

    pub fn refresh_active_ip(&self) -> (String, Vec<crate::network::NetInterface>) {
        let ifaces = get_network_interfaces();
        let selected = self
            .selected_ip
            .read()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default();
        let ip = if !selected.is_empty() {
            ifaces
                .iter()
                .find(|i| i.address == selected)
                .map(|m| m.address.clone())
                .or_else(|| ifaces.first().map(|i| i.address.clone()))
        } else {
            ifaces.first().map(|i| i.address.clone())
        }
        .unwrap_or_else(|| "127.0.0.1".to_string());
        if let Ok(mut cached) = self.cached_active_ip.write() {
            *cached = ip.clone();
        }
        (ip, ifaces)
    }

    pub fn active_ip(&self) -> String {
        self.cached_active_ip
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "127.0.0.1".to_string())
    }

    pub fn set_selected_ip(&self, ip: &str) -> Result<String, String> {
        let trimmed = ip.trim();
        let ifaces = get_network_interfaces();
        if !ifaces.iter().any(|i| i.address == trimmed) {
            return Err(format!(
                "Selected IP '{trimmed}' is not an active local adapter"
            ));
        }
        *self.selected_ip.write().unwrap() = trimmed.to_string();
        *self.cached_active_ip.write().unwrap() = trimmed.to_string();
        Ok(trimmed.to_string())
    }

    pub fn apk_share_status(&self) -> ApkShareStatus {
        let ip = self.active_ip();
        let sha256 = self.apk_sha256.read().unwrap().clone();
        let apk_available = sha256.is_some();
        let now = Instant::now();
        let expires_in_secs = self
            .apk_share_until
            .read()
            .unwrap()
            .and_then(|u| u.checked_duration_since(now))
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let enabled = expires_in_secs > 0 && apk_available;
        ApkShareStatus {
            enabled,
            apk_available,
            apk_url: format!("http://{}:{}/download/DualPad.apk", ip, self.apk_port),
            sha256,
            expires_in_secs,
        }
    }

    pub fn is_apk_share_enabled(&self) -> bool {
        let now = Instant::now();
        self.apk_share_until
            .read()
            .unwrap()
            .map(|u| u > now)
            .unwrap_or(false)
    }

    pub fn set_apk_share_enabled(&self, enable: bool) -> Result<ApkShareStatus, String> {
        if enable {
            let path = self
                .apk_path
                .as_ref()
                .filter(|p| p.is_file())
                .ok_or_else(|| "DualPad.apk was not found on disk".to_string())?;
            let hash = crate::network::file_sha256_hex(path)?;
            *self.apk_sha256.write().unwrap() = Some(hash);
            *self.apk_share_until.write().unwrap() = Some(Instant::now() + APK_SHARE_DURATION);
        } else {
            *self.apk_share_until.write().unwrap() = None;
        }
        self.broadcast_state();
        Ok(self.apk_share_status())
    }

    pub fn create_qr_invite(&self, pref_slot: u8) -> QrInviteResponse {
        let clamped_slot = pref_slot.min(2);
        let invite_id = random_u64();
        let secret = random_bytes::<32>();
        let expires_at = Instant::now() + QR_INVITE_TTL;
        {
            let mut p = self.pairing.lock().unwrap();
            let now = Instant::now();
            p.qr_invites
                .retain(|_, inv| !inv.used && inv.expires_at > now);
            while p.qr_invites.len() >= MAX_QR_INVITES {
                if let Some(oldest_key) = p
                    .qr_invites
                    .iter()
                    .min_by_key(|(_, v)| v.expires_at)
                    .map(|(k, _)| *k)
                {
                    p.qr_invites.remove(&oldest_key);
                } else {
                    break;
                }
            }
            p.qr_invites.insert(
                invite_id,
                QrInvite {
                    secret,
                    pref_slot: clamped_slot,
                    expires_at,
                    used: false,
                },
            );
        }
        let ip = self.active_ip();
        let qr_uri = format_qr_uri(&ip, self.udp_port, invite_id, &secret, clamped_slot);
        QrInviteResponse {
            invite_id: format!("{invite_id:016x}"),
            qr_uri,
            pref_slot: clamped_slot,
            expires_in_secs: QR_INVITE_TTL.as_secs(),
        }
    }

    pub fn create_manual_code(&self) -> ManualCodeResponse {
        let code = random_manual_code();
        let auth_key = manual_auth_key(&code);
        {
            let mut p = self.pairing.lock().unwrap();
            p.manual_code = Some(ManualCodeState {
                auth_key,
                expires_at: Instant::now() + MANUAL_CODE_TTL,
                failures: 0,
            });
        }
        ManualCodeResponse {
            code,
            host: self.active_ip(),
            udp_port: self.udp_port,
            expires_in_secs: MANUAL_CODE_TTL.as_secs(),
        }
    }

    pub fn snapshot_players(&self) -> [PlayerSnapshot; 2] {
        let guard = self.slots.lock().unwrap();
        let make = |idx: usize| {
            let slot = &guard[idx];
            let (connected, device_id, device_name, addr) = match &slot.session {
                Some(s) => (
                    true,
                    hex::encode(s.device_id),
                    s.device_name.clone(),
                    s.addr.ip().to_string(),
                ),
                None => (false, String::new(), String::new(), String::new()),
            };
            let controller_state = match &slot.controller_state {
                ControllerReadyState::Unplugged => "unplugged".to_string(),
                ControllerReadyState::Initializing => "initializing".to_string(),
                ControllerReadyState::Ready => "ready".to_string(),
                ControllerReadyState::Error(e) => format!("error:{e}"),
            };
            PlayerSnapshot {
                slot: idx + 1,
                connected,
                connection_state: slot.connection_state.clone(),
                device_id,
                device_name,
                addr,
                virtual_plugged: self.vigem.is_plugged(idx),
                controller_state,
                input_stale: slot.input_stale,
                packets_per_sec: slot.packets_per_sec,
                dup_packets: slot.dup_packets,
                ooo_packets: slot.ooo_packets,
                rumble_active: slot.rumble_active,
                last_error: slot.last_error.clone(),
                settings: slot.settings.clone(),
                report: slot.report,
            }
        };
        [make(0), make(1)]
    }

    pub fn pending_approvals_view(&self) -> Vec<PendingApprovalView> {
        let now = Instant::now();
        let mut p = self.pairing.lock().unwrap();
        p.pending_approvals.retain(|_, v| v.expires_at > now);
        p.pending_approvals
            .values()
            .map(|a| PendingApprovalView {
                request_id: a.request_id.clone(),
                device_id: hex::encode(a.device_id),
                device_name: a.device_name.clone(),
                addr: a.from.ip().to_string(),
                pref_slot: a.pref_slot,
                expires_in_secs: a.expires_at.saturating_duration_since(now).as_secs(),
            })
            .collect()
    }

    pub fn paired_devices_view(&self) -> Vec<PairedDeviceView> {
        let active: [Option<[u8; 16]>; 2] = {
            let g = self.slots.lock().unwrap();
            [
                g[0].session.as_ref().map(|s| s.device_id),
                g[1].session.as_ref().map(|s| s.device_id),
            ]
        };
        let p = self.pairing.lock().unwrap();
        let mut list: Vec<PairedDeviceView> = p
            .paired_devices
            .values()
            .map(|rec| {
                let mut active_slot = None;
                for (idx, a) in active.iter().enumerate() {
                    if let Some(id) = a {
                        if hex::encode(id) == rec.device_id_hex {
                            active_slot = Some(idx + 1);
                            break;
                        }
                    }
                }
                PairedDeviceView {
                    device_id: rec.device_id_hex.clone(),
                    device_name: rec.device_name.clone(),
                    last_slot: rec.last_slot,
                    style: rec.style.clone(),
                    connected: active_slot.is_some(),
                    active_slot,
                    paired_at_epoch_s: rec.paired_at_epoch_s,
                    manually_disconnected: rec.manually_disconnected,
                }
            })
            .collect();
        list.sort_by_key(|d| d.last_slot);
        list
    }

    fn clear_rumble_state(slot: &mut PlayerSlot) {
        slot.rumble_active = false;
        slot.game_rumble_large = 0;
        slot.game_rumble_small = 0;
        slot.last_rumble_tx_at = None;
        slot.test_rumble_until = None;
    }

    pub fn state_payload(&self) -> serde_json::Value {
        let (driver_available, driver_status, driver_error) = match self.vigem.driver_state() {
            DriverState::Ready => (
                true,
                "ViGEmBus Active (Xbox 360 Mode Ready)".to_string(),
                None,
            ),
            DriverState::Initializing => (true, "ViGEmBus Initializing...".to_string(), None),
            DriverState::Unavailable(msg) => (false, format!("Keyboard Mode Only ({msg})"), None),
            DriverState::Error(msg) => (true, format!("ViGEmBus Error: {msg}"), Some(msg)),
        };
        let (legacy_warning, notice) = {
            let p = self.pairing.lock().unwrap();
            (p.legacy_client_warning.clone(), p.system_notice.clone())
        };
        serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "vigemAvailable": driver_available,
            "vigemStatus": driver_status,
            "driverError": driver_error,
            "legacyClientWarning": legacy_warning,
            "systemNotice": notice,
            "settingsSaveError": self.config_writer.last_error(),
            "players": self.snapshot_players(),
            "pendingApprovals": self.pending_approvals_view(),
            "pairedDevices": self.paired_devices_view(),
            "apkShare": self.apk_share_status(),
        })
    }

    pub fn broadcast_state(&self) {
        if self.ws_tx.receiver_count() == 0 {
            return;
        }
        let msg = serde_json::json!({
            "event": "state",
            "payload": self.state_payload(),
        })
        .to_string();
        let _ = self.ws_tx.send(msg);
    }

    fn persist_settings_snapshot(&self, guard: &[PlayerSlot; 2]) {
        self.config_writer
            .save_settings([guard[0].settings.clone(), guard[1].settings.clone()]);
    }

    fn persist_devices_snapshot(&self) {
        let snapshot = self.pairing.lock().unwrap().paired_devices.clone();
        self.config_writer.save_devices(snapshot);
    }

    fn cache_approved_ack(
        &self,
        now: Instant,
        device_id: [u8; 16],
        client_nonce: [u8; 16],
        req_tag: [u8; 16],
        packet: [u8; crate::protocol::PAIR_ACK_LEN],
    ) {
        let mut p = self.pairing.lock().unwrap();
        p.approved_cache.retain(|e| e.expires_at > now);
        p.approved_cache
            .retain(|e| !(e.device_id == device_id && e.client_nonce == client_nonce));
        while p.approved_cache.len() >= MAX_APPROVED_CACHE {
            p.approved_cache.remove(0);
        }
        p.approved_cache.push(ApprovedCacheEntry {
            device_id,
            client_nonce,
            req_tag,
            packet,
            expires_at: now + APPROVED_CACHE_TTL,
        });
    }

    fn purge_approved_cache_for_device(&self, device_id: &[u8; 16]) {
        let mut p = self.pairing.lock().unwrap();
        p.approved_cache.retain(|e| &e.device_id != device_id);
    }

    #[allow(clippy::type_complexity)]
    pub fn apply_player_patch(
        &self,
        slot: usize,
        patch: PlayerSettingsPatch,
    ) -> Result<
        (
            Option<(SocketAddr, [u8; crate::protocol::STATUS_EVENT_LEN])>,
            Option<u64>,
            Option<u64>,
        ),
        String,
    > {
        if slot != 1 && slot != 2 {
            return Err("Slot must be 1 or 2".to_string());
        }
        let idx = slot - 1;
        let mut need_unplug: Option<u64> = None;
        let mut need_plug: Option<u64> = None;
        let mut style_notify: Option<(SocketAddr, [u8; crate::protocol::STATUS_EVENT_LEN])> = None;

        {
            let mut guard = self.slots.lock().unwrap();
            let p = &mut guard[idx];
            let mut candidate = p.settings.clone();

            if let Some(mode) = patch.output_mode {
                if mode == "xbox" && !self.vigem.is_available() {
                    return Err("Xbox 360 mode requires ViGEmBus driver on Windows".to_string());
                }
                candidate.output_mode = mode;
            }
            if let Some(style) = patch.style {
                candidate.style = style;
            }
            if let Some(dz) = patch.deadzone {
                candidate.deadzone = dz;
            }
            if let Some(rumble) = patch.rumble_enabled {
                candidate.rumble_enabled = rumble;
            }
            if let Some(km) = patch.key_map {
                candidate.key_map = km;
            }

            candidate.validate()?;

            let mode_changed = candidate.output_mode != p.settings.output_mode;
            let style_changed = candidate.style != p.settings.style;
            let map_changed = candidate.key_map != p.settings.key_map;
            let rumble_disabled = p.settings.rumble_enabled && !candidate.rumble_enabled;
            let switched_to_keyboard = mode_changed && candidate.output_mode == "keyboard";
            let stop_rumble = rumble_disabled || switched_to_keyboard;

            if mode_changed || map_changed {
                if let Ok(mut kb) = self.keyboard.lock() {
                    let _ = kb.release_slot(idx);
                }
            }
            if mode_changed {
                p.output_gen = p.output_gen.wrapping_add(1);
                if candidate.output_mode == "xbox" && p.session.is_some() {
                    need_plug = Some(p.output_gen);
                } else if candidate.output_mode == "keyboard" {
                    need_unplug = Some(p.output_gen);
                }
            }

            p.compiled_map = candidate.key_map.compile();
            p.settings = candidate;
            if stop_rumble {
                Self::clear_rumble_state(p);
            }

            if style_changed || stop_rumble {
                if let Some(s) = p.session.as_mut() {
                    s.server_seq = s.server_seq.wrapping_add(1);
                    let style_byte = if style_changed {
                        if p.settings.style == "xbox" {
                            STYLE_XBOX
                        } else {
                            STYLE_PS
                        }
                    } else {
                        STYLE_UNCHANGED
                    };
                    let mut flags = 0u8;
                    if style_changed {
                        flags |= STATUS_FLAG_STYLE_CHANGED;
                    }
                    if stop_rumble {
                        flags |= STATUS_FLAG_RUMBLE_VALID;
                    }
                    let pkt = encode_status_event(
                        &StatusEventPacket {
                            session_id: s.session_id,
                            server_seq: s.server_seq,
                            assigned_slot: slot as u8,
                            large_motor: 0,
                            small_motor: 0,
                            style_update: style_byte,
                            event_flags: flags,
                        },
                        &s.session_key,
                    );
                    style_notify = Some((s.addr, pkt));
                }
            }
            self.persist_settings_snapshot(&guard);
        }

        Ok((style_notify, need_plug, need_unplug))
    }

    pub async fn update_player(
        &self,
        slot: usize,
        patch: PlayerSettingsPatch,
    ) -> Result<(), String> {
        let (notify, need_plug, need_unplug) = self.apply_player_patch(slot, patch)?;
        let idx = slot - 1;
        if let Some(gen) = need_unplug {
            if let Err(e) = self.vigem.unplug_generation(idx, gen) {
                self.set_slot_error(idx, e);
            }
        } else if let Some(gen) = need_plug {
            let _ = self.vigem.begin_generation(idx, gen);
            if let Err(e) = self.vigem.plug_in(idx) {
                self.set_slot_error(idx, e);
            }
        }
        if let Some((addr, pkt)) = notify {
            let _ = self.udp_socket.send_to(&pkt, addr).await;
        }
        self.broadcast_state();
        Ok(())
    }

    fn set_slot_error(&self, idx: usize, err: String) {
        if let Ok(mut g) = self.slots.lock() {
            if idx < 2 {
                g[idx].last_error = Some(err);
            }
        }
    }

    /// Centralized resource cleanup for a slot. Never clears session ownership before capturing
    /// resources that require teardown.
    fn clear_slot_locked(
        guard: &mut [PlayerSlot; 2],
        keyboard: &Mutex<SharedKeyboardState>,
        idx: usize,
        new_conn_state: &str,
    ) -> (Option<ActiveSession>, u64) {
        let removed = guard[idx].session.take();
        guard[idx].output_gen = guard[idx].output_gen.wrapping_add(1);
        let gen = guard[idx].output_gen;
        guard[idx].report = GamepadReport::default();
        guard[idx].input_stale = false;
        Self::clear_rumble_state(&mut guard[idx]);
        guard[idx].packets_per_sec = 0;
        guard[idx].packets_this_sec = 0;
        guard[idx].connection_state = new_conn_state.to_string();
        if let Ok(mut kb) = keyboard.lock() {
            let _ = kb.release_slot(idx);
        }
        (removed, gen)
    }

    pub async fn disconnect_slot(&self, slot: usize, notice_reason: u8) -> Result<(), String> {
        if slot != 1 && slot != 2 {
            return Err("Slot must be 1 or 2".to_string());
        }
        let idx = slot - 1;
        let (removed, gen) = {
            let mut g = self.slots.lock().unwrap();
            Self::clear_slot_locked(&mut g, &self.keyboard, idx, "disconnected")
        };
        if let Some(ref s) = removed {
            self.purge_approved_cache_for_device(&s.device_id);
            if notice_reason == NOTICE_MANUAL_DISCONNECT {
                let dev_hex = hex::encode(s.device_id);
                let marked = {
                    let mut p = self.pairing.lock().unwrap();
                    if let Some(rec) = p.paired_devices.get_mut(&dev_hex) {
                        rec.manually_disconnected = true;
                        true
                    } else {
                        false
                    }
                };
                if marked {
                    self.persist_devices_snapshot();
                }
            }
        }
        if let Err(e) = self.vigem.unplug_generation(idx, gen) {
            self.set_slot_error(idx, e);
        }
        if let Some(mut s) = removed {
            s.server_seq = s.server_seq.wrapping_add(1);
            let notice = encode_disconnect_notice(
                &DisconnectNoticePacket {
                    session_id: s.session_id,
                    server_seq: s.server_seq,
                    reason: notice_reason,
                },
                &s.session_key,
            );
            // Send twice for UDP reliability on explicit revocation.
            let _ = self.udp_socket.send_to(&notice, s.addr).await;
            let _ = self.udp_socket.send_to(&notice, s.addr).await;
        }
        self.broadcast_state();
        Ok(())
    }

    pub async fn forget_device(&self, device_id_hex: &str) -> Result<(), String> {
        let lower = device_id_hex.trim().to_ascii_lowercase();
        let existed = {
            let mut p = self.pairing.lock().unwrap();
            if let Ok(bytes) = hex::decode(&lower) {
                if let Ok(arr) = <[u8; 16]>::try_from(bytes.as_slice()) {
                    p.approved_cache.retain(|e| e.device_id != arr);
                }
            }
            p.paired_devices.remove(&lower).is_some()
        };
        if !existed {
            return Err("Device not found".to_string());
        }
        self.persist_devices_snapshot();

        // Disconnect any active session belonging to this device
        let mut slots_to_drop = Vec::new();
        {
            let g = self.slots.lock().unwrap();
            for idx in 0..2 {
                if let Some(s) = &g[idx].session {
                    if hex::encode(s.device_id) == lower {
                        slots_to_drop.push(idx + 1);
                    }
                }
            }
        }
        for s in slots_to_drop {
            let _ = self.disconnect_slot(s, NOTICE_DEVICE_FORGOTTEN).await;
        }
        self.broadcast_state();
        Ok(())
    }

    pub async fn swap_players(&self) -> Result<(), String> {
        let (reconcile, notifies) = {
            let mut g = self.slots.lock().unwrap();
            // 1. Neutralize both outputs & release shared keyboard state
            g[0].output_gen = g[0].output_gen.wrapping_add(1);
            g[1].output_gen = g[1].output_gen.wrapping_add(1);
            g[0].report = GamepadReport::default();
            g[1].report = GamepadReport::default();
            g[0].input_stale = false;
            g[1].input_stale = false;
            Self::clear_rumble_state(&mut g[0]);
            Self::clear_rumble_state(&mut g[1]);
            if let Ok(mut kb) = self.keyboard.lock() {
                let _ = kb.release_all();
            }

            // 2. Swap authoritative session ownership (settings stay with slot P1/P2)
            let s0 = g[0].session.take();
            let s1 = g[1].session.take();
            g[0].session = s1;
            g[1].session = s0;

            g[0].connection_state = if g[0].session.is_some() {
                "connected".to_string()
            } else {
                "waiting".to_string()
            };
            g[1].connection_state = if g[1].session.is_some() {
                "connected".to_string()
            } else {
                "waiting".to_string()
            };

            let mut reconcile = [(0u64, false); 2];
            let mut notifies = Vec::new();
            let mut dev_updates = Vec::new();
            for (idx, slot) in g.iter_mut().enumerate() {
                reconcile[idx] = (
                    slot.output_gen,
                    slot.session.is_some() && slot.settings.output_mode == "xbox",
                );
                if let Some(s) = slot.session.as_mut() {
                    s.server_seq = s.server_seq.wrapping_add(1);
                    let pkt = encode_status_event(
                        &StatusEventPacket {
                            session_id: s.session_id,
                            server_seq: s.server_seq,
                            assigned_slot: (idx + 1) as u8,
                            large_motor: 0,
                            small_motor: 0,
                            style_update: STYLE_UNCHANGED,
                            event_flags: STATUS_FLAG_SLOT_CHANGED | STATUS_FLAG_RUMBLE_VALID,
                        },
                        &s.session_key,
                    );
                    notifies.push((s.addr, pkt));
                    dev_updates.push((hex::encode(s.device_id), (idx + 1) as u8));
                }
            }
            if !dev_updates.is_empty() {
                let mut p = self.pairing.lock().unwrap();
                for (id, new_slot) in dev_updates {
                    if let Some(rec) = p.paired_devices.get_mut(&id) {
                        rec.last_slot = new_slot;
                    }
                }
            }
            (reconcile, notifies)
        };
        self.persist_devices_snapshot();

        // 3. Reconcile ViGEm virtual controllers outside locks with generation preemption
        for (idx, (gen, want_plug)) in reconcile.into_iter().enumerate() {
            if want_plug {
                let _ = self.vigem.neutralize(idx, gen);
                if let Err(e) = self.vigem.plug_in(idx) {
                    self.set_slot_error(idx, e);
                }
            } else if let Err(e) = self.vigem.unplug_generation(idx, gen) {
                self.set_slot_error(idx, e);
            }
        }

        // 4. Notify both phones twice for UDP reliability
        for (addr, pkt) in notifies {
            let _ = self.udp_socket.send_to(&pkt, addr).await;
            let _ = self.udp_socket.send_to(&pkt, addr).await;
        }
        self.broadcast_state();
        Ok(())
    }

    pub async fn handle_rumble_event(&self, slot_idx: usize, large: u8, small: u8) {
        self.handle_rumble_event_at(slot_idx, large, small, Instant::now())
            .await;
    }

    pub async fn handle_rumble_event_at(
        &self,
        slot_idx: usize,
        large: u8,
        small: u8,
        now: Instant,
    ) {
        if slot_idx >= 2 {
            return;
        }
        let plugged = self.vigem.is_plugged(slot_idx);
        let notify = {
            let mut g = self.slots.lock().unwrap();
            let slot = &mut g[slot_idx];
            if !plugged || slot.session.is_none() || slot.settings.output_mode != "xbox" {
                Self::clear_rumble_state(slot);
                return;
            }
            if !slot.settings.rumble_enabled {
                Self::clear_rumble_state(slot);
                return;
            }
            let (l, s) = if slot.input_stale {
                Self::clear_rumble_state(slot);
                (0, 0)
            } else {
                let active = large > 0 || small > 0;
                slot.game_rumble_large = large;
                slot.game_rumble_small = small;
                slot.rumble_active = active;
                slot.last_rumble_tx_at = if active { Some(now) } else { None };
                slot.test_rumble_until = None;
                (large, small)
            };
            let sess = slot.session.as_mut().unwrap();
            sess.server_seq = sess.server_seq.wrapping_add(1);
            let pkt = encode_status_event(
                &StatusEventPacket {
                    session_id: sess.session_id,
                    server_seq: sess.server_seq,
                    assigned_slot: (slot_idx + 1) as u8,
                    large_motor: l,
                    small_motor: s,
                    style_update: STYLE_UNCHANGED,
                    event_flags: STATUS_FLAG_RUMBLE_VALID,
                },
                &sess.session_key,
            );
            Some((sess.addr, pkt))
        };
        if let Some((addr, pkt)) = notify {
            let _ = self.udp_socket.send_to(&pkt, addr).await;
        }
        self.broadcast_state();
    }

    pub async fn test_rumble(&self, slot: usize) -> Result<(), String> {
        self.test_rumble_at(slot, Instant::now()).await
    }

    pub async fn test_rumble_at(&self, slot: usize, now: Instant) -> Result<(), String> {
        if slot != 1 && slot != 2 {
            return Err("Slot must be 1 or 2".to_string());
        }
        let idx = slot - 1;
        let notify = {
            let mut g = self.slots.lock().unwrap();
            let p = &mut g[idx];
            if p.session.is_none() {
                return Err(format!("Player {slot} is not connected"));
            }
            // Keep test vibration bounded and independent from sustained game rumble state.
            p.test_rumble_until = Some(now + TEST_RUMBLE_DURATION);
            let sess = p.session.as_mut().unwrap();
            sess.server_seq = sess.server_seq.wrapping_add(1);
            let pkt = encode_status_event(
                &StatusEventPacket {
                    session_id: sess.session_id,
                    server_seq: sess.server_seq,
                    assigned_slot: slot as u8,
                    large_motor: 210,
                    small_motor: 170,
                    style_update: STYLE_UNCHANGED,
                    event_flags: STATUS_FLAG_RUMBLE_VALID,
                },
                &sess.session_key,
            );
            (sess.addr, pkt)
        };
        let _ = self.udp_socket.send_to(&notify.1, notify.0).await;
        Ok(())
    }

    pub async fn approve_pending_manual(
        &self,
        request_id: &str,
        slot: usize,
    ) -> Result<(), String> {
        if slot != 1 && slot != 2 {
            return Err("Slot must be 1 or 2".to_string());
        }
        let now = Instant::now();
        let approval = {
            let mut p = self.pairing.lock().unwrap();
            p.pending_approvals.retain(|_, v| v.expires_at > now);
            p.pending_approvals
                .remove(request_id)
                .ok_or_else(|| "Pending pairing request not found or expired".to_string())?
        };
        let req = PairReq {
            pair_mode: PAIR_MODE_MANUAL,
            pref_slot: slot as u8,
            initial_style: approval.initial_style,
            flags: 0,
            invite_id: 0,
            device_id: approval.device_id,
            client_nonce: approval.client_nonce,
            device_name: approval.device_name,
        };
        let (ack_pkt, plug_slot) =
            self.finalize_pairing(&req, approval.from, &approval.auth_key, true, true, now)?;
        // Cache approved ack briefly for UDP retry resilience.
        self.cache_approved_ack(
            now,
            approval.device_id,
            approval.client_nonce,
            approval.req_tag,
            ack_pkt,
        );
        if let Some(idx) = plug_slot {
            if let Err(e) = self.vigem.plug_in(idx) {
                self.set_slot_error(idx, e);
            }
        }
        let _ = self.udp_socket.send_to(&ack_pkt, approval.from).await;
        let _ = self.udp_socket.send_to(&ack_pkt, approval.from).await;
        self.broadcast_state();
        Ok(())
    }

    pub async fn reject_pending_manual(&self, request_id: &str) -> Result<(), String> {
        let approval = {
            let mut p = self.pairing.lock().unwrap();
            p.pending_approvals
                .remove(request_id)
                .ok_or_else(|| "Pending pairing request not found".to_string())?
        };
        let mut echo = [0u8; 8];
        echo.copy_from_slice(&approval.client_nonce[..8]);
        let ack = encode_pair_ack(
            &PairAck {
                status: PairStatus::ErrUnauthorized,
                assigned_slot: 0,
                effective_style: STYLE_UNCHANGED,
                flags: 0,
                session_id: 0,
                server_nonce: [0; 16],
                wrapped_session_key: [0; 32],
                wrapped_device_key: [0; 32],
                echo_nonce: echo,
            },
            Some(&approval.auth_key),
        );
        let _ = self.udp_socket.send_to(&ack, approval.from).await;
        self.broadcast_state();
        Ok(())
    }

    fn finalize_pairing(
        &self,
        req: &PairReq,
        from: SocketAddr,
        auth_key: &[u8; 32],
        issue_device_key: bool,
        respect_initial_style: bool,
        now: Instant,
    ) -> Result<([u8; crate::protocol::PAIR_ACK_LEN], Option<usize>), String> {
        let dev_hex = hex::encode(req.device_id);
        let session_id = random_u64();
        let session_key = random_bytes::<32>();
        let server_nonce = random_bytes::<16>();
        let new_device_key = if issue_device_key {
            Some(random_bytes::<32>())
        } else {
            None
        };

        let (assigned_idx, target_gen, effective_style, need_plug, old_slot_to_unplug) = {
            let mut g = self.slots.lock().unwrap();
            let same_device_slot = (0..2).find(|&i| {
                g[i].session
                    .as_ref()
                    .map(|s| s.device_id == req.device_id)
                    .unwrap_or(false)
            });

            let target_idx = if req.pref_slot == 1 || req.pref_slot == 2 {
                let want = (req.pref_slot - 1) as usize;
                if let Some(s) = &g[want].session {
                    if s.device_id != req.device_id {
                        return Err("slot_occupied".to_string());
                    }
                }
                want
            } else if let Some(existing) = same_device_slot {
                existing
            } else if let Some(last) = self
                .pairing
                .lock()
                .unwrap()
                .paired_devices
                .get(&dev_hex)
                .map(|d| d.last_slot)
                .filter(|&s| (s == 1 || s == 2) && g[(s - 1) as usize].session.is_none())
            {
                (last - 1) as usize
            } else if g[0].session.is_none() {
                0
            } else if g[1].session.is_none() {
                1
            } else {
                return Err("slots_full".to_string());
            };

            let mut old_unplug = None;
            if let Some(prev_idx) = same_device_slot {
                if prev_idx != target_idx {
                    let (_, old_gen) =
                        Self::clear_slot_locked(&mut g, &self.keyboard, prev_idx, "waiting");
                    old_unplug = Some((prev_idx, old_gen));
                }
            }

            let slot = &mut g[target_idx];
            slot.output_gen = slot.output_gen.wrapping_add(1);
            let target_gen = slot.output_gen;
            if let Ok(mut kb) = self.keyboard.lock() {
                let _ = kb.release_slot(target_idx);
            }
            if respect_initial_style {
                slot.settings.style = if req.initial_style == STYLE_XBOX {
                    "xbox".to_string()
                } else {
                    "ps".to_string()
                };
            }
            let effective_style = if slot.settings.style == "xbox" {
                STYLE_XBOX
            } else {
                STYLE_PS
            };
            slot.session = Some(ActiveSession {
                session_id,
                session_key,
                device_id: req.device_id,
                device_name: if req.device_name.is_empty() {
                    format!("Phone {}", target_idx + 1)
                } else {
                    req.device_name.clone()
                },
                addr: from,
                last_activity_at: now,
                last_input_at: now,
                last_ping_at: None,
                last_input_seq: 0,
                last_ctrl_seq: 0,
                server_seq: 0,
            });
            slot.report = GamepadReport::default();
            slot.input_stale = false;
            Self::clear_rumble_state(slot);
            slot.last_error = None;
            slot.connection_state = "connected".to_string();
            let need_plug = slot.settings.output_mode == "xbox";
            if respect_initial_style {
                self.persist_settings_snapshot(&g);
            }
            (
                target_idx,
                target_gen,
                effective_style,
                need_plug,
                old_unplug,
            )
        };

        if let Some((old_idx, old_gen)) = old_slot_to_unplug {
            let _ = self.vigem.unplug_generation(old_idx, old_gen);
        }
        let _ = self.vigem.begin_generation(assigned_idx, target_gen);

        // Persist device identity & device_key for future authorized reconnects.
        {
            let mut p = self.pairing.lock().unwrap();
            let dev_key_hex = if let Some(dk) = new_device_key {
                hex::encode(dk)
            } else {
                p.paired_devices
                    .get(&dev_hex)
                    .map(|r| r.device_key_hex.clone())
                    .unwrap_or_default()
            };
            p.paired_devices.insert(
                dev_hex.clone(),
                PairedDeviceRecord {
                    device_id_hex: dev_hex,
                    device_name: if req.device_name.is_empty() {
                        format!("Phone {}", assigned_idx + 1)
                    } else {
                        req.device_name.clone()
                    },
                    device_key_hex: dev_key_hex,
                    last_slot: (assigned_idx + 1) as u8,
                    style: if effective_style == STYLE_XBOX {
                        "xbox".to_string()
                    } else {
                        "ps".to_string()
                    },
                    paired_at_epoch_s: epoch_secs(),
                    manually_disconnected: false,
                },
            );
        }
        self.persist_devices_snapshot();

        let mut echo = [0u8; 8];
        echo.copy_from_slice(&req.client_nonce[..8]);
        let wrapped_sess =
            wrap_session_key(auth_key, &req.client_nonce, &server_nonce, &session_key);
        let (wrapped_dev, flags) = if let Some(dk) = new_device_key {
            (
                wrap_device_key(auth_key, &req.client_nonce, &server_nonce, &dk),
                1u8,
            )
        } else {
            ([0u8; 32], 0u8)
        };
        let pkt = encode_pair_ack(
            &PairAck {
                status: PairStatus::Ok,
                assigned_slot: (assigned_idx + 1) as u8,
                effective_style,
                flags,
                session_id,
                server_nonce,
                wrapped_session_key: wrapped_sess,
                wrapped_device_key: wrapped_dev,
                echo_nonce: echo,
            },
            Some(auth_key),
        );
        Ok((pkt, if need_plug { Some(assigned_idx) } else { None }))
    }

    fn send_pair_error_bytes(
        status: PairStatus,
        client_nonce: &[u8; 16],
        auth_key: Option<&[u8; 32]>,
    ) -> [u8; crate::protocol::PAIR_ACK_LEN] {
        let mut echo = [0u8; 8];
        echo.copy_from_slice(&client_nonce[..8]);
        encode_pair_ack(
            &PairAck {
                status,
                assigned_slot: 0,
                effective_style: STYLE_UNCHANGED,
                flags: 0,
                session_id: 0,
                server_nonce: [0; 16],
                wrapped_session_key: [0; 32],
                wrapped_device_key: [0; 32],
                echo_nonce: echo,
            },
            auth_key,
        )
    }

    fn check_rate_limit(&self, ip: IpAddr, now: Instant) -> bool {
        let mut p = self.pairing.lock().unwrap();
        let entry = p.rate_limits.entry(ip).or_default();
        while entry
            .front()
            .map(|t| now.duration_since(*t) > RATE_LIMIT_WINDOW)
            .unwrap_or(false)
        {
            entry.pop_front();
        }
        if entry.len() >= RATE_LIMIT_MAX_ATTEMPTS {
            return false;
        }
        entry.push_back(now);
        true
    }

    pub async fn handle_udp_packet(&self, buf: &[u8], from: SocketAddr) {
        self.handle_udp_packet_at(buf, from, Instant::now()).await;
    }

    pub async fn handle_udp_packet_at(&self, buf: &[u8], from: SocketAddr, now: Instant) {
        let msg_type = match parse_header(buf) {
            Ok(m) => m,
            Err(ProtocolError::LegacyVersion(ver)) => {
                let mut changed = false;
                {
                    let mut p = self.pairing.lock().unwrap();
                    let msg = format!(
                        "Rejected legacy v1.0 protocol packet (0x{ver:02x}) from {}. Please install DualPad Android v1.1.0.",
                        from.ip()
                    );
                    if p.legacy_client_warning.as_deref() != Some(msg.as_str()) {
                        p.legacy_client_warning = Some(msg);
                        changed = true;
                    }
                }
                if changed {
                    self.broadcast_state();
                }
                return;
            }
            Err(_) => return,
        };

        match msg_type {
            MSG_PAIR_REQ => self.handle_pair_req(buf, from, now).await,
            MSG_INPUT_REPORT => self.handle_input_report(buf, from, now).await,
            MSG_PING => self.handle_ping(buf, from, now).await,
            MSG_DISCONNECT => self.handle_disconnect(buf, from).await,
            MSG_STYLE_UPDATE => self.handle_style_update(buf, from, now).await,
            _ => {}
        }
    }

    async fn handle_pair_req(&self, buf: &[u8], from: SocketAddr, now: Instant) {
        let Ok(req) = parse_pair_req_unverified(buf) else {
            return;
        };
        let Ok(req_tag) = <[u8; 16]>::try_from(&buf[64..80]) else {
            return;
        };

        // Idempotent retry cache across QR, Manual, and Reconnect modes: requires exact
        // device_id, client_nonce, and constant-time request MAC tag match before bypassing rate-limit/invite checks.
        let cached = {
            let mut p = self.pairing.lock().unwrap();
            p.approved_cache.retain(|e| e.expires_at > now);
            p.approved_cache
                .iter()
                .find(|e| {
                    e.device_id == req.device_id
                        && e.client_nonce == req.client_nonce
                        && bool::from(e.req_tag.ct_eq(&req_tag))
                })
                .map(|e| e.packet)
        };
        if let Some(pkt) = cached {
            let _ = self.udp_socket.send_to(&pkt, from).await;
            return;
        }

        if !self.check_rate_limit(from.ip(), now) {
            let pkt =
                Self::send_pair_error_bytes(PairStatus::ErrRateLimited, &req.client_nonce, None);
            let _ = self.udp_socket.send_to(&pkt, from).await;
            return;
        }

        match req.pair_mode {
            PAIR_MODE_QR => {
                let secret_opt = {
                    let mut p = self.pairing.lock().unwrap();
                    p.qr_invites
                        .retain(|_, inv| !inv.used && inv.expires_at > now);
                    if let Some(inv) = p.qr_invites.get(&req.invite_id) {
                        if verify_tag(&inv.secret, buf) {
                            let secret = inv.secret;
                            let slot_pref = if req.pref_slot == 0 {
                                inv.pref_slot
                            } else {
                                req.pref_slot
                            };
                            if let Some(used_inv) = p.qr_invites.get_mut(&req.invite_id) {
                                used_inv.used = true;
                            }
                            Some((secret, slot_pref))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                };
                let Some((secret, slot_pref)) = secret_opt else {
                    let pkt = Self::send_pair_error_bytes(
                        PairStatus::ErrInvalidInvite,
                        &req.client_nonce,
                        None,
                    );
                    let _ = self.udp_socket.send_to(&pkt, from).await;
                    return;
                };
                let mut adjusted = req;
                adjusted.pref_slot = slot_pref;
                match self.finalize_pairing(&adjusted, from, &secret, true, true, now) {
                    Ok((ack_pkt, plug_slot)) => {
                        self.cache_approved_ack(
                            now,
                            adjusted.device_id,
                            adjusted.client_nonce,
                            req_tag,
                            ack_pkt,
                        );
                        if let Some(idx) = plug_slot {
                            if let Err(e) = self.vigem.plug_in(idx) {
                                self.set_slot_error(idx, e);
                            }
                        }
                        let _ = self.udp_socket.send_to(&ack_pkt, from).await;
                        self.broadcast_state();
                    }
                    Err(reason) => {
                        let status = if reason == "slot_occupied" {
                            PairStatus::ErrSlotOccupied
                        } else {
                            PairStatus::ErrSlotsFull
                        };
                        let pkt = Self::send_pair_error_bytes(
                            status,
                            &adjusted.client_nonce,
                            Some(&secret),
                        );
                        let _ = self.udp_socket.send_to(&pkt, from).await;
                    }
                }
            }
            PAIR_MODE_MANUAL => {
                let auth_opt = {
                    let mut p = self.pairing.lock().unwrap();
                    if let Some(mc) = p.manual_code.as_mut() {
                        if mc.expires_at <= now || mc.failures >= MAX_MANUAL_FAILURES {
                            p.manual_code = None;
                            None
                        } else if verify_tag(&mc.auth_key, buf) {
                            Some(mc.auth_key)
                        } else {
                            mc.failures += 1;
                            if mc.failures >= MAX_MANUAL_FAILURES {
                                p.manual_code = None;
                            }
                            None
                        }
                    } else {
                        None
                    }
                };
                let Some(auth_key) = auth_opt else {
                    let pkt = Self::send_pair_error_bytes(
                        PairStatus::ErrUnauthorized,
                        &req.client_nonce,
                        None,
                    );
                    let _ = self.udp_socket.send_to(&pkt, from).await;
                    return;
                };

                let rate_limited = {
                    let mut p = self.pairing.lock().unwrap();
                    p.pending_approvals.retain(|_, v| v.expires_at > now);
                    let existing_key = p
                        .pending_approvals
                        .iter()
                        .find(|(_, v)| v.device_id == req.device_id)
                        .map(|(k, _)| k.clone());
                    if let Some(k) = existing_key {
                        if let Some(v) = p.pending_approvals.get_mut(&k) {
                            v.from = from;
                            v.client_nonce = req.client_nonce;
                            v.req_tag = req_tag;
                            v.pref_slot = req.pref_slot;
                            v.initial_style = req.initial_style;
                            v.auth_key = auth_key;
                            v.expires_at = now + PENDING_APPROVAL_TTL;
                        }
                        false
                    } else if p.pending_approvals.len() >= MAX_PENDING_APPROVALS {
                        true
                    } else {
                        let rid = hex::encode(random_bytes::<8>());
                        p.pending_approvals.insert(
                            rid.clone(),
                            PendingApproval {
                                request_id: rid,
                                device_id: req.device_id,
                                device_name: if req.device_name.is_empty() {
                                    "Android Phone".to_string()
                                } else {
                                    req.device_name.clone()
                                },
                                from,
                                pref_slot: req.pref_slot,
                                initial_style: req.initial_style,
                                client_nonce: req.client_nonce,
                                req_tag,
                                auth_key,
                                expires_at: now + PENDING_APPROVAL_TTL,
                            },
                        );
                        false
                    }
                };
                if rate_limited {
                    let pkt = Self::send_pair_error_bytes(
                        PairStatus::ErrRateLimited,
                        &req.client_nonce,
                        Some(&auth_key),
                    );
                    let _ = self.udp_socket.send_to(&pkt, from).await;
                    return;
                }
                let mut echo = [0u8; 8];
                echo.copy_from_slice(&req.client_nonce[..8]);
                let ack = encode_pair_ack(
                    &PairAck {
                        status: PairStatus::PendingApproval,
                        assigned_slot: 0,
                        effective_style: STYLE_UNCHANGED,
                        flags: 0,
                        session_id: 0,
                        server_nonce: [0; 16],
                        wrapped_session_key: [0; 32],
                        wrapped_device_key: [0; 32],
                        echo_nonce: echo,
                    },
                    Some(&auth_key),
                );
                let _ = self.udp_socket.send_to(&ack, from).await;
                self.broadcast_state();
            }
            PAIR_MODE_RECONNECT => {
                let dev_hex = hex::encode(req.device_id);
                let rec_opt = {
                    let p = self.pairing.lock().unwrap();
                    p.paired_devices.get(&dev_hex).and_then(|rec| {
                        let bytes = hex::decode(&rec.device_key_hex).ok()?;
                        let arr: [u8; 32] = bytes.try_into().ok()?;
                        if verify_tag(&arr, buf) {
                            Some((arr, rec.manually_disconnected))
                        } else {
                            None
                        }
                    })
                };
                let Some((dev_key, is_manually_disconnected)) = rec_opt else {
                    let pkt = Self::send_pair_error_bytes(
                        PairStatus::ErrUnauthorized,
                        &req.client_nonce,
                        None,
                    );
                    let _ = self.udp_socket.send_to(&pkt, from).await;
                    return;
                };
                // Authoritative manual disconnect persists even if UDP disconnect notices were lost
                // or the PC server restarted; only an intentional user reconnect may clear it.
                if is_manually_disconnected && (req.flags & PAIR_FLAG_USER_INITIATED) == 0 {
                    let pkt = Self::send_pair_error_bytes(
                        PairStatus::ErrManualDisconnect,
                        &req.client_nonce,
                        Some(&dev_key),
                    );
                    let _ = self.udp_socket.send_to(&pkt, from).await;
                    return;
                }
                match self.finalize_pairing(&req, from, &dev_key, false, false, now) {
                    Ok((ack_pkt, plug_slot)) => {
                        self.cache_approved_ack(
                            now,
                            req.device_id,
                            req.client_nonce,
                            req_tag,
                            ack_pkt,
                        );
                        if let Some(idx) = plug_slot {
                            if let Err(e) = self.vigem.plug_in(idx) {
                                self.set_slot_error(idx, e);
                            }
                        }
                        let _ = self.udp_socket.send_to(&ack_pkt, from).await;
                        self.broadcast_state();
                    }
                    Err(reason) => {
                        let status = if reason == "slot_occupied" {
                            PairStatus::ErrSlotOccupied
                        } else {
                            PairStatus::ErrSlotsFull
                        };
                        let pkt =
                            Self::send_pair_error_bytes(status, &req.client_nonce, Some(&dev_key));
                        let _ = self.udp_socket.send_to(&pkt, from).await;
                    }
                }
            }
            _ => {}
        }
    }

    async fn handle_input_report(&self, buf: &[u8], from: SocketAddr, now: Instant) {
        let Ok((_, session_id)) = peek_session_id(buf) else {
            return;
        };
        let mut submit_xbox: Option<(usize, u64, bool, GamepadReport)> = None;
        let should_broadcast: bool;

        {
            let mut g = self.slots.lock().unwrap();
            let Some(idx) = (0..2).find(|&i| {
                g[i].session
                    .as_ref()
                    .map(|s| s.session_id == session_id)
                    .unwrap_or(false)
            }) else {
                return;
            };
            let slot = &mut g[idx];
            let sess = slot.session.as_ref().unwrap();
            let Ok(pkt) = decode_input_report(buf, &sess.session_key) else {
                return;
            };
            if pkt.seq == 0 || pkt.seq == sess.last_input_seq {
                slot.dup_packets += 1;
                return;
            }
            if pkt.seq < sess.last_input_seq {
                slot.ooo_packets += 1;
                return;
            }

            let sess_mut = slot.session.as_mut().unwrap();
            sess_mut.addr = from;
            sess_mut.last_input_seq = pkt.seq;
            sess_mut.last_input_at = now;
            sess_mut.last_activity_at = now;

            let dz = slot.settings.deadzone;
            let (lx, ly) = apply_radial_deadzone(pkt.thumb_lx, pkt.thumb_ly, dz);
            let (rx, ry) = apply_radial_deadzone(pkt.thumb_rx, pkt.thumb_ry, dz);
            let report = GamepadReport {
                buttons: pkt.buttons,
                left_trigger: pkt.left_trigger,
                right_trigger: pkt.right_trigger,
                thumb_lx: lx,
                thumb_ly: ly,
                thumb_rx: rx,
                thumb_ry: ry,
            };

            let btn_changed = slot.input_stale
                || slot.report.buttons != report.buttons
                || (slot.report.left_trigger > 80) != (report.left_trigger > 80)
                || (slot.report.right_trigger > 80) != (report.right_trigger > 80);

            slot.report = report;
            slot.input_stale = false;
            slot.connection_state = "connected".to_string();
            slot.packets_this_sec += 1;

            if slot.settings.output_mode == "xbox" {
                let need_plug = !self.vigem.is_plugged(idx)
                    && !matches!(slot.controller_state, ControllerReadyState::Initializing);
                submit_xbox = Some((idx, slot.output_gen, need_plug, report));
            } else if let Ok(mut kb) = self.keyboard.lock() {
                if let Err(e) = kb.apply_report(idx, &report, &slot.compiled_map, dz) {
                    slot.last_error = Some(e);
                }
            }
            should_broadcast = btn_changed;
        }

        if let Some((idx, gen, need_plug, report)) = submit_xbox {
            if need_plug {
                if let Err(e) = self.vigem.plug_in(idx) {
                    self.set_slot_error(idx, e);
                }
            }
            if let Err(e) = self.vigem.submit_report_for_generation(idx, gen, report) {
                self.set_slot_error(idx, e);
            }
        }
        if should_broadcast {
            self.broadcast_state();
        }
    }

    async fn handle_ping(&self, buf: &[u8], from: SocketAddr, now: Instant) {
        let Ok((_, session_id)) = peek_session_id(buf) else {
            return;
        };
        let reply = {
            let mut g = self.slots.lock().unwrap();
            let Some(idx) = (0..2).find(|&i| {
                g[i].session
                    .as_ref()
                    .map(|s| s.session_id == session_id)
                    .unwrap_or(false)
            }) else {
                return;
            };
            let slot = &mut g[idx];
            let sess = slot.session.as_ref().unwrap();
            let Ok(pkt) = decode_ping(buf, &sess.session_key) else {
                return;
            };
            let sess_mut = slot.session.as_mut().unwrap();
            sess_mut.addr = from;
            sess_mut.last_activity_at = now;
            sess_mut.last_ping_at = Some(now);
            // IMPORTANT: pings never refresh `last_input_at`.

            let mut flags = 0u8;
            if slot.input_stale {
                flags |= PONG_FLAG_INPUT_STALE;
            }
            if self.vigem.is_plugged(idx)
                && matches!(slot.controller_state, ControllerReadyState::Ready)
            {
                flags |= PONG_FLAG_XBOX_READY;
            }
            encode_pong(
                &PongPacket {
                    session_id,
                    ping_seq: pkt.ping_seq,
                    assigned_slot: (idx + 1) as u8,
                    flags,
                },
                &sess_mut.session_key,
            )
        };
        let _ = self.udp_socket.send_to(&reply, from).await;
    }

    async fn handle_disconnect(&self, buf: &[u8], _from: SocketAddr) {
        let Ok((_, session_id)) = peek_session_id(buf) else {
            return;
        };
        let (removed_idx, gen, dev_id) = {
            let mut g = self.slots.lock().unwrap();
            let Some(idx) = (0..2).find(|&i| {
                g[i].session
                    .as_ref()
                    .map(|s| s.session_id == session_id)
                    .unwrap_or(false)
            }) else {
                return;
            };
            let sess = g[idx].session.as_ref().unwrap();
            let Ok(pkt) = decode_disconnect(buf, &sess.session_key) else {
                return;
            };
            let new_state = if pkt.reason == DISC_REASON_USER_EXIT {
                "disconnected"
            } else {
                "paused"
            };
            let (removed, gen) = Self::clear_slot_locked(&mut g, &self.keyboard, idx, new_state);
            (idx, gen, removed.map(|s| s.device_id))
        };
        if let Some(did) = dev_id {
            self.purge_approved_cache_for_device(&did);
        }
        let _ = self.vigem.unplug_generation(removed_idx, gen);
        self.broadcast_state();
    }

    async fn handle_style_update(&self, buf: &[u8], _from: SocketAddr, now: Instant) {
        let Ok((_, session_id)) = peek_session_id(buf) else {
            return;
        };
        let mut changed = false;
        {
            let mut g = self.slots.lock().unwrap();
            let Some(idx) = (0..2).find(|&i| {
                g[i].session
                    .as_ref()
                    .map(|s| s.session_id == session_id)
                    .unwrap_or(false)
            }) else {
                return;
            };
            let slot = &mut g[idx];
            let sess = slot.session.as_ref().unwrap();
            let Ok(pkt) = decode_style_update(buf, &sess.session_key) else {
                return;
            };
            if pkt.ctrl_seq <= sess.last_ctrl_seq {
                return;
            }
            let sess_mut = slot.session.as_mut().unwrap();
            sess_mut.last_ctrl_seq = pkt.ctrl_seq;
            sess_mut.last_activity_at = now;

            let style_str = if pkt.style == STYLE_XBOX {
                "xbox"
            } else {
                "ps"
            };
            if slot.settings.style != style_str {
                slot.settings.style = style_str.to_string();
                let dev_hex = hex::encode(sess_mut.device_id);
                if let Some(rec) = self
                    .pairing
                    .lock()
                    .unwrap()
                    .paired_devices
                    .get_mut(&dev_hex)
                {
                    rec.style = style_str.to_string();
                }
                self.persist_settings_snapshot(&g);
                changed = true;
            }
        }
        if changed {
            self.persist_devices_snapshot();
            self.broadcast_state();
        }
    }

    /// Periodic watchdog enforcing independent input freshness recovery, sustained rumble refresh,
    /// bounded test-vibration expiry, and session expiry.
    pub async fn tick_watchdog(&self, now: Instant, roll_hz: bool) {
        let mut any_connected = false;
        let mut state_changed = false;
        let mut stale_slots: Vec<(
            usize,
            u64,
            SocketAddr,
            [u8; crate::protocol::STATUS_EVENT_LEN],
        )> = Vec::new();
        let mut expired_slots: Vec<(
            usize,
            u64,
            SocketAddr,
            [u8; crate::protocol::DISCONNECT_NOTICE_LEN],
        )> = Vec::new();
        let mut rumble_events: Vec<(SocketAddr, [u8; crate::protocol::STATUS_EVENT_LEN])> =
            Vec::new();

        {
            let mut g = self.slots.lock().unwrap();
            for idx in 0..2 {
                if let Some(sess) = g[idx].session.as_ref() {
                    if now.duration_since(sess.last_activity_at) > self.session_timeout {
                        let (removed, gen) =
                            Self::clear_slot_locked(&mut g, &self.keyboard, idx, "disconnected");
                        if let Some(mut s) = removed {
                            s.server_seq = s.server_seq.wrapping_add(1);
                            let notice = encode_disconnect_notice(
                                &DisconnectNoticePacket {
                                    session_id: s.session_id,
                                    server_seq: s.server_seq,
                                    reason: NOTICE_SESSION_EXPIRED,
                                },
                                &s.session_key,
                            );
                            expired_slots.push((idx, gen, s.addr, notice));
                            state_changed = true;
                        }
                    } else {
                        any_connected = true;
                        if !g[idx].input_stale
                            && now.duration_since(sess.last_input_at) > self.input_freshness_timeout
                        {
                            g[idx].output_gen = g[idx].output_gen.wrapping_add(1);
                            let gen = g[idx].output_gen;
                            g[idx].input_stale = true;
                            g[idx].report = GamepadReport::default();
                            Self::clear_rumble_state(&mut g[idx]);
                            g[idx].connection_state = "input_stale".to_string();
                            if let Ok(mut kb) = self.keyboard.lock() {
                                let _ = kb.release_slot(idx);
                            }
                            let s_mut = g[idx].session.as_mut().unwrap();
                            s_mut.server_seq = s_mut.server_seq.wrapping_add(1);
                            let pkt = encode_status_event(
                                &StatusEventPacket {
                                    session_id: s_mut.session_id,
                                    server_seq: s_mut.server_seq,
                                    assigned_slot: (idx + 1) as u8,
                                    large_motor: 0,
                                    small_motor: 0,
                                    style_update: STYLE_UNCHANGED,
                                    event_flags: STATUS_FLAG_RUMBLE_VALID,
                                },
                                &s_mut.session_key,
                            );
                            stale_slots.push((idx, gen, s_mut.addr, pkt));
                            state_changed = true;
                        } else if !g[idx].input_stale {
                            let slot = &mut g[idx];
                            if let Some(until) = slot.test_rumble_until {
                                if now >= until {
                                    slot.test_rumble_until = None;
                                    let (l, s) = if slot.settings.rumble_enabled
                                        && slot.settings.output_mode == "xbox"
                                        && (slot.game_rumble_large > 0
                                            || slot.game_rumble_small > 0)
                                    {
                                        slot.last_rumble_tx_at = Some(now);
                                        (slot.game_rumble_large, slot.game_rumble_small)
                                    } else {
                                        (0, 0)
                                    };
                                    let s_mut = slot.session.as_mut().unwrap();
                                    s_mut.server_seq = s_mut.server_seq.wrapping_add(1);
                                    let pkt = encode_status_event(
                                        &StatusEventPacket {
                                            session_id: s_mut.session_id,
                                            server_seq: s_mut.server_seq,
                                            assigned_slot: (idx + 1) as u8,
                                            large_motor: l,
                                            small_motor: s,
                                            style_update: STYLE_UNCHANGED,
                                            event_flags: STATUS_FLAG_RUMBLE_VALID,
                                        },
                                        &s_mut.session_key,
                                    );
                                    rumble_events.push((s_mut.addr, pkt));
                                }
                            } else if slot.settings.rumble_enabled
                                && slot.settings.output_mode == "xbox"
                                && (slot.game_rumble_large > 0 || slot.game_rumble_small > 0)
                            {
                                let due = slot
                                    .last_rumble_tx_at
                                    .map(|t| {
                                        now.saturating_duration_since(t) >= RUMBLE_REFRESH_INTERVAL
                                    })
                                    .unwrap_or(true);
                                if due {
                                    slot.last_rumble_tx_at = Some(now);
                                    let l = slot.game_rumble_large;
                                    let s = slot.game_rumble_small;
                                    let s_mut = slot.session.as_mut().unwrap();
                                    s_mut.server_seq = s_mut.server_seq.wrapping_add(1);
                                    let pkt = encode_status_event(
                                        &StatusEventPacket {
                                            session_id: s_mut.session_id,
                                            server_seq: s_mut.server_seq,
                                            assigned_slot: (idx + 1) as u8,
                                            large_motor: l,
                                            small_motor: s,
                                            style_update: STYLE_UNCHANGED,
                                            event_flags: STATUS_FLAG_RUMBLE_VALID,
                                        },
                                        &s_mut.session_key,
                                    );
                                    rumble_events.push((s_mut.addr, pkt));
                                }
                            }
                        }
                    }
                }
                if roll_hz {
                    g[idx].packets_per_sec = g[idx].packets_this_sec;
                    g[idx].packets_this_sec = 0;
                }
            }
        }

        // Prune expired pairing artifacts
        {
            let mut p = self.pairing.lock().unwrap();
            p.qr_invites.retain(|_, v| !v.used && v.expires_at > now);
            p.pending_approvals.retain(|_, v| v.expires_at > now);
            p.approved_cache.retain(|e| e.expires_at > now);
            if p.manual_code
                .as_ref()
                .map(|m| m.expires_at <= now)
                .unwrap_or(false)
            {
                p.manual_code = None;
            }
        }

        for (idx, gen, addr, pkt) in stale_slots {
            let _ = self.vigem.neutralize(idx, gen);
            let _ = self.udp_socket.send_to(&pkt, addr).await;
        }
        for (addr, pkt) in rumble_events {
            let _ = self.udp_socket.send_to(&pkt, addr).await;
        }
        for (idx, gen, addr, notice) in expired_slots {
            let _ = self.vigem.unplug_generation(idx, gen);
            let _ = self.udp_socket.send_to(&notice, addr).await;
        }

        if state_changed || any_connected || roll_hz {
            self.broadcast_state();
        }
    }

    pub async fn shutdown(&self) {
        if self
            .shutdown_flag
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return;
        }
        let mut notices = Vec::new();
        {
            let mut g = self.slots.lock().unwrap();
            for idx in 0..2 {
                let (removed, _) =
                    Self::clear_slot_locked(&mut g, &self.keyboard, idx, "disconnected");
                if let Some(mut s) = removed {
                    s.server_seq = s.server_seq.wrapping_add(1);
                    let pkt = encode_disconnect_notice(
                        &DisconnectNoticePacket {
                            session_id: s.session_id,
                            server_seq: s.server_seq,
                            reason: NOTICE_SERVER_SHUTDOWN,
                        },
                        &s.session_key,
                    );
                    notices.push((s.addr, pkt));
                }
            }
        }
        for (addr, pkt) in notices {
            let _ = self.udp_socket.send_to(&pkt, addr).await;
        }
        self.vigem.shutdown();
        self.config_writer.flush().await;
    }

    pub fn keyboard_held_count(&self, binding: crate::keyboard::KeyBinding) -> u8 {
        self.keyboard
            .lock()
            .map(|kb| kb.held_count(binding))
            .unwrap_or(0)
    }

    pub fn style_of_slot(&self, idx: usize) -> String {
        self.slots.lock().unwrap()[idx].settings.style.clone()
    }

    pub fn has_legacy_warning(&self) -> bool {
        self.pairing.lock().unwrap().legacy_client_warning.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyboard::KeyEvent;
    use crate::protocol::{encode_pair_req, STYLE_XBOX};
    use crate::vigem::MockVigemManager;

    struct NullKb;
    impl KeyboardBackend for NullKb {
        fn send_events(&self, events: &[KeyEvent]) -> Result<usize, String> {
            Ok(events.len())
        }
    }

    async fn test_state() -> Arc<AppState> {
        let dir = std::env::temp_dir().join(format!(
            "dualpad-sess-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let port = sock.local_addr().unwrap().port();
        AppState::new(
            0,
            port,
            0,
            dir,
            None,
            None,
            Arc::new(MockVigemManager::new(true)),
            Box::new(NullKb),
            sock,
        )
    }

    #[tokio::test]
    async fn single_use_qr_invite_and_legacy_rejection() {
        let st = test_state().await;
        let inv = st.create_qr_invite(0);
        let uri = inv.qr_uri;
        let k_b64 = uri.split("&k=").nth(1).unwrap().split('&').next().unwrap();
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        use base64::Engine;
        let secret: [u8; 32] = URL_SAFE_NO_PAD.decode(k_b64).unwrap().try_into().unwrap();
        let inv_id = u64::from_str_radix(&inv.invite_id, 16).unwrap();

        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let req = encode_pair_req(
            &PairReq {
                pair_mode: PAIR_MODE_QR,
                pref_slot: 0,
                initial_style: STYLE_XBOX,
                flags: 0,
                invite_id: inv_id,
                device_id: [1; 16],
                client_nonce: [2; 16],
                device_name: "Test".into(),
            },
            &secret,
        );
        st.handle_udp_packet(&req, client.local_addr().unwrap())
            .await;
        assert!(st.snapshot_players()[0].connected);
        assert_eq!(st.style_of_slot(0), "xbox");

        // Reusing same QR invite with a second device must fail.
        let req2 = encode_pair_req(
            &PairReq {
                pair_mode: PAIR_MODE_QR,
                pref_slot: 0,
                initial_style: STYLE_PS,
                flags: 0,
                invite_id: inv_id,
                device_id: [9; 16],
                client_nonce: [8; 16],
                device_name: "Second".into(),
            },
            &secret,
        );
        st.handle_udp_packet(&req2, client.local_addr().unwrap())
            .await;
        assert!(!st.snapshot_players()[1].connected);

        // Legacy v1.0 packet is rejected without affecting sessions.
        let legacy = [
            b'D', b'P', 0x01, 0x00, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        st.handle_udp_packet(&legacy, client.local_addr().unwrap())
            .await;
        assert!(st.has_legacy_warning());
        assert_eq!(st.snapshot_players()[0].report.buttons, 0);

        st.shutdown().await;
    }

    #[tokio::test]
    async fn validation_rejects_bad_mode_and_preserves_settings() {
        let st = test_state().await;
        let res = st.apply_player_patch(
            1,
            PlayerSettingsPatch {
                output_mode: Some("invalid".into()),
                style: None,
                deadzone: None,
                rumble_enabled: None,
                key_map: None,
            },
        );
        assert!(res.is_err());
        assert_eq!(st.snapshot_players()[0].settings.output_mode, "xbox");
        st.shutdown().await;
    }
}
