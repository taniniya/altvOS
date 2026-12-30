package com.altvos;

import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;

// Pure decision logic for App Switcher trigger detection, foreground app tracking,
// unified timestamped MRU ordering, and blank/DRM screenshot filtering.
final class AppSwitcherPolicy {
    static final String ACTION_OPEN_APP_SWITCHER = "com.altvos.action.OPEN_APP_SWITCHER";
    static final String EXTRA_TRIGGER = "trigger";
    static final String EXTRA_FROM_PACKAGE = "from_package";
    static final String REASON_RECENT_APPS = "recentapps";
    static final String HOME_KEY = "";
    static final String HOME_TOKEN = "__home__";
    static final String HOME_FILE_NAME = "_home.jpg";
    static final long DOUBLE_HOME_WINDOW_MS = 450L;
    static final long RECENTS_INTERCEPT_DEBOUNCE_MS = 400L;
    static final long RECENTS_WINDOW_DEBOUNCE_MS = 160L;
    static final long RECENTS_DUPLICATE_WINDOW_MS = 900L;
    static final long PENDING_RECENTS_WINDOW_MS = 1200L;
    static final long MIN_CAPTURE_GAP_MS = 1050L;

    static final class FrameStats {
        final int avgLuma;
        final int nonBlackPercent;
        final int variance;
        final boolean valid;

        FrameStats(int avgLuma, int nonBlackPercent, int variance, boolean valid) {
            this.avgLuma = avgLuma;
            this.nonBlackPercent = nonBlackPercent;
            this.variance = variance;
            this.valid = valid;
        }
    }

    private AppSwitcherPolicy() {}

    static boolean isRecentAppsDialog(String action, String reason) {
        return HomeOverridePolicy.ACTION_CLOSE_SYSTEM_DIALOGS.equals(action)
                && REASON_RECENT_APPS.equals(reason);
    }

    static boolean isRecentsWindow(CharSequence packageName, CharSequence className) {
        if (packageName == null || className == null) return false;
        String pkg = packageName.toString();
        String full = HomeOverridePolicy.normalizeClassName(pkg, className);
        if (full.isEmpty()) return false;
        String lower = full.toLowerCase(Locale.ROOT);
        if (lower.endsWith(".recentsactivity") || lower.contains("recentsactivity")) {
            return true;
        }
        return ("com.android.launcher3".equals(pkg) || "com.android.systemui".equals(pkg))
                && (lower.contains("recents") || lower.contains("overview"));
    }

    static boolean isTrackableApp(String ownPackage, CharSequence packageName, Set<String> homePackages) {
        if (packageName == null) return false;
        String pkg = packageName.toString();
        if (pkg.isEmpty() || pkg.equals(ownPackage)) return false;
        if (homePackages != null && homePackages.contains(pkg)) return false;
        return !"android".equals(pkg)
                && !"com.android.systemui".equals(pkg)
                && !"com.android.launcher3".equals(pkg)
                && !"com.google.android.tvlauncher".equals(pkg)
                && !"com.google.android.apps.tv.launcherx".equals(pkg)
                && !"com.android.tv.settings".equals(pkg)
                && !"com.android.settings".equals(pkg)
                && !"com.android.packageinstaller".equals(pkg)
                && !"com.google.android.packageinstaller".equals(pkg)
                && !"com.android.permissioncontroller".equals(pkg)
                && !"com.google.android.permissioncontroller".equals(pkg)
                && !"com.google.android.katniss".equals(pkg)
                && !"com.google.android.backdrop".equals(pkg)
                && !"com.google.android.tvrecommendations".equals(pkg)
                && !"com.mediatek.tv.service".equals(pkg)
                && !"com.android.tv.provision".equals(pkg)
                && !"com.google.android.tungsten.setupwraith".equals(pkg)
                && !"com.google.android.gms".equals(pkg)
                && !"com.google.android.gsf".equals(pkg)
                && !"com.google.android.inputmethod.latin".equals(pkg)
                && !"com.android.inputmethod.latin".equals(pkg);
    }

    static boolean isDismissed(long dismissedAtMs, long lastUsedAtMs) {
        return dismissedAtMs > 0 && lastUsedAtMs <= dismissedAtMs;
    }

    static boolean isDoubleHome(long previousMs, long nowMs) {
        return previousMs > 0 && nowMs >= previousMs && (nowMs - previousMs) <= DOUBLE_HOME_WINDOW_MS;
    }

    static boolean shouldInterceptRecents(long lastInterceptMs, long nowMs) {
        return lastInterceptMs <= 0
                || nowMs < lastInterceptMs
                || (nowMs - lastInterceptMs) >= RECENTS_INTERCEPT_DEBOUNCE_MS;
    }

    static boolean shouldInterceptRecentsWindow(long lastWindowMs, long nowMs) {
        return lastWindowMs <= 0
                || nowMs < lastWindowMs
                || (nowMs - lastWindowMs) >= RECENTS_WINDOW_DEBOUNCE_MS;
    }

    static boolean canCaptureNow(long lastCaptureMs, long nowMs) {
        return lastCaptureMs <= 0
                || nowMs < lastCaptureMs
                || (nowMs - lastCaptureMs) >= MIN_CAPTURE_GAP_MS;
    }

    // Resolves the calling package for an OPEN_APP_SWITCHER intent without corrupting
    // Home-origin launches when Android's RecentsActivity briefly pauses LauncherActivity.
    static String resolveIntentFromPackage(
            String ownPackage,
            boolean hasFromExtra,
            String explicitFrom,
            boolean activityResumed,
            List<String> recentEntries,
            String lastForegroundApp) {
        if (hasFromExtra) {
            return explicitFrom == null ? "" : explicitFrom;
        }
        if (explicitFrom != null && !explicitFrom.isEmpty()) {
            return explicitFrom;
        }
        if (activityResumed) {
            return "";
        }
        if (recentEntries != null && !recentEntries.isEmpty()) {
            String newest = recentEntries.get(0);
            if (HOME_KEY.equals(newest)) {
                return "";
            }
            if (newest != null && !newest.isEmpty() && !newest.equals(ownPackage)) {
                return newest;
            }
        }
        if (lastForegroundApp != null && !lastForegroundApp.isEmpty()
                && !lastForegroundApp.equals(ownPackage)) {
            return lastForegroundApp;
        }
        return "";
    }

    static boolean shouldIgnoreDuplicateSwitcherRequest(
            String trigger,
            boolean switcherActive,
            long lastRequestMs,
            long nowMs) {
        if (!"recents_window".equals(trigger)) {
            return false;
        }
        return switcherActive
                || (lastRequestMs > 0 && nowMs >= lastRequestMs
                        && (nowMs - lastRequestMs) < RECENTS_DUPLICATE_WINDOW_MS);
    }

    static String cacheFileName(String packageName) {
        if (packageName == null || packageName.isEmpty()) return "";
        if (HOME_TOKEN.equals(packageName)) return HOME_FILE_NAME;
        StringBuilder out = new StringBuilder(packageName.length() + 4);
        for (int i = 0; i < packageName.length(); i++) {
            char c = packageName.charAt(i);
            if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z')
                    || (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '-') {
                out.append(c);
            } else {
                out.append('_');
            }
        }
        return out.append(".jpg").toString();
    }

    // Classifies sampled ARGB pixels from a screenshot to reject all-black DRM/FLAG_SECURE
    // surfaces or completely blank transition frames.
    static FrameStats classifyFrame(int[] samplePixels) {
        if (samplePixels == null || samplePixels.length == 0) {
            return new FrameStats(0, 0, 0, false);
        }
        long sum = 0;
        long sumSq = 0;
        int nonBlack = 0;
        for (int c : samplePixels) {
            int r = (c >> 16) & 0xFF;
            int g = (c >> 8) & 0xFF;
            int b = c & 0xFF;
            int luma = (r * 77 + g * 150 + b * 29) >> 8;
            sum += luma;
            sumSq += (long) luma * luma;
            if (r > 12 || g > 12 || b > 12) nonBlack++;
        }
        int n = samplePixels.length;
        int avg = (int) (sum / n);
        int nonBlackPct = (nonBlack * 100) / n;
        int variance = (int) Math.max(0L, (sumSq / n) - ((long) avg * avg));
        // Reject all-black DRM/FLAG_SECURE surfaces and uniform solid-color loading screens (var < 8).
        boolean valid = nonBlackPct >= 6 && variance >= 8 && (avg >= 5 || variance >= 16);
        return new FrameStats(avg, nonBlackPct, variance, valid);
    }

    // Merges local timestamped MRU entries (including HOME_KEY = "") with external
    // UsageStats timestamps strictly by descending last-used time, respecting dismissals.
    static List<String> mergeTimestampedHistory(
            String ownPackage,
            Map<String, Long> localTimestamps,
            Map<String, Long> usageTimestamps,
            Map<String, Long> dismissedTimestamps,
            int limit) {
        if (limit <= 0) return Collections.emptyList();
        HashMap<String, Long> combined = new HashMap<>();
        if (localTimestamps != null) {
            for (Map.Entry<String, Long> e : localTimestamps.entrySet()) {
                String key = e.getKey();
                Long ts = e.getValue();
                if (key == null || ts == null || ts <= 0L) continue;
                if (HOME_KEY.equals(key)) {
                    combined.put(HOME_KEY, ts);
                } else if (isTrackableApp(ownPackage, key, null)) {
                    Long dis = dismissedTimestamps == null ? null : dismissedTimestamps.get(key);
                    if (!isDismissed(dis == null ? 0L : dis, ts)) {
                        combined.put(key, ts);
                    }
                }
            }
        }
        if (usageTimestamps != null) {
            for (Map.Entry<String, Long> e : usageTimestamps.entrySet()) {
                String key = e.getKey();
                Long ts = e.getValue();
                if (key == null || ts == null || ts <= 0L) continue;
                if (!isTrackableApp(ownPackage, key, null)) continue;
                Long dis = dismissedTimestamps == null ? null : dismissedTimestamps.get(key);
                if (isDismissed(dis == null ? 0L : dis, ts)) continue;
                Long prev = combined.get(key);
                if (prev == null || ts > prev) {
                    combined.put(key, ts);
                }
            }
        }
        List<Map.Entry<String, Long>> sorted = new ArrayList<>(combined.entrySet());
        sorted.sort(Comparator
                .<Map.Entry<String, Long>>comparingLong(Map.Entry::getValue)
                .reversed()
                .thenComparing(Map.Entry::getKey));
        List<String> out = new ArrayList<>(Math.min(limit, sorted.size()));
        for (int i = 0; i < sorted.size() && out.size() < limit; i++) {
            out.add(sorted.get(i).getKey());
        }
        return out;
    }
}
