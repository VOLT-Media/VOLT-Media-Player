import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, expect, it, vi } from "vitest";
import { DEFAULT_AUTH } from "@volt/web-foundation";
import { GamesPage, gameLauncherUrl, type Game } from "./games-page";

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

const ticket = "0b8f4f0e-1c63-4f53-9a0c-9d1b6a1c2f10";
const game = (id: string, title: string, system: string, systemName: string, bios = false): Game => ({
  id, title, fileName: `${title}.rom`, system, systemName, sizeBytes: 1024, artworkUrl: null,
  romUrl: `/media/games/${ticket}/${id.repeat(64).slice(0, 64)}`,
  biosUrl: bios ? `/media/games/${ticket}/${"b".repeat(64)}` : null,
});

it("filters games by console and opens the bundled emulator for the chosen one", async () => {
  const games = [game("a", "Quest", "nes", "NES"), game("c", "Racer", "psx", "PlayStation", true)];
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({ data: { games } })));
  render(<MemoryRouter initialEntries={["/player/games"]}><GamesPage auth={DEFAULT_AUTH} /></MemoryRouter>);
  const consoles = await screen.findByRole("navigation", { name: "Consoles" });
  fireEvent.click(within(consoles).getByRole("button", { name: "PlayStation" }));
  expect(screen.queryByRole("button", { name: "Play Quest (NES)" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Play Racer (PlayStation)" }));
  const frame = screen.getByTitle("Racer emulator") as HTMLIFrameElement;
  const hash = new URLSearchParams(new URL(frame.src, "http://volt.test").hash.slice(1));
  expect(hash.get("system")).toBe("psx");
  expect(hash.get("rom")).toBe(games[1].romUrl);
  expect(hash.get("bios")).toBe(games[1].biosUrl);
  fireEvent.click(screen.getByRole("button", { name: "← Back to games" }));
  expect(await screen.findByRole("button", { name: "Play Racer (PlayStation)" })).toBeVisible();
});

it("explains how to add games when the library is empty", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({ data: { games: [] } })));
  render(<MemoryRouter><GamesPage auth={DEFAULT_AUTH} /></MemoryRouter>);
  expect(await screen.findByRole("heading", { name: "Your games library is empty" })).toBeVisible();
});

it("builds launcher URLs under the player's base path", () => {
  const url = gameLauncherUrl(game("a", "Quest & Co", "nes", "NES"), "/player/");
  expect(url.startsWith("/player/play-game.html#system=nes&rom=%2Fmedia%2Fgames%2F")).toBe(true);
  expect(url).not.toContain("bios=");
});
