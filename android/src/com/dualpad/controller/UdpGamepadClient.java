package com.dualpad.controller;

import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.SocketTimeoutException;
import java.security.SecureRandom;
import java.util.Arrays;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * Authenticated DualPad v1.1 UDP client with bounded TX scheduling, monotonic RTT measurement,
 * bidirectional style/rumble/slot sync, safe pause/resume, and clean shutdown.
 */
public class UdpGamepadClient {

    public enum ConnState {
        DISCONNECTED,
        PAIRING,
        PENDING_APPROVAL,
        CONNECTED,
        RECONNECTING,
        MANUALLY_DISCONNECTED,
        AUTH_FAILED,
        SLOT_OCCUPIED,
        ERROR
    }

    public interface Listener {
        void onStateChanged(ConnState state, String message);
        void onAssigned(int slot);
        void onStyleChanged(int style);
        void onRumble(int largeMotor, int smallMotor);
        void onPing(int rttMs, boolean inputStale);
        void onDeviceKeyIssued(String host, int port, byte[] deviceKey);
        void onDeviceForgotten();
    }

    private static final long PERIODIC_REFRESH_MS = 33L; // ~30 Hz full-state recovery snapshot
    private static final long PING_INTERVAL_MS = 1200L;
    private static final long PAIR_TIMEOUT_MS = 10_000L;
    private static final long MANUAL_APPROVAL_TIMEOUT_MS = 65_000L;
    private static final long SESSION_STALE_MS = 8_000L;

    private final ProtocolV11.ConnectionConfig initialConfig;
    private final int initialStyle;
    private final byte[] deviceId;
    private final String deviceName;
    private volatile byte[] deviceKey;
    private final Listener listener;
    private final SecureRandom rng = new SecureRandom();

    private final TxScheduler scheduler = new TxScheduler(24);
    private final AtomicBoolean running = new AtomicBoolean(false);
    private final AtomicBoolean paused = new AtomicBoolean(false);
    private final AtomicBoolean manuallyDisconnected = new AtomicBoolean(false);
    private final AtomicInteger inputSeq = new AtomicInteger(0);
    private final AtomicInteger ctrlSeq = new AtomicInteger(0);
    private final AtomicInteger pingSeq = new AtomicInteger(0);
    private final Map<Integer, Long> inFlightPingsNs = new HashMap<>();

    private volatile ConnState connState = ConnState.DISCONNECTED;
    private volatile DatagramSocket socket;
    private volatile InetAddress targetAddr;
    private volatile long sessionId = 0L;
    private volatile byte[] sessionKey = null;
    private volatile byte[] activePairAuthKey = null;
    private volatile byte[] activeClientNonce = null;
    private volatile int activePairMode = ProtocolV11.PAIR_MODE_QR;
    private volatile int assignedSlot = 0;
    private volatile long lastServerRxNs = 0L;
    private volatile long lastPingSentNs = 0L;
    private volatile int lastServerSeq = 0;
    private volatile long pairStartedNs = 0L;
    private volatile long lastReconnectAttemptMs = 0L;
    private volatile int reconnectBackoffMs = 1000;

    private Thread txThread;
    private Thread rxThread;
    private Thread pingThread;

    public UdpGamepadClient(
            ProtocolV11.ConnectionConfig config,
            int initialStyle,
            byte[] deviceId,
            String deviceName,
            byte[] savedDeviceKey,
            Listener listener
    ) {
        this.initialConfig = config;
        this.initialStyle = initialStyle;
        this.deviceId = Arrays.copyOf(deviceId, 16);
        this.deviceName = deviceName == null ? "Android" : deviceName;
        this.deviceKey = savedDeviceKey != null && savedDeviceKey.length == 32
                ? Arrays.copyOf(savedDeviceKey, 32) : null;
        this.listener = listener;
    }

    public ConnState getConnState() {
        return connState;
    }

    public boolean isConnected() {
        return connState == ConnState.CONNECTED;
    }

    private void setState(ConnState state, String msg) {
        this.connState = state;
        if (listener != null) {
            listener.onStateChanged(state, msg);
        }
    }

    public synchronized void start() {
        if (!running.compareAndSet(false, true)) return;
        paused.set(false);
        manuallyDisconnected.set(false);
        setState(ConnState.PAIRING, "Connecting to " + initialConfig.host + "...");

        txThread = new Thread(this::runTxLoop, "dualpad-udp-tx");
        txThread.setPriority(Thread.MAX_PRIORITY);
        txThread.start();

        pingThread = new Thread(this::runPingLoop, "dualpad-udp-ping");
        pingThread.start();
    }

    private void runTxLoop() {
        byte[] reusableReportBuf = new byte[ProtocolV11.INPUT_REPORT_LEN];
        long lastRefreshMs = 0L;

        try {
            InetAddress resolved = InetAddress.getByName(initialConfig.host);
            if (!running.get()) return;
            targetAddr = resolved;
            DatagramSocket s = new DatagramSocket();
            s.setSoTimeout(400);
            socket = s;

            startRxThread(s);
            initiatePairing(initialConfig.pairMode, initialConfig.secretKey);

            while (running.get()) {
                Object item;
                try {
                    item = scheduler.poll(PERIODIC_REFRESH_MS);
                } catch (InterruptedException ie) {
                    if (!running.get()) break;
                    continue;
                }
                if (!running.get() || s.isClosed()) break;

                if (item instanceof byte[]) {
                    sendRaw(s, resolved, (byte[]) item);
                } else if (item instanceof TxScheduler.OutFrame) {
                    if (!paused.get() && connState == ConnState.CONNECTED && sessionKey != null) {
                        TxScheduler.OutFrame f = (TxScheduler.OutFrame) item;
                        int seq = inputSeq.incrementAndGet();
                        if (seq <= 0 || seq > 0x7FFF_F000) {
                            triggerReconnect("Renewing session...");
                            continue;
                        }
                        ProtocolV11.encodeInputReportInto(
                                reusableReportBuf, sessionId, seq,
                                f.buttons, f.lt, f.rt, f.lx, f.ly, f.rx, f.ry,
                                f.reportFlags, sessionKey
                        );
                        sendRaw(s, resolved, reusableReportBuf);
                        lastRefreshMs = System.currentTimeMillis();
                    }
                } else if (!paused.get() && connState == ConnState.CONNECTED && sessionKey != null) {
                    long nowMs = System.currentTimeMillis();
                    if (nowMs - lastRefreshMs >= PERIODIC_REFRESH_MS) {
                        TxScheduler.OutFrame snap = scheduler.currentSnapshot();
                        int seq = inputSeq.incrementAndGet();
                        ProtocolV11.encodeInputReportInto(
                                reusableReportBuf, sessionId, seq,
                                snap.buttons, snap.lt, snap.rt, snap.lx, snap.ly, snap.rx, snap.ry,
                                snap.reportFlags | ProtocolV11.REPORT_FLAG_PERIODIC, sessionKey
                        );
                        sendRaw(s, resolved, reusableReportBuf);
                        lastRefreshMs = nowMs;
                    }
                }
            }
        } catch (java.net.UnknownHostException e) {
            if (running.get()) {
                setState(ConnState.ERROR, "Host not found: " + initialConfig.host);
            }
        } catch (Exception e) {
            if (running.get()) {
                setState(ConnState.ERROR, "Network error: " + (e.getMessage() != null ? e.getMessage() : "socket failed"));
            }
        } finally {
            closeSocketQuietly();
        }
    }

    private void startRxThread(DatagramSocket s) {
        rxThread = new Thread(() -> {
            byte[] buf = new byte[256];
            DatagramPacket pkt = new DatagramPacket(buf, buf.length);
            while (running.get() && !s.isClosed()) {
                try {
                    s.receive(pkt);
                    handleIncoming(buf, pkt.getLength());
                } catch (SocketTimeoutException ignored) {
                } catch (Exception ignored) {
                    if (!running.get() || s.isClosed()) break;
                }
            }
        }, "dualpad-udp-rx");
        rxThread.start();
    }

    private void runPingLoop() {
        while (running.get()) {
            try {
                Thread.sleep(250);
            } catch (InterruptedException ie) {
                break;
            }
            if (!running.get() || paused.get() || manuallyDisconnected.get()) continue;

            long nowMs = System.currentTimeMillis();
            long nowNs = System.nanoTime();
            ConnState st = connState;

            if (st == ConnState.CONNECTED && sessionKey != null) {
                if ((nowNs - lastServerRxNs) / 1_000_000L > SESSION_STALE_MS) {
                    triggerReconnect("Connection lost — reconnecting...");
                    continue;
                }
                if (lastPingSentNs == 0L || (nowNs - lastPingSentNs) >= PING_INTERVAL_MS * 1_000_000L) {
                    lastPingSentNs = nowNs;
                    int seq = pingSeq.incrementAndGet();
                    synchronized (inFlightPingsNs) {
                        if (inFlightPingsNs.size() > 16) inFlightPingsNs.clear();
                        inFlightPingsNs.put(seq, nowNs);
                    }
                    scheduler.enqueuePriorityPacket(ProtocolV11.encodePing(sessionId, seq, sessionKey));
                }
            } else if (st == ConnState.PAIRING || st == ConnState.PENDING_APPROVAL) {
                long limit = (st == ConnState.PENDING_APPROVAL) ? MANUAL_APPROVAL_TIMEOUT_MS : PAIR_TIMEOUT_MS;
                if ((nowNs - pairStartedNs) / 1_000_000L > limit) {
                    setState(ConnState.ERROR, st == ConnState.PENDING_APPROVAL
                            ? "Approval timed out on PC"
                            : "PC unreachable or pairing expired");
                }
            } else if (st == ConnState.RECONNECTING && deviceKey != null) {
                if (nowMs - lastReconnectAttemptMs >= reconnectBackoffMs) {
                    lastReconnectAttemptMs = nowMs;
                    reconnectBackoffMs = Math.min(4000, reconnectBackoffMs * 2);
                    initiatePairing(ProtocolV11.PAIR_MODE_RECONNECT, deviceKey);
                }
            }
        }
    }

    private void initiatePairing(int mode, byte[] key) {
        if (key == null || key.length != 32) {
            setState(ConnState.AUTH_FAILED, "Pairing credentials missing — scan a fresh QR code");
            return;
        }
        byte[] nonce = new byte[16];
        rng.nextBytes(nonce);
        activePairMode = mode;
        activePairAuthKey = Arrays.copyOf(key, 32);
        activeClientNonce = nonce;
        pairStartedNs = System.nanoTime();
        long invId = (mode == ProtocolV11.PAIR_MODE_QR) ? initialConfig.inviteId : 0L;
        byte[] req = ProtocolV11.encodePairReq(
                mode, initialConfig.prefSlot, initialStyle, invId,
                deviceId, nonce, deviceName, key
        );
        scheduler.enqueuePriorityPacket(req);
        // Send a duplicate shortly for UDP packet-loss tolerance on initial connect
        scheduler.enqueuePriorityPacket(req);
    }

    private void handleIncoming(byte[] buf, int len) {
        int msgType = ProtocolV11.parseHeader(buf, len);
        if (msgType < 0) return;

        if (msgType == ProtocolV11.MSG_PAIR_ACK) {
            byte[] authKey = activePairAuthKey;
            byte[] cNonce = activeClientNonce;
            if (authKey == null || cNonce == null) return;
            ProtocolV11.PairAck ack = ProtocolV11.decodePairAck(buf, len, authKey, cNonce);
            if (ack == null) return;

            if (ack.status == ProtocolV11.STATUS_PENDING_APPROVAL) {
                if (connState != ConnState.CONNECTED) {
                    setState(ConnState.PENDING_APPROVAL, "Approve this phone on the PC dashboard");
                }
                return;
            }
            if (ack.status == ProtocolV11.STATUS_OK) {
                byte[] sKey = ProtocolV11.unwrapSessionKey(authKey, cNonce, ack.serverNonce, ack.wrappedSessionKey);
                if ((ack.flags & 1) != 0) {
                    byte[] dKey = ProtocolV11.unwrapDeviceKey(authKey, cNonce, ack.serverNonce, ack.wrappedDeviceKey);
                    this.deviceKey = dKey;
                    if (listener != null) {
                        listener.onDeviceKeyIssued(initialConfig.host, initialConfig.port, dKey);
                    }
                }
                this.sessionId = ack.sessionId;
                this.sessionKey = sKey;
                this.assignedSlot = ack.assignedSlot;
                this.inputSeq.set(0);
                this.ctrlSeq.set(0);
                this.lastServerSeq = 0;
                this.lastServerRxNs = System.nanoTime();
                this.lastPingSentNs = 0L;
                this.reconnectBackoffMs = 1000;
                synchronized (inFlightPingsNs) {
                    inFlightPingsNs.clear();
                }
                setState(ConnState.CONNECTED, "Connected as Player " + assignedSlot);
                if (listener != null) {
                    listener.onAssigned(assignedSlot);
                    if (ack.effectiveStyle == ProtocolV11.STYLE_PS || ack.effectiveStyle == ProtocolV11.STYLE_XBOX) {
                        listener.onStyleChanged(ack.effectiveStyle);
                    }
                }
                // Start strictly from neutral report.
                sendNeutralImmediate();
                return;
            }
            handlePairError(ack.status);
            return;
        }

        byte[] sKey = this.sessionKey;
        if (sKey == null) return;

        if (msgType == ProtocolV11.MSG_PONG) {
            ProtocolV11.Pong pong = ProtocolV11.decodePong(buf, len, sKey);
            if (pong == null || pong.sessionId != sessionId) return;
            lastServerRxNs = System.nanoTime();
            Long sentNs;
            synchronized (inFlightPingsNs) {
                sentNs = inFlightPingsNs.remove(pong.pingSeq);
            }
            if (pong.assignedSlot > 0 && pong.assignedSlot != assignedSlot) {
                assignedSlot = pong.assignedSlot;
                if (listener != null) listener.onAssigned(assignedSlot);
            }
            if (sentNs != null && listener != null) {
                int rttMs = (int) Math.max(1L, (System.nanoTime() - sentNs) / 1_000_000L);
                boolean stale = (pong.flags & ProtocolV11.PONG_FLAG_INPUT_STALE) != 0;
                listener.onPing(rttMs, stale);
            }
        } else if (msgType == ProtocolV11.MSG_STATUS_EVENT) {
            ProtocolV11.StatusEvent ev = ProtocolV11.decodeStatusEvent(buf, len, sKey);
            if (ev == null || ev.sessionId != sessionId) return;
            if (ev.serverSeq != 0 && ev.serverSeq <= lastServerSeq && (lastServerSeq - ev.serverSeq) < 0x4000_0000) {
                return;
            }
            lastServerSeq = ev.serverSeq;
            lastServerRxNs = System.nanoTime();
            if ((ev.eventFlags & ProtocolV11.STATUS_FLAG_SLOT_CHANGED) != 0
                    || (ev.assignedSlot > 0 && ev.assignedSlot != assignedSlot)) {
                assignedSlot = ev.assignedSlot;
                if (listener != null) listener.onAssigned(assignedSlot);
            }
            if ((ev.eventFlags & ProtocolV11.STATUS_FLAG_STYLE_CHANGED) != 0
                    && (ev.styleUpdate == ProtocolV11.STYLE_PS || ev.styleUpdate == ProtocolV11.STYLE_XBOX)) {
                if (listener != null) listener.onStyleChanged(ev.styleUpdate);
            }
            if ((ev.eventFlags & ProtocolV11.STATUS_FLAG_RUMBLE_VALID) != 0) {
                if (listener != null) listener.onRumble(ev.largeMotor, ev.smallMotor);
            }
        } else if (msgType == ProtocolV11.MSG_DISCONNECT_NOTICE) {
            ProtocolV11.DisconnectNotice dn = ProtocolV11.decodeDisconnectNotice(buf, len, sKey);
            if (dn == null || dn.sessionId != sessionId) return;
            sessionKey = null;
            sessionId = 0L;
            scheduler.clearGameplay();
            if (listener != null) listener.onRumble(0, 0);

            if (dn.reason == ProtocolV11.NOTICE_MANUAL_DISCONNECT) {
                manuallyDisconnected.set(true);
                setState(ConnState.MANUALLY_DISCONNECTED, "Disconnected by PC — tap to reconnect");
            } else if (dn.reason == ProtocolV11.NOTICE_DEVICE_FORGOTTEN) {
                manuallyDisconnected.set(true);
                this.deviceKey = null;
                if (listener != null) listener.onDeviceForgotten();
                setState(ConnState.AUTH_FAILED, "Device removed on PC — pair again");
            } else {
                triggerReconnect(dn.reason == ProtocolV11.NOTICE_SERVER_SHUTDOWN
                        ? "PC restarted — reconnecting..."
                        : "Session expired — reconnecting...");
            }
        }
    }

    private void handlePairError(int status) {
        if (status == ProtocolV11.STATUS_ERR_SLOT_OCCUPIED) {
            setState(ConnState.SLOT_OCCUPIED, "Requested player slot is already occupied");
        } else if (status == ProtocolV11.STATUS_ERR_SLOTS_FULL) {
            setState(ConnState.SLOT_OCCUPIED, "Both player slots are occupied");
        } else if (status == ProtocolV11.STATUS_ERR_INVALID_INVITE) {
            setState(ConnState.AUTH_FAILED, "QR invite expired or already used — generate a new QR");
        } else if (status == ProtocolV11.STATUS_ERR_RATE_LIMITED) {
            setState(ConnState.ERROR, "Too many pairing attempts — wait 1 minute");
        } else {
            setState(ConnState.AUTH_FAILED, "Pairing rejected by PC");
        }
    }

    private void triggerReconnect(String msg) {
        if (manuallyDisconnected.get() || paused.get() || !running.get()) return;
        sessionKey = null;
        sessionId = 0L;
        scheduler.clearGameplay();
        if (listener != null) listener.onRumble(0, 0);
        if (deviceKey != null) {
            lastReconnectAttemptMs = System.currentTimeMillis();
            setState(ConnState.RECONNECTING, msg);
        } else {
            setState(ConnState.DISCONNECTED, msg);
        }
    }

    public void sendReport(int buttons, int lt, int rt, short lx, short ly, short rx, short ry) {
        if (!running.get() || paused.get() || connState != ConnState.CONNECTED) return;
        scheduler.enqueueState(new TxScheduler.OutFrame(buttons, lt, rt, lx, ly, rx, ry, 0), false);
    }

    public void sendNeutralImmediate() {
        byte[] sKey = this.sessionKey;
        if (sKey == null) return;
        int seq = inputSeq.incrementAndGet();
        byte[] pkt = ProtocolV11.encodeInputReport(
                sessionId, seq, 0, 0, 0,
                (short) 0, (short) 0, (short) 0, (short) 0,
                ProtocolV11.REPORT_FLAG_NEUTRAL, sKey
        );
        scheduler.enqueueState(TxScheduler.OutFrame.neutral(), true);
        scheduler.enqueuePriorityPacket(pkt);
    }

    public void sendStyleUpdate(int style) {
        byte[] sKey = this.sessionKey;
        if (sKey == null || !running.get()) return;
        int seq = ctrlSeq.incrementAndGet();
        scheduler.enqueuePriorityPacket(ProtocolV11.encodeStyleUpdate(sessionId, seq, style, sKey));
    }

    public void pauseSession() {
        if (!running.get()) return;
        paused.set(true);
        byte[] sKey = this.sessionKey;
        if (sKey != null) {
            sendNeutralImmediate();
            int seq = ctrlSeq.incrementAndGet();
            byte[] disc = ProtocolV11.encodeDisconnect(sessionId, seq, ProtocolV11.DISC_REASON_APP_PAUSE, sKey);
            scheduler.enqueuePriorityPacket(disc);
            scheduler.enqueuePriorityPacket(disc);
        }
        scheduler.clearGameplay();
        sessionKey = null;
        sessionId = 0L;
    }

    public void resumeSession() {
        if (!running.get()) return;
        paused.set(false);
        if (manuallyDisconnected.get()) return;
        if (connState != ConnState.CONNECTED && deviceKey != null) {
            lastReconnectAttemptMs = System.currentTimeMillis();
            reconnectBackoffMs = 1000;
            setState(ConnState.RECONNECTING, "Reconnecting...");
            initiatePairing(ProtocolV11.PAIR_MODE_RECONNECT, deviceKey);
        }
    }

    public void manualReconnect() {
        if (!running.get() || deviceKey == null) return;
        manuallyDisconnected.set(false);
        paused.set(false);
        reconnectBackoffMs = 1000;
        setState(ConnState.RECONNECTING, "Reconnecting...");
        initiatePairing(ProtocolV11.PAIR_MODE_RECONNECT, deviceKey);
    }

    private void sendRaw(DatagramSocket s, InetAddress addr, byte[] data) {
        try {
            s.send(new DatagramPacket(data, data.length, addr, initialConfig.port));
        } catch (Exception ignored) {
        }
    }

    private void closeSocketQuietly() {
        DatagramSocket s = socket;
        socket = null;
        if (s != null && !s.isClosed()) {
            try { s.close(); } catch (Exception ignored) {}
        }
    }

    public void stop() {
        if (!running.compareAndSet(true, false)) return;
        byte[] sKey = sessionKey;
        long sid = sessionId;
        DatagramSocket s = socket;
        InetAddress a = targetAddr;
        sessionKey = null;
        sessionId = 0L;
        if (pingThread != null) pingThread.interrupt();
        if (txThread != null) txThread.interrupt();
        if (rxThread != null) rxThread.interrupt();

        new Thread(() -> {
            try {
                if (s != null && a != null && !s.isClosed() && sKey != null && sid != 0L) {
                    int seq = inputSeq.incrementAndGet();
                    byte[] neutral = ProtocolV11.encodeInputReport(
                            sid, seq, 0, 0, 0,
                            (short) 0, (short) 0, (short) 0, (short) 0,
                            ProtocolV11.REPORT_FLAG_NEUTRAL, sKey
                    );
                    byte[] bye = ProtocolV11.encodeDisconnect(sid, ctrlSeq.incrementAndGet(),
                            ProtocolV11.DISC_REASON_USER_EXIT, sKey);
                    sendRaw(s, a, neutral);
                    sendRaw(s, a, bye);
                    sendRaw(s, a, bye);
                }
            } finally {
                closeSocketQuietly();
            }
        }, "dualpad-udp-stop").start();
    }
}
