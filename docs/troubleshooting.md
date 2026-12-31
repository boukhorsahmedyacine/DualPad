# DualPad v1.1.0 Troubleshooting

## Pairing & Connection

### "Rejected legacy v1.0 protocol packet" banner on PC dashboard
Your phone is still running DualPad v1.0. Install DualPad Android v1.1.0 on both phones and pair with a fresh QR invite.

### "QR invite expired or already used"
QR invitations are single-use and expire after 2 minutes. Click **Generate Fresh QR Invite** before scanning the second phone.

### "Requested player slot is already occupied"
Both slots or the selected slot already have an authenticated device connected. Disconnect the current player from the PC dashboard or switch the QR selector to **Auto-Assign**.

### Phone shows "PC unreachable or pairing expired"
1. Verify phone and PC are on the **same Wi-Fi subnet** (not guest Wi-Fi with AP isolation).
2. In the dashboard sidebar, verify the **LAN Network Adapter** matches your active Wi-Fi/Ethernet IP (not WSL, Hyper-V, or Docker).
3. Allow `dualpad-pc.exe` through Windows Firewall for **UDP port `3460`** on **Private networks**.

### "Disconnected by PC — tap to reconnect"
Manual disconnects from the PC dashboard intentionally revoke the session and stop automatic reconnection. Tap the **RECONNECT** button on the phone screen (or re-pair) when ready.

## Dashboard & Startup

### "Failed to bind DualPad admin dashboard port 127.0.0.1:3459"
Another instance of DualPad (or another app) is already using port `3459`. Close the existing window/process or override with environment variables (`HTTP_PORT`, `UDP_PORT`, `APK_PORT`).

### "Missing or invalid local dashboard session token"
Reload the dashboard page (`http://127.0.0.1:3459`). Tokens rotate on every server restart.

### "APK sharing is currently disabled" on phone browser
Open the **Install APK** tab in the PC dashboard and click **Enable 10-min Share**. Remember the LAN APK download server uses port `3461` (allow TCP `3461` on Private networks if prompted).

### Corrupt settings banner
If `dualpad_settings.json` fails JSON parsing or validation, DualPad copies it to `dualpad_settings.json.corrupt` and loads safe defaults instead of crashing.

## Controllers, Keyboard & Gameplay

### "ViGEmBus unavailable" / Xbox mode option disabled
Install the [ViGEmBus Windows driver](https://github.com/nefarius/ViGEmBus/releases) and restart DualPad PC. Keyboard Mode remains available without ViGEmBus.

### Inputs reset to neutral while phone is still connected ("Input stale")
If no valid input report arrives for 300 ms (packet loss or temporary stall), DualPad neutralizes sticks/buttons and stops rumble so nothing stays stuck. Input resumes automatically on the next valid packet.

### Arrow keys vs Numpad in Player 2 Keyboard Mode
DualPad v1.1.0 sends `KEYEVENTF_EXTENDEDKEY` for Arrow keys, `Insert`/`Delete`/`Home`/`End`/`PageUp`/`PageDown`, `RCtrl`, `RAlt`, `NumpadDivide`, and `NumpadEnter`. If a specific game still misreads bindings, open **Customize Keys** and rebind or test with Num Lock toggled.

### Steering feels off-center or reversed in Racing Mode
DualPad automatically flips accelerometer steering between standard (`ROTATION_90`) and reverse (`ROTATION_270`) landscape. Hold the phone comfortably and tap **CAL** to calibrate neutral tilt.

### Game rumble stops after 4 seconds
A 4-second safety timeout stops vibration if a game crashes or a zero-motor event is lost. Subsequent rumble events immediately restart vibration.

## v1.2.0-beta.1 Troubleshooting

- **5th phone cannot connect (`All 4 player ports are occupied`):** Disconnect or Forget an active device on the PC dashboard (Pair & APK tab) to free a port.
- **Console window hidden on Windows:** Release builds use `windows_subsystem = "windows"`. Run `dualpad-pc.exe --console` (or set `DUALPAD_CONSOLE=1`) to inspect live logs.
- **Duplicate launch does nothing visible:** Single-instance detection sees the running DualPad hub on `/api/info` and opens its existing dashboard instead of starting a second server.
- **PES / game merges controllers:** Try **Game Profiles → Activate PES Mode** (`P1/P3 Xbox`, `P2/P4 DS4`). Note that some games still depend on XInput slot limits or Steam Input settings.
- **Volume buttons change phone volume instead of L1/R1:** Tap the `VOL` HUD pill inside the Android gamepad screen (disabled by default).
- **Back button didn't exit gamepad:** Press Back twice within 2 seconds (intentional accidental-exit protection).
