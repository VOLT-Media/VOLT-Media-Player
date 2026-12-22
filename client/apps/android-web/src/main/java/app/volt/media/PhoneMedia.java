package app.volt.media;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.ComponentName;
import android.content.Intent;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.util.Base64;
import androidx.annotation.Nullable;
import androidx.annotation.OptIn;
import androidx.media3.common.C;
import androidx.media3.common.ForwardingPlayer;
import androidx.media3.common.MediaItem;
import androidx.media3.common.MediaMetadata;
import androidx.media3.common.Player;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.session.CommandButton;
import androidx.media3.session.MediaController;
import androidx.media3.session.MediaSession;
import androidx.media3.session.SessionToken;
import com.google.common.collect.ImmutableList;
import com.google.common.util.concurrent.ListenableFuture;
import java.util.HashSet;
import java.util.Objects;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Lock-screen, notification and headset controls for the phone app. The page describes
 * what is playing through navigator.mediaSession (native-host.ts); native video is
 * controlled directly here, and everything else is passed back to the page.
 * Main thread only.
 */
@OptIn(markerClass = UnstableApi.class)
final class PhoneMedia {
    static final long SKIP_MS = 10_000;
    /** How long the controls wait for the next title before they go away. */
    private static final long BETWEEN_TITLES_MS = 10_000;
    private static int sessions;

    interface Page { void send(JSONObject message); }

    private final Activity activity;
    private final Page page;
    private final PagePlayer pagePlayer;
    private final Set<String> actions = new HashSet<>();
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable noNextTitle = () -> show(null);
    private boolean betweenTitles;
    private MediaMetadata metadata = MediaMetadata.EMPTY;
    @Nullable private Player video;
    @Nullable private Player shown;
    @Nullable private MediaSession session;
    @Nullable private ListenableFuture<MediaController> connection;

    PhoneMedia(Activity activity, Page page) {
        this.activity = activity;
        this.page = page;
        pagePlayer = new PagePlayer(new PagePlayer.Page() {
            @Override public void play() { act("play", -1); }
            @Override public void pause() { act("pause", -1); }
            @Override public void seekTo(long positionMs) { act("seekto", positionMs); }
            @Override public void stop() { act("stop", -1); }
        });
    }

    /**
     * This title is over and the next may follow. Its session stays until then: Android does
     * not let the app start playing in the background again once it has given that up.
     */
    void videoEnded() {
        if (video == null) return;
        long position = video.getCurrentPosition();
        long duration = video.getDuration();
        video = null;
        actions.clear();
        pagePlayer.update(metadata, false, position, duration, 1);
        metadata = MediaMetadata.EMPTY;
        show(pagePlayer);
        betweenTitles = true;
        main.postDelayed(noNextTitle, BETWEEN_TITLES_MS);
    }

    /** The native player took over, or stopped for good when null. */
    void setVideo(@Nullable Player player) {
        video = player;
        // Each title describes itself; do not show the last one's name on it.
        metadata = MediaMetadata.EMPTY;
        actions.clear();
        show(player);
    }

    boolean isPlaying() {
        return betweenTitles || (video != null ? video.getPlayWhenReady() : shown == pagePlayer && pagePlayer.isPagePlaying());
    }

    /** What the page set on navigator.mediaSession. */
    void update(JSONObject state) throws JSONException {
        boolean fromPlayer = "player".equals(state.optString("source"));
        if (fromPlayer != (video != null)) return;
        Set<String> nextActions = new HashSet<>();
        JSONArray list = state.optJSONArray("actions");
        for (int i = 0; list != null && i < list.length(); i++) nextActions.add(list.getString(i));
        boolean actionsChanged = !nextActions.equals(actions);
        actions.clear();
        actions.addAll(nextActions);
        MediaMetadata next = metadata(state.optJSONObject("metadata"));
        boolean metadataChanged = !next.equals(metadata);
        metadata = next;

        if (video != null) {
            if (metadataChanged) describeVideo();
            if (actionsChanged) reopen();
            return;
        }
        String playback = state.optString("playbackState", "none");
        // Closing a title clears its details; that is not yet the end of playback.
        if (betweenTitles && !playback.equals("playing")) return;
        if (playback.equals("none")) { show(null); return; }
        JSONObject position = state.optJSONObject("position");
        double duration = position == null ? Double.NaN : position.optDouble("duration");
        pagePlayer.update(metadata, playback.equals("playing"),
                position == null ? 0 : (long) (position.optDouble("position", 0) * 1000),
                Double.isNaN(duration) ? C.TIME_UNSET : (long) (duration * 1000),
                position == null ? 1 : (float) position.optDouble("playbackRate", 1));
        if (shown != pagePlayer || betweenTitles) show(pagePlayer);
        else if (actionsChanged) reopen();
    }

    void release() {
        video = null;
        show(null);
        pagePlayer.release();
    }

    private void describeVideo() {
        MediaItem item = video == null ? null : video.getCurrentMediaItem();
        // Same address, so the player keeps going and only the description changes.
        if (item != null) video.replaceMediaItem(0, item.buildUpon().setMediaMetadata(metadata).build());
    }

    private void reopen() {
        if (session != null && shown != null) session.setPlayer(new PagePlaylist(shown));
    }

    private void show(@Nullable Player player) {
        betweenTitles = false;
        main.removeCallbacks(noNextTitle);
        if (player != null && session != null) {
            shown = player;
            reopen();
            return;
        }
        shown = player;
        if (player == null) {
            if (session == null) return;
            PlaybackService.withdraw(session);
            if (connection != null) MediaController.releaseFuture(connection);
            connection = null;
            session.release();
            session = null;
            return;
        }
        Intent open = new Intent(activity, activity.getClass())
                .setAction(Intent.ACTION_MAIN).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP);
        session = new MediaSession.Builder(activity.getApplicationContext(), new PagePlaylist(player))
                // Its own id, so that a button from an earlier notification cannot reach this session.
                .setId("volt-" + ++sessions)
                .setSessionActivity(PendingIntent.getActivity(activity, 0, open,
                        PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT))
                .setMediaButtonPreferences(ImmutableList.of(
                        button(CommandButton.ICON_SKIP_BACK_10, Player.COMMAND_SEEK_BACK, "Back 10 seconds"),
                        button(CommandButton.ICON_SKIP_FORWARD_10, Player.COMMAND_SEEK_FORWARD, "Forward 10 seconds")))
                .setCallback(new MediaSession.Callback() {
                    // TEMPORARY
                    @Override public int onPlayerCommandRequest(MediaSession session, MediaSession.ControllerInfo controller, int command) {
                        android.util.Log.w("VoltTemp", "command " + command + " from " + controller);
                        return MediaSession.Callback.super.onPlayerCommandRequest(session, controller, command);
                    }
                    @Override public MediaSession.ConnectionResult onConnect(MediaSession session,
                            MediaSession.ControllerInfo controller) {
                        // The system, headsets and this app may control playback; other apps may not.
                        return controller.isTrusted() || controller.getPackageName().equals(activity.getPackageName())
                                ? MediaSession.Callback.super.onConnect(session, controller)
                                : MediaSession.ConnectionResult.reject();
                    }
                })
                .build();
        PlaybackService.publish(session);
        // A connected controller keeps the service alive between play and pause.
        connection = new MediaController.Builder(activity.getApplicationContext(),
                new SessionToken(activity, new ComponentName(activity, PlaybackService.class))).buildAsync();
    }

    private static CommandButton button(int icon, @Player.Command int command, String name) {
        return new CommandButton.Builder(icon).setPlayerCommand(command).setDisplayName(name).build();
    }

    private void act(String action, long positionMs) {
        try {
            JSONObject message = new JSONObject().put("type", "action").put("action", action);
            if (positionMs >= 0) message.put("seekTime", positionMs / 1000.0);
            page.send(message);
        } catch (JSONException e) { throw new IllegalStateException(e); }
    }

    private static MediaMetadata metadata(@Nullable JSONObject value) {
        if (value == null) return MediaMetadata.EMPTY;
        MediaMetadata.Builder builder = new MediaMetadata.Builder()
                .setTitle(value.optString("title"))
                .setArtist(value.optString("artist"))
                .setAlbumTitle(value.optString("album"));
        JSONObject artwork = value.optJSONObject("artwork");
        if (artwork != null && artwork.has("data")) {
            try {
                builder.setArtworkData(Base64.decode(artwork.optString("data"), Base64.DEFAULT),
                        MediaMetadata.PICTURE_TYPE_FRONT_COVER);
            } catch (IllegalArgumentException ignored) { }
        } else if (artwork != null && artwork.optString("url").startsWith("https://")) {
            builder.setArtworkUri(Uri.parse(artwork.optString("url")));
        }
        return builder.build();
    }

    /** One title is loaded at a time, so the page decides what previous and next mean. */
    private final class PagePlaylist extends ForwardingPlayer {
        private final Player.Commands commands;

        PagePlaylist(Player player) {
            super(Objects.requireNonNull(player));
            boolean previous = actions.contains("previoustrack");
            boolean next = actions.contains("nexttrack");
            commands = player.getAvailableCommands().buildUpon()
                    .removeAll(COMMAND_SET_MEDIA_ITEM, COMMAND_CHANGE_MEDIA_ITEMS, COMMAND_SET_VIDEO_SURFACE,
                            COMMAND_SET_SHUFFLE_MODE, COMMAND_SET_REPEAT_MODE,
                            COMMAND_SEEK_TO_PREVIOUS, COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM,
                            COMMAND_SEEK_TO_NEXT, COMMAND_SEEK_TO_NEXT_MEDIA_ITEM)
                    .addIf(COMMAND_SEEK_TO_PREVIOUS, previous)
                    .addIf(COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM, previous)
                    .addIf(COMMAND_SEEK_TO_NEXT, next)
                    .addIf(COMMAND_SEEK_TO_NEXT_MEDIA_ITEM, next)
                    // ExoPlayer reports these only once media is loaded, after this is read.
                    .addAll(COMMAND_PLAY_PAUSE, COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM, COMMAND_SEEK_BACK, COMMAND_SEEK_FORWARD)
                    .build();
        }

        @Override public Player.Commands getAvailableCommands() { return commands; }
        @Override public boolean isCommandAvailable(int command) { return commands.contains(command); }
        /** A stopped ExoPlayer cannot resume, and the page would still show it playing. */
        @Override public void stop() {
            android.util.Log.w("VoltTemp", "session stop", new Throwable()); // TEMPORARY
            if (video != null) pause();
            else super.stop();
        }
        @Override public void seekToNext() { act("nexttrack", -1); }
        @Override public void seekToNextMediaItem() { act("nexttrack", -1); }
        @Override public void seekToPrevious() { act("previoustrack", -1); }
        @Override public void seekToPreviousMediaItem() { act("previoustrack", -1); }
    }
}
