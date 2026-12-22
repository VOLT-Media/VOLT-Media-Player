import { useMemo } from "react";
import { resolveBrowserEndpoint } from "@volt/web-foundation";
import { BrowserTransportAdapter } from "../runtime/adapters";

export type BookProgress = { locator: string; fraction: number; finished: boolean; speed: number | null; updatedAtMs: number };
export type Book = {
  id: string; format: "AUDIO" | "EPUB" | "PDF" | "COMIC"; title: string; author: string; narrator: string | null;
  series: string | null; seriesPosition: string | null; description: string | null; year: number | null;
  coverUrl: string | null; libraryName: string; durationMs: number | null; progress: BookProgress | null;
};
export type BookPart = { id: string; title: string; durationMs: number | null; url: string };
export type BookChapter = { title: string; part: number; startMs: number };
export type BookSection = { url: string; weight: number };
export type BookContentsEntry = { title: string; section: number; fragment: string | null; depth: number };
export type OpenedBook = {
  book: Book; parts: BookPart[]; chapters: BookChapter[]; sections: BookSection[]; contents: BookContentsEntry[];
};
export type Place = { locator: string; fraction: number; finished: boolean; speed?: number | null };

const PROGRESS = "progress { locator fraction finished speed updatedAtMs }";
const BOOK = `id format title author narrator series seriesPosition description year coverUrl libraryName durationMs ${PROGRESS}`;

export type BooksApi = ReturnType<typeof booksApi>;

export function booksApi(accessToken: string | null) {
  const transport = new BrowserTransportAdapter(resolveBrowserEndpoint());
  async function ask<T>(query: string, variables: object = {}): Promise<T> {
    const reply = await transport.execute({ query, access_token: accessToken, variables }) as { data?: T | null; errors?: { message: string }[] };
    if (reply.errors?.length || !reply.data) throw new Error(reply.errors?.[0]?.message ?? "The server did not answer.");
    return reply.data;
  }
  return {
    list: () => ask<{ books: Book[] }>(`query Books { books { ${BOOK} } }`).then(data => data.books),
    started: () => ask<{ books: Book[] }>(`query StartedBooks { books(started: true) { ${BOOK} } }`).then(data => data.books),
    open: (id: string) => ask<{ book: OpenedBook }>(
      `query OpenBook($id: String!) { book(id: $id) { book { ${BOOK} } parts { id title durationMs url } chapters { title part startMs } sections { url weight } contents { title section fragment depth } } }`,
      { id }).then(data => data.book),
    /** Where the person is now, which another device may have changed. */
    progress: (id: string) => ask<{ book: { book: Pick<Book, "progress"> } }>(
      `query BookPlace($id: String!) { book(id: $id) { book { ${PROGRESS} } } }`, { id }).then(data => data.book.book.progress),
    save: (bookId: string, place: Place) => ask<{ saveBookProgress: { updatedAtMs: number } }>(
      "mutation SaveBookPlace($input: SaveBookProgressInput!) { saveBookProgress(input: $input) { updatedAtMs } }",
      { input: { bookId, ...place } }).then(data => data.saveBookProgress.updatedAtMs),
    forget: (bookId: string) => ask("mutation ForgetBookPlace($bookId: String!) { forgetBookProgress(bookId: $bookId) }", { bookId }),
  };
}

export function useBooksApi(accessToken: string | null): BooksApi {
  return useMemo(() => booksApi(accessToken), [accessToken]);
}
