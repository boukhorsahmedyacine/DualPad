package com.dualpad.controller;

import java.util.Arrays;

/**
 * Pure Java 11 HOLD / TOGGLE / TURBO button state machine with configurable turbo rates
 * (5, 8, 10, 12, 15 Hz) and injected monotonic clock for deterministic unit testing.
 */
public final class ButtonModeLogic {
    public static final int MODE_HOLD = 0;
    public static final int MODE_TOGGLE = 1;
    public static final int MODE_TURBO = 2;

    public static final int[] SUPPORTED_TURBO_HZ = {5, 8, 10, 12, 15};

    public interface NanoClock {
        long nowNanos();
    }

    private final int maxButtons;
    private final int[] modes;
    private final boolean[] physicalHeld;
    private final boolean[] toggledOn;
    private final boolean[] turboPhaseOn;
    private final long[] turboStartNanos;
    private int turboHz = 10;
    private final NanoClock clock;

    public ButtonModeLogic(int maxButtons) {
        this(maxButtons, System::nanoTime);
    }

    public ButtonModeLogic(int maxButtons, NanoClock clock) {
        this.maxButtons = maxButtons;
        this.modes = new int[maxButtons];
        this.physicalHeld = new boolean[maxButtons];
        this.toggledOn = new boolean[maxButtons];
        this.turboPhaseOn = new boolean[maxButtons];
        this.turboStartNanos = new long[maxButtons];
        this.clock = clock;
    }

    public static int normalizeTurboHz(int hz) {
        int best = SUPPORTED_TURBO_HZ[2];
        int bestDiff = Integer.MAX_VALUE;
        for (int allowed : SUPPORTED_TURBO_HZ) {
            int diff = Math.abs(allowed - hz);
            if (diff < bestDiff) {
                bestDiff = diff;
                best = allowed;
            }
        }
        return best;
    }

    public int getTurboHz() {
        return turboHz;
    }

    public void setTurboHz(int hz) {
        this.turboHz = normalizeTurboHz(hz);
    }

    public int getMode(int index) {
        if (index < 0 || index >= maxButtons) return MODE_HOLD;
        return modes[index];
    }

    public void setMode(int index, int mode) {
        if (index < 0 || index >= maxButtons) return;
        int norm = (mode >= MODE_HOLD && mode <= MODE_TURBO) ? mode : MODE_HOLD;
        if (modes[index] != norm) {
            modes[index] = norm;
            toggledOn[index] = false;
            turboPhaseOn[index] = false;
            turboStartNanos[index] = 0L;
        }
    }

    public int cycleMode(int index) {
        int next = (getMode(index) + 1) % 3;
        setMode(index, next);
        return next;
    }

    public void onPhysicalDown(int index) {
        if (index < 0 || index >= maxButtons) return;
        if (!physicalHeld[index]) {
            physicalHeld[index] = true;
            if (modes[index] == MODE_TOGGLE) {
                toggledOn[index] = !toggledOn[index];
            } else if (modes[index] == MODE_TURBO) {
                turboStartNanos[index] = clock.nowNanos();
                turboPhaseOn[index] = true;
            }
        }
    }

    public void onPhysicalUp(int index) {
        if (index < 0 || index >= maxButtons) return;
        physicalHeld[index] = false;
        turboPhaseOn[index] = false;
        turboStartNanos[index] = 0L;
    }

    /**
     * Advance turbo pulses using monotonic time. Returns true if any button's logical output changed.
     */
    public boolean tick() {
        long now = clock.nowNanos();
        long halfPeriodNs = 500_000_000L / Math.max(1, turboHz);
        boolean changed = false;
        for (int i = 0; i < maxButtons; i++) {
            if (modes[i] == MODE_TURBO && physicalHeld[i]) {
                long elapsed = Math.max(0L, now - turboStartNanos[i]);
                boolean shouldBeOn = ((elapsed / halfPeriodNs) % 2L) == 0L;
                if (shouldBeOn != turboPhaseOn[i]) {
                    turboPhaseOn[i] = shouldBeOn;
                    changed = true;
                }
            }
        }
        return changed;
    }

    public boolean isOutputActive(int index) {
        if (index < 0 || index >= maxButtons) return false;
        switch (modes[index]) {
            case MODE_TOGGLE:
                return toggledOn[index];
            case MODE_TURBO:
                return physicalHeld[index] && turboPhaseOn[index];
            case MODE_HOLD:
            default:
                return physicalHeld[index];
        }
    }

    public boolean hasActiveTurbo() {
        for (int i = 0; i < maxButtons; i++) {
            if (modes[i] == MODE_TURBO && physicalHeld[i]) {
                return true;
            }
        }
        return false;
    }

    public void clearAll() {
        Arrays.fill(physicalHeld, false);
        Arrays.fill(toggledOn, false);
        Arrays.fill(turboPhaseOn, false);
        Arrays.fill(turboStartNanos, 0L);
    }
}
