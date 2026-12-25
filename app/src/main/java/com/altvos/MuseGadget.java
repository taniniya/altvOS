package com.altvos;

import android.Manifest;
import android.app.AlertDialog;
import android.content.pm.PackageManager;
import android.os.Build;
import android.widget.Toast;
import com.altvos.muse.MuseGadgetCallbacks;
import com.altvos.muse.MuseGadgetCore;
import java.util.ArrayList;
import java.util.List;

// Thin Java facade over com.altvos.muse.MuseGadgetCore (Kotlin protocol
// layer ported from echo-muse; see NOTICE-muse-gadget.md). Owns dialogs,
// runtime permissions, and the state text shown in Settings / the overlay.
// The SDK token is never logged and never prefilled into the editor.
final class MuseGadget implements MuseGadgetCallbacks {
    static final int REQUEST_BLE = 92;
    static final int REQUEST_MIC_CALL = 93;

    interface Listener {
        void onTranscript(String text, boolean done);
        void onCallPhase(String phase);
        void onCallEnded(String reason);
        void onStatus(String status);
    }

    private final LauncherActivity host;
    private final MuseGadgetCore core;
    private volatile String state = "unpaired";
    private volatile String status = "";
    private volatile Listener listener;
    private volatile boolean pendingPairing;
    private volatile boolean pendingCall;
    private AlertDialog pairingDialog; // UI thread only
    private String pairingName = "";

    MuseGadget(LauncherActivity host) {
        this.host = host;
        core = new MuseGadgetCore(host, this);
        core.start();
        state = core.state();
    }

    void setListener(Listener listener) { this.listener = listener; }
    boolean isPaired() { return core.isPaired(); }
    boolean hasSdkToken() { return core.hasSdkToken(); }
    boolean isInCall() { return core.isInCall(); }
    String state() { return state; }
    String status() { return status; }

    String settingsValue() {
        switch (core.state()) {
            case "pairing": return Language.t("settings.muse_pairing");
            case "in-call": return Language.t("settings.muse_in_call");
            case "ready": return Language.t("settings.muse_connected");
            case "connecting": return Language.t("settings.muse_connecting");
            case "paired": {
                String user = core.pairedUsername();
                return Language.t("settings.muse_paired")
                        + (user.isEmpty() ? "" : " (" + user + ")");
            }
            default: return Language.t("settings.muse_unpaired");
        }
    }

    // ---- Pairing flow ------------------------------------------------------

    void promptPairing() {
        host.runOnUiThread(() -> {
            if (host.isFinishing() || host.isDestroyed()) return;
            if (core.isPairing()) {
                showPairingDialog(core.bleName());
                return;
            }
            if (core.isPaired()) {
                String user = core.pairedUsername();
                new AlertDialog.Builder(host)
                        .setTitle(Language.t("settings.muse_pair"))
                        .setMessage(settingsValue()
                                + (user.isEmpty() ? "" : "\n" + user)
                                + "\n" + core.bleName())
                        .setItems(new String[]{"再ペアリング", "SDKトークンを変更", "ペアリング解除"},
                                (dialog, which) -> {
                                    if (which == 0) beginPairing();
                                    else if (which == 1) promptToken(null);
                                    else {
                                        core.unpair();
                                        Toast.makeText(host, "ペアリングを解除しました",
                                                Toast.LENGTH_SHORT).show();
                                    }
                                })
                        .setNegativeButton(Language.t("dialog.cancel"), null)
                        .show();
                return;
            }
            if (!core.hasSdkToken()) promptToken(this::beginPairing);
            else beginPairing();
        });
    }

    private void promptToken(Runnable afterSave) {
        Assistant.showEditor(host, "Muse SDKトークン",
                "gadgets.muse.ai/settings/sdk-tokens で発行した mgst_... トークンを入力してください。"
                        + "トークンはこの端末内にのみ保存されます。",
                "mgst_...", "", true, "保存",
                core.hasSdkToken() ? "削除" : null,
                () -> {
                    core.clearSdkToken();
                    Toast.makeText(host, "SDKトークンを削除しました", Toast.LENGTH_SHORT).show();
                },
                value -> {
                    try {
                        core.saveSdkToken(value.trim());
                    } catch (IllegalArgumentException invalid) {
                        Toast.makeText(host,
                                "トークンの形式が正しくありません（mgst_... を確認してください）",
                                Toast.LENGTH_LONG).show();
                        return;
                    }
                    Toast.makeText(host, "SDKトークンを保存しました", Toast.LENGTH_SHORT).show();
                    if (afterSave != null) afterSave.run();
                });
    }

    private void beginPairing() {
        if (!core.hasSdkToken()) {
            promptToken(this::beginPairing);
            return;
        }
        String[] missing = missingBlePermissions();
        if (missing.length > 0) {
            pendingPairing = true;
            host.requestPermissions(missing, REQUEST_BLE);
            return;
        }
        startPairingNow();
    }

    private String[] missingBlePermissions() {
        if (Build.VERSION.SDK_INT < 31) return new String[0];
        List<String> missing = new ArrayList<>();
        for (String permission : new String[]{
                Manifest.permission.BLUETOOTH_ADVERTISE,
                Manifest.permission.BLUETOOTH_CONNECT,
                Manifest.permission.BLUETOOTH_SCAN}) {
            if (host.checkSelfPermission(permission) != PackageManager.PERMISSION_GRANTED)
                missing.add(permission);
        }
        return missing.toArray(new String[0]);
    }

    private void startPairingNow() {
        try {
            String name = core.startPairing(600);
            showPairingDialog(name);
        } catch (RuntimeException failed) {
            String message = failed.getMessage();
            Toast.makeText(host, "ペアリングを開始できませんでした"
                    + (message == null || message.isEmpty() ? "" : ": " + message),
                    Toast.LENGTH_LONG).show();
        }
    }

    private void showPairingDialog(String name) {
        host.runOnUiThread(() -> {
            if (host.isFinishing() || host.isDestroyed()) return;
            pairingName = name;
            if (pairingDialog != null && pairingDialog.isShowing()) {
                pairingDialog.setMessage(pairingMessage(status));
                return;
            }
            pairingDialog = new AlertDialog.Builder(host)
                    .setTitle(Language.t("settings.muse_pair"))
                    .setMessage(pairingMessage(status))
                    .setPositiveButton("中止", (dialog, which) -> core.stopPairing())
                    .setNegativeButton("閉じる", null)
                    .setOnDismissListener(dialog -> pairingDialog = null)
                    .show();
        });
    }

    private String pairingMessage(String detail) {
        return "スマホのMuseアプリで:\n"
                + "1. Developer mode を有効化\n"
                + "2. Allow community devices をオン\n"
                + "3. Add Device から「" + pairingName + "」を選ぶ\n\n"
                + "このまま待ってください（10分間受付）。\n"
                + "状態: " + (detail == null || detail.isEmpty() ? "BLEペアリング待機中" : detail);
    }

    // ---- Voice call --------------------------------------------------------

    boolean startVoiceCall() {
        if (!core.isPaired()) return false;
        if (core.isInCall()) return true;
        if (host.checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                != PackageManager.PERMISSION_GRANTED) {
            pendingCall = true;
            host.runOnUiThread(() -> {
                if (!host.isFinishing() && !host.isDestroyed())
                    host.requestPermissions(
                            new String[]{Manifest.permission.RECORD_AUDIO}, REQUEST_MIC_CALL);
            });
            return true;
        }
        return core.startVoiceCall();
    }

    void stopVoiceCall() {
        pendingCall = false;
        core.hangupCall("user_hangup");
    }

    void onPermissionResult(int request, int[] results) {
        boolean granted = results.length > 0;
        for (int result : results)
            if (result != PackageManager.PERMISSION_GRANTED) granted = false;
        if (request == REQUEST_BLE) {
            boolean pending = pendingPairing;
            pendingPairing = false;
            if (granted && pending) startPairingNow();
            else if (pending)
                Toast.makeText(host, "Bluetoothの許可が必要です", Toast.LENGTH_LONG).show();
        } else if (request == REQUEST_MIC_CALL) {
            boolean pending = pendingCall;
            pendingCall = false;
            if (granted && pending) core.startVoiceCall();
            else if (pending && listener != null)
                listener.onStatus("マイクの許可が必要です。許可するか、文字入力でコマンドを送ってください。");
        }
    }

    // ---- MuseGadgetCallbacks (background threads) --------------------------

    @Override public void onLinkState(String nextState, String nextStatus) {
        state = nextState;
        status = nextStatus == null ? "" : nextStatus;
        if (listener != null) listener.onStatus(status);
    }

    @Override public void onPairingStatus(String message) {
        status = message == null ? "" : message;
        host.runOnUiThread(() -> {
            if (pairingDialog != null && pairingDialog.isShowing())
                pairingDialog.setMessage(pairingMessage(status));
        });
    }

    @Override public void onPaired(String username) {
        host.runOnUiThread(() -> {
            if (pairingDialog != null) pairingDialog.dismiss();
            Toast.makeText(host, "Museとペアリングしました", Toast.LENGTH_LONG).show();
        });
    }

    @Override public void onPairingClosed(String reason) {
        host.runOnUiThread(() -> {
            if (pairingDialog != null) pairingDialog.dismiss();
            if (reason != null && !reason.isEmpty()
                    && !reason.contains("ペアリングが完了しました"))
                Toast.makeText(host, reason, Toast.LENGTH_LONG).show();
        });
    }

    @Override public void onTranscript(String text, boolean done) {
        if (listener != null) listener.onTranscript(text, done);
    }

    @Override public void onCallPhase(String phase) {
        if (listener != null) listener.onCallPhase(phase);
    }

    @Override public void onCallEnded(String reason) {
        if (listener != null) listener.onCallEnded(reason);
    }
}
