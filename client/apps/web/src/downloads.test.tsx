import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { DownloadButton, formatBytes } from "./download-button";
import { resetDownloads, summarize, useDownloads, useDownloadsSync, type DownloadedItem } from "./downloads";
import type { VoltRuntimeLike } from "./runtime/module";

const item = (itemRef: string, change: Partial<DownloadedItem> = {}): DownloadedItem => ({
  itemRef, state: "done", percent: 100, quality: "ORIGINAL", positionMs: 0, durationMs: 60_000, watchedAtMs: null, ...change,
});
const runtime = (allowed = true) => ({
  authSnapshot: () => ({ access_token: "token", viewer: { profile: { id: "user-1" }, policy: { download_allowed: allowed } } }),
}) as unknown as VoltRuntimeLike;
const bridge = { setAccount: vi.fn(), start: vi.fn(), remove: vi.fn(), synced: vi.fn(), refresh: vi.fn(), open: vi.fn() };
let answers: Record<string, unknown>;
let requests: { query: string; variables: Record<string, unknown> }[];

const signedInRuntime = runtime();
const useSync = (signedIn = true) => useDownloadsSync(signedInRuntime, signedIn ? { id: "user-1", name: "Sam" } : null, !signedIn, signedIn ? "token" : null);
const push = (items: DownloadedItem[]) => act(() => window.__voltDownloads?.({ items, freeBytes: 5e9 }));

beforeEach(() => {
  window.VoltDownloads = bridge;
  requests = [];
  answers = {
    downloadOptions: { options: [
      { quality: "ORIGINAL", estimatedBytes: 9e9, needsPreparing: false }, { quality: "LOW", estimatedBytes: 7e8, needsPreparing: true },
    ], available: 2, message: null },
    startDownloads: { downloads: [{ id: "a", itemRef: "episode:1" }], message: null },
    syncDownloads: [],
  };
  vi.stubGlobal("fetch", vi.fn(async (_url: string, init: RequestInit) => {
    requests.push(JSON.parse(String(init.body)));
    return new Response(JSON.stringify({ data: answers }));
  }));
});
afterEach(() => {
  cleanup();
  delete window.VoltDownloads;
  resetDownloads();
  localStorage.clear();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

it("only offers downloads in the phone apps, to people who may download", () => {
  const button = (allowed: boolean) => <DownloadButton runtime={runtime(allowed)} itemRefs={["movie:1"]} subject="Arrival" />;
  const view = render(button(false));
  expect(screen.queryByRole("button")).toBeNull();
  view.rerender(button(true));
  expect(screen.getByRole("button", { name: "Download" })).toBeInTheDocument();
  delete window.VoltDownloads;
  view.rerender(button(true));
  expect(screen.queryByRole("button")).toBeNull();
});

it("asks for a quality, warns about space, and downloads only the missing episodes", async () => {
  renderHook(() => useSync());
  push([item("episode:2")]);
  render(<DownloadButton runtime={runtime()} itemRefs={["episode:1", "episode:2"]} whole="season" subject="Season 1" />);
  fireEvent.click(screen.getByRole("button", { name: "Download season" }));
  expect(await screen.findByText("This device only has 5.0 GB free.")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Download", hidden: true })).toBeDisabled();
  fireEvent.click(screen.getByRole("radio", { name: /Low/, hidden: true }));
  expect(screen.getByText(/server prepares this first/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Download", hidden: true }));
  await waitFor(() => expect(bridge.start).toHaveBeenCalled());
  expect(JSON.parse(bridge.start.mock.calls[0][0])).toEqual({
    account: "user-1", quality: "LOW", poster: null, items: [{ id: "a", itemRef: "episode:1" }],
  });
  const start = requests.find(request => request.query.includes("startDownloads("))!;
  expect(start.variables).toMatchObject({ itemRefs: ["episode:1"], quality: "LOW" });
});

it("shows progress for a whole season and lets it be cancelled", () => {
  renderHook(() => useSync());
  push([item("episode:1"), item("episode:2", { state: "downloading", percent: 50 })]);
  render(<DownloadButton runtime={runtime()} itemRefs={["episode:1", "episode:2"]} whole="season" subject="Season 1" />);
  fireEvent.click(screen.getByRole("button", { name: "Downloading 75%" }));
  fireEvent.click(screen.getByRole("button", { name: "Cancel download", hidden: true }));
  expect(JSON.parse(bridge.remove.mock.calls[0][0])).toEqual(["episode:1", "episode:2"]);
});

it("sends what was watched offline and passes on the server's answer", async () => {
  answers.syncDownloads = [{ itemRef: "movie:1", positionMs: 0, played: true, updatedAtMs: 9, allowed: true }];
  renderHook(() => useSync());
  expect(JSON.parse(bridge.setAccount.mock.calls[0][0])).toEqual({ id: "user-1", name: "Sam" });
  push([item("movie:1", { positionMs: 59_000.4, watchedAtMs: 1234 }), item("movie:2"), item("movie:3", { state: "downloading" })]);
  await waitFor(() => expect(bridge.synced).toHaveBeenCalled(), { timeout: 3000 });
  expect(requests[0].variables.entries).toEqual([
    { itemRef: "movie:1", positionMs: 59_000, durationMs: 60_000, watchedAtMs: 1234 }, { itemRef: "movie:2" },
  ]);
  expect(JSON.parse(bridge.synced.mock.calls[0][0])[0]).toMatchObject({ itemRef: "movie:1", played: true, sentWatchedAtMs: 1234 });
});

it("still reports a title that was watched and then deleted, without showing it", async () => {
  answers.syncDownloads = [{ itemRef: "movie:1", positionMs: 0, played: true, updatedAtMs: 9, allowed: true }];
  const view = renderHook(() => { useSync(); return useDownloads(); });
  push([item("movie:1", { state: "removed", positionMs: 59_000, watchedAtMs: 1234 })]);
  expect(view.result.current.items).toEqual([]);
  await waitFor(() => expect(bridge.synced).toHaveBeenCalled(), { timeout: 3000 });
  expect(requests[0].variables.entries).toEqual([{ itemRef: "movie:1", positionMs: 59_000, durationMs: 60_000, watchedAtMs: 1234 }]);
});

it("gets a new link for a download the server has forgotten, once", async () => {
  renderHook(() => useSync());
  push([item("episode:1", { state: "expired", percent: 40, quality: "MEDIUM" })]);
  await waitFor(() => expect(bridge.start).toHaveBeenCalledTimes(1), { timeout: 3000 });
  expect(JSON.parse(bridge.start.mock.calls[0][0]).quality).toBe("MEDIUM");
  push([item("episode:1", { state: "expired", percent: 40, quality: "MEDIUM" })]);
  await new Promise(resolve => setTimeout(resolve, 1200));
  expect(bridge.start).toHaveBeenCalledTimes(1);
});

it("hides downloads once nobody is signed in", () => {
  renderHook(() => useSync(false));
  expect(bridge.setAccount).toHaveBeenCalledWith("null");
});

it("sums up a group of titles", () => {
  expect(summarize([], ["a", "b"])).toMatchObject({ state: "none", missing: ["a", "b"] });
  expect(summarize([item("a")], ["a", "b"])).toMatchObject({ state: "none", missing: ["b"] });
  expect(summarize([item("a"), item("b")], ["a", "b"]).state).toBe("done");
  expect(summarize([item("a"), item("b", { state: "failed", message: "Low on space" })], ["a", "b"])).toMatchObject({ state: "failed", message: "Low on space" });
  expect(summarize([item("a", { state: "queued", percent: null })], ["a"])).toMatchObject({ state: "active", percent: null });
  expect([formatBytes(1.25e9), formatBytes(4.4e7), formatBytes(10)]).toEqual(["1.3 GB", "44 MB", "1 MB"]);
});
