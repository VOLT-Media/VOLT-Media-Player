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
