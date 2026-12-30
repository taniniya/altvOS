package com.altvos;

import android.app.AppOpsManager;
import android.app.usage.UsageEvents;
import android.app.usage.UsageStatsManager;
import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Rect;
import android.os.Build;
import android.os.Process;
import android.os.SystemClock;
import android.util.Log;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicInteger;

// Non-blocking store for App Switcher unified timestamped MRU history and bounded
// RGB565-friendly JPEG previews (including the real Home Screen GPU capture).
// UsageStatsManager queries and disk I/O run strictly off the UI thread so opening
// and scrolling the App Switcher never stalls frames.
final class AppSwitcherStore {
    static final String TAG = "altvOS.Switcher";
    private static final String PREFS = "app_switcher";
    private static final String KEY_HISTORY_TS = "history_ts";
    private static final String KEY_LAUNCHED_LEGACY = "launched_history";
    private static final String KEY_OBSERVED_LEGACY = "observed_history";
    private static final String PREFIX_DISMISSED = "dismissed:";
    private static final int MAX_HISTORY = 24;
    private static final int MAX_CACHED_PREVIEWS = 16;
    private static final int PREVIEW_WIDTH = 1280;
    private static final int PREVIEW_HEIGHT = 720;
    private static final int JPEG_QUALITY = 86;
    private static final int HOME_JPEG_QUALITY = 88;
    private static final long USAGE_LOOKBACK_MS = 24L * 60L * 60L * 1000L;
    private static final long USAGE_REFRESH_MIN_GAP_MS = 4_000L;

    private static final AtomicInteger PREVIEW_REVISION = new AtomicInteger(1);
    private static volatile String lastUpdatedPreviewPackage = "";
    private static volatile Map<String, Long> cachedUsageTs = Collections.emptyMap();
    private static volatile long lastUsageRefreshUptimeMs = 0L;

    private static final Object HISTORY_LOCK = new Object();
    private static boolean historyLoaded = false;
    private static long lastAssignedTs = 0L;
    private static final HashMap<String, Long> historyTs = new HashMap<>();
    private static final HashMap<String, Long> dismissedMem = new HashMap<>();

    private static final ExecutorService IO_EXECUTOR = Executors.newSingleThreadExecutor(r -> {
        Thread t = new Thread(r, "altvos-switcher-io");
        t.setDaemon(true);
        return t;
    });

    private AppSwitcherStore() {}

    static int previewRevision() {
        return PREVIEW_REVISION.get();
    }

    static String lastUpdatedPreviewPackage() {
        return lastUpdatedPreviewPackage;
    }

    static File cacheDir(Context context) {
        File dir = new File(context.getCacheDir(), "switcher");
        if (!dir.exists()) dir.mkdirs();
        return dir;
    }

    static File previewFile(Context context, String packageName) {
        String name = AppSwitcherPolicy.cacheFileName(packageName);
        if (name.isEmpty()) return null;
        return new File(cacheDir(context), name);
    }

    private static long nextTimestampLocked() {
        long now = System.currentTimeMillis();
        if (now <= lastAssignedTs) {
            now = lastAssignedTs + 1L;
        }
        lastAssignedTs = now;
        return now;
    }

    private static void ensureHistoryLoaded(Context context) {
        synchronized (HISTORY_LOCK) {
            if (historyLoaded) return;
            historyLoaded = true;
            SharedPreferences prefs = context.getApplicationContext()
                    .getSharedPreferences(PREFS, Context.MODE_PRIVATE);
            String raw = prefs.getString(KEY_HISTORY_TS, null);
            if (raw != null && !raw.isEmpty()) {
                for (String line : raw.split("\n")) {
                    int tab = line.indexOf('\t');
                    if (tab <= 0) continue;
                    String token = line.substring(0, tab);
                    String key = AppSwitcherPolicy.HOME_TOKEN.equals(token)
                            ? AppSwitcherPolicy.HOME_KEY
                            : token;
                    try {
                        long ts = Long.parseLong(line.substring(tab + 1));
                        if (ts > 0L) {
                            Long prev = historyTs.get(key);
                            if (prev == null || ts > prev) {
                                historyTs.put(key, ts);
                            }
                            if (ts > lastAssignedTs) lastAssignedTs = ts;
                        }
                    } catch (NumberFormatException ignored) { }
                }
            } else {
                // One-time migration from legacy string-list history using small synthetic
                // timestamps so real UsageStats and new events naturally sort ahead.
                long synthetic = 1000L;
                String legacyObs = prefs.getString(KEY_OBSERVED_LEGACY, "");
                String legacyLaunch = prefs.getString(KEY_LAUNCHED_LEGACY, "");
                seedLegacyList(legacyLaunch, synthetic);
                seedLegacyList(legacyObs, synthetic + 100L);
            }
            for (Map.Entry<String, ?> entry : prefs.getAll().entrySet()) {
                String k = entry.getKey();
                if (k != null && k.startsWith(PREFIX_DISMISSED) && entry.getValue() instanceof Long) {
                    dismissedMem.put(k.substring(PREFIX_DISMISSED.length()), (Long) entry.getValue());
                }
            }
        }
    }

    private static void seedLegacyList(String raw, long baseTs) {
        if (raw == null || raw.isEmpty()) return;
        String[] parts = raw.split("\n");
        long ts = baseTs + parts.length;
        for (String item : parts) {
            if (!item.isEmpty()) {
                Long prev = historyTs.get(item);
                if (prev == null || ts > prev) {
                    historyTs.put(item, ts);
                }
                ts--;
            }
        }
    }

    private static String serializeHistoryLocked() {
        List<Map.Entry<String, Long>> entries = new ArrayList<>(historyTs.entrySet());
        entries.sort(Comparator.<Map.Entry<String, Long>>comparingLong(Map.Entry::getValue).reversed());
        StringBuilder sb = new StringBuilder();
        boolean keptHome = false;
        int count = 0;
        for (Map.Entry<String, Long> e : entries) {
            boolean isHome = AppSwitcherPolicy.HOME_KEY.equals(e.getKey());
            if (count >= MAX_HISTORY && !(isHome && !keptHome)) continue;
            if (sb.length() > 0) sb.append('\n');
            sb.append(isHome ? AppSwitcherPolicy.HOME_TOKEN : e.getKey())
                    .append('\t')
                    .append(e.getValue());
            if (isHome) keptHome = true;
            count++;
        }
        return sb.toString();
    }

    private static void trimHistoryLocked() {
        if (historyTs.size() <= MAX_HISTORY + 1) return;
        List<Map.Entry<String, Long>> entries = new ArrayList<>(historyTs.entrySet());
        entries.sort(Comparator.<Map.Entry<String, Long>>comparingLong(Map.Entry::getValue).reversed());
        HashMap<String, Long> trimmed = new HashMap<>();
        int apps = 0;
        for (Map.Entry<String, Long> e : entries) {
            if (AppSwitcherPolicy.HOME_KEY.equals(e.getKey())) {
                trimmed.put(e.getKey(), e.getValue());
            } else if (apps < MAX_HISTORY) {
                trimmed.put(e.getKey(), e.getValue());
                apps++;
            }
        }
        historyTs.clear();
        historyTs.putAll(trimmed);
    }

    static void recordHomeActive(Context context) {
        Context appContext = context.getApplicationContext();
        ensureHistoryLoaded(appContext);
        final String snapshot;
        synchronized (HISTORY_LOCK) {
            long ts = nextTimestampLocked();
            historyTs.put(AppSwitcherPolicy.HOME_KEY, ts);
            trimHistoryLocked();
            snapshot = serializeHistoryLocked();
        }
        IO_EXECUTOR.execute(() -> {
            SharedPreferences prefs = appContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
            prefs.edit().putString(KEY_HISTORY_TS, snapshot).apply();
        });
    }

    static void recordLaunch(Context context, String packageName, boolean fromSwitcher) {
        if (!AppSwitcherPolicy.isTrackableApp(context.getPackageName(), packageName, null)) return;
        Context appContext = context.getApplicationContext();
        ensureHistoryLoaded(appContext);
        final String snapshot;
        synchronized (HISTORY_LOCK) {
            if (!fromSwitcher) {
                // Launched from the Home Screen -> Home was active immediately before this app.
                historyTs.put(AppSwitcherPolicy.HOME_KEY, nextTimestampLocked());
            }
            historyTs.put(packageName, nextTimestampLocked());
            dismissedMem.remove(packageName);
            trimHistoryLocked();
            snapshot = serializeHistoryLocked();
        }
        IO_EXECUTOR.execute(() -> {
            SharedPreferences prefs = appContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
            prefs.edit()
                    .putString(KEY_HISTORY_TS, snapshot)
                    .remove(PREFIX_DISMISSED + packageName)
                    .apply();
        });
    }

    static void recordObserved(Context context, String packageName) {
        if (!AppSwitcherPolicy.isTrackableApp(context.getPackageName(), packageName, null)) return;
        Context appContext = context.getApplicationContext();
        ensureHistoryLoaded(appContext);
        final String snapshot;
        synchronized (HISTORY_LOCK) {
            historyTs.put(packageName, nextTimestampLocked());
            dismissedMem.remove(packageName);
            trimHistoryLocked();
            snapshot = serializeHistoryLocked();
        }
        IO_EXECUTOR.execute(() -> {
            SharedPreferences prefs = appContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
            prefs.edit()
                    .putString(KEY_HISTORY_TS, snapshot)
                    .remove(PREFIX_DISMISSED + packageName)
                    .apply();
        });
    }

    static void dismiss(Context context, String packageName) {
        if (packageName == null || packageName.isEmpty()
                || AppSwitcherPolicy.HOME_TOKEN.equals(packageName)) {
            return;
        }
        Context appContext = context.getApplicationContext();
        ensureHistoryLoaded(appContext);
        final long nowWall;
        final String snapshot;
        synchronized (HISTORY_LOCK) {
            nowWall = nextTimestampLocked();
            dismissedMem.put(packageName, nowWall);
            historyTs.remove(packageName);
            snapshot = serializeHistoryLocked();
        }
        Map<String, Long> currentUsage = cachedUsageTs;
        if (currentUsage.containsKey(packageName)) {
            HashMap<String, Long> filtered = new HashMap<>(currentUsage);
            filtered.remove(packageName);
            cachedUsageTs = Collections.unmodifiableMap(filtered);
        }
        IO_EXECUTOR.execute(() -> {
            SharedPreferences prefs = appContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
            prefs.edit()
                    .putLong(PREFIX_DISMISSED + packageName, nowWall)
                    .putString(KEY_HISTORY_TS, snapshot)
                    .apply();
            File file = previewFile(appContext, packageName);
            if (file != null && file.isFile()) {
                file.delete();
            }
        });
    }

    static void clearCache(Context context) {
        Context appContext = context.getApplicationContext();
        synchronized (HISTORY_LOCK) {
            historyLoaded = true;
            historyTs.clear();
            dismissedMem.clear();
        }
        cachedUsageTs = Collections.emptyMap();
        lastUpdatedPreviewPackage = "";
        PREVIEW_REVISION.incrementAndGet();
        IO_EXECUTOR.execute(() -> {
            File dir = new File(appContext.getCacheDir(), "switcher");
            if (dir.isDirectory()) {
                File[] files = dir.listFiles();
                if (files != null) {
                    for (File f : files) f.delete();
                }
            }
            appContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().clear().apply();
        });
    }

    static boolean hasUsageAccess(Context context) {
        try {
            AppOpsManager ops = (AppOpsManager) context.getSystemService(Context.APP_OPS_SERVICE);
            if (ops == null) return false;
            int mode;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                mode = ops.unsafeCheckOpNoThrow(
                        AppOpsManager.OPSTR_GET_USAGE_STATS,
                        Process.myUid(),
                        context.getPackageName());
            } else {
                mode = ops.checkOpNoThrow(
                        AppOpsManager.OPSTR_GET_USAGE_STATS,
                        Process.myUid(),
                        context.getPackageName());
            }
            return mode == AppOpsManager.MODE_ALLOWED;
        } catch (RuntimeException unavailable) {
            return false;
        }
    }

    // Refreshes UsageStatsManager off the UI thread (throttled to avoid Binder churn).
    static void refreshUsageStatsAsync(Context context, boolean force) {
        long now = SystemClock.uptimeMillis();
        if (!force && lastUsageRefreshUptimeMs > 0
                && (now - lastUsageRefreshUptimeMs) < USAGE_REFRESH_MIN_GAP_MS) {
            return;
        }
        lastUsageRefreshUptimeMs = now;
        Context appContext = context.getApplicationContext();
        IO_EXECUTOR.execute(() -> {
            ensureHistoryLoaded(appContext);
            Map<String, Long> fresh = queryUsageStatsBlocking(appContext);
            cachedUsageTs = Collections.unmodifiableMap(fresh);
        });
    }

    private static Map<String, Long> queryUsageStatsBlocking(Context context) {
        LinkedHashMap<String, Long> latest = new LinkedHashMap<>();
        if (!hasUsageAccess(context)) return latest;
        try {
            UsageStatsManager manager =
                    (UsageStatsManager) context.getSystemService(Context.USAGE_STATS_SERVICE);
            if (manager == null) return latest;
            long end = System.currentTimeMillis();
            long start = end - USAGE_LOOKBACK_MS;
            UsageEvents events = manager.queryEvents(start, end);
            if (events == null) return latest;
            UsageEvents.Event event = new UsageEvents.Event();
            String own = context.getPackageName();
            while (events.hasNextEvent()) {
                events.getNextEvent(event);
                int type = event.getEventType();
                if (type == UsageEvents.Event.ACTIVITY_RESUMED
                        || type == UsageEvents.Event.MOVE_TO_FOREGROUND) {
                    String pkg = event.getPackageName();
                    if (AppSwitcherPolicy.isTrackableApp(own, pkg, null)) {
                        long ts = event.getTimeStamp();
                        Long prev = latest.get(pkg);
                        if (prev == null || ts > prev) {
                            latest.put(pkg, ts);
                        }
                    }
                }
            }
        } catch (RuntimeException unavailable) {
            Log.w(TAG, "queryUsageStatsBlocking failed: " + unavailable);
        }
        return latest;
    }

    // Fast non-blocking read from memory (< 0.1 ms on UI thread); returns entries sorted
    // strictly newest-first with "" representing Home at its true chronological position.
    static List<String> queryRecentEntries(Context context, int limit) {
        Context appContext = context.getApplicationContext();
        ensureHistoryLoaded(appContext);
        HashMap<String, Long> localCopy;
        HashMap<String, Long> dismissedCopy;
        synchronized (HISTORY_LOCK) {
            localCopy = new HashMap<>(historyTs);
            dismissedCopy = new HashMap<>(dismissedMem);
        }
        Map<String, Long> usageCopy = cachedUsageTs;
        refreshUsageStatsAsync(appContext, false);
        return AppSwitcherPolicy.mergeTimestampedHistory(
                appContext.getPackageName(), localCopy, usageCopy, dismissedCopy, limit);
    }

    // Decodes a live screenshot / saved Home capture (1) or brand backdrop (2) into a
    // caller-provided RGB_565 direct ByteBuffer of size targetW * targetH * 2.
    static int copyPreviewRgb565(
            Context context,
            BrandBackdrops brands,
            String packageName,
            int targetW,
            int targetH,
            ByteBuffer out) {
        if (packageName == null || packageName.isEmpty() || out == null
                || targetW <= 0 || targetH <= 0 || out.capacity() < targetW * targetH * 2) {
            return 0;
        }
        boolean isHome = AppSwitcherPolicy.HOME_TOKEN.equals(packageName);
        Bitmap bitmap = null;
        int sourceKind = 0;
        try {
            File file = previewFile(context, packageName);
            if (file != null && file.isFile()) {
                bitmap = decodeFileScaledRgb565(file, targetW, targetH);
                if (bitmap != null) sourceKind = 1;
            }
            if (bitmap == null && !isHome && brands != null) {
                Bitmap brand = brands.decodePreview(packageName, targetW);
                if (brand != null) {
                    if (brand.getWidth() == targetW && brand.getHeight() == targetH
                            && brand.getConfig() == Bitmap.Config.RGB_565) {
                        bitmap = brand;
                    } else {
                        bitmap = scaleCropRgb565(brand, targetW, targetH);
                        brand.recycle();
                    }
                    if (bitmap != null) sourceKind = 2;
                }
            }
            if (bitmap == null) return 0;
            out.clear();
            bitmap.copyPixelsToBuffer(out);
            return sourceKind;
        } catch (RuntimeException | OutOfMemoryError unavailable) {
            return 0;
        } finally {
            if (bitmap != null) bitmap.recycle();
        }
    }

    // Persists a GPU-captured RGB_565 snapshot of the real altvOS Home Screen off the UI thread.
    static void saveHomeSnapshotRgb565(Context context, int width, int height, byte[] rgb565) {
        if (rgb565 == null || width <= 0 || height <= 0 || rgb565.length != width * height * 2) {
            return;
        }
        Context appContext = context.getApplicationContext();
        IO_EXECUTOR.execute(() -> {
            long start = SystemClock.uptimeMillis();
            Bitmap bmp = null;
            try {
                bmp = Bitmap.createBitmap(width, height, Bitmap.Config.RGB_565);
                bmp.copyPixelsFromBuffer(ByteBuffer.wrap(rgb565));
                AppSwitcherPolicy.FrameStats stats = analyzeBitmap(bmp);
                if (!stats.valid) {
                    Log.i(TAG, "capture pkg=__home__ status=DARK_OR_EMPTY luma=" + stats.avgLuma
                            + " nonBlackPct=" + stats.nonBlackPercent + " var=" + stats.variance);
                    return;
                }
                File target = previewFile(appContext, AppSwitcherPolicy.HOME_TOKEN);
                if (target == null) return;
                File tmp = new File(target.getParentFile(), target.getName() + ".part");
                try (FileOutputStream out = new FileOutputStream(tmp)) {
                    if (!bmp.compress(Bitmap.CompressFormat.JPEG, HOME_JPEG_QUALITY, out)) {
                        tmp.delete();
                        return;
                    }
                }
                if (!tmp.renameTo(target)) {
                    tmp.delete();
                    return;
                }
                target.setLastModified(System.currentTimeMillis());
                lastUpdatedPreviewPackage = AppSwitcherPolicy.HOME_TOKEN;
                PREVIEW_REVISION.incrementAndGet();
                Log.i(TAG, "capture pkg=__home__ status=SAVED size=" + width + "x" + height
                        + " bytes=" + target.length()
                        + " processMs=" + (SystemClock.uptimeMillis() - start)
                        + " luma=" + stats.avgLuma);
            } catch (IOException | RuntimeException | OutOfMemoryError error) {
                Log.w(TAG, "capture pkg=__home__ status=ERROR msg=" + error);
            } finally {
                if (bmp != null) bmp.recycle();
            }
        });
    }

    private static Bitmap decodeFileScaledRgb565(File file, int targetW, int targetH) {
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeFile(file.getAbsolutePath(), bounds);
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null;

        int sample = 1;
        while ((bounds.outWidth / (sample * 2)) >= targetW
                && (bounds.outHeight / (sample * 2)) >= targetH) {
            sample *= 2;
        }
        BitmapFactory.Options opts = new BitmapFactory.Options();
        opts.inSampleSize = sample;
        opts.inPreferredConfig = Bitmap.Config.RGB_565;
        Bitmap decoded = BitmapFactory.decodeFile(file.getAbsolutePath(), opts);
        if (decoded == null) return null;
        if (decoded.getWidth() == targetW && decoded.getHeight() == targetH
                && decoded.getConfig() == Bitmap.Config.RGB_565) {
            return decoded;
        }
        try {
            return scaleCropRgb565(decoded, targetW, targetH);
        } finally {
            decoded.recycle();
        }
    }

    private static Bitmap scaleCropRgb565(Bitmap src, int targetW, int targetH) {
        Bitmap dst = Bitmap.createBitmap(targetW, targetH, Bitmap.Config.RGB_565);
        Canvas canvas = new Canvas(dst);
        float scale = Math.max(
                (float) targetW / src.getWidth(),
                (float) targetH / src.getHeight());
        canvas.translate(targetW / 2f, targetH / 2f);
        canvas.scale(scale, scale);
        canvas.drawBitmap(src, -src.getWidth() / 2f, -src.getHeight() / 2f,
                new Paint(Paint.FILTER_BITMAP_FLAG | Paint.DITHER_FLAG));
        return dst;
    }

    static boolean saveScreenshot(
            Context context,
            String packageName,
            Bitmap source,
            String trigger,
            long captureLatencyMs) {
        long startProcess = SystemClock.uptimeMillis();
        Bitmap software = null;
        Bitmap scaled = null;
        try {
            if (source == null || source.isRecycled()) return false;
            Bitmap drawSource = source;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                    && source.getConfig() == Bitmap.Config.HARDWARE) {
                software = source.copy(Bitmap.Config.RGB_565, false);
                if (software == null) {
                    software = source.copy(Bitmap.Config.ARGB_8888, false);
                }
                if (software == null) {
                    Log.w(TAG, "capture pkg=" + packageName + " trigger=" + trigger
                            + " status=COPY_FAILED");
                    return false;
                }
                drawSource = software;
            }

            int srcW = drawSource.getWidth();
            int srcH = drawSource.getHeight();
            if (srcW <= 0 || srcH <= 0) return false;
            int dstW = Math.min(PREVIEW_WIDTH, srcW);
            int dstH = Math.max(1, Math.round(dstW * (srcH / (float) srcW)));
            if (dstH > PREVIEW_HEIGHT) {
                dstH = PREVIEW_HEIGHT;
                dstW = Math.max(1, Math.round(dstH * (srcW / (float) srcH)));
            }

            scaled = Bitmap.createBitmap(dstW, dstH, Bitmap.Config.RGB_565);
            Canvas canvas = new Canvas(scaled);
            Paint paint = new Paint(Paint.FILTER_BITMAP_FLAG);
            canvas.drawBitmap(
                    drawSource,
                    new Rect(0, 0, srcW, srcH),
                    new Rect(0, 0, dstW, dstH),
                    paint);

            AppSwitcherPolicy.FrameStats stats = analyzeBitmap(scaled);
            long processMs = SystemClock.uptimeMillis() - startProcess;
            if (!stats.valid) {
                Log.i(TAG, "capture pkg=" + packageName + " trigger=" + trigger
                        + " status=DARK_OR_SECURE captureMs=" + captureLatencyMs
                        + " processMs=" + processMs
                        + " luma=" + stats.avgLuma
                        + " nonBlackPct=" + stats.nonBlackPercent
                        + " var=" + stats.variance);
                return false;
            }

            File target = previewFile(context, packageName);
            if (target == null) return false;
            File tmp = new File(target.getParentFile(), target.getName() + ".part");
            try (FileOutputStream out = new FileOutputStream(tmp)) {
                if (!scaled.compress(Bitmap.CompressFormat.JPEG, JPEG_QUALITY, out)) {
                    tmp.delete();
                    return false;
                }
            }
            if (!tmp.renameTo(target)) {
                tmp.delete();
                return false;
            }
            target.setLastModified(System.currentTimeMillis());
            trimCache(target.getParentFile());
            lastUpdatedPreviewPackage = packageName;
            PREVIEW_REVISION.incrementAndGet();

            long totalProcessMs = SystemClock.uptimeMillis() - startProcess;
            Log.i(TAG, "capture pkg=" + packageName + " trigger=" + trigger
                    + " status=SAVED size=" + dstW + "x" + dstH
                    + " bytes=" + target.length()
                    + " captureMs=" + captureLatencyMs
                    + " processMs=" + totalProcessMs
                    + " luma=" + stats.avgLuma
                    + " nonBlackPct=" + stats.nonBlackPercent
                    + " var=" + stats.variance);
            return true;
        } catch (IOException | RuntimeException | OutOfMemoryError error) {
            Log.w(TAG, "capture pkg=" + packageName + " trigger=" + trigger
                    + " status=ERROR msg=" + error);
            return false;
        } finally {
            if (scaled != null) scaled.recycle();
            if (software != null) software.recycle();
        }
    }

    private static AppSwitcherPolicy.FrameStats analyzeBitmap(Bitmap bmp) {
        int w = bmp.getWidth();
        int h = bmp.getHeight();
        int cols = 16;
        int rows = 9;
        int[] samples = new int[cols * rows];
        int idx = 0;
        for (int r = 0; r < rows; r++) {
            int y = (int) ((r + 0.5f) * h / rows);
            if (y >= h) y = h - 1;
            for (int c = 0; c < cols; c++) {
                int x = (int) ((c + 0.5f) * w / cols);
                if (x >= w) x = w - 1;
                samples[idx++] = bmp.getPixel(x, y);
            }
        }
        return AppSwitcherPolicy.classifyFrame(samples);
    }

    private static void trimCache(File dir) {
        if (dir == null) return;
        File[] files = dir.listFiles((d, name) ->
                name.endsWith(".jpg") && !AppSwitcherPolicy.HOME_FILE_NAME.equals(name));
        if (files == null || files.length <= MAX_CACHED_PREVIEWS) return;
        Arrays.sort(files, Comparator.comparingLong(File::lastModified));
        int toRemove = files.length - MAX_CACHED_PREVIEWS;
        for (int i = 0; i < toRemove; i++) {
            files[i].delete();
        }
    }
}
