/**
 * Long-lived players (the Android TV app keeps its page open for days) reload
 * when the server has a newer web client, but never in the middle of a video.
 */
const CHECK_INTERVAL_MS = 10 * 60_000;

/** The main script the given HTML page loads, such as /player/assets/index-abc.js. */
export function entryScript(html: string, current?: string | null): string | null {
  // The page for TVs lists two builds, and an up-to-date TV is running one of them.
  if (html.includes('id="volt-builds"') && current) {
    const path = new URL(current, location.href).pathname;
    return html.includes(`"${path}"`) ? path : html.match(/"entry":"([^"]+)"/)?.[1] ?? null;
  }
  return html.match(/<script[^>]+type="module"[^>]+src="([^"]+)"/)?.[1]
    ?? html.match(/<script[^>]+src="([^"]+\/assets\/index-[^"]+\.js)"/)?.[1]
    ?? null;
}

export function shouldReload(current: string | null, served: string | null, pathname: string): boolean {
  if (!current || !served) return false;
  if (pathname.startsWith("/player/watch/")) return false;
  return new URL(served, location.href).pathname !== new URL(current, location.href).pathname;
}

function currentEntry(): string | null {
  const script = document.querySelector<HTMLScriptElement>('script[type="module"][src]');
  return script?.getAttribute("src") ?? null;
}

export function watchForClientUpdates(): void {
  if (typeof window === "undefined" || import.meta.env.DEV) return;
  const current = currentEntry();
  if (!current) return;
  let checking = false;
  let pending = false;
  const check = async () => {
    if (checking) return;
    if (pending) { if (!location.pathname.startsWith("/player/watch/")) location.reload(); return; }
    checking = true;
    try {
      const response = await fetch(new URL("./", new URL(current, location.href)).pathname.replace(/(?:tv-)?assets\/$/, ""), { cache: "no-store" });
      if (!response.ok) return;
      const served = entryScript(await response.text(), current);
      if (served && new URL(served, location.href).pathname !== new URL(current, location.href).pathname) {
        pending = true;
        if (shouldReload(current, served, location.pathname)) location.reload();
      }
    } catch {
      // Offline or the server is restarting: try again later.
    } finally {
      checking = false;
    }
  };
  window.setInterval(() => void check(), CHECK_INTERVAL_MS);
  document.addEventListener("visibilitychange", () => { if (document.visibilityState === "visible") void check(); });
  window.addEventListener("focus", () => void check());
  window.addEventListener("popstate", () => { if (pending) void check(); });
  // Leaving a video is the first safe moment once an update is waiting.
  const { pushState } = history;
  history.pushState = function (...args: Parameters<History["pushState"]>) {
    pushState.apply(this, args);
    if (pending) void check();
  };
}
