# Android Controller Features (v1.2.0-beta.1)

DualPad Android keeps package ID `com.dualpad.controller`, native Java Canvas rendering, and API 26+ support (`versionCode=3`, `versionName="1.2.0-beta.1"`).

## New in v1.2

- **4-Port Selection:** Choose `Auto-Assign` or `Port 1`–`Port 4` on the main screen (PC remains authoritative over assignments and swaps).
- **4-Player Color Accents:** P1 Blue (`#3B82F6`), P2 Green (`#22C55E`), P3 Orange (`#F97316`), P4 Purple (`#A855F7`).
- **Analog Pressure Triggers (L2 / R2):** Drag vertically inside L2/R2 for smooth `0..255` pressure with live vertical fill gauges and `%` readout. Toggle Analog vs. Digital per layout in Edit Mode (`TRIG:ANLG` / `TRIG:DIG`).
- **HOLD / TOGGLE / TURBO Modes:** Select any button in Edit Mode and cycle `HOLD`, `TOGGLE`, or `TURBO` (`5`, `8`, `10`, `12`, or `15 Hz`) driven by a monotonic timer that stops cleanly on release, pause, or detach. Legacy v1.1 `_t` toggle preferences migrate automatically.
- **Floating Left Joystick:** Optional per-layout setting (`FLT:ON` / `FLT:OFF`, disabled by default). Touching the open left half anchors the joystick base under your thumb and snaps home on release.
- **Volume-Key Shoulder Mapping:** Optional HUD pill `VOL` (disabled by default) maps Volume Up → `R1` and Volume Down → `L1`, OR-merged cleanly with touch buttons and suppressing OS repeats.
- **System Gesture Exclusion (API 29+):** Protects left/right gameplay edges (≤ 200 dp per edge per Android framework limit); cleared in Edit Mode.
- **Accidental Back-Exit Guard:** Requires two Back presses within 2 seconds to exit `GamepadActivity` (supports both `onBackPressed()` on API < 33 and `OnBackInvokedCallback` on API 33+).
- **Gyro Calibration & Touch Override:** Racing mode `CAL` centers steering to current tilt, and active left-stick touch temporarily overrides tilt steering.
