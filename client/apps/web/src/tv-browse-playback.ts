import { browserUuid, type PlayerEpisodeEntry, type PlayerPlayable, type PlayerSeasonDetail, type PlayerTitleCard, type PlayerTitleDetail } from "@volt/web-foundation";
import type { VoltRuntimeLike } from "./runtime/module";

type TitlePlayback = Pick<PlayerTitleCard, "playableRef" | "resumeEntry" | "nextUpEntry" | "bookmark">;

export function titlePlayback(title: TitlePlayback | null | undefined) {
  if (title?.resumeEntry?.resumable) return { ref: title.resumeEntry.playableRef, resume: true };
  if (title?.playableRef && title.bookmark?.resumable) return { ref: title.playableRef, resume: true };
  const ref = title?.nextUpEntry?.playableRef ?? title?.playableRef;
  return ref ? { ref, resume: false } : null;
}

export async function resolveTitlePlayback(runtime: VoltRuntimeLike, librarySlug: string, titleSlug: string, detail?: PlayerTitleDetail | null) {
  const title = detail ?? (await runtime.loadPlayerTitle(librarySlug, titleSlug) as { playerTitle?: PlayerTitleDetail }).playerTitle;
  const playable = titlePlayback(title);
  if (playable || title?.kind !== "SERIES") return playable;
  const seasons = [...(title.seasons ?? [])].sort((a, b) => Number(a.seasonNumber === 0) - Number(b.seasonNumber === 0) || a.seasonNumber - b.seasonNumber);
  for (const season of seasons) {
    if (!season.episodeCount) continue;
    const { playerSeason } = await runtime.loadPlayerSeason(librarySlug, titleSlug, season.seasonSlug) as { playerSeason?: PlayerSeasonDetail };
    const episode = playerSeason?.episodes.find(entry => entry.playableRef);
    if (episode) return { ref: episode.playableRef, resume: !!episode.bookmark?.resumable };
  }
  return null;
}

export async function episodePlayback(runtime: VoltRuntimeLike, episode: PlayerEpisodeEntry) {
  if (episode.bookmark?.resumable) return { ref: episode.playableRef, resume: true };
  if (episode.userData?.played) {
    const { playableForWatch } = await runtime.loadPlayableForWatch(episode.playableRef) as { playableForWatch?: PlayerPlayable };
    const next = playableForWatch?.nextUpEntry?.playableRef ?? playableForWatch?.nextPlayableRef ?? playableForWatch?.nextPlayable?.playableRef;
    if (next) return { ref: next, resume: false };
  }
  return { ref: episode.playableRef, resume: false };
}

export function televisionWatchState(resume: boolean) {
  return { autostart: true, startMode: resume ? "resume" : "beginning", launchToken: browserUuid() } as const;
}
