import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, useLocation, useNavigate } from "react-router-dom";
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

  it("shows downloads and saved links in the phone library's landscape grids", async () => {
    const api = runtime();
    const youtube = { ...library, name: "Archive", slug: "archive", kind: "MIXED", collectionType: "youtube" };
    const url = "https://www.youtube.com/watch?v=M7lc1UVf-VE";
    vi.stubGlobal("matchMedia", vi.fn(() => ({ matches: true })));
    vi.mocked(api.loadPlayerLibraries).mockResolvedValue({ playerLibraries: [youtube] });
    vi.mocked(api.loadPlayerLibrary).mockResolvedValue({
      playerLibrary: {
        library: youtube, totalCount: 1,
        items: [{ ...item, title: "Download", backdropUrl: "/artwork/backdrop.webp" }],
        externalVideos: [{ id: "M7lc1UVf-VE", title: "Saved video", url }],
      },
    });
    render(<MemoryRouter initialEntries={["/player/discover?view=libraries"]}><DiscoverPage runtime={api} /></MemoryRouter>);
    const saved = await screen.findByRole("link", { name: "Saved video (opens on YouTube)" });
    const download = screen.getByRole("link", { name: /Download/ });
    expect(saved.closest("ul")).toHaveClass("library-video-grid");
    expect(saved).toHaveAttribute("href", url);
    expect(download.closest(".expandable-grid")).toHaveClass("library-video-grid");
    expect(download.querySelector("img")).toHaveAttribute("src", "/artwork/backdrop.webp");
  });
  it("groups YouTube videos into channel cards that open the channel's videos", async () => {
    const api = runtime();
    const youtube = { ...library, id: "2", name: "Youtube", slug: "youtube", kind: "MOVIES", collectionType: "youtube" };
    const video = (n: number, channel: string) => ({ ...item, titleRef: `movie:${n}`, titleSlug: `v${n}`, title: `Video ${n}`, subtitle: channel, backdropUrl: `/artwork/${n}.webp` });
    vi.mocked(api.loadPlayerLibraries).mockResolvedValue({ playerLibraries: [library, youtube] });
    vi.mocked(api.loadPlayerSearch).mockResolvedValue({ playerSearch: { totalCount: 3, libraries: [
      { library: youtube, items: [video(1, "Sidemen"), video(2, "Mat Armstrong"), video(3, "Sidemen")], totalCount: 3 },
    ] } });
    render(<MemoryRouter initialEntries={["/player/discover"]}><DiscoverPage runtime={api} /></MemoryRouter>);
    const card = await screen.findByRole("link", { name: "Sidemen, 2 videos" });
    expect(card).toHaveAttribute("href", "/player/discover?channel=Sidemen");
    expect(screen.getByRole("link", { name: "Mat Armstrong, 1 video" })).toBeInTheDocument();
    expect(api.loadPlayerSearch).toHaveBeenCalledWith("Youtube", { limit: 200, offset: 0 });
    cleanup();
    render(<MemoryRouter initialEntries={["/player/discover?channel=Sidemen"]}><DiscoverPage runtime={api} /></MemoryRouter>);
    expect(await screen.findByRole("heading", { name: "Sidemen" })).toBeInTheDocument();
    const first = await screen.findByRole("link", { name: /Video 1/ });
    expect(first.closest(".expandable-grid")).toHaveClass("library-video-grid");
    expect(screen.queryByRole("link", { name: /Video 2/ })).toBeNull();
  });
  it("shows people whose name matches, also when no title does", async () => {
    const api = runtime();
    vi.mocked(api.loadPlayerSearch).mockResolvedValue({ playerSearch: { totalCount: 0, libraries: [] } });
    api.searchPeople = vi.fn(async () => ({ searchPeople: [{ id: "tmdb-1", name: "Amy Adams", photoUrl: null, titleCount: 1 }] }));
    render(<MemoryRouter initialEntries={["/player/discover?q=amy"]}><DiscoverPage runtime={api} /></MemoryRouter>);
    const person = await screen.findByRole("link", { name: /Amy Adams/ });
    expect(person).toHaveAttribute("href", "/player/person/tmdb-1");
    expect(person).toHaveTextContent("1 title");
    expect(screen.queryByText(/No results|Nothing matches/)).toBeNull();
    cleanup();
    vi.mocked(api.searchPeople).mockRejectedValue(new Error("older server"));
    vi.mocked(api.loadPlayerSearch).mockResolvedValue({ playerSearch: { totalCount: 1, libraries: [{ library, items: [item], totalCount: 1 }] } });
    render(<MemoryRouter initialEntries={["/player/discover?q=arr"]}><DiscoverPage runtime={api} /></MemoryRouter>);
    expect(await screen.findByRole("link", { name: /Arrival/ })).toBeVisible();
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
  it("keeps rapid edits immediate, commits the final query, and follows Back and Forward", async () => {
    function LocationControls() {
      const location = useLocation();
      const navigate = useNavigate();
      return <><output data-testid="url">{location.search}</output>
        <button onClick={() => navigate(-1)}>Back</button><button onClick={() => navigate(1)}>Forward</button></>;
    }
    const api = runtime();
    render(<MemoryRouter initialEntries={["/player/discover?q=prior", "/player/discover"]} initialIndex={1}>
      <LocationControls/><DiscoverPage runtime={api}/>
    </MemoryRouter>);
    const input = screen.getByRole("searchbox");
    for (const value of ["a", "ar", "arr", "arri", "arrival"]) {
      fireEvent.change(input, {target: {value}});
      expect(input).toHaveValue(value);
    }
    await screen.findByRole("link", {name: /Arrival/});
    expect(api.loadPlayerSearch).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("url")).toHaveTextContent("?q=arrival");
    fireEvent.change(input, {target: {value: "discard pending edit"}});
    fireEvent.click(screen.getByText("Back"));
    await waitFor(() => expect(input).toHaveValue("prior"));
    fireEvent.click(screen.getByText("Forward"));
    await waitFor(() => expect(input).toHaveValue("arrival"));
    expect(screen.getByTestId("url")).toHaveTextContent("?q=arrival");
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
