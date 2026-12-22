import { act, cleanup, fireEvent, render } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { PlaybackControllerSnapshot, VoltRuntimeLike } from "./runtime/module";
import { useWatchMediaBridge } from "./watch-media-bridge";

const RESUME_MS = 24 * 60_000;

function resumeSnapshot(overrides: Partial<PlaybackControllerSnapshot> = {}): PlaybackControllerSnapshot {
  return {
    playbackGeneration: 1, mediaMountVersion: 1, paused: false, playbackRate: 1,
    attachStrategy: "direct_file", desiredMediaTimeMs: RESUME_MS, pendingClientOffsetMs: null,
    pendingDirectSeekPositionMs: null, logicalPositionMs: RESUME_MS,
    playback: {
      lease: { id: "lease-one" }, session: { id: "session-one", selectedMethod: "DIRECT_FILE" },
      delivery: { fileUrl: "/media/leases/lease-one/file" },
    }, ...overrides,
  } as PlaybackControllerSnapshot;
}

/** Drives the bridge with a controller that behaves like the shared runtime: starting
 * playback or a time update forgets the position the title was meant to start at. */
function Player({ initial, log }: { initial: PlaybackControllerSnapshot; log: { updates: number[] } }) {
  const [state, setState] = useState(initial);
  const [runtime] = useState(() => new Proxy({
    bridgePlaybackStarted: () => setState(value => ({ ...value, desiredMediaTimeMs: null, phase: "playing" })),
    bridgeTimeUpdate: (positionMs: number) => {
      log.updates.push(positionMs);
      setState(value => ({ ...value, desiredMediaTimeMs: null, logicalPositionMs: positionMs }));
    },
    reportPlaybackProgress: () => Promise.resolve({}),
  } as Record<string, unknown>, { get: (target, name: string) => target[name] ?? (() => undefined) }) as unknown as VoltRuntimeLike);
  const { videoRef, videoBindings } = useWatchMediaBridge({ controller: state, runtime, onPlaybackActivity: () => undefined });
  return <video ref={videoRef} {...videoBindings} data-position={state.logicalPositionMs} />;
}

describe("resuming a direct-play title", () => {

  afterEach(() => { cleanup(); delete window.VoltNativeVideo; vi.restoreAllMocks(); });

  it("starts the TV's native player at the saved place", () => {
    const bridge = { profile: () => "{}", load: vi.fn(), play: vi.fn(), pause: vi.fn(), seek: vi.fn(), setRate: vi.fn(), stop: vi.fn() };
    window.VoltNativeVideo = bridge;
    const log = { updates: [] as number[] };
    const { container } = render(<Player initial={resumeSnapshot()} log={log} />);

    const startedAt = bridge.load.mock.calls.at(-1)?.[1] ?? 0;
    const send = (state: Record<string, unknown>) => act(() => { window.__voltNativeVideo?.(state as never); });
    send({ type: "loadedmetadata", positionMs: startedAt, durationMs: 7_200_000 });
    send({ type: "timeupdate", positionMs: bridge.seek.mock.calls.at(-1)?.[0] ?? startedAt });

    expect(container.querySelector("video")!.currentTime * 1000).toBe(RESUME_MS);
    expect(log.updates.every(position => position >= RESUME_MS)).toBe(true);
  });

  it("opens the file at the saved place in a browser, and never saves an earlier one", () => {
    vi.spyOn(HTMLMediaElement.prototype, "load").mockImplementation(() => {});
    vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
    vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
    const log = { updates: [] as number[] };
    const { container } = render(<Player initial={resumeSnapshot()} log={log} />);
    const video = container.querySelector("video")!;
    expect(video.currentTime * 1000).toBe(RESUME_MS);

    // A browser that ignores the early start still reports 0 until the seek lands.
    video.currentTime = 0;
    fireEvent.play(video);
    fireEvent.progress(video);
    expect(log.updates).toEqual([]);
    fireEvent.loadedMetadata(video);
    expect(video.currentTime * 1000).toBe(RESUME_MS);
    fireEvent.timeUpdate(video);
    expect(log.updates).toEqual([RESUME_MS]);
  });

  it("seeks once more, then follows a source that cannot seek", () => {
    vi.spyOn(HTMLMediaElement.prototype, "load").mockImplementation(() => {});
    vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
    vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue();
    const log = { updates: [] as number[] };
    const { container } = render(<Player initial={resumeSnapshot()} log={log} />);
    const video = container.querySelector("video")!;
    video.currentTime = 0;
    fireEvent.playing(video);
    expect(video.currentTime * 1000).toBe(RESUME_MS);
    video.currentTime = 3;
    fireEvent.playing(video);
    fireEvent.timeUpdate(video);
    expect(log.updates).toEqual([3000]);
  });
});
