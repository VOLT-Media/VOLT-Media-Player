package app.volt.media;

import android.app.Activity;
import android.graphics.Color;
import android.media.AudioFormat;
import android.media.MediaCodecInfo;
import android.media.MediaCodecList;
import android.net.Uri;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.view.Display;
import android.view.View;
import android.webkit.CookieManager;
import android.webkit.JavascriptInterface;
import android.webkit.WebView;
import android.widget.FrameLayout;
import androidx.annotation.OptIn;
import androidx.media3.common.AudioAttributes;
import androidx.media3.common.C;
import androidx.media3.common.MediaItem;
import androidx.media3.common.MimeTypes;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.PlaybackParameters;
import androidx.media3.common.Player;
import androidx.media3.common.Timeline;
import androidx.media3.common.TrackGroup;
import androidx.media3.common.TrackSelectionOverride;
import androidx.media3.common.Tracks;
import androidx.media3.common.VideoSize;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.datasource.DefaultHttpDataSource;
import androidx.media3.exoplayer.DefaultRenderersFactory;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.exoplayer.audio.AudioCapabilities;
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory;
import androidx.media3.ui.AspectRatioFrameLayout;
import androidx.media3.ui.PlayerView;
import java.util.HashMap;
import java.util.LinkedHashSet;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * A native ExoPlayer that the shared web player drives through a JavaScript bridge.
 * Android's WebView cannot open MKV, decode TrueHD/DTS or present HDR, so the web
 * player hands its stream here and keeps drawing its own controls on top. On phones
 * {@link PhoneMedia} also keeps it playing in the background with lock-screen controls.
 */
@OptIn(markerClass = UnstableApi.class)
final class NativeVideo {
    static final String JS_NAME = "VoltNativeVideo";

    /** What the activity does for the page around the video itself. */
    interface Host {
        /** Only this server's media may be played, whichever frame asks. */
        boolean isServerPage(String url);
        void setFullscreen(boolean active);
    }

    private final Activity activity;
    private final FrameLayout root;
    private final WebView web;
    private final Host host;
    private final PhoneMedia phone;
    private final Handler main = new Handler(Looper.getMainLooper());
    private ExoPlayer exo;
    private PlayerView view;
    private int audioOrdinal = -1;
    private boolean audioApplied;
    private boolean metadataSent;
    private boolean seeking;
    private boolean closed;
    private float volume = 1;
    private long generation;
    private final Runnable ticker = new Runnable() {
        @Override public void run() {
            if (exo == null) return;
            emit("timeupdate");
            main.postDelayed(this, 250);
        }
    };

    NativeVideo(Activity activity, FrameLayout root, WebView web, Host host, boolean television) {
        this.activity = activity;
        this.root = root;
        this.web = web;
        this.host = host;
        phone = television ? null : new PhoneMedia(activity, this::sendToPage);
    }

    // ---- JavaScript API (called on a binder thread) ----

    /**
     * Dolby Vision files whose profile the TV's DV decoder lacks (Blu-ray profile 7)
     * still carry an HDR10 HEVC base layer. Offer the plain decoders too, so ExoPlayer
     * plays that layer in HDR10 instead of failing.
     */
    private static java.util.List<androidx.media3.exoplayer.mediacodec.MediaCodecInfo> decoderInfos(
            String mimeType, boolean secure, boolean tunneling)
            throws androidx.media3.exoplayer.mediacodec.MediaCodecUtil.DecoderQueryException {
        java.util.List<androidx.media3.exoplayer.mediacodec.MediaCodecInfo> infos = new java.util.ArrayList<>(
                androidx.media3.exoplayer.mediacodec.MediaCodecSelector.DEFAULT.getDecoderInfos(mimeType, secure, tunneling));
        if (MimeTypes.VIDEO_DOLBY_VISION.equals(mimeType)) {
            infos.addAll(androidx.media3.exoplayer.mediacodec.MediaCodecSelector.DEFAULT.getDecoderInfos(MimeTypes.VIDEO_H265, secure, tunneling));
            infos.addAll(androidx.media3.exoplayer.mediacodec.MediaCodecSelector.DEFAULT.getDecoderInfos(MimeTypes.VIDEO_AV1, secure, tunneling));
        }
        return infos;
    }

    @JavascriptInterface public String profile() {
        try {
            return buildProfile().toString();
        } catch (Exception e) {
            return "";
        }
    }

    /** A negative start joins a broadcast where it is now. */
    @JavascriptInterface public void load(String url, double startMs, int audioTrackOrdinal) {
        main.post(() -> start(url, startMs < 0 ? C.TIME_UNSET : (long) startMs, audioTrackOrdinal));
    }

    @JavascriptInterface public void play() { main.post(() -> { if (exo != null) exo.play(); }); }

    @JavascriptInterface public void pause() { main.post(() -> { if (exo != null) exo.pause(); }); }

    @JavascriptInterface public void seek(double ms) {
        main.post(() -> {
            if (exo == null) return;
            seeking = true;
            exo.seekTo(Math.max(0, (long) ms - windowOffsetMs()));
        });
    }

    @JavascriptInterface public void setRate(double rate) {
        main.post(() -> {
            if (exo != null && rate > 0) exo.setPlaybackParameters(new PlaybackParameters((float) rate));
        });
    }

    @JavascriptInterface public void stop() { main.post(this::release); }

    /** Page APIs the app provides; see native-host.ts. The TV app needs none of them. */
    @JavascriptInterface public String features() {
        return phone == null ? ""
                : "{\"mediaSession\":true,\"pageMedia\":true,\"fullscreen\":true,\"volume\":true}";
    }

    @JavascriptInterface public void setMediaSession(String session) {
        main.post(() -> {
            if (phone == null || closed) return;
            try {
                phone.update(new JSONObject(session));
            } catch (JSONException e) {
                android.util.Log.w("VoltMedia", "Ignored an invalid media session", e);
            }
        });
    }

    @JavascriptInterface public void setFullscreen(boolean active) {
        main.post(() -> { if (phone != null && !closed) host.setFullscreen(active); });
    }

    @JavascriptInterface public void setVolume(double level, boolean muted) {
        main.post(() -> {
            volume = muted ? 0 : (float) Math.max(0, Math.min(1, level));
            if (exo != null) exo.setVolume(volume);
        });
    }

    // ---- Player ----

    private void start(String url, long startMs, int ordinal) {
        // The page can queue a load just before its WebView goes away.
        if (closed) return;
        if (!host.isServerPage(url)) {
            android.util.Log.w("VoltMedia", "Refused media from another server");
            return;
        }
        release();
        long current = ++generation;
        audioOrdinal = ordinal;
        audioApplied = false;
        metadataSent = false;
        seeking = false;

        Map<String, String> headers = new HashMap<>();
        String cookies = CookieManager.getInstance().getCookie(url);
        if (cookies != null && !cookies.isEmpty()) headers.put("Cookie", cookies);
        DefaultHttpDataSource.Factory http = new DefaultHttpDataSource.Factory()
                .setUserAgent(web.getSettings().getUserAgentString())
                .setAllowCrossProtocolRedirects(false)
                .setConnectTimeoutMs(15_000)
                .setReadTimeoutMs(30_000)
                .setDefaultRequestProperties(headers);
        DefaultRenderersFactory renderers = new DefaultRenderersFactory(activity)
                .setEnableDecoderFallback(true)
                .setMediaCodecSelector(NativeVideo::decoderInfos)
                .setExtensionRendererMode(DefaultRenderersFactory.EXTENSION_RENDERER_MODE_OFF);
        exo = new ExoPlayer.Builder(activity, renderers)
                .setMediaSourceFactory(new DefaultMediaSourceFactory(http))
                // Take over from other apps' audio, and pause when headphones are unplugged.
                .setAudioAttributes(new AudioAttributes.Builder().setUsage(C.USAGE_MEDIA)
                        .setContentType(C.AUDIO_CONTENT_TYPE_MOVIE).build(), true)
                .setHandleAudioBecomingNoisy(true)
                .setSeekBackIncrementMs(PhoneMedia.SKIP_MS)
                .setSeekForwardIncrementMs(PhoneMedia.SKIP_MS)
                // Keep the network and processor awake for playback with the screen off.
                .setWakeMode(phone == null ? C.WAKE_MODE_NONE : C.WAKE_MODE_NETWORK)
                .build();
        exo.setVolume(volume);
        exo.addListener(new Player.Listener() {
            @Override public void onPlaybackStateChanged(int state) {
                if (current != generation) return;
                if (state == Player.STATE_READY) {
                    if (!metadataSent) { metadataSent = true; emit("loadedmetadata"); emit("canplay"); }
                    if (seeking) { seeking = false; emit("seeked"); }
                } else if (state == Player.STATE_BUFFERING) {
                    emit("waiting");
                } else if (state == Player.STATE_ENDED) {
                    // Seeking to the very end goes straight here without becoming ready.
                    if (seeking) { seeking = false; emit("seeked"); }
                    emit("ended");
                }
            }
            @Override public void onPositionDiscontinuity(Player.PositionInfo oldPosition,
                    Player.PositionInfo newPosition, int reason) {
                // A seek inside buffered media can finish without leaving STATE_READY.
                if (current != generation || reason != Player.DISCONTINUITY_REASON_SEEK) return;
                // The page has to hear about seeks from the lock screen as well as its own.
                if (metadataSent) seeking = true;
                main.post(() -> {
                    if (current == generation && seeking && exo != null
                            && exo.getPlaybackState() == Player.STATE_READY) {
                        seeking = false;
                        emit("seeked");
                    }
                });
            }
            @Override public void onIsPlayingChanged(boolean playing) {
                if (current != generation) return;
                main.removeCallbacks(ticker);
                keepAwake(playing);
                if (playing) { emit("playing"); main.post(ticker); }
                else emit("timeupdate");
            }
            @Override public void onPlayWhenReadyChanged(boolean playWhenReady, int reason) {
                if (current != generation) return;
                emit(playWhenReady ? "play" : "pause");
            }
            @Override public void onTracksChanged(Tracks tracks) {
                if (current != generation || audioApplied || audioOrdinal < 0) return;
                int seen = 0;
                for (Tracks.Group group : tracks.getGroups()) {
                    if (group.getType() != C.TRACK_TYPE_AUDIO) continue;
                    TrackGroup media = group.getMediaTrackGroup();
                    for (int i = 0; i < media.length; i++) {
                        if (seen++ == audioOrdinal) {
                            audioApplied = true;
                            exo.setTrackSelectionParameters(exo.getTrackSelectionParameters().buildUpon()
                                    .setOverrideForType(new TrackSelectionOverride(media, i)).build());
                            return;
                        }
                    }
                }
                audioApplied = true;
            }
            @Override public void onVideoSizeChanged(VideoSize size) {
                if (current == generation) emit("resize");
            }
            @Override public void onPlayerError(PlaybackException error) {
                if (current != generation) return;
                if (error.errorCode == PlaybackException.ERROR_CODE_BEHIND_LIVE_WINDOW) {
                    // Paused until the server dropped that part of the broadcast: catch up with it.
                    exo.seekToDefaultPosition();
                    exo.prepare();
                    return;
                }
                JSONObject extra = new JSONObject();
                try {
                    extra.put("code", error.errorCode >= 4000 && error.errorCode < 5000 ? 3 : 4);
                    if (error.errorCode >= 2000 && error.errorCode < 3000) extra.put("code", 2);
                    extra.put("message", error.getErrorCodeName() + ": " + error.getMessage());
                } catch (JSONException ignored) { }
                emit("error", extra);
            }
        });

        view = new PlayerView(activity);
        view.setUseController(false);
        view.setKeepContentOnPlayerReset(false);
        view.setShutterBackgroundColor(Color.TRANSPARENT);
        view.setResizeMode(AspectRatioFrameLayout.RESIZE_MODE_FIT);
        view.setFocusable(false);
        view.setFocusableInTouchMode(false);
        view.setDescendantFocusability(FrameLayout.FOCUS_BLOCK_DESCENDANTS);
        view.setPlayer(exo);
        root.addView(view, 0, new FrameLayout.LayoutParams(-1, -1));
        root.setBackgroundColor(Color.BLACK);
        web.setBackgroundColor(Color.TRANSPARENT);

        exo.setMediaItem(MediaItem.fromUri(Uri.parse(url)), startMs);
        exo.setPlayWhenReady(false);
        exo.prepare();
        if (phone != null) phone.setVideo(exo);
    }

    /** Leaving the app stops the TV; a phone keeps playing. */
    void onPause() { if (phone == null && exo != null) exo.pause(); }

    /** Whether the page has to keep running although the app is out of sight. */
    boolean playsInBackground() { return phone != null && phone.isPlaying(); }

    void fullscreenEnded() {
        try {
            sendToPage(new JSONObject().put("type", "fullscreen").put("active", false));
        } catch (JSONException e) { throw new IllegalStateException(e); }
    }

    private void sendToPage(JSONObject message) {
        if (!closed) web.evaluateJavascript("window.__voltNativeHost&&window.__voltNativeHost(" + message + ")", null);
    }

    /** Hold off the TV's screensaver and sleep timer only while a video plays. */
    private void keepAwake(boolean on) {
        if (on) activity.getWindow().addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        else activity.getWindow().clearFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
    }

    /** A new page starts with nothing playing. */
    void pageStarted() {
        release();
        if (phone != null) {
            phone.setVideo(null);
            host.setFullscreen(false);
        }
    }

    /** Ends playback for good; the page that owned this player is closing. */
    void close() {
        closed = true;
        release();
        if (phone != null) phone.release();
    }

    void release() {
        main.removeCallbacks(ticker);
        keepAwake(false);
        generation++;
        if (exo != null) {
            if (phone != null) phone.videoEnded();
            exo.release();
            exo = null;
        }
        if (view != null) {
            view.setPlayer(null);
            root.removeView(view);
            view = null;
        }
        web.setBackgroundColor(Color.BLACK);
    }

    /**
     * How far the watchable part of a broadcast has moved since it was opened. ExoPlayer counts
     * from the start of that part; the page needs positions that stay put. Zero for a film.
     */
    private long windowOffsetMs() {
        Timeline timeline = exo.getCurrentTimeline();
        return timeline.isEmpty() ? 0
                : timeline.getWindow(exo.getCurrentMediaItemIndex(), new Timeline.Window()).getPositionInFirstPeriodMs();
    }

    private void emit(String type) { emit(type, null); }

    private void emit(String type, JSONObject extra) {
        if (exo == null && !"error".equals(type)) return;
        JSONObject state = extra != null ? extra : new JSONObject();
        try {
            state.put("type", type);
            if (exo != null) {
                long duration = exo.getDuration();
                long offset = windowOffsetMs();
                state.put("positionMs", offset + Math.max(0, exo.getCurrentPosition()));
                state.put("durationMs", duration == C.TIME_UNSET ? -1 : offset + duration);
                state.put("bufferedMs", offset + Math.max(0, exo.getBufferedPosition()));
                if (exo.isCurrentMediaItemLive() && duration != C.TIME_UNSET) {
                    state.put("live", true);
                    state.put("seekStartMs", offset);
                    state.put("seekEndMs", offset + duration);
                }
                state.put("paused", !exo.getPlayWhenReady());
                state.put("ended", exo.getPlaybackState() == Player.STATE_ENDED);
                state.put("ready", exo.getPlaybackState() == Player.STATE_READY
                        || exo.getPlaybackState() == Player.STATE_ENDED || metadataSent);
                VideoSize size = exo.getVideoSize();
                state.put("videoWidth", size.width);
                state.put("videoHeight", size.height);
            }
        } catch (JSONException e) {
            return;
        }
        String script = "window.__voltNativeVideo&&window.__voltNativeVideo(" + state + ")";
        if (Looper.myLooper() == Looper.getMainLooper()) web.evaluateJavascript(script, null);
        else main.post(() -> web.evaluateJavascript(script, null));
    }

    // ---- Capabilities ----

    private JSONObject buildProfile() throws JSONException {
        Set<String> videoTypes = new LinkedHashSet<>();
        Set<String> audioTypes = new LinkedHashSet<>();
        boolean hevcMain10 = false;
        JSONArray dolbyProfiles = new JSONArray();
        Map<Integer, Integer> dolbyLevels = new HashMap<>();
        for (MediaCodecInfo info : new MediaCodecList(MediaCodecList.REGULAR_CODECS).getCodecInfos()) {
            if (info.isEncoder()) continue;
            for (String type : info.getSupportedTypes()) {
                String mime = type.toLowerCase(Locale.ROOT);
                if (mime.startsWith("video/")) videoTypes.add(mime);
                else if (mime.startsWith("audio/")) audioTypes.add(mime);
                try {
                    MediaCodecInfo.CodecCapabilities caps = info.getCapabilitiesForType(type);
                    for (MediaCodecInfo.CodecProfileLevel level : caps.profileLevels) {
                        if (mime.equals(MimeTypes.VIDEO_H265) && (level.profile
                                == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10
                                || level.profile == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10HDR10)) {
                            hevcMain10 = true;
                        }
                        if (mime.equals(MimeTypes.VIDEO_DOLBY_VISION)) {
                            int profile = dolbyProfileNumber(level.profile);
                            int number = Integer.numberOfTrailingZeros(level.level) + 1;
                            if (profile > 0 && level.level > 0) {
                                dolbyLevels.merge(profile, number, Math::max);
                            }
                        }
                    }
                } catch (IllegalArgumentException ignored) { }
            }
        }

        int[] hdrTypes = new int[0];
        int maxWidth = 1920;
        int maxHeight = 1080;
        Display display = activity.getWindowManager().getDefaultDisplay();
        if (display != null) {
            if (Build.VERSION.SDK_INT >= 34) hdrTypes = display.getMode().getSupportedHdrTypes();
            else if (display.getHdrCapabilities() != null) hdrTypes = display.getHdrCapabilities().getSupportedHdrTypes();
            for (Display.Mode mode : display.getSupportedModes()) {
                maxWidth = Math.max(maxWidth, Math.max(mode.getPhysicalWidth(), mode.getPhysicalHeight()));
                maxHeight = Math.max(maxHeight, Math.min(mode.getPhysicalWidth(), mode.getPhysicalHeight()));
            }
        }
        boolean displayHdr10 = contains(hdrTypes, Display.HdrCapabilities.HDR_TYPE_HDR10);
        boolean displayDolby = contains(hdrTypes, Display.HdrCapabilities.HDR_TYPE_DOLBY_VISION);
        boolean hdr = displayHdr10 && hevcMain10;
        if (displayDolby && hdr) {
            for (Map.Entry<Integer, Integer> entry : dolbyLevels.entrySet()) {
                dolbyProfiles.put(new JSONObject().put("profile", entry.getKey()).put("maxLevel", entry.getValue()));
            }
        }

        JSONArray video = new JSONArray();
        if (videoTypes.contains(MimeTypes.VIDEO_H264)) video.put(videoCodec("h264", "baseline", "main", "high"));
        if (videoTypes.contains(MimeTypes.VIDEO_H265)) {
            video.put(hevcMain10 ? videoCodec("hevc", "main", "main10") : videoCodec("hevc", "main"));
        }
        if (videoTypes.contains(MimeTypes.VIDEO_AV1)) video.put(videoCodec("av1", "main"));
        if (videoTypes.contains(MimeTypes.VIDEO_VP9)) video.put(videoCodec("vp9", "profile0", "profile2"));

        AudioCapabilities passthrough = AudioCapabilities.getCapabilities(activity);
        JSONArray audio = new JSONArray();
        audio.put(audioCodec("aac", 8));
        audio.put(audioCodec("mp3", 2));
        audio.put(audioCodec("opus", 8));
        audio.put(audioCodec("vorbis", 8));
        audio.put(audioCodec("flac", 8));
        audio.put(audioCodec("pcm_s16le", 8));
        audio.put(audioCodec("pcm_s24le", 8));
        if (audioTypes.contains(MimeTypes.AUDIO_AC3) || passthrough.supportsEncoding(AudioFormat.ENCODING_AC3)) {
            audio.put(audioCodec("ac3", 6));
        }
        if (audioTypes.contains(MimeTypes.AUDIO_E_AC3) || passthrough.supportsEncoding(AudioFormat.ENCODING_E_AC3)) {
            audio.put(audioCodec("eac3", 8));
        }
        if (audioTypes.contains(MimeTypes.AUDIO_DTS) || passthrough.supportsEncoding(AudioFormat.ENCODING_DTS)) {
            audio.put(audioCodec("dts", 8));
        }
        if (passthrough.supportsEncoding(AudioFormat.ENCODING_DOLBY_TRUEHD)) audio.put(audioCodec("truehd", 8));

        JSONArray containers = new JSONArray();
        for (String container : new String[]{"mkv", "matroska", "webm", "mp4", "m4v", "mov"}) containers.put(container);

        return new JSONObject()
                .put("browserFamily", "volt_exoplayer")
                .put("browserVersion", "media3")
                .put("supportedDirectPlayContainers", containers)
                .put("supportedVideoCodecs", video)
                .put("supportedAudioCodecs", audio)
                .put("supportsNativeHls", true)
                .put("supportsManagedHls", false)
                .put("supportsPlaybackRate", true)
                .put("supportsPictureInPicture", false)
                .put("supportsAirPlay", false)
                .put("supportsNativeAudioTracks", true)
                .put("supportsTextSubtitles", true)
                .put("supportsImageSubtitles", false)
                .put("supportsHdr", hdr)
                .put("supportsDolbyVision", dolbyProfiles.length() > 0)
                .put("supportedDolbyVisionProfiles", dolbyProfiles)
                .put("maxWidth", maxWidth)
                .put("maxHeight", maxHeight)
                .put("maxVideoBitDepth", hevcMain10 ? 10 : 8)
                .put("maxVideoFrameRateMillifps", 120_000)
                .put("maxVideoRefFrames", JSONObject.NULL)
                .put("supportsInterlacedVideo", false)
                .put("supportsVideoRotation", true)
                .put("supportsAnamorphicVideo", true)
                .put("maxBitrateBps", JSONObject.NULL)
                .put("bandwidthHintBps", JSONObject.NULL)
                .put("supportsHlsFmp4", true);
    }

    private static JSONObject videoCodec(String codec, String... profiles) throws JSONException {
        JSONArray list = new JSONArray();
        for (String profile : profiles) list.put(profile);
        return new JSONObject().put("codec", codec).put("profiles", list).put("maxLevel", JSONObject.NULL);
    }

    private static JSONObject audioCodec(String codec, int channels) throws JSONException {
        return new JSONObject().put("codec", codec).put("maxChannels", channels);
    }

    private static boolean contains(int[] values, int value) {
        for (int candidate : values) if (candidate == value) return true;
        return false;
    }

    private static int dolbyProfileNumber(int profile) {
        switch (profile) {
            case MediaCodecInfo.CodecProfileLevel.DolbyVisionProfileDvheStn: return 5;
            case MediaCodecInfo.CodecProfileLevel.DolbyVisionProfileDvheDtb: return 7;
            case MediaCodecInfo.CodecProfileLevel.DolbyVisionProfileDvheSt: return 8;
            case MediaCodecInfo.CodecProfileLevel.DolbyVisionProfileDvav110: return 10;
            default: return 0;
        }
    }
}
