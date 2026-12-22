import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { DEFAULT_AUTH, SINGLE_SIGN_ON_ROUTE, readSingleSignOnTrip, rememberSingleSignOnTrip } from "@volt/web-foundation";
import { SingleSignOnButton } from "@volt/web-ui";
import type { AuthSnapshot, VoltRuntimeLike } from "../runtime/module";
import { accountRequest } from "./account-request";
import { SingleSignOnPage, SingleSignOnSettings, singleSignOnAppHelp, type MySingleSignOn } from "./single-sign-on";

type Request = { query: string; variables: Record<string, any> };
type Answer = { data?: unknown; errors?: Array<{ message: string; extensions?: { code: string } }> };

const signedIn = {
  ...DEFAULT_AUTH, is_authenticated: true, access_token: "token",
  viewer: { profile: { id: "u1", username: "sam", display_name: "Sam", role: "user", disabled: false } },
} as unknown as AuthSnapshot;
const refuse = (code: string, message = code): Answer => ({ errors: [{ message, extensions: { code } }] });

let requests: Request[];
let answers: Answer[];
const go = vi.fn();

function fakeRuntime() {
  let auth: AuthSnapshot = DEFAULT_AUTH;
  return {
    authSnapshot: () => auth,
    loadServerIdentity: vi.fn(async () => ({ serverIdentity: { id: "srv_1", name: "Den" } })),
    rememberAccount: vi.fn(async () => true),
    refreshBrowserSession: vi.fn(async () => { auth = signedIn; return auth; }),
  };
}

function Address() {
  const { pathname, search } = useLocation();
  return <p>at {pathname}{search}</p>;
}

function comeBack(search: string, auth: AuthSnapshot = DEFAULT_AUTH, runtime = fakeRuntime()) {
  render(<StrictMode><MemoryRouter initialEntries={[`${SINGLE_SIGN_ON_ROUTE}${search}`]}>
    <Address />
    <Routes>
      <Route path={SINGLE_SIGN_ON_ROUTE} element={<SingleSignOnPage runtime={runtime as unknown as VoltRuntimeLike} auth={auth} />} />
      <Route path="*" element={<h1>Somewhere else</h1>} />
    </Routes>
  </MemoryRouter></StrictMode>);
  return runtime;
}

beforeEach(() => {
  window.localStorage.clear();
  window.sessionStorage.clear();
  requests = [];
  answers = [];
  go.mockReset();
  vi.stubGlobal("location", { origin: "https://volt.example.com", host: "volt.example.com", pathname: "/player/sign-in", assign: go });
  vi.stubGlobal("fetch", vi.fn(async (_url: string, init: RequestInit) => {
    requests.push(JSON.parse(String(init.body)) as Request);
    return new Response(JSON.stringify(answers.shift() ?? { data: null }));
  }));
});
afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.useRealTimers(); delete (window as { VoltNativeVideo?: unknown }).VoltNativeVideo; });

describe("the way back from the provider", () => {
  it("signs in once, cleans the address and opens the page they wanted", async () => {
    rememberSingleSignOnTrip({ name: "Authentik", returnTo: "/player/films", connecting: false });
    answers = [{ data: { finishSingleSignOn: { userId: "u1" } } }];
    const runtime = comeBack("?code=abc&state=xyz&iss=https%3A%2F%2Fauth.example.com");
    expect(screen.getByText(`at ${SINGLE_SIGN_ON_ROUTE}`)).toBeInTheDocument();
    expect(await screen.findByText("at /player/films")).toBeInTheDocument();
    expect(requests).toHaveLength(1);
    expect(requests[0]!.variables.input).toMatchObject({ code: "abc", state: "xyz", issuer: "https://auth.example.com" });
    expect(runtime.refreshBrowserSession).toHaveBeenCalledWith("u1");
    expect(readSingleSignOnTrip()).toBeNull();
  });

  it("asks for the PIN and then the code, without another trip", async () => {
    rememberSingleSignOnTrip({ name: "Authentik", returnTo: "/player", connecting: false });
    answers = [refuse("PIN_REQUIRED"), refuse("INCORRECT_PIN", "That PIN is incorrect."), refuse("TWO_FACTOR_REQUIRED"), { data: { finishSingleSignOn: { userId: "u1" } } }];
    comeBack("?code=abc&state=xyz");
    await userEvent.type(await screen.findByLabelText("Account PIN"), "1111{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent("That PIN is incorrect.");
    await userEvent.type(screen.getByLabelText("Account PIN"), "2468{Enter}");
    await userEvent.type(await screen.findByLabelText("Authenticator or recovery code"), "123456{Enter}");
    expect(await screen.findByText("at /player")).toBeInTheDocument();
    expect(requests.at(-1)!.variables.input).toMatchObject({ state: "xyz", pin: "2468", twoFactorCode: "123456" });
  });

  it("explains a refusal and never shows words from the address", async () => {
    comeBack("?error=Call%20this%20number&error_description=evil");
    expect(screen.getByRole("alert")).toHaveTextContent("Signing in with your account didn't work. Try again");
    cleanup();
    rememberSingleSignOnTrip({ name: "Authentik", returnTo: "/admin/users", connecting: false });
    comeBack("?error=access_denied");
    expect(screen.getByRole("alert")).toHaveTextContent("Signing in with Authentik was cancelled");
    expect(screen.getByRole("link", { name: "Back to sign in" })).toHaveAttribute("href", "/admin/users");
    expect(requests).toHaveLength(0);
  });

  it("only goes to Volt's own pages afterwards", () => {
    rememberSingleSignOnTrip({ name: "Authentik", returnTo: "https://evil.example.com", connecting: false });
    expect(readSingleSignOnTrip()?.returnTo).toBe("/player");
    rememberSingleSignOnTrip({ name: "Authentik", returnTo: "/playerevil.example.com", connecting: false });
    expect(readSingleSignOnTrip()?.returnTo).toBe("/player");
  });

  it("goes back to settings when an account was connected, and says why when it wasn't", async () => {
    rememberSingleSignOnTrip({ name: "Authentik", returnTo: "/player/settings", connecting: true });
    answers = [{ data: { finishSingleSignOn: { userId: null } } }];
    const runtime = comeBack("?code=abc&state=xyz", signedIn);
    expect(await screen.findByText("at /player/settings")).toBeInTheDocument();
    expect(runtime.refreshBrowserSession).not.toHaveBeenCalled();
    cleanup();
    rememberSingleSignOnTrip({ name: "Authentik", returnTo: "/player/settings", connecting: true });
    answers = [refuse("SINGLE_SIGN_ON_CONFLICT", "Already connected to another account.")];
    comeBack("?code=abc&state=xyz", signedIn);
    expect(await screen.findByRole("alert")).toHaveTextContent("Already connected to another account.");
    expect(screen.getByRole("link", { name: "Back to settings" })).toBeInTheDocument();
  });
});

describe("the sign-in button", () => {
  const show = () => render(<SingleSignOnButton request={accountRequest} returnTo="/player/films" signInPath="/player/sign-in" appHelp={singleSignOnAppHelp} />);
  const provider = (addresses = ["https://volt.example.com"]) => ({ data: { singleSignOn: { name: "Authentik", addresses } } });

  it("goes to the provider and remembers where to return", async () => {
    answers = [provider(), { data: { startSingleSignOn: "https://auth.example.com/authorize?x=1" } }];
    show();
    await userEvent.click(await screen.findByRole("button", { name: "Sign in with Authentik" }));
    await waitFor(() => expect(go).toHaveBeenCalledWith("https://auth.example.com/authorize?x=1"));
    expect(requests[1]!.variables).toEqual({ address: "https://volt.example.com" });
    expect(readSingleSignOnTrip()).toEqual({ name: "Authentik", returnTo: "/player/films", connecting: false });
  });

  it("stays out of the way when it isn't set up or can't be asked about", async () => {
    answers = [{ data: { singleSignOn: null } }];
    const first = show();
    await waitFor(() => expect(requests).toHaveLength(1));
    expect(first.container).toBeEmptyDOMElement();
    cleanup();
    answers = [refuse("INTERNAL")];
    const second = show();
    await waitFor(() => expect(requests).toHaveLength(2));
    expect(second.container).toBeEmptyDOMElement();
  });

  it("says when the provider is down and can be tried again", async () => {
    answers = [provider(), refuse("SINGLE_SIGN_ON_UNAVAILABLE", "Authentik can’t be used right now.")];
    show();
    await userEvent.click(await screen.findByRole("button", { name: "Sign in with Authentik" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Authentik can’t be used right now.");
    expect(screen.getByRole("button", { name: "Sign in with Authentik" })).toBeEnabled();
    expect(go).not.toHaveBeenCalled();
  });

  it("points to the address where it works, and to a code inside the apps", async () => {
    answers = [provider(["https://films.example.com"])];
    show();
    expect(await screen.findByRole("link", { name: "Sign in with Authentik" })).toHaveAttribute("href", "https://films.example.com/player/sign-in");
    cleanup();
    (window as { VoltNativeVideo?: unknown }).VoltNativeVideo = {};
    answers = [provider()];
    show();
    expect(await screen.findByText(/choose “Use a code from your phone instead”/)).toBeInTheDocument();
    expect(screen.queryByRole("button")).toBeNull();
  });
});

describe("connecting an account in settings", () => {
  const show = (mine: Partial<MySingleSignOn>, reload = vi.fn(async () => {})) => {
    render(<MemoryRouter><SingleSignOnSettings auth={signedIn} reload={reload}
      mine={{ provider: { name: "Authentik", addresses: ["https://volt.example.com"] }, connectedAs: null, hasPassword: true, ...mine }} /></MemoryRouter>);
    return reload;
  };

  it("needs the Volt password to connect and to disconnect", async () => {
    answers = [refuse("X", "Invalid current password"), { data: { startSingleSignOnConnection: "https://auth.example.com/authorize" } }];
    show({});
    const connect = screen.getByRole("button", { name: "Connect Authentik" });
    expect(connect).toBeDisabled();
    await userEvent.type(screen.getByLabelText("Your Volt password"), "wrong");
    await userEvent.click(connect);
    expect(await screen.findByRole("alert")).toHaveTextContent("That isn't your current password.");
    await userEvent.click(screen.getByRole("button", { name: "Connect Authentik" }));
    await waitFor(() => expect(go).toHaveBeenCalledWith("https://auth.example.com/authorize"));
    expect(readSingleSignOnTrip()?.connecting).toBe(true);
    cleanup();

    answers = [{ data: { disconnectMySingleSignOn: true } }];
    const reload = show({ connectedAs: "sam@example.com" });
    await userEvent.type(screen.getByLabelText("Your Volt password"), "right");
    await userEvent.click(screen.getByRole("button", { name: "Disconnect" }));
    expect(await screen.findByText(/^Disconnected\./)).toBeInTheDocument();
    expect(reload).toHaveBeenCalled();
  });

  it("offers no way to lock yourself out", () => {
    show({ connectedAs: "sam@example.com", hasPassword: false });
    expect(screen.getByText(/You can sign in as sam@example.com/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Disconnect" })).toBeNull();
  });
});
