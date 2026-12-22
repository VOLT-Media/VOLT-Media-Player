import { t } from "@volt/web-foundation";
import { useEffect, useState } from "react";
import { isTelevisionBackKey } from "./device";
import { SavedDialog } from "./saved-lists";
import "./television-app.css";

/**
 * The installed Samsung and LG apps are a small launcher (client/apps/tv-launcher)
 * that opens this player from the viewer's own server. This is the player's half:
 * remote keys, leaving the app, and going back to choose another server.
 */
export type TelevisionApp = "tizen" | "webos" | "vidaa";

type TizenWindow = Window & {
  tizen?: {
    application?: { getCurrentApplication(): { exit(): void } };
    tvinputdevice?: { registerKey(name: string): void };
  };
  webapis?: { appcommon?: { AppCommonScreenSaverState: Record<string, unknown>; setScreenSaver(state: unknown): void } };
};

const APP_KEY = "volt.television-app";
/** Arrow keys, OK, Back and the volume keys always arrive; a Samsung app has to ask for these. */
const TIZEN_KEYS = ["MediaPlayPause", "MediaPlay", "MediaPause", "MediaStop", "MediaRewind", "MediaFastForward", "ChannelUp", "ChannelDown", "Info"];

const session = {
  get: (key: string) => { try { return sessionStorage.getItem(key); } catch { return null; } },
  set: (key: string, value: string) => { try { sessionStorage.setItem(key, value); } catch { /* Only convenience is lost. */ } },
};

export function televisionApp(): TelevisionApp | null {
  const app = session.get(APP_KEY);
  return app === "tizen" || app === "webos" || app === "vidaa" ? app : null;
}

/** Runs before the first page: remembers which app opened the player, and prepares its remote. */
export function initializeTelevisionApp() {
  const address = new URL(location.href), app = address.searchParams.get("tv-app");
  if (app !== null) {
    if (/^(tizen|webos|vidaa)$/.test(app)) session.set(APP_KEY, app);
    address.searchParams.delete("tv-app");
    history.replaceState(history.state, "", address.pathname + address.search + address.hash);
  }
  if (!televisionApp()) return;
  const { tizen, webapis } = window as TizenWindow;
  for (const key of TIZEN_KEYS) {
    // One name that a model does not know must not cost the others.
    try { tizen?.tvinputdevice?.registerKey(key); } catch { /* This remote has no such key. */ }
  }
  const keepAwake = (event: Event) => {
    const common = webapis?.appcommon;
    if (!common || !(event.target instanceof HTMLVideoElement)) return;
    try {
      common.setScreenSaver(common.AppCommonScreenSaverState[event.type === "playing" ? "SCREEN_SAVER_OFF" : "SCREEN_SAVER_ON"]);
    } catch { /* Not every model lets an app decide. */ }
  };
  for (const type of ["playing", "pause", "ended", "emptied"]) document.addEventListener(type, keepAwake, true);
  // Both stores require playback to stop when the viewer switches to another app or input.
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) return;
    document.querySelectorAll<HTMLMediaElement>("video,audio").forEach(media => media.pause());
  });
}

/**
 * Goes back to the launcher, which is always the first page this window opened.
 * Pages may not link to an app's own files, but they may go back to them.
 */
export function chooseAnotherServer(onFailure: () => void) {
  let steps = history.length - 1;
  let timer = 0;
  const stop = () => { clearInterval(timer); window.removeEventListener("pagehide", stop); };
  const attempt = () => {
    // Going back further than the first page does nothing at all, so start there and shorten.
    if (steps > 0) history.go(-steps--);
    else { stop(); onFailure(); }
  };
  window.addEventListener("pagehide", stop);
  timer = window.setInterval(attempt, 60);
  attempt();
}

function exitApp(app: TelevisionApp) {
  const { tizen } = window as TizenWindow;
  if (tizen?.application) tizen.application.getCurrentApplication().exit();
  // Samsung may keep its own calls to the launcher, which can then exit instead.
  else if (app === "tizen") chooseAnotherServer(() => window.close());
  else window.close();
}

/** Asks before leaving when Back has nowhere left to go, as Samsung and LG require. */
export function TelevisionAppSupport() {
  const app = televisionApp();
  const [asking, setAsking] = useState(false);
  useEffect(() => {
    if (!app) return;
    const back = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.repeat || !isTelevisionBackKey(event)) return;
      event.preventDefault();
      setAsking(true);
    };
    // On window, so that every page and dialog has had its turn first.
    window.addEventListener("keydown", back);
    return () => window.removeEventListener("keydown", back);
  }, [app]);
  if (!app || !asking) return null;
  return <SavedDialog label={t("Exit VOLT")} onClose={() => setAsking(false)}>
    <h2 className="exit-question">{t("Exit VOLT?")}</h2>
    <div className="saved-dialog-actions exit-app-actions">
      <button type="button" className="primary-button" data-autofocus onClick={() => exitApp(app)}>{t("Exit")}</button>
      <button type="button" className="secondary-button" onClick={() => setAsking(false)}>{t("Stay")}</button>
    </div>
  </SavedDialog>;
}

export function ChangeServerButton() {
  const [failed, setFailed] = useState(false);
  if (!televisionApp()) return null;
  return <>
    <button type="button" className="secondary-button change-server" onClick={() => { setFailed(false); chooseAnotherServer(() => setFailed(true)); }}>{t("Use a different server")}</button>
    {failed ? <p className="change-server-problem" role="alert">{t("Close VOLT and open it again. Press Back while it connects to see your servers.")}</p> : null}
  </>;
}
