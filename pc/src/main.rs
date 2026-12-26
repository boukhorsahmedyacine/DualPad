mod keyboard;
mod network;
mod vigem;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, UdpSocket};
use tokio::sync::broadcast;

use crate::keyboard::{KeyMap, KeyboardState};
use crate::network::{get_network_interfaces, render_qr_svg, NetInterface};
use crate::vigem::{GamepadReport, VigemBus};

const SETTINGS_HTML: &str = include_str!("../web/settings.html");

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSettings {
    pub output_mode: String, // "xbox" | "keyboard"
    pub style: String,       // "ps" | "xbox"
    pub deadzone: f32,
    pub rumble_enabled: bool,
    pub key_map: KeyMap,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerSnapshot {
    pub slot: usize, // 1 or 2
    pub connected: bool,
    pub addr: String,
    pub virtual_plugged: bool,
    pub packets_per_sec: u32,
    pub settings: PlayerSettings,
    pub report: GamepadReport,
}

struct PlayerSlot {
    addr: Option<SocketAddr>,
    last_seen: Option<Instant>,
    packets_this_sec: u32,
    packets_per_sec: u32,
    settings: PlayerSettings,
    report: GamepadReport,
    keyboard: KeyboardState,
}

impl PlayerSlot {
    fn new(slot: usize, vigem_ok: bool) -> Self {
        Self {
            addr: None,
            last_seen: None,
            packets_this_sec: 0,
            packets_per_sec: 0,
            settings: PlayerSettings {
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
            },
            report: GamepadReport::default(),
            keyboard: KeyboardState::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedSettings {
    players: [PlayerSettings; 2],
}

fn resolve_settings_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("dualpad_settings.json");
        }
    }
    PathBuf::from("dualpad_settings.json")
}

fn load_persisted_settings(vigem_ok: bool) -> [PlayerSettings; 2] {
    let path = resolve_settings_path();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(mut parsed) = serde_json::from_str::<PersistedSettings>(&raw) {
            if !vigem_ok {
                parsed.players[0].output_mode = "keyboard".to_string();
                parsed.players[1].output_mode = "keyboard".to_string();
            }
            return parsed.players;
        }
    }
    [
        PlayerSlot::new(1, vigem_ok).settings,
        PlayerSlot::new(2, vigem_ok).settings,
    ]
}

fn save_persisted_settings(players: &[PlayerSlot; 2]) {
    let path = resolve_settings_path();
    let payload = PersistedSettings {
        players: [players[0].settings.clone(), players[1].settings.clone()],
    };
    if let Ok(json) = serde_json::to_string_pretty(&payload) {
        let _ = std::fs::write(path, json);
    }
}

struct AppState {
    http_port: u16,
    udp_port: u16,
    vigem: Option<Arc<VigemBus>>,
    vigem_status: String,
    players: Mutex<[PlayerSlot; 2]>,
    selected_ip: RwLock<String>,
    udp_socket: Arc<UdpSocket>,
    ws_tx: broadcast::Sender<String>,
}

impl AppState {
    fn active_ip(&self) -> String {
        let ifaces = get_network_interfaces();
        if let Ok(sel) = self.selected_ip.read() {
            if !sel.is_empty() {
                if let Some(m) = ifaces.iter().find(|i| i.address == *sel) {
                    return m.address.clone();
                }
            }
        }
        ifaces
            .first()
            .map(|i| i.address.clone())
            .unwrap_or_else(|| "127.0.0.1".to_string())
    }

    fn snapshot_players(&self) -> [PlayerSnapshot; 2] {
        let guard = self.players.lock().unwrap();
        let make = |idx: usize| {
            let p = &guard[idx];
            PlayerSnapshot {
                slot: idx + 1,
                connected: p.addr.is_some(),
                addr: p.addr.map(|a| a.ip().to_string()).unwrap_or_default(),
                virtual_plugged: self
                    .vigem
                    .as_ref()
                    .map(|v| v.is_plugged(idx))
                    .unwrap_or(false),
                packets_per_sec: p.packets_per_sec,
                settings: p.settings.clone(),
                report: p.report,
            }
        };
        [make(0), make(1)]
    }

    fn broadcast_state(&self) {
        let snaps = self.snapshot_players();
        let msg = serde_json::json!({
            "event": "state",
            "payload": {
                "vigemAvailable": self.vigem.is_some(),
                "vigemStatus": self.vigem_status,
                "players": snaps
            }
        })
        .to_string();
        let _ = self.ws_tx.send(msg);
    }

    async fn send_status_to_phone(&self, slot_idx: usize, large_motor: u8, small_motor: u8) {
        let (addr, style_byte, rumble_ok) = {
            let guard = self.players.lock().unwrap();
            let p = &guard[slot_idx];
            (
                p.addr,
                if p.settings.style == "xbox" { 1u8 } else { 0u8 },
                p.settings.rumble_enabled,
            )
        };
        if let Some(target) = addr {
            let pkt = [
                b'D',
                b'P',
                0x81,
                (slot_idx + 1) as u8,
                if rumble_ok { large_motor } else { 0 },
                if rumble_ok { small_motor } else { 0 },
                style_byte,
                0,
            ];
            let _ = self.udp_socket.send_to(&pkt, target).await;
        }
    }
}

fn apply_deadzone(val: i16, dz_frac: f32) -> i16 {
    let dz = (dz_frac.clamp(0.0, 0.45) * 32767.0) as i32;
    let v = val as i32;
    if v.abs() < dz {
        0
    } else {
        val
    }
}

fn spawn_rumble_listener(state: Arc<AppState>, handle: tokio::runtime::Handle, slot_idx: usize) {
    let Some(vigem) = state.vigem.clone() else {
        return;
    };
    std::thread::Builder::new()
        .name(format!("vigem-rumble-p{}", slot_idx + 1))
        .spawn(move || loop {
            if !vigem.is_plugged(slot_idx) {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            if let Some((large, small)) = vigem.wait_rumble_once(slot_idx) {
                let st = state.clone();
                handle.spawn(async move {
                    st.send_status_to_phone(slot_idx, large, small).await;
                });
            } else {
                std::thread::sleep(Duration::from_millis(120));
            }
        })
        .ok();
}

fn resolve_apk_path() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("DualPad.apk"));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join("DualPad.apk"));
            }
        }
    }
    candidates.push(PathBuf::from("DualPad.apk"));
    candidates.push(PathBuf::from("../DualPad.apk"));

    candidates.into_iter().find(|p| p.exists())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InfoResponse {
    http_port: u16,
    udp_port: u16,
    active_ip: String,
    interfaces: Vec<NetInterface>,
    connect_uri: String,
    apk_available: bool,
    apk_url: String,
    vigem_available: bool,
    vigem_status: String,
    players: [PlayerSnapshot; 2],
}

#[derive(Deserialize)]
struct QrQuery {
    text: Option<String>,
    size: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlayerSettingsPatch {
    output_mode: Option<String>,
    style: Option<String>,
    deadzone: Option<f32>,
    rumble_enabled: Option<bool>,
    key_map: Option<KeyMap>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NetworkPatch {
    selected_ip: String,
}

async fn settings_page() -> Html<&'static str> {
    Html(SETTINGS_HTML)
}

async fn api_info(State(state): State<Arc<AppState>>) -> Json<InfoResponse> {
    let ip = state.active_ip();
    let apk_available = resolve_apk_path().is_some();
    Json(InfoResponse {
        http_port: state.http_port,
        udp_port: state.udp_port,
        connect_uri: format!("dualpad://{}:{}?slot=0&http={}", ip, state.udp_port, state.http_port),
        apk_url: format!("http://{}:{}/download/DualPad.apk", ip, state.http_port),
        active_ip: ip,
        interfaces: get_network_interfaces(),
        apk_available,
        vigem_available: state.vigem.is_some(),
        vigem_status: state.vigem_status.clone(),
        players: state.snapshot_players(),
    })
}

async fn api_qr(State(state): State<Arc<AppState>>, Query(q): Query<QrQuery>) -> Response {
    let ip = state.active_ip();
    let text = q.text.unwrap_or_else(|| {
        format!(
            "dualpad://{}:{}?slot=0&http={}",
            ip, state.udp_port, state.http_port
        )
    });
    let size = q.size.unwrap_or(220);
    match render_qr_svg(&text, size) {
        Ok(svg) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/svg+xml; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            svg,
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn api_network(
    State(state): State<Arc<AppState>>,
    Json(body): Json<NetworkPatch>,
) -> Json<serde_json::Value> {
    if let Ok(mut sel) = state.selected_ip.write() {
        *sel = body.selected_ip.trim().to_string();
    }
    let ip = state.active_ip();
    Json(serde_json::json!({
        "ok": true,
        "activeIp": ip,
        "connectUri": format!("dualpad://{}:{}?slot=0&http={}", ip, state.udp_port, state.http_port),
        "apkUrl": format!("http://{}:{}/download/DualPad.apk", ip, state.http_port)
    }))
}

async fn api_update_player(
    State(state): State<Arc<AppState>>,
    Path(slot): Path<usize>,
    Json(patch): Json<PlayerSettingsPatch>,
) -> impl IntoResponse {
    if slot != 1 && slot != 2 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "Slot must be 1 or 2" })));
    }
    let idx = slot - 1;
    let mut need_unplug = false;
    let mut need_plug = false;

    {
        let mut guard = state.players.lock().unwrap();
        let p = &mut guard[idx];
        if let Some(mode) = patch.output_mode {
            if mode == "xbox" && state.vigem.is_some() {
                p.keyboard.release_all();
                p.settings.output_mode = "xbox".to_string();
                if p.addr.is_some() {
                    need_plug = true;
                }
            } else if mode == "keyboard" {
                p.settings.output_mode = "keyboard".to_string();
                need_unplug = true;
            }
        }
        if let Some(style) = patch.style {
            if style == "ps" || style == "xbox" {
                p.settings.style = style;
            }
        }
        if let Some(dz) = patch.deadzone {
            p.settings.deadzone = dz.clamp(0.0, 0.45);
        }
        if let Some(r) = patch.rumble_enabled {
            p.settings.rumble_enabled = r;
        }
        if let Some(km) = patch.key_map {
            p.keyboard.release_all();
            p.settings.key_map = km;
        }
        save_persisted_settings(&guard);
    }

    if let Some(v) = &state.vigem {
        if need_unplug {
            v.unplug(idx);
        } else if need_plug {
            let _ = v.plug_in(idx);
        }
    }

    state.send_status_to_phone(idx, 0, 0).await;
    state.broadcast_state();
    (StatusCode::OK, Json(serde_json::json!({ "ok": true })))
}

async fn api_swap_players(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    {
        let mut guard = state.players.lock().unwrap();
        let a_addr = guard[0].addr;
        let a_seen = guard[0].last_seen;
        guard[0].addr = guard[1].addr;
        guard[0].last_seen = guard[1].last_seen;
        guard[1].addr = a_addr;
        guard[1].last_seen = a_seen;
        guard[0].report = GamepadReport::default();
        guard[1].report = GamepadReport::default();
        guard[0].keyboard.release_all();
        guard[1].keyboard.release_all();
    }

    if let Some(v) = &state.vigem {
        let guard = state.players.lock().unwrap();
        for idx in 0..2 {
            if guard[idx].addr.is_some() && guard[idx].settings.output_mode == "xbox" {
                let _ = v.plug_in(idx);
            } else {
                v.unplug(idx);
            }
        }
    }

    state.send_status_to_phone(0, 120, 120).await;
    state.send_status_to_phone(1, 120, 120).await;
    state.broadcast_state();
    Json(serde_json::json!({ "ok": true }))
}

async fn api_test_rumble(
    State(state): State<Arc<AppState>>,
    Path(slot): Path<usize>,
) -> Json<serde_json::Value> {
    if slot == 1 || slot == 2 {
        state.send_status_to_phone(slot - 1, 220, 180).await;
    }
    Json(serde_json::json!({ "ok": true }))
}

async fn api_disconnect_player(
    State(state): State<Arc<AppState>>,
    Path(slot): Path<usize>,
) -> Json<serde_json::Value> {
    if slot == 1 || slot == 2 {
        let idx = slot - 1;
        {
            let mut guard = state.players.lock().unwrap();
            guard[idx].addr = None;
            guard[idx].last_seen = None;
            guard[idx].report = GamepadReport::default();
            guard[idx].packets_per_sec = 0;
            guard[idx].keyboard.release_all();
        }
        if let Some(v) = &state.vigem {
            v.unplug(idx);
        }
        state.broadcast_state();
    }
    Json(serde_json::json!({ "ok": true }))
}

async fn download_apk() -> Response {
    let Some(path) = resolve_apk_path() else {
        return (StatusCode::NOT_FOUND, "DualPad.apk not found yet").into_response();
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/vnd.android.package-archive"),
                (header::CONTENT_DISPOSITION, "attachment; filename=\"DualPad.apk\""),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, state))
}

async fn handle_ws(socket: WebSocket, state: Arc<AppState>) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = state.ws_tx.subscribe();
    state.broadcast_state();

    let mut send_task = tokio::spawn(async move {
        while let Ok(txt) = rx.recv().await {
            if sender.send(Message::Text(txt.into())).await.is_err() {
                break;
            }
        }
    });

    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(_)) = receiver.next().await {}
    });

    tokio::select! {
        _ = (&mut send_task) => recv_task.abort(),
        _ = (&mut recv_task) => send_task.abort(),
    }
}

fn assign_or_find_slot(
    guard: &mut [PlayerSlot; 2],
    from: SocketAddr,
    requested_slot: u8,
) -> Option<(usize, bool)> {
    // 1. Existing phone by IP (UDP source port may change if app restarts)
    if requested_slot == 0 {
        for idx in 0..2 {
            if let Some(existing) = guard[idx].addr {
                if existing.ip() == from.ip() {
                    guard[idx].addr = Some(from);
                    guard[idx].last_seen = Some(Instant::now());
                    return Some((idx, false));
                }
            }
        }
        // Pick first empty slot (Player 1 then Player 2)
        for idx in 0..2 {
            if guard[idx].addr.is_none() {
                guard[idx].addr = Some(from);
                guard[idx].last_seen = Some(Instant::now());
                return Some((idx, true));
            }
        }
        return None;
    }

    // Explicit slot 1 or 2 requested
    let idx = (requested_slot as usize).saturating_sub(1).min(1);
    let was_new = guard[idx].addr.map(|a| a != from).unwrap_or(true);
    // Clear other slot if same real LAN phone switched slots (allow two loopback test sockets)
    let other = 1 - idx;
    if !from.ip().is_loopback() && guard[other].addr.map(|a| a.ip() == from.ip()).unwrap_or(false) {
        guard[other].addr = None;
        guard[other].last_seen = None;
        guard[other].report = GamepadReport::default();
        guard[other].keyboard.release_all();
    }
    guard[idx].addr = Some(from);
    guard[idx].last_seen = Some(Instant::now());
    Some((idx, was_new))
}

async fn run_udp_loop(state: Arc<AppState>) {
    let mut buf = [0u8; 64];
    loop {
        let Ok((len, from)) = state.udp_socket.recv_from(&mut buf).await else {
            continue;
        };
        if len < 4 || buf[0] != b'D' || buf[1] != b'P' {
            continue;
        }
        let pkt_type = buf[2];
        let req_slot = buf[3];

        match pkt_type {
            // 0x01: Gamepad State Report (16 bytes)
            0x01 if len >= 16 => {
                let raw_buttons = u16::from_le_bytes([buf[4], buf[5]]);
                let lt = buf[6];
                let rt = buf[7];
                let lx = i16::from_le_bytes([buf[8], buf[9]]);
                let ly = i16::from_le_bytes([buf[10], buf[11]]);
                let rx = i16::from_le_bytes([buf[12], buf[13]]);
                let ry = i16::from_le_bytes([buf[14], buf[15]]);

                let mut slot_out: Option<(usize, bool, bool, GamepadReport, bool)> = None;
                {
                    let mut guard = state.players.lock().unwrap();
                    if let Some((idx, is_new)) = assign_or_find_slot(&mut guard, from, req_slot) {
                        let p = &mut guard[idx];
                        let dz = p.settings.deadzone;
                        let report = GamepadReport {
                            buttons: raw_buttons,
                            left_trigger: lt,
                            right_trigger: rt,
                            thumb_lx: apply_deadzone(lx, dz),
                            thumb_ly: apply_deadzone(ly, dz),
                            thumb_rx: apply_deadzone(rx, dz),
                            thumb_ry: apply_deadzone(ry, dz),
                        };
                        let btn_changed = p.report.buttons != report.buttons
                            || (p.report.left_trigger > 80) != (report.left_trigger > 80)
                            || (p.report.right_trigger > 80) != (report.right_trigger > 80);
                        p.report = report;
                        p.packets_this_sec += 1;
                        let use_xbox = p.settings.output_mode == "xbox";
                        if !use_xbox {
                            let map = p.settings.key_map.clone();
                            p.keyboard.apply_report(&report, &map, dz);
                        }
                        slot_out = Some((idx, is_new, btn_changed, report, use_xbox));
                    }
                }

                if let Some((idx, is_new, btn_changed, report, use_xbox)) = slot_out {
                    if use_xbox {
                        if let Some(v) = &state.vigem {
                            if !v.is_plugged(idx) {
                                let _ = v.plug_in(idx);
                            }
                            let _ = v.submit_report(idx, report);
                        }
                    }
                    if is_new {
                        state.send_status_to_phone(idx, 0, 0).await;
                        state.broadcast_state();
                    } else if btn_changed {
                        // Instant UI push on every button press/release so quick taps never get missed!
                        state.broadcast_state();
                    }
                }
            }
            // 0x02: Hello / Ping
            0x02 => {
                let assigned = {
                    let mut guard = state.players.lock().unwrap();
                    assign_or_find_slot(&mut guard, from, req_slot)
                };
                if let Some((idx, is_new)) = assigned {
                    let use_xbox = {
                        let guard = state.players.lock().unwrap();
                        guard[idx].settings.output_mode == "xbox"
                    };
                    if use_xbox {
                        if let Some(v) = &state.vigem {
                            if !v.is_plugged(idx) {
                                let _ = v.plug_in(idx);
                            }
                        }
                    }
                    let seq_lo = if len >= 6 { buf[4] } else { 0 };
                    let seq_hi = if len >= 6 { buf[5] } else { 0 };
                    let pong = [b'D', b'P', 0x82, (idx + 1) as u8, seq_lo, seq_hi, 0, 0];
                    let _ = state.udp_socket.send_to(&pong, from).await;
                    if is_new {
                        state.send_status_to_phone(idx, 100, 100).await;
                        state.broadcast_state();
                    }
                }
            }
            // 0x03: Clean Disconnect
            0x03 => {
                let mut unplugged: Option<usize> = None;
                {
                    let mut guard = state.players.lock().unwrap();
                    for idx in 0..2 {
                        if guard[idx].addr.map(|a| a.ip() == from.ip()).unwrap_or(false) {
                            guard[idx].addr = None;
                            guard[idx].last_seen = None;
                            guard[idx].report = GamepadReport::default();
                            guard[idx].packets_per_sec = 0;
                            guard[idx].keyboard.release_all();
                            unplugged = Some(idx);
                        }
                    }
                }
                if let Some(idx) = unplugged {
                    if let Some(v) = &state.vigem {
                        v.unplug(idx);
                    }
                    state.broadcast_state();
                }
            }
            _ => {}
        }
    }
}

fn launch_desktop_window(port: u16) {
    let url = format!("http://127.0.0.1:{}", port);
    let local_app =
        std::env::var("LOCALAPPDATA").unwrap_or_else(|_| "C:\\Users\\Public".to_string());
    let profile_dir = PathBuf::from(local_app).join("DualPadDesktop");

    let candidates = [
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
    ];
    for exe in candidates {
        if PathBuf::from(exe).exists() {
            let _ = std::process::Command::new(exe)
                .arg(format!("--app={}", url))
                .arg(format!("--user-data-dir={}", profile_dir.display()))
                .arg("--window-size=1180,820")
                .arg("--new-window")
                .spawn();
            return;
        }
    }
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", &url])
        .spawn();
}

#[tokio::main]
async fn main() {
    let http_port: u16 = std::env::var("HTTP_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3459);
    let udp_port: u16 = std::env::var("UDP_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3460);

    let (vigem, vigem_status) = match VigemBus::connect() {
        Ok(bus) => (Some(Arc::new(bus)), "ViGEmBus Active (Real Xbox 360 Mode Ready)".to_string()),
        Err(e) => (None, format!("Keyboard Mode Only ({})", e)),
    };
    let vigem_ok = vigem.is_some();

    let udp_socket = Arc::new(
        UdpSocket::bind(SocketAddr::from(([0, 0, 0, 0], udp_port)))
            .await
            .expect("Failed to bind DualPad UDP port"),
    );
    let actual_udp_port = udp_socket.local_addr().map(|a| a.port()).unwrap_or(udp_port);

    let listener = TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], http_port)))
        .await
        .expect("Failed to bind DualPad HTTP port");
    let actual_http_port = listener.local_addr().map(|a| a.port()).unwrap_or(http_port);

    let (ws_tx, _) = broadcast::channel::<String>(64);

    let saved = load_persisted_settings(vigem_ok);
    let mut p1 = PlayerSlot::new(1, vigem_ok);
    let mut p2 = PlayerSlot::new(2, vigem_ok);
    p1.settings = saved[0].clone();
    p2.settings = saved[1].clone();

    let state = Arc::new(AppState {
        http_port: actual_http_port,
        udp_port: actual_udp_port,
        vigem,
        vigem_status: vigem_status.clone(),
        players: Mutex::new([p1, p2]),
        selected_ip: RwLock::new(String::new()),
        udp_socket,
        ws_tx,
    });

    // Spawn rumble notification listeners for P1 & P2
    let rt_handle = tokio::runtime::Handle::current();
    spawn_rumble_listener(state.clone(), rt_handle.clone(), 0);
    spawn_rumble_listener(state.clone(), rt_handle, 1);

    // Spawn ultra-low-latency UDP receiver loop
    let udp_state = state.clone();
    tokio::spawn(async move {
        run_udp_loop(udp_state).await;
    });

    // Live UI telemetry broadcaster (20 Hz while connected) + timeout watchdog (10s)
    let tick_state = state.clone();
    tokio::spawn(async move {
        let mut fast_tick = tokio::time::interval(Duration::from_millis(50));
        let mut counter = 0u32;
        loop {
            fast_tick.tick().await;
            counter = counter.wrapping_add(1);

            let mut any_connected = false;
            let mut timed_out = Vec::new();
            {
                let mut guard = tick_state.players.lock().unwrap();
                for idx in 0..2 {
                    if let Some(seen) = guard[idx].last_seen {
                        if seen.elapsed() > Duration::from_secs(10) {
                            guard[idx].addr = None;
                            guard[idx].last_seen = None;
                            guard[idx].report = GamepadReport::default();
                            guard[idx].packets_per_sec = 0;
                            guard[idx].keyboard.release_all();
                            timed_out.push(idx);
                        } else {
                            any_connected = true;
                        }
                    }
                    if counter % 20 == 0 {
                        guard[idx].packets_per_sec = guard[idx].packets_this_sec;
                        guard[idx].packets_this_sec = 0;
                    }
                }
            }
            if !timed_out.is_empty() {
                if let Some(v) = &tick_state.vigem {
                    for idx in timed_out {
                        v.unplug(idx);
                    }
                }
                tick_state.broadcast_state();
            } else if any_connected || counter % 20 == 0 {
                tick_state.broadcast_state();
            }
        }
    });

    let app = Router::new()
        .route("/", get(settings_page))
        .route("/api/info", get(api_info))
        .route("/api/qr", get(api_qr))
        .route("/api/network", post(api_network))
        .route("/api/players/{slot}", post(api_update_player))
        .route("/api/players/{slot}/rumble", post(api_test_rumble))
        .route("/api/players/{slot}/disconnect", post(api_disconnect_player))
        .route("/api/swap", post(api_swap_players))
        .route("/download/DualPad.apk", get(download_apk))
        .route("/ws", get(ws_handler))
        .with_state(state.clone());

    let ip = state.active_ip();
    println!("\n  🎮 DualPad PC (2-Player Wi-Fi Gamepad Hub) is running!\n");
    println!("  Controller Engine:  {}", vigem_status);
    println!("  PC Settings App:    http://127.0.0.1:{}", actual_http_port);
    println!("  UDP Gamepad Port:   {}:{}", ip, actual_udp_port);
    println!("  Phone APK Download: http://{}:{}/download/DualPad.apk\n", ip, actual_http_port);

    if std::env::var("NO_WINDOW").unwrap_or_default() != "1" {
        launch_desktop_window(actual_http_port);
    }

    axum::serve(listener, app).await.expect("Server error");
}
