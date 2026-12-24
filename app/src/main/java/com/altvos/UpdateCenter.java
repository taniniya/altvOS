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
        return new AlertDialog.Builder(host).setTitle(Language.t("update.title")).setMessage(message);
    }

    private void failure(String message) {
        dialog = panel(message).setPositiveButton(Language.t("update.retry"), (d, i) -> check())
                .setNegativeButton(Language.t("dialog.close"), null).show();
    }

    private void cancel() {
        if (worker != null) worker.interrupt();
        worker = null;
        deferred = null;
    }

    private void start(String message, Runnable task) {
        cancel();
        dialog = panel(message).setNegativeButton(Language.t("dialog.cancel"), (d, i) -> cancel())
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
        start(Language.t("update.checking"), () -> {
            try {
                String current = installed();
                GithubRelease release = new GithubRelease(GithubRelease.latest());
                if (UpdatePolicy.newer(release.version, current)) finish(() -> offer(release, current));
                else finish(() -> dialog = panel(Language.t("update.current", current))
                        .setPositiveButton(Language.t("dialog.close"), null).show());
            } catch (Exception error) { report(error); }
        });
    }

    private void report(Exception error) {
        String reason;
        if (error instanceof UpdatePolicy.UpdateError) {
            String key = error.getMessage();
            reason = key != null && key.startsWith("update.http:")
                    ? Language.t("update.http", key.substring(12))
                    : Language.t(key == null ? "update.fetch_failed" : key);
        } else reason = Language.t("update.fetch_failed");
        finish(() -> failure(reason));
    }

    private void offer(GithubRelease release, String current) {
        String versions = Language.t("update.versions", current, release.version);
        if (release.size <= 0) {
            failure(versions + "\n\n" + Language.t("update.no_apk"));
            return;
        }
        dialog = panel(versions + "\n\n" + (release.notes.isEmpty() ? Language.t("update.no_notes") : release.notes))
                .setPositiveButton(Language.t("update.install"), (d, i) -> authorize(release))
                .setNegativeButton(Language.t("update.later"), null).show();
    }

    private void authorize(GithubRelease release) {
        if ((Build.VERSION.SDK_INT < 26 || host.getPackageManager().canRequestPackageInstalls())) {
            download(release);
            return;
        }
        dialog = panel(Language.t("update.need_access"))
                .setPositiveButton(Language.t("dialog.settings"), (d, i) -> {
                    awaitingAccess = release;
                    try {
                        host.startActivityForResult(Build.VERSION.SDK_INT >= 26
                                ? new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                                        Uri.parse("package:" + host.getPackageName()))
                                : new Intent(Settings.ACTION_SECURITY_SETTINGS), ACCESS);
                    } catch (RuntimeException unavailable) {
                        awaitingAccess = null;
                        failure(Language.t("update.open_security"));
                    }
                }).setNegativeButton(Language.t("update.later"), null).show();
    }

    private void download(GithubRelease release) {
        start(Language.t("update.downloading", release.version, 0), () -> {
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
                    if (worker == source) dialog.setMessage(percent == 100 ? Language.t("update.verifying")
                            : Language.t("update.downloading", release.version, percent));
                }));
                File verified = temp;
                host.runOnUiThread(() -> {
                    if (worker != source) { verified.delete(); return; }
                    worker = null;
                    dialog.dismiss();
                    if (verified.renameTo(UpdateProvider.apk(host))) foreground(this::install);
                    else {
                        verified.delete();
                        foreground(() -> failure(Language.t("update.save_failed")));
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
            failure(Language.t("update.installer_failed"));
        }
    }

    void result(int request, int result) {
        if (request == ACCESS && awaitingAccess != null) {
            GithubRelease release = awaitingAccess;
            awaitingAccess = null;
            foreground(() -> {
                if ((Build.VERSION.SDK_INT < 26 || host.getPackageManager().canRequestPackageInstalls())) download(release);
                else failure(Language.t("update.denied"));
            });
        } else if (request == INSTALL) {
            installing = false;
            UpdateProvider.apk(host).delete();
            if (result != Activity.RESULT_OK)
                foreground(() -> failure(Language.t("update.cancelled")));
        }
    }
}
