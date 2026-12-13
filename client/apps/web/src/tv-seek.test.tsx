import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useTvSeek } from "./tv-seek";

describe("TV seek gestures", () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { vi.useRealTimers(); });

  it("accelerates held input, accumulates taps and commits a burst once on release", async () => {
    const seek = vi.fn(async () => {});
    const { result } = renderHook(() => useTvSeek("movie", seek, vi.fn()));
    act(() => {
      result.current.step(1, false, 0, 200_000);
      for (let i = 0; i < 5; i++) result.current.step(1, true, 0, 200_000);
      result.current.release();
      vi.advanceTimersByTime(200);
      result.current.step(-1, false, 0, 200_000);
      result.current.release();
    });
    expect(result.current.preview).toBe(90_000);
    expect(seek).not.toHaveBeenCalled();
    await act(async () => vi.advanceTimersByTime(251));
    expect(seek).toHaveBeenCalledExactlyOnceWith(90_000);
    expect(result.current.preview).toBeNull();
  });

  it("serializes confirmed intents and retains the latest target across stale media ticks", async () => {
    let resolve!: () => void;
    const seek = vi.fn<(_: number) => Promise<unknown>>().mockImplementationOnce(() => new Promise<void>(done => { resolve = done; }))
      .mockResolvedValue(undefined);
    const { result } = renderHook(() => useTvSeek("episode", seek, vi.fn()));
    act(() => {
      result.current.step(1, false, 0, 35_000);
      result.current.commit();
      result.current.step(1, false, 0, 35_000);
      result.current.commit();
      result.current.step(1, false, 0, 35_000);
      result.current.step(1, false, 0, 35_000);
      result.current.commit();
    });
    expect(seek).toHaveBeenCalledExactlyOnceWith(10_000);
    expect(result.current.preview).toBe(35_000);
    await act(async () => resolve());
    expect(seek.mock.calls).toEqual([[10_000], [35_000]]);
    expect(result.current.preview).toBeNull();
  });

  it("drops cancelled drafts and queued requests when a title changes", async () => {
    let reject!: (reason: Error) => void;
    const seek = vi.fn(() => new Promise<void>((_, fail) => { reject = fail; }));
    const error = vi.fn();
    const { result, rerender } = renderHook(({ key }) => useTvSeek(key, seek, error), { initialProps: { key: "one" } });
    act(() => {
      result.current.step(-1, false, 5_000, null);
      expect(result.current.cancel()).toBe(true);
      vi.advanceTimersByTime(400);
    });
    expect(seek).not.toHaveBeenCalled();
    act(() => {
      result.current.step(1, false, 0, null);
      result.current.commit();
      result.current.step(1, false, 0, null);
      result.current.commit();
    });
    rerender({ key: "two" });
    await act(async () => reject(new Error("old stream")));
    expect(error).not.toHaveBeenCalled();
    expect(seek).toHaveBeenCalledTimes(1);
    expect(result.current.preview).toBeNull();
  });
});
