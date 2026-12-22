import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import type { AuthSnapshot } from "@volt/web-foundation";
import { AdminNavigation } from "./navigation";
import type { ServerLink } from "./server-links";

const saved = vi.hoisted(() => ({ links: [] as ServerLink[], save: vi.fn() }));
vi.mock("./server-links", async importOriginal => ({
  ...await importOriginal<typeof import("./server-links")>(),
  useServerLinks: () => ({ links: saved.links, loaded: true, loadError: undefined, save: saved.save, busy: false, error: null, setError: () => {} }),
  useReachability: (urls: string[]) => Object.fromEntries(urls.map(url => [url, "online"])),
}));
import { AdminSkeleton } from "./ui";

afterEach(cleanup);

function auth(role = "admin", global: string[] = []) {
  return { viewer: { profile: { role } }, access: { global } } as AuthSnapshot;
}

describe("server navigation", () => {
  it("groups all tools with an explicit way back to browsing", () => {
    render(<MemoryRouter initialEntries={["/admin/users"]}><AdminNavigation auth={auth()} onSignOut={() => {}} /></MemoryRouter>);
    const nav = screen.getByRole("navigation", { name: "Server navigation" });
    expect(within(nav).getAllByRole("link").map(link => link.textContent)).toEqual([
      "Dashboard", "Statistics", "Watching now", "Watch history", "Activity log", "Libraries", "Titles & artwork", "Live TV & DVR", "Kodi add-ons", "Users", "Devices", "Single sign-on", "General", "Playback & encoding", "Remote access", "Plugins", "Webhooks", "Trakt", "Tasks", "Backups", "About & updates", "My account",
    ]);
    expect(within(nav).getAllByRole("group").map(group => group.getAttribute("aria-labelledby"))).toEqual([
      "nav-home", "nav-activity", "nav-media", "nav-people", "nav-server",
    ]);
    expect(screen.getByRole("link", { name: "Users" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("link", { name: /Back to VOLT/ })).toHaveAttribute("href", "/player/");
  });

  it("lists the pages that plugins add", () => {
    const page = { plugin: "requests", page: "manage", where: "admin", title: "Requests", searchText: null, searchButton: null } as const;
    render(<MemoryRouter initialEntries={["/admin/plugins/requests/manage"]}><AdminNavigation auth={auth()} onSignOut={() => {}} pluginPages={[page]} /></MemoryRouter>);
    const link = within(screen.getByRole("group", { name: "Plugins" })).getByRole("link", { name: "Requests" });
    expect(link).toHaveAttribute("href", "/admin/plugins/requests/manage");
    expect(link).toHaveAttribute("aria-current", "page");
  });

  it("keeps the selected section after navigating with a keyboard", async () => {
    const user = userEvent.setup();
    render(<MemoryRouter initialEntries={["/admin/users"]}><AdminNavigation auth={auth()} onSignOut={() => {}} /></MemoryRouter>);
    screen.getByRole("link", { name: "Devices" }).focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("link", { name: "Devices" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("link", { name: "Users" })).not.toHaveAttribute("aria-current");
  });

  it("retains entitlement restrictions and does not show empty groups", () => {
    render(<MemoryRouter><AdminNavigation auth={auth("user", ["library_admin"])} onSignOut={() => {}} /></MemoryRouter>);
    const nav = screen.getByRole("navigation");
    expect(within(nav).getAllByRole("link")).toHaveLength(3);
    expect(within(nav).getByRole("link", { name: "Libraries" })).toBeInTheDocument();
    expect(screen.queryByText("People")).not.toBeInTheDocument();
    expect(screen.queryByText("Activity")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /VOLT server/ })).not.toBeInTheDocument();
  });

  it("switches between saved servers from the menu", async () => {
    const user = userEvent.setup();
    saved.links = [{ name: "Holiday home", url: "https://holiday.example" }];
    render(<MemoryRouter><AdminNavigation auth={auth()} onSignOut={() => {}} server={{ name: "Living room", version: "1.2.3" }} /></MemoryRouter>);
    const current = screen.getByRole("button", { name: /Living room/ });
    expect(current).toHaveAttribute("aria-expanded", "false");
    await user.click(current);
    expect(screen.getByRole("link", { name: /Holiday home/ })).toHaveAttribute("href", "https://holiday.example/admin/");
    expect(screen.getByRole("link", { name: /Holiday home/ })).toHaveTextContent("Online");
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("link", { name: /Holiday home/ })).not.toBeInTheDocument();
    expect(current).toHaveFocus();
    saved.links = [];
  });

  it("marks the updates page when a newer version exists", () => {
    render(<MemoryRouter><AdminNavigation auth={auth()} onSignOut={() => {}} updateAvailable /></MemoryRouter>);
    expect(screen.getByRole("link", { name: "About & updates Update" })).toHaveAttribute("href", "/admin/about");
  });

  it("sign out remains reachable with the keyboard", async () => {
    const user = userEvent.setup();
    const signOut = vi.fn();
    render(<MemoryRouter><AdminNavigation auth={auth()} onSignOut={signOut} /></MemoryRouter>);
    screen.getByRole("button", { name: "Sign out" }).focus();
    await user.keyboard("{Enter}");
    expect(signOut).toHaveBeenCalledOnce();
  });
});

it("announces skeleton loading once without exposing placeholder rows", () => {
  render(<AdminSkeleton label="Loading accounts…" />);
  expect(screen.getAllByRole("status")).toHaveLength(1);
  expect(screen.getByRole("status", { name: "Loading accounts…" })).toBeInTheDocument();
  expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();
});


