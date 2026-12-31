package com.dualpad.controller;

import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.ImageFormat;
import android.graphics.Matrix;
import android.graphics.RectF;
import android.graphics.SurfaceTexture;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.Image;
import android.media.ImageReader;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Size;
import android.view.Gravity;
import android.view.Surface;
import android.view.TextureView;
import android.widget.FrameLayout;
import android.widget.TextView;
import android.widget.Toast;

import com.google.zxing.BarcodeFormat;
import com.google.zxing.BinaryBitmap;
import com.google.zxing.DecodeHintType;
import com.google.zxing.MultiFormatReader;
import com.google.zxing.PlanarYUVLuminanceSource;
import com.google.zxing.Result;
import com.google.zxing.common.HybridBinarizer;

import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.Collections;
import java.util.EnumMap;
import java.util.Map;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Native Camera2 + ZXing QR scanner with proper onPause/onResume lifecycle,
 * QR_CODE-only hints, aspect-preserving preview, and UI-thread result delivery.
 */
public class QrScannerActivity extends Activity {

    private static final int REQ_CAMERA = 101;
    private TextureView textureView;
    private CameraDevice cameraDevice;
    private CameraCaptureSession captureSession;
    private ImageReader imageReader;
    private HandlerThread bgThread;
    private Handler bgHandler;
    private Size previewSize = new Size(640, 480);
    private int sensorOrientation = 90;

    private final MultiFormatReader qrReader = new MultiFormatReader();
    private final AtomicBoolean found = new AtomicBoolean(false);
    private final AtomicBoolean isPaused = new AtomicBoolean(true);
    private final AtomicBoolean cameraOpening = new AtomicBoolean(false);
    private long lastDecodeMs = 0;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        Map<DecodeHintType, Object> hints = new EnumMap<>(DecodeHintType.class);
        hints.put(DecodeHintType.POSSIBLE_FORMATS, Collections.singletonList(BarcodeFormat.QR_CODE));
        hints.put(DecodeHintType.TRY_HARDER, Boolean.TRUE);
        qrReader.setHints(hints);

        float d = getResources().getDisplayMetrics().density;
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);

        textureView = new TextureView(this);
        root.addView(textureView, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));

        TextView hint = new TextView(this);
        hint.setText("Point camera at DualPad v1.1 PC QR code");
        hint.setTextColor(Color.WHITE);
        hint.setTextSize(15f);
        hint.setBackgroundColor(0xBB0B1120);
        int ph = (int) (18 * d);
        int pv = (int) (10 * d);
        hint.setPadding(ph, pv, ph, pv);
        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT);
        lp.gravity = Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL;
        lp.bottomMargin = (int) (40 * d);
        root.addView(hint, lp);

        setContentView(root);
    }

    @Override
    protected void onResume() {
        super.onResume();
        isPaused.set(false);
        if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{Manifest.permission.CAMERA}, REQ_CAMERA);
        } else {
            initTextureAndOpen();
        }
    }

    @Override
    protected void onPause() {
        isPaused.set(true);
        closeCameraResources();
        super.onPause();
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        if (requestCode == REQ_CAMERA && grantResults.length > 0 && grantResults[0] == PackageManager.PERMISSION_GRANTED) {
            if (!isPaused.get()) initTextureAndOpen();
        } else {
            Toast.makeText(this, "Camera permission is required to scan QR codes", Toast.LENGTH_LONG).show();
            finish();
        }
    }

    private void initTextureAndOpen() {
        if (textureView.isAvailable()) {
            openCamera();
        } else {
            textureView.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() {
                @Override
                public void onSurfaceTextureAvailable(SurfaceTexture surface, int width, int height) {
                    configurePreviewTransform(width, height);
                    if (!isPaused.get()) openCamera();
                }
                @Override
                public void onSurfaceTextureSizeChanged(SurfaceTexture s, int w, int h) {
                    configurePreviewTransform(w, h);
                }
                @Override public boolean onSurfaceTextureDestroyed(SurfaceTexture s) { return true; }
                @Override public void onSurfaceTextureUpdated(SurfaceTexture s) {}
            });
        }
    }

    private Size chooseBestSize(Size[] choices) {
        if (choices == null || choices.length == 0) return new Size(640, 480);
        Size best = choices[0];
        int targetArea = 1280 * 720;
        int bestDiff = Integer.MAX_VALUE;
        for (Size s : choices) {
            int area = s.getWidth() * s.getHeight();
            if (s.getWidth() >= 640 && s.getHeight() >= 480 && area <= 1920 * 1080) {
                int diff = Math.abs(area - targetArea);
                if (diff < bestDiff) {
                    bestDiff = diff;
                    best = s;
                }
            }
        }
        return best;
    }

    private void configurePreviewTransform(int viewWidth, int viewHeight) {
        if (viewWidth <= 0 || viewHeight <= 0 || previewSize == null) return;
        Matrix matrix = new Matrix();
        RectF viewRect = new RectF(0, 0, viewWidth, viewHeight);
        float bufferW = (sensorOrientation == 90 || sensorOrientation == 270)
                ? previewSize.getHeight() : previewSize.getWidth();
        float bufferH = (sensorOrientation == 90 || sensorOrientation == 270)
                ? previewSize.getWidth() : previewSize.getHeight();
        float scale = Math.max(viewWidth / bufferW, viewHeight / bufferH);
        float scaledW = bufferW * scale;
        float scaledH = bufferH * scale;
        matrix.setScale(scaledW / viewWidth, scaledH / viewHeight, viewWidth / 2f, viewHeight / 2f);
        textureView.setTransform(matrix);
    }

    private void openCamera() {
        if (isPaused.get() || cameraDevice != null || !cameraOpening.compareAndSet(false, true)) {
            return;
        }
        bgThread = new HandlerThread("qr-cam");
        bgThread.start();
        bgHandler = new Handler(bgThread.getLooper());

        try {
            CameraManager cm = (CameraManager) getSystemService(CAMERA_SERVICE);
            if (cm == null) {
                failAndClose("Camera service unavailable");
                return;
            }
            String backId = null;
            for (String id : cm.getCameraIdList()) {
                CameraCharacteristics cc = cm.getCameraCharacteristics(id);
                Integer facing = cc.get(CameraCharacteristics.LENS_FACING);
                if (facing != null && facing == CameraCharacteristics.LENS_FACING_BACK) {
                    backId = id;
                    break;
                }
            }
            if (backId == null && cm.getCameraIdList().length > 0) {
                backId = cm.getCameraIdList()[0];
            }
            if (backId == null) {
                failAndClose("No camera found on this device");
                return;
            }

            CameraCharacteristics chars = cm.getCameraCharacteristics(backId);
            Integer orient = chars.get(CameraCharacteristics.SENSOR_ORIENTATION);
            if (orient != null) sensorOrientation = orient;
            StreamConfigurationMap map = chars.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
            if (map != null) {
                previewSize = chooseBestSize(map.getOutputSizes(ImageFormat.YUV_420_888));
            }
            runOnUiThread(() -> configurePreviewTransform(textureView.getWidth(), textureView.getHeight()));

            if (checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
                cameraOpening.set(false);
                return;
            }

            imageReader = ImageReader.newInstance(
                    previewSize.getWidth(), previewSize.getHeight(), ImageFormat.YUV_420_888, 2);
            imageReader.setOnImageAvailableListener(reader -> {
                Image img = reader.acquireLatestImage();
                if (img == null) return;
                try {
                    long now = System.currentTimeMillis();
                    if (!found.get() && !isPaused.get() && now - lastDecodeMs > 120) {
                        lastDecodeMs = now;
                        decodeYuv(img);
                    }
                } finally {
                    img.close();
                }
            }, bgHandler);

            cm.openCamera(backId, new CameraDevice.StateCallback() {
                @Override
                public void onOpened(CameraDevice camera) {
                    cameraOpening.set(false);
                    if (isPaused.get()) {
                        camera.close();
                        return;
                    }
                    cameraDevice = camera;
                    startPreview();
                }
                @Override
                public void onDisconnected(CameraDevice camera) {
                    cameraOpening.set(false);
                    camera.close();
                    if (cameraDevice == camera) cameraDevice = null;
                }
                @Override
                public void onError(CameraDevice camera, int error) {
                    cameraOpening.set(false);
                    camera.close();
                    if (cameraDevice == camera) cameraDevice = null;
                    failAndClose("Camera error (" + error + ")");
                }
            }, bgHandler);
        } catch (Exception e) {
            cameraOpening.set(false);
            failAndClose("Could not start camera");
        }
    }

    private void failAndClose(String msg) {
        runOnUiThread(() -> {
            Toast.makeText(this, msg, Toast.LENGTH_LONG).show();
            finish();
        });
    }

    private void startPreview() {
        try {
            SurfaceTexture st = textureView.getSurfaceTexture();
            if (st == null || cameraDevice == null || imageReader == null) return;
            st.setDefaultBufferSize(previewSize.getWidth(), previewSize.getHeight());
            Surface previewSurface = new Surface(st);
            Surface readerSurface = imageReader.getSurface();

            CaptureRequest.Builder req = cameraDevice.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
            req.addTarget(previewSurface);
            req.addTarget(readerSurface);
            req.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE);

            cameraDevice.createCaptureSession(Arrays.asList(previewSurface, readerSurface),
                    new CameraCaptureSession.StateCallback() {
                        @Override
                        public void onConfigured(CameraCaptureSession session) {
                            if (isPaused.get() || cameraDevice == null) {
                                session.close();
                                return;
                            }
                            captureSession = session;
                            try {
                                session.setRepeatingRequest(req.build(), null, bgHandler);
                            } catch (Exception ignored) {}
                        }
                        @Override
                        public void onConfigureFailed(CameraCaptureSession session) {
                            failAndClose("Camera preview failed");
                        }
                    }, bgHandler);
        } catch (Exception e) {
            failAndClose("Camera preview setup failed");
        }
    }

    private void decodeYuv(Image img) {
        int w = img.getWidth();
        int h = img.getHeight();
        Image.Plane yPlane = img.getPlanes()[0];
        ByteBuffer buf = yPlane.getBuffer();
        int rowStride = yPlane.getRowStride();
        byte[] data = new byte[w * h];
        if (rowStride == w) {
            buf.get(data, 0, Math.min(buf.remaining(), data.length));
        } else {
            byte[] row = new byte[rowStride];
            for (int y = 0; y < h; y++) {
                int toRead = Math.min(rowStride, buf.remaining());
                buf.get(row, 0, toRead);
                System.arraycopy(row, 0, data, y * w, w);
            }
        }

        try {
            PlanarYUVLuminanceSource src = new PlanarYUVLuminanceSource(data, w, h, 0, 0, w, h, false);
            BinaryBitmap bmp = new BinaryBitmap(new HybridBinarizer(src));
            Result res = qrReader.decodeWithState(bmp);
            if (res != null && res.getText() != null && found.compareAndSet(false, true)) {
                String text = res.getText();
                runOnUiThread(() -> {
                    Intent out = new Intent();
                    out.putExtra("qr_text", text);
                    setResult(RESULT_OK, out);
                    finish();
                });
            }
        } catch (Exception ignored) {
        } finally {
            qrReader.reset();
        }
    }

    private void closeCameraResources() {
        cameraOpening.set(false);
        try { if (captureSession != null) { captureSession.close(); captureSession = null; } } catch (Exception ignored) {}
        try { if (cameraDevice != null) { cameraDevice.close(); cameraDevice = null; } } catch (Exception ignored) {}
        try { if (imageReader != null) { imageReader.close(); imageReader = null; } } catch (Exception ignored) {}
        if (bgThread != null) {
            bgThread.quitSafely();
            bgThread = null;
            bgHandler = null;
        }
    }

    @Override
    protected void onDestroy() {
        closeCameraResources();
        super.onDestroy();
    }
}
