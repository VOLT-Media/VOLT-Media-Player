import { t } from "@volt/web-foundation";
import type { BookChapter, BookPart, BookProgress, BookSection, BooksApi, OpenedBook, Place } from "./api";

export const BOOKS_ROUTE = "/player/books";
export const bookRoute = (id: string) => `${BOOKS_ROUTE}/${encodeURIComponent(id)}`;
export const readerRoute = (id: string) => `${bookRoute(id)}/read`;

/** "3 hr 12 min", for whole books. */
export function hours(milliseconds: number): string {
  const minutes = Math.max(1, Math.round(milliseconds / 60000));
  const whole = Math.floor(minutes / 60);
  const left = minutes % 60;
  if (!whole) return t("{minutes} min", { minutes: left });
  return left ? t("{hours} hr {minutes} min", { hours: whole, minutes: left }) : t("{hours} hr", { hours: whole });
}

/** "1:02:03", for a place in a chapter. */
export function clock(seconds: number): string {
  const total = Math.max(0, Math.floor(seconds));
  const pad = (value: number) => String(value).padStart(2, "0");
  const hour = Math.floor(total / 3600), minute = Math.floor(total / 60) % 60;
  return hour ? `${hour}:${pad(minute)}:${pad(total % 60)}` : `${minute}:${pad(total % 60)}`;
}

/** A place in a recording: which file, and seconds into it. */
export type AudioPlace = { part: number; seconds: number };

/** Recordings are named by id, so adding or reordering files keeps the place. */
export const audioLocator = (opened: OpenedBook, { part, seconds }: AudioPlace) => `${opened.parts[part].id}:${Math.round(seconds * 1000)}`;

export function audioPlace(opened: OpenedBook, progress: BookProgress | null): AudioPlace {
  const [id, milliseconds] = progress?.finished ? [] : progress?.locator.split(":") ?? [];
  const part = opened.parts.findIndex(item => item.id === id);
  return part < 0 ? { part: 0, seconds: 0 } : { part, seconds: Math.max(0, Number(milliseconds) || 0) / 1000 };
}

const lengthOf = (part: BookPart) => (part.durationMs ?? 0) / 1000;

export function audioFraction(parts: BookPart[], { part, seconds }: AudioPlace): number {
  const total = parts.reduce((sum, item) => sum + lengthOf(item), 0);
  // Without every length, count the files.
  if (!total || parts.some(item => !item.durationMs)) return Math.min(1, part / parts.length);
  const before = parts.slice(0, part).reduce((sum, item) => sum + lengthOf(item), 0);
  return Math.min(1, (before + Math.min(seconds, lengthOf(parts[part]))) / total);
}

export function chapterAt(chapters: BookChapter[], { part, seconds }: AudioPlace): number {
  let found = 0;
  chapters.forEach((chapter, index) => {
    // Half a second of slack: a seek can land just before the chapter it was meant for.
    if (chapter.part < part || chapter.part === part && chapter.startMs / 1000 <= seconds + 0.5) found = index;
  });
  return found;
}

/** Where a chapter starts and ends within its recording, in seconds. */
export function chapterSpan(opened: OpenedBook, index: number, actualLength?: number): { start: number; end: number } {
  const chapter = opened.chapters[index], next = opened.chapters[index + 1];
  const start = (chapter?.startMs ?? 0) / 1000;
  const end = next && next.part === chapter.part ? next.startMs / 1000 : actualLength || lengthOf(opened.parts[chapter?.part ?? 0]);
  return { start, end: Math.max(start, end) };
}

/** Moves by some seconds, into the file before or after when needed. */
export function movedBy(parts: BookPart[], from: AudioPlace, seconds: number, actualLength?: number): AudioPlace {
  const target = from.seconds + seconds;
  const length = actualLength || lengthOf(parts[from.part]);
  if (target < 0 && from.part > 0) return { part: from.part - 1, seconds: Math.max(0, lengthOf(parts[from.part - 1]) + target) };
  if (length && target >= length) {
    return from.part + 1 < parts.length ? { part: from.part + 1, seconds: Math.max(0, target - length) } : { part: from.part, seconds: Math.max(0, length - 1) };
  }
  return { part: from.part, seconds: Math.max(0, target) };
}

/** A place in a paged book: which page file, and characters into it (EPUB only). */
export type PagePlace = { section: number; offset: number };

export const pageLocator = ({ section, offset }: PagePlace) => `${section}:${offset}`;

export function pagePlace(progress: BookProgress | null, sections: number): PagePlace {
  const [section, offset] = (progress?.finished ? "" : progress?.locator ?? "").split(":").map(Number);
  return section > 0 || offset > 0 ? { section: Math.min(sections - 1, Math.max(0, section || 0)), offset: Math.max(0, offset || 0) } : { section: 0, offset: 0 };
}

export function sectionFraction(sections: BookSection[], section: number, within: number): number {
  const total = sections.reduce((sum, item) => sum + item.weight, 0) || 1;
  const before = sections.slice(0, section).reduce((sum, item) => sum + item.weight, 0);
  return Math.min(1, (before + sections[section].weight * within) / total);
}

export function sectionAt(sections: BookSection[], fraction: number): { section: number; within: number } {
  let left = fraction * sections.reduce((sum, item) => sum + item.weight, 0);
  for (let section = 0; section < sections.length; section++) {
    const { weight } = sections[section];
    if (left <= weight || section === sections.length - 1) return { section, within: weight ? Math.min(1, left / weight) : 0 };
    left -= weight;
  }
  return { section: 0, within: 0 };
}

/**
 * Saves one book's place on the server, so every device continues from it. Writes run one
 * at a time and only the newest waits. A place that did not change is not written again:
 * a forgotten tab must not undo what another device did since.
 */
export class PlaceKeeper {
  private saved: string;
  private seen: number;
  private waiting: Place | null = null;
  private writing: Promise<void> | null = null;

  constructor(private readonly api: () => BooksApi, private readonly bookId: string, progress: BookProgress | null,
    private readonly onError: (failed: boolean) => void = () => {}) {
    this.saved = progress ? JSON.stringify([progress.locator, progress.finished, progress.speed]) : "";
    this.seen = progress?.updatedAtMs ?? 0;
  }

  save(place: Place): Promise<void> {
    const key = JSON.stringify([place.locator, place.finished, place.speed ?? null]);
    if (key === this.saved) return this.writing ?? Promise.resolve();
    this.saved = key;
    this.waiting = place;
    this.writing ??= this.write().finally(() => { this.writing = null; });
    return this.writing;
  }

  private async write() {
    while (this.waiting) {
      const place = this.waiting;
      this.waiting = null;
      try {
        this.seen = await this.api().save(this.bookId, place);
        this.onError(false);
      } catch {
        // The next change tries again.
        this.saved = "";
        this.onError(true);
      }
    }
  }

  /** The place another device saved after this one, if any. */
  async newer(): Promise<BookProgress | null> {
    await this.writing;
    const progress = await this.api().progress(this.bookId).catch(() => null);
    if (!progress || progress.updatedAtMs <= this.seen) return null;
    this.seen = progress.updatedAtMs;
    this.saved = JSON.stringify([progress.locator, progress.finished, progress.speed]);
    return progress;
  }
}
