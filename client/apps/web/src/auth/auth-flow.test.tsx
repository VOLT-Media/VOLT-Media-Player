import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useEffect, useState } from "react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { DEFAULT_AUTH } from "@volt/web-foundation";
import type { AuthSnapshot, VoltRuntimeLike } from "../runtime/module";
import { AuthFlow } from "./auth-flow";
import type { SavedAccount, ServerHandshake } from "./session";

function authFor(userId: string, username: string, displayName: string): AuthSnapshot {
  return {
    ...DEFAULT_AUTH,
    is_authenticated: true,
    viewer: {
      profile: { id: userId, username, display_name: displayName, role: "user", disabled: false },
      policy: {
        remote_access_allowed: true,
        playback_allowed: true,
        download_allowed: true,
        transcoding_allowed: true,
        max_active_sessions: null,
      },
    },
    session: { id: `session-${userId}` } as AuthSnapshot["session"],
    access_token: "access",
  } as AuthSnapshot;
}

/** Answers account calls made outside the runtime and records what they asked for. */
function stubAccountRequests(succeed: boolean): unknown[] {
  const requests: unknown[] = [];
  vi.stubGlobal("fetch", vi.fn(async (_url: string, init: RequestInit) => {
    requests.push(JSON.parse(String(init.body)).variables);
    return new Response(JSON.stringify(succeed ? { data: { signOutSavedAccount: true } } : { errors: [{ message: "unavailable" }] }));
  }));
  return requests;
}

/** Just the auth surface the flow touches. */
class FakeAuthRuntime {
  auth: AuthSnapshot = DEFAULT_AUTH;
  handshakeValue: ServerHandshake = {
    product: "volt",
    protocol: 1,
    clientAuthorization: "approved",
    ownerSetupRequired: false,
    serverId: "srv_1",
    serverName: "Den",
  };
  accountCreationAllowed = false;
  accounts: SavedAccount[] = [];
  listeners = new Set<(auth: AuthSnapshot) => void>();

  handshake = vi.fn(async (_clientDeviceId?: string | null) => this.handshakeValue);
  loadServerIdentity = vi.fn(async () => ({
    serverIdentity: {
      id: "srv_1",
      name: "Den",
      version: "0.4.0",
      ownerSetupRequired: this.handshakeValue.ownerSetupRequired === true,
      accountCreationAllowed: this.accountCreationAllowed,
    },
  }));
  onServerComputer = true;
  loadOwnerBootstrapStatus = vi.fn(async () => ({
    ownerBootstrapStatus: { allowed: this.onServerComputer && this.handshakeValue.ownerSetupRequired === true },
  }));
  requestClientAuthorization = vi.fn(async () => ({
    state: "PENDING",
    pairingCode: "K7P-4QX",
    pollAfterSeconds: 3,
    nextPollDelayMs: 5,
  }));
  clientAuthorizationStatus = vi.fn(async (): Promise<unknown> => ({
    state: "PENDING",
    pairingCode: "K7P-4QX",
    pollAfterSeconds: 3,
    nextPollDelayMs: 5,
  }));
  savedAccounts = vi.fn(async (serverId: string) =>
    this.accounts.filter((account) => account.serverId === serverId),
  );
  rememberAccount = vi.fn(async (_account: unknown) => true);
  signOutSavedAccount = vi.fn(async (_serverId: string, userId: string) => {
    this.accounts = this.accounts.map((account) =>
      account.userId === userId ? { ...account, signedIn: false } : account,
    );
    return true;
  });
  removeSavedAccount = vi.fn(async (_serverId: string, userId: string) => {
    this.accounts = this.accounts.filter((account) => account.userId !== userId);
    return true;
  });
  signInBrowser = vi.fn(async (username: string) => this.setAuth(authFor(`id-${username}`, username, username)));
  bootstrapOwnerBrowser = vi.fn(async (username: string, displayName: string) =>
    this.setAuth(authFor("owner-id", username, displayName)),
  );
  createAccountBrowser = vi.fn(async (username: string, displayName: string) =>
    this.setAuth(authFor(`id-${username}`, username, displayName)),
  );
  refreshBrowserSession = vi.fn(async (userId?: string | null) => {
    const account = this.accounts.find((candidate) => candidate.userId === userId);
    if (!account) throw new Error("browser refresh cookie is missing");
    return this.setAuth(authFor(account.userId, account.username, account.displayName));
  });
  lockProfile = vi.fn(async () => { this.setAuth(DEFAULT_AUTH); return true; });
  signOutBrowser = vi.fn(async () => {
    this.setAuth(DEFAULT_AUTH);
    return true;
  });

  authSnapshot = () => this.auth;

  setAuth(auth: AuthSnapshot): AuthSnapshot {
    this.auth = auth;
    for (const listener of this.listeners) listener(auth);
    return auth;
  }
}

function Harness({ runtime }: { runtime: FakeAuthRuntime }) {
  const [auth, setAuth] = useState(runtime.auth);
  useEffect(() => {
    runtime.listeners.add(setAuth);
    return () => {
      runtime.listeners.delete(setAuth);
    };
  }, [runtime]);
  return (
    <Routes>
      <Route
        path="/player/sign-in"
        element={<AuthFlow runtime={runtime as unknown as VoltRuntimeLike} auth={auth} />}
      />
      <Route path="/player" element={<h1>Home for {auth.viewer?.profile.display_name}</h1>} />
    </Routes>
  );
}

function renderFlow(runtime: FakeAuthRuntime, state?: unknown) {
  return render(
    <MemoryRouter initialEntries={[{ pathname: "/player/sign-in", state }]}>
      <Harness runtime={runtime} />
    </MemoryRouter>,
  );
}

function account(userId: string, displayName: string, signedIn = true): SavedAccount {
  return {
    serverId: "srv_1",
    userId,
    username: displayName.toLowerCase(),
    displayName,
    avatarUrl: null,
    lastUsedAtMs: Date.now() - 2 * 86_400_000,
    signedIn,
  };
}

describe("browser auth flow", () => {
  beforeEach(() => {
    window.localStorage.clear();
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    cleanup();
    vi.restoreAllMocks();
  });

  it("finishes signing in when the active account hint cannot be saved", async () => {
    const runtime = new FakeAuthRuntime();
    const store = Storage.prototype.setItem;
    const setItem = vi.spyOn(Storage.prototype, "setItem").mockImplementation(function (this: Storage, key, value) {
      if (key === "volt.browser.active_account") throw new DOMException("Storage quota exceeded", "QuotaExceededError");
      store.call(this, key, value);
    });
    const user = userEvent.setup();
    renderFlow(runtime);
    await user.type(await screen.findByLabelText("Username"), "alex");
    await user.type(screen.getByLabelText("Password"), "fixture-password");
    await user.click(screen.getByRole("button", { name: "Sign in" }));
    expect(await screen.findByRole("heading", { name: "Home for alex" })).toBeInTheDocument();
    expect(setItem).toHaveBeenCalledWith("volt.browser.active_account", expect.any(String));
  });

  it("finishes signing out when the active account hint cannot be removed", async () => {
    window.localStorage.setItem("volt.browser.active_account", JSON.stringify({ serverId: "srv_1", userId: "u1" }));
    const removeItem = vi.spyOn(Storage.prototype, "removeItem").mockImplementation(() => {
      throw new DOMException("Storage denied", "SecurityError");
    });
    stubAccountRequests(true);
    const runtime = new FakeAuthRuntime();
    runtime.accounts = [account("u1", "Alex")];
    const user = userEvent.setup();
    renderFlow(runtime);
    await user.click(await screen.findByRole("button", { name: "Options for Alex" }));
    await user.click(within(screen.getByRole("menu")).getByRole("menuitem", { name: "Sign out" }));
    expect(await screen.findByText("Signed out")).toBeInTheDocument();
    expect(removeItem).toHaveBeenCalledWith("volt.browser.active_account");
  });

  it("accepts a recovery code separately from the account PIN", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.signInBrowser.mockRejectedValueOnce(new Error("Enter an authenticator or recovery code."));
    const user = userEvent.setup();
    renderFlow(runtime);
    await user.type(await screen.findByLabelText("Username"), "alex");
    await user.type(screen.getByLabelText("Password"), "fixture-password");
    await user.click(screen.getByRole("button", {name:"Sign in"}));
    await user.type(await screen.findByLabelText("Authenticator or recovery code"), "TEST-RECOVERY");
    await user.click(screen.getByRole("button", {name:"Sign in"}));
    expect(runtime.signInBrowser).toHaveBeenLastCalledWith("alex","fixture-password",expect.anything(),undefined,"TEST-RECOVERY");
  });
  it("replaces a temporary password before retrying sign-in with the new credentials", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.signInBrowser.mockRejectedValueOnce(new Error("Change your temporary password to continue."));
    const request=vi.spyOn(globalThis,"fetch").mockImplementation(async()=>new Response(JSON.stringify({data:{completeRequiredPasswordChange:true}})));
    try {
      const user=userEvent.setup();
      renderFlow(runtime);
      await user.type(await screen.findByLabelText("Username"),"alex");
      await user.type(screen.getByLabelText("Password"),"fixture-password");
      await user.click(screen.getByRole("button",{name:"Sign in"}));
      request.mockImplementationOnce(async()=>new Response(JSON.stringify({data:null,errors:[{message:"server words",extensions:{code:"PASSWORD_TOO_COMMON"}}]})));
      await user.type(await screen.findByLabelText("New password"),"password1");
      await user.type(screen.getByLabelText("Confirm new password"),"password1");
      await user.click(screen.getByRole("button",{name:"Change password"}));
      expect(await screen.findByRole("alert")).toHaveTextContent("That password is easy to guess. Choose a less common one.");
      await user.clear(screen.getByLabelText("New password"));
      await user.clear(screen.getByLabelText("Confirm new password"));
      await user.type(screen.getByLabelText("New password"),"new-fixture-password");
      await user.type(screen.getByLabelText("Confirm new password"),"new-fixture-password");
      await user.click(screen.getByRole("button",{name:"Change password"}));
      expect(request).toHaveBeenCalled();
      expect(runtime.signInBrowser).toHaveBeenLastCalledWith("alex","new-fixture-password",expect.anything(),undefined);
    } finally {request.mockRestore();}
  });

  it("requests approval, shows the pairing code and continues once approved", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.handshakeValue = { ...runtime.handshakeValue, clientAuthorization: "required", ownerSetupRequired: null };
    let polls = 0;
    runtime.clientAuthorizationStatus = vi.fn(async () => {
      polls += 1;
      if (polls < 2) return { state: "PENDING", pairingCode: "K7P-4QX", pollAfterSeconds: 3, nextPollDelayMs: 5 };
      runtime.handshakeValue = { ...runtime.handshakeValue, clientAuthorization: "approved", ownerSetupRequired: false };
      return { state: "APPROVED", pollAfterSeconds: 3, nextPollDelayMs: 5 };
    });

    renderFlow(runtime);

    expect(await screen.findByRole("heading", { name: "Waiting for approval" })).toBeInTheDocument();
    expect(screen.getByLabelText("Pairing code K7P-4QX")).toBeInTheDocument();
    expect(screen.getByText("volt clients approve K7P-4QX", { exact: false })).toBeInTheDocument();
    expect(runtime.handshake).toHaveBeenCalledWith(expect.stringMatching(/^volt-web-/));
    expect(runtime.requestClientAuthorization).toHaveBeenCalledWith(
      expect.objectContaining({ clientDeviceId: expect.stringMatching(/^volt-web-/), platform: "web" }),
    );

    expect(await screen.findByRole("heading", { name: "Sign in" })).toBeInTheDocument();
    expect(runtime.clientAuthorizationStatus).toHaveBeenCalledTimes(2);
  });

  it("stops polling on cancel and resumes on check again", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.handshakeValue = { ...runtime.handshakeValue, clientAuthorization: "pending", ownerSetupRequired: null };
    const user = userEvent.setup();

    renderFlow(runtime);
    await screen.findByRole("heading", { name: "Waiting for approval" });
    // Reloading proves ownership with the cookie before showing the same code.
    expect(runtime.requestClientAuthorization).toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByText("Stopped checking for approval.")).toBeInTheDocument();
    const calls = runtime.clientAuthorizationStatus.mock.calls.length;
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 30));
    });
    expect(runtime.clientAuthorizationStatus.mock.calls.length).toBe(calls);

    await user.click(screen.getByRole("button", { name: "Check again" }));
    await waitFor(() => expect(runtime.clientAuthorizationStatus.mock.calls.length).toBeGreaterThan(calls));
  });

  it("shows denied devices and lets them ask again", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.handshakeValue = { ...runtime.handshakeValue, clientAuthorization: "denied", ownerSetupRequired: null };
    const user = userEvent.setup();

    renderFlow(runtime);
    expect(await screen.findByRole("heading", { name: "Access denied" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Request access again" }));
    expect(await screen.findByRole("heading", { name: "Waiting for approval" })).toBeInTheDocument();
    expect(runtime.requestClientAuthorization).toHaveBeenCalledTimes(1);
  });

  it("sends other devices to the server computer for first-time setup", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.handshakeValue = { ...runtime.handshakeValue, ownerSetupRequired: true };
    runtime.onServerComputer = false;
    const user = userEvent.setup();

    renderFlow(runtime);
    expect(await screen.findByRole("heading", { name: "Finish setup on the server" })).toBeInTheDocument();
    expect(screen.queryByLabelText("Username")).not.toBeInTheDocument();
    runtime.handshakeValue = { ...runtime.handshakeValue, ownerSetupRequired: false };
    await user.click(screen.getByRole("button", { name: "I've done that" }));
    expect(await screen.findByRole("heading", { name: "Sign in" })).toBeInTheDocument();
  });

  it("does not wait for approval on a server that has nobody to approve it", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.handshakeValue = { ...runtime.handshakeValue, clientAuthorization: "required", ownerSetupRequired: true };
    renderFlow(runtime);
    expect(await screen.findByRole("heading", { name: "Finish setup on the server" })).toBeInTheDocument();
  });

  it("stays signed in after switching when the page is rebuilt for the new account", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.accounts = [account("a", "Sam"), account("b", "Lee")];
    runtime.auth = authFor("a", "sam", "Sam");
    // The app remounts everything under the signed-in account's id.
    function Keyed() {
      const [auth, setAuth] = useState(runtime.auth);
      useEffect(() => { runtime.listeners.add(setAuth); return () => { runtime.listeners.delete(setAuth); }; }, []);
      return <Routes key={auth.is_authenticated ? auth.viewer?.profile.id : "signed-out"}>
        <Route path="/player/sign-in" element={<AuthFlow runtime={runtime as unknown as VoltRuntimeLike} auth={auth} />} />
        <Route path="/player" element={<h1>Home for {auth.viewer?.profile.display_name}</h1>} />
      </Routes>;
    }
    runtime.lockProfile.mockImplementation(async () => { await Promise.resolve(); runtime.setAuth(DEFAULT_AUTH); return true; });
    // Saving the account to this browser takes longer than the rebuild.
    runtime.rememberAccount.mockImplementation(() => new Promise(resolve => setTimeout(() => resolve(true), 30)));
    const user = userEvent.setup();
    render(<MemoryRouter initialEntries={[{ pathname: "/player/sign-in", state: { switchAccount: true } }]}><Keyed /></MemoryRouter>);
    await user.click(await screen.findByRole("button", { name: "Continue as Lee" }));
    expect(await screen.findByRole("heading", { name: "Home for Lee" })).toBeInTheDocument();
    await act(() => new Promise(resolve => setTimeout(resolve, 60)));
    expect(screen.getByRole("heading", { name: "Home for Lee" })).toBeInTheDocument();
    expect(runtime.lockProfile).toHaveBeenCalledTimes(1);
  });

  it("explains how to recover a forgotten password", async () => {
    const user = userEvent.setup();
    renderFlow(new FakeAuthRuntime());
    const help = await screen.findByRole("button", { name: "Forgot your password?" });
    expect(screen.queryByText(/password reset link/)).not.toBeVisible();
    await user.click(help);
    expect(screen.getByText(/password reset link/)).toBeVisible();
  });

  it("shows and hides the password being typed", async () => {
    const user = userEvent.setup();
    renderFlow(new FakeAuthRuntime());
    const field = await screen.findByLabelText("Password");
    expect(field).toHaveAttribute("type", "password");
    await user.click(screen.getByRole("button", { name: "Show what you typed" }));
    expect(field).toHaveAttribute("type", "text");
    await user.click(screen.getByRole("button", { name: "Hide what you typed" }));
    expect(field).toHaveAttribute("type", "password");
  });

  it("opens an account's menu for the keyboard and closes it with Escape", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.accounts = [account("a", "Sam")];
    const user = userEvent.setup();
    renderFlow(runtime);
    const button = await screen.findByRole("button", { name: "Options for Sam" });
    await user.click(button);
    expect(screen.getByRole("menuitem", { name: "Sign out" })).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(screen.getByRole("menuitem", { name: "Remove from this device" })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(button).toHaveFocus();
  });

  it("creates the owner with validation and remembers the account", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.handshakeValue = { ...runtime.handshakeValue, ownerSetupRequired: true };
    const user = userEvent.setup();

    renderFlow(runtime);
    expect(await screen.findByRole("heading", { name: "Create the owner account" })).toBeInTheDocument();
    await user.type(screen.getByLabelText("Display name"), "Alex Owner");
    await user.type(screen.getByLabelText("Username"), "alex");
    await user.type(screen.getByLabelText(/^Password$/), "short");
    expect(screen.getByText("At least 8 characters")).toBeInTheDocument();
    await user.type(screen.getByLabelText("Confirm password"), "short");
    await user.click(screen.getByRole("button", { name: "Create owner" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("at least 8 characters");
    expect(runtime.bootstrapOwnerBrowser).not.toHaveBeenCalled();

    await user.clear(screen.getByLabelText(/^Password$/));
    await user.type(screen.getByLabelText(/^Password$/), "correct-Horse-9");
    await user.clear(screen.getByLabelText("Confirm password"));
    await user.type(screen.getByLabelText("Confirm password"), "correct-Horse-9");
    await user.click(screen.getByRole("button", { name: "Create owner" }));

    expect(await screen.findByRole("heading", { name: "Welcome, Alex Owner" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Set up your server" })).toHaveAttribute("href", "/admin/setup");
    await user.click(screen.getByRole("button", { name: "I'll do this later" }));
    expect(await screen.findByRole("heading", { name: "Home for Alex Owner" })).toBeInTheDocument();
    expect(runtime.bootstrapOwnerBrowser).toHaveBeenCalledWith(
      "alex",
      "Alex Owner",
      "correct-Horse-9",
      expect.objectContaining({ platform: "web" }),
    );
    expect(runtime.rememberAccount).toHaveBeenCalledWith(
      expect.objectContaining({ serverId: "srv_1", userId: "owner-id", username: "alex", signedIn: true }),
    );
    expect(JSON.parse(window.localStorage.getItem("volt.browser.active_account")!)).toEqual({
      serverId: "srv_1",
      userId: "owner-id",
    });
  });

  it("resumes a saved account without a password", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.accounts = [account("u1", "Alex"), account("u2", "Blair")];
    const user = userEvent.setup();

    renderFlow(runtime);
    expect(await screen.findByRole("heading", { name: "Who's watching?" })).toBeInTheDocument();
    expect(screen.getAllByText("Used 2 days ago")).toHaveLength(2);
    await user.click(screen.getByRole("button", { name: "Continue as Blair" }));

    expect(await screen.findByRole("heading", { name: "Home for Blair" })).toBeInTheDocument();
    expect(runtime.refreshBrowserSession).toHaveBeenCalledWith("u2");
  });

  it("keeps the account available to retry after a connection failure", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.accounts = [account("u1", "Alex")];
    runtime.refreshBrowserSession.mockRejectedValueOnce(new TypeError("Failed to fetch"));
    const user = userEvent.setup();
    renderFlow(runtime);
    const tile = await screen.findByRole("button", { name: "Continue as Alex" });
    await user.click(tile);
    expect(await screen.findByRole("alert")).toHaveTextContent("Failed to fetch");
    expect(runtime.signOutSavedAccount).not.toHaveBeenCalled();
    await user.click(tile);
    expect(await screen.findByRole("heading", { name: "Home for Alex" })).toBeInTheDocument();
  });

  it("asks for the password with the username filled in when a session has ended", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.accounts = [account("u1", "Alex")];
    runtime.refreshBrowserSession = vi.fn(async () => {
      throw new Error("refresh token expired");
    });
    const user = userEvent.setup();

    renderFlow(runtime);
    await user.click(await screen.findByRole("button", { name: "Continue as Alex" }));

    expect(await screen.findByRole("heading", { name: "Welcome back" })).toBeInTheDocument();
    expect(screen.getByText(/Alex's session has ended/)).toBeInTheDocument();
    expect(screen.getByLabelText("Username")).toHaveValue("alex");
    expect(runtime.signOutSavedAccount).toHaveBeenCalledWith("srv_1", "u1");

    await user.type(screen.getByLabelText("Password"), "secret-password");
    await user.click(screen.getByRole("button", { name: "Sign in" }));
    expect(await screen.findByRole("heading", { name: "Home for alex" })).toBeInTheDocument();
    expect(runtime.signInBrowser).toHaveBeenCalledWith("alex", "secret-password", expect.anything(), undefined);
  });

  it("signs out an account locked with a PIN without switching to it", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.accounts = [account("u1", "Alex"), account("u2", "Blair")];
    runtime.refreshBrowserSession = vi.fn(async () => { throw new Error("Enter your account PIN to continue."); });
    const requests = stubAccountRequests(false);
    const user = userEvent.setup();

    renderFlow(runtime);
    const signOut = async () => {
      await user.click(await screen.findByRole("button", { name: "Options for Alex" }));
      await user.click(within(screen.getByRole("menu")).getByRole("menuitem", { name: "Sign out" }));
    };
    await signOut();
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't sign Alex out on the server.");
    expect(runtime.signOutSavedAccount).not.toHaveBeenCalled();

    stubAccountRequests(true);
    await signOut();
    await waitFor(() => expect(runtime.signOutSavedAccount).toHaveBeenCalledWith("srv_1", "u1"));
    expect(requests).toEqual([{ userId: "u1" }]);
    expect(runtime.refreshBrowserSession).not.toHaveBeenCalled();
  });

  it("signs out or removes a tile from its menu", async () => {
    const runtime = new FakeAuthRuntime();
    const requests = stubAccountRequests(true);
    runtime.accounts = [account("u1", "Alex"), account("u2", "Blair", false)];
    const user = userEvent.setup();

    renderFlow(runtime);
    await user.click(await screen.findByRole("button", { name: "Options for Alex" }));
    await user.click(within(screen.getByRole("menu")).getByRole("menuitem", { name: "Sign out" }));
    await waitFor(() => expect(runtime.signOutSavedAccount).toHaveBeenCalledWith("srv_1", "u1"));
    // The server session is ended too, not just the local tile.
    expect(requests).toEqual([{ userId: "u1" }]);
    expect(await screen.findAllByText("Signed out")).toHaveLength(2);

    await user.click(screen.getByRole("button", { name: "Options for Blair" }));
    expect(within(screen.getByRole("menu")).queryByRole("menuitem", { name: "Sign out" })).toBeNull();
    await user.click(within(screen.getByRole("menu")).getByRole("menuitem", { name: "Remove from this device" }));
    await waitFor(() => expect(runtime.removeSavedAccount).toHaveBeenCalledWith("srv_1", "u2"));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Continue as Blair" })).toBeNull());
  });

  it("offers account creation only when the server allows it", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.accounts = [account("u1", "Alex")];
    const user = userEvent.setup();

    renderFlow(runtime);
    await screen.findByRole("heading", { name: "Who's watching?" });
    expect(screen.queryByRole("button", { name: /Create account/ })).toBeNull();
    cleanup();

    runtime.accountCreationAllowed = true;
    renderFlow(runtime);
    await user.click(await screen.findByRole("button", { name: /Create account/ }));
    expect(await screen.findByRole("heading", { name: "Create account" })).toBeInTheDocument();
    await user.type(screen.getByLabelText("Display name"), "Casey");
    await user.type(screen.getByLabelText("Username"), "casey");
    await user.type(screen.getByLabelText(/^Password$/), "long-enough-pw");
    await user.type(screen.getByLabelText("Confirm password"), "long-enough-pw");
    await user.click(screen.getByRole("button", { name: "Create account" }));

    expect(await screen.findByRole("heading", { name: "Home for Casey" })).toBeInTheDocument();
    expect(runtime.createAccountBrowser).toHaveBeenCalledWith(
      "casey",
      "Casey",
      "long-enough-pw",
      expect.objectContaining({ platform: "web" }),
    );
  });

  it("switches accounts from the shell without signing the current one out", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.accounts = [account("u1", "Alex"), account("u2", "Blair")];
    runtime.auth = authFor("u1", "alex", "Alex");
    const user = userEvent.setup();

    renderFlow(runtime, { switchAccount: true, from: "/player" });
    expect(await screen.findByRole("heading", { name: "Who's watching?" })).toBeInTheDocument();
    expect(runtime.lockProfile).toHaveBeenCalledOnce();
    expect(screen.queryByText("Current")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Continue as Blair" }));

    expect(await screen.findByRole("heading", { name: "Home for Blair" })).toBeInTheDocument();
    expect(runtime.signOutBrowser).not.toHaveBeenCalled();
    expect(runtime.refreshBrowserSession).toHaveBeenCalledWith("u2");
  });

  it("treats servers without a handshake as already approved", async () => {
    const runtime = new FakeAuthRuntime();
    runtime.handshake = vi.fn(async () => {
      throw new Error("Not a VOLT server: http://localhost (HTTP 404)");
    });
    runtime.loadServerIdentity = vi.fn(async () => {
      throw new Error("unknown field serverIdentity");
    });
    runtime.loadOwnerBootstrapStatus = vi.fn(async () => ({ ownerBootstrapStatus: { allowed: true } }));

    renderFlow(runtime);
    expect(await screen.findByRole("heading", { name: "Create the owner account" })).toBeInTheDocument();
  });
  it("keeps a saved session and asks for a PIN before unlocking", async () => {
    const runtime = new FakeAuthRuntime(); runtime.accounts = [account("u1", "Alex")];
    runtime.refreshBrowserSession = vi.fn(async (id?: string | null, pin?: string) => {
      if (pin !== "2468") throw new Error(pin ? "That PIN is incorrect. Please try again." : "Enter your account PIN to continue.");
      return runtime.setAuth(authFor("u1", "alex", "Alex"));
    });
    const user = userEvent.setup(); renderFlow(runtime);
    await user.click(await screen.findByRole("button", { name: "Continue as Alex" }));
    expect(await screen.findByRole("heading", { name: "Unlock Alex" })).toBeInTheDocument();
    expect(runtime.signOutSavedAccount).not.toHaveBeenCalled();
    await user.type(screen.getByLabelText("Account PIN"), "0000");
    await user.click(screen.getByRole("button", { name: "Unlock account" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("incorrect");
    await user.clear(screen.getByLabelText("Account PIN"));
    await user.type(screen.getByLabelText("Account PIN"), "2468");
    await user.click(screen.getByRole("button", { name: "Unlock account" }));
    expect(await screen.findByRole("heading", { name: "Home for Alex" })).toBeInTheDocument();
    expect(runtime.refreshBrowserSession).toHaveBeenLastCalledWith("u1", "2468");
  });

});
