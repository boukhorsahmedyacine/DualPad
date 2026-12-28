use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use dualpad_pc::keyboard::{KeyBinding, KeyEvent, KeyMap, KeyboardBackend};
use dualpad_pc::protocol::{
    decode_pair_ack, encode_disconnect, encode_input_report, encode_pair_req, encode_ping,
    InputReportPacket, PairReq, PairStatus, PingPacket, DISC_REASON_USER_EXIT, MSG_STATUS_EVENT,
    NOTICE_MANUAL_DISCONNECT, PAIR_FLAG_USER_INITIATED, PAIR_MODE_QR, PAIR_MODE_RECONNECT,
    STYLE_PS, STYLE_XBOX,
};
use dualpad_pc::session::{AppState, PlayerSettingsPatch};
use dualpad_pc::vigem::{ControllerReadyState, GamepadOutput, GamepadReport, MockVigemManager};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::UdpSocket;

struct RecordingKb {
    events: Arc<Mutex<Vec<KeyEvent>>>,
}

impl KeyboardBackend for RecordingKb {
    fn send_events(&self, events: &[KeyEvent]) -> Result<usize, String> {
        self.events.lock().unwrap().extend_from_slice(events);
        Ok(events.len())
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

async fn make_harness(
    tag: &str,
    vigem_ok: bool,
) -> (
    Arc<AppState>,
    Arc<MockVigemManager>,
    Arc<Mutex<Vec<KeyEvent>>>,
    std::path::PathBuf,
) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("dualpad-stress-{tag}-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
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
        None,
        vigem.clone(),
        Box::new(RecordingKb {
            events: kb_events.clone(),
        }),
        sock,
    );
    (state, vigem, kb_events, dir)
}

async fn pair_qr(
    state: &AppState,
    dev_id: [u8; 16],
    pref_slot: u8,
    style: u8,
    sock: &UdpSocket,
    nonce_seed: u8,
    now: Instant,
) -> (u64, [u8; 32], u8, [u8; 32]) {
    let inv = state.create_qr_invite(pref_slot);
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
    let c_nonce = [nonce_seed; 16];
    let req = encode_pair_req(
        &PairReq {
            pair_mode: PAIR_MODE_QR,
            pref_slot,
            initial_style: style,
            flags: 0,
            invite_id: inv_id,
            device_id: dev_id,
            client_nonce: c_nonce,
            device_name: format!("Stress{}", dev_id[0]),
        },
        &secret,
    );
    state
        .handle_udp_packet_at(&req, sock.local_addr().unwrap(), now)
        .await;
    let mut buf = [0u8; 256];
    let (len, _) = tokio::time::timeout(Duration::from_secs(2), sock.recv_from(&mut buf))
        .await
        .expect("expected PAIR_ACK")
        .unwrap();
    let ack = decode_pair_ack(&buf[..len], &secret).unwrap();
    assert_eq!(ack.status, PairStatus::Ok);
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
    (ack.session_id, s_key, ack.assigned_slot, d_key)
}

async fn drain(sock: &UdpSocket) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0u8; 256];
    while let Ok(Ok((len, _))) =
        tokio::time::timeout(Duration::from_millis(20), sock.recv_from(&mut buf)).await
    {
        out.push(buf[..len].to_vec());
    }
    out
}

#[tokio::test]
async fn mock_vigem_driver_failure_and_recovery_lifecycle() {
    // 1. Unavailable driver at startup defaults to keyboard mode and rejects Xbox mode.
    let (unavail_state, _, _, unavail_dir) = make_harness("unavail", false).await;
    assert_eq!(
        unavail_state.snapshot_players()[0].settings.output_mode,
        "keyboard"
    );
    assert!(unavail_state
        .apply_player_patch(
            1,
            PlayerSettingsPatch {
                output_mode: Some("xbox".into()),
                style: None,
                deadzone: None,
                rumble_enabled: None,
                key_map: None,
            },
        )
        .is_err());
    unavail_state.shutdown().await;
    let _ = std::fs::remove_dir_all(unavail_dir);

    // 2. Runtime plug-in failure keeps output_mode="xbox" and surfaces error.
    let (state, vigem, _, dir) = make_harness("recover", true).await;
    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let t0 = Instant::now();
    vigem.set_fail_plug(Some("PnP bus busy".into()));
    let (s1, k1, _, _) = pair_qr(&state, [1; 16], 1, STYLE_XBOX, &c1, 10, t0).await;
    assert_eq!(state.snapshot_players()[0].settings.output_mode, "xbox");
    assert_eq!(
        vigem.slot_state(0),
        ControllerReadyState::Error("PnP bus busy".into())
    );
    assert!(state.snapshot_players()[0]
        .last_error
        .as_deref()
        .unwrap_or("")
        .contains("PnP bus busy"));

    // 3. Clear plug failure -> next report re-plugs and succeeds.
    vigem.set_fail_plug(None);
    let rep1 = encode_input_report(
        &InputReportPacket {
            session_id: s1,
            seq: 1,
            buttons: 0x1000,
            left_trigger: 0,
            right_trigger: 200,
            thumb_lx: 15000,
            thumb_ly: 0,
            thumb_rx: 0,
            thumb_ry: 0,
            report_flags: 0,
        },
        &k1,
    );
    state
        .handle_udp_packet_at(&rep1, c1.local_addr().unwrap(), t0)
        .await;
    assert!(vigem.is_plugged(0));
    assert_eq!(vigem.slot_state(0), ControllerReadyState::Ready);

    // 4. Mid-gameplay submit_report failure while vibrating clears rumble & sends (0, 0).
    state.handle_rumble_event_at(0, 210, 140, t0).await;
    let _ = drain(&c1).await;
    vigem.set_fail_report(Some("IOCTL submit error".into()));
    let rep2 = encode_input_report(
        &InputReportPacket {
            session_id: s1,
            seq: 2,
            buttons: 0x2000,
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
        .handle_udp_packet_at(
            &rep2,
            c1.local_addr().unwrap(),
            t0 + Duration::from_millis(50),
        )
        .await;
    let pkts = drain(&c1).await;
    assert!(pkts
        .iter()
        .any(|p| p[3] == MSG_STATUS_EVENT && p[17] == 0 && p[18] == 0));
    assert!(!state.snapshot_players()[0].rumble_active);
    assert!(state.snapshot_players()[0]
        .last_error
        .as_deref()
        .unwrap_or("")
        .contains("IOCTL submit error"));

    // 5. Clear report failure -> controller recovers to Ready and resumes delivering reports.
    vigem.set_fail_report(None);
    let rep3 = encode_input_report(
        &InputReportPacket {
            session_id: s1,
            seq: 3,
            buttons: 0x4000,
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
        .handle_udp_packet_at(
            &rep3,
            c1.local_addr().unwrap(),
            t0 + Duration::from_millis(100),
        )
        .await;
    assert_eq!(vigem.last_report(0).unwrap().buttons, 0x4000);
    state.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn rapid_connect_disconnect_and_swap_stress_leaves_no_ghost_devices() {
    let (state, vigem, _, dir) = make_harness("rapid", true).await;
    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c3 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let dev1 = [0xA1; 16];
    let dev2 = [0xB2; 16];
    let t0 = Instant::now();

    let (mut s1, mut k1, _, dk1) = pair_qr(&state, dev1, 1, STYLE_XBOX, &c1, 1, t0).await;
    let (mut s2, mut k2, _, dk2) = pair_qr(&state, dev2, 2, STYLE_PS, &c2, 2, t0).await;

    // 50 rapid connect/disconnect/reconnect + swap cycles with active inputs, rumble & intruder probes.
    let mut seq1 = 1u32;
    let mut seq2 = 1u32;
    for cycle in 0u32..50 {
        let now = t0 + Duration::from_secs(cycle as u64 * 10);
        for (s, k, sq, c) in [(s1, k1, &mut seq1, &c1), (s2, k2, &mut seq2, &c2)] {
            let pkt = encode_input_report(
                &InputReportPacket {
                    session_id: s,
                    seq: *sq,
                    buttons: 0x1000,
                    left_trigger: 100,
                    right_trigger: 200,
                    thumb_lx: 12000,
                    thumb_ly: -6000,
                    thumb_rx: 0,
                    thumb_ry: 0,
                    report_flags: 0,
                },
                &k,
            );
            *sq += 1;
            state
                .handle_udp_packet_at(&pkt, c.local_addr().unwrap(), now)
                .await;
        }
        if cycle % 3 == 0 {
            state.handle_rumble_event_at(0, 180, 90, now).await;
        }
        // Attempt intruder QR while both slots occupied.
        if cycle % 5 == 0 {
            let inv3 = state.create_qr_invite(1);
            let k_b64 = inv3
                .qr_uri
                .split("&k=")
                .nth(1)
                .unwrap()
                .split('&')
                .next()
                .unwrap();
            let sec3: [u8; 32] = URL_SAFE_NO_PAD.decode(k_b64).unwrap().try_into().unwrap();
            let inv3_id = u64::from_str_radix(&inv3.invite_id, 16).unwrap();
            let bad = encode_pair_req(
                &PairReq {
                    pair_mode: PAIR_MODE_QR,
                    pref_slot: 1,
                    initial_style: STYLE_PS,
                    flags: 0,
                    invite_id: inv3_id,
                    device_id: [0xEE; 16],
                    client_nonce: [cycle as u8; 16],
                    device_name: "Intruder".into(),
                },
                &sec3,
            );
            state
                .handle_udp_packet_at(&bad, c3.local_addr().unwrap(), now)
                .await;
        }

        // Swap players every cycle.
        state.swap_players().await.unwrap();

        // Disconnect & reconnect alternating devices using user-initiated reconnect (bypassing rate limit via fresh slot/disconnect).
        let target_slot = if cycle % 2 == 0 { 1 } else { 2 };
        let use_user_disc = cycle % 4 < 2;
        if use_user_disc {
            let (s_disc, k_disc, c_disc) = if target_slot == 1 {
                if state.snapshot_players()[0].device_id == hex::encode(dev1) {
                    (s1, k1, &c1)
                } else {
                    (s2, k2, &c2)
                }
            } else if state.snapshot_players()[1].device_id == hex::encode(dev1) {
                (s1, k1, &c1)
            } else {
                (s2, k2, &c2)
            };
            let bye = encode_disconnect(
                &dualpad_pc::protocol::DisconnectPacket {
                    session_id: s_disc,
                    seq: cycle + 10,
                    reason: DISC_REASON_USER_EXIT,
                },
                &k_disc,
            );
            state
                .handle_udp_packet_at(&bye, c_disc.local_addr().unwrap(), now)
                .await;
        } else {
            state
                .disconnect_slot(target_slot, NOTICE_MANUAL_DISCONNECT)
                .await
                .unwrap();
        }

        // Reconnect whichever device is offline using time past rate-limit window so all 50 cycles execute.
        let rec_now = t0 + Duration::from_secs(cycle as u64 * 10 + 1);
        for (dev, dk, c, s_ref, k_ref, sq_ref, seed_base) in [
            (dev1, dk1, &c1, &mut s1, &mut k1, &mut seq1, 100u8),
            (dev2, dk2, &c2, &mut s2, &mut k2, &mut seq2, 200u8),
        ] {
            let hex_id = hex::encode(dev);
            let snaps = state.snapshot_players();
            let online = snaps.iter().any(|p| p.connected && p.device_id == hex_id);
            if !online {
                let c_nonce = [seed_base.wrapping_add(cycle as u8); 16];
                let req = encode_pair_req(
                    &PairReq {
                        pair_mode: PAIR_MODE_RECONNECT,
                        pref_slot: 0,
                        initial_style: STYLE_XBOX,
                        flags: PAIR_FLAG_USER_INITIATED,
                        invite_id: 0,
                        device_id: dev,
                        client_nonce: c_nonce,
                        device_name: "Stress".into(),
                    },
                    &dk,
                );
                state
                    .handle_udp_packet_at(&req, c.local_addr().unwrap(), rec_now)
                    .await;
                let mut buf = [0u8; 256];
                let mut got_ok = false;
                while let Ok(Ok((len, _))) =
                    tokio::time::timeout(Duration::from_millis(50), c.recv_from(&mut buf)).await
                {
                    if buf[3] == dualpad_pc::protocol::MSG_PAIR_ACK {
                        if let Ok(ack) = decode_pair_ack(&buf[..len], &dk) {
                            if ack.status == PairStatus::Ok {
                                *s_ref = ack.session_id;
                                *k_ref = unwrap_key(
                                    b"dualpad-v1.1-wrap-sess:",
                                    &dk,
                                    &c_nonce,
                                    &ack.server_nonce,
                                    &ack.wrapped_session_key,
                                );
                                *sq_ref = 1;
                                got_ok = true;
                                break;
                            }
                        }
                    }
                }
                assert!(got_ok, "reconnect failed on cycle {cycle}");
            }
        }
    }

    // Drain any queued packets and tear down cleanly -> zero ghost devices or stuck keys.
    state
        .disconnect_slot(1, NOTICE_MANUAL_DISCONNECT)
        .await
        .unwrap();
    state
        .disconnect_slot(2, NOTICE_MANUAL_DISCONNECT)
        .await
        .unwrap();
    assert!(!vigem.is_plugged(0));
    assert!(!vigem.is_plugged(1));
    assert!(!state.snapshot_players()[0].connected);
    assert!(!state.snapshot_players()[1].connected);
    state.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn comprehensive_v1_1_regression_suite() {
    let (state, vigem, _, dir) = make_harness("regress", true).await;
    let c1 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c2 = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let t0 = Instant::now();

    // 1. Legacy v1.0 packet rejected without panic.
    let legacy = [b'D', b'P', 0x01, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    state
        .handle_udp_packet_at(&legacy, c1.local_addr().unwrap(), t0)
        .await;
    assert!(state.has_legacy_warning());

    // 2. Shared keyboard mode preserves held Space when P1 releases.
    state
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
    state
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
    let (s1, k1, _, dk1) = pair_qr(&state, [0x11; 16], 1, STYLE_PS, &c1, 11, t0).await;
    let (s2, k2, _, _) = pair_qr(&state, [0x22; 16], 2, STYLE_PS, &c2, 22, t0).await;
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
        state
            .handle_udp_packet_at(&p, c.local_addr().unwrap(), t0)
            .await;
    }
    assert_eq!(state.keyboard_held_count(space), 2);

    // 3. Stale input recovery releases P1's Space while P2 stays held; P1 ping does not keep stale active.
    let p2_fresh = encode_input_report(
        &InputReportPacket {
            session_id: s2,
            seq: 2,
            buttons: 0x1000,
            left_trigger: 0,
            right_trigger: 0,
            thumb_lx: 0,
            thumb_ly: 0,
            thumb_rx: 0,
            thumb_ry: 0,
            report_flags: 1,
        },
        &k2,
    );
    state
        .handle_udp_packet_at(
            &p2_fresh,
            c2.local_addr().unwrap(),
            t0 + Duration::from_millis(350),
        )
        .await;
    state
        .tick_watchdog(t0 + Duration::from_millis(400), false)
        .await;
    assert!(state.snapshot_players()[0].input_stale);
    assert_eq!(state.keyboard_held_count(space), 1);

    let p1_ping = encode_ping(
        &PingPacket {
            session_id: s1,
            ping_seq: 1,
        },
        &k1,
    );
    state
        .handle_udp_packet_at(
            &p1_ping,
            c1.local_addr().unwrap(),
            t0 + Duration::from_millis(500),
        )
        .await;
    assert!(state.snapshot_players()[0].input_stale);

    // 4. Manual disconnect persists against flags=0 reconnect.
    state
        .disconnect_slot(1, NOTICE_MANUAL_DISCONNECT)
        .await
        .unwrap();
    let _ = drain(&c1).await;
    let rec_req = encode_pair_req(
        &PairReq {
            pair_mode: PAIR_MODE_RECONNECT,
            pref_slot: 0,
            initial_style: STYLE_PS,
            flags: 0,
            invite_id: 0,
            device_id: [0x11; 16],
            client_nonce: [0x33; 16],
            device_name: "Stress".into(),
        },
        &dk1,
    );
    state
        .handle_udp_packet_at(
            &rec_req,
            c1.local_addr().unwrap(),
            t0 + Duration::from_secs(1),
        )
        .await;
    let mut buf = [0u8; 256];
    let (n, _) = c1.recv_from(&mut buf).await.unwrap();
    let ack = decode_pair_ack(&buf[..n], &dk1).unwrap();
    assert_eq!(ack.status, PairStatus::ErrManualDisconnect);

    assert!(!vigem.is_plugged(0));
    state.shutdown().await;
    assert_eq!(state.keyboard_held_count(space), 0);
    assert_eq!(GamepadReport::default().buttons, 0);
    let _ = std::fs::remove_dir_all(dir);
}
