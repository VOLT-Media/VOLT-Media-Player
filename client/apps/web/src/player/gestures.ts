import { useEffect, useRef, type PointerEvent as ReactPointerEvent } from "react";

const DOUBLE_TAP_MS = 300;
const SIDE_ZONE = 0.35;

export type TapZone = "back" | "forward" | "middle";

export function tapZone(x: number, width: number): TapZone {
  if (width <= 0) return "middle";
  return x < width * SIDE_ZONE ? "back" : x > width * (1 - SIDE_ZONE) ? "forward" : "middle";
}

/**
 * Pointer: click pauses, double-click fills the screen.
 * Touch: tap shows or hides the controls; two taps at a side skip, and more keep skipping.
 */
export function useVideoGestures({ chromeVisible, onToggle, onFullscreen, onShow, onHide, onSkip }: {
  chromeVisible: boolean;
  onToggle: () => void;
  onFullscreen: () => void;
  onShow: () => void;
  onHide: () => void;
  onSkip: (direction: -1 | 1) => void;
}) {
  const wasVisible = useRef(false);
  const lastTap = useRef({ at: 0, zone: "middle" as TapZone, skipping: false });
  const hideTimer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(hideTimer.current), []);
  return {
    // Captured before the stage shows its controls for the same press.
    onPointerDownCapture: () => { wasVisible.current = chromeVisible; },
    onPointerUp: (event: ReactPointerEvent<HTMLElement>) => {
      if (event.pointerType !== "touch") return;
      const rect = event.currentTarget.getBoundingClientRect();
      const zone = tapZone(event.clientX - rect.left, rect.width);
      const previous = lastTap.current;
      const now = event.timeStamp;
      const repeated = now - previous.at < DOUBLE_TAP_MS && zone === previous.zone;
      window.clearTimeout(hideTimer.current);
      if (repeated && zone !== "middle") {
        lastTap.current = { at: now, zone, skipping: true };
        onSkip(zone === "back" ? -1 : 1);
        return;
      }
      lastTap.current = { at: now, zone, skipping: false };
      if (wasVisible.current) hideTimer.current = window.setTimeout(onHide, DOUBLE_TAP_MS);
      else onShow();
    },
    onClick: (event: { nativeEvent: MouseEvent; detail: number }) => {
      if ((event.nativeEvent as PointerEvent).pointerType === "touch") return;
      onToggle();
    },
    onDoubleClick: (event: { nativeEvent: MouseEvent }) => {
      if ((event.nativeEvent as PointerEvent).pointerType === "touch" || lastTap.current.skipping) return;
      onFullscreen();
    },
  };
}
