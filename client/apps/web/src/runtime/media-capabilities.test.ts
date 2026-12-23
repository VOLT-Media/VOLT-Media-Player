import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PlaybackProfile } from "@volt/web-foundation";
import { enrichPlaybackCapabilities } from "./media-capabilities";
import { screenVideoLimits } from "./adapters";

const profile = {
  browserFamily: "test", supportedDirectPlayContainers: ["mp4"],
  supportedVideoCodecs: [{ codec: "hevc", profiles: ["main", "main10"], maxLevel: "5.1" }],
  supportedAudioCodecs: [{ codec: "aac", maxChannels: 6 }],
  supportsNativeHls: true, supportsManagedHls: true,
  supportsHdr: false, supportsDolbyVision: false,
} as PlaybackProfile;

describe("device capability negotiation", () => {
  const originalCapabilities = Object.getOwnPropertyDescriptor(navigator, "mediaCapabilities");
  beforeEach(() => {
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    vi.stubGlobal("matchMedia", vi.fn(() => ({ matches: true })));
  });
  afterEach(() => {
    vi.restoreAllMocks(); vi.unstubAllGlobals(); vi.useRealTimers();
    if (originalCapabilities) Object.defineProperty(navigator, "mediaCapabilities", originalCapabilities);
    else Reflect.deleteProperty(navigator, "mediaCapabilities");
  });

  function decoder(predicate: (config: MediaDecodingConfiguration) => boolean) {
    Object.defineProperty(navigator, "mediaCapabilities", { configurable: true, value: {
      decodingInfo: vi.fn(async (config: MediaDecodingConfiguration) => ({ supported: predicate(config) })),
    } });
  }

  it("advertises positively tested Dolby profiles/levels and channel counts", async () => {
    decoder(config => config.video?.contentType.includes("dvh1.08") ? false :
      config.audio ? Number(config.audio.channels) <= 6 : true);
    const result = await enrichPlaybackCapabilities(profile);
    expect(result.supportedDolbyVisionProfiles).toEqual([{ profile: 5, maxLevel: 9 }]);
    expect(result.supportsDolbyVision).toBe(true);
    expect(result.maxWidth).toBe(3840);
    expect(result.maxHeight).toBe(2160);
    expect(result.supportedAudioCodecs).toEqual([
      { codec: "aac", maxChannels: 6 }, { codec: "ac3", maxChannels: 6 }, { codec: "eac3", maxChannels: 6 },
    ]);
  });

  it.each([["edge", true, 6], ["edge", false, 6], ["safari", true, 8]])(
    "asks for AAC channels the player can really decode (%s, native HLS %s)", async (browserFamily, supportsNativeHls, maxChannels) => {
      decoder(() => true);
      vi.stubGlobal("MediaSource", { isTypeSupported: () => true });
      const result = await enrichPlaybackCapabilities({ ...profile, browserFamily, supportsNativeHls });
      expect(result.supportedAudioCodecs[0]).toEqual({ codec: "aac", maxChannels });
    });

  it("does not mistake HEVC support for Dolby Vision or AC3 for EAC3", async () => {
    decoder(config => !config.video?.contentType.includes("dvh1") && !config.audio?.contentType.includes("ec-3"));
    const result = await enrichPlaybackCapabilities(profile);
    expect(result.supportsHdr).toBe(true);
    expect(result.supportsDolbyVision).toBe(false);
    expect(result.supportedAudioCodecs.some(codec => codec.codec === "ac3")).toBe(true);
    expect(result.supportedAudioCodecs.some(codec => codec.codec === "eac3")).toBe(false);
  });

  it("caps Dolby levels to the lower successful probe", async () => {
    decoder(config => !config.video?.contentType.includes(".09"));
    expect((await enrichPlaybackCapabilities(profile)).supportedDolbyVisionProfiles).toEqual([
      { profile: 5, maxLevel: 6 }, { profile: 8, maxLevel: 6 },
    ]);
  });

  it("requires an HDR display and does not use Safari user-agent claims", async () => {
    decoder(() => true);
    vi.stubGlobal("matchMedia", () => ({ matches: false }));
    const result = await enrichPlaybackCapabilities({ ...profile, browserFamily: "safari" });
    expect(result.supportsHdr).toBe(false);
    expect(result.supportsDolbyVision).toBe(false);
  });

  it("requires the managed HLS backend to accept Dolby audio", async () => {
    decoder(() => true);
    vi.stubGlobal("MediaSource", { isTypeSupported: (type: string) => !/ec-3|ac-3/.test(type) });
    const result = await enrichPlaybackCapabilities({ ...profile, supportsNativeHls: false });
    expect(result.supportedAudioCodecs.map(codec => codec.codec)).toEqual(["aac"]);
    expect(result.supportsDolbyVision).toBe(false);
  });

  it("falls back to stereo and no Dolby when capability APIs reject", async () => {
    Object.defineProperty(navigator, "mediaCapabilities", { configurable: true, value: {
      decodingInfo: vi.fn().mockRejectedValue(new TypeError("unsupported configuration")),
    } });
    const result = await enrichPlaybackCapabilities(profile);
    expect(result.supportedAudioCodecs).toEqual([{ codec: "aac", maxChannels: 2 }]);
    expect(result.supportsHdr).toBe(false);
    expect(result.supportsDolbyVision).toBe(false);
  });

  it("does not invent Dolby support when Media Capabilities is absent", async () => {
    Object.defineProperty(navigator, "mediaCapabilities", { configurable: true, value: undefined });
    const result = await enrichPlaybackCapabilities(profile);
    expect(result.supportedAudioCodecs).toEqual([{ codec: "aac", maxChannels: 2 }]);
    expect(result.supportsDolbyVision).toBe(false);
    expect(result.supportedDolbyVisionProfiles).toEqual([]);
  });

  it("times out broken capability APIs without blocking playback", async () => {
    vi.useFakeTimers();
    Object.defineProperty(navigator, "mediaCapabilities", { configurable: true, value: {
      decodingInfo: () => new Promise(() => {}),
    } });
    const pending = enrichPlaybackCapabilities(profile);
    await vi.advanceTimersByTimeAsync(700);
    expect((await pending).supportsDolbyVision).toBe(false);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("does not wait for lower-quality probes once the highest choices are supported", async () => {
    vi.useFakeTimers();
    Object.defineProperty(navigator, "mediaCapabilities", { configurable: true, value: {
      decodingInfo: vi.fn((config: MediaDecodingConfiguration) => {
        const audio = config.audio;
        const highestChannels = audio?.contentType.includes('"ac-3"') ? "6" : "8";
        if ((audio && audio.channels !== highestChannels) || config.video?.contentType.includes('.06"')) {
          return new Promise(() => {});
        }
        return Promise.resolve({ supported: true });
      }),
    } });
    const complete = vi.fn();
    const pending = enrichPlaybackCapabilities({ ...profile, browserFamily: "safari" }).then(complete);

    await vi.advanceTimersByTimeAsync(0);

    expect(complete).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
      supportedAudioCodecs: [
        { codec: "aac", maxChannels: 8 }, { codec: "ac3", maxChannels: 6 }, { codec: "eac3", maxChannels: 8 },
      ],
      supportedDolbyVisionProfiles: [{ profile: 5, maxLevel: 9 }, { profile: 8, maxLevel: 9 }],
    }));
    expect(vi.getTimerCount()).toBe(0);
    await pending;
  });

  it("rechecks the current route instead of caching an earlier receiver", async () => {
    decoder(() => true);
    expect((await enrichPlaybackCapabilities(profile)).supportedAudioCodecs.length).toBe(3);
    decoder(config => config.audio?.contentType.includes("mp4a") === true);
    expect((await enrichPlaybackCapabilities(profile)).supportedAudioCodecs.map(codec => codec.codec)).toEqual(["aac"]);
  });
});

describe("picture size limits", () => {
  const originalCapabilities = Object.getOwnPropertyDescriptor(navigator, "mediaCapabilities");
  afterEach(() => {
    vi.restoreAllMocks(); vi.unstubAllGlobals();
    if (originalCapabilities) Object.defineProperty(navigator, "mediaCapabilities", originalCapabilities);
    else Reflect.deleteProperty(navigator, "mediaCapabilities");
  });

  it("plays 1080p untouched on small windows and upright phones", () => {
    vi.stubGlobal("screen", { width: 390, height: 844 });
    vi.stubGlobal("devicePixelRatio", 3);
    expect(screenVideoLimits()).toEqual({ maxWidth: 2532, maxHeight: 1170 });
    vi.stubGlobal("screen", { width: 1366, height: 768 });
    vi.stubGlobal("devicePixelRatio", 1);
    expect(screenVideoLimits()).toEqual({ maxWidth: 1920, maxHeight: 1080 });
  });

  it.each([[true, 3840], [false, 1920]])("allows 4K originals only when hardware decodes them (%s)", async (efficient, width) => {
    vi.spyOn(HTMLMediaElement.prototype, "canPlayType").mockReturnValue("probably");
    vi.stubGlobal("matchMedia", vi.fn(() => ({ matches: false })));
    Object.defineProperty(navigator, "mediaCapabilities", { configurable: true, value: {
      decodingInfo: vi.fn(async () => ({ supported: true, smooth: true, powerEfficient: efficient })),
    } });
    const result = await enrichPlaybackCapabilities({ ...profile, maxWidth: 1920, maxHeight: 1080 });
    expect(result.maxWidth).toBe(width);
  });
});
