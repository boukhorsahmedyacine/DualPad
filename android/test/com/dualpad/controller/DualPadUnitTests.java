package com.dualpad.controller;

import org.junit.Test;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.Arrays;
import java.util.Base64;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import static org.junit.Assert.*;

public class DualPadUnitTests {

    private static String extractJsonString(String json, String key) {
        Pattern p = Pattern.compile("\"" + Pattern.quote(key) + "\"\\s*:\\s*\"([^\"]+)\"");
        Matcher m = p.matcher(json);
        assertTrue("Missing JSON key: " + key, m.find());
        return m.group(1);
    }

    private static long extractJsonUnsignedLong(String json, String key) {
        Pattern p = Pattern.compile("\"" + Pattern.quote(key) + "\"\\s*:\\s*([0-9]+)");
        Matcher m = p.matcher(json);
        assertTrue("Missing numeric JSON key: " + key, m.find());
        return Long.parseUnsignedLong(m.group(1));
    }

    @Test
    public void protocolVectorsMatchRustAndPythonByteForByte() throws Exception {
        String json = new String(
                Files.readAllBytes(Paths.get("../docs/fixtures/protocol_v1_1_vectors.json")),
                StandardCharsets.UTF_8
        );
        byte[] inviteSecret = ProtocolV11.hexToBytes(extractJsonString(json, "invite_secret_hex"));
        byte[] deviceKey = ProtocolV11.hexToBytes(extractJsonString(json, "device_key_hex"));
        byte[] sessionKey = ProtocolV11.hexToBytes(extractJsonString(json, "session_key_hex"));
        byte[] deviceId = ProtocolV11.hexToBytes(extractJsonString(json, "device_id_hex"));
        byte[] clientNonce = ProtocolV11.hexToBytes(extractJsonString(json, "client_nonce_hex"));
        byte[] serverNonce = ProtocolV11.hexToBytes(extractJsonString(json, "server_nonce_hex"));
        long inviteId = extractJsonUnsignedLong(json, "invite_id");
        long sessionId = extractJsonUnsignedLong(json, "session_id");
        String manualCode = extractJsonString(json, "manual_code");

        assertEquals(
                extractJsonString(json, "manual_auth_key_hex"),
                ProtocolV11.bytesToHex(ProtocolV11.manualAuthKey(manualCode))
        );

        byte[] req = ProtocolV11.encodePairReq(
                ProtocolV11.PAIR_MODE_QR, 1, ProtocolV11.STYLE_XBOX,
                inviteId, deviceId, clientNonce, "Pixel8", inviteSecret
        );
        assertEquals(extractJsonString(json, "pair_req_hex"), ProtocolV11.bytesToHex(req));

        byte[] ackRaw = ProtocolV11.hexToBytes(extractJsonString(json, "pair_ack_hex"));
        ProtocolV11.PairAck ack = ProtocolV11.decodePairAck(ackRaw, ackRaw.length, inviteSecret, clientNonce);
        assertNotNull(ack);
        assertTrue(ack.macVerified);
        assertEquals(ProtocolV11.STATUS_OK, ack.status);
        assertEquals(1, ack.assignedSlot);
        assertEquals(sessionId, ack.sessionId);
        assertArrayEquals(sessionKey, ProtocolV11.unwrapSessionKey(inviteSecret, clientNonce, serverNonce, ack.wrappedSessionKey));
        assertArrayEquals(deviceKey, ProtocolV11.unwrapDeviceKey(inviteSecret, clientNonce, serverNonce, ack.wrappedDeviceKey));

        // Tampered ACK MUST be rejected
        byte[] badAck = Arrays.copyOf(ackRaw, ackRaw.length);
        badAck[10] ^= 0x01;
        assertNull(ProtocolV11.decodePairAck(badAck, badAck.length, inviteSecret, clientNonce));

        // Wrong client nonce echo MUST be rejected
        byte[] wrongNonce = Arrays.copyOf(clientNonce, clientNonce.length);
        wrongNonce[0] ^= 0x55;
        assertNull(ProtocolV11.decodePairAck(ackRaw, ackRaw.length, inviteSecret, wrongNonce));

        byte[] report = ProtocolV11.encodeInputReport(
                sessionId, 42, 0x1101, 128, 255,
                (short) 12000, (short) -16000, (short) 32767, (short) -32767,
                ProtocolV11.REPORT_FLAG_PERIODIC, sessionKey
        );
        assertEquals(extractJsonString(json, "input_report_hex"), ProtocolV11.bytesToHex(report));

        byte[] ping = ProtocolV11.encodePing(sessionId, 7, sessionKey);
        assertEquals(extractJsonString(json, "ping_hex"), ProtocolV11.bytesToHex(ping));

        byte[] pongRaw = ProtocolV11.hexToBytes(extractJsonString(json, "pong_hex"));
        ProtocolV11.Pong pong = ProtocolV11.decodePong(pongRaw, pongRaw.length, sessionKey);
        assertNotNull(pong);
        assertEquals(7, pong.pingSeq);
        assertEquals(1, pong.assignedSlot);

        byte[] disc = ProtocolV11.encodeDisconnect(sessionId, 43, ProtocolV11.DISC_REASON_APP_PAUSE, sessionKey);
        assertEquals(extractJsonString(json, "disconnect_hex"), ProtocolV11.bytesToHex(disc));

        byte[] noticeRaw = ProtocolV11.hexToBytes(extractJsonString(json, "disconnect_notice_hex"));
        ProtocolV11.DisconnectNotice dn = ProtocolV11.decodeDisconnectNotice(noticeRaw, noticeRaw.length, sessionKey);
        assertNotNull(dn);
        assertEquals(ProtocolV11.NOTICE_MANUAL_DISCONNECT, dn.reason);

        byte[] style = ProtocolV11.encodeStyleUpdate(sessionId, 44, ProtocolV11.STYLE_XBOX, sessionKey);
        assertEquals(extractJsonString(json, "style_update_hex"), ProtocolV11.bytesToHex(style));

        byte[] statusRaw = ProtocolV11.hexToBytes(extractJsonString(json, "status_event_hex"));
        ProtocolV11.StatusEvent ev = ProtocolV11.decodeStatusEvent(statusRaw, statusRaw.length, sessionKey);
        assertNotNull(ev);
        assertEquals(2, ev.assignedSlot);
        assertEquals(200, ev.largeMotor);
        assertEquals(100, ev.smallMotor);
        assertEquals(ProtocolV11.STYLE_UNCHANGED, ev.styleUpdate);

        // QR URI validation
        ProtocolV11.ConnectionConfig cfg = ProtocolV11.ConnectionConfig.parseQrUri(extractJsonString(json, "qr_uri"));
        assertEquals("192.168.1.50", cfg.host);
        assertEquals(3460, cfg.port);
        assertEquals(1, cfg.prefSlot);
        assertEquals(inviteId, cfg.inviteId);
        assertArrayEquals(inviteSecret, cfg.secretKey);
    }

    @Test
    public void qrAndManualValidationRejectInvalidInputs() {
        String validK = Base64.getUrlEncoder().withoutPadding().encodeToString(new byte[32]);
        assertThrows(IllegalArgumentException.class, () ->
                ProtocolV11.ConnectionConfig.parseQrUri("http://192.168.1.5:3460?v=2&id=0123456789abcdef&k=" + validK));
        assertThrows(IllegalArgumentException.class, () ->
                ProtocolV11.ConnectionConfig.parseQrUri("dualpad://192.168.1.5:3460?slot=0"));
        assertThrows(IllegalArgumentException.class, () ->
                ProtocolV11.ConnectionConfig.parseQrUri("dualpad://192.168.1.5:99999?v=2&id=0123456789abcdef&k=" + validK));
        assertThrows(IllegalArgumentException.class, () ->
                ProtocolV11.ConnectionConfig.forManual("192.168.1.5", "3460", 0, "12ab"));
        assertThrows(IllegalArgumentException.class, () ->
                ProtocolV11.ConnectionConfig.forManual("", "3460", 0, "123456"));
        assertThrows(IllegalArgumentException.class, () ->
                ProtocolV11.ConnectionConfig.forManual("192.168.1.5", "0", 0, "123456"));
    }

    @Test
    public void eightWayDpadHandlesCardinalsDiagonalsAndDeadzone() {
        assertEquals(0, DpadLogic.computeMask(5, 5, 100)); // inside 22% deadzone
        assertEquals(DpadLogic.BTN_DPAD_RIGHT, DpadLogic.computeMask(80, 0, 100));
        assertEquals(DpadLogic.BTN_DPAD_LEFT, DpadLogic.computeMask(-80, 0, 100));
        assertEquals(DpadLogic.BTN_DPAD_UP, DpadLogic.computeMask(0, -80, 100));
        assertEquals(DpadLogic.BTN_DPAD_DOWN, DpadLogic.computeMask(0, 80, 100));
        assertEquals(DpadLogic.BTN_DPAD_UP | DpadLogic.BTN_DPAD_RIGHT, DpadLogic.computeMask(60, -60, 100));
        assertEquals(DpadLogic.BTN_DPAD_UP | DpadLogic.BTN_DPAD_LEFT, DpadLogic.computeMask(-60, -60, 100));
        assertEquals(DpadLogic.BTN_DPAD_DOWN | DpadLogic.BTN_DPAD_RIGHT, DpadLogic.computeMask(60, 60, 100));
        assertEquals(DpadLogic.BTN_DPAD_DOWN | DpadLogic.BTN_DPAD_LEFT, DpadLogic.computeMask(-60, 60, 100));
    }

    @Test
    public void multiTouchRefCountingAndToggleReset() {
        MultiTouchState st = new MultiTouchState();
        st.pointerDownHold(0, 0x1000);
        st.pointerDownHold(1, 0x1000);
        assertTrue(st.isHeld(0x1000));
        st.releasePointer(0);
        assertTrue("Second finger still holds button", st.isHeld(0x1000));
        st.releasePointer(1);
        assertFalse(st.isHeld(0x1000));

        assertTrue(st.toggle(0x0200));
        assertTrue(st.isActive(0x0200, true));
        assertFalse(st.toggle(0x0200));
        assertFalse(st.isActive(0x0200, true));

        st.toggle(0x0200);
        st.setPointerDpadMask(2, DpadLogic.BTN_DPAD_UP | DpadLogic.BTN_DPAD_RIGHT);
        st.resetAll();
        assertFalse(st.isToggledOn(0x0200));
        assertEquals(0, st.combinedDpadMask());
    }

    @Test
    public void motionSteerReversesAxisForReverseLandscapeAndCalibrates() {
        MotionSteerLogic m = new MotionSteerLogic();
        assertTrue(m.update(0f, 5.5f, MotionSteerLogic.ROTATION_90));
        float rightStd = m.getSteer();
        assertTrue(rightStd > 0f);

        m.reset();
        assertTrue(m.update(0f, 5.5f, MotionSteerLogic.ROTATION_270));
        float rightRev = m.getSteer();
        assertTrue(rightRev < 0f);
        assertEquals(-rightStd, rightRev, 0.001f);

        // Calibrating at current tilt centers output back to 0
        m.calibrateToCurrent();
        assertEquals(0f, m.getSteer(), 0.0001f);
        assertFalse(m.update(0f, 5.5f, MotionSteerLogic.ROTATION_270));
    }

    @Test
    public void txSchedulerPreservesDigitalTapsAndCoalescesAnalog() throws Exception {
        TxScheduler sch = new TxScheduler(8);
        byte[] priority = new byte[]{1, 2, 3};
        // Analog flood
        for (int i = 1; i <= 20; i++) {
            sch.enqueueState(new TxScheduler.OutFrame(0, 0, 0, (short) (i * 100), (short) 0, (short) 0, (short) 0, 0), false);
        }
        // Quick tap DOWN + UP
        sch.enqueueState(new TxScheduler.OutFrame(0x1000, 0, 0, (short) 0, (short) 0, (short) 0, (short) 0, 0), false);
        sch.enqueueState(new TxScheduler.OutFrame(0, 0, 0, (short) 0, (short) 0, (short) 0, (short) 0, 0), false);
        // Priority frame must come out FIRST
        sch.enqueuePriorityPacket(priority);

        assertSame(priority, sch.poll(10));
        TxScheduler.OutFrame f1 = (TxScheduler.OutFrame) sch.poll(10);
        TxScheduler.OutFrame f2 = (TxScheduler.OutFrame) sch.poll(10);
        assertEquals(0x1000, f1.buttons);
        assertEquals(0, f2.buttons);
        assertNull(sch.poll(10)); // analog flood superseded by newer digital frames
    }

    private static final class FakeClock implements TxScheduler.NanoClock {
        private long nowNs = 1_000_000_000L;

        @Override
        public long nanoTime() {
            return nowNs;
        }

        void advanceMs(long ms) {
            nowNs += ms * 1_000_000L;
        }
    }

    private static final class RecordingListener implements UdpGamepadClient.Listener {
        final java.util.List<UdpGamepadClient.ConnState> states = new java.util.ArrayList<>();
        int assignedSlot = -1;
        int lastLarge = -1;
        int lastSmall = -1;
        int lastRtt = -1;
        boolean lastStale = false;
        int deviceKeysIssued = 0;
        int forgottenCount = 0;

        @Override
        public void onStateChanged(UdpGamepadClient.ConnState state, String message) {
            states.add(state);
        }

        @Override
        public void onAssigned(int slot) {
            assignedSlot = slot;
        }

        @Override
        public void onStyleChanged(int style) {}

        @Override
        public void onRumble(int largeMotor, int smallMotor) {
            lastLarge = largeMotor;
            lastSmall = smallMotor;
        }

        @Override
        public void onPing(int rttMs, boolean inputStale) {
            lastRtt = rttMs;
            lastStale = inputStale;
        }

        @Override
        public void onDeviceKeyIssued(String host, int port, byte[] deviceKey) {
            deviceKeysIssued++;
        }

        @Override
        public void onDeviceForgotten() {
            forgottenCount++;
        }
    }

    private static byte[] makePairAck(
            int status, int slot, int style, int flags,
            long sessionId, byte[] serverNonce, byte[] clientNonce,
            byte[] authKey, byte[] sessionKey, byte[] deviceKey
    ) throws Exception {
        byte[] buf = new byte[ProtocolV11.PAIR_ACK_LEN];
        java.nio.ByteBuffer bb = java.nio.ByteBuffer.wrap(buf).order(java.nio.ByteOrder.LITTLE_ENDIAN);
        bb.put((byte) 'D').put((byte) 'P').put((byte) ProtocolV11.PROTOCOL_VERSION).put((byte) ProtocolV11.MSG_PAIR_ACK);
        bb.put((byte) status).put((byte) slot).put((byte) style).put((byte) flags);
        bb.putLong(sessionId);
        bb.put(serverNonce);
        byte[] wrappedSess = (status == ProtocolV11.STATUS_OK)
                ? ProtocolV11.unwrapSessionKey(authKey, clientNonce, serverNonce, sessionKey) : new byte[32];
        byte[] wrappedDev = (status == ProtocolV11.STATUS_OK && (flags & 1) != 0)
                ? ProtocolV11.unwrapDeviceKey(authKey, clientNonce, serverNonce, deviceKey) : new byte[32];
        bb.put(wrappedSess);
        bb.put(wrappedDev);
        bb.put(Arrays.copyOf(clientNonce, 8));
        javax.crypto.Mac mac = javax.crypto.Mac.getInstance("HmacSHA256");
        mac.init(new javax.crypto.spec.SecretKeySpec(authKey, "HmacSHA256"));
        mac.update(buf, 0, 104);
        byte[] tag = mac.doFinal();
        System.arraycopy(tag, 0, buf, 104, 16);
        return buf;
    }

    private static byte[] makeDisconnectNotice(long sessionId, int serverSeq, int reason, byte[] sessionKey) throws Exception {
        byte[] buf = new byte[ProtocolV11.DISCONNECT_NOTICE_LEN];
        java.nio.ByteBuffer bb = java.nio.ByteBuffer.wrap(buf).order(java.nio.ByteOrder.LITTLE_ENDIAN);
        bb.put((byte) 'D').put((byte) 'P').put((byte) ProtocolV11.PROTOCOL_VERSION).put((byte) ProtocolV11.MSG_DISCONNECT_NOTICE);
        bb.putLong(sessionId);
        bb.putInt(serverSeq);
        bb.put((byte) reason);
        javax.crypto.Mac mac = javax.crypto.Mac.getInstance("HmacSHA256");
        mac.init(new javax.crypto.spec.SecretKeySpec(sessionKey, "HmacSHA256"));
        mac.update(buf, 0, 20);
        System.arraycopy(mac.doFinal(), 0, buf, 20, 16);
        return buf;
    }

    private static byte[] makePong(long sessionId, int pingSeq, int slot, int flags, byte[] sessionKey) throws Exception {
        byte[] buf = new byte[ProtocolV11.PONG_LEN];
        java.nio.ByteBuffer bb = java.nio.ByteBuffer.wrap(buf).order(java.nio.ByteOrder.LITTLE_ENDIAN);
        bb.put((byte) 'D').put((byte) 'P').put((byte) ProtocolV11.PROTOCOL_VERSION).put((byte) ProtocolV11.MSG_PONG);
        bb.putLong(sessionId);
        bb.putInt(pingSeq);
        bb.put((byte) slot).put((byte) flags);
        javax.crypto.Mac mac = javax.crypto.Mac.getInstance("HmacSHA256");
        mac.init(new javax.crypto.spec.SecretKeySpec(sessionKey, "HmacSHA256"));
        mac.update(buf, 0, 20);
        System.arraycopy(mac.doFinal(), 0, buf, 20, 16);
        return buf;
    }

    private static byte[] drainPriorityOfType(UdpGamepadClient client, int msgType) throws Exception {
        for (int i = 0; i < 10; i++) {
            Object obj = client.pollScheduledForTest(0);
            if (obj == null) return null;
            if (obj instanceof byte[]) {
                byte[] b = (byte[]) obj;
                if (ProtocolV11.parseHeader(b, b.length) == msgType) return b;
            }
        }
        return null;
    }

    @Test
    public void pauseInvalidatesSessionAndResumeEstablishesFreshNeutralSession() throws Exception {
        FakeClock clock = new FakeClock();
        RecordingListener listener = new RecordingListener();
        byte[] inviteKey = new byte[32];
        byte[] devKey = new byte[32];
        byte[] sessKey1 = new byte[32];
        byte[] sessKey2 = new byte[32];
        Arrays.fill(inviteKey, (byte) 0x11);
        Arrays.fill(devKey, (byte) 0x22);
        Arrays.fill(sessKey1, (byte) 0x33);
        Arrays.fill(sessKey2, (byte) 0x44);

        ProtocolV11.ConnectionConfig cfg = new ProtocolV11.ConnectionConfig(
                ProtocolV11.PAIR_MODE_QR, "192.168.1.10", 3460, 1, 123L, inviteKey, null);
        UdpGamepadClient client = new UdpGamepadClient(cfg, ProtocolV11.STYLE_XBOX, new byte[16], "Pixel", null, listener, clock);
        client.startForTestNoThreads();
        assertEquals(UdpGamepadClient.ConnState.PAIRING, client.getConnState());

        byte[] cNonce1 = client.getActiveClientNonceForTest();
        byte[] ack1 = makePairAck(ProtocolV11.STATUS_OK, 1, ProtocolV11.STYLE_XBOX, 1,
                1001L, new byte[16], cNonce1, inviteKey, sessKey1, devKey);
        client.handleIncomingForTest(ack1, ack1.length);
        assertEquals(UdpGamepadClient.ConnState.CONNECTED, client.getConnState());
        assertTrue(client.isConnected());
        assertEquals(1, listener.deviceKeysIssued);

        // Drain initial pair + neutral packets, queue active gameplay input.
        while (client.pollScheduledForTest(0) != null) {}
        client.sendReport(0x1000, 0, 255, (short) 20000, (short) 0, (short) 0, (short) 0);

        client.pauseSession();
        assertEquals(UdpGamepadClient.ConnState.PAUSED, client.getConnState());
        assertFalse(client.isConnected());
        assertFalse(client.hasSessionKeyForTest());
        assertEquals(0L, client.getSessionIdForTest());
        assertEquals(0, listener.lastLarge);
        assertEquals(0, listener.lastSmall);
        assertNotNull(drainPriorityOfType(client, ProtocolV11.MSG_INPUT_REPORT));
        assertNotNull(drainPriorityOfType(client, ProtocolV11.MSG_DISCONNECT));

        while (client.pollScheduledForTest(0) != null) {}
        client.resumeSession();
        assertEquals(UdpGamepadClient.ConnState.RECONNECTING, client.getConnState());
        byte[] reconnPkt = drainPriorityOfType(client, ProtocolV11.MSG_PAIR_REQ);
        assertNotNull("resume must initiate reconnect PAIR_REQ", reconnPkt);
        assertEquals(ProtocolV11.PAIR_MODE_RECONNECT, reconnPkt[4] & 0xFF);

        byte[] cNonce2 = client.getActiveClientNonceForTest();
        byte[] ack2 = makePairAck(ProtocolV11.STATUS_OK, 2, ProtocolV11.STYLE_XBOX, 0,
                2002L, new byte[16], cNonce2, devKey, sessKey2, null);
        client.handleIncomingForTest(ack2, ack2.length);
        assertEquals(UdpGamepadClient.ConnState.CONNECTED, client.getConnState());
        assertEquals(2002L, client.getSessionIdForTest());
        assertEquals(0, client.currentSnapshotForTest().buttons);
        byte[] freshNeutral = drainPriorityOfType(client, ProtocolV11.MSG_INPUT_REPORT);
        assertNotNull("resume connect must send immediate neutral report", freshNeutral);
        assertEquals(ProtocolV11.REPORT_FLAG_NEUTRAL, freshNeutral[28] & 0xFF);
        client.stop();
    }

    @Test
    public void initialResumeDuringPairingDoesNotClobberQrAndReconnectUsesDeviceKey() throws Exception {
        FakeClock clock = new FakeClock();
        RecordingListener listener = new RecordingListener();
        byte[] inviteKey = new byte[32];
        Arrays.fill(inviteKey, (byte) 0x55);

        ProtocolV11.ConnectionConfig qrCfg = new ProtocolV11.ConnectionConfig(
                ProtocolV11.PAIR_MODE_QR, "192.168.1.10", 3460, 0, 7L, inviteKey, null);
        UdpGamepadClient qrClient = new UdpGamepadClient(qrCfg, ProtocolV11.STYLE_PS, new byte[16], "Pixel", null, listener, clock);
        qrClient.startForTestNoThreads();
        byte[] nonceBefore = qrClient.getActiveClientNonceForTest();
        // Android calls onResume() immediately after onCreate() starts pairing.
        qrClient.resumeSession();
        assertEquals(UdpGamepadClient.ConnState.PAIRING, qrClient.getConnState());
        assertArrayEquals(nonceBefore, qrClient.getActiveClientNonceForTest());
        qrClient.stop();

        // Reconnect mode config has secretKey == null and must use savedDeviceKey.
        byte[] devKey = new byte[32];
        Arrays.fill(devKey, (byte) 0x66);
        ProtocolV11.ConnectionConfig recCfg = ProtocolV11.ConnectionConfig.forReconnect("192.168.1.10", "3460", 0);
        UdpGamepadClient recClient = new UdpGamepadClient(recCfg, ProtocolV11.STYLE_PS, new byte[16], "Pixel", devKey, listener, clock);
        recClient.startForTestNoThreads();
        assertEquals(UdpGamepadClient.ConnState.RECONNECTING, recClient.getConnState());
        assertNotNull(drainPriorityOfType(recClient, ProtocolV11.MSG_PAIR_REQ));
        recClient.stop();
    }

    @Test
    public void manualDisconnectIsRespectedAcrossPauseResumeUntilManualReconnect() throws Exception {
        FakeClock clock = new FakeClock();
        RecordingListener listener = new RecordingListener();
        byte[] inviteKey = new byte[32];
        byte[] devKey = new byte[32];
        byte[] sessKey = new byte[32];
        Arrays.fill(inviteKey, (byte) 0x12);
        Arrays.fill(devKey, (byte) 0x23);
        Arrays.fill(sessKey, (byte) 0x34);

        ProtocolV11.ConnectionConfig cfg = new ProtocolV11.ConnectionConfig(
                ProtocolV11.PAIR_MODE_QR, "192.168.1.10", 3460, 1, 9L, inviteKey, null);
        UdpGamepadClient client = new UdpGamepadClient(cfg, ProtocolV11.STYLE_XBOX, new byte[16], "Pixel", null, listener, clock);
        client.startForTestNoThreads();
        byte[] ack = makePairAck(ProtocolV11.STATUS_OK, 1, ProtocolV11.STYLE_XBOX, 1,
                500L, new byte[16], client.getActiveClientNonceForTest(), inviteKey, sessKey, devKey);
        client.handleIncomingForTest(ack, ack.length);

        byte[] dn = makeDisconnectNotice(500L, 1, ProtocolV11.NOTICE_MANUAL_DISCONNECT, sessKey);
        client.handleIncomingForTest(dn, dn.length);
        assertEquals(UdpGamepadClient.ConnState.MANUALLY_DISCONNECTED, client.getConnState());
        while (client.pollScheduledForTest(0) != null) {}

        client.pauseSession();
        assertEquals(UdpGamepadClient.ConnState.MANUALLY_DISCONNECTED, client.getConnState());
        client.resumeSession();
        assertEquals(UdpGamepadClient.ConnState.MANUALLY_DISCONNECTED, client.getConnState());
        assertNull("must not auto-reconnect after manual PC disconnect", client.pollScheduledForTest(0));

        // Explicit user tap triggers manualReconnect.
        client.manualReconnect();
        assertEquals(UdpGamepadClient.ConnState.RECONNECTING, client.getConnState());
        assertNotNull(drainPriorityOfType(client, ProtocolV11.MSG_PAIR_REQ));
        client.stop();
    }

    @Test
    public void forgottenDeviceCannotReconnectViaNoticeOrUnauthorizedAck() throws Exception {
        FakeClock clock = new FakeClock();
        RecordingListener listener = new RecordingListener();
        byte[] devKey = new byte[32];
        byte[] sessKey = new byte[32];
        Arrays.fill(devKey, (byte) 0x77);
        Arrays.fill(sessKey, (byte) 0x88);

        ProtocolV11.ConnectionConfig cfg = ProtocolV11.ConnectionConfig.forReconnect("192.168.1.10", "3460", 0);
        UdpGamepadClient client = new UdpGamepadClient(cfg, ProtocolV11.STYLE_PS, new byte[16], "Pixel", devKey, listener, clock);
        client.startForTestNoThreads();
        byte[] ack = makePairAck(ProtocolV11.STATUS_OK, 1, ProtocolV11.STYLE_PS, 0,
                900L, new byte[16], client.getActiveClientNonceForTest(), devKey, sessKey, null);
        client.handleIncomingForTest(ack, ack.length);

        byte[] forgot = makeDisconnectNotice(900L, 1, ProtocolV11.NOTICE_DEVICE_FORGOTTEN, sessKey);
        client.handleIncomingForTest(forgot, forgot.length);
        assertEquals(UdpGamepadClient.ConnState.AUTH_FAILED, client.getConnState());
        assertNull(client.getDeviceKeyForTest());
        assertEquals(1, listener.forgottenCount);
        while (client.pollScheduledForTest(0) != null) {}

        client.pauseSession();
        client.resumeSession();
        client.manualReconnect();
        assertEquals(UdpGamepadClient.ConnState.AUTH_FAILED, client.getConnState());
        assertNull(client.pollScheduledForTest(0));
        client.stop();

        // Also verify unauthorized reconnect PAIR_ACK wipes deviceKey.
        RecordingListener listener2 = new RecordingListener();
        UdpGamepadClient client2 = new UdpGamepadClient(cfg, ProtocolV11.STYLE_PS, new byte[16], "Pixel", devKey, listener2, clock);
        client2.startForTestNoThreads();
        byte[] unauth = makePairAck(ProtocolV11.STATUS_ERR_UNAUTHORIZED, 0, ProtocolV11.STYLE_UNCHANGED, 0,
                0L, new byte[16], client2.getActiveClientNonceForTest(), devKey, sessKey, null);
        client2.handleIncomingForTest(unauth, unauth.length);
        assertEquals(UdpGamepadClient.ConnState.AUTH_FAILED, client2.getConnState());
        assertNull(client2.getDeviceKeyForTest());
        assertEquals(1, listener2.forgottenCount);
        client2.stop();
    }

    @Test
    public void rapidPauseResumeAndDelayedOldSessionMessagesCannotCorruptState() throws Exception {
        FakeClock clock = new FakeClock();
        RecordingListener listener = new RecordingListener();
        byte[] devKey = new byte[32];
        byte[] oldSessKey = new byte[32];
        byte[] newSessKey = new byte[32];
        Arrays.fill(devKey, (byte) 0x31);
        Arrays.fill(oldSessKey, (byte) 0x32);
        Arrays.fill(newSessKey, (byte) 0x33);

        ProtocolV11.ConnectionConfig cfg = ProtocolV11.ConnectionConfig.forReconnect("192.168.1.10", "3460", 0);
        UdpGamepadClient client = new UdpGamepadClient(cfg, ProtocolV11.STYLE_PS, new byte[16], "Pixel", devKey, listener, clock);
        client.startForTestNoThreads();
        byte[] oldNonce = client.getActiveClientNonceForTest();
        byte[] oldAck = makePairAck(ProtocolV11.STATUS_OK, 1, ProtocolV11.STYLE_PS, 0,
                111L, new byte[16], oldNonce, devKey, oldSessKey, null);
        client.handleIncomingForTest(oldAck, oldAck.length);

        long genBefore = client.getSessionGenerationForTest();
        client.pauseSession();
        client.pauseSession(); // idempotent rapid pause
        assertEquals(genBefore + 1L, client.getSessionGenerationForTest());

        client.resumeSession();
        byte[] newNonce = client.getActiveClientNonceForTest();
        client.resumeSession(); // idempotent rapid resume
        assertArrayEquals(newNonce, client.getActiveClientNonceForTest());

        // Delayed error PAIR_ACK from old attempt MUST be ignored (nonce mismatch).
        byte[] staleErrAck = makePairAck(ProtocolV11.STATUS_ERR_SLOT_OCCUPIED, 0, ProtocolV11.STYLE_UNCHANGED, 0,
                0L, new byte[16], oldNonce, devKey, oldSessKey, null);
        client.handleIncomingForTest(staleErrAck, staleErrAck.length);
        assertEquals(UdpGamepadClient.ConnState.RECONNECTING, client.getConnState());

        // Delayed old-session DISCONNECT_NOTICE MUST be ignored.
        byte[] staleDisc = makeDisconnectNotice(111L, 5, ProtocolV11.NOTICE_MANUAL_DISCONNECT, oldSessKey);
        client.handleIncomingForTest(staleDisc, staleDisc.length);
        assertEquals(UdpGamepadClient.ConnState.RECONNECTING, client.getConnState());

        // Accept valid new session ACK.
        byte[] newAck = makePairAck(ProtocolV11.STATUS_OK, 2, ProtocolV11.STYLE_PS, 0,
                222L, new byte[16], newNonce, devKey, newSessKey, null);
        client.handleIncomingForTest(newAck, newAck.length);
        assertEquals(UdpGamepadClient.ConnState.CONNECTED, client.getConnState());
        assertEquals(222L, client.getSessionIdForTest());

        // Delayed old-session PONG or DISCONNECT_NOTICE while CONNECTED on 222L MUST be ignored.
        client.handleIncomingForTest(staleDisc, staleDisc.length);
        assertEquals(UdpGamepadClient.ConnState.CONNECTED, client.getConnState());
        assertEquals(222L, client.getSessionIdForTest());
        client.stop();
    }

    @Test
    public void monotonicTimingGovernsTxPollRefreshPingBackoffAndFreshness() throws Exception {
        // 1. TxScheduler poll uses injected monotonic clock
        FakeClock clock = new FakeClock();
        TxScheduler sch = new TxScheduler(8, clock);
        assertNull(sch.poll(0));

        long t0 = System.nanoTime();
        TxScheduler realSch = new TxScheduler(8);
        assertNull(realSch.poll(25));
        assertTrue((System.nanoTime() - t0) >= 20_000_000L);

        // 2. Refresh snapshot (33 ms), Ping + RTT (1200 ms), Session Stale (8000 ms), Reconnect backoff (1s -> 2s -> 4s)
        RecordingListener listener = new RecordingListener();
        byte[] devKey = new byte[32];
        byte[] sessKey = new byte[32];
        Arrays.fill(devKey, (byte) 0x51);
        Arrays.fill(sessKey, (byte) 0x52);

        ProtocolV11.ConnectionConfig cfg = ProtocolV11.ConnectionConfig.forReconnect("192.168.1.10", "3460", 0);
        UdpGamepadClient client = new UdpGamepadClient(cfg, ProtocolV11.STYLE_PS, new byte[16], "Pixel", devKey, listener, clock);
        client.startForTestNoThreads();
        byte[] ack = makePairAck(ProtocolV11.STATUS_OK, 1, ProtocolV11.STYLE_PS, 0,
                777L, new byte[16], client.getActiveClientNonceForTest(), devKey, sessKey, null);
        client.handleIncomingForTest(ack, ack.length);
        while (client.pollScheduledForTest(0) != null) {}

        // Refresh not due before 33 ms, due at 33 ms.
        clock.advanceMs(20);
        assertNull(client.maybeBuildPeriodicSnapshotForTest());
        clock.advanceMs(13);
        assertNotNull(client.maybeBuildPeriodicSnapshotForTest());

        // Ping sent on first maintenance tick.
        client.tickMaintenanceForTest();
        byte[] ping1 = drainPriorityOfType(client, ProtocolV11.MSG_PING);
        assertNotNull(ping1);
        int pingSeq1 = java.nio.ByteBuffer.wrap(ping1).order(java.nio.ByteOrder.LITTLE_ENDIAN).getInt(12);
        clock.advanceMs(15);
        byte[] pong1 = makePong(777L, pingSeq1, 1, 0, sessKey);
        client.handleIncomingForTest(pong1, pong1.length);
        assertEquals(15, listener.lastRtt);

        // Next ping NOT sent until 1200 ms after previous ping.
        clock.advanceMs(1000);
        client.tickMaintenanceForTest();
        assertNull(drainPriorityOfType(client, ProtocolV11.MSG_PING));
        clock.advanceMs(200);
        client.tickMaintenanceForTest();
        assertNotNull(drainPriorityOfType(client, ProtocolV11.MSG_PING));

        // 8000 ms without server rx triggers RECONNECTING.
        clock.advanceMs(8001);
        client.tickMaintenanceForTest();
        assertEquals(UdpGamepadClient.ConnState.RECONNECTING, client.getConnState());
        assertFalse(client.hasSessionKeyForTest());

        // Backoff progression: 1000 ms -> 2000 ms -> 4000 ms.
        clock.advanceMs(999);
        client.tickMaintenanceForTest();
        assertNull(drainPriorityOfType(client, ProtocolV11.MSG_PAIR_REQ));
        clock.advanceMs(1);
        client.tickMaintenanceForTest();
        assertNotNull(drainPriorityOfType(client, ProtocolV11.MSG_PAIR_REQ));
        while (client.pollScheduledForTest(0) != null) {}

        clock.advanceMs(1999);
        client.tickMaintenanceForTest();
        assertNull(drainPriorityOfType(client, ProtocolV11.MSG_PAIR_REQ));
        clock.advanceMs(1);
        client.tickMaintenanceForTest();
        assertNotNull(drainPriorityOfType(client, ProtocolV11.MSG_PAIR_REQ));
        while (client.pollScheduledForTest(0) != null) {}

        clock.advanceMs(3999);
        client.tickMaintenanceForTest();
        assertNull(drainPriorityOfType(client, ProtocolV11.MSG_PAIR_REQ));
        clock.advanceMs(1);
        client.tickMaintenanceForTest();
        assertNotNull(drainPriorityOfType(client, ProtocolV11.MSG_PAIR_REQ));
        client.stop();
    }

    @Test
    public void lostDisconnectNoticeAutoReconnectRejectedWithSignedManualDisconnectUntilUserReconnect() throws Exception {
        FakeClock clock = new FakeClock();
        RecordingListener listener = new RecordingListener();
        byte[] inviteKey = new byte[32];
        byte[] devKey = new byte[32];
        byte[] sessKey1 = new byte[32];
        byte[] sessKey2 = new byte[32];
        Arrays.fill(inviteKey, (byte) 0x21);
        Arrays.fill(devKey, (byte) 0x22);
        Arrays.fill(sessKey1, (byte) 0x23);
        Arrays.fill(sessKey2, (byte) 0x24);

        ProtocolV11.ConnectionConfig qrCfg = new ProtocolV11.ConnectionConfig(
                ProtocolV11.PAIR_MODE_QR, "192.168.1.10", 3460, 1, 55L, inviteKey, null);
        UdpGamepadClient client = new UdpGamepadClient(qrCfg, ProtocolV11.STYLE_XBOX, new byte[16], "Pixel", null, listener, clock);
        client.startForTestNoThreads();
        byte[] ack1 = makePairAck(ProtocolV11.STATUS_OK, 1, ProtocolV11.STYLE_XBOX, 1,
                3001L, new byte[16], client.getActiveClientNonceForTest(), inviteKey, sessKey1, devKey);
        client.handleIncomingForTest(ack1, ack1.length);
        assertEquals(UdpGamepadClient.ConnState.CONNECTED, client.getConnState());
        while (client.pollScheduledForTest(0) != null) {}

        // Both DISCONNECT_NOTICE packets are lost; client hits SESSION_STALE_NS and starts automatic reconnect (flags = 0).
        clock.advanceMs(8001);
        client.tickMaintenanceForTest();
        assertEquals(UdpGamepadClient.ConnState.RECONNECTING, client.getConnState());
        clock.advanceMs(1000);
        client.tickMaintenanceForTest();
        byte[] autoReq = drainPriorityOfType(client, ProtocolV11.MSG_PAIR_REQ);
        assertNotNull(autoReq);
        assertEquals(ProtocolV11.PAIR_MODE_RECONNECT, autoReq[4] & 0xFF);
        assertEquals(0, autoReq[7] & ProtocolV11.PAIR_FLAG_USER_INITIATED);
        while (client.pollScheduledForTest(0) != null) {}

        // Unsigned/forged STATUS_ERR_MANUAL_DISCONNECT MUST be ignored.
        byte[] forged = makePairAck(ProtocolV11.STATUS_ERR_MANUAL_DISCONNECT, 0, ProtocolV11.STYLE_UNCHANGED, 0,
                0L, new byte[16], client.getActiveClientNonceForTest(), devKey, sessKey1, null);
        forged[ProtocolV11.PAIR_ACK_LEN - 1] ^= (byte) 0xFF;
        client.handleIncomingForTest(forged, forged.length);
        assertEquals(UdpGamepadClient.ConnState.RECONNECTING, client.getConnState());

        // HMAC-signed STATUS_ERR_MANUAL_DISCONNECT transitions to MANUALLY_DISCONNECTED while keeping deviceKey.
        byte[] signedReject = makePairAck(ProtocolV11.STATUS_ERR_MANUAL_DISCONNECT, 0, ProtocolV11.STYLE_UNCHANGED, 0,
                0L, new byte[16], client.getActiveClientNonceForTest(), devKey, sessKey1, null);
        client.handleIncomingForTest(signedReject, signedReject.length);
        assertEquals(UdpGamepadClient.ConnState.MANUALLY_DISCONNECTED, client.getConnState());
        assertNotNull(client.getDeviceKeyForTest());
        assertEquals(0, listener.forgottenCount);

        // Advancing clock 20 seconds emits ZERO automatic retries.
        for (int i = 0; i < 10; i++) {
            clock.advanceMs(2000);
            client.tickMaintenanceForTest();
            assertNull(client.pollScheduledForTest(0));
        }

        // Explicit manualReconnect() sets PAIR_FLAG_USER_INITIATED and establishes fresh session.
        client.manualReconnect();
        byte[] userReq = drainPriorityOfType(client, ProtocolV11.MSG_PAIR_REQ);
        assertNotNull(userReq);
        assertEquals(ProtocolV11.PAIR_FLAG_USER_INITIATED, userReq[7] & ProtocolV11.PAIR_FLAG_USER_INITIATED);
        byte[] ack2 = makePairAck(ProtocolV11.STATUS_OK, 1, ProtocolV11.STYLE_XBOX, 0,
                3002L, new byte[16], client.getActiveClientNonceForTest(), devKey, sessKey2, null);
        client.handleIncomingForTest(ack2, ack2.length);
        assertEquals(UdpGamepadClient.ConnState.CONNECTED, client.getConnState());
        assertEquals(3002L, client.getSessionIdForTest());
        client.stop();

        // MainActivity "RECONNECT" launch (PAIR_MODE_RECONNECT) also sets PAIR_FLAG_USER_INITIATED.
        ProtocolV11.ConnectionConfig recCfg = ProtocolV11.ConnectionConfig.forReconnect("192.168.1.10", "3460", 0);
        UdpGamepadClient recClient = new UdpGamepadClient(recCfg, ProtocolV11.STYLE_PS, new byte[16], "Pixel", devKey, listener, clock);
        recClient.startForTestNoThreads();
        byte[] launchReq = drainPriorityOfType(recClient, ProtocolV11.MSG_PAIR_REQ);
        assertNotNull(launchReq);
        assertEquals(ProtocolV11.PAIR_FLAG_USER_INITIATED, launchReq[7] & ProtocolV11.PAIR_FLAG_USER_INITIATED);
        recClient.stop();
    }

    @Test
    public void rumbleLogicSustains15SecondsWithoutWaveformRestartsHandlesChangeStopAndTimeout() {
        FakeClock clock = new FakeClock();
        RumbleLogic rumble = new RumbleLogic(clock);

        // Initial vibration starts waveform once.
        assertEquals(RumbleLogic.Action.START_OR_UPDATE, rumble.onMotors(200, 100));
        assertTrue(rumble.isActive());
        assertEquals(200, rumble.getCurrentAmplitude());
        assertEquals(1, rumble.getWaveformStartCount());

        // 15 seconds of constant refreshes every 1500 ms extend safety deadline with ZERO waveform restarts.
        for (int i = 0; i < 10; i++) {
            clock.advanceMs(1500);
            assertEquals(RumbleLogic.Action.NOOP, rumble.checkTimeout());
            assertEquals(RumbleLogic.Action.REFRESH_TIMEOUT_ONLY, rumble.onMotors(200, 100));
            assertTrue(rumble.isActive());
        }
        assertEquals(1, rumble.getWaveformStartCount());
        assertEquals(10, rumble.getRefreshCount());

        // One lost refresh (3000 ms gap < 4000 ms safety cutoff) keeps vibrating.
        clock.advanceMs(2999);
        assertEquals(RumbleLogic.Action.NOOP, rumble.checkTimeout());
        clock.advanceMs(1);
        assertEquals(RumbleLogic.Action.REFRESH_TIMEOUT_ONLY, rumble.onMotors(200, 100));
        assertEquals(1, rumble.getWaveformStartCount());

        // Changing motor intensity restarts waveform with updated amplitude.
        clock.advanceMs(500);
        assertEquals(RumbleLogic.Action.START_OR_UPDATE, rumble.onMotors(100, 250));
        assertEquals(250, rumble.getCurrentAmplitude());
        assertEquals(2, rumble.getWaveformStartCount());

        // Explicit stop cancels immediately; duplicate stop is NOOP.
        assertEquals(RumbleLogic.Action.STOP, rumble.onMotors(0, 0));
        assertFalse(rumble.isActive());
        assertEquals(RumbleLogic.Action.NOOP, rumble.onMotors(0, 0));

        // Sustained loss exceeding 4000 ms trips safety cutoff.
        assertEquals(RumbleLogic.Action.START_OR_UPDATE, rumble.onMotors(150, 0));
        clock.advanceMs(3999);
        assertEquals(RumbleLogic.Action.NOOP, rumble.checkTimeout());
        clock.advanceMs(1);
        assertEquals(RumbleLogic.Action.STOP, rumble.checkTimeout());
        assertFalse(rumble.isActive());
    }

    @Test
    public void analogTriggerComputesPressureDigitalModeAndMultiPointer() {
        AnalogTriggerLogic trig = new AnalogTriggerLogic();
        assertEquals(AnalogTriggerLogic.MODE_ANALOG, trig.getMode());
        assertEquals(0, trig.computePressure(0.01f)); // release snap
        assertEquals(255, trig.computePressure(0.99f)); // full snap
        int mid = trig.computePressure(0.5f);
        assertTrue("Expected mid pressure ~128, got " + mid, mid >= 125 && mid <= 130);

        assertTrue(trig.pressLeft(1, 0.4f));
        assertTrue(trig.pressRight(2, 0.8f));
        assertTrue(trig.isPointerTracking(1));
        assertTrue(trig.isPointerTracking(2));
        assertFalse(trig.isPointerTracking(3));
        assertTrue(trig.getLeftValue() > 0 && trig.getLeftValue() < 255);
        assertTrue(trig.getRightValue() > trig.getLeftValue());

        // Move left pointer only; right stays untouched
        int rBefore = trig.getRightValue();
        assertTrue(trig.movePointer(1, 0.9f, 0.0f));
        assertTrue(trig.getLeftValue() > 200);
        assertEquals(rBefore, trig.getRightValue());

        assertTrue(trig.releasePointer(1));
        assertEquals(0, trig.getLeftValue());
        assertEquals(rBefore, trig.getRightValue());
        assertTrue(trig.reset());
        assertEquals(0, trig.getRightValue());

        trig.setMode(AnalogTriggerLogic.MODE_DIGITAL);
        assertEquals(255, trig.computePressure(0.05f));
    }

    @Test
    public void buttonModeLogicSupportsHoldToggleTurboRatesAndReset() {
        FakeClock clock = new FakeClock();
        ButtonModeLogic b = new ButtonModeLogic(4, clock::nanoTime);

        // HOLD mode
        b.setMode(0, ButtonModeLogic.MODE_HOLD);
        b.onPhysicalDown(0);
        assertTrue(b.isOutputActive(0));
        b.onPhysicalUp(0);
        assertFalse(b.isOutputActive(0));

        // TOGGLE mode
        b.setMode(1, ButtonModeLogic.MODE_TOGGLE);
        b.onPhysicalDown(1);
        b.onPhysicalUp(1);
        assertTrue(b.isOutputActive(1));
        b.onPhysicalDown(1);
        b.onPhysicalUp(1);
        assertFalse(b.isOutputActive(1));

        // TURBO mode at 10 Hz -> 50 ms half-period
        b.setTurboHz(10);
        assertEquals(10, b.getTurboHz());
        assertEquals(12, ButtonModeLogic.normalizeTurboHz(13));
        b.setMode(2, ButtonModeLogic.MODE_TURBO);
        b.onPhysicalDown(2);
        assertTrue(b.hasActiveTurbo());
        assertTrue(b.isOutputActive(2));
        clock.advanceMs(50);
        assertTrue(b.tick());
        assertFalse(b.isOutputActive(2));
        clock.advanceMs(50);
        assertTrue(b.tick());
        assertTrue(b.isOutputActive(2));

        // clearAll stops turbo and clears toggles cleanly
        b.onPhysicalDown(1);
        b.clearAll();
        assertFalse(b.hasActiveTurbo());
        assertFalse(b.isOutputActive(1));
        assertFalse(b.isOutputActive(2));
    }

    @Test
    public void floatingStickAnchorsClampsAndResetsHome() {
        FloatingStickLogic fs = new FloatingStickLogic();
        assertFalse(fs.isFloatingEnabled());
        fs.configure(100f, 300f, 60f, 20f, 400f, 100f, 500f);
        assertTrue(fs.isWithinActivationRegion(200f, 350f));
        assertFalse(fs.isWithinActivationRegion(500f, 350f));

        fs.setFloatingEnabled(true);
        // Near left boundary -> clamped inward by radius * 0.5
        fs.onDown(22f, 350f);
        assertTrue(fs.isActive());
        assertEquals(50f, fs.getAnchorX(), 0.01f);
        assertEquals(350f, fs.getAnchorY(), 0.01f);
        fs.onMove(110f, 350f);
        assertEquals(1.0f, fs.getNormX(), 0.01f);
        assertEquals(0.0f, fs.getNormY(), 0.01f);

        fs.reset();
        assertFalse(fs.isActive());
        assertEquals(100f, fs.getAnchorX(), 0.01f);
        assertEquals(300f, fs.getAnchorY(), 0.01f);
        assertEquals(0f, fs.getNormX(), 0.001f);
    }

    @Test
    public void volumeKeyLogicOffByDefaultConsumesRepeatsAndMergesCleanly() {
        VolumeKeyLogic v = new VolumeKeyLogic();
        assertFalse(v.isEnabled());
        assertFalse(v.onKeyDown(VolumeKeyLogic.KEYCODE_VOLUME_UP, 0));
        assertEquals(0, v.getButtonMask());

        v.setEnabled(true);
        assertTrue(v.onKeyDown(VolumeKeyLogic.KEYCODE_VOLUME_UP, 0));
        assertTrue(v.onKeyDown(VolumeKeyLogic.KEYCODE_VOLUME_UP, 3)); // repeat consumed
        assertEquals(VolumeKeyLogic.BTN_R1_MASK, v.getButtonMask());
        assertTrue(v.onKeyDown(VolumeKeyLogic.KEYCODE_VOLUME_DOWN, 0));
        assertEquals(VolumeKeyLogic.BTN_L1_MASK | VolumeKeyLogic.BTN_R1_MASK, v.getButtonMask());
        assertTrue(v.onKeyUp(VolumeKeyLogic.KEYCODE_VOLUME_UP));
        assertEquals(VolumeKeyLogic.BTN_L1_MASK, v.getButtonMask());
        // Disabling clears held keys immediately
        v.setEnabled(false);
        assertEquals(0, v.getButtonMask());
    }

    @Test
    public void backGuardLogicRequiresDoubleBackWithinWindow() {
        FakeClock clock = new FakeClock();
        BackGuardLogic bg = new BackGuardLogic(2_000_000_000L);
        assertFalse(bg.onBackPressed(clock.nanoTime()));
        assertTrue(bg.isArmed());
        clock.advanceMs(2500);
        // Outside 2s window -> must re-arm rather than exit
        assertFalse(bg.onBackPressed(clock.nanoTime()));
        clock.advanceMs(1200);
        // Inside 2s window -> confirm exit
        assertTrue(bg.onBackPressed(clock.nanoTime()));
        assertFalse(bg.isArmed());
    }

    @Test
    public void motionSteerDeadzoneAndTouchOverrideWork() {
        MotionSteerLogic m = new MotionSteerLogic();
        m.setDeadzone(0.20f);
        assertEquals(0.20f, m.getDeadzone(), 0.0001f);
        assertFalse(m.update(0f, 0.9f, MotionSteerLogic.ROTATION_90)); // below 20% deadzone
        assertEquals(0f, m.getSteer(), 0.0001f);

        assertTrue(m.update(0f, 5.5f, MotionSteerLogic.ROTATION_90));
        assertTrue(m.getSteer() > 0f);
        // Touch steering overrides tilt while left stick is active
        assertEquals(-0.75f, m.resolveSteerWithTouchOverride(true, -0.75f), 0.0001f);
        assertEquals(m.getSteer(), m.resolveSteerWithTouchOverride(false, -0.75f), 0.0001f);
    }

    @Test
    public void protocolV11SupportsFourPlayerSlotsAndRejectsFifth() {
        assertEquals(4, ProtocolV11.MAX_PLAYERS);
        String validK = Base64.getUrlEncoder().withoutPadding().encodeToString(new byte[32]);
        for (int slot = 0; slot <= 4; slot++) {
            ProtocolV11.ConnectionConfig qr = ProtocolV11.ConnectionConfig.parseQrUri(
                    "dualpad://192.168.1.5:3460?v=2&id=0123456789abcdef&k=" + validK + "&slot=" + slot);
            assertEquals(slot, qr.prefSlot);
            ProtocolV11.ConnectionConfig man = ProtocolV11.ConnectionConfig.forManual(
                    "192.168.1.5", "3460", slot, "123456");
            assertEquals(slot, man.prefSlot);
            ProtocolV11.ConnectionConfig rec = ProtocolV11.ConnectionConfig.forReconnect(
                    "192.168.1.5", "3460", slot);
            assertEquals(slot, rec.prefSlot);
            byte[] req = ProtocolV11.encodePairReq(
                    ProtocolV11.PAIR_MODE_QR, slot, ProtocolV11.STYLE_PS,
                    1L, new byte[16], new byte[16], "P" + slot, new byte[32]);
            assertEquals(slot, req[5] & 0xFF);
        }
        assertThrows(IllegalArgumentException.class, () ->
                ProtocolV11.ConnectionConfig.parseQrUri(
                        "dualpad://192.168.1.5:3460?v=2&id=0123456789abcdef&k=" + validK + "&slot=5"));
        assertThrows(IllegalArgumentException.class, () ->
                ProtocolV11.ConnectionConfig.forManual("192.168.1.5", "3460", 5, "123456"));
    }

    @Test
    public void volumeKeyPressReleaseAndRepeatIgnoreWorkCleanly() {
        VolumeKeyLogic v = new VolumeKeyLogic();
        v.setEnabled(true);
        assertTrue(v.onKeyDown(VolumeKeyLogic.KEYCODE_VOLUME_UP, 0));
        assertEquals(VolumeKeyLogic.BTN_R1_MASK, v.getButtonMask());
        // Repeated keydown while held must stay consumed without toggling state.
        assertTrue(v.onKeyDown(VolumeKeyLogic.KEYCODE_VOLUME_UP, 5));
        assertEquals(VolumeKeyLogic.BTN_R1_MASK, v.getButtonMask());
        assertTrue(v.onKeyUp(VolumeKeyLogic.KEYCODE_VOLUME_UP));
        assertEquals(0, v.getButtonMask());

        assertTrue(v.onKeyDown(VolumeKeyLogic.KEYCODE_VOLUME_DOWN, 0));
        assertEquals(VolumeKeyLogic.BTN_L1_MASK, v.getButtonMask());
        assertTrue(v.onKeyDown(VolumeKeyLogic.KEYCODE_VOLUME_DOWN, 2));
        assertEquals(VolumeKeyLogic.BTN_L1_MASK, v.getButtonMask());
        assertTrue(v.onKeyUp(VolumeKeyLogic.KEYCODE_VOLUME_DOWN));
        assertEquals(0, v.getButtonMask());
    }

    @Test
    public void analogTriggerPartialFullAndReleaseValuesMatchCurve() {
        AnalogTriggerLogic trig = new AnalogTriggerLogic();
        assertEquals(AnalogTriggerLogic.MODE_ANALOG, trig.getMode());
        assertTrue(trig.pressLeft(10, 0.30f));
        int partialL = trig.getLeftValue();
        assertTrue("Expected partial L2 in (20,230), got " + partialL, partialL > 20 && partialL < 230);
        assertTrue(trig.movePointer(10, 1.0f, 0.0f));
        assertEquals(255, trig.getLeftValue());
        assertTrue(trig.releasePointer(10));
        assertEquals(0, trig.getLeftValue());

        assertTrue(trig.pressRight(11, 0.45f));
        int partialR = trig.getRightValue();
        assertTrue("Expected partial R2 in (40,220), got " + partialR, partialR > 40 && partialR < 220);
        assertTrue(trig.movePointer(11, 0.0f, 0.99f));
        assertEquals(255, trig.getRightValue());
        assertTrue(trig.releasePointer(11));
        assertEquals(0, trig.getRightValue());
    }

    @Test
    public void floatingStickActivatesDragsAndRecentersCleanly() {
        FloatingStickLogic fs = new FloatingStickLogic();
        fs.configure(120f, 320f, 80f, 20f, 450f, 120f, 600f);
        fs.setFloatingEnabled(true);
        assertTrue(fs.isWithinActivationRegion(300f, 350f));
        fs.onDown(300f, 350f);
        assertTrue(fs.isActive());
        assertEquals(300f, fs.getAnchorX(), 0.01f);
        assertEquals(350f, fs.getAnchorY(), 0.01f);

        fs.onMove(380f, 310f);
        assertTrue(fs.getNormX() > 0.7f);
        assertTrue(fs.getNormY() > 0.3f); // screen up -> positive stick Y

        fs.reset();
        assertFalse(fs.isActive());
        assertEquals(0f, fs.getNormX(), 0.001f);
        assertEquals(0f, fs.getNormY(), 0.001f);
        assertEquals(120f, fs.getAnchorX(), 0.01f);
        assertEquals(320f, fs.getAnchorY(), 0.01f);
    }

    @Test
    public void turboGeneratesMultipleTransitionsAndStopsOnRelease() {
        FakeClock clock = new FakeClock();
        ButtonModeLogic b = new ButtonModeLogic(4, clock::nanoTime);
        b.setTurboHz(10); // 50 ms half-period
        b.setMode(0, ButtonModeLogic.MODE_TURBO);

        b.onPhysicalDown(0);
        int transitions = 1; // initial ON
        boolean prev = b.isOutputActive(0);
        assertTrue(prev);
        for (int i = 0; i < 6; i++) {
            clock.advanceMs(50);
            b.tick();
            boolean cur = b.isOutputActive(0);
            if (cur != prev) {
                transitions++;
                prev = cur;
            }
        }
        assertTrue("Expected >= 4 turbo transitions, got " + transitions, transitions >= 4);

        b.onPhysicalUp(0);
        assertFalse(b.isOutputActive(0));
        assertFalse(b.hasActiveTurbo());
        // Advancing clock after release must NEVER turn output back ON.
        for (int i = 0; i < 6; i++) {
            clock.advanceMs(50);
            assertFalse(b.tick());
            assertFalse(b.isOutputActive(0));
        }
    }

    @Test
    public void toggleAndLayoutSwitchResetNeutralizeAllActiveControls() {
        FakeClock clock = new FakeClock();
        ButtonModeLogic modes = new ButtonModeLogic(4, clock::nanoTime);
        MultiTouchState touch = new MultiTouchState();
        AnalogTriggerLogic trig = new AnalogTriggerLogic();
        FloatingStickLogic fs = new FloatingStickLogic();
        VolumeKeyLogic vol = new VolumeKeyLogic();

        modes.setMode(1, ButtonModeLogic.MODE_TOGGLE);
        modes.onPhysicalDown(1);
        modes.onPhysicalUp(1);
        assertTrue(modes.isOutputActive(1));

        touch.pointerDownHold(0, 0x1000);
        touch.toggle(0x2000);
        touch.setPointerDpadMask(2, DpadLogic.BTN_DPAD_UP);
        trig.pressLeft(3, 0.8f);
        fs.configure(100f, 300f, 60f, 20f, 400f, 100f, 500f);
        fs.setFloatingEnabled(true);
        fs.onDown(200f, 300f);
        fs.onMove(250f, 300f);
        vol.setEnabled(true);
        vol.onKeyDown(VolumeKeyLogic.KEYCODE_VOLUME_UP, 0);

        // Simulate rebuildLayout / layout switch neutralization
        modes.clearAll();
        touch.resetAll();
        trig.reset();
        fs.reset();
        vol.clear();

        assertFalse(modes.isOutputActive(1));
        assertFalse(touch.isHeld(0x1000));
        assertFalse(touch.isToggledOn(0x2000));
        assertEquals(0, touch.combinedDpadMask());
        assertEquals(0, trig.getLeftValue());
        assertEquals(0, trig.getRightValue());
        assertFalse(fs.isActive());
        assertEquals(0f, fs.getNormX(), 0.001f);
        assertEquals(0, vol.getButtonMask());
    }
}
