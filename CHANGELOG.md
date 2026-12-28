# Changelog

All notable changes to DualPad are documented in this file.

## [1.2.0-beta.1] — 2026-12-28 ("Multi-Controller & Advanced Gameplay Update")

### Added
- **Four-player architecture (`MAX_PLAYERS = 4`):** Independent sessions, output workers, packet stats, deadzones, trigger thresholds, rumble intensity, arbitrary pairwise swaps & move-to-empty-port (`POST /api/swap {from, to}`), and graceful 5th-player rejection (`All 4 player ports are occupied`).
- **DualShock 4 virtual controller support (`ds4`):** Native ViGEmBus DS4 report conversion (10-byte `Ds4Report` ABI assertions, Y-axis inversion, 8-way HAT D-pad, analog triggers, PS/Share/Options, rumble) alongside Xbox 360, Keyboard, and Disabled per port with live switching.
- **Game Profiles & PES Compatibility Mode:** 9 built-in profiles including one-click `pes-compat` (`[xbox, ds4, xbox, ds4]`), plus up to 32 custom profiles with save/delete/export and 64 KiB validated JSON import.
- **25-control 4-player keyboard emulation:** Right-stick axes with hysteresis, independent D-pad bindings, Guide, `Delete` binding, cross-player conflict detection, P3/P4 default presets, and 4-player ref-counted shared key ownership.
- **Windows desktop experience:** Hidden-console release build (`--console` / `DUALPAD_CONSOLE=1` opt-in), native Win32 system tray (`Shell_NotifyIconW`, `TaskbarCreated` recovery), single-instance guard (`/api/info` `"app": "DualPad"`), opt-in `HKCU\Run` startup, live XInput/HID device scanner, and explicit-consent ViGEmBus v1.22.0 setup assistant (retired project notice, SHA-256 + Authenticode verification, no bundled driver).
- **Sanitized diagnostics ring buffer & log file** (`pc/src/diagnostics.rs`) redacting pairing codes, `k=` QR keys, and 32/64-hex secrets across all non-alphanumeric delimiters.
- **Android v1.2 gameplay modules (pure Java 11):** `AnalogTriggerLogic` (0..255 L2/R2 gauges + Analog/Digital toggle), `ButtonModeLogic` (`HOLD`/`TOGGLE`/`TURBO` 5/8/10/12/15 Hz with legacy `_t` migration), `FloatingStickLogic`, `VolumeKeyLogic` (optional L1/R1 OR-merged with touch), `BackGuardLogic` (API < 33 + API 33+ `OnBackInvokedCallback`), API 29+ `setSystemGestureExclusionRects` (≤ 200 dp/edge), and gyro touch override.
- **6-tab responsive dashboard (`pc/web/settings.html`):** Zero `.innerHTML`, strict CSP, 2×2 color-coded 4P grid (P1 Blue / P2 Green / P3 Orange / P4 Purple), plus Game Profiles, Windows Devices, 25-key mapper, Desktop/ViGEmBus assistant, and Diagnostics viewer.
- **New docs & templates:** `protocol-v1.2.md`, `controller-modes.md`, `pes-compatibility.md`, `profiles.md`, `windows-desktop.md`, `android-controls.md`, `migration-v1.2.md`, `RELEASE-NOTES-v1.2.0-beta.1.md`, updated `INSTALL-BETA.md`, and `.github/ISSUE_TEMPLATE/{bug_report,hardware_compatibility}.yml`.
- **Expanded cloud automation:** `pc/tests/integration_v1_2.rs`, 7 new Android JUnit tests (21 total), 4-player `JavaToRustE2ETest` + impairment matrix, 4-player `soak_test.py` (JSON + Markdown), Playwright 6-tab / 4-viewport responsive test with sanitized screenshots, 10-step emulator E2E script, and `package-dist.sh --full-beta` producing all 9 release artifacts.

### Fixed
- **Credential redaction in CI emulator logs (Codex §4.1):** Removed direct pairing-code echo from `scripts/android-emulator-e2e.sh`, added file/directory redaction before upload, and added final leak `grep` assertions.
- **Non-blocking device scanner & watchdog:** Moved Windows device scans off `state_payload()` and async request handlers via `cached_windows_devices()` + `trigger_async_device_scan()`, and refactored `tick_watchdog()` into a single index loop so expiring slot 0 never skips slots 1–3.
- **Diagnostics hex redaction:** Tightened `sanitize_message()` to split on any non-alphanumeric delimiter so `hex=<secret>`, `token:<secret>`, and JSON-quoted secrets are always redacted.
- **Windows GNU lints & launcher:** Added `Win32_System_LibraryLoader`, resolved Windows Clippy lints in `desktop.rs`/`vigem.rs`, and fixed `start.bat` `:run_wait` pipe attachment under `NO_WINDOW=1`.
- **Profile ID collisions & incomplete CRUD (Codex §3–§4):** Switched custom profiles to immutable OS-random IDs (`prof-<16hex>`) independent of display name so `"PES 2026"`, `"PES-2026"`, duplicates, punctuation, and Arabic/French Unicode names coexist safely; added config migration deduplication; separated Create/Save As/Update/Rename/Duplicate/Delete/Set Default/Restore Default/Import with conflict policies (`reject`/`keepBoth`/`overwrite`).
- **Transactional profile activation (Codex §4):** Preflighted ViGEmBus availability before mutating any port (virtual profiles return explicit `409 Conflict` instead of silently persisting keyboard fallback; only `default` adapts when ViGEm is absent), diffed per port so unchanged ports keep controllers/generations/rumble/keyboard intact, awaited async worker settlement (`wait_slot_settled`), and rolled back on controller or persistence errors.
- **DS4 PID & 6-layer identity accuracy (Codex §5):** Corrected docs, profile descriptions, and dashboard copy to state that ViGEmBus uses two supported Sony wired DS4 PIDs (`0x05C4` on P1/P3 and `0x09CC` on P2/P4), not four unique PIDs, and documented the 6-layer identity model honestly.
- **Dashboard WebSocket & DOM efficiency (Codex §7):** Switched high-frequency input/watchdog/rumble broadcasts to throttled lightweight `telemetry` events (~30 Hz), updated player meta tags in place without `clearEl()`, added dirty-check signatures across dashboard panels, cached built-in profiles/conflicts/startup status, and synced `PRESET_MAPS[1..4]` with `pc/src/keyboard.rs`.
- **Feature-gated observable test harness (Codex §1, §2, §6):** Added `dualpad-test-harness` (`--features test-harness`, excluded from production `dualpad-pc`) with `ObservableMockVigem` and `ObservableKeyboardBackend` to validate real mixed Xbox/DS4/keyboard output during 30-min soak tests and Android emulator E2E gameplay assertions.

### Changed
- Bumped version to `1.2.0-beta.1` (`pc/Cargo.toml`, `AndroidManifest.xml` `versionCode="3"`, `MainActivity.java`, packaging scripts, and CI/release workflows) while keeping `PROTOCOL_VERSION = 0x11`, `QR_URI_VERSION = 2`, and `package="com.dualpad.controller"`.
- Settings persistence bumped to `SETTINGS_SCHEMA_VERSION = 3` with automatic backup (`.v2.bak`) and migration from v1.0/v1.1 2-player configs.

## [1.1.0-beta.1] — 2026-12-28 (Public Beta & Cloud-First Validation)

### Added
- **End-to-end Java-to-Rust Protocol v1.1 tests** (`android/test/com/dualpad/controller/JavaToRustE2ETest.java`) spawning live `dualpad-pc`, driving real `UdpGamepadClient` instances over UDP, and injecting seeded packet loss, duplication, jitter/reordering, blackout outages, and targeted `DISCONNECT_NOTICE` drops.
- **Headless Chromium Playwright dashboard E2E** (`scripts/playwright_dashboard_test.py`) validating CSP-safe UI interactions, deadzone reload persistence, Keyboard Customizer (`Delete` + `Unbind` + preserved `outputMode`), QR `<img>` rendering, live WebSocket manual approval & button highlight, browser `Disconnect` persistence, and APK Share download SHA-256 verification.
- **Two-player soak test & resource monitor** (`scripts/soak_test.py` + `.github/workflows/soak.yml`) running 60 Hz dual HMAC-SHA256 controllers, matched pings, RFC 6455 WS subscriber, periodic swaps/style toggles/stale pauses/test vibration/manual disconnect+reconnect cycles, and `/proc/<pid>` RSS/FD/thread/CPU telemetry.
- **Android API 34 KVM emulator E2E workflow** (`.github/workflows/cloud-validation.yml` + `scripts/android-emulator-e2e.sh`) exercising APK install, `uiautomator` manual pairing against `10.0.2.2`, live touch reports, HOME pause, resume reconnect, 12 s manual disconnect persistence, and crash/ANR logcat checks.
- **Stress & regression Rust suite** (`pc/tests/stress_and_regression.rs`): 50-cycle connect/disconnect/swap stress, mock ViGEmBus failure/recovery lifecycle, and unified v1.1 regression checks.
- **Windows keyboard scan-code tests** (`pc/src/keyboard.rs` `#[cfg(windows)]` `build_win_input`) validating `MapVirtualKeyW`, `KEYEVENTF_EXTENDEDKEY` on down & up for Arrow/Numpad/Enter/Ctrl/Alt/Nav/NumpadDivide, and `SendInput` error reporting.
- **Windows clean-extract CI job** (`windows-clean-extract-verify` in `.github/workflows/ci.yml`) verifying `DualPad-v1.1.0-beta.1.zip` checksum, extracting into a path containing spaces, verifying `SHA256SUMS.txt`, launching `start.bat` without Rust on `PATH`, and downloading `DualPad.apk` with matching SHA-256.
- **Public beta docs & templates**: `docs/INSTALL-BETA.md`, `docs/RELEASE-NOTES-v1.1.0-beta.1.md`, and `.github/ISSUE_TEMPLATE/{bug_report.yml,hardware_compatibility.yml,config.yml}`.

### Changed
- Bumped pre-release beta version to `1.1.0-beta.1` (`pc/Cargo.toml`, `AndroidManifest.xml` keeping `package="com.dualpad.controller"` and `versionCode="2"`, `MainActivity.java`, `scripts/build-apk.sh`, `build-apk.ps1`, `scripts/package-dist.sh`, and CI/release workflows).
- `scripts/package-dist.sh` now builds `dist/DualPad-v1.1.0-beta.1.zip` + `.sha256` by default alongside the extracted bundle and separate `dist/unsigned/DualPad-v1.1.0-beta.1-unsigned.apk`.
- Added accessibility/UI test `contentDescription` labels on `MainActivity` controls.

### Fixed
- **Swapped-player reconnect slot bug** (caught by `JavaToRustE2ETest`): `UdpGamepadClient.initiatePairingLocked()` now sends `prefSlot = 0` (`Auto`) on `PAIR_MODE_RECONNECT` instead of `initialConfig.prefSlot`, preventing a device originally paired as Player 1 and swapped to Player 2 from failing to reconnect with `STATUS_ERR_SLOT_OCCUPIED` while Player 2 occupies Player 1.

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
