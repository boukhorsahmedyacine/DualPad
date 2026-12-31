# DualPad v1.2.0-beta.1 — 4-Player Authenticated Wi-Fi Android Gamepad for PC

Turn **up to 4 Android phones simultaneously** into **Xbox 360** or **DualShock 4** virtual gamepads on Windows (via **ViGEmBus**) or **keyboard controllers** over Wi-Fi — offline on your local network, with zero cloud services, accounts, analytics, or ads.

> **Status:** Public beta candidate (`v1.2.0-beta.1`). Cloud-validated across Linux, Windows CI compilation/launcher checks, Android API 34 emulator E2E, Playwright, and 4-player soak testing. Physical Windows ViGEmBus / DS4 / PES / multi-phone Wi-Fi hardware validation is pending community feedback.

## Highlights in v1.2.0-beta.1

- **4 Simultaneous Players (Ports 1–4):** Independent sessions, workers, deadzones, trigger thresholds, rumble intensity, arbitrary pairwise swaps & move-to-empty-port, and graceful 5th-player rejection (`All 4 player ports are occupied`).
- **Per-Port Xbox 360 / DualShock 4 / Keyboard / Disabled:** Native ViGEmBus DualShock 4 support (10-byte ABI verified, Sony VID `0x054C` with PID `0x05C4` on P1/P3 and `0x09CC` on P2/P4 — two supported PIDs, not four unique PIDs, inverted Y-axes, 8-way HAT D-pad, analog triggers, PS/Share/Options, rumble) plus live switching.
- **Game Profiles & PES Compatibility Mode:** 9 built-in profiles including one-click **PES Compatibility Mode** (`P1/P3 Xbox 360`, `P2/P4 DualShock 4`), up to 32 custom profiles with immutable OS-random IDs, full Create/Update/Rename/Duplicate/Save As/Delete/Set Default/Restore Default, import conflict policies (`reject`/`keepBoth`/`overwrite`), and transactional activation without silent keyboard fallback.
- **4-Player Keyboard Emulation:** 25 configurable controls (including right stick with hysteresis, independent D-pad, Guide, `Delete`, explicit `Unbind`), cross-player conflict warnings, and 4-player ref-counted shared key ownership.
- **Windows Desktop Experience:** Hidden-console release build (`--console` optional), native Win32 system tray, single-instance guard, opt-in `HKCU\Run` startup, live XInput/HID device scanner (6-layer identity model), and consent-gated ViGEmBus setup assistant (retired upstream driver; never bundled or auto-installed).
- **Android Gameplay Upgrades:** Analog L2/R2 triggers with live pressure gauges, `HOLD`/`TOGGLE`/`TURBO` (5/8/10/12/15 Hz), optional floating left joystick, optional volume-key L1/R1 mapping, API 29+ system gesture exclusion, double-back exit guard, and gyro calibration + touch override.
- **6-Tab Embedded Localhost Dashboard:** Zero `.innerHTML`, strict CSP, CSRF protection, 2×2 color-coded 4-player grid, throttled lightweight telemetry WebSocket updates, sanitized diagnostics log viewer, and responsive layout (`960–1920 px`).
- **Preserved v1.1 Foundation:** HMAC-SHA256 authenticated UDP (`PROTOCOL_VERSION = 0x11`, `QR_URI_VERSION = 2`), single-use QR invites, manual 6-digit pairing with PC approval, persistent manual disconnect, sustained rumble refresh, monotonic timing, and isolated 10-min LAN APK sharing.

## Quick Start

> **No Rust or Android SDK needed!** Download the ready-to-run package from [**GitHub Releases**](https://github.com/boukhorsahmedyacine/DualPad/releases/latest) instead of clicking *Code → Download ZIP*.

1. Download and extract **`DualPad-v1.2.0-Windows-Android.zip`** from [Releases](https://github.com/boukhorsahmedyacine/DualPad/releases/latest) (optionally verify `SHA256SUMS.txt`).
2. Double-click `windows\start.bat` (or `windows\dualpad-pc.exe`). Your browser opens `http://127.0.0.1:3459`.
3. Install `android\DualPad.apk` via USB or **Pair & APK → Wi-Fi APK → Enable 10-Min APK Share**.
4. Pair up to 4 phones via single-use QR or 6-digit manual code with PC approval.
5. **Optional for Xbox 360 / DualShock 4 modes:** Install ViGEmBus v1.22.0 manually or via **Desktop & Diagnostics → ViGEmBus Setup Assistant** (explicit consent + SHA-256 + Authenticode verification).

See [docs/INSTALL-BETA.md](docs/INSTALL-BETA.md) and [docs/RELEASE-NOTES-v1.2.0-beta.1.md](docs/RELEASE-NOTES-v1.2.0-beta.1.md) for full details.

## Firewall Ports (Private Networks Only)

- **UDP `3460`**: Authenticated gamepad protocol (`0x11`).
- **TCP `3461`**: Isolated LAN APK download listener (active only when 10-min share is enabled).
- **TCP `3459`**: Localhost admin dashboard — bound strictly to `127.0.0.1`.

## Documentation

- [Protocol v1.2](docs/protocol-v1.2.md) & [Protocol v1.1](docs/protocol-v1.1.md)
- [Controller Modes (Xbox / DS4 / Keyboard)](docs/controller-modes.md)
- [PES Compatibility Mode](docs/pes-compatibility.md)
- [Game Profiles](docs/profiles.md)
- [Windows Desktop & Device Scanner](docs/windows-desktop.md)
- [Android Controls](docs/android-controls.md)
- [Migration from v1.1](docs/migration-v1.2.md)
- [Security](docs/security.md) · [Testing](docs/testing.md) · [Building](docs/building.md) · [Troubleshooting](docs/troubleshooting.md)
- [v1.2 Verification Matrix](docs/v1.2-verification.md) · [v1.2 Feature Matrix](docs/v1.2-feature-matrix.md)

## Licensing Note

The DualPad v1.2 features in this branch were independently implemented in clean-room fashion on top of our verified v1.1 baseline (`b3fb646`). No external binaries, APKs, driver installers, or signing keys are bundled.
