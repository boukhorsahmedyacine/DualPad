# Changelog

All notable changes to DualPad are documented in this file.

## [1.1.0] — 2026-12-26 ("Stability & Security Update")

### Security
- **Loopback-only admin dashboard**: Bound the settings UI, HTTP API, and WebSocket server strictly to `127.0.0.1` (default port `3459`) with `Host` validation, `Origin` validation, `X-DualPad-Token` CSRF protection (constant-time check), `64 KiB` body limits, and strict Content-Security-Policy headers.
- **Isolated LAN APK distribution**: Moved `DualPad.apk` downloads to a separate LAN HTTP listener (default port `3461`) serving only `/download/DualPad.apk` and `/download/DualPad.apk.sha256`. Sharing is disabled by default and enabled for a 10-minute window from the dashboard.
- **Authenticated device pairing**: Replaced IP-based trust with OS CSPRNG single-use QR invitations (120 s TTL), temporary 6-digit manual pairing codes with explicit PC dashboard approval, per-IP rate limiting, persistent `device_key` reconnects, and Forget Device revocation.
- **Protocol v1.1 (HMAC-SHA256)**: Added 128-bit truncated HMAC-SHA256 authentication on every UDP packet in both directions, constant-time tag checks, client-nonce echoes in `PAIR_ACK`, and strict replay/sequence checks. Unauthenticated v1.0 packets are rejected with an upgrade warning in the dashboard.
- **Stored XSS defense & input validation**: Eliminated all untrusted `innerHTML` assignments in `pc/web/settings.html`, rendered QR codes via `<img>` data URIs after validating `Content-Type: image/svg+xml`, and added strict server-side validation for output modes, styles, deadzones, and keyboard bindings.
- **Android hardening**: Removed `android:usesCleartextTraffic="true"` and set `android:allowBackup="false"` in `AndroidManifest.xml` so paired device keys are not backed up unencrypted.
- **Signing separation**: Removed hardcoded keystore password fallbacks from `build-apk.ps1`. Production signing requires explicit environment credentials; dev-only signing uses an ephemeral key and is clearly labeled.

### Added
- `docs/protocol-v1.1.md` and shared cross-language golden byte vectors at `docs/fixtures/protocol_v1_1_vectors.json`.
- `docs/v1.1-verification.md` tracking requirement status and verification evidence.
- `docs/security.md`, `docs/migration-v1.1.md`, `docs/building.md`, `docs/testing.md`, and `docs/troubleshooting.md`.
- Pure-Java Android modules (`ProtocolV11`, `DpadLogic`, `MultiTouchState`, `MotionSteerLogic`, `TxScheduler`) enabling JVM JUnit 4 tests.
- Automated Rust unit tests, Rust integration tests & loopback benchmarks, Android JUnit 4 tests, and Node dashboard security/API tests.
- `GamepadOutput` abstraction with `UnsupportedVigemManager` (non-Windows builds) and `MockVigemManager` (automated testing).
- `scripts/build-apk.sh` for Linux/CI APK builds and verification.
- GitHub Actions CI workflow (`.github/workflows/ci.yml`) and draft-only release preparation workflow (`.github/workflows/release.yml`).
- Manual 6-digit pairing code UI and Reconnect button in Android `MainActivity`.
- Paired Devices management panel (Disconnect / Forget) and Pending Approvals panel in the PC dashboard.
- Gyro calibration (`CAL`) button in Android Racing layout.

### Changed
- Bumped PC crate version to `1.1.0` and Android `versionName` to `1.1.0` (`versionCode` `2`).
- Moved persistent Windows settings and paired device records to `%LOCALAPPDATA%\DualPad\` (`$XDG_CONFIG_HOME/dualpad` on Unix) with schema v2 and atomic `.tmp`-then-rename writes off gameplay mutexes.
- Switched analog stick deadzones to scaled radial deadzones (`0..=45%`) for smooth response without cross-axis snapping.
- Replaced per-player keyboard tracking with a ref-counted `SharedKeyboardState` and pre-compiled `[Option<KeyBinding>; 16]` key maps (zero steady-state heap allocations).
- Removed prebuilt `dualpad-pc.exe` and `DualPad.apk` from Git source tracking in favor of release packaging under `dist/DualPad-v1.1.0/`.
- Updated `README.md` and dashboard text to remove unverified latency claims (`<3 ms`, `120 Hz` networking).

### Fixed
- **Extended Windows keyboard keys**: Used `MAPVK_VK_TO_VSC_EX` and `KEYEVENTF_EXTENDEDKEY` on both key-down and key-up so arrows no longer collide with Numpad 2/4/6/8 and `NumpadEnter` is distinct from `Enter`.
- **Shared key release clobbering**: Releasing a key held by both players keeps it pressed until the second player releases it.
- **Partial `SendInput` accounting**: Failed or partial injections no longer record uncommitted keys as pressed.
- **Stuck buttons & lost releases**: Added `u32` sequence numbers, duplicate/out-of-order rejection, ~30 Hz full-state refresh snapshots, and independent 300 ms input freshness recovery (pings never keep stale input alive).
- **Android TX congestion**: Replaced plain `LinkedBlockingQueue` drop-oldest with `TxScheduler` (priority control/neutral frames, bounded digital FIFO preserving quick taps, coalesced analog slot).
- **Swap P1 ↔ P2 & ghost ViGEm controllers**: PC owns authoritative slot assignment via `session_id`; swapping neutralizes outputs, updates both phones, and cannot be undone by subsequent packets. Centralized slot cleanup prevents ghost virtual controllers.
- **Persistent dashboard disconnect**: Revokes the session and sends signed `DISCONNECT_NOTICE(MANUAL_DISCONNECT)` so old background pings cannot recreate the session.
- **Blocking ViGEmBus IOCTLs & resource handling**: Moved Windows plug-in/wait/report/unplug operations onto dedicated per-slot worker threads with report coalescing, reused manual-reset `OVERLAPPED` events, aligned `SetupAPI` buffers, and added cancellable rumble thread shutdown (`CancelIoEx` + join).
- **Driver error visibility**: Surfaced driver errors in the dashboard without silently switching active Xbox players to keyboard mode.
- **Android multi-touch & 8-way D-Pad**: Added single-thumb 8-way diagonal rolling and reference-counted multi-finger button ownership.
- **Android layout switch & lifecycle safety**: Reset sticks, buttons, toggles, gyro, and emit neutral before cycling layouts, entering Edit Mode, pausing, or handling `ACTION_CANCEL`.
- **Motion steering & haptics**: Added display-rotation-aware steering (`ROTATION_90`/`ROTATION_270`), lifecycle-gated accelerometer registration, sustained game rumble with explicit stop and 4 s safety timeout, and separation from local touch haptics.
- **Bidirectional PS/Xbox style sync**: Routine status/rumble events send `style_update = 0xFF` (unchanged); phone toggles send `STYLE_UPDATE (0x05)`.
- **Dashboard bugs**: Synced deadzone slider from server without interrupting drag, preserved `outputMode` when saving key mappings, disabled unsupported Xbox option when ViGEmBus is absent, allowed binding `Delete` with a separate `Unbind` button, and added WebSocket `Lagged` snapshot resynchronization.
- **QR scanner lifecycle**: Moved Camera2 open/close to `onResume`/`onPause`, restricted ZXing to `QR_CODE`, preserved preview aspect ratio, and delivered activity results on the UI thread.
- **Build scripts**: Hardened `start.bat` and `build-apk.ps1` to validate tools, handle spaces in paths, check exit codes, and never launch stale binaries.
- **RC stabilization — Android pause/resume & monotonic timing**: Added explicit `ConnState.PAUSED`, synchronized state/session transitions under `stateLock`, enforced `echoNonce` verification on all `PAIR_ACK` statuses, ensured forgotten devices stay `AUTH_FAILED` across `resumeSession()`, fixed initial `onResume()` during QR/manual pairing and `PAIR_MODE_RECONNECT` key loading, scoped saved `device_key` to `(paired_host, paired_port)`, reset inputs on `onResume()`, and replaced all `System.currentTimeMillis()` timing in `TxScheduler` and `UdpGamepadClient` with monotonic `NanoClock` (`System.nanoTime()`).
- **RC stabilization — Generation-aware ViGEm worker queue**: Replaced `latest_report` overwrite with portable `QueuedVigemManager<B: SlotBackend>` using bounded digital FIFO queues (preserving rapid taps/releases and button combos), coalesced analog slots, generation ownership, and preemption for neutralize/unplug/shutdown.
- **RC stabilization — Idempotent pairing retry & persistence**: Extended constant-time `req_tag`-checked `approved_cache` across QR, manual, and reconnect modes (purged on disconnect/forget), added `File::sync_all()` before atomic rename, added cwd fallback for legacy `dualpad_settings.json`, surfaced corrupt/unreadable legacy migration notices, and auto-refreshed QR invites on adapter change.
- **RC stabilization — Packaging & CI**: Added `scripts/package-dist.sh` producing `dist/DualPad-v1.1.0/` (`windows/{dualpad-pc.exe,start.bat}`, dev-signed `android/DualPad.apk`, `docs/`, `SHA256SUMS.txt`) with unsigned APKs separated under `dist/unsigned/`; hardened `resolve_apk_path()` to discover sibling `../android/DualPad.apk` without `DUALPAD_APK_PATH` and skip `*unsigned*.apk` automatically; fixed a Windows `cmd.exe` syntax bug in `start.bat` (unescaped `)` inside an `if (...)` block, LF line endings, and non-ASCII title character) caught by the new no-Rust CI smoke test; added `.gitattributes` enforcing CRLF for `*.bat` and LF for `*.sh`; updated CI with flat Windows artifact staging, no-Rust `start.bat` smoke test, `UdpGamepadClient` JUnit tests, and `package-verify` job.
- **RC stabilization — Authoritative manual disconnect persistence**: Added `manuallyDisconnected` (`#[serde(default)]`) to `PairedDeviceRecord` in `dualpad_devices.json`, `PAIR_FLAG_USER_INITIATED (0x01)` on `PAIR_REQ.flags`, and HMAC-authenticated `PairStatus::ErrManualDisconnect (8)` on `PAIR_ACK`. Manual dashboard disconnects now survive lost UDP `DISCONNECT_NOTICE` packets and PC restarts; automatic background reconnects (`flags=0`) are rejected with a signed error while intentional user reconnects (`PAIR_FLAG_USER_INITIATED`) restore connectivity, Forget Device still deletes credentials permanently, and temporary Wi-Fi outages recover automatically.
- **RC stabilization — Sustained rumble refresh & waveform stability**: Retained active game motor intensities per slot on the PC, emitted signed `STATUS_EVENT` refreshes every `1500 ms` inside `tick_watchdog` (tolerating a dropped refresh within Android's `4000 ms` safety cutoff, zero idle traffic), kept dashboard `test_rumble` bounded (`350 ms`) and independent from game rumble, cleared rumble immediately on disconnect/swap/stale/disable/keyboard-switch/unplug, guarded Windows ViGEm rumble callbacks with `rumble_plugged`, and extracted pure-Java `RumbleLogic` so unchanged periodic refreshes extend the timeout without restarting the vibrator waveform.

### Performance
- Loopback host-processing and RTT benchmarks are measured automatically in `pc/tests/integration_v1_1.rs` (see `docs/testing.md` for actual results).

### Compatibility
- DualPad v1.1.0 is **not wire-compatible** with DualPad v1.0. Update both `dualpad-pc.exe` and `DualPad.apk` together. Legacy v1.0 `dualpad_settings.json` files migrate automatically without modifying the original file.

### Known Limitations
- Physical Windows + ViGEmBus + dual Android phone hardware tests (Phase 15 matrix) and real Wi-Fi RF latency measurements have not yet been executed in this Linux CI/dev sandbox.
- `dist/DualPad-v1.1.0/android/DualPad.apk` is **development-signed** with an ephemeral key for RC testing only; production release signing must use `dist/unsigned/DualPad-v1.1.0-unsigned.apk` with the maintainer's private keystore.
