#!/usr/bin/env bash
set -euo pipefail

BIN_PATH="${1:-pc/target/debug/dualpad-pc}"
APK_PATH="${2:-dist/DualPad-v1.1.0-beta.1/android/DualPad.apk}"
LOG_DIR="${3:-emulator-e2e-logs}"

mkdir -p "$LOG_DIR"
BIN_PATH="$(readlink -f "$BIN_PATH")"
APK_PATH="$(readlink -f "$APK_PATH")"

CFG_DIR="$(mktemp -d -t dualpad-emu-cfg-XXXXXX)"
PC_PID=""
cleanup() {
  if [[ -n "$PC_PID" ]]; then
    kill "$PC_PID" 2>/dev/null || true
    wait "$PC_PID" 2>/dev/null || true
  fi
  if declare -F sanitize_dir >/dev/null 2>&1; then
    sanitize_dir || true
  fi
  rm -rf "$CFG_DIR"
}
trap cleanup EXIT

echo "[1/9] Starting DualPad PC Hub ($BIN_PATH)..."
NO_WINDOW=1 HTTP_PORT=3459 UDP_PORT=3460 APK_PORT=3461 DUALPAD_CONFIG_DIR="$CFG_DIR" \
  "$BIN_PATH" >"$LOG_DIR/pc-stdout.log" 2>"$LOG_DIR/pc-stderr.log" &
PC_PID=$!

TOKEN=""
for _ in $(seq 1 40); do
  if HTML="$(curl -fsS http://127.0.0.1:3459/ 2>/dev/null)"; then
    TOKEN="$(python3 -c 'import re,sys; m=re.search(r"name=\"dualpad-token\" content=\"([0-9a-f]{64})\"", sys.stdin.read()); print(m.group(1) if m else "")' <<<"$HTML")"
    if [[ -n "$TOKEN" ]]; then
      break
    fi
  fi
  sleep 0.25
done
if [[ -z "$TOKEN" ]]; then
  echo "ERROR: PC Hub failed to start" >&2
  cat "$LOG_DIR/pc-stderr.log" >&2 || true
  exit 1
fi

echo "[2/9] Installing APK ($APK_PATH) on emulator..."
adb wait-for-device
adb shell settings put global window_animation_scale 0 || true
adb shell settings put global transition_animation_scale 0 || true
adb shell settings put global animator_duration_scale 0 || true
adb logcat -c || true
adb install -r "$APK_PATH"

sanitize_file() {
  local f="$1"
  [[ -f "$f" ]] || return 0
  python3 - "$f" "${CODE:-}" "${TOKEN:-}" <<'PY'
import sys
path, code, token = sys.argv[1], sys.argv[2], sys.argv[3]
data = open(path, "r", encoding="utf-8", errors="replace").read()
changed = False
if code and code in data:
    data = data.replace(code, "[REDACTED_PAIRING_CODE]")
    changed = True
if token and token in data:
    data = data.replace(token, "[REDACTED_ADMIN_TOKEN]")
    changed = True
if changed:
    with open(path, "w", encoding="utf-8") as fh:
        fh.write(data)
PY
}

sanitize_dir() {
  [[ -d "$LOG_DIR" ]] || return 0
  local f
  for f in "$LOG_DIR"/*; do
    [[ -f "$f" ]] || continue
    case "$f" in
      *.png|*.jpg|*.jpeg|*.apk|*.zip) continue ;;
      *) sanitize_file "$f" ;;
    esac
  done
}

dump_ui() {
  local name="$1"
  adb shell uiautomator dump /sdcard/window_dump.xml >/dev/null
  adb pull /sdcard/window_dump.xml "$LOG_DIR/${name}.xml" >/dev/null
  sanitize_file "$LOG_DIR/${name}.xml"
}

hide_ime() {
  if adb shell dumpsys input_method 2>/dev/null | grep -q "mInputShown=true"; then
    adb shell input keyevent 4 || true
    sleep 0.3
  fi
}

log_resumed() {
  local label="$1"
  echo "--- Resumed activity ($label) ---"
  adb shell dumpsys activity activities 2>/dev/null | grep -E "mResumedActivity|topResumedActivity" | head -n 5 || true
}

center_of_desc() {
  local file="$1"
  local desc="$2"
  python3 - "$file" "$desc" <<'PY'
import re, sys, xml.etree.ElementTree as ET
tree = ET.parse(sys.argv[1])
desc = sys.argv[2]
for node in tree.iter("node"):
    if node.attrib.get("content-desc") == desc:
        b = node.attrib.get("bounds", "")
        m = re.match(r"\[(\d+),(\d+)\]\[(\d+),(\d+)\]", b)
        if m:
            x1, y1, x2, y2 = map(int, m.groups())
            print(f"{(x1+x2)//2} {(y1+y2)//2}")
            sys.exit(0)
sys.exit(1)
PY
}

echo "[3/9] Launching MainActivity and verifying UI tree..."
adb shell am start -W -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -f 0x10200000 -n com.dualpad.controller/.MainActivity
sleep 2
dump_ui "main_initial"

for desc in dualpad_ip dualpad_port dualpad_code dualpad_pair_btn; do
  if ! center_of_desc "$LOG_DIR/main_initial.xml" "$desc" >/dev/null; then
    echo "INFO: $desc not in initial viewport; scrolling down to confirm..."
    adb shell input swipe 540 1600 540 500 300
    sleep 1
    dump_ui "main_scrolled"
    if ! center_of_desc "$LOG_DIR/main_scrolled.xml" "$desc" >/dev/null; then
      echo "ERROR: Missing UI element content-desc=$desc" >&2
      exit 1
    fi
  fi
done

echo "[4/9] Requesting live 6-digit manual pairing code from PC Hub..."
MANUAL_JSON="$(curl -fsS -X POST -H "X-DualPad-Token: $TOKEN" -H "Content-Type: application/json" http://127.0.0.1:3459/api/pair/manual)"
CODE="$(python3 -c 'import json,sys; print(json.load(sys.stdin)["code"])' <<<"$MANUAL_JSON")"
if [[ ! "$CODE" =~ ^[0-9]{6}$ ]]; then
  echo "ERROR: PC Hub did not return a valid 6-digit pairing code" >&2
  exit 1
fi
echo "Manual pairing code received (value redacted from logs)."

# Scroll back to top if needed and enter host + code
adb shell input swipe 540 500 540 1600 300
sleep 1
dump_ui "main_form"

read -r IP_X IP_Y < <(center_of_desc "$LOG_DIR/main_form.xml" "dualpad_ip")
adb shell input tap "$IP_X" "$IP_Y"
adb shell input text "10.0.2.2"
hide_ime
sleep 0.5

dump_ui "main_after_ip"
read -r CODE_X CODE_Y < <(center_of_desc "$LOG_DIR/main_after_ip.xml" "dualpad_code")
adb shell input tap "$CODE_X" "$CODE_Y"
adb shell input text "$CODE"
hide_ime
sleep 0.5

adb shell input swipe 540 1600 540 400 300
sleep 1
dump_ui "main_before_pair"
read -r PAIR_X PAIR_Y < <(center_of_desc "$LOG_DIR/main_before_pair.xml" "dualpad_pair_btn")
adb shell input tap "$PAIR_X" "$PAIR_Y"

echo "[5/9] Waiting for emulator PAIR_REQ in PC pendingApprovals..."
REQ_ID=""
for _ in $(seq 1 40); do
  INFO="$(curl -fsS http://127.0.0.1:3459/api/info)"
  REQ_ID="$(python3 -c 'import json,sys; a=json.load(sys.stdin).get("pendingApprovals",[]); print(a[0]["requestId"] if a else "")' <<<"$INFO")"
  if [[ -n "$REQ_ID" ]]; then
    break
  fi
  sleep 0.5
done
if [[ -z "$REQ_ID" ]]; then
  echo "ERROR: Emulator did not send manual pairing request to PC Hub" >&2
  curl -fsS http://127.0.0.1:3459/api/info >"$LOG_DIR/pc-info-fail.json" || true
  adb logcat -d >"$LOG_DIR/logcat.txt" || true
  exit 1
fi
echo "Approved pending requestId=$REQ_ID as Player 1"
curl -fsS -X POST -H "X-DualPad-Token: $TOKEN" -H "Content-Type: application/json" \
  -d "{\"requestId\":\"$REQ_ID\",\"slot\":1}" http://127.0.0.1:3459/api/pair/approve >/dev/null

echo "[6/9] Verifying Player 1 connects and sends touch reports from GamepadView..."
CONNECTED=0
for _ in $(seq 1 30); do
  INFO="$(curl -fsS http://127.0.0.1:3459/api/info)"
  if python3 -c 'import json,sys; p=json.load(sys.stdin)["players"][0]; sys.exit(0 if p["connected"] else 1)' <<<"$INFO"; then
    CONNECTED=1
    break
  fi
  sleep 0.5
done
if [[ "$CONNECTED" -ne 1 ]]; then
  echo "ERROR: Emulator Player 1 did not transition to connected" >&2
  adb logcat -d >"$LOG_DIR/logcat.txt" || true
  exit 1
fi
# Touch GamepadView briefly and confirm packetsPerSec > 0
log_resumed "step6-connected"
adb shell input swipe 300 500 450 500 250 || true
sleep 1.2
INFO="$(curl -fsS http://127.0.0.1:3459/api/info)"
echo "$INFO" >"$LOG_DIR/pc-info-connected.json"
python3 -c 'import json,sys; p=json.load(sys.stdin)["players"][0]; pps=p["packetsPerSec"]; assert p["connected"], "not connected"; assert pps > 0, f"expected packetsPerSec > 0 got {pps}"' <<<"$INFO"
echo "Player 1 live! $(python3 -c 'import json,sys; p=json.load(sys.stdin)["players"][0]; print(p["deviceName"], p["packetsPerSec"], "Hz")' <<<"$INFO")"

echo "[7/9] Testing lifecycle pause (HOME key)..."
adb shell input keyevent KEYCODE_HOME
PAUSED=0
for _ in $(seq 1 20); do
  INFO="$(curl -fsS http://127.0.0.1:3459/api/info)"
  if python3 -c 'import json,sys; p=json.load(sys.stdin)["players"][0]; sys.exit(0 if (not p["connected"] and p["connectionState"]=="paused") else 1)' <<<"$INFO"; then
    PAUSED=1
    break
  fi
  sleep 0.5
done
log_resumed "step7-paused"
if [[ "$PAUSED" -ne 1 ]]; then
  echo "ERROR: HOME pause did not cleanly disconnect/pause Player 1" >&2
  curl -fsS http://127.0.0.1:3459/api/info >"$LOG_DIR/pc-info-pause-fail.json" || true
  adb logcat -d >"$LOG_DIR/logcat.txt" || true
  exit 1
fi
echo "Lifecycle pause verified (connectionState=paused)."

echo "[8/9] Testing lifecycle resume (bring app back to foreground)..."
adb shell am start -W -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -f 0x10200000 -n com.dualpad.controller/.MainActivity
RESUMED=0
for _ in $(seq 1 30); do
  INFO="$(curl -fsS http://127.0.0.1:3459/api/info)"
  if python3 -c 'import json,sys; p=json.load(sys.stdin)["players"][0]; sys.exit(0 if p["connected"] else 1)' <<<"$INFO"; then
    RESUMED=1
    break
  fi
  sleep 0.5
done
log_resumed "step8-resumed"
if [[ "$RESUMED" -ne 1 ]]; then
  echo "ERROR: Resuming GamepadActivity did not re-establish authenticated session" >&2
  curl -fsS http://127.0.0.1:3459/api/info >"$LOG_DIR/pc-info-resume-fail.json" || true
  adb logcat -d >"$LOG_DIR/logcat.txt" || true
  exit 1
fi
echo "Lifecycle resume reconnect verified."

echo "[9/9] Testing authoritative manual PC disconnect persistence (wait 12s)..."
curl -fsS -X POST -H "X-DualPad-Token: $TOKEN" http://127.0.0.1:3459/api/players/1/disconnect >/dev/null
sleep 12
INFO="$(curl -fsS http://127.0.0.1:3459/api/info)"
echo "$INFO" >"$LOG_DIR/pc-info-after-disconnect.json"
python3 -c 'import json,sys; d=json.load(sys.stdin); assert not d["players"][0]["connected"], "emulator auto-reconnected after manual PC disconnect!"; assert d["pairedDevices"][0]["manuallyDisconnected"], "manuallyDisconnected flag missing"' <<<"$INFO"
echo "Manual disconnect persistence verified after 12 seconds."

adb logcat -d >"$LOG_DIR/logcat.txt"
sanitize_dir
if [[ -n "$CODE" ]] && grep -rqF "$CODE" "$LOG_DIR" 2>/dev/null; then
  echo "ERROR: Pairing code leaked into emulator logs/UI dumps!" >&2
  exit 1
fi
if [[ -n "$TOKEN" ]] && grep -rqF "$TOKEN" "$LOG_DIR" 2>/dev/null; then
  echo "ERROR: Admin token leaked into emulator logs/UI dumps!" >&2
  exit 1
fi
if grep -E "FATAL EXCEPTION|ANR in com\.dualpad\.controller" "$LOG_DIR/logcat.txt"; then
  echo "ERROR: Crash or ANR detected in logcat!" >&2
  exit 1
fi
echo "SUCCESS: Android emulator E2E lifecycle, pairing, pause/resume, manual disconnect, and credential-redaction checks passed with zero crashes/ANRs."
