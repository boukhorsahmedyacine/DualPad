package com.dualpad.controller;

import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.DashPathEffect;
import android.graphics.Paint;
import android.graphics.Rect;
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
import java.util.Collections;
import java.util.List;

/**
 * Hardware-accelerated multi-touch landscape gamepad canvas.
 * v1.2.0-beta.1 features (preserving all v1.1 stability fixes):
 * - 4-player color-coded accent identities (Blue/Green/Orange/Purple)
 * - True 8-way single-thumb D-Pad with diagonal rolling & center deadzone
 * - Reference-counted multi-finger button ownership
 * - Analog pressure L2/R2 triggers with live fill gauges & Analog/Digital edit toggle
 * - HOLD / TOGGLE / TURBO (5/8/10/12/15 Hz) button modes with monotonic timer
 * - Optional floating left joystick with home snap-back
 * - Optional hardware Volume-key L1/R1 mapping (OR-merged with touch)
 * - Safe cutout insets, API 29+ system gesture exclusion (<=200dp/edge), & back-guard toast
 * - Rotation-aware calibrated gyro steering with touch override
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
    private static final int SPECIAL_TOGGLE_VOL = -17;

    private static final int EDIT_DONE = -20;
    private static final int EDIT_RESET = -21;
    private static final int EDIT_SIZE_DOWN = -22;
    private static final int EDIT_SIZE_UP = -23;
    private static final int EDIT_TOGGLE_MODE = -24;
    private static final int EDIT_TURBO_HZ = -25;
    private static final int EDIT_TRIG_MODE = -26;
    private static final int EDIT_FLOAT_STICK = -27;

    private static final int MAX_MODE_BUTTONS = 16;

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
        int btnMode = ButtonModeLogic.MODE_HOLD;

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
        float renderX, renderY;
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
    private final AnalogTriggerLogic analogTriggers = new AnalogTriggerLogic();
    private final ButtonModeLogic buttonModes = new ButtonModeLogic(MAX_MODE_BUTTONS);
    private final FloatingStickLogic floatingLeft = new FloatingStickLogic();
    private final VolumeKeyLogic volumeKeys = new VolumeKeyLogic();

    private final List<Control> controls = new ArrayList<>();
    private final List<Control> editButtons = new ArrayList<>();
    private final Stick leftStick = new Stick();
    private final Stick rightStick = new Stick();
    private final Handler uiHandler = new Handler(Looper.getMainLooper());
    private final Runnable rumbleTimeoutTask = this::stopGameRumble;
    private boolean turboLoopRunning = false;
    private final Runnable turboTickTask = new Runnable() {
        @Override
        public void run() {
            if (!buttonModes.hasActiveTurbo()) {
                turboLoopRunning = false;
                return;
            }
            if (buttonModes.tick()) {
                emitCurrentState();
                invalidate();
            }
            uiHandler.postDelayed(this, 16L);
        }
    };

    private int style = STYLE_PS;
    private int layoutMode = LAYOUT_FULL;
    private int playerSlot = 0;
    private int pingMs = 0;
    private boolean inputStale = false;
    private boolean connected = false;
    private String statusText = "Connecting...";
    private boolean showReconnectButton = false;
    private String backGuardMessage = null;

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
        this.volumeKeys.setEnabled(layoutPrefs.getBoolean("vol_keys_enabled", false));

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

    private static int accentForSlot(int slot) {
        switch (slot) {
            case 1: return 0xFF3B82F6; // Blue
            case 2: return 0xFF22C55E; // Green
            case 3: return 0xFFF97316; // Orange
            case 4: return 0xFFA855F7; // Purple
            default: return 0xFF38BDF8;
        }
    }

    private static int buttonModeIndex(int controlId) {
        switch (controlId) {
            case BTN_DPAD_UP: return 0;
            case BTN_DPAD_DOWN: return 1;
            case BTN_DPAD_LEFT: return 2;
            case BTN_DPAD_RIGHT: return 3;
            case BTN_START: return 4;
            case BTN_BACK: return 5;
            case BTN_L3: return 6;
            case BTN_R3: return 7;
            case BTN_L1: return 8;
            case BTN_R1: return 9;
            case BTN_GUIDE: return 10;
            case BTN_A: return 11;
            case BTN_B: return 12;
            case BTN_X: return 13;
            case BTN_Y: return 14;
            case SPECIAL_L2: return 15;
            default: return -1;
        }
    }

    private static boolean supportsButtonMode(int controlId) {
        return controlId > 0 || controlId == SPECIAL_L2;
    }

    private static String modeShortName(int mode) {
        if (mode == ButtonModeLogic.MODE_TOGGLE) return "TOGGLE";
        if (mode == ButtonModeLogic.MODE_TURBO) return "TURBO";
        return "HOLD";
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

    private void updateGestureExclusion(int w, int h) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return;
        if (editMode || w <= 0 || h <= 0) {
            setSystemGestureExclusionRects(Collections.emptyList());
            return;
        }
        // Cap vertical exclusion height per edge to <= 200dp per Android framework policy.
        int maxH = Math.round(200f * density);
        int edgeW = Math.round(28f * density);
        int top = Math.max(0, (h - maxH) / 2);
        int bottom = Math.min(h, top + maxH);
        List<Rect> rects = new ArrayList<>(2);
        rects.add(new Rect(0, top, Math.min(w, edgeW), bottom));
        rects.add(new Rect(Math.max(0, w - edgeW), top, w, bottom));
        setSystemGestureExclusionRects(rects);
    }

    @Override
    protected void onDetachedFromWindow() {
        super.onDetachedFromWindow();
        stopTurboLoop();
        uiHandler.removeCallbacks(rumbleTimeoutTask);
        stopGameRumble();
    }

    private void ensureTurboLoop() {
        if (!turboLoopRunning && buttonModes.hasActiveTurbo()) {
            turboLoopRunning = true;
            uiHandler.postDelayed(turboTickTask, 16L);
        }
    }

    private void stopTurboLoop() {
        turboLoopRunning = false;
        uiHandler.removeCallbacks(turboTickTask);
    }

    public boolean isVolumeKeyModeEnabled() {
        return volumeKeys.isEnabled();
    }

    public boolean onHardwareVolumeKeyDown(int keyCode, int repeatCount) {
        if (editMode || !volumeKeys.isEnabled()) return false;
        boolean consumed = volumeKeys.onKeyDown(keyCode, repeatCount);
        if (consumed && repeatCount == 0) {
            emitCurrentState();
            postInvalidate();
        }
        return consumed;
    }

    public boolean onHardwareVolumeKeyUp(int keyCode) {
        if (!volumeKeys.isEnabled()) return false;
        boolean consumed = volumeKeys.onKeyUp(keyCode);
        if (consumed) {
            emitCurrentState();
            postInvalidate();
        }
        return consumed;
    }

    public void setBackGuardMessage(String msg) {
        this.backGuardMessage = msg;
        postInvalidate();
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
        stopTurboLoop();
        resetStick(leftStick);
        floatingLeft.reset();
        resetStick(rightStick);
        analogTriggers.reset();
        volumeKeys.clear();
        buttonModes.clearAll();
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

    @Override
    protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
        super.onLayout(changed, left, top, right, bottom);
        updateAccessibilityLayoutSummary();
    }

    private static Control findIn(List<Control> list, int id) {
        for (Control c : list) {
            if (c.id == id) return c;
        }
        return null;
    }

    private static char modeChar(int mode) {
        if (mode == ButtonModeLogic.MODE_TOGGLE) return 'T';
        if (mode == ButtonModeLogic.MODE_TURBO) return 'R';
        return 'H';
    }

    private void appendCtrlPoint(StringBuilder sb, String key, List<Control> list, int id, int ox, int oy) {
        Control c = findIn(list, id);
        if (c == null) return;
        sb.append('|').append(key).append('=')
                .append(Math.round(ox + c.cx)).append(',').append(Math.round(oy + c.cy));
    }

    private void appendCtrlRect(StringBuilder sb, String key, List<Control> list, int id, int ox, int oy) {
        Control c = findIn(list, id);
        if (c == null || c.rect == null) return;
        sb.append('|').append(key).append('=')
                .append(Math.round(ox + c.rect.left)).append(',')
                .append(Math.round(oy + c.rect.top)).append(',')
                .append(Math.round(ox + c.rect.right)).append(',')
                .append(Math.round(oy + c.rect.bottom));
    }

    private void updateAccessibilityLayoutSummary() {
        int w = getWidth();
        int h = getHeight();
        if (w <= 0 || h <= 0 || controls.isEmpty()) return;
        int[] loc = new int[2];
        getLocationOnScreen(loc);
        int ox = loc[0];
        int oy = loc[1];

        String layLbl = layoutMode == LAYOUT_RACING ? "RACING"
                : layoutMode == LAYOUT_FIGHTING ? "FIGHT" : "DUAL";
        Control cA = findIn(controls, BTN_A);
        Control cB = findIn(controls, BTN_B);
        Control cX = findIn(controls, BTN_X);
        Control cY = findIn(controls, BTN_Y);

        StringBuilder sb = new StringBuilder(384);
        sb.append("dualpad_canvas")
                .append("|layout=").append(layLbl)
                .append("|edit=").append(editMode ? 1 : 0)
                .append("|vol=").append(volumeKeys.isEnabled() ? 1 : 0)
                .append("|float=").append(floatingLeft.isFloatingEnabled() ? 1 : 0)
                .append("|trig=").append(analogTriggers.getMode() == AnalogTriggerLogic.MODE_ANALOG ? 'A' : 'D')
                .append("|turbo=").append(buttonModes.getTurboHz())
                .append("|mA=").append(cA != null ? modeChar(cA.btnMode) : 'H')
                .append("|mB=").append(cB != null ? modeChar(cB.btnMode) : 'H')
                .append("|mX=").append(cX != null ? modeChar(cX.btnMode) : 'H')
                .append("|mY=").append(cY != null ? modeChar(cY.btnMode) : 'H');

        appendCtrlPoint(sb, "A", controls, BTN_A, ox, oy);
        appendCtrlPoint(sb, "B", controls, BTN_B, ox, oy);
        appendCtrlPoint(sb, "X", controls, BTN_X, ox, oy);
        appendCtrlPoint(sb, "Y", controls, BTN_Y, ox, oy);
        if (leftStick.baseRadius > 0f) {
            sb.append("|LS=")
                    .append(Math.round(ox + leftStick.baseX)).append(',')
                    .append(Math.round(oy + leftStick.baseY)).append(',')
                    .append(Math.round(leftStick.radius()));
        }
        if (rightStick.baseRadius > 0f) {
            sb.append("|RS=")
                    .append(Math.round(ox + rightStick.baseX)).append(',')
                    .append(Math.round(oy + rightStick.baseY)).append(',')
                    .append(Math.round(rightStick.radius()));
        }
        appendCtrlRect(sb, "L2", controls, SPECIAL_L2, ox, oy);
        appendCtrlRect(sb, "R2", controls, SPECIAL_R2, ox, oy);
        appendCtrlPoint(sb, "HUD_EDIT", controls, SPECIAL_EDIT_MODE, ox, oy);
        appendCtrlPoint(sb, "HUD_VOL", controls, SPECIAL_TOGGLE_VOL, ox, oy);
        appendCtrlPoint(sb, "HUD_LAYOUT", controls, SPECIAL_CYCLE_LAYOUT, ox, oy);
        appendCtrlPoint(sb, "EDIT_DONE", editButtons, EDIT_DONE, ox, oy);
        appendCtrlPoint(sb, "EDIT_MODE", editButtons, EDIT_TOGGLE_MODE, ox, oy);
        appendCtrlPoint(sb, "EDIT_FLOAT", editButtons, EDIT_FLOAT_STICK, ox, oy);
        appendCtrlPoint(sb, "EDIT_TRIG", editButtons, EDIT_TRIG_MODE, ox, oy);
        appendCtrlPoint(sb, "EDIT_TURBO", editButtons, EDIT_TURBO_HZ, ox, oy);
        appendCtrlPoint(sb, "EDIT_RESET", editButtons, EDIT_RESET, ox, oy);

        float sw = Math.max(1f, w - safeLeft - safeRight);
        float sh = Math.max(1f, h - safeTop - safeBottom);
        sb.append("|FLOAT_ZONE=")
                .append(Math.round(ox + safeLeft + sw * 0.34f)).append(',')
                .append(Math.round(oy + safeTop + sh * 0.36f));

        setContentDescription(sb.toString());
    }

    private String prefPrefix() {
        return "L" + layoutMode + "_";
    }

    private void rebuildLayout(int w, int h) {
        if (w <= 0 || h <= 0) return;
        stopTurboLoop();
        controls.clear();
        editButtons.clear();
        resetStick(leftStick);
        resetStick(rightStick);
        analogTriggers.reset();
        buttonModes.clearAll();
        touchState.resetHoldsAndDpad();
        selectedControl = null;
        selectedStick = null;

        float sx = safeLeft;
        float sy = safeTop;
        float sw = Math.max(1f, w - safeLeft - safeRight);
        float sh = Math.max(1f, h - safeTop - safeBottom);
        float u = Math.min(sw, sh);

        // Top HUD bar inside safe bounds (non-overlapping across 16:9 and 20:9)
        float hudY = sy + sh * 0.075f;
        float hudH = Math.max(30f * density, u * 0.092f);
        addRect(controls, SPECIAL_EXIT, sx + sw * 0.23f, hudY, sw * 0.060f, hudH, "✕", "✕", 0xFF334155, 0xFF334155);
        addRect(controls, SPECIAL_TOGGLE_STYLE, sx + sw * 0.315f, hudY, sw * 0.092f, hudH, "PS △○", "XB AB", 0xFF1E3A5F, 0xFF14532D);
        String layLbl = layoutMode == LAYOUT_RACING ? "RACING" : layoutMode == LAYOUT_FIGHTING ? "FIGHT" : "DUAL";
        addRect(controls, SPECIAL_CYCLE_LAYOUT, sx + sw * 0.415f, hudY, sw * 0.092f, hudH, layLbl, layLbl, 0xFF312E81, 0xFF312E81);
        addRect(controls, SPECIAL_EDIT_MODE, sx + sw * 0.512f, hudY, sw * 0.082f, hudH, "EDIT", "EDIT", 0xFF854D0E, 0xFF854D0E);
        addRect(controls, SPECIAL_TOGGLE_VOL, sx + sw * 0.600f, hudY, sw * 0.076f, hudH, "VOL", "VOL", 0xFF334155, 0xFF334155);
        if (layoutMode == LAYOUT_RACING) {
            addRect(controls, SPECIAL_TOGGLE_GYRO, sx + sw * 0.688f, hudY, sw * 0.080f, hudH, "GYRO", "GYRO", 0xFF7C2D12, 0xFF7C2D12);
            if (gyroEnabled) {
                addRect(controls, SPECIAL_GYRO_CAL, sx + sw * 0.772f, hudY, sw * 0.070f, hudH, "CAL", "CAL", 0xFF0F766E, 0xFF0F766E);
            }
        }
        updateReconnectVisibility();

        // Edit Mode Toolbar (clean single compact row)
        float ebY = sy + sh * 0.082f;
        float ebH = Math.max(32f * density, u * 0.098f);
        addRect(editButtons, EDIT_DONE, sx + sw * 0.08f, ebY, sw * 0.11f, ebH, "DONE", "DONE", 0xFF16A34A, 0xFF16A34A);
        addRect(editButtons, EDIT_SIZE_DOWN, sx + sw * 0.195f, ebY, sw * 0.085f, ebH, "Size −", "Size −", 0xFF1E293B, 0xFF1E293B);
        addRect(editButtons, EDIT_SIZE_UP, sx + sw * 0.288f, ebY, sw * 0.085f, ebH, "Size +", "Size +", 0xFF1E293B, 0xFF1E293B);
        addRect(editButtons, EDIT_TOGGLE_MODE, sx + sw * 0.435f, ebY, sw * 0.18f, ebH, "Mode: HOLD", "Mode: HOLD", 0xFF0369A1, 0xFF0369A1);
        addRect(editButtons, EDIT_TURBO_HZ, sx + sw * 0.585f, ebY, sw * 0.10f, ebH, "10Hz", "10Hz", 0xFF6D28D9, 0xFF6D28D9);
        addRect(editButtons, EDIT_TRIG_MODE, sx + sw * 0.695f, ebY, sw * 0.10f, ebH, "TRIG:A", "TRIG:A", 0xFF0F766E, 0xFF0F766E);
        addRect(editButtons, EDIT_FLOAT_STICK, sx + sw * 0.80f, ebY, sw * 0.092f, ebH, "FLT:OFF", "FLT:OFF", 0xFF334155, 0xFF334155);
        addRect(editButtons, EDIT_RESET, sx + sw * 0.915f, ebY, sw * 0.105f, ebH, "RESET", "RESET", 0xFF991B1B, 0xFF991B1B);

        // Shoulder & Trigger Buttons
        if (layoutMode == LAYOUT_RACING) {
            addRect(controls, SPECIAL_L2, sx + sw * 0.10f, sy + sh * 0.20f, sw * 0.16f, u * 0.20f, "L2 BRAKE", "LT BRAKE", 0xFF7F1D1D, 0xFF7F1D1D);
            addRect(controls, SPECIAL_R2, sx + sw * 0.90f, sy + sh * 0.20f, sw * 0.16f, u * 0.20f, "R2 GAS", "RT GAS", 0xFF14532D, 0xFF14532D);
            addRect(controls, BTN_L1, sx + sw * 0.225f, sy + sh * 0.18f, sw * 0.075f, u * 0.11f, "L1", "LB", 0xFF334155, 0xFF334155);
            addRect(controls, BTN_R1, sx + sw * 0.775f, sy + sh * 0.18f, sw * 0.075f, u * 0.11f, "R1", "RB", 0xFF334155, 0xFF334155);
        } else {
            addRect(controls, SPECIAL_L2, sx + sw * 0.085f, sy + sh * 0.14f, sw * 0.125f, u * 0.15f, "L2", "LT", 0xFF1E293B, 0xFF1E293B);
            addRect(controls, BTN_L1, sx + sw * 0.205f, sy + sh * 0.13f, sw * 0.095f, u * 0.115f, "L1", "LB", 0xFF334155, 0xFF334155);
            addRect(controls, BTN_R1, sx + sw * 0.795f, sy + sh * 0.13f, sw * 0.095f, u * 0.115f, "R1", "RB", 0xFF334155, 0xFF334155);
            addRect(controls, SPECIAL_R2, sx + sw * 0.915f, sy + sh * 0.14f, sw * 0.125f, u * 0.15f, "R2", "RT", 0xFF1E293B, 0xFF1E293B);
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
        leftStick.renderX = leftStick.baseX;
        leftStick.renderY = leftStick.baseY;
        leftStick.knobX = leftStick.baseX;
        leftStick.knobY = leftStick.baseY;
        floatingLeft.configure(
                leftStick.baseX, leftStick.baseY, Math.max(1f, leftStick.radius()),
                sx + 10f * density, sx + sw * 0.46f,
                sy + sh * 0.24f, h - safeBottom - 12f * density
        );
        rightStick.renderX = rightStick.baseX;
        rightStick.renderY = rightStick.baseY;
        rightStick.knobX = rightStick.baseX;
        rightStick.knobY = rightStick.baseY;
        updateGestureExclusion(w, h);
        updateAccessibilityLayoutSummary();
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
        boolean defaultAnalog = (layoutMode != LAYOUT_FIGHTING);
        analogTriggers.setMode(layoutPrefs.getBoolean(p + "trig_analog", defaultAnalog)
                ? AnalogTriggerLogic.MODE_ANALOG : AnalogTriggerLogic.MODE_DIGITAL);
        buttonModes.setTurboHz(layoutPrefs.getInt(p + "turbo_hz", 10));
        floatingLeft.setFloatingEnabled(layoutPrefs.getBoolean(p + "float_stick", false));

        for (Control c : controls) {
            if (!c.isGameButton()) continue;
            String k = p + "c_" + c.id;
            if (layoutPrefs.contains(k + "_x")) {
                c.cx = clampCoord(layoutPrefs.getFloat(k + "_x", c.cx / w) * w, w, true);
                c.cy = clampCoord(layoutPrefs.getFloat(k + "_y", c.cy / h) * h, h, false);
            }
            c.scale = Math.max(0.6f, Math.min(1.85f, layoutPrefs.getFloat(k + "_s", 1.0f)));
            // Migrate legacy v1.1 "_t" toggle boolean cleanly into "_m" mode int.
            if (layoutPrefs.contains(k + "_m")) {
                c.btnMode = layoutPrefs.getInt(k + "_m", ButtonModeLogic.MODE_HOLD);
            } else if (layoutPrefs.getBoolean(k + "_t", false)) {
                c.btnMode = ButtonModeLogic.MODE_TOGGLE;
            } else {
                c.btnMode = ButtonModeLogic.MODE_HOLD;
            }
            int bIdx = buttonModeIndex(c.id);
            if (bIdx >= 0) buttonModes.setMode(bIdx, c.btnMode);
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
        ed.putBoolean(p + "trig_analog", analogTriggers.getMode() == AnalogTriggerLogic.MODE_ANALOG);
        ed.putInt(p + "turbo_hz", buttonModes.getTurboHz());
        ed.putBoolean(p + "float_stick", floatingLeft.isFloatingEnabled());
        for (Control c : controls) {
            if (!c.isGameButton()) continue;
            String k = p + "c_" + c.id;
            ed.putFloat(k + "_x", c.cx / w);
            ed.putFloat(k + "_y", c.cy / h);
            ed.putFloat(k + "_s", c.scale);
            ed.putInt(k + "_m", c.btnMode);
            ed.putBoolean(k + "_t", c.btnMode == ButtonModeLogic.MODE_TOGGLE);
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

    private Control findControlById(int id) {
        for (Control c : controls) {
            if (c.id == id) return c;
        }
        return null;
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
        s.renderX = s.baseX;
        s.renderY = s.baseY;
        s.knobX = s.baseX + dx;
        s.knobY = s.baseY + dy;
        s.normX = dx / rad;
        s.normY = -dy / rad;
    }

    private void syncLeftStickFromFloating() {
        float rad = leftStick.radius();
        leftStick.renderX = floatingLeft.getAnchorX();
        leftStick.renderY = floatingLeft.getAnchorY();
        leftStick.normX = floatingLeft.getNormX();
        leftStick.normY = floatingLeft.getNormY();
        leftStick.knobX = leftStick.renderX + leftStick.normX * rad;
        leftStick.knobY = leftStick.renderY - leftStick.normY * rad;
    }

    private void resetStick(Stick s) {
        s.pointerId = -1;
        s.active = false;
        s.renderX = s.baseX;
        s.renderY = s.baseY;
        s.knobX = s.baseX;
        s.knobY = s.baseY;
        s.normX = 0f;
        s.normY = 0f;
    }

    private float triggerRatioFor(Control c, float y) {
        if (c == null || c.rect == null) return 1f;
        float h = c.rect.bottom - c.rect.top;
        if (h <= 1f) return 1f;
        return Math.max(0f, Math.min(1f, (y - c.rect.top) / h));
    }

    private void syncTurboStatesFromTouch() {
        for (Control c : controls) {
            if (c.btnMode == ButtonModeLogic.MODE_TURBO) {
                int bIdx = buttonModeIndex(c.id);
                if (bIdx >= 0 && !touchState.isHeld(c.id)) {
                    buttonModes.onPhysicalUp(bIdx);
                }
            }
        }
        if (!buttonModes.hasActiveTurbo()) {
            stopTurboLoop();
        }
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
                    if (floatingLeft.isFloatingEnabled()) {
                        floatingLeft.onDown(x, y);
                        syncLeftStickFromFloating();
                    } else {
                        updateStick(leftStick, x, y);
                    }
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
                    if (c.id == SPECIAL_L2 && c.btnMode == ButtonModeLogic.MODE_HOLD) {
                        analogTriggers.pressLeft(pid, triggerRatioFor(c, y));
                        triggerTouchHaptic(16, 85);
                    } else if (c.id == SPECIAL_R2) {
                        analogTriggers.pressRight(pid, triggerRatioFor(c, y));
                        triggerTouchHaptic(16, 85);
                    } else if (c.btnMode == ButtonModeLogic.MODE_TOGGLE) {
                        boolean on = touchState.toggle(c.id);
                        triggerTouchHaptic(on ? 26 : 16, on ? 150 : 75);
                    } else if (c.btnMode == ButtonModeLogic.MODE_TURBO) {
                        touchState.pointerDownHold(pid, c.id);
                        int bIdx = buttonModeIndex(c.id);
                        if (bIdx >= 0) buttonModes.onPhysicalDown(bIdx);
                        ensureTurboLoop();
                        triggerTouchHaptic(14, 75);
                    } else {
                        touchState.pointerDownHold(pid, c.id);
                        triggerTouchHaptic(16, 85);
                    }
                    emitCurrentState();
                    invalidate();
                    return true;
                }

                // Floating left joystick activation in open left-half region
                if (floatingLeft.isFloatingEnabled()
                        && leftStick.pointerId == -1
                        && leftStick.baseRadius > 0
                        && floatingLeft.isWithinActivationRegion(x, y)) {
                    leftStick.pointerId = pid;
                    leftStick.active = true;
                    floatingLeft.onDown(x, y);
                    syncLeftStickFromFloating();
                    emitCurrentState();
                    invalidate();
                }
                return true;
            }

            case MotionEvent.ACTION_MOVE: {
                boolean changed = false;
                Control l2Ctrl = findControlById(SPECIAL_L2);
                Control r2Ctrl = findControlById(SPECIAL_R2);
                for (int i = 0; i < ev.getPointerCount(); i++) {
                    int id = ev.getPointerId(i);
                    float x = ev.getX(i);
                    float y = ev.getY(i);
                    if (id == leftStick.pointerId) {
                        if (floatingLeft.isFloatingEnabled()) {
                            floatingLeft.onMove(x, y);
                            syncLeftStickFromFloating();
                        } else {
                            updateStick(leftStick, x, y);
                        }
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
                        boolean trigMoved = analogTriggers.movePointer(
                                id, triggerRatioFor(l2Ctrl, y), triggerRatioFor(r2Ctrl, y));
                        if (trigMoved) {
                            changed = true;
                        } else if (!analogTriggers.isPointerTracking(id)) {
                            Control now = hitControlList(controls, x, y, true, true);
                            Integer newId = (now != null && now.id != SPECIAL_R2
                                    && !(now.id == SPECIAL_L2 && now.btnMode == ButtonModeLogic.MODE_HOLD)
                                    && now.btnMode != ButtonModeLogic.MODE_TOGGLE) ? now.id : null;
                            if (touchState.pointerMoveHold(id, newId)) {
                                if (now != null && now.btnMode == ButtonModeLogic.MODE_TURBO) {
                                    int bIdx = buttonModeIndex(now.id);
                                    if (bIdx >= 0) buttonModes.onPhysicalDown(bIdx);
                                    ensureTurboLoop();
                                }
                                changed = true;
                            }
                        }
                    }
                }
                if (changed) {
                    syncTurboStatesFromTouch();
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
                    floatingLeft.reset();
                    resetStick(leftStick);
                    changed = true;
                }
                if (pid == rightStick.pointerId) {
                    resetStick(rightStick);
                    changed = true;
                }
                if (analogTriggers.releasePointer(pid)) {
                    changed = true;
                }
                if (touchState.releasePointer(pid)) {
                    syncTurboStatesFromTouch();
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
                    updateGestureExclusion(getWidth(), getHeight());
                    notifyGyroState();
                    updateAccessibilityLayoutSummary();
                    invalidate();
                } else if (tb.id == EDIT_RESET) {
                    resetCurrentCustomizations();
                } else if (tb.id == EDIT_SIZE_DOWN) {
                    adjustSelectedScale(-0.12f);
                    updateAccessibilityLayoutSummary();
                } else if (tb.id == EDIT_SIZE_UP) {
                    adjustSelectedScale(0.12f);
                    updateAccessibilityLayoutSummary();
                } else if (tb.id == EDIT_TOGGLE_MODE && selectedControl != null && supportsButtonMode(selectedControl.id)) {
                    int next = (selectedControl.btnMode + 1) % 3;
                    selectedControl.btnMode = next;
                    if (touchState.isToggledOn(selectedControl.id)) {
                        touchState.toggle(selectedControl.id);
                    }
                    int bIdx = buttonModeIndex(selectedControl.id);
                    if (bIdx >= 0) buttonModes.setMode(bIdx, next);
                    updateAccessibilityLayoutSummary();
                    invalidate();
                } else if (tb.id == EDIT_TURBO_HZ) {
                    int[] rates = ButtonModeLogic.SUPPORTED_TURBO_HZ;
                    int cur = buttonModes.getTurboHz();
                    int nextIdx = 0;
                    for (int i = 0; i < rates.length; i++) {
                        if (rates[i] == cur) { nextIdx = (i + 1) % rates.length; break; }
                    }
                    buttonModes.setTurboHz(rates[nextIdx]);
                    updateAccessibilityLayoutSummary();
                    invalidate();
                } else if (tb.id == EDIT_TRIG_MODE) {
                    int nextMode = (analogTriggers.getMode() == AnalogTriggerLogic.MODE_ANALOG)
                            ? AnalogTriggerLogic.MODE_DIGITAL : AnalogTriggerLogic.MODE_ANALOG;
                    analogTriggers.setMode(nextMode);
                    updateAccessibilityLayoutSummary();
                    invalidate();
                } else if (tb.id == EDIT_FLOAT_STICK) {
                    floatingLeft.setFloatingEnabled(!floatingLeft.isFloatingEnabled());
                    updateAccessibilityLayoutSummary();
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
                selectedStick.renderX = nx;
                selectedStick.renderY = ny;
                selectedStick.knobX = nx;
                selectedStick.knobY = ny;
                if (selectedStick == leftStick) {
                    floatingLeft.configure(
                            nx, ny, Math.max(1f, leftStick.radius()),
                            safeLeft + 10f * density, getWidth() * 0.46f,
                            safeTop + getHeight() * 0.24f, getHeight() - safeBottom - 12f * density
                    );
                }
                invalidate();
            }
            return true;
        }

        if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
            draggingInEdit = false;
            updateAccessibilityLayoutSummary();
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
            updateGestureExclusion(getWidth(), getHeight());
            notifyGyroState();
            for (Control c : controls) {
                if (c.id == BTN_R1) {
                    selectedControl = c;
                    break;
                }
            }
            updateAccessibilityLayoutSummary();
            invalidate();
        } else if (id == SPECIAL_TOGGLE_VOL) {
            boolean next = !volumeKeys.isEnabled();
            volumeKeys.setEnabled(next);
            layoutPrefs.edit().putBoolean("vol_keys_enabled", next).apply();
            emitCurrentState();
            updateAccessibilityLayoutSummary();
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
        int buttons = touchState.combinedDpadMask() | volumeKeys.getButtonMask();
        int lt = analogTriggers.getLeftValue();
        int rt = analogTriggers.getRightValue();
        for (Control c : controls) {
            if (!c.isGameButton() || c.isDpadButton()) continue;
            int bIdx = buttonModeIndex(c.id);
            boolean active;
            if (c.btnMode == ButtonModeLogic.MODE_TURBO && bIdx >= 0) {
                active = buttonModes.isOutputActive(bIdx);
            } else {
                active = touchState.isActive(c.id, c.btnMode == ButtonModeLogic.MODE_TOGGLE);
            }
            if (!active) continue;
            if (c.id > 0) buttons |= c.id;
            else if (c.id == SPECIAL_L2 && c.btnMode != ButtonModeLogic.MODE_HOLD) lt = 255;
        }

        float lxF = shouldRunGyroSensor()
                ? motionSteer.resolveSteerWithTouchOverride(leftStick.active, leftStick.normX)
                : leftStick.normX;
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
        int accent = accentForSlot(playerSlot);

        canvas.drawColor(editMode ? 0xFF0B1120 : 0xFF070B14);

        hudPaint.setTextSize(Math.min(w, h) * 0.032f);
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
                        + (shouldRunGyroSensor() ? " · GYRO" : "")
                        + (volumeKeys.isEnabled() ? " · VOL" : "");
            } else {
                label = statusText;
            }
            canvas.drawText(label, w * 0.5f, safeTop + h * 0.19f, hudPaint);
        }

        drawStick(canvas, leftStick, accent, "L", editMode && selectedStick == leftStick);
        drawStick(canvas, rightStick, accent, "R", editMode && selectedStick == rightStick);

        int dpadMask = touchState.combinedDpadMask();
        int volMask = volumeKeys.getButtonMask();
        for (Control c : controls) {
            if (editMode && !c.isGameButton()) continue;
            boolean active;
            if (c.isDpadButton()) {
                active = (dpadMask & c.id) != 0;
            } else if (c.id == SPECIAL_L2) {
                active = (analogTriggers.getLeftValue() > 0) || touchState.isActive(c.id, c.btnMode == ButtonModeLogic.MODE_TOGGLE);
            } else if (c.id == SPECIAL_R2) {
                active = analogTriggers.getRightValue() > 0;
            } else if (c.id == BTN_L1 || c.id == BTN_R1) {
                int bIdx = buttonModeIndex(c.id);
                boolean tAct = (c.btnMode == ButtonModeLogic.MODE_TURBO && bIdx >= 0)
                        ? buttonModes.isOutputActive(bIdx)
                        : touchState.isActive(c.id, c.btnMode == ButtonModeLogic.MODE_TOGGLE);
                active = tAct || ((volMask & c.id) != 0);
            } else {
                int bIdx = buttonModeIndex(c.id);
                active = (c.btnMode == ButtonModeLogic.MODE_TURBO && bIdx >= 0)
                        ? buttonModes.isOutputActive(bIdx)
                        : touchState.isActive(c.id, c.btnMode == ButtonModeLogic.MODE_TOGGLE);
            }
            drawControl(canvas, c, accent, editMode && selectedControl == c, active);
        }

        if (editMode) {
            for (Control eb : editButtons) {
                if (eb.id == EDIT_TOGGLE_MODE) {
                    if (selectedControl != null && supportsButtonMode(selectedControl.id)) {
                        String m = "Mode: " + modeShortName(selectedControl.btnMode);
                        eb.psLabel = m;
                        eb.xbLabel = m;
                        eb.psColor = selectedControl.btnMode == ButtonModeLogic.MODE_TURBO ? 0xFF7C3AED
                                : (selectedControl.btnMode == ButtonModeLogic.MODE_TOGGLE ? 0xFFD97706 : 0xFF0369A1);
                        eb.xbColor = eb.psColor;
                    } else {
                        eb.psLabel = "Mode: N/A";
                        eb.xbLabel = eb.psLabel;
                        eb.psColor = 0xFF334155;
                        eb.xbColor = 0xFF334155;
                    }
                } else if (eb.id == EDIT_TURBO_HZ) {
                    String hzLbl = buttonModes.getTurboHz() + "Hz";
                    eb.psLabel = hzLbl;
                    eb.xbLabel = hzLbl;
                } else if (eb.id == EDIT_TRIG_MODE) {
                    String tLbl = (analogTriggers.getMode() == AnalogTriggerLogic.MODE_ANALOG) ? "TRIG:ANLG" : "TRIG:DIG";
                    eb.psLabel = tLbl;
                    eb.xbLabel = tLbl;
                } else if (eb.id == EDIT_FLOAT_STICK) {
                    String fLbl = floatingLeft.isFloatingEnabled() ? "FLT:ON" : "FLT:OFF";
                    eb.psLabel = fLbl;
                    eb.xbLabel = fLbl;
                    eb.psColor = floatingLeft.isFloatingEnabled() ? 0xFF0284C7 : 0xFF334155;
                    eb.xbColor = eb.psColor;
                }
                drawControl(canvas, eb, 0xFFFBBF24, false, false);
            }
        }

        if (backGuardMessage != null && !backGuardMessage.isEmpty()) {
            hudPaint.setTextSize(Math.min(w, h) * 0.036f);
            float bw = Math.min(w * 0.72f, hudPaint.measureText(backGuardMessage) + 32f * density);
            float bh = Math.max(36f * density, h * 0.095f);
            float bx = (w - bw) / 2f;
            float by = h * 0.72f - bh / 2f;
            tmpRect.set(bx, by, bx + bw, by + bh);
            fillPaint.setColor(0xE6111827);
            canvas.drawRoundRect(tmpRect, bh * 0.45f, bh * 0.45f, fillPaint);
            strokePaint.setColor(0xFFF59E0B);
            strokePaint.setStrokeWidth(1.5f * density);
            canvas.drawRoundRect(tmpRect, bh * 0.45f, bh * 0.45f, strokePaint);
            hudPaint.setColor(0xFFFDE68A);
            Paint.FontMetrics fm = hudPaint.getFontMetrics();
            canvas.drawText(backGuardMessage, w * 0.5f, by + bh / 2f - (fm.ascent + fm.descent) / 2f, hudPaint);
        }
    }

    private void drawControl(Canvas canvas, Control c, int accent, boolean isSelected, boolean active) {
        int baseCol = (style == STYLE_PS) ? c.psColor : c.xbColor;
        String lbl = (style == STYLE_PS) ? c.psLabel : c.xbLabel;
        if (c.id == SPECIAL_TOGGLE_GYRO && gyroEnabled) baseCol = 0xFFEA580C;
        if (c.id == SPECIAL_TOGGLE_GYRO && !gyroSupported) baseCol = 0xFF334155;
        if (c.id == SPECIAL_TOGGLE_VOL && volumeKeys.isEnabled()) baseCol = 0xFF0284C7;

        boolean toggledOn = (c.btnMode == ButtonModeLogic.MODE_TOGGLE) && touchState.isToggledOn(c.id);
        boolean isTurbo = (c.btnMode == ButtonModeLogic.MODE_TURBO);
        int activeFill = toggledOn ? 0xFFF59E0B : (isTurbo ? 0xFF8B5CF6 : (c.isCircle ? baseCol : accent));

        if (c.isCircle) {
            float rad = c.r * c.scale;
            fillPaint.setColor(active ? activeFill : 0xFF111827);
            canvas.drawCircle(c.cx, c.cy, rad, fillPaint);

            strokePaint.setColor(toggledOn ? 0xFFFDE68A : (isTurbo ? 0xFFC4B5FD : baseCol));
            strokePaint.setStrokeWidth(active ? 2.5f * density : 1.5f * density);
            canvas.drawCircle(c.cx, c.cy, rad, strokePaint);

            if (isSelected) {
                canvas.drawCircle(c.cx, c.cy, rad + 4f * density, dashPaint);
            }

            textPaint.setColor(active ? (toggledOn ? 0xFF050811 : Color.WHITE) : baseCol);
            textPaint.setTextSize(rad * (lbl.length() > 2 ? 0.50f : 0.84f));
            Paint.FontMetrics fm = textPaint.getFontMetrics();
            canvas.drawText(lbl, c.cx, c.cy - (fm.ascent + fm.descent) / 2f, textPaint);

            if (c.btnMode == ButtonModeLogic.MODE_TOGGLE) {
                drawModeBadge(canvas, c.cx + rad * 0.68f, c.cy - rad * 0.68f, rad * 0.30f, "T", toggledOn ? 0xFF22C55E : 0xFFF59E0B);
            } else if (isTurbo) {
                drawModeBadge(canvas, c.cx + rad * 0.68f, c.cy - rad * 0.68f, rad * 0.30f, "⚡", active ? 0xFFA855F7 : 0xFF7C3AED);
            }
        } else if (c.rect != null) {
            float rad = c.rect.height() * 0.28f;
            boolean isTrig = (c.id == SPECIAL_L2 || c.id == SPECIAL_R2);
            int trigVal = (c.id == SPECIAL_L2) ? analogTriggers.getLeftValue()
                    : (c.id == SPECIAL_R2) ? analogTriggers.getRightValue() : 0;

            fillPaint.setColor((active && !isTrig) ? activeFill : baseCol);
            canvas.drawRoundRect(c.rect, rad, rad, fillPaint);

            // Vertical analog fill gauge for L2/R2 triggers
            if (isTrig && trigVal > 0) {
                float pct = trigVal / 255f;
                float fillTop = c.rect.bottom - c.rect.height() * pct;
                tmpRect.set(c.rect.left, fillTop, c.rect.right, c.rect.bottom);
                fillPaint.setColor(c.id == SPECIAL_L2 ? 0xFFEF4444 : 0xFF22C55E);
                canvas.drawRoundRect(tmpRect, rad * 0.6f, rad * 0.6f, fillPaint);
                if (analogTriggers.getMode() == AnalogTriggerLogic.MODE_ANALOG) {
                    lbl = lbl + " " + Math.round(pct * 100f) + "%";
                }
            }

            strokePaint.setColor(active ? Color.WHITE : (c.btnMode != ButtonModeLogic.MODE_HOLD ? 0xFFFBBF24 : 0x5594A3B8));
            strokePaint.setStrokeWidth(c.btnMode != ButtonModeLogic.MODE_HOLD ? 1.8f * density : 1.1f * density);
            canvas.drawRoundRect(c.rect, rad, rad, strokePaint);

            if (isSelected) {
                float p = 3.5f * density;
                tmpRect.set(c.rect.left - p, c.rect.top - p, c.rect.right + p, c.rect.bottom + p);
                canvas.drawRoundRect(tmpRect, rad + p * 0.5f, rad + p * 0.5f, dashPaint);
            }

            textPaint.setColor((active && !isTrig) ? 0xFF050811 : Color.WHITE);
            textPaint.setTextSize(c.rect.height() * (lbl.length() > 11 ? 0.25f : 0.32f));
            Paint.FontMetrics fm = textPaint.getFontMetrics();
            canvas.drawText(lbl, c.cx, c.cy - (fm.ascent + fm.descent) / 2f, textPaint);

            if (c.btnMode == ButtonModeLogic.MODE_TOGGLE) {
                drawModeBadge(canvas, c.rect.right - 6f * density, c.rect.top + 6f * density,
                        Math.max(6f * density, c.rect.height() * 0.20f), "T", toggledOn ? 0xFF22C55E : 0xFFF59E0B);
            } else if (isTurbo) {
                drawModeBadge(canvas, c.rect.right - 6f * density, c.rect.top + 6f * density,
                        Math.max(6f * density, c.rect.height() * 0.20f), "⚡", active ? 0xFFA855F7 : 0xFF7C3AED);
            }
        }
    }

    private void drawModeBadge(Canvas canvas, float bx, float by, float r, String ch, int bg) {
        fillPaint.setColor(bg);
        canvas.drawCircle(bx, by, r, fillPaint);
        badgePaint.setColor(0xFF050811);
        badgePaint.setTextSize(r * 1.25f);
        Paint.FontMetrics fm = badgePaint.getFontMetrics();
        canvas.drawText(ch, bx, by - (fm.ascent + fm.descent) / 2f, badgePaint);
    }

    private void drawStick(Canvas canvas, Stick s, int accent, String label, boolean isSelected) {
        float rad = s.radius();
        if (rad <= 0) return;
        float bx = s.active ? s.renderX : s.baseX;
        float by = s.active ? s.renderY : s.baseY;

        fillPaint.setColor(0xFF0F172A);
        canvas.drawCircle(bx, by, rad, fillPaint);

        strokePaint.setColor(s.active ? accent : 0x5594A3B8);
        strokePaint.setStrokeWidth(s.active ? 2.2f * density : 1.3f * density);
        canvas.drawCircle(bx, by, rad, strokePaint);

        if (isSelected) {
            canvas.drawCircle(bx, by, rad + 4f * density, dashPaint);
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
