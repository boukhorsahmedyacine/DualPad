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
}
