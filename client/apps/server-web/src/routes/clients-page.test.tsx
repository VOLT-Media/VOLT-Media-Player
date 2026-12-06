import type { ReactNode } from "react";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { AuthSnapshot } from "@volt/web-foundation";

afterEach(cleanup);

const useQueryMock = vi.fn();
const mutationMock = vi.fn();
const invalidateMock = vi.fn();

vi.mock("urql", async (importOriginal) => ({
  ...(await importOriginal<typeof import("urql")>()),
  useQuery: useQueryMock,
}));

vi.mock("../session", () => ({
  useSessionClient: () => ({
    mutation: (query: string, variables: unknown) => ({
      toPromise: () => mutationMock(query, variables),
    }),
  }),
  useHandleGraphqlError: () => {},
}));

vi.mock("../invalidation", () => ({
  useInvalidation: () => ({ invalidate: invalidateMock }),
  useReexecuteOnInvalidation: () => {},
}));

vi.mock("@volt/web-ui", () => ({
  EmptyCatalogState: ({ title, body }: { title: string; body: string }) => (
    <div>
      <h3>{title}</h3>
      <p>{body}</p>
    </div>
  ),
  FullPageMessage: ({ title, body }: { title: string; body: string }) => (
    <div>
      <h1>{title}</h1>
      <p>{body}</p>
    </div>
  ),
  PageSection: ({
    title,
    description,
    children,
  }: {
    title: string;
    description: string;
    children: ReactNode;
  }) => (
    <section>
      <h1>{title}</h1>
      <p>{description}</p>
      {children}
    </section>
  ),
  Panel: ({ title, children }: { title: string; children: ReactNode }) => (
    <section aria-label={title}>
      <h2>{title}</h2>
      {children}
    </section>
  ),
}));

const { ClientsPage } = await import("./clients-page");

const CLIENTS = [
  {
    id: "c-pending",
    clientDeviceId: "tv-1",
    name: "Living room TV",
    platform: "flutter_android",
    state: "PENDING",
    pairingCode: "K7P-4QX",
    requestedAt: "2026-09-23T10:00:00.000Z",
    decidedAt: null,
    lastSeenAt: null,
    remoteAddress: "192.168.1.20",
    decidedBy: null,
  },
  {
    id: "c-approved",
    clientDeviceId: "laptop",
    name: "Work laptop",
    platform: "web",
    state: "APPROVED",
    pairingCode: null,
    requestedAt: "2026-09-22T10:00:00.000Z",
    decidedAt: "2026-09-22T10:05:00.000Z",
    lastSeenAt: "2026-09-23T09:00:00.000Z",
    remoteAddress: "192.168.1.30",
    decidedBy: { id: "u-owner", username: "owner", displayName: "Owner" },
  },
  {
    id: "c-denied",
    clientDeviceId: "stranger",
    name: "Unknown phone",
    platform: "ios",
    state: "DENIED",
    pairingCode: null,
    requestedAt: "2026-09-21T10:00:00.000Z",
    decidedAt: "2026-09-21T10:01:00.000Z",
    lastSeenAt: null,
    remoteAddress: "203.0.113.4",
    decidedBy: { id: "u-owner", username: "owner", displayName: "Owner" },
  },
  {
    id: "c-revoked",
    clientDeviceId: "old-tablet",
    name: "Old tablet",
    platform: "android",
    state: "REVOKED",
    pairingCode: null,
    requestedAt: "2026-09-20T10:00:00.000Z",
    decidedAt: "2026-09-20T12:00:00.000Z",
    lastSeenAt: "2026-09-20T11:00:00.000Z",
    remoteAddress: null,
    decidedBy: null,
  },
];

function authFor(role: "admin" | "user"): AuthSnapshot {
  return {
    is_authenticated: true,
    viewer: {
      profile: {
        id: "u-owner",
        username: "owner",
        display_name: "Owner",
        role,
        disabled: false,
      },
      policy: {
        remote_access_allowed: true,
        playback_allowed: true,
        download_allowed: true,
        transcoding_allowed: true,
        max_active_sessions: null,
      },
    },
    access: { global: role === "admin" ? [] : ["users_manage"], libraries: [], devices: [], sessions: [] },
    session: null,
    access_token: "token",
    access_token_expires_at_ms: null,
  } as AuthSnapshot;
}

function queryResult(data: unknown) {
  return [{ data, error: undefined, fetching: false }, vi.fn()] as const;
}

beforeEach(() => {
  useQueryMock.mockReset();
  mutationMock.mockReset();
  invalidateMock.mockReset();
  mutationMock.mockResolvedValue({ data: { ok: true } });
  useQueryMock.mockImplementation((options: { query: string }) => {
    if (options.query.includes("serverAccessPolicy")) {
      return queryResult({
        serverAccessPolicy: { accountCreationAllowed: false, trustLoopbackClients: true },
      });
    }
    return queryResult({ clients: CLIENTS });
  });
});

describe("ClientsPage", () => {
  it("groups clients by state and shows pending pairing codes", () => {
    render(<ClientsPage auth={authFor("admin")} />);

    const pending = screen.getByRole("table", { name: "Pending clients" });
    expect(within(pending).getByText("Living room TV")).toBeInTheDocument();
    expect(within(pending).getByText("K7P-4QX")).toBeInTheDocument();
    expect(within(pending).getByText("192.168.1.20")).toBeInTheDocument();

    const approved = screen.getByRole("table", { name: "Approved clients" });
    expect(within(approved).getByText("Work laptop")).toBeInTheDocument();
    expect(within(approved).getByText("by Owner")).toBeInTheDocument();

    const rejected = screen.getByRole("table", { name: "Denied and revoked clients" });
    expect(within(rejected).getByText("Unknown phone")).toBeInTheDocument();
    expect(within(rejected).getByText("Denied")).toBeInTheDocument();
    expect(within(rejected).getByText("Old tablet")).toBeInTheDocument();
    expect(within(rejected).getByText("Revoked")).toBeInTheDocument();
  });

  it("approves and denies pending clients by id", async () => {
    const user = userEvent.setup();
    render(<ClientsPage auth={authFor("admin")} />);

    await user.click(screen.getByRole("button", { name: "Approve Living room TV (flutter_android)" }));
    await waitFor(() => expect(mutationMock).toHaveBeenCalledTimes(1));
    expect(mutationMock.mock.calls[0][0]).toContain("approveClient(id: $id)");
    expect(mutationMock.mock.calls[0][1]).toEqual({ id: "c-pending" });
    expect(invalidateMock).toHaveBeenCalledWith(["identity", "sessions", "audit"]);

    await user.click(screen.getByRole("button", { name: "Deny Living room TV (flutter_android)" }));
    await waitFor(() => expect(mutationMock).toHaveBeenCalledTimes(2));
    expect(mutationMock.mock.calls[1][0]).toContain("denyClient(id: $id)");
    expect(mutationMock.mock.calls[1][1]).toEqual({ id: "c-pending" });
  });

  it("approves a client by the code it shows", async () => {
    const user = userEvent.setup();
    mutationMock.mockResolvedValue({
      data: { approveClient: { id: "c-pending", name: "Living room TV" } },
    });
    render(<ClientsPage auth={authFor("admin")} />);

    await user.type(screen.getByLabelText("Pairing code"), "k7p-4qx");
    await user.click(screen.getByRole("button", { name: "Approve code" }));

    await waitFor(() => expect(mutationMock).toHaveBeenCalledTimes(1));
    expect(mutationMock.mock.calls[0][0]).toContain("approveClient(pairingCode: $pairingCode)");
    expect(mutationMock.mock.calls[0][1]).toEqual({ pairingCode: "k7p-4qx" });
    expect(await screen.findByRole("status")).toHaveTextContent("Approved Living room TV.");
  });

  it("asks for confirmation before revoking an approved client", async () => {
    const user = userEvent.setup();
    render(<ClientsPage auth={authFor("admin")} />);

    await user.click(screen.getByRole("button", { name: "Revoke Work laptop (web)" }));
    expect(mutationMock).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Confirm revoke" }));
    await waitFor(() => expect(mutationMock).toHaveBeenCalledTimes(1));
    expect(mutationMock.mock.calls[0][0]).toContain("revokeClient(id: $id)");
    expect(mutationMock.mock.calls[0][1]).toEqual({ id: "c-approved" });
  });

  it("lets a denied client back in", async () => {
    const user = userEvent.setup();
    render(<ClientsPage auth={authFor("admin")} />);

    await user.click(screen.getByRole("button", { name: "Allow Unknown phone (ios)" }));
    await waitFor(() => expect(mutationMock).toHaveBeenCalledTimes(1));
    expect(mutationMock.mock.calls[0][1]).toEqual({ id: "c-denied" });
  });

  it("saves access policy toggles immediately", async () => {
    const user = userEvent.setup();
    render(<ClientsPage auth={authFor("admin")} />);

    const accountCreation = screen.getByRole("switch", { name: /Allow account creation/ });
    const loopback = screen.getByRole("switch", { name: /Trust apps on the server's computer/ });
    expect(accountCreation).not.toBeChecked();
    expect(loopback).toBeChecked();

    await user.click(accountCreation);
    await waitFor(() => expect(mutationMock).toHaveBeenCalledTimes(1));
    expect(mutationMock.mock.calls[0][0]).toContain("setServerAccessPolicy");
    expect(mutationMock.mock.calls[0][1]).toEqual({ input: { accountCreationAllowed: true } });

    await user.click(loopback);
    expect(mutationMock).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "Turn off local trust" }));
    await waitFor(() => expect(mutationMock).toHaveBeenCalledTimes(2));
    expect(mutationMock.mock.calls[1][1]).toEqual({ input: { trustLoopbackClients: false } });
  });

  it("shows policy toggles read-only to non-owners", () => {
    render(<ClientsPage auth={authFor("user")} />);

    expect(screen.getByRole("switch", { name: /Allow account creation/ })).toBeDisabled();
    expect(screen.getByRole("switch", { name: /Trust apps on the server's computer/ })).toBeDisabled();
    expect(screen.getByText("Only the server owner can change these settings.")).toBeInTheDocument();
  });

  it("reports mutation failures", async () => {
    const user = userEvent.setup();
    mutationMock.mockResolvedValue({ error: new Error("client authorization request was not found") });
    render(<ClientsPage auth={authFor("admin")} />);

    await user.click(screen.getByRole("button", { name: "Deny Living room TV (flutter_android)" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "client authorization request was not found",
    );
  });

  it("explains empty states", () => {
    useQueryMock.mockImplementation((options: { query: string }) =>
      options.query.includes("serverAccessPolicy")
        ? queryResult({
            serverAccessPolicy: { accountCreationAllowed: true, trustLoopbackClients: false },
          })
        : queryResult({ clients: [] }),
    );
    render(<ClientsPage auth={authFor("admin")} />);

    expect(screen.getByText("No pending requests")).toBeInTheDocument();
    expect(screen.getByText("No approved clients")).toBeInTheDocument();
    expect(screen.getByText("Nothing blocked")).toBeInTheDocument();
  });
});
it("protects the browser used to administer the server", () => {
  window.localStorage.setItem("volt.browser.client_device_id","laptop");
  try {
    render(<ClientsPage auth={authFor("admin")} />);
    const row=screen.getByRole("row",{name:/Work laptop/});
    expect(within(row).getByText("This device")).toBeVisible();
    expect(within(row).queryByRole("button",{name:/Revoke/})).toBeNull();
  } finally { window.localStorage.removeItem("volt.browser.client_device_id"); }
});
