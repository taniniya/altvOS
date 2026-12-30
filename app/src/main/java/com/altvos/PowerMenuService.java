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
import android.graphics.Bitmap;
import android.graphics.ColorSpace;
import android.hardware.HardwareBuffer;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.graphics.Path;
import android.util.Log;
import android.view.Display;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowManager;
import android.view.accessibility.AccessibilityEvent;
import android.accessibilityservice.GestureDescription;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;

public final class PowerMenuService extends AccessibilityService {
    private static final String PREFS = "home_override";
    private static final String KEY_ENABLED = "enabled";
    private static final String KEY_SWITCHER_INTERCEPT = "switcher_intercept";
    private static final long SWITCHER_LAUNCH_FALLBACK_MS = 220L;
    private static final long RECENT_APP_GRACE_MS = 500L;
    private static volatile PowerMenuService connected;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable launchHome = this::launchAltVos;
    private final ExecutorService captureExecutor = Executors.newSingleThreadExecutor(r -> {
        Thread t = new Thread(r, "altvos-switcher-capture");
        t.setDaemon(true);
        return t;
    });
    private volatile boolean override;
    private volatile boolean switcherIntercept = true;
    private volatile Set<String> targetPackages = Collections.emptySet();
    private volatile Set<String> targetActivities = Collections.emptySet();
    private volatile String currentForegroundPackage = "";
    private volatile String lastTrackableAppPackage = "";
    private String pendingRecentFromApp = "";
    private long pendingRecentAtMs;
    private volatile long lastLeftAppMs;
    private long lastWindowRedirect;
    private long lastHomeKeyMs;
    private long lastRecentsDialogMs;
    private long lastRecentsWindowMs;
    private long lastCaptureMs;
    private boolean receiverRegistered;
    private MouseMode mouse;
    private WindowManager windowManager;
    private boolean cursorAttached;

    private final BroadcastReceiver systemDialogReceiver = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) {
            if (intent == null) return;
            String action = intent.getAction();
            String reason = intent.getStringExtra("reason");
            long now = SystemClock.uptimeMillis();
            if (HomeOverridePolicy.isHomeKeyDialog(action, reason)) {
                handleHomeKeyDialog(now);
            } else if (AppSwitcherPolicy.isRecentAppsDialog(action, reason)) {
                handleRecentAppsDialog(now);
            }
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
        AppSwitcherStore.refreshUsageStatsAsync(this, true);
        Log.i(AppSwitcherStore.TAG, "PowerMenuService connected api=" + Build.VERSION.SDK_INT
                + " override=" + override + " switcherIntercept=" + switcherIntercept);
    }

    @Override protected boolean onKeyEvent(KeyEvent event) {
        MouseMode m = mouse;
        if (m != null && m.onKeyEvent(event)) return true;
        return super.onKeyEvent(event);
    }

    @Override public boolean onUnbind(Intent intent) {
        if (mouse != null) mouse.setOn(false);
        if (connected == this) connected = null;
        main.removeCallbacksAndMessages(null);
        unregisterSystemDialogReceiver();
        return super.onUnbind(intent);
    }

    @Override public void onDestroy() {
        if (mouse != null) mouse.setOn(false);
        if (connected == this) connected = null;
        main.removeCallbacksAndMessages(null);
        unregisterSystemDialogReceiver();
        captureExecutor.shutdown();
        super.onDestroy();
    }

    @Override public void onAccessibilityEvent(AccessibilityEvent event) {
        if (event == null || event.getEventType() != AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED) {
            return;
        }
        CharSequence pkgSeq = event.getPackageName();
        CharSequence clsSeq = event.getClassName();
        if (pkgSeq == null) return;
        String pkg = pkgSeq.toString();
        String cls = clsSeq == null ? "" : clsSeq.toString();
        long now = SystemClock.uptimeMillis();

        if (AppSwitcherPolicy.isRecentsWindow(pkg, cls)) {
            String fromApp = resolveFromPackage(now);
            if (fromApp.isEmpty() && !pendingRecentFromApp.isEmpty()
                    && pendingRecentAtMs > 0 && now >= pendingRecentAtMs
                    && (now - pendingRecentAtMs) <= AppSwitcherPolicy.PENDING_RECENTS_WINDOW_MS) {
                fromApp = pendingRecentFromApp;
            }
            Log.i(AppSwitcherStore.TAG, "recents_window pkg=" + pkg + " cls=" + cls
                    + " fromApp=" + fromApp);
            // Never suppress recents_window because of the preceding recentapps broadcast:
            // Android launches RecentsActivity 80-300 ms AFTER recentapps, on top of altvOS.
            if (switcherIntercept
                    && AppSwitcherPolicy.shouldInterceptRecentsWindow(lastRecentsWindowMs, now)) {
                lastRecentsWindowMs = now;
                openAppSwitcher("recents_window", fromApp);
            }
            return;
        }

        if (AppSwitcherPolicy.isTrackableApp(getPackageName(), pkg, targetPackages)) {
            if (!pkg.equals(currentForegroundPackage)) {
                Log.i(AppSwitcherStore.TAG, "foreground app=" + pkg + " cls=" + cls);
                AppSwitcherStore.recordObserved(this, pkg);
                AppSwitcherStore.refreshUsageStatsAsync(this, false);
            }
            currentForegroundPackage = pkg;
            lastTrackableAppPackage = pkg;
            lastLeftAppMs = 0L;
            pendingRecentFromApp = "";
            pendingRecentAtMs = 0L;
        } else if (getPackageName().equals(pkg)) {
            if (AppSwitcherPolicy.isTrackableApp(getPackageName(), currentForegroundPackage, targetPackages)) {
                lastLeftAppMs = now;
            }
            currentForegroundPackage = pkg;
        }

        if (!override) return;
        if (!HomeOverridePolicy.shouldRedirect(
                true, targetPackages, targetActivities,
                pkgSeq, clsSeq, now, lastWindowRedirect)) {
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

    static boolean switcherInterceptEnabled(Context context) {
        return context.getSharedPreferences(PREFS, MODE_PRIVATE)
                .getBoolean(KEY_SWITCHER_INTERCEPT, true);
    }

    static void setSwitcherInterceptEnabled(Context context, boolean enabled) {
        context.getSharedPreferences(PREFS, MODE_PRIVATE)
                .edit().putBoolean(KEY_SWITCHER_INTERCEPT, enabled).apply();
        PowerMenuService service = connected;
        if (service != null) service.configure();
    }

    static boolean showMenu() {
        PowerMenuService service = connected;
        return service != null && service.performGlobalAction(GLOBAL_ACTION_POWER_DIALOG);
    }

    static String lastForegroundApp() {
        PowerMenuService service = connected;
        return service == null ? "" : service.lastTrackableAppPackage;
    }

    static void noteHomeInteraction() {
        PowerMenuService service = connected;
        if (service != null) {
            service.lastLeftAppMs = 0L;
        }
    }

    private String resolveFromPackage(long now) {
        String fg = currentForegroundPackage;
        if (AppSwitcherPolicy.isTrackableApp(getPackageName(), fg, targetPackages)) {
            return fg;
        }
        String last = lastTrackableAppPackage;
        if (!last.isEmpty() && lastLeftAppMs > 0 && now >= lastLeftAppMs
                && (now - lastLeftAppMs) <= RECENT_APP_GRACE_MS) {
            return last;
        }
        return "";
    }

    private void handleHomeKeyDialog(long now) {
        String fg = currentForegroundPackage;
        String fromApp = resolveFromPackage(now);
        boolean doubleTap = AppSwitcherPolicy.isDoubleHome(lastHomeKeyMs, now);
        long deltaMs = lastHomeKeyMs > 0 ? (now - lastHomeKeyMs) : -1L;
        lastHomeKeyMs = now;

        Log.i(AppSwitcherStore.TAG, "dialog reason=homekey fg=" + fg
                + " fromApp=" + fromApp + " deltaMs=" + deltaMs + " doubleTap=" + doubleTap);

        if (AppSwitcherPolicy.isTrackableApp(getPackageName(), fg, targetPackages)) {
            capturePreview(fg, "homekey", null);
        }

        if (doubleTap && switcherIntercept
                && AppSwitcherPolicy.shouldInterceptRecents(lastRecentsDialogMs, now)) {
            lastRecentsDialogMs = now;
            pendingRecentFromApp = fromApp;
            pendingRecentAtMs = now;
            if (fromApp.isEmpty() && getPackageName().equals(fg)) {
                AppSwitcherStore.recordHomeActive(this);
            }
            main.removeCallbacks(launchHome);
            openAppSwitcher("double_home", fromApp);
            return;
        }

        if (override) {
            main.removeCallbacks(launchHome);
            main.postDelayed(launchHome, HomeOverridePolicy.HOME_KEY_DELAY_MS);
        }
    }

    private void handleRecentAppsDialog(long now) {
        String fg = currentForegroundPackage;
        String fromApp = resolveFromPackage(now);
        Log.i(AppSwitcherStore.TAG, "dialog reason=recentapps fg=" + fg + " fromApp=" + fromApp);

        boolean shouldOpen = switcherIntercept
                && AppSwitcherPolicy.shouldInterceptRecents(lastRecentsDialogMs, now);
        if (shouldOpen) {
            lastRecentsDialogMs = now;
            pendingRecentFromApp = fromApp;
            pendingRecentAtMs = now;
        }

        if (AppSwitcherPolicy.isTrackableApp(getPackageName(), fg, targetPackages)) {
            if (shouldOpen) {
                AtomicBoolean launched = new AtomicBoolean(false);
                Runnable triggerLaunch = () -> {
                    if (launched.compareAndSet(false, true)) {
                        openAppSwitcher("recentapps", fg);
                    }
                };
                main.postDelayed(triggerLaunch, SWITCHER_LAUNCH_FALLBACK_MS);
                capturePreview(fg, "recentapps", () -> {
                    main.removeCallbacks(triggerLaunch);
                    main.post(triggerLaunch);
                });
            } else {
                capturePreview(fg, "recentapps", null);
            }
        } else if (shouldOpen) {
            if (fromApp.isEmpty() && getPackageName().equals(fg)) {
                AppSwitcherStore.recordHomeActive(this);
            }
            openAppSwitcher("recentapps", fromApp);
        }
    }

    private void capturePreview(String packageName, String trigger, Runnable afterHardwareCopy) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            if (afterHardwareCopy != null) afterHardwareCopy.run();
            return;
        }
        long now = SystemClock.uptimeMillis();
        if (!AppSwitcherPolicy.canCaptureNow(lastCaptureMs, now)) {
            Log.i(AppSwitcherStore.TAG, "capture pkg=" + packageName + " trigger=" + trigger
                    + " status=RATE_LIMITED gapMs=" + (now - lastCaptureMs));
            if (afterHardwareCopy != null) afterHardwareCopy.run();
            return;
        }
        lastCaptureMs = now;
        try {
            takeScreenshot(Display.DEFAULT_DISPLAY, captureExecutor, new TakeScreenshotCallback() {
                @Override public void onSuccess(ScreenshotResult result) {
                    long captureLatencyMs = SystemClock.uptimeMillis() - now;
                    // HardwareBuffer already holds the frozen frame from SurfaceFlinger.
                    // Launch altvOS immediately (~15 ms) so it beats stock RecentsActivity
                    // while software copy and JPEG encoding finish in the background.
                    if (afterHardwareCopy != null) afterHardwareCopy.run();
                    Bitmap software = null;
                    HardwareBuffer buffer = null;
                    try {
                        buffer = result.getHardwareBuffer();
                        ColorSpace colorSpace = result.getColorSpace();
                        Bitmap hw = Bitmap.wrapHardwareBuffer(buffer, colorSpace);
                        if (hw != null) {
                            software = hw.copy(Bitmap.Config.RGB_565, false);
                            if (software == null) {
                                software = hw.copy(Bitmap.Config.ARGB_8888, false);
                            }
                            hw.recycle();
                        }
                    } catch (RuntimeException | OutOfMemoryError error) {
                        Log.w(AppSwitcherStore.TAG, "capture pkg=" + packageName
                                + " trigger=" + trigger + " status=WRAP_ERROR msg=" + error);
                    } finally {
                        if (buffer != null) {
                            try {
                                buffer.close();
                            } catch (RuntimeException ignored) { }
                        }
                    }
                    if (software != null) {
                        try {
                            AppSwitcherStore.saveScreenshot(
                                    PowerMenuService.this,
                                    packageName,
                                    software,
                                    trigger,
                                    captureLatencyMs);
                        } finally {
                            software.recycle();
                        }
                    } else {
                        Log.w(AppSwitcherStore.TAG, "capture pkg=" + packageName
                                + " trigger=" + trigger + " status=NULL_BITMAP captureMs="
                                + captureLatencyMs);
                    }
                }

                @Override public void onFailure(int errorCode) {
                    long captureLatencyMs = SystemClock.uptimeMillis() - now;
                    Log.w(AppSwitcherStore.TAG, "capture pkg=" + packageName
                            + " trigger=" + trigger + " status=FAILED code=" + errorCode
                            + " captureMs=" + captureLatencyMs);
                    if (afterHardwareCopy != null) afterHardwareCopy.run();
                }
            });
        } catch (RuntimeException error) {
            Log.w(AppSwitcherStore.TAG, "capture pkg=" + packageName + " trigger=" + trigger
                    + " status=EXCEPTION msg=" + error);
            if (afterHardwareCopy != null) afterHardwareCopy.run();
        }
    }

    private void openAppSwitcher(String trigger, String fromPackage) {
        Log.i(AppSwitcherStore.TAG, "openAppSwitcher trigger=" + trigger + " from=" + fromPackage);
        try {
            Intent intent = new Intent(this, LauncherActivity.class);
            intent.setAction(AppSwitcherPolicy.ACTION_OPEN_APP_SWITCHER);
            intent.putExtra(AppSwitcherPolicy.EXTRA_TRIGGER, trigger);
            intent.putExtra(AppSwitcherPolicy.EXTRA_FROM_PACKAGE, fromPackage == null ? "" : fromPackage);
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK
                    | Intent.FLAG_ACTIVITY_REORDER_TO_FRONT
                    | Intent.FLAG_ACTIVITY_SINGLE_TOP
                    | Intent.FLAG_ACTIVITY_NO_ANIMATION);
            ActivityOptions options = ActivityOptions.makeCustomAnimation(this, 0, 0);
            startActivity(intent, options.toBundle());
        } catch (RuntimeException error) {
            Log.w(AppSwitcherStore.TAG, "openAppSwitcher failed: " + error);
        }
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
    private void registerSystemDialogReceiver() {
        if (receiverRegistered) return;
        try {
            IntentFilter filter = new IntentFilter(Intent.ACTION_CLOSE_SYSTEM_DIALOGS);
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                registerReceiver(systemDialogReceiver, filter, Context.RECEIVER_EXPORTED);
            } else {
                registerReceiver(systemDialogReceiver, filter);
            }
            receiverRegistered = true;
        } catch (RuntimeException ignored) { }
    }

    private void unregisterSystemDialogReceiver() {
        if (!receiverRegistered) return;
        receiverRegistered = false;
        try {
            unregisterReceiver(systemDialogReceiver);
        } catch (RuntimeException ignored) { }
    }

    private void configure() {
        boolean enabled = overrideEnabled(this);
        switcherIntercept = switcherInterceptEnabled(this);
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

        if (!override) {
            main.removeCallbacks(launchHome);
        }
        registerSystemDialogReceiver();

        AccessibilityServiceInfo info = getServiceInfo();
        if (info == null) info = new AccessibilityServiceInfo();
        info.feedbackType = AccessibilityServiceInfo.FEEDBACK_GENERIC;
        // Always filter keys so mic+OK can toggle mouse mode system-wide, and
        // always receive window-state events for App Switcher foreground
        // tracking (home-override redirect is gated by `override` in the handler).
        info.flags = AccessibilityServiceInfo.DEFAULT
                | AccessibilityServiceInfo.FLAG_REQUEST_FILTER_KEY_EVENTS;
        info.eventTypes = AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED;
        info.packageNames = null;
        setServiceInfo(info);
    }
}
