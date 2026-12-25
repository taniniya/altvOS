package com.altvos;

import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.media.MediaMetadata;
import android.media.session.MediaController;
import android.media.session.MediaSessionManager;
import android.media.session.PlaybackState;
import android.os.Build;
import android.os.SystemClock;
import android.provider.Settings;

import java.util.List;

/**
 * Now-playing card backed by other apps' media sessions.
 *
 * <p>Reading sessions requires the user to enable {@link MediaListenerService}
 * as a notification listener (see {@link #requestPermission()}); without it
 * every query degrades gracefully to "no session" instead of throwing.
 *
 * <p>All methods are safe to call from any thread and never throw. Session
 * discovery is re-run on demand but coalesced over a short window, so a
 * burst of {@code hasSession/title/artist/playing/artPixels} calls within
 * one frame costs a single {@code getActiveSessions} binder round-trip and
 * sees one coherent session; metadata and playback state are still read
 * live from the cached controller on each call. Transport actions always
 * force a fresh discovery first so they never target a dead session.
 */
final class MediaCard {

    private static final int ART_SIZE = 96;
    private static final long REFRESH_MS = 300;
    private static final int[] NO_ART = new int[0];

    private final LauncherActivity host;
    private final ComponentName listener;

    // All guarded by this.
    private MediaController controller;
    private long refreshedAt;
    private String artKey;
    private int[] art;

    MediaCard(LauncherActivity host) {
        this.host = host;
        listener = new ComponentName(host, MediaListenerService.class);
    }

    /** True when some app has a session with metadata or a playing state. */
    synchronized boolean hasSession() {
        return current(false) != null;
    }

    /** Track title, or {@code ""} when unknown / no session. Never null. */
    synchronized String title() {
        MediaMetadata metadata = metadata();
        return metadata == null ? "" : first(metadata,
                MediaMetadata.METADATA_KEY_TITLE,
                MediaMetadata.METADATA_KEY_DISPLAY_TITLE);
    }

    /** Artist, or {@code ""} when unknown / no session. Never null. */
    synchronized String artist() {
        MediaMetadata metadata = metadata();
        return metadata == null ? "" : first(metadata,
                MediaMetadata.METADATA_KEY_ARTIST,
                MediaMetadata.METADATA_KEY_ALBUM_ARTIST,
                MediaMetadata.METADATA_KEY_DISPLAY_SUBTITLE);
    }

    /** True while playing (buffering counts as playing intent). */
    synchronized boolean playing() {
        return isPlaying(state(current(false)));
    }

    /**
     * Album art as {@code 96 * 96} ARGB ints (row-major, same layout as
     * {@code LauncherActivity.profilePhoto()}), center-cropped square, or an
     * empty array when there is no session or no artwork. The returned
     * array is cached by track and shared; callers must not mutate it.
     */
    synchronized int[] artPixels() {
        MediaController session = current(false);
        MediaMetadata metadata = metadata(session);
        if (session == null || metadata == null) return NO_ART;

        String key = session.getPackageName() + '\0'
                + first(metadata, MediaMetadata.METADATA_KEY_TITLE,
                        MediaMetadata.METADATA_KEY_DISPLAY_TITLE)
                + '\0'
                + first(metadata, MediaMetadata.METADATA_KEY_ARTIST,
                        MediaMetadata.METADATA_KEY_ALBUM_ARTIST,
                        MediaMetadata.METADATA_KEY_DISPLAY_SUBTITLE);
        if (key.equals(artKey) && art != null) return art;

        Bitmap bitmap = bitmap(metadata, MediaMetadata.METADATA_KEY_ALBUM_ART);
        if (bitmap == null) bitmap = bitmap(metadata, MediaMetadata.METADATA_KEY_ART);
        if (bitmap == null) bitmap = bitmap(metadata, MediaMetadata.METADATA_KEY_DISPLAY_ICON);
        // Not cached on a miss: artwork often arrives after the title does.
        if (bitmap == null) return NO_ART;

        int[] pixels = scale(bitmap);
        if (pixels == null) return NO_ART;
        artKey = key;
        art = pixels;
        return art;
    }

    /** Pause if playing/buffering, otherwise play. No-op without a session. */
    synchronized void toggle() {
        MediaController session = current(true);
        if (session == null) return;
        try {
            if (isPlaying(state(session))) {
                session.getTransportControls().pause();
            } else {
                session.getTransportControls().play();
            }
        } catch (RuntimeException ignored) {
            // Session died between discovery and the command.
        } finally {
            refreshedAt = 0; // Next query re-reads state instead of trusting the cache.
        }
    }

    /** Skip to the next track. No-op without a session. */
    synchronized void next() {
        MediaController session = current(true);
        if (session == null) return;
        try {
            session.getTransportControls().skipToNext();
        } catch (RuntimeException ignored) {
            // Session died between discovery and the command.
        } finally {
            refreshedAt = 0;
        }
    }

    /** Skip to the previous track. No-op without a session. */
    synchronized void prev() {
        MediaController session = current(true);
        if (session == null) return;
        try {
            session.getTransportControls().skipToPrevious();
        } catch (RuntimeException ignored) {
            // Session died between discovery and the command.
        } finally {
            refreshedAt = 0;
        }
    }

    /**
     * True when the user has enabled {@link MediaListenerService} as a
     * notification listener. A live connection proves it directly; otherwise
     * the {@code enabled_notification_listeners} secure setting (a
     * colon-separated list of flattened component names) is checked for
     * this package, which also covers "enabled but not yet connected".
     */
    boolean permissionGranted() {
        if (MediaListenerService.instance != null) return true;
        try {
            String enabled = Settings.Secure.getString(
                    host.getContentResolver(), "enabled_notification_listeners");
            if (enabled == null || enabled.isEmpty()) return false;
            String pkg = host.getPackageName();
            for (String part : enabled.split(":")) {
                ComponentName component = ComponentName.unflattenFromString(part);
                if (component != null && pkg.equals(component.getPackageName())) return true;
            }
        } catch (RuntimeException ignored) {
            // Treat an unreadable setting as not granted.
        }
        return false;
    }

    /**
     * Open the system notification-listener settings so the user can enable
     * {@link MediaListenerService}. On API 30+ the intent carries our
     * component so the settings app can deep-link to it. Some TV builds
     * lack that screen entirely; those fall back to general settings.
     */
    void requestPermission() {
        host.runOnUiThread(() -> {
            Intent intent = new Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS);
            if (Build.VERSION.SDK_INT >= 30) {
                intent.putExtra(Settings.EXTRA_NOTIFICATION_LISTENER_COMPONENT_NAME,
                        listener.flattenToString());
            }
            try {
                host.startActivity(intent);
            } catch (RuntimeException unavailable) {
                try {
                    host.startActivity(new Intent(Settings.ACTION_SETTINGS));
                } catch (RuntimeException ignored) {
                    // No settings app at all; nothing more we can do.
                }
            }
        });
    }

    /**
     * The session to present, refreshing discovery unless a recent result
     * (including a negative one) is still fresh. Among qualifying sessions
     * a playing one wins over a merely paused one; ties keep list order.
     * A session qualifies when it is playing or carries metadata.
     */
    private MediaController current(boolean force) {
        long now = SystemClock.elapsedRealtime();
        if (!force && refreshedAt != 0 && now - refreshedAt < REFRESH_MS) {
            return controller;
        }
        refreshedAt = now;

        MediaController picked = null;
        int best = -1;
        try {
            MediaSessionManager manager = (MediaSessionManager)
                    host.getSystemService(Context.MEDIA_SESSION_SERVICE);
            List<MediaController> sessions =
                    manager == null ? null : manager.getActiveSessions(listener);
            if (sessions != null) {
                for (MediaController session : sessions) {
                    int score = score(session);
                    if (score > best) {
                        best = score;
                        picked = session;
                    }
                }
            }
        } catch (SecurityException notGranted) {
            picked = null; // Listener not enabled (yet): behave as no session.
        } catch (RuntimeException unavailable) {
            picked = null;
        }
        controller = picked;
        return controller;
    }

    /** -1 = does not qualify; higher is more presentable. */
    private static int score(MediaController session) {
        try {
            boolean playing = isPlaying(session.getPlaybackState());
            boolean metadata = session.getMetadata() != null;
            if (playing && metadata) return 3;
            if (playing) return 2;
            if (metadata) return 1;
            return -1;
        } catch (RuntimeException dead) {
            return -1;
        }
    }

    private MediaMetadata metadata() {
        return metadata(current(false));
    }

    private static MediaMetadata metadata(MediaController session) {
        if (session == null) return null;
        try {
            return session.getMetadata();
        } catch (RuntimeException dead) {
            return null;
        }
    }

    private static PlaybackState state(MediaController session) {
        if (session == null) return null;
        try {
            return session.getPlaybackState();
        } catch (RuntimeException dead) {
            return null;
        }
    }

    private static boolean isPlaying(PlaybackState state) {
        if (state == null) return false;
        int value = state.getState();
        return value == PlaybackState.STATE_PLAYING
                || value == PlaybackState.STATE_BUFFERING;
    }

    /** First non-blank string among {@code keys}, trimmed; {@code ""} if none. */
    private static String first(MediaMetadata metadata, String... keys) {
        for (String key : keys) {
            String value;
            try {
                value = metadata.getString(key);
            } catch (RuntimeException ignored) {
                continue;
            }
            if (value != null && !value.trim().isEmpty()) return value.trim();
        }
        return "";
    }

    private static Bitmap bitmap(MediaMetadata metadata, String key) {
        try {
            Bitmap bitmap = metadata.getBitmap(key);
            if (bitmap == null || bitmap.isRecycled()
                    || bitmap.getWidth() <= 0 || bitmap.getHeight() <= 0) {
                return null;
            }
            return bitmap;
        } catch (RuntimeException ignored) {
            return null;
        }
    }

    /** Center-crop square and scale to 96x96 ARGB ints; null on failure. */
    private static int[] scale(Bitmap source) {
        Bitmap square = null;
        Bitmap scaled = null;
        try {
            int width = source.getWidth();
            int height = source.getHeight();
            int side = Math.min(width, height);
            square = side == width && side == height
                    ? source
                    : Bitmap.createBitmap(source, (width - side) / 2, (height - side) / 2,
                            side, side);
            scaled = Bitmap.createScaledBitmap(square, ART_SIZE, ART_SIZE, true);
            int[] out = new int[ART_SIZE * ART_SIZE];
            scaled.getPixels(out, 0, ART_SIZE, 0, 0, ART_SIZE, ART_SIZE);
            return out;
        } catch (RuntimeException unavailable) {
            return null;
        } finally {
            // The metadata bitmap is borrowed; only recycle our own copies.
            if (scaled != null && scaled != square && scaled != source) scaled.recycle();
            if (square != null && square != source) square.recycle();
        }
    }
}
