import { locale, msg, t } from "@volt/web-foundation";
import type { PlaybackAudioTrackOption, PlaybackSubtitleTrackOption, PlayerMediaInfo } from "@volt/web-foundation";

const ISO_639_2: Record<string, string> = {
  eng: "en", fre: "fr", fra: "fr", ger: "de", deu: "de", spa: "es", ita: "it", jpn: "ja", kor: "ko", chi: "zh", zho: "zh",
  por: "pt", rus: "ru", dut: "nl", nld: "nl", swe: "sv", nor: "no", dan: "da", fin: "fi", pol: "pl", tur: "tr", ara: "ar",
  hin: "hi", heb: "he", gre: "el", ell: "el", cze: "cs", ces: "cs", hun: "hu", tha: "th", vie: "vi", ind: "id", ukr: "uk",
  rum: "ro", ron: "ro", bul: "bg", hrv: "hr", srp: "sr", slo: "sk", slk: "sk", slv: "sl", cat: "ca",
};

/** Languages offered as a person's usual choice. */
export const PREFERRED_LANGUAGES = ["en", "es", "fr", "de", "it", "pt", "nl", "sv", "no", "da", "fi", "pl", "cs", "hu", "ro", "el", "tr", "ru", "uk", "ar", "he", "hi", "zh", "ja", "ko", "vi", "th", "id"];

/** The two-letter form where one exists, so "eng", "en" and "en-US" are one language. */
export function languageKey(code: string | null | undefined): string | null {
  const primary = code?.trim().toLowerCase().split(/[-_]/)[0];
  if (!primary || primary === "und" || !/^[a-z]{2,3}$/.test(primary)) return null;
  return ISO_639_2[primary] ?? primary;
}

export function languageName(code: string | null | undefined): string | null {
  const key = languageKey(code);
  if (!key) return null;
  try {
    return new Intl.DisplayNames(locale(), { type: "language" }).of(key) ?? key.toUpperCase();
  } catch { return key.toUpperCase(); }
}

export type TrackLabel = { name: string; detail: string };
const join = (parts: (string | number | null | false | undefined)[]) => parts.filter(Boolean).join(" · ");

/** Language first, then what sets this track apart. */
export function audioLabel(track: PlaybackAudioTrackOption, index: number): TrackLabel {
  const language = languageName(track.language);
  const layout = channelLayout(track.channels);
  const title = track.title && track.title.toLowerCase() !== language?.toLowerCase() ? track.title : "";
  return { name: language ?? track.title ?? t("Track {number}", { number: index + 1 }), detail: join([language && title, layout, track.codec?.toUpperCase()]) };
}

export function subtitleLabel(track: PlaybackSubtitleTrackOption, index: number): TrackLabel {
  const language = languageName(track.language);
  const title = language && track.title && track.title.toLowerCase() !== language.toLowerCase() ? track.title : "";
  return {
    name: language ?? track.title ?? t("Subtitles {number}", { number: index + 1 }),
    detail: join([
      track.isForced && t("Foreign dialogue only"), track.isSdh && t("For the deaf and hard of hearing"), title,
      track.status === "UNAVAILABLE" && t("Unavailable"),
      track.status !== "UNAVAILABLE" && track.requiresTranscode && t("Converts the video"),
    ]),
  };
}

const ADMIN_STOP = /Stopped by the server administrator(?:\.|: ([\s\S]*\S))\s*$/;

/** Set when an administrator ended the stream; `note` is what they wrote, if anything. */
export function administratorStop(message: string | null | undefined): { reason: string; note: string | null } | null {
  const match = message?.match(ADMIN_STOP);
  return match ? { reason: match[0].trim(), note: match[1] ?? null } : null;
}

const VIDEO_CODECS: Record<string, string> = {
  h264: "H.264", hevc: "HEVC (H.265)", h265: "HEVC (H.265)", av1: "AV1", vp9: "VP9", vp8: "VP8", mpeg2video: "MPEG-2", mpeg4: "MPEG-4", vc1: "VC-1",
};
const AUDIO_CODECS: Record<string, string> = {
  aac: "AAC", ac3: "Dolby Digital", eac3: "Dolby Digital Plus", truehd: "Dolby TrueHD", dts: "DTS", flac: "FLAC", mp3: "MP3", opus: "Opus", vorbis: "Vorbis", alac: "ALAC",
};

export const videoCodecName = (codec: string | null | undefined) =>
  codec ? VIDEO_CODECS[codec.toLowerCase()] ?? codec.toUpperCase() : null;

function channelLayout(channels: number | null | undefined): string {
  if (!channels) return "";
  return channels > 6 ? t("7.1 surround") : channels > 2 ? t("5.1 surround") : channels === 2 ? t("Stereo") : t("Mono");
}

/** The rows under "Media information", best known facts only. */
export function mediaInfoRows(info: PlayerMediaInfo): { label: string; values: string[] }[] {
  const video = join([
    info.width && info.height ? `${info.width} × ${info.height}` : "",
    videoCodecName(info.videoCodec),
    info.videoBitDepth && info.videoBitDepth > 8 && `${info.videoBitDepth}-bit`,
    info.frameRate && `${Number(info.frameRate.toFixed(3))} fps`,
    info.bitrateBps && `${(info.bitrateBps / 1_000_000).toFixed(1)} Mbps`,
  ]);
  const audio = info.audio.map((track, index) => {
    const profile = track.profile ?? "";
    const codec = track.codec?.toLowerCase() ?? "";
    const format = /atmos|joc/i.test(profile) ? "Dolby Atmos" : codec === "dts" && /^dts/i.test(profile) ? profile
      : AUDIO_CODECS[codec] ?? (codec.startsWith("pcm") ? "PCM" : codec.toUpperCase());
    return join([languageName(track.language) ?? track.title ?? t("Track {number}", { number: index + 1 }), format, channelLayout(track.channels)]);
  });
  const subtitles = info.subtitles.map((track, index) => {
    const name = languageName(track.language) ?? track.title ?? t("Subtitles {number}", { number: index + 1 });
    const kind = [track.isForced && t("forced"), track.isSdh && "SDH"].filter(Boolean).join(", ");
    return kind ? `${name} (${kind})` : name;
  });
  return [
    { label: t("Video"), values: video ? [video] : [] },
    { label: t("Audio"), values: [...new Set(audio)] },
    { label: t("Subtitles"), values: subtitles.length ? [[...new Set(subtitles)].join(", ")] : [] },
  ].filter(row => row.values.length > 0);
}

/** Plain words for a failure; the original text stays available under details. */
export function plainPlaybackError(message: string): string {
  if (/as many videos/i.test(message)) return t("Your server is already sending as many videos as it can. Try again when someone finishes.");
  if (/server stopped sending/i.test(message)) return t("Your server stopped sending this video. Check that VOLT is still running.");
  if (/no playable media source|has no sources/i.test(message)) return t("This file isn't on your server right now. It may have been moved, or its drive may be disconnected.");
  if (/did not include playableForWatch/i.test(message)) return t("This title isn't in your library.");
  if (/network|fetch|connect|timeout|timed out|too long|offline|socket|unreachable|interrupted/i.test(message)) return t("The connection to your server dropped.");
  if (/codec|decode|unsupported|format|could not open|MEDIA_ERR|mediaError/i.test(message)) return t("This device couldn't play this file's format.");
  if (/permission|forbidden|401|403|unauthori[sz]ed|not allowed/i.test(message)) return t("Your account can't play this right now.");
  if (/not found|404|missing/i.test(message)) return t("The file couldn't be found on your server.");
  return t("Something went wrong during playback.");
}

export function formatOffset(offsetMs: number): string {
  if (offsetMs === 0) return t("In sync");
  const seconds = (Math.abs(offsetMs) / 1000).toFixed(1);
  return offsetMs > 0 ? t("{seconds} s later", { seconds }) : t("{seconds} s earlier", { seconds });
}

export function formatPlaybackClock(positionMs: number): string {
  const totalSeconds = Math.max(0, Math.floor(positionMs / 1000));
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor(totalSeconds / 60) % 60;
  const seconds = totalSeconds % 60;
  if (hours > 0) {
    return `${hours}:${minutes.toString().padStart(2, "0")}:${seconds
      .toString()
      .padStart(2, "0")}`;
  }
  return `${minutes}:${seconds.toString().padStart(2, "0")}`;
}
