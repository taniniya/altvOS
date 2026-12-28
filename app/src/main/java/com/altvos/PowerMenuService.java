package com.altvos;

import android.accessibilityservice.AccessibilityService;
import android.accessibilityservice.AccessibilityServiceInfo;
import android.annotation.SuppressLint;
import android.app.ActivityOptions;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.ComponentName;
import android.content.IntentFilter;
import android.provider.Settings;
import android.text.TextUtils;
import android.content.pm.ResolveInfo;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.graphics.Path;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowManager;
import android.view.accessibility.AccessibilityEvent;
import android.accessibilityservice.GestureDescription;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

public final class PowerMenuService extends AccessibilityService {
    private static final String PREFS = "home_override";
    private static final String KEY_ENABLED = "enabled";
    private static volatile PowerMenuService connected;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable launchHome = this::launchAltVos;
    private volatile boolean override;
    private volatile Set<String> targetPackages = Collections.emptySet();
    private volatile Set<String> targetActivities = Collections.emptySet();
    private long lastWindowRedirect;
    private boolean receiverRegistered;
    private MouseMode mouse;
    private WindowManager windowManager;
    private boolean cursorAttached;

    private final BroadcastReceiver homeKeyReceiver = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) {
            if (!override || intent == null) return;
            if (!HomeOverridePolicy.isHomeKeyDialog(
                    intent.getAction(), intent.getStringExtra("reason"))) {
                return;
            }
            main.removeCallbacks(launchHome);
            main.postDelayed(launchHome, HomeOverridePolicy.HOME_KEY_DELAY_MS);
        }
    };

    @Override protected void onServiceConnected() {
        connected = this;
        mouse = new MouseMode(this, new MouseMode.Host() {
            @Override public void attachCursor(View cursor, int x, int y) {
                windowManager = (WindowManager) getSystemService(WINDOW_SERVICE);
                if (windowManager == null || cursorAttached) return;
                try {
                    windowManager.addView(cursor, MouseMode.overlayParams(x, y));
                    cursorAttached = true;
                } catch (RuntimeException ignored) { }
            }
            @Override public void moveCursor(View cursor, int x, int y) {
                if (windowManager == null || !cursorAttached) return;
                try {
                    WindowManager.LayoutParams p =
                            (WindowManager.LayoutParams) cursor.getLayoutParams();
                    p.x = x; p.y = y;
                    windowManager.updateViewLayout(cursor, p);
                } catch (RuntimeException ignored) { }
            }
            @Override public void detachCursor(View cursor) {
                if (windowManager == null || !cursorAttached) return;
                try { windowManager.removeView(cursor); } catch (RuntimeException ignored) { }
                cursorAttached = false;
            }
            @Override public void click(int x, int y, boolean longPress) {
                Path path = new Path();
                path.moveTo(x, y);
                GestureDescription gesture = new GestureDescription.Builder()
                        .addStroke(new GestureDescription.StrokeDescription(
                                path, 0, longPress ? 600 : 60))
                        .build();
                dispatchGesture(gesture, null, null);
            }
            @Override public void scroll(int x, int y, int dx, int dy) {
                int[] size = MouseMode.realScreenSize(PowerMenuService.this);
                Path path = new Path();
                path.moveTo(x, y);
                path.lineTo(Math.max(0, Math.min(size[0] - 1, x + dx)),
                        Math.max(0, Math.min(size[1] - 1, y + dy)));
                GestureDescription gesture = new GestureDescription.Builder()
                        .addStroke(new GestureDescription.StrokeDescription(path, 0, 300))
                        .build();
                dispatchGesture(gesture, null, null);
            }
            @Override public int[] screenSize() { return MouseMode.realScreenSize(PowerMenuService.this); }
        });
        configure();
    }

    @Override protected boolean onKeyEvent(KeyEvent event) {
        MouseMode m = mouse;
        if (m != null && m.onKeyEvent(event)) return true;
        return super.onKeyEvent(event);
    }

    @Override public boolean onUnbind(Intent intent) {
        if (mouse != null) mouse.setOn(false);
        if (connected == this) connected = null;
        main.removeCallbacks(launchHome);
        unregisterHomeKeyReceiver();
        return super.onUnbind(intent);
    }

    @Override public void onDestroy() {
        if (mouse != null) mouse.setOn(false);
        if (connected == this) connected = null;
        main.removeCallbacks(launchHome);
        unregisterHomeKeyReceiver();
        super.onDestroy();
    }

    @Override public void onAccessibilityEvent(AccessibilityEvent event) {
        if (!override || event == null
                || event.getEventType() != AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED) {
            return;
        }
        long now = SystemClock.uptimeMillis();
        if (!HomeOverridePolicy.shouldRedirect(
                true, targetPackages, targetActivities,
                event.getPackageName(), event.getClassName(), now, lastWindowRedirect)) {
            return;
        }
        lastWindowRedirect = now;
        main.removeCallbacks(launchHome);
        launchAltVos();
    }

    @Override public void onInterrupt() {}

    static boolean ready() { return connected != null; }

    static boolean mouseOn() {
        PowerMenuService service = connected;
        return service != null && service.mouse != null && service.mouse.isOn();
    }

    static boolean toggleMouse() {
        PowerMenuService service = connected;
        if (service == null || service.mouse == null) return false;
        service.mouse.toggle();
        return true;
    }

    /**
     * Enable this service directly via Settings.Secure. TV builds often
     * have no accessibility settings activity at all (tank LineageOS 14.1:
     * ACTION_ACCESSIBILITY_SETTINGS resolves to nothing), so opening that
     * screen can never work there. Needs WRITE_SECURE_SETTINGS, granted
     * once via adb (development permission); returns false without it.
     */
    static boolean enableSelf(Context context) {
        if (ready()) return true;
        try {
            String self = new ComponentName(context, PowerMenuService.class)
                    .flattenToString();
            String current = Settings.Secure.getString(context.getContentResolver(),
                    Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES);
            if (TextUtils.isEmpty(current)) {
                Settings.Secure.putString(context.getContentResolver(),
                        Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES, self);
            } else if (!current.contains(self)) {
                Settings.Secure.putString(context.getContentResolver(),
                        Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES,
                        current + ":" + self);
            }
            Settings.Secure.putInt(context.getContentResolver(),
                    Settings.Secure.ACCESSIBILITY_ENABLED, 1);
            return true;
        } catch (RuntimeException | LinkageError denied) {
            return false;
        }
    }

    static boolean overrideEnabled(Context context) {
        return context.getSharedPreferences(PREFS, MODE_PRIVATE).getBoolean(KEY_ENABLED, false);
    }

    static void setOverrideEnabled(Context context, boolean enabled) {
        context.getSharedPreferences(PREFS, MODE_PRIVATE).edit().putBoolean(KEY_ENABLED, enabled).apply();
        PowerMenuService service = connected;
        if (service != null) service.configure();
    }

    static boolean showMenu() {
        PowerMenuService service = connected;
        return service != null && service.performGlobalAction(GLOBAL_ACTION_POWER_DIALOG);
    }

    private void launchAltVos() {
        try {
            Intent intent = new Intent(this, LauncherActivity.class);
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK
                    | Intent.FLAG_ACTIVITY_REORDER_TO_FRONT
                    | Intent.FLAG_ACTIVITY_SINGLE_TOP
                    | Intent.FLAG_ACTIVITY_NO_ANIMATION);
            ActivityOptions options = ActivityOptions.makeCustomAnimation(this, 0, 0);
            startActivity(intent, options.toBundle());
        } catch (RuntimeException ignored) { }
    }

    @SuppressWarnings("deprecation")
    @SuppressLint("UnspecifiedRegisterReceiverFlag")
    private void registerHomeKeyReceiver() {
        if (receiverRegistered) return;
        try {
            IntentFilter filter = new IntentFilter(Intent.ACTION_CLOSE_SYSTEM_DIALOGS);
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                registerReceiver(homeKeyReceiver, filter, Context.RECEIVER_EXPORTED);
            } else {
                registerReceiver(homeKeyReceiver, filter);
            }
            receiverRegistered = true;
        } catch (RuntimeException ignored) { }
    }

    private void unregisterHomeKeyReceiver() {
        if (!receiverRegistered) return;
        receiverRegistered = false;
        try {
            unregisterReceiver(homeKeyReceiver);
        } catch (RuntimeException ignored) { }
    }

    private void configure() {
        boolean enabled = overrideEnabled(this);
        Set<String> packages = new HashSet<>();
        Set<String> activities = new HashSet<>();
        if (enabled) {
            try {
                Intent home = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_HOME);
                List<ResolveInfo> resolved = getPackageManager().queryIntentActivities(home, 0);
                String own = getPackageName();
                for (ResolveInfo item : resolved) {
                    if (item.activityInfo == null) continue;
                    String pkg = item.activityInfo.packageName;
                    String name = item.activityInfo.name;
                    if (HomeOverridePolicy.isTargetHome(own, pkg, name)) {
                        packages.add(pkg);
                        activities.add(HomeOverridePolicy.normalizeClassName(pkg, name));
                    }
                }
            } catch (RuntimeException ignored) { }
        }
        override = enabled && !packages.isEmpty();
        targetPackages = packages.isEmpty() ? Collections.emptySet() : Collections.unmodifiableSet(packages);
        targetActivities = activities.isEmpty() ? Collections.emptySet() : Collections.unmodifiableSet(activities);

        if (override) {
            registerHomeKeyReceiver();
        } else {
            main.removeCallbacks(launchHome);
            unregisterHomeKeyReceiver();
        }

        AccessibilityServiceInfo info = getServiceInfo();
        if (info == null) info = new AccessibilityServiceInfo();
        info.feedbackType = AccessibilityServiceInfo.FEEDBACK_GENERIC;
        // Always filter keys so mic+OK can toggle mouse mode system-wide.
        info.flags = AccessibilityServiceInfo.DEFAULT
                | AccessibilityServiceInfo.FLAG_REQUEST_FILTER_KEY_EVENTS;
        if (override) {
            info.eventTypes = AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED;
            info.packageNames = targetPackages.toArray(new String[0]);
        } else {
            info.eventTypes = 0;
            info.packageNames = null;
        }
        setServiceInfo(info);
    }
}
