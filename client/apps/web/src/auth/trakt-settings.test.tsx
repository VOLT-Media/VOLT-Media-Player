import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const request = vi.fn();
vi.mock("./account-request", () => ({ accountRequest: request }));
const { TraktSettings } = await import("./trakt-settings");
type TraktStatus = import("./trakt-settings").TraktStatus;

const READY: TraktStatus = { available: true, account: null, link: null };
const CONNECTED: TraktStatus = { available: true, link: null, account: {
  username: "film-fan", needsRelink: false, scrobble: true, syncWatched: true, removeUnwatched: false, syncRatings: true,
  lastError: null, lastSyncedAtMs: 1_700_000_000_000, waiting: 0,
} };
let status: TraktStatus;

beforeEach(() => {
  request.mockReset().mockImplementation(async (query: string) => ({ [/\{(\w+)[(}]/.exec(query)![1]]: status }));
});
afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

it("shows a code to enter on Trakt, and the account once it is approved", async () => {
  status = READY;
  render(<TraktSettings accessToken="token" />);
  const connect = await screen.findByRole("button", { name: "Connect Trakt" });
  status = { ...READY, link: { state: "waiting", userCode: "5055CC52", verificationUrl: "https://trakt.tv/activate", expiresAtMs: 0 } };
  await userEvent.click(connect);
  expect(await screen.findByText("5055 CC52")).toBeVisible();
  expect(screen.getByRole("link", { name: "trakt.tv/activate" })).toHaveAttribute("href", "https://trakt.tv/activate/5055CC52");
  status = CONNECTED;
  await waitFor(() => expect(screen.getByRole("heading", { name: "Connected as film-fan" })).toBeVisible(), { timeout: 4_000 });
});

it("sends every choice together when one changes", async () => {
  status = CONNECTED;
  render(<TraktSettings accessToken="token" />);
  await userEvent.click(await screen.findByRole("switch", { name: /Send my ratings/ }));
  expect(request).toHaveBeenLastCalledWith(expect.stringContaining("setTraktOptions"),
    { options: { scrobble: true, syncWatched: true, removeUnwatched: false, syncRatings: false } }, "token");
});

it("asks before disconnecting", async () => {
  status = CONNECTED;
  render(<TraktSettings accessToken="token" />);
  await userEvent.click(await screen.findByRole("button", { name: "Disconnect…" }));
  expect(request).toHaveBeenCalledTimes(1);
  status = READY;
  await userEvent.click(screen.getByRole("button", { name: "Disconnect" }));
  expect(await screen.findByRole("button", { name: "Connect Trakt" })).toBeVisible();
});

it("says what to do when Trakt ended the connection, a code failed, or nothing is set up", async () => {
  status = { ...CONNECTED, account: { ...CONNECTED.account!, needsRelink: true } };
  const view = render(<TraktSettings />);
  expect(await screen.findByRole("button", { name: "Connect again" })).toBeVisible();
  view.unmount();
  status = { ...READY, link: { state: "failed", message: "The code has expired." } };
  const second = render(<TraktSettings />);
  expect(await screen.findByRole("alert")).toHaveTextContent("The code has expired.");
  second.unmount();
  status = { ...READY, available: false };
  render(<TraktSettings />);
  expect(await screen.findByText(/server owner can turn it on/)).toBeVisible();
  expect(screen.queryByRole("button")).toBeNull();
});

it("points TV viewers to a phone without asking the server", () => {
  vi.stubGlobal("navigator", { ...navigator, userAgent: "Mozilla/5.0 (SMART-TV; Linux; Tizen 7.0) TV Safari/537.36" });
  render(<TraktSettings />);
  expect(screen.getByText(/phone or computer to connect Trakt/)).toBeVisible();
  expect(request).not.toHaveBeenCalled();
});
