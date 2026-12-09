import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { AddonHomeShelves, AddonRoute, addonRoute, addonRows } from "./addons";
import type { VoltRuntimeLike } from "./runtime/module";

vi.mock("./live-tv-playback", () => ({ waitForLivePlaylist: vi.fn(() => new Promise(() => {})) }));
afterEach(cleanup);

const id = (n: number) => String(n).repeat(64);
const runtime = (overrides: Record<string, unknown>) => overrides as unknown as VoltRuntimeLike;

it("groups home entries into one row per add-on", () => {
  const rows = addonRows("host", [
    { id: id(1), name: "Movies", folder: true, group: "Alpha", groupId: id(9) },
    { id: id(2), name: "Trailer", folder: false, group: "Alpha", groupId: id(9) },
    { id: id(8), name: "Beta", folder: true, group: "Beta", groupId: id(8) },
  ]);
  expect(rows.map(row => [row.name, row.items.map(item => item.name)])).toEqual([["Alpha", ["Movies", "Trailer"]], ["Beta", []]]);
});

it("shows add-on menus on Home with direct links to folders and playback", async () => {
  const kodiMenu = vi.fn().mockResolvedValue({ kodiMenu: [
    { id: id(1), name: "Movies", folder: true, group: "Alpha", groupId: id(9) },
    { id: id(2), name: "Trailer", folder: false, group: "Alpha", groupId: id(9) },
  ] });
  render(<MemoryRouter><AddonHomeShelves runtime={runtime({
    kodiMenu, loadLiveTv: async () => ({ liveTv: { enabled: false, channels: [], provider: null, kodiSources: [{ id: "host", name: "Server" }] } }),
  })} /></MemoryRouter>);
  expect(await screen.findByRole("region", { name: "Alpha" })).toBeInTheDocument();
  expect(screen.getByRole("link", { name: "Open Movies" })).toHaveAttribute("href", addonRoute("host", id(1), "Movies"));
  expect(screen.getByRole("link", { name: "Play Trailer" })).toHaveAttribute("href", addonRoute("host", id(2), "Trailer", true));
  expect(screen.getByRole("link", { name: "Open Alpha" })).toHaveAttribute("href", addonRoute("host", id(9), "Alpha"));
  expect(kodiMenu).toHaveBeenCalledWith("host", "home");
});

it("renders nothing on Home when the server hosts no add-ons", async () => {
  const kodiMenu = vi.fn();
  const { container } = render(<MemoryRouter><AddonHomeShelves runtime={runtime({
    kodiMenu, loadLiveTv: async () => ({ liveTv: { enabled: true, channels: [], provider: null } }),
  })} /></MemoryRouter>);
  await waitFor(() => expect(container).toBeEmptyDOMElement());
  expect(kodiMenu).not.toHaveBeenCalled();
});

it("opens a folder on its own page and retries while another page loads", async () => {
  const kodiMenu = vi.fn()
    .mockRejectedValueOnce(Error("Another plug-in directory is loading"))
    .mockResolvedValueOnce({ kodiMenu: [{ id: id(3), name: "Drama", folder: true }] });
  render(<MemoryRouter initialEntries={[addonRoute("host", id(1), "Movies")]}><Routes>
    <Route path="/player/add-ons" element={<AddonRoute runtime={runtime({ kodiMenu })} />} />
  </Routes></MemoryRouter>);
  expect(screen.getByRole("heading", { name: "Movies" })).toBeInTheDocument();
  expect(await screen.findByRole("link", { name: "Open Drama" }, { timeout: 3000 })).toHaveAttribute("href", addonRoute("host", id(3), "Drama"));
  expect(kodiMenu).toHaveBeenCalledWith("host", id(1));
});

it("plays an add-on item through the server's stream", async () => {
  const startLiveTv = vi.fn().mockResolvedValue({ startLiveTv: { id: "s", streamUrl: "/media/live-tv/s/index.m3u8", channelName: "Trailer" } });
  render(<MemoryRouter initialEntries={[addonRoute("host", id(2), "Trailer", true)]}><Routes>
    <Route path="/player/add-ons" element={<AddonRoute runtime={runtime({ startLiveTv, stopLiveTv: vi.fn().mockResolvedValue({}) })} />} />
  </Routes></MemoryRouter>);
  await waitFor(() => expect(startLiveTv).toHaveBeenCalledWith(`kodi:host:${id(2)}`));
  expect(screen.getByRole("region", { name: "Trailer live playback" })).toBeInTheDocument();
});
