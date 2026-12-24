package com.altvos;

final class WallpaperPolicy {
    static final String[] CATEGORIES = {"すべて", "自然", "山", "海", "宇宙", "都市", "抽象"};
    private static final String[] TAGS = {"", "nature", "mountains", "ocean", "space", "cityscape", "abstract"};
    static final String[] PERIODS = {"手動", "15分", "1時間", "6時間", "1日"};
    private static final int[] MINUTES = {0, 15, 60, 360, 1440};

    static boolean due(int period, long elapsed) {
        return period != 0 && elapsed >= MINUTES[period] * 60000L;
    }

    static int width(int w, int h) {
        return Math.max(16, Math.min(1920, Math.min(w, h * 16 / 9)) / 16 * 16);
    }

    static String search(int category, int width) {
        int min = width <= 1280 ? 1280 : 1920;
        return "https://wallhaven.cc/api/v1/search?ratios=16x9&purity=100&sorting=toplist&atleast="
                + min + "x" + min * 9 / 16 + (category == 0 ? "" : "&q=" + TAGS[category]);
    }

    // Bound the intermediate bitmap even for panoramas and portrait photos.
    static int sample(int w, int h, int target) {
        if (w <= 0 || h <= 0 || w > 65536 || h > 65536) throw new IllegalArgumentException();
        int n = 1;
        while ((long) ((w+n-1)/n) * ((h+n-1)/n) > (long) target * target * 9 / 8) n *= 2;
        return n;
    }
}
