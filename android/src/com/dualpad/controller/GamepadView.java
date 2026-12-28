package com.dualpad.controller;

import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.DashPathEffect;
import android.graphics.Paint;
import android.graphics.RectF;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.view.DisplayCutout;
import android.view.MotionEvent;
import android.view.View;
import android.view.WindowInsets;

import java.util.ArrayList;
import java.util.List;

/**
 * Hardware-accelerated multi-touch landscape gamepad canvas.
 * v1.1.0 improvements:
 * - True 8-way single-thumb D-Pad with diagonal rolling & center deadzone
 * - Reference-counted multi-finger button ownership
 * - Safe cutout insets & density-aware sizing
 * - Zero per-frame RectF allocations in onDraw
 * - Safe neutral reset on layout change, edit mode, pause, and ACTION_CANCEL
 * - Rotation-aware calibrated gyro steering with lifecycle notifications
 * - Sustained game rumble separated from local touch haptics
 * - Bidirectional PS/Xbox style sync without overwriting user choice
 */
public class GamepadView extends View {

    public interface ReportCallback {
        void onStateChanged(int buttons, int lt, int rt, short lx, short ly, short rx, short ry);
        void onStyleToggled(int newStyle);
        void onGyroStateChanged(boolean active);
        void onReconnectRequested();
        void onExitRequested();
    }

    public static final int STYLE_PS = 0;
    public static final int STYLE_XBOX = 1;

    public static final int LAYOUT_FULL = 0;
    public static final int LAYOUT_RACING = 1;
    public static final int LAYOUT_FIGHTING = 2;

    private static final int BTN_DPAD_UP = 0x0001;
    private static final int BTN_DPAD_DOWN = 0x0002;
    private static final int BTN_DPAD_LEFT = 0x0004;
    private static final int BTN_DPAD_RIGHT = 0x0008;
    private static final int BTN_START = 0x0010;
    private static final int BTN_BACK = 0x0020;
    private static final int BTN_L3 = 0x0040;
    private static final int BTN_R3 = 0x0080;
    private static final int BTN_L1 = 0x0100;
    private static final int BTN_R1 = 0x0200;
    private static final int BTN_GUIDE = 0x0400;
    private static final int BTN_A = 0x1000;
    private static final int BTN_B = 0x2000;
    private static final int BTN_X = 0x4000;
    private static final int BTN_Y = 0x8000;

    private static final int SPECIAL_L2 = -1;
    private static final int SPECIAL_R2 = -2;
    private static final int SPECIAL_TOGGLE_STYLE = -10;
    private static final int SPECIAL_CYCLE_LAYOUT = -11;
    private static final int SPECIAL_TOGGLE_GYRO = -12;
    private static final int SPECIAL_EXIT = -13;
    private static final int SPECIAL_EDIT_MODE = -14;
    private static final int SPECIAL_GYRO_CAL = -15;
    private static final int SPECIAL_RECONNECT = -16;

    private static final int EDIT_DONE = -20;
    private static final int EDIT_RESET = -21;
    private static final int EDIT_SIZE_DOWN = -22;
    private static final int EDIT_SIZE_UP = -23;
    private static final int EDIT_TOGGLE_MODE = -24;

    private static final long RUMBLE_SAFETY_TIMEOUT_MS = 4000L;

    private static class Control {
        int id;
        boolean isCircle;
        float cx, cy, r;
        float rw, rh;
        float scale = 1.0f;
        RectF rect;
        String psLabel;
        String xbLabel;
        int psColor;
        int xbColor;
        boolean toggleMode;

        boolean isGameButton() {
            return id > 0 || id == SPECIAL_L2 || id == SPECIAL_R2;
        }

        boolean isDpadButton() {
            return id == BTN_DPAD_UP || id == BTN_DPAD_DOWN
                    || id == BTN_DPAD_LEFT || id == BTN_DPAD_RIGHT;
        }

        void syncRect() {
            if (!isCircle) {
                float hw = (rw * scale) / 2f;
                float hh = (rh * scale) / 2f;
                if (rect == null) rect = new RectF(cx - hw, cy - hh, cx + hw, cy + hh);
                else rect.set(cx - hw, cy - hh, cx + hw, cy + hh);
            }
        }
    }

    private static class Stick {
        String key;
        float baseX, baseY, baseRadius;
        float scale = 1.0f;
        float knobX, knobY;
        float normX, normY;
        int pointerId = -1;
        boolean active;

        float radius() {
            return baseRadius * scale;
        }
    }

    private final ReportCallback callback;
    private final Vibrator vibrator;
    private final SharedPreferences layoutPrefs;
    private final MultiTouchState touchState = new MultiTouchState();
    private final MotionSteerLogic motionSteer = new MotionSteerLogic();
    private final RumbleLogic rumbleLogic = new RumbleLogic();
    private final List<Control> controls = new ArrayList<>();
    private final List<Control> editButtons = new ArrayList<>();
    private final Stick leftStick = new Stick();
    private final Stick rightStick = new Stick();
    private final Handler uiHandler = new Handler(Looper.getMainLooper());
    private final Runnable rumbleTimeoutTask = this::stopGameRumble;

    private int style = STYLE_PS;
    private int layoutMode = LAYOUT_FULL;
    private int playerSlot = 0;
    private int pingMs = 0;
    private boolean inputStale = false;
    private boolean connected = false;
    private String statusText = "Connecting...";
    private boolean showReconnectButton = false;

    private boolean gyroEnabled = false;
    private boolean gyroSupported = true;
    private volatile boolean gameRumbleActive = false;

    private float safeLeft = 0f, safeRight = 0f, safeTop = 0f, safeBottom = 0f;
    private float dpadCenterX = 0f, dpadCenterY = 0f, dpadOuterRadius = 0f;
    private final float density;

    // Edit Mode state
    private boolean editMode = false;
    private Control selectedControl = null;
    private Stick selectedStick = null;
    private boolean draggingInEdit = false;
    private float dragOffsetX = 0f, dragOffsetY = 0f;

    private final Paint fillPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint strokePaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint dashPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint textPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint hudPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint badgePaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final RectF tmpRect = new RectF();

    public GamepadView(Context ctx, int initialStyle, int initialLayout, ReportCallback cb) {
        super(ctx);
        this.style = initialStyle;
        this.layoutMode = initialLayout;
        this.callback = cb;
        this.density = ctx.getResources().getDisplayMetrics().density;
        this.vibrator = (Vibrator) ctx.getSystemService(Context.VIBRATOR_SERVICE);
        this.layoutPrefs = ctx.getSharedPreferences("dualpad_custom_layout", Context.MODE_PRIVATE);

        leftStick.key = "lstick";
        rightStick.key = "rstick";

        strokePaint.setStyle(Paint.Style.STROKE);
        dashPaint.setStyle(Paint.Style.STROKE);
        dashPaint.setColor(0xFFFBBF24);
        dashPaint.setStrokeWidth(Math.max(2f, 2f * density));
        dashPaint.setPathEffect(new DashPathEffect(new float[]{6f * density, 4f * density}, 0f));

        textPaint.setTextAlign(Paint.Align.CENTER);
        textPaint.setFakeBoldText(true);
        hudPaint.setTextAlign(Paint.Align.CENTER);
        hudPaint.setFakeBoldText(true);
        badgePaint.setTextAlign(Paint.Align.CENTER);
        badgePaint.setFakeBoldText(true);
    }

    @Override
    public WindowInsets onApplyWindowInsets(WindowInsets insets) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            DisplayCutout cut = insets.getDisplayCutout();
            if (cut != null) {
                safeLeft = cut.getSafeInsetLeft();
                safeRight = cut.getSafeInsetRight();
                safeTop = cut.getSafeInsetTop();
                safeBottom = cut.getSafeInsetBottom();
                rebuildLayout(getWidth(), getHeight());
                invalidate();
            }
        }
        return super.onApplyWindowInsets(insets);
    }

    public void setConnectionStatus(boolean isConnected, int slot, int rtt, boolean stale, String text, boolean showReconnect) {
        this.connected = isConnected;
        if (slot > 0) this.playerSlot = slot;
        if (rtt >= 0) this.pingMs = rtt;
        this.inputStale = stale;
        if (text != null) this.statusText = text;
        this.showReconnectButton = showReconnect;
        if (getWidth() > 0 && getHeight() > 0) {
            updateReconnectVisibility();
        }
        postInvalidate();
    }

    public void setStyle(int newStyle) {
        if (newStyle == STYLE_PS || newStyle == STYLE_XBOX) {
            this.style = newStyle;
            postInvalidate();
        }
    }

    public void setGyroSupported(boolean supported) {
        this.gyroSupported = supported;
        if (!supported && gyroEnabled) {
            gyroEnabled = false;
            motionSteer.reset();
            notifyGyroState();
        }
        postInvalidate();
    }

    public boolean shouldRunGyroSensor() {
        return gyroEnabled && gyroSupported && layoutMode == LAYOUT_RACING && !editMode;
    }

    public void onAccelSample(float ax, float ay, int displayRotation) {
        if (!shouldRunGyroSensor()) return;
        boolean changed = motionSteer.update(ax, ay, displayRotation);
        if (changed && !leftStick.active) {
            emitCurrentState();
            postInvalidate();
        }
    }

    public void triggerTouchHaptic(int durationMs, int amplitude) {
        // Keep local touch feedback separate from active sustained game rumble.
        if (gameRumbleActive || vibrator == null || !vibrator.hasVibrator()) return;
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                vibrator.vibrate(VibrationEffect.createOneShot(durationMs, Math.max(1, Math.min(255, amplitude))));
            } else {
                vibrator.vibrate(durationMs);
            }
        } catch (Exception ignored) {
        }
    }

    public void updateGameRumble(int largeMotor, int smallMotor) {
        RumbleLogic.Action action = rumbleLogic.onMotors(largeMotor, smallMotor);
        if (action == RumbleLogic.Action.NOOP) {
            return;
        }
        if (action == RumbleLogic.Action.STOP) {
            uiHandler.removeCallbacks(rumbleTimeoutTask);
            gameRumbleActive = false;
            try {
                if (vibrator != null) vibrator.cancel();
            } catch (Exception ignored) {
            }
            return;
        }
        if (vibrator == null || !vibrator.hasVibrator()) {
            rumbleLogic.stop();
            gameRumbleActive = false;
            return;
        }
        if (action == RumbleLogic.Action.REFRESH_TIMEOUT_ONLY) {
            uiHandler.removeCallbacks(rumbleTimeoutTask);
            uiHandler.postDelayed(rumbleTimeoutTask, RumbleLogic.SAFETY_TIMEOUT_MS);
            return;
        }
        uiHandler.removeCallbacks(rumbleTimeoutTask);
        gameRumbleActive = true;
        try {
            int amp = rumbleLogic.getCurrentAmplitude();
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                long[] timings = new long[]{0, 200, 10};
                int[] amps = new int[]{0, amp, amp};
                vibrator.vibrate(VibrationEffect.createWaveform(timings, amps, 1));
            } else {
                vibrator.vibrate(new long[]{0, 250}, 0);
            }
            uiHandler.postDelayed(rumbleTimeoutTask, RumbleLogic.SAFETY_TIMEOUT_MS);
        } catch (Exception ignored) {
            rumbleLogic.stop();
            gameRumbleActive = false;
        }
    }

    public void stopGameRumble() {
        uiHandler.removeCallbacks(rumbleTimeoutTask);
        RumbleLogic.Action action = rumbleLogic.stop();
        boolean wasActive = gameRumbleActive;
        gameRumbleActive = false;
        if ((action == RumbleLogic.Action.STOP || wasActive) && vibrator != null) {
            try {
                vibrator.cancel();
            } catch (Exception ignored) {
            }
        }
    }

    public void resetAllInputsAndNotify() {
        resetStick(leftStick);
        resetStick(rightStick);
        touchState.resetAll();
        motionSteer.reset();
        stopGameRumble();
        emitCurrentState();
        invalidate();
    }

    @Override
    protected void onSizeChanged(int w, int h, int oldw, int oldh) {
        super.onSizeChanged(w, h, oldw, oldh);
        rebuildLayout(w, h);
    }

    private String prefPrefix() {
        return "L" + layoutMode + "_";
    }

    private void rebuildLayout(int w, int h) {
        if (w <= 0 || h <= 0) return;
        controls.clear();
        editButtons.clear();
        resetStick(leftStick);
        resetStick(rightStick);
        touchState.resetHoldsAndDpad();
        selectedControl = null;
        selectedStick = null;

        float sx = safeLeft;
        float sy = safeTop;
        float sw = Math.max(1f, w - safeLeft - safeRight);
        float sh = Math.max(1f, h - safeTop - safeBottom);
        float u = Math.min(sw, sh);

        // Top HUD bar inside safe bounds
        float hudY = sy + sh * 0.075f;
        float hudH = Math.max(32f * density, u * 0.095f);
        addRect(controls, SPECIAL_EXIT, sx + sw * 0.28f, hudY, sw * 0.068f, hudH, "✕", "✕", 0xFF334155, 0xFF334155);
        addRect(controls, SPECIAL_TOGGLE_STYLE, sx + sw * 0.375f, hudY, sw * 0.098f, hudH, "PS △○", "XB AB", 0xFF1E3A5F, 0xFF14532D);
        String layLbl = layoutMode == LAYOUT_RACING ? "RACING" : layoutMode == LAYOUT_FIGHTING ? "FIGHT" : "DUAL";
        addRect(controls, SPECIAL_CYCLE_LAYOUT, sx + sw * 0.485f, hudY, sw * 0.098f, hudH, layLbl, layLbl, 0xFF312E81, 0xFF312E81);
        addRect(controls, SPECIAL_EDIT_MODE, sx + sw * 0.595f, hudY, sw * 0.098f, hudH, "EDIT", "EDIT", 0xFF854D0E, 0xFF854D0E);
        if (layoutMode == LAYOUT_RACING) {
            addRect(controls, SPECIAL_TOGGLE_GYRO, sx + sw * 0.695f, hudY, sw * 0.082f, hudH, "GYRO", "GYRO", 0xFF7C2D12, 0xFF7C2D12);
            if (gyroEnabled) {
                addRect(controls, SPECIAL_GYRO_CAL, sx + sw * 0.78f, hudY, sw * 0.072f, hudH, "CAL", "CAL", 0xFF0F766E, 0xFF0F766E);
            }
        }
        updateReconnectVisibility();

        // Edit Mode Toolbar
        float ebY = sy + sh * 0.085f;
        float ebH = Math.max(34f * density, u * 0.105f);
        addRect(editButtons, EDIT_DONE, sx + sw * 0.13f, ebY, sw * 0.14f, ebH, "DONE", "DONE", 0xFF16A34A, 0xFF16A34A);
        addRect(editButtons, EDIT_SIZE_DOWN, sx + sw * 0.31f, ebY, sw * 0.088f, ebH, "Size −", "Size −", 0xFF1E293B, 0xFF1E293B);
        addRect(editButtons, EDIT_SIZE_UP, sx + sw * 0.41f, ebY, sw * 0.088f, ebH, "Size +", "Size +", 0xFF1E293B, 0xFF1E293B);
        addRect(editButtons, EDIT_TOGGLE_MODE, sx + sw * 0.60f, ebY, sw * 0.24f, ebH, "Mode: HOLD", "Mode: HOLD", 0xFF0369A1, 0xFF0369A1);
        addRect(editButtons, EDIT_RESET, sx + sw * 0.86f, ebY, sw * 0.14f, ebH, "RESET", "RESET", 0xFF991B1B, 0xFF991B1B);

        // Shoulder & Trigger Buttons
        if (layoutMode == LAYOUT_RACING) {
            addRect(controls, SPECIAL_L2, sx + sw * 0.10f, sy + sh * 0.18f, sw * 0.16f, u * 0.18f, "L2 BRAKE", "LT BRAKE", 0xFFDC2626, 0xFFDC2626);
            addRect(controls, SPECIAL_R2, sx + sw * 0.90f, sy + sh * 0.18f, sw * 0.16f, u * 0.18f, "R2 GAS", "RT GAS", 0xFF16A34A, 0xFF16A34A);
            addRect(controls, BTN_L1, sx + sw * 0.22f, sy + sh * 0.16f, sw * 0.082f, u * 0.115f, "L1", "LB", 0xFF334155, 0xFF334155);
            addRect(controls, BTN_R1, sx + sw * 0.78f, sy + sh * 0.16f, sw * 0.082f, u * 0.115f, "R1", "RB", 0xFF334155, 0xFF334155);
        } else {
            addRect(controls, SPECIAL_L2, sx + sw * 0.085f, sy + sh * 0.12f, sw * 0.125f, u * 0.13f, "L2", "LT", 0xFF1E293B, 0xFF1E293B);
            addRect(controls, BTN_L1, sx + sw * 0.205f, sy + sh * 0.12f, sw * 0.10f, u * 0.12f, "L1", "LB", 0xFF334155, 0xFF334155);
            addRect(controls, BTN_R1, sx + sw * 0.795f, sy + sh * 0.12f, sw * 0.10f, u * 0.12f, "R1", "RB", 0xFF334155, 0xFF334155);
            addRect(controls, SPECIAL_R2, sx + sw * 0.915f, sy + sh * 0.12f, sw * 0.125f, u * 0.13f, "R2", "RT", 0xFF1E293B, 0xFF1E293B);
        }

        // Center Select / Home / Start
        float midY = sy + sh * 0.87f;
        addRect(controls, BTN_BACK, sx + sw * 0.41f, midY, sw * 0.085f, u * 0.10f, "SHARE", "BACK", 0xFF1E293B, 0xFF1E293B);
        addCircle(controls, BTN_GUIDE, sx + sw * 0.50f, midY, u * 0.062f, "HOME", "X", 0xFF0EA5E9, 0xFF22C55E);
        addRect(controls, BTN_START, sx + sw * 0.59f, midY, sw * 0.085f, u * 0.10f, "OPT", "START", 0xFF1E293B, 0xFF1E293B);

        // Left Side: Sticks & D-Pad
        leftStick.scale = 1.0f;
        rightStick.scale = 1.0f;
        if (layoutMode == LAYOUT_FIGHTING) {
            float dcx = sx + sw * 0.19f, dcy = sy + sh * 0.56f, dstep = u * 0.165f, dr = u * 0.11f;
            addCircle(controls, BTN_DPAD_UP, dcx, dcy - dstep, dr, "▲", "▲", 0xFF334155, 0xFF334155);
            addCircle(controls, BTN_DPAD_DOWN, dcx, dcy + dstep, dr, "▼", "▼", 0xFF334155, 0xFF334155);
            addCircle(controls, BTN_DPAD_LEFT, dcx - dstep, dcy, dr, "◀", "◀", 0xFF334155, 0xFF334155);
            addCircle(controls, BTN_DPAD_RIGHT, dcx + dstep, dcy, dr, "▶", "▶", 0xFF334155, 0xFF334155);
            leftStick.baseRadius = 0;
            rightStick.baseRadius = 0;
        } else if (layoutMode == LAYOUT_RACING) {
            leftStick.baseX = sx + sw * 0.20f;
            leftStick.baseY = sy + sh * 0.62f;
            leftStick.baseRadius = u * 0.24f;
            rightStick.baseRadius = 0;
        } else {
            leftStick.baseX = sx + sw * 0.15f;
            leftStick.baseY = sy + sh * 0.46f;
            leftStick.baseRadius = u * 0.175f;

            float dcx = sx + sw * 0.29f, dcy = sy + sh * 0.74f, dstep = u * 0.105f, dr = u * 0.068f;
            addCircle(controls, BTN_DPAD_UP, dcx, dcy - dstep, dr, "▲", "▲", 0xFF1E293B, 0xFF1E293B);
            addCircle(controls, BTN_DPAD_DOWN, dcx, dcy + dstep, dr, "▼", "▼", 0xFF1E293B, 0xFF1E293B);
            addCircle(controls, BTN_DPAD_LEFT, dcx - dstep, dcy, dr, "◀", "◀", 0xFF1E293B, 0xFF1E293B);
            addCircle(controls, BTN_DPAD_RIGHT, dcx + dstep, dcy, dr, "▶", "▶", 0xFF1E293B, 0xFF1E293B);

            rightStick.baseX = sx + sw * 0.70f;
            rightStick.baseY = sy + sh * 0.74f;
            rightStick.baseRadius = u * 0.145f;

            addCircle(controls, BTN_L3, sx + sw * 0.08f, sy + sh * 0.80f, u * 0.058f, "L3", "LS", 0xFF1E293B, 0xFF1E293B);
            addCircle(controls, BTN_R3, sx + sw * 0.92f, sy + sh * 0.80f, u * 0.058f, "R3", "RS", 0xFF1E293B, 0xFF1E293B);
        }

        // Right Side: Face Buttons
        float fcx = layoutMode == LAYOUT_FULL ? sx + sw * 0.85f : sx + sw * 0.80f;
        float fcy = layoutMode == LAYOUT_FULL ? sy + sh * 0.44f : sy + sh * 0.58f;
        float fstep = layoutMode == LAYOUT_FULL ? u * 0.145f : u * 0.165f;
        float fr = layoutMode == LAYOUT_FULL ? u * 0.095f : u * 0.11f;

        addCircle(controls, BTN_Y, fcx, fcy - fstep, fr, "△", "Y", 0xFF10B981, 0xFFEAB308);
        addCircle(controls, BTN_B, fcx + fstep, fcy, fr, "○", "B", 0xFFEF4444, 0xFFEF4444);
        addCircle(controls, BTN_A, fcx, fcy + fstep, fr, "×", "A", 0xFF3B82F6, 0xFF22C55E);
        addCircle(controls, BTN_X, fcx - fstep, fcy, fr, "□", "X", 0xFFEC4899, 0xFF3B82F6);

        loadCustomizations(w, h);
        recomputeDpadZone();
        leftStick.knobX = leftStick.baseX;
        leftStick.knobY = leftStick.baseY;
        rightStick.knobX = rightStick.baseX;
        rightStick.knobY = rightStick.baseY;
    }

    private void updateReconnectVisibility() {
        Control existing = null;
        for (Control c : controls) {
            if (c.id == SPECIAL_RECONNECT) { existing = c; break; }
        }
        if (showReconnectButton && existing == null) {
            float w = getWidth(), h = getHeight();
            addRect(controls, SPECIAL_RECONNECT, w * 0.50f, h * 0.30f, w * 0.24f, Math.max(40f * density, h * 0.11f),
                    "RECONNECT", "RECONNECT", 0xFF0EA5E9, 0xFF0EA5E9);
        } else if (!showReconnectButton && existing != null) {
            controls.remove(existing);
        }
    }

    private void recomputeDpadZone() {
        float sumX = 0f, sumY = 0f;
        int count = 0;
        for (Control c : controls) {
            if (c.isDpadButton()) {
                sumX += c.cx;
                sumY += c.cy;
                count++;
            }
        }
        if (count != 4) {
            dpadOuterRadius = 0f;
            return;
        }
        dpadCenterX = sumX / 4f;
        dpadCenterY = sumY / 4f;
        float maxReach = 0f;
        for (Control c : controls) {
            if (c.isDpadButton()) {
                float d = (float) Math.hypot(c.cx - dpadCenterX, c.cy - dpadCenterY) + c.r * c.scale * 1.15f;
                if (d > maxReach) maxReach = d;
            }
        }
        dpadOuterRadius = maxReach;
    }

    private void loadCustomizations(int w, int h) {
        String p = prefPrefix();
        for (Control c : controls) {
            if (!c.isGameButton()) continue;
            String k = p + "c_" + c.id;
            if (layoutPrefs.contains(k + "_x")) {
                c.cx = clampCoord(layoutPrefs.getFloat(k + "_x", c.cx / w) * w, w, true);
                c.cy = clampCoord(layoutPrefs.getFloat(k + "_y", c.cy / h) * h, h, false);
            }
            c.scale = Math.max(0.6f, Math.min(1.85f, layoutPrefs.getFloat(k + "_s", 1.0f)));
            c.toggleMode = layoutPrefs.getBoolean(k + "_t", false);
            c.syncRect();
        }
        loadStickCustom(leftStick, w, h);
        loadStickCustom(rightStick, w, h);
    }

    private float clampCoord(float val, int dim, boolean isX) {
        float min = isX ? safeLeft + 18f * density : safeTop + 18f * density;
        float max = isX ? dim - safeRight - 18f * density : dim - safeBottom - 18f * density;
        if (max <= min) return dim * 0.5f;
        return Math.max(min, Math.min(max, val));
    }

    private void loadStickCustom(Stick s, int w, int h) {
        if (s.baseRadius <= 0) return;
        String k = prefPrefix() + s.key;
        if (layoutPrefs.contains(k + "_x")) {
            s.baseX = clampCoord(layoutPrefs.getFloat(k + "_x", s.baseX / w) * w, w, true);
            s.baseY = clampCoord(layoutPrefs.getFloat(k + "_y", s.baseY / h) * h, h, false);
        }
        s.scale = Math.max(0.65f, Math.min(1.65f, layoutPrefs.getFloat(k + "_s", 1.0f)));
    }

    private void saveCustomizations() {
        int w = getWidth(), h = getHeight();
        if (w <= 0 || h <= 0) return;
        SharedPreferences.Editor ed = layoutPrefs.edit();
        String p = prefPrefix();
        for (Control c : controls) {
            if (!c.isGameButton()) continue;
            String k = p + "c_" + c.id;
            ed.putFloat(k + "_x", c.cx / w);
            ed.putFloat(k + "_y", c.cy / h);
            ed.putFloat(k + "_s", c.scale);
            ed.putBoolean(k + "_t", c.toggleMode);
        }
        saveStickCustom(ed, leftStick, w, h);
        saveStickCustom(ed, rightStick, w, h);
        ed.apply();
    }

    private void saveStickCustom(SharedPreferences.Editor ed, Stick s, int w, int h) {
        if (s.baseRadius <= 0) return;
        String k = prefPrefix() + s.key;
        ed.putFloat(k + "_x", s.baseX / w);
        ed.putFloat(k + "_y", s.baseY / h);
        ed.putFloat(k + "_s", s.scale);
    }

    private void resetCurrentCustomizations() {
        SharedPreferences.Editor ed = layoutPrefs.edit();
        String p = prefPrefix();
        for (String key : layoutPrefs.getAll().keySet()) {
            if (key.startsWith(p)) ed.remove(key);
        }
        ed.apply();
        rebuildLayout(getWidth(), getHeight());
        emitCurrentState();
        invalidate();
    }

    private void addCircle(List<Control> list, int id, float cx, float cy, float r, String ps, String xb, int psCol, int xbCol) {
        Control c = new Control();
        c.id = id;
        c.isCircle = true;
        c.cx = cx;
        c.cy = cy;
        c.r = r;
        c.psLabel = ps;
        c.xbLabel = xb;
        c.psColor = psCol;
        c.xbColor = xbCol;
        list.add(c);
    }

    private void addRect(List<Control> list, int id, float cx, float cy, float rw, float rh, String ps, String xb, int psCol, int xbCol) {
        Control c = new Control();
        c.id = id;
        c.isCircle = false;
        c.cx = cx;
        c.cy = cy;
        c.rw = rw;
        c.rh = rh;
        c.syncRect();
        c.psLabel = ps;
        c.xbLabel = xb;
        c.psColor = psCol;
        c.xbColor = xbCol;
        list.add(c);
    }

    private Control hitControlList(List<Control> list, float x, float y, boolean gameOnly, boolean excludeDpad) {
        for (int i = list.size() - 1; i >= 0; i--) {
            Control c = list.get(i);
            if (gameOnly && !c.isGameButton()) continue;
            if (excludeDpad && c.isDpadButton()) continue;
            if (c.isCircle) {
                float rad = c.r * c.scale * 1.15f;
                float dx = x - c.cx, dy = y - c.cy;
                if (dx * dx + dy * dy <= rad * rad) return c;
            } else if (c.rect != null) {
                float pad = 4f * density;
                if (x >= c.rect.left - pad && x <= c.rect.right + pad
                        && y >= c.rect.top - pad && y <= c.rect.bottom + pad) {
                    return c;
                }
            }
        }
        return null;
    }

    private boolean hitDpadZone(float x, float y) {
        if (dpadOuterRadius <= 0f) return false;
        float dx = x - dpadCenterX, dy = y - dpadCenterY;
        return dx * dx + dy * dy <= dpadOuterRadius * dpadOuterRadius;
    }

    private boolean hitStick(Stick s, float x, float y) {
        float rad = s.radius();
        if (rad <= 0) return false;
        float dx = x - s.baseX, dy = y - s.baseY;
        return dx * dx + dy * dy <= (rad * 1.25f) * (rad * 1.25f);
    }

    private void updateStick(Stick s, float x, float y) {
        float rad = s.radius();
        if (rad <= 0) return;
        float dx = x - s.baseX;
        float dy = y - s.baseY;
        float dist = (float) Math.hypot(dx, dy);
        if (dist > rad) {
            dx = (dx / dist) * rad;
            dy = (dy / dist) * rad;
        }
        s.knobX = s.baseX + dx;
        s.knobY = s.baseY + dy;
        s.normX = dx / rad;
        s.normY = -dy / rad;
    }

    private void resetStick(Stick s) {
        s.pointerId = -1;
        s.active = false;
        s.knobX = s.baseX;
        s.knobY = s.baseY;
        s.normX = 0f;
        s.normY = 0f;
    }

    @Override
    public boolean onTouchEvent(MotionEvent ev) {
        if (editMode) {
            return handleEditTouch(ev);
        }

        int action = ev.getActionMasked();
        int idx = ev.getActionIndex();
        int pid = ev.getPointerId(idx);

        switch (action) {
            case MotionEvent.ACTION_DOWN:
            case MotionEvent.ACTION_POINTER_DOWN: {
                float x = ev.getX(idx);
                float y = ev.getY(idx);

                if (leftStick.pointerId == -1 && hitStick(leftStick, x, y)) {
                    leftStick.pointerId = pid;
                    leftStick.active = true;
                    updateStick(leftStick, x, y);
                    emitCurrentState();
                    invalidate();
                    return true;
                }
                if (rightStick.pointerId == -1 && hitStick(rightStick, x, y)) {
                    rightStick.pointerId = pid;
                    rightStick.active = true;
                    updateStick(rightStick, x, y);
                    emitCurrentState();
                    invalidate();
                    return true;
                }

                // Unified 8-way single-thumb D-Pad zone (supports diagonals & smooth rolling)
                if (hitDpadZone(x, y)) {
                    int mask = DpadLogic.computeMask(x - dpadCenterX, y - dpadCenterY, dpadOuterRadius);
                    touchState.setPointerDpadMask(pid, mask);
                    if (mask != 0) triggerTouchHaptic(14, 75);
                    emitCurrentState();
                    invalidate();
                    return true;
                }

                Control c = hitControlList(controls, x, y, false, true);
                if (c != null) {
                    if (c.id <= -10) {
                        handleHudAction(c.id);
                        return true;
                    }
                    if (c.toggleMode) {
                        boolean on = touchState.toggle(c.id);
                        triggerTouchHaptic(on ? 26 : 16, on ? 150 : 75);
                    } else {
                        touchState.pointerDownHold(pid, c.id);
                        triggerTouchHaptic(16, 85);
                    }
                    emitCurrentState();
                    invalidate();
                }
                return true;
            }

            case MotionEvent.ACTION_MOVE: {
                boolean changed = false;
                for (int i = 0; i < ev.getPointerCount(); i++) {
                    int id = ev.getPointerId(i);
                    float x = ev.getX(i);
                    float y = ev.getY(i);
                    if (id == leftStick.pointerId) {
                        updateStick(leftStick, x, y);
                        changed = true;
                    } else if (id == rightStick.pointerId) {
                        updateStick(rightStick, x, y);
                        changed = true;
                    } else if (touchState.hasDpadPointer(id)) {
                        int mask = DpadLogic.computeMask(x - dpadCenterX, y - dpadCenterY, dpadOuterRadius);
                        if (touchState.setPointerDpadMask(id, mask)) {
                            changed = true;
                        }
                    } else {
                        Control now = hitControlList(controls, x, y, true, true);
                        Integer newId = (now != null && !now.toggleMode) ? now.id : null;
                        if (touchState.pointerMoveHold(id, newId)) {
                            changed = true;
                        }
                    }
                }
                if (changed) {
                    emitCurrentState();
                    invalidate();
                }
                return true;
            }

            case MotionEvent.ACTION_UP:
            case MotionEvent.ACTION_POINTER_UP:
            case MotionEvent.ACTION_CANCEL: {
                if (action == MotionEvent.ACTION_CANCEL) {
                    resetAllInputsAndNotify();
                    return true;
                }
                boolean changed = false;
                if (pid == leftStick.pointerId) {
                    resetStick(leftStick);
                    changed = true;
                }
                if (pid == rightStick.pointerId) {
                    resetStick(rightStick);
                    changed = true;
                }
                if (touchState.releasePointer(pid)) {
                    changed = true;
                }
                if (changed) {
                    emitCurrentState();
                    invalidate();
                }
                return true;
            }
        }
        return true;
    }

    private boolean handleEditTouch(MotionEvent ev) {
        int action = ev.getActionMasked();
        float x = ev.getX();
        float y = ev.getY();

        if (action == MotionEvent.ACTION_DOWN) {
            Control tb = hitControlList(editButtons, x, y, false, false);
            if (tb != null) {
                triggerTouchHaptic(18, 95);
                if (tb.id == EDIT_DONE) {
                    saveCustomizations();
                    recomputeDpadZone();
                    editMode = false;
                    selectedControl = null;
                    selectedStick = null;
                    notifyGyroState();
                    invalidate();
                } else if (tb.id == EDIT_RESET) {
                    resetCurrentCustomizations();
                } else if (tb.id == EDIT_SIZE_DOWN) {
                    adjustSelectedScale(-0.12f);
                } else if (tb.id == EDIT_SIZE_UP) {
                    adjustSelectedScale(0.12f);
                } else if (tb.id == EDIT_TOGGLE_MODE && selectedControl != null) {
                    selectedControl.toggleMode = !selectedControl.toggleMode;
                    if (touchState.isToggledOn(selectedControl.id)) {
                        touchState.toggle(selectedControl.id);
                    }
                    invalidate();
                }
                return true;
            }

            Control hit = hitControlList(controls, x, y, true, false);
            if (hit != null) {
                selectedControl = hit;
                selectedStick = null;
                draggingInEdit = true;
                dragOffsetX = hit.cx - x;
                dragOffsetY = hit.cy - y;
                triggerTouchHaptic(14, 70);
                invalidate();
                return true;
            }
            if (hitStick(leftStick, x, y)) {
                selectedStick = leftStick;
                selectedControl = null;
                draggingInEdit = true;
                dragOffsetX = leftStick.baseX - x;
                dragOffsetY = leftStick.baseY - y;
                triggerTouchHaptic(14, 70);
                invalidate();
                return true;
            }
            if (hitStick(rightStick, x, y)) {
                selectedStick = rightStick;
                selectedControl = null;
                draggingInEdit = true;
                dragOffsetX = rightStick.baseX - x;
                dragOffsetY = rightStick.baseY - y;
                triggerTouchHaptic(14, 70);
                invalidate();
                return true;
            }
            return true;
        }

        if (action == MotionEvent.ACTION_MOVE && draggingInEdit) {
            float margin = 20f * density;
            float nx = Math.max(safeLeft + margin, Math.min(getWidth() - safeRight - margin, x + dragOffsetX));
            float ny = Math.max(safeTop + getHeight() * 0.17f, Math.min(getHeight() - safeBottom - margin, y + dragOffsetY));
            if (selectedControl != null) {
                selectedControl.cx = nx;
                selectedControl.cy = ny;
                selectedControl.syncRect();
                if (selectedControl.isDpadButton()) recomputeDpadZone();
                invalidate();
            } else if (selectedStick != null) {
                selectedStick.baseX = nx;
                selectedStick.baseY = ny;
                selectedStick.knobX = nx;
                selectedStick.knobY = ny;
                invalidate();
            }
            return true;
        }

        if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
            draggingInEdit = false;
        }
        return true;
    }

    private void adjustSelectedScale(float delta) {
        if (selectedControl != null) {
            selectedControl.scale = Math.max(0.6f, Math.min(1.85f, selectedControl.scale + delta));
            selectedControl.syncRect();
            if (selectedControl.isDpadButton()) recomputeDpadZone();
            invalidate();
        } else if (selectedStick != null) {
            selectedStick.scale = Math.max(0.65f, Math.min(1.65f, selectedStick.scale + delta));
            invalidate();
        }
    }

    private void notifyGyroState() {
        if (callback != null) callback.onGyroStateChanged(shouldRunGyroSensor());
    }

    private void handleHudAction(int id) {
        triggerTouchHaptic(20, 100);
        if (id == SPECIAL_TOGGLE_STYLE) {
            style = (style == STYLE_PS) ? STYLE_XBOX : STYLE_PS;
            if (callback != null) callback.onStyleToggled(style);
            invalidate();
        } else if (id == SPECIAL_CYCLE_LAYOUT) {
            resetAllInputsAndNotify();
            layoutMode = (layoutMode + 1) % 3;
            rebuildLayout(getWidth(), getHeight());
            notifyGyroState();
            emitCurrentState();
            invalidate();
        } else if (id == SPECIAL_EDIT_MODE) {
            resetAllInputsAndNotify();
            editMode = true;
            notifyGyroState();
            for (Control c : controls) {
                if (c.id == BTN_R1) {
                    selectedControl = c;
                    break;
                }
            }
            invalidate();
        } else if (id == SPECIAL_TOGGLE_GYRO) {
            if (!gyroSupported) return;
            gyroEnabled = !gyroEnabled;
            motionSteer.reset();
            rebuildLayout(getWidth(), getHeight());
            notifyGyroState();
            emitCurrentState();
            invalidate();
        } else if (id == SPECIAL_GYRO_CAL) {
            motionSteer.calibrateToCurrent();
            emitCurrentState();
            invalidate();
        } else if (id == SPECIAL_RECONNECT && callback != null) {
            callback.onReconnectRequested();
        } else if (id == SPECIAL_EXIT && callback != null) {
            resetAllInputsAndNotify();
            callback.onExitRequested();
        }
    }

    public void emitCurrentState() {
        int buttons = touchState.combinedDpadMask();
        int lt = 0;
        int rt = 0;
        for (Control c : controls) {
            if (!c.isGameButton() || c.isDpadButton()) continue;
            if (!touchState.isActive(c.id, c.toggleMode)) continue;
            if (c.id > 0) buttons |= c.id;
            else if (c.id == SPECIAL_L2) lt = 255;
            else if (c.id == SPECIAL_R2) rt = 255;
        }

        float lxF = (shouldRunGyroSensor() && !leftStick.active) ? motionSteer.getSteer() : leftStick.normX;
        float lyF = leftStick.normY;
        short lx = (short) Math.max(-32767, Math.min(32767, Math.round(lxF * 32767f)));
        short ly = (short) Math.max(-32767, Math.min(32767, Math.round(lyF * 32767f)));
        short rx = (short) Math.max(-32767, Math.min(32767, Math.round(rightStick.normX * 32767f)));
        short ry = (short) Math.max(-32767, Math.min(32767, Math.round(rightStick.normY * 32767f)));

        if (callback != null) {
            callback.onStateChanged(buttons, lt, rt, lx, ly, rx, ry);
        }
    }

    @Override
    protected void onDraw(Canvas canvas) {
        int w = getWidth(), h = getHeight();
        int accent = (playerSlot == 2) ? 0xFFFB923C : 0xFF38BDF8;

        canvas.drawColor(editMode ? 0xFF0B1120 : 0xFF070B14);

        hudPaint.setTextSize(Math.min(w, h) * 0.034f);
        if (editMode) {
            hudPaint.setColor(0xFFFBBF24);
            String selName = selectedControl != null
                    ? (style == STYLE_PS ? selectedControl.psLabel : selectedControl.xbLabel)
                    : (selectedStick != null ? (selectedStick == leftStick ? "Left Stick" : "Right Stick") : "Tap any button");
            canvas.drawText("EDIT MODE · Drag to move · Selected: " + selName, w * 0.5f, safeTop + h * 0.21f, hudPaint);
        } else {
            int col = !connected ? 0xFFF59E0B : (inputStale ? 0xFFFBBF24 : accent);
            hudPaint.setColor(col);
            String label;
            if (connected) {
                label = "PLAYER " + playerSlot + " · " + (pingMs > 0 ? pingMs + " ms" : "CONNECTED")
                        + (inputStale ? " · STALE" : "")
                        + (shouldRunGyroSensor() ? " · GYRO" : "");
            } else {
                label = statusText;
            }
            canvas.drawText(label, w * 0.5f, safeTop + h * 0.19f, hudPaint);
        }

        drawStick(canvas, leftStick, accent, "L", editMode && selectedStick == leftStick);
        drawStick(canvas, rightStick, accent, "R", editMode && selectedStick == rightStick);

        int dpadMask = touchState.combinedDpadMask();
        for (Control c : controls) {
            if (editMode && !c.isGameButton()) continue;
            boolean active = c.isDpadButton()
                    ? (dpadMask & c.id) != 0
                    : touchState.isActive(c.id, c.toggleMode);
            drawControl(canvas, c, accent, editMode && selectedControl == c, active);
        }

        if (editMode) {
            for (Control eb : editButtons) {
                if (eb.id == EDIT_TOGGLE_MODE) {
                    if (selectedControl != null) {
                        String m = selectedControl.toggleMode ? "Mode: TOGGLE (On/Off)" : "Mode: HOLD (Normal)";
                        eb.psLabel = m;
                        eb.xbLabel = m;
                        eb.psColor = selectedControl.toggleMode ? 0xFFD97706 : 0xFF0369A1;
                        eb.xbColor = eb.psColor;
                    } else {
                        eb.psLabel = "Tap button for Hold/Toggle";
                        eb.xbLabel = eb.psLabel;
                        eb.psColor = 0xFF334155;
                        eb.xbColor = 0xFF334155;
                    }
                }
                drawControl(canvas, eb, 0xFFFBBF24, false, false);
            }
        }
    }

    private void drawControl(Canvas canvas, Control c, int accent, boolean isSelected, boolean active) {
        int baseCol = (style == STYLE_PS) ? c.psColor : c.xbColor;
        String lbl = (style == STYLE_PS) ? c.psLabel : c.xbLabel;
        if (c.id == SPECIAL_TOGGLE_GYRO && gyroEnabled) baseCol = 0xFFEA580C;
        if (c.id == SPECIAL_TOGGLE_GYRO && !gyroSupported) baseCol = 0xFF334155;

        boolean toggledOn = c.toggleMode && touchState.isToggledOn(c.id);
        int activeFill = toggledOn ? 0xFFF59E0B : (c.isCircle ? baseCol : accent);

        if (c.isCircle) {
            float rad = c.r * c.scale;
            fillPaint.setColor(active ? activeFill : 0xFF111827);
            canvas.drawCircle(c.cx, c.cy, rad, fillPaint);

            strokePaint.setColor(toggledOn ? 0xFFFDE68A : baseCol);
            strokePaint.setStrokeWidth(active ? 2.5f * density : 1.5f * density);
            canvas.drawCircle(c.cx, c.cy, rad, strokePaint);

            if (isSelected) {
                canvas.drawCircle(c.cx, c.cy, rad + 4f * density, dashPaint);
            }

            textPaint.setColor(active ? (toggledOn ? 0xFF050811 : Color.WHITE) : baseCol);
            textPaint.setTextSize(rad * (lbl.length() > 2 ? 0.50f : 0.84f));
            Paint.FontMetrics fm = textPaint.getFontMetrics();
            canvas.drawText(lbl, c.cx, c.cy - (fm.ascent + fm.descent) / 2f, textPaint);

            if (c.toggleMode) {
                drawToggleBadge(canvas, c.cx + rad * 0.68f, c.cy - rad * 0.68f, rad * 0.30f, toggledOn);
            }
        } else if (c.rect != null) {
            float rad = c.rect.height() * 0.3f;
            fillPaint.setColor(active ? activeFill : baseCol);
            canvas.drawRoundRect(c.rect, rad, rad, fillPaint);

            strokePaint.setColor(active ? Color.WHITE : (c.toggleMode ? 0xFFFBBF24 : 0x5594A3B8));
            strokePaint.setStrokeWidth(c.toggleMode ? 1.8f * density : 1.1f * density);
            canvas.drawRoundRect(c.rect, rad, rad, strokePaint);

            if (isSelected) {
                float p = 3.5f * density;
                tmpRect.set(c.rect.left - p, c.rect.top - p, c.rect.right + p, c.rect.bottom + p);
                canvas.drawRoundRect(tmpRect, rad + p * 0.5f, rad + p * 0.5f, dashPaint);
            }

            textPaint.setColor(active ? 0xFF050811 : Color.WHITE);
            textPaint.setTextSize(c.rect.height() * (lbl.length() > 14 ? 0.27f : 0.34f));
            Paint.FontMetrics fm = textPaint.getFontMetrics();
            canvas.drawText(lbl, c.cx, c.cy - (fm.ascent + fm.descent) / 2f, textPaint);

            if (c.toggleMode) {
                drawToggleBadge(canvas, c.rect.right - 6f * density, c.rect.top + 6f * density,
                        Math.max(6f * density, c.rect.height() * 0.22f), toggledOn);
            }
        }
    }

    private void drawToggleBadge(Canvas canvas, float bx, float by, float r, boolean on) {
        fillPaint.setColor(on ? 0xFF22C55E : 0xFFF59E0B);
        canvas.drawCircle(bx, by, r, fillPaint);
        badgePaint.setColor(0xFF050811);
        badgePaint.setTextSize(r * 1.35f);
        Paint.FontMetrics fm = badgePaint.getFontMetrics();
        canvas.drawText("T", bx, by - (fm.ascent + fm.descent) / 2f, badgePaint);
    }

    private void drawStick(Canvas canvas, Stick s, int accent, String label, boolean isSelected) {
        float rad = s.radius();
        if (rad <= 0) return;

        fillPaint.setColor(0xFF0F172A);
        canvas.drawCircle(s.baseX, s.baseY, rad, fillPaint);

        strokePaint.setColor(s.active ? accent : 0x5594A3B8);
        strokePaint.setStrokeWidth(s.active ? 2.2f * density : 1.3f * density);
        canvas.drawCircle(s.baseX, s.baseY, rad, strokePaint);

        if (isSelected) {
            canvas.drawCircle(s.baseX, s.baseY, rad + 4f * density, dashPaint);
        }

        float knobR = rad * 0.42f;
        fillPaint.setColor(s.active ? accent : 0xFF334155);
        canvas.drawCircle(s.knobX, s.knobY, knobR, fillPaint);

        strokePaint.setColor(Color.WHITE);
        strokePaint.setStrokeWidth(1.2f * density);
        canvas.drawCircle(s.knobX, s.knobY, knobR, strokePaint);

        textPaint.setColor(s.active ? 0xFF050811 : 0xFFCBD5E1);
        textPaint.setTextSize(knobR * 0.72f);
        Paint.FontMetrics fm = textPaint.getFontMetrics();
        canvas.drawText(label, s.knobX, s.knobY - (fm.ascent + fm.descent) / 2f, textPaint);
    }
}
