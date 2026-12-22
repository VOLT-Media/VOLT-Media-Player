import { msg, t } from "@volt/web-foundation";
import { LiveGuide } from "./live-guide";
import { useCallback, useEffect, useEffectEvent, useLayoutEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { createPortal } from "react-dom";
import { BrowseIcon } from "./browse";
import { NavLink, useSearchParams } from "react-router-dom";
import type { VoltRuntimeLike } from "./runtime/module";
import { BrowseSkeleton } from "./loading";
import { waitForLivePlaylist } from "./live-tv-playback";
import { isTelevision, isTelevisionBackKey } from "./device";
import { directionalTarget } from "./navigation";
import { attachNativeVideo, nativeVideoBridge, setNativeAudioOrdinal } from "./native-video";
import { usePictureInPicture } from "./player/surface-hooks";
import { RemoteIcon, useAirPlay } from "./remote/device-picker";
import "./live-tv.css";
export type LiveProgram = {
  title: string;
  description: string;
  category?: string;
  isNew?: boolean;
  startsAt: number;
  endsAt: number;
};
export type LiveChannel = {
  id: string;
  name: string;
  number: string;
  group: string;
  sourceName: string;
  programs: LiveProgram[];
};
export type LiveTvGuide = {
  dvrSupported?: boolean;
  kodiSources?: { id: string; name: string }[];
  enabled: boolean;
  provider: { name: string; url: string } | null;
  channels: LiveChannel[];
};
/** Home rows also name the add-on an entry came from and its top menu. */
export type KodiEntry = {id: string; name: string; folder: boolean; group?: string | null; groupId?: string | null};

/** Whether this server has Live TV switched on, so its links show only when useful. */
export function useLiveTvEnabled(runtime: VoltRuntimeLike) {
  const [enabled, setEnabled] = useState(false);
  useEffect(() => {
    let active = true;
    const refresh = () => {
      void runtime
        .loadLiveTv?.(false)
        .then((data) => {
          if (active) setEnabled(data.liveTv.enabled);
        })
        .catch(() => {
          if (active) setEnabled(false);
        });
    };
    refresh();
    window.addEventListener("focus", refresh);
    const timer = setInterval(refresh, 60000);
    return () => {
      active = false;
      clearInterval(timer);
      window.removeEventListener("focus", refresh);
    };
  }, [runtime]);
  return enabled;
}

export function LiveTvNavigation({ runtime, enabled: known }: { runtime: VoltRuntimeLike; enabled?: boolean }) {
  const polled = useLiveTvEnabled(known === undefined ? runtime : NO_LIVE_TV_RUNTIME);
  const enabled = known ?? polled;
  return enabled ? (
    <NavLink
      className={({ isActive }) => `nav-link${isActive ? " current" : ""}`}
      to="/player/live-tv"
    >
      <span className="sidebar-symbol"><BrowseIcon name="live" /></span>{t("Live TV")}
    </NavLink>
  ) : null;
}
const NO_LIVE_TV_RUNTIME = {} as VoltRuntimeLike;
export function LiveTvRoute({ runtime, onPlaying }: { runtime: VoltRuntimeLike; onPlaying?: () => void }) {
  const [params, setParams] = useSearchParams();
  return <LiveTvPage runtime={runtime} onPlaying={onPlaying} channelId={params.get("channel")} onChannelOpened={() => {
    const next = new URLSearchParams(params); next.delete("channel"); setParams(next,{replace:true});
  }} />;
}
export function LiveTvPage({ runtime, channelId, onChannelOpened, onPlaying }: { runtime: VoltRuntimeLike; channelId?: string | null; onChannelOpened?:()=>void; onPlaying?: () => void }) {
  const [guide, setGuide] = useState<LiveTvGuide | null>(null);
  const [error, setError] = useState("");
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    let active = true;
    async function load(force = false) {
      try {
        if (!runtime.loadLiveTv)
          throw Error(t("Update this client to use Live TV."));
        const data = await runtime.loadLiveTv(true, force);
        if (active) {
          setGuide(data.liveTv);
          setError("");
        }
      } catch (e) {
        if (active)
          setError(
            e instanceof Error ? e.message : t("The guide could not load."),
          );
      }
    }
    void load(retry > 0);
    const timer = setInterval(() => void load(), 60000);
    return () => {
      active = false;
      clearInterval(timer);
    };
  }, [runtime, retry]);
  if (!guide && !error) return <BrowseSkeleton label={t("Loading TV guide")} />;
  return <section className="live-tv-page reference-guide">
    <h1 className="sr-only">{t("Live TV")}</h1>
    {error && <p role="alert">{error} <button onClick={() => setRetry(value => value+1)}>{t("Retry guide")}</button></p>}
    {guide?.enabled ? <LiveGuide runtime={runtime} guide={guide} refresh={retry} onRefresh={() => setRetry(value=>value+1)}
      channelId={channelId} onChannelOpened={onChannelOpened} onPlaying={onPlaying}/> : guide && <div className="empty-note"><h2>{t("Live TV is off")}</h2>
      <p>{t("Your server owner can enable it in Server settings → TV Guide. Live broadcasts are available to adult profiles.")}</p></div>}
  </section>;
}
/** The channel on lock screens, headsets and media keys, whose next and previous change channel. */
function useLiveMediaSession({ channel, current, playing, onPlay, onPause, onStepChannel }: {
  channel: LiveChannel;
  current?: LiveProgram;
  playing: boolean;
  onPlay: () => void;
  onPause: () => void;
  onStepChannel?: (direction: -1 | 1) => void;
}) {
  const run = useEffectEvent((action: MediaSessionAction) => {
    if (action === "play") onPlay();
    else if (action === "nexttrack") onStepChannel?.(1);
    else if (action === "previoustrack") onStepChannel?.(-1);
    else onPause();
  });
  const title = current?.title ?? channel.name;
  const artist = current ? channel.name : channel.sourceName;
  useEffect(() => {
    if (!navigator.mediaSession || typeof MediaMetadata === "undefined") return;
    navigator.mediaSession.metadata = new MediaMetadata({ title, artist });
  }, [title, artist]);
  const canStep = Boolean(onStepChannel);
  useEffect(() => {
    const session = navigator.mediaSession;
    if (!session) return;
    const actions: MediaSessionAction[] = ["play", "pause", "stop", ...(canStep ? ["previoustrack" as const, "nexttrack" as const] : [])];
    const set = (action: MediaSessionAction, handler: MediaSessionActionHandler | null) => {
      try { session.setActionHandler(action, handler); } catch { /* This browser has no such button. */ }
    };
    actions.forEach(action => set(action, () => run(action)));
    return () => actions.forEach(action => set(action, null));
  }, [canStep]);
  useEffect(() => {
    if (navigator.mediaSession) navigator.mediaSession.playbackState = playing ? "playing" : "paused";
  }, [playing]);
  useEffect(() => () => {
    if (!navigator.mediaSession) return;
    navigator.mediaSession.metadata = null;
    navigator.mediaSession.playbackState = "none";
  }, []);
}

const PLAYER_ICONS = {
  pip: "M3 5h18v14H3Zm9 7h6v4h-6Z",
  fullscreen: "M4 9V4h5m6 0h5v5m0 6v5h-5m-6 0H4v-5",
} as const;
function PlayerIcon({ name }: { name: keyof typeof PLAYER_ICONS }) {
  return <svg className="remote-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7"
    strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={PLAYER_ICONS[name]} /></svg>;
}

/** A second failure this soon after reconnecting is shown instead of retried. */
const RECONNECT_INTERVAL_MS = 60_000;
const RECORDING_STOPPED = msg("This recording stopped. Try playing it again.");

export function LiveTvPlayer({
  runtime,
  channel,
  onClose,
  onUnavailable,
  onPlaying,
  current,
  upcoming,
  onStepChannel,
  recording = false,
}: {
  runtime: VoltRuntimeLike;
  channel: LiveChannel;
  onClose: () => void;
  onUnavailable?: () => void;
  onPlaying?: () => void;
  current?: LiveProgram;
  upcoming?: LiveProgram;
  onStepChannel?: (direction: -1 | 1) => void;
  /** A finished recording: starts at the beginning and moves freely. */
  recording?: boolean;
}) {
  const video = useRef<HTMLVideoElement>(null);
  const [videoElement, setVideoElement] = useState<HTMLVideoElement | null>(null);
  const attachVideo = useCallback((node: HTMLVideoElement | null) => { video.current = node; setVideoElement(node); }, []);
  const stage = useRef<HTMLElement>(null);
  const transport = useRef<HTMLButtonElement>(null);
  const timeline = useRef<HTMLInputElement>(null);
  const retry = useRef<HTMLButtonElement>(null);
  const television = isTelevision(navigator.userAgent);
  // The apps draw video beneath the whole page, so there the channel covers the guide,
  // as it always does on a TV, and brings its own controls.
  const native = nativeVideoBridge() !== null;
  const fullPage = television || native;
  const releaseSession = useRef<() => void>(() => {});
  const wantsPlay = useRef(false);
  const lost = useRef(false);
  const reconnectedAt = useRef(-Infinity);
  const unavailable = useRef(onUnavailable);
  unavailable.current = onUnavailable;
  const [error, setError] = useState(""),
    [loading, setLoading] = useState(true);
  const [attempt, setAttempt] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [controls, setControls] = useState(true);
  const [timeshift, setTimeshift] = useState<{ start: number; edge: number; position: number } | null>(null);
  const controlsTimer = useRef(0);
  const focusTimelineOnReveal = useRef(false);
  const liveSync = useRef<(() => number | null | undefined) | null>(null);

  function hideControls() {
    window.clearTimeout(controlsTimer.current);
    focusTimelineOnReveal.current = false;
    stage.current?.focus({ preventScroll: true });
    setControls(false);
  }

  function showControls() {
    setControls(true);
    window.clearTimeout(controlsTimer.current);
    if (playing) controlsTimer.current = window.setTimeout(hideControls, 4000);
  }

  useEffect(() => {
    if (fullPage) stage.current?.focus({ preventScroll: true });
  }, [fullPage]);
  useLayoutEffect(() => {
    if (!native) return;
    document.documentElement.dataset.liveVideo = "true";
    return () => { delete document.documentElement.dataset.liveVideo; };
  }, [native]);
  useEffect(() => () => {
    // Fullscreen lasts from one channel to the next, and ends with the last one.
    if (native && document.fullscreenElement && !document.querySelector(".live-tv-fullscreen")) void document.exitFullscreen();
  }, [native]);
  useEffect(() => {
    if (!fullPage) return;
    setControls(true);
    if (playing) controlsTimer.current = window.setTimeout(hideControls, 4000);
    return () => window.clearTimeout(controlsTimer.current);
  }, [playing, fullPage]);
  useEffect(() => {
    if (!television || !controls || loading) return;
    if (focusTimelineOnReveal.current && timeline.current) {
      focusTimelineOnReveal.current = false;
      timeline.current.focus({ preventScroll: true });
    } else if (error || document.activeElement === stage.current || document.activeElement === document.body) {
      (error ? retry.current : transport.current)?.focus({ preventScroll: true });
    }
  }, [controls, error, loading, television, timeshift !== null]);
  useEffect(() => {
    let active = true,
      id: string | undefined,
      disposeHls: (() => void) | undefined;
    function release() {
      if (!id) return;
      const session = id;
      id = undefined;
      void runtime.stopLiveTv?.(session).catch(() => {});
    }
    releaseSession.current = release;
    // Closing or reloading the page must hand the tuner back at once: many
    // homes have only one or two.
    const restored = (event: PageTransitionEvent) => {
      if (event.persisted) setAttempt((value) => value + 1);
    };
    window.addEventListener("pagehide", release);
    window.addEventListener("pageshow", restored);
    const prepare = new AbortController();
    lost.current = false;
    setLoading(true);
    setError("");
    setPlaying(false);
    setTimeshift(null);
    async function start() {
      try {
        if (!runtime.startLiveTv)
          throw Error(t("Update this client to watch Live TV."));
        const { startLiveTv: session } = await runtime.startLiveTv(channel.id);
        id = session.id;
        if (!active) {
          release();
          return;
        }
        if (!session.streamUrl.startsWith("/media/live-tv/"))
          throw Error(t("The channel address is unavailable."));
        const v = video.current;
        if (!v) return;
        // Do not hand an unfinished playlist to a native player: some browsers
        // permanently reject that source after the first startup response.
        await waitForLivePlaylist(session.streamUrl, prepare.signal, channel.id.startsWith("kodi:") ? 65_000 : 45_000);
        if (!active) return;
        if (attachNativeVideo(v, !recording)) {
          setNativeAudioOrdinal(-1); // The last film's choice of sound says nothing about this.
          v.src = session.streamUrl;
          void v.play();
          return;
        }
        const { default: Hls } = await import("hls.js");
        if (!active) return;
        const nativeHls = !!v.canPlayType("application/vnd.apple.mpegurl");
        const appleBrowser =
          /iP(hone|ad|od)|Macintosh/.test(navigator.userAgent) &&
          !/Chrome|Chromium|Edg\//.test(navigator.userAgent);
        const play = () =>
          void v.play().catch(() => {
            if (active) setLoading(false); // Allow a user gesture to start playback.
          });
        if (Hls.isSupported() && !(nativeHls && appleBrowser)) {
          // Chromium can advertise native HLS while its embedded media path
          // cannot play this stream. Use the same managed path as VOD there.
          const hls = new Hls({
            liveSyncDurationCount: 3,
            manifestLoadingTimeOut: 20000,
            // The list still grows while a recording is prepared, but it is not live.
            ...(recording ? { startPosition: 0, liveMaxLatencyDurationCount: Infinity } : {}),
          });
          if (!recording) liveSync.current = () => hls.latestLevelDetails?.live ? hls.liveSyncPosition : null;
          disposeHls = () => hls.destroy();
          hls.on(Hls.Events.ERROR, (_, data) => {
            if (data.fatal && active) {
              console.warn(
                `Volt Live TV playback failed: ${data.type}/${data.details} (HTTP ${data.response?.code ?? "unknown"})`,
              );
              failed.current(t("The channel could not play. Check tuner reception or try another channel."));
            }
          });
          hls.on(Hls.Events.MANIFEST_PARSED, () => {
            if (active) play();
          });
          hls.loadSource(session.streamUrl);
          hls.attachMedia(v);
        } else if (nativeHls) {
          v.src = session.streamUrl;
          v.load();
          play();
        } else {
          throw Error(t("This browser cannot play Live TV."));
        }
      } catch (e) {
        release();
        if (active) {
          setLoading(false);
          const reason = (e as { message?: unknown } | null)?.message;
          setError(typeof reason === "string" && reason ? reason : recording ? t("Recording unavailable") : t("Channel unavailable"));
          unavailable.current?.();
        }
      }
    }
    void start();
    return () => {
      active = false;
      window.removeEventListener("pagehide", release);
      window.removeEventListener("pageshow", restored);
      prepare.abort();
      liveSync.current = null;
      disposeHls?.();
      const v = video.current;
      if (v) {
        v.pause();
        v.removeAttribute("src");
        v.load();
      }
      release();
    };
  }, [runtime, channel.id, attempt]);

  // A broadcast that was playing gets one new session by itself: a tuner drops out now and
  // then, and the server gives a channel up while it stays paused.
  const failed = useRef<(message: string) => void>(() => {});
  failed.current = message => {
    releaseSession.current();
    setTimeshift(null);
    if (recording) {
      // Opening it again would start from the beginning, so that is left to the viewer.
      setPlaying(false);
      setLoading(false);
      setError(RECORDING_STOPPED);
    } else if (wantsPlay.current && !loading && performance.now() - reconnectedAt.current > RECONNECT_INTERVAL_MS) {
      reconnect();
    } else if (!wantsPlay.current && !loading) {
      lost.current = true;
    } else {
      setPlaying(false);
      setLoading(false);
      setError(channel.id.startsWith("kodi:") ? t("The live stream stopped. Try another channel.") : message);
    }
  };
  function reconnect() {
    reconnectedAt.current = performance.now();
    setAttempt(value => value + 1);
  }

  function readTimeshift() {
    const media = video.current;
    if (!fullPage || !media) return null;
    const sync = liveSync.current?.();
    const managedEdge = typeof sync === "number" && Number.isFinite(sync) ? sync : null;
    if (!recording && (liveSync.current ? managedEdge === null : media.duration !== Infinity)) return null;
    const range = media.seekable;
    if (!range.length) return null;
    const start = range.start(range.length - 1);
    const end = range.end(range.length - 1);
    const edge = recording ? end : Math.min(end, managedEdge ?? end - 2);
    return Number.isFinite(start) && Number.isFinite(edge) && edge - start > 2
      ? { start, edge, position: Math.max(start, Math.min(edge, media.currentTime)) }
      : null;
  }

  function seekLive(position: number) {
    const window = readTimeshift();
    const media = video.current;
    if (!window || !media) return;
    media.currentTime = Math.max(window.start, Math.min(window.edge, position));
    setTimeshift({ ...window, position: media.currentTime });
  }

  function changePlayback(key = "MediaPlayPause") {
    const media = video.current;
    if (!media || loading || error) return;
    if (lost.current) {
      if (key !== "MediaPause") reconnect();
      return;
    }
    if (media.paused && key !== "MediaPause") void media.play().catch(() => setPlaying(false));
    else if (!media.paused && key !== "MediaPlay") media.pause();
  }

  useLiveMediaSession({
    channel, current, playing, onStepChannel,
    onPlay: () => changePlayback("MediaPlay"), onPause: () => changePlayback("MediaPause"),
  });
  const pictureInPicture = usePictureInPicture(native && !television ? videoElement : null);
  const airPlay = useAirPlay(native && !television ? videoElement : null);
  function toggleFullscreen() {
    if (document.fullscreenElement) void document.exitFullscreen();
    // The channel's own element is replaced when the channel changes.
    else void document.documentElement.requestFullscreen();
  }

  function onStageTap(event: PointerEvent<HTMLElement>) {
    if (event.pointerType !== "touch") return;
    if (controls && playing && !(event.target as Element).closest("button, input")) hideControls();
    else showControls();
  }

  // Android's Back arrives as Escape on whatever has focus, which can be nothing at all.
  const closeOnEscape = useEffectEvent((event: globalThis.KeyboardEvent) => {
    if (event.key !== "Escape" || event.defaultPrevented) return;
    event.preventDefault();
    onClose();
  });
  useEffect(() => {
    if (!native || television) return;
    const listener = (event: globalThis.KeyboardEvent) => closeOnEscape(event);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, [native, television]);

  function onStageKey(event: KeyboardEvent<HTMLElement>) {
    if (!fullPage) return;
    const key = event.key === " " && !(event.target as Element).closest("button, input") ? "MediaPlayPause" : event.key;
    if (isTelevisionBackKey(event)) {
      event.preventDefault();
      event.stopPropagation();
      if (event.repeat) return;
      if (television && controls && playing) hideControls();
      else onClose();
    } else if (key === "ChannelUp" || key === "ChannelDown") {
      if (!onStepChannel) return;
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) onStepChannel(key === "ChannelUp" ? 1 : -1);
    } else if (["MediaPlayPause", "MediaPlay", "MediaPause"].includes(key) || (key === "Enter" && !controls)) {
      event.preventDefault();
      event.stopPropagation();
      showControls();
      if (!event.repeat) changePlayback(key);
    } else if (key === "MediaRewind" || key === "MediaFastForward" ||
      (key === "ArrowLeft" || key === "ArrowRight") && (!controls || event.target === timeline.current)) {
      event.preventDefault();
      event.stopPropagation();
      const range = readTimeshift();
      if (range) {
        if (!controls) focusTimelineOnReveal.current = true;
        showControls();
        seekLive(range.position + (key === "MediaRewind" || key === "ArrowLeft" ? -10 : 10));
      }
    } else if (key === "Tab" || ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(key)) {
      showControls();
      event.preventDefault();
      event.stopPropagation();
      const options = Array.from(event.currentTarget.querySelectorAll<HTMLElement>("button:not(:disabled), input"))
        .filter(option => !option.closest("[hidden]"));
      if (options.length === 0) return;
      const index = options.indexOf(document.activeElement as HTMLElement);
      const direction = key === "ArrowUp" || key === "ArrowLeft" || (key === "Tab" && event.shiftKey) ? -1 : 1;
      const primary = transport.current && options.includes(transport.current) ? transport.current : options[0];
      const next = index < 0 ? primary : key === "Tab"
        ? options[(index + direction + options.length) % options.length]
        : directionalTarget(options[index], options, key);
      next?.focus({ preventScroll: true });
    }
  }

  const player = (
    <section
      ref={stage}
      className={`live-tv-player${fullPage ? " live-tv-fullscreen" : ""}`}
      aria-label={recording ? t("{channel} recording", { channel: channel.name }) : t("{channel} live playback", { channel: channel.name })}
      role={fullPage ? "dialog" : undefined}
      aria-modal={fullPage || undefined}
      tabIndex={fullPage ? -1 : undefined}
      onKeyDown={onStageKey}
      onPointerMove={fullPage ? event => { if (event.pointerType !== "touch") showControls(); } : undefined}
      onPointerUp={fullPage ? onStageTap : undefined}
    >
      <header hidden={fullPage && !controls}>
        <button
          className="watch-icon-button"
          aria-label={recording ? t("Close recording") : t("Close live channel")}
          onClick={onClose}
        >
          ←
        </button>
        <strong>{channel.name}</strong>
        {!recording && <span className="live-badge">{t("LIVE")}</span>}
      </header>
      <video
        ref={attachVideo}
        controls={!fullPage}
        autoPlay
        playsInline
        onDurationChange={() => setTimeshift(readTimeshift())}
        onTimeUpdate={() => setTimeshift(readTimeshift())}
        onPlay={() => {
          wantsPlay.current = true;
          // Play was pressed on the lock screen, after the server gave this session up.
          if (lost.current) reconnect();
        }}
        onPause={() => {
          wantsPlay.current = false;
          setPlaying(false);
        }}
        onPlaying={() => {
          wantsPlay.current = true;
          setPlaying(true);
          setLoading(false);
          setError("");
          onPlaying?.();
        }}
        onError={() => failed.current(t("No signal. Try another channel or check your tuner."))}
      />
      {fullPage && <div className="live-tv-osd" hidden={!controls}>
        <div className="live-tv-programme">
          {current && <strong>{current.title}</strong>}
          {upcoming && <span>{t("Up next · {title}", { title: upcoming.title })}</span>}
        </div>
        {timeshift && <input
          ref={timeline}
          aria-label={recording ? t("Recording timeline") : t("Live timeline")}
          type="range"
          min={timeshift.start}
          max={timeshift.edge}
          step="0.1"
          value={timeshift.position}
          onChange={event => seekLive(Number(event.currentTarget.value))}
        />}
        <div className="live-tv-transport">
          <button ref={transport} type="button" className="primary-button"
            aria-label={recording ? playing ? t("Pause recording") : t("Play recording") : playing ? t("Pause live channel") : t("Play live channel")} disabled={loading || !!error}
            onClick={() => changePlayback()}>{playing ? t("Pause") : t("Play")}</button>
          {!recording && timeshift && timeshift.edge - timeshift.position > 2 && <button type="button" className="secondary-button"
            onClick={() => { timeline.current?.focus({ preventScroll: true }); seekLive(timeshift.edge); }}>{t("Return to Live")}</button>}
          {native && !television && <div className="live-tv-icons">
            {onStepChannel && <>
              <button type="button" className="live-tv-icon-button" aria-label={t("Previous channel")} onClick={() => onStepChannel(-1)}><RemoteIcon name="previous" /></button>
              <button type="button" className="live-tv-icon-button" aria-label={t("Next channel")} onClick={() => onStepChannel(1)}><RemoteIcon name="next" /></button>
            </>}
            {airPlay.available && <button type="button" className="live-tv-icon-button" aria-label="AirPlay" aria-pressed={airPlay.active}
              onClick={airPlay.show}><RemoteIcon name="airplay" /></button>}
            {pictureInPicture.available && <button type="button" className="live-tv-icon-button" aria-label={t("Picture in picture")} aria-pressed={pictureInPicture.active}
              onClick={pictureInPicture.toggle}><PlayerIcon name="pip" /></button>}
            <button type="button" className="live-tv-icon-button" aria-label={t("Full screen")} onClick={toggleFullscreen}><PlayerIcon name="fullscreen" /></button>
          </div>}
        </div>
      </div>}
      {loading && !error && <p role="status">{recording ? t("Opening recording…") : channel.id.startsWith("kodi:") ? t("Opening add-on stream…") : t("Tuning in…")}</p>}
      {error && (
        <div className="live-tv-error">
          <p role="alert">{error}</p>
          <button
            ref={retry}
            className="secondary-button"
            onClick={() => setAttempt((n) => n + 1)}
          >
            {recording ? t("Try again") : t("Retry channel")}
          </button>
        </div>
      )}
    </section>
  );
  return native ? createPortal(player, document.body) : player;
}


