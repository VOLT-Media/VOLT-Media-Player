import { t } from "@volt/web-foundation";
import type { PlayerNextUpEntry, PlayerSeasonDetail, PlayerTitleDetail } from "./runtime/module";

type LabelContext = {
  entry?: PlayerNextUpEntry | null;
  title?: Pick<PlayerTitleDetail, "resumeEntry" | "nextUpEntry"> & Partial<Pick<PlayerTitleDetail, "seasons">> | null;
  season?: PlayerSeasonDetail | null;
  fallback?: string;
};

export function episodePlayLabel(playableRef: string | null | undefined, {
  entry, title, season, fallback = t("Play"),
}: LabelContext = {}): string {
  if (!playableRef?.startsWith("episode:")) return fallback;
  const episode = season?.episodes.find(item => item.playableRef === playableRef);
  if (season && episode) return numberedPlayLabel(season.seasonNumber, episode.episodeNumber, fallback);
  const target = [entry, title?.resumeEntry, title?.nextUpEntry].find(item => item?.playableRef === playableRef);
  if (!target) return fallback;
  const subtitle = target.subtitle ?? "";
  const seasonNumber = title?.seasons?.find(item => item.seasonSlug === target.seasonSlug)?.seasonNumber
    ?? subtitle.match(/\bSeason\s+(\d+)\b/i)?.[1] ?? target.seasonSlug?.match(/^season-(\d+)$/i)?.[1];
  const episodeNumber = subtitle.match(/\bEpisode\s+(\d+)\b/i)?.[1];
  return numberedPlayLabel(Number(seasonNumber), Number(episodeNumber), fallback);
}

export function numberedPlayLabel(season: number, episode: number, fallback = t("Play")): string {
  return Number.isSafeInteger(season) && season >= 0 && Number.isSafeInteger(episode) && episode >= 0
    ? t("Play S{season} EP{episode}", { season, episode }) : fallback;
}
