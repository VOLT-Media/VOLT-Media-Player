import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import type { AuthSnapshot } from "@volt/web-foundation";

const mocks = vi.hoisted(() => ({ data: {} as Record<string, any>, run: vi.fn(), addLibrary: vi.fn() }));
vi.mock("urql", async importOriginal => ({
  ...await importOriginal<typeof import("urql")>(),
  useQuery: ({ query, pause }: { query: string; pause?: boolean }) => {
    const key = Object.keys(mocks.data).find(name => query.includes(`query ${name}`));
    return [{ data: pause || !key ? undefined : mocks.data[key], fetching: false }, vi.fn()];
  },
}));
vi.mock("../session", () => ({ useHandleGraphqlError: () => {}, useSessionClient: () => ({}) }));
vi.mock("../invalidation", () => ({ useReexecuteOnInvalidation: () => {}, useInvalidation: () => ({ invalidate: () => {} }) }));
vi.mock("../admin-mutation", () => ({ useAdminMutation: () => ({ run: mocks.run, busy: false, error: null, setError: () => {} }) }));
vi.mock("./library-management", () => ({ createManagedLibrary: mocks.addLibrary }));

import { SetupPage } from "./setup-page";

const auth = { access_token: "token", viewer: { profile: { id: "1", role: "admin" } }, access: { global: [] } } as unknown as AuthSnapshot;
const overview = {
  serverIdentity: { name: "VOLT" }, viewer: { isOwner: true },
  users: [{ id: "1", displayName: "Alex", username: "alex", role: "ADMIN" }],
  accountLinks: [], clients: [], libraryRootPipelineSummaries: [],
};

function start(guide: object = {}, data: object = {}, entry = "/admin/setup") {
  let saved = { started: true, finished: false, visited: [] as string[], homeNetworkHost: "192.168.1.20", ...guide };
  mocks.data = {
    SetupGuide: { setupGuide: saved }, SetupOverview: { ...overview, ...data },
    MetadataSources: { metadataSources: { smgConfigured: false, smgReady: false, smgMessage: "", tmdbReady: false, tmdbKeySource: null } },
    RemoteAccessOwner: { viewer: { isOwner: true } },
    "RemoteAccess {": { remoteAccess: { state: "off", mode: "off", url: null, checks: [], localPort: 7443, publicPort: 443, openRouterPort: true } },
  };
  mocks.run.mockImplementation(async (query: string, change: { visited?: string; finished?: boolean }) => {
    if (!query.includes("updateSetupGuide")) return {};
    saved = { ...saved, started: true, finished: change.finished ?? saved.finished, visited: change.visited ? [...saved.visited, change.visited] : saved.visited };
    return { updateSetupGuide: saved };
  });
  const Where = () => { const { pathname, search } = useLocation(); return <output>{pathname + search}</output>; };
  render(<MemoryRouter initialEntries={[entry]}><Where /><Routes>
    <Route path="/admin/setup" element={<SetupPage auth={auth} />} /><Route path="*" element={<p>Elsewhere</p>} /></Routes></MemoryRouter>);
}

const title = () => screen.getByRole("heading", { level: 1 }).textContent;

beforeAll(() => { HTMLDialogElement.prototype.showModal ??= function showModal(this: HTMLDialogElement) { this.open = true; }; });
beforeEach(() => { mocks.run.mockReset(); mocks.addLibrary.mockReset().mockResolvedValue({}); window.scrollTo = vi.fn() as never; localStorage.clear(); });
afterEach(() => { cleanup(); vi.useRealTimers(); });

it("goes from the server's name to a finished server, skipping what isn't wanted", async () => {
  const user = userEvent.setup();
  start({ started: false });
  await waitFor(() => expect(mocks.run).toHaveBeenCalledWith(expect.stringContaining("updateSetupGuide"), {}, []));
  await user.clear(screen.getByLabelText("Name"));
  await user.type(screen.getByLabelText("Name"), "Living room");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(mocks.run).toHaveBeenCalledWith(expect.stringContaining("setServerName"), { name: "Living room" }, expect.anything());
  const next = async (heading: string, button: string) => {
    const title = await screen.findByRole("heading", { level: 1, name: heading });
    await waitFor(() => expect(title).toHaveFocus());
    await user.click(screen.getByRole("button", { name: button }));
  };
  await next("Add your films, shows and music", "Skip for now");
  await next("Get posters and descriptions", "Skip for now");
  await next("Watch away from home", "Keep it at home only");
  await next("Share it with your household", "Skip for now");
  await next("Connect a TV or phone", "Skip and finish");
  await screen.findByRole("heading", { level: 1, name: "Your server is ready" });
  expect(mocks.run).toHaveBeenLastCalledWith(expect.stringContaining("updateSetupGuide"), { visited: "DEVICES", finished: true }, []);
  const steps = screen.getByRole("list", { name: "Setup steps" });
  expect(within(steps).getByText("Only at home")).toBeVisible();
  expect(within(steps).getByRole("link", { name: "Do this now: Libraries" })).toHaveAttribute("href", "/admin/setup?step=libraries");
  expect(screen.getByRole("link", { name: "Start watching" })).toHaveAttribute("href", "/player/");
});

it("carries on at the first step nobody has been through, and can be left", async () => {
  start({ visited: ["NAME", "LIBRARIES"] });
  expect(title()).toBe("Get posters and descriptions");
  expect(screen.getByRole("link", { name: /Libraries/ })).toHaveTextContent("Skipped");
  await userEvent.click(screen.getByRole("button", { name: "Finish later" }));
  expect(screen.getByText("/admin/operations")).toBeInTheDocument();
});

it("stays on a step whose progress couldn't be saved", async () => {
  start({}, {}, "/admin/setup?step=people");
  mocks.run.mockResolvedValue(null);
  await userEvent.click(screen.getByRole("button", { name: "Skip for now" }));
  expect(title()).toBe("Share it with your household");
});

it("adds a library without leaving the guide", async () => {
  start({}, {}, "/admin/setup?step=libraries");
  await userEvent.click(screen.getByRole("button", { name: "Add a library" }));
  fireEvent.change(screen.getByLabelText("Folder on the server"), { target: { value: "/media/films" } });
  await userEvent.click(screen.getByRole("button", { name: "Add library" }));
  expect(mocks.addLibrary).toHaveBeenCalledWith("token", { name: "Movies", collectionType: "movies", paths: ["/media/films"] });
  cleanup();
  start({}, { libraryRootPipelineSummaries: [{ root: { id: "l", name: "Films", path: "/media/films", collectionType: "movies" }, ingestCounts: { total: 1 } }] }, "/admin/setup?step=libraries");
  expect(screen.getByText("1 file found")).toBeVisible();
  expect(screen.getByRole("button", { name: "Continue" })).toBeVisible();
});

it("gives other devices an address that works for them, and approves one", async () => {
  start({}, { clients: [{ id: "tv", clientDeviceId: "tv-1", name: "Living room TV", platform: "tizen", state: "PENDING", pairingCode: "ABC-123" }] }, "/admin/setup?step=devices");
  expect(screen.getByLabelText(/server’s address at home/)).toHaveValue("http://192.168.1.20:3000");
  expect(screen.getByRole("img", { name: /QR code/ })).toBeVisible();
  expect(screen.getByText(/Code ABC-123/)).toBeVisible();
  await userEvent.click(screen.getByRole("button", { name: "Approve Living room TV" }));
  expect(mocks.run).toHaveBeenLastCalledWith(expect.stringContaining("approveClient"), { id: "tv" }, expect.anything());
});

it("asks for the address when the server can't tell, and says so before showing a code", async () => {
  start({ homeNetworkHost: null }, {}, "/admin/setup?step=devices");
  expect(screen.queryByRole("img", { name: /QR code/ })).not.toBeInTheDocument();
  await userEvent.type(screen.getByLabelText(/server’s address at home/), "10.0.0.5:7070");
  expect(screen.getByText("http://10.0.0.5:7070/player/")).toBeVisible();
  await act(async () => {});
});

it("opens on the summary once setup is finished, and comes back to it after a change", async () => {
  start({ finished: true, visited: ["LIBRARIES"] });
  expect(title()).toBe("Your server is ready");
  await userEvent.click(screen.getByRole("link", { name: "Do this now: People" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Share it with your household" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Finish later" })).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Done" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Your server is ready" })).toBeVisible();
});
