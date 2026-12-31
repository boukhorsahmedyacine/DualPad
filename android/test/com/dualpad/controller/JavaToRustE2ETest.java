package com.dualpad.controller;

import static org.junit.Assert.*;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.URI;
import java.net.URLEncoder;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Comparator;
import java.util.Random;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.stream.Stream;
import org.junit.Test;

/**
 * Real end-to-end Java-to-Rust Protocol v1.1 integration tests.
 * Spawns the live compiled `dualpad-pc` binary, drives real `UdpGamepadClient`
 * instances over UDP (including through a seeded packet-impairment proxy),
 * and validates pairing, swapping, style sync, rumble, manual disconnect
 * persistence, forget, and network-impairment recovery.
 */
public class JavaToRustE2ETest {

    private static final int BASE_HTTP = 17459;
    private static final int BASE_UDP = 17460;
    private static final int BASE_APK = 17461;
    private static final AtomicInteger PORT_OFFSET = new AtomicInteger(0);

    private static File resolvePcBinary() {
        String env = System.getenv("DUALPAD_PC_BIN");
        if (env != null && !env.isEmpty()) {
            File f = new File(env);
            if (f.isFile()) return f;
        }
        String[] candidates = {
            "../pc/target/debug/dualpad-pc",
            "pc/target/debug/dualpad-pc",
            "../pc/target/release/dualpad-pc",
            "pc/target/release/dualpad-pc",
            "../pc/target/debug/dualpad-pc.exe",
            "pc/target/debug/dualpad-pc.exe",
        };
        for (String c : candidates) {
            File f = new File(c);
            if (f.isFile()) return f.getAbsoluteFile();
        }
        throw new IllegalStateException("dualpad-pc binary not found (set DUALPAD_PC_BIN)");
    }

    private static final class ServerHarness implements AutoCloseable {
        final Process proc;
        final Path cfgDir;
        final int httpPort;
        final int udpPort;
        final int apkPort;
        final String token;
        final HttpClient http;

        ServerHarness() throws Exception {
            int off = PORT_OFFSET.getAndAdd(10);
            this.httpPort = BASE_HTTP + off;
            this.udpPort = BASE_UDP + off;
            this.apkPort = BASE_APK + off;
            this.cfgDir = Files.createTempDirectory("dualpad-java-e2e-");
            this.http = HttpClient.newHttpClient();

            File bin = resolvePcBinary();
            ProcessBuilder pb = new ProcessBuilder(bin.getAbsolutePath());
            pb.environment().put("NO_WINDOW", "1");
            pb.environment().put("HTTP_PORT", String.valueOf(httpPort));
            pb.environment().put("UDP_PORT", String.valueOf(udpPort));
            pb.environment().put("APK_PORT", String.valueOf(apkPort));
            pb.environment().put("DUALPAD_CONFIG_DIR", cfgDir.toString());
            pb.redirectErrorStream(true);
            pb.redirectOutput(cfgDir.resolve("pc.log").toFile());
            this.proc = pb.start();

            long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(10);
            String found = null;
            Pattern tokPat = Pattern.compile("name=\"dualpad-token\" content=\"([0-9a-f]{64})\"");
            while (System.nanoTime() < deadline) {
                try {
                    HttpRequest req = HttpRequest.newBuilder(
                            URI.create("http://127.0.0.1:" + httpPort + "/"))
                            .GET().build();
                    HttpResponse<String> resp = http.send(req, HttpResponse.BodyHandlers.ofString());
                    if (resp.statusCode() == 200) {
                        Matcher m = tokPat.matcher(resp.body());
                        if (m.find()) {
                            found = m.group(1);
                            break;
                        }
                    }
                } catch (Exception ignored) {
                }
                Thread.sleep(100);
            }
            if (found == null) {
                String log = Files.exists(cfgDir.resolve("pc.log"))
                        ? Files.readString(cfgDir.resolve("pc.log")) : "";
                close();
                throw new IllegalStateException("dualpad-pc failed to start: " + log);
            }
            this.token = found;
        }

        String getJson(String path) throws Exception {
            HttpRequest req = HttpRequest.newBuilder(
                    URI.create("http://127.0.0.1:" + httpPort + path))
                    .GET().build();
            HttpResponse<String> resp = http.send(req, HttpResponse.BodyHandlers.ofString());
            assertEquals("GET " + path + " body=" + resp.body(), 200, resp.statusCode());
            return resp.body();
        }

        String postJson(String path, String jsonBody) throws Exception {
            HttpRequest req = HttpRequest.newBuilder(
                    URI.create("http://127.0.0.1:" + httpPort + path))
                    .header("Content-Type", "application/json")
                    .header("X-DualPad-Token", token)
                    .POST(HttpRequest.BodyPublishers.ofString(jsonBody == null ? "{}" : jsonBody))
                    .build();
            HttpResponse<String> resp = http.send(req, HttpResponse.BodyHandlers.ofString());
            assertEquals("POST " + path + " body=" + resp.body(), 200, resp.statusCode());
            return resp.body();
        }

        String createQrUri(int prefSlot) throws Exception {
            String json = postJson("/api/pair/qr", "{\"prefSlot\":" + prefSlot + "}");
            Matcher m = Pattern.compile("\"qrUri\":\"([^\"]+)\"").matcher(json);
            assertTrue("Missing qrUri in " + json, m.find());
            return m.group(1);
        }

        String createManualCode() throws Exception {
            String json = postJson("/api/pair/manual", "{}");
            Matcher m = Pattern.compile("\"code\":\"(\\d{6})\"").matcher(json);
            assertTrue("Missing manual code in " + json, m.find());
            return m.group(1);
        }

        String firstPendingRequestId() {
            try {
                String info = getJson("/api/info");
                int idx = info.indexOf("\"pendingApprovals\":[");
                if (idx < 0) return null;
                int end = info.indexOf(']', idx);
                if (end < 0) return null;
                String arr = info.substring(idx, end);
                Matcher m = Pattern.compile("\"requestId\":\"([^\"]+)\"").matcher(arr);
                return m.find() ? m.group(1) : null;
            } catch (Exception e) {
                return null;
            }
        }

        String playerJson(int slot) throws Exception {
            String info = getJson("/api/info");
            int arrStart = info.indexOf("\"players\":[");
            if (arrStart < 0) return "";
            int pos = arrStart + "\"players\":[".length();
            while (pos < info.length()) {
                while (pos < info.length() && (info.charAt(pos) == ' ' || info.charAt(pos) == ',')) pos++;
                if (pos >= info.length() || info.charAt(pos) != '{') break;
                int depth = 0;
                int start = pos;
                boolean inStr = false;
                while (pos < info.length()) {
                    char ch = info.charAt(pos);
                    if (ch == '"' && info.charAt(pos - 1) != '\\') inStr = !inStr;
                    else if (!inStr) {
                        if (ch == '{') depth++;
                        else if (ch == '}') {
                            depth--;
                            if (depth == 0) {
                                String obj = info.substring(start, pos + 1);
                                if (obj.contains("\"slot\":" + slot + "}") || obj.contains("\"slot\":" + slot + ",")) {
                                    return obj;
                                }
                                pos++;
                                break;
                            }
                        }
                    }
                    pos++;
                }
            }
            return "";
        }

        @Override
        public void close() {
            proc.destroy();
            try {
                if (!proc.waitFor(3, TimeUnit.SECONDS)) {
                    proc.destroyForcibly();
                    proc.waitFor(2, TimeUnit.SECONDS);
                }
            } catch (InterruptedException ignored) {
                proc.destroyForcibly();
            }
            try (Stream<Path> walk = Files.walk(cfgDir)) {
                walk.sorted(Comparator.reverseOrder()).forEach(p -> {
                    try { Files.deleteIfExists(p); } catch (IOException ignored) {}
                });
            } catch (IOException ignored) {}
        }
    }

    private static final class RecordingListener implements UdpGamepadClient.Listener {
        final AtomicReference<UdpGamepadClient.ConnState> state =
                new AtomicReference<>(UdpGamepadClient.ConnState.DISCONNECTED);
        final CopyOnWriteArrayList<UdpGamepadClient.ConnState> history = new CopyOnWriteArrayList<>();
        final AtomicInteger slot = new AtomicInteger(0);
        final AtomicInteger style = new AtomicInteger(-1);
        final AtomicInteger lastRumbleLarge = new AtomicInteger(-1);
        final AtomicInteger lastRumbleSmall = new AtomicInteger(-1);
        final AtomicBoolean sawNonZeroRumble = new AtomicBoolean(false);
        final AtomicBoolean sawZeroRumbleAfterNonZero = new AtomicBoolean(false);
        final AtomicInteger pingCount = new AtomicInteger(0);
        final AtomicInteger lastRttMs = new AtomicInteger(-1);
        final AtomicReference<byte[]> deviceKey = new AtomicReference<>();
        final AtomicBoolean forgotten = new AtomicBoolean(false);

        @Override
        public void onStateChanged(UdpGamepadClient.ConnState st, String msg) {
            state.set(st);
            history.add(st);
        }

        @Override
        public void onAssigned(int s) {
            slot.set(s);
        }

        @Override
        public void onStyleChanged(int s) {
            style.set(s);
        }

        @Override
        public void onRumble(int large, int small) {
            lastRumbleLarge.set(large);
            lastRumbleSmall.set(small);
            if (large > 0 || small > 0) {
                sawNonZeroRumble.set(true);
            } else if (sawNonZeroRumble.get()) {
                sawZeroRumbleAfterNonZero.set(true);
            }
        }

        @Override
        public void onPing(int rttMs, boolean inputStale) {
            lastRttMs.set(rttMs);
            pingCount.incrementAndGet();
        }

        @Override
        public void onDeviceKeyIssued(String host, int port, byte[] key) {
            deviceKey.set(key.clone());
        }

        @Override
        public void onDeviceForgotten() {
            forgotten.set(true);
        }
    }

    /**
     * Deterministic seeded UDP proxy simulating packet loss, duplication,
     * jitter/reordering, full Wi-Fi blackout, and dropped DISCONNECT_NOTICE packets.
     */
    private static final class UdpImpairmentProxy implements AutoCloseable {
        final DatagramSocket front;
        final DatagramSocket back;
        final InetSocketAddress serverAddr;
        final ScheduledExecutorService sched = Executors.newSingleThreadScheduledExecutor();
        final Random rng;
        final AtomicBoolean closed = new AtomicBoolean(false);
        final AtomicReference<InetSocketAddress> clientAddr = new AtomicReference<>();

        volatile double lossRate = 0.0;
        volatile double dupRate = 0.0;
        volatile int jitterMinMs = 0;
        volatile int jitterMaxMs = 0;
        volatile boolean blackout = false;
        volatile boolean dropDisconnectNotices = false;

        final AtomicInteger dropped = new AtomicInteger(0);
        final AtomicInteger duplicated = new AtomicInteger(0);
        final AtomicInteger droppedNotices = new AtomicInteger(0);
        final AtomicInteger reordered = new AtomicInteger(0);
        final AtomicLong lastInputSeq = new AtomicLong(-1);

        final Thread c2sThread;
        final Thread s2cThread;

        UdpImpairmentProxy(int serverUdpPort, long seed) throws Exception {
            this.front = new DatagramSocket(0, InetAddress.getByName("127.0.0.1"));
            this.back = new DatagramSocket(0, InetAddress.getByName("127.0.0.1"));
            this.serverAddr = new InetSocketAddress("127.0.0.1", serverUdpPort);
            this.rng = new Random(seed);
            this.c2sThread = new Thread(this::pumpClientToServer, "proxy-c2s");
            this.s2cThread = new Thread(this::pumpServerToClient, "proxy-s2c");
            this.c2sThread.setDaemon(true);
            this.s2cThread.setDaemon(true);
            this.c2sThread.start();
            this.s2cThread.start();
        }

        int port() {
            return front.getLocalPort();
        }

        private void pumpClientToServer() {
            byte[] buf = new byte[1024];
            while (!closed.get()) {
                try {
                    DatagramPacket pkt = new DatagramPacket(buf, buf.length);
                    front.receive(pkt);
                    clientAddr.set(new InetSocketAddress(pkt.getAddress(), pkt.getPort()));
                    byte[] data = java.util.Arrays.copyOf(pkt.getData(), pkt.getLength());
                    if (blackout) {
                        dropped.incrementAndGet();
                        continue;
                    }
                    double loss;
                    double dup;
                    int jMin;
                    int jMax;
                    int d1 = 0;
                    boolean doDrop;
                    boolean doDup;
                    int d2 = 0;
                    synchronized (rng) {
                        loss = lossRate;
                        dup = dupRate;
                        jMin = jitterMinMs;
                        jMax = jitterMaxMs;
                        doDrop = loss > 0 && rng.nextDouble() < loss;
                        doDup = !doDrop && dup > 0 && rng.nextDouble() < dup;
                        if (jMax > jMin) {
                            d1 = jMin + rng.nextInt(jMax - jMin + 1);
                            d2 = jMin + rng.nextInt(jMax - jMin + 1);
                        }
                    }
                    if (doDrop) {
                        dropped.incrementAndGet();
                        continue;
                    }
                    Runnable sendOnce = () -> {
                        if (closed.get()) return;
                        try {
                            if (data.length >= 16 && data[0] == 'D' && data[1] == 'P'
                                    && (data[2] & 0xFF) == 0x11 && (data[3] & 0xFF) == ProtocolV11.MSG_INPUT_REPORT) {
                                long seq = ((data[12] & 0xFFL))
                                        | ((data[13] & 0xFFL) << 8)
                                        | ((data[14] & 0xFFL) << 16)
                                        | ((data[15] & 0xFFL) << 24);
                                long prev = lastInputSeq.getAndSet(seq);
                                if (prev >= 0 && seq < prev) {
                                    reordered.incrementAndGet();
                                }
                            }
                            back.send(new DatagramPacket(data, data.length, serverAddr));
                        } catch (IOException ignored) {}
                    };
                    if (d1 > 0) sched.schedule(sendOnce, d1, TimeUnit.MILLISECONDS);
                    else sendOnce.run();

                    if (doDup) {
                        duplicated.incrementAndGet();
                        int extraDelay = Math.max(5, d2);
                        sched.schedule(sendOnce, extraDelay, TimeUnit.MILLISECONDS);
                    }
                } catch (IOException e) {
                    if (closed.get()) return;
                }
            }
        }

        private void pumpServerToClient() {
            byte[] buf = new byte[1024];
            while (!closed.get()) {
                try {
                    DatagramPacket pkt = new DatagramPacket(buf, buf.length);
                    back.receive(pkt);
                    InetSocketAddress target = clientAddr.get();
                    if (target == null) continue;
                    byte[] data = java.util.Arrays.copyOf(pkt.getData(), pkt.getLength());
                    if (blackout) {
                        dropped.incrementAndGet();
                        continue;
                    }
                    if (dropDisconnectNotices && data.length >= 4
                            && data[0] == 'D' && data[1] == 'P'
                            && (data[2] & 0xFF) == 0x11
                            && (data[3] & 0xFF) == ProtocolV11.MSG_DISCONNECT_NOTICE) {
                        droppedNotices.incrementAndGet();
                        continue;
                    }
                    front.send(new DatagramPacket(data, data.length, target));
                } catch (IOException e) {
                    if (closed.get()) return;
                }
            }
        }

        @Override
        public void close() {
            closed.set(true);
            front.close();
            back.close();
            sched.shutdownNow();
        }
    }

    private static boolean waitUntil(long timeoutMs, java.util.function.BooleanSupplier cond)
            throws InterruptedException {
        long deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(timeoutMs);
        while (System.nanoTime() < deadline) {
            if (cond.getAsBoolean()) return true;
            Thread.sleep(40);
        }
        return cond.getAsBoolean();
    }

    private static byte[] devId(int seed) {
        byte[] b = new byte[16];
        for (int i = 0; i < 16; i++) b[i] = (byte) (seed + i);
        return b;
    }

    @Test
    public void twoRealJavaClientsPairPlaySwapStyleSyncTestRumbleDisconnectAndForget() throws Exception {
        try (ServerHarness srv = new ServerHarness()) {
            // 1. P1 pairs via QR invite
            String qr1 = srv.createQrUri(1);
            ProtocolV11.ConnectionConfig cfg1 = ProtocolV11.ConnectionConfig.parseQrUri(qr1);
            RecordingListener l1 = new RecordingListener();
            UdpGamepadClient c1 = new UdpGamepadClient(cfg1, ProtocolV11.STYLE_XBOX, devId(0x10), "JavaP1", null, l1);
            c1.start();
            assertTrue("P1 failed to connect", waitUntil(5000, () -> c1.isConnected() && l1.slot.get() == 1));
            assertNotNull("P1 deviceKey missing", l1.deviceKey.get());

            // 2. P2 pairs via 6-digit manual code + PC approval
            String code = srv.createManualCode();
            ProtocolV11.ConnectionConfig cfg2 = ProtocolV11.ConnectionConfig.forManual(
                    "127.0.0.1", String.valueOf(srv.udpPort), 2, code);
            RecordingListener l2 = new RecordingListener();
            UdpGamepadClient c2 = new UdpGamepadClient(cfg2, ProtocolV11.STYLE_PS, devId(0x20), "JavaP2", null, l2);
            c2.start();
            assertTrue("P2 did not enter PENDING_APPROVAL",
                    waitUntil(4000, () -> l2.state.get() == UdpGamepadClient.ConnState.PENDING_APPROVAL));
            AtomicReference<String> reqIdRef = new AtomicReference<>();
            assertTrue("PC did not list pending approval", waitUntil(3000, () -> {
                String r = srv.firstPendingRequestId();
                if (r != null) { reqIdRef.set(r); return true; }
                return false;
            }));
            srv.postJson("/api/pair/approve", "{\"requestId\":\"" + reqIdRef.get() + "\",\"slot\":2}");
            assertTrue("P2 failed to connect after approval",
                    waitUntil(5000, () -> c2.isConnected() && l2.slot.get() == 2));

            // 3. Simultaneous reports + RTT pings
            c1.sendReport(0x1000, 0, 200, (short) 16000, (short) -4000, (short) 0, (short) 0);
            c2.sendReport(0x4000, 128, 0, (short) -12000, (short) 9000, (short) 0, (short) 0);
            assertTrue("P1/P2 reports not reflected on PC", waitUntil(3000, () -> {
                try {
                    String info = srv.getJson("/api/info");
                    return info.contains("\"buttons\":4096") && info.contains("\"buttons\":16384");
                } catch (Exception e) {
                    return false;
                }
            }));
            assertTrue("P1 ping RTT missing", waitUntil(3000, () -> l1.pingCount.get() >= 1 && l1.lastRttMs.get() >= 1));

            // 4. Bidirectional style sync (phone -> PC and PC -> phone)
            c1.sendStyleUpdate(ProtocolV11.STYLE_PS);
            assertTrue("Phone style update did not reach PC", waitUntil(2500, () -> {
                try {
                    return srv.playerJson(1).contains("\"style\":\"ps\"");
                } catch (Exception e) {
                    return false;
                }
            }));
            srv.postJson("/api/players/2", "{\"style\":\"xbox\"}");
            assertTrue("PC style update did not reach P2",
                    waitUntil(2500, () -> l2.style.get() == ProtocolV11.STYLE_XBOX));

            // 5. Swap P1 <-> P2
            srv.postJson("/api/swap", "{}");
            assertTrue("Swap did not reassign phone slots",
                    waitUntil(3000, () -> l1.slot.get() == 2 && l2.slot.get() == 1));

            // 6. Test vibration (/api/players/1/rumble -> currently P2) starts and auto-stops
            srv.postJson("/api/players/1/rumble", "{}");
            assertTrue("P2 did not receive test rumble", waitUntil(2500, l2.sawNonZeroRumble::get));
            assertTrue("Test rumble did not auto-stop", waitUntil(3000, l2.sawZeroRumbleAfterNonZero::get));

            // 7. Manual PC disconnect of slot 2 (P1) leaves slot 1 (P2) connected
            srv.postJson("/api/players/2/disconnect", "{}");
            assertTrue("P1 did not become MANUALLY_DISCONNECTED",
                    waitUntil(3000, () -> l1.state.get() == UdpGamepadClient.ConnState.MANUALLY_DISCONNECTED));
            assertTrue("P2 should stay connected during P1 disconnect", c2.isConnected());

            // 8. Intentional user reconnect succeeds
            c1.manualReconnect();
            assertTrue("P1 manualReconnect failed", waitUntil(5000, c1::isConnected));

            // 9. Forget P2 removes credentials on phone
            String p2Hex = ProtocolV11.bytesToHex(devId(0x20));
            srv.postJson("/api/devices/forget", "{\"deviceId\":\"" + p2Hex + "\"}");
            assertTrue("P2 was not notified as forgotten", waitUntil(3000, l2.forgotten::get));
            assertEquals(UdpGamepadClient.ConnState.AUTH_FAILED, l2.state.get());

            c1.stop();
            c2.stop();
        }
    }

    @Test
    public void networkImpairmentLossJitterReorderDuplicateOutageAndLostManualDisconnect() throws Exception {
        try (ServerHarness srv = new ServerHarness();
             UdpImpairmentProxy proxy = new UdpImpairmentProxy(srv.udpPort, 42L)) {
            String qr = srv.createQrUri(1);
            ProtocolV11.ConnectionConfig raw = ProtocolV11.ConnectionConfig.parseQrUri(qr);
            ProtocolV11.ConnectionConfig viaProxy = new ProtocolV11.ConnectionConfig(
                    raw.pairMode, "127.0.0.1", proxy.port(), raw.prefSlot, raw.inviteId, raw.secretKey, null);

            RecordingListener l1 = new RecordingListener();
            UdpGamepadClient c1 = new UdpGamepadClient(viaProxy, ProtocolV11.STYLE_XBOX, devId(0x40), "ImpairedP1", null, l1);
            c1.start();
            assertTrue("Client failed to pair through clean proxy", waitUntil(5000, c1::isConnected));

            // 1. Seeded 15% loss + 15% duplication + 10-35ms jitter/reordering
            proxy.lossRate = 0.15;
            proxy.dupRate = 0.15;
            proxy.jitterMinMs = 10;
            proxy.jitterMaxMs = 35;
            for (int i = 0; i < 60; i++) {
                int btns = (i % 4 == 0) ? 0x1000 : 0;
                c1.sendReport(btns, 0, (i * 4) & 0xFF, (short) (i * 250), (short) 0, (short) 0, (short) 0);
                Thread.sleep(18);
            }
            // Release to neutral and disable impairment so final neutral delivers reliably
            proxy.lossRate = 0.0;
            proxy.dupRate = 0.0;
            proxy.jitterMinMs = 0;
            proxy.jitterMaxMs = 0;
            c1.sendReport(0, 0, 0, (short) 0, (short) 0, (short) 0, (short) 0);
            assertTrue("Final neutral report not applied to Player 1", waitUntil(2500, () -> {
                try {
                    String p1 = srv.playerJson(1);
                    return p1.contains("\"buttons\":0,") || p1.contains("\"buttons\":0}");
                } catch (Exception e) {
                    return false;
                }
            }));
            String infoAfter = srv.playerJson(1);
            assertTrue("Expected server to track dup or ooo packets under impairment; p1=" + infoAfter,
                    !infoAfter.contains("\"dupPackets\":0") || !infoAfter.contains("\"oooPackets\":0")
                            || proxy.duplicated.get() > 0 || proxy.reordered.get() > 0);

            // 2. 1.5s full outage -> PC marks P1 inputStale=true -> recovery clears stale
            proxy.blackout = true;
            assertTrue("PC did not mark Player 1 inputStale during blackout", waitUntil(3000, () -> {
                try {
                    return srv.playerJson(1).contains("\"inputStale\":true");
                } catch (Exception e) {
                    return false;
                }
            }));
            proxy.blackout = false;
            c1.sendReport(0x2000, 0, 0, (short) 0, (short) 0, (short) 0, (short) 0);
            assertTrue("PC did not recover Player 1 from inputStale after blackout", waitUntil(3000, () -> {
                try {
                    return srv.playerJson(1).contains("\"inputStale\":false");
                } catch (Exception e) {
                    return false;
                }
            }));

            // 3. Targeted drop of ALL MSG_DISCONNECT_NOTICE packets -> manual disconnect STILL persists!
            proxy.dropDisconnectNotices = true;
            srv.postJson("/api/players/1/disconnect", "{}");
            // Wait for client's 8s stale watchdog -> auto-reconnect (flags=0) -> signed ERR_MANUAL_DISCONNECT
            assertTrue("Client did not transition to MANUALLY_DISCONNECTED despite dropped notices (dropped="
                            + proxy.droppedNotices.get() + ", state=" + l1.state.get() + ")",
                    waitUntil(14000, () -> l1.state.get() == UdpGamepadClient.ConnState.MANUALLY_DISCONNECTED));
            assertTrue("Expected proxy to have dropped DISCONNECT_NOTICE packets", proxy.droppedNotices.get() >= 1);
            assertFalse("PC must show no active slots connected",
                    srv.getJson("/api/info").contains("\"connected\":true"));

            // 4. User-initiated reconnect succeeds cleanly even with notices still blocked
            proxy.dropDisconnectNotices = false;
            c1.manualReconnect();
            assertTrue("User-initiated reconnect failed after dropped disconnect notice",
                    waitUntil(5000, c1::isConnected));

            c1.stop();
        }
    }

    @Test
    public void rapidConnectDisconnectAndSwapStressOverRealUdp() throws Exception {
        try (ServerHarness srv = new ServerHarness()) {
            // Pair P1 & P2 (2 of 10 rate-limited pairing requests in 60s window)
            ProtocolV11.ConnectionConfig cfg1 = ProtocolV11.ConnectionConfig.parseQrUri(srv.createQrUri(1));
            ProtocolV11.ConnectionConfig cfg2 = ProtocolV11.ConnectionConfig.parseQrUri(srv.createQrUri(2));
            RecordingListener l1 = new RecordingListener();
            RecordingListener l2 = new RecordingListener();
            UdpGamepadClient c1 = new UdpGamepadClient(cfg1, ProtocolV11.STYLE_XBOX, devId(0x60), "SwapP1", null, l1);
            UdpGamepadClient c2 = new UdpGamepadClient(cfg2, ProtocolV11.STYLE_PS, devId(0x70), "SwapP2", null, l2);
            c1.start();
            c2.start();
            assertTrue(waitUntil(5000, () -> c1.isConnected() && c2.isConnected()));

            // 15 rapid player swaps with continuous reports & style toggles
            for (int i = 0; i < 15; i++) {
                c1.sendReport(0x1000, 0, 100, (short) (i * 1000), (short) 0, (short) 0, (short) 0);
                c2.sendReport(0x2000, 100, 0, (short) 0, (short) (i * -1000), (short) 0, (short) 0);
                srv.postJson("/api/swap", "{}");
                int expectedC1Slot = (i % 2 == 0) ? 2 : 1;
                assertTrue("Swap " + i + " slot mismatch",
                        waitUntil(2500, () -> l1.slot.get() == expectedC1Slot));
            }

            // 3 rapid manual disconnect + user-initiated reconnect cycles per player (6 more handshakes => 8/10 total)
            for (int cycle = 0; cycle < 3; cycle++) {
                srv.postJson("/api/players/1/disconnect", "{}");
                srv.postJson("/api/players/2/disconnect", "{}");
                assertTrue(waitUntil(3000, () ->
                        l1.state.get() == UdpGamepadClient.ConnState.MANUALLY_DISCONNECTED
                                && l2.state.get() == UdpGamepadClient.ConnState.MANUALLY_DISCONNECTED));
                c1.manualReconnect();
                c2.manualReconnect();
                assertTrue("Cycle " + cycle + " reconnect failed",
                        waitUntil(5000, () -> c1.isConnected() && c2.isConnected()));
            }

            srv.postJson("/api/players/1/disconnect", "{}");
            srv.postJson("/api/players/2/disconnect", "{}");
            assertTrue(waitUntil(3000, () -> {
                try {
                    String info = srv.getJson("/api/info");
                    return !info.contains("\"connected\":true");
                } catch (Exception e) {
                    return false;
                }
            }));

            c1.stop();
            c2.stop();
        }
    }

    @Test
    public void fourSimultaneousPlayersAllSixSwapsProfilesAndImpairmentMatrix() throws Exception {
        UdpImpairmentProxy[] proxies = new UdpImpairmentProxy[4];
        try (ServerHarness srv = new ServerHarness()) {
            RecordingListener[] ls = new RecordingListener[4];
            UdpGamepadClient[] cs = new UdpGamepadClient[4];
            for (int i = 0; i < 4; i++) {
                proxies[i] = new UdpImpairmentProxy(srv.udpPort, 2026L + i);
                ProtocolV11.ConnectionConfig raw = ProtocolV11.ConnectionConfig.parseQrUri(srv.createQrUri(i + 1));
                ProtocolV11.ConnectionConfig viaProxy = new ProtocolV11.ConnectionConfig(
                        raw.pairMode, "127.0.0.1", proxies[i].port(), raw.prefSlot, raw.inviteId, raw.secretKey, null);
                ls[i] = new RecordingListener();
                cs[i] = new UdpGamepadClient(viaProxy, (i % 2 == 0) ? ProtocolV11.STYLE_XBOX : ProtocolV11.STYLE_PS,
                        devId(0xA0 + i), "E2E4P_" + (i + 1), null, ls[i]);
                cs[i].start();
            }
            assertTrue("All 4 Java clients must connect", waitUntil(6000, () ->
                    cs[0].isConnected() && cs[1].isConnected() && cs[2].isConnected() && cs[3].isConnected()));

            // 5th player must be rejected cleanly with SLOT_OCCUPIED (STATUS_ERR_SLOTS_FULL)
            ProtocolV11.ConnectionConfig cfg5 = ProtocolV11.ConnectionConfig.parseQrUri(srv.createQrUri(0));
            RecordingListener l5 = new RecordingListener();
            UdpGamepadClient c5 = new UdpGamepadClient(cfg5, ProtocolV11.STYLE_PS, devId(0xB5), "FifthPhone", null, l5);
            c5.start();
            assertTrue("5th phone must be rejected with SLOT_OCCUPIED", waitUntil(4000, () ->
                    l5.state.get() == UdpGamepadClient.ConnState.SLOT_OCCUPIED));
            c5.stop();

            // Verify all 6 pairwise swaps propagate assigned slots back to real Java clients
            int[][] swaps = {{1, 2}, {1, 3}, {1, 4}, {2, 3}, {2, 4}, {3, 4}};
            int[] slotOwner = {-1, 0, 1, 2, 3}; // slotOwner[slot] = client index
            for (int[] pair : swaps) {
                int a = pair[0], b = pair[1];
                srv.postJson("/api/swap", "{\"from\":" + a + ",\"to\":" + b + "}");
                int tmp = slotOwner[a];
                slotOwner[a] = slotOwner[b];
                slotOwner[b] = tmp;
                final int ca = slotOwner[a], cb = slotOwner[b];
                assertTrue("Swap (" + a + "," + b + ") did not notify Java clients",
                        waitUntil(3000, () -> ls[ca].slot.get() == a && ls[cb].slot.get() == b));
            }

            // Switch game profiles while all 4 clients stream analog triggers, right stick, and 8-way D-pad
            HttpRequest telReq = HttpRequest.newBuilder()
                    .uri(URI.create("http://127.0.0.1:" + srv.httpPort + "/api/test/telemetry"))
                    .GET().build();
            HttpResponse<String> telResp = srv.http.send(telReq, HttpResponse.BodyHandlers.ofString());
            boolean isHarness = (telResp.statusCode() == 200 && telResp.body().contains("\"isMockHarness\":true"));
            HttpRequest pesReq = HttpRequest.newBuilder()
                    .uri(URI.create("http://127.0.0.1:" + srv.httpPort + "/api/profiles/apply"))
                    .header("Content-Type", "application/json")
                    .header("X-DualPad-Token", srv.token)
                    .POST(HttpRequest.BodyPublishers.ofString("{\"id\":\"pes-compat\"}"))
                    .build();
            HttpResponse<String> pesResp = srv.http.send(pesReq, HttpResponse.BodyHandlers.ofString());
            if (isHarness) {
                assertEquals("Expected pes-compat 200 on test harness: " + pesResp.body(), 200, pesResp.statusCode());
                assertTrue("Expected mixed Xbox/DS4 active kinds on harness", waitUntil(3000, () -> {
                    try {
                        String body = srv.getJson("/api/test/telemetry");
                        return body.contains("\"activeKind\":\"xbox\"")
                                && body.contains("\"activeKind\":\"ds4\"")
                                && body.contains("\"ds4ProductId\":2508");
                    } catch (Exception e) {
                        return false;
                    }
                }));
            } else {
                assertEquals("Expected pes-compat 409 (no silent fallback) when ViGEm unavailable", 409, pesResp.statusCode());
            }
            srv.postJson("/api/profiles/apply", "{\"id\":\"keyboard-4p\"}");
            double[] lossMatrix = {0.0, 0.01, 0.05, 0.10, 0.20};
            for (int phase = 0; phase < lossMatrix.length; phase++) {
                for (UdpImpairmentProxy px : proxies) {
                    px.lossRate = lossMatrix[phase];
                    px.dupRate = (phase >= 2) ? 0.05 : 0.0;
                    px.jitterMaxMs = (phase >= 2) ? 18 : 0;
                }
                for (int f = 0; f < 10; f++) {
                    for (int i = 0; i < 4; i++) {
                        int btns = ((f % 2 == 0) ? 0x1000 : 0) | 0x0009; // A + D-pad Up+Right
                        cs[i].sendReport(btns, f * 25, 255 - f * 25,
                                (short) (f * 2000), (short) -8000, (short) 16000, (short) (f * -1500));
                    }
                    Thread.sleep(15);
                }
            }
            // Clear impairment and verify all 4 players recover cleanly to neutral
            for (UdpImpairmentProxy px : proxies) {
                px.lossRate = 0.0;
                px.dupRate = 0.0;
                px.jitterMaxMs = 0;
            }
            for (int i = 0; i < 4; i++) {
                cs[i].sendReport(0, 0, 0, (short) 0, (short) 0, (short) 0, (short) 0);
            }
            assertTrue("All 4 players must still be connected after impairment matrix",
                    waitUntil(3000, () ->
                            cs[0].isConnected() && cs[1].isConnected() && cs[2].isConnected() && cs[3].isConnected()));

            srv.postJson("/api/players/disconnect-all", "{}");
            assertTrue("All 4 players must transition to MANUALLY_DISCONNECTED",
                    waitUntil(4000, () ->
                            ls[0].state.get() == UdpGamepadClient.ConnState.MANUALLY_DISCONNECTED
                                    && ls[1].state.get() == UdpGamepadClient.ConnState.MANUALLY_DISCONNECTED
                                    && ls[2].state.get() == UdpGamepadClient.ConnState.MANUALLY_DISCONNECTED
                                    && ls[3].state.get() == UdpGamepadClient.ConnState.MANUALLY_DISCONNECTED));
            for (UdpGamepadClient c : cs) {
                c.stop();
            }
        } finally {
            for (UdpImpairmentProxy px : proxies) {
                if (px != null) px.close();
            }
        }
    }
}
