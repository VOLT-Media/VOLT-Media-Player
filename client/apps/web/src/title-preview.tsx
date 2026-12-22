import { episodeWords } from "./server-words";
import { FollowButton } from "./notifications/follow-button";
import { CastShelf, CrewFacts, useTitleCredits } from "./people";
import { AddToButton } from "./saved-lists";
import { episodeItemRef, RatingButton, WatchedButton, WatchedMark } from "./title-actions";
import { DownloadButton } from "./download-button";
import { isTelevision, isTelevisionBackKey } from "./device";
import { TrailerButton } from "./trailer";
import { TitleVersions, useTitleVersions, type PlayableVersion } from "./title-versions";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { formatRuntime, playerTitleRoute, playerSeasonRoute, type PlayerTitleCard, t, plural } from "@volt/web-foundation";
import type { PlayerSeasonDetail, PlayerTitleDetail, VoltRuntimeLike } from "./runtime/module";
import { episodePlayLabel, numberedPlayLabel } from "./episode-label";
import { BrowseArtwork, BrowseShelf, BrowseTitle, ShelfRail } from "./browse";
import { RecommendationShelf, reportInteraction } from "./recommendations";
import { EpisodeSkeleton, SeasonPicker } from "./season-picker";
import { episodePlayback, titlePlayback } from "./tv-browse-playback";
import { useBrowseState } from "./browse-history";
import { mediaInfoRows } from "./player/labels";

/** Facts about the file that plays: the picked version, or else the one the title lists. */
function MediaInformation({ detail, version }: { detail: PlayerTitleDetail; version?: PlayableVersion }) {
  const features = version?.mediaFeatures ?? detail.mediaFeatures ?? [];
  const info = version?.mediaInfo ?? detail.metadata?.mediaInfo;
  const rows = info ? mediaInfoRows(info) : [];
  if (!features.length && !rows.length) return null;
  return <aside className="detail-formats"><h3>{t("Media information")}</h3>
    {features.length ? <ul>{features.map(feature => <li key={feature}>{feature}</li>)}</ul> : null}
    {rows.length ? <dl>{rows.map(row => <div key={row.label}><dt>{row.label}</dt>{row.values.map(value => <dd key={value}>{value}</dd>)}</div>)}</dl> : null}
    {rows.length && detail.kind === "SERIES" ? <small>{t("From the first episode. Others may differ.")}</small> : null}
  </aside>;
}

export type BrowseSelection = { item: PlayerTitleCard; librarySlug: string };

/** Insert after the selected visual row, including after a responsive resize. */
export function InlineTitleGrid({ cards, anchorIndex, preview, className = "catalog-grid", region }: {
  cards: ReactNode[]; anchorIndex: number; preview: ReactNode; className?: string; region?: string;
}) {
  const container = useRef<HTMLDivElement>(null);
  const [columns, setColumns] = useState(1);
  useEffect(() => {
    const node = container.current;
    if (!node) return;
    const measure = () => {
      const tracks = getComputedStyle(node).gridTemplateColumns;
      setColumns(tracks && tracks !== "none" ? tracks.split(/\s+/).length : 1);
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, []);
  const insertAfter = Math.min(cards.length - 1, (Math.floor(anchorIndex / columns) + 1) * columns - 1);
  return <div ref={container} className={`${className} expandable-grid`} data-browse-region={region}>{cards.flatMap((card, index) =>
    index === insertAfter && preview ? [card, <div className="grid-preview" key="preview">{preview}</div>] : [card])}</div>;
}

export function ExpandableTitles({ items, librarySlug, catalogue, runtime, onPlay, title, grid = false, portrait = false, video = false, externalHeading = false }: {
  items: PlayerTitleCard[]; librarySlug: string; catalogue?: BrowseSelection[];
  runtime: VoltRuntimeLike; onPlay: (playableRef: string, resume: boolean) => void;
  title: string; grid?: boolean; portrait?: boolean; video?: boolean; externalHeading?: boolean;
}) {
  const [selected, setSelected] = useState<BrowseSelection | null>(null);
  const [anchorIndex, setAnchorIndex] = useState(0);
  const trigger = useRef<HTMLElement | null>(null);
  const entries = catalogue ?? items.map((item) => ({ item, librarySlug }));
  const preview = selected ? <TitlePreview key={selected.item.titleRef} selected={selected} catalogue={entries} runtime={runtime}
    onSelect={setSelected} onPlay={onPlay} onClose={() => { setSelected(null); trigger.current?.focus(); }} /> : null;
  const cards = items.map((item, index) => <BrowseTitle key={item.titleRef} item={item} librarySlug={librarySlug}
    runtime={runtime} onPlay={onPlay}
    selected={selected?.item.titleRef === item.titleRef} portrait={portrait}
    onSelect={(element) => {
      trigger.current = element; setAnchorIndex(index);
      setSelected((previous) => previous?.item.titleRef === item.titleRef ? null : { item, librarySlug });
    }} />);
  if (!grid) return <div className="expandable-shelf">{externalHeading
    ? <ShelfRail label={title}>{cards}</ShelfRail>
    : <BrowseShelf title={title}>{cards}</BrowseShelf>}{preview}</div>;
  return <InlineTitleGrid cards={cards} anchorIndex={anchorIndex} preview={preview} region={title}
    className={video ? "library-video-grid" : portrait ? "mobile-poster-grid" : "catalog-grid"} />;
}

export type RichTitle = PlayerTitleDetail & { trailerUrl?: string | null };

export function TitleIdentity({ title, logoUrl }: { title: string; logoUrl?: string | null }) {
  const [failed, setFailed] = useState<string | null>(null);
  return logoUrl && logoUrl !== failed ? <><img className="title-logo" src={logoUrl} alt="" onError={() => setFailed(logoUrl)} /><span className="sr-only">{title}</span></> : <>{title}</>;
}

export function TitleFacts({ detail, fallback, showFormats = true, formats = detail?.mediaFeatures, durationMs }: { detail: RichTitle | null; fallback: Pick<PlayerTitleCard, "subtitle" | "runtimeMs"> & Partial<Pick<PlayerTitleCard, "kind">>; showFormats?: boolean; formats?: string[]; durationMs?: number | null }) {
  const metadata = detail?.metadata;
  const subtitle = detail?.subtitle ?? fallback.subtitle;
  const subtitleIsYear = /^\d{4}$/.test(subtitle ?? "");
  const year = metadata?.year ?? (subtitleIsYear ? subtitle : null);
  const channel = (detail?.kind ?? fallback.kind) === "MOVIE" && !subtitleIsYear ? subtitle : null;
  const rating = metadata?.combinedRating;
  const runtime = durationMs ?? detail?.runtimeMs ?? fallback.runtimeMs;
  const providers = metadata?.ratings ?? [];
  const features = ["4K", "1080p", "720p", "SD", "HDR", "Dolby Atmos", "Dolby Vision"].filter(feature => formats?.includes(feature));
  return <div className="preview-facts" aria-label={t("Title information")}>
    {year ? <span>{year}</span> : null}
    {channel ? <span>{channel}</span> : null}
    {rating != null && Number.isFinite(rating) ? <span className="combined-rating" title={providers.map(provider => `${provider.source}: ${provider.normalized.toFixed(1)}/10`).join(" · ")}
      aria-label={providers.length
        ? plural(providers.length, "Combined rating {rating} out of 10 from {count} provider", "Combined rating {rating} out of 10 from {count} providers", { rating: rating.toFixed(1) })
        : t("Combined rating {rating} out of 10", { rating: rating.toFixed(1) })}><span aria-hidden="true">★</span> {rating.toFixed(1)}<small>/10</small></span> : null}
    {metadata?.officialRating ? <span className="format-badge age-rating" aria-label={t("Age rating {rating}", { rating: metadata.officialRating })}>{metadata.officialRating}</span> : null}
    {runtime ? <span className="tech-value">{formatRuntime(runtime)}</span> : null}
    {showFormats && features.map(feature => <span className="format-badge" key={feature}>{feature}</span>)}
  </div>;
}

export function TitlePreview({ selected, catalogue, runtime, onClose, onSelect, onPlay, initialDetail, fullPage = false, playActions }: {
  selected: BrowseSelection; catalogue: BrowseSelection[]; runtime: VoltRuntimeLike;
  onClose: () => void; onSelect: (selection: BrowseSelection) => void;
  onPlay: (playableRef: string, resume: boolean) => void;
  initialDetail?: RichTitle; fullPage?: boolean; playActions?: ReactNode;
}) {
  const [detail, setDetail] = useState<RichTitle | null>(initialDetail ?? null);
  const [season, setSeason] = useState<PlayerSeasonDetail | null>(null);
  const [seasonSlug, setSeasonSlug] = useBrowseState(`season:${selected.item.titleRef}`, "");
  const [seasonError, setSeasonError] = useState<string | null>(null);
  const [seasonRetry, setSeasonRetry] = useState(0);
  const seasonCache = useRef(new Map<string, PlayerSeasonDetail>());
  const episodePanelId = useId();
  const [favorite, setFavorite] = useState(selected.item.userData?.isFavorite ?? false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useBrowseState(`title-tab:${selected.item.titleRef}`, selected.item.kind === "SERIES" ? "episodes" : "related");
  const heading = useRef<HTMLHeadingElement>(null);
  const panel = useRef<HTMLElement>(null);
  const [revision, setRevision] = useState(0);
  const opened = useRef<string | null>(null);
  const episodeRequest = useRef(false);
  useEffect(() => () => { episodeRequest.current = false; }, []);
  const television = isTelevision(navigator.userAgent);
  useEffect(() => {
    if (opened.current === selected.item.titleRef) return;
    opened.current = selected.item.titleRef;
    reportInteraction(runtime, { kind: "open", itemRef: selected.item.titleRef, surface: "title_details" });
  }, [runtime, selected.item.titleRef]);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const listener = runtime.subscribe(event => {
      if (event.kind !== "data_invalidated") return;
      clearTimeout(timer);
      timer = setTimeout(() => setRevision(value => value + 1), 200);
    });
    return () => { clearTimeout(timer); runtime.unsubscribe(listener); };
  }, [runtime]);


  // Play first on TV: once the title loads, focus moves from the heading to Play or Resume.
  useEffect(() => {
    if (!detail || !isTelevision(navigator.userAgent)) return;
    const active = document.activeElement;
    if (active === heading.current || active === document.body || active?.id === "browse-content") {
      panel.current?.querySelector<HTMLElement>(".primary-button:not([disabled])")?.focus({ preventScroll: true });
    }
  }, [detail]);

  useEffect(() => {
    if (!fullPage && !television) {
      heading.current?.focus({ preventScroll: true });
      panel.current?.scrollIntoView?.({ block: "start", behavior: "auto" });
    }
  }, [fullPage, selected.item.titleRef, television]);

  useEffect(() => {
    let active = true;
    setError(null);
    void (initialDetail && revision === 0 ? Promise.resolve({ playerTitle: initialDetail }) : runtime.loadPlayerTitle(selected.librarySlug, selected.item.titleSlug)).then((result) => {
      if (!active) return;
      const value = (result as { playerTitle?: RichTitle }).playerTitle;
      if (!value) throw new Error(t("This title is no longer available."));
      setDetail(value); setFavorite(value.userData?.isFavorite ?? false);
      setSeasonSlug(current => value.seasons.some(season => season.seasonSlug === current) ? current :
        (value.seasons.find(season => season.seasonSlug === (value.resumeEntry?.seasonSlug ?? value.nextUpEntry?.seasonSlug)) ??
          value.seasons.find(season => season.seasonNumber > 0) ?? value.seasons[0])?.seasonSlug ?? "");
    }).catch((reason) => { if (active) setError(String(reason)); });
    return () => { active = false; };
  }, [runtime, selected.item.titleRef, selected.librarySlug, initialDetail, fullPage, revision]);

  useEffect(() => { seasonCache.current.clear(); }, [runtime, selected.item.titleRef, revision]);

  useEffect(() => {
    if (!seasonSlug) return;
    let active = true;
    setSeasonError(null);
    const cached = seasonCache.current.get(seasonSlug);
    // A refresh keeps the episodes on screen, so a focused episode or button stays put.
    setSeason(current => cached ?? (current?.seasonSlug === seasonSlug ? current : null));
    if (cached) return;
    void runtime.loadPlayerSeason(selected.librarySlug, selected.item.titleSlug, seasonSlug)
      .then((result) => {
        if (!active) return;
        const value = (result as { playerSeason?: PlayerSeasonDetail }).playerSeason;
        if (!value) throw new Error(t("This season is no longer available."));
        if (seasonCache.current.size >= 8) seasonCache.current.delete(seasonCache.current.keys().next().value!);
        seasonCache.current.set(seasonSlug, value);
        setSeason(value);
      })
      .catch((reason) => { if (active) setSeasonError(String(reason)); });
    return () => { active = false; };
  }, [runtime, selected.librarySlug, selected.item.titleSlug, seasonSlug, revision, seasonRetry]);
  const credits = useTitleCredits(runtime, selected.item.titleRef, fullPage);
  const versions = useTitleVersions(runtime, fullPage && detail?.kind === "MOVIE" ? detail.playableRef : null, revision);
  const formats = versions.selected?.mediaFeatures ?? detail?.mediaFeatures;
  const visibleSeason = season?.seasonSlug === seasonSlug ? season : null;

  const title = detail ?? selected.item;

  const defaultPlayback = television ? titlePlayback(title) : null;
  const playable = defaultPlayback?.ref ?? detail?.resumeEntry?.playableRef ?? detail?.playableRef ??
    detail?.nextUpEntry?.playableRef ?? visibleSeason?.episodes[0]?.playableRef ?? selected.item.playableRef;
  const resumable = defaultPlayback?.resume ?? (detail ? !!detail.resumeEntry || !!detail.bookmark?.resumable :
    !!selected.item.resumeEntry || !!selected.item.bookmark?.resumable);
  const genres = detail?.metadata?.genres ?? [];

  useEffect(() => {
    if (!television || !panel.current || panel.current.closest("[data-restoring-focus]")) return;
    const current = document.activeElement;
    if (fullPage && current !== document.body && current?.id !== "browse-content" && current !== heading.current) return;
    if (!fullPage && current && panel.current.contains(current) && current !== heading.current) return;
    const play = panel.current.querySelector<HTMLElement>(".preview-actions .primary-button:not(:disabled)");
    (play ?? heading.current)?.focus({preventScroll:true});
  }, [fullPage, selected.item.titleRef, television, playable]);

  async function playEpisode(episode: PlayerSeasonDetail["episodes"][number]) {
    if (!television || !episode.userData?.played || episode.bookmark?.resumable) {
      onPlay(episode.playableRef, !!episode.bookmark?.resumable);
      return;
    }
    if (episodeRequest.current) return;
    episodeRequest.current = true;
    try {
      const playback = await episodePlayback(runtime, episode);
      if (episodeRequest.current) onPlay(playback.ref, playback.resume);
    } catch { if (episodeRequest.current) setError(t("Playback couldn’t start. Try again.")); }
    finally { episodeRequest.current = false; }
  }

  async function toggleList() {
    setSaving(true); setError(null);
    try {
      const result = await runtime.setUserItemFavorite(selected.item.titleRef, !favorite);
      setFavorite(result.setUserItemFavorite.isFavorite);
    } catch (reason) { setError(String(reason)); }
    finally { setSaving(false); }
  }

  // Escape closes an open preview from anywhere on the page, not only from inside it.
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    if (fullPage || television) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || document.querySelector("dialog[open],[role=dialog][aria-modal=true]")) return;
      event.preventDefault();
      close.current();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [fullPage, television]);

  const Heading = fullPage ? "h1" : "h2";
  return <section ref={panel} className={`title-preview${fullPage ? " title-page" : ""}`} aria-label={t("{title} details", { title: title.title })}
    onKeyDown={(event) => {
      if (television ? !fullPage && isTelevisionBackKey(event) : event.key === "Escape") {
        event.preventDefault(); event.stopPropagation(); onClose();
      }
    }}>
    <div className="preview-hero">
      <BrowseArtwork url={detail?.backdropUrl ?? selected.item.backdropUrl ?? title.posterUrl} title={title.title} eager />
      {!fullPage ? <><div className="preview-grip" aria-hidden="true" />
      <button className="preview-close" aria-label={t("Close title details")} onClick={onClose}>×</button></> : null}
      {fullPage && title.posterUrl && <div className="detail-cover"><BrowseArtwork url={title.posterUrl} title={title.title} eager /></div>}
      <div className="preview-copy">
        <Heading ref={heading} tabIndex={-1}><TitleIdentity title={title.title} logoUrl={detail?.metadata?.logoUrl} /></Heading>
        <TitleFacts detail={detail} fallback={selected.item} showFormats={!television} formats={formats} durationMs={versions.selected?.durationMs} />
        <p className="preview-summary">{title.summary ?? t("Open this title to explore what’s available in your library.")}</p>
        <div className="preview-actions">
          {playActions ?? <button className="primary-button" disabled={!playable} onClick={() => playable && onPlay(playable, resumable)}><span aria-hidden="true">▶</span> {resumable ? t("Resume") : episodePlayLabel(playable, {title, season: visibleSeason})}</button>}
          <TrailerButton runtime={runtime} titleRef={selected.item.titleRef} title={title.title} />
          <button className="secondary-button" disabled={saving || !detail} aria-pressed={favorite} onClick={() => void toggleList()}><span aria-hidden="true">{favorite ? "✓" : "+"}</span> {saving ? t("Saving…") : t("My List")}</button>
          {detail ? <WatchedButton runtime={runtime} itemRefs={[detail.titleRef]} played={!!detail.userData?.played} subject={title.title} /> : null}
          {detail?.kind === "MOVIE" ? <DownloadButton runtime={runtime} itemRefs={[detail.titleRef]} subject={title.title} posterUrl={title.posterUrl ?? detail.backdropUrl} /> : null}
          {detail && fullPage ? <RatingButton runtime={runtime} itemRef={detail.titleRef} rating={detail.userData?.personalRating} title={title.title} /> : null}
          {detail && fullPage ? <FollowButton runtime={runtime} titleRef={detail.titleRef} title={title.title} /> : null}
          {detail && fullPage ? <AddToButton runtime={runtime} itemRef={detail.titleRef} title={title.title} /> : null}
        </div>
        {genres.length ? <div className="preview-genres">{genres.map((genre) => <span key={genre}>{genre}</span>)}</div> : null}
        {error ? <p className="error-card" role="alert">{error}</p> : null}
      </div>
    </div>
    <TitleVersions {...versions} title={title.title} />
    <div className="preview-tabs" aria-label={t("Title sections")}>
      {title.kind === "SERIES" ? <button aria-pressed={tab === "episodes"} onClick={() => setTab("episodes")}>{t("Episodes")}</button> : null}
      <button aria-pressed={tab === "related"} onClick={() => setTab("related")}>{t("More Like This")}</button>
      <button aria-pressed={tab === "details"} onClick={() => setTab("details")}>{t("Details")}</button>
    </div>
    <div className="preview-body">
      {tab === "episodes" ? <div className="preview-episodes">
        {detail?.seasons.length ? <SeasonPicker seasons={detail.seasons} selectedSlug={seasonSlug}
          posterUrl={detail.posterUrl} panelId={episodePanelId} onSelect={setSeasonSlug} /> : null}
        <div id={episodePanelId} role="tabpanel" aria-label={t("{season} episodes", { season: episodeWords(visibleSeason?.seasonTitle ?? detail?.seasons.find(entry => entry.seasonSlug === seasonSlug)?.title) || t("Season") })}
          className="season-episode-status" aria-busy={!visibleSeason && !seasonError && !!seasonSlug}>
          <div className="shelf-heading"><h3>{episodeWords(visibleSeason?.seasonTitle) || t("Episodes")}</h3>
            {fullPage && seasonSlug ? <Link className="season-link" to={playerSeasonRoute(selected.librarySlug, selected.item.titleSlug, seasonSlug)}>{t("Open season")}</Link> : null}
            {fullPage && visibleSeason?.episodes.length ? <WatchedButton key={visibleSeason.seasonSlug} runtime={runtime} whole="season"
              itemRefs={visibleSeason.episodes.map(episodeItemRef)} played={visibleSeason.episodes.every(episode => episode.userData?.played)} subject={episodeWords(visibleSeason.seasonTitle)} /> : null}
            {visibleSeason?.episodes.length ? <DownloadButton key={`download:${visibleSeason.seasonSlug}`} runtime={runtime} whole="season"
              itemRefs={visibleSeason.episodes.map(episodeItemRef)} subject={`${title.title}, ${episodeWords(visibleSeason.seasonTitle)}`} posterUrl={title.posterUrl} /> : null}
          </div>
          {seasonError ? <div role="alert"><p>{t("Couldn’t load these episodes.")}</p><button className="secondary-button" onClick={() => setSeasonRetry(value => value + 1)}>{t("Try again")}</button></div> :
          visibleSeason ? visibleSeason.episodes.length ? <ShelfRail label={t("Episodes")} className="preview-related-rail" key={seasonSlug}>{visibleSeason.episodes.map((episode) => <div className="episode-row" key={episode.episodeId}><button className="episode-preview" data-browse-item={episode.playableRef} aria-current={episode.playableRef === (detail?.resumeEntry?.playableRef ?? detail?.nextUpEntry?.playableRef) ? "true" : undefined} aria-label={`${episode.bookmark?.resumable ? t("Resume") : television && episode.userData?.played ? t("Play next after") : numberedPlayLabel(visibleSeason.seasonNumber, episode.episodeNumber)} — ${episode.title}`} onClick={() => void playEpisode(episode)}>
            <BrowseArtwork title={episode.title} url={episode.imageUrl} />
            {!fullPage && episode.userData?.played ? <WatchedMark /> : null}
            <span><strong>{episode.episodeNumber}. {episode.title}</strong>{fullPage && episode.summary && <span className="episode-summary">{episode.summary}</span>}<small className="tech-value">{episode.runtimeMs ? formatRuntime(episode.runtimeMs) : ""}</small></span>
          </button>{fullPage ? <div className="episode-row-actions"><WatchedButton compact runtime={runtime} itemRefs={[episodeItemRef(episode)]} played={!!episode.userData?.played} subject={episode.title} />
            <DownloadButton compact runtime={runtime} itemRefs={[episodeItemRef(episode)]} subject={episode.title} posterUrl={title.posterUrl} /></div> : null}</div>)}</ShelfRail> : <p>{t("No episodes are available in this season yet.")}</p> :
            detail?.seasons.length === 0 ? <p>{t("No episodes are available yet.")}</p> : <EpisodeSkeleton />}
        </div>
      </div> : null}
      {fullPage && (!television || tab === "details") && detail ? <MediaInformation detail={detail} version={versions.selected} /> : null}
      {fullPage ? <CastShelf credits={credits} /> : null}
      {tab !== "details" ? <RecommendationShelf portraitOnPhone runtime={runtime} surface="because_you_watched" anchorRef={selected.item.titleRef} onSelect={onSelect} /> : <div className="preview-detail-copy"><h3>{t("About {title}", { title: title.title })}</h3><p className="preview-summary">{title.summary ?? t("A synopsis is not available yet.")}</p>
        {fullPage ? <dl className="title-facts"><dt>{t("Library")}</dt><dd>{detail?.library.name}</dd><dt>{t("Type")}</dt><dd>{title.kind === "SERIES" ? t("Series") : t("Movie")}</dd>
          {title.subtitle ? <><dt>{title.kind === "MOVIE" && !/^\d{4}$/.test(title.subtitle) ? t("Channel") : t("Released")}</dt><dd>{title.subtitle}</dd></> : null}
          {genres.length ? <><dt>{t("Genres")}</dt><dd>{genres.join(" · ")}</dd></> : null}<CrewFacts credits={credits} /></dl> : <Link to={playerTitleRoute(selected.librarySlug, selected.item.titleSlug)}>{`${t("Open full title details")} →`}</Link>}
      </div>}
    </div>
  </section>;
}
