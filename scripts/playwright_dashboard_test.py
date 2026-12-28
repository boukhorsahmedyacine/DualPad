#!/usr/bin/env python3
"""
DualPad v1.1.0-beta.1 Playwright headless Chromium dashboard E2E test.

Launches the compiled `dualpad-pc` binary from an extracted
`DualPad-v1.1.0-beta.1/` layout (without `DUALPAD_APK_PATH`) and verifies:
- Zero browser console errors / uncaught page errors
- Version badge (`1.1.0-beta.1`), `Keyboard Only`, disabled Xbox option
- Deadzone persistence across full page reload
- Keyboard Customizer capturing `Delete`, `Unbind`, and preserving outputMode
- Single-use QR `<img>` rendering (`naturalWidth > 0`)
- Live WebSocket manual approval flow, active `.vbtn.on` button press highlight,
  and browser `Disconnect` button -> `Manually disconnected`
- APK Share tab enabling 10-min share, QR `<img>`, and downloaded SHA-256 match
"""
import argparse
import hashlib
import os
import secrets
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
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
    import hmac
    return hmac.new(key, body, hashlib.sha256).digest()[:16]


def xor_mask(domain: bytes, auth_key: bytes, c_nonce: bytes, s_nonce: bytes, data: bytes) -> bytes:
    mask = hashlib.sha256(domain + auth_key + c_nonce + s_nonce).digest()
    return bytes(a ^ b for a, b in zip(data, mask))


def send_manual_pair_and_approve_wait(udp_port: int, code: str, dev_id: bytes):
    import hmac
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
    import hmac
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
    # Prefer Playwright-managed Chromium; fall back to system Chrome if preinstalled.
    try:
        return p.chromium.launch(headless=True)
    except Exception:
        for cand in ("/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser"):
            if os.path.isfile(cand):
                return p.chromium.launch(headless=True, executable_path=cand)
        raise


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default="pc/target/debug/dualpad-pc")
    ap.add_argument("--expected-version", default="1.1.0-beta.1")
    args = ap.parse_args()

    src_bin = os.path.abspath(args.bin)
    if not os.path.isfile(src_bin):
        print(f"ERROR: Binary not found at {src_bin}", file=sys.stderr)
        sys.exit(1)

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

    apk_bytes = b"PK\x03\x04dualpad-playwright-apk-fixture"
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

    proc = subprocess.Popen([str(bin_copy)], cwd=tempfile.gettempdir(), env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    sock = None
    try:
        # Wait for HTTP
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

        with sync_playwright() as p:
            browser = launch_browser(p)
            context = browser.new_context(viewport={"width": 1280, "height": 900})
            page = context.new_page()
            page.on("console", lambda m: console_errors.append(m.text) if m.type == "error" else None)
            page.on("pageerror", lambda e: page_errors.append(str(e)))

            page.goto(f"http://127.0.0.1:{http_port}/", wait_until="networkidle")

            # 1. Version badge & ViGEm status on Linux
            ver = page.locator("#app-version").inner_text().strip()
            assert args.expected_version in ver, f"Expected version {args.expected_version}, got {ver!r}"
            pill = page.locator("#vigem-pill").inner_text().strip()
            assert "Keyboard Only" in pill, f"Expected Keyboard Only pill, got {pill!r}"
            assert page.locator("#p-mode-xbox-1").is_disabled(), "Xbox option must be disabled without ViGEmBus"

            # 2. Deadzone slider persistence across reload
            page.locator("#p-dz-1").fill("28")
            page.locator("#p-dz-1").dispatch_event("input")
            page.locator("#p-dz-1").dispatch_event("change")
            expect(page.locator("#p-dz-val-1")).to_have_text("28%")
            page.reload(wait_until="networkidle")
            expect(page.locator("#p-dz-1")).to_have_value("28")
            expect(page.locator("#p-dz-val-1")).to_have_text("28%")

            # 3. Keyboard Customizer: bind Delete, Unbind, save preserving outputMode
            page.locator("button:has-text('Customize Keys')").first.click()
            page.locator("#km-modal").wait_for(state="visible")
            first_key_btn = page.locator("#km-grid .km-row .km-key-btn").first
            first_key_btn.click()
            page.keyboard.press("Delete")
            assert first_key_btn.inner_text().strip() == "Delete", f"Expected Delete binding, got {first_key_btn.inner_text()!r}"
            second_unbind = page.locator("#km-grid .km-row button:has-text('Unbind')").nth(1)
            second_unbind.click()
            assert page.locator("#km-grid .km-row .km-key-btn").nth(1).inner_text().strip() == "Unbound"
            page.locator("#btn-km-save").click()
            page.locator("#km-modal").wait_for(state="hidden")
            assert page.locator("#p-mode-1").input_value() == "keyboard", "Keymap save must preserve outputMode"

            # 4. QR invite <img> renders real SVG data URI
            qr_img = page.locator("#qr-box img")
            qr_img.wait_for(state="visible")
            src = qr_img.get_attribute("src") or ""
            assert src.startswith("data:image/svg+xml"), f"Unexpected QR img src: {src[:40]!r}"
            page.wait_for_function("() => { const i = document.querySelector('#qr-box img'); return i && i.complete && i.naturalWidth > 0; }")

            # 5. Live WebSocket manual approval + .vbtn.on + Disconnect -> Manually disconnected
            page.locator("#qr-tab-seg button[data-tab='manual']").click()
            page.locator("#btn-new-manual").click()
            page.locator("#manual-code-box").wait_for(state="visible")
            code = page.locator("#manual-code-box").inner_text().strip()
            assert len(code) == 6 and code.isdigit(), f"Bad manual code: {code!r}"

            sock, auth, c_nonce, req = send_manual_pair_and_approve_wait(udp_port, code, secrets.token_bytes(16))
            page.locator("#pending-list button:has-text('P1')").wait_for(state="visible", timeout=5000)
            page.locator("#pending-list button:has-text('P1')").click()
            sid, s_key = wait_for_pair_ack(sock, auth, c_nonce, req, udp_port)

            send_button_a(sock, udp_port, sid, s_key, 1)
            page.locator("#p-btns-1 .vbtn.on").first.wait_for(state="visible", timeout=4000)

            page.locator("#paired-list button:has-text('Disconnect')").first.click()
            expect(page.locator("#paired-list")).to_contain_text("Manually disconnected", timeout=4000)

            # 6. APK Share tab: enable share, QR image renders, SHA-256 matches download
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
        assert not page_errors, f"Browser page errors: {page_errors}"
        print("SUCCESS: Playwright dashboard E2E checks passed (0 console/page errors).")
    finally:
        if sock:
            sock.close()
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
        shutil.rmtree(tmp_root, ignore_errors=True)


if __name__ == "__main__":
    main()
