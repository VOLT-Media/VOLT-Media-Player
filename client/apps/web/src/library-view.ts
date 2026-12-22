import { msg } from "@volt/web-foundation";
import type { VoltRuntimeLike } from "./runtime/module";

/** What the server knows about every title of a library, enough to sort and filter them all. */
export type LibraryIndexEntry = {
  titleRef: string; title: string; sortTitle: string | null; subtitle: string | null; posterUrl: string | null;
  year: number | null; releaseDate: string | null; addedAtMs: number; rating: number | null; runtimeMs: number | null;
  resolution: string | null; genres: string[]; played: boolean;
};

/** How one person last looked at a library. Empty text means any, or the library's own order. */
export type LibraryView = { sort: string; unwatched: boolean; genre: string; year: string; rating: string; resolution: string };
/** Choices for this visit only: they answer "where is it", not "how do I like this library". */
export type LibraryLookup = { letter: string; author: string; uploaded: string };

export const DEFAULT_VIEW: LibraryView = { sort: "", unwatched: false, genre: "", year: "", rating: "", resolution: "" };
export const DEFAULT_LOOKUP: LibraryLookup = { letter: "", author: "", uploaded: "" };

export const RESOLUTIONS = ["4K", "1080p", "720p", "SD"];
export const RATINGS = ["9", "8", "7", "6", "5"];
export const TITLE_SORTS = [["az", msg("Title A–Z")], ["za", msg("Title Z–A")]] as const;
export const FILM_SORTS = [
  ["added", msg("Recently added")], ["year-new", msg("Year, newest first")], ["year-old", msg("Year, oldest first")],
  ["rating", msg("Highest rated")], ["longest", msg("Longest first")], ["shortest", msg("Shortest first")],
] as const;
export const UPLOAD_SORTS = [["newest", msg("Newest first")], ["oldest", msg("Oldest first")], ["added", msg("Recently added")], ["longest", msg("Longest first")], ["shortest", msg("Shortest first")]] as const;

const storageKey = (runtime: VoltRuntimeLike) => "volt.libraryViews/" + (runtime.authSnapshot().viewer?.profile.id ?? "signed-out");

function readViews(runtime: VoltRuntimeLike): Record<string, unknown> {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(storageKey(runtime)) ?? "{}");
    return saved && typeof saved === "object" && !Array.isArray(saved) ? saved as Record<string, unknown> : {};
  } catch { return {}; }
}

/** The view this person last chose for a library on this device. Anything unreadable falls back to the default. */
export function savedView(runtime: VoltRuntimeLike, libraryId: string): LibraryView {
  const saved = (readViews(runtime)[libraryId] ?? {}) as Record<string, unknown>;
  return Object.fromEntries(Object.entries(DEFAULT_VIEW).map(([key, initial]) =>
    [key, typeof saved[key] === typeof initial ? saved[key] : initial])) as LibraryView;
}

export function saveView(runtime: VoltRuntimeLike, libraryId: string, view: LibraryView) {
  const { [libraryId]: _previous, ...others } = readViews(runtime);
  const changed = Object.entries(view).filter(([key, value]) => value !== DEFAULT_VIEW[key as keyof LibraryView]);
  const views = changed.length ? { ...others, [libraryId]: Object.fromEntries(changed) } : others;
  try { localStorage.setItem(storageKey(runtime), JSON.stringify(views)); } catch { /* Private browsing: this visit only. */ }
}

/** The channel or author of a video. Years and "Series" are not authors. */
export function cardAuthor(card: { subtitle?: string | null }): string {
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

/** `1999` is that year and `1990s` its decade. */
function yearMatches(year: number | null, filter: string) {
  if (!filter) return true;
  if (year === null) return false;
  return filter.endsWith("s") ? Math.floor(year / 10) * 10 === parseInt(filter, 10) : String(year) === filter;
}

/** Decades first when there are several, then single years, newest first. */
export function yearChoices(index: LibraryIndexEntry[]) {
  const years = [...new Set(index.flatMap(entry => entry.year ?? []))].sort((a, b) => b - a);
  const decades = [...new Set(years.map(year => `${Math.floor(year / 10) * 10}s`))];
  return { decades: decades.length > 1 ? decades : [], years: years.map(String) };
}

const sortTitle = (entry: LibraryIndexEntry) => entry.sortTitle || entry.title;
const byTitle = (a: LibraryIndexEntry, b: LibraryIndexEntry) => sortTitle(a).localeCompare(sortTitle(b), undefined, { numeric: true });

/** What each order compares, and whether it starts at the top. Titles without the value go last either way. */
const ORDERS: Record<string, [value: (entry: LibraryIndexEntry) => number | string | null, descending: boolean]> = {
  added: [entry => entry.addedAtMs, true],
  "year-new": [entry => entry.year, true],
  "year-old": [entry => entry.year, false],
  rating: [entry => entry.rating, true],
  longest: [entry => entry.runtimeMs, true],
  shortest: [entry => entry.runtimeMs, false],
  newest: [entry => entry.releaseDate, true],
  oldest: [entry => entry.releaseDate, false],
};

/** The titles to show, in order. */
export function applyView(index: LibraryIndexEntry[], view: LibraryView, lookup: LibraryLookup): LibraryIndexEntry[] {
  const found = index.filter(entry => (!view.unwatched || !entry.played)
    && (!view.genre || entry.genres.includes(view.genre))
    && yearMatches(entry.year, view.year)
    && (!view.rating || entry.rating !== null && entry.rating >= Number(view.rating))
    && (!view.resolution || entry.resolution === view.resolution)
    && (!lookup.letter || entry.title.toLocaleUpperCase().startsWith(lookup.letter))
    && (!lookup.author || cardAuthor(entry) === lookup.author)
    && uploadedMatches(entry.releaseDate, lookup.uploaded));
  if (view.sort === "az") return found.sort(byTitle);
  if (view.sort === "za") return found.sort((a, b) => byTitle(b, a));
  const order = ORDERS[view.sort];
  if (!order) return found;
  const [value, descending] = order;
  return found.sort((a, b) => {
    const left = value(a), right = value(b);
    if (left === null || right === null) return left === right ? byTitle(a, b) : left === null ? 1 : -1;
    if (left === right) return byTitle(a, b);
    return (left < right ? -1 : 1) * (descending ? -1 : 1);
  });
}
