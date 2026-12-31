package com.dualpad.controller;

/**
 * Pure Java 11 floating joystick anchor manager with boundary clamping and gesture-exclusion protection.
 */
public final class FloatingStickLogic {
    private boolean floatingEnabled = false;
    private boolean active = false;
    private float defaultX;
    private float defaultY;
    private float anchorX;
    private float anchorY;
    private float radius;
    private float minX;
    private float maxX;
    private float minY;
    private float maxY;
    private float normX = 0f;
    private float normY = 0f;

    public void configure(float defX, float defY, float radius,
                          float minX, float maxX, float minY, float maxY) {
        this.defaultX = defX;
        this.defaultY = defY;
        this.radius = Math.max(1f, radius);
        this.minX = minX;
        this.maxX = Math.max(minX, maxX);
        this.minY = minY;
        this.maxY = Math.max(minY, maxY);
        if (!active) {
            this.anchorX = defX;
            this.anchorY = defY;
        }
    }

    public boolean isFloatingEnabled() {
        return floatingEnabled;
    }

    public void setFloatingEnabled(boolean enabled) {
        this.floatingEnabled = enabled;
        if (!enabled && !active) {
            anchorX = defaultX;
            anchorY = defaultY;
        }
    }

    public boolean isActive() {
        return active;
    }

    public boolean isWithinActivationRegion(float x, float y) {
        return x >= minX && x <= maxX && y >= minY && y <= maxY;
    }

    public void onDown(float x, float y) {
        active = true;
        if (floatingEnabled) {
            float loX = minX + radius * 0.5f;
            float hiX = Math.max(loX, maxX - radius * 0.5f);
            float loY = minY + radius * 0.5f;
            float hiY = Math.max(loY, maxY - radius * 0.5f);
            anchorX = clamp(x, loX, hiX);
            anchorY = clamp(y, loY, hiY);
        } else {
            anchorX = defaultX;
            anchorY = defaultY;
        }
        onMove(x, y);
    }

    public void onMove(float x, float y) {
        if (!active) return;
        float dx = x - anchorX;
        float dy = y - anchorY;
        float dist = (float) Math.hypot(dx, dy);
        if (dist > radius) {
            dx = (dx / dist) * radius;
            dy = (dy / dist) * radius;
        }
        normX = clamp(dx / radius, -1f, 1f);
        normY = clamp(-dy / radius, -1f, 1f); // +1 up, -1 down
    }

    public void reset() {
        active = false;
        anchorX = defaultX;
        anchorY = defaultY;
        normX = 0f;
        normY = 0f;
    }

    public float getAnchorX() {
        return anchorX;
    }

    public float getAnchorY() {
        return anchorY;
    }

    public float getNormX() {
        return normX;
    }

    public float getNormY() {
        return normY;
    }

    private static float clamp(float v, float lo, float hi) {
        return Math.max(lo, Math.min(hi, v));
    }
}
