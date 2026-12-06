import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CategoryDiscovery, DiscoveryShelves, type RecommendationPage } from "./recommendations";
import type { AuthSnapshot, RuntimeEvent, VoltRuntimeLike } from "./runtime/module";

const page: RecommendationPage = { requestId: "issued-category", modelVersion: "adaptive-v1", surface: "for_you", label: "Drama, picked for you", confidence: .7,
  items: [{ itemRef: "movie:z", title: "Server First", kind: "movie", reasons: [] }, { itemRef: "movie:a", title: "Alphabetical First", kind: "movie", reasons: [] }] };
function runtime() {
  return { loadDiscoveryCategories: vi.fn().mockResolvedValue({ discoveryCategories: [{ id: "drama", label: "Drama", backdropUrl: "/artwork/cache/drama/background.webp" }, { id: "comedy", label: "Comedy" }] }),
    loadDiscoveryCategory: vi.fn().mockResolvedValue({ discoveryCategory: page }), recordRecommendationInteractions: vi.fn().mockResolvedValue({}) } as unknown as VoltRuntimeLike;
}
afterEach(cleanup);
describe("metadata categories", () => {
  it("shows only server-eligible categories and fetches a scoped server-ranked list on selection", async () => {
    const api=runtime();render(<MemoryRouter><CategoryDiscovery runtime={api} kind="movies"/></MemoryRouter>);
    expect(api.loadDiscoveryCategories).toHaveBeenCalledWith("movies");
    fireEvent.click(await screen.findByRole("button",{name:"Drama"}));
    await screen.findByRole("button",{name:"Open Server First"});
    expect(api.loadDiscoveryCategory).toHaveBeenCalledWith("drama","movies");
    expect(screen.getByRole("button",{name:"Drama"})).toHaveAttribute("aria-pressed","true");
    expect(screen.queryByRole("button",{name:"Horror"})).toBeNull();
    expect(screen.getAllByRole("button",{name:/^Open /}).map(item=>item.getAttribute("aria-label"))).toEqual(["Open Server First","Open Alphabetical First"]);
    fireEvent.click(screen.getByRole("button",{name:"Clear category"}));
    expect(screen.queryByRole("button",{name:"Open Server First"})).toBeNull();
  });
  it("hides an empty category list and supports an older native binding", async () => {
    const api=runtime();vi.mocked(api.loadDiscoveryCategories!).mockResolvedValue({discoveryCategories:[]});
    const view=render(<MemoryRouter><CategoryDiscovery runtime={api}/></MemoryRouter>);
    await waitFor(()=>expect(screen.queryByRole("region",{name:"Browse by category"})).toBeNull());
    view.rerender(<MemoryRouter><CategoryDiscovery runtime={{} as VoltRuntimeLike}/></MemoryRouter>);
    expect(screen.queryByRole("region",{name:"Browse by category"})).toBeNull();
  });
  it("discards stale category results after switching selection", async () => {
    const api=runtime();let complete:(value:unknown)=>void=()=>{};
    vi.mocked(api.loadDiscoveryCategory!).mockImplementationOnce(()=>new Promise(resolve=>{complete=resolve;})).mockResolvedValue({discoveryCategory:{...page,label:"Comedy, picked for you",items:[]}});
    render(<MemoryRouter><CategoryDiscovery runtime={api}/></MemoryRouter>);
    fireEvent.click(await screen.findByRole("button",{name:"Drama"}));
    expect(screen.getByRole("status",{name:"Loading category recommendations"})).toBeTruthy();
    fireEvent.click(screen.getByRole("button",{name:"Comedy"}));
    await screen.findByText("Comedy, picked for you");
    await act(async()=>complete({discoveryCategory:page}));
    expect(screen.queryByRole("button",{name:"Open Server First"})).toBeNull();
    expect(screen.getByText("No playable titles in this category right now.")).toBeTruthy();
  });
  it("keeps the results shelf mounted with skeleton cards when switching to an uncached category", async () => {
    const api=runtime();let complete:(value:unknown)=>void=()=>{};
    vi.mocked(api.loadDiscoveryCategory!).mockResolvedValueOnce({discoveryCategory:page})
      .mockImplementationOnce(()=>new Promise(resolve=>{complete=resolve;}));
    render(<MemoryRouter><CategoryDiscovery runtime={api}/></MemoryRouter>);
    fireEvent.click(await screen.findByRole("button",{name:"Drama"}));
    await screen.findByRole("button",{name:"Open Server First"});
    const shelf=screen.getByRole("region",{name:"Drama, picked for you"});
    fireEvent.click(screen.getByRole("button",{name:"Comedy"}));
    expect(screen.getByRole("region",{name:"Comedy, picked for you"})).toBe(shelf);
    expect(screen.getByRole("status",{name:"Loading category recommendations"})).toBeTruthy();
    expect(screen.queryByRole("button",{name:"Open Server First"})).toBeNull();
    expect(shelf.querySelectorAll(".category-result-skeleton .browse-artwork")).toHaveLength(6);
    expect(shelf.querySelectorAll(".category-result-skeleton .browse-caption")).toHaveLength(6);
    await act(async()=>complete({discoveryCategory:{...page,label:"Comedy, picked for you"}}));
    expect(screen.getByRole("region",{name:"Comedy, picked for you"})).toBe(shelf);
    expect(screen.queryByRole("status",{name:"Loading category recommendations"})).toBeNull();
    expect(shelf.querySelectorAll(".category-result-skeleton")).toHaveLength(0);
    expect(screen.getByRole("button",{name:"Open Server First"})).toBeTruthy();
  });
  it("removes a category that is no longer eligible and retries a failed enumeration", async () => {
    const api=runtime();vi.mocked(api.loadDiscoveryCategories!).mockRejectedValueOnce(new Error("offline"));
    const view=render(<MemoryRouter><CategoryDiscovery runtime={api}/></MemoryRouter>);
    fireEvent.click(await screen.findByRole("button",{name:"Try again"}));
    fireEvent.click(await screen.findByRole("button",{name:"Drama"}));
    await screen.findByRole("button",{name:"Open Server First"});
    vi.mocked(api.loadDiscoveryCategories!).mockResolvedValue({discoveryCategories:[]});
    view.rerender(<MemoryRouter><CategoryDiscovery runtime={api} revision={1}/></MemoryRouter>);
    await waitFor(()=>expect(screen.queryByRole("region",{name:"Browse by category"})).toBeNull());
  });
  it("keeps the first clicked category and its loading shelf through a soft revision", async () => {
    const api=runtime();let complete:(value:unknown)=>void=()=>{};
    const pending=new Promise(resolve=>{complete=resolve;});
    vi.mocked(api.loadDiscoveryCategory!).mockImplementation(()=>pending);
    const view=render(<MemoryRouter><CategoryDiscovery runtime={api}/></MemoryRouter>);
    const button=await screen.findByRole("button",{name:"Drama"});
    fireEvent.click(button);
    const shelf=screen.getByRole("region",{name:"Drama, picked for you"});
    expect(shelf.querySelectorAll(".category-result-skeleton")).toHaveLength(6);
    view.rerender(<MemoryRouter><CategoryDiscovery runtime={api} revision={1}/></MemoryRouter>);
    expect(screen.getByRole("button",{name:"Drama"})).toBe(button);
    expect(button).toHaveAttribute("aria-pressed","true");
    expect(screen.getByRole("region",{name:"Drama, picked for you"})).toBe(shelf);
    await act(async()=>complete({discoveryCategory:page}));
    expect(screen.getByRole("region",{name:"Drama, picked for you"})).toBe(shelf);
    expect(button).toHaveAttribute("aria-pressed","true");
    expect(screen.getByRole("button",{name:"Open Server First"})).toBeTruthy();
  });
  it("retains populated results while a soft refresh is pending or fails", async () => {
    const api=runtime();let fail:(error:Error)=>void=()=>{};
    vi.mocked(api.loadDiscoveryCategory!).mockResolvedValueOnce({discoveryCategory:page})
      .mockImplementationOnce(()=>new Promise((_resolve,reject)=>{fail=reject;}));
    const view=render(<MemoryRouter><CategoryDiscovery runtime={api}/></MemoryRouter>);
    fireEvent.click(await screen.findByRole("button",{name:"Drama"}));
    const card=await screen.findByRole("button",{name:"Open Server First"});
    view.rerender(<MemoryRouter><CategoryDiscovery runtime={api} revision={1}/></MemoryRouter>);
    expect(screen.getByRole("button",{name:"Open Server First"})).toBe(card);
    expect(screen.queryByRole("status",{name:"Loading category recommendations"})).toBeNull();
    await act(async()=>fail(new Error("temporary outage")));
    expect(screen.getByRole("button",{name:"Open Server First"})).toBe(card);
    expect(screen.getByRole("button",{name:"Drama"})).toHaveAttribute("aria-pressed","true");
  });
  it("does not remount the category when home shelves refresh or rerank", async () => {
    const api=runtime();let complete:(value:unknown)=>void=()=>{};
    const shelves=(ids:string[])=>({discoveryHome:{shelves:ids.map(id=>({id,page:{...page,label:id,items:[]}}))}});
    api.loadDiscoveryHome=vi.fn().mockResolvedValueOnce(shelves(["recent","trending","drama"]))
      .mockImplementationOnce(()=>new Promise(resolve=>{complete=resolve;}));
    const view=render(<MemoryRouter><DiscoveryShelves runtime={api}/></MemoryRouter>);
    const button=await screen.findByRole("button",{name:"Drama"});fireEvent.click(button);
    await screen.findByRole("button",{name:"Open Server First"});
    const shelf=screen.getByRole("region",{name:"Drama, picked for you"});
    view.rerender(<MemoryRouter><DiscoveryShelves runtime={api} revision={1}/></MemoryRouter>);
    expect(screen.getByRole("button",{name:"Drama"})).toBe(button);
    expect(screen.getByRole("region",{name:"Drama, picked for you"})).toBe(shelf);
    await act(async()=>complete(shelves(["trending","recent","comedy"])));
    expect(screen.getByRole("button",{name:"Drama"})).toBe(button);
    expect(button).toHaveAttribute("aria-pressed","true");
    expect(screen.getByRole("region",{name:"Drama, picked for you"})).toBe(shelf);
  });
  it("clears on identity policy invalidation and rejects the prior account's late response", async () => {
    const api=runtime();let complete:(value:unknown)=>void=()=>{};
    const listeners=new Map<number,(event:RuntimeEvent)=>void>();let nextId=0;
    api.subscribe=listener=>{listeners.set(++nextId,listener);return nextId;};
    api.unsubscribe=id=>{listeners.delete(id);};
    let auth={is_authenticated:true,viewer:{profile:{id:"adult"}},access:{}} as AuthSnapshot;
    api.authSnapshot=()=>auth;
    vi.mocked(api.loadDiscoveryCategory!).mockImplementationOnce(()=>new Promise(resolve=>{complete=resolve;}));
    render(<MemoryRouter><CategoryDiscovery runtime={api}/></MemoryRouter>);
    fireEvent.click(await screen.findByRole("button",{name:"Drama"}));
    vi.mocked(api.loadDiscoveryCategories!).mockResolvedValue({discoveryCategories:[{id:"family",label:"Family"}]});
    act(()=>{
      auth={...auth,viewer:{profile:{id:"kid"}}} as AuthSnapshot;
      for(const listener of [...listeners.values()]) listener({kind:"auth_changed",authSnapshot:auth} as RuntimeEvent);
    });
    expect(screen.queryByRole("button",{name:"Drama"})).toBeNull();
    expect(screen.queryByRole("button",{name:"Clear category"})).toBeNull();
    await screen.findByRole("button",{name:"Family"});
    await act(async()=>complete({discoveryCategory:page}));
    expect(screen.queryByRole("button",{name:"Open Server First"})).toBeNull();
    vi.mocked(api.loadDiscoveryCategory!).mockResolvedValue({discoveryCategory:{...page,label:"Family, picked for you"}});
    fireEvent.click(screen.getByRole("button",{name:"Family"}));await screen.findByRole("button",{name:"Open Server First"});
    act(()=>{for(const listener of [...listeners.values()]) listener({kind:"data_invalidated",changedScopes:["identity","library"],authSnapshot:auth} as RuntimeEvent);});
    expect(screen.queryByRole("button",{name:"Clear category"})).toBeNull();
    expect(screen.queryByRole("button",{name:"Open Server First"})).toBeNull();
  });
});
