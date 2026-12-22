import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useNavigate } from "react-router-dom";
import type { VoltRuntimeLike } from "../runtime/module";
import { loadInbox, type Inbox } from "./api";
import { renewDeviceAlerts } from "./device-alerts";

const POLL_MS = 60_000;

type InboxState = {
  inbox: Inbox | null;
  unread: number;
  /** The last check failed. An earlier answer stays on screen. */
  failed: boolean;
  /** The current access token. It is renewed while the player is open. */
  token: () => string;
  refresh: () => Promise<void>;
  /** Shows a change at once; the next check brings the server's own answer. */
  change: (update: (inbox: Inbox) => Inbox) => void;
};

const Context = createContext<InboxState | null>(null);

/** Null outside the browse pages, where there is no inbox. */
export const useInbox = () => useContext(Context);

/** Checks for notifications while the page is visible. */
export function InboxProvider({ runtime, children }: { runtime: VoltRuntimeLike; children: ReactNode }) {
  const navigate = useNavigate();
  const [inbox, setInbox] = useState<Inbox | null>(null);
  const [failed, setFailed] = useState(false);
  const latest = useRef(0);
  const token = useCallback(() => runtime.authSnapshot?.()?.access_token ?? "", [runtime]);

  const refresh = useCallback(async () => {
    const turn = ++latest.current;
    try {
      const next = await loadInbox(token());
      if (turn !== latest.current) return;
      setInbox(next); setFailed(false);
    } catch { if (turn === latest.current) setFailed(true); }
  }, [token]);
  // An answer that is on its way was made before this change.
  const change = useCallback((update: (inbox: Inbox) => Inbox) => {
    latest.current += 1;
    setInbox(current => current && update(current));
  }, []);

  useEffect(() => {
    const check = () => { if (document.visibilityState !== "hidden") void refresh(); };
    check();
    const timer = window.setInterval(check, POLL_MS);
    document.addEventListener("visibilitychange", check);
    return () => {
      latest.current += 1;
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", check);
    };
  }, [refresh]);

  const renewed = useRef(false);
  useEffect(() => {
    if (!inbox || renewed.current) return;
    renewed.current = true;
    // Settings shows whether alerts are on, and offers to turn them on again.
    renewDeviceAlerts(token(), inbox).catch(() => undefined);
  }, [inbox, token]);

  // An alert that was pressed while this page was open, in the browser or in the app.
  useEffect(() => {
    const open = (path: string) => { if (path.startsWith("/player/")) navigate(path); else window.location.assign(path); };
    const receive = (event: MessageEvent) => {
      const message = event.data as { type?: string; path?: string } | null;
      if (message?.type === "volt-open" && message.path?.startsWith("/player/")) open(message.path);
    };
    const worker = navigator.serviceWorker as ServiceWorkerContainer | undefined;
    worker?.addEventListener?.("message", receive);
    window.__voltOpenAlert = open;
    return () => { worker?.removeEventListener?.("message", receive); delete window.__voltOpenAlert; };
  }, [navigate]);

  const unread = inbox?.notifications.filter(notification => !notification.read).length ?? 0;
  const value = useMemo(() => ({ inbox, unread, failed, token, refresh, change }), [inbox, unread, failed, token, refresh, change]);
  return <Context.Provider value={value}>{children}</Context.Provider>;
}
