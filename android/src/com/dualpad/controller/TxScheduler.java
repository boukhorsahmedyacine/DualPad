package com.dualpad.controller;

import java.util.ArrayDeque;
import java.util.Deque;

/**
 * Bounded low-latency outbound transmission scheduler:
 * - Priority slot for control/neutral/disconnect frames (never evicted by analog noise)
 * - Bounded FIFO for rapid digital button edge transitions (preserves quick taps)
 * - Single coalesced slot for latest analog stick/trigger movement
 */
public final class TxScheduler {

    public interface NanoClock {
        long nanoTime();
    }

    public static final class OutFrame {
        public final int buttons;
        public final int lt;
        public final int rt;
        public final short lx;
        public final short ly;
        public final short rx;
        public final short ry;
        public final int reportFlags;

        public OutFrame(int buttons, int lt, int rt, short lx, short ly, short rx, short ry, int reportFlags) {
            this.buttons = buttons;
            this.lt = lt;
            this.rt = rt;
            this.lx = lx;
            this.ly = ly;
            this.rx = rx;
            this.ry = ry;
            this.reportFlags = reportFlags;
        }

        public static OutFrame neutral() {
            return new OutFrame(0, 0, 0, (short) 0, (short) 0, (short) 0, (short) 0,
                    ProtocolV11.REPORT_FLAG_NEUTRAL);
        }
    }

    private final int maxDigitalEvents;
    private final NanoClock clock;
    private final Deque<byte[]> priorityQueue = new ArrayDeque<>(16);
    private final Deque<OutFrame> digitalQueue = new ArrayDeque<>(32);
    private OutFrame latestAnalog = null;
    private OutFrame lastQueued = OutFrame.neutral();

    public TxScheduler(int maxDigitalEvents) {
        this(maxDigitalEvents, System::nanoTime);
    }

    public TxScheduler(int maxDigitalEvents, NanoClock clock) {
        this.maxDigitalEvents = Math.max(4, maxDigitalEvents);
        this.clock = clock != null ? clock : System::nanoTime;
    }

    public synchronized void enqueuePriorityPacket(byte[] packet) {
        if (priorityQueue.size() >= 16) {
            priorityQueue.pollFirst();
        }
        priorityQueue.addLast(packet);
        notifyAll();
    }

    public synchronized void enqueueState(OutFrame frame, boolean forceDigital) {
        boolean digitalChanged = forceDigital
                || frame.buttons != lastQueued.buttons
                || (frame.lt > 0) != (lastQueued.lt > 0)
                || (frame.rt > 0) != (lastQueued.rt > 0);
        lastQueued = frame;
        if (digitalChanged) {
            if (digitalQueue.size() >= maxDigitalEvents) {
                digitalQueue.pollFirst();
            }
            digitalQueue.addLast(frame);
            // Clear stale older analog snapshot because this digital frame carries newer axes too.
            latestAnalog = null;
        } else {
            // Coalesce obsolete analog positions — latest always wins.
            latestAnalog = frame;
        }
        notifyAll();
    }

    public synchronized void clearGameplay() {
        digitalQueue.clear();
        latestAnalog = null;
        lastQueued = OutFrame.neutral();
    }

    public synchronized Object poll(long timeoutMs) throws InterruptedException {
        if (priorityQueue.isEmpty() && digitalQueue.isEmpty() && latestAnalog == null) {
            if (timeoutMs <= 0L) {
                return null;
            }
            long startNs = clock.nanoTime();
            long timeoutNs = timeoutMs * 1_000_000L;
            while (priorityQueue.isEmpty() && digitalQueue.isEmpty() && latestAnalog == null) {
                long elapsedNs = clock.nanoTime() - startNs;
                long remNs = timeoutNs - elapsedNs;
                if (remNs <= 0L) {
                    return null;
                }
                wait(remNs / 1_000_000L, (int) (remNs % 1_000_000L));
            }
        }
        if (!priorityQueue.isEmpty()) {
            return priorityQueue.pollFirst();
        }
        if (!digitalQueue.isEmpty()) {
            return digitalQueue.pollFirst();
        }
        OutFrame analog = latestAnalog;
        latestAnalog = null;
        return analog;
    }

    public synchronized OutFrame currentSnapshot() {
        return lastQueued;
    }
}
