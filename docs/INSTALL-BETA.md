# DualPad v1.1.0-beta.1 — Beta Installation Guide

> **Public Beta Testing Build:** `DualPad-v1.1.0-beta.1` is validated through the automated test suite and cloud workflows documented in `docs/testing.md` (Linux, Windows CI, Java↔Rust E2E with network impairment, Playwright dashboard tests, Android API 34 emulator E2E, and a 30-minute simulated soak test). Physical Windows + ViGEmBus + dual-phone hardware validation has **not** yet been performed. Please share feedback using the **Hardware Compatibility Report** GitHub issue template.

## Package Contents

```text
DualPad-v1.1.0-beta.1/
├── windows/
│   ├── dualpad-pc.exe   # UNSIGNED Windows x86-64 executable
│   └── start.bat        # Launches dualpad-pc.exe without Rust installed
├── android/
│   └── DualPad.apk      # DEVELOPMENT-SIGNED testing APK (ephemeral key)
├── docs/                # README, CHANGELOG, security, protocol, testing, troubleshooting
└── SHA256SUMS.txt       # SHA-256 checksums for every file in this package
```

## Important Signing Notice

- **`android/DualPad.apk` is development-signed** using an ephemeral RSA 2048-bit key generated during the build.
  - It **can** be installed directly on Android 8.0+ (API 26+) phones for beta testing.
  - It **cannot** upgrade a production-signed DualPad v1.0 APK in place. Uninstall any older v1.0 app first before installing the beta APK.
  - Expect an Android "Unknown source / Play Protect" prompt because it is not Play Store or production-key signed.
- **`windows/dualpad-pc.exe` is unsigned.** Windows SmartScreen may show an "Unknown publisher" warning ("More info" → "Run anyway") after you verify the SHA-256 checksum in `SHA256SUMS.txt`.
- Production signing uses the separate unsigned APK (`dist/unsigned/DualPad-v1.1.0-beta.1-unsigned.apk`, kept outside this testing bundle).

## 1. Verify Checksums (Recommended)

In PowerShell inside the extracted `DualPad-v1.1.0-beta.1` folder:

```powershell
Get-Content SHA256SUMS.txt | ForEach-Object {
  $expected, $rel = $_ -split '\s+', 2
  $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $rel).Hash.ToLowerInvariant()
  if ($actual -ne $expected) { throw "Checksum mismatch: $rel" }
  Write-Host "OK: $rel"
}
```

## 2. Set Up Windows PC Hub

1. *(Optional — required for Xbox 360 mode)* Install [ViGEmBus](https://github.com/nefarius/ViGEmBus/releases) once. Keyboard mode works without ViGEmBus.
2. Extract the **entire** `DualPad-v1.1.0-beta.1.zip` archive (keep `windows/` and `android/` next to each other).
3. Double-click `windows\start.bat`.
   - No Rust toolchain is required.
   - The local admin dashboard opens automatically at `http://127.0.0.1:3459` (loopback only).
   - `windows\dualpad-pc.exe` discovers `..\android\DualPad.apk` automatically without setting `DUALPAD_APK_PATH`.
4. When Windows Firewall prompts on a **Private** network, allow **UDP `3460`** (gamepad traffic) and, if you use Wi-Fi APK sharing, **TCP `3461`**. Port `3459` is localhost-only.

## 3. Install `DualPad.apk` on Android 8.0+ (API 26+)

Choose either option:
- **Wi-Fi APK Share:** Open the **Install APK** tab in the dashboard, click **Enable 10-min Share**, scan the QR code from your phone, verify the SHA-256 checksum, install the APK, then click **Disable APK Share**.
- **USB / ADB:**
  ```bash
  adb install -r android/DualPad.apk
  ```

> **Note:** DualPad `v1.1.0-beta.1` uses authenticated UDP protocol `v1.1` (`0x11`) and **is not compatible with v1.0**. Update both PC and Android together.

## 4. Pair Your Phone(s)

- **QR Pairing:** Open the **Pair QR** tab, click **Generate Fresh QR Invite**, and tap **SCAN PC QR CODE** in the Android app. Generate a **separate fresh QR** for Player 2 (invites are single-use and expire after 2 minutes).
- **Manual 6-Digit Code:** Open the **Manual Code** tab, click **Generate 6-Digit Code**, enter your PC IP, port `3460`, and the 6-digit code in the app, then click **P1** or **P2** under **Pending Approvals** on the PC dashboard.

## 5. Disconnect, Reconnect & Forget

- **Disconnect:** Immediately revokes the active session and persists `Manually disconnected` on the PC (even if UDP packets are lost or the PC restarts). Tap **Reconnect** on the phone to resume intentionally.
- **Temporary Wi-Fi drop:** Recovers automatically using your saved device key without re-pairing.
- **Forget:** Deletes the device key completely; a fresh QR or manual code is required to pair again.

## 6. Known Beta Limitations

- Physical Windows ViGEmBus driver IOCTLs, real Android vibrator hardware feel, camera QR scanning on diverse devices, and real Wi-Fi RF latency/interference have not yet been tested outside automated simulators and the Android API 34 emulator.
- Windows SmartScreen and Android Play Protect may warn due to unsigned / development-signed beta artifacts.
