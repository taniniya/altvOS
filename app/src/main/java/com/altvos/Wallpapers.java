package com.altvos;

import android.app.Activity;
import android.content.*;
import android.graphics.*;
import android.net.Uri;
import androidx.exifinterface.media.ExifInterface;
import android.opengl.GLUtils;
import android.widget.Toast;
import java.io.*;
import java.util.ArrayList;
import java.net.HttpURLConnection;
import java.net.URL;
import org.json.JSONArray;
import org.json.JSONObject;
import java.util.concurrent.*;
import static android.opengl.GLES20.*;

final class Wallpapers {
    static final int PICK = 93;
    private static final int MAX_FILES = 12;
    private final LauncherActivity host;
    private final SharedPreferences prefs;
    private final WallpaperFrame frameCache;
    private final ExecutorService worker = new ThreadPoolExecutor(
            0, 2, 30L, TimeUnit.SECONDS, new LinkedBlockingQueue<>());
    private int generation = 1, revision, width, loadingToken;
    private boolean importing, advance, closed;
    private volatile boolean paused = true;
    private long retry, deferUntil;
    private Future<?> activeTask;
    private Wallhaven.Cancel activeCancel;
    private Bitmap ready, softReady;
    final java.util.concurrent.atomic.AtomicBoolean changed = new java.util.concurrent.atomic.AtomicBoolean();

    Wallpapers(LauncherActivity host) {
        this.host = host;
        frameCache = new WallpaperFrame(host.getCacheDir());
        prefs = host.getPreferences(Activity.MODE_PRIVATE);
    }

    boolean enabled() { return prefs.getBoolean("wall", false); }
    // Sources: upstream 0..6 (Wallhaven/Openverse/NASA/Picsum/Flickr/The Met/local)
    // plus fork wallpaper server = WallpaperPolicy.SOURCE_SERVER (7).
    // Legacy fork pref wallSource: 0=Wallhaven, 1=local, 2=server.
    int source() {
        if (prefs.contains("source")) {
            return WallpaperPolicy.resolveSource(prefs.getInt("source", -1), prefs.getBoolean("local", false));
        }
        if (prefs.contains("wallSource")) {
            int legacy = prefs.getInt("wallSource", 0);
            if (legacy == 1) return WallpaperPolicy.SOURCE_LOCAL;
            if (legacy == 2) return WallpaperPolicy.SOURCE_SERVER;
            return WallpaperPolicy.SOURCE_WALLHAVEN;
        }
        if (prefs.getBoolean("local", false)) return WallpaperPolicy.SOURCE_LOCAL;
        if (!serverToken().isEmpty() && serverItems().length > 0) return WallpaperPolicy.SOURCE_SERVER;
        return WallpaperPolicy.SOURCE_WALLHAVEN;
    }
    boolean local() { return source() == WallpaperPolicy.SOURCE_LOCAL; }
    boolean server() { return source() == WallpaperPolicy.SOURCE_SERVER; }
    String sourceName() {
        if (server()) return Language.t("settings.source_server");
        if (local()) return Language.t("settings.photos");
        return WallpaperPolicy.sourceName(source());
    }
    int rotationCount() { return server() ? value("srvCount") : value("count"); }
    int value(String key) { return prefs.getInt(key, 0); }

    private void message(String text) {
        host.runOnUiThread(() -> {
            if (!host.isDestroyed()) Toast.makeText(host, text, Toast.LENGTH_SHORT).show();
        });
    }

    private void pick() {
        host.runOnUiThread(() -> {
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT).setType("image/*")
                    .addCategory(Intent.CATEGORY_OPENABLE).putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
            try { host.startActivityForResult(intent, PICK); }
            catch (ActivityNotFoundException missing) {
                try { host.startActivityForResult(intent.setAction(Intent.ACTION_GET_CONTENT), PICK); }
                catch (ActivityNotFoundException ignored) { message(Language.t("wall.need_manager")); }
            }
        });
    }

    synchronized boolean apply(String key, int direction) {
        int step = direction < 0 ? -1 : 1;
        SharedPreferences.Editor edit = prefs.edit();
        switch (key) {
            case "pick": pick(); return true;
            case "enabled": edit.putBoolean("wall", !enabled()); break;
            case "source": {
                int nextSource = Math.floorMod(source() + step, WallpaperPolicy.SOURCE_COUNT);
                if (nextSource == WallpaperPolicy.SOURCE_LOCAL && value("count") == 0) {
                    nextSource = Math.floorMod(nextSource + step, WallpaperPolicy.SOURCE_COUNT);
                }
                if (nextSource == WallpaperPolicy.SOURCE_SERVER && serverToken().isEmpty()) {
                    promptServerToken(); return true;
                }
                edit.putInt("source", nextSource).remove("wallSource")
                        .putBoolean("local", nextSource == WallpaperPolicy.SOURCE_LOCAL)
                        .putBoolean("wall", true);
                edit.apply();
                invalidate(false);
                if (nextSource == WallpaperPolicy.SOURCE_SERVER) syncServerAlbum();
                changed.set(true);
                return true;
            }
            case "category":
                edit.putInt(key, Math.floorMod(WallpaperPolicy.clampCategory(value(key)) + step, WallpaperPolicy.CATEGORIES.length))
                        .putBoolean("wall", true);
                break;
            case "interval":
                edit.putInt(key, Math.floorMod(value(key) + step, WallpaperPolicy.PERIODS.length))
                        .putLong("since", System.currentTimeMillis()).apply();
                return true;
            case "dim":
                edit.putInt(key, Math.floorMod(value(key) + step, 6)).apply();
                return true;
            case "next": edit.putBoolean("wall", true); break;
            case "serverUrl": promptServerUrl(); return true;
            case "serverRefresh": refreshServer(); return true;
            case "serverToken": promptServerToken(); return true;
            default:
                if (key.startsWith("serverPick:")) {
                    pickServer(Integer.parseInt(key.substring(11)));
                    return true;
                }
                return false;
        }
        edit.apply();
        boolean next = key.equals("next") || key.equals("category") || (key.equals("source") && !local());
        long delayMs = (key.equals("source") || key.equals("category")) ? 650L : 0L;
        invalidate(next, delayMs);
        return true;
    }

    private void invalidate(boolean next) {
        invalidate(next, 0L);
    }

    private void invalidate(boolean next, long delayMs) {
        generation++;
        retry = 0;
        deferUntil = delayMs > 0 ? System.currentTimeMillis() + delayMs : 0;
        advance = next;
        revision = 0;
        loadingToken = 0;
        if (activeCancel != null) {
            Wallhaven.Cancel c = activeCancel;
            activeCancel = null;
            c.cancel();
        }
        if (activeTask != null) {
            activeTask.cancel(true);
            activeTask = null;
        }
        discard();
    }

    private void discard() {
        if (ready != null) ready.recycle();
        if (softReady != null && softReady != ready) softReady.recycle();
        ready = softReady = null;
    }

    private File photo(int bank, int i) {
        return new File(host.getFilesDir(), "wall-" + bank + "-" + i + ".jpg");
    }

    synchronized void result(Intent data) {
        if (importing || closed) return;
        ArrayList<Uri> files = new ArrayList<>();
        ClipData clip = data.getClipData();
        if (clip == null) files.add(data.getData());
        else for (int i = 0; i < Math.min(MAX_FILES, clip.getItemCount()); i++)
            files.add(clip.getItemAt(i).getUri());
        importing = true;
        int target = displayWidth();
        worker.execute(() -> {
            int bank = 1 - value("bank"), count = 0;
            for (Uri uri : files) {
                if (Thread.currentThread().isInterrupted()) return;
                if (uri == null || !"content".equals(uri.getScheme())) continue;
                try {
                    Bitmap image = decode(uri, target);
                    try (FileOutputStream out = new FileOutputStream(photo(bank, count))) {
                        if (image.compress(Bitmap.CompressFormat.JPEG, 90, out)) count++;
                    } finally { image.recycle(); }
                } catch (Exception | OutOfMemoryError ignored) { }
            }
            synchronized (this) {
                importing = false;
                if (closed) return;
                if (count == 0) { message(Language.t("wall.open_failed")); return; }
                prefs.edit().putLong("album", System.currentTimeMillis()).putInt("bank", bank).putInt("count", count).putInt("index", 0)
                        .putInt("source", WallpaperPolicy.SOURCE_LOCAL).remove("wallSource").putBoolean("local", true).putBoolean("wall", true)
                        .putLong("since", System.currentTimeMillis()).apply();
                invalidate(false);
                changed.set(true);
            }
            for (int i = 0; i < MAX_FILES; i++) photo(1 - bank, i).delete();
            message(Language.t("wall.added", count));
        });
    }


    // ---- Wallpaper server (LAN) -------------------------------------------
    static final String DEFAULT_SERVER = "https://img.taniniya.f5.si";

    String serverToken() {
        String token = prefs.getString("wallServerToken", "");
        return token == null ? "" : token.trim();
    }

    private String withToken(String address) {
        String token = serverToken();
        if (token.isEmpty()) return address;
        return address + (address.contains("?") ? "&" : "?") + "token="
                + android.net.Uri.encode(token);
    }

    String serverUrl() {
        String url = prefs.getString("wallServer", DEFAULT_SERVER);
        if (url == null || url.trim().isEmpty()) url = DEFAULT_SERVER;
        url = url.trim();
        while (url.endsWith("/")) url = url.substring(0, url.length() - 1);
        return url;
    }

    // Cached server list: lines of name<TAB>path<TAB>size
    String[][] serverItems() {
        String raw = prefs.getString("wallServerItems", "");
        if (raw == null || raw.isEmpty()) return new String[0][];
        ArrayList<String[]> out = new ArrayList<>();
        for (String line : raw.split("\n")) {
            String[] parts = line.split("\t", -1);
            if (parts.length >= 2) out.add(parts);
        }
        return out.toArray(new String[0][]);
    }

    private void promptServerUrl() {
        Assistant.showEditor(host, Language.t("settings.wall_server_url"),
                Language.t("settings.wall_server_hint"),
                DEFAULT_SERVER, serverUrl(), false,
                Language.t("dialog.save"), null, null,
                value -> {
                    String url = value.trim();
                    if (url.isEmpty()) url = DEFAULT_SERVER;
                    if (!url.startsWith("http://") && !url.startsWith("https://"))
                        url = "http://" + url;
                    prefs.edit().putString("wallServer", url).apply();
                    refreshServer();
                });
    }

    private byte[] httpGet(String address, int limit) throws IOException {
        HttpURLConnection c = (HttpURLConnection) new URL(address).openConnection();
        c.setConnectTimeout(5000);
        c.setReadTimeout(15000);
        try {
            if (c.getResponseCode() != 200) throw new IOException("HTTP " + c.getResponseCode());
            try (InputStream in = c.getInputStream();
                 ByteArrayOutputStream out = new ByteArrayOutputStream()) {
                byte[] buffer = new byte[16384];
                for (int n; (n = in.read(buffer)) != -1;) {
                    limit -= n;
                    if (limit < 0) throw new IOException("too large");
                    out.write(buffer, 0, n);
                }
                return out.toByteArray();
            }
        } finally { c.disconnect(); }
    }

    private void promptServerToken() {
        Assistant.showEditor(host, Language.t("settings.wall_server_token"),
                Language.t("settings.wall_server_token_hint"),
                "", serverToken(), true,
                Language.t("dialog.save"), null, null,
                value -> {
                    prefs.edit().putString("wallServerToken", value.trim()).apply();
                    refreshServer();
                });
    }

    void refreshServer() {
        String base = serverUrl();
        worker.execute(() -> {
            try {
                String json = new String(httpGet(withToken(base + "/api/list"), 512 * 1024), "UTF-8");
                JSONArray items = new JSONArray(json);
                StringBuilder sb = new StringBuilder();
                for (int i = 0; i < items.length(); i++) {
                    JSONObject item = items.getJSONObject(i);
                    String name = item.optString("name").replace("\t", " ").replace("\n", " ");
                    String path = item.optString("url");
                    if (name.isEmpty() || path.isEmpty()) continue;
                    if (sb.length() > 0) sb.append("\n");
                    sb.append(name).append("\t").append(path)
                      .append("\t").append(item.optLong("size"));
                }
                prefs.edit().putString("wallServerItems", sb.toString()).apply();
                message(Language.t("wall.server_count", items.length()));
                if (items.length() > 0) {
                    prefs.edit().putInt("source", WallpaperPolicy.SOURCE_SERVER).remove("wallSource").putBoolean("local", false)
                            .putBoolean("wall", true).apply();
                    synchronized (Wallpapers.this) { invalidate(false); }
                    changed.set(true);
                    syncServerAlbum();
                }
            } catch (Exception error) {
                android.util.Log.w("altvOS", "Wallpaper server list failed", error);
                message(Language.t("wall.server_failed"));
            }
        });
    }

    private void pickServer(int index) {
        String[][] items = serverItems();
        if (index < 0 || index >= items.length) return;
        String base = serverUrl();
        String path = items[index][1];
        String address = path.startsWith("http") ? path : base + path;
        int target = displayWidth();
        worker.execute(() -> {
            File temp = new File(host.getCacheDir(), "wallserver-part");
            try {
                byte[] data = httpGet(withToken(address), 20 * 1024 * 1024);
                try (FileOutputStream out = new FileOutputStream(temp)) { out.write(data); }
                Bitmap image = decode(Uri.fromFile(temp), target);
                synchronized (this) {
                    if (closed) { image.recycle(); return; }
                    int bank = value("bank"), count = value("count");
                    int slot;
                    if (count > 0 && count < MAX_FILES) { slot = count; count++; }
                    else if (count >= MAX_FILES) { slot = value("index"); }
                    else { bank = 1 - bank; slot = 0; count = 1; }
                    try (FileOutputStream out = new FileOutputStream(photo(bank, slot))) {
                        if (!image.compress(Bitmap.CompressFormat.JPEG, 90, out))
                            throw new IOException();
                    } finally { image.recycle(); }
                    prefs.edit().putLong("album", System.currentTimeMillis())
                            .putInt("bank", bank).putInt("count", count).putInt("index", slot)
                            .putBoolean("local", false).putInt("source", WallpaperPolicy.SOURCE_SERVER).remove("wallSource")
                            .putInt("srvIndex", index).putBoolean("wall", true)
                            .putLong("since", System.currentTimeMillis()).apply();
                    invalidate(false);
                    changed.set(true);
                }
                message(Language.t("wall.server_applied"));
            } catch (Exception | OutOfMemoryError error) {
                android.util.Log.w("altvOS", "Wallpaper server pick failed", error);
                message(Language.t("wall.server_failed"));
            } finally { temp.delete(); }
        });
    }

    private File serverPhoto(int i) {
        return new File(host.getFilesDir(), "wall-srv-" + i + ".jpg");
    }

    // Download every server image (max 12) so rotation/screensaver use the
    // server album offline and never touch Wallhaven.
    void syncServerAlbum() {
        String[][] items = serverItems();
        if (items.length == 0) { refreshServer(); return; }
        String base = serverUrl();
        int target = displayWidth();
        worker.execute(() -> {
            int count = 0;
            for (int i = 0; i < Math.min(MAX_FILES, items.length); i++) {
                String path = items[i][1];
                String address = path.startsWith("http") ? path : base + path;
                File temp = new File(host.getCacheDir(), "wallsrv-part");
                try {
                    byte[] data = httpGet(withToken(address), 20 * 1024 * 1024);
                    try (FileOutputStream out = new FileOutputStream(temp)) { out.write(data); }
                    Bitmap image = decode(Uri.fromFile(temp), target);
                    try (FileOutputStream out = new FileOutputStream(serverPhoto(count))) {
                        if (image.compress(Bitmap.CompressFormat.JPEG, 90, out)) count++;
                    } finally { image.recycle(); }
                } catch (Exception | OutOfMemoryError error) {
                    android.util.Log.w("altvOS", "Wallpaper server sync item failed", error);
                } finally { temp.delete(); }
            }
            if (count > 0) {
                synchronized (Wallpapers.this) {
                    prefs.edit().putInt("srvCount", count)
                            .putInt("srvIndex", Math.floorMod(value("srvIndex"), count))
                            .putLong("srvAlbum", System.currentTimeMillis()).apply();
                    if (server()) { invalidate(false); changed.set(true); }
                }
            }
        });
    }

    private int displayWidth() {
        android.util.DisplayMetrics m = host.getResources().getDisplayMetrics();
        return WallpaperPolicy.width(m.widthPixels, m.heightPixels);
    }

    private Bitmap decode(Uri uri, int w) throws IOException {
        BitmapFactory.Options opts = new BitmapFactory.Options();
        opts.inJustDecodeBounds = true;
        try (InputStream in = host.getContentResolver().openInputStream(uri)) {
            BitmapFactory.decodeStream(in, null, opts);
        }
        int orientation = ExifInterface.ORIENTATION_NORMAL;
        if ("content".equals(uri.getScheme())) {
            try (InputStream in = host.getContentResolver().openInputStream(uri)) {
                if (in != null) orientation = new ExifInterface(in).getAttributeInt(ExifInterface.TAG_ORIENTATION, 1);
            } catch (IOException ignored) { }
        }
        opts.inJustDecodeBounds = false;
        opts.inPreferredConfig = Bitmap.Config.RGB_565;
        opts.inSampleSize = WallpaperPolicy.sample(opts.outWidth, opts.outHeight, w);
        Bitmap src;
        try (InputStream in = host.getContentResolver().openInputStream(uri)) {
            src = BitmapFactory.decodeStream(in, null, opts);
        }
        if (src == null) throw new IOException();
        int h = w * 9 / 16;
        if (orientation <= 1 && src.getWidth() == w && src.getHeight() == h && src.getConfig() == Bitmap.Config.RGB_565)
            return src;
        try {
            Bitmap dst = Bitmap.createBitmap(w, h, Bitmap.Config.RGB_565);
            Canvas canvas = new Canvas(dst);
            boolean swap = orientation >= 5 && orientation <= 8;
            float scale = Math.max((float) w / (swap ? src.getHeight() : src.getWidth()),
                    (float) h / (swap ? src.getWidth() : src.getHeight()));
            canvas.translate(w / 2f, h / 2f);
            canvas.scale(scale, scale);
            switch (orientation) {
                case ExifInterface.ORIENTATION_FLIP_HORIZONTAL: canvas.scale(-1, 1); break;
                case ExifInterface.ORIENTATION_ROTATE_180: canvas.rotate(180); break;
                case ExifInterface.ORIENTATION_FLIP_VERTICAL: canvas.scale(1, -1); break;
                case ExifInterface.ORIENTATION_TRANSPOSE: canvas.rotate(90); canvas.scale(1, -1); break;
                case ExifInterface.ORIENTATION_ROTATE_90: canvas.rotate(90); break;
                case ExifInterface.ORIENTATION_TRANSVERSE: canvas.rotate(90); canvas.scale(-1, 1); break;
                case ExifInterface.ORIENTATION_ROTATE_270: canvas.rotate(-90); break;
            }
            canvas.drawBitmap(src, -src.getWidth()/2f, -src.getHeight()/2f, new Paint(Paint.FILTER_BITMAP_FLAG));
            return dst;
        } finally { src.recycle(); }
    }

    private String frameKey(int src, int index, int category, String path) {
        if (src == WallpaperPolicy.SOURCE_SERVER) {
            return "server:" + prefs.getLong("srvAlbum", 0) + ":" + index;
        }
        return (src == WallpaperPolicy.SOURCE_LOCAL
                ? "photo:" + prefs.getLong("album", 0) + ":" + index
                : "web:" + src + ":" + category + ":" + path) + ":b2";
    }

    // Two-pass separable box blur on the 64x36 thumbnail (<0.1ms) produces silky
    // tvOS-style Gaussian bokeh for both the grid background and frosted Dock glass.
    static Bitmap smoothSoft(Bitmap src) {
        int w = src.getWidth(), h = src.getHeight();
        int[] a = new int[w * h];
        int[] b = new int[w * h];
        src.getPixels(a, 0, w, 0, 0, w, h);
        final int r = 2;
        final int span = r * 2 + 1;
        for (int pass = 0; pass < 2; pass++) {
            for (int y = 0; y < h; y++) {
                int row = y * w;
                for (int x = 0; x < w; x++) {
                    int sr = 0, sg = 0, sb = 0;
                    for (int d = -r; d <= r; d++) {
                        int sx = Math.max(0, Math.min(w - 1, x + d));
                        int c = a[row + sx];
                        sr += (c >> 16) & 0xFF;
                        sg += (c >> 8) & 0xFF;
                        sb += c & 0xFF;
                    }
                    b[row + x] = 0xFF000000 | ((sr / span) << 16) | ((sg / span) << 8) | (sb / span);
                }
            }
            for (int y = 0; y < h; y++) {
                for (int x = 0; x < w; x++) {
                    int sr = 0, sg = 0, sb = 0;
                    for (int d = -r; d <= r; d++) {
                        int sy = Math.max(0, Math.min(h - 1, y + d));
                        int c = b[sy * w + x];
                        sr += (c >> 16) & 0xFF;
                        sg += (c >> 8) & 0xFF;
                        sb += c & 0xFF;
                    }
                    a[y * w + x] = 0xFF000000 | ((sr / span) << 16) | ((sg / span) << 8) | (sb / span);
                }
            }
        }
        Bitmap out = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
        out.setPixels(a, 0, w, 0, 0, w, h);
        return out;
    }

    private void load(int token, int w, boolean next, boolean fallback, boolean basic, Wallhaven.Cancel cancel) {
        File cache = new File(host.getCacheDir(), "wallhaven-current");
        File temp = new File(host.getCacheDir(), "wallhaven-part-" + token);
        Bitmap image = null;
        boolean failed = false;
        int src = source();
        int category = WallpaperPolicy.clampCategory(value("category"));
        boolean own = src == WallpaperPolicy.SOURCE_LOCAL || src == WallpaperPolicy.SOURCE_SERVER;
        int index = server() ? value("srvIndex") : value("index");
        String path = null;
        try {
            if (own) {
                int total = Math.max(1, rotationCount());
                index = Math.floorMod(index + (next ? 1 : 0), total);
                File file = server() ? serverPhoto(index) : photo(value("bank"), index);
                if (server() && !file.exists()) syncServerAlbum();
                image = decode(Uri.fromFile(file), w);
            } else if (!next && cache.exists() && src == prefs.getInt("cachedSource", WallpaperPolicy.SOURCE_WALLHAVEN)
                    && (!WallpaperPolicy.supportsCategory(src) || category == value("cachedCategory"))) {
                image = decode(Uri.fromFile(cache), w);
            } else {
                path = Wallhaven.fetch(temp, src, category, w, prefs.getString("lastWall", ""), cancel);
                image = decode(Uri.fromFile(temp), w);
            }
        } catch (Exception | OutOfMemoryError error) {
            if (!cancel.cancelled && !Thread.currentThread().isInterrupted()) {
                android.util.Log.w("altvOS", "Wallpaper load failed", error);
            }
            failed = true;
            if (!own && fallback && !cancel.cancelled && cache.exists()) {
                try { image = decode(Uri.fromFile(cache), w); }
                catch (Exception | OutOfMemoryError ignored) { cache.delete(); }
            }
        }
        // GLES 2 borrows the opaque 565 texture directly. Only the GLES 3
        // glass shader needs a second, reduced image.
        Bitmap blur = basic ? null : image;
        if (blur != null && !cancel.cancelled) {
            try {
                for (int size = 512; size >= 64; size /= 2) {
                    Bitmap smaller = Bitmap.createScaledBitmap(blur, size, size * 9 / 16, true);
                    if (blur != image && blur != smaller) blur.recycle();
                    blur = smaller;
                }
                Bitmap silky = smoothSoft(blur);
                if (blur != image) blur.recycle();
                blur = silky;
            } catch (OutOfMemoryError error) {
                if (blur != null && blur != image) blur.recycle();
                image.recycle();
                image = blur = null;
                failed = true;
            }
        }
        File prepared = null;
        if (!failed && !paused && !cancel.cancelled) {
            String key = frameKey(src, index, category, path != null ? path : prefs.getString("lastWall", ""));
            prepared = frameCache.prepare(image, blur, key);
        }
        synchronized (this) {
            if (loadingToken == token) loadingToken = 0;
            if (activeCancel == cancel) activeCancel = null;
            if (closed || token != generation || paused || cancel.cancelled) {
                if (prepared != null) prepared.delete();
                if (blur != null && blur != image) blur.recycle();
                if (image != null) image.recycle();
            } else {
                if (failed) {
                    retry = System.currentTimeMillis() + 30000;
                    advance = true;
                    if (!own) message(Language.t("wall.load_failed"));
                    else if (server()) message(Language.t("wall.server_failed"));
                } else {
                    SharedPreferences.Editor edit = prefs.edit();
                    if (server()) edit.putInt("srvIndex", index);
                    else if (own) edit.putInt("index", index);
                    else if (path != null && temp.renameTo(cache))
                        edit.putString("lastWall", path).putInt("cachedSource", src).putInt("cachedCategory", category);
                    else if (path != null) edit.putString("lastWall", path).remove("cachedSource").remove("cachedCategory");
                    frameCache.publish(prepared);
                    if (next || path != null) edit.putLong("since", System.currentTimeMillis());
                    edit.apply();
                    advance = false;
                    retry = 0;
                    changed.set(true);
                }
                ready = image;
                softReady = blur;
            }
        }
        temp.delete();
    }

    private boolean due(long now) {
        return ((!local() && !server()) || rotationCount() > 1)
                && WallpaperPolicy.due(value("interval"), now - prefs.getLong("since", 0));
    }

    synchronized boolean needsFrame() {
        long now = System.currentTimeMillis();
        return enabled() && !paused && loadingToken != generation
                && (ready != null || now >= retry && now >= deferUntil && (advance || due(now)));
    }

    // Only the renderer touches GL. The worker publishes at most one decoded frame.
    synchronized int frame(int current, int w, int h, int art, int soft) {
        if (closed || paused || !enabled()) return 0;
        int target = WallpaperPolicy.width(w, h);
        if (width != target) {
            width = target;
            invalidate(advance);
        }
        if (ready != null) {
            int[] binding = new int[1];
            glGetIntegerv(GL_TEXTURE_BINDING_2D, binding, 0);
            try {
                glBindTexture(GL_TEXTURE_2D, art);
                GLUtils.texImage2D(GL_TEXTURE_2D, 0, ready, 0);
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
                if (soft != 0) {
                    glBindTexture(GL_TEXTURE_2D, soft);
                    GLUtils.texImage2D(GL_TEXTURE_2D, 0, softReady, 0);
                    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
                    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
                    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
                    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
                }
                revision = ++generation;
                return revision;
            } finally {
                glBindTexture(GL_TEXTURE_2D, binding[0]);
                discard();
            }
        }
        // The previous frame stays visible while a due rotation loads. Never
        // invalidate an in-flight worker by advancing its generation here.
        if (current < 0 && frameCache.restore(frameKey(source(),
                server() ? value("srvIndex") : value("index"),
                WallpaperPolicy.clampCategory(value("category")), prefs.getString("lastWall", "")), target, art, soft)) {
            if (revision <= 0) revision = generation;
            return revision;
        }
        if (loadingToken == generation) return -1;
        long now = System.currentTimeMillis();
        if (now < deferUntil) return -1;
        if (now < retry && (current > 0 || local() || server()
                || !new File(host.getCacheDir(), "wallhaven-current").exists())) return 0;
        boolean next = now >= retry && (advance || due(now));
        if (current == revision && !next) return current;
        int token = generation;
        loadingToken = token;
        Wallhaven.Cancel cancel = new Wallhaven.Cancel();
        activeCancel = cancel;
        activeTask = worker.submit(() -> load(token, target, next, current < 0, soft == 0, cancel));
        return -1;
    }

    synchronized void pause(boolean value) {
        paused = value;
        if (value) {
            generation++;
            loadingToken = 0;
            if (activeCancel != null) {
                activeCancel.cancel();
                activeCancel = null;
            }
            if (activeTask != null) {
                activeTask.cancel(true);
                activeTask = null;
            }
            discard();
            frameCache.trimBuffer();
        }
    }

    synchronized void close() {
        closed = true;
        invalidate(false);
        worker.shutdownNow();
    }
}
