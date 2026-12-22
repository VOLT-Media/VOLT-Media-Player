import { act, cleanup, fireEvent, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PlaybackControllerSnapshot, VoltRuntimeLike } from "../runtime/module";
import { automaticQuality, clearAutomaticQuality, higherStep, lowerStep, startingQuality, useAdaptiveQuality } from "./adaptive-quality";

describe("choosing a step", () => {
  it("goes down to what the connection can carry, and never above the picture", () => {
    expect(lowerStep("auto", 2160, null)).toBe("1080");
    expect(lowerStep("auto", 720, null)).toBe("720");
    expect(lowerStep("auto", 2160, 3_000_000)).toBe("480");
    expect(lowerStep("1080", 1080, 100_000)).toBe("480");
    expect(lowerStep("480", 480, null)).toBeNull();
  });

  it("goes up one step only with plenty to spare", () => {
    expect(higherStep("480", 11_000_000)).toBe("720");
    expect(higherStep("480", 9_000_000)).toBeNull();
    expect(higherStep("720", null)).toBeNull();
    expect(higherStep("1080", 900_000_000)).toBeNull();
  });
});

describe("Auto quality during playback", () => {
  let video: HTMLVideoElement, runtime: VoltRuntimeLike, quality: string, ready: number;
  const onChange = vi.fn(async (next: string) => { quality = next; });
  const play = () => renderHook(() => useAdaptiveQuality({
    video, runtime, onChange,
    controller: { qualityPreference: quality, playback: { session: { id: "one" } } } as PlaybackControllerSnapshot,
  }));
  const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
  const stall = async (ms: number) => { fireEvent.waiting(video); await wait(ms); fireEvent.playing(video); await wait(0); };

  beforeEach(() => {
    vi.useFakeTimers();
    onChange.mockClear();
    quality = "auto"; ready = 4; runtime = {} as VoltRuntimeLike;
    video = document.createElement("video");
    Object.defineProperties(video, {
      paused: { value: false, writable: true }, readyState: { get: () => ready }, videoHeight: { value: 1080 },
    });
  });
  afterEach(() => { cleanup(); vi.useRealTimers(); });

  it("steps down after repeated pauses to load", async () => {
    play(); fireEvent.playing(video); await wait(6_000);
    await stall(1_500); await stall(1_500);
    expect(onChange).not.toHaveBeenCalled();
    await stall(1_500);
    expect(onChange).toHaveBeenCalledExactlyOnceWith("1080", "down");
    expect(automaticQuality(runtime, "1080")).toBe("1080");
    expect(startingQuality(runtime, "auto")).toBe("1080");
    expect(startingQuality(runtime, "480")).toBe("480");
  });

  it("steps down when a skip never finishes loading", async () => {
    play(); fireEvent.playing(video); await wait(6_000);
    ready = 1; fireEvent.seeking(video);
    await wait(10_000);
    expect(onChange).not.toHaveBeenCalled();
    await wait(5_000);
    expect(onChange).toHaveBeenCalledExactlyOnceWith("1080", "down");
  });

  it("leaves a paused film and a hand-picked quality alone", async () => {
    Object.assign(video, { paused: true }); ready = 1;
    play(); await wait(60_000);
    cleanup();
    Object.assign(video, { paused: false }); quality = "720";
    play(); await wait(60_000);
    expect(onChange).not.toHaveBeenCalled();
  });

  it("stays put, and can try again, when the change fails", async () => {
    onChange.mockRejectedValueOnce(new Error("busy"));
    play(); ready = 1; await wait(25_000);
    expect(onChange).toHaveBeenCalledOnce();
    expect(automaticQuality(runtime, "1080")).toBeNull();
    await wait(25_000);
    expect(onChange).toHaveBeenCalledTimes(2);
    clearAutomaticQuality(runtime);
    expect(startingQuality(runtime, "auto")).toBe("auto");
  });
});
