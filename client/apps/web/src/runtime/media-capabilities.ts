import type { PlaybackProfile } from "@volt/web-foundation";

// Capability APIs describe the decoder, not the speaker/receiver connected to it.
// Never infer Dolby support from a browser name, display size or title badge.
const PROBE_TIMEOUT_MS = 700;

function decodingSupported(
  configuration: MediaDecodingConfiguration,
  signal?: AbortSignal,
  accepts: (result: MediaCapabilitiesDecodingInfo) => boolean = () => true,
): Promise<boolean> {
  if (!navigator.mediaCapabilities?.decodingInfo || signal?.aborted) {
    return Promise.resolve(false);
  }

  return new Promise(resolve => {
    const finish = (supported: boolean) => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", unsupported);
      resolve(supported);
    };
    const unsupported = () => finish(false);
    const timer = setTimeout(unsupported, PROBE_TIMEOUT_MS);
    signal?.addEventListener("abort", unsupported, { once: true });

    try {
      void navigator.mediaCapabilities.decodingInfo(configuration)
        .then(result => finish(result.supported && accepts(result)), unsupported);
    } catch {
      unsupported();
    }
  });
}

/** Launch the probes together, but only wait for candidates that could change the result. */
async function highestSupported(
  candidates: readonly number[],
  supports: (candidate: number, signal: AbortSignal) => Promise<boolean>,
): Promise<number | null> {
  const controller = new AbortController();
  const probes = candidates.map(async candidate =>
    await supports(candidate, controller.signal) ? candidate : null);
  try {
    for (const probe of probes) {
      const supported = await probe;
      if (supported !== null) return supported;
    }
    return null;
  } finally {
    controller.abort();
  }
}

function canPlay(contentType: string): boolean {
  return ["maybe", "probably"].includes(document.createElement("video").canPlayType(contentType));
}

function mseSupports(contentType: string): boolean {
  try {
    const source = globalThis.MediaSource ??
      (globalThis as typeof globalThis & { ManagedMediaSource?: typeof MediaSource }).ManagedMediaSource;
    return source?.isTypeSupported(contentType) === true;
  } catch { return false; }
}

/** A 4K file plays untouched on a smaller screen when the hardware decodes it; sending
 * the original costs the server nothing, converting it is the most expensive thing it does. */
async function decodesUhdSmoothly(
  profile: PlaybackProfile, type: MediaDecodingType, routeSupports: (contentType: string) => boolean,
): Promise<boolean> {
  const contentTypes: Record<string, string> = {
    h264: 'video/mp4; codecs="avc1.640033"', hevc: 'video/mp4; codecs="hvc1.1.6.L153.B0"',
    av1: 'video/mp4; codecs="av01.0.12M.08"', vp9: 'video/webm; codecs="vp09.00.51.08"',
  };
  const probes = profile.supportedVideoCodecs.map(async ({ codec }) => {
    const contentType = contentTypes[codec];
    if (!contentType || !routeSupports(contentType)) return true;
    return decodingSupported({ type, video: {
      contentType, width: 3840, height: 2160, bitrate: 25_000_000, framerate: 30,
    } }, undefined, result => result.smooth && result.powerEfficient);
  });
  return probes.length > 0 && (await Promise.all(probes)).every(Boolean);
}

export async function enrichPlaybackCapabilities(profile: PlaybackProfile): Promise<PlaybackProfile> {
  const nativeHls = profile.supportsNativeHls === true;
  const needsMse = !nativeHls && profile.supportsManagedHls === true;
  const type = needsMse ? "media-source" : "file";
  // Same choice as the player: hls.js everywhere except Safari, even where native HLS exists.
  // Chromium claims 8 AAC channels, then refuses the 7.1 layout FFmpeg writes (channel
  // configuration 12), so the video never starts.
  const usesHlsJs = profile.supportsManagedHls === true &&
    !(nativeHls && ["safari", "webkit"].includes(profile.browserFamily.toLowerCase()));
  // Both direct-file and the selected HLS backend must accept an advertised codec.
  const routeSupports = (contentType: string) => canPlay(contentType) && (!needsMse || mseSupports(contentType));
  const displayHdr = typeof window.matchMedia === "function" &&
    (window.matchMedia("(video-dynamic-range: high)").matches || window.matchMedia("(dynamic-range: high)").matches);
  const main10Type = 'video/mp4; codecs="hvc1.2.4.L153.B0"';
  const main10 = routeSupports(main10Type);

  const audioCandidates = [
    ...profile.supportedAudioCodecs.map(codec => ({
      codec: codec.codec,
      contentType: ({ aac: 'audio/mp4; codecs="mp4a.40.2"', mp3: "audio/mpeg",
        opus: 'audio/webm; codecs="opus"', vorbis: 'audio/webm; codecs="vorbis"' } as Record<string, string>)[codec.codec],
      channels: codec.codec === "mp3" ? [2] : codec.codec === "aac" && usesHlsJs ? [6, 2] : [8, 6, 2],
      baseline: true,
    })),
    { codec: "ac3", contentType: 'audio/mp4; codecs="ac-3"', channels: [6, 2], baseline: false },
    { codec: "eac3", contentType: 'audio/mp4; codecs="ec-3"', channels: [8, 6, 2], baseline: false },
  ];

  const [audio, hdr, dolby, smoothUhd] = await Promise.all([
    Promise.all(audioCandidates.map(async candidate => {
      if (!candidate.contentType || !routeSupports(candidate.contentType)) {
        return candidate.baseline ? { codec: candidate.codec, maxChannels: 2 } : null;
      }
      const channels = await highestSupported(candidate.channels, (channels, signal) =>
        decodingSupported({ type, audio: {
          contentType: candidate.contentType, channels: String(channels),
          bitrate: channels > 2 ? 768_000 : 256_000, samplerate: 48_000,
        } }, signal),
      );
      return channels ? { codec: candidate.codec, maxChannels: channels }
        : candidate.baseline ? { codec: candidate.codec, maxChannels: 2 } : null;
    })),
    displayHdr && main10 ? decodingSupported({ type, video: {
      contentType: main10Type, width: 3840, height: 2160, bitrate: 30_000_000, framerate: 30,
      colorGamut: "rec2020", transferFunction: "pq", hdrMetadataType: "smpteSt2086",
    } }) : false,
    // Limit DV to the native HLS/file backend. Managed HLS Dolby signaling needs
    // separate platform validation; an HEVC decoder alone is insufficient.
    Promise.all([5, 8].map(async profileNumber => {
      if (!displayHdr || !nativeHls || !main10) return null;
      const maxLevel = await highestSupported([9, 6], async (level, signal) => {
        const contentType = `video/mp4; codecs="dvh1.${String(profileNumber).padStart(2, "0")}.${String(level).padStart(2, "0")}"`;
        return routeSupports(contentType) && await decodingSupported({ type: "file", video: {
          contentType, width: 3840, height: 2160, bitrate: 40_000_000, framerate: level === 9 ? 60 : 24,
          colorGamut: "rec2020", transferFunction: "pq",
        } }, signal);
      });
      return maxLevel ? { profile: profileNumber, maxLevel } : null;
    })),
    decodesUhdSmoothly(profile, type, routeSupports),
  ]);
  const dolbyProfiles = dolby.filter(value => value !== null);
  return {
    ...profile,
    supportedVideoCodecs: profile.supportedVideoCodecs.filter(codec => codec.codec !== "hevc" ||
      routeSupports('video/mp4; codecs="hvc1.1.6.L123.B0"') || main10).map(codec =>
      codec.codec === "hevc" ? { ...codec, profiles: main10 ? ["main", "main10"] : ["main"] } : codec),
    supportedAudioCodecs: audio.filter(value => value !== null),
    supportsHdr: hdr || dolbyProfiles.length > 0,
    supportsDolbyVision: dolbyProfiles.length > 0,
    supportedDolbyVisionProfiles: dolbyProfiles,
    // The probe above validates 4K decode; a phone's CSS screen size must not
    // force a Dolby source through SDR conversion simply to fit the viewport.
    ...(hdr || dolbyProfiles.length > 0 || smoothUhd ? { maxWidth: 3840, maxHeight: 2160 } : {}),
  };
}
