import { cleanup, render, screen, within } from "@testing-library/react";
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

const { SingleSignOnPage } = await import("./single-sign-on-page");
type Settings = import("./single-sign-on-page").SingleSignOnSettings;

const ON: Settings = {
  enabled: true, name: "Authentik", issuer: "https://auth.example.com/application/o/volt/", clientId: "volt", hasClientSecret: true,
  allowHomeNetwork: false, addresses: ["https://volt.example.com"], newPeople: "NOBODY", allowedEmails: [], allLibraries: true, libraryIds: [],
  connectedAccounts: 3, accountsWithoutPassword: 1,
};
const LIBRARIES = [{ id: "films", name: "Films", collectionType: "movies" }, { id: "home", name: "Home videos", collectionType: null }];

function answer(singleSignOnSettings: Settings | null, isOwner = true) {
  useQueryMock.mockImplementation(({ query }: { query: string }) => [{ fetching: false, error: undefined, data:
    query.includes("isOwner") ? { viewer: { isOwner } } : query.includes("libraryRoots") ? { libraryRoots: LIBRARIES } : { singleSignOnSettings } }, vi.fn()]);
}
const sent = () => mutationMock.mock.calls.at(-1) as [string, { input: Record<string, unknown> }];

beforeAll(() => {
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) { this.open = true; };
});
beforeEach(() => mutationMock.mockReset().mockResolvedValue({ data: { setSingleSignOn: true } }));
afterEach(cleanup);

describe("SingleSignOnPage", () => {
  it("walks the owner through setting up Authentik", async () => {
    answer(null);
    render(<SingleSignOnPage />);
    expect(screen.getByText("Not set up")).toBeInTheDocument();
    const addresses = screen.getByLabelText(/Addresses people open VOLT at/);
    await userEvent.clear(addresses);
    await userEvent.type(addresses, "https://volt.example.com/player{enter}http://192.168.1.10:7070");
    expect(screen.getAllByLabelText("Redirect address").map(field => (field as HTMLInputElement).value))
      .toEqual(["https://volt.example.com/player/sso", "http://192.168.1.10:7070/player/sso"]);
    await userEvent.type(screen.getByLabelText(/Issuer address/), "http://192.168.1.5:9000/application/o/volt/");
    await userEvent.click(screen.getByLabelText("This is a device at home"));
    await userEvent.type(screen.getByLabelText("Client ID"), "volt");
    await userEvent.type(screen.getByLabelText("Client secret"), "s3cret");
    await userEvent.click(screen.getByLabelText(/Get an account if I list their email address/));
    await userEvent.type(screen.getByLabelText(/Email addresses that may join/), "anna@example.com, example.org");
    await userEvent.click(screen.getByLabelText(/Only the ones I pick/));
    await userEvent.click(screen.getByLabelText(/Home videos/));
    await userEvent.click(screen.getByRole("button", { name: "Check and turn on" }));
    expect(sent()[1].input).toEqual({
      enabled: true, name: "Authentik", issuer: "http://192.168.1.5:9000/application/o/volt/", clientId: "volt", clientSecret: "s3cret",
      allowHomeNetwork: true, addresses: ["https://volt.example.com/player", "http://192.168.1.10:7070"],
      newPeople: "LISTED", allowedEmails: ["anna@example.com", "example.org"], allLibraries: false, libraryIds: ["films"],
    });
  });

  it("knows Google's address and doesn't let everybody with a Google account in", async () => {
    answer(null);
    render(<SingleSignOnPage />);
    await userEvent.click(screen.getByLabelText(/Get an account if Authentik lets them in/));
    await userEvent.click(screen.getByRole("radio", { name: "Google" }));
    expect(screen.getByLabelText("Name on the sign-in button")).toHaveValue("Google");
    expect(screen.getByLabelText(/Issuer address/)).toHaveValue("https://accounts.google.com");
    expect(screen.queryByLabelText("This is a device at home")).toBeNull();
    expect(screen.queryByLabelText(/Get an account if Google lets them in/)).toBeNull();
    expect(screen.getByLabelText(/Can’t get in/)).toBeChecked();
  });

  it("shows what is wrong and keeps what was typed", async () => {
    answer(null);
    mutationMock.mockResolvedValue({ error: new Error("The provider can’t be used yet.") });
    render(<SingleSignOnPage />);
    await userEvent.type(screen.getByLabelText(/Issuer address/), "https://auth.example.com");
    await userEvent.type(screen.getByLabelText("Client ID"), "volt");
    await userEvent.click(screen.getByRole("button", { name: "Check and turn on" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The provider can’t be used yet.");
    expect(screen.getByLabelText("Client ID")).toHaveValue("volt");
  });

  it("turns off with the saved settings and warns about people without a password", async () => {
    answer(ON);
    render(<SingleSignOnPage />);
    await userEvent.type(screen.getByLabelText("Client ID"), "-half-typed");
    await userEvent.click(screen.getByRole("button", { name: "Turn off" }));
    const dialog = within(screen.getByRole("dialog"));
    expect(dialog.getByText(/1 person has no VOLT password/)).toBeInTheDocument();
    await userEvent.click(dialog.getByRole("button", { name: "Turn off" }));
    const { hasClientSecret, connectedAccounts, accountsWithoutPassword, ...saved } = ON;
    expect(sent()[1].input).toEqual({ ...saved, enabled: false });
  });

  it("keeps the saved secret unless another one is typed", async () => {
    answer(ON);
    render(<SingleSignOnPage />);
    expect(screen.getByLabelText("Client secret")).toHaveValue("");
    await userEvent.click(screen.getByRole("button", { name: "Check and save" }));
    expect(sent()[1].input).not.toHaveProperty("clientSecret");
  });

  it("is for the owner only", () => {
    answer(null, false);
    render(<SingleSignOnPage />);
    expect(screen.getByText(/only its owner sets it up/)).toBeInTheDocument();
    expect(screen.queryByLabelText("Client ID")).toBeNull();
  });
});
