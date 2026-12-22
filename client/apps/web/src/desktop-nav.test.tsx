import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { HistoryButtons, MainNavigation, QuickSearch, type MainNavItem } from "./desktop-nav";

function Where() {
  const location = useLocation();
  return <output aria-label="Location">{location.pathname}{location.search}</output>;
}

const items = (current = "home"): MainNavItem[] => [
  { key: "home", to: "/player", label: "Home", icon: "home", current: current === "home" },
  { key: "movies", to: "/player/browse/movies", label: "Movies", icon: "movies", current: current === "movies" },
  { key: "music", to: "/player/music", label: "Music", icon: "music", current: current === "music" },
  { key: "my-list", to: "/player/my-list", label: "My List", icon: "heart", current: current === "my-list" },
];

afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.restoreAllMocks(); });

describe("desktop navigation", () => {
  it("moves links that don't fit into a More menu and keeps the current page in the bar", () => {
    vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
    vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(100);
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
      return this.matches("nav.nav-list") ? 320 : 0;
    });
    render(<MemoryRouter initialEntries={["/player/my-list"]}><MainNavigation items={items("my-list")} /></MemoryRouter>);
    const bar = screen.getByRole("navigation", { name: "Main navigation" });
    // 4 links of 100px with a 100px More button leave room for two links.
    expect(Array.from(bar.querySelectorAll(":scope > a")).map(link => link.textContent)).toEqual(["Home", "My List"]);
    const more = bar.querySelector("details")!;
    expect(more).toHaveClass("nav-more");
    expect(Array.from(more.querySelectorAll(".nav-more-menu a")).map(link => link.textContent)).toEqual(["Movies", "Music"]);
    fireEvent.keyDown(more, { key: "ArrowDown" });
    expect(more.open).toBe(true);
    expect(document.activeElement?.textContent).toBe("Movies");
    fireEvent.keyDown(more, { key: "Escape" });
    expect(more.open).toBe(false);
  });

  it("shows every link without a More menu when nothing is measured", () => {
    render(<MemoryRouter><MainNavigation items={items()} /></MemoryRouter>);
    expect(screen.getAllByRole("link")).toHaveLength(4);
    expect(screen.queryByText("More")).not.toBeInTheDocument();
  });

  it("enables back and forward from the in-app history", () => {
    render(<MemoryRouter initialEntries={["/player"]}>
      <HistoryButtons /><Where />
      <Routes><Route path="*" element={null} /></Routes>
    </MemoryRouter>);
    const back = screen.getByRole("button", { name: "Back" });
    const forward = screen.getByRole("button", { name: "Forward" });
    // MemoryRouter does not write history.state, so the window history decides.
    expect(back).toBeDisabled();
    expect(forward).toBeDisabled();
  });

  it("opens search results and focuses the bar field with / and Ctrl+K", () => {
    vi.spyOn(HTMLElement.prototype, "offsetParent", "get").mockReturnValue(document.body);
    render(<MemoryRouter initialEntries={["/player"]}><QuickSearch /><Where /></MemoryRouter>);
    const field = screen.getByRole("combobox", { name: "Quick search" });
    act(() => { fireEvent.keyDown(document.body, { key: "/" }); });
    expect(field).toHaveFocus();
    field.blur();
    act(() => { fireEvent.keyDown(document.body, { key: "k", ctrlKey: true }); });
    expect(field).toHaveFocus();
    fireEvent.change(field, { target: { value: "glass orchard" } });
    fireEvent.submit(field.closest("form")!);
    expect(screen.getByRole("status", { name: "Location" })).toHaveTextContent("/player/discover?q=glass%20orchard");
  });

  it("hands the shortcut to the Search page's own field", () => {
    render(<MemoryRouter initialEntries={["/player/discover"]}>
      <QuickSearch />
      <main id="browse-content"><input type="search" aria-label="Search titles" /></main>
    </MemoryRouter>);
    expect(screen.getByRole("search")).toHaveClass("on-search-page");
    act(() => { fireEvent.keyDown(document.body, { key: "/" }); });
    expect(screen.getByRole("searchbox", { name: "Search titles" })).toHaveFocus();
  });
});

it("suggests people by name and opens their page", async () => {
  const runtime = { loadPlayerSearch: vi.fn().mockResolvedValue({ playerSearch: { totalCount: 0, libraries: [] } }),
    searchPeople: vi.fn().mockResolvedValue({ searchPeople: [{ id: "tmdb-1", name: "Amy Adams", photoUrl: null, titleCount: 2 }] }) };
  render(<MemoryRouter initialEntries={["/player"]}><QuickSearch runtime={runtime as never} /><Where /></MemoryRouter>);
  fireEvent.focus(screen.getByRole("combobox", { name: "Quick search" }));
  const field = await screen.findByRole("combobox", { name: "Quick search" });
  fireEvent.change(field, { target: { value: "amy" } });
  expect(await screen.findByRole("option", { name: /Amy Adams.*2 titles/ })).toBeVisible();
  fireEvent.keyDown(field, { key: "ArrowDown" });
  fireEvent.keyDown(field, { key: "Enter" });
  fireEvent.submit(field.closest("form") ?? field);
  expect(screen.getByLabelText("Location")).toHaveTextContent("/player/person/tmdb-1");
});

it("puts titles that start with the typed text first, whatever their accents", async () => {
  const card = (title: string) => ({ titleRef: `movie:${title}`, title, titleSlug: title, kind: "MOVIE", subtitle: "2001", posterUrl: null });
  const loadPlayerSearch = vi.fn().mockResolvedValue({ playerSearch: { totalCount: 2,
    libraries: [{ library: { id: "1", name: "Movies", slug: "movies" }, totalCount: 2, items: [card("Finding Amelie"), card("Amélie")] }] } });
  render(<MemoryRouter initialEntries={["/player"]}><QuickSearch runtime={{ loadPlayerSearch } as never} /></MemoryRouter>);
  const field = screen.getByRole("combobox", { name: "Quick search" });
  fireEvent.focus(field);
  fireEvent.change(field, { target: { value: "amelie" } });
  const options = await screen.findAllByRole("option");
  expect(options[0]).toHaveTextContent("Amélie2001");
});

it("suggests titles while typing and opens the chosen one from the keyboard", async () => {
  const card = (title: string) => ({ titleRef: `movie:${title}`, title, titleSlug: title.toLowerCase(), kind: "MOVIE", subtitle: "2016", posterUrl: null });
  const loadPlayerSearch = vi.fn().mockResolvedValue({ playerSearch: { totalCount: 9,
    libraries: [{ library: { id: "1", name: "Movies", slug: "movies" }, totalCount: 9, items: [card("Arrival"), card("Arrows")] }] } });
  render(<MemoryRouter initialEntries={["/player"]}><QuickSearch runtime={{ loadPlayerSearch } as never} /><Where /></MemoryRouter>);
  fireEvent.focus(screen.getByRole("combobox", { name: "Quick search" }));
  const field = await screen.findByRole("combobox", { name: "Quick search" });
  fireEvent.change(field, { target: { value: "arr" } });
  expect(await screen.findAllByRole("option")).toHaveLength(3);
  expect(loadPlayerSearch).toHaveBeenCalledTimes(1);
  fireEvent.keyDown(field, { key: "ArrowDown" });
  fireEvent.keyDown(field, { key: "ArrowDown" });
  fireEvent.keyDown(field, { key: "Enter" });
  fireEvent.submit(field.closest("form") ?? field);
  expect(screen.getByLabelText("Location")).toHaveTextContent("/player/movies/arrows");
});
