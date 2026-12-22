import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const useQueryMock = vi.fn();
const mutationMock = vi.fn();
const invalidate = vi.fn();
beforeAll(() => {
  HTMLDialogElement.prototype.showModal ??= function showModal(this: HTMLDialogElement) { this.open = true; };
});
afterEach(cleanup);

vi.mock("urql", async (importOriginal) => ({ ...(await importOriginal<typeof import("urql")>()), useQuery: useQueryMock }));
vi.mock("../session", () => ({
  useSessionClient: () => ({ mutation: (query: string, variables: unknown) => ({ toPromise: () => mutationMock(query, variables) }) }),
  useHandleGraphqlError: () => {},
}));
vi.mock("../invalidation", () => ({ useInvalidation: () => ({ invalidate }), useReexecuteOnInvalidation: () => {} }));

const { InviteButton, ResetLinkButton, UserInvitesPanel } = await import("./user-invites");

const LIBRARIES = [{ id: "lib-films", name: "Films", collectionType: "movies" }, { id: "lib-kids", name: "Cartoons", collectionType: "tvshows" }];
const CREATED = { token: "tok", homeNetworkHost: "192.168.1.10", link: { expiresAt: "2099-01-01T00:00:00Z" } };
let links: unknown[];

beforeEach(() => {
  window.localStorage.clear();
  links = [];
  mutationMock.mockReset();
  useQueryMock.mockReset();
  useQueryMock.mockImplementation(({ query }: { query: string }) =>
    [{ data: query.includes("AccountLinks") ? { accountLinks: links } : { libraryRoots: LIBRARIES }, fetching: false }, vi.fn()]);
});

describe("inviting people", () => {
  it("makes a link for the chosen libraries and copies it with a reachable address", async () => {
    const user = userEvent.setup();
    mutationMock.mockResolvedValue({ data: { createInvite: CREATED } });
    render(<InviteButton />);
    await user.click(screen.getByRole("button", { name: "Invite with a link" }));
    const form = within(screen.getByRole("form", { name: "Invite someone" }));
    await user.type(form.getByLabelText(/Who is it for/), "Grandma");
    await user.selectOptions(form.getByLabelText("Works for"), "24");
    await user.click(form.getByRole("radio", { name: /Only the ones I pick/ }));
    await user.click(form.getByRole("checkbox", { name: /Films/ }));
    await user.click(form.getByRole("button", { name: "Make invite link" }));
    expect(mutationMock.mock.calls[0][1]).toEqual({ input: { label: "Grandma", expiresInHours: 24, maxUses: 1, allLibraries: false, libraryIds: ["lib-kids"] } });

    expect(await screen.findByLabelText("Link to send")).toHaveValue("http://192.168.1.10:3000/player/join#tok");
    await user.click(screen.getByRole("button", { name: "Copy link" }));
    expect(await screen.findByText("Copied.")).toBeInTheDocument();
    expect(await navigator.clipboard.readText()).toBe("http://192.168.1.10:3000/player/join#tok");

    const address = screen.getByLabelText(/Server address/);
    await user.clear(address);
    await user.type(address, "http://localhost:7070");
    expect(screen.getByText(/only works on this computer/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy link" })).toBeDisabled();
  });

  it("lists open invites and cancels one", async () => {
    const user = userEvent.setup();
    const invite = { id: "1", kind: "INVITE", label: "Grandma", allLibraries: false, libraryIds: ["lib-films"], maxUses: 2, usedCount: 1, expiresAt: "2099-01-01T00:00:00Z" };
    links = [invite, { ...invite, id: "2", label: "Used up", usedCount: 2 }, { ...invite, id: "3", kind: "PASSWORD_RESET", label: "Reset" }];
    mutationMock.mockResolvedValue({ data: { deleteAccountLink: true } });
    render(<UserInvitesPanel />);
    expect(screen.getByText(/Films · Until .* · 1 of 2 used/)).toBeInTheDocument();
    expect(screen.queryByText("Used up")).not.toBeInTheDocument();
    expect(screen.queryByText("Reset")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Cancel Grandma" }));
    expect(mutationMock.mock.calls[0][1]).toEqual({ id: "1" });
    expect(invalidate).toHaveBeenCalledWith(["identity", "audit"]);
  });

  it("stays out of the way while there are no invites", () => {
    const { container } = render(<UserInvitesPanel />);
    expect(container).toBeEmptyDOMElement();
  });

  it("makes a reset link and reports a refusal", async () => {
    const user = userEvent.setup();
    const { CombinedError } = await import("urql");
    mutationMock.mockResolvedValueOnce({ error: new CombinedError({ graphQLErrors: ["Only an administrator can reset an administrator's password."] }) });
    render(<ResetLinkButton userId="u1" displayName="Sam" />);
    await user.click(screen.getByRole("button", { name: "Make a password reset link" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Only an administrator");
    mutationMock.mockResolvedValueOnce({ data: { createPasswordResetLink: CREATED } });
    await user.click(screen.getByRole("button", { name: "Make a password reset link" }));
    expect(await screen.findByRole("heading", { name: "Reset link for Sam" })).toBeInTheDocument();
    expect(screen.getByLabelText("Link to send")).toHaveValue("http://192.168.1.10:3000/player/join#tok");
  });
});
