import { useSyncExternalStore } from "react";
import { isTelevision } from "./device";

// Use DOM key names throughout the player, including for remotes that send only legacy codes.
const remoteCodes: Record<number, string> = {
  13: "Enter", 27: "Escape", 37: "ArrowLeft", 38: "ArrowUp", 39: "ArrowRight", 40: "ArrowDown",
  415: "MediaPlay", 19: "MediaPause", 413: "MediaStop", 417: "MediaFastForward", 412: "MediaRewind",
  427: "ChannelUp", 428: "ChannelDown", 461: "Escape", 10009: "Escape", 10252: "MediaPlayPause",
  457: "Info",
};
/** LG remotes send the channel buttons as the page keys of a keyboard. */
const lgChannelKeys: Record<string, string> = { PageUp: "ChannelUp", PageDown: "ChannelDown" };
const gamepadButtons: Record<number, string> = {
  0: "Enter", 1: "Escape", 6: "MediaRewind", 7: "MediaFastForward", 9: "MediaPlayPause",
  12: "ArrowUp", 13: "ArrowDown", 14: "ArrowLeft", 15: "ArrowRight",
};
const modeEvent = "voltgamepadchange";
export const usingGamepad = () => document.documentElement.dataset.voltInput === "gamepad";
function subscribeMode(listener: () => void) {
  window.addEventListener(modeEvent, listener);
  return () => window.removeEventListener(modeEvent, listener);
}
export function useGamepadNavigation() {
  return useSyncExternalStore(subscribeMode, usingGamepad, () => false);
}
function setGamepad(active: boolean) {
  if (active === usingGamepad()) return;
  if (active) document.documentElement.dataset.voltInput = "gamepad";
  else delete document.documentElement.dataset.voltInput;
  window.dispatchEvent(new Event(modeEvent));
}

function dispatchKey(type: string, key: string, repeat = false) {
  const target = document.activeElement instanceof HTMLElement ? document.activeElement : document.body;
  const event = new KeyboardEvent(type, { key, repeat, bubbles: true, cancelable: true });
  const unhandled = target.dispatchEvent(event);
  // Script-generated Enter has no default activation in browsers. Let custom handlers take precedence.
  if (type === "keydown" && key === "Enter" && unhandled && !repeat) {
    if (target instanceof HTMLSelectElement) {
      try { target.showPicker(); } catch { /* Browsers may require a trusted gesture. */ }
    } else if (target.matches('a[href],button:not(:disabled),summary,input[type="checkbox"],input[type="radio"]')) {
      target.click();
    }
  }
  if (type === "keydown" && unhandled && target instanceof HTMLSelectElement && ["ArrowLeft","ArrowRight"].includes(key)) {
    const step = key === "ArrowRight" ? 1 : -1;
    let index = target.selectedIndex + step;
    while (target.options[index]?.disabled) index += step;
    if (target.options[index]) {
      target.selectedIndex = index;
      target.dispatchEvent(new Event("change", {bubbles: true}));
    }
  }
  return !unhandled;
}

/** A press on a phone that controls this screen: the same as one on its own remote. */
export function pressRemoteKey(key: string) {
  // Outside a TV this turns on directional navigation, as a gamepad does.
  if (!isTelevision(navigator.userAgent)) setGamepad(true);
  dispatchKey("keydown", key);
  dispatchKey("keyup", key);
}

export function installRemoteInput() {
  const television = isTelevision(navigator.userAgent);
  const lg = /web0s/i.test(navigator.userAgent);
  let frame = 0;
  const held = new Map<string, number>();
  const release = () => {
    for (const key of held.keys()) dispatchKey("keyup", key);
    held.clear();
  };
  function pads() {
    try { return Array.from(navigator.getGamepads?.() ?? []).filter((p): p is Gamepad => !!p && p.mapping === "standard"); }
    catch { return []; }
  }
  function poll(now: number) {
    frame = 0;
    if (document.hidden) { release(); return; }
    const connected = pads();
    const pressed = new Set<string>();
    for (const pad of connected) {
      pad.buttons.forEach((button, index) => { if (button.pressed && gamepadButtons[index]) pressed.add(gamepadButtons[index]); });
      const [x, y] = pad.axes;
      if (Math.max(Math.abs(x), Math.abs(y)) > 0.65) {
        pressed.add(Math.abs(x) >= Math.abs(y) ? (x < 0 ? "ArrowLeft" : "ArrowRight") : (y < 0 ? "ArrowUp" : "ArrowDown"));
      }
    }
    for (const key of held.keys()) {
      if (!pressed.has(key)) { held.delete(key); dispatchKey("keyup", key); }
    }
    for (const key of pressed) {
      const nextRepeat = held.get(key);
      if (nextRepeat === undefined || (now >= nextRepeat && /^(Arrow|MediaRewind|MediaFastForward)/.test(key))) {
        setGamepad(true);
        dispatchKey("keydown", key, nextRepeat !== undefined);
        held.set(key, now + (nextRepeat === undefined ? 360 : 110));
      }
    }
    if (connected.length) frame = requestAnimationFrame(poll);
    else setGamepad(false);
  }
  const resume = () => {
    if (!frame && !document.hidden && pads().length) frame = requestAnimationFrame(poll);
    if (document.hidden) release();
  };
  const pointer = () => setGamepad(false);
  function normalize(event: KeyboardEvent) {
    if (event.isTrusted) setGamepad(false);
    if (!television || event.altKey || event.ctrlKey || event.metaKey || event.defaultPrevented) return;
    const key = event.key === "Select" ? "Enter" : (!event.key || event.key === "Unidentified") ? remoteCodes[event.keyCode] :
      lg && event.isTrusted ? lgChannelKeys[event.key] : undefined;
    if (!key) return;
    event.stopImmediatePropagation();
    const handled = dispatchKey(event.type, key, event.repeat);
    // On Home a second Back passes through to the native host's normal exit.
    if (handled || key !== "Escape") event.preventDefault();
  }
  window.addEventListener("keydown", normalize, true);
  window.addEventListener("keyup", normalize, true);
  window.addEventListener("pointerdown", pointer, true);
  window.addEventListener("gamepadconnected", resume);
  window.addEventListener("blur", release);
  document.addEventListener("visibilitychange", resume);
  resume();
  return () => {
    cancelAnimationFrame(frame);
    release();
    setGamepad(false);
    window.removeEventListener("keydown", normalize, true);
    window.removeEventListener("keyup", normalize, true);
    window.removeEventListener("pointerdown", pointer, true);
    window.removeEventListener("gamepadconnected", resume);
    window.removeEventListener("blur", release);
    document.removeEventListener("visibilitychange", resume);
  };
}
