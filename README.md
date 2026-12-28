# DualPad v1.1.0 — 2-Player Authenticated Wi-Fi Android Gamepad for PC

Turn **1 or 2 Android phones simultaneously** into real **Xbox 360 gamepads** on Windows (via **ViGEmBus**) or **keyboard controllers** over Wi-Fi, with authenticated UDP v1.1 framing, single-use QR pairing, manual 6-digit pairing with PC approval, and full **PlayStation (`△ ○ × □`) ↔ Xbox (`Y B A X`)** toggle.

Built for **2-player split-screen racing (Blur)**, **FIFA / PES**, **fighting games**, and **keyboard/emulator games** — offline on your local network, with no cloud services, accounts, analytics, or ads.

---

## What's New in v1.1.0 ("Stability & Security Update")
- **Security**: Loopback-only admin dashboard (`127.0.0.1:3459`) with CSRF tokens and `Host`/`Origin` validation; isolated, time-limited LAN APK sharing (`port 3461`, disabled by default); single-use QR invites; 6-digit manual pairing with PC approval; HMAC-SHA256 authenticated UDP protocol v1.1; XSS-safe DOM rendering.
- **Input Reliability**: Sequence-numbered reports with duplicate/out-of-order rejection, ~30 Hz full-state recovery snapshots, independent 300 ms input freshness recovery (pings never keep stale input alive), and `TxScheduler` preserving rapid taps while coalescing analog movement.
- **Player & Driver Fixes**: Authoritative PC slot ownership (Swap P1 ↔ P2 works even with forced slots), centralized controller cleanup (no ghost Xbox pads), persistent manual disconnect, dedicated per-slot ViGEmBus worker threads with reusable overlapped events, extended Windows keyboard scan codes (`MAPVK_VK_TO_VSC_EX` + `KEYEVENTF_EXTENDEDKEY`), and ref-counted shared keyboard ownership.
- **Gameplay & Android**: True 8-way single-thumb D-Pad, ref-counted multi-touch buttons, rotation-aware calibrated gyro steering, sustained game rumble with explicit stop & 4 s safety timeout, bidirectional PS/Xbox style sync, scaled radial deadzones (`0..45%`), Camera2 `onPause`/`onResume` lifecycle, and `dp`/cutout-aware layouts.

See [CHANGELOG.md](CHANGELOG.md) for full details and [docs/migration-v1.1.md](docs/migration-v1.1.md) before upgrading from v1.0.

> **Breaking Protocol Change:** DualPad v1.1.0 rejects unauthenticated v1.0 UDP packets. Update both `dualpad-pc.exe` and `DualPad.apk` together.

---

## System Requirements
- **PC**: Windows 10/11 (x64) for Xbox 360 mode (requires [ViGEmBus driver](https://github.com/nefarius/ViGEmBus/releases)) and `SendInput` keyboard mode. Portable server logic builds on Linux for development/testing.
- **Android**: Android 8.0+ (API 26 or newer), Wi-Fi on the same LAN subnet as the PC. Camera optional (manual 6-digit pairing works without a camera).

---

## Quick Start
1. **Optional (Recommended for FIFA / PES / Blur / Fighting games):** Install the [ViGEmBus Windows driver](https://github.com/nefarius/ViGEmBus/releases) once so Windows sees 2 real Xbox 360 controllers. *(Without ViGEmBus, DualPad runs in Keyboard Mode and disables the Xbox option.)*
2. Double-click `start.bat` (or run `dualpad-pc.exe`). The local dashboard opens at `http://127.0.0.1:3459`.
3. **Install Android App (`DualPad.apk`):**
   - Open the **Install APK** tab in the dashboard and click **Enable 10-min Share**.
   - Scan the APK QR code from both phones (or copy the APK via USB). Click **Disable APK Share** once installed.
   - Verify integrity against the displayed **SHA-256 checksum**.
4. **Pair Phone 1 & Phone 2 (choose either method):**
   - **QR Code**: On the **Pair QR** tab, click **Generate Fresh QR Invite**, open **DualPad** on Phone 1, and tap **SCAN PC QR CODE**. Generate a **second fresh QR** for Phone 2 (invites are single-use and expire after 2 minutes).
   - **Manual Code**: On the **Manual Code** tab, click **Generate 6-Digit Code**, enter the PC IP, port `3460`, and 6-digit code in the phone app, then click **P1** or **P2** under **Pending Approvals** on the dashboard.
5. **Reconnect later**: Tap **RECONNECT** in the Android app (uses the saved per-device key). Clicking **Disconnect** on the PC revokes the active session until you reconnect; **Forget** deletes the paired device key.

### Firewall Ports (Private Networks Only)
- **UDP `3460`**: Authenticated gamepad protocol v1.1 (required).
- **TCP `3461`**: Isolated LAN APK download listener (only needed when Wi-Fi APK sharing is enabled).
- **TCP `3459`**: Local admin dashboard — bound strictly to `127.0.0.1` (never needs LAN firewall access).

---

## Features & Layouts
- **Full Dual-Stick** (FIFA / PES / GTA)
- **Racing Mode** (Blur — large Brake/Gas triggers + rotation-aware **Gyro Tilt Steering** with **CAL** button)
- **Fighting / Arcade** (large **8-way D-Pad** with diagonal rolling + big face buttons)
- **On-Phone Layout Editor (`EDIT`)**: Drag/resize any button or stick, switch any button between `HOLD` and `TOGGLE`, saved per layout.
- **Keyboard Customizer**: Presets for WASD (P1), Arrows + Numpad (P2), FIFA/PES, and Blur Racing. Supports `Delete`, arrows, numpad, `NumpadEnter`, and explicit `Unbind` without overwriting your selected Output Mode.
- **Scaled Radial Deadzones**: Independent per-player slider (`0%–45%`) persisted atomically to `%LOCALAPPDATA%\DualPad\dualpad_settings.json`.

---

## Performance & Verification Notes
DualPad v1.1.0 does **not** make unverified headline claims (such as guaranteed `<3 ms` Wi-Fi latency or `120 Hz` network transmission). Android sends immediate reports on input changes plus a ~30 Hz full-state recovery snapshot. Actual loopback benchmark results and the pending physical Windows/Android Wi-Fi hardware matrix are recorded in [docs/testing.md](docs/testing.md).

---

## Building from Source
See [docs/building.md](docs/building.md) for full Windows, Linux, cross-compile, and Android signing instructions.

```powershell
# PC Hub (Windows)
cd pc
cargo build --release --locked

# Android APK (Windows — unsigned by default; set DUALPAD_KEYSTORE + DUALPAD_KEYSTORE_PASS to sign)
.\build-apk.ps1
```

---

## Project Structure & Documentation
```text
DualPad/
├── android/            # Native Java Android app + pure-Java core modules + JUnit 4 tests
├── pc/                 # Rust Axum/Tokio hub (ViGEmBus workers, shared keyboard, embedded dashboard)
├── scripts/            # Linux/CI APK build & RC packaging scripts
├── .github/workflows/  # CI (incl. Windows launcher smoke & bundle verify) and draft-only release workflows
├── docs/               # Protocol, security, migration, building, testing, troubleshooting
├── build-apk.ps1       # Hardened Windows APK build script
├── start.bat           # Hardened Windows launcher / builder
├── CHANGELOG.md
└── LICENSE             # MIT
```

- [Protocol v1.1 Specification](docs/protocol-v1.1.md)
- [Security Architecture](docs/security.md)
- [Upgrading from v1.0](docs/migration-v1.1.md)
- [Building from Source](docs/building.md)
- [Testing & Benchmarks](docs/testing.md)
- [Troubleshooting](docs/troubleshooting.md)
- [v1.1 Verification Tracker](docs/v1.1-verification.md)

## Release Artifacts
Generated release binaries are no longer committed to Git source control; package/download them from GitHub Actions / GitHub Releases. The public beta testing bundle (`DualPad-v1.1.0-beta.1.zip`) extracts to:
```text
DualPad-v1.1.0-beta.1/
├── windows/
│   ├── dualpad-pc.exe   # UNSIGNED
│   └── start.bat        # adjacent; launches without Rust installed
├── android/
│   └── DualPad.apk      # DEVELOPMENT-SIGNED testing APK (unsigned APK kept separately at dist/unsigned/)
├── docs/
└── SHA256SUMS.txt
```
`windows/dualpad-pc.exe` automatically discovers `../android/DualPad.apk` without `DUALPAD_APK_PATH`.

- [Beta Installation Guide](docs/INSTALL-BETA.md)
- [v1.1.0-beta.1 Release Notes & Known Limitations](docs/RELEASE-NOTES-v1.1.0-beta.1.md)

## License
[MIT](LICENSE)
