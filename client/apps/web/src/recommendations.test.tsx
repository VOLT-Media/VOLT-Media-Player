import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { RecommendationCard, RecommendationShelf, type RecommendationPage } from "./recommendations";
import type { VoltRuntimeLike } from "./runtime/module";

const page: RecommendationPage = { requestId: "server-issued", modelVersion: "adaptive-v1", surface: "for_you", label: "For You", confidence: .5,
  items: [{ itemRef: "movie:b", title: "Server Ranked First", kind: "movie", year: 2026, backdropUrl: "/artwork/local.webp", reasons: ["Matches your recent viewing"] },
    { itemRef: "movie:a", title: "Alphabetically First", kind: "movie", reasons: ["Available in your library"] }] };
function runtime() { return { loadRecommendations: vi.fn().mockResolvedValue({ recommendations: page }), recordRecommendationInteractions: vi.fn().mockResolvedValue({}),
  loadRecommendationTarget: vi.fn().mockResolvedValue({ recommendationTarget: { librarySlug: "movies", titleSlug: "server-ranked-first" } }) } as unknown as VoltRuntimeLike; }
afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.useRealTimers(); });

describe("server-owned recommendations", () => {
  it("requests a surface from Volt and preserves server ranking without per-card explanations", async () => {
    vi.stubGlobal("IntersectionObserver", undefined);
    const api = runtime();
    render(<MemoryRouter><RecommendationShelf runtime={api} surface="for_you" /></MemoryRouter>);
    await screen.findByRole("button", { name: "Open Server Ranked First" });
    expect(api.loadRecommendations).toHaveBeenCalledWith({ surface: "for_you", anchorRef: undefined, limit: 12, device: "web" });
    const cards = screen.getAllByRole("button", { name: /^Open / });
    expect(cards[0].getAttribute("aria-label")).toBe("Open Server Ranked First");
    // Reasons stay in the payload; cards no longer render "Why this title?".
    expect(screen.queryByText("Matches your recent viewing")).toBeNull();
    expect(screen.queryByText("Why this title?")).toBeNull();
    expect(api.recordRecommendationInteractions).not.toHaveBeenCalled();
  });
  it("does not count off-screen or fleeting appearances as impressions", async () => {
    vi.useFakeTimers();
    let callback: IntersectionObserverCallback = () => {};
    vi.stubGlobal("IntersectionObserver", class { constructor(cb: IntersectionObserverCallback) { callback = cb; } observe() {} disconnect() {} });
    const api = runtime();
    render(<MemoryRouter><RecommendationCard runtime={api} page={page} item={page.items[0]} position={0} /></MemoryRouter>);
    act(() => { callback([{ isIntersecting: false, intersectionRatio: 0 } as IntersectionObserverEntry], {} as IntersectionObserver); vi.advanceTimersByTime(1000); });
    expect(api.recordRecommendationInteractions).not.toHaveBeenCalled();
    act(() => { callback([{ isIntersecting: true, intersectionRatio: .8 } as IntersectionObserverEntry], {} as IntersectionObserver); vi.advanceTimersByTime(200); callback([{ isIntersecting: false } as IntersectionObserverEntry], {} as IntersectionObserver); vi.advanceTimersByTime(1000); });
    expect(api.recordRecommendationInteractions).not.toHaveBeenCalled();
    act(() => { callback([{ isIntersecting: true, intersectionRatio: .8 } as IntersectionObserverEntry], {} as IntersectionObserver); vi.advanceTimersByTime(700); });
    expect(api.recordRecommendationInteractions).toHaveBeenCalledTimes(1);
    const events = vi.mocked(api.recordRecommendationInteractions).mock.calls[0][0] as Record<string, unknown>[];
    expect(events[0]).toMatchObject({ kind: "impression", requestId: "server-issued", itemRef: "movie:b", position: 0 });
  });
  it("sends clicks against the issued request and resolves navigation on the server", async () => {
    const api = runtime();
    render(<MemoryRouter><RecommendationCard runtime={api} page={page} item={page.items[0]} position={0} /></MemoryRouter>);
    fireEvent.click(screen.getByRole("button", { name: "Open Server Ranked First" }));
    await waitFor(() => expect(api.loadRecommendationTarget).toHaveBeenCalledWith("movie:b"));
    const calls = vi.mocked(api.recordRecommendationInteractions).mock.calls.flatMap(c => c[0]) as Record<string, unknown>[];
    expect(calls.map(e => e.kind)).toEqual(["impression", "click"]);
    expect(calls.every(e => e.requestId === "server-issued")).toBe(true);
  });
  it("supports an empty library and retries a failed server request", async () => {
    vi.stubGlobal("IntersectionObserver", undefined);
    const api = runtime();
    vi.mocked(api.loadRecommendations).mockRejectedValueOnce(new Error("offline")).mockResolvedValue({ recommendations: { ...page, items: [] } });
    render(<MemoryRouter><RecommendationShelf runtime={api} surface="rediscover" /></MemoryRouter>);
    fireEvent.click(await screen.findByRole("button", { name: "Try again" }));
    expect(await screen.findByText(/Your favourites will appear/)).toBeTruthy();
    expect(api.recordRecommendationInteractions).not.toHaveBeenCalled();
  });
  it("opens a phone recommendation inline and retains its original trigger", async () => {
    vi.stubGlobal("matchMedia", vi.fn(() => ({ matches: true })));
    const api = runtime();
    const detail = { titleRef: "movie:b", titleSlug: "server-ranked-first", title: "Server Ranked First", runtimeMs: null };
    api.loadPlayerTitle = vi.fn().mockResolvedValue({ playerTitle: detail });
    const select = vi.fn();
    render(<MemoryRouter><RecommendationCard runtime={api} page={page} item={page.items[0]} position={0} onSelect={select} /></MemoryRouter>);
    const trigger = screen.getByRole("button", { name: "Open Server Ranked First" });
    fireEvent.click(trigger);
    await waitFor(() => expect(select).toHaveBeenCalledWith({ item: detail, librarySlug: "movies" }, trigger));
    expect(trigger).not.toBeDisabled();
  });
  it("opens the resolved detail route on TV even when the shelf offers an inline preview", async () => {
    const userAgent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("VIDAA SmartTV");
    try {
      const api = runtime();
      api.loadPlayerTitle = vi.fn();
      const select = vi.fn();
      render(<MemoryRouter><Routes>
        <Route path="/" element={<RecommendationCard runtime={api} page={page} item={page.items[0]} position={0} onSelect={select} />} />
        <Route path="/player/movies/server-ranked-first" element={<h1>Movie details</h1>} />
      </Routes></MemoryRouter>);
      fireEvent.click(screen.getByRole("button", { name: "Details for Server Ranked First" }));
      expect(await screen.findByRole("heading", { name: "Movie details" })).toBeTruthy();
      expect(api.loadRecommendationTarget).toHaveBeenCalledWith("movie:b");
      expect(api.loadPlayerTitle).not.toHaveBeenCalled();
      expect(select).not.toHaveBeenCalled();
      const events = vi.mocked(api.recordRecommendationInteractions).mock.calls.flatMap(call => call[0]);
      expect(events).toMatchObject([{ kind: "impression", requestId: page.requestId }, { kind: "click", requestId: page.requestId }]);
    } finally {
      userAgent.mockRestore();
    }
  });
  it("resolves a TV recommendation directly to the next available episode", async () => {
    const userAgent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    try {
      const api = runtime();
      api.loadPlayerTitle = vi.fn().mockResolvedValue({ playerTitle: { kind: "SERIES", nextUpEntry: { playableRef: "episode:next" } } });
      render(<MemoryRouter><Routes>
        <Route path="/" element={<RecommendationCard runtime={api} page={page} item={page.items[0]} position={0} />} />
        <Route path="/player/watch/:playableRef" element={<h1>Playback</h1>} />
      </Routes></MemoryRouter>);
      fireEvent.click(screen.getByRole("button", { name: "Play Server Ranked First" }));
      expect(await screen.findByRole("heading", { name: "Playback" })).toBeVisible();
      expect(api.loadPlayerTitle).toHaveBeenCalledWith("movies", "server-ranked-first");
    } finally { userAgent.mockRestore(); }
  });
  it("discards an earlier response after the recommendation surface changes", async () => {
    vi.stubGlobal("IntersectionObserver", undefined);
    const api = runtime(); let complete: (v: unknown) => void = () => {};
    vi.mocked(api.loadRecommendations).mockImplementationOnce(() => new Promise(resolve => { complete = resolve; }));
    const view = render(<MemoryRouter><RecommendationShelf runtime={api} surface="for_you" /></MemoryRouter>);
    view.rerender(<MemoryRouter><RecommendationShelf runtime={api} surface="shows" /></MemoryRouter>);
    await screen.findByRole("button", { name: "Open Server Ranked First" });
    await act(async () => complete({ recommendations: { ...page, label: "Stale result", items: [] } }));
    expect(screen.queryByText("Stale result")).toBeNull();
    expect(screen.getByRole("button", { name: "Open Server Ranked First" })).toBeTruthy();
  });
});
