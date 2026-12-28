#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

TMP_CHK=""
TMP_REP=""
cleanup_pkg_tmp() {
  if [[ -n "$TMP_CHK" && -d "$TMP_CHK" ]]; then
    git -C "$REPO_ROOT" worktree remove --force "$TMP_CHK" >/dev/null 2>&1 || rm -rf "$TMP_CHK"
  fi
  if [[ -n "$TMP_REP" && -d "$TMP_REP" ]]; then
    rm -rf "$TMP_REP"
  fi
}
trap cleanup_pkg_tmp EXIT

VERSION="1.2.0-beta.1"
WIN_EXE="$REPO_ROOT/pc/target/x86_64-pc-windows-gnu/release/dualpad-pc.exe"
OUT_ROOT="$REPO_ROOT/dist"
DEV_APK=""
UNSIGNED_APK=""
BASELINE_COMMIT="b3fb646daa90c70a2baa919be36340a2ea285550"
REPORT_DIR=""
SKIP_APK_BUILD=0
MAKE_ZIP=1
FULL_BETA=0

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
    --baseline)
      BASELINE_COMMIT="$2"
      shift 2
      ;;
    --report-dir)
      REPORT_DIR="$2"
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
    --full-beta)
      FULL_BETA=1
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

make_zip_dir() {
  local base_parent="$1"
  local entry="$2"
  local zip_out="$3"
  rm -f "$zip_out"
  if command -v zip >/dev/null 2>&1; then
    (cd "$base_parent" && zip -r -q "$zip_out" "$entry")
  else
    python3 - "$base_parent" "$entry" "$zip_out" <<'PY'
import os, sys, zipfile
parent, entry, zip_out = sys.argv[1], sys.argv[2], sys.argv[3]
target = os.path.join(parent, entry)
with zipfile.ZipFile(zip_out, "w", zipfile.ZIP_DEFLATED) as zf:
    for root, _, files in os.walk(target):
        for fn in sorted(files):
            full = os.path.join(root, fn)
            zf.write(full, os.path.relpath(full, parent))
PY
  fi
}

WIN_EXE="$(resolve_abs "$WIN_EXE")"
OUT_ROOT="$(resolve_abs "$OUT_ROOT")"
[[ -n "$DEV_APK" ]] && DEV_APK="$(resolve_abs "$DEV_APK")"
[[ -n "$UNSIGNED_APK" ]] && UNSIGNED_APK="$(resolve_abs "$UNSIGNED_APK")"
[[ -n "$REPORT_DIR" ]] && REPORT_DIR="$(resolve_abs "$REPORT_DIR")"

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
for doc in troubleshooting.md security.md protocol-v1.1.md protocol-v1.2.md \
           migration-v1.1.md migration-v1.2.md testing.md controller-modes.md \
           pes-compatibility.md profiles.md windows-desktop.md android-controls.md; do
  if [[ -f "$REPO_ROOT/docs/$doc" ]]; then
    cp -f "$REPO_ROOT/docs/$doc" "$PKG_DIR/docs/$doc"
  fi
done
if [[ -f "$REPO_ROOT/docs/INSTALL-BETA.md" ]]; then
  cp -f "$REPO_ROOT/docs/INSTALL-BETA.md" "$PKG_DIR/docs/INSTALL.md"
else
  cp -f "$REPO_ROOT/docs/building.md" "$PKG_DIR/docs/INSTALL.md"
fi
if [[ -f "$REPO_ROOT/docs/RELEASE-NOTES-v${VERSION}.md" ]]; then
  cp -f "$REPO_ROOT/docs/RELEASE-NOTES-v${VERSION}.md" "$PKG_DIR/docs/RELEASE-NOTES.md"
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

# 5. Compute and verify SHA256SUMS.txt inside testing bundle
(
  cd "$PKG_DIR"
  find . -type f ! -name 'SHA256SUMS.txt' | sort | sed 's|^\./||' | xargs sha256sum > SHA256SUMS.txt
  sha256sum -c SHA256SUMS.txt
)

# 6. Create testing ZIP + checksum
if [[ "$MAKE_ZIP" -eq 1 ]]; then
  make_zip_dir "$OUT_ROOT" "$PKG_NAME" "$ZIP_PATH"
  (cd "$OUT_ROOT" && sha256sum "${PKG_NAME}.zip" > "${PKG_NAME}.zip.sha256" && sha256sum -c "${PKG_NAME}.zip.sha256")
  echo "TESTING ZIP: $ZIP_PATH"
fi

# 7. Optional --full-beta producing all 9 Phase 31 beta artifacts in OUT_ROOT
if [[ "$FULL_BETA" -eq 1 ]]; then
  echo "[full-beta] Generating all 9 release artifacts in $OUT_ROOT..."
  cp -f "$ZIP_PATH" "$OUT_ROOT/${PKG_NAME}-testing.zip"
  make_zip_dir "$PKG_DIR" "windows" "$OUT_ROOT/${PKG_NAME}-windows-x64.zip"
  cp -f "$PKG_DIR/android/DualPad.apk" "$OUT_ROOT/${PKG_NAME}-dev-signed.apk"
  if [[ -f "$TMP_UNSIGNED" ]]; then
    cp -f "$TMP_UNSIGNED" "$OUT_ROOT/${PKG_NAME}-unsigned.apk"
  fi

  # Clean source archive from git HEAD
  git -C "$REPO_ROOT" archive --format=zip --prefix="${PKG_NAME}-src/" -o "$OUT_ROOT/${PKG_NAME}-source.zip" HEAD

  # Verifiable git bundle (current branch + preserved v1.1 branch if present)
  BUNDLE_REFS=("HEAD")
  if git -C "$REPO_ROOT" show-ref --verify --quiet refs/heads/feat/v1.1-stability-security; then
    BUNDLE_REFS+=("refs/heads/feat/v1.1-stability-security")
  fi
  if git -C "$REPO_ROOT" show-ref --verify --quiet refs/heads/feat/v1.2-multi-controller; then
    BUNDLE_REFS+=("refs/heads/feat/v1.2-multi-controller")
  fi
  git -C "$REPO_ROOT" bundle create "$OUT_ROOT/${PKG_NAME}-repository.bundle" "${BUNDLE_REFS[@]}"
  git -C "$REPO_ROOT" bundle verify "$OUT_ROOT/${PKG_NAME}-repository.bundle"

  # Verified v1.1 -> v1.2 patch against baseline commit
  if git -C "$REPO_ROOT" cat-file -e "${BASELINE_COMMIT}^{commit}" 2>/dev/null; then
    PATCH_PATH="$OUT_ROOT/DualPad-v1.1-to-v1.2.patch"
    git -C "$REPO_ROOT" diff --binary "$BASELINE_COMMIT" HEAD > "$PATCH_PATH"
    TMP_CHK="$(mktemp -d)"
    git -C "$REPO_ROOT" worktree add --detach "$TMP_CHK" "$BASELINE_COMMIT" >/dev/null
    git -C "$TMP_CHK" apply --check "$PATCH_PATH"
    git -C "$REPO_ROOT" worktree remove --force "$TMP_CHK" >/dev/null
    TMP_CHK=""
    echo "Verified DualPad-v1.1-to-v1.2.patch cleanly against $BASELINE_COMMIT"
  fi

  # Test report archive (docs verification + any supplied runtime report files)
  TMP_REP="$(mktemp -d)"
  mkdir -p "$TMP_REP/${PKG_NAME}-test-report"
  for f in v1.2-verification.md v1.2-feature-matrix.md v1.2-progress.md; do
    [[ -f "$REPO_ROOT/docs/$f" ]] && cp -f "$REPO_ROOT/docs/$f" "$TMP_REP/${PKG_NAME}-test-report/"
  done
  if [[ -n "$REPORT_DIR" && -d "$REPORT_DIR" ]]; then
    cp -r "$REPORT_DIR"/. "$TMP_REP/${PKG_NAME}-test-report/"
  fi
  make_zip_dir "$TMP_REP" "${PKG_NAME}-test-report" "$OUT_ROOT/${PKG_NAME}-test-report.zip"
  rm -rf "$TMP_REP"
  TMP_REP=""

  # Top-level SHA256SUMS.txt covering all 8 beta artifacts
  (
    cd "$OUT_ROOT"
    sha256sum \
      "${PKG_NAME}-testing.zip" \
      "${PKG_NAME}-source.zip" \
      "${PKG_NAME}-windows-x64.zip" \
      "${PKG_NAME}-dev-signed.apk" \
      "${PKG_NAME}-unsigned.apk" \
      "${PKG_NAME}-repository.bundle" \
      "DualPad-v1.1-to-v1.2.patch" \
      "${PKG_NAME}-test-report.zip" > SHA256SUMS.txt
    sha256sum -c SHA256SUMS.txt
  )
fi

echo "SUCCESS: Packaged testing bundle at $PKG_DIR"
if [[ -f "$TMP_UNSIGNED" ]]; then
  echo "SEPARATE UNSIGNED APK: $TMP_UNSIGNED"
fi
