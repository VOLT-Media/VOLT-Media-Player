import { useEffect, useRef, useState } from "react";
import { Link, useSearchParams } from "react-router-dom";
import { msg, t } from "@volt/web-foundation";
import { BrowseArtwork, BrowseIcon } from "../browse";
import { isTelevision } from "../device";
import { useInbox } from "../notifications/inbox";
import { timeAgo } from "../notifications/page";
import type { VoltRuntimeLike } from "../runtime/module";
import { askFor, loadMyRequests, searchRequestable, withdraw, type MyRequests, type RequestableTitle, type RequestKind, type RequestState } from "./api";
import "./requests.css";

export const REQUESTS_ROUTE = "/player/requests";
export const requestSearchRoute = (query: string) => `${REQUESTS_ROUTE}?q=${encodeURIComponent(query)}`;

const SEARCH_DELAY_MS = 500;
const KINDS: Record<RequestKind, string> = { movie: msg("Movie"), series: msg("Show##series") };
const DATED: Record<RequestKind, string> = { movie: msg("Movie, {year}"), series: msg("Show, {year}") };
const STATES: Record<RequestState, string> = {
  waiting: msg("Waiting for an answer"), approved: msg("Approved##request"), declined: msg("Declined##request"), arrived: msg("Ready to watch"),
};

const message = (reason: unknown) => reason instanceof Error ? reason.message : t("The server didn’t answer. Try again.");
const about = (title: { kind: RequestKind; year: number | null }) => title.year ? t(DATED[title.kind], { year: title.year }) : t(KINDS[title.kind]);

function State({ state }: { state: RequestState }) {
  return <span className="request-state" data-state={state}>{t(STATES[state])}</span>;
}

function Picture({ title }: { title: { title: string; posterUrl: string | null } }) {
  return <span className="request-picture" aria-hidden="true"><BrowseArtwork url={title.posterUrl} title={title.title} /></span>;
}

function Result({ title, first, onAsk }: { title: RequestableTitle; first: boolean; onAsk: () => Promise<void> }) {
  const [busy, setBusy] = useState(false);
  const action = useRef<HTMLDivElement>(null);
  // A TV remote starts on the best match.
  const primary = first || undefined;
  return <li className="request" aria-label={title.title}>
    <Picture title={title} />
    <div className="request-text"><strong>{title.title}</strong><small>{about(title)}</small>
      {title.overview ? <p>{title.overview}</p> : null}</div>
    <div className="request-action" ref={action} tabIndex={-1}>{title.itemRef
      ? <Link className="secondary-button" data-browse-primary={primary} to={`/player/open/${title.itemRef}`}>{t("In your library")}</Link>
      : title.state ? <State state={title.state} />
        : <button type="button" className="secondary-button" data-browse-primary={primary} disabled={busy} aria-label={t("Ask for {title}", { title: title.title })}
          onClick={async () => { setBusy(true); await onAsk(); setBusy(false);
            // The button may be gone, and a remote or keyboard carries on from here.
            action.current?.focus({ preventScroll: true }); }}>{busy ? t("Asking…") : t("Ask for it")}</button>}</div>
  </li>;
}

/** What someone asked the owner for, and where they ask for more. */
export function RequestsPage({ runtime }: { runtime: VoltRuntimeLike }) {
  const television = isTelevision(navigator.userAgent);
  const inbox = useInbox();
  const [params, setParams] = useSearchParams();
  const query = params.get("q") ?? "";
  const [mine, setMine] = useState<MyRequests | null>(null);
  const [loadError, setLoadError] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [found, setFound] = useState<{ query: string; titles?: RequestableTitle[]; error?: string } | null>(null);
  const [attempt, setAttempt] = useState(0);
  const latest = useRef(0);
  const mineHeading = useRef<HTMLHeadingElement>(null);

  async function load() {
    const turn = ++latest.current;
    try {
      const next = await loadMyRequests(runtime);
      if (turn === latest.current) { setMine(next); setLoadError(""); }
    } catch (reason) { if (turn === latest.current) setLoadError(message(reason)); }
  }
  // An answer to a request also changes the inbox, which is checked every minute.
  const news = inbox?.inbox?.notifications.find(item => item.kind === "request")?.updatedAtMs;
  useEffect(() => { void load(); }, [runtime, news]);
  useEffect(() => () => { latest.current += 1; }, []);

  const open = !!mine?.accepting && mine.canSearch;
  const wanted = open ? query.trim() : "";
  useEffect(() => {
    if (wanted.length < 2) { setFound(null); return; }
    let active = true;
    const timer = window.setTimeout(() => {
      searchRequestable(runtime, wanted)
        .then(titles => { if (active) setFound({ query: wanted, titles }); })
        .catch(reason => { if (active) setFound({ query: wanted, error: message(reason) }); });
    }, television ? 0 : SEARCH_DELAY_MS);
    return () => { active = false; window.clearTimeout(timer); };
  }, [runtime, wanted, attempt, television]);

  async function ask(title: RequestableTitle) {
    setError(""); setNotice("");
    try {
      const state = await askFor(runtime, title);
      setFound(current => current?.titles ? { ...current, titles: current.titles.map(item => item.reference === title.reference && item.kind === title.kind ? { ...item, state } : item) } : current);
      setNotice(state === "approved" ? t("{title} is approved.", { title: title.title }) : t("You asked for {title}. VOLT tells you when there is an answer.", { title: title.title }));
    } catch (reason) { setError(message(reason)); }
    await load();
  }
  async function takeBack(id: string) {
    setError(""); setNotice("");
    try { await withdraw(runtime, id); } catch (reason) { setError(message(reason)); }
    await load();
    setAttempt(value => value + 1);
    mineHeading.current?.focus({ preventScroll: true });
  }

  if (!mine) return <section className="requests-page"><h1>{t("Requests")}</h1>{loadError
    ? <p className="error-card" role="alert">{loadError} <button type="button" className="text-button" onClick={() => void load()}>{t("Try again")}</button></p>
    : <p role="status">{t("Loading your requests…")}</p>}</section>;

  const searching = wanted.length >= 2 && found?.query !== wanted;
  return <section className="requests-page">
    <h1>{t("Requests")}</h1>
    <p className="requests-intro">{!mine.accepting ? t("The server owner isn’t taking requests right now.")
      : !mine.canSearch ? t("The server can’t look up titles yet. Its owner can set that up under Titles & artwork.")
        : t("Ask the server owner for a movie or show that isn’t here yet. VOLT tells you when it’s ready to watch.")}</p>
    {!open ? null : television
      // The Search page has the on-screen keyboard, and leads back here.
      ? <Link className={wanted ? "secondary-button" : "primary-button"} to="/player/discover"><BrowseIcon name="search" />{wanted ? t("Search again") : t("Find a movie or show")}</Link>
      : <label className="mobile-search"><BrowseIcon name="search" /><span className="sr-only">{t("Find a movie or show to ask for")}</span>
        <input type="search" value={query} maxLength={200} enterKeyHint="search" placeholder={t("Movies and shows from anywhere")}
          onChange={event => { setNotice(""); setParams(event.currentTarget.value ? { q: event.currentTarget.value } : {}, { replace: true }); }} /></label>}
    {error ? <p className="error-card" role="alert">{error}</p> : null}
    {notice ? <p className="requests-notice" role="status">{notice}</p> : null}
    {searching ? <p role="status">{t("Searching…")}</p> : null}
    {!searching && found?.error ? <p className="error-card" role="alert">{found.error} <button type="button" className="text-button" onClick={() => { setFound(null); setAttempt(value => value + 1); }}>{t("Try again")}</button></p> : null}
    {!searching && found?.titles ? <section aria-labelledby="requests-found"><h2 id="requests-found">{t("Results for “{query}”", { query: found.query })}</h2>
      {found.titles.length ? <ul>{found.titles.map((title, index) => <Result key={`${title.kind}:${title.reference}`} title={title} first={index === 0} onAsk={() => ask(title)} />)}</ul>
        : <p>{t("Nothing was found. Try the original title, or paste a TMDB or IMDb address.")}</p>}</section> : null}
    <section aria-labelledby="requests-mine"><h2 id="requests-mine" ref={mineHeading} tabIndex={-1}>{t("Your requests")}</h2>
      {mine.requests.length ? <ul>{mine.requests.map(request => <li className="request" key={request.id} aria-label={request.title}>
        <Picture title={request} />
        <div className="request-text"><strong>{request.title}</strong><small>{about(request)}</small><State state={request.state} />
          {request.reason ? <p>{request.reason}</p> : null}
          <small>{t("Asked: {when}", { when: timeAgo(request.askedAtMs) })}</small></div>
        <div className="request-action">{request.itemRef ? <Link className={wanted ? "secondary-button" : "primary-button"} to={`/player/open/${request.itemRef}`} aria-label={t("Watch {title}", { title: request.title })}>{t("Watch")}</Link>
          : request.state === "waiting" ? <button type="button" className="secondary-button" aria-label={t("Withdraw the request for {title}", { title: request.title })} onClick={() => void takeBack(request.id)}>{t("Withdraw")}</button> : null}</div>
      </li>)}</ul> : <p>{t("You haven’t asked for anything yet.")}</p>}</section>
    {loadError ? <p className="error-card" role="alert">{loadError}</p> : null}
  </section>;
}
