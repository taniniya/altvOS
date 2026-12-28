package com.altvos;

import android.graphics.BitmapFactory;
import java.io.*;
import java.net.*;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Random;
import org.json.*;

final class Wallhaven {
    private static final String USER_AGENT = "altvOS/0.5 (AndroidTV)";
    private static final int JSON_LIMIT = 512 * 1024;
    private static final int IMAGE_LIMIT = 12 * 1024 * 1024;
    private static final long POOL_TTL_MS = 20 * 60 * 1000L;

    static final class Cancel {
        volatile boolean cancelled;
        private volatile HttpURLConnection conn;

        void attach(HttpURLConnection c) throws IOException {
            conn = c;
            if (cancelled || Thread.currentThread().isInterrupted()) {
                detach(c);
                try { c.disconnect(); } catch (Exception ignored) { }
                throw new IOException("Cancelled");
            }
        }

        void detach(HttpURLConnection c) {
            if (conn == c) conn = null;
        }

        void cancel() {
            cancelled = true;
            HttpURLConnection c = conn;
            if (c != null) {
                try { c.disconnect(); } catch (Exception ignored) { }
            }
        }
    }

    private static final class Pool {
        final ArrayList<String> urls = new ArrayList<>();
        long updatedAt;
    }

    private static final HashMap<String, Pool> POOLS = new HashMap<>();

    private static String poolKey(int source, int category, int width) {
        int cat = WallpaperPolicy.supportsCategory(source) ? WallpaperPolicy.clampCategory(category) : 0;
        int bucket = width <= 1280 ? 1280 : 1920;
        return source + ":" + cat + ":" + bucket;
    }

    private static synchronized String pollPool(String key, String last) {
        Pool p = POOLS.get(key);
        if (p == null) return null;
        if (System.currentTimeMillis() - p.updatedAt > POOL_TTL_MS) {
            p.urls.clear();
            return null;
        }
        while (!p.urls.isEmpty()) {
            String url = p.urls.remove(p.urls.size() - 1);
            if (!url.equals(last)) return url;
        }
        return null;
    }

    private static synchronized void refillPool(String key, List<String> fresh) {
        if (POOLS.size() > 24) POOLS.clear();
        Pool p = POOLS.get(key);
        if (p == null) {
            p = new Pool();
            POOLS.put(key, p);
        }
        p.urls.clear();
        p.urls.addAll(fresh);
        Collections.shuffle(p.urls, new Random());
        p.updatedAt = System.currentTimeMillis();
    }

    private static void checkCancelled(Cancel cancel) throws IOException {
        if ((cancel != null && cancel.cancelled) || Thread.currentThread().isInterrupted()) {
            throw new IOException("Cancelled");
        }
    }

    private static void download(String address, OutputStream out, int limit, boolean followRedirects, Cancel cancel) throws IOException {
        String current = address;
        for (int hops = 0; hops < 4; hops++) {
            checkCancelled(cancel);
            if (!WallpaperPolicy.isSafeHttps(current)) throw new IOException("Unsafe URL");
            HttpURLConnection c = (HttpURLConnection) new URL(current).openConnection();
            c.setConnectTimeout(6000);
            c.setReadTimeout(12000);
            c.setInstanceFollowRedirects(false);
            c.setRequestProperty("User-Agent", USER_AGENT);
            c.setRequestProperty("Accept-Encoding", "identity");
            if (cancel != null) cancel.attach(c);
            try {
                int code = c.getResponseCode();
                if (followRedirects && (code == 301 || code == 302 || code == 303 || code == 307 || code == 308)) {
                    String next = c.getHeaderField("Location");
                    if (next == null) throw new IOException("Missing redirect location");
                    current = new URL(new URL(current), next).toString();
                    continue;
                }
                if (code != 200 || c.getContentLengthLong() > limit) throw new IOException("HTTP " + code);
                int remaining = limit;
                try (InputStream in = c.getInputStream()) {
                    byte[] buffer = new byte[16384];
                    for (int n; (n = in.read(buffer)) != -1;) {
                        checkCancelled(cancel);
                        remaining -= n;
                        if (remaining < 0) throw new IOException("Size limit");
                        out.write(buffer, 0, n);
                    }
                }
                return;
            } finally {
                if (cancel != null) cancel.detach(c);
                c.disconnect();
            }
        }
        throw new IOException("Too many redirects");
    }

    private static String fetchJson(String address, Cancel cancel) throws IOException {
        ByteArrayOutputStream json = new ByteArrayOutputStream();
        download(address, json, JSON_LIMIT, true, cancel);
        return json.toString("UTF-8");
    }

    private static boolean tryDownloadImage(File file, String url, boolean followRedirects, boolean requireLandscape, Cancel cancel) throws IOException {
        checkCancelled(cancel);
        try (FileOutputStream out = new FileOutputStream(file)) {
            download(url, out, IMAGE_LIMIT, followRedirects, cancel);
        }
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeFile(file.getPath(), bounds);
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return false;
        if (requireLandscape && (bounds.outWidth < 640 || (long) bounds.outWidth * 10 < (long) bounds.outHeight * 11)) {
            return false;
        }
        return true;
    }

    static String fetch(File file, int category, int width, String last) throws IOException, JSONException {
        return fetch(file, WallpaperPolicy.SOURCE_WALLHAVEN, category, width, last, null);
    }

    static String fetch(File file, int source, int category, int width, String last, Cancel cancel) throws IOException, JSONException {
        boolean followRedirects = source != WallpaperPolicy.SOURCE_WALLHAVEN;
        boolean requireLandscape = source == WallpaperPolicy.SOURCE_OPENVERSE
                || source == WallpaperPolicy.SOURCE_FLICKR
                || source == WallpaperPolicy.SOURCE_MET;
        String key = poolKey(source, category, width);
        IOException lastError = null;
        for (int round = 0; round < 2; round++) {
            checkCancelled(cancel);
            for (int attempt = 0; attempt < 6; attempt++) {
                String url = pollPool(key, last);
                if (url == null) break;
                try {
                    if (tryDownloadImage(file, url, followRedirects, requireLandscape, cancel)) {
                        return url;
                    }
                    lastError = new IOException("Unsuitable image skipped");
                } catch (IOException e) {
                    if (cancel != null && cancel.cancelled) throw e;
                    lastError = e;
                }
            }
            if (round == 0) {
                ArrayList<String> fresh = querySource(source, category, width, last, cancel);
                if (!fresh.isEmpty()) {
                    refillPool(key, fresh);
                } else {
                    break;
                }
            }
        }
        throw lastError != null ? lastError : new IOException("No wallpaper candidates");
    }

    private static ArrayList<String> querySource(int source, int category, int width, String last, Cancel cancel) throws IOException, JSONException {
        switch (source) {
            case WallpaperPolicy.SOURCE_OPENVERSE: return queryOpenverse(category, last, cancel);
            case WallpaperPolicy.SOURCE_NASA: return queryNasa(last, cancel);
            case WallpaperPolicy.SOURCE_PICSUM: return queryPicsum(width, last, cancel);
            case WallpaperPolicy.SOURCE_FLICKR: return queryFlickr(category, last, cancel);
            case WallpaperPolicy.SOURCE_MET: return queryMet(last, cancel);
            default: return queryWallhaven(category, width, last, cancel);
        }
    }

    private static ArrayList<String> queryWallhaven(int category, int width, String last, Cancel cancel) throws IOException, JSONException {
        Random rnd = new Random();
        int page = 1 + rnd.nextInt(4);
        boolean favorites = rnd.nextBoolean();
        ArrayList<String> choices = parseWallhaven(
                fetchJson(WallpaperPolicy.wallhavenSearch(category, width, page, favorites), cancel), last);
        if (choices.isEmpty() && (page > 1 || favorites)) {
            choices = parseWallhaven(fetchJson(WallpaperPolicy.search(category, width), cancel), last);
        }
        return choices;
    }

    private static ArrayList<String> parseWallhaven(String body, String last) throws JSONException {
        JSONArray items = new JSONObject(body).getJSONArray("data");
        ArrayList<String> choices = new ArrayList<>();
        for (int i = 0; i < items.length(); i++) {
            JSONObject item = items.getJSONObject(i);
            String path = item.optString("path");
            if ("sfw".equals(item.optString("purity")) && item.optLong("file_size") <= IMAGE_LIMIT
                    && path.startsWith("https://w.wallhaven.cc/full/") && !path.equals(last)) {
                choices.add(path);
            }
        }
        return choices;
    }

    private static ArrayList<String> queryOpenverse(int category, String last, Cancel cancel) throws IOException, JSONException {
        Random rnd = new Random();
        int page = 1 + rnd.nextInt(4);
        ArrayList<String> choices = parseOpenverse(
                fetchJson(WallpaperPolicy.openverseSearch(category, page), cancel), last);
        if (choices.isEmpty() && page > 1) {
            choices = parseOpenverse(fetchJson(WallpaperPolicy.openverseSearch(category, 1), cancel), last);
        }
        return choices;
    }

    private static ArrayList<String> parseOpenverse(String body, String last) throws JSONException {
        JSONArray items = new JSONObject(body).optJSONArray("results");
        ArrayList<String> choices = new ArrayList<>();
        if (items == null) return choices;
        for (int i = 0; i < items.length(); i++) {
            JSONObject item = items.getJSONObject(i);
            String url = item.optString("url");
            int w = item.optInt("width");
            int h = item.optInt("height");
            String lower = url.toLowerCase(Locale.US);
            int query = lower.indexOf('?');
            String base = query >= 0 ? lower.substring(0, query) : lower;
            boolean raster = base.endsWith(".jpg") || base.endsWith(".jpeg")
                    || base.endsWith(".png") || base.endsWith(".webp");
            if (raster && WallpaperPolicy.isSafeHttps(url)
                    && WallpaperPolicy.isLandscape(w, h, 1000) && !url.equals(last)) {
                choices.add(url);
            }
        }
        return choices;
    }

    private static ArrayList<String> queryNasa(String last, Cancel cancel) throws IOException, JSONException {
        Random rnd = new Random();
        int q = rnd.nextInt(WallpaperPolicy.NASA_QUERIES.length);
        int page = 1 + rnd.nextInt(8);
        ArrayList<String> choices = new ArrayList<>();
        try {
            choices = parseNasa(fetchJson(WallpaperPolicy.nasaSearch(q, page), cancel), last);
            if (choices.isEmpty() && page > 1) {
                choices = parseNasa(fetchJson(WallpaperPolicy.nasaSearch(q, 1), cancel), last);
            }
        } catch (IOException e) {
            if (cancel != null && cancel.cancelled) throw e;
        }
        if (choices.size() < 2) {
            try {
                for (String url : parseFlickr(fetchJson(WallpaperPolicy.nasaFallbackFeed(), cancel), last)) {
                    if (!choices.contains(url)) choices.add(url);
                }
            } catch (IOException e) {
                if (choices.isEmpty()) throw e;
            }
        }
        return choices;
    }

    private static ArrayList<String> parseNasa(String body, String last) throws JSONException {
        JSONObject collection = new JSONObject(body).optJSONObject("collection");
        JSONArray items = collection != null ? collection.optJSONArray("items") : null;
        ArrayList<String> choices = new ArrayList<>();
        if (items == null) return choices;
        for (int i = 0; i < items.length(); i++) {
            JSONArray links = items.getJSONObject(i).optJSONArray("links");
            if (links == null) continue;
            String large = null, medium = null, orig = null;
            for (int j = 0; j < links.length(); j++) {
                JSONObject link = links.getJSONObject(j);
                if (!"image".equals(link.optString("render"))) continue;
                String href = link.optString("href");
                if (href.startsWith("http://images-assets.nasa.gov/")) {
                    href = "https://" + href.substring("http://".length());
                }
                if (!WallpaperPolicy.isSafeHttps(href)) continue;
                String lower = href.toLowerCase(Locale.US);
                if (!lower.endsWith(".jpg") && !lower.endsWith(".jpeg") && !lower.endsWith(".png")) continue;
                long size = link.optLong("size", 0);
                if (size > 4 * 1024 * 1024) continue;
                if (lower.contains("~large.")) large = href;
                else if (lower.contains("~medium.")) medium = href;
                else if (lower.contains("~orig.") && (size == 0 || size >= 150_000)) orig = href;
            }
            String best = large != null ? large : (medium != null ? medium : orig);
            if (best != null && !best.equals(last)) choices.add(best);
        }
        return choices;
    }

    private static ArrayList<String> queryPicsum(int width, String last, Cancel cancel) throws IOException, JSONException {
        Random rnd = new Random();
        int page = 1 + rnd.nextInt(15);
        JSONArray items = new JSONArray(fetchJson(WallpaperPolicy.picsumList(page), cancel));
        ArrayList<String> choices = new ArrayList<>();
        ArrayList<String> fallback = new ArrayList<>();
        for (int i = 0; i < items.length(); i++) {
            JSONObject item = items.getJSONObject(i);
            String id = item.optString("id");
            int w = item.optInt("width");
            int h = item.optInt("height");
            if (id.isEmpty()) continue;
            String url = WallpaperPolicy.picsumImage(id, width);
            if (url.equals(last)) continue;
            if (WallpaperPolicy.isLandscape(w, h, 1920)) choices.add(url);
            else if (WallpaperPolicy.isLandscape(w, h, 1280)) fallback.add(url);
        }
        return choices.isEmpty() ? fallback : choices;
    }

    private static ArrayList<String> queryFlickr(int category, String last, Cancel cancel) throws IOException, JSONException {
        ArrayList<String> choices = parseFlickr(fetchJson(WallpaperPolicy.flickrFeed(category), cancel), last);
        if (choices.size() < 2 && category != 0) {
            for (String url : parseFlickr(fetchJson(WallpaperPolicy.flickrFeed(0), cancel), last)) {
                if (!choices.contains(url)) choices.add(url);
            }
        }
        return choices;
    }

    private static ArrayList<String> parseFlickr(String body, String last) throws JSONException {
        JSONArray items = new JSONObject(body).optJSONArray("items");
        ArrayList<String> choices = new ArrayList<>();
        if (items == null) return choices;
        for (int i = 0; i < items.length(); i++) {
            JSONObject item = items.getJSONObject(i);
            if (!WallpaperPolicy.flickrIsLandscape(item.optString("description"))) continue;
            JSONObject media = item.optJSONObject("media");
            if (media == null) continue;
            String m = media.optString("m");
            String url = m.endsWith("_m.jpg") ? m.substring(0, m.length() - 6) + "_b.jpg" : m;
            if (WallpaperPolicy.isSafeHttps(url) && !url.equals(last) && !choices.contains(url)) {
                choices.add(url);
            }
        }
        return choices;
    }

    private static ArrayList<String> queryMet(String last, Cancel cancel) throws IOException, JSONException {
        Random rnd = new Random();
        int q = rnd.nextInt(WallpaperPolicy.MET_QUERIES.length);
        JSONArray ids = new JSONObject(fetchJson(WallpaperPolicy.metSearch(q), cancel)).optJSONArray("objectIDs");
        if (ids == null || ids.length() == 0) {
            ids = new JSONObject(fetchJson(WallpaperPolicy.metSearch(0), cancel)).optJSONArray("objectIDs");
        }
        if (ids == null || ids.length() == 0) throw new IOException("Empty Met search");
        ArrayList<String> choices = new ArrayList<>();
        int probes = Math.min(ids.length(), 22);
        for (int i = 0; i < probes && choices.size() < 6; i++) {
            checkCancelled(cancel);
            int id = ids.getInt(rnd.nextInt(ids.length()));
            try {
                JSONObject obj = new JSONObject(fetchJson(WallpaperPolicy.metObject(id), cancel));
                String full = obj.optString("primaryImage");
                String small = obj.optString("primaryImageSmall");
                String url = WallpaperPolicy.isSafeHttps(full) ? full : small;
                if (!WallpaperPolicy.isSafeHttps(url) || url.equals(last) || choices.contains(url)) continue;
                JSONArray meas = obj.optJSONArray("measurements");
                if (meas != null && meas.length() > 0) {
                    JSONObject em = meas.getJSONObject(0).optJSONObject("elementMeasurements");
                    if (em != null) {
                        double mw = em.optDouble("Width", 0);
                        double mh = em.optDouble("Height", 0);
                        if (mw > 0 && mh > 0 && mw < mh * 1.12) continue;
                    }
                }
                choices.add(url);
            } catch (IOException | JSONException ignored) {
                if (cancel != null && cancel.cancelled) throw new IOException("Cancelled");
            }
        }
        return choices;
    }
}
