#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

VERSION="1.1.0-beta.1"
WIN_EXE="$REPO_ROOT/pc/target/x86_64-pc-windows-gnu/release/dualpad-pc.exe"
OUT_ROOT="$REPO_ROOT/dist"
DEV_APK=""
UNSIGNED_APK=""
SKIP_APK_BUILD=0
MAKE_ZIP=1

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      VERSION="$2"
      shift 2
      ;;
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
    --no-zip)
      MAKE_ZIP=0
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

PKG_NAME="DualPad-v${VERSION}"
PKG_DIR="$OUT_ROOT/$PKG_NAME"
UNSIGNED_DIR="$OUT_ROOT/unsigned"
ZIP_PATH="$OUT_ROOT/${PKG_NAME}.zip"
rm -rf "$PKG_DIR"
rm -f "$ZIP_PATH" "${ZIP_PATH}.sha256"
mkdir -p "$PKG_DIR/windows" "$PKG_DIR/android" "$PKG_DIR/docs" "$UNSIGNED_DIR"

# 1. Stage adjacent Windows executable + launcher
cp -f "$WIN_EXE" "$PKG_DIR/windows/dualpad-pc.exe"
cp -f "$REPO_ROOT/start.bat" "$PKG_DIR/windows/start.bat"
chmod +x "$PKG_DIR/windows/dualpad-pc.exe"

# 2. Build or copy development-signed testing APK and separate unsigned APK
TMP_UNSIGNED="$UNSIGNED_DIR/${PKG_NAME}-unsigned.apk"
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
  (cd "$UNSIGNED_DIR" && sha256sum "${PKG_NAME}-unsigned.apk" > "${PKG_NAME}-unsigned.apk.sha256")
fi

# 3. Copy documentation into DualPad-v<VERSION>/docs/
cp -f "$REPO_ROOT/README.md" "$PKG_DIR/docs/README.md"
cp -f "$REPO_ROOT/CHANGELOG.md" "$PKG_DIR/docs/CHANGELOG.md"
cp -f "$REPO_ROOT/docs/troubleshooting.md" "$PKG_DIR/docs/TROUBLESHOOTING.md"
cp -f "$REPO_ROOT/docs/security.md" "$PKG_DIR/docs/security.md"
cp -f "$REPO_ROOT/docs/protocol-v1.1.md" "$PKG_DIR/docs/protocol-v1.1.md"
cp -f "$REPO_ROOT/docs/migration-v1.1.md" "$PKG_DIR/docs/migration-v1.1.md"
cp -f "$REPO_ROOT/docs/testing.md" "$PKG_DIR/docs/testing.md"

if [[ -f "$REPO_ROOT/docs/INSTALL-BETA.md" ]]; then
  cp -f "$REPO_ROOT/docs/INSTALL-BETA.md" "$PKG_DIR/docs/INSTALL.md"
else
  cp -f "$REPO_ROOT/docs/building.md" "$PKG_DIR/docs/INSTALL.md"
fi

if [[ -f "$REPO_ROOT/docs/RELEASE-NOTES-v${VERSION}.md" ]]; then
  cp -f "$REPO_ROOT/docs/RELEASE-NOTES-v${VERSION}.md" "$PKG_DIR/docs/RELEASE-NOTES.md"
elif [[ -f "$REPO_ROOT/docs/RELEASE-NOTES-v1.1.0-beta.1.md" ]]; then
  cp -f "$REPO_ROOT/docs/RELEASE-NOTES-v1.1.0-beta.1.md" "$PKG_DIR/docs/RELEASE-NOTES.md"
fi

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

# 6. Create complete testing ZIP + checksum (optional, default ON)
if [[ "$MAKE_ZIP" -eq 1 ]]; then
  if command -v zip >/dev/null 2>&1; then
    (cd "$OUT_ROOT" && zip -r -q "${PKG_NAME}.zip" "$PKG_NAME")
  else
    python3 - "$OUT_ROOT" "$PKG_NAME" "$ZIP_PATH" <<'PY'
import os, sys, zipfile
out_root, pkg_name, zip_path = sys.argv[1], sys.argv[2], sys.argv[3]
base = os.path.join(out_root, pkg_name)
with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED) as zf:
    for root, _, files in os.walk(base):
        for fn in sorted(files):
            full = os.path.join(root, fn)
            rel = os.path.relpath(full, out_root)
            zf.write(full, rel)
PY
  fi
  (cd "$OUT_ROOT" && sha256sum "${PKG_NAME}.zip" > "${PKG_NAME}.zip.sha256" && sha256sum -c "${PKG_NAME}.zip.sha256")
  echo "TESTING ZIP: $ZIP_PATH"
fi

echo "SUCCESS: Packaged testing bundle at $PKG_DIR"
if [[ -f "$TMP_UNSIGNED" ]]; then
  echo "SEPARATE UNSIGNED APK: $TMP_UNSIGNED"
fi
