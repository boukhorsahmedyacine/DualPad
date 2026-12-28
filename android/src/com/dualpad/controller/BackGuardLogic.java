package com.dualpad.controller;

/**
 * Pure Java 11 double-back confirmation guard using monotonic nanoseconds to prevent accidental
 * gesture or hardware-back exits mid-game.
 */
public final class BackGuardLogic {
    public static final long DEFAULT_WINDOW_NANOS = 2_000_000_000L;

    private final long windowNanos;
    private long lastBackNanos = 0L;
    private boolean armed = false;

    public BackGuardLogic() {
        this(DEFAULT_WINDOW_NANOS);
    }

    public BackGuardLogic(long windowNanos) {
        this.windowNanos = Math.max(100_000_000L, windowNanos);
    }

    /**
     * Record a back action. Returns true when exit should proceed (second press within window),
     * false when the first press was consumed and the user should be notified.
     */
    public boolean onBackPressed(long nowNanos) {
        if (armed && (nowNanos - lastBackNanos) >= 0L && (nowNanos - lastBackNanos) <= windowNanos) {
            reset();
            return true;
        }
        armed = true;
        lastBackNanos = nowNanos;
        return false;
    }

    public boolean isArmed() {
        return armed;
    }

    public void reset() {
        armed = false;
        lastBackNanos = 0L;
    }
}
