#!/usr/bin/env python3
"""
DualPad v1.2.0-beta.1 four-player simulated soak test & resource monitor.
Pure Python 3 stdlib (zero external dependencies).

Drives four simultaneous HMAC-SHA256 Protocol v1.1 controllers at ~60 Hz each
(8-way D-pad, analog triggers, left & right analog sticks, turbo-like digital pulses),
1 Hz matched RTT pings, an active RFC 6455 WebSocket dashboard subscriber, and
periodic cycles covering all 6 pairwise swaps, profile switches, style toggles,
stale-input recovery pauses, simulated packet drops, test vibration, and manual
disconnect + intentional user reconnect cycles while sampling /proc/<pid>.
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
PAIRWISE_SWAPS = [(1, 2), (1, 3), (1, 4), (2, 3), (2, 4), (3, 4)]
DPAD_CYCLE = [0x0001, 0x0009, 0x0008, 0x000A, 0x0002, 0x0006, 0x0004, 0x0005, 0]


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
        self.reports_dropped_sim = 0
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
                if data[96:104] != c_nonce[:8]:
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

    def send_report(self, buttons: int, lt: int, rt: int, lx: int, ly: int, rx: int, ry: int, drop_sim: bool = False):
        self.seq += 1
        if drop_sim:
            self.reports_dropped_sim += 1
            return
        pkt = encode_input(self.session_id, self.seq, buttons, lt, rt, lx, ly, rx, ry, 0, self.session_key)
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


def write_markdown(report: dict, md_path: str):
    lines = [
        f"# DualPad v{report['version']} — {report['players']}-Player Simulated Soak Report",
        "",
        f"- **Result:** {'PASS' if report['passed'] else 'FAIL'}",
        f"- **Duration:** {report['duration_secs_actual']} s (target {report['duration_secs_target']} s)",
        f"- **Total input reports sent:** {report['reports_sent_total']:,} (simulated drops: {report['reports_dropped_sim']:,})",
        f"- **Ping responses:** {report['pings_answered']:,} (median RTT {report['rtt_ms_median']} ms, p95 {report['rtt_ms_p95']} ms)",
        f"- **WebSocket state messages:** {report['ws_state_messages_rx']:,}",
        f"- **Memory (RSS KiB):** initial {report['rss_kib']['initial']:,} → final {report['rss_kib']['final']:,} (peak {report['rss_kib']['peak']:,}, growth {report['rss_kib']['growth']:+,})",
        f"- **Open FDs:** initial {report['fds']['initial']} → final {report['fds']['final']} (delta {report['fds']['delta']:+d})",
        f"- **Threads:** initial {report['threads']['initial']} → final {report['threads']['final']} (delta {report['threads']['delta']:+d})",
        f"- **CPU %:** median {report['cpu_pct']['median']}%, max {report['cpu_pct']['max']}%",
        "",
        "## Exercised Cycles",
        "",
    ]
    for k, v in report["cycles"].items():
        lines.append(f"- `{k}`: {v}")
    if report["failures"]:
        lines += ["", "## Failures", ""] + [f"- {f}" for f in report["failures"]]
    lines += [
        "",
        "> Simulated cloud soak test only. Does not validate physical Windows ViGEmBus, real Xbox/DS4 game recognition, or physical Wi-Fi RF conditions.",
        "",
    ]
    with open(md_path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default="pc/target/release/dualpad-pc")
    ap.add_argument("--duration-secs", type=int, default=1800)
    ap.add_argument("--sample-interval-secs", type=int, default=10)
    ap.add_argument("--players", type=int, default=4)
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
    cycles = {
        "swaps": 0, "profile_switches": 0, "style_toggles": 0,
        "stale_pauses": 0, "test_rumbles": 0, "reconnect_cycles": 0,
    }
    failures = []
    rng = random.Random(20261228)

    try:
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

        for i in range(num_players):
            cli = SimClient(udp_port, secrets.token_bytes(16), f"SoakP{i+1}", i + 1, STYLE_XBOX if i % 2 == 0 else STYLE_PS)
            cli.pair_qr(http_port, token)
            cli.sock.setblocking(False)
            clients.append(cli)

        t_start = time.monotonic()
        for i in range(60):
            for idx, cli in enumerate(clients):
                cli.send_report(0x1000 if (i + idx) % 2 else 0, i * 4, 255 - i * 4, 10000, -5000, -4000, 6000)
                cli.poll_rx()
            time.sleep(1.0 / 60.0)

        baseline, prev_cpu, prev_time = read_proc_sample(proc.pid, None, None)
        samples.append({"t_sec": 0, **baseline})

        cycle_interval = 120 if args.duration_secs >= 240 else max(25, args.duration_secs // 2)
        next_sample = time.monotonic() + args.sample_interval_secs
        next_ping = time.monotonic() + 1.0
        next_cycle = time.monotonic() + cycle_interval
        end_at = time.monotonic() + args.duration_secs
        frame = 0
        swap_idx = 0
        profile_cycle = ["default", "pes-compat", "keyboard-4p", "fighting-arcade", "blur-racing"]

        while time.monotonic() < end_at:
            if proc.poll() is not None:
                raise RuntimeError(f"dualpad-pc exited unexpectedly with code {proc.returncode}")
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
                # Simulate ~1% transient packet loss
                drop_sim = rng.random() < 0.01
                cli.send_report(dpad | turbo_bit, lt, rt, lx, ly, rx, ry, drop_sim=drop_sim)
                cli.poll_rx()

            if now >= next_ping:
                for cli in clients:
                    cli.send_ping()
                next_ping = now + 1.0

            if now >= next_cycle:
                next_cycle = now + cycle_interval
                # Cycle through all 6 pairwise swaps for 4 players
                if num_players >= 4:
                    a, b = PAIRWISE_SWAPS[swap_idx % len(PAIRWISE_SWAPS)]
                else:
                    a, b = 1, min(num_players, 2)
                swap_idx += 1
                http_json(http_port, "POST", "/api/swap", token, {"from": a, "to": b})
                cycles["swaps"] += 1

                # Switch profile
                prof_id = profile_cycle[swap_idx % len(profile_cycle)]
                http_json(http_port, "POST", "/api/profiles/apply", token, {"id": prof_id})
                cycles["profile_switches"] += 1

                # Toggle styles & bounded test rumble
                for cli in clients:
                    cli.toggle_style()
                cycles["style_toggles"] += len(clients)
                http_json(http_port, "POST", "/api/players/1/rumble", token, {})
                cycles["test_rumbles"] += 1

                # 450 ms stale-input pause on P1 while P2..P4 stay live
                pause_end = time.monotonic() + 0.45
                while time.monotonic() < pause_end:
                    for cli in clients[1:]:
                        cli.send_report(0x2000, 0, 128, 4000, -4000, 0, 0)
                    for cli in clients:
                        cli.poll_rx()
                    time.sleep(1.0 / 60.0)
                cycles["stale_pauses"] += 1

                # Manual disconnect & intentional user reconnect of slot 1 (well under 10/min rate limit)
                http_json(http_port, "POST", "/api/players/1/disconnect", token, {})
                time.sleep(0.1)
                info_mid = http_json(http_port, "GET", "/api/info")
                online_ids = {p["deviceId"] for p in info_mid["players"] if p["connected"]}
                for cli in clients:
                    if cli.dev_id.hex() not in online_ids:
                        cli.sock.settimeout(0.05)
                        cli.reconnect(user_initiated=True)
                        cli.sock.setblocking(False)
                cycles["reconnect_cycles"] += 1

            if now >= next_sample:
                s, prev_cpu, prev_time = read_proc_sample(proc.pid, prev_cpu, prev_time)
                samples.append({"t_sec": round(now - t_start, 1), **s})
                next_sample = now + args.sample_interval_secs

            sleep_for = (1.0 / 60.0) - (time.monotonic() - now)
            if sleep_for > 0:
                time.sleep(sleep_for)

        http_json(http_port, "POST", "/api/players/disconnect-all", token, {})
        time.sleep(0.25)
        info = http_json(http_port, "GET", "/api/info")
        stuck = [p["slot"] for p in info["players"] if p["connected"]]
        if stuck:
            failures.append(f"Stuck connected slots after disconnect-all: {stuck}")

        final_sample, _, _ = read_proc_sample(proc.pid, prev_cpu, prev_time)
        samples.append({"t_sec": round(time.monotonic() - t_start, 1), **final_sample})

        rss_vals = [s["rss_kib"] for s in samples]
        cpu_vals = [s["cpu_pct"] for s in samples[1:]] or [0.0]
        fd_vals = [s["fds"] for s in samples]
        th_vals = [s["threads"] for s in samples]
        all_rtts = [r for cli in clients for r in cli.rtts_ms]
        total_sent = sum(cli.reports_sent for cli in clients)
        total_dropped = sum(cli.reports_dropped_sim for cli in clients)

        rss_growth = final_sample["rss_kib"] - baseline["rss_kib"]
        fd_delta = final_sample["fds"] - baseline["fds"]
        th_delta = final_sample["threads"] - baseline["threads"]

        if rss_growth >= 49152:
            failures.append(f"RSS grew {rss_growth} KiB (>= 49152 KiB limit)")
        if fd_delta > 24:
            failures.append(f"Open FD delta {fd_delta} (> 24 limit)")
        if th_delta > 12:
            failures.append(f"Thread delta {th_delta} (> 12 limit)")
        if not all_rtts:
            failures.append("No RTT ping responses recorded")

        report = {
            "version": info.get("version"),
            "players": num_players,
            "duration_secs_target": args.duration_secs,
            "duration_secs_actual": round(time.monotonic() - t_start, 2),
            "passed": len(failures) == 0,
            "failures": failures,
            "reports_sent_total": total_sent,
            "reports_dropped_sim": total_dropped,
            "reports_per_player": {f"p{i+1}": cli.reports_sent for i, cli in enumerate(clients)},
            "pings_answered": len(all_rtts),
            "rtt_ms_median": round(statistics.median(all_rtts), 3) if all_rtts else 0.0,
            "rtt_ms_p95": pct(all_rtts, 0.95),
            "status_events_rx": sum(cli.status_events for cli in clients),
            "ws_state_messages_rx": ws.messages if ws else 0,
            "cycles": cycles,
            "rss_kib": {"initial": baseline["rss_kib"], "final": final_sample["rss_kib"], "peak": max(rss_vals), "growth": rss_growth},
            "fds": {"initial": baseline["fds"], "final": final_sample["fds"], "peak": max(fd_vals), "delta": fd_delta},
            "threads": {"initial": baseline["threads"], "final": final_sample["threads"], "peak": max(th_vals), "delta": th_delta},
            "cpu_pct": {"median": round(statistics.median(cpu_vals), 2), "max": round(max(cpu_vals), 2)},
            "sample_count": len(samples),
            "samples_tail": samples[-10:],
        }
        with open(args.report, "w", encoding="utf-8") as f:
            json.dump(report, f, indent=2)
        write_markdown(report, md_path)
        print(json.dumps({k: v for k, v in report.items() if k != "samples_tail"}, indent=2))
        if not report["passed"]:
            sys.exit(1)
    finally:
        if ws:
            ws.close()
        for cli in clients:
            cli.close()
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
        shutil.rmtree(cfg_dir, ignore_errors=True)


if __name__ == "__main__":
    main()
