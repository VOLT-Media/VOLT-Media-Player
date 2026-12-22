import { renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { PlaybackControllerSnapshot } from "@volt/web-foundation";

import { JUMP_SAVE_DELAY_MS, PROGRESS_SAVE_INTERVAL_MS, usePlaybackProgressSaver } from "./playback-progress";
import type { VoltRuntimeLike } from "./runtime/module";

const controller = (overrides: Partial<PlaybackControllerSnapshot>) => ({
  phase: "playing",
  paused: false,
  logicalPositionMs: 0,
  scrubPreviewPositionMs: null,
  playback: { session: { id: "session-1" } },
  ...overrides,
}) as unknown as PlaybackControllerSnapshot;

describe("playback progress saver", () => {
  afterEach(() => { vi.useRealTimers(); });

  it("saves the position while playing, on pause and when the page is hidden", () => {
    vi.useFakeTimers();
    const report = vi.fn().mockResolvedValue({});
    const runtime = { reportPlaybackProgress: report } as unknown as VoltRuntimeLike;
    const { rerender } = renderHook(({ snapshot }) => usePlaybackProgressSaver(runtime, snapshot), {
      initialProps: { snapshot: controller({ logicalPositionMs: 5_000 }) },
    });
    expect(report).not.toHaveBeenCalled();
    rerender({ snapshot: controller({ logicalPositionMs: 20_000 }) });
    vi.advanceTimersByTime(PROGRESS_SAVE_INTERVAL_MS);
    expect(report).toHaveBeenLastCalledWith({ playbackSessionId: "session-1", positionMs: 20_000, isPaused: false });
    // Nothing moved, so the next tick does not resend.
    vi.advanceTimersByTime(PROGRESS_SAVE_INTERVAL_MS);
    expect(report).toHaveBeenCalledTimes(1);
    rerender({ snapshot: controller({ logicalPositionMs: 21_000, paused: true, phase: "paused" }) });
    expect(report).toHaveBeenLastCalledWith({ playbackSessionId: "session-1", positionMs: 21_000, isPaused: true });
    rerender({ snapshot: controller({ logicalPositionMs: 40_000, paused: true, phase: "paused" }) });
    window.dispatchEvent(new Event("pagehide"));
    expect(report).toHaveBeenLastCalledWith({ playbackSessionId: "session-1", positionMs: 40_000, isPaused: true });
  });

  it("saves soon after a jump, without waiting for the timer", () => {
    vi.useFakeTimers();
    const report = vi.fn().mockResolvedValue({});
    const runtime = { reportPlaybackProgress: report } as unknown as VoltRuntimeLike;
    const { rerender } = renderHook(({ snapshot }) => usePlaybackProgressSaver(runtime, snapshot), {
      initialProps: { snapshot: controller({ logicalPositionMs: 368_000 }) },
    });
    rerender({ snapshot: controller({ logicalPositionMs: 180_000, phase: "seeking" }) });
    vi.advanceTimersByTime(JUMP_SAVE_DELAY_MS - 1);
    expect(report).not.toHaveBeenCalled();
    rerender({ snapshot: controller({ logicalPositionMs: 182_000 }) });
    vi.advanceTimersByTime(1);
    expect(report).toHaveBeenCalledExactlyOnceWith({ playbackSessionId: "session-1", positionMs: 182_000, isPaused: false });
  });

  it("does not save while scrubbing or before a session starts", () => {
    vi.useFakeTimers();
    const report = vi.fn().mockResolvedValue({});
    const runtime = { reportPlaybackProgress: report } as unknown as VoltRuntimeLike;
    const { rerender } = renderHook(({ snapshot }) => usePlaybackProgressSaver(runtime, snapshot), {
      initialProps: { snapshot: controller({ playback: null, logicalPositionMs: 9_000 }) },
    });
    vi.advanceTimersByTime(PROGRESS_SAVE_INTERVAL_MS);
    rerender({ snapshot: controller({ logicalPositionMs: 9_000, scrubPreviewPositionMs: 50_000 }) });
    vi.advanceTimersByTime(PROGRESS_SAVE_INTERVAL_MS);
    expect(report).not.toHaveBeenCalled();
  });
});
