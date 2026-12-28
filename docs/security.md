# DualPad v1.1.0 Security Architecture

## 1. Threat Model & Trusted Components

DualPad operates strictly over a local Wi-Fi LAN with zero cloud dependencies, telemetry, or external accounts.

- **Trusted**: The host Windows PC desktop user (loopback `127.0.0.1`), the DualPad PC executable, and explicitly paired Android phones holding valid session/device keys.
- **Untrusted**: Other devices on the same Wi-Fi network (cafes, dorms, shared routers), arbitrary websites opened in the PC browser (CSRF / CSWSH), and unauthenticated legacy UDP senders.

## 2. Administrative Isolation

- The PC settings dashboard, HTTP API (`/api/*`), and WebSocket (`/ws`) bind strictly to `127.0.0.1:<HTTP_PORT>` (default `3459`).
- Every request passes `admin_security_middleware`:
  - `Host` header must match loopback (`127.0.0.1`, `localhost`, or `[::1]`) on the bound port.
  - `Origin` header (when present) must match `http://127.0.0.1:<port>` or `http://localhost:<port>`.
  - Every `POST` request requires `X-DualPad-Token` matching the per-process 256-bit OS CSPRNG token injected into the served HTML, verified in constant time (`subtle::ConstantTimeEq`).
  - Body size is capped at `64 KiB`.
  - Responses set `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, `Cache-Control: no-store`, and a restrictive `Content-Security-Policy`.
- No permissive CORS headers are emitted.

## 3. Isolated LAN APK Distribution

- Wi-Fi APK installation runs on a separate HTTP listener (`0.0.0.0:<APK_PORT>`, default `3461`).
- Only two read-only endpoints exist: `GET /download/DualPad.apk` and `GET /download/DualPad.apk.sha256`. Zero admin/API/WebSocket routes are mounted on this listener.
- Sharing is **disabled by default** and returns HTTP `403`. Users enable it temporarily (10 minutes) from the dashboard when installing on a phone.
- File serving checks that the resolved path is a regular file with a `.apk` extension.

## 4. Device Pairing & Credential Storage

- **QR Pairing**: Each invite is generated via `OsRng` with a 64-bit `invite_id` and 256-bit `invite_secret`. Invites are **single-use**, expire in **120 seconds**, and are capped at 8 active invites.
- **Manual Pairing**: Uses a 6-digit temporary code (120 s TTL, invalidated after 5 failed MAC attempts) AND requires explicit click approval on the PC dashboard (P1/P2 or Reject). Pending approvals are capped at 8 (60 s TTL).
- **Rate Limiting**: Pairing attempts are limited to 10 requests per IP per 60 seconds.
- **Reconnect**: Successfully paired devices receive a random 256-bit `device_key` wrapped inside the authenticated `PAIR_ACK`. Subsequent reconnects authenticate using `device_key` without exposing it on the wire.
- **Storage**:
  - PC stores paired devices in `%LOCALAPPDATA%\DualPad\dualpad_devices.json` (on Unix: `$XDG_CONFIG_HOME/dualpad/dualpad_devices.json` with mode `0600`).
  - Android stores `device_id_hex` and `device_key_hex` in private `SharedPreferences` (`MODE_PRIVATE`) with `android:allowBackup="false"`.
- **Revocation**: Clicking **Disconnect** revokes the active session ID and notifies the phone. Clicking **Forget** revokes the active session and permanently deletes the `device_key`.
- **Log Hygiene**: Session keys, device keys, invite secrets, and admin tokens are never written to application logs or public endpoints.

## 5. UDP Protocol Protection

Every DualPad v1.1 UDP packet carries a 128-bit truncated `HMAC-SHA256` tag verified in constant time before modifying session state or injecting controller/keyboard input. See [protocol-v1.1.md](protocol-v1.1.md) for exact wire layouts.

- Unauthenticated legacy v1.0 packets (`0x01`/`0x02`/`0x03`) are dropped immediately without applying input.
- `INPUT_REPORT` packets enforce strictly increasing `u32` sequence numbers to drop duplicates and replays.
- `PAIR_ACK` packets echo `client_nonce[0..8]` and must verify against `auth_key` before a phone accepts keys.

## 6. Safe Operation on Shared Networks

- Prefer a private home Wi-Fi network rather than public hotspots.
- Disable **APK Share** once phones have installed `DualPad.apk`.
- On Windows Firewall prompts, allow `dualpad-pc.exe` on **Private networks only** (UDP `3460`, plus TCP `3461` only if using Wi-Fi APK install).
- UDP payloads are integrity-authenticated (not encrypted), which is appropriate for low-latency gamepad axes/buttons on a trusted LAN. Do not expose port `3460` to the public internet.

## v1.2.0-beta.1 Security & Privacy Additions

- **Credential redaction in logs & diagnostics:** `pc/src/diagnostics.rs` (`sanitize_message`) redacts `k=...` QR keys, 6-digit pairing codes, and 32/64-char hex secrets across all non-alphanumeric delimiters before recording or exporting `dualpad.log` / `/api/diagnostics/export`.
- **CI emulator log sanitization:** `scripts/android-emulator-e2e.sh` never echoes pairing codes, redacts `$CODE` and `$TOKEN` across all text logs and UI dumps, and fails the run if `grep` finds either secret.
- **Safe ViGEmBus Setup Assistant:** Never bundles or auto-installs kernel drivers; requires explicit user consent, verifies TLS download, checks pinned SHA-256 (`89220a7865076b342892f98865f3499fb7c4cfd673159e89d352c360fd014c6a`) and Authenticode publisher (`Nefarius Software Solutions e.U.`).
- **Profile import bounds:** Custom profile JSON imports are capped at 64 KiB, validated strictly against ID regex, lengths, deadzone/threshold/intensity ranges, and valid key bindings; built-in profiles are immutable.
- **Dashboard hardening:** Zero `.innerHTML`, strict CSP, CSRF `X-DualPad-Token` on all mutating routes (including `/api/swap`, `/api/players/disconnect-all`, `/api/profiles/*`, `/api/driver/*`, `/api/desktop/settings`, `/api/diagnostics/clear`, `/api/app/shutdown`).
