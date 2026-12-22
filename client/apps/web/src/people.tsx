import { useEffect, useState } from "react";
import { Link, useNavigate, useParams } from "react-router-dom";
import { BackLink } from "./browse-history";
import { BrowseArtwork, BrowseShelf, formatReleaseDate } from "./browse";
import { isTelevision } from "./device";
import { BrowseSkeleton } from "./loading";
import { usePageTitle } from "./page-title";
import type { VoltRuntimeLike } from "./runtime/module";
import { PLAYER_HOME_ROUTE, playerTitleRoute, plural, t, msg } from "@volt/web-foundation";
import "./people.css";

export type TitleCredit = {
  person: { id: string; name: string; photoUrl: string | null };
  kind: "CAST" | "CREW"; character: string | null; job: string | null; position: number;
};
export type Person = {
  id: string; name: string; biography: string | null; photoUrl: string | null;
  birthday: string | null; deathday: string | null; birthplace: string | null;
  titles: { itemKind: "MOVIE" | "SERIES"; itemId: string; title: string; year: number | null; posterUrl: string | null;
    character: string | null; job: string | null; librarySlug: string; titleSlug: string }[];
};

/** Someone found by name, with how many of their titles this viewer can open. */
export type PersonMatch = { id: string; name: string; photoUrl: string | null; titleCount: number };

export const PERSON_ROUTE = "/player/person/:personId";
export const personRoute = (id: string) => `/player/person/${encodeURIComponent(id)}`;

const CAST_LIMIT = 24;
/** The crew people look for, in the order a title lists them. */
const KEY_JOBS = [msg("Creator"), msg("Director"), msg("Writer"), msg("Screenplay")];

/** Everyone credited on a title. Empty until it loads, and for servers or titles without cast data. */
export function useTitleCredits(runtime: VoltRuntimeLike, titleRef: string, enabled: boolean): TitleCredit[] {
  const [loaded, setLoaded] = useState<{ titleRef: string; credits: TitleCredit[] } | null>(null);
  useEffect(() => {
    if (!enabled || !runtime.loadTitleCredits) return;
    let active = true;
    void runtime.loadTitleCredits(titleRef.slice(titleRef.indexOf(":") + 1)).then(result => {
      if (active) setLoaded({ titleRef, credits: [...result.titleCredits ?? []].sort((a, b) => a.position - b.position) });
    }).catch(() => { /* The page is complete without its cast. */ });
    return () => { active = false; };
  }, [runtime, titleRef, enabled]);
  return enabled && loaded?.titleRef === titleRef ? loaded.credits : [];
}

export function CastShelf({ credits }: { credits: TitleCredit[] }) {
  const cast = credits.filter(credit => credit.kind === "CAST");
  // Someone who plays two parts is listed once, with both.
  const people = [...new Map(cast.map(credit => [credit.person.id, credit.person])).values()].slice(0, CAST_LIMIT);
  if (!people.length) return null;
  return <div className="cast-shelf"><BrowseShelf title={t("Cast")}>{people.map(person =>
    <PersonCard key={person.id} person={person} note={cast.filter(credit => credit.person.id === person.id).map(credit => credit.character).filter(Boolean).join(" / ")} />)}</BrowseShelf></div>;
}

function PersonCard({ person, note }: { person: TitleCredit["person"]; note: string }) {
  return <Link className="person-card" to={personRoute(person.id)} data-browse-item={`person:${person.id}`}>
    <BrowseArtwork url={person.photoUrl} title={person.name} />
    <strong>{person.name}</strong>
    <small>{note}</small>
  </Link>;
}

export const titleCountLabel = (count: number) => plural(count, "{count} title", "{count} titles");

/** Cast and crew by name. Search still finds titles when this fails or the server is older. */
export async function findPeople(runtime: VoltRuntimeLike, query: string, limit: number): Promise<PersonMatch[]> {
  if (query.length < 2 || !runtime.searchPeople) return [];
  try { return (await runtime.searchPeople(query, limit)).searchPeople ?? []; }
  catch { return []; }
}

/** People whose name matches a search. */
export function PeopleResults({ people }: { people: PersonMatch[] }) {
  if (!people.length) return null;
  return <div className="cast-shelf people-results"><BrowseShelf title={t("People")}>{people.map(person =>
    <PersonCard key={person.id} person={person} note={titleCountLabel(person.titleCount)} />)}</BrowseShelf></div>;
}

/** Rows for a title's details list, such as "Director". */
export function CrewFacts({ credits }: { credits: TitleCredit[] }) {
  return <>{KEY_JOBS.map(job => {
    const people = [...new Map(credits.filter(credit => credit.kind === "CREW" && credit.job?.split(", ").includes(job)).map(credit => [credit.person.id, credit.person])).values()];
    return people.length ? <div className="crew-fact" key={job}><dt>{t(job)}</dt><dd>{people.map(person =>
      <Link key={person.id} to={personRoute(person.id)}>{person.name}</Link>)}</dd></div> : null;
  })}</>;
}

export function PersonPage({ runtime, revision }: { runtime: VoltRuntimeLike; revision: number }) {
  const { personId = "" } = useParams();
  const navigate = useNavigate();
  const television = isTelevision(navigator.userAgent);
  const [result, setResult] = useState<{ id: string; person: Person | null } | null>(null);
  const [failed, setFailed] = useState(false);
  const [retry, setRetry] = useState(0);
  const [expanded, setExpanded] = useState(false);
  useEffect(() => {
    let active = true;
    setFailed(false);
    void (runtime.loadPerson?.(personId) ?? Promise.resolve({ person: null })).then(data => {
      if (active) setResult({ id: personId, person: data.person ?? null });
    }).catch(() => { if (active) setFailed(true); });
    return () => { active = false; };
  }, [runtime, personId, revision, retry]);
  useEffect(() => { setExpanded(false); }, [personId]);
  const loaded = result?.id === personId ? result : null;
  const person = loaded?.person;
  usePageTitle(person?.name);
  const born = formatReleaseDate(person?.birthday), died = formatReleaseDate(person?.deathday);
  const biography = person?.biography?.trim() ?? "";
  const long = biography.length > 420;
  return <section className="person-page">
    <BackLink className="back-link" to={PLAYER_HOME_ROUTE} onClick={event => {
      if ((window.history.state?.idx ?? 0) > 0) { event.preventDefault(); navigate(-1); }
    }}>{`← ${t("Back")}`}</BackLink>
    {failed && !person ? <div className="error-card" role="alert">{t("This person couldn’t load.")} <button type="button" className="secondary-button" onClick={() => setRetry(value => value + 1)}>{t("Try again")}</button></div>
      : !loaded ? <BrowseSkeleton label={t("Loading person")} rows={1} />
      : !person ? <div className="person-missing"><h1>{t("Person not found")}</h1><p>{t("They are no longer credited on anything in your library.")}</p></div>
      : <>
        <header className="person-header">
          <div className="person-photo"><BrowseArtwork url={person.photoUrl} title={person.name} eager /></div>
          <div><h1>{person.name}</h1>
            {born || died || person.birthplace ? <p className="person-facts">{[born && t("Born {date}", { date: born }), died && t("Died {date}", { date: died }), person.birthplace].filter(Boolean).join(" · ")}</p> : null}
            {biography ? <p className={`person-biography${long && !expanded ? " is-short" : ""}`}>{biography}</p> : null}
            {long ? <button type="button" className="text-button" aria-expanded={expanded} onClick={() => setExpanded(value => !value)}>{expanded ? t("Show less") : t("Read more")}</button> : null}
          </div>
        </header>
        <section aria-label={t("In your library with {name}", { name: person.name })}><h2>{t("In your library")}</h2>
          {person.titles.length ? <div className="person-titles">{person.titles.map((title, index) =>
            <Link className="browse-title" key={`${title.itemKind}:${title.itemId}`} to={playerTitleRoute(title.librarySlug, title.titleSlug)}
              data-browse-item={`${title.itemKind.toLowerCase()}:${title.itemId}`} data-tv-primary={television && index === 0 || undefined}>
              <BrowseArtwork url={title.posterUrl} title={title.title} />
              <div className="browse-caption"><strong>{title.title}</strong><span>{[title.year, title.character ?? title.job].filter(Boolean).join(" · ")}</span></div>
            </Link>)}</div> : <p>{t("Nothing here that you can watch.")}</p>}
        </section>
      </>}
  </section>;
}
