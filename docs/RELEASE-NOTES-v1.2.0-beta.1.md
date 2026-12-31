# DualPad v1.2.0-beta.1 — Release Notes

**Codename:** Multi-Controller & Advanced Gameplay Update  
**Status:** Public Beta Candidate (cloud-validated; physical hardware feedback requested)  
**Baseline:** Upgraded cleanly from DualPad v1.1.0-beta.1 (`b3fb646`)

## Highlights

- **4 Simultaneous Players (Ports 1–4):** Central `MAX_PLAYERS = 4`, independent sessions/workers/statistics/deadzones, arbitrary pairwise swaps & move-to-empty-port, graceful 5th-player rejection.
- **Xbox 360 + DualShock 4 + Keyboard + Disabled per Port:** Native ViGEmBus DS4 report conversion (10-byte ABI verified, Sony VID `0x054C` with PID `0x05C4` on P1/P3 and `0x09CC` on P2/P4 — two supported PIDs, not four unique PIDs, inverted Y-axes, 8-way HAT D-pad, analog triggers, PS/Share/Options, rumble) alongside XInput Xbox 360 and live mode switching.
- **Game Profiles & PES Compatibility Mode:** 9 built-in profiles including one-click **PES Compatibility Mode** (`[xbox, ds4, xbox, ds4]`), up to 32 custom profiles with immutable OS-random IDs (`prof-<16hex>`), full Rename/Duplicate/Save As/Update/Delete/Set Default/Restore Default, import conflict policies (`reject`/`keepBoth`/`overwrite`), and transactional activation (no silent keyboard fallback).
- **4-Player Keyboard Emulation:** 25 configurable controls including right-stick axes with hysteresis, independent D-pad bindings, Guide, `Delete` binding, cross-player conflict warnings, and 4-player ref-counted shared key ownership.
- **Windows Desktop Experience:** Hidden-console release build (`--console` optional), native Win32 system tray, single-instance detection, opt-in `HKCU\Run` startup, live XInput/HID device scanner (6-layer identity model), and consent-gated ViGEmBus setup assistant.
- **Android Gameplay Upgrades:** Analog L2/R2 pressure triggers with gauges, `HOLD`/`TOGGLE`/`TURBO` (5–15 Hz), optional floating left joystick, optional volume-key L1/R1 mapping, API 29+ gesture exclusion, double-back exit guard, and gyro touch override.
- **6-Tab Embedded Dashboard:** Zero `.innerHTML`, strict CSP, CSRF protection, 2×2 color-coded 4-player grid, throttled lightweight telemetry WebSocket events (~30 Hz), sanitized diagnostics log viewer, and responsive layout across 960–1920 px viewports.
- **Sanitized Logging & Redaction:** Pairing codes and secrets redacted from `dualpad.log`, diagnostics export, and CI emulator artifacts (resolving Codex review finding §4.1).

## Known Limitations & Hardware Validation Status

- **Development-signed APK only:** `DualPad.apk` is signed with an ephemeral dev key for beta testing (Android Play Protect warnings expected; uninstall prior dev-signed APK if signature differs). Separate unsigned APK is provided for production signing.
- **Cloud-validated only:** Physical Windows ViGEmBus Xbox 360 / DS4 driver behavior, PES/eFootball game recognition (two DS4 PIDs `0x05C4`/`0x09CC` do **not** guarantee four separate game-recognized devices), Win32 system tray / Explorer restart, `HKCU\Run`, physical multi-finger Android touch/haptics/gyro/camera QR, and real multi-phone Wi-Fi RF conditions have **not** been hardware-tested and await community beta reports.
- **ViGEmBus maintenance status:** Upstream ViGEmBus is retired/archived. DualPad does not bundle or auto-install the driver.
- **No DS4 touchpad/gyro emulation** is claimed or implemented.
