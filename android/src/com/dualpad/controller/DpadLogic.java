package com.dualpad.controller;

/**
 * Eight-way single-thumb D-Pad sector logic with center neutral deadzone.
 * Screen coordinate convention: +X right, +Y down.
 */
public final class DpadLogic {
    public static final int BTN_DPAD_UP = 0x0001;
    public static final int BTN_DPAD_DOWN = 0x0002;
    public static final int BTN_DPAD_LEFT = 0x0004;
    public static final int BTN_DPAD_RIGHT = 0x0008;

    private DpadLogic() {}

    /**
     * Compute active D-Pad direction bitmask from a touch offset relative to the D-Pad center.
     * Supports smooth rolling across all 8 cardinal and diagonal sectors.
     */
    public static int computeMask(float dx, float dy, float radius) {
        if (radius <= 0f) return 0;
        float dist = (float) Math.hypot(dx, dy);
        if (dist < radius * 0.22f) {
            return 0;
        }
        double deg = Math.toDegrees(Math.atan2(dy, dx));
        if (deg >= -22.5 && deg < 22.5) {
            return BTN_DPAD_RIGHT;
        } else if (deg >= 22.5 && deg < 67.5) {
            return BTN_DPAD_DOWN | BTN_DPAD_RIGHT;
        } else if (deg >= 67.5 && deg < 112.5) {
            return BTN_DPAD_DOWN;
        } else if (deg >= 112.5 && deg < 157.5) {
            return BTN_DPAD_DOWN | BTN_DPAD_LEFT;
        } else if (deg >= 157.5 || deg < -157.5) {
            return BTN_DPAD_LEFT;
        } else if (deg >= -157.5 && deg < -112.5) {
            return BTN_DPAD_UP | BTN_DPAD_LEFT;
        } else if (deg >= -112.5 && deg < -67.5) {
            return BTN_DPAD_UP;
        } else {
            return BTN_DPAD_UP | BTN_DPAD_RIGHT;
        }
    }
}
