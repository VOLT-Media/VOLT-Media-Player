import { expect, it, vi } from "vitest";
import type { BookProgress, BooksApi, OpenedBook } from "./api";
import { audioFraction, audioLocator, audioPlace, chapterAt, chapterSpan, clock, hours, movedBy, pagePlace, PlaceKeeper, sectionAt, sectionFraction } from "./place";

const part = (id: string, seconds: number | null) => ({ id, title: id, url: "/" + id, durationMs: seconds && seconds * 1000 });
const opened = {
  parts: [part("a", 100), part("b", 300)],
  chapters: [{ title: "One", part: 0, startMs: 0 }, { title: "Two", part: 1, startMs: 0 }, { title: "Three", part: 1, startMs: 120_000 }],
} as OpenedBook;
const progress = (change: Partial<BookProgress>): BookProgress => ({ locator: "", fraction: 0, finished: false, speed: null, updatedAtMs: 5, ...change });

it("writes lengths the way people say them", () => {
  expect([hours(20_000), hours(3_600_000), hours(11_520_000)]).toEqual(["1 min", "1 hr", "3 hr 12 min"]);
  expect([clock(65), clock(3723)]).toEqual(["1:05", "1:02:03"]);
});

it("finds a saved place by its recording and starts a finished book again", () => {
  expect(audioLocator(opened, { part: 1, seconds: 12.5 })).toBe("b:12500");
  expect(audioPlace(opened, progress({ locator: "b:12500" }))).toEqual({ part: 1, seconds: 12.5 });
  expect(audioPlace(opened, progress({ locator: "gone:12500" }))).toEqual({ part: 0, seconds: 0 });
  expect(audioPlace(opened, progress({ locator: "b:12500", finished: true }))).toEqual({ part: 0, seconds: 0 });
});

it("follows chapters across recordings", () => {
  expect(chapterAt(opened.chapters, { part: 1, seconds: 119.7 })).toBe(2);
  expect(chapterAt(opened.chapters, { part: 1, seconds: 60 })).toBe(1);
  expect(chapterSpan(opened, 1)).toEqual({ start: 0, end: 120 });
  expect(chapterSpan(opened, 2)).toEqual({ start: 120, end: 300 });
});

it("skips into the neighbouring recording", () => {
  expect(movedBy(opened.parts, { part: 1, seconds: 5 }, -15)).toEqual({ part: 0, seconds: 90 });
  expect(movedBy(opened.parts, { part: 0, seconds: 90 }, 30)).toEqual({ part: 1, seconds: 20 });
  expect(movedBy(opened.parts, { part: 0, seconds: 5 }, -15)).toEqual({ part: 0, seconds: 0 });
  expect(movedBy(opened.parts, { part: 1, seconds: 290 }, 30)).toEqual({ part: 1, seconds: 299 });
});

it("measures how far a book is", () => {
  expect(audioFraction(opened.parts, { part: 1, seconds: 100 })).toBe(0.5);
  expect(audioFraction([part("a", 100), part("b", null)], { part: 1, seconds: 100 })).toBe(0.5);
  const sections = [{ url: "", weight: 100 }, { url: "", weight: 300 }];
  expect(sectionFraction(sections, 1, 0.5)).toBe(0.625);
  expect(sectionAt(sections, 0.625)).toEqual({ section: 1, within: 0.5 });
  expect(pagePlace(progress({ locator: "9:40" }), 3)).toEqual({ section: 2, offset: 40 });
  expect(pagePlace(null, 3)).toEqual({ section: 0, offset: 0 });
});

it("writes only changes and reports a newer place from another device", async () => {
  let server = progress({ locator: "a:1000", updatedAtMs: 5 });
  const save = vi.fn(async (_id: string, place: object) => { server = { ...server, ...place, updatedAtMs: server.updatedAtMs + 1 }; return server.updatedAtMs; });
  const keeper = new PlaceKeeper(() => ({ save, progress: async () => server }) as unknown as BooksApi, "book", server);
  const place = { locator: "a:2000", fraction: 0.1, finished: false, speed: null };
  await keeper.save({ ...place, locator: "a:1000" });
  expect(save).not.toHaveBeenCalled();
  void keeper.save(place);
  void keeper.save({ ...place, locator: "a:3000" });
  await keeper.save({ ...place, locator: "a:4000" });
  expect(save.mock.calls.map(call => (call[1] as typeof place).locator)).toEqual(["a:2000", "a:4000"]);
  expect(await keeper.newer()).toBeNull();
  server = { ...server, locator: "b:9000", updatedAtMs: 99 };
  expect((await keeper.newer())?.locator).toBe("b:9000");
  await keeper.save({ ...place, locator: "b:9000" });
  expect(save).toHaveBeenCalledTimes(2);
});

it("tries again after a failed write", async () => {
  const save = vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValue(9);
  const failed = vi.fn();
  const keeper = new PlaceKeeper(() => ({ save }) as unknown as BooksApi, "book", null, failed);
  const place = { locator: "a:2000", fraction: 0.1, finished: false };
  await keeper.save(place);
  await keeper.save(place);
  expect(save).toHaveBeenCalledTimes(2);
  expect(failed.mock.calls).toEqual([[true], [false]]);
});
