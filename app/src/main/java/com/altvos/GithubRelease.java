package com.altvos;

import com.altvos.UpdatePolicy.UpdateError;
import android.content.Context;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.os.Build;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;
import java.io.*;
import java.net.URL;
import java.util.HashMap;
import java.util.function.IntConsumer;
import javax.net.ssl.HttpsURLConnection;

final class GithubRelease {
    private static final String REPO = "glukhsergey/altvOS";
    final String version, notes, url;
    final long size;

    GithubRelease(String json) throws JSONException, IOException {
        JSONObject release = new JSONObject(json);
        if (release.getBoolean("draft") || release.getBoolean("prerelease"))
            throw new UpdateError("安定版リリースではありません");
        String tag = release.getString("tag_name");
        version = UpdatePolicy.version(tag);
        notes = release.isNull("body") ? "" : release.getString("body").trim();
        JSONArray assets = release.getJSONArray("assets");
        HashMap<String, Long> sizes = new HashMap<>();
        for (int i = 0; i < assets.length(); i++) {
            JSONObject asset = assets.getJSONObject(i);
            if ("uploaded".equals(asset.optString("state")))
                sizes.put(asset.getString("name"), asset.getLong("size"));
        }
        String name = UpdatePolicy.select(sizes.keySet(), Build.SUPPORTED_ABIS, version);
        size = name == null ? 0 : sizes.get(name);
        url = "https://github.com/" + REPO + "/releases/download/" + tag + "/" + name;
    }

    private static HttpsURLConnection connect(String address) throws IOException {
        HttpsURLConnection connection = (HttpsURLConnection) new URL(address).openConnection();
        connection.setRequestProperty("User-Agent", "altvOS");
        connection.setConnectTimeout(15000);
        connection.setReadTimeout(30000);
        connection.setUseCaches(false);
        return connection;
    }

    static String latest() throws IOException {
        HttpsURLConnection connection = connect("https://api.github.com/repos/" + REPO + "/releases/latest");
        try {
            int status = connection.getResponseCode();
            if (status == 404) throw new UpdateError("GitHubに利用可能なaltvOSの安定版リリースがまだありません。");
            if (status != 200) throw new UpdateError("GitHubエラー " + status);
            try (InputStream input = connection.getInputStream()) {
                ByteArrayOutputStream data = new ByteArrayOutputStream();
                byte[] buffer = new byte[8192];
                for (int count; (count = input.read(buffer)) != -1;) {
                    if (data.size() + count > 512 * 1024) throw new UpdateError("GitHubの応答が大きすぎます");
                    data.write(buffer, 0, count);
                }
                return data.toString("UTF-8");
            }
        } finally { connection.disconnect(); }
    }

    void download(Context context, File apk, IntConsumer progress) throws Exception {
        if (size <= 0 || size > 512L * 1024 * 1024) throw new UpdateError("対応するAPKがありません");
        HttpsURLConnection connection = connect(url);
        try {
            if (connection.getResponseCode() != 200) throw new UpdateError("GitHubでAPKを利用できません");
            try (InputStream input = connection.getInputStream();
                 FileOutputStream output = new FileOutputStream(apk)) {
                UpdatePolicy.copy(input, output, size, progress);
            }
        } finally { connection.disconnect(); }

        try (java.util.zip.ZipFile zip = new java.util.zip.ZipFile(apk)) {
            boolean compatible = false;
            for (String abi : Build.SUPPORTED_ABIS) {
                if (zip.getEntry("lib/" + abi + "/libaltvos.so") != null) {
                    compatible = true;
                    break;
                }
            }
            if (!compatible) throw new UpdateError("APKがデバイスのアーキテクチャに対応していません");
        } catch (java.util.zip.ZipException invalid) {
            throw new UpdateError("ダウンロードしたAPKが破損しています");
        }

        PackageManager pm = context.getPackageManager();
        int flags = Build.VERSION.SDK_INT >= 28 ? PackageManager.GET_SIGNING_CERTIFICATES : PackageManager.GET_SIGNATURES;
        PackageInfo installed = pm.getPackageInfo(context.getPackageName(), flags);
        PackageInfo candidate = pm.getPackageArchiveInfo(apk.getPath(), flags);
        if (candidate == null || !installed.packageName.equals(candidate.packageName))
            throw new UpdateError("APKが破損しているか、別のアプリのものです");
        if (!version.equals(candidate.versionName) || !UpdatePolicy.newer(version, installed.versionName)
                || code(candidate) <= code(installed))
            throw new UpdateError("APKのバージョンが更新に適していません");
        if (!UpdatePolicy.sameSigners(signers(installed), signers(candidate)))
            throw new UpdateError("APKの署名がインストール済みaltvOSと異なります");
    }

    private static Signature[] signers(PackageInfo info) {
        if (Build.VERSION.SDK_INT < 28) return info.signatures;
        return info.signingInfo == null ? null : info.signingInfo.getApkContentsSigners();
    }

    private static long code(PackageInfo info) {
        return Build.VERSION.SDK_INT >= 28 ? info.getLongVersionCode() : info.versionCode;
    }
}
