use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use dualpad_pc::desktop::{MockStartupManager, StartupManager};
use dualpad_pc::devices::{DetectedWindowsDevice, MockDeviceScanner};
use dualpad_pc::driver_setup::{DriverDiagnosticStatus, MockDriverSetupBackend};
use dualpad_pc::http::build_admin_router;
use dualpad_pc::keyboard::{
    detect_keymap_conflicts, KeyEvent, KeyMap, KeyboardBackend, SharedKeyboardState,
};
use dualpad_pc::profiles::built_in_profiles;
use dualpad_pc::protocol::{
    decode_pair_ack, encode_disconnect, encode_input_report, encode_pair_req, verify_tag,
    wrap_session_key, DisconnectPacket, InputReportPacket, PairReq, PairStatus,
    DISC_REASON_USER_EXIT, MSG_PAIR_ACK, MSG_STATUS_EVENT, PAIR_MODE_QR, STYLE_XBOX,
};
use dualpad_pc::session::{AppState, PlayerSettingsPatch};
use dualpad_pc::vigem::{
    Ds4Report, GamepadOutput, GamepadReport, MockVigemManager, VirtualControllerKind,
    DS4_BTN_CROSS, DS4_BTN_OPTIONS, DS4_BTN_R1, DS4_BTN_SHARE, DS4_DPAD_NONE, DS4_DPAD_NORTHEAST,
    DS4_SPECIAL_PS,
};
use dualpad_pc::MAX_PLAYERS;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};

#[derive(Default)]
struct RecordingKb {
    events: Arc<Mutex<Vec<KeyEvent>>>,
}

impl RecordingKb {
    fn shared() -> (Arc<Mutex<Vec<KeyEvent>>>, Box<dyn KeyboardBackend>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let kb = RecordingKb {
            events: events.clone(),
        };
        (events, Box::new(kb))
    }
}

impl KeyboardBackend for RecordingKb {
    fn send_events(&self, events: &[KeyEvent]) -> Result<usize, String> {
        self.events.lock().unwrap().extend_from_slice(events);
        Ok(events.len())
    }
}

struct Harness {
    state: Arc<AppState>,
    vigem: Arc<MockVigemManager>,
    kb_events: Arc<Mutex<Vec<KeyEvent>>>,
    dir: PathBuf,
    admin_port: u16,
    admin_task: Option<tokio::task::JoinHandle<()>>,
}

impl Harness {
    async fn new(tag: &str, vigem_available: bool) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("dualpad-v12-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        let vigem = Arc::new(MockVigemManager::new(vigem_available));
        let (kb_events, kb_backend) = RecordingKb::shared();
        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let udp_port = sock.local_addr().unwrap().port();
        let admin_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let admin_port = admin_listener.local_addr().unwrap().port();
        let state = AppState::new(
            admin_port,
            udp_port,
            0,
            dir.clone(),
            None,
            None,
            vigem.clone(),
            kb_backend,
            sock,
        );
        let st = state.clone();
        let admin_task = tokio::spawn(async move {
            let _ = axum::serve(admin_listener, build_admin_router(st)).await;
        });
        Self {
            state,
            vigem,
            kb_events,
            dir,
            admin_port,
            admin_task: Some(admin_task),
        }
    }

    async fn pair_qr(
        &self,
        dev_id: u8,
        pref_slot: u8,
        client: &UdpSocket,
    ) -> Result<(u64, [u8; 32], u8), PairStatus> {
        let inv = self.state.create_qr_invite(pref_slot);
        let k_b64 = inv
            .qr_uri
            .split("&k=")
            .nth(1)
            .unwrap()
            .split('&')
            .next()
            .unwrap();
        let secret: [u8; 32] = URL_SAFE_NO_PAD.decode(k_b64).unwrap().try_into().unwrap();
        let inv_id = u64::from_str_radix(&inv.invite_id, 16).unwrap();
        static NONCE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let seq = NONCE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut c_nonce = [dev_id.wrapping_add(40); 16];
        c_nonce[8..16].copy_from_slice(&seq.to_le_bytes());
        let req = encode_pair_req(
            &PairReq {
                pair_mode: PAIR_MODE_QR,
                pref_slot,
                initial_style: STYLE_XBOX,
                flags: 0,
                invite_id: inv_id,
                device_id: [dev_id; 16],
                client_nonce: c_nonce,
                device_name: format!("P{dev_id}Phone"),
            },
            &secret,
        );
        self.state
            .handle_udp_packet(&req, client.local_addr().unwrap())
            .await;
        let mut buf = [0u8; 256];
        let n = loop {
            let (len, _) = tokio::time::timeout(Duration::from_secs(2), client.recv_from(&mut buf))
                .await
                .expect("timed out waiting for PAIR_ACK")
                .unwrap();
            if len >= 4 && buf[3] == MSG_PAIR_ACK {
                break len;
            }
        };
        let ack = decode_pair_ack(&buf[..n], &secret).unwrap();
        if ack.status != PairStatus::Ok {
            return Err(ack.status);
        }
        // XOR key wrapping is its own inverse.
        let sk = wrap_session_key(
            &secret,
            &c_nonce,
            &ack.server_nonce,
            &ack.wrapped_session_key,
        );
        Ok((ack.session_id, sk, ack.assigned_slot))
    }

    async fn send_input(
        &self,
        client: &UdpSocket,
        session_id: u64,
        session_key: &[u8; 32],
        seq: u32,
        report: GamepadReport,
    ) {
        let pkt = encode_input_report(
            &InputReportPacket {
                session_id,
                seq,
                report_flags: 0,
                buttons: report.buttons,
                left_trigger: report.left_trigger,
                right_trigger: report.right_trigger,
                thumb_lx: report.thumb_lx,
                thumb_ly: report.thumb_ly,
                thumb_rx: report.thumb_rx,
                thumb_ry: report.thumb_ry,
            },
            session_key,
        );
        self.state
            .handle_udp_packet(&pkt, client.local_addr().unwrap())
            .await;
    }

    async fn raw_http(
        &self,
        method: &str,
        path: &str,
        body: Option<&str>,
        token: Option<&str>,
    ) -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.admin_port))
            .await
            .unwrap();
        let body_str = body.unwrap_or("");
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
            self.admin_port
        );
        if let Some(tok) = token {
            req.push_str(&format!("X-DualPad-Token: {tok}\r\n"));
        }
        if body.is_some() {
            req.push_str("Content-Type: application/json\r\n");
            req.push_str(&format!("Content-Length: {}\r\n", body_str.len()));
        }
        req.push_str("\r\n");
        req.push_str(body_str);
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut resp = String::new();
        let _ =
            tokio::time::timeout(Duration::from_secs(3), stream.read_to_string(&mut resp)).await;
        let status = resp
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        let body_out = resp
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_string())
            .unwrap_or_default();
        (status, body_out)
    }

    async fn teardown(mut self) {
        if let Some(t) = self.admin_task.take() {
            t.abort();
        }
        self.state.shutdown().await;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[tokio::test]
async fn four_players_mixed_modes_fifth_rejected_and_ds4_golden_report() {
    let h = Harness::new("4p-mixed", true).await;
    assert_eq!(MAX_PLAYERS, 4);

    // Configure P1=xbox, P2=ds4, P3=keyboard, P4=disabled
    h.state
        .update_player(
            2,
            PlayerSettingsPatch {
                output_mode: Some("ds4".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    h.state
        .update_player(
            3,
            PlayerSettingsPatch {
                output_mode: Some("keyboard".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    h.state
        .update_player(
            4,
            PlayerSettingsPatch {
                output_mode: Some("disabled".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let mut clients = Vec::new();
    let mut sessions = Vec::new();
    for i in 1..=4u8 {
        let c = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let (sid, sk, slot) = h.pair_qr(i, 0, &c).await.expect("4 players must pair");
        assert_eq!(slot, i);
        clients.push(c);
        sessions.push((sid, sk));
    }

    // 5th player must be rejected cleanly with ErrSlotsFull
    let c5 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let err5 = h.pair_qr(5, 0, &c5).await.unwrap_err();
    assert_eq!(err5, PairStatus::ErrSlotsFull);

    // Verify P1 Xbox plugged, P2 DS4 plugged, P3/P4 not virtual-plugged
    assert_eq!(h.vigem.slot_kind(0), Some(VirtualControllerKind::Xbox360));
    assert_eq!(
        h.vigem.slot_kind(1),
        Some(VirtualControllerKind::DualShock4)
    );
    assert!(!h.vigem.is_plugged(2));
    assert!(!h.vigem.is_plugged(3));

    // Send input to P2 (DS4): A/Cross + RB/R1 + Back/Share + Start/Options + Guide/PS + Up+Right + L2/R2 + extremes
    // Cardinal extremes avoid radial unit-circle clamping (which normalizes (-1,+1) to ~0.707)
    let ds4_in = GamepadReport {
        buttons: 0x1000 | 0x0200 | 0x0020 | 0x0010 | 0x0400 | 0x0001 | 0x0008,
        left_trigger: 180,
        right_trigger: 255,
        thumb_lx: 0,
        thumb_ly: 32767,
        thumb_rx: 32767,
        thumb_ry: 0,
    };
    h.send_input(&clients[1], sessions[1].0, &sessions[1].1, 1, ds4_in)
        .await;
    let ds4_out: Ds4Report = h
        .vigem
        .last_ds4_report(1)
        .expect("expected DS4 report on P2");
    assert_eq!(ds4_out.thumb_lx, 0x80);
    assert_eq!(ds4_out.thumb_ly, 0x00); // Y inverted: +32767 -> 0x00
    assert_eq!(ds4_out.thumb_rx, 0xFF);
    assert_eq!(ds4_out.thumb_ry, 0x80);
    assert_eq!(ds4_out.trigger_l, 180);
    assert_eq!(ds4_out.trigger_r, 255);
    assert_eq!(ds4_out.buttons & 0x0F, DS4_DPAD_NORTHEAST);
    assert_ne!(ds4_out.buttons & DS4_BTN_CROSS, 0);
    assert_ne!(ds4_out.buttons & DS4_BTN_R1, 0);
    assert_ne!(ds4_out.buttons & DS4_BTN_SHARE, 0);
    assert_ne!(ds4_out.buttons & DS4_BTN_OPTIONS, 0);
    assert_ne!(ds4_out.special & DS4_SPECIAL_PS, 0);

    // P3 keyboard mode receives Space (A button) -> emits key event
    h.kb_events.lock().unwrap().clear();
    h.send_input(
        &clients[2],
        sessions[2].0,
        &sessions[2].1,
        1,
        GamepadReport {
            buttons: 0x1000,
            ..Default::default()
        },
    )
    .await;
    assert!(
        !h.kb_events.lock().unwrap().is_empty(),
        "P3 keyboard mode should emit key down"
    );

    // Live switch P1 Xbox -> DS4 -> Keyboard -> Xbox
    h.state
        .update_player(
            1,
            PlayerSettingsPatch {
                output_mode: Some("ds4".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        h.vigem.slot_kind(0),
        Some(VirtualControllerKind::DualShock4)
    );
    h.state
        .update_player(
            1,
            PlayerSettingsPatch {
                output_mode: Some("keyboard".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(!h.vigem.is_plugged(0));
    h.state
        .update_player(
            1,
            PlayerSettingsPatch {
                output_mode: Some("xbox".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(h.vigem.slot_kind(0), Some(VirtualControllerKind::Xbox360));

    // Neutral DS4 check
    h.send_input(
        &clients[1],
        sessions[1].0,
        &sessions[1].1,
        2,
        GamepadReport::default(),
    )
    .await;
    let neutral_ds4 = h.vigem.last_ds4_report(1).unwrap();
    assert_eq!(neutral_ds4.buttons & 0x0F, DS4_DPAD_NONE);

    h.teardown().await;
}

#[tokio::test]
async fn all_six_pairwise_swaps_and_move_to_empty_port() {
    let h = Harness::new("6-swaps", true).await;
    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c3 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (s1, k1, _) = h.pair_qr(11, 1, &c1).await.unwrap();
    let (s2, k2, _) = h.pair_qr(12, 2, &c2).await.unwrap();
    let (s3, k3, _) = h.pair_qr(13, 3, &c3).await.unwrap();

    // Move P3 -> empty P4
    h.state.swap_or_move_slots(3, 4).await.unwrap();
    let mut buf = [0u8; 256];
    let (n, _) = c3.recv_from(&mut buf).await.unwrap();
    assert_eq!(buf[3], MSG_STATUS_EVENT);
    assert!(verify_tag(&k3, &buf[..n]));
    assert_eq!(buf[16], 4);
    assert!(!h.state.snapshot_players()[2].connected);
    assert!(h.state.snapshot_players()[3].connected);

    // Move P4 back to P3 and pair P4 so all 4 are active
    h.state.swap_or_move_slots(4, 3).await.unwrap();
    let c4 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (s4, k4, _) = h.pair_qr(14, 4, &c4).await.unwrap();

    let id_in_slot = |slot: usize| -> u64 {
        let p = &h.state.snapshot_players()[slot - 1];
        assert!(p.connected);
        let name = p.device_name.clone();
        match name.as_str() {
            "P11Phone" => s1,
            "P12Phone" => s2,
            "P13Phone" => s3,
            "P14Phone" => s4,
            other => panic!("unexpected device {other}"),
        }
    };

    let pairs = [(1, 2), (1, 3), (1, 4), (2, 3), (2, 4), (3, 4)];
    for (a, b) in pairs {
        let before_a = id_in_slot(a);
        let before_b = id_in_slot(b);
        h.state.swap_or_move_slots(a, b).await.unwrap();
        assert_eq!(id_in_slot(a), before_b, "swap ({a},{b}) failed on slot {a}");
        assert_eq!(id_in_slot(b), before_a, "swap ({a},{b}) failed on slot {b}");
    }
    let _ = (k1, k2, k4);
    h.teardown().await;
}

#[test]
fn four_player_shared_keyboard_refcount_right_stick_dpad_and_conflicts() {
    let (events, kb) = RecordingKb::shared();
    let mut shared = SharedKeyboardState::new(kb);
    let mut maps: [KeyMap; MAX_PLAYERS] = std::array::from_fn(|_| KeyMap::player1_default());
    for m in &mut maps {
        m.a = "Space".to_string();
        m.rs_up = "I".to_string();
        m.dpad_up = "PageUp".to_string();
    }
    let refs: [&KeyMap; MAX_PLAYERS] = std::array::from_fn(|i| &maps[i]);
    let conflicts = detect_keymap_conflicts(&refs);
    assert!(
        conflicts
            .iter()
            .any(|c| c.key == "Space" && c.owners.len() == 4),
        "expected 4-player SPACE conflict, got {conflicts:?}"
    );
    let compiled: Vec<_> = maps.iter().map(|m| m.compile()).collect();

    // All 4 press Space
    let press_a = GamepadReport {
        buttons: 0x1000,
        ..Default::default()
    };
    for (i, cmap) in compiled.iter().enumerate().take(MAX_PLAYERS) {
        shared
            .apply_report_with_thresholds(i, &press_a, cmap, 0.15, 0.15, 80)
            .unwrap();
    }
    // Exactly 1 key-down for Space
    let downs = events.lock().unwrap().iter().filter(|e| !e.key_up).count();
    let ups = events.lock().unwrap().iter().filter(|e| e.key_up).count();
    assert_eq!(downs, 1);
    assert_eq!(ups, 0);

    // Release 3 players -> Space MUST remain held
    let neutral = GamepadReport::default();
    for (i, cmap) in compiled.iter().enumerate().take(3) {
        shared
            .apply_report_with_thresholds(i, &neutral, cmap, 0.15, 0.15, 80)
            .unwrap();
    }
    assert_eq!(
        events.lock().unwrap().iter().filter(|e| e.key_up).count(),
        0
    );

    // Release 4th player -> Space finally released
    shared
        .apply_report_with_thresholds(3, &neutral, &compiled[3], 0.15, 0.15, 80)
        .unwrap();
    assert_eq!(
        events.lock().unwrap().iter().filter(|e| e.key_up).count(),
        1
    );

    // Right stick up & independent D-pad up fire distinct keys
    events.lock().unwrap().clear();
    let rs_and_dp = GamepadReport {
        buttons: 0x0001, // D-pad up
        thumb_ry: 32000, // Right stick up
        ..Default::default()
    };
    shared
        .apply_report_with_thresholds(0, &rs_and_dp, &compiled[0], 0.15, 0.15, 80)
        .unwrap();
    assert_eq!(
        events.lock().unwrap().iter().filter(|e| !e.key_up).count(),
        2
    );
}

#[tokio::test]
async fn profiles_http_routes_devices_driver_desktop_and_diagnostics_redaction() {
    let h = Harness::new("http-v12", true).await;
    let tok = h.state.admin_token.clone();

    // Inject deterministic mocks
    let mock_scanner = Arc::new(MockDeviceScanner::new(vec![DetectedWindowsDevice {
        id: "xinput-0".to_string(),
        name: "XInput Controller #1".to_string(),
        controller_type: "xbox360".to_string(),
        dualpad_port: None,
        windows_index: Some(0),
        xinput_user_index: Some(0),
        connected: true,
        origin: "unknown".to_string(),
        readiness: "ready".to_string(),
        driver_status: "XInput active".to_string(),
        error: None,
    }]));
    let mock_driver = Arc::new(MockDriverSetupBackend::new(
        DriverDiagnosticStatus::Missing,
        true,
        true,
        false,
    ));
    let mock_startup = Arc::new(MockStartupManager::new());
    h.state.set_device_scanner(mock_scanner.clone());
    h.state.set_driver_setup(mock_driver.clone());
    h.state.set_startup_manager(mock_startup.clone());

    // Built-in profiles (9 total, including pes-compat)
    let builtins = built_in_profiles(true);
    assert_eq!(builtins.len(), 9);
    let (st, list_body) = h.raw_http("GET", "/api/profiles", None, None).await;
    assert_eq!(st, 200);
    let list_json: serde_json::Value = serde_json::from_str(&list_body).unwrap();
    assert_eq!(list_json["profiles"].as_array().unwrap().len(), 9);

    // Apply PES Compatibility Mode
    let (st, _) = h
        .raw_http(
            "POST",
            "/api/profiles/apply",
            Some(r#"{"id":"pes-compat"}"#),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 200);
    let modes: Vec<String> = h
        .state
        .snapshot_players()
        .iter()
        .map(|p| p.settings.output_mode.clone())
        .collect();
    assert_eq!(modes, vec!["xbox", "ds4", "xbox", "ds4"]);

    // Reject oversized import (>64 KiB)
    let huge = "x".repeat(70 * 1024);
    let import_body = serde_json::json!({ "json": huge }).to_string();
    let (st, _) = h
        .raw_http(
            "POST",
            "/api/profiles/import",
            Some(&import_body),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 400);

    // Custom profile save -> export -> delete
    let mut custom = builtins[0].clone();
    custom.id = "my-v12-custom".to_string();
    custom.name = "My Custom Setup".to_string();
    custom.built_in = false;
    let save_body = serde_json::to_string(&custom).unwrap();
    let (st, _) = h
        .raw_http("POST", "/api/profiles/save", Some(&save_body), Some(&tok))
        .await;
    assert_eq!(st, 200);
    let (st, exp_body) = h
        .raw_http("GET", "/api/profiles/export/my-v12-custom", None, None)
        .await;
    assert_eq!(st, 200);
    assert!(exp_body.contains("My Custom Setup"));
    let (st, _) = h
        .raw_http(
            "POST",
            "/api/profiles/delete",
            Some(r#"{"id":"my-v12-custom"}"#),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 200);

    // CSRF protection checks on new endpoints
    let (st, _) = h
        .raw_http("POST", "/api/swap", Some(r#"{"from":1,"to":3}"#), None)
        .await;
    assert_eq!(st, 403);
    let (st, _) = h
        .raw_http("POST", "/api/players/disconnect-all", Some("{}"), None)
        .await;
    assert_eq!(st, 403);
    let (st, _) = h
        .raw_http(
            "POST",
            "/api/driver/install",
            Some(r#"{"consent":true}"#),
            None,
        )
        .await;
    assert_eq!(st, 403);

    // /api/swap with explicit {from,to}
    let (st, _) = h
        .raw_http(
            "POST",
            "/api/swap",
            Some(r#"{"from":1,"to":3}"#),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 200);

    // /api/devices/windows & joy.cpl
    let (st, dev_body) = h
        .raw_http("GET", "/api/devices/windows?force=1", None, None)
        .await;
    assert_eq!(st, 200);
    assert!(dev_body.contains("XInput Controller #1"));
    let (st, _) = h
        .raw_http(
            "POST",
            "/api/devices/windows/joycpl",
            Some("{}"),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 200);
    assert_eq!(mock_scanner.joy_cpl_calls(), 1);

    // /api/driver/install requires consent=true
    let (st, _) = h
        .raw_http(
            "POST",
            "/api/driver/install",
            Some(r#"{"consent":false}"#),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 400);
    assert_eq!(*mock_driver.install_calls.lock().unwrap(), 0);
    let (st, inst_body) = h
        .raw_http(
            "POST",
            "/api/driver/install",
            Some(r#"{"consent":true}"#),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 200);
    assert!(inst_body.contains("\"verifiedSha256\":true"));
    assert_eq!(*mock_driver.install_calls.lock().unwrap(), 1);

    // /api/desktop/settings updates MockStartupManager
    let (st, _) = h
        .raw_http(
            "POST",
            "/api/desktop/settings",
            Some(r#"{"startWithWindows":true,"startMinimized":true}"#),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 200);
    assert!(mock_startup.status().enabled);

    // /api/diagnostics redacts pairing secrets, hex keys, and 6-digit codes
    h.state.diagnostics.info(
        "pairing",
        "code=654321 k=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA hex=0123456789abcdef0123456789abcdef",
    );
    let (st, diag_body) = h.raw_http("GET", "/api/diagnostics", None, None).await;
    assert_eq!(st, 200);
    assert!(!diag_body.contains("654321"));
    assert!(!diag_body.contains("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"));
    assert!(!diag_body.contains("0123456789abcdef0123456789abcdef"));

    // /api/players/disconnect-all clears all active sessions
    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let _ = h.pair_qr(21, 1, &c1).await.unwrap();
    let (st, _) = h
        .raw_http(
            "POST",
            "/api/players/disconnect-all",
            Some("{}"),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 200);
    assert!(h.state.snapshot_players().iter().all(|p| !p.connected));

    h.teardown().await;
}

#[tokio::test]
async fn rapid_4p_connect_swap_mode_switch_disconnect_stress_100_cycles() {
    let h = Harness::new("stress-100", true).await;
    let clients = [
        UdpSocket::bind("127.0.0.1:0").await.unwrap(),
        UdpSocket::bind("127.0.0.1:0").await.unwrap(),
        UdpSocket::bind("127.0.0.1:0").await.unwrap(),
        UdpSocket::bind("127.0.0.1:0").await.unwrap(),
    ];

    for cycle in 0..100u32 {
        let mut sessions = Vec::new();
        if cycle < 2 {
            // Real loopback UDP sockets with full PAIR_ACK MAC verification (8 <= 10/min limit).
            for (i, client) in clients.iter().enumerate() {
                let (sid, sk, _) = h
                    .pair_qr((50 + i) as u8, (i + 1) as u8, client)
                    .await
                    .expect("pair in stress cycle");
                sessions.push((sid, sk));
            }
        } else {
            // Distinct simulated LAN client IPs keep the real per-IP rate limiter active on Linux & Windows.
            for i in 0..MAX_PLAYERS {
                let pref_slot = (i + 1) as u8;
                let inv = h.state.create_qr_invite(pref_slot);
                let k_b64 = inv
                    .qr_uri
                    .split("&k=")
                    .nth(1)
                    .unwrap()
                    .split('&')
                    .next()
                    .unwrap();
                let secret: [u8; 32] = URL_SAFE_NO_PAD.decode(k_b64).unwrap().try_into().unwrap();
                let inv_id = u64::from_str_radix(&inv.invite_id, 16).unwrap();
                let mut c_nonce = [i as u8; 16];
                c_nonce[8..12].copy_from_slice(&cycle.to_le_bytes());
                let req = encode_pair_req(
                    &PairReq {
                        pair_mode: PAIR_MODE_QR,
                        pref_slot,
                        initial_style: STYLE_XBOX,
                        flags: 0,
                        invite_id: inv_id,
                        device_id: [(50 + i) as u8; 16],
                        client_nonce: c_nonce,
                        device_name: format!("StressP{}", i + 1),
                    },
                    &secret,
                );
                let addr: std::net::SocketAddr =
                    format!("192.168.{}.{}", (cycle % 250) + 1, i + 10)
                        .parse::<std::net::IpAddr>()
                        .map(|ip| std::net::SocketAddr::new(ip, 41000 + i as u16))
                        .unwrap();
                h.state.handle_udp_packet(&req, addr).await;
                assert!(
                    h.state.snapshot_players()[i].connected,
                    "slot {} should connect on cycle {cycle}",
                    i + 1
                );
            }
        }

        // Pairwise swap and live mode flip on every cycle
        let a = ((cycle as usize) % 4) + 1;
        let b = (((cycle as usize) + 1) % 4) + 1;
        h.state.swap_or_move_slots(a, b).await.unwrap();
        let mode = match cycle % 3 {
            0 => "ds4",
            1 => "keyboard",
            _ => "xbox",
        };
        h.state
            .update_player(
                a,
                PlayerSettingsPatch {
                    output_mode: Some(mode.to_string()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();

        if cycle < 2 && cycle % 2 == 1 {
            for (i, (sid, sk)) in sessions.iter().enumerate() {
                let pkt = encode_disconnect(
                    &DisconnectPacket {
                        session_id: *sid,
                        seq: 1,
                        reason: DISC_REASON_USER_EXIT,
                    },
                    sk,
                );
                h.state
                    .handle_udp_packet(&pkt, clients[i].local_addr().unwrap())
                    .await;
            }
        } else {
            h.state.disconnect_all().await;
        }

        for idx in 0..MAX_PLAYERS {
            assert!(!h.state.snapshot_players()[idx].connected);
            assert!(
                !h.vigem.is_plugged(idx),
                "ghost virtual controller on slot {} after cycle {cycle}",
                idx + 1
            );
        }
    }

    h.teardown().await;
}

#[tokio::test]
async fn profile_ids_unicode_coexistence_crud_and_import_policies() {
    let h = Harness::new("prof-crud", true).await;
    let tok = h.state.admin_token.clone();

    // Create "PES 2026" and "PES-2026" -> must coexist with distinct immutable IDs
    let (st, b1) = h
        .raw_http(
            "POST",
            "/api/profiles/save-as",
            Some(r#"{"name":"PES 2026","description":"Space name"}"#),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 200);
    let p1 = serde_json::from_str::<serde_json::Value>(&b1).unwrap()["profile"].clone();
    let id1 = p1["id"].as_str().unwrap().to_string();

    let (st, b2) = h
        .raw_http(
            "POST",
            "/api/profiles/save-as",
            Some(r#"{"name":"PES-2026","description":"Hyphen name"}"#),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 200);
    let p2 = serde_json::from_str::<serde_json::Value>(&b2).unwrap()["profile"].clone();
    let id2 = p2["id"].as_str().unwrap().to_string();
    assert_ne!(id1, id2, "PES 2026 and PES-2026 must get distinct IDs");
    assert!(id1.starts_with("prof-") && id2.starts_with("prof-"));

    // Duplicate name, punctuation, Arabic, French, and 64-char Unicode name
    let long64 = "é".repeat(64);
    for name in [
        "PES 2026",
        "PES!!! / 2026?",
        "بيس ٢٠٢٦",
        "Tournoi Été",
        long64.as_str(),
    ] {
        let body = serde_json::json!({ "name": name, "description": "unicode test" }).to_string();
        let (st, _) = h
            .raw_http("POST", "/api/profiles/create", Some(&body), Some(&tok))
            .await;
        assert_eq!(st, 200, "Failed creating profile '{name}'");
    }

    // Rename preserves immutable ID
    let ren_body = serde_json::json!({
        "id": id1,
        "name": "PES 2026 Finals",
        "description": "Updated desc"
    })
    .to_string();
    let (st, ren_out) = h
        .raw_http("POST", "/api/profiles/rename", Some(&ren_body), Some(&tok))
        .await;
    assert_eq!(st, 200);
    let ren_prof = serde_json::from_str::<serde_json::Value>(&ren_out).unwrap()["profile"].clone();
    assert_eq!(ren_prof["id"].as_str().unwrap(), id1);
    assert_eq!(ren_prof["name"].as_str().unwrap(), "PES 2026 Finals");

    // Duplicate creates new immutable ID
    let dup_body = serde_json::json!({ "id": id2 }).to_string();
    let (st, dup_out) = h
        .raw_http(
            "POST",
            "/api/profiles/duplicate",
            Some(&dup_body),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 200);
    let dup_id = serde_json::from_str::<serde_json::Value>(&dup_out).unwrap()["profile"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(dup_id, id2);

    // Save with existing ID MUST return 409 Conflict (never silent overwrite)
    let (st, _) = h
        .raw_http(
            "POST",
            "/api/profiles/save",
            Some(&serde_json::to_string(&ren_prof).unwrap()),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 409);

    // Import conflict policies: reject (409), keepBoth (new ID), overwrite (same ID)
    let exported = serde_json::to_string(&ren_prof).unwrap();
    let imp_reject =
        serde_json::json!({ "json": exported, "conflictPolicy": "reject" }).to_string();
    let (st, rej_body) = h
        .raw_http(
            "POST",
            "/api/profiles/import",
            Some(&imp_reject),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 409);
    assert!(rej_body.contains("profile_id_conflict"));

    let imp_keep =
        serde_json::json!({ "json": exported, "conflictPolicy": "keepBoth" }).to_string();
    let (st, keep_body) = h
        .raw_http("POST", "/api/profiles/import", Some(&imp_keep), Some(&tok))
        .await;
    assert_eq!(st, 200);
    let keep_id = serde_json::from_str::<serde_json::Value>(&keep_body).unwrap()["profile"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(keep_id, id1);

    let mut overwritten = ren_prof.clone();
    overwritten["name"] = serde_json::json!("PES 2026 Overwritten");
    let imp_over = serde_json::json!({
        "json": serde_json::to_string(&overwritten).unwrap(),
        "conflictPolicy": "overwrite"
    })
    .to_string();
    let (st, over_body) = h
        .raw_http("POST", "/api/profiles/import", Some(&imp_over), Some(&tok))
        .await;
    assert_eq!(st, 200);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&over_body).unwrap()["profile"]["id"]
            .as_str()
            .unwrap(),
        id1
    );

    // Set default & restore default
    let (st, def_body) = h
        .raw_http(
            "POST",
            "/api/profiles/default",
            Some(&serde_json::json!({ "id": "keyboard-4p" }).to_string()),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 200);
    assert!(def_body.contains("keyboard-4p"));

    let (st, _) = h
        .raw_http(
            "POST",
            "/api/profiles/restore-default",
            Some("{}"),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 200);
    assert!(h
        .state
        .snapshot_players()
        .iter()
        .all(|p| p.settings.output_mode == "keyboard"));

    // Update custom profile & delete
    let upd_body = serde_json::json!({
        "id": id2,
        "name": "PES-2026 Updated"
    })
    .to_string();
    let (st, _) = h
        .raw_http("POST", "/api/profiles/update", Some(&upd_body), Some(&tok))
        .await;
    assert_eq!(st, 200);

    // Verify production router NEVER exposes /api/test/telemetry
    let (st, _) = h.raw_http("GET", "/api/test/telemetry", None, None).await;
    assert_eq!(st, 404);

    h.teardown().await;
}

#[tokio::test]
async fn transactional_profile_apply_diff_no_fallback_and_rollbacks() {
    // 1. ViGEm unavailable -> virtual profiles return 409 without silent keyboard fallback
    let h_nov = Harness::new("prof-novigem", false).await;
    let tok = h_nov.state.admin_token.clone();
    for id in [
        "pes-compat",
        "xbox-4p",
        "ds4-4p",
        "fifa-football",
        "blur-racing",
        "fighting-arcade",
        "mixed-controllers",
    ] {
        let (st, body) = h_nov
            .raw_http(
                "POST",
                "/api/profiles/apply",
                Some(&serde_json::json!({ "id": id }).to_string()),
                Some(&tok),
            )
            .await;
        assert_eq!(
            st, 409,
            "Expected 409 for virtual profile '{id}' without ViGEmBus, got {st}: {body}"
        );
    }
    let (st, _) = h_nov
        .raw_http(
            "POST",
            "/api/profiles/apply",
            Some(r#"{"id":"keyboard-4p"}"#),
            Some(&tok),
        )
        .await;
    assert_eq!(st, 200);
    h_nov.teardown().await;

    // 2. Diff-only apply leaves unchanged ports (generation, rumble, shared KB refcount) intact
    let h = Harness::new("prof-diff", true).await;
    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (s1, k1, _) = h.pair_qr(1, 1, &c1).await.unwrap();
    let (s2, k2, _) = h.pair_qr(2, 2, &c2).await.unwrap();

    // Put P1 and P2 in keyboard mode sharing Space on button A
    let mut km1 = KeyMap::player1_default();
    km1.a = "Space".into();
    let mut km2 = KeyMap::player2_default();
    km2.a = "Space".into();
    h.state
        .update_player(
            1,
            PlayerSettingsPatch {
                output_mode: Some("keyboard".into()),
                key_map: Some(km1),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    h.state
        .update_player(
            2,
            PlayerSettingsPatch {
                output_mode: Some("keyboard".into()),
                key_map: Some(km2),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let space = dualpad_pc::keyboard::key_name_to_binding("Space").unwrap();
    h.send_input(
        &c1,
        s1,
        &k1,
        1,
        GamepadReport {
            buttons: 0x1000,
            ..Default::default()
        },
    )
    .await;
    h.send_input(
        &c2,
        s2,
        &k2,
        1,
        GamepadReport {
            buttons: 0x1000,
            ..Default::default()
        },
    )
    .await;
    assert_eq!(h.state.keyboard_held_count(space), 2);

    // Build custom profile that changes ONLY P2 to Xbox while keeping P1 identical
    let mut players: [dualpad_pc::config::PlayerSettings; MAX_PLAYERS] =
        std::array::from_fn(|i| h.state.snapshot_players()[i].settings.clone());
    players[1].output_mode = "xbox".into();
    let p1_gen_before = h.state.snapshot_players()[0].output_gen;
    let cp = h
        .state
        .create_custom_profile("OnlyP2".into(), "".into(), Some(players))
        .unwrap();
    h.state.apply_profile(&cp.id).await.unwrap();
    assert_eq!(
        h.state.snapshot_players()[0].output_gen,
        p1_gen_before,
        "Unchanged P1 must keep output_gen"
    );
    assert_eq!(
        h.state.keyboard_held_count(space),
        1,
        "P1 must retain Space ownership while P2 released"
    );

    // 3. Partial P2 plug failure rolls back P1 & P2 to previous coherent profile
    let mut fail_players: [dualpad_pc::config::PlayerSettings; MAX_PLAYERS] =
        std::array::from_fn(|i| h.state.snapshot_players()[i].settings.clone());
    fail_players[0].output_mode = "ds4".into();
    fail_players[1].output_mode = "ds4".into();
    let cp_fail = h
        .state
        .create_custom_profile("PartialFail".into(), "".into(), Some(fail_players))
        .unwrap();
    h.vigem
        .set_fail_plug_slot(1, Some("simulated P2 DS4 init error".into()));
    let err = h.state.apply_profile(&cp_fail.id).await.unwrap_err();
    assert!(
        err.contains("rolled back"),
        "Expected rollback error, got: {err}"
    );
    let after_rb = h.state.snapshot_players();
    assert_eq!(
        after_rb[0].settings.output_mode, "keyboard",
        "P1 must roll back to keyboard"
    );
    assert_eq!(
        after_rb[1].settings.output_mode, "xbox",
        "P2 must roll back to xbox"
    );
    h.vigem.set_fail_plug_slot(1, None);

    h.teardown().await;
}

#[cfg(feature = "test-harness")]
#[tokio::test]
async fn observable_mock_vigem_four_ds4_pids_and_async_worker_rollback() {
    use dualpad_pc::keyboard::{KeyEvent, ObservableKeyboardBackend};
    use dualpad_pc::vigem::{
        ds4_product_id_for_slot, ObservableMockVigem, DS4_PID_REV1, DS4_PID_REV2,
    };

    let obs = Arc::new(ObservableMockVigem::new(Duration::ZERO));
    for slot in 0..MAX_PLAYERS {
        obs.plug_in_kind(slot, VirtualControllerKind::DualShock4)
            .unwrap();
        assert!(obs.wait_idle(slot, Duration::from_secs(2)));
    }
    let snap = obs.snapshot_telemetry();
    assert_eq!(snap[0].ds4_product_id, Some(DS4_PID_REV1));
    assert_eq!(snap[1].ds4_product_id, Some(DS4_PID_REV2));
    assert_eq!(snap[2].ds4_product_id, Some(DS4_PID_REV1));
    assert_eq!(snap[3].ds4_product_id, Some(DS4_PID_REV2));
    assert_eq!(ds4_product_id_for_slot(0), 0x05C4);
    assert_eq!(ds4_product_id_for_slot(1), 0x09CC);
    obs.shutdown();

    let (kb_state, kb_backend) = ObservableKeyboardBackend::new();
    let space = dualpad_pc::keyboard::key_name_to_binding("Space").unwrap();
    kb_backend
        .send_events(&[KeyEvent {
            binding: space,
            key_up: false,
        }])
        .unwrap();
    assert_eq!(
        ObservableKeyboardBackend::snapshot(&kb_state)
            .os_held_keys
            .len(),
        1
    );
    kb_backend
        .send_events(&[KeyEvent {
            binding: space,
            key_up: true,
        }])
        .unwrap();
    assert!(ObservableKeyboardBackend::snapshot(&kb_state)
        .os_held_keys
        .is_empty());

    // Async worker plug failure inside ObservableMockVigem triggers rollback via wait_slot_settled
    let dir = std::env::temp_dir().join(format!(
        "dualpad-obs-rb-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let vigem = Arc::new(ObservableMockVigem::new(Duration::ZERO));
    let (_, kb2) = ObservableKeyboardBackend::new();
    let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let udp_port = sock.local_addr().unwrap().port();
    let state = AppState::new(
        0,
        udp_port,
        0,
        dir.clone(),
        None,
        None,
        vigem.clone(),
        Box::new(kb2),
        sock,
    );
    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    for (dev, slot, cli) in [(1u8, 1u8, &c1), (2u8, 2u8, &c2)] {
        let inv = state.create_qr_invite(slot);
        let k_b64 = inv
            .qr_uri
            .split("&k=")
            .nth(1)
            .unwrap()
            .split('&')
            .next()
            .unwrap();
        let secret: [u8; 32] = URL_SAFE_NO_PAD.decode(k_b64).unwrap().try_into().unwrap();
        let inv_id = u64::from_str_radix(&inv.invite_id, 16).unwrap();
        let req = encode_pair_req(
            &PairReq {
                pair_mode: PAIR_MODE_QR,
                pref_slot: slot,
                initial_style: STYLE_XBOX,
                flags: 0,
                invite_id: inv_id,
                device_id: [dev; 16],
                client_nonce: [dev + 50; 16],
                device_name: format!("ObsP{slot}"),
            },
            &secret,
        );
        state
            .handle_udp_packet(&req, cli.local_addr().unwrap())
            .await;
    }
    assert!(vigem.wait_idle(0, Duration::from_secs(2)));
    assert!(vigem.wait_idle(1, Duration::from_secs(2)));
    vigem.set_slot_fault(1, Some("async worker DS4 failure".into()), None, None);
    let err = state.apply_profile("pes-compat").await.unwrap_err();
    assert!(
        err.contains("rolled back"),
        "Expected async worker rollback, got: {err}"
    );
    assert_eq!(state.snapshot_players()[1].settings.output_mode, "xbox");
    state.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}
