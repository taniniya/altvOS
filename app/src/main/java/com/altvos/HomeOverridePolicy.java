package com.altvos;

import java.util.Locale;
import java.util.Set;

// Pure matching logic for optional stock-launcher Home interception.
final class HomeOverridePolicy {
    static final long DEBOUNCE_MS = 250L;
    static final long HOME_KEY_DELAY_MS = 35L;
    static final String ACTION_CLOSE_SYSTEM_DIALOGS = "android.intent.action.CLOSE_SYSTEM_DIALOGS";
    static final String REASON_HOME_KEY = "homekey";

    private HomeOverridePolicy() {}

    static boolean isHomeKeyDialog(String action, String reason) {
        return ACTION_CLOSE_SYSTEM_DIALOGS.equals(action) && REASON_HOME_KEY.equals(reason);
    }

    static boolean isTargetHome(String ownPackage, String packageName, String activityName) {
        if (packageName == null || packageName.isEmpty()
                || activityName == null || activityName.isEmpty()) {
            return false;
        }
        if (packageName.equals(ownPackage)) return false;
        if (packageName.equals("com.android.tv.settings")
                || packageName.equals("com.android.settings")
                || packageName.equals("com.android.provision")
                || packageName.equals("com.google.android.tungsten.setupwraith")) {
            return false;
        }
        String lower = activityName.toLowerCase(Locale.ROOT);
        return !lower.contains("fallbackhome")
                && !lower.contains("provision")
                && !lower.contains("setupwizard");
    }

    static String normalizeClassName(String packageName, CharSequence className) {
        if (packageName == null || className == null) return "";
        String name = className.toString();
        if (name.isEmpty()) return "";
        return name.charAt(0) == '.' ? packageName + name : name;
    }

    static boolean shouldRedirect(
            boolean enabled,
            Set<String> targetPackages,
            Set<String> targetActivities,
            CharSequence packageName,
            CharSequence className,
            long nowMs,
            long lastRedirectMs) {
        if (!enabled || packageName == null || className == null) return false;
        String pkg = packageName.toString();
        if (!targetPackages.contains(pkg)) return false;
        if (lastRedirectMs > 0 && nowMs >= lastRedirectMs && (nowMs - lastRedirectMs) < DEBOUNCE_MS) {
            return false;
        }
        String fullClass = normalizeClassName(pkg, className);
        return targetActivities.contains(fullClass);
    }
}
