package com.altvos;

import java.io.IOException;
import java.io.InputStream;
import java.io.InterruptedIOException;
import java.io.OutputStream;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Set;
import java.util.function.IntConsumer;

final class UpdatePolicy {
    static final class UpdateError extends IOException {
        private static final long serialVersionUID = 1L;
        UpdateError(String message) { super(message); }
    }

    static String version(String tag) throws IOException {
        String value = tag.startsWith("v") ? tag.substring(1) : tag;
        if (!value.matches("(0|[1-9][0-9]{0,8})(\\.(0|[1-9][0-9]{0,8})){2}"))
            throw new UpdateError("update.bad_tag");
        return value;
    }

    static boolean newer(String candidate, String installed) throws IOException {
        String[] a = version(candidate).split("\\.");
        String[] b = version(installed).split("\\.");
        for (int i = 0; i < 3; i++) {
            int diff = Integer.parseInt(a[i]) - Integer.parseInt(b[i]);
            if (diff != 0) return diff > 0;
        }
        return false;
    }

    static String select(Set<String> names, String[] supported, String version) {
        for (String abi : supported) {
            String name = "altvOS-" + abi + "-" + version + "-release.apk";
            if (names.contains(name)) return name;
        }
        String universal = "altvOS-universal-" + version + "-release.apk";
        if (names.contains(universal)) return universal;
        for (String abi : supported) {
            String legacy = "app-" + abi + "-release.apk";
            if (names.contains(legacy)) return legacy;
        }
        String legacyUniversal = "app-universal-release.apk";
        return names.contains(legacyUniversal) ? legacyUniversal : null;
    }

    static <T> boolean sameSigners(T[] a, T[] b) {
        return a != null && b != null && a.length > 0 && a.length == b.length
                && new HashSet<>(Arrays.asList(a)).equals(new HashSet<>(Arrays.asList(b)));
    }

    static void copy(InputStream input, OutputStream output, long size, IntConsumer progress)
            throws IOException {
        byte[] buffer = new byte[65536];
        long total = 0;
        int previous = -1;
        for (int count; (count = input.read(buffer)) != -1;) {
            if (Thread.currentThread().isInterrupted()) throw new InterruptedIOException();
            total += count;
            if (total > size) throw new UpdateError("update.size_mismatch");
            output.write(buffer, 0, count);
            int percent = (int) (total * 100 / size);
            if (percent != previous) progress.accept(percent);
            previous = percent;
        }
        if (total != size) throw new UpdateError("update.interrupted");
    }
}
