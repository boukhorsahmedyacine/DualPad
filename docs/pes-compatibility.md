# PES Compatibility Mode (Anti-Merge Preset)

Some games and configuration utilities struggle to distinguish multiple identical virtual gamepads. DualPad v1.2 includes a one-click **PES Compatibility Mode** (`pes-compat`) profile:

| Port | Output Mode | VID / PID |
|---|---|---|
| Port 1 | Xbox 360 (XInput) | ViGEmBus XUSB (XInput slot assigned by Windows) |
| Port 2 | DualShock 4 (HID) | Sony VID `0x054C` / PID `0x09CC` (Rev 2) |
| Port 3 | Xbox 360 (XInput) | ViGEmBus XUSB (XInput slot assigned by Windows) |
| Port 4 | DualShock 4 (HID) | Sony VID `0x054C` / PID `0x05C4` (Rev 1) |

## Six-Layer Controller Identity & DS4 PIDs

- **Logical DualPad Port** (`P1`–`P4`) ≠ **Virtual Controller Instance** ≠ **Vendor ID** ≠ **Product ID** ≠ **Windows Device Enumeration** ≠ **Game Recognition**.
- For DualShock 4 emulation, DualPad uses only the two standard Sony wired PIDs supported by ViGEmBus:
  - `P1` / `P3` (even 0-based indices): `0x05C4` (Rev 1)
  - `P2` / `P4` (odd 0-based indices): `0x09CC` (Rev 2)
- This does **not** establish four unique Sony product IDs.

## How to Activate

1. Open the localhost dashboard (`http://127.0.0.1:3459`).
2. Switch to **Game Profiles**.
3. Click **Activate PES Mode**.

Activation is transactional: DualPad preflights ViGEmBus availability first (never silently falling back to keyboard settings), diffs per port so unchanged ports keep active sessions/controllers, waits for controller worker settlement, and rolls back if initialization or settings persistence fails.

## Limitations (Honest Notice)

- **Pending community hardware validation:** Mixed Xbox/DS4 virtual controller recognition inside PES / eFootball and other Windows games has **not** been tested on physical Windows gaming setups in this cloud-validated beta.
- There is **no guarantee** that PES or any other title detects all four virtual controller instances independently without real hardware evidence.
- Windows XInput slot capacity is limited to 4 controllers total across physical and virtual XInput devices.
- Steam Input, DirectInput wrappers, and already-plugged physical controllers can change ordering or merge identities depending on each game.
- DualPad never invents undocumented USB identifiers or modifies unrelated physical devices.
