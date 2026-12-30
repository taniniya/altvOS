package com.altvos;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.Locale;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

public final class BrandBackdropsPolicyTest {
    private static String sha256(Path file) throws Exception {
        byte[] data = Files.readAllBytes(file);
        byte[] hash = MessageDigest.getInstance("SHA-256").digest(data);
        StringBuilder sb = new StringBuilder(hash.length * 2);
        for (byte b : hash) sb.append(String.format(Locale.ROOT, "%02x", b & 0xFF));
        return sb.toString();
    }

    public static void main(String[] args) throws Exception {
        int rev = BrandBackdrops.BUNDLED_REVISION;
        assert rev >= 2 : "Expected BUNDLED_REVISION >= 2";

        // Remote-only items (empty bundledHash) are always allowed regardless of revision.
        assert BrandBackdrops.canOverrideBundled(1, "", "abc123");
        assert BrandBackdrops.canOverrideBundled(rev, "", "abc123");

        // Stale manifest (revision < BUNDLED_REVISION) must NEVER overwrite a bundled APK asset.
        assert !BrandBackdrops.canOverrideBundled(rev - 1, "newhash000000", "oldhash111111");
        assert !BrandBackdrops.canOverrideBundled(1, "newhash000000", "oldhash111111");

        // Current/newer manifest with matching hash must NOT trigger an override (and allows cleanup).
        assert !BrandBackdrops.canOverrideBundled(rev, "samehash123456", "samehash123456");
        assert !BrandBackdrops.canOverrideBundled(rev + 1, "samehash123456", "samehash123456");

        // Current/newer manifest with a different hash allows intentional OTA overrides.
        assert BrandBackdrops.canOverrideBundled(rev, "oldhash111111", "newhash222222");
        assert BrandBackdrops.canOverrideBundled(rev + 1, "oldhash111111", "newhash222222");

        // Manifest revision monotonicity check (prevents CDN rollback to an older cached manifest).
        assert BrandBackdrops.shouldAcceptManifest(1, 0);
        assert BrandBackdrops.shouldAcceptManifest(2, 1);
        assert BrandBackdrops.shouldAcceptManifest(2, 2);
        assert !BrandBackdrops.shouldAcceptManifest(1, 2);

        // Bundled source key includes short SHA-256 so cache/brand-frame-8888 invalidates on APK asset update.
        String kOld = BrandBackdrops.bundledSourceKey("lampa", "111111111111aaaaaaaa");
        String kNew = BrandBackdrops.bundledSourceKey("lampa", "222222222222bbbbbbbb");
        assert !kOld.equals(kNew) : "Bundled source key must change when asset hash changes";
        assert kOld.equals("asset:lampa:111111111111");
        assert BrandBackdrops.bundledSourceKey("lampa", "").equals("asset:lampa");

        // Verify brands/manifest.json revision matches BUNDLED_REVISION and every file/sha256 exists & matches.
        Path manifestPath = Path.of("brands/manifest.json");
        String json = Files.readString(manifestPath, StandardCharsets.UTF_8);
        Matcher revMatcher = Pattern.compile("\"revision\"\\s*:\\s*(\\d+)").matcher(json);
        assert revMatcher.find() : "brands/manifest.json must declare integer revision";
        int manifestRev = Integer.parseInt(revMatcher.group(1));
        assert manifestRev == rev
                : "brands/manifest.json revision (" + manifestRev + ") != BrandBackdrops.BUNDLED_REVISION (" + rev + ")";

        Matcher itemMatcher = Pattern.compile(
                "\"file\"\\s*:\\s*\"([^\"]+)\"\\s*,\\s*\"sha256\"\\s*:\\s*\"([0-9a-f]{64})\"").matcher(json);
        int checked = 0;
        while (itemMatcher.find()) {
            Path file = Path.of(itemMatcher.group(1));
            String expected = itemMatcher.group(2);
            assert Files.isRegularFile(file) : "Missing brand backdrop file: " + file;
            String actual = sha256(file);
            assert expected.equals(actual) : "SHA-256 mismatch for " + file + ": expected " + expected + ", got " + actual;
            checked++;
        }
        assert checked == 28 : "Expected 28 manifest items, checked " + checked;
        System.out.println("BrandBackdrops policy & manifest tests passed (" + checked + " assets, revision " + manifestRev + ")");
    }
}
