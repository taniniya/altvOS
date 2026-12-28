package com.altvos;

public final class WallpaperPolicyTest {
    public static void main(String[] args) {
        assert WallpaperPolicy.width(3840, 2160) == 1920;
        assert WallpaperPolicy.width(1280, 720) == 1280;
        assert WallpaperPolicy.width(1920, 720) == 1280;
        assert WallpaperPolicy.sample(3840, 2160, 1920) == 2;
        assert WallpaperPolicy.sample(1920, 1080, 1920) == 1;
        for (int w : new int[]{1280, 1920}) {
            for (int x : new int[]{1, 1200, 4096, 65535}) {
                for (int y : new int[]{1, 720, 2160, 65536}) {
                    int n = WallpaperPolicy.sample(x, y, w);
                    assert (n & (n - 1)) == 0;
                    assert (long)((x+n-1)/n) * ((y+n-1)/n) <= w*w*9/8;
                }
            }
        }
        try {
            WallpaperPolicy.sample(-1, 0, 1280);
            throw new AssertionError("Invalid image accepted");
        } catch (IllegalArgumentException expected) { }
        long[] intervals = {0, 900000, 3600000, 21600000, 86400000};
        assert !WallpaperPolicy.due(0, Long.MAX_VALUE);
        for (int i = 1; i < intervals.length; i++) {
            assert !WallpaperPolicy.due(i, intervals[i]-1);
            assert WallpaperPolicy.due(i, intervals[i]);
        }
        for (int i = 0; i < WallpaperPolicy.CATEGORIES.length; i++) {
            String url = WallpaperPolicy.search(i, 1920);
            assert url.contains("purity=100") && url.contains("ratios=16x9");
            assert url.contains("atleast=1920x1080");
            assert url.contains("&q=") == (i != 0);
            String ov = WallpaperPolicy.openverseSearch(i, 2);
            assert WallpaperPolicy.isSafeHttps(ov) && ov.contains("aspect_ratio=wide") && ov.contains("page=2");
            String fl = WallpaperPolicy.flickrFeed(i);
            assert WallpaperPolicy.isSafeHttps(fl) && fl.contains("format=json");
        }
        assert WallpaperPolicy.CATEGORIES.length == 11;
        assert WallpaperPolicy.search(2, 1280).endsWith("1280x720&q=mountains");
        assert WallpaperPolicy.wallhavenSearch(7, 1920, 3, true).contains("sorting=favorites")
                && WallpaperPolicy.wallhavenSearch(7, 1920, 3, true).contains("&q=gaming&page=3");
        assert WallpaperPolicy.resolveSource(-1, false) == WallpaperPolicy.SOURCE_WALLHAVEN;
        assert WallpaperPolicy.resolveSource(-1, true) == WallpaperPolicy.SOURCE_LOCAL;
        assert WallpaperPolicy.resolveSource(WallpaperPolicy.SOURCE_NASA, true) == WallpaperPolicy.SOURCE_NASA;
        assert WallpaperPolicy.resolveSource(99, true) == WallpaperPolicy.SOURCE_LOCAL;
        assert WallpaperPolicy.supportsCategory(WallpaperPolicy.SOURCE_WALLHAVEN);
        assert WallpaperPolicy.supportsCategory(WallpaperPolicy.SOURCE_OPENVERSE);
        assert WallpaperPolicy.supportsCategory(WallpaperPolicy.SOURCE_FLICKR);
        assert !WallpaperPolicy.supportsCategory(WallpaperPolicy.SOURCE_NASA);
        assert !WallpaperPolicy.supportsCategory(WallpaperPolicy.SOURCE_PICSUM);
        assert !WallpaperPolicy.supportsCategory(WallpaperPolicy.SOURCE_MET);
        assert !WallpaperPolicy.supportsCategory(WallpaperPolicy.SOURCE_LOCAL);
        assert WallpaperPolicy.isSafeHttps(WallpaperPolicy.nasaSearch(0, 1));
        assert WallpaperPolicy.picsumImage("42", 1920).equals("https://picsum.photos/id/42/1920/1080");
        assert WallpaperPolicy.picsumImage("42", 1280).equals("https://picsum.photos/id/42/1280/720");
        assert WallpaperPolicy.isSafeHttps(WallpaperPolicy.metSearch(0));
        assert WallpaperPolicy.metObject(123).endsWith("/objects/123");
        assert WallpaperPolicy.isLandscape(1920, 1080, 1280);
        assert !WallpaperPolicy.isLandscape(1080, 1920, 640);
        assert !WallpaperPolicy.isLandscape(1000, 1000, 640);
        assert !WallpaperPolicy.isSafeHttps("http://example.com/a.jpg");
        assert !WallpaperPolicy.isSafeHttps("https://example.com/a b.jpg");
        assert WallpaperPolicy.parseHtmlDim("<img src=\"x\" width=\"240\" height=\"160\" />", "width") == 240;
        assert WallpaperPolicy.parseHtmlDim("<img src=\"x\" width=\"240\" height=\"160\" />", "height") == 160;
        assert WallpaperPolicy.flickrIsLandscape("<img width=\"240\" height=\"160\" />");
        assert !WallpaperPolicy.flickrIsLandscape("<img width=\"160\" height=\"240\" />");
        assert !WallpaperPolicy.flickrIsLandscape("<img width=\"240\" height=\"240\" />");
        assert WallpaperPolicy.flickrIsLandscape("no dimensions");
        System.out.println("Wallpaper policy tests passed");
    }
}
