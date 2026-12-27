package com.altvos;

import android.accounts.Account;
import android.accounts.AccountManager;
import android.app.Activity;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.provider.ContactsContract;
import android.util.AtomicFile;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Future;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import org.json.JSONException;
import org.json.JSONObject;

// Only an explicit chooser action may start interactive authentication.
final class ProfilePhoto {
    static final int CHOOSE = 72;
    static final int CHOOSE_CUSTOM = 73;
    private static final String GOOGLE = "com.google";
    private static final String ACCOUNT = "googlePhotoAccount";
    private static final String SCOPE = "oauth2:https://www.googleapis.com/auth/userinfo.profile";
    private final LauncherActivity host;
    private final SharedPreferences prefs;
    private final AtomicFile cache;
    private final AtomicFile customCache;
    private final AtomicBoolean changed = new AtomicBoolean();
    private final ExecutorService worker = new ThreadPoolExecutor(
            0, 1, 30L, TimeUnit.SECONDS, new LinkedBlockingQueue<>(),
            task -> new Thread(task, "profile-photo"));
    private Future<?> pending;
    private volatile int[] pixels;
    private long generation;
    private boolean closed, choosing;
    private Runnable completion;

    ProfilePhoto(LauncherActivity host) {
        this.host = host;
        prefs = host.getPreferences(Activity.MODE_PRIVATE);
        cache = new AtomicFile(new File(host.getNoBackupFilesDir(), "google-photo.png"));
        customCache = new AtomicFile(new File(host.getFilesDir(), "user-avatar.png"));
        // Test versions used an unscoped file. Never show it for another account.
        new File(host.getFilesDir(), "profile.photo").delete();
        new File(host.getFilesDir(), "profile.photo.tmp").delete();
    }

    boolean enabled() { return prefs.contains(ACCOUNT); }
    boolean hasCustom() { return customCache.getBaseFile().exists(); }

    void chooseCustom() {
        host.runOnUiThread(() -> {
            Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT).setType("image/*")
                    .addCategory(Intent.CATEGORY_OPENABLE);
            try { host.startActivityForResult(intent, CHOOSE_CUSTOM); }
            catch (RuntimeException missing) {
                try { host.startActivityForResult(
                        intent.setAction(Intent.ACTION_GET_CONTENT), CHOOSE_CUSTOM); }
                catch (RuntimeException ignored) { }
            }
        });
    }

    synchronized void selectedCustom(int result, Intent data) {
        if (closed || result != Activity.RESULT_OK || data == null || data.getData() == null) return;
        android.net.Uri uri = data.getData();
        long ticket = ++generation;
        pending = worker.submit(() -> {
            try (InputStream in = host.getContentResolver().openInputStream(uri)) {
                if (in == null) return;
                int[] next = decode(readAll(in, 20_000_000));
                if (next == null) return;
                synchronized (this) {
                    if (ticket != generation) return;
                    storeTo(customCache, next);
                    publish(next);
                }
            } catch (IOException | RuntimeException ignored) { }
        });
    }

    synchronized void setFromUrl(String address) {
        if (closed) return;
        long ticket = ++generation;
        pending = worker.submit(() -> {
            try {
                int[] next = decode(download(address, null));
                if (next == null) return;
                synchronized (this) {
                    if (ticket != generation) return;
                    storeTo(customCache, next);
                    publish(next);
                }
            } catch (IOException | RuntimeException ignored) { }
        });
    }

    synchronized void clearCustom() {
        customCache.delete();
        cancelLoad();
        publish(null);
        resume();
    }

    // The 0.4.0 flag grants access only to the local Contacts profile.
    boolean local() {
        return prefs.getBoolean("photo", false) && host.checkSelfPermission(
                android.Manifest.permission.READ_CONTACTS) == PackageManager.PERMISSION_GRANTED;
    }

    int[] pixels() { return pixels; }
    boolean changed() { return changed.getAndSet(false); }

    synchronized void toggle() {
        if (enabled() || local()) {
            disable();
        } else {
            host.runOnUiThread(() -> choose(null));
        }
    }

    synchronized void choose(Runnable done) {
        if (closed || choosing) return;
        cancelLoad();
        choosing = true;
        completion = done;
        try {
            Intent intent = AccountManager.newChooseAccountIntent(null, null,
                    new String[]{GOOGLE}, null, null, null, null);
            host.startActivityForResult(intent, CHOOSE);
        } catch (RuntimeException unavailable) {
            finishChoice();
        }
    }

    synchronized void selected(int result, Intent data) {
        if (!choosing || closed) return;
        String name = data == null ? null : data.getStringExtra(AccountManager.KEY_ACCOUNT_NAME);
        String type = data == null ? null : data.getStringExtra(AccountManager.KEY_ACCOUNT_TYPE);
        if (!ProfilePhotoPolicy.acceptSelection(result == Activity.RESULT_OK, type, name)) {
            finishChoice();
            return;
        }
        load(name, true);
    }

    private void finishChoice() {
        choosing = false;
        Runnable done = completion;
        completion = null;
        if (done != null) done.run();
    }

    synchronized void resume() {
        if (closed || choosing) return;
        if (hasCustom()) {
            if (pixels == null && (pending == null || pending.isDone())) {
                long ticket = ++generation;
                pending = worker.submit(() -> {
                    try (InputStream input = customCache.openRead()) {
                        publishIfCurrent(ticket, decode(readAll(input, 512_000)));
                    } catch (IOException ignored) { }
                });
            }
            return;
        }
        String name = prefs.getString(ACCOUNT, null);
        if (name == null && !local()) {
            cancelLoad();
            if (pixels != null) publish(null);
            return;
        }
        if (pending == null || pending.isDone()) load(name, false);
    }

    private void load(String name, boolean interactive) {
        long ticket = ++generation;
        pending = worker.submit(() -> {
            try {
                if (name == null) {
                    publishIfCurrent(ticket, contacts());
                    return;
                }
                Account account = new Account(name, GOOGLE);
                AccountManager manager = AccountManager.get(host);
                if (!visible(manager, account)) {
                    synchronized (this) {
                        if (ticket == generation && !interactive) clearAccount();
                    }
                    return;
                }
                if (!interactive && pixels == null) {
                    try (InputStream input = cache.openRead()) {
                        publishIfCurrent(ticket, decode(readAll(input, 512_000)));
                    } catch (IOException ignored) { /* First load or cache eviction. */ }
                }
                synchronized (this) { if (ticket != generation) return; }
                // The Activity overload handles consent once. A cancelled future ends this attempt.
                android.os.Bundle auth = interactive
                        ? manager.getAuthToken(account, SCOPE, null, host, null, null).getResult()
                        : manager.getAuthToken(account, SCOPE, null, false, null, null).getResult();
                String token = auth.getString(AccountManager.KEY_AUTHTOKEN);
                if (token == null || token.isEmpty()) return;
                String json = new String(download("https://www.googleapis.com/oauth2/v3/userinfo", token),
                        java.nio.charset.StandardCharsets.UTF_8);
                Object field = new JSONObject(json).opt("picture");
                if (!(field instanceof String)) return;
                String picture = ProfilePhotoPolicy.pictureUrl((String) field);
                if (picture == null) return;
                int[] next = decode(download(picture, null));
                if (next == null || !visible(manager, account)) return;
                synchronized (this) {
                    if (ticket != generation) return;
                    if (interactive) {
                        cache.delete();
                        prefs.edit().remove("photo").putString(ACCOUNT, name).apply();
                    }
                    publish(next);
                    store(next);
                }
            } catch (android.accounts.AuthenticatorException | android.accounts.OperationCanceledException
                    | JSONException | IOException | RuntimeException unavailable) {
                // Cancellation, unavailable Google services or offline. Never restart consent here.
            } finally {
                if (interactive) host.runOnUiThread(() -> {
                    synchronized (this) { if (ticket == generation) finishChoice(); }
                });
            }
        });
    }

    private static boolean visible(AccountManager manager, Account account) {
        for (Account candidate : manager.getAccountsByType(GOOGLE))
            if (account.equals(candidate)) return true;
        return false;
    }

    private synchronized void publishIfCurrent(long ticket, int[] next) {
        if (ticket == generation) publish(next);
    }

    private void publish(int[] next) {
        pixels = next;
        changed.set(true);
    }

    private void cancelLoad() {
        generation++;
        if (pending != null) pending.cancel(true);
        pending = null;
    }

    private void disable() {
        cancelLoad();
        clearAccount();
    }

    private void clearAccount() {
        prefs.edit().remove(ACCOUNT).remove("photo").apply();
        cache.delete();
        publish(null);
    }

    synchronized void close() {
        closed = true;
        cancelLoad();
        worker.shutdownNow();
        completion = null;
    }

    private int[] contacts() {
        try (InputStream stream = ContactsContract.Contacts.openContactPhotoInputStream(
                host.getContentResolver(), ContactsContract.Profile.CONTENT_URI)) {
            if (stream == null) return null;
            return decode(readAll(stream, 512_000));
        } catch (IOException | RuntimeException unavailable) {
            return null;
        }
    }

    private int[] decode(byte[] data) {
        if (data == null || data.length == 0) return null;
        Bitmap bitmap = BitmapFactory.decodeByteArray(data, 0, data.length);
        if (bitmap == null) return null;
        int side = Math.min(bitmap.getWidth(), bitmap.getHeight());
        Bitmap cropped = Bitmap.createBitmap(bitmap,
                (bitmap.getWidth() - side) / 2, (bitmap.getHeight() - side) / 2, side, side);
        if (cropped != bitmap) bitmap.recycle();
        Bitmap scaled = Bitmap.createScaledBitmap(cropped, 96, 96, true);
        if (scaled != cropped) cropped.recycle();
        if (scaled != bitmap) bitmap.recycle();
        int[] out = new int[96 * 96];
        scaled.getPixels(out, 0, 96, 0, 0, 96, 96);
        scaled.recycle();
        return out;
    }

    private void store(int[] next) { storeTo(cache, next); }

    private void storeTo(AtomicFile file, int[] next) {
        Bitmap bitmap = Bitmap.createBitmap(next, 96, 96, Bitmap.Config.ARGB_8888);
        FileOutputStream out = null;
        try {
            out = file.startWrite();
            if (!bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)) throw new IOException();
            file.finishWrite(out);
        } catch (IOException ignored) {
            if (out != null) file.failWrite(out);
        } finally {
            bitmap.recycle();
        }
    }

    private static byte[] download(String address, String token) throws IOException {
        HttpURLConnection connection = (HttpURLConnection) new URL(address).openConnection();
        connection.setConnectTimeout(8000);
        connection.setReadTimeout(8000);
        connection.setInstanceFollowRedirects(token == null);
        if (token != null) connection.setRequestProperty("Authorization", "Bearer " + token);
        try {
            int code = connection.getResponseCode();
            if (code != 200) throw new IOException("http " + code);
            try (InputStream in = connection.getInputStream()) {
                return readAll(in, 20_000_000);
            }
        } finally {
            connection.disconnect();
        }
    }

    private static byte[] readAll(InputStream in, int limit) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        byte[] buf = new byte[4096];
        int n, total = 0;
        while ((n = in.read(buf)) > 0) {
            total += n;
            if (total > limit) throw new IOException("too large");
            out.write(buf, 0, n);
        }
        return out.toByteArray();
    }
}
