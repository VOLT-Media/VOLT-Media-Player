import { useCallback, useEffect, useRef } from "react";

import type { PlaybackControllerSnapshot } from "@volt/web-foundation";

import type { VoltRuntimeLike } from "./runtime/module";

/** How often a playing title saves its position, so a closed tab or a TV switched
 * off mid-film still resumes close to where the viewer stopped. */
export const PROGRESS_SAVE_INTERVAL_MS = 15_000;

const SAVABLE_PHASES = new Set<PlaybackControllerSnapshot["phase"]>(["playing", "paused", "seeking", "recovering"]);

type SavedProgress = { sessionId: string; positionMs: number; paused: boolean };

/**
 * Saves the watch position while a title plays. Playback used to record its
 * position only when the viewer left the player, so a reload, a closed tab or a
 * crash lost the resume point.
 */
export function usePlaybackProgressSaver(runtime: VoltRuntimeLike, controller: PlaybackControllerSnapshot) {
  const latest = useRef(controller);
  latest.current = controller;
  const lastSaved = useRef<SavedProgress | null>(null);

  const save = useCallback(() => {
    const current = latest.current;
    const sessionId = current.playback?.session?.id;
    if (!sessionId || !SAVABLE_PHASES.has(current.phase) || current.scrubPreviewPositionMs !== null) return;
    const positionMs = Math.max(0, Math.round(current.logicalPositionMs));
    const previous = lastSaved.current;
    if (previous && previous.sessionId === sessionId && previous.paused === current.paused &&
        Math.abs(previous.positionMs - positionMs) < 1_000) return;
    lastSaved.current = { sessionId, positionMs, paused: current.paused };
    void Promise.resolve(runtime.reportPlaybackProgress({ playbackSessionId: sessionId, positionMs, isPaused: current.paused }))
      .catch(() => { lastSaved.current = null; });
  }, [runtime]);

  useEffect(() => {
    const timer = window.setInterval(save, PROGRESS_SAVE_INTERVAL_MS);
    const saveWhenHidden = () => { if (document.visibilityState === "hidden") save(); };
    document.addEventListener("visibilitychange", saveWhenHidden);
    window.addEventListener("pagehide", save);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", saveWhenHidden);
      window.removeEventListener("pagehide", save);
    };
  }, [save]);

  // A pause is the most likely moment to walk away.
  useEffect(() => {
    if (controller.paused) save();
  }, [controller.paused, save]);
}
