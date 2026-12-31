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
 * Authenticated DualPad v1.1 UDP client with a synchronized connection state machine,
 * bounded TX scheduling, monotonic timing, bidirectional style/rumble/slot sync,
 * safe pause/resume, and clean shutdown.
 */
public class UdpGamepadClient {

    public enum ConnState {
        DISCONNECTED,
        PAIRING,
        PENDING_APPROVAL,
        CONNECTED,
        PAUSED,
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
    static final long PERIODIC_REFRESH_NS = 33_000_000L;
    static final long PING_INTERVAL_NS = 1_200_000_000L;
    static final long PAIR_TIMEOUT_NS = 10_000_000_000L;
    static final long MANUAL_APPROVAL_TIMEOUT_NS = 65_000_000_000L;
    static final long SESSION_STALE_NS = 8_000_000_000L;
    static final long INITIAL_RECONNECT_BACKOFF_NS = 1_000_000_000L;
    static final long MAX_RECONNECT_BACKOFF_NS = 4_000_000_000L;

    private final ProtocolV11.ConnectionConfig initialConfig;
    private final int initialStyle;
    private final byte[] deviceId;
    private final String deviceName;
    private final Listener listener;
    private final TxScheduler.NanoClock clock;
    private final TxScheduler scheduler;
    private final SecureRandom rng = new SecureRandom();

    private final Object stateLock = new Object();
    private final AtomicBoolean running = new AtomicBoolean(false);
    private final AtomicBoolean paused = new AtomicBoolean(false);
    private final AtomicBoolean manuallyDisconnected = new AtomicBoolean(false);
    private final AtomicInteger inputSeq = new AtomicInteger(0);
    private final AtomicInteger ctrlSeq = new AtomicInteger(0);
    private final AtomicInteger pingSeq = new AtomicInteger(0);
    private final Map<Integer, Long> inFlightPingsNs = new HashMap<>();

    // Guarded by stateLock (connState/sessionId/sessionKey/deviceKey also volatile for cheap reads).
    private volatile ConnState connState = ConnState.DISCONNECTED;
    private volatile byte[] deviceKey;
    private boolean deviceForgotten = false;
    private boolean hasPairedOnce = false;
    private long sessionGeneration = 0L;
    private volatile long sessionId = 0L;
    private volatile byte[] sessionKey = null;
    private byte[] activePairAuthKey = null;
    private byte[] activeClientNonce = null;
    private int activePairMode = ProtocolV11.PAIR_MODE_QR;
    private boolean reconnectUserInitiated = false;
    private int assignedSlot = 0;

    private boolean hasLastServerRx = false;
    private long lastServerRxNs = 0L;
    private boolean hasLastPingSent = false;
    private long lastPingSentNs = 0L;
    private boolean hasLastRefresh = false;
    private long lastRefreshNs = 0L;
    private boolean hasPairStarted = false;
    private long pairStartedNs = 0L;
    private boolean hasLastReconnectAttempt = false;
    private long lastReconnectAttemptNs = 0L;
    private long reconnectBackoffNs = INITIAL_RECONNECT_BACKOFF_NS;
    private int lastServerSeq = 0;

    private volatile DatagramSocket socket;
    private volatile InetAddress targetAddr;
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
        this(config, initialStyle, deviceId, deviceName, savedDeviceKey, listener, System::nanoTime);
    }

    public UdpGamepadClient(
            ProtocolV11.ConnectionConfig config,
            int initialStyle,
            byte[] deviceId,
            String deviceName,
            byte[] savedDeviceKey,
            Listener listener,
            TxScheduler.NanoClock clock
    ) {
        this.initialConfig = config;
        this.initialStyle = initialStyle;
        this.deviceId = Arrays.copyOf(deviceId, 16);
        this.deviceName = deviceName == null ? "Android" : deviceName;
        this.deviceKey = savedDeviceKey != null && savedDeviceKey.length == 32
                ? Arrays.copyOf(savedDeviceKey, 32) : null;
        this.listener = listener;
        this.clock = clock != null ? clock : System::nanoTime;
        this.scheduler = new TxScheduler(24, this.clock);
    }

    public ConnState getConnState() {
        return connState;
    }

    public boolean isConnected() {
        synchronized (stateLock) {
            return connState == ConnState.CONNECTED && sessionKey != null && sessionId != 0L;
        }
    }

    private void notifyState(ConnState state, String msg) {
        if (listener != null) {
            listener.onStateChanged(state, msg);
        }
    }

    private void notifyStateIfChanged(ConnState prev, ConnState next, String msg) {
        if (prev != next && listener != null) {
            listener.onStateChanged(next, msg);
        }
    }

    private void clearSessionLocked() {
        sessionKey = null;
        sessionId = 0L;
        assignedSlot = 0;
        lastServerSeq = 0;
        hasLastServerRx = false;
        hasLastPingSent = false;
        hasLastRefresh = false;
        inFlightPingsNs.clear();
    }

    private void clearActivePairingLocked() {
        activePairAuthKey = null;
        activeClientNonce = null;
        hasPairStarted = false;
    }

    public synchronized void start() {
        if (!running.compareAndSet(false, true)) return;
        ConnState nextState;
        String nextMsg;
        synchronized (stateLock) {
            paused.set(false);
            manuallyDisconnected.set(false);
            deviceForgotten = false;
            hasPairedOnce = false;
            reconnectUserInitiated = false;
            clearSessionLocked();
            clearActivePairingLocked();
            nextState = ConnState.PAIRING;
            nextMsg = "Connecting to " + initialConfig.host + "...";
            connState = nextState;
        }
        notifyState(nextState, nextMsg);

        txThread = new Thread(this::runTxLoop, "dualpad-udp-tx");
        txThread.setPriority(Thread.MAX_PRIORITY);
        txThread.start();

        pingThread = new Thread(this::runPingLoop, "dualpad-udp-ping");
        pingThread.start();
    }

    /** Test-only startup hook avoiding background sockets and threads for deterministic state tests. */
    void startForTestNoThreads() {
        if (!running.compareAndSet(false, true)) return;
        ConnState stateOut = null;
        String msgOut = null;
        synchronized (stateLock) {
            paused.set(false);
            manuallyDisconnected.set(false);
            deviceForgotten = false;
            hasPairedOnce = false;
            reconnectUserInitiated = false;
            clearSessionLocked();
            clearActivePairingLocked();
            if (initialConfig.pairMode == ProtocolV11.PAIR_MODE_RECONNECT) {
                byte[] key = deviceKey;
                if (key == null) {
                    connState = ConnState.AUTH_FAILED;
                    stateOut = connState;
                    msgOut = "Pairing credentials missing — scan a fresh QR code";
                } else {
                    connState = ConnState.RECONNECTING;
                    reconnectUserInitiated = true;
                    lastReconnectAttemptNs = clock.nanoTime();
                    hasLastReconnectAttempt = true;
                    reconnectBackoffNs = INITIAL_RECONNECT_BACKOFF_NS;
                    stateOut = connState;
                    msgOut = "Reconnecting to " + initialConfig.host + "...";
                    initiatePairingLocked(ProtocolV11.PAIR_MODE_RECONNECT, key);
                }
            } else {
                connState = ConnState.PAIRING;
                stateOut = connState;
                msgOut = "Connecting to " + initialConfig.host + "...";
                initiatePairingLocked(initialConfig.pairMode, initialConfig.secretKey);
            }
        }
        if (stateOut != null) {
            notifyState(stateOut, msgOut);
        }
    }

    private void runTxLoop() {
        byte[] reusableReportBuf = new byte[ProtocolV11.INPUT_REPORT_LEN];

        try {
            InetAddress resolved = InetAddress.getByName(initialConfig.host);
            if (!running.get()) return;
            targetAddr = resolved;
            DatagramSocket s = new DatagramSocket();
            s.setSoTimeout(400);
            socket = s;

            startRxThread(s);

            ConnState initErrState = null;
            String initErrMsg = null;
            synchronized (stateLock) {
                if (running.get() && !paused.get() && !manuallyDisconnected.get() && !deviceForgotten) {
                    if (initialConfig.pairMode == ProtocolV11.PAIR_MODE_RECONNECT) {
                        if (deviceKey != null && deviceKey.length == 32) {
                            connState = ConnState.RECONNECTING;
                            reconnectUserInitiated = true;
                            reconnectBackoffNs = INITIAL_RECONNECT_BACKOFF_NS;
                            lastReconnectAttemptNs = clock.nanoTime();
                            hasLastReconnectAttempt = true;
                            initErrState = initiatePairingLocked(ProtocolV11.PAIR_MODE_RECONNECT, deviceKey);
                            if (initErrState != null) {
                                initErrMsg = "Pairing credentials missing — scan a fresh QR code";
                            }
                        } else {
                            connState = ConnState.AUTH_FAILED;
                            initErrState = ConnState.AUTH_FAILED;
                            initErrMsg = "Pairing credentials missing — scan a fresh QR code";
                        }
                    } else {
                        reconnectUserInitiated = false;
                        initErrState = initiatePairingLocked(initialConfig.pairMode, initialConfig.secretKey);
                        if (initErrState != null) {
                            initErrMsg = "Pairing credentials missing — scan a fresh QR code";
                        }
                    }
                }
            }
            if (initErrState != null) {
                notifyState(initErrState, initErrMsg);
            }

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
                    byte[] encoded = null;
                    boolean needRenew = false;
                    synchronized (stateLock) {
                        if (!paused.get() && connState == ConnState.CONNECTED
                                && sessionKey != null && sessionId != 0L) {
                            TxScheduler.OutFrame f = (TxScheduler.OutFrame) item;
                            int seq = inputSeq.incrementAndGet();
                            if (seq <= 0 || seq > 0x7FFF_F000) {
                                needRenew = true;
                            } else {
                                ProtocolV11.encodeInputReportInto(
                                        reusableReportBuf, sessionId, seq,
                                        f.buttons, f.lt, f.rt, f.lx, f.ly, f.rx, f.ry,
                                        f.reportFlags, sessionKey
                                );
                                encoded = reusableReportBuf;
                                lastRefreshNs = clock.nanoTime();
                                hasLastRefresh = true;
                            }
                        }
                    }
                    if (needRenew) {
                        triggerReconnect("Renewing session...");
                    } else if (encoded != null) {
                        sendRaw(s, resolved, encoded);
                    }
                } else {
                    byte[] snapPkt = buildPeriodicSnapshotIfDue(reusableReportBuf);
                    if (snapPkt != null) {
                        sendRaw(s, resolved, snapPkt);
                    }
                }
            }
        } catch (java.net.UnknownHostException e) {
            if (running.get()) {
                synchronized (stateLock) {
                    connState = ConnState.ERROR;
                }
                notifyState(ConnState.ERROR, "Host not found: " + initialConfig.host);
            }
        } catch (Exception e) {
            if (running.get()) {
                synchronized (stateLock) {
                    connState = ConnState.ERROR;
                }
                notifyState(ConnState.ERROR, "Network error: " + (e.getMessage() != null ? e.getMessage() : "socket failed"));
            }
        } finally {
            closeSocketQuietly();
        }
    }

    private byte[] buildPeriodicSnapshotIfDue(byte[] reusableReportBuf) {
        synchronized (stateLock) {
            if (!running.get() || paused.get() || connState != ConnState.CONNECTED
                    || sessionKey == null || sessionId == 0L) {
                return null;
            }
            long nowNs = clock.nanoTime();
            if (hasLastRefresh && (nowNs - lastRefreshNs) < PERIODIC_REFRESH_NS) {
                return null;
            }
            TxScheduler.OutFrame snap = scheduler.currentSnapshot();
            int seq = inputSeq.incrementAndGet();
            if (seq <= 0 || seq > 0x7FFF_F000) {
                return null;
            }
            ProtocolV11.encodeInputReportInto(
                    reusableReportBuf, sessionId, seq,
                    snap.buttons, snap.lt, snap.rt, snap.lx, snap.ly, snap.rx, snap.ry,
                    snap.reportFlags | ProtocolV11.REPORT_FLAG_PERIODIC, sessionKey
            );
            lastRefreshNs = nowNs;
            hasLastRefresh = true;
            return reusableReportBuf;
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
            tickMaintenanceOnce();
        }
    }

    void tickMaintenanceOnce() {
        boolean needReconnect = false;
        String reconnectMsg = null;
        ConnState errState = null;
        String errMsg = null;

        synchronized (stateLock) {
            if (!running.get() || paused.get() || manuallyDisconnected.get() || deviceForgotten) {
                return;
            }
            long nowNs = clock.nanoTime();
            ConnState st = connState;

            if (st == ConnState.CONNECTED && sessionKey != null && sessionId != 0L) {
                if (hasLastServerRx && (nowNs - lastServerRxNs) >= SESSION_STALE_NS) {
                    needReconnect = true;
                    reconnectMsg = "Connection lost — reconnecting...";
                } else if (!hasLastPingSent || (nowNs - lastPingSentNs) >= PING_INTERVAL_NS) {
                    hasLastPingSent = true;
                    lastPingSentNs = nowNs;
                    int seq = pingSeq.incrementAndGet();
                    if (inFlightPingsNs.size() > 16) inFlightPingsNs.clear();
                    inFlightPingsNs.put(seq, nowNs);
                    scheduler.enqueuePriorityPacket(ProtocolV11.encodePing(sessionId, seq, sessionKey));
                }
            } else if ((st == ConnState.PAIRING || st == ConnState.PENDING_APPROVAL) && hasPairStarted) {
                long limitNs = (st == ConnState.PENDING_APPROVAL)
                        ? MANUAL_APPROVAL_TIMEOUT_NS : PAIR_TIMEOUT_NS;
                if ((nowNs - pairStartedNs) >= limitNs) {
                    clearActivePairingLocked();
                    connState = ConnState.ERROR;
                    errState = ConnState.ERROR;
                    errMsg = st == ConnState.PENDING_APPROVAL
                            ? "Approval timed out on PC"
                            : "PC unreachable or pairing expired";
                }
            } else if (st == ConnState.RECONNECTING && deviceKey != null) {
                if (!hasLastReconnectAttempt || (nowNs - lastReconnectAttemptNs) >= reconnectBackoffNs) {
                    hasLastReconnectAttempt = true;
                    lastReconnectAttemptNs = nowNs;
                    reconnectBackoffNs = Math.min(MAX_RECONNECT_BACKOFF_NS, reconnectBackoffNs * 2L);
                    errState = initiatePairingLocked(ProtocolV11.PAIR_MODE_RECONNECT, deviceKey);
                    if (errState != null) {
                        errMsg = "Pairing credentials missing — scan a fresh QR code";
                    }
                }
            }
        }

        if (needReconnect) {
            triggerReconnect(reconnectMsg);
        } else if (errState != null) {
            notifyState(errState, errMsg);
        }
    }

    /** Returns non-null error state if credentials are missing; caller notifies outside stateLock. */
    private ConnState initiatePairingLocked(int mode, byte[] key) {
        if (key == null || key.length != 32) {
            clearActivePairingLocked();
            connState = ConnState.AUTH_FAILED;
            return ConnState.AUTH_FAILED;
        }
        byte[] nonce = new byte[16];
        rng.nextBytes(nonce);
        activePairMode = mode;
        activePairAuthKey = Arrays.copyOf(key, 32);
        activeClientNonce = nonce;
        pairStartedNs = clock.nanoTime();
        hasPairStarted = true;
        int pairFlags = (mode == ProtocolV11.PAIR_MODE_RECONNECT && reconnectUserInitiated)
                ? ProtocolV11.PAIR_FLAG_USER_INITIATED : 0;
        long invId = (mode == ProtocolV11.PAIR_MODE_QR) ? initialConfig.inviteId : 0L;
        // Reconnect uses Auto (0) so a player swapped from P1 to P2 can reconnect while P1 is occupied.
        int reqPrefSlot = (mode == ProtocolV11.PAIR_MODE_RECONNECT) ? 0 : initialConfig.prefSlot;
        byte[] req = ProtocolV11.encodePairReq(
                mode, reqPrefSlot, initialStyle, pairFlags, invId,
                deviceId, nonce, deviceName, key
        );
        scheduler.enqueuePriorityPacket(req);
        // Send a duplicate immediately for UDP packet-loss tolerance on initial connect/reconnect.
        scheduler.enqueuePriorityPacket(req);
        return null;
    }

    private void handleIncoming(byte[] buf, int len) {
        int msgType = ProtocolV11.parseHeader(buf, len);
        if (msgType < 0) return;

        if (msgType == ProtocolV11.MSG_PAIR_ACK) {
            handlePairAck(buf, len);
            return;
        }

        if (msgType == ProtocolV11.MSG_PONG) {
            handlePong(buf, len);
        } else if (msgType == ProtocolV11.MSG_STATUS_EVENT) {
            handleStatusEvent(buf, len);
        } else if (msgType == ProtocolV11.MSG_DISCONNECT_NOTICE) {
            handleDisconnectNotice(buf, len);
        }
    }

    private void handlePairAck(byte[] buf, int len) {
        ConnState notifyStateVal = null;
        String notifyMsg = null;
        int assignedOut = -1;
        int styleOut = -1;
        byte[] issuedDevKey = null;
        boolean forgottenOut = false;
        boolean stopRumbleOut = false;

        synchronized (stateLock) {
            if (!running.get() || paused.get()) return;
            if (connState != ConnState.PAIRING
                    && connState != ConnState.PENDING_APPROVAL
                    && connState != ConnState.RECONNECTING) {
                return;
            }
            byte[] authKey = activePairAuthKey;
            byte[] cNonce = activeClientNonce;
            if (authKey == null || cNonce == null) return;

            ProtocolV11.PairAck ack = ProtocolV11.decodePairAck(buf, len, authKey, cNonce);
            if (ack == null) return;

            if (ack.status == ProtocolV11.STATUS_PENDING_APPROVAL) {
                if (connState != ConnState.PENDING_APPROVAL) {
                    connState = ConnState.PENDING_APPROVAL;
                    notifyStateVal = ConnState.PENDING_APPROVAL;
                    notifyMsg = "Approve this phone on the PC dashboard";
                }
            } else if (ack.status == ProtocolV11.STATUS_OK) {
                byte[] sKey = ProtocolV11.unwrapSessionKey(authKey, cNonce, ack.serverNonce, ack.wrappedSessionKey);
                if ((ack.flags & 1) != 0) {
                    byte[] dKey = ProtocolV11.unwrapDeviceKey(authKey, cNonce, ack.serverNonce, ack.wrappedDeviceKey);
                    this.deviceKey = dKey;
                    issuedDevKey = Arrays.copyOf(dKey, 32);
                }
                clearActivePairingLocked();
                hasPairedOnce = true;
                reconnectUserInitiated = false;
                sessionGeneration++;
                sessionId = ack.sessionId;
                sessionKey = sKey;
                assignedSlot = ack.assignedSlot;
                inputSeq.set(0);
                ctrlSeq.set(0);
                lastServerSeq = 0;
                long nowNs = clock.nanoTime();
                hasLastServerRx = true;
                lastServerRxNs = nowNs;
                hasLastPingSent = false;
                hasLastRefresh = true;
                lastRefreshNs = nowNs;
                reconnectBackoffNs = INITIAL_RECONNECT_BACKOFF_NS;
                hasLastReconnectAttempt = false;
                inFlightPingsNs.clear();
                connState = ConnState.CONNECTED;

                scheduler.clearGameplay();
                int seq = inputSeq.incrementAndGet();
                byte[] neutral = ProtocolV11.encodeInputReport(
                        sessionId, seq, 0, 0, 0,
                        (short) 0, (short) 0, (short) 0, (short) 0,
                        ProtocolV11.REPORT_FLAG_NEUTRAL, sKey
                );
                scheduler.enqueuePriorityPacket(neutral);

                notifyStateVal = ConnState.CONNECTED;
                notifyMsg = "Connected as Player " + assignedSlot;
                assignedOut = assignedSlot;
                if (ack.effectiveStyle == ProtocolV11.STYLE_PS || ack.effectiveStyle == ProtocolV11.STYLE_XBOX) {
                    styleOut = ack.effectiveStyle;
                }
            } else {
                int usedMode = activePairMode;
                clearActivePairingLocked();
                reconnectUserInitiated = false;
                if (usedMode == ProtocolV11.PAIR_MODE_RECONNECT
                        && ack.status == ProtocolV11.STATUS_ERR_UNAUTHORIZED) {
                    deviceKey = null;
                    deviceForgotten = true;
                    manuallyDisconnected.set(true);
                    scheduler.clearGameplay();
                    connState = ConnState.AUTH_FAILED;
                    notifyStateVal = ConnState.AUTH_FAILED;
                    notifyMsg = "Device removed on PC — pair again";
                    forgottenOut = true;
                    stopRumbleOut = true;
                } else if (usedMode == ProtocolV11.PAIR_MODE_RECONNECT
                        && ack.status == ProtocolV11.STATUS_ERR_MANUAL_DISCONNECT) {
                    manuallyDisconnected.set(true);
                    scheduler.clearGameplay();
                    connState = ConnState.MANUALLY_DISCONNECTED;
                    notifyStateVal = ConnState.MANUALLY_DISCONNECTED;
                    notifyMsg = "Disconnected by PC — tap to reconnect";
                    stopRumbleOut = true;
                } else {
                    ConnState mapped = mapPairErrorState(ack.status);
                    connState = mapped;
                    notifyStateVal = mapped;
                    notifyMsg = mapPairErrorMessage(ack.status);
                }
            }
        }

        if (listener != null) {
            if (stopRumbleOut) {
                listener.onRumble(0, 0);
            }
            if (issuedDevKey != null) {
                listener.onDeviceKeyIssued(initialConfig.host, initialConfig.port, issuedDevKey);
            }
            if (forgottenOut) {
                listener.onDeviceForgotten();
            }
            if (notifyStateVal != null) {
                listener.onStateChanged(notifyStateVal, notifyMsg);
            }
            if (assignedOut > 0) {
                listener.onAssigned(assignedOut);
            }
            if (styleOut >= 0) {
                listener.onStyleChanged(styleOut);
            }
        }
    }

    private void handlePong(byte[] buf, int len) {
        int slotOut = -1;
        int rttOut = -1;
        boolean staleOut = false;

        synchronized (stateLock) {
            if (connState != ConnState.CONNECTED || sessionKey == null || sessionId == 0L) return;
            ProtocolV11.Pong pong = ProtocolV11.decodePong(buf, len, sessionKey);
            if (pong == null || pong.sessionId != sessionId) return;
            long nowNs = clock.nanoTime();
            hasLastServerRx = true;
            lastServerRxNs = nowNs;
            Long sentNs = inFlightPingsNs.remove(pong.pingSeq);
            if (pong.assignedSlot > 0 && pong.assignedSlot != assignedSlot) {
                assignedSlot = pong.assignedSlot;
                slotOut = assignedSlot;
            }
            if (sentNs != null) {
                rttOut = (int) Math.max(1L, (nowNs - sentNs) / 1_000_000L);
                staleOut = (pong.flags & ProtocolV11.PONG_FLAG_INPUT_STALE) != 0;
            }
        }

        if (listener != null) {
            if (slotOut > 0) listener.onAssigned(slotOut);
            if (rttOut >= 0) listener.onPing(rttOut, staleOut);
        }
    }

    private void handleStatusEvent(byte[] buf, int len) {
        int slotOut = -1;
        int styleOut = -1;
        boolean rumbleValid = false;
        int large = 0;
        int small = 0;

        synchronized (stateLock) {
            if (connState != ConnState.CONNECTED || sessionKey == null || sessionId == 0L) return;
            ProtocolV11.StatusEvent ev = ProtocolV11.decodeStatusEvent(buf, len, sessionKey);
            if (ev == null || ev.sessionId != sessionId) return;
            if (ev.serverSeq != 0 && ev.serverSeq <= lastServerSeq && (lastServerSeq - ev.serverSeq) < 0x4000_0000) {
                return;
            }
            lastServerSeq = ev.serverSeq;
            hasLastServerRx = true;
            lastServerRxNs = clock.nanoTime();
            if ((ev.eventFlags & ProtocolV11.STATUS_FLAG_SLOT_CHANGED) != 0
                    || (ev.assignedSlot > 0 && ev.assignedSlot != assignedSlot)) {
                assignedSlot = ev.assignedSlot;
                slotOut = assignedSlot;
            }
            if ((ev.eventFlags & ProtocolV11.STATUS_FLAG_STYLE_CHANGED) != 0
                    && (ev.styleUpdate == ProtocolV11.STYLE_PS || ev.styleUpdate == ProtocolV11.STYLE_XBOX)) {
                styleOut = ev.styleUpdate;
            }
            if ((ev.eventFlags & ProtocolV11.STATUS_FLAG_RUMBLE_VALID) != 0) {
                rumbleValid = true;
                large = ev.largeMotor;
                small = ev.smallMotor;
            }
        }

        if (listener != null) {
            if (slotOut > 0) listener.onAssigned(slotOut);
            if (styleOut >= 0) listener.onStyleChanged(styleOut);
            if (rumbleValid) listener.onRumble(large, small);
        }
    }

    private void handleDisconnectNotice(byte[] buf, int len) {
        ConnState nextState;
        String nextMsg;
        boolean forgottenOut = false;

        synchronized (stateLock) {
            if (connState != ConnState.CONNECTED || sessionKey == null || sessionId == 0L) return;
            ProtocolV11.DisconnectNotice dn = ProtocolV11.decodeDisconnectNotice(buf, len, sessionKey);
            if (dn == null || dn.sessionId != sessionId) return;
            sessionGeneration++;
            clearSessionLocked();
            clearActivePairingLocked();
            reconnectUserInitiated = false;
            scheduler.clearGameplay();

            if (dn.reason == ProtocolV11.NOTICE_MANUAL_DISCONNECT) {
                manuallyDisconnected.set(true);
                nextState = ConnState.MANUALLY_DISCONNECTED;
                nextMsg = "Disconnected by PC — tap to reconnect";
                connState = nextState;
            } else if (dn.reason == ProtocolV11.NOTICE_DEVICE_FORGOTTEN) {
                manuallyDisconnected.set(true);
                deviceForgotten = true;
                deviceKey = null;
                nextState = ConnState.AUTH_FAILED;
                nextMsg = "Device removed on PC — pair again";
                connState = nextState;
                forgottenOut = true;
            } else {
                nextMsg = dn.reason == ProtocolV11.NOTICE_SERVER_SHUTDOWN
                        ? "PC restarted — reconnecting..."
                        : "Session expired — reconnecting...";
                if (deviceKey != null) {
                    hasLastReconnectAttempt = true;
                    lastReconnectAttemptNs = clock.nanoTime();
                    reconnectBackoffNs = INITIAL_RECONNECT_BACKOFF_NS;
                    nextState = ConnState.RECONNECTING;
                } else {
                    nextState = ConnState.DISCONNECTED;
                }
                connState = nextState;
            }
        }

        if (listener != null) {
            listener.onRumble(0, 0);
            if (forgottenOut) listener.onDeviceForgotten();
            listener.onStateChanged(nextState, nextMsg);
        }
    }

    private static ConnState mapPairErrorState(int status) {
        if (status == ProtocolV11.STATUS_ERR_MANUAL_DISCONNECT) {
            return ConnState.MANUALLY_DISCONNECTED;
        }
        if (status == ProtocolV11.STATUS_ERR_SLOT_OCCUPIED || status == ProtocolV11.STATUS_ERR_SLOTS_FULL) {
            return ConnState.SLOT_OCCUPIED;
        }
        if (status == ProtocolV11.STATUS_ERR_RATE_LIMITED) {
            return ConnState.ERROR;
        }
        return ConnState.AUTH_FAILED;
    }

    private static String mapPairErrorMessage(int status) {
        if (status == ProtocolV11.STATUS_ERR_MANUAL_DISCONNECT) {
            return "Disconnected by PC — tap to reconnect";
        }
        if (status == ProtocolV11.STATUS_ERR_SLOT_OCCUPIED) {
            return "Requested player slot is already occupied";
        }
        if (status == ProtocolV11.STATUS_ERR_SLOTS_FULL) {
            return "All 4 player ports are occupied";
        }
        if (status == ProtocolV11.STATUS_ERR_INVALID_INVITE) {
            return "QR invite expired or already used — generate a new QR";
        }
        if (status == ProtocolV11.STATUS_ERR_RATE_LIMITED) {
            return "Too many pairing attempts — wait 1 minute";
        }
        return "Pairing rejected by PC";
    }

    private void triggerReconnect(String msg) {
        ConnState nextState;
        synchronized (stateLock) {
            if (manuallyDisconnected.get() || paused.get() || !running.get() || deviceForgotten) {
                return;
            }
            sessionGeneration++;
            clearSessionLocked();
            clearActivePairingLocked();
            reconnectUserInitiated = false;
            scheduler.clearGameplay();
            if (deviceKey != null) {
                hasLastReconnectAttempt = true;
                lastReconnectAttemptNs = clock.nanoTime();
                reconnectBackoffNs = INITIAL_RECONNECT_BACKOFF_NS;
                nextState = ConnState.RECONNECTING;
            } else {
                nextState = ConnState.DISCONNECTED;
            }
            connState = nextState;
        }
        if (listener != null) {
            listener.onRumble(0, 0);
            listener.onStateChanged(nextState, msg);
        }
    }

    public void sendReport(int buttons, int lt, int rt, short lx, short ly, short rx, short ry) {
        if (!running.get() || paused.get() || connState != ConnState.CONNECTED || sessionKey == null) {
            return;
        }
        scheduler.enqueueState(new TxScheduler.OutFrame(buttons, lt, rt, lx, ly, rx, ry, 0), false);
    }

    public void sendNeutralImmediate() {
        synchronized (stateLock) {
            byte[] sKey = this.sessionKey;
            if (sKey == null || sessionId == 0L) return;
            int seq = inputSeq.incrementAndGet();
            byte[] pkt = ProtocolV11.encodeInputReport(
                    sessionId, seq, 0, 0, 0,
                    (short) 0, (short) 0, (short) 0, (short) 0,
                    ProtocolV11.REPORT_FLAG_NEUTRAL, sKey
            );
            scheduler.enqueueState(TxScheduler.OutFrame.neutral(), true);
            scheduler.enqueuePriorityPacket(pkt);
            lastRefreshNs = clock.nanoTime();
            hasLastRefresh = true;
        }
    }

    public void sendStyleUpdate(int style) {
        synchronized (stateLock) {
            byte[] sKey = this.sessionKey;
            if (sKey == null || sessionId == 0L || !running.get() || paused.get()) return;
            int seq = ctrlSeq.incrementAndGet();
            scheduler.enqueuePriorityPacket(ProtocolV11.encodeStyleUpdate(sessionId, seq, style, sKey));
        }
    }

    public void pauseSession() {
        ConnState prev;
        ConnState next;
        synchronized (stateLock) {
            if (!running.get() || paused.get()) return;
            paused.set(true);
            prev = connState;

            byte[] sKey = this.sessionKey;
            long sid = this.sessionId;
            scheduler.clearGameplay();
            if (sKey != null && sid != 0L) {
                int nSeq = inputSeq.incrementAndGet();
                byte[] neutral = ProtocolV11.encodeInputReport(
                        sid, nSeq, 0, 0, 0,
                        (short) 0, (short) 0, (short) 0, (short) 0,
                        ProtocolV11.REPORT_FLAG_NEUTRAL, sKey
                );
                int cSeq = ctrlSeq.incrementAndGet();
                byte[] disc = ProtocolV11.encodeDisconnect(sid, cSeq, ProtocolV11.DISC_REASON_APP_PAUSE, sKey);
                scheduler.enqueuePriorityPacket(neutral);
                scheduler.enqueuePriorityPacket(disc);
                scheduler.enqueuePriorityPacket(disc);
            }

            sessionGeneration++;
            reconnectUserInitiated = false;
            clearSessionLocked();
            clearActivePairingLocked();

            if (prev == ConnState.MANUALLY_DISCONNECTED
                    || prev == ConnState.AUTH_FAILED
                    || prev == ConnState.DISCONNECTED) {
                next = prev;
            } else {
                next = ConnState.PAUSED;
                connState = next;
            }
        }
        if (listener != null) {
            listener.onRumble(0, 0);
            notifyStateIfChanged(prev, next, "Paused");
        }
    }

    public void resumeSession() {
        ConnState notifySt = null;
        String notifyMsg = null;

        synchronized (stateLock) {
            if (!running.get()) return;
            if (!paused.get() && connState != ConnState.PAUSED) return;
            paused.set(false);
            reconnectUserInitiated = false;

            if (deviceForgotten || connState == ConnState.AUTH_FAILED) {
                connState = ConnState.AUTH_FAILED;
                return;
            }
            if (manuallyDisconnected.get() || connState == ConnState.MANUALLY_DISCONNECTED) {
                connState = ConnState.MANUALLY_DISCONNECTED;
                return;
            }

            scheduler.clearGameplay();
            if (deviceKey != null) {
                connState = ConnState.RECONNECTING;
                reconnectBackoffNs = INITIAL_RECONNECT_BACKOFF_NS;
                lastReconnectAttemptNs = clock.nanoTime();
                hasLastReconnectAttempt = true;
                ConnState err = initiatePairingLocked(ProtocolV11.PAIR_MODE_RECONNECT, deviceKey);
                if (err != null) {
                    notifySt = err;
                    notifyMsg = "Pairing credentials missing — scan a fresh QR code";
                } else {
                    notifySt = ConnState.RECONNECTING;
                    notifyMsg = "Reconnecting...";
                }
            } else if (initialConfig.pairMode != ProtocolV11.PAIR_MODE_RECONNECT
                    && initialConfig.secretKey != null && !hasPairedOnce) {
                connState = ConnState.PAIRING;
                ConnState err = initiatePairingLocked(initialConfig.pairMode, initialConfig.secretKey);
                if (err != null) {
                    notifySt = err;
                    notifyMsg = "Pairing credentials missing — scan a fresh QR code";
                } else {
                    notifySt = ConnState.PAIRING;
                    notifyMsg = "Connecting to " + initialConfig.host + "...";
                }
            } else {
                connState = ConnState.AUTH_FAILED;
                notifySt = ConnState.AUTH_FAILED;
                notifyMsg = "Pairing credentials missing — scan a fresh QR code";
            }
        }
        if (notifySt != null) {
            notifyState(notifySt, notifyMsg);
        }
    }

    public void manualReconnect() {
        ConnState notifySt = null;
        String notifyMsg = null;

        synchronized (stateLock) {
            if (!running.get() || deviceKey == null || deviceForgotten) return;
            manuallyDisconnected.set(false);
            paused.set(false);
            reconnectUserInitiated = true;
            scheduler.clearGameplay();
            reconnectBackoffNs = INITIAL_RECONNECT_BACKOFF_NS;
            lastReconnectAttemptNs = clock.nanoTime();
            hasLastReconnectAttempt = true;
            connState = ConnState.RECONNECTING;
            ConnState err = initiatePairingLocked(ProtocolV11.PAIR_MODE_RECONNECT, deviceKey);
            if (err != null) {
                notifySt = err;
                notifyMsg = "Pairing credentials missing — scan a fresh QR code";
            } else {
                notifySt = ConnState.RECONNECTING;
                notifyMsg = "Reconnecting...";
            }
        }
        if (notifySt != null) {
            notifyState(notifySt, notifyMsg);
        }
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
        byte[] sKey;
        long sid;
        DatagramSocket s;
        InetAddress a;
        synchronized (stateLock) {
            sKey = sessionKey;
            sid = sessionId;
            sessionGeneration++;
            reconnectUserInitiated = false;
            clearSessionLocked();
            clearActivePairingLocked();
            scheduler.clearGameplay();
            connState = ConnState.DISCONNECTED;
        }
        s = socket;
        a = targetAddr;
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

    // --- Package-private deterministic test hooks ---
    void handleIncomingForTest(byte[] buf, int len) {
        handleIncoming(buf, len);
    }

    Object pollScheduledForTest(long timeoutMs) throws InterruptedException {
        return scheduler.poll(timeoutMs);
    }

    byte[] maybeBuildPeriodicSnapshotForTest() {
        return buildPeriodicSnapshotIfDue(new byte[ProtocolV11.INPUT_REPORT_LEN]);
    }

    void tickMaintenanceForTest() {
        tickMaintenanceOnce();
    }

    long getSessionIdForTest() {
        synchronized (stateLock) { return sessionId; }
    }

    boolean hasSessionKeyForTest() {
        synchronized (stateLock) { return sessionKey != null; }
    }

    long getSessionGenerationForTest() {
        synchronized (stateLock) { return sessionGeneration; }
    }

    byte[] getActiveClientNonceForTest() {
        synchronized (stateLock) {
            return activeClientNonce == null ? null : Arrays.copyOf(activeClientNonce, activeClientNonce.length);
        }
    }

    byte[] getDeviceKeyForTest() {
        synchronized (stateLock) {
            return deviceKey == null ? null : Arrays.copyOf(deviceKey, deviceKey.length);
        }
    }

    TxScheduler.OutFrame currentSnapshotForTest() {
        return scheduler.currentSnapshot();
    }
}
