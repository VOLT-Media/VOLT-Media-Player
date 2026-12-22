import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const useQueryMock = vi.fn();
const mutationMock = vi.fn();
vi.mock("urql", async (importOriginal) => ({ ...(await importOriginal<typeof import("urql")>()), useQuery: useQueryMock }));
vi.mock("../session", () => ({
  useSessionClient: () => ({ mutation: (query: string, variables: unknown) => ({ toPromise: () => mutationMock(query, variables) }) }),
  useHandleGraphqlError: () => {},
}));
vi.mock("../invalidation", () => ({ useInvalidation: () => ({ invalidate: vi.fn() }) }));

const { RequestsPage } = await import("./requests-page");
type TitleRequest = import("./requests-page").TitleRequest;
type RequestDesk = import("./requests-page").RequestDesk;
type LinkedService = import("./requests-page").LinkedService;

const robin = { userId: "u1", name: "Robin", askedAtMs: 1, arrived: false, cannotSeeIt: false };
const request = (more: Partial<TitleRequest>): TitleRequest => ({
  id: "r1", kind: "movie", title: "Dune", year: 2021, overview: null, posterUrl: null, state: "waiting", reason: null,
  sendState: null, sendNote: null, nextSendAtMs: null, createdAtMs: 1, updatedAtMs: 1, people: [robin], ...more,
});
const radarr: LinkedService = {
  kind: "movie", url: "http://192.168.1.5:7878", allowHomeNetwork: true, qualityProfileId: 6, rootFolder: "/films", monitor: "released", searchNow: false,
};
const offered = { version: "5.1", qualityProfiles: [{ id: 4, name: "HD" }, { id: 6, name: "Any" }], rootFolders: [{ path: "/films", freeBytes: 2 * 1024 ** 3 }] };

function show(desk: Partial<RequestDesk>, isOwner = true) {
  const titleRequestDesk: RequestDesk = { accepting: true, canSearch: true, requests: [], services: [], ...desk };
  useQueryMock.mockImplementation(({ query }: { query: string }) => [
    { fetching: false, error: undefined, data: query.includes("isOwner") ? { viewer: { isOwner } } : { titleRequestDesk } }, vi.fn(),
  ]);
  render(<MemoryRouter><RequestsPage /></MemoryRouter>);
}
const sent = () => mutationMock.mock.calls.at(-1) as [string, Record<string, unknown>];
const item = (name: string) => within(screen.getByRole("listitem", { name }));

beforeAll(() => {
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) { this.open = true; };
});
beforeEach(() => mutationMock.mockReset().mockResolvedValue({ data: { done: true } }));
afterEach(cleanup);

describe("RequestsPage", () => {
  it("is for the owner alone", () => {
    show({ requests: [request({})] }, false);
    expect(screen.getByText("Only the server owner can change this")).toBeVisible();
    expect(screen.queryByText(/Dune/)).toBeNull();
  });

  it("approves with and without Radarr", async () => {
    show({ requests: [request({ people: [robin, { ...robin, userId: "u2", name: "Sam" }] })], services: [radarr] });
    expect(item("Dune").getByText(/Asked for by Robin and Sam/)).toBeVisible();
    await userEvent.click(item("Dune").getByRole("button", { name: "Approve and send to Radarr" }));
    expect(sent()[1]).toEqual({ id: "r1", send: true });
    await userEvent.click(item("Dune").getByRole("button", { name: "Approve only" }));
    expect(sent()[1]).toEqual({ id: "r1", send: false });
  });

  it("declines with a reason", async () => {
    show({ requests: [request({})] });
    expect(item("Dune").getByRole("button", { name: "Approve" })).toBeVisible();
    await userEvent.click(item("Dune").getByRole("button", { name: "Decline…" }));
    const dialog = within(screen.getByRole("dialog"));
    await userEvent.type(dialog.getByRole("textbox"), " Too long ");
    await userEvent.click(dialog.getByRole("button", { name: "Decline" }));
    expect(sent()[1]).toEqual({ id: "r1", reason: "Too long" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("explains a request that is stuck", async () => {
    show({ services: [radarr], requests: [
      request({ state: "approved", sendState: "failed", sendNote: "Radarr said: Root folder is missing." }),
      request({ id: "r2", title: "Heat", state: "arrived", people: [robin, { ...robin, name: "Sam", cannotSeeIt: true }] }),
      request({ id: "r3", kind: "series", title: "Dark", state: "approved" }),
    ] });
    expect(item("Dune").getByText("Not sent to Radarr")).toBeVisible();
    expect(item("Dune").getByText("Radarr said: Root folder is missing.")).toBeVisible();
    await userEvent.click(item("Dune").getByRole("button", { name: "Try again now" }));
    expect(sent()[0]).toContain("sendTitleRequest");
    expect(item("Heat").getByText(/can’t see that library: Sam/)).toBeVisible();
    // Sonarr isn't linked, so the owner adds it.
    expect(item("Dark").getByText("Add it to a library")).toBeVisible();
    expect(item("Dark").queryByRole("button", { name: /Send/ })).toBeNull();
  });

  it("links Radarr once it has answered", async () => {
    show({});
    mutationMock.mockResolvedValueOnce({ data: { checkRequestService: offered } });
    await userEvent.click(screen.getByRole("button", { name: "Link Radarr" }));
    const dialog = within(screen.getByRole("dialog"));
    expect(dialog.queryByRole("button", { name: "Save" })).toBeNull();
    await userEvent.type(dialog.getByLabelText("Address"), "http://192.168.1.5:7878");
    await userEvent.type(dialog.getByLabelText("API key"), "abc");
    await userEvent.click(dialog.getByRole("button", { name: "Connect" }));
    expect(sent()[1]).toEqual({ input: { kind: "MOVIE", url: "http://192.168.1.5:7878", apiKey: "abc", allowHomeNetwork: true } });
    expect(await dialog.findByText("Connected to Radarr 5.1.")).toBeVisible();
    expect(dialog.getByRole("option", { name: "/films, 2 GB free" })).toBeInTheDocument();
    await userEvent.selectOptions(dialog.getByLabelText("Quality"), "Any");
    await userEvent.click(dialog.getByRole("button", { name: "Save" }));
    expect(sent()[1]).toEqual({ input: {
      kind: "MOVIE", url: "http://192.168.1.5:7878", apiKey: "abc", allowHomeNetwork: true, qualityProfileId: 6, rootFolder: "/films", monitor: "released", searchNow: true,
    } });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("keeps the saved key only for the saved address", async () => {
    show({ services: [radarr] });
    mutationMock.mockResolvedValueOnce({ data: { checkRequestService: offered } });
    await userEvent.click(screen.getByRole("button", { name: "Change Radarr" }));
    const dialog = within(screen.getByRole("dialog"));
    await waitFor(() => expect(dialog.getByLabelText("Quality")).toHaveValue("6"));
    expect(sent()[1]).toMatchObject({ input: { apiKey: null } });
    expect(dialog.getByLabelText("API key")).not.toBeRequired();
    await userEvent.type(dialog.getByLabelText("Address"), "0");
    expect(dialog.getByLabelText("API key")).toBeRequired();
    expect(dialog.queryByLabelText("Quality")).toBeNull();
  });
});
