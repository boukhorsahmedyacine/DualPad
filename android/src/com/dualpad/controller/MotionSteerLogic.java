package com.dualpad.controller;

/**
 * Rotation-aware accelerometer steering with neutral calibration, deadzone,
 * low-pass smoothing, and change deadband to avoid redundant redraws/packets.
 */
public final class MotionSteerLogic {
    public static final int ROTATION_0 = 0;
    public static final int ROTATION_90 = 1;
    public static final int ROTATION_180 = 2;
    public static final int ROTATION_270 = 3;

    private float neutralTilt = 0f;
    private float smoothedSteer = 0f;
    private float lastEmittedSteer = 0f;
    private float sensitivity = 5.5f; // m/s^2 for full lock
    private float deadzone = 0.08f;
    private float alpha = 0.35f;      // low-pass responsiveness factor
    private float lastRawTilt = 0f;

    /**
     * Extract signed horizontal steering tilt from accelerometer axes respecting display rotation.
     * In ROTATION_90 (standard landscape), +Y tilts right. In ROTATION_270 (reverse landscape), -Y tilts right.
     */
    public static float mapAxisForRotation(float ax, float ay, int displayRotation) {
        switch (displayRotation) {
            case ROTATION_270:
                return -ay;
            case ROTATION_180:
                return ax;
            case ROTATION_0:
                return -ax;
            case ROTATION_90:
            default:
                return ay;
        }
    }

    public void setSensitivity(float accelForFullLock) {
        this.sensitivity = Math.max(2.0f, Math.min(10.0f, accelForFullLock));
    }

    public void calibrateToCurrent() {
        this.neutralTilt = this.lastRawTilt;
        this.smoothedSteer = 0f;
        this.lastEmittedSteer = 0f;
    }

    public void reset() {
        this.neutralTilt = 0f;
        this.smoothedSteer = 0f;
        this.lastEmittedSteer = 0f;
        this.lastRawTilt = 0f;
    }

    /**
     * Process a new accelerometer sample. Returns true when output changed meaningfully.
     */
    public boolean update(float ax, float ay, int displayRotation) {
        float raw = mapAxisForRotation(ax, ay, displayRotation);
        this.lastRawTilt = raw;
        float centered = raw - neutralTilt;
        float norm = Math.max(-1f, Math.min(1f, centered / sensitivity));
        if (Math.abs(norm) < deadzone) {
            norm = 0f;
        } else {
            // Rescale smoothly from [deadzone, 1] -> [0, 1]
            float sign = Math.signum(norm);
            norm = sign * ((Math.abs(norm) - deadzone) / (1f - deadzone));
        }
        smoothedSteer = smoothedSteer + alpha * (norm - smoothedSteer);
        if (Math.abs(smoothedSteer) < 0.01f && norm == 0f) {
            smoothedSteer = 0f;
        }
        if (Math.abs(smoothedSteer - lastEmittedSteer) >= 0.012f
                || (smoothedSteer == 0f && lastEmittedSteer != 0f)) {
            lastEmittedSteer = smoothedSteer;
            return true;
        }
        return false;
    }

    public void setDeadzone(float dz) {
        this.deadzone = Math.max(0.0f, Math.min(0.45f, dz));
    }

    public float getDeadzone() {
        return this.deadzone;
    }

    public float getSensitivity() {
        return this.sensitivity;
    }

    /**
     * Return touch steering when the user is actively dragging the stick/wheel, otherwise tilt steer.
     */
    public float resolveSteerWithTouchOverride(boolean touchActive, float touchX) {
        if (touchActive) {
            return Math.max(-1f, Math.min(1f, touchX));
        }
        return smoothedSteer;
    }

    public float getSteer() {
        return smoothedSteer;
    }
}
