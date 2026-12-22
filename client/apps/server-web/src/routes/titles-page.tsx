import { rich } from "@volt/web-ui";
import { locale, msg, plural, t } from "@volt/web-foundation";
import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useSearchParams } from "react-router-dom";
import { useQuery, type AnyVariables } from "urql";

import type { AuthSnapshot } from "@volt/web-foundation";

import { expectGraphqlResult, graphqlErrorMessage } from "../graphql";
import { useReexecuteOnInvalidation } from "../invalidation";
import { isAdmin } from "../permissions";
import { useHandleGraphqlError, useSessionClient } from "../session";
import { AdminSkeleton, EmptyCatalogState, PageSection, Panel, StatusChip } from "../ui";
import "./titles-page.css";

export const ADMIN_TITLES_ROUTE = "/admin/titles";
const PAGE_SIZE = 60;
/** The most titles the server lists for one request. */
const MAX_LISTED = 200;
const MAX_UPLOAD_BYTES = 20 * 1024 * 1024;

type Slot = "POSTER" | "BACKGROUND";
type Reference = { namespace: string; value: string };

type TitleRow = {
  kind: "MOVIE" | "SERIES";
  id: string;
  libraryName: string;
  title: string;
  year: number | null;
  posterUrl: string | null;
  provider: string | null;
  usesFileDetails: boolean;
};

type Title = {
  kind: "MOVIE" | "SERIES";
  id: string;
  title: string;
  sortTitle: string | null;
  summary: string | null;
  year: number | null;
  genres: string[];
  posterUrl: string | null;
  backgroundUrl: string | null;
  provider: string | null;
  references: Reference[];
  matchIsFixed: boolean;
  usesFileDetails: boolean;
  editedFields: string[];
  files: string[];
  fileCount: number;
  suggestedSearch: string;
  suggestedYear: number | null;
};

type Match = {
  reference: Reference;
  title: string;
  originalTitle: string | null;
  year: number | null;
  overview: string | null;
  posterUrl: string | null;
};

type ArtworkOption = { slot: Slot; url: string; previewUrl: string; language: string | null; width: number | null; height: number | null };

export type Sources = {
  smgConfigured: boolean;
  smgReady: boolean;
  smgMessage: string;
  tmdbReady: boolean;
  tmdbKeySource: "ENVIRONMENT" | "SAVED" | "BUILT_IN" | null;
};

const TITLE_FIELDS = `kind id title sortTitle summary year genres posterUrl backgroundUrl provider
  references { namespace value } matchIsFixed usesFileDetails editedFields files fileCount
  suggestedSearch suggestedYear`;
const SOURCE_FIELDS = "smgConfigured smgReady smgMessage tmdbReady tmdbKeySource";

export const TITLES_QUERY = `query AdminTitles($input: AdminTitlesInput!) {
  adminTitles(input: $input) { total items { kind id libraryName title year posterUrl provider usesFileDetails } }
}`;
export const TITLE_QUERY = `query AdminTitle($id: String!) { adminTitle(id: $id) { ${TITLE_FIELDS} } }`;
export const SOURCES_QUERY = `query MetadataSources { metadataSources { ${SOURCE_FIELDS} } }`;
export const MATCHES_QUERY = `query SearchTitleMatches($id: String!, $query: String!, $year: Int) {
  searchTitleMatches(id: $id, query: $query, year: $year) {
    title originalTitle year overview posterUrl reference { namespace value }
  }
}`;
export const ARTWORK_QUERY = `query TitleArtworkOptions($id: String!) {
  titleArtworkOptions(id: $id) { slot url previewUrl language width height }
}`;
export const MATCH_MUTATION = `mutation MatchTitle($id: String!, $reference: TitleReferenceInput) {
  title: matchTitle(id: $id, reference: $reference) { ${TITLE_FIELDS} }
}`;
export const RESET_MATCH_MUTATION = `mutation ResetTitleMatch($id: String!) {
  title: resetTitleMatch(id: $id) { ${TITLE_FIELDS} }
}`;
export const SET_ARTWORK_MUTATION = `mutation SetTitleArtwork($id: String!, $slot: ArtworkSlotType!, $url: String!) {
  title: setTitleArtwork(id: $id, slot: $slot, url: $url) { ${TITLE_FIELDS} }
}`;
export const RESET_ARTWORK_MUTATION = `mutation ResetTitleArtwork($id: String!) {
  title: resetTitleArtwork(id: $id) { ${TITLE_FIELDS} }
}`;
export const UPDATE_DETAILS_MUTATION = `mutation UpdateTitleDetails($id: String!, $input: UpdateTitleDetailsInput!) {
  title: updateTitleDetails(id: $id, input: $input) { ${TITLE_FIELDS} }
}`;
export const TMDB_KEY_MUTATION = `mutation SetTmdbApiKey($key: String) {
  setTmdbApiKey(key: $key) { ${SOURCE_FIELDS} }
}`;

const FIELD_LABELS: Record<string, string> = {
  title: msg("title"), sort_title: msg("sort title"), summary: msg("description"), year: msg("year"), genres: msg("genres"), poster: msg("artwork"),
};

function fieldLabel(field: string): string {
  const label = FIELD_LABELS[field];
  return label ? t(label) : field;
}

export function TitlesPage({ auth }: { auth: AuthSnapshot }) {
  const [params, setParams] = useSearchParams();
  const openId = params.get("item");
  const [typed, setTyped] = useState("");
  const [search, setSearch] = useState("");
  const [kind, setKind] = useState<"" | TitleRow["kind"]>("");
  const [needsMatch, setNeedsMatch] = useState(false);
  const [limit, setLimit] = useState(PAGE_SIZE);

  // Search once typing pauses, not on every key.
  useEffect(() => {
    const timer = setTimeout(() => { setSearch(typed.trim()); setLimit(PAGE_SIZE); }, 300);
    return () => clearTimeout(timer);
  }, [typed]);

  const [result, reload] = useQuery<{ adminTitles: { total: number; items: TitleRow[] } }>({
    query: TITLES_QUERY,
    variables: { input: { search: search || null, kind: kind || null, needsMatch, limit } },
    requestPolicy: "network-only",
  });
  useHandleGraphqlError(result.error);
  useReexecuteOnInvalidation(["library", "artwork"], reload);

  const page = result.data?.adminTitles;
  const filtered = Boolean(search || kind || needsMatch);
  const open = (id: string | null) => setParams(current => {
    const next = new URLSearchParams(current);
    if (id) next.set("item", id); else next.delete("item");
    return next;
  }, { replace: id === null });

  return <PageSection title={t("Titles & artwork")} description={t("Fix a wrong match, choose another poster, or edit a description.")}>
    <SourcesPanel canEdit={isAdmin(auth)} />
    <Panel title={t("Films and shows")}>
      <div className="titles-filters">
        <label>{t("Search")}<input type="search" value={typed} placeholder={t("Title")} onChange={event => setTyped(event.target.value)} /></label>
        <label>{t("Type")}<select value={kind} onChange={event => { setKind(event.target.value as typeof kind); setLimit(PAGE_SIZE); }}>
          <option value="">{t("Films and shows")}</option><option value="MOVIE">{t("Films")}</option><option value="SERIES">{t("Shows")}</option>
        </select></label>
        <label className="toggle-row"><input type="checkbox" checked={needsMatch}
          onChange={event => { setNeedsMatch(event.target.checked); setLimit(PAGE_SIZE); }} /><span>{t("Only titles that need a match")}</span></label>
      </div>
      {result.error && <div className="error-card" role="alert">{graphqlErrorMessage(result.error)}</div>}
      {!page && result.fetching && <AdminSkeleton label={t("Loading titles…")} />}
      {page?.items.length === 0 && (filtered
        ? <EmptyCatalogState title={needsMatch && !search ? t("Every title has a match") : t("No titles found")} body={needsMatch && !search ? t("Nothing here needs fixing.") : t("Try another name or clear the filters.")} />
        : <EmptyCatalogState title={t("No titles yet")} body={t("Films and shows appear here once a library has been scanned.")} />)}
      {page && page.total > 0 && <p className="muted-copy titles-count" role="status">{countLabel(page.total, needsMatch)}</p>}
      {page && page.items.length > 0 && <ul className="titles-grid" aria-label={t("Titles")}>
        {page.items.map(item => <li key={item.id}>
          <button type="button" className="title-card" onClick={() => open(item.id)}>
            <Poster url={item.posterUrl} title={item.title} />
            <strong>{item.title}</strong>
            <small>{[item.year, item.libraryName].filter(Boolean).join(" · ")}</small>
            {!item.provider && (item.usesFileDetails ? <StatusChip>{t("File details")}</StatusChip> : <StatusChip tone="warn">{t("Needs a match")}</StatusChip>)}
          </button>
        </li>)}
      </ul>}
      {page && page.items.length < page.total && (limit < MAX_LISTED
        ? <button type="button" className="secondary-button" disabled={result.fetching} onClick={() => setLimit(current => Math.min(current + PAGE_SIZE, MAX_LISTED))}>
          {result.fetching ? t("Loading…") : t("Show more")}</button>
        : <p className="muted-copy">{t("Showing the first {count}. Search to find the others.", { count: MAX_LISTED })}</p>)}
    </Panel>
    {openId && <TitleDialog key={openId} id={openId} accessToken={auth.access_token ?? null} onClose={() => open(null)} onChanged={() => reload({ requestPolicy: "network-only" })} />}
  </PageSection>;
}

function countLabel(total: number, needsMatch: boolean) {
  return needsMatch ? plural(total, "{count} title needs a match", "{count} titles need a match") : plural(total, "{count} title", "{count} titles");
}

/** Thumbnails taken from a video need the sign-in token, which a plain image cannot send. */
function pictureUrl(url: string | null) {
  return url?.startsWith("/artwork/local/") ? null : url;
}

function Poster({ url: address, title }: { url: string | null; title: string }) {
  const url = pictureUrl(address);
  const [failed, setFailed] = useState<string | null>(null);
  return <span className="title-poster" aria-hidden="true">
    {url && failed !== url
      ? <img src={url} alt="" loading="lazy" referrerPolicy="no-referrer" onError={() => setFailed(url)} />
      : <span>{title.slice(0, 1).toUpperCase()}</span>}
  </span>;
}

export function SourcesPanel({ canEdit }: { canEdit: boolean }) {
  const client = useSessionClient();
  const [result, reload] = useQuery<{ metadataSources: Sources }>({ query: SOURCES_QUERY, requestPolicy: "network-only" });
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  useHandleGraphqlError(result.error);
  const sources = result.data?.metadataSources;

  const save = async (value: string | null) => {
    if (busy) return;
    setBusy(true); setError(null); setNotice(null);
    try {
      await expectGraphqlResult(client.mutation(TMDB_KEY_MUTATION, { key: value }).toPromise());
      setKey("");
      setNotice(value ? t("TMDB is connected. VOLT is now looking for posters and details for titles without a match.") : t("The TMDB key was removed."));
      reload({ requestPolicy: "network-only" });
    } catch (reason) { setError(graphqlErrorMessage(reason as Error)); }
    finally { setBusy(false); }
  };

  const none = sources && !sources.smgReady && !sources.tmdbReady;
  return <Panel title={t("Where posters come from")}>
    {result.error && <div className="error-card" role="alert">{graphqlErrorMessage(result.error)}</div>}
    {!sources && result.fetching && <AdminSkeleton label={t("Loading sources…")} rows={2} />}
    {sources && <div className="metadata-sources">
      {none && <p className="muted-copy">{t("No source is connected yet, so titles use their file names.")}{" "}{canEdit ? t("Add a free TMDB key to get posters and descriptions.") : t("An administrator can connect one.")}</p>}
      <div className="metadata-source">
        <div><strong>{t("VOLT metadata service")}</strong><small>{sources.smgReady ? t("Used first") : sources.smgConfigured ? sources.smgMessage : t("Not included in this version of VOLT")}</small></div>
        <StatusChip tone={sources.smgReady ? "good" : "neutral"}>{sources.smgReady ? t("Connected") : t("Not connected")}</StatusChip>
      </div>
      <div className="metadata-source">
        <div><strong>TMDB</strong><small>{tmdbLabel(sources)}</small></div>
        <StatusChip tone={sources.tmdbReady ? "good" : "neutral"}>{sources.tmdbReady ? t("Connected") : t("Not connected")}</StatusChip>
      </div>
      {canEdit && sources.tmdbKeySource !== "ENVIRONMENT" && <details open={!sources.tmdbReady && !sources.smgReady}>
        <summary>{sources.tmdbKeySource === "SAVED" ? t("Change the TMDB key") : t("Use your own TMDB key")}</summary>
        <form className="tmdb-key-form" onSubmit={event => { event.preventDefault(); void save(key.trim()); }}>
          <label>{t("TMDB API key")}<input type="password" autoComplete="off" spellCheck={false} value={key} onChange={event => setKey(event.target.value)} /></label>
          <button className="primary-button" disabled={busy || !key.trim()}>{busy ? t("Checking…") : t("Save key")}</button>
          {sources.tmdbKeySource === "SAVED" && <button type="button" className="secondary-button" disabled={busy} onClick={() => void save(null)}>{t("Remove key")}</button>}
        </form>
        <p className="field-help">{rich("Create a free account at <link>themoviedb.org</link>, then copy the API key or the read access token from its API settings.", { link: text => <a href="https://www.themoviedb.org/settings/api" target="_blank" rel="noreferrer">{text}</a> })}</p>
      </details>}
      {error && <div className="error-card" role="alert">{error}</div>}
      {notice && <p role="status">{notice}</p>}
      {/* TMDB's terms ask for this sentence. */}
      <p className="field-help">{t("This product uses the TMDB API but is not endorsed or certified by TMDB.")}</p>
    </div>}
  </Panel>;
}

function tmdbLabel(sources: Sources) {
  if (!sources.tmdbReady) return t("Used when the VOLT service has no answer, and for the cast");
  const place = { ENVIRONMENT: t("Key set on the server computer"), SAVED: t("Using your key"), BUILT_IN: t("Included with VOLT") };
  return sources.tmdbKeySource ? place[sources.tmdbKeySource] : "";
}

type View = "match" | "artwork" | "details";
const VIEWS: Array<[View, string]> = [["match", msg("Fix match")], ["artwork", msg("Artwork")], ["details", msg("Details")]];

export function TitleDialog({ id, accessToken, onClose, onChanged }: {
  id: string; accessToken: string | null; onClose: () => void; onChanged: () => void;
}) {
  const client = useSessionClient();
  const dialog = useRef<HTMLDialogElement>(null);
  const [view, setView] = useState<View>("match");
  const [title, setTitle] = useState<Title | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    dialog.current?.showModal();
    return () => { previous?.focus(); };
  }, []);
  useEffect(() => {
    let current = true;
    expectGraphqlResult<{ adminTitle: Title }, AnyVariables>(client.query(TITLE_QUERY, { id }, { requestPolicy: "network-only" }).toPromise())
      .then(data => { if (current) setTitle(data.adminTitle); })
      .catch(reason => { if (current) setLoadError(graphqlErrorMessage(reason)); });
    return () => { current = false; };
  }, [client, id]);

  const act = async (work: () => Promise<Title>, done: string) => {
    if (busy) return;
    setBusy(true); setError(null); setNotice(null);
    try {
      setTitle(await work());
      setNotice(done);
      onChanged();
    } catch (reason) { setError(graphqlErrorMessage(reason as Error)); }
    finally { setBusy(false); }
  };
  const mutate = (query: string, variables: Record<string, unknown>, done: string) => act(async () => {
    const data = await expectGraphqlResult<{ title: Title }, AnyVariables>(client.mutation(query, { id, ...variables }).toPromise());
    return data.title;
  }, done);
  const upload = (slot: Slot, file: File) => act(async () => {
    if (file.size > MAX_UPLOAD_BYTES) throw new Error(t("Choose a picture under 20 MB."));
    const response = await fetch(`/artwork/title/${encodeURIComponent(id)}/${slot.toLowerCase()}`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": file.type || "application/octet-stream", ...(accessToken ? { authorization: `Bearer ${accessToken}` } : {}) },
      body: file,
    });
    if (!response.ok) {
      const body = await response.json().catch(() => null) as { error?: string } | null;
      throw new Error(body?.error ?? t("The picture could not be uploaded."));
    }
    const data = await expectGraphqlResult<{ adminTitle: Title }, AnyVariables>(client.query(TITLE_QUERY, { id }, { requestPolicy: "network-only" }).toPromise());
    return data.adminTitle;
  }, t("Your picture is in use."));

  return <dialog ref={dialog} className="library-dialog title-dialog" aria-labelledby="title-dialog-name"
    onCancel={event => { event.preventDefault(); if (!busy) onClose(); }}>
    <div className="dialog-heading"><span className="dialog-kicker">{title ? (title.kind === "MOVIE" ? t("Film") : t("Show")) : t("Title")}</span>
      <button className="icon-button" type="button" aria-label={t("Close")} disabled={busy} onClick={onClose}>×</button></div>
    {loadError && <><h2 id="title-dialog-name">{t("Title not available")}</h2><div className="error-card" role="alert">{loadError}</div></>}
    {!title && !loadError && <><h2 id="title-dialog-name">{t("Loading title…")}</h2><AdminSkeleton label={t("Loading title…")} rows={3} /></>}
    {title && <>
      <header className="title-summary">
        <Poster url={title.posterUrl} title={title.title} />
        <div>
          <h2 id="title-dialog-name">{title.title}{title.year && <span> ({title.year})</span>}</h2>
          <p className="muted-copy">{matchLabel(title)}</p>
          {title.editedFields.length > 0 && <p className="muted-copy">{t("Your changes to the {list} are kept when VOLT refreshes.", { list: listLabel(title.editedFields.map(fieldLabel)) })}</p>}
          {title.files.length > 0 && <details className="title-files"><summary>{plural(title.fileCount, "{count} file", "{count} files")}</summary>
            <ul>{title.files.map(file => <li key={file}>{file}</li>)}</ul>
            {title.fileCount > title.files.length && <p>{t("And {count} more.", { count: title.fileCount - title.files.length })}</p>}</details>}
        </div>
      </header>
      <div className="title-views" role="group" aria-label={t("What to change")}>
        {VIEWS.map(([value, label]) => <button key={value} type="button" aria-pressed={view === value} disabled={busy}
          onClick={() => { setView(value); setError(null); setNotice(null); }}>{t(label)}</button>)}
      </div>
      {error && <div className="error-card" role="alert">{error}</div>}
      <p className="title-notice" role="status">{busy ? t("Working…") : notice}</p>
      {view === "match" && <MatchView title={title} busy={busy}
        onPick={match => void mutate(MATCH_MUTATION, { reference: match.reference }, title.kind === "SERIES" ? t("Matched with {match}. Episodes are updating in the background.", { match: match.title }) : t("Matched with {match}.", { match: match.title }))}
        onFileDetails={() => void mutate(MATCH_MUTATION, { reference: null }, t("This title now uses its file name."))}
        onReset={() => void mutate(RESET_MATCH_MUTATION, {}, t("VOLT searched for a match again."))} />}
      {view === "artwork" && <ArtworkView key={referenceKey(title)} title={title} busy={busy}
        onPick={option => void mutate(SET_ARTWORK_MUTATION, { slot: option.slot, url: option.url }, t("The picture is in use."))}
        onUpload={(slot, file) => void upload(slot, file)}
        onReset={() => void mutate(RESET_ARTWORK_MUTATION, {}, t("The original pictures are back."))} />}
      {view === "details" && <DetailsView key={JSON.stringify([title.title, title.sortTitle, title.summary, title.year, title.genres])} title={title} busy={busy}
        onSave={input => void mutate(UPDATE_DETAILS_MUTATION, { input }, t("Details saved."))} />}
    </>}
  </dialog>;
}

function referenceKey(title: Title) {
  return title.references.map(reference => `${reference.namespace}:${reference.value}`).join(" ");
}

function matchLabel(title: Title) {
  if (title.usesFileDetails) return t("Uses its file name because you chose no match.");
  if (!title.provider) return t("No match yet. Search for the right title below.");
  const source = title.provider === "tmdb" ? "TMDB" : title.provider === "smg" ? t("the VOLT metadata service") : title.provider;
  return title.matchIsFixed ? t("You chose this match from {source}.", { source }) : t("Matched automatically with {source}.", { source });
}

function listLabel(items: string[]) {
  return new Intl.ListFormat(locale()).format(items);
}

function MatchView({ title, busy, onPick, onFileDetails, onReset }: {
  title: Title; busy: boolean; onPick: (match: Match) => void; onFileDetails: () => void; onReset: () => void;
}) {
  const client = useSessionClient();
  const [query, setQuery] = useState(title.suggestedSearch);
  const [year, setYear] = useState(title.suggestedYear?.toString() ?? "");
  const [searching, setSearching] = useState(false);
  const [matches, setMatches] = useState<Match[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const matched = new Set(title.references.map(reference => `${reference.namespace}:${reference.value}`));

  const search = async (event: FormEvent) => {
    event.preventDefault();
    if (searching) return;
    setSearching(true); setError(null);
    try {
      const data = await expectGraphqlResult<{ searchTitleMatches: Match[] }, AnyVariables>(
        client.query(MATCHES_QUERY, { id: title.id, query: query.trim(), year: year ? Number(year) : null }, { requestPolicy: "network-only" }).toPromise());
      setMatches(data.searchTitleMatches);
    } catch (reason) { setMatches(null); setError(graphqlErrorMessage(reason as Error)); }
    finally { setSearching(false); }
  };

  return <div className="stack">
    <form className="match-search" onSubmit={event => void search(event)}>
      <label>{t("Name, or a TMDB or IMDb link")}<input type="search" required maxLength={200} value={query} onChange={event => setQuery(event.target.value)} /></label>
      <label>{t("Year")}<input inputMode="numeric" pattern="[0-9]{4}" title={t("Four digits")} maxLength={4} value={year} onChange={event => setYear(event.target.value)} /></label>
      <button className="primary-button" disabled={busy || searching || !query.trim()}>{searching ? t("Searching…") : t("Search")}</button>
    </form>
    {error && <div className="error-card" role="alert">{error}</div>}
    {matches?.length === 0 && <p role="status">{t("Nothing found. Try a shorter name, or clear the year.")}</p>}
    {matches && matches.length > 0 && <ul className="match-list" aria-label={t("Search results")}>
      {matches.map(match => {
        const current = matched.has(`${match.reference.namespace}:${match.reference.value}`);
        return <li key={`${match.reference.namespace}:${match.reference.value}`}>
          <Poster url={match.posterUrl} title={match.title} />
          <div><strong>{match.title}{match.year && ` (${match.year})`}</strong>
            {match.originalTitle && match.originalTitle !== match.title && <small>{match.originalTitle}</small>}
            {match.overview && <p>{match.overview}</p>}</div>
          <button type="button" className="secondary-button" disabled={busy || current} onClick={() => onPick(match)}
            aria-label={current ? t("{match} {year} is the current match", { match: match.title, year: match.year ?? "" }) : t("Use {match} {year}", { match: match.title, year: match.year ?? "" })}>{current ? t("Current") : t("Use this")}</button>
        </li>;
      })}
    </ul>}
    <p className="field-help">{t("Choosing another match replaces the pictures and any details you edited.")}</p>
    <div className="dialog-actions">
      {(title.matchIsFixed || title.editedFields.length > 0) && <button type="button" className="secondary-button" disabled={busy} onClick={onReset}>{t("Undo my changes and match automatically")}</button>}
      {!title.usesFileDetails && <button type="button" className="secondary-button" disabled={busy} onClick={onFileDetails}>{t("None of these, use the file name")}</button>}
    </div>
  </div>;
}

function ArtworkView({ title, busy, onPick, onUpload, onReset }: {
  title: Title; busy: boolean; onPick: (option: ArtworkOption) => void; onUpload: (slot: Slot, file: File) => void; onReset: () => void;
}) {
  const [slot, setSlot] = useState<Slot>("POSTER");
  const [shown, setShown] = useState(24);
  const [result] = useQuery<{ titleArtworkOptions: ArtworkOption[] }>({ query: ARTWORK_QUERY, variables: { id: title.id }, requestPolicy: "network-only" });
  const options = result.data?.titleArtworkOptions.filter(option => option.slot === slot) ?? [];
  // The poster in use is already at the top of the dialog.
  const background = slot === "BACKGROUND" ? pictureUrl(title.backgroundUrl) : null;
  const name = slot === "POSTER" ? "poster" : "background";
  const uploadId = useId();
  return <div className="stack">
    <div className="title-views" role="group" aria-label={t("Picture to change")}>
      <button type="button" aria-pressed={slot === "POSTER"} onClick={() => { setSlot("POSTER"); setShown(24); }}>{t("Poster")}</button>
      <button type="button" aria-pressed={slot === "BACKGROUND"} onClick={() => { setSlot("BACKGROUND"); setShown(24); }}>{t("Background")}</button>
    </div>
    {background && <figure className="current-artwork"><img src={background} alt={t("Current background")} /><figcaption>{t("In use now")}</figcaption></figure>}
    <div>
      <label className="secondary-button artwork-upload" htmlFor={uploadId} aria-disabled={busy}>{slot === "POSTER" ? t("Upload a poster") : t("Upload a background")}</label>
      <input id={uploadId} className="sr-only" type="file" accept="image/jpeg,image/png,image/webp" disabled={busy}
        onChange={event => { const file = event.target.files?.[0]; event.target.value = ""; if (file) onUpload(slot, file); }} />
      <p className="field-help">{t("JPEG, PNG or WebP, up to 20 MB.")}</p>
    </div>
    {result.fetching && <AdminSkeleton label={t("Loading pictures…")} rows={2} />}
    {result.error && <div className="error-card" role="alert">{graphqlErrorMessage(result.error)}</div>}
    {result.data && options.length === 0 && <p className="muted-copy">{title.references.length ? slot === "POSTER" ? t("No other posters were found.") : t("No other backgrounds were found.") : t("Match this title first to choose from more pictures.")}</p>}
    {options.length > 0 && <ul className={`artwork-grid artwork-grid--${name}`} aria-label={slot === "POSTER" ? t("Other posters") : t("Other backgrounds")}>
      {options.slice(0, shown).map((option, index) => <li key={option.url}>
        <button type="button" disabled={busy} onClick={() => onPick(option)} aria-label={[slot === "POSTER" ? t("Use poster {number}", { number: index + 1 }) : t("Use background {number}", { number: index + 1 }), option.width ? t("{width} by {height}", { width: option.width, height: option.height ?? "" }) : ""].filter(Boolean).join(", ")}>
          <img src={option.previewUrl} alt="" loading="lazy" referrerPolicy="no-referrer" />
        </button></li>)}
    </ul>}
    {options.length > shown && <button type="button" className="secondary-button" onClick={() => setShown(count => count + 24)}>{t("Show more pictures")}</button>}
    {title.editedFields.includes("poster") && <div className="dialog-actions"><button type="button" className="secondary-button" disabled={busy} onClick={onReset}>{t("Use the original pictures")}</button></div>}
  </div>;
}

function DetailsView({ title, busy, onSave }: { title: Title; busy: boolean; onSave: (input: Record<string, unknown>) => void }) {
  const [draft, setDraft] = useState({
    title: title.title, sortTitle: title.sortTitle ?? "", year: title.year?.toString() ?? "", summary: title.summary ?? "", genres: title.genres.join(", "),
  });
  const field = (name: keyof typeof draft) => ({
    value: draft[name],
    onChange: (event: { target: { value: string } }) => setDraft(previous => ({ ...previous, [name]: event.target.value })),
  });
  const label = (text: string, input: ReactNode) => <label>{text}{input}</label>;
  return <form className="stack" onSubmit={event => {
    event.preventDefault();
    onSave({
      title: draft.title.trim(),
      sortTitle: draft.sortTitle.trim() || null,
      year: draft.year ? Number(draft.year) : null,
      summary: draft.summary.trim() || null,
      genres: title.kind === "MOVIE" ? draft.genres.split(",").map(genre => genre.trim()).filter(Boolean) : null,
    });
  }}>
    <fieldset className="dialog-fields" disabled={busy}>
      {label(t("Title"), <input required maxLength={300} {...field("title")} />)}
      {label(t("Year"), <input inputMode="numeric" pattern="[0-9]{4}" title={t("Four digits")} maxLength={4} {...field("year")} />)}
      {label(t("Sort title"), <input maxLength={300} placeholder={t("Only if it should sort under another name")} {...field("sortTitle")} />)}
      {title.kind === "MOVIE" && label(t("Genres, separated by commas"), <input {...field("genres")} />)}
      {label(t("Description"), <textarea rows={6} {...field("summary")} />)}
    </fieldset>
    <div className="dialog-actions"><button className="primary-button" disabled={busy || !draft.title.trim()}>{busy ? t("Saving…") : t("Save details")}</button></div>
  </form>;
}
