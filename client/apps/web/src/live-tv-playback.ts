/** Live sessions report permanent tuner failures separately from an encoder
 * that is still starting. Never turn a known 404/502 into a minute of retries. */
export async function waitForLivePlaylist(
  url: string,
  signal: AbortSignal,
  startupMs = 45_000,
): Promise<void> {
  const deadline = Date.now() + startupMs;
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
      if (response.ok && !signal.aborted) return;
      if (response.status === 502) {
        const data = await response.json().catch(() => null);
        failure =
          typeof data?.error === "string"
            ? data.error.slice(0, 500)
            : "The tuner could not open this channel. Try another channel.";
      } else if ([401, 403].includes(response.status)) {
        failure = "Your Live TV access has expired. Sign in again.";
      } else if ([404, 410].includes(response.status)) {
        failure =
          "This live session has ended. Retry the channel or refresh the guide.";
      } else if (![408, 429, 503, 504].includes(response.status)) {
        failure = `This channel could not start (HTTP ${response.status}).`;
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
        "The tuner is taking too long to respond. Retry or choose another channel.",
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
