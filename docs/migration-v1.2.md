# Migrating from DualPad v1.1 (or v1.0) to v1.2.0-beta.1

## PC Configuration Migration

- Schema advances from `v2` (2-player) to **`SETTINGS_SCHEMA_VERSION = 3`** (4-player) inside `%LOCALAPPDATA%\DualPad\dualpad_settings.json`.
- Existing Player 1 and Player 2 settings (output mode, button style, deadzone, rumble, key bindings) are preserved verbatim.
- Missing v1.2 fields receive safe defaults: `rightDeadzone` (matches `deadzone`), `triggerThreshold = 80`, `rumbleIntensity = 1.0`, `activeProfile = "default"`, and `desktop` startup options all **off**.
- Player 3 and Player 4 are initialized with non-conflicting default key presets and default output modes.
- Before overwriting an older settings file, DualPad backs it up as `dualpad_settings.json.v2.bak`.
- Paired devices (including `manuallyDisconnected` flags) carry forward seamlessly.

## Android Migration

- Same package identity (`com.dualpad.controller`) and incremented `versionCode=3` (`versionName="1.2.0-beta.1"`).
- Legacy v1.1 per-button toggle booleans (`_t`) migrate automatically into the new 3-state mode preference (`_m`: `0=HOLD`, `1=TOGGLE`, `2=TURBO`).
- **Signing note:** Public beta APKs use an ephemeral **development-only** signing key. Upgrading across builds signed with different ephemeral keys requires uninstalling the previous dev-signed APK first.

## Protocol Compatibility

- `PROTOCOL_VERSION = 0x11` and `QR_URI_VERSION = 2` remain unchanged for clean interoperability with v1.1 clients (slot range widened to `0..=4`).
- Unauthenticated v1.0 clients remain rejected without silent fallback.
