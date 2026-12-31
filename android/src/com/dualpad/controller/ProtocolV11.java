package com.dualpad.controller;

import java.net.URI;
import java.net.URLDecoder;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.Base64;
import java.util.HashMap;
import java.util.Map;
import javax.crypto.Mac;
import javax.crypto.spec.SecretKeySpec;

/**
 * DualPad v1.1 authenticated binary UDP protocol codec and URI validator.
 * Pure Java 11 (no Android framework dependency) so JUnit tests execute identically on JVM.
 */
public final class ProtocolV11 {

    public static final byte MAGIC_0 = 'D';
    public static final byte MAGIC_1 = 'P';
    public static final int PROTOCOL_VERSION = 0x11;
    public static final int QR_URI_VERSION = 2;
    public static final int MAX_PLAYERS = 4;
    public static final int TAG_LEN = 16;

    public static final int MSG_PAIR_REQ = 0x01;
    public static final int MSG_INPUT_REPORT = 0x02;
    public static final int MSG_PING = 0x03;
    public static final int MSG_DISCONNECT = 0x04;
    public static final int MSG_STYLE_UPDATE = 0x05;

    public static final int MSG_PAIR_ACK = 0x81;
    public static final int MSG_STATUS_EVENT = 0x82;
    public static final int MSG_PONG = 0x83;
    public static final int MSG_DISCONNECT_NOTICE = 0x84;

    public static final int PAIR_REQ_LEN = 80;
    public static final int PAIR_ACK_LEN = 120;
    public static final int INPUT_REPORT_LEN = 48;
    public static final int PING_LEN = 36;
    public static final int PONG_LEN = 36;
    public static final int DISCONNECT_LEN = 36;
    public static final int DISCONNECT_NOTICE_LEN = 36;
    public static final int STYLE_UPDATE_LEN = 36;
    public static final int STATUS_EVENT_LEN = 40;

    public static final int PAIR_MODE_QR = 0;
    public static final int PAIR_MODE_MANUAL = 1;
    public static final int PAIR_MODE_RECONNECT = 2;

    public static final int PAIR_FLAG_USER_INITIATED = 0x01;

    public static final int STYLE_PS = 0;
    public static final int STYLE_XBOX = 1;
    public static final int STYLE_UNCHANGED = 0xFF;

    public static final int REPORT_FLAG_PERIODIC = 0x01;
    public static final int REPORT_FLAG_NEUTRAL = 0x02;

    public static final int PONG_FLAG_INPUT_STALE = 0x01;
    public static final int PONG_FLAG_XBOX_READY = 0x02;

    public static final int STATUS_FLAG_RUMBLE_VALID = 0x01;
    public static final int STATUS_FLAG_SLOT_CHANGED = 0x02;
    public static final int STATUS_FLAG_STYLE_CHANGED = 0x04;

    public static final int DISC_REASON_USER_EXIT = 0;
    public static final int DISC_REASON_APP_PAUSE = 1;

    public static final int NOTICE_MANUAL_DISCONNECT = 0;
    public static final int NOTICE_DEVICE_FORGOTTEN = 1;
    public static final int NOTICE_SESSION_EXPIRED = 2;
    public static final int NOTICE_SERVER_SHUTDOWN = 3;

    public static final int STATUS_OK = 0;
    public static final int STATUS_PENDING_APPROVAL = 1;
    public static final int STATUS_ERR_INVALID_INVITE = 2;
    public static final int STATUS_ERR_SLOT_OCCUPIED = 3;
    public static final int STATUS_ERR_SLOTS_FULL = 4;
    public static final int STATUS_ERR_UNAUTHORIZED = 5;
    public static final int STATUS_ERR_RATE_LIMITED = 6;
    public static final int STATUS_ERR_VERSION_MISMATCH = 7;
    public static final int STATUS_ERR_MANUAL_DISCONNECT = 8;

    private ProtocolV11() {}

    public static byte[] computeTag(byte[] key, byte[] data, int bodyLen) {
        try {
            Mac mac = Mac.getInstance("HmacSHA256");
            mac.init(new SecretKeySpec(key, "HmacSHA256"));
            mac.update(data, 0, bodyLen);
            byte[] full = mac.doFinal();
            return Arrays.copyOf(full, TAG_LEN);
        } catch (Exception e) {
            throw new IllegalStateException("HMAC-SHA256 unavailable", e);
        }
    }

    public static boolean verifyTag(byte[] key, byte[] packet, int len) {
        if (key == null || key.length != 32 || packet == null || len < TAG_LEN) {
            return false;
        }
        int split = len - TAG_LEN;
        byte[] expected = computeTag(key, packet, split);
        byte[] actual = Arrays.copyOfRange(packet, split, len);
        return MessageDigest.isEqual(expected, actual);
    }

    public static byte[] manualAuthKey(String code) {
        if (code == null || !code.matches("\\d{6}")) {
            throw new IllegalArgumentException("Manual pairing code must be exactly 6 digits");
        }
        return sha256("dualpad-v1.1-manual-pair:".getBytes(StandardCharsets.US_ASCII),
                code.getBytes(StandardCharsets.US_ASCII));
    }

    public static byte[] unwrapSessionKey(byte[] authKey, byte[] clientNonce, byte[] serverNonce, byte[] wrapped) {
        return xorWithDomain("dualpad-v1.1-wrap-sess:", authKey, clientNonce, serverNonce, wrapped);
    }

    public static byte[] unwrapDeviceKey(byte[] authKey, byte[] clientNonce, byte[] serverNonce, byte[] wrapped) {
        return xorWithDomain("dualpad-v1.1-wrap-dev:", authKey, clientNonce, serverNonce, wrapped);
    }

    private static byte[] xorWithDomain(String domain, byte[] authKey, byte[] clientNonce, byte[] serverNonce, byte[] input) {
        try {
            MessageDigest md = MessageDigest.getInstance("SHA-256");
            md.update(domain.getBytes(StandardCharsets.US_ASCII));
            md.update(authKey);
            md.update(clientNonce);
            md.update(serverNonce);
            byte[] mask = md.digest();
            byte[] out = new byte[32];
            for (int i = 0; i < 32; i++) {
                out[i] = (byte) (input[i] ^ mask[i]);
            }
            return out;
        } catch (Exception e) {
            throw new IllegalStateException("SHA-256 unavailable", e);
        }
    }

    private static byte[] sha256(byte[] a, byte[] b) {
        try {
            MessageDigest md = MessageDigest.getInstance("SHA-256");
            md.update(a);
            md.update(b);
            return md.digest();
        } catch (Exception e) {
            throw new IllegalStateException("SHA-256 unavailable", e);
        }
    }

    private static void writeHeader(ByteBuffer bb, int msgType) {
        bb.put(MAGIC_0);
        bb.put(MAGIC_1);
        bb.put((byte) PROTOCOL_VERSION);
        bb.put((byte) msgType);
    }

    private static void sign(byte[] buf, int bodyLen, byte[] key) {
        byte[] tag = computeTag(key, buf, bodyLen);
        System.arraycopy(tag, 0, buf, bodyLen, TAG_LEN);
    }

    public static int parseHeader(byte[] buf, int len) {
        if (buf == null || len < 4) return -1;
        if (buf[0] != MAGIC_0 || buf[1] != MAGIC_1) return -1;
        if ((buf[2] & 0xFF) != PROTOCOL_VERSION) return -2; // legacy version
        return buf[3] & 0xFF;
    }

    public static byte[] encodePairReq(
            int pairMode,
            int prefSlot,
            int initialStyle,
            long inviteId,
            byte[] deviceId,
            byte[] clientNonce,
            String deviceName,
            byte[] authKey
    ) {
        return encodePairReq(pairMode, prefSlot, initialStyle, 0, inviteId, deviceId, clientNonce, deviceName, authKey);
    }

    public static byte[] encodePairReq(
            int pairMode,
            int prefSlot,
            int initialStyle,
            int flags,
            long inviteId,
            byte[] deviceId,
            byte[] clientNonce,
            String deviceName,
            byte[] authKey
    ) {
        byte[] buf = new byte[PAIR_REQ_LEN];
        ByteBuffer bb = ByteBuffer.wrap(buf).order(ByteOrder.LITTLE_ENDIAN);
        writeHeader(bb, MSG_PAIR_REQ);
        bb.put((byte) (pairMode & 0xFF));
        bb.put((byte) Math.max(0, Math.min(MAX_PLAYERS, prefSlot)));
        bb.put((byte) (initialStyle == STYLE_XBOX ? STYLE_XBOX : STYLE_PS));
        bb.put((byte) (flags & 0xFF));
        bb.putLong(inviteId);
        bb.put(deviceId, 0, 16);
        bb.put(clientNonce, 0, 16);
        byte[] nameBytes = (deviceName == null ? "" : deviceName).getBytes(StandardCharsets.UTF_8);
        int copyLen = Math.min(16, nameBytes.length);
        // Avoid splitting a multi-byte UTF-8 sequence when truncating.
        while (copyLen > 0 && copyLen < nameBytes.length && (nameBytes[copyLen] & 0xC0) == 0x80) {
            copyLen--;
        }
        bb.put(nameBytes, 0, copyLen);
        sign(buf, 64, authKey);
        return buf;
    }

    public static final class PairAck {
        public final int status;
        public final int assignedSlot;
        public final int effectiveStyle;
        public final int flags;
        public final long sessionId;
        public final byte[] serverNonce;
        public final byte[] wrappedSessionKey;
        public final byte[] wrappedDeviceKey;
        public final byte[] echoNonce;
        public final boolean macVerified;

        public PairAck(int status, int assignedSlot, int effectiveStyle, int flags, long sessionId,
                       byte[] serverNonce, byte[] wrappedSessionKey, byte[] wrappedDeviceKey,
                       byte[] echoNonce, boolean macVerified) {
            this.status = status;
            this.assignedSlot = assignedSlot;
            this.effectiveStyle = effectiveStyle;
            this.flags = flags;
            this.sessionId = sessionId;
            this.serverNonce = serverNonce;
            this.wrappedSessionKey = wrappedSessionKey;
            this.wrappedDeviceKey = wrappedDeviceKey;
            this.echoNonce = echoNonce;
            this.macVerified = macVerified;
        }
    }

    public static PairAck decodePairAck(byte[] buf, int len, byte[] authKey, byte[] expectedClientNonce) {
        if (parseHeader(buf, len) != MSG_PAIR_ACK || len != PAIR_ACK_LEN) return null;
        boolean macOk = verifyTag(authKey, buf, len);
        ByteBuffer bb = ByteBuffer.wrap(buf, 0, len).order(ByteOrder.LITTLE_ENDIAN);
        bb.position(4);
        int status = bb.get() & 0xFF;
        int assignedSlot = bb.get() & 0xFF;
        int effectiveStyle = bb.get() & 0xFF;
        int flags = bb.get() & 0xFF;
        long sessionId = bb.getLong();
        byte[] serverNonce = new byte[16];
        bb.get(serverNonce);
        byte[] wrappedSess = new byte[32];
        bb.get(wrappedSess);
        byte[] wrappedDev = new byte[32];
        bb.get(wrappedDev);
        byte[] echoNonce = new byte[8];
        bb.get(echoNonce);

        boolean nonceOk = expectedClientNonce != null && expectedClientNonce.length >= 8
                && MessageDigest.isEqual(echoNonce, Arrays.copyOf(expectedClientNonce, 8));

        // Reject delayed/stale PAIR_ACKs from previous pairing attempts across ALL statuses.
        if (!nonceOk) {
            return null;
        }
        // Security rule: OK, PENDING_APPROVAL, and ERR_MANUAL_DISCONNECT MUST verify the MAC.
        if ((status == STATUS_OK
                || status == STATUS_PENDING_APPROVAL
                || status == STATUS_ERR_MANUAL_DISCONNECT) && !macOk) {
            return null;
        }
        return new PairAck(status, assignedSlot, effectiveStyle, flags, sessionId,
                serverNonce, wrappedSess, wrappedDev, echoNonce, macOk);
    }

    public static byte[] encodeInputReport(
            long sessionId,
            int seq,
            int buttons,
            int leftTrigger,
            int rightTrigger,
            short lx,
            short ly,
            short rx,
            short ry,
            int reportFlags,
            byte[] sessionKey
    ) {
        byte[] buf = new byte[INPUT_REPORT_LEN];
        encodeInputReportInto(buf, sessionId, seq, buttons, leftTrigger, rightTrigger,
                lx, ly, rx, ry, reportFlags, sessionKey);
        return buf;
    }

    public static void encodeInputReportInto(
            byte[] buf,
            long sessionId,
            int seq,
            int buttons,
            int leftTrigger,
            int rightTrigger,
            short lx,
            short ly,
            short rx,
            short ry,
            int reportFlags,
            byte[] sessionKey
    ) {
        Arrays.fill(buf, 29, 32, (byte) 0);
        ByteBuffer bb = ByteBuffer.wrap(buf).order(ByteOrder.LITTLE_ENDIAN);
        writeHeader(bb, MSG_INPUT_REPORT);
        bb.putLong(sessionId);
        bb.putInt(seq);
        bb.putShort((short) (buttons & 0xFFFF));
        bb.put((byte) (leftTrigger & 0xFF));
        bb.put((byte) (rightTrigger & 0xFF));
        bb.putShort(lx);
        bb.putShort(ly);
        bb.putShort(rx);
        bb.putShort(ry);
        bb.put((byte) (reportFlags & 0xFF));
        sign(buf, 32, sessionKey);
    }

    public static byte[] encodePing(long sessionId, int pingSeq, byte[] sessionKey) {
        byte[] buf = new byte[PING_LEN];
        ByteBuffer bb = ByteBuffer.wrap(buf).order(ByteOrder.LITTLE_ENDIAN);
        writeHeader(bb, MSG_PING);
        bb.putLong(sessionId);
        bb.putInt(pingSeq);
        bb.putInt(0);
        sign(buf, 20, sessionKey);
        return buf;
    }

    public static final class Pong {
        public final long sessionId;
        public final int pingSeq;
        public final int assignedSlot;
        public final int flags;

        public Pong(long sessionId, int pingSeq, int assignedSlot, int flags) {
            this.sessionId = sessionId;
            this.pingSeq = pingSeq;
            this.assignedSlot = assignedSlot;
            this.flags = flags;
        }
    }

    public static Pong decodePong(byte[] buf, int len, byte[] sessionKey) {
        if (parseHeader(buf, len) != MSG_PONG || len != PONG_LEN || !verifyTag(sessionKey, buf, len)) {
            return null;
        }
        ByteBuffer bb = ByteBuffer.wrap(buf, 0, len).order(ByteOrder.LITTLE_ENDIAN);
        bb.position(4);
        long sid = bb.getLong();
        int seq = bb.getInt();
        int slot = bb.get() & 0xFF;
        int flags = bb.get() & 0xFF;
        return new Pong(sid, seq, slot, flags);
    }

    public static byte[] encodeDisconnect(long sessionId, int seq, int reason, byte[] sessionKey) {
        byte[] buf = new byte[DISCONNECT_LEN];
        ByteBuffer bb = ByteBuffer.wrap(buf).order(ByteOrder.LITTLE_ENDIAN);
        writeHeader(bb, MSG_DISCONNECT);
        bb.putLong(sessionId);
        bb.putInt(seq);
        bb.put((byte) (reason & 0xFF));
        sign(buf, 20, sessionKey);
        return buf;
    }

    public static final class DisconnectNotice {
        public final long sessionId;
        public final int serverSeq;
        public final int reason;

        public DisconnectNotice(long sessionId, int serverSeq, int reason) {
            this.sessionId = sessionId;
            this.serverSeq = serverSeq;
            this.reason = reason;
        }
    }

    public static DisconnectNotice decodeDisconnectNotice(byte[] buf, int len, byte[] sessionKey) {
        if (parseHeader(buf, len) != MSG_DISCONNECT_NOTICE || len != DISCONNECT_NOTICE_LEN
                || !verifyTag(sessionKey, buf, len)) {
            return null;
        }
        ByteBuffer bb = ByteBuffer.wrap(buf, 0, len).order(ByteOrder.LITTLE_ENDIAN);
        bb.position(4);
        return new DisconnectNotice(bb.getLong(), bb.getInt(), bb.get() & 0xFF);
    }

    public static byte[] encodeStyleUpdate(long sessionId, int ctrlSeq, int style, byte[] sessionKey) {
        byte[] buf = new byte[STYLE_UPDATE_LEN];
        ByteBuffer bb = ByteBuffer.wrap(buf).order(ByteOrder.LITTLE_ENDIAN);
        writeHeader(bb, MSG_STYLE_UPDATE);
        bb.putLong(sessionId);
        bb.putInt(ctrlSeq);
        bb.put((byte) (style == STYLE_XBOX ? STYLE_XBOX : STYLE_PS));
        sign(buf, 20, sessionKey);
        return buf;
    }

    public static final class StatusEvent {
        public final long sessionId;
        public final int serverSeq;
        public final int assignedSlot;
        public final int largeMotor;
        public final int smallMotor;
        public final int styleUpdate;
        public final int eventFlags;

        public StatusEvent(long sessionId, int serverSeq, int assignedSlot,
                           int largeMotor, int smallMotor, int styleUpdate, int eventFlags) {
            this.sessionId = sessionId;
            this.serverSeq = serverSeq;
            this.assignedSlot = assignedSlot;
            this.largeMotor = largeMotor;
            this.smallMotor = smallMotor;
            this.styleUpdate = styleUpdate;
            this.eventFlags = eventFlags;
        }
    }

    public static StatusEvent decodeStatusEvent(byte[] buf, int len, byte[] sessionKey) {
        if (parseHeader(buf, len) != MSG_STATUS_EVENT || len != STATUS_EVENT_LEN
                || !verifyTag(sessionKey, buf, len)) {
            return null;
        }
        ByteBuffer bb = ByteBuffer.wrap(buf, 0, len).order(ByteOrder.LITTLE_ENDIAN);
        bb.position(4);
        return new StatusEvent(
                bb.getLong(),
                bb.getInt(),
                bb.get() & 0xFF,
                bb.get() & 0xFF,
                bb.get() & 0xFF,
                bb.get() & 0xFF,
                bb.get() & 0xFF
        );
    }

    public static String bytesToHex(byte[] bytes) {
        StringBuilder sb = new StringBuilder(bytes.length * 2);
        for (byte b : bytes) {
            sb.append(Character.forDigit((b >>> 4) & 0xF, 16));
            sb.append(Character.forDigit(b & 0xF, 16));
        }
        return sb.toString();
    }

    public static byte[] hexToBytes(String hex) {
        if (hex == null || hex.length() % 2 != 0) {
            throw new IllegalArgumentException("Invalid hex string");
        }
        int len = hex.length() / 2;
        byte[] out = new byte[len];
        for (int i = 0; i < len; i++) {
            int hi = Character.digit(hex.charAt(i * 2), 16);
            int lo = Character.digit(hex.charAt(i * 2 + 1), 16);
            if (hi < 0 || lo < 0) throw new IllegalArgumentException("Invalid hex character");
            out[i] = (byte) ((hi << 4) | lo);
        }
        return out;
    }

    /** Validated QR or manual connection parameters. */
    public static final class ConnectionConfig {
        public final int pairMode;
        public final String host;
        public final int port;
        public final int prefSlot;
        public final long inviteId;
        public final byte[] secretKey;
        public final String manualCode;

        public ConnectionConfig(int pairMode, String host, int port, int prefSlot,
                                long inviteId, byte[] secretKey, String manualCode) {
            this.pairMode = pairMode;
            this.host = host;
            this.port = port;
            this.prefSlot = prefSlot;
            this.inviteId = inviteId;
            this.secretKey = secretKey;
            this.manualCode = manualCode;
        }

        public static boolean isValidHost(String host) {
            if (host == null) return false;
            String h = host.trim();
            if (h.isEmpty() || h.length() > 253) return false;
            if (h.contains(" ") || h.contains("/") || h.contains("?") || h.contains("@")) return false;
            return h.matches("[A-Za-z0-9._:\\[\\]-]+");
        }

        public static ConnectionConfig parseQrUri(String raw) {
            if (raw == null || raw.trim().isEmpty()) {
                throw new IllegalArgumentException("Empty QR code");
            }
            URI uri = URI.create(raw.trim());
            if (!"dualpad".equalsIgnoreCase(uri.getScheme())) {
                throw new IllegalArgumentException("Expected dualpad:// QR code (update PC hub to v1.2.0-beta.1)");
            }
            String host = uri.getHost();
            if (!isValidHost(host)) {
                throw new IllegalArgumentException("Invalid PC host in QR code");
            }
            int port = uri.getPort();
            if (port < 1 || port > 65535) {
                throw new IllegalArgumentException("Invalid UDP port in QR code");
            }
            Map<String, String> params = parseQuery(uri.getRawQuery());
            String vStr = params.get("v");
            if (!String.valueOf(QR_URI_VERSION).equals(vStr)) {
                throw new IllegalArgumentException("Unsupported QR protocol version; update both DualPad apps to v1.2.0-beta.1");
            }
            String idHex = params.get("id");
            if (idHex == null || !idHex.matches("[0-9a-fA-F]{16}")) {
                throw new IllegalArgumentException("Missing or invalid invite ID");
            }
            long inviteId = Long.parseUnsignedLong(idHex, 16);
            String kB64 = params.get("k");
            if (kB64 == null || kB64.isEmpty()) {
                throw new IllegalArgumentException("Missing invite secret key");
            }
            byte[] secret = Base64.getUrlDecoder().decode(kB64);
            if (secret.length != 32) {
                throw new IllegalArgumentException("Invalid invite secret length");
            }
            int slot = 0;
            if (params.containsKey("slot")) {
                slot = Integer.parseInt(params.get("slot"));
                if (slot < 0 || slot > MAX_PLAYERS) {
                    throw new IllegalArgumentException("Player slot must be between 0 and " + MAX_PLAYERS);
                }
            }
            return new ConnectionConfig(PAIR_MODE_QR, host, port, slot, inviteId, secret, null);
        }

        public static ConnectionConfig forManual(String host, String portText, int prefSlot, String code) {
            if (!isValidHost(host)) {
                throw new IllegalArgumentException("Enter a valid PC IP address or hostname");
            }
            int port;
            try {
                port = Integer.parseInt(portText.trim());
            } catch (Exception e) {
                throw new IllegalArgumentException("UDP port must be a number from 1 to 65535");
            }
            if (port < 1 || port > 65535) {
                throw new IllegalArgumentException("UDP port must be between 1 and 65535");
            }
            if (prefSlot < 0 || prefSlot > MAX_PLAYERS) {
                throw new IllegalArgumentException("Invalid player slot preference (expected 0.." + MAX_PLAYERS + ")");
            }
            String cleanCode = code == null ? "" : code.trim();
            if (!cleanCode.matches("\\d{6}")) {
                throw new IllegalArgumentException("Enter the 6-digit pairing code shown on the PC dashboard");
            }
            return new ConnectionConfig(PAIR_MODE_MANUAL, host.trim(), port, prefSlot, 0L,
                    manualAuthKey(cleanCode), cleanCode);
        }

        public static ConnectionConfig forReconnect(String host, String portText, int prefSlot) {
            if (!isValidHost(host)) {
                throw new IllegalArgumentException("Enter a valid PC IP address or hostname");
            }
            int port;
            try {
                port = Integer.parseInt(portText.trim());
            } catch (Exception e) {
                throw new IllegalArgumentException("UDP port must be a number from 1 to 65535");
            }
            if (port < 1 || port > 65535) {
                throw new IllegalArgumentException("UDP port must be between 1 and 65535");
            }
            int slot = Math.max(0, Math.min(MAX_PLAYERS, prefSlot));
            return new ConnectionConfig(PAIR_MODE_RECONNECT, host.trim(), port, slot, 0L, null, null);
        }

        private static Map<String, String> parseQuery(String query) {
            Map<String, String> map = new HashMap<>();
            if (query == null || query.isEmpty()) return map;
            for (String pair : query.split("&")) {
                int eq = pair.indexOf('=');
                if (eq > 0) {
                    String k = URLDecoder.decode(pair.substring(0, eq), StandardCharsets.UTF_8);
                    String v = URLDecoder.decode(pair.substring(eq + 1), StandardCharsets.UTF_8);
                    map.put(k, v);
                }
            }
            return map;
        }
    }
}
