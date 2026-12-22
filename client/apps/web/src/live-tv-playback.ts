import { t } from "@volt/web-foundation";
/** Live sessions report permanent tuner failures separately from an encoder
 * that is still starting. Never turn a known 404/502 into a minute of retries. */
/** Longest wait for a second segment before playing with just one. */
const HEADROOM_MS = 3_000;

/** A live channel arrives no faster than it plays, so starting on its only
 * segment freezes the picture as soon as that segment ends. */
function needsHeadroom(playlist: string): boolean {
  return !playlist.includes("#EXT-X-ENDLIST") && playlist.split("#EXTINF:").length === 2;
}

export async function waitForLivePlaylist(
  url: string,
  signal: AbortSignal,
  startupMs = 45_000,
): Promise<void> {
  const deadline = Date.now() + startupMs;
  let headroomUntil: number | undefined;
  while (!signal.aborted) {
    const request = new AbortController();
    const abort = () => request.abort();
    signal.addEventListener("abort", abort, { once: true });
    const timeout = window.setTimeout(abort, Math.max(1, Math.min(6_000, deadline - Date.now())));
    let failure: string | undefined;
    try {
      const response = await fetch(url, {
        cache: "no-store",
        credentials: "same-origin",
        signal: request.signal,
      });
      if (response.ok && !signal.aborted) {
        if (!needsHeadroom(await response.text())) return;
        headroomUntil ??= Date.now() + HEADROOM_MS;
        if (Date.now() >= headroomUntil) return;
      } else if (response.status === 502) {
        const data = await response.json().catch(() => null);
        failure =
          typeof data?.error === "string"
            ? data.error.slice(0, 500)
            : t("The tuner could not open this channel. Try another channel.");
      } else if ([401, 403].includes(response.status)) {
        failure = t("Your Live TV access has expired. Sign in again.");
      } else if ([404, 410].includes(response.status)) {
        failure =
          t("This live session has ended. Retry the channel or refresh the guide.");
      } else if (![408, 429, 503, 504].includes(response.status)) {
        failure = t("This channel could not start (HTTP {status}).", { status: response.status });
      }
    } catch {
      /* Retry a transient connection or per-request timeout. */
    } finally {
      window.clearTimeout(timeout);
      signal.removeEventListener("abort", abort);
    }
    if (signal.aborted) break;
    if (failure) throw new Error(failure);
    if (Date.now() >= deadline)
      throw new Error(
        t("The tuner is taking too long to respond. Retry or choose another channel."),
      );
    await new Promise<void>((resolve) => {
      const done = () => {
        window.clearTimeout(timer);
        signal.removeEventListener("abort", done);
        resolve();
      };
      const timer = window.setTimeout(done, 500);
      signal.addEventListener("abort", done, { once: true });
    });
  }
  throw new DOMException("Channel preparation cancelled", "AbortError");
}
