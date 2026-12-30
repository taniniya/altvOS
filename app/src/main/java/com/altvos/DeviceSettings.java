package com.altvos;

import android.app.Activity;
import android.app.ActivityManager;
import android.app.NotificationManager;
import android.content.ComponentName;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.media.AudioManager;
import android.net.ConnectivityManager;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.os.StatFs;
import android.provider.Settings;
import android.text.format.Formatter;
import android.view.Display;
import android.view.InputDevice;
import java.util.ArrayList;
import java.util.Calendar;
import java.util.Locale;
import java.util.TimeZone;

// The Android side owns only device queries and actions. Navigation lives in Rust.
final class DeviceSettings {
    static final class Row {
        final String label, value, action;
        final int signal; // -1 connected, 0 no indicator, 1..4 signal bars
        Row(String label, String value, String action) {
            this(label, value, action, 0);
        }
        Row(String label, String value, String action, int signal) {
            this.signal = signal;
            this.label = label;
            this.value = value;
            this.action = action;
        }
    }

    private final LauncherActivity host;
    private final SharedPreferences prefs;
    private final AudioManager audio;
    private final ArrayList<Row> rows = new ArrayList<>();
    private final java.util.HashMap<String, Boolean> availableCache = new java.util.HashMap<>();
    private static final String VENDOR = "com.slimbox.tv.settings";
    private static final String[] FLAGS = {"shelf", "glass", "zoom", "clock"};
    // {id, alias class suffix, label key}
    private static final String[][] ICONS = {
        {"default", "IconDefault", "icon.default"},
        {"mono", "IconMono", "icon.mono"},
        {"gradient", "IconGradient", "icon.gradient"},
        {"mad", "IconMad", "icon.mad"},
        {"christmas", "IconChristmas", "icon.christmas"},
        {"muse", "IconMuse", "icon.muse"},
    };

    private String currentIcon() { return prefs.getString("appIcon", "default"); }

    private void applyIcon(String id) {
        PackageManager pm = host.getPackageManager();
        // Enable the new alias first so a HOME/LAUNCHER entry always exists.
        for (String[] icon : ICONS) if (icon[0].equals(id))
            pm.setComponentEnabledSetting(new ComponentName(host, "com.altvos." + icon[1]),
                    PackageManager.COMPONENT_ENABLED_STATE_ENABLED,
                    PackageManager.DONT_KILL_APP);
        for (String[] icon : ICONS) if (!icon[0].equals(id))
            pm.setComponentEnabledSetting(new ComponentName(host, "com.altvos." + icon[1]),
                    PackageManager.COMPONENT_ENABLED_STATE_DISABLED,
                    PackageManager.DONT_KILL_APP);
        prefs.edit().putString("appIcon", id).apply();
    }
    private static final String[] THEMES = {"light", "dark", "auto"};

    DeviceSettings(LauncherActivity host) {
        this.host = host;
        prefs = host.getPreferences(Activity.MODE_PRIVATE);
        audio = host.getSystemService(AudioManager.class);
    }

    boolean lite() {
        return prefs.getBoolean("lite", android.os.Build.VERSION.SDK_INT < 26);
    }

    String themeMode() {
        String mode = prefs.getString("theme", "dark");
        for (String candidate : THEMES) {
            if (candidate.equals(mode)) return mode;
        }
        return "dark";
    }

    boolean isLightTheme() {
        String mode = themeMode();
        if ("light".equals(mode)) return true;
        if ("dark".equals(mode)) return false;
        int hour = Calendar.getInstance().get(Calendar.HOUR_OF_DAY);
        return hour >= 7 && hour < 19;
    }

    private void cycleTheme(int direction) {
        String current = themeMode();
        int idx = 0;
        for (int i = 0; i < THEMES.length; i++) {
            if (THEMES[i].equals(current)) { idx = i; break; }
        }
        int step = direction < 0 ? -1 : 1;
        String next = THEMES[(idx + step + THEMES.length) % THEMES.length];
        prefs.edit().putString("theme", next).apply();
    }

    int flags() {
        int bits = 0;
        for (int i = 0; i < FLAGS.length; i++) {
            if (prefs.getBoolean(FLAGS[i], true)) bits |= 1 << i;
        }
        if (lite()) bits = (bits & ~(2 | 4)) | 4096;
        boolean touch = host.getPackageManager().hasSystemFeature(
                android.content.pm.PackageManager.FEATURE_TOUCHSCREEN);
        // Fork bits: lite 4096 / touch 8192 (upstream glow=1024, motion=2048);
        // upstream brands was 4096, moved to 16384 to avoid lite collision.
        return bits
                | (host.walls.enabled() ? 32 : 0)
                | (host.walls.value("dim") << 6)
                | (isLightTheme() ? 512 : 0)
                | (prefs.getBoolean("glow", true) ? 1024 : 0)
                | (prefs.getBoolean("motion", true) ? 2048 : 0)
                | (touch ? 8192 : 0)
                | (prefs.getBoolean("brands", true) ? 16384 : 0);
    }

    String caption(String page) {
        if ("updates".equals(page) || "system".equals(page) || "about".equals(page)) {
            String ver = "";
            try {
                ver = host.getPackageManager().getPackageInfo(host.getPackageName(), 0).versionName;
            } catch (PackageManager.NameNotFoundException ignored) { }
            return "altvOS " + ver + "\nAndroid " + Build.VERSION.RELEASE + " • " + Build.MODEL;
        }
        return "";
    }

    private static long parseLong(String s) { try { return Long.parseLong(s); } catch (Exception e) { return 0; } }
    private static String t(String key) { return Language.t(key); }
    private static String on(boolean value) { return t(value ? "on" : "off"); }
    private void add(String label, String value, String action) {
        rows.add(new Row(label, value == null ? "" : value, action));
    }
    private void header(String label) { rows.add(new Row(label, "", "header")); }
    private void info(String label, String value) { add(label, value, ""); }
    private void page(String label, String page) { add(label, "", "page:" + page); }
    private void toggle(String label, String key) {
        add(label, on(prefs.getBoolean(key, true)), "toggle:" + key);
    }
    private void toggleLite() {
        add(t("settings.lite"), on(lite()), "toggle:lite");
    }

    // On the W2 firmware SlimBOX MainSettings crashes and USER_SETTINGS immediately exits.
    static final boolean W2 = "W2".equalsIgnoreCase(Build.MODEL) && Build.VERSION.SDK_INT == 30;
    private static final String TV = "com.android.tv.settings";
    private static final String ANDROID = "com.android.settings";

    boolean available(Intent target) {
        String key = target.getAction() + "|" + target.getPackage() + "|"
                + (target.getComponent() == null ? "" : target.getComponent().flattenToShortString())
                + "|" + target.getScheme();
        Boolean cached = availableCache.get(key);
        if (cached != null) return cached;
        ResolveInfo result = host.getPackageManager().resolveActivity(target, PackageManager.MATCH_DEFAULT_ONLY);
        boolean ok = result != null && result.activityInfo != null && result.activityInfo.exported
                && (result.activityInfo.permission == null ||
                host.checkSelfPermission(result.activityInfo.permission) == PackageManager.PERMISSION_GRANTED);
        availableCache.put(key, ok);
        return ok;
    }

    private Intent preferred(Intent target, String first, String second) {
        for (String pkg : new String[]{first, second}) {
            Intent candidate = new Intent(target).setPackage(pkg);
            if (available(candidate)) return candidate;
        }
        return target;
    }

    private Intent intent(String action) {
        if (action.startsWith("app:")) return preferred(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                Uri.fromParts("package", action.substring(4), null)), W2 ? ANDROID : TV, W2 ? TV : ANDROID);
        if (action.equals(Settings.ACTION_INTERNAL_STORAGE_SETTINGS)
                || action.equals(Settings.ACTION_MEMORY_CARD_SETTINGS))
            return preferred(new Intent(action), ANDROID, TV);
        if (W2 && (action.equals(Settings.ACTION_WIFI_SETTINGS) || action.equals(Settings.ACTION_SOUND_SETTINGS)
                || action.equals(Settings.ACTION_SECURITY_SETTINGS)))
            return preferred(new Intent(action), ANDROID, TV);
        if (action.equals("sleepSettings")) {
            Intent sleep = new Intent().setClassName(TV, TV + ".device.display.daydream.DaydreamActivity");
            return available(sleep) ? sleep : new Intent(Settings.ACTION_SETTINGS);
        }
        if (action.equals("vendor")) return new Intent(Intent.ACTION_MAIN)
                .setClassName(VENDOR, VENDOR + ".MainSettings");
        if (action.equals("write")) return new Intent(Settings.ACTION_MANAGE_WRITE_SETTINGS,
                Uri.fromParts("package", host.getPackageName(), null));
        return new Intent(action);
    }

    private void system(String label, String action) { system(label, "", action); }
    private void system(String label, String value, String action) {
        if (W2 && action.equals("vendor")) return;
        if (available(intent(action))) add(label, value, action);
        else if (!value.isEmpty()) info(label, value);
    }

    private void network() {
        header(t("section.connection"));
        ConnectivityManager cm = host.getSystemService(ConnectivityManager.class);
        Network active = cm.getActiveNetwork();
        NetworkCapabilities caps = cm.getNetworkCapabilities(active);
        String type = caps == null ? t("no_connection") :
                caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) ? "Ethernet" :
                caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ? "Wi-Fi" :
                caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) ? "VPN" : t("connected");
        system(t("settings.wifi_internet"), type, Settings.ACTION_WIFI_SETTINGS);
        system(t("settings.vpn"), Settings.ACTION_VPN_SETTINGS);
        system(t("settings.wireless"), Settings.ACTION_WIRELESS_SETTINGS);
        if (caps != null) {
            header(t("section.info"));
            info(t("settings.internet"), caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
                    ? t("yes") : t("unconfirmed"));
            if (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) {
                String ssid = host.network();
                if (!ssid.isEmpty()) info(t("settings.ssid"), ssid);
            }
            LinkProperties props = cm.getLinkProperties(active);
            if (props != null) {
                for (LinkAddress address : props.getLinkAddresses()) {
                    if (address.getAddress() instanceof java.net.Inet4Address)
                        info(t("settings.ip"), address.getAddress().getHostAddress());
                }
                for (java.net.InetAddress address : props.getDnsServers()) {
                    if (address instanceof java.net.Inet4Address) info("DNS", address.getHostAddress());
                }
            }
        }
    }

    private void storage() {
        header(t("section.storage"));
        StatFs fs = new StatFs(Environment.getDataDirectory().getPath());
        info(t("settings.internal"), Formatter.formatFileSize(host, fs.getTotalBytes()));
        info(t("settings.free"), Formatter.formatFileSize(host, fs.getAvailableBytes()));
        info(t("settings.used"), Formatter.formatFileSize(host, fs.getTotalBytes() - fs.getAvailableBytes()));
        system(t("settings.manage_storage"), Settings.ACTION_INTERNAL_STORAGE_SETTINGS);
        system(t("settings.external"), Settings.ACTION_MEMORY_CARD_SETTINGS);
    }

    private static final String ORIGINAL = "originalScreenTimeout";
    private static final int[] MINUTES = {0, 5, 15, 30, 60, 120, 240};

    private Integer timeout(boolean sleep) {
        try {
            return sleep ? Settings.Secure.getInt(host.getContentResolver(), "sleep_timeout")
                    : Settings.System.getInt(host.getContentResolver(), Settings.System.SCREEN_OFF_TIMEOUT);
        } catch (Settings.SettingNotFoundException | SecurityException unavailable) {
            return null;
        }
    }

    static String duration(Integer ms) {
        if (ms == null) return t("unknown");
        if (ms < 0 || ms == Integer.MAX_VALUE) return t("unlimited");
        if (ms < 1000) return Language.t("duration.ms", ms);
        if (ms % 60000 != 0) return Language.t("duration.sec", ms / 1000);
        return ms % 3600000 == 0 ? Language.t("duration.hour", ms / 3600000) : Language.t("duration.min", ms / 60000);
    }

    private void sleepRows() {
        Integer screen = timeout(false), sleep = timeout(true);
        add(t("settings.screen_off"), duration(screen), "page:interval");
        String sleepValue = sleep != null && sleep == 0 ? t("unlimited") : duration(sleep);
        // W2 TvSettings crashes creating DaydreamActivity even though it is exported.
        if (W2) info(t("settings.device_sleep"), sleepValue);
        else system(t("settings.device_sleep"), sleepValue, "sleepSettings");
        if (sleep != null && sleep > 0 && screen != null && (screen < 0 || sleep < screen))
            info(t("settings.sleep_limit"), duration(sleep));
        if (prefs.contains(ORIGINAL) && Settings.System.canWrite(host))
            add(t("settings.restore_timeout"), duration(prefs.getInt(ORIGINAL, 0)), "timeout:restore");
    }

    private void intervalRows() {
        Integer screen = timeout(false);
        if (screen != null && Settings.System.canWrite(host)) {
            boolean matched = false;
            for (int minutes : MINUTES) {
                boolean checked = minutes == 0 ? screen < 0 || screen == Integer.MAX_VALUE
                                               : screen == minutes * 60000;
                String label = minutes == 0 ? t("never") : minutes < 60 ? Language.t("interval.minutes", minutes)
                        : minutes == 60 ? t("interval.hour") : Language.t("interval.hours", minutes / 60);
                add(label, checked ? "✓" : "", "timeout:" + minutes);
                matched |= checked;
            }
            if (!matched) info(duration(screen), "✓");
        } else {
            if (!Settings.System.canWrite(host)) system(t("settings.allow_timer"), "write");
            system(t("settings.display"), Settings.ACTION_DISPLAY_SETTINGS);
        }
    }

    private boolean changeTimeout(String action) {
        Integer current = timeout(false);
        if (current == null || !Settings.System.canWrite(host)) return false;
        boolean restore = action.equals("timeout:restore");
        if (restore && !prefs.contains(ORIGINAL)) return false;
        int target;
        if (restore) target = prefs.getInt(ORIGINAL, 0);
        else if (action.equals("timeout:0")) target = Integer.MAX_VALUE;
        else target = Integer.parseInt(action.substring(8)) * 60000;
        if (current != target) {
            if (!Settings.System.putInt(host.getContentResolver(), Settings.System.SCREEN_OFF_TIMEOUT, target))
                return false;
            if (!restore && !prefs.contains(ORIGINAL)) prefs.edit().putInt(ORIGINAL, current).apply();
            if (!Integer.valueOf(target).equals(timeout(false))) return false;
        }
        if (restore) prefs.edit().remove(ORIGINAL).apply();
        return true;
    }

    private void populate(String page) {
        switch (page) {
            case "root":
                page(t("settings.general"), "general");
                page(t("settings.accounts"), "accounts");
                page(t("settings.media"), "media");
                page(t("settings.screensaver_wall"), "wall");
                page(t("settings.notifications"), "notifications");
                page(t("settings.remotes"), "remotes");
                page(t("settings.access"), "access");
                page(t("settings.apps"), "apps");
                page(t("settings.network"), "network");
                page(t("settings.system"), "system");
                break;
            case "general":
                header(t("section.info"));
                page(t("settings.about"), "about");
                add(t("settings.look"), t("theme." + themeMode()), "page:look");
                page(t("settings.storage"), "storage");
                header(t("section.sleep"));
                sleepRows();
                header(t("section.region"));
                add(t("settings.language"), Language.displayName(), "page:language");
                system(t("settings.locale"), Locale.getDefault().getDisplayLanguage(Language.locale()), Settings.ACTION_LOCALE_SETTINGS);
                system(t("settings.keyboard"), Settings.ACTION_INPUT_METHOD_SETTINGS);
                system(t("settings.datetime"), host.clockText(), Settings.ACTION_DATE_SETTINGS);
                info(t("settings.timezone"), TimeZone.getDefault().getID());
                header(t("section.privacy"));
                system(t("settings.privacy"), Settings.ACTION_PRIVACY_SETTINGS);
                system(t("settings.security"), Settings.ACTION_SECURITY_SETTINGS);
                system(t("settings.legal"), Settings.ACTION_SHOW_REGULATORY_INFO);
                break;
            case "language":
                for (int i = 0; i <= Language.CODES.length; i++) {
                    String code = Language.codeAt(i);
                    add(Language.labelAt(i), code.equals(Language.preference()) ? "✓" : "", "language:" + code);
                }
                break;
            case "about":
                info(t("settings.manufacturer"), Build.MANUFACTURER);
                info(t("settings.model"), Build.MODEL);
                info(t("settings.android"), Build.VERSION.RELEASE);
                info(t("settings.api"), Integer.toString(Build.VERSION.SDK_INT));
                info(t("settings.patch"), Build.VERSION.SECURITY_PATCH);
                info(t("settings.abi"), Build.SUPPORTED_ABIS[0]);
                ActivityManager.MemoryInfo memory = new ActivityManager.MemoryInfo();
                host.getSystemService(ActivityManager.class).getMemoryInfo(memory);
                info(t("settings.ram"), Formatter.formatFileSize(host, memory.totalMem));
                info(t("settings.ram_free"), Formatter.formatFileSize(host, memory.availMem));
                try {
                    info("altvOS", host.getPackageManager().getPackageInfo(host.getPackageName(), 0).versionName);
                } catch (PackageManager.NameNotFoundException ignored) { }
                system(t("settings.android_info"), Settings.ACTION_DEVICE_INFO_SETTINGS);
                break;
            case "accounts":
                if (!W2) system(t("settings.profiles"), "android.settings.USER_SETTINGS");
                system(t("settings.sync"), Settings.ACTION_SYNC_SETTINGS);
                system(t("settings.add_account"), Settings.ACTION_ADD_ACCOUNT);
                break;
            case "wall":
                Wallpapers wall = host.walls;
                int src = wall.source();
                header(t("section.wallpaper"));
                add(t("settings.wall"), on(wall.enabled()), "wall:enabled");
                toggle(t("settings.shelf"), "shelf");
                add(t("settings.source"), wall.sourceName(), "wall:source");
                add(t("settings.pick"), wall.value("count") + " / 12", "wall:pick");
                if (WallpaperPolicy.supportsCategory(src)) {
                    add(t("settings.category"), t("wall.cat." + WallpaperPolicy.clampCategory(wall.value("category"))), "wall:category");
                }
                add(t("settings.wall_change"), t("wall.period." + wall.value("interval")), "wall:interval");
                add(t("settings.dim"), Language.t("percent", wall.value("dim") * 10), "wall:dim");
                if ((!wall.local() && !wall.server()) || wall.rotationCount() > 1) add(t("settings.next_wall"), "", "wall:next");
                add(t("settings.wall_server_url"), wall.serverUrl(), "wall:serverUrl");
                add(t("settings.wall_server_token"), wall.serverToken().isEmpty() ? t("settings.api_unset") : t("settings.api_set"), "wall:serverToken");
                add(t("settings.wall_server_refresh"), "", "wall:serverRefresh");
                String[][] serverItems = wall.serverItems();
                if (serverItems.length == 0) info(t("settings.wall_server"), t("settings.wall_server_empty"));
                for (int i = 0; i < serverItems.length; i++) {
                    String size = serverItems[i].length > 2
                            ? Formatter.formatFileSize(host, parseLong(serverItems[i][2])) : "";
                    add(serverItems[i][0], size, "wall:serverPick:" + i);
                }
                break;
            case "look":
                header(t("section.launcher"));
                add(t("settings.theme"), t("theme." + themeMode()), "theme");
                toggleLite();
                String curIcon = "icon.default";
                for (String[] icon : ICONS) if (icon[0].equals(currentIcon())) curIcon = icon[2];
                add(t("settings.app_icon"), t(curIcon), "page:icon");
                toggle(t("settings.shelf_recs"), "shelf");
                toggle(t("settings.brands"), "brands");
                toggle(t("settings.glass"), "glass");
                toggle(t("settings.zoom"), "zoom");
                toggle(t("settings.glow"), "glow");
                toggle(t("settings.motion"), "motion");
                toggle(t("settings.clock"), "clock");
                toggle(t("settings.cursor_sound"), "cursorSound");
                add(t("settings.saver"), on(prefs.getBoolean("saver", true)), "toggle:saver");
                add(t("settings.saver_minutes"), prefs.getInt("saverMinutes", 5) + " " + t("settings.minutes"), "saver:minutes");
                add(t("settings.saver_now"), "", "saver:now");
                add(t("settings.user_icon"),
                        host.profile.hasCustom() ? t("settings.user_icon_custom") : on(false), "page:usericon");
                system(t("settings.permissions"), "app:" + host.getPackageName());
                break;
            case "usericon":
                add(t("settings.user_icon_gallery"), "", "avatar:gallery");
                String[][] avatarItems = host.walls.serverItems();
                if (avatarItems.length == 0)
                    info(t("settings.user_icon_server"), t("settings.wall_server_empty"));
                for (int i = 0; i < avatarItems.length; i++)
                    add(avatarItems[i][0], t("settings.user_icon_server"), "avatar:server:" + i);
                if (host.profile.hasCustom())
                    add(t("settings.user_icon_clear"), "", "avatar:clear");
                break;
            case "icon":
                for (String[] icon : ICONS)
                    add(t(icon[2]), icon[0].equals(currentIcon()) ? "\u25cf" : "", "icon:" + icon[0]);
                break;
            case "media":
                header(t("section.video"));
                Display.Mode mode = host.getWindowManager().getDefaultDisplay().getMode();
                system(t("settings.screen"), mode.getPhysicalWidth() + " × " + mode.getPhysicalHeight(), Settings.ACTION_DISPLAY_SETTINGS);
                info(t("settings.refresh"), String.format(Language.locale(), t("hz"), mode.getRefreshRate()));
                info(t("settings.hdr"), host.getWindowManager().getDefaultDisplay().getHdrCapabilities()
                        .getSupportedHdrTypes().length > 0 ? t("yes") : t("undeclared"));
                system(t("settings.cast"), Settings.ACTION_CAST_SETTINGS);
                header(t("section.audio"));
                int volume = audio.getStreamVolume(AudioManager.STREAM_MUSIC);
                int max = audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC);
                add(t("settings.volume"), volume + " / " + max, audio.isVolumeFixed() ? "" : "volume");
                system(t("settings.sound"), Settings.ACTION_SOUND_SETTINGS);
                system(t("settings.cast"), Settings.ACTION_CAST_SETTINGS);
                add(t("settings.music_card"), on(host.mediaCard().permissionGranted()), "media:permission");
                add(t("settings.speaker"), host.speaker().active() ? on(true) : on(false), "speaker:toggle");
                String spk = host.speaker().status();
                if (!spk.isEmpty()) info(t("settings.speaker_status"), spk);
                system(t("settings.slimbox_av"), "vendor");
                break;
            case "sleep": sleepRows(); break;
            case "interval": intervalRows(); break;
            case "notifications":
                system(t("settings.android_notifications"), "android.settings.NOTIFICATION_SETTINGS");
                info(t("settings.altvos_notifications"), on(host.getSystemService(NotificationManager.class).areNotificationsEnabled()));
                system(t("settings.dnd"), "android.settings.ZEN_MODE_SETTINGS");
                system(t("settings.notification_access"), Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS);
                break;
            case "remotes":
                header(t("section.remote"));
                boolean override = PowerMenuService.overrideEnabled(host);
                add(t("settings.home_override"),
                        !override ? t("off")
                                : PowerMenuService.ready() ? t("on") : t("settings.home_override_service"),
                        "toggle:homeOverride");
                add(t("settings.mouse_mode"),
                        !PowerMenuService.ready() ? t("settings.home_override_service")
                                : PowerMenuService.mouseOn() ? t("on") : t("off"),
                        "mouse:toggle");
                boolean switcherOn = PowerMenuService.switcherInterceptEnabled(host);
                add(t("settings.app_switcher"),
                        !switcherOn ? t("off")
                                : PowerMenuService.ready() ? t("on") : t("settings.home_override_service"),
                        "toggle:switcherIntercept");
                system(t("settings.usage_access"),
                        on(AppSwitcherStore.hasUsageAccess(host)),
                        Settings.ACTION_USAGE_ACCESS_SETTINGS);
                add(t("settings.open_switcher"), "", "switcher:open");
                add(t("settings.clear_switcher_cache"), "", "switcher:clear");
                system(t("settings.hdmi_cec"), "vendor");
                system(t("settings.bluetooth"), Settings.ACTION_BLUETOOTH_SETTINGS);
                system(t("settings.hard_keyboard"), Settings.ACTION_HARD_KEYBOARD_SETTINGS);
                boolean hasDevices = false;
                for (int id : InputDevice.getDeviceIds()) {
                    InputDevice device = InputDevice.getDevice(id);
                    if (device != null && !device.isVirtual() && (Build.VERSION.SDK_INT < 29 || device.isExternal())) {
                        if (!hasDevices) { header(t("section.devices")); hasDevices = true; }
                        info(t("settings.device"), device.getName());
                    }
                }
                break;
            case "access":
                system(t("settings.a11y"), Settings.ACTION_ACCESSIBILITY_SETTINGS);
                system(t("settings.captions"), Settings.ACTION_CAPTIONING_SETTINGS);
                system(t("settings.font_size"), "android.settings.FONT_SIZE");
                break;
            case "apps":
                header(t("section.manage"));
                system(t("settings.all_apps"), Settings.ACTION_MANAGE_APPLICATIONS_SETTINGS);
                system(t("settings.default_apps"), Settings.ACTION_MANAGE_DEFAULT_APPS_SETTINGS);
                system(t("settings.home"), Settings.ACTION_HOME_SETTINGS);
                system("altvOS", "app:" + host.getPackageName());
                LauncherActivity.AppEntry[] apps = host.installedApps();
                java.util.Arrays.sort(apps, (a,b) -> a.title.compareToIgnoreCase(b.title));
                if (apps.length > 0) header(t("section.installed"));
                for (LauncherActivity.AppEntry app : apps) {
                    if (app.info != null) add(app.title, "", "app:" + app.packageName);
                }
                break;
            case "network": network(); break;
            case "storage": storage(); break;
            case "system":
                header(t("section.info"));
                add(t("settings.setup"), "altvOS", "setup");
                header(t("section.maintenance"));
                page(t("settings.updates"), "updates");
                system(t("settings.security"), Settings.ACTION_SECURITY_SETTINGS);
                system(t("settings.developer"), Settings.ACTION_APPLICATION_DEVELOPMENT_SETTINGS);
                system(t("settings.slimbox"), "vendor");
                info(t("settings.reset"), t("settings.reset_value"));
                system(t("settings.all_android"), Settings.ACTION_SETTINGS);
                break;
            case "updates":
                add(t("settings.check_updates"), "altvOS", "update");
                add(t("settings.auto_updates"), on(UpdateJob.enabled(host)), "toggle:autoUpdates");
                system(t("settings.system_update"), "android.settings.SYSTEM_UPDATE_SETTINGS");
                break;
        }
    }

    Row[] list(String page) {
        rows.clear();
        try { populate(page); }
        catch (RuntimeException unavailable) {
            add(t("settings.android_settings"), "", Settings.ACTION_SETTINGS);
        }
        return rows.toArray(new Row[0]);
    }

    boolean apply(String action, int direction) {
        try {
            if (action.startsWith("icon:")) { applyIcon(action.substring(5)); return true; }
            if (action.equals("avatar:gallery")) { host.profile.chooseCustom(); return true; }
            if (action.equals("avatar:clear")) { host.profile.clearCustom(); return true; }
            if (action.startsWith("avatar:server:")) {
                int i = Integer.parseInt(action.substring(14));
                String[][] items = host.walls.serverItems();
                if (i >= 0 && i < items.length) {
                    String path = items[i][1];
                    String address = path.startsWith("http") ? path
                            : host.walls.serverUrl() + path;
                    String token = host.walls.serverToken();
                    if (!token.isEmpty())
                        address += (address.contains("?") ? "&" : "?") + "token="
                                + android.net.Uri.encode(token);
                    host.profile.setFromUrl(address);
                }
                return true;
            }
            if (action.equals("theme")) {
                cycleTheme(direction);
                return true;
            }
            if (action.startsWith("wall:")) return host.walls.apply(action.substring(5), direction);
            if (action.equals("saver:minutes")) {
                int[] choices = {1, 3, 5, 10, 15, 30};
                int cur = prefs.getInt("saverMinutes", 5);
                int idx = 2;
                for (int i = 0; i < choices.length; i++) if (choices[i] == cur) idx = i;
                prefs.edit().putInt("saverMinutes",
                        choices[Math.floorMod(idx + (direction < 0 ? -1 : 1), choices.length)]).apply();
                return true;
            }
            if (action.equals("saver:now")) { host.startScreensaver(); return true; }
            if (action.equals("media:permission")) { host.mediaCard().requestPermission(); return true; }
            if (action.equals("speaker:toggle")) { host.toggleSpeaker(); return true; }
            if (action.equals("muse:pair")) { host.museGadget().promptPairing(); return true; }
            if (action.equals("mic:test")) { host.micTest().open(); return true; }
            if (action.equals("mouse:toggle")) {
                // Toggle right here: on tank there is no accessibility
                // settings screen to send the user to. If the service is
                // off, enable it directly; the launcher fallback cursor
                // covers the moment until the service connects.
                if (PowerMenuService.toggleMouse()) return true;
                PowerMenuService.enableSelf(host);
                return host.toggleMouseFallback();
            }
            if (action.equals(Settings.ACTION_ACCESSIBILITY_SETTINGS)) {
                if (PowerMenuService.ready() || PowerMenuService.enableSelf(host))
                    return true;
                Intent target = intent(action);
                if (!available(target)) return false;
                host.startActivity(target);
                return true;
            }
            if (action.startsWith("language:")) {
                Language.choose(action.substring(9), Locale.getDefault());
                prefs.edit().putString("language", Language.preference()).apply();
                return true;
            }
            if (action.equals("update")) {
                host.runOnUiThread(host.updates::check);
            } else if (action.equals("toggle:autoUpdates")) {
                UpdateJob.setEnabled(host, !UpdateJob.enabled(host));
            } else if (action.equals("toggle:homeOverride")) {
                boolean next = !PowerMenuService.overrideEnabled(host);
                PowerMenuService.setOverrideEnabled(host, next);
                if (next && !PowerMenuService.ready()
                        && !PowerMenuService.enableSelf(host)) {
                    Intent target = intent(Settings.ACTION_ACCESSIBILITY_SETTINGS);
                    if (available(target)) host.startActivity(target);
                }
            } else if (action.equals("toggle:switcherIntercept")) {
                boolean next = !PowerMenuService.switcherInterceptEnabled(host);
                PowerMenuService.setSwitcherInterceptEnabled(host, next);
                if (next && !PowerMenuService.ready()) {
                    host.startActivity(intent(Settings.ACTION_ACCESSIBILITY_SETTINGS));
                }
            } else if (action.equals("switcher:open")) {
                host.requestOpenSwitcher("settings", "");
            } else if (action.equals("switcher:clear")) {
                AppSwitcherStore.clearCache(host);
            } else if (action.startsWith("toggle:")) {
                String key = action.substring(7);
                if (key.equals("photo")) host.profile.toggle();
                else if (key.equals("lite")) prefs.edit().putBoolean(key, !lite()).apply();
                else prefs.edit().putBoolean(key, !prefs.getBoolean(key, true)).apply();
            } else if (action.equals("volume")) {
                if (direction == 0) host.startActivity(intent(Settings.ACTION_SOUND_SETTINGS));
                else audio.adjustStreamVolume(AudioManager.STREAM_MUSIC,
                        direction > 0 ? AudioManager.ADJUST_RAISE : AudioManager.ADJUST_LOWER, 0);
            } else if (action.startsWith("timeout:")) {
                return changeTimeout(action);
            } else {
                host.startActivity(intent(action));
            }
            return true;
        } catch (RuntimeException unavailable) { return false; }
    }
}
