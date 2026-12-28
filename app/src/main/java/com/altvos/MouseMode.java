package com.altvos;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.util.DisplayMetrics;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowManager;

/**
 * Mouse mode: mic + OK toggles a pointer driven by the D-pad; OK clicks.
 * Shared by PowerMenuService (system-wide, AccessibilityService gestures)
 * and LauncherActivity (in-launcher fallback when the service is off).
 * The mic button alone never opens an assistant; it is only half of the combo.
 */
final class MouseMode {
    interface Host {
        /** Show/hide the cursor view; the host owns window attachment. */
        void attachCursor(View cursor, int x, int y);
        void moveCursor(View cursor, int x, int y);
        void detachCursor(View cursor);
        /** Tap (or long-press) at screen coordinates. */
        void click(int x, int y, boolean longPress);
        /** Swipe starting at (x, y) by (dx, dy); used for edge auto-scroll. */
        void scroll(int x, int y, int dx, int dy);
        int[] screenSize();
    }

    private final Context context;
    private final Host host;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final float density;
    private View cursor;
    private int x = -1;
    private int y = -1;
    private boolean on;
    private boolean micDown;
    private boolean menuDown;
    private boolean okDown;
    private boolean comboFired;
    private boolean okConsumed;
    private boolean backConsumed;
    private long okDownAt;
    // Smooth continuous movement: held D-pad keys drive a frame loop with
    // accelerating velocity instead of one jump per key-repeat event.
    private final boolean[] held = new boolean[4]; // up, down, left, right
    private float fx = -1;
    private float fy = -1;
    private long holdStartedAt;
    private long lastFrameAt;
    private long lastScrollAt;
    private boolean looping;
    private final Runnable frameLoop = this::frame;

    MouseMode(Context context, Host host) {
        this.context = context;
        this.host = host;
        density = context.getResources().getDisplayMetrics().density;
    }

    boolean isOn() { return on; }

    static boolean isMicKey(int code) {
        return code == KeyEvent.KEYCODE_VOICE_ASSIST
                || code == KeyEvent.KEYCODE_SEARCH
                || code == KeyEvent.KEYCODE_ASSIST;
    }

    static boolean isOkKey(int code) {
        return code == KeyEvent.KEYCODE_DPAD_CENTER
                || code == KeyEvent.KEYCODE_ENTER
                || code == KeyEvent.KEYCODE_NUMPAD_ENTER
                || code == KeyEvent.KEYCODE_BUTTON_A;
    }

    private static boolean isDpadKey(int code) {
        return code == KeyEvent.KEYCODE_DPAD_UP
                || code == KeyEvent.KEYCODE_DPAD_DOWN
                || code == KeyEvent.KEYCODE_DPAD_LEFT
                || code == KeyEvent.KEYCODE_DPAD_RIGHT;
    }

    /** Returns true when the event is consumed. */
    boolean onKeyEvent(KeyEvent event) {
        int code = event.getKeyCode();
        boolean down = event.getAction() == KeyEvent.ACTION_DOWN;
        boolean up = event.getAction() == KeyEvent.ACTION_UP;
        if (!down && !up) return false;

        if (isMicKey(code)) {
            if (down) {
                if (okDown && !comboFired && event.getRepeatCount() == 0) {
                    comboFired = true;
                    toggle();
                }
                micDown = true;
            } else {
                micDown = false;
                if (comboFired && !okDown && !menuDown) comboFired = false;
            }
            return true; // mic alone does nothing
        }

        if (code == KeyEvent.KEYCODE_MENU) {
            if (down) {
                if (okDown && !comboFired && event.getRepeatCount() == 0) {
                    comboFired = true;
                    menuDown = true;
                    toggle();
                    return true;
                }
                menuDown = true;
                return false; // menu alone keeps its normal action
            }
            menuDown = false;
            if (comboFired && !okDown && !micDown) comboFired = false;
            return comboFired;
        }

        if (isOkKey(code)) {
            if (down) {
                if ((micDown || menuDown) && !comboFired && event.getRepeatCount() == 0) {
                    comboFired = true;
                    okDown = true;
                    okConsumed = true;
                    toggle();
                    return true;
                }
                okDown = true;
                if (on) {
                    if (event.getRepeatCount() == 0) okDownAt = SystemClock.uptimeMillis();
                    okConsumed = true;
                    return true;
                }
                okConsumed = false;
                return false;
            }
            boolean wasCombo = comboFired;
            okDown = false;
            if (wasCombo) {
                if (!micDown && !menuDown) comboFired = false;
                okConsumed = false;
                return true;
            }
            if (okConsumed) {
                okConsumed = false;
                if (on) {
                    boolean longPress = SystemClock.uptimeMillis() - okDownAt >= 500;
                    host.click(x, y, longPress);
                }
                return true;
            }
            return false;
        }

        if (code == KeyEvent.KEYCODE_BACK) {
            if (down && on) {
                setOn(false);
                backConsumed = true;
                return true;
            }
            if (up && backConsumed) {
                backConsumed = false;
                return true;
            }
            return false;
        }

        if (isDpadKey(code) && on) {
            int index = code == KeyEvent.KEYCODE_DPAD_UP ? 0
                    : code == KeyEvent.KEYCODE_DPAD_DOWN ? 1
                    : code == KeyEvent.KEYCODE_DPAD_LEFT ? 2 : 3;
            if (down && event.getRepeatCount() == 0) {
                if (!anyHeld()) holdStartedAt = SystemClock.uptimeMillis();
                held[index] = true;
                startLoop();
            } else if (up) {
                held[index] = false;
                if (anyHeld()) holdStartedAt = SystemClock.uptimeMillis();
            }
            return true;
        }
        return false;
    }

    void toggle() { setOn(!on); }

    void setOn(boolean enabled) {
        if (on == enabled) return;
        on = enabled;
        if (!enabled) {
            java.util.Arrays.fill(held, false);
            looping = false;
            main.removeCallbacks(frameLoop);
        }
        main.post(() -> {
            if (enabled) {
                int[] size = host.screenSize();
                if (fx < 0) { fx = size[0] / 2f; fy = size[1] / 2f; }
                clamp(size);
                if (cursor == null) cursor = new PointerView(context);
                host.attachCursor(cursor, x - pointerHalf(), y - pointerHalf());
            } else if (cursor != null) {
                host.detachCursor(cursor);
            }
        });
    }

    private int pointerHalf() { return Math.round(PointerView.SIZE_DP * density / 2f); }

    private boolean anyHeld() {
        return held[0] || held[1] || held[2] || held[3];
    }

    private void startLoop() {
        if (looping) return;
        looping = true;
        lastFrameAt = SystemClock.uptimeMillis();
        main.post(frameLoop);
    }

    /** ~60fps while any D-pad key is held: glide, accelerate, edge-scroll. */
    private void frame() {
        if (!on || !anyHeld()) { looping = false; return; }
        long now = SystemClock.uptimeMillis();
        float dt = Math.min(0.05f, (now - lastFrameAt) / 1000f);
        lastFrameAt = now;
        int[] size = host.screenSize();
        float dirX = (held[3] ? 1 : 0) - (held[2] ? 1 : 0);
        float dirY = (held[1] ? 1 : 0) - (held[0] ? 1 : 0);
        float length = (float) Math.hypot(dirX, dirY);
        if (length > 0) {
            // Ease in: precise at first, fast when held (long-press keeps
            // moving because held state, not key repeats, drives this).
            float heldFor = (now - holdStartedAt) / 1000f;
            float ramp = Math.min(1f, heldFor / 0.9f);
            float speed = size[0] * (0.22f + 0.75f * ramp * ramp);
            fx += dirX / length * speed * dt;
            fy += dirY / length * speed * dt;
            clamp(size);
            if (cursor != null) host.moveCursor(cursor, x - pointerHalf(), y - pointerHalf());
            edgeScroll(size, dirX, dirY, now);
        }
        main.postDelayed(frameLoop, 16);
    }

    /**
     * Cursor pushed against a screen edge while holding that direction:
     * inject repeated swipes so lists/pages scroll under the cursor.
     */
    private void edgeScroll(int[] size, float dirX, float dirY, long now) {
        if (now - lastScrollAt < 420) return;
        float margin = Math.min(size[0], size[1]) * 0.07f;
        int dx = 0;
        int dy = 0;
        if (dirY > 0 && fy >= size[1] - 1 - margin) dy = -Math.round(size[1] * 0.38f);
        else if (dirY < 0 && fy <= margin) dy = Math.round(size[1] * 0.38f);
        if (dirX > 0 && fx >= size[0] - 1 - margin) dx = -Math.round(size[0] * 0.30f);
        else if (dirX < 0 && fx <= margin) dx = Math.round(size[0] * 0.30f);
        if (dx == 0 && dy == 0) return;
        lastScrollAt = now;
        // Start the swipe away from the very edge so it registers as a drag.
        int startX = Math.max(marginInt(size), Math.min(size[0] - marginInt(size), x));
        int startY = Math.max(marginInt(size), Math.min(size[1] - marginInt(size), y));
        host.scroll(startX, startY, dx, dy);
    }

    private static int marginInt(int[] size) {
        return Math.round(Math.min(size[0], size[1]) * 0.12f);
    }

    private void clamp(int[] size) {
        fx = Math.max(0, Math.min(size[0] - 1, fx));
        fy = Math.max(0, Math.min(size[1] - 1, fy));
        x = Math.round(fx);
        y = Math.round(fy);
    }

    /**
     * Round pointer (ring + center dot), centered in the view; the host
     * positions the view so this center sits on the click point.
     */
    static final class PointerView extends View {
        static final float SIZE_DP = 44f;
        private final Paint ring = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint ringEdge = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint dot = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint dotEdge = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final float scale;

        PointerView(Context context) {
            super(context);
            scale = context.getResources().getDisplayMetrics().density;
            ring.setColor(Color.WHITE);
            ring.setStyle(Paint.Style.STROKE);
            ring.setStrokeWidth(3.2f * scale);
            ringEdge.setColor(Color.argb(160, 0, 0, 0));
            ringEdge.setStyle(Paint.Style.STROKE);
            ringEdge.setStrokeWidth(5.6f * scale);
            dot.setColor(Color.WHITE);
            dot.setStyle(Paint.Style.FILL);
            dotEdge.setColor(Color.argb(180, 0, 0, 0));
            dotEdge.setStyle(Paint.Style.STROKE);
            dotEdge.setStrokeWidth(1.6f * scale);
            setLayerType(LAYER_TYPE_SOFTWARE, null);
        }

        @Override protected void onMeasure(int w, int h) {
            int size = Math.round(SIZE_DP * scale);
            setMeasuredDimension(size, size);
        }

        @Override protected void onDraw(Canvas canvas) {
            float c = SIZE_DP * scale / 2f;
            float ringRadius = 15f * scale;
            canvas.drawCircle(c, c, ringRadius, ringEdge);
            canvas.drawCircle(c, c, ringRadius, ring);
            float dotRadius = 3.6f * scale;
            canvas.drawCircle(c, c, dotRadius, dot);
            canvas.drawCircle(c, c, dotRadius, dotEdge);
        }
    }

    static WindowManager.LayoutParams overlayParams(int x, int y) {
        WindowManager.LayoutParams p = new WindowManager.LayoutParams(
                WindowManager.LayoutParams.WRAP_CONTENT,
                WindowManager.LayoutParams.WRAP_CONTENT,
                WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE
                        | WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
                        | WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
                android.graphics.PixelFormat.TRANSLUCENT);
        p.gravity = android.view.Gravity.TOP | android.view.Gravity.START;
        p.x = x;
        p.y = y;
        return p;
    }

    static int[] realScreenSize(Context context) {
        WindowManager wm = (WindowManager) context.getSystemService(Context.WINDOW_SERVICE);
        DisplayMetrics metrics = new DisplayMetrics();
        if (wm != null) wm.getDefaultDisplay().getRealMetrics(metrics);
        return new int[]{metrics.widthPixels, metrics.heightPixels};
    }
}
