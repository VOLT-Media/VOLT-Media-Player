import { useBrowseState } from "./browse-history";
import { useEffect, useRef, useState } from "react";
import { resolveBrowserEndpoint, type LibraryExternalVideo, type PlayerLibraryPage, type PlayerTitleCard } from "@volt/web-foundation";
import { BrowseArtwork } from "./browse";
import { ExpandableTitles } from "./title-preview";
import { SubscriptionsRow, subscriptionsFrom } from "./subscriptions-row";
import { BrowserTransportAdapter } from "./runtime/adapters";
import type { VoltRuntimeLike } from "./runtime/module";

type Attributes = { mediaFeatures?: string[]; metadata?: {genres?: string[]} };
type IndexedTitle = { card: PlayerTitleCard; features: string[]; genres: string[] };

/** The card subtitle names the channel or author for video libraries; years and "Series" are not authors. */
export function cardAuthor(card: Pick<PlayerTitleCard, "subtitle">): string {
  const value = card.subtitle?.trim() ?? "";
  return !value || /^\d{4}(\s*[-–]\s*(\d{4})?)?$/.test(value) || /^(series|movie|film)$/i.test(value) ? "" : value;
}

/** Upload-date choices: recent windows, or a year. */
export function uploadedMatches(date: string | null | undefined, filter: string, today = new Date()) {
  if (!filter) return true;
  if (!date) return false;
  if (/^\d{4}$/.test(filter)) return date.startsWith(filter);
  const days = filter === "week" ? 7 : filter === "month" ? 31 : filter === "year" ? 365 : 0;
  const cutoff = new Date(Date.UTC(today.getFullYear(), today.getMonth(), today.getDate() - days)).toISOString().slice(0, 10);
  return date >= cutoff;
}

export function LibraryVideoLinks({ videos }: { videos: LibraryExternalVideo[] }) {
  return <section className="youtube-library" aria-labelledby="youtube-library-title">
    <h2 id="youtube-library-title">YouTube videos</h2>
    <ul className="library-video-grid">
      {videos.map((video) => <li key={video.id}>
        <a className="browse-title" href={video.url} target="_blank" rel="noreferrer"
          aria-label={`${video.title} (opens on YouTube)`}>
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

export function LibraryBrowser({page, runtime, onPlay, onFiltering}: {
  page:PlayerLibraryPage; runtime:VoltRuntimeLike; onPlay:(ref:string,resume:boolean)=>void; onFiltering:(active:boolean)=>void;
}) {
  const [unwatched,setUnwatched] = useBrowseState("library:unwatched:" + page.library.slug, false);
  const [fourK,setFourK] = useBrowseState("library:fourK:" + page.library.slug, false);
  const [genre,setGenre] = useBrowseState("library:genre:" + page.library.slug, "");
  const [sort,setSort] = useBrowseState("library:sort:" + page.library.slug, "");
  const [letter,setLetter] = useBrowseState("library:letter:" + page.library.slug, "");
  const [author,setAuthor] = useBrowseState("library:author:" + page.library.slug, "");
  const [uploaded,setUploaded] = useBrowseState("library:uploaded:" + page.library.slug, "");
  // Channel libraries load every title up front so the Subscriptions row lists every channel.
  const [wantIndex,setWantIndex] = useState(() => page.items.some(card => !!cardAuthor(card)));
  const [error,setError] = useState("");
  const [retry,setRetry] = useState(0);
  const [index,setIndex] = useState<IndexedTitle[] | null>(null);
  const metadataIndexed = useRef(false);
  const [limit,setLimit] = useBrowseState(["library-limit",page.library.slug,unwatched,fourK,genre,sort,letter,author,uploaded].join("|"),60);
  const filtering = !!(unwatched || fourK || genre || sort || letter || author || uploaded);
  const needsMetadata = fourK || !!genre;
  useEffect(() => { onFiltering(filtering); }, [filtering, onFiltering]);
  useEffect(() => {
    // The Author list needs every title, so opening it loads the index too.
    if (!filtering && !wantIndex) { setIndex(null); setError(""); return; }
    let active = true;
    if (needsMetadata && !metadataIndexed.current) setIndex(null);
    setError("");
    async function load() {
      const rows:IndexedTitle[] = [];
      const transport = new BrowserTransportAdapter(resolveBrowserEndpoint());
      let offset = 0;
      while (active) {
        const batch = await runtime.loadPlayerLibrary(page.library.slug,{limit:60,offset}) as {playerLibrary?:PlayerLibraryPage};
        if (!active) return;
        const items = batch.playerLibrary?.items ?? [];
        for (let start=0; start<items.length && active; start+=12) {
          const part = items.slice(start,start+12);
          let data: Record<string, Attributes | null> = {};
          if (needsMetadata) {
            const variables: Record<string,string> = {library:page.library.slug};
            const declarations = ["$library:String!"];
            const selections = part.map((item,i) => {
              declarations.push(`$slug${i}:String!`); variables[`slug${i}`] = item.titleSlug;
              return `t${i}:playerTitle(librarySlug:$library,titleSlug:$slug${i}){mediaFeatures metadata}`;
            });
            const raw = await transport.execute({query:`query LibraryAttributes(${declarations.join(",")}){${selections.join(" ")}}`, variables, access_token: runtime.authSnapshot().access_token}) as {data?:typeof data; errors?:unknown[]};
            if (!raw.data || raw.errors?.length) throw new Error("Title metadata could not load.");
            data = raw.data;
          }
          part.forEach((card,i) => rows.push({card,features:data[`t${i}`]?.mediaFeatures ?? [],genres:data[`t${i}`]?.metadata?.genres ?? []}));
        }
        offset += items.length;
        if (items.length === 0 || offset >= (batch.playerLibrary?.totalCount ?? 0)) break;
      }
      if (active) { metadataIndexed.current = needsMetadata; setIndex(rows); }
    }
    void load().catch(() => { if (active) setError("The library filters could not load."); });
    return () => { active = false; };
  }, [runtime,page.library.slug,page.items,page.totalCount,filtering || wantIndex,needsMetadata,retry]);
  let visible = (index ?? []).filter(({card,features,genres}) => (!unwatched || !card.userData?.played) && (!fourK || features.includes("4K")) && (!genre || genre === "*" || genres.includes(genre)) && (!letter || card.title.toLocaleUpperCase().startsWith(letter)) && (!author || cardAuthor(card) === author) && uploadedMatches(card.releaseDate, uploaded)).map(row=>row.card);
  // Undated videos go last whichever way the dates run.
  const byDate = (a:PlayerTitleCard,b:PlayerTitleCard) => !a.releaseDate ? (b.releaseDate ? 1 : 0) : !b.releaseDate ? -1 : (sort === "newest" ? b.releaseDate.localeCompare(a.releaseDate) : a.releaseDate.localeCompare(b.releaseDate));
  if(sort) visible = visible.sort((a,b) => sort === "newest" || sort === "oldest" ? byDate(a,b) || a.title.localeCompare(b.title) : sort === "az" ? a.title.localeCompare(b.title) : b.title.localeCompare(a.title));
  const genres = [...new Set(index?.flatMap(item=>item.genres))].sort();
  const authors = [...new Set([...(index?.map(row=>row.card) ?? []), ...page.items].map(cardAuthor).filter(Boolean))].sort((a,b)=>a.localeCompare(b));
  const loadAuthors = () => { if (!index) setWantIndex(true); };
  const dated = [...(index?.map(row=>row.card) ?? []), ...page.items].some(card => !!card.releaseDate);
  const uploadYears = [...new Set((index ?? []).map(row=>row.card.releaseDate?.slice(0,4)).filter((year): year is string => !!year))].sort().reverse();
  const subscriptions = subscriptionsFrom(index?.map(row=>row.card) ?? page.items, cardAuthor);
  const landscape = page.library.collectionType === "youtube";
  return <><SubscriptionsRow subscriptions={subscriptions} selected={author} onSelect={setAuthor} />
  <div className="spec-filters library-filters" aria-label="Library filters" role="group">
    <button aria-pressed={!filtering} onClick={() => {setUnwatched(false);setFourK(false);setGenre("");setLetter("");setSort("");setAuthor("");setUploaded("");}}>All</button>
    <button aria-pressed={unwatched} onClick={() => setUnwatched(!unwatched)}>Unwatched</button>
    <button aria-pressed={fourK} onClick={() => setFourK(!fourK)}>4K</button>
    {authors.length > 0 && <label><span>Author</span> <select value={author} onChange={e=>setAuthor(e.target.value)} onFocus={loadAuthors} onPointerDown={loadAuthors}><option value="">Any</option>{authors.map(value=><option key={value}>{value}</option>)}</select></label>}
    <label><span>Genre</span> <select value={genre} onChange={e=>setGenre(e.target.value)}><option value="">Any</option><option value="*">Browse genres</option>{genres.map(value=><option key={value}>{value}</option>)}</select></label>
    {dated && <label><span>Uploaded</span> <select value={uploaded} onChange={e=>setUploaded(e.target.value)} onFocus={loadAuthors} onPointerDown={loadAuthors}><option value="">Any time</option><option value="week">Past week</option><option value="month">Past month</option><option value="year">Past year</option>{uploadYears.map(year=><option key={year} value={year}>{year}</option>)}</select></label>}
    <label><span>Sort</span> <select value={sort} onChange={e=>setSort(e.target.value)}><option value="">Library order</option>{dated && <><option value="newest">Newest first</option><option value="oldest">Oldest first</option></>}<option value="az">Title A–Z</option><option value="za">Title Z–A</option></select></label>
    <label className="library-jump"><span>Jump to</span> <select value={letter} onChange={e=>setLetter(e.target.value)}><option value="">Any letter</option>{Array.from("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789",ch=><option key={ch}>{ch}</option>)}</select></label>
  </div>
  {error && <p role="alert">{error} <button onClick={()=>setRetry(n=>n+1)}>Retry</button></p>}
  {filtering && !error && !index && <p role="status">Filtering library…</p>}
  {filtering && index && <p role="status">{visible.length} matching {visible.length === 1 ? "title" : "titles"}</p>}
  <div className="library-catalog-grid"><ExpandableTitles title={page.library.name} items={filtering ? visible.slice(0,limit) : page.items} librarySlug={page.library.slug} runtime={runtime} onPlay={onPlay} grid portrait={!landscape} video={landscape} />
    <nav className="library-alphabet" aria-label="Titles by initial letter">{Array.from("ABCDEFGHIJKLMNOPQRSTUVWXYZ",ch=><button key={ch} aria-pressed={letter===ch} onClick={()=>setLetter(letter===ch ? "" : ch)}>{ch}</button>)}</nav></div>
  {filtering && visible.length > limit && <button className="secondary-button" onClick={()=>setLimit(n=>n+60)}>Show more titles</button>}</>;
}

