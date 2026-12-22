import {cleanup, fireEvent, render, screen, waitFor} from "@testing-library/react";
import {MemoryRouter} from "react-router-dom";
import {afterEach, expect, it, vi} from "vitest";
import type {PlayerLibraryPage} from "@volt/web-foundation";
import {LibraryBrowser} from "./library-browser";
import {applyView, DEFAULT_LOOKUP, DEFAULT_VIEW, uploadedMatches, yearChoices, type LibraryIndexEntry} from "./library-view";
import {channelImageUrl} from "./subscriptions-row";
import type {VoltRuntimeLike} from "./runtime/module";

afterEach(() => { cleanup(); vi.unstubAllGlobals(); localStorage.clear(); });

const entry = (title: string, facts: Partial<LibraryIndexEntry> = {}): LibraryIndexEntry => ({
  titleRef: "movie:" + title, title, sortTitle: null, subtitle: null, posterUrl: null, year: null, releaseDate: null,
  addedAtMs: 0, rating: null, runtimeMs: null, resolution: null, genres: [], played: false, ...facts,
});
const FILMS = [
  entry("Arrival", {year: 2016, addedAtMs: 1, rating: 7.6, runtimeMs: 116, resolution: "4K", genres: ["Drama"], played: true}),
  entry("Moon", {year: 2009, addedAtMs: 3, rating: 7.9, runtimeMs: 97, resolution: "1080p", genres: ["Drama", "Mystery"]}),
  entry("Primer", {year: 2004, addedAtMs: 2, runtimeMs: 77, resolution: "SD"}),
];

/** Shows a library whose page holds its first `onPage` titles; the rest have to be fetched. */
function show(index: LibraryIndexEntry[] | null, {onPage = index?.length ?? 0, viewer = "ann", library = {id: "1", slug: "films", name: "Films", kind: "MOVIES"} as object} = {}) {
  const card = (item: LibraryIndexEntry) => ({...item, titleSlug: item.title.toLowerCase(), userData: {played: item.played}});
  const all = index ?? FILMS;
  const page = {library, items: all.slice(0, index ? onPage : 1).map(card), totalCount: all.length} as unknown as PlayerLibraryPage;
  const fetch = vi.fn(async () => new Response(JSON.stringify(index ? {data: {playerLibraryIndex: index}} : {errors: [{message: "no"}]})));
  vi.stubGlobal("fetch", fetch);
  const loadPlayerLibraryTitles = vi.fn(async (_slug: string, refs: string[]) => ({playerLibraryTitles: refs.map(ref => card(all.find(item => item.titleRef === ref)!))}));
  const runtime = {loadPlayerLibraryTitles, authSnapshot: () => ({access_token: "t", viewer: {profile: {id: viewer}}})} as unknown as VoltRuntimeLike;
  const onFiltering = vi.fn();
  const {container} = render(<MemoryRouter><LibraryBrowser page={page} runtime={runtime} revision={0} scope={{current: null}} onPlay={vi.fn()} onFiltering={onFiltering}/></MemoryRouter>);
  return {loadPlayerLibraryTitles, onFiltering, titles: () => Array.from(container.querySelectorAll(".library-catalog-grid .browse-caption strong")).map(el => el.textContent)};
}
const pick = async (name: string, value: string) => fireEvent.change(await screen.findByRole("combobox", {name}), {target: {value}});

it("sorts and filters the whole library and fetches only the cards the page lacks", async () => {
  const {titles, loadPlayerLibraryTitles} = show(FILMS, {onPage: 1});
  await pick("Sort", "added");
  await waitFor(() => expect(titles()).toEqual(["Moon", "Primer", "Arrival"]));
  expect(loadPlayerLibraryTitles).toHaveBeenCalledExactlyOnceWith("films", ["movie:Moon", "movie:Primer"]);
  await pick("Resolution", "4K");
  expect(await screen.findByText("1 matching title")).toBeVisible();
  expect(titles()).toEqual(["Arrival"]);
  fireEvent.click(screen.getByRole("button", {name: "Unwatched"}));
  expect(await screen.findByText("0 matching titles")).toBeVisible();
});

it("remembers the choices for each person and library", async () => {
  show(FILMS);
  await pick("Sort", "rating");
  await pick("Year", "2000s");
  cleanup();
  const again = show(FILMS);
  await waitFor(() => expect(again.titles()).toEqual(["Moon", "Primer"]));
  expect(screen.getByRole("combobox", {name: "Year"})).toHaveValue("2000s");
  cleanup();
  show(FILMS, {viewer: "bob"});
  expect(await screen.findByRole("combobox", {name: "Year"})).toHaveValue("");
  cleanup();
  show(FILMS);
  fireEvent.click(await screen.findByRole("button", {name: "All"}));
  expect(localStorage.getItem("volt.libraryViews/ann")).toBe("{}");
});

it("keeps showing the library when sorting is not available", async () => {
  localStorage.setItem("volt.libraryViews/ann", JSON.stringify({1: {sort: "rating"}}));
  const {titles, onFiltering} = show(null);
  expect(await screen.findByText(/Sorting and filters could not load/)).toBeVisible();
  expect(titles()).toEqual(["Arrival"]);
  // The page above hears of it just after the message is drawn.
  await waitFor(() => expect(onFiltering).toHaveBeenLastCalledWith(false));
});

it("puts titles without the sorted value last and matches years, decades and ratings", () => {
  const names = (view: Partial<typeof DEFAULT_VIEW>) => applyView(FILMS, {...DEFAULT_VIEW, ...view}, DEFAULT_LOOKUP).map(item => item.title);
  expect(names({sort: "rating"})).toEqual(["Moon", "Arrival", "Primer"]);
  expect(names({sort: "year-old"})).toEqual(["Primer", "Moon", "Arrival"]);
  expect(names({sort: "longest"})).toEqual(["Arrival", "Moon", "Primer"]);
  expect(names({sort: "shortest"})).toEqual(["Primer", "Moon", "Arrival"]);
  expect(names({year: "2009"})).toEqual(["Moon"]);
  expect(names({year: "2000s"})).toEqual(["Moon", "Primer"]);
  expect(names({rating: "7"})).toEqual(["Arrival", "Moon"]);
  expect(names({genre: "Mystery"})).toEqual(["Moon"]);
  expect(yearChoices(FILMS)).toEqual({decades: ["2010s", "2000s"], years: ["2016", "2009", "2004"]});
});

const YOUTUBE = {id: "2", slug: "youtube", name: "YouTube", kind: "MOVIES", collectionType: "youtube"};
const VIDEOS = [
  entry("Train Across America", {subtitle: "Simon Wilson", releaseDate: "2023-05-01"}),
  entry("World Cup Challenge", {subtitle: "Sidemen", releaseDate: "2025-06-15"}),
  entry("Capsule Hotels", {subtitle: "Simon Wilson"}),
];

it("filters a video library by channel, from the menu or the Subscriptions row", async () => {
  const {titles} = show(VIDEOS, {library: YOUTUBE});
  await pick("Author", "Simon Wilson");
  await screen.findByText("2 matching titles");
  expect(titles()).toEqual(["Train Across America", "Capsule Hotels"]);
  // Busiest channel first, after All.
  const row = screen.getByRole("group", {name: "Channels"});
  expect(Array.from(row.querySelectorAll(".subscription-name")).map(el => el.textContent)).toEqual(["All channels", "Simon Wilson", "Sidemen"]);
  expect(screen.getByRole("button", {name: /Simon Wilson/})).toHaveAttribute("aria-pressed", "true");
  fireEvent.click(screen.getByRole("button", {name: /Sidemen/}));
  await screen.findByText("1 matching title");
});

it("does not offer an author filter for years or series", async () => {
  show([entry("Moon", {subtitle: "2009", year: 2009}), entry("Lost", {subtitle: "Series"})]);
  await screen.findByRole("combobox", {name: "Year"});
  expect(screen.queryByRole("combobox", {name: "Author"})).not.toBeInTheDocument();
});

it("sorts and filters videos by upload date", async () => {
  const {titles} = show(VIDEOS, {library: YOUTUBE});
  await pick("Sort", "newest");
  await waitFor(() => expect(titles()).toEqual(["World Cup Challenge", "Train Across America", "Capsule Hotels"]));
  await pick("Uploaded", "2023");
  await screen.findByText("1 matching title");
  expect(titles()).toEqual(["Train Across America"]);
});

it("matches upload windows and years", () => {
  const today = new Date(2026, 11, 13);
  expect(uploadedMatches("2026-12-10", "week", today)).toBe(true);
  expect(uploadedMatches("2026-11-01", "week", today)).toBe(false);
  expect(uploadedMatches("2026-11-20", "month", today)).toBe(true);
  expect(uploadedMatches("2024-03-03", "2024", today)).toBe(true);
  expect(uploadedMatches(null, "year", today)).toBe(false);
  expect(uploadedMatches(null, "", today)).toBe(true);
});

it("asks the server for the channel picture of a downloaded video", () => {
  expect(channelImageUrl({posterUrl:"/artwork/local/source/abc-123"} as never)).toBe("/artwork/channel/abc-123");
  expect(channelImageUrl({posterUrl:"https://image.tmdb.org/x.jpg"} as never)).toBeNull();
});
