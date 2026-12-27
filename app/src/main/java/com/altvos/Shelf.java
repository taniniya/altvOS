package com.altvos;

import android.content.ComponentName;
import android.util.AtomicFile;
import java.io.File;
import java.io.FileOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.util.Arrays;
import android.content.ContentResolver;
import android.content.Intent;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.media.tv.TvContract;
import android.net.Uri;
import android.os.CancellationSignal;
import android.util.LruCache;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.Future;


// Only use rows visible to the launcher. Some TV providers restrict both tables.
final class Shelf {
    static class Artwork {
        Bitmap pixels;

        // The native loader lends this buffer only for the duration of this call.
        // Never retain it. Posters are opaque RGB_565 (2 bytes per pixel, LE).
        boolean copyPoster(java.nio.ByteBuffer out) {
            Bitmap src = pixels;
            pixels = null;
            if (src == null) return false;
            try {
                if (src.getWidth()!=640 || src.getHeight()!=360) return false;
                if (src.getConfig()==Bitmap.Config.RGB_565 && src.getRowBytes()==640*2) {
                    src.copyPixelsToBuffer(out);
                } else {
                    int[] line = new int[640];
                    for (int y=0; y<360; y++) {
                        src.getPixels(line,0,640,0,y,640,1);
                        for (int color : line) {
                            int r = (color >> 16) & 255;
                            int g = (color >> 8) & 255;
                            int b = color & 255;
                            int px = ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3);
                            out.put((byte) (px & 0xFF));
                            out.put((byte) ((px >> 8) & 0xFF));
                        }
                    }
                }
                return true;
            } finally { src.recycle(); }
        }
    }

    static final class Card extends Artwork {
        final String title;
        final String link, video;
        boolean refreshing;
        String section = "";
        Card(DataInputStream in) throws IOException {
            title = in.readUTF();
            link = in.readUTF();
            video = in.readUTF();
            poster = in.readUTF();
            season = in.readUTF();
            episode = in.readUTF();
            detail = describe(season, episode);
            continuation = in.readBoolean();
            progress = in.readFloat();
            refreshing = true;
        }

        void write(DataOutputStream out) throws IOException {
            out.writeUTF(title);
            out.writeUTF(link);
            out.writeUTF(video);
            out.writeUTF(poster == null ? "" : poster);
            out.writeUTF(season);
            out.writeUTF(episode);
            out.writeBoolean(continuation);
            out.writeFloat(progress);
        }
        final String poster;
        final boolean continuation;
        final String season, episode, detail;
        final float progress;
        private static String describe(String season, String episode) {
            if (season.isEmpty()) return episode.isEmpty() ? "" : Language.t("shelf.episode", episode);
            return episode.isEmpty() ? Language.t("shelf.season", season)
                    : Language.t("shelf.season_episode", season, episode);
        }

        Card(Cursor row, String link, boolean continuation) {
            this.continuation = continuation;
            this.title = row.getString(1);
            this.link = link;
            String clip = row.isNull(9) ? "" : row.getString(9);
            this.video = clip.startsWith("https://") ? clip : "";
            String art = row.getString(3);
            this.poster = art == null || art.isEmpty() ? (row.isNull(4) ? "" : row.getString(4)) : art;
            season = row.isNull(5) ? "" : row.getString(5);
            episode = row.isNull(6) ? "" : row.getString(6);
            detail = describe(season, episode);
            long total = row.getLong(7);
            this.progress = continuation && total > 0 && !row.isNull(8)
                    ? Math.min(1f, Math.max(0f, (float) row.getLong(8) / total)) : -1f;
        }
    }

    private final ScheduledThreadPoolExecutor worker = timedScheduler();
    private final ExecutorService images = new ThreadPoolExecutor(
            0, 2, 30L, TimeUnit.SECONDS, new LinkedBlockingQueue<>());
    private Future<?> scheduled;
    private CancellationSignal current;
    private Card[] result;
    private CancellationSignal neighbor;
    private Artwork neighborResult;
    // Two full posters, the partially visible third and its next neighbor.
    private static final int INITIAL = 4;
    private static final int LIMIT = 4;
    private static final String[] COLUMNS = {"package_name", "title", "intent_uri",
            "poster_art_uri", "thumbnail_uri", "season_display_number", "episode_display_number",
            "duration_millis", "last_playback_position_millis", "preview_video_uri"};
    private final LruCache<String, byte[]> cache = new LruCache<String, byte[]>(512 * 1024) {
        @Override protected int sizeOf(String key, byte[] value) { return value.length; }
    };

    private final ScheduledThreadPoolExecutor warm = timedScheduler();

    private static ScheduledThreadPoolExecutor timedScheduler() {
        ScheduledThreadPoolExecutor exec = new ScheduledThreadPoolExecutor(1);
        exec.setKeepAliveTime(30L, TimeUnit.SECONDS);
        exec.allowCoreThreadTimeOut(true);
        return exec;
    }
    private CancellationSignal warming;
    private static final long TTL = 60_000L;
    private static final long MAX_AGE = 24 * 60 * TTL;
    private volatile File directory;
    private volatile String focused = "";

    private File file(String pkg) { return new File(directory, pkg + ".cards"); }

    // Old snapshots began with the card count and stored a localized label.
    private static final int SNAPSHOT_MAGIC = 0x53484632;
    private final Object filesLock = new Object();
    private Card[] read(String pkg) { synchronized (filesLock) { return readSnapshot(pkg); } }
    private Card[] readSnapshot(String pkg) {
        File f = file(pkg);
        if (!f.isFile() || System.currentTimeMillis() - f.lastModified() > MAX_AGE) return null;
        try (DataInputStream in = new DataInputStream(new AtomicFile(f).openRead())) {
            if (in.readInt() != SNAPSHOT_MAGIC) return null;
            int n = in.readUnsignedByte();
            if (n > 2 * LIMIT) return null;
            Card[] saved = new Card[n];
            for (int i = 0; i < n; i++) saved[i] = new Card(in);
            for (Card card : saved) card.section = in.readUTF();
            return saved;
        } catch (IOException missing) { return null; }
    }

    private void save(String pkg, Card[] cards, CancellationSignal signal) {
        synchronized (filesLock) { saveSnapshot(pkg, cards, signal); }
    }

    private void saveSnapshot(String pkg, Card[] cards, CancellationSignal signal) {
        if (signal.isCanceled()) return;
        AtomicFile f = new AtomicFile(file(pkg));
        FileOutputStream stream = null;
        try {
            stream = f.startWrite();
            DataOutputStream out = new DataOutputStream(stream);
            out.writeInt(SNAPSHOT_MAGIC);
            out.writeByte(cards.length);
            for (Card card : cards) card.write(out);
            for (Card card : cards) out.writeUTF(card.section);
            out.flush();
            f.finishWrite(stream);
        } catch (IOException e) { f.failWrite(stream); }
    }

    // Only keep snapshots for the six current Dock slots. A separate low-priority
    // worker must never delay the focused package's provider query or artwork.
    synchronized void prepare(LauncherActivity host, String packages) {
        directory = new File(host.getCacheDir(), "top-shelf-v1");
        if (warming != null) warming.cancel();
        CancellationSignal signal = warming = new CancellationSignal();
        String[] dock = packages.split(",");
        ContentResolver resolver = host.getContentResolver();
        warm.execute(() -> {
            android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_BACKGROUND);
            directory.mkdirs();
            File[] files = directory.listFiles();
            if (files != null) for (File f : files) {
                if (signal.isCanceled()) return;
                if (f.getName().endsWith(".cards") && !Arrays.asList(dock).contains(
                        f.getName().substring(0, f.getName().length()-6))) f.delete();
            }
            for (String pkg : dock) {
                if (signal.isCanceled()) return;
                if (pkg.isEmpty() || pkg.equals("com.altvos.settings") || pkg.equals(focused) || fresh(pkg)) continue;
                Card[] cards = query(resolver,pkg,signal);
                if (cards == null) continue;
                save(pkg,cards,signal);
                for (Card card : cards) {
                    if (signal.isCanceled()) return;
                    if (card.poster != null && card.poster.startsWith("https://") && disk(card.poster).isFile()) continue;
                    if (card.poster != null && card.poster.startsWith("https://"))
                        artwork(resolver,card.poster,signal,false,true);
                }
            }
        });
    }

    private boolean fresh(String pkg) {
        long age = System.currentTimeMillis()-file(pkg).lastModified();
        return age >= 0 && age < TTL;
    }

    synchronized void request(ContentResolver resolver, String pkg, boolean haveModel, boolean force) {
        cancelNeighbor();
        if (current != null) current.cancel();
        if (scheduled != null) scheduled.cancel(false);
        recycle(result);
        result = null;
        focused = pkg;
        if (pkg.isEmpty()) return;
        CancellationSignal signal = current = new CancellationSignal();
        scheduled = worker.submit(() -> {
            Card[] old = haveModel ? null : read(pkg);
            if (old != null && old.length == 0 && !force && fresh(pkg)) {
                synchronized (this) { if (!signal.isCanceled()) result = old; }
                return;
            }
            if (old != null && old.length > 0) {
                boolean refresh = force || !fresh(pkg);
                for (Card c : old) c.refreshing = refresh;
                load(resolver, old, signal, true);
                if (signal.isCanceled()) return;
                if (!refresh && !old[0].refreshing) return;
            }
            if (signal.isCanceled()) return;
            Card[] cards = query(resolver,pkg,signal);
            if (signal.isCanceled()) return;
            if (cards == null) {
                cards = read(pkg);
                if (cards == null) cards = new Card[0];
                for (Card c : cards) c.refreshing = false;
            } else save(pkg,cards,signal);
            load(resolver,cards,signal,false);
            // The initially focused package may be skipped by prepare().
            // Warm the rest without retaining any additional decoded pixels.
            if (cards.length > INITIAL && !signal.isCanceled()) {
                Card[] snapshot = cards;
                warm.execute(() -> {
                    for (int i = INITIAL; i < snapshot.length; ++i) {
                        if (signal.isCanceled()) return;
                        String path = snapshot[i].poster;
                        if (path.startsWith("https://")) artwork(resolver, path, signal, false, true);
                    }
                });
            }
        });
    }

    private String channel(ContentResolver resolver, long id, String pkg, CancellationSignal signal) {
        try (Cursor row = resolver.query(TvContract.buildChannelUri(id),
                new String[]{"package_name","display_name"},null,null,null,signal)) {
            if (row!=null && row.moveToFirst() && pkg.equals(row.getString(0)) && !row.isNull(1))
                return row.getString(1);
        } catch (RuntimeException unavailable) { /* Generic heading on restricted providers. */ }
        return "";
    }

    private Card[] query(ContentResolver resolver, String pkg, CancellationSignal signal) {
            boolean failed = false;
            ArrayList<Card> cards = new ArrayList<>();

            HashSet<String> links = new HashSet<>();
            for (Uri table : new Uri[]{TvContract.WatchNextPrograms.CONTENT_URI,
                                      TvContract.PreviewPrograms.CONTENT_URI}) {
                if (signal.isCanceled()) return null;
                boolean next = table.equals(TvContract.WatchNextPrograms.CONTENT_URI);
                String[] columns = Arrays.copyOf(COLUMNS, COLUMNS.length + 1);
                columns[COLUMNS.length] = next ? "watch_next_type" : "channel_id";
                java.util.HashMap<Long,String> labels = new java.util.HashMap<>();
                int end = cards.size() + LIMIT;
                Uri source = table.buildUpon().appendQueryParameter("package", pkg).build();
                try (Cursor rows = resolver.query(source, columns, null, null,
                        next ? "last_engagement_time_utc_millis DESC" : null, signal)) {
                    while (rows != null && cards.size() < end && rows.moveToNext()) {
                        if (signal.isCanceled()) return null;
                        if (!pkg.equals(rows.getString(0)) || rows.isNull(1) || rows.isNull(2)) continue;
                        if (next && (rows.isNull(COLUMNS.length) || rows.getInt(COLUMNS.length) !=
                                TvContract.WatchNextPrograms.WATCH_NEXT_TYPE_CONTINUE)) continue;
                        try {
                            String encoded = rows.getString(2);
                            Intent view = cardIntent(encoded, pkg);
                            if (view == null || !links.add(encoded)) continue;
                            Card card = new Card(rows, encoded, next);
                            if (!next && !rows.isNull(COLUMNS.length)) {
                                long id = rows.getLong(COLUMNS.length);
                                card.section = labels.computeIfAbsent(id, key -> channel(resolver,key,pkg,signal));
                            }
                            cards.add(card);
                        } catch (java.net.URISyntaxException ignored) { }
                    }
                } catch (RuntimeException unavailable) {
                    failed = true;
                    if (!signal.isCanceled()) android.util.Log.w("altvOS", "TV provider " +
                            table.getLastPathSegment() + ": " + unavailable.getClass().getSimpleName());
                }
            }
            return failed && cards.isEmpty() ? null : cards.toArray(new Card[0]);
    }

    private static void recycle(Card[] cards) {
        if (cards == null) return;
        for (Card card : cards) {
            if (card.pixels != null) card.pixels.recycle();
            card.pixels = null;
        }
    }

    // Only the first card for each URI owns pixels. Rust shares the
    // immutable raster, while title, link and progress stay per card.
    static ArrayList<Card> initialPosters(Card[] cards) {
        ArrayList<Card> first = new ArrayList<>(INITIAL);
        HashSet<String> seen = new HashSet<>();
        for (int i = 0; i < Math.min(INITIAL, cards.length); ++i) {
            Card card = cards[i];
            if (!card.poster.isEmpty() && seen.add(card.poster)) first.add(card);
        }
        return first;
    }

    private void load(ContentResolver resolver, Card[] cards, CancellationSignal signal, boolean local) {
        // Only unpublished results belong to the producer. cards() transfers ownership to JNI.
        boolean published = false;
        try {
            ArrayList<Future<?>> tasks = new ArrayList<>();
            ArrayList<Card> first = initialPosters(cards);
            for (Card card : first) {
                if (signal.isCanceled()) return;
                tasks.add(images.submit(() -> {
                    if (signal.isCanceled()) return;
                    Bitmap bitmap = artwork(resolver, card.poster, signal, local, false);
                    if (bitmap == null) return;
                    synchronized (this) {
                        if (signal.isCanceled()) bitmap.recycle();
                        else card.pixels = bitmap;
                    }
                }));
            }
            for (Future<?> task : tasks) {
                if (signal.isCanceled()) return;
                try { task.get(); }
                catch (InterruptedException stopped) { Thread.currentThread().interrupt(); return; }
                catch (java.util.concurrent.ExecutionException ignored) { }
            }
            synchronized (this) {
                if (signal.isCanceled()) return;
                if (local && first.stream().anyMatch(c -> c.pixels == null)) {
                    for (Card c : cards) c.refreshing = true;
                }
                recycle(result);
                result = cards;
                published = true;
            }
        } finally {
            if (!published) {
                synchronized (this) {
                    signal.cancel();
                    recycle(cards);
                }
            }
        }
    }

    // Some TV apps identify a film solely by an explicit activity and extras.
    // Rebuild the intent without selectors, grants, or publisher-supplied flags.
    static Intent cardIntent(String encoded, String pkg) throws java.net.URISyntaxException {
        Intent input = Intent.parseUri(encoded, Intent.URI_INTENT_SCHEME);
        ComponentName component = input.getComponent();
        if (input.getPackage() != null && !pkg.equals(input.getPackage())) return null;
        if (component != null && !pkg.equals(component.getPackageName())) return null;
        Uri data = input.getData();
        if (component == null && (data == null || data.getScheme() == null)) return null;
        String action = component != null && input.getAction() != null
                ? input.getAction() : Intent.ACTION_VIEW;
        Intent target = new Intent(action).setPackage(pkg).setComponent(component)
                .setDataAndType(data, input.getType()).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        if (input.getExtras() != null) target.putExtras(input.getExtras());
        return target;
    }

    private File disk(String path) {
        return new File(directory, java.util.UUID.nameUUIDFromBytes(path.getBytes(
                java.nio.charset.StandardCharsets.UTF_8)) + ".art");
    }

    private byte[] cached(String path) {
        File f = disk(path);
        if (!f.isFile() || f.length()>2097152 || System.currentTimeMillis()-f.lastModified()>MAX_AGE) return null;
        try (java.io.FileInputStream in = new java.io.FileInputStream(f)) {
            byte[] data = new byte[(int) f.length()];
            int off = 0, n;
            while (off < data.length && (n = in.read(data, off, data.length - off)) > 0) off += n;
            return off == data.length ? data : null;
        } catch (IOException missing) { return null; }
    }

    private void store(String path, byte[] bytes) {
        synchronized (filesLock) { storeFile(path,bytes); }
    }

    private void storeFile(String path, byte[] bytes) {
        File f = disk(path);
        try {
            try (java.io.FileOutputStream out = new java.io.FileOutputStream(f)) { out.write(bytes); }
            File[] files = directory.listFiles((dir,name) -> name.endsWith(".art"));
            if (files == null) return;
            Arrays.sort(files,java.util.Comparator.comparingLong(File::lastModified).reversed());
            long size = 0;
            for (File entry : files) if ((size += entry.length()) > 24L*1024*1024) entry.delete();
        } catch (IOException unavailable) { f.delete(); }
    }

    private Bitmap artwork(ContentResolver resolver, String path, CancellationSignal signal, boolean local, boolean prefetch) {
        if (path == null || path.isEmpty()) return null;
        Uri uri = Uri.parse(path);
        javax.net.ssl.HttpsURLConnection connection = null;
        try {
            BitmapFactory.Options options = new BitmapFactory.Options();
            options.inJustDecodeBounds = true;
            byte[] downloaded = null;
            if ("https".equals(uri.getScheme())) {
                downloaded = cache.get(path);
                if (downloaded == null) downloaded = cached(path);
                if (local && downloaded == null) return null;
                if (downloaded == null) {
                    java.net.URL url = new java.net.URL(path);
                    for (int hop = 0; ; hop++) {
                        if (signal.isCanceled() || !"https".equals(url.getProtocol())) return null;
                        connection = (javax.net.ssl.HttpsURLConnection) url.openConnection();
                        connection.setConnectTimeout(2000);
                        connection.setReadTimeout(2500);
                        connection.setInstanceFollowRedirects(false);
                        int status = connection.getResponseCode();
                        if (status == 200) break;
                        String location = connection.getHeaderField("Location");
                        if (hop >= 3 || status < 300 || status >= 400 || location == null) return null;
                        url = new java.net.URL(url, location);
                        connection.disconnect();
                    }
                    try (InputStream input = connection.getInputStream()) {
                        java.io.ByteArrayOutputStream data = new java.io.ByteArrayOutputStream();
                        byte[] block = new byte[8192];
                        int n;
                        while ((n = input.read(block)) != -1) {
                            if (signal.isCanceled() || data.size() + n > 2 * 1024 * 1024) return null;
                            data.write(block, 0, n);
                        }
                        downloaded = data.toByteArray();
                    }
                    if (!signal.isCanceled()) { cache.put(path, downloaded); store(path,downloaded); }
                }
                // Prefetch stores only compressed art. Never allocate a throwaway thumbnail.
                if (prefetch || signal.isCanceled()) return null;
                BitmapFactory.decodeByteArray(downloaded, 0, downloaded.length, options);
            } else if ("content".equals(uri.getScheme())) {
                try (InputStream stream = resolver.openInputStream(uri)) {
                    BitmapFactory.decodeStream(stream, null, options);
                }
            } else return null;
            if (signal.isCanceled() || options.outWidth <= 0 || options.outHeight <= 0) return null;
            options.inJustDecodeBounds = false;
            options.inPreferredConfig = Bitmap.Config.RGB_565;
            if (android.os.Build.VERSION.SDK_INT >= 26)
                options.inPreferredColorSpace = android.graphics.ColorSpace.get(android.graphics.ColorSpace.Named.SRGB);
            options.inSampleSize = 1;
            while (options.outWidth / options.inSampleSize > 1024 ||
                   options.outHeight / options.inSampleSize > 768) options.inSampleSize *= 2;
            try (InputStream stream = downloaded == null ? resolver.openInputStream(uri)
                    : new java.io.ByteArrayInputStream(downloaded)) {
                Bitmap source = BitmapFactory.decodeStream(stream, null, options);
                if (source == null) return null;
                Bitmap thumb = android.media.ThumbnailUtils.extractThumbnail(source, 640, 360);
                if (source != thumb) source.recycle();
                if (signal.isCanceled()) { thumb.recycle(); return null; }
                return thumb;
            }
        } catch (Exception unavailable) { return null; }
        finally { if (connection != null) connection.disconnect(); }
    }

    // A single replaceable look-ahead request. Neither networking nor decoding
    // runs on the event loop or on the JNI worker used by the app grid.
    private void cancelNeighbor() {
        if (neighbor != null) neighbor.cancel();
        neighbor = null;
        if (neighborResult != null && neighborResult.pixels != null) neighborResult.pixels.recycle();
        neighborResult = null;
    }

    synchronized void requestNeighbor(ContentResolver resolver, String path) {
        cancelNeighbor();
        if (path.isEmpty()) return;
        CancellationSignal signal = neighbor = new CancellationSignal();
        images.execute(() -> {
            if (signal.isCanceled()) return;
            Artwork art = new Artwork();
            art.pixels = artwork(resolver, path, signal, false, false);
            synchronized (this) {
                if (signal.isCanceled()) {
                    if (art.pixels != null) art.pixels.recycle();
                } else {
                    neighborResult = art; // A null bitmap means a completed miss.
                }
            }
        });
    }

    synchronized Artwork takeNeighbor() {
        Artwork art = neighborResult;
        neighborResult = null;
        return art;
    }

    synchronized Card[] cards() {
        Card[] snapshot = result;
        result = null;
        return snapshot;
    }
    synchronized void trim() {
        if (warming != null) warming.cancel();
        cache.evictAll();
    }

    synchronized void background() {
        trim();
        cancelNeighbor();
        if (current != null) current.cancel();
        if (scheduled != null) scheduled.cancel(false);
        recycle(result);
        result = null;
    }

    synchronized void close() {
        background();
        warm.shutdownNow();
        worker.shutdownNow();
        images.shutdownNow();
        cache.evictAll();
    }
}
