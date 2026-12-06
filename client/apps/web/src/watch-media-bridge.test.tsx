import { act, cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useWatchMediaBridge } from "./watch-media-bridge";
import { withStartupPlaylistRetries } from "./hls-startup";
import type { LoadPolicy } from "hls.js";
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

  it("seeks a native VOD timeline without reloading the source or adding a lease offset", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(null, { status: 200 }));
    const runtime = mockRuntime();
    const state = controller({ desiredMediaTimeMs: 1_200_000, pendingClientOffsetMs: 1_200_000 });
    state.playback!.delivery.variantManifestUrl = "/media/leases/example/native-vod.m3u8";
    const { container, rerender } = render(<Surface state={state} runtime={runtime} />);
    await waitFor(() => expect(runtime.bridgeManifestParsed).toHaveBeenCalledOnce());
    const video = container.querySelector("video")!;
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
    expect(globalThis.fetch).toHaveBeenCalledOnce();
  });
});
