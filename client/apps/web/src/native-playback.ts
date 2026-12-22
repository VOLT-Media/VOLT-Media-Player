import { t } from "@volt/web-foundation";
/** Native Safari HLS does not expose hls.js's manifest retry hooks. Wait for
 * Volt's first playable playlist before handing it to the media element. */
export async function waitForNativePlaylist(url: string, signal: AbortSignal): Promise<void> {
  const deadline = Date.now() + 60_000;
  while (!signal.aborted) {
    const request = new AbortController();
    const abort = () => request.abort();
    signal.addEventListener("abort", abort, { once: true });
    const timeout = window.setTimeout(abort, 5_000);
    let status = 0;
    try {
      const response = await fetch(url, {
        method: "HEAD", cache: "no-store", credentials: "same-origin", signal: request.signal,
      });
      status = response.status;
      if (response.ok && !signal.aborted) return;
    } catch {
      // A transient connection failure or per-request timeout can recover.
    } finally {
      window.clearTimeout(timeout);
      signal.removeEventListener("abort", abort);
    }
    if (signal.aborted) break;
    if (status && ![404, 408, 429, 502, 503, 504].includes(status)) {
      throw new Error(`Volt could not prepare this stream (HTTP ${status}). Please reopen the title.`);
    }
    if (Date.now() >= deadline) {
      throw new Error("The stream took too long to start. Please try again or choose a lower quality.");
    }
    await new Promise<void>(resolve => {
      const done = () => { window.clearTimeout(timer); signal.removeEventListener("abort", done); resolve(); };
      const timer = window.setTimeout(done, 500);
      signal.addEventListener("abort", done, { once: true });
    });
  }
  throw new DOMException("Stream preparation cancelled", "AbortError");
}

export type WebkitVideo = HTMLVideoElement & {
  webkitEnterFullscreen?: () => void;
  webkitExitFullscreen?: () => void;
  webkitDisplayingFullscreen?: boolean;
};

/** Invoke from the click itself so iOS retains its user-activation permission. */
export async function toggleVideoFullscreen(stage: HTMLElement | null, video: WebkitVideo | null): Promise<void> {
  if (document.fullscreenElement && document.exitFullscreen) {
    await document.exitFullscreen();
  } else if (video?.webkitDisplayingFullscreen && video.webkitExitFullscreen) {
    video.webkitExitFullscreen();
  } else if (stage?.requestFullscreen && document.fullscreenEnabled) {
    await stage.requestFullscreen();
  } else if (video?.webkitEnterFullscreen) {
    video.webkitEnterFullscreen();
  } else {
    throw new Error(t("Fullscreen isn't available in this browser window."));
  }
}
