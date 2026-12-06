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
