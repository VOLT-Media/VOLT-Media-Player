import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { VoltRuntimeLike } from "../runtime/module";
import type { MyRequest, MyRequests, RequestableTitle } from "./api";
import { AskForTitle } from "./ask-for-title";
import { RequestsPage } from "./page";

const account = vi.hoisted(() => ({ request: vi.fn() }));
vi.mock("../auth/account-request", () => ({ accountRequest: account.request }));

const runtime = { authSnapshot: () => ({ access_token: "token" }) } as unknown as VoltRuntimeLike;
const request = (more: Partial<MyRequest>): MyRequest => ({
  id: "r1", kind: "movie", title: "Dune", year: 2021, posterUrl: null, state: "waiting", reason: null, askedAtMs: Date.now(), itemRef: null, ...more,
});
const title = (more: Partial<RequestableTitle>): RequestableTitle => ({
  kind: "movie", reference: "tmdb:1", title: "Dune", year: 2021, overview: "Sand.", posterUrl: null, itemRef: null, state: null, ...more,
});

let mine: MyRequests;
let found: RequestableTitle[] | Error;
let asked: Record<string, unknown>[];

beforeEach(() => {
  mine = { accepting: true, canSearch: true, requests: [] };
  found = [];
  asked = [];
  account.request.mockReset().mockImplementation(async (query: string, variables: Record<string, unknown>, token: string) => {
    expect(token).toBe("token");
    if (query.includes("myTitleRequests")) return { myTitleRequests: mine };
    if (query.includes("searchRequestableTitles")) { if (found instanceof Error) throw found; return { searchRequestableTitles: found }; }
    asked.push(variables);
    if (query.includes("withdrawTitleRequest")) { mine = { ...mine, requests: [] }; return { withdrawTitleRequest: true }; }
    mine = { ...mine, requests: [request({})] };
    return { requestTitle: "waiting" };
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

const show = (path = "/player/requests") => render(<MemoryRouter initialEntries={[path]}><RequestsPage runtime={runtime} /></MemoryRouter>);
const row = async (region: string | RegExp, name: string) => within(within(await screen.findByRole("region", { name: region })).getByRole("listitem", { name }));

describe("the requests page", () => {
  it("asks for a title that was searched for", async () => {
    found = [title({}), title({ reference: "tmdb:2", title: "Dune: Part Two", itemRef: "movie:9" }), title({ kind: "series", reference: "tmdb:1", title: "Dune: Prophecy", state: "declined" })];
    show();
    expect(await screen.findByText("You haven’t asked for anything yet.")).toBeVisible();
    await userEvent.type(screen.getByRole("searchbox"), "dune");
    const results = /Results for “dune”/;
    const dune = await row(results, "Dune");
    expect((await row(results, "Dune: Part Two")).getByRole("link", { name: "In your library" })).toHaveAttribute("href", "/player/open/movie:9");
    expect((await row(results, "Dune: Prophecy")).getByText("Declined")).toBeVisible();
    await userEvent.click(dune.getByRole("button", { name: "Ask for Dune" }));
    expect(await screen.findByRole("status")).toHaveTextContent("You asked for Dune.");
    expect(asked).toEqual([{ kind: "MOVIE", reference: "tmdb:1" }]);
    expect((await row("Your requests", "Dune")).getByText("Waiting for an answer")).toBeVisible();
    // Only that title changes, although a show has the same number.
    expect((await row(results, "Dune")).queryByRole("button")).toBeNull();
    expect((await row(results, "Dune: Prophecy")).getByText("Declined")).toBeVisible();
  });

  it("shows each answer and what to do next", async () => {
    mine.requests = [
      request({}), request({ id: "r2", title: "Heat", state: "declined", reason: "Too long." }),
      request({ id: "r3", title: "Alien", state: "arrived", itemRef: "movie:7" }), request({ id: "r4", title: "Up", state: "approved" }),
    ];
    show();
    expect((await row("Your requests", "Heat")).getByText("Too long.")).toBeVisible();
    expect((await row("Your requests", "Alien")).getByRole("link", { name: "Watch Alien" })).toHaveAttribute("href", "/player/open/movie:7");
    expect((await row("Your requests", "Up")).queryByRole("button")).toBeNull();
    await userEvent.click((await row("Your requests", "Dune")).getByRole("button", { name: "Withdraw the request for Dune" }));
    expect(asked).toEqual([{ id: "r1" }]);
    expect(await screen.findByText("You haven’t asked for anything yet.")).toBeVisible();
  });

  it("says why nothing can be asked for", async () => {
    mine.accepting = false;
    show("/player/requests?q=dune");
    expect(await screen.findByText("The server owner isn’t taking requests right now.")).toBeVisible();
    expect(screen.queryByRole("searchbox")).toBeNull();
    expect(account.request).toHaveBeenCalledTimes(1);
  });

  it("offers another try when a search fails", async () => {
    found = new Error("The search didn’t work. Try again in a moment.");
    show("/player/requests?q=dune");
    expect(await screen.findByText(/The search didn’t work/)).toBeVisible();
    found = [title({})];
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("button", { name: "Ask for Dune" })).toBeEnabled();
  });

  it("leaves typing to the Search page on a TV", async () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (SMART-TV; Tizen 7.0) TV");
    found = [title({})];
    show("/player/requests?q=dune");
    expect(await screen.findByRole("button", { name: "Ask for Dune" })).toHaveAttribute("data-browse-primary");
    expect(screen.queryByRole("searchbox")).toBeNull();
    expect(screen.getByRole("link", { name: "Search again" })).toHaveAttribute("href", "/player/discover");
    // The button goes once it is used, and the remote stays on that title.
    await userEvent.click(screen.getByRole("button", { name: "Ask for Dune" }));
    await waitFor(() => expect(within(document.activeElement as HTMLElement).getByText("Waiting for an answer")).toBeVisible());
  });
});

describe("the way there from a search", () => {
  const ask = (query: string) => render(<MemoryRouter><AskForTitle runtime={runtime} query={query} /></MemoryRouter>);

  it("carries the search over", async () => {
    ask("dune & co");
    expect(await screen.findByRole("link", { name: "Ask for something new" })).toHaveAttribute("href", "/player/requests?q=dune%20%26%20co");
  });

  it("stays away while the owner takes no requests", async () => {
    mine.accepting = false;
    ask("dune");
    await waitFor(() => expect(account.request).toHaveBeenCalled());
    expect(screen.queryByRole("link")).toBeNull();
  });
});
