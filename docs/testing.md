# DualPad v1.1.0 Testing & Benchmarks

## 1. Automated Test Suite

All automated tests run on Linux (`ubuntu-24.04`) without physical Windows drivers or Android devices.

### Rust PC Hub (`pc/`)
```bash
cd pc
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked
cargo build --release --locked
```

Observed results:
- `cargo fmt --check`: **PASS**
- `cargo clippy --locked --all-targets -- -D warnings` (Linux & `x86_64-pc-windows-gnu`): **PASS** (0 warnings)
- Rust unit tests (`src/lib.rs`): **31 passed, 0 failed** (0.08 s)
  - Scaled radial deadzones (center, boundary smoothness, ±32767/-32768 extremes, diagonals, circular sweep isotropy, clamping)
  - Config validation, legacy migration (preserving original file, omitting `l3`/`r3`), corrupt JSON backup/recovery, corrupt/invalid legacy notice, `resolve_apk_path_from()` discovering `DualPad-v1.1.0/windows/dualpad-pc.exe` → `../android/DualPad.apk` without `DUALPAD_APK_PATH` while never auto-selecting `*unsigned*.apk`
  - Keyboard extended keys & Arrow/Numpad/`NumpadEnter` distinction, preset validity & zero P2 collision, shared ref-counted ownership, partial `SendInput` failure accounting
  - Network RFC1918 `172.16/12` accuracy, adapter scoring, QR SVG validation
  - Protocol v1.1 golden vectors byte-for-byte match (`docs/fixtures/protocol_v1_1_vectors.json`), tampered MAC, malformed length, and legacy v1.0 detection
  - ViGEmBus `MockVigemManager`, `UnsupportedVigemManager`, and **8 deterministic delayed-worker `QueuedVigemManager` tests** (rapid press/release, 5x quick taps, simultaneous button/trigger combos, analog coalescing during digital transitions, player swap discarding old-generation reports, disconnect preempting queued gameplay reports, queue overflow recovery, shutdown preemption)
  - Session single-use QR invite reuse rejection, legacy warning flag, invalid patch rejection
- Rust integration tests (`tests/integration_v1_1.rs`): **17 passed, 0 failed** (4.73 s)
  - Two independent players, third-device occupied-slot rejection, forced-slot P1 ↔ P2 swap, duplicate/out-of-order rejection, clean disconnect, persistent manual dashboard disconnect (background ping cannot recreate session)
  - Pings never keeping stale input alive, watchdog neutralizing Xbox report + sending stop-rumble `STATUS_EVENT` (`0x82`, `style=0xFF`), phone `STYLE_UPDATE` sync
  - Manual 6-digit pairing → pending approval → PC approve → device key unwrap → Forget Device revokes active session & blocks reconnect
  - Idempotent duplicate `PAIR_REQ` retry cache across QR and Reconnect (constant-time `req_tag` checked) and purge on Forget Device
  - Authoritative manual disconnect persistence across lost UDP notices, automatic reconnect rejection (`ErrManualDisconnect = 8`), user-initiated reconnect recovery, Forget vs temporary Wi-Fi outage, server restart persistence, and independent P2 play during P1 disconnect
  - Sustained rumble refresh (15 s constant motor intensity every 1500 ms, intensity changes, explicit stop + zero idle traffic, bounded 350 ms `test_rumble`, clearing on disconnect/swap/dashboard disable/keyboard switch/unplug, and independent simultaneous 2P vibration)
  - End-to-end `AppState` + delayed `QueuedVigemManager` swap & disconnect never leaking stale reports
  - Shared keyboard mode & Xbox mode-switch release leaving P2 key held
  - ViGEmBus plug-in failure surfacing error without silently switching to keyboard mode
  - Admin `Host` & CSRF rejection, isolated APK listener blocking `/api/info`, gating download when disabled, serving APK when enabled
  - OS-thread rumble callback delivering signed `STATUS_EVENT` (`large=200, small=150, style=0xFF`) without overwriting Xbox style
  - Two-player host-processing & loopback RTT benchmark

### Android Pure-Java Unit Tests (`android/`)
```bash
cd android
mkdir -p build/test
javac --release 11 -encoding UTF-8 \
  -cp "/usr/share/java/junit4.jar:/usr/share/java/hamcrest-core.jar" \
  -d build/test \
  src/com/dualpad/controller/ProtocolV11.java \
  src/com/dualpad/controller/DpadLogic.java \
  src/com/dualpad/controller/MultiTouchState.java \
  src/com/dualpad/controller/MotionSteerLogic.java \
  src/com/dualpad/controller/RumbleLogic.java \
  src/com/dualpad/controller/TxScheduler.java \
  src/com/dualpad/controller/UdpGamepadClient.java \
  test/com/dualpad/controller/DualPadUnitTests.java
java -cp "build/test:/usr/share/java/junit4.jar:/usr/share/java/hamcrest-core.jar" \
  org.junit.runner.JUnitCore com.dualpad.controller.DualPadUnitTests
```
Observed results: **14 passed, 0 failed** (0.137 s). Verified:
- Byte-for-byte cross-language agreement with Python/Rust golden protocol vectors, QR & manual validation, 8-way D-Pad cardinals/diagonals/deadzone, ref-counted multi-touch & toggle reset, reverse-landscape motion steering & calibration, and `TxScheduler` digital-tap preservation with analog coalescing.
- `UdpGamepadClient` pause/resume state machine (`PAUSED` invalidates credentials and resumes with fresh reconnect + neutral report; initial `onResume()` during QR pairing does not clobber active invite; `PAIR_MODE_RECONNECT` uses `deviceKey` and sets `PAIR_FLAG_USER_INITIATED`; lost disconnect notices → stale auto-reconnect (`flags=0`) → unsigned `ErrManualDisconnect` rejected → signed `ErrManualDisconnect` enters `MANUALLY_DISCONNECTED` until `manualReconnect()`; forgotten devices stay `AUTH_FAILED` across pause/resume/manual reconnect; rapid pause/resume & delayed old-session `PAIR_ACK`/`DISCONNECT_NOTICE` cannot corrupt state; deterministic fake `NanoClock` checks for `TxScheduler.poll`, 33 ms refresh, 1200 ms ping + RTT, 8000 ms stale session timeout, and 1 s → 2 s → 4 s reconnect backoff).
- `RumbleLogic` 15 s constant sustained refresh (0 waveform restarts across 10 refreshes), 1 dropped refresh tolerated (< 4 s cutoff), intensity change restarts waveform, explicit stop, and 4 s safety timeout on sustained loss.

### Dashboard & Distribution Security Tests
```bash
node --test pc/tests/dashboard.test.mjs
```
Observed results: **3 passed, 0 failed** (0.36 s). Verified static XSS/bug-fix invariants (`no .innerHTML`, `X-DualPad-Token`, `<img>` QR rendering, `0..45%` deadzone slider + drag guard, disabled Xbox option when ViGEm unavailable, bindable `Delete` + `Unbind`, preserved `outputMode`), live HTTP/WS server enforcement (CSP, 64-hex CSRF token, 403 on missing token & cross-origin, QR SVG content-type, 400 on XSS keyMap & invalid deadzone, deadzone persistence, isolated APK listener, WebSocket initial snapshot), and **extracted `DualPad-v1.1.0/` layout discovery without `DUALPAD_APK_PATH`** (serving matching download bytes, QR SVG, and SHA-256 checksum).

---

## 2. Loopback Benchmark Results

Command:
```bash
cd pc
cargo test --release --locked --test integration_v1_1 benchmark -- --nocapture
```

Measured on `ubuntu-24.04` x86_64 release build (600 simulated 2-player `INPUT_REPORT` packets, 100 loopback `PING`/`PONG` round trips, `MockVigemManager`, no active WS subscribers):
- **Host-side UDP packet processing time** (MAC verify + sequence check + radial deadzone + mock submit):
  - **Median:** `0.6 µs`
  - **p95:** `0.7 µs`
  - *(Note: prior to caching `apk_sha256` and `cached_active_ip` and short-circuiting `broadcast_state()`, debug measured `1086.4 µs` median and release measured `224.0 µs` median / `401.8 µs` p95.)*
- **Loopback UDP `PING`/`PONG` RTT** (excluding Wi-Fi radio):
  - **Median:** `2.1 µs`
  - **p95:** `3.3 µs`

### What These Numbers Do **Not** Measure
Do not confuse loopback host processing with end-to-end gaming latency:
- **Android touch sampling rate** (depends on hardware panel; typically 60–120 Hz) ≠ **network report frequency** (event-driven + ~30 Hz full-state recovery refresh).
- **One-way Wi-Fi latency / RTT** (depends on router, AP contention, power-saving mode, distance) — **pending physical measurement**.
- **Windows ViGEmBus IOCTL & game-engine frame latency** — **pending physical measurement**.
- **Input freshness recovery timeout**: configured at `300 ms` (verified deterministically in `pings_never_keep_stale_input_alive_and_watchdog_neutralizes`).

### Reproducible Hardware Benchmark Procedure
1. Pair Phone 1 & Phone 2 on a 5 GHz private Wi-Fi router next to the Windows PC.
2. Record displayed RTT on both phones and Hz / `dup` / `ooo` counters in the PC dashboard during a 5-minute dual-stick + button session.
3. Monitor `dualpad-pc.exe` CPU, Working Set memory, Handle count, and Thread count in Windows Task Manager / Resource Monitor over 30 minutes.

---

## 3. Manual Hardware Test Matrix (Phase 15 — Pending Physical Devices)

Status for all rows below: **Blocked / Pending physical Windows PC + ViGEmBus + 2 Android devices**.

| Test | Scenario | Checklist | Status |
|------|----------|-----------|--------|
| **A** | Single Android controller | QR pair, all buttons, both sticks, triggers, 8-way D-Pad, screen rotation, PS/Xbox styles, disconnect & reconnect | Pending |
| **B** | Two Android controllers | Pair P1 & P2 independently, simultaneous controls, Swap P1 ↔ P2, disconnect P1 while P2 keeps playing, reconnect P1 | Pending |
| **C** | Keyboard mode | WASD preset, Arrows+Numpad preset, shared key held by both players, extended keys (`Up/Down/Left/Right`, `Delete`, `NumpadEnter`, `RCtrl`, `RAlt`), Num Lock ON and OFF, clean release on disconnect | Pending |
| **D** | Xbox mode (ViGEmBus) | ViGEmBus detection, 2 virtual Xbox 360 pads in `joy.cpl`, independent axes, game rumble start/update/stop, clean unplug with zero ghost devices | Pending |
| **E** | Mixed output modes | P1 Xbox + P2 Keyboard, swap modes live, confirm zero stale outputs | Pending |
| **F** | Racing games (Blur) | Gas, brake, stick steering, gyro steering + `CAL`, reverse landscape flip, boost, long holds, 2P split-screen | Pending |
| **G** | Football games (FIFA/PES) | Movement, sprint, pass, shoot, HOLD vs TOGGLE sprint, multi-touch combos, 2P independent play | Pending |
| **H** | Fighting games | 8-way D-Pad diagonals, rolling motions, rapid button combos, multi-finger simultaneous presses, clean release | Pending |
| **I** | Network reliability | Wi-Fi toggle/drop, latency spike, packet loss, phone screen lock, app backgrounding, PC server restart, manual PC disconnect, authorized reconnect | Pending |
| **J** | 30-min stability run | Simultaneous 2P session monitoring CPU, RAM, handle/thread count, report rate, driver errors, battery behavior | Pending |
