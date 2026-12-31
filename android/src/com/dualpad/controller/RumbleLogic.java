package com.dualpad.controller;

/**
 * Pure-Java sustained game rumble state machine with injectable monotonic clock.
 * Prevents unnecessary vibrator waveform restarts when periodic server refreshes repeat
 * the same intensity, while preserving the 4-second safety cutoff on lost updates.
 */
public final class RumbleLogic {

    public enum Action {
        NOOP,
        START_OR_UPDATE,
        REFRESH_TIMEOUT_ONLY,
        STOP
    }

    public static final long SAFETY_TIMEOUT_MS = 4000L;
    public static final long SAFETY_TIMEOUT_NS = 4_000_000_000L;

    private final TxScheduler.NanoClock clock;
    private boolean active = false;
    private int currentLarge = 0;
    private int currentSmall = 0;
    private int currentAmplitude = 0;
    private long deadlineNs = 0L;

    private int waveformStartCount = 0;
    private int refreshCount = 0;
    private int stopCount = 0;

    public RumbleLogic() {
        this(System::nanoTime);
    }

    public RumbleLogic(TxScheduler.NanoClock clock) {
        this.clock = clock != null ? clock : System::nanoTime;
    }

    public static int computeAmplitude(int largeMotor, int smallMotor) {
        int l = Math.max(0, Math.min(255, largeMotor));
        int s = Math.max(0, Math.min(255, smallMotor));
        int strength = Math.max(l, s);
        return strength <= 5 ? 0 : strength;
    }

    public synchronized Action onMotors(int largeMotor, int smallMotor) {
        long nowNs = clock.nanoTime();
        if (active && nowNs >= deadlineNs) {
            clearIdleLocked();
            stopCount++;
        }

        int l = Math.max(0, Math.min(255, largeMotor));
        int s = Math.max(0, Math.min(255, smallMotor));
        int amp = computeAmplitude(l, s);
        if (amp == 0) {
            if (!active) {
                return Action.NOOP;
            }
            clearIdleLocked();
            stopCount++;
            return Action.STOP;
        }

        deadlineNs = nowNs + SAFETY_TIMEOUT_NS;
        if (active && amp == currentAmplitude) {
            currentLarge = l;
            currentSmall = s;
            refreshCount++;
            return Action.REFRESH_TIMEOUT_ONLY;
        }

        active = true;
        currentLarge = l;
        currentSmall = s;
        currentAmplitude = amp;
        waveformStartCount++;
        return Action.START_OR_UPDATE;
    }

    public synchronized Action checkTimeout() {
        if (!active) {
            return Action.NOOP;
        }
        long nowNs = clock.nanoTime();
        if (nowNs >= deadlineNs) {
            clearIdleLocked();
            stopCount++;
            return Action.STOP;
        }
        return Action.NOOP;
    }

    public synchronized Action stop() {
        if (!active) {
            return Action.NOOP;
        }
        clearIdleLocked();
        stopCount++;
        return Action.STOP;
    }

    private void clearIdleLocked() {
        active = false;
        currentLarge = 0;
        currentSmall = 0;
        currentAmplitude = 0;
        deadlineNs = 0L;
    }

    public synchronized boolean isActive() {
        return active;
    }

    public synchronized int getCurrentAmplitude() {
        return currentAmplitude;
    }

    public synchronized int getCurrentLarge() {
        return currentLarge;
    }

    public synchronized int getCurrentSmall() {
        return currentSmall;
    }

    public synchronized int getWaveformStartCount() {
        return waveformStartCount;
    }

    public synchronized int getRefreshCount() {
        return refreshCount;
    }

    public synchronized int getStopCount() {
        return stopCount;
    }
}
