import { LiveGuide } from "./live-guide";
import { useEffect, useRef, useState } from "react";
import { BrowseIcon } from "./browse";
import { NavLink, useSearchParams } from "react-router-dom";
import type { VoltRuntimeLike } from "./runtime/module";
import { BrowseSkeleton } from "./loading";
import { waitForLivePlaylist } from "./live-tv-playback";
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
export type KodiEntry = {id: string; name: string; folder: boolean};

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
export function LiveTvRoute({ runtime }: { runtime: VoltRuntimeLike }) {
  const [params, setParams] = useSearchParams();
  return <LiveTvPage runtime={runtime} channelId={params.get("channel")} onChannelOpened={() => {
    const next = new URLSearchParams(params); next.delete("channel"); setParams(next,{replace:true});
  }} />;
}
export function LiveTvPage({ runtime, channelId, onChannelOpened }: { runtime: VoltRuntimeLike; channelId?: string | null; onChannelOpened?:()=>void }) {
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
      channelId={channelId} onChannelOpened={onChannelOpened}/> : guide && <div className="live-tv-empty"><h2>Live TV is off</h2>
      <p>Your server owner can enable it in Server settings → TV Guide. Live broadcasts are available to adult profiles.</p></div>}
  </section>;
}
export function LiveTvPlayer({
  runtime,
  channel,
  onClose,
  onUnavailable,
}: {
  runtime: VoltRuntimeLike;
  channel: LiveChannel;
  onClose: () => void;
  onUnavailable?: () => void;
}) {
  const video = useRef<HTMLVideoElement>(null);
  const releaseSession = useRef<() => void>(() => {});
  const unavailable = useRef(onUnavailable);
  unavailable.current = onUnavailable;
  const [error, setError] = useState(""),
    [loading, setLoading] = useState(true);
  const [attempt, setAttempt] = useState(0);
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
    const prepare = new AbortController();
    setLoading(true);
    setError("");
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
            if (active) setLoading(false); // Native controls allow a user gesture.
          });
        if (Hls.isSupported() && !(nativeHls && appleBrowser)) {
          // Chromium can advertise native HLS while its embedded media path
          // cannot play this stream. Use the same managed path as VOD there.
          const hls = new Hls({
            liveSyncDurationCount: 3,
            manifestLoadingTimeOut: 20000,
          });
          disposeHls = () => hls.destroy();
          hls.on(Hls.Events.ERROR, (_, data) => {
            if (data.fatal && active) {
              release();
              console.warn(
                `Volt Live TV playback failed: ${data.type}/${data.details} (HTTP ${data.response?.code ?? "unknown"})`,
              );
              setLoading(false);
              setError(
                channel.id.startsWith("kodi:") ? "The live stream stopped. Try another channel." : "The channel could not play. Check tuner reception or try another channel.",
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
          setError(e instanceof Error ? e.message : "Channel unavailable");
          unavailable.current?.();
        }
      }
    }
    void start();
    return () => {
      active = false;
      prepare.abort();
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
  return (
    <section
      className="live-tv-player"
      aria-label={`${channel.name} live playback`}
    >
      <header>
        <button
          className="watch-icon-button"
          aria-label="Close live channel"
          onClick={onClose}
        >
          ←
        </button>
        <strong>{channel.name}</strong>
        <span className="live-badge">LIVE</span>
      </header>
      <video
        ref={video}
        controls
        autoPlay
        playsInline
        onPlaying={() => {
          setLoading(false);
          setError("");
        }}
        onError={() => {
          releaseSession.current();
          setLoading(false);
          setError(channel.id.startsWith("kodi:") ? "The live stream stopped. Try another channel." : "No signal. Try another channel or check your tuner.");
        }}
      />
      {loading && !error && <p role="status">{channel.id.startsWith("kodi:") ? "Opening add-on stream…" : "Tuning in…"}</p>}
      {error && (
        <div className="live-tv-error">
          <p role="alert">{error}</p>
          <button
            className="secondary-button"
            onClick={() => setAttempt((n) => n + 1)}
          >
            Retry channel
          </button>
        </div>
      )}
    </section>
  );
}


