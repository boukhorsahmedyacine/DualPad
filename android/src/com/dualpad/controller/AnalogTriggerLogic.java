package com.dualpad.controller;

/**
 * Pure Java 11 analog trigger computation (L2/R2) supporting both Analog (0..255 pressure)
 * and Digital (0 or 255) modes.
 */
public final class AnalogTriggerLogic {
    public static final int MODE_ANALOG = 0;
    public static final int MODE_DIGITAL = 1;

    private static final int RELEASE_SNAP = 8;
    private static final int FULL_SNAP = 247;

    private int mode = MODE_ANALOG;
    private int leftValue = 0;
    private int rightValue = 0;
    private int leftPointerId = -1;
    private int rightPointerId = -1;

    public int getMode() {
        return mode;
    }

    public void setMode(int mode) {
        this.mode = (mode == MODE_DIGITAL) ? MODE_DIGITAL : MODE_ANALOG;
    }

    /**
     * Compute trigger pressure 0..255 from vertical touch ratio inside the trigger control.
     * ratio=0.0 at top edge -> light press; ratio=1.0 at bottom edge -> full press.
     */
    public int computePressure(float ratio) {
        if (mode == MODE_DIGITAL) {
            return 255;
        }
        float clamped = Math.max(0.0f, Math.min(1.0f, ratio));
        int raw = Math.round(clamped * 255.0f);
        if (raw <= RELEASE_SNAP) return 0;
        if (raw >= FULL_SNAP) return 255;
        return raw;
    }

    public int computeFromBounds(float touchY, float top, float bottom) {
        if (mode == MODE_DIGITAL) {
            return 255;
        }
        float h = bottom - top;
        if (h <= 1.0f) {
            return 255;
        }
        return computePressure((touchY - top) / h);
    }

    public boolean pressLeft(int pointerId, float ratio) {
        leftPointerId = pointerId;
        int next = computePressure(ratio);
        boolean changed = (next != leftValue);
        leftValue = next;
        return changed;
    }

    public boolean pressRight(int pointerId, float ratio) {
        rightPointerId = pointerId;
        int next = computePressure(ratio);
        boolean changed = (next != rightValue);
        rightValue = next;
        return changed;
    }

    public boolean movePointer(int pointerId, float leftRatio, float rightRatio) {
        boolean changed = false;
        if (pointerId == leftPointerId) {
            int next = computePressure(leftRatio);
            if (next != leftValue) {
                leftValue = next;
                changed = true;
            }
        }
        if (pointerId == rightPointerId) {
            int next = computePressure(rightRatio);
            if (next != rightValue) {
                rightValue = next;
                changed = true;
            }
        }
        return changed;
    }

    public boolean releasePointer(int pointerId) {
        boolean changed = false;
        if (pointerId == leftPointerId) {
            leftPointerId = -1;
            if (leftValue != 0) {
                leftValue = 0;
                changed = true;
            }
        }
        if (pointerId == rightPointerId) {
            rightPointerId = -1;
            if (rightValue != 0) {
                rightValue = 0;
                changed = true;
            }
        }
        return changed;
    }

    public boolean reset() {
        boolean changed = (leftValue != 0 || rightValue != 0);
        leftValue = 0;
        rightValue = 0;
        leftPointerId = -1;
        rightPointerId = -1;
        return changed;
    }

    public int getLeftValue() {
        return leftValue;
    }

    public int getRightValue() {
        return rightValue;
    }

    public int getLeftPercent() {
        return Math.round((leftValue / 255.0f) * 100.0f);
    }

    public int getRightPercent() {
        return Math.round((rightValue / 255.0f) * 100.0f);
    }

    public boolean isPointerTracking(int pointerId) {
        return pointerId == leftPointerId || pointerId == rightPointerId;
    }
}
