import type { PlaybackAudioTrackOption, PlaybackSubtitleTrackOption } from "@volt/web-foundation";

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
    return new Intl.DisplayNames(undefined, { type: "language" }).of(key) ?? key.toUpperCase();
  } catch { return key.toUpperCase(); }
}

export type TrackLabel = { name: string; detail: string };
const join = (parts: (string | null | false | undefined)[]) => parts.filter(Boolean).join(" · ");

/** Language first, then what sets this track apart. */
export function audioLabel(track: PlaybackAudioTrackOption, index: number): TrackLabel {
  const language = languageName(track.language);
  const channels = track.channels ?? 0;
  const layout = channels > 6 ? "7.1 surround" : channels > 2 ? "5.1 surround" : channels === 2 ? "Stereo" : channels === 1 ? "Mono" : "";
  const title = track.title && track.title.toLowerCase() !== language?.toLowerCase() ? track.title : "";
  return { name: language ?? track.title ?? `Track ${index + 1}`, detail: join([language && title, layout, track.codec?.toUpperCase()]) };
}

export function subtitleLabel(track: PlaybackSubtitleTrackOption, index: number): TrackLabel {
  const language = languageName(track.language);
  const title = language && track.title && track.title.toLowerCase() !== language.toLowerCase() ? track.title : "";
  return {
    name: language ?? track.title ?? `Subtitles ${index + 1}`,
    detail: join([
      track.isForced && "Foreign dialogue only", track.isSdh && "For the deaf and hard of hearing", title,
      track.status === "UNAVAILABLE" && "Unavailable",
      track.status !== "UNAVAILABLE" && track.requiresTranscode && "Converts the video",
    ]),
  };
}

/** Plain words for a failure; the original text stays available under details. */
export function plainPlaybackError(message: string): string {
  if (/as many videos/i.test(message)) return "Your server is already sending as many videos as it can. Try again when someone finishes.";
  if (/server stopped sending/i.test(message)) return "Your server stopped sending this video. Check that VOLT is still running.";
  if (/no playable media source|has no sources/i.test(message)) return "This file isn't on your server right now. It may have been moved, or its drive may be disconnected.";
  if (/did not include playableForWatch/i.test(message)) return "This title isn't in your library.";
  if (/network|fetch|connect|timeout|timed out|too long|offline|socket|unreachable|interrupted/i.test(message)) return "The connection to your server dropped.";
  if (/codec|decode|unsupported|format|could not open|MEDIA_ERR|mediaError/i.test(message)) return "This device couldn't play this file's format.";
  if (/permission|forbidden|401|403|unauthori[sz]ed|not allowed/i.test(message)) return "Your account can't play this right now.";
  if (/not found|404|missing/i.test(message)) return "The file couldn't be found on your server.";
  return "Something went wrong during playback.";
}

export function formatOffset(offsetMs: number): string {
  if (offsetMs === 0) return "In sync";
  return `${(Math.abs(offsetMs) / 1000).toFixed(1)} s ${offsetMs > 0 ? "later" : "earlier"}`;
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
