import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { UpdateStatus } from "./updates";

const graph = vi.hoisted(() => ({ status: undefined as unknown, mutation: vi.fn(), reexecute: vi.fn() }));

vi.mock("urql", async original => ({
  ...await original<typeof import("urql")>(),
  useQuery: () => [{ data: graph.status ? { serverUpdateStatus: graph.status } : undefined, fetching: false }, graph.reexecute],
}));
vi.mock("./session", () => ({ useSessionClient: () => ({ mutation: graph.mutation }) }));

import { AboutPage, UpdateNotice } from "./updates";

const current: UpdateStatus = {
  currentVersion: "0.1.0", available: null, checksEnabled: true, checksLockedOff: false,
  lastCheckedAtMs: null, lastError: null, packageKind: "windows",
};
const newer = { version: "0.2.0", url: "https://github.com/VOLT-Media/VOLT-Media-Player/releases/tag/v0.2.0", publishedAt: null };

beforeEach(() => {
  graph.status = current;
  graph.mutation.mockReset().mockReturnValue({ toPromise: async () => ({ data: { status: current } }) });
});
afterEach(cleanup);

it("stays quiet on the overview until an update exists", () => {
  const view = render(<MemoryRouter><UpdateNotice /></MemoryRouter>);
  expect(view.container).toBeEmptyDOMElement();
  graph.status = { ...current, available: newer };
  view.rerender(<MemoryRouter><UpdateNotice /></MemoryRouter>);
  expect(screen.getByRole("status")).toHaveTextContent("VOLT 0.2.0 is available. This server runs 0.1.0.");
});

it("gives update steps for the way the server was installed", () => {
  graph.status = { ...current, available: newer, packageKind: "docker" };
  render(<AboutPage canManage />);
  expect(screen.getByText(/Pull the new image/)).toBeInTheDocument();
  expect(screen.getByRole("link", { name: "Release notes and downloads" })).toHaveAttribute("href", newer.url);
});

it("checks on request and saves the automatic check setting", async () => {
  const user = userEvent.setup();
  render(<AboutPage canManage />);
  await user.click(screen.getByRole("button", { name: "Check now" }));
  expect(graph.mutation).toHaveBeenLastCalledWith(expect.stringContaining("checkForServerUpdates"), {});
  await user.click(screen.getByRole("checkbox", { name: /Check for updates automatically/ }));
  expect(graph.mutation).toHaveBeenLastCalledWith(expect.stringContaining("setServerUpdateChecks"), { enabled: false });
  await waitFor(() => expect(graph.reexecute).toHaveBeenCalledTimes(2));
});

it("never says the server is up to date before a check has worked", () => {
  graph.status = { ...current, lastError: "VOLT couldn't reach GitHub to check for updates." };
  render(<AboutPage canManage />);
  expect(screen.queryByText(/No newer version/)).not.toBeInTheDocument();
  expect(screen.getByRole("alert")).toHaveTextContent("couldn't reach GitHub");
});

it("hides the controls from people who can't change them, or when the deployment locks checks off", () => {
  render(<AboutPage canManage={false} />);
  expect(screen.queryByRole("checkbox")).not.toBeInTheDocument();
  cleanup();
  graph.status = { ...current, checksEnabled: false, checksLockedOff: true };
  render(<AboutPage canManage />);
  expect(screen.queryByRole("checkbox")).not.toBeInTheDocument();
  expect(screen.getByText(/VOLT_UPDATE_CHECK_ENABLED/)).toBeInTheDocument();
});
