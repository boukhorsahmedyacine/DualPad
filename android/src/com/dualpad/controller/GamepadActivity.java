package com.dualpad.controller;

import android.app.Activity;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.os.Build;
import android.os.Bundle;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;

public class GamepadActivity extends Activity implements SensorEventListener {

    private GamepadView padView;
    private UdpGamepadClient udpClient;
    private SensorManager sensorManager;
    private Sensor accelSensor;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);

        String host = getIntent().getStringExtra("host");
        int port = getIntent().getIntExtra("port", 3460);
        int slot = getIntent().getIntExtra("slot", 0);
        int style = getIntent().getIntExtra("style", GamepadView.STYLE_PS);
        int layout = getIntent().getIntExtra("layout", GamepadView.LAYOUT_FULL);

        padView = new GamepadView(this, style, layout, new GamepadView.ReportCallback() {
            @Override
            public void onStateChanged(int buttons, int lt, int rt, short lx, short ly, short rx, short ry) {
                if (udpClient != null) {
                    udpClient.sendReport(buttons, lt, rt, lx, ly, rx, ry);
                }
            }

            @Override
            public void onExitRequested() {
                finish();
            }
        });
        setContentView(padView);
        hideSystemBars();

        udpClient = new UdpGamepadClient(host, port, slot, new UdpGamepadClient.Listener() {
            @Override
            public void onAssigned(int assignedSlot, int styleByte) {
                runOnUiThread(() -> {
                    padView.setPlayerInfo(assignedSlot, -1);
                    if (styleByte == 0 || styleByte == 1) {
                        padView.setStyle(styleByte);
                    }
                });
            }

            @Override
            public void onRumble(int largeMotor, int smallMotor) {
                int strength = Math.max(largeMotor, smallMotor);
                if (strength > 10) {
                    padView.triggerHaptic(70, strength);
                }
            }

            @Override
            public void onPing(int rttMs) {
                runOnUiThread(() -> padView.setPlayerInfo(-1, rttMs));
            }
        });
        udpClient.start();

        sensorManager = (SensorManager) getSystemService(SENSOR_SERVICE);
        if (sensorManager != null) {
            accelSensor = sensorManager.getDefaultSensor(Sensor.TYPE_ACCELEROMETER);
        }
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
        if (sensorManager != null && accelSensor != null) {
            sensorManager.registerListener(this, accelSensor, SensorManager.SENSOR_DELAY_GAME);
        }
    }

    @Override
    protected void onPause() {
        super.onPause();
        if (sensorManager != null) {
            sensorManager.unregisterListener(this);
        }
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        if (udpClient != null) {
            udpClient.stop();
        }
    }

    @Override
    public void onSensorChanged(SensorEvent event) {
        if (padView == null || !padView.isGyroEnabled()) return;
        // Landscape tilt on Y axis (~ -5..+5 m/s^2 -> -1..+1 steering)
        float steer = Math.max(-1f, Math.min(1f, event.values[1] / 5.5f));
        if (Math.abs(steer) < 0.08f) steer = 0f;
        padView.setGyroSteer(steer);
    }

    @Override
    public void onAccuracyChanged(Sensor sensor, int accuracy) {}
}
