#!/usr/bin/env python3
"""
DualPad v1.1.0-beta.1 two-player simulated soak test & resource monitor.
Pure Python 3 stdlib (zero external dependencies).

Drives two simultaneous HMAC-SHA256 Protocol v1.1 controllers at ~60 Hz each,
1 Hz matched RTT pings, an active RFC 6455 WebSocket dashboard subscriber, and
periodic swaps, style toggles, stale-input recovery pauses, test vibration,
and manual disconnect + user-initiated reconnect cycles while sampling
/proc/<pid>/{stat,status,fd}.
"""
import argparse
import base64
import hashlib
import hmac
import json
import os
import secrets
import socket
import statistics
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
import urllib.request

MAGIC = b"DP"
PROTO_VER = 0x11
MSG_PAIR_REQ = 0x01
MSG_INPUT_REPORT = 0x02
MSG_PING = 0x03
MSG_STYLE_UPDATE = 0x05
MSG_PAIR_ACK = 0x81
MSG_STATUS_EVENT = 0x82
MSG_PONG = 0x83
MSG_DISCONNECT_NOTICE = 0x84
PAIR_MODE_QR = 0
PAIR_MODE_RECONNECT = 2
PAIR_FLAG_USER_INITIATED = 0x01
STYLE_PS = 0
STYLE_XBOX = 1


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
    body = struct.pack("<2sBBQI B3s".replace(" ", ""), MAGIC, PROTO_VER, MSG_STYLE_UPDATE, sid, ctrl_seq, style, b"\x00\x00\x00")
    return body + hmac_tag16(s_key, body)


class MinimalWsClient:
    """Minimal RFC 6455 loopback WebSocket subscriber for dashboard load simulation."""

    def __init__(self, port: int):
        self.port = port
        self.sock = None
        self.stop_ev = threading.Event()
        self.messages = 0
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
                # Count text frame markers approximately for telemetry.
                self.messages += data.count(b'"event":"state"')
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
    with urllib.request.urlopen(req, timeout=5) as resp:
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
        self.status_events = 0

    def _pair_with_ack(self, req: bytes, auth_key: bytes, c_nonce: bytes):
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
                echo = data[96:104]
                if echo != c_nonce[:8]:
                    continue
                if status != 0:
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
                return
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
        self._pair_with_ack(req, secret, c_nonce)

    def reconnect(self, user_initiated: bool = True):
        c_nonce = secrets.token_bytes(16)
        flags = PAIR_FLAG_USER_INITIATED if user_initiated else 0
        req = encode_pair_req(PAIR_MODE_RECONNECT, 0, self.style, flags, 0,
                              self.dev_id, c_nonce, self.name, self.dev_key)
        self._pair_with_ack(req, self.dev_key, c_nonce)

    def send_report(self, buttons: int, lt: int, rt: int, lx: int, ly: int):
        self.seq += 1
        pkt = encode_input(self.session_id, self.seq, buttons, lt, rt, lx, ly, 0, 0, 0, self.session_key)
        self.sock.sendto(pkt, ("127.0.0.1", self.udp_port))
        self.reports_sent += 1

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
            elif len(data) == 40 and data[:4] == b"DP\x11\x82":
                self.status_events += 1

    def close(self):
        self.sock.close()


def read_proc_sample(pid: int, prev_cpu, prev_time):
    with open(f"/proc/{pid}/stat", "r", encoding="utf-8") as f:
        stat = f.read().rsplit(")", 1)[1].split()
    utime = int(stat[11])
    stime = int(stat[12])
    total_ticks = utime + stime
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
    fd_count = len(os.listdir(f"/proc/{pid}/fd"))
    return {
        "rss_kib": rss_kib,
        "threads": threads,
        "fds": fd_count,
        "cpu_pct": round(cpu_pct, 2),
    }, total_ticks, now


def pct(vals, p):
    if not vals:
        return 0.0
    s = sorted(vals)
    idx = min(len(s) - 1, int(len(s) * p))
    return round(s[idx], 3)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default="pc/target/release/dualpad-pc")
    ap.add_argument("--duration-secs", type=int, default=1800)
    ap.add_argument("--sample-interval-secs", type=int, default=10)
    ap.add_argument("--report", default="soak-report.json")
    args = ap.parse_args()

    bin_path = os.path.abspath(args.bin)
    if not os.path.isfile(bin_path):
        print(f"ERROR: Binary not found: {bin_path}", file=sys.stderr)
        sys.exit(1)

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
    p1 = None
    p2 = None
    samples = []
    cycles = {"swaps": 0, "style_toggles": 0, "stale_pauses": 0, "test_rumbles": 0, "reconnect_cycles": 0}
    passed = False
    failures = []

    try:
        # Wait for HTTP dashboard
        start_wait = time.monotonic()
        token = None
        while time.monotonic() - start_wait < 8.0:
            try:
                html = urllib.request.urlopen(f"http://127.0.0.1:{http_port}/", timeout=2).read().decode("utf-8")
                marker = 'name="dualpad-token" content="'
                if marker in html:
                    token = html.split(marker, 1)[1].split('"', 1)[0]
                    break
            except Exception:
                time.sleep(0.1)
        if not token:
            raise RuntimeError("dualpad-pc did not start in time")

        ws = MinimalWsClient(http_port)
        ws.start()

        p1 = SimClient(udp_port, secrets.token_bytes(16), "SoakP1", 1, STYLE_XBOX)
        p2 = SimClient(udp_port, secrets.token_bytes(16), "SoakP2", 2, STYLE_PS)
        p1.pair_qr(http_port, token)
        p2.pair_qr(http_port, token)
        p1.sock.setblocking(False)
        p2.sock.setblocking(False)

        # Warm up 1 s before capturing baseline sample
        t_start = time.monotonic()
        for i in range(60):
            p1.send_report(0x1000 if i % 2 else 0, 0, 128, 10000, -5000)
            p2.send_report(0x2000 if i % 3 else 0, 64, 0, -10000, 5000)
            p1.poll_rx()
            p2.poll_rx()
            time.sleep(1.0 / 60.0)

        baseline, prev_cpu, prev_time = read_proc_sample(proc.pid, None, None)
        samples.append({"t_sec": 0, **baseline})

        cycle_interval = 120 if args.duration_secs >= 240 else max(15, args.duration_secs // 3)
        next_sample = time.monotonic() + args.sample_interval_secs
        next_ping = time.monotonic() + 1.0
        next_cycle = time.monotonic() + cycle_interval
        end_at = time.monotonic() + args.duration_secs
        frame = 0

        while time.monotonic() < end_at:
            if proc.poll() is not None:
                raise RuntimeError(f"dualpad-pc exited unexpectedly with code {proc.returncode}")
            now = time.monotonic()
            frame += 1
            btn1 = 0x1000 if (frame // 10) % 2 == 0 else 0
            btn2 = 0x4000 if (frame // 15) % 2 == 0 else 0
            lx1 = ((frame * 977) % 60000) - 30000
            ly2 = ((frame * 613) % 60000) - 30000
            p1.send_report(btn1, frame % 255, 255 - (frame % 255), lx1, 0)
            p2.send_report(btn2, 0, frame % 255, 0, ly2)
            p1.poll_rx()
            p2.poll_rx()

            if now >= next_ping:
                p1.send_ping()
                p2.send_ping()
                next_ping = now + 1.0

            if now >= next_cycle:
                next_cycle = now + cycle_interval
                # Swap P1 <-> P2
                http_json(http_port, "POST", "/api/swap", token, {})
                cycles["swaps"] += 1
                # Toggle style on both phones
                p1.toggle_style()
                p2.toggle_style()
                cycles["style_toggles"] += 2
                # Trigger bounded test vibration on P1
                http_json(http_port, "POST", "/api/players/1/rumble", token, {})
                cycles["test_rumbles"] += 1
                # Brief 450 ms stale-input recovery check on P1 while P2 keeps running
                pause_end = time.monotonic() + 0.45
                while time.monotonic() < pause_end:
                    p2.send_report(0x2000, 0, 0, 5000, 5000)
                    p1.poll_rx()
                    p2.poll_rx()
                    time.sleep(1.0 / 60.0)
                cycles["stale_pauses"] += 1
                # Manual disconnect + intentional user reconnect cycle on slot 1
                http_json(http_port, "POST", "/api/players/1/disconnect", token, {})
                time.sleep(0.1)
                info_mid = http_json(http_port, "GET", "/api/info")
                online_ids = {p["deviceId"] for p in info_mid["players"] if p["connected"]}
                p1.sock.settimeout(0.05)
                p2.sock.settimeout(0.05)
                for cli in (p1, p2):
                    if cli.dev_id.hex() not in online_ids:
                        cli.reconnect(user_initiated=True)
                p1.sock.setblocking(False)
                p2.sock.setblocking(False)
                cycles["reconnect_cycles"] += 1

            if now >= next_sample:
                s, prev_cpu, prev_time = read_proc_sample(proc.pid, prev_cpu, prev_time)
                samples.append({"t_sec": round(now - t_start, 1), **s})
                next_sample = now + args.sample_interval_secs

            # Sleep to target ~60 Hz loop without busy-spinning
            sleep_for = (1.0 / 60.0) - (time.monotonic() - now)
            if sleep_for > 0:
                time.sleep(sleep_for)

        # Final disconnect check
        http_json(http_port, "POST", "/api/players/1/disconnect", token, {})
        http_json(http_port, "POST", "/api/players/2/disconnect", token, {})
        time.sleep(0.2)
        info = http_json(http_port, "GET", "/api/info")
        stuck = [p["slot"] for p in info["players"] if p["connected"]]
        if stuck:
            failures.append(f"Stuck connected slots after final disconnect: {stuck}")

        final_sample, _, _ = read_proc_sample(proc.pid, prev_cpu, prev_time)
        samples.append({"t_sec": round(time.monotonic() - t_start, 1), **final_sample})

        rss_vals = [s["rss_kib"] for s in samples]
        cpu_vals = [s["cpu_pct"] for s in samples[1:]] or [0.0]
        fd_vals = [s["fds"] for s in samples]
        th_vals = [s["threads"] for s in samples]
        all_rtts = p1.rtts_ms + p2.rtts_ms

        rss_growth_kib = final_sample["rss_kib"] - baseline["rss_kib"]
        fd_delta = final_sample["fds"] - baseline["fds"]
        th_delta = final_sample["threads"] - baseline["threads"]

        if rss_growth_kib >= 32768:
            failures.append(f"RSS grew {rss_growth_kib} KiB (>= 32768 KiB limit)")
        if fd_delta > 16:
            failures.append(f"Open FD delta {fd_delta} (> 16 limit)")
        if th_delta > 8:
            failures.append(f"Thread delta {th_delta} (> 8 limit)")
        if len(all_rtts) == 0:
            failures.append("No RTT ping responses recorded")

        passed = len(failures) == 0
        report = {
            "version": info.get("version"),
            "duration_secs_target": args.duration_secs,
            "duration_secs_actual": round(time.monotonic() - t_start, 2),
            "passed": passed,
            "failures": failures,
            "reports_sent_total": p1.reports_sent + p2.reports_sent,
            "reports_sent_p1": p1.reports_sent,
            "reports_sent_p2": p2.reports_sent,
            "pings_answered": len(all_rtts),
            "rtt_ms_median": round(statistics.median(all_rtts), 3) if all_rtts else 0.0,
            "rtt_ms_p95": pct(all_rtts, 0.95),
            "status_events_rx": p1.status_events + p2.status_events,
            "ws_state_messages_rx": ws.messages if ws else 0,
            "cycles": cycles,
            "rss_kib": {"initial": baseline["rss_kib"], "final": final_sample["rss_kib"], "peak": max(rss_vals), "growth": rss_growth_kib},
            "fds": {"initial": baseline["fds"], "final": final_sample["fds"], "peak": max(fd_vals), "delta": fd_delta},
            "threads": {"initial": baseline["threads"], "final": final_sample["threads"], "peak": max(th_vals), "delta": th_delta},
            "cpu_pct": {"median": round(statistics.median(cpu_vals), 2), "max": round(max(cpu_vals), 2)},
            "sample_count": len(samples),
            "samples_tail": samples[-10:],
        }
        with open(args.report, "w", encoding="utf-8") as f:
            json.dump(report, f, indent=2)
        print(json.dumps({k: v for k, v in report.items() if k != "samples_tail"}, indent=2))
        if not passed:
            sys.exit(1)
    finally:
        if ws:
            ws.close()
        if p1:
            p1.close()
        if p2:
            p2.close()
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
        import shutil
        shutil.rmtree(cfg_dir, ignore_errors=True)


if __name__ == "__main__":
    main()
