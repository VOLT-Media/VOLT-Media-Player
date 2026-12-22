import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { VoltRuntimeLike } from "../runtime/module";
import type { Inbox, InboxNotification } from "./api";
import { FollowButton } from "./follow-button";
import { InboxProvider } from "./inbox";
import { NotificationsBell, NotificationsPage, OPEN_ROUTE, OpenTitlePage, timeAgo } from "./page";
import { NotificationSettings } from "./settings-section";

const runtime = { authSnapshot: () => ({ access_token: "token" }) } as unknown as VoltRuntimeLike;
const entry = (id: string, more: Partial<InboxNotification> = {}): InboxNotification => ({
  id, kind: "new_episodes", title: `New episode of ${id}`, body: "Season 1, episode 2", link: `/player/open/series:${id}`,
  updatedAtMs: Date.now(), read: false, posterUrl: null, ...more,
});

let inbox: Inbox;
let refuse: (path: string) => number | null;
let calls: { path: string; body: unknown }[];
/** Answers as the server does. */
function server(path: string, body: Record<string, unknown> | undefined): unknown {
  const pick = (item: InboxNotification) => !body?.id || item.id === body.id;
  switch (path.replace("/api/volt/notifications", "")) {
    case "": return inbox;
    case "/read": inbox = { ...inbox, notifications: inbox.notifications.map(item => pick(item) ? { ...item, read: true } : item) }; return null;
    case "/remove": inbox = { ...inbox, notifications: inbox.notifications.filter(item => !pick(item)) }; return null;
    case "/preferences": inbox = { ...inbox, preferences: body as Inbox["preferences"] }; return null;
    case "/browser": inbox = { ...inbox, browserRegistered: true }; return null;
    case "/browser/remove": inbox = { ...inbox, browserRegistered: false }; return null;
    case "/browser/test": return null;
    case "/app": inbox = { ...inbox, appRegistered: true }; return { token: "app-key" };
    case "/app/remove": inbox = { ...inbox, appRegistered: false }; return null;
    case "/series/dark": return { following: false, chosen: false };
  }
  if (path === "/api/volt/player-page/series%3Adark") return { path: "/player/shows/dark" };
  throw new Error(`unexpected request ${path}`);
}

beforeEach(() => {
  calls = [];
  refuse = () => null;
  inbox = {
    notifications: [entry("dark"), entry("seen", { read: true })],
    preferences: { newEpisodes: "following", newMovies: false, recordings: true, serverProblems: true, plugins: true },
    hearsServerProblems: false, hearsPlugins: false, pushPublicKey: "BAEC", browserRegistered: false, appRegistered: false,
  };
  vi.stubGlobal("fetch", vi.fn(async (path: string, init?: RequestInit) => {
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    if (init?.method === "POST") calls.push({ path, body });
    expect(new Headers(init?.headers).get("authorization")).toBe("Bearer token");
    const status = refuse(path);
    if (status) return new Response(JSON.stringify({ error: `Refused with ${status}` }), { status });
    const answer = server(path, body);
    return answer === null ? new Response(null, { status: 204 }) : new Response(JSON.stringify(answer));
  }));
});
afterEach(() => {
  cleanup(); vi.unstubAllGlobals(); vi.useRealTimers(); localStorage.clear();
  delete window.VoltAlerts;
  Reflect.deleteProperty(navigator, "serviceWorker");
});

function show(page: React.ReactNode) {
  return render(<MemoryRouter><InboxProvider runtime={runtime}><NotificationsBell />{page}</InboxProvider></MemoryRouter>);
}

describe("the inbox", () => {
  it("counts unread notifications and marks one read when it is opened", async () => {
    show(<NotificationsPage />);
    expect(await screen.findByRole("link", { name: "Notifications, 1 unread" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("link", { name: /Unread: New episode of dark/ }));
    expect(screen.getByRole("link", { name: "Notifications" })).toBeInTheDocument();
    await waitFor(() => expect(calls).toEqual([{ path: "/api/volt/notifications/read", body: { id: "dark" } }]));
  });

  it("removes one or all, and brings them back when the server refuses", async () => {
    show(<NotificationsPage />);
    fireEvent.click(await screen.findByRole("button", { name: "Remove: New episode of seen" }));
    expect(screen.queryByText("New episode of seen")).toBeNull();
    refuse = path => path.endsWith("/remove") ? 500 : null;
    fireEvent.click(screen.getByRole("button", { name: "Clear all" }));
    expect(screen.getByText("You’re all caught up")).toBeInTheDocument();
    expect(await screen.findByRole("alert")).toHaveTextContent("Refused with 500");
    expect(await screen.findByText("New episode of dark")).toBeInTheDocument();
  });

  it("offers another try when it can't be loaded", async () => {
    refuse = () => 503;
    show(<NotificationsPage />);
    const again = await screen.findByRole("button", { name: "Try again" });
    refuse = () => null;
    fireEvent.click(again);
    expect(await screen.findByText("New episode of dark")).toBeInTheDocument();
  });

  it("checks again every minute, but not while hidden", async () => {
    vi.useFakeTimers();
    show(null);
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(fetch).toHaveBeenCalledTimes(1);
    await act(() => vi.advanceTimersByTimeAsync(60_000));
    expect(fetch).toHaveBeenCalledTimes(2);
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    await act(() => vi.advanceTimersByTimeAsync(180_000));
    expect(fetch).toHaveBeenCalledTimes(2);
    vi.restoreAllMocks();
  });

  it("opens the title an alert is about", async () => {
    render(<MemoryRouter initialEntries={["/player/open/series:dark"]}><Routes>
      <Route path={OPEN_ROUTE} element={<OpenTitlePage runtime={runtime} />} />
      <Route path="/player/shows/dark" element={<p>The show</p>} />
    </Routes></MemoryRouter>);
    expect(await screen.findByText("The show")).toBeInTheDocument();
  });

  it("says when that title is gone", async () => {
    refuse = () => 404;
    render(<MemoryRouter initialEntries={["/player/open/series:dark"]}><Routes>
      <Route path={OPEN_ROUTE} element={<OpenTitlePage runtime={runtime} />} />
    </Routes></MemoryRouter>);
    expect(await screen.findByText("This title is no longer in your library.")).toBeInTheDocument();
  });

  it("tells the age of a notification", () => {
    const now = Date.UTC(2026, 11, 22, 12);
    const ago = (minutes: number) => timeAgo(now - minutes * 60_000, now);
    expect([ago(0), ago(5), ago(60), ago(600), ago(1500), ago(3000)])
      .toEqual(["Just now", "5 min ago", "1 hour ago", "10 hours ago", "Yesterday", "2 days ago"]);
  });
});

describe("a show's alerts", () => {
  it("turns on and shows a failure", async () => {
    render(<FollowButton runtime={runtime} titleRef="series:dark" title="Dark" />);
    const button = await screen.findByRole("button", { name: "New episode alerts for Dark" });
    expect(button).toHaveAttribute("aria-pressed", "false");
    refuse = () => 500;
    fireEvent.click(button);
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t save");
    expect(button).toHaveAttribute("aria-pressed", "false");
  });

  it("is not offered for a film", () => {
    const { container } = render(<FollowButton runtime={runtime} titleRef="movie:heat" title="Heat" />);
    expect(container).toBeEmptyDOMElement();
    expect(fetch).not.toHaveBeenCalled();
  });
});

function browserWithPush(permission: NotificationPermission) {
  let subscription: object | null = null;
  const manager = {
    getSubscription: async () => subscription,
    subscribe: vi.fn(async () => subscription = {
      endpoint: "https://push.example.com/1",
      toJSON: () => ({ endpoint: "https://push.example.com/1", keys: { p256dh: "a", auth: "b" } }),
      unsubscribe: async () => { subscription = null; return true; },
    }),
  };
  const registration = { pushManager: manager };
  Object.defineProperty(navigator, "serviceWorker", { configurable: true, value: {
    register: vi.fn(async () => registration), ready: Promise.resolve(registration), getRegistration: async () => registration,
    addEventListener() {}, removeEventListener() {},
  } });
  vi.stubGlobal("PushManager", class {});
  vi.stubGlobal("Notification", { permission, requestPermission: vi.fn(async () => permission) });
  return manager;
}

describe("notification settings", () => {
  it("saves what someone wants to hear about", async () => {
    show(<NotificationSettings />);
    fireEvent.change(await screen.findByLabelText("New episodes"), { target: { value: "all" } });
    fireEvent.click(screen.getByLabelText("New movies"));
    await waitFor(() => expect(inbox.preferences).toMatchObject({ newEpisodes: "all", newMovies: true, recordings: true }));
    expect(screen.queryByLabelText("Server problems")).toBeNull();
  });

  it("explains why this browser can't show alerts", async () => {
    vi.stubGlobal("isSecureContext", false);
    show(<NotificationSettings />);
    expect(await screen.findByText(/need a secure \(https\) address/)).toBeInTheDocument();
    expect(screen.queryByLabelText("Alerts on this device")).toBeNull();
  });

  it("turns browser alerts on, tests them and turns them off", async () => {
    const push = browserWithPush("granted");
    show(<NotificationSettings />);
    const alerts = await screen.findByLabelText("Alerts on this device");
    fireEvent.click(alerts);
    await waitFor(() => expect(alerts).toBeChecked());
    expect(push.subscribe).toHaveBeenCalledWith({ userVisibleOnly: true, applicationServerKey: new Uint8Array([4, 1, 2]) });
    await waitFor(() => expect(screen.getByRole("button", { name: "Send a test" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "Send a test" }));
    expect(await screen.findByText(/^Sent\./)).toBeInTheDocument();
    await waitFor(() => expect(alerts).toBeEnabled());
    fireEvent.click(alerts);
    await waitFor(() => expect(alerts).not.toBeChecked());
    expect(await push.getSubscription()).toBeNull();
  });

  it("points to the browser's settings when alerts are blocked", async () => {
    browserWithPush("denied");
    show(<NotificationSettings />);
    expect(await screen.findByLabelText("Alerts on this device")).toBeDisabled();
    expect(screen.getByText(/your browser’s settings for this site/)).toBeInTheDocument();
  });

  it("moves this browser's alerts to whoever signs in next", async () => {
    const push = browserWithPush("granted");
    await push.subscribe();
    show(null);
    await waitFor(() => expect(inbox.browserRegistered).toBe(true));
  });

  it("uses the phone app when there is one", async () => {
    let state = "off";
    window.VoltAlerts = {
      state: () => state,
      enable: vi.fn(() => { state = "on"; setTimeout(() => window.__voltAlertsChanged?.("on")); }),
      disable: vi.fn(() => { state = "off"; }),
    };
    show(<NotificationSettings />);
    const alerts = await screen.findByLabelText("Alerts on this device");
    fireEvent.click(alerts);
    await waitFor(() => expect(alerts).toBeChecked());
    expect(window.VoltAlerts.enable).toHaveBeenCalledWith(location.origin, "app-key");
    await waitFor(() => expect(alerts).toBeEnabled());
    fireEvent.click(alerts);
    await waitFor(() => expect(inbox.appRegistered).toBe(false));
    expect(window.VoltAlerts.disable).toHaveBeenCalled();
  });

  it("opens a page when an alert is pressed in the app", async () => {
    render(<MemoryRouter><InboxProvider runtime={runtime}><Routes>
      <Route path="/" element={<p>Home</p>} /><Route path="/player/live-tv" element={<p>Live TV</p>} />
    </Routes></InboxProvider></MemoryRouter>);
    act(() => window.__voltOpenAlert?.("/player/live-tv"));
    expect(await screen.findByText("Live TV")).toBeInTheDocument();
  });

  it("does not leave an app registered that may not show alerts", async () => {
    let state = "off";
    window.VoltAlerts = { state: () => state, disable() {},
      enable() { state = "blocked"; setTimeout(() => window.__voltAlertsChanged?.("blocked")); } };
    const page = show(<NotificationSettings />);
    fireEvent.click(await screen.findByLabelText("Alerts on this device"));
    expect(await within(page.container).findByText(/this device’s settings/)).toBeInTheDocument();
    expect(inbox.appRegistered).toBe(false);
  });
});
