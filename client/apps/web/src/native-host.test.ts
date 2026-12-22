// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { chooseArtwork, installNativeHost, type NativeHostFeatures } from "./native-host";

const settle = async () => { for (let i = 0; i < 5; i++) await Promise.resolve(); };

function fakeBridge(features: NativeHostFeatures) {
  return {
    features: vi.fn(() => JSON.stringify(features)),
    setMediaSession: vi.fn<(value: string) => void>(),
    setFullscreen: vi.fn(), setPictureInPicture: vi.fn(), setVolume: vi.fn(), showAirPlayPicker: vi.fn(),
  };
}
type FakeBridge = ReturnType<typeof fakeBridge>;
const lastSession = (bridge: FakeBridge) => JSON.parse(bridge.setMediaSession.mock.lastCall![0]);

let remove = () => {};
function install(features: NativeHostFeatures) {
  const bridge = fakeBridge(features);
  (window as unknown as { VoltNativeVideo: unknown }).VoltNativeVideo = bridge;
  remove = installNativeHost();
  return bridge;
}
function startPlayer() {
  document.body.innerHTML = '<div class="watch-stage"><video data-native-video="true"></video></div>';
  document.documentElement.dataset.nativeVideo = "active";
  return document.querySelector("video")!;
}

const requestFullscreen = Element.prototype.requestFullscreen;
const requestPictureInPicture = HTMLVideoElement.prototype.requestPictureInPicture;

describe("native host", () => {
  beforeEach(() => { vi.stubGlobal("fetch", vi.fn(() => Promise.reject(new Error("offline")))); });
  afterEach(() => {
    remove();
    remove = () => {};
    delete window.VoltNativeVideo;
    delete document.documentElement.dataset.nativeVideo;
    for (const name of ["mediaSession"]) delete (navigator as unknown as Record<string, unknown>)[name];
    for (const name of ["fullscreenElement", "fullscreenEnabled", "exitFullscreen", "pictureInPictureEnabled", "pictureInPictureElement", "exitPictureInPicture"]) {
      delete (document as unknown as Record<string, unknown>)[name];
    }
    for (const name of ["webkitShowPlaybackTargetPicker", "webkitCurrentPlaybackTargetIsWireless"]) {
      delete (HTMLVideoElement.prototype as unknown as Record<string, unknown>)[name];
    }
    Element.prototype.requestFullscreen = requestFullscreen;
    HTMLVideoElement.prototype.requestPictureInPicture = requestPictureInPicture;
    document.body.innerHTML = "";
    vi.unstubAllGlobals();
  });

  it("leaves browsers and the TV app alone", () => {
    installNativeHost();
    expect("mediaSession" in navigator).toBe(false);
    (window as unknown as { VoltNativeVideo: unknown }).VoltNativeVideo = { profile: () => "{}", features: () => "" };
    installNativeHost();
    expect("mediaSession" in navigator).toBe(false);
    expect(window.__voltNativeHost).toBeUndefined();
  });

  it("describes playback to the lock screen and passes its buttons back", async () => {
    const bridge = install({ mediaSession: true, pageMedia: true });
    startPlayer();
    const next = vi.fn();
    navigator.mediaSession.metadata = new MediaMetadata({ title: "Pilot", artist: "Show", artwork: [{ src: "/art.jpg" }] });
    navigator.mediaSession.setActionHandler("nexttrack", next);
    navigator.mediaSession.playbackState = "playing";
    await settle();
    expect(bridge.setMediaSession.mock.calls.length).toBeLessThanOrEqual(3);
    await vi.waitFor(() => expect(lastSession(bridge)).toMatchObject({
      source: "player", actions: ["nexttrack"], playbackState: "playing",
      metadata: { title: "Pilot", artist: "Show", artwork: { url: new URL("/art.jpg", location.href).href } },
    }));
    window.__voltNativeHost!({ type: "action", action: "nexttrack" });
    expect(next).toHaveBeenCalledOnce();
    navigator.mediaSession.setActionHandler("nexttrack", null);
    await settle();
    expect(lastSession(bridge).actions).toEqual([]);
  });

  it("gives the browser's session back when the native player stops", async () => {
    const original = { metadata: null as unknown, playbackState: "none", setActionHandler: vi.fn(), setPositionState: vi.fn() };
    Object.defineProperty(navigator, "mediaSession", { configurable: true, value: original });
    const bridge = install({ mediaSession: true, pageMedia: false });
    const song = new MediaMetadata({ title: "Song" });
    navigator.mediaSession.metadata = song;
    await settle();
    expect(original.metadata).toBe(song);
    expect(bridge.setMediaSession).not.toHaveBeenCalled();
    startPlayer();
    await settle();
    expect(original.metadata).toBeNull();
    expect(lastSession(bridge).metadata.title).toBe("Song");
    delete document.documentElement.dataset.nativeVideo;
    await settle();
    expect(original.metadata).toBe(song);
  });

  it("describes a title again when its source changes", async () => {
    const bridge = install({ mediaSession: true, pageMedia: true });
    const video = startPlayer();
    navigator.mediaSession.metadata = new MediaMetadata({ title: "Pilot" });
    await settle();
    bridge.setMediaSession.mockClear();
    video.dispatchEvent(new Event("loadstart"));
    await settle();
    expect(lastSession(bridge).metadata.title).toBe("Pilot");
  });

  it("does not pass a closed title off as the page's own audio", async () => {
    const bridge = install({ mediaSession: true, pageMedia: true });
    startPlayer();
    navigator.mediaSession.playbackState = "playing";
    await settle();
    bridge.setMediaSession.mockClear();
    delete document.documentElement.dataset.nativeVideo;
    await settle();
    expect(bridge.setMediaSession).not.toHaveBeenCalled();
    navigator.mediaSession.playbackState = "none";
    await settle();
    expect(lastSession(bridge)).toMatchObject({ source: "page", playbackState: "none" });
  });

  it("makes the app fullscreen until the watch screen closes", async () => {
    const bridge = install({ fullscreen: true });
    const stage = startPlayer().parentElement!;
    const changed = vi.fn();
    document.addEventListener("fullscreenchange", changed);
    await settle();
    expect(document.fullscreenEnabled).toBe(true);
    await stage.requestFullscreen();
    expect(bridge.setFullscreen).toHaveBeenLastCalledWith(true);
    expect(document.fullscreenElement).toBe(stage);
    // The app confirms, then the viewer swipes back.
    window.__voltNativeHost!({ type: "fullscreen", active: true });
    window.__voltNativeHost!({ type: "fullscreen", active: false });
    expect(document.fullscreenElement).toBeNull();
    expect(changed).toHaveBeenCalledTimes(2);
    await stage.requestFullscreen();
    // Between episodes the player stops, but the watch screen stays.
    delete document.documentElement.dataset.nativeVideo;
    await settle();
    expect(document.fullscreenElement).toBe(stage);
    stage.remove();
    await settle();
    expect(bridge.setFullscreen).toHaveBeenLastCalledWith(false);
    expect(document.fullscreenElement).toBeNull();
    document.removeEventListener("fullscreenchange", changed);
  });

  it("opens picture in picture and reports when it closes", async () => {
    const bridge = install({ pictureInPicture: true });
    const video = startPlayer();
    const left = vi.fn();
    video.addEventListener("leavepictureinpicture", left);
    await video.requestPictureInPicture();
    expect(bridge.setPictureInPicture).toHaveBeenCalledWith(true);
    window.__voltNativeHost!({ type: "pictureinpicture", active: true });
    expect(document.pictureInPictureElement).toBe(video);
    window.__voltNativeHost!({ type: "pictureinpicture", active: false });
    expect(document.pictureInPictureElement).toBeNull();
    expect(left).toHaveBeenCalledOnce();
  });

  it("opens the app's AirPlay list and reports where the film plays", async () => {
    const bridge = install({ airPlay: true });
    const video = startPlayer() as HTMLVideoElement & {
      webkitShowPlaybackTargetPicker(): void; webkitCurrentPlaybackTargetIsWireless: boolean;
    };
    const seen: unknown[] = [];
    video.addEventListener("webkitplaybacktargetavailabilitychanged", event => seen.push((event as Event & { availability: string }).availability));
    video.addEventListener("webkitcurrentplaybacktargetiswirelesschanged", () => seen.push(video.webkitCurrentPlaybackTargetIsWireless));
    video.webkitShowPlaybackTargetPicker();
    expect(bridge.showAirPlayPicker).toHaveBeenCalledOnce();
    window.__voltNativeHost!({ type: "airplay", available: true, active: false });
    window.__voltNativeHost!({ type: "airplay", available: true, active: true });
    window.__voltNativeHost!({ type: "airplay", available: false, active: false });
    expect(seen).toEqual(["available", "available", true, "not-available", false]);
    // The page's own videos keep the browser's behaviour.
    document.createElement("video").dispatchEvent(new Event("loadstart"));
    expect((document.createElement("video") as typeof video).webkitCurrentPlaybackTargetIsWireless).toBe(false);
  });

  it("applies the page's volume to the native player", async () => {
    const bridge = install({ volume: true });
    const video = startPlayer();
    video.volume = 0.4;
    video.dispatchEvent(new Event("volumechange"));
    expect(bridge.setVolume).toHaveBeenLastCalledWith(0.4, false);
  });

  it("prefers the smallest artwork that fills a lock screen", () => {
    expect(chooseArtwork([{ src: "s", sizes: "96x96" }, { src: "l", sizes: "2000x2000" }, { src: "m", sizes: "600x600" }])).toBe("m");
    expect(chooseArtwork([{ src: "s", sizes: "96x96" }, { src: "m", sizes: "300x300" }])).toBe("m");
    expect(chooseArtwork([])).toBeNull();
  });
});
