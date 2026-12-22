import { useBrowseState } from "./browse-history";
import { useEffect, useMemo, useState, type ReactNode, type RefObject } from "react";
import { resolveBrowserEndpoint, type LibraryExternalVideo, type PlayerLibraryPage, type PlayerTitleCard, t, plural } from "@volt/web-foundation";
import { BrowseArtwork } from "./browse";
import { InfiniteLoader } from "./library-extras";
import {
  DEFAULT_LOOKUP, DEFAULT_VIEW, FILM_SORTS, RATINGS, RESOLUTIONS, TITLE_SORTS, UPLOAD_SORTS,
  applyView, cardAuthor, savedView, saveView, yearChoices, type LibraryIndexEntry, type LibraryLookup, type LibraryView,
} from "./library-view";
import { ExpandableTitles } from "./title-preview";
import { SubscriptionsRow, subscriptionsFrom } from "./subscriptions-row";
import { BrowserTransportAdapter } from "./runtime/adapters";
import type { VoltRuntimeLike } from "./runtime/module";

const BATCH = 60;
const INDEX_QUERY = `query LibraryIndex($slug: String!) { playerLibraryIndex(slug: $slug) {
  titleRef title sortTitle subtitle posterUrl year releaseDate addedAtMs rating runtimeMs resolution genres played } }`;
const LETTERS = Array.from("ABCDEFGHIJKLMNOPQRSTUVWXYZ");

/** Every title's facts. Asked for directly: the runtime runs its calls one at a time, and opening a title must not wait for this. */
function useLibraryIndex(runtime: VoltRuntimeLike, slug: string, revision: number) {
  const [index, setIndex] = useState<LibraryIndexEntry[] | null>(null);
  const [failed, setFailed] = useState(false);
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        const answer = await new BrowserTransportAdapter(resolveBrowserEndpoint()).execute({
          query: INDEX_QUERY, variables: { slug }, access_token: runtime.authSnapshot().access_token,
        }) as { data?: { playerLibraryIndex?: LibraryIndexEntry[] | null }; errors?: unknown[] };
        if (!answer.data || answer.errors?.length) throw new Error(t("The library could not be read."));
        if (active) { setIndex(answer.data.playerLibraryIndex ?? []); setFailed(false); }
      } catch { if (active) setFailed(true); }
    })();
    return () => { active = false; };
  }, [runtime, slug, revision, retry]);
  // An older list still sorts and filters, so a failed refresh goes unmentioned.
  return { index, failed: failed && !index, retry: () => { setFailed(false); setRetry(count => count + 1); } };
}

/** Cards for `refs`, taken from the page where it has them and fetched where it does not. */
function useTitleCards(runtime: VoltRuntimeLike, slug: string, refs: string[], loaded: PlayerTitleCard[], revision: number) {
  const [fetched, setFetched] = useState(() => new Map<string, { card: PlayerTitleCard | null; revision: number }>());
  const [failed, setFailed] = useState(false);
  const [retry, setRetry] = useState(0);
  const onPage = useMemo(() => new Map(loaded.map(card => [card.titleRef, card])), [loaded]);
  const wanted = refs.filter(ref => !onPage.has(ref) && fetched.get(ref)?.revision !== revision).slice(0, BATCH);
  const request = wanted.join(" ");
  useEffect(() => {
    if (!request) return;
    let active = true;
    const batch = request.split(" ");
    setFailed(false);
    void runtime.loadPlayerLibraryTitles(slug, batch).then(data => {
      if (!active) return;
      const cards = new Map(data.playerLibraryTitles?.map(card => [card.titleRef, card]));
      setFetched(previous => {
        const next = new Map(previous);
        // A title that has gone meanwhile is remembered as missing, not asked for again.
        for (const ref of batch) next.set(ref, { card: cards.get(ref) ?? null, revision });
        return next;
      });
    }).catch(() => { if (active) setFailed(true); });
    return () => { active = false; };
  }, [runtime, slug, request, revision, retry]);
  return {
    cards: refs.flatMap(ref => onPage.get(ref) ?? fetched.get(ref)?.card ?? []),
    loading: refs.some(ref => !onPage.has(ref) && !fetched.has(ref)),
    failed, retry: () => setRetry(count => count + 1),
  };
}

export function LibraryVideoLinks({ videos }: { videos: LibraryExternalVideo[] }) {
  return <section className="youtube-library" aria-labelledby="youtube-library-title">
    <h2 id="youtube-library-title">{t("YouTube videos")}</h2>
    <ul className="library-video-grid">
      {videos.map((video) => <li key={video.id}>
        <a className="browse-title" href={video.url} target="_blank" rel="noreferrer"
          aria-label={t("{title} (opens on YouTube)", { title: video.title })}>
          <BrowseArtwork url={video.thumbnailUrl} title={video.title} />
          <div className="browse-caption">
            <strong>{video.title}</strong>
            <span>{video.channel ? `${video.channel} · YouTube ↗` : "YouTube ↗"}</span>
          </div>
        </a>
      </li>)}
    </ul>
  </section>;
}

function Choice({ label, value, onChange, className, children }: {
  label: string; value: string; onChange: (value: string) => void; className?: string; children: ReactNode;
}) {
  return <label className={className}><span>{label}</span> <select value={value} onChange={event => onChange(event.target.value)}>{children}</select></label>;
}

/** Options for what the library has, plus the current choice in case nothing has it any more. */
function options(values: string[], chosen: string) {
  return (chosen && !values.includes(chosen) ? [chosen, ...values] : values).map(value => <option key={value}>{value}</option>);
}

/** Sorting, filters and the title grid of one library. The choices are remembered for each person and library. */
export function LibraryBrowser({ page, runtime, revision, scope, onPlay, onFiltering }: {
  page: PlayerLibraryPage; runtime: VoltRuntimeLike; revision: number; scope: RefObject<HTMLElement | null>;
  onPlay: (ref: string, resume: boolean) => void; onFiltering: (active: boolean) => void;
}) {
  const { library } = page;
  const remembered = useMemo(() => savedView(runtime, library.id), [runtime, library.id]);
  const [view, setView] = useBrowseState<LibraryView>("library:view:" + library.slug, remembered);
  const [lookup, setLookup] = useBrowseState<LibraryLookup>("library:lookup:" + library.slug, DEFAULT_LOOKUP);
  const [limit, setLimit] = useBrowseState("library:limit:" + library.slug, BATCH);
  const { index, failed, retry } = useLibraryIndex(runtime, library.slug, revision);
  const filtering = JSON.stringify([view, lookup]) !== JSON.stringify([DEFAULT_VIEW, DEFAULT_LOOKUP]);
  // Without the index the plain library is still there to browse.
  const arranged = filtering && !failed;
  useEffect(() => { onFiltering(arranged); }, [arranged, onFiltering]);

  const choose = (change: Partial<LibraryView>) => {
    const next = { ...view, ...change };
    setView(next); setLimit(BATCH); saveView(runtime, library.id, next);
  };
  const look = (change: Partial<LibraryLookup>) => { setLookup({ ...lookup, ...change }); setLimit(BATCH); };

  const found = useMemo(() => arranged && index ? applyView(index, view, lookup) : null, [arranged, index, view, lookup]);
  const refs = useMemo(() => found?.slice(0, limit).map(entry => entry.titleRef) ?? [], [found, limit]);
  const titles = useTitleCards(runtime, library.slug, refs, page.items, revision);

  const facts = index ?? [];
  const known: { subtitle?: string | null; releaseDate?: string | null; posterUrl?: string | null }[] = index ?? page.items;
  const genres = [...new Set(facts.flatMap(entry => entry.genres))].sort((a, b) => a.localeCompare(b));
  const { decades, years } = yearChoices(facts);
  const resolutions = RESOLUTIONS.filter(value => facts.some(entry => entry.resolution === value));
  const rated = !!view.rating || facts.some(entry => entry.rating !== null);
  const authors = [...new Set(known.map(cardAuthor).filter(Boolean))].sort((a, b) => a.localeCompare(b));
  const dated = known.some(entry => !!entry.releaseDate);
  const uploadYears = [...new Set(facts.flatMap(entry => entry.releaseDate?.slice(0, 4) ?? []))].sort().reverse();
  const landscape = library.collectionType === "youtube";
  const sorts = [...(dated || landscape ? UPLOAD_SORTS : FILM_SORTS), ...TITLE_SORTS];
  return <><SubscriptionsRow subscriptions={subscriptionsFrom(known, cardAuthor)} selected={lookup.author} onSelect={author => look({ author })} />
  <div className="spec-filters library-filters" aria-label={t("Library filters")} role="group">
    <button aria-pressed={!filtering} onClick={() => { choose(DEFAULT_VIEW); setLookup(DEFAULT_LOOKUP); }}>{t("All")}</button>
    <button aria-pressed={view.unwatched} onClick={() => choose({ unwatched: !view.unwatched })}>{t("Unwatched")}</button>
    <Choice label={t("Sort")} value={view.sort} onChange={sort => choose({ sort })}><option value="">{t("Library order")}</option>
      {sorts.map(([value, name]) => <option key={value} value={value}>{t(name)}</option>)}</Choice>
    {authors.length > 0 && <Choice label={t("Author")} value={lookup.author} onChange={author => look({ author })}><option value="">{t("Any")}</option>{options(authors, lookup.author)}</Choice>}
    {(genres.length > 0 || view.genre) && <Choice label={t("Genre")} value={view.genre} onChange={genre => choose({ genre })}><option value="">{t("Any")}</option>{options(genres, view.genre)}</Choice>}
    {!landscape && (years.length > 0 || view.year) && <Choice label={t("Year")} value={view.year} onChange={year => choose({ year })}><option value="">{t("Any")}</option>{options([...decades, ...years], view.year)}</Choice>}
    {rated && <Choice label={t("Rating")} value={view.rating} onChange={rating => choose({ rating })}><option value="">{t("Any")}</option>{RATINGS.map(value => <option key={value} value={value}>{t("{rating} and up", { rating: value })}</option>)}</Choice>}
    {(resolutions.length > 0 || view.resolution) && <Choice label={t("Resolution")} value={view.resolution} onChange={resolution => choose({ resolution })}><option value="">{t("Any")}</option>{options(resolutions, view.resolution)}</Choice>}
    {dated && <Choice label={t("Uploaded")} value={lookup.uploaded} onChange={uploaded => look({ uploaded })}><option value="">{t("Any time")}</option><option value="week">{t("Past week")}</option><option value="month">{t("Past month")}</option><option value="year">{t("Past year")}</option>{uploadYears.map(year => <option key={year}>{year}</option>)}</Choice>}
    <Choice label={t("Jump to")} className="library-jump" value={lookup.letter} onChange={letter => look({ letter })}><option value="">{t("Any letter")}</option>{[...LETTERS, ..."0123456789"].map(letter => <option key={letter}>{letter}</option>)}</Choice>
  </div>
  {failed && <p role="alert">{t("Sorting and filters could not load.")} <button className="text-button" onClick={retry}>{t("Try again")}</button></p>}
  {arranged && !found && <p role="status">{t("Sorting your library…")}</p>}
  {found && <p role="status">{plural(found.length, "{count} matching title", "{count} matching titles")}</p>}
  <div className="library-catalog-grid"><ExpandableTitles title={library.name} items={arranged ? titles.cards : page.items} librarySlug={library.slug} runtime={runtime} onPlay={onPlay} grid portrait={!landscape} video={landscape} />
    <nav className="library-alphabet" aria-label={t("Titles by initial letter")}>{LETTERS.map(letter => <button key={letter} aria-pressed={lookup.letter === letter} onClick={() => look({ letter: lookup.letter === letter ? "" : letter })}>{letter}</button>)}</nav></div>
  {found && <InfiniteLoader hasMore={titles.loading || found.length > limit} loading={titles.loading && !titles.failed} failed={titles.failed}
    onLoadMore={() => titles.failed ? titles.retry() : setLimit(count => count + BATCH)} scope={scope} />}</>;
}
