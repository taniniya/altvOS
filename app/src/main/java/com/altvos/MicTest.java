package com.altvos;

import android.Manifest;
import android.content.pm.PackageManager;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.MediaRecorder;

// Microphone test: live input level from AudioRecord RMS, polled by Slint
// through LauncherActivity.featureState. Releases the mic on close/pause.
final class MicTest {
    static final int REQUEST_MIC = 92;
    private final LauncherActivity host;
    private volatile boolean open;
    private volatile float level; // 0..1, dB-scaled
    private volatile float peak;  // 0..1, decays slowly
    private volatile String status = "";
    private Thread thread;
    private AudioRecord record;

    MicTest(LauncherActivity host) { this.host = host; }

    boolean isOpen() { return open; }
    float level() { return level; }
    float peak() { return peak; }
    String status() { return status; }

    void open() {
        open = true;
        if (host.checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                != PackageManager.PERMISSION_GRANTED) {
            status = Language.t("mic.permission");
            host.requestPermissions(
                    new String[]{Manifest.permission.RECORD_AUDIO}, REQUEST_MIC);
            return;
        }
        start();
    }

    void onPermission(boolean granted) {
        if (!open) return;
        if (granted) start();
        else status = Language.t("mic.denied");
    }

    private synchronized void start() {
        if (thread != null && thread.isAlive()) return;
        status = Language.t("mic.speak");
        level = 0f;
        peak = 0f;
        thread = new Thread(this::run, "mic-test");
        thread.setDaemon(true);
        thread.start();
    }

    private void run() {
        int rate = 44100;
        int min = AudioRecord.getMinBufferSize(rate,
                AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT);
        if (min <= 0) { status = Language.t("mic.unavailable"); return; }
        AudioRecord rec;
        try {
            rec = new AudioRecord(MediaRecorder.AudioSource.MIC, rate,
                    AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT, Math.max(min, rate / 5));
        } catch (SecurityException | IllegalArgumentException e) {
            status = Language.t("mic.unavailable");
            return;
        }
        if (rec.getState() != AudioRecord.STATE_INITIALIZED) {
            status = Language.t("mic.unavailable");
            rec.release();
            return;
        }
        synchronized (this) { record = rec; }
        short[] buf = new short[1024];
        try {
            rec.startRecording();
            while (open) {
                int n = rec.read(buf, 0, buf.length);
                if (n <= 0) {
                    if (n == AudioRecord.ERROR_INVALID_OPERATION
                            || n == AudioRecord.ERROR_BAD_VALUE) break;
                    continue;
                }
                double sum = 0;
                for (int i = 0; i < n; i++) sum += (double) buf[i] * buf[i];
                double rms = Math.sqrt(sum / n) / 32768.0;
                double db = rms > 0 ? 20 * Math.log10(rms) : -60;
                float v = (float) Math.max(0, Math.min(1, (db + 60) / 60));
                // Fast attack, gentle release so the meter is readable.
                level = v > level ? v : level * 0.75f + v * 0.25f;
                peak = Math.max(v, peak * 0.995f);
            }
        } catch (IllegalStateException ignored) {
        } finally {
            try { rec.stop(); } catch (IllegalStateException ignored) {}
            rec.release();
            synchronized (this) { if (record == rec) record = null; }
            level = 0f;
        }
    }

    void close() {
        open = false;
        level = 0f;
        peak = 0f;
        status = "";
        Thread t = thread;
        thread = null;
        if (t != null) t.interrupt();
    }
}
