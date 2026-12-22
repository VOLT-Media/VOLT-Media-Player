import { msg } from "@volt/web-foundation";
export const CARD_DETAILS_HINT = msg("Hold OK for details");

/** Only TV cards with a distinct Details action opt into the remote gesture. */
export function installCardRemote(): () => void {
  let press: { primary: HTMLElement; details: HTMLElement; start: number; keyTime: number; opened: boolean } | null = null;
  let timer = 0;
  let suppressClickUntil = 0;
  let activating = false;

  function activate(target: HTMLElement) {
    activating = true;
    try { target.click(); } finally { activating = false; }
  }
  function openDetails() {
    if (!press || press.opened || !press.details.isConnected || document.activeElement !== press.primary) return;
    press.opened = true;
    activate(press.details);
  }
  function cancel() {
    window.clearTimeout(timer);
    press = null;
    suppressClickUntil = 0;
  }
  function key(event: KeyboardEvent) {
    if (event.key === "Info" && event.type === "keydown" && !event.repeat) {
      const details = document.activeElement?.closest("[data-browse-card]")?.querySelector<HTMLElement>("[data-browse-details]:not(:disabled)");
      cancel();
      if (details) { event.preventDefault(); activate(details); }
      return;
    }
    if (event.key !== "Enter" || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) {
      if (event.type === "keydown") cancel();
      return;
    }
    if (event.type === "keydown" && !press && !event.repeat) {
      suppressClickUntil = 0;
      const primary = document.activeElement;
      if (!(primary instanceof HTMLElement) || !primary.matches("[data-browse-primary]:not(:disabled)") ||
          event.defaultPrevented) return;
      const details = primary.closest("[data-browse-card]")?.querySelector<HTMLElement>("[data-browse-details]:not(:disabled)");
      if (!details) return;
      press = { primary, details, start: performance.now(), keyTime: event.timeStamp, opened: false };
      timer = window.setTimeout(openDetails, 500);
    }
    if (!press) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    if (event.type === "keyup") {
      window.clearTimeout(timer);
      if (Math.max(performance.now() - press.start, event.timeStamp - press.keyTime) >= 500) openDetails();
      const { primary, opened } = press;
      press = null;
      suppressClickUntil = performance.now() + 450;
      if (!opened && primary.isConnected && document.activeElement === primary) activate(primary);
    }
  }
  function click(event: MouseEvent) {
    // Some WebViews synthesize an activation after the consumed keyup, even after navigation.
    if (!activating && event.detail === 0 && (press || performance.now() < suppressClickUntil)) {
      event.preventDefault();
      event.stopImmediatePropagation();
    }
  }
  document.addEventListener("keydown", key, true);
  document.addEventListener("keyup", key, true);
  document.addEventListener("click", click, true);
  document.addEventListener("pointerdown", cancel, true);
  window.addEventListener("blur", cancel);
  document.addEventListener("visibilitychange", cancel);
  return () => {
    cancel();
    document.removeEventListener("keydown", key, true);
    document.removeEventListener("keyup", key, true);
    document.removeEventListener("click", click, true);
    document.removeEventListener("pointerdown", cancel, true);
    window.removeEventListener("blur", cancel);
    document.removeEventListener("visibilitychange", cancel);
  };
}
