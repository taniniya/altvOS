package com.altvos;

import android.Manifest;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothManager;
import android.bluetooth.BluetoothProfile;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioTrack;
import android.net.wifi.WifiInfo;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.SystemClock;

import java.io.IOException;
import java.lang.reflect.Method;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.NetworkInterface;
import java.util.ArrayDeque;
import java.util.Arrays;
import java.util.Collections;
import java.util.Enumeration;
import java.util.List;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicLong;

/**
 * 「スピーカーモード」: この端末をネットワークスピーカーとして使うための受信部。
 *
 * <p>正直な前提（重要）:
 * アプリ単体で Bluetooth A2DP <em>sink</em>（スマホから音を受ける側）になる公開 API は
 * Android に存在しない。A2DP sink ロールが有効かどうかは端末の Bluetooth スタックの
 * システム設定（車載機・TV 向けイメージ等でのみ有効なことが多い）で決まり、通常アプリは
 * それを有効化できない。本クラスは隠しプロファイル id 11 (A2DP_SINK) への
 * {@code getProfileProxy} をリフレクションで試し、検出可能リクエストも出すが、
 * プロキシが取れても「スマホから音が受けられる」保証にはならない。取れなければ
 * status は「Bluetooth受信はこの端末では不可、Wi-Fi受信のみ」と正直に表示する。
 * 実際に音を受ける主経路は下記の Wi-Fi (UDP) 受信である。
 *
 * <p>Wi-Fi 受信フォーマット（これが仕様の全て。ハンドシェイク無し）:
 * <ul>
 *   <li>UDP ポート {@value #PORT}、生 PCM: signed 16-bit little-endian (s16le)、
 *       44100 Hz、ステレオ interleaved (L,R,L,R…)。1フレーム = 4 バイト。</li>
 *   <li>ヘッダ・認証・暗号化は一切無い。LAN 内専用。ポート開放して外部に晒さないこと
 *       （LAN 内の誰でも音を鳴らせてしまう）。</li>
 *   <li>パケット長は 4 の倍数が望ましい（余りは切り捨てる）。送信元は最初の1台に
 *       ロックされ、3秒無音が続くと次の送信元に切り替わる。</li>
 *   <li>受信側は約250ms のジッタバッファを溜めてから再生し、キューが約600ms を
 *       超えたら古い音から捨てる（遅延が際限なく増えないようにするため）。
 *       実時間より速く送り続けると古い部分が捨てられるので、ファイル送信では
 *       {@code -re} を付けること。</li>
 * </ul>
 *
 * <p>送信例 (ffmpeg):
 * <pre>
 * ffmpeg -re -i in.mp3 -f s16le -ar 44100 -ac 2 udp://&lt;この端末のIP&gt;:4711
 * # パケットを大きめにしたい場合: udp://&lt;IP&gt;:4711?pkt_size=4096
 * </pre>
 *
 * <p>必要な権限は既存マニフェストにあるものだけを使う:
 * INTERNET / ACCESS_WIFI_STATE / BLUETOOTH (maxSdk 30) / BLUETOOTH_CONNECT。
 * API 31+ で BLUETOOTH_CONNECT が未許可なら開始時に許可リクエストを出すが、
 * Bluetooth の試行は次回開始時になる（その旨 status に表示する）。
 *
 * <p>ライフサイクル: Activity 破棄時は {@link #stop()} を呼ぶこと（冪等）。
 * {@link #toggle()} の停止側はスレッド終了待ちで短時間（通常200ms未満、最悪約1秒）
 * ブロックしうるので、可能なら UI スレッド以外から呼ぶこと。
 * 画面消灯・Doze 中は UDP 受信が止まる場合がある（WakeLock は取得しない）。
 */
final class Speaker {
    static final int PORT = 4711;
    /** BluetoothProfile.A2DP_SINK は隠し定数。値は 11。 */
    private static final int PROFILE_A2DP_SINK = 11;
    private static final int DISCOVERABLE_SECONDS = 300;
    /** BLUETOOTH_CONNECT 許可リクエスト用。LauncherActivity 側で拾わなくても害はない。 */
    static final int REQUEST_BLUETOOTH = 4711;

    private static final int SAMPLE_RATE = 44100;
    private static final int FRAME_BYTES = 4; // s16le x 2ch
    private static final int PREBUFFER_BYTES = SAMPLE_RATE * FRAME_BYTES / 4;      // 約250ms
    private static final int MAX_QUEUED_BYTES = SAMPLE_RATE * FRAME_BYTES * 3 / 5; // 約600ms
    private static final long SENDER_LOCK_MS = 3000;
    private static final long REPRIME_SILENCE_MS = 600;

    private final LauncherActivity host;
    private final Object lock = new Object();
    private volatile Session session;
    private volatile String lastMessage = "スピーカーモード: オフ";
    // status() が高頻度で呼ばれても重くならないよう IP 取得を少しキャッシュする。
    private volatile String cachedIp;
    private volatile long cachedIpAt = -10000;

    Speaker(LauncherActivity host) { this.host = host; }

    /** 開始/停止を切り替え、UI 表示用の日本語ステータスを返す。 */
    String toggle() {
        synchronized (lock) {
            return session == null ? startLocked() : stopLocked();
        }
    }

    /** 冪等な停止。Activity の onDestroy 等から呼ぶ。 */
    void stop() {
        synchronized (lock) {
            if (session != null) stopLocked();
        }
    }

    boolean active() {
        Session s = session;
        return s != null && s.running;
    }

    /** 現在のステータス1行。稼働中は IP:port を含む。副作用なし。 */
    String status() {
        Session s = session;
        if (s == null) return lastMessage;
        String ip = cachedLanIp();
        StringBuilder b = new StringBuilder();
        b.append("スピーカー受信中 udp://").append(ip != null ? ip : "0.0.0.0").append(':').append(PORT);
        if (ip == null) b.append("（IP取得不可・ネットワーク未接続？）");
        b.append("（PCM s16le 44.1kHz ステレオ）/ ");
        long packets = s.packets.get();
        long last = s.lastPacketAt;
        if (packets == 0 || last == 0) {
            b.append("送信待ち");
        } else {
            long agoMs = SystemClock.elapsedRealtime() - last;
            if (agoMs < 2000) {
                b.append(s.senderIp).append(" から受信中（").append(packets).append("パケット）");
            } else {
                b.append("待受中（最後の受信 ").append(agoMs / 1000).append("秒前・")
                        .append(packets).append("パケット）");
            }
        }
        b.append(" / ").append(s.btNote);
        if (s.discoverableRequested) {
            Boolean discoverable = isDiscoverable(s);
            if (discoverable == null) {
                b.append(" / 検出可能リクエスト送信済み（要承認）");
            } else if (discoverable) {
                b.append(" / Bluetooth検出可能中");
            } else {
                b.append(" / 検出可能リクエスト送信済み（未承認か期限切れ）");
            }
        }
        return b.toString();
    }

    // ---- session -----------------------------------------------------------

    /** 1回の稼働分の資源。スレッドは自分の Session だけを触るので、停止と競合しない。 */
    private static final class Session {
        final DatagramSocket socket;
        final AudioTrack track;
        final ArrayBlockingQueue<byte[]> queue = new ArrayBlockingQueue<>(256);
        final AtomicLong queuedBytes = new AtomicLong();
        final AtomicLong packets = new AtomicLong();
        final AtomicLong dropped = new AtomicLong();
        final AtomicLong ignoredOtherSender = new AtomicLong();
        volatile boolean running = true;
        volatile String senderIp;
        volatile long lastPacketAt;
        volatile String btNote = "Bluetooth: 確認中…";
        volatile boolean discoverableRequested;
        volatile Boolean discoverableCache;
        volatile long discoverableCheckedAt = -10000;
        volatile BluetoothAdapter adapter;
        volatile Object btProxy;
        volatile boolean btClosed;
        volatile Object focusRequest; // AudioFocusRequest (API 26+)、それ未満は null
        Thread receiver;
        Thread player;

        Session(DatagramSocket socket, AudioTrack track) {
            this.socket = socket;
            this.track = track;
        }
    }

    private String startLocked() {
        DatagramSocket socket = null;
        AudioTrack track = null;
        try {
            socket = new DatagramSocket(null);
            socket.setReuseAddress(true);
            try {
                socket.setReceiveBufferSize(256 * 1024);
            } catch (Exception ignored) {
                // 端末側で上限に丸められるだけ。致命的ではない。
            }
            socket.bind(new InetSocketAddress(PORT));

            int minBuffer = AudioTrack.getMinBufferSize(SAMPLE_RATE,
                    AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_16BIT);
            if (minBuffer <= 0) throw new IOException("AudioTrack の最小バッファ取得失敗: " + minBuffer);
            int trackBuffer = Math.max(minBuffer, SAMPLE_RATE * FRAME_BYTES / 5); // 約200ms以上
            track = new AudioTrack.Builder()
                    .setAudioAttributes(new AudioAttributes.Builder()
                            .setUsage(AudioAttributes.USAGE_MEDIA)
                            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                            .build())
                    .setAudioFormat(new AudioFormat.Builder()
                            .setSampleRate(SAMPLE_RATE)
                            .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                            .build())
                    .setBufferSizeInBytes(trackBuffer)
                    .setTransferMode(AudioTrack.MODE_STREAM)
                    .build();
            if (track.getState() != AudioTrack.STATE_INITIALIZED) {
                throw new IOException("AudioTrack 初期化失敗 (state=" + track.getState() + ")");
            }
        } catch (Exception e) {
            closeQuietly(socket);
            if (track != null) {
                try { track.release(); } catch (Exception ignored) { }
            }
            lastMessage = "スピーカー開始失敗: UDP " + PORT + " を開けません（使用中かも）: " + e;
            return lastMessage;
        }

        Session s = new Session(socket, track);
        session = s;
        requestAudioFocus(s);
        s.receiver = new Thread(() -> receiveLoop(s), "altvos-speaker-rx");
        s.player = new Thread(() -> playLoop(s), "altvos-speaker-play");
        s.receiver.setDaemon(true);
        s.player.setDaemon(true);
        s.receiver.start();
        s.player.start();
        tryBluetooth(s);
        return status();
    }

    private String stopLocked() {
        Session s = session;
        session = null;
        lastMessage = "スピーカー停止中…";
        s.running = false;
        s.btClosed = true;
        closeQuietly(s.socket); // receive() のブロックを解く
        if (s.receiver != null) s.receiver.interrupt();
        if (s.player != null) s.player.interrupt();
        try { s.track.pause(); } catch (Exception ignored) { }
        try { s.track.flush(); } catch (Exception ignored) { } // write() のブロックを解く
        joinQuietly(s.receiver, 400);
        joinQuietly(s.player, 600);
        try { s.track.stop(); } catch (Exception ignored) { }
        try { s.track.release(); } catch (Exception ignored) { }
        s.queue.clear();
        abandonAudioFocus(s);
        closeBluetoothProxy(s);
        lastMessage = "スピーカーモード停止（受信 " + s.packets.get() + "パケット"
                + (s.dropped.get() > 0 ? "・破棄 " + s.dropped.get() : "") + "）";
        return lastMessage;
    }

    // ---- Wi-Fi (UDP) 受信と再生 ---------------------------------------------

    private void receiveLoop(Session s) {
        byte[] buffer = new byte[65536];
        while (s.running) {
            DatagramPacket packet = new DatagramPacket(buffer, buffer.length);
            try {
                s.socket.receive(packet);
            } catch (IOException e) {
                if (!s.running || s.socket.isClosed()) break;
                sleepQuietly(50); // 一時的エラーで空回りしない
                continue;
            }
            int length = packet.getLength() & ~(FRAME_BYTES - 1); // フレーム境界に切り捨て
            if (length <= 0 || packet.getAddress() == null) continue;
            String sender = packet.getAddress().getHostAddress();
            long now = SystemClock.elapsedRealtime();
            // 送信元ロック: 最初の1台だけ受ける。無音が続いたら次の送信元に譲る。
            if (s.senderIp != null && !s.senderIp.equals(sender)
                    && now - s.lastPacketAt < SENDER_LOCK_MS) {
                s.ignoredOtherSender.incrementAndGet();
                continue;
            }
            byte[] chunk = Arrays.copyOf(buffer, length);
            // キューが上限を超えたら古い音から捨てて遅延を抑える。
            while (s.queuedBytes.get() + length > MAX_QUEUED_BYTES) {
                byte[] oldest = s.queue.poll();
                if (oldest == null) break;
                s.queuedBytes.addAndGet(-oldest.length);
                s.dropped.incrementAndGet();
            }
            if (s.queue.offer(chunk)) {
                s.queuedBytes.addAndGet(length);
            } else {
                s.dropped.incrementAndGet();
            }
            s.senderIp = sender;
            s.lastPacketAt = now;
            s.packets.incrementAndGet();
        }
    }

    private void playLoop(Session s) {
        ArrayDeque<byte[]> pending = new ArrayDeque<>();
        long pendingBytes = 0;
        long lastChunkAt = 0;
        boolean primed = false;
        while (s.running) {
            byte[] chunk;
            try {
                chunk = s.queue.poll(50, TimeUnit.MILLISECONDS);
            } catch (InterruptedException e) {
                if (!s.running) break;
                continue;
            }
            long now = SystemClock.elapsedRealtime();
            if (chunk != null) {
                s.queuedBytes.addAndGet(-chunk.length);
                pending.addLast(chunk);
                pendingBytes += chunk.length;
                lastChunkAt = now;
            }
            if (!primed) {
                // ジッタバッファが溜まるか、短い音が途切れたら再生開始。
                if (pendingBytes >= PREBUFFER_BYTES
                        || (pendingBytes > 0 && now - lastChunkAt > 300)) {
                    try {
                        s.track.play();
                        primed = true;
                    } catch (IllegalStateException e) {
                        pending.clear();
                        pendingBytes = 0;
                        sleepQuietly(200);
                    }
                }
                if (!primed) continue;
            }
            boolean writeFailed = false;
            while (s.running && !pending.isEmpty()) {
                byte[] data = pending.pollFirst();
                pendingBytes -= data.length;
                int offset = 0;
                while (s.running && offset < data.length) {
                    int written = s.track.write(data, offset, data.length - offset);
                    if (written < 0) { // ERROR_* 。ルート変更や停止時など。
                        writeFailed = true;
                        break;
                    }
                    offset += written;
                }
                if (writeFailed) break;
            }
            if (writeFailed) {
                primed = false;
                pending.clear();
                pendingBytes = 0;
                try { s.track.pause(); } catch (Exception ignored) { }
                try { s.track.flush(); } catch (Exception ignored) { }
                sleepQuietly(200);
                continue;
            }
            // 送信が止まったら一度止めて、次回また溜めてから鳴らす（プチプチ音防止）。
            if (primed && pending.isEmpty() && s.queue.isEmpty()
                    && lastChunkAt != 0 && now - lastChunkAt > REPRIME_SILENCE_MS) {
                try { s.track.pause(); } catch (Exception ignored) { }
                try { s.track.flush(); } catch (Exception ignored) { }
                primed = false;
            }
        }
    }

    // ---- Bluetooth (ベストエフォート、正直表示) ------------------------------

    private void tryBluetooth(Session s) {
        BluetoothAdapter adapter;
        try {
            BluetoothManager manager =
                    (BluetoothManager) host.getSystemService(Context.BLUETOOTH_SERVICE);
            adapter = manager != null ? manager.getAdapter() : null;
        } catch (Exception e) {
            adapter = null;
        }
        if (adapter == null) {
            s.btNote = "Bluetooth受信はこの端末では不可、Wi-Fi受信のみ（Bluetooth非搭載）";
            return;
        }
        s.adapter = adapter;

        if (Build.VERSION.SDK_INT >= 31
                && host.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT)
                        != PackageManager.PERMISSION_GRANTED) {
            s.btNote = "Bluetooth受信はこの端末では不可、Wi-Fi受信のみ"
                    + "（BLUETOOTH_CONNECT未許可・許可後に再起動で再試行）";
            host.runOnUiThread(() -> {
                try {
                    host.requestPermissions(
                            new String[]{Manifest.permission.BLUETOOTH_CONNECT}, REQUEST_BLUETOOTH);
                } catch (Exception ignored) { }
            });
            return;
        }

        boolean enabled;
        try {
            enabled = adapter.isEnabled();
        } catch (SecurityException e) {
            enabled = false;
        }
        if (!enabled) {
            // 勝手に有効化はしない（API 33+ ではアプリから有効化もできない）。
            s.btNote = "Bluetooth受信はこの端末では不可、Wi-Fi受信のみ（Bluetoothがオフ）";
            return;
        }

        // 隠しプロファイル A2DP_SINK (11) へのプロキシ取得を試す。
        // 取れても音声受信の保証にはならない（クラス冒頭参照）。
        boolean requested = false;
        try {
            BluetoothProfile.ServiceListener listener = new BluetoothProfile.ServiceListener() {
                @Override public void onServiceConnected(int profile, BluetoothProfile proxy) {
                    if (profile != PROFILE_A2DP_SINK) return;
                    if (s.btClosed || !s.running) {
                        closeProfileProxy(s.adapter, proxy); // 停止後に届いたら即閉じる
                        return;
                    }
                    s.btProxy = proxy;
                    s.btNote = "Bluetooth: A2DP_SINKプロキシ取得済み"
                            + "（音声受信は端末のBluetooth設定依存・未保証）"
                            + connectedDevicesNote(proxy);
                }

                @Override public void onServiceDisconnected(int profile) {
                    if (profile != PROFILE_A2DP_SINK) return;
                    s.btProxy = null;
                    if (s.running && !s.btClosed) {
                        s.btNote = "Bluetooth受信はこの端末では不可、Wi-Fi受信のみ"
                                + "（A2DP_SINK切断）";
                    }
                }
            };
            Method getProfileProxy = BluetoothAdapter.class.getMethod(
                    "getProfileProxy", Context.class, BluetoothProfile.ServiceListener.class, int.class);
            Object result = getProfileProxy.invoke(
                    adapter, host.getApplicationContext(), listener, PROFILE_A2DP_SINK);
            requested = Boolean.TRUE.equals(result);
        } catch (Exception e) {
            requested = false;
        }
        if (!requested) {
            s.btNote = "Bluetooth受信はこの端末では不可、Wi-Fi受信のみ"
                    + "（A2DP_SINKプロキシ取得失敗）";
        }
        // requested の場合は onServiceConnected / 切断で btNote が更新される。
        // どちらも来なければ「確認中…」のままになるが、それも正直な状態表示である。

        requestDiscoverable(s, adapter);
    }

    private void requestDiscoverable(Session s, BluetoothAdapter adapter) {
        s.discoverableRequested = true;
        host.runOnUiThread(() -> {
            try {
                Intent intent = new Intent(BluetoothAdapter.ACTION_REQUEST_DISCOVERABLE);
                intent.putExtra(BluetoothAdapter.EXTRA_DISCOVERABLE_DURATION, DISCOVERABLE_SECONDS);
                host.startActivity(intent); // システムの承認ダイアログが出る。承認はユーザー次第。
            } catch (Exception e) {
                s.discoverableRequested = false;
                if (s.running) {
                    s.btNote = s.btNote + "（検出可能リクエスト失敗）";
                }
            }
        });
    }

    /** 実際に検出可能かどうか。読めなければ null（推測で成功と言わない）。2秒キャッシュ。 */
    private Boolean isDiscoverable(Session s) {
        long now = SystemClock.elapsedRealtime();
        if (now - s.discoverableCheckedAt < 2000) return s.discoverableCache;
        BluetoothAdapter adapter = s.adapter;
        Boolean result = null;
        if (adapter != null) {
            try {
                result = adapter.getScanMode()
                        == BluetoothAdapter.SCAN_MODE_CONNECTABLE_DISCOVERABLE;
            } catch (Exception e) {
                result = null;
            }
        }
        s.discoverableCache = result;
        s.discoverableCheckedAt = now;
        return result;
    }

    /** 隠しメソッド getConnectedDevices が読めた場合だけ台数を添える。 */
    private String connectedDevicesNote(Object proxy) {
        try {
            Method m = proxy.getClass().getMethod("getConnectedDevices");
            Object devices = m.invoke(proxy);
            if (devices instanceof List) {
                return "・接続中" + ((List<?>) devices).size() + "台";
            }
        } catch (Exception ignored) {
            // 隠しAPI制限で読めないのが普通。台数は表示しない。
        }
        return "";
    }

    private void closeBluetoothProxy(Session s) {
        Object proxy = s.btProxy;
        s.btProxy = null;
        if (proxy != null) closeProfileProxy(s.adapter, proxy);
        // プロキシ未着のまま停止した場合、後から届いた分はリスナ側で閉じる。
    }

    private static void closeProfileProxy(BluetoothAdapter adapter, Object proxy) {
        if (adapter == null || proxy == null) return;
        try {
            Method close = BluetoothAdapter.class.getMethod(
                    "closeProfileProxy", int.class, BluetoothProfile.class);
            close.invoke(adapter, PROFILE_A2DP_SINK, proxy);
        } catch (Exception ignored) {
            // 閉じられなくてもプロセス内リーク程度。次回開始で取り直す。
        }
    }

    // ---- audio focus / IP / 小物 --------------------------------------------

    private final AudioManager.OnAudioFocusChangeListener focusListener = change -> {
        // 奪われても勝手に止めない（スピーカー用途では鳴り続ける方が分かりやすい）。
        // フォーカス取得自体は「今このアプリが音を出す」宣言として行う。
    };

    private void requestAudioFocus(Session s) {
        try {
            AudioManager audio = (AudioManager) host.getSystemService(Context.AUDIO_SERVICE);
            if (audio == null) return;
            if (Build.VERSION.SDK_INT >= 26) {
                AudioFocusRequest request = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                        .setAudioAttributes(new AudioAttributes.Builder()
                                .setUsage(AudioAttributes.USAGE_MEDIA)
                                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                                .build())
                        .setOnAudioFocusChangeListener(focusListener)
                        .build();
                s.focusRequest = request;
                audio.requestAudioFocus(request);
            } else {
                audio.requestAudioFocus(focusListener, AudioManager.STREAM_MUSIC,
                        AudioManager.AUDIOFOCUS_GAIN);
            }
        } catch (Exception ignored) {
            // フォーカスが取れなくても受信・再生自体は続ける。
        }
    }

    private void abandonAudioFocus(Session s) {
        try {
            AudioManager audio = (AudioManager) host.getSystemService(Context.AUDIO_SERVICE);
            if (audio == null) return;
            if (Build.VERSION.SDK_INT >= 26 && s.focusRequest instanceof AudioFocusRequest) {
                audio.abandonAudioFocusRequest((AudioFocusRequest) s.focusRequest);
            } else {
                audio.abandonAudioFocus(focusListener);
            }
        } catch (Exception ignored) { }
        s.focusRequest = null;
    }

    private String cachedLanIp() {
        long now = SystemClock.elapsedRealtime();
        if (now - cachedIpAt < 2000) return cachedIp;
        String ip = lanIp(host);
        cachedIp = ip;
        cachedIpAt = now;
        return ip;
    }

    /** LAN の IPv4 アドレス。WifiManager 優先、ダメなら NetworkInterface を走査。無ければ null。 */
    private static String lanIp(Context context) {
        try {
            WifiManager wifi = (WifiManager) context.getApplicationContext()
                    .getSystemService(Context.WIFI_SERVICE);
            if (wifi != null) {
                WifiInfo info = wifi.getConnectionInfo();
                int ip = info != null ? info.getIpAddress() : 0;
                if (ip != 0) {
                    return (ip & 0xff) + "." + ((ip >> 8) & 0xff) + "."
                            + ((ip >> 16) & 0xff) + "." + ((ip >> 24) & 0xff);
                }
            }
        } catch (Exception ignored) {
            // 下の走査にフォールバック。
        }
        String best = null;
        int bestScore = Integer.MAX_VALUE;
        try {
            Enumeration<NetworkInterface> interfaces = NetworkInterface.getNetworkInterfaces();
            if (interfaces == null) return null;
            for (NetworkInterface ni : Collections.list(interfaces)) {
                if (!ni.isUp() || ni.isLoopback()) continue;
                String name = ni.getName() != null ? ni.getName() : "";
                int score;
                if (name.startsWith("wlan")) score = 0;
                else if (name.startsWith("eth")) score = 1;
                else if (name.startsWith("en")) score = 2;
                else if (name.startsWith("tun") || name.startsWith("ppp")) score = 9; // VPN は後回し
                else score = 3;
                Enumeration<InetAddress> addresses = ni.getInetAddresses();
                while (addresses.hasMoreElements()) {
                    InetAddress address = addresses.nextElement();
                    if (!(address instanceof Inet4Address) || address.isLoopbackAddress()) continue;
                    int s = score + (address.isSiteLocalAddress() ? 0 : 5)
                            + (address.isLinkLocalAddress() ? 5 : 0);
                    if (s < bestScore) {
                        bestScore = s;
                        best = address.getHostAddress();
                    }
                }
            }
        } catch (Exception ignored) {
            // 取得不可として扱う。
        }
        return best;
    }

    private static void closeQuietly(DatagramSocket socket) {
        if (socket != null) {
            try { socket.close(); } catch (Exception ignored) { }
        }
    }

    private static void joinQuietly(Thread thread, long timeoutMs) {
        if (thread == null) return;
        try {
            thread.join(timeoutMs);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }

    private static void sleepQuietly(long ms) {
        try {
            Thread.sleep(ms);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }
}
