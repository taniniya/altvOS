package com.altvos;

import android.app.Activity;
import android.app.ActivityManager;
import android.app.NotificationManager;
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
    private static final String VENDOR = "com.slimbox.tv.settings";
    private static final String[] FLAGS = {"shelf", "glass", "zoom", "clock", "youtube"};

    DeviceSettings(LauncherActivity host) {
        this.host = host;
        prefs = host.getPreferences(Activity.MODE_PRIVATE);
        audio = host.getSystemService(AudioManager.class);
    }

    boolean lite() {
        return prefs.getBoolean("lite", android.os.Build.VERSION.SDK_INT < 26);
    }

    int flags() {
        int bits = 0;
        for (int i = 0; i < FLAGS.length; i++) {
            if (prefs.getBoolean(FLAGS[i], true)) bits |= 1 << i;
        }
        if (lite()) bits = (bits & ~(2 | 4 | 16)) | 512;
        return bits | (host.walls.enabled() ? 32 : 0) | (host.walls.value("dim") << 6);
    }

    private static String on(boolean value) { return value ? "Вкл." : "Выкл."; }
    private void add(String label, String value, String action) {
        rows.add(new Row(label, value == null ? "" : value, action));
    }
    private void info(String label, String value) { add(label, value, ""); }
    private void page(String label, String page) { add(label, "", "page:" + page); }
    private void toggle(String label, String key) {
        add(label, on(prefs.getBoolean(key, true)), "toggle:" + key);
    }
    private void toggleLite() {
        add("Лёгкий режим (lite)", on(lite()), "toggle:lite");
    }

    // On the W2 firmware SlimBOX MainSettings crashes and USER_SETTINGS immediately exits.
    static final boolean W2 = "W2".equalsIgnoreCase(Build.MODEL) && Build.VERSION.SDK_INT == 30;
    private static final String TV = "com.android.tv.settings";
    private static final String ANDROID = "com.android.settings";

    boolean available(Intent target) {
        ResolveInfo result = host.getPackageManager().resolveActivity(target, PackageManager.MATCH_DEFAULT_ONLY);
        return result != null && result.activityInfo != null && result.activityInfo.exported
                && (result.activityInfo.permission == null ||
                host.checkSelfPermission(result.activityInfo.permission) == PackageManager.PERMISSION_GRANTED);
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
        ConnectivityManager cm = host.getSystemService(ConnectivityManager.class);
        Network active = cm.getActiveNetwork();
        NetworkCapabilities caps = cm.getNetworkCapabilities(active);
        String type = caps == null ? "Нет подключения" :
                caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) ? "Ethernet" :
                caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ? "Wi-Fi" :
                caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) ? "VPN" : "Подключено";
        system("Сеть и Интернет", type, Settings.ACTION_WIFI_SETTINGS);
        if (caps != null) {
            info("Доступ в Интернет", caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
                    ? "Есть" : "Не подтверждён");
            if (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) {
                String ssid = host.network();
                if (!ssid.isEmpty()) info("Имя сети", ssid);
            }
            LinkProperties props = cm.getLinkProperties(active);
            if (props != null) {
                for (LinkAddress address : props.getLinkAddresses()) {
                    if (address.getAddress() instanceof java.net.Inet4Address)
                        info("IP-адрес", address.getAddress().getHostAddress());
                }
                for (java.net.InetAddress address : props.getDnsServers()) {
                    if (address instanceof java.net.Inet4Address) info("DNS", address.getHostAddress());
                }
            }
        }
        system("VPN", Settings.ACTION_VPN_SETTINGS);
        system("Беспроводные сети", Settings.ACTION_WIRELESS_SETTINGS);
    }

    private void storage() {
        StatFs fs = new StatFs(Environment.getDataDirectory().getPath());
        info("Внутреннее хранилище", Formatter.formatFileSize(host, fs.getTotalBytes()));
        info("Свободно", Formatter.formatFileSize(host, fs.getAvailableBytes()));
        info("Занято", Formatter.formatFileSize(host, fs.getTotalBytes() - fs.getAvailableBytes()));
        system("Управление хранилищем", Settings.ACTION_INTERNAL_STORAGE_SETTINGS);
        system("Внешние накопители", Settings.ACTION_MEMORY_CARD_SETTINGS);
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
        if (ms == null) return "Неизвестно";
        if (ms < 0 || ms == Integer.MAX_VALUE) return "Без ограничения";
        if (ms < 1000) return ms + " мс";
        if (ms % 60000 != 0) return ms / 1000 + " с";
        return ms % 3600000 == 0 ? ms / 3600000 + " ч" : ms / 60000 + " мин";
    }

    private void sleepRows() {
        Integer screen = timeout(false), sleep = timeout(true);
        system("Заставка", Settings.ACTION_DREAM_SETTINGS);
        String sleepValue = sleep != null && sleep == 0 ? "Без ограничения" : duration(sleep);
        // W2 TvSettings crashes creating DaydreamActivity even though it is exported.
        if (W2) info("Сон устройства", sleepValue);
        else system("Сон устройства", sleepValue, "sleepSettings");
        add("Отключение экрана", duration(screen), "page:interval");
        if (sleep != null && sleep > 0 && screen != null && (screen < 0 || sleep < screen))
            info("Ограничено таймером сна", duration(sleep));
        if (prefs.contains(ORIGINAL) && Settings.System.canWrite(host))
            add("Вернуть интервал экрана", duration(prefs.getInt(ORIGINAL, 0)), "timeout:restore");
    }

    private void intervalRows() {
        Integer screen = timeout(false);
        if (screen != null && Settings.System.canWrite(host)) {
            boolean matched = false;
            for (int minutes : MINUTES) {
                boolean checked = minutes == 0 ? screen < 0 || screen == Integer.MAX_VALUE
                                               : screen == minutes * 60000;
                String label = minutes == 0 ? "Никогда" : minutes < 60 ? minutes + " минут"
                        : minutes == 60 ? "1 час" : minutes / 60 + " часа";
                add(label, checked ? "✓" : "", "timeout:" + minutes);
                matched |= checked;
            }
            if (!matched) info(duration(screen), "✓");
        } else {
            if (!Settings.System.canWrite(host)) system("Разрешить изменение таймера", "write");
            system("Параметры экрана", Settings.ACTION_DISPLAY_SETTINGS);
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
                page("Основные", "general");
                page("Профили и учётные записи", "accounts");
                page("Видео и аудио", "media");
                page("Оформление", "look");
                page("Обои", "wall");
                page("Заставка и сон", "sleep");
                page("Уведомления", "notifications");
                page("Пульты и устройства", "remotes");
                page("Универсальный доступ", "access");
                page("Приложения", "apps");
                page("Сеть", "network");
                page("Хранилище", "storage");
                page("Система", "system");
                break;
            case "general":
                page("Об этом устройстве", "about");
                page("Оформление", "look");
                add("Отключение экрана", duration(timeout(false)), "page:interval");
                system("Язык и регион", Locale.getDefault().getDisplayLanguage(), Settings.ACTION_LOCALE_SETTINGS);
                system("Клавиатура", Settings.ACTION_INPUT_METHOD_SETTINGS);
                system("Дата и время", host.clockText(), Settings.ACTION_DATE_SETTINGS);
                info("Часовой пояс", TimeZone.getDefault().getID());
                system("Конфиденциальность", Settings.ACTION_PRIVACY_SETTINGS);
                system("Безопасность", Settings.ACTION_SECURITY_SETTINGS);
                system("Правовые документы", Settings.ACTION_SHOW_REGULATORY_INFO);
                break;
            case "about":
                info("Производитель", Build.MANUFACTURER);
                info("Модель", Build.MODEL);
                info("Android", Build.VERSION.RELEASE);
                info("Версия API", Integer.toString(Build.VERSION.SDK_INT));
                info("Обновление безопасности", Build.VERSION.SECURITY_PATCH);
                info("Архитектура", Build.SUPPORTED_ABIS[0]);
                ActivityManager.MemoryInfo memory = new ActivityManager.MemoryInfo();
                host.getSystemService(ActivityManager.class).getMemoryInfo(memory);
                info("Оперативная память", Formatter.formatFileSize(host, memory.totalMem));
                info("Доступно ОЗУ", Formatter.formatFileSize(host, memory.availMem));
                try {
                    info("altvOS", host.getPackageManager().getPackageInfo(host.getPackageName(), 0).versionName);
                } catch (PackageManager.NameNotFoundException ignored) { }
                system("Сведения Android", Settings.ACTION_DEVICE_INFO_SETTINGS);
                break;
            case "accounts":
                if (!W2) system("Профили", "android.settings.USER_SETTINGS");
                system("Аккаунты и синхронизация", Settings.ACTION_SYNC_SETTINGS);
                system("Добавить аккаунт", Settings.ACTION_ADD_ACCOUNT);
                break;
            case "wall":
                Wallpapers wall = host.walls;
                add("Обои", on(wall.enabled()), "wall:enabled");
                toggle("Top Shelf", "shelf");
                add("Источник", wall.local() ? "Мои фото" : "Wallhaven", "wall:source");
                add("Выбрать с диска", wall.value("count") + " / 12", "wall:pick");
                if (!wall.local()) add("Категория", WallpaperPolicy.CATEGORIES[wall.value("category")], "wall:category");
                add("Смена обоев", WallpaperPolicy.PERIODS[wall.value("interval")], "wall:interval");
                add("Затемнение", wall.value("dim") * 10 + " %", "wall:dim");
                if (!wall.local() || wall.value("count") > 1) add("Следующие обои", "", "wall:next");
                break;
            case "look":
                toggleLite();
                toggle("Рекомендации Top Shelf", "shelf");
                toggle("Фирменный фон YouTube", "youtube");
                toggle("Стеклянная панель Dock", "glass");
                toggle("Увеличение плиток", "zoom");
                toggle("Часы на главном экране", "clock");
                add("Фото из профиля Android", on(prefs.getBoolean("photo", false)
                        && host.checkSelfPermission(android.Manifest.permission.READ_CONTACTS) == PackageManager.PERMISSION_GRANTED), "toggle:photo");
                system("Разрешения altvOS", "app:" + host.getPackageName());
                break;
            case "media":
                Display.Mode mode = host.getWindowManager().getDefaultDisplay().getMode();
                system("Экран", mode.getPhysicalWidth() + " × " + mode.getPhysicalHeight(), Settings.ACTION_DISPLAY_SETTINGS);
                info("Частота обновления", String.format(Locale.getDefault(), "%.2f Гц", mode.getRefreshRate()));
                info("Поддержка HDR", host.getWindowManager().getDefaultDisplay().getHdrCapabilities()
                        .getSupportedHdrTypes().length > 0 ? "Есть" : "Не заявлена");
                int volume = audio.getStreamVolume(AudioManager.STREAM_MUSIC);
                int max = audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC);
                add("Громкость", volume + " / " + max, audio.isVolumeFixed() ? "" : "volume");
                system("Параметры звука", Settings.ACTION_SOUND_SETTINGS);
                system("Трансляция экрана", Settings.ACTION_CAST_SETTINGS);
                system("Видео и звук SlimBOX", "vendor");
                break;
            case "sleep": sleepRows(); break;
            case "interval": intervalRows(); break;
            case "notifications":
                system("Уведомления Android", "android.settings.NOTIFICATION_SETTINGS");
                info("Уведомления altvOS", on(host.getSystemService(NotificationManager.class).areNotificationsEnabled()));
                system("Не беспокоить", "android.settings.ZEN_MODE_SETTINGS");
                system("Доступ к уведомлениям", Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS);
                page("Приложения", "apps");
                break;
            case "remotes":
                system("Bluetooth и сопряжение", Settings.ACTION_BLUETOOTH_SETTINGS);
                system("Физическая клавиатура", Settings.ACTION_HARD_KEYBOARD_SETTINGS);
                system("Устройства и HDMI-CEC", "vendor");
                for (int id : InputDevice.getDeviceIds()) {
                    InputDevice device = InputDevice.getDevice(id);
                    if (device != null && !device.isVirtual() && (Build.VERSION.SDK_INT < 29 || device.isExternal()))
                        info("Устройство", device.getName());
                }
                break;
            case "access":
                system("Специальные возможности", Settings.ACTION_ACCESSIBILITY_SETTINGS);
                system("Субтитры", Settings.ACTION_CAPTIONING_SETTINGS);
                system("Размер текста", "android.settings.FONT_SIZE");
                break;
            case "apps":
                system("Все приложения Android", Settings.ACTION_MANAGE_APPLICATIONS_SETTINGS);
                system("Приложения по умолчанию", Settings.ACTION_MANAGE_DEFAULT_APPS_SETTINGS);
                system("Домашний экран", Settings.ACTION_HOME_SETTINGS);
                system("altvOS", "app:" + host.getPackageName());
                LauncherActivity.AppEntry[] apps = host.installedApps();
                java.util.Arrays.sort(apps, (a,b) -> a.title.compareToIgnoreCase(b.title));
                for (LauncherActivity.AppEntry app : apps) {
                    if (app.info != null) add(app.title, "", "app:" + app.packageName);
                }
                break;
            case "network": network(); break;
            case "storage": storage(); break;
            case "system":
                page("Об этом устройстве", "about");
                add("Мастер первоначальной настройки", "altvOS", "setup");
                add("Проверить обновления", "altvOS", "update");
                add("Автопроверка обновлений altvOS", on(UpdateJob.enabled(host)), "toggle:autoUpdates");
                system("Обновление системы", "android.settings.SYSTEM_UPDATE_SETTINGS");
                system("Безопасность", Settings.ACTION_SECURITY_SETTINGS);
                system("Настройки SlimBOX", "vendor");
                system("Параметры разработчика", Settings.ACTION_APPLICATION_DEVELOPMENT_SETTINGS);
                info("Перезагрузка и сброс", "В меню Android");
                break;
        }
        if (!page.equals("root") && !page.equals("interval"))
            system("Все настройки Android", Settings.ACTION_SETTINGS);
    }

    Row[] list(String page) {
        rows.clear();
        try { populate(page); }
        catch (RuntimeException unavailable) {
            add("Настройки Android", "", Settings.ACTION_SETTINGS);
        }
        return rows.toArray(new Row[0]);
    }

    boolean apply(String action, int direction) {
        try {
            if (action.startsWith("wall:")) return host.walls.apply(action.substring(5), direction);
            if (action.equals("update")) {
                host.runOnUiThread(host.updates::check);
            } else if (action.equals("toggle:autoUpdates")) {
                UpdateJob.setEnabled(host, !UpdateJob.enabled(host));
            } else if (action.startsWith("toggle:")) {
                String key = action.substring(7);
                if (key.equals("photo")) {
                    boolean granted = host.checkSelfPermission(android.Manifest.permission.READ_CONTACTS)
                            == PackageManager.PERMISSION_GRANTED;
                    prefs.edit().putBoolean(key, !granted || !prefs.getBoolean(key, false)).apply();
                    if (!granted) host.requestPhoto();
                } else if (key.equals("lite")) {
                    prefs.edit().putBoolean(key, !lite()).apply();
                } else prefs.edit().putBoolean(key, !prefs.getBoolean(key, true)).apply();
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
