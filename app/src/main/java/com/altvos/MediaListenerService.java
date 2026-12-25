package com.altvos;

import android.service.notification.NotificationListenerService;
import android.service.notification.StatusBarNotification;

/**
 * Notification listener whose only job is to unlock media-session access.
 *
 * <p>Android only lets an app call
 * {@code MediaSessionManager.getActiveSessions(ComponentName)} when the user
 * has enabled that app's notification listener in system settings; the
 * component passed to the call must be this service. Notification contents
 * are deliberately ignored and never read or stored.
 *
 * <p>The manifest entry (added by the parent) needs
 * {@code android:permission="android.permission.BIND_NOTIFICATION_LISTENER_SERVICE"},
 * {@code android:exported="true"}, and an intent filter for
 * {@code android.service.notification.NotificationListenerService}.
 */
public final class MediaListenerService extends NotificationListenerService {

    /** The connected listener, or {@code null} when not connected. */
    static volatile MediaListenerService instance;

    @Override
    public void onListenerConnected() {
        super.onListenerConnected();
        instance = this;
    }

    @Override
    public void onListenerDisconnected() {
        if (instance == this) instance = null;
        super.onListenerDisconnected();
    }

    @Override
    public void onNotificationPosted(StatusBarNotification sbn) {
        // Intentionally empty: this service exists only for media access.
    }

    @Override
    public void onNotificationRemoved(StatusBarNotification sbn) {
        // Intentionally empty: this service exists only for media access.
    }
}
