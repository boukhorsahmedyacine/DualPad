//! Isolated test-harness binary compiled ONLY when `--features test-harness` is enabled.
//! Never compiled into or shipped as the production `dualpad-pc` binary.
//! Uses `ObservableMockVigem` (4 independent `QueuedVigemManager` workers) and
//! `ObservableKeyboardBackend` so cloud E2E tests and the 30-minute mixed-output soak test
//! can inspect actual controller output, DS4 conversions, keyboard ownership, rumble, and faults.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use dualpad_pc::config::{legacy_settings_path, resolve_apk_path, resolve_config_dir};
use dualpad_pc::http::{build_admin_router_with_extra, build_apk_router};
use dualpad_pc::keyboard::{ObservableKeyboardBackend, ObservableKeyboardState};
use dualpad_pc::session::AppState;
use dualpad_pc::vigem::ObservableMockVigem;
use dualpad_pc::MAX_PLAYERS;
use serde::Deserialize;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, UdpSocket};

fn parse_port_env(name: &str, default: u16) -> u16 {
    std::env::var(name)
        .ok()
        .and_then(|p| p.trim().parse::<u16>().ok())
        .unwrap_or(default)
}

#[derive(Clone)]
struct HarnessHandles {
    vigem: Arc<ObservableMockVigem>,
    kb_state: Arc<Mutex<ObservableKeyboardState>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestRumbleReq {
    slot: usize,
    large: u8,
    small: u8,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestFaultReq {
    slot: usize,
    fail_plug: Option<String>,
    fail_report: Option<String>,
    delay_ms: Option<u64>,
}

fn harness_err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": msg.into() }))).into_response()
}

#[tokio::main]
async fn main() {
    let http_port = parse_port_env("HTTP_PORT", 3459);
    let udp_port = parse_port_env("UDP_PORT", 3460);
    let apk_port = parse_port_env("APK_PORT", 3461);
    let delay_ms = std::env::var("DUALPAD_HARNESS_DELAY_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(0)
        .min(500);

    let udp_addr = SocketAddr::from(([0, 0, 0, 0], udp_port));
    let udp_socket = match UdpSocket::bind(udp_addr).await {
        Ok(s) => Arc::new(s),
        Err(e) => {
            eprintln!("ERROR: Failed to bind harness UDP port {udp_port}: {e}");
            std::process::exit(1);
        }
    };
    let actual_udp_port = udp_socket
        .local_addr()
        .map(|a| a.port())
        .unwrap_or(udp_port);

    let admin_addr = SocketAddr::from(([127, 0, 0, 1], http_port));
    let admin_listener = match TcpListener::bind(admin_addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("ERROR: Failed to bind harness admin port 127.0.0.1:{http_port}: {e}");
            std::process::exit(1);
        }
    };
    let actual_http_port = admin_listener
        .local_addr()
        .map(|a| a.port())
        .unwrap_or(http_port);

    let apk_addr = SocketAddr::from(([0, 0, 0, 0], apk_port));
    let apk_listener = TcpListener::bind(apk_addr).await.ok();
    let actual_apk_port = apk_listener
        .as_ref()
        .and_then(|l| l.local_addr().ok())
        .map(|a| a.port())
        .unwrap_or(apk_port);

    let obs_vigem = Arc::new(ObservableMockVigem::new(Duration::from_millis(delay_ms)));
    let (kb_state, kb_backend) = ObservableKeyboardBackend::new();

    let config_dir = resolve_config_dir();
    let legacy_path = legacy_settings_path();
    let apk_path = resolve_apk_path();

    let state = AppState::new(
        actual_http_port,
        actual_udp_port,
        actual_apk_port,
        config_dir.clone(),
        legacy_path,
        apk_path,
        obs_vigem.clone(),
        Box::new(kb_backend),
        udp_socket.clone(),
    );

    let handles = HarnessHandles {
        vigem: obs_vigem.clone(),
        kb_state: kb_state.clone(),
    };

    let h_tel = handles.clone();
    let h_rumb = handles.clone();
    let h_fault = handles.clone();
    let h_reset = handles.clone();

    let test_routes: Router<Arc<AppState>> = Router::new()
        .route(
            "/api/test/telemetry",
            get(move |State(st): State<Arc<AppState>>| {
                let h = h_tel.clone();
                async move {
                    let snaps = st.snapshot_players();
                    let obs = h.vigem.snapshot_telemetry();
                    let mut players = Vec::with_capacity(MAX_PLAYERS);
                    for i in 0..MAX_PLAYERS {
                        let mut v = serde_json::to_value(&snaps[i]).unwrap_or_default();
                        if let Some(obj) = v.as_object_mut() {
                            obj.insert(
                                "output".into(),
                                serde_json::to_value(&obs[i]).unwrap_or_default(),
                            );
                        }
                        players.push(v);
                    }
                    let kb_snap = ObservableKeyboardBackend::snapshot(&h.kb_state);
                    let mut kb_val = serde_json::to_value(&kb_snap).unwrap_or_default();
                    if let Some(obj) = kb_val.as_object_mut() {
                        obj.insert(
                            "refcountHeld".into(),
                            serde_json::json!(st.keyboard_held_summary()),
                        );
                    }
                    Json(serde_json::json!({
                        "isMockHarness": true,
                        "backend": "queued-observable-mock-vigem+mock-keyboard",
                        "vigemAvailable": true,
                        "players": players,
                        "keyboard": kb_val,
                    }))
                }
            }),
        )
        .route(
            "/api/test/rumble",
            post(move |Json(req): Json<TestRumbleReq>| {
                let h = h_rumb.clone();
                async move {
                    if !(1..=MAX_PLAYERS).contains(&req.slot) {
                        return harness_err(
                            StatusCode::BAD_REQUEST,
                            format!("slot must be 1..={MAX_PLAYERS}"),
                        );
                    }
                    h.vigem.inject_rumble(req.slot - 1, req.large, req.small);
                    Json(serde_json::json!({ "ok": true })).into_response()
                }
            }),
        )
        .route(
            "/api/test/fault",
            post(move |Json(req): Json<TestFaultReq>| {
                let h = h_fault.clone();
                async move {
                    if !(1..=MAX_PLAYERS).contains(&req.slot) {
                        return harness_err(
                            StatusCode::BAD_REQUEST,
                            format!("slot must be 1..={MAX_PLAYERS}"),
                        );
                    }
                    h.vigem.set_slot_fault(
                        req.slot - 1,
                        req.fail_plug,
                        req.fail_report,
                        req.delay_ms,
                    );
                    Json(serde_json::json!({ "ok": true })).into_response()
                }
            }),
        )
        .route(
            "/api/test/reset-recent",
            post(move || {
                let h = h_reset.clone();
                async move {
                    h.vigem.reset_recent();
                    ObservableKeyboardBackend::reset_recent(&h.kb_state);
                    Json(serde_json::json!({ "ok": true }))
                }
            }),
        );

    let udp_state = state.clone();
    let udp_task = tokio::spawn(async move {
        let mut buf = [0u8; 256];
        loop {
            match udp_socket.recv_from(&mut buf).await {
                Ok((len, from)) => {
                    udp_state.handle_udp_packet(&buf[..len], from).await;
                }
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        }
    });

    let tick_state = state.clone();
    let tick_task = tokio::spawn(async move {
        let mut fast_tick = tokio::time::interval(Duration::from_millis(50));
        let mut counter = 0u32;
        loop {
            fast_tick.tick().await;
            counter = counter.wrapping_add(1);
            tick_state
                .tick_watchdog(std::time::Instant::now(), counter.is_multiple_of(20))
                .await;
        }
    });

    let apk_task = apk_listener.map(|listener| {
        let app = build_apk_router(state.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        })
    });

    println!(
        "\n  DualPad TEST HARNESS v{} (MOCK OBSERVABLE BACKEND — NOT FOR PRODUCTION)\n",
        env!("CARGO_PKG_VERSION")
    );
    println!("  Dashboard (Local):  http://127.0.0.1:{actual_http_port}");
    println!("  UDP Protocol v1.1:  127.0.0.1:{actual_udp_port} (0.0.0.0:{actual_udp_port})");
    println!("  Settings Dir:       {}\n", config_dir.display());

    let admin_app = build_admin_router_with_extra(state.clone(), Some(test_routes));
    let shutdown_state = state.clone();
    let shutdown_notify = state.shutdown_notify.clone();
    let serve_res = axum::serve(admin_listener, admin_app)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = shutdown_notify.notified() => {}
            }
            shutdown_state.shutdown().await;
        })
        .await;

    udp_task.abort();
    tick_task.abort();
    if let Some(t) = apk_task {
        t.abort();
    }
    state.shutdown().await;

    if let Err(e) = serve_res {
        eprintln!("ERROR: Harness admin server error: {e}");
        std::process::exit(1);
    }
}
