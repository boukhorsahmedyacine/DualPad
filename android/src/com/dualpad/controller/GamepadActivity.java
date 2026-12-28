package com.dualpad.controller;

import android.app.Activity;
import android.content.SharedPreferences;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.Display;
import android.view.KeyEvent;
import android.view.Surface;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.window.OnBackInvokedCallback;
import android.window.OnBackInvokedDispatcher;

import java.security.SecureRandom;

public class GamepadActivity extends Activity implements SensorEventListener {

    private GamepadView padView;
    private UdpGamepadClient udpClient;
    private SensorManager sensorManager;
    private Sensor accelSensor;
    private SharedPreferences prefs;
    private boolean accelRegistered = false;
    private final BackGuardLogic backGuard = new BackGuardLogic();
    private final Handler uiHandler = new Handler(Looper.getMainLooper());
    private final Runnable clearBackGuardTask = () -> {
        backGuard.reset();
        if (padView != null) {
            padView.setBackGuardMessage(null);
        }
    };
    private OnBackInvokedCallback backInvokedCallback = null;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            WindowManager.LayoutParams lp = getWindow().getAttributes();
            lp.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            getWindow().setAttributes(lp);
        }

        prefs = getSharedPreferences("dualpad_prefs", MODE_PRIVATE);

        int pairMode = getIntent().getIntExtra("pair_mode", ProtocolV11.PAIR_MODE_QR);
        String host = getIntent().getStringExtra("host");
        int port = getIntent().getIntExtra("port", 3460);
        int slot = getIntent().getIntExtra("slot", 0);
        long inviteId = getIntent().getLongExtra("invite_id", 0L);
        byte[] secretKey = getIntent().getByteArrayExtra("secret_key");
        int style = getIntent().getIntExtra("style", GamepadView.STYLE_PS);
        int layout = getIntent().getIntExtra("layout", GamepadView.LAYOUT_FULL);

        ProtocolV11.ConnectionConfig cfg = new ProtocolV11.ConnectionConfig(
                pairMode, host, port, slot, inviteId, secretKey, null
        );
        byte[] deviceId = loadOrCreateDeviceId();
        byte[] savedDeviceKey = loadSavedDeviceKeyFor(host, port);
        String deviceName = Build.MODEL != null ? Build.MODEL : "Android";

        padView = new GamepadView(this, style, layout, new GamepadView.ReportCallback() {
            @Override
            public void onStateChanged(int buttons, int lt, int rt, short lx, short ly, short rx, short ry) {
                if (udpClient != null) {
                    udpClient.sendReport(buttons, lt, rt, lx, ly, rx, ry);
                }
            }

            @Override
            public void onStyleToggled(int newStyle) {
                prefs.edit().putInt("style", newStyle).apply();
                if (udpClient != null) {
                    udpClient.sendStyleUpdate(newStyle);
                }
            }

            @Override
            public void onGyroStateChanged(boolean active) {
                updateAccelerometerRegistration(active);
            }

            @Override
            public void onReconnectRequested() {
                if (udpClient != null) {
                    udpClient.manualReconnect();
                }
            }

            @Override
            public void onExitRequested() {
                finish();
            }
        });
        setContentView(padView);
        hideSystemBars();

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            backInvokedCallback = this::handleBackWithGuard;
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    OnBackInvokedDispatcher.PRIORITY_DEFAULT, backInvokedCallback);
        }

        sensorManager = (SensorManager) getSystemService(SENSOR_SERVICE);
        if (sensorManager != null) {
            accelSensor = sensorManager.getDefaultSensor(Sensor.TYPE_ACCELEROMETER);
        }
        padView.setGyroSupported(accelSensor != null);

        udpClient = new UdpGamepadClient(cfg, style, deviceId, deviceName, savedDeviceKey, new UdpGamepadClient.Listener() {
            @Override
            public void onStateChanged(UdpGamepadClient.ConnState state, String message) {
                runOnUiThread(() -> {
                    boolean conn = state == UdpGamepadClient.ConnState.CONNECTED;
                    boolean showRec = state == UdpGamepadClient.ConnState.MANUALLY_DISCONNECTED;
                    padView.setConnectionStatus(conn, -1, conn ? -1 : 0, false, message, showRec);
                    if (!conn) {
                        padView.stopGameRumble();
                    }
                });
            }

            @Override
            public void onAssigned(int assignedSlot) {
                runOnUiThread(() -> padView.setConnectionStatus(true, assignedSlot, -1, false, null, false));
            }

            @Override
            public void onStyleChanged(int newStyle) {
                prefs.edit().putInt("style", newStyle).apply();
                runOnUiThread(() -> padView.setStyle(newStyle));
            }

            @Override
            public void onRumble(int largeMotor, int smallMotor) {
                runOnUiThread(() -> padView.updateGameRumble(largeMotor, smallMotor));
            }

            @Override
            public void onPing(int rttMs, boolean inputStale) {
                runOnUiThread(() -> padView.setConnectionStatus(true, -1, rttMs, inputStale, null, false));
            }

            @Override
            public void onDeviceKeyIssued(String pairedHost, int pairedPort, byte[] deviceKey) {
                prefs.edit()
                        .putString("paired_host", pairedHost)
                        .putInt("paired_port", pairedPort)
                        .putString("device_key_hex", ProtocolV11.bytesToHex(deviceKey))
                        .apply();
            }

            @Override
            public void onDeviceForgotten() {
                prefs.edit().remove("device_key_hex").apply();
            }
        });
        udpClient.start();
    }

    private void handleBackWithGuard() {
        if (backGuard.onBackPressed(System.nanoTime())) {
            uiHandler.removeCallbacks(clearBackGuardTask);
            if (padView != null) {
                padView.setBackGuardMessage(null);
                padView.resetAllInputsAndNotify();
            }
            finish();
        } else {
            uiHandler.removeCallbacks(clearBackGuardTask);
            if (padView != null) {
                padView.setBackGuardMessage("Press Back again to exit gamepad");
            }
            uiHandler.postDelayed(clearBackGuardTask, 2000L);
        }
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        handleBackWithGuard();
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (padView != null && padView.isVolumeKeyModeEnabled()
                && (keyCode == KeyEvent.KEYCODE_VOLUME_UP || keyCode == KeyEvent.KEYCODE_VOLUME_DOWN)) {
            int repeat = (event != null) ? event.getRepeatCount() : 0;
            if (padView.onHardwareVolumeKeyDown(keyCode, repeat)) {
                return true;
            }
        }
        return super.onKeyDown(keyCode, event);
    }

    @Override
    public boolean onKeyUp(int keyCode, KeyEvent event) {
        if (padView != null && padView.isVolumeKeyModeEnabled()
                && (keyCode == KeyEvent.KEYCODE_VOLUME_UP || keyCode == KeyEvent.KEYCODE_VOLUME_DOWN)) {
            if (padView.onHardwareVolumeKeyUp(keyCode)) {
                return true;
            }
        }
        return super.onKeyUp(keyCode, event);
    }

    private byte[] loadOrCreateDeviceId() {
        String existing = prefs.getString("device_id_hex", null);
        if (existing != null && existing.length() == 32) {
            try {
                return ProtocolV11.hexToBytes(existing);
            } catch (Exception ignored) {}
        }
        byte[] id = new byte[16];
        new SecureRandom().nextBytes(id);
        prefs.edit().putString("device_id_hex", ProtocolV11.bytesToHex(id)).apply();
        return id;
    }

    private byte[] loadSavedDeviceKeyFor(String host, int port) {
        String pairedHost = prefs.getString("paired_host", null);
        int pairedPort = prefs.getInt("paired_port", -1);
        if (host == null || pairedHost == null || !pairedHost.equalsIgnoreCase(host.trim()) || pairedPort != port) {
            return null;
        }
        String hex = prefs.getString("device_key_hex", null);
        if (hex == null || hex.length() != 64) return null;
        try {
            return ProtocolV11.hexToBytes(hex);
        } catch (Exception e) {
            return null;
        }
    }

    private void updateAccelerometerRegistration(boolean wantActive) {
        if (sensorManager == null || accelSensor == null) return;
        if (wantActive && !accelRegistered) {
            sensorManager.registerListener(this, accelSensor, SensorManager.SENSOR_DELAY_GAME);
            accelRegistered = true;
        } else if (!wantActive && accelRegistered) {
            sensorManager.unregisterListener(this);
            accelRegistered = false;
        }
    }

    private int getDisplayRotation() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Display d = getDisplay();
            if (d != null) return d.getRotation();
        }
        WindowManager wm = getWindowManager();
        if (wm != null && wm.getDefaultDisplay() != null) {
            return wm.getDefaultDisplay().getRotation();
        }
        return Surface.ROTATION_90;
    }

    private void hideSystemBars() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            WindowInsetsController ctrl = getWindow().getInsetsController();
            if (ctrl != null) {
                ctrl.hide(WindowInsets.Type.statusBars() | WindowInsets.Type.navigationBars());
                ctrl.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            }
        } else {
            getWindow().getDecorView().setSystemUiVisibility(
                    View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                            | View.SYSTEM_UI_FLAG_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                            | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                            | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                            | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
            );
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        hideSystemBars();
        if (padView != null) {
            padView.resetAllInputsAndNotify();
            updateAccelerometerRegistration(padView.shouldRunGyroSensor());
        }
        if (udpClient != null) {
            udpClient.resumeSession();
        }
    }

    @Override
    protected void onPause() {
        super.onPause();
        uiHandler.removeCallbacks(clearBackGuardTask);
        backGuard.reset();
        updateAccelerometerRegistration(false);
        if (padView != null) {
            padView.setBackGuardMessage(null);
            padView.resetAllInputsAndNotify();
        }
        if (udpClient != null) {
            udpClient.pauseSession();
        }
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (!hasFocus && padView != null) {
            padView.resetAllInputsAndNotify();
        } else if (hasFocus) {
            hideSystemBars();
        }
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        uiHandler.removeCallbacks(clearBackGuardTask);
        backGuard.reset();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && backInvokedCallback != null) {
            getOnBackInvokedDispatcher().unregisterOnBackInvokedCallback(backInvokedCallback);
            backInvokedCallback = null;
        }
        updateAccelerometerRegistration(false);
        if (padView != null) {
            padView.setBackGuardMessage(null);
            padView.resetAllInputsAndNotify();
            padView.stopGameRumble();
        }
        if (udpClient != null) {
            udpClient.stop();
        }
    }

    @Override
    public void onSensorChanged(SensorEvent event) {
        if (padView == null || !padView.shouldRunGyroSensor()) return;
        padView.onAccelSample(event.values[0], event.values[1], getDisplayRotation());
    }

    @Override
    public void onAccuracyChanged(Sensor sensor, int accuracy) {}
}
