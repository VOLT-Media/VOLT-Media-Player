import { useState, type CSSProperties } from "react";
import type { Book } from "./api";

const COLORS = ["#4b3f6b", "#2f5561", "#33554f", "#6b443b", "#414a68"];

/** The front of a book, or its title on a plain cover when it has no picture. */
export function BookCover({ book }: { book: Pick<Book, "id" | "title" | "author" | "coverUrl" | "format"> }) {
  const [failed, setFailed] = useState<string | null>(null);
  const seed = Array.from(book.id).reduce((value, char) => (value * 31 + char.charCodeAt(0)) >>> 0, 0);
  return <span className={`book-cover${book.format === "AUDIO" ? " square" : ""}`} aria-hidden="true" style={{ "--cover-color": COLORS[seed % COLORS.length] } as CSSProperties}>
    {book.coverUrl && failed !== book.coverUrl
      ? <img src={book.coverUrl} alt="" loading="lazy" decoding="async" onError={() => setFailed(book.coverUrl)} />
      : <span><b>{book.title}</b><small>{book.author}</small></span>}
  </span>;
}
