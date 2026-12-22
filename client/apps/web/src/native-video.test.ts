// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { attachNativeVideo } from "./native-video";

function fakeBridge() {
  return {
    profile: vi.fn(() => "{}"),
    load: vi.fn(),
    play: vi.fn(),
    pause: vi.fn(),
    seek: vi.fn(),
    setRate: vi.fn(),
    stop: vi.fn(),
  };
}

describe("native video shim", () => {
  afterEach(() => {
    delete window.VoltNativeVideo;
    document.body.innerHTML = "";
  });

  it("starts at a time set before the source, like a media element", () => {
    const bridge = fakeBridge();
    window.VoltNativeVideo = bridge;
    const video = document.createElement("video");
    document.body.append(video);
    expect(attachNativeVideo(video)).toBe(true);
    video.currentTime = 1631.9;
    video.src = "/media/leases/a/file";
    expect(bridge.load).toHaveBeenCalledWith(expect.stringContaining("/media/leases/a/file"), 1631900, -1);
    expect(video.currentTime).toBeCloseTo(1631.9);
  });

  it("starts a finished file over when played again", () => {
    const bridge = fakeBridge();
    window.VoltNativeVideo = bridge;
    const video = document.createElement("video");
    document.body.append(video);
    attachNativeVideo(video);
    video.src = "/media/leases/a/file";
    window.__voltNativeVideo?.({ type: "ended", positionMs: 600_000, ended: true, paused: false });
    void video.play();
    expect(bridge.seek).toHaveBeenCalledWith(0);
    expect(bridge.play).toHaveBeenCalled();
    expect(video.ended).toBe(false);
  });

  it("joins a broadcast where it is now and reports the part that can be watched", () => {
    const bridge = fakeBridge();
    window.VoltNativeVideo = bridge;
    const video = document.createElement("video");
    document.body.append(video);
    attachNativeVideo(video, true);
    video.src = "/media/live-tv/a/index.m3u8";
    expect(bridge.load).toHaveBeenCalledWith(expect.stringContaining("/media/live-tv/a/index.m3u8"), -1, -1);
    expect(video.currentTime).toBe(0);
    expect(video.seekable.length).toBe(0);
    window.__voltNativeVideo?.({ type: "timeupdate", positionMs: 24_000, durationMs: 30_000, live: true, seekStartMs: 18_000, seekEndMs: 30_000 });
    expect(video.duration).toBe(Infinity);
    expect([video.seekable.length, video.seekable.start(0), video.seekable.end(0), video.currentTime]).toEqual([1, 18, 30, 24]);
    window.__voltNativeVideo?.({ type: "timeupdate", positionMs: 30_000, durationMs: 32_000 });
    expect(video.duration).toBe(32);
  });

  it("keeps a film that is still being converted from looking like a broadcast", () => {
    window.VoltNativeVideo = fakeBridge();
    const video = document.createElement("video");
    document.body.append(video);
    attachNativeVideo(video);
    video.src = "/media/leases/a/index.m3u8";
    window.__voltNativeVideo?.({ type: "timeupdate", positionMs: 1_000, durationMs: 30_000, live: true, seekStartMs: 0, seekEndMs: 30_000 });
    expect(video.duration).toBe(30);
  });

  it("keeps the place when the same source is assigned again", () => {
    const bridge = fakeBridge();
    window.VoltNativeVideo = bridge;
    const video = document.createElement("video");
    document.body.append(video);
    attachNativeVideo(video);
    video.src = "/media/leases/a/file";
    window.__voltNativeVideo?.({ type: "timeupdate", positionMs: 600_000 });
    video.src = "/media/leases/a/file";
    expect(bridge.load).toHaveBeenLastCalledWith(expect.any(String), 600_000, -1);
    video.src = "/media/leases/b/file";
    expect(bridge.load).toHaveBeenLastCalledWith(expect.any(String), 0, -1);
  });
});
