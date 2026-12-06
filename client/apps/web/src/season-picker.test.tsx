import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { PlayerSeasonDetail, PlayerTitleDetail, VoltRuntimeLike } from "./runtime/module";
import { TitlePreview } from "./title-preview";

vi.mock("./recommendations", () => ({ RecommendationShelf: () => null, reportInteraction: () => {} }));
afterEach(cleanup);
const library = { id: "shows", name: "Shows", slug: "shows", kind: "SERIES" as const };
const title: PlayerTitleDetail = {
  library, titleRef: "series:silo", titleId: "silo", kind: "SERIES", title: "Silo", titleSlug: "silo",
  summary: null, subtitle: null, posterUrl: "/art/silo.webp", userData: null, metadataComplete: true,
  playableRef: null, bookmark: null, resumeEntry: null, nextUpEntry: null,
  seasons: [0, 1, 2].map(number => ({ seasonId: `${number}`, seasonSlug: `season-${number}`,
    seasonNumber: number, title: number === 0 ? "Specials" : `Season ${number}`, episodeCount: 1 })),
};
const season = (number: number): PlayerSeasonDetail => ({
  library, titleRef: title.titleRef, titleId: title.titleId, title: title.title, titleSlug: title.titleSlug,
  summary: null, posterUrl: title.posterUrl, seasonId: `${number}`, seasonSlug: `season-${number}`,
  seasonNumber: number, seasonTitle: `Season ${number}`, resumeEntry: null, nextUpEntry: null,
  episodes: [{ episodeId: `episode-${number}`, playableRef: `episode:${number}`, title: `Episode from season ${number}`,
    episodeNumber: 1, summary: null, runtimeMs: 3600000, imageUrl: `/art/episode-${number}.webp`, userData: null, bookmark: null }],
});
function setup(load = vi.fn(async (_library: string, _title: string, slug: string) => ({ playerSeason: season(Number(slug.slice(-1))) })), detail = title) {
  const onPlay = vi.fn();
  const runtime = { loadPlayerSeason: load, subscribe: vi.fn(() => 1), unsubscribe: vi.fn() } as unknown as VoltRuntimeLike;
  render(<MemoryRouter><TitlePreview selected={{ librarySlug: "shows", item: { ...detail, runtimeMs: detail.runtimeMs ?? null } }} catalogue={[]}
    initialDetail={detail} runtime={runtime} onClose={() => {}} onSelect={() => {}} onPlay={onPlay} /></MemoryRouter>);
  return { load, onPlay };
}

describe("season poster selection", () => {
  it("shows compact poster choices, skips Specials by default, and plays the selected season episode", async () => {
    const user = userEvent.setup();
    const { onPlay } = setup();
    await screen.findByRole("button", { name: /Episode from season 1/ });
    expect(screen.getByRole("button", { name: "Play S1 EP1" })).toBeEnabled();
    expect(screen.queryByRole("combobox")).not.toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Season 1, 1 episode" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "Season 2, 1 episode" }).querySelector("img")).toHaveAttribute("src", "/art/silo.webp");
    await user.click(screen.getByRole("tab", { name: "Season 2, 1 episode" }));
    await user.click(await screen.findByRole("button", { name: /Episode from season 2/ }));
    expect(screen.queryByRole("button", { name: /Episode from season 1/ })).not.toBeInTheDocument();
    expect(onPlay).toHaveBeenCalledWith("episode:2", false);
    expect(screen.getByRole("tabpanel")).toHaveAccessibleName("Season 2 episodes");
  });

  it("reuses a loaded season without fetching every season eagerly", async () => {
    const user = userEvent.setup();
    const { load } = setup();
    await screen.findByRole("button", { name: /Episode from season 1/ });
    expect(load).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("tab", { name: "Season 2, 1 episode" }));
    await screen.findByRole("button", { name: /Episode from season 2/ });
    await user.click(screen.getByRole("tab", { name: "Season 1, 1 episode" }));
    await screen.findByRole("button", { name: /Episode from season 1/ });
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("uses keyboard arrows and Home/End, keeping the selected poster in focus", async () => {
    setup();
    const first = await screen.findByRole("tab", { name: "Season 1, 1 episode" });
    first.focus();
    fireEvent.keyDown(first, { key: "ArrowRight" });
    const second = screen.getByRole("tab", { name: "Season 2, 1 episode" });
    expect(second).toHaveFocus();
    expect(second).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(second, { key: "Home" });
    expect(screen.getByRole("tab", { name: "Specials, 1 episode" })).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "End" });
    expect(second).toHaveFocus();
    await screen.findByRole("button", { name: /Episode from season 2/ });
  });

  it("chooses the resume season before the first regular season", async () => {
    setup(undefined, { ...title, resumeEntry: { seasonSlug: "season-2", playableRef: "episode:2" } as PlayerTitleDetail["resumeEntry"] });
    await screen.findByRole("button", { name: /Episode from season 2/ });
    expect(screen.getByRole("tab", { name: "Season 2, 1 episode" })).toHaveAttribute("aria-selected", "true");
  });

  it("renders skeletons and ignores late results for an earlier season", async () => {
    let finishFirst!: (value: { playerSeason: PlayerSeasonDetail }) => void;
    const load = vi.fn(async (_library: string, _title: string, slug: string) => slug === "season-1"
      ? new Promise<{ playerSeason: PlayerSeasonDetail }>(resolve => { finishFirst = resolve; })
      : { playerSeason: season(2) });
    setup(load);
    await waitFor(() => expect(load).toHaveBeenCalledTimes(1));
    expect(screen.getByRole("status", { name: "Loading episodes" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("tab", { name: "Season 2, 1 episode" }));
    await screen.findByRole("button", { name: /Episode from season 2/ });
    await act(async () => finishFirst({ playerSeason: season(1) }));
    expect(screen.queryByRole("button", { name: /Episode from season 1/ })).not.toBeInTheDocument();
  });

  it("allows retry after a season failure without closing the title", async () => {
    const load = vi.fn(async () => ({ playerSeason: season(1) })).mockRejectedValueOnce(new Error("offline"));
    setup(load);
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t load these episodes.");
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    await screen.findByRole("button", { name: /Episode from season 1/ });
    expect(load).toHaveBeenCalledTimes(2);
  });
});
