import { useEffect, useEffectEvent } from "react";
import type { PlaybackControllerSnapshot, VoltRuntimeLike } from "../runtime/module";
import { managedWatchStreams } from "../runtime/adapters";

/** Bit rates match the server-side limits for each quality choice. */
export const QUALITY_STEPS = [
  { quality: "1080", height: 1080, bitsPerSecond: 10_000_000 },
  { quality: "720", height: 720, bitsPerSecond: 4_000_000 },
  { quality: "480", height: 480, bitsPerSecond: 1_500_000 },
] as const;

const STALL_WINDOW_MS = 60_000;
const STALLS_BEFORE_STEP = 3;
const LONG_STALL_MS = 8_000;
/** Some loading after a seek is expected, and more while a new stream starts. */
const SETTLE_MS = 5_000;
const START_SETTLE_MS = 15_000;
const CALM_BEFORE_STEP_UP_MS = 120_000;
const FORGET_AFTER_MS = 600_000;

/** The best step below the current one that the measured connection can carry. */
export function lowerStep(current: string, pictureHeight: number, measuredBitsPerSecond: number | null): string | null {
  const index = QUALITY_STEPS.findIndex(step => step.quality === current);
  const below = QUALITY_STEPS.slice(index + 1).filter(step => index >= 0 || !pictureHeight || step.height <= Math.max(480, pictureHeight));
  if (below.length === 0) return null;
  const affordable = measuredBitsPerSecond ? below.find(step => step.bitsPerSecond * 1.3 < measuredBitsPerSecond) : below[0];
  return (affordable ?? below[below.length - 1]).quality;
}

/** One step up, only when the connection has plenty to spare. */
export function higherStep(current: string, measuredBitsPerSecond: number | null): string | null {
  const index = QUALITY_STEPS.findIndex(step => step.quality === current);
  if (index <= 0 || !measuredBitsPerSecond) return null;
  const next = QUALITY_STEPS[index - 1];
  return measuredBitsPerSecond > next.bitsPerSecond * 2.5 ? next.quality : null;
}

type AutoState = { quality: string | null; changedAt: number; steppedUp: boolean };
// Survives the move to the next episode, so a slow connection is not rediscovered each time.
const states = new WeakMap<VoltRuntimeLike, AutoState>();

function autoState(runtime: VoltRuntimeLike): AutoState {
  let state = states.get(runtime);
  if (!state) states.set(runtime, state = { quality: null, changedAt: 0, steppedUp: false });
  return state;
}

/** The step Auto is on right now, or null while it plays the original. */
export function automaticQuality(runtime: VoltRuntimeLike, preference: string | undefined): string | null {
  const { quality } = autoState(runtime);
  return quality !== null && quality === preference ? quality : null;
}

/** The person chose a quality themselves. */
export function clearAutomaticQuality(runtime: VoltRuntimeLike) {
  states.delete(runtime);
}

/** Quality for a title opened from Auto: a recent slow spell still counts. */
export function startingQuality(runtime: VoltRuntimeLike, preferred: string): string {
  const { quality, changedAt } = autoState(runtime);
  return preferred === "auto" && quality && Date.now() - changedAt < FORGET_AFTER_MS ? quality : preferred;
}

/** Lowers the quality when Auto keeps stopping to load, and raises it again once the connection recovers. */
export function useAdaptiveQuality({ video, controller, runtime, onChange }: {
  video: HTMLVideoElement | null;
  controller: PlaybackControllerSnapshot;
  runtime: VoltRuntimeLike;
  onChange: (quality: string, direction: "down" | "up") => Promise<unknown>;
}) {
  const preference = controller.qualityPreference ?? "auto";
  // "convert" is Auto after the original file would not play.
  const automatic = preference === "auto" || preference === "convert" || automaticQuality(runtime, preference) !== null;
  const playbackId = controller.playback?.session.id;

  const step = useEffectEvent(async (direction: "down" | "up") => {
    if (!video) return false;
    const measured = managedWatchStreams.get(video)?.bandwidthEstimate;
    const bandwidth = measured && Number.isFinite(measured) ? measured : null;
    const next = direction === "down" ? lowerStep(preference, video.videoHeight, bandwidth) : higherStep(preference, bandwidth);
    if (!next) return false;
    const state = autoState(runtime);
    const previous = { ...state };
    Object.assign(state, { quality: next, changedAt: Date.now(), steppedUp: state.steppedUp || direction === "up" });
    try {
      await onChange(next, direction);
    } catch {
      Object.assign(state, previous);
    }
    return true;
  });

  useEffect(() => {
    if (!video || !automatic || !playbackId) return;
    let settledAt = Date.now() + START_SETTLE_MS;
    let started = false;
    let stallStartedAt: number | null = null;
    let lastStallAt = Date.now();
    let changing = false;
    let stalls: number[] = [];
    const settle = (forMs: number) => { settledAt = Date.now() + forMs; stallStartedAt = null; };
    const seeking = () => settle(started ? SETTLE_MS : START_SETTLE_MS);
    const change = (direction: "down" | "up") => {
      if (changing) return;
      changing = true;
      stalls = [];
      stallStartedAt = null;
      void step(direction).finally(() => { changing = false; started = false; settle(START_SETTLE_MS); });
    };
    const waiting = () => {
      if (video.paused || video.seeking || Date.now() < settledAt) return;
      stallStartedAt ??= Date.now();
    };
    const playing = () => {
      if (!started) { started = true; settle(SETTLE_MS); return; }
      if (stallStartedAt === null) return;
      lastStallAt = Date.now();
      stallStartedAt = null;
      stalls = [...stalls.filter(at => lastStallAt - at < STALL_WINDOW_MS), lastStallAt];
      if (stalls.length >= STALLS_BEFORE_STEP) change("down");
    };
    const timer = window.setInterval(() => {
      if (video.paused) { stallStartedAt = null; return; }
      // A seek or a start that never finishes loading sends no further events.
      if (video.readyState < HTMLMediaElement.HAVE_FUTURE_DATA && Date.now() >= settledAt) stallStartedAt ??= Date.now();
      if (stallStartedAt !== null && Date.now() - stallStartedAt >= LONG_STALL_MS) change("down");
      else if (stallStartedAt === null && !autoState(runtime).steppedUp && autoState(runtime).quality !== null &&
        Date.now() - Math.max(lastStallAt, autoState(runtime).changedAt) >= CALM_BEFORE_STEP_UP_MS) change("up");
    }, 1_000);
    video.addEventListener("waiting", waiting);
    video.addEventListener("playing", playing);
    video.addEventListener("seeking", seeking);
    return () => {
      window.clearInterval(timer);
      video.removeEventListener("waiting", waiting);
      video.removeEventListener("playing", playing);
      video.removeEventListener("seeking", seeking);
    };
  }, [video, automatic, playbackId, runtime]);
}
