#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

WIN_EXE="$REPO_ROOT/pc/target/x86_64-pc-windows-gnu/release/dualpad-pc.exe"
OUT_ROOT="$REPO_ROOT/dist"
DEV_APK=""
UNSIGNED_APK=""
SKIP_APK_BUILD=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --win-exe)
      WIN_EXE="$2"
      shift 2
      ;;
    --out-root)
      OUT_ROOT="$2"
      shift 2
      ;;
    --dev-apk)
      DEV_APK="$2"
      SKIP_APK_BUILD=1
      shift 2
      ;;
    --unsigned-apk)
      UNSIGNED_APK="$2"
      shift 2
      ;;
    --skip-apk-build)
      SKIP_APK_BUILD=1
      shift
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

resolve_abs() {
  local p="$1"
  if [[ "$p" = /* ]]; then
    echo "$p"
  else
    echo "$PWD/$p"
  fi
}

WIN_EXE="$(resolve_abs "$WIN_EXE")"
OUT_ROOT="$(resolve_abs "$OUT_ROOT")"
[[ -n "$DEV_APK" ]] && DEV_APK="$(resolve_abs "$DEV_APK")"
[[ -n "$UNSIGNED_APK" ]] && UNSIGNED_APK="$(resolve_abs "$UNSIGNED_APK")"

if [[ ! -f "$WIN_EXE" ]]; then
  echo "ERROR: Windows executable not found: $WIN_EXE" >&2
  exit 1
fi

PKG_DIR="$OUT_ROOT/DualPad-v1.1.0"
UNSIGNED_DIR="$OUT_ROOT/unsigned"
rm -rf "$PKG_DIR"
mkdir -p "$PKG_DIR/windows" "$PKG_DIR/android" "$PKG_DIR/docs" "$UNSIGNED_DIR"

# 1. Stage adjacent Windows executable + launcher
cp -f "$WIN_EXE" "$PKG_DIR/windows/dualpad-pc.exe"
cp -f "$REPO_ROOT/start.bat" "$PKG_DIR/windows/start.bat"
chmod +x "$PKG_DIR/windows/dualpad-pc.exe"

# 2. Build or copy development-signed testing APK and separate unsigned APK
TMP_UNSIGNED="$UNSIGNED_DIR/DualPad-v1.1.0-unsigned.apk"
if [[ "$SKIP_APK_BUILD" -eq 0 ]]; then
  bash "$REPO_ROOT/scripts/build-apk.sh" --unsigned --out "$TMP_UNSIGNED"
  bash "$REPO_ROOT/scripts/build-apk.sh" --dev-sign --out "$PKG_DIR/android/DualPad.apk"
else
  if [[ -z "$DEV_APK" || ! -f "$DEV_APK" ]]; then
    echo "ERROR: --dev-apk must point to an existing development-signed APK when skipping build" >&2
    exit 1
  fi
  cp -f "$DEV_APK" "$PKG_DIR/android/DualPad.apk"
  if [[ -n "$UNSIGNED_APK" ]]; then
    if [[ ! -f "$UNSIGNED_APK" ]]; then
      echo "ERROR: --unsigned-apk not found: $UNSIGNED_APK" >&2
      exit 1
    fi
    cp -f "$UNSIGNED_APK" "$TMP_UNSIGNED"
  fi
fi

if [[ -f "$TMP_UNSIGNED" ]]; then
  (cd "$UNSIGNED_DIR" && sha256sum "DualPad-v1.1.0-unsigned.apk" > "DualPad-v1.1.0-unsigned.apk.sha256")
fi

# 3. Copy documentation into DualPad-v1.1.0/docs/
cp -f "$REPO_ROOT/README.md" "$PKG_DIR/docs/README.md"
cp -f "$REPO_ROOT/CHANGELOG.md" "$PKG_DIR/docs/CHANGELOG.md"
cp -f "$REPO_ROOT/docs/troubleshooting.md" "$PKG_DIR/docs/TROUBLESHOOTING.md"
cp -f "$REPO_ROOT/docs/security.md" "$PKG_DIR/docs/security.md"
cp -f "$REPO_ROOT/docs/protocol-v1.1.md" "$PKG_DIR/docs/protocol-v1.1.md"
cp -f "$REPO_ROOT/docs/migration-v1.1.md" "$PKG_DIR/docs/migration-v1.1.0.md" 2>/dev/null || true
cp -f "$REPO_ROOT/docs/migration-v1.1.md" "$PKG_DIR/docs/migration-v1.1.md"
rm -f "$PKG_DIR/docs/migration-v1.1.0.md"
cp -f "$REPO_ROOT/docs/testing.md" "$PKG_DIR/docs/testing.md"

cat > "$PKG_DIR/docs/INSTALL.md" <<'EOF'
# DualPad v1.1.0 (Release Candidate) — Installation

## Package Layout

- `windows/dualpad-pc.exe` — Windows x64 DualPad PC Hub (UNSIGNED release candidate)
- `windows/start.bat` — Windows launcher (runs `dualpad-pc.exe` directly without Rust installed)
- `android/DualPad.apk` — Android testing APK (**DEVELOPMENT-SIGNED** with an ephemeral key; NOT production-signed)
- `docs/` — Documentation, security overview, protocol v1.1 spec, testing matrix, and migration notes
- `SHA256SUMS.txt` — SHA-256 checksums for every file inside `DualPad-v1.1.0/`

## Production Signing Notice

`android/DualPad.apk` inside this testing bundle is **development-signed** with a throwaway key so it can be installed directly over ADB or Wi-Fi APK Share during RC testing. It is **NOT** production-signed and cannot upgrade an existing v1.0 release installation in place.

The separate unsigned APK for production signing is stored outside this testing bundle at:
`dist/unsigned/DualPad-v1.1.0-unsigned.apk` (with `.sha256`).

## Quick Start

1. On Windows 10/11, install [ViGEmBus](https://github.com/nefarius/ViGEmBus/releases) if you want Xbox 360 virtual controller mode (Keyboard mode works without ViGEmBus).
2. Extract the full `DualPad-v1.1.0/` folder and run `windows/start.bat`.
3. The local dashboard opens at `http://127.0.0.1:3459` (loopback only).
4. In the dashboard **APK** tab, click **Enable 10-min Share** to share `android/DualPad.apk` over your LAN on port `3461`, or install it via `adb install android/DualPad.apk`.
   - `windows/dualpad-pc.exe` automatically discovers `../android/DualPad.apk` without setting `DUALPAD_APK_PATH`.
5. In the **Connect** tab, generate a fresh single-use QR invitation for each phone (or use a 6-digit manual code with PC approval).
6. Update both PC and Android together — DualPad v1.1.0 (`0x11`) is not wire-compatible with v1.0.
EOF

cat > "$PKG_DIR/docs/RELEASE-NOTES.md" <<'EOF'
# DualPad v1.1.0 — Release Candidate (Stability & Security Update)

Status: **Release Candidate (Not Published / Hardware Validation & Production Signing Pending)**

## Signing Status

- `windows/dualpad-pc.exe`: **UNSIGNED** Windows x86-64 executable.
- `android/DualPad.apk`: **DEVELOPMENT-SIGNED** (ephemeral RSA 2048-bit key; testing only, NOT for production release).
- Separate unsigned production input: `dist/unsigned/DualPad-v1.1.0-unsigned.apk`.

## Highlights

- Loopback-only admin dashboard (`127.0.0.1:3459`) with `Host`/`Origin` checks, `X-DualPad-Token` CSRF protection, CSP, and XSS-safe DOM rendering.
- Isolated opt-in LAN APK sharing (`:3461`, 10-minute window) with automatic sibling `../android/DualPad.apk` discovery and SHA-256 verification.
- Protocol v1.1 (`0x11`) with bidirectional truncated HMAC-SHA256, single-use QR invites, 6-digit manual pairing + PC approval, and persistent device reconnect keys.
- Coherent Android connection state machine with explicit `PAUSED` state, nonce-checked `PAIR_ACK` handling, and end-to-end monotonic timing (`System.nanoTime()` / injectable `NanoClock`).
- Generation-aware ViGEmBus worker queues preserving rapid digital button/trigger transitions while coalescing analog movement and preempting stale reports on swap, disconnect, and shutdown.
- Extended Windows keyboard scan codes, ref-counted shared key ownership, 8-way D-Pad, ref-counted multi-touch, rotation-aware gyro steering, sustained rumble, scaled radial deadzones, and atomic schema-v2 settings migration.

See `docs/CHANGELOG.md` and `docs/testing.md` for full details and pending physical hardware tests.
EOF

# 4. Validate layout & artifacts strictly
if [[ ! -f "$PKG_DIR/windows/dualpad-pc.exe" || ! -f "$PKG_DIR/windows/start.bat" ]]; then
  echo "ERROR: Missing adjacent windows/dualpad-pc.exe or windows/start.bat" >&2
  exit 1
fi
if [[ ! -f "$PKG_DIR/android/DualPad.apk" ]]; then
  echo "ERROR: Missing android/DualPad.apk" >&2
  exit 1
fi
if find "$PKG_DIR/android" -iname '*unsigned*' | grep -q .; then
  echo "ERROR: Unsigned APK must NOT be placed inside $PKG_DIR/android/" >&2
  exit 1
fi
if command -v file >/dev/null 2>&1; then
  echo "Windows EXE check: $(file "$PKG_DIR/windows/dualpad-pc.exe")"
  file "$PKG_DIR/windows/dualpad-pc.exe" | grep -q 'PE32+'
fi

ANDROID_HOME="${ANDROID_HOME:-/opt/android-sdk}"
BUILD_TOOLS="${BUILD_TOOLS:-$ANDROID_HOME/build-tools/35.0.0}"
if [[ -x "$BUILD_TOOLS/zipalign" && -x "$BUILD_TOOLS/apksigner" ]]; then
  "$BUILD_TOOLS/zipalign" -c -p 4 "$PKG_DIR/android/DualPad.apk"
  "$BUILD_TOOLS/apksigner" verify --verbose "$PKG_DIR/android/DualPad.apk"
fi

# 5. Compute and verify SHA256SUMS.txt
(
  cd "$PKG_DIR"
  find . -type f ! -name 'SHA256SUMS.txt' | sort | sed 's|^\./||' | xargs sha256sum > SHA256SUMS.txt
  sha256sum -c SHA256SUMS.txt
)

echo "SUCCESS: Packaged testing bundle at $PKG_DIR"
if [[ -f "$TMP_UNSIGNED" ]]; then
  echo "SEPARATE UNSIGNED APK: $TMP_UNSIGNED"
fi
