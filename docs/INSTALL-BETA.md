# Installing DualPad v1.2.0-beta.1 (Public Beta)

## Package Layout

```text
DualPad-v1.2.0-beta.1/
  windows/
    dualpad-pc.exe
    start.bat
  android/
    DualPad.apk        (development-signed testing APK)
  docs/
  SHA256SUMS.txt
```

> Verify checksums first with `sha256sum -c SHA256SUMS.txt` (or `Get-FileHash -Algorithm SHA256` on Windows PowerShell).

## 1. Windows PC Setup

1. Extract the entire `DualPad-v1.2.0-beta.1-testing.zip` to a writable folder (keep `dualpad-pc.exe` and `start.bat` adjacent in `windows/`).
2. Double-click `windows\start.bat` (no Rust toolchain required).
3. Your browser opens the localhost-only admin dashboard at `http://127.0.0.1:3459`.
4. Allow `dualpad-pc.exe` on **Private networks** if Windows Defender Firewall prompts (needed for UDP port `3460` and optional 10-minute APK download port `3461`).
5. **For Xbox 360 / DualShock 4 virtual controllers:** Install ViGEmBus `v1.22.0` manually (or via the opt-in **Desktop & Diagnostics → ViGEmBus Setup Assistant**). Note that upstream ViGEmBus is archived/retired; DualPad never installs it automatically. Keyboard Mode works without any driver.
6. For console diagnostic output, run `dualpad-pc.exe --console` (or set `DUALPAD_CONSOLE=1`).

## 2. Android Setup (Development-Signed Beta APK)

1. Either copy `android\DualPad.apk` to your phone OR enable **Pair & APK → Wi-Fi APK → Enable 10-Min APK Share** on the PC dashboard and scan the download QR.
2. Enable "Install unknown apps" for your browser/file manager if prompted.
3. Because this beta APK uses an ephemeral development-only key, Play Protect may show an unrecognized-developer warning, and upgrading from a differently signed beta build requires uninstalling the old copy first.

## 3. Pairing Up to 4 Phones

1. On the PC dashboard, go to **Pair & APK**, pick `Auto-Assign` or `Port 1`–`Port 4`, and generate a **single-use QR invite** (or a **6-digit manual code**).
2. Scan the QR (or enter PC IP + port `3460` + 6-digit code) on each phone and approve manual requests on the PC dashboard.
3. Each phone keeps its own authenticated identity; use **Disconnect** to pause (persists across restarts until user taps Reconnect) or **Forget** to remove credentials completely.
