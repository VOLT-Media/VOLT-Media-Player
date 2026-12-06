import { afterEach, describe, expect, it, vi } from "vitest";
import { toggleVideoFullscreen, waitForNativePlaylist, type WebkitVideo } from "./native-playback";

afterEach(() => { vi.restoreAllMocks(); vi.useRealTimers(); });

describe("native HLS readiness", () => {
  it("waits through worker startup and transient connection errors", async () => {
    vi.useFakeTimers();
    const fetcher = vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(new Response(null, { status: 503 }))
      .mockRejectedValueOnce(new TypeError("Network unavailable"))
      .mockResolvedValueOnce(new Response(null, { status: 200 }));
    const controller = new AbortController();
    const ready = vi.fn();
    const pending = waitForNativePlaylist("/media/variant.m3u8", controller.signal).then(ready);
    await vi.advanceTimersByTimeAsync(999);
    expect(ready).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    await pending;
    expect(ready).toHaveBeenCalledOnce();
    expect(fetcher).toHaveBeenLastCalledWith("/media/variant.m3u8", expect.objectContaining({ method: "HEAD", cache: "no-store" }));
  });

  it("stops immediately for an expired lease", async () => {
    const fetcher = vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(null, { status: 410 }));
    await expect(waitForNativePlaylist("/expired", new AbortController().signal)).rejects.toThrow("HTTP 410");
    expect(fetcher).toHaveBeenCalledOnce();
  });

  it("cancels a pending retry when a seek replaces the lease", async () => {
    vi.useFakeTimers();
    const fetcher = vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(null, { status: 503 }));
    const abort = new AbortController();
    const pending = waitForNativePlaylist("/old", abort.signal);
    const rejected = expect(pending).rejects.toMatchObject({ name: "AbortError" });
    await vi.advanceTimersByTimeAsync(1);
    abort.abort();
    await rejected;
    await vi.advanceTimersByTimeAsync(1000);
    expect(fetcher).toHaveBeenCalledOnce();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("bounds startup retries rather than leaving a permanent loading screen", async () => {
    vi.useFakeTimers();
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(null, { status: 503 }));
    const pending = waitForNativePlaylist("/starting", new AbortController().signal);
    const rejected = expect(pending).rejects.toThrow("too long to start");
    await vi.advanceTimersByTimeAsync(60_000);
    await rejected;
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe("iPhone fullscreen", () => {
  it("uses native video fullscreen synchronously when container fullscreen is unavailable", async () => {
    const video = document.createElement("video") as WebkitVideo;
    video.webkitEnterFullscreen = vi.fn();
    const pending = toggleVideoFullscreen(document.createElement("div"), video);
    expect(video.webkitEnterFullscreen).toHaveBeenCalledOnce();
    await pending;
    video.webkitDisplayingFullscreen = true;
    video.webkitExitFullscreen = vi.fn();
    await toggleVideoFullscreen(null, video);
    expect(video.webkitExitFullscreen).toHaveBeenCalledOnce();
  });

  it("reports unsupported fullscreen through a rejected promise, not an uncaught click error", async () => {
    await expect(toggleVideoFullscreen(null, null)).rejects.toThrow("Fullscreen isn't available");
    const video = document.createElement("video") as WebkitVideo;
    video.webkitEnterFullscreen = () => { throw new DOMException("The operation is not supported", "NotSupportedError"); };
    await expect(toggleVideoFullscreen(null, video)).rejects.toMatchObject({ name: "NotSupportedError" });
  });
});
