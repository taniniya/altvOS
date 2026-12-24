package com.altvos;

import android.app.Activity;
import android.os.Build;
import android.app.AlertDialog;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;
import android.provider.Settings;
import java.io.File;

final class UpdateCenter {
    private static final int ACCESS = 7461, INSTALL = 7462;
    private final LauncherActivity host;
    private final SharedPreferences.OnSharedPreferenceChangeListener listener =
            (prefs, key) -> { if ("pending".equals(key)) offerPending(); };
    private SharedPreferences prefs;
    private AlertDialog dialog;
    private Thread worker;
    private boolean active, installing;
    private GithubRelease awaitingAccess;
    private Runnable deferred;

    UpdateCenter(LauncherActivity host) { this.host = host; }

    void resume() {
        active = true;
        if (prefs == null) {
            prefs = UpdateJob.preferences(host);
            UpdateJob.schedule(host);
            // A successful installation restarts the process before the activity result.
            if (prefs.getLong("installedAt", 0) != installedAt()) {
                UpdateProvider.apk(host).delete();
                prefs.edit().putLong("installedAt", installedAt()).apply();
            }
        }
        prefs.registerOnSharedPreferenceChangeListener(listener);
        if (deferred != null) {
            Runnable next = deferred;
            deferred = null;
            next.run();
        } else offerPending();
    }

    void pause() {
        active = false;
        if (prefs != null) prefs.unregisterOnSharedPreferenceChangeListener(listener);
    }

    void destroy() {
        cancel();
        if (dialog != null) dialog.dismiss();
    }

    private long installedAt() {
        try {
            return host.getPackageManager().getPackageInfo(host.getPackageName(), 0).lastUpdateTime;
        } catch (android.content.pm.PackageManager.NameNotFoundException missing) { return 0; }
    }

    private String installed() throws Exception {
        return host.getPackageManager().getPackageInfo(host.getPackageName(), 0).versionName;
    }

    private void offerPending() {
        if (!active || !UpdateJob.enabled(host) || worker != null || installing || awaitingAccess != null
                || (dialog != null && dialog.isShowing())) return;
        String json = prefs.getString("pending", null);
        if (json == null) return;
        prefs.edit().remove("pending").apply();
        try {
            GithubRelease release = new GithubRelease(json);
            String current = installed();
            if (UpdatePolicy.newer(release.version, current)) offer(release, current);
        } catch (Exception ignored) { /* A manual check always fetches fresh metadata. */ }
    }

    private AlertDialog.Builder panel(String message) {
        if (dialog != null) dialog.dismiss();
        return new AlertDialog.Builder(host).setTitle("Центр обновления altvOS").setMessage(message);
    }

    private void failure(String message) {
        dialog = panel(message).setPositiveButton("Повторить", (d, i) -> check())
                .setNegativeButton("Закрыть", null).show();
    }

    private void cancel() {
        if (worker != null) worker.interrupt();
        worker = null;
        deferred = null;
    }

    private void start(String message, Runnable task) {
        cancel();
        dialog = panel(message).setNegativeButton("Отмена", (d, i) -> cancel())
                .setOnCancelListener(d -> cancel()).show();
        worker = new Thread(task, "altvos-update");
        worker.start();
    }

    private void foreground(Runnable action) {
        if (host.isDestroyed() || host.isFinishing()) return;
        if (active) action.run();
        else deferred = action;
    }

    private void finish(Runnable action) {
        Thread source = Thread.currentThread();
        host.runOnUiThread(() -> {
            if (worker != source) return;
            worker = null;
            foreground(action);
        });
    }

    void check() {
        if (!active || installing || awaitingAccess != null) return;
        prefs.edit().remove("pending").apply();
        start("Проверяем обновления на GitHub…", () -> {
            try {
                String current = installed();
                GithubRelease release = new GithubRelease(GithubRelease.latest());
                if (UpdatePolicy.newer(release.version, current)) finish(() -> offer(release, current));
                else finish(() -> dialog = panel("Установлена актуальная версия altvOS " + current)
                        .setPositiveButton("Закрыть", null).show());
            } catch (Exception error) { report(error); }
        });
    }

    private void report(Exception error) {
        String reason = error instanceof UpdatePolicy.UpdateError ? error.getMessage()
                : "Не удалось получить обновление. Проверьте сеть и свободное место.";
        finish(() -> failure(reason));
    }

    private void offer(GithubRelease release, String current) {
        String versions = "Установлена " + current + "    →    Доступна " + release.version;
        if (release.size <= 0) {
            failure(versions + "\n\nВ релизе нет подходящего APK для этого устройства.");
            return;
        }
        dialog = panel(versions + "\n\n" + (release.notes.isEmpty() ? "Описание изменений отсутствует." : release.notes))
                .setPositiveButton("Обновить", (d, i) -> authorize(release))
                .setNegativeButton("Позже", null).show();
    }

    private void authorize(GithubRelease release) {
        if ((Build.VERSION.SDK_INT < 26 || host.getPackageManager().canRequestPackageInstalls())) {
            download(release);
            return;
        }
        dialog = panel("Разрешите установку приложений из altvOS в настройках Android. После возврата начнётся загрузка.")
                .setPositiveButton("Настройки", (d, i) -> {
                    awaitingAccess = release;
                    try {
                        host.startActivityForResult(Build.VERSION.SDK_INT >= 26
                                ? new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                                        Uri.parse("package:" + host.getPackageName()))
                                : new Intent(Settings.ACTION_SECURITY_SETTINGS), ACCESS);
                    } catch (RuntimeException unavailable) {
                        awaitingAccess = null;
                        failure("Откройте настройки безопасности Android и разрешите установку из altvOS.");
                    }
                }).setNegativeButton("Позже", null).show();
    }

    private void download(GithubRelease release) {
        start("Загрузка altvOS " + release.version + " · 0%", () -> {
            Thread source = Thread.currentThread();
            File temp = null;
            try {
                // Remove leftovers from a terminated process before retrying.
                File[] stale = host.getCacheDir().listFiles((dir, name) ->
                        name.startsWith("update-") && name.endsWith(".apk")
                                && new File(dir, name).lastModified() < System.currentTimeMillis() - 86400000L);
                if (stale != null) for (File file : stale) file.delete();
                temp = File.createTempFile("update-", ".apk", host.getCacheDir());
                release.download(host, temp, percent -> host.runOnUiThread(() -> {
                    if (worker == source) dialog.setMessage(percent == 100 ? "Проверяем APK…"
                            : "Загрузка altvOS " + release.version + " · " + percent + "%");
                }));
                File verified = temp;
                host.runOnUiThread(() -> {
                    if (worker != source) { verified.delete(); return; }
                    worker = null;
                    dialog.dismiss();
                    if (verified.renameTo(UpdateProvider.apk(host))) foreground(this::install);
                    else {
                        verified.delete();
                        foreground(() -> failure("Не удалось сохранить APK"));
                    }
                });
            } catch (Exception error) {
                if (temp != null) temp.delete();
                report(error);
            }
        });
    }

    private void install() {
        try {
            installing = true;
            host.startActivityForResult(new Intent(Intent.ACTION_INSTALL_PACKAGE, UpdateProvider.URI)
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    .putExtra(Intent.EXTRA_RETURN_RESULT, true), INSTALL);
        } catch (RuntimeException error) {
            installing = false;
            UpdateProvider.apk(host).delete();
            failure("Не удалось открыть установщик Android");
        }
    }

    void result(int request, int result) {
        if (request == ACCESS && awaitingAccess != null) {
            GithubRelease release = awaitingAccess;
            awaitingAccess = null;
            foreground(() -> {
                if ((Build.VERSION.SDK_INT < 26 || host.getPackageManager().canRequestPackageInstalls())) download(release);
                else failure("Android не разрешил установку из altvOS");
            });
        } else if (request == INSTALL) {
            installing = false;
            UpdateProvider.apk(host).delete();
            if (result != Activity.RESULT_OK)
                foreground(() -> failure("Установка отменена или отклонена Android"));
        }
    }
}
