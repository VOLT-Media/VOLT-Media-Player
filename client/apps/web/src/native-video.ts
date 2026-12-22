import type { PlaybackProfile } from "@volt/web-foundation";

/**
 * The Android TV app can play streams with a native player (ExoPlayer) that handles
 * MKV, HDR, Dolby Vision and surround audio the WebView cannot. It draws the video
 * below the page; the shared player keeps its controls and drives it through a
 * <video> element whose media API is redirected to the native player.
 */
type NativeBridge = {
  profile(): string;
  load(url: string, startMs: number, audioOrdinal: number): void;
  play(): void;
  pause(): void;
  seek(ms: number): void;
  setRate(rate: number): void;
  stop(): void;
};

type NativeState = {
  type: string;
  positionMs?: number;
  durationMs?: number;
  bufferedMs?: number;
  paused?: boolean;
  ended?: boolean;
  ready?: boolean;
  videoWidth?: number;
  videoHeight?: number;
  code?: number;
  message?: string;
  /** A broadcast: only the part between these two positions can be watched. */
  live?: boolean;
  seekStartMs?: number;
  seekEndMs?: number;
};

declare global {
  interface Window {
    VoltNativeVideo?: NativeBridge;
    __voltNativeVideo?: (state: NativeState) => void;
  }
}

export function nativeVideoBridge(): NativeBridge | null {
  return typeof window !== "undefined" && window.VoltNativeVideo ? window.VoltNativeVideo : null;
}

export function nativePlaybackProfile(): PlaybackProfile | null {
  const bridge = nativeVideoBridge();
  if (!bridge) return null;
  try {
    const value = bridge.profile();
    return value ? JSON.parse(value) as PlaybackProfile : null;
  } catch {
    return null;
  }
}

/** Asks the app to start where the broadcast is now. Apps from before this start at its oldest part. */
const LIVE_EDGE = -1;
const shimmed = new WeakSet<HTMLVideoElement>();
let pendingAudioOrdinal = -1;

/** The file's audio track (counted among audio tracks) the next source should start on. */
export function setNativeAudioOrdinal(ordinal: number) {
  pendingAudioOrdinal = ordinal;
}

function setActive(active: boolean) {
  if (active) document.documentElement.dataset.nativeVideo = "active";
  else delete document.documentElement.dataset.nativeVideo;
}

/** With `live`, playback joins the broadcast instead of its oldest part, and has no end. */
export function attachNativeVideo(video: HTMLVideoElement, live = false): boolean {
  const bridge = nativeVideoBridge();
  if (!bridge) return false;
  if (shimmed.has(video)) return true;
  shimmed.add(video);
  video.dataset.nativeVideo = "true";

  let src = "";
  let positionMs = 0;
  let durationMs = Number.NaN;
  let bufferedMs = 0;
  let paused = true;
  let ended = false;
  let readyState = 0;
  let error: { code: number; message: string } | null = null;
  let rate = 1;
  let width = 0;
  let height = 0;
  let seeking = false;
  let liveRange: { start: number; end: number } | null = null;
  // Like a real <video>, a time set before the source loads is where playback starts.
  let pendingStartMs: number | null = null;

  const fire = (type: string) => video.dispatchEvent(new Event(type));
  const reset = () => {
    positionMs = 0; durationMs = Number.NaN; bufferedMs = 0; paused = true; ended = false;
    readyState = 0; error = null; width = 0; height = 0; seeking = false;
    liveRange = null;
  };
  const stop = () => {
    if (!src) return;
    src = "";
    reset();
    bridge.stop();
    setActive(false);
    fire("emptied");
  };

  window.__voltNativeVideo = (state: NativeState) => {
    if (!src || !document.contains(video)) return;
    if (typeof state.positionMs === "number" && !seeking) positionMs = state.positionMs;
    if (typeof state.durationMs === "number" && state.durationMs >= 0) durationMs = state.durationMs;
    if (typeof state.bufferedMs === "number") bufferedMs = state.bufferedMs;
    if (typeof state.paused === "boolean") paused = state.paused;
    if (typeof state.ended === "boolean") ended = state.ended;
    if (state.ready) readyState = Math.max(readyState, 4);
    if (state.videoWidth) width = state.videoWidth;
    if (state.videoHeight) height = state.videoHeight;
    if (live) liveRange = state.live && typeof state.seekStartMs === "number" && typeof state.seekEndMs === "number"
      ? { start: state.seekStartMs, end: state.seekEndMs } : null;
    switch (state.type) {
      case "loadedmetadata":
        readyState = 4;
        fire("durationchange"); fire("loadedmetadata"); fire("loadeddata");
        break;
      case "seeked":
        seeking = false;
        if (typeof state.positionMs === "number") positionMs = state.positionMs;
        fire("timeupdate"); fire("seeked");
        break;
      case "error":
        error = { code: state.code ?? 4, message: state.message ?? "Native playback failed." };
        console.warn("Volt native video error", error.message);
        fire("error");
        break;
      case "resize":
        fire("resize");
        break;
      default:
        fire(state.type);
        if (state.type === "timeupdate") fire("progress");
    }
  };

  const define = (name: string, descriptor: PropertyDescriptor) =>
    Object.defineProperty(video, name, { configurable: true, ...descriptor });
  define("src", {
    get: () => src,
    set: (value: string) => {
      if (!value) { stop(); return; }
      const next = new URL(value, window.location.href).href;
      // Reassigning the same file keeps the place instead of restarting the film.
      const startMs = live ? LIVE_EDGE : src && next === src ? positionMs : (pendingStartMs ?? 0);
      pendingStartMs = null;
      if (src) bridge.stop();
      reset();
      src = next;
      positionMs = Math.max(0, startMs);
      setActive(true);
      bridge.load(src, startMs, live ? -1 : pendingAudioOrdinal);
      if (rate !== 1) bridge.setRate(rate);
      fire("loadstart");
    },
  });
  define("currentSrc", { get: () => src });
  define("currentTime", {
    get: () => positionMs / 1000,
    set: (seconds: number) => {
      if (!Number.isFinite(seconds)) return;
      positionMs = Math.max(0, seconds * 1000);
      if (!src) { pendingStartMs = positionMs; return; }
      seeking = true;
      ended = false;
      bridge.seek(positionMs);
      fire("seeking");
    },
  });
  define("duration", { get: () => liveRange ? Infinity : durationMs / 1000 });
  define("paused", { get: () => paused });
  define("ended", { get: () => ended });
  define("seeking", { get: () => seeking });
  define("readyState", { get: () => readyState });
  define("networkState", { get: () => (src ? 2 : 0) });
  define("error", { get: () => error });
  define("videoWidth", { get: () => width });
  define("videoHeight", { get: () => height });
  define("buffered", {
    get: () => ({ length: src ? 1 : 0, start: () => 0, end: () => bufferedMs / 1000 }),
  });
  define("seekable", {
    get: () => liveRange
      ? { length: 1, start: () => liveRange!.start / 1000, end: () => liveRange!.end / 1000 }
      : { length: src && Number.isFinite(durationMs) ? 1 : 0, start: () => 0, end: () => durationMs / 1000 },
  });
  define("playbackRate", {
    get: () => rate,
    set: (value: number) => {
      if (!(value > 0) || value === rate) return;
      rate = value;
      if (src) bridge.setRate(value);
      fire("ratechange");
    },
  });
  define("play", {
    value: () => {
      if (!src) return Promise.reject(new DOMException("No source", "NotSupportedError"));
      // Like a real <video>, playing a finished file starts it over.
      if (ended) video.currentTime = 0;
      if (paused) { paused = false; fire("play"); }
      bridge.play();
      return Promise.resolve();
    },
  });
  define("pause", {
    value: () => {
      if (!src) return;
      bridge.pause();
      if (!paused) { paused = true; fire("pause"); }
    },
  });
  define("load", { value: () => { if (!src) stop(); } });
  const removeAttribute = video.removeAttribute.bind(video);
  define("removeAttribute", {
    value: (name: string) => {
      if (name.toLowerCase() === "src") stop();
      else removeAttribute(name);
    },
  });
  define("canPlayType", { value: () => "probably" });

  // Leaving the watch screen unmounts the element; stop the native player with it.
  const observer = new MutationObserver(() => {
    if (!document.contains(video)) {
      observer.disconnect();
      stop();
      shimmed.delete(video);
    }
  });
  observer.observe(document.body, { childList: true, subtree: true });
  return true;
}
