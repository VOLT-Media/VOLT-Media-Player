import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PlaybackProfile } from "@volt/web-foundation";
import { maxVideoSize } from "./adapters";
import { enrichPlaybackCapabilities } from "./media-capabilities";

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
    const pending = enrichPlaybackCapabilities(profile).then(complete);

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

describe("the largest video to send", () => {
  it("does not shrink 1080p for a phone held upright or a small laptop", () => {
    expect(maxVideoSize({ width: 412, height: 915 }, 2.625)).toEqual({ maxWidth: 2402, maxHeight: 1082 });
    expect(maxVideoSize({ width: 390, height: 844 }, 1)).toEqual({ maxWidth: 1920, maxHeight: 1080 });
    expect(maxVideoSize({ width: 1366, height: 768 }, 1)).toEqual({ maxWidth: 1920, maxHeight: 1080 });
  });
  it("sends 4K to a 4K screen and sets no limit for an unknown one", () => {
    expect(maxVideoSize({ width: 3840, height: 2160 }, 1)).toEqual({ maxWidth: 3840, maxHeight: 2160 });
    expect(maxVideoSize(undefined, 1)).toEqual({ maxWidth: null, maxHeight: null });
  });
});
