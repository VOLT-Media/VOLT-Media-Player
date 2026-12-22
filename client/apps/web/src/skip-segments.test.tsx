import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { chapterSegments, activeSkippableSegment, loadMediaSegments, SkipSegmentButton, type MediaSegment } from "./skip-segments";

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

const segments: MediaSegment[] = [
  { type: "Intro", startMs: 30_000, endMs: 75_000 },
  { type: "Outro", startMs: 1_250_000, endMs: 1_320_000 },
];

describe("skip segments", () => {
  it("converts Jellyfin ticks to milliseconds", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({
      Items: [{ Type: "Intro", StartTicks: 300_000_000, EndTicks: 750_000_000 }],
    }))));
    expect(await loadMediaSegments("item", "t")).toEqual([{ type: "Intro", startMs: 30_000, endMs: 75_000 }]);
  });

  it("is only active inside a segment", () => {
    expect(activeSkippableSegment(segments, 29_000)).toBeNull();
    expect(activeSkippableSegment(segments, 31_000)?.type).toBe("Intro");
    expect(activeSkippableSegment(segments, 74_500)).toBeNull();
  });

  it("skips the intro by seeking to its end", () => {
    const onSeek = vi.fn();
    render(<SkipSegmentButton segments={segments} positionMs={40_000} durationMs={1_320_000} hasNext onSeek={onSeek} onPlayNext={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Skip intro" }));
    expect(onSeek).toHaveBeenCalledWith(75_000);
  });

  it("goes to the next episode from end credits", () => {
    const onPlayNext = vi.fn();
    render(<SkipSegmentButton segments={segments} positionMs={1_260_000} durationMs={1_320_000} hasNext onSeek={() => {}} onPlayNext={onPlayNext} />);
    fireEvent.click(screen.getByRole("button", { name: "Next episode" }));
    expect(onPlayNext).toHaveBeenCalled();
  });

  it("skips credits by seeking when there is no next episode", () => {
    const onSeek = vi.fn();
    render(<SkipSegmentButton segments={segments} positionMs={1_260_000} durationMs={1_320_000} hasNext={false} onSeek={onSeek} onPlayNext={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Skip credits" }));
    expect(onSeek).toHaveBeenCalledWith(1_320_000);
  });
});

it("reads intros and credits from chapters that are named and have a known end", () => {
  expect(chapterSegments([
    { title: "Recap", startPositionMs: 0, endPositionMs: 5000 },
    { title: "Intro", startPositionMs: 5000, endPositionMs: 9000 },
    { title: "Chapter 1", startPositionMs: 9000, endPositionMs: 15000 },
    { title: "Credits", startPositionMs: 15000, endPositionMs: null },
    { title: "End Credits", startPositionMs: 16000, endPositionMs: 20000 },
  ])).toEqual([
    { type: "Recap", startMs: 0, endMs: 5000 },
    { type: "Intro", startMs: 5000, endMs: 9000 },
    { type: "Outro", startMs: 16000, endMs: 20000 },
  ]);
});
