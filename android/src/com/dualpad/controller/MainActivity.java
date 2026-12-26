package com.dualpad.controller;

import android.app.Activity;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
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
    private Spinner slotSpinner;
    private Spinner styleSpinner;
    private Spinner layoutSpinner;
    private SharedPreferences prefs;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        prefs = getSharedPreferences("dualpad_prefs", MODE_PRIVATE);

        ScrollView scroll = new ScrollView(this);
        scroll.setBackgroundColor(0xFF070B14);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setPadding(56, 72, 56, 72);
        scroll.addView(root);

        TextView title = new TextView(this);
        title.setText("DualPad");
        title.setTextSize(32f);
        title.setTextColor(Color.WHITE);
        title.setGravity(Gravity.CENTER);
        title.getPaint().setFakeBoldText(true);
        root.addView(title);

        TextView sub = new TextView(this);
        sub.setText("2-Player Wi-Fi Gamepad (Blur · FIFA · PES · Fighting)");
        sub.setTextSize(13.5f);
        sub.setTextColor(0xFF94A3B8);
        sub.setGravity(Gravity.CENTER);
        sub.setPadding(0, 8, 0, 44);
        root.addView(sub);

        // Primary QR Scan Button
        Button scanBtn = makeButton("📷  SCAN PC QR CODE", 0xFF0EA5E9);
        scanBtn.setOnClickListener(v -> startActivityForResult(new Intent(this, QrScannerActivity.class), REQ_QR));
        root.addView(scanBtn);

        addSpacer(root, 36);
        root.addView(makeLabel("PC Wi-Fi IP Address"));
        ipInput = makeInput(prefs.getString("host", "192.168.1.100"), "e.g. 10.193.39.22");
        root.addView(ipInput);

        addSpacer(root, 18);
        root.addView(makeLabel("UDP Port"));
        portInput = makeInput(String.valueOf(prefs.getInt("port", 3460)), "3460");
        portInput.setInputType(InputType.TYPE_CLASS_NUMBER);
        root.addView(portInput);

        addSpacer(root, 18);
        root.addView(makeLabel("Player Slot"));
        slotSpinner = makeSpinner(new String[]{"Auto-Assign (P1 / P2)", "Player 1", "Player 2"});
        slotSpinner.setSelection(prefs.getInt("slot", 0));
        root.addView(slotSpinner);

        addSpacer(root, 18);
        root.addView(makeLabel("Button Style"));
        styleSpinner = makeSpinner(new String[]{"PlayStation (△ ○ × □)", "Xbox (Y B A X)"});
        styleSpinner.setSelection(prefs.getInt("style", 0));
        root.addView(styleSpinner);

        addSpacer(root, 18);
        root.addView(makeLabel("Controller Layout"));
        layoutSpinner = makeSpinner(new String[]{
                "Full Dual-Stick (FIFA / PES / GTA)",
                "Racing Mode (Blur + Gyro Option)",
                "Fighting / Arcade (Big D-Pad)"
        });
        layoutSpinner.setSelection(prefs.getInt("layout", 0));
        root.addView(layoutSpinner);

        addSpacer(root, 36);
        Button connectBtn = makeButton("🎮  START GAMEPAD", 0xFF6366F1);
        connectBtn.setOnClickListener(v -> launchGamepad(
                ipInput.getText().toString().trim(),
                parsePort(portInput.getText().toString().trim()),
                slotSpinner.getSelectedItemPosition()
        ));
        root.addView(connectBtn);

        setContentView(scroll);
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
            Uri uri = Uri.parse(qr.trim());
            String host = uri.getHost();
            int port = uri.getPort() > 0 ? uri.getPort() : 3460;
            int slot = 0;
            String sParam = uri.getQueryParameter("slot");
            if (sParam != null) slot = Integer.parseInt(sParam);
            if (host != null && !host.isEmpty()) {
                ipInput.setText(host);
                portInput.setText(String.valueOf(port));
                slotSpinner.setSelection(Math.max(0, Math.min(2, slot)));
                launchGamepad(host, port, slot);
                return;
            }
        } catch (Exception ignored) {
        }
        Toast.makeText(this, "Invalid DualPad QR: " + qr, Toast.LENGTH_LONG).show();
    }

    private void launchGamepad(String host, int port, int slot) {
        if (host.isEmpty()) {
            Toast.makeText(this, "Enter PC IP or scan QR code", Toast.LENGTH_SHORT).show();
            return;
        }
        int style = styleSpinner.getSelectedItemPosition();
        int layout = layoutSpinner.getSelectedItemPosition();

        prefs.edit()
                .putString("host", host)
                .putInt("port", port)
                .putInt("slot", slot)
                .putInt("style", style)
                .putInt("layout", layout)
                .apply();

        Intent i = new Intent(this, GamepadActivity.class);
        i.putExtra("host", host);
        i.putExtra("port", port);
        i.putExtra("slot", slot);
        i.putExtra("style", style);
        i.putExtra("layout", layout);
        startActivity(i);
    }

    private int parsePort(String s) {
        try { return Integer.parseInt(s); } catch (Exception e) { return 3460; }
    }

    private TextView makeLabel(String text) {
        TextView tv = new TextView(this);
        tv.setText(text);
        tv.setTextColor(0xFF94A3B8);
        tv.setTextSize(13f);
        tv.setPadding(6, 0, 0, 8);
        return tv;
    }

    private EditText makeInput(String value, String hint) {
        EditText et = new EditText(this);
        et.setText(value);
        et.setHint(hint);
        et.setTextColor(Color.WHITE);
        et.setHintTextColor(0xFF64748B);
        et.setPadding(32, 26, 32, 26);
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(0xFF111827);
        bg.setCornerRadius(24f);
        bg.setStroke(2, 0x3394A3B8);
        et.setBackground(bg);
        return et;
    }

    private Spinner makeSpinner(String[] items) {
        Spinner sp = new Spinner(this);
        ArrayAdapter<String> ad = new ArrayAdapter<>(this, android.R.layout.simple_spinner_dropdown_item, items);
        sp.setAdapter(ad);
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(0xFF111827);
        bg.setCornerRadius(24f);
        bg.setStroke(2, 0x3394A3B8);
        sp.setBackground(bg);
        sp.setPadding(24, 18, 24, 18);
        return sp;
    }

    private Button makeButton(String text, int color) {
        Button b = new Button(this);
        b.setText(text);
        b.setTextColor(Color.WHITE);
        b.setTextSize(15.5f);
        b.getPaint().setFakeBoldText(true);
        b.setPadding(32, 34, 32, 34);
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(color);
        bg.setCornerRadius(28f);
        b.setBackground(bg);
        return b;
    }

    private void addSpacer(LinearLayout parent, int px) {
        TextView sp = new TextView(this);
        sp.setHeight(px);
        parent.addView(sp);
    }
}
