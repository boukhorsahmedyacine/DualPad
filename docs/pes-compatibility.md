# PES Compatibility Mode (Anti-Merge Preset)

Some games and configuration utilities struggle to distinguish multiple identical virtual gamepads. DualPad v1.2 includes a one-click **PES Compatibility Mode** (`pes-compat`) profile:

| Port | Output Mode |
|---|---|
| Port 1 | Xbox 360 (XInput) |
| Port 2 | DualShock 4 (HID) |
| Port 3 | Xbox 360 (XInput) |
| Port 4 | DualShock 4 (HID) |

## How to Activate

1. Open the localhost dashboard (`http://127.0.0.1:3459`).
2. Switch to **Game Profiles**.
3. Click **Activate PES Mode**.

Activating the preset safely neutralizes all ports, releases any held keyboard keys, stops active rumble, replaces virtual devices where needed, and persists the configuration.

## Limitations (Honest Notice)

- **Pending community hardware validation:** Mixed Xbox/DS4 virtual controller recognition inside PES / eFootball and other Windows games has **not** been tested on physical Windows gaming setups in this cloud-validated beta.
- Windows XInput slot capacity is limited to 4 controllers total across physical and virtual XInput devices.
- Steam Input, DirectInput wrappers, and already-plugged physical controllers can change ordering or merge identities depending on each game.
- DualPad never invents undocumented USB identifiers or modifies unrelated physical devices.
