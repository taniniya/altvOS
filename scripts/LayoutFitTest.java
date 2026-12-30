package com.altvos;

import java.awt.Font;
import java.awt.FontMetrics;
import java.awt.Graphics2D;
import java.awt.font.FontRenderContext;
import java.awt.font.LineBreakMeasurer;
import java.awt.font.TextAttribute;
import java.awt.image.BufferedImage;
import java.text.AttributedCharacterIterator;
import java.text.AttributedString;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

// Verifies that localized copy fits every constrained Slint UI container across all
// supported languages at 1080p and 720p without overflowing buttons or overlapping columns.
public final class LayoutFitTest {
    // Normalize host SansSerif (macOS Helvetica, Linux DejaVu Sans, etc.) to Android TV
    // Roboto metrics with a +5% safety margin so checks stay deterministic across OSes.
    private static final String ROBOTO_PROBE = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    private static final float ROBOTO_PROBE_100PX = 2620f * 1.05f;
    private static final float SCALE;
    private static final List<String> FAILURES = new ArrayList<>();
    private static final List<String> WARNINGS = new ArrayList<>();

    private static final Graphics2D G2;

    static {
        System.setProperty("java.awt.headless", "true");
        G2 = new BufferedImage(1, 1, BufferedImage.TYPE_INT_ARGB).createGraphics();
        Font probeFont = new Font(Font.SANS_SERIF, Font.PLAIN, 100);
        float hostWidth = (float) G2.getFontMetrics(probeFont).getStringBounds(ROBOTO_PROBE, G2).getWidth();
        float raw = hostWidth > 0f ? ROBOTO_PROBE_100PX / hostWidth : 1.0f;
        SCALE = Math.max(0.80f, Math.min(1.10f, raw));
    }

    private static Font font(float px, boolean bold) {
        return new Font(Font.SANS_SERIF, bold ? Font.BOLD : Font.PLAIN, 100).deriveFont(px);
    }

    private static float textWidth(String text, float px, boolean bold) {
        if (text == null || text.isEmpty()) return 0f;
        Font f = font(px, bold);
        FontMetrics fm = G2.getFontMetrics(f);
        float max = 0f;
        for (String line : text.split("\n", -1)) {
            max = Math.max(max, (float) fm.getStringBounds(line, G2).getWidth());
        }
        return max * SCALE;
    }

    private static int wrappedLines(String text, float maxWidthPx, float px, boolean bold) {
        if (text == null || text.isEmpty()) return 0;
        Font f = font(px, bold);
        FontRenderContext frc = G2.getFontRenderContext();
        int total = 0;
        for (String paragraph : text.split("\n", -1)) {
            if (paragraph.isEmpty()) {
                total++;
                continue;
            }
            AttributedString as = new AttributedString(paragraph);
            as.addAttribute(TextAttribute.FONT, f);
            AttributedCharacterIterator it = as.getIterator();
            LineBreakMeasurer lbm = new LineBreakMeasurer(it, frc);
            float effectiveWidth = Math.max(1f, maxWidthPx / SCALE);
            while (lbm.getPosition() < it.getEndIndex()) {
                lbm.nextLayout(effectiveWidth);
                total++;
            }
        }
        return total;
    }

    private static void checkSingleLine(String lang, String slot, String text, float maxU, float fontU, boolean bold, float u) {
        float w = textWidth(text, fontU * u, bold);
        float limit = maxU * u;
        if (text.contains("\n")) {
            FAILURES.add(String.format(Locale.ROOT, "[%s] %s contains unexpected newline: %s", lang, slot, text));
        } else if (w > limit) {
            FAILURES.add(String.format(Locale.ROOT, "[%s] %s overflows: %.1fpx > %.1fpx (%.2fu > %.2fu): \"%s\"",
                    lang, slot, w, limit, w / u, maxU, text));
        }
    }

    private static void checkMultiLine(String lang, String slot, String text, int maxLines, float maxU, float fontU, boolean bold, float u) {
        String[] explicit = text.split("\n", -1);
        if (explicit.length > maxLines) {
            FAILURES.add(String.format(Locale.ROOT, "[%s] %s has %d lines > %d: \"%s\"",
                    lang, slot, explicit.length, maxLines, text.replace("\n", "\\n")));
            return;
        }
        for (String line : explicit) {
            float w = textWidth(line, fontU * u, bold);
            float limit = maxU * u;
            if (w > limit) {
                FAILURES.add(String.format(Locale.ROOT, "[%s] %s line overflows: %.1fpx > %.1fpx: \"%s\"",
                        lang, slot, w, limit, line));
            }
        }
    }

    private static void checkWrapped(String lang, String slot, String text, int maxLines, float maxU, float fontU, boolean bold, float u) {
        int lines = wrappedLines(text, maxU * u, fontU * u, bold);
        if (lines > maxLines) {
            FAILURES.add(String.format(Locale.ROOT, "[%s] %s wraps to %d lines > %d in %.2fu: \"%s\"",
                    lang, slot, lines, maxLines, maxU, text));
        }
    }

    private static void checkSettingsRow(String lang, String slot, String label, String value, boolean arrow, boolean checked, float u) {
        float rowW = 6.50f * u;
        float startInset = 0.26f * u;
        float endInset = (arrow ? 0.57f : checked ? 0.64f : 0.26f) * u;
        boolean hasVal = !checked && value != null && !value.isEmpty();
        float gap = hasVal ? 0.20f * u : 0f;
        float valW = hasVal ? textWidth(value, 0.268f * u, false) : 0f;
        float valCap = 3.15f * u;
        if (valW > valCap) {
            FAILURES.add(String.format(Locale.ROOT, "[%s] settings.%s value exceeds 3.15u cap: %.2fu: \"%s\"",
                    lang, slot, valW / u, value));
        }
        float availLabel = rowW - startInset - endInset - Math.min(valW, valCap) - gap;
        float labelW = textWidth(label, 0.308f * u, false);
        if (labelW > availLabel) {
            FAILURES.add(String.format(Locale.ROOT, "[%s] settings.%s clips label (%.2fu > %.2fu): \"%s\" | \"%s\"",
                    lang, slot, labelW / u, availLabel / u, label, value == null ? "" : value));
        }
    }

    private static void checkQuickRow(String lang, String slot, String label, String value, boolean hasIcon, float u) {
        float rowW = 3.58f * u;
        float iconSpace = hasIcon ? 0.32f * u : 0f;
        boolean hasVal = value != null && !value.isEmpty();
        float gap = hasVal ? 0.14f * u : 0f;
        float valW = hasVal ? textWidth(value, 0.175f * u, false) : 0f;
        float valCap = 1.45f * u;
        if (valW > valCap) {
            WARNINGS.add(String.format(Locale.ROOT, "[%s] quick.%s value elides (%.2fu > 1.45u): \"%s\"",
                    lang, slot, valW / u, value));
        }
        float availLabel = rowW - 0.44f * u - Math.min(valW, valCap) - gap - iconSpace;
        float labelW = textWidth(label, 0.195f * u, false);
        if (labelW > availLabel) {
            WARNINGS.add(String.format(Locale.ROOT, "[%s] quick.%s label elides (%.2fu > %.2fu): \"%s\" | \"%s\"",
                    lang, slot, labelW / u, availLabel / u, label, value == null ? "" : value));
        }
    }

    private static void verifyLanguage(String code, float u) {
        Language.choose(code, Locale.US);

        // 1. Setup page 0 (Language picker)
        checkSingleLine(code, "setup.lang.title", Language.t("language.title"), 5.38f, 0.35f, true, u);
        checkWrapped(code, "setup.lang.body", Language.t("language.body"), 2, 5.38f, 0.215f, false, u);
        checkSingleLine(code, "setup.lang.continue", Language.t("language.continue"), 3.60f, 0.24f, true, u);
        checkSingleLine(code, "setup.lang.auto", Language.t("language.auto"), 4.62f, 0.24f, true, u);
        for (String nativeName : Language.NATIVES) {
            checkSingleLine(code, "setup.lang.native", nativeName, 4.62f, 0.24f, true, u);
        }

        // 2. Setup pages 1..10
        String[] setupKeys = {"intro", "wifi", "bluetooth", "tv", "photo", "write", "quiet", "power", "update", "home"};
        for (String k : setupKeys) {
            checkSingleLine(code, "setup." + k + ".title", Language.t("setup." + k + ".title"), 5.38f, 0.35f, true, u);
            int maxBodyLines = "intro".equals(k) ? 3 : 4;
            checkWrapped(code, "setup." + k + ".body", Language.t("setup." + k + ".body"), maxBodyLines, 5.38f, 0.239f, false, u);
            checkSingleLine(code, "setup." + k + ".button", Language.t("setup." + k + ".button"), 3.60f, 0.24f, true, u);
        }
        checkSingleLine(code, "setup.retry", Language.t("setup.retry"), 3.60f, 0.24f, true, u);
        checkSingleLine(code, "setup.later", Language.t("setup.later"), 3.60f, 0.24f, true, u);
        checkSingleLine(code, "setup.skip", Language.t("setup.skip"), 3.60f, 0.24f, true, u);
        checkWrapped(code, "setup.failed", Language.t("setup.failed"), 2, 5.38f, 0.205f, false, u);
        checkSingleLine(code, "setup.ok", Language.t("setup.ok"), 14.4f, 0.23f, true, u);

        // 3. Control Center tiles (ui/controls.slint)
        checkSingleLine(code, "control.power", Language.t("control.power"), 1.48f, 0.19f, false, u);
        checkSingleLine(code, "control.wifi", Language.t("control.wifi"), 0.907f, 0.19f, false, u);
        checkMultiLine(code, "control.dnd", Language.t("control.dnd"), 2, 0.907f, 0.19f, false, u);
        checkSingleLine(code, "control.audio", Language.t("control.audio"), 0.907f, 0.19f, false, u);
        checkMultiLine(code, "control.sleep", Language.t("control.sleep"), 2, 0.907f, 0.19f, false, u);
        for (String k : new String[]{"control.gamepads", "control.access", "control.parental", "control.security", "control.search"}) {
            checkSingleLine(code, k, Language.t(k), 3.43f, 0.19f, false, u);
        }
        checkSingleLine(code, "control.hidden", Language.t("menu.hidden"), 3.23f, 0.19f, false, u);

        // 4. Context menu & Hidden Apps modal (ui/app-menu.slint)
        for (String k : new String[]{
                "menu.move", "menu.done_editing", "menu.new_folder",
                "menu.home_screen", "menu.rename_folder", "menu.ungroup_folder", "menu.hide"
        }) {
            checkSingleLine(code, "appmenu." + k, Language.t(k), 350f / 120f, 26f / 120f, false, u);
        }
        checkSingleLine(code, "appmenu.menu.move_to", Language.t("menu.move_to"), 322f / 120f, 26f / 120f, false, u);
        checkSingleLine(code, "hidden.title", Language.t("menu.hidden"), 5.78f, 0.295f, true, u);
        checkSingleLine(code, "hidden.restore", Language.t("menu.restore"), 1.85f, 0.21f, false, u);
        checkSingleLine(code, "hidden.empty", Language.t("menu.no_hidden"), 5.78f, 0.24f, false, u);

        // 5. Settings titles, headers, rows, and left notes (ui/settings.slint)
        for (String k : new String[]{
                "settings", "settings.general", "settings.accounts", "settings.media",
                "settings.screensaver_wall", "settings.notifications", "settings.remotes",
                "settings.access", "settings.apps", "settings.network", "settings.storage",
                "settings.system", "settings.about", "settings.look", "settings.language",
                "settings.screen_off", "settings.updates"
        }) {
            checkSingleLine(code, "title." + k, Language.t(k), 14.4f, 0.48f, true, u);
        }
        for (String k : new String[]{
                "section.info", "section.maintenance", "section.video", "section.audio",
                "section.sleep", "section.region", "section.privacy", "section.wallpaper",
                "section.screensaver", "section.remote", "section.devices", "section.manage",
                "section.launcher", "section.connection", "section.storage", "section.installed"
        }) {
            checkSingleLine(code, k, Language.t(k), 5.98f, 0.195f, true, u);
        }

        String onOff = textWidth(Language.t("on"), 0.268f * u, false) >= textWidth(Language.t("off"), 0.268f * u, false)
                ? Language.t("on") : Language.t("off");
        Language.load("auto", Locale.forLanguageTag(code));
        String autoLangDisplay = Language.displayName();
        Language.choose(code, Locale.US);
        checkSettingsRow(code, "general.look", Language.t("settings.look"), Language.t("theme.auto"), true, false, u);
        checkSettingsRow(code, "general.screen_off", Language.t("settings.screen_off"), Language.t("unlimited"), true, false, u);
        checkSettingsRow(code, "general.device_sleep", Language.t("settings.device_sleep"), Language.t("unlimited"), true, false, u);
        checkSettingsRow(code, "general.sleep_limit", Language.t("settings.sleep_limit"), Language.t("duration.min", 30), false, false, u);
        checkSettingsRow(code, "general.restore_timeout", Language.t("settings.restore_timeout"), Language.t("duration.min", 15), true, false, u);
        checkSettingsRow(code, "general.language", Language.t("settings.language"), autoLangDisplay, true, false, u);
        checkSettingsRow(code, "language.auto", Language.t("language.auto"), "", false, true, u);
        checkSettingsRow(code, "look.theme", Language.t("settings.theme"), Language.t("theme.auto"), false, false, u);
        for (String k : new String[]{
                "settings.shelf_recs", "settings.brands", "settings.glass", "settings.zoom",
                "settings.glow", "settings.motion", "settings.clock",
                "settings.local_photo", "settings.profile_photo", "settings.altvos_notifications",
                "settings.usage_access", "settings.auto_updates"
        }) {
            checkSettingsRow(code, k, Language.t(k), onOff, false, false, u);
        }
        checkSettingsRow(code, "remotes.home_override", Language.t("settings.home_override"), Language.t("settings.home_override_service"), false, false, u);
        checkSettingsRow(code, "remotes.app_switcher", Language.t("settings.app_switcher"), Language.t("settings.home_override_service"), false, false, u);
        checkSettingsRow(code, "remotes.open_switcher", Language.t("settings.open_switcher"), "", true, false, u);
        checkSettingsRow(code, "remotes.clear_cache", Language.t("settings.clear_switcher_cache"), "", true, false, u);
        checkSettingsRow(code, "media.hdr", Language.t("settings.hdr"), Language.t("undeclared"), false, false, u);
        checkSettingsRow(code, "network.internet", Language.t("settings.internet"), Language.t("unconfirmed"), false, false, u);
        checkSettingsRow(code, "network.wifi", Language.t("settings.wifi_internet"), Language.t("no_connection"), false, false, u);
        checkSettingsRow(code, "system.setup", Language.t("settings.setup"), "altvOS", false, false, u);
        checkSettingsRow(code, "system.reset", Language.t("settings.reset"), Language.t("settings.reset_value"), false, false, u);
        checkSettingsRow(code, "wall.source", Language.t("settings.source"), Language.t("settings.photos"), false, false, u);
        checkSettingsRow(code, "wall.dim", Language.t("settings.dim"), Language.t("percent", 50), false, false, u);
        for (int i = 0; i <= 10; i++) {
            checkSettingsRow(code, "wall.cat." + i, Language.t("settings.category"), Language.t("wall.cat." + i), false, false, u);
        }
        for (int i = 0; i <= 4; i++) {
            checkSettingsRow(code, "wall.period." + i, Language.t("settings.wall_change"), Language.t("wall.period." + i), false, false, u);
        }
        checkSettingsRow(code, "interval.never", Language.t("never"), "", false, true, u);
        checkSettingsRow(code, "interval.minutes", Language.t("interval.minutes", 30), "", false, true, u);
        checkSettingsRow(code, "interval.hours", Language.t("interval.hours", 4), "", false, true, u);

        checkWrapped(code, "hint.volume", Language.t("hint.volume"), 3, 7.42f, 0.232f, false, u);
        checkWrapped(code, "hint.sleep", Language.t("hint.sleep") + Language.t("hint.sleep_more"), 6, 7.42f, 0.232f, false, u);

        // 6. Control Center submenus (ui/launcher.slint qrow) - advisory check for narrow 3.58u pills
        checkQuickRow(code, "power.enable", Language.t("quick.enable_power"), "", false, u);
        checkQuickRow(code, "power.reboot", Language.t("quick.reboot"), "", false, u);
        checkQuickRow(code, "hdmi.none", Language.t("quick.no_hdmi"), "", false, u);
        checkQuickRow(code, "dnd.mode", Language.t("quick.dnd"), Language.t("quick.priority"), false, u);
        checkQuickRow(code, "dnd.off", Language.t("quick.dnd_off"), "", false, u);
        checkQuickRow(code, "audio.vol", Language.t("quick.volume_adjust"), "12 / 15", false, u);
        checkQuickRow(code, "wifi.scan", Language.t("quick.allow_scan"), "", false, u);
        checkQuickRow(code, "wifi.android", Language.t("quick.wifi_android"), "", false, u);
        checkQuickRow(code, "sleep.limit", Language.t("settings.sleep_limit"), Language.t("duration.min", 30), false, u);

        // 7. Top Shelf, Trailer buttons, Switcher
        for (String k : new String[]{"trailer.play", "trailer.pause", "trailer.details"}) {
            checkSingleLine(code, k, Language.t(k), 2.16f, 0.255f, false, u);
        }
        checkSingleLine(code, "shelf.continue", Language.t("shelf.continue"), 9.1f, 0.39f, true, u);
        checkSingleLine(code, "shelf.recommendations", Language.t("shelf.recommendations"), 9.1f, 0.39f, true, u);
        checkSingleLine(code, "shelf.next_recs", Language.t("shelf.next_recs"), 4.85f, 0.27f, false, u);
        checkSingleLine(code, "shelf.back_watch", Language.t("shelf.back_watch"), 4.85f, 0.27f, false, u);
        checkSingleLine(code, "shelf.season_episode", Language.t("shelf.season_episode", "12", "24"), 6.30f, 0.25f, false, u);
        checkSingleLine(code, "switcher.home", Language.t("switcher.home"), 1400f / 120f, 32f / 120f, true, u);
        checkSingleLine(code, "switcher.hint", Language.t("switcher.hint"), 1600f / 120f, 18f / 120f, false, u);
    }

    public static void main(String[] args) {
        for (float u : new float[]{120f, 80f}) {
            for (String code : Language.CODES) {
                verifyLanguage(code, u);
            }
        }
        if (!WARNINGS.isEmpty()) {
            System.out.println("LayoutFitTest advisory notices (" + WARNINGS.size() + "):");
            for (String w : WARNINGS) System.out.println("  WARN: " + w);
        }
        if (!FAILURES.isEmpty()) {
            for (String f : FAILURES) System.err.println("  FAIL: " + f);
            throw new AssertionError("LayoutFitTest failed with " + FAILURES.size() + " overflow/clipping issues");
        }
        System.out.println("LayoutFitTest passed across all " + Language.CODES.length + " languages (1080p & 720p)");
    }
}
