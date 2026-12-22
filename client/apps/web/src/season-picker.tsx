import { episodeWords } from "./server-words";
import { t, plural } from "@volt/web-foundation";
import { useId, useRef } from "react";
import type { PlayerSeasonSummary } from "./runtime/module";
import { BrowseArtwork, ShelfRail } from "./browse";
import "./season-picker.css";

/** Season records currently share the locally cached series poster. */
export function SeasonPicker({ seasons, selectedSlug, posterUrl, onSelect, panelId }: {
  seasons: PlayerSeasonSummary[]; selectedSlug: string; posterUrl?: string | null;
  onSelect: (slug: string) => void; panelId: string;
}) {
  const id = useId();
  const buttons = useRef(new Map<string, HTMLButtonElement>());
  return <ShelfRail label={t("Seasons")} className="season-picker" role="tablist">
    {seasons.map((season, index) => <button key={season.seasonSlug} type="button"
      ref={node => { if (node) buttons.current.set(season.seasonSlug, node); else buttons.current.delete(season.seasonSlug); }}
      className="season-poster" role="tab" id={`${id}-${season.seasonSlug}`}
      aria-label={`${episodeWords(season.title)}, ${plural(season.episodeCount, "{count} episode", "{count} episodes")}`}
      aria-selected={selectedSlug === season.seasonSlug} aria-controls={panelId}
      tabIndex={selectedSlug === season.seasonSlug || (!selectedSlug && index === 0) ? 0 : -1}
      onClick={() => onSelect(season.seasonSlug)}
      onFocus={event => event.currentTarget.scrollIntoView?.({ block: "nearest", inline: "nearest" })}
      onKeyDown={event => {
        const next = event.key === "ArrowRight" ? (index + 1) % seasons.length
          : event.key === "ArrowLeft" ? (index + seasons.length - 1) % seasons.length
          : event.key === "Home" ? 0 : event.key === "End" ? seasons.length - 1 : null;
        if (next == null) return;
        event.preventDefault();
        onSelect(seasons[next].seasonSlug);
        buttons.current.get(seasons[next].seasonSlug)?.focus({ preventScroll: true });
      }}>
      <span className="season-poster-image"><BrowseArtwork url={posterUrl} title={season.title} />
        <span className="season-number" aria-hidden="true">{season.seasonNumber === 0 ? t("Specials") : season.seasonNumber}</span>
      </span>
      <strong>{episodeWords(season.title)}</strong><small>{plural(season.episodeCount, "{count} episode", "{count} episodes")}</small>
    </button>)}
  </ShelfRail>;
}

export function EpisodeSkeleton() {
  return <div className="episode-skeleton" role="status" aria-label={t("Loading episodes")}>
    <span className="sr-only">{t("Loading episodes")}</span>
    {[0, 1, 2, 3].map(index => <div className="episode-skeleton-card" aria-hidden="true" key={index}><div /><span /><small /></div>)}
  </div>;
}
