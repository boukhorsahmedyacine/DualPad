# DualPad Protocol v1.2 Compatibility & Wire Specification

DualPad v1.2.0-beta.1 retains the authenticated binary UDP wire format introduced in v1.1 (`PROTOCOL_VERSION = 0x11`, `QR_URI_VERSION = 2`) while widening the supported player slot range from `0..=2` to `0..=4` (`MAX_PLAYERS = 4`).

## Compatibility Rules

- **Compatible:** DualPad v1.1.x Android clients can pair on Ports 1–2 or Auto-Assign (PC assigns Ports 1–4 authoritatively).
- **Recommended:** DualPad v1.2.0-beta.1 Android + PC for explicit Port 1–4 selection, analog trigger visuals, turbo, floating joystick, volume shoulder mapping, and back-exit protection.
- **Rejected:** Unauthenticated v1.0 packets (`0x01`/`0x00` legacy frames) and external forks without matching HMAC-SHA256 framing are rejected without silent fallback; the PC dashboard surfaces an upgrade warning.

## Wire Constants

- Magic bytes: `DP` (`0x44`, `0x50`)
- Protocol version byte: `0x11`
- Authentication: HMAC-SHA256 truncated to 16 bytes (128-bit tag)
- Slot preference byte (`PAIR_REQ[5]`): `0` = Auto-Assign, `1..=4` = Port 1..Port 4 (values `> 4` rejected)
- Active player limit: `MAX_PLAYERS = 4`; a 5th simultaneous session receives `STATUS_ERR_SLOTS_FULL` (`0x04`)

## Preserved Reliability & Security Guarantees

- Immediate input transmission on state change + ~30 Hz periodic full-state snapshot refresh
- Monotonic sequence numbers with duplicate & out-of-order rejection
- Independent ~300 ms input freshness watchdog (pings never keep stale input active)
- ~10 s session timeout & automatic neutralization
- Single-use QR invitations (`dualpad://<host>:<port>?v=2&id=<16hex>&k=<b64url>&slot=<0..4>`)
- 6-digit manual pairing codes with explicit PC approval & per-IP rate limiting (10 attempts / 60 s)
- Authoritative manual disconnect persistence (`manuallyDisconnected` survives dropped UDP notices and PC restart)
- Sustained rumble refresh (interval < Android 4 s safety cutoff) with immediate zero-motor stop

For full byte-by-byte packet layouts and golden vectors, see [protocol-v1.1.md](protocol-v1.1.md) and `docs/fixtures/protocol_v1_1_vectors.json`.
