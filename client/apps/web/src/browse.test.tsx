import {cleanup, fireEvent, render, screen, waitFor} from "@testing-library/react";
import {afterEach, describe, expect, it, vi} from "vitest";
import {ArtworkAccessToken, BrowseArtwork, BrowseShelf} from "./browse";
import { episodePlayback, resolveTitlePlayback } from "./tv-browse-playback";
import type { PlayerSeasonDetail, VoltRuntimeLike } from "./runtime/module";

afterEach(()=>{cleanup();vi.restoreAllMocks();vi.unstubAllGlobals();});

it("loads local artwork with the viewer token and leaves provider artwork public", async () => {
  const path = "/artwork/local/source/example";
  const revokeObjectURL = vi.fn();
  const ImageURL = class extends URL {
    static createObjectURL = vi.fn(() => "blob:thumbnail");
    static revokeObjectURL = revokeObjectURL;
  };
  const fetchImage = vi.fn().mockResolvedValue({ ok: true, blob: async () => new Blob() });
  vi.stubGlobal("URL", ImageURL);
  vi.stubGlobal("fetch", fetchImage);
  const { container, unmount } = render(<ArtworkAccessToken.Provider value="viewer-token">
    <BrowseArtwork url={path} title="Local video" />
    <BrowseArtwork url="https://i.ytimg.com/example.jpg" title="YouTube video" />
  </ArtworkAccessToken.Provider>);

  await waitFor(() => expect(container.querySelector('img[src="blob:thumbnail"]')).toBeInTheDocument());
  expect(fetchImage).toHaveBeenCalledExactlyOnceWith(path, expect.objectContaining({
    headers: { authorization: "Bearer viewer-token" }, redirect: "error",
  }));
  expect(container.querySelector('img[src="https://i.ytimg.com/example.jpg"]')).toBeInTheDocument();
  unmount();
  expect(revokeObjectURL).toHaveBeenCalledWith("blob:thumbnail");
});
describe("artwork rail controls",()=>{
  it("centers arrows on artwork and pages the rail without scrolling the document",()=>{
    vi.spyOn(HTMLElement.prototype,"clientWidth","get").mockReturnValue(300);
    vi.spyOn(HTMLElement.prototype,"scrollWidth","get").mockReturnValue(900);
    vi.spyOn(HTMLElement.prototype,"getBoundingClientRect").mockImplementation(function(this:HTMLElement){
      const art=this.classList.contains("browse-artwork");
      return {x:0,y:art?30:10,left:0,top:art?30:10,right:300,bottom:art?210:240,width:300,height:art?180:230,toJSON:()=>({})};
    });
    const {container}=render(<BrowseShelf title="Test titles"><div className="browse-artwork"/></BrowseShelf>);
    const next=screen.getByRole("button",{name:"Next in Test titles"});
    expect(next).toHaveStyle({top:"110px"});
    const rail=container.querySelector<HTMLElement>(".browse-shelf-items")!;
    rail.scrollBy=vi.fn();
    fireEvent.click(next);
    expect(rail.scrollBy).toHaveBeenCalledWith({left:240,behavior:"smooth"});
    rail.scrollLeft=600;fireEvent.scroll(rail);
    expect(next).toHaveAttribute("aria-disabled","true");
    fireEvent.click(next);
    expect(rail.scrollBy).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button",{name:"Previous in Test titles"})).toBeVisible();
  });
  it("omits arrows for a rail that fits on screen",()=>{
    vi.spyOn(HTMLElement.prototype,"clientWidth","get").mockReturnValue(600);
    vi.spyOn(HTMLElement.prototype,"scrollWidth","get").mockReturnValue(600);
    render(<BrowseShelf title="Short shelf"><div className="browse-artwork"/></BrowseShelf>);
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });

  it("renders TV shelf items without pointer paging controls even when they overflow", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Android TV");
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(300);
    vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockReturnValue(900);
    const { container } = render(<BrowseShelf title="TV titles"><button>First title</button></BrowseShelf>);
    expect(screen.getByRole("button", { name: "First title" })).toBeInTheDocument();
    expect(container.querySelector(".shelf-arrow")).toBeNull();
  });
});

describe("TV default playback", () => {
  it("finds the first available regular episode when the title has no playback pointer", async () => {
    const loadPlayerTitle = vi.fn().mockResolvedValue({ playerTitle: { kind: "SERIES", seasons: [
      { seasonNumber: 0, seasonSlug: "specials", episodeCount: 1 },
      { seasonNumber: 2, seasonSlug: "second", episodeCount: 1 },
      { seasonNumber: 1, seasonSlug: "first", episodeCount: 1 },
    ] } });
    const loadPlayerSeason = vi.fn()
      .mockResolvedValueOnce({ playerSeason: { episodes: [] } })
      .mockResolvedValueOnce({ playerSeason: { episodes: [{ playableRef: "episode:second-season" }] } });
    const runtime = { loadPlayerTitle, loadPlayerSeason } as unknown as VoltRuntimeLike;
    await expect(resolveTitlePlayback(runtime, "shows", "example")).resolves.toEqual({ ref: "episode:second-season", resume: false });
    expect(loadPlayerSeason.mock.calls).toEqual([["shows", "example", "first"], ["shows", "example", "second"]]);
  });

  it("uses the server's next episode when the focused episode has been completed", async () => {
    const loadPlayableForWatch = vi.fn().mockResolvedValue({ playableForWatch: { nextUpEntry: { playableRef: "episode:next-season" } } });
    const runtime = { loadPlayableForWatch } as unknown as VoltRuntimeLike;
    const episode = { playableRef: "episode:completed", userData: { played: true } } as PlayerSeasonDetail["episodes"][number];
    await expect(episodePlayback(runtime, episode)).resolves.toEqual({ ref: "episode:next-season", resume: false });
    expect(loadPlayableForWatch).toHaveBeenCalledWith("episode:completed");
  });
});
