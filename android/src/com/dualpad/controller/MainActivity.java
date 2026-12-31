package com.dualpad.controller;

import android.app.Activity;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.os.Bundle;
import android.text.InputType;
import android.view.Gravity;
import android.widget.ArrayAdapter;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.Spinner;
import android.widget.TextView;
import android.widget.Toast;

public class MainActivity extends Activity {

    private static final int REQ_QR = 200;
    private EditText ipInput;
    private EditText portInput;
    private EditText codeInput;
    private Spinner slotSpinner;
    private Spinner styleSpinner;
    private Spinner layoutSpinner;
    private Button reconnectBtn;
    private SharedPreferences prefs;
    private float density;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        density = getResources().getDisplayMetrics().density;
        prefs = getSharedPreferences("dualpad_prefs", MODE_PRIVATE);

        ScrollView scroll = new ScrollView(this);
        scroll.setBackgroundColor(0xFF070B14);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        int pad = dp(22);
        root.setPadding(pad, dp(28), pad, dp(28));
        scroll.addView(root);

        TextView title = new TextView(this);
        title.setText("DualPad");
        title.setTextSize(30f);
        title.setTextColor(Color.WHITE);
        title.setGravity(Gravity.CENTER);
        title.getPaint().setFakeBoldText(true);
        root.addView(title);

        TextView sub = new TextView(this);
        sub.setText("v1.2.0-beta.1 · Authenticated 4-Player Wi-Fi Gamepad");
        sub.setTextSize(13f);
        sub.setTextColor(0xFF94A3B8);
        sub.setGravity(Gravity.CENTER);
        sub.setPadding(0, dp(4), 0, dp(20));
        root.addView(sub);

        Button scanBtn = makeButton("SCAN PC QR CODE", 0xFF0EA5E9);
        scanBtn.setContentDescription("dualpad_scan_btn");
        scanBtn.setOnClickListener(v -> startActivityForResult(new Intent(this, QrScannerActivity.class), REQ_QR));
        root.addView(scanBtn);

        addSpacer(root, dp(12));
        reconnectBtn = makeButton("RECONNECT LAST PAIRED PC", 0xFF16A34A);
        reconnectBtn.setContentDescription("dualpad_reconnect_btn");
        reconnectBtn.setOnClickListener(v -> launchReconnect());
        root.addView(reconnectBtn);

        addSpacer(root, dp(20));
        root.addView(makeLabel("PC Wi-Fi IP Address or Hostname"));
        ipInput = makeInput(prefs.getString("host", ""), "e.g. 192.168.1.50");
        ipInput.setContentDescription("dualpad_ip");
        root.addView(ipInput);

        addSpacer(root, dp(10));
        root.addView(makeLabel("UDP Port"));
        portInput = makeInput(String.valueOf(prefs.getInt("port", 3460)), "3460");
        portInput.setContentDescription("dualpad_port");
        portInput.setInputType(InputType.TYPE_CLASS_NUMBER);
        root.addView(portInput);

        addSpacer(root, dp(10));
        root.addView(makeLabel("6-Digit Manual Pairing Code (from PC Dashboard)"));
        codeInput = makeInput("", "e.g. 482913");
        codeInput.setContentDescription("dualpad_code");
        codeInput.setInputType(InputType.TYPE_CLASS_NUMBER);
        root.addView(codeInput);

        addSpacer(root, dp(10));
        root.addView(makeLabel("Preferred Player Slot"));
        slotSpinner = makeSpinner(new String[]{
                "Auto-Assign (Recommended)",
                "Port 1 (Player 1)",
                "Port 2 (Player 2)",
                "Port 3 (Player 3)",
                "Port 4 (Player 4)"
        });
        slotSpinner.setContentDescription("dualpad_slot_spinner");
        slotSpinner.setSelection(clampInt(prefs.getInt("slot", 0), 0, ProtocolV11.MAX_PLAYERS));
        root.addView(slotSpinner);

        addSpacer(root, dp(10));
        root.addView(makeLabel("Button Style"));
        styleSpinner = makeSpinner(new String[]{"PlayStation (△ ○ × □)", "Xbox (Y B A X)"});
        styleSpinner.setSelection(clampInt(prefs.getInt("style", 0), 0, 1));
        root.addView(styleSpinner);

        addSpacer(root, dp(10));
        root.addView(makeLabel("Controller Layout"));
        layoutSpinner = makeSpinner(new String[]{
                "Full Dual-Stick (FIFA / PES / GTA)",
                "Racing Mode (Blur + Gyro Option)",
                "Fighting / Arcade (8-Way D-Pad)"
        });
        layoutSpinner.setSelection(clampInt(prefs.getInt("layout", 0), 0, 2));
        root.addView(layoutSpinner);

        addSpacer(root, dp(18));
        Button connectBtn = makeButton("PAIR WITH CODE", 0xFF6366F1);
        connectBtn.setContentDescription("dualpad_pair_btn");
        connectBtn.setOnClickListener(v -> launchManualPairing());
        root.addView(connectBtn);

        setContentView(scroll);
        refreshReconnectButton();
    }

    @Override
    protected void onResume() {
        super.onResume();
        refreshReconnectButton();
    }

    private void refreshReconnectButton() {
        String pairedHost = prefs.getString("paired_host", null);
        String keyHex = prefs.getString("device_key_hex", null);
        boolean available = pairedHost != null && !pairedHost.isEmpty()
                && keyHex != null && keyHex.length() == 64;
        reconnectBtn.setVisibility(available ? android.view.View.VISIBLE : android.view.View.GONE);
        if (available) {
            int pPort = prefs.getInt("paired_port", 3460);
            reconnectBtn.setText("RECONNECT (" + pairedHost + ":" + pPort + ")");
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        if (requestCode == REQ_QR && resultCode == RESULT_OK && data != null) {
            String text = data.getStringExtra("qr_text");
            if (text != null) {
                parseAndConnectQr(text);
            }
        }
    }

    private void parseAndConnectQr(String qr) {
        try {
            ProtocolV11.ConnectionConfig cfg = ProtocolV11.ConnectionConfig.parseQrUri(qr);
            ipInput.setText(cfg.host);
            portInput.setText(String.valueOf(cfg.port));
            slotSpinner.setSelection(clampInt(cfg.prefSlot, 0, ProtocolV11.MAX_PLAYERS));
            saveAndLaunch(cfg);
        } catch (Exception e) {
            Toast.makeText(this, "Invalid QR: " + e.getMessage(), Toast.LENGTH_LONG).show();
        }
    }

    private void launchManualPairing() {
        try {
            ProtocolV11.ConnectionConfig cfg = ProtocolV11.ConnectionConfig.forManual(
                    ipInput.getText().toString(),
                    portInput.getText().toString(),
                    slotSpinner.getSelectedItemPosition(),
                    codeInput.getText().toString()
            );
            saveAndLaunch(cfg);
        } catch (Exception e) {
            Toast.makeText(this, e.getMessage(), Toast.LENGTH_LONG).show();
        }
    }

    private void launchReconnect() {
        try {
            String pairedHost = prefs.getString("paired_host", "");
            String pairedPort = String.valueOf(prefs.getInt("paired_port", 3460));
            ProtocolV11.ConnectionConfig cfg = ProtocolV11.ConnectionConfig.forReconnect(
                    pairedHost, pairedPort, slotSpinner.getSelectedItemPosition());
            saveAndLaunch(cfg);
        } catch (Exception e) {
            Toast.makeText(this, e.getMessage(), Toast.LENGTH_LONG).show();
        }
    }

    private void saveAndLaunch(ProtocolV11.ConnectionConfig cfg) {
        int style = styleSpinner.getSelectedItemPosition();
        int layout = layoutSpinner.getSelectedItemPosition();
        prefs.edit()
                .putString("host", cfg.host)
                .putInt("port", cfg.port)
                .putInt("slot", cfg.prefSlot)
                .putInt("style", style)
                .putInt("layout", layout)
                .apply();

        Intent i = new Intent(this, GamepadActivity.class);
        i.putExtra("pair_mode", cfg.pairMode);
        i.putExtra("host", cfg.host);
        i.putExtra("port", cfg.port);
        i.putExtra("slot", cfg.prefSlot);
        i.putExtra("invite_id", cfg.inviteId);
        if (cfg.secretKey != null) {
            i.putExtra("secret_key", cfg.secretKey);
        }
        i.putExtra("style", style);
        i.putExtra("layout", layout);
        startActivity(i);
    }

    private int clampInt(int v, int min, int max) {
        return Math.max(min, Math.min(max, v));
    }

    private int dp(int value) {
        return Math.round(value * density);
    }

    private TextView makeLabel(String text) {
        TextView tv = new TextView(this);
        tv.setText(text);
        tv.setTextColor(0xFF94A3B8);
        tv.setTextSize(12.5f);
        tv.setPadding(dp(3), 0, 0, dp(4));
        return tv;
    }

    private EditText makeInput(String value, String hint) {
        EditText et = new EditText(this);
        et.setText(value);
        et.setHint(hint);
        et.setSingleLine(true);
        et.setTextColor(Color.WHITE);
        et.setHintTextColor(0xFF64748B);
        et.setPadding(dp(14), dp(12), dp(14), dp(12));
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(0xFF111827);
        bg.setCornerRadius(dp(12));
        bg.setStroke(dp(1), 0x3394A3B8);
        et.setBackground(bg);
        return et;
    }

    private Spinner makeSpinner(String[] items) {
        Spinner sp = new Spinner(this);
        ArrayAdapter<String> ad = new ArrayAdapter<>(this, android.R.layout.simple_spinner_dropdown_item, items);
        sp.setAdapter(ad);
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(0xFF111827);
        bg.setCornerRadius(dp(12));
        bg.setStroke(dp(1), 0x3394A3B8);
        sp.setBackground(bg);
        sp.setPadding(dp(10), dp(8), dp(10), dp(8));
        return sp;
    }

    private Button makeButton(String text, int color) {
        Button b = new Button(this);
        b.setText(text);
        b.setTextColor(Color.WHITE);
        b.setTextSize(14.5f);
        b.getPaint().setFakeBoldText(true);
        b.setPadding(dp(14), dp(14), dp(14), dp(14));
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(color);
        bg.setCornerRadius(dp(14));
        b.setBackground(bg);
        return b;
    }

    private void addSpacer(LinearLayout parent, int px) {
        TextView sp = new TextView(this);
        sp.setHeight(px);
        parent.addView(sp);
    }
}
