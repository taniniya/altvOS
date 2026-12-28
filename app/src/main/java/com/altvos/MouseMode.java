package com.altvos;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Path;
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
            if (down) move(code, event.getRepeatCount());
            return true;
        }
        return false;
    }

    void toggle() { setOn(!on); }

    void setOn(boolean enabled) {
        if (on == enabled) return;
        on = enabled;
        main.post(() -> {
            if (enabled) {
                int[] size = host.screenSize();
                if (x < 0) { x = size[0] / 2; y = size[1] / 2; }
                clamp(size);
                if (cursor == null) cursor = new CursorView(context);
                host.attachCursor(cursor, x, y);
            } else if (cursor != null) {
                host.detachCursor(cursor);
            }
        });
    }

    private void move(int code, int repeat) {
        int[] size = host.screenSize();
        int step = Math.round(Math.min(110f, 16f + repeat * 5f) * density);
        if (code == KeyEvent.KEYCODE_DPAD_LEFT) x -= step;
        if (code == KeyEvent.KEYCODE_DPAD_RIGHT) x += step;
        if (code == KeyEvent.KEYCODE_DPAD_UP) y -= step;
        if (code == KeyEvent.KEYCODE_DPAD_DOWN) y += step;
        clamp(size);
        if (cursor != null) {
            final int cx = x, cy = y;
            main.post(() -> host.moveCursor(cursor, cx, cy));
        }
    }

    private void clamp(int[] size) {
        x = Math.max(0, Math.min(size[0] - 1, x));
        y = Math.max(0, Math.min(size[1] - 1, y));
    }

    /** Arrow pointer, tip at the view's top-left corner. */
    static final class CursorView extends View {
        private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint stroke = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Path arrow = new Path();
        private final float scale;

        CursorView(Context context) {
            super(context);
            scale = context.getResources().getDisplayMetrics().density;
            fill.setColor(Color.WHITE);
            fill.setStyle(Paint.Style.FILL);
            stroke.setColor(Color.BLACK);
            stroke.setStyle(Paint.Style.STROKE);
            stroke.setStrokeWidth(1.6f * scale);
            stroke.setStrokeJoin(Paint.Join.ROUND);
            float s = scale;
            arrow.moveTo(2 * s, 1 * s);
            arrow.lineTo(2 * s, 26 * s);
            arrow.lineTo(9 * s, 20 * s);
            arrow.lineTo(13 * s, 30 * s);
            arrow.lineTo(17 * s, 28.5f * s);
            arrow.lineTo(13 * s, 18.5f * s);
            arrow.lineTo(21 * s, 18.5f * s);
            arrow.close();
            setLayerType(LAYER_TYPE_SOFTWARE, null);
        }

        @Override protected void onMeasure(int w, int h) {
            setMeasuredDimension(Math.round(24 * scale), Math.round(34 * scale));
        }

        @Override protected void onDraw(Canvas canvas) {
            canvas.drawPath(arrow, fill);
            canvas.drawPath(arrow, stroke);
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
