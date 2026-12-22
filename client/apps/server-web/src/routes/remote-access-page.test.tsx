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

const { RemoteAccessPage } = await import("./remote-access-page");
type RemoteAccess = import("./remote-access-page").RemoteAccess;

const OFF: RemoteAccess = {
  state: "off", mode: "off", url: null, activity: null, address: null, internetAddress: null, localAddress: "192.168.1.50",
  localPort: 7443, publicPort: 443, openRouterPort: true, routerPortOpen: false, certificatePath: null, keyPath: null,
  certificateExpiresAtMs: null, checks: [], testedAtMs: null, lastOutsideVisitAtMs: null,
};

function show(status: Partial<RemoteAccess> = {}, isOwner = true) {
  useQueryMock.mockImplementation(({ query, pause }: { query: string; pause?: boolean }) => [
    { fetching: false, error: undefined, data: query.includes("isOwner") ? { viewer: { isOwner } } : pause ? undefined : { remoteAccess: { ...OFF, ...status } } },
    vi.fn(),
  ]);
  return render(<RemoteAccessPage />);
}

const sentInput = () => (mutationMock.mock.calls.at(-1)?.[1] as { input: Record<string, unknown> }).input;

beforeAll(() => {
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) { this.open = true; };
});
beforeEach(() => mutationMock.mockReset().mockResolvedValue({ data: { configureRemoteAccess: {} } }));
afterEach(cleanup);

describe("RemoteAccessPage", () => {
  it("starts home-only, with nothing to turn off or test", () => {
    show();
    expect(screen.getByRole("radio", { name: /Only at home/ })).toBeChecked();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("turns on Tailscale without asking for an address or a port", async () => {
    show();
    await userEvent.click(screen.getByRole("radio", { name: /Tailscale/ }));
    expect(screen.queryByText("Advanced")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Turn on" }));
    expect(sentInput()).toEqual({ mode: "PRIVATE_NETWORK", address: null, openRouterPort: true });
  });

  it("explains the certificate service before turning on a web address", async () => {
    show();
    await userEvent.click(screen.getByRole("radio", { name: /A secure web address/ }));
    expect(screen.getByRole("link", { name: "subscriber agreement" })).toBeVisible();
    await userEvent.type(screen.getByLabelText(/Your own domain/), "media.example.com");
    await userEvent.click(screen.getByRole("button", { name: "Turn on" }));
    expect(sentInput()).toMatchObject({ mode: "AUTOMATIC", address: "media.example.com", localPort: 7443 });
    expect(sentInput()).not.toHaveProperty("publicPort");
  });

  it("shows what failed, what to do and the port forward to add", () => {
    show({
      mode: "automatic", state: "needs_attention", url: "https://media.example.com",
      checks: [{ id: "outside", status: "failed", title: "Reaching VOLT from the internet", detail: "Nothing answered.", fix: "Add the port forward.", technical: "Timeout" }],
    });
    const results = within(screen.getByRole("list", { name: "Test results" }));
    expect(results.getByText("Fix this")).toBeVisible();
    expect(results.getByText(/Add the port forward/)).toBeVisible();
    expect(screen.getByText("192.168.1.50")).toBeVisible();
    expect(screen.getByLabelText(/Address to enter/)).toHaveValue("https://media.example.com");
  });

  it("asks before turning off, and shows a refusal", async () => {
    mutationMock.mockResolvedValue({ error: new Error("VOLT couldn't save the settings.") });
    show({ mode: "proxy", state: "ready", url: "https://media.example.com" });
    await userEvent.click(screen.getByRole("button", { name: "Turn off" }));
    expect(mutationMock).not.toHaveBeenCalled();
    const dialog = screen.getByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Turn off" }));
    expect(sentInput()).toEqual({ mode: "OFF" });
    await waitFor(() => expect(within(dialog).getByRole("alert")).toHaveTextContent("couldn't save"));
  });

  it("is closed to administrators who don't own the server", () => {
    show({}, false);
    expect(screen.getByText("Only the server owner can change this")).toBeVisible();
    expect(screen.queryByRole("radio")).toBeNull();
  });
});
