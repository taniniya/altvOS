package com.altvos;

import android.app.Activity;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.opengl.GLUtils;
import org.json.JSONArray;
import org.json.JSONObject;
import java.io.*;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicBoolean;
import static android.opengl.GLES20.*;

// Hybrid Top Shelf brand backdrops: bundled WebP assets for top apps plus
// on-demand GitHub catalog downloads for additional installed apps.
final class BrandBackdrops {
    private static final String[] BASES = {
        "https://raw.githubusercontent.com/glukhsergey/altvOS/main/",
        "https://cdn.jsdelivr.net/gh/glukhsergey/altvOS@main/"
    };
    private static final String MANIFEST_PATH = "brands/manifest.json";
    // Bump alongside "revision" in brands/manifest.json whenever bundled APK assets
    // are refreshed, so older manifests or stale CDN caches never overwrite newer assets.
    static final int BUNDLED_REVISION = 2;
    private static final long SYNC_INTERVAL_MS = 6L * 60L * 60L * 1000L;
    private static final long MIN_SYNC_GAP_MS = 30_000L;
    private static final int MAX_MANIFEST_BYTES = 256 * 1024;
    private static final int MAX_IMAGE_BYTES = 1024 * 1024;

    private static final Map<String, String> BUNDLED = new HashMap<>();
    static {
        mapBundled("youtube",
                "com.google.android.youtube.tv",
                "com.google.android.youtube.tvkids",
                "org.smarttube.stable",
                "org.smarttube.beta",
                "com.teamsmart.videomanager.tv",
                "com.liskovsoft.smarttubetv.beta");
        mapBundled("netflix", "com.netflix.ninja");
        mapBundled("disney", "com.disney.disneyplus");
        mapBundled("prime", "com.amazon.amazonvideo.livingroom");
        mapBundled("kinopoisk", "ru.kinopoisk.tv", "ru.kinopoisk");
        mapBundled("ivi", "ru.ivi.client");
        mapBundled("lampa", "top.rootu.lampa", "com.lampa.app", "by.st.lampa");
        mapBundled("rutube", "ru.rutube.app.tv", "ru.rutube.app");
        mapBundled("vkvideo", "com.vk.tv", "com.vk.vkvideo");
        mapBundled("plex", "com.plexapp.android");
        mapBundled("spotify", "com.spotify.tv.android");
    }

    private static void mapBundled(String id, String... packages) {
        for (String pkg : packages) BUNDLED.put(pkg, id);
    }

    private static final class Source {
        final String key;
        final String assetPath;
        final File diskFile;

        Source(String key, String assetPath, File diskFile) {
            this.key = key;
            this.assetPath = assetPath;
            this.diskFile = diskFile;
        }
    }

    private static final class ManifestItem {
        final String id;
        final String file;
        final String sha256;
        final List<String> packages;

        ManifestItem(String id, String file, String sha256, List<String> packages) {
            this.id = id;
            this.file = file;
            this.sha256 = sha256;
            this.packages = packages;
        }
    }

    private static final class Manifest {
        final int revision;
        final List<ManifestItem> items;

        Manifest(int revision, List<ManifestItem> items) {
            this.revision = revision;
            this.items = items;
        }
    }

    private final LauncherActivity host;
    private final SharedPreferences prefs;
    private final File dir;
    private final WallpaperFrame frameCache;
    private final ExecutorService decodeWorker = new ThreadPoolExecutor(
            0, 1, 20L, TimeUnit.SECONDS, new LinkedBlockingQueue<>());
    private final ExecutorService syncWorker = new ThreadPoolExecutor(
            0, 1, 20L, TimeUnit.SECONDS, new LinkedBlockingQueue<>());
    private final ConcurrentHashMap<String, String> remotePackages = new ConcurrentHashMap<>();
    private final ConcurrentHashMap<String, String> bundledSha = new ConcurrentHashMap<>();
    private final Set<String> seenPackages = new HashSet<>();

    private int generation = 1, revision, width;
    private volatile int cachedManifestRevision = 0;
    private boolean closed;
    private volatile boolean paused = true;
    private String activeKey = "", readyKey = "", loadingKey = "", cachedFrameKey = "";
    private Bitmap ready, softReady;
    private Future<?> activeDecode;
    private Future<?> returnCacheTask;
    private long lastSyncAttempt;

    final AtomicBoolean changed = new AtomicBoolean();

    BrandBackdrops(LauncherActivity host) {
        this.host = host;
        this.prefs = host.getPreferences(Activity.MODE_PRIVATE);
        this.dir = new File(host.getFilesDir(), "brands");
        new File(host.getCacheDir(), "brand-frame-565").delete();
        this.frameCache = new WallpaperFrame(host.getCacheDir(), "brand-frame-8888", true);
        loadCachedManifest();
    }

    private static boolean validId(String id) {
        if (id == null || id.isEmpty() || id.length() > 48) return false;
        for (int i = 0; i < id.length(); i++) {
            char c = id.charAt(i);
            if (!((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_' || c == '-')) {
                return false;
            }
        }
        return true;
    }

    private static boolean validRemotePath(String path) {
        if (path == null || path.isEmpty() || path.length() > 160 || path.contains("..")) return false;
        boolean prefix = path.startsWith("brands/") || path.startsWith("app/src/main/assets/brands/");
        boolean ext = path.endsWith(".webp") || path.endsWith(".jpg") || path.endsWith(".png");
        if (!prefix || !ext) return false;
        for (int i = 0; i < path.length(); i++) {
            char c = path.charAt(i);
            if (c <= 0x20 || c == '?' || c == '#' || c == '\\') return false;
        }
        return true;
    }

    private static String hexSha256(byte[] data) {
        try {
            MessageDigest md = MessageDigest.getInstance("SHA-256");
            byte[] hash = md.digest(data);
            StringBuilder sb = new StringBuilder(hash.length * 2);
            for (byte b : hash) sb.append(String.format(Locale.ROOT, "%02x", b & 0xFF));
            return sb.toString();
        } catch (Exception unavailable) {
            return "";
        }
    }

    private String assetSha256(String id) {
        String cached = bundledSha.get(id);
        if (cached != null) return cached;
        try (InputStream in = host.getAssets().open("brands/" + id + ".webp")) {
            byte[] data = readBounded(in, MAX_IMAGE_BYTES);
            String sha = data == null ? "" : hexSha256(data);
            bundledSha.put(id, sha);
            return sha;
        } catch (IOException unavailable) {
            bundledSha.put(id, "");
            return "";
        }
    }

    private File diskImage(String id) {
        return new File(dir, id + ".webp");
    }

    private File diskHash(String id) {
        return new File(dir, id + ".sha256");
    }

    private String readSmallText(File file) {
        if (!file.isFile()) return "";
        try (InputStream in = new FileInputStream(file)) {
            byte[] data = readBounded(in, 256);
            return data == null ? "" : new String(data, StandardCharsets.UTF_8).trim();
        } catch (IOException ignored) {
            return "";
        }
    }

    private static byte[] readBounded(InputStream in, int limit) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        byte[] buf = new byte[8192];
        int total = 0, n;
        while ((n = in.read(buf)) >= 0) {
            total += n;
            if (total > limit) return null;
            out.write(buf, 0, n);
        }
        return out.toByteArray();
    }

    private static byte[] fetchBytes(String relativePath, int limit) {
        for (String base : BASES) {
            HttpURLConnection conn = null;
            try {
                URL url = new URL(base + relativePath);
                conn = (HttpURLConnection) url.openConnection();
                conn.setConnectTimeout(6000);
                conn.setReadTimeout(10000);
                conn.setInstanceFollowRedirects(true);
                conn.setRequestProperty("User-Agent", "altvOS");
                if (conn.getResponseCode() != HttpURLConnection.HTTP_OK) continue;
                try (InputStream in = conn.getInputStream()) {
                    byte[] data = readBounded(in, limit);
                    if (data != null && data.length > 0) return data;
                }
            } catch (IOException ignored) {
            } finally {
                if (conn != null) conn.disconnect();
            }
        }
        return null;
    }

    private static boolean writeAtomic(File target, byte[] data) {
        File parent = target.getParentFile();
        if (parent != null && !parent.exists() && !parent.mkdirs()) return false;
        File part = new File(parent, target.getName() + ".part");
        try (FileOutputStream out = new FileOutputStream(part)) {
            out.write(data);
            out.getFD().sync();
        } catch (IOException ignored) {
            part.delete();
            return false;
        }
        if (part.renameTo(target)) return true;
        part.delete();
        return false;
    }

    static boolean canOverrideBundled(int manifestRevision, String bundledHash, String itemSha256) {
        if (bundledHash == null || bundledHash.isEmpty()) return true;
        if (manifestRevision < BUNDLED_REVISION) return false;
        return itemSha256 == null || itemSha256.isEmpty() || !bundledHash.equals(itemSha256);
    }

    static boolean shouldAcceptManifest(int manifestRevision, int cachedRevision) {
        return manifestRevision >= cachedRevision;
    }

    static String bundledSourceKey(String id, String sha256) {
        if (sha256 != null && sha256.length() >= 12) {
            return "asset:" + id + ":" + sha256.substring(0, 12);
        }
        return "asset:" + id;
    }

    private Manifest parseManifest(byte[] jsonBytes) {
        ArrayList<ManifestItem> out = new ArrayList<>();
        int manifestRevision = 1;
        try {
            JSONObject root = new JSONObject(new String(jsonBytes, StandardCharsets.UTF_8));
            manifestRevision = Math.max(1, root.optInt("revision", 1));
            JSONArray items = root.optJSONArray("items");
            if (items == null) return new Manifest(manifestRevision, out);
            for (int i = 0; i < items.length(); i++) {
                JSONObject obj = items.optJSONObject(i);
                if (obj == null) continue;
                String id = obj.optString("id", "").trim();
                String file = obj.optString("file", "").trim();
                String sha = obj.optString("sha256", "").trim().toLowerCase(Locale.ROOT);
                JSONArray pkgs = obj.optJSONArray("packages");
                if (!validId(id) || !validRemotePath(file) || pkgs == null || pkgs.length() == 0) continue;
                ArrayList<String> list = new ArrayList<>(pkgs.length());
                for (int j = 0; j < pkgs.length(); j++) {
                    String p = pkgs.optString(j, "").trim();
                    if (!p.isEmpty()) list.add(p);
                }
                if (!list.isEmpty()) out.add(new ManifestItem(id, file, sha, list));
            }
        } catch (Exception ignored) {
        }
        return new Manifest(manifestRevision, out);
    }

    private boolean clearDiskOverride(ManifestItem item) {
        boolean removed = false;
        File img = diskImage(item.id);
        File hash = diskHash(item.id);
        if (img.isFile() && img.delete()) removed = true;
        if (hash.isFile()) hash.delete();
        for (String pkg : item.packages) {
            if (item.id.equals(remotePackages.get(pkg))) {
                remotePackages.remove(pkg, item.id);
                removed = true;
            }
        }
        return removed;
    }

    private void loadCachedManifest() {
        File cached = new File(dir, "manifest.json");
        if (!cached.isFile()) return;
        try (InputStream in = new FileInputStream(cached)) {
            byte[] data = readBounded(in, MAX_MANIFEST_BYTES);
            if (data == null) return;
            Manifest manifest = parseManifest(data);
            cachedManifestRevision = manifest.revision;
            for (ManifestItem item : manifest.items) {
                if (!diskImage(item.id).isFile()) continue;
                String bundledHash = assetSha256(item.id);
                if (!bundledHash.isEmpty()) {
                    String diskSha = readSmallText(diskHash(item.id));
                    boolean hashMatches = item.sha256.isEmpty() || item.sha256.equals(diskSha);
                    if (!canOverrideBundled(manifest.revision, bundledHash, item.sha256) || !hashMatches) {
                        clearDiskOverride(item);
                        continue;
                    }
                }
                for (String pkg : item.packages) remotePackages.put(pkg, item.id);
            }
        } catch (IOException ignored) {
        }
    }

    void syncInstalled(LauncherActivity.AppEntry[] apps) {
        if (apps == null || apps.length == 0) return;
        final HashSet<String> installed = new HashSet<>();
        boolean hasNewPackage = false;
        synchronized (seenPackages) {
            for (LauncherActivity.AppEntry app : apps) {
                if (app == null || app.info == null || app.packageName == null) continue;
                installed.add(app.packageName);
                if (seenPackages.add(app.packageName)) hasNewPackage = true;
            }
            long now = System.currentTimeMillis();
            long lastDone = prefs.getLong("brandsSyncMs", 0L);
            if (!hasNewPackage && now - lastDone < SYNC_INTERVAL_MS) return;
            if (now - lastSyncAttempt < MIN_SYNC_GAP_MS) return;
            lastSyncAttempt = now;
        }
        if (closed) return;
        syncWorker.execute(() -> runSync(installed));
    }

    private void runSync(Set<String> installed) {
        if (closed) return;
        try {
            // Let the first frame and local assets settle before touching the network.
            Thread.sleep(2500L);
        } catch (InterruptedException stopped) {
            Thread.currentThread().interrupt();
            return;
        }
        if (closed || !prefs.getBoolean("brands", true)) return;
        byte[] manifestBytes = fetchBytes(MANIFEST_PATH, MAX_MANIFEST_BYTES);
        if (manifestBytes == null || closed) return;
        Manifest manifest = parseManifest(manifestBytes);
        if (manifest.items.isEmpty()) return;
        if (!shouldAcceptManifest(manifest.revision, cachedManifestRevision)) return;
        if (writeAtomic(new File(dir, "manifest.json"), manifestBytes)) {
            cachedManifestRevision = manifest.revision;
        }

        boolean updated = false;
        for (ManifestItem item : manifest.items) {
            if (closed || Thread.currentThread().isInterrupted()) return;
            String bundledHash = assetSha256(item.id);
            if (!bundledHash.isEmpty() && !canOverrideBundled(manifest.revision, bundledHash, item.sha256)) {
                // Bundled APK asset is authoritative (matches manifest or newer than manifest):
                // clean up any previously downloaded override so it never shadows the APK asset.
                if (clearDiskOverride(item)) updated = true;
                continue;
            }
            boolean needed = false;
            for (String pkg : item.packages) {
                if (installed.contains(pkg)) { needed = true; break; }
            }
            if (!needed) continue;

            File target = diskImage(item.id);
            File hashFile = diskHash(item.id);
            if (target.isFile() && !item.sha256.isEmpty() && item.sha256.equals(readSmallText(hashFile))) {
                for (String pkg : item.packages) remotePackages.put(pkg, item.id);
                continue;
            }
            byte[] img = fetchBytes(item.file, MAX_IMAGE_BYTES);
            if (img == null || closed) continue;
            String gotHash = hexSha256(img);
            if (!item.sha256.isEmpty() && !item.sha256.equals(gotHash)) continue;
            if (writeAtomic(target, img)) {
                writeAtomic(hashFile, gotHash.getBytes(StandardCharsets.UTF_8));
                for (String pkg : item.packages) remotePackages.put(pkg, item.id);
                updated = true;
            }
        }
        prefs.edit().putLong("brandsSyncMs", System.currentTimeMillis()).apply();
        if (updated) changed.set(true);
    }

    private Source resolveSource(String pkg) {
        if (pkg == null || pkg.isEmpty()) return null;
        String remoteId = remotePackages.get(pkg);
        if (remoteId != null) {
            File file = diskImage(remoteId);
            if (file.isFile()) {
                return new Source("disk:" + remoteId + ":" + file.lastModified(), null, file);
            }
        }
        String bundledId = BUNDLED.get(pkg);
        if (bundledId != null) {
            return new Source(
                    bundledSourceKey(bundledId, assetSha256(bundledId)),
                    "brands/" + bundledId + ".webp",
                    null);
        }
        return null;
    }

    boolean hasBackdrop(String pkg) {
        if (pkg == null || pkg.isEmpty()) return false;
        String remoteId = remotePackages.get(pkg);
        if (remoteId != null && diskImage(remoteId).isFile()) return true;
        return BUNDLED.containsKey(pkg);
    }

    String[] availablePackages() {
        HashSet<String> pkgs = new HashSet<>(BUNDLED.keySet());
        for (Map.Entry<String, String> e : remotePackages.entrySet()) {
            if (diskImage(e.getValue()).isFile()) pkgs.add(e.getKey());
        }
        return pkgs.toArray(new String[0]);
    }

    Bitmap decodePreview(String pkg, int targetW) {
        Source src = resolveSource(pkg);
        if (src == null || targetW <= 0) return null;
        try {
            return decode(src, targetW);
        } catch (IOException | RuntimeException | OutOfMemoryError unavailable) {
            return null;
        }
    }

    private void discard() {
        if (ready != null) ready.recycle();
        if (softReady != null && softReady != ready) softReady.recycle();
        ready = softReady = null;
        readyKey = "";
    }

    private Bitmap decode(Source src, int targetW) throws IOException {
        // Brand backdrops use smooth dark studio gradients; decode full 24-bit ARGB_8888
        // so gradients stay completely free of 5-bit RGB_565 color-banding rings.
        BitmapFactory.Options opts = new BitmapFactory.Options();
        opts.inPreferredConfig = Bitmap.Config.ARGB_8888;
        Bitmap decoded;
        if (src.diskFile != null) {
            try (InputStream in = new FileInputStream(src.diskFile)) {
                decoded = BitmapFactory.decodeStream(in, null, opts);
            }
        } else {
            try (InputStream in = host.getAssets().open(src.assetPath)) {
                decoded = BitmapFactory.decodeStream(in, null, opts);
            }
        }
        if (decoded == null) throw new IOException("Brand decode failed");
        int targetH = targetW * 9 / 16;
        if (decoded.getWidth() == targetW && decoded.getHeight() == targetH
                && decoded.getConfig() == Bitmap.Config.ARGB_8888) {
            return decoded;
        }
        try {
            Bitmap dst = Bitmap.createBitmap(targetW, targetH, Bitmap.Config.ARGB_8888);
            Canvas canvas = new Canvas(dst);
            float scale = Math.max((float) targetW / decoded.getWidth(), (float) targetH / decoded.getHeight());
            canvas.translate(targetW / 2f, targetH / 2f);
            canvas.scale(scale, scale);
            canvas.drawBitmap(decoded, -decoded.getWidth() / 2f, -decoded.getHeight() / 2f,
                    new Paint(Paint.FILTER_BITMAP_FLAG));
            return dst;
        } finally {
            decoded.recycle();
        }
    }

    private void loadAsync(int token, Source src, int targetW, boolean needSoft) {
        Bitmap image = null, blur = null;
        try {
            image = decode(src, targetW);
            if (needSoft && !Thread.currentThread().isInterrupted()) {
                Bitmap mid = Bitmap.createScaledBitmap(image, 128, 72, true);
                Bitmap small = Bitmap.createScaledBitmap(mid, 64, 36, true);
                if (mid != image && mid != small) mid.recycle();
                blur = Wallpapers.smoothSoft(small);
                if (small != image) small.recycle();
            }
        } catch (Exception | OutOfMemoryError ignored) {
            if (blur != null && blur != image) blur.recycle();
            if (image != null) image.recycle();
            image = blur = null;
        }
        synchronized (this) {
            if (closed || paused || token != generation || !src.key.equals(loadingKey)) {
                if (blur != null && blur != image) blur.recycle();
                if (image != null) image.recycle();
                return;
            }
            loadingKey = "";
            if (image != null) {
                discard();
                ready = image;
                softReady = blur;
                readyKey = src.key;
                changed.set(true);
            }
        }
    }

    // Ensure the launched app's brand backdrop is saved in brand-frame-565 even if
    // the user pressed OK before shelf-settle or decode finished, so Frame 1 on
    // return restores synchronously without waiting for async decode.
    synchronized void cacheForReturn(String pkg) {
        if (closed) return;
        Source src = resolveSource(pkg);
        if (src == null) return;
        android.util.DisplayMetrics m = host.getResources().getDisplayMetrics();
        int target = width > 0 ? width : WallpaperPolicy.width(m.widthPixels, m.heightPixels);
        String frameKey = src.key + ":" + target;
        if (frameKey.equals(cachedFrameKey)) return;
        if (returnCacheTask != null) returnCacheTask.cancel(true);
        returnCacheTask = decodeWorker.submit(() -> {
            synchronized (this) {
                if (closed || frameKey.equals(cachedFrameKey)) return;
            }
            Bitmap image = null, blur = null;
            File prepared = null;
            try {
                image = decode(src, target);
                Bitmap mid = Bitmap.createScaledBitmap(image, 128, 72, true);
                Bitmap small = Bitmap.createScaledBitmap(mid, 64, 36, true);
                if (mid != image && mid != small) mid.recycle();
                blur = Wallpapers.smoothSoft(small);
                if (small != image) small.recycle();
                if (!closed && !Thread.currentThread().isInterrupted()) {
                    prepared = frameCache.prepare(image, blur, frameKey);
                }
            } catch (Exception | OutOfMemoryError ignored) {
                if (prepared != null) prepared.delete();
                prepared = null;
            } finally {
                if (blur != null && blur != image) blur.recycle();
                if (image != null) image.recycle();
            }
            synchronized (this) {
                if (prepared != null && !closed) {
                    frameCache.publish(prepared);
                    cachedFrameKey = frameKey;
                } else if (prepared != null) {
                    prepared.delete();
                }
            }
        });
    }

    synchronized int frame(String pkg, int current, int w, int h, int art, int soft) {
        if (closed || paused) return 0;
        Source src = resolveSource(pkg);
        if (src == null) return 0;
        int target = WallpaperPolicy.width(w, h);
        if (width != target) {
            width = target;
            generation++;
            revision = 0;
            activeKey = "";
            loadingKey = "";
            cachedFrameKey = "";
            discard();
        }
        if (ready != null && src.key.equals(readyKey)) {
            int[] binding = new int[1];
            glGetIntegerv(GL_TEXTURE_BINDING_2D, binding, 0);
            try {
                glBindTexture(GL_TEXTURE_2D, art);
                GLUtils.texImage2D(GL_TEXTURE_2D, 0, ready, 0);
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
                if (soft != 0 && softReady != null) {
                    glBindTexture(GL_TEXTURE_2D, soft);
                    GLUtils.texImage2D(GL_TEXTURE_2D, 0, softReady, 0);
                    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
                    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
                    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
                    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
                }
                activeKey = src.key;
                revision = ++generation;
                return revision;
            } finally {
                glBindTexture(GL_TEXTURE_2D, binding[0]);
                discard();
            }
        }
        String frameKey = src.key + ":" + target;
        if (current < 0 && frameCache.restore(frameKey, target, art, soft)) {
            activeKey = src.key;
            cachedFrameKey = frameKey;
            if (revision <= 0) revision = ++generation;
            return revision;
        }
        if (current > 0 && current == revision && src.key.equals(activeKey)) {
            return current;
        }
        if (src.key.equals(loadingKey)) return -1;
        if (activeDecode != null) activeDecode.cancel(true);
        int token = ++generation;
        loadingKey = src.key;
        final boolean needSoft = soft != 0;
        activeDecode = decodeWorker.submit(() -> loadAsync(token, src, target, needSoft));
        return -1;
    }

    synchronized void pause(boolean value) {
        paused = value;
        if (value) {
            generation++;
            loadingKey = "";
            // Do not cancel returnCacheTask or an active decode that is finishing
            // brand-frame-8888 for the just-launched app; both recycle bitmaps when done.
            discard();
            frameCache.trimBuffer();
        }
    }

    synchronized void close() {
        closed = true;
        generation++;
        loadingKey = "";
        if (activeDecode != null) {
            activeDecode.cancel(true);
            activeDecode = null;
        }
        if (returnCacheTask != null) {
            returnCacheTask.cancel(true);
            returnCacheTask = null;
        }
        discard();
        decodeWorker.shutdownNow();
        syncWorker.shutdownNow();
    }
}
