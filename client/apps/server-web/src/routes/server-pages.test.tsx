import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import type { AuthSnapshot } from "@volt/web-foundation";

const mocks = vi.hoisted(() => ({ data: {} as Record<string, unknown>, run: vi.fn(), refresh: vi.fn() }));
vi.mock("urql", async importOriginal => ({
  ...await importOriginal<typeof import("urql")>(),
  useQuery: ({ query, pause }: { query: string; pause?: boolean }) => {
    const key = Object.keys(mocks.data).find(name => query.includes(name));
    return [{ data: pause || !key ? undefined : mocks.data[key], fetching: false }, mocks.refresh];
  },
}));
vi.mock("../session", () => ({ useHandleGraphqlError: () => {} }));
vi.mock("../invalidation", () => ({ useReexecuteOnInvalidation: () => {}, useJobEvents: () => {} }));
vi.mock("../admin-mutation", () => ({ useAdminMutation: () => ({ run: mocks.run, busy: false, error: null, setError: () => {} }) }));

import { problemAttention, useServerProblems } from "../server-problems";
import { DashboardSummary } from "./dashboard-summary";
import { SettingsPage } from "./settings-page";
import { StatisticsPage, axisMaximum, groupDays, watchTimeLabel } from "./statistics-page";
import { StopStreamDialog } from "./stop-stream-dialog";
import { TasksPage, taskWording } from "./tasks-page";

const admin = { viewer: { profile: { role: "admin" } }, access: { global: [] } } as unknown as AuthSnapshot;
const reader = { viewer: { profile: { role: "user" } }, access: { global: ["operations_read"] } } as unknown as AuthSnapshot;

beforeAll(() => { HTMLDialogElement.prototype.showModal ??= function showModal(this: HTMLDialogElement) { this.open = true; }; });
beforeEach(() => { mocks.data = {}; mocks.run.mockReset(); mocks.run.mockResolvedValue({}); });
afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

describe("statistics", () => {
  const day = (index: number, plays: number) => ({ startMs: index * 86_400_000, plays, watchedMs: plays * 3_600_000 });
  const entry = (label: string, plays: number, hours: number) => ({ key: label, label, plays, watchedMs: hours * 3_600_000, viewers: 1 });

  it("rounds axes up and groups long ranges into weeks ending today", () => {
    expect([0, 4, 7, 23, 41, 100].map(value => axisMaximum(value))).toEqual([4, 4, 10, 40, 50, 100]);
    const year = groupDays(Array.from({ length: 365 }, (_, index) => day(index, 1)));
    expect(year).toHaveLength(53);
    expect(year.at(-1)).toMatchObject({ plays: 7 });
    expect(year.reduce((sum, week) => sum + week.plays, 0)).toBe(365);
    expect([0, 59, 60, 95].map(minutes => watchTimeLabel(minutes * 60_000))).toEqual(["0 min", "59 min", "1 h", "1 h 35 min"]);
  });

  it("ranks by plays or time watched and gives the chart a table", async () => {
    const user = userEvent.setup();
    mocks.data = { playStatistics: { playStatistics: {
      totalPlays: 5, totalWatchedMs: 4 * 3_600_000, days: [day(1, 2), day(2, 3)],
      titles: [entry("Short", 4, 1), entry("Long", 1, 3)], users: [entry("Sam", 5, 4)], platforms: [entry("android_tv", 5, 4)], methods: [entry("direct_file", 5, 4)],
    } } };
    render(<StatisticsPage />);
    const titles = () => within(screen.getByRole("heading", { name: "Most watched" }).closest("article")!).getAllByRole("listitem").map(item => item.querySelector("strong")!.textContent);
    expect(titles()).toEqual(["Short", "Long"]);
    await user.click(screen.getByRole("button", { name: "Time watched" }));
    expect(titles()).toEqual(["Long", "Short"]);
    expect(screen.getByText("Android TV")).toBeInTheDocument();
    expect(within(screen.getByRole("table", { hidden: true })).getAllByRole("row", { hidden: true })).toHaveLength(3);
  });

  it("says so when nothing was played", () => {
    mocks.data = { playStatistics: { playStatistics: { totalPlays: 0, totalWatchedMs: 0, days: [day(1, 0)], titles: [], users: [], platforms: [], methods: [] } } };
    render(<StatisticsPage />);
    expect(screen.getByText("Nothing played in this time")).toBeVisible();
  });
});

describe("tasks", () => {
  const task = (id: string, extra = {}) => ({ id, displayName: id, description: "From the server", enabled: true, nextRunAtMs: null, lastRunState: null,
    lastRunStartedAtMs: null, lastRunFinishedAtMs: null, lastRunErrorCode: null, supportsCancellation: true, ...extra });
  const tasks = { jobs: { nodes: [task("library.scan_root.1", { displayName: "Scan Library Root: Films" }), task("search.rebuild_global"), task("new.job", { enabled: false })] },
    queued: { nodes: [] }, running: { nodes: [{ id: "run-1", jobId: "library.scan_root.1", state: "RUNNING", progressPercent: 40, progressMessage: null, supportsCancellation: true }] }, cancelling: { nodes: [] } };

  it("uses plain names, but keeps the server's text for jobs it doesn't know", () => {
    expect(taskWording(task("library.scan_root.1", { displayName: "Scan Library Root: Films" })).name).toBe("Scan Films");
    expect(taskWording(task("new.job"))).toEqual({ name: "new.job", help: "From the server" });
  });

  it("starts, stops and turns tasks on and off", async () => {
    const user = userEvent.setup();
    mocks.data = { ServerTasks: tasks };
    render(<TasksPage auth={admin} />);
    expect(within(screen.getByRole("region", { name: "Happening now" })).getByRole("progressbar")).toHaveAttribute("value", "40");
    await user.click(screen.getByRole("button", { name: "Stop Scan Films" }));
    expect(mocks.run).toHaveBeenLastCalledWith(expect.stringContaining("cancelJobRun"), { id: "run-1" }, expect.anything());
    await user.click(screen.getByRole("button", { name: "Run Rebuild search now" }));
    expect(mocks.run).toHaveBeenLastCalledWith(expect.stringContaining("runJobNow"), { id: "search.rebuild_global" }, expect.anything());
    await user.click(screen.getByRole("button", { name: "Turn on new.job" }));
    expect(mocks.run).toHaveBeenLastCalledWith(expect.stringContaining("enableJob"), { id: "new.job" }, expect.anything());
  });

  it("is read-only without permission to manage the server", () => {
    mocks.data = { ServerTasks: tasks };
    render(<TasksPage auth={reader} />);
    expect(screen.getByText("Rebuild search")).toBeVisible();
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });
});

it("stops a stream with the chosen message", async () => {
  const user = userEvent.setup();
  const onStopped = vi.fn();
  const onClose = vi.fn();
  render(<StopStreamDialog session={{ id: "play-1", userName: "Sam", title: "Harbour Lights", deviceName: "TV" }} onStopped={onStopped} onClose={onClose} />);
  await user.click(screen.getByRole("button", { name: "The server is about to restart." }));
  await user.click(screen.getByRole("button", { name: "Stop stream" }));
  expect(mocks.run).toHaveBeenCalledWith(expect.stringContaining("stopStream"), { id: "play-1", message: "The server is about to restart." }, expect.anything());
  await waitFor(() => expect(onClose).toHaveBeenCalled());
  expect(onStopped).toHaveBeenCalled();
});

describe("dashboard summary", () => {
  const show = (libraries: unknown[], users: unknown[], clients: unknown[] = []) => {
    mocks.data = { DashboardPeople: { users, clients }, DashboardLibraries: { libraryRootPipelineSummaries: libraries } };
    render(<MemoryRouter><DashboardSummary auth={admin} /></MemoryRouter>);
  };
  const owner = { id: "1", displayName: "Alex", role: "ADMIN", disabled: false, libraryAccess: { allLibraries: true, libraryIds: [] } };

  const guide = (state: object) => { mocks.data.SetupGuide = { setupGuide: { started: true, finished: false, visited: [], homeNetworkHost: null, ...state } }; };
  const summary = (state?: object) => {
    mocks.data = { DashboardPeople: { users: [owner], clients: [] }, DashboardLibraries: { libraryRootPipelineSummaries: [] } };
    guide(state ?? {});
  };
  const pages = (entry: string | { pathname: string; state: unknown } = "/admin/operations") => render(<MemoryRouter initialEntries={[entry]}><Routes>
    <Route path="/admin/operations" element={<DashboardSummary auth={admin} />} /><Route path="/admin/setup" element={<p>Setup is open</p>} /></Routes></MemoryRouter>);

  it("opens the guided setup once on a new server", () => {
    summary({ started: false });
    pages();
    expect(screen.getByText("Setup is open")).toBeVisible();
    cleanup();
    // Leaving it must work even if the server couldn't save that it was opened.
    pages({ pathname: "/admin/operations", state: { fromSetup: true } });
    expect(screen.getByRole("link", { name: "Continue setup" })).toHaveAttribute("href", "/admin/setup");
  });

  it("offers an unfinished setup until it is dismissed", async () => {
    summary({ visited: ["NAME", "LIBRARIES"] });
    pages();
    expect(screen.getByText("You’ve been through 2 of 6 steps.")).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Don’t show this again" }));
    expect(mocks.run).toHaveBeenCalledWith(expect.stringContaining("updateSetupGuide"), { finished: true }, []);
  });

  it("leaves servers that already have libraries alone", () => {
    summary({ started: false });
    mocks.data.DashboardLibraries = { libraryRootPipelineSummaries: [{ root: { id: "l" }, ingestCounts: { total: 9, unavailable: 0 }, metadataCounts: { failed: 0 }, probeCounts: { failed: 0 } }] };
    pages();
    expect(screen.queryByRole("link", { name: "Continue setup" })).not.toBeInTheDocument();
    expect(screen.getByRole("navigation", { name: "Shortcuts" })).toBeVisible();
  });

  it("still points a finished setup without libraries to the first one", () => {
    show([], [owner]);
    expect(screen.getByRole("link", { name: "Add a library" })).toHaveAttribute("href", "/admin/library?add=1");
    expect(screen.queryByRole("navigation", { name: "Shortcuts" })).not.toBeInTheDocument();
  });

  it("lists only what needs a look", () => {
    show([{ root: { id: "l" }, ingestCounts: { total: 9, unavailable: 0 }, metadataCounts: { failed: 2 }, probeCounts: { failed: 0 } }],
      [owner, { ...owner, id: "2", displayName: "Jo", role: "USER", libraryAccess: { allLibraries: false, libraryIds: [] } }], [{ id: "c", state: "PENDING" }]);
    const items = within(screen.getByRole("region", { name: "Needs a look" })).getAllByRole("listitem").map(item => item.firstChild!.textContent);
    expect(items).toEqual(["1 device is waiting to be let in.", "Jo can’t see any libraries.", "2 titles couldn’t be matched."]);
  });

  it("shows open server problems with the page that fixes them", async () => {
    const problems = [{ code: "job_failed", key: "job:scan", title: "Scan failed", message: "The disk is gone." },
      { code: "library_unavailable", key: "library:1", title: "Films can't be reached", message: "Check the drive." }];
    const fetching = vi.fn().mockResolvedValue({ ok: true, json: async () => ({ problems }) });
    vi.stubGlobal("fetch", fetching);
    const Dashboard = ({ auth }: { auth: AuthSnapshot }) =>
      <DashboardSummary auth={auth} problems={useServerProblems(auth).map(problem => problemAttention(problem, auth))} />;
    render(<MemoryRouter><Dashboard auth={{ ...reader, access_token: "token" }} /></MemoryRouter>);
    expect(await screen.findByText("Scan failed. The disk is gone.")).toBeInTheDocument();
    expect(fetching).toHaveBeenCalledWith("/api/volt/server-problems", expect.objectContaining({ headers: { Authorization: "Bearer token" } }));
    expect(screen.getByRole("link", { name: "Open tasks" })).toHaveAttribute("href", "/admin/tasks");
    // Someone who may only look gets no link to a page they can't open.
    expect(screen.queryByRole("link", { name: "Open library" })).not.toBeInTheDocument();
  });
});

describe("general settings", () => {
  beforeEach(() => { vi.stubGlobal("fetch", vi.fn().mockResolvedValue({})); });
  const settings = (isOwner: boolean) => ({ ServerSettings: { serverIdentity: { name: "Living room", version: "1.0.0" }, viewer: { isOwner } },
    SavedServers: { serverLinks: [{ name: "NAS", url: "http://nas.local:7071" }] }, ApiKeys: { apiKeys: [] } });

  it("renames the server, removes a saved server and shows a new key once", async () => {
    const user = userEvent.setup();
    mocks.data = settings(true);
    mocks.run.mockResolvedValue({ createApiKey: { accessToken: "secret-key" } });
    render(<MemoryRouter><SettingsPage /></MemoryRouter>);
    await user.clear(screen.getByLabelText("Name"));
    await user.type(screen.getByLabelText("Name"), "Upstairs");
    await user.click(screen.getByRole("button", { name: "Save name" }));
    expect(mocks.run).toHaveBeenLastCalledWith(expect.stringContaining("setServerName"), { name: "Upstairs" }, expect.anything());
    await user.type(screen.getByLabelText("App name"), "Home Assistant");
    await user.click(screen.getByRole("button", { name: "Create key" }));
    expect(await screen.findByLabelText("New key", { selector: "input" })).toHaveValue("secret-key");
    await user.click(screen.getByRole("button", { name: "Done" }));
    expect(screen.queryByDisplayValue("secret-key")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Remove NAS" }));
    await user.click(screen.getByRole("button", { name: "Remove" }));
    expect(mocks.run).toHaveBeenLastCalledWith(expect.stringContaining("saveServerLinks"), { links: [] }, expect.anything());
  });

  it("keeps API keys to the owner", () => {
    mocks.data = settings(false);
    render(<MemoryRouter><SettingsPage /></MemoryRouter>);
    expect(screen.getByText("Only the server owner can manage keys.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Create key" })).not.toBeInTheDocument();
  });
});
