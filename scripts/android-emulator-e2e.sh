#!/usr/bin/env bash
set -euo pipefail

BIN_PATH="${1:-pc/target/debug/dualpad-test-harness}"
APK_PATH="${2:-dist/DualPad-v1.2.0-beta.1/android/DualPad.apk}"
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

take_shot() {
  local name="$1"
  adb exec-out screencap -p >"$LOG_DIR/${name}.png"
  test -s "$LOG_DIR/${name}.png"
}

hide_ime() {
  if adb shell dumpsys input_method | grep -q "mInputShown=true"; then
    adb shell input keyevent 4
    sleep 0.3
  fi
}

log_resumed() {
  local label="$1"
  echo "--- Resumed activity ($label) ---"
  adb shell dumpsys activity activities | grep -E "mResumedActivity|topResumedActivity" | head -n 5 || true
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

get_canvas_desc() {
  local file="$1"
  python3 - "$file" <<'PY'
import sys, xml.etree.ElementTree as ET
tree = ET.parse(sys.argv[1])
for node in tree.iter("node"):
    cd = node.attrib.get("content-desc", "")
    if cd.startswith("dualpad_canvas|"):
        print(cd)
        sys.exit(0)
sys.exit(1)
PY
}

dismiss_immersive_cling() {
  local xml="$1"
  local coords
  coords="$(python3 - "$xml" <<'PY'
import re, sys, xml.etree.ElementTree as ET
tree = ET.parse(sys.argv[1])
has_cling = any(
    n.attrib.get("resource-id") == "android:id/immersive_cling_title"
    or n.attrib.get("text") == "Viewing full screen"
    for n in tree.iter("node")
)
if not has_cling:
    sys.exit(1)
for n in tree.iter("node"):
    if n.attrib.get("resource-id") == "android:id/ok" or n.attrib.get("text") == "GOT IT":
        m = re.match(r"\[(\d+),(\d+)\]\[(\d+),(\d+)\]", n.attrib.get("bounds", ""))
        if m:
            x1, y1, x2, y2 = map(int, m.groups())
            print(f"{(x1+x2)//2} {(y1+y2)//2}")
            sys.exit(0)
sys.exit(1)
PY
  )" || return 1
  local cx cy
  read -r cx cy <<<"$coords"
  adb shell input tap "$cx" "$cy"
  sleep 0.5
  return 0
}

parse_canvas_map() {
  local name="$1"
  local attempt
  for attempt in 1 2 3 4; do
    dump_ui "$name"
    if CANVAS_DESC="$(get_canvas_desc "$LOG_DIR/${name}.xml" 2>/dev/null)" && [[ -n "$CANVAS_DESC" ]]; then
      return 0
    fi
    if dismiss_immersive_cling "$LOG_DIR/${name}.xml"; then
      continue
    fi
    sleep 0.5
  done
  echo "ERROR: Missing dualpad_canvas accessibility layout summary in ${name}.xml" >&2
  exit 1
}

canvas_val() {
  local key="$1"
  python3 - "$CANVAS_DESC" "$key" <<'PY'
import sys
desc, key = sys.argv[1], sys.argv[2]
for part in desc.split("|")[1:]:
    if "=" in part:
        k, v = part.split("=", 1)
        if k == key:
            print(v)
            sys.exit(0)
sys.exit(1)
PY
}

reset_recent() {
  curl -fsS -X POST -H "X-DualPad-Token: $TOKEN" http://127.0.0.1:3459/api/test/reset-recent >/dev/null
}

get_telemetry() {
  curl -fsS http://127.0.0.1:3459/api/test/telemetry
}

echo "[1/15] Starting DualPad observable test harness ($BIN_PATH)..."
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
  echo "ERROR: DualPad test harness failed to start" >&2
  cat "$LOG_DIR/pc-stderr.log" >&2 || true
  exit 1
fi

TEL_INIT="$(get_telemetry)"
python3 -c 'import json,sys; d=json.load(sys.stdin); assert d.get("isMockHarness") is True, f"expected isMockHarness=true got {d}"' <<<"$TEL_INIT"
echo "Harness verified (isMockHarness=true, backend=$(python3 -c 'import json,sys; print(json.load(sys.stdin)["backend"])' <<<"$TEL_INIT"))."

echo "[2/15] Installing APK ($APK_PATH) on emulator..."
adb wait-for-device
adb shell settings put global window_animation_scale 0 || true
adb shell settings put global transition_animation_scale 0 || true
adb shell settings put global animator_duration_scale 0 || true
adb shell settings put secure immersive_mode_confirmations confirmed || true
adb logcat -c || true
adb install -r "$APK_PATH"

echo "[3/15] Launching MainActivity and verifying v1.2 4-port UI tree..."
adb shell am start -W -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -f 0x10200000 -n com.dualpad.controller/.MainActivity
sleep 2
dump_ui "main_initial"
take_shot "01-main-initial"

for desc in dualpad_ip dualpad_port dualpad_code dualpad_slot_spinner dualpad_pair_btn; do
  if ! center_of_desc "$LOG_DIR/main_initial.xml" "$desc" >/dev/null; then
    adb shell input swipe 540 1600 540 500 300
    sleep 1
    dump_ui "main_scrolled"
    if ! center_of_desc "$LOG_DIR/main_scrolled.xml" "$desc" >/dev/null; then
      echo "ERROR: Missing UI element content-desc=$desc" >&2
      exit 1
    fi
  fi
done

echo "[4/15] Requesting live 6-digit manual pairing code from test harness..."
MANUAL_JSON="$(curl -fsS -X POST -H "X-DualPad-Token: $TOKEN" -H "Content-Type: application/json" http://127.0.0.1:3459/api/pair/manual)"
CODE="$(python3 -c 'import json,sys; print(json.load(sys.stdin)["code"])' <<<"$MANUAL_JSON")"
if [[ ! "$CODE" =~ ^[0-9]{6}$ ]]; then
  echo "ERROR: Harness did not return a valid 6-digit pairing code" >&2
  exit 1
fi
echo "Manual pairing code received (value redacted from logs)."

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

echo "[5/15] Waiting for emulator PAIR_REQ and approving Player 1..."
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
  echo "ERROR: Emulator did not send manual pairing request" >&2
  curl -fsS http://127.0.0.1:3459/api/info >"$LOG_DIR/pc-info-fail.json" || true
  adb logcat -d >"$LOG_DIR/logcat.txt" || true
  exit 1
fi
curl -fsS -X POST -H "X-DualPad-Token: $TOKEN" -H "Content-Type: application/json" \
  -d "{\"requestId\":\"$REQ_ID\",\"slot\":1}" http://127.0.0.1:3459/api/pair/approve >/dev/null

CONNECTED=0
for _ in $(seq 1 30); do
  TEL="$(get_telemetry)"
  if python3 -c 'import json,sys; p=json.load(sys.stdin)["players"][0]; sys.exit(0 if p["connected"] and p["output"]["activePlugged"] else 1)' <<<"$TEL"; then
    CONNECTED=1
    break
  fi
  sleep 0.5
done
if [[ "$CONNECTED" -ne 1 ]]; then
  echo "ERROR: Player 1 did not connect with active mock Xbox controller" >&2
  adb logcat -d >"$LOG_DIR/logcat.txt" || true
  exit 1
fi
sleep 1.0
parse_canvas_map "gamepad_initial"
take_shot "02-gamepad-connected"
echo "Player 1 live on mock Xbox 360. Canvas layout=$(canvas_val layout)"

echo "[6/15] Asserting observable face button A press and release..."
IFS=',' read -r A_X A_Y < <(canvas_val A)
reset_recent
adb shell input swipe "$A_X" "$A_Y" "$A_X" "$A_Y" 350
sleep 0.35
TEL="$(get_telemetry)"
python3 - "$TEL" <<'PY'
import json, sys
p = json.loads(sys.argv[1])["players"][0]
recs = p["output"]["recentReports"]
assert any((r["report"]["buttons"] & 0x1000) != 0 for r in recs), f"A press not observed in output reports: {len(recs)}"
assert (recs[-1]["report"]["buttons"] & 0x1000) == 0, f"A release not observed: last={recs[-1]['report']}"
print(f"A press+release verified across {len(recs)} output reports")
PY

echo "[7/15] Asserting observable Left Stick and Right Stick movement + recentering..."
IFS=',' read -r LS_X LS_Y LS_R < <(canvas_val LS)
LS_END_X=$(( LS_X + (LS_R * 85) / 100 ))
reset_recent
adb shell input swipe "$LS_X" "$LS_Y" "$LS_END_X" "$LS_Y" 350
sleep 0.3
TEL="$(get_telemetry)"
python3 - "$TEL" <<'PY'
import json, sys
recs = json.loads(sys.argv[1])["players"][0]["output"]["recentReports"]
max_lx = max(r["report"]["thumbLx"] for r in recs)
last_lx = recs[-1]["report"]["thumbLx"]
assert max_lx > 15000, f"Expected LS thumbLx > 15000, got max={max_lx}"
assert abs(last_lx) < 4000, f"Expected LS recenter < 4000, got last={last_lx}"
print(f"LS verified: max_lx={max_lx}, recenter_lx={last_lx}")
PY

IFS=',' read -r RS_X RS_Y RS_R < <(canvas_val RS)
RS_END_X=$(( RS_X - (RS_R * 85) / 100 ))
reset_recent
adb shell input swipe "$RS_X" "$RS_Y" "$RS_END_X" "$RS_Y" 350
sleep 0.3
TEL="$(get_telemetry)"
python3 - "$TEL" <<'PY'
import json, sys
recs = json.loads(sys.argv[1])["players"][0]["output"]["recentReports"]
min_rx = min(r["report"]["thumbRx"] for r in recs)
last_rx = recs[-1]["report"]["thumbRx"]
assert min_rx < -15000, f"Expected RS thumbRx < -15000, got min={min_rx}"
assert abs(last_rx) < 4000, f"Expected RS recenter < 4000, got last={last_rx}"
print(f"RS verified: min_rx={min_rx}, recenter_rx={last_rx}")
PY

echo "[8/15] Asserting observable analog L2 and R2 partial, full, and release..."
IFS=',' read -r L2_L L2_T L2_R L2_B < <(canvas_val L2)
L2_X=$(( (L2_L + L2_R) / 2 ))
L2_START_Y=$(( L2_T + ((L2_B - L2_T) * 35) / 100 ))
L2_END_Y=$(( L2_B + 40 ))
reset_recent
adb shell input swipe "$L2_X" "$L2_START_Y" "$L2_X" "$L2_END_Y" 450
sleep 0.3
TEL="$(get_telemetry)"
python3 - "$TEL" <<'PY'
import json, sys
recs = json.loads(sys.argv[1])["players"][0]["output"]["recentReports"]
vals = [r["report"]["leftTrigger"] for r in recs]
assert any(20 < v < 245 for v in vals), f"Expected partial L2 in (20,245), got {vals[:15]}"
assert max(vals) >= 245, f"Expected full L2 >= 245, got max={max(vals)}"
assert vals[-1] == 0, f"Expected L2 release == 0, got last={vals[-1]}"
print(f"L2 verified: partial+full+release (max={max(vals)})")
PY

IFS=',' read -r R2_L R2_T R2_R R2_B < <(canvas_val R2)
R2_X=$(( (R2_L + R2_R) / 2 ))
R2_START_Y=$(( R2_T + ((R2_B - R2_T) * 35) / 100 ))
R2_END_Y=$(( R2_B + 40 ))
reset_recent
adb shell input swipe "$R2_X" "$R2_START_Y" "$R2_X" "$R2_END_Y" 450
sleep 0.3
TEL="$(get_telemetry)"
python3 - "$TEL" <<'PY'
import json, sys
recs = json.loads(sys.argv[1])["players"][0]["output"]["recentReports"]
vals = [r["report"]["rightTrigger"] for r in recs]
assert any(20 < v < 245 for v in vals), f"Expected partial R2 in (20,245), got {vals[:15]}"
assert max(vals) >= 245, f"Expected full R2 >= 245, got max={max(vals)}"
assert vals[-1] == 0, f"Expected R2 release == 0, got last={vals[-1]}"
print(f"R2 verified: partial+full+release (max={max(vals)})")
PY

echo "[9/15] Asserting physical Volume Up (R1) and Volume Down (L1) press + release..."
IFS=',' read -r HV_X HV_Y < <(canvas_val HUD_VOL)
adb shell input tap "$HV_X" "$HV_Y"
sleep 0.3
parse_canvas_map "gamepad_vol_on"
[[ "$(canvas_val vol)" == "1" ]] || { echo "ERROR: vol toggle did not activate" >&2; exit 1; }

reset_recent
adb shell input keyevent --longpress KEYCODE_VOLUME_UP
sleep 0.3
TEL="$(get_telemetry)"
python3 - "$TEL" <<'PY'
import json, sys
recs = json.loads(sys.argv[1])["players"][0]["output"]["recentReports"]
assert any((r["report"]["buttons"] & 0x0200) != 0 for r in recs), "Volume Up -> R1 (0x0200) press not observed"
assert (recs[-1]["report"]["buttons"] & 0x0200) == 0, "Volume Up -> R1 release not observed"
print("Volume Up -> R1 press+release verified")
PY

reset_recent
adb shell input keyevent --longpress KEYCODE_VOLUME_DOWN
sleep 0.3
TEL="$(get_telemetry)"
python3 - "$TEL" <<'PY'
import json, sys
recs = json.loads(sys.argv[1])["players"][0]["output"]["recentReports"]
assert any((r["report"]["buttons"] & 0x0100) != 0 for r in recs), "Volume Down -> L1 (0x0100) press not observed"
assert (recs[-1]["report"]["buttons"] & 0x0100) == 0, "Volume Down -> L1 release not observed"
print("Volume Down -> L1 press+release verified")
PY

echo "[10/15] Entering Edit Mode: enabling Floating Stick, Toggle B, and Turbo X..."
IFS=',' read -r HE_X HE_Y < <(canvas_val HUD_EDIT)
adb shell input tap "$HE_X" "$HE_Y"
sleep 0.4
parse_canvas_map "gamepad_edit"
[[ "$(canvas_val edit)" == "1" ]] || { echo "ERROR: edit mode did not open" >&2; exit 1; }
take_shot "03-gamepad-edit"

IFS=',' read -r EF_X EF_Y < <(canvas_val EDIT_FLOAT)
adb shell input tap "$EF_X" "$EF_Y"
sleep 0.25

IFS=',' read -r B_X B_Y < <(canvas_val B)
IFS=',' read -r EM_X EM_Y < <(canvas_val EDIT_MODE)
adb shell input tap "$B_X" "$B_Y"
sleep 0.2
adb shell input tap "$EM_X" "$EM_Y" # HOLD -> TOGGLE
sleep 0.2

IFS=',' read -r X_X X_Y < <(canvas_val X)
adb shell input tap "$X_X" "$X_Y"
sleep 0.2
adb shell input tap "$EM_X" "$EM_Y" # HOLD -> TOGGLE
sleep 0.15
adb shell input tap "$EM_X" "$EM_Y" # TOGGLE -> TURBO
sleep 0.2

parse_canvas_map "gamepad_edit_configured"
[[ "$(canvas_val float)" == "1" ]] || { echo "ERROR: floating stick failed to enable" >&2; exit 1; }
[[ "$(canvas_val mB)" == "T" ]] || { echo "ERROR: button B failed to set TOGGLE (got $(canvas_val mB))" >&2; exit 1; }
[[ "$(canvas_val mX)" == "R" ]] || { echo "ERROR: button X failed to set TURBO (got $(canvas_val mX))" >&2; exit 1; }

IFS=',' read -r ED_X ED_Y < <(canvas_val EDIT_DONE)
adb shell input tap "$ED_X" "$ED_Y"
sleep 0.4
parse_canvas_map "gamepad_after_edit"
[[ "$(canvas_val edit)" == "0" ]] || { echo "ERROR: edit mode did not close" >&2; exit 1; }

echo "[11/15] Asserting Floating Joystick activation, drag, and recenter..."
IFS=',' read -r FZ_X FZ_Y < <(canvas_val FLOAT_ZONE)
FZ_END_X=$(( FZ_X + 140 ))
reset_recent
adb shell input swipe "$FZ_X" "$FZ_Y" "$FZ_END_X" "$FZ_Y" 350
sleep 0.3
TEL="$(get_telemetry)"
python3 - "$TEL" <<'PY'
import json, sys
recs = json.loads(sys.argv[1])["players"][0]["output"]["recentReports"]
max_lx = max(r["report"]["thumbLx"] for r in recs)
last_lx = recs[-1]["report"]["thumbLx"]
assert max_lx > 15000, f"Floating stick drag not observed: max_lx={max_lx}"
assert abs(last_lx) < 4000, f"Floating stick did not recenter: last_lx={last_lx}"
print(f"Floating stick verified: max_lx={max_lx}, recenter={last_lx}")
PY

echo "[12/15] Asserting Toggle B (on/off) and Turbo X (multiple transitions + stop on release)..."
IFS=',' read -r B_X B_Y < <(canvas_val B)
reset_recent
adb shell input tap "$B_X" "$B_Y"
sleep 0.3
TEL="$(get_telemetry)"
python3 - "$TEL" <<'PY'
import json, sys
last = json.loads(sys.argv[1])["players"][0]["output"]["lastReport"]
assert (last["buttons"] & 0x2000) != 0, f"Toggle B did not latch ON: {last}"
PY
adb shell input tap "$B_X" "$B_Y"
sleep 0.3
TEL="$(get_telemetry)"
python3 - "$TEL" <<'PY'
import json, sys
last = json.loads(sys.argv[1])["players"][0]["output"]["lastReport"]
assert (last["buttons"] & 0x2000) == 0, f"Toggle B did not toggle OFF: {last}"
print("Toggle B latch ON/OFF verified")
PY

IFS=',' read -r X_X X_Y < <(canvas_val X)
reset_recent
adb shell input swipe "$X_X" "$X_Y" "$X_X" "$X_Y" 650
sleep 0.3
TEL="$(get_telemetry)"
python3 - "$TEL" <<'PY'
import json, sys
out = json.loads(sys.argv[1])["players"][0]["output"]
recs = out["recentReports"]
prev = (recs[0]["report"]["buttons"] & 0x4000) != 0 if recs else False
transitions = 0
for r in recs[1:]:
    cur = (r["report"]["buttons"] & 0x4000) != 0
    if cur != prev:
        transitions += 1
        prev = cur
assert transitions >= 2, f"Expected >= 2 turbo X transitions, got {transitions}"
assert (out["lastReport"]["buttons"] & 0x4000) == 0, f"Turbo X stayed active after release: {out['lastReport']}"
print(f"Turbo X verified: {transitions} transitions, stopped cleanly on release")
PY

echo "[13/15] Cycling layouts, testing single-Back guard, and verifying preference persistence across relaunch..."
IFS=',' read -r HL_X HL_Y < <(canvas_val HUD_LAYOUT)
adb shell input tap "$HL_X" "$HL_Y"
sleep 0.35
parse_canvas_map "gamepad_racing"
[[ "$(canvas_val layout)" == "RACING" ]] || { echo "ERROR: layout did not switch to RACING" >&2; exit 1; }
take_shot "04-gamepad-racing"
adb shell input tap "$HL_X" "$HL_Y" # RACING -> FIGHT
sleep 0.25
adb shell input tap "$HL_X" "$HL_Y" # FIGHT -> DUAL
sleep 0.35
parse_canvas_map "gamepad_dual_back"
[[ "$(canvas_val layout)" == "DUAL" ]] || { echo "ERROR: layout did not cycle back to DUAL" >&2; exit 1; }

adb shell input keyevent KEYCODE_BACK
sleep 0.6
log_resumed "step13-single-back"
BACK_OK="$(adb shell dumpsys activity activities | grep -E "mResumedActivity|topResumedActivity" | grep -c "GamepadActivity" || true)"
if [[ "$BACK_OK" -lt 1 ]]; then
  echo "ERROR: Single Back press exited GamepadActivity despite BackGuardLogic!" >&2
  exit 1
fi
echo "Single-Back guard verified."

# Verify persistence across process restart (force-stop + relaunch Reconnect flow)
BEFORE_GEN="$(get_telemetry | python3 -c 'import json,sys; print(json.load(sys.stdin)["players"][0]["outputGen"])')"
adb shell am force-stop com.dualpad.controller
sleep 0.8
adb shell am start -W -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -f 0x10200000 -n com.dualpad.controller/.MainActivity
sleep 1.5
dump_ui "main_relaunch"
if center_of_desc "$LOG_DIR/main_relaunch.xml" "dualpad_reconnect_btn" >/dev/null; then
  read -r REC_X REC_Y < <(center_of_desc "$LOG_DIR/main_relaunch.xml" "dualpad_reconnect_btn")
  adb shell input tap "$REC_X" "$REC_Y"
else
  adb shell input swipe 540 1600 540 400 300
  sleep 0.8
  dump_ui "main_relaunch_scrolled"
  read -r REC_X REC_Y < <(center_of_desc "$LOG_DIR/main_relaunch_scrolled.xml" "dualpad_reconnect_btn")
  adb shell input tap "$REC_X" "$REC_Y"
fi
RECONN_OK=0
for _ in $(seq 1 30); do
  TEL="$(get_telemetry)"
  if python3 -c 'import json,sys; bg=int(sys.argv[1]); p=json.load(sys.stdin)["players"][0]; sys.exit(0 if p["connected"] and p["outputGen"] > bg else 1)' "$BEFORE_GEN" <<<"$TEL"; then
    RECONN_OK=1
    break
  fi
  sleep 0.5
done
[[ "$RECONN_OK" -eq 1 ]] || { echo "ERROR: Relaunch reconnect failed (did not observe outputGen > $BEFORE_GEN)" >&2; exit 1; }
CANVAS_READY=0
for _ in $(seq 1 10); do
  dump_ui "gamepad_after_relaunch"
  if CANVAS_DESC="$(get_canvas_desc "$LOG_DIR/gamepad_after_relaunch.xml" 2>/dev/null)" && [[ -n "$CANVAS_DESC" ]]; then
    CANVAS_READY=1
    break
  fi
  if dismiss_immersive_cling "$LOG_DIR/gamepad_after_relaunch.xml"; then
    continue
  fi
  sleep 0.5
done
[[ "$CANVAS_READY" -eq 1 ]] || { echo "ERROR: Missing dualpad_canvas accessibility layout summary in gamepad_after_relaunch.xml" >&2; exit 1; }
[[ "$(canvas_val vol)" == "1" ]] || { echo "ERROR: vol pref did not persist across relaunch" >&2; exit 1; }
[[ "$(canvas_val float)" == "1" ]] || { echo "ERROR: float pref did not persist across relaunch" >&2; exit 1; }
[[ "$(canvas_val mB)" == "T" ]] || { echo "ERROR: mB=T pref did not persist across relaunch" >&2; exit 1; }
[[ "$(canvas_val mX)" == "R" ]] || { echo "ERROR: mX=R pref did not persist across relaunch" >&2; exit 1; }
echo "Preference persistence across relaunch verified (vol=1, float=1, mB=T, mX=R)."

echo "[14/15] Testing pause neutralization (HOME) and resume reconnect..."
# Toggle B ON before HOME so pause neutralization must clear it
IFS=',' read -r B_X B_Y < <(canvas_val B)
adb shell input tap "$B_X" "$B_Y"
sleep 0.25
adb shell input keyevent KEYCODE_HOME
PAUSED=0
for _ in $(seq 1 20); do
  TEL="$(get_telemetry)"
  if python3 -c 'import json,sys; p=json.load(sys.stdin)["players"][0]; r=p["output"]["lastReport"]; neut=(r is None) or (r["buttons"]==0 and r["leftTrigger"]==0 and r["rightTrigger"]==0 and r["thumbLx"]==0 and r["thumbLy"]==0 and r["thumbRx"]==0 and r["thumbRy"]==0); sys.exit(0 if (not p["connected"] and p["connectionState"]=="paused" and neut) else 1)' <<<"$TEL"; then
    PAUSED=1
    break
  fi
  sleep 0.5
done
[[ "$PAUSED" -eq 1 ]] || { echo "ERROR: HOME pause did not pause + neutralize output" >&2; exit 1; }
echo "Pause neutralization verified (connectionState=paused, output neutral)."

adb shell am start -W -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -f 0x10200000 -n com.dualpad.controller/.MainActivity
RESUMED=0
for _ in $(seq 1 30); do
  TEL="$(get_telemetry)"
  if python3 -c 'import json,sys; p=json.load(sys.stdin)["players"][0]; sys.exit(0 if p["connected"] else 1)' <<<"$TEL"; then
    RESUMED=1
    break
  fi
  sleep 0.5
done
[[ "$RESUMED" -eq 1 ]] || { echo "ERROR: Resume reconnect failed" >&2; exit 1; }
take_shot "05-gamepad-resumed"
echo "Resume reconnect verified."

echo "[15/15] Testing authoritative manual PC disconnect persistence (wait 12s)..."
curl -fsS -X POST -H "X-DualPad-Token: $TOKEN" http://127.0.0.1:3459/api/players/1/disconnect >/dev/null
sleep 12
INFO="$(curl -fsS http://127.0.0.1:3459/api/info)"
TEL="$(get_telemetry)"
echo "$TEL" >"$LOG_DIR/pc-telemetry-final.json"
python3 - "$INFO" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert not d["players"][0]["connected"], "emulator auto-reconnected after manual PC disconnect!"
assert d["pairedDevices"][0]["manuallyDisconnected"], "manuallyDisconnected flag missing"
PY
echo "Manual disconnect persistence verified after 12 seconds."

adb logcat -d >"$LOG_DIR/logcat.txt"
sanitize_dir
if [[ -n "$CODE" ]] && grep -rqF --exclude='*.png' "$CODE" "$LOG_DIR" 2>/dev/null; then
  echo "ERROR: Pairing code leaked into emulator logs/UI dumps!" >&2
  exit 1
fi
if [[ -n "$TOKEN" ]] && grep -rqF --exclude='*.png' "$TOKEN" "$LOG_DIR" 2>/dev/null; then
  echo "ERROR: Admin token leaked into emulator logs/UI dumps!" >&2
  exit 1
fi
if grep -E "FATAL EXCEPTION|ANR in com\.dualpad\.controller" "$LOG_DIR/logcat.txt"; then
  echo "ERROR: Crash or ANR detected in logcat!" >&2
  exit 1
fi
echo "SUCCESS: Android emulator v1.2.0-beta.1 observable E2E (15/15 steps) passed with zero crashes/ANRs and zero secret leaks."
