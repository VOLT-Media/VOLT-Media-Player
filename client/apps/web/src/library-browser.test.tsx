import {cleanup, fireEvent, render, screen} from "@testing-library/react";
import {MemoryRouter} from "react-router-dom";
import {afterEach, expect, it, vi} from "vitest";
import type {PlayerLibraryPage} from "@volt/web-foundation";
import {LibraryBrowser} from "./library-browser";
import type {VoltRuntimeLike} from "./runtime/module";

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

it("filters across pages and requests format metadata only when a format filter needs it", async () => {
  const library = {id:"1",slug:"films",name:"Films",kind:"MOVIES"};
  const items = ["Arrival","Moon"].map((title,i)=>({title,titleSlug:title.toLowerCase(),titleRef:"movie:"+i,userData:{played:i===0}}));
  const page = {library,items:items.slice(0,1),totalCount:2} as PlayerLibraryPage;
  const fetch = vi.fn().mockImplementation(() => Promise.resolve(new Response(JSON.stringify({data:{t0:{mediaFeatures:["4K"],metadata:{genres:["Drama"]}}}}))));
  vi.stubGlobal("fetch",fetch);
  const loadPlayerLibrary = vi.fn(async (_slug,{offset}) => ({playerLibrary:{library,items:[items[offset]],totalCount:2}}));
  const runtime = {loadPlayerLibrary,authSnapshot:()=>({access_token:null})} as unknown as VoltRuntimeLike;
  render(<MemoryRouter><LibraryBrowser page={page} runtime={runtime} onPlay={vi.fn()} onFiltering={vi.fn()}/></MemoryRouter>);
  fireEvent.click(screen.getByRole("button",{name:"Unwatched"}));
  await screen.findByText("1 matching title");
  expect(screen.getByText("Moon")).toBeVisible();
  expect(fetch).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button",{name:"4K"}));
  await screen.findByText("1 matching title");
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(JSON.parse(fetch.mock.calls[0][1].body).query).toContain("mediaFeatures metadata}");
});

it("filters by author when the cards name a channel", async () => {
  const library = {id:"2",slug:"youtube",name:"YouTube",kind:"MOVIES"};
  const items = [["Train Across America","Simon Wilson"],["World Cup Challenge","Sidemen"],["Capsule Hotels","Simon Wilson"]]
    .map(([title,subtitle],i)=>({title,subtitle,titleSlug:"v"+i,titleRef:"movie:v"+i,userData:{played:false}}));
  const page = {library,items:items.slice(0,2),totalCount:3} as PlayerLibraryPage;
  const loadPlayerLibrary = vi.fn(async (_slug,{offset}) => ({playerLibrary:{library,items:items.slice(offset,offset+2),totalCount:3}}));
  const runtime = {loadPlayerLibrary,authSnapshot:()=>({access_token:null})} as unknown as VoltRuntimeLike;
  render(<MemoryRouter><LibraryBrowser page={page} runtime={runtime} onPlay={vi.fn()} onFiltering={vi.fn()}/></MemoryRouter>);
  const select = screen.getByRole("combobox",{name:"Author"});
  fireEvent.focus(select);
  fireEvent.change(select,{target:{value:"Simon Wilson"}});
  await screen.findByText("2 matching titles");
  expect(screen.queryByText("World Cup Challenge")).not.toBeInTheDocument();
});

it("does not offer an author filter for years or series", () => {
  const library = {id:"1",slug:"films",name:"Films",kind:"MOVIES"};
  const page = {library,items:[{title:"Moon",subtitle:"2009",titleSlug:"moon",titleRef:"movie:1"},{title:"Lost",subtitle:"Series",titleSlug:"lost",titleRef:"series:1"}],totalCount:2} as unknown as PlayerLibraryPage;
  const runtime = {loadPlayerLibrary:vi.fn(),authSnapshot:()=>({access_token:null})} as unknown as VoltRuntimeLike;
  render(<MemoryRouter><LibraryBrowser page={page} runtime={runtime} onPlay={vi.fn()} onFiltering={vi.fn()}/></MemoryRouter>);
  expect(screen.queryByRole("combobox",{name:"Author"})).not.toBeInTheDocument();
});

it("shows a Subscriptions row of channels that filters the library", async () => {
  const library = {id:"3",slug:"youtube",name:"YouTube",kind:"MOVIES"};
  const items = [["Train Across America","Simon Wilson"],["World Cup Challenge","Sidemen"],["Capsule Hotels","Simon Wilson"]]
    .map(([title,subtitle],i)=>({title,subtitle,titleSlug:"v"+i,titleRef:"movie:v"+i,posterUrl:null,userData:{played:false}}));
  const page = {library,items:items.slice(0,2),totalCount:3} as unknown as PlayerLibraryPage;
  const loadPlayerLibrary = vi.fn(async (_slug,{offset}) => ({playerLibrary:{library,items:items.slice(offset,offset+2),totalCount:3}}));
  const runtime = {loadPlayerLibrary,authSnapshot:()=>({access_token:null})} as unknown as VoltRuntimeLike;
  render(<MemoryRouter><LibraryBrowser page={page} runtime={runtime} onPlay={vi.fn()} onFiltering={vi.fn()}/></MemoryRouter>);
  const row = await screen.findByRole("group",{name:"Channels"});
  // Busiest channel first, after All.
  expect(Array.from(row.querySelectorAll(".subscription-name")).map(el=>el.textContent)).toEqual(["All channels","Simon Wilson","Sidemen"]);
  fireEvent.click(screen.getByRole("button",{name:/Simon Wilson/}));
  await screen.findByText("2 matching titles");
  expect(screen.getByRole("button",{name:/Simon Wilson/})).toHaveAttribute("aria-pressed","true");
  expect(screen.queryByText("World Cup Challenge")).not.toBeInTheDocument();
});
