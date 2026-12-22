import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { AuthSnapshot } from "@volt/web-foundation";

const useQueryMock = vi.fn();
const mutationMock = vi.fn();
vi.mock("urql", async (importOriginal) => ({ ...(await importOriginal<typeof import("urql")>()), useQuery: useQueryMock }));
vi.mock("../session", () => ({
  useSessionClient: () => ({ mutation: (query: string, variables: unknown) => ({ toPromise: () => mutationMock(query, variables) }) }),
  useHandleGraphqlError: () => {},
}));
vi.mock("../invalidation", () => ({ useInvalidation: () => ({ invalidate: vi.fn() }) }));

const { PluginsPage } = await import("./plugins-page");
type InstalledPlugin = import("./plugins-page").InstalledPlugin;

const manifest: InstalledPlugin["manifest"] = {
  id: "requests", name: { en: "Requests", de: "Wünsche" }, version: "1.0.0", author: "Somebody", description: "People ask for movies.",
  permissions: ["titles"], pages: [{ id: "ask", where: "player", title: "Requests" }, { id: "manage", where: "admin", title: "Requests" }],
};
const installed: InstalledPlugin = { manifest, enabled: true, problem: null, installedAtMs: 1, updatedAtMs: 1 };
const zip = new File(["zip"], "requests.zip", { type: "application/zip" });
const upload = vi.fn();

function open(plugins: InstalledPlugin[], isOwner = true) {
  useQueryMock.mockImplementation(({ query }: { query: string }) => [
    { fetching: false, error: undefined, data: query.includes("isOwner") ? { viewer: { isOwner } } : { installedPlugins: plugins } }, vi.fn(),
  ]);
  render(<MemoryRouter><PluginsPage auth={{ access_token: "token" } as AuthSnapshot} /></MemoryRouter>);
}
const answer = (status: number, body: unknown) => new Response(JSON.stringify(body), { status });

beforeAll(() => { HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) { this.open = true; }; });
beforeEach(() => {
  mutationMock.mockReset().mockResolvedValue({ data: {} });
  upload.mockReset();
  vi.stubGlobal("fetch", upload);
});
afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

describe("PluginsPage", () => {
  it("shows what a zip can do, and installs it only after a yes", async () => {
    open([]);
    upload.mockResolvedValueOnce(answer(200, { manifest: { ...manifest, permissions: ["titles", "internet"] }, installedVersion: null }));
    await userEvent.upload(screen.getByLabelText("Plugin zip"), zip);
    const dialog = within(await screen.findByRole("dialog", { name: "Install Requests?" }));
    expect(dialog.getByText("Contact services on the internet")).toBeInTheDocument();
    expect(dialog.getByText("Version 1.0.0, by Somebody")).toBeInTheDocument();
    expect(upload.mock.calls.map(call => call[0])).toEqual(["/api/volt/plugins/inspect"]);
    upload.mockResolvedValueOnce(answer(200, { id: "requests" }));
    await userEvent.click(dialog.getByRole("button", { name: "Install" }));
    expect(await screen.findByRole("status")).toHaveTextContent("Requests is installed.");
    expect(upload.mock.calls[1][0]).toBe("/api/volt/plugins/install");
    expect(upload.mock.calls[1][1]).toMatchObject({ body: zip, headers: { Authorization: "Bearer token" } });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("points out what an update newly asks for", async () => {
    open([installed]);
    upload.mockResolvedValueOnce(answer(200, { manifest: { ...manifest, version: "1.1.0", permissions: ["titles", "people"] }, installedVersion: "1.0.0" }));
    await userEvent.upload(screen.getByLabelText("Plugin zip"), zip);
    const dialog = within(await screen.findByRole("dialog", { name: "Update Requests?" }));
    expect(dialog.getByText(/Version 1\.0\.0 becomes version 1\.1\.0/)).toBeInTheDocument();
    expect(dialog.getAllByText("New")).toHaveLength(1);
    expect(dialog.getByText("New").closest("li")).toHaveTextContent("See the names of the people on this server");
  });

  it("says why a file is refused", async () => {
    open([]);
    upload.mockResolvedValueOnce(answer(422, { message: "This zip has no plugin.json." }));
    await userEvent.upload(screen.getByLabelText("Plugin zip"), zip);
    expect(await screen.findByRole("alert")).toHaveTextContent("This zip has no plugin.json.");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("turns a plugin off, and asks before removing it with its data", async () => {
    open([{ ...installed, problem: "It stopped." }]);
    const row = within(screen.getByRole("listitem", { name: "Requests" }));
    expect(row.getByText("It stopped.")).toBeInTheDocument();
    expect(row.getByRole("link", { name: "Open in the player" })).toHaveAttribute("href", "/player/plugins/requests/ask");
    await userEvent.click(row.getByRole("button", { name: "Turn off" }));
    expect(mutationMock.mock.calls[0][1]).toEqual({ id: "requests", enabled: false });
    await userEvent.click(row.getByRole("button", { name: "Remove" }));
    expect(mutationMock).toHaveBeenCalledTimes(1);
    const dialog = within(screen.getByRole("dialog", { name: "Remove Requests?" }));
    expect(dialog.getByText(/is deleted too/)).toBeInTheDocument();
    await userEvent.click(dialog.getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(mutationMock.mock.calls[1][0]).toContain("removePlugin"));
  });

  it("belongs to the owner alone", () => {
    open([installed], false);
    expect(screen.getByText("Only the server owner can change this")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Install from a zip" })).toBeNull();
  });
});
