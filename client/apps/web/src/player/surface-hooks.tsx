import { useCallback, useEffect, useEffectEvent, useRef, useState } from "react";

const TOAST_MS = 1_800;
const VOLUME_KEY = "volt.player.volume";

type Toast = { id: number; text: string } | null;

/** A short confirmation over the picture: "Volume 60%", "1.5× speed". */
export function usePlayerToast() {
  const [toast, setToast] = useState<Toast>(null);
  const timer = useRef<number | undefined>(undefined);
  const announce = useCallback((text: string) => {
    window.clearTimeout(timer.current);
    setToast(current => ({ id: (current?.id ?? 0) + 1, text }));
    // Longer sentences need longer to read.
    timer.current = window.setTimeout(() => setToast(null), TOAST_MS + Math.max(0, text.length - 20) * 40);
  }, []);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  return { toast, announce };
}

export function PlayerToast({ toast }: { toast: Toast }) {
  return <div className="player-toast" aria-live="polite">{toast && <span key={toast.id}>{toast.text}</span>}</div>;
}

/** Keeps this device's volume from one title to the next. */
export function useStoredVolume(video: HTMLVideoElement | null) {
  useEffect(() => {
    if (!video) return;
    try {
      const stored = JSON.parse(localStorage.getItem(VOLUME_KEY) ?? "null") as { volume?: unknown; muted?: unknown } | null;
      if (typeof stored?.volume === "number" && stored.volume >= 0 && stored.volume <= 1) video.volume = stored.volume;
      if (stored?.muted === true) video.muted = true;
    } catch { /* Start at full volume. */ }
    const save = () => {
      try { localStorage.setItem(VOLUME_KEY, JSON.stringify({ volume: video.volume, muted: video.muted })); } catch { /* This visit only. */ }
    };
    video.addEventListener("volumechange", save);
    return () => video.removeEventListener("volumechange", save);
  }, [video]);
}

type PresentationVideo = HTMLVideoElement & {
  webkitSupportsPresentationMode?: (mode: string) => boolean;
  webkitSetPresentationMode?: (mode: string) => void;
  webkitPresentationMode?: string;
};

export function usePictureInPicture(video: HTMLVideoElement | null) {
  const [active, setActive] = useState(false);
  const target = video as PresentationVideo | null;
  const standard = Boolean(target && document.pictureInPictureEnabled && typeof target.requestPictureInPicture === "function");
  const available = standard || Boolean(target?.webkitSupportsPresentationMode?.("picture-in-picture"));
  useEffect(() => {
    if (!target) return;
    const changed = () => setActive(document.pictureInPictureElement === target || target.webkitPresentationMode === "picture-in-picture");
    const names = ["enterpictureinpicture", "leavepictureinpicture", "webkitpresentationmodechanged"];
    names.forEach(name => target.addEventListener(name, changed));
    return () => names.forEach(name => target.removeEventListener(name, changed));
  }, [target]);
  const toggle = () => {
    if (!target) return;
    if (!standard) target.webkitSetPresentationMode?.(active ? "inline" : "picture-in-picture");
    else if (document.pictureInPictureElement) void document.exitPictureInPicture().catch(() => undefined);
    // Refused until the video has loaded; the button simply does nothing yet.
    else void target.requestPictureInPicture().catch(() => undefined);
  };
  return { available, active, toggle };
}

/** Stops at a clock time, or after the current episode. */
export type SleepTimer = { minutes: number; at: number } | "episode" | null;

export function sleepTimerFor(value: string): SleepTimer {
  if (value === "episode") return "episode";
  const minutes = Number(value);
  return minutes > 0 ? { minutes, at: Date.now() + minutes * 60_000 } : null;
}

export function useSleepTimer(timer: SleepTimer, onElapsed: () => void) {
  const elapsed = useEffectEvent(onElapsed);
  const at = timer && timer !== "episode" ? timer.at : null;
  useEffect(() => {
    if (at === null) return;
    const id = window.setTimeout(() => elapsed(), Math.max(0, at - Date.now()));
    return () => window.clearTimeout(id);
  }, [at]);
}
