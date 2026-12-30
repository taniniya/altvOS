package com.altvos;

import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

public final class AppSwitcherPolicyTest {
    public static void main(String[] args) {
        String own = "com.altvos";

        // Recents dialog & window detection
        assert AppSwitcherPolicy.isRecentAppsDialog(
                HomeOverridePolicy.ACTION_CLOSE_SYSTEM_DIALOGS, "recentapps");
        assert !AppSwitcherPolicy.isRecentAppsDialog(
                HomeOverridePolicy.ACTION_CLOSE_SYSTEM_DIALOGS, "homekey");
        assert AppSwitcherPolicy.isRecentsWindow(
                "com.android.launcher3", "com.android.quickstep.RecentsActivity");
        assert AppSwitcherPolicy.isRecentsWindow(
                "com.android.systemui", ".recents.RecentsActivity");
        assert !AppSwitcherPolicy.isRecentsWindow(
                "com.google.android.youtube.tv", "com.google.android.apps.youtube.tv.activity.MainActivity");

        // Trackable foreground apps
        assert AppSwitcherPolicy.isTrackableApp(own, "com.google.android.youtube.tv", null);
        assert !AppSwitcherPolicy.isTrackableApp(own, own, null);
        assert !AppSwitcherPolicy.isTrackableApp(own, "com.android.systemui", null);
        assert !AppSwitcherPolicy.isTrackableApp(own, "com.android.launcher3", null);
        assert !AppSwitcherPolicy.isTrackableApp(own, "com.google.android.tvlauncher", null);
        assert !AppSwitcherPolicy.isTrackableApp(own, "com.android.packageinstaller", null);
        assert !AppSwitcherPolicy.isTrackableApp(own, "com.android.permissioncontroller", null);
        assert !AppSwitcherPolicy.isTrackableApp(own, "com.google.android.gms", null);
        assert !AppSwitcherPolicy.isTrackableApp(own, "com.google.android.gsf", null);
        assert !AppSwitcherPolicy.isTrackableApp(own, "com.google.android.tvrecommendations", null);
        assert !AppSwitcherPolicy.isTrackableApp(own, "com.mediatek.tv.service", null);

        // Dismissed timestamp filtering
        assert !AppSwitcherPolicy.isDismissed(0, 1000);
        assert AppSwitcherPolicy.isDismissed(2000, 1500);
        assert AppSwitcherPolicy.isDismissed(2000, 2000);
        assert !AppSwitcherPolicy.isDismissed(2000, 2001);

        // Double-tap home timing & debounce
        assert !AppSwitcherPolicy.isDoubleHome(0, 1000);
        assert AppSwitcherPolicy.isDoubleHome(1000, 1250);
        assert AppSwitcherPolicy.isDoubleHome(1000, 1450);
        assert !AppSwitcherPolicy.isDoubleHome(1000, 1451);
        assert !AppSwitcherPolicy.shouldInterceptRecents(1000, 1200);
        assert AppSwitcherPolicy.shouldInterceptRecents(1000, 1450);
        assert !AppSwitcherPolicy.shouldInterceptRecentsWindow(1000, 1100);
        assert AppSwitcherPolicy.shouldInterceptRecentsWindow(1000, 1160);
        assert !AppSwitcherPolicy.canCaptureNow(1000, 1500);
        assert AppSwitcherPolicy.canCaptureNow(1000, 2100);

        // Cache filename sanitization & Home token
        assert "com.google.android.youtube.tv.jpg".equals(
                AppSwitcherPolicy.cacheFileName("com.google.android.youtube.tv"));
        assert "a_b_c.jpg".equals(AppSwitcherPolicy.cacheFileName("a/b:c"));
        assert "_home.jpg".equals(
                AppSwitcherPolicy.cacheFileName(AppSwitcherPolicy.HOME_TOKEN));

        // Blank/DRM & solid-color loading frame classifier
        int[] allBlack = new int[144];
        assert !AppSwitcherPolicy.classifyFrame(allBlack).valid;
        int[] nearBlack = new int[144];
        Arrays.fill(nearBlack, 0xFF050505);
        assert !AppSwitcherPolicy.classifyFrame(nearBlack).valid;
        int[] flatGreySplash = new int[144];
        Arrays.fill(flatGreySplash, 0xFF202020);
        assert !AppSwitcherPolicy.classifyFrame(flatGreySplash).valid;
        int[] darkUi = new int[144];
        Arrays.fill(darkUi, 0xFF141820);
        for (int i = 0; i < 12; i++) darkUi[i * 11] = 0xFFB0B8C8;
        assert AppSwitcherPolicy.classifyFrame(darkUi).valid;
        int[] videoPoster = new int[144];
        for (int i = 0; i < videoPoster.length; i++) {
            videoPoster[i] = (i % 4 == 0) ? 0xFFE03030 : 0xFF101010;
        }
        assert AppSwitcherPolicy.classifyFrame(videoPoster).valid;

        // Unified chronological MRU merging (including Home + UsageStats + dismissal respect)
        Map<String, Long> local = new HashMap<>();
        local.put("top.rootu.lampa", 1000L);
        local.put(AppSwitcherPolicy.HOME_KEY, 2000L);
        local.put("com.apple.atve.androidtv.appletv", 3000L);
        local.put("com.dismissed.app", 1500L);

        Map<String, Long> usage = new HashMap<>();
        usage.put("ru.kinopoisk.tv", 2500L); // newer than Home, older than Apple TV
        usage.put("top.rootu.lampa", 3500L); // launched externally more recently -> wins by timestamp
        usage.put("com.dismissed.app", 1800L); // still <= dismissed timestamp -> stays hidden
        usage.put(own, 9999L); // own package filtered out of usage map

        Map<String, Long> dismissed = new HashMap<>();
        dismissed.put("com.dismissed.app", 2000L);

        List<String> merged = AppSwitcherPolicy.mergeTimestampedHistory(
                own, local, usage, dismissed, 10);
        assert merged.equals(Arrays.asList(
                "top.rootu.lampa",
                "com.apple.atve.androidtv.appletv",
                "ru.kinopoisk.tv",
                AppSwitcherPolicy.HOME_KEY)) : "unexpected MRU order: " + merged;

        // Intent fromPackage resolution: never overwrite explicit empty EXTRA_FROM_PACKAGE
        // when Android's RecentsActivity briefly pauses LauncherActivity before onNewIntent.
        List<String> homeFirst = Arrays.asList(AppSwitcherPolicy.HOME_KEY, "top.rootu.lampa");
        List<String> appFirst = Arrays.asList("com.plexapp.android", AppSwitcherPolicy.HOME_KEY);
        assert "".equals(AppSwitcherPolicy.resolveIntentFromPackage(
                own, true, "", false, homeFirst, "top.rootu.lampa"));
        assert "".equals(AppSwitcherPolicy.resolveIntentFromPackage(
                own, true, "", false, appFirst, "com.plexapp.android"));
        assert "top.rootu.lampa".equals(AppSwitcherPolicy.resolveIntentFromPackage(
                own, true, "top.rootu.lampa", false, homeFirst, "com.plexapp.android"));
        // External intent (no EXTRA_FROM_PACKAGE): respect HOME if newest, infer app otherwise
        assert "".equals(AppSwitcherPolicy.resolveIntentFromPackage(
                own, false, null, false, homeFirst, "top.rootu.lampa"));
        assert "com.plexapp.android".equals(AppSwitcherPolicy.resolveIntentFromPackage(
                own, false, null, false, appFirst, "top.rootu.lampa"));
        assert "".equals(AppSwitcherPolicy.resolveIntentFromPackage(
                own, false, null, true, appFirst, "com.plexapp.android"));

        // Duplicate recents_window suppression (arrives 5-250ms after recentapps)
        assert AppSwitcherPolicy.shouldIgnoreDuplicateSwitcherRequest(
                "recents_window", false, 1000L, 1060L);
        assert AppSwitcherPolicy.shouldIgnoreDuplicateSwitcherRequest(
                "recents_window", true, 1000L, 3000L);
        assert !AppSwitcherPolicy.shouldIgnoreDuplicateSwitcherRequest(
                "recents_window", false, 1000L, 2000L);
        assert !AppSwitcherPolicy.shouldIgnoreDuplicateSwitcherRequest(
                "recentapps", false, 1000L, 1060L);

        System.out.println("App switcher policy tests passed");
    }
}
