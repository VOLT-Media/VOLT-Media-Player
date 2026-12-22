package app.volt.media;

import android.os.Looper;
import androidx.annotation.OptIn;
import androidx.media3.common.C;
import androidx.media3.common.MediaItem;
import androidx.media3.common.MediaMetadata;
import androidx.media3.common.PlaybackParameters;
import androidx.media3.common.Player;
import androidx.media3.common.SimpleBasePlayer;
import androidx.media3.common.util.UnstableApi;
import com.google.common.collect.ImmutableList;
import com.google.common.util.concurrent.Futures;
import com.google.common.util.concurrent.ListenableFuture;

/**
 * Stands in for audio the page plays itself, such as music, so it gets the same
 * lock-screen controls as native video. Commands go to the page, which stays in charge.
 */
@OptIn(markerClass = UnstableApi.class)
final class PagePlayer extends SimpleBasePlayer {
    interface Page {
        void play();
        void pause();
        void seekTo(long positionMs);
        void stop();
    }

    private static final Player.Commands COMMANDS = new Player.Commands.Builder().addAll(
            COMMAND_PLAY_PAUSE, COMMAND_STOP, COMMAND_RELEASE, COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM,
            COMMAND_SEEK_BACK, COMMAND_SEEK_FORWARD, COMMAND_GET_CURRENT_MEDIA_ITEM,
            COMMAND_GET_METADATA, COMMAND_GET_TIMELINE).build();

    private final Page page;
    private MediaMetadata metadata = MediaMetadata.EMPTY;
    private boolean playing;
    private boolean stopped;
    private long positionMs;
    private long durationMs = C.TIME_UNSET;
    private float rate = 1;

    PagePlayer(Page page) {
        super(Looper.getMainLooper());
        this.page = page;
    }

    void update(MediaMetadata metadata, boolean playing, long positionMs, long durationMs, float rate) {
        this.metadata = metadata;
        this.playing = playing;
        this.positionMs = positionMs;
        this.durationMs = durationMs;
        this.rate = rate > 0 ? rate : 1;
        stopped = false;
        invalidateState();
    }

    boolean isPagePlaying() { return playing && !stopped; }

    @Override protected State getState() {
        MediaItemData item = new MediaItemData.Builder("page")
                .setMediaItem(new MediaItem.Builder().setMediaId("page").setMediaMetadata(metadata).build())
                .setMediaMetadata(metadata)
                .setDurationUs(durationMs == C.TIME_UNSET ? C.TIME_UNSET : durationMs * 1000)
                .setIsSeekable(durationMs != C.TIME_UNSET)
                .build();
        return new State.Builder()
                .setAvailableCommands(COMMANDS)
                .setPlaybackState(stopped ? STATE_IDLE : STATE_READY)
                .setPlayWhenReady(playing && !stopped, PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
                .setPlaybackParameters(new PlaybackParameters(rate))
                .setSeekBackIncrementMs(PhoneMedia.SKIP_MS)
                .setSeekForwardIncrementMs(PhoneMedia.SKIP_MS)
                .setPlaylist(ImmutableList.of(item))
                .setContentPositionMs(playing && !stopped
                        ? PositionSupplier.getExtrapolating(positionMs, rate) : () -> positionMs)
                .build();
    }

    @Override protected ListenableFuture<?> handleSetPlayWhenReady(boolean playWhenReady) {
        positionMs = getContentPosition();
        playing = playWhenReady;
        if (playWhenReady) page.play();
        else page.pause();
        return Futures.immediateVoidFuture();
    }

    @Override protected ListenableFuture<?> handleSeek(int mediaItemIndex, long positionMs, int seekCommand) {
        this.positionMs = positionMs == C.TIME_UNSET ? 0 : positionMs;
        page.seekTo(this.positionMs);
        return Futures.immediateVoidFuture();
    }

    @Override protected ListenableFuture<?> handleStop() {
        stopped = true;
        page.stop();
        return Futures.immediateVoidFuture();
    }

    @Override protected ListenableFuture<?> handleRelease() {
        return Futures.immediateVoidFuture();
    }
}
