import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
const query = vi.hoisted(() => vi.fn());
vi.mock("urql", () => ({ useQuery: query }));
vi.mock("../session", () => ({ useHandleGraphqlError: () => {} }));
import { formatDateTime } from "@volt/web-foundation";
import { ViewerOverview, readableDate, type Viewer } from "./viewer-overview";
import { ResourceGraph } from "./resource-graph";

const viewers: Viewer[] = [
  { userId: "one", username: "voltdev", displayName: "Volt Dev", movies: 11, tv: 12, anime: 0, plays: 230, playsLast30Days: 17, measuredWatchMs: 3600000, activeStreams: 0, lastSeenAtMs: new Date(2026, 8, 19, 21, 11).getTime() },
  { userId: "two", username: "new", displayName: "New user", movies: 0, tv: 0, anime: 0, plays: 0, activeStreams: 0, lastSeenAtMs: null },
];
const session = { id: "s1", userId: "one", userName: "Volt Dev", deviceName: "Living room TV", platform: "android_tv", title: "Silo · S1 E1 · Freedom Day", mode: "hls_transcode", state: "ended", positionMs: 30000, runtimeMs: 600000, startedAtMs: 1790000000000, updatedAtMs: 1790000000100, active: false };
beforeEach(() => {
  query.mockReset();
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", { configurable: true, value() { this.setAttribute("open", ""); } });
  query.mockImplementation(({ variables }) => [{ data: { viewerHistory: variables.cursor ? { sessions: [{ ...session, id: "s2", title: "Older movie" }], nextCursor: null } : { sessions: [session], nextCursor: "older" } } }, vi.fn()]);
});
afterEach(cleanup);

describe("Users overview", () => {
  it("summarises all users, filters by username and never dumps history on the overview", async () => {
    const user = userEvent.setup();
    render(<ViewerOverview viewers={viewers} />);
    expect(screen.getByText("17")).toBeVisible();
    expect(screen.getByText("1h 0m 0s")).toBeVisible();
    expect(screen.getByText("Last seen Never")).toBeVisible();
    expect(screen.queryByText(session.title)).toBeNull();
    expect(query).not.toHaveBeenCalled();
    await user.type(screen.getByRole("searchbox", { name: "Find a user" }), "voltdev");
    expect(screen.queryByText("New user")).toBeNull();
    expect(screen.getByRole("button", { name: "View Volt Dev watch history" })).toBeVisible();
  });
  it("opens only the selected user's history and loads every older page without losing rows", async () => {
    const user = userEvent.setup();
    render(<ViewerOverview viewers={viewers} />);
    const opener = screen.getByRole("button", { name: "View Volt Dev watch history" });
    await user.click(opener);
    const dialog = screen.getByRole("dialog", { name: "Volt Dev" });
    expect(within(dialog).getByText(session.title)).toBeVisible();
    expect(within(dialog).getByText("Android TV · Living room TV")).toBeVisible();
    expect(within(dialog).getByText("Part watched")).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Load older activity" }));
    expect(within(dialog).getByText("Older movie")).toBeVisible();
    expect(within(dialog).getAllByText(session.title)).toHaveLength(1);
    expect(query.mock.calls.every(([request]) => request.variables.userId === "one")).toBe(true);
    expect(within(dialog).queryByRole("button", { name: "Load older activity" })).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Close user history" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(opener).toHaveFocus();
    expect(document.body.style.overflow).toBe("");
  });
  it("shows an honest empty history and a retry after failure", async () => {
    const user = userEvent.setup();
    query.mockReturnValue([{ data: { viewerHistory: { sessions: [], nextCursor: null } } }, vi.fn()]);
    const view = render(<ViewerOverview viewers={viewers} />);
    await user.click(screen.getByRole("button", { name: "View New user watch history" }));
    expect(screen.getByText(/hasn’t played anything yet/)).toBeVisible();
    view.unmount();
    const retry = vi.fn();
    query.mockReturnValue([{ error: new Error("offline") }, retry]);
    render(<ViewerOverview viewers={viewers} />);
    await user.click(screen.getByRole("button", { name: "View Volt Dev watch history" }));
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(retry).toHaveBeenCalledWith({ requestPolicy: "network-only" });
  });
  it("finds a name with accents typed without them", async () => {
    render(<ViewerOverview viewers={[...viewers, { ...viewers[1], userId: "three", username: "zoe", displayName: "Zoë Müller" }]} />);
    await userEvent.type(screen.getByRole("searchbox"), "MULLER");
    expect(screen.getByRole("button", { name: "View Zoë Müller watch history" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "View New user watch history" })).toBeNull();
  });
  it("says when someone was last seen, or that they never were", () => {
    expect(readableDate(viewers[0].lastSeenAtMs)).toBe(formatDateTime(new Date(2026, 8, 19, 21, 11)));
    expect(readableDate(null)).toBe("Never");
    expect(readableDate("broken")).toBe("Unavailable");
  });
});

describe("Server graphs", () => {
  it("renders measured percentages, and distinguishes a missing history from zero load", () => {
    const view = render(<ResourceGraph title="Processor" value="0%" detail="Server load" points={[]} />);
    expect(screen.getByText("Collecting server activity…")).toBeVisible();
    view.rerender(<ResourceGraph title="Processor" value="50%" voltValue="10%" detail="Server load" points={[{ occurredAtMs: 60000, value: 50, voltValue: 10 }]} />);
    expect(screen.getByRole("img").querySelector("polyline")?.getAttribute("points")).toBe("32,85");
    expect(screen.getByRole("img").querySelector(".chart-line--volt")?.getAttribute("points")).toBe("32,130.6");
    expect(screen.getByText("10%")).toBeVisible();
    view.rerender(<ResourceGraph title="Processor" value="50%" detail="Server load" points={[{ occurredAtMs: 60000, value: 50, voltValue: null }]} />);
    expect(screen.getByRole("img").querySelector(".chart-line--volt")).toBeNull();
    expect(screen.getByText("Unavailable")).toBeVisible();
  });
});
