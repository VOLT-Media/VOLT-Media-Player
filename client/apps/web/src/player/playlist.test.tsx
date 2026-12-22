import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { VoltRuntimeLike } from "../runtime/module";
import { playlistQueue, playlistWatchRoute, usePlaylistQueue, type Playlist } from "./playlist";

const title = (itemId: string, over: Partial<Playlist["titles"][number]> = {}) => ({
  itemId, kind: "MOVIE", title: `Film ${itemId}`, episodeTitle: null, subtitle: "2021", posterUrl: null,
  librarySlug: "films", titleSlug: itemId, seasonSlug: null, playableRef: `movie:${itemId}`, ...over,
});
/** a, b, a again, one that is gone, one that cannot be played, c */
const list: Playlist = {
  id: "p 1", name: "Tonight", titles: [title("a"), title("b"), title("x", { playableRef: null }),
    title("c", { kind: "EPISODE", playableRef: "episode:c", title: "Station Eleven", episodeTitle: "Wheel of Fire", subtitle: "Season 1 / Episode 1" })],
  items: [["1", "a"], ["2", "b"], ["3", "a"], ["4", "gone"], ["5", "x"], ["6", "c"]].map(([id, itemId]) => ({ id, itemId })),
};
const around = (entry: string | null, ref: string) => {
  const queue = playlistQueue(list, entry, ref);
  return queue && [queue.previous?.id ?? null, queue.next?.id ?? null];
};
afterEach(cleanup);

describe("playing a playlist in order", () => {
  it("tells repeated titles apart and passes over what cannot be played", () => {
    expect(around("1", "movie:a")).toEqual([null, "2"]);
    expect(around("3", "movie:a")).toEqual(["2", "6"]);
    expect(around("6", "episode:c")).toEqual(["3", null]);
  });

  it("finds its place again when an entry was replaced, and gives up when the title is gone", () => {
    expect(around("removed", "movie:b")).toEqual(["1", "3"]);
    expect(around("2", "movie:z")).toBeNull();
  });

  it("keeps the place in the address", () => {
    expect(playlistWatchRoute("p 1", "2", "movie:b")).toBe("/player/watch/movie%3Ab?playlist=p+1&entry=2");
  });

  it("sets what plays next, ends with the playlist, and lets go when it is left", async () => {
    const runtime = { loadSavedList: vi.fn(async () => ({ playlist: list })), setQueuedNext: vi.fn(), clearQueuedNext: vi.fn() };
    const { result, rerender, unmount } = renderHook(({ entry, ref }) =>
      usePlaylistQueue(runtime as unknown as VoltRuntimeLike, "p 1", entry, ref), { initialProps: { entry: "3", ref: "movie:a" } });
    await waitFor(() => expect(result.current?.name).toBe("Tonight"));
    expect(runtime.setQueuedNext).toHaveBeenLastCalledWith("movie:a", expect.objectContaining({
      playableRef: "episode:c", itemKind: "EPISODE", playableTitle: "Wheel of Fire", title: "Station Eleven",
    }));
    rerender({ entry: "6", ref: "episode:c" });
    expect(runtime.setQueuedNext).toHaveBeenLastCalledWith("episode:c", null);
    unmount();
    expect(runtime.clearQueuedNext.mock.invocationCallOrder.at(-1)).toBeGreaterThan(runtime.setQueuedNext.mock.invocationCallOrder.at(-1)!);
  });

  it("leaves a title alone when the playlist cannot be loaded", async () => {
    const runtime = { loadSavedList: vi.fn(async () => { throw new Error("offline"); }), setQueuedNext: vi.fn(), clearQueuedNext: vi.fn() };
    const { result } = renderHook(() => usePlaylistQueue(runtime as unknown as VoltRuntimeLike, "p 1", "1", "movie:a"));
    await waitFor(() => expect(runtime.loadSavedList).toHaveBeenCalled());
    expect(result.current).toBeNull();
    expect(runtime.setQueuedNext).not.toHaveBeenCalled();
  });
});
