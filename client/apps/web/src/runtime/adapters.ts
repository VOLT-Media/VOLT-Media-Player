import {
  normalizeFromUnknown,
  type PlaybackProfile,
} from "@volt/web-foundation";
import { createClient } from "graphql-ws";
import Hls from "hls.js";
import { enrichPlaybackCapabilities } from "./media-capabilities";
import { isTelevision } from "../device";
import { nativePlaybackProfile } from "../native-video";

export type GraphqlRequest = {
  query: string;
  variables: unknown;
  access_token?: string | null;
  /** Only for hosts that are not same-origin; browsers carry the
   * server-set HttpOnly `volt_client` cookie instead. */
  client_token?: string | null;
};

export const CLIENT_TOKEN_HEADER = "X-Volt-Client";
export const HANDSHAKE_PATH = "/api/volt/handshake";

type SubscriptionInput = { accessToken: string; query: string; clientToken?: string | null };

export function subscriptionConnectionParams(input: SubscriptionInput): Record<string, string> {
  return {
    accessToken: input.accessToken,
    ...(input.clientToken ? { clientToken: input.clientToken } : {}),
  };
}

export class BrowserTransportAdapter {
  // TV owners still receive library/profile invalidations, without opening the
  // administration event feed during sign-in or session restoration.
  readonly playerOnly = typeof navigator !== "undefined" && isTelevision(navigator.userAgent);
  constructor(private readonly endpoint: string) {}

  async execute(request: GraphqlRequest): Promise<unknown> {
    const normalized = normalizeFromUnknown<GraphqlRequest>(request);
    const response = await fetch(`${this.endpoint}/graphql`, {
      method: "POST",
      credentials: "include",
      // Lets the last watch position or place in a book, or the release of a TV tuner, reach the
      // server when the tab is closing.
      keepalive: /\b(reportPlaybackProgress|saveBookProgress|stopPlayback|stopLiveTv)\b/.test(normalized.query),
      headers: {
        "content-type": "application/json",
        ...(normalized.access_token
          ? { authorization: `Bearer ${normalized.access_token}` }
          : {}),
        ...(normalized.client_token ? { [CLIENT_TOKEN_HEADER]: normalized.client_token } : {}),
      },
      body: JSON.stringify({
        query: normalized.query,
        variables: normalized.variables,
      }),
    });

    const text = await response.text();
    try {
      return JSON.parse(text);
    } catch {
      // A bare 401/403 (no GraphQL body) still has to reach the runtime as a
      // GraphQL error so it can tell client authorisation from user auth.
      const code = text.includes("CLIENT_NOT_AUTHORIZED")
        ? "CLIENT_NOT_AUTHORIZED"
        : response.status === 401
          ? "UNAUTHENTICATED"
          : `HTTP_${response.status}`;
      return {
        data: null,
        errors: [{ message: `VOLT server returned HTTP ${response.status}`, extensions: { code } }],
      };
    }
  }

  /** `GET /api/volt/handshake`: the one route an unapproved client can read. */
  async handshake(input?: { clientToken?: string | null; clientDeviceId?: string | null }): Promise<unknown> {
    const normalized = normalizeFromUnknown<
      { clientToken?: string | null; clientDeviceId?: string | null } | undefined
    >(input);
    // The device id lets an unapproved browser see its own pending/denied state.
    const query = normalized?.clientDeviceId
      ? `?clientDeviceId=${encodeURIComponent(normalized.clientDeviceId)}`
      : "";
    const response = await fetch(`${this.endpoint}${HANDSHAKE_PATH}${query}`, {
      credentials: "include",
      headers: normalized?.clientToken ? { [CLIENT_TOKEN_HEADER]: normalized.clientToken } : {},
    });
    if (!response.ok) {
      throw new Error(`Not a VOLT server: ${this.endpoint} (HTTP ${response.status})`);
    }
    return await response.json();
  }

  subscribeEvents(
    input: SubscriptionInput,
    callback: (event: unknown) => void,
  ): () => void {
    const normalized = normalizeFromUnknown<SubscriptionInput>(input);
    const client = createClient({
      url: `${this.endpoint.replace(/^http/, "ws")}/graphql`,
      connectionParams: subscriptionConnectionParams(normalized),
    });

    return client.subscribe(
      {
        query: normalized.query,
      },
      {
        next: (payload) => {
          if (payload.data && "events" in payload.data) {
            callback((payload.data as { events: unknown }).events);
          }
        },
        error: (error) => {
          console.error("Volt admin event subscription failed", error);
        },
        complete: () => {},
      },
    );
  }

  subscribeClientInvalidations(
    input: SubscriptionInput,
    callback: (invalidation: unknown) => void,
  ): () => void {
    const normalized = normalizeFromUnknown<SubscriptionInput>(input);
    const client = createClient({
      url: `${this.endpoint.replace(/^http/, "ws")}/graphql`,
      connectionParams: subscriptionConnectionParams(normalized),
    });

    return client.subscribe(
      {
        query: normalized.query,
      },
      {
        next: (payload) => {
          if (payload.data && "clientInvalidations" in payload.data) {
            callback(
              (payload.data as { clientInvalidations: unknown })
                .clientInvalidations,
            );
          }
        },
        error: (error) => {
          console.error("Volt client invalidation subscription failed", error);
        },
        complete: () => {},
      },
    );
  }
}

export class BrowserStorageAdapter {
  async getItem(key: string): Promise<string | null> {
    return window.localStorage.getItem(key);
  }

  async setItem(input: { key: string; value: string }): Promise<void> {
    const normalized = normalizeFromUnknown<{ key: string; value: string }>(input);
    window.localStorage.setItem(normalized.key, normalized.value);
  }

  async removeItem(key: string): Promise<void> {
    window.localStorage.removeItem(key);
  }
}

// Only the watch bridge registers HLS instances, and it removes them on teardown.
export const managedWatchStreams = new WeakMap<HTMLVideoElement, Hls>();

export class BrowserPlaybackAdapter {
  trySeekBuffered(leaseId: string, mediaTimeMs: number): boolean {
    const video = document.querySelector<HTMLVideoElement>("video[data-playback-lease]");
    if (!video || video.dataset.playbackLease !== leaseId || video.error || video.ended) return false;
    const target = mediaTimeMs / 1000;
    const buffered = video.buffered;
    for (let i = 0; i < buffered.length; i++) {
      if (target >= buffered.start(i) && target + 0.25 <= buffered.end(i)) {
        video.currentTime = target;
        return true;
      }
    }
    // EVENT fragments stay available on this lease after publication. Setting
    // currentTime lets hls.js prioritize that fragment even before it is buffered.
    const playlist = managedWatchStreams.get(video)?.latestLevelDetails;
    if (playlist?.type !== "EVENT") return false;
    const seekable = video.seekable;
    for (let i = 0; i < seekable.length; i++) {
      if (target >= seekable.start(i) && target + 0.25 <= seekable.end(i) &&
          playlist.fragments.some(fragment => fragment && !fragment.gap &&
            target >= fragment.start && target < fragment.end)) {
        video.currentTime = target;
        return true;
      }
    }
    return false;
  }

  async detectPlaybackProfile(): Promise<PlaybackProfile> {
    // The Android TV app's native player reports what the TV itself can decode and show.
    const native = nativePlaybackProfile();
    if (native) return native;
    const profile = detectPlaybackClientProfile();
    return typeof window === "undefined" ? profile : enrichPlaybackCapabilities(profile);
  }

  /** The largest picture worth converting to, or null when a native player decides. */
  conversionVideoLimits(): { maxWidth: number | null; maxHeight: number | null } | null {
    return typeof window === "undefined" || nativePlaybackProfile() ? null : screenVideoLimits();
  }
}

function detectPlaybackClientProfile(): PlaybackProfile {
  if (typeof window === "undefined") {
    return {
      browserFamily: "unknown",
      browserVersion: null,
      supportedDirectPlayContainers: [],
      supportedVideoCodecs: [],
      supportedAudioCodecs: [],
      supportsNativeHls: false,
      supportsManagedHls: false,
      supportsPlaybackRate: true,
      supportsPictureInPicture: false,
      supportsAirPlay: false,
      supportsNativeAudioTracks: false,
      supportsTextSubtitles: true,
      supportsImageSubtitles: false,
      supportsHdr: false,
      supportsDolbyVision: false,
      maxWidth: null,
      maxHeight: null,
      maxVideoBitDepth: null,
      maxVideoFrameRateMillifps: null,
      maxVideoRefFrames: null,
      supportsInterlacedVideo: false,
      supportsVideoRotation: true,
      supportsAnamorphicVideo: false,
      maxBitrateBps: null,
      bandwidthHintBps: null,
      supportsHlsFmp4: false,
    };
  }

  const userAgent = window.navigator.userAgent;
  const browserFamily = detectBrowserFamily(userAgent);
  const browserVersion = detectBrowserVersion(userAgent, browserFamily);
  const video = document.createElement("video");
  const audio = document.createElement("audio");
  const supportsH264 = mediaElementSupportsAnyType(video, [
    'video/mp4; codecs="avc1.42E01E"',
    'video/mp4; codecs="avc1.4D401F"',
    'video/mp4; codecs="avc1.640029"',
  ]);
  const supportsHevc = mediaElementSupportsAnyType(video, [
    'video/mp4; codecs="hvc1.1.6.L123.B0"',
    'video/mp4; codecs="hev1.1.6.L123.B0"',
  ]);
  const supportsAv1 = mediaElementSupportsAnyType(video, [
    'video/mp4; codecs="av01.0.05M.08"',
    'video/webm; codecs="av01.0.05M.08"',
  ]);
  const supportsVp9 = mediaElementSupportsAnyType(video, ['video/webm; codecs="vp9"']);
  const supportsAac = mediaElementSupportsAnyType(audio, [
    'audio/mp4; codecs="mp4a.40.2"',
    'video/mp4; codecs="avc1.42E01E, mp4a.40.2"',
  ]);
  const supportsMp3 = mediaElementSupportsAnyType(audio, ["audio/mpeg", 'audio/mpeg; codecs="mp3"']);
  const supportsOpus = mediaElementSupportsAnyType(audio, [
    'audio/webm; codecs="opus"',
    'audio/ogg; codecs="opus"',
  ]);
  const supportsVorbis = mediaElementSupportsAnyType(audio, [
    'audio/webm; codecs="vorbis"',
    'audio/ogg; codecs="vorbis"',
  ]);
  const supportsTextSubtitles = "textTracks" in video;
  const supportsNativeAudioTracks = "audioTracks" in video;
  const supportsNativeHls =
    mediaElementSupportsType(video, "application/x-mpegURL") ||
    mediaElementSupportsType(video, "application/vnd.apple.mpegurl");
  const supportsManagedHls = Hls.isSupported();
  const supportsPictureInPicture =
    "pictureInPictureEnabled" in document &&
    Boolean((document as Document & { pictureInPictureEnabled?: boolean }).pictureInPictureEnabled);
  const supportsAirPlay =
    "webkitShowPlaybackTargetPicker" in video ||
    "webkitSupportsPresentationMode" in video;
  const directPlayContainers: string[] = [];

  if (mediaElementSupportsType(video, "video/mp4") || supportsH264 || supportsHevc || supportsAv1) {
    directPlayContainers.push("mp4");
  }
  if (mediaElementSupportsType(video, "video/webm") || supportsVp9 || supportsAv1) {
    directPlayContainers.push("webm");
  }
  if (browserFamily === "safari" && mediaElementSupportsType(video, "video/quicktime")) {
    directPlayContainers.push("mov");
  }

  return {
    browserFamily,
    browserVersion,
    supportedDirectPlayContainers: directPlayContainers,
    supportedVideoCodecs: [
      ...(supportsH264
        ? [
            {
              codec: "h264",
              profiles: ["baseline", "main", "high"],
              maxLevel: "5.1",
            },
          ]
        : []),
      ...(supportsHevc
        ? [
            {
              codec: "hevc",
              profiles: ["main", "main10"],
              maxLevel: "5.1",
            },
          ]
        : []),
      ...(supportsAv1
        ? [
            {
              codec: "av1",
              profiles: ["main"],
              maxLevel: null,
            },
          ]
        : []),
      ...(supportsVp9
        ? [
            {
              codec: "vp9",
              profiles: ["profile0"],
              maxLevel: null,
            },
          ]
        : []),
    ],
    supportedAudioCodecs: [
      ...(supportsAac ? [{ codec: "aac", maxChannels: 6 }] : []),
      ...(supportsMp3 ? [{ codec: "mp3", maxChannels: 2 }] : []),
      ...(supportsOpus ? [{ codec: "opus", maxChannels: 8 }] : []),
      ...(supportsVorbis ? [{ codec: "vorbis", maxChannels: 8 }] : []),
    ],
    supportsNativeHls,
    supportsManagedHls,
    supportsPlaybackRate: "playbackRate" in video,
    supportsPictureInPicture,
    supportsAirPlay,
    supportsNativeAudioTracks,
    supportsTextSubtitles,
    supportsImageSubtitles: false,
    supportsHdr: false,
    supportsDolbyVision: false,
    ...screenVideoLimits(),
    maxVideoBitDepth: null,
    maxVideoFrameRateMillifps: 120_000,
    maxVideoRefFrames: null,
    supportsInterlacedVideo: false,
    supportsVideoRotation: true,
    supportsAnamorphicVideo: false,
    maxBitrateBps: null,
    bandwidthHintBps: null,
    supportsHlsFmp4: supportsH264 && supportsAac && (supportsManagedHls || supportsNativeHls),
  };
}

/** The largest picture worth sending. A phone held upright still plays wide video, and
 * every decoder here handles 1080p, so a small window never forces a conversion. */
export function screenVideoLimits(): { maxWidth: number | null; maxHeight: number | null } {
  if (!window.screen?.width || !window.screen.height) return { maxWidth: null, maxHeight: null };
  const width = Math.round(window.screen.width * window.devicePixelRatio);
  const height = Math.round(window.screen.height * window.devicePixelRatio);
  return { maxWidth: Math.max(1920, width, height), maxHeight: Math.max(1080, Math.min(width, height)) };
}

function mediaElementSupportsType(media: HTMLMediaElement, contentType: string): boolean {
  return !!media.canPlayType?.(contentType).replace(/no/i, "");
}

function mediaElementSupportsAnyType(
  media: HTMLMediaElement,
  contentTypes: string[],
): boolean {
  return contentTypes.some((contentType) => mediaElementSupportsType(media, contentType));
}

function detectBrowserFamily(userAgent: string): string {
  if (/Edg\//.test(userAgent)) {
    return "edge";
  }
  if (/OPR\//.test(userAgent)) {
    return "opera";
  }
  if (/Chrome\//.test(userAgent) && !/Edg\//.test(userAgent)) {
    return "chrome";
  }
  if (/Firefox\//.test(userAgent)) {
    return "firefox";
  }
  if (/Safari\//.test(userAgent) && !/Chrome\//.test(userAgent)) {
    return "safari";
  }
  return "unknown";
}

function detectBrowserVersion(userAgent: string, family: string): string | null {
  const patterns: Record<string, RegExp> = {
    edge: /Edg\/([0-9.]+)/,
    opera: /OPR\/([0-9.]+)/,
    chrome: /Chrome\/([0-9.]+)/,
    firefox: /Firefox\/([0-9.]+)/,
    safari: /Version\/([0-9.]+)/,
  };
  return patterns[family]?.exec(userAgent)?.[1] ?? null;
}
