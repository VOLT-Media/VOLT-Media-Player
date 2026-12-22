import { t } from "@volt/web-foundation";
import { useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import type { PlayerPreferences } from "./preferences";
import { cuesAt, parseVtt, type SubtitleCue } from "./vtt";
import "./subtitles.css";

const TICK_MS = 100;
/** The TV's native player reports its position a few times a second; fill the gaps, briefly. */
const MAX_INTERPOLATION_MS = 600;
const RETRY_DELAYS_MS = [1_000, 3_000, 8_000];
const PREPARE_LIMIT_MS = 15 * 60_000;

export const SUBTITLE_SCALE: Record<PlayerPreferences["subtitleSize"], number> = { small: 0.75, medium: 1, large: 1.35, huge: 1.75 };
/** A size readable from the sofa: a line of text is about a twentieth of the picture. */
const TEXT_TO_PICTURE = 0.05;

const pause = (delayMs: number, signal: AbortSignal) => new Promise<void>((resolve, reject) => {
  const timer = window.setTimeout(resolve, delayMs);
  signal.addEventListener("abort", () => { window.clearTimeout(timer); reject(signal.reason); }, { once: true });
});

/** The first request for a track makes the server extract it, which takes a while for a big file. */
async function fetchCues(url: string, signal: AbortSignal, onPreparing: () => void): Promise<{ cues: SubtitleCue[]; waited: boolean }> {
  const startedAt = Date.now();
  let failures = 0, waits = 0;
  while (true) {
    let response = await fetch(url, { credentials: "same-origin", signal }).catch(() => null);
    if (signal.aborted) throw signal.reason;
    if (response?.ok) {
      const text = await response.text().catch(() => null);
      if (text !== null) return { cues: parseVtt(text), waited: waits + failures > 0 };
      // The connection broke halfway through.
      response = null;
    }
    if (response?.status === 503 && Date.now() - startedAt < PREPARE_LIMIT_MS) {
      if (++waits === 2) onPreparing();
      await pause(waits < 5 ? 1_000 : 3_000, signal);
    } else {
      if ((response && response.status < 500) || failures >= RETRY_DELAYS_MS.length) throw new Error(t("Subtitles could not be loaded."));
      await pause(RETRY_DELAYS_MS[failures++], signal);
    }
  }
}

/** Where the picture is inside the player, without its black bars. */
export function pictureBox(width: number, height: number, videoWidth: number, videoHeight: number, fill: boolean) {
  if (!width || !height || !videoWidth || !videoHeight || fill) return { width, height, left: 0, top: 0 };
  const scale = Math.min(width / videoWidth, height / videoHeight);
  const picture = { width: videoWidth * scale, height: videoHeight * scale };
  return { ...picture, left: (width - picture.width) / 2, top: (height - picture.height) / 2 };
}

function usePictureBox(video: HTMLVideoElement | null, fill: boolean) {
  const [box, setBox] = useState({ width: 0, height: 0, left: 0, top: 0 });
  useEffect(() => {
    if (!video) return;
    // The native TV player hides the element, so measure what it fills instead.
    const surface = video.parentElement ?? video;
    const measure = () => {
      const next = pictureBox(surface.clientWidth, surface.clientHeight, video.videoWidth, video.videoHeight, fill);
      setBox(current => current.width === next.width && current.height === next.height && current.top === next.top ? current : next);
    };
    measure();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(surface);
    window.addEventListener("resize", measure);
    video.addEventListener("resize", measure);
    video.addEventListener("loadedmetadata", measure);
    return () => {
      observer?.disconnect();
      window.removeEventListener("resize", measure);
      video.removeEventListener("resize", measure);
      video.removeEventListener("loadedmetadata", measure);
    };
  }, [video, fill]);
  return box;
}

type Look = Pick<PlayerPreferences, "subtitleSize" | "subtitleColor" | "subtitleBackground">;

export function SubtitleLines({ cues, look }: { cues: SubtitleCue[]; look: Look }) {
  return <>{cues.map((cue, index) => <p key={`${cue.startMs}-${index}`} className="volt-subtitle" dir="auto"
    data-color={look.subtitleColor} data-background={look.subtitleBackground}>
    {cue.lines.map((runs, line) => <span className="volt-subtitle-line" key={line}>{runs.map((run, part) =>
      <span key={part} style={{
        fontStyle: run.italic ? "italic" : undefined, fontWeight: run.bold ? 800 : undefined,
        textDecoration: run.underline ? "underline" : undefined,
      }}>{run.text}</span>)}</span>)}
  </p>)}</>;
}

/**
 * Draws subtitles over the picture instead of leaving it to the browser, so they look
 * the same everywhere, can be moved in time, and also show over the TV's native player.
 */
export function SubtitleLayer({ video, url, offsetMs, preferences, controlsVisible, fill = false, onPreparing, onReadyAfterWait, onError }: {
  video: HTMLVideoElement | null;
  url: string | null;
  /** Positive shows subtitles later. */
  offsetMs: number;
  preferences: PlayerPreferences;
  controlsVisible: boolean;
  fill?: boolean;
  onPreparing?: () => void;
  /** The subtitles arrived, but not at the first request. A `<track>` never asks again by itself. */
  onReadyAfterWait?: (url: string) => void;
  onError?: () => void;
}) {
  const [loaded, setLoaded] = useState<{ url: string; cues: SubtitleCue[] } | null>(null);
  const [visible, setVisible] = useState<SubtitleCue[]>([]);
  const box = usePictureBox(video, fill);
  const listeners = useRef({ onPreparing, onReadyAfterWait, onError });
  useEffect(() => { listeners.current = { onPreparing, onReadyAfterWait, onError }; });

  useEffect(() => {
    if (!url) return;
    const abort = new AbortController();
    fetchCues(url, abort.signal, () => listeners.current.onPreparing?.()).then(
      ({ cues, waited }) => {
        if (abort.signal.aborted) return;
        setLoaded({ url, cues });
        if (waited) listeners.current.onReadyAfterWait?.(url);
      },
      () => { if (!abort.signal.aborted) listeners.current.onError?.(); },
    );
    return () => abort.abort();
  }, [url]);

  const cues = useMemo(() => loaded && loaded.url === url ? loaded.cues : [], [loaded, url]);
  useEffect(() => {
    if (!video || cues.length === 0) { setVisible([]); return; }
    let reportedMs = -1, reportedAt = 0;
    const update = () => {
      const currentMs = video.currentTime * 1000;
      const now = performance.now();
      if (currentMs !== reportedMs) { reportedMs = currentMs; reportedAt = now; }
      const elapsed = video.paused || video.seeking || video.readyState < 3 ? 0
        : Math.min(MAX_INTERPOLATION_MS, (now - reportedAt) * video.playbackRate);
      const next = cuesAt(cues, currentMs + elapsed - offsetMs);
      setVisible(current => current.length === next.length && current.every((cue, index) => cue === next[index]) ? current : next);
    };
    update();
    const timer = window.setInterval(update, TICK_MS);
    video.addEventListener("seeked", update);
    return () => { window.clearInterval(timer); video.removeEventListener("seeked", update); };
  }, [video, cues, offsetMs]);

  if (!url || visible.length === 0) return null;
  const top = visible.filter(cue => cue.atTop || preferences.subtitlePosition === "top");
  const bottom = visible.filter(cue => !top.includes(cue));
  return <div className="volt-subtitles" aria-live="off" data-controls={controlsVisible || undefined}
    data-position={preferences.subtitlePosition}
    style={{
      left: box.left, top: box.top, width: box.width || "100%", height: box.height || "100%",
      "--subtitle-size": `${Math.max(14, (box.height || 720) * TEXT_TO_PICTURE * SUBTITLE_SCALE[preferences.subtitleSize])}px`,
      "--subtitle-bar": `${box.top}px`,
    } as CSSProperties}>
    <div className="volt-subtitles-top"><SubtitleLines cues={top} look={preferences} /></div>
    <div className="volt-subtitles-bottom"><SubtitleLines cues={bottom} look={preferences} /></div>
  </div>;
}
