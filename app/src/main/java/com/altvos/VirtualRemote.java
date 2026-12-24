package com.altvos;

import android.app.Activity;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;

// On-screen remote for touchscreen devices (phone testing). Buttons dispatch
// real key events to the activity, so every existing remote path (setup,
// settings, quick controls, long-press OK) works unchanged. Draggable by
// its handle; collapses to a small floating button.
final class VirtualRemote {
    private final Activity activity;
    private final Handler handler = new Handler(Looper.getMainLooper());
    private LinearLayout panel;
    private TextView fab;
    private float density;

    private VirtualRemote(Activity activity) {
        this.activity = activity;
        density = activity.getResources().getDisplayMetrics().density;
    }

    private static VirtualRemote instance;

    static void install(Activity activity) {
        if (!activity.getPackageManager()
                .hasSystemFeature(android.content.pm.PackageManager.FEATURE_TOUCHSCREEN)) {
            return;
        }
        if (instance == null) {
            instance = new VirtualRemote(activity);
            instance.build();
        }
        instance.ensureVisible();
    }

    // The native surface may replace the content view after onCreate, so
    // the overlay lives on the decor view and is re-attached on resume.
    private void ensureVisible() {
        android.view.View decor = activity.getWindow().getDecorView();
        decor.postDelayed(() -> {
            android.widget.FrameLayout root =
                    (android.widget.FrameLayout) decor;
            if (panel.getParent() != root) {
                if (panel.getParent() != null)
                    ((android.view.ViewGroup) panel.getParent()).removeView(panel);
                FrameLayout.LayoutParams params = new FrameLayout.LayoutParams(
                        FrameLayout.LayoutParams.WRAP_CONTENT,
                        FrameLayout.LayoutParams.WRAP_CONTENT,
                        Gravity.BOTTOM | Gravity.END);
                params.setMargins(dp(12), dp(12), dp(12), dp(12));
                root.addView(panel, params);
            }
            if (fab.getParent() != root) {
                if (fab.getParent() != null)
                    ((android.view.ViewGroup) fab.getParent()).removeView(fab);
                FrameLayout.LayoutParams params = new FrameLayout.LayoutParams(
                        FrameLayout.LayoutParams.WRAP_CONTENT,
                        FrameLayout.LayoutParams.WRAP_CONTENT,
                        Gravity.BOTTOM | Gravity.END);
                params.setMargins(dp(12), dp(12), dp(12), dp(12));
                root.addView(fab, params);
            }
            panel.bringToFront();
            fab.bringToFront();
        }, 350);
    }

    private int dp(float value) {
        return Math.round(value * density);
    }

    private GradientDrawable rounded(int color, float radiusDp) {
        GradientDrawable drawable = new GradientDrawable();
        drawable.setColor(color);
        drawable.setCornerRadius(dp(radiusDp));
        return drawable;
    }

    private void sendKey(int code, int action) {
        long now = SystemClock.uptimeMillis();
        activity.dispatchKeyEvent(new KeyEvent(now, now, action, code, 0));
    }

    private TextView button(String label, int keyCode, boolean repeat) {
        TextView view = new TextView(activity);
        view.setText(label);
        view.setTextColor(Color.WHITE);
        view.setTextSize(17);
        view.setGravity(Gravity.CENTER);
        view.setBackground(rounded(0x553A4A55, 14));
        LinearLayout.LayoutParams params =
                new LinearLayout.LayoutParams(dp(58), dp(52));
        params.setMargins(dp(3), dp(3), dp(3), dp(3));
        view.setLayoutParams(params);
        Runnable repeater = new Runnable() {
            @Override public void run() {
                sendKey(keyCode, KeyEvent.ACTION_DOWN);
                handler.postDelayed(this, 170);
            }
        };
        view.setOnTouchListener((v, event) -> {
            switch (event.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    v.setBackground(rounded(0xAA5B7C99, 14));
                    sendKey(keyCode, KeyEvent.ACTION_DOWN);
                    if (repeat) handler.postDelayed(repeater, 420);
                    return true;
                case MotionEvent.ACTION_UP:
                case MotionEvent.ACTION_CANCEL:
                    v.setBackground(rounded(0x553A4A55, 14));
                    handler.removeCallbacks(repeater);
                    sendKey(keyCode, KeyEvent.ACTION_UP);
                    return true;
                default:
                    return true;
            }
        });
        return view;
    }

    private LinearLayout row(View... children) {
        LinearLayout row = new LinearLayout(activity);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER);
        for (View child : children) row.addView(child);
        return row;
    }

    private View spacer() {
        View view = new View(activity);
        LinearLayout.LayoutParams params =
                new LinearLayout.LayoutParams(dp(58), dp(52));
        params.setMargins(dp(3), dp(3), dp(3), dp(3));
        view.setLayoutParams(params);
        return view;
    }

    private void build() {
        panel = new LinearLayout(activity);
        panel.setOrientation(LinearLayout.VERTICAL);
        panel.setGravity(Gravity.CENTER_HORIZONTAL);
        panel.setPadding(dp(8), dp(4), dp(8), dp(8));
        panel.setBackground(rounded(0xCC141C22, 24));

        TextView handle = new TextView(activity);
        handle.setText("≡  リモコン   ✕");
        handle.setTextColor(0xCCFFFFFF);
        handle.setTextSize(14);
        handle.setGravity(Gravity.CENTER);
        handle.setPadding(0, dp(6), 0, dp(6));
        panel.addView(handle);

        panel.addView(row(spacer(),
                button("↑", KeyEvent.KEYCODE_DPAD_UP, true), spacer()));
        panel.addView(row(
                button("←", KeyEvent.KEYCODE_DPAD_LEFT, true),
                button("OK", KeyEvent.KEYCODE_DPAD_CENTER, false),
                button("→", KeyEvent.KEYCODE_DPAD_RIGHT, true)));
        panel.addView(row(
                button("戻る", KeyEvent.KEYCODE_BACK, false),
                button("↓", KeyEvent.KEYCODE_DPAD_DOWN, true),
                button("音量+", KeyEvent.KEYCODE_VOLUME_UP, true)));
        panel.addView(row(spacer(), spacer(),
                button("音量−", KeyEvent.KEYCODE_VOLUME_DOWN, true)));

        fab = new TextView(activity);
        fab.setText("リモコン");
        fab.setTextColor(Color.WHITE);
        fab.setTextSize(14);
        fab.setGravity(Gravity.CENTER);
        fab.setPadding(dp(14), dp(10), dp(14), dp(10));
        fab.setBackground(rounded(0xCC141C22, 20));
        fab.setVisibility(View.GONE);

        FrameLayout.LayoutParams panelParams = new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM | Gravity.END);
        panelParams.setMargins(dp(12), dp(12), dp(12), dp(12));
        activity.addContentView(panel, panelParams);

        FrameLayout.LayoutParams fabParams = new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM | Gravity.END);
        fabParams.setMargins(dp(12), dp(12), dp(12), dp(12));
        activity.addContentView(fab, fabParams);

        // Drag by the handle; a tap on the handle's right side collapses.
        final float[] drag = new float[4];
        handle.setOnTouchListener((v, event) -> {
            switch (event.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    drag[0] = event.getRawX();
                    drag[1] = event.getRawY();
                    drag[2] = panel.getTranslationX();
                    drag[3] = panel.getTranslationY();
                    return true;
                case MotionEvent.ACTION_MOVE:
                    panel.setTranslationX(drag[2] + event.getRawX() - drag[0]);
                    panel.setTranslationY(drag[3] + event.getRawY() - drag[1]);
                    return true;
                case MotionEvent.ACTION_UP:
                    float moved = Math.abs(event.getRawX() - drag[0])
                            + Math.abs(event.getRawY() - drag[1]);
                    if (moved < dp(10) && event.getX() > v.getWidth() * 0.72f) {
                        panel.setVisibility(View.GONE);
                        fab.setVisibility(View.VISIBLE);
                    }
                    return true;
                default:
                    return true;
            }
        });
        fab.setOnClickListener(v -> {
            fab.setVisibility(View.GONE);
            panel.setVisibility(View.VISIBLE);
        });
    }
}
