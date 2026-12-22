import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const useQueryMock = vi.fn();
const mutationMock = vi.fn();
vi.mock("urql", async (importOriginal) => ({ ...(await importOriginal<typeof import("urql")>()), useQuery: useQueryMock }));
vi.mock("../session", () => ({
  useSessionClient: () => ({ mutation: (query: string, variables: unknown) => ({ toPromise: () => mutationMock(query, variables) }) }),
  useHandleGraphqlError: () => {},
}));
vi.mock("../invalidation", () => ({ useInvalidation: () => ({ invalidate: vi.fn() }) }));

const { WebhooksPage } = await import("./webhooks-page");
const { TraktPage } = await import("./trakt-page");
type Webhook = import("./webhooks-page").Webhook;

const HOOK: Webhook = {
  id: "w1", name: "Living room lights", url: "http://192.168.1.20:8123/api/webhook/abc", format: "json",
  events: ["playback.started"], allowHomeNetwork: true, enabled: true, createdAtMs: 1, waiting: 0,
  lastDelivery: {
    id: "d1", eventType: "playback.started", summary: "Robin started Heat (1995)", state: "failed", attempts: 7, nextAttemptAtMs: 1,
    responseStatus: 404, error: "Nothing is listening at that address (HTTP 404).", createdAtMs: 1, finishedAtMs: 2,
  },
};

function answer(data: Record<string, unknown>, isOwner = true) {
  useQueryMock.mockImplementation(({ query }: { query: string }) => [
    { fetching: false, error: undefined, data: query.includes("isOwner") ? { viewer: { isOwner } } : data }, vi.fn(),
  ]);
}
const sent = () => mutationMock.mock.calls.at(-1) as [string, Record<string, unknown>];

beforeAll(() => {
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) { this.open = true; };
});
beforeEach(() => mutationMock.mockReset().mockResolvedValue({ data: {} }));
afterEach(cleanup);

describe("WebhooksPage", () => {
  it("adds a webhook for a device at home and shows its secret once", async () => {
    answer({ webhooks: [] });
    mutationMock.mockResolvedValue({ data: { createWebhook: { id: "w1", secret: "whsec_abc" } } });
    render(<WebhooksPage />);
    await userEvent.click(screen.getByRole("button", { name: "Add webhook" }));
    const dialog = within(screen.getByRole("dialog"));
    await userEvent.type(dialog.getByLabelText("Name"), "Lights");
    await userEvent.type(dialog.getByLabelText("Address"), "http://192.168.1.20/hook");
    await userEvent.click(dialog.getByRole("button", { name: "Add webhook" }));
    expect(dialog.getByRole("alert")).toHaveTextContent("Choose at least one event.");
    expect(mutationMock).not.toHaveBeenCalled();
    await userEvent.click(dialog.getByLabelText("This is a device at home"));
    await userEvent.click(dialog.getByLabelText("Somebody starts watching"));
    await userEvent.click(dialog.getByRole("button", { name: "Add webhook" }));
    expect(sent()[1]).toEqual({ input: {
      name: "Lights", url: "http://192.168.1.20/hook", format: "JSON", events: ["playback.started"], allowHomeNetwork: true, enabled: true,
    } });
    expect(await screen.findByLabelText("Signing secret")).toHaveValue("whsec_abc");
    await userEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("doesn't offer a home address or a secret for a chat channel", async () => {
    answer({ webhooks: [] });
    mutationMock.mockResolvedValue({ data: { createWebhook: { id: "w1", secret: "whsec_abc" } } });
    render(<WebhooksPage />);
    await userEvent.click(screen.getByRole("button", { name: "Add webhook" }));
    await userEvent.click(screen.getByRole("radio", { name: "Discord" }));
    expect(screen.queryByLabelText("This is a device at home")).toBeNull();
    await userEvent.type(screen.getByLabelText("Name"), "Film club");
    await userEvent.type(screen.getByLabelText("Address"), "https://discord.com/api/webhooks/1/x");
    await userEvent.click(screen.getByLabelText("New films or episodes"));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Add webhook" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent()[1]).toMatchObject({ input: { format: "DISCORD", allowHomeNetwork: false } });
  });

  it("says why messages fail and how a test went", async () => {
    answer({ webhooks: [HOOK] });
    mutationMock.mockResolvedValue({ data: { testWebhook: { ...HOOK.lastDelivery, state: "delivered", error: null } } });
    render(<WebhooksPage />);
    const item = within(screen.getByRole("listitem", { name: "Living room lights" }));
    expect(item.getByText("Last message failed")).toBeVisible();
    expect(item.getByText(/Nothing is listening/)).toBeVisible();
    await userEvent.click(item.getByRole("button", { name: "Send a test" }));
    expect(await item.findByRole("status")).toHaveTextContent("The test message arrived.");
  });

  it("sends a message again from the history", async () => {
    answer({ webhooks: [HOOK], webhookDeliveries: [HOOK.lastDelivery] });
    render(<WebhooksPage />);
    await userEvent.click(screen.getByRole("button", { name: "History" }));
    expect(screen.getByText(/tried 7 times/)).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: /Send again/ }));
    expect(sent()[1]).toEqual({ id: "d1" });
  });

  it("asks before deleting", async () => {
    answer({ webhooks: [HOOK] });
    render(<WebhooksPage />);
    await userEvent.click(screen.getByRole("button", { name: "Delete" }));
    expect(mutationMock).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    expect(sent()[1]).toEqual({ id: "w1" });
  });

  it("is closed to administrators who don't own the server", () => {
    answer({}, false);
    render(<WebhooksPage />);
    expect(screen.getByText("Only the server owner can change this")).toBeVisible();
    expect(screen.queryByRole("button")).toBeNull();
  });
});

describe("TraktPage", () => {
  it("explains the setup and shows a refused Client ID", async () => {
    answer({ traktServerSettings: { clientId: null, provided: false, linkedAccounts: 0 } });
    mutationMock.mockResolvedValue({ error: new Error("Trakt doesn’t know that Client ID.") });
    render(<TraktPage />);
    expect(screen.getByText("Not set up")).toBeVisible();
    expect(screen.getByRole("link", { name: "developer.trakt.tv" })).toBeVisible();
    expect(screen.getByText(/not endorsed or certified by Trakt/)).toBeVisible();
    await userEvent.type(screen.getByLabelText("Client ID"), " abc ");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(sent()[1]).toEqual({ clientId: "abc" });
    expect(await screen.findByRole("alert")).toHaveTextContent("doesn’t know");
  });

  it("warns before a change that disconnects people", async () => {
    answer({ traktServerSettings: { clientId: "abc", provided: false, linkedAccounts: 3 } });
    render(<TraktPage />);
    await userEvent.click(screen.getByRole("button", { name: "Remove" }));
    expect(mutationMock).not.toHaveBeenCalled();
    const dialog = within(screen.getByRole("dialog"));
    expect(dialog.getByText(/The 3 people who are connected/)).toBeVisible();
    await userEvent.click(dialog.getByRole("button", { name: "Remove" }));
    expect(sent()[1]).toEqual({ clientId: "" });
  });
});
