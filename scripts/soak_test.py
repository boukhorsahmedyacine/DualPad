#!/usr/bin/env python3
"""
DualPad v1.2.0-beta.1 mixed-output four-player simulated soak test & correctness verifier.
Pure Python 3 stdlib (zero external dependencies).

Designed to run against `dualpad-test-harness` (`--features test-harness`), exercising:
  - P1 = Mock Xbox 360 (QueuedVigemManager worker)
  - P2 = Mock DualShock 4 (QueuedVigemManager worker, PID 0x09CC)
  - P3 = Mock Keyboard (ObservableKeyboardBackend, ref-counted SharedKeyboardState)
  - P4 = Alternating Mock Xbox 360 / DualShock 4 (PID 0x09CC when DS4)

Fails immediately if `--require-mixed-backend` is enabled and the harness reports
non-mock output or unexpected fallback to keyboard-only mode.
"""
import argparse
import base64
import hashlib
import hmac
import json
import os
import random
import secrets
import shutil
import socket
import statistics
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

MAGIC = b"DP"
PROTO_VER = 0x11
MSG_PAIR_REQ = 0x01
MSG_INPUT_REPORT = 0x02
MSG_PING = 0x03
MSG_STYLE_UPDATE = 0x05
PAIR_MODE_QR = 0
PAIR_MODE_RECONNECT = 2
PAIR_FLAG_USER_INITIATED = 0x01
STYLE_PS = 0
STYLE_XBOX = 1
MAX_PLAYERS = 4
DS4_PID_REV1 = 0x05C4  # P1/P3 (0-based 0, 2)
DS4_PID_REV2 = 0x09CC  # P2/P4 (0-based 1, 3)
PAIRWISE_SWAPS = [(1, 2), (1, 3), (1, 4), (2, 3), (2, 4), (3, 4)]
DPAD_CYCLE = [0x0001, 0x0009, 0x0008, 0x000A, 0x0002, 0x0006, 0x0004, 0x0005, 0]
STATUS_ERR_MANUAL_DISCONNECT = 8
VK_SPACE = 0x20


def hmac_tag16(key: bytes, body: bytes) -> bytes:
    return hmac.new(key, body, hashlib.sha256).digest()[:16]


def xor_mask(domain: bytes, auth_key: bytes, c_nonce: bytes, s_nonce: bytes, data: bytes) -> bytes:
    mask = hashlib.sha256(domain + auth_key + c_nonce + s_nonce).digest()
    return bytes(a ^ b for a, b in zip(data, mask))


def encode_pair_req(mode: int, pref_slot: int, style: int, flags: int, invite_id: int,
                    device_id: bytes, c_nonce: bytes, name: str, auth_key: bytes) -> bytes:
    nb = name.encode("utf-8")[:16].ljust(16, b"\x00")
    body = struct.pack(
        "<2sBBBBBBQ16s16s16s",
        MAGIC, PROTO_VER, MSG_PAIR_REQ, mode, pref_slot, style, flags,
        invite_id, device_id, c_nonce, nb,
    )
    return body + hmac_tag16(auth_key, body)


def encode_input(sid: int, seq: int, buttons: int, lt: int, rt: int,
                 lx: int, ly: int, rx: int, ry: int, flags: int, s_key: bytes) -> bytes:
    body = struct.pack(
        "<2sBBQIHBBhhhhB3s",
        MAGIC, PROTO_VER, MSG_INPUT_REPORT, sid, seq,
        buttons, lt, rt, lx, ly, rx, ry, flags, b"\x00\x00\x00",
    )
    return body + hmac_tag16(s_key, body)


def encode_ping(sid: int, ping_seq: int, s_key: bytes) -> bytes:
    body = struct.pack("<2sBBQII", MAGIC, PROTO_VER, MSG_PING, sid, ping_seq, 0)
    return body + hmac_tag16(s_key, body)


def encode_style(sid: int, ctrl_seq: int, style: int, s_key: bytes) -> bytes:
    body = struct.pack("<2sBBQIB3s", MAGIC, PROTO_VER, MSG_STYLE_UPDATE, sid, ctrl_seq, style, b"\x00\x00\x00")
    return body + hmac_tag16(s_key, body)


class MinimalWsClient:
    def __init__(self, port: int):
        self.port = port
        self.sock = None
        self.stop_ev = threading.Event()
        self.state_messages = 0
        self.telemetry_messages = 0
        self.bytes_rx = 0
        self.thread = None

    def start(self):
        s = socket.create_connection(("127.0.0.1", self.port), timeout=5)
        ws_key = base64.b64encode(secrets.token_bytes(16)).decode("ascii")
        req = (
            f"GET /ws HTTP/1.1\r\n"
            f"Host: 127.0.0.1:{self.port}\r\n"
            f"Upgrade: websocket\r\n"
            f"Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {ws_key}\r\n"
            f"Sec-WebSocket-Version: 13\r\n\r\n"
        )
        s.sendall(req.encode("ascii"))
        buf = b""
        while b"\r\n\r\n" not in buf:
            chunk = s.recv(4096)
            if not chunk:
                raise RuntimeError("WebSocket handshake closed")
            buf += chunk
        if b"101 Switching Protocols" not in buf:
            raise RuntimeError(f"WebSocket handshake failed: {buf[:120]!r}")
        s.settimeout(0.5)
        self.sock = s
        self.thread = threading.Thread(target=self._drain, daemon=True)
        self.thread.start()

    def _drain(self):
        while not self.stop_ev.is_set():
            try:
                data = self.sock.recv(65536)
                if not data:
                    break
                self.bytes_rx += len(data)
                self.state_messages += data.count(b'"event":"state"')
                self.telemetry_messages += data.count(b'"event":"telemetry"')
            except socket.timeout:
                continue
            except OSError:
                break

    def close(self):
        self.stop_ev.set()
        if self.sock:
            try:
                self.sock.close()
            except OSError:
                pass
        if self.thread:
            self.thread.join(timeout=2)


def http_json(port: int, method: str, path: str, token: str = None, body=None):
    data = json.dumps(body).encode("utf-8") if body is not None else None
    headers = {"Host": f"127.0.0.1:{port}"}
    if token:
        headers["X-DualPad-Token"] = token
    if data is not None:
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(
        f"http://127.0.0.1:{port}{path}", data=data, headers=headers, method=method
    )
    with urllib.request.urlopen(req, timeout=8) as resp:
        return json.loads(resp.read().decode("utf-8"))


class SimClient:
    def __init__(self, udp_port: int, dev_id: bytes, name: str, pref_slot: int, style: int):
        self.udp_port = udp_port
        self.dev_id = dev_id
        self.name = name
        self.pref_slot = pref_slot
        self.style = style
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("127.0.0.1", 0))
        self.sock.settimeout(0.05)
        self.dev_key = None
        self.session_id = 0
        self.session_key = None
        self.slot = 0
        self.seq = 0
        self.ctrl_seq = 0
        self.ping_seq = 0
        self.in_flight = {}
        self.rtts_ms = []
        self.reports_sent = 0
        self.reports_dropped_sim = 0
        self.status_events = 0
        self.last_rumble = (0, 0)

    def _pair_with_ack(self, req: bytes, auth_key: bytes, c_nonce: bytes, allow_err_status=None):
        deadline = time.monotonic() + 3.0
        self.sock.sendto(req, ("127.0.0.1", self.udp_port))
        while time.monotonic() < deadline:
            try:
                data, _ = self.sock.recvfrom(256)
            except socket.timeout:
                self.sock.sendto(req, ("127.0.0.1", self.udp_port))
                continue
            if len(data) == 120 and data[:4] == b"DP\x11\x81":
                if not hmac.compare_digest(hmac_tag16(auth_key, data[:104]), data[104:120]):
                    continue
                status, slot, _eff_style, flags, sid = struct.unpack_from("<BBBBQ", data, 4)
                if data[96:104] != c_nonce[:8]:
                    continue
                if status != 0:
                    if allow_err_status is not None and status == allow_err_status:
                        return status
                    raise RuntimeError(f"{self.name} pair status={status}")
                s_nonce = data[16:32]
                self.session_id = sid
                self.session_key = xor_mask(b"dualpad-v1.1-wrap-sess:", auth_key, c_nonce, s_nonce, data[32:64])
                if flags & 1:
                    self.dev_key = xor_mask(b"dualpad-v1.1-wrap-dev:", auth_key, c_nonce, s_nonce, data[64:96])
                self.slot = slot
                self.seq = 0
                self.ctrl_seq = 0
                self.in_flight.clear()
                return 0
        raise RuntimeError(f"{self.name} timed out waiting for PAIR_ACK")

    def pair_qr(self, http_port: int, token: str):
        inv = http_json(http_port, "POST", "/api/pair/qr", token, {"prefSlot": self.pref_slot})
        parsed = urllib.parse.urlparse(inv["qrUri"])
        qs = urllib.parse.parse_qs(parsed.query)
        inv_id = int(qs["id"][0], 16)
        k_b64 = qs["k"][0]
        secret = base64.urlsafe_b64decode(k_b64 + "=" * (-len(k_b64) % 4))
        c_nonce = secrets.token_bytes(16)
        req = encode_pair_req(PAIR_MODE_QR, self.pref_slot, self.style, 0, inv_id,
                              self.dev_id, c_nonce, self.name, secret)
        prev_blocking = self.sock.getblocking()
        self.sock.settimeout(0.08)
        try:
            return self._pair_with_ack(req, secret, c_nonce)
        finally:
            self.sock.setblocking(prev_blocking)

    def reconnect(self, user_initiated: bool = True, allow_err_status=None):
        c_nonce = secrets.token_bytes(16)
        flags = PAIR_FLAG_USER_INITIATED if user_initiated else 0
        req = encode_pair_req(PAIR_MODE_RECONNECT, 0, self.style, flags, 0,
                              self.dev_id, c_nonce, self.name, self.dev_key)
        prev_blocking = self.sock.getblocking()
        self.sock.settimeout(0.08)
        try:
            return self._pair_with_ack(req, self.dev_key, c_nonce, allow_err_status=allow_err_status)
        finally:
            self.sock.setblocking(prev_blocking)

    def send_report(self, buttons: int, lt: int, rt: int, lx: int, ly: int, rx: int, ry: int, drop_sim: bool = False):
        self.seq += 1
        if drop_sim:
            self.reports_dropped_sim += 1
            return
        pkt = encode_input(self.session_id, self.seq, buttons, lt, rt, lx, ly, rx, ry, 0, self.session_key)
        self.sock.sendto(pkt, ("127.0.0.1", self.udp_port))
        self.reports_sent += 1

    def send_raw_seq_report(self, seq: int, buttons: int, lt: int = 0, rt: int = 0,
                            lx: int = 0, ly: int = 0, rx: int = 0, ry: int = 0, sid=None, s_key=None):
        pkt = encode_input(sid or self.session_id, seq, buttons, lt, rt, lx, ly, rx, ry, 0, s_key or self.session_key)
        self.sock.sendto(pkt, ("127.0.0.1", self.udp_port))

    def send_ping(self):
        self.ping_seq += 1
        now = time.monotonic()
        if len(self.in_flight) > 32:
            self.in_flight.clear()
        self.in_flight[self.ping_seq] = now
        self.sock.sendto(encode_ping(self.session_id, self.ping_seq, self.session_key), ("127.0.0.1", self.udp_port))

    def toggle_style(self):
        self.style = STYLE_XBOX if self.style == STYLE_PS else STYLE_PS
        self.ctrl_seq += 1
        self.sock.sendto(encode_style(self.session_id, self.ctrl_seq, self.style, self.session_key), ("127.0.0.1", self.udp_port))

    def poll_rx(self):
        while True:
            try:
                data, _ = self.sock.recvfrom(256)
            except (BlockingIOError, socket.timeout):
                return
            if len(data) == 36 and data[:4] == b"DP\x11\x83" and self.session_key:
                if hmac.compare_digest(hmac_tag16(self.session_key, data[:20]), data[20:36]):
                    sid, pseq, slot, _flags = struct.unpack_from("<QIBB", data, 4)
                    if sid == self.session_id:
                        self.slot = slot
                        t0 = self.in_flight.pop(pseq, None)
                        if t0 is not None:
                            self.rtts_ms.append((time.monotonic() - t0) * 1000.0)
            elif len(data) == 40 and data[:4] == b"DP\x11\x82" and self.session_key:
                if hmac.compare_digest(hmac_tag16(self.session_key, data[:24]), data[24:40]):
                    sid, _sseq, slot, large, small, _style, eflags = struct.unpack_from("<QIBBBBB", data, 4)
                    if sid == self.session_id:
                        self.status_events += 1
                        if eflags & 0x02:
                            self.slot = slot
                        if eflags & 0x01:
                            self.last_rumble = (large, small)

    def close(self):
        self.sock.close()


def read_proc_sample(pid: int, prev_cpu, prev_time):
    with open(f"/proc/{pid}/stat", "r", encoding="utf-8") as f:
        stat = f.read().rsplit(")", 1)[1].split()
    total_ticks = int(stat[11]) + int(stat[12])
    hz = os.sysconf(os.sysconf_names["SC_CLK_TCK"])
    now = time.monotonic()
    cpu_pct = 0.0
    if prev_cpu is not None and now > prev_time:
        cpu_pct = ((total_ticks - prev_cpu) / hz) / (now - prev_time) * 100.0
    rss_kib = 0
    threads = 0
    with open(f"/proc/{pid}/status", "r", encoding="utf-8") as f:
        for line in f:
            if line.startswith("VmRSS:"):
                rss_kib = int(line.split()[1])
            elif line.startswith("Threads:"):
                threads = int(line.split()[1])
    return {
        "rss_kib": rss_kib,
        "threads": threads,
        "fds": len(os.listdir(f"/proc/{pid}/fd")),
        "cpu_pct": round(cpu_pct, 2),
    }, total_ticks, now


def pct(vals, p):
    if not vals:
        return 0.0
    s = sorted(vals)
    return round(s[min(len(s) - 1, int(len(s) * p))], 3)


def wait_until(pred, timeout=2.5, interval=0.04):
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        last = pred()
        if last:
            return last
        time.sleep(interval)
    return last


def find_client_by_slot(clients, slot: int):
    for c in clients:
        if c.slot == slot:
            return c
    return None


def configure_mixed_ports(http_port: int, token: str):
    http_json(http_port, "POST", "/api/players/1", token, {"outputMode": "xbox"})
    http_json(http_port, "POST", "/api/players/2", token, {"outputMode": "ds4"})
    http_json(http_port, "POST", "/api/players/3", token, {"outputMode": "keyboard"})
    http_json(http_port, "POST", "/api/players/4", token, {"outputMode": "xbox"})


def run_checkpoints(http_port: int, token: str, clients: list, assertions: list, failures: list):
    def check(name: str, fn):
        try:
            detail = fn()
            assertions.append({"name": name, "passed": True, "detail": str(detail or "ok")})
        except Exception as e:
            msg = str(e)
            assertions.append({"name": name, "passed": False, "detail": msg})
            failures.append(f"checkpoint:{name}: {msg}")

    def tel():
        return http_json(http_port, "GET", "/api/test/telemetry")

    def poll_all():
        for c in clients:
            c.poll_rx()

    def neutralize_all():
        for c in clients:
            c.send_report(0, 0, 0, 0, 0, 0, 0)
        time.sleep(0.12)
        poll_all()

    # 1. Port delivery and expected mixed backends
    def cp_port_delivery():
        t = tel()
        p = t["players"]
        assert p[0]["settings"]["outputMode"] == "xbox" and p[0]["output"]["activeKind"] == "xbox"
        assert p[1]["settings"]["outputMode"] == "ds4" and p[1]["output"]["activeKind"] == "ds4"
        assert p[1]["output"]["ds4ProductId"] == DS4_PID_REV2, f"P2 DS4 PID={p[1]['output']['ds4ProductId']}"
        assert p[2]["settings"]["outputMode"] == "keyboard" and not p[2]["output"]["activePlugged"]
        assert p[3]["settings"]["outputMode"] == "xbox" and p[3]["output"]["activeKind"] == "xbox"
        return "P1=xbox P2=ds4(0x09CC) P3=keyboard P4=xbox"

    # 2. No cross-player leakage
    def cp_no_leak():
        neutralize_all()
        find_client_by_slot(clients, 1).send_report(0x1000, 111, 0, 18000, 0, 0, 0)
        ok = wait_until(lambda: (t := tel()) and t["players"][0]["output"]["lastReport"]
                        and t["players"][0]["output"]["lastReport"]["buttons"] == 0x1000 and t)
        assert ok, "P1 report not delivered"
        assert ok["players"][1]["output"]["lastReport"]["buttons"] == 0
        assert ok["players"][2]["report"]["buttons"] == 0
        assert ok["players"][3]["output"]["lastReport"]["buttons"] == 0
        neutralize_all()
        return "P1 isolated from P2/P3/P4"

    # 3. Xbox button mapping
    def cp_xbox_map():
        c1 = find_client_by_slot(clients, 1)
        mask = 0x1000 | 0x2000 | 0x4000 | 0x8000 | 0x0100 | 0x0200 | 0x0010 | 0x0020 | 0x0040 | 0x0080 | 0x0400
        c1.send_report(mask, 0, 0, 0, 0, 0, 0)
        ok = wait_until(lambda: (t := tel()) and t["players"][0]["output"]["lastReport"]["buttons"] == mask and t)
        assert ok, "Xbox full button mask not observed"
        neutralize_all()
        return f"mask=0x{mask:04x}"

    # 4. DS4 D-pad and axis inversion conversion
    def cp_ds4_conv():
        c2 = find_client_by_slot(clients, 2)
        c2.send_report(0x0001 | 0x0008, 0, 0, 0, 32767, 0, -32767)
        ok = wait_until(lambda: (t := tel()) and t["players"][1]["output"]["lastDs4Report"]
                        and (t["players"][1]["output"]["lastDs4Report"]["buttons"] & 0x0F) == 1 and t)
        assert ok, "DS4 NE hat (1) not observed"
        ds4 = ok["players"][1]["output"]["lastDs4Report"]
        assert ds4["thumbLy"] == 0, f"expected inverted LY=0 for +32767 got {ds4['thumbLy']}"
        assert ds4["thumbRy"] >= 254, f"expected inverted RY>=254 for -32767 got {ds4['thumbRy']}"
        c2.send_report(0, 0, 0, 0, 0, 0, 0)
        ok2 = wait_until(lambda: (t := tel()) and (t["players"][1]["output"]["lastDs4Report"]["buttons"] & 0x0F) == 8 and t)
        assert ok2, "DS4 neutral hat (8) not observed"
        return f"NE hat=1 invY={ds4['thumbLy']}/{ds4['thumbRy']} neutral=8"

    # 5. Trigger range (partial + full + release)
    def cp_trigger_range():
        c1 = find_client_by_slot(clients, 1)
        c2 = find_client_by_slot(clients, 2)
        c1.send_report(0, 128, 255, 0, 0, 0, 0)
        c2.send_report(0, 255, 128, 0, 0, 0, 0)
        ok = wait_until(lambda: (t := tel())
                        and t["players"][0]["output"]["lastReport"]["leftTrigger"] == 128
                        and t["players"][0]["output"]["lastReport"]["rightTrigger"] == 255
                        and t["players"][1]["output"]["lastDs4Report"]["triggerL"] == 255
                        and t["players"][1]["output"]["lastDs4Report"]["triggerR"] == 128 and t)
        assert ok, "partial/full trigger range mismatch"
        neutralize_all()
        return "L2/R2 128/255/0 verified on Xbox+DS4"

    # 6. Duplicate and out-of-order rejection
    def cp_dup_ooo():
        c1 = find_client_by_slot(clients, 1)
        before = tel()["players"][0]
        b_dup, b_ooo = before["dupPackets"], before["oooPackets"]
        c1.send_report(0x1000, 0, 0, 0, 0, 0, 0)
        cur_seq = c1.seq
        c1.send_raw_seq_report(cur_seq, 0x2000)       # duplicate
        c1.send_raw_seq_report(max(1, cur_seq - 1), 0x4000)  # out-of-order
        ok = wait_until(lambda: (t := tel())
                        and t["players"][0]["dupPackets"] > b_dup
                        and t["players"][0]["oooPackets"] > b_ooo and t)
        assert ok, "dup/ooo counters did not increment"
        assert ok["players"][0]["report"]["buttons"] == 0x1000, "dup/ooo overwrote live report"
        neutralize_all()
        return f"dup+{ok['players'][0]['dupPackets']-b_dup} ooo+{ok['players'][0]['oooPackets']-b_ooo}"

    # 7. Stale input neutralization (pings do NOT keep stale input alive)
    def cp_stale_neutralization():
        c1 = find_client_by_slot(clients, 1)
        c1.send_report(0x2000, 0, 180, 15000, 0, 0, 0)
        assert wait_until(lambda: tel()["players"][0]["report"]["buttons"] == 0x2000)
        for _ in range(5):
            for c in clients:
                if c.slot != 1:
                    c.send_report(0, 0, 0, 0, 0, 0, 0)
            c1.send_ping()
            c1.poll_rx()
            time.sleep(0.1)
        t = tel()["players"][0]
        assert t["inputStale"], "P1 did not become inputStale while pings kept arriving"
        assert t["output"]["lastReport"]["buttons"] == 0 and t["output"]["lastReport"]["rightTrigger"] == 0
        neutralize_all()
        return "pings alone do not keep stale input alive"

    # 8. Lost release recovery
    def cp_lost_release_recovery():
        c1 = find_client_by_slot(clients, 1)
        c1.send_report(0x1000, 0, 200, 20000, 0, 0, 0)
        assert wait_until(lambda: tel()["players"][0]["report"]["buttons"] == 0x1000)
        # Simulate dropped release packet (increment seq without transmitting)
        c1.send_report(0, 0, 0, 0, 0, 0, 0, drop_sim=True)
        for _ in range(5):
            for c in clients:
                if c.slot != 1:
                    c.send_report(0, 0, 0, 0, 0, 0, 0)
            time.sleep(0.1)
        t = tel()["players"][0]
        assert t["inputStale"], "P1 did not trigger stale watchdog after dropped release"
        assert t["output"]["lastReport"]["buttons"] == 0 and t["output"]["lastReport"]["rightTrigger"] == 0
        neutralize_all()
        return "lost release auto-neutralized by server watchdog"

    # 9. Shared keyboard refcount ownership
    def cp_shared_kb():
        orig_p4 = tel()["players"][3]["settings"]
        http_json(http_port, "POST", "/api/players/3", token, {"keyMap": {**tel()["players"][2]["settings"]["keyMap"], "a": "Space"}})
        http_json(http_port, "POST", "/api/players/4", token, {"outputMode": "keyboard", "keyMap": {**orig_p4["keyMap"], "a": "Space"}})
        c3 = find_client_by_slot(clients, 3)
        c4 = find_client_by_slot(clients, 4)
        c3.send_report(0x1000, 0, 0, 0, 0, 0, 0)
        assert wait_until(lambda: any(k["vk"] == VK_SPACE and k["refcount"] == 1 for k in tel()["keyboard"]["refcountHeld"]))
        c4.send_report(0x1000, 0, 0, 0, 0, 0, 0)
        assert wait_until(lambda: any(k["vk"] == VK_SPACE and k["refcount"] == 2 for k in tel()["keyboard"]["refcountHeld"]))
        c3.send_report(0, 0, 0, 0, 0, 0, 0)
        time.sleep(0.12)
        t_mid = tel()["keyboard"]
        assert any(k["vk"] == VK_SPACE and k["refcount"] == 1 for k in t_mid["refcountHeld"]), "Space dropped early while P4 held"
        assert any(k["vk"] == VK_SPACE for k in t_mid["osHeldKeys"]), "OS Space key released early"
        c4.send_report(0, 0, 0, 0, 0, 0, 0)
        assert wait_until(lambda: not any(k["vk"] == VK_SPACE for k in tel()["keyboard"]["osHeldKeys"]))
        # Restore P4 to Xbox
        http_json(http_port, "POST", "/api/players/4", token, {"outputMode": "xbox", "keyMap": orig_p4["keyMap"]})
        neutralize_all()
        return "Space refcount 1->2->1->0 verified"

    # 10. Rumble routing and cancellation
    def cp_rumble():
        c1, c2 = find_client_by_slot(clients, 1), find_client_by_slot(clients, 2)
        c1.last_rumble = (0, 0)
        c2.last_rumble = (0, 0)
        c2.send_report(0, 0, 0, 0, 0, 0, 0)
        time.sleep(0.08)
        http_json(http_port, "POST", "/api/test/rumble", token, {"slot": 2, "large": 200, "small": 120})
        ok = wait_until(lambda: (poll_all() or True) and c2.last_rumble == (200, 120))
        assert ok, f"P2 rumble not received: {c2.last_rumble}"
        assert c1.last_rumble == (0, 0), f"P1 leaked P2 rumble: {c1.last_rumble}"
        http_json(http_port, "POST", "/api/test/rumble", token, {"slot": 2, "large": 0, "small": 0})
        assert wait_until(lambda: (poll_all() or True) and c2.last_rumble == (0, 0) and not tel()["players"][1]["rumbleActive"])
        return "P2 rumble (200,120)->(0,0) isolated from P1"

    # 11. Swap: no ghost controller, no stale-gen leakage
    def cp_swap():
        c1 = find_client_by_slot(clients, 1)
        old_sid, old_key, old_seq = c1.session_id, c1.session_key, c1.seq
        g_before = tel()["players"][0]["outputGen"]
        http_json(http_port, "POST", "/api/swap", token, {"from": 1, "to": 2})
        time.sleep(0.15)
        poll_all()
        assert c1.slot == 2, f"expected old P1 moved to P2, got slot={c1.slot}"
        t_after = tel()["players"]
        assert t_after[0]["outputGen"] > g_before, "P1 outputGen did not advance on swap"
        # Send delayed old-seq report to ensure rejected
        c1.send_raw_seq_report(max(1, old_seq - 1), 0x8000, sid=old_sid, s_key=old_key)
        time.sleep(0.1)
        assert tel()["players"][1]["output"]["lastReport"]["buttons"] == 0
        http_json(http_port, "POST", "/api/swap", token, {"from": 1, "to": 2})
        time.sleep(0.15)
        poll_all()
        assert c1.slot == 1
        neutralize_all()
        return "swap P1<->P2 neutralized, gen bumped, stale seq ignored"

    # 12. Profile switching without silent fallback
    def cp_profile_switch():
        http_json(http_port, "POST", "/api/profiles/apply", token, {"id": "pes-compat"})
        ok = wait_until(lambda: (t := tel()["players"])
                        and t[0]["output"]["activeKind"] == "xbox"
                        and t[1]["output"]["activeKind"] == "ds4"
                        and t[2]["output"]["activeKind"] == "xbox"
                        and t[3]["output"]["activeKind"] == "ds4"
                        and t[1]["output"]["ds4ProductId"] == DS4_PID_REV2
                        and t[3]["output"]["ds4ProductId"] == DS4_PID_REV2 and t)
        assert ok, "pes-compat did not activate real Xbox/DS4 mixed controllers"
        configure_mixed_ports(http_port, token)
        ok2 = wait_until(lambda: (t := tel()["players"])
                         and t[0]["output"]["activeKind"] == "xbox"
                         and t[1]["output"]["activeKind"] == "ds4"
                         and t[2]["settings"]["outputMode"] == "keyboard"
                         and not t[2]["output"]["activePlugged"]
                         and t[3]["output"]["activeKind"] == "xbox" and t)
        assert ok2, "mixed backend restore failed"
        neutralize_all()
        return "pes-compat [xbox,ds4,xbox,ds4] -> mixed restore ok"

    # 13. Disconnect cleanup + persistent manual disconnect
    def cp_manual_disconnect():
        c2 = find_client_by_slot(clients, 2)
        http_json(http_port, "POST", "/api/players/2/disconnect", token, {})
        ok = wait_until(lambda: (t := tel()["players"][1]) and (not t["connected"]) and (not t["output"]["activePlugged"]))
        assert ok, "P2 not cleaned up on disconnect"
        err_status = c2.reconnect(user_initiated=False, allow_err_status=STATUS_ERR_MANUAL_DISCONNECT)
        assert err_status == STATUS_ERR_MANUAL_DISCONNECT, f"expected manual-disconnect reject (6), got {err_status}"
        assert c2.reconnect(user_initiated=True) == 0
        c2.sock.setblocking(False)
        assert wait_until(lambda: (t := tel()["players"][1]) and t["connected"] and t["output"]["activeKind"] == "ds4")
        neutralize_all()
        return f"disconnect cleaned up, auto-reconnect rejected({STATUS_ERR_MANUAL_DISCONNECT}), user reconnect restored DS4"

    # 14. P4 alternating Xbox <-> DS4
    def cp_p4_alternate():
        http_json(http_port, "POST", "/api/players/4", token, {"outputMode": "ds4"})
        ok1 = wait_until(lambda: (t := tel()["players"][3]) and t["output"]["activeKind"] == "ds4" and t["output"]["ds4ProductId"] == DS4_PID_REV2)
        assert ok1, "P4 failed to switch to DS4"
        http_json(http_port, "POST", "/api/players/4", token, {"outputMode": "xbox"})
        ok2 = wait_until(lambda: (t := tel()["players"][3]) and t["output"]["activeKind"] == "xbox")
        assert ok2, "P4 failed to switch back to Xbox"
        neutralize_all()
        return "P4 xbox->ds4(0x09CC)->xbox verified"

    check("port_delivery_and_modes", cp_port_delivery)
    check("no_cross_player_leakage", cp_no_leak)
    check("xbox_button_mapping", cp_xbox_map)
    check("ds4_dpad_and_axis_conversion", cp_ds4_conv)
    check("trigger_range", cp_trigger_range)
    check("duplicate_and_ooo_rejection", cp_dup_ooo)
    check("stale_input_neutralization", cp_stale_neutralization)
    check("lost_release_recovery", cp_lost_release_recovery)
    check("shared_key_refcount_ownership", cp_shared_kb)
    check("rumble_routing_and_cancellation", cp_rumble)
    check("swap_no_ghost_no_stale_gen", cp_swap)
    check("profile_switching_no_fallback", cp_profile_switch)
    check("disconnect_cleanup_and_manual_persistence", cp_manual_disconnect)
    check("p4_alternating_xbox_ds4", cp_p4_alternate)


def write_markdown(report: dict, md_path: str):
    lines = [
        f"# DualPad v{report['version']} — {report['players']}-Player Mixed-Output Soak Report",
        "",
        f"- **Result:** {'PASS' if report['passed'] else 'FAIL'}",
        f"- **Backend:** `{report['backend']}` (`isMockHarness={report['is_mock_harness']}`)",
        f"- **Duration:** {report['duration_secs_actual']} s (target {report['duration_secs_target']} s)",
        f"- **Total input reports sent:** {report['reports_sent_total']:,} (simulated drops: {report['reports_dropped_sim']:,})",
        f"- **Ping responses:** {report['pings_answered']:,} (median RTT {report['rtt_ms_median']} ms, p95 {report['rtt_ms_p95']} ms)",
        f"- **WebSocket messages:** state `{report['ws_state_messages_rx']:,}` + telemetry `{report['ws_telemetry_messages_rx']:,}` ({report['ws_bytes_rx']:,} bytes)",
        f"- **Memory (RSS KiB):** initial {report['rss_kib']['initial']:,} → final {report['rss_kib']['final']:,} (peak {report['rss_kib']['peak']:,}, growth {report['rss_kib']['growth']:+,})",
        f"- **Open FDs:** initial {report['fds']['initial']} → final {report['fds']['final']} (delta {report['fds']['delta']:+d})",
        f"- **Threads:** initial {report['threads']['initial']} → final {report['threads']['final']} (delta {report['threads']['delta']:+d})",
        f"- **CPU %:** median {report['cpu_pct']['median']}%, max {report['cpu_pct']['max']}%",
        "",
        "## Per-Player Backend Statistics",
        "",
        "| Port | Mode | Active Kind | DS4 PID | Sent | Sim Drop | Server Rx | Accepted | Dup | OOO | Output Sub | KB Applied | Queue Max | Overflows |",
        "|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    for p in report["per_player"]:
        pid_str = f"0x{p['ds4_product_id']:04X}" if p["ds4_product_id"] else "—"
        lines.append(
            f"| P{p['slot']} | {p['configured_mode']} | {p['active_kind'] or 'none'} | {pid_str} | "
            f"{p['reports_sent']:,} | {p['reports_dropped_sim']:,} | {p['server_received']:,} | "
            f"{p['accepted']:,} | {p['dup_rejected']:,} | {p['ooo_rejected']:,} | "
            f"{p['output_submitted']:,} | {p['keyboard_applied']:,} | {p['queue_depth_max']} | {p['queue_overflow_drops']} |"
        )
    lines += ["", "## Deterministic Correctness Assertions", ""]
    for a in report["assertions"]:
        mark = "PASS" if a["passed"] else "FAIL"
        lines.append(f"- **[{mark}]** `{a['name']}` — {a['detail']}")
    lines += ["", "## Exercised Cycles", ""]
    for k, v in report["cycles"].items():
        lines.append(f"- `{k}`: {v}")
    if report["failures"]:
        lines += ["", "## Failures", ""] + [f"- {f}" for f in report["failures"]]
    lines += [
        "",
        "> Cloud mock-backend soak test only (`dualpad-test-harness`). Does not validate physical Windows ViGEmBus, real Xbox/DS4 game recognition, or physical Wi-Fi RF conditions.",
        "",
    ]
    with open(md_path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default="pc/target/release/dualpad-test-harness")
    ap.add_argument("--duration-secs", type=int, default=1800)
    ap.add_argument("--sample-interval-secs", type=int, default=10)
    ap.add_argument("--players", type=int, default=4)
    ap.add_argument("--require-mixed-backend", action="store_true")
    ap.add_argument("--report", default="soak-report.json")
    ap.add_argument("--markdown-report", default="")
    args = ap.parse_args()

    num_players = max(1, min(MAX_PLAYERS, args.players))
    bin_path = os.path.abspath(args.bin)
    if not os.path.isfile(bin_path):
        print(f"ERROR: Binary not found: {bin_path}", file=sys.stderr)
        sys.exit(1)

    md_path = args.markdown_report or (os.path.splitext(args.report)[0] + ".md")
    http_port, udp_port, apk_port = 18459, 18460, 18461
    cfg_dir = tempfile.mkdtemp(prefix="dualpad-soak-")
    env = os.environ.copy()
    env.update({
        "NO_WINDOW": "1",
        "HTTP_PORT": str(http_port),
        "UDP_PORT": str(udp_port),
        "APK_PORT": str(apk_port),
        "DUALPAD_CONFIG_DIR": cfg_dir,
    })

    proc = subprocess.Popen([bin_path], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    ws = None
    clients = []
    samples = []
    assertions = []
    cycles = {
        "swaps": 0, "profile_switches": 0, "style_toggles": 0,
        "stale_pauses": 0, "rumbles": 0, "reconnect_cycles": 0, "p4_mode_toggles": 0,
    }
    failures = []
    rng = random.Random(20261228)
    backend_name = "unknown"
    is_mock_harness = False
    t_start = time.monotonic()

    try:
        start_wait = time.monotonic()
        token = None
        while time.monotonic() - start_wait < 10.0:
            try:
                html = urllib.request.urlopen(f"http://127.0.0.1:{http_port}/", timeout=2).read().decode("utf-8")
                marker = 'name="dualpad-token" content="'
                if marker in html:
                    token = html.split(marker, 1)[1].split('"', 1)[0]
                    break
            except Exception:
                time.sleep(0.1)
        if not token:
            raise RuntimeError("Server did not start in time")

        try:
            init_tel = http_json(http_port, "GET", "/api/test/telemetry")
            is_mock_harness = bool(init_tel.get("isMockHarness"))
            backend_name = str(init_tel.get("backend", "unknown"))
        except Exception as e:
            if args.require_mixed_backend:
                raise RuntimeError(f"--require-mixed-backend failed: /api/test/telemetry unavailable ({e})")
            init_tel = None

        if args.require_mixed_backend and not is_mock_harness:
            raise RuntimeError(f"--require-mixed-backend requires isMockHarness=true, got {is_mock_harness}")

        ws = MinimalWsClient(http_port)
        ws.start()

        if is_mock_harness:
            configure_mixed_ports(http_port, token)

        for i in range(num_players):
            cli = SimClient(udp_port, secrets.token_bytes(16), f"SoakP{i+1}", i + 1, STYLE_XBOX if i % 2 == 0 else STYLE_PS)
            cli.pair_qr(http_port, token)
            cli.sock.setblocking(False)
            clients.append(cli)

        # Warm up all 4 sessions & confirm mixed output modes BEFORE soaking
        for i in range(20):
            for idx, cli in enumerate(clients):
                cli.send_report(0x1000 if (i + idx) % 2 else 0, i * 10, 255 - i * 10, 10000, -5000, -4000, 6000)
                cli.poll_rx()
            time.sleep(1.0 / 60.0)

        if is_mock_harness and num_players == 4:
            run_checkpoints(http_port, token, clients, assertions, failures)
            if failures:
                raise RuntimeError(f"Initial correctness checkpoints failed: {failures}")

        t_start = time.monotonic()
        baseline, prev_cpu, prev_time = read_proc_sample(proc.pid, None, None)
        samples.append({"t_sec": 0, **baseline})

        cycle_interval = 120 if args.duration_secs >= 240 else max(25, args.duration_secs // 2)
        next_sample = time.monotonic() + args.sample_interval_secs
        next_ping = time.monotonic() + 1.0
        next_cycle = time.monotonic() + cycle_interval
        end_at = time.monotonic() + args.duration_secs
        frame = 0
        swap_idx = 0
        p4_is_ds4 = False

        while time.monotonic() < end_at:
            if proc.poll() is not None:
                raise RuntimeError(f"Server exited unexpectedly with code {proc.returncode}")
            now = time.monotonic()
            frame += 1
            for idx, cli in enumerate(clients):
                dpad = DPAD_CYCLE[(frame // 8 + idx) % len(DPAD_CYCLE)]
                turbo_bit = 0x1000 if ((frame // (4 + idx)) % 2 == 0) else 0
                lt = (frame * (3 + idx)) % 256
                rt = (255 - frame * (2 + idx)) % 256
                lx = ((frame * (719 + idx * 113)) % 60000) - 30000
                ly = ((frame * (521 + idx * 97)) % 60000) - 30000
                rx = ((frame * (389 + idx * 61)) % 60000) - 30000
                ry = ((frame * (277 + idx * 43)) % 60000) - 30000
                drop_sim = rng.random() < 0.01
                cli.send_report(dpad | turbo_bit, lt, rt, lx, ly, rx, ry, drop_sim=drop_sim)
                cli.poll_rx()

            if now >= next_ping:
                for cli in clients:
                    cli.send_ping()
                next_ping = now + 1.0

            if now >= next_cycle:
                next_cycle = now + cycle_interval
                swap_idx += 1
                a, b = PAIRWISE_SWAPS[swap_idx % len(PAIRWISE_SWAPS)] if num_players >= 4 else (1, min(num_players, 2))
                http_json(http_port, "POST", "/api/swap", token, {"from": a, "to": b})
                cycles["swaps"] += 1
                time.sleep(0.08)
                http_json(http_port, "POST", "/api/swap", token, {"from": a, "to": b})
                cycles["swaps"] += 1

                if is_mock_harness and num_players == 4:
                    p4_is_ds4 = not p4_is_ds4
                    want_p4 = "ds4" if p4_is_ds4 else "xbox"
                    http_json(http_port, "POST", "/api/players/4", token, {"outputMode": want_p4})
                    cycles["p4_mode_toggles"] += 1
                    time.sleep(0.08)
                    http_json(http_port, "POST", "/api/test/rumble", token, {"slot": 2, "large": 180, "small": 90})
                    cycles["rumbles"] += 1
                    time.sleep(0.08)
                    http_json(http_port, "POST", "/api/test/rumble", token, {"slot": 2, "large": 0, "small": 0})
                clients[0].toggle_style()
                cycles["style_toggles"] += 1

                # Periodic manual disconnect + auto reject + intentional reconnect on P1
                c1 = find_client_by_slot(clients, 1)
                if c1:
                    http_json(http_port, "POST", "/api/players/1/disconnect", token, {})
                    time.sleep(0.1)
                    st_rej = c1.reconnect(user_initiated=False, allow_err_status=STATUS_ERR_MANUAL_DISCONNECT)
                    if st_rej != STATUS_ERR_MANUAL_DISCONNECT:
                        failures.append(f"Cycle {swap_idx}: auto-reconnect after manual disconnect returned {st_rej}")
                    c1.reconnect(user_initiated=True)
                    c1.sock.setblocking(False)
                    cycles["reconnect_cycles"] += 1

            if now >= next_sample:
                s, prev_cpu, prev_time = read_proc_sample(proc.pid, prev_cpu, prev_time)
                samples.append({"t_sec": round(now - t_start, 1), **s})
                next_sample = now + args.sample_interval_secs

            time.sleep(max(0.0, (1.0 / 60.0) - 0.002))

        final_sample, _, _ = read_proc_sample(proc.pid, prev_cpu, prev_time)
        samples.append({"t_sec": round(time.monotonic() - t_start, 1), **final_sample})

        # Capture telemetry snapshot while all 4 players are live
        end_tel = http_json(http_port, "GET", "/api/test/telemetry") if is_mock_harness else http_json(http_port, "GET", "/api/info")
        if is_mock_harness:
            assert_players = end_tel["players"]
            # Confirm P1=xbox, P2=ds4, P3=keyboard never fell back unexpectedly
            if assert_players[0]["output"]["xboxReportsSubmitted"] == 0:
                failures.append("P1 submitted 0 mock Xbox reports during soak")
            if assert_players[1]["output"]["ds4ReportsSubmitted"] == 0:
                failures.append("P2 submitted 0 mock DS4 reports during soak")
            if assert_players[2]["keyboardReportsApplied"] == 0:
                failures.append("P3 applied 0 keyboard reports during soak")
            if cycles["p4_mode_toggles"] > 0 and assert_players[3]["output"]["ds4ReportsSubmitted"] == 0:
                failures.append("P4 never submitted DS4 reports during alternating soak")
            if assert_players[3]["output"]["xboxReportsSubmitted"] == 0:
                failures.append("P4 submitted 0 Xbox reports during alternating soak")
            # Confirm zero unexpected overflow
            for p in assert_players:
                if p["output"]["queueOverflowDrops"] > 0:
                    failures.append(f"P{p['slot']} experienced queueOverflowDrops={p['output']['queueOverflowDrops']}")

        # Final cleanup verification: disconnect all players cleanly
        http_json(http_port, "POST", "/api/players/disconnect-all", token, {})
        time.sleep(0.2)
        after_disc = http_json(http_port, "GET", "/api/test/telemetry") if is_mock_harness else http_json(http_port, "GET", "/api/info")
        for p in after_disc["players"]:
            if p["connected"]:
                failures.append(f"P{p['slot']} remained connected after disconnect-all")
            if is_mock_harness and p["output"]["activePlugged"]:
                failures.append(f"P{p['slot']} ghost controller remained plugged after disconnect-all")
        if is_mock_harness and after_disc["keyboard"]["osHeldKeys"]:
            failures.append(f"Keyboard keys stuck after disconnect-all: {after_disc['keyboard']['osHeldKeys']}")

        all_rtts = [r for c in clients for r in c.rtts_ms]
        rss_vals = [s["rss_kib"] for s in samples]
        cpu_vals = [s["cpu_pct"] for s in samples[1:]] or [0.0]
        per_player = []
        for idx in range(len(clients)):
            c = find_client_by_slot(clients, idx + 1) or clients[idx]
            ps = end_tel["players"][idx]
            out = ps.get("output", {})
            per_player.append({
                "slot": idx + 1,
                "configured_mode": ps["settings"]["outputMode"],
                "active_kind": out.get("activeKind"),
                "ds4_product_id": out.get("ds4ProductId"),
                "active_generation": ps.get("outputGen", 0),
                "reports_sent": c.reports_sent,
                "reports_dropped_sim": c.reports_dropped_sim,
                "server_received": ps.get("receivedPackets", 0),
                "accepted": ps.get("acceptedPackets", 0),
                "dup_rejected": ps.get("dupPackets", 0),
                "ooo_rejected": ps.get("oooPackets", 0),
                "output_submitted": out.get("reportsSubmittedTotal", 0),
                "xbox_submitted": out.get("xboxReportsSubmitted", 0),
                "ds4_submitted": out.get("ds4ReportsSubmitted", 0),
                "keyboard_applied": ps.get("keyboardReportsApplied", 0),
                "digital_transitions": out.get("digitalTransitionsObserved", 0),
                "neutralizations": out.get("neutralizationsObserved", 0),
                "plug_count": out.get("plugCount", 0),
                "unplug_count": out.get("unplugCount", 0),
                "replace_count": out.get("replaceCount", 0),
                "queue_depth_max": out.get("queueDepthMax", 0),
                "queue_overflow_drops": out.get("queueOverflowDrops", 0),
                "rumble_inject_count": out.get("rumbleInjectCount", 0),
                "rtt_ms_median": round(statistics.median(c.rtts_ms), 3) if c.rtts_ms else 0.0,
                "rtt_ms_p95": pct(c.rtts_ms, 0.95),
            })

        # Sanity resource bounds
        rss_growth = rss_vals[-1] - rss_vals[0]
        if rss_growth > 32768:
            failures.append(f"RSS grew by {rss_growth} KiB (> 32 MiB)")
        fd_delta = samples[-1]["fds"] - samples[0]["fds"]
        if fd_delta > 8:
            failures.append(f"FD count grew by {fd_delta}")
        thr_delta = samples[-1]["threads"] - samples[0]["threads"]
        if thr_delta > 4:
            failures.append(f"Thread count grew by {thr_delta}")

        report = {
            "version": "1.2.0-beta.1",
            "passed": len(failures) == 0,
            "backend": backend_name,
            "is_mock_harness": is_mock_harness,
            "players": num_players,
            "duration_secs_target": args.duration_secs,
            "duration_secs_actual": round(time.monotonic() - t_start, 2),
            "reports_sent_total": sum(c.reports_sent for c in clients),
            "reports_dropped_sim": sum(c.reports_dropped_sim for c in clients),
            "pings_answered": len(all_rtts),
            "rtt_ms_median": round(statistics.median(all_rtts), 3) if all_rtts else 0.0,
            "rtt_ms_p95": pct(all_rtts, 0.95),
            "ws_state_messages_rx": ws.state_messages,
            "ws_telemetry_messages_rx": ws.telemetry_messages,
            "ws_bytes_rx": ws.bytes_rx,
            "rss_kib": {
                "initial": rss_vals[0],
                "final": rss_vals[-1],
                "peak": max(rss_vals),
                "growth": rss_growth,
            },
            "fds": {
                "initial": samples[0]["fds"],
                "final": samples[-1]["fds"],
                "delta": fd_delta,
            },
            "threads": {
                "initial": samples[0]["threads"],
                "final": samples[-1]["threads"],
                "delta": thr_delta,
            },
            "cpu_pct": {
                "median": round(statistics.median(cpu_vals), 2),
                "max": round(max(cpu_vals), 2),
            },
            "cycles": cycles,
            "per_player": per_player,
            "assertions": assertions,
            "failures": failures,
        }
        os.makedirs(os.path.dirname(os.path.abspath(args.report)), exist_ok=True)
        with open(args.report, "w", encoding="utf-8") as f:
            json.dump(report, f, indent=2)
        write_markdown(report, md_path)
        print(json.dumps({
            "passed": report["passed"],
            "backend": report["backend"],
            "duration_secs": report["duration_secs_actual"],
            "reports_sent": report["reports_sent_total"],
            "ws_state": report["ws_state_messages_rx"],
            "ws_telemetry": report["ws_telemetry_messages_rx"],
            "assertions_passed": sum(1 for a in assertions if a["passed"]),
            "assertions_total": len(assertions),
            "failures": failures,
        }, indent=2))
        if not report["passed"]:
            sys.exit(1)
    finally:
        if ws:
            ws.close()
        for c in clients:
            c.close()
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
        shutil.rmtree(cfg_dir, ignore_errors=True)


if __name__ == "__main__":
    main()
