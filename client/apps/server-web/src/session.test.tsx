import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { StrictMode, useState } from "react";
import { afterEach, expect, it, vi } from "vitest";

import { STORAGE_SESSION_HINT_KEY } from "@volt/web-foundation";
import type { BrowserSessionPayload } from "./graphql";
import { SessionProvider, signInBrowserWithClient, useSession, useSessionClient } from "./session";

vi.mock("./client-authorization", () => ({
  browserClientDevice: () => ({ name: "Browser", platform: "web" }),
  useClientAuthorization: () => ({ recheck: vi.fn() }),
}));

const payload: BrowserSessionPayload = {
  viewer: {
    id: "owner",
    username: "owner",
    displayName: "Owner",
    role: "ADMIN",
    disabled: false,
    policy: {
      remoteAccessAllowed: true,
      playbackAllowed: true,
      downloadAllowed: true,
      transcodingAllowed: true,
      maxActiveSessions: null,
    },
  },
  access: { global: [], libraries: [], devices: [], sessions: [] },
  session: {
    id: "session",
    userId: "owner",
    deviceId: "browser",
    authentication: "LOCAL_PASSWORD",
    lastSeenAtMs: Date.now(),
    revoked: false,
  },
  accessToken: "token",
  accessTokenExpiresAtMs: Date.now() + 600_000,
};

function SessionControls() {
  const { ready, auth, applyBrowserSession, refreshBrowserSession, signOutBrowser } = useSession();
  const [refreshFailed, setRefreshFailed] = useState(false);
  const client = useSessionClient();
  return (
    <>
      <p>{ready ? (auth.is_authenticated ? "Signed in" : "Signed out") : "Loading"}</p>
      {auth.viewer && <p>{auth.viewer.profile.username}</p>}
      {refreshFailed && <p>Refresh failed</p>}
      <button onClick={() => {
        void signInBrowserWithClient(client, { username: "owner", password: "password" })
          .then(applyBrowserSession);
      }}>Sign in</button>
      <button onClick={() => { void signOutBrowser(); }}>Sign out</button>
      <button onClick={() => {
        void refreshBrowserSession().catch(() => setRefreshFailed(true));
      }}>Refresh</button>
    </>
  );
}

function renderSession() {
  render(<StrictMode><SessionProvider><SessionControls /></SessionProvider></StrictMode>);
}

function deferResponse() {
  let resolve!: (response: Response) => void;
  const promise = new Promise<Response>((resolveResponse) => {
    resolve = resolveResponse;
  });
  return { promise, resolve };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  window.localStorage.removeItem(STORAGE_SESSION_HINT_KEY);
});

it("restores the cookie session once and revokes it when localStorage is denied", async () => {
  vi.spyOn(window, "localStorage", "get").mockImplementation(() => {
    throw new DOMException("Access denied", "SecurityError");
  });
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json({ data: { refreshBrowserSession: payload } }))
    .mockResolvedValueOnce(Response.json({ data: { signOutBrowser: true } }));
  vi.stubGlobal("fetch", fetch);

  renderSession();
  await screen.findByText("Signed in");
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(fetch).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({
    credentials: "include",
    body: expect.stringContaining("RefreshBrowserSession"),
  }));

  fireEvent.click(screen.getByRole("button", { name: "Sign out" }));
  await screen.findByText("Signed out");
  expect(fetch).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({
    body: expect.stringContaining("SignOutBrowser"),
  }));
});

it("signs in when the browser cannot write the session hint", async () => {
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
    throw new DOMException("Storage full", "QuotaExceededError");
  });
  const fetch = vi.fn().mockResolvedValueOnce(Response.json({ data: { signInBrowser: payload } }));
  vi.stubGlobal("fetch", fetch);

  renderSession();
  await screen.findByText("Signed out");
  expect(fetch).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
  await screen.findByText("Signed in");
});

it("keeps a browser signed out when its old refresh completes", async () => {
  window.localStorage.setItem(STORAGE_SESSION_HINT_KEY, "1");
  const pending = deferResponse();
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json({ data: { refreshBrowserSession: payload } }))
    .mockReturnValueOnce(pending.promise)
    .mockResolvedValueOnce(Response.json({ data: { signOutBrowser: true } }));
  vi.stubGlobal("fetch", fetch);

  renderSession();
  await screen.findByText("Signed in");
  fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
  fireEvent.click(screen.getByRole("button", { name: "Sign out" }));
  await screen.findByText("Signed out");

  pending.resolve(Response.json({ data: { refreshBrowserSession: payload } }));
  await screen.findByText("Refresh failed");
  expect(screen.getByText("Signed out")).toBeVisible();
  expect(window.localStorage.getItem(STORAGE_SESSION_HINT_KEY)).toBeNull();
});

it("keeps a newly signed-in account when its predecessor's refresh fails", async () => {
  window.localStorage.setItem(STORAGE_SESSION_HINT_KEY, "1");
  const pending = deferResponse();
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json({ data: { refreshBrowserSession: payload } }))
    .mockReturnValueOnce(pending.promise)
    .mockResolvedValueOnce(Response.json({
      data: { signInBrowser: { ...payload, viewer: { ...payload.viewer, username: "new-admin" } } },
    }));
  vi.stubGlobal("fetch", fetch);

  renderSession();
  await screen.findByText("owner");
  fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
  fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
  await screen.findByText("new-admin");

  pending.resolve(Response.json({ errors: [{ message: "Session revoked" }] }));
  await screen.findByText("Refresh failed");
  expect(screen.getByText("new-admin")).toBeVisible();
  expect(window.localStorage.getItem(STORAGE_SESSION_HINT_KEY)).toBe("1");
});
