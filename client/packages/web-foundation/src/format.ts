import { t } from "@volt/web-foundation";
import type {
  MediaSource,
  PlaybackAudioTrackOption,
  PlaybackStartPayload,
  PlaybackSubtitleRenderMode,
  PlaybackSubtitleTrackOption,
  PlaybackTrackSwitchPolicy,
} from "./runtime-types";

export function audioTrackLabel(track: PlaybackAudioTrackOption): string {
  const parts = [
    track.title,
    track.language?.toUpperCase(),
    track.codec?.toUpperCase(),
    track.channels ? `${track.channels}ch` : null,
    track.isDefault ? "default" : null,
  ].filter(Boolean);
  return parts.join(" · ");
}

export function subtitleTrackOptionLabel(track: PlaybackSubtitleTrackOption): string {
  const parts = [
    track.title,
    track.language?.toUpperCase(),
    track.codec?.toUpperCase(),
    track.isForced ? "forced" : null,
    track.isSdh ? "sdh" : null,
    subtitleTrackRenderModeLabel(track.renderMode, track.requiresTranscode),
    trackSwitchPolicyLabel(track.switchPolicy, track.requiresTranscode),
    track.status === "PENDING" ? "Processing…" : null,
    track.status === "UNAVAILABLE" ? "Unavailable" : null,
  ].filter(Boolean);
  return parts.join(" · ");
}

export function subtitleTrackLabel(track: PlaybackSubtitleTrackOption): string {
  return track.title ?? track.language?.toUpperCase() ?? t("Subtitles {number}", { number: track.streamIndex });
}

export function subtitleTrackLanguage(language: string | null): string {
  return language ?? "und";
}

export function subtitleTrackChangeRequiresRestart(
  _playback: PlaybackStartPayload,
  currentTrack: PlaybackSubtitleTrackOption | null,
  nextTrack: PlaybackSubtitleTrackOption | null,
): boolean {
  return (
    trackSwitchPolicyRequiresRestart(
      currentTrack?.switchPolicy,
      currentTrack?.requiresTranscode ?? false,
    ) ||
    trackSwitchPolicyRequiresRestart(
      nextTrack?.switchPolicy,
      nextTrack?.requiresTranscode ?? false,
    )
  );
}

export function subtitleTrackRenderModeLabel(
  renderMode: PlaybackSubtitleRenderMode | undefined,
  requiresTranscode: boolean,
): string | null {
  const effectiveRenderMode =
    renderMode ?? (requiresTranscode ? "BURN_IN" : "NATIVE_TEXT");
  switch (effectiveRenderMode) {
    case "NATIVE_TEXT":
      return "text";
    case "BURN_IN":
      return "burn-in";
    case "UNSUPPORTED":
      return "unsupported";
    default:
      return null;
  }
}

export function trackSwitchPolicyLabel(
  switchPolicy: PlaybackTrackSwitchPolicy | undefined,
  requiresTranscode: boolean,
): string | null {
  const effectiveSwitchPolicy =
    switchPolicy ?? (requiresTranscode ? "RESTART_PLAYBACK" : "SEAMLESS");
  return effectiveSwitchPolicy === "RESTART_PLAYBACK" ? "restart" : null;
}

export function trackSwitchPolicyRequiresRestart(
  switchPolicy: PlaybackTrackSwitchPolicy | undefined,
  requiresTranscode: boolean,
): boolean {
  const effectiveSwitchPolicy =
    switchPolicy ?? (requiresTranscode ? "RESTART_PLAYBACK" : "SEAMLESS");
  return effectiveSwitchPolicy === "RESTART_PLAYBACK";
}

export function formatRuntime(runtimeMs: number): string {
  const totalMinutes = Math.max(1, Math.round(runtimeMs / 60000));
  const hours = Math.floor(totalMinutes / 60);
  const minutes = totalMinutes % 60;
  if (hours === 0) {
    return t("{minutes} min", { minutes: totalMinutes });
  }
  return t("{hours}h {minutes}m", { hours, minutes });
}

export function formatResolution(technical: MediaSource["technicalDetails"]): string {
  if (!technical?.width || !technical?.height) {
    return "resolution pending";
  }
  return `${technical.width}×${technical.height}`;
}

export function formatBitrate(bitrateBps: number): string {
  return `${(bitrateBps / 1_000_000).toFixed(1)} Mbps`;
}

export function formatFileSize(bytes: number): string {
  if (bytes >= 1_000_000_000) {
    return `${(bytes / 1_000_000_000).toFixed(1)} GB`;
  }
  if (bytes >= 1_000_000) {
    return `${(bytes / 1_000_000).toFixed(1)} MB`;
  }
  return `${Math.max(1, Math.round(bytes / 1_000))} KB`;
}
