# DualPad v1.1.0-beta.1 Testing & Benchmarks

## 1. Automated Test Suite

All automated suites below run without physical Windows drivers or physical Android devices.

### Rust PC Hub (`pc/`)
```bash
cd pc
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked
cargo build --release --locked
```

Observed results (`v1.1.0-beta.1`):
- `cargo fmt --check`: **PASS**
- `cargo clippy --locked --all-targets -- -D warnings` (Linux & `x86_64-pc-windows-gnu`): **PASS** (0 warnings)
- Rust unit tests (`src/lib.rs`): **31 passed, 0 failed** on Linux (0.09 s); **+2 `#[cfg(windows)]` keyboard tests** run on Windows CI (`windows_map_virtual_key_and_extended_flags_are_distinct`, `windows_send_input_executes_without_panic_and_reports_result`)
  - Scaled radial deadzones (center, boundary smoothness, ±32767/-32768 extremes, diagonals, circular sweep isotropy, clamping)
  - Config validation, legacy migration (preserving original file, omitting `l3`/`r3`), corrupt JSON backup/recovery, corrupt/invalid legacy notice, `resolve_apk_path_from()` discovering `DualPad-v1.1.0-beta.1/windows/dualpad-pc.exe` → `../android/DualPad.apk` without `DUALPAD_APK_PATH` while never auto-selecting `*unsigned*.apk`
  - Keyboard extended keys & Arrow/Numpad/`NumpadEnter` distinction, preset validity & zero P2 collision, shared ref-counted ownership, partial `SendInput` failure accounting, and Windows-only `build_win_input` (`MapVirtualKeyW` + `KEYEVENTF_EXTENDEDKEY` down/up) + `SendInput` error reporting
  - Network RFC1918 `172.16/12` accuracy, adapter scoring, QR SVG validation
  - Protocol v1.1 golden vectors byte-for-byte match (`docs/fixtures/protocol_v1_1_vectors.json`), tampered MAC, malformed length, and legacy v1.0 detection
  - ViGEmBus `MockVigemManager`, `UnsupportedVigemManager`, and **8 deterministic delayed-worker `QueuedVigemManager` tests** (rapid press/release, 5x quick taps, simultaneous button/trigger combos, analog coalescing during digital transitions, player swap discarding old-generation reports, disconnect preempting queued gameplay reports, queue overflow recovery, shutdown preemption)
  - Session single-use QR invite reuse rejection, legacy warning flag, invalid patch rejection
- Rust integration tests (`tests/integration_v1_1.rs`): **17 passed, 0 failed** (4.63 s)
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
- Rust stress & regression suite (`tests/stress_and_regression.rs`): **3 passed, 0 failed** (0.08 s)
  - Mock ViGEmBus startup unavailability, runtime plug failure + recovery, mid-gameplay submit failure clearing active rumble + recovery
  - 50-cycle rapid connect/disconnect/swap stress with intruder probes & rumble leaving zero ghost virtual controllers
  - Unified v1.1 regression suite (legacy v1.0 rejection, shared keyboard refcount, stale input recovery unaffected by pings, persistent manual disconnect)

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
Observed results: **14 passed, 0 failed** (0.135 s). Verified:
- Byte-for-byte cross-language agreement with Python/Rust golden protocol vectors, QR & manual validation, 8-way D-Pad cardinals/diagonals/deadzone, ref-counted multi-touch & toggle reset, reverse-landscape motion steering & calibration, and `TxScheduler` digital-tap preservation with analog coalescing.
- `UdpGamepadClient` pause/resume state machine (`PAUSED` invalidates credentials and resumes with fresh reconnect + neutral report; initial `onResume()` during QR pairing does not clobber active invite; `PAIR_MODE_RECONNECT` uses `deviceKey`, sends `prefSlot=0` (`Auto`) after swaps, and sets `PAIR_FLAG_USER_INITIATED`; lost disconnect notices → stale auto-reconnect (`flags=0`) → unsigned `ErrManualDisconnect` rejected → signed `ErrManualDisconnect` enters `MANUALLY_DISCONNECTED` until `manualReconnect()`; forgotten devices stay `AUTH_FAILED` across pause/resume/manual reconnect; rapid pause/resume & delayed old-session `PAIR_ACK`/`DISCONNECT_NOTICE` cannot corrupt state; deterministic fake `NanoClock` checks for `TxScheduler.poll`, 33 ms refresh, 1200 ms ping + RTT, 8000 ms stale session timeout, and 1 s → 2 s → 4 s reconnect backoff).
- `RumbleLogic` 15 s constant sustained refresh (0 waveform restarts across 10 refreshes), 1 dropped refresh tolerated (< 4 s cutoff), intensity change restarts waveform, explicit stop, and 4 s safety timeout on sustained loss.

### Real Java-to-Rust Protocol v1.1 E2E (`JavaToRustE2ETest.java`)
```bash
DUALPAD_PC_BIN="$PWD/pc/target/debug/dualpad-pc" \
  java -cp "android/build/test:/usr/share/java/junit4.jar:/usr/share/java/hamcrest-core.jar" \
  org.junit.runner.JUnitCore com.dualpad.controller.JavaToRustE2ETest
```
Observed results: **3 passed, 0 failed** (10.88 s).
- Two real `UdpGamepadClient` instances pairing (P1 QR, P2 manual + PC approve), simultaneous inputs + RTT ping, bidirectional style sync, P1 ↔ P2 swap, test vibration (`/api/players/1/rumble` start & auto-stop), manual disconnect leaving P2 live, **swapped-player `manualReconnect()`** (caught and fixed `prefSlot=0` bug), and Forget Device.
- Seeded UDP impairment proxy (`Random(42L)`): 15% loss + 15% duplication + 10–35 ms jitter/reordering recovering cleanly to neutral, 1.5 s full outage triggering `inputStale` and recovery, and targeted drop of all `DISCONNECT_NOTICE` (`0x84`) packets proving manual disconnect persistence until intentional user reconnect.
- 15 rapid swaps + 3 disconnect/reconnect cycles per player over real UDP (staying within the 10-per-60s pairing rate limit).

### Dashboard, Playwright E2E & Distribution Security Tests
```bash
node --test pc/tests/dashboard.test.mjs
python3 scripts/playwright_dashboard_test.py --bin pc/target/debug/dualpad-pc --expected-version 1.1.0-beta.1
```
Observed results:
- `node --test pc/tests/dashboard.test.mjs`: **3 passed, 0 failed** (1.50 s). Verified static XSS/bug-fix invariants, live HTTP/WS server enforcement, and extracted `DualPad-v1.1.0-beta.1/` discovery without `DUALPAD_APK_PATH`.
- `scripts/playwright_dashboard_test.py` (headless Chromium): **PASS** (0 console errors, 0 page errors). Verified CSP-safe UI interactions (`expect()` assertions), `1.1.0-beta.1` badge, `Keyboard Only`, disabled Xbox option, deadzone `28%` reload persistence, Keyboard Customizer capturing `Delete` + `Unbind` while preserving `outputMode`, QR `<img>` rendering, live WS manual approval + `.vbtn.on` + browser `Disconnect` (`Manually disconnected`), and APK Share QR + SHA-256 download match.

### Simulated Two-Player Soak & Resource Monitor (`scripts/soak_test.py`)
```bash
python3 scripts/soak_test.py --bin pc/target/debug/dualpad-pc --duration-secs 60 --report /tmp/soak-local-60s.json
```
- **Local 60 s debug smoke test:** **PASS** — `7,132` input reports (3,539 P1 + 3,593 P2), `116` RTT pings answered, `1,957` WS state messages, cycles: 2 swaps / 4 style toggles / 2 stale pauses / 2 test rumbles / 2 reconnect cycles, RSS `7,772 → 8,044 KiB (+272 KiB)`, FDs `13 → 13 (delta 0)`, threads `6 → 6 (delta 0)`, CPU `3.3% median / 3.4% max`. *(Note: `soak_test.py` polls UDP once per `1/60 s` loop tick, so its reported client RTT of ~16.8 ms reflects the Python polling interval rather than server latency.)*
- **Cloud 30 min release soak test:** Executed via `.github/workflows/soak.yml` (`workflow_dispatch`, `duration_secs=1800`).

### Android Emulator E2E & Windows Clean-Extract CI
- **Android API 34 KVM emulator E2E:** Executed in `.github/workflows/cloud-validation.yml` (`scripts/android-emulator-e2e.sh`) — installs dev-signed `DualPad.apk`, verifies `uiautomator` controls, pairs manually to `10.0.2.2`, approves via HTTP API, checks touch `packetsPerSec > 0`, tests `KEYCODE_HOME` pause, resumes via launcher intent, waits 12 s after PC manual disconnect to confirm persistence, and greps `logcat` for `FATAL EXCEPTION`/`ANR`.
- **Windows clean ZIP extraction:** Executed in `windows-clean-extract-verify` (`.github/workflows/ci.yml`) on `windows-2022` — verifies `.zip.sha256`, extracts to a path with spaces, verifies every `SHA256SUMS.txt` entry, strips Rust from `PATH`, launches `windows\start.bat`, checks `/api/info` (`1.1.0-beta.1`, `apkAvailable=true`), enables APK share, downloads `DualPad.apk`, and confirms SHA-256 match.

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

## v1.2.0-beta.1 Automated Test Suite (Post-Stabilization)

- **Rust (`pc/`):**
  - Default (`cargo test --locked --all-targets`): **74 passed** on Linux (47 unit + 17 `integration_v1_1` + 7 `integration_v1_2` + 3 `stress_and_regression`), including `custom_profile_id_dedup_on_migration`, `profile_ids_unicode_coexistence_crud_and_import_policies`, and `transactional_profile_apply_diff_no_fallback_and_rollbacks`.
  - Test harness (`cargo test --locked --features test-harness --all-targets`): **75 passed** on Linux (+`observable_mock_vigem_four_ds4_pids_and_async_worker_rollback`, covering all 4 logical DS4 allocations using Sony PIDs `0x05C4` on P1/P3 and `0x09CC` on P2/P4 plus async worker rollback via `wait_slot_settled`).
  - Windows CI additionally executes the 2 `#[cfg(windows)]` keyboard tests and verifies production `dualpad-pc.exe` returns `404` on `/api/test/telemetry`.
- **Android pure-Java:** **26 JUnit 4 tests** (`DualPadUnitTests`) — 21 baseline tests plus 5 new tests for volume keys (press/release/repeat ignore), analog L2/R2 pressure curve, floating left stick activation/drag/recenter, turbo transitions/stop on release, and toggle/layout reset neutralization.
- **Real Java-to-Rust E2E:** **4 JUnit tests** (`JavaToRustE2ETest`) passing against both `dualpad-test-harness` (real mixed Xbox/DS4 `pes-compat` switching with `ds4ProductId=0x09CC`) and production `dualpad-pc` (explicit `409` rejection with no silent fallback).
- **Dashboard & Playwright:** **3 Node tests** (`node --test pc/tests/dashboard.test.mjs`, including `PRESET_MAPS[1..4]` zero overlap, `PES 2026`/`PES-2026` coexistence, and `/api/test/telemetry` `404`) + headless Chromium E2E across all 6 tabs, 4 viewports (`960x700`–`1920x1080`), profile rename/duplicate/default/restore, PES `409` banner, live ~50 Hz telemetry non-disruption (`#p-dz-1`, `#prof-name`, `.km-key-btn.capturing`), and 6 sanitized PNG screenshots.
- **Controlled Resource Benchmark (`scripts/benchmark_perf.py`, 8 s/case, release):** Compared against unmodified `a0c1a23`, `four_players_60hz_ws` dropped from **11.12% → 1.00% CPU (−91.0%)** and **4,832.39 → 64.82 KiB/s WS (−98.7%)**, with Thread Δ0 and FD Δ0 across all 10 cases.
- **Mixed-Output 4-Player Soak Test (`scripts/soak_test.py --require-mixed-backend` + `scripts/test_soak_monitor.py`):** Launches the isolated `dualpad-test-harness` (`P1=xbox`, `P2=ds4(0x09CC)`, `P3=keyboard`, `P4=alternating xbox/ds4`) across 4 separated phases:
  1. **Phase 1 — Initial correctness checkpoints (14/14):** port delivery, isolation, Xbox map, DS4 hat/axis inversion, trigger range, dup/OOO rejection, stale-input neutralization under pings, lost-release recovery, shared `Space` refcount, rumble routing/cancel, swap gen bump, profile switch without fallback, manual disconnect persistence, P4 Xbox↔DS4 alternation.
  2. **Phase 2 — Fresh post-checkpoint baseline + continuous ~10 s monitoring (`ContinuousCorrectnessMonitor`):** samples accepted input progress, expected backend output progress (`xbox`/`ds4`/`keyboard`), DS4 PID (`0x09CC` on P2/P4), silent keyboard fallback, unexpected disconnect / failed reconnect, stale `activeGeneration < outputGen`, persistent queue growth, queue overflow, ghost virtual controllers, and stuck keys/buttons, with bounded grace periods around verified swaps (identity + gen + fresh progress), P4 mode transitions, and manual disconnect/reject(`8`)/reconnect cycles.
  3. **Phase 3 — Final functional correctness checks (4/4, pre-cleanup):** post-soak port delivery/isolation, Xbox/DS4 mapping & triggers, neutral state / zero stuck keys, and rumble routing/cancel.
  4. **Phase 4 — Final cleanup verification:** disconnects all players and confirms 0 connected, 0 ghost virtual controllers, 0 stuck OS/refcount keyboard keys, and 0 non-neutral reports.
  - **Regression suite (`scripts/test_soak_monitor.py`):** **13 stdlib `unittest` tests** deterministically verifying healthy operation, frozen accepted input, frozen Xbox/DS4/KB output, wrong backend/PID/keyboard fallback, legitimate counter resets (and post-reset freezes), intentional disconnect + ghost detection, successful/failed reconnect, generation replacement & stale generation, mid-run controller freeze despite large cumulative counters, unchanged/neutral zero-false-positive behavior, persistent queue growth, queue overflow, unexpected disconnect, and stuck keyboard keys. Local 60 s continuous smoke passed (`6/6` windows, `14/14` initial, `4/4` final, cleanup pass, `15,830` timed reports, `0` overflows, `0` failures). Note: `.github/workflows/soak.yml` declares `name: Four-Player Soak Test (30 min)`, while GitHub's workflow API returns the cached name `"Two-Player Soak Test (30 min)"` because `soak.yml` is not yet on `origin/main`.
- **Android Emulator E2E (`scripts/android-emulator-e2e.sh`):** **15-step** API 34 KVM script driven against `dualpad-test-harness` using dynamic `GamepadView` `contentDescription` bounds (no hardcoded gameplay coordinates, no `|| true` on mandatory `adb` actions) verifying face button A, LS/RS + recenter, analog L2/R2 partial/full/release, Volume Up/Down → R1/L1, Edit Mode, floating stick, Toggle B, Turbo X, layout cycle, single-Back guard, relaunch persistence (`outputGen` advance), HOME pause neutralization, resume reconnect, 12 s manual disconnect persistence, zero crash/ANR, and redacted logs/UI dumps.

> **Hardware validation boundary:** Mock workers (`dualpad-test-harness`), compilation checks, and Android emulator tests verify protocol, state-machine, and conversion logic only. Physical Windows ViGEmBus v1.22.0 enumeration, real PES/FIFA game recognition, Windows Explorer tray/startup behavior, Wi-Fi RF performance, multi-phone touch ergonomics, sensor accuracy, and physical vibration remain **pending community hardware validation**.
