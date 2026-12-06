import { useEffect, useState } from "react";
import { resolveBrowserEndpoint, type PlayerLibraryPage, type PlayerTitleCard } from "@volt/web-foundation";
import { ExpandableTitles } from "./title-preview";
import { BrowserTransportAdapter } from "./runtime/adapters";
import type { VoltRuntimeLike } from "./runtime/module";

type Attributes = { mediaFeatures?: string[]; metadata?: {genres?: string[]} };
type IndexedTitle = { card: PlayerTitleCard; features: string[]; genres: string[] };

export function LibraryBrowser({page, runtime, onPlay, onFiltering}: {
  page:PlayerLibraryPage; runtime:VoltRuntimeLike; onPlay:(ref:string,resume:boolean)=>void; onFiltering:(active:boolean)=>void;
}) {
  const [unwatched,setUnwatched] = useState(false);
  const [fourK,setFourK] = useState(false);
  const [genre,setGenre] = useState("");
  const [sort,setSort] = useState("");
  const [letter,setLetter] = useState("");
  const [error,setError] = useState("");
  const [retry,setRetry] = useState(0);
  const [index,setIndex] = useState<IndexedTitle[] | null>(null);
  const [limit,setLimit] = useState(60);
  const filtering = !!(unwatched || fourK || genre || sort || letter);
  const needsMetadata = fourK || !!genre;
  useEffect(() => { onFiltering(filtering); }, [filtering, onFiltering]);
  useEffect(() => { setLimit(60); }, [unwatched,fourK,genre,sort,letter]);
  useEffect(() => {
    if (!filtering) { setIndex(null); setError(""); return; }
    let active = true;
    setIndex(null); setError("");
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
      if (active) setIndex(rows);
    }
    void load().catch(() => { if (active) setError("The library filters could not load."); });
    return () => { active = false; };
  }, [runtime,page.library.slug,page.totalCount,filtering,needsMetadata,retry]);
  let visible = (index ?? []).filter(({card,features,genres}) => (!unwatched || !card.userData?.played) && (!fourK || features.includes("4K")) && (!genre || genre === "*" || genres.includes(genre)) && (!letter || card.title.toLocaleUpperCase().startsWith(letter))).map(row=>row.card);
  if(sort) visible = visible.sort((a,b) => sort === "az" ? a.title.localeCompare(b.title) : b.title.localeCompare(a.title));
  const genres = [...new Set(index?.flatMap(item=>item.genres))].sort();
  return <><div className="spec-filters library-filters" aria-label="Library filters" role="group">
    <button aria-pressed={!filtering} onClick={() => {setUnwatched(false);setFourK(false);setGenre("");setLetter("");setSort("");}}>All</button>
    <button aria-pressed={unwatched} onClick={() => setUnwatched(!unwatched)}>Unwatched</button>
    <button aria-pressed={fourK} onClick={() => setFourK(!fourK)}>4K</button>
    <label>Genre <select value={genre} onChange={e=>setGenre(e.target.value)}><option value="">Any</option><option value="*">Browse genres</option>{genres.map(value=><option key={value}>{value}</option>)}</select></label>
    <label>Sort <select value={sort} onChange={e=>setSort(e.target.value)}><option value="">Library order</option><option value="az">Title A–Z</option><option value="za">Title Z–A</option></select></label>
    <label>Jump to <select value={letter} onChange={e=>setLetter(e.target.value)}><option value="">Any letter</option>{Array.from("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789",ch=><option key={ch}>{ch}</option>)}</select></label>
  </div>
  {error && <p role="alert">{error} <button onClick={()=>setRetry(n=>n+1)}>Retry</button></p>}
  {filtering && !error && !index && <p role="status">Filtering library…</p>}
  {filtering && index && <p role="status">{visible.length} matching {visible.length === 1 ? "title" : "titles"}</p>}
  <div className="library-catalog-grid"><ExpandableTitles title={page.library.name} items={filtering ? visible.slice(0,limit) : page.items} librarySlug={page.library.slug} runtime={runtime} onPlay={onPlay} grid portrait />
    <nav className="library-alphabet" aria-label="Titles by initial letter">{Array.from("ABCDEFGHIJKLMNOPQRSTUVWXYZ",ch=><button key={ch} aria-pressed={letter===ch} onClick={()=>setLetter(letter===ch ? "" : ch)}>{ch}</button>)}</nav></div>
  {filtering && visible.length > limit && <button className="secondary-button" onClick={()=>setLimit(n=>n+60)}>Show more titles</button>}</>;
}

