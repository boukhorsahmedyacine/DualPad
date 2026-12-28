# DualPad v1.1.0-beta.1 — Public Beta Release Notes

**Status:** Pre-release Beta Candidate (unpublished draft; pending physical hardware validation & production signing)
**Protocol:** DualPad Binary UDP `v1.1` (`0x11`) — **not backward-compatible with v1.0**
**Android Package:** `com.dualpad.controller` (`versionCode` `2`, `versionName` `1.1.0-beta.1`)

## Artifacts & Signing Status

| Artifact | Signing Status | Purpose |
|----------|----------------|---------|
| `DualPad-v1.1.0-beta.1.zip` | Contains unsigned EXE + dev-signed APK | Complete beta testing archive (`windows/`, `android/`, `docs/`, `SHA256SUMS.txt`) |
| `windows/dualpad-pc.exe` | **UNSIGNED** (Windows x86-64 PE32+) | PC Hub — run via adjacent `windows/start.bat` |
| `android/DualPad.apk` | **DEVELOPMENT-SIGNED** (ephemeral RSA-2048 key) | Installable beta APK only; **cannot** upgrade production-signed v1.0 in place |
| `dist/unsigned/DualPad-v1.1.0-beta.1-unsigned.apk` | **UNSIGNED** (kept outside testing ZIP) | Input for final production keystore signing |

## Key Improvements in v1.1.0-beta.1

### Security & Pairing
- Loopback-only admin dashboard (`127.0.0.1:3459`) with `Host`/`Origin` validation, constant-time `X-DualPad-Token` CSRF protection, CSP, and XSS-safe DOM rendering.
- Isolated opt-in LAN APK sharing listener (`port 3461`, 10-minute window, automatic sibling `../android/DualPad.apk` discovery, SHA-256 verification).
- OS CSPRNG single-use QR invitations (120 s TTL), 6-digit manual pairing with explicit PC approval, per-IP rate limiting, persistent `device_key` reconnects, and Forget Device revocation.
- Truncated HMAC-SHA256 authentication on every UDP packet in both directions; unauthenticated v1.0 packets are rejected visibly.

### Reliability & Gameplay
- **Authoritative manual disconnect persistence**: Manual PC disconnects persist in `dualpad_devices.json` across lost UDP `DISCONNECT_NOTICE` packets and server restarts; automatic background reconnects (`flags=0`) receive HMAC-authenticated `ERR_MANUAL_DISCONNECT (8)` until an intentional user reconnect sends `PAIR_FLAG_USER_INITIATED (0x01)`.
- **Reliable sustained rumble refresh**: Active Xbox game rumble refreshes every `1500 ms` (well inside Android's `4000 ms` safety cutoff, tolerating a dropped packet, zero idle traffic); `RumbleLogic` avoids restarting vibrator waveforms when intensity is unchanged; dashboard test vibration is bounded (`350 ms`); rumble stops cleanly on disconnect, swap, stale input, disable, keyboard switch, or unplug.
- **Coherent Android connection state machine & monotonic timing**: Explicit `PAUSED` state, nonce-checked `PAIR_ACK`s, `NanoClock` timing across `TxScheduler` & `UdpGamepadClient`.
- **Generation-aware ViGEmBus worker queues**: Bounded digital FIFO preserves rapid button taps/combos while coalescing analog movement and preempting stale reports on swap/disconnect/shutdown.
- **Windows keyboard & Android gameplay fixes**: Extended scan codes (`MAPVK_VK_TO_VSC_EX` + `KEYEVENTF_EXTENDEDKEY`), ref-counted shared key ownership, 8-way D-Pad rolling, ref-counted multi-touch, rotation-aware calibrated gyro steering, scaled radial deadzones (`0..45%`), and atomic schema-v2 settings migration.

## Automated Cloud Validation Coverage

See [docs/testing.md](docs/testing.md) for exact test counts, commands, and CI run telemetry covering:
- Rust formatting, Linux & Windows GNU Clippy (`-D warnings`), unit, integration, Windows keyboard `MapVirtualKeyW`/`SendInput`, Mock ViGEm failure/recovery, and rapid stress tests.
- Android pure-Java JUnit 4 unit tests + APK build/alignment/signature verification.
- Real Java-to-Rust 2-player E2E tests with seeded UDP loss, jitter, reordering, duplication, outage, and targeted dropped disconnect notices.
- Playwright headless browser dashboard verification (deadzone persistence, `Delete`/`Unbind`, QR SVG `<img>`, live WebSocket manual approval/disconnect, APK share SHA-256).
- Real Android API 34 emulator E2E (UI launch, manual pairing to live PC hub, `GamepadView` touch, Home pause, resume reconnect, persistent manual disconnect, zero crash/ANR logcat check).
- Windows clean ZIP extraction, SHA-256 verification, and no-Rust `windows\start.bat` smoke test.
- 30-minute simulated two-player soak test with CPU, RSS, open FD, thread count, and RTT monitoring.

## Known Limitations (Honest Hardware Disclosure)

- **Physical hardware not yet tested in this cloud release cycle**: Real Windows 10/11 + ViGEmBus kernel driver IOCTLs, physical Android vibrator hardware feel, real camera QR scanning across phone models, real Wi-Fi RF interference/roaming latency, and game-specific compatibility (Blur, FIFA/PES, fighting games) require community/maintainer hardware testing.
- **Development-signed APK & unsigned EXE**: Do not distribute as a final production release until signed with the maintainer's private production keys.
- **Legacy v1.0 clients**: Incompatible with `0x11` protocol; update both apps together.

Please report results using the **Hardware Compatibility Report** or **Bug Report** issue templates!
