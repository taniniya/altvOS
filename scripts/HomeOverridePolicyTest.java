package com.altvos;

import java.util.Collections;
import java.util.HashSet;
import java.util.Set;

public final class HomeOverridePolicyTest {
    public static void main(String[] args) {
        String own = "com.altvos";
        assert HomeOverridePolicy.isTargetHome(own, "com.google.android.tvlauncher", "com.google.android.tvlauncher.MainActivity");
        assert HomeOverridePolicy.isTargetHome(own, "com.google.android.apps.tv.launcherx", "com.google.android.apps.tv.launcherx.home.HomeActivity");
        assert !HomeOverridePolicy.isTargetHome(own, "com.altvos", "com.altvos.LauncherActivity");
        assert !HomeOverridePolicy.isTargetHome(own, "com.android.tv.settings", "com.android.tv.settings.system.FallbackHome");
        assert !HomeOverridePolicy.isTargetHome(own, "com.android.settings", "com.android.settings.FallbackHome");
        assert !HomeOverridePolicy.isTargetHome(own, "com.google.android.tungsten.setupwraith", "com.google.android.tungsten.setupwraith.MainActivity");
        assert !HomeOverridePolicy.isTargetHome(own, "com.vendor.tv", "com.vendor.tv.FallbackHomeActivity");
        assert !HomeOverridePolicy.isTargetHome(own, "", "com.google.android.tvlauncher.MainActivity");

        Set<String> pkgs = new HashSet<>(Collections.singletonList("com.google.android.tvlauncher"));
        Set<String> acts = new HashSet<>(Collections.singletonList("com.google.android.tvlauncher.MainActivity"));

        // Disabled -> never redirects
        assert !HomeOverridePolicy.shouldRedirect(false, pkgs, acts,
                "com.google.android.tvlauncher", "com.google.android.tvlauncher.MainActivity", 1000, 0);

        // Exact match (full and short class name) -> redirects
        assert HomeOverridePolicy.shouldRedirect(true, pkgs, acts,
                "com.google.android.tvlauncher", "com.google.android.tvlauncher.MainActivity", 1000, 0);
        assert HomeOverridePolicy.shouldRedirect(true, pkgs, acts,
                "com.google.android.tvlauncher", ".MainActivity", 1000, 0);

        // Non-home sub-activities of stock launcher (HDMI inputs, notifications, settings, dialogs) -> never redirects
        assert !HomeOverridePolicy.shouldRedirect(true, pkgs, acts,
                "com.google.android.tvlauncher", "com.google.android.tvlauncher.inputs.InputsPanelActivity", 1000, 0);
        assert !HomeOverridePolicy.shouldRedirect(true, pkgs, acts,
                "com.google.android.tvlauncher", "com.google.android.tvlauncher.notifications.NotificationsSidePanelActivity", 1000, 0);
        assert !HomeOverridePolicy.shouldRedirect(true, pkgs, acts,
                "com.google.android.tvlauncher", "com.google.android.tvlauncher.settings.HomeScreenSettingsActivity", 1000, 0);
        assert !HomeOverridePolicy.shouldRedirect(true, pkgs, acts,
                "com.google.android.tvlauncher", "android.widget.FrameLayout", 1000, 0);

        // Debounce prevents redirect loops
        assert !HomeOverridePolicy.shouldRedirect(true, pkgs, acts,
                "com.google.android.tvlauncher", "com.google.android.tvlauncher.MainActivity", 1200, 1000);
        assert HomeOverridePolicy.shouldRedirect(true, pkgs, acts,
                "com.google.android.tvlauncher", "com.google.android.tvlauncher.MainActivity", 1300, 1000);

        // Early homekey broadcast matching (never intercepts recents or dream)
        assert HomeOverridePolicy.isHomeKeyDialog(
                HomeOverridePolicy.ACTION_CLOSE_SYSTEM_DIALOGS, "homekey");
        assert !HomeOverridePolicy.isHomeKeyDialog(
                HomeOverridePolicy.ACTION_CLOSE_SYSTEM_DIALOGS, "recentapps");
        assert !HomeOverridePolicy.isHomeKeyDialog(
                HomeOverridePolicy.ACTION_CLOSE_SYSTEM_DIALOGS, "dream");
        assert !HomeOverridePolicy.isHomeKeyDialog(
                HomeOverridePolicy.ACTION_CLOSE_SYSTEM_DIALOGS, null);
        assert !HomeOverridePolicy.isHomeKeyDialog("other.action", "homekey");

        System.out.println("Home override policy tests passed");
    }
}
