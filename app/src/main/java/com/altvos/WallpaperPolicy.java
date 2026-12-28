package com.altvos;

final class WallpaperPolicy {
    static final int SOURCE_WALLHAVEN = 0;
    static final int SOURCE_OPENVERSE = 1;
    static final int SOURCE_NASA = 2;
    static final int SOURCE_PICSUM = 3;
    static final int SOURCE_FLICKR = 4;
    static final int SOURCE_MET = 5;
    static final int SOURCE_LOCAL = 6;
    // Fork: wallpaper server (img.taniniya.f5.si) as an extra source.
    static final int SOURCE_SERVER = 7;
    static final int SOURCE_COUNT = 8;

    private static final String[] SOURCE_NAMES = {
        "Wallhaven", "Openverse", "NASA", "Picsum", "Flickr", "The Met", "", ""
    };

    static final String[] CATEGORIES = {
        "すべて", "自然", "山", "海", "宇宙", "都市", "抽象",
        "ゲーム", "ファンタジー", "サイバーパンク", "ミニマル"
    };
    private static final String[] TAGS = {
        "", "nature", "mountains", "ocean", "space", "cityscape", "abstract",
        "gaming", "fantasy", "cyberpunk", "minimalism"
    };
    static final String[] NASA_QUERIES = {
        "james+webb", "nebula", "galaxy", "earth+from+space", "milky+way", "aurora+space"
    };
    static final String[] MET_QUERIES = {
        "landscape", "seascape", "river", "harbor", "forest", "mountains"
    };
    static final String[] PERIODS = {"手動", "15分", "1時間", "6時間", "1日"};
    private static final int[] MINUTES = {0, 15, 60, 360, 1440};

    static int resolveSource(int saved, boolean legacyLocal) {
        if (saved >= 0 && saved < SOURCE_COUNT) return saved;
        return legacyLocal ? SOURCE_LOCAL : SOURCE_WALLHAVEN;
    }

    static String sourceName(int source) {
        return source >= 0 && source < SOURCE_NAMES.length ? SOURCE_NAMES[source] : SOURCE_NAMES[0];
    }

    static boolean supportsCategory(int source) {
        return source == SOURCE_WALLHAVEN || source == SOURCE_OPENVERSE || source == SOURCE_FLICKR;
    }

    static int clampCategory(int category) {
        return category >= 0 && category < CATEGORIES.length ? category : 0;
    }

    static boolean due(int period, long elapsed) {
        return period != 0 && elapsed >= MINUTES[period] * 60000L;
    }

    static int width(int w, int h) {
        return Math.max(16, Math.min(1920, Math.min(w, h * 16 / 9)) / 16 * 16);
    }

    static String search(int category, int width) {
        return wallhavenSearch(category, width, 1, false);
    }

    static String wallhavenSearch(int category, int width, int page, boolean favorites) {
        int cat = clampCategory(category);
        int min = width <= 1280 ? 1280 : 1920;
        String sort = favorites ? "favorites" : "toplist";
        String suffix = page > 1 ? "&page=" + page : "";
        return "https://wallhaven.cc/api/v1/search?ratios=16x9&purity=100&sorting=" + sort
                + "&atleast=" + min + "x" + min * 9 / 16
                + (cat == 0 ? "" : "&q=" + TAGS[cat]) + suffix;
    }

    static String openverseSearch(int category, int page) {
        int cat = clampCategory(category);
        String query = cat == 0 ? "landscape+wallpaper" : TAGS[cat];
        return "https://api.openverse.org/v1/images/?q=" + query
                + "&aspect_ratio=wide&size=large&page_size=20&page=" + Math.max(1, page);
    }

    static String nasaSearch(int queryIndex, int page) {
        String q = NASA_QUERIES[Math.floorMod(queryIndex, NASA_QUERIES.length)];
        return "https://images-api.nasa.gov/search?q=" + q
                + "&media_type=image&page_size=6&page=" + Math.max(1, page);
    }

    static String nasaFallbackFeed() {
        return "https://www.flickr.com/services/feeds/photos_public.gne"
                + "?ids=50785054@N03,24662369@N07,35067687@N04&format=json&nojsoncallback=1";
    }

    static String picsumList(int page) {
        return "https://picsum.photos/v2/list?page=" + Math.max(1, page) + "&limit=30";
    }

    static String picsumImage(String id, int width) {
        int w = width <= 1280 ? 1280 : 1920;
        return "https://picsum.photos/id/" + id + "/" + w + "/" + (w * 9 / 16);
    }

    static String flickrFeed(int category) {
        int cat = clampCategory(category);
        String tags = cat == 0 ? "landscape,wallpaper" : TAGS[cat] + ",landscape";
        return "https://www.flickr.com/services/feeds/photos_public.gne?tags=" + tags
                + "&tagmode=all&format=json&nojsoncallback=1";
    }

    static String metSearch(int queryIndex) {
        String q = MET_QUERIES[Math.floorMod(queryIndex, MET_QUERIES.length)];
        return "https://collectionapi.metmuseum.org/public/collection/v1.1/search?hasImages=true&isPublicDomain=true&departmentId=11&q=" + q;
    }

    static String metObject(int id) {
        return "https://collectionapi.metmuseum.org/public/collection/v1/objects/" + id;
    }

    static boolean isLandscape(int w, int h, int minW) {
        return w >= minW && h > 0 && (long) w * 10 >= (long) h * 12;
    }

    static int parseHtmlDim(String html, String attr) {
        if (html == null || attr == null) return 0;
        String needle = attr + "=\"";
        int idx = html.indexOf(needle);
        if (idx < 0) return 0;
        int start = idx + needle.length();
        int value = 0;
        for (int i = start; i < html.length(); i++) {
            char c = html.charAt(i);
            if (c >= '0' && c <= '9') {
                value = value * 10 + (c - '0');
                if (value > 100000) return 0;
            } else {
                return c == '"' ? value : 0;
            }
        }
        return 0;
    }

    static boolean flickrIsLandscape(String description) {
        int w = parseHtmlDim(description, "width");
        int h = parseHtmlDim(description, "height");
        if (w <= 0 || h <= 0) return true;
        return (long) w * 10 >= (long) h * 11;
    }

    static boolean isSafeHttps(String url) {
        if (url == null || !url.startsWith("https://") || url.length() > 2048) return false;
        for (int i = 0; i < url.length(); i++) {
            char c = url.charAt(i);
            if (c <= 0x20 || c == 0x7F) return false;
        }
        return true;
    }

    // Bound the intermediate bitmap even for panoramas and portrait photos.
    static int sample(int w, int h, int target) {
        if (w <= 0 || h <= 0 || w > 65536 || h > 65536) throw new IllegalArgumentException();
        int n = 1;
        while ((long) ((w+n-1)/n) * ((h+n-1)/n) > (long) target * target * 9 / 8) n *= 2;
        return n;
    }
}
