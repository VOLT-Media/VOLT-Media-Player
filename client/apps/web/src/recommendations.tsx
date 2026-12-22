import { shelfName } from "./server-words";
import { CARD_DETAILS_HINT } from "./card-remote";
import { useBrowseState } from "./browse-history";
import { browserUuid, playerLibraryRoute, type PlayerLibrary, msg, t } from "@volt/web-foundation";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { Link, useNavigate, useParams } from "react-router-dom";
import { playerTitleRoute, playerWatchRoute } from "@volt/web-foundation";
import type { PlayerTitleDetail, VoltRuntimeLike } from "./runtime/module";
import { episodePlayLabel } from "./episode-label";
import { PageNotFound } from "./not-found";
import { isTelevision } from "./device";
import { BrowseArtwork, BrowseShelf, ShelfRail } from "./browse";
import { BrowseSkeleton } from "./loading";
import { resolveTitlePlayback, televisionWatchState, titlePlayback } from "./tv-browse-playback";
import { InlineTitleGrid, TitleFacts, TitleIdentity, TitlePreview, type BrowseSelection } from "./title-preview";
import { TELEVISION_PLAY_EVENT, televisionPlayAttributes, televisionPlayTarget } from "./tv-cards";
import "./categories.css";

export type RecommendationItem = {
  itemRef: string; title: string; kind: string; year?: number;
  posterUrl?: string; backdropUrl?: string; reasons: string[];
};
export type RecommendationPage = {
  requestId: string; modelVersion: string; surface: string; label: string;
  confidence: number; items: RecommendationItem[];
};
const mediaKindLabels: Record<string, string | undefined> = { series: msg("Series"), movie: msg("Movie") };

type DiscoveryProps = {
  runtime: VoltRuntimeLike; revision?: number; kind?: string;
  /** Shelf ids the page already shows another way. */
  omitShelves?: readonly string[];
};

function discoveryAccessSignature(runtime: VoltRuntimeLike) {
  const auth = runtime.authSnapshot?.();
  return JSON.stringify([auth?.is_authenticated, auth?.viewer, auth?.access]);
}

/** Soft browse refreshes must not close an active category. Identity and access
 * changes still remount it immediately, including a PIN / age-policy update. */
function useDiscoveryAccessKey(runtime: VoltRuntimeLike) {
  const runtimeKey = useMemo(() => browserUuid(), [runtime]);
  const [accessRevision, setAccessRevision] = useState(0);
  const signature = discoveryAccessSignature(runtime);
  const previousSignature = useRef(signature);
  useEffect(() => {
    previousSignature.current = discoveryAccessSignature(runtime);
    if (!runtime.subscribe) return;
    const listener = runtime.subscribe(event => {
      const next = discoveryAccessSignature(runtime);
      const accessChanged = event.kind === "auth_changed" && next !== previousSignature.current;
      const identityChanged = event.kind === "data_invalidated" && event.changedScopes?.includes("identity");
      previousSignature.current = next;
      if (accessChanged || identityChanged) setAccessRevision(value => value + 1);
    });
    return () => runtime.unsubscribe(listener);
  }, [runtime]);
  return `${runtimeKey}:${signature}:${accessRevision}`;
}

export function DiscoveryShelves(props: DiscoveryProps) {
  const accessKey = useDiscoveryAccessKey(props.runtime);
  return <ScopedDiscoveryShelves key={`${props.kind ?? "all"}:${accessKey}`} {...props} />;
}

function ScopedDiscoveryShelves({runtime, revision = 0, kind = "all", omitShelves = []}: DiscoveryProps) {
  const navigate=useNavigate();
  const [preview,setPreview]=useState<{shelf:string;selection:BrowseSelection}|null>(null);
  const trigger=useRef<HTMLElement|null>(null);
  const [shelves, setShelves] = useState<{id:string;page:RecommendationPage}[] | null>(null);
  const [error,setError] = useState(false);
  const [retry,setRetry] = useState(0);
  useEffect(() => {
    let active=true; setError(false);
    void runtime.loadDiscoveryHome(kind).then(result => {
      if (active) setShelves((result as {discoveryHome:{shelves:{id:string;page:RecommendationPage}[]}}).discoveryHome.shelves);
    }).catch(()=>{if(active)setError(true);});
    return ()=>{active=false;};
  },[runtime,revision,kind,retry]);
  if(error && !shelves) return <p role="status">{t("Your shelves couldn’t load.")} <button className="text-button" onClick={()=>setRetry(v=>v+1)}>{t("Try again")}</button></p>;
  if(!shelves) return <BrowseSkeleton label={t("Finding your next watch")} />;
  const rows = shelves.filter(({id})=>!omitShelves.includes(id)).map(({id,page})=><div className="expandable-shelf" key={id}><BrowseShelf title={shelfName(page.label)}>
      {page.items.map((item,position)=><RecommendationCard key={`${page.requestId}:${item.itemRef}`} item={item} page={page} position={position} runtime={runtime}
        onSelect={(selection, element)=>{trigger.current=element;setPreview({shelf:id,selection});}} />)}
    </BrowseShelf>{preview?.shelf===id ? <TitlePreview key={preview.selection.item.titleRef} selected={preview.selection} catalogue={[]} runtime={runtime}
      onSelect={selection=>setPreview({shelf:id,selection})} onClose={()=>{setPreview(null);trigger.current?.focus();}}
      onPlay={(ref,resume)=>navigate(`/player/watch/${encodeURIComponent(ref)}`, {state:{autostart:true,startMode:resume ? "resume":"beginning",launchToken:browserUuid()}})} />:null}</div>);
  // This child has its own stable key. Tying it to whichever shelf ranks third
  // remounts the category whenever personalisation changes the shelf order.
  rows.splice(Math.min(2, rows.length), 0, <CategoryDiscovery key="discovery-categories" runtime={runtime} revision={revision} kind={kind} />);
  return <section className="discovery-shelves" aria-label={t("Your discovery shelves")}>
    {error ? <p role="status">{t("Your shelves couldn’t refresh.")} <button className="text-button" onClick={()=>setRetry(v=>v+1)}>{t("Try again")}</button></p> : null}
    {rows}
  </section>;
}

type DiscoveryCategory = { id: string; label: string; backdropUrl?: string | null };

/** Metadata eligibility and every result's order belong to Volt's server. */
export function CategoryDiscovery(props: DiscoveryProps) {
  const accessKey = useDiscoveryAccessKey(props.runtime);
  return <ScopedCategoryDiscovery key={`${props.kind ?? "all"}:${accessKey}`} {...props} />;
}

function ScopedCategoryDiscovery({ runtime, revision = 0, kind = "all" }: DiscoveryProps) {
  const regionId = useId();
  const navigate = useNavigate();
  const [categories, setCategories] = useState<DiscoveryCategory[] | null>(null);
  const [selected, setSelected] = useBrowseState<string | null>("category:" + kind, null);
  const [page, setPage] = useState<RecommendationPage | null>(null);
  const [listError, setListError] = useState(false);
  const [pageError, setPageError] = useState(false);
  const [retry, setRetry] = useState(0);
  const [preview, setPreview] = useState<BrowseSelection | null>(null);
  const trigger = useRef<HTMLElement | null>(null);
  const selectedRef = useRef<string | null>(null);
  selectedRef.current = selected;
  useEffect(() => {
    if (!runtime.loadDiscoveryCategories || !runtime.loadDiscoveryCategory) return;
    let active = true;
    setListError(false);
    void runtime.loadDiscoveryCategories(kind).then(result => {
      if (!active) return;
      const next = (result as { discoveryCategories: DiscoveryCategory[] }).discoveryCategories;
      setCategories(next);
      if (selectedRef.current && !next.some(category => category.id === selectedRef.current)) {
        setSelected(null); setPage(null); setPreview(null);
      }
    }).catch(() => { if (active) setListError(true); });
    return () => { active = false; };
  }, [runtime, revision, kind, retry]);
  useEffect(() => {
    if (!selected || !runtime.loadDiscoveryCategory) { setPage(null); setPreview(null); return; }
    let active = true; setPageError(false);
    void runtime.loadDiscoveryCategory(selected, kind).then(result => {
      if (active) setPage((result as { discoveryCategory: RecommendationPage }).discoveryCategory);
    }).catch(() => { if (active) setPageError(true); });
    return () => { active = false; };
  }, [runtime, selected, kind, revision]);
  function selectCategory(id: string | null) {
    setSelected(id); setPage(null); setPageError(false); setPreview(null);
  }
  if (!runtime.loadDiscoveryCategories || !runtime.loadDiscoveryCategory || categories?.length === 0) return null;
  const selectedLabel = categories?.find(category => category.id === selected)?.label;
  const resultsTitle = page?.label ?? (selectedLabel ? t("{category}, picked for you", { category: selectedLabel }) : t("Category recommendations"));
  return <section className="category-discovery" aria-label={t("Browse by category")}>
    <div className="shelf-heading"><div><h2>{t("Feeling a certain category?")}</h2><p className="category-hint">{t("Choose a mood or genre. Find something for you.")}</p></div></div>
    {listError ? <p role="status">{t("Categories couldn’t refresh.")} <button className="category-action" type="button" onClick={() => setRetry(value => value + 1)}>{t("Try again")}</button></p> : null}
    {categories ? <ShelfRail label={t("Categories")} className="category-tiles" role="group">{categories.map(category => <button key={category.id}
        className="category-tile" type="button" aria-pressed={selected === category.id} aria-controls={regionId}
        onClick={() => selectCategory(selected === category.id ? null : category.id)}>
        {category.backdropUrl ? <BrowseArtwork url={category.backdropUrl} title={category.label} /> : null}
        <span>{category.label}</span>
      </button>)}</ShelfRail> : !listError ? <div className="category-tiles" role="status" aria-label={t("Loading categories")}>{Array.from({length:6}, (_,i) => <div className="category-tile category-skeleton" key={i} />)}</div> : null}
    <div id={regionId} className="category-results" aria-busy={Boolean(selected && !page && !pageError)}>
      {selected ? <>
        <div className="category-results-heading category-results-toolbar">
          <button className="category-action" type="button" onClick={() => selectCategory(null)}>{t("Clear category")}</button></div>
        {!page && !pageError ? <span className="sr-only" role="status" aria-label={t("Loading category recommendations")}>{t("Loading category recommendations")}</span> : null}
        {pageError && page ? <p role="status">{t("These titles couldn’t refresh. Your current selection is still here.")}</p> : null}
        <BrowseShelf title={resultsTitle}>
          {pageError && !page ? <p role="status">{t("These titles couldn’t load.")} <button className="category-action" type="button" onClick={() => selectCategory(null)}>{t("Choose a category again")}</button></p> :
          page ? page.items.length ? page.items.map((item,position) => <RecommendationCard
            key={item.itemRef} item={item} page={page} position={position} runtime={runtime}
            onSelect={(selection, element) => { trigger.current=element; setPreview(selection); }} />) : <p role="status">{t("No playable titles in this category right now.")}</p> :
            Array.from({length:6},(_,i)=><article className="recommendation-card category-result-skeleton" aria-hidden="true" key={i}>
              <div className="browse-title recommendation-open">
                <div className="browse-artwork skeleton-block" />
                <div className="browse-caption"><strong>&nbsp;</strong><span>&nbsp;</span></div>
              </div>
            </article>)}
        </BrowseShelf>
      </> : null}
      {preview ? <TitlePreview key={preview.item.titleRef} selected={preview} catalogue={[]} runtime={runtime} onSelect={setPreview}
        onClose={() => { setPreview(null); trigger.current?.focus(); }}
        onPlay={(ref,resume) => navigate(`/player/watch/${encodeURIComponent(ref)}`, {state:{autostart:true,startMode:resume ? "resume":"beginning",launchToken:browserUuid()}})} /> : null}
    </div>
  </section>;
}

export function DiscoveryTypePage({runtime,revision=0}: {runtime:VoltRuntimeLike;revision?:number}) {
  const {mediaKind="movies"}=useParams();
  if(!["movies","shows","anime"].includes(mediaKind)) return <PageNotFound />;
  return <DiscoveryCatalogue key={mediaKind} runtime={runtime} kind={mediaKind} revision={revision} />;
}

function CategoryFeature({ item, label, runtime }: { item: RecommendationItem; label: string; runtime: VoltRuntimeLike }) {
  const navigate = useNavigate();
  const television = isTelevision(navigator.userAgent);
  const [target, setTarget] = useState<{ librarySlug: string; titleSlug: string } | null>(null);
  const [detail, setDetail] = useState<PlayerTitleDetail | null>(null);
  const [fallbackPlayback, setFallbackPlayback] = useState<ReturnType<typeof titlePlayback>>(null);
  useEffect(() => {
    let active = true;
    void (async () => {
      const result = await runtime.loadRecommendationTarget(item.itemRef) as { recommendationTarget: { librarySlug: string; titleSlug: string } };
      if (!active || !result.recommendationTarget) return;
      const next = result.recommendationTarget;
      setTarget(next);
      const metadata = await runtime.loadPlayerTitle(next.librarySlug, next.titleSlug) as { playerTitle?: PlayerTitleDetail };
      if (!active) return;
      setDetail(metadata.playerTitle ?? null);
      if (television && metadata.playerTitle?.kind === "SERIES" && !titlePlayback(metadata.playerTitle)) {
        const playback = await resolveTitlePlayback(runtime, next.librarySlug, next.titleSlug, metadata.playerTitle);
        if (active) setFallbackPlayback(playback);
      }
    })().catch(() => { /* Catalogue artwork remains available if metadata is offline. */ });
    return () => { active = false; };
  }, [runtime, item.itemRef, television]);
  const defaultPlayback = titlePlayback(detail) ?? fallbackPlayback;
  const playable = defaultPlayback?.ref;
  const resume = !!defaultPlayback?.resume;
  const playButton = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (television && playable && (document.activeElement === document.body || document.activeElement?.id === "browse-content") && !document.querySelector("[data-restoring-focus]"))
      playButton.current?.focus({ preventScroll: true });
  }, [television, playable]);
  return <section className="home-feature category-feature" aria-label={t("Featured title")}>
    <BrowseArtwork url={detail?.backdropUrl ?? item.backdropUrl ?? item.posterUrl} title={item.title} eager />
    <div className="home-feature-copy">
      <h1 className="eyebrow">{label}</h1>
      <h2><TitleIdentity title={item.title} logoUrl={detail?.metadata?.logoUrl} /></h2>
      <TitleFacts detail={detail} fallback={{ subtitle: item.year?.toString() ?? null, runtimeMs: null }} showFormats={!television} />
      {detail?.summary && <p>{detail.summary}</p>}
      <div className="preview-actions">
        {playable && <button ref={playButton} className="primary-button" data-browse-item={`hero:${item.itemRef}`} onClick={() => navigate(playerWatchRoute(playable), { state: {
          autostart: true, startMode: resume ? "resume" : "beginning", launchToken: browserUuid(),
        } })}>{resume ? t("Resume") : episodePlayLabel(playable, {title: detail})}</button>}
        {target && <Link className="secondary-button" to={playerTitleRoute(target.librarySlug, target.titleSlug)}>{t("More info")}</Link>}
      </div>
    </div>
  </section>;
}

/** The libraries behind a category, which is where sorting and filters are. */
function SortAndFilterLinks({ runtime, kind }: { runtime: VoltRuntimeLike; kind: string }) {
  const [libraries, setLibraries] = useState<PlayerLibrary[]>([]);
  useEffect(() => {
    let active = true;
    void runtime.loadPlayerLibraries().then(data => {
      if (active) setLibraries((data as { playerLibraries?: PlayerLibrary[] }).playerLibraries ?? []);
    }).catch(() => { /* The page is complete without the links. */ });
    return () => { active = false; };
  }, [runtime]);
  const wanted = kind === "movies" ? "MOVIES" : "SERIES";
  const matching = libraries.filter(library => library.kind?.toUpperCase() === wanted && library.collectionType !== "youtube");
  return <>{matching.map(library => <Link key={library.id} to={playerLibraryRoute(library.slug)}>
    {matching.length > 1 ? t("Sort and filter {name}", { name: library.name }) : t("Sort and filter")}</Link>)}</>;
}

function DiscoveryCatalogue({runtime,kind,revision}: {runtime:VoltRuntimeLike;kind:string;revision:number}) {
  const navigate = useNavigate();
  const [preview, setPreview] = useState<BrowseSelection | null>(null);
  const [anchorIndex, setAnchorIndex] = useState(0);
  const trigger = useRef<HTMLElement | null>(null);
  const [offset,setOffset]=useBrowseState("catalogue-offset:" + kind, 0);
  const [data,setData]=useState<{page:RecommendationPage;hasMore:boolean}|null>(null);
  const [error,setError]=useState(false);
  const [loading,setLoading]=useState(true);
  const [retry,setRetry]=useState(0);
  useEffect(()=>{
    let active=true;setLoading(true);setError(false);setPreview(null);
    void runtime.loadDiscoveryCatalog(kind,offset).then(result=>{if(active)setData((result as {discoveryCatalog:{page:RecommendationPage;hasMore:boolean}}).discoveryCatalog);})
      .catch(()=>{if(active)setError(true);}).finally(()=>{if(active)setLoading(false);});
    return()=>{active=false;};
  },[runtime,kind,offset,revision,retry]);
  const label = kind === "movies" ? t("Movies") : kind === "shows" ? t("Shows") : t("Anime");
  const featured = data?.page.items.find(item => item.backdropUrl) ?? data?.page.items.find(item => item.posterUrl);
  return <section className="detail-stack category-browse">
    {featured ? <CategoryFeature key={featured.itemRef} item={featured} runtime={runtime} label={label} />
      : <div className="section-heading"><h1>{label}</h1></div>}
    <DiscoveryShelves runtime={runtime} kind={kind} revision={revision} />
    <section aria-label={t("All titles")} aria-busy={loading}><div className="shelf-heading"><h2>{t("All Titles")}</h2><SortAndFilterLinks runtime={runtime} kind={kind} /></div>
    {error?<p role="status">{t("Titles couldn’t load.")} <button onClick={()=>setRetry(v=>v+1)}>{t("Try again")}</button></p>:null}
    {loading && !data ? <BrowseSkeleton label={t("Loading titles")} /> : null}
    <InlineTitleGrid anchorIndex={anchorIndex} cards={data?.page.items.map((item,position)=><RecommendationCard key={item.itemRef} item={item} page={data.page} position={position} runtime={runtime}
      onSelect={(selection, element) => { trigger.current = element; setAnchorIndex(position); setPreview(selection); }} />) ?? []}
      preview={preview ? <TitlePreview key={preview.item.titleRef} selected={preview} catalogue={[]} runtime={runtime} onSelect={setPreview}
        onClose={() => { setPreview(null); trigger.current?.focus(); }}
        onPlay={(ref, resume) => navigate(`/player/watch/${encodeURIComponent(ref)}`, { state: { autostart: true, startMode: resume ? "resume" : "beginning", launchToken: browserUuid() } })} /> : null} />
    {!loading && !error && !data?.page.items.length ? <p>{t("No titles in this category yet.")}</p>:null}
    {/* Paging controls only when there is more than one page. */}
    {offset > 0 || data?.hasMore ? <div className="card-actions"><button className="secondary-button" disabled={loading||offset===0} onClick={()=>setOffset(v=>Math.max(0,v-48))}>{t("Previous page")}</button>
      <span>{t("Page {number}", { number: Math.floor(offset/48)+1 })}</span><button className="secondary-button" disabled={loading||!data?.hasMore} onClick={()=>setOffset(v=>v+48)}>{t("Next page")}</button></div> : null}
  </section></section>;
}

/** Fire-and-forget observations. Durable storage and learning belong exclusively to Volt. */
export function reportInteraction(runtime: VoltRuntimeLike, event: Record<string, unknown>) {
  if (!runtime.recordRecommendationInteractions) return;
  const eventId = browserUuid();
  void runtime.recordRecommendationInteractions([{ ...event, eventId, device: "web" }]).catch(() => {});
}

const surfaces = [
  ["for_you", msg("For You")], ["recent_interests", msg("Recent Interests")], ["hidden_gems", msg("Hidden Gems")],
  ["rediscover", msg("Rediscover")], ["familiar_favorites", msg("Familiar Favourites")],
  ["something_different", msg("Something Different")], ["movies", msg("Recommended Movies")], ["shows", msg("Recommended Shows")],
];

export function PersonalRecommendations({ runtime, revision = 0 }: { runtime: VoltRuntimeLike; revision?: number }) {
  const [surface, setSurface] = useBrowseState("recommendation-surface", "for_you");
  return <section className="personal-recommendations" aria-label={t("Personal recommendations")}>
    <div className="shelf-heading"><div><h2>{t("Made for your next watch")}</h2>
      <p className="recommendation-note">{t("Learns from your viewing. Stored privately on your VOLT server.")}</p></div>
      <label className="recommendation-filter"><span className="sr-only">{t("Recommendation collection")}</span>
        <select value={surface} onChange={e => setSurface(e.target.value)}>{surfaces.map(([value, label]) => <option key={value} value={value}>{t(label)}</option>)}</select>
      </label>
    </div>
    <RecommendationShelf runtime={runtime} surface={surface} revision={revision} />
    {surface !== "something_different" && <RecommendationShelf runtime={runtime} surface="something_different" revision={revision} />}
  </section>;
}

export function RecommendationShelf({ runtime, surface, anchorRef, revision = 0, onSelect, portraitOnPhone = false }: {
  portraitOnPhone?: boolean; runtime: VoltRuntimeLike; surface: string; anchorRef?: string; revision?: number;
  onSelect?: (selection: BrowseSelection) => void;
}) {
  const container = useRef<HTMLDivElement>(null);
  const [active, setActive] = useBrowseState("visible-shelf:" + surface + ":" + (anchorRef ?? ""), typeof IntersectionObserver === "undefined");
  const [page, setPage] = useState<RecommendationPage | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [retry, setRetry] = useState(0);
  const requestScope = useRef("");
  useEffect(() => {
    if (!container.current || typeof IntersectionObserver === "undefined") return;
    const observer = new IntersectionObserver(entries => {
      if (entries.some(entry => entry.isIntersecting)) { setActive(true); observer.disconnect(); }
    }, { rootMargin: "250px" });
    observer.observe(container.current); return () => observer.disconnect();
  }, [surface, anchorRef]);
  useEffect(() => {
    if (!active || !runtime.loadRecommendations) return;
    let live = true; setError(null);
    const scope = JSON.stringify([surface, anchorRef]);
    if (requestScope.current !== scope) {
      requestScope.current = scope;
      setPage(null);
    }
    void runtime.loadRecommendations({ surface, anchorRef, limit: 12, device: "web" }).then(result => {
      if (live) setPage((result as { recommendations: RecommendationPage }).recommendations);
    }).catch(() => { if (live) setError(t("Recommendations couldn’t load.")); });
    return () => { live = false; };
  }, [runtime, active, surface, anchorRef, revision, retry]);
  return <div ref={container} className={`recommendation-section${portraitOnPhone ? " is-mobile-posters" : ""}`}>
    {error ? <div role="status" className="recommendation-note">{error} <button className="text-button" onClick={() => setRetry(v => v + 1)}>{t("Try again")}</button></div> :
      page ? page.items.length ? <BrowseShelf title={shelfName(page.label)}>
        {page.items.map((item, position) => <RecommendationCard key={item.itemRef}
          item={item} page={page} position={position} runtime={runtime} onSelect={onSelect} portraitOnPhone={portraitOnPhone} />)}
      </BrowseShelf> : <p className="recommendation-note">{surface === "rediscover" || surface === "familiar_favorites" ? t("Your favourites will appear as you watch and revisit titles.") : t("Recommendations will appear as VOLT indexes your available library.")}</p> :
        <BrowseSkeleton label={t("Finding your next watch")} />}
  </div>;
}

export function RecommendationCard({ item, page, position, runtime, onSelect, portraitOnPhone = false }: {
  portraitOnPhone?: boolean;
  item: RecommendationItem; page: RecommendationPage; position: number; runtime: VoltRuntimeLike;
  onSelect?: (selection: BrowseSelection, trigger: HTMLButtonElement) => void;
}) {
  const ref = useRef<HTMLElement>(null);
  const shown = useRef<string | null>(null);
  const pending = useRef(false);
  useEffect(() => () => { pending.current = false; }, []);
  const navigate = useNavigate();
  const television = isTelevision(navigator.userAgent);
  const [opening, setOpening] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const context = { itemRef: item.itemRef, requestId: page.requestId, surface: page.surface, position };
  const impression = () => { if (shown.current !== page.requestId) { shown.current = page.requestId; reportInteraction(runtime, { ...context, kind: "impression" }); } };
  useEffect(() => {
    if (!ref.current || typeof IntersectionObserver === "undefined") return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const observer = new IntersectionObserver(entries => {
      clearTimeout(timer);
      if (entries.some(e => e.isIntersecting && e.intersectionRatio >= 0.6)) {
        timer = setTimeout(() => { if (document.visibilityState === "visible") { impression(); observer.disconnect(); } }, 600);
      }
    }, { threshold: 0.6 });
    observer.observe(ref.current);
    return () => { clearTimeout(timer); observer.disconnect(); };
  }, [page.requestId, item.itemRef]);
  async function open(trigger: HTMLButtonElement, details = false) {
    if (pending.current) return;
    pending.current = true;
    impression(); reportInteraction(runtime, { ...context, kind: "click" });
    setOpening(true); setError(null);
    try {
      const data = await runtime.loadRecommendationTarget(item.itemRef) as { recommendationTarget: { librarySlug: string; titleSlug: string } };
      if (!pending.current) return;
      const target = data.recommendationTarget;
      if (television && !details) {
        const playback = await resolveTitlePlayback(runtime, target.librarySlug, target.titleSlug);
        if (!pending.current) return;
        if (playback) navigate(playerWatchRoute(playback.ref), { state: televisionWatchState(playback.resume) });
        else navigate(playerTitleRoute(target.librarySlug, target.titleSlug));
      } else if (onSelect && !television) {
        const result = await runtime.loadPlayerTitle(target.librarySlug, target.titleSlug) as { playerTitle: PlayerTitleDetail };
        if (pending.current) onSelect({ item: { ...result.playerTitle, runtimeMs: result.playerTitle.runtimeMs ?? null }, librarySlug: target.librarySlug }, trigger);
      } else navigate(playerTitleRoute(target.librarySlug, target.titleSlug));
    } catch { if (pending.current) setError(t("This title couldn’t open. Try again.")); }
    finally { if (pending.current) { pending.current = false; setOpening(false); } }
  }
  const kind = mediaKindLabels[item.kind.toLowerCase()];
  const kindLabel = kind && t(kind);
  const metadata = [item.year, kindLabel].filter(Boolean).join(" · ");
  return <article ref={ref} className="recommendation-card" data-browse-card={television || undefined}>
    <button data-browse-item={item.itemRef} data-browse-primary={television || undefined} className="browse-title recommendation-open"
      onClick={event => void open(event.currentTarget)} disabled={!television && opening} aria-busy={television && opening}
      aria-description={television ? t(CARD_DETAILS_HINT) : undefined} aria-label={television ? t("Play {title}", { title: item.title }) : t("Open {title}", { title: item.title })}>
      <BrowseArtwork url={item.backdropUrl ?? item.posterUrl} mobileUrl={portraitOnPhone ? item.posterUrl : undefined} title={item.title} />
      <div className="browse-caption"><strong>{item.title}</strong>{metadata && <span>{metadata}</span>}</div>
    </button>
    {television && <button type="button" className="tv-card-details" data-browse-details data-browse-item={`${item.itemRef}:details`}
      aria-label={t("Details for {title}", { title: item.title })} onClick={event => void open(event.currentTarget, true)}>{t(CARD_DETAILS_HINT)}</button>}
    {error ? <p role="alert" className="recommendation-note">{error}</p> : null}
  </article>;
}
