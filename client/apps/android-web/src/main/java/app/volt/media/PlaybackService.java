package app.volt.media;

import android.content.Intent;
import androidx.annotation.Nullable;
import androidx.annotation.OptIn;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.session.MediaSession;
import androidx.media3.session.MediaSessionService;

/**
 * Keeps the phone app running while media plays in the background, and shows the
 * lock-screen and notification controls. {@link PhoneMedia} owns the session; this
 * service only gives it a foreground lifetime.
 */
@OptIn(markerClass = UnstableApi.class)
public final class PlaybackService extends MediaSessionService {
    @Nullable private static MediaSession current;
    @Nullable private static PlaybackService running;

    /** Main thread only. The service picks the session up when a controller connects. */
    static void publish(MediaSession session) {
        current = session;
        if (running != null) running.addSession(session);
    }

    static void withdraw(MediaSession session) {
        if (current == session) current = null;
        if (running == null) return;
        if (running.isSessionAdded(session)) running.removeSession(session);
        if (current == null) running.stopSelf();
    }

    @Override public void onCreate() {
        super.onCreate();
        running = this;
    }

    @Nullable @Override public MediaSession onGetSession(MediaSession.ControllerInfo controller) {
        return current;
    }

    /** Swiping the app away ends playback, because the page that owns it is gone. */
    @Override public void onTaskRemoved(@Nullable Intent rootIntent) {
        pauseAllPlayersAndStopSelf();
    }

    @Override public void onDestroy() {
        running = null;
        super.onDestroy();
    }
}
