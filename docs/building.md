# Building DualPad v1.1.0 from Source

## 1. Prerequisites

### PC Hub (Rust)
- **Windows native builds**: [Rust toolchain](https://rustup.rs/) (`stable`), MSVC or GNU toolchain.
- **Linux/macOS portable builds & tests**: Rust `stable` (`rustfmt` + `clippy` components).
- **Linux → Windows cross-compile**: `mingw-w64` (`x86_64-w64-mingw32-gcc`) + `rustup target add x86_64-pc-windows-gnu`.

### Android APK (Zero-Gradle Pipeline)
- **JDK 21** (`javac`, `jar`, `keytool`) targeting Java 11 bytecode (`--release 11`).
- **Android SDK**: Platform `android-34` (`android.jar`) + Build Tools `35.0.0` (`aapt2`, `d8`, `zipalign`, `apksigner`).
- **ZXing core JAR**:
  - Windows: `zxing-core-3.5.3.jar` (or override via `$env:ZXING_JAR`).
  - Linux: `libzxing-core-java` (`/usr/share/java/core-3.4.1.jar`, or override via `ZXING_JAR`).
- **JUnit 4** (for pure-Java unit tests): `junit4` + `hamcrest-core`.

---

## 2. Building the PC Hub

### Windows (PowerShell)
```powershell
cd pc
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
Copy-Item target\release\dualpad-pc.exe ..\dualpad-pc.exe
```

Or simply double-click `start.bat` from the repository root — it validates `cargo`, runs `cargo build --release --locked`, aborts safely on error, and launches `dualpad-pc.exe`.

### Linux Portable Check & Tests
```bash
cd pc
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

### Linux → Windows Cross-Compile
```bash
rustup target add x86_64-pc-windows-gnu
cd pc
cargo clippy --target x86_64-pc-windows-gnu --locked --all-targets -- -D warnings
cargo build --release --locked --target x86_64-pc-windows-gnu
```
Output: `pc/target/x86_64-pc-windows-gnu/release/dualpad-pc.exe`

---

## 3. Building the Android APK

DualPad v1.1.0 **never uses hardcoded keystore passwords**. Production signing credentials are provided exclusively via environment variables (`DUALPAD_KEYSTORE`, `DUALPAD_KEYSTORE_PASS`, and optional `DUALPAD_KEY_ALIAS`).

### Windows (`build-apk.ps1`)
```powershell
# Aligned UNSIGNED APK (default when no keystore env vars are set)
.\build-apk.ps1

# Ephemeral DEV-ONLY signed APK (NOT for production)
.\build-apk.ps1 -DevSign -OutPath dist\DualPad-v1.1.0\android\DualPad-v1.1.0-dev-signed.apk

# Production-signed APK (requires existing keystore; script refuses to overwrite it)
$env:DUALPAD_KEYSTORE = "C:\secure\dualpad-release.jks"
$env:DUALPAD_KEYSTORE_PASS = "<your-password>"
$env:DUALPAD_KEY_ALIAS = "dualpad"
.\build-apk.ps1 -OutPath dist\DualPad-v1.1.0\android\DualPad-v1.1.0.apk
```

### Linux / CI (`scripts/build-apk.sh`)
```bash
# Aligned UNSIGNED APK
bash scripts/build-apk.sh --unsigned --out dist/DualPad-v1.1.0/android/DualPad-v1.1.0-unsigned.apk

# Ephemeral DEV-ONLY signed APK (NOT for production)
bash scripts/build-apk.sh --dev-sign --out dist/DualPad-v1.1.0/android/DualPad-v1.1.0-dev-signed.apk
```

Both scripts verify:
- Tool availability and exit codes on every step.
- `zipalign -c -p 4` alignment.
- Archive contents (`classes.dex`, `AndroidManifest.xml`).
- `apksigner verify --verbose` signature integrity when signed.

### Signing an Unsigned APK for Production
```bash
apksigner sign \
  --ks /path/to/your-release.jks \
  --ks-key-alias dualpad \
  --out DualPad-v1.1.0.apk \
  dist/unsigned/DualPad-v1.1.0-unsigned.apk
apksigner verify --verbose DualPad-v1.1.0.apk
```

To preserve in-place upgrades from DualPad v1.0, sign v1.1.0 with the **exact same keystore** that signed v1.0. Never commit `.jks` or `.keystore` files to Git.

---

## 4. Packaging the RC Testing Bundle (`scripts/package-dist.sh`)

```bash
bash scripts/package-dist.sh \
  --win-exe pc/target/x86_64-pc-windows-gnu/release/dualpad-pc.exe
```

Outputs:
- `dist/DualPad-v1.1.0/`:
  - `windows/dualpad-pc.exe` (UNSIGNED) and `windows/start.bat` (adjacent)
  - `android/DualPad.apk` (**development-signed** ephemeral key for RC testing only)
  - `docs/` (including `INSTALL.md`, `RELEASE-NOTES.md`, `CHANGELOG.md`, `TROUBLESHOOTING.md`, `security.md`, `protocol-v1.1.md`, `migration-v1.1.md`, `testing.md`)
  - `SHA256SUMS.txt` (relative paths verified via `sha256sum -c`)
- `dist/unsigned/DualPad-v1.1.0-unsigned.apk` (+ `.sha256`), kept separately for production signing.

`windows/dualpad-pc.exe` automatically discovers `../android/DualPad.apk` without requiring `DUALPAD_APK_PATH` and never auto-selects an `*unsigned*.apk`.


## v1.2.0-beta.1 Full Beta Packaging

```bash
# Build Windows release exe (cross-compile from Linux)
(cd pc && cargo build --target x86_64-pc-windows-gnu --release --locked)

# Assemble all 9 beta artifacts (testing ZIP, source ZIP, windows ZIP, dev & unsigned APKs, git bundle, v1.1->v1.2 patch, test report ZIP, SHA256SUMS.txt)
bash scripts/package-dist.sh --version 1.2.0-beta.1 --full-beta --report-dir /tmp/dualpad-reports
```
