#!/usr/bin/env python3
"""
DualPad v1.2.0-beta.1 controlled performance & resource benchmark harness.
Pure Python 3 stdlib (zero external dependencies).

Runs reproducible workloads against the production `dualpad-pc` binary and
(optionally) the isolated `dualpad-test-harness` binary so before/after
optimizations can be compared on identical hardware/runner conditions.
"""
import argparse
import base64
import hashlib
import hmac
import json
import os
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
PAIR_MODE_QR = 0
STYLE_XBOX = 1
STYLE_PS = 0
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
                 lx: int, ly: int, rx: int, ry: int, s_key: bytes) -> bytes:
    body = struct.pack(
        "<2sBBQIHBBhhhhB3s",
        MAGIC, PROTO_VER, MSG_INPUT_REPORT, sid, seq,
        buttons, lt, rt, lx, ly, rx, ry, 0, b"\x00\x00\x00",
    )
    return body + hmac_tag16(s_key, body)


def http_json(port: int, method: str, path: str, token: str = None, body=None, allow_err: bool = False):
    data = json.dumps(body).encode("utf-8") if body is not None else None
    headers = {"Host": f"127.0.0.1:{port}"}
    if token:
        headers["X-DualPad-Token"] = token
    if data is not None:
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(
        f"http://127.0.0.1:{port}{path}", data=data, headers=headers, method=method
    )
    try:
        with urllib.request.urlopen(req, timeout=5) as resp:
            return resp.status, json.loads(resp.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        if allow_err:
            raw = e.read().decode("utf-8", errors="replace")
            try:
                return e.code, json.loads(raw)
            except Exception:
                return e.code, {"error": raw}
        raise


class WsDrain:
    def __init__(self, port: int):
        self.port = port
        self.sock = None
        self.stop_ev = threading.Event()
        self.thread = None
        self.state_msgs = 0
        self.telemetry_msgs = 0
        self.bytes_rx = 0

    def start(self):
        s = socket.create_connection(("127.0.0.1", self.port), timeout=5)
        ws_key = base64.b64encode(secrets.token_bytes(16)).decode("ascii")
        req = (
            f"GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{self.port}\r\n"
            f"Upgrade: websocket\r\nConnection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {ws_key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        s.sendall(req.encode("ascii"))
        buf = b""
        while b"\r\n\r\n" not in buf:
            chunk = s.recv(4096)
            if not chunk:
                raise RuntimeError("WS closed")
            buf += chunk
        if b"101 Switching Protocols" not in buf:
            raise RuntimeError("WS handshake failed")
        tail = buf.split(b"\r\n\r\n", 1)[1]
        self.bytes_rx += len(tail)
        self.state_msgs += tail.count(b'"event":"state"')
        self.telemetry_msgs += tail.count(b'"event":"telemetry"')
        s.settimeout(0.2)
        self.sock = s
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()

    def _run(self):
        while not self.stop_ev.is_set():
            try:
                data = self.sock.recv(65536)
                if not data:
                    break
                self.bytes_rx += len(data)
                self.state_msgs += data.count(b'"event":"state"')
                self.telemetry_msgs += data.count(b'"event":"telemetry"')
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


class BenchClient:
    def __init__(self, udp_port: int, slot: int):
        self.udp_port = udp_port
        self.slot = slot
        self.dev_id = secrets.token_bytes(16)
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("127.0.0.1", 0))
        self.sock.settimeout(0.2)
        self.sid = 0
        self.skey = None
        self.seq = 0

    def pair_qr(self, http_port: int, token: str):
        _, inv = http_json(http_port, "POST", "/api/pair/qr", token, {"prefSlot": self.slot})
        qs = urllib.parse.parse_qs(urllib.parse.urlparse(inv["qrUri"]).query)
        inv_id = int(qs["id"][0], 16)
        k_b64 = qs["k"][0]
        secret = base64.urlsafe_b64decode(k_b64 + "=" * (-len(k_b64) % 4))
        c_nonce = secrets.token_bytes(16)
        req = encode_pair_req(
            PAIR_MODE_QR, self.slot, STYLE_XBOX if self.slot % 2 == 1 else STYLE_PS,
            0, inv_id, self.dev_id, c_nonce, f"BenchP{self.slot}", secret,
        )
        deadline = time.monotonic() + 3.0
        self.sock.sendto(req, ("127.0.0.1", self.udp_port))
        while time.monotonic() < deadline:
            try:
                data, _ = self.sock.recvfrom(256)
            except socket.timeout:
                self.sock.sendto(req, ("127.0.0.1", self.udp_port))
                continue
            if len(data) == 120 and data[:4] == b"DP\x11\x81":
                if not hmac.compare_digest(hmac_tag16(secret, data[:104]), data[104:120]):
                    continue
                status, _slot, _eff, _flags, sid = struct.unpack_from("<BBBBQ", data, 4)
                if status != 0:
                    raise RuntimeError(f"pair failed status={status}")
                s_nonce = data[16:32]
                self.sid = sid
                self.skey = xor_mask(b"dualpad-v1.1-wrap-sess:", secret, c_nonce, s_nonce, data[32:64])
                self.sock.setblocking(False)
                return
        raise RuntimeError("pair timeout")

    def send_frame(self, frame: int):
        self.seq += 1
        dpad = DPAD_CYCLE[(frame // 6 + self.slot) % len(DPAD_CYCLE)]
        btn = 0x1000 if ((frame + self.slot) % 3 == 0) else 0
        lt = (frame * 5) % 256
        rt = (255 - frame * 3) % 256
        lx = ((frame * 719 + self.slot * 997) % 60000) - 30000
        ly = ((frame * 521 + self.slot * 613) % 60000) - 30000
        rx = ((frame * 389) % 60000) - 30000
        ry = ((frame * 277) % 60000) - 30000
        self.sock.sendto(encode_input(self.sid, self.seq, dpad | btn, lt, rt, lx, ly, rx, ry, self.skey), ("127.0.0.1", self.udp_port))
        while True:
            try:
                self.sock.recvfrom(256)
            except (BlockingIOError, socket.timeout, OSError):
                break

    def close(self):
        self.sock.close()


def read_proc(pid: int):
    with open(f"/proc/{pid}/stat", "r", encoding="utf-8") as f:
        stat = f.read().rsplit(")", 1)[1].split()
    cpu_ticks = int(stat[11]) + int(stat[12])
    rss_kib = 0
    threads = 0
    with open(f"/proc/{pid}/status", "r", encoding="utf-8") as f:
        for line in f:
            if line.startswith("VmRSS:"):
                rss_kib = int(line.split()[1])
            elif line.startswith("Threads:"):
                threads = int(line.split()[1])
    fds = len(os.listdir(f"/proc/{pid}/fd"))
    return cpu_ticks, time.monotonic(), rss_kib, threads, fds


def run_case(bin_path: str, case_name: str, duration: float, port_base: int,
             players: int = 0, use_ws: bool = False, mixed_modes: bool = False,
             rumble: bool = False, profile_burst: bool = False,
             scan_burst: bool = False, ws_reconnect_burst: bool = False):
    http_port, udp_port, apk_port = port_base, port_base + 1, port_base + 2
    cfg_dir = tempfile.mkdtemp(prefix=f"dualpad-bench-{case_name}-")
    env = os.environ.copy()
    env.update({
        "NO_WINDOW": "1",
        "HTTP_PORT": str(http_port),
        "UDP_PORT": str(udp_port),
        "APK_PORT": str(apk_port),
        "DUALPAD_CONFIG_DIR": cfg_dir,
    })
    proc = subprocess.Popen([bin_path], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    clients = []
    ws = None
    try:
        deadline = time.monotonic() + 8.0
        token = None
        while time.monotonic() < deadline:
            try:
                html = urllib.request.urlopen(f"http://127.0.0.1:{http_port}/", timeout=2).read().decode("utf-8")
                m = 'name="dualpad-token" content="'
                if m in html:
                    token = html.split(m, 1)[1].split('"', 1)[0]
                    break
            except Exception:
                time.sleep(0.05)
        if not token:
            raise RuntimeError(f"{case_name}: server failed to start")

        if mixed_modes:
            http_json(http_port, "POST", "/api/players/1", token, {"outputMode": "xbox"})
            http_json(http_port, "POST", "/api/players/2", token, {"outputMode": "ds4"})
            http_json(http_port, "POST", "/api/players/3", token, {"outputMode": "keyboard"})
            http_json(http_port, "POST", "/api/players/4", token, {"outputMode": "xbox"})

        for s in range(1, players + 1):
            c = BenchClient(udp_port, s)
            c.pair_qr(http_port, token)
            clients.append(c)

        if use_ws:
            ws = WsDrain(http_port)
            ws.start()

        # Short 0.5 s warm-up
        for f in range(30):
            for c in clients:
                c.send_frame(f)
            time.sleep(1.0 / 60.0)

        t0_cpu, t0_ts, rss_init, thr_init, fds_init = read_proc(proc.pid)
        rss_peak = rss_init
        thr_peak = thr_init
        fds_peak = fds_init
        ws_state0 = ws.state_msgs if ws else 0
        ws_tel0 = ws.telemetry_msgs if ws else 0
        ws_bytes0 = ws.bytes_rx if ws else 0

        hz = os.sysconf(os.sysconf_names["SC_CLK_TCK"])
        start = time.monotonic()
        end = start + duration
        frame = 0
        next_extra = start + 0.5
        ws_cycles = 0
        ops_done = 0

        while time.monotonic() < end:
            now = time.monotonic()
            frame += 1
            for c in clients:
                c.send_frame(frame)

            if rumble and now >= next_extra:
                for slot in (1, 2, 4):
                    if slot <= players:
                        http_json(http_port, "POST", "/api/test/rumble", token,
                                  {"slot": slot, "large": 180 if (frame // 30) % 2 == 0 else 90, "small": 120},
                                  allow_err=True)
                        ops_done += 1
                next_extra = now + 0.4
            elif profile_burst and now >= next_extra:
                prof = ["keyboard-4p", "default", "fighting-arcade", "blur-racing"][ops_done % 4]
                http_json(http_port, "POST", "/api/profiles/apply", token, {"id": prof}, allow_err=True)
                ops_done += 1
                next_extra = now + 0.5
            elif scan_burst and now >= next_extra:
                http_json(http_port, "GET", "/api/devices/windows?force=1", allow_err=True)
                ops_done += 1
                next_extra = now + 0.25
            elif ws_reconnect_burst and ws_cycles < 20 and now >= next_extra:
                tmp_ws = WsDrain(http_port)
                tmp_ws.start()
                time.sleep(0.05)
                tmp_ws.close()
                ws_cycles += 1
                ops_done += 1
                next_extra = now + 0.25

            if frame % 30 == 0:
                _, _, rss_cur, thr_cur, fds_cur = read_proc(proc.pid)
                rss_peak = max(rss_peak, rss_cur)
                thr_peak = max(thr_peak, thr_cur)
                fds_peak = max(fds_peak, fds_cur)

            sleep_for = (1.0 / 60.0) - (time.monotonic() - now)
            if sleep_for > 0:
                time.sleep(sleep_for)

        t1_cpu, t1_ts, rss_end, thr_end, fds_end = read_proc(proc.pid)
        elapsed = max(0.001, t1_ts - t0_ts)
        cpu_pct = round(((t1_cpu - t0_cpu) / hz) / elapsed * 100.0, 2)
        ws_state = (ws.state_msgs - ws_state0) if ws else 0
        ws_tel = (ws.telemetry_msgs - ws_tel0) if ws else 0
        ws_bytes = (ws.bytes_rx - ws_bytes0) if ws else 0
        return {
            "case": case_name,
            "binary": os.path.basename(bin_path),
            "players": players,
            "duration_s": round(elapsed, 2),
            "cpu_pct": cpu_pct,
            "rss_initial_kib": rss_init,
            "rss_peak_kib": max(rss_peak, rss_end),
            "rss_final_kib": rss_end,
            "rss_growth_kib": rss_end - rss_init,
            "threads_initial": thr_init,
            "threads_peak": max(thr_peak, thr_end),
            "threads_delta": thr_end - thr_init,
            "fds_initial": fds_init,
            "fds_delta": fds_end - fds_init,
            "ws_state_msgs": ws_state,
            "ws_telemetry_msgs": ws_tel,
            "ws_msgs_per_sec": round((ws_state + ws_tel) / elapsed, 2),
            "ws_kib_per_sec": round((ws_bytes / 1024.0) / elapsed, 2),
            "extra_ops": ops_done,
        }
    finally:
        if ws:
            ws.close()
        for c in clients:
            c.close()
        proc.terminate()
        try:
            proc.wait(timeout=4)
        except subprocess.TimeoutExpired:
            proc.kill()
        shutil.rmtree(cfg_dir, ignore_errors=True)


def write_markdown(report: dict, path: str):
    lines = [
        f"# DualPad Performance Benchmark ({report['label']})",
        "",
        "| Case | Binary | P | CPU % | RSS init→final (Δ KiB) | Threads (Δ) | FDs (Δ) | WS state/tel | WS KiB/s |",
        "|---|---|---:|---:|---:|---:|---:|---:|---:|",
    ]
    for r in report["results"]:
        lines.append(
            f"| `{r['case']}` | `{r['binary']}` | {r['players']} | {r['cpu_pct']}% | "
            f"{r['rss_initial_kib']:,}→{r['rss_final_kib']:,} ({r['rss_growth_kib']:+,}) | "
            f"{r['threads_initial']} ({r['threads_delta']:+d}) | {r['fds_initial']} ({r['fds_delta']:+d}) | "
            f"{r['ws_state_msgs']}/{r['ws_telemetry_msgs']} | {r['ws_kib_per_sec']} |"
        )
    lines.append("")
    with open(path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True)
    ap.add_argument("--harness-bin", default="")
    ap.add_argument("--duration-per-case", type=float, default=8.0)
    ap.add_argument("--label", default="baseline")
    ap.add_argument("--out", required=True)
    ap.add_argument("--markdown", default="")
    args = ap.parse_args()

    bin_path = os.path.abspath(args.bin)
    hbin = os.path.abspath(args.harness_bin) if args.harness_bin else ""
    dur = args.duration_per_case
    results = []

    cases = [
        ("idle_server", bin_path, dict(players=0, use_ws=False)),
        ("one_player_60hz", bin_path, dict(players=1, use_ws=False)),
        ("two_players_60hz_ws", bin_path, dict(players=2, use_ws=True)),
        ("four_players_60hz", bin_path, dict(players=4, use_ws=False)),
        ("four_players_60hz_ws", bin_path, dict(players=4, use_ws=True)),
    ]
    if hbin and os.path.isfile(hbin):
        cases.extend([
            ("four_mixed_backends_ws", hbin, dict(players=4, use_ws=True, mixed_modes=True)),
            ("four_players_rumble_ws", hbin, dict(players=4, use_ws=True, mixed_modes=True, rumble=True)),
        ])
    cases.extend([
        ("profile_switching_burst", bin_path, dict(players=4, use_ws=True, profile_burst=True)),
        ("device_scanner_refresh_burst", bin_path, dict(players=4, use_ws=True, scan_burst=True)),
        ("ws_reconnect_burst", bin_path, dict(players=4, use_ws=True, ws_reconnect_burst=True)),
    ])

    for i, (name, target, kwargs) in enumerate(cases):
        res = run_case(target, name, dur, 24000 + i * 10, **kwargs)
        results.append(res)
        print(f"[{name}] cpu={res['cpu_pct']}% rss_delta={res['rss_growth_kib']:+}KiB ws={res['ws_state_msgs']}/{res['ws_telemetry_msgs']} ({res['ws_kib_per_sec']} KiB/s)")

    out_dir = os.path.dirname(os.path.abspath(args.out))
    os.makedirs(out_dir, exist_ok=True)
    report = {
        "label": args.label,
        "duration_per_case_s": dur,
        "results": results,
    }
    with open(args.out, "w", encoding="utf-8") as f:
        json.dump(report, f, indent=2)
    md = args.markdown or (os.path.splitext(args.out)[0] + ".md")
    write_markdown(report, md)
    print(f"Wrote benchmark report to {args.out} and {md}")


if __name__ == "__main__":
    main()
