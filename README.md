# 🎮 DualPad — 2-Player Wi-Fi Android Gamepad (`Manette`) for PC

Turn **1 or 2 Android phones simultaneously** into real **Xbox 360 gamepads** on Windows (via **ViGEmBus**) over Wi-Fi with **<3 ms UDP latency**, QR code pairing, and full **PlayStation (`△ ○ × □`) ↔ Xbox (`Y B A X`)** toggle.

Built for **2-player split-screen racing (Blur)**, **FIFA / PES**, **fighting games**, and **keyboard/emulator games**.

## Features
- **True 2-Player Simultaneous Controllers (`Player 1` & `Player 2`)**: Plugs in two independent virtual Xbox 360 controllers into Windows via ViGEmBus — plus a **Keyboard Mapping fallback mode** switchable per player.
- **Native Android App (`DualPad.apk`)**:
  - Built-in **Camera QR Code Scanner** to pair with PC in 1 second.
  - **120Hz Multi-Touch Landscape Gamepad**: Dual analog sticks, 8-way D-Pad, L1/L2, R1/R2, Start/Select/Home.
  - **PlayStation ↔ Xbox Toggle**: Switch `△ ○ × □` and `Y B A X` live from either the phone or PC settings.
  - **3 Built-in Layouts**:
    - **Full Dual-Stick** (FIFA / PES / GTA)
    - **Racing Mode** (Blur — huge Brake/Gas triggers + optional **Gyro Tilt Steering**)
    - **Fighting / Arcade** (huge crisp D-Pad + big face buttons)
  - **Haptic Rumble**: Live game vibration from Windows games is sent back to your phone over UDP!
- **PC Desktop Settings App (`dualpad-pc.exe`)**:
  - Live 2-player controller visualizer, Swap P1 ↔ P2, Deadzone slider, Test Vibration, and Wi-Fi **Install APK QR** so you can install `DualPad.apk` onto both phones without a USB cable!

## Quick Start
1. Double-click `start.bat` (or run `dualpad-pc.exe`).
2. Click the **Install APK** tab in the QR sidebar and scan with both Android phones to download & install `DualPad.apk` over Wi-Fi (or copy `DualPad.apk` via USB).
3. Switch back to **Scan in DualPad App**, open **DualPad** on Phone 1 & Phone 2, and tap **📷 SCAN PC QR CODE** — Phone 1 becomes **Player 1** and Phone 2 becomes **Player 2**!
4. Launch Blur / FIFA / PES / Tekken and play!

> **Firewall Tip:** Allow `dualpad-pc.exe` on **Private networks** if Windows Firewall prompts you (so UDP port `3460` and HTTP port `3459` work over Wi-Fi).
