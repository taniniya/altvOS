package com.altvos;

import android.Manifest;
import android.app.NotificationManager;
import android.app.role.RoleManager;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;

// Android owns all permission and HOME dialogs. Only the current page is persisted.
final class SetupAssistant extends SetupFlow {
    static final int REQUEST = 7501;
    private static final String PAGE = "setupPage", DEFERRED = "setupLater";
    private final LauncherActivity host;
    private final SharedPreferences prefs;

    SetupAssistant(LauncherActivity host) {
        this.host = host;
        prefs = host.getPreferences(0);
        restore(prefs.getInt(PAGE, 0), prefs.getBoolean(DEFERRED, false));
    }

    @Override void save(int step, boolean later) {
        prefs.edit().putInt(PAGE, step).putBoolean(DEFERRED, later).apply();
    }

    void action(int command) {
        if (host.isFinishing() || host.isDestroyed()) return;
        if (command == REOPEN) host.updates.pause();
        advance(command);
        if (state == CLOSED) host.updates.resume();
    }

    private boolean granted(String permission) {
        return host.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED;
    }

    private boolean home() {
        if (Build.VERSION.SDK_INT >= 29) {
            RoleManager roles = host.getSystemService(RoleManager.class);
            if (roles != null && roles.isRoleAvailable(RoleManager.ROLE_HOME))
                return roles.isRoleHeld(RoleManager.ROLE_HOME);
        }
        ResolveInfo current = host.getPackageManager().resolveActivity(
                new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_HOME),
                PackageManager.MATCH_DEFAULT_ONLY);
        return current != null && current.activityInfo != null
                && host.getPackageName().equals(current.activityInfo.packageName);
    }

    @Override boolean complete(int step) {
        try {
            switch (step) {
                case WIFI: return !host.getPackageManager().hasSystemFeature(PackageManager.FEATURE_WIFI)
                        || granted(Manifest.permission.ACCESS_FINE_LOCATION);
                case BLUETOOTH: return Build.VERSION.SDK_INT < 31
                        || !host.getPackageManager().hasSystemFeature(PackageManager.FEATURE_BLUETOOTH)
                        || granted(Manifest.permission.BLUETOOTH_CONNECT);
                case TV: return granted(LauncherActivity.TV_LISTINGS)
                        || host.getPackageManager().resolveContentProvider("android.media.tv", 0) == null;
                case PHOTO: return granted(Manifest.permission.READ_CONTACTS);
                case WRITE: return Settings.System.canWrite(host);
                case QUIET: return host.getSystemService(NotificationManager.class)
                        .isNotificationPolicyAccessGranted();
                case POWER: return PowerMenuService.ready();
                case UPDATE: return (Build.VERSION.SDK_INT < 26 || host.getPackageManager().canRequestPackageInstalls());
                case HOME: return home();
            }
        } catch (RuntimeException unavailable) {
            // OEM firmware may omit a service. The page can still be skipped.
        }
        return false;
    }

    @Override void request(int page) {
        Uri app = Uri.parse("package:" + host.getPackageName());
        switch (page) {
            case WIFI:
                host.requestPermissions(new String[]{Manifest.permission.ACCESS_COARSE_LOCATION,
                        Manifest.permission.ACCESS_FINE_LOCATION}, REQUEST);
                break;
            case BLUETOOTH:
                host.requestPermissions(new String[]{Manifest.permission.BLUETOOTH_CONNECT}, REQUEST);
                break;
            case TV:
                prefs.edit().putBoolean("listingsAsked", true).apply();
                host.requestPermissions(new String[]{LauncherActivity.TV_LISTINGS}, REQUEST);
                break;
            case PHOTO:
                // Explicit opt-in survives a process restart during the permission dialog.
                prefs.edit().putBoolean("photo", true).apply();
                host.requestPermissions(new String[]{Manifest.permission.READ_CONTACTS}, REQUEST);
                break;
            case WRITE:
                host.startActivityForResult(new Intent(Settings.ACTION_MANAGE_WRITE_SETTINGS, app), REQUEST);
                break;
            case QUIET:
                host.startActivityForResult(new Intent(Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS), REQUEST);
                break;
            case POWER:
                host.startActivityForResult(new Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS), REQUEST);
                break;
            case UPDATE:
                host.startActivityForResult(Build.VERSION.SDK_INT >= 26
                        ? new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, app)
                        : new Intent(Settings.ACTION_SECURITY_SETTINGS), REQUEST);
                break;
            case HOME:
                if (Build.VERSION.SDK_INT >= 29) {
                    try {
                        RoleManager roles = host.getSystemService(RoleManager.class);
                        if (roles != null && roles.isRoleAvailable(RoleManager.ROLE_HOME)) {
                            host.startActivityForResult(roles.createRequestRoleIntent(RoleManager.ROLE_HOME), REQUEST);
                            return;
                        }
                    } catch (RuntimeException unavailable) {
                        // Fall back to the system HOME picker.
                    }
                }
                try {
                    host.startActivityForResult(new Intent(Settings.ACTION_HOME_SETTINGS), REQUEST);
                } catch (RuntimeException unavailable) {
                    host.startActivityForResult(new Intent(Settings.ACTION_MANAGE_DEFAULT_APPS_SETTINGS), REQUEST);
                }
                break;
        }
    }
}
