import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { AudiobookProvider } from "./audiobook-player";
import { BookPage, BooksPage } from "./books-page";
import type { Book } from "./api";

const book = (id: string, format: Book["format"], title: string, more: Partial<Book> = {}): Book => ({
  id, format, title, author: "Mara Ellison", narrator: null, series: null, seriesPosition: null, description: null,
  year: null, coverUrl: null, libraryName: "Books", durationMs: null, progress: null, ...more,
});
const lowTide = book("low-tide", "AUDIO", "Low Tide", {
  durationMs: 120_000, progress: { locator: "p2:30000", fraction: 0.75, finished: false, speed: 1.5, updatedAtMs: 5 },
});
const shelf = [lowTide, book("harbour", "EPUB", "The Quiet Harbour")];
const saved: { locator: string; finished: boolean; speed: number }[] = [];

beforeEach(() => {
  saved.length = 0;
  vi.stubGlobal("fetch", vi.fn(async (_url: unknown, init: RequestInit) => {
    const { query, variables } = JSON.parse(String(init.body)) as { query: string; variables: { id: string; input: typeof saved[number] } };
    if (query.includes("SaveBookPlace")) { saved.push(variables.input); return Response.json({ data: { saveBookProgress: { updatedAtMs: 10 + saved.length } } }); }
    if (query.includes("query Books")) return Response.json({ data: { books: shelf } });
    return Response.json({ data: { book: {
      book: shelf.find(item => item.id === variables.id), sections: [], contents: [],
      parts: [{ id: "p1", title: "One", durationMs: 60_000, url: "/one" }, { id: "p2", title: "Two", durationMs: 60_000, url: "/two" }],
      chapters: [{ title: "Ebb", part: 0, startMs: 0 }, { title: "Flood", part: 1, startMs: 0 }],
    } } });
  }));
  // jsdom has no media player.
  let paused = true;
  vi.spyOn(HTMLMediaElement.prototype, "paused", "get").mockImplementation(() => paused);
  vi.spyOn(HTMLMediaElement.prototype, "load").mockImplementation(() => {});
  vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(async function (this: HTMLMediaElement) { paused = false; fireEvent.play(this); });
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(function (this: HTMLMediaElement) { if (!paused) { paused = true; fireEvent.pause(this); } });
});
afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.restoreAllMocks(); localStorage.clear(); });

const show = (path: string) => render(<MemoryRouter initialEntries={[path]}><AudiobookProvider accessToken={null}><Routes>
  <Route path="/player/books" element={<BooksPage accessToken={null} revision={0} canManage={false} />} />
  <Route path="/player/books/:bookId" element={<BookPage accessToken={null} />} />
</Routes></AudiobookProvider></MemoryRouter>);

it("finds a book by its title and keeps audiobooks and books apart", async () => {
  show("/player/books");
  expect(await screen.findByRole("link", { name: /The Quiet Harbour/ })).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Audiobooks" }));
  expect(screen.queryByRole("link", { name: /The Quiet Harbour/ })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "All" }));
  fireEvent.change(screen.getByPlaceholderText("Title, author or series"), { target: { value: "quiet" } });
  expect(screen.getByRole("link", { name: /The Quiet Harbour/ })).toBeVisible();
  expect(screen.queryAllByRole("link", { name: /Low Tide/ }).filter(link => !link.closest("[aria-label=Continue]"))).toHaveLength(0);
});

it("finds a book without typing its accents", async () => {
  shelf.push(book("miserables", "EPUB", "Les Misérables", { author: "Victor Hugo" }));
  try {
    show("/player/books");
    fireEvent.change(await screen.findByPlaceholderText("Title, author or series"), { target: { value: "miserables HUGO" } });
    expect(screen.getByRole("link", { name: /Les Misérables/ })).toBeVisible();
    expect(screen.queryByRole("link", { name: /The Quiet Harbour/ })).toBeNull();
  } finally { shelf.pop(); }
});

it("shows only audiobooks on a TV, which has no reader", async () => {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (SMART-TV; Tizen 7.0) TV Safari/537.36");
  show("/player/books");
  expect((await screen.findAllByRole("link", { name: /Low Tide/ })).length).toBeGreaterThan(0);
  expect(screen.queryByRole("link", { name: /The Quiet Harbour/ })).toBeNull();
});

it("carries on an audiobook at its saved chapter, place and speed, and saves where it was paused", async () => {
  const { container } = show("/player/books/low-tide");
  fireEvent.click(await screen.findByRole("button", { name: "Continue · 75%" }));
  const player = within(await screen.findByRole("region", { name: "Audiobook player" }));
  const audio = container.ownerDocument.querySelector("audio")!;
  fireEvent.loadedMetadata(audio);
  await waitFor(() => expect(audio.currentTime).toBe(30));
  expect(audio.getAttribute("src")).toContain("/two");
  expect(audio.playbackRate).toBe(1.5);
  expect(player.getByText("Chapter 2 of 2")).toBeVisible();
  await waitFor(() => expect(player.getByRole("button", { name: "Pause" })).toHaveFocus());

  audio.currentTime = 42;
  fireEvent.timeUpdate(audio);
  fireEvent.click(player.getByRole("button", { name: "Pause" }));
  await waitFor(() => expect(saved.at(-1)).toMatchObject({ locator: "p2:42000", finished: false, speed: 1.5 }));
});
