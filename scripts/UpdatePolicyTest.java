package com.altvos;

import java.io.*;
import java.util.*;

public final class UpdatePolicyTest {
    private static void rejected(RunnableIO action) throws IOException {
        try {
            action.run();
            throw new AssertionError("Expected rejection");
        } catch (IOException expected) {}
    }
    private interface RunnableIO { void run() throws IOException; }

    public static void main(String[] args) throws IOException {
        assert UpdatePolicy.newer("v0.4.3", "0.4.0");
        assert "altvOS-armeabi-v7a-0.4.3-release.apk".equals(UpdatePolicy.select(
                Set.of("altvOS-armeabi-v7a-0.4.3-release.apk", "altvOS-universal-0.4.3-release.apk",
                       "app-universal-release.apk"), new String[]{"armeabi-v7a"}, "0.4.3"));
        assert UpdatePolicy.newer("v0.10.0", "0.9.9");
        assert UpdatePolicy.newer("1.0.0", "0.99.99");
        assert !UpdatePolicy.newer("v0.2.0", "0.2.0");
        assert !UpdatePolicy.newer("0.1.9", "0.2.0");
        for (String invalid : List.of("v0.3.0-beta", "0.3", "0.03.0", "../0.3.0", "99999999999.0.0"))
            rejected(() -> UpdatePolicy.version(invalid));

        String arm = "altvOS-armeabi-v7a-0.2.0-release.apk", arm64 = "altvOS-arm64-v8a-0.2.0-release.apk";
        String all = "altvOS-universal-0.2.0-release.apk";
        String[] tv = {"armeabi-v7a"};
        assert arm.equals(UpdatePolicy.select(Set.of(arm, all, arm64), tv, "0.2.0"));
        assert arm64.equals(UpdatePolicy.select(Set.of(arm, arm64), new String[]{"arm64-v8a", "armeabi-v7a"}, "0.2.0"));
        assert all.equals(UpdatePolicy.select(Set.of(arm64, all), tv, "0.2.0"));
        assert UpdatePolicy.select(Set.of(arm64, "altvOS-armeabi-v7a-0.2.0-debug.apk"), tv, "0.2.0") == null;
        String legacy = "app-universal-release.apk";
        String legacyArm = "app-armeabi-v7a-release.apk";
        assert arm.equals(UpdatePolicy.select(Set.of(arm, all, legacy), tv, "0.2.0"));
        assert all.equals(UpdatePolicy.select(Set.of(all, legacy), tv, "0.2.0"));
        assert legacyArm.equals(UpdatePolicy.select(Set.of(legacyArm, legacy), tv, "0.2.0"));
        assert legacy.equals(UpdatePolicy.select(Set.of(legacy), tv, "0.2.0"));
        assert UpdatePolicy.select(Set.of(arm, all), tv, "0.2.1") == null;

        assert UpdatePolicy.sameSigners(new String[]{"a","b"}, new String[]{"b","a"});
        assert !UpdatePolicy.sameSigners(new String[]{"a"}, new String[]{"b"});
        assert !UpdatePolicy.sameSigners(new String[]{"a"}, null);
        assert !UpdatePolicy.sameSigners(new String[]{}, new String[]{});

        byte[] bytes = new byte[150000];
        new Random(7).nextBytes(bytes);
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        List<Integer> progress = new ArrayList<>();
        UpdatePolicy.copy(new ByteArrayInputStream(bytes), out, bytes.length, progress::add);
        assert Arrays.equals(bytes, out.toByteArray());
        assert progress.equals(List.of(43, 87, 100));
        for (long size : new long[]{bytes.length - 1, bytes.length + 1})
            rejected(() -> UpdatePolicy.copy(new ByteArrayInputStream(bytes), out, size, i -> {}));
        Thread.currentThread().interrupt();
        rejected(() -> UpdatePolicy.copy(new ByteArrayInputStream(bytes), out, bytes.length, i -> {}));
        Thread.interrupted();
        System.out.println("Update policy checks passed");
    }
}
