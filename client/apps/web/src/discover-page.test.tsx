import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { browserUuid } from "@volt/web-foundation";
import { DiscoverPage } from "./discover-page";
import type { VoltRuntimeLike } from "./runtime/module";

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });
const library = { id: "1", name: "Movies", slug: "movies", kind: "MOVIES" };
const item = { titleRef: "movie:1", titleSlug: "arrival", title: "Arrival", subtitle: "2016", posterUrl: "/artwork/poster.webp" };
function runtime() {
  return {
    loadPlayerLibraries: vi.fn(async () => ({ playerLibraries: [library] })),
    loadPlayerLibrary: vi.fn(),
    loadPlayerSearch: vi.fn(async () => ({ playerSearch: { totalCount: 10000, libraries: [{ library, items: [item], totalCount: 10000 }] } })),
    recordRecommendationInteractions: vi.fn(async () => 1),
  } as unknown as VoltRuntimeLike;
}

describe("mobile discovery", () => {
  it("does not download the catalogue just to show library navigation", async () => {
    const api = runtime();
    render(<MemoryRouter initialEntries={["/player/discover?view=libraries"]}><DiscoverPage runtime={api} /></MemoryRouter>);
    expect(await screen.findByRole("link", { name: "Movies" })).toHaveAttribute("href", "/player/movies");
    expect(api.loadPlayerSearch).not.toHaveBeenCalled();
    expect(api.loadPlayerLibrary).not.toHaveBeenCalled();
  });
  it("pages large saved lists on the server and uses portrait artwork", async () => {
    const api = runtime();
    const { container } = render(<MemoryRouter><DiscoverPage runtime={api} favoritesOnly /></MemoryRouter>);
    await screen.findByRole("link", { name: /Arrival/ });
    expect(api.loadPlayerSearch).toHaveBeenLastCalledWith("", { limit: 24, offset: 0 }, true);
    expect(container.querySelector("img")).toHaveAttribute("src", "/artwork/poster.webp");
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    await waitFor(() => expect(api.loadPlayerSearch).toHaveBeenLastCalledWith("", { limit: 24, offset: 24 }, true));
    expect(api.loadPlayerLibrary).not.toHaveBeenCalled();
  });
  it("ignores an older search response and reports failures with a retry", async () => {
    const api = runtime();
    let complete!: (data: unknown) => void;
    vi.mocked(api.loadPlayerSearch).mockImplementationOnce(() => new Promise(resolve => complete = resolve));
    render(<MemoryRouter initialEntries={["/player/discover?q=old"]}><DiscoverPage runtime={api} /></MemoryRouter>);
    await waitFor(() => expect(api.loadPlayerSearch).toHaveBeenCalledTimes(1));
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "arrival" } });
    await screen.findByRole("link", { name: /Arrival/ });
    await act(async () => complete({ playerSearch: { totalCount: 0, libraries: [] } }));
    expect(screen.getByRole("link", { name: /Arrival/ })).toBeTruthy();
    vi.mocked(api.loadPlayerSearch).mockRejectedValueOnce(new Error("offline"));
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "new" } });
    fireEvent.click(await screen.findByRole("button", { name: "Try again" }));
    await screen.findByRole("link", { name: /Arrival/ });
  });
  it("generates valid event UUIDs on iOS LAN HTTP without randomUUID", () => {
    vi.stubGlobal("crypto", { getRandomValues: crypto.getRandomValues.bind(crypto) });
    const ids = new Set(Array.from({ length: 100 }, browserUuid));
    expect(ids.size).toBe(100);
    for (const id of ids) expect(id).toMatch(/^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/);
  });
});
