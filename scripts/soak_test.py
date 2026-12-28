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


def expected_ds4_pid_for_slot(slot_1based: int) -> int:
    """P1/P3 (0-based 0, 2) use DS4 Rev 1 (0x05C4); P2/P4 (0-based 1, 3) use DS4 Rev 2 (0x09CC)."""
    return DS4_PID_REV1 if ((slot_1based - 1) % 2 == 0) else DS4_PID_REV2


def backend_counter_for_mode(mode: str, player: dict) -> int:
    out = player.get("output") or {}
    if mode == "xbox":
        return int(out.get("xboxReportsSubmitted", 0))
    if mode == "ds4":
        return int(out.get("ds4ReportsSubmitted", 0))
    if mode == "keyboard":
        return int(player.get("keyboardReportsApplied", 0))
    return 0


def is_neutral_report(rep: dict) -> bool:
    if not rep:
        return True
    return (
        int(rep.get("buttons", 0)) == 0
        and int(rep.get("leftTrigger", 0)) == 0
        and int(rep.get("rightTrigger", 0)) == 0
        and int(rep.get("thumbLx", 0)) == 0
        and int(rep.get("thumbLy", 0)) == 0
        and int(rep.get("thumbRx", 0)) == 0
        and int(rep.get("thumbRy", 0)) == 0
    )


def _norm_dev_id(did) -> str:
    if not did:
        return ""
    return str(did).strip().lower()


def _held_keys_signature(keys: list) -> tuple:
    return tuple(
        sorted(
            (int(k.get("vk") or 0), bool(k.get("extended", False)), int(k.get("scanOverride") or 0))
            for k in (keys or [])
        )
    )


class ContinuousCorrectnessMonitor:
    """Periodic runtime correctness monitor for 4-player mixed-output soak tests.

    Tracks per-slot deltas from a fresh post-checkpoint baseline, supports bounded grace
    windows for intentional swaps/mode transitions/disconnects/reconnects, handles legitimate
    counter resets cleanly, and detects stalled input, stalled backend output, wrong mode or
    DS4 PID, silent keyboard fallback, unexpected disconnection/failed reconnect, stale
    controller generations, persistent queue growth, queue overflow, ghost virtual controllers,
    and stuck buttons or keyboard keys.
    """

    def __init__(self, stall_threshold_secs: float = 9.5, persistent_queue_windows: int = 3,
                 queue_depth_hard_limit: int = 16, stuck_kb_windows: int = 2):
        self.stall_threshold_secs = float(stall_threshold_secs)
        self.persistent_queue_windows = int(persistent_queue_windows)
        self.queue_depth_hard_limit = int(queue_depth_hard_limit)
        self.stuck_kb_windows = int(stuck_kb_windows)

        self.slots = {}
        self.last_t = 0.0
        self.prev_kb = {"eventsSentTotal": 0, "keyDownCount": 0, "keyUpCount": 0}
        self.prev_kb_held_sig = ()
        self.kb_stuck_streak = 0

        self.sampling_windows_total = 0
        self.sampling_windows_passed = 0
        self.sampling_windows_failed = 0
        self.counter_resets_handled = 0
        self.generation_replacements_observed = 0
        self.max_queue_depth_observed = 0
        self.total_queue_overflow_drops = 0
        self.violations = []
        self.window_history = []

    def set_baseline(self, t: float, tel: dict, expected_modes: dict, expected_device_ids: dict):
        self.last_t = float(t)
        self.slots = {}
        kb = tel.get("keyboard") or {}
        self.prev_kb = {
            "eventsSentTotal": int(kb.get("eventsSentTotal", 0)),
            "keyDownCount": int(kb.get("keyDownCount", 0)),
            "keyUpCount": int(kb.get("keyUpCount", 0)),
        }
        self.prev_kb_held_sig = _held_keys_signature(kb.get("osHeldKeys") or [])
        self.kb_stuck_streak = 0

        for p in tel.get("players", []):
            slot = int(p["slot"])
            out = p.get("output") or {}
            mode = expected_modes.get(slot, p.get("settings", {}).get("outputMode", "xbox"))
            self.slots[slot] = {
                "expected_mode": mode,
                "expected_device_id": _norm_dev_id(expected_device_ids.get(slot, p.get("deviceId"))),
                "state": "connected" if p.get("connected", False) else "intentionally_disconnected",
                "grace_until": 0.0,
                "allow_reset_until": 0.0,
                "prev_accepted": int(p.get("acceptedPackets", 0)),
                "prev_received": int(p.get("receivedPackets", 0)),
                "prev_xbox": int(out.get("xboxReportsSubmitted", 0)),
                "prev_ds4": int(out.get("ds4ReportsSubmitted", 0)),
                "prev_kb": int(p.get("keyboardReportsApplied", 0)),
                "prev_output_total": int(out.get("reportsSubmittedTotal", 0)),
                "prev_output_gen": int(p.get("outputGen", 0)),
                "prev_active_gen": int(out.get("activeGeneration", 0)),
                "prev_overflow": int(out.get("queueOverflowDrops", 0)),
                "input_stall_secs": 0.0,
                "output_stall_secs": 0.0,
                "max_input_stall_secs": 0.0,
                "max_output_stall_secs": 0.0,
                "queue_nonzero_streak": 0,
                "accepted_progress_total": 0,
                "xbox_progress_total": 0,
                "ds4_progress_total": 0,
                "kb_progress_total": 0,
                "target_output_progress_total": 0,
            }

    def begin_swap(self, slot_a: int, slot_b: int, t: float, grace_secs: float = 15.0):
        sa, sb = self.slots[slot_a], self.slots[slot_b]
        sa["expected_device_id"], sb["expected_device_id"] = sb["expected_device_id"], sa["expected_device_id"]
        # Port output modes remain bound to ports; only device identity swaps.
        sa["grace_until"] = max(sa["grace_until"], float(t) + grace_secs)
        sb["grace_until"] = max(sb["grace_until"], float(t) + grace_secs)
        sa["input_stall_secs"] = sa["output_stall_secs"] = 0.0
        sb["input_stall_secs"] = sb["output_stall_secs"] = 0.0

    def begin_mode_transition(self, slot: int, new_mode: str, t: float, grace_secs: float = 15.0):
        st = self.slots[slot]
        st["expected_mode"] = new_mode
        st["grace_until"] = max(st["grace_until"], float(t) + grace_secs)
        st["input_stall_secs"] = st["output_stall_secs"] = 0.0

    def begin_intentional_disconnect(self, slot: int, t: float, grace_secs: float = 15.0):
        st = self.slots[slot]
        st["state"] = "intentionally_disconnected"
        st["expected_device_id"] = ""
        st["grace_until"] = max(st["grace_until"], float(t) + grace_secs)
        st["input_stall_secs"] = st["output_stall_secs"] = 0.0

    def begin_reconnect(self, slot: int, device_id: str, t: float, grace_secs: float = 15.0):
        st = self.slots[slot]
        st["state"] = "reconnecting"
        st["expected_device_id"] = _norm_dev_id(device_id)
        st["grace_until"] = max(st["grace_until"], float(t) + grace_secs)
        st["allow_reset_until"] = max(st["allow_reset_until"], float(t) + grace_secs)
        st["input_stall_secs"] = st["output_stall_secs"] = 0.0

    def notify_counter_reset(self, slot=None, t: float = 0.0, grace_secs: float = 15.0):
        targets = [slot] if slot is not None else list(self.slots.keys())
        for s in targets:
            if s in self.slots:
                self.slots[s]["allow_reset_until"] = max(self.slots[s]["allow_reset_until"], float(t) + grace_secs)

    def _delta_with_reset(self, slot: int, field: str, prev: int, cur: int,
                          allow_reset: bool, win_violations: list) -> int:
        if cur >= prev:
            return cur - prev
        if allow_reset or cur > 0:
            self.counter_resets_handled += 1
            return cur
        # Unexplained drop to zero outside reset/grace window: treat as reset to 0 so
        # subsequent stalled windows still catch a freeze, and record the anomaly if not allowed.
        self.counter_resets_handled += 1
        win_violations.append(f"P{slot}: unexpected {field} counter drop ({prev} -> {cur})")
        return 0

    def sample_window(self, t: float, tel: dict, sent_deltas=None, changing_input=True) -> list:
        t = float(t)
        dt = max(0.0, t - self.last_t)
        self.last_t = t
        self.sampling_windows_total += 1
        win_violations = []
        players_by_slot = {int(p["slot"]): p for p in tel.get("players", [])}

        any_kb_connected_non_grace = False
        kb_any_expected = False
        kb_any_connected = False

        for slot, st in sorted(self.slots.items()):
            p = players_by_slot.get(slot)
            if p is None:
                win_violations.append(f"P{slot}: missing from telemetry snapshot")
                continue
            out = p.get("output") or {}
            in_grace = t < st["grace_until"]
            connected = bool(p.get("connected", False))
            actual_mode = p.get("settings", {}).get("outputMode", "")
            expected_mode = st["expected_mode"]
            active_plugged = bool(out.get("activePlugged", False))
            active_kind = out.get("activeKind")
            ds4_pid = out.get("ds4ProductId")
            output_gen = int(p.get("outputGen", 0))
            active_gen = int(out.get("activeGeneration", 0))
            q_depth = int(out.get("queueDepth", 0))
            cur_overflow = int(out.get("queueOverflowDrops", 0))

            if q_depth > self.max_queue_depth_observed:
                self.max_queue_depth_observed = q_depth

            cur_accepted = int(p.get("acceptedPackets", 0))
            cur_received = int(p.get("receivedPackets", 0))
            cur_xbox = int(out.get("xboxReportsSubmitted", 0))
            cur_ds4 = int(out.get("ds4ReportsSubmitted", 0))
            cur_kb = int(p.get("keyboardReportsApplied", 0))
            cur_total = int(out.get("reportsSubmittedTotal", 0))

            gen_replaced = output_gen > st["prev_output_gen"]
            if gen_replaced:
                self.generation_replacements_observed += 1
            allow_reset = in_grace or (t < st["allow_reset_until"]) or gen_replaced

            d_accepted = self._delta_with_reset(slot, "acceptedPackets", st["prev_accepted"], cur_accepted, allow_reset, win_violations)
            self._delta_with_reset(slot, "receivedPackets", st["prev_received"], cur_received, allow_reset, win_violations)
            d_xbox = self._delta_with_reset(slot, "xboxReportsSubmitted", st["prev_xbox"], cur_xbox, allow_reset, win_violations)
            d_ds4 = self._delta_with_reset(slot, "ds4ReportsSubmitted", st["prev_ds4"], cur_ds4, allow_reset, win_violations)
            d_kb = self._delta_with_reset(slot, "keyboardReportsApplied", st["prev_kb"], cur_kb, allow_reset, win_violations)
            self._delta_with_reset(slot, "reportsSubmittedTotal", st["prev_output_total"], cur_total, allow_reset, win_violations)
            d_overflow = max(0, cur_overflow - st["prev_overflow"])

            if output_gen < st["prev_output_gen"] and not allow_reset:
                win_violations.append(f"P{slot}: outputGen regressed ({st['prev_output_gen']} -> {output_gen})")

            st["prev_accepted"] = cur_accepted
            st["prev_received"] = cur_received
            st["prev_xbox"] = cur_xbox
            st["prev_ds4"] = cur_ds4
            st["prev_kb"] = cur_kb
            st["prev_output_total"] = cur_total
            st["prev_output_gen"] = output_gen
            st["prev_active_gen"] = active_gen
            st["prev_overflow"] = cur_overflow

            st["accepted_progress_total"] += d_accepted
            st["xbox_progress_total"] += d_xbox
            st["ds4_progress_total"] += d_ds4
            st["kb_progress_total"] += d_kb

            if expected_mode == "xbox":
                d_target = d_xbox
            elif expected_mode == "ds4":
                d_target = d_ds4
            elif expected_mode == "keyboard":
                d_target = d_kb
                kb_any_expected = True
                if connected:
                    kb_any_connected = True
                    if not in_grace:
                        any_kb_connected_non_grace = True
            else:
                d_target = 0
            st["target_output_progress_total"] += d_target

            if d_overflow > 0:
                self.total_queue_overflow_drops += d_overflow
                win_violations.append(f"P{slot}: queueOverflowDrops increased by {d_overflow} (total={cur_overflow})")

            # Persistent queue growth
            if q_depth > 0:
                st["queue_nonzero_streak"] += 1
            else:
                st["queue_nonzero_streak"] = 0
            if q_depth >= self.queue_depth_hard_limit:
                win_violations.append(f"P{slot}: queueDepth={q_depth} >= hard limit {self.queue_depth_hard_limit}")
            elif st["queue_nonzero_streak"] >= self.persistent_queue_windows and not in_grace:
                win_violations.append(f"P{slot}: persistent queue growth (queueDepth={q_depth} for {st['queue_nonzero_streak']} consecutive windows)")

            # Connection / reconnect lifecycle
            if st["state"] == "reconnecting":
                if connected:
                    st["state"] = "connected"
                elif not in_grace:
                    win_violations.append(f"P{slot}: failed reconnect (still disconnected past grace deadline)")
            elif st["state"] == "intentionally_disconnected":
                if not in_grace and active_plugged:
                    win_violations.append(f"P{slot}: ghost virtual controller plugged while intentionally disconnected")
                if not in_grace and not is_neutral_report(p.get("report")):
                    win_violations.append(f"P{slot}: stuck non-neutral report while intentionally disconnected")
                continue
            elif st["state"] == "connected":
                if not connected and not in_grace:
                    win_violations.append(f"P{slot}: unexpected disconnection (connectionState={p.get('connectionState')})")
                    if active_plugged:
                        win_violations.append(f"P{slot}: ghost virtual controller plugged while disconnected")
                    if not is_neutral_report(p.get("report")):
                        win_violations.append(f"P{slot}: stuck non-neutral report while disconnected")
                    continue

            if not connected or in_grace:
                continue

            # Identity check outside grace
            actual_dev = _norm_dev_id(p.get("deviceId"))
            if st["expected_device_id"] and actual_dev and actual_dev != st["expected_device_id"]:
                win_violations.append(f"P{slot}: device identity mismatch (expected {st['expected_device_id']}, got {actual_dev})")

            # Unexpected keyboard fallback & mode/backend validation
            if expected_mode in ("xbox", "ds4"):
                if actual_mode == "keyboard":
                    win_violations.append(f"P{slot}: unexpected keyboard fallback (expected {expected_mode}, settings.outputMode=keyboard)")
                elif actual_mode != expected_mode:
                    win_violations.append(f"P{slot}: incorrect configured outputMode (expected {expected_mode}, got {actual_mode})")
                if d_kb > 0:
                    win_violations.append(f"P{slot}: unexpected keyboard fallback output ({d_kb} keyboard reports applied while expected {expected_mode})")

                if expected_mode == "xbox":
                    if not active_plugged or active_kind != "xbox":
                        win_violations.append(f"P{slot}: incorrect active backend (expected plugged xbox, got plugged={active_plugged} kind={active_kind})")
                    if d_ds4 > 0:
                        win_violations.append(f"P{slot}: unexpected DS4 reports ({d_ds4}) submitted on Xbox port")
                else:
                    want_pid = expected_ds4_pid_for_slot(slot)
                    if not active_plugged or active_kind != "ds4":
                        win_violations.append(f"P{slot}: incorrect active backend (expected plugged ds4, got plugged={active_plugged} kind={active_kind})")
                    elif ds4_pid != want_pid:
                        win_violations.append(f"P{slot}: wrong DS4 PID (expected 0x{want_pid:04X}, got {ds4_pid})")
                    if d_xbox > 0:
                        win_violations.append(f"P{slot}: unexpected Xbox reports ({d_xbox}) submitted on DS4 port")

                if active_gen < output_gen:
                    win_violations.append(f"P{slot}: stale controller generation (activeGeneration={active_gen} < outputGen={output_gen})")

            elif expected_mode == "keyboard":
                if actual_mode != "keyboard":
                    win_violations.append(f"P{slot}: incorrect configured outputMode (expected keyboard, got {actual_mode})")
                if active_plugged or active_kind is not None:
                    win_violations.append(f"P{slot}: ghost virtual controller active on keyboard port (plugged={active_plugged} kind={active_kind})")

            elif expected_mode == "disabled":
                if active_plugged or active_kind is not None:
                    win_violations.append(f"P{slot}: ghost virtual controller active on disabled port (plugged={active_plugged} kind={active_kind})")
                continue

            # Progress checks (avoid false positives when no reports sent or input is unchanged/neutral)
            if isinstance(sent_deltas, dict):
                expect_in = sent_deltas.get(slot, 0) > 0
            elif sent_deltas is None:
                expect_in = True
            else:
                expect_in = bool(sent_deltas)

            if isinstance(changing_input, dict):
                slot_changing = bool(changing_input.get(slot, True))
            else:
                slot_changing = bool(changing_input)

            if expect_in:
                if d_accepted == 0:
                    st["input_stall_secs"] += dt
                    st["max_input_stall_secs"] = max(st["max_input_stall_secs"], st["input_stall_secs"])
                    if st["input_stall_secs"] >= self.stall_threshold_secs:
                        win_violations.append(f"P{slot}: accepted input stalled for {st['input_stall_secs']:.1f}s (accepted={cur_accepted})")
                else:
                    st["input_stall_secs"] = 0.0

                if d_accepted > 0 and slot_changing:
                    if d_target == 0:
                        st["output_stall_secs"] += dt
                        st["max_output_stall_secs"] = max(st["max_output_stall_secs"], st["output_stall_secs"])
                        if st["output_stall_secs"] >= self.stall_threshold_secs:
                            win_violations.append(
                                f"P{slot}: {expected_mode} backend output stalled for {st['output_stall_secs']:.1f}s "
                                f"despite +{d_accepted} accepted reports"
                            )
                    else:
                        st["output_stall_secs"] = 0.0
                else:
                    st["output_stall_secs"] = 0.0
            else:
                st["input_stall_secs"] = 0.0
                st["output_stall_secs"] = 0.0

        # Keyboard-level stuck-key detection
        kb = tel.get("keyboard") or {}
        held = kb.get("osHeldKeys") or []
        refheld = kb.get("refcountHeld") or []
        held_sig = _held_keys_signature(held)
        cur_kb_up = int(kb.get("keyUpCount", 0))
        d_kb_up = cur_kb_up - self.prev_kb["keyUpCount"] if cur_kb_up >= self.prev_kb["keyUpCount"] else cur_kb_up
        self.prev_kb = {
            "eventsSentTotal": int(kb.get("eventsSentTotal", 0)),
            "keyDownCount": int(kb.get("keyDownCount", 0)),
            "keyUpCount": cur_kb_up,
        }

        if kb_any_expected and not kb_any_connected:
            # All keyboard-mode slots disconnected: verify no stuck keys after grace
            kb_in_grace = any(t < st["grace_until"] for st in self.slots.values() if st["expected_mode"] == "keyboard")
            if not kb_in_grace and (held or refheld):
                win_violations.append(f"Keyboard keys stuck while all keyboard ports disconnected: osHeld={len(held)} refcount={len(refheld)}")
        elif any_kb_connected_non_grace:
            kb_changing = any(
                (changing_input.get(s, True) if isinstance(changing_input, dict) else bool(changing_input))
                for s, st in self.slots.items()
                if st["expected_mode"] == "keyboard" and st["state"] == "connected"
            )
            if kb_changing and held_sig and held_sig == self.prev_kb_held_sig and d_kb_up == 0:
                self.kb_stuck_streak += 1
                if self.kb_stuck_streak >= self.stuck_kb_windows:
                    win_violations.append(
                        f"Keyboard keys stuck unchanged across {self.kb_stuck_streak} windows with 0 key-up events"
                    )
            else:
                self.kb_stuck_streak = 0
        self.prev_kb_held_sig = held_sig

        if win_violations:
            self.sampling_windows_failed += 1
            for v in win_violations:
                self.violations.append({"t_sec": round(t, 2), "window": self.sampling_windows_total, "detail": v})
        else:
            self.sampling_windows_passed += 1

        self.window_history.append({
            "window": self.sampling_windows_total,
            "t_sec": round(t, 2),
            "passed": len(win_violations) == 0,
            "violations": len(win_violations),
        })
        return win_violations

    def summary(self) -> dict:
        longest_in = max((st["max_input_stall_secs"] for st in self.slots.values()), default=0.0)
        longest_out = max((st["max_output_stall_secs"] for st in self.slots.values()), default=0.0)
        return {
            "sampling_windows_total": self.sampling_windows_total,
            "sampling_windows_passed": self.sampling_windows_passed,
            "sampling_windows_failed": self.sampling_windows_failed,
            "longest_unexpected_input_stall_secs": round(longest_in, 2),
            "longest_unexpected_output_stall_secs": round(longest_out, 2),
            "counter_resets_handled": self.counter_resets_handled,
            "generation_replacements_observed": self.generation_replacements_observed,
            "max_queue_depth_observed": self.max_queue_depth_observed,
            "total_queue_overflow_drops": self.total_queue_overflow_drops,
            "per_slot_progress": {
                str(slot): {
                    "final_expected_mode": st["expected_mode"],
                    "accepted_delta": st["accepted_progress_total"],
                    "xbox_delta": st["xbox_progress_total"],
                    "ds4_delta": st["ds4_progress_total"],
                    "keyboard_delta": st["kb_progress_total"],
                    "target_output_delta": st["target_output_progress_total"],
                    "max_input_stall_secs": round(st["max_input_stall_secs"], 2),
                    "max_output_stall_secs": round(st["max_output_stall_secs"], 2),
                }
                for slot, st in sorted(self.slots.items())
            },
            "violations": self.violations,
        }


def tick_active_clients(clients: list, frame_ref: list, rng: random.Random,
                        exclude_slots=(), drop_prob: float = 0.01):
    frame_ref[0] += 1
    frame = frame_ref[0]
    for idx, cli in enumerate(clients):
        if cli.slot in exclude_slots:
            continue
        dpad = DPAD_CYCLE[(frame // 8 + idx) % len(DPAD_CYCLE)]
        turbo_bit = 0x1000 if ((frame // (4 + idx)) % 2 == 0) else 0
        lt = (frame * (3 + idx)) % 256
        rt = (255 - frame * (2 + idx)) % 256
        lx = ((frame * (719 + idx * 113)) % 60000) - 30000
        ly = ((frame * (521 + idx * 97)) % 60000) - 30000
        rx = ((frame * (389 + idx * 61)) % 60000) - 30000
        ry = ((frame * (277 + idx * 43)) % 60000) - 30000
        drop_sim = drop_prob > 0.0 and (rng.random() < drop_prob)
        cli.send_report(dpad | turbo_bit, lt, rt, lx, ly, rx, ry, drop_sim=drop_sim)
        cli.poll_rx()


def run_final_correctness_checks(http_port: int, token: str, clients: list,
                                 expected_modes: dict, assertions: list, failures: list):
    def check(name: str, fn):
        try:
            detail = fn()
            assertions.append({"name": name, "passed": True, "detail": str(detail or "ok")})
        except Exception as e:
            msg = str(e)
            assertions.append({"name": name, "passed": False, "detail": msg})
            failures.append(f"final_check:{name}: {msg}")

    def tel():
        return http_json(http_port, "GET", "/api/test/telemetry")

    def neutralize_all():
        for c in clients:
            c.send_report(0, 0, 0, 0, 0, 0, 0)
        time.sleep(0.15)
        for c in clients:
            c.poll_rx()

    def fc_ports_and_isolation():
        neutralize_all()
        before = tel()
        p4_mode = expected_modes.get(4, "xbox")
        assert before["players"][0]["output"]["activeKind"] == "xbox"
        assert before["players"][1]["output"]["activeKind"] == "ds4"
        assert before["players"][1]["output"]["ds4ProductId"] == DS4_PID_REV2
        assert before["players"][2]["settings"]["outputMode"] == "keyboard"
        assert not before["players"][2]["output"]["activePlugged"]
        assert before["players"][3]["output"]["activeKind"] == p4_mode

        b_kb = int(before["players"][2]["keyboardReportsApplied"])
        b_p4 = backend_counter_for_mode(p4_mode, before["players"][3])
        find_client_by_slot(clients, 1).send_report(0x1000, 100, 0, 16000, 0, 0, 0)
        ok1 = wait_until(lambda: (t := tel()) and t["players"][0]["output"]["lastReport"]["buttons"] == 0x1000 and t)
        assert ok1, "P1 final delivery failed"
        assert ok1["players"][1]["output"]["lastReport"]["buttons"] == 0
        assert ok1["players"][2]["report"]["buttons"] == 0
        assert ok1["players"][3]["output"]["lastReport"]["buttons"] == 0
        neutralize_all()

        find_client_by_slot(clients, 3).send_report(0x1000, 0, 0, 0, 0, 0, 0)
        find_client_by_slot(clients, 4).send_report(0x2000, 0, 0, 0, 0, 0, 0)
        ok2 = wait_until(lambda: (t := tel())
                         and int(t["players"][2]["keyboardReportsApplied"]) > b_kb
                         and backend_counter_for_mode(p4_mode, t["players"][3]) > b_p4 and t)
        assert ok2, "P3 keyboard or P4 backend stopped progressing at end of soak"
        neutralize_all()
        return f"P1=xbox P2=ds4(0x09CC) P3=keyboard P4={p4_mode} isolated & progressing"

    def fc_mapping_and_ds4_conv():
        c1 = find_client_by_slot(clients, 1)
        c2 = find_client_by_slot(clients, 2)
        mask = 0x1000 | 0x2000 | 0x4000 | 0x8000 | 0x0100 | 0x0200
        c1.send_report(mask, 128, 255, 0, 0, 0, 0)
        c2.send_report(0x0001 | 0x0008, 255, 128, 0, 32767, 0, -32767)
        ok = wait_until(lambda: (t := tel())
                        and t["players"][0]["output"]["lastReport"]["buttons"] == mask
                        and t["players"][0]["output"]["lastReport"]["leftTrigger"] == 128
                        and t["players"][0]["output"]["lastReport"]["rightTrigger"] == 255
                        and (t["players"][1]["output"]["lastDs4Report"]["buttons"] & 0x0F) == 1
                        and t["players"][1]["output"]["lastDs4Report"]["thumbLy"] == 0
                        and t["players"][1]["output"]["lastDs4Report"]["thumbRy"] >= 254
                        and t["players"][1]["output"]["lastDs4Report"]["triggerL"] == 255
                        and t["players"][1]["output"]["lastDs4Report"]["triggerR"] == 128 and t)
        assert ok, "Post-soak Xbox/DS4 mapping or trigger conversion failed"
        neutralize_all()
        return "Xbox mask+triggers & DS4 NE hat+invY+triggers verified post-soak"

    def fc_neutral_no_stuck():
        neutralize_all()
        t = wait_until(lambda: (snap := tel())
                       and all(is_neutral_report(p.get("report")) for p in snap["players"])
                       and (snap["players"][1]["output"]["lastDs4Report"]["buttons"] & 0x0F) == 8
                       and not snap["keyboard"]["osHeldKeys"]
                       and not snap["keyboard"]["refcountHeld"] and snap)
        assert t, "Non-neutral state or stuck keyboard keys remained after neutralize"
        return "All 4 ports neutral, DS4 hat=8, 0 stuck keys"

    def fc_rumble_routing():
        c1, c2 = find_client_by_slot(clients, 1), find_client_by_slot(clients, 2)
        c1.last_rumble = (0, 0)
        c2.last_rumble = (0, 0)
        c2.send_report(0, 0, 0, 0, 0, 0, 0)
        time.sleep(0.08)
        http_json(http_port, "POST", "/api/test/rumble", token, {"slot": 2, "large": 175, "small": 85})
        ok = wait_until(lambda: ((c1.poll_rx(), c2.poll_rx()) and c2.last_rumble == (175, 85)))
        assert ok, f"Post-soak P2 rumble not received: {c2.last_rumble}"
        assert c1.last_rumble == (0, 0), f"Post-soak rumble leaked to P1: {c1.last_rumble}"
        http_json(http_port, "POST", "/api/test/rumble", token, {"slot": 2, "large": 0, "small": 0})
        assert wait_until(lambda: ((c2.poll_rx()) or True) and c2.last_rumble == (0, 0) and not tel()["players"][1]["rumbleActive"])
        return "Post-soak P2 rumble (175,85)->(0,0) isolated from P1"

    check("final_port_delivery_and_isolation", fc_ports_and_isolation)
    check("final_xbox_ds4_mapping_and_triggers", fc_mapping_and_ds4_conv)
    check("final_neutral_and_zero_stuck_keys", fc_neutral_no_stuck)
    check("final_rumble_routing_and_cancellation", fc_rumble_routing)


def write_markdown(report: dict, md_path: str):
    tw = report["timed_workload"]
    cm = tw["continuous_monitoring"]
    cl = report["cleanup"]
    lines = [
        f"# DualPad v{report['version']} — {report['players']}-Player Mixed-Output Soak Report",
        "",
        f"- **Result:** {'PASS' if report['passed'] else 'FAIL'}",
        f"- **Backend:** `{report['backend']}` (`isMockHarness={report['is_mock_harness']}`)",
        f"- **Timed Workload Duration:** {report['duration_secs_actual']} s (target {report['duration_secs_target']} s)",
        f"- **Total Timed Input Reports Sent:** {report['reports_sent_total']:,} (simulated drops: {report['reports_dropped_sim']:,})",
        f"- **Ping Responses (timed):** {report['pings_answered']:,} (median RTT {report['rtt_ms_median']} ms, p95 {report['rtt_ms_p95']} ms)",
        f"- **WebSocket Messages (timed):** state `{report['ws_state_messages_rx']:,}` + telemetry `{report['ws_telemetry_messages_rx']:,}` ({report['ws_bytes_rx']:,} bytes)",
        f"- **Memory (RSS KiB):** initial {report['rss_kib']['initial']:,} → final {report['rss_kib']['final']:,} (peak {report['rss_kib']['peak']:,}, growth {report['rss_kib']['growth']:+,})",
        f"- **Open FDs:** initial {report['fds']['initial']} → final {report['fds']['final']} (delta {report['fds']['delta']:+d})",
        f"- **Threads:** initial {report['threads']['initial']} → final {report['threads']['final']} (delta {report['threads']['delta']:+d})",
        f"- **CPU %:** median {report['cpu_pct']['median']}%, max {report['cpu_pct']['max']}%",
        "",
        "## Phase 1 — Initial Correctness Checkpoints",
        "",
    ]
    for a in report["initial_checkpoints"]["assertions"]:
        mark = "PASS" if a["passed"] else "FAIL"
        lines.append(f"- **[{mark}]** `{a['name']}` — {a['detail']}")

    lines += [
        "",
        "## Phase 2 — Timed Workload & Continuous Correctness Monitoring",
        "",
        f"- **Sampling windows:** {cm['sampling_windows_passed']} passed / {cm['sampling_windows_total']} total ({cm['sampling_windows_failed']} failed)",
        f"- **Longest unexpected input stall:** {cm['longest_unexpected_input_stall_secs']} s",
        f"- **Longest unexpected output stall:** {cm['longest_unexpected_output_stall_secs']} s",
        f"- **Counter resets handled:** {cm['counter_resets_handled']}",
        f"- **Generation replacements observed:** {cm['generation_replacements_observed']}",
        f"- **Max queue depth observed:** {cm['max_queue_depth_observed']}",
        f"- **Total queue overflow drops:** {cm['total_queue_overflow_drops']}",
        "",
        "### Per-Player Timed Deltas & Cumulative Backend Statistics",
        "",
        "| Port | Mode | Active Kind | DS4 PID | Sent (timed) | Sim Drop | Accepted Δ | Xbox Δ | DS4 Δ | KB Δ | Output Total (cum) | Queue Max | Overflows (Δ) |",
        "|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    for p in tw["per_player"]:
        pid_str = f"0x{p['ds4_product_id']:04X}" if p["ds4_product_id"] else "—"
        lines.append(
            f"| P{p['slot']} | {p['configured_mode']} | {p['active_kind'] or 'none'} | {pid_str} | "
            f"{p['reports_sent']:,} | {p['reports_dropped_sim']:,} | {p['accepted_delta']:,} | "
            f"{p['xbox_delta']:,} | {p['ds4_delta']:,} | {p['keyboard_delta']:,} | "
            f"{p['output_submitted']:,} | {p['queue_depth_max']} | {p['queue_overflow_drops_delta']} |"
        )

    lines += ["", "### Exercised & Verified Cycles", ""]
    for k, v in tw["cycles"].items():
        lines.append(f"- `{k}`: {v}")

    lines += ["", "## Phase 3 — Final Functional Correctness Checks (Pre-Cleanup)", ""]
    for a in report["final_correctness_checks"]["assertions"]:
        mark = "PASS" if a["passed"] else "FAIL"
        lines.append(f"- **[{mark}]** `{a['name']}` — {a['detail']}")

    lines += [
        "",
        "## Phase 4 — Final Cleanup Verification",
        "",
        f"- **Passed:** {cl['passed']}",
        f"- **Remaining connected players:** {cl['connected_after_disconnect']}",
        f"- **Ghost virtual controllers:** {cl['ghost_controllers_after_disconnect']}",
        f"- **Stuck OS keyboard keys:** {cl['stuck_os_keys']}",
        f"- **Stuck refcount keyboard keys:** {cl['stuck_refcount_keys']}",
        f"- **Non-neutral reports:** {cl['non_neutral_reports']}",
    ]
    if report["failures"]:
        lines += ["", "## Failures", ""] + [f"- {f}" for f in report["failures"]]
    lines += [
        "",
        "> Cloud mock-backend soak test only (`dualpad-test-harness`). Does not validate physical Windows ViGEmBus, real Xbox/DS4 game recognition, real Wi-Fi latency, or physical Android sensors.",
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
    initial_assertions = []
    final_assertions = []
    cycles = {
        "swaps": 0,
        "swap_transitions_verified": 0,
        "swap_roundtrips_verified": 0,
        "profile_switches": 0,
        "style_toggles": 0,
        "stale_pauses": 0,
        "rumbles": 0,
        "reconnect_cycles": 0,
        "reconnects_verified": 0,
        "p4_mode_toggles": 0,
        "backend_transitions_to_ds4_verified": 0,
        "backend_transitions_to_xbox_verified": 0,
    }
    failures = []
    rng = random.Random(20261228)
    backend_name = "unknown"
    is_mock_harness = False
    monitor = ContinuousCorrectnessMonitor(stall_threshold_secs=max(9.5, args.sample_interval_secs * 0.95))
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

        # Warm up all sessions & confirm mixed output modes BEFORE initial checkpoints
        frame_ref = [0]
        for _ in range(20):
            tick_active_clients(clients, frame_ref, rng, drop_prob=0.0)
            time.sleep(1.0 / 60.0)

        # Phase A — Initial correctness checkpoints
        if is_mock_harness and num_players == 4:
            run_checkpoints(http_port, token, clients, initial_assertions, failures)
            if failures:
                raise RuntimeError(f"Initial correctness checkpoints failed: {failures}")

        # Phase B — Fresh post-checkpoint baseline for the timed workload
        if is_mock_harness:
            configure_mixed_ports(http_port, token)
        for _ in range(12):
            tick_active_clients(clients, frame_ref, rng, drop_prob=0.0)
            time.sleep(1.0 / 60.0)
        time.sleep(0.08)

        timed_baseline_tel = http_json(http_port, "GET", "/api/test/telemetry") if is_mock_harness else http_json(http_port, "GET", "/api/info")
        base_client_sent = {c.slot: c.reports_sent for c in clients}
        base_client_drop = {c.slot: c.reports_dropped_sim for c in clients}
        base_client_rtts_len = {c.slot: len(c.rtts_ms) for c in clients}
        base_ws_state = ws.state_messages
        base_ws_tel = ws.telemetry_messages
        base_ws_bytes = ws.bytes_rx

        expected_modes = {
            p["slot"]: p["settings"]["outputMode"]
            for p in timed_baseline_tel["players"][:num_players]
        }
        expected_devs = {
            c.slot: c.dev_id.hex()
            for c in clients
        }
        t_start = time.monotonic()
        if is_mock_harness:
            monitor.set_baseline(0.0, timed_baseline_tel, expected_modes, expected_devs)

        baseline, prev_cpu, prev_time = read_proc_sample(proc.pid, None, None)
        samples.append({"t_sec": 0, **baseline})

        last_sent_snap = {c.slot: c.reports_sent for c in clients}
        cycle_interval = 120 if args.duration_secs >= 240 else max(25, args.duration_secs // 2)
        next_sample = t_start + args.sample_interval_secs
        next_ping = t_start + 1.0
        next_cycle = t_start + cycle_interval
        end_at = t_start + args.duration_secs
        swap_idx = 0
        p4_is_ds4 = False

        def current_sent_deltas():
            nonlocal last_sent_snap
            cur = {c.slot: c.reports_sent for c in clients}
            deltas = {s: max(0, cur.get(s, 0) - last_sent_snap.get(s, 0)) for s in cur}
            last_sent_snap = cur
            return deltas

        def poll_tel():
            return http_json(http_port, "GET", "/api/test/telemetry")

        def verify_fresh_progress(slots_to_check: list, pre_tel: dict, label: str, timeout: float = 4.0):
            pre_map = {int(p["slot"]): p for p in pre_tel["players"]}
            seen_ok = {s: False for s in slots_to_check}
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline:
                tick_active_clients(clients, frame_ref, rng, drop_prob=0.0)
                snap = poll_tel()
                snap_map = {int(p["slot"]): p for p in snap["players"]}
                for s in slots_to_check:
                    if seen_ok[s]:
                        continue
                    sp = snap_map[s]
                    pr = pre_map[s]
                    mode = expected_modes[s]
                    out = sp.get("output") or {}
                    acc_ok = int(sp["acceptedPackets"]) > int(pr["acceptedPackets"])
                    gen_ok = int(sp["outputGen"]) > int(pr["outputGen"])
                    out_ok = backend_counter_for_mode(mode, sp) > backend_counter_for_mode(mode, pr)
                    dev_ok = _norm_dev_id(sp.get("deviceId")) == _norm_dev_id(expected_devs[s])
                    if mode == "xbox":
                        kind_ok = out.get("activePlugged") and out.get("activeKind") == "xbox" and int(out.get("activeGeneration", 0)) >= int(sp["outputGen"])
                    elif mode == "ds4":
                        kind_ok = (
                            out.get("activePlugged")
                            and out.get("activeKind") == "ds4"
                            and out.get("ds4ProductId") == expected_ds4_pid_for_slot(s)
                            and int(out.get("activeGeneration", 0)) >= int(sp["outputGen"])
                        )
                    else:
                        kind_ok = (not out.get("activePlugged")) and out.get("activeKind") is None
                    if sp.get("connected") and sp["settings"]["outputMode"] == mode and dev_ok and gen_ok and kind_ok and acc_ok and out_ok:
                        seen_ok[s] = True
                if all(seen_ok.values()):
                    return snap
                time.sleep(0.03)
            missing = [s for s, ok in seen_ok.items() if not ok]
            raise RuntimeError(f"{label} failed verification for slots={missing}")

        while time.monotonic() < end_at:
            if proc.poll() is not None:
                raise RuntimeError(f"Server exited unexpectedly with code {proc.returncode}")
            now = time.monotonic()
            tick_active_clients(clients, frame_ref, rng, drop_prob=0.01)

            if now >= next_ping:
                for cli in clients:
                    cli.send_ping()
                next_ping = now + 1.0

            if now >= next_cycle:
                next_cycle = now + cycle_interval
                swap_idx += 1
                a, b = PAIRWISE_SWAPS[swap_idx % len(PAIRWISE_SWAPS)] if num_players >= 4 else (1, min(num_players, 2))
                if is_mock_harness:
                    pre_swap1 = poll_tel()
                    t_rel = time.monotonic() - t_start
                    expected_devs[a], expected_devs[b] = expected_devs[b], expected_devs[a]
                    monitor.begin_swap(a, b, t_rel, grace_secs=8.0)
                    http_json(http_port, "POST", "/api/swap", token, {"from": a, "to": b})
                    cycles["swaps"] += 1
                    mid_tel = verify_fresh_progress([a, b], pre_swap1, f"cycle {swap_idx} swap {a}<->{b}")
                    cycles["swap_transitions_verified"] += 1

                    # Swap back and verify restored identity + output progress
                    t_rel = time.monotonic() - t_start
                    expected_devs[a], expected_devs[b] = expected_devs[b], expected_devs[a]
                    monitor.begin_swap(a, b, t_rel, grace_secs=8.0)
                    http_json(http_port, "POST", "/api/swap", token, {"from": a, "to": b})
                    cycles["swaps"] += 1
                    verify_fresh_progress([a, b], mid_tel, f"cycle {swap_idx} swap-back {a}<->{b}")
                    cycles["swap_transitions_verified"] += 1
                    cycles["swap_roundtrips_verified"] += 1
                else:
                    http_json(http_port, "POST", "/api/swap", token, {"from": a, "to": b})
                    cycles["swaps"] += 1
                    time.sleep(0.08)
                    http_json(http_port, "POST", "/api/swap", token, {"from": a, "to": b})
                    cycles["swaps"] += 1

                if is_mock_harness and num_players == 4:
                    p4_is_ds4 = not p4_is_ds4
                    want_p4 = "ds4" if p4_is_ds4 else "xbox"
                    pre_p4 = poll_tel()
                    expected_modes[4] = want_p4
                    monitor.begin_mode_transition(4, want_p4, time.monotonic() - t_start, grace_secs=8.0)
                    http_json(http_port, "POST", "/api/players/4", token, {"outputMode": want_p4})
                    cycles["p4_mode_toggles"] += 1
                    verify_fresh_progress([4], pre_p4, f"cycle {swap_idx} P4->{want_p4}")
                    if want_p4 == "ds4":
                        cycles["backend_transitions_to_ds4_verified"] += 1
                    else:
                        cycles["backend_transitions_to_xbox_verified"] += 1

                    c2 = find_client_by_slot(clients, 2)
                    c2.last_rumble = (0, 0)
                    http_json(http_port, "POST", "/api/test/rumble", token, {"slot": 2, "large": 180, "small": 90})
                    cycles["rumbles"] += 1
                    r_ok = wait_until(lambda: (tick_active_clients(clients, frame_ref, rng, drop_prob=0.0) or True) and c2.last_rumble == (180, 90), timeout=1.5, interval=0.02)
                    if not r_ok:
                        failures.append(f"Cycle {swap_idx}: P2 rumble inject not received")
                    http_json(http_port, "POST", "/api/test/rumble", token, {"slot": 2, "large": 0, "small": 0})
                    wait_until(lambda: (tick_active_clients(clients, frame_ref, rng, drop_prob=0.0) or True) and c2.last_rumble == (0, 0), timeout=1.5, interval=0.02)

                c1_style = find_client_by_slot(clients, 1)
                if c1_style:
                    c1_style.toggle_style()
                    cycles["style_toggles"] += 1

                # Periodic manual disconnect + auto reject(8) + verified intentional reconnect on P1
                c1 = find_client_by_slot(clients, 1)
                if c1:
                    if is_mock_harness:
                        pre_disc = poll_tel()
                        dev1_hex = c1.dev_id.hex()
                        monitor.begin_intentional_disconnect(1, time.monotonic() - t_start, grace_secs=8.0)
                        http_json(http_port, "POST", "/api/players/1/disconnect", token, {})
                        disc_ok = wait_until(
                            lambda: (tick_active_clients(clients, frame_ref, rng, exclude_slots=(1,), drop_prob=0.0) or True)
                            and (snap := poll_tel()["players"][0])
                            and (not snap["connected"])
                            and (not snap["output"]["activePlugged"]),
                            timeout=2.0,
                            interval=0.04,
                        )
                        if not disc_ok:
                            failures.append(f"Cycle {swap_idx}: P1 did not disconnect/unplug cleanly")
                        st_rej = c1.reconnect(user_initiated=False, allow_err_status=STATUS_ERR_MANUAL_DISCONNECT)
                        if st_rej != STATUS_ERR_MANUAL_DISCONNECT:
                            failures.append(f"Cycle {swap_idx}: auto-reconnect after manual disconnect returned {st_rej}")
                        monitor.begin_reconnect(1, dev1_hex, time.monotonic() - t_start, grace_secs=8.0)
                        c1.reconnect(user_initiated=True)
                        c1.sock.setblocking(False)
                        cycles["reconnect_cycles"] += 1
                        verify_fresh_progress([1], pre_disc, f"cycle {swap_idx} P1 reconnect")
                        cycles["reconnects_verified"] += 1
                    else:
                        http_json(http_port, "POST", "/api/players/1/disconnect", token, {})
                        time.sleep(0.1)
                        st_rej = c1.reconnect(user_initiated=False, allow_err_status=STATUS_ERR_MANUAL_DISCONNECT)
                        if st_rej != STATUS_ERR_MANUAL_DISCONNECT:
                            failures.append(f"Cycle {swap_idx}: auto-reconnect after manual disconnect returned {st_rej}")
                        c1.reconnect(user_initiated=True)
                        c1.sock.setblocking(False)
                        cycles["reconnect_cycles"] += 1

                # Keep snapshot delta tracking fresh after transition helpers sent extra packets
                last_sent_snap = {c.slot: c.reports_sent for c in clients}

            if now >= next_sample:
                s, prev_cpu, prev_time = read_proc_sample(proc.pid, prev_cpu, prev_time)
                t_rel = round(now - t_start, 1)
                samples.append({"t_sec": t_rel, **s})
                if is_mock_harness:
                    sample_tel = poll_tel()
                    win_v = monitor.sample_window(t_rel, sample_tel, sent_deltas=current_sent_deltas(), changing_input=True)
                    for v in win_v:
                        failures.append(f"continuous_monitor[t={t_rel}s]: {v}")
                next_sample = now + args.sample_interval_secs

            time.sleep(max(0.0, (1.0 / 60.0) - 0.002))

        t_end_rel = round(time.monotonic() - t_start, 2)
        final_sample, _, _ = read_proc_sample(proc.pid, prev_cpu, prev_time)
        samples.append({"t_sec": t_end_rel, **final_sample})

        # Capture timed-workload-end telemetry snapshot while all 4 players are live
        end_tel = http_json(http_port, "GET", "/api/test/telemetry") if is_mock_harness else http_json(http_port, "GET", "/api/info")
        if is_mock_harness:
            win_v = monitor.sample_window(t_end_rel, end_tel, sent_deltas=current_sent_deltas(), changing_input=True)
            for v in win_v:
                failures.append(f"continuous_monitor[t={t_end_rel}s]: {v}")

        # Compute timed-workload-only deltas
        timed_sent_total = sum(c.reports_sent - base_client_sent.get(c.slot, 0) for c in clients)
        timed_drop_total = sum(c.reports_dropped_sim - base_client_drop.get(c.slot, 0) for c in clients)
        timed_rtts = []
        for c in clients:
            timed_rtts.extend(c.rtts_ms[base_client_rtts_len.get(c.slot, 0):])
        timed_ws_state = ws.state_messages - base_ws_state
        timed_ws_tel = ws.telemetry_messages - base_ws_tel
        timed_ws_bytes = ws.bytes_rx - base_ws_bytes

        per_player = []
        base_players_map = {int(p["slot"]): p for p in timed_baseline_tel["players"]}
        for idx in range(len(clients)):
            slot = idx + 1
            c = find_client_by_slot(clients, slot) or clients[idx]
            ps = end_tel["players"][idx]
            bp = base_players_map[slot]
            out = ps.get("output", {})
            bout = bp.get("output", {})
            sent_d = c.reports_sent - base_client_sent.get(slot, 0)
            drop_d = c.reports_dropped_sim - base_client_drop.get(slot, 0)
            c_rtts = c.rtts_ms[base_client_rtts_len.get(slot, 0):]
            per_player.append({
                "slot": slot,
                "configured_mode": ps["settings"]["outputMode"],
                "active_kind": out.get("activeKind"),
                "ds4_product_id": out.get("ds4ProductId"),
                "active_generation": ps.get("outputGen", 0),
                "reports_sent": sent_d,
                "reports_dropped_sim": drop_d,
                "server_received": ps.get("receivedPackets", 0),
                "accepted": ps.get("acceptedPackets", 0),
                "accepted_delta": int(ps.get("acceptedPackets", 0)) - int(bp.get("acceptedPackets", 0)),
                "dup_rejected": ps.get("dupPackets", 0),
                "ooo_rejected": ps.get("oooPackets", 0),
                "output_submitted": out.get("reportsSubmittedTotal", 0),
                "xbox_submitted": out.get("xboxReportsSubmitted", 0),
                "ds4_submitted": out.get("ds4ReportsSubmitted", 0),
                "keyboard_applied": ps.get("keyboardReportsApplied", 0),
                "xbox_delta": int(out.get("xboxReportsSubmitted", 0)) - int(bout.get("xboxReportsSubmitted", 0)),
                "ds4_delta": int(out.get("ds4ReportsSubmitted", 0)) - int(bout.get("ds4ReportsSubmitted", 0)),
                "keyboard_delta": int(ps.get("keyboardReportsApplied", 0)) - int(bp.get("keyboardReportsApplied", 0)),
                "digital_transitions": out.get("digitalTransitionsObserved", 0),
                "neutralizations": out.get("neutralizationsObserved", 0),
                "plug_count": out.get("plugCount", 0),
                "unplug_count": out.get("unplugCount", 0),
                "replace_count": out.get("replaceCount", 0),
                "queue_depth_max": out.get("queueDepthMax", 0),
                "queue_overflow_drops": out.get("queueOverflowDrops", 0),
                "queue_overflow_drops_delta": int(out.get("queueOverflowDrops", 0)) - int(bout.get("queueOverflowDrops", 0)),
                "rumble_inject_count": out.get("rumbleInjectCount", 0),
                "rtt_ms_median": round(statistics.median(c_rtts), 3) if c_rtts else 0.0,
                "rtt_ms_p95": pct(c_rtts, 0.95),
            })

        if is_mock_harness:
            cm_summary = monitor.summary()
            p_map = {p["slot"]: p for p in per_player}
            if p_map[1]["xbox_delta"] <= 0:
                failures.append("P1 had 0 mock Xbox report progress during timed workload")
            if p_map[2]["ds4_delta"] <= 0:
                failures.append("P2 had 0 mock DS4 report progress during timed workload")
            if p_map[3]["keyboard_delta"] <= 0:
                failures.append("P3 had 0 keyboard report progress during timed workload")
            if cycles["p4_mode_toggles"] > 0 and p_map[4]["ds4_delta"] <= 0:
                failures.append("P4 had 0 DS4 report progress during alternating timed workload")
            if p_map[4]["xbox_delta"] <= 0:
                failures.append("P4 had 0 Xbox report progress during timed workload")
        else:
            cm_summary = monitor.summary()

        # Phase C — Final functional correctness check (post-soak, pre-cleanup)
        if is_mock_harness and num_players == 4:
            run_final_correctness_checks(http_port, token, clients, expected_modes, final_assertions, failures)

        # Phase D — Final cleanup verification: disconnect all players cleanly
        http_json(http_port, "POST", "/api/players/disconnect-all", token, {})
        time.sleep(0.25)
        after_disc = http_json(http_port, "GET", "/api/test/telemetry") if is_mock_harness else http_json(http_port, "GET", "/api/info")
        connected_after = sum(1 for p in after_disc["players"] if p["connected"])
        ghost_after = sum(1 for p in after_disc["players"] if is_mock_harness and p["output"]["activePlugged"])
        non_neutral_after = sum(1 for p in after_disc["players"] if not is_neutral_report(p.get("report")))
        stuck_os_keys = len(after_disc["keyboard"]["osHeldKeys"]) if is_mock_harness else 0
        stuck_ref_keys = len(after_disc["keyboard"]["refcountHeld"]) if is_mock_harness else 0
        for p in after_disc["players"]:
            if p["connected"]:
                failures.append(f"cleanup: P{p['slot']} remained connected after disconnect-all")
            if is_mock_harness and p["output"]["activePlugged"]:
                failures.append(f"cleanup: P{p['slot']} ghost controller remained plugged after disconnect-all")
            if not is_neutral_report(p.get("report")):
                failures.append(f"cleanup: P{p['slot']} report remained non-neutral after disconnect-all")
        if is_mock_harness and after_disc["keyboard"]["osHeldKeys"]:
            failures.append(f"cleanup: Keyboard keys stuck after disconnect-all: {after_disc['keyboard']['osHeldKeys']}")
        if is_mock_harness and after_disc["keyboard"]["refcountHeld"]:
            failures.append(f"cleanup: Keyboard refcount keys stuck after disconnect-all: {after_disc['keyboard']['refcountHeld']}")

        cleanup_summary = {
            "passed": (connected_after == 0 and ghost_after == 0 and non_neutral_after == 0 and stuck_os_keys == 0 and stuck_ref_keys == 0),
            "connected_after_disconnect": connected_after,
            "ghost_controllers_after_disconnect": ghost_after,
            "non_neutral_reports": non_neutral_after,
            "stuck_os_keys": stuck_os_keys,
            "stuck_refcount_keys": stuck_ref_keys,
        }

        # Sanity resource bounds
        rss_vals = [s["rss_kib"] for s in samples]
        cpu_vals = [s["cpu_pct"] for s in samples[1:]] or [0.0]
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
            "duration_secs_actual": t_end_rel,
            "reports_sent_total": timed_sent_total,
            "reports_dropped_sim": timed_drop_total,
            "pings_answered": len(timed_rtts),
            "rtt_ms_median": round(statistics.median(timed_rtts), 3) if timed_rtts else 0.0,
            "rtt_ms_p95": pct(timed_rtts, 0.95),
            "ws_state_messages_rx": timed_ws_state,
            "ws_telemetry_messages_rx": timed_ws_tel,
            "ws_bytes_rx": timed_ws_bytes,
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
            "initial_checkpoints": {
                "passed": all(a["passed"] for a in initial_assertions),
                "assertions": initial_assertions,
            },
            "timed_workload": {
                "duration_secs_actual": t_end_rel,
                "reports_sent_total": timed_sent_total,
                "reports_dropped_sim": timed_drop_total,
                "cycles": cycles,
                "per_player": per_player,
                "continuous_monitoring": cm_summary,
            },
            "final_correctness_checks": {
                "passed": all(a["passed"] for a in final_assertions),
                "assertions": final_assertions,
            },
            "cleanup": cleanup_summary,
            # Legacy top-level keys retained for convenience
            "cycles": cycles,
            "per_player": per_player,
            "assertions": initial_assertions + final_assertions,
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
            "sampling_windows": f"{cm_summary['sampling_windows_passed']}/{cm_summary['sampling_windows_total']}",
            "initial_assertions": f"{sum(1 for a in initial_assertions if a['passed'])}/{len(initial_assertions)}",
            "final_assertions": f"{sum(1 for a in final_assertions if a['passed'])}/{len(final_assertions)}",
            "cleanup_passed": cleanup_summary["passed"],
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
