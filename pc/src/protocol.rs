use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

pub const MAGIC: [u8; 2] = *b"DP";
pub const PROTOCOL_VERSION: u8 = 0x11;
pub const QR_URI_VERSION: u8 = 2;
pub const TAG_LEN: usize = 16;

pub const MSG_PAIR_REQ: u8 = 0x01;
pub const MSG_INPUT_REPORT: u8 = 0x02;
pub const MSG_PING: u8 = 0x03;
pub const MSG_DISCONNECT: u8 = 0x04;
pub const MSG_STYLE_UPDATE: u8 = 0x05;

pub const MSG_PAIR_ACK: u8 = 0x81;
pub const MSG_STATUS_EVENT: u8 = 0x82;
pub const MSG_PONG: u8 = 0x83;
pub const MSG_DISCONNECT_NOTICE: u8 = 0x84;

pub const PAIR_REQ_LEN: usize = 80;
pub const PAIR_ACK_LEN: usize = 120;
pub const INPUT_REPORT_LEN: usize = 48;
pub const PING_LEN: usize = 36;
pub const PONG_LEN: usize = 36;
pub const DISCONNECT_LEN: usize = 36;
pub const DISCONNECT_NOTICE_LEN: usize = 36;
pub const STYLE_UPDATE_LEN: usize = 36;
pub const STATUS_EVENT_LEN: usize = 40;

pub const PAIR_MODE_QR: u8 = 0;
pub const PAIR_MODE_MANUAL: u8 = 1;
pub const PAIR_MODE_RECONNECT: u8 = 2;

pub const PAIR_FLAG_USER_INITIATED: u8 = 0x01;

pub const STYLE_PS: u8 = 0;
pub const STYLE_XBOX: u8 = 1;
pub const STYLE_UNCHANGED: u8 = 0xFF;

pub const REPORT_FLAG_PERIODIC: u8 = 0x01;
pub const REPORT_FLAG_NEUTRAL: u8 = 0x02;

pub const PONG_FLAG_INPUT_STALE: u8 = 0x01;
pub const PONG_FLAG_XBOX_READY: u8 = 0x02;

pub const STATUS_FLAG_RUMBLE_VALID: u8 = 0x01;
pub const STATUS_FLAG_SLOT_CHANGED: u8 = 0x02;
pub const STATUS_FLAG_STYLE_CHANGED: u8 = 0x04;

pub const DISC_REASON_USER_EXIT: u8 = 0;
pub const DISC_REASON_APP_PAUSE: u8 = 1;

pub const NOTICE_MANUAL_DISCONNECT: u8 = 0;
pub const NOTICE_DEVICE_FORGOTTEN: u8 = 1;
pub const NOTICE_SESSION_EXPIRED: u8 = 2;
pub const NOTICE_SERVER_SHUTDOWN: u8 = 3;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairStatus {
    Ok = 0,
    PendingApproval = 1,
    ErrInvalidInvite = 2,
    ErrSlotOccupied = 3,
    ErrSlotsFull = 4,
    ErrUnauthorized = 5,
    ErrRateLimited = 6,
    ErrVersionMismatch = 7,
    ErrManualDisconnect = 8,
}

impl PairStatus {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Ok),
            1 => Some(Self::PendingApproval),
            2 => Some(Self::ErrInvalidInvite),
            3 => Some(Self::ErrSlotOccupied),
            4 => Some(Self::ErrSlotsFull),
            5 => Some(Self::ErrUnauthorized),
            6 => Some(Self::ErrRateLimited),
            7 => Some(Self::ErrVersionMismatch),
            8 => Some(Self::ErrManualDisconnect),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    TooShort,
    BadMagic,
    LegacyVersion(u8),
    UnknownMessageType(u8),
    InvalidLength { expected: usize, actual: usize },
    InvalidField(&'static str),
    InvalidMac,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairReq {
    pub pair_mode: u8,
    pub pref_slot: u8,
    pub initial_style: u8,
    pub flags: u8,
    pub invite_id: u64,
    pub device_id: [u8; 16],
    pub client_nonce: [u8; 16],
    pub device_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairAck {
    pub status: PairStatus,
    pub assigned_slot: u8,
    pub effective_style: u8,
    pub flags: u8,
    pub session_id: u64,
    pub server_nonce: [u8; 16],
    pub wrapped_session_key: [u8; 32],
    pub wrapped_device_key: [u8; 32],
    pub echo_nonce: [u8; 8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputReportPacket {
    pub session_id: u64,
    pub seq: u32,
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub thumb_lx: i16,
    pub thumb_ly: i16,
    pub thumb_rx: i16,
    pub thumb_ry: i16,
    pub report_flags: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PingPacket {
    pub session_id: u64,
    pub ping_seq: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PongPacket {
    pub session_id: u64,
    pub ping_seq: u32,
    pub assigned_slot: u8,
    pub flags: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisconnectPacket {
    pub session_id: u64,
    pub seq: u32,
    pub reason: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisconnectNoticePacket {
    pub session_id: u64,
    pub server_seq: u32,
    pub reason: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StyleUpdatePacket {
    pub session_id: u64,
    pub ctrl_seq: u32,
    pub style: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusEventPacket {
    pub session_id: u64,
    pub server_seq: u32,
    pub assigned_slot: u8,
    pub large_motor: u8,
    pub small_motor: u8,
    pub style_update: u8,
    pub event_flags: u8,
}

pub fn compute_tag(key: &[u8; 32], body: &[u8]) -> [u8; TAG_LEN] {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts 32-byte key");
    mac.update(body);
    let result = mac.finalize().into_bytes();
    let mut out = [0u8; TAG_LEN];
    out.copy_from_slice(&result[..TAG_LEN]);
    out
}

pub fn verify_tag(key: &[u8; 32], packet: &[u8]) -> bool {
    if packet.len() < TAG_LEN {
        return false;
    }
    let split = packet.len() - TAG_LEN;
    let expected = compute_tag(key, &packet[..split]);
    bool::from(expected.ct_eq(&packet[split..]))
}

pub fn manual_auth_key(code: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"dualpad-v1.1-manual-pair:");
    hasher.update(code.as_bytes());
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn wrap_with_domain(
    domain: &[u8],
    auth_key: &[u8; 32],
    client_nonce: &[u8; 16],
    server_nonce: &[u8; 16],
    raw_key: &[u8; 32],
) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(domain);
    hasher.update(auth_key);
    hasher.update(client_nonce);
    hasher.update(server_nonce);
    let mask = hasher.finalize();
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = raw_key[i] ^ mask[i];
    }
    out
}

pub fn wrap_session_key(
    auth_key: &[u8; 32],
    client_nonce: &[u8; 16],
    server_nonce: &[u8; 16],
    session_key: &[u8; 32],
) -> [u8; 32] {
    wrap_with_domain(
        b"dualpad-v1.1-wrap-sess:",
        auth_key,
        client_nonce,
        server_nonce,
        session_key,
    )
}

pub fn wrap_device_key(
    auth_key: &[u8; 32],
    client_nonce: &[u8; 16],
    server_nonce: &[u8; 16],
    device_key: &[u8; 32],
) -> [u8; 32] {
    wrap_with_domain(
        b"dualpad-v1.1-wrap-dev:",
        auth_key,
        client_nonce,
        server_nonce,
        device_key,
    )
}

pub fn format_qr_uri(
    host: &str,
    udp_port: u16,
    invite_id: u64,
    invite_secret: &[u8; 32],
    pref_slot: u8,
) -> String {
    let key_b64 = URL_SAFE_NO_PAD.encode(invite_secret);
    format!(
        "dualpad://{}:{}?v={}&id={:016x}&k={}&slot={}",
        host,
        udp_port,
        QR_URI_VERSION,
        invite_id,
        key_b64,
        pref_slot.min(crate::MAX_PLAYERS as u8)
    )
}

/// Inspect the 4-byte header without authenticating.
/// Returns `Ok(msg_type)` for protocol v1.1 headers or `Err(LegacyVersion)` for old packets.
pub fn parse_header(buf: &[u8]) -> Result<u8, ProtocolError> {
    if buf.len() < 4 {
        return Err(ProtocolError::TooShort);
    }
    if buf[0] != MAGIC[0] || buf[1] != MAGIC[1] {
        return Err(ProtocolError::BadMagic);
    }
    if buf[2] != PROTOCOL_VERSION {
        return Err(ProtocolError::LegacyVersion(buf[2]));
    }
    Ok(buf[3])
}

/// Extract unverified routing fields from a `PAIR_REQ` so the server can select `auth_key`
/// before verifying the HMAC tag.
pub fn parse_pair_req_unverified(buf: &[u8]) -> Result<PairReq, ProtocolError> {
    let msg = parse_header(buf)?;
    if msg != MSG_PAIR_REQ {
        return Err(ProtocolError::UnknownMessageType(msg));
    }
    if buf.len() != PAIR_REQ_LEN {
        return Err(ProtocolError::InvalidLength {
            expected: PAIR_REQ_LEN,
            actual: buf.len(),
        });
    }
    let pair_mode = buf[4];
    if pair_mode > PAIR_MODE_RECONNECT {
        return Err(ProtocolError::InvalidField("pair_mode"));
    }
    let pref_slot = buf[5];
    if pref_slot > crate::MAX_PLAYERS as u8 {
        return Err(ProtocolError::InvalidField("pref_slot"));
    }
    let initial_style = buf[6];
    if initial_style > STYLE_XBOX {
        return Err(ProtocolError::InvalidField("initial_style"));
    }
    let flags = buf[7];
    let invite_id = u64::from_le_bytes(buf[8..16].try_into().unwrap());
    let mut device_id = [0u8; 16];
    device_id.copy_from_slice(&buf[16..32]);
    let mut client_nonce = [0u8; 16];
    client_nonce.copy_from_slice(&buf[32..48]);
    let name_raw = &buf[48..64];
    let end = name_raw.iter().position(|&b| b == 0).unwrap_or(16);
    let device_name = String::from_utf8_lossy(&name_raw[..end])
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string();

    Ok(PairReq {
        pair_mode,
        pref_slot,
        initial_style,
        flags,
        invite_id,
        device_id,
        client_nonce,
        device_name,
    })
}

pub fn encode_pair_req(req: &PairReq, auth_key: &[u8; 32]) -> [u8; PAIR_REQ_LEN] {
    let mut buf = [0u8; PAIR_REQ_LEN];
    buf[0..2].copy_from_slice(&MAGIC);
    buf[2] = PROTOCOL_VERSION;
    buf[3] = MSG_PAIR_REQ;
    buf[4] = req.pair_mode;
    buf[5] = req.pref_slot.min(crate::MAX_PLAYERS as u8);
    buf[6] = req.initial_style.min(1);
    buf[7] = req.flags;
    buf[8..16].copy_from_slice(&req.invite_id.to_le_bytes());
    buf[16..32].copy_from_slice(&req.device_id);
    buf[32..48].copy_from_slice(&req.client_nonce);
    let mut name_bytes = req.device_name.as_bytes();
    if name_bytes.len() > 16 {
        let mut end = 16;
        while end > 0 && !req.device_name.is_char_boundary(end) {
            end -= 1;
        }
        name_bytes = &name_bytes[..end];
    }
    buf[48..48 + name_bytes.len()].copy_from_slice(name_bytes);
    let tag = compute_tag(auth_key, &buf[..64]);
    buf[64..80].copy_from_slice(&tag);
    buf
}

pub fn encode_pair_ack(ack: &PairAck, auth_key: Option<&[u8; 32]>) -> [u8; PAIR_ACK_LEN] {
    let mut buf = [0u8; PAIR_ACK_LEN];
    buf[0..2].copy_from_slice(&MAGIC);
    buf[2] = PROTOCOL_VERSION;
    buf[3] = MSG_PAIR_ACK;
    buf[4] = ack.status as u8;
    buf[5] = ack.assigned_slot;
    buf[6] = ack.effective_style;
    buf[7] = ack.flags;
    buf[8..16].copy_from_slice(&ack.session_id.to_le_bytes());
    buf[16..32].copy_from_slice(&ack.server_nonce);
    buf[32..64].copy_from_slice(&ack.wrapped_session_key);
    buf[64..96].copy_from_slice(&ack.wrapped_device_key);
    buf[96..104].copy_from_slice(&ack.echo_nonce);
    if let Some(key) = auth_key {
        let tag = compute_tag(key, &buf[..104]);
        buf[104..120].copy_from_slice(&tag);
    }
    buf
}

pub fn decode_pair_ack(buf: &[u8], auth_key: &[u8; 32]) -> Result<PairAck, ProtocolError> {
    let msg = parse_header(buf)?;
    if msg != MSG_PAIR_ACK {
        return Err(ProtocolError::UnknownMessageType(msg));
    }
    if buf.len() != PAIR_ACK_LEN {
        return Err(ProtocolError::InvalidLength {
            expected: PAIR_ACK_LEN,
            actual: buf.len(),
        });
    }
    if !verify_tag(auth_key, buf) {
        return Err(ProtocolError::InvalidMac);
    }
    let status = PairStatus::from_u8(buf[4]).ok_or(ProtocolError::InvalidField("status"))?;
    let mut server_nonce = [0u8; 16];
    server_nonce.copy_from_slice(&buf[16..32]);
    let mut wrapped_session_key = [0u8; 32];
    wrapped_session_key.copy_from_slice(&buf[32..64]);
    let mut wrapped_device_key = [0u8; 32];
    wrapped_device_key.copy_from_slice(&buf[64..96]);
    let mut echo_nonce = [0u8; 8];
    echo_nonce.copy_from_slice(&buf[96..104]);

    Ok(PairAck {
        status,
        assigned_slot: buf[5],
        effective_style: buf[6],
        flags: buf[7],
        session_id: u64::from_le_bytes(buf[8..16].try_into().unwrap()),
        server_nonce,
        wrapped_session_key,
        wrapped_device_key,
        echo_nonce,
    })
}

pub fn peek_session_id(buf: &[u8]) -> Result<(u8, u64), ProtocolError> {
    let msg = parse_header(buf)?;
    if buf.len() < 12 {
        return Err(ProtocolError::TooShort);
    }
    let session_id = u64::from_le_bytes(buf[4..12].try_into().unwrap());
    Ok((msg, session_id))
}

pub fn encode_input_report(
    pkt: &InputReportPacket,
    session_key: &[u8; 32],
) -> [u8; INPUT_REPORT_LEN] {
    let mut buf = [0u8; INPUT_REPORT_LEN];
    buf[0..2].copy_from_slice(&MAGIC);
    buf[2] = PROTOCOL_VERSION;
    buf[3] = MSG_INPUT_REPORT;
    buf[4..12].copy_from_slice(&pkt.session_id.to_le_bytes());
    buf[12..16].copy_from_slice(&pkt.seq.to_le_bytes());
    buf[16..18].copy_from_slice(&pkt.buttons.to_le_bytes());
    buf[18] = pkt.left_trigger;
    buf[19] = pkt.right_trigger;
    buf[20..22].copy_from_slice(&pkt.thumb_lx.to_le_bytes());
    buf[22..24].copy_from_slice(&pkt.thumb_ly.to_le_bytes());
    buf[24..26].copy_from_slice(&pkt.thumb_rx.to_le_bytes());
    buf[26..28].copy_from_slice(&pkt.thumb_ry.to_le_bytes());
    buf[28] = pkt.report_flags;
    let tag = compute_tag(session_key, &buf[..32]);
    buf[32..48].copy_from_slice(&tag);
    buf
}

pub fn decode_input_report(
    buf: &[u8],
    session_key: &[u8; 32],
) -> Result<InputReportPacket, ProtocolError> {
    let msg = parse_header(buf)?;
    if msg != MSG_INPUT_REPORT {
        return Err(ProtocolError::UnknownMessageType(msg));
    }
    if buf.len() != INPUT_REPORT_LEN {
        return Err(ProtocolError::InvalidLength {
            expected: INPUT_REPORT_LEN,
            actual: buf.len(),
        });
    }
    if !verify_tag(session_key, buf) {
        return Err(ProtocolError::InvalidMac);
    }
    Ok(InputReportPacket {
        session_id: u64::from_le_bytes(buf[4..12].try_into().unwrap()),
        seq: u32::from_le_bytes(buf[12..16].try_into().unwrap()),
        buttons: u16::from_le_bytes(buf[16..18].try_into().unwrap()),
        left_trigger: buf[18],
        right_trigger: buf[19],
        thumb_lx: i16::from_le_bytes(buf[20..22].try_into().unwrap()),
        thumb_ly: i16::from_le_bytes(buf[22..24].try_into().unwrap()),
        thumb_rx: i16::from_le_bytes(buf[24..26].try_into().unwrap()),
        thumb_ry: i16::from_le_bytes(buf[26..28].try_into().unwrap()),
        report_flags: buf[28],
    })
}

pub fn encode_ping(pkt: &PingPacket, session_key: &[u8; 32]) -> [u8; PING_LEN] {
    let mut buf = [0u8; PING_LEN];
    buf[0..2].copy_from_slice(&MAGIC);
    buf[2] = PROTOCOL_VERSION;
    buf[3] = MSG_PING;
    buf[4..12].copy_from_slice(&pkt.session_id.to_le_bytes());
    buf[12..16].copy_from_slice(&pkt.ping_seq.to_le_bytes());
    let tag = compute_tag(session_key, &buf[..20]);
    buf[20..36].copy_from_slice(&tag);
    buf
}

pub fn decode_ping(buf: &[u8], session_key: &[u8; 32]) -> Result<PingPacket, ProtocolError> {
    let msg = parse_header(buf)?;
    if msg != MSG_PING {
        return Err(ProtocolError::UnknownMessageType(msg));
    }
    if buf.len() != PING_LEN {
        return Err(ProtocolError::InvalidLength {
            expected: PING_LEN,
            actual: buf.len(),
        });
    }
    if !verify_tag(session_key, buf) {
        return Err(ProtocolError::InvalidMac);
    }
    Ok(PingPacket {
        session_id: u64::from_le_bytes(buf[4..12].try_into().unwrap()),
        ping_seq: u32::from_le_bytes(buf[12..16].try_into().unwrap()),
    })
}

pub fn encode_pong(pkt: &PongPacket, session_key: &[u8; 32]) -> [u8; PONG_LEN] {
    let mut buf = [0u8; PONG_LEN];
    buf[0..2].copy_from_slice(&MAGIC);
    buf[2] = PROTOCOL_VERSION;
    buf[3] = MSG_PONG;
    buf[4..12].copy_from_slice(&pkt.session_id.to_le_bytes());
    buf[12..16].copy_from_slice(&pkt.ping_seq.to_le_bytes());
    buf[16] = pkt.assigned_slot;
    buf[17] = pkt.flags;
    let tag = compute_tag(session_key, &buf[..20]);
    buf[20..36].copy_from_slice(&tag);
    buf
}

pub fn decode_pong(buf: &[u8], session_key: &[u8; 32]) -> Result<PongPacket, ProtocolError> {
    let msg = parse_header(buf)?;
    if msg != MSG_PONG {
        return Err(ProtocolError::UnknownMessageType(msg));
    }
    if buf.len() != PONG_LEN {
        return Err(ProtocolError::InvalidLength {
            expected: PONG_LEN,
            actual: buf.len(),
        });
    }
    if !verify_tag(session_key, buf) {
        return Err(ProtocolError::InvalidMac);
    }
    Ok(PongPacket {
        session_id: u64::from_le_bytes(buf[4..12].try_into().unwrap()),
        ping_seq: u32::from_le_bytes(buf[12..16].try_into().unwrap()),
        assigned_slot: buf[16],
        flags: buf[17],
    })
}

pub fn encode_disconnect(pkt: &DisconnectPacket, session_key: &[u8; 32]) -> [u8; DISCONNECT_LEN] {
    let mut buf = [0u8; DISCONNECT_LEN];
    buf[0..2].copy_from_slice(&MAGIC);
    buf[2] = PROTOCOL_VERSION;
    buf[3] = MSG_DISCONNECT;
    buf[4..12].copy_from_slice(&pkt.session_id.to_le_bytes());
    buf[12..16].copy_from_slice(&pkt.seq.to_le_bytes());
    buf[16] = pkt.reason;
    let tag = compute_tag(session_key, &buf[..20]);
    buf[20..36].copy_from_slice(&tag);
    buf
}

pub fn decode_disconnect(
    buf: &[u8],
    session_key: &[u8; 32],
) -> Result<DisconnectPacket, ProtocolError> {
    let msg = parse_header(buf)?;
    if msg != MSG_DISCONNECT {
        return Err(ProtocolError::UnknownMessageType(msg));
    }
    if buf.len() != DISCONNECT_LEN {
        return Err(ProtocolError::InvalidLength {
            expected: DISCONNECT_LEN,
            actual: buf.len(),
        });
    }
    if !verify_tag(session_key, buf) {
        return Err(ProtocolError::InvalidMac);
    }
    let reason = buf[16];
    if reason > DISC_REASON_APP_PAUSE {
        return Err(ProtocolError::InvalidField("reason"));
    }
    Ok(DisconnectPacket {
        session_id: u64::from_le_bytes(buf[4..12].try_into().unwrap()),
        seq: u32::from_le_bytes(buf[12..16].try_into().unwrap()),
        reason,
    })
}

pub fn encode_disconnect_notice(
    pkt: &DisconnectNoticePacket,
    session_key: &[u8; 32],
) -> [u8; DISCONNECT_NOTICE_LEN] {
    let mut buf = [0u8; DISCONNECT_NOTICE_LEN];
    buf[0..2].copy_from_slice(&MAGIC);
    buf[2] = PROTOCOL_VERSION;
    buf[3] = MSG_DISCONNECT_NOTICE;
    buf[4..12].copy_from_slice(&pkt.session_id.to_le_bytes());
    buf[12..16].copy_from_slice(&pkt.server_seq.to_le_bytes());
    buf[16] = pkt.reason;
    let tag = compute_tag(session_key, &buf[..20]);
    buf[20..36].copy_from_slice(&tag);
    buf
}

pub fn encode_style_update(
    pkt: &StyleUpdatePacket,
    session_key: &[u8; 32],
) -> [u8; STYLE_UPDATE_LEN] {
    let mut buf = [0u8; STYLE_UPDATE_LEN];
    buf[0..2].copy_from_slice(&MAGIC);
    buf[2] = PROTOCOL_VERSION;
    buf[3] = MSG_STYLE_UPDATE;
    buf[4..12].copy_from_slice(&pkt.session_id.to_le_bytes());
    buf[12..16].copy_from_slice(&pkt.ctrl_seq.to_le_bytes());
    buf[16] = pkt.style.min(1);
    let tag = compute_tag(session_key, &buf[..20]);
    buf[20..36].copy_from_slice(&tag);
    buf
}

pub fn decode_style_update(
    buf: &[u8],
    session_key: &[u8; 32],
) -> Result<StyleUpdatePacket, ProtocolError> {
    let msg = parse_header(buf)?;
    if msg != MSG_STYLE_UPDATE {
        return Err(ProtocolError::UnknownMessageType(msg));
    }
    if buf.len() != STYLE_UPDATE_LEN {
        return Err(ProtocolError::InvalidLength {
            expected: STYLE_UPDATE_LEN,
            actual: buf.len(),
        });
    }
    if !verify_tag(session_key, buf) {
        return Err(ProtocolError::InvalidMac);
    }
    let style = buf[16];
    if style > STYLE_XBOX {
        return Err(ProtocolError::InvalidField("style"));
    }
    Ok(StyleUpdatePacket {
        session_id: u64::from_le_bytes(buf[4..12].try_into().unwrap()),
        ctrl_seq: u32::from_le_bytes(buf[12..16].try_into().unwrap()),
        style,
    })
}

pub fn encode_status_event(
    pkt: &StatusEventPacket,
    session_key: &[u8; 32],
) -> [u8; STATUS_EVENT_LEN] {
    let mut buf = [0u8; STATUS_EVENT_LEN];
    buf[0..2].copy_from_slice(&MAGIC);
    buf[2] = PROTOCOL_VERSION;
    buf[3] = MSG_STATUS_EVENT;
    buf[4..12].copy_from_slice(&pkt.session_id.to_le_bytes());
    buf[12..16].copy_from_slice(&pkt.server_seq.to_le_bytes());
    buf[16] = pkt.assigned_slot;
    buf[17] = pkt.large_motor;
    buf[18] = pkt.small_motor;
    buf[19] = pkt.style_update;
    buf[20] = pkt.event_flags;
    let tag = compute_tag(session_key, &buf[..24]);
    buf[24..40].copy_from_slice(&tag);
    buf
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn hex_arr<const N: usize>(s: &str) -> [u8; N] {
        let bytes = hex::decode(s).unwrap();
        bytes.try_into().unwrap()
    }

    #[test]
    fn matches_shared_protocol_vectors() {
        let raw = include_str!("../../docs/fixtures/protocol_v1_1_vectors.json");
        let v: Value = serde_json::from_str(raw).unwrap();

        let invite_secret: [u8; 32] = hex_arr(v["invite_secret_hex"].as_str().unwrap());
        let device_key: [u8; 32] = hex_arr(v["device_key_hex"].as_str().unwrap());
        let session_key: [u8; 32] = hex_arr(v["session_key_hex"].as_str().unwrap());
        let device_id: [u8; 16] = hex_arr(v["device_id_hex"].as_str().unwrap());
        let client_nonce: [u8; 16] = hex_arr(v["client_nonce_hex"].as_str().unwrap());
        let server_nonce: [u8; 16] = hex_arr(v["server_nonce_hex"].as_str().unwrap());
        let invite_id = v["invite_id"].as_u64().unwrap();
        let session_id = v["session_id"].as_u64().unwrap();
        let manual_code = v["manual_code"].as_str().unwrap();

        assert_eq!(
            hex::encode(manual_auth_key(manual_code)),
            v["manual_auth_key_hex"].as_str().unwrap()
        );
        assert_eq!(
            format_qr_uri("192.168.1.50", 3460, invite_id, &invite_secret, 1),
            v["qr_uri"].as_str().unwrap()
        );

        let pkts = &v["packets"];

        let pair_req = PairReq {
            pair_mode: PAIR_MODE_QR,
            pref_slot: 1,
            initial_style: STYLE_XBOX,
            flags: 0,
            invite_id,
            device_id,
            client_nonce,
            device_name: "Pixel8".into(),
        };
        let encoded_req = encode_pair_req(&pair_req, &invite_secret);
        assert_eq!(
            hex::encode(encoded_req),
            pkts["pair_req_hex"].as_str().unwrap()
        );
        assert!(verify_tag(&invite_secret, &encoded_req));
        assert_eq!(parse_pair_req_unverified(&encoded_req).unwrap(), pair_req);

        let mut echo_nonce = [0u8; 8];
        echo_nonce.copy_from_slice(&client_nonce[..8]);
        let pair_ack = PairAck {
            status: PairStatus::Ok,
            assigned_slot: 1,
            effective_style: STYLE_XBOX,
            flags: 1,
            session_id,
            server_nonce,
            wrapped_session_key: wrap_session_key(
                &invite_secret,
                &client_nonce,
                &server_nonce,
                &session_key,
            ),
            wrapped_device_key: wrap_device_key(
                &invite_secret,
                &client_nonce,
                &server_nonce,
                &device_key,
            ),
            echo_nonce,
        };
        let encoded_ack = encode_pair_ack(&pair_ack, Some(&invite_secret));
        assert_eq!(
            hex::encode(encoded_ack),
            pkts["pair_ack_hex"].as_str().unwrap()
        );
        assert_eq!(
            decode_pair_ack(&encoded_ack, &invite_secret).unwrap(),
            pair_ack
        );

        let report = InputReportPacket {
            session_id,
            seq: 42,
            buttons: 0x1101,
            left_trigger: 128,
            right_trigger: 255,
            thumb_lx: 12000,
            thumb_ly: -16000,
            thumb_rx: 32767,
            thumb_ry: -32767,
            report_flags: REPORT_FLAG_PERIODIC,
        };
        let encoded_report = encode_input_report(&report, &session_key);
        assert_eq!(
            hex::encode(encoded_report),
            pkts["input_report_hex"].as_str().unwrap()
        );
        assert_eq!(
            decode_input_report(&encoded_report, &session_key).unwrap(),
            report
        );

        let ping = PingPacket {
            session_id,
            ping_seq: 7,
        };
        let encoded_ping = encode_ping(&ping, &session_key);
        assert_eq!(
            hex::encode(encoded_ping),
            pkts["ping_hex"].as_str().unwrap()
        );
        assert_eq!(decode_ping(&encoded_ping, &session_key).unwrap(), ping);

        let pong = PongPacket {
            session_id,
            ping_seq: 7,
            assigned_slot: 1,
            flags: PONG_FLAG_XBOX_READY,
        };
        let encoded_pong = encode_pong(&pong, &session_key);
        assert_eq!(
            hex::encode(encoded_pong),
            pkts["pong_hex"].as_str().unwrap()
        );
        assert_eq!(decode_pong(&encoded_pong, &session_key).unwrap(), pong);

        let disc = DisconnectPacket {
            session_id,
            seq: 43,
            reason: DISC_REASON_APP_PAUSE,
        };
        let encoded_disc = encode_disconnect(&disc, &session_key);
        assert_eq!(
            hex::encode(encoded_disc),
            pkts["disconnect_hex"].as_str().unwrap()
        );
        assert_eq!(
            decode_disconnect(&encoded_disc, &session_key).unwrap(),
            disc
        );

        let notice = DisconnectNoticePacket {
            session_id,
            server_seq: 9,
            reason: NOTICE_MANUAL_DISCONNECT,
        };
        let encoded_notice = encode_disconnect_notice(&notice, &session_key);
        assert_eq!(
            hex::encode(encoded_notice),
            pkts["disconnect_notice_hex"].as_str().unwrap()
        );

        let style = StyleUpdatePacket {
            session_id,
            ctrl_seq: 44,
            style: STYLE_XBOX,
        };
        let encoded_style = encode_style_update(&style, &session_key);
        assert_eq!(
            hex::encode(encoded_style),
            pkts["style_update_hex"].as_str().unwrap()
        );
        assert_eq!(
            decode_style_update(&encoded_style, &session_key).unwrap(),
            style
        );

        let status = StatusEventPacket {
            session_id,
            server_seq: 10,
            assigned_slot: 2,
            large_motor: 200,
            small_motor: 100,
            style_update: STYLE_UNCHANGED,
            event_flags: STATUS_FLAG_RUMBLE_VALID | STATUS_FLAG_SLOT_CHANGED,
        };
        let encoded_status = encode_status_event(&status, &session_key);
        assert_eq!(
            hex::encode(encoded_status),
            pkts["status_event_hex"].as_str().unwrap()
        );
    }

    #[test]
    fn rejects_tampered_mac_malformed_and_legacy_packets() {
        let key = [0x42u8; 32];
        let mut pkt = encode_input_report(
            &InputReportPacket {
                session_id: 1,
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
            &key,
        );
        pkt[20] ^= 0x01;
        assert_eq!(
            decode_input_report(&pkt, &key),
            Err(ProtocolError::InvalidMac)
        );
        assert_eq!(
            decode_input_report(&pkt[..20], &key),
            Err(ProtocolError::InvalidLength {
                expected: INPUT_REPORT_LEN,
                actual: 20
            })
        );
        assert_eq!(
            parse_header(&[b'D', b'P', 0x01, 0x00]),
            Err(ProtocolError::LegacyVersion(0x01))
        );
        assert_eq!(
            parse_header(&[b'X', b'Y', 0x11, 0x01]),
            Err(ProtocolError::BadMagic)
        );
        assert_eq!(parse_header(b"DP"), Err(ProtocolError::TooShort));
    }

    #[test]
    fn supports_four_player_slots_and_rejects_fifth() {
        let key = [0x5Au8; 32];
        for slot in 0..=4u8 {
            let uri = format_qr_uri("192.168.1.10", 3460, 123, &key, slot);
            assert!(uri.ends_with(&format!("&slot={slot}")));
            let req = PairReq {
                pair_mode: PAIR_MODE_QR,
                pref_slot: slot,
                initial_style: STYLE_XBOX,
                flags: 0,
                invite_id: 123,
                device_id: [slot; 16],
                client_nonce: [0x11; 16],
                device_name: format!("Phone{slot}"),
            };
            let enc = encode_pair_req(&req, &key);
            let dec = parse_pair_req_unverified(&enc).unwrap();
            assert_eq!(dec.pref_slot, slot);
        }

        let mut bad = encode_pair_req(
            &PairReq {
                pair_mode: PAIR_MODE_QR,
                pref_slot: 4,
                initial_style: STYLE_PS,
                flags: 0,
                invite_id: 1,
                device_id: [1; 16],
                client_nonce: [2; 16],
                device_name: "P5".into(),
            },
            &key,
        );
        bad[5] = 5;
        assert_eq!(
            parse_pair_req_unverified(&bad),
            Err(ProtocolError::InvalidField("pref_slot"))
        );

        for trig in [0u8, 64, 128, 192, 255] {
            let r = InputReportPacket {
                session_id: 99,
                seq: 1 + trig as u32,
                buttons: 0x0001 | 0x0008, // NE diagonal
                left_trigger: trig,
                right_trigger: 255 - trig,
                thumb_lx: -32768,
                thumb_ly: 32767,
                thumb_rx: 0,
                thumb_ry: -32767,
                report_flags: 0,
            };
            let enc = encode_input_report(&r, &key);
            assert_eq!(decode_input_report(&enc, &key).unwrap(), r);
        }
    }
}
