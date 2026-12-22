import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Link, useLocation, useNavigate, useNavigationType, useSearchParams } from "react-router-dom";
import { browserUuid, isBooksLibrary, isMusicLibrary, playerLibraryRoute, playerTitleRoute, playerWatchRoute, type PlayerLibrary, type PlayerLibraryPage, type PlayerTitleCard, t } from "@volt/web-foundation";
import type { VoltRuntimeLike } from "./runtime/module";
import { BrowseArtwork, BrowseIcon, BrowseTitle } from "./browse";
import { isTelevision } from "./device";
import { televisionWatchState } from "./tv-browse-playback";
import { BrowseSkeleton } from "./loading";
import { ExpandableTitles } from "./title-preview";
import { findPeople, PeopleResults, type PersonMatch } from "./people";
import { PluginSearchOffers } from "./plugins";
import { reportInteraction } from "./recommendations";
import { TelevisionKeyboard } from "./tv-keyboard";
import { televisionPlayAttributes, televisionPlayTarget } from "./tv-cards";

/** Music and books have pages of their own instead of a title grid. */
function ownPage(library: PlayerLibrary): string | null {
  return isMusicLibrary(library) ? "/player/music" : isBooksLibrary(library) ? "/player/books" : null;
}

function libraryIcon(library: PlayerLibrary) {
  if (isMusicLibrary(library)) return "music";
  if (isBooksLibrary(library)) return "books";
  switch (library.kind?.toUpperCase()) {
    case "MOVIES": return "movies";
    case "SERIES": return "shows";
    default: return "library";
  }
}
import { LibraryVideoLinks } from "./library-browser";
import { useYouTubeChannels, YouTubeChannelCards, YouTubeChannelVideos } from "./youtube-channels";

type SearchResults = { totalCount: number; libraries: { library: PlayerLibrary; items: PlayerTitleCard[]; totalCount: number }[] };
const PAGE_SIZE = 24;
const PEOPLE_LIMIT = 12;

export function DiscoverPage({ runtime, favoritesOnly = false, revision = 0 }: {
  runtime: VoltRuntimeLike; favoritesOnly?: boolean; revision?: number;
}) {
  const [params, setParams] = useSearchParams();
  const television = isTelevision(navigator.userAgent);
  const navigate = useNavigate();
  const location = useLocation();
  const urlQuery = params.get("q") ?? "";
  const navigationType = useNavigationType();
  const [phone,setPhone] = useState(() => window.matchMedia?.("(max-width: 700px)").matches ?? false);
  const [query, setQuery] = useState(urlQuery);
  const pending = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const ownWrite = useRef<string | undefined>(undefined);
  useLayoutEffect(() => {
    if (ownWrite.current !== urlQuery) {
      clearTimeout(pending.current);
      setQuery(urlQuery);
    }
    ownWrite.current = undefined;
  }, [location.key, urlQuery]);
  useEffect(() => () => clearTimeout(pending.current), []);
  const field = useRef<HTMLInputElement>(null);
  // Opening Search on a computer is a request to type. Phones wait for a tap, so the
  // keyboard doesn't cover the page, and Back returns to the results instead.
  useEffect(() => {
    if (television || favoritesOnly || phone || urlQuery || navigationType === "POP") return;
    if (window.matchMedia?.("(pointer: coarse)").matches) return;
    field.current?.focus({ preventScroll: true });
  }, []);
  function editQuery(value: string) {
    setQuery(value);
    clearTimeout(pending.current);
    pending.current = setTimeout(() => {
      const next = new URLSearchParams(params);
      value ? next.set("q", value) : next.delete("q");
      next.delete("offset");
      next.delete("library");
      ownWrite.current = value;
      setParams(next, { replace: true });
    }, 150);
  }
  function changeParam(key: string, value: string) {
    const next = new URLSearchParams(params);
    value ? next.set(key, value) : next.delete(key);
    setParams(next, {replace: true});
  }
  const libraryView = !favoritesOnly && params.get("view") === "libraries";
  const [selectedLibrary,setSelectedLibrary] = useState("");
  const [phonePage, setPhonePage] = useState<PlayerLibraryPage | null>(null);
  const [libraries, setLibraries] = useState<PlayerLibrary[]>([]);
  const [result, setResult] = useState<SearchResults | null>(null);
  const pageOffset = Number(params.get("offset"));
  const offset = query === urlQuery && Number.isSafeInteger(pageOffset) && pageOffset >= 0 ? pageOffset : 0;
  const libraryFilter = query === urlQuery ? params.get("library") ?? "" : "";
  const [people, setPeople] = useState<PersonMatch[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [retry, setRetry] = useState(0);
  const searchContext = useRef("");
  useEffect(() => {
    let active = true;
    void runtime.loadPlayerLibraries().then(data => {
      if (active) setLibraries((data as { playerLibraries: PlayerLibrary[] }).playerLibraries);
    }).catch(() => { if (active) setError(t("Your libraries couldn’t load. Try again.")); });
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
  const activePhonePage = phonePage?.library.slug === activeLibrary?.slug ? phonePage : null;
  const phoneVideos = activePhonePage?.externalVideos ?? [];
  const landscape = activePhonePage?.library.collectionType === "youtube";
  useEffect(() => {
    if (!phone || !libraryView || !activeLibrary || ownPage(activeLibrary)) return;
    let current = true;
    setPhonePage(null);
    void runtime.loadPlayerLibrary(activeLibrary.slug,{limit:24,offset:0}).then(raw => {
      if (current) setPhonePage((raw as { playerLibrary?: PlayerLibraryPage }).playerLibrary ?? null);
    }).catch(() => { if(current) setError(t("Your library couldn’t load. Try again.")); });
    return () => { current = false; };
  },[phone,libraryView,activeLibrary?.slug,revision,retry,runtime]);
  useEffect(() => {
    let active = true;
    const context = JSON.stringify([query.trim(), favoritesOnly, offset]);
    if (searchContext.current !== context) {
      searchContext.current = context;
      setResult(null);
      setPeople([]);
    }
    setError(null);
    if (!query.trim() && !favoritesOnly) { setLoading(false); return; }
    setLoading(true);
    const timer = window.setTimeout(() => {
      const cast = favoritesOnly || offset > 0 ? Promise.resolve([]) : findPeople(runtime, query.trim(), PEOPLE_LIMIT);
      void Promise.all([runtime.loadPlayerSearch(query.trim(), { limit: PAGE_SIZE, offset }, favoritesOnly), cast]).then(([data, found]) => {
        if (!active) return;
        setResult((data as { playerSearch: SearchResults }).playerSearch);
        setPeople(found);
      }).catch(() => { if (active) setError(t("Titles couldn’t load. Try again.")); })
        .finally(() => { if (active) setLoading(false); });
    }, query.trim() ? 250 : 0);
    return () => { active = false; window.clearTimeout(timer); };
  }, [runtime, query, favoritesOnly, offset, revision, retry]);
  useEffect(() => {
    if (query.trim().length < 2) return;
    const timer = setTimeout(() => reportInteraction(runtime, { kind: "search", query: query.trim().slice(0, 256), surface: "discover" }), 700);
    return () => clearTimeout(timer);
  }, [runtime, query]);

  const channelName = !favoritesOnly && !libraryView ? params.get("channel") ?? "" : "";
  const showChannels = !favoritesOnly && !libraryView && (!!channelName || !query.trim());
  const channels = useYouTubeChannels(runtime, libraries, showChannels, revision + retry);
  const channel = channelName ? channels?.find(item => item.name.toLocaleLowerCase() === channelName.toLocaleLowerCase()) : undefined;
  if (channelName) {
    return <section className="mobile-discovery channel-page">
      <Link className="text-button channel-back" to="/player/discover">{`‹ ${t("Search")}`}</Link>
      <h1>{channel?.name ?? channelName}</h1>
      {channel ? <YouTubeChannelVideos channel={channel} runtime={runtime} /> :
        channels ? <p>{t("No videos from this channel.")}</p> : <BrowseSkeleton label={t("Loading channel")} />}
    </section>;
  }
  const groups = result?.libraries.filter(({library}) => !libraryFilter || library.id === libraryFilter) ?? [];
  const topGroup = !favoritesOnly && query.trim() && offset === 0 ? groups.find(group => group.items.length) : undefined;
  const top = topGroup?.items[0];
  // On TV the remote types on an on-screen keyboard; the field only shows what was typed.
  const keyboard = television && !libraryView && !favoritesOnly;
  // There is nothing to search in a list that is still empty.
  const emptyList = favoritesOnly && !query.trim() && result?.totalCount === 0;
  return <section className={`mobile-discovery${favoritesOnly ? " saved-discovery" : ""}${keyboard ? " tv-search" : ""}`}>
    <h1>{favoritesOnly ? t("My List") : libraryView ? t("Library") : t("Search")}</h1>
    {keyboard && <TelevisionKeyboard value={query} onChange={editQuery} />}
    {!libraryView && !emptyList && <label className="mobile-search"><BrowseIcon name="search" /><span className="sr-only">{favoritesOnly ? t("Search My List") : t("Search your library")}</span>
      <input ref={field} type="search" readOnly={keyboard} tabIndex={keyboard ? -1 : undefined} value={query} maxLength={256} enterKeyHint="search" placeholder={favoritesOnly ? t("Search My List") : t("Movies, shows and more")}
        onChange={event => editQuery(event.currentTarget.value)} />
    </label>}
    {libraryView && phone && activeLibrary && <><div role="group" aria-label={t("Choose library")} className="spec-filters">
      {libraries.map(item => ownPage(item) ? <Link key={item.id} to={ownPage(item)!}>{item.name}</Link> :
        <button key={item.id} aria-pressed={item.slug===activeLibrary.slug} onClick={() => {setError(null);setSelectedLibrary(item.slug);}}>{item.name}</button>)}</div>
      {activePhonePage && <div className="phone-library-titles">
        {phoneVideos.length > 0 && <LibraryVideoLinks videos={phoneVideos} />}
        {activePhonePage.items.length > 0 ? <ExpandableTitles key={activeLibrary.slug} grid portrait={!landscape} video={landscape}
          librarySlug={activeLibrary.slug} title={activeLibrary.name} items={activePhonePage.items} runtime={runtime}
          onPlay={(ref,resume) => navigate(`/player/watch/${encodeURIComponent(ref)}`,{state:{autostart:true,startMode:resume ? "resume" : "beginning",launchToken:browserUuid()}})}/> :
          phoneVideos.length === 0 && <p>{t("No titles in this library yet.")}</p>}
      </div>}
      <Link to={ownPage(activeLibrary) ?? playerLibraryRoute(activeLibrary.slug)}>{t("Browse all {name}", { name: activeLibrary.name })}</Link></>}
    {!favoritesOnly && !query.trim() && !(libraryView && phone && activeLibrary) && <div className="mobile-library-grid" aria-label={t("Your libraries")}>
      {libraries.map(library => <Link key={library.id} to={ownPage(library) ?? playerLibraryRoute(library.slug)} aria-label={library.name}><BrowseIcon name={libraryIcon(library)} /><strong>{library.name}</strong><span>{t("Browse library")} <span aria-hidden="true">›</span></span></Link>)}
      {!libraries.length && !error && <p>{t("Your libraries will appear here when they’re added to this server.")}</p>}
    </div>}
    {showChannels && channels && <YouTubeChannelCards channels={channels} />}
    {error && <p role="alert">{error} <button className="text-button" onClick={() => setRetry(value => value + 1)}>{t("Try again")}</button></p>}
    {loading && <BrowseSkeleton label={favoritesOnly ? t("Loading your list") : t("Searching your library")} />}
    {!loading && result?.totalCount === 0 && !people.length && <div className="empty-note"><BrowseIcon name={favoritesOnly ? "heart" : "search"} /><h2>{favoritesOnly && !query.trim() ? t("Save something for later") : t("No matching titles")}</h2><p>{query.trim() ? t("Try another title or clear your search.") : t("Choose My List on any title to keep it here.")}</p></div>}
    {result && result.libraries.length > 1 && <div className="spec-filters" role="group" aria-label={t("Filter matching libraries")}>
      <button aria-pressed={!libraryFilter} onClick={() => changeParam("library", "")}>{t("All ({count})", { count: result.totalCount })}</button>
      {result.libraries.map(({library, totalCount}) => <button key={library.id} aria-pressed={libraryFilter === library.id} onClick={() => changeParam("library", library.id)}>{library.name} ({totalCount})</button>)}</div>}
    {top && topGroup && <section className="search-top" aria-label={t("Top result")}><h2>{t("Top result")}</h2>{isTelevision(navigator.userAgent) ?
      <BrowseTitle item={top} librarySlug={topGroup.library.slug} runtime={runtime} onPlay={(ref, resume) => navigate(playerWatchRoute(ref), { state: televisionWatchState(resume) })} /> :
      <Link to={playerTitleRoute(topGroup.library.slug,top.titleSlug)}>
        <BrowseArtwork url={top.posterUrl ?? top.backdropUrl} title={top.title}/><span><small>{topGroup.library.name}</small><strong>{top.title}</strong>{top.subtitle && <small>{top.subtitle}</small>}{top.summary && <p>{top.summary}</p>}</span></Link>}</section>}
    <PeopleResults people={people} />
    {groups.map(group => ({...group,items:group === topGroup ? group.items.slice(1) : group.items})).filter(group => group.items.length).map(({ library, items }) => <section key={library.id} className="mobile-results" aria-label={library.name}>
      <h2>{library.name}</h2><ExpandableTitles items={items} librarySlug={library.slug} title={library.name} runtime={runtime} grid portrait
        onPlay={(ref, resume) => navigate(`/player/watch/${encodeURIComponent(ref)}`, { state: { autostart: true, startMode: resume ? "resume" : "beginning", launchToken: browserUuid() } })} />
    </section>)}
    {!favoritesOnly && !loading && result && offset === 0 && <PluginSearchOffers runtime={runtime} query={query.trim()} />}
    {(offset > 0 || result?.libraries.some(library => offset + library.items.length < library.totalCount)) && <nav className="mobile-pagination" aria-label={t("Result pages")}>
      <button className="secondary-button" disabled={loading || offset === 0} onClick={() => changeParam("offset", String(Math.max(0, offset - PAGE_SIZE)))}>{t("Previous")}</button>
      <span>{t("Page {number}", { number: Math.floor(offset / PAGE_SIZE) + 1 })}</span>
      <button className="secondary-button" disabled={loading || !result?.libraries.some(library => offset + library.items.length < library.totalCount)} onClick={() => changeParam("offset", String(offset + PAGE_SIZE))}>{t("Next")}</button>
    </nav>}
  </section>;
}

