import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import type { AuthSnapshot } from "@volt/web-foundation";
import { AdminNavigation } from "./navigation";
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
      "Overview", "Watching now", "Users & history", "Manage users", "Devices", "Libraries", "Playback & encoding", "Live TV & DVR", "Kodi add-ons", "My account", "Activity log", "About & updates",
    ]);
    expect(screen.getByRole("link", { name: "Manage users" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("link", { name: /Back to Volt/ })).toHaveAttribute("href", "/player/");
  });

  it("keeps the selected section after navigating with a keyboard", async () => {
    const user = userEvent.setup();
    render(<MemoryRouter initialEntries={["/admin/users"]}><AdminNavigation auth={auth()} onSignOut={() => {}} /></MemoryRouter>);
    screen.getByRole("link", { name: "Devices" }).focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("link", { name: "Devices" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("link", { name: "Manage users" })).not.toHaveAttribute("aria-current");
  });

  it("retains entitlement restrictions and does not show empty groups", () => {
    render(<MemoryRouter><AdminNavigation auth={auth("user", ["library_admin"])} onSignOut={() => {}} /></MemoryRouter>);
    const nav = screen.getByRole("navigation");
    expect(within(nav).getAllByRole("link")).toHaveLength(2);
    expect(within(nav).getByRole("link", { name: "Libraries" })).toBeInTheDocument();
    expect(screen.queryByText("People & access")).not.toBeInTheDocument();
    expect(screen.queryByText("Maintenance")).not.toBeInTheDocument();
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


