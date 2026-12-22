import { useEffect, useRef, type RefObject } from "react";
import type { Album, Track } from "./music-page";

type Controls = {
  onPrevious?: () => void; onNext?: () => void; onStop: () => void;
  /** Skip by some seconds. Audiobooks have these buttons; music has none. */
  onSkip?: (seconds: number) => void;
};

const EVENTS = ["play", "playing", "pause", "seeked", "loadedmetadata", "durationchange", "ratechange", "ended"];

/** Show the playing track on the lock screen, media keys and headphone buttons. */
export function useMusicMediaSession(audio: RefObject<HTMLAudioElement | null>, track: Track | undefined, album: Album | undefined, playKey: string, controls: Controls) {
  const latest = useRef(controls);
  latest.current = controls;
  const canPrevious = Boolean(controls.onPrevious);
  const canNext = Boolean(controls.onNext);
  const canSkip = Boolean(controls.onSkip);

  useEffect(() => {
    const session = navigator.mediaSession as MediaSession | undefined;
    const node = audio.current;
    if (!session || !node || !track) return;

    session.metadata = new MediaMetadata({
      title: track.title,
      artist: track.artist || album?.artist || "",
      album: album?.title ?? "",
      artwork: album?.artworkUrl ? [{ src: new URL(album.artworkUrl, document.baseURI).href }] : [],
    });
    const sync = () => {
      session.playbackState = node.paused ? "paused" : "playing";
      if (Number.isFinite(node.duration) && node.duration > 0) {
        session.setPositionState?.({
          duration: node.duration,
          position: Math.min(node.currentTime, node.duration),
          playbackRate: node.playbackRate || 1,
        });
      }
    };
    const seek = (seconds: number) => {
      node.currentTime = Math.max(0, Number.isFinite(node.duration) ? Math.min(seconds, node.duration) : seconds);
    };
    const actions: [MediaSessionAction, MediaSessionActionHandler | null][] = [
      ["play", () => void node.play().catch(() => {})],
      ["pause", () => node.pause()],
      ["seekto", details => { if (details.seekTime != null) seek(details.seekTime); }],
      ["previoustrack", canPrevious ? () => latest.current.onPrevious?.() : null],
      ["nexttrack", canNext ? () => latest.current.onNext?.() : null],
      ["seekbackward", canSkip ? details => latest.current.onSkip?.(-(details.seekOffset ?? 15)) : null],
      ["seekforward", canSkip ? details => latest.current.onSkip?.(details.seekOffset ?? 30) : null],
      ["stop", () => latest.current.onStop()],
    ];
    const handle = (action: MediaSessionAction, handler: MediaSessionActionHandler | null) => {
      try { session.setActionHandler(action, handler); } catch { /* This browser lacks the action. */ }
    };
    for (const [action, handler] of actions) handle(action, handler);
    for (const event of EVENTS) node.addEventListener(event, sync);
    sync();
    return () => {
      for (const event of EVENTS) node.removeEventListener(event, sync);
      for (const [action] of actions) handle(action, null);
      session.metadata = null;
      session.playbackState = "none";
    };
  }, [audio, track, album, playKey, canPrevious, canNext, canSkip]);
}
