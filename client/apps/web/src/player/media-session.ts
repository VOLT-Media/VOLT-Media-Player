import { useEffect, useEffectEvent } from "react";
import type { PlaybackControllerSnapshot, PlayerPlayable } from "../runtime/module";
import { useArtworkUrl } from "../browse";

export type MediaSessionActions = {
  play: () => void;
  pause: () => void;
  stop: () => void;
  seekBy: (deltaMs: number) => void;
  seekTo: (positionMs: number) => void;
  previous?: (() => void) | null;
  next?: (() => void) | null;
};

const POSITION_REFRESH_MS = 5_000;

/** Title, artwork and working buttons on lock screens, headsets, keyboards and the system media panel. */
export function useMediaSession({ playable, controller, accessToken, actions }: {
  playable: PlayerPlayable;
  controller: PlaybackControllerSnapshot;
  accessToken: string | null | undefined;
  actions: MediaSessionActions;
}) {
  const artwork = useArtworkUrl(playable.posterUrl ?? playable.backdropUrl, accessToken ?? null);
  const active = controller.playback !== null;
  const run = useEffectEvent((details: MediaSessionActionDetails) => {
    const seconds = details.seekOffset ?? 10;
    switch (details.action) {
      case "play": actions.play(); break;
      case "pause": actions.pause(); break;
      case "stop": actions.stop(); break;
      case "seekbackward": actions.seekBy(-seconds * 1000); break;
      case "seekforward": actions.seekBy(seconds * 1000); break;
      case "seekto": if (details.seekTime != null) actions.seekTo(details.seekTime * 1000); break;
      case "previoustrack": actions.previous?.(); break;
      case "nexttrack": actions.next?.(); break;
    }
  });

  useEffect(() => {
    const session = navigator.mediaSession;
    if (!session || !active || typeof MediaMetadata === "undefined") return;
    const episode = playable.itemKind === "EPISODE";
    session.metadata = new MediaMetadata({
      title: episode ? playable.displayTitle : playable.title,
      artist: episode ? playable.title : playable.library.name,
      album: episode ? playable.subtitle ?? "" : "",
      artwork: artwork ? [{ src: new URL(artwork, window.location.href).href }] : [],
    });
  }, [active, artwork, playable]);

  const hasPrevious = Boolean(actions.previous), hasNext = Boolean(actions.next);
  useEffect(() => {
    const session = navigator.mediaSession;
    if (!session || !active) return;
    const names: MediaSessionAction[] = ["play", "pause", "stop", "seekbackward", "seekforward", "seekto",
      ...(hasPrevious ? ["previoustrack" as const] : []), ...(hasNext ? ["nexttrack" as const] : [])];
    const set = (name: MediaSessionAction, handler: MediaSessionActionHandler | null) => {
      try { session.setActionHandler(name, handler); } catch { /* This browser has no such button. */ }
    };
    names.forEach(name => set(name, details => run(details)));
    return () => names.forEach(name => set(name, null));
  }, [active, hasPrevious, hasNext]);

  useEffect(() => {
    if (navigator.mediaSession && active) navigator.mediaSession.playbackState = controller.paused ? "paused" : "playing";
  }, [active, controller.paused]);

  // The system runs its own clock between updates, so only real changes need sending.
  const durationMs = controller.logicalRuntimeMs ?? 0;
  const positionMs = Math.min(controller.logicalPositionMs, durationMs);
  const reportPosition = useEffectEvent(() => {
    try {
      navigator.mediaSession?.setPositionState?.(durationMs > 0
        ? { duration: durationMs / 1000, position: Math.max(0, positionMs) / 1000, playbackRate: controller.playbackRate } : undefined);
    } catch { /* Refused by some browsers while a source is changing. */ }
  });
  const interval = Math.floor(positionMs / POSITION_REFRESH_MS);
  useEffect(() => {
    if (active) reportPosition();
  }, [active, controller.paused, controller.playbackRate, controller.phase, durationMs, interval]);

  useEffect(() => () => {
    const session = navigator.mediaSession;
    if (!session) return;
    session.metadata = null;
    session.playbackState = "none";
    try { session.setPositionState?.(); } catch { /* Nothing was shown. */ }
  }, []);
}
