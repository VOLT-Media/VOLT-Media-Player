import { t } from "@volt/web-foundation";
import { useEffect, useState } from "react";
import type { PlayerPlayable, PlayerTitleDetail, VoltRuntimeLike } from "./runtime/module";
import { TitleIdentity } from "./title-preview";

/** Uses the same server-selected, cached logo as the title detail page. */
export function PlayerTitleIdentity({ playable, runtime }: { playable: PlayerPlayable; runtime: VoltRuntimeLike }) {
  const [logoUrl, setLogoUrl] = useState<string | null>(null);
  useEffect(() => {
    let active = true;
    void runtime.loadPlayerTitle(playable.library.slug, playable.titleSlug).then(result => {
      if (active) setLogoUrl((result as { playerTitle?: PlayerTitleDetail }).playerTitle?.metadata?.logoUrl ?? null);
    }).catch(() => { /* Keep the title readable if cached metadata is unavailable. */ });
    return () => { active = false; };
  }, [runtime, playable.library.slug, playable.titleSlug]);
  return <TitleIdentity title={playable.title} logoUrl={logoUrl} />;
}

export { isTelevision } from "./device";

export function episodeCoordinates(playable: PlayerPlayable): string | null {
  if (playable.itemKind !== "EPISODE") return null;
  // The server's playable projection supplies these labels, including season zero.
  const season = playable.subtitle?.match(/Season\s+(\d+)/i)?.[1] ?? playable.seasonSlug?.match(/^season-(\d+)$/i)?.[1];
  const episode = playable.subtitle?.match(/Episode\s+(\d+)/i)?.[1];
  return [season !== undefined ? t("Season {number}", { number: Number(season) }) : null,
    episode !== undefined ? t("Episode {number}", { number: Number(episode) }) : null].filter(Boolean).join(" / ") || playable.subtitle;
}

export function PlayerIcon({ name }: { name: "back" | "volume" | "muted" | "fullscreen" | "restore" | "settings" | "previous" | "next" | "episodes" | "chapters" | "subtitles" | "pip" }) {
  const paths = {
    back: "M20 12H4m7-7-7 7 7 7",
    volume: "M11 4 5 9H2v6h3l6 5ZM15 8a6 6 0 0 1 0 8m3-11a10 10 0 0 1 0 14",
    muted: "M11 4 5 9H2v6h3l6 5Zm5 5 6 6m0-6-6 6",
    fullscreen: "M8 3H3v5m13-5h5v5M3 16v5h5m13-5v5h-5",
    restore: "M3 8h5V3m8 0v5h5M8 21v-5H3m18 0h-5v5",
    settings: "M4 7h16M4 17h16M9 4v6m6 4v6",
    previous: "M6 5v14M19 5.5v13L9 12Z",
    next: "M18 5v14M5 5.5v13L15 12Z",
    episodes: "M3 5h18v10H3ZM7 19h10M10.5 7.8v4.4l3.6-2.2Z",
    chapters: "M4 6h.01M4 12h.01M4 18h.01M9 6h11M9 12h11M9 18h11",
    subtitles: "M3 5h18v14H3ZM7 11h4M14 11h3M7 15h3M13 15h4",
    pip: "M21 11V5H3v14h7M13 13h8v6h-8Z",
  };
  return <svg className="watch-glyph" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d={paths[name]} /></svg>;
}
