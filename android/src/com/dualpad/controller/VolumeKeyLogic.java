package com.dualpad.controller;

/**
 * Pure Java 11 hardware volume-key shoulder mapper (disabled by default; ignores OS repeats).
 * Volume Up -> R1 (0x0200), Volume Down -> L1 (0x0100).
 */
public final class VolumeKeyLogic {
    public static final int KEYCODE_VOLUME_UP = 24;
    public static final int KEYCODE_VOLUME_DOWN = 25;

    public static final int BTN_L1_MASK = 0x0100;
    public static final int BTN_R1_MASK = 0x0200;

    private boolean enabled = false;
    private boolean volUpHeld = false;
    private boolean volDownHeld = false;

    public boolean isEnabled() {
        return enabled;
    }

    public void setEnabled(boolean enabled) {
        this.enabled = enabled;
        if (!enabled) {
            clear();
        }
    }

    /**
     * Handle hardware key down. Returns true when consumed (ignored OS repeats still return true
     * while enabled so system volume dialog does not pop up during gameplay).
     */
    public boolean onKeyDown(int keyCode, int repeatCount) {
        if (!enabled) return false;
        if (keyCode == KEYCODE_VOLUME_UP) {
            if (repeatCount == 0) {
                volUpHeld = true;
            }
            return true;
        }
        if (keyCode == KEYCODE_VOLUME_DOWN) {
            if (repeatCount == 0) {
                volDownHeld = true;
            }
            return true;
        }
        return false;
    }

    public boolean onKeyUp(int keyCode) {
        if (!enabled) return false;
        if (keyCode == KEYCODE_VOLUME_UP) {
            volUpHeld = false;
            return true;
        }
        if (keyCode == KEYCODE_VOLUME_DOWN) {
            volDownHeld = false;
            return true;
        }
        return false;
    }

    public int getButtonMask() {
        int mask = 0;
        if (volDownHeld) mask |= BTN_L1_MASK;
        if (volUpHeld) mask |= BTN_R1_MASK;
        return mask;
    }

    public boolean isVolUpHeld() {
        return volUpHeld;
    }

    public boolean isVolDownHeld() {
        return volDownHeld;
    }

    public void clear() {
        volUpHeld = false;
        volDownHeld = false;
    }
}
