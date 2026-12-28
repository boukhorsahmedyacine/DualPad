#!/usr/bin/env bash
set -euo pipefail

MODE="unsigned"
OUT_PATH=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dev-sign)
      MODE="dev"
      shift
      ;;
    --unsigned)
      MODE="unsigned"
      shift
      ;;
    --out)
      OUT_PATH="$2"
      shift 2
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

JAVA_HOME="${JAVA_HOME:-/usr/lib/jvm/java-21-openjdk-amd64}"
ANDROID_HOME="${ANDROID_HOME:-/opt/android-sdk}"
BUILD_TOOLS="${BUILD_TOOLS:-$ANDROID_HOME/build-tools/35.0.0}"
ANDROID_JAR="${ANDROID_JAR:-$ANDROID_HOME/platforms/android-34/android.jar}"
ZXING_JAR="${ZXING_JAR:-/usr/share/java/core-3.4.1.jar}"

for req in "$JAVA_HOME/bin/javac" "$JAVA_HOME/bin/jar" "$JAVA_HOME/bin/keytool" \
           "$BUILD_TOOLS/aapt2" "$BUILD_TOOLS/d8" "$BUILD_TOOLS/zipalign" "$BUILD_TOOLS/apksigner" \
           "$ANDROID_JAR" "$ZXING_JAR"; do
  if [[ ! -e "$req" ]]; then
    echo "ERROR: Missing required tool or file: $req" >&2
    exit 1
  fi
done

if [[ -n "$OUT_PATH" && "$OUT_PATH" != /* ]]; then
  OUT_PATH="$PWD/$OUT_PATH"
fi

WORK="$(mktemp -d -t dualpad-apk-XXXXXX)"
trap 'rm -rf "$WORK"' EXIT

mkdir -p "$WORK/gen" "$WORK/classes" "$WORK/dex"
cp -a "$REPO_ROOT/android/AndroidManifest.xml" "$REPO_ROOT/android/res" "$REPO_ROOT/android/src" "$WORK/"

pushd "$WORK" >/dev/null

echo "[1/6] Compiling resources (aapt2)..."
"$BUILD_TOOLS/aapt2" compile --dir res -o res.zip

echo "[2/6] Linking resources & manifest..."
"$BUILD_TOOLS/aapt2" link -o unsigned.apk -I "$ANDROID_JAR" --manifest AndroidManifest.xml --java gen res.zip

echo "[3/6] Compiling Java sources (Java 11 bytecode, min API 26)..."
mapfile -t JAVA_FILES < <(find gen src -name '*.java' | sort)
"$JAVA_HOME/bin/javac" --release 11 -encoding UTF-8 -classpath "$ANDROID_JAR:$ZXING_JAR" -d classes "${JAVA_FILES[@]}"

echo "[4/6] Packing classes & dexing + ZXing (d8)..."
"$JAVA_HOME/bin/jar" cf app-classes.jar -C classes .
"$BUILD_TOOLS/d8" --release --min-api 26 --lib "$ANDROID_JAR" --output dex app-classes.jar "$ZXING_JAR"

echo "[5/6] Packaging classes.dex & aligning APK..."
"$JAVA_HOME/bin/jar" uf unsigned.apk -C dex classes.dex
"$BUILD_TOOLS/zipalign" -f -p 4 unsigned.apk aligned.apk
"$BUILD_TOOLS/zipalign" -c -p 4 aligned.apk

if [[ -n "${DUALPAD_KEYSTORE:-}" && -n "${DUALPAD_KEYSTORE_PASS:-}" ]]; then
  if [[ ! -f "$DUALPAD_KEYSTORE" ]]; then
    echo "ERROR: DUALPAD_KEYSTORE does not exist: $DUALPAD_KEYSTORE" >&2
    exit 1
  fi
  FINAL_NAME="DualPad-v1.2.0-beta.1.apk"
  echo "[6/6] Signing with configured production keystore & verifying..."
  "$BUILD_TOOLS/apksigner" sign \
    --ks "$DUALPAD_KEYSTORE" \
    --ks-pass env:DUALPAD_KEYSTORE_PASS \
    --ks-key-alias "${DUALPAD_KEY_ALIAS:-dualpad}" \
    --out "$FINAL_NAME" aligned.apk
  "$BUILD_TOOLS/apksigner" verify --verbose "$FINAL_NAME"
  SIGN_STATUS="SIGNED (configured keystore)"
elif [[ "$MODE" == "dev" ]]; then
  FINAL_NAME="DualPad-v1.2.0-beta.1-dev-signed.apk"
  echo "[6/6] Signing with ephemeral DEV-ONLY key (NOT for production)..."
  DUALPAD_DEV_KS_PASS="$(openssl rand -hex 16 2>/dev/null || head -c 16 /dev/urandom | od -An -tx1 | tr -d ' \n')"
  export DUALPAD_DEV_KS_PASS
  "$JAVA_HOME/bin/keytool" -genkeypair -keystore "$WORK/dev-only.jks" -alias dev \
    -keyalg RSA -keysize 2048 -validity 30 \
    -storepass:env DUALPAD_DEV_KS_PASS -keypass:env DUALPAD_DEV_KS_PASS \
    -dname "CN=DualPad Dev Only, OU=Development, O=DualPad, C=US" >/dev/null 2>&1
  "$BUILD_TOOLS/apksigner" sign \
    --ks "$WORK/dev-only.jks" \
    --ks-pass env:DUALPAD_DEV_KS_PASS \
    --ks-key-alias dev \
    --out "$FINAL_NAME" aligned.apk
  unset DUALPAD_DEV_KS_PASS
  "$BUILD_TOOLS/apksigner" verify --verbose "$FINAL_NAME"
  SIGN_STATUS="DEV-SIGNED ONLY (ephemeral key; NOT production)"
else
  FINAL_NAME="DualPad-v1.2.0-beta.1-unsigned.apk"
  cp -f aligned.apk "$FINAL_NAME"
  echo "[6/6] Produced aligned UNSIGNED APK (no signing credentials provided)."
  SIGN_STATUS="UNSIGNED"
fi

echo "Verifying APK archive contents..."
APK_LIST="$(unzip -l "$FINAL_NAME")"
grep -q 'classes.dex' <<<"$APK_LIST"
grep -q 'AndroidManifest.xml' <<<"$APK_LIST"

DEST="${OUT_PATH:-$REPO_ROOT/$FINAL_NAME}"
mkdir -p "$(dirname "$DEST")"
cp -f "$FINAL_NAME" "$DEST"
SIZE="$(wc -c < "$DEST" | tr -d ' ')"
SHA="$(sha256sum "$DEST" | awk '{print $1}')"
echo "SUCCESS: $DEST ($SIZE bytes) [$SIGN_STATUS]"
echo "SHA-256: $SHA"
popd >/dev/null
