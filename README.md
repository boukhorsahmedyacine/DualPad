# 🎮 DualPad — 2-Player Wi-Fi Android Gamepad (`Manette`) for PC

Turn **1 or 2 Android phones simultaneously** into real **Xbox 360 gamepads** on Windows (via **ViGEmBus**) over Wi-Fi with **<3 ms UDP latency**, QR code pairing, and full **PlayStation (`△ ○ × □`) ↔ Xbox (`Y B A X`)** toggle.

Built for **2-player split-screen racing (Blur)**, **FIFA / PES**, **fighting games**, and **keyboard/emulator games**.

---

## Features
- **True 2-Player Simultaneous Controllers (`Player 1` & `Player 2`)**: Plugs in two independent virtual Xbox 360 controllers into Windows via **ViGEmBus** — plus a **Keyboard Mapping mode** switchable per player.
- **Native Android App (`DualPad.apk`)**:
  - **Built-in Camera QR Code Scanner** to pair with your PC in 1 second.
  - **120Hz Multi-Touch Landscape Gamepad**: Dual analog sticks, 8-way D-Pad, `L1/L2`, `R1/R2`, `L3/R3`, `Start/Select/Home`.
  - **PlayStation ↔ Xbox Toggle**: Switch `△ ○ × □` and `Y B A X` live from either the phone or PC settings.
  - **3 Built-in Layouts**:
    - **Full Dual-Stick** (FIFA / PES / GTA)
    - **Racing Mode** (Blur — huge Brake/Gas triggers + optional **Gyro Tilt Steering**)
    - **Fighting / Arcade** (large D-Pad + big face buttons)
  - **On-Phone Layout Editor (`✎ EDIT`)**: Drag any button or stick anywhere, resize (`Size −` / `Size +`), and switch **any button between `HOLD` and `TOGGLE` (On/Off)** (e.g. tap `R1` once to sprint without holding). Saved per layout!
  - **Haptic Rumble**: Live game vibration from Windows games is sent back to your phone over UDP.
- **PC Desktop Settings Hub (`dualpad-pc.exe`)**:
  - Live 2-player controller visualizer with instant **Clicked Button banner & tap history**.
  - **Interactive Keyboard Key Customizer** per player (click any button and press any PC key, with presets for WASD, Arrows + Numpad, FIFA/PES, and Blur Racing — saved to `dualpad_settings.json`).
  - **Swap P1 ↔ P2**, **Stick Deadzone slider**, **Test Vibration**, and **Wi-Fi Install APK QR** so you can install `DualPad.apk` on both phones without a USB cable.

---

## Quick Start
1. **Optional (Recommended for FIFA / PES / Blur / Fighting games):** Install the free [ViGEmBus Windows driver](https://github.com/nefarius/ViGEmBus/releases) once so games see 2 real Xbox 360 controllers. *(Without ViGEmBus, DualPad automatically runs in Keyboard Mode.)*
2. Double-click `start.bat` (or run `dualpad-pc.exe`).
3. Click the **Install APK** tab in the QR sidebar and scan with both Android phones to download & install `DualPad.apk` over Wi-Fi (or copy `DualPad.apk` via USB).
4. Switch back to **Scan in DualPad App**, open **DualPad** on Phone 1 & Phone 2, and tap **📷 SCAN PC QR CODE** — Phone 1 becomes **Player 1** and Phone 2 becomes **Player 2**.
5. Launch Blur / FIFA / PES / Tekken and play!

> **Firewall Tip:** Allow `dualpad-pc.exe` on **Private networks** if Windows Firewall prompts you (so UDP port `3460` and HTTP port `3459` work over Wi-Fi).

---

## Build from Source

### PC Hub (Rust)
Requires the [Rust toolchain](https://rustup.rs/) on Windows:
```powershell
cd pc
cargo build --release
copy target\release\dualpad-pc.exe ..\dualpad-pc.exe
```

### Android APK
Requires **JDK 21**, **Android SDK (Platform 34 + Build-Tools 35.0.0)**, and `zxing-core-3.5.3.jar`:
```powershell
# Optional overrides: $env:JAVA_HOME, $env:ANDROID_HOME, $env:ZXING_JAR, $env:DUALPAD_KEYSTORE
.\build-apk.ps1
```

---

## Project Structure
```text
DualPad/
├── android/         # Native Java Android app (Camera2 + ZXing QR + Multi-touch GamepadView + UDP client)
├── pc/              # Rust Axum + Tokio PC hub (ViGEmBus XUSB, Win32 SendInput keyboard mode, web UI)
├── build-apk.ps1    # Standalone JDK + Android SDK APK build & sign script
├── start.bat        # Builds (if missing) and launches dualpad-pc.exe
├── DualPad.apk      # Prebuilt signed Android app
└── dualpad-pc.exe   # Prebuilt Windows PC hub
```

## License
[MIT](LICENSE)
