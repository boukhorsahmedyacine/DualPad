use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use dualpad_pc::http::{build_admin_router, build_apk_router};
use dualpad_pc::keyboard::{KeyBinding, KeyEvent, KeyMap, KeyboardBackend};
use dualpad_pc::protocol::{
    decode_pair_ack, decode_pong, encode_disconnect, encode_input_report, encode_pair_req,
    encode_ping, encode_style_update, manual_auth_key, wrap_session_key, InputReportPacket,
    PairReq, PairStatus, PingPacket, StyleUpdatePacket, DISC_REASON_USER_EXIT,
    MSG_DISCONNECT_NOTICE, MSG_STATUS_EVENT, NOTICE_MANUAL_DISCONNECT, PAIR_MODE_MANUAL,
    PAIR_MODE_QR, PAIR_MODE_RECONNECT, PONG_FLAG_INPUT_STALE, STATUS_FLAG_SLOT_CHANGED, STYLE_PS,
    STYLE_XBOX,
};
use dualpad_pc::session::{AppState, PlayerSettingsPatch};
use dualpad_pc::vigem::{ControllerReadyState, GamepadOutput, GamepadReport, MockVigemManager};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::{TcpListener, UdpSocket};

struct RecordingKb {
    events: Arc<Mutex<Vec<KeyEvent>>>,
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
    #[allow(dead_code)]
    kb_events: Arc<Mutex<Vec<KeyEvent>>>,
    dir: std::path::PathBuf,
}

impl Harness {
    async fn new(vigem_ok: bool) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("dualpad-int-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        let apk_file = dir.join("DualPad.apk");
        std::fs::write(&apk_file, b"PK\x03\x04dummyapkdata").unwrap();

        let sock = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let udp_port = sock.local_addr().unwrap().port();
        let vigem = Arc::new(MockVigemManager::new(vigem_ok));
        let kb_events = Arc::new(Mutex::new(Vec::new()));
        let state = AppState::new(
            0,
            udp_port,
            0,
            dir.clone(),
            None,
            Some(apk_file),
            vigem.clone(),
            Box::new(RecordingKb {
                events: kb_events.clone(),
            }),
            sock,
        );
        Self {
            state,
            vigem,
            kb_events,
            dir,
        }
    }

    async fn pair_qr(
        &self,
        dev_id: [u8; 16],
        pref_slot: u8,
        style: u8,
        client_sock: &UdpSocket,
    ) -> (u64, [u8; 32], u8, [u8; 32]) {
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
        let c_nonce = [dev_id[0].wrapping_add(11); 16];
        let req = encode_pair_req(
            &PairReq {
                pair_mode: PAIR_MODE_QR,
                pref_slot,
                initial_style: style,
                flags: 0,
                invite_id: inv_id,
                device_id: dev_id,
                client_nonce: c_nonce,
                device_name: format!("Phone{}", dev_id[0]),
            },
            &secret,
        );
        self.state
            .handle_udp_packet(&req, client_sock.local_addr().unwrap())
            .await;

        let mut buf = [0u8; 256];
        let (len, _) =
            tokio::time::timeout(Duration::from_secs(2), client_sock.recv_from(&mut buf))
                .await
                .expect("expected PAIR_ACK")
                .unwrap();
        let ack = decode_pair_ack(&buf[..len], &secret).unwrap();
        assert_eq!(ack.status, PairStatus::Ok);
        // Unwrap session and device keys using identical domain-separated masks.
        let s_key = unwrap_key(
            b"dualpad-v1.1-wrap-sess:",
            &secret,
            &c_nonce,
            &ack.server_nonce,
            &ack.wrapped_session_key,
        );
        let d_key = unwrap_key(
            b"dualpad-v1.1-wrap-dev:",
            &secret,
            &c_nonce,
            &ack.server_nonce,
            &ack.wrapped_device_key,
        );
        // Sanity check wrap symmetry
        assert_eq!(
            wrap_session_key(&secret, &c_nonce, &ack.server_nonce, &s_key),
            ack.wrapped_session_key
        );
        (ack.session_id, s_key, ack.assigned_slot, d_key)
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn unwrap_key(
    domain: &[u8],
    auth_key: &[u8; 32],
    c_nonce: &[u8; 16],
    s_nonce: &[u8; 16],
    wrapped: &[u8; 32],
) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(domain);
    h.update(auth_key);
    h.update(c_nonce);
    h.update(s_nonce);
    let mask = h.finalize();
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = wrapped[i] ^ mask[i];
    }
    out
}

#[tokio::test]
async fn two_players_independent_swap_occupied_slot_and_disconnect() {
    let h = Harness::new(true).await;
    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c3 = UdpSocket::bind("127.0.0.1:0").await.unwrap();

    let (s1, k1, slot1, _dk1) = h.pair_qr([1; 16], 1, STYLE_XBOX, &c1).await;
    let (s2, k2, slot2, _dk2) = h.pair_qr([2; 16], 2, STYLE_PS, &c2).await;
    assert_eq!(slot1, 1);
    assert_eq!(slot2, 2);
    assert!(h.vigem.is_plugged(0));
    assert!(h.vigem.is_plugged(1));

    // Third device cannot displace P1 or claim slot when full.
    let inv3 = h.state.create_qr_invite(1);
    let k3_b64 = inv3
        .qr_uri
        .split("&k=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap();
    let sec3: [u8; 32] = URL_SAFE_NO_PAD.decode(k3_b64).unwrap().try_into().unwrap();
    let inv3_id = u64::from_str_radix(&inv3.invite_id, 16).unwrap();
    let req3 = encode_pair_req(
        &PairReq {
            pair_mode: PAIR_MODE_QR,
            pref_slot: 1,
            initial_style: STYLE_PS,
            flags: 0,
            invite_id: inv3_id,
            device_id: [3; 16],
            client_nonce: [33; 16],
            device_name: "Intruder".into(),
        },
        &sec3,
    );
    h.state
        .handle_udp_packet(&req3, c3.local_addr().unwrap())
        .await;
    let mut buf = [0u8; 256];
    let (n, _) = c3.recv_from(&mut buf).await.unwrap();
    let ack3 = decode_pair_ack(&buf[..n], &sec3).unwrap();
    assert_eq!(ack3.status, PairStatus::ErrSlotOccupied);

    // Swap P1 <-> P2 even though phones originally requested forced slots 1 and 2.
    h.state.swap_players().await.unwrap();
    let (n1, _) = c1.recv_from(&mut buf).await.unwrap();
    assert_eq!(buf[3], MSG_STATUS_EVENT);
    assert_eq!(buf[16], 2); // P1 phone is now slot 2!
    assert_eq!(buf[19], 0xFF); // style unchanged!
    assert_ne!(buf[20] & STATUS_FLAG_SLOT_CHANGED, 0);
    let _ = n1;

    // Drain duplicate swap notice
    let _ = c1.recv_from(&mut buf).await.unwrap();

    // Sending input with session s1 must control slot 2 (index 1) and NEVER undo the swap!
    let rep = encode_input_report(
        &InputReportPacket {
            session_id: s1,
            seq: 1,
            buttons: 0x1000,
            left_trigger: 0,
            right_trigger: 200,
            thumb_lx: 32767,
            thumb_ly: 0,
            thumb_rx: 0,
            thumb_ry: 0,
            report_flags: 0,
        },
        &k1,
    );
    h.state
        .handle_udp_packet(&rep, c1.local_addr().unwrap())
        .await;
    assert_eq!(h.state.snapshot_players()[1].report.buttons, 0x1000);
    assert_eq!(h.state.snapshot_players()[0].report.buttons, 0);

    // Duplicate and out-of-order reports are rejected.
    let rep_old = encode_input_report(
        &InputReportPacket {
            session_id: s1,
            seq: 1,
            buttons: 0,
            left_trigger: 0,
            right_trigger: 0,
            thumb_lx: 0,
            thumb_ly: 0,
            thumb_rx: 0,
            thumb_ry: 0,
            report_flags: 0,
        },
        &k1,
    );
    h.state
        .handle_udp_packet(&rep_old, c1.local_addr().unwrap())
        .await;
    assert_eq!(h.state.snapshot_players()[1].report.buttons, 0x1000);
    assert_eq!(h.state.snapshot_players()[1].dup_packets, 1);

    // P2 sends fresh input to slot 1 (index 0) and disconnects cleanly.
    let disc = encode_disconnect(
        &dualpad_pc::protocol::DisconnectPacket {
            session_id: s2,
            seq: 1,
            reason: DISC_REASON_USER_EXIT,
        },
        &k2,
    );
    h.state
        .handle_udp_packet(&disc, c2.local_addr().unwrap())
        .await;
    assert!(!h.vigem.is_plugged(0));
    assert!(h.vigem.is_plugged(1)); // P1 phone on slot 2 unaffected!

    // Dashboard manual disconnect revokes session s1 and sends DISCONNECT_NOTICE.
    h.state
        .disconnect_slot(2, NOTICE_MANUAL_DISCONNECT)
        .await
        .unwrap();
    let (dn_len, _) = c1.recv_from(&mut buf).await.unwrap();
    assert_eq!(buf[3], MSG_DISCONNECT_NOTICE);
    assert_eq!(buf[16], NOTICE_MANUAL_DISCONNECT);
    assert_eq!(dn_len, 36);
    assert!(!h.vigem.is_plugged(1));

    // Old ping after manual disconnect must NOT recreate session!
    let old_ping = encode_ping(
        &PingPacket {
            session_id: s1,
            ping_seq: 99,
        },
        &k1,
    );
    h.state
        .handle_udp_packet(&old_ping, c1.local_addr().unwrap())
        .await;
    assert!(!h.state.snapshot_players()[1].connected);

    h.state.shutdown().await;
}

#[tokio::test]
async fn pings_never_keep_stale_input_alive_and_watchdog_neutralizes() {
    let h = Harness::new(true).await;
    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (s1, k1, _slot1, _dk1) = h.pair_qr([4; 16], 1, STYLE_XBOX, &c1).await;

    let rep = encode_input_report(
        &InputReportPacket {
            session_id: s1,
            seq: 1,
            buttons: 0x2000,
            left_trigger: 255,
            right_trigger: 255,
            thumb_lx: 32767,
            thumb_ly: 0,
            thumb_rx: 0,
            thumb_ry: 0,
            report_flags: 0,
        },
        &k1,
    );
    h.state
        .handle_udp_packet(&rep, c1.local_addr().unwrap())
        .await;
    assert_eq!(h.vigem.last_report(0).unwrap().buttons, 0x2000);

    // Send a ping without fresh input after freshness timeout elapses.
    let future = Instant::now() + Duration::from_millis(450);
    h.state.tick_watchdog(future, false).await;

    assert!(h.state.snapshot_players()[0].input_stale);
    assert_eq!(
        h.state.snapshot_players()[0].report,
        GamepadReport::default()
    );
    assert_eq!(h.vigem.last_report(0).unwrap(), GamepadReport::default());
    // Session itself remains connected!
    assert!(h.state.snapshot_players()[0].connected);

    let ping = encode_ping(
        &PingPacket {
            session_id: s1,
            ping_seq: 5,
        },
        &k1,
    );
    h.state
        .handle_udp_packet(&ping, c1.local_addr().unwrap())
        .await;
    let mut buf = [0u8; 256];
    let (sn, _) = c1.recv_from(&mut buf).await.unwrap();
    assert_eq!(sn, 40);
    assert_eq!(buf[3], MSG_STATUS_EVENT);
    assert_eq!(buf[17], 0); // large motor stopped
    assert_eq!(buf[18], 0); // small motor stopped
    assert_eq!(buf[19], 0xFF); // style unchanged

    let (n, _) = c1.recv_from(&mut buf).await.unwrap();
    let pong = decode_pong(&buf[..n], &k1).unwrap();
    assert_eq!(pong.ping_seq, 5);
    assert_ne!(pong.flags & PONG_FLAG_INPUT_STALE, 0);

    // Style sync: rumble sends STYLE_UNCHANGED; phone style toggle updates PC.
    let style_pkt = encode_style_update(
        &StyleUpdatePacket {
            session_id: s1,
            ctrl_seq: 1,
            style: STYLE_PS,
        },
        &k1,
    );
    h.state
        .handle_udp_packet(&style_pkt, c1.local_addr().unwrap())
        .await;
    assert_eq!(h.state.style_of_slot(0), "ps");
    assert_eq!(h.vigem.slot_state(0), ControllerReadyState::Ready);

    h.state.shutdown().await;
}

#[tokio::test]
async fn manual_pairing_approval_and_forget_device() {
    let h = Harness::new(true).await;
    let c = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mc = h.state.create_manual_code();
    let auth_key = manual_auth_key(&mc.code);
    let c_nonce = [77; 16];
    let dev_id = [88; 16];

    let req = encode_pair_req(
        &PairReq {
            pair_mode: PAIR_MODE_MANUAL,
            pref_slot: 0,
            initial_style: STYLE_XBOX,
            flags: 0,
            invite_id: 0,
            device_id: dev_id,
            client_nonce: c_nonce,
            device_name: "OnePlus".into(),
        },
        &auth_key,
    );
    h.state
        .handle_udp_packet(&req, c.local_addr().unwrap())
        .await;

    let mut buf = [0u8; 256];
    let (n, _) = c.recv_from(&mut buf).await.unwrap();
    let pending_ack = decode_pair_ack(&buf[..n], &auth_key).unwrap();
    assert_eq!(pending_ack.status, PairStatus::PendingApproval);

    let pending = h.state.pending_approvals_view();
    assert_eq!(pending.len(), 1);
    h.state
        .approve_pending_manual(&pending[0].request_id, 1)
        .await
        .unwrap();

    let (n2, _) = c.recv_from(&mut buf).await.unwrap();
    let ok_ack = decode_pair_ack(&buf[..n2], &auth_key).unwrap();
    assert_eq!(ok_ack.status, PairStatus::Ok);
    assert_eq!(ok_ack.assigned_slot, 1);

    let dev_key = unwrap_key(
        b"dualpad-v1.1-wrap-dev:",
        &auth_key,
        &c_nonce,
        &ok_ack.server_nonce,
        &ok_ack.wrapped_device_key,
    );

    // Forget device revokes active session and rejects reconnect.
    h.state.forget_device(&hex::encode(dev_id)).await.unwrap();
    assert!(!h.state.snapshot_players()[0].connected);

    let reconn = encode_pair_req(
        &PairReq {
            pair_mode: PAIR_MODE_RECONNECT,
            pref_slot: 0,
            initial_style: STYLE_XBOX,
            flags: 0,
            invite_id: 0,
            device_id: dev_id,
            client_nonce: [99; 16],
            device_name: "OnePlus".into(),
        },
        &dev_key,
    );
    h.state
        .handle_udp_packet(&reconn, c.local_addr().unwrap())
        .await;
    assert!(!h.state.snapshot_players()[0].connected);
    h.state.shutdown().await;
}

#[tokio::test]
async fn shared_keyboard_mode_and_mode_switch_cleanup() {
    let h = Harness::new(true).await;
    h.state
        .update_player(
            1,
            PlayerSettingsPatch {
                output_mode: Some("keyboard".into()),
                style: None,
                deadzone: None,
                rumble_enabled: None,
                key_map: Some(KeyMap::player1_default()),
            },
        )
        .await
        .unwrap();
    let mut km2 = KeyMap::player2_default();
    km2.a = "Space".into();
    h.state
        .update_player(
            2,
            PlayerSettingsPatch {
                output_mode: Some("keyboard".into()),
                style: None,
                deadzone: None,
                rumble_enabled: None,
                key_map: Some(km2),
            },
        )
        .await
        .unwrap();

    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (s1, k1, _, _) = h.pair_qr([10; 16], 1, STYLE_PS, &c1).await;
    let (s2, k2, _, _) = h.pair_qr([11; 16], 2, STYLE_PS, &c2).await;

    let space = KeyBinding {
        vk: 0x20,
        scan_override: None,
        extended: false,
    };

    for (s, k, c) in [(s1, k1, &c1), (s2, k2, &c2)] {
        let p = encode_input_report(
            &InputReportPacket {
                session_id: s,
                seq: 1,
                buttons: 0x1000,
                left_trigger: 0,
                right_trigger: 0,
                thumb_lx: 0,
                thumb_ly: 0,
                thumb_rx: 0,
                thumb_ry: 0,
                report_flags: 0,
            },
            &k,
        );
        h.state.handle_udp_packet(&p, c.local_addr().unwrap()).await;
    }
    assert_eq!(h.state.keyboard_held_count(space), 2);

    // Switching P1 to Xbox releases P1's Space hold but P2 keeps Space held!
    h.state
        .update_player(
            1,
            PlayerSettingsPatch {
                output_mode: Some("xbox".into()),
                style: None,
                deadzone: None,
                rumble_enabled: None,
                key_map: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(h.state.keyboard_held_count(space), 1);

    h.state.shutdown().await;
    assert_eq!(h.state.keyboard_held_count(space), 0);
}

#[tokio::test]
async fn driver_failure_surfaces_error_without_silent_keyboard_switch() {
    let h = Harness::new(true).await;
    h.vigem.set_fail_plug(Some("ViGEm PnP timeout".into()));
    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let _ = h.pair_qr([12; 16], 1, STYLE_XBOX, &c1).await;

    let snap = &h.state.snapshot_players()[0];
    assert_eq!(snap.settings.output_mode, "xbox");
    assert!(snap
        .last_error
        .as_deref()
        .unwrap_or("")
        .contains("ViGEm PnP timeout"));
    h.state.shutdown().await;
}

#[tokio::test]
async fn admin_csrf_host_isolation_and_apk_server_gating() {
    let h = Harness::new(false).await;
    let admin_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_port = admin_listener.local_addr().unwrap().port();
    let apk_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let apk_port = apk_listener.local_addr().unwrap().port();

    let st = h.state.clone();
    let a_srv = tokio::spawn(async move {
        let _ = axum::serve(admin_listener, build_admin_router(st)).await;
    });
    let st2 = h.state.clone();
    let apk_srv = tokio::spawn(async move {
        let _ = axum::serve(apk_listener, build_apk_router(st2)).await;
    });

    // Helper raw HTTP sender
    async fn raw_http(port: u16, req: &str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        s.write_all(req.as_bytes()).await.unwrap();
        let mut out = String::new();
        let _ = tokio::time::timeout(Duration::from_secs(2), s.read_to_string(&mut out)).await;
        out
    }

    // 1. Admin rejects non-loopback Host header
    let resp_bad_host = raw_http(
        admin_port,
        "GET /api/info HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert!(resp_bad_host.starts_with("HTTP/1.1 403"));

    // 2. Admin rejects POST without X-DualPad-Token
    let resp_no_tok = raw_http(
        admin_port,
        &format!(
            "POST /api/swap HTTP/1.1\r\nHost: 127.0.0.1:{admin_port}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        ),
    )
    .await;
    assert!(resp_no_tok.starts_with("HTTP/1.1 403"));

    // 3. APK server exposes NO admin endpoints and blocks download while disabled
    let resp_apk_admin = raw_http(
        apk_port,
        &format!(
            "GET /api/info HTTP/1.1\r\nHost: 127.0.0.1:{apk_port}\r\nConnection: close\r\n\r\n"
        ),
    )
    .await;
    assert!(resp_apk_admin.starts_with("HTTP/1.1 404"));

    let resp_apk_off = raw_http(
        apk_port,
        &format!(
            "GET /download/DualPad.apk HTTP/1.1\r\nHost: 127.0.0.1:{apk_port}\r\nConnection: close\r\n\r\n"
        ),
    )
    .await;
    assert!(resp_apk_off.starts_with("HTTP/1.1 403"));

    // Enable APK share and confirm download succeeds
    h.state.set_apk_share_enabled(true).unwrap();
    let resp_apk_on = raw_http(
        apk_port,
        &format!(
            "GET /download/DualPad.apk HTTP/1.1\r\nHost: 127.0.0.1:{apk_port}\r\nConnection: close\r\n\r\n"
        ),
    )
    .await;
    assert!(resp_apk_on.starts_with("HTTP/1.1 200"));
    assert!(resp_apk_on.contains("dummyapkdata"));

    a_srv.abort();
    apk_srv.abort();
    h.state.shutdown().await;
}

#[tokio::test]
async fn benchmark_two_player_host_processing_and_loopback_rtt() {
    let h = Harness::new(true).await;
    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (s1, k1, _, _) = h.pair_qr([21; 16], 1, STYLE_XBOX, &c1).await;
    let (s2, k2, _, _) = h.pair_qr([22; 16], 2, STYLE_PS, &c2).await;

    let mut proc_us = Vec::with_capacity(600);
    for seq in 1u32..=300 {
        for (s, k, c) in [(s1, k1, &c1), (s2, k2, &c2)] {
            let pkt = encode_input_report(
                &InputReportPacket {
                    session_id: s,
                    seq,
                    buttons: if seq % 2 == 0 { 0x1000 } else { 0 },
                    left_trigger: 0,
                    right_trigger: (seq % 255) as u8,
                    thumb_lx: ((seq as i32 * 97) % 30000) as i16,
                    thumb_ly: -5000,
                    thumb_rx: 0,
                    thumb_ry: 0,
                    report_flags: 0,
                },
                &k,
            );
            let t0 = Instant::now();
            h.state
                .handle_udp_packet(&pkt, c.local_addr().unwrap())
                .await;
            proc_us.push(t0.elapsed().as_nanos() as f64 / 1000.0);
        }
    }
    proc_us.sort_by(|a, b| a.total_cmp(b));
    let median_proc = proc_us[proc_us.len() / 2];
    let p95_proc = proc_us[(proc_us.len() * 95) / 100];

    // Measure loopback ping/pong RTT
    let mut rtt_us = Vec::with_capacity(100);
    let mut buf = [0u8; 128];
    for ping_seq in 1u32..=100 {
        let ping = encode_ping(
            &PingPacket {
                session_id: s1,
                ping_seq,
            },
            &k1,
        );
        let t0 = Instant::now();
        h.state
            .handle_udp_packet(&ping, c1.local_addr().unwrap())
            .await;
        let (n, _) = c1.recv_from(&mut buf).await.unwrap();
        let pong = decode_pong(&buf[..n], &k1).unwrap();
        assert_eq!(pong.ping_seq, ping_seq);
        rtt_us.push(t0.elapsed().as_nanos() as f64 / 1000.0);
    }
    rtt_us.sort_by(|a, b| a.total_cmp(b));
    let median_rtt = rtt_us[rtt_us.len() / 2];
    let p95_rtt = rtt_us[(rtt_us.len() * 95) / 100];

    println!(
        "BENCHMARK loopback (600 reports, 100 pings): host_proc median={median_proc:.1}us p95={p95_proc:.1}us | rtt median={median_rtt:.1}us p95={p95_rtt:.1}us"
    );
    assert_eq!(h.vigem.report_count(0), 300);
    assert_eq!(h.vigem.report_count(1), 300);
    h.state.shutdown().await;
}

#[tokio::test]
async fn rumble_callback_from_os_thread_sends_status_event() {
    let h = Harness::new(true).await;
    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let (s1, k1, _slot1, _dk1) = h.pair_qr([30; 16], 1, STYLE_XBOX, &c1).await;

    let vigem = h.vigem.clone();
    std::thread::spawn(move || {
        vigem.inject_rumble(0, 200, 150);
    })
    .join()
    .unwrap();

    let mut buf = [0u8; 256];
    let (len, _) = tokio::time::timeout(Duration::from_secs(2), c1.recv_from(&mut buf))
        .await
        .expect("expected STATUS_EVENT rumble from OS thread")
        .unwrap();
    assert_eq!(len, 40);
    assert_eq!(buf[3], MSG_STATUS_EVENT);
    assert!(dualpad_pc::protocol::verify_tag(&k1, &buf[..len]));
    assert_eq!(u64::from_le_bytes(buf[4..12].try_into().unwrap()), s1);
    assert_eq!(buf[17], 200);
    assert_eq!(buf[18], 150);
    assert_eq!(buf[19], 0xFF); // style unchanged
    assert_eq!(h.state.style_of_slot(0), "xbox");

    h.state.shutdown().await;
}

#[tokio::test]
async fn duplicate_pair_req_is_idempotent_for_qr_and_reconnect_and_purged_on_forget() {
    let h = Harness::new(true).await;
    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let inv = h.state.create_qr_invite(1);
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
    let dev_id = [42; 16];
    let c_nonce = [43; 16];

    let qr_req = encode_pair_req(
        &PairReq {
            pair_mode: PAIR_MODE_QR,
            pref_slot: 1,
            initial_style: STYLE_XBOX,
            flags: 0,
            invite_id: inv_id,
            device_id: dev_id,
            client_nonce: c_nonce,
            device_name: "PhoneA".into(),
        },
        &secret,
    );

    // Send original QR PAIR_REQ and duplicate retry (simulating UDP loss of first ACK).
    h.state
        .handle_udp_packet(&qr_req, c1.local_addr().unwrap())
        .await;
    let mut buf = [0u8; 256];
    let (n1, _) = c1.recv_from(&mut buf).await.unwrap();
    let ack1 = decode_pair_ack(&buf[..n1], &secret).unwrap();
    assert_eq!(ack1.status, PairStatus::Ok);

    h.state
        .handle_udp_packet(&qr_req, c1.local_addr().unwrap())
        .await;
    let (n2, _) = c1.recv_from(&mut buf).await.unwrap();
    let ack2 = decode_pair_ack(&buf[..n2], &secret).unwrap();
    assert_eq!(ack2.status, PairStatus::Ok);
    assert_eq!(ack2.session_id, ack1.session_id);

    // Same QR invite with a DIFFERENT client nonce or device must still be rejected.
    let qr_other = encode_pair_req(
        &PairReq {
            pair_mode: PAIR_MODE_QR,
            pref_slot: 1,
            initial_style: STYLE_PS,
            flags: 0,
            invite_id: inv_id,
            device_id: [99; 16],
            client_nonce: [98; 16],
            device_name: "Intruder".into(),
        },
        &secret,
    );
    h.state
        .handle_udp_packet(&qr_other, c1.local_addr().unwrap())
        .await;
    let (n3, _) = c1.recv_from(&mut buf).await.unwrap();
    assert_eq!(n3, dualpad_pc::protocol::PAIR_ACK_LEN);
    assert_eq!(buf[3], dualpad_pc::protocol::MSG_PAIR_ACK);
    assert_eq!(buf[4], PairStatus::ErrInvalidInvite as u8);
    assert_eq!(&buf[96..104], &[98u8; 8]);

    let dev_key = unwrap_key(
        b"dualpad-v1.1-wrap-dev:",
        &secret,
        &c_nonce,
        &ack1.server_nonce,
        &ack1.wrapped_device_key,
    );

    // Duplicate RECONNECT PAIR_REQ is also idempotent and keeps the same session_id.
    let reconn_req = encode_pair_req(
        &PairReq {
            pair_mode: PAIR_MODE_RECONNECT,
            pref_slot: 0,
            initial_style: STYLE_XBOX,
            flags: 0,
            invite_id: 0,
            device_id: dev_id,
            client_nonce: [55; 16],
            device_name: "PhoneA".into(),
        },
        &dev_key,
    );
    h.state
        .handle_udp_packet(&reconn_req, c1.local_addr().unwrap())
        .await;
    let (rn1, _) = c1.recv_from(&mut buf).await.unwrap();
    let rack1 = decode_pair_ack(&buf[..rn1], &dev_key).unwrap();
    assert_eq!(rack1.status, PairStatus::Ok);

    h.state
        .handle_udp_packet(&reconn_req, c1.local_addr().unwrap())
        .await;
    let (rn2, _) = c1.recv_from(&mut buf).await.unwrap();
    let rack2 = decode_pair_ack(&buf[..rn2], &dev_key).unwrap();
    assert_eq!(rack2.status, PairStatus::Ok);
    assert_eq!(rack2.session_id, rack1.session_id);

    // Forgetting device purges cached ACKs so replaying the old QR/reconnect request fails.
    h.state.forget_device(&hex::encode(dev_id)).await.unwrap();
    let _ = c1.recv_from(&mut buf).await.unwrap(); // drain forget notice 1
    let _ = c1.recv_from(&mut buf).await.unwrap(); // drain forget notice 2

    h.state
        .handle_udp_packet(&reconn_req, c1.local_addr().unwrap())
        .await;
    let (rn3, _) = c1.recv_from(&mut buf).await.unwrap();
    assert_eq!(buf[3], dualpad_pc::protocol::MSG_PAIR_ACK);
    assert_eq!(buf[4], PairStatus::ErrUnauthorized as u8);
    let _ = rn3;
    assert!(!h.state.snapshot_players()[0].connected);

    h.state.shutdown().await;
}

struct DelayedSlotBackend {
    gate: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    log: Arc<Mutex<[Vec<GamepadReport>; 2]>>,
}

impl dualpad_pc::vigem::SlotBackend for DelayedSlotBackend {
    type Ctx = ();

    fn create_slot_ctx(&self, _slot: usize) -> Result<Self::Ctx, String> {
        Ok(())
    }

    fn plug_in(&self, _slot: usize, _ctx: &mut Self::Ctx) -> Result<(), String> {
        Ok(())
    }

    fn unplug(&self, _slot: usize, _ctx: &mut Self::Ctx) -> Result<(), String> {
        Ok(())
    }

    fn submit_report(
        &self,
        slot: usize,
        _ctx: &mut Self::Ctx,
        report: GamepadReport,
    ) -> Result<(), String> {
        let (lock, cvar) = &*self.gate;
        let mut open = lock.lock().unwrap();
        while !*open {
            open = cvar.wait(open).unwrap();
        }
        self.log.lock().unwrap()[slot].push(report);
        Ok(())
    }
}

#[tokio::test]
async fn delayed_vigem_swap_and_disconnect_never_leak_stale_reports() {
    let gate = Arc::new((std::sync::Mutex::new(true), std::sync::Condvar::new()));
    let log = Arc::new(Mutex::new([Vec::new(), Vec::new()]));
    let backend = Arc::new(DelayedSlotBackend {
        gate: gate.clone(),
        log: log.clone(),
    });
    let vigem = Arc::new(dualpad_pc::vigem::QueuedVigemManager::new(backend));

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("dualpad-qint-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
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
        Box::new(RecordingKb {
            events: Arc::new(Mutex::new(Vec::new())),
        }),
        sock,
    );

    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();

    // Pair P1 & P2 via QR
    let pair = |pref_slot: u8, id: u8, sock: UdpSocket| {
        let st = state.clone();
        async move {
            let inv = st.create_qr_invite(pref_slot);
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
            let c_nonce = [id.wrapping_add(10); 16];
            let req = encode_pair_req(
                &PairReq {
                    pair_mode: PAIR_MODE_QR,
                    pref_slot,
                    initial_style: STYLE_XBOX,
                    flags: 0,
                    invite_id: inv_id,
                    device_id: [id; 16],
                    client_nonce: c_nonce,
                    device_name: format!("P{id}"),
                },
                &secret,
            );
            st.handle_udp_packet(&req, sock.local_addr().unwrap()).await;
            let mut buf = [0u8; 256];
            let (n, _) = sock.recv_from(&mut buf).await.unwrap();
            let ack = decode_pair_ack(&buf[..n], &secret).unwrap();
            let s_key = unwrap_key(
                b"dualpad-v1.1-wrap-sess:",
                &secret,
                &c_nonce,
                &ack.server_nonce,
                &ack.wrapped_session_key,
            );
            (ack.session_id, s_key, sock)
        }
    };

    let (s1, k1, c1) = pair(1, 1, c1).await;
    let (s2, k2, c2) = pair(2, 2, c2).await;
    assert!(vigem.wait_idle(0, Duration::from_secs(2)));
    assert!(vigem.wait_idle(1, Duration::from_secs(2)));

    // Close gate so queued reports pile up while swapping & disconnecting.
    *gate.0.lock().unwrap() = false;
    let p1_hold = encode_input_report(
        &InputReportPacket {
            session_id: s1,
            seq: 1,
            buttons: 0x1000,
            left_trigger: 0,
            right_trigger: 0,
            thumb_lx: 0,
            thumb_ly: 0,
            thumb_rx: 0,
            thumb_ry: 0,
            report_flags: 0,
        },
        &k1,
    );
    state
        .handle_udp_packet(&p1_hold, c1.local_addr().unwrap())
        .await;
    let p2_hold = encode_input_report(
        &InputReportPacket {
            session_id: s2,
            seq: 1,
            buttons: 0x2000,
            left_trigger: 0,
            right_trigger: 0,
            thumb_lx: 0,
            thumb_ly: 0,
            thumb_rx: 0,
            thumb_ry: 0,
            report_flags: 0,
        },
        &k2,
    );
    state
        .handle_udp_packet(&p2_hold, c2.local_addr().unwrap())
        .await;

    // Swap preempts pending reports on both slots and neutralizes both.
    state.swap_players().await.unwrap();
    // Now P2's session sends fresh input to slot 0 (index 0) and P1's session is disconnected from slot 2.
    let p2_new = encode_input_report(
        &InputReportPacket {
            session_id: s2,
            seq: 2,
            buttons: 0x4000,
            left_trigger: 0,
            right_trigger: 0,
            thumb_lx: 0,
            thumb_ly: 0,
            thumb_rx: 0,
            thumb_ry: 0,
            report_flags: 0,
        },
        &k2,
    );
    state
        .handle_udp_packet(&p2_new, c2.local_addr().unwrap())
        .await;
    state
        .disconnect_slot(2, NOTICE_MANUAL_DISCONNECT)
        .await
        .unwrap();

    // Open gate and let workers drain.
    {
        let (lock, cvar) = &*gate;
        *lock.lock().unwrap() = true;
        cvar.notify_all();
    }
    assert!(vigem.wait_idle(0, Duration::from_secs(2)));
    assert!(vigem.wait_idle(1, Duration::from_secs(2)));

    let slot0_btns: Vec<u16> = log.lock().unwrap()[0].iter().map(|r| r.buttons).collect();
    assert!(slot0_btns.contains(&0x0000));
    assert_eq!(*slot0_btns.last().unwrap(), 0x4000);
    assert!(!vigem.is_plugged(1));
    assert_eq!(
        log.lock().unwrap()[1].last(),
        Some(&GamepadReport::default())
    );

    state.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}
