use crate::network::{file_sha256_hex, render_qr_svg};
use crate::profiles::GameProfile;
use crate::protocol::NOTICE_MANUAL_DISCONNECT;
use crate::session::{AppState, PlayerSettingsPatch};
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::sync::Arc;
use subtle::ConstantTimeEq;
use tokio::sync::broadcast::error::RecvError;

const SETTINGS_HTML: &str = include_str!("../web/settings.html");

fn is_loopback_host(host: &str, expected_port: u16) -> bool {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return false;
    }
    let (hostname, port_opt) = if let Some(rest) = trimmed.strip_prefix('[') {
        match rest.split_once(']') {
            Some((h, after)) => (h, after.strip_prefix(':')),
            None => return false,
        }
    } else if let Some((h, p)) = trimmed.rsplit_once(':') {
        (h, Some(p))
    } else {
        (trimmed, None)
    };
    let host_ok = hostname.eq_ignore_ascii_case("127.0.0.1")
        || hostname.eq_ignore_ascii_case("localhost")
        || hostname == "::1";
    if !host_ok {
        return false;
    }
    if expected_port == 0 {
        return true;
    }
    match port_opt {
        Some(p) => p
            .parse::<u16>()
            .map(|v| v == expected_port)
            .unwrap_or(false),
        None => expected_port == 80,
    }
}

fn is_loopback_origin(origin: &str, expected_port: u16) -> bool {
    if let Some(rest) = origin.strip_prefix("http://") {
        is_loopback_host(rest, expected_port)
    } else {
        false
    }
}

fn json_err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": msg.into() }))).into_response()
}

async fn admin_security_middleware(
    State(state): State<Arc<AppState>>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let headers = req.headers();
    let host_ok = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(|h| is_loopback_host(h, state.http_port))
        .unwrap_or(false);
    if !host_ok {
        return json_err(
            StatusCode::FORBIDDEN,
            "Admin dashboard accepts loopback Host headers only",
        );
    }

    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        if !is_loopback_origin(origin, state.http_port) {
            return json_err(StatusCode::FORBIDDEN, "Cross-origin request rejected");
        }
    }

    if req.method() == Method::POST {
        let provided = headers
            .get("x-dualpad-token")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let valid = provided.len() == state.admin_token.len()
            && bool::from(provided.as_bytes().ct_eq(state.admin_token.as_bytes()));
        if !valid {
            return json_err(
                StatusCode::FORBIDDEN,
                "Missing or invalid local dashboard session token",
            );
        }
    }

    let mut resp = next.run(req).await;
    let out_headers = resp.headers_mut();
    out_headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    out_headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    out_headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    if !out_headers.contains_key(header::CACHE_CONTROL) {
        out_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    resp
}

async fn settings_page(State(state): State<Arc<AppState>>) -> Response {
    let html = SETTINGS_HTML.replace("__DUALPAD_ADMIN_TOKEN__", &state.admin_token);
    let mut resp = Html(html).into_response();
    let csp = format!(
        "default-src 'self'; img-src 'self' data:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self' ws://127.0.0.1:{} ws://localhost:{}",
        state.http_port, state.http_port
    );
    if let Ok(val) = HeaderValue::from_str(&csp) {
        resp.headers_mut()
            .insert(header::CONTENT_SECURITY_POLICY, val);
    }
    resp
}

async fn api_info(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let (ip, ifaces) = state.refresh_active_ip();
    let mut payload = state.state_payload();
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("httpPort".into(), serde_json::json!(state.http_port));
        obj.insert("udpPort".into(), serde_json::json!(state.udp_port));
        obj.insert("apkPort".into(), serde_json::json!(state.apk_port));
        obj.insert("activeIp".into(), serde_json::json!(ip));
        obj.insert("interfaces".into(), serde_json::json!(ifaces));
    }
    Json(payload)
}

#[derive(Deserialize)]
struct QrQuery {
    text: Option<String>,
    size: Option<u32>,
}

async fn api_qr(Query(q): Query<QrQuery>) -> Response {
    let Some(text) = q.text else {
        return json_err(StatusCode::BAD_REQUEST, "Missing text query parameter");
    };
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
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NetworkPatch {
    selected_ip: String,
}

async fn api_network(
    State(state): State<Arc<AppState>>,
    Json(body): Json<NetworkPatch>,
) -> Response {
    match state.set_selected_ip(&body.selected_ip) {
        Ok(ip) => {
            state.broadcast_state();
            Json(serde_json::json!({
                "ok": true,
                "activeIp": ip,
                "apkShare": state.apk_share_status(),
            }))
            .into_response()
        }
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct QrInviteRequest {
    pref_slot: Option<u8>,
}

async fn api_pair_qr(
    State(state): State<Arc<AppState>>,
    body: Option<Json<QrInviteRequest>>,
) -> Json<serde_json::Value> {
    let pref_slot = body.and_then(|b| b.pref_slot).unwrap_or(0);
    let inv = state.create_qr_invite(pref_slot);
    Json(serde_json::json!(inv))
}

async fn api_pair_manual(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(serde_json::json!(state.create_manual_code()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApproveRequest {
    request_id: String,
    slot: usize,
}

async fn api_pair_approve(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ApproveRequest>,
) -> Response {
    match state
        .approve_pending_manual(&body.request_id, body.slot)
        .await
    {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => json_err(StatusCode::CONFLICT, e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RejectRequest {
    request_id: String,
}

async fn api_pair_reject(
    State(state): State<Arc<AppState>>,
    Json(body): Json<RejectRequest>,
) -> Response {
    match state.reject_pending_manual(&body.request_id).await {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => json_err(StatusCode::NOT_FOUND, e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ForgetDeviceRequest {
    device_id: String,
}

async fn api_forget_device(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ForgetDeviceRequest>,
) -> Response {
    match state.forget_device(&body.device_id).await {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => json_err(StatusCode::NOT_FOUND, e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApkShareRequest {
    enabled: bool,
}

async fn api_apk_share(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ApkShareRequest>,
) -> Response {
    match state.set_apk_share_enabled(body.enabled) {
        Ok(status) => Json(serde_json::json!(status)).into_response(),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_update_player(
    State(state): State<Arc<AppState>>,
    Path(slot): Path<usize>,
    Json(patch): Json<PlayerSettingsPatch>,
) -> Response {
    match state.update_player(slot, patch).await {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SwapRequest {
    from: Option<usize>,
    to: Option<usize>,
}

async fn api_swap_players(
    State(state): State<Arc<AppState>>,
    body: Option<Json<SwapRequest>>,
) -> Response {
    let (from, to) = match body {
        Some(Json(req)) => (req.from.unwrap_or(1), req.to.unwrap_or(2)),
        None => (1, 2),
    };
    match state.swap_or_move_slots(from, to).await {
        Ok(()) => Json(serde_json::json!({ "ok": true, "from": from, "to": to })).into_response(),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_disconnect_all(State(state): State<Arc<AppState>>) -> Response {
    state.disconnect_all().await;
    Json(serde_json::json!({ "ok": true })).into_response()
}

async fn api_test_rumble(State(state): State<Arc<AppState>>, Path(slot): Path<usize>) -> Response {
    match state.test_rumble(slot).await {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_disconnect_player(
    State(state): State<Arc<AppState>>,
    Path(slot): Path<usize>,
) -> Response {
    match state.disconnect_slot(slot, NOTICE_MANUAL_DISCONNECT).await {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_profiles_list(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let (active, default_profile, profiles) = state.list_profiles();
    Json(serde_json::json!({
        "activeProfile": active,
        "defaultProfile": default_profile,
        "profiles": profiles,
    }))
}

#[derive(Deserialize)]
struct ProfileIdReq {
    id: String,
}

#[derive(Deserialize, Default)]
struct ProfileOptionalIdReq {
    id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileCreateReq {
    name: String,
    #[serde(default)]
    description: String,
    players: Option<[crate::config::PlayerSettings; crate::MAX_PLAYERS]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileUpdateReq {
    id: String,
    name: Option<String>,
    description: Option<String>,
    players: Option<[crate::config::PlayerSettings; crate::MAX_PLAYERS]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileRenameReq {
    id: String,
    name: String,
    description: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileDuplicateReq {
    id: String,
    name: Option<String>,
}

async fn api_profiles_apply(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ProfileIdReq>,
) -> Response {
    match state.apply_profile(&body.id).await {
        Ok(p) => Json(serde_json::json!({ "ok": true, "profile": p })).into_response(),
        Err(e) if e.contains("not found") => json_err(StatusCode::NOT_FOUND, e),
        Err(e) if e.contains("ViGEmBus") || e.contains("rolled back") => {
            json_err(StatusCode::CONFLICT, e)
        }
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_profiles_save(
    State(state): State<Arc<AppState>>,
    Json(profile): Json<GameProfile>,
) -> Response {
    match state.save_custom_profile(profile) {
        Ok(p) => Json(serde_json::json!({ "ok": true, "profile": p })).into_response(),
        Err(e) if e.contains("already exists") => json_err(StatusCode::CONFLICT, e),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_profiles_create(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ProfileCreateReq>,
) -> Response {
    match state.create_custom_profile(body.name, body.description, body.players) {
        Ok(p) => Json(serde_json::json!({ "ok": true, "profile": p })).into_response(),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_profiles_save_as(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ProfileCreateReq>,
) -> Response {
    match state.save_as_custom_profile(body.name, body.description, body.players) {
        Ok(p) => Json(serde_json::json!({ "ok": true, "profile": p })).into_response(),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_profiles_update(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ProfileUpdateReq>,
) -> Response {
    match state.update_custom_profile(&body.id, body.name, body.description, body.players) {
        Ok(p) => Json(serde_json::json!({ "ok": true, "profile": p })).into_response(),
        Err(e) if e.contains("not found") => json_err(StatusCode::NOT_FOUND, e),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_profiles_rename(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ProfileRenameReq>,
) -> Response {
    match state.rename_custom_profile(&body.id, body.name, body.description) {
        Ok(p) => Json(serde_json::json!({ "ok": true, "profile": p })).into_response(),
        Err(e) if e.contains("not found") => json_err(StatusCode::NOT_FOUND, e),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_profiles_duplicate(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ProfileDuplicateReq>,
) -> Response {
    match state.duplicate_profile(&body.id, body.name) {
        Ok(p) => Json(serde_json::json!({ "ok": true, "profile": p })).into_response(),
        Err(e) if e.contains("not found") => json_err(StatusCode::NOT_FOUND, e),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_profiles_default(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ProfileIdReq>,
) -> Response {
    match state.set_default_profile(&body.id) {
        Ok(id) => Json(serde_json::json!({ "ok": true, "defaultProfile": id })).into_response(),
        Err(e) if e.contains("not found") => json_err(StatusCode::NOT_FOUND, e),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_profiles_restore_default(
    State(state): State<Arc<AppState>>,
    body: Option<Json<ProfileOptionalIdReq>>,
) -> Response {
    let target = body.and_then(|b| b.0.id);
    match state.restore_default_profile(target.as_deref()).await {
        Ok(p) => Json(serde_json::json!({ "ok": true, "profile": p })).into_response(),
        Err(e) if e.contains("not found") => json_err(StatusCode::NOT_FOUND, e),
        Err(e) if e.contains("ViGEmBus") || e.contains("rolled back") => {
            json_err(StatusCode::CONFLICT, e)
        }
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_profiles_delete(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ProfileIdReq>,
) -> Response {
    match state.delete_custom_profile(&body.id) {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) if e.contains("not found") => json_err(StatusCode::NOT_FOUND, e),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProfileImportReq {
    json: String,
    #[serde(default)]
    conflict_policy: crate::profiles::ImportConflictPolicy,
}

async fn api_profiles_import(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ProfileImportReq>,
) -> Response {
    match state.import_profile_json_with_policy(&body.json, body.conflict_policy) {
        Ok(p) => Json(serde_json::json!({ "ok": true, "profile": p })).into_response(),
        Err(crate::session::ProfileImportError::Conflict {
            existing_id,
            existing_name,
        }) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": format!("Profile id '{existing_id}' already exists ('{existing_name}'). Choose 'keepBoth' or 'overwrite'."),
                "code": "profile_id_conflict",
                "existingId": existing_id,
                "existingName": existing_name,
            })),
        )
            .into_response(),
        Err(crate::session::ProfileImportError::BadRequest(e)) => {
            json_err(StatusCode::BAD_REQUEST, e)
        }
    }
}

async fn api_profiles_export(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Response {
    let (_, _, profiles) = state.list_profiles();
    if let Some(p) = profiles.into_iter().find(|p| p.id == id) {
        Json(serde_json::json!(p)).into_response()
    } else {
        json_err(StatusCode::NOT_FOUND, "Profile not found")
    }
}

#[derive(Deserialize, Default)]
struct DevicesQuery {
    force: Option<u8>,
}

async fn api_devices_windows(
    State(state): State<Arc<AppState>>,
    Query(q): Query<DevicesQuery>,
) -> Json<serde_json::Value> {
    let force = q.force.unwrap_or(0) != 0;
    let snap = tokio::task::spawn_blocking(move || state.scan_windows_devices(force))
        .await
        .unwrap_or_else(|_| crate::devices::DeviceScanSnapshot {
            supported: false,
            platform: std::env::consts::OS.to_string(),
            devices: Vec::new(),
            last_refresh_epoch_ms: 0,
            message: Some("Device scan task failed".to_string()),
        });
    Json(serde_json::json!(snap))
}

async fn api_devices_windows_refresh(
    State(state): State<Arc<AppState>>,
) -> Json<serde_json::Value> {
    let snap = tokio::task::spawn_blocking(move || state.scan_windows_devices(true))
        .await
        .unwrap_or_else(|_| crate::devices::DeviceScanSnapshot {
            supported: false,
            platform: std::env::consts::OS.to_string(),
            devices: Vec::new(),
            last_refresh_epoch_ms: 0,
            message: Some("Device scan task failed".to_string()),
        });
    Json(serde_json::json!(snap))
}

async fn api_devices_joycpl(State(state): State<Arc<AppState>>) -> Response {
    match state.open_joy_cpl() {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_driver_status(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(serde_json::json!(state.driver_diagnostic()))
}

#[derive(Deserialize)]
struct DriverInstallReq {
    consent: bool,
}

async fn api_driver_install(
    State(state): State<Arc<AppState>>,
    Json(body): Json<DriverInstallReq>,
) -> Response {
    let st = state.clone();
    let res = tokio::task::spawn_blocking(move || st.install_vigem_with_consent(body.consent))
        .await
        .unwrap_or_else(|e| Err(format!("Driver setup task failed: {e}")));
    match res {
        Ok(outcome) => Json(serde_json::json!(outcome)).into_response(),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
struct DriverDismissReq {
    dismissed: bool,
}

async fn api_driver_dismiss(
    State(state): State<Arc<AppState>>,
    Json(body): Json<DriverDismissReq>,
) -> Response {
    match state.set_desktop_settings(None, None, Some(body.dismissed)) {
        Ok((prefs, _)) => Json(serde_json::json!({ "ok": true, "desktop": prefs })).into_response(),
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_desktop_get(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let (prefs, startup) = state.desktop_settings();
    Json(serde_json::json!({ "desktop": prefs, "startup": startup }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DesktopPatchReq {
    start_with_windows: Option<bool>,
    start_minimized: Option<bool>,
    driver_prompt_dismissed: Option<bool>,
}

async fn api_desktop_post(
    State(state): State<Arc<AppState>>,
    Json(body): Json<DesktopPatchReq>,
) -> Response {
    match state.set_desktop_settings(
        body.start_with_windows,
        body.start_minimized,
        body.driver_prompt_dismissed,
    ) {
        Ok((prefs, startup)) => {
            Json(serde_json::json!({ "ok": true, "desktop": prefs, "startup": startup }))
                .into_response()
        }
        Err(e) => json_err(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_diagnostics_get(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "platform": std::env::consts::OS,
        "entries": state.diagnostics.recent(150),
        "driver": state.driver_diagnostic(),
        "players": state.snapshot_players(),
    }))
}

async fn api_diagnostics_clear(State(state): State<Arc<AppState>>) -> Response {
    state.diagnostics.clear();
    Json(serde_json::json!({ "ok": true })).into_response()
}

async fn api_diagnostics_export(State(state): State<Arc<AppState>>) -> Response {
    let payload = serde_json::json!({
        "app": "DualPad",
        "version": env!("CARGO_PKG_VERSION"),
        "platform": std::env::consts::OS,
        "driver": state.driver_diagnostic(),
        "windowsDevices": state.cached_windows_devices(),
        "players": state.snapshot_players(),
        "entries": state.diagnostics.recent(500),
    });
    match serde_json::to_string_pretty(&payload) {
        Ok(json) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/json; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"dualpad-diagnostics.json\"",
                ),
            ],
            json,
        )
            .into_response(),
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn api_app_shutdown(State(state): State<Arc<AppState>>) -> Response {
    state.request_shutdown();
    Json(serde_json::json!({ "ok": true, "message": "Shutting down DualPad PC..." }))
        .into_response()
}

async fn ws_handler(
    headers: HeaderMap,
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> Response {
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        if !is_loopback_origin(origin, state.http_port) {
            return json_err(StatusCode::FORBIDDEN, "WebSocket origin rejected");
        }
    }
    ws.on_upgrade(move |socket| handle_ws(socket, state))
        .into_response()
}

async fn handle_ws(socket: WebSocket, state: Arc<AppState>) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = state.ws_tx.subscribe();

    let initial = serde_json::json!({
        "event": "state",
        "payload": state.state_payload(),
    })
    .to_string();
    if sender.send(Message::Text(initial.into())).await.is_err() {
        return;
    }

    let state_for_send = state.clone();
    let mut send_task = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(txt) => {
                    if sender.send(Message::Text(txt.into())).await.is_err() {
                        break;
                    }
                }
                Err(RecvError::Lagged(_)) => {
                    let snap = serde_json::json!({
                        "event": "state",
                        "payload": state_for_send.state_payload(),
                    })
                    .to_string();
                    if sender.send(Message::Text(snap.into())).await.is_err() {
                        break;
                    }
                }
                Err(RecvError::Closed) => break,
            }
        }
    });

    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = receiver.next().await {
            if matches!(msg, Message::Close(_)) {
                break;
            }
        }
    });

    tokio::select! {
        _ = (&mut send_task) => recv_task.abort(),
        _ = (&mut recv_task) => send_task.abort(),
    }
}

pub fn build_admin_router(state: Arc<AppState>) -> Router {
    build_admin_router_with_extra(state, None)
}

pub fn build_admin_router_with_extra(
    state: Arc<AppState>,
    extra: Option<Router<Arc<AppState>>>,
) -> Router {
    let mut router = Router::new()
        .route("/", get(settings_page))
        .route("/api/info", get(api_info))
        .route("/api/qr", get(api_qr))
        .route("/api/network", post(api_network))
        .route("/api/pair/qr", post(api_pair_qr))
        .route("/api/pair/manual", post(api_pair_manual))
        .route("/api/pair/approve", post(api_pair_approve))
        .route("/api/pair/reject", post(api_pair_reject))
        .route("/api/devices/forget", post(api_forget_device))
        .route("/api/apk/share", post(api_apk_share))
        .route("/api/players/disconnect-all", post(api_disconnect_all))
        .route("/api/players/{slot}", post(api_update_player))
        .route("/api/players/{slot}/rumble", post(api_test_rumble))
        .route(
            "/api/players/{slot}/disconnect",
            post(api_disconnect_player),
        )
        .route("/api/swap", post(api_swap_players))
        .route("/api/profiles", get(api_profiles_list))
        .route("/api/profiles/apply", post(api_profiles_apply))
        .route("/api/profiles/save", post(api_profiles_save))
        .route("/api/profiles/create", post(api_profiles_create))
        .route("/api/profiles/save-as", post(api_profiles_save_as))
        .route("/api/profiles/update", post(api_profiles_update))
        .route("/api/profiles/rename", post(api_profiles_rename))
        .route("/api/profiles/duplicate", post(api_profiles_duplicate))
        .route("/api/profiles/default", post(api_profiles_default))
        .route(
            "/api/profiles/restore-default",
            post(api_profiles_restore_default),
        )
        .route("/api/profiles/delete", post(api_profiles_delete))
        .route("/api/profiles/import", post(api_profiles_import))
        .route("/api/profiles/export/{id}", get(api_profiles_export))
        .route("/api/devices/windows", get(api_devices_windows))
        .route(
            "/api/devices/windows/refresh",
            post(api_devices_windows_refresh),
        )
        .route("/api/devices/windows/joycpl", post(api_devices_joycpl))
        .route("/api/driver/status", get(api_driver_status))
        .route("/api/driver/install", post(api_driver_install))
        .route("/api/driver/dismiss", post(api_driver_dismiss))
        .route("/api/desktop/settings", get(api_desktop_get))
        .route("/api/desktop/settings", post(api_desktop_post))
        .route("/api/diagnostics", get(api_diagnostics_get))
        .route("/api/diagnostics/clear", post(api_diagnostics_clear))
        .route("/api/diagnostics/export", get(api_diagnostics_export))
        .route("/api/app/shutdown", post(api_app_shutdown))
        .route("/ws", get(ws_handler));

    if let Some(extra_router) = extra {
        router = router.merge(extra_router);
    }

    router
        .layer(DefaultBodyLimit::max(128 * 1024))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            admin_security_middleware,
        ))
        .with_state(state)
}

async fn download_apk(State(state): State<Arc<AppState>>) -> Response {
    if !state.is_apk_share_enabled() {
        return (
            StatusCode::FORBIDDEN,
            "APK sharing is currently disabled. Enable it from the DualPad PC dashboard.",
        )
            .into_response();
    }
    let Some(path) = state.apk_path.as_ref() else {
        return (StatusCode::NOT_FOUND, "DualPad.apk not found").into_response();
    };
    if !path.is_file()
        || path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| !e.eq_ignore_ascii_case("apk"))
            .unwrap_or(true)
    {
        return (StatusCode::NOT_FOUND, "Invalid APK path").into_response();
    }
    match tokio::fs::read(path).await {
        Ok(bytes) => (
            StatusCode::OK,
            [
                (
                    header::CONTENT_TYPE,
                    "application/vnd.android.package-archive",
                ),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"DualPad.apk\"",
                ),
                (header::CACHE_CONTROL, "no-store"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            bytes,
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn download_apk_sha256(State(state): State<Arc<AppState>>) -> Response {
    if !state.is_apk_share_enabled() {
        return (StatusCode::FORBIDDEN, "APK sharing is currently disabled").into_response();
    }
    let Some(path) = state.apk_path.as_ref() else {
        return (StatusCode::NOT_FOUND, "DualPad.apk not found").into_response();
    };
    match file_sha256_hex(path) {
        Ok(hex) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            format!("{hex}  DualPad.apk\n"),
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}

/// Isolated LAN router serving ONLY the APK and its SHA-256 checksum when sharing is enabled.
pub fn build_apk_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/download/DualPad.apk", get(download_apk))
        .route("/download/DualPad.apk.sha256", get(download_apk_sha256))
        .with_state(state)
}
