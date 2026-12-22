package app.volt.media;

import android.app.Activity;
import android.app.AlertDialog;
import android.app.PendingIntent;
import android.content.ComponentName;
import android.content.Intent;
import android.graphics.Color;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.widget.FrameLayout;
import android.widget.ImageButton;
import android.widget.LinearLayout;
import android.widget.TextView;
import androidx.annotation.OptIn;
import androidx.media3.common.AudioAttributes;
import androidx.media3.common.C;
import androidx.media3.common.MediaItem;
import androidx.media3.common.MediaMetadata;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.Player;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.exoplayer.DefaultRenderersFactory;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.session.CommandButton;
import androidx.media3.session.MediaController;
import androidx.media3.session.MediaSession;
import androidx.media3.session.SessionToken;
import androidx.media3.ui.PlayerView;
import com.google.common.collect.ImmutableList;
import com.google.common.util.concurrent.ListenableFuture;
import java.io.File;
import java.util.ArrayList;
import java.util.List;

/**
 * Plays a downloaded title, then the downloaded episodes after it, and remembers how far it
 * got until the server can be told. One session covers all of them, so the lock screen
 * and headset buttons keep working from one episode to the next.
 */
@OptIn(markerClass = UnstableApi.class)
public final class OfflinePlayerActivity extends Activity {
    static final String KEY = "key", FROM_START = "from-start";
    private static final long SAVE_EVERY_MS = 10_000;
    private static int sessions;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable saving = new Runnable() {
        @Override public void run() {
            save();
            main.postDelayed(this, SAVE_EVERY_MS);
        }
    };
    private Downloads downloads;
    private ExoPlayer player;
    private MediaSession session;
    private ListenableFuture<MediaController> connection;
    private LinearLayout heading;
    private TextView title;
    /** Whether the current title has really been playing, so that a glance changes nothing. */
    private boolean started;
    private long durationMs = C.TIME_UNSET;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        downloads = Downloads.get(this);
        // Two players would fight over the lock screen.
        PlayerActivity.stopVideo();
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);
        setContentView(root);
        PlayerView view = new PlayerView(this);
        view.setShowSubtitleButton(true);
        view.setShowNextButton(true);
        view.setShowPreviousButton(true);
        view.setKeepScreenOn(false);
        root.addView(view, new FrameLayout.LayoutParams(-1, -1));

        heading = new LinearLayout(this);
        heading.setGravity(Gravity.CENTER_VERTICAL);
        ImageButton back = new ImageButton(this);
        back.setImageResource(R.drawable.ic_back);
        back.setBackgroundResource(DownloadsActivity.borderless(this));
        back.setContentDescription("Back");
        back.setOnClickListener(button -> finish());
        int size = dp(48);
        heading.addView(back, new LinearLayout.LayoutParams(size, size));
        title = new TextView(this);
        title.setTextColor(Color.WHITE);
        title.setTextSize(18);
        title.setSingleLine();
        title.setEllipsize(TextUtils.TruncateAt.END);
        heading.addView(title, new LinearLayout.LayoutParams(0, -2, 1));
        heading.setPadding(dp(8), dp(8), dp(16), 0);
        // Only the title has to stay clear of a camera cut-out; the video fills the screen.
        heading.setFitsSystemWindows(true);
        root.addView(heading, new FrameLayout.LayoutParams(-1, -2, Gravity.TOP));
        view.setControllerVisibilityListener((PlayerView.ControllerVisibilityListener) heading::setVisibility);
        if (Build.VERSION.SDK_INT >= 28) {
            getWindow().getAttributes().layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
        }

        player = new ExoPlayer.Builder(this, new DefaultRenderersFactory(this)
                .setEnableDecoderFallback(true).setMediaCodecSelector(NativeVideo::decoderInfos))
                .setAudioAttributes(new AudioAttributes.Builder().setUsage(C.USAGE_MEDIA)
                        .setContentType(C.AUDIO_CONTENT_TYPE_MOVIE).build(), true)
                .setHandleAudioBecomingNoisy(true)
                .setSeekBackIncrementMs(PhoneMedia.SKIP_MS)
                .setSeekForwardIncrementMs(PhoneMedia.SKIP_MS)
                .setWakeMode(C.WAKE_MODE_LOCAL)
                .build();
        player.addListener(new Events());
        view.setPlayer(player);
        openSession();
        if (!load(getIntent())) finish();
    }

    /** The same title was chosen again from its notification, or another one from the list. */
    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        String key = intent.getStringExtra(KEY);
        MediaItem current = player.getCurrentMediaItem();
        if (key == null || (current != null && key.equals(current.mediaId))) return;
        save();
        load(intent);
    }

    private boolean load(Intent intent) {
        List<Downloads.Item> items = downloads.playable(intent.getStringExtra(KEY));
        if (items.isEmpty()) return false;
        List<MediaItem> list = new ArrayList<>();
        for (Downloads.Item item : items) list.add(describe(item));
        started = false;
        durationMs = C.TIME_UNSET;
        long start = intent.getBooleanExtra(FROM_START, false) ? 0 : Downloads.startPosition(items.get(0));
        player.setMediaItems(list, 0, start);
        player.prepare();
        player.play();
        showTitle();
        return true;
    }

    private MediaItem describe(Downloads.Item item) {
        MediaMetadata.Builder about = new MediaMetadata.Builder().setTitle(item.title)
                .setArtist(item.seriesTitle == null ? "Volt" : item.seriesTitle);
        File poster = downloads.poster(item);
        // The system draws it from another process, which can't open the app's files.
        if (poster != null) {
            try (java.io.FileInputStream in = new java.io.FileInputStream(poster)) {
                byte[] picture = new byte[(int) poster.length()];
                new java.io.DataInputStream(in).readFully(picture);
                about.setArtworkData(picture, MediaMetadata.PICTURE_TYPE_FRONT_COVER);
            } catch (java.io.IOException ignored) {
                // Artwork is decoration.
            }
        }
        return new MediaItem.Builder().setMediaId(item.key).setUri(Uri.fromFile(downloads.file(item)))
                .setMediaMetadata(about.build()).build();
    }

    private void showTitle() {
        MediaItem current = player.getCurrentMediaItem();
        Downloads.Item item = current == null ? null : downloads.find(current.mediaId);
        if (item == null) return;
        title.setText(item.seriesTitle == null ? item.title : item.seriesTitle + ": " + item.title);
    }

    private void save() {
        MediaItem current = player.getCurrentMediaItem();
        if (started && current != null) save(current, player.getCurrentPosition());
    }

    private void save(MediaItem item, long positionMs) {
        downloads.watched(item.mediaId, positionMs, durationMs == C.TIME_UNSET ? 0 : durationMs);
    }

    private final class Events implements Player.Listener {
        @Override public void onEvents(Player current, Player.Events events) {
            // While moving to the next title this is still the last one's length.
            if (current.getPlaybackState() == Player.STATE_READY && current.getDuration() != C.TIME_UNSET) {
                durationMs = current.getDuration();
            }
        }

        @Override public void onIsPlayingChanged(boolean playing) {
            main.removeCallbacks(saving);
            if (playing) {
                started = true;
                main.postDelayed(saving, SAVE_EVERY_MS);
                getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            } else {
                save();
                getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            }
        }

        @Override public void onPositionDiscontinuity(Player.PositionInfo old, Player.PositionInfo next, int reason) {
            if (old.mediaItemIndex == next.mediaItemIndex || old.mediaItem == null || next.mediaItem == null
                    || old.mediaItem.mediaId.equals(next.mediaItem.mediaId)) return;
            boolean ended = reason == Player.DISCONTINUITY_REASON_AUTO_TRANSITION;
            if (started) save(old.mediaItem, ended && durationMs != C.TIME_UNSET ? durationMs : old.positionMs);
            durationMs = C.TIME_UNSET;
            started = player.isPlaying();
            showTitle();
            Downloads.Item item = downloads.find(next.mediaItem.mediaId);
            long start = item == null ? 0 : Downloads.startPosition(item);
            if (start > 0 && next.positionMs == 0) player.seekTo(start);
        }

        @Override public void onPlaybackStateChanged(int state) {
            if (state == Player.STATE_ENDED) finish();
        }

        @Override public void onPlayerError(PlaybackException error) {
            android.util.Log.w("VoltDownloads", "A downloaded title can't be played", error);
            if (isFinishing()) return;
            new AlertDialog.Builder(OfflinePlayerActivity.this).setTitle("This title can't be played")
                    .setMessage("Delete it and download it again, in another quality if there is one.")
                    .setPositiveButton("Close", null).setOnDismissListener(dialog -> finish()).show();
        }
    }

    private void openSession() {
        Intent open = new Intent(this, OfflinePlayerActivity.class).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP);
        session = new MediaSession.Builder(getApplicationContext(), player)
                .setId("volt-offline-" + ++sessions)
                .setSessionActivity(PendingIntent.getActivity(this, 0, open,
                        PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT))
                .setMediaButtonPreferences(ImmutableList.of(
                        button(CommandButton.ICON_SKIP_BACK_10, Player.COMMAND_SEEK_BACK, "Back 10 seconds"),
                        button(CommandButton.ICON_SKIP_FORWARD_10, Player.COMMAND_SEEK_FORWARD, "Forward 10 seconds")))
                .setCallback(new MediaSession.Callback() {
                    @Override public MediaSession.ConnectionResult onConnect(MediaSession session,
                            MediaSession.ControllerInfo controller) {
                        return controller.isTrusted() || controller.getPackageName().equals(getPackageName())
                                ? MediaSession.Callback.super.onConnect(session, controller)
                                : MediaSession.ConnectionResult.reject();
                    }
                })
                .build();
        PlaybackService.publish(session);
        // A connected controller keeps the service alive between play and pause.
        connection = new MediaController.Builder(getApplicationContext(),
                new SessionToken(this, new ComponentName(this, PlaybackService.class))).buildAsync();
    }

    private static CommandButton button(int icon, @Player.Command int command, String name) {
        return new CommandButton.Builder(icon).setPlayerCommand(command).setDisplayName(name).build();
    }

    private int dp(int value) { return Math.round(value * getResources().getDisplayMetrics().density); }

    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (!focused) return;
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            WindowInsetsController bars = getWindow().getInsetsController();
            if (bars == null) return;
            bars.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            bars.hide(WindowInsets.Type.systemBars());
        } else {
            getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                    | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
    }

    @Override protected void onPause() {
        save();
        super.onPause();
    }

    @Override protected void onDestroy() {
        main.removeCallbacks(saving);
        save();
        PlaybackService.withdraw(session);
        MediaController.releaseFuture(connection);
        session.release();
        player.release();
        super.onDestroy();
    }
}
