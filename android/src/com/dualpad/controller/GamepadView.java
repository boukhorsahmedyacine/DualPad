package com.dualpad.controller;

import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.DashPathEffect;
import android.graphics.Paint;
import android.graphics.RectF;
import android.os.Build;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.util.SparseArray;
import android.view.MotionEvent;
import android.view.View;

import java.util.ArrayList;
import java.util.List;

/**
 * Hardware-accelerated multi-touch landscape gamepad canvas.
 * Features:
 * - PlayStation (△ ○ × □) and Xbox (Y B A X) styles
 * - Full Dual-Stick / Racing (Blur + Gyro) / Fighting layouts
 * - Live EDIT MODE: drag any button or analog stick anywhere, resize (-/+),
 *   and switch ANY button between HOLD (normal) and TOGGLE (click ON / click OFF, e.g. R1 sprint!)
 * - Automatically persists custom positions, sizes, and Hold/Toggle modes per layout!
 */
public class GamepadView extends View {

    public interface ReportCallback {
        void onStateChanged(int buttons, int lt, int rt, short lx, short ly, short rx, short ry);
        void onExitRequested();
    }

    public static final int STYLE_PS = 0;
    public static final int STYLE_XBOX = 1;

    public static final int LAYOUT_FULL = 0;     // FIFA / PES / GTA / DualStick
    public static final int LAYOUT_RACING = 1;   // Blur / Forza (huge L2/R2 + Nitro + optional Gyro)
    public static final int LAYOUT_FIGHTING = 2; // Tekken / MK (huge D-Pad + big face buttons)

    // XUSB button bitmasks (exact match with ViGEmBus)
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
    private static final int BTN_A = 0x1000; // Cross
    private static final int BTN_B = 0x2000; // Circle
    private static final int BTN_X = 0x4000; // Square
    private static final int BTN_Y = 0x8000; // Triangle

    // Special virtual IDs
    private static final int SPECIAL_L2 = -1;
    private static final int SPECIAL_R2 = -2;
    private static final int SPECIAL_TOGGLE_STYLE = -10;
    private static final int SPECIAL_CYCLE_LAYOUT = -11;
    private static final int SPECIAL_TOGGLE_GYRO = -12;
    private static final int SPECIAL_EXIT = -13;
    private static final int SPECIAL_EDIT_MODE = -14;

    // Edit-mode toolbar buttons
    private static final int EDIT_DONE = -20;
    private static final int EDIT_RESET = -21;
    private static final int EDIT_SIZE_DOWN = -22;
    private static final int EDIT_SIZE_UP = -23;
    private static final int EDIT_TOGGLE_MODE = -24;

    private static class Control {
        int id; // >0 = XUSB bit, -1/-2 = L2/R2, <=-10 = HUD/Edit
        boolean isCircle;
        float cx, cy, r;
        float rw, rh; // for rect controls
        float scale = 1.0f;
        RectF rect;
        String psLabel;
        String xbLabel;
        int psColor;
        int xbColor;
        boolean pressed;     // live physical press (Hold mode)
        boolean toggleMode;  // true = click ON / click OFF (e.g. R1 sprint!)
        boolean toggledOn;   // current latched state when toggleMode == true

        boolean isGameButton() {
            return id > 0 || id == SPECIAL_L2 || id == SPECIAL_R2;
        }

        boolean isActiveOutput() {
            return toggleMode ? toggledOn : pressed;
        }

        void syncRect() {
            if (!isCircle) {
                float hw = (rw * scale) / 2f;
                float hh = (rh * scale) / 2f;
                rect = new RectF(cx - hw, cy - hh, cx + hw, cy + hh);
            }
        }
    }

    private static class Stick {
        String key;
        float baseX, baseY, baseRadius;
        float scale = 1.0f;
        float knobX, knobY;
        float normX, normY; // -1..1
        int pointerId = -1;
        boolean active;

        float radius() {
            return baseRadius * scale;
        }
    }

    private final ReportCallback callback;
    private final Vibrator vibrator;
    private final SharedPreferences layoutPrefs;
    private final List<Control> controls = new ArrayList<>();
    private final List<Control> editButtons = new ArrayList<>();
    private final SparseArray<Control> pointerControls = new SparseArray<>();
    private final Stick leftStick = new Stick();
    private final Stick rightStick = new Stick();

    private int style = STYLE_PS;
    private int layoutMode = LAYOUT_FULL;
    private int playerSlot = 1;
    private int pingMs = 0;
    private boolean gyroEnabled = false;
    private float gyroSteer = 0f;

    // Layout Edit Mode state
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

    public GamepadView(Context ctx, int initialStyle, int initialLayout, ReportCallback cb) {
        super(ctx);
        this.style = initialStyle;
        this.layoutMode = initialLayout;
        this.callback = cb;
        this.vibrator = (Vibrator) ctx.getSystemService(Context.VIBRATOR_SERVICE);
        this.layoutPrefs = ctx.getSharedPreferences("dualpad_custom_layout", Context.MODE_PRIVATE);

        leftStick.key = "lstick";
        rightStick.key = "rstick";

        strokePaint.setStyle(Paint.Style.STROKE);
        dashPaint.setStyle(Paint.Style.STROKE);
        dashPaint.setColor(0xFFFBBF24);
        dashPaint.setStrokeWidth(4.5f);
        dashPaint.setPathEffect(new DashPathEffect(new float[]{14f, 10f}, 0f));

        textPaint.setTextAlign(Paint.Align.CENTER);
        textPaint.setFakeBoldText(true);
        hudPaint.setTextAlign(Paint.Align.CENTER);
        hudPaint.setFakeBoldText(true);
        badgePaint.setTextAlign(Paint.Align.CENTER);
        badgePaint.setFakeBoldText(true);
    }

    public void setPlayerInfo(int slot, int rtt) {
        if (slot > 0) this.playerSlot = slot;
        if (rtt > 0) this.pingMs = rtt;
        postInvalidate();
    }

    public void setStyle(int newStyle) {
        if (newStyle == STYLE_PS || newStyle == STYLE_XBOX) {
            this.style = newStyle;
            postInvalidate();
        }
    }

    public boolean isGyroEnabled() {
        return gyroEnabled && !editMode;
    }

    public void setGyroSteer(float steer) {
        this.gyroSteer = Math.max(-1f, Math.min(1f, steer));
        if (isGyroEnabled() && !leftStick.active) {
            emitCurrentState();
            postInvalidate();
        }
    }

    public void triggerHaptic(int durationMs, int amplitude) {
        if (vibrator == null || !vibrator.hasVibrator()) return;
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                int amp = Math.max(1, Math.min(255, amplitude));
                vibrator.vibrate(VibrationEffect.createOneShot(durationMs, amp));
            } else {
                vibrator.vibrate(durationMs);
            }
        } catch (Exception ignored) {
        }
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
        pointerControls.clear();
        leftStick.pointerId = -1;
        rightStick.pointerId = -1;
        selectedControl = null;
        selectedStick = null;

        float u = Math.min(w, h);

        // Normal top HUD bar
        float hudY = h * 0.07f;
        float hudH = u * 0.095f;
        addRect(controls, SPECIAL_EXIT, w * 0.305f, hudY, w * 0.068f, hudH, "✕", "✕", 0xFF334155, 0xFF334155);
        addRect(controls, SPECIAL_TOGGLE_STYLE, w * 0.395f, hudY, w * 0.095f, hudH, "PS △○", "XB AB", 0xFF1E3A5F, 0xFF14532D);
        String layLbl = layoutMode == LAYOUT_RACING ? "RACING" : layoutMode == LAYOUT_FIGHTING ? "FIGHT" : "DUAL";
        addRect(controls, SPECIAL_CYCLE_LAYOUT, w * 0.50f, hudY, w * 0.095f, hudH, layLbl, layLbl, 0xFF312E81, 0xFF312E81);
        addRect(controls, SPECIAL_EDIT_MODE, w * 0.605f, hudY, w * 0.095f, hudH, "✎ EDIT", "✎ EDIT", 0xFF854D0E, 0xFF854D0E);
        if (layoutMode == LAYOUT_RACING) {
            addRect(controls, SPECIAL_TOGGLE_GYRO, w * 0.70f, hudY, w * 0.082f, hudH, "GYRO", "GYRO", 0xFF7C2D12, 0xFF7C2D12);
        }

        // Edit Mode Floating Toolbar (only visible when editMode == true)
        float ebY = h * 0.085f;
        float ebH = u * 0.11f;
        addRect(editButtons, EDIT_DONE, w * 0.13f, ebY, w * 0.14f, ebH, "✓ DONE", "✓ DONE", 0xFF16A34A, 0xFF16A34A);
        addRect(editButtons, EDIT_SIZE_DOWN, w * 0.31f, ebY, w * 0.085f, ebH, "Size −", "Size −", 0xFF1E293B, 0xFF1E293B);
        addRect(editButtons, EDIT_SIZE_UP, w * 0.41f, ebY, w * 0.085f, ebH, "Size +", "Size +", 0xFF1E293B, 0xFF1E293B);
        addRect(editButtons, EDIT_TOGGLE_MODE, w * 0.60f, ebY, w * 0.24f, ebH, "Mode: HOLD", "Mode: HOLD", 0xFF0369A1, 0xFF0369A1);
        addRect(editButtons, EDIT_RESET, w * 0.86f, ebY, w * 0.14f, ebH, "↺ RESET", "↺ RESET", 0xFF991B1B, 0xFF991B1B);

        // Shoulder & Trigger Buttons
        if (layoutMode == LAYOUT_RACING) {
            addRect(controls, SPECIAL_L2, w * 0.10f, h * 0.16f, w * 0.16f, u * 0.18f, "L2 BRAKE", "LT BRAKE", 0xFFDC2626, 0xFFDC2626);
            addRect(controls, SPECIAL_R2, w * 0.90f, h * 0.16f, w * 0.16f, u * 0.18f, "R2 GAS", "RT GAS", 0xFF16A34A, 0xFF16A34A);
            addRect(controls, BTN_L1, w * 0.22f, h * 0.15f, w * 0.082f, u * 0.115f, "L1", "LB", 0xFF334155, 0xFF334155);
            addRect(controls, BTN_R1, w * 0.78f, h * 0.15f, w * 0.082f, u * 0.115f, "R1", "RB", 0xFF334155, 0xFF334155);
        } else {
            addRect(controls, SPECIAL_L2, w * 0.085f, h * 0.11f, w * 0.125f, u * 0.13f, "L2", "LT", 0xFF1E293B, 0xFF1E293B);
            addRect(controls, BTN_L1, w * 0.205f, h * 0.11f, w * 0.10f, u * 0.12f, "L1", "LB", 0xFF334155, 0xFF334155);
            addRect(controls, BTN_R1, w * 0.795f, h * 0.11f, w * 0.10f, u * 0.12f, "R1", "RB", 0xFF334155, 0xFF334155);
            addRect(controls, SPECIAL_R2, w * 0.915f, h * 0.11f, w * 0.125f, u * 0.13f, "R2", "RT", 0xFF1E293B, 0xFF1E293B);
        }

        // Center Select / Home / Start
        float midY = h * 0.87f;
        addRect(controls, BTN_BACK, w * 0.42f, midY, w * 0.085f, u * 0.10f, "SHARE", "BACK", 0xFF1E293B, 0xFF1E293B);
        addCircle(controls, BTN_GUIDE, w * 0.50f, midY, u * 0.062f, "HOME", "X", 0xFF0EA5E9, 0xFF22C55E);
        addRect(controls, BTN_START, w * 0.58f, midY, w * 0.085f, u * 0.10f, "OPT", "START", 0xFF1E293B, 0xFF1E293B);

        // Left Side: Sticks & D-Pad
        leftStick.scale = 1.0f;
        rightStick.scale = 1.0f;
        if (layoutMode == LAYOUT_FIGHTING) {
            float dcx = w * 0.18f, dcy = h * 0.56f, dstep = u * 0.165f, dr = u * 0.11f;
            addCircle(controls, BTN_DPAD_UP, dcx, dcy - dstep, dr, "▲", "▲", 0xFF334155, 0xFF334155);
            addCircle(controls, BTN_DPAD_DOWN, dcx, dcy + dstep, dr, "▼", "▼", 0xFF334155, 0xFF334155);
            addCircle(controls, BTN_DPAD_LEFT, dcx - dstep, dcy, dr, "◀", "◀", 0xFF334155, 0xFF334155);
            addCircle(controls, BTN_DPAD_RIGHT, dcx + dstep, dcy, dr, "▶", "▶", 0xFF334155, 0xFF334155);
            leftStick.baseRadius = 0;
            rightStick.baseRadius = 0;
        } else if (layoutMode == LAYOUT_RACING) {
            leftStick.baseX = w * 0.19f;
            leftStick.baseY = h * 0.62f;
            leftStick.baseRadius = u * 0.24f;
            rightStick.baseRadius = 0;
        } else {
            leftStick.baseX = w * 0.145f;
            leftStick.baseY = h * 0.45f;
            leftStick.baseRadius = u * 0.175f;

            float dcx = w * 0.28f, dcy = h * 0.74f, dstep = u * 0.105f, dr = u * 0.068f;
            addCircle(controls, BTN_DPAD_UP, dcx, dcy - dstep, dr, "▲", "▲", 0xFF1E293B, 0xFF1E293B);
            addCircle(controls, BTN_DPAD_DOWN, dcx, dcy + dstep, dr, "▼", "▼", 0xFF1E293B, 0xFF1E293B);
            addCircle(controls, BTN_DPAD_LEFT, dcx - dstep, dcy, dr, "◀", "◀", 0xFF1E293B, 0xFF1E293B);
            addCircle(controls, BTN_DPAD_RIGHT, dcx + dstep, dcy, dr, "▶", "▶", 0xFF1E293B, 0xFF1E293B);

            rightStick.baseX = w * 0.71f;
            rightStick.baseY = h * 0.74f;
            rightStick.baseRadius = u * 0.145f;

            addCircle(controls, BTN_L3, w * 0.075f, h * 0.80f, u * 0.058f, "L3", "LS", 0xFF1E293B, 0xFF1E293B);
            addCircle(controls, BTN_R3, w * 0.925f, h * 0.80f, u * 0.058f, "R3", "RS", 0xFF1E293B, 0xFF1E293B);
        }

        // Right Side: Face Buttons
        float fcx = layoutMode == LAYOUT_FULL ? w * 0.855f : w * 0.81f;
        float fcy = layoutMode == LAYOUT_FULL ? h * 0.44f : h * 0.58f;
        float fstep = layoutMode == LAYOUT_FULL ? u * 0.145f : u * 0.165f;
        float fr = layoutMode == LAYOUT_FULL ? u * 0.095f : u * 0.11f;

        addCircle(controls, BTN_Y, fcx, fcy - fstep, fr, "△", "Y", 0xFF10B981, 0xFFEAB308);
        addCircle(controls, BTN_B, fcx + fstep, fcy, fr, "○", "B", 0xFFEF4444, 0xFFEF4444);
        addCircle(controls, BTN_A, fcx, fcy + fstep, fr, "×", "A", 0xFF3B82F6, 0xFF22C55E);
        addCircle(controls, BTN_X, fcx - fstep, fcy, fr, "□", "X", 0xFFEC4899, 0xFF3B82F6);

        // Apply saved custom positions, sizes, and Hold/Toggle modes!
        loadCustomizations(w, h);
        leftStick.knobX = leftStick.baseX;
        leftStick.knobY = leftStick.baseY;
        rightStick.knobX = rightStick.baseX;
        rightStick.knobY = rightStick.baseY;
    }

    private void loadCustomizations(int w, int h) {
        String p = prefPrefix();
        for (Control c : controls) {
            if (!c.isGameButton()) continue;
            String k = p + "c_" + c.id;
            if (layoutPrefs.contains(k + "_x")) {
                c.cx = layoutPrefs.getFloat(k + "_x", c.cx / w) * w;
                c.cy = layoutPrefs.getFloat(k + "_y", c.cy / h) * h;
            }
            c.scale = layoutPrefs.getFloat(k + "_s", 1.0f);
            c.toggleMode = layoutPrefs.getBoolean(k + "_t", false);
            c.syncRect();
        }
        loadStickCustom(leftStick, w, h);
        loadStickCustom(rightStick, w, h);
    }

    private void loadStickCustom(Stick s, int w, int h) {
        if (s.baseRadius <= 0) return;
        String k = prefPrefix() + s.key;
        if (layoutPrefs.contains(k + "_x")) {
            s.baseX = layoutPrefs.getFloat(k + "_x", s.baseX / w) * w;
            s.baseY = layoutPrefs.getFloat(k + "_y", s.baseY / h) * h;
        }
        s.scale = layoutPrefs.getFloat(k + "_s", 1.0f);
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

    private Control hitControlList(List<Control> list, float x, float y, boolean gameOnly) {
        for (int i = list.size() - 1; i >= 0; i--) {
            Control c = list.get(i);
            if (gameOnly && !c.isGameButton()) continue;
            if (c.isCircle) {
                float rad = c.r * c.scale * 1.15f;
                float dx = x - c.cx, dy = y - c.cy;
                if (dx * dx + dy * dy <= rad * rad) return c;
            } else if (c.rect != null) {
                if (x >= c.rect.left - 8 && x <= c.rect.right + 8 && y >= c.rect.top - 8 && y <= c.rect.bottom + 8) {
                    return c;
                }
            }
        }
        return null;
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

                Control c = hitControlList(controls, x, y, false);
                if (c != null) {
                    if (c.id <= -10) {
                        handleHudAction(c.id);
                        return true;
                    }
                    if (c.toggleMode) {
                        // Click once -> ON, click again -> OFF!
                        c.toggledOn = !c.toggledOn;
                        triggerHaptic(c.toggledOn ? 28 : 16, c.toggledOn ? 160 : 80);
                    } else {
                        c.pressed = true;
                        pointerControls.put(pid, c);
                        triggerHaptic(18, 95);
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
                    } else {
                        Control prev = pointerControls.get(id);
                        Control now = hitControlList(controls, x, y, true);
                        if (prev != now && (now == null || !now.toggleMode)) {
                            if (prev != null) prev.pressed = false;
                            if (now != null) {
                                now.pressed = true;
                                pointerControls.put(id, now);
                            } else {
                                pointerControls.remove(id);
                            }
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
                    resetStick(leftStick);
                    resetStick(rightStick);
                    for (Control c : controls) c.pressed = false;
                    pointerControls.clear();
                } else {
                    if (pid == leftStick.pointerId) resetStick(leftStick);
                    if (pid == rightStick.pointerId) resetStick(rightStick);
                    Control c = pointerControls.get(pid);
                    if (c != null) {
                        c.pressed = false;
                        pointerControls.remove(pid);
                    }
                }
                emitCurrentState();
                invalidate();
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
            // Check edit toolbar buttons first
            Control tb = hitControlList(editButtons, x, y, false);
            if (tb != null) {
                triggerHaptic(20, 110);
                if (tb.id == EDIT_DONE) {
                    saveCustomizations();
                    editMode = false;
                    selectedControl = null;
                    selectedStick = null;
                    invalidate();
                } else if (tb.id == EDIT_RESET) {
                    resetCurrentCustomizations();
                } else if (tb.id == EDIT_SIZE_DOWN) {
                    adjustSelectedScale(-0.12f);
                } else if (tb.id == EDIT_SIZE_UP) {
                    adjustSelectedScale(0.12f);
                } else if (tb.id == EDIT_TOGGLE_MODE && selectedControl != null) {
                    selectedControl.toggleMode = !selectedControl.toggleMode;
                    selectedControl.toggledOn = false;
                    invalidate();
                }
                return true;
            }

            // Select & start dragging a button or analog stick
            Control hit = hitControlList(controls, x, y, true);
            if (hit != null) {
                selectedControl = hit;
                selectedStick = null;
                draggingInEdit = true;
                dragOffsetX = hit.cx - x;
                dragOffsetY = hit.cy - y;
                triggerHaptic(14, 70);
                invalidate();
                return true;
            }
            if (hitStick(leftStick, x, y)) {
                selectedStick = leftStick;
                selectedControl = null;
                draggingInEdit = true;
                dragOffsetX = leftStick.baseX - x;
                dragOffsetY = leftStick.baseY - y;
                triggerHaptic(14, 70);
                invalidate();
                return true;
            }
            if (hitStick(rightStick, x, y)) {
                selectedStick = rightStick;
                selectedControl = null;
                draggingInEdit = true;
                dragOffsetX = rightStick.baseX - x;
                dragOffsetY = rightStick.baseY - y;
                triggerHaptic(14, 70);
                invalidate();
                return true;
            }
            return true;
        }

        if (action == MotionEvent.ACTION_MOVE && draggingInEdit) {
            float margin = 36f;
            float nx = Math.max(margin, Math.min(getWidth() - margin, x + dragOffsetX));
            float ny = Math.max(getHeight() * 0.16f, Math.min(getHeight() - margin, y + dragOffsetY));
            if (selectedControl != null) {
                selectedControl.cx = nx;
                selectedControl.cy = ny;
                selectedControl.syncRect();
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
            invalidate();
        } else if (selectedStick != null) {
            selectedStick.scale = Math.max(0.65f, Math.min(1.65f, selectedStick.scale + delta));
            invalidate();
        }
    }

    private void handleHudAction(int id) {
        triggerHaptic(22, 120);
        if (id == SPECIAL_TOGGLE_STYLE) {
            style = (style == STYLE_PS) ? STYLE_XBOX : STYLE_PS;
            invalidate();
        } else if (id == SPECIAL_CYCLE_LAYOUT) {
            layoutMode = (layoutMode + 1) % 3;
            rebuildLayout(getWidth(), getHeight());
            emitCurrentState();
            invalidate();
        } else if (id == SPECIAL_EDIT_MODE) {
            // Release all live inputs safely while editing layout
            resetStick(leftStick);
            resetStick(rightStick);
            for (Control c : controls) {
                c.pressed = false;
                c.toggledOn = false;
            }
            pointerControls.clear();
            emitCurrentState();
            editMode = true;
            // Pre-select R1 so user immediately sees the Hold/Toggle button!
            for (Control c : controls) {
                if (c.id == BTN_R1) {
                    selectedControl = c;
                    break;
                }
            }
            invalidate();
        } else if (id == SPECIAL_TOGGLE_GYRO) {
            gyroEnabled = !gyroEnabled;
            invalidate();
        } else if (id == SPECIAL_EXIT && callback != null) {
            callback.onExitRequested();
        }
    }

    public void emitCurrentState() {
        int buttons = 0;
        int lt = 0;
        int rt = 0;
        for (Control c : controls) {
            if (!c.isActiveOutput()) continue;
            if (c.id > 0) buttons |= c.id;
            else if (c.id == SPECIAL_L2) lt = 255;
            else if (c.id == SPECIAL_R2) rt = 255;
        }

        float lxF = (isGyroEnabled() && !leftStick.active) ? gyroSteer : leftStick.normX;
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

        // Status line
        hudPaint.setColor(editMode ? 0xFFFBBF24 : accent);
        hudPaint.setTextSize(Math.min(w, h) * 0.036f);
        if (editMode) {
            String selName = selectedControl != null
                    ? (style == STYLE_PS ? selectedControl.psLabel : selectedControl.xbLabel)
                    : (selectedStick != null ? (selectedStick == leftStick ? "Left Stick" : "Right Stick") : "Tap any button");
            canvas.drawText("EDIT MODE · Drag to move · Selected: " + selName, w * 0.5f, h * 0.21f, hudPaint);
        } else {
            String status = "PLAYER " + playerSlot + "  ·  " + (pingMs > 0 ? pingMs + " ms" : "LIVE")
                    + (gyroEnabled ? "  ·  GYRO ON" : "");
            canvas.drawText(status, w * 0.5f, h * 0.18f, hudPaint);
        }

        // Draw Sticks
        drawStick(canvas, leftStick, accent, "L", editMode && selectedStick == leftStick);
        drawStick(canvas, rightStick, accent, "R", editMode && selectedStick == rightStick);

        // Draw Game + HUD Buttons
        for (Control c : controls) {
            if (editMode && !c.isGameButton()) continue;
            drawControl(canvas, c, accent, editMode && selectedControl == c);
        }

        // Draw Edit Toolbar on top when in Edit Mode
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
                drawControl(canvas, eb, 0xFFFBBF24, false);
            }
        }
    }

    private void drawControl(Canvas canvas, Control c, int accent, boolean isSelected) {
        int baseCol = (style == STYLE_PS) ? c.psColor : c.xbColor;
        String lbl = (style == STYLE_PS) ? c.psLabel : c.xbLabel;
        if (c.id == SPECIAL_TOGGLE_GYRO && gyroEnabled) baseCol = 0xFFEA580C;

        boolean active = c.isActiveOutput();
        int activeFill = c.toggleMode && c.toggledOn ? 0xFFF59E0B : (c.isCircle ? baseCol : accent);

        if (c.isCircle) {
            float rad = c.r * c.scale;
            fillPaint.setColor(active ? activeFill : 0xFF111827);
            canvas.drawCircle(c.cx, c.cy, rad, fillPaint);

            strokePaint.setColor(c.toggleMode && c.toggledOn ? 0xFFFDE68A : baseCol);
            strokePaint.setStrokeWidth(active ? 6f : 3.5f);
            canvas.drawCircle(c.cx, c.cy, rad, strokePaint);

            if (isSelected) {
                canvas.drawCircle(c.cx, c.cy, rad + 10f, dashPaint);
            }

            textPaint.setColor(active ? (c.toggleMode && c.toggledOn ? 0xFF050811 : Color.WHITE) : baseCol);
            textPaint.setTextSize(rad * (lbl.length() > 2 ? 0.50f : 0.84f));
            Paint.FontMetrics fm = textPaint.getFontMetrics();
            canvas.drawText(lbl, c.cx, c.cy - (fm.ascent + fm.descent) / 2f, textPaint);

            // Toggle mode badge
            if (c.toggleMode) {
                drawToggleBadge(canvas, c.cx + rad * 0.68f, c.cy - rad * 0.68f, rad * 0.30f, c.toggledOn);
            }
        } else if (c.rect != null) {
            float rad = c.rect.height() * 0.3f;
            fillPaint.setColor(active ? activeFill : baseCol);
            canvas.drawRoundRect(c.rect, rad, rad, fillPaint);

            strokePaint.setColor(active ? Color.WHITE : (c.toggleMode ? 0xFFFBBF24 : 0x5594A3B8));
            strokePaint.setStrokeWidth(c.toggleMode ? 3.5f : 2.5f);
            canvas.drawRoundRect(c.rect, rad, rad, strokePaint);

            if (isSelected) {
                RectF sel = new RectF(c.rect.left - 8f, c.rect.top - 8f, c.rect.right + 8f, c.rect.bottom + 8f);
                canvas.drawRoundRect(sel, rad + 4f, rad + 4f, dashPaint);
            }

            textPaint.setColor(active ? 0xFF050811 : Color.WHITE);
            float ts = c.rect.height() * (lbl.length() > 14 ? 0.27f : 0.35f);
            textPaint.setTextSize(ts);
            Paint.FontMetrics fm = textPaint.getFontMetrics();
            canvas.drawText(lbl, c.cx, c.cy - (fm.ascent + fm.descent) / 2f, textPaint);

            if (c.toggleMode) {
                drawToggleBadge(canvas, c.rect.right - 14f, c.rect.top + 14f, Math.max(13f, c.rect.height() * 0.22f), c.toggledOn);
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
        strokePaint.setStrokeWidth(s.active ? 5f : 3f);
        canvas.drawCircle(s.baseX, s.baseY, rad, strokePaint);

        if (isSelected) {
            canvas.drawCircle(s.baseX, s.baseY, rad + 10f, dashPaint);
        }

        float knobR = rad * 0.42f;
        fillPaint.setColor(s.active ? accent : 0xFF334155);
        canvas.drawCircle(s.knobX, s.knobY, knobR, fillPaint);

        strokePaint.setColor(Color.WHITE);
        strokePaint.setStrokeWidth(2.5f);
        canvas.drawCircle(s.knobX, s.knobY, knobR, strokePaint);

        textPaint.setColor(s.active ? 0xFF050811 : 0xFFCBD5E1);
        textPaint.setTextSize(knobR * 0.72f);
        Paint.FontMetrics fm = textPaint.getFontMetrics();
        canvas.drawText(label, s.knobX, s.knobY - (fm.ascent + fm.descent) / 2f, textPaint);
    }
}
