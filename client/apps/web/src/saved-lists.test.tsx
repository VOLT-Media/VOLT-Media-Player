import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, expect, it, vi } from "vitest";
import type { VoltRuntimeLike } from "./runtime/module";
import { AddToButton, COLLECTION_ROUTE, COLLECTIONS_ROUTE, CollectionsPage, PLAYLIST_ROUTE, SavedListPage, savedListRoute, type SavedList, type SavedTitle } from "./saved-lists";

afterEach(() => { cleanup(); vi.restoreAllMocks(); });

const title = (itemId: string, name: string, more: Partial<SavedTitle> = {}): SavedTitle => ({
  itemId, kind: "MOVIE", title: name, episodeTitle: null, subtitle: "2016", posterUrl: null, librarySlug: "movies",
  titleSlug: name.toLowerCase(), seasonSlug: null, playableRef: itemId, ...more,
});
const list = (id: string, name: string, titles: SavedTitle[], more: Partial<SavedList> = {}): SavedList => ({
  id, name, updatedAtMs: 1, itemIds: titles.map(item => item.itemId), titles, ...more,
});
const runtimeWith = (methods: Partial<Record<keyof VoltRuntimeLike, unknown>>) => methods as unknown as VoltRuntimeLike;
const pages = (runtime: VoltRuntimeLike, at: string) => render(<MemoryRouter initialEntries={[at]}><Routes>
  <Route path={COLLECTIONS_ROUTE} element={<CollectionsPage runtime={runtime} />} />
  <Route path={COLLECTION_ROUTE} element={<SavedListPage runtime={runtime} kind="collection" />} />
  <Route path={PLAYLIST_ROUTE} element={<SavedListPage runtime={runtime} kind="playlist" />} />
</Routes></MemoryRouter>);

it("adds a movie to a list, takes it out of one saved by another app, and undoes a failed change", async () => {
  const changeSavedList = vi.fn(async (operation: string, input: { itemIds?: string[] }) =>
    ({ [operation]: { id: "c1", name: "Rainy days", itemIds: input.itemIds ?? [] } }));
  const runtime = runtimeWith({
    loadSavedLists: vi.fn(async () => ({ collections: [list("c1", "Rainy days", [])], playlists: [list("p1", "Tonight", [], { itemIds: ["7"] })] })),
    changeSavedList,
  });
  render(<AddToButton runtime={runtime} itemRef="movie:7" title="Arrival" />);
  fireEvent.click(screen.getByRole("button", { name: "Add Arrival to a collection or playlist" }));
  const collection = await screen.findByRole("checkbox", { name: /Rainy days/ });
  expect(collection).not.toBeChecked();
  fireEvent.click(collection);
  expect(collection).toBeChecked();
  expect(changeSavedList).toHaveBeenLastCalledWith("addCollectionItems", { collectionId: "c1", itemIds: ["movie:7"] });
  await waitFor(() => expect(collection).toHaveAttribute("aria-busy", "false"));

  const playlist = screen.getByRole("checkbox", { name: /Tonight/ });
  expect(playlist).toBeChecked();
  changeSavedList.mockRejectedValueOnce(new Error("offline"));
  fireEvent.click(playlist);
  expect(changeSavedList).toHaveBeenLastCalledWith("removePlaylistItems", { playlistId: "p1", entryIds: ["7"] });
  expect(await screen.findByRole("alert")).toHaveTextContent("couldn’t be saved");
  expect(playlist).toBeChecked();

  fireEvent.keyDown(playlist, { key: "Escape" });
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

it("offers only the lists that suit a title, and makes a new one holding it", async () => {
  const changeSavedList = vi.fn(async (operation: string) => ({ [operation]: { id: "p9", name: "Friday", itemIds: ["episode:1"] } }));
  const runtime = runtimeWith({ loadSavedLists: vi.fn(async () => ({ collections: [], playlists: [] })), changeSavedList });
  render(<AddToButton compact runtime={runtime} itemRef="episode:1" title="Pilot" />);
  fireEvent.click(screen.getByRole("button", { name: "Add Pilot to a playlist" }));
  const create = await screen.findByRole("button", { name: "New playlist" });
  expect(screen.queryByRole("button", { name: "New collection" })).not.toBeInTheDocument();
  fireEvent.click(create);
  expect(screen.getByRole("button", { name: "Create and add" })).toBeDisabled();
  fireEvent.change(screen.getByLabelText("Playlist name"), { target: { value: "  Friday " } });
  fireEvent.click(screen.getByRole("button", { name: "Create and add" }));
  expect(changeSavedList).toHaveBeenCalledWith("createPlaylist", { name: "Friday", itemIds: ["episode:1"] });
  expect(await screen.findByRole("checkbox", { name: /Friday/ })).toBeChecked();
});

it("reorders and removes playlist entries, keeping focus on the row", async () => {
  const titles = [title("movie:1", "Arrival"), title("episode:2", "Station Eleven", { kind: "EPISODE", episodeTitle: "One", subtitle: "S1 E1" })];
  // Entry 3 repeats a title and entry 4 is no longer in the library.
  let items = [["a", "movie:1"], ["b", "episode:2"], ["c", "movie:1"], ["d", "movie:gone"]].map(([id, itemId], position) => ({ id, itemId, position }));
  const changeSavedList = vi.fn(async (operation: string, input: { playlistItemId?: string; newIndex?: number; entryIds?: string[] }) => {
    if (input.playlistItemId) {
      const moved = items.find(item => item.id === input.playlistItemId)!;
      items = items.filter(item => item !== moved);
      items.splice(input.newIndex!, 0, moved);
    } else items = items.filter(item => !input.entryIds!.includes(item.id));
    items = items.map((item, position) => ({ ...item, position }));
    return { [operation]: {} };
  });
  const runtime = runtimeWith({
    loadSavedList: vi.fn(async () => ({ playlist: list("p1", "Tonight", titles, { items, itemIds: items.map(item => item.itemId) }) })), changeSavedList,
  });
  pages(runtime, savedListRoute("playlist", "p1"));
  expect(await screen.findByRole("heading", { level: 1, name: "Tonight" })).toBeInTheDocument();
  expect(screen.getAllByRole("link", { name: /^Play / }).map(link => link.getAttribute("aria-label"))).toEqual(["Play Arrival", "Play One", "Play Arrival"]);
  // Each entry keeps its place, so a title that repeats plays on from the right one.
  expect(screen.getByRole("link", { name: "Play" })).toHaveAttribute("href", "/player/watch/movie%3A1?playlist=p1&entry=a");
  expect(screen.getAllByRole("link", { name: "Play Arrival" })[1]).toHaveAttribute("href", "/player/watch/movie%3A1?playlist=p1&entry=c");
  expect(screen.getByText(/1 title isn’t available right now/)).toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "Edit" }));
  const rows = () => screen.getAllByRole("listitem");
  expect(rows()).toHaveLength(4);
  const down = within(rows()[0]).getByRole("button", { name: "Move Arrival down" });
  down.focus();
  fireEvent.click(down);
  expect(changeSavedList).toHaveBeenLastCalledWith("movePlaylistItem", { playlistId: "p1", playlistItemId: "a", newIndex: 1 });
  expect(rows()[1]).toContainElement(document.activeElement as HTMLElement);
  await waitFor(() => expect(runtime.loadSavedList).toHaveBeenCalledTimes(2));

  fireEvent.click(within(rows()[3]).getByRole("button", { name: "Remove Unavailable title" }));
  expect(changeSavedList).toHaveBeenLastCalledWith("removePlaylistItems", { playlistId: "p1", entryIds: ["d"] });
  await waitFor(() => expect(rows()).toHaveLength(3));
  expect(document.activeElement).toBe(within(rows()[2]).getByRole("button", { name: "Remove Arrival" }));
});

it("renames a collection, and deletes it only after asking", async () => {
  const changeSavedList = vi.fn(async (operation: string, input: { name?: string }) =>
    ({ [operation]: operation === "deleteCollection" ? true : { id: "c1", name: input.name, itemIds: [] } }));
  const runtime = runtimeWith({
    loadSavedLists: vi.fn(async () => ({ collections: [], playlists: [] })),
    loadSavedList: vi.fn(async () => ({ collection: list("c1", "Favourites", [title("series:1", "Station", { kind: "SERIES", playableRef: null })]) })), changeSavedList,
  });
  pages(runtime, savedListRoute("collection", "c1"));
  expect(await screen.findByRole("link", { name: /Station/ })).toHaveAttribute("href", "/player/movies/station");
  fireEvent.click(screen.getByRole("button", { name: "Rename" }));
  fireEvent.change(screen.getByLabelText("Collection name"), { target: { value: "Best" } });
  fireEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Best" })).toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "Delete" }));
  expect(screen.getByRole("button", { name: "Keep it" })).toHaveFocus();
  expect(changeSavedList).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button", { name: "Delete collection" }));
  expect(await screen.findByText(/Group movies and shows in a collection/)).toBeInTheDocument();
  expect(changeSavedList).toHaveBeenLastCalledWith("deleteCollection", "c1");
});
