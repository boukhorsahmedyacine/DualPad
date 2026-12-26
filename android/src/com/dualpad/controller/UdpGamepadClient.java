package com.dualpad.controller;

import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Ultra-low-latency 16-byte binary UDP client for DualPad PC (port 3460).
 * All network I/O runs strictly on dedicated background TX/RX threads (never UI thread!).
 */
public class UdpGamepadClient {

    public interface Listener {
        void onAssigned(int slot, int styleByte);
        void onRumble(int largeMotor, int smallMotor);
        void onPing(int rttMs);
    }

    private final String host;
    private final int port;
    private volatile int requestedSlot;
    private final Listener listener;

    private volatile DatagramSocket socket;
    private volatile InetAddress address;
    private final AtomicBoolean running = new AtomicBoolean(false);
    private final LinkedBlockingQueue<byte[]> txQueue = new LinkedBlockingQueue<>(64);

    private Thread txThread;
    private Thread rxThread;
    private Thread pingThread;

    private volatile int pingSeq = 0;
    private volatile long lastPingSentMs = 0;

    public UdpGamepadClient(String host, int port, int requestedSlot, Listener listener) {
        this.host = host;
        this.port = port;
        this.requestedSlot = requestedSlot;
        this.listener = listener;
    }

    public void start() {
        if (!running.compareAndSet(false, true)) return;

        txThread = new Thread(() -> {
            try {
                address = InetAddress.getByName(host);
                socket = new DatagramSocket();
                socket.setSoTimeout(500);

                // Start RX thread once socket is ready
                startRxThread();
                enqueuePing();

                while (running.get()) {
                    byte[] pkt = txQueue.poll(150, TimeUnit.MILLISECONDS);
                    if (pkt != null && socket != null && !socket.isClosed()) {
                        try {
                            socket.send(new DatagramPacket(pkt, pkt.length, address, port));
                        } catch (Exception ignored) {
                        }
                    }
                }
            } catch (Exception ignored) {
            }
        }, "dualpad-udp-tx");
        txThread.setPriority(Thread.MAX_PRIORITY);
        txThread.start();

        pingThread = new Thread(() -> {
            while (running.get()) {
                try {
                    Thread.sleep(1500);
                    enqueuePing();
                } catch (InterruptedException ignored) {
                    break;
                }
            }
        }, "dualpad-udp-ping");
        pingThread.start();
    }

    private void startRxThread() {
        rxThread = new Thread(() -> {
            byte[] buf = new byte[32];
            DatagramPacket pkt = new DatagramPacket(buf, buf.length);
            while (running.get()) {
                DatagramSocket s = socket;
                if (s == null || s.isClosed()) break;
                try {
                    s.receive(pkt);
                    int len = pkt.getLength();
                    if (len >= 6 && buf[0] == 'D' && buf[1] == 'P') {
                        int type = buf[2] & 0xFF;
                        int slot = buf[3] & 0xFF;
                        if (type == 0x81 && len >= 7) {
                            int large = buf[4] & 0xFF;
                            int small = buf[5] & 0xFF;
                            int style = buf[6] & 0xFF;
                            if (listener != null) {
                                listener.onAssigned(slot, style);
                                if (large > 0 || small > 0) {
                                    listener.onRumble(large, small);
                                }
                            }
                        } else if (type == 0x82) {
                            if (listener != null) {
                                listener.onAssigned(slot, -1);
                                int rtt = (int) Math.max(1, System.currentTimeMillis() - lastPingSentMs);
                                listener.onPing(rtt);
                            }
                        }
                    }
                } catch (java.net.SocketTimeoutException ignored) {
                } catch (Exception ignored) {
                }
            }
        }, "dualpad-udp-rx");
        rxThread.start();
    }

    /** Safe to call from Android UI thread (never touches network synchronously). */
    public void sendReport(
            int buttons,
            int leftTrigger,
            int rightTrigger,
            short lx,
            short ly,
            short rx,
            short ry
    ) {
        if (!running.get()) return;
        byte[] data = new byte[16];
        ByteBuffer bb = ByteBuffer.wrap(data).order(ByteOrder.LITTLE_ENDIAN);
        bb.put((byte) 'D');
        bb.put((byte) 'P');
        bb.put((byte) 0x01);
        bb.put((byte) (requestedSlot & 0xFF));
        bb.putShort((short) (buttons & 0xFFFF));
        bb.put((byte) (leftTrigger & 0xFF));
        bb.put((byte) (rightTrigger & 0xFF));
        bb.putShort(lx);
        bb.putShort(ly);
        bb.putShort(rx);
        bb.putShort(ry);

        // If queue is full, drop oldest frame so latest input always wins
        if (!txQueue.offer(data)) {
            txQueue.poll();
            txQueue.offer(data);
        }
    }

    private void enqueuePing() {
        if (!running.get()) return;
        int seq = (++pingSeq) & 0xFFFF;
        lastPingSentMs = System.currentTimeMillis();
        byte[] data = new byte[]{
                'D', 'P', 0x02, (byte) (requestedSlot & 0xFF),
                (byte) (seq & 0xFF), (byte) ((seq >> 8) & 0xFF)
        };
        txQueue.offer(data);
    }

    public void stop() {
        if (!running.compareAndSet(true, false)) return;
        DatagramSocket s = socket;
        InetAddress a = address;
        if (pingThread != null) pingThread.interrupt();
        if (txThread != null) txThread.interrupt();
        new Thread(() -> {
            try {
                if (s != null && a != null && !s.isClosed()) {
                    byte[] bye = new byte[]{'D', 'P', 0x03, (byte) (requestedSlot & 0xFF)};
                    s.send(new DatagramPacket(bye, bye.length, a, port));
                    s.close();
                }
            } catch (Exception ignored) {
            }
        }).start();
    }
}
