import { useEffect, useState } from "react";
import { Link, useNavigate, useSearchParams } from "react-router-dom";
import { browserUuid, isMusicLibrary, playerLibraryRoute, playerTitleRoute, type PlayerLibrary, type PlayerTitleCard } from "@volt/web-foundation";
import type { VoltRuntimeLike } from "./runtime/module";
import { BrowseArtwork, BrowseIcon } from "./browse";
import { BrowseSkeleton } from "./loading";
import { ExpandableTitles } from "./title-preview";
import { reportInteraction } from "./recommendations";
import { isTelevision } from "./device";
import { TelevisionKeyboard } from "./tv-keyboard";
import { televisionPlayAttributes, televisionPlayTarget } from "./tv-cards";

function libraryIcon(kind: string | undefined) {
  switch (kind?.toUpperCase()) {
    case "MOVIES": return "movies";
    case "SERIES": return "shows";
    case "MUSIC": return "music";
    default: return "library";
  }
}

type SearchResults = { totalCount: number; libraries: { library: PlayerLibrary; items: PlayerTitleCard[]; totalCount: number }[] };
const PAGE_SIZE = 24;

export function DiscoverPage({ runtime, favoritesOnly = false, revision = 0 }: {
  runtime: VoltRuntimeLike; favoritesOnly?: boolean; revision?: number;
}) {
  const [params, setParams] = useSearchParams();
  const television = isTelevision(navigator.userAgent);
  const navigate = useNavigate();
  const query = params.get("q") ?? "";
  const libraryView = !favoritesOnly && params.get("view") === "libraries";
  const [phone,setPhone] = useState(() => window.matchMedia?.("(max-width: 700px)").matches ?? false);
  const [selectedLibrary,setSelectedLibrary] = useState("");
  const [phoneItems,setPhoneItems] = useState<PlayerTitleCard[] | null>(null);
  const [libraries, setLibraries] = useState<PlayerLibrary[]>([]);
  const [result, setResult] = useState<SearchResults | null>(null);
  const [offset, setOffset] = useState(0);
  const [libraryFilter, setLibraryFilter] = useState("");
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    let active = true;
    void runtime.loadPlayerLibraries().then(data => {
      if (active) setLibraries((data as { playerLibraries: PlayerLibrary[] }).playerLibraries);
    }).catch(() => { if (active) setError("Your libraries couldn’t load. Try again."); });
    return () => { active = false; };
  }, [runtime, revision, retry]);
  useEffect(() => {
    const media = window.matchMedia?.("(max-width: 700px)");
    if (!media) return;
    const update = () => setPhone(media.matches);
    media.addEventListener?.("change", update);
    return () => media.removeEventListener?.("change",update);
  },[]);
  const activeLibrary = libraries.find(item => item.slug === selectedLibrary) ?? libraries[0];
  useEffect(() => {
    if (!phone || !libraryView || !activeLibrary || isMusicLibrary(activeLibrary)) return;
    let current = true;
    setPhoneItems(null);
    void runtime.loadPlayerLibrary(activeLibrary.slug,{limit:24,offset:0}).then(raw => {
      if(current) setPhoneItems((raw as {playerLibrary?: {items:PlayerTitleCard[]}}).playerLibrary?.items ?? []);
    }).catch(() => { if(current) setError("Your library couldn’t load. Try again."); });
    return () => { current = false; };
  },[phone,libraryView,activeLibrary?.slug,revision,retry,runtime]);
  useEffect(() => { setOffset(0); setLibraryFilter(""); }, [query, favoritesOnly]);
  useEffect(() => {
    let active = true;
    setResult(null); setError(null);
    if (!query.trim() && !favoritesOnly) { setLoading(false); return; }
    setLoading(true);
    const timer = window.setTimeout(() => {
      void runtime.loadPlayerSearch(query.trim(), { limit: PAGE_SIZE, offset }, favoritesOnly).then(data => {
        if (active) setResult((data as { playerSearch: SearchResults }).playerSearch);
      }).catch(() => { if (active) setError("Titles couldn’t load. Try again."); })
        .finally(() => { if (active) setLoading(false); });
    }, query.trim() ? 250 : 0);
    return () => { active = false; window.clearTimeout(timer); };
  }, [runtime, query, favoritesOnly, offset, revision, retry]);
  useEffect(() => {
    if (query.trim().length < 2) return;
    const timer = setTimeout(() => reportInteraction(runtime, { kind: "search", query: query.trim().slice(0, 256), surface: "discover" }), 700);
    return () => clearTimeout(timer);
  }, [runtime, query]);

  const groups = result?.libraries.filter(({library}) => !libraryFilter || library.id === libraryFilter) ?? [];
  const topGroup = !favoritesOnly && query.trim() && offset === 0 ? groups.find(group => group.items.length) : undefined;
  const top = topGroup?.items[0];
  const setQuery = (value: string) => { const next = new URLSearchParams(params); value ? next.set("q", value) : next.delete("q"); setOffset(0); setParams(next, { replace: true }); };
  // On TV the remote types on an on-screen keyboard; the field only shows what was typed.
  const keyboard = television && !libraryView && !favoritesOnly;
  return <section className={`mobile-discovery${favoritesOnly ? " saved-discovery" : ""}${keyboard ? " tv-search" : ""}`}>
    <h1>{favoritesOnly ? "My List" : libraryView ? "Library" : "Search"}</h1>
    {keyboard && <TelevisionKeyboard value={query} onChange={setQuery} />}
    {!libraryView && <label className="mobile-search"><BrowseIcon name="search" /><span className="sr-only">Search {favoritesOnly ? "My List" : "your library"}</span>
      <input type="search" value={query} maxLength={256}
        // Opening Search should let the viewer type straight away (TV uses its on-screen keyboard).
        autoFocus={!favoritesOnly && !television} enterKeyHint="search" placeholder={favoritesOnly ? "Search My List" : "Movies, shows and more"}
        readOnly={keyboard} tabIndex={keyboard ? -1 : undefined}
        onChange={event => setQuery(event.target.value)} />
    </label>}
    {libraryView && phone && activeLibrary && <><div role="group" aria-label="Choose library" className="spec-filters">
      {libraries.map(item => isMusicLibrary(item) ? <Link key={item.id} to="/player/music">{item.name}</Link> :
        <button key={item.id} aria-pressed={item.slug===activeLibrary.slug} onClick={() => {setError(null);setSelectedLibrary(item.slug);}}>{item.name}</button>)}</div>
      {phoneItems?.length ? <div className="phone-library-titles"><ExpandableTitles grid portrait librarySlug={activeLibrary.slug} title={activeLibrary.name} items={phoneItems} runtime={runtime}
        onPlay={(ref,resume) => navigate(`/player/watch/${encodeURIComponent(ref)}`,{state:{autostart:true,startMode:resume ? "resume" : "beginning",launchToken:browserUuid()}})}/></div> : phoneItems && <p>No titles in this library yet.</p>}
      <Link to={isMusicLibrary(activeLibrary) ? "/player/music" : playerLibraryRoute(activeLibrary.slug)}>Browse all {activeLibrary.name}</Link></>}
    {!favoritesOnly && !query.trim() && !(libraryView && phone && activeLibrary) && <div className="mobile-library-grid" aria-label="Your libraries">
      {libraries.map(library => <Link key={library.id} to={isMusicLibrary(library) ? "/player/music" : playerLibraryRoute(library.slug)} aria-label={library.name}><BrowseIcon name={isMusicLibrary(library) ? "music" : libraryIcon(library.kind)} /><strong>{library.name}</strong><span>Browse library <span aria-hidden="true">›</span></span></Link>)}
      {!libraries.length && !error && <p>Your libraries will appear here when they’re added to this server.</p>}
    </div>}
    {error && <p role="alert">{error} <button className="text-button" onClick={() => setRetry(value => value + 1)}>Try again</button></p>}
    {loading && <BrowseSkeleton label={favoritesOnly ? "Loading your list" : "Searching your library"} />}
    {!loading && result?.totalCount === 0 && <div className="mobile-empty"><BrowseIcon name={favoritesOnly ? "heart" : "search"} /><h2>{favoritesOnly && !query.trim() ? "Save something for later" : "No matching titles"}</h2><p>{query.trim() ? "Try another title or clear your search." : "Choose My List on any title to keep it here."}</p></div>}
    {result && result.libraries.length > 1 && <div className="spec-filters" role="group" aria-label="Filter matching libraries">
      <button aria-pressed={!libraryFilter} onClick={() => setLibraryFilter("")}>All ({result.totalCount})</button>
      {result.libraries.map(({library, totalCount}) => <button key={library.id} aria-pressed={libraryFilter === library.id} onClick={() => setLibraryFilter(library.id)}>{library.name} ({totalCount})</button>)}</div>}
    {top && topGroup && <section className="search-top"><h2>Top result</h2><Link to={playerTitleRoute(topGroup.library.slug,top.titleSlug)} {...televisionPlayAttributes(televisionPlayTarget(top))}>
      <BrowseArtwork url={top.posterUrl ?? top.backdropUrl} title={top.title}/><span><small>{topGroup.library.name}</small><strong>{top.title}</strong>{top.subtitle && <small>{top.subtitle}</small>}{top.summary && <p>{top.summary}</p>}</span></Link></section>}
    {groups.map(group => ({...group,items:group === topGroup ? group.items.slice(1) : group.items})).filter(group => group.items.length).map(({ library, items }) => <section key={library.id} className="mobile-results" aria-label={library.name}>
      <h2>{library.name}</h2><ExpandableTitles items={items} librarySlug={library.slug} title={library.name} runtime={runtime} grid portrait
        onPlay={(ref, resume) => navigate(`/player/watch/${encodeURIComponent(ref)}`, { state: { autostart: true, startMode: resume ? "resume" : "beginning", launchToken: browserUuid() } })} />
    </section>)}
    {(offset > 0 || result?.libraries.some(library => offset + library.items.length < library.totalCount)) && <nav className="mobile-pagination" aria-label="Result pages">
      <button className="secondary-button" disabled={loading || offset === 0} onClick={() => setOffset(value => Math.max(0, value - PAGE_SIZE))}>Previous</button>
      <span>Page {Math.floor(offset / PAGE_SIZE) + 1}</span>
      <button className="secondary-button" disabled={loading || !result?.libraries.some(library => offset + library.items.length < library.totalCount)} onClick={() => setOffset(value => value + PAGE_SIZE)}>Next</button>
    </nav>}
  </section>;
}

