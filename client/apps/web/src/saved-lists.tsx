import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Link, useNavigate, useParams } from "react-router-dom";
import { playerTitleRoute } from "@volt/web-foundation";
import { BackLink } from "./browse-history";
import { BrowseArtwork } from "./browse";
import { isTelevision, isTelevisionBackKey } from "./device";
import { BrowseSkeleton } from "./loading";
import { usePageTitle } from "./page-title";
import type { VoltRuntimeLike } from "./runtime/module";
import "./saved-lists.css";

export type SavedListKind = "collection" | "playlist";
export type SavedTitle = {
  itemId: string; kind: "MOVIE" | "SERIES" | "EPISODE"; title: string; episodeTitle: string | null; subtitle: string | null;
  posterUrl: string | null; librarySlug: string; titleSlug: string; seasonSlug: string | null; playableRef: string | null;
};
export type SavedList = {
  id: string; name: string; updatedAtMs: number; itemIds: string[]; titles: SavedTitle[];
  /** Playlists only: entries can repeat a title, so each has its own id. */
  items?: { id: string; itemId: string; position: number }[];
};
export type SavedLists = { collections: SavedList[]; playlists: SavedList[] };

export const COLLECTIONS_ROUTE = "/player/collections";
export const COLLECTION_ROUTE = `${COLLECTIONS_ROUTE}/:listId`;
export const PLAYLIST_ROUTE = `${COLLECTIONS_ROUTE}/playlist/:listId`;
export const savedListRoute = (kind: SavedListKind, id: string) =>
  `${COLLECTIONS_ROUTE}/${kind === "playlist" ? "playlist/" : ""}${encodeURIComponent(id)}`;

const NAME_LIMIT = 128;
const capitalised = (text: string) => text[0].toUpperCase() + text.slice(1);
const countLabel = (count: number) => `${count} ${count === 1 ? "title" : "titles"}`;
/** Jellyfin apps save bare ids where Volt saves `movie:<id>`; both mean the same title. */
const bareId = (itemId: string) => itemId.slice(itemId.indexOf(":") + 1);
/** The ids under which a list already holds a title. */
const savedIds = (list: SavedList, itemRef: string) => list.itemIds.filter(id => bareId(id) === bareId(itemRef));

/** The mutation, and its input, for each change that both kinds of list support. */
const changes = {
  create: (kind: SavedListKind, name: string, itemIds: string[]) => [kind === "playlist" ? "createPlaylist" : "createCollection", { name, itemIds }] as const,
  rename: (kind: SavedListKind, id: string, name: string) => kind === "playlist"
    ? ["updatePlaylist", { playlistId: id, name }] as const : ["renameCollection", { collectionId: id, name }] as const,
  add: (kind: SavedListKind, id: string, itemIds: string[]) => kind === "playlist"
    ? ["addPlaylistItems", { playlistId: id, itemIds }] as const : ["addCollectionItems", { collectionId: id, itemIds }] as const,
  /** For a playlist, `ids` can be entries or titles. */
  remove: (kind: SavedListKind, id: string, ids: string[]) => kind === "playlist"
    ? ["removePlaylistItems", { playlistId: id, entryIds: ids }] as const : ["removeCollectionItems", { collectionId: id, itemIds: ids }] as const,
  delete: (kind: SavedListKind, id: string) => [kind === "playlist" ? "deletePlaylist" : "deleteCollection", id] as const,
};

async function change(runtime: VoltRuntimeLike, [operation, input]: readonly [string, unknown]) {
  const result = await runtime.changeSavedList!(operation, input) as Record<string, { id: string; name: string; itemIds: string[] }>;
  return result[operation];
}

/** A small window over the page. It keeps focus inside and gives it back to what opened it. */
export function SavedDialog({ label, onClose, children }: { label: string; onClose: () => void; children: ReactNode }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const element = dialog.current!;
    const opener = document.activeElement;
    if (element.showModal) element.showModal(); else element.setAttribute("open", "");
    element.querySelector<HTMLElement>("[data-autofocus]")?.focus();
    return () => {
      if (element.close) element.close();
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus({ preventScroll: true });
    };
  }, []);
  return createPortal(<dialog ref={dialog} className="saved-dialog" aria-label={label}
    onCancel={event => { event.preventDefault(); onClose(); }}
    onClick={event => { event.stopPropagation(); if (event.target === event.currentTarget) onClose(); }}
    onKeyDown={event => {
      // Backspace still edits a name; it only means Back on a remote elsewhere.
      const typing = event.target instanceof HTMLInputElement && event.key !== "Escape";
      if (typing || !isTelevisionBackKey(event)) return;
      event.preventDefault(); event.stopPropagation(); onClose();
    }}>
    <div className="saved-dialog-body">{children}</div>
  </dialog>, document.querySelector(".browse-shell") ?? document.querySelector(".volt-presentation") ?? document.body);
}

function NameForm({ kind, initial = "", action, onSubmit, onCancel }: {
  kind: SavedListKind; initial?: string; action: string; onSubmit: (name: string) => Promise<void>; onCancel: () => void;
}) {
  const [name, setName] = useState(initial);
  const [saving, setSaving] = useState(false);
  const [failed, setFailed] = useState(false);
  const field = useRef<HTMLInputElement>(null);
  const id = useId();
  useEffect(() => { field.current?.focus(); field.current?.select(); }, []);
  async function submit(event: FormEvent) {
    event.preventDefault(); event.stopPropagation();
    if (saving || !name.trim()) return;
    setSaving(true); setFailed(false);
    try { await onSubmit(name.trim()); } catch { setFailed(true); setSaving(false); }
  }
  return <form className="saved-name-form" onSubmit={event => void submit(event)}>
    <label htmlFor={id}>{capitalised(kind)} name</label>
    <input ref={field} id={id} type="text" value={name} maxLength={NAME_LIMIT} autoComplete="off" enterKeyHint="done" onChange={event => setName(event.target.value)} />
    {failed ? <p role="alert" className="saved-error">That couldn’t be saved. Try again.</p> : null}
    <div className="saved-dialog-actions">
      <button type="submit" className="primary-button" disabled={!name.trim()} aria-busy={saving}>{action}</button>
      <button type="button" className="secondary-button" onClick={onCancel}>Cancel</button>
    </div>
  </form>;
}

/** Puts a movie, show or episode in collections and playlists, or takes it out again. */
export function AddToButton({ runtime, itemRef, title, compact = false }: {
  runtime: VoltRuntimeLike; itemRef: string; title: string; compact?: boolean;
}) {
  const [open, setOpen] = useState(false);
  if (!runtime.loadSavedLists || !runtime.changeSavedList) return null;
  return <>
    <button type="button" className={compact ? "watched-toggle add-to-toggle" : "secondary-button add-to-button"} aria-haspopup="dialog"
      aria-label={compact ? `Add ${title} to a playlist` : `Add ${title} to a collection or playlist`} title={compact ? "Add to playlist" : undefined}
      onClick={() => setOpen(true)}>
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true"><path d="M4 6h11M4 11h11M4 16h6M17 13v8M13 17h8" /></svg>{compact ? null : "Add to…"}
    </button>
    {open ? <AddToDialog runtime={runtime} itemRef={itemRef} title={title} onClose={() => setOpen(false)} /> : null}
  </>;
}

function AddToDialog({ runtime, itemRef, title, onClose }: { runtime: VoltRuntimeLike; itemRef: string; title: string; onClose: () => void }) {
  const [lists, setLists] = useState<SavedLists | null>(null);
  const [failed, setFailed] = useState<"load" | "save" | null>(null);
  const [saving, setSaving] = useState<string | null>(null);
  const [naming, setNaming] = useState<SavedListKind | null>(null);
  const body = useRef<HTMLDivElement>(null);
  // Collections group movies and shows; playlists hold what can be played in order.
  const kinds = (["collection", "playlist"] as const).filter(kind =>
    kind === "collection" ? !itemRef.startsWith("episode:") : !itemRef.startsWith("series:"));
  const load = useCallback(async () => {
    setFailed(null);
    try { setLists(await runtime.loadSavedLists!()); } catch { setFailed("load"); }
  }, [runtime]);
  useEffect(() => { void load(); }, [load]);
  const ready = lists !== null;
  useEffect(() => { if (ready && !naming) body.current?.querySelector<HTMLElement>("button")?.focus(); }, [ready, naming]);

  const update = (kind: SavedListKind, id: string, itemIds: string[]) => setLists(current => current && ({
    ...current, [`${kind}s`]: current[`${kind}s`].map(list => list.id === id ? { ...list, itemIds } : list),
  }));
  async function toggle(kind: SavedListKind, list: SavedList) {
    if (saving) return;
    const held = savedIds(list, itemRef);
    setSaving(list.id); setFailed(null);
    update(kind, list.id, held.length ? list.itemIds.filter(id => !held.includes(id)) : [...list.itemIds, itemRef]);
    try {
      const saved = await change(runtime, held.length ? changes.remove(kind, list.id, held) : changes.add(kind, list.id, [itemRef]));
      update(kind, list.id, saved.itemIds);
    } catch { update(kind, list.id, list.itemIds); setFailed("save"); }
    finally { setSaving(null); }
  }
  return <SavedDialog label={`Add ${title} to`} onClose={onClose}>
    <h2>Add to</h2><p className="saved-dialog-title">{title}</p>
    {naming ? <NameForm kind={naming} action="Create and add" onCancel={() => setNaming(null)} onSubmit={async name => {
      const made = await change(runtime, changes.create(naming, name, [itemRef]));
      setLists(current => current && ({ ...current, [`${naming}s`]: [{ ...made, titles: [], updatedAtMs: Date.now() }, ...current[`${naming}s`]] }));
      setNaming(null);
    }} /> : <div ref={body} className="saved-choices">
      {failed === "load" ? <div role="alert"><p>Your lists couldn’t load.</p><button type="button" className="secondary-button" data-autofocus onClick={() => void load()}>Try again</button></div> :
        !lists ? <p role="status">Loading your lists…</p> :
        kinds.map(kind => <section key={kind} aria-label={`${capitalised(kind)}s`}>
          <h3>{capitalised(kind)}s</h3>
          {lists[`${kind}s`].map(list => {
            const held = savedIds(list, itemRef).length > 0;
            return <button type="button" role="checkbox" aria-checked={held} aria-busy={saving === list.id} className="saved-choice" key={list.id} onClick={() => void toggle(kind, list)}>
              <span className="saved-tick" aria-hidden="true">{held ? "✓" : ""}</span><span>{list.name}</span><small>{countLabel(list.itemIds.length)}</small>
            </button>;
          })}
          <button type="button" className="saved-choice saved-new" onClick={() => setNaming(kind)}><span className="saved-tick" aria-hidden="true">+</span><span>New {kind}</span></button>
        </section>)}
      {failed === "save" ? <p role="alert" className="saved-error">That couldn’t be saved. Try again.</p> : null}
      <div className="saved-dialog-actions"><button type="button" className="secondary-button" data-autofocus onClick={onClose}>Done</button></div>
    </div>}
  </SavedDialog>;
}

function ListCover({ list }: { list: SavedList }) {
  const posters = list.titles.filter(title => title.posterUrl);
  // Four posters fill the square; with fewer, one covers it.
  const shown = posters.length >= 4 ? posters.slice(0, 4) : posters.slice(0, 1);
  return <div className={`saved-cover${shown.length === 4 ? " is-grid" : ""}`} aria-hidden="true">
    {shown.length ? shown.map((title, index) => <BrowseArtwork key={index} url={title.posterUrl} title="" />) : <span>{list.name.slice(0, 1).toUpperCase()}</span>}
  </div>;
}

/** Every collection and playlist of this account. */
export function CollectionsPage({ runtime, revision = 0 }: { runtime: VoltRuntimeLike; revision?: number }) {
  const navigate = useNavigate();
  const television = isTelevision(navigator.userAgent);
  const [lists, setLists] = useState<SavedLists | null>(null);
  const [failed, setFailed] = useState(false);
  const [retry, setRetry] = useState(0);
  const [creating, setCreating] = useState<SavedListKind | null>(null);
  useEffect(() => {
    let active = true;
    setFailed(false);
    void (runtime.loadSavedLists?.() ?? Promise.resolve({ collections: [], playlists: [] })).then(result => { if (active) setLists(result); })
      .catch(() => { if (active) setFailed(true); });
    return () => { active = false; };
  }, [runtime, revision, retry]);
  const kinds = lists ? (["collection", "playlist"] as const).filter(kind => lists[`${kind}s`].length) : [];
  return <section className="saved-page">
    <header className="saved-header"><h1>Collections and playlists</h1>
      {lists ? <div className="saved-actions">
        <button type="button" className="secondary-button" data-tv-primary={television && !kinds.length || undefined} onClick={() => setCreating("collection")}>New collection</button>
        <button type="button" className="secondary-button" onClick={() => setCreating("playlist")}>New playlist</button>
      </div> : null}
    </header>
    {failed && !lists ? <div className="error-card" role="alert">Your lists couldn’t load. <button type="button" className="secondary-button" onClick={() => setRetry(value => value + 1)}>Try again</button></div>
      : !lists ? <BrowseSkeleton label="Loading collections and playlists" />
      : kinds.length ? kinds.map((kind, section) => <section key={kind} aria-labelledby={`saved-${kind}s`}><h2 id={`saved-${kind}s`}>{capitalised(kind)}s</h2>
        <div className="saved-grid saved-lists">{lists[`${kind}s`].map((list, index) =>
          <Link className="browse-title" key={list.id} to={savedListRoute(kind, list.id)} data-browse-item={`${kind}:${list.id}`} data-tv-primary={television && section + index === 0 || undefined}>
            <ListCover list={list} /><div className="browse-caption"><strong>{list.name}</strong><span>{countLabel(list.itemIds.length)}</span></div>
          </Link>)}</div>
      </section>)
      : <div className="empty-note"><h2>No collections or playlists yet</h2><p>Group movies and shows in a collection, or line up movies and episodes in a playlist. Make one here, or choose Add to on any title’s page.</p></div>}
    {creating ? <SavedDialog label={`New ${creating}`} onClose={() => setCreating(null)}><h2>New {creating}</h2>
      <NameForm kind={creating} action="Create" onCancel={() => setCreating(null)} onSubmit={async name => {
        const made = await change(runtime, changes.create(creating, name, []));
        setCreating(null);
        navigate(savedListRoute(creating, made.id));
      }} /></SavedDialog> : null}
  </section>;
}

type Entry = { key: string; itemId: string; position: number; title: SavedTitle | undefined };

function entriesOf(list: SavedList): Entry[] {
  const titles = new Map(list.titles.map(title => [title.itemId, title]));
  return list.items
    ? list.items.map(item => ({ key: item.id, itemId: item.itemId, position: item.position, title: titles.get(item.itemId) }))
    : list.itemIds.map((itemId, position) => ({ key: itemId, itemId, position, title: titles.get(itemId) }));
}

/** The player reads the playlist and the entry from the address, so it carries on from there even after a reload. */
const entryRoute = (playlistId: string, entryId: string, playableRef: string) =>
  `/player/watch/${encodeURIComponent(playableRef)}?${new URLSearchParams({ playlist: playlistId, entry: entryId })}`;
const entryTarget = (list: SavedList, kind: SavedListKind, entryId: string, title: SavedTitle, startMode: "resume" | "beginning" = "resume") =>
  kind === "playlist" && title.playableRef
    ? { to: entryRoute(list.id, entryId, title.playableRef), state: { autostart: true, startMode } }
    : { to: playerTitleRoute(title.librarySlug, title.titleSlug), state: undefined };
const heading = (title: SavedTitle) => title.episodeTitle ?? title.title;
const detail = (title: SavedTitle) => [title.episodeTitle ? title.title : null, title.subtitle].filter(Boolean).join(" · ");

/** One collection or playlist, with its name and contents open to change. */
export function SavedListPage({ runtime, kind, revision = 0 }: { runtime: VoltRuntimeLike; kind: SavedListKind; revision?: number }) {
  const { listId = "" } = useParams();
  const navigate = useNavigate();
  const television = isTelevision(navigator.userAgent);
  const [result, setResult] = useState<{ key: string; list: SavedList | null } | null>(null);
  const [failed, setFailed] = useState<"load" | "save" | null>(null);
  const [retry, setRetry] = useState(0);
  const [editing, setEditing] = useState(false);
  const [dialog, setDialog] = useState<"rename" | "delete" | null>(null);
  const saving = useRef(false);
  const deleted = useRef(false);
  // Where focus goes once a moved or removed row has been redrawn.
  const refocus = useRef<{ key: string; control: string } | null>(null);
  const rows = useRef<HTMLOListElement>(null);
  const key = `${kind}:${listId}`;
  useEffect(() => { setEditing(false); setDialog(null); }, [key]);
  useEffect(() => {
    let active = true;
    if (!runtime.loadSavedList || deleted.current) return;
    void runtime.loadSavedList(kind, listId).then(data => {
      if (active && !saving.current) { setResult({ key, list: data[kind] ?? null }); setFailed(current => current === "load" ? null : current); }
    }).catch(() => { if (active) setFailed("load"); });
    return () => { active = false; };
  }, [runtime, kind, listId, key, revision, retry]);
  const loaded = result?.key === key ? result : null;
  const list = loaded?.list;
  usePageTitle(list?.name);
  useLayoutEffect(() => {
    const target = refocus.current;
    if (!target) return;
    refocus.current = null;
    rows.current?.querySelector<HTMLElement>(`[data-entry="${CSS.escape(target.key)}"] [data-control="${target.control}"]`)?.focus({ preventScroll: true });
  }, [list]);

  const entries = list ? entriesOf(list) : [];
  const shown = entries.filter(entry => entry.title);
  const first = kind === "playlist" ? shown.find(entry => entry.title?.playableRef) : undefined;
  const start = list && first?.title ? entryTarget(list, kind, first.key, first.title, "beginning") : null;
  const missing = entries.length - shown.length;

  async function save(next: SavedList, request: readonly [string, unknown]) {
    if (saving.current) return;
    saving.current = true; setFailed(null);
    setResult({ key, list: next });
    try { await change(runtime, request); } catch { setFailed("save"); }
    finally { saving.current = false; setRetry(value => value + 1); }
  }
  function move(entry: Entry, step: -1 | 1) {
    const index = entries.indexOf(entry), other = entries[index + step];
    if (!list?.items || !other || saving.current) return;
    const items = [...list.items];
    [items[index], items[index + step]] = [{ ...items[index + step], position: entry.position }, { ...items[index], position: other.position }];
    refocus.current = { key: entry.key, control: step < 0 ? "up" : "down" };
    void save({ ...list, items }, ["movePlaylistItem", { playlistId: list.id, playlistItemId: entry.key, newIndex: other.position }]);
  }
  function remove(entry: Entry) {
    if (!list || saving.current) return;
    const index = entries.indexOf(entry), neighbour = entries[index + 1] ?? entries[index - 1];
    if (neighbour) refocus.current = { key: neighbour.key, control: "remove" };
    else setEditing(false);
    const items = list.items?.filter(item => item.id !== entry.key);
    void save({ ...list, items, itemIds: items ? items.map(item => item.itemId) : list.itemIds.filter(id => id !== entry.itemId) }, changes.remove(kind, list.id, [entry.key]));
  }

  return <section className="saved-page">
    <BackLink className="back-link" to={COLLECTIONS_ROUTE}>← Collections and playlists</BackLink>
    {failed === "load" && !loaded ? <div className="error-card" role="alert">This {kind} couldn’t load. <button type="button" className="secondary-button" onClick={() => setRetry(value => value + 1)}>Try again</button></div>
      : !loaded ? <BrowseSkeleton label={`Loading ${kind}`} rows={1} />
      : !list ? <div className="empty-note"><h1>{capitalised(kind)} not found</h1><p>It may have been deleted.</p></div>
      : <>
        <header className="saved-header"><div><h1>{list.name}</h1><p>{capitalised(kind)} · {countLabel(entries.length)}</p></div>
          <div className="saved-actions">
            {start && !editing ? <Link className="primary-button" to={start.to} state={start.state} data-tv-primary={television || undefined}><span aria-hidden="true">▶</span> Play</Link> : null}
            {entries.length ? <button type="button" className={editing ? "primary-button" : "secondary-button"} aria-pressed={editing} onClick={() => setEditing(value => !value)}>{editing ? "Done" : "Edit"}</button> : null}
            <button type="button" className="secondary-button" onClick={() => setDialog("rename")}>Rename</button>
            <button type="button" className="secondary-button saved-danger" onClick={() => setDialog("delete")}>Delete</button>
          </div>
        </header>
        {failed === "save" ? <p role="alert" className="saved-error">That change couldn’t be saved, so the {kind} is as it was. Try again.</p> : null}
        {!entries.length ? <div className="empty-note"><h2>Nothing here yet</h2><p>Open a {kind === "playlist" ? "movie or episode" : "movie or show"} and choose Add to.</p></div>
          : editing || kind === "playlist" ? <ol ref={rows} className={`saved-rows${editing ? " is-editing" : ""}`}>{(editing ? entries : shown).map((entry, index, all) => {
            const { title } = entry, target = title && entryTarget(list, kind, entry.key, title), name = title ? heading(title) : "Unavailable title";
            const copy = <><div className="saved-row-art"><BrowseArtwork url={title?.posterUrl} title={name} /></div>
              <span className="saved-row-copy"><strong>{name}</strong><small>{title ? detail(title) : "Removed from the library, or not available to you"}</small></span></>;
            return <li key={entry.key} data-entry={entry.key}>
              {kind === "playlist" ? <span className="saved-row-number" aria-hidden="true">{index + 1}</span> : null}
              {target && !editing ? <Link className="saved-row-main" to={target.to} state={target.state} aria-label={`Play ${name}`} data-browse-item={entry.key}>{copy}</Link>
                : <div className="saved-row-main">{copy}</div>}
              {editing ? <div className="saved-row-actions">
                {kind === "playlist" ? <>
                  <button type="button" className="watched-toggle" data-control="up" aria-label={`Move ${name} up`} aria-disabled={index === 0} onClick={() => move(entry, -1)}><span aria-hidden="true">↑</span></button>
                  <button type="button" className="watched-toggle" data-control="down" aria-label={`Move ${name} down`} aria-disabled={index === all.length - 1} onClick={() => move(entry, 1)}><span aria-hidden="true">↓</span></button>
                </> : null}
                <button type="button" className="watched-toggle" data-control="remove" aria-label={`Remove ${name}`} onClick={() => remove(entry)}><span aria-hidden="true">×</span></button>
              </div> : null}
            </li>;
          })}</ol>
          : <div className="saved-grid">{shown.map(({ title, key: entryKey }, index) => title ? <Link className="browse-title" key={entryKey} to={entryTarget(list, kind, entryKey, title).to}
              data-browse-item={entryKey} data-tv-primary={television && index === 0 || undefined}>
              <BrowseArtwork url={title.posterUrl} title={heading(title)} /><div className="browse-caption"><strong>{heading(title)}</strong><span>{detail(title)}</span></div>
            </Link> : null)}</div>}
        {missing && !editing ? <p className="saved-missing">{countLabel(missing)} {missing === 1 ? "isn’t" : "aren’t"} available right now. Choose Edit to see or remove {missing === 1 ? "it" : "them"}.</p> : null}
        {dialog === "rename" ? <SavedDialog label={`Rename ${list.name}`} onClose={() => setDialog(null)}><h2>Rename {kind}</h2>
          <NameForm kind={kind} initial={list.name} action="Save" onCancel={() => setDialog(null)} onSubmit={async name => {
            const saved = await change(runtime, changes.rename(kind, list.id, name));
            setResult({ key, list: { ...list, name: saved.name } });
            setDialog(null);
          }} /></SavedDialog> : null}
        {dialog === "delete" ? <DeleteDialog kind={kind} name={list.name} onClose={() => setDialog(null)} onDelete={async () => {
          // The page stops asking for a list it is about to remove.
          deleted.current = true;
          try { await change(runtime, changes.delete(kind, list.id)); } catch (reason) { deleted.current = false; throw reason; }
          navigate(COLLECTIONS_ROUTE, { replace: true });
        }} /> : null}
      </>}
  </section>;
}

function DeleteDialog({ kind, name, onClose, onDelete }: { kind: SavedListKind; name: string; onClose: () => void; onDelete: () => Promise<void> }) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  return <SavedDialog label={`Delete ${name}?`} onClose={onClose}>
    <h2>Delete “{name}”?</h2><p>The {kind} goes away for good. Everything in it stays in your library.</p>
    {failed ? <p role="alert" className="saved-error">It couldn’t be deleted. Try again.</p> : null}
    <div className="saved-dialog-actions">
      <button type="button" className="secondary-button" data-autofocus onClick={onClose}>Keep it</button>
      <button type="button" className="secondary-button saved-danger" aria-busy={busy} onClick={() => {
        if (busy) return;
        setBusy(true); setFailed(false);
        void onDelete().catch(() => { setFailed(true); setBusy(false); });
      }}>Delete {kind}</button>
    </div>
  </SavedDialog>;
}
