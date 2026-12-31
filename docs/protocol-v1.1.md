# DualPad Binary UDP Protocol Specification — v1.1

**Status:** Active (DualPad v1.1.0)
**Transport:** UDP (default PC port `3460`)
**Byte Order:** Little-Endian for all multi-byte integers (`u16`, `i16`, `u32`, `u64`)
**Compatibility:** **Not backward-compatible** with DualPad v1.0 (`0x01`/`0x02`/`0x03` unauthenticated packets). Legacy packets are strictly rejected and trigger a visible upgrade warning in the PC dashboard.

---

## 1. Security Model & Cryptographic Primitives

DualPad v1.1 uses only standard cryptographic primitives from maintained libraries (`hmac`/`sha2`/`subtle`/`rand` in Rust; `javax.crypto.Mac` and `java.security.MessageDigest`/`SecureRandom` in Java):

- **Authentication Tag (`hmac_tag`, 16 bytes):**
  First 16 bytes (128-bit truncated) of `HMAC-SHA256(key, packet[0 .. len - 16])`.
  Always verified using constant-time equality (`subtle::ConstantTimeEq` / `MessageDigest.isEqual`).
- **Key Sizes:**
  - `invite_secret`: 32 random bytes from OS CSPRNG (single-use QR invitation, 120 s TTL).
  - `manual_code`: 6 ASCII decimal digits (120 s TTL, max 5 failed attempts, requires explicit PC approval).
  - `manual_auth_key`: `SHA-256("dualpad-v1.1-manual-pair:" || ascii_digits_of_code)` (32 bytes).
  - `device_key`: 32 random bytes per paired device (stored protected on PC and in private app storage on Android; used for reconnect mode).
  - `session_key`: 32 random bytes per active session (fresh on every pairing or reconnect).
- **Key Wrapping (in `PAIR_ACK`):**
  Keys are masked with domain-separated SHA-256 pads derived from `auth_key`, `client_nonce`, and `server_nonce`:
  - `session_mask = SHA-256("dualpad-v1.1-wrap-sess:" || auth_key[32] || client_nonce[16] || server_nonce[16])`
  - `device_mask  = SHA-256("dualpad-v1.1-wrap-dev:"  || auth_key[32] || client_nonce[16] || server_nonce[16])`
  - `wrapped_key  = key XOR mask`
  Both sides compute the same mask and XOR to wrap/unwrap. Because `PAIR_ACK` is HMAC-authenticated with `auth_key` and echoes `client_nonce[0..8]`, tampering or spoofing is rejected.

---

## 2. Common Header (4 Bytes)

| Offset | Size | Type | Value / Description |
|-------:|-----:|------|---------------------|
| 0 | 2 | `[u8; 2]` | Magic ASCII `"DP"` (`0x44, 0x50`) |
| 2 | 1 | `u8` | Protocol version `0x11` (v1.1) |
| 3 | 1 | `u8` | `msg_type` |

### Legacy v1.0 Detection
If `len >= 4`, `buf[0..2] == b"DP"`, and `buf[2] != 0x11` (for example `0x01`, `0x02`, or `0x03` from v1.0), the packet is **rejected without applying any input or modifying session state**. The PC logs the rejection rate-limited and exposes a legacy-client notice in the dashboard instructing the user to update the Android APK to v1.1.0.

---

## 3. QR Pairing URI Format

```text
dualpad://<HOST>:<UDP_PORT>?v=2&id=<16-hex-invite-id>&k=<base64url-nopad-32byte-secret>&slot=<0|1|2>
```

- `scheme`: must be `dualpad`.
- `host`: non-empty IPv4/IPv6 literal or valid hostname.
- `port`: integer `1..=65535`.
- `v`: must be `2` (wire protocol v1.1).
- `id`: 16 lowercase/uppercase hex characters (`u64` big-endian hex string, matching wire `invite_id` encoded little-endian).
- `k`: unpadded base64url encoding of the 32-byte `invite_secret`.
- `slot`: optional initial preference `0` (Auto), `1` (Player 1), or `2` (Player 2). Defaults to `0`.

---

## 4. Message Types

### 4.1 `PAIR_REQ` (`0x01`) — Phone → PC — **80 bytes**
| Offset | Size | Type | Description |
|-------:|-----:|------|-------------|
| 0 | 4 | Header | `DP`, `0x11`, `0x01` |
| 4 | 1 | `u8` | `pair_mode`: `0` = QR invite, `1` = Manual code, `2` = Reconnect |
| 5 | 1 | `u8` | `pref_slot`: `0` = Auto, `1` = P1, `2` = P2 |
| 6 | 1 | `u8` | `initial_style`: `0` = PlayStation, `1` = Xbox |
| 7 | 1 | `u8` | `flags`: bit `0` = `PAIR_FLAG_USER_INITIATED` (`0x01`, set only on explicit user-initiated reconnects; `0` for automatic recovery, QR, and manual pairing) |
| 8 | 8 | `u64` | `invite_id` (`0` for Manual/Reconnect) |
| 16 | 16 | `[u8; 16]` | `device_id` (random 16-byte persistent device ID) |
| 32 | 16 | `[u8; 16]` | `client_nonce` (fresh CSPRNG nonce per attempt) |
| 48 | 16 | `[u8; 16]` | `device_name` (UTF-8, zero-padded; truncated safely) |
| 64 | 16 | `[u8; 16]` | `hmac_tag` keyed with `auth_key` |

`auth_key` selection:
- `pair_mode == 0`: `invite_secret` associated with `invite_id`.
- `pair_mode == 1`: `manual_auth_key` derived from active 6-digit code.
- `pair_mode == 2`: stored `device_key` associated with `device_id`.

### 4.2 `PAIR_ACK` (`0x81`) — PC → Phone — **120 bytes**
| Offset | Size | Type | Description |
|-------:|-----:|------|-------------|
| 0 | 4 | Header | `DP`, `0x11`, `0x81` |
| 4 | 1 | `u8` | `status` (see table below) |
| 5 | 1 | `u8` | `assigned_slot`: `0` (none), `1` (P1), `2` (P2) |
| 6 | 1 | `u8` | `effective_style`: `0` = PS, `1` = Xbox, `0xFF` = unchanged/none |
| 7 | 1 | `u8` | `flags`: bit `0` = `has_device_key` |
| 8 | 8 | `u64` | `session_id` |
| 16 | 16 | `[u8; 16]` | `server_nonce` |
| 32 | 32 | `[u8; 32]` | `wrapped_session_key` |
| 64 | 32 | `[u8; 32]` | `wrapped_device_key` (zeros if `has_device_key == 0`) |
| 96 | 8 | `[u8; 8]` | `echo_nonce` = `client_nonce[0..8]` |
| 104 | 16 | `[u8; 16]` | `hmac_tag` keyed with `auth_key` |

Status codes:
- `0` = `OK`
- `1` = `PENDING_APPROVAL` (manual pair awaiting click on PC dashboard)
- `2` = `ERR_INVALID_INVITE` (unknown, expired, or already used)
- `3` = `ERR_SLOT_OCCUPIED`
- `4` = `ERR_SLOTS_FULL`
- `5` = `ERR_UNAUTHORIZED` (invalid MAC, unknown/forgotten device, rejected manual pair)
- `6` = `ERR_RATE_LIMITED`
- `7` = `ERR_VERSION_MISMATCH`
- `8` = `ERR_MANUAL_DISCONNECT` (device is paired but was manually disconnected on the PC; automatic reconnect without `PAIR_FLAG_USER_INITIATED` is rejected with an HMAC-authenticated response)

Security rule: clients only accept `OK`, `PENDING_APPROVAL`, or `ERR_MANUAL_DISCONNECT` when `hmac_tag` verifies against `auth_key` AND `echo_nonce == client_nonce[0..8]`. Error responses without an active matching `auth_key` may carry a zero tag and are treated as non-authoritative status hints (never mutating stored keys).

### 4.3 `INPUT_REPORT` (`0x02`) — Phone → PC — **48 bytes**
| Offset | Size | Type | Description |
|-------:|-----:|------|-------------|
| 0 | 4 | Header | `DP`, `0x11`, `0x02` |
| 4 | 8 | `u64` | `session_id` |
| 12 | 4 | `u32` | `seq` (strictly increasing per session, starting at `1`) |
| 16 | 2 | `u16` | `buttons` (XUSB bitmask) |
| 18 | 1 | `u8` | `left_trigger` (`0..=255`) |
| 19 | 1 | `u8` | `right_trigger` (`0..=255`) |
| 20 | 2 | `i16` | `thumb_lx` |
| 22 | 2 | `i16` | `thumb_ly` |
| 24 | 2 | `i16` | `thumb_rx` |
| 26 | 2 | `i16` | `thumb_ry` |
| 28 | 1 | `u8` | `report_flags`: bit `0` = `periodic_refresh`, bit `1` = `neutral_reset` |
| 29 | 3 | `[u8; 3]` | `reserved` (`0`) |
| 32 | 16 | `[u8; 16]` | `hmac_tag` keyed with `session_key` |

### 4.4 `PING` (`0x03`) — Phone → PC — **36 bytes**
| Offset | Size | Type | Description |
|-------:|-----:|------|-------------|
| 0 | 4 | Header | `DP`, `0x11`, `0x03` |
| 4 | 8 | `u64` | `session_id` |
| 12 | 4 | `u32` | `ping_seq` |
| 16 | 4 | `u32` | `reserved` (`0`) |
| 20 | 16 | `[u8; 16]` | `hmac_tag` keyed with `session_key` |

### 4.5 `PONG` (`0x83`) — PC → Phone — **36 bytes**
| Offset | Size | Type | Description |
|-------:|-----:|------|-------------|
| 0 | 4 | Header | `DP`, `0x11`, `0x83` |
| 4 | 8 | `u64` | `session_id` |
| 12 | 4 | `u32` | `ping_seq` (echoed from `PING`) |
| 16 | 1 | `u8` | `assigned_slot` (`1` or `2`) |
| 17 | 1 | `u8` | `flags`: bit `0` = `input_stale`, bit `1` = `xbox_ready` |
| 18 | 2 | `u16` | `reserved` (`0`) |
| 20 | 16 | `[u8; 16]` | `hmac_tag` keyed with `session_key` |

### 4.6 `DISCONNECT` (`0x04`) — Phone → PC — **36 bytes**
| Offset | Size | Type | Description |
|-------:|-----:|------|-------------|
| 0 | 4 | Header | `DP`, `0x11`, `0x04` |
| 4 | 8 | `u64` | `session_id` |
| 12 | 4 | `u32` | `seq` (monotonic control sequence or last report seq + 1) |
| 16 | 1 | `u8` | `reason`: `0` = `USER_EXIT`, `1` = `APP_PAUSE` |
| 17 | 3 | `[u8; 3]` | `reserved` (`0`) |
| 20 | 16 | `[u8; 16]` | `hmac_tag` keyed with `session_key` |

### 4.7 `DISCONNECT_NOTICE` (`0x84`) — PC → Phone — **36 bytes**
| Offset | Size | Type | Description |
|-------:|-----:|------|-------------|
| 0 | 4 | Header | `DP`, `0x11`, `0x84` |
| 4 | 8 | `u64` | `session_id` |
| 12 | 4 | `u32` | `server_seq` |
| 16 | 1 | `u8` | `reason`: `0` = `MANUAL_DISCONNECT`, `1` = `DEVICE_FORGOTTEN`, `2` = `SESSION_EXPIRED`, `3` = `SERVER_SHUTDOWN` |
| 17 | 3 | `[u8; 3]` | `reserved` (`0`) |
| 20 | 16 | `[u8; 16]` | `hmac_tag` keyed with `session_key` |

### 4.8 `STYLE_UPDATE` (`0x05`) — Phone → PC — **36 bytes**
| Offset | Size | Type | Description |
|-------:|-----:|------|-------------|
| 0 | 4 | Header | `DP`, `0x11`, `0x05` |
| 4 | 8 | `u64` | `session_id` |
| 12 | 4 | `u32` | `ctrl_seq` (monotonic control sequence) |
| 16 | 1 | `u8` | `style`: `0` = PlayStation, `1` = Xbox |
| 17 | 3 | `[u8; 3]` | `reserved` (`0`) |
| 20 | 16 | `[u8; 16]` | `hmac_tag` keyed with `session_key` |

### 4.9 `STATUS_EVENT` (`0x82`) — PC → Phone — **40 bytes**
| Offset | Size | Type | Description |
|-------:|-----:|------|-------------|
| 0 | 4 | Header | `DP`, `0x11`, `0x82` |
| 4 | 8 | `u64` | `session_id` |
| 12 | 4 | `u32` | `server_seq` (monotonic per session) |
| 16 | 1 | `u8` | `assigned_slot`: `1` or `2` |
| 17 | 1 | `u8` | `large_motor` (`0..=255`) |
| 18 | 1 | `u8` | `small_motor` (`0..=255`) |
| 19 | 1 | `u8` | `style_update`: `0` = PS, `1` = Xbox, `0xFF` = unchanged |
| 20 | 1 | `u8` | `event_flags`: bit `0` = `rumble_valid`, bit `1` = `slot_changed`, bit `2` = `style_changed` |
| 21 | 3 | `[u8; 3]` | `reserved` (`0`) |
| 24 | 16 | `[u8; 16]` | `hmac_tag` keyed with `session_key` |

---

## 5. Session Lifetime, Sequencing & Freshness Rules

- **Input sequence (`seq`):** Strictly increasing `u32` starting at `1`. Packets with `seq <= last_input_seq` are rejected as duplicate (`seq == last`) or out-of-order (`seq < last`). If `seq` approaches `u32::MAX` (`> 0xFFFF_F000`), the session should renew via reconnect.
- **Periodic refresh:** Android sends immediate packets on every input state change, plus a full-state snapshot every ~33 ms (~30 Hz) while active in foreground.
- **Input freshness timeout (`300 ms`):** Tracked via `last_input_at`, independent from `last_activity_at` and `last_ping_at`. `PING` packets never refresh `last_input_at`. If `now - last_input_at > 300 ms`, the PC neutralizes controller/keyboard output, stops rumble, and sets `input_stale = true` (while keeping the session connected).
- **Session timeout (`10 s`):** Tracked via `last_activity_at`. If neither valid input nor valid ping arrives for 10 s, the session expires, virtual controller/keyboard resources are cleaned up, and `DISCONNECT_NOTICE(SESSION_EXPIRED)` is sent best-effort.
- **Disconnect behavior:**
  - `APP_PAUSE` (`reason = 1`) immediately neutralizes input and cleans up active outputs without revoking `device_key`, allowing safe resume.
  - `USER_EXIT` (`reason = 0`) revokes the session and cleans up outputs.
  - Dashboard `MANUAL_DISCONNECT` revokes the session, persists `manuallyDisconnected = true` on the paired device record (surviving server restarts and lost UDP `DISCONNECT_NOTICE` packets), and requires an intentional user reconnect carrying `PAIR_FLAG_USER_INITIATED`.
  - `DEVICE_FORGOTTEN` revokes the session and deletes the paired `device_key`.
- **Reconnection:** After network loss or PC restart (when `device_key` is still paired and not manually disconnected), the client sends `PAIR_REQ(mode=2, flags=0)` authenticated with `device_key` to establish a new `session_id` and fresh `session_key`. If the device is marked `manuallyDisconnected` on the PC, automatic reconnects (`flags=0`) are rejected with HMAC-signed `PAIR_ACK(ERR_MANUAL_DISCONNECT = 8)`. Explicit user-initiated reconnects set `PAIR_FLAG_USER_INITIATED (0x01)` to clear the flag and reconnect.
- **Sustained rumble refresh:** While a game requests nonzero vibration in Xbox mode with rumble enabled, the PC retains the current `(large_motor, small_motor)` state per slot and re-transmits signed `STATUS_EVENT` packets every `1500 ms` (well inside Android's `4000 ms` safety cutoff, tolerating a dropped refresh packet). Zero network traffic is emitted when rumble is idle (`(0, 0)`). Android refreshes its safety timeout without restarting the vibrator waveform when intensity is unchanged. Dashboard test vibration is bounded (`350 ms`) and independent from sustained game rumble state.
- **Authoritative Swap:** The PC owns slot assignment (`1` or `2`). Subsequent `INPUT_REPORT`/`PING` packets carry `session_id` (not `pref_slot`), so swapping P1 ↔ P2 can never be undone by a phone packet.
- **Style Sync:** `STATUS_EVENT` sends `style_update = 0xFF` during rumble or slot events so button styles are only updated when explicitly changed from the PC dashboard (`style_changed` flag set). Phone style toggles send `STYLE_UPDATE (0x05)`.

---

## 6. Shared Cross-Language Test Vectors

Golden byte vectors shared by Rust (`pc/src/protocol.rs`) and Java (`android/test/com/dualpad/controller/DualPadUnitTests.java`) live at:

`docs/fixtures/protocol_v1_1_vectors.json`
