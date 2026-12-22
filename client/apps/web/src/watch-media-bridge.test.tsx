import { act, cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useWatchMediaBridge } from "./watch-media-bridge";
import { withStartupPlaylistRetries } from "./hls-startup";
import { syncPlay } from "./sync-play";
import Hls, { type LoadPolicy } from "hls.js";
import type { PlaybackControllerSnapshot, VoltRuntimeLike } from "./runtime/module";

it("retries a starting 503 playlist quickly while keeping normal error and timeout behavior", () => {
  let starting = true;
  const base: LoadPolicy = { default: {
    maxTimeToFirstByteMs: 10_000,
    maxLoadTimeMs: 20_000,
    timeoutRetry: { maxNumRetry: 2, retryDelayMs: 0, maxRetryDelayMs: 0 },
    errorRetry: { maxNumRetry: 1, retryDelayMs: 1000, maxRetryDelayMs: 8000 },
  } };
  const { default: policy } = withStartupPlaylistRetries(base, () => starting);
  const retry = policy.errorRetry!;
  expect(retry.shouldRetry!(retry, 5, false, { url: "/master.m3u8", code: 503 }, false)).toBe(true);
  expect(retry.retryDelayMs).toBe(250);
  expect(retry.maxRetryDelayMs).toBe(250);
  expect(retry.shouldRetry!(retry, 20, false, { url: "/master.m3u8", code: 503 }, false)).toBe(false);
  expect(retry.shouldRetry!(retry, 0, false, { url: "/master.m3u8", code: 403 }, false)).toBe(false);
  expect(retry.retryDelayMs).toBe(1000);
  starting = false;
  expect(retry.shouldRetry!(retry, 1, false, { url: "/master.m3u8", code: 503 }, false)).toBe(false);
  expect(retry.maxRetryDelayMs).toBe(8000);
  expect(policy.timeoutRetry).toBe(base.default.timeoutRetry);
  expect(base.default.errorRetry?.retryDelayMs).toBe(1000);
});

function controller(overrides: Partial<PlaybackControllerSnapshot> = {}): PlaybackControllerSnapshot {
  return {
    playbackGeneration: 1, mediaMountVersion: 1, paused: false, playbackRate: 1,
    attachStrategy: "native_hls", pendingClientOffsetMs: 0, desiredMediaTimeMs: 0,
    pendingDirectSeekPositionMs: null,
    logicalPositionMs: 0,
    playback: {
      lease: { id: "lease-one" }, session: { selectedMethod: "HLS_TRANSCODE" },
      delivery: { masterManifestUrl: "/media/master.m3u8", variantManifestUrl: "/media/variant.m3u8" },
    }, ...overrides,
  } as PlaybackControllerSnapshot;
}

function mockRuntime() {
  return Object.fromEntries([
    "bridgePlaybackActionRequired", "bridgePlaybackFatalError", "bridgePlaybackRecovering",
    "bridgePlaybackRecovered", "bridgeManifestParsed", "bridgePlaybackStarted", "bridgePlaybackPaused",
    "bridgeMediaMounted", "bridgeHlsRecovered", "bridgeTimeUpdate", "bridgeDirectSeekApplied",
    "togglePause", "reportPlaybackProgress", "recoverPlaybackLease", "bridgeHlsFatalError",
  ].map(name => [name, vi.fn()])) as unknown as VoltRuntimeLike;
}

function Surface({ state, runtime }: { state: PlaybackControllerSnapshot; runtime: VoltRuntimeLike }) {
  const { videoRef, videoBindings, requestPlaybackStart } = useWatchMediaBridge({
    controller: state, runtime, onPlaybackActivity: vi.fn(),
  });
  return <><video playsInline ref={videoRef} {...videoBindings} /><button onClick={() => void requestPlaybackStart()}>Play</button></>;
}

describe("native media bridge", () => {
  beforeEach(() => {
    vi.spyOn(HTMLMediaElement.prototype, "load").mockImplementation(() => {});
    vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
    vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("never plays an empty source and waits for the playlist before attaching native HLS", async () => {
    let ready!: (response: Response) => void;
    vi.spyOn(globalThis, "fetch").mockImplementation(() => new Promise(resolve => { ready = resolve; }));
    const runtime = mockRuntime();
    const { container } = render(<Surface state={controller()} runtime={runtime} />);
    const video = container.querySelector("video")!;
    expect(video.getAttribute("src")).toBeNull();
    expect(video.play).not.toHaveBeenCalled();
    await act(async () => ready(new Response(null, { status: 200 })));
    expect(video.src).toContain("/media/master.m3u8");
    expect(video.play).toHaveBeenCalledOnce();
    expect(runtime.bridgeManifestParsed).toHaveBeenCalledOnce();
  });

  it("allows a blocked autoplay to be started synchronously by a user tap", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(null, { status: 200 }));
    const play = vi.mocked(HTMLMediaElement.prototype.play)
      .mockRejectedValueOnce(new DOMException("Not allowed", "NotAllowedError"));
    const runtime = mockRuntime();
    const { getByRole, rerender } = render(<Surface state={controller()} runtime={runtime} />);
    await waitFor(() => expect(runtime.bridgePlaybackActionRequired).toHaveBeenCalledOnce());
    rerender(<Surface state={controller({ paused: true, playbackActionRequired: true })} runtime={runtime} />);
    play.mockClear();
    fireEvent.click(getByRole("button", { name: "Play" }));
    expect(play).toHaveBeenCalledOnce();
    expect(runtime.bridgePlaybackFatalError).not.toHaveBeenCalled();
  });

  it("records a resume request while the source is still preparing", async () => {
    let ready!: (response: Response) => void;
    vi.spyOn(globalThis, "fetch").mockImplementation(() => new Promise(resolve => { ready = resolve; }));
    const runtime = mockRuntime();
    const { getByRole, rerender } = render(<Surface state={controller({ paused: true })} runtime={runtime} />);
    fireEvent.click(getByRole("button", { name: "Play" }));
    expect(runtime.togglePause).toHaveBeenCalledOnce();
    expect(HTMLMediaElement.prototype.play).not.toHaveBeenCalled();
    rerender(<Surface state={controller()} runtime={runtime} />);
    await act(async () => ready(new Response(null, { status: 200 })));
    expect(HTMLMediaElement.prototype.play).toHaveBeenCalledOnce();
  });

  it("reports pause and resumes a revoked playback lease from the logical position", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(null, { status: 200 }));
    const runtime = mockRuntime();
    vi.mocked(runtime.reportPlaybackProgress).mockResolvedValue({
      reportPlaybackProgress: { activeLeaseId: null },
    });
    vi.mocked(runtime.recoverPlaybackLease).mockResolvedValue(undefined);
    const paused = controller({ paused: true, logicalPositionMs: 52_000 });
    paused.playback!.session.id = "session-one";
    const { rerender } = render(<Surface state={paused} runtime={runtime} />);
    await waitFor(() => expect(runtime.bridgeManifestParsed).toHaveBeenCalledOnce());
    expect(runtime.reportPlaybackProgress).toHaveBeenCalledWith({
      playbackSessionId: "session-one", positionMs: 52_000, isPaused: true,
    });
    expect(runtime.recoverPlaybackLease).not.toHaveBeenCalled();
    rerender(<Surface state={{ ...paused, paused: false }} runtime={runtime} />);
    await waitFor(() => expect(runtime.recoverPlaybackLease).toHaveBeenCalledWith("lease-one", 52_000));
  });

  it.each([
    ["playback session has already ended", true],
    ["playback session not found", true],
    ["authentication is required", false],
  ] as const)("validates the session on explicit resume after %s", async (message, shouldRecover) => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(null, { status: 200 }));
    const runtime = mockRuntime();
    vi.mocked(runtime.reportPlaybackProgress).mockRejectedValue(message);
    vi.mocked(runtime.recoverPlaybackLease).mockResolvedValue(undefined);
    const paused = controller({ paused: true, logicalPositionMs: 52_000 });
    paused.playback!.session.id = "session-one";
    const { getByRole } = render(<Surface state={paused} runtime={runtime} />);
    await waitFor(() => expect(runtime.bridgeManifestParsed).toHaveBeenCalledOnce());
    await act(async () => fireEvent.click(getByRole("button", { name: "Play" })));
    expect(runtime.reportPlaybackProgress).toHaveBeenLastCalledWith({
      playbackSessionId: "session-one", positionMs: 52_000, isPaused: false,
    });
    if (shouldRecover) {
      expect(runtime.recoverPlaybackLease).toHaveBeenCalledWith("lease-one", 52_000);
    } else {
      expect(runtime.recoverPlaybackLease).not.toHaveBeenCalled();
    }
  });

  describe("when an administrator stops the stream", () => {
    const reason = "Stopped by the server administrator: Bedtime";
    const playing = (attachStrategy: "direct_file" | "hls_js", overrides = {}) => {
      const state = controller({ attachStrategy, logicalPositionMs: 52_000, ...overrides });
      state.playback!.session.id = "session-one";
      state.playback!.delivery.fileUrl = "/media/film.mp4";
      return state;
    };
    const stopped = (state: PlaybackControllerSnapshot) =>
      ({ ...state, phase: "failed", error: { message: reason, recoverable: false, code: null } }) as PlaybackControllerSnapshot;
    let destroy: ReturnType<typeof vi.spyOn>;
    beforeEach(() => {
      vi.spyOn(Hls.prototype, "loadSource").mockImplementation(() => {});
      vi.spyOn(Hls.prototype, "attachMedia").mockImplementation(() => {});
      destroy = vi.spyOn(Hls.prototype, "destroy");
    });

    it.each(["direct_file", "hls_js"] as const)("ends %s and never reconnects by itself", async attachStrategy => {
      vi.useFakeTimers();
      try {
        const runtime = mockRuntime();
        vi.mocked(runtime.reportPlaybackProgress).mockResolvedValue({ reportPlaybackProgress: { activeLeaseId: "lease-one" } });
        const state = playing(attachStrategy);
        const { container, rerender } = render(<Surface state={state} runtime={runtime} />);
        await act(async () => {});
        vi.mocked(runtime.reportPlaybackProgress).mockRejectedValue(new Error(reason));
        await act(async () => { await vi.advanceTimersByTimeAsync(15_000); });
        expect(runtime.bridgePlaybackFatalError).toHaveBeenCalledWith(reason);
        destroy.mockClear();
        rerender(<Surface state={stopped(state)} runtime={runtime} />);
        expect(container.querySelector("video")!.getAttribute("src")).toBeNull();
        if (attachStrategy === "hls_js") expect(destroy).toHaveBeenCalled();
        vi.mocked(runtime.reportPlaybackProgress).mockClear();
        await act(async () => { await vi.advanceTimersByTimeAsync(120_000); });
        expect(runtime.reportPlaybackProgress).not.toHaveBeenCalled();
        expect(runtime.recoverPlaybackLease).not.toHaveBeenCalled();
      } finally { vi.useRealTimers(); }
    });

    it("acts on the server's message at once, for this stream only", () => {
      const listeners: Parameters<typeof syncPlay.onMessage>[0][] = [];
      vi.spyOn(syncPlay, "onMessage").mockImplementation(listener => { listeners.push(listener); return () => {}; });
      const runtime = mockRuntime();
      const { container } = render(<Surface state={playing("direct_file")} runtime={runtime} />);
      const video = container.querySelector("video")!;
      const stop = (PlaybackSessionId: string) => act(() =>
        listeners.forEach(listener => listener({ MessageType: "VoltStreamStopped", Data: { PlaybackSessionId, Reason: reason } })));
      stop("session-two");
      expect(runtime.bridgePlaybackFatalError).not.toHaveBeenCalled();
      stop("session-one");
      expect(runtime.bridgePlaybackFatalError).toHaveBeenCalledWith(reason);
      // Before any new render: a late update from the media would clear the message.
      expect(video.getAttribute("src")).toBeNull();
      fireEvent.timeUpdate(video);
      fireEvent.progress(video);
      fireEvent.playing(video);
      expect(runtime.bridgeTimeUpdate).not.toHaveBeenCalled();
      expect(runtime.bridgePlaybackRecovered).not.toHaveBeenCalled();
    });

    it("asks why a converted stream is gone before reconnecting", async () => {
      let hls!: Hls;
      vi.mocked(Hls.prototype.loadSource).mockImplementation(function (this: Hls) { hls = this; });
      const runtime = mockRuntime();
      vi.mocked(runtime.reportPlaybackProgress).mockResolvedValueOnce({ reportPlaybackProgress: { activeLeaseId: "lease-one" } });
      render(<Surface state={playing("hls_js")} runtime={runtime} />);
      await act(async () => {});
      vi.mocked(runtime.reportPlaybackProgress).mockRejectedValue(reason);
      await act(async () => hls.trigger(Hls.Events.ERROR, {
        type: Hls.ErrorTypes.NETWORK_ERROR, details: "fragLoadError", fatal: true, response: { code: 410 },
      } as never));
      expect(runtime.recoverPlaybackLease).not.toHaveBeenCalled();
      expect(runtime.bridgePlaybackFatalError).toHaveBeenCalledWith(reason);
    });
  });

  it("ignores a queued pause event after the element has resumed", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(null, { status: 200 }));
    const runtime = mockRuntime();
    const { container } = render(<Surface state={controller()} runtime={runtime} />);
    await waitFor(() => expect(runtime.bridgeManifestParsed).toHaveBeenCalledOnce());
    const video = container.querySelector("video")!;
    Object.defineProperty(video, "readyState", { value: 3 });
    Object.defineProperty(video, "paused", { value: false });
    fireEvent.pause(video);
    expect(runtime.bridgePlaybackPaused).not.toHaveBeenCalled();
  });

  it.each([0, 404, 503])("keeps a paused HLS mount and position when a manifest fails with %s", async (status) => {
    let hls!: Hls;
    vi.spyOn(Hls.prototype, "loadSource").mockImplementation(function (this: Hls) { hls = this; });
    vi.spyOn(Hls.prototype, "attachMedia").mockImplementation(() => {});
    const destroy = vi.spyOn(Hls.prototype, "destroy");
    const runtime = mockRuntime();
    vi.mocked(runtime.recoverPlaybackLease).mockResolvedValue(undefined);
    const paused = controller({ attachStrategy: "hls_js", paused: true, logicalPositionMs: 52_000 });
    const { container, getByRole, rerender } = render(<Surface state={paused} runtime={runtime} />);
    const video = container.querySelector("video")!;
    video.currentTime = 7;
    destroy.mockClear();
    act(() => {
      hls.trigger(Hls.Events.ERROR, {
        type: Hls.ErrorTypes.NETWORK_ERROR,
        details: Hls.ErrorDetails.MANIFEST_LOAD_ERROR,
        fatal: true,
        error: new Error("Manifest unavailable"),
        response: { code: status, url: "/media/master.m3u8" },
      });
    });
    expect(destroy).not.toHaveBeenCalled();
    expect(video.currentTime).toBe(7);
    expect(runtime.bridgeHlsFatalError).not.toHaveBeenCalled();
    expect(runtime.recoverPlaybackLease).not.toHaveBeenCalled();

    rerender(<Surface state={{ ...paused, logicalPositionMs: 0 }} runtime={runtime} />);
    fireEvent.click(getByRole("button", { name: "Play" }));
    expect(runtime.recoverPlaybackLease).toHaveBeenCalledWith("lease-one", 52_000);
    expect(HTMLMediaElement.prototype.play).not.toHaveBeenCalled();
  });

  it("does not let a rejected old play promise fail a replacement stream", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(null, { status: 200 }));
    let rejectOld!: (error: Error) => void;
    vi.mocked(HTMLMediaElement.prototype.play).mockImplementationOnce(() => new Promise((_, reject) => { rejectOld = reject; }));
    const runtime = mockRuntime();
    const { rerender } = render(<Surface state={controller()} runtime={runtime} />);
    await waitFor(() => expect(HTMLMediaElement.prototype.play).toHaveBeenCalledOnce());
    rerender(<Surface state={controller({ mediaMountVersion: 2 })} runtime={runtime} />);
    await act(async () => rejectOld(new DOMException("The operation is not supported", "NotSupportedError")));
    expect(runtime.bridgePlaybackFatalError).not.toHaveBeenCalled();
  });

  it("preserves the resume offset when native play fires before loadedmetadata", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(null, { status: 200 }));
    const runtime = mockRuntime();
    const { container } = render(<Surface state={controller({ desiredMediaTimeMs: null, pendingClientOffsetMs: 5000 })} runtime={runtime} />);
    await waitFor(() => expect(runtime.bridgeManifestParsed).toHaveBeenCalledOnce());
    const video = container.querySelector("video")!;
    fireEvent.loadedMetadata(video);
    expect(video.currentTime).toBe(5);
  });

  it("converts a file the device cannot play, once, before giving up", async () => {
    const runtime = mockRuntime();
    runtime.setPlaybackQuality = vi.fn().mockResolvedValue(undefined);
    const direct = controller({ attachStrategy: "direct_file", qualityPreference: "auto" });
    direct.playback!.delivery = { fileUrl: "/media/file.mp4", masterManifestUrl: null, variantManifestUrl: null };
    const { container, rerender } = render(<Surface state={direct} runtime={runtime} />);
    const video = container.querySelector("video")!;
    Object.defineProperty(video, "error", { value: { code: 4 }, configurable: true });
    fireEvent.error(video);
    expect(runtime.setPlaybackQuality).toHaveBeenCalledExactlyOnceWith("convert");
    expect(runtime.bridgePlaybackFatalError).not.toHaveBeenCalled();
    rerender(<Surface state={{ ...direct, qualityPreference: "convert" }} runtime={runtime} />);
    fireEvent.error(video);
    expect(runtime.setPlaybackQuality).toHaveBeenCalledOnce();
    expect(runtime.bridgePlaybackFatalError).toHaveBeenCalledOnce();
  });

  it("does not convert when the viewer insisted on the original file", () => {
    const runtime = mockRuntime();
    runtime.setPlaybackQuality = vi.fn();
    const direct = controller({ attachStrategy: "direct_file", qualityPreference: "direct" });
    direct.playback!.delivery = { fileUrl: "/media/file.mp4", masterManifestUrl: null, variantManifestUrl: null };
    const { container } = render(<Surface state={direct} runtime={runtime} />);
    const video = container.querySelector("video")!;
    Object.defineProperty(video, "error", { value: { code: 3 }, configurable: true });
    fireEvent.error(video);
    expect(runtime.setPlaybackQuality).not.toHaveBeenCalled();
    expect(runtime.bridgePlaybackFatalError).toHaveBeenCalledOnce();
  });

  it("surfaces native decoding failures and ignores reset-generated pause events", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(null, { status: 200 }));
    const runtime = mockRuntime();
    const { container } = render(<Surface state={controller()} runtime={runtime} />);
    await waitFor(() => expect(runtime.bridgeManifestParsed).toHaveBeenCalledOnce());
    const video = container.querySelector("video")!;
    fireEvent.pause(video);
    expect(runtime.bridgePlaybackPaused).not.toHaveBeenCalled();
    Object.defineProperty(video, "error", { value: { code: 3 } });
    fireEvent.error(video);
    expect(runtime.bridgePlaybackFatalError).toHaveBeenCalledWith(expect.stringContaining("decode"), "media:3");
  });

  it.each([undefined, null, NaN, Infinity])("ignores a missing or invalid native seek target (%s)", async target => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(null, { status: 200 }));
    const setter = vi.spyOn(HTMLMediaElement.prototype, "currentTime", "set");
    const runtime = mockRuntime();
    const state = controller({ pendingDirectSeekPositionMs: target });
    state.playback!.delivery.variantManifestUrl = "/media/leases/example/native-vod.m3u8";
    render(<Surface state={state} runtime={runtime} />);
    await waitFor(() => expect(runtime.bridgeManifestParsed).toHaveBeenCalledOnce());
    expect(setter).not.toHaveBeenCalled();
    expect(runtime.bridgePlaybackFatalError).not.toHaveBeenCalled();
  });

  it("starts native VOD without probing and seeks without reloading the source or adding a lease offset", () => {
    const fetch = vi.spyOn(globalThis, "fetch");
    const runtime = mockRuntime();
    const state = controller({ desiredMediaTimeMs: 1_200_000, pendingClientOffsetMs: 1_200_000 });
    state.playback!.delivery.variantManifestUrl = "/media/leases/example/native-vod.m3u8";
    const { container, rerender } = render(<Surface state={state} runtime={runtime} />);
    const video = container.querySelector("video")!;
    expect(video.src).toContain("/media/master.m3u8");
    expect(video.play).toHaveBeenCalledOnce();
    expect(runtime.bridgeManifestParsed).toHaveBeenCalledOnce();
    fireEvent.loadedMetadata(video);
    expect(video.currentTime).toBe(1200);
    vi.mocked(video.load).mockClear();
    for (const target of [2400000, 300000]) {
      rerender(<Surface state={{...state, pendingDirectSeekPositionMs: target}} runtime={runtime} />);
      expect(video.currentTime).toBe(target / 1000);
      fireEvent.seeked(video);
      expect(runtime.bridgeDirectSeekApplied).toHaveBeenLastCalledWith(target);
      fireEvent.timeUpdate(video);
      expect(runtime.bridgeTimeUpdate).toHaveBeenLastCalledWith(target, 0);
    }
    expect(video.load).not.toHaveBeenCalled();
    expect(fetch).not.toHaveBeenCalled();
  });
});
