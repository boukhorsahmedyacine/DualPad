# Upgrading from DualPad v1.0 to v1.1.0

## 1. Compatibility Summary

| Aspect | Status |
|--------|--------|
| v1.0 Android APK ↔ v1.1 PC Hub | **Incompatible** — legacy unauthenticated packets are rejected by design |
| v1.1 Android APK ↔ v1.0 PC Hub | **Incompatible** — QR schema changed (`v=2`) |
| Legacy `dualpad_settings.json` | **Compatible** — automatically migrated while preserving the original file |
| Existing Android layout customizations | **Compatible** — same `SharedPreferences` keys (`dualpad_custom_layout`) |
| Existing device pairings | **Re-pairing required** — v1.0 had no pairing keys |
| In-place APK upgrade | Requires the **same signing key** as the installed v1.0 APK; if switching to a different/dev key, uninstall v1.0 first |

## 2. Backup Before Upgrading

1. Back up any existing `dualpad_settings.json` located next to `dualpad-pc.exe`.
2. Close DualPad PC v1.0 and DualPad on both Android phones.

## 3. Upgrade Steps

1. Replace `dualpad-pc.exe` and `start.bat` with the v1.1.0 Windows release files.
2. Launch `start.bat` (or `dualpad-pc.exe`).
   - DualPad automatically checks next to the executable for a legacy `dualpad_settings.json`, validates it, copies it to `%LOCALAPPDATA%\DualPad\dualpad_settings.json` (schema v2), and leaves the original file untouched.
   - A blue info banner in the dashboard confirms the migration.
3. Install `DualPad.apk` v1.1.0 (`versionCode 2`) on both Android phones (via USB or by enabling the temporary 10-minute **Install APK** share in the dashboard).
   - If Android reports a signature conflict because your old APK used a different signing key, uninstall DualPad v1.0 and install v1.1.0.
4. Open DualPad on each phone and pair with a **fresh single-use QR invite** (or generate a 6-digit manual code and click **P1** / **P2** under Pending Approvals on the PC dashboard).

## 4. Rollback

- Keep your backed-up v1.0 `dualpad-pc.exe`, `DualPad.apk`, and original `dualpad_settings.json` until you have verified v1.1.0 on your setup.
- Rolling back does not lose your original `dualpad_settings.json`, because v1.1.0 never deletes or overwrites it during migration.
