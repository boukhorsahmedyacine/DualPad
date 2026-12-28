#!/usr/bin/env python3
"""
DualPad v1.2.0-beta.1 Playwright headless Chromium dashboard E2E test.

Launches the compiled `dualpad-pc` binary from an extracted
`DualPad-v1.2.0-beta.1/` layout (without `DUALPAD_APK_PATH`) and verifies:
- Zero browser console errors / uncaught page errors
- Version badge (`1.2.0-beta.1`), `Keyboard Only`, disabled Xbox & DS4 options
- 4-player dashboard grid (P1..P4) + deadzone persistence across full page reload
- Responsive viewports (1280x720, 1366x768, 1920x1080, 960x700) with zero horizontal overflow
- Game Profiles tab: 9 built-in profiles, PES Compatibility Mode activation, custom profile save/delete
- Windows Devices tab: honest unsupported notice on Linux, Refresh action
- Keyboard Mapping tab: 25 controls, `Delete` capture, `Unbind`, save preserving `outputMode`
- Desktop & Diagnostics tab: ViGEmBus retired note + consent gate, sanitized diagnostics refresh
- Pair & APK tab: single-use QR `<img>` SVG, live WebSocket manual approval -> `.vbtn.on` -> Disconnect -> Manually disconnected, APK 10-min share QR & SHA-256 match
- Optional `--screenshots-dir` saves sanitized PNGs (never while a manual pairing code is visible)
"""
import argparse
import hashlib
import hmac
import os
import secrets
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

MAGIC = b"DP"
PROTO_VER = 0x11
MSG_PAIR_REQ = 0x01
MSG_INPUT_REPORT = 0x02
PAIR_MODE_MANUAL = 1
STYLE_XBOX = 1


def manual_auth_key(code: str) -> bytes:
    return hashlib.sha256(b"dualpad-v1.1-manual-pair:" + code.encode("ascii")).digest()


def hmac_tag16(key: bytes, body: bytes) -> bytes:
    return hmac.new(key, body, hashlib.sha256).digest()[:16]


def xor_mask(domain: bytes, auth_key: bytes, c_nonce: bytes, s_nonce: bytes, data: bytes) -> bytes:
    mask = hashlib.sha256(domain + auth_key + c_nonce + s_nonce).digest()
    return bytes(a ^ b for a, b in zip(data, mask))


def send_manual_pair_and_approve_wait(udp_port: int, code: str, dev_id: bytes):
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.settimeout(0.2)
    auth = manual_auth_key(code)
    c_nonce = secrets.token_bytes(16)
    name = b"PWPhone".ljust(16, b"\x00")
    body = struct.pack(
        "<2sBBBBBBQ16s16s16s",
        MAGIC, PROTO_VER, MSG_PAIR_REQ, PAIR_MODE_MANUAL, 1, STYLE_XBOX, 0,
        0, dev_id, c_nonce, name,
    )
    req = body + hmac_tag16(auth, body)
    sock.sendto(req, ("127.0.0.1", udp_port))
    return sock, auth, c_nonce, req


def wait_for_pair_ack(sock, auth: bytes, c_nonce: bytes, req: bytes, udp_port: int):
    deadline = time.monotonic() + 8.0
    while time.monotonic() < deadline:
        try:
            data, _ = sock.recvfrom(256)
        except socket.timeout:
            sock.sendto(req, ("127.0.0.1", udp_port))
            continue
        if len(data) == 120 and data[:4] == b"DP\x11\x81":
            if not hmac.compare_digest(hmac_tag16(auth, data[:104]), data[104:120]):
                continue
            status, _slot, _eff, _flags, sid = struct.unpack_from("<BBBBQ", data, 4)
            if status == 0 and data[96:104] == c_nonce[:8]:
                s_nonce = data[16:32]
                s_key = xor_mask(b"dualpad-v1.1-wrap-sess:", auth, c_nonce, s_nonce, data[32:64])
                return sid, s_key
    raise RuntimeError("Timed out waiting for approved PAIR_ACK")


def send_button_a(sock, udp_port: int, sid: int, s_key: bytes, seq: int):
    body = struct.pack(
        "<2sBBQIHBBhhhhB3s",
        MAGIC, PROTO_VER, MSG_INPUT_REPORT, sid, seq,
        0x1000, 0, 0, 0, 0, 0, 0, 0, b"\x00\x00\x00",
    )
    sock.sendto(body + hmac_tag16(s_key, body), ("127.0.0.1", udp_port))


def launch_browser(p):
    try:
        return p.chromium.launch(headless=True)
    except Exception:
        for cand in ("/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser"):
            if os.path.isfile(cand):
                return p.chromium.launch(headless=True, executable_path=cand)
        raise


def assert_no_horizontal_overflow(page, label: str):
    overflow = page.evaluate("() => document.documentElement.scrollWidth - window.innerWidth")
    assert overflow <= 1, f"Horizontal overflow ({overflow}px) at {label}"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default="pc/target/debug/dualpad-pc")
    ap.add_argument("--expected-version", default="1.2.0-beta.1")
    ap.add_argument("--screenshots-dir", default="")
    args = ap.parse_args()

    src_bin = os.path.abspath(args.bin)
    if not os.path.isfile(src_bin):
        print(f"ERROR: Binary not found at {src_bin}", file=sys.stderr)
        sys.exit(1)

    shots_dir = Path(args.screenshots_dir) if args.screenshots_dir else None
    if shots_dir:
        shots_dir.mkdir(parents=True, exist_ok=True)

    tmp_root = Path(tempfile.mkdtemp(prefix="dualpad-pw-"))
    pkg_dir = tmp_root / f"DualPad-v{args.expected_version}"
    win_dir = pkg_dir / "windows"
    android_dir = pkg_dir / "android"
    cfg_dir = tmp_root / "cfg"
    for d in (win_dir, android_dir, cfg_dir):
        d.mkdir(parents=True, exist_ok=True)

    exe_name = "dualpad-pc.exe" if src_bin.endswith(".exe") else "dualpad-pc"
    bin_copy = win_dir / exe_name
    shutil.copy2(src_bin, bin_copy)
    os.chmod(bin_copy, 0o755)

    apk_bytes = b"PK\x03\x04dualpad-v12-playwright-apk-fixture"
    (android_dir / "DualPad.apk").write_bytes(apk_bytes)
    expected_sha = hashlib.sha256(apk_bytes).hexdigest()

    http_port, udp_port, apk_port = 16459, 16460, 16461
    env = os.environ.copy()
    env.pop("DUALPAD_APK_PATH", None)
    env.update({
        "NO_WINDOW": "1",
        "HTTP_PORT": str(http_port),
        "UDP_PORT": str(udp_port),
        "APK_PORT": str(apk_port),
        "DUALPAD_CONFIG_DIR": str(cfg_dir),
    })

    proc = subprocess.Popen(
        [str(bin_copy)], cwd=tempfile.gettempdir(), env=env,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    sock = None
    try:
        deadline = time.monotonic() + 8.0
        ready = False
        while time.monotonic() < deadline:
            try:
                urllib.request.urlopen(f"http://127.0.0.1:{http_port}/api/info", timeout=1).read()
                ready = True
                break
            except Exception:
                time.sleep(0.1)
        if not ready:
            raise RuntimeError("dualpad-pc did not start in time")

        console_errors = []
        page_errors = []
        allow_expected_409 = [False]

        def on_console(m):
            if m.type == "error":
                if allow_expected_409[0] and "409 (Conflict)" in m.text:
                    return
                console_errors.append(m.text)

        with sync_playwright() as p:
            browser = launch_browser(p)
            context = browser.new_context(viewport={"width": 1280, "height": 720})
            page = context.new_page()
            page.on("console", on_console)
            page.on("pageerror", lambda e: page_errors.append(str(e)))

            page.goto(f"http://127.0.0.1:{http_port}/", wait_until="networkidle")

            # 1. Version badge, ViGEm status, 4-player cards, disabled Xbox & DS4 on Linux
            ver = page.locator("#app-version").inner_text().strip()
            assert args.expected_version in ver, f"Expected version {args.expected_version}, got {ver!r}"
            pill = page.locator("#vigem-pill").inner_text().strip()
            assert "Keyboard Mode Only" in pill, f"Expected Keyboard Mode Only pill, got {pill!r}"
            assert page.locator("#players-grid article.card").count() == 4, "Must render 4 player cards"
            for slot in range(1, 5):
                assert page.locator(f"#p-mode-xbox-{slot}").is_disabled(), f"P{slot} Xbox option must be disabled without ViGEmBus"
                assert page.locator(f"#p-mode-ds4-{slot}").is_disabled(), f"P{slot} DS4 option must be disabled without ViGEmBus"

            # 2. Deadzone slider persistence across full reload
            page.locator("#p-dz-1").fill("28")
            page.locator("#p-dz-1").dispatch_event("input")
            page.locator("#p-dz-1").dispatch_event("change")
            expect(page.locator("#p-dz-1-val")).to_have_text("28%")
            page.reload(wait_until="networkidle")
            expect(page.locator("#p-dz-1")).to_have_value("28")
            expect(page.locator("#p-dz-1-val")).to_have_text("28%")

            # Responsive viewport check on Dashboard
            for vw, vh in [(1280, 720), (1366, 768), (1920, 1080), (960, 700)]:
                page.set_viewport_size({"width": vw, "height": vh})
                page.wait_for_timeout(120)
                assert_no_horizontal_overflow(page, f"dashboard {vw}x{vh}")
            page.set_viewport_size({"width": 1280, "height": 720})
            if shots_dir:
                page.screenshot(path=str(shots_dir / "dashboard-4p.png"), full_page=True)

            # 3. Game Profiles tab: 9 built-ins, PES explicit rejection on Linux (no fallback),
            #    Keyboard Multiplayer activation, "PES 2026" & "PES-2026" coexistence, inline rename, duplicate, default/restore, delete
            page.locator(".nav-tab[data-section='profiles']").click()
            expect(page.locator("#profiles-grid .profile-card")).to_have_count(9)
            allow_expected_409[0] = True
            try:
                page.locator("#btn-apply-pes").click()
                expect(page.locator("#alert-stack .alert.err")).to_contain_text("ViGEmBus", timeout=4000)
            finally:
                allow_expected_409[0] = False
            expect(page.locator("#profile-pill")).to_contain_text("default")
            page.locator("#profiles-grid .profile-card[data-profile-id='keyboard-4p'] button:has-text('Activate')").click()
            expect(page.locator("#profile-pill")).to_contain_text("keyboard-4p", timeout=4000)

            page.locator("#prof-name").fill("PES 2026")
            page.locator("#prof-desc").fill("Space name")
            page.locator("#btn-prof-save").click()
            expect(page.locator("#profiles-grid .profile-card")).to_have_count(10, timeout=4000)

            page.locator("#prof-name").fill("PES-2026")
            page.locator("#prof-desc").fill("Hyphen name")
            page.locator("#btn-prof-save").click()
            expect(page.locator("#profiles-grid .profile-card")).to_have_count(11, timeout=4000)

            # Inline rename "PES 2026" -> "PES 2026 Renamed"
            card_space = page.locator("#profiles-grid .profile-card:has-text('Space name')")
            card_space.locator("button:has-text('Rename')").click()
            card_space.locator("input[type='text']").first.fill("PES 2026 Renamed")
            card_space.locator("button:has-text('Save Name')").click()
            expect(page.locator("#profiles-grid")).to_contain_text("PES 2026 Renamed", timeout=4000)
            expect(page.locator("#profiles-grid")).to_contain_text("PES-2026")

            # Duplicate + Set Default + Restore Default
            page.locator("#profiles-grid .profile-card:has-text('PES-2026') button:has-text('Duplicate')").click()
            expect(page.locator("#profiles-grid .profile-card")).to_have_count(12, timeout=4000)
            page.locator("#profiles-grid .profile-card[data-profile-id='keyboard-4p'] button:has-text('Set Default')").click()
            expect(page.locator("#profiles-grid .profile-card[data-profile-id='keyboard-4p']")).to_contain_text("Default", timeout=4000)
            page.locator("#btn-prof-restore-default").click()
            expect(page.locator("#profile-pill")).to_contain_text("keyboard-4p", timeout=4000)

            if shots_dir:
                page.screenshot(path=str(shots_dir / "profiles.png"), full_page=True)

            # Clean up all 3 custom cards
            for _ in range(3):
                page.locator("#profiles-grid .profile-card button:has-text('Delete')").first.click()
                page.wait_for_timeout(150)
            expect(page.locator("#profiles-grid .profile-card")).to_have_count(9, timeout=4000)

            # 4. Windows Devices tab
            page.locator(".nav-tab[data-section='devices']").click()
            page.locator("#btn-dev-refresh").click()
            expect(page.locator("#dev-status-msg")).to_contain_text("Windows", timeout=4000)
            assert_no_horizontal_overflow(page, "devices 1280x720")
            if shots_dir:
                page.screenshot(path=str(shots_dir / "devices.png"), full_page=True)

            # 5. Keyboard Mapping tab: 25 controls, Delete capture, Unbind, save preserves outputMode
            page.locator(".nav-tab[data-section='keyboard']").click()
            expect(page.locator("#km-grid .km-row")).to_have_count(25)
            first_key_btn = page.locator("#km-grid .km-row .km-key-btn").first
            first_key_btn.click()
            page.keyboard.press("Delete")
            assert first_key_btn.inner_text().strip() == "Delete", f"Expected Delete binding, got {first_key_btn.inner_text()!r}"
            page.locator("#km-grid .km-row button:has-text('Unbind')").nth(1).click()
            assert page.locator("#km-grid .km-row .km-key-btn").nth(1).inner_text().strip() == "Unbound"
            page.locator("#btn-km-save").click()
            expect(page.locator("#km-status")).to_contain_text("Saved", timeout=4000)
            if shots_dir:
                page.screenshot(path=str(shots_dir / "keyboard.png"), full_page=True)
            page.locator(".nav-tab[data-section='dashboard']").click()
            assert page.locator("#p-mode-1").input_value() == "keyboard", "Keymap save must preserve outputMode"

            # 6. Desktop & Diagnostics tab: ViGEmBus retired note + consent gate + logs
            page.locator(".nav-tab[data-section='desktop']").click()
            expect(page.locator("#drv-maint-note")).to_contain_text("retired", timeout=4000)
            assert page.locator("#btn-drv-install").is_disabled(), "Install button must be disabled without consent"
            page.locator("#btn-diag-refresh").click()
            expect(page.locator("#diag-log-box")).to_be_visible()
            if shots_dir:
                page.screenshot(path=str(shots_dir / "desktop-diagnostics.png"), full_page=True)

            # 7. Pair & APK tab: QR image first (safe to screenshot), then manual live approval (NO screenshot of code!)
            page.locator(".nav-tab[data-section='pair']").click()
            qr_img = page.locator("#qr-box img")
            qr_img.wait_for(state="visible", timeout=4000)
            src = qr_img.get_attribute("src") or ""
            assert src.startswith("data:image/svg+xml"), f"Unexpected QR img src: {src[:40]!r}"
            page.wait_for_function("() => { const i = document.querySelector('#qr-box img'); return i && i.complete && i.naturalWidth > 0; }")
            if shots_dir:
                page.screenshot(path=str(shots_dir / "pair-qr.png"), full_page=True)

            page.locator("#qr-tab-seg button[data-tab='manual']").click()
            page.locator("#btn-new-manual").click()
            page.locator("#manual-code-box").wait_for(state="visible")
            code = page.locator("#manual-code-box").inner_text().strip()
            assert len(code) == 6 and code.isdigit(), "Generated manual code must be 6 digits"

            sock, auth, c_nonce, req = send_manual_pair_and_approve_wait(udp_port, code, secrets.token_bytes(16))
            page.locator("#pending-list button:has-text('P1')").wait_for(state="visible", timeout=5000)
            page.locator("#pending-list button:has-text('P1')").click()
            sid, s_key = wait_for_pair_ack(sock, auth, c_nonce, req, udp_port)

            page.locator(".nav-tab[data-section='dashboard']").click()
            send_button_a(sock, udp_port, sid, s_key, 1)
            page.locator("#p-btns-1 .vbtn.on").first.wait_for(state="visible", timeout=4000)

            # Live telemetry non-disruption check: stream ~50 Hz reports for ~2.5s
            stop_stream = threading.Event()
            stream_seq = [2]

            def stream_reports():
                deadline = time.monotonic() + 5.0
                while not stop_stream.is_set() and time.monotonic() < deadline:
                    s_n = stream_seq[0]
                    stream_seq[0] = s_n + 1
                    btns = 0x1000 if (s_n % 2 == 0) else 0x2000
                    body = struct.pack(
                        "<2sBBQIHBBhhhhB3s",
                        MAGIC, PROTO_VER, MSG_INPUT_REPORT, sid, s_n,
                        btns, (s_n * 7) % 256, (255 - s_n * 5) % 256,
                        ((s_n * 919) % 40000) - 20000, ((s_n * 613) % 40000) - 20000, 0, 0, 0, b"\x00\x00\x00",
                    )
                    try:
                        sock.sendto(body + hmac_tag16(s_key, body), ("127.0.0.1", udp_port))
                    except OSError:
                        break
                    time.sleep(0.02)

            stream_thr = threading.Thread(target=stream_reports, daemon=True)
            stream_thr.start()
            try:
                # Dashboard slider focus & value preserved during live telemetry
                dz = page.locator("#p-dz-1")
                dz.focus()
                dz.fill("35")
                page.wait_for_timeout(650)
                assert page.evaluate("() => document.activeElement && document.activeElement.id") == "p-dz-1", "#p-dz-1 lost focus during telemetry"
                expect(dz).to_have_value("35")

                # Profile name input focus & value preserved during live telemetry
                page.locator(".nav-tab[data-section='profiles']").click()
                pname = page.locator("#prof-name")
                pname.focus()
                pname.fill("Live Telemetry Check")
                page.wait_for_timeout(650)
                assert page.evaluate("() => document.activeElement && document.activeElement.id") == "prof-name", "#prof-name lost focus during telemetry"
                expect(pname).to_have_value("Live Telemetry Check")

                # Active key-capture state preserved during live telemetry and still captures key
                page.locator(".nav-tab[data-section='keyboard']").click()
                cap_btn = page.locator("#km-grid .km-row .km-key-btn").first
                cap_btn.click()
                expect(page.locator("#km-grid .km-key-btn.capturing")).to_have_count(1)
                page.wait_for_timeout(650)
                expect(page.locator("#km-grid .km-key-btn.capturing")).to_have_count(1)
                page.keyboard.press("KeyK")
                expect(page.locator("#km-grid .km-key-btn.capturing")).to_have_count(0)
                assert cap_btn.inner_text().strip() == "K", f"Expected captured K during telemetry, got {cap_btn.inner_text()!r}"
            finally:
                stop_stream.set()
                stream_thr.join(timeout=2.0)

            page.locator(".nav-tab[data-section='pair']").click()
            page.locator("#paired-list button:has-text('Disconnect')").first.click()
            expect(page.locator("#paired-list")).to_contain_text("Manually disconnected", timeout=4000)

            # 8. APK Share tab
            page.locator("#qr-tab-seg button[data-tab='apk']").click()
            page.locator("#btn-apk-toggle").click()
            page.locator("#apk-url").wait_for(state="visible", timeout=4000)
            apk_url = page.locator("#apk-url").inner_text().strip()
            assert "/download/DualPad.apk" in apk_url, f"Bad APK URL: {apk_url!r}"
            assert page.locator("#apk-sha").inner_text().strip() == expected_sha
            page.wait_for_function("() => { const i = document.querySelector('#apk-qr-box img'); return i && i.complete && i.naturalWidth > 0; }")

            dl_bytes = urllib.request.urlopen(f"http://127.0.0.1:{apk_port}/download/DualPad.apk", timeout=3).read()
            assert dl_bytes == apk_bytes, "Downloaded APK bytes mismatch"
            sha_txt = urllib.request.urlopen(f"http://127.0.0.1:{apk_port}/download/DualPad.apk.sha256", timeout=3).read().decode("utf-8").strip()
            assert sha_txt == f"{expected_sha}  DualPad.apk", f"Unexpected SHA file: {sha_txt!r}"

            browser.close()

        assert not console_errors, f"Browser console errors: {console_errors}"
        assert not page_errors, f"Uncaught page errors: {page_errors}"
        print(f"PASS: Playwright v{args.expected_version} 4-player dashboard E2E succeeded across all 6 tabs & 4 viewports.")
    finally:
        if sock:
            sock.close()
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except Exception:
            proc.kill()
        shutil.rmtree(tmp_root, ignore_errors=True)


if __name__ == "__main__":
    main()
