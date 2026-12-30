package com.altvos;

import android.app.ActivityOptions;
import android.app.NativeActivity;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.IntentFilter;
import android.net.ConnectivityManager;
import android.net.NetworkCapabilities;
import android.text.format.DateFormat;
import java.util.Date;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.drawable.Drawable;
import android.provider.Settings;

import java.util.LinkedHashMap;
import java.util.Map;

public final class LauncherActivity extends NativeActivity {


    private SetupAssistant setup;
    ProfilePhoto profile;

    public int setupAction(int command) {
        if (command >= 0) {
            setup.state = SetupFlow.WAITING;
            runOnUiThread(() -> setup.action(command));
        }
        return setup.state;
    }

    public String text(String key) { return Language.t(key); }
    public boolean rtl() { return Language.rtl(); }
    public String languageCode() { return Language.current(); }
    public int languageIndex() { return Language.indexOf(Language.preference()); }
    public String[] languageChoices() {
        String[] labels = new String[Language.CODES.length + 1];
        for (int i = 0; i < labels.length; i++) labels[i] = Language.labelAt(i);
        return labels;
    }
    public void previewLanguage(int index) {
        Language.choose(Language.codeAt(index), java.util.Locale.getDefault());
        saveLanguage();
    }
    public void saveLanguage() {
        getPreferences(MODE_PRIVATE).edit().putString("language", Language.preference()).apply();
    }
    public String settingsTitle(String page) {
        if (page == null || page.equals("root")) return Language.t("settings");
        if (page.equals("interval")) return Language.t("settings.screen_off");
        if (page.equals("language")) return Language.t("settings.language");
        if (page.equals("usericon")) return Language.t("settings.user_icon");
        if (page.equals("wall")) return Language.t("settings.screensaver_wall");
        if (page.equals("updates")) return Language.t("settings.updates");
        String key = "settings." + page;
        String title = Language.t(key);
        return title.equals(key) ? Language.t("settings") : title;
    }

    final UpdateCenter updates = new UpdateCenter(this);
    Wallpapers walls;
    BrandBackdrops brands;
    public int wallpaperFrame(int current, int w, int h, int art, int soft) {
        return walls.frame(current, w, h, art, soft);
    }
    public int wallpaperChanged() {
        int wall = walls.changed.getAndSet(false) ? 2 : walls.needsFrame() ? 1 : 0;
        if (brands != null && brands.changed.getAndSet(false)) return Math.max(wall, 1);
        return wall;
    }
    // Single JNI call for the 5 s launcher tick (replaces 4 separate calls).
    // Bit 0: wall==1, Bit 1: wall==2, Bit 2: photoChanged, Bit 3: switcherOpen, Bit 4: renameActive.
    public int pollTickStatus() {
        int bits = 0;
        int wall = wallpaperChanged();
        if (wall == 1) bits |= 1;
        else if (wall == 2) bits |= 2;
        if (profile != null && profile.changed()) bits |= 4;
        String req = pendingSwitcherRequest;
        if (req != null && !req.isEmpty()) bits |= 8;
        if (renameOpen || renamePending) bits |= 16;
        return bits;
    }
    public boolean hasBrandBackdrop(String pkg) {
        return brands != null && brands.hasBackdrop(pkg);
    }
    public String[] brandBackdropPackages() {
        return brands == null ? new String[0] : brands.availablePackages();
    }
    public int brandFrame(String pkg, int current, int w, int h, int art, int soft) {
        return brands == null ? 0 : brands.frame(pkg, current, w, h, art, soft);
    }
    private DeviceSettings deviceSettings;

    DeviceSettings settings() {
        if (deviceSettings == null) deviceSettings = new DeviceSettings(this);
        return deviceSettings;
    }

    private final QuickControls quick = new QuickControls(this);

    public DeviceSettings.Row[] settingsRows(String page) {
        if (page.startsWith("panel") || page.startsWith("quick"))
            return quick.rows(Integer.parseInt(page.substring(5)), settings(), page.startsWith("panel"));
        return settings().list(page);
    }

    public void enterWifi() { quick.enterWifi(); }

    /** True for user-installed apps that the system uninstaller can remove. */
    public boolean canUninstall(String pkg) {
        if (pkg == null || pkg.isEmpty() || pkg.equals(getPackageName())) return false;
        try {
            android.content.pm.ApplicationInfo info =
                    getPackageManager().getApplicationInfo(pkg, 0);
            return (info.flags & android.content.pm.ApplicationInfo.FLAG_SYSTEM) == 0;
        } catch (Exception e) {
            return false;
        }
    }

    /** Opens the standard system uninstall confirmation dialog. */
    public boolean uninstallApp(String pkg) {
        if (!canUninstall(pkg)) return false;
        try {
            Intent intent = new Intent(Intent.ACTION_DELETE,
                    android.net.Uri.parse("package:" + pkg));
            startActivity(intent);
            return true;
        } catch (Exception e) {
            return false;
        }
    }

    @Override public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        if (request == SetupAssistant.REQUEST) setup.result();
        if (request == QuickControls.WIFI_PERMISSION) quick.afterPermission();
        if (request == MicTest.REQUEST_MIC && micTest != null)
            micTest.onPermission(results.length > 0
                    && results[0] == PackageManager.PERMISSION_GRANTED);
        if (request == Assistant.REQUEST_MIC && assistant != null && assistant.isOpen()
                && results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED)
            assistant.startListening();
        if ((request == MuseGadget.REQUEST_BLE || request == MuseGadget.REQUEST_MIC_CALL)
                && museGadget != null)
            museGadget.onPermissionResult(request, results);
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == Wallpapers.PICK && result == RESULT_OK && data != null) walls.result(data);
        if (request == SetupAssistant.REQUEST) setup.result();
        if (request == ProfilePhoto.CHOOSE) profile.selected(result, data);
        if (request == ProfilePhoto.CHOOSE_CUSTOM) profile.selectedCustom(result, data);
        updates.result(request, result);
        if (request == QuickControls.ADD) quick.result(result, data);
    }
    public boolean settingsApply(String action, int direction) { return action.startsWith("q:") ? quick.apply(action.substring(2)) : settings().apply(action, direction); }
    public int settingsFlags() { return settings().flags(); }
    public String settingsCaption(String page) { return settings().caption(page); }

    private android.media.AudioTrack clickTrack;
    private long lastClickAt;
    /** Short カチッ tick on cursor/focus movement (settings: カーソル音). */
    public void playCursorClick() {
        try {
            if (!getPreferences(MODE_PRIVATE).getBoolean("cursorSound", true)) return;
            android.media.AudioManager audio =
                    getSystemService(android.media.AudioManager.class);
            if (audio == null
                    || audio.getRingerMode() != android.media.AudioManager.RINGER_MODE_NORMAL)
                return;
            android.app.NotificationManager nm =
                    getSystemService(android.app.NotificationManager.class);
            if (nm != null && nm.getCurrentInterruptionFilter()
                    != android.app.NotificationManager.INTERRUPTION_FILTER_ALL) return;
            long now = android.os.SystemClock.uptimeMillis();
            if (now - lastClickAt < 45) return;
            lastClickAt = now;
            if (clickTrack == null) {
                int rate = 44100, frames = rate * 35 / 1000;
                short[] pcm = new short[frames];
                for (int i = 0; i < frames; i++) {
                    double t = (double) i / rate;
                    double env = Math.exp(-t * 160);
                    pcm[i] = (short) (Math.sin(2 * Math.PI * 2100 * t) * env * 9000
                            + Math.sin(2 * Math.PI * 3400 * t) * env * 3500);
                }
                clickTrack = new android.media.AudioTrack.Builder()
                        .setAudioAttributes(new android.media.AudioAttributes.Builder()
                                .setUsage(android.media.AudioAttributes.USAGE_ASSISTANCE_SONIFICATION)
                                .setContentType(android.media.AudioAttributes.CONTENT_TYPE_SONIFICATION)
                                .build())
                        .setAudioFormat(new android.media.AudioFormat.Builder()
                                .setSampleRate(rate)
                                .setEncoding(android.media.AudioFormat.ENCODING_PCM_16BIT)
                                .setChannelMask(android.media.AudioFormat.CHANNEL_OUT_MONO)
                                .build())
                        .setBufferSizeInBytes(pcm.length * 2)
                        .setTransferMode(android.media.AudioTrack.MODE_STATIC)
                        .build();
                clickTrack.write(pcm, 0, pcm.length);
            }
            clickTrack.stop();
            clickTrack.reloadStaticData();
            clickTrack.play();
        } catch (RuntimeException ignored) { }
    }

    static final class AppEntry {
        final String packageName;
        final String activityName;
        final String category;
        final String title;
        final ActivityInfo info;
        final long revision;

        AppEntry() {
            packageName = "com.altvos.settings";
            title = Language.t("settings");
            activityName = category = "";
            info = null;
            revision = 0;
        }

        AppEntry(ActivityInfo activity, String category, String title) {
            packageName = activity.packageName;
            activityName = activity.name;
            this.category = category;
            this.title = title;
            this.info = activity;
            revision = new java.io.File(activity.applicationInfo.sourceDir).lastModified();
        }
    }

    // Resolve labels and query both intent categories while NativeActivity
    // loads the renderer. Only the first catalogue may consume this snapshot.
    private volatile java.util.concurrent.FutureTask<AppEntry[]> firstCatalogue;

    public AppEntry[] installedApps() {
        java.util.concurrent.FutureTask<AppEntry[]> first = firstCatalogue;
        if (first != null) {
            firstCatalogue = null;
            try {
                AppEntry[] cached = first.get();
                String settingsTitle = Language.t("settings");
                for (int i = 0; i < cached.length; i++) {
                    if ("com.altvos.settings".equals(cached[i].packageName)
                            && !settingsTitle.equals(cached[i].title)) {
                        cached[i] = new AppEntry();
                        break;
                    }
                }
                return cached;
            } catch (InterruptedException stopped) {
                Thread.currentThread().interrupt();
            } catch (java.util.concurrent.ExecutionException failed) {
                // Retry a transient PackageManager failure on the normal path.
            }
        }
        return queryApps();
    }

    private AppEntry[] queryApps() {
        PackageManager manager = getPackageManager();
        Map<String, AppEntry> apps = new LinkedHashMap<>();
        collectApps(manager, Intent.CATEGORY_LEANBACK_LAUNCHER, apps);
        collectApps(manager, Intent.CATEGORY_LAUNCHER, apps);
        apps.put("com.altvos.settings", new AppEntry());
        AppEntry[] list = apps.values().toArray(new AppEntry[0]);
        if (brands != null) brands.syncInstalled(list);
        return list;
    }

    private void collectApps(PackageManager manager, String category, Map<String, AppEntry> apps) {
        Intent filter = new Intent(Intent.ACTION_MAIN).addCategory(category);
        for (ResolveInfo resolved : manager.queryIntentActivities(filter, 0)) {
            ActivityInfo activity = resolved.activityInfo;
            if (activity == null || !activity.exported || !activity.enabled
                    || getPackageName().equals(activity.packageName) || apps.containsKey(activity.packageName)) {
                continue;
            }
            if (activity.permission != null
                    && manager.checkPermission(activity.permission, getPackageName()) != PackageManager.PERMISSION_GRANTED) {
                continue;
            }

            CharSequence label = resolved.loadLabel(manager);
            String title = label == null ? activity.packageName : label.toString();
            apps.put(activity.packageName, new AppEntry(activity, category, title));
        }
    }

    public int[] loadIcon(AppEntry entry, int size) {
        try {
            PackageManager manager = getPackageManager();
            ActivityInfo info = entry.info;
            Drawable icon = info.loadBanner(manager);
            if (icon == null) icon = info.applicationInfo.loadBanner(manager);
            if (icon == null) icon = info.loadIcon(manager);
            return readIcon(icon, size);
        } catch (RuntimeException unavailable) {
            return new int[0];
        }
    }

    private static int[] readIcon(Drawable icon, int size) {
        if (icon == null) {
            return new int[0];
        }
        boolean wide = icon.getIntrinsicWidth() > 1.4 * icon.getIntrinsicHeight();
        int height = wide ? size * 9 / 8 : size;
        int width = wide ? height * 5 / 3 : size;
        Bitmap bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
        int inset = wide ? (width - size * 2) / 2 : 0;
        icon.setBounds(inset, 0, width - inset, height);
        icon.draw(new Canvas(bitmap));
        int[] pixels = new int[width * height];
        bitmap.getPixels(pixels, 0, width, 0, 0, width, height);
        bitmap.recycle();
        return pixels;
    }

    // ---- altvOS fork features (recent / screensaver / Muse / media / speaker) ----
    private Assistant assistant;
    private MuseGadget museGadget;

    synchronized MuseGadget museGadget() {
        if (museGadget == null) museGadget = new MuseGadget(this);
        return museGadget;
    }
    private MediaCard mediaCard;
    private Speaker speaker;
    private MicTest micTest;
    private volatile boolean saverOn;
    private volatile long lastTouch = System.currentTimeMillis();

    synchronized Assistant assistant() {
        if (assistant == null) assistant = new Assistant(this);
        return assistant;
    }
    synchronized MediaCard mediaCard() {
        if (mediaCard == null) mediaCard = new MediaCard(this);
        return mediaCard;
    }
    synchronized Speaker speaker() {
        if (speaker == null) speaker = new Speaker(this);
        return speaker;
    }
    synchronized MicTest micTest() {
        if (micTest == null) micTest = new MicTest(this);
        return micTest;
    }
    public void startScreensaver() { saverOn = true; }
    public String toggleSpeaker() { return speaker().toggle(); }

    private void recordRecent(String pkg) {
        if (pkg == null || pkg.equals(getPackageName()) || pkg.equals("com.altvos.settings")) return;
        android.content.SharedPreferences prefs = getPreferences(MODE_PRIVATE);
        java.util.ArrayList<String> list = new java.util.ArrayList<>();
        list.add(pkg);
        for (String s : prefs.getString("recentApps", "").split("\n"))
            if (!s.isEmpty() && !s.equals(pkg) && list.size() < 6) list.add(s);
        prefs.edit().putString("recentApps", String.join("\n", list)).apply();
    }
    public String recentApps() {
        return getPreferences(MODE_PRIVATE).getString("recentApps", "");
    }

    private static String clean(String s) {
        return s == null ? "" : s.replace('\t', ' ').replace('\n', ' ');
    }
    // Polled by Rust: tab-separated feature state for Slint overlays.
    public String featureState() {
        android.content.SharedPreferences prefs = getPreferences(MODE_PRIVATE);
        int saverMin = prefs.getInt("saverMinutes", 5);
        boolean saverEnabled = prefs.getBoolean("saver", true);
        if (saverEnabled && !saverOn && saverMin > 0
                && System.currentTimeMillis() - lastTouch > saverMin * 60000L
                && !(assistant != null && assistant.isOpen())) {
            saverOn = true;
        }
        Assistant a = assistant;
        MediaCard m = mediaCard();
        StringBuilder b = new StringBuilder();
        b.append(a != null && a.isOpen() ? 1 : 0).append('\t')
         .append(clean(a == null ? "" : a.userText())).append('\t')
         .append(clean(a == null ? "" : a.replyText())).append('\t')
         .append(a != null && a.listening() ? 1 : 0).append('\t')
         .append(m.hasSession() ? 1 : 0).append('\t')
         .append(clean(m.title())).append('\t')
         .append(clean(m.artist())).append('\t')
         .append(m.playing() ? 1 : 0).append('\t')
         .append(saverOn ? 1 : 0).append('\t')
         .append(clean(speaker == null ? "" : speaker.status())).append('\t')
         .append(micTest != null && micTest.isOpen() ? 1 : 0).append('\t')
         .append(micTest == null ? 0 : Math.round(micTest.level() * 1000)).append('\t')
         .append(micTest == null ? 0 : Math.round(micTest.peak() * 1000)).append('\t')
         .append(clean(micTest == null ? "" : micTest.status())).append('\t')
         .append(clean(a == null ? "idle" : a.phase())).append('\t')
         .append(a == null ? 0 : Math.round(a.level() * 1000));
        return b.toString();
    }
    public int[] mediaArt() { return mediaCard().artPixels(); }
    public void featureAction(String action) {
        lastTouch = System.currentTimeMillis();
        switch (action) {
            case "muse-open": assistant().open(); break;
            case "muse-close": assistant().close(); break;
            case "muse-listen": assistant().startListening(); break;
            case "muse-type": assistant().promptText(); break;
            case "media-toggle": mediaCard().toggle(); break;
            case "media-next": mediaCard().next(); break;
            case "media-prev": mediaCard().prev(); break;
            case "saver-off": saverOn = false; break;
            case "speaker-toggle": speaker().toggle(); break;
            case "mic-test": micTest().open(); break;
            case "mic-close": if (micTest != null) micTest.close(); break;
            case "mic-muse":
                if (micTest != null) micTest.close();
                assistant().open();
                assistant().startListening();
                break;
            default: break;
        }
    }

    private MouseMode mouse;

    private MouseMode mouse() {
        if (mouse == null) {
            mouse = new MouseMode(this, new MouseMode.Host() {
                @Override public void attachCursor(android.view.View cursor, int x, int y) {
                    if (cursor.getParent() == null) {
                        addContentView(cursor, new android.widget.FrameLayout.LayoutParams(
                                android.view.ViewGroup.LayoutParams.WRAP_CONTENT,
                                android.view.ViewGroup.LayoutParams.WRAP_CONTENT));
                    }
                    cursor.setX(x); cursor.setY(y);
                    cursor.bringToFront();
                }
                @Override public void moveCursor(android.view.View cursor, int x, int y) {
                    cursor.setX(x); cursor.setY(y);
                }
                @Override public void detachCursor(android.view.View cursor) {
                    if (cursor.getParent() instanceof android.view.ViewGroup)
                        ((android.view.ViewGroup) cursor.getParent()).removeView(cursor);
                }
                @Override public void click(int x, int y, boolean longPress) {
                    long now = android.os.SystemClock.uptimeMillis();
                    dispatchTouchEvent(android.view.MotionEvent.obtain(now, now,
                            android.view.MotionEvent.ACTION_DOWN, x, y, 0));
                    Runnable up = () -> dispatchTouchEvent(android.view.MotionEvent.obtain(
                            now, android.os.SystemClock.uptimeMillis(),
                            android.view.MotionEvent.ACTION_UP, x, y, 0));
                    if (longPress) new android.os.Handler(android.os.Looper.getMainLooper())
                            .postDelayed(up, 550);
                    else up.run();
                }
                @Override public void scroll(int x, int y, int dx, int dy) {
                    long downAt = android.os.SystemClock.uptimeMillis();
                    dispatchTouchEvent(android.view.MotionEvent.obtain(downAt, downAt,
                            android.view.MotionEvent.ACTION_DOWN, x, y, 0));
                    android.os.Handler handler =
                            new android.os.Handler(android.os.Looper.getMainLooper());
                    int steps = 12;
                    for (int i = 1; i <= steps; i++) {
                        final int step = i;
                        handler.postDelayed(() -> dispatchTouchEvent(
                                android.view.MotionEvent.obtain(downAt,
                                        android.os.SystemClock.uptimeMillis(),
                                        step == steps
                                                ? android.view.MotionEvent.ACTION_UP
                                                : android.view.MotionEvent.ACTION_MOVE,
                                        x + dx * step / steps, y + dy * step / steps, 0)),
                                step * 25L);
                    }
                }
                @Override public int[] screenSize() {
                    android.view.View decor = getWindow().getDecorView();
                    if (decor.getWidth() > 0)
                        return new int[]{decor.getWidth(), decor.getHeight()};
                    return MouseMode.realScreenSize(LauncherActivity.this);
                }
            });
        }
        return mouse;
    }

    /** Settings-row toggle when the accessibility service is not up yet. */
    public boolean toggleMouseFallback() {
        mouse().toggle();
        return true;
    }

    @Override public boolean dispatchKeyEvent(android.view.KeyEvent event) {
        lastTouch = System.currentTimeMillis();
        if (saverOn && event.getAction() == android.view.KeyEvent.ACTION_DOWN) {
            saverOn = false;
            return true;
        }
        // Mic+OK toggles mouse mode; mic alone does nothing. When the
        // accessibility service is connected it intercepts keys first and
        // provides the system-wide cursor, so this is the fallback path.
        if (PowerMenuService.ready()) {
            if (mouse != null && mouse.isOn()) mouse.setOn(false);
        } else if (mouse().onKeyEvent(event)) return true;
        return super.dispatchKeyEvent(event);
    }
    @Override public boolean dispatchTouchEvent(android.view.MotionEvent event) {
        lastTouch = System.currentTimeMillis();
        if (saverOn && event.getAction() == android.view.MotionEvent.ACTION_DOWN) {
            saverOn = false;
            return true;
        }
        return super.dispatchTouchEvent(event);
    }

    public boolean openApp(String packageName, String activityName, String category) {
        return openAppInternal(packageName, activityName, category, false);
    }

    public boolean openAppFromSwitcher(String packageName, String activityName, String category) {
        return openAppInternal(packageName, activityName, category, true);
    }

    private boolean openAppInternal(
            String packageName,
            String activityName,
            String category,
            boolean fromSwitcher) {
        mainHandler.removeCallbacks(markHomeActiveTask);
        if (brands != null) brands.cacheForReturn(packageName);
        AppSwitcherStore.recordLaunch(this, packageName, fromSwitcher);
        Intent intent = new Intent(Intent.ACTION_MAIN)
                .setClassName(packageName, activityName)
                .addCategory(category)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED);
        try {
            ActivityOptions transition = ActivityOptions.makeCustomAnimation(
                    this, R.anim.app_enter, R.anim.launcher_hold);
            getApplicationContext().startActivity(intent, transition.toBundle());
            recordRecent(packageName);
            return true;
        } catch (ActivityNotFoundException | SecurityException unavailable) {
            return false;
        }
    }

    public String clockText() {
        return DateFormat.getTimeFormat(this).format(new Date());
    }

    public String network() {
        try {
            android.net.wifi.WifiManager wifi = getApplicationContext()
                    .getSystemService(android.net.wifi.WifiManager.class);
            if (wifi == null || !wifi.isWifiEnabled()) return "";
            String name = wifi.getConnectionInfo().getSSID();
            if (name == null || "<unknown ssid>".equals(name)) return "";
            return name.replace("\"", "");
        } catch (RuntimeException unavailable) { return ""; }
    }

    private final java.util.concurrent.atomic.AtomicBoolean entrance = new java.util.concurrent.atomic.AtomicBoolean(true);
    private final BroadcastReceiver sleepReceiver = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) {
            entrance.set(true);
        }
    };

    @Override protected void onCreate(android.os.Bundle state) {
        // The launcher canvas has no editor. Text entry uses separate dialog windows.
        getWindow().addFlags(android.view.WindowManager.LayoutParams.FLAG_ALT_FOCUSABLE_IM);
        Language.load(getPreferences(MODE_PRIVATE).getString("language", Language.AUTO), java.util.Locale.getDefault());
        walls = new Wallpapers(this);
        brands = new BrandBackdrops(this);
        profile = new ProfilePhoto(this);
        setup = new SetupAssistant(this);
        firstCatalogue = new java.util.concurrent.FutureTask<>(this::queryApps);
        new Thread(firstCatalogue, "altvos-catalogue").start();
        super.onCreate(state);
        // Load any saved Muse pairing and connect the gadget link early.
        museGadget();
        IntentFilter filter = new IntentFilter(Intent.ACTION_SCREEN_OFF);
        filter.addAction(Intent.ACTION_DREAMING_STARTED);
        registerReceiver(sleepReceiver, filter);
        AppSwitcherStore.refreshUsageStatsAsync(this, true);
        handleSwitcherIntent(getIntent());
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handleSwitcherIntent(intent);
    }

    private final android.os.Handler mainHandler =
            new android.os.Handler(android.os.Looper.getMainLooper());
    private volatile boolean activityResumed = false;
    private volatile String pendingSwitcherRequest = "";
    private volatile boolean switcherActive = false;
    private long lastSwitcherRequestUptimeMs = 0L;
    private final Runnable markHomeActiveTask = () -> {
        if (!switcherActive && hasWindowFocus()
                && (pendingSwitcherRequest == null || pendingSwitcherRequest.isEmpty())) {
            PowerMenuService.noteHomeInteraction();
            AppSwitcherStore.recordHomeActive(this);
        }
    };

    public void setSwitcherActive(boolean active) {
        switcherActive = active;
        if (active) {
            mainHandler.removeCallbacks(markHomeActiveTask);
        }
    }

    public void noteHomeActive() {
        PowerMenuService.noteHomeInteraction();
        AppSwitcherStore.recordHomeActive(this);
    }

    boolean requestOpenSwitcher(String trigger, String fromPackage) {
        mainHandler.removeCallbacks(markHomeActiveTask);
        String safeTrigger = (trigger == null || trigger.isEmpty()) ? "intent" : trigger;
        long now = android.os.SystemClock.uptimeMillis();
        if (AppSwitcherPolicy.shouldIgnoreDuplicateSwitcherRequest(
                safeTrigger, switcherActive, lastSwitcherRequestUptimeMs, now)) {
            return false;
        }
        lastSwitcherRequestUptimeMs = now;
        String safeFrom = fromPackage == null ? "" : fromPackage;
        pendingSwitcherRequest = safeTrigger + "\t" + safeFrom;
        return true;
    }

    public String takeSwitcherOpen() {
        String req = pendingSwitcherRequest;
        if (req == null || req.isEmpty()) return "";
        pendingSwitcherRequest = "";
        return req;
    }

    public String[] switcherRecentPackages() {
        java.util.List<String> list = AppSwitcherStore.queryRecentEntries(this, 16);
        return list.toArray(new String[0]);
    }

    public int switcherPreviewRevision() {
        return AppSwitcherStore.previewRevision();
    }

    public String switcherLastUpdatedPreview() {
        return AppSwitcherStore.lastUpdatedPreviewPackage();
    }

    public int loadSwitcherPreview(String pkg, int width, int height, java.nio.ByteBuffer out) {
        return AppSwitcherStore.copyPreviewRgb565(this, brands, pkg, width, height, out);
    }

    public void saveHomeSnapshot(int width, int height, byte[] rgb565) {
        AppSwitcherStore.saveHomeSnapshotRgb565(this, width, height, rgb565);
    }

    public void dismissSwitcherApp(String pkg) {
        AppSwitcherStore.dismiss(this, pkg);
    }

    private void handleSwitcherIntent(Intent intent) {
        if (intent == null || !AppSwitcherPolicy.ACTION_OPEN_APP_SWITCHER.equals(intent.getAction())) {
            return;
        }
        String trigger = intent.getStringExtra(AppSwitcherPolicy.EXTRA_TRIGGER);
        boolean hasFromExtra = intent.hasExtra(AppSwitcherPolicy.EXTRA_FROM_PACKAGE);
        String explicitFrom = intent.getStringExtra(AppSwitcherPolicy.EXTRA_FROM_PACKAGE);
        boolean usageGranted = AppSwitcherStore.hasUsageAccess(this);
        java.util.List<String> recent = AppSwitcherStore.queryRecentEntries(this, 10);
        String fromPackage = AppSwitcherPolicy.resolveIntentFromPackage(
                getPackageName(),
                hasFromExtra,
                explicitFrom,
                activityResumed,
                recent,
                PowerMenuService.lastForegroundApp());
        boolean queued = requestOpenSwitcher(trigger, fromPackage);
        if (queued && fromPackage.isEmpty()) {
            AppSwitcherStore.recordHomeActive(this);
            recent = AppSwitcherStore.queryRecentEntries(this, 10);
        }
        StringBuilder cached = new StringBuilder();
        for (int i = 0; i < recent.size(); i++) {
            String entry = recent.get(i);
            boolean isHome = AppSwitcherPolicy.HOME_KEY.equals(entry);
            java.io.File preview = AppSwitcherStore.previewFile(
                    this, isHome ? AppSwitcherPolicy.HOME_TOKEN : entry);
            if (i > 0) cached.append(',');
            cached.append(isHome ? "HOME" : entry)
                    .append(preview != null && preview.isFile() ? "[img]" : "[none]");
        }
        android.util.Log.i(AppSwitcherStore.TAG, "LauncherActivity switcher_open trigger="
                + (trigger == null ? "intent" : trigger)
                + " from=" + fromPackage
                + " queued=" + queued
                + " usageAccess=" + usageGranted
                + " recent=" + cached);
    }

    public boolean takeEntrance() {
        return getSystemService(android.os.PowerManager.class).isInteractive()
                && entrance.getAndSet(false);
    }

    public String dateText() {
        return new java.text.SimpleDateFormat("d MMMM", Language.locale()).format(new Date());
    }

    public String connection() {
        ConnectivityManager manager = getSystemService(ConnectivityManager.class);
        NetworkCapabilities caps = manager.getNetworkCapabilities(manager.getActiveNetwork());
        if (caps == null) return Language.t("no_network");
        if (caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) return "Ethernet";
        String ssid = network();
        return ssid.isEmpty() ? Language.t("online") : ssid;
    }

    public boolean hasParentalControls() {
        return new Intent("android.settings.PARENTAL_CONTROLS").resolveActivity(getPackageManager()) != null;
    }

    public boolean control(int index) {
        try {
            switch (index) {
                case 2: return settings().apply(DeviceSettings.W2 ? Settings.ACTION_SYNC_SETTINGS : "android.settings.USER_SETTINGS", 0);
                case 3:
                    if (!PowerMenuService.showMenu()) {
                        runOnUiThread(() -> new android.app.AlertDialog.Builder(this)
                                .setTitle(Language.t("power.title"))
                                .setMessage(Language.t("power.message"))
                                .setNegativeButton(Language.t("dialog.cancel"), null)
                                .setPositiveButton(Language.t("power.open"), (dialog, button) ->
                                        settings().apply(Settings.ACTION_ACCESSIBILITY_SETTINGS, 0))
                                .show());
                    }
                    return true;
                case 4: return settings().apply(Settings.ACTION_WIFI_SETTINGS, 0);
                case 5: return settings().apply("android.settings.ZEN_MODE_SETTINGS", 0);
                case 6: return settings().apply(Settings.ACTION_SOUND_SETTINGS, 0);
                case 8: return settings().apply(Settings.ACTION_BLUETOOTH_SETTINGS, 0);
                case 9: return settings().apply(Settings.ACTION_ACCESSIBILITY_SETTINGS, 0);
                case 10: return settings().apply(hasParentalControls() ?
                        "android.settings.PARENTAL_CONTROLS" : Settings.ACTION_SECURITY_SETTINGS, 0);
                case 11:
                    Intent search = new Intent(android.app.SearchManager.INTENT_ACTION_GLOBAL_SEARCH);
                    if (DeviceSettings.W2) {
                        Intent alternative = new Intent(search).setPackage("com.ugoos.suggestions");
                        if (alternative.resolveActivity(getPackageManager()) != null) search = alternative;
                    }
                    startActivity(search);
                    return true;
                default: return false;
            }
        } catch (RuntimeException unavailable) { return false; }
    }

    public int[] profilePhoto() {
        return profile.pixels();
    }

    public boolean photoChanged() {
        return profile.changed();
    }

    public String order() {
        return getPreferences(MODE_PRIVATE).getString("order", "");
    }

    public void saveOrder(String value) {
        if (!order().equals(value)) getPreferences(MODE_PRIVATE).edit().putString("order", value).apply();
    }

    private volatile long renameFolderId = -1;
    private volatile String renamedFolderName = "";
    private volatile boolean renamePending = false;
    private volatile boolean renameOpen = false;

    public void promptRenameFolder(long folderId, String currentName) {
        renameOpen = true;
        runOnUiThread(() -> {
            if (isFinishing() || isDestroyed()) {
                renameOpen = false;
                return;
            }
            android.widget.EditText text = new android.widget.EditText(this);
            text.setInputType(android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
            text.setSaveEnabled(false);
            text.setSingleLine(true);
            text.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_DONE);
            if (currentName != null) {
                text.setText(currentName);
                text.selectAll();
            }
            Runnable hideKeyboard = () -> {
                if (text.getWindowToken() != null) {
                    android.view.inputmethod.InputMethodManager imm =
                            getSystemService(android.view.inputmethod.InputMethodManager.class);
                    if (imm != null) imm.hideSoftInputFromWindow(text.getWindowToken(), 0);
                }
            };
            android.app.AlertDialog dialog = new android.app.AlertDialog.Builder(this)
                    .setTitle(Language.t("menu.rename_folder"))
                    .setView(text)
                    .setNegativeButton(Language.t("dialog.cancel"), (d, which) -> hideKeyboard.run())
                    .setPositiveButton(Language.t("menu.done_editing"), (d, which) -> {
                        hideKeyboard.run();
                        String value = text.getText().toString().replace('\t', ' ')
                                .replace('\n', ' ').replace('\r', ' ').trim();
                        if (!value.isEmpty()) {
                            renameFolderId = folderId;
                            renamedFolderName = value;
                            renamePending = true;
                        }
                    })
                    .setOnDismissListener(d -> {
                        hideKeyboard.run();
                        renameOpen = false;
                    })
                    .show();
            text.setOnEditorActionListener((v, action, key) -> {
                if (action != android.view.inputmethod.EditorInfo.IME_ACTION_DONE) return false;
                dialog.getButton(android.app.AlertDialog.BUTTON_POSITIVE).performClick();
                return true;
            });
            text.requestFocus();
            if (dialog.getWindow() != null) {
                dialog.getWindow().clearFlags(android.view.WindowManager.LayoutParams.FLAG_ALT_FOCUSABLE_IM);
                dialog.getWindow().setSoftInputMode(android.view.WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
            }
        });
    }

    public String takeRenamedFolder() {
        if (!renamePending) return "";
        renamePending = false;
        return renameFolderId + "\t" + renamedFolderName;
    }

    public boolean renameActive() {
        return renameOpen || renamePending;
    }

    private final Shelf shelf = new Shelf();

    static final String TV_LISTINGS = "android.permission.READ_TV_LISTINGS";
    private static final int REQUEST_LISTINGS = 42;

    // Called by the native event loop. Only show a prompt after an explicit Up press.
    public void prepareShelf(String packages) {
        if (checkSelfPermission(TV_LISTINGS) == PackageManager.PERMISSION_GRANTED)
            shelf.prepare(this, packages);
    }

    public synchronized boolean requestShelf(String pkg, long epoch, boolean haveModel, boolean force) {
        shelfEpoch = epoch;
        boolean allowed = checkSelfPermission(TV_LISTINGS) == PackageManager.PERMISSION_GRANTED;
        shelf.request(getContentResolver(), allowed ? pkg : "", haveModel, force);
        return !allowed && !pkg.isEmpty()
                && !getPreferences(MODE_PRIVATE).getBoolean("listingsAsked", false);
    }

    public void enableShelf() {
        runOnUiThread(() -> {
            if (isFinishing() || isDestroyed()) return;
            getPreferences(MODE_PRIVATE).edit().putBoolean("listingsAsked", true).apply();
            requestPermissions(new String[]{TV_LISTINGS}, REQUEST_LISTINGS);
        });
    }

    private long shelfEpoch;

    // An obsolete image job must never consume the next selection's pixel buffers.
    public synchronized Shelf.Card[] shelfCards(long epoch) {
        if (epoch != shelfEpoch) return null;
        if (checkSelfPermission(TV_LISTINGS) != PackageManager.PERMISSION_GRANTED) return new Shelf.Card[0];
        return shelf.cards();
    }

    private long neighborId;

    public synchronized void requestNeighbor(String path, long id) {
        neighborId = id;
        shelf.requestNeighbor(getContentResolver(), path);
    }

    public synchronized Shelf.Artwork takeNeighbor(long id) {
        if (id != neighborId) return null;
        return shelf.takeNeighbor();
    }

    public boolean openCard(String pkg, String link) {
        try {
            Intent intent = Shelf.cardIntent(link, pkg);
            if (intent == null) return false;
            startActivity(intent);
            return true;
        } catch (Exception unavailable) { return false; }
    }

    private volatile boolean enterAnimationComplete = false;
    private volatile boolean windowFocused = false;

    public int returnRevealState() {
        return (windowFocused ? 1 : 0) | (enterAnimationComplete ? 2 : 0);
    }

    @Override public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        windowFocused = hasFocus;
    }

    @Override public void onEnterAnimationComplete() {
        super.onEnterAnimationComplete();
        enterAnimationComplete = true;
    }

    private final Preview preview = new Preview(this);
    public int previewFrame(int id, String path, boolean sound, boolean hold, float[] transform) {
        return preview.frame(id,path,sound,hold,transform);
    }
    public void stopPreview() { preview.stop(); }
    @Override protected void onPause() {
        if (micTest != null) micTest.close();
        activityResumed = false;
        mainHandler.removeCallbacks(markHomeActiveTask);
        enterAnimationComplete = false;
        windowFocused = false;
        walls.pause(true); brands.pause(true); updates.pause(); preview.pause(true);
        super.onPause();
    }
    @Override protected void onResume() {
        enterAnimationComplete = false;
        windowFocused = hasWindowFocus();
        walls.pause(false);
        brands.pause(false);
        Language.refresh(java.util.Locale.getDefault());
        super.onResume();
        activityResumed = true;
        preview.pause(false);
        profile.resume();
        AppSwitcherStore.refreshUsageStatsAsync(this, false);
        mainHandler.removeCallbacks(markHomeActiveTask);
        if (!switcherActive && (pendingSwitcherRequest == null || pendingSwitcherRequest.isEmpty())) {
            mainHandler.postDelayed(markHomeActiveTask, 520L);
        }
        if (setup.state == SetupFlow.CLOSED) updates.resume();
    }

    @Override protected void onStop() {
        shelf.background();
        super.onStop();
    }

    @Override public void onTrimMemory(int level) {
        super.onTrimMemory(level);
        if (level >= TRIM_MEMORY_RUNNING_LOW) shelf.trim();
    }

    @Override protected void onDestroy() {
        profile.close();
        walls.close();
        brands.close();
        updates.destroy();
        preview.destroy();
        if (speaker != null) speaker.stop();
        unregisterReceiver(sleepReceiver);
        shelf.close();
        super.onDestroy();
    }
}
