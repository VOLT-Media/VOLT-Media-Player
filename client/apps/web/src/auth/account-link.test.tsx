import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { DEFAULT_AUTH } from "@volt/web-foundation";
import type { AuthSnapshot, VoltRuntimeLike } from "../runtime/module";
import { ACCOUNT_LINK_ROUTE, AccountLinkPage } from "./account-link";

type Request = { query: string; variables: Record<string, any> };

const signedIn = (id: string, username: string) => ({
  ...DEFAULT_AUTH,
  is_authenticated: true,
  viewer: { profile: { id, username, display_name: username, role: "user", disabled: false } },
}) as unknown as AuthSnapshot;

const invite = { kind: "INVITE", serverName: "Den", createdBy: "Dana", username: null, expiresAt: "2026-12-29T10:00:00Z" };
const reset = { ...invite, kind: "PASSWORD_RESET", username: "sam" };

let requests: Request[];
let answer: (request: Request) => unknown;

function fakeRuntime() {
  let auth: AuthSnapshot = DEFAULT_AUTH;
  return {
    authSnapshot: () => auth,
    loadServerIdentity: vi.fn(async () => ({ serverIdentity: { id: "srv_1", name: "Den" } })),
    rememberAccount: vi.fn(async () => true),
    refreshBrowserSession: vi.fn(async (id: string) => { auth = signedIn(id, "sam"); return auth; }),
    signInBrowser: vi.fn(async (username: string) => { auth = signedIn("u1", username); return auth; }),
  };
}

function SignIn() {
  const state = useLocation().state as { username?: string; notice?: string } | null;
  return <><h1>Sign in as {state?.username}</h1><p>{state?.notice}</p></>;
}

function open(runtime: ReturnType<typeof fakeRuntime>, hash = "#secret-token") {
  return render(
    <MemoryRouter initialEntries={[`${ACCOUNT_LINK_ROUTE}${hash}`]}>
      <Routes>
        <Route path={ACCOUNT_LINK_ROUTE} element={<AccountLinkPage runtime={runtime as unknown as VoltRuntimeLike} auth={DEFAULT_AUTH} />} />
        <Route path="/player" element={<h1>Home</h1>} />
        <Route path="/player/sign-in" element={<SignIn />} />
      </Routes>
    </MemoryRouter>,
  );
}

async function choosePassword(user: ReturnType<typeof userEvent.setup>, first: string, second: string, password: string) {
  await user.type(await screen.findByLabelText(first), password);
  await user.type(screen.getByLabelText(second), password);
}

describe("invite and reset links", () => {
  beforeEach(() => {
    window.localStorage.clear();
    requests = [];
    vi.stubGlobal("fetch", vi.fn(async (_url: string, init: RequestInit) => {
      const request = JSON.parse(String(init.body)) as Request;
      requests.push(request);
      return new Response(JSON.stringify(answer(request)));
    }));
  });
  afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

  it("turns an invite into a signed-in account", async () => {
    answer = ({ query }) => query.startsWith("query")
      ? { data: { accountLink: invite } }
      : { data: { acceptInviteBrowser: { viewer: { id: "u1" } } } };
    const runtime = fakeRuntime();
    const user = userEvent.setup();
    open(runtime);

    expect(await screen.findByRole("heading", { name: "Dana invited you" })).toBeInTheDocument();
    await user.type(screen.getByLabelText("Display name"), "Sam Lee");
    await user.type(screen.getByLabelText("Username"), "sam");
    await choosePassword(user, "Password", "Confirm password", "a-new-password");
    await user.click(screen.getByRole("button", { name: "Create account" }));

    expect(await screen.findByRole("heading", { name: "Home" })).toBeInTheDocument();
    expect(requests[1]!.variables.input).toMatchObject({ token: "secret-token", username: "sam", displayName: "Sam Lee", password: "a-new-password" });
    expect(runtime.refreshBrowserSession).toHaveBeenCalledWith("u1");
    expect(runtime.rememberAccount).toHaveBeenCalledWith(expect.objectContaining({ serverId: "srv_1", userId: "u1" }));
    expect(window.localStorage.getItem("volt.browser.session_hint")).toBe("1");
  });

  it("keeps the form open when the username is taken", async () => {
    answer = ({ query }) => query.startsWith("query")
      ? { data: { accountLink: invite } }
      : { data: null, errors: [{ message: "taken", extensions: { code: "USERNAME_TAKEN" } }] };
    const user = userEvent.setup();
    open(fakeRuntime());
    await user.type(await screen.findByLabelText("Display name"), "Sam");
    await user.type(screen.getByLabelText("Username"), "owner");
    await choosePassword(user, "Password", "Confirm password", "a-new-password");
    await user.click(screen.getByRole("button", { name: "Create account" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("already taken");
    expect(screen.getByLabelText("Username")).toHaveValue("owner");
  });

  it("retries as a new device when this browser's old approval can't be proven", async () => {
    let tries = 0;
    answer = ({ query }) => {
      if (query.startsWith("query")) return { data: { accountLink: invite } };
      tries += 1;
      return tries === 1
        ? { data: null, errors: [{ message: "no", extensions: { code: "CLIENT_NOT_AUTHORIZED" } }] }
        : { data: { acceptInviteBrowser: { viewer: { id: "u1" } } } };
    };
    const user = userEvent.setup();
    open(fakeRuntime());
    await user.type(await screen.findByLabelText("Display name"), "Sam");
    await user.type(screen.getByLabelText("Username"), "sam");
    await choosePassword(user, "Password", "Confirm password", "a-new-password");
    await user.click(screen.getByRole("button", { name: "Create account" }));
    expect(await screen.findByRole("heading", { name: "Home" })).toBeInTheDocument();
    const ids = requests.slice(1).map(request => request.variables.input.device.clientDeviceId);
    expect(new Set(ids).size).toBe(2);
  });

  it("resets a password and signs in", async () => {
    answer = ({ query }) => query.startsWith("query") ? { data: { accountLink: reset } } : { data: { resetPasswordWithLink: "sam" } };
    const runtime = fakeRuntime();
    const user = userEvent.setup();
    open(runtime);
    expect(await screen.findByText("@sam")).toBeInTheDocument();
    await user.type(screen.getByLabelText("New password"), "a-new-password");
    await user.type(screen.getByLabelText("Confirm new password"), "something-else");
    await user.click(screen.getByRole("button", { name: "Save password and sign in" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("do not match");
    expect(requests).toHaveLength(1);
    await user.clear(screen.getByLabelText("Confirm new password"));
    await user.type(screen.getByLabelText("Confirm new password"), "a-new-password");
    await user.click(screen.getByRole("button", { name: "Save password and sign in" }));
    expect(await screen.findByRole("heading", { name: "Home" })).toBeInTheDocument();
    expect(runtime.signInBrowser).toHaveBeenCalledWith("sam", "a-new-password", expect.anything());
  });

  it("falls back to the sign-in form when a PIN or code is still needed", async () => {
    answer = ({ query }) => query.startsWith("query") ? { data: { accountLink: reset } } : { data: { resetPasswordWithLink: "sam" } };
    const runtime = fakeRuntime();
    runtime.signInBrowser.mockRejectedValueOnce(new Error("Enter your PIN"));
    const user = userEvent.setup();
    open(runtime);
    await choosePassword(user, "New password", "Confirm new password", "a-new-password");
    await user.click(screen.getByRole("button", { name: "Save password and sign in" }));
    expect(await screen.findByRole("heading", { name: "Sign in as sam" })).toBeInTheDocument();
    expect(screen.getByText(/Your password was changed/)).toBeInTheDocument();
  });

  it.each(["", "#old-token"])("explains a link that no longer works (%s)", async (hash) => {
    answer = () => ({ data: { accountLink: null } });
    open(fakeRuntime(), hash);
    expect(await screen.findByRole("heading", { name: "This link doesn't work" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Go to sign in" })).toBeInTheDocument();
  });
});
