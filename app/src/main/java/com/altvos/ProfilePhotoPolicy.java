package com.altvos;

import java.net.URI;

// JSON decoding belongs to Android. Keep URL normalization independently testable.
final class ProfilePhotoPolicy {
    static boolean acceptSelection(boolean ok, String type, String name) {
        return ok && "com.google".equals(type) && name != null && !name.isEmpty();
    }

    static String pictureUrl(String value) {
        if (value == null) return null;
        if (value.startsWith("http://")) value = "https://" + value.substring(7);
        if (!value.startsWith("https://")) return null;
        URI uri;
        try { uri = URI.create(value); }
        catch (IllegalArgumentException invalid) { return null; }
        String host = uri.getHost();
        if (host == null || uri.getUserInfo() != null) return null;
        if (!host.equals("googleusercontent.com") && !host.endsWith(".googleusercontent.com"))
            return value;
        int end = value.length();
        if (uri.getRawFragment() != null) end = value.indexOf('#');
        if (uri.getRawQuery() != null) end = value.indexOf('?');
        String path = value.substring(0, end);
        int size = path.lastIndexOf("=s");
        if (size > path.lastIndexOf('/') && path.substring(size).matches("=s[0-9]+(-[a-zA-Z0-9]+)*"))
            path = path.substring(0, size);
        return path + "=s192-c" + value.substring(end);
    }
}
