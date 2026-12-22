import { LiveGuide } from "./live-guide";
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { BrowseIcon } from "./browse";
import { NavLink, useSearchParams } from "react-router-dom";
import type { VoltRuntimeLike } from "./runtime/module";
import { BrowseSkeleton } from "./loading";
import { waitForLivePlaylist } from "./live-tv-playback";
import { isTelevision, isTelevisionBackKey } from "./device";
import { directionalTarget } from "./navigation";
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
export type KodiEntry = {id: string; name: string; folder: boolean; group?: string; groupId?: string};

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
      <span className="sidebar-symbol"><BrowseIcon name="live" /></span>Live TV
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
          throw Error("Update this client to use Live TV.");
        const data = await runtime.loadLiveTv(true, force);
        if (active) {
          setGuide(data.liveTv);
          setError("");
        }
      } catch (e) {
        if (active)
          setError(
            e instanceof Error ? e.message : "The guide could not load.",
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
  if (!guide && !error) return <BrowseSkeleton label="Loading TV guide" />;
  return <section className="live-tv-page reference-guide">
    <h1 className="sr-only">Live TV</h1>
    {error && <p role="alert">{error} <button onClick={() => setRetry(value => value+1)}>Retry guide</button></p>}
    {guide?.enabled ? <LiveGuide runtime={runtime} guide={guide} refresh={retry} onRefresh={() => setRetry(value=>value+1)}
      channelId={channelId} onChannelOpened={onChannelOpened} onPlaying={onPlaying}/> : guide && <div className="live-tv-empty"><h2>Live TV is off</h2>
      <p>Your server owner can enable it in Server settings → TV Guide. Live broadcasts are available to adult profiles.</p></div>}
  </section>;
}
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
  const stage = useRef<HTMLElement>(null);
  const transport = useRef<HTMLButtonElement>(null);
  const timeline = useRef<HTMLInputElement>(null);
  const retry = useRef<HTMLButtonElement>(null);
  const television = isTelevision(navigator.userAgent);
  const releaseSession = useRef<() => void>(() => {});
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
    if (television) stage.current?.focus({ preventScroll: true });
  }, [television]);
  useEffect(() => {
    if (!television) return;
    setControls(true);
    if (playing) controlsTimer.current = window.setTimeout(hideControls, 4000);
    return () => window.clearTimeout(controlsTimer.current);
  }, [playing, television]);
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
    setLoading(true);
    setError("");
    setPlaying(false);
    setTimeshift(null);
    async function start() {
      try {
        if (!runtime.startLiveTv)
          throw Error("Update this client to watch Live TV.");
        const { startLiveTv: session } = await runtime.startLiveTv(channel.id);
        id = session.id;
        if (!active) {
          release();
          return;
        }
        if (!session.streamUrl.startsWith("/media/live-tv/"))
          throw Error("The channel address is unavailable.");
        const v = video.current;
        if (!v) return;
        // Do not hand an unfinished playlist to a native player: some browsers
        // permanently reject that source after the first startup response.
        await waitForLivePlaylist(session.streamUrl, prepare.signal, channel.id.startsWith("kodi:") ? 65_000 : 45_000);
        if (!active) return;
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
              release();
              console.warn(
                `Volt Live TV playback failed: ${data.type}/${data.details} (HTTP ${data.response?.code ?? "unknown"})`,
              );
              setPlaying(false);
              setTimeshift(null);
              setLoading(false);
              setError(
                recording ? "This recording stopped. Try playing it again." : channel.id.startsWith("kodi:") ? "The live stream stopped. Try another channel." : "The channel could not play. Check tuner reception or try another channel.",
              );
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
          throw Error("This browser cannot play Live TV.");
        }
      } catch (e) {
        release();
        if (active) {
          setLoading(false);
          const reason = (e as { message?: unknown } | null)?.message;
          setError(typeof reason === "string" && reason ? reason : recording ? "Recording unavailable" : "Channel unavailable");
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

  function readTimeshift() {
    const media = video.current;
    if (!television || !media) return null;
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
    if (media.paused && key !== "MediaPause") void media.play().catch(() => setPlaying(false));
    else if (!media.paused && key !== "MediaPlay") media.pause();
  }

  function onTelevisionKey(event: KeyboardEvent<HTMLElement>) {
    if (!television) return;
    const key = event.key;
    if (isTelevisionBackKey(event)) {
      event.preventDefault();
      event.stopPropagation();
      if (event.repeat) return;
      if (controls && playing) hideControls();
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

  return (
    <section
      ref={stage}
      className={`live-tv-player${television ? " live-tv-fullscreen" : ""}`}
      aria-label={recording ? `${channel.name} recording` : `${channel.name} live playback`}
      role={television ? "dialog" : undefined}
      aria-modal={television || undefined}
      tabIndex={television ? -1 : undefined}
      onKeyDown={onTelevisionKey}
      onPointerMove={television ? showControls : undefined}
    >
      <header hidden={television && !controls}>
        <button
          className="watch-icon-button"
          aria-label={recording ? "Close recording" : "Close live channel"}
          onClick={onClose}
        >
          ←
        </button>
        <strong>{channel.name}</strong>
        {!recording && <span className="live-badge">LIVE</span>}
      </header>
      <video
        ref={video}
        controls={!television}
        autoPlay
        playsInline
        onDurationChange={() => setTimeshift(readTimeshift())}
        onTimeUpdate={() => setTimeshift(readTimeshift())}
        onPause={() => setPlaying(false)}
        onPlaying={() => {
          setPlaying(true);
          setLoading(false);
          setError("");
          onPlaying?.();
        }}
        onError={() => {
          releaseSession.current();
          setPlaying(false);
          setTimeshift(null);
          setLoading(false);
          setError(recording ? "This recording stopped. Try playing it again." : channel.id.startsWith("kodi:") ? "The live stream stopped. Try another channel." : "No signal. Try another channel or check your tuner.");
        }}
      />
      {television && <div className="live-tv-osd" hidden={!controls}>
        <div className="live-tv-programme">
          {current && <strong>{current.title}</strong>}
          {upcoming && <span>Up next · {upcoming.title}</span>}
        </div>
        {timeshift && <input
          ref={timeline}
          aria-label={recording ? "Recording timeline" : "Live timeline"}
          type="range"
          min={timeshift.start}
          max={timeshift.edge}
          step="0.1"
          value={timeshift.position}
          onChange={event => seekLive(Number(event.currentTarget.value))}
        />}
        <div className="live-tv-transport">
          <button ref={transport} type="button" className="primary-button"
            aria-label={`${playing ? "Pause" : "Play"} ${recording ? "recording" : "live channel"}`} disabled={loading || !!error}
            onClick={() => changePlayback()}>{playing ? "Pause" : "Play"}</button>
          {!recording && timeshift && timeshift.edge - timeshift.position > 2 && <button type="button" className="secondary-button"
            onClick={() => { timeline.current?.focus({ preventScroll: true }); seekLive(timeshift.edge); }}>Return to Live</button>}
        </div>
      </div>}
      {loading && !error && <p role="status">{recording ? "Opening recording…" : channel.id.startsWith("kodi:") ? "Opening add-on stream…" : "Tuning in…"}</p>}
      {error && (
        <div className="live-tv-error">
          <p role="alert">{error}</p>
          <button
            ref={retry}
            className="secondary-button"
            onClick={() => setAttempt((n) => n + 1)}
          >
            {recording ? "Try again" : "Retry channel"}
          </button>
        </div>
      )}
    </section>
  );
}


