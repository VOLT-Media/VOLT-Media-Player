import type { ReactNode } from "react";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import type { AuthSnapshot } from "@volt/web-foundation";

afterEach(cleanup);

const useQueryMock = vi.fn();
const mutationMock = vi.fn();
const invalidate = vi.fn();
beforeAll(() => {
  HTMLDialogElement.prototype.showModal ??= function showModal(this: HTMLDialogElement) { this.open = true; };
});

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
  useSession: () => ({ applyBrowserSession: vi.fn() }),
  useHandleGraphqlError: () => {},
}));

vi.mock("../invalidation", () => ({
  useInvalidation: () => ({ invalidate }),
  useReexecuteOnInvalidation: () => {},
}));

vi.mock("@volt/web-ui", async (importOriginal) => ({
  rich: (await importOriginal<typeof import("@volt/web-ui")>()).rich,
  EmptyCatalogState: ({ title, body }: { title: string; body: string }) => (
    <div>
      <h3>{title}</h3>
      <p>{body}</p>
    </div>
  ),
  FullPageMessage: () => null,
  PageSection: ({ title, children }: { title: string; children: ReactNode }) => (
    <section>
      <h1>{title}</h1>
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

const { UsersPage } = await import("./users-page");
const { CombinedError } = await import("urql");

const POLICY = {
  remoteAccessAllowed: true,
  playbackAllowed: true,
  downloadAllowed: true,
  transcodingAllowed: true,
  maxActiveSessions: null,
};

const USERS = [
  { id: "u-owner", username: "owner", displayName: "Owner", disabled: false, role: "ADMIN", isOwner: true, policy: POLICY },
  { id: "u-kid", username: "kid", displayName: "Kid", disabled: false, role: "USER", isOwner: false, policy: POLICY, libraryAccess: { allLibraries: true, libraryIds: [] } },
  { id: "u-ops", username: "ops", displayName: "Ops", disabled: false, role: "OPERATOR", isOwner: false, policy: POLICY },
];

const LIBRARIES = [
  { id: "lib-films", name: "Films", collectionType: "movies" },
  { id: "lib-kids", name: "Cartoons", collectionType: "tvshows" },
];

const AUTH = {
  is_authenticated: true,
  viewer: {
    profile: { id: "u-owner", username: "owner", display_name: "Owner", role: "admin", disabled: false },
    policy: {
      remote_access_allowed: true,
      playback_allowed: true,
      download_allowed: true,
      transcoding_allowed: true,
      max_active_sessions: null,
    },
  },
  access: { global: [], libraries: [], devices: [], sessions: [] },
  session: null,
  access_token: "token",
  access_token_expires_at_ms: null,
} as unknown as AuthSnapshot;

function queryResult(data: unknown) {
  return [{ data, error: undefined, fetching: false }, vi.fn()] as const;
}

beforeEach(() => {
  useQueryMock.mockReset();
  mutationMock.mockReset();
  mutationMock.mockResolvedValue({ data: { setUserRole: { id: "u-kid" } } });
  useQueryMock.mockImplementation((options: { query: string }) => {
    if (options.query.includes("LoadSessions")) {
      return queryResult({ sessions: [] });
    }
    if (options.query.includes("LoadUsers")) {
      return queryResult({ users: USERS });
    }
    return queryResult({ libraryRoots: LIBRARIES });
  });
});

describe("UsersPage roles", () => {
  it("creates a server account with just a username and password", async () => {
    const user = userEvent.setup();
    mutationMock.mockResolvedValue({ data: { createUser: { id: "u-sam" } } });
    render(<UsersPage auth={AUTH} />);
    await user.click(screen.getByRole("button", { name: "+ Add person" }));
    const form = within(screen.getByRole("form", { name: "Add person" }));
    await user.type(form.getByLabelText("Username"), "sam");
    await user.type(form.getByLabelText("Password"), "example-password");
    await user.click(form.getByRole("button", { name: "Create account" }));
    expect(await screen.findByText(/sam can now sign in as sam/)).toBeInTheDocument();
    expect(mutationMock.mock.calls[0][1]).toEqual({
      input: { username: "sam", displayName: "sam", password: "example-password", role: "USER", libraryAccess: { allLibraries: true, libraryIds: [] } },
    });
  });

  it("says why a new account's password was refused, and keeps the form open", async () => {
    const user = userEvent.setup();
    mutationMock.mockResolvedValue({
      error: new CombinedError({ graphQLErrors: [{ message: "server words", extensions: { code: "PASSWORD_TOO_COMMON" } }] }),
    });
    render(<UsersPage auth={AUTH} />);
    await user.click(screen.getByRole("button", { name: "+ Add person" }));
    const form = within(screen.getByRole("form", { name: "Add person" }));
    await user.type(form.getByLabelText("Username"), "sam");
    await user.type(form.getByLabelText("Password"), "password1");
    await user.click(form.getByRole("button", { name: "Create account" }));
    expect(await form.findByRole("alert")).toHaveTextContent("That password is easy to guess. Choose a less common one.");
    expect(form.getByLabelText("Username")).toHaveValue("sam");
  });

  it("says why a new password for someone was refused, and keeps it to correct", async () => {
    const user = userEvent.setup();
    mutationMock.mockResolvedValue({
      error: new CombinedError({ graphQLErrors: [{ message: "server words", extensions: { code: "PASSWORD_TOO_COMMON" } }] }),
    });
    render(<UsersPage auth={AUTH} />);
    await user.click(screen.getByRole("button", { name: "Kid" }));
    const form = within(screen.getByRole("form", { name: "Reset password" }));
    await user.type(form.getByLabelText("New password for kid"), "password1");
    await user.click(form.getByRole("button", { name: "Set password" }));
    expect(await form.findByRole("alert")).toHaveTextContent("That password is easy to guess. Choose a less common one.");
    expect(form.getByLabelText("New password for kid")).toHaveValue("password1");
  });

  it("creates an account that only sees the ticked libraries", async () => {
    const user = userEvent.setup();
    mutationMock.mockResolvedValue({ data: { createUser: { id: "u-sam" } } });
    render(<UsersPage auth={AUTH} />);
    await user.click(screen.getByRole("button", { name: "+ Add person" }));
    const form = within(screen.getByRole("form", { name: "Add person" }));
    await user.type(form.getByLabelText("Username"), "sam");
    await user.type(form.getByLabelText("Password"), "example-password");
    await user.click(form.getByRole("radio", { name: /Only the ones I pick/ }));
    await user.click(form.getByRole("checkbox", { name: /Films/ }));
    await user.click(form.getByRole("button", { name: "Create account" }));
    await waitFor(() => expect(mutationMock).toHaveBeenCalledTimes(1));
    expect(mutationMock.mock.calls[0][1].input.libraryAccess).toEqual({ allLibraries: false, libraryIds: ["lib-kids"] });
  });

  it("changes which libraries someone sees, and only when saved", async () => {
    const user = userEvent.setup();
    mutationMock.mockResolvedValue({ data: { setUserLibraryAccess: { userId: "u-kid" } } });
    render(<UsersPage auth={AUTH} />);
    await user.click(screen.getByRole("button", { name: "Kid" }));
    const panel = within(screen.getByRole("region", { name: "Libraries" }));
    expect(panel.getByRole("button", { name: "Save libraries" })).toBeDisabled();
    await user.click(panel.getByRole("radio", { name: /Only the ones I pick/ }));
    await user.click(panel.getByRole("checkbox", { name: /Films/ }));
    expect(mutationMock).not.toHaveBeenCalled();
    await user.click(panel.getByRole("button", { name: "Save libraries" }));
    expect(mutationMock).toHaveBeenCalledWith(expect.stringContaining("setUserLibraryAccess"),
      { userId: "u-kid", access: { allLibraries: false, libraryIds: ["lib-kids"] } });
  });

  it("points out people who can’t see anything and shares everything in one click", async () => {
    const user = userEvent.setup();
    const users = USERS.map(account => account.id === "u-kid" ? { ...account, libraryAccess: { allLibraries: false, libraryIds: [] } } : account);
    useQueryMock.mockImplementation(({ query }: { query: string }) => queryResult(
      query.includes("LoadSessions") ? { sessions: [] } : query.includes("LoadUsers") ? { users } : { libraryRoots: LIBRARIES }));
    render(<UsersPage auth={AUTH} />);
    expect(screen.getByRole("button", { name: "Kid" })).toHaveTextContent("No libraries");
    await user.click(screen.getByRole("button", { name: "Kid" }));
    await user.click(screen.getByRole("button", { name: "Share all libraries" }));
    expect(mutationMock.mock.calls[0][1]).toEqual({ userId: "u-kid", access: { allLibraries: true, libraryIds: [] } });
  });

  it("deletes someone only after confirming, and never offers it for the owner", async () => {
    const user = userEvent.setup();
    mutationMock.mockResolvedValue({ data: { deleteUser: true } });
    render(<UsersPage auth={AUTH} />);
    expect(screen.queryByRole("button", { name: /^Delete/ })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Kid" }));
    await user.click(screen.getByRole("button", { name: "Delete Kid" }));
    expect(mutationMock).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Delete account" }));
    expect(mutationMock).toHaveBeenCalledWith(expect.stringContaining("deleteUser"), { userId: "u-kid" });
    expect(await screen.findByText("Kid’s account was deleted.")).toBeInTheDocument();
  });

  it("turns off two-step sign-in for someone who is stuck, but never for the owner", async () => {
    mutationMock.mockResolvedValue({ data: { resetAuthenticator: true } });
    useQueryMock.mockImplementation((options: { query: string }) => queryResult(
      options.query.includes("LoadSessions") ? { sessions: [] }
        : options.query.includes("LoadUsers") ? { users: USERS.map(user => ({ ...user, twoStepEnabled: user.id !== "u-ops" })) }
          : { libraryRoots: LIBRARIES }));
    const user = userEvent.setup();
    render(<UsersPage auth={AUTH} />);

    await user.click(screen.getByRole("button", { name: /Owner/ }));
    expect(screen.queryByRole("button", { name: "Turn off two-step sign-in" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Ops/ }));
    expect(screen.getByText(/Off\. Each person can turn it on/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Kid/ }));
    await user.click(screen.getByRole("button", { name: "Turn off two-step sign-in" }));
    expect(mutationMock).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Confirm turn off" }));
    await waitFor(() => expect(mutationMock).toHaveBeenCalledWith(expect.stringContaining("resetAuthenticator"), { userId: "u-kid" }));
  });

  it("clears an existing session limit when Unlimited is selected", async () => {
    const user = userEvent.setup();
    const users = USERS.map((account) => ({
      ...account,
      policy: { ...account.policy, maxActiveSessions: 2 },
    }));
    useQueryMock.mockImplementation((options: { query: string }) => {
      if (options.query.includes("LoadSessions")) return queryResult({ sessions: [] });
      if (options.query.includes("LoadUsers")) return queryResult({ users });
      return queryResult({ user: users[0] });
    });
    render(<UsersPage auth={AUTH} />);

    await user.click(screen.getByRole("button",{name:"Kid"}));
    await user.clear(screen.getByRole("textbox", { name: "Maximum sessions for kid" }));
    await user.tab();

    await waitFor(() => expect(mutationMock).toHaveBeenCalledTimes(1));
    expect(mutationMock.mock.calls[0][0]).toContain("setUserPolicy");
    expect(mutationMock.mock.calls[0][1]).toEqual({
      input: { userId: "u-kid", ...POLICY, maxActiveSessions: null },
    });
  });

  it("offers only User and Admin, and keeps a legacy Operator visible", async () => {
    const user=userEvent.setup();
    render(<UsersPage auth={AUTH} />);

    await user.click(screen.getByRole("button",{name:"Kid"}));
    const kidRole = screen.getByRole("combobox", { name: "Role for kid" });
    expect(within(kidRole).getAllByRole("option").map((option) => option.textContent)).toEqual([
      "User",
      "Admin",
    ]);

    await user.click(screen.getByRole("button",{name:"Ops"}));
    const opsRole = screen.getByRole("combobox", { name: "Role for ops" }) as HTMLSelectElement;
    expect(opsRole.value).toBe("OPERATOR");
    const operator = within(opsRole).getByRole("option", { name: "Operator" }) as HTMLOptionElement;
    expect(operator.disabled).toBe(true);
    expect(within(opsRole).getByRole("option", { name: "Admin" })).toBeEnabled();
  });

  it("shows the owner badge and keeps the owner row read-only", async () => {
    const user=userEvent.setup();
    render(<UsersPage auth={AUTH} />);

    expect(within(screen.getByRole("button", { name: "Owner" })).getAllByText(/Owner/).length).toBeGreaterThan(1);
    expect(screen.queryByRole("combobox", { name: "Role for owner" })).not.toBeInTheDocument();
    expect(screen.getByRole("switch", { name: "Disable owner" })).toBeDisabled();
    await user.click(screen.getByRole("button",{name:"Kid"}));
    expect(screen.getByRole("switch", { name: "Disable kid" })).toBeEnabled();
  });

  it("promotes a user to admin", async () => {
    const user = userEvent.setup();
    render(<UsersPage auth={AUTH} />);

    await user.click(screen.getByRole("button",{name:"Kid"}));
    await user.selectOptions(screen.getByRole("combobox", { name: "Role for kid" }), "ADMIN");
    await waitFor(() => expect(mutationMock).toHaveBeenCalledTimes(1));
    expect(mutationMock.mock.calls[0][0]).toContain("setUserRole");
    expect(mutationMock.mock.calls[0][1]).toEqual({ userId: "u-kid", role: "ADMIN" });
  });

  it("explains the last-admin and owner guards in plain language", async () => {
    const user = userEvent.setup();
    mutationMock.mockResolvedValue({
      error: new CombinedError({
        graphQLErrors: [
          { message: "the last enabled admin cannot be demoted", extensions: { code: "LAST_ADMIN" } },
        ],
      }),
    });
    render(<UsersPage auth={AUTH} />);

    await user.click(screen.getByRole("button",{name:"Kid"}));
    await user.selectOptions(screen.getByRole("combobox", { name: "Role for kid" }), "ADMIN");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "This is the last active admin. Make another account an admin before changing this one.",
    );

    mutationMock.mockResolvedValue({
      error: new CombinedError({
        graphQLErrors: [{ message: "owner", extensions: { code: "OWNER_PROTECTED" } }],
      }),
    });
    await user.click(screen.getByRole("switch", { name: "Disable kid" }));
    await waitFor(() =>
      expect(screen.getByRole("alert")).toHaveTextContent(/The server owner is always an admin/),
    );
  });
});
it("revokes an individual session only after confirmation",async () => {
  const user=userEvent.setup();
  const session={id:"session-tv",userId:"u-kid",deviceId:"tv",device:{name:"Living room TV",platform:"television"},lastSeenAtMs:1000,revoked:false};
  useQueryMock.mockImplementation(({query}) => queryResult(query.includes("LoadSessions") ? {sessions:[session]} : query.includes("LoadUsers") ? {users:USERS} : {user:USERS[0]}));
  render(<UsersPage auth={AUTH}/>);
  await user.click(screen.getByRole("button",{name:"Kid"}));
  await user.click(screen.getByRole("button",{name:"Revoke Living room TV"}));
  expect(mutationMock).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button",{name:"Confirm revoke"}));
  expect(mutationMock).toHaveBeenCalledWith(expect.stringContaining("signOut(sessionId:"),{sessionId:"session-tv"});
});
